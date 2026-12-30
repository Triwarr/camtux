//! Which video a clip shows right now: decoders kept, handed on and started early.

use super::*;

// ---------------------------------------------------------------- compositor

/// What a decoder has to deliver for a clip.
pub(super) struct Want {
    pub(super) proxy: Option<crate::proxy::Proxy>,
    pub(super) w: u32,
    pub(super) h: u32,
    pub(super) ds: f32,
    pub(super) fps: f64,
    pub(super) speed: f64,
}

impl Renderer {
    pub(super) fn video_frame(&mut self, clip_id: Id, m: &MediaItem, src_t: f64, ds: f32, fps: f64, speed: f64) -> Option<&Pixmap> {
        if self.given.is_some() {
            return self.given.as_ref()?.iter().find(|g| g.0 == clip_id).map(|g| &*g.1);
        }
        let want = self.want(m, ds, fps, speed);
        self.ready_decoder(clip_id, m, src_t, &want, false)?;
        let patience = Patience { deadline: self.deadline, give_up: self.give_up.clone() };
        let d = self.decoders.get_mut(&clip_id)?;
        d.frame_at(src_t, &patience, &mut self.waited);
        if d.next_idx == 0 && !d.eof && d.first_after.load(Ordering::Relaxed) == 0 {
            self.late = self.late.max(d.wanted.get_or_insert_with(Instant::now).elapsed().as_secs_f64());
        }
        let fr = d.have.then_some(&d.cur);
        if self.give_up.as_ref().is_some_and(|g| g()) {
            self.gave_up = true;
        }
        fr
    }

    /// What a decoder for this file has to deliver.
    pub(super) fn want(&self, m: &MediaItem, ds: f32, fps: f64, speed: f64) -> Want {
        let proxy = if self.preview { crate::proxy::ready(&m.path) } else { None };
        let (w, h) = dec_size(m, ds);
        // frames per second of the *source*: one for every frame shown (a
        // sped-up clip needs fewer, a slowed-down one can use more)
        Want { proxy, w, h, ds, fps: (fps / speed.max(0.01)).clamp(0.5, 480.0), speed: speed.max(0.01) }
    }

    pub(super) fn fits(&self, d: &VideoDecoder, m: &MediaItem, want: &Want) -> bool {
        if d.src != m.path || (d.fps - want.fps).abs() > 1e-6 {
            return false;
        }
        match &want.proxy {
            // (a copy that has just become ready is picked up at the next jump)
            Some(p) if d.w == p.w && d.h == p.h => true,
            // without a copy a restart is slow: rather a little soft for a moment
            _ if self.preview => d.w >= want.w * 11 / 20 && d.w <= want.w * 2 + 2,
            _ => d.w >= want.w && d.h >= want.h && d.w <= want.w * 8 / 5 + 2,
        }
    }

    /// Make sure the clip has a decoder that can show source time `src_t` big
    /// enough: the one it has, one a finished clip of the same file leaves
    /// behind, or a new one. `early`: for a clip that is still to come.
    pub(super) fn ready_decoder(&mut self, clip_id: Id, m: &MediaItem, src_t: f64, want: &Want, early: bool) -> Option<()> {
        let running = self.deadline.is_some();
        // how long this file takes to its first frame, as it turns out
        for d in self.decoders.values() {
            // (0: not yet; 1: noted already. It must never go back to 0, or
            // the reader would report the decoder's age as its start-up time)
            let ms = d.first_after.load(Ordering::Relaxed);
            if ms > 1 {
                // (only the newest counts, whatever size it was: one that was
                // slow because the computer was busy says nothing about now)
                self.startup.retain(|k, _| k.0 != d.src);
                self.startup.insert((d.src.clone(), d.w, d.h), ms as f64 / 1000.0);
                // (the first ones always, so that there is something to
                // compare with; then those that take long)
                static SAID: AtomicU32 = AtomicU32::new(0);
                if ms > 300 || SAID.fetch_add(1, Ordering::Relaxed) < 20 {
                    crate::log::note(format!("the first picture of a video ({}) came after {:.2} s", d.how(), ms as f64 / 1000.0));
                }
                d.first_after.store(1, Ordering::Relaxed);
            }
        }
        let had = self.decoders.get(&clip_id).map(|d| self.fits(d, m, want));
        let usable = had == Some(true) && self.decoders.get(&clip_id).is_some_and(|d| d.reaches(src_t) || (running && d.starting(src_t, want.speed)));
        if usable {
            return Some(());
        }
        let old = self.decoders.remove(&clip_id);
        // the clip before a cut has often just been here (never one that is
        // waiting for a clip of its own)
        let heir = if self.preview && !early {
            self.decoders
                .iter()
                .filter(|(id, d)| !self.active.contains(id) && d.next_idx > 0 && self.fits(d, m, want) && d.reaches(src_t))
                .min_by_key(|(_, d)| (d.index(src_t) - d.next_idx).abs())
                .map(|(id, _)| *id)
        } else {
            None
        };
        let mut d = match heir {
            Some(id) => self.decoders.remove(&id)?,
            None => {
                let (path, w, h) = match &want.proxy {
                    Some(p) => (&p.path, p.w, p.h),
                    // exact size first; if that keeps changing, a step up
                    None if had == Some(false) => {
                        let (w, h) = dec_size(m, step_scale(want.ds));
                        (&m.path, w, h)
                    }
                    None => (&m.path, want.w, want.h),
                };
                // while the clock runs, a decoder that starts here is late
                // before its first frame: start it where the playhead will be
                let lead = if running && !early {
                    (self.takes(m) * 1.25).clamp(0.25, MOST_LEAD) * want.speed
                } else {
                    0.0
                };
                let mut d = VideoDecoder::new(path, src_t.max(0.0) + lead, w, h, want.fps, self.realtime, self.read_ahead())?;
                d.src = m.path.clone();
                // (reading on is quicker than starting again: a lot, where
                // starting takes long)
                // (but never far: every picture in between is decoded)
                d.ahead = if want.proxy.is_some() { 0.75f64 } else { 3.0 }.max((self.takes(m) * 1.5).min(MOST_AHEAD)) * want.speed.max(1.0);
                d.lead = if early { 1e-3 } else { lead };
                d
            }
        };
        // meanwhile the last picture stays (never for a still picture: it
        // would be the wrong one)
        if let Some(mut o) = old.filter(|o| running && o.have && !d.have && o.src == d.src)
            && matches!(d.frames, Frames::Ahead(..))
        {
            std::mem::swap(&mut d.cur, &mut o.cur);
            d.have = true;
        }
        // none at all yet: rather than nothing (black), what another clip has
        // just shown of the same video around this moment
        if running
            && !early
            && !d.have
            && let Some(o) = self.decoders.values().find(|o| o.have && o.src == d.src && (o.w, o.h) == (d.w, d.h) && (o.start + (o.next_idx - 1) as f64 / o.fps - src_t).abs() < 2.0)
        {
            d.cur.data_mut().copy_from_slice(o.cur.data());
            d.have = true;
        }
        self.decoders.insert(clip_id, d);
        Some(())
    }

