//! Left-panel tabs for the Library, Behaviors, Animations, Cursor Effects
//! and Voice Narration, with live preview tiles drawn by CamTux's own
//! compositor.

use crate::app::{ACCENT, App, fmt_time};
use crate::library::{self, Asset};
use crate::model::*;
use crate::motion::{Anim, AnimKind, AnimState, Behavior, BehaviorPreset, During, Ease, Stage};
use eframe::egui::{self, Color32, RichText, Sense, vec2};
use std::path::PathBuf;

fn section(ui: &mut egui::Ui, title: &str) {
    crate::theme::section(ui, title);
}

/// A running voice-narration recording.
pub struct Narration {
    pub child: Option<std::process::Child>,
    pub path: PathBuf,
    /// Timeline time when playback started, and the wall clock then.
    pub start: f64,
    pub began: std::time::Instant,
    /// When the microphone's first sample really arrived, and what became of
    /// it.
    pub heard: crate::record::Monitor,
    /// Nothing plays meanwhile (it began at the end of the timeline).
    pub alone: bool,
}

impl Drop for Narration {
    /// Closing CamTux mid-narration still finishes the file and never
    /// leaves the recorder running.
    fn drop(&mut self) {
        if let Some(c) = self.child.take() {
            crate::record::stop_narration(c);
        }
    }
}

/// Small demo projects for the preview tiles.
fn behavior_demo(b: BehaviorPreset) -> Project {
    let mut p = Project { width: 320, height: 180, fps: 30, background: [18, 22, 32, 255], ..Default::default() };
    let t = TextAnn { text: "Abc".into(), size: 46.0, color: [12, 30, 28, 255], background: [46, 204, 170, 255], padding: 12.0, corner: 14.0, ..Default::default() };
    let mut c = p.make_clip(ClipContent::Text(t), 0.15, 2.7);
    c.xform = Xform { cx: 160.0, cy: 90.0, scale: 1.0, rotation: 0.0 };
    c.behavior = Some(b.behavior());
    p.tracks[0].clips.push(c);
    p
}

fn anim_demo(k: AnimKind) -> Project {
    let mut p = crate::transitions::demo_project(TransitionKind::Fade);
    p.tracks[1].clips.clear();
    let c = &mut p.tracks[0].clips[0];
    c.xform.scale = 0.7;
    let base = c.xform;
    let to = k.target(AnimState::default(), base, 1.0, (320.0, 180.0));
    let to = if k == AnimKind::Restore { AnimState::default() } else { to };
    // Restore needs something to undo: tilt and grow first
    if k == AnimKind::Restore {
        c.anims.push(Anim { id: 1, kind: AnimKind::Custom, start: 0.0, duration: 0.0, ease: Ease::Linear, to: AnimState { scale: 1.3, rot: -10.0, ..Default::default() }, phase: 0.0, norm: 0.0, from: None });
    }
    c.anims.push(Anim { id: 2, kind: k, start: 0.3, duration: 1.0, ease: Ease::InOut, to, phase: 0.0, norm: 0.0, from: None });
    p
}

fn library_demo(a: &Asset) -> Project {
    let mut p = Project { width: 1920, height: 1080, fps: 30, background: [44, 52, 68, 255], ..Default::default() };
    library::insert(&mut p, a, 0.0, None);
    p
}

impl App {
    /// One preview tile: a still when idle, the animation looping on hover.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn studio_tile(&mut self, ui: &mut egui::Ui, key: &str, label: &str, selected: bool, budget: &mut u32, still: f64, loop_len: f64, make: &dyn Fn() -> Project) -> egui::Response {
        let avail = ui.available_width().max(120.0);
        let cols = ((avail + 6.0) / 136.0).floor().max(2.0);
        let tw = ((avail - 6.0 * (cols - 1.0)) / cols - 0.5).clamp(60.0, 160.0);
        let tile = vec2(tw, tw * 9.0 / 16.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(tile.x, tile.y + 17.0), Sense::click_and_drag());
        let img_rect = egui::Rect::from_min_size(rect.min, tile);
        let now = ui.input(|i| i.time);
        if self.trans_prev.is_none() {
            self.trans_prev = crate::transitions::preview_renderer();
        }
        let frame = |app: &mut App, t: f64| -> Option<egui::ColorImage> {
            let r = app.trans_prev.as_mut()?;
            let pm = r.render(&make(), t, 224);
            Some(egui::ColorImage::from_rgba_premultiplied([pm.width() as usize, pm.height() as usize], pm.data()))
        };
        let mut tex = None;
        if resp.hovered() {
            let start = match &self.asset_anim {
                Some((k, st, _)) if k == key => *st,
                _ => now,
            };
            if let Some(img) = frame(self, (now - start) % loop_len.max(0.5)) {
                match &mut self.asset_anim {
                    Some((k, _, t)) if k == key => t.set(img, egui::TextureOptions::LINEAR),
                    _ => self.asset_anim = Some((key.to_string(), start, ui.ctx().load_texture("asset-anim", img, egui::TextureOptions::LINEAR))),
                }
            }
            tex = self.asset_anim.as_ref().map(|a| a.2.id());
            ui.ctx().request_repaint();
        } else if let Some(t) = self.asset_thumbs.get(key) {
            tex = Some(t.id());
        } else if *budget > 0 {
            *budget -= 1;
            if let Some(img) = frame(self, still) {
                let t = ui.ctx().load_texture(format!("asset-{key}"), img, egui::TextureOptions::LINEAR);
                tex = Some(t.id());
                self.asset_thumbs.insert(key.to_string(), t);
            }
        } else {
            ui.ctx().request_repaint();
        }
        let painter = ui.painter_at(rect);
        match tex {
            Some(id) => {
                painter.image(id, img_rect, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
            }
            None => {
                painter.rect_filled(img_rect, 4.0, crate::theme::BG2);
            }
        }
        let stroke = if selected {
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
            label,
            egui::FontId::proportional(11.0),
            if selected { ACCENT } else { crate::theme::MUTED },
        );
        resp
    }

