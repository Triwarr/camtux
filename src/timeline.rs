//! Multi-track timeline: ruler, track headers, clips, trimming, moving,
//! snapping, range selection and drag-and-drop from the media bin.

use crate::app::{ACCENT, App, Placement, Role, fmt_time};
use crate::media::PEAKS_PER_SEC;
use crate::model::*;
use eframe::egui::{self, Color32, CursorIcon, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2, pos2, vec2};

/// Drag-and-drop payload for media bin items.
pub struct DragMedia(pub Id);

#[derive(Clone, Copy)]
enum Drag {
    Move { id: Id, grab: f64, to_track: usize, to_start: f64 },
    TrimL { id: Id },
    TrimR { id: Id },
    Scrub,
    Range { anchor: f64 },
    EnvPoint { id: Id, idx: usize },
    /// An animation arrow: part 0 = start dot, 1 = arrowhead, 2 = the line.
    Anim { id: Id, anim: u64, part: u8, grab: f64 },
}

/// Envelope gain (0..=2) <-> y inside a clip rect.
fn env_y(cr: Rect, g: f32) -> f32 {
    let top = cr.top() + 16.0;
    let bot = cr.bottom() - 4.0;
    bot - (g / 2.0).clamp(0.0, 1.0) * (bot - top)
}
fn env_g(cr: Rect, y: f32) -> f32 {
    let top = cr.top() + 16.0;
    let bot = cr.bottom() - 4.0;
    (((bot - y) / (bot - top).max(1.0)) * 2.0).clamp(0.0, 2.0)
}

#[derive(Default)]
pub struct TimelineState {
    drag: Option<Drag>,
    /// The clip as it was when a trim started (arrows are rebased from it).
    trim_orig: Option<Clip>,
}

const HEADER_W: f32 = 168.0;
const RULER_H: f32 = 26.0;
const EDGE: f32 = 6.0;

fn clip_color(p: &Project, c: &Clip) -> Color32 {
    match &c.content {
        ClipContent::Media { media_id } => match p.media(*media_id).map(|m| m.kind) {
            Some(MediaKind::Video) if c.hide_video => Color32::from_rgb(33, 112, 96),
            Some(MediaKind::Video) => Color32::from_rgb(46, 92, 160),
            Some(MediaKind::Audio) => Color32::from_rgb(33, 112, 96),
            Some(MediaKind::Image) => Color32::from_rgb(104, 72, 160),
            None => Color32::from_rgb(110, 40, 40),
        },
        ClipContent::Text(_) => Color32::from_rgb(176, 116, 38),
        ClipContent::Shape(_) => Color32::from_rgb(170, 64, 82),
    }
}

fn lighten(c: Color32, k: f32) -> Color32 {
    let f = |v: u8| (v as f32 + (255.0 - v as f32) * k) as u8;
    Color32::from_rgb(f(c.r()), f(c.g()), f(c.b()))
}

impl App {
    /// No timeline drag in progress.
    pub fn tl_idle(&self) -> bool {
        self.tl.drag.is_none()
    }

