//! Recording: the dialog, starting, looking after it, and putting it on the timeline.

use super::*;

/// How much later than the screen a sound may begin for the recording to begin
/// with it, in seconds.
const MOMENT: f64 = 0.7;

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
    /// See `RecordedFiles`.
    pub(super) begins: f64,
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

/// So long before the end of the countdown the recorders are started.
const AHEAD: std::time::Duration = std::time::Duration::from_millis(2200);

const ON_SCREEN: &str = if cfg!(windows) {
    "A red frame around the area, and how long you have been recording. Neither is in the video."
} else if cfg!(target_os = "macos") {
    "A red frame around the area, and how long you have been recording. Neither is in the video: they are next to what you record. Recording all of your only screen? Then there is no room for them."
} else {
    "A red frame around the area, and how long you have been recording. Neither is in the video: they are next to what you record. Recording all of your only screen? Then the time is in the taskbar."
};

/// A window that is still there after this doesn't go: some desktops don't
/// minimise.
const GOES_WITHIN: std::time::Duration = std::time::Duration::from_secs(2);

/// So long a window that is minimised can still be seen on its way.
const SHRINKS: std::time::Duration = std::time::Duration::from_millis(350);

/// The last one is still being put away.
const SOON: &str = "Starting in a moment… (Esc: rather not)";

const WINDOW_GONE: &str = "The window you chose to record isn't there any more. Choose another one in the recording window.";

const WINDOW_STAYS: &str = "The window you chose to record didn't come out of the taskbar. Open it, and start again.";

const WINDOW_OFF: &str = "The window you chose to record lies outside the screen. Move it back, and start again.";

pub(super) const WINDOW_MOVED: &str = "The window was moved: counting once more";

/// A window that was chosen to be recorded.
pub(super) struct OneWindow {
    pub(super) id: u64,
    pub(super) title: String,
    /// What is recorded of the screen: where it is, or was when it began.
    pub(super) part: crate::windows::Part,
    /// It was brought out of the taskbar just now.
    brought: bool,
    looked: Instant,
    /// How often it counted once more, because the window was moved.
    moved: u8,
    /// It has been closed since it was chosen.
    gone: bool,
}

#[cfg(test)]
impl OneWindow {
    pub(super) fn at(id: u64, part: crate::windows::Part) -> Self {
        Self { id, title: "A window".into(), part, brought: false, looked: Instant::now(), moved: 0, gone: false }
    }
}

const NOT_AGAIN: &str = "No new recording, then";

/// So long before the recording begins the countdown is gone, and CamTux's
/// window begins to go: neither is part of the video. (Desktops let a window
/// shrink or fly away, a Mac takes longest.)
/// (Without the screen nothing of it can be seen.)
fn before(goes: bool, screen: bool) -> std::time::Duration {
    std::time::Duration::from_millis(if !screen { 0 } else if !goes { 200 } else if cfg!(target_os = "macos") { 650 } else { 500 })
}

/// What can be recorded of that window, where it is now.
fn place_of(id: u64) -> Result<crate::windows::Part, &'static str> {
    let w = crate::windows::find(id).ok_or(WINDOW_GONE)?;
    if w.away {
        return Err(WINDOW_STAYS);
    }
    let screens: Vec<_> = crate::system::screens().iter().map(|s| s.area).collect();
    let part = crate::windows::recordable(w.area, &screens).ok_or(WINDOW_OFF)?;
    #[cfg(target_os = "macos")]
    let part = super::area::on_one_screen(part, &screens);
    Ok(part)
}

/// A title that fits in a list.
fn short(title: &str) -> String {
    let one = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= 48 { one } else { format!("{}…", one.chars().take(46).collect::<String>().trim_end()) }
}

impl App {
    /// A recording is under way (or still being stopped and imported):
    /// switching projects now would lose it.
    pub fn recording_busy(&self) -> bool {
        !matches!(self.rec_state, RecState::Idle) || self.rec_ready.is_some() || self.rec_gone.is_some() || self.stop_rx.is_some() || self.rec_rx.is_some() || self.close_after_stop || !self.rec_imports.is_empty() || self.narration.is_some()
    }

    // ------------------------------------------------------------ recording

