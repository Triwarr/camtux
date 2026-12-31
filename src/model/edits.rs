//! Editing the timeline: placing, splitting, cutting, moving, speed.

use super::*;
use std::collections::{HashMap, HashSet};

/// What a change in time did besides moving clips.
#[derive(Default)]
struct Change {
    /// Titles that are where they belong already.
    done: HashSet<Id>,
    /// Clips that were deleted.
    gone: HashSet<Id>,
    /// Stretches of time that were taken out with them, the last one first.
    cuts: Vec<(f64, f64)>,
}

/// How far closing the gaps after a deletion went.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Closed {
    All,
    /// Closed, but titles are where they were: they would have been on top
    /// of each other.
    TitlesStay,
    /// Something was in the way.
    GapStays,
}

/// Where clips go: track and start.
pub type Places = HashMap<Id, (usize, f64)>;

impl Project {
    /// Default placement for media: scale to fit the canvas, centred.
    pub fn fit_xform(&self, w: u32, h: u32) -> Xform {
        let s = if w == 0 || h == 0 {
            1.0
        } else {
            (self.width as f32 / w as f32).min(self.height as f32 / h as f32)
        };
        Xform { cx: self.width as f32 / 2.0, cy: self.height as f32 / 2.0, scale: s, rotation: 0.0 }
    }

    pub fn make_clip(&mut self, content: ClipContent, start: f64, duration: f64) -> Clip {
        let id = self.new_id();
        let xform = match &content {
            ClipContent::Media { media_id } => self
                .media(*media_id)
                .map(|m| self.fit_xform(m.width, m.height))
                .unwrap_or_default(),
            _ => Xform {
                cx: self.width as f32 / 2.0,
                cy: self.height as f32 / 2.0,
                scale: 1.0,
                rotation: 0.0,
            },
        };
        Clip {
            id,
            start,
            duration,
            src_in: 0.0,
            content,
            xform,
            opacity: 1.0,
            volume: 1.0,
            fade_in: 0.0,
            fade_out: 0.0,
            pinned: false,
            link: 0,
            group: 0,
            trans_in: None,
            trans_out: None,
            audio_fx: AudioFx::default(),
            cursor: CursorFx::default(),
            slot: false,
            mute_audio: false,
            hide_video: false,
            envelope: vec![],
            speed: 1.0,
            look: Look::default(),
            end_xform: None,
            move_span: full_span(),
            behavior: None,
            anims: vec![],
        }
    }

    /// Put a clip on the given track at `start`, or the first track (from
    /// `track` upwards, creating one if needed) where it fits.
    pub fn place_clip(&mut self, mut clip: Clip, track: usize) -> usize {
        clip.start = clip.start.max(0.0);
        let mut ti = track.min(self.tracks.len().saturating_sub(1));
        loop {
            if ti >= self.tracks.len() {
                self.add_track();
            }
            let t = &self.tracks[ti];
            if !t.locked && t.fits(clip.start, clip.duration, None) {
                break;
            }
            ti += 1;
        }
        self.tracks[ti].clips.push(clip);
        self.tracks[ti].sort();
        ti
    }

    /// Split the clip at timeline time `t`. Returns the id of the new right half.
    pub fn split_clip(&mut self, id: Id, t: f64) -> Option<Id> {
        let (ti, ci) = self.find_clip(id)?;
        let c = self.tracks[ti].clips[ci].clone();
        let min = self.min_len();
        if t <= c.start + min || t >= c.end() - min {
            return None;
        }
        let new_id = self.new_id();
        let left_dur = t - c.start;
        let mut right = c.clone();
        right.id = new_id;
        right.start = t;
        right.duration = c.duration - left_dur;
        right.src_in = c.src_in + left_dur * c.speed;
        right.trans_in = None;
        right.fade_in = 0.0;
        right.typed_before(left_dur);
        // behaviors: the left half keeps the entrance, the right the exit
        if let Some(b) = &mut right.behavior {
            b.in_style = crate::motion::Stage::None;
        }
        // animation arrows: the right half starts where the left one was
        // at the cut, then continues with the later arrows
        right.anims = c.anims.clone();
        right.cut_head_anims(left_dur);
        // a start→end animation: each half keeps its part of the motion
        right.set_piece_of(&c, left_dur, c.duration);
        let left = &mut self.tracks[ti].clips[ci];
        left.set_piece_of(&c, 0.0, left_dur);
        left.duration = left_dur;
        left.trans_out = None;
        left.fade_out = 0.0;
        if let Some(b) = &mut left.behavior {
            b.out_style = crate::motion::Stage::None;
        }
        left.clip_tail_anims();
        self.tracks[ti].clips.push(right);
        self.tracks[ti].sort();
        Some(new_id)
    }

    pub fn remove_clip(&mut self, id: Id) -> Option<Clip> {
        let (ti, ci) = self.find_clip(id)?;
        Some(self.tracks[ti].clips.remove(ci))
    }

