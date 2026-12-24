//! Main application: state, menus, toolbar, dialogs and the frame loop.

use crate::export::{self, AudioPreview, ExportJob, ExportKind};
use crate::media;
use crate::model::*;
use crate::player::Gate;
use crate::preview::PreviewWorker;
use crate::record::{self, RecordSettings, RecordedFiles, Recording};
use crate::render::TextEngine;
use crate::theme;
use eframe::egui::{self, Color32, RichText};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::Arc;
use std::time::Instant;

pub const ACCENT: Color32 = theme::ACCENT;
pub const REC_RED: Color32 = theme::REC;

/// Requests to, and finished thumbnails from, the emoji thumbnail thread.
pub type EmojiWorker = (Sender<String>, Receiver<(String, Option<egui::ColorImage>)>);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LeftTab {
    Media,
    Library,
    Annotations,
    Transitions,
    Behaviors,
    Animations,
    Effects,
    Cursor,
    Audio,
    Narration,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Role {
    Normal,
    Webcam,
}

#[derive(Clone, Copy)]
pub struct Placement {
    pub track_id: Id,
    pub start: f64,
    /// Seconds to leave out at the beginning of the file.
    pub skip: f64,
    pub role: Role,
    /// One of several files added together: it goes after the one before
    /// it (`start` counts for the first).
    pub batch: Option<(u64, usize)>,
    /// Belongs together with other clips (see `Clip::link`).
    pub link: u64,
}

pub struct ImportResult {
    pub media: Result<MediaItem, String>,
    pub path: PathBuf,
    pub thumb: Option<(u32, u32, Vec<u8>)>,
    pub peaks: Option<Vec<f32>>,
    pub place: Option<Placement>,
    /// Project generation the import was started for (stale results are ignored).
    pub generation: u64,
    /// A new import (gets its id when merged) vs. assets for existing media.
    pub fresh: bool,
    pub nth: Option<(u64, usize)>,
}

pub enum RecState {
    Idle,
    Countdown(Instant),
    Starting,
    Recording(Box<Recording>),
    Stopping,
}

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ExportDialog {
    pub kind: usize, // index into EXPORT_KINDS
    pub crf: u32,
    pub kbps: u32,
    pub gif_fps: u32,
    pub scale: f32,
    #[serde(default = "half")]
    pub gif_scale: f32,
    pub only_range: bool,
    pub normalize: bool,
    pub lufs: f32,
}

fn half() -> f32 {
    0.5
}

pub const EXPORT_KINDS: [&str; 8] = ["MP4", "WebM", "GIF", "MP3", "M4A", "OGG", "FLAC", "WAV"];
pub const EXPORT_MP3: usize = 3;

impl ExportDialog {
    pub fn kind(&self) -> ExportKind {
        match self.kind {
            0 => ExportKind::Mp4 { crf: self.crf },
            1 => ExportKind::WebM { crf: self.crf + 12 },
            2 => ExportKind::Gif { fps: self.gif_fps },
            3 => ExportKind::Mp3 { kbps: self.kbps },
            4 => ExportKind::M4a { kbps: self.kbps },
            5 => ExportKind::Ogg { kbps: self.kbps },
            6 => ExportKind::Flac,
            _ => ExportKind::Wav,
        }
    }
}

/// How the question begins that comes while a recording runs.
const RECORDING_BUT: &str = "CamTux is recording, but";

/// What goes on after macOS has asked its questions.
#[cfg(target_os = "macos")]
type Then = fn(&mut App);

#[derive(Clone, PartialEq)]
pub enum Pending {
    New,
    Open,
    OpenPath(PathBuf),
    Quit,
}

/// Files dropped together, put on the timeline in that order. They are read
/// at the same time, and a short one is ready before a long one: each waits
/// for the ones before it.
struct Batch {
    /// Where the next one goes.
    at: f64,
    /// Which one that is, and how many there are.
    next: usize,
    total: usize,
    /// Ready, but not their turn (None: couldn't be read).
    ready: std::collections::BTreeMap<usize, Option<(Id, Placement)>>,
}

/// A project's file that isn't where it was: the same name, or the same
/// folders, next to the project.
pub fn near(dir: &Path, old: &Path) -> Option<PathBuf> {
    // (a project from the other system has the other kind of slashes)
    let text = old.to_string_lossy().replace('\\', "/");
    let parts: Vec<&str> = text.split('/').filter(|p| !p.is_empty() && !p.ends_with(':') && *p != "..").collect();
    // the most folders in common first: "recording-1/screen.mp4" is not just
    // any "screen.mp4"
    (0..parts.len()).map(|i| parts[i..].iter().fold(dir.to_path_buf(), |d, p| d.join(p))).find(|f| f.is_file())
}

/// A finished recording: its files as they turn out to be.
struct Arrived {
    dir: PathBuf,
    takes: Vec<(record::Take, Result<MediaItem, String>)>,
    fps: u32,
}

/// What is remembered from one time to the next.
#[derive(Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    pub record: RecordSettings,
    pub narration_mic: Option<String>,
    pub narration_plays: bool,
    pub export: Option<ExportDialog>,
    /// Don't offer to report that CamTux was cut off.
    pub never_report: bool,
    /// The "?" marks (None: not asked yet).
    pub tutorial: Option<bool>,
}

impl Settings {
    fn file() -> PathBuf {
        crate::extras::config_dir().join("settings.json")
    }
    pub fn load() -> Self {
        if cfg!(test) {
            return Self::default();
        }
        std::fs::read_to_string(Self::file()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }
    pub fn save(&self) {
        if !cfg!(test)
            && let Ok(s) = serde_json::to_string_pretty(self)
        {
            let _ = std::fs::write(Self::file(), s);
        }
    }
}

/// The command that starts and stops a recording from outside: this very
/// program, wherever it is.
fn toggle_command() -> String {
    let exe = std::env::var_os("APPIMAGE").map(PathBuf::from).or_else(|| std::env::current_exe().ok()).unwrap_or_else(|| "camtux".into());
    let exe = exe.display().to_string();
    if exe.contains(' ') { format!("\"{exe}\" --toggle-record") } else { format!("{exe} --toggle-record") }
}

/// The shortcut for recording that works in every program.
fn hotkey(ctx: &egui::Context) -> Receiver<()> {
    if cfg!(test) {
        return channel().1;
    }
    let ctx = ctx.clone();
    #[cfg(target_os = "macos")]
    {
        let ctx = ctx.clone();
        crate::mac::with_window(move || ctx.request_repaint());
    }
    crate::system::hotkey(move || ctx.request_repaint())
}

/// CamTux's own window, for the file windows it opens.
pub struct Parent(raw_window_handle::RawWindowHandle, raw_window_handle::RawDisplayHandle);

impl Parent {
    /// (Not on Wayland: a window there can't simply name another one.)
    fn of(cc: &eframe::CreationContext<'_>) -> Option<Self> {
        use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawWindowHandle};
        let w = cc.window_handle().ok()?.as_raw();
        let d = cc.display_handle().ok()?.as_raw();
        matches!(w, RawWindowHandle::Win32(_) | RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_)).then_some(Parent(w, d))
    }
}

impl raw_window_handle::HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<raw_window_handle::WindowHandle<'_>, raw_window_handle::HandleError> {
        // SAFETY: the window lives as long as the app that keeps this handle.
        Ok(unsafe { raw_window_handle::WindowHandle::borrow_raw(self.0) })
    }
}

impl raw_window_handle::HasDisplayHandle for Parent {
    fn display_handle(&self) -> Result<raw_window_handle::DisplayHandle<'_>, raw_window_handle::HandleError> {
        // SAFETY: as above.
        Ok(unsafe { raw_window_handle::DisplayHandle::borrow_raw(self.1) })
    }
}

/// See `App::speed_edit`.
pub struct SpeedEdit {
    /// The clip as it was.
    pub before: Clip,
    pub clip: Id,
    pub src: f64,
    pub starts: Vec<(Id, f64)>,
}

/// (name, label) of microphones, outputs and cameras.
type Devices = [Vec<(String, String)>; 3];

pub struct App {
    pub project: Project,
    pub history: History,
    pub saved: Project,
    pub path: Option<PathBuf>,
    edit_base: Option<Project>,
    frame_base: Project,

    pub selected: Option<Id>,
    pub selected_zoom: Option<Id>,
    pub playhead: f64,
    /// The instant playback started and where. Until picture and sound are
    /// ready (`gate`) that instant lies far ahead: the playhead stands still.
    pub playing: Option<(Instant, f64)>,
    gate: Option<(Arc<Gate>, Instant)>,
    /// What playing the sound needs to know about its files is being looked
    /// up; the sound is prepared after that.
    sound_facts: Option<Receiver<()>>,
    /// The one clock of a running playback (the sound leads it): the playhead
    /// reads it here, the preview and the sound have it too.
    clock: Option<Arc<Gate>>,
    frame_began: Instant,
    /// Since when the canvas has been waiting for a picture.
    picture_asked: Option<Instant>,
    /// CamTux was cut off last time; and: that is never to be asked about.
    pub cut_off: bool,
    pub never_report: bool,
    /// Saving a copy with all media (true), or unpacking one.
    pub pack_job: Option<(bool, Arc<crate::pack::Job>)>,
    pub unpack_ask: Option<crate::pack::Ask>,
    /// When playback last stopped to wait for something that was late.
    held: Option<Instant>,
    /// What the running playback shows, and what it sounds like.
    play_base: Option<(Arc<Project>, Arc<Project>)>,
    /// The timeline scrolls along with playback (until the user scrolls).
    pub follow: bool,
    /// Where things were on the timeline when it was last drawn.
    pub tl_map: Option<crate::timeline::TlMap>,
    /// The selection whose track was brought into view.
    pub shown_sel: Option<Id>,
    /// Bring the playhead into view.
    pub reveal: bool,
    /// The timeline's vertical scroll position, when it has many tracks.
    pub scroll_y: f32,
    /// The last paste (a held Ctrl+V pastes once).
    last_paste: Option<Instant>,
    paste_held: bool,
    /// A speed change going on: the clip, its source length and where the
    /// clips on its track were.
    pub speed_edit: Option<SpeedEdit>,
    /// Where the next file of a batch goes (several dropped at once).
    batches: std::collections::HashMap<u64, Batch>,
    next_batch: u64,
    pub asked_assets: std::collections::HashSet<(Id, PathBuf)>,
    /// The selection, zoom and arrow of the last frame.
    picked: (Option<Id>, Option<Id>),
    /// The open edit is typed text, and the keyboard was in a text box.
    was_typing: bool,
    /// What comes next belongs to the same step to undo.
    pub hold_step: bool,
    /// A picture of the desktop to choose an area on, and what it shows.
    area_shot: Option<(egui::TextureHandle, (i32, i32, u32, u32))>,
    area_rx: Option<Receiver<Result<record::DesktopPicture, String>>>,
    /// What was chosen for the last export, and when it began.
    last_export: Option<ExportDialog>,
    export_began: Option<Instant>,
    /// The text box of several lines (a double-click in it is about a word).
    pub long_text: Option<egui::Id>,
    /// A file command given while typing: done once what was typed counts.
    after_typing: Option<&'static str>,
    /// Put the keyboard in this clip's text box.
    pub type_into: Option<Id>,
    window: Option<Parent>,
    quit_export: bool,
    /// Where the picture is on the screen.
    pub canvas_rect: Option<egui::Rect>,
    /// The recording's files, being read.
    rec_done: Option<Receiver<Arrived>>,
    /// Stopped (true) or cancelled before it had really begun.
    rec_after: Option<bool>,
    /// When its recorders are started (after the window has gone).
    rec_at: Option<Instant>,
    rec_looked: Instant,
    /// What went wrong while it ran.
    rec_troubles: Vec<String>,
    /// The same of the recording that is on its way to the timeline.
    rec_report: Vec<String>,
    /// Which place a file that is being imported has among those chosen with
    /// it, and the places of those that are there.
    import_nth: Option<(u64, usize)>,
    media_order: std::collections::HashMap<Id, (u64, usize)>,
    hotkey_rx: Receiver<()>,
    screens: Vec<crate::system::Screen>,
    /// Recordings that were never finished.
    pub leftovers: Vec<RecordedFiles>,
    leftover_looks: u32,
    leftovers_rx: Option<Receiver<(Vec<RecordedFiles>, bool)>>,
    awake: Option<crate::system::Awake>,
    was_asking: bool,
    /// Media whose files can't be found (looked up in the background).
    pub missing: std::collections::HashSet<Id>,
    missing_rx: Option<Receiver<std::collections::HashSet<Id>>>,
    missing_at: Option<Instant>,
    pub range: Option<(f64, f64)>,
    play_until: Option<f64>,
    pub sil_db: f32,
    pub sil_len: f32,
    pub sil_busy: bool,
    sil_rx: Option<Receiver<crate::extras::RangesResult>>,

    pub preview: PreviewWorker,
    pub preview_tex: Option<egui::TextureHandle>,
    preview_serial: u64,
    /// What the preview was last asked to draw (shared, never deep-copied per frame).
    last_sent: Option<(Arc<Project>, f64, u32, bool)>,
    pub preview_width: u32,
    audio: AudioPreview,

    pub thumbs: HashMap<Id, egui::TextureHandle>,
    pub peaks: HashMap<Id, Arc<Vec<f32>>>,
    /// The same, prepared for drawing.
    pub waves: std::cell::RefCell<HashMap<Id, crate::timeline::Wave>>,
    import_tx: Sender<ImportResult>,
    /// Two background workers handle all imports (probe, thumbnail, waveform).
    import_jobs: Sender<Box<dyn FnOnce() + Send>>,
    import_rx: Receiver<ImportResult>,
    pub importing: usize,

    pub left_tab: LeftTab,
    pub pps: f32,
    pub scroll_x: f32,
    pub tl: crate::timeline::TimelineState,
    pub canvas: crate::canvas::CanvasState,
    pub text: TextEngine,
    pub trans_kind: TransitionKind,
    pub trans_dur: f32,
    pub trans_cat: Option<TransitionCat>,
    pub trans_search: String,
    /// Preview tiles: renderer + sample cards, still thumbnails, and the
    /// animated tile under the pointer.
    pub trans_prev: Option<crate::render::Renderer>,
    /// Library, behavior and animation preview tiles.
    pub asset_thumbs: HashMap<String, egui::TextureHandle>,
    pub asset_anim: Option<(String, f64, egui::TextureHandle)>,
    pub lib_assets: Option<Vec<crate::library::Asset>>,
    pub lib_search: String,
    pub lib_cat: Option<String>,
    pub lib_pick: Option<String>,
    pub lib_confirm_delete: Option<String>,
    pub lib_name: String,
    pub lib_confirm_replace: Option<String>,
    pub anim_dur: f32,
    pub anim_ease: crate::motion::Ease,
    pub sel_anim: Option<u64>,
    pub cursor_layer_cache: HashMap<Id, bool>,
    pub narration: Option<crate::studio::Narration>,
    pub narr_mic: Option<String>,
    pub narr_mute: bool,
    pub emoji_index: Option<Vec<crate::emoji::Entry>>,
    pub emoji_group: usize,
    pub emoji_search: String,
    pub emoji_tone: usize,
    pub emoji_tex: HashMap<String, egui::TextureHandle>,
    /// The app icon, shown at the left of the menu bar.
    logo_tex: Option<egui::TextureHandle>,
    pub about_tex: Option<egui::TextureHandle>,
    pub show_shortcuts: bool,
    pub show_about: bool,
    pub changelog: Option<crate::changelog::Changelog>,
    pub guide: Option<crate::guide::Guide>,
    /// Show the "?" marks; and: that hasn't been asked yet.
    pub tutorial: bool,
    pub ask_tutorial: bool,
    /// Background thumbnail worker for the emoji browser.
    pub emoji_worker: Option<EmojiWorker>,
    pub emoji_pending: std::collections::HashSet<String>,
    /// Files dragged in from the desktop: native Wayland events, hover
    /// position, and the drop zones drawn last frame.
    #[cfg(target_os = "linux")]
    dnd_rx: Receiver<crate::wayland_dnd::DndEvent>,
    dnd_hover: Option<egui::Pos2>,
    tools_rect: egui::Rect,
    timeline_rect: egui::Rect,
    pub trans_thumbs: HashMap<TransitionKind, egui::TextureHandle>,
    pub trans_anim: Option<(TransitionKind, f64, egui::TextureHandle)>,

    pub rec_settings: RecordSettings,
    pub rec_dialog: bool,
    pub rec_state: RecState,
    rec_rx: Option<Receiver<Result<Recording, String>>>,
    stop_rx: Option<Receiver<RecordedFiles>>,
    pub mics: Vec<(String, String)>,
    pub outputs: Vec<(String, String)>,
    pub webcams: Vec<(String, String)>,
    /// Devices are looked up in the background (cameras take a second or
    /// so on Windows).
    dev_rx: Option<Receiver<Devices>>,
    pub devices_asked: bool,
    pub updater: crate::update::Updater,
    want_devices: bool,
    /// Result of looking for ffmpeg and ffprobe at startup.
    tools_rx: Option<Receiver<bool>>,
    /// The recording was stopped: bring the window back.
    restore_window: bool,
    /// Begin a recording as soon as the last one is done.
    rec_again: bool,
    #[cfg(target_os = "macos")]
    was_in_dock: bool,
    /// The window was brought back, and should be in front by then.
    #[cfg(target_os = "macos")]
    front_by: Option<Instant>,
    /// macOS is asking about the microphone or the camera; what goes on then.
    #[cfg(target_os = "macos")]
    pub mac_asks: Option<(Receiver<()>, Then)>,
    /// Chosen in the menu bar.
    #[cfg(target_os = "macos")]
    mac_menu: Vec<&'static str>,
    /// The button is down with Control held.
    #[cfg(target_os = "macos")]
    mac_ctrl: bool,
    /// The window title as last set.
    title: String,

    pub export_dialog: Option<ExportDialog>,
    pub export_job: Option<ExportJob>,
    pub project_dialog: bool,
    pub error: Option<String>,
    pub status: String,
    /// The status line as it was last shown, and since when.
    status_was: (String, Instant),
    pending: Option<Pending>,
    allow_close: bool,
    ipc_rx: Receiver<String>,
    pub jobs: crate::extras::Jobs,
    pub duck_db: f32,
    pub clipboard: Vec<Clip>,
    /// The track each of them was on.
    pub clipboard_from: Vec<(Id, String)>,
    /// The media the copied clips use, so a paste (in this project or
    /// another one) finds the same file by path, never by a stale id.
    pub clipboard_media: Vec<MediaItem>,
    pub snapping: bool,
    pub last_autosave: Instant,
    pub recents: Vec<PathBuf>,
    pub recover: Option<PathBuf>,
    /// A file that is used on the timeline: remove it all the same?
    pub remove_sure: Option<Id>,
    /// Discard was clicked once.
    recover_sure: bool,
    /// Lock of the orphaned autosave being offered, held until it's decided.
    recover_lock: Option<std::fs::File>,
    /// Bumped when a different project is loaded or created.
    generation: u64,
    /// Bumped on every edit; background jobs refuse to apply stale results.
    pub edit_gen: u64,
    sil_gen: u64,
    close_after_stop: bool,
    /// Files of the last recording still being imported: until they are in
    /// the project, switching projects or quitting would lose the take.
    rec_imports: std::collections::HashSet<PathBuf>,
    pub show_scopes: bool,
    scope_tex: Option<egui::TextureHandle>,
    scope_hist: Option<[[u32; 256]; 3]>,
    scope_serial: u64,
}

/// A side panel's contents. The panel keeps the width it has, whatever is in
/// it: otherwise the picture next to it jumps when a clip is selected.
fn fixed<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let r = ui.available_rect_before_wrap();
    let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(r));
    let out = add(&mut inside);
    ui.allocate_rect(r, egui::Sense::hover());
    out
}

/// Pressing the mouse anywhere takes the keyboard out of a text box: at once,
/// so that what was typed counts before anything else is selected or dragged.
pub fn set_input_options(ctx: &egui::Context) {
    ctx.options_mut(|o| o.input_options.surrender_focus_on = egui::SurrenderFocusOn::Presses);
}

