//! Preview canvas with on-canvas move/scale handles and the transport bar.

use crate::app::{ACCENT, App, LeftTab, fmt_time};
use crate::model::*;
use crate::render::{clamp_zoom_centre, clip_transform, content_size, view_transform};
use eframe::egui::{self, Color32, CursorIcon, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, pos2, vec2};

#[derive(Clone, Copy)]
enum CDrag {
    Move { id: Id, start: Pos2, orig: Xform },
    Scale { id: Id, orig: Xform, d0: f32, center: Pos2 },
    ZoomMove { id: Id, start: Pos2, orig: (f32, f32) },
    ZoomScale { id: Id, orig: f32, d0: f32 },
}

#[derive(Default)]
pub struct CanvasState {
    drag: Option<CDrag>,
}

impl App {
    /// Corners of a clip on screen, plus its screen-space transform.
    fn clip_quad(&mut self, c: &Clip, canvas: Rect) -> Option<([Pos2; 4], tiny_skia::Transform, (f32, f32))> {
        let k = canvas.width() / self.project.width as f32;
        let size = content_size(&self.project, c, &mut self.text);
        let (ts, _) = clip_transform(&self.project, c, self.playhead, k, size);
        let (view, _) = self.canvas_view(canvas);
        let ts = view.pre_concat(ts).post_translate(canvas.left(), canvas.top());
        let mut pts = [
            tiny_skia::Point::from_xy(0.0, 0.0),
            tiny_skia::Point::from_xy(size.0, 0.0),
            tiny_skia::Point::from_xy(size.0, size.1),
            tiny_skia::Point::from_xy(0.0, size.1),
        ];
        ts.map_points(&mut pts);
        Some((pts.map(|p| pos2(p.x, p.y)), ts, size))
    }

    /// Zoom-n-pan view as shown on the canvas (none while editing a zoom).
    fn canvas_view(&self, canvas: Rect) -> (tiny_skia::Transform, f32) {
        if self.left_tab == LeftTab::Effects && self.selected_zoom.is_some() {
            (tiny_skia::Transform::identity(), 1.0)
        } else {
            view_transform(&self.project, self.playhead, canvas.width())
        }
    }

    fn visual_clips_at_playhead(&self) -> Vec<Clip> {
        let t = self.playhead;
        let mut v = vec![];
        for tr in self.project.tracks.iter().rev() {
            if tr.hidden {
                continue;
            }
            for c in &tr.clips {
                if !c.active_at(t) || c.hide_video {
                    continue;
                }
                let visual = match &c.content {
                    ClipContent::Media { media_id } => self.project.media(*media_id).map(|m| m.has_video()).unwrap_or(false),
                    _ => true,
                };
                if visual {
                    v.push(c.clone());
                }
            }
        }
        v
    }