    pub fn timeline_ui(&mut self, ui: &mut egui::Ui) {
        // ---- controls row
        ui.horizontal(|ui| {
            let play = if self.playing.is_some() { "❚❚" } else { "▶" };
            if ui.button(play).clicked() {
                self.toggle_play();
            }
            ui.label(RichText::new(fmt_time(self.playhead)).monospace().color(ACCENT));
            ui.separator();
            ui.label("Zoom");
            let mut z = self.pps;
            if ui.add(egui::Slider::new(&mut z, 2.0..=600.0).logarithmic(true).show_value(false)).changed() {
                self.pps = z;
            }
            if ui.button("Fit").clicked() {
                let w = (ui.available_width() + 300.0).max(200.0);
                let d = self.project.duration().max(5.0);
                self.pps = ((w - HEADER_W - 40.0) / d as f32).clamp(2.0, 600.0);
                self.scroll_x = 0.0;
            }
            if ui.button("+ Track").clicked() {
                self.project.add_track();
            }
            ui.toggle_value(&mut self.snapping, "🧲").on_hover_text("Snapping");
            if ui.button("⚑").on_hover_text("Add marker at the playhead (M)").clicked() {
                self.add_marker();
            }
            ui.separator();
            if let Some((a, b)) = self.range {
                ui.label(RichText::new(format!("Selection {} – {}  ({})", fmt_time(a), fmt_time(b), fmt_time(b - a))).color(ACCENT));
                if ui.button("✂ Ripple cut").on_hover_text("Remove the selection and close the gap (Ctrl+X)").clicked() {
                    self.ripple_cut_range();
                }
                if ui.button("Delete (keep gap)").clicked() {
                    self.delete_selection();
                }
                if ui.button("▶ Play").on_hover_text("Play the selection (Shift+Space)").clicked() {
                    self.play_selection();
                }
                if ui.button("🔇 Silence").on_hover_text("Mute the sound in the selection, keep the picture").clicked() {
                    self.project.silence_range(a, b);
                }
                if ui.button("✕").on_hover_text("Clear selection").clicked() {
                    self.range = None;
                }
            } else {
                ui.label(RichText::new("Drag on an empty lane or Shift-drag the ruler to select a range").weak().small());
            }
        });

        let avail = ui.available_size();
        let (resp, painter) = ui.allocate_painter(avail, Sense::click_and_drag());
        let rect = resp.rect;
        let n = self.project.tracks.len().max(1);
        let track_h = ((rect.height() - RULER_H) / n as f32).clamp(26.0, 140.0);
        let lane_x0 = rect.left() + HEADER_W;
        let pps = self.pps as f64;
        let scroll = self.scroll_x as f64;
        let t2x = |t: f64| lane_x0 + (t * pps - scroll) as f32;
        let x2t = |x: f32| ((x - lane_x0) as f64 + scroll) / pps;
        let row_of = |ti: usize| n - 1 - ti;
        let lane_rect = |ti: usize| {
            let y = rect.top() + RULER_H + row_of(ti) as f32 * track_h;
            Rect::from_min_max(pos2(lane_x0, y), pos2(rect.right(), y + track_h))
        };
        let track_at = |y: f32| -> Option<usize> {
            if y < rect.top() + RULER_H {
                return None;
            }
            let r = ((y - rect.top() - RULER_H) / track_h).floor() as isize;
            if r < 0 || r as usize >= n {
                return None;
            }
            Some(n - 1 - r as usize)
        };

        // ---- scroll / zoom
        if resp.hovered() {
            let (delta, ctrl, shift) = ui.input(|i| (i.smooth_scroll_delta, i.modifiers.command, i.modifiers.shift));
            if ctrl && delta.y != 0.0 {
                if let Some(mp) = resp.hover_pos() {
                    let t = x2t(mp.x);
                    let np = (self.pps * (delta.y * 0.003).exp()).clamp(2.0, 600.0);
                    self.pps = np;
                    self.scroll_x = (t * np as f64 - (mp.x - lane_x0) as f64).max(0.0) as f32;
                }
            } else if delta != Vec2::ZERO {
                let d = if shift { delta.y } else { delta.x + delta.y };
                self.scroll_x = (self.scroll_x - d).max(0.0);
            }
        }
        if self.playing.is_some() {
            let x = t2x(self.playhead);
            if x > rect.right() - 20.0 || x < lane_x0 {
                self.scroll_x = (self.playhead * pps - (rect.width() - HEADER_W) as f64 * 0.1).max(0.0) as f32;
            }
        }
        let pps = self.pps as f64;
        let scroll = self.scroll_x as f64;
        let t2x = |t: f64| lane_x0 + (t * pps - scroll) as f32;
        let x2t = |x: f32| ((x - lane_x0) as f64 + scroll) / pps;

        // ---- background & ruler
        painter.rect_filled(rect, 8.0, crate::theme::BG0);
        let ruler = Rect::from_min_max(pos2(lane_x0, rect.top()), pos2(rect.right(), rect.top() + RULER_H));
        painter.rect_filled(ruler, egui::CornerRadius { nw: 0, ne: 8, sw: 0, se: 0 }, crate::theme::BG0);
        painter.line_segment([ruler.left_bottom(), ruler.right_bottom()], Stroke::new(1.0, crate::theme::LINE));
        let step = [0.04, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0]
            .into_iter()
            .find(|s| s * pps >= 80.0)
            .unwrap_or(1200.0);
        let t_start = (x2t(lane_x0) / step).floor() * step;
        let mut t = t_start.max(0.0);
        let font = egui::FontId::proportional(11.0);
        while t2x(t) < rect.right() {
            let x = t2x(t);
            if x >= lane_x0 {
                painter.line_segment([pos2(x, ruler.bottom() - 9.0), pos2(x, ruler.bottom())], Stroke::new(1.0, Color32::from_gray(110)));
                painter.text(pos2(x + 4.0, ruler.top() + 4.0), egui::Align2::LEFT_TOP, fmt_time(t), font.clone(), crate::theme::MUTED);
            }
            for k in 1..5 {
                let xs = t2x(t + step * k as f64 / 5.0);
                if xs >= lane_x0 {
                    painter.line_segment([pos2(xs, ruler.bottom() - 4.0), pos2(xs, ruler.bottom())], Stroke::new(1.0, Color32::from_gray(60)));
                }
            }
            t += step;
        }

        // ---- lanes
        for ti in 0..self.project.tracks.len() {
            let lr = lane_rect(ti);
            let shade = if row_of(ti) % 2 == 0 { Color32::from_rgb(19, 21, 26) } else { Color32::from_rgb(16, 18, 22) };
            painter.rect_filled(lr, 0.0, shade);
            painter.line_segment([lr.left_bottom(), lr.right_bottom()], Stroke::new(1.0, Color32::from_rgb(30, 33, 41)));
        }

        let clip_painter = painter.with_clip_rect(Rect::from_min_max(pos2(lane_x0, rect.top()), rect.max));

        // ---- range overlay (under clips)
        if let Some((a, b)) = self.range {
            let r = Rect::from_min_max(pos2(t2x(a), rect.top()), pos2(t2x(b), rect.bottom()));
            clip_painter.rect_filled(r, 0.0, ACCENT.linear_multiply(0.12));
        }

        // ---- clips
        let moving = match self.tl.drag {
            Some(Drag::Move { id, .. }) => Some(id),
            _ => None,
        };
        for (ti, track) in self.project.tracks.iter().enumerate() {
            let lr = lane_rect(ti);
            for c in &track.clips {
                let cr = Rect::from_min_max(pos2(t2x(c.start), lr.top() + 3.0), pos2(t2x(c.end()), lr.bottom() - 3.0));
                if cr.right() < lane_x0 || cr.left() > rect.right() {
                    continue;
                }
                let alpha = if Some(c.id) == moving { 0.35 } else { 1.0 };
                self.draw_clip(&clip_painter, c, cr, alpha, track.muted, track.hidden);
            }
        }
        // ghost of a clip being moved
        if let Some(Drag::Move { id, to_track, to_start, .. }) = self.tl.drag
            && let (Some(c), true) = (self.project.clip(id), to_track < self.project.tracks.len()) {
                let lr = lane_rect(to_track);
                let ok = self.project.tracks[to_track].fits(to_start, c.duration, Some(id)) && !self.project.tracks[to_track].locked;
                let cr = Rect::from_min_max(pos2(t2x(to_start), lr.top() + 3.0), pos2(t2x(to_start + c.duration), lr.bottom() - 3.0));
                let mut g = c.clone();
                g.start = to_start;
                self.draw_clip(&clip_painter, &g, cr, 0.85, false, false);
                clip_painter.rect_stroke(cr, 4.0, Stroke::new(2.0, if ok { ACCENT } else { Color32::RED }), StrokeKind::Inside);
            }

        // zoom-n-pan markers on the ruler
        for z in &self.project.zooms {
            let x = t2x(z.time);
            let w = (z.ramp as f64 * pps) as f32;
            let r = Rect::from_min_max(pos2(x, ruler.bottom() - 6.0), pos2(x + w.max(3.0), ruler.bottom()));
            clip_painter.rect_filled(r, 1.0, if Some(z.id) == self.selected_zoom { ACCENT } else { Color32::from_rgb(200, 160, 60) });
        }

        // markers
        for m in &self.project.markers {
            let x = t2x(m.time);
            if x < lane_x0 || x > rect.right() {
                continue;
            }
            let col = Color32::from_rgb(120, 170, 255);
            clip_painter.line_segment([pos2(x, ruler.top()), pos2(x, rect.bottom())], Stroke::new(1.0, col.linear_multiply(0.5)));
            clip_painter.add(egui::Shape::convex_polygon(
                vec![pos2(x, ruler.top() + 13.0), pos2(x + 8.0, ruler.top() + 17.0), pos2(x, ruler.top() + 21.0)],
                col,
                Stroke::NONE,
            ));
            clip_painter.text(pos2(x + 10.0, ruler.top() + 12.0), egui::Align2::LEFT_TOP, &m.name, egui::FontId::proportional(10.0), col);
        }

        // ---- headers
        let hdr_painter = painter.with_clip_rect(rect);
        hdr_painter.rect_filled(Rect::from_min_max(rect.min, pos2(lane_x0, rect.bottom())), egui::CornerRadius { nw: 8, ne: 0, sw: 8, se: 0 }, crate::theme::BG1);
        let mut header_actions: Vec<(usize, &str)> = vec![];
        for ti in 0..self.project.tracks.len() {
            let lr = lane_rect(ti);
            let hr = Rect::from_min_max(pos2(rect.left(), lr.top()), pos2(lane_x0 - 1.0, lr.bottom()));
            let tr = &self.project.tracks[ti];
            // header card with a colour tag
            let card = hr.shrink2(vec2(4.0, 2.0));
            hdr_painter.rect_filled(card, 6.0, crate::theme::BG2);
            let tag = crate::theme::TRACK_TAGS[ti % crate::theme::TRACK_TAGS.len()];
            hdr_painter.rect_filled(Rect::from_min_size(card.min + vec2(0.0, 0.0), vec2(4.0, card.height())), egui::CornerRadius { nw: 6, sw: 6, ne: 0, se: 0 }, tag);
            hdr_painter.text(
                pos2(card.left() + 12.0, card.center().y),
                egui::Align2::LEFT_CENTER,
                &tr.name,
                egui::FontId::proportional(12.5),
                if tr.hidden { crate::theme::MUTED } else { crate::theme::TEXT },
            );
            let bw = 22.0;
            let by = card.center().y - 10.0;
            let btns = [
                (if tr.muted { "🔇" } else { "🔊" }, tr.muted, "mute", "Mute audio"),
                (if tr.hidden { "⊘" } else { "👁" }, tr.hidden, "hide", "Hide video"),
                (if tr.locked { "🔒" } else { "🔓" }, tr.locked, "lock", "Lock track"),
            ];
            for (i, (lbl, on, act, tip)) in btns.iter().enumerate() {
                let br = Rect::from_min_size(pos2(card.right() - (3 - i) as f32 * (bw + 1.0) - 3.0, by), vec2(bw, 20.0));
                let col = if *on { crate::theme::REC } else { crate::theme::MUTED };
                let b = ui
                    .put(br, egui::Button::new(RichText::new(*lbl).size(13.5).color(col)).frame(false))
                    .on_hover_text(*tip);
                if b.clicked() {
                    header_actions.push((ti, act));
                }
            }
            let hresp = ui.interact(Rect::from_min_max(hr.min, pos2(hr.right() - 3.0 * (bw + 2.0) - 4.0, hr.bottom())), egui::Id::unique(("trackhdr", tr.id)), Sense::click());
            let name_id = egui::Id::unique(("trackname", tr.id));
            hresp.context_menu(|ui| {
                let mut name: String = ui.data_mut(|d| d.get_temp(name_id)).unwrap_or_else(|| self.project.tracks[ti].name.clone());
                ui.label("Name");
                if ui.text_edit_singleline(&mut name).changed() {
                    ui.data_mut(|d| d.insert_temp(name_id, name.clone()));
                }
                if ui.button("Rename").clicked() {
                    header_actions.push((ti, "rename"));
                    ui.close();
                }
                if ui.button("Move up").clicked() {
                    header_actions.push((ti, "up"));
                    ui.close();
                }
                if ui.button("Move down").clicked() {
                    header_actions.push((ti, "down"));
                    ui.close();
                }
                if ui.button("Delete track").clicked() {
                    header_actions.push((ti, "delete"));
                    ui.close();
                }
            });
        }
        for (ti, act) in header_actions {
            let n = self.project.tracks.len();
            match act {
                "mute" => self.project.tracks[ti].muted ^= true,
                "hide" => self.project.tracks[ti].hidden ^= true,
                "lock" => self.project.tracks[ti].locked ^= true,
                "rename" => {
                    let id = egui::Id::unique(("trackname", self.project.tracks[ti].id));
                    if let Some(name) = ui.data_mut(|d| d.get_temp::<String>(id)) {
                        self.project.tracks[ti].name = name;
                    }
                }
                "up" if ti + 1 < n => self.project.tracks.swap(ti, ti + 1),
                "down" if ti > 0 => self.project.tracks.swap(ti, ti - 1),
                "delete" if n > 1 => {
                    let removed = self.project.tracks.remove(ti);
                    if removed.clips.iter().any(|c| Some(c.id) == self.selected) {
                        self.selected = None;
                    }
                }
                _ => {}
            }
        }
        // ruler header
        hdr_painter.rect_filled(Rect::from_min_max(rect.min, pos2(lane_x0, rect.top() + RULER_H)), egui::CornerRadius { nw: 8, ne: 0, sw: 0, se: 0 }, crate::theme::BG1);
        hdr_painter.text(
            pos2(rect.left() + 10.0, rect.top() + RULER_H / 2.0),
            egui::Align2::LEFT_CENTER,
            format!("{} / {}", fmt_time(self.playhead), fmt_time(self.project.duration())),
            egui::FontId::monospace(11.0),
            ACCENT,
        );

        // ---- playhead
        let px = t2x(self.playhead);
        if px >= lane_x0 {
            painter.line_segment([pos2(px, rect.top() + 6.0), pos2(px, rect.bottom())], Stroke::new(1.5, ACCENT));
            // rounded handle on the ruler
            let h = Rect::from_center_size(pos2(px, rect.top() + RULER_H / 2.0), vec2(12.0, RULER_H - 6.0));
            painter.rect_filled(h.translate(vec2(0.0, 2.0)), 4.0, Color32::from_black_alpha(90));
            painter.rect_filled(h, 4.0, ACCENT);
            painter.line_segment([pos2(px, h.top() + 4.0), pos2(px, h.bottom() - 4.0)], Stroke::new(1.0, Color32::from_rgb(8, 40, 34)));
        }

        // ---- interaction
        let hit = |app: &App, p: Pos2| -> Option<(usize, Id, i8)> {
            let ti = track_at(p.y)?;
            if p.x < lane_x0 {
                return None;
            }
            for c in &app.project.tracks[ti].clips {
                let (x0, x1) = (t2x(c.start), t2x(c.end()));
                if p.x >= x0 - 2.0 && p.x <= x1 + 2.0 {
                    let edge = if p.x - x0 < EDGE.min((x1 - x0) / 3.0) {
                        -1
                    } else if x1 - p.x < EDGE.min((x1 - x0) / 3.0) {
                        1
                    } else {
                        0
                    };
                    return Some((ti, c.id, edge));
                }
            }
            None
        };
        if let Some(hp) = resp.hover_pos()
            && let Some((_, _, e)) = hit(self, hp)
                && e != 0 {
                    ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
                }

        // media dropped from the bin
        if let Some(dm) = resp.dnd_hover_payload::<DragMedia>()
            && let Some(p) = resp.hover_pos() {
                let _ = dm;
                painter.line_segment([pos2(p.x, rect.top()), pos2(p.x, rect.bottom())], Stroke::new(1.0, Color32::WHITE));
            }
        if let Some(dm) = resp.dnd_release_payload::<DragMedia>()
            && let Some(p) = resp.hover_pos().or(ui.input(|i| i.pointer.hover_pos())) {
                let t = self.snap(x2t(p.x).max(0.0), None, 0.0);
                let dur = self.project.media(dm.0).map(|m| m.duration).unwrap_or(1.0);
                let ti = track_at(p.y).unwrap_or(0);
                let ti = self.free_track_from(ti, t, dur);
                let tid = self.project.tracks[ti].id;
                self.add_media_clip(dm.0, Placement { track_id: tid, start: t, role: Role::Normal });
            }

        let press = ui.input(|i| i.pointer.press_origin());
        let shift = ui.input(|i| i.modifiers.shift);
        // envelope of the selected clip: (clip rect, point positions)
        let env_geom = self.selected.and_then(|id| {
            let (ti, ci) = self.project.find_clip(id)?;
            let c = &self.project.tracks[ti].clips[ci];
            let has_audio = c.media_id().and_then(|m| self.project.media(m)).map(|m| m.has_audio).unwrap_or(false);
            if !has_audio || c.mute_audio || self.project.tracks[ti].locked {
                return None;
            }
            let lr = lane_rect(ti);
            let cr = Rect::from_min_max(pos2(t2x(c.start), lr.top() + 3.0), pos2(t2x(c.end()), lr.bottom() - 3.0));
            let pts: Vec<Pos2> = c
                .envelope
                .iter()
                .map(|(st, g)| pos2(t2x(c.start + (st - c.src_in) / c.speed), env_y(cr, *g)))
                .collect();
            Some((id, cr, pts))
        });
        if resp.double_clicked()
            && let (Some((id, cr, pts)), Some(p)) = (&env_geom, resp.interact_pointer_pos())
                && cr.contains(p) {
                    let hit = pts.iter().position(|q| (*q - p).length() < 7.0);
                    if let Some(c) = self.project.clip_mut(*id) {
                        match hit {
                            Some(i) => {
                                c.envelope.remove(i);
                            }
                            None => {
                                let st = c.src_at(x2t(p.x));
                                c.envelope.push((st, env_g(*cr, p.y)));
                                c.sort_envelope();
                            }
                        }
                    }
                }
        // animation arrows of the selected clip: (clip, arrow, x0, x1, y)
        let anim_geom: Vec<(Id, u64, f32, f32, f32)> = self
            .selected
            .and_then(|id| {
                let (ti, ci) = self.project.find_clip(id)?;
                if self.project.tracks[ti].locked {
                    return None;
                }
                let c = &self.project.tracks[ti].clips[ci];
                let lr = lane_rect(ti);
                let cr = Rect::from_min_max(pos2(t2x(c.start), lr.top() + 3.0), pos2(t2x(c.end()), lr.bottom() - 3.0));
                let y = cr.top() + cr.height() * 0.62;
                Some(c.anims.iter().map(|a| {
                    let x0 = t2x(c.start + a.start);
                    (id, a.id, x0, (t2x(c.start + a.start + a.duration)).max(x0 + 6.0), y)
                }).collect::<Vec<_>>())
            })
            .unwrap_or_default();
        let anim_hit = |p: Pos2| -> Option<(Id, u64, u8)> {
            anim_geom.iter().rev().find_map(|&(id, a, x0, x1, y)| {
                if (p.y - y).abs() > 7.0 {
                    return None;
                }
                if (p.x - x1).abs() < 7.0 {
                    Some((id, a, 1))
                } else if (p.x - x0).abs() < 7.0 {
                    Some((id, a, 0))
                } else if p.x > x0 && p.x < x1 {
                    Some((id, a, 2))
                } else {
                    None
                }
            })
        };
        if let Some(hp) = resp.hover_pos()
            && let Some((_, _, part)) = anim_hit(hp)
        {
            ui.ctx().set_cursor_icon(if part == 2 { CursorIcon::Grab } else { CursorIcon::ResizeHorizontal });
        }
        let env_hit = env_geom.as_ref().and_then(|(id, _, pts)| {
            let p = press?;
            pts.iter().position(|q| (*q - p).length() < 7.0).map(|idx| (*id, idx))
        });
        if let (Some(hp), Some((_, _, pts))) = (resp.hover_pos(), &env_geom)
            && pts.iter().any(|q| (*q - hp).length() < 7.0) {
                ui.ctx().set_cursor_icon(CursorIcon::Grab);
            }
        if resp.drag_started() {
            if let Some((id, anim, part)) = press.and_then(anim_hit) {
                let grab = press.map(|p| x2t(p.x)).unwrap_or(0.0) - self.project.clip(id).and_then(|c| c.anims.iter().find(|a| a.id == anim).map(|a| c.start + a.start)).unwrap_or(0.0);
                self.sel_anim = Some(anim);
                self.tl.drag = Some(Drag::Anim { id, anim, part, grab });
            } else if let (Some((id, idx)), true) = (env_hit, press.is_some()) {
                self.tl.drag = Some(Drag::EnvPoint { id, idx });
            } else if let Some(p) = press {
                if p.y < rect.top() + RULER_H && p.x >= lane_x0 {
                    if shift {
                        self.tl.drag = Some(Drag::Range { anchor: x2t(p.x).max(0.0) });
                    } else {
                        self.tl.drag = Some(Drag::Scrub);
                        self.seek(x2t(p.x));
                    }
                } else if let Some((ti, id, edge)) = hit(self, p) {
                    self.selected = Some(id);
                    self.selected_zoom = None;
                    if !self.project.tracks[ti].locked {
                        let c = self.project.clip(id).unwrap();
                        self.tl.trim_orig = (edge != 0).then(|| c.clone());
                        self.tl.drag = Some(match edge {
                            -1 => Drag::TrimL { id },
                            1 => Drag::TrimR { id },
                            _ => Drag::Move { id, grab: x2t(p.x) - c.start, to_track: ti, to_start: c.start },
                        });
                    }
                } else if p.x >= lane_x0 {
                    self.tl.drag = Some(Drag::Range { anchor: x2t(p.x).max(0.0) });
                    self.selected = None;
                }
            }
        }
        if resp.dragged()
            && let (Some(d), Some(p)) = (self.tl.drag, resp.interact_pointer_pos()) {
                let t = x2t(p.x).max(0.0);
                match d {
                    Drag::Scrub => self.seek(t),
                    Drag::Range { anchor } => {
                        let t = self.snap(t, None, 0.0);
                        let (a, b) = if t < anchor { (t, anchor) } else { (anchor, t) };
                        self.range = if b - a > 0.01 { Some((a, b)) } else { None };
                    }
                    Drag::Move { id, grab, .. } => {
                        let dur = self.project.clip(id).map(|c| c.duration).unwrap_or(0.0);
                        let start = self.snap((t - grab).max(0.0), Some(id), dur);
                        let to_track = track_at(p.y.clamp(rect.top() + RULER_H + 1.0, (rect.bottom() - 1.0).max(rect.top() + RULER_H + 1.0))).unwrap_or(0);
                        self.tl.drag = Some(Drag::Move { id, grab, to_track, to_start: start });
                    }
                    Drag::EnvPoint { id, idx } => {
                        if let Some((_, cr, _)) = &env_geom {
                            let g = env_g(*cr, p.y);
                            if let Some(c) = self.project.clip_mut(id) {
                                let lo = if idx > 0 { c.envelope[idx - 1].0 + 0.001 } else { c.src_in };
                                let hi = c.envelope.get(idx + 1).map(|q| q.0 - 0.001).unwrap_or(c.src_in + c.src_len());
                                if let Some(pt) = c.envelope.get_mut(idx) {
                                    *pt = (c.src_in + (t - c.start).max(0.0) * c.speed, g);
                                    pt.0 = pt.0.clamp(lo, hi.max(lo));
                                }
                            }
                        }
                    }
                    Drag::TrimL { id } => self.trim(id, t, true),
                    Drag::TrimR { id } => self.trim(id, t, false),
                    Drag::Anim { id, anim, part, grab } => {
                        if let Some(c) = self.project.clip_mut(id) {
                            let (cs, cd) = (c.start, c.duration);
                            if let Some(a) = c.anims.iter_mut().find(|a| a.id == anim) {
                                let lt = (t - cs).clamp(0.0, cd);
                                match part {
                                    0 => {
                                        let end = a.start + a.duration;
                                        a.start = lt.min(end - 0.02).max(0.0);
                                        a.duration = end - a.start;
                                    }
                                    1 => a.duration = (lt - a.start).max(0.02),
                                    _ => a.start = (t - grab - cs).clamp(0.0, (cd - a.duration).max(0.0)),
                                }
                            }
                        }
                    }
                }
                if !matches!(d, Drag::Scrub) {
                    // auto-scroll near edges
                    if p.x > rect.right() - 20.0 {
                        self.scroll_x += 8.0;
                    } else if p.x < lane_x0 + 10.0 {
                        self.scroll_x = (self.scroll_x - 8.0).max(0.0);
                    }
                }
            }
        if resp.drag_stopped() {
            if let Some(Drag::Move { id, to_track, to_start, .. }) = self.tl.drag
                && to_track < self.project.tracks.len() {
                    let fits = self.project.tracks[to_track].fits(to_start, self.project.clip(id).map(|c| c.duration).unwrap_or(0.0), Some(id))
                        && !self.project.tracks[to_track].locked;
                    if fits
                        && let Some(mut c) = self.project.remove_clip(id) {
                            c.start = to_start;
                            self.project.tracks[to_track].clips.push(c);
                            self.project.tracks[to_track].sort();
                        }
                }
            self.tl.drag = None;
        }
        if resp.clicked()
            && let Some(p) = resp.interact_pointer_pos() {
                if p.y < rect.top() + RULER_H && p.x >= lane_x0 {
                    self.seek(x2t(p.x));
                } else if let Some((_, id, _)) = hit(self, p) {
                    self.selected = Some(id);
                    self.selected_zoom = None;
                } else if p.x >= lane_x0 {
                    self.selected = None;
                    self.range = None;
                    self.seek(x2t(p.x));
                }
            }
        if let Some(id) = self.selected {
            resp.context_menu(|ui| {
                if ui.button("Split at playhead").clicked() {
                    self.split_at_playhead();
                    ui.close();
                }
                if ui.button("Duplicate").clicked() {
                    self.duplicate_selected();
                    ui.close();
                }
                if ui.button("Separate video and audio").clicked() {
                    self.separate_audio();
                    ui.close();
                }
                if ui.button("Delete").clicked() {
                    self.project.remove_clip(id);
                    self.selected = None;
                    ui.close();
                }
            });
        }
    }