    /// Remove the time range [a, b) from every unlocked track. With `ripple`,
    /// everything after `b` moves left to close the gap.
    pub fn cut_range(&mut self, a: f64, b: f64, ripple: bool) {
        if b <= a {
            return;
        }
        let gap = b - a;
        let min = self.min_len() - 1e-9;
        // what a cut takes apart no longer belongs together: the parts after
        // it belong with each other (links and groups)
        let mut after: std::collections::HashMap<Id, Id> = Default::default();
        let spans = self.tracks.iter().filter(|t| !t.locked).flat_map(|t| &t.clips).filter(|c| c.start < a && c.end() > b);
        let cut: std::collections::BTreeSet<Id> = spans.flat_map(|c| [c.link, c.group]).filter(|l| *l != 0).collect();
        for l in cut {
            let n = self.new_id();
            after.insert(l, n);
        }
        let part = |c: &mut Clip| {
            c.link = after.get(&c.link).copied().unwrap_or(c.link);
            c.group = after.get(&c.group).copied().unwrap_or(c.group);
        };
        for ti in 0..self.tracks.len() {
            if self.tracks[ti].locked {
                continue;
            }
            let clips = std::mem::take(&mut self.tracks[ti].clips);
            let mut out = Vec::with_capacity(clips.len() + 1);
            for c in clips {
                let (cs, ce) = (c.start, c.end());
                if ce <= a || cs >= b {
                    let mut c = c;
                    if cs >= b {
                        if ripple {
                            c.start -= gap;
                        }
                        part(&mut c);
                    }
                    out.push(c);
                } else if cs >= a && ce <= b {
                    // fully inside: drop
                } else if cs < a && ce > b {
                    // spans the range: keep both sides
                    let mut left = c.clone();
                    left.set_piece_of(&c, 0.0, a - cs);
                    left.duration = a - cs;
                    left.trans_out = None;
                    left.fade_out = 0.0;
                    left.clip_tail_anims();
                    if let Some(b) = &mut left.behavior {
                        b.out_style = crate::motion::Stage::None;
                    }
                    let mut right = c;
                    if let Some(b) = &mut right.behavior {
                        b.in_style = crate::motion::Stage::None;
                    }
                    right.typed_before(b - cs);
                    let cut = b - cs;
                    let whole = right.clone();
                    right.set_piece_of(&whole, cut, whole.duration);
                    right.src_in += cut * right.speed;
                    right.duration -= cut;
                    right.cut_head_anims(cut);
                    right.start = if ripple { a } else { b };
                    part(&mut right);
                    right.trans_in = None;
                    right.fade_in = 0.0;
                    out.push(left);
                    out.push(right);
                } else if cs < a {
                    // overlaps the start of the range: trim tail
                    let whole = c.clone();
                    let mut c = c;
                    c.set_piece_of(&whole, 0.0, a - cs);
                    c.duration = a - cs;
                    c.trans_out = None;
                    c.fade_out = 0.0;
                    c.clip_tail_anims();
                    out.push(c);
                } else {
                    // overlaps the end of the range: trim head
                    let mut c = c;
                    let cut = b - cs;
                    let whole = c.clone();
                    c.set_piece_of(&whole, cut, whole.duration);
                    c.src_in += cut * c.speed;
                    c.duration -= cut;
                    c.cut_head_anims(cut);
                    c.start = if ripple { a } else { b };
                    part(&mut c);
                    c.trans_in = None;
                    c.fade_in = 0.0;
                    out.push(c);
                }
            }
            // (less than one picture long: nothing that can be seen or heard,
            // and too short to be in a project)
            out.retain(|c| c.duration >= min);
            self.tracks[ti].clips = out;
        }
        // fresh ids for duplicated halves
        for ti in 0..self.tracks.len() {
            let mut seen = std::collections::HashSet::new();
            for ci in 0..self.tracks[ti].clips.len() {
                let id = self.tracks[ti].clips[ci].id;
                if !seen.insert(id) {
                    let nid = self.new_id();
                    self.tracks[ti].clips[ci].id = nid;
                }
            }
            self.tracks[ti].sort();
        }
        if ripple {
            self.markers.retain(|m| m.time < a || m.time >= b);
            for m in &mut self.markers {
                if m.time >= b {
                    m.time -= gap;
                }
            }
            for z in &mut self.zooms {
                if z.time >= b {
                    z.time -= gap;
                } else if z.time >= a {
                    z.time = a;
                }
            }
        }
    }

    /// Push everything at or after `t` later by `dur` (unlocked tracks).
    ///
    /// What spans `t` stays together with the rest: sound and video are cut
    /// there (their second half moves too), titles and pictures last longer.
    pub fn insert_gap(&mut self, t: f64, dur: f64) {
        let spanning: Vec<Id> = self.tracks.iter().filter(|tr| !tr.locked).flat_map(|tr| &tr.clips).filter(|c| c.start < t - 1e-6 && c.end() > t + 1e-6).map(|c| c.id).collect();
        let mut moved = std::collections::HashSet::new();
        let mut after = std::collections::HashSet::new();
        // (a group in which nothing is cut stays one)
        let cut: HashSet<Id> = spanning.iter().filter_map(|id| self.clip(*id)).map(|c| c.group).collect();
        for id in spanning {
            let timed = self.clip(id).and_then(|c| c.media_id()).and_then(|m| self.media(m)).is_some_and(|m| m.kind != MediaKind::Image);
            if !timed {
                if let Some(c) = self.clip_mut(id) {
                    c.duration += dur;
                }
            } else if self.split_clip(id, t).is_none()
                && let Some(c) = self.clip_mut(id)
                && t - c.start <= c.end() - t
            {
                // less than a frame of it lies before `t`: all of it moves
                moved.insert(id);
            }
        }
        for tr in self.tracks.iter_mut().filter(|tr| !tr.locked) {
            for c in tr.clips.iter_mut().filter(|c| c.start >= t - 1e-6 || moved.contains(&c.id)) {
                c.start += dur;
                after.insert(c.id);
            }
        }
        // what belonged together and lies on both sides now is two (a clip on
        // a locked track stays with what is before)
        let all = || self.tracks.iter().flat_map(|tr| &tr.clips);
        let ids = |on: bool| -> std::collections::BTreeSet<Id> { all().filter(|c| after.contains(&c.id) == on).flat_map(|c| [c.link, c.group]).filter(|l| *l != 0).collect() };
        let both: Vec<Id> = ids(true).intersection(&ids(false)).copied().collect();
        for l in both {
            let n = self.new_id();
            for c in self.tracks.iter_mut().flat_map(|tr| &mut tr.clips).filter(|c| after.contains(&c.id)) {
                c.link = if c.link == l { n } else { c.link };
                c.group = if c.group == l && cut.contains(&l) { n } else { c.group };
            }
        }
        self.tidy_groups();
        for z in &mut self.zooms {
            if z.time >= t {
                z.time += dur;
            }
        }
        for m in &mut self.markers {
            if m.time >= t {
                m.time += dur;
            }
        }
    }

    /// Is the clip on a locked track?
    pub fn is_locked(&self, id: Id) -> bool {
        self.find_clip(id).is_some_and(|(ti, _)| self.tracks[ti].locked)
    }

    /// Move a clip along its track, keeping its length: to `start` if it
    /// fits there, otherwise as far as its neighbours let it.
    /// Zooms that smart focus made for a recording go with it: `was` moved
    /// by `by`.
    pub(super) fn zooms_go(&mut self, was: &Clip, by: f64) {
        let ids = self.zooms_of(was);
        self.shift_zooms(&ids, by);
    }

    fn shift_zooms(&mut self, ids: &[Id], by: f64) {
        for z in self.zooms.iter_mut().filter(|z| ids.contains(&z.id)) {
            z.time = (z.time + by).max(0.0);
        }
        self.zooms.sort_by(|a, b| a.time.total_cmp(&b.time));
    }

    /// The zooms that smart focus made for this recording.
    fn zooms_of(&self, was: &Clip) -> Vec<Id> {
        let recorded = |p: &Project, c: &Clip| c.media_id().and_then(|m| p.media(m)).is_some_and(|m| m.cursor_log.is_some());
        if self.zooms.is_empty() || !recorded(self, was) {
            return vec![];
        }
        // (the last zoom out may be right at its end; when another one
        // begins there it is that one's)
        let next = self.tracks.iter().flat_map(|t| &t.clips).any(|c| c.id != was.id && (c.start - was.end()).abs() < 1e-3 && recorded(self, c));
        let end = if next { was.end() - 1e-6 } else { was.end() + 1e-6 };
        self.zooms.iter().filter(|z| z.auto && z.time >= was.start - 1e-6 && z.time <= end).map(|z| z.id).collect()
    }

    /// Several clips go: every zoom moves once, from where it was before.
    fn zooms_go_with(&mut self, clips: &[Clip], by: f64) {
        let ids: Vec<Id> = clips.iter().flat_map(|w| self.zooms_of(w)).collect();
        self.shift_zooms(&ids, by);
    }