    fn selected_visual(&self) -> Option<&Clip> {
        let c = self.selected.and_then(|id| self.project.clip(id))?;
        let audio = c.media_id().and_then(|m| self.project.media(m)).is_some_and(|m| m.kind == MediaKind::Audio);
        (!audio).then_some(c)
    }

    // ------------------------------------------------------------- library

    pub fn library_tab(&mut self, ui: &mut egui::Ui) {
        if self.lib_assets.is_none() {
            let mut v = library::builtins();
            v.extend(library::load_user());
            self.lib_assets = Some(v);
        }
        ui.label(RichText::new("Ready-made animated titles, lower thirds and more. Hover to preview, drag to the timeline, or double-click to add at the playhead.").weak().small());
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("🔍");
            ui.add(egui::TextEdit::singleline(&mut self.lib_search).hint_text("Search the library").desired_width(ui.available_width()));
        });
        let assets = self.lib_assets.clone().unwrap_or_default();
        let mut cats: Vec<String> = vec![];
        for a in &assets {
            if !cats.contains(&a.category) {
                cats.push(a.category.clone());
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
            if ui.selectable_label(self.lib_cat.is_none(), "All").clicked() {
                self.lib_cat = None;
            }
            for c in &cats {
                if ui.selectable_label(self.lib_cat.as_ref() == Some(c), c).clicked() {
                    self.lib_cat = Some(c.clone());
                }
            }
        });
        // the picked asset
        let picked = self.lib_pick.as_ref().and_then(|k| assets.iter().find(|a| &a.key() == k)).cloned();
        if let Some(a) = &picked {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&a.name).color(ACCENT).strong());
                ui.label(RichText::new(format!("{:.1} s", a.duration())).weak());
                if ui.button("Add at playhead").clicked() {
                    self.add_asset(a);
                }
                if !a.builtin {
                    let confirm = self.lib_confirm_delete.as_ref() == Some(&a.key());
                    if ui.button(if confirm { "Really delete?" } else { "Delete" }).clicked() {
                        if confirm {
                            if let Some(f) = &a.file {
                                let _ = std::fs::remove_file(f);
                            }
                            self.lib_assets = None;
                            self.lib_pick = None;
                            self.lib_confirm_delete = None;
                        } else {
                            self.lib_confirm_delete = Some(a.key());
                        }
                    }
                }
            });
        } else {
            // (the row is always there: when it came with the first click the
            // tiles jumped away under the second)
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.add_enabled(false, egui::Button::new("Add at playhead"));
                ui.label(RichText::new("Click an item first").weak().small());
            });
        }
        ui.add_space(6.0);
        let q = self.lib_search.trim().to_lowercase();
        if !q.is_empty() && !assets.iter().any(|a| self.lib_cat.as_ref().is_none_or(|c| *c == a.category) && a.name.to_lowercase().contains(&q)) {
            nothing_found(ui, &mut self.lib_search);
        }
        let mut budget = 4;
        for cat in &cats {
            if self.lib_cat.as_ref().is_some_and(|c| c != cat) {
                continue;
            }
            let list: Vec<&Asset> = assets.iter().filter(|a| &a.category == cat && (q.is_empty() || a.name.to_lowercase().contains(&q))).collect();
            if list.is_empty() {
                continue;
            }
            section(ui, cat);
            let avail = ui.available_width();
            ui.horizontal_wrapped(|ui| {
                ui.set_max_width(avail);
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for a in list {
                    let key = a.key();
                    let dur = a.duration();
                    let sel = self.lib_pick.as_ref() == Some(&key);
                    let a2 = a.clone();
                    let r = self.studio_tile(ui, &key, &a.name, sel, &mut budget, (dur * 0.5).min(1.6), (dur + 0.6).min(7.0), &move || library_demo(&a2));
                    crate::timeline::drag_tile(&r, &a.name, || crate::timeline::DragNew::Asset(Box::new(a.clone())));
                    if r.clicked() {
                        self.lib_pick = Some(key.clone());
                    }
                    if r.double_clicked() {
                        self.add_asset(a);
                    }
                    r.on_hover_text(format!("{} — drag to the timeline, or double-click to add at the playhead", a.name));
                }
            });
        }
        section(ui, "Save to your library");
        ui.label(RichText::new("Select a clip on the timeline (titles, shapes, media…) and save it to reuse in any project.").weak().small());
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.lib_name).hint_text("Asset name").desired_width(ui.available_width() - 60.0));
            let can = self.selected.is_some() && !self.lib_name.trim().is_empty();
            let replacing = self.lib_confirm_replace.as_deref() == Some(library::clean_name(&self.lib_name).as_str());
            if ui.add_enabled(can, egui::Button::new(if replacing { "Replace" } else { "Save" })).clicked() {
                let ids: Vec<Id> = self.selected.into_iter().collect();
                let replace = replacing;
                match library::save_user(&self.project, &ids, &self.lib_name, replace) {
                    Ok(_) => {
                        self.status = format!("Saved \"{}\" to your library", self.lib_name.trim());
                        self.lib_name.clear();
                        self.lib_confirm_replace = None;
                        self.lib_assets = None;
                        self.asset_thumbs.retain(|k, _| !k.starts_with("u/"));
                    }
                    Err(library::SaveError::Exists(n)) => {
                        self.status = format!("\"{n}\" already exists: press Replace to overwrite it");
                        self.lib_confirm_replace = Some(n);
                    }
                    Err(library::SaveError::Other(e)) => self.error = Some(e),
                }
            }
        });
    }

    fn add_asset(&mut self, a: &Asset) {
        self.add_asset_at(a, self.playhead, None);
    }

    pub fn add_asset_at(&mut self, a: &Asset, t: f64, on: Option<usize>) {
        // (what only lies on top ends with the video, when all of it still
        // gets its turn)
        let still = |c: &Clip| c.media_id().is_none_or(|m| a.media.iter().any(|x| x.id == m && x.kind == MediaKind::Image));
        let (at, room) = self.project.on_top(t, a.duration());
        let mut short = a.clone();
        let a = if room < a.duration() && at == t && a.clips.iter().all(|(_, c)| still(c) && c.start + 0.5 < room) {
            short.clips.iter_mut().for_each(|(_, c)| c.duration = c.duration.min(room - c.start));
            &short
        } else {
            a
        };
        let ids = library::insert(&mut self.project, a, t, on);
        self.selected = ids.last().copied();
        // (its own videos and sounds need a thumbnail and waveform)
        let new: Vec<MediaItem> = self.project.media.iter().filter(|m| !self.asked_assets.contains(&(m.id, m.path.clone()))).cloned().collect();
        for m in new {
            self.spawn_assets(m);
        }
        self.status = format!("Added {}", a.name);
    }

    // ------------------------------------------------------------ behaviors

    pub fn behaviors_tab(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Behaviors animate a clip as it arrives (In), while it's on screen (During) and as it leaves (Out). Hover to preview, click to apply to the selected clip.").weak().small());
        ui.add_space(4.0);
        let has_sel = self.selected_visual().is_some();
        let current = self.selected_visual().and_then(|c| c.behavior);
        let mut budget = 6;
        let avail = ui.available_width();
        ui.horizontal_wrapped(|ui| {
            ui.set_max_width(avail);
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for b in BehaviorPreset::ALL {
                let key = format!("beh/{b:?}");
                let sel = current.map(|c| c.name) == Some(b);
                let r = self.studio_tile(ui, &key, b.label(), sel, &mut budget, 0.5, 3.1, &move || behavior_demo(b));
                if r.clicked() || r.double_clicked() {
                    self.apply_behavior(b);
                }
                r.on_hover_text(format!("{} — click to apply to the selected clip", b.label()));
            }
        });
        if !has_sel {
            ui.label(RichText::new("Select a text, shape, image or video clip to apply one.").weak().small());
            return;
        }
        let Some(mut b) = current else { return };
        let is_text = self.selected_visual().is_some_and(|c| matches!(c.content, ClipContent::Text(_)));
        section(ui, &format!("{} settings", b.name.label()));
        let mut changed = false;
        egui::Grid::new("beh").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            changed |= stage_combo(ui, "In", "beh-in", &mut b.in_style);
            ui.label("In time");
            changed |= ui.add(crate::theme::slider(&mut b.in_dur, 0.0..=3.0).suffix(" s")).changed();
            ui.end_row();
            ui.label("During");
            egui::ComboBox::from_id_salt("beh-during").selected_text(b.during.label()).show_ui(ui, |ui| {
                for d in During::ALL {
                    changed |= ui.selectable_value(&mut b.during, d, d.label()).changed();
                }
            });
            ui.end_row();
            ui.label("Loop time");
            changed |= ui.add(crate::theme::slider(&mut b.loop_secs, 0.2..=6.0).suffix(" s")).changed();
            ui.end_row();
            changed |= stage_combo(ui, "Out", "beh-out", &mut b.out_style);
            ui.label("Out time");
            changed |= ui.add(crate::theme::slider(&mut b.out_dur, 0.0..=3.0).suffix(" s")).changed();
            ui.end_row();
            ui.label("Intensity");
            changed |= ui.add(crate::theme::slider(&mut b.intensity, 0.25..=2.0)).changed();
            ui.end_row();
            if is_text {
                ui.label("Letters");
                changed |= ui.checkbox(&mut b.letters, "Animate letter by letter").changed();
                ui.end_row();
                if b.letters {
                    ui.label("Letter delay");
                    changed |= ui.add(crate::theme::slider(&mut b.stagger, 0.01..=0.3).suffix(" s")).changed();
                    ui.end_row();
                }
            }
        });
        let mut remove = false;
        ui.horizontal(|ui| {
            if ui.button("Remove behavior").clicked() {
                remove = true;
            }
        });
        if let Some(c) = self.selected.and_then(|id| self.project.clip_mut(id)) {
            if remove {
                c.behavior = None;
            } else if changed {
                if b.name != BehaviorPreset::Custom && b != b.name.behavior() {
                    // keep the name; the settings are now the user's own
                }
                c.behavior = Some(b);
            }
        }
    }

    fn apply_behavior(&mut self, b: BehaviorPreset) {
        if self.selected_visual().is_none() {
            self.status = "Select a text, shape, image or video clip first".into();
            return;
        }
        if let Some(c) = self.selected.and_then(|id| self.project.clip_mut(id)) {
            let mut nb: Behavior = b.behavior();
            // keep the user's timing when switching style
            if let Some(old) = c.behavior {
                nb.in_dur = old.in_dur;
                nb.out_dur = old.out_dur;
                nb.intensity = old.intensity;
            }
            c.behavior = Some(nb);
            self.status = format!("Behavior: {}", b.label());
        }
    }

    // ----------------------------------------------------------- animations

    pub fn animations_tab(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Animations change a clip's size, position, angle or opacity over time. Each one is an arrow on the clip. Click one to add it at the playhead.").weak().small());
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Length");
            ui.add(crate::theme::slider(&mut self.anim_dur, 0.1..=5.0).suffix(" s"));
        });
        ui.horizontal(|ui| {
            ui.label("Easing");
            egui::ComboBox::from_id_salt("anim-ease").selected_text(self.anim_ease.label()).show_ui(ui, |ui| {
                for e in Ease::ALL {
                    ui.selectable_value(&mut self.anim_ease, e, e.label());
                }
            });
        });
        let mut budget = 6;
        let avail = ui.available_width();
        ui.horizontal_wrapped(|ui| {
            ui.set_max_width(avail);
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for k in AnimKind::ALL {
                let key = format!("anim/{k:?}");
                let r = self.studio_tile(ui, &key, k.label(), false, &mut budget, 0.85, 2.0, &move || anim_demo(k));
                if r.clicked() {
                    self.add_anim(k);
                }
                r.on_hover_text(format!("{} — {}", k.label(), k.hint()));
            }
        });
        // smart focus
        let cursor_clip = self.selected.and_then(|id| self.project.clip(id)).and_then(|c| c.media_id()).and_then(|m| self.project.media(m)).is_some_and(|m| m.cursor_log.is_some());
        section(ui, "Smart focus");
        ui.label(RichText::new("Zoom in automatically wherever the cursor settles in a screen recording (X11 and Windows recordings carry a cursor log).").weak().small());
        if ui.add_enabled(cursor_clip, egui::Button::new("✨ Add smart focus to the selected recording")).clicked() {
            let n = self.smart_focus();
            self.status = if n == 0 { "No spots to zoom into were found".into() } else { format!("Added {n} zoom{} (see Zoom)", if n == 1 { "" } else { "s" }) };
        }
        // the selected clip's arrows
        let Some(c) = self.selected.and_then(|id| self.project.clip(id)).cloned() else {
            ui.label(RichText::new("Select a clip to animate it.").weak().small());
            return;
        };
        if c.anims.is_empty() {
            return;
        }
        section(ui, "Arrows on this clip");
        let mut anims = c.anims.clone();
        anims.sort_by(|a, b| a.start.total_cmp(&b.start));
        let mut delete = None;
        let mut changed = false;
        for a in &mut anims {
            let sel = self.sel_anim == Some(a.id);
            let head = format!("{} {}  at {}", if sel { "▼" } else { "▶" }, a.kind.label(), fmt_time(c.start + a.start));
            if ui.selectable_label(sel, RichText::new(head).color(if sel { ACCENT } else { crate::theme::TEXT })).clicked() {
                self.sel_anim = if sel { None } else { Some(a.id) };
                if !sel {
                    self.seek(c.start + a.start + a.duration);
                }
            }
            if sel {
                egui::Grid::new(("anim", a.id)).num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                    ui.label("Starts");
                    changed |= ui.add(crate::theme::num(&mut a.start).speed(0.02).range(0.0..=c.duration).suffix(" s")).changed();
                    ui.end_row();
                    ui.label("Length");
                    changed |= ui.add(crate::theme::num(&mut a.duration).speed(0.02).range(0.0..=c.duration).suffix(" s")).changed();
                    ui.end_row();
                    ui.label("Easing");
                    egui::ComboBox::from_id_salt(("ae", a.id)).selected_text(a.ease.label()).show_ui(ui, |ui| {
                        for e in Ease::ALL {
                            changed |= ui.selectable_value(&mut a.ease, e, e.label()).changed();
                        }
                    });
                    ui.end_row();
                    let mut sc = a.to.scale * 100.0;
                    ui.label("End scale");
                    if ui.add(crate::theme::num(&mut sc).speed(1.0).range(1.0..=2000.0).suffix(" %")).changed() {
                        a.to.scale = sc / 100.0;
                        changed = true;
                    }
                    ui.end_row();
                    ui.label("End move");
                    ui.horizontal(|ui| {
                        changed |= ui.add(crate::theme::num(&mut a.to.dx).speed(1.0).prefix("x ")).changed();
                        changed |= ui.add(crate::theme::num(&mut a.to.dy).speed(1.0).prefix("y ")).changed();
                    });
                    ui.end_row();
                    ui.label("End angle");
                    changed |= ui.add(crate::theme::num(&mut a.to.rot).speed(0.5).suffix("°")).changed();
                    ui.end_row();
                    let mut op = a.to.opacity * 100.0;
                    ui.label("End opacity");
                    if ui.add(crate::theme::slider(&mut op, 0.0..=100.0).suffix(" %")).changed() {
                        a.to.opacity = op / 100.0;
                        changed = true;
                    }
                    ui.end_row();
                });
                ui.label(RichText::new("Tip: with the playhead after this arrow, drag or resize the clip on the canvas to set where it ends up.").weak().small());
                if ui.button("Delete arrow").clicked() {
                    delete = Some(a.id);
                }
                ui.add_space(4.0);
            }
        }
        if let Some(cm) = self.project.clip_mut(c.id) {
            if let Some(d) = delete {
                anims.retain(|a| a.id != d);
                changed = true;
                self.sel_anim = None;
            }
            if changed {
                cm.anims = anims;
            }
        }
    }

    pub fn add_anim(&mut self, k: AnimKind) {
        let (w, h) = (self.project.width as f32, self.project.height as f32);
        let ph = self.playhead;
        let (dur, ease) = (self.anim_dur as f64, self.anim_ease);
        // (nothing selected: nothing changes, not even the undo history)
        if self.selected.is_none_or(|i| self.project.clip(i).is_none()) {
            self.status = "Select a clip on the timeline first".into();
            return;
        }
        if self.selected.is_some_and(|i| self.project.is_locked(i)) {
            self.status = "That clip's track is locked".into();
            return;
        }
        let id = self.project.new_id();
        let size = self.selected.and_then(|i| self.project.clip(i)).map(|c| crate::render::content_size(&self.project, c, &mut self.text));
        let Some(c) = self.selected.and_then(|i| self.project.clip_mut(i)) else {
            self.status = "Select a clip on the timeline first".into();
            return;
        };
        // (with the playhead elsewhere: from the clip's beginning)
        let lt = if ph < c.start || ph > c.end() - 0.05 { 0.0 } else { ph - c.start };
        let ph = c.start + lt;
        // (one that is still running then gets to finish)
        let begun: Vec<Anim> = c.anims.iter().filter(|a| a.start <= lt).cloned().collect();
        let prev = crate::motion::anim_state(&begun, f64::MAX);
        let base = c.base_xform_at(ph);
        let fit = size.map(|(sw, sh)| (w / sw.max(1.0)).min(h / sh.max(1.0))).unwrap_or(1.0);
        let to = k.target(prev, base, fit, (w, h));
        let duration = dur.min((c.duration - lt).max(0.05));
        c.anims.push(Anim { id, kind: k, start: lt, duration, ease, to, phase: 0.0, norm: 0.0, from: None });
        self.sel_anim = Some(id);
        self.status = format!("Added {} at {}", k.label(), fmt_time(c.start + lt));
    }

    /// Zoom in where the cursor dwells in the selected recording. Returns
    /// the number of zoom-ins added.
    pub fn smart_focus(&mut self) -> usize {
        let Some(c) = self.selected.and_then(|id| self.project.clip(id)).cloned() else { return 0 };
        let Some(m) = c.media_id().and_then(|m| self.project.media(m)).cloned() else { return 0 };
        let Some(path) = &m.cursor_log else { return 0 };
        let log = crate::media::cursor_log_cached(path);
        if log.samples.is_empty() {
            return 0;
        }
        // recording pixels -> canvas pixels
        let x = c.xform_at(c.start);
        let k = x.scale;
        let (ox, oy) = (x.cx - m.width as f32 * k / 2.0, x.cy - m.height as f32 * k / 2.0);
        let mut spots: Vec<(f64, f64, f32, f32)> = vec![];
        let step = 0.25f32;
        let mut t = c.src_in as f32;
        let end = (c.src_in + c.src_len()) as f32;
        let mut run: Option<(f32, f32, f32)> = None; // start, cx, cy
        while t < end {
            let w0 = log.at(t);
            let w1 = log.at((t + 1.2).min(end));
            if let (Some(a), Some(b)) = (w0, w1) {
                let still = ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt() < 90.0;
                match (&run, still) {
                    (None, true) => run = Some((t, a.0, a.1)),
                    (Some((s, rx, ry)), false) => {
                        if t - s >= 1.2 {
                            spots.push((*s as f64, t as f64, *rx, *ry));
                        }
                        run = None;
                    }
                    _ => {}
                }
            }
            t += step;
        }
        if let Some((s, rx, ry)) = run
            && end - s >= 1.2
        {
            spots.push((s as f64, end as f64, rx, ry));
        }
        if spots.is_empty() {
            return 0;
        }
        // replace smart focus's own earlier zooms inside this clip; zooms
        // placed by hand stay
        drop_auto_zooms(&mut self.project.zooms, c.start, c.end());
        let mut n = 0;
        for (s, e, rx, ry) in spots {
            let (ts, te) = (c.start + (s - c.src_in) / c.speed, c.start + (e - c.src_in) / c.speed);
            let (cx, cy) = (ox + rx * k, oy + ry * k);
            let (id1, id2) = (self.project.new_id(), self.project.new_id());
            self.project.zooms.push(ZoomKey { id: id1, time: ts, ramp: 0.6, scale: 1.8, cx, cy, auto: true });
            self.project.zooms.push(ZoomKey { id: id2, time: te, ramp: 0.6, scale: 1.0, cx: self.project.width as f32 / 2.0, cy: self.project.height as f32 / 2.0, auto: true });
            n += 1;
        }
        self.project.zooms.sort_by(|a, b| a.time.total_cmp(&b.time));
        n
    }

    // --------------------------------------------------------- cursor effects

    pub fn cursor_tab(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Make the mouse easy to follow in screen recordings: highlights, a spotlight, a magnifier and click effects. Works on recordings made by CamTux on Windows, a Mac or X11 (they carry a cursor log).").weak().small());
        ui.add_space(4.0);
        let Some(c) = self.selected.and_then(|id| self.project.clip(id)).cloned() else {
            ui.label(RichText::new("Select a screen recording on the timeline.").weak());
            return;
        };
        let Some(m) = c.media_id().and_then(|m| self.project.media(m)).cloned() else {
            ui.label(RichText::new("Select a screen recording on the timeline.").weak());
            return;
        };
        self.keys_ui(ui, &c);
        let Some(log_path) = m.cursor_log.clone() else {
            ui.label(RichText::new(if cfg!(target_os = "linux") { "This clip has no cursor data. Record with CamTux on X11, Windows or a Mac to use cursor effects. (Wayland's screen-sharing portal doesn't tell apps where the cursor is, so it's drawn into the video there.)" } else { "This clip has no cursor data: it wasn't recorded with CamTux (or on Wayland, which doesn't tell where the cursor is)." }).weak());
            return;
        };
        let layer = *self.cursor_layer_cache.entry(m.id).or_insert_with(|| crate::media::cursor_log_cached(&log_path).layer);
        let mut fx = c.cursor;
        let before = fx;
        section(ui, "Cursor");
        if layer {
            egui::Grid::new("cur").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                ui.label("Size");
                let mut pct = fx.cursor_scale * 100.0;
                if ui.add(crate::theme::slider(&mut pct, 50.0..=400.0).suffix(" %")).changed() {
                    fx.cursor_scale = pct / 100.0;
                }
                ui.end_row();
                ui.label("Smoothing");
                ui.add(crate::theme::slider(&mut fx.smoothing, 0.0..=1.0).suffix(" s"));
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut fx.shadow, "Drop shadow");
                ui.end_row();
                ui.label("");
                ui.checkbox(&mut fx.hide_cursor, "Hide the cursor");
                ui.end_row();
            });
        } else {
            ui.label(RichText::new("The cursor is part of this video. Record with \"Editable cursor\" on to resize, hide or smooth it.").weak().small());
            ui.horizontal(|ui| {
                ui.label("Effect smoothing");
                ui.spacing_mut().slider_width = 72.0;
                ui.add(crate::theme::slider(&mut fx.smoothing, 0.0..=1.0).suffix(" s"));
            });
        }
        section(ui, "Highlight");
        ui.horizontal(|ui| {
            ui.checkbox(&mut fx.highlight, "Highlight");
            ui.color_edit_button_srgba_unmultiplied(&mut fx.color);
            ui.add(crate::theme::num(&mut fx.radius).range(5.0..=200.0).prefix("size "));
        });
        ui.checkbox(&mut fx.glow, "Glow (uses the highlight colour)");
        section(ui, "Spotlight");
        ui.checkbox(&mut fx.spotlight, "Dim everything but the cursor area");
        if fx.spotlight {
            ui.horizontal(|ui| {
                ui.label("Dim");
                ui.add(crate::theme::slider(&mut fx.spot_dim, 0.1..=1.0));
            });
            ui.horizontal(|ui| {
                ui.label("Radius");
                ui.add(crate::theme::slider(&mut fx.spot_radius, 40.0..=600.0));
            });
        }
        section(ui, "Magnify");
        ui.checkbox(&mut fx.magnify, "Magnifying lens");
        if fx.magnify {
            ui.horizontal(|ui| {
                ui.label("Zoom");
                ui.add(crate::theme::slider(&mut fx.mag_zoom, 1.2..=5.0).suffix("×"));
            });
            ui.horizontal(|ui| {
                ui.label("Lens size");
                ui.add(crate::theme::slider(&mut fx.mag_radius, 40.0..=400.0));
            });
        }
        section(ui, "Clicks");
        egui::Grid::new("clicks").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            for (label, slot) in [("Left click", &mut fx.left_click), ("Right click", &mut fx.right_click)] {
                ui.label(label);
                egui::ComboBox::from_id_salt(label).selected_text(slot.label()).show_ui(ui, |ui| {
                    for k in ClickFx::ALL {
                        ui.selectable_value(slot, k, k.label());
                    }
                });
                ui.end_row();
            }
            ui.label("Colour");
            ui.color_edit_button_srgba_unmultiplied(&mut fx.click_color);
            ui.end_row();
            ui.label("Sound");
            ui.vertical(|ui| {
                ui.checkbox(&mut fx.click_sound, "Click sound");
                if fx.click_sound {
                    ui.add(crate::theme::slider(&mut fx.click_volume, 0.1..=2.0).show_value(false));
                }
            });
            ui.end_row();
        });
        ui.add_space(6.0);
        if ui.link("Zoom in where you clicked: Smart focus, in Animations →").clicked() {
            self.left_tab = crate::app::LeftTab::Animations;
        }
        if fx != before {
            // (several selected: all of them that are recordings)
            for id in self.selection() {
                let log = self.project.clip(id).and_then(|c| c.media_id()).and_then(|m| self.project.media(m)).is_some_and(|m| m.cursor_log.is_some());
                if log && let Some(cm) = self.project.clip_mut(id) {
                    cm.cursor = fx;
                }
            }
        }
    }

    // ------------------------------------------------------------ narration

    pub fn narration_tab(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Record your voice while the timeline plays. The recording lands on its own track, lined up with the video.").weak().small());
        ui.add_space(6.0);
        if self.mics.is_empty() && !self.devices_asked {
            self.refresh_devices(ui.ctx());
        }
        let recording = self.narration.is_some();
        ui.add_enabled_ui(!recording, |ui| {
            ui.horizontal(|ui| {
                ui.label("Microphone");
                let cur = match &self.narr_mic {
                    None => "Default microphone".to_string(),
                    Some(m) => self.mics.iter().find(|x| &x.0 == m).map(|x| x.1.clone()).unwrap_or_else(|| m.clone()),
                };
                egui::ComboBox::from_id_salt("narr-mic").width(ui.available_width() - 8.0).selected_text(cur).show_ui(ui, |ui| {
                    if ui.selectable_label(self.narr_mic.is_none(), "Default microphone").clicked() {
                        self.narr_mic = None;
                    }
                    for (n, d) in self.mics.iter().filter(|m| m.0 != "default").cloned().collect::<Vec<_>>() {
                        if ui.selectable_label(self.narr_mic.as_ref() == Some(&n), d).clicked() {
                            self.narr_mic = Some(n);
                        }
                    }
                });
            });
            ui.checkbox(&mut self.narr_mute, "Mute the timeline while recording (use without headphones)");
        });
        ui.add_space(8.0);
        if let Some(n) = &self.narration {
            let el = n.began.elapsed().as_secs_f64();
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            // (where Start was)
            let stop = ui.add(crate::theme::record("■  Stop narration".into())).clicked();
            ui.label(RichText::new(format!("● Recording  {}", fmt_time(el))).color(crate::theme::REC).strong());
            if stop {
                self.stop_narration();
            }
        } else if ui.add(crate::theme::record("●  Start narration".into())).clicked() {
            self.start_narration();
        }
    }

    pub fn start_narration(&mut self) {
        if self.recording_busy() {
            self.status = "Finish the recording first".into();
            return;
        }
        #[cfg(target_os = "macos")]
        {
            use crate::mac::Ask;
            if self.mac_asks.is_some() || self.mac_ask(vec![Ask::Microphone], Self::start_narration) {
                return;
            }
            if !crate::mac::may(Ask::Microphone) {
                self.add_error(Ask::Microphone.refused().into());
                return;
            }
        }
        let dir = self.rec_settings.out_root.join("narration");
        let path = dir.join(format!("narration-{}.wav", crate::system::stamp()));
        match crate::record::start_narration(self.narr_mic.as_deref(), &path) {
            Ok((child, heard)) => {
                self.stop_playback();
                // (at the very end nothing plays: this is said after it)
                let alone = self.playhead >= self.project.duration() - 0.05;
                let start = self.playhead;
                self.narration = Some(Narration { child: Some(child), path, start, began: std::time::Instant::now(), heard, alone });
                if !alone {
                    self.play_from_here(!self.narr_mute);
                }
                self.status = "Recording narration…".into();
            }
            Err(e) => self.error = Some(format!("{e:#}")),
        }
    }

    /// The narration's recorder ended by itself.
    pub fn narration_broke(&mut self) {
        let Some(n) = &self.narration else { return };
        let why = n.heard.said();
        let why = if why.is_empty() { String::new() } else { format!(" ({why})") };
        if n.heard.first.lock().is_ok_and(|f| f.is_some()) {
            self.stop_narration();
            self.add_error(format!("The microphone stopped by itself{why}: the narration up to there was kept."));
        } else {
            // there never was a sound
            let path = n.path.clone();
            self.stop_playback();
            self.narration = None;
            let _ = std::fs::remove_file(path);
            self.status.clear();
            self.add_error(format!("The microphone can't be recorded{why}. Connect one, or choose another one above Start narration."));
        }
    }

    pub fn stop_narration(&mut self) {
        let Some(mut n) = self.narration.take() else { return };
        self.stop_playback();
        let child = n.child.take();
        let changed = n.heard.switched(n.began);
        if !changed.is_empty() {
            self.add_error(format!("The narration was recorded, but the microphone changed on the way:\n\n{}", changed.join("\n")));
        }
        self.remember_settings();
        // the voice starts when the first sample arrived, not when the
        // recorder was started (device open time)
        let first = n.heard.first.lock().ok().and_then(|g| *g).unwrap_or(n.began);
        let lag = if n.alone { 0.0 } else { first.saturating_duration_since(n.began).as_secs_f64().min(2.0) };
        // (or it was already running while playback got ready: leave that out)
        let skip = if n.alone { 0.0 } else { n.began.saturating_duration_since(first).as_secs_f64() };
        let place = n.start + lag;
        // on the track named Narration where there is room, else a new one
        let len = n.began.elapsed().as_secs_f64() + 2.0;
        let ti = self.project.tracks.iter().position(|t| t.name == "Narration" && !t.locked && !t.muted && t.fits(place, len, None)).unwrap_or_else(|| {
            let ti = self.project.add_track();
            self.project.tracks[ti].name = "Narration".into();
            ti
        });
        // (the track and its clip are one step to undo)
        self.hold_step = true;
        let tid = self.project.tracks[ti].id;
        self.import_one(n.path.clone(), Some(crate::app::Placement { track_id: tid, start: place, skip, role: crate::app::Role::Normal, batch: None, link: 0 }), child.map(|c| Box::new(move || crate::record::stop_narration(c)) as Box<dyn FnOnce() + Send>));
        self.playhead = n.start;
        self.status = "Adding the narration…".into();
    }
}