    fn snap(&self, t: f64, ignore: Option<Id>, dur: f64) -> f64 {
        if !self.snapping {
            return t.max(0.0);
        }
        let thr = 8.0 / self.pps as f64;
        let mut cands = vec![0.0, self.playhead];
        for tr in &self.project.tracks {
            for c in &tr.clips {
                if Some(c.id) != ignore {
                    cands.push(c.start);
                    cands.push(c.end());
                }
            }
        }
        let mut best = (thr, t);
        for c in cands {
            if (c - t).abs() < best.0 {
                best = ((c - t).abs(), c);
            }
            if dur > 0.0 && (c - (t + dur)).abs() < best.0 {
                best = ((c - (t + dur)).abs(), c - dur);
            }
        }
        best.1.max(0.0)
    }

    fn trim(&mut self, id: Id, t: f64, left: bool) {
        let t = self.snap(t, Some(id), 0.0);
        let Some((ti, ci)) = self.project.find_clip(id) else { return };
        let c = self.project.tracks[ti].clips[ci].clone();
        let media_dur = c.media_id().and_then(|m| self.project.media(m)).filter(|m| m.kind != MediaKind::Image).map(|m| m.duration);
        let (prev_end, next_start) = {
            let tr = &self.project.tracks[ti];
            let prev = tr.clips.iter().filter(|o| o.id != id && o.end() <= c.start + 1e-6).map(|o| o.end()).fold(0.0, f64::max);
            let next = tr.clips.iter().filter(|o| o.id != id && o.start >= c.end() - 1e-6).map(|o| o.start).fold(f64::MAX, f64::min);
            (prev, next)
        };
        let min_len = self.project.min_len();
        let cm = &mut self.project.tracks[ti].clips[ci];
        if left {
            let mut lo = prev_end;
            if media_dur.is_some() {
                lo = lo.max(c.start - c.src_in / c.speed);
            }
            let hi = (c.end() - min_len).max(lo);
            let ns = t.clamp(lo.min(hi), hi);
            let d = ns - c.start;
            cm.start = ns;
            cm.duration = c.duration - d;
            if media_dur.is_some() || c.media_id().is_some() {
                cm.src_in = (c.src_in + d * c.speed).max(0.0);
            }
            // arrows stay on the same moment of the clip's content: rebase
            // from the clip as it was when the drag began
            if let Some(o) = self.tl.trim_orig.as_ref().filter(|o| o.id == id) {
                cm.anims = o.anims.clone();
                cm.cut_head_anims(ns - o.start);
                // a start→end animation keeps its positions on the content
                if ns > o.start {
                    (cm.xform, cm.end_xform) = o.piece_xforms(ns - o.start, o.duration);
                } else {
                    (cm.xform, cm.end_xform) = (o.xform, o.end_xform);
                }
            }
        } else {
            let mut hi = next_start;
            if let Some(md) = media_dur {
                hi = hi.min(c.start + (md - c.src_in) / c.speed);
            }
            let lo = (c.start + min_len).min(hi.max(c.start));
            let ne = t.clamp(lo, hi.max(lo));
            cm.duration = ne - c.start;
            if let Some(o) = self.tl.trim_orig.as_ref().filter(|o| o.id == id) {
                cm.anims = o.anims.clone();
                cm.clip_tail_anims();
                if cm.duration < o.duration {
                    (cm.xform, cm.end_xform) = o.piece_xforms(0.0, cm.duration);
                } else {
                    (cm.xform, cm.end_xform) = (o.xform, o.end_xform);
                }
            }
        }
    }

