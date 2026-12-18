//! Left tool tabs (media bin, annotations, transitions, effects, audio) and
//! the right-hand properties panel.

use crate::app::{ACCENT, App, LeftTab, Placement, Role, fmt_time};
use crate::model::*;
use crate::timeline::DragMedia;
use eframe::egui::{self, Color32, RichText, Sense, vec2};

fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(title).strong().color(ACCENT));
}

fn drag_f32(ui: &mut egui::Ui, label: &str, v: &mut f32, speed: f64, range: std::ops::RangeInclusive<f32>, suffix: &str) {
    ui.label(label);
    ui.add(egui::DragValue::new(v).speed(speed).range(range).suffix(suffix));
    ui.end_row();
}

impl App {
    pub fn left_panel(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            for (t, name) in [
                (LeftTab::Media, "Media"),
                (LeftTab::Annotations, "Annotations"),
                (LeftTab::Transitions, "Transitions"),
                (LeftTab::Effects, "Effects"),
                (LeftTab::Audio, "Audio"),
            ] {
                if ui.selectable_label(self.left_tab == t, name).clicked() {
                    self.left_tab = t;
                }
            }
        });
        ui.separator();
        egui::ScrollArea::vertical().show(ui, |ui| match self.left_tab {
            LeftTab::Media => self.media_bin(ui),
            LeftTab::Annotations => self.annotations_tab(ui),
            LeftTab::Transitions => self.transitions_tab(ui),
            LeftTab::Effects => self.effects_tab(ui),
            LeftTab::Audio => self.audio_tab(ui),
        });
    }

    fn media_bin(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("⬆ Import media…").clicked() {
                self.import_dialog();
            }
        });
        if self.project.media.is_empty() {
            ui.add_space(20.0);
            ui.label(RichText::new("Your recordings and imported files appear here.\n\nVideo, audio (MP3, WAV, FLAC…) and images.\nDrag them onto the timeline, or double-click.").weak());
            return;
        }
        let mut add: Option<Id> = None;
        let mut remove: Option<Id> = None;
        let items = self.project.media.clone();
        let tile = vec2(128.0, 96.0);
        ui.horizontal_wrapped(|ui| {
            for m in items {
                let id = egui::Id::unique(("media", m.id));
                let r = ui
                    .dnd_drag_source(id, DragMedia(m.id), |ui| {
                        let (rect, _) = ui.allocate_exact_size(tile, Sense::hover());
                        let p = ui.painter();
                        p.rect_filled(rect, 6.0, Color32::from_rgb(44, 47, 56));
                        let img_r = egui::Rect::from_min_size(rect.min + vec2(4.0, 4.0), vec2(tile.x - 8.0, 62.0));
                        if let Some(tex) = self.thumbs.get(&m.id) {
                            let sz = tex.resolution_vec2();
                            let s = (img_r.width() / sz.x).min(img_r.height() / sz.y);
                            let r = egui::Rect::from_center_size(img_r.center(), sz * s);
                            p.image(tex.id(), r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                        } else {
                            let icon = match m.kind {
                                MediaKind::Audio => "♫",
                                MediaKind::Image => "🖼",
                                MediaKind::Video => "🎞",
                            };
                            p.text(img_r.center(), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(30.0), Color32::from_rgb(120, 220, 170));
                        }
                        let mut name = m.name();
                        if name.chars().count() > 18 {
                            name = format!("{}…", name.chars().take(17).collect::<String>());
                        }
                        p.text(egui::pos2(rect.left() + 5.0, rect.bottom() - 26.0), egui::Align2::LEFT_TOP, name, egui::FontId::proportional(11.0), Color32::WHITE);
                        p.text(egui::pos2(rect.left() + 5.0, rect.bottom() - 13.0), egui::Align2::LEFT_TOP, fmt_time(m.duration), egui::FontId::proportional(10.0), Color32::GRAY);
                    })
                    .response;
                let r = ui.interact(r.rect, id.with("click"), Sense::click());
                if r.double_clicked() {
                    add = Some(m.id);
                }
                r.on_hover_text(m.path.display().to_string()).context_menu(|ui| {
                    if ui.button("Add to timeline at playhead").clicked() {
                        add = Some(m.id);
                        ui.close();
                    }
                    if ui.button("Remove from project").clicked() {
                        remove = Some(m.id);
                        ui.close();
                    }
                });
            }
        });
        if let Some(id) = add {
            let dur = self.project.media(id).map(|m| m.duration).unwrap_or(1.0);
            let ti = self.free_track_from(0, self.playhead, dur);
            let tid = self.project.tracks[ti].id;
            self.add_media_clip(id, Placement { track_id: tid, start: self.playhead, role: Role::Normal });
        }
        if let Some(id) = remove {
            self.remove_media(id);
        }
    }

    fn annotations_tab(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Added at the playhead, on top of your video.").weak());
        section(ui, "Callouts");
        let big = vec2(ui.available_width(), 30.0);
        if ui.add_sized(big, egui::Button::new("T   Text callout")).clicked() {
            self.add_annotation(ClipContent::Text(TextAnn::default()));
        }
        if ui.add_sized(big, egui::Button::new("T   Title (large, no background)")).clicked() {
            self.add_annotation(ClipContent::Text(TextAnn { text: "Title".into(), size: 110.0, background: [0, 0, 0, 0], ..Default::default() }));
        }
        if ui.add_sized(big, egui::Button::new("T   Lower third")).clicked() {
            let mut t = TextAnn { text: "Name Surname\nRole".into(), size: 44.0, ..Default::default() };
            t.background = [56, 189, 164, 230];
            t.color = [10, 20, 20, 255];
            self.add_annotation(ClipContent::Text(t));
            if let Some(c) = self.selected.and_then(|id| self.project.clip_mut(id)) {
                c.xform.cx = 420.0;
                c.xform.cy = 900.0;
            }
        }
        section(ui, "Shapes");
        for k in [ShapeKind::Arrow, ShapeKind::Line, ShapeKind::Rectangle, ShapeKind::Ellipse] {
            if ui.add_sized(big, egui::Button::new(k.label())).clicked() {
                self.add_annotation(ClipContent::Shape(ShapeAnn::new(k)));
            }
        }
        section(ui, "Focus & privacy");
        for k in [ShapeKind::Highlight, ShapeKind::Spotlight, ShapeKind::Blur] {
            if ui.add_sized(big, egui::Button::new(k.label())).clicked() {
                self.add_annotation(ClipContent::Shape(ShapeAnn::new(k)));
            }
        }
    }

    fn transitions_tab(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Pick a transition, then apply it to the selected clip.").weak());
        ui.add_space(4.0);
        for k in TransitionKind::ALL {
            ui.radio_value(&mut self.trans_kind, k, k.label());
        }
        ui.horizontal(|ui| {
            ui.label("Duration");
            ui.add(egui::Slider::new(&mut self.trans_dur, 0.1..=3.0).suffix(" s"));
        });
        let kind = self.trans_kind;
        let dur = self.trans_dur;
        let sel = self.selected;
        ui.add_enabled_ui(sel.is_some(), |ui| {
            ui.horizontal(|ui| {
                let mut set = |inn: bool, out: bool| {
                    if let Some(c) = sel.and_then(|id| self.project.clip_mut(id)) {
                        let tr = Transition { kind, duration: dur.min(c.duration as f32 / 2.0) };
                        if inn {
                            c.trans_in = Some(tr);
                        }
                        if out {
                            c.trans_out = Some(tr);
                        }
                    }
                };
                if ui.button("Apply in").clicked() {
                    set(true, false);
                }
                if ui.button("Apply out").clicked() {
                    set(false, true);
                }
                if ui.button("Both").clicked() {
                    set(true, true);
                }
            });
            if ui.button("Remove transitions").clicked() {
                if let Some(c) = sel.and_then(|id| self.project.clip_mut(id)) {
                    c.trans_in = None;
                    c.trans_out = None;
                }
            }
        });
        if sel.is_none() {
            ui.label(RichText::new("Select a clip on the timeline first.").weak().small());
        }
    }

    fn effects_tab(&mut self, ui: &mut egui::Ui) {
        section(ui, "Zoom-n-pan");
        ui.label(RichText::new("Zoom in on part of the screen at the playhead. While a zoom is selected, drag the yellow frame on the canvas to aim it; drag its corner to change the zoom.").weak().small());
        ui.horizontal(|ui| {
            if ui.button("+ Zoom in here").clicked() {
                let (cx, cy) = self
                    .selected
                    .and_then(|id| self.project.clip(id))
                    .map(|c| (c.xform.cx, c.xform.cy))
                    .unwrap_or((self.project.width as f32 / 2.0, self.project.height as f32 / 2.0));
                let id = self.project.new_id();
                self.project.zooms.push(ZoomKey { id, time: self.playhead, ramp: 0.8, scale: 2.0, cx, cy });
                self.selected_zoom = Some(id);
            }
            if ui.button("+ Zoom back out").clicked() {
                let id = self.project.new_id();
                let (cx, cy) = (self.project.width as f32 / 2.0, self.project.height as f32 / 2.0);
                self.project.zooms.push(ZoomKey { id, time: self.playhead, ramp: 0.8, scale: 1.0, cx, cy });
                self.selected_zoom = Some(id);
            }
        });
        self.project.zooms.sort_by(|a, b| a.time.total_cmp(&b.time));
        let mut del = None;
        let mut seek = None;
        for z in &mut self.project.zooms {
            let sel = self.selected_zoom == Some(z.id);
            egui::Frame::group(ui.style()).stroke(egui::Stroke::new(if sel { 1.5 } else { 0.5 }, if sel { ACCENT } else { Color32::GRAY })).show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.selectable_label(sel, format!("⌕ {} → {:.0}%", fmt_time(z.time), z.scale * 100.0)).clicked() {
                        self.selected_zoom = if sel { None } else { Some(z.id) };
                        seek = Some(z.time + z.ramp as f64);
                    }
                    if ui.small_button("✕").clicked() {
                        del = Some(z.id);
                    }
                });
                if sel {
                    egui::Grid::new(("zg", z.id)).num_columns(2).show(ui, |ui| {
                        ui.label("Start");
                        let mut t = z.time as f32;
                        if ui.add(egui::DragValue::new(&mut t).speed(0.05).range(0.0..=1e6).suffix(" s")).changed() {
                            z.time = t as f64;
                        }
                        ui.end_row();
                        drag_f32(ui, "Ramp", &mut z.ramp, 0.02, 0.0..=10.0, " s");
                        let mut pct = z.scale * 100.0;
                        ui.label("Zoom");
                        if ui.add(egui::DragValue::new(&mut pct).speed(1.0).range(100.0..=800.0).suffix(" %")).changed() {
                            z.scale = pct / 100.0;
                        }
                        ui.end_row();
                        drag_f32(ui, "Centre X", &mut z.cx, 2.0, 0.0..=10000.0, "");
                        drag_f32(ui, "Centre Y", &mut z.cy, 2.0, 0.0..=10000.0, "");
                    });
                }
            });
        }
        if let Some(id) = del {
            self.project.zooms.retain(|z| z.id != id);
            if self.selected_zoom == Some(id) {
                self.selected_zoom = None;
            }
        }
        if let Some(t) = seek {
            self.seek(t);
        }

        section(ui, "Cursor");
        let sel = self.selected.and_then(|id| self.project.clip(id)).cloned();
        let has_log = sel
            .as_ref()
            .and_then(|c| c.media_id())
            .and_then(|m| self.project.media(m))
            .map(|m| m.cursor_log.is_some())
            .unwrap_or(false);
        if has_log {
            if let Some(c) = self.selected.and_then(|id| self.project.clip_mut(id)) {
                ui.checkbox(&mut c.cursor.highlight, "Highlight cursor");
                ui.horizontal(|ui| {
                    ui.label("Colour");
                    ui.color_edit_button_srgba_unmultiplied(&mut c.cursor.color);
                    ui.label("Size");
                    ui.add(egui::DragValue::new(&mut c.cursor.radius).range(5.0..=200.0));
                });
            }
        } else {
            ui.label(RichText::new("Select a screen recording made on X11 to highlight the cursor. (Wayland portals don't report cursor positions to apps, so the cursor is baked into the video there.)").weak().small());
        }

        section(ui, "Clip");
        if let Some(id) = self.selected {
            if let Some(c) = self.project.clip_mut(id) {
                ui.horizontal(|ui| {
                    ui.label("Opacity");
                    ui.add(egui::Slider::new(&mut c.opacity, 0.0..=1.0));
                });
            }
        } else {
            ui.label(RichText::new("Select a clip for clip effects.").weak().small());
        }
    }

    fn audio_tab(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Edit MP3 and other audio: import a file, cut with S / range selection, then Export → MP3.").weak());
        let sel = self.selected;
        let has_audio = sel
            .and_then(|id| self.project.clip(id))
            .and_then(|c| c.media_id())
            .and_then(|m| self.project.media(m))
            .map(|m| m.has_audio)
            .unwrap_or(false);
        if !has_audio {
            ui.add_space(8.0);
            ui.label(RichText::new("Select a clip with sound on the timeline.").weak().small());
        } else if let Some(c) = sel.and_then(|id| self.project.clip_mut(id)) {
            section(ui, "Volume");
            let mut pct = c.volume * 100.0;
            if ui.add(egui::Slider::new(&mut pct, 0.0..=400.0).suffix(" %")).changed() {
                c.volume = pct / 100.0;
            }
            section(ui, "Fades");
            ui.horizontal(|ui| {
                ui.label("In");
                ui.add(egui::DragValue::new(&mut c.fade_in).speed(0.05).range(0.0..=30.0).suffix(" s"));
                ui.label("Out");
                ui.add(egui::DragValue::new(&mut c.fade_out).speed(0.05).range(0.0..=30.0).suffix(" s"));
            });
            ui.horizontal(|ui| {
                if ui.button("Fade in 1 s").clicked() {
                    c.fade_in = 1.0;
                }
                if ui.button("Fade out 1 s").clicked() {
                    c.fade_out = 1.0;
                }
                if ui.button("No fades").clicked() {
                    c.fade_in = 0.0;
                    c.fade_out = 0.0;
                }
            });
            section(ui, "Clean-up (applied on export)");
            ui.checkbox(&mut c.audio_fx.noise_reduction, "Noise removal");
            ui.checkbox(&mut c.audio_fx.leveling, "Volume levelling");
            ui.checkbox(&mut c.mute_audio, "Mute this clip");
        }
        ui.add_space(10.0);
        if ui.button("Separate video and audio").clicked() {
            self.separate_audio();
        }
        if ui.add(egui::Button::new(RichText::new("Export audio as MP3…").strong())).clicked() {
            self.open_export_dialog();
            if let Some(d) = &mut self.export_dialog {
                d.kind = 1;
            }
        }
    }

    pub fn properties(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        ui.heading("Properties");
        ui.separator();
        let Some(id) = self.selected else {
            ui.label(RichText::new("Select a clip on the timeline or canvas to edit it.").weak());
            return;
        };
        let (pw, ph) = (self.project.width, self.project.height);
        let Some(clip) = self.project.clip(id).cloned() else {
            self.selected = None;
            return;
        };
        let media = clip.media_id().and_then(|m| self.project.media(m)).cloned();
        let fit = media.as_ref().map(|m| self.project.fit_xform(m.width, m.height));
        let fill_scale = media.as_ref().map(|m| (pw as f32 / m.width.max(1) as f32).max(ph as f32 / m.height.max(1) as f32));
        ui.label(RichText::new(clip.label(&self.project)).strong());
        if let Some(m) = &media {
            ui.label(RichText::new(m.path.display().to_string()).small().weak());
        }
        let c = self.project.clip_mut(id).unwrap();

        section(ui, "Timing");
        egui::Grid::new("timing").num_columns(2).show(ui, |ui| {
            ui.label("Start");
            ui.add(egui::DragValue::new(&mut c.start).speed(0.02).range(0.0..=1e6).suffix(" s").fixed_decimals(2));
            ui.end_row();
            ui.label("Duration");
            let max = media.as_ref().filter(|m| m.kind != MediaKind::Image).map(|m| m.duration - c.src_in).unwrap_or(1e6);
            ui.add(egui::DragValue::new(&mut c.duration).speed(0.02).range(0.05..=max).suffix(" s").fixed_decimals(2));
            ui.end_row();
        });

        let visual = !c.hide_video && media.as_ref().map(|m| m.has_video()).unwrap_or(true);
        if visual {
            section(ui, "Position & size");
            egui::Grid::new("xf").num_columns(2).show(ui, |ui| {
                drag_f32(ui, "X", &mut c.xform.cx, 1.0, -10000.0..=20000.0, " px");
                drag_f32(ui, "Y", &mut c.xform.cy, 1.0, -10000.0..=20000.0, " px");
                let mut pct = c.xform.scale * 100.0;
                ui.label("Scale");
                if ui.add(egui::DragValue::new(&mut pct).speed(0.5).range(1.0..=2000.0).suffix(" %")).changed() {
                    c.xform.scale = pct / 100.0;
                }
                ui.end_row();
                drag_f32(ui, "Rotation", &mut c.xform.rotation, 0.5, -360.0..=360.0, "°");
                let mut op = c.opacity * 100.0;
                ui.label("Opacity");
                if ui.add(egui::Slider::new(&mut op, 0.0..=100.0).suffix(" %")).changed() {
                    c.opacity = op / 100.0;
                }
                ui.end_row();
            });
            ui.horizontal(|ui| {
                if let Some(f) = fit {
                    if ui.button("Fit").clicked() {
                        c.xform = f;
                    }
                }
                if let Some(s) = fill_scale {
                    if ui.button("Fill").clicked() {
                        c.xform = Xform { cx: pw as f32 / 2.0, cy: ph as f32 / 2.0, scale: s, rotation: 0.0 };
                    }
                }
                if ui.button("Centre").clicked() {
                    c.xform.cx = pw as f32 / 2.0;
                    c.xform.cy = ph as f32 / 2.0;
                }
            });
        }

        match &mut c.content {
            ClipContent::Text(t) => {
                section(ui, "Text");
                ui.add(egui::TextEdit::multiline(&mut t.text).desired_rows(3).desired_width(f32::INFINITY));
                egui::Grid::new("txt").num_columns(2).show(ui, |ui| {
                    ui.label("Font");
                    ui.text_edit_singleline(&mut t.family).on_hover_text("Any fontconfig name, e.g. \"Noto Serif:italic\" or \"monospace\"");
                    ui.end_row();
                    drag_f32(ui, "Size", &mut t.size, 0.5, 6.0..=600.0, " px");
                    ui.label("Colour");
                    ui.color_edit_button_srgba_unmultiplied(&mut t.color);
                    ui.end_row();
                    ui.label("Background");
                    ui.color_edit_button_srgba_unmultiplied(&mut t.background);
                    ui.end_row();
                    drag_f32(ui, "Padding", &mut t.padding, 0.5, 0.0..=200.0, " px");
                    drag_f32(ui, "Corners", &mut t.corner, 0.5, 0.0..=200.0, " px");
                });
            }
            ClipContent::Shape(s) => {
                section(ui, s.kind.label());
                egui::Grid::new("shape").num_columns(2).show(ui, |ui| {
                    drag_f32(ui, "Width", &mut s.w, 1.0, 2.0..=8000.0, " px");
                    drag_f32(ui, "Height", &mut s.h, 1.0, 2.0..=8000.0, " px");
                    match s.kind {
                        ShapeKind::Blur => drag_f32(ui, "Strength", &mut s.amount, 0.5, 1.0..=100.0, ""),
                        ShapeKind::Spotlight => drag_f32(ui, "Darkness", &mut s.amount, 1.0, 0.0..=255.0, ""),
                        ShapeKind::Highlight => {
                            ui.label("Colour");
                            ui.color_edit_button_srgba_unmultiplied(&mut s.fill);
                            ui.end_row();
                        }
                        _ => {
                            ui.label("Line colour");
                            ui.color_edit_button_srgba_unmultiplied(&mut s.stroke);
                            ui.end_row();
                            drag_f32(ui, "Line width", &mut s.stroke_width, 0.2, 0.0..=100.0, " px");
                            if matches!(s.kind, ShapeKind::Rectangle | ShapeKind::Ellipse) {
                                ui.label("Fill");
                                ui.color_edit_button_srgba_unmultiplied(&mut s.fill);
                                ui.end_row();
                            }
                        }
                    }
                });
            }
            ClipContent::Media { .. } => {}
        }

        section(ui, "Transitions");
        for (label, slot) in [("In", &mut c.trans_in), ("Out", &mut c.trans_out)] {
            ui.horizontal(|ui| {
                ui.label(label);
                let cur = slot.map(|t| t.kind.label()).unwrap_or("None");
                egui::ComboBox::from_id_salt(("tr", label)).selected_text(cur).show_ui(ui, |ui| {
                    if ui.selectable_label(slot.is_none(), "None").clicked() {
                        *slot = None;
                    }
                    for k in TransitionKind::ALL {
                        if ui.selectable_label(slot.map(|t| t.kind) == Some(k), k.label()).clicked() {
                            *slot = Some(Transition { kind: k, duration: slot.map(|t| t.duration).unwrap_or(0.6) });
                        }
                    }
                });
                if let Some(t) = slot {
                    ui.add(egui::DragValue::new(&mut t.duration).speed(0.02).range(0.05..=10.0).suffix(" s"));
                }
            });
        }

        if media.as_ref().map(|m| m.has_audio).unwrap_or(false) {
            section(ui, "Audio");
            let mut pct = c.volume * 100.0;
            ui.horizontal(|ui| {
                ui.label("Volume");
                if ui.add(egui::Slider::new(&mut pct, 0.0..=400.0).suffix(" %")).changed() {
                    c.volume = pct / 100.0;
                }
            });
            ui.horizontal(|ui| {
                ui.label("Fade in");
                ui.add(egui::DragValue::new(&mut c.fade_in).speed(0.05).range(0.0..=30.0).suffix(" s"));
                ui.label("out");
                ui.add(egui::DragValue::new(&mut c.fade_out).speed(0.05).range(0.0..=30.0).suffix(" s"));
            });
            ui.checkbox(&mut c.mute_audio, "Mute");
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if ui.button("Duplicate").clicked() {
                self.duplicate_selected();
            }
            if ui.button(RichText::new("Delete").color(Color32::from_rgb(240, 110, 110))).clicked() {
                self.project.remove_clip(id);
                self.selected = None;
            }
        });
    }
}