/// Look for recordings a crash left behind, on a thread, in so many seconds.
fn leftovers(root: PathBuf, ctx: egui::Context, secs: u64) -> Receiver<(Vec<RecordedFiles>, bool)> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(secs));
        let _ = tx.send(record::unfinished(&root));
        ctx.request_repaint();
    });
    rx
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, open: Vec<PathBuf>) -> Self {
        theme::apply(&cc.egui_ctx);
        set_input_options(&cc.egui_ctx);
        let ctx = cc.egui_ctx.clone();
        let preview = PreviewWorker::new(move || ctx.request_repaint());
        let ctx2 = cc.egui_ctx.clone();
        let ipc_rx = record::ipc_listen(move || ctx2.request_repaint());
        let (import_tx, import_rx) = channel();
        let (import_jobs, job_rx) = channel::<Box<dyn FnOnce() + Send>>();
        let job_rx = Arc::new(std::sync::Mutex::new(job_rx));
        for _ in 0..2 {
            let rx = job_rx.clone();
            std::thread::spawn(move || {
                loop {
                    let job = match rx.lock() {
                        Ok(r) => r.recv(),
                        Err(_) => return,
                    };
                    let Ok(job) = job else { return };
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
                }
            });
        }
        let project = Project::default();
        App::hold_session_lock();
        let leftovers_rx = (!cfg!(test)).then(|| {
            record::warm_up();
            leftovers(Settings::load().record.out_root, cc.egui_ctx.clone(), 0)
        });
        let orphan = App::find_orphan_autosave();
        #[cfg(target_os = "linux")]
        let (dnd_tx, dnd_rx) = channel();
        #[cfg(target_os = "linux")]
        {
            use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
            if let Ok(h) = cc.display_handle()
                && let RawDisplayHandle::Wayland(w) = h.as_raw()
            {
                crate::wayland_dnd::start(w.display.as_ptr(), cc.egui_ctx.clone(), dnd_tx);
            }
        }
        let mut app = Self {
            saved: project.clone(),
            frame_base: project.clone(),
            project,
            history: History::default(),
            path: None,
            edit_base: None,
            selected: None,
            selected_zoom: None,
            playhead: 0.0,
            playing: None,
            gate: None,
            sound_facts: None,
            clock: None,
            frame_began: Instant::now(),
            picture_asked: None,
            cut_off: crate::log::CUT_OFF.load(std::sync::atomic::Ordering::SeqCst) && !Settings::load().never_report,
            never_report: Settings::load().never_report,
            pack_job: None,
            unpack_ask: None,
            held: None,
            play_base: None,
            follow: true,
            tl_map: None,
            shown_sel: None,
            reveal: false,
            scroll_y: 0.0,
            last_paste: None,
            paste_held: false,
            speed_edit: None,
            batches: Default::default(),
            asked_assets: Default::default(),
            picked: (None, None),
            was_typing: false,
            long_text: None,
            hold_step: false,
            area_shot: None,
            area_rx: None,
            last_export: Settings::load().export,
            export_began: None,
            after_typing: None,
            type_into: None,
            window: Parent::of(cc),
            quit_export: false,
            canvas_rect: None,
            rec_done: None,
            rec_after: None,
            rec_at: None,
            rec_looked: Instant::now(),
            rec_troubles: vec![],
            rec_report: vec![],
            import_nth: None,
            media_order: Default::default(),
            hotkey_rx: hotkey(&cc.egui_ctx),
            screens: vec![],
            leftovers: vec![],
            leftovers_rx,
            leftover_looks: 0,
            awake: None,
            was_asking: false,
            missing: Default::default(),
            missing_rx: None,
            missing_at: None,
            next_batch: 0,
            range: None,
            play_until: None,
            sil_db: -40.0,
            sil_len: 0.8,
            sil_busy: false,
            sil_rx: None,
            preview,
            preview_tex: None,
            preview_serial: 0,
            last_sent: None,
            preview_width: 960,
            audio: AudioPreview::default(),
            thumbs: HashMap::new(),
            peaks: HashMap::new(),
            waves: Default::default(),
            import_tx,
            import_rx,
            import_jobs,
            importing: 0,
            left_tab: LeftTab::Media,
            pps: 60.0,
            scroll_x: 0.0,
            tl: Default::default(),
            canvas: Default::default(),
            text: TextEngine::default(),
            trans_kind: TransitionKind::Fade,
            trans_dur: 0.6,
            trans_cat: None,
            trans_search: String::new(),
            trans_prev: None,
            trans_thumbs: HashMap::new(),
            trans_anim: None,
            asset_thumbs: HashMap::new(),
            asset_anim: None,
            lib_assets: None,
            lib_search: String::new(),
            lib_cat: None,
            lib_pick: None,
            lib_confirm_delete: None,
            lib_name: String::new(),
            lib_confirm_replace: None,
            anim_dur: 1.0,
            anim_ease: crate::motion::Ease::InOut,
            sel_anim: None,
            cursor_layer_cache: HashMap::new(),
            narration: None,
            narr_mic: Settings::load().narration_mic,
            narr_mute: !Settings::load().narration_plays,
            emoji_index: None,
            emoji_group: 0,
            emoji_search: String::new(),
            emoji_tone: 0,
            emoji_tex: HashMap::new(),
            logo_tex: None,
            about_tex: None,
            show_shortcuts: false,
            show_about: false,
            changelog: None,
            guide: None,
            tutorial: Settings::load().tutorial.unwrap_or(false),
            ask_tutorial: !cfg!(test) && Settings::load().tutorial.is_none(),
            emoji_worker: None,
            emoji_pending: Default::default(),
            #[cfg(target_os = "linux")]
            dnd_rx,
            dnd_hover: None,
            tools_rect: egui::Rect::NOTHING,
            timeline_rect: egui::Rect::NOTHING,
            rec_settings: Settings::load().record,
            rec_dialog: false,
            rec_state: RecState::Idle,
            rec_rx: None,
            stop_rx: None,
            mics: vec![],
            outputs: vec![],
            webcams: vec![],
            dev_rx: None,
            devices_asked: false,
            updater: crate::update::Updater::new(&cc.egui_ctx, !cfg!(test)),
            want_devices: false,
            tools_rx: None,
            restore_window: false,
            rec_again: false,
            #[cfg(target_os = "macos")]
            was_in_dock: false,
            #[cfg(target_os = "macos")]
            front_by: None,
            #[cfg(target_os = "macos")]
            mac_asks: None,
            #[cfg(target_os = "macos")]
            mac_menu: vec![],
            #[cfg(target_os = "macos")]
            mac_ctrl: false,
            title: String::new(),
            export_dialog: None,
            export_job: None,
            project_dialog: false,
            error: None,
            status: String::new(),
            status_was: (String::new(), Instant::now()),
            pending: None,
            allow_close: false,
            ipc_rx,
            jobs: Default::default(),
            duck_db: -14.0,
            clipboard: vec![],
            clipboard_from: vec![],
            clipboard_media: vec![],
            snapping: true,
            last_autosave: Instant::now(),
            remove_sure: None,
            recover_sure: false,
            recents: App::load_recents(),
            recover: orphan.as_ref().map(|o| o.0.clone()),
            recover_lock: orphan.map(|o| o.1),
            generation: 0,
            edit_gen: 0,
            sil_gen: 0,
            close_after_stop: false,
            rec_imports: Default::default(),
            show_scopes: false,
            scope_tex: None,
            scope_hist: None,
            scope_serial: 0,
        };
        let (tx, rx) = channel();
        let ctx3 = cc.egui_ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(media::tool_available("ffmpeg") && media::tool_available("ffprobe"));
            ctx3.request_repaint();
        });
        app.tools_rx = Some(rx);
        media::never_wait_here();
        if let Some(r) = &cc.wgpu_render_state {
            let i = r.adapter.get_info();
            crate::log::graphics(format!("{} ({:?}, {:?}, driver {} {})", i.name, i.device_type, i.backend, i.driver, i.driver_info));
        }
        app.open_files(open);
        // (from its disk image, or the hidden copy macOS makes of a download,
        // it can't keep its permissions nor update itself)
        #[cfg(target_os = "macos")]
        if crate::mac::app_bundle().is_some_and(|a| a.starts_with("/Volumes") || a.components().any(|c| c.as_os_str() == "AppTranslocation")) {
            app.add_error("CamTux isn't in your Applications folder yet. Close it, drag CamTux to Applications, and start it from there: otherwise macOS forgets that CamTux may record the screen.".into());
        }
        app
    }

    /// Files CamTux was started with: a project is opened; videos, pictures
    /// and sounds go on the timeline one after the other.
    fn open_files(&mut self, files: Vec<PathBuf>) {
        let is = |p: &Path, ext: &str| p.extension().is_some_and(|x| x.eq_ignore_ascii_case(ext));
        let (media, other): (Vec<_>, Vec<_>) = files.into_iter().partition(|p| media::importable().iter().any(|e| is(p, e)));
        let (subs, other): (Vec<_>, Vec<_>) = other.into_iter().partition(|p| is(p, "srt") || is(p, "vtt"));
        // (anything else isn't for CamTux, whatever the desktop thinks)
        if let Some(why) = other.iter().find(|p| !is(p, PROJECT_EXT) && !is(p, "zip")).and_then(|p| Some(format!("{}: {}", p.file_name().unwrap_or_default().to_string_lossy(), media::why_not(p)?))) {
            self.add_error(why);
        }
        if let Some(p) = other.iter().find(|p| is(p, PROJECT_EXT) || is(p, "zip")) {
            // same unsaved-changes prompt as File › Open
            if self.dirty() {
                self.pending = Some(Pending::OpenPath(p.clone()));
                return;
            }
            self.open_path(p);
        }
        for s in subs {
            self.import_srt_file(&s);
        }
        if !media.is_empty() {
            self.import_paths(media, Some((self.project.duration(), 0)));
        }
    }

    // ------------------------------------------------------------ project io

    pub fn dirty(&self) -> bool {
        self.project != self.saved
    }

    fn reset_with(&mut self, p: Project, path: Option<PathBuf>) {
        self.stop_playback();
        self.generation += 1;
        self.edit_gen += 1;
        self.project = p;
        self.saved = self.project.clone();
        self.frame_base = self.project.clone();
        self.edit_base = None;
        self.history.clear();
        self.path = path;
        self.selected = None;
        self.selected_zoom = None;
        self.playhead = 0.0;
        self.range = None;
        (self.scroll_x, self.scroll_y, self.shown_sel) = (0.0, 0.0, None);
        self.batches.clear();
        self.asked_assets.clear();
        self.media_order.clear();
        self.lib_search.clear();
        self.trans_search.clear();
        self.speed_edit = None;
        self.thumbs.clear();
        self.peaks.clear();
        self.last_sent = None;
        // (the clipboard stays: paste finds its media by path)
        self.cursor_layer_cache.clear();
        // click sounds that failed get another try in the new project (the
        // old project's queued windows were dropped when its playback stopped)
        crate::export::forget_click_failures();
        self.sel_anim = None;
        // regenerate thumbnails and waveforms
        for m in self.project.media.clone() {
            self.spawn_assets(m);
        }
    }

    pub fn spawn_assets(&mut self, m: MediaItem) {
        // (undo looks for missing ones: not for what is under way or can't be
        // made)
        if self.asked_assets.iter().any(|(id, p)| *id == m.id && *p != m.path) {
            // it is another file now (Locate…, or undoing that)
            self.asked_assets.retain(|(id, _)| *id != m.id);
            self.thumbs.remove(&m.id);
            self.peaks.remove(&m.id);
        }
        self.asked_assets.insert((m.id, m.path.clone()));
        if m.kind == MediaKind::Video {
            crate::proxy::request(&m.path);
        }
        let tx = self.import_tx.clone();
        let generation = self.generation;
        self.importing += 1;
        let _ = self.import_jobs.send(Box::new(move || {
            let plain = m.clone();
            let r = settle(
                move || {
                    let thumb = if m.has_video() {
                        media::grab_frame(&m.path, if m.kind == MediaKind::Video { (m.duration * 0.1).min(1.0) } else { 0.0 }, 192, 108).ok()
                    } else {
                        None
                    };
                    if m.has_audio {
                        media::mono(&m.path);
                    }
                    let peaks = if m.has_audio { media::peaks(&m.path).ok() } else { None };
                    let path = m.path.clone();
                    ImportResult { media: Ok(m), path, thumb, peaks, place: None, generation, fresh: false, nth: None }
                },
                // no thumbnail or waveform, but the item stays
                move || ImportResult { path: plain.path.clone(), media: Ok(plain), thumb: None, peaks: None, place: None, generation, fresh: false, nth: None },
            );
            let _ = tx.send(r);
        }));
    }

    pub fn open_path(&mut self, p: &Path) {
        if self.recording_busy() {
            self.status = "Stop the recording before opening another project.".into();
            return;
        }
        self.open_path_inner(p);
        // emoji need the pack on this machine
        let uses_emoji = self.project.tracks.iter().flat_map(|t| &t.clips).any(|c| matches!(&c.content, ClipContent::Shape(s) if s.kind == ShapeKind::Emoji));
        if uses_emoji && !crate::emoji::installed() {
            let note = "This project uses emoji: download them from Annotate › Emoji to see them.".to_string();
            self.error = Some(match self.error.take() {
                Some(e) => format!("{e}\n\n{note}"),
                None => note,
            });
        }
    }

    fn open_path_inner(&mut self, p: &Path) {
        if crate::pack::is_packed(p) {
            self.open_packed(p);
            return;
        }
        match Project::load_with_notes(p) {
            Ok((mut proj, notes)) => {
                // moved along with the project (another folder, another
                // computer): files next to it are found again
                for m in proj.media.iter_mut().filter(|m| !m.path.is_file()) {
                    if let Some(f) = p.parent().and_then(|d| near(d, &m.path)) {
                        if m.cursor_log.is_some() {
                            m.cursor_log = f.parent().map(|d| d.join("cursor.json")).filter(|l| l.is_file());
                        }
                        m.path = f;
                    }
                }
                let missing: Vec<String> = proj
                    .media
                    .iter()
                    .filter(|m| !media::is_safe_media_path(&m.path))
                    .map(|m| m.path.display().to_string())
                    .collect();
                self.reset_with(proj, Some(p.to_path_buf()));
                self.remember_recent(p);
                crate::log::note(format!("project opened: {:.0} s, {} files, {} tracks, {} clips", self.project.duration(), self.project.media.len(), self.project.tracks.len(), self.project.tracks.iter().map(|t| t.clips.len()).sum::<usize>()));
                let mut msg = notes.join("\n");
                if !missing.is_empty() {
                    if !msg.is_empty() {
                        msg.push_str("\n\n");
                    }
                    msg.push_str(&format!("These media files can't be found:\n{}\n\nIf you moved them, right-click one in Media and choose Locate….", missing.join("\n")));
                }
                if !msg.is_empty() {
                    self.error = Some(msg);
                }
                self.status = format!("Opened {}", p.display());
            }
            Err(e) => self.error = Some(format!("Could not open {}:\n{e}", p.display())),
        }
    }

    pub fn save(&mut self, save_as: bool) -> bool {
        let path = match (&self.path, save_as) {
            (Some(p), false) => Some(p.clone()),
            (own, _) => {
                let mut d = self.dialog().add_filter("CamTux project", &[PROJECT_EXT]);
                // (saving under another name begins from the one it has)
                d = match own {
                    Some(p) => {
                        let d = d.set_file_name(p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
                        match p.parent() {
                            Some(dir) => d.set_directory(dir),
                            None => d,
                        }
                    }
                    None => d.set_file_name(format!("untitled.{PROJECT_EXT}")),
                };
                d.save_file().and_then(|p| self.with_ending(p, PROJECT_EXT))
            }
        };
        let Some(path) = path else { return false };
        match self.project.save(&path) {
            Ok(()) => {
                self.saved = self.project.clone();
                self.path = Some(path.clone());
                self.status = format!("Saved {}", path.display());
                self.remember_recent(&path);
                App::clear_autosave();
                true
            }
            Err(e) => {
                self.error = Some(format!("Could not save: {e}"));
                false
            }
        }
    }

    /// A recording is under way (or still being stopped and imported):
    /// switching projects now would lose it.
    pub fn recording_busy(&self) -> bool {
        !matches!(self.rec_state, RecState::Idle) || self.stop_rx.is_some() || self.rec_rx.is_some() || self.close_after_stop || !self.rec_imports.is_empty() || self.narration.is_some()
    }

    /// A question or message is open.
    pub fn asking(&self) -> bool {
        self.ask_tutorial || self.cut_off || self.pack_job.is_some() || self.unpack_ask.is_some() || self.pending.is_some() || self.recover.is_some() || self.error.is_some() || self.quit_export || self.remove_sure.is_some() || !self.leftovers.is_empty()
    }

    pub fn remember_settings(&self) {
        Settings { record: self.rec_settings.clone(), narration_mic: self.narr_mic.clone(), narration_plays: !self.narr_mute, export: self.last_export.clone(), never_report: self.never_report, tutorial: (!self.ask_tutorial).then_some(self.tutorial) }.save();
    }

    /// An export is being made right now.
    pub fn exporting(&self) -> bool {
        self.export_job.as_ref().is_some_and(|j| j.result.lock().is_ok_and(|r| r.is_none()))
    }

    /// The file name chosen in a save window, with the right ending. That
    /// window can't have asked about an existing file whose ending is only
    /// added here, so this does.
    pub fn with_ending(&self, path: PathBuf, ext: &str) -> Option<PathBuf> {
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
            return Some(path);
        }
        // ("holiday.2026" keeps its whole name)
        let mut name = path.file_name()?.to_os_string();
        name.push(format!(".{ext}"));
        let path = path.with_file_name(name);
        if path.exists() {
            crate::log::DIALOG.store(true, std::sync::atomic::Ordering::Relaxed);
            let q = rfd::MessageDialog::new()
                .set_title("CamTux")
                .set_description(format!("{} already exists.\n\nReplace it?", path.display()))
                .set_level(rfd::MessageLevel::Warning)
                .set_buttons(rfd::MessageButtons::YesNo);
            let q = match &self.window {
                Some(w) => q.set_parent(w),
                None => q,
            };
            if q.show() != rfd::MessageDialogResult::Yes {
                return None;
            }
        }
        Some(path)
    }

    fn request(&mut self, what: Pending, ctx: &egui::Context) {
        if matches!(what, Pending::Quit) {
            // the window's close handler finishes a recording before quitting
            // and asks about unsaved changes
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if self.recording_busy() {
            self.status = "Stop the recording before opening another project.".into();
            return;
        }
        if self.dirty() {
            self.stop_playback();
            self.pending = Some(what);
        } else {
            self.do_pending(what, ctx);
        }
    }

    fn do_pending(&mut self, what: Pending, ctx: &egui::Context) {
        if !matches!(what, Pending::Quit) && self.recording_busy() {
            self.status = "Stop the recording before opening another project.".into();
            return;
        }
        match what {
            Pending::New => self.reset_with(Project::default(), None),
            Pending::OpenPath(p) => self.open_path(&p),
            Pending::Open => {
                if let Some(p) = self.dialog().add_filter("CamTux project", &[PROJECT_EXT, "zip"]).pick_file() {
                    self.open_path(&p);
                }
            }
            Pending::Quit if self.recording_busy() => {
                // a recording started while the question was open: close the
                // way the window does, which finishes and imports it first
                // (and asks about saving again once it's in)
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Pending::Quit => {
                App::end_session();
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    // ------------------------------------------------------------ import

    /// A file window that belongs to CamTux's own: it opens in front of it.
    pub fn dialog(&self) -> rfd::FileDialog {
        // (whatever happens to the dialog, or while it is open)
        self.autosave_now();
        self.plain_dialog()
    }

    pub fn plain_dialog(&self) -> rfd::FileDialog {
        crate::log::DIALOG.store(true, std::sync::atomic::Ordering::Relaxed);
        let d = rfd::FileDialog::new();
        match &self.window {
            Some(w) => d.set_parent(w),
            None => d,
        }
    }

    pub fn import_dialog(&mut self) {
        if let Some(files) = self.dialog()
            .add_filter("Media", &media::importable())
            .add_filter("All files", &["*"])
            .pick_files()
        {
            self.import_paths(files, None);
        }
    }

    /// Files dropped on the window: a project opens; media goes to the Media
    /// bin, and onto the end of the timeline when dropped on the timeline.
    pub fn drop_files(&mut self, paths: Vec<PathBuf>, at: Option<egui::Pos2>) {
        let (proj, media): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(PROJECT_EXT) || e.eq_ignore_ascii_case("zip")));
        if let Some(p) = proj.first() {
            // same unsaved-changes prompt as File › Open
            if self.dirty() {
                self.pending = Some(Pending::OpenPath(p.clone()));
            } else {
                self.open_path(p);
            }
        }
        let (subs, media): (Vec<_>, Vec<_>) = media.into_iter().partition(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("srt") || e.eq_ignore_ascii_case("vtt")));
        for s in subs {
            self.import_srt_file(&s);
        }
        if media.is_empty() {
            return;
        }
        let on_timeline = at.is_some_and(|p| self.timeline_rect.contains(p));
        let n = media.len();
        self.status = if on_timeline {
            format!("Adding {n} file(s) to the timeline…")
        } else {
            format!("Adding {n} file(s) to Media…")
        };
        self.left_tab = LeftTab::Media;
        let at = on_timeline.then(|| self.drop_place(at));
        self.import_paths(media, at);
    }

    /// Highlight where dragged files will go.
    fn paint_drop_zones(&self, ctx: &egui::Context, at: Option<egui::Pos2>) {
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("drop-zones")));
        let on_timeline = at.is_some_and(|p| self.timeline_rect.contains(p));
        for (rect, active, text) in [
            (self.tools_rect, !on_timeline, "Drop to add to Media"),
            (self.timeline_rect, on_timeline, "Drop to add to the timeline"),
        ] {
            if !rect.is_positive() {
                continue;
            }
            let r = rect.shrink(6.0);
            let (fill, stroke) = if active { (ACCENT.linear_multiply(0.16), ACCENT) } else { (Color32::from_black_alpha(90), theme::MUTED) };
            painter.rect_filled(r, 10.0, fill);
            painter.rect_stroke(r, 10.0, egui::Stroke::new(if active { 2.0 } else { 1.0 }, stroke), egui::StrokeKind::Inside);
            painter.text(r.center(), egui::Align2::CENTER_CENTER, format!("⬇  {text}"), egui::FontId::proportional(17.0), if active { theme::TEXT } else { theme::MUTED });
        }
    }

    /// Import files; with `on_timeline` also put them there one after the
    /// other, from that time (and track) on.
    pub fn import_paths(&mut self, paths: Vec<PathBuf>, on_timeline: Option<(f64, usize)>) {
        self.next_batch += 1;
        let batch = self.next_batch;
        if let Some((t, _)) = on_timeline {
            self.batches.insert(batch, Batch { at: t, next: 0, total: paths.len(), ready: Default::default() });
        }
        for (nth, path) in paths.into_iter().enumerate() {
            // an iPhone's photos become JPEGs on the way in
            let (path, before) = media::from_iphone(path);
            // a file that's already in Media is reused, not imported twice
            let same = |m: &MediaItem| m.path == path || (std::fs::canonicalize(&m.path).ok().is_some() && std::fs::canonicalize(&m.path).ok() == std::fs::canonicalize(&path).ok());
            if let Some(id) = self.project.media.iter().find(|m| same(m)).map(|m| m.id) {
                if let Some((t, ti)) = on_timeline {
                    let tid = self.project.tracks[ti.min(self.project.tracks.len() - 1)].id;
                    // (in order, also when the files before it are still
                    // being read)
                    let m = self.project.media(id).cloned();
                    self.importing += 1;
                    let tx = self.import_tx.clone();
                    let generation = self.generation;
                    let _ = self.import_jobs.send(Box::new(move || {
                        let _ = tx.send(ImportResult { media: m.ok_or_else(|| "gone".into()), path, thumb: None, peaks: None, place: Some(Placement { track_id: tid, start: t, skip: 0.0, role: Role::Normal, batch: Some((batch, nth)), link: 0 }), generation, fresh: false, nth: None });
                    }));
                } else {
                    self.status = format!("{} is already in Media", path.display());
                }
                continue;
            }
            let place = on_timeline.map(|(t, ti)| {
                let tid = self.project.tracks[ti.min(self.project.tracks.len() - 1)].id;
                Placement { track_id: tid, start: t, skip: 0.0, role: Role::Normal, batch: Some((batch, nth)), link: 0 }
            });
            self.import_nth = Some((batch, nth));
            self.import_one(path, place, before);
        }
    }

    /// `before`: what has to be done before the file can be read.
    pub fn import_one(&mut self, path: PathBuf, place: Option<Placement>, before: Option<Box<dyn FnOnce() + Send>>) {
        // (see `settle`: every job sends exactly one result)
        let nth = self.import_nth.take();
        let id = 0; // real id assigned when the result is merged
        let generation = self.generation;
        let tx = self.import_tx.clone();
        self.importing += 1;
        let _ = self.import_jobs.send(Box::new(move || {
            if let Some(b) = before {
                b();
            }
            let (failed, fplace) = (path.clone(), place);
            let r = settle(
                move || {
                    // GUI tests: a slow (or crashing) import, to exercise
                    // what waits for one
                    if std::env::var_os("CAMTUX_REC_TEST").is_some() {
                        if let Some(ms) = std::env::var("CAMTUX_TEST_IMPORT_DELAY_MS").ok().and_then(|v| v.parse::<u64>().ok()) {
                            std::thread::sleep(std::time::Duration::from_millis(ms.min(30_000)));
                        }
                        if std::env::var_os("CAMTUX_TEST_IMPORT_PANIC").is_some() {
                            panic!("test: import panics");
                        }
                    }
                    let m = media::probe(&path, id).map_err(|e| e.to_string());
                    // on the timeline right away; its thumbnail and waveform
                    // follow (see `poll_imports`)
                    ImportResult { media: m, path, thumb: None, peaks: None, place, generation, fresh: true, nth }
                },
                // a reader that crashed still answers, so the import count
                // and the recording guard settle (and the user hears of it)
                move || ImportResult { media: Err("CamTux couldn't read this file (its reader crashed)".into()), path: failed, thumb: None, peaks: None, place: fplace, generation, fresh: true, nth },
            );
            let _ = tx.send(r);
        }));
    }

    fn poll_imports(&mut self, ctx: &egui::Context) {
        while let Ok(r) = self.import_rx.try_recv() {
            self.importing = self.importing.saturating_sub(1);
            if r.fresh {
                self.rec_imports.remove(&r.path);
            }
            if r.generation != self.generation {
                continue; // started for a project that's no longer open
            }
            match r.media {
                Ok(mut m) => {
                    if r.fresh {
                        m.id = self.project.new_id();
                        // (an undone import may have had this id)
                        self.thumbs.remove(&m.id);
                        self.peaks.remove(&m.id);
                    } else if self.project.media(m.id).is_none() {
                        continue;
                    }
                    if let Some((w, h, rgba)) = r.thumb {
                        let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                        self.thumbs.insert(m.id, ctx.load_texture(format!("thumb{}", m.id), img, Default::default()));
                    }
                    if let Some(pk) = r.peaks {
                        self.peaks.insert(m.id, Arc::new(pk));
                    }
                    if self.project.media(m.id).is_none() {
                        // (in the order they were chosen in, not in the order
                        // they were read in)
                        let later = |x: &MediaItem| self.media_order.get(&x.id).zip(r.nth).is_some_and(|(x, n)| x.0 == n.0 && x.1 > n.1);
                        let at = self.project.media.iter().position(later).unwrap_or(self.project.media.len());
                        if let Some(n) = r.nth {
                            self.media_order.insert(m.id, n);
                        }
                        self.project.media.insert(at, m.clone());
                        self.status = format!("Imported {}", m.name());
                        if m.cursor_log.as_deref().is_some_and(crate::media::cursor_log_too_big) {
                            // a dialog, not the status line (a later import
                            // would overwrite that)
                            let note = format!("{}: its cursor log is too large to read, so cursor effects, the editable cursor and click sounds are off for it.", m.name());
                            self.error = Some(match self.error.take() {
                                Some(e) => format!("{e}\n\n{note}"),
                                None => note,
                            });
                        }
                    }
                    if r.fresh {
                        self.spawn_assets(m.clone());
                    }
                    if let Some(pl) = r.place {
                        self.place_import(Some(m.id), pl);
                    }
                }
                Err(e) => {
                    // (several can fail: say so for each)
                    let e = format!("Could not import {}:\n{e}", r.path.display());
                    self.add_error(e);
                    if let Some(pl) = r.place {
                        self.place_import(None, pl);
                    }
                }
            }
        }
    }

    /// Show a message, below the one that is already there.
    pub fn add_error(&mut self, e: String) {
        self.error = Some(match self.error.take() {
            Some(old) if old.contains(&e) => old,
            Some(old) => format!("{old}\n\n{e}"),
            None => e,
        });
    }

    /// An imported file (None: it couldn't be read) goes on the timeline,
    /// after the ones it was dropped with that come before it.
    fn place_import(&mut self, id: Option<Id>, pl: Placement) {
        self.hold_step = false;
        let Some((b, nth)) = pl.batch else {
            if let Some(id) = id {
                self.add_media_clip(id, pl);
            }
            return;
        };
        let Some(batch) = self.batches.get_mut(&b) else { return };
        batch.ready.insert(nth, id.map(|id| (id, pl)));
        while let Some(batch) = self.batches.get_mut(&b)
            && let Some(turn) = batch.ready.remove(&batch.next)
        {
            batch.next += 1;
            let done = batch.next >= batch.total;
            if let Some((id, mut pl)) = turn {
                pl.start = batch.at;
                batch.at += self.project.media(id).map(|m| m.duration).unwrap_or(0.0);
                self.add_media_clip(id, pl);
            }
            if done {
                self.batches.remove(&b);
            }
        }
    }

    pub fn add_media_clip(&mut self, media_id: Id, pl: Placement) {
        let Some(m) = self.project.media(media_id).cloned() else { return };
        // like Camtasia: the first video in an empty project sets the canvas size
        let empty = self.project.tracks.iter().all(|t| t.clips.is_empty());
        if empty && m.kind == MediaKind::Video && m.width >= 16 && m.height >= 16 && pl.role == Role::Normal {
            self.project.width = m.width & !1;
            self.project.height = m.height & !1;
        }
        let mut c = self.project.make_clip(ClipContent::Media { media_id }, pl.start, m.duration);
        c.link = pl.link;
        if pl.skip > 0.0 && pl.skip < c.duration - 0.05 {
            c.src_in += pl.skip;
            c.duration -= pl.skip;
        }
        if pl.role == Role::Webcam {
            let s = (self.project.width as f32 * 0.25) / m.width.max(1) as f32;
            c.xform.scale = s;
            c.xform.cx = self.project.width as f32 - m.width as f32 * s / 2.0 - 40.0;
            c.xform.cy = self.project.height as f32 - m.height as f32 * s / 2.0 - 40.0;
        }
        let ti = self.project.tracks.iter().position(|t| t.id == pl.track_id).unwrap_or(0);
        let id = c.id;
        self.project.place_clip(c, ti);
        self.selected = Some(id);
    }

    /// First unlocked track index >= `from` with room for [start, start+dur).
    pub fn free_track_from(&mut self, from: usize, start: f64, dur: f64) -> usize {
        let mut i = from;
        loop {
            if i >= self.project.tracks.len() {
                self.project.add_track();
            }
            let t = &self.project.tracks[i];
            // (what lands on a hidden or muted track is there, but can't be
            // seen or heard: only when that track was pointed at)
            // (captions have theirs for themselves)
            let captions = t.name == "Captions" && !t.clips.is_empty();
            if !t.locked && !captions && t.fits(start, dur, None) && (i == from || !(t.hidden || t.muted)) {
                return i;
            }
            i += 1;
        }
    }

    pub fn add_annotation(&mut self, content: ClipContent) {
        let start = self.playhead;
        // on top of what is visible at this moment (not of the whole
        // timeline: every callout would get a track of its own)
        let ti = self.project.track_above(start, 5.0);
        let mut c = self.project.make_clip(content, start, 5.0);
        // not exactly on top of the one added before
        let step = self.project.height as f32 * 0.06;
        let taken = |x: &Xform| self.project.tracks.iter().flat_map(|t| &t.clips).any(|o| o.active_at(start) && o.media_id().is_none() && (o.xform.cx - x.cx).abs() < 2.0 && (o.xform.cy - x.cy).abs() < 2.0);
        while taken(&c.xform) && c.xform.cy < self.project.height as f32 * 0.85 {
            c.xform.cx += step;
            c.xform.cy += step;
        }
        if matches!(&c.content, ClipContent::Text(t) if t.typewriter > 0.0) {
            self.status = "Its letters appear while it plays".into();
        }
        let id = c.id;
        self.project.place_clip(c, ti);
        self.selected = Some(id);
        self.reveal = true;
    }

    // ------------------------------------------------------------ editing

    /// Split the selected clip at the playhead. If the playhead isn't on it:
    /// what is there on its track, else on every unlocked track.
    pub fn split_at_playhead(&mut self) {
        let t = self.playhead;
        let under = |tr: &Track| tr.clips.iter().find(|c| c.active_at(t)).map(|c| c.id);
        let own = self.selected.and_then(|id| self.project.find_clip(id)).map(|(ti, _)| ti);
        let here = own.and_then(|ti| under(&self.project.tracks[ti]));
        if let Some(id) = here {
            if self.project.is_locked(id) {
                self.status = "That clip's track is locked".into();
            } else if let Some(right) = self.project.split_linked(id, t) {
                // the part after the cut stays selected: S again further on
                // cuts it again
                self.selected = Some(right);
            } else {
                self.status = "Too close to the clip's edge to split".into();
            }
            return;
        }
        let ids: Vec<Id> = self.project.tracks.iter().filter(|tr| !tr.locked).filter_map(under).collect();
        // (its sound may be cut along with the picture: not twice)
        let mut n = 0;
        for id in ids {
            if self.project.clip(id).is_some_and(|c| c.active_at(t)) && self.project.split_linked(id, t).is_some() {
                n += 1;
            }
        }
        if n == 0 {
            self.status = "Nothing to split at the playhead".into();
        }
    }

    /// Is the selected clip on a locked track? (Says so.)
    fn selection_locked(&mut self) -> bool {
        let locked = self.selected.is_some_and(|id| self.project.is_locked(id));
        if locked {
            self.status = "That clip's track is locked".into();
        }
        locked
    }

    pub fn delete_selection(&mut self) {
        // what was picked last goes: a zoom or an arrow before the clip
        if self.left_tab == LeftTab::Effects
            && let Some(z) = self.selected_zoom.take()
        {
            self.project.zooms.retain(|k| k.id != z);
            self.status = "Zoom deleted".into();
        } else if let Some(an) = self.sel_anim.filter(|_| !self.selection_locked())
            && let Some(c) = self.selected.and_then(|id| self.project.clip_mut(id))
            && c.anims.iter().any(|a| a.id == an)
        {
            c.anims.retain(|a| a.id != an);
            self.sel_anim = None;
            self.status = "Animation deleted".into();
        } else if let Some((a, b)) = self.range {
            self.project.cut_range(a, b, false);
            self.range = None;
        } else if !self.selection_locked()
            && self.selected.is_none()
        {
            self.status = "Nothing is selected".into();
        } else if !self.selection_locked()
            && let Some(id) = self.selected.take()
        {
            self.project.remove_clip(id);
        }
    }

    pub fn ripple_delete_selection(&mut self) {
        if self.range.is_some() {
            self.ripple_cut_range();
        } else if !self.selection_locked()
            && let Some(id) = self.selected.take()
        {
            self.project.ripple_delete_linked(id);
        }
    }

    pub fn ripple_cut_range(&mut self) {
        if let Some((a, b)) = self.range.take() {
            self.project.cut_range(a, b, true);
            self.seek(a);
        }
    }

    /// Ctrl+X: the selected range (closing the gap), else the selected clip.
    pub fn cut(&mut self, ctx: &egui::Context) {
        if let Some((a, b)) = self.range {
            self.copy_range(ctx, a, b);
            self.ripple_cut_range();
        } else if self.selected.is_some() && !self.selection_locked() {
            self.copy_selected(ctx);
            self.delete_selection();
        }
    }

    pub fn duplicate_selected(&mut self) {
        let Some(id) = self.selected else { return };
        let Some((ti, ci)) = self.project.find_clip(id) else { return };
        let mut c = self.project.tracks[ti].clips[ci].clone();
        c.id = self.project.new_id();
        c.start = c.end();
        c.link = 0;
        let nid = c.id;
        let ti = self.free_track_from(ti, c.start, c.duration);
        self.project.place_clip(c, ti);
        self.selected = Some(nid);
    }

    pub fn separate_audio(&mut self) {
        let Some(id) = self.selected else {
            self.status = "Select a video clip with sound first".into();
            return;
        };
        let Some(c) = self.project.clip(id).cloned() else { return };
        let Some(m) = c.media_id().and_then(|mid| self.project.media(mid)) else { return };
        if !(m.has_audio && m.kind == MediaKind::Video) {
            self.status = "Select a video clip with sound to separate them".into();
            return;
        }
        if c.mute_audio || c.hide_video {
            self.status = "This clip's video and sound are already separate".into();
            return;
        }
        if self.selection_locked() {
            return;
        }
        let mut a = c.clone();
        a.id = self.project.new_id();
        a.hide_video = true;
        a.link = 0;
        a.trans_in = None;
        a.trans_out = None;
        let (ti, _) = self.project.find_clip(id).unwrap();
        let target = self.free_track_from(ti + 1, a.start, a.duration);
        self.project.place_clip(a, target);
        if let Some(v) = self.project.clip_mut(id) {
            v.mute_audio = true;
        }
    }

    /// How often a file is used on the timeline.
    pub fn uses(&self, id: Id) -> usize {
        self.project.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.media_id() == Some(id)).count()
    }

    pub fn remove_media(&mut self, id: Id) {
        self.remove_sure = None;
        for t in &mut self.project.tracks {
            t.clips.retain(|c| c.media_id() != Some(id));
        }
        self.project.media.retain(|m| m.id != id);
        if self.selected.and_then(|s| self.project.clip(s)).is_none() {
            self.selected = None;
        }
    }

    pub fn undo(&mut self) {
        // what is being made hasn't changed anything yet: it is called off
        if self.jobs.freeze.take().is_some() {
            self.status = "The frame wasn't frozen".into();
            return;
        }
        // an edit that is still going on (typing) is a step of its own
        if let Some(b) = self.edit_base.take()
            && b != self.project
        {
            self.history.push(b);
        }
        if self.history.undo(&mut self.project) {
            self.status = "Undone".into();
            self.after_history();
        }
    }
    pub fn redo(&mut self) {
        self.edit_base = None;
        if self.history.redo(&mut self.project) {
            self.status = "Done again".into();
            self.after_history();
        }
    }

    fn after_history(&mut self) {
        self.edit_gen += 1;
        self.frame_base = self.project.clone();
        if self.selected.is_some_and(|id| self.project.clip(id).is_none()) {
            self.selected = None;
        }
        if self.selected_zoom.is_some_and(|z| self.project.zooms.iter().all(|k| k.id != z)) {
            self.selected_zoom = None;
        }
        // media that came back needs its thumbnail and waveform
        let missing: Vec<MediaItem> = self
            .project
            .media
            .iter()
            .filter(|m| (m.has_video() && !self.thumbs.contains_key(&m.id)) || (m.has_audio && !self.peaks.contains_key(&m.id)) || self.asked_assets.iter().any(|(id, p)| *id == m.id && *p != m.path))
            .filter(|m| !self.asked_assets.contains(&(m.id, m.path.clone())))
            .cloned()
            .collect();
        for m in missing {
            self.spawn_assets(m);
        }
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

    fn start_playback(&mut self) {
        self.play_from_here(true);
    }

    /// Start playing at the playhead, with or without the timeline's sound.
    pub fn play_from_here(&mut self, sound: bool) {
        let gate = Gate::new(if sound { 2 } else { 1 });
        self.sound_facts = None;
        if sound {
            let ask = export::AudioPreview::unknown(&self.project, self.playhead);
            if ask.is_empty() {
                self.audio.start(&self.project, self.playhead, &gate);
            } else {
                // (never here: the window would stand still meanwhile)
                self.audio.stop();
                let (tx, rx) = channel();
                std::thread::spawn(move || {
                    let jobs: Vec<_> = ask.into_iter().map(|p| std::thread::spawn(move || media::mono(&p))).collect();
                    for j in jobs {
                        let _ = j.join();
                    }
                    let _ = tx.send(());
                });
                self.sound_facts = Some(rx);
            }
        }
        let p = Arc::new(self.project.clone());
        self.preview.play(p.clone(), self.playhead, gate.clone(), self.preview_width);
        self.play_base = Some((p.clone(), p));
        self.follow = true;
        let now = Instant::now();
        self.playing = Some((now + std::time::Duration::from_secs(24 * 3600), self.playhead));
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
            self.status = "Drag over an empty part of the timeline to select what to play".into();
        }
    }

    /// Find silent stretches in the selected clip (or every sound clip in the
    /// selected range) and ripple-cut them, in the background.
    pub fn remove_silences(&mut self) {
        // a selected clip limits the search to its time span, but every
        // audible clip there must be silent too, because the ripple cut
        // affects all tracks
        let span = self.selected.and_then(|id| self.project.clip(id)).map(|c| (c.start, c.end()));
        if span.is_none() && self.range.is_none() {
            self.error = Some("Select a clip with sound, or drag over an empty part of the timeline to select a range, first.".into());
            return;
        }
        let clips: Vec<Clip> = {
            let (a, b) = span.or(self.range).unwrap_or((0.0, f64::MAX));
            self.project
                .tracks
                .iter()
                .filter(|t| !t.muted)
                .flat_map(|t| t.clips.iter())
                .filter(|c| c.start < b && c.end() > a && !c.mute_audio)
                .filter(|c| c.media_id().and_then(|m| self.project.media(m)).map(|m| m.has_audio).unwrap_or(false))
                .cloned()
                .collect()
        };
        if clips.is_empty() {
            self.error = Some("Select a clip with sound (or a range containing some) first.".into());
            return;
        }
        let p = self.project.clone();
        let (db, len) = (self.sil_db, self.sil_len);
        let range = span.or(self.range);
        let (tx, rx) = channel();
        self.sil_gen = self.edit_gen;
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            // a silence counts only where *every* chosen clip is silent
            let mut common: Option<Vec<(f64, f64)>> = None;
            for c in &clips {
                match export::detect_silences(&p, c, db, len, 0.12) {
                    Ok(mut v) => {
                        // outside its own span a clip doesn't make sound
                        v.push((f64::MIN, c.start));
                        v.push((c.end(), f64::MAX));
                        common = Some(match common {
                            None => v,
                            Some(prev) => intersect(&prev, &v),
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e.to_string()));
                        return;
                    }
                }
            }
            let (lo, hi) = range.unwrap_or((
                clips.iter().map(|c| c.start).fold(f64::MAX, f64::min),
                clips.iter().map(|c| c.end()).fold(0.0, f64::max),
            ));
            // (where none of them plays there is no pause to take out: that is
            // a title, or a part without narration)
            let mut spans: Vec<(f64, f64)> = vec![];
            let mut sorted: Vec<(f64, f64)> = clips.iter().map(|c| (c.start, c.end())).collect();
            sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (a, b) in sorted {
                match spans.last_mut() {
                    Some(l) if a <= l.1 + 1e-6 => l.1 = l.1.max(b),
                    _ => spans.push((a, b)),
                }
            }
            let v: Vec<(f64, f64)> = intersect(&common.unwrap_or_default(), &spans)
                .into_iter()
                .map(|(a, b)| (a.max(lo), b.min(hi)))
                .filter(|(a, b)| b - a > 0.05)
                .collect();
            let _ = tx.send(Ok(v));
            }));
            if r.is_err() {
                let _ = tx2.send(Err("internal error".into()));
            }
        });
        self.sil_rx = Some(rx);
        self.sil_busy = true;
        self.status = "Looking for silences…".into();
    }

    fn poll_silences(&mut self) {
        let Some(rx) = &self.sil_rx else { return };
        let Ok(r) = rx.try_recv() else { return };
        self.sil_rx = None;
        self.sil_busy = false;
        if self.sil_gen != self.edit_gen {
            self.status = "The project changed while looking for silences, so nothing was cut. Run it again.".into();
            return;
        }
        match r {
            Ok(mut v) => {
                let total: f64 = v.iter().map(|(a, b)| b - a).sum();
                v.sort_by(|a, b| b.0.total_cmp(&a.0));
                for (a, b) in &v {
                    self.project.cut_range(*a, *b, true);
                }
                self.range = None;
                self.status = format!("Removed {} silence{} ({:.1} s). Undo with {}.", v.len(), if v.len() == 1 { "" } else { "s" }, total, crate::system::keys("Ctrl+Z"));
            }
            Err(e) => self.error = Some(format!("Silence detection failed: {e}")),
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
    fn advance_playhead(&mut self) {
        if let Some((gate, asked)) = &self.gate {
            if self.sound_facts.as_ref().is_some_and(|rx| rx.try_recv() != Err(std::sync::mpsc::TryRecvError::Empty)) {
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
                crate::log::note(format!("playback: ready after {:.2} s (at {:.0} s of {:.0}, {} tracks, {clips} clips, {} fps)", asked.elapsed().as_secs_f64(), self.playhead, self.project.duration(), self.project.tracks.len(), self.project.fps));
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

    fn update_preview(&mut self, ctx: &egui::Context) {
        if self.playing.is_some() {
            self.advance_playhead();
            ctx.request_repaint();
        }
        if self.playing.is_none() {
            let editing_zoom = self.selected_zoom.is_some() && self.left_tab == LeftTab::Effects;
            // compare in place; only clone the project when it actually changed
            let stale = match &self.last_sent {
                Some((p, t, w, z)) => *t != self.playhead || *w != self.preview_width || *z != editing_zoom || **p != self.project,
                None => true,
            };
            if stale {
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
        } else if let Some((shown, heard)) = &mut self.play_base {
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

    /// Look, now and then, whether the project's files are still there. (On a
    /// thread: a drive that went away can take seconds to say so.)
    fn poll_missing(&mut self) {
        if let Some(rx) = &self.missing_rx {
            match rx.try_recv() {
                Ok(m) => {
                    self.missing = m;
                    self.missing_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.missing_rx = None,
                Err(_) => {}
            }
        } else if self.missing_at.is_none_or(|t| t.elapsed().as_secs() >= 5) {
            self.missing_at = Some(Instant::now());
            let files: Vec<(Id, PathBuf)> = self.project.media.iter().map(|m| (m.id, m.path.clone())).collect();
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let _ = tx.send(files.into_iter().filter(|(_, p)| !p.is_file()).map(|(id, _)| id).collect());
            });
            self.missing_rx = Some(rx);
        }
    }

    /// Point a media item to its file, and others that are missing to the
    /// files of the same name next to it.
    pub fn locate_media(&mut self, id: Id) {
        let Some(m) = self.project.media(id).cloned() else { return };
        let name = m.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let Some(p) = self.dialog().set_title(format!("Where is {name}?")).add_filter("Media", media::MEDIA_EXTS).pick_file() else { return };
        let dir = p.parent().map(Path::to_path_buf);
        if let Err(e) = self.relink(id, &p) {
            self.add_error(format!("Could not use {}:\n{e}", p.display()));
            return;
        }
        let mut n = 1;
        for o in self.missing.clone() {
            let Some(o) = self.project.media(o).cloned().filter(|o| o.id != id) else { continue };
            if let (Some(d), Some(f)) = (&dir, o.path.file_name())
                && d.join(f).is_file()
                && self.relink(o.id, &d.join(f)).is_ok()
            {
                n += 1;
            }
        }
        self.status = format!("Found {n} file{}", if n == 1 { "" } else { "s" });
        self.missing_at = None;
    }

    fn relink(&mut self, id: Id, p: &Path) -> anyhow::Result<()> {
        let new = media::probe(p, id)?;
        let old = self.project.media.iter_mut().find(|m| m.id == id).ok_or_else(|| anyhow::anyhow!("it isn't in the project any more"))?;
        anyhow::ensure!(old.kind == new.kind, "that is another kind of file");
        let (was, is, name) = (old.duration, new.duration, new.name());
        let warn = (new.kind != MediaKind::Image && (was - is).abs() > 0.5).then(|| format!("{name} is {}, but the file that was used here was {}. Is it the right one? Clips may show another moment, or stop early.", fmt_time(is), fmt_time(was)));
        *old = new.clone();
        self.missing.remove(&id);
        self.thumbs.remove(&id);
        self.peaks.remove(&id);
        self.spawn_assets(new);
        if let Some(w) = warn {
            self.add_error(w);
        }
        Ok(())
    }

    /// Answers of the background lookups (devices, ffmpeg).
    fn poll_lookups(&mut self, ctx: &egui::Context) {
        if self.want_devices {
            self.refresh_devices(ctx);
        }
        if let Some(rx) = &self.dev_rx {
            match rx.try_recv() {
                Ok([mics, outputs, webcams]) => {
                    (self.mics, self.outputs, self.webcams) = (mics, outputs, webcams);
                    self.dev_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.dev_rx = None,
                Err(_) => {}
            }
        }
        if let Some(rx) = &self.tools_rx
            && let Ok(ok) = rx.try_recv()
        {
            self.tools_rx = None;
            if !ok {
                self.error = Some(format!("ffmpeg and ffprobe were not found. CamTux uses them for all decoding and encoding.\n\n{}", if cfg!(target_os = "macos") { "They belong inside CamTux.app: download CamTux again, or install them with Homebrew: brew install ffmpeg" } else { "On CachyOS/Arch: sudo pacman -S ffmpeg" }));
            }
        }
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

    fn launch_recorder(&mut self) {
        crate::log::note(format!("recording starts: {} fps", self.rec_settings.fps));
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
            RecState::Starting if self.rec_after.is_none() => self.rec_after = Some(true),
            _ => {}
        }
    }

    /// Esc: call off a recording that is about to begin.
    fn cancel_recording(&mut self) -> bool {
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
    fn record_key(&mut self) {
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

    fn poll_recording(&mut self, ctx: &egui::Context) {
        while self.hotkey_rx.try_recv().is_ok() {
            self.toggle_recording();
        }
        while let Ok(cmd) = self.ipc_rx.try_recv() {
            match cmd.as_str() {
                "toggle" => self.toggle_recording(),
                "stop" => self.stop_recording(),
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
        if matches!(self.rec_state, RecState::Recording(_) | RecState::Starting) {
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
    fn import_recording(&mut self, f: RecordedFiles) {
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
    fn place_recording(&mut self, a: Arrived) {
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
        let start = self.project.duration();
        if empty {
            self.project.tracks.clear();
            if let Some((_, m)) = takes.iter().find(|(t, _)| t.source == Source::Screen).or(takes.iter().find(|(t, _)| t.source == Source::Camera)) {
                self.project.width = m.width.clamp(16, 7680) & !1;
                self.project.height = m.height.clamp(16, 4320) & !1;
                self.project.fps = a.fps.clamp(5, 120);
            }
        }
        // time counts from the first picture of the screen: what the others
        // recorded before it is left out
        let zero = takes.iter().filter(|(t, _)| t.source == Source::Screen).map(|(t, _)| t.offset).reduce(f64::min).unwrap_or(0.0);
        let link = self.project.new_id();
        let mut screen = None;
        let mut added = vec![];
        for source in Source::ALL {
            let ours: Vec<_> = takes.iter().filter(|(t, _)| t.source == source).cloned().collect();
            if ours.is_empty() {
                continue;
            }
            // (the next recording goes on where the last one is)
            let ti = self.project.tracks.iter().position(|t| t.name == source.label() && !t.locked && !t.muted && !t.hidden && t.clips.iter().all(|c| c.end() <= start + 1e-6)).unwrap_or_else(|| {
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
                if let Some(e) = self.project.tracks[ti].clips.last().map(|l| l.end()).filter(|e| *e > c.start) {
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
                let id = c.id;
                self.project.tracks[ti].clips.push(c);
                self.selected = Some(screen.unwrap_or(id));
            }
        }
        for m in added {
            self.spawn_assets(m);
        }
        record::mark_finished(&a.dir);
        self.playhead = start;
        self.reveal = true;
        self.status = format!("Recording saved in {}", a.dir.display());
        if !self.rec_report.is_empty() {
            let t = std::mem::take(&mut self.rec_report).join("\n");
            self.add_error(format!("The recording is on the timeline, but:\n\n{t}"));
        }
    }

    // ------------------------------------------------------------ export

    pub fn start_export(&mut self) {
        if self.exporting() {
            return;
        }
        let Some(d) = &self.export_dialog else { return };
        let loud = if d.normalize && d.kind != 2 { Some(d.lufs) } else { None };
        let kind = d.kind();
        let (ext, label) = (kind.ext(), kind.label());
        let scale = if d.kind == 2 { d.gif_scale } else { d.scale };
        let range = if d.only_range { self.range } else { None };
        let base = self
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "export".into());
        let Some(out) = self.dialog()
            .add_filter(label, &[ext])
            .set_file_name(format!("{base}.{ext}"))
            .save_file()
        else {
            return;
        };
        let Some(out) = self.with_ending(out, ext) else { return };
        self.last_export = self.export_dialog.take();
        self.remember_settings();
        self.export_began = Some(Instant::now());
        self.stop_playback();
        self.export_job = Some(export::start_export(self.project.clone(), out, kind, range, scale, loud));
    }

    // ------------------------------------------------------------ shortcuts

    /// A window that has to be answered first is open.
    fn modal_open(&self) -> bool {
        self.asking() || self.rec_dialog || self.export_dialog.is_some()
    }

    /// Esc closes the topmost window.
    fn close_modal(&mut self) {
        if self.guide.take().is_some() || self.error.take().is_some() {
        } else if self.pending.take().is_some() {
            self.updater.restart = false;
        } else if std::mem::take(&mut self.cut_off) {
        } else if self.ask_tutorial {
            self.set_tutorial(false);
        } else if self.unpack_ask.take().is_some() || self.pack_job.is_some() {
            self.stop_packing();
        } else if self.remove_sure.take().is_some() {
        } else if std::mem::take(&mut self.quit_export) {
            // (it goes on exporting)
            self.updater.restart = false;
        } else if self.rec_dialog {
            self.rec_dialog = false;
        } else {
            self.export_dialog = None;
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        // keys pressed in the frame in which Esc ends typing belong to the
        // text (and Esc itself only ends the typing)
        if self.was_typing && ctx.input(|i| i.key_pressed(Key::Escape)) {
            return;
        }
        // an open menu has the keyboard: Esc closes it
        if egui::Popup::is_any_open(ctx) {
            return;
        }
        if self.modal_open() {
            // (a message has one button: Enter presses it too)
            if self.error.is_some() && !ctx.text_edit_focused() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
                self.error = None;
                return;
            }
            if !ctx.text_edit_focused() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                self.close_modal();
            }
            return;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F1)) {
            self.show_shortcuts ^= true;
        }
        if self.changelog.is_none() && self.guide.is_some() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.guide = None;
            return;
        }
        // (while reading, keys don't edit the project behind the guide)
        if self.guide.is_some() && self.changelog.is_none() {
            return;
        }
        // (the changelog is on top of the others)
        if self.changelog.is_some() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.changelog = None;
            return;
        }
        if (self.show_shortcuts || self.show_about) && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            (self.show_shortcuts, self.show_about) = (false, false);
            return;
        }
        if self.project_dialog && !ctx.text_edit_focused() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.project_dialog = false;
            return;
        }
        if self.updater.shown() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.updater.hide();
        }
        // these work while typing too (Ctrl+S above all)
        let mut file: Vec<&'static str> = self.after_typing.take().into_iter().collect();
        let waiting = !file.is_empty();
        ctx.input_mut(|i| {
            for (m, k, name) in [
                (Modifiers::COMMAND | Modifiers::SHIFT, Key::S, "saveas"),
                (Modifiers::COMMAND, Key::S, "save"),
                (Modifiers::COMMAND, Key::O, "open"),
                (Modifiers::COMMAND, Key::N, "new"),
                (Modifiers::COMMAND, Key::I, "import"),
                (Modifiers::COMMAND, Key::E, "export"),
                (Modifiers::COMMAND, Key::R, "record"),
                (Modifiers::COMMAND, Key::Q, "quit"),
            ] {
                if i.consume_key(m, k) {
                    file.push(name);
                }
            }
        });
        // a number still being typed counts first
        if !waiting
            && let Some(f) = file.first()
            && ctx.text_edit_focused()
            && let Some(id) = ctx.memory(|m| m.focused())
        {
            ctx.memory_mut(|m| m.surrender_focus(id));
            self.after_typing = Some(f);
            ctx.request_repaint();
            return;
        }
        for f in file {
            match f {
                "save" => {
                    self.save(false);
                }
                "saveas" => {
                    self.save(true);
                }
                "open" => self.request(Pending::Open, ctx),
                "new" => self.request(Pending::New, ctx),
                "import" => self.import_dialog(),
                "export" => self.open_export_dialog(),
                "quit" => self.request(Pending::Quit, ctx),
                _ => self.record_key(),
            }
        }
        if ctx.egui_wants_keyboard_input() {
            if ctx.text_edit_focused() {
                return;
            }
            // Tab put the focus on a button: the keys are the editor's again
            if let Some(id) = ctx.memory(|m| m.focused()) {
                ctx.memory_mut(|m| m.surrender_focus(id));
            }
        }
        let mut actions: Vec<&str> = vec![];
        ctx.input_mut(|i| {
            // holding a key down repeats only what makes sense repeated
            i.events.retain(|e| match e {
                egui::Event::Key { key, repeat: true, .. } => {
                    matches!(key, Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Z | Key::Y | Key::J | Key::OpenBracket | Key::CloseBracket)
                }
                _ => true,
            });
            // egui reports Ctrl+X as a clipboard Cut event, not a key press
            // (and Shift+Delete too, on Windows)
            if i.events.iter().any(|e| matches!(e, egui::Event::Cut)) {
                actions.push(if i.modifiers.shift { "rippledel" } else { "cut" });
            }
            let ctrl = Modifiers::COMMAND;
            let cs = Modifiers::COMMAND | Modifiers::SHIFT;
            let mut sc = |m: Modifiers, k: Key, name: &'static str| {
                if i.consume_key(m, k) {
                    actions.push(name);
                }
            };
            sc(cs, Key::Z, "redo");
            sc(ctrl, Key::Z, "undo");
            sc(ctrl, Key::Y, "redo");
            sc(ctrl, Key::D, "dup");
            sc(ctrl, Key::X, "cut");
            sc(Modifiers::SHIFT, Key::Space, "playsel");
            sc(Modifiers::NONE, Key::Space, "play");
            sc(Modifiers::NONE, Key::S, "split");
            // (before plain Delete, which takes it with Shift as well)
            sc(Modifiers::SHIFT, Key::Delete, "rippledel");
            sc(Modifiers::SHIFT, Key::Backspace, "rippledel");
            sc(Modifiers::NONE, Key::Delete, "delete");
            sc(Modifiers::NONE, Key::Backspace, "delete");
            sc(Modifiers::NONE, Key::Home, "home");
            sc(Modifiers::NONE, Key::End, "end");
            sc(Modifiers::NONE, Key::ArrowLeft, "left");
            sc(Modifiers::NONE, Key::ArrowRight, "right");
            sc(Modifiers::NONE, Key::Escape, "esc");
            sc(Modifiers::NONE, Key::M, "marker");
            sc(Modifiers::NONE, Key::OpenBracket, "prevmarker");
            sc(Modifiers::NONE, Key::CloseBracket, "nextmarker");
            sc(Modifiers::NONE, Key::J, "jback");
            sc(Modifiers::NONE, Key::K, "kstop");
            sc(Modifiers::NONE, Key::L, "lplay");
            sc(Modifiers::NONE, Key::F, "freeze");
        });
        let (copy, paste) = ctx.input(|i| {
            (
                i.events.iter().any(|e| matches!(e, egui::Event::Copy)),
                i.events.iter().any(|e| matches!(e, egui::Event::Paste(_))),
            )
        });
        if copy {
            self.copy_selected(ctx);
        }
        if !paste && ctx.input(|i| !i.modifiers.command || i.key_released(Key::V)) {
            self.paste_held = false;
        }
        if paste {
            // a held key keeps pasting: once is meant
            // (the first repeat comes after half a second, the others quickly)
            let held = std::mem::replace(&mut self.paste_held, true) && self.last_paste.is_some_and(|t| t.elapsed().as_millis() < 1000);
            self.last_paste = Some(Instant::now());
            if !held {
                self.paste();
            }
        }
        for a in actions {
            let frame = 1.0 / self.project.fps as f64;
            match a {
                "undo" => self.undo(),
                "redo" => self.redo(),
                "dup" => self.duplicate_selected(),
                "cut" => self.cut(ctx),
                "play" => self.toggle_play(),
                "playsel" => self.play_selection(),
                "split" => self.split_at_playhead(),
                "delete" => self.delete_selection(),
                "home" => self.seek(0.0),
                "end" => self.seek(self.project.duration()),
                "left" => self.seek(self.playhead - frame),
                "right" => self.seek(self.playhead + frame),
                "rippledel" => self.ripple_delete_selection(),
                "marker" => self.add_marker(),
                "prevmarker" => self.jump_marker(false),
                "nextmarker" => self.jump_marker(true),
                "jback" => self.seek(self.playhead - 5.0),
                "kstop" => self.stop_playback(),
                "lplay" => {
                    if self.playing.is_none() {
                        self.toggle_play();
                    }
                }
                "freeze" => self.freeze_frame(3.0),
                "esc" if self.cancel_recording() => {}
                "esc" => {
                    if self.export_job.is_some() && !self.exporting() {
                        self.export_job = None;
                        continue;
                    }
                    self.selected = None;
                    self.range = None;
                    self.selected_zoom = None;
                }
                _ => {}
            }
        }
    }

    pub fn open_export_dialog(&mut self) {
        if self.exporting() {
            self.status = "An export is still being made: wait for it, or cancel it first".into();
            return;
        }
        self.export_job = None;
        if self.project.duration() <= 0.0 {
            self.status = "There is nothing on the timeline to export yet".into();
            return;
        }
        // (a range left over from editing isn't meant: it is offered, not
        // assumed)
        let audio_only = self.project.tracks.iter().flat_map(|t| &t.clips).all(|c| {
            c.media_id().and_then(|m| self.project.media(m)).map(|m| m.kind == MediaKind::Audio).unwrap_or(false)
        }) && self.project.duration() > 0.0;
        // (as it was the last time, if that still makes sense)
        if let Some(mut d) = self.last_export.clone().filter(|d| d.kind < EXPORT_KINDS.len() && (!audio_only || d.kind >= EXPORT_MP3)) {
            d.only_range = false;
            self.export_dialog = Some(d);
            return;
        }
        self.export_dialog = Some(ExportDialog {
            kind: if audio_only { EXPORT_MP3 } else { 0 },
            crf: 20,
            kbps: 192,
            gif_fps: 12,
            scale: 1.0,
            gif_scale: 0.5,
            only_range: false,
            normalize: false,
            lufs: -14.0,
        });
    }

    // ------------------------------------------------------------ chrome

    fn menu(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.scope(|ui| {
            ui.style_mut().visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
            ui.style_mut().visuals.widgets.inactive.bg_stroke = egui::Stroke::NONE;
            ui.menu_button("File", |ui| {
                ui.set_min_width(230.0);
                let busy = self.recording_busy();
                if ui.add_enabled(!busy, egui::Button::new("New project").shortcut_text(crate::system::keys("Ctrl+N"))).clicked() {
                    self.request(Pending::New, &ctx);
                }
                if ui.add_enabled(!busy, egui::Button::new("Open project…").shortcut_text(crate::system::keys("Ctrl+O"))).clicked() {
                    self.request(Pending::Open, &ctx);
                }
                let recents = self.recents.clone();
                ui.add_enabled_ui(!busy && !recents.is_empty(), |ui| {
                    ui.menu_button("Open recent", |ui| {
                        for r in recents {
                            if ui.button(r.display().to_string()).clicked() {
                                if self.dirty() {
                                    self.pending = Some(Pending::OpenPath(r.clone()));
                                } else {
                                    self.open_path(&r);
                                }
                                ui.close();
                            }
                        }
                    });
                });
                if ui.add(egui::Button::new("Save").shortcut_text(crate::system::keys("Ctrl+S"))).clicked() {
                    self.save(false);
                }
                if ui.add(egui::Button::new("Save as…").shortcut_text(crate::system::keys("Ctrl+Shift+S"))).clicked() {
                    self.save(true);
                }
                if ui.add_enabled(!busy, egui::Button::new("Save a copy with all media…")).on_hover_text("One file with the project and every video, sound and picture in it: as a backup, or to take to another computer").clicked() {
                    ui.close();
                    self.pack_dialog();
                }
                ui.separator();
                if ui.add(egui::Button::new("Import media…").shortcut_text(crate::system::keys("Ctrl+I"))).clicked() {
                    self.import_dialog();
                }
                if ui.button("Project settings…").clicked() {
                    self.project_dialog = true;
                }
                ui.separator();
                if ui.add(egui::Button::new("Export…").shortcut_text(crate::system::keys("Ctrl+E"))).clicked() {
                    self.open_export_dialog();
                }
                if ui.button("Export current frame as PNG…").clicked() {
                    self.export_frame_png();
                }
                if ui.button("Export captions (.srt)…").clicked() {
                    self.export_srt();
                }
                if ui.button("Import captions (.srt)…").clicked() {
                    self.import_srt();
                }
                ui.separator();
                if ui.add(egui::Button::new("Quit").shortcut_text(crate::system::keys("Ctrl+Q"))).clicked() {
                    self.request(Pending::Quit, &ctx);
                }
            });
            ui.menu_button("Edit", |ui| {
                ui.set_min_width(230.0);
                if ui.add(egui::Button::new("Undo").shortcut_text(crate::system::keys("Ctrl+Z"))).clicked() {
                    self.undo();
                }
                if ui.add(egui::Button::new("Redo").shortcut_text(crate::system::keys("Ctrl+Y"))).clicked() {
                    self.redo();
                }
                ui.separator();
                if ui.add(egui::Button::new("Split at playhead").shortcut_text(crate::system::keys("S"))).clicked() {
                    self.split_at_playhead();
                }
                if ui.add(egui::Button::new("Delete").shortcut_text(crate::system::keys("Del"))).clicked() {
                    self.delete_selection();
                }
                if ui.add_enabled(self.selected.is_some(), egui::Button::new("Duplicate").shortcut_text(crate::system::keys("Ctrl+D"))).clicked() {
                    self.duplicate_selected();
                }
                if ui.add_enabled(self.selected.is_some(), egui::Button::new("Separate video and audio")).clicked() {
                    self.separate_audio();
                }
                if ui.add_enabled(self.selected.is_some() || self.range.is_some(), egui::Button::new("Cut").shortcut_text(crate::system::keys("Ctrl+X"))).on_hover_text("With a range selected: that part of every track, and what comes after closes up").clicked() {
                    let ctx = ui.ctx().clone();
                    self.cut(&ctx);
                }
                if ui.add_enabled(self.selected.is_some(), egui::Button::new("Copy").shortcut_text(crate::system::keys("Ctrl+C"))).clicked() {
                    let ctx = ui.ctx().clone();
                    self.copy_selected(&ctx);
                }
                if ui.add_enabled(!self.clipboard.is_empty(), egui::Button::new("Paste at playhead").shortcut_text(crate::system::keys("Ctrl+V"))).clicked() {
                    self.paste();
                }
                if ui.add_enabled(self.selected.is_some() || self.range.is_some(), egui::Button::new("Ripple delete").shortcut_text(crate::system::keys("Shift+Del"))).clicked() {
                    self.ripple_delete_selection();
                }
                if ui.add_enabled(self.project.duration() > 0.0, egui::Button::new("Freeze frame (3 s)").shortcut_text(crate::system::keys("F"))).clicked() {
                    self.freeze_frame(3.0);
                }
                ui.separator();
                if ui.add(egui::Button::new("Add marker").shortcut_text(crate::system::keys("M"))).clicked() {
                    self.add_marker();
                }
                ui.separator();
                if ui.button("Add track").clicked() {
                    self.project.add_track();
                }
            });
            ui.menu_button("Record", |ui| {
                ui.set_min_width(200.0);
                if ui.add(egui::Button::new("New recording…").shortcut_text(crate::system::keys("Ctrl+R"))).clicked() {
                    self.open_record_dialog();
                }
                if crate::system::hotkey_works() {
                    ui.label(RichText::new(format!("{} starts and stops\na recording in any program.", crate::system::keys(crate::system::HOTKEY))).small().weak());
                }
            });
            ui.menu_button("Help", |ui| self.help_menu(ui));
        });
    }

    fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().button_padding = egui::vec2(12.0, 6.0);
            // brand mark: the app icon (64 px, so it stays sharp on HiDPI)
            let logo = self
                .logo_tex
                .get_or_insert_with(|| {
                    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icons/camtux-64.png")).unwrap_or_default();
                    let img = egui::ColorImage::from_rgba_unmultiplied([icon.width as usize, icon.height as usize], &icon.rgba);
                    ui.ctx().load_texture("camtux-logo", img, egui::TextureOptions::LINEAR)
                })
                .clone();
            ui.add(egui::Image::new(&logo).fit_to_exact_size(egui::vec2(28.0, 28.0)));
            // (in a narrow window the buttons need the room)
            let narrow = ui.available_width() < 1040.0;
            if !narrow {
                ui.label(RichText::new("CamTux").strong().size(15.0).color(theme::TEXT));
                ui.add_space(6.0);
            }
            self.menu(ui);
            ui.add_space(if narrow { 2.0 } else { 8.0 });
            match &self.rec_state {
                RecState::Idle if self.narration.is_some() => {
                    let secs = self.narration.as_ref().map(|n| n.began.elapsed().as_secs()).unwrap_or(0);
                    if ui.add(theme::record(format!("■  Stop narration  {:02}:{:02}", secs / 60, secs % 60))).clicked() {
                        self.stop_narration();
                    }
                }
                RecState::Idle => {
                    if ui.add(theme::record("⏺  Record".into())).on_hover_text(crate::system::keys("New recording (Ctrl+R)")).clicked() {
                        self.open_record_dialog();
                    }
                }
                RecState::Countdown(_) | RecState::Starting => {
                    if ui.add(theme::record("Starting…  cancel".into())).clicked() {
                        self.stop_recording();
                    }
                }
                RecState::Recording(r) => {
                    let secs = r.began().elapsed().as_secs();
                    let blink = (r.began().elapsed().as_millis() / 500) % 2 == 0;
                    let txt = format!("{}  Stop  {:02}:{:02}", if blink { "⏺" } else { "  " }, secs / 60, secs % 60);
                    let lost = r.lost.iter().map(|(s, at)| format!("⚠ {} lost at {at}", s.label())).collect::<Vec<_>>().join("   ");
                    if ui.add(theme::record(txt)).clicked() {
                        self.stop_recording();
                    }
                    if !lost.is_empty() {
                        ui.label(RichText::new(lost).color(REC_RED).strong()).on_hover_text("It stopped by itself. CamTux keeps trying to get it back; the rest is being recorded.");
                    }
                }
                RecState::Stopping => {
                    ui.add_enabled(false, egui::Button::new("Finalizing recording…"));
                }
            }
            ui.add_space(4.0);
            let tool = |ui: &mut egui::Ui, on: bool, icon: &str, tip: &str, none: &str| {
                let b = egui::Button::new(RichText::new(icon).size(17.0).strong().color(if on { Color32::WHITE } else { theme::MUTED })).fill(theme::BG3).min_size(egui::vec2(34.0, 28.0));
                ui.scope(|ui| {
                    ui.spacing_mut().button_padding.x = 6.0;
                    ui.add_enabled(on, b).on_hover_text(crate::system::keys(tip)).on_disabled_hover_text(none)
                })
                .inner
            };
            if ui.add(egui::Button::new("⬆  Import")).clicked() {
                self.import_dialog();
            }
            ui.add_space(4.0);
            let (back, forth) = (self.edit_base.is_some() || self.history.can_undo(), self.history.can_redo());
            if tool(ui, back, "⟲", "Undo (Ctrl+Z)", "Nothing to undo").clicked() {
                self.undo();
            }
            if tool(ui, forth, "⟳", "Redo (Ctrl+Y)", "Nothing to redo").clicked() {
                self.redo();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().button_padding = egui::vec2(16.0, 6.0);
                if ui.add(theme::primary("Export  ⮕")).on_hover_text(crate::system::keys("Export video or audio (Ctrl+E)")).clicked() {
                    self.open_export_dialog();
                }
                let chip = egui::Button::new(
                    RichText::new(format!("⚙  {}×{} · {} fps", self.project.width, self.project.height, self.project.fps)).color(theme::MUTED).size(12.0),
                )
                .fill(theme::BG2)
                .corner_radius(14);
                if ui.add(chip).on_hover_text("Project settings").clicked() {
                    self.project_dialog = true;
                }
                if self.importing > 0 {
                    ui.spinner();
                    ui.label(RichText::new(format!("Importing {}…", self.importing)).weak());
                }
                let (n, frac) = crate::proxy::status();
                if n > 0 && self.importing == 0 && ui.available_width() > 150.0 {
                    ui.label(RichText::new(format!("Preview copies {:.0}%{}", frac * 100.0, if n > 1 { format!("  (+{})", n - 1) } else { String::new() })).weak())
                        .on_hover_text("Small copies of your videos that make jumping and playback quick in the editor. You can keep editing meanwhile; exports always use the originals.");
                }
            });
        });
    }

    fn scopes_window(&mut self, ctx: &egui::Context) {
        if !self.show_scopes {
            return;
        }
        // recompute when a new preview frame arrived
        if let Some(f) = self.preview.latest.lock().unwrap().as_ref()
            && f.serial != self.scope_serial {
                self.scope_serial = f.serial;
                let cols = 256;
                let sc = crate::color::scopes(&f.rgba, f.w as usize, f.h as usize, cols);
                let maxv = sc.waveform.iter().cloned().max().unwrap_or(1).max(1) as f32;
                let mut px = Vec::with_capacity(cols * 256 * 4);
                for v in &sc.waveform {
                    let k = ((*v as f32 + 1.0).ln() / (maxv + 1.0).ln()).clamp(0.0, 1.0);
                    let g = (k * 255.0) as u8;
                    px.extend_from_slice(&[g / 3, g, g / 2, 255]);
                }
                let img = egui::ColorImage::from_rgba_unmultiplied([cols, 256], &px);
                match &mut self.scope_tex {
                    Some(t) => t.set(img, egui::TextureOptions::LINEAR),
                    None => self.scope_tex = Some(ctx.load_texture("scope", img, egui::TextureOptions::LINEAR)),
                }
                self.scope_hist = Some(sc.hist);
            }
        let mut open = true;
        egui::Window::new("Scopes").open(&mut open).default_size([300.0, 360.0]).show(ctx, |ui| {
            ui.label(RichText::new("Luma waveform").small().weak());
            if let Some(t) = &self.scope_tex {
                let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 150.0), egui::Sense::hover());
                ui.painter().rect_filled(r, 2.0, Color32::BLACK);
                ui.painter().image(t.id(), r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                for f in [0.25, 0.5, 0.75] {
                    let y = r.top() + r.height() * f;
                    ui.painter().line_segment([egui::pos2(r.left(), y), egui::pos2(r.right(), y)], egui::Stroke::new(0.5, Color32::from_white_alpha(30)));
                }
            }
            ui.label(RichText::new("RGB histogram").small().weak());
            if let Some(h) = &self.scope_hist {
                let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 110.0), egui::Sense::hover());
                ui.painter().rect_filled(r, 2.0, Color32::BLACK);
                let maxv = h.iter().flat_map(|c| c.iter().skip(1).take(254)).cloned().max().unwrap_or(1).max(1) as f32;
                for (c, col) in [(0, Color32::from_rgb(240, 80, 80)), (1, Color32::from_rgb(80, 220, 100)), (2, Color32::from_rgb(90, 140, 255))] {
                    let pts: Vec<egui::Pos2> = (0..256)
                        .map(|i| egui::pos2(r.left() + r.width() * i as f32 / 255.0, r.bottom() - r.height() * (h[c][i] as f32 / maxv).min(1.0)))
                        .collect();
                    ui.painter().add(egui::Shape::line(pts, egui::Stroke::new(1.2, col)));
                }
            }
        });
        if !open {
            self.show_scopes = false;
        }
    }

    /// The Recover button: load the orphaned autosave (not while a
    /// recording is running or being imported: that would lose the take).
    fn recover_now(&mut self, file: &Path) {
        if self.recording_busy() {
            self.status = "Stop the recording before recovering the other project.".into();
            return;
        }
        self.recover = None;
        let _held = self.recover_lock.take();
        match Project::load(file) {
            Ok(p) => {
                let origin = std::fs::read_to_string(file.with_extension("origin")).ok().map(PathBuf::from);
                self.reset_with(p, origin);
                self.saved = Project::default();
                // keep the recovered copy until it's saved again
                let _ = self.project.save(&App::autosave_path());
                App::remove_autosave_files(file);
            }
            Err(e) => {
                self.error = Some(format!("The autosave could not be loaded ({e}). It was kept at\n{}", file.display()));
            }
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        self.scopes_window(ctx);
        self.help_windows(ctx);
        self.pack_windows(ctx);
        self.tutorial_window(ctx);
        self.guide_window(ctx);
        self.update_window(ctx);
        self.changelog_window(ctx);
        if let Some(file) = self.recover.clone() {
            egui::Window::new("Recover project?").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                let origin = std::fs::read_to_string(file.with_extension("origin")).ok().map(PathBuf::from);
                let name = origin.and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string())).unwrap_or_else(|| "a project that was never saved".into());
                let ago = std::fs::metadata(&file).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).map(|d| match d.as_secs() / 60 {
                    0 | 1 => "a minute ago".to_string(),
                    m @ 2..60 => format!("{m} minutes ago"),
                    m @ 60..120 => format!("{} hour ago", m / 60),
                    m @ 120..2880 => format!("{} hours ago", m / 60),
                    m => format!("{} days ago", m / 1440),
                });
                ui.label("CamTux didn't close normally last time. There is unsaved work:");
                ui.label(RichText::new(match ago {
                    Some(a) => format!("{name}, {a}"),
                    None => name,
                }).strong());
                if self.recover_sure {
                    ui.label(RichText::new("Throw it away for good?").color(Color32::from_rgb(255, 170, 120)));
                }
                ui.horizontal(|ui| {
                    if ui.button("Recover").clicked() {
                        self.recover_now(&file);
                    }
                    if ui.button(if self.recover_sure { "Yes, throw it away" } else { "Discard" }).clicked() {
                        if !std::mem::replace(&mut self.recover_sure, true) {
                            return;
                        }
                        self.recover = None;
                        App::remove_autosave_files(&file);
                        self.recover_lock = None;
                    }
                });
            });
        }
        // error
        if let Some(e) = self.error.clone() {
            egui::Window::new("CamTux").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.set_max_width(560.0);
                // (a message about something else can come while recording)
                let recording = e.contains(RECORDING_BUT) && matches!(self.rec_state, RecState::Recording(_));
                ui.label(&e);
                ui.horizontal(|ui| {
                    #[cfg(target_os = "macos")]
                    if e.contains("System Settings ›") && ui.button("Open System Settings").clicked() {
                        crate::mac::open_settings(&e);
                    }
                    if ui.button(if recording { "Go on recording" } else { "OK" }).clicked() {
                        self.error = None;
                        if recording && self.rec_settings.minimize {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }
                    }
                    if recording && ui.button("Stop recording").clicked() {
                        self.error = None;
                        self.stop_recording();
                    }
                });
            });
        }
        // a recording that was never finished
        if let Some(l) = self.leftovers.first().cloned()
            && self.recover.is_none()
        {
            egui::Window::new("Unfinished recording").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                let name = l.dir.file_name().map(|n| n.to_string_lossy().replace("recording-", "")).unwrap_or_default();
                let name = name.split_once('_').map(|(d, t)| format!("{d} at {}", t.replace('-', ":"))).unwrap_or(name.clone());
                ui.label(format!("A recording from {name} was cut short, for example by a crash or a power cut.\nWhat was recorded until then is still there."));
                ui.label(RichText::new(l.takes.iter().map(|t| t.source.label()).collect::<Vec<_>>().join(", ")).weak());
                ui.horizontal(|ui| {
                    if ui.button("Add it to the timeline").clicked() {
                        self.leftovers.remove(0);
                        self.import_recording(l.clone());
                    }
                    if ui.button("Leave it").on_hover_text(format!("The files stay in {}", l.dir.display())).clicked() {
                        self.leftovers.remove(0);
                        record::mark_finished(&l.dir);
                    }
                });
            });
        }
        // a file that is in use
        if let Some(id) = self.remove_sure {
            let (n, name) = (self.uses(id), self.project.media(id).map(|m| m.name()).unwrap_or_default());
            egui::Window::new("Remove from project").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label(format!("{name} is used {} on the timeline.", if n == 1 { "once".to_string() } else { format!("{n} times") }));
                ui.label(RichText::new("The file itself stays where it is.").weak());
                ui.horizontal(|ui| {
                    if ui.button(if n == 1 { "Remove it and its clip" } else { "Remove it and its clips" }).clicked() {
                        self.remove_media(id);
                    }
                    if ui.button("Cancel").clicked() {
                        self.remove_sure = None;
                    }
                });
            });
        }
        // unsaved changes
        if let Some(p) = self.pending.clone() {
            egui::Window::new("Unsaved changes").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                let what = match &p {
                    Pending::Quit => "quitting".to_string(),
                    Pending::New => "starting a new one".into(),
                    Pending::Open => "opening another one".into(),
                    Pending::OpenPath(f) => format!("opening {}", f.file_name().unwrap_or_default().to_string_lossy()),
                };
                ui.label(format!("Save the changes to this project before {what}?"));
                ui.horizontal(|ui| {
                    if ui.button("Save").clicked() {
                        self.pending = None;
                        if self.save(false) {
                            self.do_pending(p.clone(), ctx);
                        } else {
                            self.updater.restart = false; // not closing after all
                        }
                    }
                    if ui.button("Don't save").clicked() {
                        self.pending = None;
                        self.do_pending(p.clone(), ctx);
                    }
                    if ui.button("Cancel").clicked() {
                        self.pending = None;
                        self.updater.restart = false;
                    }
                });
            });
        }
        // record
        if self.rec_dialog {
            let mut open = true;
            egui::Window::new("New recording").open(&mut open).collapsible(false).resizable(false).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
                let room = (ctx.content_rect().height() - 110.0).max(200.0);
                egui::ScrollArea::vertical().max_height(room).min_scrolled_height(room).show(ui, |ui| {
                    self.help_mark(ui, "2-record/screen");
                    self.record_dialog_ui(ui)
                });
            });
            if !open {
                self.rec_dialog = false;
            }
        }
        if let RecState::Countdown(until) = self.rec_state {
            let left = until.saturating_duration_since(Instant::now()).as_secs_f32().ceil() as u32;
            egui::Area::new(egui::Id::unique("countdown")).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                egui::Frame::new().fill(Color32::from_black_alpha(200)).corner_radius(24.0).inner_margin(40.0).show(ui, |ui| {
                    ui.set_width(240.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(left.max(1).to_string()).size(120.0).color(Color32::WHITE));
                        ui.label(RichText::new("Recording starts…  Esc cancels").color(Color32::WHITE));
                    });
                });
            });
        }
        // export settings
        if self.export_dialog.is_some() {
            let mut open = true;
            let mut go = false;
            let has_range = self.range.is_some();
            let gone: Vec<String> = self.project.media.iter().filter(|m| self.missing.contains(&m.id) && self.project.tracks.iter().flat_map(|t| &t.clips).any(|c| c.media_id() == Some(m.id))).map(|m| m.path.display().to_string()).collect();
            let room = ctx.content_rect();
            let top = egui::pos2(room.center().x, (room.center().y - 190.0).min(room.bottom() - 490.0).max(room.top() + 8.0));
            egui::Window::new("Export").open(&mut open).collapsible(false).resizable(false).pivot(egui::Align2::CENTER_TOP).default_pos(top).show(ctx, |ui| {
                // (the same size for every kind: the buttons stay put)
                ui.set_min_size(egui::vec2(420.0, 270.0));
                self.help_mark(ui, "7-export-save/export");
                let (pw, ph) = (self.project.width as f32, self.project.height as f32);
                let d = self.export_dialog.as_mut().unwrap();
                ui.label(RichText::new("Video").weak().small());
                ui.horizontal(|ui| {
                    for (i, name) in EXPORT_KINDS.iter().enumerate().take(3) {
                        ui.selectable_value(&mut d.kind, i, *name);
                    }
                });
                ui.label(RichText::new("Audio only").weak().small());
                ui.horizontal(|ui| {
                    for (i, name) in EXPORT_KINDS.iter().enumerate().skip(3) {
                        ui.selectable_value(&mut d.kind, i, *name);
                    }
                });
                ui.separator();
                match d.kind {
                    0 | 1 => {
                        ui.horizontal(|ui| {
                            ui.label("Better picture");
                            ui.add(crate::theme::slider(&mut d.crf, 14..=32).show_value(false)).on_hover_text(format!("CRF {}: 20 looks like the original, 28 is small enough for mail", d.crf));
                            ui.label("Smaller file");
                        });
                        ui.label(RichText::new(if d.kind == 0 { "H.264 + AAC, plays everywhere." } else { "VP9 + Opus, for the web. Encodes slower." }).weak());
                    }
                    2 => {
                        ui.add(crate::theme::slider(&mut d.gif_fps, 5..=30).text("frames per second"));
                        ui.label(RichText::new("No sound. For short clips: a GIF gets big quickly.").weak());
                    }
                    3..=5 => {
                        egui::ComboBox::from_id_salt("kbps").selected_text(format!("{} kbps", d.kbps)).show_ui(ui, |ui| {
                            for k in [96, 128, 160, 192, 256, 320] {
                                ui.selectable_value(&mut d.kbps, k, format!("{k} kbps"));
                            }
                        });
                    }
                    6 => {
                        ui.label(RichText::new("Lossless, 48 kHz stereo").weak());
                    }
                    _ => {
                        ui.label(RichText::new("16-bit PCM, 48 kHz stereo").weak());
                    }
                }
                if d.kind <= 2 {
                    ui.horizontal(|ui| {
                        ui.label("Size");
                        // (a GIF of a whole big picture would be enormous)
                        let sizes: &[(f32, &str)] = match d.kind {
                            2 if pw * ph <= 1280.0 * 720.0 => &[(1.0, "100%"), (0.5, "50%"), (0.33, "33%"), (0.25, "25%")],
                            2 => &[(0.5, "50%"), (0.33, "33%"), (0.25, "25%")],
                            _ => &[(1.0, "100%"), (0.75, "75%"), (0.5, "50%"), (0.25, "25%")],
                        };
                        let scale = if d.kind == 2 { &mut d.gif_scale } else { &mut d.scale };
                        if !sizes.iter().any(|s| s.0 == *scale) {
                            *scale = if d.kind == 2 { 0.5 } else { 1.0 };
                        }
                        for (f, l) in sizes {
                            ui.selectable_value(scale, *f, *l);
                        }
                        // (as run_export works it out: only videos need even sizes)
                        let w = (pw * *scale).round().max(16.0);
                        let (w, h) = (w, (w as f64 * ph as f64 / pw as f64).round().max(2.0) as f32);
                        let (w, h) = if d.kind == 2 { (w, h) } else { ((w / 2.0).floor() * 2.0, (h / 2.0).floor() * 2.0) };
                        ui.label(RichText::new(format!("{w:.0}×{h:.0}")).weak());
                    });
                }
                if d.kind != 2 {
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut d.normalize, "Normalise loudness to");
                        egui::ComboBox::from_id_salt("lufs").selected_text(format!("{} LUFS", d.lufs)).show_ui(ui, |ui| {
                            ui.selectable_value(&mut d.lufs, -14.0, "−14 LUFS (YouTube, Spotify)");
                            ui.selectable_value(&mut d.lufs, -16.0, "−16 LUFS (podcasts, Apple)");
                            ui.selectable_value(&mut d.lufs, -23.0, "−23 LUFS (broadcast EBU R128)");
                        });
                    });
                }
                ui.add_enabled(has_range, egui::Checkbox::new(&mut d.only_range, match self.range {
                    Some((a, b)) => format!("Only the selected range ({:.1} s of {:.1} s)", b - a, self.project.duration()),
                    None => "Only the selected range".into(),
                }));
                if !gone.is_empty() {
                    ui.add_space(4.0);
                    ui.label(RichText::new(format!("⚠ These files can't be found, so they will be missing from the export:\n{}", gone.join("\n"))).color(REC_RED));
                    ui.label(RichText::new("Right-click them in Media › Locate… to point CamTux to them.").weak().small());
                }
                ui.add_space(6.0);
                if ui.add(theme::primary("Choose file and export…")).clicked() {
                    go = true;
                }
            });
            if go {
                self.start_export();
            } else if !open {
                self.export_dialog = None;
            }
        }
        // export progress
        if let Some(job) = self.export_job.clone().filter(|_| !self.quit_export) {
            let done = job.result.lock().unwrap().clone();
            let title = match &done {
                None => "Exporting",
                Some(Ok(_)) => "Export finished",
                Some(Err(e)) if e == export::CANCELLED => e,
                Some(Err(_)) => "Export failed",
            };
            // (it can be moved out of the way: editing goes on meanwhile)
            egui::Window::new(title).id(egui::Id::unique("exporting")).collapsible(done.is_none()).resizable(false).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
                ui.label(job.out.display().to_string());
                match &done {
                    None => {
                        ui.add(egui::ProgressBar::new(job.fraction()).show_percentage().desired_width(360.0));
                        let stage = job.stage.lock().map(|s| *s).unwrap_or("");
                        // how long still, once that can be told
                        let left = self.export_began.map(|b| b.elapsed().as_secs_f64()).filter(|s| *s > 4.0 && job.fraction() > 0.03).map(|s| s * (1.0 / job.fraction() as f64 - 1.0));
                        let left = left.map(|l| if l < 60.0 { format!("about {} seconds left", (l / 5.0).ceil().max(1.0) * 5.0) } else { format!("about {} minutes left", (l / 60.0).ceil()) });
                        let text = if stage.is_empty() { left.unwrap_or_else(|| " ".into()) } else { stage.to_string() };
                        ui.label(RichText::new(text).weak().small());
                        if ui.button("Cancel").clicked() {
                            job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                    Some(Ok(p)) => {
                        ui.label(RichText::new("Export finished ✔").color(ACCENT));
                        if *p != job.out {
                            ui.label(RichText::new(format!("The old file is open in another program and couldn't be replaced, so this one is called {}.", p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default())).weak());
                        }
                        ui.horizontal(|ui| {
                            if ui.button(if cfg!(target_os = "macos") { "Show in Finder" } else { "Show in folder" }).clicked() {
                                crate::proc::show(p);
                            }
                            if ui.button("Play").clicked() {
                                crate::proc::open(p);
                            }
                            if ui.button("Close").clicked() {
                                self.export_job = None;
                            }
                        });
                    }
                    Some(Err(e)) => {
                        if e == export::CANCELLED {
                            ui.label("Nothing was changed on the disk.");
                        } else {
                            ui.label(RichText::new(e).color(REC_RED));
                        }
                        if ui.button("Close").clicked() {
                            self.export_job = None;
                        }
                    }
                }
            });
            if done.is_none() {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        // closing while an export is being made
        if self.quit_export {
            egui::Window::new("Export still running").collapsible(false).resizable(false).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label("CamTux is still making your export. Closing now stops it, and the file won't be there.");
                ui.horizontal(|ui| {
                    if ui.button("Keep exporting").clicked() || !self.exporting() {
                        self.quit_export = false;
                        self.updater.restart = false;
                    }
                    if ui.button("Stop and close").clicked() {
                        self.quit_export = false;
                        if let Some(j) = self.export_job.take() {
                            j.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                            // (long enough for it to clean up after itself)
                            let t0 = Instant::now();
                            while j.result.lock().is_ok_and(|r| r.is_none()) && t0.elapsed().as_secs() < 3 {
                                std::thread::sleep(std::time::Duration::from_millis(20));
                            }
                        }
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
            });
        }
        // project settings
        if self.project_dialog {
            let mut open = true;
            egui::Window::new("Project settings").open(&mut open).collapsible(false).resizable(false).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
                self.help_mark(ui, "3-edit/project-size");
                let p = &mut self.project;
                let (mut nw, mut nh) = (p.width, p.height);
                ui.horizontal_wrapped(|ui| {
                    for (w, h, n) in [(1920, 1080, "1080p"), (1280, 720, "720p"), (2560, 1440, "1440p"), (3840, 2160, "4K"), (1080, 1920, "Vertical"), (1080, 1080, "Square")] {
                        if ui.selectable_label(p.width == w && p.height == h, n).clicked() {
                            (nw, nh) = (w, h);
                        }
                    }
                });
                egui::Grid::new("ps").num_columns(2).show(ui, |ui| {
                    ui.label("Width");
                    ui.add(crate::theme::num(&mut nw).range(16..=7680).update_while_editing(false));
                    ui.end_row();
                    ui.label("Height");
                    ui.add(crate::theme::num(&mut nh).range(16..=4320).update_while_editing(false));
                    ui.end_row();
                    ui.label("Frame rate");
                    egui::ComboBox::from_id_salt("fps").selected_text(p.fps.to_string()).show_ui(ui, |ui| {
                        for f in [24, 25, 30, 50, 60] {
                            ui.selectable_value(&mut p.fps, f, f.to_string());
                        }
                    });
                    ui.end_row();
                    ui.label("Background");
                    ui.color_edit_button_srgba_unmultiplied(&mut p.background);
                    ui.end_row();
                });
                // everything keeps its place in the picture
                p.resize_canvas(nw, nh);
            });
            if !open {
                self.project_dialog = false;
            }
        }
    }

    fn record_dialog_ui(&mut self, ui: &mut egui::Ui) {
        use egui::{Pos2, Sense, pos2};
        let dialog = self.plain_dialog();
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
            ui.label(RichText::new(format!("Stop with the red button, or with {} in any program.", crate::system::keys(crate::system::HOTKEY))).small().weak());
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

    fn track_undo(&mut self, ctx: &egui::Context) {
        // one comparison per frame; clone only when something changed
        let mut changed = self.project != self.frame_base;
        // whatever tried to: clips on a locked track don't change (unless
        // the canvas or the media did, which concerns everything)
        if changed && (self.project.width, self.project.height) == (self.frame_base.width, self.frame_base.height) && self.project.media.len() == self.frame_base.media.len() {
            let mut kept = false;
            for t in self.project.tracks.iter_mut().filter(|t| t.locked) {
                if let Some(b) = self.frame_base.tracks.iter().find(|b| b.id == t.id && b.locked)
                    && b.clips != t.clips
                {
                    t.clips = b.clips.clone();
                    kept = true;
                }
            }
            if kept {
                self.status = "That track is locked: unlock it to change it".into();
                changed = self.project != self.frame_base;
            }
        }
        if changed {
            self.edit_gen += 1;
            if self.edit_base.is_none() {
                self.edit_base = Some(self.frame_base.clone());
            }
        }
        let typing = ctx.text_edit_focused();
        // a double-click on a number (or a one-line text) means all of it, not
        // the digits after the point
        if typing
            && ctx.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary))
            && let Some(id) = ctx.memory(|m| m.focused())
            && self.long_text != Some(id)
            && let Some(mut st) = egui::TextEdit::load_state(ctx, id)
        {
            use egui::text::{CCursor, CCursorRange};
            st.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(10_000))));
            st.store(ctx, id);
            ctx.request_repaint();
        }
        // typing is over: a step of its own, also when the mouse is already
        // down for the next thing
        let typed = std::mem::replace(&mut self.was_typing, typing) && !typing;
        let busy = ctx.input(|i| i.pointer.any_down()) || ctx.egui_wants_keyboard_input() || self.hold_step;
        if (!busy || typed)
            && let Some(b) = self.edit_base.take()
                && b != self.project {
                    self.history.push(b);
                }
        if changed {
            self.frame_base = self.project.clone();
        }
    }
}