    fn draw_clip(&self, painter: &egui::Painter, c: &Clip, cr: Rect, alpha: f32, muted: bool, hidden: bool) {
        let base = clip_color(&self.project, c);
        let fill = if hidden { base.linear_multiply(0.4) } else { base }.linear_multiply(alpha);
        // body with a lighter top band (soft gradient look) and a bright edge
        painter.rect_filled(cr, 6.0, fill);
        let band = Rect::from_min_max(cr.min, pos2(cr.right(), cr.top() + (cr.height() * 0.45).min(18.0)));
        painter.rect_filled(band, egui::CornerRadius { nw: 6, ne: 6, sw: 0, se: 0 }, lighten(base, 0.12).linear_multiply(alpha));
        painter.rect_filled(Rect::from_min_size(cr.min, vec2(cr.width(), 1.0)).shrink2(vec2(4.0, 0.0)), 0.0, lighten(base, 0.35).linear_multiply(alpha));
        let inner = painter.with_clip_rect(cr.intersect(painter.clip_rect()));
        let media = c.media_id().and_then(|m| self.project.media(m));
        // thumbnail
        if let (Some(m), false) = (media, c.hide_video)
            && let Some(tex) = self.thumbs.get(&m.id) {
                let h = cr.height() - 4.0;
                let sz = tex.resolution_vec2();
                let w = h * sz.x / sz.y.max(1.0);
                if cr.width() > w + 30.0 {
                    let r = Rect::from_min_size(pos2(cr.left() + 2.0, cr.top() + 2.0), vec2(w, h));
                    inner.image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE.linear_multiply(alpha));
                }
            }
        // waveform
        if let Some(m) = media
            && m.has_audio && !c.mute_audio
                && let Some(pk) = self.peaks.get(&m.id) {
                    let audio_only = m.kind == MediaKind::Audio || c.hide_video;
                    let wr = if audio_only {
                        cr.shrink2(vec2(0.0, 4.0))
                    } else {
                        Rect::from_min_max(pos2(cr.left(), cr.center().y + 2.0), pos2(cr.right(), cr.bottom() - 2.0))
                    };
                    let col = if muted { Color32::from_gray(90) } else { Color32::from_rgba_unmultiplied(200, 255, 220, 170) };
                    let x0 = cr.left().max(painter.clip_rect().left());
                    let x1 = cr.right().min(painter.clip_rect().right());
                    let mut x = x0;
                    let vol = c.volume.min(2.0);
                    while x < x1 {
                        let a = c.src_in + ((x - cr.left()) as f64) / self.pps as f64 * c.speed;
                        let b = c.src_in + ((x + 2.0 - cr.left()) as f64) / self.pps as f64 * c.speed;
                        let ia = (a * PEAKS_PER_SEC) as usize;
                        let ib = ((b * PEAKS_PER_SEC) as usize).max(ia + 1).min(pk.len());
                        let v = pk.get(ia..ib).map(|s| s.iter().cloned().fold(0.0f32, f32::max)).unwrap_or(0.0) * vol * c.env_gain(a).sqrt();
                        let hh = (v.min(1.0) * wr.height() / 2.0).max(0.5);
                        inner.line_segment([pos2(x, wr.center().y - hh), pos2(x, wr.center().y + hh)], Stroke::new(1.5, col.linear_multiply(alpha)));
                        x += 2.0;
                    }
                }
        // fades & transitions
        let pps = self.pps;
        if c.fade_in > 0.0 {
            let w = c.fade_in * pps;
            inner.line_segment([cr.left_bottom(), pos2(cr.left() + w, cr.top())], Stroke::new(1.5, Color32::WHITE));
        }
        if c.fade_out > 0.0 {
            let w = c.fade_out * pps;
            inner.line_segment([pos2(cr.right() - w, cr.top()), cr.right_bottom()], Stroke::new(1.5, Color32::WHITE));
        }
        for (tr, left) in [(c.trans_in, true), (c.trans_out, false)] {
            if let Some(tr) = tr {
                let w = (tr.duration * pps).min(cr.width() / 2.0);
                let r = if left {
                    Rect::from_min_size(cr.min, vec2(w, 8.0))
                } else {
                    Rect::from_min_size(pos2(cr.right() - w, cr.top()), vec2(w, 8.0))
                };
                inner.rect_filled(r, 2.0, Color32::from_rgba_unmultiplied(255, 255, 255, 120));
            }
        }
        // volume envelope of the selected clip
        if Some(c.id) == self.selected && media.map(|m| m.has_audio).unwrap_or(false) && !c.mute_audio {
            let x_of = |st: f64| cr.left() + ((st - c.src_in) / c.speed) as f32 * self.pps;
            let col = Color32::from_rgb(255, 210, 80);
            let mut line = vec![pos2(cr.left(), env_y(cr, c.env_gain(c.src_in)))];
            for (st, g) in &c.envelope {
                line.push(pos2(x_of(*st), env_y(cr, *g)));
            }
            line.push(pos2(cr.right(), env_y(cr, c.env_gain(c.src_in + c.src_len()))));
            inner.add(egui::Shape::line(line, Stroke::new(1.5, col)));
            for (st, g) in &c.envelope {
                inner.circle_filled(pos2(x_of(*st), env_y(cr, *g)), 4.0, col);
            }
        }
        let label = c.label(&self.project);
        let label = if (c.speed - 1.0).abs() > 1e-3 { format!("{label}  ×{:.2}", c.speed) } else { label };
        let galley = inner.layout_no_wrap(label, egui::FontId::proportional(11.5), Color32::WHITE.linear_multiply(alpha.max(0.6)));
        let lp = pos2(cr.left().max(inner.clip_rect().left()) + 7.0, cr.top() + 3.0);
        let pill = Rect::from_min_size(lp - vec2(3.0, 1.0), galley.size() + vec2(6.0, 2.0));
        inner.rect_filled(pill, 4.0, Color32::from_black_alpha(70));
        inner.galley(lp, galley, Color32::WHITE);
        // behavior badge
        if let Some(b) = &c.behavior {
            let g = inner.layout_no_wrap(format!("✦ {}", b.name.label()), egui::FontId::proportional(10.0), Color32::WHITE);
            let bp = pos2(cr.left().max(inner.clip_rect().left()) + 7.0, cr.bottom() - g.size().y - 4.0);
            inner.rect_filled(Rect::from_min_size(bp - vec2(3.0, 1.0), g.size() + vec2(6.0, 2.0)), 4.0, Color32::from_rgba_unmultiplied(120, 70, 200, 200));
            inner.galley(bp, g, Color32::WHITE);
        }
        // animation arrows
        for an in &c.anims {
            let x0 = cr.left() + an.start as f32 * pps;
            let x1 = (x0 + an.duration as f32 * pps).max(x0 + 6.0);
            let y = cr.top() + cr.height() * 0.62;
            let col = if self.sel_anim == Some(an.id) { ACCENT } else { Color32::from_rgb(255, 214, 64) };
            inner.line_segment([pos2(x0, y), pos2(x1, y)], Stroke::new(2.5, Color32::from_black_alpha(120)));
            inner.line_segment([pos2(x0, y), pos2(x1, y)], Stroke::new(1.8, col));
            inner.circle_stroke(pos2(x0, y), 3.5, Stroke::new(1.5, col));
            inner.add(egui::Shape::convex_polygon(vec![pos2(x1 + 2.0, y), pos2(x1 - 6.0, y - 5.0), pos2(x1 - 6.0, y + 5.0)], col, Stroke::NONE));
        }
        if Some(c.id) == self.selected {
            painter.rect_stroke(cr.expand(2.0), 8.0, Stroke::new(3.0, ACCENT.linear_multiply(0.25)), StrokeKind::Outside);
            painter.rect_stroke(cr, 6.0, Stroke::new(2.0, ACCENT), StrokeKind::Inside);
            for x in [cr.left() + 2.0, cr.right() - 5.0] {
                painter.rect_filled(Rect::from_min_size(pos2(x, cr.center().y - 8.0), vec2(3.0, 16.0)), 1.5, Color32::WHITE);
            }
        } else {
            painter.rect_stroke(cr, 6.0, Stroke::new(1.0, Color32::from_black_alpha(140)), StrokeKind::Inside);
        }
    }
}
