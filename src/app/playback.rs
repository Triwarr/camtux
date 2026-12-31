//! Playback: the one clock, starting, waiting, seeking, and the preview's picture.

use super::*;

/// Playback that is ready, or getting ready, before anyone has asked for it.
pub(super) struct Ahead {
    project: Arc<Project>,
    t: f64,
    width: u32,
    gate: Arc<Gate>,
    /// (see `App::sound_facts`)
    facts: Option<Receiver<()>>,
    /// The videos were asked for, too.
    picture: bool,
}

/// Look up what playing the sound of these files needs to know. (Never on
/// the window's own thread: it would stand still meanwhile.)
fn look_up(ask: Vec<PathBuf>) -> Receiver<()> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let jobs: Vec<_> = ask.into_iter().map(|p| std::thread::spawn(move || media::mono(&p))).collect();
        for j in jobs {
            let _ = j.join();
        }
        let _ = tx.send(());
    });
    rx
}

fn answered(rx: &Receiver<()>) -> bool {
    rx.try_recv() != Err(std::sync::mpsc::TryRecvError::Empty)
}

impl App {
    /// The playhead rests: open the videos and the sound for playing from
    /// there, so that Space plays at once. On a computer where that takes
    /// seconds it is done before anyone notices.
    pub(super) fn get_ready(&mut self, ctx: &egui::Context) {
        const RESTS: f64 = 0.3;
        const AWAY: f64 = 120.0;
        if ctx.input(|i| !i.events.is_empty()) {
            self.active = Instant::now();
        }
        // (nobody is there: let go of the files and the memory)
        let away = self.active.elapsed().as_secs_f64();
        if away > AWAY || self.export_job.is_some() || self.recording_busy() || self.narration.is_some() {
            self.not_ready();
            return;
        }
        if let Some(a) = &mut self.ahead {
            if a.facts.as_ref().is_some_and(answered) {
                a.facts = None;
                self.audio.ahead(&a.project, a.t, &a.gate);
            }
            // (first the picture that is to be seen now)
            if !a.picture && !self.preview.waiting() {
                a.picture = true;
                self.preview.ahead(a.project.clone(), a.t, a.gate.clone(), a.width);
            }
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(if a.facts.is_some() || !a.picture { 0.1 } else { AWAY - away + 0.5 }));
            return;
        }
        let end = self.project.duration();
        if end <= 0.0 {
            return;
        }
        let rests = self.still_since.elapsed().as_secs_f64();
        if rests < RESTS || ctx.input(|i| i.pointer.any_down()) {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64((RESTS - rests).max(0.05)));
            return;
        }
        // (at the end, Space plays from the beginning)
        let t = if self.playhead >= end - 0.01 { 0.0 } else { self.playhead };
        // three to wait for: picture, sound, and the user
        let gate = Gate::new(3);
        let project = Arc::new(self.project.clone());
        let ask = export::AudioPreview::unknown(&project, t);
        let facts = if ask.is_empty() {
            self.audio.ahead(&project, t, &gate);
            None
        } else {
            Some(look_up(ask))
        };
        self.ahead = Some(Ahead { project, t, width: self.preview_width, gate, facts, picture: false });
        ctx.request_repaint_after(std::time::Duration::from_millis(20));
    }

    /// Something has changed: what was made ready isn't it any more.
    pub(super) fn not_ready(&mut self) {
        if self.ahead.take().is_some() {
            self.audio.stop();
            self.preview.let_go();
        }
    }

    /// Close every video the preview has open.
    pub(super) fn let_files_go(&mut self) {
        self.stop_playback();
        self.not_ready();
        self.preview.close();
        // (a picture that was on its way is asked for again)
        self.last_sent = None;
    }

    // ------------------------------------------------------------ playback

    pub fn toggle_play(&mut self) {
        if self.narration.is_some() {
            self.stop_narration();
        } else if self.playing.is_some() {
            self.stop_playback();
        } else {
            let end = self.project.duration();
            if end <= 0.0 {
                return;
            }
            if self.playhead >= end - 0.01 {
                self.playhead = 0.0;
            }
            self.start_playback();
        }
    }

    pub(super) fn start_playback(&mut self) {
        self.play_from_here(true);
    }

    /// Start playing at the playhead, with or without the timeline's sound.
    pub fn play_from_here(&mut self, sound: bool) {
        self.sound_facts = None;
        self.follow = true;
        let now = Instant::now();
        let far = now + std::time::Duration::from_secs(24 * 3600);
        if sound && self.ahead.as_ref().is_some_and(|a| a.t == self.playhead && a.width == self.preview_width && *a.project == self.project)
            && let Some(a) = self.ahead.take()
        {
            self.preview.go(a.project.clone(), a.t, a.gate.clone(), a.width);
            // (while the facts aren't there, the sound is prepared after them)
            if a.facts.is_none() {
                self.audio.go();
            }
            self.sound_facts = a.facts;
            a.gate.arrive("asked", std::time::Duration::ZERO);
            self.play_base = Some((a.project.clone(), a.project));
            self.playing = Some((far, self.playhead));
            self.clock = Some(a.gate.clone());
            self.gate = Some((a.gate, now));
            return;
        }
        self.not_ready();
        let gate = Gate::new(if sound { 2 } else { 1 });
        if sound {
            let ask = export::AudioPreview::unknown(&self.project, self.playhead);
            if ask.is_empty() {
                self.audio.start(&self.project, self.playhead, &gate);
            } else {
                self.audio.stop();
                self.sound_facts = Some(look_up(ask));
            }
        }
        let p = Arc::new(self.project.clone());
        self.preview.play(p.clone(), self.playhead, gate.clone(), self.preview_width);
        self.play_base = Some((p.clone(), p));
        self.playing = Some((far, self.playhead));
        self.clock = Some(gate.clone());
        self.gate = Some((gate, now));
    }

    pub fn play_selection(&mut self) {
        if let Some((a, b)) = self.range {
            self.stop_playback();
            self.playhead = a;
            self.start_playback();
            self.play_until = Some(b);
        } else {
            self.status = "Hold Shift and drag over the row of times to select what to play".into();
        }
    }

    /// Approximate output level (0..1, linear) at the playhead from waveforms.
    pub fn level_at(&self, t: f64) -> f32 {
        let mut sum = 0.0f32;
        for tr in self.project.tracks.iter().filter(|t| !t.muted) {
            for c in tr.clips.iter().filter(|c| c.active_at(t) && !c.mute_audio) {
                let Some(mid) = c.media_id() else { continue };
                let Some(pk) = self.peaks.get(&mid) else { continue };
                let st = c.src_at(t);
                let i = (st * crate::media::PEAKS_PER_SEC) as usize;
                let v = pk.get(i.saturating_sub(2)..(i + 3).min(pk.len())).map(|s| s.iter().cloned().fold(0.0, f32::max)).unwrap_or(0.0);
                let lt = (t - c.start) as f32;
                let mut g = c.volume * c.env_gain(st);
                if c.fade_in > 0.0 {
                    g *= (lt / c.fade_in).min(1.0);
                }
                if c.fade_out > 0.0 {
                    g *= (((c.duration as f32) - lt) / c.fade_out).clamp(0.0, 1.0);
                }
                sum += v * v * g; // peaks are stored sqrt-scaled
            }
        }
        sum
    }

    /// Start playback again at the playhead, keeping Play-selection mode.
    pub fn restart_playback(&mut self) {
        let until = self.play_until;
        self.stop_playback();
        self.start_playback();
        self.play_until = until;
    }

    pub fn stop_playback(&mut self) {
        self.play_until = None;
        self.gate = None;
        self.clock = None;
        self.sound_facts = None;
        if self.playing.take().is_some() {
            // (on the picture that is seen, not somewhere in the middle of it)
            let (fps, end) = (self.project.fps.max(1) as f64, self.project.duration());
            if self.playhead < end - 1e-6 {
                self.playhead = (self.playhead * fps + 1e-6).floor() / fps;
            }
            self.audio.stop();
            self.preview.stop();
            self.last_sent = None;
        }
    }

    pub fn seek(&mut self, t: f64) {
        // (a narration is spoken over what plays: it isn't interrupted)
        if self.narration.is_some() {
            return;
        }
        let t = t.max(0.0);
        self.reveal = true;
        let was = self.playing.is_some();
        self.stop_playback();
        self.playhead = t;
        if was {
            self.start_playback();
        }
    }

    /// Move the playhead with the playback clock (and stop at the end).
    /// Runs from `logic` too, which keeps running while the window is
    /// minimised or hidden and `ui` doesn't.
    pub(super) fn advance_playhead(&mut self) {
        if let Some((gate, asked)) = &self.gate {
            if self.sound_facts.as_ref().is_some_and(answered) {
                self.sound_facts = None;
                self.audio.start(&self.project, self.playhead, gate);
            }
            // Something is stuck: better late than never. (Not too soon:
            // what isn't ready now would be late all along. While narrating
            // the voice is recorded already.)
            let most = if self.narration.is_some() { 6 } else { 45 };
            if gate.start().is_none() && asked.elapsed().as_secs() >= most {
                gate.force();
            }
            if let Some(start) = gate.start() {
                let clips = self.project.tracks.iter().map(|t| t.clips.len()).sum::<usize>();
                crate::log::note(format!("playback: ready after {:.2} s (at {:.0} s of {:.0}, {} tracks, {clips} clips, {} fps; {})", asked.elapsed().as_secs_f64(), self.playhead, self.project.duration(), self.project.tracks.len(), self.project.fps, gate.took()));
                self.gate = None;
                self.held = Some(Instant::now());
                if let Some(p) = &mut self.playing {
                    p.0 = start;
                }
                if let Some(n) = &mut self.narration {
                    n.began = start;
                }
            }
        }
        // A video that takes long to open, or sound that isn't there: the
        // clock waits for it, so that everything stays together. (Not all the
        // time, on a computer that can't keep up at all.)
        if self.playing.is_some()
            && self.gate.is_none()
            && self.narration.is_none()
            && self.held.is_none_or(|h| h.elapsed().as_secs_f64() > 4.0)
            && (self.preview.late() > 0.35 || self.audio.hungry())
        {
            crate::log::note(format!("playback waits: {}", if self.preview.late() > 0.35 { "a video isn't there yet" } else { "the sound ran dry" }));
            self.restart_playback();
            return;
        }
        if self.gate.is_none()
            && let (Some(p), Some(start)) = (&mut self.playing, self.clock.as_ref().and_then(|c| c.start()))
        {
            p.0 = start;
        }
        if let Some((clock, t0)) = self.playing {
            self.playhead = t0 + clock.elapsed().as_secs_f64();
            let end = self.play_until.unwrap_or(self.project.duration()).min(self.project.duration());
            if self.playhead >= end {
                self.playhead = end;
                self.stop_playback();
            }
        }
    }

    /// What the canvas is waiting for, when that takes longer than usual.
    pub fn taking_a_moment(&mut self) -> Option<&'static str> {
        if self.gate.as_ref().is_some_and(|(_, asked)| asked.elapsed().as_millis() > 400) {
            return Some("Getting ready to play…");
        }
        if self.playing.is_some() || !self.preview.waiting() || self.project.duration() <= 0.0 {
            self.picture_asked = None;
            return None;
        }
        let from = *self.picture_asked.get_or_insert_with(Instant::now);
        (from.elapsed().as_millis() > 500).then_some("Loading the picture…")
    }

    pub(super) fn update_preview(&mut self, ctx: &egui::Context) {
        if self.playing.is_some() {
            self.advance_playhead();
            ctx.request_repaint();
        }
        // (the working files are being deleted: Windows can't while one is open)
        if self.playing.is_none() && !self.cache_size.deleting.load(std::sync::atomic::Ordering::Relaxed) {
            let editing_zoom = self.selected_zoom.is_some() && self.left_tab == LeftTab::Zoom;
            // compare in place; only clone the project when it actually changed
            let stale = match &self.last_sent {
                Some((p, t, w, z)) => *t != self.playhead || *w != self.preview_width || *z != editing_zoom || **p != self.project,
                None => true,
            };
            if stale {
                self.not_ready();
                self.still_since = Instant::now();
                let sent = Arc::new(self.project.clone());
                let p = if editing_zoom {
                    let mut q = (*sent).clone();
                    q.zooms.clear();
                    Arc::new(q)
                } else {
                    sent.clone()
                };
                // at the very end, its last picture (not the black after it)
                let end = self.project.duration();
                let half = 0.5 / self.project.fps.max(1) as f64;
                let t = if end > half && self.playhead >= end - 1e-6 && self.playhead <= end + 0.02 { end - half } else { self.playhead };
                self.preview.still(p, t, self.preview_width);
                self.last_sent = Some((sent, self.playhead, self.preview_width, editing_zoom));
            }
            self.get_ready(ctx);
        } else if self.playing.is_some()
            && let Some((shown, heard)) = &mut self.play_base
        {
            // edits during playback: the picture follows at once…
            if **shown != self.project {
                let p = Arc::new(self.project.clone());
                self.preview.update(p.clone());
                *shown = p;
            }
            // …and the sound, if it changed, when the mouse lets go (it has
            // to start again for that)
            if !Arc::ptr_eq(shown, heard) && self.narration.is_none() && !ctx.input(|i| i.pointer.any_down()) {
                if crate::export::sounds_the_same(shown, heard) {
                    *heard = shown.clone();
                } else {
                    let playing = self.playing.filter(|_| self.gate.is_none() && self.play_until.is_none());
                    let q = shown.clone();
                    if playing.is_some_and(|(clock, t0)| self.audio.change(&q, t0, clock.elapsed().as_secs_f64())) {
                        *heard = q;
                    } else {
                        self.restart_playback();
                    }
                }
            }
        }
        if let Some(f) = self.preview.latest.lock().unwrap().as_ref()
            && f.serial != self.preview_serial {
                self.preview_serial = f.serial;
                let img = egui::ColorImage::from_rgba_premultiplied([f.w as usize, f.h as usize], &f.rgba);
                match &mut self.preview_tex {
                    Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                    None => self.preview_tex = Some(ctx.load_texture("preview", img, egui::TextureOptions::LINEAR)),
                }
            }
    }
}
