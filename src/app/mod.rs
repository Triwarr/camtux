//! The editor's state, and what doesn't fit elsewhere. Each file in this folder has one
//! part of what `App` does.

mod dialogs;
mod edit;
mod exporting;
mod files;
mod frame;
mod hearing;
mod area;
mod guard;
mod presets;
pub mod settings;
mod queue;
mod import;
mod playback;
mod recording;
mod select;
pub use select::Fresh;
mod shortcuts;
mod toolbar;
#[cfg(test)]
mod settle_tests;
#[cfg(test)]
mod app_tests;
#[cfg(test)]
mod user_tests;

pub use exporting::*;
pub use files::*;
pub use recording::*;
pub use shortcuts::*;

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
    Zoom,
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

/// What goes on after macOS has asked its questions.
#[cfg(target_os = "macos")]
type Then = fn(&mut App);

#[derive(Clone, PartialEq)]
pub enum Pending {
    New,
    Open,
    OpenPath(PathBuf),
    /// Begin a new project from this template.
    Template(PathBuf),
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

/// What is remembered from one time to the next.
#[derive(Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    pub record: RecordSettings,
    pub narration_mic: Option<String>,
    pub narration_plays: bool,
    pub export: Option<ExportDialog>,
    /// People's own export settings, while a preset is on.
    pub export_own: Option<ExportDialog>,
    /// Don't offer to report that CamTux was cut off.
    pub never_report: bool,
    /// The "?" marks (None: not asked yet).
    pub tutorial: Option<bool>,
    /// What is spoken, for automatic captions ("fr"). None: Whisper finds out.
    #[serde(default)]
    pub caption_lang: Option<String>,
    /// Where the working files go (a folder "camtux" in it). None: where the
    /// system wants them.
    pub cache_dir: Option<PathBuf>,
    /// Where they were before (0.19.0 knew one of those).
    pub cache_left: Option<PathBuf>,
    /// All of them: emptied at the next start, and noted until they are.
    pub caches_left: Vec<PathBuf>,
    /// Seconds between autosaves; 0: as CamTux comes.
    pub autosave_secs: u64,
    /// Keys people chose (see `keymap`).
    pub keys: crate::keymap::Own,
}

