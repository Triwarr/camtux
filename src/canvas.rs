//! Preview canvas with on-canvas move/scale handles and the transport bar.

use crate::app::{ACCENT, App, LeftTab, fmt_time};
use crate::model::*;
use crate::render::{clamp_zoom_centre, clip_transform, content_size, view_transform};
use eframe::egui::{self, Color32, CursorIcon, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, pos2, vec2};

#[derive(Clone, Copy)]
enum CDrag {
    Move { id: Id, start: Pos2, orig: Xform },
    Scale { id: Id, orig: Xform, d0: f32, center: Pos2 },
    /// One end of an arrow or a line; the other one stays where it is (in
    /// the picture's own measure).
    End { id: Id, tip: bool, other: (f32, f32) },
    ZoomMove { id: Id, start: Pos2, orig: (f32, f32) },
    ZoomScale { id: Id, orig: f32, d0: f32 },
}

#[derive(Default)]
pub struct CanvasState {
    drag: Option<CDrag>,
    /// Everything as it was when the drag began.
    before: Option<Project>,
}

/// Where an arrow (or a line) begins and ends on the screen.
fn line_ends(c: &Clip, q: [Pos2; 4]) -> Option<[Pos2; 2]> {
    matches!(&c.content, ClipContent::Shape(s) if matches!(s.kind, ShapeKind::Arrow | ShapeKind::Line)).then(|| [q[0] + (q[3] - q[0]) / 2.0, q[1] + (q[2] - q[1]) / 2.0])
}

impl App {
    /// Corners of a clip on screen, plus its screen-space transform.
    fn clip_quad(&mut self, c: &Clip, canvas: Rect) -> Option<([Pos2; 4], tiny_skia::Transform, (f32, f32))> {
        let k = canvas.width() / self.project.width as f32;
        let size = content_size(&self.project, c, &mut self.text);
        let (ts, _) = clip_transform(&self.project, c, self.playhead, k, size);
        let view = if c.stays_put() { tiny_skia::Transform::identity() } else { self.canvas_view(canvas).0 };
        let ts = view.pre_concat(ts).post_translate(canvas.left(), canvas.top());
        // (around what is left of a cropped picture)
        let [l, t, r, b] = if c.media_id().is_some() { c.look.crop } else { [0.0; 4] };
        let (x1, y1) = ((size.0 - r).max(l + 1.0), (size.1 - b).max(t + 1.0));
        let mut pts = [
            tiny_skia::Point::from_xy(l, t),
            tiny_skia::Point::from_xy(x1, t),
            tiny_skia::Point::from_xy(x1, y1),
            tiny_skia::Point::from_xy(l, y1),
        ];
        ts.map_points(&mut pts);
        Some((pts.map(|p| pos2(p.x, p.y)), ts, size))
    }

    /// Zoom-n-pan view as shown on the canvas (none while editing a zoom).
    fn canvas_view(&self, canvas: Rect) -> (tiny_skia::Transform, f32) {
        if self.left_tab == LeftTab::Zoom && self.selected_zoom.is_some() {
            (tiny_skia::Transform::identity(), 1.0)
        } else {
            view_transform(&self.project, self.playhead, canvas.width())
        }
    }

