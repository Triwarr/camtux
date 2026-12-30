//! Left tool tabs (media bin, annotations, transitions, effects, audio) and
//! the right-hand properties panel.

use crate::app::{ACCENT, App, LeftTab, Placement, Role, fmt_time};
use crate::model::*;
use crate::timeline::DragMedia;
use eframe::egui::{self, Color32, RichText, Sense, vec2};

fn section(ui: &mut egui::Ui, title: &str) {
    crate::theme::section(ui, title);
}

/// A click on a button that adds something: a double-click adds it once.
fn once(r: &egui::Response) -> bool {
    r.clicked() && !r.double_clicked() && !r.triple_clicked()
}

fn drag_f32(ui: &mut egui::Ui, label: &str, v: &mut f32, speed: f64, range: std::ops::RangeInclusive<f32>, suffix: &str) {
    ui.label(label);
    ui.add(crate::theme::num(v).speed(speed).range(range).suffix(suffix));
    ui.end_row();
}

impl App {
    pub fn tool_rail(&mut self, ui: &mut egui::Ui, room: f32) {
        ui.vertical_centered(|ui| {
            // (all of them fit where there is room for it: closer together in a
            // lower window)
            const GAP: f32 = 2.0;
            let height = (room / 10.0 - GAP).floor().clamp(34.0, 44.0);
            ui.spacing_mut().item_spacing.y = GAP;
            for (t, icon, name) in [
                (LeftTab::Media, "🎞", "Media"),
                (LeftTab::Library, "📚", "Library"),
                (LeftTab::Annotations, "T", "Annotate"),
                (LeftTab::Transitions, "◧", "Transitions"),
                (LeftTab::Behaviors, "✦", "Behaviors"),
                (LeftTab::Animations, "➚", "Animations"),
                (LeftTab::Effects, "✨", "Effects"),
                (LeftTab::Cursor, "⌖", "Cursor"),
                (LeftTab::Audio, "♫", "Audio"),
                (LeftTab::Narration, "◉", "Narration"),
            ] {
                if crate::theme::rail_button(ui, icon, name, self.left_tab == t, height).clicked() {
                    self.left_tab = t;
                }
            }
        });
    }