/// Ready-to-use colours for each callout shape.
pub fn callout_preset(style: BoxStyle) -> TextAnn {
    let base = TextAnn { style, size: 56.0, padding: 22.0, corner: 18.0, ..Default::default() };
    let ink = [30, 32, 40, 255];
    match style {
        BoxStyle::Box => TextAnn { text: "Text box".into(), ..base },
        BoxStyle::Pill => TextAnn { text: "New!".into(), color: [12, 30, 28, 255], background: [46, 204, 170, 255], ..base },
        BoxStyle::Speech => TextAnn { text: "Hello there!".into(), color: ink, background: [255, 255, 255, 255], outline: ink, outline_width: 4.0, ..base },
        BoxStyle::Thought => TextAnn { text: "Hmm…".into(), color: ink, background: [255, 255, 255, 255], outline: ink, outline_width: 4.0, tail: (-0.45, 1.25), ..base },
        BoxStyle::Burst => TextAnn { text: "WOW!".into(), color: [150, 20, 20, 255], background: [255, 214, 64, 255], outline: [200, 40, 30, 255], outline_width: 5.0, size: 64.0, ..base },
        BoxStyle::Banner => TextAnn { text: "Special offer".into(), background: [220, 60, 70, 255], ..base },
        BoxStyle::ArrowTag => TextAnn { text: "Next step".into(), color: [40, 20, 0, 255], background: [255, 160, 60, 255], ..base },
        BoxStyle::Ribbon => TextAnn { text: "Winner".into(), background: [60, 120, 230, 255], ..base },
        BoxStyle::Oval => TextAnn { text: "Look here".into(), color: ink, background: [255, 255, 255, 235], outline: [255, 80, 70, 255], outline_width: 5.0, ..base },
        BoxStyle::Sticky => TextAnn { text: "Remember\nthis!".into(), color: [60, 50, 20, 255], background: [255, 236, 120, 255], corner: 0.0, family: "sans-serif".into(), ..base },
    }
}