impl Settings {
    /// The folders that working files were in before.
    pub fn folders_left(&self) -> Vec<PathBuf> {
        let mut v = self.caches_left.clone();
        v.extend(self.cache_left.clone().filter(|d| !v.contains(d)));
        v
    }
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

/// CamTux's own window, for the file windows it opens.
#[derive(Clone, Copy)]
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
    /// (see `select`)
    pub also: select::Also,
    pub selected_zoom: Option<Id>,
    pub playhead: f64,
    /// The instant playback started and where. Until picture and sound are
    /// ready (`gate`) that instant lies far ahead: the playhead stands still.
    pub playing: Option<(Instant, f64)>,
    gate: Option<(Arc<Gate>, Instant)>,
    /// Playing from where the playhead rests is made ready before it is asked for.
    ahead: Option<playback::Ahead>,
    /// Since when the picture has been standing still, and when the user last
    /// did something.
    still_since: Instant,
    active: Instant,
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
    area_rx: Option<Receiver<Result<area::Pictures, String>>>,
    area_pick: Option<area::Pick>,
    rec_presets: presets::Presets<RecordSettings>,
    rec_naming: Option<presets::Naming>,
    export_presets: presets::Presets<ExportDialog>,
    export_naming: Option<presets::Naming>,
    /// What was chosen for the last export, and when it began.
    last_export: Option<ExportDialog>,
    export_own: Option<ExportDialog>,
    /// As it was when the window was opened.
    export_was: Option<ExportDialog>,
    export_began: Option<Instant>,
    /// The text box of several lines (a double-click in it is about a word).
    pub long_text: Option<egui::Id>,
    /// A file command given while typing: done once what was typed counts.
    after_typing: Vec<&'static str>,
    /// Not before the next picture: the number that was typed is taken over
    /// while this one is drawn.
    typing_first: bool,
    /// The window is closed once more, for the same reason.
    close_again: Option<Instant>,
    /// (That picture was drawn.)
    close_drawn: bool,
    /// How long and how large the other projects are that are to be exported,
    /// too.
    others: HashMap<PathBuf, (f64, Project)>,
    /// The Mac's own menu keys are off: one is being chosen.
    #[cfg(target_os = "macos")]
    menu_quiet: bool,
    /// Put the keyboard in this clip's text box.
    pub type_into: Option<Id>,
    window: Option<Parent>,
    /// The clip that Properties was last drawn for.
    props_of: Option<Id>,
    /// The project's file: the sign that it is open here, what it was like
    /// when it was read, and what there is to ask about it.
    mine: Option<guard::Mine>,
    disk: Option<guard::Stamp>,
    clash: Option<guard::Clash>,
    /// Saved looks for texts, and the name one is being saved under.
    pub styles: crate::styles::Styles,
    pub style_name: Option<String>,
    pub template_save: Option<crate::templates::SaveAs>,
    /// Which videos have a log of shortcuts.
    pub keys_known: HashMap<PathBuf, bool>,
    /// How keys are shown: also Enter and the arrows, and for how long.
    pub keys_all: bool,
    pub keys_secs: f64,
    /// The tall picture in the export window: what it shows, and the picture.
    pub(crate) tall_shot: exporting::TallShot,
    quit_export: bool,
    /// Where the picture is on the screen.
    pub canvas_rect: Option<egui::Rect>,
    /// The recording's files, being read.
    rec_done: Option<Receiver<Arrived>>,
    /// Stopped (true) or cancelled before it had really begun.
    rec_after: Option<bool>,
    /// The recorders are to be started then, during the countdown.
    rec_at: Option<Instant>,
    /// They run, and wait for the end of it.
    rec_ready: Option<Box<record::Recording>>,
    /// One that was called off: its files are being deleted.
    rec_gone: Option<Receiver<()>>,
    /// The frame and the timer on the screen. (Some(None): there is nothing
    /// to show this time.)
    marks: Option<Option<crate::marks::Marks>>,
    /// When CamTux's own window was gone from the screen.
    rec_clear: Option<Receiver<Option<Instant>>>,
    /// The last picture has been taken: CamTux may be seen again.
    rec_off: Option<Receiver<()>>,
    /// The recording was paused then, and CamTux isn't back yet.
    rec_paused: Option<Instant>,
    /// How often the recording window was opened.
    rec_opened: u32,
    /// This desktop doesn't minimise it.
    rec_stays: bool,
    /// The one window that is recorded instead of `rec_settings.region`.
    rec_window: Option<recording::OneWindow>,
    /// The windows there are, and when that was looked up.
    windows: (Vec<crate::windows::Window>, Option<Instant>),
    /// How loud the microphone is, while the recording window is open.
    hearing: hearing::Hearing,
    rec_looked: Instant,
    /// What went wrong while it ran.
    rec_troubles: Vec<String>,
    /// The same of the recording that is on its way to the timeline.
    rec_report: Vec<String>,
    /// Which place a file that is being imported has among those chosen with
    /// it, and the places of those that are there.
    import_nth: Option<(u64, usize)>,
    media_order: std::collections::HashMap<Id, (u64, usize)>,
    hotkey_rx: Receiver<crate::system::Hot>,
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
    /// Small pictures along the clips.
    pub strips: crate::strips::Strips,
    /// The size of the video was chosen: the first clip doesn't change it.
    pub own_size: bool,
    /// What was right-clicked on the timeline, when that isn't a clip.
    pub tl_menu: Option<(usize, f64)>,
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
    pub effect_tex: HashMap<&'static str, egui::TextureHandle>,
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
    /// (see `Settings`)
    pub caption_lang: Option<String>,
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
    /// The settings, and which page of them.
    pub settings: Option<settings::Page>,
    choosing: Option<settings::Choosing>,
    cache_size: settings::CacheSize,
    pub cache_dir: Option<PathBuf>,
    caches_left: Vec<PathBuf>,
    pub autosave_every: u64,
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
    /// Exports that wait for their turn, and those before the one that runs.
    queue: std::collections::VecDeque<queue::Order>,
    exported: Vec<queue::Done>,
    /// The graphics card's encoder, once that is known (None in it: none).
    card: Option<Option<&'static str>>,
    card_rx: Option<Receiver<Option<&'static str>>>,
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
            also: Default::default(),
            selected_zoom: None,
            playhead: 0.0,
            playing: None,
            gate: None,
            ahead: None,
            still_since: Instant::now(),
            active: Instant::now(),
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
            area_pick: None,
            rec_presets: presets::Presets::load(),
            rec_naming: None,
            export_presets: presets::Presets::load(),
            export_naming: None,
            last_export: Settings::load().export,
            export_own: Settings::load().export_own,
            export_was: None,
            export_began: None,
            after_typing: vec![],
            typing_first: false,
            close_again: None,
            close_drawn: false,
            others: HashMap::new(),
            #[cfg(target_os = "macos")]
            menu_quiet: false,
            type_into: None,
            window: Parent::of(cc),
            props_of: None,
            mine: None,
            disk: None,
            clash: None,
            styles: crate::styles::Styles::load(),
            style_name: None,
            template_save: None,
            keys_known: HashMap::new(),
            keys_all: false,
            keys_secs: 1.5,
            tall_shot: Default::default(),
            quit_export: false,
            canvas_rect: None,
            rec_done: None,
            rec_after: None,
            rec_at: None,
            rec_ready: None,
            rec_gone: None,
            marks: None,
            rec_window: None,
            rec_clear: None,
            rec_stays: false,
            rec_off: None,
            rec_paused: None,
            rec_opened: 0,
            windows: Default::default(),
            hearing: Default::default(),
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
            strips: Default::default(),
            own_size: false,
            tl_menu: None,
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
            effect_tex: Default::default(),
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
            caption_lang: Settings::load().caption_lang,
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
            settings: None,
            choosing: None,
            cache_size: Default::default(),
            cache_dir: Settings::load().cache_dir,
            caches_left: Settings::load().folders_left(),
            autosave_every: Settings::load().autosave_secs,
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
            queue: Default::default(),
            exported: vec![],
            card: None,
            card_rx: None,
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
            r.device.on_uncaptured_error(Arc::new(|e: eframe::wgpu::Error| crate::log::refused(e.to_string())));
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
}

pub fn fmt_time(t: f64) -> String {
    let t = t.max(0.0);
    let h = (t / 3600.0) as u64;
    let m = ((t % 3600.0) / 60.0) as u64;
    let s = t % 60.0;
    if h > 0 { format!("{h}:{m:02}:{s:05.2}") } else { format!("{m:02}:{s:05.2}") }
}

/// Run a background job so that it always produces a result: if `job`
/// panics, `fallback` answers instead. Import jobs rely on this: the import
/// count and the recording guard only settle when a result arrives.
pub(crate) fn settle<T>(job: impl FnOnce() -> T, fallback: impl FnOnce() -> T) -> T {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)).unwrap_or_else(|_| fallback())
}

/// Tests that build an `App` (it takes the autosave session and looks for
/// orphans) run one at a time with the autosave tests.
#[cfg(test)]
pub(crate) static APP_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