impl eframe::App for App {
    /// Runs every frame *and* while the window is minimised (when `ui` is not
    /// called), so recording control, close requests and background jobs keep
    /// working during a minimised recording.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let ctx = ctx.clone();
        self.frame_began = Instant::now();
        if self.playing.is_some() {
            // (`ui` doesn't run while the window is minimised or hidden)
            self.advance_playhead();
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            if self.audio.lost() && self.narration.is_none() {
                self.restart_playback();
            }
        }
        // click sounds this playback is waiting for: say so, and when one
        // becomes ready restart the preview (same mode) so this play has it.
        // Tracks that failed or have no clicks are reported once, never
        // retried in a loop.
        // (not during a narration take: it plays nothing of the timeline's
        // and its timing must not be disturbed)
        if self.narration.is_some() {
            self.audio.clear_pending_clicks();
        }
        if self.playing.is_some() && !self.audio.pending_clicks().is_empty() {
            // only what playback is about to reach matters: later windows are
            // built in order meanwhile and picked up by the restart that
            // brings in the next one (see export::click_wait)
            let w = crate::export::click_wait_now(self.audio.pending_clicks_mut(), self.playhead);
            for (key, need) in &w.retry {
                crate::export::retry_click(key, *need);
            }
            if let Some(e) = w.failed {
                self.status = format!("Click sounds unavailable: {e}");
            } else if w.preparing {
                self.status = "Preparing click sounds…".into();
            } else if self.status == "Preparing click sounds…" {
                self.status.clear();
            }
            if w.restart {
                if self.status == "Preparing click sounds…" {
                    self.status = "Click sounds ready".into();
                }
                self.restart_playback();
            }
            if !self.audio.pending_clicks().is_empty() {
                ctx.request_repaint_after(std::time::Duration::from_millis(250));
            }
        }
        // window close with unsaved changes
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_close {
            // a recording running, stopping, or its files still on their
            // way into the project
            let recording = self.recording_busy();
            if recording {
                // finish the recording properly first, then close
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.close_after_stop = true;
                self.status = "Finishing the recording before closing…".into();
                match self.rec_state {
                    RecState::Countdown(_) => {
                        self.rec_state = RecState::Idle;
                    }
                    RecState::Recording(_) => self.stop_recording(),
                    RecState::Idle if self.narration.is_some() => self.stop_narration(),
                    _ => {} // Starting/Stopping: handled when the worker reports back
                }
            } else if self.exporting() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.quit_export = true;
            } else if self.dirty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.stop_playback();
                self.pending = Some(Pending::Quit);
            } else {
                App::end_session();
            }
        }
        // close only once the recording has been stopped *and* imported
        if self.close_after_stop && matches!(self.rec_state, RecState::Idle) && self.stop_rx.is_none() && self.rec_rx.is_none() && self.rec_imports.is_empty() {
            self.close_after_stop = false;
            if self.dirty() {
                self.pending = Some(Pending::Quit);
            } else {
                App::end_session();
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        #[cfg(target_os = "macos")]
        {
            for w in std::mem::take(&mut self.mac_menu) {
                match w {
                    "toggle" => self.toggle_recording(),
                    "shortcuts" => self.show_shortcuts = true,
                    "changelog" => self.open_changelog(),
                    "update" => self.updater.open(&ctx),
                    "about" => self.show_about = true,
                    "guide" => self.open_guide("README"),
                    "tutorial" => self.set_tutorial(!self.tutorial),
                    "report" => crate::links::report(false),
                    "log" => self.save_log(),
                    "pack" => self.pack_dialog(),
                    _ => {}
                }
            }
            let files = crate::mac::opened();
            if !files.is_empty() {
                self.open_files(files);
            }
            crate::mac::free_to_quit(!self.dirty() && !self.recording_busy() && self.narration.is_none() && !self.exporting() && !self.updater.restart);
            if crate::mac::wants_to_quit() {
                self.restore_window = true;
                self.request(Pending::Quit, &ctx);
            }
        }
        self.poll_lookups(&ctx);
        self.poll_missing();
        self.poll_imports(&ctx);
        self.poll_recording(&ctx);
        self.poll_silences();
        self.poll_jobs();
        let mut title = format!(
            "{}{} — CamTux",
            if self.dirty() { "● " } else { "" },
            self.path.as_ref().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Untitled".into())
        );
        // (the taskbar shows it, also while the window is away)
        if let RecState::Recording(r) = &self.rec_state {
            let s = r.began().elapsed().as_secs();
            title = format!("⏺ {:02}:{:02} — CamTux", s / 60, s % 60);
        }
        // only when it changes: every window command asks for another frame,
        // so sending it each time redraws the window without end
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }

        self.autosave_tick();
        if self.dirty() {
            // (also when nothing moves: the last change must be saved too)
            ctx.request_repaint_after(std::time::Duration::from_secs(crate::extras::AUTOSAVE_SECS + 1).saturating_sub(self.last_autosave.elapsed()).max(std::time::Duration::from_secs(1)));
        }
        if self.jobs.busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        if self.sil_busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }

    /// A Mac's menu bar, and its Control-click, as what the editor knows.
    #[cfg(target_os = "macos")]
    fn raw_input_hook(&mut self, _ctx: &egui::Context, input: &mut egui::RawInput) {
        let (events, names) = crate::mac_menu::events();
        input.events.extend(events);
        self.mac_menu.extend(names);
        for e in &mut input.events {
            if let egui::Event::PointerButton { button, pressed, modifiers, .. } = e
                && *button == egui::PointerButton::Primary
                && if *pressed { modifiers.ctrl } else { self.mac_ctrl }
            {
                *button = egui::PointerButton::Secondary;
                self.mac_ctrl = *pressed;
            }
        }
    }

    fn on_exit(&mut self) {
        crate::proxy::shutdown();
        self.end_packing();
        crate::log::end();
        self.updater.stop();
        if let Some(r) = self.updater.handover() {
            self.preview.stop();
            crate::update::hand_over(r, self.path.as_deref());
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // files dropped from the desktop: X11 through egui, Wayland through
        // our own data-device listener
        let pointer = ctx.input(|i| i.pointer.latest_pos());
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| Some(f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty())).collect());
        let x11_hover = ctx.input(|i| !i.raw.hovered_files.is_empty());
        // (during a drag the window isn't told where the pointer is)
        let pointer = if x11_hover || !dropped.is_empty() {
            let place = ctx.input(|i| (i.viewport().inner_rect, i.pixels_per_point));
            crate::system::pointer().zip(place.0).map(|((x, y), r)| {
                // (a Mac counts in points, like egui)
                let k = if cfg!(target_os = "macos") { 1.0 } else { place.1 };
                egui::pos2(x as f32 / k, y as f32 / k) - r.min.to_vec2()
            }).or(pointer)
        } else {
            pointer
        };
        if x11_hover {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        if !dropped.is_empty() {
            self.drop_files(dropped, pointer);
        }
        #[cfg(target_os = "linux")]
        let zoom = ctx.zoom_factor().max(0.1);
        #[cfg(target_os = "linux")]
        while let Ok(ev) = self.dnd_rx.try_recv() {
            match ev {
                crate::wayland_dnd::DndEvent::Hover(p) => self.dnd_hover = p.map(|(x, y)| egui::pos2(x / zoom, y / zoom)),
                crate::wayland_dnd::DndEvent::Drop(paths, (x, y)) => {
                    self.dnd_hover = None;
                    self.drop_files(paths, Some(egui::pos2(x / zoom, y / zoom)));
                }
            }
        }

        self.shortcuts(&ctx);
        // a question comes first: what is behind it waits
        if self.asking() {
            ui.disable();
        }

        let bar = |fill: Color32| egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(12, 0));
        egui::Panel::top("header").exact_size(50.0).frame(bar(theme::BG1).stroke(egui::Stroke::new(1.0, theme::LINE))).show(ui, |ui| {
            self.toolbar(ui);
        });
        // what was said some time ago isn't about now (what is still going on
        // ends in "…")
        if self.status_was.0 != self.status {
            self.status_was = (self.status.clone(), Instant::now());
        }
        if !self.status.is_empty() && !self.status.ends_with('…') {
            const SHOWN: std::time::Duration = std::time::Duration::from_secs(15);
            match SHOWN.checked_sub(self.status_was.1.elapsed()) {
                Some(left) if !left.is_zero() => ctx.request_repaint_after(left),
                _ => self.status.clear(),
            }
        }
        egui::Panel::bottom("status").exact_size(24.0).frame(bar(theme::BG0)).show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.label(RichText::new(&self.status).size(11.0).color(theme::MUTED));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(format!("CamTux {}", env!("CARGO_PKG_VERSION"))).size(11.0).color(theme::MUTED));
                });
            });
        });
        let tl = egui::Panel::bottom("timeline")
            .resizable(true)
            .default_size(330.0)
            .min_size(170.0)
            .frame(egui::Frame::new().fill(theme::BG1).inner_margin(egui::Margin::symmetric(10, 8)).stroke(egui::Stroke::new(1.0, theme::LINE)))
            .show(ui, |ui| fixed(ui, |ui| {
                self.timeline_ui(ui);
            }));
        self.timeline_rect = tl.response.rect;
        egui::Panel::left("rail").resizable(false).exact_size(72.0).frame(egui::Frame::new().fill(theme::BG0).inner_margin(egui::Margin::symmetric(4, 6))).show(ui, |ui| {
            let to = egui::Id::unique("rail scrolls to");
            let mut area = egui::ScrollArea::vertical().scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
            if let Some(y) = ui.data_mut(|d| d.remove_temp::<f32>(to)) {
                area = area.vertical_scroll_offset(y);
            }
            let room = ui.available_height();
            let o = area.show(ui, |ui| {
                self.tool_rail(ui, room);
            });
            // there is more below (or above): say so
            let r = o.inner_rect;
            let (down, up) = (o.content_size.y - o.state.clamped_offset().y > r.height() + 2.0, o.state.clamped_offset().y > 2.0);
            for (on, y, arrow) in [(down, r.bottom() - 7.0, "▼"), (up, r.top() + 7.0, "▲")] {
                if on {
                    let b = egui::Rect::from_center_size(egui::pos2(r.center().x, y), egui::vec2(r.width(), 14.0));
                    ui.painter().rect_filled(b, 0.0, theme::BG1.gamma_multiply(0.92));
                    ui.painter().text(b.center(), egui::Align2::CENTER_CENTER, arrow, egui::FontId::proportional(9.0), theme::ACCENT);
                    // (it lies over the last button: a click goes on, too)
                    if ui.interact(b, ui.scope_id().with(arrow), egui::Sense::click()).clicked() {
                        let y = if arrow == "▼" { o.content_size.y - r.height() } else { 0.0 };
                        ui.data_mut(|d| d.insert_temp(to, y));
                        ui.ctx().request_repaint();
                    }
                }
            }
        });
        let tools = egui::Panel::left("tools")
            .resizable(true)
            .default_size(290.0)
            .min_size(220.0)
            .frame(egui::Frame::new().fill(theme::BG1).inner_margin(egui::Margin::symmetric(14, 12)))
            .show(ui, |ui| fixed(ui, |ui| {
                self.left_panel(ui);
            }));
        self.tools_rect = tools.response.rect;
        if x11_hover || self.dnd_hover.is_some() {
            self.paint_drop_zones(&ctx, self.dnd_hover.or(pointer));
        }
        egui::Panel::right("props")
            .resizable(true)
            .default_size(300.0)
            .min_size(230.0)
            .frame(egui::Frame::new().fill(theme::BG1).inner_margin(egui::Margin::symmetric(14, 12)))
            .show(ui, |ui| {
                fixed(ui, |ui| egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| self.properties(ui)));
            });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::BG0)).show(ui, |ui| {
            self.canvas_ui(ui);
        });

        // (rfd panics when macOS has no file window to give)
        if let Err(e) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.dialogs(&ctx))) {
            if !cfg!(target_os = "macos") {
                std::panic::resume_unwind(e);
            }
            self.add_error("macOS didn't open its window for choosing a file. Try again; if it stays away, restart the Mac.".into());
        }
        // picking something lets go of what was picked before it
        if self.selected != self.picked.0 && self.selected.is_some() {
            self.range = None;
            if self.selected_zoom == self.picked.1 {
                self.selected_zoom = None;
            }
            if self.sel_anim.is_some_and(|a| self.selected.and_then(|id| self.project.clip(id)).is_none_or(|c| c.anims.iter().all(|x| x.id != a))) {
                self.sel_anim = None;
            }
        }
        self.picked = (self.selected, self.selected_zoom);
        self.track_undo(&ctx);
        self.update_preview(&ctx);
        if !crate::log::DIALOG.swap(false, std::sync::atomic::Ordering::Relaxed) {
            crate::log::slow("one picture of the window (it stood still)", self.frame_began.elapsed(), 0.4);
        }
        // web pages are opened our own way (see `links`)
        let mut pages = vec![];
        ctx.output_mut(|o| {
            o.commands.retain(|c| match c {
                egui::OutputCommand::OpenUrl(u) => {
                    pages.push(u.url.clone());
                    false
                }
                _ => true,
            })
        });
        pages.iter().for_each(|u| crate::links::open(u));
        if let Some(u) = crate::links::failed() {
            ctx.copy_text(u.clone());
            self.add_error(format!("No web browser could be opened for this page:\n\n{u}\n\nThe address is copied: paste it in your browser."));
        }
    }
}