    pub fn move_clip(&mut self, id: Id, start: f64) {
        let was = self.clip(id).cloned();
        self.move_only(id, start);
        if let (Some(w), Some(now)) = (was, self.clip(id).map(|c| c.start)) {
            self.zooms_go(&w, now - w.start);
        }
    }

    pub(super) fn move_only(&mut self, id: Id, start: f64) {
        let Some((ti, ci)) = self.find_clip(id) else { return };
        let c = &self.tracks[ti].clips[ci];
        let (old, dur) = (c.start, c.duration);
        let start = start.max(0.0);
        let to = if self.tracks[ti].fits(start, dur, Some(id)) {
            start
        } else {
            let others = || self.tracks[ti].clips.iter().filter(|o| o.id != id);
            let lo = others().filter(|o| o.end() <= old + 1e-6).map(|o| o.end()).fold(0.0, f64::max);
            let hi = others().filter(|o| o.start >= old + dur - 1e-6).map(|o| o.start).fold(f64::MAX, f64::min);
            start.clamp(lo, (hi - dur).max(lo))
        };
        self.tracks[ti].clips[ci].start = to;
        self.tracks[ti].sort();
    }

    /// Change a clip's speed so that it shows the same `src` seconds of its
    /// media. When it gets longer than the room it has, the clips after it on
    /// its track move along; nothing is ever cut off. Returns whether they
    /// had to.
    pub fn set_speed(&mut self, id: Id, src: f64, speed: f64) -> bool {
        let speed = speed.clamp(0.1, 16.0);
        let min = self.min_len();
        let Some((ti, ci)) = self.find_clip(id) else { return false };
        let was = self.tracks[ti].clips[ci].end();
        let c = &mut self.tracks[ti].clips[ci];
        c.speed = speed;
        c.duration = (src / speed).max(min);
        let (start, end) = (c.start, c.end());
        let next = self.tracks[ti].clips.iter().filter(|o| o.id != id && o.start > start).map(|o| o.start).fold(f64::MAX, f64::min);
        let push = end - next;
        // (one that came right after it still does when it gets shorter)
        let touched = (next - was).abs() < 1e-3;
        if push > 1e-9 || (touched && push < -1e-9) {
            for o in self.tracks[ti].clips.iter_mut().filter(|o| o.id != id && o.start > start) {
                o.start += push;
            }
        }
        self.fix_clip(id);
        push > 1e-9 || (touched && push < -1e-9)
    }

    /// Change the canvas size and keep everything where it is in the
    /// picture: positions and sizes scale along.
    pub fn resize_canvas(&mut self, w: u32, h: u32) {
        let (ow, oh) = (self.width.max(1) as f32, self.height.max(1) as f32);
        let (w, h) = (w.clamp(16, 7680) & !1, h.clamp(16, 4320) & !1);
        if (w, h) == (self.width, self.height) {
            return;
        }
        // sizes follow how big the main video fits on the canvas: that
        // depends on the canvas alone, not on the sizes tried on the way
        let aspect = self
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .filter_map(|c| c.media_id().and_then(|m| self.media(m)))
            .filter(|m| m.kind == MediaKind::Video && m.width > 0 && m.height > 0)
            .max_by_key(|m| (m.width as u64 * m.height as u64, m.id))
            .map(|m| m.width as f32 / m.height as f32)
            .unwrap_or(16.0 / 9.0);
        let fit = |w: f32, h: f32| (w / aspect).min(h);
        let k = fit(w as f32, h as f32) / fit(ow, oh);
        let px = |x: f32| (x - ow / 2.0) * k + w as f32 / 2.0;
        let py = |y: f32| (y - oh / 2.0) * k + h as f32 / 2.0;
        for c in self.tracks.iter_mut().flat_map(|t| &mut t.clips) {
            for x in std::iter::once(&mut c.xform).chain(c.end_xform.as_mut()) {
                (x.cx, x.cy, x.scale) = (px(x.cx), py(x.cy), x.scale * k);
            }
            let scale = c.xform.scale;
            if let ClipContent::Text(t) = &mut c.content
                && t.caption
            {
                t.wrap = caption_wrap(w, scale, t.padding);
            }
            for a in &mut c.anims {
                for s in std::iter::once(&mut a.to).chain(a.from.as_mut()) {
                    s.dx *= k;
                    s.dy *= k;
                }
            }
        }
        for z in &mut self.zooms {
            // (kept inside the canvas where it is used, so that going back
            // to the old size brings back the old zoom)
            (z.cx, z.cy) = (px(z.cx), py(z.cy));
        }
        (self.width, self.height) = (w, h);
    }

