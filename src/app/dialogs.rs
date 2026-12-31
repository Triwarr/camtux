//! Questions, messages and settings windows.

use super::*;

impl App {
    /// A question or message is open.
    pub fn asking(&self) -> bool {
        self.clash.is_some() || self.ask_tutorial || self.cut_off || self.pack_job.is_some() || self.unpack_ask.is_some() || self.pending.is_some() || self.recover.is_some() || self.error.is_some() || self.quit_export || self.remove_sure.is_some() || !self.leftovers.is_empty()
    }

    /// Show a message, below the one that is already there.
    pub fn add_error(&mut self, e: String) {
        self.error = Some(match self.error.take() {
            Some(old) if old.contains(&e) => old,
            Some(old) => format!("{old}\n\n{e}"),
            None => e,
        });
    }

    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        self.scopes_window(ctx);
        self.help_windows(ctx);
        self.pack_windows(ctx);
        self.template_window(ctx);
        self.clash_window(ctx);
        self.try_area(ctx);
        self.area_windows(ctx);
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
                    Pending::New | Pending::Template(_) => "starting a new one".into(),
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
        // (a message comes first: it would lie behind this)
        if self.rec_dialog && self.error.is_none() {
            let mut open = true;
            // (in the middle each time, and as large as it has to be)
            egui::Window::new("New recording").id(egui::Id::unique(("new recording", self.rec_opened))).open(&mut open).collapsible(false).resizable(false).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
                let room = (ctx.content_rect().height() - 160.0).max(160.0);
                let r = egui::ScrollArea::vertical().max_height(room).min_scrolled_height(room).show(ui, |ui| {
                    self.help_mark(ui, "2-record/screen");
                    self.record_dialog_ui(ui)
                });
                ui.set_max_width(r.content_size.x);
                self.record_button(ui);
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
                        if self.status == super::recording::WINDOW_MOVED {
                            ui.label(RichText::new(&self.status).color(Color32::WHITE));
                        }
                        // (as long as it says something, nothing is lost)
                        if left > 0 {
                            ui.label(RichText::new(left.to_string()).size(120.0).color(Color32::WHITE));
                        } else {
                            ui.add_space(40.0);
                            ui.add(egui::Spinner::new().size(64.0).color(Color32::WHITE));
                            ui.add_space(40.0);
                        }
                        ui.label(RichText::new(if left > 0 { "Begin a moment after this is gone.  Esc cancels" } else { "Nearly there: wait a moment…" }).color(Color32::WHITE));
                    });
                });
            });
        }
        // export settings
        if self.export_dialog.is_some() {
            let mut open = true;
            let mut go = false;
            let gone: Vec<String> = self.project.media.iter().filter(|m| self.missing.contains(&m.id) && self.project.tracks.iter().flat_map(|t| &t.clips).any(|c| c.media_id() == Some(m.id))).map(|m| m.path.display().to_string()).collect();
            let room = ctx.content_rect();
            let top = egui::pos2(room.center().x, (room.center().y - 330.0).max(room.top() + 8.0));
            egui::Window::new("Export").open(&mut open).collapsible(false).resizable(false).pivot(egui::Align2::CENTER_TOP).default_pos(top).show(ctx, |ui| {
                // (the same size for every kind: the buttons stay put)
                ui.set_min_size(egui::vec2(430.0, 270.0));
                ui.set_max_width(430.0);
                let most = (room.height() - 130.0).max(200.0);
                egui::ScrollArea::vertical().max_height(most).min_scrolled_height(most).show(ui, |ui| {
                self.help_mark(ui, "7-export-save/export");
                let (pw, ph) = (self.project.width as f32, self.project.height as f32);
                let slot = self.project.slot().is_some();
                let picture = self.project.tracks.iter().flat_map(|t| &t.clips).any(|c| self.has_picture(c));
                self.export_presets_ui(ui, picture);
                ui.separator();
                self.made_for_ui(ui);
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
                    0 if d.fit_mb > 0 => {}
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
                let (video, mp4) = (d.kind <= 2, d.kind == 0);
                if video {
                    self.upright_ui(ui);
                }
                if mp4 {
                    self.fit_ui(ui);
                }
                let d = self.export_dialog.as_mut().unwrap();
                let (pw, ph) = if d.upright { (1080.0, 1920.0) } else { (pw, ph) };
                if d.kind <= 2 && !(d.kind == 0 && d.fit_mb > 0) {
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
                        let mut part = false;
                        for (f, l) in sizes {
                            if ui.selectable_label(*scale == *f && (d.kind == 2 || d.short.is_none()), *l).clicked() {
                                *scale = *f;
                                part = true;
                            }
                        }
                        if part {
                            d.short = None;
                        }
                        if d.kind != 2 {
                            // (for every project the same, so good for a preset)
                            let name = |s: Option<u32>| s.map_or("other…".to_string(), |s| if s == 2160 { "4K".into() } else { format!("{s}p") });
                            let r = egui::ComboBox::from_id_salt("short").width(74.0).selected_text(name(d.short)).show_ui(ui, |ui| {
                                for s in [2160, 1440, 1080, 720, 480, 360] {
                                    ui.selectable_value(&mut d.short, Some(s), name(Some(s)));
                                }
                            });
                            r.response.on_hover_text("The same height whatever size your project has. Handy in a preset.");
                        }
                        let scale = &d.size(&Project { width: pw as u32, height: ph as u32, ..Default::default() });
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
                let h264 = self.export_dialog.as_ref().is_some_and(|d| d.kind == 0 && d.fit_mb == 0);
                if h264 {
                    self.engine_ui(ui);
                }
                ui.separator();
                self.what_ui(ui);
                if slot {
                    ui.add_space(4.0);
                    ui.label(RichText::new("⚠ \"Your video goes here\" is still on the timeline: it would be in the export.").color(REC_RED));
                }
                if !gone.is_empty() {
                    ui.add_space(4.0);
                    ui.label(RichText::new(format!("⚠ These files can't be found, so they will be missing from the export:\n{}", gone.join("\n"))).color(REC_RED));
                    ui.label(RichText::new("Right-click them in Media › Locate… to point CamTux to them.").weak().small());
                }
                });
                ui.add_space(6.0);
                let d = self.export_dialog.as_ref();
                let many = d.is_some_and(|d| d.by_markers || !d.others.is_empty());
                let text = match (many, self.exporting()) {
                    (false, false) => "Choose file and export…",
                    (true, false) => "Choose folder and export…",
                    (false, true) => "Choose file and add to the queue…",
                    (true, true) => "Choose folder and add to the queue…",
                };
                if ui.add(theme::primary(text)).clicked() {
                    go = true;
                }
            });
            if go {
                self.start_export();
            } else if !open {
                self.close_export();
            }
        }
        self.settings_window(ctx);
        self.exports_window(ctx);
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
                        self.queue.clear();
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
                    for (w, h, n) in [(1920, 1080, "1080p"), (1280, 720, "720p"), (2560, 1440, "1440p"), (3840, 2160, "4K"), (1080, 1920, "Vertical 9:16 (TikTok, Shorts)"), (1080, 1080, "Square 1:1")] {
                        if ui.selectable_label(p.width == w && p.height == h, n).clicked() {
                            // (also when it has that size: it was chosen)
                            self.own_size = true;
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
                if (nw, nh) != (p.width, p.height) {
                    self.own_size = true;
                    p.resize_canvas(nw, nh);
                }
            });
            if !open {
                self.project_dialog = false;
            }
        }
    }
}
