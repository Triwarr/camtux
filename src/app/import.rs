//! Media: importing, dropping files, putting them on the timeline, finding lost ones.

use super::*;

impl App {
    pub fn import_dialog(&mut self) {
        if let Some(files) = self.dialog("Import media")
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
    pub(super) fn paint_drop_zones(&self, ctx: &egui::Context, at: Option<egui::Pos2>) {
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

    pub(super) fn poll_imports(&mut self, ctx: &egui::Context) {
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

    /// An imported file (None: it couldn't be read) goes on the timeline,
    /// after the ones it was dropped with that come before it.
    pub(super) fn place_import(&mut self, id: Option<Id>, pl: Placement) {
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
        // like Camtasia: the first video in an empty project sets the canvas
        // size, unless it was chosen
        let empty = self.project.tracks.iter().all(|t| t.clips.is_empty());
        if empty && !self.own_size && m.kind == MediaKind::Video && m.width >= 16 && m.height >= 16 && pl.role == Role::Normal {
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
        if m.has_video() {
            self.project.end_zoom_at(c.start);
        }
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

    /// Look, now and then, whether the project's files are still there. (On a
    /// thread: a drive that went away can take seconds to say so.)
    pub(super) fn poll_missing(&mut self) {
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
        let Some(p) = self.dialog(&format!("Where is {name}?")).add_filter("Media", media::MEDIA_EXTS).pick_file() else { return };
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

    pub(super) fn relink(&mut self, id: Id, p: &Path) -> anyhow::Result<()> {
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
    pub(super) fn poll_lookups(&mut self, ctx: &egui::Context) {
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
}