pub fn fmt_time(t: f64) -> String {
    let t = t.max(0.0);
    let h = (t / 3600.0) as u64;
    let m = ((t % 3600.0) / 60.0) as u64;
    let s = t % 60.0;
    if h > 0 { format!("{h}:{m:02}:{s:05.2}") } else { format!("{m:02}:{s:05.2}") }
}

/// Intersection of two sorted-or-not interval lists.
fn intersect(a: &[(f64, f64)], b: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut out = vec![];
    for x in a {
        for y in b {
            let lo = x.0.max(y.0);
            let hi = x.1.min(y.1);
            if hi > lo {
                out.push((lo, hi));
            }
        }
    }
    out.sort_by(|p, q| p.0.total_cmp(&q.0));
    out
}

/// Run a background job so that it always produces a result: if `job`
/// panics, `fallback` answers instead. Import jobs rely on this: the import
/// count and the recording guard only settle when a result arrives.
pub(crate) fn settle<T>(job: impl FnOnce() -> T, fallback: impl FnOnce() -> T) -> T {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).unwrap_or_else(|_| fallback())
}

#[cfg(test)]
mod settle_tests {
    /// C2 from re-review #10: a job that panics still answers.
    #[test]
    fn a_panicking_job_still_answers() {
        let (tx, rx) = std::sync::mpsc::channel();
        let t = std::thread::spawn(move || {
            let r: Result<u32, String> = super::settle(|| panic!("reader crashed"), || Err("crashed".into()));
            let _ = tx.send(r);
        });
        t.join().unwrap();
        assert_eq!(rx.recv().unwrap(), Err("crashed".to_string()));
        assert_eq!(super::settle(|| 5, || 0), 5);
    }
}