    /// Has the clip a picture (sound has no place on the canvas)?
    fn shows(&self, c: &Clip) -> bool {
        !c.hide_video && c.media_id().and_then(|m| self.project.media(m)).is_none_or(|m| m.has_video())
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

    /// A place on the screen in the picture's own measure (also while it is
    /// zoomed in).
    fn in_picture(&self, p: Pos2, canvas: Rect) -> (f32, f32) {
        let k = canvas.width() / self.project.width as f32;
        let mut pt = [tiny_skia::Point::from_xy(p.x - canvas.left(), p.y - canvas.top())];
        let stays = self.selected.and_then(|id| self.project.clip(id)).is_some_and(|c| c.stays_put());
        if !stays && let Some(back) = self.canvas_view(canvas).0.invert() {
            back.map_points(&mut pt);
        }
        (pt[0].x / k, pt[0].y / k)
    }

    /// The selected clip, when it is a video or a picture, and how big it
    /// has to be to fit in the picture and to fill it.
    fn fits_or_fills(&self) -> Option<(Id, Xform, Xform)> {
        let c = self.selected.and_then(|id| self.project.clip(id)).filter(|c| c.active_at(self.playhead) && !c.hide_video && !self.project.is_locked(c.id))?;
        let m = c.media_id().and_then(|m| self.project.media(m)).filter(|m| m.has_video() && m.width > 0 && m.height > 0)?;
        let [l, t, r, b] = c.look.crop;
        let (w, h) = ((m.width as f32 - l - r).max(1.0), (m.height as f32 - t - b).max(1.0));
        let (pw, ph) = (self.project.width as f32, self.project.height as f32);
        let x = |scale| Xform { cx: pw / 2.0, cy: ph / 2.0, scale, rotation: 0.0 };
        Some((c.id, x((pw / w).min(ph / h)), x((pw / w).max(ph / h))))
    }

    /// Fit, fill or blurred sides: with the right mouse button, and as
    /// buttons on the picture while a clip leaves black bars.
    fn fit_menu(&mut self, ui: &mut egui::Ui, resp: &egui::Response, canvas: Rect) {
        let Some((id, fit, fill)) = self.fits_or_fills() else {
            return;
        };
        let mut to: Option<(Option<Xform>, bool)> = None;
        let Some(c) = self.project.clip(id) else { return };
        let (now, blurred, moves) = (c.xform, c.look.blur_fill, c.end_xform.is_some() || !c.anims.is_empty());
        resp.context_menu(|ui| {
            for (name, tip, what) in [
                ("Fit: show all of it", "With bars beside it when it has another shape", (Some(fit), false)),
                ("Fill: no bars", "What sticks out is cut off", (Some(fill), false)),
                ("Blur the bars", "All of it, with a blurred copy behind it instead of bars", (Some(fit), true)),
            ] {
                if ui.button(name).on_hover_text(tip).clicked() {
                    to = Some(what);
                    ui.close();
                }
            }
        });
        let bars = (now.scale - fit.scale).abs() < 0.002 && (now.cx - fit.cx).abs() < 1.0 && (now.cy - fit.cy).abs() < 1.0 && now.rotation == 0.0 && fill.scale > fit.scale * 1.03;
        if bars && !blurred && !moves && self.playing.is_none() && self.canvas.drag.is_none() && canvas.width() > 218.0 {
            let r = Rect::from_center_size(pos2(canvas.center().x, canvas.top() + 24.0), vec2(214.0, 30.0));
            ui.painter().rect_filled(r, 15.0, Color32::from_black_alpha(205));
            ui.painter().rect_stroke(r, 15.0, Stroke::new(1.0, Color32::from_white_alpha(40)), StrokeKind::Inside);
            let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(vec2(10.0, 3.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
            inside.label(egui::RichText::new("Bars?").size(12.0).color(crate::theme::MUTED));
            if inside.button("Fill").on_hover_text("Bigger, until there are no bars. What sticks out is cut off.").clicked() {
                to = Some((Some(fill), false));
            }
            if inside.button("Blur the bars").on_hover_text("A blurred copy behind it instead of bars").clicked() {
                to = Some((None, true));
            }
        }
        if let (Some((x, blur)), Some(c)) = (to, self.project.clip_mut(id)) {
            if let Some(x) = x {
                c.xform = x;
                c.end_xform = None;
            }
            c.look.blur_fill = blur;
        }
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
        self.canvas_rect = Some(canvas);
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
            let (one, two) = if self.project.media.is_empty() { ("Press  ● Record  or import media to get started", "You can also drag files onto the window") } else { ("Drag something from Media to the timeline", "or double-click it") };
            for (y, text, size) in [(-14.0, one, 18.0), (14.0, two, 14.0)] {
                // (in a small window: smaller, rather than cut off)
                let g = painter.layout_no_wrap(text.to_string(), egui::FontId::proportional(size), Color32::from_gray(150));
                let k = (canvas.width() * 0.92 / g.size().x).min(1.0);
                painter.text(canvas.center() + vec2(0.0, y), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional((size * k).floor().max(8.0)), Color32::from_gray(150));
            }
        }
        painter.rect_stroke(canvas, 1.0, Stroke::new(1.0, Color32::from_white_alpha(18)), StrokeKind::Outside);
        if let Some(what) = self.taking_a_moment() {
            let g = painter.layout_no_wrap(what.into(), egui::FontId::proportional(14.0), Color32::from_gray(230));
            let r = Rect::from_center_size(pos2(canvas.center().x, canvas.bottom() - 34.0), g.size() + vec2(58.0, 18.0));
            painter.rect_filled(r, r.height() / 2.0, Color32::from_black_alpha(190));
            painter.galley(pos2(r.left() + 40.0, r.center().y - g.size().y / 2.0), g, Color32::WHITE);
            ui.put(Rect::from_center_size(pos2(r.left() + 22.0, r.center().y), vec2(16.0, 16.0)), egui::Spinner::new().size(16.0).color(ACCENT));
        }
        // a black picture needs an explanation
        if !self.missing.is_empty() {
            let gone: std::collections::BTreeSet<String> = self.visual_clips_at_playhead().iter().filter_map(|c| c.media_id()).filter(|m| self.missing.contains(m)).filter_map(|m| self.project.media(m)).map(|m| m.name()).collect();
            if !gone.is_empty() {
                let g = painter.layout(format!("⚠ Can't find {}\nRight-click it in Media › Locate…", gone.into_iter().collect::<Vec<_>>().join(", ")), egui::FontId::proportional(14.0), Color32::from_rgb(255, 180, 120), canvas.width() - 40.0);
                let r = Rect::from_center_size(canvas.center(), g.size() + vec2(24.0, 16.0));
                painter.rect_filled(r, 8.0, Color32::from_black_alpha(190));
                painter.galley(r.min + vec2(12.0, 8.0), g, Color32::WHITE);
            }
        }

        let k = canvas.width() / self.project.width as f32;
        let pointer = resp.interact_pointer_pos().or(resp.hover_pos());

        // ---- zoom-n-pan editing
        let editing_zoom = if self.left_tab == LeftTab::Zoom { self.selected_zoom } else { None };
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
                if resp.drag_started_by(egui::PointerButton::Primary)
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
                && let Some(c) = self.project.clip(id).cloned().filter(|c| c.active_at(self.playhead) && self.shows(c))
                    && let Some((q, _, _)) = self.clip_quad(&c, canvas) {
                        let ends = line_ends(&c, q);
                        if let Some(ends) = ends {
                            // (an arrow is aimed by its ends)
                            for e in ends {
                                painter.circle(e, 7.0, ACCENT, Stroke::new(2.0, Color32::WHITE));
                            }
                            if let Some(p) = pointer
                                && ends.iter().any(|e| (*e - p).length() < 11.0)
                            {
                                ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
                            }
                        } else {
                            painter.add(egui::Shape::closed_line(q.to_vec(), Stroke::new(1.5, ACCENT)));
                            for p in q {
                                painter.rect_filled(Rect::from_center_size(p, vec2(10.0, 10.0)), 2.0, ACCENT);
                            }
                        }
                        if let Some(p) = pointer
                            && ends.is_none()
                            && q.iter().any(|h| (*h - p).length() < 8.0) {
                                ui.ctx().set_cursor_icon(CursorIcon::ResizeNwSe);
                            }
                    }
            // (on the click itself egui has already forgotten where the
            // press was)
            let dragging = resp.drag_started_by(egui::PointerButton::Primary);
            if (dragging || resp.clicked() || resp.secondary_clicked())
                && let Some(p) = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos())
            {
                let sel = self.selected.and_then(|id| self.project.clip(id).cloned()).filter(|c| c.active_at(self.playhead) && self.shows(c));
                let locked = |app: &App, id: Id| app.project.is_locked(id);
                // corner handle of the selection?
                let quad = sel.as_ref().and_then(|c| self.clip_quad(c, canvas)).map(|g| g.0);
                let ends = sel.as_ref().and_then(|c| line_ends(c, quad?));
                let end = ends.filter(|_| dragging).and_then(|e| (0..2).find(|i| (e[*i] - p).length() < 12.0).map(|i| (i, e[1 - i])));
                let corner = quad.filter(|q| ends.is_none() && dragging && q.iter().any(|h| (*h - p).length() < 9.0));
                if let (Some((i, other)), Some(c)) = (end, &sel) {
                    if !locked(self, c.id) {
                        let o = self.in_picture(other, canvas);
                        self.canvas.drag = Some(CDrag::End { id: c.id, tip: i == 1, other: o });
                    }
                } else if let (Some(q), Some(c)) = (corner, &sel) {
                    if !locked(self, c.id) {
                        let center = pos2((q[0].x + q[2].x) / 2.0, (q[0].y + q[2].y) / 2.0);
                        self.canvas.drag = Some(CDrag::Scale { id: c.id, orig: c.xform_at(self.playhead), d0: (p - center).length().max(1.0), center });
                    }
                } else {
                    // what is under the pointer, topmost first, and how big
                    let mut under: Vec<(Clip, f32)> = vec![];
                    for c in self.visual_clips_at_playhead() {
                        if let Some((q, ts, size)) = self.clip_quad(&c, canvas)
                            && let Some(inv) = ts.invert()
                        {
                            let mut pt = [tiny_skia::Point::from_xy(p.x, p.y)];
                            inv.map_points(&mut pt);
                            if pt[0].x >= 0.0 && pt[0].y >= 0.0 && pt[0].x <= size.0 && pt[0].y <= size.1 {
                                under.push((c, (q[1] - q[0]).length() * (q[3] - q[0]).length()));
                            }
                        }
                    }
                    // the topmost one; but dragging keeps what is selected,
                    // unless something smaller lies on top of it there
                    let mut hit = under.first().map(|u| u.0.clone());
                    if dragging
                        && let Some((s, area)) = under.iter().find(|u| Some(u.0.id) == self.selected)
                        && under.first().is_some_and(|u| u.1 >= *area)
                    {
                        hit = Some(s.clone());
                    }
                    match hit {
                        Some(c) => {
                            self.selected = Some(c.id);
                            self.range = None;
                            if dragging && !locked(self, c.id) {
                                self.canvas.drag = Some(CDrag::Move { id: c.id, start: p, orig: c.xform_at(self.playhead) });
                            }
                        }
                        None => self.selected = None,
                    }
                }
            }
        }

        if resp.drag_started_by(egui::PointerButton::Primary) {
            self.canvas.before = self.canvas.drag.map(|_| self.project.clone());
        }
        // (also in the frame in which the button is let go: the last bit of a
        // quick movement counts)
        if (resp.dragged() || (resp.drag_stopped() && !ui.input(|i| i.pointer.primary_down())))
            && let (Some(d), Some(p)) = (self.canvas.drag, resp.interact_pointer_pos()) {
                match d {
                    CDrag::Move { id, start, orig } => {
                        let shift = ui.input(|i| i.modifiers.shift);
                        let zoomed = self.project.clip(id).is_some_and(|c| !c.stays_put());
                        let k = if zoomed { k * self.canvas_view(canvas).1 } else { k };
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
                    CDrag::End { id, tip, other } => {
                        let mut to = self.in_picture(p, canvas);
                        let (dx, dy) = (to.0 - other.0, to.1 - other.1);
                        // (Shift: straight, or at 45°)
                        if ui.input(|i| i.modifiers.shift) {
                            let (len, a) = (dx.hypot(dy), (dy.atan2(dx) / std::f32::consts::FRAC_PI_4).round() * std::f32::consts::FRAC_PI_4);
                            to = (other.0 + len * a.cos(), other.1 + len * a.sin());
                        }
                        let (from, to) = if tip { (other, to) } else { (to, other) };
                        let ph = self.playhead;
                        if let Some(c) = self.project.clip_mut(id) {
                            let mut x = c.xform_at(ph);
                            let len = (to.0 - from.0).hypot(to.1 - from.1);
                            if let ClipContent::Shape(s) = &mut c.content {
                                s.w = (len / x.scale.max(0.01)).max(s.stroke_width * 4.0);
                            }
                            (x.cx, x.cy) = ((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0);
                            x.rotation = (to.1 - from.1).atan2(to.0 - from.0).to_degrees();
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
            // (Esc: back to how it was)
            if self.canvas.drag.take().is_some()
                && let Some(b) = self.canvas.before.take()
                && ui.input(|i| i.pointer.primary_down())
            {
                self.project = b;
                self.status = "Cancelled".into();
            }
        }
        self.fit_menu(ui, &resp, canvas);
        // typing goes straight into a text that is double-clicked
        if resp.double_clicked()
            && let Some(id) = self.selected
            && self.project.clip(id).is_some_and(|c| matches!(c.content, ClipContent::Text(_)))
        {
            self.type_into = Some(id);
        }

        // ---- transport
        let tr = Rect::from_min_max(pos2(full.left(), full.bottom() - transport_h), full.max);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(tr).layout(egui::Layout::left_to_right(egui::Align::Center)));
        let ui = &mut child;
        let total = self.project.duration();
        // pill behind the transport controls
        let pill = Rect::from_center_size(tr.center(), vec2(580.0f32.min(tr.width() - 8.0), 34.0));
        ui.painter().rect_filled(pill, 17.0, crate::theme::BG2);
        ui.painter().rect_stroke(pill, 17.0, Stroke::new(1.0, crate::theme::LINE), StrokeKind::Inside);
        // (in a narrow window the least important things go, whole)
        let (meter, scopes, whole) = (tr.width() >= 566.0, tr.width() >= 468.0, tr.width() >= 388.0);
        let wide = 556.0 - if meter { 0.0 } else { 98.0 } - if scopes { 0.0 } else { 76.0 } - if whole { 0.0 } else { 88.0 };
        let space = (tr.width() - wide).max(0.0) / 2.0;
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
            .add(egui::Button::new(RichText::new(play).size(16.0).color(Color32::from_rgb(8, 22, 20))).fill(ACCENT).corner_radius(14).min_size(vec2(48.0, 28.0)))
            .on_hover_text(crate::keymap::hint("Play / pause ({play})"))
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
        ui.label(RichText::new(if whole { format!("{} / {}", fmt_time(self.playhead), fmt_time(total)) } else { fmt_time(self.playhead) }).monospace());
        if scopes {
            ui.toggle_value(&mut self.show_scopes, "Scopes").on_hover_text("Waveform and histogram of the preview");
        }
        if !meter {
            return;
        }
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