    pub fn open_record_dialog(&mut self) {
        if self.asking() {
            self.status = "Answer the open question first".into();
            return;
        }
        self.rec_naming = None;
        self.want_devices = true;
        self.screens = if record::is_wayland() { vec![] } else { crate::system::screens() };
        self.rec_dialog = true;
        self.rec_opened += 1;
        if let Some(w) = &mut self.rec_window {
            w.moved = 0;
        }
        record::prepare(&self.to_record());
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
        #[cfg(target_os = "macos")]
        self.area_on_one_screen();
        // not while a question about this project is open (its answer may
        // quit or replace the project)
        if self.pending.is_some() || self.recover.is_some() {
            self.status = "Answer the open question before recording.".into();
            // (the shortcut works in any program: show where the question is)
            self.restore_window = true;
            return;
        }
        if self.recording_busy() {
            // (the last one was called off just now: as soon as it is gone)
            if matches!(self.rec_state, RecState::Idle) && (self.rec_gone.is_some() || self.rec_rx.is_some()) {
                self.rec_again = true;
                self.rec_dialog = false;
                self.status = SOON.into();
            }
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
        // (for packaging/try-record.py: the window with this in its title)
        if std::env::var_os("CAMTUX_REC_TEST").is_some()
            && let Ok(t) = std::env::var("CAMTUX_TRY_WINDOW")
        {
            let found = crate::windows::all().into_iter().find(|w| w.title.contains(&t));
            crate::log::note(format!("the window to record: {found:?}"));
            self.rec_window = found.map(|w| OneWindow { id: w.id, title: w.title, part: w.area, brought: false, looked: Instant::now(), moved: 0, gone: false });
        }
        let mut moment = std::time::Duration::ZERO;
        if self.rec_settings.record_screen
            && let Some(w) = &mut self.rec_window
        {
            w.brought = false;
            let id = w.id;
            match crate::windows::find(id) {
                None => return self.no_window(WINDOW_GONE),
                Some(now) if now.away => {
                    // (it takes a moment to come out of the taskbar)
                    crate::windows::raise(id);
                    (w.brought, w.looked) = (true, Instant::now());
                    moment = std::time::Duration::from_millis(700);
                }
                Some(_) => _ = self.follow_window(),
            }
        }
        // (the recorder has the microphone to itself)
        self.hearing = Default::default();
        self.rec_dialog = false;
        record::prepare(&self.to_record());
        self.stop_playback();
        self.remember_settings();
        self.rec_troubles.clear();
        self.rec_after = None;
        // everything runs already when the countdown is over: a microphone can
        // take a second to wake up, and starting a program five. (On Wayland
        // the desktop asks its question first, and then it counts.)
        let long = std::time::Duration::from_secs(self.rec_settings.countdown as u64).max(moment);
        let asks = record::is_wayland() && self.rec_settings.record_screen;
        self.rec_ready = None;
        self.rec_at = Some(Instant::now() + if asks { Default::default() } else { long.saturating_sub(AHEAD).max(moment) });
        self.rec_state = if asks { RecState::Starting } else { RecState::Countdown(Instant::now() + long) };
    }

    /// The settings with the place of the chosen window in them.
    pub(super) fn to_record(&self) -> RecordSettings {
        let mut s = self.rec_settings.clone();
        // (what is typed can lie half outside the screens: the frame has to
        // be around what is really recorded)
        let part = match (&self.rec_window, s.region) {
            (Some(w), _) => w.part,
            (None, record::Region::Area(x, y, w, h)) => record::on_the_desktop((x, y, w, h), &crate::system::screens()),
            _ => return s,
        };
        s.region = record::Region::Area(part.0, part.1, part.2, part.3);
        s
    }

    /// See where the chosen window is now: that part of the screen is
    /// recorded. (Until the recorders start: from then on it stays.)
    fn follow_window(&mut self) -> Result<(), &'static str> {
        let Some(w) = &mut self.rec_window else { return Ok(()) };
        let part = place_of(w.id)?;
        if w.part != part {
            w.part = part;
            // (the frame is somewhere else now)
            self.marks = None;
        }
        Ok(())
    }

    /// The chosen window can't be recorded: say why, and let choose again.
    fn no_window(&mut self, why: &str) {
        if why == WINDOW_GONE {
            self.rec_window = None;
        }
        self.error = Some(why.into());
        self.rec_dialog = true;
        self.restore_window = true;
    }

