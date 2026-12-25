//! The sound of the editor's playback (see `crate::player`).

use super::*;

/// The sound of the editor's playback (see [`crate::player`]).
#[derive(Default)]
pub struct AudioPreview {
    pub(super) player: Option<crate::player::Player>,
    /// Click windows this playback is waiting for.
    pub(super) pending_clicks: Vec<PendingClick>,
    /// The player has something to play (not: the picture plays alone).
    pub(super) sounding: bool,
}

/// The timeline's sound from `from` to `to`, in pieces. Opening every clip
/// up to the end takes long when there are many, and nothing is heard until
/// all are open: so only what comes first is opened first.
pub fn audio_parts(p: &Project, from: f64, to: f64) -> (Vec<crate::player::Part>, Vec<PendingClick>) {
    const FEW: usize = 8;
    const FIRST: f64 = 12.0;
    const NEXT: f64 = 45.0;
    let sounding = p.tracks.iter().filter(|t| !t.muted).flat_map(|t| &t.clips).filter(|c| c.end() > from && c.start < to && !c.mute_audio && c.media_id().is_some()).count();
    let mut cuts = vec![from];
    if sounding > FEW {
        let mut starts: Vec<f64> = p.tracks.iter().filter(|t| !t.muted).flat_map(|t| &t.clips).filter(|c| !c.mute_audio && c.media_id().is_some()).map(|c| c.start).collect();
        starts.sort_by(f64::total_cmp);
        // (many short clips: shorter pieces, or the command gets too long)
        let reach = |a: f64, most: f64| {
            let i = starts.partition_point(|s| *s <= a);
            starts.get(i + MOST_INPUTS).copied().unwrap_or(f64::MAX).clamp(a + 1.0, a + most)
        };
        let mut t = reach(from, FIRST);
        while t < to - 2.0 {
            cuts.push(t);
            t = reach(t, NEXT);
        }
    }
    cuts.push(to);
    let mut pending: Vec<PendingClick> = vec![];
    // last piece first: click windows asked for last are built first
    let mut parts: Vec<_> = cuts
        .windows(2)
        .rev()
        .map(|w| {
            let graph = audio_graph(p, w[0], w[1], 0);
            for n in &graph.pending_clicks {
                match pending.iter_mut().find(|q| q.key == n.key) {
                    Some(q) => (q.from, q.to) = (q.from.min(n.from), q.to.max(n.to)),
                    None => pending.push(n.clone()),
                }
            }
            crate::player::Part { graph, secs: w[1] - w[0] }
        })
        .collect();
    parts.reverse();
    pending.sort_by(|a, b| a.from.total_cmp(&b.from));
    (parts, pending)
}

/// Do two versions of a project sound the same? (Then an edit needn't
/// interrupt the sound of a running playback.)
pub fn sounds_the_same(a: &Project, b: &Project) -> bool {
    let what = |p: &Project| {
        // (a clip that is cut without anything else sounds like before)
        let mut p = p.clone();
        for t in &mut p.tracks {
            t.sort();
            let mut i = 0;
            while i + 1 < t.clips.len() {
                let (a, b) = (&t.clips[i], &t.clips[i + 1]);
                let plain = |c: &Clip| (c.fade_in, c.fade_out) == (0.0, 0.0) && c.audio_fx == Default::default();
                let seamless = a.media_id().is_some()
                    && a.media_id() == b.media_id()
                    && (a.end() - b.start).abs() < 1e-4
                    && (a.src_in + a.src_len() - b.src_in).abs() < 1e-4
                    && (a.speed, a.volume, a.mute_audio) == (b.speed, b.volume, b.mute_audio)
                    && a.envelope == b.envelope
                    && a.cursor == b.cursor
                    && plain(a)
                    && plain(b);
                if seamless {
                    let end = b.end();
                    t.clips.remove(i + 1);
                    t.clips[i].duration = end - t.clips[i].start;
                } else {
                    i += 1;
                }
            }
        }
        let p = &p;
        let g = audio_graph_without_clicks(p, 0.0, p.duration(), 0);
        let clicks: Vec<_> = p
            .tracks
            .iter()
            .filter(|t| !t.muted)
            .flat_map(|t| &t.clips)
            .filter(|c| c.cursor.click_sound && !c.mute_audio)
            .map(|c| (c.media_id(), c.start, c.duration, c.src_in, c.speed, c.cursor.click_volume))
            .collect();
        (g.inputs, g.filter, clicks)
    };
    what(a) == what(b)
}

