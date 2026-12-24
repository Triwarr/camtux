//! Recording: the dialog, starting, looking after it, and putting it on the timeline.

use super::*;

pub enum RecState {
    Idle,
    Countdown(Instant),
    Starting,
    Recording(Box<Recording>),
    /// Going on after a pause.
    Resuming,
    Stopping,
}

/// How the question begins that comes while a recording runs.
pub(super) const RECORDING_BUT: &str = "CamTux is recording, but";

/// A finished recording: its files as they turn out to be.
pub(super) struct Arrived {
    pub(super) dir: PathBuf,
    pub(super) takes: Vec<(record::Take, Result<MediaItem, String>)>,
    pub(super) fps: u32,
}

/// Look for recordings a crash left behind, on a thread, in so many seconds.
pub(super) fn leftovers(root: PathBuf, ctx: egui::Context, secs: u64) -> Receiver<(Vec<RecordedFiles>, bool)> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(secs));
        let _ = tx.send(record::unfinished(&root));
        ctx.request_repaint();
    });
    rx
}

impl App {
    /// A recording is under way (or still being stopped and imported):
    /// switching projects now would lose it.
    pub fn recording_busy(&self) -> bool {
        !matches!(self.rec_state, RecState::Idle) || self.stop_rx.is_some() || self.rec_rx.is_some() || self.close_after_stop || !self.rec_imports.is_empty() || self.narration.is_some()
    }

    // ------------------------------------------------------------ recording

    pub fn open_record_dialog(&mut self) {
        if self.asking() {
            self.status = "Answer the open question first".into();
            return;
        }
        self.want_devices = true;
        self.screens = if record::is_wayland() { vec![] } else { crate::system::screens() };
        self.rec_dialog = true;
        #[cfg(target_os = "macos")]
        crate::mac::ask_early();
    }