    /// The recorders are about to start (`false`), or to begin (`true`): the
    /// chosen window has to be there, and still in its place.
    fn window_ready(&mut self, runs: bool) -> bool {
        let Some(w) = self.rec_window.as_mut().filter(|_| self.rec_settings.record_screen) else { return true };
        if !runs {
            let (brought, long) = (w.brought, w.looked.elapsed().as_secs() >= 3);
            match self.follow_window() {
                Ok(()) => {}
                // (it is still on its way out of the taskbar)
                Err(WINDOW_STAYS) if brought && !long => {
                    self.rec_at = Some(Instant::now() + std::time::Duration::from_millis(150));
                    return false;
                }
                Err(why) => {
                    self.call_off();
                    self.no_window(why);
                    return false;
                }
            }
            // (when it came out of the taskbar it lies on the countdown)
            self.restore_window |= self.rec_window.as_mut().is_some_and(|w| std::mem::take(&mut w.brought));
            return true;
        }
        let again = match place_of(w.id) {
            // (one that never stands still is recorded where it was)
            Ok(p) if p == w.part || w.moved >= 5 => {
                w.moved = 0;
                return true;
            }
            Ok(_) => {
                w.moved += 1;
                true
            }
            Err(why) => {
                self.call_off();
                self.no_window(why);
                false
            }
        };
        if again {
            self.call_off();
            self.begin_recording();
            self.status = WINDOW_MOVED.into();
        }
        false
    }

    /// The windows to choose from, looked up again now and then.
    fn windows_ui(&mut self, ui: &mut egui::Ui) {
        if self.windows.1.is_none_or(|t| t.elapsed().as_millis() > 1500) {
            self.windows = (crate::windows::all(), Some(Instant::now()));
        }
        ui.separator();
        if self.windows.0.is_empty() {
            ui.label(RichText::new("No other windows are open").small().weak());
            return;
        }
        ui.label(RichText::new("One window").small().weak());
        let chosen = self.rec_window.as_ref().map(|w| w.id);
        let mut new = None;
        let screens: Vec<_> = self.screens.iter().map(|s| s.area).collect();
        for w in &self.windows.0 {
            if ui.selectable_label(chosen == Some(w.id), short(&w.title)).on_hover_text(&w.title).clicked() {
                new = Some(w.clone());
            }
        }
        if let Some(w) = new
            && let Some(part) = crate::windows::recordable(w.area, &screens)
        {
            self.rec_window = Some(OneWindow { id: w.id, title: w.title, part, brought: false, looked: Instant::now(), moved: 0, gone: false });
        }
    }

    /// The countdown is called off.
    fn call_off(&mut self) {
        self.rec_at = None;
        if self.error.as_ref().is_some_and(|e| e.starts_with("CamTux is recording")) {
            self.error = None;
        }
        if let RecState::Recording(r) = std::mem::replace(&mut self.rec_state, RecState::Idle) {
            self.discard(*r);
        } else if let Some(r) = self.rec_ready.take() {
            self.discard(*r);
        } else if self.rec_rx.is_some() {
            // (as soon as it runs)
            self.rec_after = Some(false);
        }
        self.rec_state = RecState::Idle;
        self.status = "Recording cancelled".into();
        self.restore_window = true;
    }