fn callout_demo(style: BoxStyle) -> Project {
    let mut p = Project { width: 640, height: 360, fps: 30, background: [44, 52, 68, 255], ..Default::default() };
    let mut t = callout_preset(style);
    t.size = 46.0;
    let mut c = p.make_clip(ClipContent::Text(t), 0.0, 3.0);
    c.xform = Xform { cx: 320.0, cy: if style.has_tail() { 140.0 } else { 180.0 }, scale: 1.0, rotation: 0.0 };
    p.tracks[0].clips.push(c);
    p
}

impl App {
    pub fn callout_styles(&mut self, ui: &mut egui::Ui) {
        section(ui, "Callout shapes");
        // (only a text that is on screen: one somewhere else would change
        // without anybody seeing it)
        let ph = self.playhead;
        let sel_text = self.selected.and_then(|id| self.project.clip(id)).is_some_and(|c| c.active_at(ph) && matches!(&c.content, ClipContent::Text(t) if !t.caption));
        ui.label(RichText::new(if sel_text { "Click to give the selected text this shape." } else { "Click to add at the playhead." }).weak().small());
        let mut budget = 4;
        let avail = ui.available_width();
        ui.horizontal_wrapped(|ui| {
            ui.set_max_width(avail);
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for st in BoxStyle::ALL {
                let key = format!("callout/{st:?}");
                let r = self.studio_tile(ui, &key, st.label(), false, &mut budget, 1.0, 1.0, &move || callout_demo(st));
                if r.clicked() {
                    let preset = callout_preset(st);
                    match self.selected.filter(|_| sel_text).and_then(|id| self.project.clip_mut(id)) {
                        Some(Clip { content: ClipContent::Text(t), .. }) => {
                            t.style = st;
                            t.background = preset.background;
                            t.color = preset.color;
                            t.outline = preset.outline;
                            t.outline_width = preset.outline_width;
                            t.tail = preset.tail;
                        }
                        _ => self.add_annotation(ClipContent::Text(preset)),
                    }
                }
            }
        });
    }