    /// Look for microphones, outputs and cameras in the background.
    pub fn refresh_devices(&mut self, ctx: &egui::Context) {
        self.devices_asked = true;
        self.want_devices = false;
        if self.dev_rx.is_some() {
            return;
        }
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send([record::list_mics(), record::list_outputs(), record::list_webcams()]);
            ctx.request_repaint();
        });
        self.dev_rx = Some(rx);
    }

    pub fn begin_recording(&mut self) {
        // not while a question about this project is open (its answer may
        // quit or replace the project)
        if self.pending.is_some() || self.recover.is_some() {
            self.status = "Answer the open question before recording.".into();
            // (the shortcut works in any program: show where the question is)
            self.restore_window = true;
            return;
        }
        if self.recording_busy() {
            return;
        }
        // macOS asks its questions first, while CamTux is still to be seen
        #[cfg(target_os = "macos")]
        {
            use crate::mac::Ask;
            if self.mac_asks.is_some() {
                return;
            }
            if self.rec_settings.record_screen && !crate::mac::may_see_screen() {
                // (the system's own question is open now, too)
                self.error = Some(record::NO_SCREEN.into());
                return;
            }
            let s = &self.rec_settings;
            let ask = [(s.mic.is_some(), Ask::Microphone), (s.webcam.is_some(), Ask::Camera), (s.system_audio && crate::mac::version_is(14, 6), Ask::Sound)];
            if self.mac_ask(ask.into_iter().filter(|x| x.0).map(|x| x.1).collect(), Self::begin_recording) {
                return;
            }
        }
        self.rec_dialog = false;
        self.stop_playback();
        self.remember_settings();
        self.rec_troubles.clear();
        self.rec_after = None;
        self.rec_state = RecState::Countdown(Instant::now() + std::time::Duration::from_secs(self.rec_settings.countdown as u64));
    }

    /// Have macOS ask what it hasn't asked yet, while CamTux is still to be
    /// seen; `then` goes on after the answers. False: nothing to ask.
    #[cfg(target_os = "macos")]
    pub fn mac_ask(&mut self, what: Vec<crate::mac::Ask>, then: fn(&mut Self)) -> bool {
        let ask: Vec<_> = what.into_iter().filter(|a| crate::mac::undecided(*a)).collect();
        if ask.is_empty() {
            return false;
        }
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            for a in ask {
                let _ = crate::mac::may(a);
            }
            let _ = tx.send(());
        });
        self.mac_asks = Some((rx, then));
        true
    }

    pub(super) fn launch_recorder(&mut self) {
        crate::log::note(format!("recording starts: {} fps", self.rec_settings.fps));
        #[cfg(target_os = "macos")]
        if self.rec_settings.keys {
            crate::mac::note_layout();
        }
        let (tx, rx) = channel();
        let s = self.rec_settings.clone();
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| record::start(&s).map_err(|e| format!("{e:#}")))).unwrap_or_else(|_| Err("internal error".into()));
            let _ = tx.send(r);
        });
        self.rec_rx = Some(rx);
    }

    pub fn stop_recording(&mut self) {
        match self.rec_state {
            RecState::Recording(_) => {
                // (what was said at its start is over)
                if self.error.as_ref().is_some_and(|e| e.starts_with("CamTux is recording")) {
                    self.error = None;
                }
                let RecState::Recording(r) = std::mem::replace(&mut self.rec_state, RecState::Stopping) else { unreachable!() };
                let (tx, rx) = channel();
                std::thread::spawn(move || {
                    let _ = tx.send(r.stop());
                });
                self.stop_rx = Some(rx);
                // back at once: it shows that the recording is being finished
                self.restore_window = !self.close_after_stop;
            }
            RecState::Countdown(_) => {
                self.rec_state = RecState::Idle;
                self.status = "Recording cancelled".into();
            }
            // just begun: as soon as it runs
            RecState::Starting | RecState::Resuming if self.rec_after.is_none() => self.rec_after = Some(true),
            _ => {}
        }
    }

    /// Pause the recording, or go on with it.
    pub fn pause_recording(&mut self, ctx: &egui::Context) {
        let RecState::Recording(r) = &mut self.rec_state else { return };
        if !r.paused() {
            r.pause();
            crate::log::note("recording paused");
            // (nothing is recorded now, so the window may be seen: it shows
            // that the recording waits)
            self.restore_window = true;
            return;
        }
        let RecState::Recording(mut r) = std::mem::replace(&mut self.rec_state, RecState::Resuming) else { unreachable!() };
        crate::log::note("recording goes on");
        // the window goes first, so that it isn't in the recording
        let goes = self.rec_settings.minimize;
        if goes {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(if goes { 350 } else { 0 }));
            r.resume();
            let _ = tx.send(Ok(*r));
            ctx.request_repaint();
        });
        self.rec_rx = Some(rx);
    }

    /// Esc: call off a recording that is about to begin.
    pub(super) fn cancel_recording(&mut self) -> bool {
        match self.rec_state {
            RecState::Countdown(_) => {
                self.stop_recording();
                true
            }
            RecState::Starting => {
                self.rec_after = Some(false);
                true
            }
            _ => false,
        }
    }

    pub fn toggle_recording(&mut self) {
        match self.rec_state {
            // (the shortcut also ends a narration)
            RecState::Idle if self.narration.is_some() => self.stop_narration(),
            RecState::Idle if self.recording_busy() => self.rec_again = true,
            RecState::Idle => self.begin_recording(),
            RecState::Stopping => self.rec_again = true,
            _ => self.stop_recording(),
        }
    }

    /// Ctrl+R: choose what to record; stop when it runs.
    pub(super) fn record_key(&mut self) {
        if matches!(self.rec_state, RecState::Idle) {
            if self.recording_busy() {
                self.status = "Still busy with the last recording".into();
            } else {
                self.open_record_dialog();
            }
        } else {
            self.stop_recording();
        }
    }

    pub(super) fn poll_recording(&mut self, ctx: &egui::Context) {
        while let Ok(k) = self.hotkey_rx.try_recv() {
            match k {
                crate::system::Hot::Record => self.toggle_recording(),
                crate::system::Hot::Pause => self.pause_recording(ctx),
            }
        }
        while let Ok(cmd) = self.ipc_rx.try_recv() {
            match cmd.as_str() {
                "toggle" => self.toggle_recording(),
                "stop" => self.stop_recording(),
                "pause" => self.pause_recording(ctx),
                "start" => {
                    if matches!(self.rec_state, RecState::Idle) {
                        self.begin_recording()
                    }
                }
                // CamTux was started again: this one comes forward
                c => {
                    if !matches!(self.rec_state, RecState::Idle) {
                        self.status = "CamTux is recording. Open the file when that's done.".into();
                        continue;
                    }
                    self.restore_window = true;
                    if let Some(f) = c.strip_prefix("open ") {
                        self.open_files(f.lines().map(PathBuf::from).collect());
                    }
                }
            }
        }
        // (here: the recording window isn't drawn while CamTux is minimised)
        if let Some(rx) = &self.area_rx
            && let Ok(r) = rx.try_recv()
        {
            self.area_rx = None;
            self.restore_window = true;
            match r {
                Ok((w, h, rgba, desk)) => {
                    let img = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                    self.area_shot = Some((ctx.load_texture("desktop", img, egui::TextureOptions::LINEAR), desk));
                }
                Err(e) => self.status = e,
            }
        }
        // the shortcut was pressed while the last recording was being finished
        if self.rec_again && !self.recording_busy() {
            self.rec_again = false;
            self.begin_recording();
        }
        // brought back from the Dock by hand: egui doesn't notice by itself
        #[cfg(target_os = "macos")]
        if ctx.input(|i| i.viewport().minimized) == Some(true) {
            if crate::mac::in_the_dock() {
                self.was_in_dock = true;
            } else if std::mem::take(&mut self.was_in_dock) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        } else {
            self.was_in_dock = false;
        }
        if std::mem::take(&mut self.restore_window) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            #[cfg(target_os = "macos")]
            {
                self.front_by = Some(Instant::now() + std::time::Duration::from_secs(2));
            }
        }
        #[cfg(target_os = "macos")]
        if let Some((rx, then)) = &self.mac_asks {
            match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(200)),
                _ => {
                    let then = *then;
                    self.mac_asks = None;
                    then(self);
                }
            }
        }
        // (a window that is still on its way out of the Dock can't be focused)
        #[cfg(target_os = "macos")]
        if let Some(t) = self.front_by {
            if Instant::now() > t || ctx.input(|i| i.viewport().focused == Some(true)) {
                self.front_by = None;
            } else {
                crate::mac::come_forward();
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                ctx.request_repaint_after(std::time::Duration::from_millis(150));
            }
        }
        if let RecState::Countdown(until) = self.rec_state {
            if Instant::now() >= until {
                // the window goes first, so that it isn't in the recording
                // (on Wayland the desktop asks its question before)
                let goes = self.rec_settings.minimize && self.rec_settings.record_screen && !record::is_wayland();
                if goes {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                }
                self.rec_at = Some(Instant::now() + std::time::Duration::from_millis(if goes { 350 } else { 0 }));
                self.rec_state = RecState::Starting;
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        if self.rec_at.is_some_and(|t| Instant::now() >= t) {
            self.rec_at = None;
            // (stopping before anything was recorded is calling it off)
            if self.rec_after.take().is_some() {
                self.rec_state = RecState::Idle;
                self.status = "Recording cancelled".into();
                self.restore_window = true;
            } else {
                self.launch_recorder();
            }
        }
        if let Some(rx) = &self.rec_rx {
            let r = match rx.try_recv() {
                Ok(r) => Some(r),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(_) => Some(Err("internal error".into())),
            };
            if let Some(r) = r {
                self.rec_rx = None;
                match r {
                    Ok(rec) if self.rec_after == Some(false) => {
                        self.rec_after = None;
                        std::thread::spawn(move || rec.discard());
                        self.rec_state = RecState::Idle;
                        self.status = "Recording cancelled".into();
                        self.restore_window = true;
                    }
                    Ok(rec) if matches!(self.rec_state, RecState::Resuming) => {
                        self.rec_state = RecState::Recording(Box::new(rec));
                        if self.close_after_stop || self.rec_after.take().is_some() {
                            self.stop_recording();
                        }
                    }
                    Ok(rec) => {
                        let stop = self.close_after_stop || std::mem::take(&mut self.rec_after).is_some();
                        self.rec_troubles = rec.warnings.clone();
                        self.rec_state = RecState::Recording(Box::new(rec));
                        if stop {
                            self.stop_recording();
                        } else if !self.rec_troubles.is_empty() {
                            // something was asked for that isn't being
                            // recorded: say so now, not afterwards
                            self.restore_window = true;
                            self.error = Some(format!("{RECORDING_BUT} not everything you chose:\n\n{}\n\nGo on without it, or stop the recording and try again.", self.rec_troubles.join("\n")));
                        } else if self.rec_settings.minimize {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }
                    }
                    Err(e) => {
                        self.rec_state = RecState::Idle;
                        self.restore_window = true;
                        if self.rec_after.take() != Some(false) {
                            self.error = Some(format!("Recording could not start:\n{e}"));
                        }
                    }
                }
            }
        }
        if let Some(rx) = &self.stop_rx {
            match rx.try_recv() {
                Ok(files) => {
                    self.stop_rx = None;
                    self.rec_state = RecState::Idle;
                    let mut files = files;
                    files.troubles.splice(0..0, std::mem::take(&mut self.rec_troubles));
                    self.import_recording(files);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.stop_rx = None;
                    self.rec_state = RecState::Idle;
                    self.error = Some(format!("Something went wrong while the recording was finished. What there is of it is in {}.", self.rec_settings.out_root.display()));
                }
                Err(_) => {}
            }
        }
        // look after a recording that runs
        if self.rec_looked.elapsed() >= std::time::Duration::from_secs(1) {
            self.rec_looked = Instant::now();
            if let RecState::Recording(rec) = &mut self.rec_state {
                let news = rec.watch();
                // (what is missing is shown next to Stop, and told afterwards)
                if news.over {
                    self.stop_recording();
                }
            }
            if let Some(n) = &mut self.narration
                && let Some(c) = &mut n.child
                && matches!(c.try_wait(), Ok(Some(_)))
            {
                self.narration_broke();
            }
        }
        if let Some(rx) = &self.rec_done {
            match rx.try_recv() {
                Ok(a) => {
                    self.rec_done = None;
                    self.rec_imports.clear();
                    self.place_recording(a);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.rec_done = None;
                    self.rec_imports.clear();
                    self.error = Some("The recording could not be read. Its files are still in the recordings folder.".into());
                }
                Err(_) => ctx.request_repaint_after(std::time::Duration::from_millis(50)),
            }
        }
        // recordings a crash left behind
        if let Some(rx) = &self.leftovers_rx
            && let Ok((l, busy)) = rx.try_recv()
        {
            self.leftovers_rx = None;
            // (one that is being finished right now isn't left behind)
            let mine = self.recording_busy();
            let new: Vec<_> = l.into_iter().filter(|_| !mine).filter(|l| !self.leftovers.iter().any(|o| o.dir == l.dir)).collect();
            self.leftovers.extend(new);
            // (just after a crash its files are still being closed)
            if busy && self.leftover_looks < 5 {
                self.leftover_looks += 1;
                self.leftovers_rx = Some(leftovers(self.rec_settings.out_root.clone(), ctx.clone(), 4));
            }
        }
        // the computer stays awake for an export (a recording sees to that
        // itself)
        if self.exporting() != self.awake.is_some() {
            self.awake = self.exporting().then(|| crate::system::Awake::new("Making a video"));
        }
        // a question nobody can see: bring the window back
        let asking = self.asking();
        if asking && !self.was_asking && ctx.input(|i| i.viewport().minimized == Some(true)) {
            self.restore_window = true;
            ctx.request_repaint();
        }
        self.was_asking = asking;
        if matches!(self.rec_state, RecState::Recording(_) | RecState::Starting | RecState::Resuming) {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        if matches!(self.rec_state, RecState::Stopping) || self.importing > 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        // a recording has the processor to itself
        crate::proxy::hold(!matches!(self.rec_state, RecState::Idle));
        // …and so has a playback
        crate::proxy::rest(self.playing.is_some());
        if crate::proxy::status().0 > 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
    }

    /// What the canvas says while a recording that has just ended is on its
    /// way to the timeline.
    pub fn finishing(&self) -> Option<&'static str> {
        if matches!(self.rec_state, RecState::Stopping) {
            Some("Finalizing recording…")
        } else if !self.rec_imports.is_empty() {
            Some("Adding the recording to the timeline…")
        } else {
            None
        }
    }

    /// Read a recording's files, all of them, before any is put on the
    /// timeline.
    pub(super) fn import_recording(&mut self, f: RecordedFiles) {
        crate::log::note(format!("recording stopped: {} files, {} remarks", f.takes.len(), f.troubles.len()));
        self.rec_report.extend(f.troubles.iter().cloned());
        if f.takes.is_empty() {
            self.error = Some(format!("The recording produced no usable files ({}).\n{}", f.dir.display(), std::mem::take(&mut self.rec_report).join("\n")));
            record::mark_finished(&f.dir);
            return;
        }
        self.rec_imports = f.takes.iter().map(|t| t.file.clone()).collect();
        let fps = self.rec_settings.fps;
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            // (all at the same time: on a busy computer each takes seconds)
            let jobs: Vec<_> = f
                .takes
                .into_iter()
                .map(|t| {
                    let p = t.file.clone();
                    std::thread::spawn(move || {
                    let m = settle(
                        move || {
                            // GUI tests: a slow (or crashing) import, to
                            // exercise what waits for one
                            if std::env::var_os("CAMTUX_REC_TEST").is_some() {
                                if let Some(ms) = std::env::var("CAMTUX_TEST_IMPORT_DELAY_MS").ok().and_then(|v| v.parse::<u64>().ok()) {
                                    std::thread::sleep(std::time::Duration::from_millis(ms.min(30_000)));
                                }
                                if std::env::var_os("CAMTUX_TEST_IMPORT_PANIC").is_some() {
                                    panic!("test: import panics");
                                }
                            }
                            media::probe(&p, 0).map_err(|e| e.to_string())
                        },
                        || Err("CamTux couldn't read this file (its reader crashed)".into()),
                    );
                    (t, m)
                    })
                })
                .collect();
            let takes = jobs.into_iter().filter_map(|j| j.join().ok()).collect();
            let _ = tx.send(Arrived { dir: f.dir, takes, fps });
        });
        self.rec_done = Some(rx);
    }

    /// Put a recording on the timeline: everything at once, lined up, as one
    /// step to undo, and belonging together.
    pub(super) fn place_recording(&mut self, a: Arrived) {
        use record::Source;
        let mut takes = vec![];
        for (t, m) in a.takes {
            match m {
                Ok(m) => takes.push((t, m)),
                Err(e) => self.add_error(format!("{} could not be read:\n{e}", t.file.display())),
            }
        }
        if takes.is_empty() {
            return;
        }
        // an empty project becomes one for this recording
        let empty = self.project.tracks.iter().all(|t| t.clips.is_empty());
        let mut start = self.project.duration();
        // time counts from the first picture of the screen: what the others
        // recorded before it is left out
        let zero = takes.iter().filter(|(t, _)| t.source == Source::Screen).map(|(t, _)| t.offset).reduce(f64::min).unwrap_or(0.0);
        // a project from a template has a place for it
        let mut slot = None;
        if self.project.slot().is_some() {
            let long = takes.iter().map(|(t, m)| t.offset - zero + m.duration / t.speed).fold(0.05, f64::max);
            if let Some((at, ti)) = self.project.open_slot(long) {
                (start, slot) = (at, Some(ti));
            }
        }
        if empty {
            self.project.tracks.clear();
            if let Some((_, m)) = takes.iter().find(|(t, _)| t.source == Source::Screen).or(takes.iter().find(|(t, _)| t.source == Source::Camera)) {
                self.project.width = m.width.clamp(16, 7680) & !1;
                self.project.height = m.height.clamp(16, 4320) & !1;
                self.project.fps = a.fps.clamp(5, 120);
            }
        }
        let link = self.project.new_id();
        let mut screen = None;
        let mut added = vec![];
        let mut screens = vec![];
        let main = takes.iter().find(|(t, _)| t.source == Source::Screen).or(takes.iter().find(|(t, _)| t.source == Source::Camera)).map(|(t, _)| t.source);
        for source in Source::ALL {
            let ours: Vec<_> = takes.iter().filter(|(t, _)| t.source == source).cloned().collect();
            if ours.is_empty() {
                continue;
            }
            // (the next recording goes on where the last one is)
            let ti = slot.filter(|_| main == Some(source)).or_else(|| self.project.tracks.iter().position(|t| t.name == source.label() && !t.locked && !t.muted && !t.hidden && t.clips.iter().all(|c| c.end() <= start + 1e-6))).unwrap_or_else(|| {
                let ti = self.project.add_track();
                self.project.tracks[ti].name = source.label().into();
                ti
            });
            for (t, mut m) in ours {
                m.id = self.project.new_id();
                self.thumbs.remove(&m.id);
                self.peaks.remove(&m.id);
                self.project.media.push(m.clone());
                added.push(m.clone());
                let mut c = self.project.make_clip(ClipContent::Media { media_id: m.id }, start, m.duration / t.speed);
                c.speed = t.speed;
                c.link = link;
                let late = t.offset - zero;
                if late >= 0.0 {
                    c.start = start + late;
                } else {
                    c.src_in = (-late * t.speed).min(m.duration - 0.05).max(0.0);
                    c.duration = (m.duration - c.src_in) / t.speed;
                }
                if source == Source::Camera && takes.iter().any(|(t, _)| t.source == Source::Screen) {
                    let s = (self.project.width as f32 * 0.25) / m.width.max(1) as f32;
                    c.xform.scale = s;
                    c.xform.cx = self.project.width as f32 - m.width as f32 * s / 2.0 - 40.0;
                    c.xform.cy = self.project.height as f32 - m.height as f32 * s / 2.0 - 40.0;
                }
                // (a second piece after a hiccup never overlaps the first)
                if let Some(e) = self.project.tracks[ti].clips.iter().filter(|l| l.link == link).map(|l| l.end()).reduce(f64::max).filter(|e| *e > c.start) {
                    let cut = e - c.start;
                    c.start = e;
                    c.src_in += cut * c.speed;
                    c.duration -= cut;
                }
                if c.duration < 0.05 {
                    continue;
                }
                if screen.is_none() && source == Source::Screen {
                    screen = Some(c.id);
                }
                if source == Source::Screen {
                    screens.push(c.id);
                }
                let id = c.id;
                self.project.tracks[ti].clips.push(c);
                self.selected = Some(screen.unwrap_or(id));
            }
        }
        for m in added {
            self.spawn_assets(m);
        }
        for t in &mut self.project.tracks {
            t.sort();
        }
        let keys = self.show_keys(&screens, self.keys_all, self.keys_secs);
        record::mark_finished(&a.dir);
        self.playhead = start;
        self.reveal = true;
        self.status = format!("Recording saved in {}{}", a.dir.display(), if keys > 0 { format!("; its {keys} shortcuts are on the track \"{}\"", crate::keys::TRACK) } else { String::new() });
        if !self.rec_report.is_empty() {
            let t = std::mem::take(&mut self.rec_report).join("\n");
            self.add_error(format!("The recording is on the timeline, but:\n\n{t}"));
        }
    }

    pub(super) fn record_dialog_ui(&mut self, ui: &mut egui::Ui) {
        use egui::{Pos2, Sense, pos2};
        let dialog = self.plain_dialog("Where to save recordings");
        let s = &mut self.rec_settings;
        let wayland = record::is_wayland();
        let mut take_picture = false;
        egui::Grid::new("rec").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
            ui.label("Screen");
            ui.vertical(|ui| {
                ui.checkbox(&mut s.record_screen, "Record screen");
                ui.label(
                    RichText::new(if wayland {
                        "Wayland: your desktop will ask which screen or window to share."
                    } else {
                        "With the mouse pointer."
                    })
                    .small()
                    .weak(),
                );
            });
            ui.end_row();
            let screen_on = s.record_screen;
            if !wayland {
                ui.label("What");
                ui.add_enabled_ui(screen_on, |ui| ui.vertical(|ui| {
                    use record::Region;
                    let name = |r: Region| match r {
                        Region::Screen(n) => self.screens.get(n).or(self.screens.first()).map(|s| s.name.clone()).unwrap_or_else(|| "Whole screen".into()),
                        Region::All => "All screens together".into(),
                        Region::Area(..) => "An area".into(),
                    };
                    egui::ComboBox::from_id_salt("region").width(260.0).selected_text(name(s.region)).show_ui(ui, |ui| {
                        for i in 0..self.screens.len().max(1) {
                            ui.selectable_value(&mut s.region, Region::Screen(i), name(Region::Screen(i)));
                        }
                        // (on a Mac each screen is recorded by itself)
                        if self.screens.len() > 1 && !cfg!(target_os = "macos") {
                            ui.selectable_value(&mut s.region, Region::All, name(Region::All));
                        }
                        let area = matches!(s.region, Region::Area(..));
                        if ui.selectable_label(area, "An area").clicked() && !area {
                            let (x, y) = self.screens.first().map(|s| (s.area.0, s.area.1)).unwrap_or((0, 0));
                            let (w, h) = self.screens.iter().find(|s| (s.area.0, s.area.1) == (x, y)).map_or((1280, 720), |s| (s.area.2.min(1280), s.area.3.min(720)));
                            s.region = Region::Area(x, y, w & !1, h & !1);
                        }
                    });
                    if let Region::Area(x, y, w, h) = &mut s.region {
                        ui.horizontal(|ui| {
                            ui.add(crate::theme::num(x).prefix("x "));
                            ui.add(crate::theme::num(y).prefix("y "));
                            ui.add(crate::theme::num(w).prefix("w ").range(16..=8000));
                            ui.add(crate::theme::num(h).prefix("h ").range(16..=8000));
                        });
                        if self.area_rx.is_some() {
                            ui.label(RichText::new("Taking a picture of the screen…").weak());
                        } else if ui.button("Choose it on a picture of the screen").on_hover_text("CamTux steps aside for a moment and takes a picture").clicked() {
                            take_picture = true;
                        }
                        if let Some((tex, desk)) = &self.area_shot {
                            let k = (420.0 / desk.2.max(1) as f32).min((ui.ctx().content_rect().height() * 0.27).min((ui.ctx().content_rect().height() - 600.0).max(70.0)) / desk.3.max(1) as f32);
                            let (r, resp) = ui.allocate_exact_size(egui::vec2(desk.2 as f32 * k, desk.3 as f32 * k), Sense::click_and_drag());
                            ui.painter().image(tex.id(), r, egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::from_gray(130));
                            let at = |p: Pos2| ((desk.0 as f32 + (p.x - r.left()) / k).round() as i32, (desk.1 as f32 + (p.y - r.top()) / k).round() as i32);
                            if resp.dragged()
                                && let (Some(a), Some(b)) = (ui.input(|i| i.pointer.press_origin()), resp.interact_pointer_pos())
                            {
                                let (a, b) = (at(r.clamp(a)), at(r.clamp(b)));
                                (*x, *y) = (a.0.min(b.0), a.1.min(b.1));
                                (*w, *h) = (((a.0 - b.0).unsigned_abs() & !1).max(16), ((a.1 - b.1).unsigned_abs() & !1).max(16));
                            }
                            let sel = egui::Rect::from_min_size(r.min + egui::vec2((*x - desk.0) as f32 * k, (*y - desk.1) as f32 * k), egui::vec2(*w as f32 * k, *h as f32 * k)).intersect(r);
                            let uv = |p: Pos2| pos2((p.x - r.left()) / r.width(), (p.y - r.top()) / r.height());
                            ui.painter().image(tex.id(), sel, egui::Rect::from_min_max(uv(sel.min), uv(sel.max)), Color32::WHITE);
                            ui.painter().rect_stroke(sel, 0.0, egui::Stroke::new(1.5, REC_RED), egui::StrokeKind::Outside);
                            ui.label(RichText::new("Drag over the part to record").small().weak());
                        }
                    }
                }));
                ui.end_row();
            }
            ui.label("Frame rate");
            ui.add_enabled_ui(screen_on, |ui| {
                egui::ComboBox::from_id_salt("rfps").selected_text(format!("{} fps", s.fps)).show_ui(ui, |ui| {
                    for f in [15, 24, 30, 60] {
                        ui.selectable_value(&mut s.fps, f, format!("{f} fps"));
                    }
                });
            });
            ui.end_row();
            ui.label("Microphone");
            let cur = s
                .mic
                .as_ref()
                .and_then(|m| self.mics.iter().find(|x| &x.0 == m).map(|x| x.1.clone()).or(Some(m.clone())))
                .unwrap_or_else(|| "Off".into());
            egui::ComboBox::from_id_salt("mic").width(260.0).selected_text(cur).show_ui(ui, |ui| {
                ui.selectable_value(&mut s.mic, None, "Off");
                for (n, d) in &self.mics {
                    ui.selectable_value(&mut s.mic, Some(n.clone()), d);
                }
            });
            ui.end_row();
            ui.label("System audio");
            let cur = if !s.system_audio {
                "Off".to_string()
            } else {
                match &s.system_device {
                    None => "Default output".to_string(),
                    Some(d) => self.outputs.iter().find(|x| &x.0 == d).map(|x| x.1.clone()).unwrap_or_else(|| d.clone()),
                }
            };
            egui::ComboBox::from_id_salt("sysaudio").width(260.0).selected_text(cur).show_ui(ui, |ui| {
                if ui.selectable_label(!s.system_audio, "Off").clicked() {
                    s.system_audio = false;
                }
                if ui.selectable_label(s.system_audio && s.system_device.is_none(), "Default output").clicked() {
                    s.system_audio = true;
                    s.system_device = None;
                }
                for (n, d) in &self.outputs {
                    if ui.selectable_label(s.system_audio && s.system_device.as_ref() == Some(n), d).clicked() {
                        s.system_audio = true;
                        s.system_device = Some(n.clone());
                    }
                }
            });
            ui.end_row();
            ui.label("Camera");
            let cur = s
                .webcam
                .as_ref()
                .and_then(|m| self.webcams.iter().find(|x| &x.0 == m).map(|x| x.1.clone()).or(Some(m.clone())))
                .unwrap_or_else(|| "Off".into());
            egui::ComboBox::from_id_salt("cam").width(260.0).selected_text(cur).show_ui(ui, |ui| {
                ui.selectable_value(&mut s.webcam, None, "Off");
                for (n, d) in &self.webcams {
                    ui.selectable_value(&mut s.webcam, Some(n.clone()), d);
                }
            });
            ui.end_row();
            ui.label("Countdown");
            ui.add(crate::theme::slider(&mut s.countdown, 0..=10).suffix(" s"));
            ui.end_row();
            ui.label("Window");
            ui.checkbox(&mut s.minimize, "Minimise CamTux while recording");
            ui.end_row();
            // (an editable cursor layer needs X11's cursor images)
            if cfg!(target_os = "linux") && !record::is_wayland() {
                ui.label("Cursor");
                ui.add_enabled(screen_on, egui::Checkbox::new(&mut s.cursor_layer, "Editable cursor")).on_hover_text("Record the cursor as its own layer so you can resize, hide or smooth it later in Cursor Effects.");
                ui.end_row();
            }
            ui.label("Keys");
            ui.vertical(|ui| {
                ui.add_enabled(screen_on, egui::Checkbox::new(&mut s.keys, "Show keyboard shortcuts")).on_hover_text("Shortcuts like Ctrl+S that you press while recording come into the video as keycaps, on a track of their own. What you type is never written down: no letters, no passwords. The list stays in the recording's folder on this computer.");
                if s.keys {
                    ui.set_max_width(270.0);
                    ui.label(RichText::new(crate::keys::note().unwrap_or("Only shortcuts and keys like F5 and Esc, never what you type.")).small().weak());
                }
            });
            ui.end_row();
            ui.label("Save to");
            ui.horizontal(|ui| {
                ui.label(s.out_root.display().to_string());
                if ui.small_button("…").clicked()
                    && let Some(d) = dialog.set_directory(&s.out_root).pick_folder() {
                        s.out_root = d;
                    }
            });
            ui.end_row();
        });
        if take_picture {
            let (tx, rx) = channel();
            let ctx = ui.ctx().clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            std::thread::spawn(move || {
                // (until the window is out of the picture)
                std::thread::sleep(std::time::Duration::from_millis(if cfg!(target_os = "macos") { 1000 } else { 600 }));
                let _ = tx.send(record::picture_of_desktop());
                ctx.request_repaint();
            });
            self.area_rx = Some(rx);
        }
        ui.add_space(8.0);
        if crate::system::hotkey_works() {
            let pause = if crate::system::pause_key_works() { format!(" {} pauses.", crate::system::keys(crate::system::PAUSE_KEY)) } else { String::new() };
            ui.label(RichText::new(format!("Stop with the red button, or with {} in any program.{pause}", crate::system::keys(crate::system::HOTKEY))).small().weak());
        } else {
            ui.label(RichText::new("Stop with the red button or Ctrl+R in CamTux. To stop from any program, bind this command to a key in your desktop's settings:").small().weak());
            ui.horizontal(|ui| {
                let c = toggle_command();
                ui.label(RichText::new(&c).small().monospace());
                if ui.small_button("Copy").clicked() {
                    ui.ctx().copy_text(c);
                }
            });
        }
        ui.add_space(4.0);
        if ui.add(egui::Button::new(RichText::new("●  Start recording").color(Color32::WHITE).strong()).fill(REC_RED)).clicked() {
            self.begin_recording();
        }
    }
}