impl AudioPreview {
    /// Click windows this playback left out because they were still building.
    pub fn pending_clicks(&self) -> &[PendingClick] {
        &self.pending_clicks
    }
    pub fn pending_clicks_mut(&mut self) -> &mut Vec<PendingClick> {
        &mut self.pending_clicks
    }
    pub fn clear_pending_clicks(&mut self) {
        self.pending_clicks.clear();
    }
    /// The sound card changed: playback has to start again (asked once).
    pub fn lost(&self) -> bool {
        self.player.as_ref().is_some_and(|p| p.lost())
    }
    /// The sound has run dry: decoding didn't keep up (asked once).
    pub fn hungry(&self) -> bool {
        self.sounding && self.player.as_ref().is_some_and(|p| p.hungry())
    }
    /// The files whose sound playing from `from` on needs, and about which
    /// ffprobe has to be asked first (which can take a while).
    pub fn unknown(p: &Project, from: f64) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = vec![];
        for c in p.tracks.iter().filter(|t| !t.muted).flat_map(|t| &t.clips).filter(|c| c.end() > from && !c.mute_audio && c.volume > 0.0) {
            if let Some(m) = c.media_id().and_then(|id| p.media(id)).filter(|m| m.has_audio && !v.contains(&m.path))
                && media::is_safe_media_path(&m.path)
                && !media::sound_known(&m.path)
            {
                v.push(m.path.clone());
            }
        }
        v
    }
    /// Get the sound from `from` on ready; it plays from the gate's start.
    pub fn start(&mut self, p: &Project, from: f64, gate: &std::sync::Arc<crate::player::Gate>) {
        self.prepare(p, from, gate, false);
    }
    /// The same before anyone has asked to play: it waits for `go`.
    pub fn ahead(&mut self, p: &Project, from: f64, gate: &std::sync::Arc<crate::player::Gate>) {
        self.prepare(p, from, gate, true);
    }
    pub fn go(&self) {
        if let Some(p) = self.player.as_ref().filter(|_| self.sounding) {
            p.go();
        }
    }
    fn prepare(&mut self, p: &Project, from: f64, gate: &std::sync::Arc<crate::player::Gate>, ahead: bool) {
        self.stop();
        let to = p.duration();
        let (parts, pending) = if to - from < 0.05 { Default::default() } else { audio_parts(p, from, to) };
        self.pending_clicks = pending;
        self.sounding = false;
        if parts.iter().all(|p| p.graph.audible_clips == 0) {
            gate.arrive("sound", std::time::Duration::ZERO);
            return;
        }
        if self.player.as_ref().is_some_and(|p| !p.works()) {
            self.player = None;
        }
        self.sounding = true;
        let player = self.player.get_or_insert_with(crate::player::Player::new);
        if ahead {
            player.ahead(parts, gate.clone());
        } else {
            player.play(parts, gate.clone());
        }
    }
    /// The project was edited while it plays (from `began` on the timeline,
    /// `ago` seconds ago): the sound changes over without a gap. False: it
    /// has to start again for that.
    pub fn change(&mut self, p: &Project, began: f64, ago: f64) -> bool {
        let Some(player) = self.player.as_ref().filter(|p| self.sounding && p.works()) else { return false };
        // (time to get it ready; what plays meanwhile is the old one)
        let secs = ago + 0.25;
        let (from, to) = (began + secs, p.duration());
        let (parts, pending) = if to - from < 0.05 { Default::default() } else { audio_parts(p, from, to) };
        self.pending_clicks = pending;
        player.change(parts, secs);
        true
    }
    #[cfg(test)]
    pub fn with_player(player: crate::player::Player) -> Self {
        Self { player: Some(player), ..Default::default() }
    }
    pub fn stop(&mut self) {
        self.sounding = false;
        // what a stopped playback waited for is nobody's business any more,
        // and windows it queued but nobody started aren't built (a restart
        // asks again for what it needs)
        let keys: Vec<PathBuf> = self.pending_clicks.drain(..).map(|p| p.key).collect();
        cancel_queued_clicks(&keys);
        if let Some(p) = &self.player {
            p.stop();
        }
    }
}
