//! Main application: state, menus, toolbar, dialogs and the frame loop.

use crate::export::{self, AudioPreview, ExportJob, ExportKind};
use crate::media;
use crate::model::*;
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
    pub role: Role,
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
}

pub enum RecState {
    Idle,
    Countdown(Instant),
    Starting,
    Recording(Box<Recording>),
    Stopping,
}

pub struct ExportDialog {
    pub kind: usize, // index into EXPORT_KINDS
    pub crf: u32,
    pub kbps: u32,
    pub gif_fps: u32,
    pub scale: f32,
    pub only_range: bool,
    pub normalize: bool,
    pub lufs: f32,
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

#[derive(Clone, PartialEq)]
pub enum Pending {
    New,
    Open,
    OpenPath(PathBuf),
    Quit,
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
    pub playing: Option<(Instant, f64)>,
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
    /// The window title as last set.
    title: String,

    pub export_dialog: Option<ExportDialog>,
    pub export_job: Option<ExportJob>,
    pub project_dialog: bool,
    pub error: Option<String>,
    pub status: String,
    pending: Option<Pending>,
    allow_close: bool,
    ipc_rx: Receiver<String>,
    pub jobs: crate::extras::Jobs,
    pub duck_db: f32,
    pub clipboard: Vec<Clip>,
    /// The media the copied clips use, so a paste (in this project or
    /// another one) finds the same file by path, never by a stale id.
    pub clipboard_media: Vec<MediaItem>,
    pub snapping: bool,
    pub last_autosave: Instant,
    pub recents: Vec<PathBuf>,
    pub recover: Option<PathBuf>,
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
    pub fn new(cc: &eframe::CreationContext<'_>, open: Option<PathBuf>) -> Self {
        theme::apply(&cc.egui_ctx);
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
            narr_mic: None,
            narr_mute: true,
            emoji_index: None,
            emoji_group: 0,
            emoji_search: String::new(),
            emoji_tone: 0,
            emoji_tex: HashMap::new(),
            logo_tex: None,
            emoji_worker: None,
            emoji_pending: Default::default(),
            #[cfg(target_os = "linux")]
            dnd_rx,
            dnd_hover: None,
            tools_rect: egui::Rect::NOTHING,
            timeline_rect: egui::Rect::NOTHING,
            rec_settings: RecordSettings::default(),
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
            title: String::new(),
            export_dialog: None,
            export_job: None,
            project_dialog: false,
            error: None,
            status: String::new(),
            pending: None,
            allow_close: false,
            ipc_rx,
            jobs: Default::default(),
            duck_db: -14.0,
            clipboard: vec![],
            clipboard_media: vec![],
            snapping: true,
            last_autosave: Instant::now(),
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
        if let Some(p) = open {
            if media::MEDIA_EXTS.iter().any(|e| p.extension().map(|x| x.eq_ignore_ascii_case(e)).unwrap_or(false)) {
                app.import_paths(vec![p], true);
            } else {
                app.open_path(&p);
            }
        }
        app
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
                    let peaks = if m.has_audio { media::peaks(&m.path).ok() } else { None };
                    let path = m.path.clone();
                    ImportResult { media: Ok(m), path, thumb, peaks, place: None, generation, fresh: false }
                },
                // no thumbnail or waveform, but the item stays
                move || ImportResult { path: plain.path.clone(), media: Ok(plain), thumb: None, peaks: None, place: None, generation, fresh: false },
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
        match Project::load_with_notes(p) {
            Ok((proj, notes)) => {
                let missing: Vec<String> = proj
                    .media
                    .iter()
                    .filter(|m| !media::is_safe_media_path(&m.path))
                    .map(|m| m.path.display().to_string())
                    .collect();
                self.reset_with(proj, Some(p.to_path_buf()));
                self.remember_recent(p);
                let mut msg = notes.join("\n");
                if !missing.is_empty() {
                    if !msg.is_empty() {
                        msg.push_str("\n\n");
                    }
                    msg.push_str(&format!("Some media files are missing or not allowed (only local media files are used):\n{}", missing.join("\n")));
                }
                if !msg.is_empty() {
                    self.error = Some(msg);
                }
                self.status = format!("Opened {}", p.display());
            }
            Err(e) => self.error = Some(format!("Could not open project: {e}")),
        }
    }