    /// The other clips that belong with this one.
    pub fn linked(&self, id: Id) -> Vec<Id> {
        let Some(link) = self.clip(id).map(|c| c.link).filter(|l| *l != 0) else { return vec![] };
        self.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.link == link && c.id != id).map(|c| c.id).collect()
    }

    /// The other clips of its group.
    pub fn grouped(&self, id: Id) -> Vec<Id> {
        let Some(g) = self.clip(id).map(|c| c.group).filter(|g| *g != 0) else { return vec![] };
        self.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.group == g && c.id != id).map(|c| c.id).collect()
    }

    pub fn group(&mut self, ids: &[Id]) {
        let g = self.new_id();
        for id in ids {
            if let Some(c) = self.clip_mut(*id) {
                c.group = g;
            }
        }
    }

    /// The groups these clips are in aren't groups any more.
    pub fn ungroup(&mut self, ids: &[Id]) {
        let gone: Vec<Id> = ids.iter().filter_map(|id| self.clip(*id)).map(|c| c.group).collect();
        for c in self.tracks.iter_mut().flat_map(|t| &mut t.clips).filter(|c| gone.contains(&c.group)) {
            c.group = 0;
        }
    }

    /// These clips and what was recorded together with them, with `groups`
    /// also the groups they are in. (The first stays the first.)
    pub fn company(&self, ids: &[Id], groups: bool) -> Vec<Id> {
        let mut own: HashMap<Id, (Id, Id)> = HashMap::new();
        // (links and groups have different numbers)
        let mut with: HashMap<Id, Vec<Id>> = HashMap::new();
        for c in self.tracks.iter().flat_map(|t| &t.clips) {
            let group = if groups { c.group } else { 0 };
            own.insert(c.id, (c.link, group));
            for k in [c.link, group].into_iter().filter(|k| *k != 0) {
                with.entry(k).or_default().push(c.id);
            }
        }
        let mut seen = HashSet::new();
        let mut all: Vec<Id> = ids.iter().copied().filter(|id| seen.insert(*id)).collect();
        let mut i = 0;
        while let Some(id) = all.get(i) {
            let (link, group) = own.get(id).copied().unwrap_or_default();
            for more in [link, group].into_iter().filter_map(|k| with.remove(&k)) {
                all.extend(more.into_iter().filter(|o| seen.insert(*o)));
            }
            i += 1;
        }
        all
    }

    /// Where these clips are after moving them by `by` seconds and `up`
    /// tracks. None: something is in the way, locked, or before the start.
    pub fn room_for(&self, ids: &[Id], by: f64, up: isize) -> Option<Vec<(Id, usize, f64)>> {
        let going: HashSet<Id> = ids.iter().copied().collect();
        let mut to = Vec::with_capacity(going.len());
        for (ti, t) in self.tracks.iter().enumerate() {
            let mut goes = t.clips.iter().filter(|c| going.contains(&c.id)).peekable();
            if goes.peek().is_none() {
                continue;
            }
            let at = ti.checked_add_signed(up).filter(|t| *t < self.tracks.len())?;
            if t.locked || self.tracks[at].locked {
                return None;
            }
            // (both in the order of time: one look at each is enough)
            let mut stay = self.tracks[at].clips.iter().filter(|c| !going.contains(&c.id)).peekable();
            for c in goes {
                let start = c.start + by;
                if start < -1e-6 {
                    return None;
                }
                while stay.next_if(|o| o.end() <= start + 1e-6).is_some() {}
                if stay.peek().is_some_and(|o| o.start < start + c.duration - 1e-6) {
                    return None;
                }
                to.push((c.id, at, start.max(0.0)));
            }
        }
        (to.len() == going.len()).then_some(to)
    }

    /// Move several clips at once, keeping their distances. Nothing moves
    /// when one of them has no room.
    pub fn move_several(&mut self, ids: &[Id], by: f64, up: isize) -> bool {
        let Some(to) = self.room_for(ids, by, up) else { return false };
        let to: Places = to.into_iter().map(|(id, at, start)| (id, (at, start))).collect();
        let mut went = vec![];
        for t in &self.tracks {
            went.extend(t.clips.iter().filter(|c| to.contains_key(&c.id)).cloned());
        }
        self.zooms_go_with(&went, by);
        for t in &mut self.tracks {
            t.clips.retain(|c| !to.contains_key(&c.id));
        }
        for mut c in went {
            let (at, start) = to[&c.id];
            c.start = start;
            self.tracks[at].clips.push(c);
        }
        for t in &mut self.tracks {
            t.sort();
        }
        true
    }

    /// Tracks that go along when time is put in or taken out of `track`:
    /// those with clips that belong with one on it (and so on).
    fn tied_to(&self, track: usize) -> HashSet<usize> {
        let mut ours = HashSet::from([track]);
        loop {
            let links: HashSet<Id> = ours.iter().flat_map(|t| &self.tracks[*t].clips).map(|c| c.link).filter(|l| *l != 0).collect();
            let more: HashSet<usize> = (0..self.tracks.len()).filter(|t| self.tracks[*t].clips.iter().any(|c| links.contains(&c.link))).collect();
            if more.is_subset(&ours) {
                return ours;
            }
            ours.extend(more);
        }
    }

    /// Is this a way the clips can stand? None is on top of another, and what
    /// was recorded together keeps its place to each other.
    fn possible(&self, to: &Places) -> bool {
        let mut tracks: Vec<Vec<(f64, f64)>> = vec![vec![]; self.tracks.len()];
        let mut by: HashMap<Id, f64> = HashMap::new();
        for (ti, t) in self.tracks.iter().enumerate() {
            for c in &t.clips {
                let (at, start) = to.get(&c.id).copied().unwrap_or((ti, c.start));
                if start < -1e-6 || to.contains_key(&c.id) && (t.locked || self.tracks[at].locked) {
                    return false;
                }
                if c.link != 0 && (by.entry(c.link).or_insert(start - c.start).to_owned() - (start - c.start)).abs() > 1e-6 {
                    return false;
                }
                tracks[at].push((start, start + c.duration));
            }
        }
        tracks.iter_mut().all(|t| {
            t.sort_by(|a, b| a.0.total_cmp(&b.0));
            t.windows(2).all(|w| w[0].1 <= w[1].0 + 1e-6)
        })
    }

    /// What was recorded with a clip that moves goes the same way (also
    /// when it begins a little earlier or later); `track` counts most.
    fn with_partners(&self, to: &mut Places, track: usize) {
        let mut by: HashMap<Id, f64> = HashMap::new();
        for ti in (0..self.tracks.len()).filter(|t| *t != track).chain([track]) {
            for c in self.tracks[ti].clips.iter().filter(|c| c.link != 0) {
                if let Some((_, start)) = to.get(&c.id) {
                    by.insert(c.link, start - c.start);
                }
            }
        }
        for (ti, t) in self.tracks.iter().enumerate() {
            for c in &t.clips {
                if let Some(d) = by.get(&c.link) {
                    let at = to.get(&c.id).map_or(ti, |x| x.0);
                    to.insert(c.id, (at, c.start + d));
                }
            }
        }
    }

    fn is_video(&self, c: &Clip) -> bool {
        !c.hide_video && c.media_id().and_then(|m| self.media(m)).is_some_and(|m| m.kind == MediaKind::Video)
    }

    /// A picture that fills most of the canvas: a slide or a photo, not a
    /// logo.
    fn is_slide(&self, c: &Clip) -> bool {
        let m = c.media_id().and_then(|m| self.media(m)).filter(|m| m.kind == MediaKind::Image && !c.hide_video);
        let part = |px: u32, of: u32| (px as f32 * c.xform.scale / of.max(1) as f32).min(1.0);
        m.is_some_and(|m| part(m.width, self.width) * part(m.height, self.height) > 0.4)
    }

    /// Can titles be about it?
    fn is_main(&self, c: &Clip) -> bool {
        self.is_video(c) || self.is_slide(c)
    }

    /// The video that a moment belongs to: the lowest one that is there.
    /// Without a video it is the lowest slide or photo.
    pub fn main_at(&self, t: f64) -> Option<&Clip> {
        let there = |c: &&Clip| t >= c.start - 1e-6 && t < c.end() - 1e-6;
        let all = || self.tracks.iter().flat_map(|x| &x.clips).filter(there);
        all().find(|c| self.is_video(c)).or_else(|| all().find(|c| self.is_slide(c)))
    }

    /// Where a moment goes after a change in time. It stays at the same
    /// moment of its video (see [`Self::main_at`]). Without one, or when that
    /// part is gone, it goes where `then` says.
    fn follow(&self, was: &Project, then: &dyn Fn(f64) -> f64, t: f64) -> f64 {
        // (the last zoom out can be right at the end of its video)
        let at_end = || was.tracks.iter().flat_map(|x| &x.clips).find(|c| was.is_main(c) && (t - c.end()).abs() < 1e-3);
        let Some(c) = was.main_at(t).or_else(at_end) else { return then(t) };
        let now = self.clip(c.id).map(|n| (n.start + (c.src_at(t) - n.src_in) / n.speed, n)).filter(|(x, n)| *x >= n.start - 1e-3 && *x <= n.end() + 1e-3);
        now.map_or_else(|| then(t), |(x, _)| x)
    }

    /// Title cards: texts and shapes between the clips of a track, with no
    /// video below them. They aren't about a video, but clips like the others.
    pub fn cards(&self) -> HashSet<Id> {
        let mut cards = HashSet::new();
        for (ti, t) in self.tracks.iter().enumerate().filter(|(_, t)| t.clips.iter().any(|c| c.media_id().is_some())) {
            let below = |c: &Clip| self.tracks[..ti].iter().flat_map(|x| &x.clips).any(|v| self.is_video(v) && c.start >= v.start - 1e-6 && c.start < v.end() - 1e-6);
            cards.extend(t.clips.iter().filter(|c| c.media_id().is_none() && !below(c)).map(|c| c.id));
        }
        cards
    }

    /// The project without its titles, arrows and captions (on tracks that
    /// aren't locked): they are put back by [`Self::titles_along`].
    fn without_titles(&self, but: &HashSet<Id>) -> Project {
        let mut p = self.clone();
        for t in p.tracks.iter_mut().filter(|t| !t.locked) {
            t.clips.retain(|c| c.media_id().is_some() || but.contains(&c.id));
        }
        p
    }

    /// What is left of a title when these stretches (the last one first) are
    /// taken out of the time.
    fn title_without(&mut self, c: &Clip, cuts: &[(f64, f64)]) -> Vec<Clip> {
        let mut t = self.tracks[0].clone();
        (t.locked, t.clips) = (false, vec![c.clone()]);
        let mut p = Project { tracks: vec![t], media: vec![], zooms: vec![], markers: vec![], next_id: self.next_id, ..self.clone_settings() };
        for (a, b) in cuts {
            p.cut_range(*a, *b, true);
        }
        self.next_id = p.next_id;
        // (a last bit of an arrow that nobody would see as one)
        p.tracks.remove(0).clips.into_iter().filter(|x| x.duration > 0.2 || x.duration >= c.duration - 1e-6).collect()
    }

    fn clone_settings(&self) -> Project {
        Project { width: self.width, height: self.height, fps: self.fps, ..Default::default() }
    }

    /// Titles go with the video they are about, whatever track they are on.
    /// A track with only titles on which they would end up on top of each
    /// other stays as it is: false.
    fn titles_along(&mut self, was: &Project, then: &dyn Fn(f64) -> f64, change: &Change) -> bool {
        let mut all = true;
        let mut elsewhere: Vec<(usize, Clip)> = vec![];
        for ti in 0..was.tracks.len() {
            let ours = |c: &Clip| c.media_id().is_none() && !change.done.contains(&c.id) && !change.gone.contains(&c.id);
            let old: Vec<Clip> = was.tracks[ti].clips.iter().filter(|c| ours(c)).cloned().collect();
            if was.tracks[ti].locked || old.is_empty() {
                continue;
            }
            let mut new = vec![];
            for c in &old {
                let main = was.main_at(c.start).map(|m| m.id);
                let to = self.follow(was, then, c.start);
                // (the last bits of a number)
                let to = if to.abs() < 1e-6 { 0.0 } else { to };
                if !change.cuts.is_empty() && (main.is_none_or(|m| change.gone.contains(&m)) || (to - then(c.start)).abs() < 1e-3) {
                    new.extend(self.title_without(c, &change.cuts));
                } else {
                    new.push(Clip { start: to, ..c.clone() });
                }
            }
            let mut rest: Vec<Clip> = self.tracks[ti].clips.iter().filter(|c| !ours(c)).cloned().collect();
            let fit = |a: &[Clip], b: &[Clip]| {
                let mut v: Vec<&Clip> = a.iter().chain(b).collect();
                v.sort_by(|a, b| a.start.total_cmp(&b.start));
                v.first().is_none_or(|c| c.start >= -1e-6) && v.windows(2).all(|w| w[0].end() <= w[1].start + 1e-6)
            };
            if fit(&rest, &new) {
                rest.extend(new);
            } else if rest.iter().all(|c| c.media_id().is_none()) && fit(&rest, &old) {
                rest.extend(old);
                all = false;
            } else {
                // (videos on the same track are where the title would be: it
                // gets another track)
                elsewhere.extend(new.into_iter().map(|c| (ti, c)));
            }
            self.tracks[ti].clips = rest;
            self.tracks[ti].sort();
        }
        for (ti, c) in elsewhere {
            self.place_clip(c, ti);
        }
        all
    }

    /// Zooms and markers after a change in time. Those of a part that is gone
    /// go with it; the view after it is what it was.
    fn marks_along(&mut self, was: &Project, then: &dyn Fn(f64) -> f64, change: &Change) {
        let gone = |t: f64| change.cuts.iter().any(|(a, b)| t >= a - 1e-6 && t < b - 1e-6) && was.main_at(t).is_some_and(|m| change.gone.contains(&m.id));
        self.zooms = was.zooms.iter().filter(|z| !gone(z.time)).map(|z| ZoomKey { time: self.follow(was, then, z.time).max(0.0), ..*z }).collect();
        self.markers = was.markers.iter().filter(|m| !gone(m.time)).map(|m| Marker { time: self.follow(was, then, m.time).max(0.0), ..m.clone() }).collect();
        self.zooms.sort_by(|a, b| a.time.total_cmp(&b.time));
        // where the last zoom before a moment ends up
        let view = |p: &Project, t: f64| p.zooms.iter().filter(|z| z.time < t - 1e-4).max_by(|a, b| a.time.total_cmp(&b.time)).map_or((1.0, 0.0, 0.0), |z| if z.scale < 1.01 { (1.0, 0.0, 0.0) } else { (z.scale, z.cx, z.cy) });
        // (the first one first: a later one goes by what is before it)
        for (a, b) in change.cuts.iter().rev() {
            let at = then(*a);
            let (is, want) = (view(self, at), view(was, *b));
            let same = (is.0 - want.0).abs() < 0.01 && (is.1 - want.1).abs() < 2.0 && (is.2 - want.2).abs() < 2.0;
            if !same && self.main_at(at + 1e-3).is_some() {
                let id = self.new_id();
                let (cx, cy) = if want.0 > 1.0 { (want.1, want.2) } else { (self.width as f32 / 2.0, self.height as f32 / 2.0) };
                // (before one that begins there itself: that counts)
                let i = self.zooms.iter().position(|z| z.time >= at - 1e-4).unwrap_or(self.zooms.len());
                let time = self.zooms.get(i).map_or(at, |z| z.time.min(at));
                self.zooms.insert(i, ZoomKey { id, time, ramp: 0.0, scale: want.0, cx, cy, auto: false });
            }
        }
    }

    /// Clips were moved from where they were in `was`: what is said about
    /// their video goes along. False: titles would have been on top of each
    /// other, and stayed.
    pub fn carry(&mut self, was: &Project, moved: &[Id]) -> bool {
        let change = Change { done: moved.iter().copied().chain(was.cards()).collect(), ..Default::default() };
        let along = self.titles_along(was, &|t| t, &change);
        self.marks_along(was, &|t| t, &change);
        along
    }

    /// Is the video that titles between `a` and `b` are about one of these?
    fn main_is(&self, a: f64, b: f64, which: &dyn Fn(&Clip) -> bool) -> bool {
        let there = |c: &&Clip| c.start < b - 1e-6 && c.end() > a + 1e-6;
        let all = || self.tracks.iter().flat_map(|t| &t.clips).filter(there);
        all().find(|c| self.is_video(c)).or_else(|| all().find(|c| self.is_slide(c))).is_some_and(which)
    }

    /// Put each clip where `to` says.
    fn put_at(&mut self, to: &Places) {
        let mut all = vec![];
        for t in &mut self.tracks {
            all.extend(t.clips.iter().filter(|c| to.contains_key(&c.id)).cloned());
            t.clips.retain(|c| !to.contains_key(&c.id));
        }
        for mut c in all {
            let (at, start) = to[&c.id];
            c.start = start.max(0.0);
            self.tracks[at].clips.push(c);
        }
        for t in &mut self.tracks {
            t.sort();
        }
    }

    /// A clip that is dropped on others goes in between them, at the cut
    /// nearest to `near`: what comes after makes room, and the place it came
    /// from closes. The time of that cut, the project after it, and whether
    /// its titles went along. None: it can't, or it is there already.
    pub fn fit_between(&self, id: Id, track: usize, near: f64) -> Option<(f64, Project, bool)> {
        let going: HashSet<Id> = self.linked(id).into_iter().chain([id]).collect();
        // (the titles are looked after at the end, unless it is about them)
        let media = |c: &Clip| c.media_id().is_some();
        let alone = !media(self.clip(id)?) && !self.tracks.get(track)?.clips.iter().any(media);
        let solid: HashSet<Id> = going.iter().copied().chain(self.cards()).collect();
        let q = if alone { self.clone() } else { self.without_titles(&solid) };
        let (from, ci) = q.find_clip(id)?;
        let all = || q.tracks.iter().flat_map(|t| &t.clips).filter(|c| going.contains(&c.id));
        let s = all().map(|c| c.start).fold(f64::MAX, f64::min);
        let e = all().map(|c| c.end()).fold(0.0, f64::max);
        let dur = e - s;
        let others: Vec<&Clip> = self.tracks[track].clips.iter().filter(|c| !going.contains(&c.id)).collect();
        let cut = others.iter().flat_map(|c| [c.start, c.end()]).min_by(|a, b| (a - near).abs().total_cmp(&(b - near).abs()))?;
        let mut ours = q.tied_to(track);
        ours.extend((0..q.tracks.len()).filter(|t| q.tracks[*t].clips.iter().any(|c| c.id != id && going.contains(&c.id))));
        let rest = || ours.iter().flat_map(|t| q.tracks[*t].clips.iter().map(move |c| (*t, c))).filter(|(_, c)| !going.contains(&c.id));
        // (a recording's sound may begin or end a few hundredths beside its picture)
        const NEAR: f64 = 0.1;
        let close = from == track && rest().all(|(_, c)| c.end() <= s + NEAR || c.start >= e - NEAR);
        let closed = |t: f64| if close && t >= e - NEAR { t - dur } else { t };
        let at = closed(cut);
        if from == track && (at - s).abs() < 1e-6 {
            return None;
        }
        let then = |t: f64| {
            let t = closed(t);
            if t >= at - NEAR { t + dur } else { t }
        };
        let mut to: Places = rest().filter(|(_, c)| (then(c.start) - c.start).abs() > 1e-9).map(|(ti, c)| (c.id, (ti, then(c.start)))).collect();
        q.with_partners(&mut to, track);
        for (ti, t) in q.tracks.iter().enumerate() {
            for c in t.clips.iter().filter(|c| going.contains(&c.id)) {
                to.insert(c.id, (if c.id == id { track } else { ti }, c.start - s + at));
            }
        }
        if !q.possible(&to) {
            return None;
        }
        let video = q.is_main(&q.tracks[from].clips[ci]) || others.iter().any(|c| q.is_main(c));
        let mut p = q;
        p.put_at(&to);
        let mut along = true;
        if !alone {
            let change = Change { done: solid, ..Default::default() };
            let then: &dyn Fn(f64) -> f64 = if video { &then } else { &|t| t };
            along = p.titles_along(self, then, &change);
            p.marks_along(self, then, &change);
        }
        Some((cut, p, along))
    }

    /// The empty time at `t` on a track, with a clip after it.
    pub fn gap_at(&self, track: usize, t: f64) -> Option<(f64, f64)> {
        let clips = &self.tracks.get(track)?.clips;
        if clips.iter().any(|c| c.start <= t && c.end() > t) {
            return None;
        }
        let b = clips.iter().map(|c| c.start).filter(|s| *s > t).min_by(f64::total_cmp)?;
        let a = clips.iter().map(|c| c.end()).filter(|e| *e <= t).fold(0.0, f64::max);
        (b - a > 1e-6).then_some((a, b))
    }

    /// Close it: what comes after moves up, with all that belongs with it.
    /// None: something is in the way there. False: the titles stayed, as
    /// they would have been on top of each other.
    pub fn close_gap(&mut self, track: usize, (a, b): (f64, f64)) -> Option<bool> {
        let then = |t: f64| if t >= b - 0.1 { t - (b - a) } else { t };
        let alone = self.tracks[track].clips.iter().all(|c| c.media_id().is_none());
        let cards = self.cards();
        let mut q = if alone { self.clone() } else { self.without_titles(&cards) };
        let after = q.tied_to(track).into_iter().flat_map(|t| q.tracks[t].clips.iter().map(move |c| (t, c))).filter(|(_, c)| c.start >= b - 0.1);
        let mut to: Places = after.map(|(t, c)| (c.id, (t, then(c.start)))).collect();
        q.with_partners(&mut to, track);
        if !q.possible(&to) {
            return None;
        }
        q.put_at(&to);
        let mut all = true;
        if !alone {
            let video = self.tracks[track].clips.iter().any(|c| self.is_main(c));
            let then: &dyn Fn(f64) -> f64 = if video { &then } else { &|t| t };
            let change = Change { done: cards, ..Default::default() };
            all = q.titles_along(self, then, &change);
            q.marks_along(self, then, &change);
        }
        *self = q;
        Some(all)
    }

    /// Everything from `from` on moves by `by`: these clips, and the zooms
    /// and markers there.
    pub fn push(&mut self, ids: &[Id], from: f64, by: f64) -> bool {
        let was = self.clone();
        if !self.move_several(ids, by, 0) {
            return false;
        }
        self.marks_along(&was, &|t| if t >= from - 1e-6 { t + by } else { t }, &Change::default());
        true
    }

    /// Something new at `t`, after all that was there: a zoom of before
    /// doesn't go on in it.
    pub fn end_zoom_at(&mut self, t: f64) {
        let (scale, ..) = self.zoom_at(t + 1e-6);
        let last = self.zooms.iter().map(|z| z.time).fold(f64::MIN, f64::max);
        let before = self.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.media_id().is_some()).all(|c| c.end() <= t + 0.1);
        if scale > 1.001 && last < t && before {
            let id = self.new_id();
            self.zooms.push(ZoomKey { id, time: t, ramp: 0.0, scale: 1.0, cx: self.width as f32 / 2.0, cy: self.height as f32 / 2.0, auto: false });
        }
    }

    /// A group of which only one clip is left isn't one.
    pub fn tidy_groups(&mut self) {
        let mut n: HashMap<Id, usize> = HashMap::new();
        for c in self.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.group != 0) {
            *n.entry(c.group).or_default() += 1;
        }
        for c in self.tracks.iter_mut().flat_map(|t| &mut t.clips).filter(|c| n.get(&c.group) == Some(&1)) {
            c.group = 0;
        }
    }

    /// These groups were cut at `t`: what is after it is a group of its own.
    pub fn part_groups(&mut self, groups: &HashSet<Id>, t: f64) {
        for g in groups.iter().filter(|g| **g != 0) {
            let new = self.new_id();
            for c in self.tracks.iter_mut().flat_map(|t| &mut t.clips).filter(|c| c.group == *g && c.start >= t - 1e-6) {
                c.group = new;
            }
        }
        self.tidy_groups();
    }

    /// Delete these clips and close the gaps, from the last to the first.
    /// What comes after them stays in step, on every track that is tied to
    /// theirs, and so do the titles about it.
    pub fn ripple_delete_several(&mut self, ids: &[Id]) -> Closed {
        let gone: HashSet<Id> = ids.iter().copied().collect();
        // tracks that are tied to each other by what is deleted
        let n = self.tracks.len();
        let mut tied: Vec<usize> = (0..n).collect();
        let mut linked: HashMap<Id, Vec<usize>> = HashMap::new();
        let links: HashSet<Id> = self.tracks.iter().flat_map(|t| &t.clips).filter(|c| gone.contains(&c.id) && c.link != 0).map(|c| c.link).collect();
        for (ti, t) in self.tracks.iter().enumerate() {
            for c in t.clips.iter().filter(|c| links.contains(&c.link)) {
                linked.entry(c.link).or_default().push(ti);
            }
        }
        for on in linked.values() {
            let to = on.iter().map(|t| tied[*t]).min().unwrap_or(0);
            let from: Vec<usize> = on.iter().map(|t| tied[*t]).collect();
            tied.iter_mut().filter(|t| from.contains(t)).for_each(|t| *t = to);
        }
        // everything goes first (the titles that stay are put back at the
        // end); then the gaps, from what was there before
        let before = self.clone();
        let cards = before.cards();
        let solid = |c: &Clip| c.media_id().is_some() || cards.contains(&c.id);
        let media = before.tracks.iter().flat_map(|t| &t.clips).any(|c| gone.contains(&c.id) && solid(c));
        if media {
            *self = self.without_titles(&cards);
        }
        for t in &mut self.tracks {
            t.clips.retain(|c| !gone.contains(&c.id));
        }
        let deleted = |c: &Clip| gone.contains(&c.id);
        let mut all = Closed::All;
        let mut cuts = vec![];
        for tie in 0..n {
            let ours: HashSet<usize> = (0..n).filter(|t| tied[*t] == tie).collect();
            let was: Vec<&Clip> = ours.iter().flat_map(|t| &before.tracks[*t].clips).filter(|c| deleted(c)).collect();
            // (titles that go with a video don't leave a gap of their own)
            if was.is_empty() || media && !was.iter().any(|c| solid(c)) {
                continue;
            }
            // (what belongs with a deleted clip and stays loses that piece)
            let rest: Vec<(Id, f64, f64)> = ours.iter().flat_map(|t| &before.tracks[*t].clips).filter(|c| !deleted(c) && (!media || solid(c))).map(|c| (c.link, c.start, c.end())).collect();
            let mut empty: Vec<(f64, f64)> = vec![];
            for c in &was {
                let mut free = vec![(c.start, c.end())];
                for (_, a, b) in rest.iter().filter(|r| c.link == 0 || r.0 != c.link) {
                    free = free.into_iter().flat_map(|(x, y)| [(x, y.min(*a)), (x.max(*b), y)]).filter(|(x, y)| y - x > 1e-6).collect();
                }
                empty.extend(free);
            }
            empty.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut gaps: Vec<(f64, f64)> = vec![];
            for (a, b) in empty {
                match gaps.last_mut() {
                    Some(g) if a <= g.1 + 1e-9 => g.1 = g.1.max(b),
                    _ => gaps.push((a, b)),
                }
            }
            for (a, b) in gaps.into_iter().rev() {
                if !self.take_out(&ours, a, b) {
                    all = Closed::GapStays;
                } else if media && before.main_is(a, b, &deleted) {
                    cuts.push((a, b));
                }
            }
        }
        if media {
            cuts.sort_by(|a: &(f64, f64), b| b.0.total_cmp(&a.0));
            let change = Change { done: cards.clone(), gone: gone.clone(), cuts: cuts.clone() };
            let then = |t: f64| cuts.iter().fold(t, |t, (a, b)| if t >= *b - 1e-6 { t - (b - a) } else { t.min(*a) });
            if !self.titles_along(&before, &then, &change) && all == Closed::All {
                all = Closed::TitlesStay;
            }
            self.marks_along(&before, &then, &change);
        }
        all
    }

    /// Take a stretch of time out of these tracks. What was recorded with
    /// something after it moves up on other tracks, too. False: it can't be
    /// done without something getting out of step, so nothing was.
    fn take_out(&mut self, ours: &HashSet<usize>, a: f64, b: f64) -> bool {
        // (sound that is locked can't come along with its picture)
        if ours.iter().any(|t| self.tracks[*t].locked && self.tracks[*t].clips.iter().any(|c| c.end() > a + 1e-6)) {
            return false;
        }
        let tied: HashSet<usize> = ours.iter().flat_map(|t| self.tied_to(*t)).filter(|t| !ours.contains(t)).collect();
        let mut p = self.clone();
        for (i, t) in p.tracks.iter_mut().enumerate() {
            t.locked |= !ours.contains(&i);
        }
        p.cut_range(a, b, true);
        for t in &tied {
            for c in p.tracks[*t].clips.iter_mut().filter(|c| c.start >= b - 0.1) {
                c.start -= b - a;
            }
        }
        for (t, l) in p.tracks.iter_mut().zip(&self.tracks) {
            t.locked = l.locked;
        }
        // is everything that was in step still so?
        let zero = |c: &Clip| c.start - c.src_in / c.speed;
        let was: HashMap<Id, f64> = self.tracks.iter().flat_map(|t| &t.clips).map(|c| (c.id, zero(c))).collect();
        let mut by: HashMap<Id, f64> = HashMap::new();
        let in_step = p.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.link != 0).all(|c| {
            let Some(z) = was.get(&c.id) else { return true };
            let d = zero(c) - z;
            (*by.entry(c.link).or_insert(d) - d).abs() < 1e-3
        });
        let room = tied.iter().all(|t| p.tracks[*t].clips.first().is_none_or(|c| c.start >= -1e-6) && p.tracks[*t].clips.windows(2).all(|w| w[0].end() <= w[1].start + 1e-6) && !(p.tracks[*t].locked && p.tracks[*t].clips != self.tracks[*t].clips));
        if !in_step || !room {
            return false;
        }
        (p.markers, p.zooms) = (self.markers.clone(), self.zooms.clone());
        *self = p;
        true
    }

    /// Let the clips that belong with this one go their own way.
    pub fn unlink(&mut self, id: Id) {
        let others = self.linked(id);
        // (the last one left belongs to nothing any more)
        let alone = if others.len() == 1 { others.first().copied() } else { None };
        for o in [Some(id), alone].into_iter().flatten() {
            if let Some(c) = self.clip_mut(o) {
                c.link = 0;
            }
        }
    }

    /// [`Self::split_clip`], and what belongs with it is cut there too.
    pub fn split_linked(&mut self, id: Id, t: f64) -> Option<Id> {
        let others: Vec<Id> = self.linked(id).into_iter().filter(|o| !self.is_locked(*o)).collect();
        let right = self.split_clip(id, t)?;
        let mut halves = vec![right];
        // (what starts after the cut goes with the second half)
        for o in others {
            if let Some(r) = self.split_clip(o, t) {
                halves.push(r);
            } else if self.clip(o).is_some_and(|c| c.start >= t - 0.05) {
                halves.push(o);
            }
        }
        if self.clip(id).is_some_and(|c| c.link != 0) {
            let link = self.new_id();
            for h in halves {
                if let Some(c) = self.clip_mut(h) {
                    c.link = link;
                }
            }
        }
        Some(right)
    }

    /// Move a clip to `start` on `track`; what belongs with it moves along
    /// on its own track. Nothing moves if one of them has no room.
    pub fn move_linked(&mut self, id: Id, start: f64, track: usize) -> bool {
        let Some(c) = self.clip(id) else { return false };
        let (by, dur) = (start - c.start, c.duration);
        if track >= self.tracks.len() || self.tracks[track].locked || start < -1e-9 {
            return false;
        }
        let others = self.linked(id);
        let going = |c: &Clip| c.id == id || others.contains(&c.id);
        let room = |tr: &Track, a: f64, d: f64| !tr.clips.iter().any(|o| !going(o) && o.start < a + d - 1e-6 && o.end() > a + 1e-6);
        if !room(&self.tracks[track], start, dur) {
            return false;
        }
        for tr in &self.tracks {
            for c in tr.clips.iter().filter(|c| others.contains(&c.id)) {
                let clash = std::ptr::eq(tr, &self.tracks[track]) && c.start + by < start + dur - 1e-6 && c.end() + by > start + 1e-6;
                if tr.locked || clash || c.start + by < -1e-6 || !room(tr, c.start + by, c.duration) {
                    return false;
                }
            }
        }
        let went: Vec<Clip> = std::iter::once(id).chain(others.iter().copied()).filter_map(|o| self.clip(o).cloned()).collect();
        self.zooms_go_with(&went, by);
        for o in &others {
            if let Some(c) = self.clip_mut(*o) {
                c.start = (c.start + by).max(0.0);
            }
        }
        if let Some(mut c) = self.remove_clip(id) {
            c.start = start.max(0.0);
            self.tracks[track].clips.push(c);
        }
        for t in &mut self.tracks {
            t.sort();
        }
        true
    }

    /// Delete a clip and close the gap; see [`Self::ripple_delete_several`].
    #[cfg(test)]
    pub fn ripple_delete_linked(&mut self, id: Id) {
        self.ripple_delete_several(&[id]);
    }

    /// Silence the audio in [a, b) on unlocked tracks: sound-bearing clips are
    /// split at the range edges and the middle pieces muted. Video is kept.
    pub fn silence_range(&mut self, a: f64, b: f64) {
        if b <= a {
            return;
        }
        let ids: Vec<Id> = self
            .tracks
            .iter()
            .filter(|t| !t.locked)
            .flat_map(|t| t.clips.iter())
            .filter(|c| c.start < b && c.end() > a)
            .filter(|c| c.media_id().and_then(|m| self.media(m)).map(|m| m.has_audio).unwrap_or(false))
            .map(|c| c.id)
            .collect();
        for id in ids {
            let mut mid = id;
            if let Some(r) = self.split_clip(id, a) {
                mid = r;
            }
            self.split_clip(mid, b);
            if let Some(c) = self.clip_mut(mid) {
                c.mute_audio = true;
            }
        }
    }

    /// Clamp a clip's start/duration so it doesn't overlap its neighbours
    /// or run past the end of its media.
    pub fn fix_clip(&mut self, id: Id) {
        let min = self.min_len();
        let Some((ti, ci)) = self.find_clip(id) else { return };
        let c = self.tracks[ti].clips[ci].clone();
        let media_max = c
            .media_id()
            .and_then(|m| self.media(m))
            .filter(|m| m.kind != MediaKind::Image)
            .map(|m| ((m.duration - c.src_in) / c.speed).max(min));
        let tr = &self.tracks[ti];
        let prev = tr.clips.iter().filter(|o| o.id != id && o.start < c.start + 1e-6).map(|o| o.end()).fold(0.0, f64::max);
        let next = tr.clips.iter().filter(|o| o.id != id && o.start >= c.start - 1e-6 && o.start > prev).map(|o| o.start).fold(f64::MAX, f64::min);
        let cm = &mut self.tracks[ti].clips[ci];
        cm.start = cm.start.max(prev);
        if next < f64::MAX && cm.start > next - min {
            cm.start = (next - min).max(prev);
        }
        let mut max_dur = next - cm.start;
        if let Some(md) = media_max {
            max_dur = max_dur.min(md);
        }
        cm.duration = cm.duration.min(max_dur).max(min.min(max_dur.max(0.0)));
        // transitions in + out must fit in the clip (trims, splits, speed)
        let d = cm.duration as f32;
        let tin = cm.trans_in.map(|t| t.duration).unwrap_or(0.0);
        let tout = cm.trans_out.map(|t| t.duration).unwrap_or(0.0);
        if tin + tout > d && tin + tout > 0.0 {
            let k = d / (tin + tout);
            if let Some(t) = &mut cm.trans_in {
                t.duration *= k;
            }
            if let Some(t) = &mut cm.trans_out {
                t.duration *= k;
            }
        }
        self.tracks[ti].sort();
    }
}
