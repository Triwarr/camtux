//! Projects: opening, saving, recovering, and the questions about unsaved changes.

use super::*;
use crate::choose::Dialog;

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

/// Moved along with the project (another folder, another computer): files next
/// to it are found again.
pub(super) fn find_moved(proj: &mut Project, p: &Path) {
    for m in proj.media.iter_mut().filter(|m| !m.path.is_file()) {
        if let Some(f) = p.parent().and_then(|d| near(d, &m.path)) {
            if m.cursor_log.is_some() {
                m.cursor_log = f.parent().map(|d| d.join("cursor.json")).filter(|l| l.is_file());
            }
            m.path = f;
        }
    }
}

impl App {
    /// Files CamTux was started with: a project is opened; videos, pictures
    /// and sounds go on the timeline one after the other.
    pub(super) fn open_files(&mut self, files: Vec<PathBuf>) {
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

    pub fn reset_with(&mut self, p: Project, path: Option<PathBuf>) {
        self.stop_playback();
        self.generation += 1;
        self.edit_gen += 1;
        self.project = p;
        self.saved = self.project.clone();
        self.frame_base = self.project.clone();
        self.edit_base = None;
        self.history.clear();
        self.now_mine(path.as_deref());
        self.path = path;
        self.status.clear();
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
        self.forget_strips();
        self.own_size = false;
        self.peaks.clear();
        self.last_sent = None;
        // (the clipboard stays: paste finds its media by path)
        self.cursor_layer_cache.clear();
        self.keys_known.clear();
        self.style_name = None;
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
        let from = self.shown_from(&m);
        self.importing += 1;
        let _ = self.import_jobs.send(Box::new(move || {
            let plain = m.clone();
            let r = settle(
                move || {
                    let thumb = if m.has_video() {
                        media::grab_frame(&m.path, if m.kind == MediaKind::Video { (from + 0.5).min(m.duration * 0.9).max((m.duration * 0.1).min(1.0)) } else { 0.0 }, 192, 108).ok()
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
        if self.open_elsewhere(p) {
            self.clash = Some(guard::Clash::Open(p.to_path_buf()));
            return;
        }
        self.open_now(p);
    }

    pub(super) fn open_now(&mut self, p: &Path) {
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

    pub(super) fn open_path_inner(&mut self, p: &Path) {
        if crate::pack::is_packed(p) {
            self.open_packed(p);
            return;
        }
        match Project::load_with_notes(p) {
            Ok((mut proj, notes)) => {
                find_moved(&mut proj, p);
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
                let mut d = self.dialog("Save project").add_filter("CamTux project", &[PROJECT_EXT]);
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
        if !self.may_save(&path) {
            return false;
        }
        match self.project.save(&path) {
            Ok(()) => {
                self.now_mine(Some(&path));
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

    pub fn remember_settings(&self) {
        Settings { record: self.rec_settings.clone(), narration_mic: self.narr_mic.clone(), narration_plays: !self.narr_mute, export: self.last_export.clone(), export_own: self.export_own.clone(), never_report: self.never_report, tutorial: (!self.ask_tutorial).then_some(self.tutorial), caption_lang: self.caption_lang.clone(), cache_dir: self.cache_dir.clone(), cache_left: None, caches_left: self.caches_left.clone(), autosave_secs: self.autosave_every, keys: crate::keymap::chosen() }.save();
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
        if path.exists() && !crate::choose::ask(&format!("{} already exists.\n\nReplace it?", path.display()), self.window.as_ref()) {
            return None;
        }
        Some(path)
    }

    pub fn request(&mut self, what: Pending, ctx: &egui::Context) {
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

    pub(super) fn do_pending(&mut self, what: Pending, ctx: &egui::Context) {
        if !matches!(what, Pending::Quit) && self.recording_busy() {
            self.status = "Stop the recording before opening another project.".into();
            return;
        }
        match what {
            Pending::New => self.reset_with(Project::default(), None),
            Pending::OpenPath(p) => self.open_path(&p),
            Pending::Template(p) => self.new_from_template(&p),
            Pending::Open => {
                if let Some(p) = self.dialog("Open project").add_filter("CamTux project", &[PROJECT_EXT, "zip"]).pick_file() {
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
    pub fn dialog(&self, title: &str) -> Dialog {
        // (whatever happens to the dialog, or while it is open)
        self.autosave_now();
        self.plain_dialog(title)
    }

    pub fn plain_dialog(&self, title: &str) -> Dialog {
        Dialog::new(title, self.window)
    }

    /// The Recover button: load the orphaned autosave (not while a
    /// recording is running or being imported: that would lose the take).
    pub(super) fn recover_now(&mut self, file: &Path) {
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
}