    pub fn save(&mut self, save_as: bool) -> bool {
        let path = match (&self.path, save_as) {
            (Some(p), false) => Some(p.clone()),
            _ => rfd::FileDialog::new()
                .add_filter("CamTux project", &[PROJECT_EXT])
                .set_file_name(format!("untitled.{PROJECT_EXT}"))
                .save_file()
                .map(|p| if p.extension().is_none() { p.with_extension(PROJECT_EXT) } else { p }),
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
        !matches!(self.rec_state, RecState::Idle) || self.stop_rx.is_some() || self.rec_rx.is_some() || self.close_after_stop || !self.rec_imports.is_empty()
    }

    /// A question or message is open.
    pub fn asking(&self) -> bool {
        self.pending.is_some() || self.recover.is_some() || self.error.is_some()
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
                if let Some(p) = rfd::FileDialog::new().add_filter("CamTux project", &[PROJECT_EXT]).pick_file() {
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

    pub fn import_dialog(&mut self) {
        if let Some(files) = rfd::FileDialog::new()
            .add_filter("Media", media::MEDIA_EXTS)
            .add_filter("All files", &["*"])
            .pick_files()
        {
            self.import_paths(files, false);
        }
    }

    /// Files dropped on the window: a project opens; media goes to the Media
    /// bin, and onto the end of the timeline when dropped on the timeline.
    pub fn drop_files(&mut self, paths: Vec<PathBuf>, at: Option<egui::Pos2>) {
        let (proj, media): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| p.extension().map(|e| e == PROJECT_EXT).unwrap_or(false));
        if let Some(p) = proj.first() {
            // same unsaved-changes prompt as File › Open
            if self.dirty() {
                self.pending = Some(Pending::OpenPath(p.clone()));
            } else {
                self.open_path(p);
            }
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
        self.import_paths(media, on_timeline);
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

    pub fn import_paths(&mut self, paths: Vec<PathBuf>, add_to_timeline: bool) {
        for path in paths {
            // a file that's already in Media is reused, not imported twice
            let same = |m: &MediaItem| m.path == path || (std::fs::canonicalize(&m.path).ok().is_some() && std::fs::canonicalize(&m.path).ok() == std::fs::canonicalize(&path).ok());
            if let Some(id) = self.project.media.iter().find(|m| same(m)).map(|m| m.id) {
                if add_to_timeline {
                    let end = self.project.duration();
                    let ti = self.free_track_from(0, end, 0.1);
                    let tid = self.project.tracks[ti].id;
                    self.add_media_clip(id, Placement { track_id: tid, start: end, role: Role::Normal });
                } else {
                    self.status = format!("{} is already in Media", path.display());
                }
                continue;
            }
            let place = if add_to_timeline {
                let end = self.project.duration();
                let ti = self.free_track_from(0, end, 0.1);
                let tid = self.project.tracks[ti].id;
                Some(Placement { track_id: tid, start: self.project.duration(), role: Role::Normal })
            } else {
                None
            };
            self.import_one(path, place);
        }
    }

    pub fn import_one(&mut self, path: PathBuf, place: Option<Placement>) {
        // (see `settle`: every job sends exactly one result)
        let id = 0; // real id assigned when the result is merged
        let generation = self.generation;
        let tx = self.import_tx.clone();
        self.importing += 1;
        let _ = self.import_jobs.send(Box::new(move || {
            let failed = path.clone();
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
                    ImportResult { media: m, path, thumb: None, peaks: None, place, generation, fresh: true }
                },
                // a reader that crashed still answers, so the import count
                // and the recording guard settle (and the user hears of it)
                move || ImportResult { media: Err("CamTux couldn't read this file (its reader crashed)".into()), path: failed, thumb: None, peaks: None, place: None, generation, fresh: true },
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
                        self.project.media.push(m.clone());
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
                        self.add_media_clip(m.id, pl);
                    }
                }
                Err(e) => self.error = Some(format!("Could not import {}:\n{e}", r.path.display())),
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
            if !t.locked && t.fits(start, dur, None) {
                return i;
            }
            i += 1;
        }
    }

    pub fn add_annotation(&mut self, content: ClipContent) {
        let start = self.playhead;
        let ti = self.free_track_from(0, start, 5.0);
        // annotations go above existing content
        let top = self.project.tracks.iter().rposition(|t| !t.clips.is_empty()).map(|i| i + 1).unwrap_or(0);
        let ti = if ti < top { self.free_track_from(top, start, 5.0) } else { ti };
        let c = self.project.make_clip(content, start, 5.0);
        let id = c.id;
        self.project.place_clip(c, ti);
        self.selected = Some(id);
    }

    // ------------------------------------------------------------ editing

    pub fn split_at_playhead(&mut self) {
        let t = self.playhead;
        if let Some(id) = self.selected {
            self.project.split_clip(id, t);
        } else {
            let ids: Vec<Id> = self
                .project
                .tracks
                .iter()
                .filter(|tr| !tr.locked)
                .flat_map(|tr| tr.clips.iter())
                .filter(|c| c.active_at(t))
                .map(|c| c.id)
                .collect();
            for id in ids {
                self.project.split_clip(id, t);
            }
        }
    }

    pub fn delete_selection(&mut self) {
        if let Some((a, b)) = self.range {
            self.project.cut_range(a, b, false);
            self.range = None;
        } else if let Some(id) = self.selected.take() {
            self.project.remove_clip(id);
        }
    }

    pub fn ripple_cut_range(&mut self) {
        if let Some((a, b)) = self.range.take() {
            self.project.cut_range(a, b, true);
            self.playhead = a;
        }
    }

    pub fn duplicate_selected(&mut self) {
        let Some(id) = self.selected else { return };
        let Some((ti, ci)) = self.project.find_clip(id) else { return };
        let mut c = self.project.tracks[ti].clips[ci].clone();
        c.id = self.project.new_id();
        c.start = c.end();
        let nid = c.id;
        let ti = self.free_track_from(ti, c.start, c.duration);
        self.project.place_clip(c, ti);
        self.selected = Some(nid);
    }

    pub fn separate_audio(&mut self) {
        let Some(id) = self.selected else { return };
        let Some(c) = self.project.clip(id).cloned() else { return };
        let Some(m) = c.media_id().and_then(|mid| self.project.media(mid)) else { return };
        if !(m.has_audio && m.kind == MediaKind::Video) || c.mute_audio {
            return;
        }
        let mut a = c.clone();
        a.id = self.project.new_id();
        a.hide_video = true;
        a.trans_in = None;
        a.trans_out = None;
        let (ti, _) = self.project.find_clip(id).unwrap();
        let target = self.free_track_from(ti + 1, a.start, a.duration);
        self.project.place_clip(a, target);
        if let Some(v) = self.project.clip_mut(id) {
            v.mute_audio = true;
        }
    }

    pub fn remove_media(&mut self, id: Id) {
        for t in &mut self.project.tracks {
            t.clips.retain(|c| c.media_id() != Some(id));
        }
        self.project.media.retain(|m| m.id != id);
        self.thumbs.remove(&id);
        self.peaks.remove(&id);
        if self.selected.and_then(|s| self.project.clip(s)).is_none() {
            self.selected = None;
        }
    }

    pub fn undo(&mut self) {
        self.edit_base = None;
        if self.history.undo(&mut self.project) {
            self.frame_base = self.project.clone();
        }
    }
    pub fn redo(&mut self) {
        self.edit_base = None;
        if self.history.redo(&mut self.project) {
            self.frame_base = self.project.clone();
        }
    }

    // ------------------------------------------------------------ playback

    pub fn toggle_play(&mut self) {
        if self.playing.is_some() {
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
        let clock = Instant::now();
        self.audio.start(&self.project, self.playhead);
        self.preview.play(Arc::new(self.project.clone()), self.playhead, clock, self.preview_width);
        self.playing = Some((clock, self.playhead));
    }

    pub fn play_selection(&mut self) {
        if let Some((a, b)) = self.range {
            self.stop_playback();
            self.playhead = a;
            self.start_playback();
            self.play_until = Some(b);
        }
    }

    /// Find silent stretches in the selected clip (or every sound clip in the
    /// selected range) and ripple-cut them, in the background.
    pub fn remove_silences(&mut self) {
        // a selected clip limits the search to its time span, but every
        // audible clip there must be silent too, because the ripple cut
        // affects all tracks
        let span = self.selected.and_then(|id| self.project.clip(id)).map(|c| (c.start, c.end()));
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
            let v: Vec<(f64, f64)> = common
                .unwrap_or_default()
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
                self.status = format!("Removed {} silences ({:.1} s). Undo with Ctrl+Z.", v.len(), total);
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
        if self.playing.take().is_some() {
            self.audio.stop();
            self.preview.stop();
            self.last_sent = None;
        }
    }

    pub fn seek(&mut self, t: f64) {
        let t = t.max(0.0);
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
        if let Some((clock, t0)) = self.playing {
            self.playhead = t0 + clock.elapsed().as_secs_f64();
            let end = self.play_until.unwrap_or(self.project.duration()).min(self.project.duration());
            if self.playhead >= end {
                self.playhead = end;
                self.stop_playback();
            }
        }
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
                self.preview.still(p, self.playhead, self.preview_width);
                self.last_sent = Some((sent, self.playhead, self.preview_width, editing_zoom));
            }
        } else if self.project != self.frame_base {
            // edits during playback: restart from the current position
            let t = self.playhead;
            self.seek(t);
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
        self.want_devices = true;
        self.rec_dialog = true;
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
                self.error = Some("ffmpeg and ffprobe were not found. CamTux uses them for all decoding and encoding.\n\nOn CachyOS/Arch: sudo pacman -S ffmpeg".into());
            }
        }
    }

    pub fn begin_recording(&mut self) {
        // not while a question about this project is open (its answer may
        // quit or replace the project)
        if self.pending.is_some() || self.recover.is_some() {
            self.status = "Answer the open question before recording.".into();
            return;
        }
        self.rec_dialog = false;
        self.stop_playback();
        self.rec_state = if self.rec_settings.countdown > 0 {
            RecState::Countdown(Instant::now() + std::time::Duration::from_secs(self.rec_settings.countdown as u64))
        } else {
            self.launch_recorder();
            RecState::Starting
        };
    }

    fn launch_recorder(&mut self) {
        let (tx, rx) = channel();
        let s = self.rec_settings.clone();
        std::thread::spawn(move || {
            let _ = tx.send(record::start(&s).map_err(|e| format!("{e:#}")));
        });
        self.rec_rx = Some(rx);
    }

    pub fn stop_recording(&mut self) {
        if let RecState::Recording(_) = &self.rec_state {
            let RecState::Recording(r) = std::mem::replace(&mut self.rec_state, RecState::Stopping) else { unreachable!() };
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let _ = tx.send(r.stop());
            });
            self.stop_rx = Some(rx);
            // back at once: it shows that the recording is being finished
            self.restore_window = !self.close_after_stop;
        } else if let RecState::Countdown(_) = self.rec_state {
            self.rec_state = RecState::Idle;
        }
    }

    pub fn toggle_recording(&mut self) {
        match self.rec_state {
            RecState::Idle => self.begin_recording(),
            RecState::Countdown(_) | RecState::Recording(_) => self.stop_recording(),
            _ => {}
        }
    }

    fn poll_recording(&mut self, ctx: &egui::Context) {
        while let Ok(cmd) = self.ipc_rx.try_recv() {
            match cmd.as_str() {
                "toggle" => self.toggle_recording(),
                "stop" => self.stop_recording(),
                "start" => {
                    if matches!(self.rec_state, RecState::Idle) {
                        self.begin_recording()
                    }
                }
                _ => {}
            }
        }
        if std::mem::take(&mut self.restore_window) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        if let RecState::Countdown(until) = self.rec_state {
            if Instant::now() >= until {
                self.launch_recorder();
                self.rec_state = RecState::Starting;
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        if let Some(rx) = &self.rec_rx
            && let Ok(r) = rx.try_recv() {
                self.rec_rx = None;
                match r {
                    Ok(rec) if self.close_after_stop => {
                        self.rec_state = RecState::Recording(Box::new(rec));
                        self.stop_recording();
                    }
                    Ok(rec) => {
                        if !rec.warnings.is_empty() {
                            self.status = rec.warnings.join(" ");
                        }
                        self.rec_state = RecState::Recording(Box::new(rec));
                        if self.rec_settings.minimize {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }
                    }
                    Err(e) => {
                        self.rec_state = RecState::Idle;
                        self.error = Some(format!("Recording could not start:\n{e}"));
                    }
                }
            }
        if let Some(rx) = &self.stop_rx
            && let Ok(files) = rx.try_recv() {
                self.stop_rx = None;
                self.rec_state = RecState::Idle;
                self.import_recording(files);
            }
        if matches!(self.rec_state, RecState::Recording(_) | RecState::Starting) {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        if matches!(self.rec_state, RecState::Stopping) || self.importing > 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        // a recording has the processor to itself
        crate::proxy::hold(!matches!(self.rec_state, RecState::Idle));
        if crate::proxy::status().0 > 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
    }

    /// What the canvas says while a recording that has just ended is on its
    /// way to the timeline.
    pub fn finishing(&self) -> Option<&'static str> {
        if matches!(self.rec_state, RecState::Stopping) {
            Some("Finishing the recording…")
        } else if !self.rec_imports.is_empty() {
            Some("Adding the recording to the timeline…")
        } else {
            None
        }
    }

    fn import_recording(&mut self, f: RecordedFiles) {
        let start = self.project.duration();
        let offsets = f.offsets.clone();
        let place = |app: &mut App, path: Option<PathBuf>, name: &str, role: Role| {
            if let Some(p) = path {
                let ti = app.project.add_track();
                app.project.tracks[ti].name = name.to_string();
                let tid = app.project.tracks[ti].id;
                // sources started one after another: line them up in time
                let off = offsets.iter().find(|(q, _)| *q == p).map(|(_, o)| *o).unwrap_or(0.0);
                app.rec_imports.insert(p.clone());
                app.import_one(p, Some(Placement { track_id: tid, start: start + off, role }));
            }
        };
        let any = f.screen.is_some() || f.mic.is_some() || f.system.is_some() || f.webcam.is_some();
        // remove empty default tracks so the recording starts at the bottom
        if self.project.tracks.iter().all(|t| t.clips.is_empty()) {
            self.project.tracks.clear();
        }
        place(self, f.screen, "Screen", Role::Normal);
        place(self, f.webcam, "Camera", Role::Webcam);
        place(self, f.mic, "Microphone", Role::Normal);
        place(self, f.system, "System audio", Role::Normal);
        if self.project.tracks.is_empty() {
            self.project.add_track();
        }
        if any {
            self.status = format!("Recording saved in {}", f.dir.display());
        } else {
            self.error = Some(format!("The recording produced no usable files ({}).", f.dir.display()));
        }
    }

    // ------------------------------------------------------------ export

    pub fn start_export(&mut self) {
        let Some(d) = &self.export_dialog else { return };
        let loud = if d.normalize && d.kind != 2 { Some(d.lufs) } else { None };
        let kind = d.kind();
        let (ext, label) = (kind.ext(), kind.label());
        let scale = if kind == (ExportKind::Gif { fps: d.gif_fps }) { d.scale.min(0.5) } else { d.scale };
        let range = if d.only_range { self.range } else { None };
        let base = self
            .path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "export".into());
        let Some(out) = rfd::FileDialog::new()
            .add_filter(label, &[ext])
            .set_file_name(format!("{base}.{ext}"))
            .save_file()
        else {
            return;
        };
        let out = if out.extension().is_none() { out.with_extension(ext) } else { out };
        self.export_dialog = None;
        self.stop_playback();
        self.export_job = Some(export::start_export(self.project.clone(), out, kind, range, scale, loud));
    }

    // ------------------------------------------------------------ shortcuts

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        use egui::{Key, Modifiers};
        let mut actions: Vec<&str> = vec![];
        ctx.input_mut(|i| {
            // egui reports Ctrl+X as a clipboard Cut event, not a key press
            if i.events.iter().any(|e| matches!(e, egui::Event::Cut)) {
                actions.push("ripple");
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
            sc(cs, Key::S, "saveas");
            sc(ctrl, Key::S, "save");
            sc(ctrl, Key::O, "open");
            sc(ctrl, Key::N, "new");
            sc(ctrl, Key::I, "import");
            sc(ctrl, Key::E, "export");
            sc(ctrl, Key::R, "record");
            sc(ctrl, Key::D, "dup");
            sc(ctrl, Key::X, "ripple");
            sc(Modifiers::SHIFT, Key::Space, "playsel");
            sc(Modifiers::NONE, Key::Space, "play");
            sc(Modifiers::NONE, Key::S, "split");
            sc(Modifiers::NONE, Key::Delete, "delete");
            sc(Modifiers::NONE, Key::Backspace, "delete");
            sc(Modifiers::NONE, Key::Home, "home");
            sc(Modifiers::NONE, Key::End, "end");
            sc(Modifiers::NONE, Key::ArrowLeft, "left");
            sc(Modifiers::NONE, Key::ArrowRight, "right");
            sc(Modifiers::NONE, Key::Escape, "esc");
            sc(Modifiers::SHIFT, Key::Delete, "rippledel");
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
        if paste {
            self.paste();
        }
        for a in actions {
            let frame = 1.0 / self.project.fps as f64;
            match a {
                "undo" => self.undo(),
                "redo" => self.redo(),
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
                "record" => self.toggle_recording(),
                "dup" => self.duplicate_selected(),
                "ripple" => self.ripple_cut_range(),
                "play" => self.toggle_play(),
                "playsel" => self.play_selection(),
                "split" => self.split_at_playhead(),
                "delete" => self.delete_selection(),
                "home" => self.seek(0.0),
                "end" => self.seek(self.project.duration()),
                "left" => self.seek(self.playhead - frame),
                "right" => self.seek(self.playhead + frame),
                "rippledel" => {
                    if let Some(id) = self.selected.take() {
                        self.project.ripple_delete(id);
                    }
                }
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
                "esc" => {
                    self.selected = None;
                    self.range = None;
                    self.selected_zoom = None;
                }
                _ => {}
            }
        }
    }

    pub fn open_export_dialog(&mut self) {
        let audio_only = self.project.tracks.iter().flat_map(|t| &t.clips).all(|c| {
            c.media_id().and_then(|m| self.project.media(m)).map(|m| m.kind == MediaKind::Audio).unwrap_or(false)
        }) && self.project.duration() > 0.0;
        self.export_dialog = Some(ExportDialog {
            kind: if audio_only { EXPORT_MP3 } else { 0 },
            crf: 20,
            kbps: 192,
            gif_fps: 12,
            scale: 1.0,
            only_range: self.range.is_some(),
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
                let busy = self.recording_busy();
                if ui.add_enabled(!busy, egui::Button::new("New project        Ctrl+N")).clicked() {
                    self.request(Pending::New, &ctx);
                }
                if ui.add_enabled(!busy, egui::Button::new("Open project…      Ctrl+O")).clicked() {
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
                if ui.button("Save               Ctrl+S").clicked() {
                    self.save(false);
                }
                if ui.button("Save as…     Ctrl+Shift+S").clicked() {
                    self.save(true);
                }
                ui.separator();
                if ui.button("Import media…      Ctrl+I").clicked() {
                    self.import_dialog();
                }
                if ui.button("Project settings…").clicked() {
                    self.project_dialog = true;
                }
                ui.separator();
                if ui.button("Export…            Ctrl+E").clicked() {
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
                if ui.button("Quit").clicked() {
                    self.request(Pending::Quit, &ctx);
                }
            });
            ui.menu_button("Edit", |ui| {
                if ui.button("Undo               Ctrl+Z").clicked() {
                    self.undo();
                }
                if ui.button("Redo               Ctrl+Y").clicked() {
                    self.redo();
                }
                ui.separator();
                if ui.button("Split at playhead  S").clicked() {
                    self.split_at_playhead();
                }
                if ui.button("Delete             Del").clicked() {
                    self.delete_selection();
                }
                if ui.add_enabled(self.range.is_some(), egui::Button::new("Ripple-cut selection  Ctrl+X")).clicked() {
                    self.ripple_cut_range();
                }
                if ui.add_enabled(self.selected.is_some(), egui::Button::new("Duplicate          Ctrl+D")).clicked() {
                    self.duplicate_selected();
                }
                if ui.add_enabled(self.selected.is_some(), egui::Button::new("Separate video and audio")).clicked() {
                    self.separate_audio();
                }
                if ui.add_enabled(self.selected.is_some(), egui::Button::new("Copy               Ctrl+C")).clicked() {
                    let ctx = ui.ctx().clone();
                    self.copy_selected(&ctx);
                }
                if ui.add_enabled(!self.clipboard.is_empty(), egui::Button::new("Paste at playhead  Ctrl+V")).clicked() {
                    self.paste();
                }
                if ui.add_enabled(self.selected.is_some(), egui::Button::new("Ripple delete      Shift+Del")).clicked()
                    && let Some(id) = self.selected.take() {
                        self.project.ripple_delete(id);
                    }
                if ui.add_enabled(self.selected.is_some(), egui::Button::new("Freeze frame (3 s) F")).clicked() {
                    self.freeze_frame(3.0);
                }
                ui.separator();
                if ui.button("Add marker         M").clicked() {
                    self.add_marker();
                }
                ui.separator();
                if ui.button("Add track").clicked() {
                    self.project.add_track();
                }
            });
            ui.menu_button("Record", |ui| {
                if ui.button("New recording…     Ctrl+R").clicked() {
                    self.open_record_dialog();
                }
                ui.label(RichText::new("Tip: bind a desktop shortcut to\n`camtux --toggle-record` to start/stop\nfrom anywhere.").small().weak());
            });
            ui.menu_button("Help", |ui| {
                ui.label("CamTux — screen recorder & video editor");
                ui.label(RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION"))).weak());
                self.update_menu(ui);
                ui.separator();
                ui.label("Space play/pause · Shift+Space play selection\nJ/K/L back 5 s, stop, play · ←/→ frame step\nS split · Del delete · Shift+Del ripple delete\nCtrl+C/V copy/paste · Ctrl+D duplicate\nShift-drag the ruler or drag an empty lane to select\nCtrl+X ripple-cut the selection\nM marker · [ ] previous/next marker · F freeze frame\nCtrl+wheel zoom the timeline");
            });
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
            ui.label(RichText::new("CamTux").strong().size(15.0).color(theme::TEXT));
            ui.add_space(6.0);
            self.menu(ui);
            ui.add_space(8.0);
            match &self.rec_state {
                RecState::Idle => {
                    if ui.add(theme::record("⏺  Record".into())).on_hover_text("New recording (Ctrl+R)").clicked() {
                        self.open_record_dialog();
                    }
                }
                RecState::Countdown(_) | RecState::Starting => {
                    if ui.add(theme::record("Starting…  cancel".into())).clicked() {
                        self.stop_recording();
                    }
                }
                RecState::Recording(r) => {
                    let secs = r.started.elapsed().as_secs();
                    let blink = (r.started.elapsed().as_millis() / 500) % 2 == 0;
                    let txt = format!("{}  Stop  {:02}:{:02}", if blink { "⏺" } else { "  " }, secs / 60, secs % 60);
                    if ui.add(theme::record(txt)).clicked() {
                        self.stop_recording();
                    }
                }
                RecState::Stopping => {
                    ui.add_enabled(false, egui::Button::new("Finishing recording…"));
                }
            }
            ui.add_space(4.0);
            let tool = |ui: &mut egui::Ui, icon: &str, tip: &str| ui.add(egui::Button::new(RichText::new(icon).size(15.0)).frame(false).min_size(egui::vec2(32.0, 28.0))).on_hover_text(tip);
            if ui.add(egui::Button::new("⬆  Import")).clicked() {
                self.import_dialog();
            }
            ui.add_space(4.0);
            if tool(ui, "⟲", "Undo (Ctrl+Z)").clicked() {
                self.undo();
            }
            if tool(ui, "⟳", "Redo (Ctrl+Y)").clicked() {
                self.redo();
            }
            if tool(ui, "✂", "Split at playhead (S)").clicked() {
                self.split_at_playhead();
            }
            if tool(ui, "🗑", "Delete (Del)").clicked() {
                self.delete_selection();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().button_padding = egui::vec2(16.0, 6.0);
                if ui.add(theme::primary("Export  ⮕")).on_hover_text("Export video or audio (Ctrl+E)").clicked() {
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
                if n > 0 && self.importing == 0 {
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
        self.update_window(ctx);
        if let Some(file) = self.recover.clone() {
            egui::Window::new("Recover project?").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label("CamTux didn't close normally last time. Recover the unsaved work?");
                ui.horizontal(|ui| {
                    if ui.button("Recover").clicked() {
                        self.recover_now(&file);
                    }
                    if ui.button("Discard").clicked() {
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
                ui.label(e);
                if ui.button("OK").clicked() {
                    self.error = None;
                }
            });
        }
        // unsaved changes
        if let Some(p) = self.pending.clone() {
            egui::Window::new("Unsaved changes").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label("Save changes to this project first?");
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
            egui::Window::new("New recording").open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| {
                self.record_dialog_ui(ui);
            });
            if !open {
                self.rec_dialog = false;
            }
        }
        if let RecState::Countdown(until) = self.rec_state {
            let left = until.saturating_duration_since(Instant::now()).as_secs_f32().ceil() as u32;
            egui::Area::new(egui::Id::unique("countdown")).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                egui::Frame::new().fill(Color32::from_black_alpha(200)).corner_radius(24.0).inner_margin(40.0).show(ui, |ui| {
                    ui.label(RichText::new(left.max(1).to_string()).size(120.0).color(Color32::WHITE));
                    ui.label(RichText::new("Recording starts…  (Esc / click Stop to cancel)").color(Color32::WHITE));
                });
            });
        }
        // export settings
        if self.export_dialog.is_some() {
            let mut open = true;
            let mut go = false;
            let has_range = self.range.is_some();
            egui::Window::new("Export").open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| {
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
                        ui.add(egui::Slider::new(&mut d.crf, 14..=32).text("Quality (CRF, lower = better)"));
                        ui.label(RichText::new(if d.kind == 0 { "H.264 + AAC, plays everywhere." } else { "VP9 + Opus, for the web. Encodes slower." }).weak());
                    }
                    2 => {
                        ui.add(egui::Slider::new(&mut d.gif_fps, 5..=30).text("frames per second"));
                        ui.label(RichText::new("No sound; size is capped at 50% to keep files small.").weak());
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
                        for (f, l) in [(1.0, "100%"), (0.75, "75%"), (0.5, "50%"), (0.25, "25%")] {
                            ui.selectable_value(&mut d.scale, f, l);
                        }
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
                ui.add_enabled(has_range, egui::Checkbox::new(&mut d.only_range, "Only the selected range"));
                ui.add_space(6.0);
                if ui.add(egui::Button::new(RichText::new("Choose file and export…").strong())).clicked() {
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
        if let Some(job) = self.export_job.clone() {
            let done = job.result.lock().unwrap().clone();
            egui::Window::new("Exporting").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label(job.out.display().to_string());
                match &done {
                    None => {
                        ui.add(egui::ProgressBar::new(job.fraction()).show_percentage().desired_width(360.0));
                        if ui.button("Cancel").clicked() {
                            job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                    Some(Ok(p)) => {
                        ui.label(RichText::new("Export finished ✔").color(ACCENT));
                        ui.horizontal(|ui| {
                            if ui.button("Open folder").clicked()
                                && let Some(dir) = p.parent() {
                                    crate::proc::open(dir);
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
                        ui.label(RichText::new(e).color(REC_RED));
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
        // project settings
        if self.project_dialog {
            let mut open = true;
            egui::Window::new("Project settings").open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| {
                let p = &mut self.project;
                ui.horizontal_wrapped(|ui| {
                    for (w, h, n) in [(1920, 1080, "1080p"), (1280, 720, "720p"), (2560, 1440, "1440p"), (3840, 2160, "4K"), (1080, 1920, "Vertical"), (1080, 1080, "Square")] {
                        if ui.selectable_label(p.width == w && p.height == h, n).clicked() {
                            p.width = w;
                            p.height = h;
                        }
                    }
                });
                egui::Grid::new("ps").num_columns(2).show(ui, |ui| {
                    ui.label("Width");
                    ui.add(egui::DragValue::new(&mut p.width).range(16..=7680));
                    ui.end_row();
                    ui.label("Height");
                    ui.add(egui::DragValue::new(&mut p.height).range(16..=4320));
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
                p.width &= !1;
                p.height &= !1;
            });
            if !open {
                self.project_dialog = false;
            }
        }
    }

    fn record_dialog_ui(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.rec_settings;
        let wayland = record::is_wayland();
        egui::Grid::new("rec").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
            ui.label("Screen");
            ui.vertical(|ui| {
                ui.checkbox(&mut s.record_screen, "Record screen");
                ui.label(
                    RichText::new(if wayland {
                        "Wayland: your desktop will ask which screen or window to share."
                    } else if cfg!(windows) {
                        "Records the whole desktop (all screens) with the cursor."
                    } else {
                        "X11: records the whole desktop with the cursor."
                    })
                    .small()
                    .weak(),
                );
            });
            ui.end_row();
            if !wayland {
                ui.label("Area");
                ui.vertical(|ui| {
                    let mut custom = s.area.is_some();
                    ui.horizontal(|ui| {
                        if ui.radio(!custom, "Full screen").clicked() {
                            custom = false;
                        }
                        if ui.radio(custom, "Custom area").clicked() {
                            custom = true;
                        }
                    });
                    if custom {
                        let mut a = s.area.unwrap_or((0, 0, 1280, 720));
                        ui.horizontal(|ui| {
                            ui.add(egui::DragValue::new(&mut a.0).prefix("x "));
                            ui.add(egui::DragValue::new(&mut a.1).prefix("y "));
                            ui.add(egui::DragValue::new(&mut a.2).prefix("w ").range(16..=8000));
                            ui.add(egui::DragValue::new(&mut a.3).prefix("h ").range(16..=8000));
                        });
                        s.area = Some(a);
                    } else {
                        s.area = None;
                    }
                });
                ui.end_row();
            }
            ui.label("Frame rate");
            egui::ComboBox::from_id_salt("rfps").selected_text(format!("{} fps", s.fps)).show_ui(ui, |ui| {
                for f in [15, 24, 30, 60] {
                    ui.selectable_value(&mut s.fps, f, format!("{f} fps"));
                }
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
            ui.add(egui::Slider::new(&mut s.countdown, 0..=10).suffix(" s"));
            ui.end_row();
            ui.label("Window");
            ui.checkbox(&mut s.minimize, "Minimise CamTux while recording");
            ui.end_row();
            // (an editable cursor layer needs X11's cursor images)
            if cfg!(target_os = "linux") && !record::is_wayland() {
                ui.label("Cursor");
                ui.checkbox(&mut s.cursor_layer, "Editable cursor").on_hover_text("Record the cursor as its own layer so you can resize, hide or smooth it later in Cursor Effects.");
                ui.end_row();
            }
            ui.label("Save to");
            ui.horizontal(|ui| {
                ui.label(s.out_root.display().to_string());
                if ui.small_button("…").clicked()
                    && let Some(d) = rfd::FileDialog::new().set_directory(&s.out_root).pick_folder() {
                        s.out_root = d;
                    }
            });
            ui.end_row();
        });
        ui.add_space(8.0);
        ui.label(RichText::new("Stop with the red button, Ctrl+R, or a desktop shortcut running `camtux --toggle-record`.").small().weak());
        ui.add_space(4.0);
        if ui.add(egui::Button::new(RichText::new("●  Start recording").color(Color32::WHITE).strong()).fill(REC_RED)).clicked() {
            self.begin_recording();
        }
    }

    fn track_undo(&mut self, ctx: &egui::Context) {
        // one comparison per frame; clone only when something changed
        let changed = self.project != self.frame_base;
        if changed {
            self.edit_gen += 1;
            if self.edit_base.is_none() {
                self.edit_base = Some(self.frame_base.clone());
            }
        }
        let busy = ctx.input(|i| i.pointer.any_down()) || ctx.egui_wants_keyboard_input();
        if !busy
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
            // (the live position: `ui` doesn't run while the window is hidden)
            self.advance_playhead();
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
                    _ => {} // Starting/Stopping: handled when the worker reports back
                }
            } else if self.dirty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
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
        self.poll_lookups(&ctx);
        self.poll_imports(&ctx);
        self.poll_recording(&ctx);
        self.poll_silences();
        self.poll_jobs();
        self.autosave_tick();
        if self.jobs.busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        if self.sil_busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }

    fn on_exit(&mut self) {
        crate::proxy::shutdown();
        self.updater.stop();
        if let Some(r) = self.updater.handover() {
            self.preview.stop();
            crate::update::hand_over(r, self.path.as_deref());
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let title = format!(
            "{}{} — CamTux",
            if self.dirty() { "● " } else { "" },
            self.path.as_ref().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Untitled".into())
        );
        // only when it changes: every window command asks for another frame,
        // so sending it each time redraws the window without end
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }

        // files dropped from the desktop: X11 through egui, Wayland through
        // our own data-device listener
        let pointer = ctx.input(|i| i.pointer.latest_pos());
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| Some(f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty())).collect());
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
        let x11_hover = ctx.input(|i| !i.raw.hovered_files.is_empty());

        self.shortcuts(&ctx);

        let bar = |fill: Color32| egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(12, 0));
        egui::Panel::top("header").exact_size(50.0).frame(bar(theme::BG1).stroke(egui::Stroke::new(1.0, theme::LINE))).show(ui, |ui| {
            self.toolbar(ui);
        });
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
            .default_size(310.0)
            .min_size(170.0)
            .frame(egui::Frame::new().fill(theme::BG1).inner_margin(egui::Margin::symmetric(10, 8)).stroke(egui::Stroke::new(1.0, theme::LINE)))
            .show(ui, |ui| {
                self.timeline_ui(ui);
            });
        self.timeline_rect = tl.response.rect;
        egui::Panel::left("rail").resizable(false).exact_size(72.0).frame(egui::Frame::new().fill(theme::BG0).inner_margin(egui::Margin::symmetric(4, 10))).show(ui, |ui| {
            egui::ScrollArea::vertical().scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
                self.tool_rail(ui);
            });
        });
        let tools = egui::Panel::left("tools")
            .resizable(true)
            .default_size(290.0)
            .min_size(220.0)
            .frame(egui::Frame::new().fill(theme::BG1).inner_margin(egui::Margin::symmetric(14, 12)))
            .show(ui, |ui| {
                self.left_panel(ui);
            });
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
                egui::ScrollArea::vertical().show(ui, |ui| self.properties(ui));
            });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::BG0)).show(ui, |ui| {
            self.canvas_ui(ui);
        });

        self.dialogs(&ctx);
        self.track_undo(&ctx);
        self.update_preview(&ctx);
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
        let mut a = App::new(&cc, None);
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
        ctx.run_ui(input, |ui| {
            let c = ui.ctx().clone();
            a.logic(&c, &mut f);
            a.ui(ui, &mut f);
        })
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