/// Tests that build an `App` (it takes the autosave session and looks for
/// orphans) run one at a time with the autosave tests.
#[cfg(test)]
pub(crate) static APP_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod app_tests {
    use super::*;
    use eframe::App as _;

    fn app() -> (App, egui::Context) {
        // never the real session and recovery folders
        let state = std::env::temp_dir().join(format!("camtux-app-test-{}", std::process::id()));
        crate::extras::STATE_OVERRIDE.with(|s| *s.borrow_mut() = Some(state));
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut a = App::new(&cc, vec![]);
        // whatever another run left behind isn't this test's business
        a.recover = None;
        a.recover_lock = None;
        // a 20 s project (a title), so playback has somewhere to go
        let c = a.project.make_clip(ClipContent::Text(TextAnn::default()), 0.0, 20.0);
        a.project.tracks[0].clips.push(c);
        (a, ctx)
    }

    /// M2 from re-review #12: with the window minimised eframe runs only
    /// `logic`, and the click wait must use where playback really is.
    #[test]
    fn hidden_playback_follows_the_clock() {
        let _g = APP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (mut a, ctx) = app();
        let dir = std::env::temp_dir().join(format!("camtux-hidden-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ready = dir.join("w.mka");
        std::fs::write(&ready, "x").unwrap();
        // playing for 5 s, `ui` never ran (playhead still 0), and a window
        // from 4.5 s on that has become ready
        a.playing = Some((Instant::now() - std::time::Duration::from_secs(5), 0.0));
        a.playhead = 0.0;
        *a.audio.pending_clicks_mut() = vec![crate::export::PendingClick::new(ready.clone(), 4.5, 300.0)];
        let mut frame = eframe::Frame::_new_kittest();
        a.logic(&ctx, &mut frame);
        assert!((a.playhead - 5.0).abs() < 0.5, "playhead {}", a.playhead);
        // restarted from where playback is (not rewound to 0)
        let (_, t0) = a.playing.expect("still playing");
        assert!((t0 - 5.0).abs() < 0.5, "restarted from {t0}");
        assert!(a.audio.pending_clicks().is_empty());
        // a window playback went past while hidden is dropped, not restarted for
        a.playing = Some((Instant::now() - std::time::Duration::from_secs(12), 0.0));
        a.playhead = 0.0;
        *a.audio.pending_clicks_mut() = vec![crate::export::PendingClick::new(ready.clone(), 2.0, 6.0)];
        a.logic(&ctx, &mut frame);
        let (_, t0) = a.playing.expect("still playing");
        assert_eq!(t0, 0.0, "it restarted for a window already passed");
        assert!(a.audio.pending_clicks().is_empty());
        a.stop_playback();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One frame of the whole window at `time`, with `events`.
    fn frame(a: &mut App, ctx: &egui::Context, time: f64, mut events: Vec<egui::Event>, modifiers: egui::Modifiers) -> egui::FullOutput {
        if !events.is_empty() {
            events.insert(0, egui::Event::ModifiersChanged(modifiers));
        }
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 900.0))), time: Some(time), events, ..Default::default() };
        let mut f = eframe::Frame::_new_kittest();
        let mut out = ctx.run_ui(input, |ui| {
            let c = ui.ctx().clone();
            a.logic(&c, &mut f);
            a.ui(ui, &mut f);
        });
        // (there is no graphics card here to hand them to)
        out.textures_delta.clear();
        out
    }

    /// Issue #3: Ctrl+wheel zooms the timeline (and only that), at the
    /// pointer; the plain wheel scrolls it.
    #[test]
    fn ctrl_wheel_zooms_the_timeline() {
        let _g = APP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (mut a, ctx) = app();
        let at = egui::pos2(900.0, 780.0);
        let none = egui::Modifiers::NONE;
        for i in 0..3 {
            frame(&mut a, &ctx, i as f64 / 60.0, vec![egui::Event::PointerMoved(at)], none);
        }
        let wheel = |y: f32, m: egui::Modifiers| egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: egui::vec2(0.0, y), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: m };
        let (pps, scroll) = (a.pps, a.scroll_x);
        let ctrl = egui::Modifiers::CTRL | egui::Modifiers::COMMAND;
        let mut t = 0.1;
        for i in 0..40 {
            frame(&mut a, &ctx, t, if i < 3 { vec![wheel(1.0, ctrl)] } else { vec![] }, ctrl);
            t += 1.0 / 60.0;
        }
        assert!(a.pps > pps * 1.3, "Ctrl+wheel: {pps} -> {}", a.pps);
        assert!(a.scroll_x > scroll, "zooms at the pointer");
        let zoomed = a.pps;
        for i in 0..40 {
            frame(&mut a, &ctx, t, if i < 3 { vec![wheel(-1.0, ctrl)] } else { vec![] }, ctrl);
            t += 1.0 / 60.0;
        }
        assert!((a.pps / pps - 1.0).abs() < 0.02, "and back: {zoomed} -> {}", a.pps);
        let (pps, scroll) = (a.pps, a.scroll_x);
        for i in 0..40 {
            frame(&mut a, &ctx, t, if i < 3 { vec![wheel(-1.0, none)] } else { vec![] }, none);
            t += 1.0 / 60.0;
        }
        assert_eq!(a.pps, pps);
        assert!(a.scroll_x > scroll + 20.0, "the wheel scrolls: {scroll} -> {}", a.scroll_x);
    }

    /// A window nobody touches doesn't keep redrawing itself.
    #[test]
    fn an_idle_window_rests() {
        let _g = APP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (mut a, ctx) = app();
        let mut waits = vec![];
        let t0 = Instant::now();
        // until the startup lookups are done and the panels have settled
        for i in 0..400 {
            let o = frame(&mut a, &ctx, i as f64 / 60.0, vec![], egui::Modifiers::NONE);
            waits.push(o.viewport_output.values().map(|v| v.repaint_delay).min().unwrap_or_default());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let busy = waits[300..].iter().filter(|w| w.as_millis() < 100).count();
        // (preview copies other tests are making show their progress here)
        assert!(busy < 10, "{busy} of the last 100 frames asked for another one at once ({:?})", t0.elapsed());
    }

    /// M3 from re-review #12: a recording started while a question is open
    /// can't be lost by answering it.
    #[test]
    fn answering_a_question_never_drops_a_recording() {
        let _g = APP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let (mut a, ctx) = app();
        // a recording is still on its way into the project
        a.rec_imports.insert(PathBuf::from("/tmp/camtux-take/screen.mp4"));
        assert!(a.recording_busy());
        // "Don't save" on the quit question: doesn't quit past it
        a.do_pending(Pending::Quit, &ctx);
        assert!(!a.allow_close, "quit without the take");
        // the Recover question: not now either
        let before = a.project.clone();
        a.recover = Some(PathBuf::from("/tmp/camtux-no-such-autosave.camtux"));
        a.recover_now(&PathBuf::from("/tmp/camtux-no-such-autosave.camtux"));
        assert!(a.recover.is_some() && a.project == before && a.error.is_none());
        a.recover = None;
        a.rec_imports.clear();
        // and no recording starts while a question is open
        a.pending = Some(Pending::Quit);
        a.begin_recording();
        assert!(matches!(a.rec_state, RecState::Idle));
        assert!(a.status.contains("Answer the open question"), "{}", a.status);
        a.pending = None;
        // without a recording, Quit quits
        a.do_pending(Pending::Quit, &ctx);
        assert!(a.allow_close);
    }
}