    pub fn left_panel(&mut self, ui: &mut egui::Ui) {
        let title = match self.left_tab {
            LeftTab::Media => "Media",
            LeftTab::Library => "Library",
            LeftTab::Annotations => "Annotations",
            LeftTab::Transitions => "Transitions",
            LeftTab::Behaviors => "Behaviors",
            LeftTab::Animations => "Animations",
            LeftTab::Effects => "Effects",
            LeftTab::Cursor => "Cursor Effects",
            LeftTab::Audio => "Audio",
            LeftTab::Narration => "Voice Narration",
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new(title).heading().strong());
            self.help_mark(ui, crate::guide::page_of(self.left_tab));
        });
        ui.add_space(4.0);
        // (each tab stays where it was scrolled to)
        egui::ScrollArea::vertical().id_salt(("tab", self.left_tab as u8)).show(ui, |ui| match self.left_tab {
            LeftTab::Media => self.media_bin(ui),
            LeftTab::Library => self.library_tab(ui),
            LeftTab::Annotations => self.annotations_tab(ui),
            LeftTab::Transitions => self.transitions_tab(ui),
            LeftTab::Behaviors => self.behaviors_tab(ui),
            LeftTab::Animations => self.animations_tab(ui),
            LeftTab::Effects => self.effects_tab(ui),
            LeftTab::Cursor => self.cursor_tab(ui),
            LeftTab::Audio => self.audio_tab(ui),
            LeftTab::Narration => self.narration_tab(ui),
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
        let mut locate: Option<Id> = None;
        let items = self.project.media.clone();
        // (rows by hand: things that can be dragged don't wrap by themselves)
        let gap = ui.spacing().item_spacing.x;
        let wide = ui.available_width();
        let cols = (((wide + gap) / (128.0 + gap)).floor() as usize).max(2);
        let tile = vec2(((wide - gap * (cols - 1) as f32) / cols as f32 - 0.5).clamp(80.0, 150.0), 96.0);
        for row in items.chunks(cols) {
            ui.horizontal(|ui| {
            for m in row {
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
                        if self.missing.contains(&m.id) {
                            p.rect_filled(img_r, 4.0, Color32::from_black_alpha(170));
                            p.text(img_r.center(), egui::Align2::CENTER_CENTER, "⚠ File missing", egui::FontId::proportional(12.0), Color32::from_rgb(255, 170, 120));
                        }
                        let mut job = egui::text::LayoutJob::simple_singleline(m.name(), egui::FontId::proportional(11.5), Color32::WHITE);
                        job.wrap = egui::text::TextWrapping::truncate_at_width(tile.x - 10.0);
                        p.galley(egui::pos2(rect.left() + 5.0, rect.bottom() - 28.0), p.layout_job(job), Color32::WHITE);
                        p.text(egui::pos2(rect.left() + 5.0, rect.bottom() - 14.0), egui::Align2::LEFT_TOP, fmt_time(m.duration), egui::FontId::proportional(10.5), Color32::from_gray(160));
                    })
                    .response;
                let r = ui.interact(r.rect, id.with("click"), Sense::click());
                if r.double_clicked() {
                    add = Some(m.id);
                }
                r.on_hover_text(format!("{}\n{}", m.name(), m.path.display())).context_menu(|ui| {
                    if ui.button("Add to timeline at playhead").clicked() {
                        add = Some(m.id);
                        ui.close();
                    }
                    if ui.button("Locate…").on_hover_text("Choose where this file is now").clicked() {
                        locate = Some(m.id);
                        ui.close();
                    }
                    if ui.button("Remove from project").clicked() {
                        remove = Some(m.id);
                        ui.close();
                    }
                });
            }
            });
        }
        if let Some(id) = add.filter(|id| !self.put_in_slot(*id)) {
            let dur = self.project.media(id).map(|m| m.duration).unwrap_or(1.0);
            let ti = self.free_track_from(0, self.playhead, dur);
            let tid = self.project.tracks[ti].id;
            self.add_media_clip(id, Placement { track_id: tid, start: self.playhead, skip: 0.0, role: Role::Normal, batch: None, link: 0 });
        }
        if let Some(id) = remove {
            if self.uses(id) > 0 {
                self.remove_sure = Some(id);
            } else {
                self.remove_media(id);
            }
        }
        if let Some(id) = locate {
            self.locate_media(id);
        }
    }

    fn annotations_tab(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Added at the playhead, on top of your video.").weak());
        section(ui, "Callouts");
        let big = vec2(ui.available_width(), 30.0);
        if once(&ui.add_sized(big, egui::Button::new("T   Text callout"))) {
            self.add_annotation(ClipContent::Text(TextAnn::default()));
            self.usual_look();
        }
        if once(&ui.add_sized(big, egui::Button::new("T   Title (large, no background)"))) {
            self.add_annotation(ClipContent::Text(TextAnn { text: "Title".into(), size: 110.0, background: [0, 0, 0, 0], ..Default::default() }));
        }
        if once(&ui.add_sized(big, egui::Button::new("T   Typewriter text"))) {
            self.add_annotation(ClipContent::Text(TextAnn { text: "Typing this…".into(), typewriter: 1.5, background: [0, 0, 0, 0], ..Default::default() }));
        }
        if once(&ui.add_sized(big, egui::Button::new("CC  Caption"))) {
            self.add_caption(None);
        }
        if once(&ui.add_sized(big, egui::Button::new("⌨  Keys (Ctrl+S)")).on_hover_text("A shortcut drawn as keys. Write it as Ctrl+Shift+S, or two of them as Ctrl+K Ctrl+S.")) {
            self.add_keys();
        }
        if once(&ui.add_sized(big, egui::Button::new("T   Lower third"))) {
            let (w, h) = (self.project.width as f32, self.project.height as f32);
            let k = w.min(h) / 1080.0;
            let mut t = TextAnn { text: "Name Surname\nRole".into(), size: 44.0 * k, padding: 18.0 * k, corner: 12.0 * k, ..Default::default() };
            t.background = [56, 189, 164, 230];
            t.color = [10, 20, 20, 255];
            self.add_annotation(ClipContent::Text(t));
            if let Some(c) = self.selected.and_then(|id| self.project.clip_mut(id)) {
                (c.xform.cx, c.xform.cy) = ((w * 0.22).max(240.0 * k), h * 0.83);
            }
        }
        section(ui, "Captions");
        let busy = self.jobs.captions.is_some();
        ui.horizontal(|ui| {
            ui.label("Spoken language");
            let name = |c: &Option<String>| c.as_ref().and_then(|c| crate::extras::SPOKEN.iter().find(|l| l.0 == c)).map_or("Find out", |l| l.1);
            let was = self.caption_lang.clone();
            let r = egui::ComboBox::from_id_salt("caption-lang").selected_text(name(&was)).height(320.0).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.caption_lang, None, "Find out");
                for (code, name) in crate::extras::SPOKEN {
                    ui.selectable_value(&mut self.caption_lang, Some(code.to_string()), name);
                }
            });
            r.response.on_hover_text("Whisper listens to the beginning to find out what is spoken. When it gets that wrong, the captions come out in English: choose the language here.");
            if self.caption_lang != was {
                self.remember_settings();
            }
        });
        ui.horizontal_wrapped(|ui| {
            if busy {
                ui.spinner();
                ui.label("Transcribing…");
            } else if ui.button("✨ Auto captions").on_hover_text("Speech-to-text with Whisper (runs locally). Uses the selected range if there is one.").clicked() {
                self.auto_captions();
            }
            if ui.button("Import .srt").clicked() {
                self.import_srt();
            }
            if ui.button("Export .srt").clicked() {
                self.export_srt();
            }
        });
        match crate::extras::whisper_engine() {
            None => {
                ui.label(RichText::new(if cfg!(windows) { "Auto captions need Whisper: the button says how to get it." } else if cfg!(target_os = "macos") { "Auto captions need Whisper: brew install whisper-cpp" } else { "Auto captions need Whisper: paru -S whisper.cpp  (or pipx install openai-whisper)" }).small().weak());
            }
            Some("whisper") => {}
            Some(_) => {
                if !crate::extras::whisper_model_path().exists() {
                    if self.jobs.model_dl.is_some() {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.label("Downloading speech model…");
                        });
                    } else if ui.button("Download speech model (≈150 MB)").clicked() {
                        self.download_whisper_model();
                    }
                }
            }
        }
        self.callout_styles(ui);
        self.emoji_browser(ui);
        section(ui, "Shapes");
        for (k, icon) in [(ShapeKind::Arrow, "➜"), (ShapeKind::Line, "╱"), (ShapeKind::Rectangle, "▭"), (ShapeKind::Ellipse, "◯")] {
            if once(&ui.add_sized(big, egui::Button::new(format!("{icon}   {}", k.label())))) {
                self.add_annotation(ClipContent::Shape(ShapeAnn::new(k)));
            }
        }
        section(ui, "Focus & privacy");
        for (k, icon) in [(ShapeKind::Highlight, "▮"), (ShapeKind::Spotlight, "◎"), (ShapeKind::Blur, "▒")] {
            if once(&ui.add_sized(big, egui::Button::new(format!("{icon}   {}", k.label())))) {
                self.add_annotation(ClipContent::Shape(ShapeAnn::new(k)));
            }
        }
    }

    /// Render one preview frame of `kind` at preview time `t`.
    fn trans_frame(&mut self, kind: TransitionKind, t: f64) -> Option<egui::ColorImage> {
        if self.trans_prev.is_none() {
            self.trans_prev = crate::transitions::preview_renderer();
        }
        let r = self.trans_prev.as_mut()?;
        let p = crate::transitions::demo_project(kind);
        let pm = r.render(&p, t, 224);
        Some(egui::ColorImage::from_rgba_premultiplied([pm.width() as usize, pm.height() as usize], pm.data()))
    }

    fn transition_tile(&mut self, ui: &mut egui::Ui, k: TransitionKind, budget: &mut u32) {
        use crate::transitions::{PREVIEW_DUR, PREVIEW_LEAD, PREVIEW_LOOP};
        // two (or more) tiles per row, whatever the panel width
        let avail = ui.available_width().max(120.0);
        let cols = ((avail + 6.0) / 136.0).floor().max(2.0);
        let tw = ((avail - 6.0 * (cols - 1.0)) / cols - 0.5).clamp(60.0, 160.0);
        let tile = vec2(tw, tw * 9.0 / 16.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(tile.x, tile.y + 17.0), Sense::click_and_drag());
        crate::timeline::drag_tile(&resp, k.label(), || crate::timeline::DragNew::Transition(k));
        let img_rect = egui::Rect::from_min_size(rect.min, tile);
        let painter = ui.painter_at(rect);
        let now = ui.input(|i| i.time);
        let mut tex = None;
        if resp.hovered() {
            // loop the transition while the pointer is on the tile
            let start = match &self.trans_anim {
                Some((ak, st, _)) if *ak == k => *st,
                _ => now,
            };
            let lt = (now - start) % PREVIEW_LOOP;
            if let Some(img) = self.trans_frame(k, lt) {
                match &mut self.trans_anim {
                    Some((ak, _, t)) if *ak == k => t.set(img, egui::TextureOptions::LINEAR),
                    _ => self.trans_anim = Some((k, start, ui.ctx().load_texture("trans-anim", img, egui::TextureOptions::LINEAR))),
                }
            }
            tex = self.trans_anim.as_ref().map(|a| a.2.id());
            ui.ctx().request_repaint();
        } else if let Some(t) = self.trans_thumbs.get(&k) {
            tex = Some(t.id());
        } else if *budget > 0 {
            *budget -= 1;
            if let Some(img) = self.trans_frame(k, PREVIEW_LEAD + PREVIEW_DUR as f64 * 0.5) {
                let t = ui.ctx().load_texture(format!("trans-{k:?}"), img, egui::TextureOptions::LINEAR);
                tex = Some(t.id());
                self.trans_thumbs.insert(k, t);
            }
        } else {
            ui.ctx().request_repaint();
        }
        match tex {
            Some(id) => {
                painter.image(id, img_rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
            }
            None => {
                painter.rect_filled(img_rect, 4.0, crate::theme::BG2);
            }
        }
        let sel = self.trans_kind == k;
        let stroke = if sel {
            egui::Stroke::new(2.0, ACCENT)
        } else if resp.hovered() {
            egui::Stroke::new(1.0, crate::theme::TEXT)
        } else {
            egui::Stroke::new(1.0, crate::theme::LINE)
        };
        painter.rect_stroke(img_rect, 4.0, stroke, egui::StrokeKind::Inside);
        painter.text(
            egui::pos2(rect.center().x, img_rect.bottom() + 2.0),
            egui::Align2::CENTER_TOP,
            k.label(),
            egui::FontId::proportional(11.0),
            if sel { ACCENT } else { crate::theme::MUTED },
        );
        if resp.clicked() {
            self.trans_kind = k;
        }
        if resp.double_clicked() {
            self.trans_kind = k;
            self.apply_transition(true, true);
        }
        let warn = if matches!(k, TransitionKind::Strobe | TransitionKind::Flash | TransitionKind::Glitch | TransitionKind::Vhs) {
            "\n⚠ Flashing: may affect photosensitive viewers."
        } else {
            ""
        };
        resp.on_hover_text(format!("{} — drag it onto a clip's start or end, or double-click to add it to both ends of the selected clip{warn}", k.label()));
    }

    /// Is there anything of it to see?
    pub fn has_picture(&self, c: &Clip) -> bool {
        c.media_id().and_then(|m| self.project.media(m)).is_none_or(|m| m.kind != MediaKind::Audio)
    }

    pub fn apply_transition(&mut self, inn: bool, out: bool) {
        let (kind, dur) = (self.trans_kind, self.trans_dur);
        let audio = self.selected.and_then(|id| self.project.clip(id)).is_some_and(|c| !self.has_picture(c));
        if audio {
            self.status = "A sound clip has no picture: use Fade in and Fade out in Properties".into();
            return;
        }
        if self.selected.is_none() {
            self.status = "Select a video, picture or text clip first".into();
            return;
        }
        if let Some(c) = self.selected.and_then(|id| self.project.clip_mut(id)) {
            let tr = Transition { kind, duration: dur.min(c.duration as f32 / 2.0) };
            if inn {
                c.trans_in = Some(tr);
            }
            if out {
                c.trans_out = Some(tr);
            }
        }
    }

    fn transitions_tab(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Hover a tile to preview it. Drag it onto the start or end of a clip, or double-click to add it to both ends of the selected clip. Between two clips: put it at the start of the second one, and the first turns into it.").weak().small());
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("🔍");
            ui.add(egui::TextEdit::singleline(&mut self.trans_search).hint_text("Search transitions").desired_width(ui.available_width()));
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            if ui.selectable_label(self.trans_cat.is_none(), "All").clicked() {
                self.trans_cat = None;
            }
            for c in TransitionCat::ALL {
                if ui.selectable_label(self.trans_cat == Some(c), c.label()).clicked() {
                    self.trans_cat = Some(c);
                }
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Duration");
            ui.add(crate::theme::slider(&mut self.trans_dur, 0.1..=3.0).suffix(" s"));
        });
        let sel = self.selected;
        let audio_sel = sel
            .and_then(|id| self.project.clip(id))
            .and_then(|c| c.media_id())
            .and_then(|m| self.project.media(m))
            .is_some_and(|m| m.kind == MediaKind::Audio);
        ui.add_enabled_ui(sel.is_some() && !audio_sel, |ui| {
            ui.label(RichText::new(self.trans_kind.label()).color(ACCENT).strong());
            ui.horizontal_wrapped(|ui| {
                if ui.button("Apply in").clicked() {
                    self.apply_transition(true, false);
                }
                if ui.button("Apply out").clicked() {
                    self.apply_transition(false, true);
                }
                if ui.button("Both").clicked() {
                    self.apply_transition(true, true);
                }
                if ui.button("Remove").clicked()
                    && let Some(c) = sel.and_then(|id| self.project.clip_mut(id))
                {
                    c.trans_in = None;
                    c.trans_out = None;
                }
            });
        });
        if sel.is_none() {
            ui.label(RichText::new("Select a clip on the timeline to apply one.").weak().small());
        } else if audio_sel {
            ui.label(RichText::new("Audio clips have no picture: use Fade in / Fade out in Properties instead.").weak().small());
        }
        ui.add_space(6.0);
        let q = self.trans_search.trim().to_lowercase();
        if !q.is_empty() && !TransitionKind::ALL.iter().any(|k| self.trans_cat.is_none_or(|c| c == k.category()) && k.label().to_lowercase().contains(&q)) {
            crate::studio::nothing_found(ui, &mut self.trans_search);
        }
        let mut budget = 3; // (a few per frame: the window stays quick)
        for cat in TransitionCat::ALL {
            if self.trans_cat.is_some_and(|c| c != cat) {
                continue;
            }
            let list: Vec<TransitionKind> = TransitionKind::ALL
                .iter()
                .copied()
                .filter(|k| k.category() == cat && (q.is_empty() || k.label().to_lowercase().contains(&q)))
                .collect();
            if list.is_empty() {
                continue;
            }
            section(ui, cat.label());
            let avail = ui.available_width();
            ui.horizontal_wrapped(|ui| {
                ui.set_max_width(avail);
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for k in list {
                    self.transition_tile(ui, k, &mut budget);
                }
            });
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
                self.project.zooms.push(ZoomKey { id, time: self.playhead, ramp: 0.8, scale: 2.0, cx, cy, auto: false });
                self.selected_zoom = Some(id);
            }
            if ui.button("+ Zoom back out").clicked() {
                let id = self.project.new_id();
                let (cx, cy) = (self.project.width as f32 / 2.0, self.project.height as f32 / 2.0);
                self.project.zooms.push(ZoomKey { id, time: self.playhead, ramp: 0.8, scale: 1.0, cx, cy, auto: false });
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
                        if ui.add(crate::theme::num(&mut t).speed(0.05).range(0.0..=1e6).suffix(" s")).changed() {
                            z.time = t as f64;
                        }
                        ui.end_row();
                        drag_f32(ui, "Ramp", &mut z.ramp, 0.02, 0.0..=10.0, " s");
                        let mut pct = z.scale * 100.0;
                        ui.label("Zoom");
                        if ui.add(crate::theme::num(&mut pct).speed(1.0).range(100.0..=800.0).suffix(" %")).changed() {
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

        section(ui, "Markers");
        ui.horizontal_wrapped(|ui| {
            if ui.button("⚑ Add at playhead (M)").clicked() {
                self.add_marker();
            }
            if ui.add_enabled(!self.project.markers.is_empty(), egui::Button::new("Copy YouTube chapters")).clicked() {
                let t = self.chapters_text();
                ui.ctx().copy_text(t);
                self.status = "Chapters copied to the clipboard.".into();
            }
        });
        let mut del = None;
        let mut go = None;
        for m in &mut self.project.markers {
            ui.horizontal(|ui| {
                if ui.small_button(fmt_time(m.time)).clicked() {
                    go = Some(m.time);
                }
                ui.add(egui::TextEdit::singleline(&mut m.name).desired_width(140.0));
                if ui.small_button("✕").clicked() {
                    del = Some(m.id);
                }
            });
        }
        if let Some(id) = del {
            self.project.markers.retain(|m| m.id != id);
        }
        if let Some(t) = go {
            self.seek(t);
        }

        section(ui, "Cursor");
        if ui.link("Highlights, spotlight, magnifier and click effects: see Cursor →").clicked() {
            self.left_tab = LeftTab::Cursor;
        }

        section(ui, "Clip");
        let sounds: Vec<Id> = self.project.media.iter().filter(|m| m.kind == MediaKind::Audio).map(|m| m.id).collect();
        if let Some(id) = self.selected {
            if let Some(c) = self.project.clip_mut(id) {
                // (half a blur would show what it hides)
                let blur = matches!(&c.content, ClipContent::Shape(s) if s.kind == ShapeKind::Blur);
                let sound = c.hide_video || c.media_id().is_some_and(|m| sounds.contains(&m));
                if sound {
                    ui.label(RichText::new("A sound has no picture: its volume, fades and effects are in Audio.").weak().small());
                    return;
                }
                if blur {
                    ui.label(RichText::new("A blur always covers completely; set how strong it is in Properties.").weak().small());
                }
                ui.add_enabled_ui(!blur, |ui| ui.horizontal(|ui| {
                    ui.label("Opacity");
                    ui.add(crate::theme::slider(&mut c.opacity, 0.0..=1.0));
                }));
            }
        } else {
            ui.label(RichText::new("Select a clip for clip effects.").weak().small());
        }
    }

    fn audio_tab(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Import MP3, WAV, FLAC, OGG, M4A… then cut, split and shape the sound. Export makes an MP3, M4A, OGG, FLAC or WAV of it.").weak());
        let sel = self.selected;
        let has_audio = sel
            .and_then(|id| self.project.clip(id))
            .and_then(|c| c.media_id())
            .and_then(|m| self.project.media(m))
            .map(|m| m.has_audio)
            .unwrap_or(false);
        let playhead = self.playhead;
        if !has_audio {
            ui.add_space(8.0);
            ui.label(RichText::new("Select a clip with sound on the timeline to edit it.").weak().small());
        } else if let Some(c) = sel.and_then(|id| self.project.clip_mut(id)) {
            section(ui, "Volume");
            let mut pct = c.volume * 100.0;
            if ui.add(crate::theme::slider(&mut pct, 0.0..=400.0).suffix(" %")).changed() {
                c.volume = pct / 100.0;
            }
            section(ui, "Volume points");
            ui.label(RichText::new("Double-click the clip's yellow line on the timeline to add a point, drag points to shape the volume, double-click a point to remove it.").weak().small());
            ui.horizontal_wrapped(|ui| {
                let on = c.active_at(playhead);
                if ui.add_enabled(on, egui::Button::new("+ Point at playhead")).on_disabled_hover_text("Move the playhead onto the clip first").clicked() {
                    let st = c.src_at(playhead);
                    let g = c.env_gain(st);
                    c.envelope.push((st, g));
                    c.sort_envelope();
                }
                if ui.add_enabled(!c.envelope.is_empty(), egui::Button::new("Clear points")).clicked() {
                    c.envelope.clear();
                }
            });
            let on = c.active_at(playhead);
            if ui.add_enabled(on, egui::Button::new("Quieter for a moment here")).on_hover_text("12 dB quieter for a second around the playhead").on_disabled_hover_text("Move the playhead onto the clip first").clicked() {
                let st = c.src_at(playhead);
                let g0 = c.env_gain(st);
                let d = 0.25 * c.speed;
                for (t, g) in [(st - 0.5 * c.speed - d, g0), (st - 0.5 * c.speed, 0.25), (st + 0.5 * c.speed, 0.25), (st + 0.5 * c.speed + d, g0)] {
                    c.envelope.push((t.max(c.src_in), g));
                }
                c.sort_envelope();
            }
            section(ui, "Fades");
            ui.horizontal_wrapped(|ui| {
                ui.label("In");
                ui.add(crate::theme::num(&mut c.fade_in).speed(0.05).range(0.0..=30.0).suffix(" s"));
                ui.label("Out");
                ui.add(crate::theme::num(&mut c.fade_out).speed(0.05).range(0.0..=30.0).suffix(" s"));
            });
            ui.horizontal_wrapped(|ui| {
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
            section(ui, "Effects");
            ui.checkbox(&mut c.audio_fx.noise_reduction, "Noise removal");
            ui.checkbox(&mut c.audio_fx.leveling, "Volume levelling");
            ui.checkbox(&mut c.audio_fx.compressor, "Compressor").on_hover_text("Evens out loud and quiet parts");
            ui.checkbox(&mut c.audio_fx.mono, "Mix to mono");
            ui.horizontal_wrapped(|ui| {
                ui.label("Bass");
                ui.add(crate::theme::slider(&mut c.audio_fx.bass, -12.0..=12.0).suffix(" dB"));
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("Treble");
                ui.add(crate::theme::slider(&mut c.audio_fx.treble, -12.0..=12.0).suffix(" dB"));
            });
            ui.checkbox(&mut c.mute_audio, "Mute this clip");
        }

        section(ui, "Speed");
        if let Some(id) = sel {
            self.speed_control(ui, id);
        } else {
            ui.label(RichText::new("Select a clip to change its speed.").weak().small());
        }

        section(ui, "Auto-duck music");
        ui.label(RichText::new("Select the music clip: it gets quieter automatically wherever there is speech on other tracks.").weak().small());
        ui.horizontal_wrapped(|ui| {
            ui.label("Duck to");
            ui.add(crate::theme::num(&mut self.duck_db).range(-40.0..=-3.0).suffix(" dB"));
            if self.jobs.duck.is_some() {
                ui.spinner();
            } else if ui.button("Duck under speech").clicked() {
                let d = self.duck_db;
                self.auto_duck(d);
            }
        });

        section(ui, "Silence");
        ui.label(RichText::new("Cut out pauses automatically: in the selected clip, or in every sound clip inside the selected range. All tracks are cut together so video stays in sync.").weak().small());
        ui.horizontal_wrapped(|ui| {
            ui.label("Quieter than");
            ui.add(crate::theme::num(&mut self.sil_db).range(-80.0..=-10.0).suffix(" dB"));
            ui.label("for");
            ui.add(crate::theme::num(&mut self.sil_len).speed(0.05).range(0.2..=10.0).suffix(" s"));
        });
        ui.horizontal_wrapped(|ui| {
            if self.sil_busy {
                ui.spinner();
                ui.label("Analysing…");
            } else if ui.button("✂ Remove silences").clicked() {
                self.remove_silences();
            }
            if let Some((a, b)) = self.range
                && ui.button("🔇 Silence selection").clicked() {
                    self.project.silence_range(a, b);
                }
        });

        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button("Separate video and audio").clicked() {
                self.separate_audio();
            }
            if ui.add(egui::Button::new(RichText::new("Export audio…").strong())).clicked() {
                self.open_export_dialog();
                if let Some(d) = &mut self.export_dialog {
                    d.kind = crate::app::EXPORT_MP3;
                }
            }
        });
    }

    /// The zooms that smart focus made for a clip go where its mouse goes.
    fn zooms_follow(&mut self, was: &Clip) {
        let log = was.media_id().and_then(|m| self.project.media(m)).is_some_and(|m| m.cursor_log.is_some());
        let Some(c) = self.project.clip(was.id).filter(|_| log).cloned() else { return };
        let k = c.duration / was.duration.max(1e-6);
        for z in self.project.zooms.iter_mut().filter(|z| z.auto) {
            if z.time > was.end() + 1e-6 {
                // (as far as the clips after it)
                z.time += c.end() - was.end();
            } else if z.time >= was.start - 1e-6 {
                z.time = c.start + (z.time - was.start) * k;
            }
        }
        self.project.zooms.sort_by(|a, b| a.time.total_cmp(&b.time));
    }

    /// Speed: the clip keeps the same source material and gets shorter or
    /// longer; clips after it move along when it needs the room.
    pub fn speed_control(&mut self, ui: &mut egui::Ui, id: Id) {
        let Some((ti, ci)) = self.project.find_clip(id) else { return };
        let c = self.project.tracks[ti].clips[ci].clone();
        if matches!(c.content, ClipContent::Text(_) | ClipContent::Shape(_)) {
            ui.label(RichText::new("Speed applies to video and audio clips.").weak().small());
            return;
        }
        let mut pct = (c.speed * 100.0) as f32;
        let mut set = None;
        ui.horizontal_wrapped(|ui| {
            // (typing counts when it's finished: "200" isn't 2, 20 and 200)
            let r = ui.add(crate::theme::num(&mut pct).speed(1.0).range(10.0..=1600.0).suffix(" %").update_while_editing(false));
            if r.drag_started() {
                // everything is worked out from how it was before the drag
                let starts = self.project.tracks[ti].clips.iter().map(|o| (o.id, o.start)).collect();
                self.speed_edit = Some(crate::app::SpeedEdit { before: c.clone(), clip: id, src: c.src_len(), starts });
            }
            if r.changed() {
                set = Some((pct, r.dragged()));
            }
            for v in [50.0, 100.0, 150.0, 200.0] {
                if ui.small_button(format!("{v:.0}%")).clicked() {
                    set = Some((v, false));
                }
            }
        });
        if let Some((pct, dragging)) = set {
            let mut src = c.src_len();
            if let Some(e) = self.speed_edit.as_ref().filter(|e| dragging && e.clip == id) {
                src = e.src;
                // (tiny lengths passed on the way don't shorten them for good)
                if let Some(o) = self.project.clip_mut(id) {
                    (o.trans_in, o.trans_out, o.fade_in, o.fade_out) = (e.before.trans_in, e.before.trans_out, e.before.fade_in, e.before.fade_out);
                }
                for (o, s) in &e.starts {
                    if let Some(o) = self.project.clip_mut(*o) {
                        o.start = *s;
                    }
                }
            }
            let speed = pct as f64 / 100.0;
            // what was recorded with it and runs alongside goes as fast
            let with: Vec<(Id, f64)> = self
                .project
                .linked(id)
                .into_iter()
                .filter_map(|o| self.project.clip(o))
                .filter(|o| (o.speed - c.speed).abs() < 1e-6 && (o.start - c.start).abs() < 1.0 && !matches!(o.content, ClipContent::Text(_) | ClipContent::Shape(_)))
                .map(|o| (o.id, o.start - c.start))
                .collect();
            let len = c.src_len();
            // what belongs to it and doesn't: with another speed of its own,
            // or on a locked track
            let left = self.project.linked(id).into_iter().filter(|o| self.project.clip(*o).is_some_and(|o| o.media_id().is_some() && o.start < c.end() && o.end() > c.start)).any(|o| self.project.is_locked(o) || with.iter().all(|w| w.0 != o));
            let mut moved = self.project.set_speed(id, src, speed);
            for (o, off) in with {
                let olen = self.project.clip(o).map(|o| o.src_len()).unwrap_or(len);
                if !self.project.is_locked(o) {
                    moved |= self.project.set_speed(o, olen, speed);
                    if let Some(o) = self.project.clip_mut(o) {
                        o.start = (c.start + off * c.speed / speed).max(0.0);
                    }
                }
            }
            self.zooms_follow(&c);
            if left {
                self.status = "Not everything that was recorded with this clip got the new speed: a piece has a speed of its own, or its track is locked".into();
            } else if moved {
                self.status = "The clips after it on this track moved along; other tracks (captions, music…) stayed".into();
            }
        }
        if (c.speed - 1.0).abs() > 1e-3 && c.media_id().and_then(|m| self.project.media(m)).is_some_and(|m| m.has_audio) {
            ui.label(RichText::new("Sound keeps its pitch when sped up or slowed down.").weak().small());
        }
    }

    pub fn properties(&mut self, ui: &mut egui::Ui) {
        // whatever was edited here, keep the clip inside its gap
        // (not in the middle of a drag: passing through a tiny length would
        // shrink the clip's transitions for good)
        if let Some(id) = self.selected
            && self.tl_idle()
            && !ui.input(|i| i.pointer.any_down())
        {
            self.project.fix_clip(id);
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.heading("Properties");
            self.help_mark(ui, "3-edit/move-size-crop");
        });
        ui.separator();
        let Some(id) = self.selected else {
            ui.label(RichText::new("Select a clip on the timeline or canvas to edit it.").weak());
            return;
        };
        let n = self.selection().len();
        if n > 1 {
            ui.label(RichText::new(format!("{n} clips are selected. What you change here changes the one with the white grips:")).small().weak());
        }
        let (pw, ph) = (self.project.width, self.project.height);
        // (fields of one clip are not those of the next: what is typed in
        // one never ends up in the other)
        let type_into = self.type_into.take() == Some(id);
        ui.push_id(("clip", id), |ui| self.clip_properties(ui, id, pw, ph, type_into));
    }

    fn clip_properties(&mut self, ui: &mut egui::Ui, id: Id, pw: u32, ph: u32, type_into: bool) {
        let dialog = self.plain_dialog("Load a LUT");
        let Some(clip) = self.project.clip(id).cloned() else {
            self.selected = None;
            return;
        };
        let media = clip.media_id().and_then(|m| self.project.media(m)).cloned();
        let fit = media.as_ref().map(|m| self.project.fit_xform(m.width, m.height));
        let fill_scale = media.as_ref().map(|m| (pw as f32 / m.width.max(1) as f32).max(ph as f32 / m.height.max(1) as f32));
        let name = ui.add(egui::Label::new(RichText::new(clip.label(&self.project)).strong()).truncate());
        if let Some(m) = &media {
            name.on_hover_text(m.path.display().to_string());
        }
        if self.project.is_locked(id) {
            ui.label(RichText::new("🔒 This clip's track is locked. Unlock it to edit the clip.").weak());
            ui.disable();
        }
        // the words come first: that is what one wants to change
        if let Some(c) = self.project.clip_mut(id)
            && let ClipContent::Text(t) = &mut c.content
        {
            ui.add_space(4.0);
            let r = if t.keycaps { ui.add(egui::TextEdit::singleline(&mut t.text).desired_width(f32::INFINITY)).on_hover_text("Ctrl+Shift+S, or two shortcuts with a space between them") } else { ui.add(egui::TextEdit::multiline(&mut t.text).desired_rows(3).desired_width(f32::INFINITY)) };
            self.long_text = Some(r.id);
            if cut_text(&mut t.text) {
                self.status = "That is as long as a text can be: about ten pages. Put the rest in another one.".into();
            }
            if type_into {
                r.request_focus();
            }
            if !crate::emoji::installed() && t.text.chars().any(|c| c as u32 >= 0x1f000) {
                ui.label(RichText::new("For emoji in colour, download the emoji set: Annotations › Emoji.").weak().small());
            }
        }
        let (mut start, room) = {
            let next = self.project.find_clip(id).map(|(ti, _)| self.project.tracks[ti].clips.iter().filter(|o| o.id != id && o.start >= clip.end() - 1e-6).map(|o| o.start).fold(1e6, f64::min)).unwrap_or(1e6);
            (clip.start, next - clip.start)
        };
        section(ui, "Timing");
        egui::Grid::new("timing").num_columns(2).show(ui, |ui| {
            ui.label("Start");
            // (typed values count when finished)
            if ui.add(crate::theme::num(&mut start).speed(0.02).range(0.0..=1e6).suffix(" s").fixed_decimals(2).update_while_editing(false)).changed() && (start - clip.start).abs() >= 0.005 {
                // (clicking in and out again rounds the number: that's no move)
                if self.project.linked(id).is_empty() {
                    self.project.move_clip(id, start);
                    if self.project.clip(id).is_some_and(|c| (c.start - start).abs() > 0.005) {
                        self.status = "Another clip is in the way: it was moved as far as there is room".into();
                    }
                    self.reveal = true;
                } else if let Some((ti, _)) = self.project.find_clip(id)
                    && !self.project.move_linked(id, start, ti)
                {
                    self.status = "No room there for this clip and what was recorded with it".into();
                }
            }
            ui.end_row();
            ui.label("Duration");
            let max = media.as_ref().filter(|m| m.kind != MediaKind::Image).map(|m| (m.duration - clip.src_in) / clip.speed).unwrap_or(1e6).min(room).max(0.05);
            let mut dur = clip.duration;
            if ui.add(crate::theme::num(&mut dur).speed(0.02).range(0.05..=1e6).suffix(" s").fixed_decimals(2).update_while_editing(false)).changed()
                && (dur - clip.duration).abs() >= 0.005
                && let Some(c) = self.project.clip_mut(id)
            {
                c.duration = dur.min(max);
                if dur > max + 0.005 {
                    self.status = format!("{max:.2} s is the most: {}", if room < 1e6 && max >= room - 1e-6 { "the next clip begins there" } else { "the file ends there" });
                }
            }
            ui.end_row();
        });
        if media.as_ref().map(|m| m.kind != MediaKind::Image).unwrap_or(false) {
            ui.label("Speed");
            self.speed_control(ui, id);
        }
        let c = self.project.clip_mut(id).unwrap();

        let visual = !c.hide_video && media.as_ref().map(|m| m.has_video()).unwrap_or(true);
        if visual {
            let tnow = self.playhead;
            section(ui, "Position & size");
            if c.end_xform.is_some() {
                let which = if c.edits_end(tnow) { "END" } else { "START" };
                ui.label(RichText::new(format!("Animated — editing the {which} position (move the playhead to the other half of the clip to edit the other end)")).small().color(ACCENT));
            }
            let opacity = &mut c.opacity;
            let second_half = tnow >= c.start + c.duration / 2.0;
            let x = match c.end_xform.as_mut() {
                Some(e) if second_half => e,
                _ => &mut c.xform,
            };
            egui::Grid::new("xf").num_columns(2).show(ui, |ui| {
                drag_f32(ui, "X", &mut x.cx, 1.0, -10000.0..=20000.0, " px");
                drag_f32(ui, "Y", &mut x.cy, 1.0, -10000.0..=20000.0, " px");
                let mut pct = x.scale * 100.0;
                ui.label("Scale");
                if ui.add(crate::theme::num(&mut pct).speed(0.5).range(1.0..=2000.0).suffix(" %")).changed() {
                    x.scale = pct / 100.0;
                }
                ui.end_row();
                drag_f32(ui, "Rotation", &mut x.rotation, 0.5, -360.0..=360.0, "°");
                let mut op = *opacity * 100.0;
                ui.label("Opacity");
                if ui.add(crate::theme::slider(&mut op, 0.0..=100.0).suffix(" %")).changed() {
                    *opacity = op / 100.0;
                }
                ui.end_row();
            });
            ui.horizontal(|ui| {
                if let Some(f) = fit
                    && ui.button("Fit").clicked() {
                        *x = f;
                    }
                if let Some(s) = fill_scale
                    && ui.button("Fill").clicked() {
                        *x = Xform { cx: pw as f32 / 2.0, cy: ph as f32 / 2.0, scale: s, rotation: 0.0 };
                    }
                if ui.button("Centre").clicked() {
                    x.cx = pw as f32 / 2.0;
                    x.cy = ph as f32 / 2.0;
                }
            });

            section(ui, "Animation");
            let mut anim = c.end_xform.is_some();
            if ui.checkbox(&mut anim, "Move / zoom over the length of the clip").changed() {
                c.end_xform = if anim { Some(c.xform) } else { None };
                c.move_span = [0.0, 1.0];
            }
            ui.horizontal_wrapped(|ui| {
                if ui.button("Slow zoom in").on_hover_text("Ken Burns: ends 20% larger").clicked() {
                    let mut e = c.xform;
                    e.scale *= 1.2;
                    c.end_xform = Some(e);
                    c.move_span = [0.0, 1.0];
                }
                if ui.button("Slow zoom out").clicked() {
                    let mut e = c.xform;
                    c.xform.scale *= 1.2;
                    e.scale = c.xform.scale / 1.2;
                    c.end_xform = Some(e);
                    c.move_span = [0.0, 1.0];
                }
                if ui.button("Pan →").clicked() {
                    let mut e = c.xform;
                    e.cx += pw as f32 * 0.1;
                    c.xform.cx -= pw as f32 * 0.1;
                    c.end_xform = Some(e);
                    c.move_span = [0.0, 1.0];
                }
            });

            if media.as_ref().map(|m| m.has_video()).unwrap_or(false) {
                let l = &mut c.look;
                section(ui, "Colour");
                egui::Grid::new("col").num_columns(2).show(ui, |ui| {
                    ui.label("Brightness");
                    ui.add(crate::theme::slider(&mut l.brightness, -0.6..=0.6));
                    ui.end_row();
                    ui.label("Contrast");
                    ui.add(crate::theme::slider(&mut l.contrast, 0.3..=2.5));
                    ui.end_row();
                    ui.label("Saturation");
                    ui.add(crate::theme::slider(&mut l.saturation, 0.0..=2.5));
                    ui.end_row();
                    ui.label("Temperature");
                    ui.add(crate::theme::slider(&mut l.temperature, -1.0..=1.0));
                    ui.end_row();
                    ui.label("Vignette");
                    ui.add(crate::theme::slider(&mut l.vignette, 0.0..=1.0));
                    ui.end_row();
                });
                ui.label(RichText::new("Filters").small().weak());
                ui.horizontal_wrapped(|ui| {
                    let mut set = |b: f32, c: f32, s: f32, t: f32, v: f32| {
                        l.brightness = b;
                        l.contrast = c;
                        l.saturation = s;
                        l.temperature = t;
                        l.vignette = v;
                    };
                    if ui.button("Original").clicked() {
                        set(0.0, 1.0, 1.0, 0.0, 0.0);
                    }
                    if ui.button("Vivid").clicked() {
                        set(0.02, 1.15, 1.35, 0.0, 0.0);
                    }
                    if ui.button("Warm").clicked() {
                        set(0.02, 1.05, 1.1, 0.55, 0.0);
                    }
                    if ui.button("Cool").clicked() {
                        set(0.0, 1.05, 0.95, -0.55, 0.0);
                    }
                    if ui.button("Vintage").clicked() {
                        set(0.05, 0.85, 0.6, 0.45, 0.45);
                    }
                    if ui.button("Noir").clicked() {
                        set(-0.03, 1.4, 0.0, 0.0, 0.5);
                    }
                    if ui.button("Faded").clicked() {
                        set(0.08, 0.75, 0.8, 0.0, 0.0);
                    }
                });
                egui::CollapsingHeader::new("Colour wheels (lift · gamma · gain)").show(ui, |ui| {
                    egui::Grid::new("wheels").num_columns(5).show(ui, |ui| {
                        ui.label("");
                        ui.label("All");
                        ui.label(RichText::new("R").color(Color32::from_rgb(240, 90, 90)));
                        ui.label(RichText::new("G").color(Color32::from_rgb(90, 220, 110)));
                        ui.label(RichText::new("B").color(Color32::from_rgb(100, 150, 255)));
                        ui.end_row();
                        for (name, arr, lo, hi, neutral) in [
                            ("Lift", &mut l.lift, -0.5f32, 0.5f32, 0.0f32),
                            ("Gamma", &mut l.gamma, 0.3, 3.0, 1.0),
                            ("Gain", &mut l.gain, 0.3, 2.5, 1.0),
                        ] {
                            ui.label(name);
                            let mut all = (arr[0] + arr[1] + arr[2]) / 3.0;
                            if ui.add(crate::theme::num(&mut all).speed(0.005).range(lo..=hi)).changed() {
                                let d = all - (arr[0] + arr[1] + arr[2]) / 3.0;
                                for v in arr.iter_mut() {
                                    *v = (*v + d).clamp(lo, hi);
                                }
                            }
                            for v in arr.iter_mut() {
                                ui.add(crate::theme::num(v).speed(0.005).range(lo..=hi));
                            }
                            if ui.small_button("↺").clicked() {
                                *arr = [neutral; 3];
                            }
                            ui.end_row();
                        }
                    });
                });
                ui.horizontal(|ui| {
                    let name = l.lut.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().to_string());
                    if ui.button(if name.is_some() { "Change LUT…" } else { "Load .cube LUT…" }).clicked()
                        && let Some(p) = dialog.add_filter("3D LUT", &["cube"]).pick_file() {
                            match crate::color::Cube::load(&p) {
                                Ok(_) => l.lut = Some(p),
                                Err(e) => self.error = Some(format!("Could not use that LUT: {e}")),
                            }
                        }
                    if let Some(n) = name {
                        ui.label(RichText::new(n).small());
                        if ui.small_button("✕").clicked() {
                            l.lut = None;
                        }
                    }
                });
                if l.lut.is_some() {
                    ui.add(crate::theme::slider(&mut l.lut_mix, 0.0..=1.0).text("LUT strength"));
                }
                ui.checkbox(&mut l.blur_fill, "Fill the rest with a blurred copy").on_hover_text("For upright or small video: no black bars beside it");
                section(ui, "Crop (source pixels)");
                // (a bit of the picture always stays)
                let (mw, mh) = media.as_ref().map(|m| (m.width as f32, m.height as f32)).unwrap_or((8000.0, 8000.0));
                let most = [mw - l.crop[2], mh - l.crop[3], mw - l.crop[0], mh - l.crop[1]].map(|v| (v - 16.0).max(0.0));
                egui::Grid::new("crop").num_columns(4).show(ui, |ui| {
                    for (i, n) in ["Left", "Top", "Right", "Bottom"].iter().enumerate() {
                        ui.label(*n);
                        ui.add(crate::theme::num(&mut l.crop[i]).speed(1.0).range(0.0..=most[i]));
                        if i % 2 == 1 {
                            ui.end_row();
                        }
                    }
                });
                ui.label(RichText::new("At least 16 pixels of the picture stay.").weak().small());
                section(ui, "Style");
                egui::Grid::new("style").num_columns(2).show(ui, |ui| {
                    drag_f32(ui, "Rounded corners", &mut l.corner, 0.5, 0.0..=500.0, " px");
                    ui.label("Border");
                    ui.horizontal(|ui| {
                        ui.add(crate::theme::num(&mut l.border).speed(0.2).range(0.0..=60.0).suffix(" px"));
                        ui.color_edit_button_srgba_unmultiplied(&mut l.border_color);
                    });
                    ui.end_row();
                    drag_f32(ui, "Drop shadow", &mut l.shadow, 0.5, 0.0..=200.0, " px");
                    ui.label("Darkness");
                    ui.scope(|ui| {
                        ui.spacing_mut().slider_width = 80.0;
                        ui.add(crate::theme::slider(&mut l.shadow_opacity, 0.0..=1.0));
                    });
                    ui.end_row();
                });
                if ui.button("Picture-in-picture look").on_hover_text("Rounded corners, white border and a soft shadow").clicked() {
                    l.corner = 24.0;
                    l.border = 4.0;
                    l.border_color = [255, 255, 255, 255];
                    l.shadow = 30.0;
                }
                section(ui, "Remove a colour (green screen)");
                ui.checkbox(&mut l.chroma, "Remove colour");
                if l.chroma {
                    ui.horizontal(|ui| {
                        let mut c3 = [l.chroma_color[0], l.chroma_color[1], l.chroma_color[2], 255];
                        if ui.color_edit_button_srgba_unmultiplied(&mut c3).changed() {
                            l.chroma_color = [c3[0], c3[1], c3[2]];
                        }
                        if ui.small_button("Green").clicked() {
                            l.chroma_color = [0, 255, 0];
                        }
                        if ui.small_button("Blue").clicked() {
                            l.chroma_color = [0, 70, 255];
                        }
                    });
                    ui.add(crate::theme::slider(&mut l.chroma_tolerance, 0.05..=0.8).text("Tolerance"));
                }
            }
        }

        let keycaps = matches!(&c.content, ClipContent::Text(t) if t.keycaps);
        let scale = c.xform.scale;
        if !matches!(&c.content, ClipContent::Text(t) if t.caption) && !matches!(media.as_ref().map(|m| m.kind), Some(MediaKind::Audio)) {
            ui.add_space(4.0);
            ui.checkbox(&mut c.pinned, "Stay put when the picture zooms").on_hover_text("For logos, titles and watermarks: zoom-n-pan leaves this clip alone. Captions always stay put.");
        }
        match &mut c.content {
            ClipContent::Text(t) => {
                section(ui, "Text");
                egui::Grid::new("txt").num_columns(2).show(ui, |ui| {
                    ui.label("Font");
                    font_picker(ui, &mut t.family);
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
                    if !keycaps {
                    ui.label("Line length");
                    ui.horizontal(|ui| {
                        let mut on = t.wrap > 0.0;
                        if ui.checkbox(&mut on, "").on_hover_text("Break lines that get longer than this").changed() {
                            t.wrap = if on { caption_wrap(pw, scale, t.padding) } else { 0.0 };
                        }
                        ui.add_enabled(on, crate::theme::num(&mut t.wrap).speed(2.0).range(if on { 40.0..=20000.0 } else { 0.0..=20000.0 }).suffix(" px"));
                    });
                    ui.end_row();
                    drag_f32(ui, "Typewriter", &mut t.typewriter, 0.05, 0.0..=20.0, " s");
                    }
                    if !keycaps {
                    ui.label("Shape");
                    egui::ComboBox::from_id_salt("txt-style").selected_text(t.style.label()).show_ui(ui, |ui| {
                        for st in BoxStyle::ALL {
                            ui.selectable_value(&mut t.style, st, st.label());
                        }
                    });
                    ui.end_row();
                    }
                    if t.style.has_tail() && !keycaps {
                        ui.label("Tail");
                        ui.horizontal(|ui| {
                            ui.add(crate::theme::num(&mut t.tail.0).speed(0.01).range(-3.0..=3.0).prefix("x "));
                            ui.add(crate::theme::num(&mut t.tail.1).speed(0.01).range(-3.0..=3.0).prefix("y "));
                        });
                        ui.end_row();
                    }
                    ui.label("Outline");
                    ui.horizontal(|ui| {
                        ui.color_edit_button_srgba_unmultiplied(&mut t.outline);
                        ui.add(crate::theme::num(&mut t.outline_width).speed(0.2).range(0.0..=40.0).suffix(" px"));
                    });
                    ui.end_row();
                });
                if !keycaps && ui.checkbox(&mut t.caption, "Caption (included in .srt export)").changed() && t.caption && t.wrap == 0.0 {
                    t.wrap = caption_wrap(pw, scale, t.padding);
                }
            }
            ClipContent::Shape(s) if s.kind == ShapeKind::Emoji => {
                section(ui, "Emoji");
                egui::Grid::new("emo").num_columns(2).show(ui, |ui| {
                    let mut sz = s.w;
                    ui.label("Size");
                    if ui.add(crate::theme::num(&mut sz).speed(1.0).range(8.0..=4000.0).suffix(" px")).changed() {
                        s.w = sz;
                        s.h = sz;
                    }
                    ui.end_row();
                });
                ui.label(RichText::new(crate::emoji::PACK_CREDIT).weak().small());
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
        self.style_ui(ui, id);
        let Some(c) = self.project.clip_mut(id) else { return };

        if visual {
            section(ui, "Transitions");
            for (label, slot) in [("In", &mut c.trans_in), ("Out", &mut c.trans_out)] {
                ui.horizontal(|ui| {
                    ui.label(label);
                    let cur = slot.map(|t| t.kind.label()).unwrap_or("None");
                    egui::ComboBox::from_id_salt(("tr", label)).selected_text(cur).show_ui(ui, |ui| {
                        if ui.selectable_label(slot.is_none(), "None").clicked() {
                            *slot = None;
                        }
                        for cat in TransitionCat::ALL {
                            ui.label(RichText::new(cat.label()).weak().small());
                            for &k in TransitionKind::ALL.iter().filter(|k| k.category() == cat) {
                                if ui.selectable_label(slot.map(|t| t.kind) == Some(k), k.label()).clicked() {
                                    *slot = Some(Transition { kind: k, duration: slot.map(|t| t.duration).unwrap_or(0.6) });
                                }
                            }
                        }
                    });
                    if let Some(t) = slot {
                        ui.add(crate::theme::num(&mut t.duration).speed(0.02).range(0.05..=10.0).suffix(" s"));
                    }
                });
            }
        }

        if media.as_ref().map(|m| m.has_audio).unwrap_or(false) {
            section(ui, "Audio");
            let mut pct = c.volume * 100.0;
            ui.horizontal(|ui| {
                ui.label("Volume");
                if ui.add(crate::theme::slider(&mut pct, 0.0..=400.0).suffix(" %")).changed() {
                    c.volume = pct / 100.0;
                }
            });
            ui.horizontal(|ui| {
                ui.label("Fade in");
                ui.add(crate::theme::num(&mut c.fade_in).speed(0.05).range(0.0..=30.0).suffix(" s"));
                ui.label("out");
                ui.add(crate::theme::num(&mut c.fade_out).speed(0.05).range(0.0..=30.0).suffix(" s"));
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

/// Family, bold and italic. A font that isn't on this computer (a project
/// from another one) is said to be missing.
fn font_picker(ui: &mut egui::Ui, family: &mut String) {
    const USUAL: [(&str, &str); 3] = [("sans-serif", "Standard"), ("serif", "Serif"), ("monospace", "Monospace")];
    let ctx = ui.ctx().clone();
    let all = crate::text::families(move || ctx.request_repaint());
    let (mut base, mut bold, mut italic) = crate::text::split_style(family);
    let was = (base.clone(), bold, italic);
    let usual = USUAL.iter().find(|u| u.0 == base).map(|u| u.1);
    let find_id = ui.scope_id().with("find a font");
    ui.vertical(|ui| {
        ui.horizontal(|ui| {
            let combo = egui::ComboBox::from_id_salt("font").width(96.0).truncate().height(320.0).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).selected_text(usual.unwrap_or(&base).to_string());
            combo.show_ui(ui, |ui| {
                let mut find: String = ui.data(|d| d.get_temp(find_id)).unwrap_or_default();
                let r = ui.add(egui::TextEdit::singleline(&mut find).hint_text("Search").desired_width(200.0));
                if r.changed() {
                    ui.data_mut(|d| d.insert_temp(find_id, find.clone()));
                }
                let find = find.to_lowercase();
                let mut chosen = false;
                for (name, label) in USUAL.iter().filter(|u| u.1.to_lowercase().contains(&find)) {
                    if ui.selectable_label(base == *name, *label).clicked() {
                        base = name.to_string();
                        chosen = true;
                    }
                }
                ui.separator();
                match all {
                    Some(all) => {
                        for n in all.iter().filter(|n| n.to_lowercase().contains(&find)) {
                            if ui.selectable_label(base.eq_ignore_ascii_case(n), n).clicked() {
                                base = n.clone();
                                chosen = true;
                            }
                        }
                    }
                    None => {
                        ui.spinner();
                    }
                }
                if chosen {
                    ui.data_mut(|d| d.remove::<String>(find_id));
                    ui.close();
                }
            });
            ui.toggle_value(&mut bold, RichText::new("B").strong()).on_hover_text("Bold");
            ui.toggle_value(&mut italic, RichText::new("I").italics()).on_hover_text("Italic");
        });
        if usual.is_none() && !["", "sans"].contains(&base.as_str()) && all.is_some_and(|all| !all.iter().any(|n| n.to_lowercase() == base.to_lowercase())) {
            ui.label(RichText::new("This font isn't on this computer: the standard one is shown.").small().color(crate::theme::MUTED));
        }
    });
    if (base.clone(), bold, italic) != was {
        *family = format!("{base}{}{}", if bold { ":bold" } else { "" }, if italic { ":italic" } else { "" });
    }
}
