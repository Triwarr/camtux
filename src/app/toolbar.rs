//! The menus, the bar at the top, and the scopes.

use super::*;

impl App {
    // ------------------------------------------------------------ chrome

    pub(super) fn menu(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        ui.scope(|ui| {
            ui.style_mut().visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
            ui.style_mut().visuals.widgets.inactive.bg_stroke = egui::Stroke::NONE;
            ui.menu_button("File", |ui| {
                ui.set_min_width(230.0);
                let busy = self.recording_busy();
                if ui.add_enabled(!busy, egui::Button::new("New project").shortcut_text(crate::keymap::shown("new"))).clicked() {
                    self.request(Pending::New, &ctx);
                }
                if ui.add_enabled(!busy, egui::Button::new("Open project…").shortcut_text(crate::keymap::shown("open"))).clicked() {
                    self.request(Pending::Open, &ctx);
                }
                ui.add_enabled_ui(!busy, |ui| ui.menu_button("New from template", |ui| self.template_menu(ui, &ctx)));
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
                if ui.add(egui::Button::new("Save").shortcut_text(crate::keymap::shown("save"))).clicked() {
                    self.save(false);
                }
                if ui.add(egui::Button::new("Save as…").shortcut_text(crate::keymap::shown("saveas"))).clicked() {
                    self.save(true);
                }
                if ui.add_enabled(!busy, egui::Button::new("Save a copy with all media…")).on_hover_text("One file with the project and every video, sound and picture in it: as a backup, or to take to another computer").clicked() {
                    ui.close();
                    self.pack_dialog();
                }
                if ui.button("Save as template…").on_hover_text("Begin your next videos from this one: with its intro, logo, music and outro, and a place for the new recording").clicked() {
                    ui.close();
                    self.template_dialog();
                }
                ui.separator();
                if ui.add(egui::Button::new("Import media…").shortcut_text(crate::keymap::shown("import"))).clicked() {
                    self.import_dialog();
                }
                if ui.button("Project settings…").clicked() {
                    self.project_dialog = true;
                }
                if ui.button("Settings…").on_hover_text("Where files go, autosave, and the keyboard shortcuts").clicked() {
                    self.settings = Some(settings::Page::General);
                }
                ui.separator();
                if ui.add(egui::Button::new("Export…").shortcut_text(crate::keymap::shown("export"))).clicked() {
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
                if ui.add(egui::Button::new("Quit").shortcut_text(crate::keymap::shown("quit"))).clicked() {
                    self.request(Pending::Quit, &ctx);
                }
            });
            ui.menu_button("Edit", |ui| {
                ui.set_min_width(230.0);
                if ui.add(egui::Button::new("Undo").shortcut_text(crate::keymap::shown("undo"))).clicked() {
                    self.undo();
                }
                if ui.add(egui::Button::new("Redo").shortcut_text(crate::keymap::shown("redo"))).clicked() {
                    self.redo();
                }
                ui.separator();
                if ui.add(egui::Button::new("Split at playhead").shortcut_text(crate::keymap::shown("split"))).clicked() {
                    self.split_at_playhead();
                }
                if ui.add(egui::Button::new("Delete").shortcut_text(crate::keymap::shown("delete"))).clicked() {
                    self.delete_selection();
                }
                if ui.add_enabled(self.selected.is_some(), egui::Button::new("Duplicate").shortcut_text(crate::keymap::shown("dup"))).clicked() {
                    self.duplicate_selected();
                }
                if ui.add_enabled(self.several(), egui::Button::new("Group").shortcut_text(crate::keymap::shown("group"))).clicked() {
                    self.group_selection();
                }
                if ui.add_enabled(self.selected.is_some(), egui::Button::new("Ungroup").shortcut_text(crate::keymap::shown("ungroup"))).clicked() {
                    self.ungroup_selection();
                }
                if ui.add(egui::Button::new("Select everything").shortcut_text(crate::keymap::shown("all"))).clicked() {
                    self.select_everything();
                }
                if ui.add(egui::Button::new("Select what comes after").shortcut_text(crate::keymap::shown("after"))).on_hover_text("From the selected clip on, on its track. Drag one of them, and all move.").clicked() {
                    self.select_after(false);
                }
                if ui.add(egui::Button::new("…on all tracks").shortcut_text(crate::keymap::shown("after-all"))).on_hover_text("From the selected clip on, or from the playhead on if none is selected").clicked() {
                    self.select_after(true);
                }
                if ui.add_enabled(self.selected.is_some(), egui::Button::new("Separate video and audio")).clicked() {
                    self.separate_audio();
                }
                if ui.add_enabled(self.selected.is_some() || self.range.is_some(), egui::Button::new("Cut").shortcut_text(crate::keymap::shown("cut"))).on_hover_text("With a range selected: that part of every track, and what comes after closes up").clicked() {
                    let ctx = ui.ctx().clone();
                    self.cut(&ctx);
                }
                if ui.add_enabled(self.selected.is_some(), egui::Button::new("Copy").shortcut_text(crate::keymap::shown("copy"))).clicked() {
                    let ctx = ui.ctx().clone();
                    self.copy_selected(&ctx);
                }
                if ui.add_enabled(!self.clipboard.is_empty(), egui::Button::new("Paste at playhead").shortcut_text(crate::keymap::shown("paste"))).clicked() {
                    self.paste();
                }
                if ui.add_enabled(self.selected.is_some() || self.range.is_some(), egui::Button::new("Delete and close the gap").shortcut_text(crate::keymap::shown("rippledel"))).clicked() {
                    self.ripple_delete_selection();
                }
                if ui.add_enabled(self.project.duration() > 0.0, egui::Button::new("Freeze frame (3 s)").shortcut_text(crate::keymap::shown("freeze"))).clicked() {
                    self.freeze_frame(3.0);
                }
                ui.separator();
                if ui.add(egui::Button::new("Add marker").shortcut_text(crate::keymap::shown("marker"))).clicked() {
                    self.add_marker();
                }
                ui.separator();
                if ui.button("Add track").clicked() {
                    self.project.add_track();
                }
            });
            ui.menu_button("Record", |ui| {
                ui.set_min_width(200.0);
                if ui.add(egui::Button::new("New recording…").shortcut_text(crate::keymap::shown("record"))).clicked() {
                    self.open_record_dialog();
                }
                self.presets_menu(ui);
                if crate::system::hotkey_works() {
                    ui.label(RichText::new(format!("{} starts and stops\na recording in any program.", crate::system::keys(crate::system::HOTKEY))).small().weak());
                }
            });
            ui.menu_button("Help", |ui| self.help_menu(ui));
        });
    }

    pub(super) fn toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().button_padding = egui::vec2(12.0, 6.0);
            // brand mark: the app icon (64 px, so it stays sharp on HiDPI)
            let logo = self
                .logo_tex
                .get_or_insert_with(|| {
                    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icons/camtux-64.png")).unwrap_or_default();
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
                    if ui.add(theme::record("⏺  Record".into())).on_hover_text(crate::keymap::hint("New recording ({record})")).clicked() {
                        self.open_record_dialog();
                    }
                }
                RecState::Countdown(_) | RecState::Starting => {
                    if ui.add(theme::record("Starting…  cancel".into())).clicked() {
                        self.stop_recording();
                    }
                }
                RecState::Recording(r) => {
                    let (long, paused) = (r.shown_length(), r.paused());
                    let secs = long.as_secs();
                    let blink = paused || (long.as_millis() / 500) % 2 == 0;
                    let txt = format!("{}  Stop  {:02}:{:02}", if blink { "⏺" } else { "  " }, secs / 60, secs % 60);
                    let lost = r.lost.iter().map(|(s, at)| format!("⚠ {} lost at {at}", s.label())).collect::<Vec<_>>().join("   ");
                    if ui.add(theme::record(txt)).clicked() {
                        self.stop_recording();
                    } else {
                        let keys = if crate::system::pause_key_works() { format!(" ({})", crate::system::keys(crate::system::PAUSE_KEY)) } else { String::new() };
                        let b = if paused { theme::primary("▶  Go on") } else { egui::Button::new("⏸  Pause") };
                        let tip = if paused { format!("Go on recording{keys}. What happens until then isn't in the video.") } else { format!("Pause the recording{keys}: nothing is recorded until you go on, no sound and no keys either") };
                        if ui.add(b).on_hover_text(tip).clicked() {
                            let ctx = ui.ctx().clone();
                            self.pause_recording(&ctx);
                        }
                        if paused {
                            ui.label(RichText::new("Paused").strong());
                        }
                    }
                    if !lost.is_empty() {
                        ui.label(RichText::new(lost).color(REC_RED).strong()).on_hover_text("It stopped by itself. CamTux keeps trying to get it back; the rest is being recorded.");
                    }
                }
                RecState::Resuming => {
                    ui.add_enabled(false, egui::Button::new("Going on…"));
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
                    ui.add_enabled(on, b).on_hover_text(crate::keymap::hint(tip)).on_disabled_hover_text(none)
                })
                .inner
            };
            if ui.add(egui::Button::new("⬆  Import")).clicked() {
                self.import_dialog();
            }
            ui.add_space(4.0);
            let (back, forth) = (self.edit_base.is_some() || self.history.can_undo(), self.history.can_redo());
            if tool(ui, back, "⟲", "Undo ({undo})", "Nothing to undo").clicked() {
                self.undo();
            }
            if tool(ui, forth, "⟳", "Redo ({redo})", "Nothing to redo").clicked() {
                self.redo();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().button_padding = egui::vec2(16.0, 6.0);
                if ui.add(theme::primary("Export  ⮕")).on_hover_text(crate::keymap::hint("Export video or audio ({export})")).clicked() {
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

    pub(super) fn scopes_window(&mut self, ctx: &egui::Context) {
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
}