    pub fn canvas_ui(&mut self, ui: &mut egui::Ui) {
        let full = ui.available_rect_before_wrap();
        let transport_h = 48.0;
        let area = Rect::from_min_max(full.min, pos2(full.right(), full.bottom() - transport_h));
        let aspect = self.project.width as f32 / self.project.height as f32;
        let (mut w, mut h) = (area.width() - 16.0, area.height() - 16.0);
        if w / h > aspect {
            w = h * aspect;
        } else {
            h = w / aspect;
        }
        let canvas = Rect::from_center_size(area.center(), vec2(w.max(10.0), h.max(10.0)));
        let ppp = ui.ctx().pixels_per_point();
        let max_w = self.project.width.clamp(16, 1920);
        let want = (((canvas.width() * ppp) as u32 / 32) * 32).clamp(320.min(max_w), max_w);
        if self.playing.is_none() || self.preview_width == 0 {
            self.preview_width = want;
        }

        let resp = ui.allocate_rect(area, Sense::click_and_drag());
        let painter = ui.painter_at(area);
        painter.rect_filled(area, 0.0, crate::theme::BG0);
        // soft drop shadow under the canvas
        for (i, a) in [(14.0, 18u8), (9.0, 28), (5.0, 40), (2.0, 60)] {
            painter.rect_filled(canvas.expand(i).translate(vec2(0.0, i * 0.5)), 6.0 + i, Color32::from_black_alpha(a));
        }
        painter.rect_filled(canvas, 0.0, Color32::BLACK);
        if let Some(tex) = &self.preview_tex {
            painter.image(tex.id(), canvas, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        }
        if let Some(msg) = self.finishing() {
            painter.rect_filled(canvas, 0.0, Color32::from_black_alpha(170));
            ui.put(Rect::from_center_size(canvas.center() - vec2(0.0, 26.0), vec2(36.0, 36.0)), egui::Spinner::new().size(34.0).color(ACCENT));
            painter.text(canvas.center() + vec2(0.0, 22.0), egui::Align2::CENTER_CENTER, msg, egui::FontId::proportional(18.0), Color32::from_gray(225));
        } else if self.project.duration() <= 0.0 {
            painter.text(
                canvas.center(),
                egui::Align2::CENTER_CENTER,
                "Press  ● Record  or import media to get started\n(drag files onto the window)",
                egui::FontId::proportional(18.0),
                Color32::from_gray(150),
            );
        }
        painter.rect_stroke(canvas, 1.0, Stroke::new(1.0, Color32::from_white_alpha(18)), StrokeKind::Outside);

        let k = canvas.width() / self.project.width as f32;
        let pointer = resp.interact_pointer_pos().or(resp.hover_pos());

        // ---- zoom-n-pan editing
        let editing_zoom = if self.left_tab == LeftTab::Effects { self.selected_zoom } else { None };
        if let Some(zid) = editing_zoom {
            if let Some(z) = self.project.zooms.iter().find(|z| z.id == zid).copied() {
                let zw = self.project.width as f32 / z.scale.max(1.0) * k;
                let zh = self.project.height as f32 / z.scale.max(1.0) * k;
                let (ccx, ccy) = clamp_zoom_centre(&self.project, z.scale, z.cx, z.cy);
                let c = pos2(canvas.left() + ccx * k, canvas.top() + ccy * k);
                let zr = Rect::from_center_size(c, vec2(zw, zh));
                painter.rect_filled(canvas, 0.0, Color32::from_black_alpha(90));
                painter.rect_stroke(zr, 0.0, Stroke::new(2.0, Color32::from_rgb(240, 190, 60)), StrokeKind::Outside);
                painter.text(zr.left_top() + vec2(4.0, 4.0), egui::Align2::LEFT_TOP, format!("Zoom {:.0}%", z.scale * 100.0), egui::FontId::proportional(12.0), Color32::from_rgb(240, 190, 60));
                let handle = Rect::from_center_size(zr.right_bottom(), vec2(12.0, 12.0));
                painter.rect_filled(handle, 2.0, Color32::from_rgb(240, 190, 60));
                if resp.drag_started()
                    && let Some(p) = ui.input(|i| i.pointer.press_origin()) {
                        if handle.expand(4.0).contains(p) {
                            self.canvas.drag = Some(CDrag::ZoomScale { id: zid, orig: z.scale, d0: (p - c).length().max(1.0) });
                        } else if zr.contains(p) {
                            self.canvas.drag = Some(CDrag::ZoomMove { id: zid, start: p, orig: (ccx, ccy) });
                        }
                    }
                if let Some(p) = pointer {
                    if handle.expand(4.0).contains(p) {
                        ui.ctx().set_cursor_icon(CursorIcon::ResizeNwSe);
                    } else if zr.contains(p) {
                        ui.ctx().set_cursor_icon(CursorIcon::Move);
                    }
                }
            }
        } else if self.playing.is_none() {
            // ---- clip selection & handles
            if let Some(id) = self.selected
                && let Some(c) = self.project.clip(id).cloned().filter(|c| c.active_at(self.playhead))
                    && let Some((q, _, _)) = self.clip_quad(&c, canvas) {
                        painter.add(egui::Shape::closed_line(q.to_vec(), Stroke::new(1.5, ACCENT)));
                        for p in q {
                            painter.rect_filled(Rect::from_center_size(p, vec2(10.0, 10.0)), 2.0, ACCENT);
                        }
                        if let Some(p) = pointer
                            && q.iter().any(|h| (*h - p).length() < 8.0) {
                                ui.ctx().set_cursor_icon(CursorIcon::ResizeNwSe);
                            }
                    }
            if (resp.drag_started() || resp.clicked())
                && let Some(p) = ui.input(|i| i.pointer.press_origin()) {
                    let mut started = false;
                    // corner handle of the selection?
                    if let Some(c) = self.selected.and_then(|id| self.project.clip(id).cloned()).filter(|c| c.active_at(self.playhead))
                        && let Some((q, _, _)) = self.clip_quad(&c, canvas)
                            && q.iter().any(|h| (*h - p).length() < 9.0) && resp.drag_started() {
                                let center = pos2((q[0].x + q[2].x) / 2.0, (q[0].y + q[2].y) / 2.0);
                                self.canvas.drag = Some(CDrag::Scale { id: c.id, orig: c.xform_at(self.playhead), d0: (p - center).length().max(1.0), center });
                                started = true;
                            }
                    if !started {
                        let mut hit = None;
                        for c in self.visual_clips_at_playhead() {
                            if let Some((_, ts, size)) = self.clip_quad(&c, canvas)
                                && let Some(inv) = ts.invert() {
                                    let mut pt = [tiny_skia::Point::from_xy(p.x, p.y)];
                                    inv.map_points(&mut pt);
                                    if pt[0].x >= 0.0 && pt[0].y >= 0.0 && pt[0].x <= size.0 && pt[0].y <= size.1 {
                                        hit = Some(c);
                                        break;
                                    }
                                }
                        }
                        // prefer keeping the current selection if it's under the pointer
                        if let Some(sel) = self.selected.and_then(|id| self.project.clip(id).cloned()).filter(|c| c.active_at(self.playhead))
                            && let Some((_, ts, size)) = self.clip_quad(&sel, canvas)
                                && let Some(inv) = ts.invert() {
                                    let mut pt = [tiny_skia::Point::from_xy(p.x, p.y)];
                                    inv.map_points(&mut pt);
                                    if pt[0].x >= 0.0 && pt[0].y >= 0.0 && pt[0].x <= size.0 && pt[0].y <= size.1 && resp.drag_started() {
                                        hit = Some(sel);
                                    }
                                }
                        match hit {
                            Some(c) => {
                                self.selected = Some(c.id);
                                let locked = self.project.find_clip(c.id).map(|(ti, _)| self.project.tracks[ti].locked).unwrap_or(true);
                                if resp.drag_started() && !locked {
                                    self.canvas.drag = Some(CDrag::Move { id: c.id, start: p, orig: c.xform_at(self.playhead) });
                                }
                            }
                            None => {
                                if resp.clicked() {
                                    self.selected = None;
                                }
                            }
                        }
                    }
                }
        }

        if resp.dragged()
            && let (Some(d), Some(p)) = (self.canvas.drag, resp.interact_pointer_pos()) {
                match d {
                    CDrag::Move { id, start, orig } => {
                        let shift = ui.input(|i| i.modifiers.shift);
                        let k = k * self.canvas_view(canvas).1;
                        if let Some(c) = self.project.clip_mut(id) {
                            let mut dx = (p.x - start.x) / k;
                            let mut dy = (p.y - start.y) / k;
                            if shift {
                                if dx.abs() > dy.abs() { dy = 0.0 } else { dx = 0.0 }
                            }
                            let ph = self.playhead;
                            let mut x = orig;
                            x.cx = orig.cx + dx;
                            x.cy = orig.cy + dy;
                            c.set_visible_xform(ph, x);
                        }
                        // snap to canvas centre
                        let (w, h) = (self.project.width as f32, self.project.height as f32);
                        let ph = self.playhead;
                        if let Some(c) = self.project.clip_mut(id) {
                            let mut x = c.xform_at(ph);
                            if (x.cx - w / 2.0).abs() < 8.0 / k {
                                x.cx = w / 2.0;
                            }
                            if (x.cy - h / 2.0).abs() < 8.0 / k {
                                x.cy = h / 2.0;
                            }
                            c.set_visible_xform(ph, x);
                        }
                    }
                    CDrag::Scale { id, orig, d0, center } => {
                        let d = (p - center).length();
                        let ph = self.playhead;
                        if let Some(c) = self.project.clip_mut(id) {
                            let mut x = c.xform_at(ph);
                            x.scale = (orig.scale * d / d0).clamp(0.02, 20.0);
                            c.set_visible_xform(ph, x);
                        }
                    }
                    CDrag::ZoomMove { id, start, orig } => {
                        if let Some(z) = self.project.zooms.iter_mut().find(|z| z.id == id) {
                            z.cx = (orig.0 + (p.x - start.x) / k).clamp(0.0, self.project.width as f32);
                            z.cy = (orig.1 + (p.y - start.y) / k).clamp(0.0, self.project.height as f32);
                        }
                    }
                    CDrag::ZoomScale { id, orig, d0 } => {
                        if let Some(z) = self.project.zooms.iter_mut().find(|z| z.id == id) {
                            let c = pos2(canvas.left() + z.cx * k, canvas.top() + z.cy * k);
                            let d = (p - c).length().max(1.0);
                            z.scale = (orig * d0 / d).clamp(1.0, 8.0);
                        }
                    }
                }
            }
        if resp.drag_stopped() {
            self.canvas.drag = None;
        }

        // ---- transport
        let tr = Rect::from_min_max(pos2(full.left(), full.bottom() - transport_h), full.max);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(tr).layout(egui::Layout::left_to_right(egui::Align::Center)));
        let ui = &mut child;
        let total = self.project.duration();
        // pill behind the transport controls
        let pill = Rect::from_center_size(tr.center(), vec2(520.0f32.min(tr.width() - 8.0), 34.0));
        ui.painter().rect_filled(pill, 17.0, crate::theme::BG2);
        ui.painter().rect_stroke(pill, 17.0, Stroke::new(1.0, crate::theme::LINE), StrokeKind::Inside);
        let space = (tr.width() - 500.0).max(0.0) / 2.0;
        ui.add_space(space);
        let frame = 1.0 / self.project.fps as f64;
        ui.style_mut().visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        ui.style_mut().visuals.widgets.inactive.bg_stroke = Stroke::NONE;
        if ui.button("⏮").on_hover_text("Start (Home)").clicked() {
            self.seek(0.0);
        }
        if ui.button("◀|").on_hover_text("Previous frame (←)").clicked() {
            self.seek(self.playhead - frame);
        }
        let play = if self.playing.is_some() { "❚❚" } else { "▶" };
        if ui
            .add(egui::Button::new(RichText::new(play).size(16.0).color(Color32::from_rgb(8, 22, 20))).fill(ACCENT).corner_radius(14).min_size(vec2(40.0, 28.0)))
            .on_hover_text("Play / pause (Space)")
            .clicked()
        {
            self.toggle_play();
        }
        if ui.button("|▶").on_hover_text("Next frame (→)").clicked() {
            self.seek(self.playhead + frame);
        }
        if ui.button("⏭").on_hover_text("End (End)").clicked() {
            self.seek(total);
        }
        ui.label(RichText::new(format!("{} / {}", fmt_time(self.playhead), fmt_time(total))).monospace());
        ui.toggle_value(&mut self.show_scopes, "Scopes").on_hover_text("Waveform and histogram of the preview");
        // level meter (estimated from the waveforms)
        let lvl = if self.playing.is_some() { self.level_at(self.playhead) } else { 0.0 };
        let db = 20.0 * lvl.max(1e-5).log10();
        let frac = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
        let (r, _) = ui.allocate_exact_size(vec2(90.0, 10.0), Sense::hover());
        let p = ui.painter();
        p.rect_filled(r, 2.0, Color32::from_gray(40));
        let col = if db > -3.0 {
            Color32::from_rgb(230, 70, 60)
        } else if db > -12.0 {
            Color32::from_rgb(230, 200, 60)
        } else {
            ACCENT
        };
        p.rect_filled(Rect::from_min_size(r.min, vec2(r.width() * frac, r.height())), 2.0, col);
    }
}