    pub fn emoji_browser(&mut self, ui: &mut egui::Ui) {
        section(ui, "Emoji");
        if !crate::emoji::installed() {
            ui.label(RichText::new("The full emoji set (about 1,600 emoji plus skin tones) from Microsoft's open-source Fluent Emoji, in glossy colour. Downloaded once, about 24 MB.").weak().small());
            if self.jobs.emoji_dl.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Downloading emoji…");
                });
            } else if ui.button("⬇  Download emoji").clicked() {
                let (tx, rx) = std::sync::mpsc::channel();
                std::thread::spawn(move || {
                    let r = std::panic::catch_unwind(crate::emoji::download).unwrap_or_else(|_| Err("emoji download failed".into()));
                    let _ = tx.send(r);
                });
                self.jobs.emoji_dl = Some(rx);
            }
            return;
        }
        if self.emoji_index.is_none() {
            self.emoji_index = Some(crate::emoji::index());
        }
        ui.horizontal(|ui| {
            ui.label("🔍");
            ui.add(egui::TextEdit::singleline(&mut self.emoji_search).hint_text("Search emoji").desired_width(ui.available_width()));
        });
        let groups: Vec<&str> = crate::emoji::GROUPS.iter().copied().filter(|g| self.emoji_index.as_ref().is_some_and(|ix| ix.iter().any(|e| e.group == *g))).collect();
        let searching = !self.emoji_search.trim().is_empty();
        if !searching {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                for (i, g) in crate::emoji::GROUPS.iter().enumerate() {
                    if groups.contains(g) && ui.selectable_label(self.emoji_group == i, *g).clicked() {
                        self.emoji_group = i;
                    }
                }
            });
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new("Skin tone").weak().small());
            for (i, (_, c)) in crate::emoji::TONES.iter().enumerate() {
                let (r, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
                ui.painter().circle_filled(r.center(), 7.0, Color32::from_rgb(c[0], c[1], c[2]));
                if self.emoji_tone == i {
                    ui.painter().circle_stroke(r.center(), 8.5, egui::Stroke::new(2.0, ACCENT));
                }
                if resp.clicked() {
                    self.emoji_tone = i;
                }
            }
        });
        let q = self.emoji_search.trim().to_lowercase();
        let group = crate::emoji::GROUPS[self.emoji_group.min(crate::emoji::GROUPS.len() - 1)];
        let list: Vec<crate::emoji::Entry> = self
            .emoji_index
            .as_ref()
            .map(|ix| ix.iter().filter(|e| if searching { e.name.contains(&q) || (!e.chars.is_empty() && e.chars == q) } else { e.group == group }).take(400).cloned().collect())
            .unwrap_or_default();
        if list.is_empty() {
            ui.label(RichText::new("No emoji match.").weak());
        }
        let tone = self.emoji_tone;
        // thumbnails come from a background thread
        if self.emoji_worker.is_none() {
            let (req_tx, req_rx) = std::sync::mpsc::channel::<String>();
            let (res_tx, res_rx) = std::sync::mpsc::channel();
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                while let Ok(slug) = req_rx.recv() {
                    let img = crate::emoji::rasterize(&slug, 64).map(|pm| egui::ColorImage::from_rgba_premultiplied([64, 64], pm.data()));
                    if res_tx.send((slug, img)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
            self.emoji_worker = Some((req_tx, res_rx));
        }
        if let Some((_, rx)) = &self.emoji_worker {
            let done: Vec<(String, Option<egui::ColorImage>)> = rx.try_iter().take(64).collect();
            for (slug, img) in done {
                self.emoji_pending.remove(&slug);
                if let Some(img) = img {
                    let t = ui.ctx().load_texture(format!("emoji-{slug}"), img, egui::TextureOptions::LINEAR);
                    self.emoji_tex.insert(slug, t);
                }
            }
        }
        let avail = ui.available_width();
        ui.horizontal_wrapped(|ui| {
            ui.set_max_width(avail);
            ui.spacing_mut().item_spacing = vec2(2.0, 2.0);
            for e in &list {
                let slug = e.slug_for(tone);
                let (r, resp) = ui.allocate_exact_size(vec2(38.0, 38.0), Sense::click());
                if resp.hovered() {
                    ui.painter().rect_filled(r, 6.0, crate::theme::BG2);
                }
                if !self.emoji_tex.contains_key(&slug)
                    && !self.emoji_pending.contains(&slug)
                    && let Some((tx, _)) = &self.emoji_worker
                    && tx.send(slug.clone()).is_ok()
                {
                    self.emoji_pending.insert(slug.clone());
                }
                if let Some(t) = self.emoji_tex.get(&slug) {
                    ui.painter().image(t.id(), r.shrink(3.0), egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                }
                if resp.clicked() {
                    let shape = ShapeAnn { emoji: slug.clone(), ..ShapeAnn::new(ShapeKind::Emoji) };
                    self.add_annotation(ClipContent::Shape(shape));
                }
                resp.on_hover_text(format!("{}  {}", e.chars, e.name));
            }
        });
        if self.emoji_tex.len() > 1200 && self.emoji_pending.is_empty() {
            self.emoji_tex.clear();
        }
        ui.label(RichText::new(crate::emoji::PACK_CREDIT).weak().small());
    }
}

/// Remove smart focus's own zoom keys in `[c0, c1]`; hand-placed keys stay.
pub fn drop_auto_zooms(zooms: &mut Vec<ZoomKey>, c0: f64, c1: f64) {
    zooms.retain(|z| !z.auto || z.time < c0 || z.time > c1);
}

/// What to say instead of an empty list.
pub fn nothing_found(ui: &mut egui::Ui, search: &mut String) {
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(format!("Nothing here is called \"{}\".", search.trim())).weak());
        if ui.button("Clear the search").clicked() {
            search.clear();
        }
    });
}

fn stage_combo(ui: &mut egui::Ui, label: &str, id: &str, s: &mut Stage) -> bool {
    let mut changed = false;
    ui.label(label);
    egui::ComboBox::from_id_salt(id).selected_text(s.label()).show_ui(ui, |ui| {
        for st in Stage::ALL {
            changed |= ui.selectable_value(s, st, st.label()).changed();
        }
    });
    ui.end_row();
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smart_focus_keeps_manual_zooms() {
        let k = |id, time, auto| ZoomKey { id, time, ramp: 0.5, scale: 2.0, cx: 0.0, cy: 0.0, auto };
        let mut z = vec![k(1, 1.0, false), k(2, 2.0, true), k(3, 3.0, false), k(4, 9.0, true)];
        drop_auto_zooms(&mut z, 0.0, 5.0);
        let ids: Vec<Id> = z.iter().map(|z| z.id).collect();
        assert_eq!(ids, vec![1, 3, 4]);
        // older projects' keys (no "auto" field) load as hand-placed
        let old: ZoomKey = serde_json::from_str(r#"{"id":9,"time":1.0,"ramp":0.5,"scale":2.0,"cx":0.0,"cy":0.0}"#).unwrap();
        assert!(!old.auto);
    }
}