    /// Away with it. (CamTux doesn't close before its files are gone.)
    fn discard(&mut self, r: record::Recording) {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            r.discard();
            let _ = tx.send(());
        });
        self.rec_gone = Some(rx);
    }

    /// The countdown is all but over, and everything runs: it begins at
    /// `until`, or a moment from now when that took longer.
    fn go(&mut self, mut rec: Box<record::Recording>, until: Instant, ctx: &egui::Context) {
        self.rec_troubles = rec.warnings.clone();
        let screen = self.rec_settings.record_screen;
        let goes = self.rec_settings.minimize && screen && self.rec_troubles.is_empty();
        // (when it all took long the computer is busy: the window needs longer)
        let late = if Instant::now() > until && goes { std::time::Duration::from_millis(200) } else { Default::default() };
        rec.go(until.max(Instant::now() + before(goes, screen) + late));
        self.rec_state = RecState::Recording(rec);
        // (first, while CamTux still has the say about who is in front)
        if screen
            && let Some(w) = &self.rec_window
        {
            crate::windows::raise(w.id);
        }
        self.rec_clear = None;
        if goes {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            // (a busy computer takes longer than planned: then it begins later)
            let (tx, rx) = channel();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(crate::windows::wait_until_gone(GOES_WITHIN));
                ctx.request_repaint();
            });
            self.rec_clear = Some(rx);
        } else if !self.rec_troubles.is_empty() {
            // something was asked for that isn't being recorded: say so now,
            // not afterwards
            self.restore_window = true;
            self.error = Some(format!("{RECORDING_BUT} not everything you chose:\n\n{}\n\nGo on without it, or stop the recording and try again.", self.rec_troubles.join("\n")));
        }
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
        let s = self.to_record();
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| record::start(&s).map_err(|e| format!("{e:#}")))).unwrap_or_else(|_| Err("internal error".into()));
            let _ = tx.send(r);
        });
        self.rec_rx = Some(rx);
    }

    pub fn stop_recording(&mut self) {
        if matches!(&self.rec_state, RecState::Recording(r) if r.waits()) {
            return self.call_off();
        }
        self.end_recording();
    }

    fn end_recording(&mut self) {
        match &self.rec_state {
            RecState::Recording(_) => {
                // (what was said at its start is over)
                if self.error.as_ref().is_some_and(|e| e.starts_with("CamTux is recording")) {
                    self.error = None;
                }
                let RecState::Recording(mut r) = std::mem::replace(&mut self.rec_state, RecState::Stopping) else { unreachable!() };
                self.rec_off = (!self.close_after_stop).then(|| r.when_off());
                let (tx, rx) = channel();
                std::thread::spawn(move || {
                    let _ = tx.send(r.stop());
                });
                self.stop_rx = Some(rx);
                // (CamTux comes back as soon as it isn't in the last pictures
                // any more, and shows that the recording is being finished)
            }
            RecState::Countdown(_) | RecState::Starting => self.call_off(),
            // just going on: as soon as it runs
            RecState::Resuming if self.rec_after.is_none() => self.rec_after = Some(true),
            _ => {}
        }
    }

    /// Pause the recording, or go on with it.
    pub fn pause_recording(&mut self, ctx: &egui::Context) {
        let RecState::Recording(r) = &mut self.rec_state else { return };
        if !r.paused() {
            r.pause();
            crate::log::note("recording paused");
            self.rec_paused = Some(Instant::now());
            return;
        }
        let RecState::Recording(mut r) = std::mem::replace(&mut self.rec_state, RecState::Resuming) else { unreachable!() };
        crate::log::note("recording goes on");
        // the window goes first, so that it isn't in the recording
        let goes = self.rec_settings.minimize && self.rec_settings.record_screen;
        if self.rec_settings.record_screen
            && let Some(w) = &self.rec_window
        {
            crate::windows::raise(w.id);
        }
        if goes {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        let stays = self.rec_stays;
        std::thread::spawn(move || {
            if goes {
                // (a desktop that didn't minimise it before won't now, unless
                // it was only busy)
                crate::windows::wait_until_gone(if stays { GOES_WITHIN / 4 } else { GOES_WITHIN });
                std::thread::sleep(SHRINKS);
            }
            r.resume();
            let _ = tx.send(Ok(*r));
            ctx.request_repaint();
        });
        self.rec_rx = Some(rx);
    }

    /// Esc: call off a recording that is about to begin.
    pub(super) fn cancel_recording(&mut self) -> bool {
        if let Some(w) = &mut self.rec_window {
            w.moved = 0;
        }
        match &self.rec_state {
            RecState::Countdown(_) | RecState::Starting => self.call_off(),
            RecState::Recording(r) if r.waits() => self.call_off(),
            // (nor the one that was to come after the last)
            _ if !std::mem::take(&mut self.rec_again) => return false,
            _ => self.status = NOT_AGAIN.into(),
        }
        true
    }

    pub fn toggle_recording(&mut self) {
        match self.rec_state {
            // (the shortcut also ends a narration)
            RecState::Idle if self.narration.is_some() => self.stop_narration(),
            // (once more: rather not)
            RecState::Idle if self.recording_busy() => {
                self.rec_again ^= true;
                self.status = if self.rec_again { SOON } else { NOT_AGAIN }.into();
            }
            RecState::Idle => self.begin_recording(),
            RecState::Stopping => self.rec_again ^= true,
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

    /// Is a key being chosen, and this one belongs to recordings?
    fn choosing_taken(&mut self, ctx: &egui::Context) -> bool {
        matches!(self.rec_state, RecState::Idle) && ctx.input(|i| i.viewport().focused != Some(false)) && self.choosing_no("That key starts, stops or pauses a recording, in every program.")
    }

    pub(super) fn poll_recording(&mut self, ctx: &egui::Context) {
        while let Ok(k) = self.hotkey_rx.try_recv() {
            // (a key is being chosen: that one is taken)
            if self.choosing_taken(ctx) {
                continue;
            }
            match k {
                crate::system::Hot::Record => self.toggle_recording(),
                crate::system::Hot::Pause => self.pause_recording(ctx),
            }
        }
        while let Ok(cmd) = self.ipc_rx.try_recv() {
            // (on Wayland this is what the desktop's shortcuts do)
            if matches!(cmd.as_str(), "toggle" | "pause" | "start" | "stop") && self.choosing_taken(ctx) {
                continue;
            }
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
            self.pictures_came(ctx, r);
        }
        // the shortcut was pressed while the last recording was being finished
        if self.allow_close || self.close_after_stop || self.pending.is_some() {
            // (not while CamTux closes)
            self.rec_again = false;
        }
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
        if self.rec_at.is_some_and(|t| Instant::now() >= t) {
            self.rec_at = None;
            if self.window_ready(false) {
                self.launch_recorder();
            }
        }
        if let RecState::Countdown(until) = self.rec_state {
            if Instant::now() + before(self.rec_settings.minimize, self.rec_settings.record_screen) >= until
                && self.rec_ready.as_mut().is_some_and(|r| r.runs())
                && self.window_ready(true)
                && let Some(r) = self.rec_ready.take()
            {
                self.go(r, until, ctx);
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        if let Some(rx) = &self.rec_gone {
            if matches!(rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)) {
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            } else {
                self.rec_gone = None;
                ctx.request_repaint();
            }
        }
        if let Some(rx) = &self.rec_rx {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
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
                        self.discard(rec);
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
                        self.rec_ready = Some(Box::new(rec));
                        match self.rec_state {
                            // (on Wayland: the question is answered)
                            RecState::Starting => self.rec_state = RecState::Countdown(Instant::now() + std::time::Duration::from_secs(self.rec_settings.countdown as u64)),
                            RecState::Countdown(_) => {}
                            _ => self.call_off(),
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
                    // (by itself: that is always told)
                    self.end_recording();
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
        if matches!(self.rec_state, RecState::Recording(_) | RecState::Starting | RecState::Resuming | RecState::Countdown(_)) {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        if matches!(self.rec_state, RecState::Stopping) || self.importing > 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        if let Some(rx) = &self.rec_off {
            if matches!(rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty)) {
                ctx.request_repaint_after(std::time::Duration::from_millis(20));
            } else {
                self.rec_off = None;
                self.restore_window = true;
            }
        }
        // (nothing is recorded in a pause, so the window may be seen: it shows
        // that the recording waits)
        if let Some(t) = self.rec_paused {
            let paused = if let RecState::Recording(r) = &mut self.rec_state { r.paused().then(|| r.screen_is_off()) } else { None };
            if paused == Some(false) && t.elapsed() < record::SCREEN_ENDS {
                ctx.request_repaint_after(std::time::Duration::from_millis(20));
            } else {
                self.restore_window |= paused.is_some();
                self.rec_paused = None;
            }
        }
        if let RecState::Recording(r) = &mut self.rec_state
            && let Some(t) = self.rec_clear.as_ref().and_then(|rx| rx.try_recv().ok())
        {
            self.rec_clear = None;
            self.rec_stays = t.is_none();
            #[cfg(target_os = "macos")]
            if let Some(w) = &self.rec_window
                && let Some(other) = crate::mac::lies_over(w.id)
            {
                self.rec_troubles.push(format!("Another window of the same program lay over the one you chose: \"{other}\". A Mac brings only the program to the front: click the window once before you record it."));
            }
            if let Some(t) = t
                && r.go_not_before(t + SHRINKS)
            {
                crate::log::note("CamTux's window took long to go: the recording begins after it");
            }
        }
        self.sync_marks(ctx.pixels_per_point() / ctx.zoom_factor());
        self.sync_hearing(ctx);
        // a recording has the processor to itself
        crate::proxy::hold(!matches!(self.rec_state, RecState::Idle));
        // …and so has a playback
        crate::proxy::rest(self.playing.is_some());
        if crate::proxy::status().0 > 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
    }

    /// The frame and the timer on the screen come and go with a recording.
    /// `big`: how much larger than on an ordinary screen things are here.
    fn sync_marks(&mut self, big: f32) {
        use crate::marks::{Marks, Time};
        let on = matches!(self.rec_state, RecState::Countdown(_) | RecState::Recording(_) | RecState::Resuming);
        if !on || !self.rec_settings.marks || !self.rec_settings.record_screen || cfg!(test) {
            self.marks = None;
            return;
        }
        if self.marks.is_none() {
            self.marks = Some(Marks::show(self.to_record().region.area(), big));
        }
        if let (Some(Some(m)), RecState::Recording(r)) = (&mut self.marks, &self.rec_state) {
            m.tell((!r.waits() || r.shown_length().as_secs() > 0).then(|| Time { secs: r.shown_length().as_secs(), paused: r.paused() }));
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
        let (fps, begins) = (self.rec_settings.fps, f.begins);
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
            let _ = tx.send(Arrived { dir: f.dir, takes, begins, fps });
        });
        self.rec_done = Some(rx);
    }

    /// Nothing came of a recording: what went wrong belongs to this one, not to
    /// the next.
    fn why_nothing(&mut self) {
        if !self.rec_report.is_empty() {
            let t = std::mem::take(&mut self.rec_report).join("\n");
            self.add_error(t);
        }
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
            self.why_nothing();
            return;
        }
        // an empty project becomes one for this recording
        let empty = self.project.tracks.iter().all(|t| t.clips.is_empty());
        let mut start = self.project.duration();
        // time counts from the first picture of the screen: what the others
        // recorded before it is left out
        let first = |s: Source| takes.iter().filter(|(t, _)| t.source == s).map(|(t, _)| t.offset).reduce(f64::min);
        let screen = first(Source::Screen).unwrap_or(0.0);
        // a sound card takes a moment longer to begin: rather than a hole at the
        // start of its track, everything begins with it (what the others have
        // from before is still in their clips)
        let zero = [Source::Microphone, Source::System].into_iter().filter_map(first).filter(|t| (0.0..=MOMENT).contains(&(t - screen))).fold(screen, f64::max).max(a.begins);
        // (what was over before the countdown was has nothing to show)
        let mut early = vec![];
        takes.retain(|(t, m)| {
            let there = t.offset - zero >= 0.0 || m.duration + (t.offset - zero) * t.speed >= 0.05;
            if !there {
                early.push(t.source.label());
            }
            there
        });
        if takes.is_empty() {
            record::mark_finished(&a.dir);
            self.add_error(format!("The recording was over before the countdown was, so there is nothing to show. Its files are in {}.", a.dir.display()));
            self.why_nothing();
            return;
        }
        early.retain(|s| takes.iter().all(|(t, _)| t.source.label() != *s));
        early.dedup();
        if !early.is_empty() {
            self.rec_report.push(format!("{}: that had stopped before the countdown was over, so it isn't in the recording.", early.join(", ")));
        }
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
                // (a size people chose themselves stays)
                if !self.own_size {
                    self.project.width = m.width.clamp(16, 7680) & !1;
                    self.project.height = m.height.clamp(16, 4320) & !1;
                }
                self.project.fps = a.fps.clamp(5, 120);
            }
        }
        if takes.iter().any(|(t, _)| matches!(t.source, Source::Screen | Source::Camera)) {
            self.project.end_zoom_at(start);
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
        // the recorders don't stop in the same instant: what is heard after the
        // last picture would be heard with a black screen. (Not on Wayland: a
        // screen where nothing moves gives a picture only now and then there)
        let end = |c: &&Clip| c.link == link && screens.contains(&c.id);
        let e = self.project.tracks.iter().flat_map(|t| &t.clips).filter(end).map(|c| c.end()).reduce(f64::max);
        if let Some(e) = e.filter(|_| !record::is_wayland()) {
            for c in self.project.tracks.iter_mut().flat_map(|t| &mut t.clips).filter(|c| c.link == link && !screens.contains(&c.id)) {
                if c.start + 0.05 < e && (e..e + 0.6).contains(&c.end()) {
                    c.duration = e - c.start;
                }
            }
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
        let dialog = self.plain_dialog("Where to save recordings");
        let wayland = record::is_wayland();
        // (a table keeps the heights its rows once had: another one for each kind)
        let kind = (self.rec_window.is_some(), matches!(self.rec_settings.region, record::Region::Area(..)), self.area_shot.is_some());
        egui::Grid::new(("rec", kind)).num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
            ui.label("Preset");
            ui.vertical(|ui| self.presets_ui(ui));
            ui.end_row();
            ui.label("Screen");
            ui.vertical(|ui| {
                ui.checkbox(&mut self.rec_settings.record_screen, "Record screen");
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
            let screen_on = self.rec_settings.record_screen;
            if !wayland {
                ui.label("What");
                ui.add_enabled_ui(screen_on, |ui| ui.vertical(|ui| {
                    use record::Region;
                    let screens = self.screens.clone();
                    let name = |r: Region| match r {
                        Region::Screen(n) => screens.get(n).or(screens.first()).map(|s| s.name.clone()).unwrap_or_else(|| "Whole screen".into()),
                        Region::All => "All screens together".into(),
                        Region::Area(..) => "An area".into(),
                    };
                    let now = self.rec_settings.region;
                    let one = self.rec_window.as_ref().map(|w| (short(&w.title), w.part));
                    egui::ComboBox::from_id_salt("region").width(260.0).height(360.0).selected_text(one.as_ref().map_or_else(|| name(now), |w| w.0.clone())).show_ui(ui, |ui| {
                        // (on a Mac each screen is recorded by itself)
                        let all = self.screens.len() > 1 && !cfg!(target_os = "macos");
                        for r in (0..self.screens.len().max(1)).map(Region::Screen).chain(all.then_some(Region::All)) {
                            if ui.selectable_label(one.is_none() && now == r, name(r)).clicked() {
                                (self.rec_settings.region, self.rec_window) = (r, None);
                            }
                        }
                        let area = matches!(now, Region::Area(..));
                        if ui.selectable_label(one.is_none() && area, "An area").clicked() {
                            self.rec_window = None;
                            if let Some((_, (x, y, w, h))) = one {
                                // (where that window is, is a good beginning)
                                self.rec_settings.region = Region::Area(x, y, w, h);
                            } else if !area {
                                let (x, y) = self.screens.first().map(|s| (s.area.0, s.area.1)).unwrap_or((0, 0));
                                let (w, h) = self.screens.iter().find(|s| (s.area.0, s.area.1) == (x, y)).map_or((1280, 720), |s| (s.area.2.min(1280), s.area.3.min(720)));
                                self.rec_settings.region = Region::Area(x, y, w & !1, h & !1);
                            }
                        }
                        self.windows_ui(ui);
                    });
                    if let Some(w) = &mut self.rec_window {
                        if w.looked.elapsed().as_millis() > 500 {
                            w.looked = Instant::now();
                            let gone = self.follow_window() == Err(WINDOW_GONE);
                            if let Some(w) = &mut self.rec_window {
                                w.gone = gone;
                            }
                        }
                        let size = self.rec_window.as_ref().map(|w| format!("{} × {}. ", w.part.2, w.part.3)).unwrap_or_default();
                        ui.set_max_width(260.0);
                        if self.rec_window.as_ref().is_some_and(|w| w.gone) {
                            ui.label(RichText::new("It isn't there any more: choose another one.").small().color(Color32::from_rgb(232, 176, 60)));
                        } else {
                            ui.label(RichText::new(format!("{size}It comes to the front when the recording begins. Leave it in its place then: that part of the screen is recorded.")).small().weak());
                        }
                    } else {
                        self.area_ui(ui);
                    }
                }));
                ui.end_row();
            }
            ui.label("Frame rate");
            ui.add_enabled_ui(screen_on, |ui| {
                egui::ComboBox::from_id_salt("rfps").selected_text(format!("{} fps", self.rec_settings.fps)).show_ui(ui, |ui| {
                    for f in [15, 24, 30, 60] {
                        ui.selectable_value(&mut self.rec_settings.fps, f, format!("{f} fps"));
                    }
                });
            });
            ui.end_row();
            ui.label("Microphone");
            let cur = self.rec_settings
                .mic
                .as_ref()
                .and_then(|m| self.mics.iter().find(|x| &x.0 == m).map(|x| x.1.clone()).or(Some(m.clone())))
                .unwrap_or_else(|| "Off".into());
            ui.vertical(|ui| {
                egui::ComboBox::from_id_salt("mic").width(260.0).selected_text(cur).show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.rec_settings.mic, None, "Off");
                    for (n, d) in &self.mics {
                        ui.selectable_value(&mut self.rec_settings.mic, Some(n.clone()), d);
                    }
                });
                self.hearing.ui(ui);
            });
            ui.end_row();
            ui.label("System audio");
            let cur = if !self.rec_settings.system_audio {
                "Off".to_string()
            } else {
                match &self.rec_settings.system_device {
                    None => "Default output".to_string(),
                    Some(d) => self.outputs.iter().find(|x| &x.0 == d).map(|x| x.1.clone()).unwrap_or_else(|| d.clone()),
                }
            };
            egui::ComboBox::from_id_salt("sysaudio").width(260.0).selected_text(cur).show_ui(ui, |ui| {
                if ui.selectable_label(!self.rec_settings.system_audio, "Off").clicked() {
                    self.rec_settings.system_audio = false;
                }
                if ui.selectable_label(self.rec_settings.system_audio && self.rec_settings.system_device.is_none(), "Default output").clicked() {
                    self.rec_settings.system_audio = true;
                    self.rec_settings.system_device = None;
                }
                for (n, d) in &self.outputs {
                    if ui.selectable_label(self.rec_settings.system_audio && self.rec_settings.system_device.as_ref() == Some(n), d).clicked() {
                        self.rec_settings.system_audio = true;
                        self.rec_settings.system_device = Some(n.clone());
                    }
                }
            });
            ui.end_row();
            ui.label("Camera");
            let cur = self.rec_settings
                .webcam
                .as_ref()
                .and_then(|m| self.webcams.iter().find(|x| &x.0 == m).map(|x| x.1.clone()).or(Some(m.clone())))
                .unwrap_or_else(|| "Off".into());
            egui::ComboBox::from_id_salt("cam").width(260.0).selected_text(cur).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.rec_settings.webcam, None, "Off");
                for (n, d) in &self.webcams {
                    ui.selectable_value(&mut self.rec_settings.webcam, Some(n.clone()), d);
                }
            });
            ui.end_row();
            ui.label("Countdown");
            ui.add(crate::theme::slider(&mut self.rec_settings.countdown, 0..=10).suffix(" s"));
            ui.end_row();
            ui.label("Window");
            ui.checkbox(&mut self.rec_settings.minimize, "Minimise CamTux while recording");
            ui.end_row();
            if !wayland {
                ui.label("On screen");
                ui.add_enabled(screen_on, egui::Checkbox::new(&mut self.rec_settings.marks, "Red frame and timer")).on_hover_text(ON_SCREEN);
                ui.end_row();
            }
            // (an editable cursor layer needs X11's cursor images)
            if cfg!(target_os = "linux") && !record::is_wayland() {
                ui.label("Cursor");
                ui.add_enabled(screen_on, egui::Checkbox::new(&mut self.rec_settings.cursor_layer, "Editable cursor")).on_hover_text("Record the cursor as its own layer so you can resize, hide or smooth it later in Cursor Effects.");
                ui.end_row();
            }
            ui.label("Keys");
            ui.vertical(|ui| {
                ui.add_enabled(screen_on, egui::Checkbox::new(&mut self.rec_settings.keys, "Show keyboard shortcuts")).on_hover_text("Shortcuts like Ctrl+S that you press while recording come into the video as keycaps, on a track of their own. What you type is never written down: no letters, no passwords. The list stays in the recording's folder on this computer.");
                if self.rec_settings.keys {
                    ui.set_max_width(270.0);
                    ui.label(RichText::new(crate::keys::note().unwrap_or("Only shortcuts and keys like F5 and Esc, never what you type.")).small().weak());
                }
            });
            ui.end_row();
            ui.label("Save to");
            ui.horizontal(|ui| {
                ui.label(self.rec_settings.out_root.display().to_string());
                if ui.small_button("…").clicked()
                    && let Some(d) = dialog.set_directory(&self.rec_settings.out_root).pick_folder() {
                        self.rec_settings.out_root = d;
                    }
            });
            ui.end_row();
        });
        ui.add_space(8.0);
        if crate::system::hotkey_works() {
            let pause = if crate::system::pause_key_works() { format!(" {} pauses.", crate::system::keys(crate::system::PAUSE_KEY)) } else { String::new() };
            ui.label(RichText::new(format!("Stop with the red button, or with {} in any program.{pause}", crate::system::keys(crate::system::HOTKEY))).small().weak());
        } else {
            ui.label(RichText::new(crate::keymap::hint("Stop with the red button or {record} in CamTux. To stop from any program, bind this command to a key in your desktop's settings:")).small().weak());
            ui.horizontal(|ui| {
                let c = toggle_command();
                ui.label(RichText::new(&c).small().monospace());
                if ui.small_button("Copy").clicked() {
                    ui.ctx().copy_text(c);
                }
            });
        }
    }

    /// (Below the settings, where it stays in view however long those are.)
    pub(super) fn record_button(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        if ui.add_sized([ui.available_width().min(360.0), 32.0], egui::Button::new(RichText::new("●  Start recording").color(Color32::WHITE).strong()).fill(REC_RED)).clicked() {
            self.begin_recording();
        }
    }
}