    /// How long this file takes to its first frame, in seconds.
    pub(super) fn takes(&self, m: &MediaItem) -> f64 {
        self.startup.iter().filter(|(k, _)| k.0 == m.path).map(|(_, s)| *s).reduce(f64::max).unwrap_or(0.2)
    }

    pub(super) fn read_ahead(&self) -> usize {
        match (self.preview, &self.give_up) {
            (true, _) => READ_AHEAD,
            // the exact picture: read on a thread, so it can be given up
            (false, Some(_)) => 1,
            // an export: every frame counts
            (false, None) => 0,
        }
    }

    /// Start a drawing that can be called off: it returns early, with
    /// whatever is there, once `give_up` says so.
    pub fn can_give_up(&mut self, give_up: Option<GiveUp>) {
        self.give_up = give_up;
        self.gave_up = false;
    }

    /// How long the last picture has been waiting for a video that hasn't
    /// begun to come, in seconds (0: nothing is late).
    pub fn late(&self) -> f64 {
        self.late
    }

    /// Let go of the decoders; pictures and fonts stay loaded.
    pub fn rest(&mut self) {
        self.rest_for(None);
    }

    /// The same, before playing from `t` on: those that are ready for a clip
    /// that comes later stay.
    pub fn rest_for(&mut self, next: Option<(&Project, f64)>) {
        self.late = 0.0;
        self.decoders.retain(|id, d| {
            next.is_some_and(|(p, t)| d.next_idx == 0 && !d.eof && p.clip(*id).is_some_and(|c| c.start > t && (d.start - c.src_at(c.start).max(0.0) - d.lead).abs() < 0.01 && d.lead < 0.01))
        });
        self.image_bad.clear();
        self.deadline = None;
    }

    /// Was the last drawing called off (so it isn't complete)?
    pub fn gave_up(&self) -> bool {
        self.gave_up
    }

    /// Time spent waiting for videos since this was last asked.
    pub fn take_waited(&mut self) -> std::time::Duration {
        std::mem::take(&mut self.waited)
    }

    /// Start decoding clips that are about to come up, so playback doesn't
    /// stop at the cut to wait for them.
    pub(super) fn prewarm(&mut self, p: &Project, t: f64, k: f32, z: f32, used: &mut Vec<Id>) {
        const AHEAD: f64 = 1.5;
        let slowest = self.startup.values().copied().fold(0.0, f64::max);
        let ahead = (slowest * 1.6 + 0.5).clamp(AHEAD, MOST_LEAD);
        let mut started = 0;
        for track in p.tracks.iter().filter(|tr| !tr.hidden) {
            for clip in track.clips.iter().filter(|c| !c.hide_video && c.start > t && c.start <= t + ahead) {
                let Some(m) = clip.media_id().and_then(|id| p.media(id)) else { continue };
                if m.kind == MediaKind::Image {
                    self.image(m);
                }
                if m.kind != MediaKind::Video {
                    continue;
                }
                let at = clip.xform_at(clip.start);
                let ds = (at.scale * k * z).min(1.0);
                let want = self.want(m, ds, p.fps as f64, clip.speed);
                let mine = self.decoders.contains_key(&clip.id);
                // a cut within one shot: the running decoder carries on (only
                // if the clip it belongs to ends there: one on another track
                // goes on needing it)
                let ends = |id: &Id| p.clip(*id).is_none_or(|c| c.end() <= clip.start + 1e-6);
                // (with a transition both are seen for a while: each needs
                // its own)
                let both = clip_behind(p, track, clip, clip.start).is_some();
                let carried = !mine
                    && !both
                    && self.decoders.iter().any(|(id, d)| {
                        d.next_idx > 0 && ends(id) && self.fits(d, m, &want) && {
                            let at = d.start + d.next_idx as f64 / d.fps;
                            let then = clip.src_at(clip.start);
                            then >= at - 0.05 && then <= at + (clip.start - t) * clip.speed + 0.3
                        }
                    });
                if !mine && (carried || started >= 2 || (clip.start > t + AHEAD && self.decoders.len() >= 8)) {
                    continue;
                }
                if !mine {
                    started += 1;
                    let _ = self.ready_decoder(clip.id, m, clip.src_at(clip.start), &want, true);
                }
                used.push(clip.id);
            }
        }
    }
}