/// The window as somebody uses it: the mouse and the keyboard, and what is
/// on the screen afterwards.
#[cfg(test)]
mod user_tests {
    use super::*;
    use eframe::App as _;
    use egui::{Event, Key, Modifiers, PointerButton, Pos2, pos2};

    struct User {
        a: App,
        ctx: egui::Context,
        t: f64,
        at: Pos2,
        mods: Modifiers,
        /// Every text on the screen, and where.
        seen: Vec<(String, egui::Rect)>,
        size: egui::Vec2,
        tessellate: bool,
        triangles: usize,
        _g: std::sync::MutexGuard<'static, ()>,
    }

    const NONE: Modifiers = Modifiers::NONE;
    const CTRL: Modifiers = Modifiers { ctrl: true, command: true, ..Modifiers::NONE };
    const SHIFT: Modifiers = Modifiers { shift: true, ..Modifiers::NONE };

    impl User {
        fn new() -> Self {
            let g = APP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let state = std::env::temp_dir().join(format!("camtux-user-test-{}", std::process::id()));
            crate::extras::STATE_OVERRIDE.with(|s| *s.borrow_mut() = Some(state));
            let ctx = egui::Context::default();
            let cc = eframe::CreationContext::_new_kittest(ctx.clone());
            let mut a = App::new(&cc, vec![]);
            (a.recover, a.recover_lock) = (None, None);
            a.project.add_track();
            let mut u = User { a, ctx, t: 0.0, at: pos2(5.0, 5.0), mods: NONE, seen: vec![], size: egui::vec2(1440.0, 900.0), tessellate: false, triangles: 0, _g: g };
            u.wait(4);
            u
        }
        fn step(&mut self, mut events: Vec<Event>) {
            self.t += 1.0 / 60.0;
            events.insert(0, Event::ModifiersChanged(self.mods));
            let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, self.size)), time: Some(self.t), events, focused: true, ..Default::default() };
            let mut f = eframe::Frame::_new_kittest();
            let mut o = self.ctx.run_ui(input, |ui| {
                let c = ui.ctx().clone();
                self.a.logic(&c, &mut f);
                self.a.ui(ui, &mut f);
            });
            o.textures_delta.clear();
            if self.tessellate {
                self.triangles = self.ctx.tessellate(o.shapes.clone(), 1.0).iter().map(|p| if let egui::epaint::Primitive::Mesh(m) = &p.primitive { m.indices.len() / 3 } else { 0 }).sum();
            }
            self.seen.clear();
            fn walk(s: &egui::Shape, clip: egui::Rect, out: &mut Vec<(String, egui::Rect)>) {
                match s {
                    egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
                    egui::Shape::Text(t) => {
                        let r = t.visual_bounding_rect();
                        if clip.intersects(r) {
                            out.push((t.galley.text().to_string(), r));
                        }
                    }
                    _ => {}
                }
            }
            for s in &o.shapes {
                walk(&s.shape, s.clip_rect, &mut self.seen);
            }
        }
        fn wait(&mut self, frames: usize) {
            for _ in 0..frames {
                self.step(vec![]);
            }
        }
        fn mv(&mut self, p: Pos2) {
            self.at = p;
            self.step(vec![Event::PointerMoved(p)]);
        }
        fn button(&mut self, b: PointerButton, pressed: bool) {
            self.step(vec![Event::PointerButton { pos: self.at, button: b, pressed, modifiers: self.mods }]);
        }
        fn click(&mut self, p: Pos2) {
            self.mv(p);
            self.button(PointerButton::Primary, true);
            self.button(PointerButton::Primary, false);
            self.t += 0.6; // (not a double click with the next one)
            self.wait(2);
        }
        fn drag_with(&mut self, b: PointerButton, from: Pos2, to: Pos2) {
            self.grab(b, from, to);
            self.button(b, false);
            self.t += 0.6;
            self.wait(2);
        }
        fn grab(&mut self, b: PointerButton, from: Pos2, to: Pos2) {
            self.mv(from);
            self.button(b, true);
            for i in 1..=6 {
                self.mv(from + (to - from) * (i as f32 / 6.0));
            }
        }
        fn drag(&mut self, from: Pos2, to: Pos2) {
            self.drag_with(PointerButton::Primary, from, to);
        }
        fn key(&mut self, key: Key, m: Modifiers) {
            self.mods = m;
            for pressed in [true, false] {
                self.step(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: m }]);
            }
            self.mods = NONE;
            self.wait(2);
        }
        fn type_text(&mut self, s: &str) {
            for c in s.chars() {
                self.step(vec![Event::Text(c.to_string())]);
            }
        }
        /// Where a text stands on the screen.
        #[track_caller]
        fn find(&self, s: &str) -> Pos2 {
            self.seen.iter().find(|x| x.0 == s).unwrap_or_else(|| panic!("no {s:?} on the screen: {:?}", self.seen.iter().map(|s| &s.0).collect::<Vec<_>>())).1.center()
        }
        /// What stands to the right of a label.
        #[track_caller]
        fn beside(&self, s: &str) -> Pos2 {
            let l = self.seen.iter().find(|x| x.0 == s).unwrap_or_else(|| panic!("no {s:?}")).1;
            self.seen.iter().filter(|x| x.1.left() > l.right() && (x.1.center().y - l.center().y).abs() < 8.0).min_by(|a, b| a.1.left().total_cmp(&b.1.left())).unwrap().1.center()
        }
        /// The one that is furthest down (a tile, not the search box above).
        fn lowest(&self, s: &str) -> egui::Rect {
            self.seen.iter().filter(|x| x.0 == s).max_by(|a, b| a.1.top().total_cmp(&b.1.top())).unwrap_or_else(|| panic!("no {s:?} on the screen: {:?}", self.seen.iter().map(|s| &s.0).collect::<Vec<_>>())).1
        }
        fn sees(&self, s: &str) -> bool {
            self.seen.iter().any(|x| x.0.contains(s))
        }
        fn text(&mut self, text: &str, track: usize, start: f64, dur: f64) -> Id {
            let mut c = self.a.project.make_clip(ClipContent::Text(TextAnn { text: text.into(), ..Default::default() }), start, dur);
            let id = c.id;
            c.start = start;
            self.a.project.tracks[track].clips.push(c);
            self.wait(1);
            // (that is not one of the user's edits)
            self.a.history.clear();
            self.a.saved = self.a.project.clone();
            self.wait(1);
            id
        }
        /// A place on the timeline.
        fn tl(&self, t: f64, track: usize) -> Pos2 {
            let m = self.a.tl_map.as_ref().unwrap();
            pos2(m.x(t), m.y(track))
        }
        fn clip(&self, id: Id) -> &Clip {
            self.a.project.clip(id).unwrap()
        }
        fn words(&self, id: Id) -> String {
            match &self.clip(id).content {
                ClipContent::Text(t) => t.text.clone(),
                _ => String::new(),
            }
        }
    }

    /// A number typed for one clip never ends up in another one.
    #[test]
    fn typed_numbers_stay_with_their_clip() {
        let mut u = User::new();
        let (a, b) = (u.text("A", 0, 0.0, 5.0), u.text("B", 1, 0.0, 5.0));
        u.click(u.tl(2.0, 0));
        assert_eq!(u.a.selected, Some(a));
        let field = u.find("5.00");
        u.click(field);
        u.key(Key::A, CTRL);
        u.type_text("2");
        // no Enter: straight on to the other clip
        u.click(u.tl(3.0, 1));
        assert_eq!(u.a.selected, Some(b));
        assert!((u.clip(a).duration - 2.0).abs() < 1e-6 && (u.clip(b).duration - 5.0).abs() < 1e-6, "A {} B {}", u.clip(a).duration, u.clip(b).duration);
        // one step back brings back A's length, and nothing else
        u.key(Key::Z, CTRL);
        assert!((u.clip(a).duration - 5.0).abs() < 1e-6);
    }

    /// Issues #3 and #4: on a computer where every helper program takes a
    /// second and more to start (busy, or a virus scanner looks at each), the
    /// window never stands still, and what plays stays in step over the cuts.
    #[test]
    fn slow_helpers_dont_break_playback() {
        let dir = std::env::temp_dir().join(format!("camtux-slow-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // (`media::test_delay` holds up everything about this file)
        let v = dir.join("takes-long-1200.mp4");
        assert!(media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "color=black:s=320x180:r=30:d=30,geq=lum='16+floor(T)*7':cb=128:cr=128", "-f", "lavfi", "-i", "sine=d=30", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p"]).arg(&v).status().unwrap().success());
        let mut u = User::new();
        let mut m = media::probe(&v, 900).unwrap();
        m.id = u.a.project.new_id();
        media::forget_facts(&v);
        let id = m.id;
        u.a.project.media.push(m);
        // every clip begins somewhere else in the file: second 4, 9, 14…
        for i in 0..5 {
            let mut c = u.a.project.make_clip(ClipContent::Media { media_id: id }, i as f64 * 2.0, 2.0);
            c.src_in = 4.0 + i as f64 * 5.0;
            u.a.project.tracks[0].clips.push(c);
        }
        let from = Instant::now();
        u.key(Key::Space, NONE);
        let (mut longest, mut last, mut wrong, mut seen, mut serial) = (0.0f64, Instant::now(), vec![], 0, 0);
        let mut said = false;
        while u.a.playing.is_some() && from.elapsed().as_secs() < 60 {
            u.wait(1);
            said |= u.sees("Getting ready to play");
            longest = longest.max(last.elapsed().as_secs_f64());
            last = Instant::now();
            if u.a.gate.is_none()
                && u.a.playing.is_some()
                && let Some(f) = u.a.preview.latest.lock().unwrap().as_ref()
                && f.serial > serial
            {
                serial = f.serial;
                seen += 1;
                // which second of the file is it, and which should it be?
                let i = ((f.h / 2 * f.w + f.w / 2) * 4) as usize;
                let is = (f.rgba[i] as f64 * 219.0 / 255.0 / 7.0).round();
                let should = |t: f64| (4.0 + (t / 2.0).floor() * 5.0 + t % 2.0).floor();
                if ![-0.15, 0.0, 0.1].iter().any(|d| (is - should((f.t + d).clamp(0.0, 9.99))).abs() < 0.6) {
                    wrong.push((f.t, is));
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        eprintln!("SLOW: {:.1} s for 10 s, {seen} pictures, {} wrong, the window stood still for {longest:.2} s at most", from.elapsed().as_secs_f64(), wrong.len());
        assert!(u.a.playing.is_none() && u.a.playhead > 9.9, "never came to the end: {}", u.a.playhead);
        assert!(said, "nothing said that it takes a moment");
        assert!(longest < 0.8, "the window stood still for {longest} s");
        assert!(seen > 60 && wrong.len() * 8 < seen, "{} of {seen} pictures were of another moment: {wrong:?}", wrong.len());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An hour of recording in pieces, with sound on three tracks, texts and
    /// boxes: what one picture of the window costs while the mouse does this
    /// and that. (Issue #3.)
    fn long_project(u: &mut User) {
        let p = &mut u.a.project;
        p.tracks.clear();
        for _ in 0..6 {
            p.add_track();
        }
        for (t, kind) in [(0, MediaKind::Video), (1, MediaKind::Audio), (2, MediaKind::Audio)] {
            let id = p.new_id();
            p.media.push(MediaItem { id, path: format!("/nowhere/{id}.mp4").into(), kind, duration: 3600.0, width: 1920, height: 1080, has_audio: true, cursor_log: None, cursor_layer: false });
            for i in 0..60 {
                let mut c = p.make_clip(ClipContent::Media { media_id: id }, i as f64 * 60.0, 60.0);
                c.src_in = i as f64 * 60.0;
                c.envelope = vec![(c.src_in + 5.0, 1.0), (c.src_in + 9.0, 0.4), (c.src_in + 30.0, 1.0)];
                p.tracks[t].clips.push(c);
            }
            u.a.peaks.insert(id, Arc::new((0..360_000).map(|i| ((i as f32 * 0.37).sin() * 0.5 + 0.5) * 0.8).collect()));
            u.a.asked_assets.insert((id, format!("/nowhere/{id}.mp4").into()));
        }
        for i in 0..200 {
            u.text(&format!("Text {i}"), 3 + i % 3, (i / 3) as f64 * 20.0, 6.0);
        }
        u.a.saved = u.a.project.clone();
        u.a.frame_base = u.a.project.clone();
        u.wait(3);
    }

    #[test]
    fn editing_is_quick() {
        let mut u = User::new();
        long_project(&mut u);
        u.tessellate = true;
        // (milliseconds: the middle one, and the worst)
        let cost = |what: &str, pps: f32, u: &mut User, f: &mut dyn FnMut(&mut User, usize)| {
            u.a.pps = pps;
            u.wait(2);
            let mut v: Vec<f64> = (0..60)
                .map(|i| {
                    let from = Instant::now();
                    f(u, i);
                    from.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            v.sort_by(f64::total_cmp);
            eprintln!("EDIT {what} at {pps}: {:.2} ms, at most {:.2}, {} triangles", v[30], v[59], u.triangles);
            v[30]
        };
        let mut all = vec![];
        for pps in [0.35, 4.0, 60.0] {
            all.push(cost("moving the mouse", pps, &mut u, &mut |u, i| u.mv(u.tl(100.0 + i as f64, 1))));
            all.push(cost("standing still", pps, &mut u, &mut |u, _| u.step(vec![])));
        }
        // none of that has anything drawn again
        let asked = u.a.preview.requests();
        u.wait(3);
        for i in 0..20 {
            u.mv(u.tl(50.0 + i as f64, 2));
        }
        assert_eq!(u.a.preview.requests(), asked, "moving the mouse draws the video's picture again");
        let from = u.tl(1.0, 0);
        u.a.pps = 4.0;
        u.wait(2);
        u.mv(from);
        u.button(PointerButton::Primary, true);
        all.push(cost("dragging a clip", 4.0, &mut u, &mut |u, i| u.mv(from + egui::vec2(i as f32 * 3.0, 0.0))));
        u.button(PointerButton::Primary, false);
        all.push(cost("zooming", 4.0, &mut u, &mut |u, i| {
            u.a.pps = 4.0 + i as f32 * 0.5;
            u.step(vec![]);
        }));
        // (a debug build on a busy test computer: only what is far off)
        assert!(all.iter().all(|c| *c < 40.0), "{all:?}");
    }

    /// Typing, then moving something: two steps to undo, and the keyboard is
    /// the editor's again.
    #[test]
    fn typing_is_a_step_of_its_own() {
        let mut u = User::new();
        let (a, b) = (u.text("first", 0, 0.0, 6.0), u.text("second", 1, 0.0, 6.0));
        u.click(u.tl(3.0, 0));
        // (the text box in Properties)
        let boxes: Vec<_> = u.seen.iter().filter(|s| s.0 == "first").map(|s| s.1).collect();
        let r = boxes.iter().find(|r| r.left() > 1000.0).expect("the text box").center();
        u.click(r);
        u.key(Key::A, CTRL);
        u.type_text("hello");
        assert_eq!(u.words(a), "hello");
        // drag the other clip along the timeline right away
        u.drag(u.tl(3.0, 1), u.tl(5.0, 1));
        assert!((u.clip(b).start - 2.0).abs() < 0.3, "{}", u.clip(b).start);
        // the space bar plays, it doesn't type
        u.key(Key::Space, NONE);
        assert!(u.a.playing.is_some());
        u.key(Key::Space, NONE);
        assert_eq!(u.words(a), "hello");
        u.key(Key::Z, CTRL);
        assert_eq!((u.clip(b).start, u.words(a).as_str()), (0.0, "hello"));
        u.key(Key::Z, CTRL);
        assert_eq!(u.words(a), "first");
        // Ctrl+Z in the other clip's text box doesn't bring in this one's
        u.click(u.tl(3.0, 1));
        let r = u.seen.iter().filter(|s| s.0 == "second").map(|s| s.1).find(|r| r.left() > 1000.0).unwrap().center();
        u.click(r);
        u.key(Key::Z, CTRL);
        assert_eq!(u.words(b), "second");
    }

    /// Del takes away what was picked last.
    #[test]
    fn delete_means_what_was_just_picked() {
        let mut u = User::new();
        let a = u.text("A", 0, 0.0, 9.0);
        u.click(u.tl(3.0, 0));
        u.a.left_tab = LeftTab::Effects;
        let z = u.a.project.new_id();
        u.a.project.zooms.push(ZoomKey { id: z, time: 1.0, ramp: 1.0, scale: 2.0, cx: 900.0, cy: 500.0, auto: false });
        u.a.selected_zoom = Some(z);
        u.wait(2);
        u.key(Key::Delete, NONE);
        assert!(u.a.project.zooms.is_empty() && u.a.project.clip(a).is_some(), "the clip went instead of the zoom");
        // a range, then something new: the new one goes, not the range
        u.a.left_tab = LeftTab::Media;
        u.drag(u.tl(1.0, 2), u.tl(4.0, 2));
        assert!(u.a.range.is_some());
        u.a.add_annotation(ClipContent::Text(TextAnn::default()));
        u.wait(2);
        let new = u.a.selected.unwrap();
        u.key(Key::Delete, NONE);
        assert!(u.a.project.clip(new).is_none() && (u.clip(a).duration - 9.0).abs() < 1e-6);
        // and a range with Shift+Del closes its gap
        u.drag(u.tl(1.0, 2), u.tl(4.0, 2));
        u.key(Key::Delete, SHIFT);
        assert!((u.a.project.duration() - 6.0).abs() < 0.3, "{}", u.a.project.duration());
    }

    /// Esc while dragging puts everything back; the right button moves
    /// nothing.
    #[test]
    fn drags_can_be_called_off() {
        let mut u = User::new();
        let a = u.text("A", 0, 1.0, 5.0);
        let before = u.a.project.clone();
        // moving, and trimming
        for (from, to) in [(3.0, 7.0), (5.97, 4.0), (1.03, 2.5)] {
            u.grab(PointerButton::Primary, u.tl(from, 0), u.tl(to, 0));
            u.key(Key::Escape, NONE);
            u.button(PointerButton::Primary, false);
            u.wait(2);
            assert!(u.a.project == before, "from {from}: {:?}", (u.clip(a).start, u.clip(a).duration));
        }
        u.key(Key::Z, CTRL);
        assert!(u.a.project == before, "an undo step was left");
        u.drag_with(PointerButton::Secondary, u.tl(3.0, 0), u.tl(3.0, 0) + egui::vec2(40.0, 3.0));
        assert!(u.a.project == before, "the right button moved it");
        // trimming for real still works
        u.key(Key::Escape, NONE);
        u.drag(u.tl(5.97, 0), u.tl(4.0, 0));
        assert!((u.clip(a).duration - 3.0).abs() < 0.2, "{}", u.clip(a).duration);
    }

    /// Nothing changes on a locked track, whichever way it is tried.
    #[test]
    fn a_locked_track_is_locked() {
        let mut u = User::new();
        let a = u.text("A", 0, 1.0, 5.0);
        u.a.project.tracks[0].locked = true;
        u.wait(2);
        let before = u.a.project.clone();
        u.click(u.tl(3.0, 0));
        assert_eq!(u.a.selected, Some(a));
        for k in [Key::S, Key::Delete, Key::Backspace] {
            u.key(k, NONE);
        }
        u.key(Key::Delete, SHIFT);
        u.key(Key::X, CTRL);
        u.drag(u.tl(3.0, 0), u.tl(6.0, 0));
        // straight at the clip, as a panel would
        u.a.project.clip_mut(a).unwrap().opacity = 0.3;
        u.wait(2);
        assert!(u.a.project == before);
        assert!(u.a.status.contains("locked"), "{}", u.a.status);
        // unlocked it moves again
        u.a.project.tracks[0].locked = false;
        u.wait(2);
        u.drag(u.tl(3.0, 0), u.tl(6.0, 0));
        assert!(u.clip(a).start > 3.0);
    }

    /// Two clips that touch: clicking just right of the seam is about the
    /// right one.
    #[test]
    fn the_seam_belongs_to_both() {
        let mut u = User::new();
        let (a, b) = (u.text("A", 0, 0.0, 4.0), u.text("B", 0, 4.0, 4.0));
        let s = u.tl(4.0, 0);
        u.click(s + egui::vec2(1.0, 0.0));

        assert_eq!(u.a.selected, Some(b));
        u.click(s - egui::vec2(1.0, 0.0));
        assert_eq!(u.a.selected, Some(a));
        u.drag(s + egui::vec2(2.0, 0.0), u.tl(5.0, 0));
        assert!((u.clip(b).start - 5.0).abs() < 0.2 && (u.clip(a).duration - 4.0).abs() < 1e-6);
    }

    /// Ctrl+S while a number is being typed saves that number.
    #[test]
    fn saving_counts_what_is_being_typed() {
        let mut u = User::new();
        let a = u.text("A", 0, 0.0, 5.0);
        let f = std::env::temp_dir().join(format!("camtux-typed-{}.camtux", std::process::id()));
        u.a.path = Some(f.clone());
        u.click(u.tl(2.0, 0));
        u.click(u.find("5.00"));
        u.key(Key::A, CTRL);
        u.type_text("3");
        u.key(Key::S, CTRL);
        u.wait(3);
        assert!((Project::load(&f).unwrap().clip(a).unwrap().duration - 3.0).abs() < 1e-6);
        assert!(!u.a.dirty());
        let _ = std::fs::remove_file(&f);
    }

    /// Files dropped together keep their order, also when the first takes
    /// longest to read, one can't be read and one is in the project already.
    #[test]
    fn dropped_files_keep_their_order() {
        let mut u = User::new();
        let d = std::env::temp_dir().join(format!("camtux-order-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let mut files = vec![];
        for (i, secs) in [3, 1, 2, 1].into_iter().enumerate() {
            let f = d.join(format!("{i}.wav"));
            assert!(crate::media::ffmpeg().args(["-y", "-f", "lavfi", "-i", &format!("sine=d={secs}")]).arg(&f).status().unwrap().success());
            files.push(f);
        }
        std::fs::write(d.join("bad.wav"), b"nothing").unwrap();
        // the last one is known already: it is ready first
        u.a.import_paths(vec![files[3].clone()], None);
        let done = |u: &mut User| {
            let t = Instant::now();
            while u.a.importing > 0 && t.elapsed().as_secs() < 20 {
                u.wait(1);
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        done(&mut u);
        u.a.import_paths(vec![files[0].clone(), files[1].clone(), d.join("bad.wav"), files[2].clone(), files[3].clone()], Some((1.0, 0)));
        done(&mut u);
        let mut got: Vec<(f64, String)> = u.a.project.tracks.iter().flat_map(|t| &t.clips).map(|c| (c.start, u.a.project.media(c.media_id().unwrap()).unwrap().name())).collect();
        got.sort_by(|a, b| a.0.total_cmp(&b.0));
        let want = [(1.0, "0.wav"), (4.0, "1.wav"), (5.0, "2.wav"), (7.0, "3.wav")];
        assert_eq!(got.len(), 4, "{got:?}");
        assert!(got.iter().zip(want).all(|(g, w)| (g.0 - w.0).abs() < 0.05 && g.1 == w.1), "{got:?}");
        assert!(u.a.error.as_ref().is_some_and(|e| e.contains("bad.wav")));
        // Media shows them as they were chosen too
        let names = |u: &User| u.a.project.media.iter().map(|m| m.name()).collect::<Vec<_>>();
        assert_eq!(names(&u), ["3.wav", "0.wav", "1.wav", "2.wav"]);
        // `camtux 2.wav 0.wav 1.wav`, also when CamTux runs already
        drop(u); // (one at a time)
        let mut u = User::new();
        u.a.open_files(vec![files[2].clone(), files[0].clone(), files[1].clone()]);
        done(&mut u);
        assert_eq!(names(&u), ["2.wav", "0.wav", "1.wav"]);
        let on: Vec<(i32, String)> = u.a.project.tracks[0].clips.iter().map(|c| (c.start.round() as i32, u.a.project.media(c.media_id().unwrap()).unwrap().name())).collect();
        assert_eq!(on, [(0, "2.wav".into()), (2, "0.wav".into()), (5, "1.wav".into())]);
        // another file in the place of one, and back: its waveform follows
        let id = u.a.project.media[0].id;
        u.wait(2);
        let before = u.a.peaks[&id].len();
        u.a.relink(id, &files[0]).unwrap();
        done(&mut u);
        u.wait(2);
        assert!(u.a.peaks[&id].len() > before, "the other file's");
        assert!(u.a.error.take().is_some_and(|e| e.contains("Is it the right one?")));
        u.wait(2);
        u.key(Key::Z, CTRL);
        done(&mut u);
        assert_eq!((names(&u)[0].as_str(), u.a.peaks[&id].len()), ("2.wav", before));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A recording lands as one: lined up, linked, and undone in one step.
    #[test]
    fn a_recording_arrives_whole() {
        use record::{RecordedFiles, Source, Take};
        let mut u = User::new();
        let d = std::env::temp_dir().join(format!("camtux-arrive-{}", std::process::id())).join("recording-2026-12-22_14-05-31");
        std::fs::create_dir_all(&d).unwrap();
        let make = |f: &str, args: &[&str]| {
            let p = d.join(f);
            assert!(crate::media::ffmpeg().arg("-y").args(args).arg(&p).status().unwrap().success());
            p
        };
        let screen = make("screen.mp4", &["-f", "lavfi", "-i", "color=red:s=1366x768:r=60:d=4", "-pix_fmt", "yuv420p"]);
        let again = make("screen-2.mp4", &["-f", "lavfi", "-i", "color=red:s=1366x768:r=60:d=2", "-pix_fmt", "yuv420p"]);
        let mic = make("microphone.wav", &["-f", "lavfi", "-i", "sine=d=7"]);
        let sys = make("system-audio.wav", &["-f", "lavfi", "-i", "sine=d=6"]);
        let take = |source, file: &PathBuf, offset, speed| Take { source, file: file.clone(), offset, speed };
        u.a.rec_settings.fps = 60;
        let before = u.a.project.clone();
        // (the microphone began 0.4 s before the screen, the system 0.1 after)
        u.a.import_recording(RecordedFiles { dir: d.clone(), takes: vec![take(Source::Microphone, &mic, 0.0, 1.0002), take(Source::Screen, &screen, 0.4, 1.0), take(Source::System, &sys, 0.5, 1.0), take(Source::Screen, &again, 5.0, 1.0)], troubles: vec!["Screen stopped".into()] });
        assert!(u.a.recording_busy());
        let t = Instant::now();
        while u.a.recording_busy() && t.elapsed().as_secs() < 20 {
            u.wait(1);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let p = &u.a.project;
        assert_eq!((p.width, p.height, p.fps), (1366, 768, 60));
        assert_eq!(p.tracks.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["Screen", "Microphone", "System audio"]);
        let at = |t: usize, c: usize| (p.tracks[t].clips[c].start, p.tracks[t].clips[c].src_in);
        let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3;
        assert!(near(at(0, 0), (0.0, 0.0)) && near(at(0, 1), (4.6, 0.0)) && near(at(1, 0), (0.0, 0.4)) && near(at(2, 0), (0.1, 0.0)), "{:?}", [at(0, 0), at(0, 1), at(1, 0), at(2, 0)]);
        assert_eq!(p.linked(p.tracks[0].clips[0].id).len(), 3);
        assert_eq!((u.a.selected, u.a.playhead), (Some(p.tracks[0].clips[0].id), 0.0));
        assert_eq!(p.media[0].name(), "Screen 12-22 14:05");
        assert!(u.a.error.as_ref().is_some_and(|e| e.contains("Screen stopped")));
        u.a.error = None;
        u.wait(2);
        u.key(Key::Z, CTRL);
        assert!(u.a.project == before, "one step back takes all of it");
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
    }

    /// Esc calls off the countdown; Ctrl+R opens the window with choices.
    #[test]
    fn a_recording_can_be_called_off() {
        let mut u = User::new();
        u.key(Key::R, CTRL);
        assert!(u.a.rec_dialog && matches!(u.a.rec_state, RecState::Idle));
        u.key(Key::Escape, NONE);
        assert!(!u.a.rec_dialog);
        u.a.begin_recording();
        u.wait(2);
        assert!(matches!(u.a.rec_state, RecState::Countdown(_)));
        u.key(Key::Escape, NONE);
        assert!(matches!(u.a.rec_state, RecState::Idle));
        assert!(u.a.rec_rx.is_none() && u.a.rec_at.is_none());
    }

    /// Captions: on top, one set, and readable at once.
    #[test]
    fn captions_are_on_top_and_there_once() {
        let mut u = User::new();
        u.text("bottom", 0, 0.0, 10.0);
        let lines = |n: usize| Some((0..n).map(|i| (i as f64 * 2.0, i as f64 * 2.0 + 2.0, format!("line {i}"))).collect::<Vec<_>>());
        u.a.add_caption(lines(4));
        // something new covers them; then they are made again
        let ti = u.a.project.add_track();
        u.text("cover", ti, 0.0, 10.0);
        u.a.add_caption(lines(5));
        let caps = u.a.captions();
        assert_eq!(caps.len(), 5, "{caps:?}");
        let track = u.a.project.tracks.iter().position(|t| t.name == "Captions").unwrap();
        assert_eq!(track, u.a.project.tracks.len() - 1);
        assert_eq!(u.a.project.tracks[track].clips.len(), 5);
        // ones that overlap stay on that track
        u.a.add_caption(Some(vec![(0.0, 3.0, "a".into()), (2.0, 5.0, "b".into()), (2.0, 5.0, "c".into())]));
        assert!(u.a.project.tracks.iter().filter(|t| t.name != "Captions").all(|t| t.clips.iter().all(|c| !matches!(&c.content, ClipContent::Text(t) if t.caption))));
    }

    /// The shortcuts window opens with F1, reads the right way round and
    /// closes with Esc.
    #[test]
    fn the_shortcuts_window_reads_well() {
        let mut u = User::new();
        u.key(Key::F1, NONE);
        u.wait(3);
        assert!(u.sees("Split"), "{:?}", u.seen.iter().map(|s| &s.0).collect::<Vec<_>>());
        // "Ctrl" stands left of "S" ("⌘" on a Mac)
        let ctrl: Vec<_> = u.seen.iter().filter(|s| s.0 == if cfg!(target_os = "macos") { "⌘" } else { "Ctrl" }).map(|s| s.1).collect();
        let s: Vec<_> = u.seen.iter().filter(|s| s.0 == "S").map(|s| s.1).collect();
        assert!(ctrl.iter().any(|c| s.iter().any(|s| (s.center().y - c.center().y).abs() < 4.0 && s.left() > c.right() && s.left() - c.right() < 40.0)), "{ctrl:?} {s:?}");
        u.key(Key::Escape, NONE);
        assert!(!u.a.show_shortcuts);
    }

    /// The picture stays where it is, whatever is selected.
    #[test]
    fn nothing_jumps_when_a_clip_is_selected() {
        let mut u = User::new();
        u.text("A", 0, 0.0, 5.0);
        u.wait(5);
        let (canvas, clip) = (u.a.canvas_rect, u.tl(2.0, 0));
        u.click(clip);
        u.wait(5);
        assert_eq!(u.a.canvas_rect, canvas);
        assert_eq!(u.tl(2.0, 0), clip, "the clip moved away from under the mouse");
        for tab in [LeftTab::Library, LeftTab::Annotations, LeftTab::Transitions, LeftTab::Behaviors, LeftTab::Animations, LeftTab::Effects, LeftTab::Cursor, LeftTab::Audio, LeftTab::Narration] {
            u.a.left_tab = tab;
            u.wait(4);
            assert_eq!(u.a.canvas_rect, canvas, "changed by a tab");
        }
    }

    /// Double-clicking a text on the picture: type right away.
    #[test]
    fn double_click_a_text_to_change_it() {
        let mut u = User::new();
        let a = u.text("old", 0, 0.0, 5.0);
        let c = pos2(720.0, 330.0);
        u.wait(2);
        // (find it: it is in the middle of the canvas)
        let mid = u.a.canvas_rect.map(|r| r.center()).unwrap_or(c);
        u.mv(mid);
        for _ in 0..2 {
            u.button(PointerButton::Primary, true);
            u.button(PointerButton::Primary, false);
        }
        u.wait(3);
        assert_eq!(u.a.selected, Some(a));
        u.key(Key::A, CTRL);
        u.type_text("new");
        assert_eq!(u.words(a), "new");
    }

    /// A new project starts at the beginning of the timeline.
    #[test]
    fn a_new_project_is_in_view() {
        let mut u = User::new();
        u.text("far", 0, 500.0, 5.0);
        u.a.seek(502.0);
        u.wait(5);
        assert!(u.a.scroll_x > 100.0);
        u.a.saved = u.a.project.clone();
        u.key(Key::N, CTRL);
        assert_eq!((u.a.scroll_x, u.a.playhead), (0.0, 0.0));
    }

    /// F: the frozen picture is what was on the screen, pointer included, and
    /// an edit elsewhere meanwhile doesn't matter.
    #[test]
    fn freezing_a_frame() {
        let dir = std::env::temp_dir().join(format!("camtux-freeze-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let v = dir.join("v.mp4");
        assert!(crate::media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "color=c=0x204080:s=320x180:r=10:d=3", "-vf", "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p", "-c:v", "libx264", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv"]).arg(&v).status().unwrap().success());
        let mut u = User::new();
        let m = crate::media::probe(&v, 500).unwrap();
        u.a.project.media.push(m);
        let mut c = u.a.project.make_clip(ClipContent::Media { media_id: 500 }, 0.0, 3.0);
        c.look.crop = [10.0, 0.0, 0.0, 0.0];
        let id = c.id;
        u.a.project.tracks[0].clips.push(c);
        u.a.selected = Some(id);
        u.a.playhead = 1.0;
        u.wait(2);
        u.key(Key::F, NONE);
        u.text("meanwhile", 1, 8.0, 1.0);
        for _ in 0..400 {
            if u.a.jobs.freeze.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            u.wait(1);
        }
        assert!(u.a.error.is_none(), "{:?}", u.a.error);
        let f = u.a.project.clip(u.a.selected.unwrap()).unwrap().clone();
        assert_eq!((f.start, f.duration, f.look.crop[0]), (1.0, 3.0, 10.0));
        let pic = u.a.project.media(f.media_id().unwrap()).unwrap().clone();
        assert_eq!((pic.width, pic.height), (320, 180));
        let px = tiny_skia::Pixmap::load_png(&pic.path).unwrap().pixel(160, 90).unwrap();
        for (is, want) in [px.red(), px.green(), px.blue()].into_iter().zip([0x20i32, 0x40, 0x80]) {
            assert!((is as i32 - want).abs() <= 6, "{px:?}");
        }
        assert_eq!(u.a.project.tracks[0].clips.len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A transition dragged from its panel lands on the end of the clip that
    /// is nearest, a library item where it's dropped.
    #[test]
    fn dragging_from_the_panels() {
        let mut u = User::new();
        // (room for a row of tiles, whatever the font)
        u.size.y = 1200.0;
        u.wait(3);
        let id = u.text("one", 0, 1.0, 4.0);
        u.a.left_tab = LeftTab::Transitions;
        u.wait(5);
        // (a short name: long ones are shortened under the tile)
        let kind = crate::model::TransitionKind::ALL.iter().copied().filter(|k| *k != u.a.trans_kind).min_by_key(|k| k.label().len()).unwrap();
        let name = kind.label();
        u.a.trans_search = name.to_string();
        u.wait(3);
        let from = u.lowest(name).center() - egui::vec2(0.0, 30.0);
        u.drag(from, u.tl(4.6, 0));
        let c = u.a.project.clip(id).unwrap();
        assert!(c.trans_out.is_some_and(|t| t.kind == kind) && c.trans_in.is_none(), "{:?} {:?}; from {from:?} to {:?}, status {:?}, seen {:?}", c.trans_in, c.trans_out, u.tl(4.6, 0), u.a.status, u.seen);
        u.drag(from, u.tl(1.3, 0));
        assert!(u.a.project.clip(id).unwrap().trans_in.is_some());
        // on nothing: nothing
        let before = u.a.project.clone();
        u.drag(from, u.tl(8.0, 0));
        assert!(before == u.a.project);
        assert!(u.a.status.contains("Drop a transition on a clip"));
        // the library
        u.a.left_tab = LeftTab::Library;
        u.wait(5);
        let asset = crate::library::builtins().remove(0);
        u.a.lib_search = asset.name.clone();
        u.wait(3);
        let from = u.lowest(&asset.name).center() - egui::vec2(0.0, 30.0);
        let n = u.a.project.tracks.iter().map(|t| t.clips.len()).sum::<usize>();
        u.a.snapping = false;
        u.drag(from, u.tl(7.0, 0));
        let new: Vec<_> = u.a.project.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.id != id).cloned().collect();
        assert!(new.len() + 1 > n && !new.is_empty());
        let start = new.iter().map(|c| c.start).fold(f64::MAX, f64::min);
        assert!((start - 7.0).abs() < 0.1, "{start}");
    }

    /// The little bar of a zoom on the ruler: a click brings up its settings.
    #[test]
    fn a_zoom_on_the_ruler_can_be_clicked() {
        let mut u = User::new();
        u.text("one", 0, 0.0, 10.0);
        let z = u.a.project.new_id();
        u.a.project.zooms.push(ZoomKey { id: z, time: 3.0, ramp: 1.0, scale: 2.0, cx: 900.0, cy: 500.0, auto: false });
        u.wait(2);
        let m = u.a.tl_map.unwrap();
        let p = pos2(u.tl(3.5, 0).x, m.rect.top() + 23.0);
        u.click(p);
        assert_eq!(u.a.selected_zoom, Some(z));
        assert!(u.a.left_tab == LeftTab::Effects);
        assert!((u.a.playhead - 4.0).abs() < 1e-6, "{}", u.a.playhead);
    }

    /// Every panel, for every kind of clip: nothing runs out of its side.
    #[test]
    fn nothing_is_cut_off_in_the_panels() {
        let dir = std::env::temp_dir().join(format!("camtux-panels-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let v = dir.join("screen.mp4");
        assert!(crate::media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=10:d=8", "-f", "lavfi", "-i", "sine=d=8", "-pix_fmt", "yuv420p"]).arg(&v).status().unwrap().success());
        std::fs::write(dir.join("cursor.json"), r#"{"layer":true,"samples":[[0.0,10.0,10.0,0,1],[1.0,50.0,50.0,1,1],[2.0,50.0,50.0,0,1]],"images":[]}"#).unwrap();
        let a = dir.join("a.wav");
        assert!(crate::media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "sine=d=8"]).arg(&a).status().unwrap().success());
        let mut u = User::new();
        for (i, f) in [(500, &v), (501, &a)] {
            let m = crate::media::probe(f, i).unwrap();
            u.a.project.media.push(m);
        }
        let mut ids = vec![None];
        for (n, m) in [500, 501].into_iter().enumerate() {
            let ti = u.a.project.add_track();
            let mut c = u.a.project.make_clip(ClipContent::Media { media_id: m }, n as f64 * 10.0, 8.0);
            c.speed = 1.0;
            ids.push(Some(c.id));
            u.a.project.tracks[ti].clips.push(c);
        }
        ids.push(Some(u.text("a title", 0, 20.0, 4.0)));
        for (n, k) in [ShapeKind::Arrow, ShapeKind::Rectangle, ShapeKind::Highlight, ShapeKind::Spotlight, ShapeKind::Blur].iter().enumerate() {
            let c = u.a.project.make_clip(ClipContent::Shape(ShapeAnn::new(*k)), 30.0 + n as f64 * 5.0, 4.0);
            ids.push(Some(c.id));
            u.a.project.tracks[1].clips.push(c);
        }
        u.a.add_marker();
        let mut bad = std::collections::BTreeSet::new();
        let names = ["Media", "Library", "Annotate", "Transitions", "Behaviors", "Animations", "Effects", "Cursor", "Audio", "Narration"];
        for (ti, tab) in [LeftTab::Media, LeftTab::Library, LeftTab::Annotations, LeftTab::Transitions, LeftTab::Behaviors, LeftTab::Animations, LeftTab::Effects, LeftTab::Cursor, LeftTab::Audio, LeftTab::Narration].into_iter().enumerate() {
            for id in &ids {
                (u.a.left_tab, u.a.selected) = (tab, *id);
                u.wait(3);
                // everything in the list, also what is further down
                for _ in 0..12 {
                    for (panel, r) in [("left", u.a.tools_rect), ("right", egui::Rect::from_min_max(pos2(1140.0, 60.0), pos2(1440.0, 560.0)))] {
                        for (s, t) in &u.seen {
                            if r.contains(t.left_center()) && t.right() > r.right() - 6.0 {
                                bad.insert(format!("{panel} {}: {s:?}", if panel == "left" { names[ti] } else { "Properties" }));
                            }
                        }
                    }
                    for at in [u.a.tools_rect.center(), pos2(1290.0, 300.0)] {
                        u.step(vec![Event::PointerMoved(at), Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -300.0), modifiers: NONE, source: egui::MouseWheelSource::Wheel, phase: egui::TouchPhase::Move }]);
                    }
                    u.wait(1);
                }
            }
        }
        assert!(bad.is_empty(), "cut off: {bad:#?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Beta findings: what a quick hand does.
    #[test]
    fn quick_hands() {
        let mut u = User::new();
        u.a.snapping = false;
        let id = u.text("one", 0, 1.0, 2.0);
        // grabbed, thrown and let go at once: it lands where it was let go
        let (a, b) = (u.tl(1.5, 0), u.tl(6.5, 0));
        let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: NONE };
        u.mv(a);
        u.step(vec![press(a, true)]);
        u.mv(a + (b - a) * 0.2);
        u.step(vec![Event::PointerMoved(b), press(b, false)]);
        u.t += 0.6;
        u.wait(2);
        let s = u.a.project.clip(id).unwrap().start;
        assert!((s - 6.0).abs() < 0.05, "landed at {s}");
        // Backspace and Esc in one go while searching: the clip stays
        u.a.left_tab = LeftTab::Transitions;
        u.wait(3);
        u.a.selected = Some(id);
        let at = u.seen.iter().find(|x| x.0.starts_with("Search")).expect("a search box").1.center();
        u.click(at);
        u.type_text("wip");
        assert_eq!(u.a.trans_search, "wip");
        let key = |key| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: NONE };
        u.step(vec![key(Key::Backspace), key(Key::Escape)]);
        u.wait(2);
        assert!(u.a.project.clip(id).is_some(), "deleted the clip");
        // Esc closes a menu
        let f = u.find("File");
        u.click(f);
        u.wait(2);
        assert!(u.sees("Open project"));
        u.key(Key::Escape, NONE);
        u.wait(3);
        assert!(!u.sees("Open project"));
        assert_eq!(u.a.selected, Some(id), "and does nothing else");
    }

    /// Numbers in Properties: a double-click means the whole number, Esc
    /// leaves the old one.
    #[test]
    fn typing_numbers() {
        let mut u = User::new();
        let id = u.text("one", 0, 1.0, 4.0);
        u.a.selected = Some(id);
        u.wait(3);
        let at = u.beside("Start");
        u.mv(at);
        for down in [true, false, true, false] {
            u.button(PointerButton::Primary, down);
        }
        u.wait(2);
        u.type_text("2.5");
        u.key(Key::Enter, NONE);
        u.wait(2);
        assert!((u.a.project.clip(id).unwrap().start - 2.5).abs() < 1e-6, "{}", u.a.project.clip(id).unwrap().start);
        let at = u.beside("Start");
        u.click(at);
        u.type_text("7");
        u.key(Key::Escape, NONE);
        u.wait(2);
        assert!((u.a.project.clip(id).unwrap().start - 2.5).abs() < 1e-6);
        assert_eq!(u.a.selected, Some(id));
    }

    /// A track gets its name: the menu stays open while it's typed.
    #[test]
    fn naming_a_track() {
        let mut u = User::new();
        let at = u.find("Track 1");
        u.mv(at);
        for down in [true, false] {
            u.button(PointerButton::Secondary, down);
        }
        u.wait(3);
        assert!(u.sees("Rename"));
        u.key(Key::A, CTRL);
        u.type_text("Voice over");
        u.wait(2);
        assert!(u.sees("Rename"));
        u.key(Key::Enter, NONE);
        u.wait(3);
        assert_eq!(u.a.project.tracks[0].name, "Voice over");
        assert!(u.a.playing.is_none());
    }

    /// A range that was cut out can be pasted, everything in its place and
    /// belonging together again.
    #[test]
    fn a_cut_range_can_be_pasted() {
        let mut u = User::new();
        let a = u.text("low", 0, 0.0, 10.0);
        let b = u.text("high", 1, 3.0, 2.0);
        for id in [a, b] {
            u.a.project.clip_mut(id).unwrap().link = 77;
        }
        u.a.range = Some((2.0, 6.0));
        let ctx = u.ctx.clone();
        u.a.cut(&ctx);
        assert!((u.a.project.duration() - 6.0).abs() < 1e-6);
        u.a.playhead = 20.0;
        u.a.paste();
        let mut new: Vec<_> = u.a.project.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.start >= 20.0 - 1e-6).cloned().collect();
        new.sort_by(|a, b| a.start.total_cmp(&b.start));
        assert_eq!(new.iter().map(|c| (c.start.round(), c.duration.round())).collect::<Vec<_>>(), vec![(20.0, 4.0), (21.0, 2.0)]);
        assert!(new[0].link == new[1].link && new[0].link != 77 && new[0].link != 0);
        // each on the track it came from
        assert!(new.iter().zip([0, 1]).all(|(c, ti)| u.a.project.find_clip(c.id).unwrap().0 == ti));
    }

    /// A file that is in use isn't taken away without a word.
    #[test]
    fn removing_a_used_file_asks() {
        let mut u = User::new();
        u.a.project.media.push(MediaItem { id: 900, path: "/nowhere/holiday.mp4".into(), kind: MediaKind::Video, duration: 5.0, width: 320, height: 180, has_audio: false, cursor_log: None, cursor_layer: false });
        let c = u.a.project.make_clip(ClipContent::Media { media_id: 900 }, 0.0, 5.0);
        u.a.project.tracks[0].clips.push(c);
        u.a.remove_sure = Some(900);
        u.wait(3);
        assert!(u.sees("is used once on the timeline"));
        let b = u.find("Cancel");
        u.click(b);
        assert_eq!((u.a.project.media.len(), u.a.uses(900)), (1, 1));
        // Esc is Cancel too, and nothing behind the question can be deleted
        u.a.selected = Some(u.a.project.tracks[0].clips[0].id);
        u.a.remove_sure = Some(900);
        u.wait(3);
        u.key(Key::Delete, NONE);
        u.key(Key::Escape, NONE);
        u.wait(2);
        assert_eq!((u.a.remove_sure, u.a.uses(900), u.a.selected.is_some()), (None, 1, true));
        u.a.remove_sure = Some(900);
        u.wait(3);
        let b = u.find("Remove it and its clip");
        u.click(b);
        assert_eq!((u.a.project.media.len(), u.a.uses(900)), (0, 0));
    }

    /// Two clicks in a row on something that adds: one of it.
    #[test]
    fn a_double_click_adds_one() {
        let mut u = User::new();
        u.size.y = 1200.0;
        u.a.left_tab = LeftTab::Annotations;
        u.wait(4);
        let b = u.find("T   Text callout");
        u.mv(b);
        for _ in 0..2 {
            u.button(PointerButton::Primary, true);
            u.button(PointerButton::Primary, false);
        }
        u.wait(3);
        assert_eq!(u.a.project.tracks.iter().map(|t| t.clips.len()).sum::<usize>(), 1);
        // and what is said about it goes away again
        u.a.status = "Added".into();
        u.wait(2);
        u.a.status_was.1 = Instant::now().checked_sub(std::time::Duration::from_secs(20)).unwrap();
        u.wait(2);
        assert_eq!(u.a.status, "");
        u.a.status = "Working…".into();
        u.wait(2);
        u.a.status_was.1 = Instant::now().checked_sub(std::time::Duration::from_secs(20)).unwrap();
        u.wait(2);
        assert_eq!(u.a.status, "Working…");
    }

    /// What was recorded together is split together, also with nothing
    /// selected; it gets faster together, and smart focus's zooms with it.
    #[test]
    fn a_recording_stays_together() {
        let mut u = User::new();
        for (id, kind, log) in [(900, MediaKind::Video, true), (901, MediaKind::Audio, false)] {
            u.a.project.media.push(MediaItem { id, path: format!("/nowhere/{id}").into(), kind, duration: 10.0, width: 320, height: 180, has_audio: true, cursor_log: log.then(|| "/nowhere/cursor.json".into()), cursor_layer: false });
            let mut c = u.a.project.make_clip(ClipContent::Media { media_id: id }, 0.0, 10.0);
            c.link = 77;
            u.a.project.tracks[(id - 900) as usize].clips.push(c);
        }
        u.a.selected = None;
        u.a.playhead = 4.0;
        u.wait(2);
        u.key(Key::S, NONE);
        let links = |u: &User| -> Vec<Vec<Id>> { u.a.project.tracks.iter().map(|t| t.clips.iter().map(|c| c.link).collect()).collect() };
        let l = links(&u);
        assert_eq!((l[0].len(), l[1].len()), (2, 2));
        assert!(l[0] == l[1] && l[0][0] != l[0][1], "{l:?}");
        // a zoom in the first piece, one in the second
        for t in [2.0, 6.0] {
            let id = u.a.project.new_id();
            u.a.project.zooms.push(crate::model::ZoomKey { id, time: t, ramp: 0.6, scale: 1.8, cx: 100.0, cy: 100.0, auto: true });
        }
        u.a.selected = Some(u.a.project.tracks[0].clips[0].id);
        u.a.left_tab = LeftTab::Audio;
        u.size.y = 1600.0;
        u.wait(4);
        let b = u.find("200%");
        u.click(b);
        u.wait(2);
        let at: Vec<(f64, f64)> = u.a.project.tracks.iter().take(2).flat_map(|t| &t.clips).map(|c| (c.start, c.speed)).collect();
        assert_eq!(at, [(0.0, 2.0), (2.0, 1.0), (0.0, 2.0), (2.0, 1.0)]);
        assert_eq!(u.a.project.zooms.iter().map(|z| z.time).collect::<Vec<_>>(), [1.0, 4.0]);
        // moved: the zooms of the piece that moves go along, the others stay
        let second = u.a.project.tracks[0].clips[1].id;
        assert!(u.a.project.move_linked(second, 7.0, 0));
        assert_eq!(u.a.project.zooms.iter().map(|z| z.time).collect::<Vec<_>>(), [1.0, 9.0]);
        // a new link never is one that is in use
        u.a.project.tracks[0].clips[0].link = 5000;
        u.a.project.next_id = 1;
        u.a.project.validate();
        assert!(u.a.project.next_id > 5000);
    }

    /// Undo while a frame is being frozen means: don't.
    #[test]
    fn freezing_can_be_called_off() {
        let mut u = User::new();
        let id = u.text("one", 0, 0.0, 3.0);
        let (_tx, rx) = channel();
        u.a.jobs.freeze = Some(crate::extras::Freeze { clips: vec![], main: id, t: 1.0, secs: 3.0, rx });
        u.wait(1);
        u.key(Key::Z, CTRL);
        assert!(u.a.jobs.freeze.is_none());
        assert!(u.a.project.clip(id).is_some(), "nothing else is undone");
    }
}
