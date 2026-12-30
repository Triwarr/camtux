//! Multi-track timeline: ruler, track headers, clips, trimming, moving,
//! snapping, range selection and drag-and-drop from the media bin.

use crate::app::{ACCENT, App, Placement, Role, fmt_time};
use crate::media::PEAKS_PER_SEC;
use crate::model::*;
use eframe::egui::{self, Color32, CursorIcon, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2, pos2, vec2};

/// Drag-and-drop payload for media bin items.
pub struct DragMedia(pub Id);

/// Something dragged from its panel onto the timeline.
pub enum DragNew {
    Transition(crate::model::TransitionKind),
    Asset(Box<crate::library::Asset>),
    Effect(crate::effects::Effect),
}

/// Make a panel's tile something that can be dragged; its name follows the
/// pointer.
pub fn drag_tile(resp: &egui::Response, name: &str, what: impl FnOnce() -> DragNew) {
    if resp.drag_started_by(egui::PointerButton::Primary) {
        resp.dnd_set_drag_payload(what());
    }
    if resp.dragged()
        && let Some(p) = resp.ctx.input(|i| i.pointer.hover_pos())
    {
        let painter = resp.ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("drag-name")));
        let g = painter.layout_no_wrap(name.to_string(), egui::FontId::proportional(12.0), Color32::WHITE);
        let r = Rect::from_min_size(p + vec2(14.0, 10.0), g.size() + vec2(14.0, 8.0));
        painter.rect_filled(r, 5.0, Color32::from_rgb(30, 90, 80));
        painter.galley(r.min + vec2(7.0, 4.0), g, Color32::WHITE);
    }
}

#[derive(Clone, Copy)]
enum Drag {
    Move { id: Id, grab: f64, to_track: usize, to_start: f64, ripple: bool },
    /// A box around clips, from this time and track on.
    Box { t: f64, track: usize },
    TrimL { id: Id },
    TrimR { id: Id },
    Scrub,
    Range { anchor: f64 },
    EnvPoint { id: Id, idx: usize },
    /// An animation arrow: part 0 = start dot, 1 = arrowhead, 2 = the line.
    Anim { id: Id, anim: u64, part: u8, grab: f64 },
}

/// Where a clip's animation arrows are: below its name.
fn arrow_y(cr: Rect) -> f32 {
    (cr.top() + cr.height() * 0.62).max(cr.top() + 22.0).min(cr.bottom() - 5.0)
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

/// A sound's waveform at every scale: the loudest of every 1, 4, 16… samples.
/// Zoomed out, a column of the timeline stands for minutes of sound; it takes
/// a few steps to draw it either way.
#[derive(Clone)]
pub struct Wave {
    from: std::sync::Arc<Vec<f32>>,
    levels: std::sync::Arc<Vec<Vec<f32>>>,
}

impl Wave {
    pub fn new(from: std::sync::Arc<Vec<f32>>) -> Self {
        let mut levels: Vec<Vec<f32>> = vec![];
        loop {
            let last: &[f32] = levels.last().unwrap_or(&from);
            if last.len() < 8 {
                break;
            }
            let next = last.chunks(4).map(|c| c.iter().copied().fold(0.0, f32::max)).collect();
            levels.push(next);
        }
        Self { from, levels: std::sync::Arc::new(levels) }
    }

    /// This one, or a new one if the samples are others now.
    fn of(&mut self, now: &std::sync::Arc<Vec<f32>>) -> Wave {
        if !std::sync::Arc::ptr_eq(&self.from, now) {
            *self = Self::new(now.clone());
        }
        self.clone()
    }

    /// The loudest of samples `a` to `b`.
    fn most(&self, mut a: usize, b: usize) -> f32 {
        let mut b = b.min(self.from.len());
        let mut m = 0.0f32;
        let mut level: &[f32] = &self.from;
        let mut next = self.levels.iter();
        // the ends one by one, what is between them on the next level
        while a < b {
            let Some(up) = next.next().filter(|_| b - a > 8) else {
                return level[a..b].iter().copied().fold(m, f32::max);
            };
            while !a.is_multiple_of(4) {
                m = m.max(level[a]);
                a += 1;
            }
            while !b.is_multiple_of(4) {
                b -= 1;
                m = m.max(level[b]);
            }
            (a, b, level) = (a / 4, b / 4, up);
        }
        m
    }
}

#[derive(Default)]
pub struct TimelineState {
    drag: Option<Drag>,
    /// The clip as it was when a trim started (arrows are rebased from it).
    trim_orig: Option<Clip>,
    /// Playback goes on when the playhead is let go.
    resume: bool,
    /// The moment under the pointer while a clip is dragged.
    at: f64,
    /// Everything as it was when the drag began (Esc goes back to it).
    before: Option<Project>,
}

const HEADER_W: f32 = 168.0;
/// The row of times, and below it (when there are any) the row of markers.
const TIMES_H: f32 = 32.0;
/// The playhead's handle, in the lower part of the row of times.
const HANDLE_H: f32 = 13.0;
const MARKS_H: f32 = 18.0;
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

/// Zoom range, in pixels per second.
/// What to say when a video moved and its titles couldn't.
pub const TITLES_STAYED: &str = "Moved, but titles stayed where they were: they would have been on top of each other";
pub const MIN_PPS: f32 = 0.05;
pub const MAX_PPS: f32 = 600.0;
/// Lanes don't get lower than this: with more tracks the timeline scrolls.
const MIN_LANE: f32 = 32.0;
const BAR: f32 = 10.0;

/// Where things are on the timeline (as last drawn).
#[derive(Clone, Copy)]
pub struct TlMap {
    pub rect: Rect,
    lane_x0: f32,
    track_h: f32,
    n: usize,
    pps: f64,
    scroll: f64,
    scroll_y: f32,
    ruler_h: f32,
}

impl TlMap {
    /// Where a moment is on the screen, and the middle of a track.
    #[cfg(test)]
    pub fn x(&self, t: f64) -> f32 {
        (self.lane_x0 as f64 + t * self.pps - self.scroll) as f32
    }
    #[cfg(test)]
    pub fn y(&self, track: usize) -> f32 {
        self.rect.top() + self.ruler_h + (self.n - 1 - track) as f32 * self.track_h - self.scroll_y + self.track_h * 0.3
    }
    fn x2t(&self, x: f32) -> f64 {
        ((x - self.lane_x0) as f64 + self.scroll) / self.pps
    }
    fn track_at(&self, y: f32) -> Option<usize> {
        let top = self.rect.top() + self.ruler_h;
        if y < top {
            return None;
        }
        let r = ((y - top + self.scroll_y) / self.track_h).floor() as isize;
        (r >= 0 && (r as usize) < self.n).then(|| self.n - 1 - r as usize)
    }
}

/// A scrollbar: `at` and `view` out of `total`. Returns the new position
/// while it is being dragged.
fn scrollbar(ui: &egui::Ui, id: &str, bar: Rect, at: f32, view: f32, total: f32, vertical: bool) -> Option<f32> {
    if total <= view + 1.0 {
        return None;
    }
    let len = if vertical { bar.height() } else { bar.width() };
    let size = (view / total * len).max(24.0).min(len);
    let room = (len - size).max(1.0);
    let pos = (at / (total - view)).clamp(0.0, 1.0) * room;
    let thumb = if vertical {
        Rect::from_min_size(pos2(bar.left(), bar.top() + pos), vec2(bar.width(), size))
    } else {
        Rect::from_min_size(pos2(bar.left() + pos, bar.top()), vec2(size, bar.height()))
    };
    let r = ui.interact(bar, egui::Id::unique(id), Sense::click_and_drag());
    let hot = r.hovered() || r.dragged();
    ui.painter().rect_filled(bar, 4.0, Color32::from_black_alpha(90));
    ui.painter().rect_filled(thumb.shrink(2.0), 3.0, if hot { crate::theme::MUTED } else { Color32::from_gray(70) });
    let axis = |v: Vec2| if vertical { v.y } else { v.x };
    if r.dragged() {
        return Some((at + axis(r.drag_delta()) / room * (total - view)).clamp(0.0, total - view));
    }
    if r.clicked()
        && let Some(p) = r.interact_pointer_pos()
        && !thumb.contains(p)
    {
        let k = (axis(p - bar.min) - size / 2.0) / room;
        return Some((k * (total - view)).clamp(0.0, total - view));
    }
    None
}

impl App {
    /// Time and track for files dropped at `at` (or at the end, when that
    /// isn't on the lanes).
    pub fn drop_place(&self, at: Option<Pos2>) -> (f64, usize) {
        match (at, self.tl_map) {
            (Some(p), Some(m)) if p.x >= m.lane_x0 && self.project.duration() > 0.0 => (self.snap(m.x2t(p.x).max(0.0), &[], 0.0), m.track_at(p.y).unwrap_or(0)),
            _ => (self.project.duration(), 0),
        }
    }

    /// No timeline drag in progress.
    pub fn tl_idle(&self) -> bool {
        self.tl.drag.is_none()
    }

    pub fn timeline_ui(&mut self, ui: &mut egui::Ui) {
        // ---- controls row
        ui.horizontal(|ui| {
            let play = if self.playing.is_some() { "❚❚" } else { "▶" };
            // (as wide with either sign: what is beside it stays in its place)
            if ui.add_sized([46.0, ui.spacing().interact_size.y], egui::Button::new(play)).clicked() {
                self.toggle_play();
            }
            ui.separator();
            // (in a narrow window, or with a range's own buttons next to
            // them, just their icons)
            let words = ui.available_width() > if self.range.is_some() { 1420.0 } else { 800.0 };
            let there = self.project.tracks.iter().filter(|t| !t.locked).flat_map(|t| &t.clips).any(|c| c.start < self.playhead - 1e-6 && c.end() > self.playhead + 1e-6);
            if ui.add_enabled(there, egui::Button::new(if words { "✂ Split" } else { "✂" })).on_hover_text(crate::keymap::hint("Split the selected clip at the playhead; without one, every clip there ({split})")).on_disabled_hover_text("Put the playhead on a clip first").clicked() {
                self.split_at_playhead();
            }
            let chosen = self.selected.is_some() || self.range.is_some() || self.selected_zoom.is_some();
            if ui.add_enabled(chosen, egui::Button::new(if words { "🗑 Delete" } else { "🗑" })).on_hover_text(crate::keymap::hint("Delete what is selected ({delete}). {rippledel} closes the gap as well.")).on_disabled_hover_text("Select a clip or a range first").clicked() {
                self.delete_selection();
            }
            if ui.add_enabled(chosen, egui::Button::new(if words { "⇤ Delete + close gap" } else { "⇤" })).on_hover_text(crate::keymap::hint("Delete what is selected, and what comes after moves up ({rippledel})")).on_disabled_hover_text("Select a clip or a range first").clicked() {
                self.ripple_delete_selection();
            }
            ui.separator();
            ui.label("Zoom");
            let mut z = self.pps;
            // (all the way to the left is the whole project, and some room)
            let w = self.tl_map.map(|m| m.rect.right() - m.lane_x0).unwrap_or(800.0);
            let least = (w * 0.5 / self.project.duration().max(20.0) as f32).clamp(MIN_PPS, 40.0).min(z);
            if ui.add(crate::theme::slider(&mut z, least..=MAX_PPS).logarithmic(true).show_value(false)).changed()
                && let Some(m) = self.tl_map
            {
                // around the playhead if it's in view, else the middle
                let w = (m.rect.right() - m.lane_x0) as f64;
                let px = self.playhead * m.pps - m.scroll;
                let px = if (0.0..=w).contains(&px) { px } else { w / 2.0 };
                let t = (px + m.scroll) / m.pps;
                self.pps = z;
                self.scroll_x = (t * z as f64 - px).max(0.0) as f32;
            }
            if ui.button("Fit").on_hover_text("Show the whole project").clicked() {
                let w = self.tl_map.map(|m| m.rect.right() - m.lane_x0).unwrap_or(800.0);
                let d = self.project.duration().max(5.0);
                self.pps = ((w - 40.0).max(100.0) / d as f32).clamp(MIN_PPS, MAX_PPS);
                self.scroll_x = 0.0;
            }
            if ui.button("+ Track").clicked() {
                self.project.add_track();
            }
            ui.toggle_value(&mut self.snapping, "🧲 Snap").on_hover_text("Clips snap to each other and to the playhead");
            if ui.button("⚑ Marker").on_hover_text(crate::keymap::hint("Add a marker at the playhead ({marker})")).clicked() {
                self.add_marker();
            }
            self.help_mark(ui, "3-edit/cut");
            ui.separator();
            if let Some((a, b)) = self.range {
                ui.label(RichText::new(format!("Selection {} – {}  ({})", fmt_time(a), fmt_time(b), fmt_time(b - a))).color(ACCENT));
                if ui.button("✂ Cut out").on_hover_text(crate::keymap::hint("Remove the selection and close the gap ({cut})")).clicked() {
                    self.ripple_cut_range();
                }
                if ui.button("Delete (keep gap)").clicked() {
                    self.delete_selection();
                }
                if ui.button("▶ Play").on_hover_text(crate::keymap::hint("Play the selection ({playsel})")).clicked() {
                    self.play_selection();
                }
                if ui.button("🔇 Silence").on_hover_text("Mute the sound in the selection, keep the picture").clicked() {
                    self.project.silence_range(a, b);
                }
                if ui.button("✕").on_hover_text("Clear selection").clicked() {
                    self.range = None;
                }
            } else {
                ui.add(egui::Label::new(RichText::new("Shift-drag the row of times to select a part of all tracks").weak().small()).truncate());
            }
        });

        let ruler_h = if self.project.markers.is_empty() { TIMES_H } else { TIMES_H + MARKS_H };
        let avail = ui.available_size();
        let whole = Rect::from_min_size(ui.cursor().min, avail);
        let n = self.project.tracks.len().max(1);
        let lane_x0 = whole.left() + HEADER_W;
        // scrollbars: along the bottom, and on the right when the tracks
        // don't all fit
        let lanes_h = whole.height() - BAR - ruler_h;
        let tall = n as f32 * MIN_LANE > lanes_h;
        let size = avail - vec2(if tall { BAR } else { 0.0 }, BAR);
        let (resp, painter) = ui.allocate_painter(size, Sense::click_and_drag());
        let rect = resp.rect;
        let track_h = (lanes_h / n as f32).clamp(MIN_LANE, 140.0);
        let max_y = (n as f32 * track_h - lanes_h).max(0.0);
        if tall && let Some(y) = scrollbar(ui, "tl-vscroll", Rect::from_min_max(pos2(rect.right(), rect.top() + ruler_h), pos2(rect.right() + BAR, rect.bottom())), self.scroll_y, lanes_h, n as f32 * track_h, true) {
            self.scroll_y = y;
        }
        let view_w = rect.right() - lane_x0;
        // (room to work after the end)
        let total_w = ((self.project.duration().max(self.playhead) * self.pps as f64) as f32 + view_w * 0.5).max(self.scroll_x + view_w).max(view_w);
        if let Some(x) = scrollbar(ui, "tl-hscroll", Rect::from_min_max(pos2(lane_x0, rect.bottom()), pos2(rect.right(), rect.bottom() + BAR)), self.scroll_x, view_w, total_w, false) {
            self.scroll_x = x;
            self.follow = false;
        }
        // a newly added or chosen clip's track comes into view
        if tall && self.shown_sel != self.selected {
            self.shown_sel = self.selected;
            if let Some((ti, _)) = self.selected.and_then(|id| self.project.find_clip(id)) {
                let y = (n - 1 - ti) as f32 * track_h;
                self.scroll_y = self.scroll_y.clamp((y + track_h - lanes_h).max(0.0), y.max(0.0));
            }
        }
        self.scroll_y = self.scroll_y.clamp(0.0, max_y);
        let pps = self.pps as f64;
        let scroll = self.scroll_x as f64;
        let x2t = |x: f32| ((x - lane_x0) as f64 + scroll) / pps;
        // (a track may have been added since the top of this function: it is
        // drawn above the first until the next picture)
        let row_of = |ti: usize| n as f32 - 1.0 - ti as f32;
        let scroll_y = self.scroll_y;
        let lane_rect = |ti: usize| {
            let y = rect.top() + ruler_h + row_of(ti) * track_h - scroll_y;
            Rect::from_min_max(pos2(lane_x0, y), pos2(rect.right(), y + track_h))
        };
        // ---- scroll / zoom
        if resp.hovered() {
            // (egui turns Ctrl+wheel and pinching into a zoom factor; it
            // never arrives as scrolling)
            let (delta, zoom, shift, over) = ui.input(|i| (i.smooth_scroll_delta(), i.zoom_delta(), i.modifiers.shift, i.pointer.hover_pos()));
            if zoom != 1.0 {
                if let Some(mp) = resp.hover_pos() {
                    let t = x2t(mp.x);
                    let np = (self.pps * zoom).clamp(MIN_PPS, MAX_PPS);
                    self.pps = np;
                    self.scroll_x = (t * np as f64 - (mp.x - lane_x0) as f64).max(0.0) as f32;
                    self.follow = false;
                }
            } else if delta != Vec2::ZERO {
                // the wheel moves through time; over the track names (or
                // everywhere else a list would scroll) through the tracks.
                // (with Shift egui has already turned it sideways)
                let on_names = over.is_some_and(|p| p.x < lane_x0);
                if tall && on_names && !shift {
                    self.scroll_y = (self.scroll_y - delta.y).clamp(0.0, max_y);
                } else {
                    let end = (self.project.duration() * pps) as f32;
                    self.scroll_x = (self.scroll_x - delta.x - delta.y).clamp(0.0, end.max(self.scroll_x.min(end)));
                    self.follow = false;
                }
            }
        }
        let px = self.playhead * pps - self.scroll_x as f64;
        let w = view_w as f64;
        if self.playing.is_some() {
            // turn the page when the playhead leaves the view, unless the
            // user is looking elsewhere
            if self.follow && !(0.0..=w - 20.0).contains(&px) {
                self.scroll_x = (self.playhead * pps - w * 0.1).max(0.0) as f32;
            } else if (0.0..=w - 20.0).contains(&px) {
                self.follow = true;
            }
        } else if self.reveal && !(0.0..=w).contains(&px) && self.tl.drag.is_none() {
            self.scroll_x = (self.playhead * pps - w * 0.3).max(0.0) as f32;
        }
        self.reveal = false;
        let pps = self.pps as f64;
        let scroll = self.scroll_x as f64;
        let t2x = |t: f64| lane_x0 + (t * pps - scroll) as f32;
        let map = TlMap { rect, lane_x0, track_h, n, pps, scroll, scroll_y: self.scroll_y, ruler_h };
        self.tl_map = Some(map);
        let x2t = |x: f32| map.x2t(x);
        let track_at = |y: f32| map.track_at(y);
        let lanes = Rect::from_min_max(pos2(rect.left(), rect.top() + ruler_h), rect.max);

        // ---- background & ruler
        painter.rect_filled(rect, 8.0, crate::theme::BG0);
        let ruler = Rect::from_min_max(pos2(lane_x0, rect.top()), pos2(rect.right(), rect.top() + ruler_h));
        painter.rect_filled(ruler, egui::CornerRadius { nw: 0, ne: 8, sw: 0, se: 0 }, crate::theme::BG0);
        painter.line_segment([ruler.left_bottom(), ruler.right_bottom()], Stroke::new(1.0, crate::theme::LINE));
        let times_b = rect.top() + TIMES_H;
        let step = [0.04, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1200.0, 1800.0, 3600.0, 7200.0]
            .into_iter()
            .find(|s| s * pps >= 80.0)
            .unwrap_or(14400.0);
        let t_start = (x2t(lane_x0) / step).floor() * step;
        let mut t = t_start.max(0.0);
        let font = egui::FontId::proportional(11.0);
        while t2x(t) < rect.right() {
            let x = t2x(t);
            if x >= lane_x0 {
                painter.line_segment([pos2(x, times_b - 9.0), pos2(x, times_b)], Stroke::new(1.0, Color32::from_gray(110)));
                painter.text(pos2(x + 4.0, ruler.top() + 4.0), egui::Align2::LEFT_TOP, fmt_time(t), font.clone(), crate::theme::MUTED);
            }
            for k in 1..5 {
                let xs = t2x(t + step * k as f64 / 5.0);
                if xs >= lane_x0 {
                    painter.line_segment([pos2(xs, times_b - 4.0), pos2(xs, times_b)], Stroke::new(1.0, Color32::from_gray(60)));
                }
            }
            t += step;
        }

        // ---- lanes
        let lane_painter = painter.with_clip_rect(lanes);
        for ti in 0..self.project.tracks.len() {
            let lr = lane_rect(ti);
            let shade = if row_of(ti) % 2.0 == 0.0 { Color32::from_rgb(19, 21, 26) } else { Color32::from_rgb(16, 18, 22) };
            lane_painter.rect_filled(lr, 0.0, shade);
            lane_painter.line_segment([lr.left_bottom(), lr.right_bottom()], Stroke::new(1.0, Color32::from_rgb(30, 33, 41)));
        }

        let clip_painter = painter.with_clip_rect(Rect::from_min_max(pos2(lane_x0, rect.top()), rect.max));

        let body_painter = painter.with_clip_rect(Rect::from_min_max(pos2(lane_x0, lanes.top()), rect.max));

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
        // (more than one: all of them go along)
        let going = match self.tl.drag {
            Some(Drag::Move { id, ripple, .. }) => self.moves_with(id, ripple),
            _ => vec![],
        };
        let goes: std::collections::HashSet<Id> = going.iter().copied().collect();
        for (ti, track) in self.project.tracks.iter().enumerate() {
            let lr = lane_rect(ti);
            for c in &track.clips {
                let cr = Rect::from_min_max(pos2(t2x(c.start), lr.top() + 3.0), pos2(t2x(c.end()), lr.bottom() - 3.0));
                if cr.right() < lane_x0 || cr.left() > rect.right() || cr.bottom() < lanes.top() || cr.top() > rect.bottom() {
                    continue;
                }
                let alpha = if Some(c.id) == moving || goes.contains(&c.id) { 0.35 } else { 1.0 };
                self.draw_clip(&body_painter, c, cr, alpha, track.muted, track.hidden);
            }
        }
        // ghost of a clip being moved
        if let Some(Drag::Move { id, to_track, to_start, .. }) = self.tl.drag
            && going.len() > 1
            && let Some((ti, ci)) = self.project.find_clip(id)
        {
            let by = to_start - self.project.tracks[ti].clips[ci].start;
            let pushes = matches!(self.tl.drag, Some(Drag::Move { ripple: true, .. }));
            let up = if pushes { 0 } else { self.lanes_up(&going, by, to_track as isize - ti as isize) };
            let ok = self.project.room_for(&going, by, up).is_some();
            for id in &going {
                let Some((ti, ci)) = self.project.find_clip(*id) else { continue };
                let mut g = self.project.tracks[ti].clips[ci].clone();
                g.start += by;
                let lr = lane_rect(ti.saturating_add_signed(up).min(self.project.tracks.len() - 1));
                let cr = Rect::from_min_max(pos2(t2x(g.start), lr.top() + 3.0), pos2(t2x(g.end()), lr.bottom() - 3.0));
                if cr.right() >= lane_x0 && cr.left() <= rect.right() {
                    self.draw_clip(&body_painter, &g, cr, 0.85, false, false);
                    body_painter.rect_stroke(cr, 4.0, Stroke::new(2.0, if ok { ACCENT } else { Color32::RED }), StrokeKind::Inside);
                }
            }
        } else if let Some(Drag::Move { id, to_track, to_start, .. }) = self.tl.drag
            && let (Some(c), true) = (self.project.clip(id), to_track < self.project.tracks.len()) {
                let lr = lane_rect(to_track);
                let ok = self.project.tracks[to_track].fits(to_start, c.duration, Some(id)) && !self.project.tracks[to_track].locked;
                // dropped on others it goes in between them: a line shows where
                let between = if ok { self.drop_behind(id, to_track, to_start) } else { self.drop_between(id, to_track, to_start) };
                let ok = ok || between.is_some();
                let cr = Rect::from_min_max(pos2(t2x(to_start), lr.top() + 3.0), pos2(t2x(to_start + c.duration), lr.bottom() - 3.0));
                let mut g = c.clone();
                g.start = to_start;
                self.draw_clip(&body_painter, &g, cr, 0.85, false, false);
                body_painter.rect_stroke(cr, 4.0, Stroke::new(2.0, if ok { ACCENT } else { Color32::RED }), StrokeKind::Inside);
                if let Some((cut, ..)) = between {
                    let x = t2x(cut);
                    body_painter.line_segment([pos2(x, lr.top()), pos2(x, lr.bottom())], Stroke::new(5.0, Color32::WHITE));
                    body_painter.line_segment([pos2(x, lr.top()), pos2(x, lr.bottom())], Stroke::new(3.0, ACCENT));
                    for (y, d) in [(lr.top(), 1.0), (lr.bottom(), -1.0)] {
                        body_painter.add(egui::Shape::convex_polygon(vec![pos2(x - 7.0, y), pos2(x + 7.0, y), pos2(x, y + 9.0 * d)], ACCENT, Stroke::new(1.0, Color32::WHITE)));
                    }
                }
            }

        // (and over them: what is selected can be seen on every clip)
        if let Some((a, b)) = self.range {
            let (x0, x1) = (t2x(a), t2x(b));
            clip_painter.rect_filled(Rect::from_min_max(pos2(x0, rect.top() + ruler_h), pos2(x1, rect.bottom())), 0.0, Color32::from_rgba_unmultiplied(56, 189, 164, 60));
            for x in [x0, x1] {
                clip_painter.line_segment([pos2(x, rect.top()), pos2(x, rect.bottom())], Stroke::new(1.5, ACCENT));
            }
        }

        // zoom-n-pan markers on the ruler
        for z in &self.project.zooms {
            let x = t2x(z.time);
            let w = (z.ramp as f64 * pps) as f32;
            let r = Rect::from_min_max(pos2(x, times_b - 6.0), pos2(x + w.max(3.0), times_b));
            clip_painter.rect_filled(r, 1.0, if Some(z.id) == self.selected_zoom { ACCENT } else { Color32::from_rgb(200, 160, 60) });
        }

        // markers: their names in a row of their own, below the times
        let mut pills: Vec<(Rect, f64)> = vec![];
        let mut marks: Vec<(f64, &str)> = self.project.markers.iter().map(|m| (m.time, m.name.as_str())).collect();
        marks.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (i, (time, name)) in marks.iter().enumerate() {
            let x = t2x(*time);
            if x > rect.right() {
                break;
            }
            // (up to the next one)
            let room = marks.get(i + 1).map_or(200.0, |n| t2x(n.0) - x - 3.0).clamp(9.0, 200.0);
            if x + room < lane_x0 {
                continue;
            }
            let col = Color32::from_rgb(120, 170, 255);
            clip_painter.line_segment([pos2(x, times_b), pos2(x, rect.bottom())], Stroke::new(1.0, col.linear_multiply(0.5)));
            let mut job = egui::text::LayoutJob::simple_singleline(name.to_string(), egui::FontId::proportional(10.5), Color32::from_rgb(12, 20, 38));
            job.wrap = egui::text::TextWrapping::truncate_at_width((room - 10.0).max(0.0));
            let g = clip_painter.layout_job(job);
            let shown = room >= 24.0 && g.size().x > 0.0;
            let pill = Rect::from_min_size(pos2(x, times_b + 2.0), vec2(if shown { g.size().x + 10.0 } else { 7.0 }, MARKS_H - 4.0));
            clip_painter.rect_filled(pill, egui::CornerRadius { nw: 0, sw: 0, ne: 5, se: 5 }, col);
            if shown {
                clip_painter.galley(pos2(x + 5.0, pill.center().y - g.size().y / 2.0), g, Color32::BLACK);
            }
            pills.push((pill, *time));
        }

        // ---- headers
        let ruler_painter = painter.with_clip_rect(rect);
        ruler_painter.rect_filled(Rect::from_min_max(rect.min, pos2(lane_x0, rect.bottom())), egui::CornerRadius { nw: 8, ne: 0, sw: 8, se: 0 }, crate::theme::BG1);
        let hdr_painter = painter.with_clip_rect(lanes);
        let mut header_actions: Vec<(usize, &str)> = vec![];
        let old_clip = ui.clip_rect();
        ui.set_clip_rect(lanes.intersect(old_clip));
        for (ti, tr) in self.project.tracks.iter().enumerate() {
            let lr = lane_rect(ti);
            let hr = Rect::from_min_max(pos2(rect.left(), lr.top()), pos2(lane_x0 - 1.0, lr.bottom()));
            if hr.bottom() < lanes.top() + 4.0 || hr.top() > rect.bottom() - 4.0 {
                continue; // scrolled out
            }
            // header card with a colour tag
            let card = hr.shrink2(vec2(4.0, 2.0));
            hdr_painter.rect_filled(card, 6.0, crate::theme::BG2);
            let tag = crate::theme::TRACK_TAGS[ti % crate::theme::TRACK_TAGS.len()];
            hdr_painter.rect_filled(Rect::from_min_size(card.min + vec2(0.0, 0.0), vec2(4.0, card.height())), egui::CornerRadius { nw: 6, sw: 6, ne: 0, se: 0 }, tag);
            // (a long name ends before the buttons)
            let mut job = egui::text::LayoutJob::simple_singleline(tr.name.clone(), egui::FontId::proportional(12.5), if tr.hidden { crate::theme::MUTED } else { crate::theme::TEXT });
            job.wrap = egui::text::TextWrapping::truncate_at_width(card.width() - 12.0 - 3.0 * 23.0 - 6.0);
            let g = hdr_painter.layout_job(job);
            hdr_painter.galley(pos2(card.left() + 12.0, card.center().y - g.size().y / 2.0), g, crate::theme::TEXT);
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
            if hresp.secondary_clicked() {
                ui.data_mut(|d| d.remove_temp::<String>(name_id));
            }
            // (it stays open while the name is typed)
            egui::Popup::context_menu(&hresp).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                let mut name: String = ui.data_mut(|d| d.get_temp(name_id)).unwrap_or_else(|| tr.name.clone());
                ui.label("Name");
                let r = ui.text_edit_singleline(&mut name);
                if hresp.secondary_clicked() {
                    r.request_focus();
                }
                if r.changed() {
                    ui.data_mut(|d| d.insert_temp(name_id, name.clone()));
                }
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.button("Rename").clicked() || enter {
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
        ui.set_clip_rect(old_clip);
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
        ruler_painter.rect_filled(Rect::from_min_max(rect.min, pos2(lane_x0, rect.top() + ruler_h)), egui::CornerRadius { nw: 8, ne: 0, sw: 0, se: 0 }, crate::theme::BG1);

        // ---- playhead
        let px = t2x(self.playhead);
        if px >= lane_x0 {
            // its handle hangs from the ticks, below the numbers
            let top = times_b - HANDLE_H;
            painter.line_segment([pos2(px, top), pos2(px, rect.bottom())], Stroke::new(1.5, ACCENT));
            let shape = |d: f32| vec![pos2(px - 6.0, top + d), pos2(px + 6.0, top + d), pos2(px + 6.0, top + d + 7.0), pos2(px, top + d + HANDLE_H), pos2(px - 6.0, top + d + 7.0)];
            painter.add(egui::Shape::convex_polygon(shape(1.5), Color32::from_black_alpha(110), Stroke::NONE));
            painter.add(egui::Shape::convex_polygon(shape(0.0), ACCENT, Stroke::new(1.0, Color32::from_rgb(8, 40, 34))));
        }

        // ---- interaction
        let hit = |app: &App, p: Pos2| -> Option<(usize, Id, i8)> {
            let ti = track_at(p.y)?;
            if p.x < lane_x0 {
                return None;
            }
            // the one the pointer is on; a little beside a clip counts only
            // where there is no other
            let clips = &app.project.tracks[ti].clips;
            let over = |c: &&Clip, more: f32| p.x >= t2x(c.start) - more && p.x < t2x(c.end()) + more;
            if let Some(c) = clips.iter().find(|c| over(c, 0.0)).or_else(|| clips.iter().find(|c| over(c, 2.0))) {
                let (x0, x1) = (t2x(c.start), t2x(c.end()));
                {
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
        // (while something is dragged only the pointer knows where it is)
        if let Some(dm) = resp.dnd_hover_payload::<DragMedia>()
            && let Some(p) = ui.input(|i| i.pointer.hover_pos())
            && p.x >= lane_x0
        {
            let t = self.snap(x2t(p.x).max(0.0), &[], 0.0);
            let dur = self.project.media(dm.0).map(|m| m.duration).unwrap_or(1.0);
            let lr = lane_rect(track_at(p.y).unwrap_or(0));
            let r = Rect::from_min_max(pos2(t2x(t), lr.top() + 3.0), pos2(t2x(t + dur), lr.bottom() - 3.0));
            body_painter.rect_filled(r, 6.0, ACCENT.linear_multiply(0.25));
            body_painter.rect_stroke(r, 6.0, Stroke::new(1.5, ACCENT), StrokeKind::Inside);
            painter.line_segment([pos2(t2x(t), rect.top()), pos2(t2x(t), rect.bottom())], Stroke::new(1.0, Color32::WHITE));
        }
        // (asked for by its kind: taking another kind would lose it)
        if egui::DragAndDrop::has_payload_of_type::<DragMedia>(ui.ctx())
            && let Some(dm) = resp.dnd_release_payload::<DragMedia>()
            && let Some(p) = resp.hover_pos().or(ui.input(|i| i.pointer.hover_pos())) {
                let t = self.snap(x2t(p.x).max(0.0), &[], 0.0);
                let dur = self.project.media(dm.0).map(|m| m.duration).unwrap_or(1.0);
                let ti = track_at(p.y).unwrap_or(0);
                // (on the sign of a template: into its place)
                if hit(self, p).is_some_and(|(_, id, _)| Some(id) == self.project.slot()) && self.put_in_slot(dm.0) {
                    return;
                }
                let ti = self.free_track_from(ti, t, dur);
                let tid = self.project.tracks[ti].id;
                self.add_media_clip(dm.0, Placement { track_id: tid, start: t, skip: 0.0, role: Role::Normal, batch: None, link: 0 });
            }

        // a transition goes to the end of the clip that is nearest; a library
        // item to the time it's dropped at
        let end_at = |app: &App, p: Pos2| {
            let (ti, id, _) = hit(app, p)?;
            let c = app.project.clip(id)?;
            Some((id, x2t(p.x) < c.start + c.duration / 2.0, app.project.tracks[ti].locked))
        };
        if let Some(new) = resp.dnd_hover_payload::<DragNew>()
            && let Some(p) = ui.input(|i| i.pointer.hover_pos())
            && p.x >= lane_x0
        {
            let (r, ok) = match &*new {
                DragNew::Transition(_) => match end_at(self, p).and_then(|(id, first, locked)| Some((self.project.clip(id)?, self.project.find_clip(id)?.0, first, locked))) {
                    Some((c, ti, first, locked)) => {
                        let d = (self.trans_dur as f64).min(c.duration / 2.0);
                        let (a, b) = if first { (c.start, c.start + d) } else { (c.end() - d, c.end()) };
                        (Some((a, b, ti)), !locked && self.has_picture(c))
                    }
                    None => (None, false),
                },
                DragNew::Effect(e) => match hit(self, p).and_then(|(ti, id, _)| Some((ti, id, self.project.clip(id)?))) {
                    Some((ti, id, c)) => (Some((c.start, c.end(), ti)), self.effect_for(*e, id).iter().any(|i| self.effect_refused(*e, *i).is_none())),
                    None => (None, false),
                },
                DragNew::Asset(a) => {
                    let t = self.snap(x2t(p.x).max(0.0), &[], 0.0);
                    (Some((t, t + a.duration(), track_at(p.y).unwrap_or(0))), true)
                }
            };
            if let Some((a, b, ti)) = r {
                let lr = lane_rect(ti);
                let r = Rect::from_min_max(pos2(t2x(a), lr.top() + 3.0), pos2(t2x(b).max(t2x(a) + 4.0), lr.bottom() - 3.0));
                let col = if ok { ACCENT } else { Color32::RED };
                body_painter.rect_filled(r, 4.0, col.linear_multiply(0.35));
                body_painter.rect_stroke(r, 4.0, Stroke::new(1.5, col), StrokeKind::Inside);
            }
        }
        if egui::DragAndDrop::has_payload_of_type::<DragNew>(ui.ctx())
            && let Some(new) = resp.dnd_release_payload::<DragNew>()
            && let Some(p) = resp.hover_pos().or(ui.input(|i| i.pointer.hover_pos()))
        {
            match &*new {
                DragNew::Transition(k) => match end_at(self, p) {
                    Some((id, first, false)) => {
                        self.trans_kind = *k;
                        self.selected = Some(id);
                        self.shown_sel = Some(id);
                        self.apply_transition(first, !first);
                    }
                    Some(_) => self.status = "That track is locked".into(),
                    None => self.status = "Drop a transition on a clip: near its start or its end".into(),
                },
                DragNew::Effect(e) => match hit(self, p) {
                    // (one of several: all of them get it)
                    Some((_, id, _)) => {
                        let ids = if self.is_selected(id) { self.selection() } else { vec![id] };
                        if ids.len() == 1 {
                            self.select(Some(id), vec![]);
                            self.shown_sel = Some(id);
                        }
                        self.apply_effect(*e, &ids);
                    }
                    None => self.status = "Drop the effect on a clip".into(),
                },
                DragNew::Asset(a) => {
                    let t = self.snap(x2t(p.x).max(0.0), &[], 0.0);
                    self.add_asset_at(a, t, track_at(p.y));
                }
            }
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
                        // on a point: remove it; on the line: add one there
                        // (which changes nothing until it's dragged)
                        let st = c.src_at(x2t(p.x));
                        let g = c.env_gain(st);
                        match hit {
                            Some(i) => {
                                c.envelope.remove(i);
                            }
                            None if (env_y(*cr, g) - p.y).abs() <= 7.0 => {
                                c.envelope.push((st, g));
                                c.sort_envelope();
                            }
                            None => {}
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
                let y = arrow_y(cr);
                Some(c.anims.iter().map(|a| {
                    let x0 = t2x(c.start + a.start);
                    // an arrow cut off by the clip's end is drawn to the end
                    (id, a.id, x0, (t2x(c.start + (a.start + a.duration).min(c.duration))).max(x0 + 6.0), y)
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
        let env_hit = env_geom.as_ref().and_then(|(id, cr, pts)| {
            // (points in a part that was cut off aren't there to be grabbed)
            let p = press.filter(|p| cr.expand(4.0).contains(*p))?;
            pts.iter().position(|q| (*q - p).length() < 7.0).map(|idx| (*id, idx))
        });
        if let (Some(hp), Some((_, _, pts))) = (resp.hover_pos(), &env_geom)
            && pts.iter().any(|q| (*q - hp).length() < 7.0) {
                ui.ctx().set_cursor_icon(CursorIcon::Grab);
            }
        // (any button starts a drag for egui; a right click that moves a little
        // is still a right click)
        if resp.drag_started_by(egui::PointerButton::Primary) {
            self.tl.before = Some(self.project.clone());
            if let Some((id, anim, part)) = press.and_then(anim_hit) {
                let grab = press.map(|p| x2t(p.x)).unwrap_or(0.0) - self.project.clip(id).and_then(|c| c.anims.iter().find(|a| a.id == anim).map(|a| c.start + a.start)).unwrap_or(0.0);
                self.sel_anim = Some(anim);
                self.tl.drag = Some(Drag::Anim { id, anim, part, grab });
            } else if let (Some((id, idx)), true) = (env_hit, press.is_some()) {
                self.tl.drag = Some(Drag::EnvPoint { id, idx });
            } else if let Some(p) = press {
                if p.y < rect.top() + ruler_h && p.x >= lane_x0 {
                    if shift {
                        self.tl.drag = Some(Drag::Range { anchor: self.snap_frame(x2t(p.x).max(0.0)) });
                    } else {
                        self.tl.drag = Some(Drag::Scrub);
                        // playback waits while the playhead is dragged
                        self.tl.resume = self.playing.is_some() && self.narration.is_none();
                        if self.tl.resume {
                            self.stop_playback();
                        }
                        self.seek(self.on_frame(x2t(p.x)));
                    }
                } else if let Some((ti, id, edge)) = hit(self, p) {
                    // (one of several: all of them stay selected, and move)
                    if self.is_selected(id) && edge == 0 && !ui.input(|i| i.modifiers.alt) {
                        if self.several() {
                            let all = self.selection();
                            self.select(Some(id), all);
                        }
                    } else {
                        self.click_clip(id, egui::Modifiers { shift: false, ..ui.input(|i| i.modifiers) });
                    }
                    self.sel_anim = None;
                    // (it is under the pointer: no scrolling away from it)
                    self.shown_sel = Some(id);
                    self.selected_zoom = None;
                    self.range = None;
                    if !self.project.tracks[ti].locked {
                        let c = self.project.clip(id).unwrap();
                        self.tl.trim_orig = (edge != 0).then(|| c.clone());
                        self.tl.drag = Some(match edge {
                            -1 => Drag::TrimL { id },
                            1 => Drag::TrimR { id },
                            _ => Drag::Move { id, grab: x2t(p.x) - c.start, to_track: ti, to_start: c.start, ripple: shift },
                        });
                    }
                } else if p.x >= lane_x0 {
                    self.tl.drag = Some(if shift {
                        Drag::Range { anchor: self.snap_frame(x2t(p.x).max(0.0)) }
                    } else {
                        self.range = None;
                        Drag::Box { t: x2t(p.x), track: track_at(p.y).unwrap_or(0) }
                    });
                    self.selected = None;
                }
            }
        }
        // (also in the frame in which the button is let go: the last bit of a
        // quick movement counts)
        let let_go = resp.drag_stopped() && !ui.input(|i| i.pointer.primary_down());
        if (resp.dragged() || let_go)
            && let (Some(d), Some(p)) = (self.tl.drag, resp.interact_pointer_pos()) {
                let t = x2t(p.x).max(0.0);
                match d {
                    Drag::Scrub if (self.on_frame(t) - self.playhead).abs() > 1e-9 => self.seek(self.on_frame(t)),
                    Drag::Scrub => {}
                    Drag::Range { anchor } => {
                        let t = self.snap_frame(t);
                        let (a, b) = if t < anchor { (t, anchor) } else { (anchor, t) };
                        self.range = if b - a > 0.01 { Some((a, b)) } else { None };
                    }
                    Drag::Box { t: from, track } => {
                        let to = track_at(p.y.clamp(rect.top() + ruler_h + 1.0, (rect.bottom() - 1.0).max(rect.top() + ruler_h + 1.0))).unwrap_or(0);
                        let ids = self.inside(from.min(t), from.max(t), track.min(to), track.max(to));
                        self.select(ids.first().copied(), ids);
                        self.shown_sel = self.selected;
                        let (a, b) = (lane_rect(track), lane_rect(to));
                        let r = Rect::from_min_max(pos2(t2x(from.min(t)), a.top().min(b.top())), pos2(t2x(from.max(t)), a.bottom().max(b.bottom())));
                        body_painter.rect(r, 3.0, ACCENT.linear_multiply(0.08), Stroke::new(1.0, ACCENT), StrokeKind::Inside);
                    }
                    Drag::Move { id, grab, ripple, .. } => {
                        let dur = self.project.clip(id).map(|c| c.duration).unwrap_or(0.0);
                        self.tl.at = t;
                        let start = self.snap((t - grab).max(0.0), &self.moves_with(id, ripple), dur);
                        let to_track = track_at(p.y.clamp(rect.top() + ruler_h + 1.0, (rect.bottom() - 1.0).max(rect.top() + ruler_h + 1.0))).unwrap_or(0);
                        self.tl.drag = Some(Drag::Move { id, grab, to_track, to_start: start, ripple });
                    }
                    Drag::EnvPoint { id, idx } => {
                        if let Some((_, cr, _)) = &env_geom {
                            let g = env_g(*cr, p.y);
                            if let Some(c) = self.project.clip_mut(id) {
                                let lo = idx.checked_sub(1).and_then(|i| c.envelope.get(i)).map(|q| q.0 + 0.001).unwrap_or(c.src_in);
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
                // auto-scroll near the edges, for as long as it's held there
                let step = if let_go { 0.0 } else { 480.0 * ui.input(|i| i.stable_dt).min(0.05) };
                let mut go = false;
                if p.x > rect.right() - 20.0 {
                    self.scroll_x += step;
                    go = true;
                } else if p.x < lane_x0 + 10.0 && self.scroll_x > 0.0 {
                    self.scroll_x = (self.scroll_x - step).max(0.0);
                    go = true;
                }
                if tall && matches!(d, Drag::Move { .. }) {
                    if p.y > rect.bottom() - 12.0 && self.scroll_y < max_y {
                        self.scroll_y = (self.scroll_y + step * 0.5).min(max_y);
                        go = true;
                    } else if p.y < lanes.top() + 12.0 && self.scroll_y > 0.0 {
                        self.scroll_y = (self.scroll_y - step * 0.5).max(0.0);
                        go = true;
                    }
                }
                if go && !let_go {
                    ui.ctx().request_repaint();
                }
            }
        if resp.drag_stopped() {
            // egui ends a drag when Esc is pressed: the button is still down
            let cancelled = ui.input(|i| i.pointer.primary_down());
            let before = self.tl.before.take();
            if cancelled {
                if let Some(b) = before
                    && !matches!(self.tl.drag, Some(Drag::Scrub))
                {
                    self.project = b;
                }
                if matches!(self.tl.drag, Some(Drag::Range { .. })) {
                    self.range = None;
                }
                self.status = "Cancelled".into();
            } else if let Some(Drag::Move { id, to_track, to_start, ripple, .. }) = self.tl.drag
                && let ids = self.moves_with(id, ripple)
                && (ripple || self.several() || !self.moves_alone(id) && !self.project.grouped(id).is_empty())
                && let Some((ti, ci)) = self.project.find_clip(id)
            {
                let from = self.project.tracks[ti].clips[ci].start;
                let by = to_start - from;
                let up = if ripple { 0 } else { self.lanes_up(&ids, by, to_track as isize - ti as isize) };
                if ripple {
                    if by.abs() > 1e-9 {
                        self.status = if self.project.push(&ids, from, by) { "Everything after it moved along, on all tracks".into() } else { "There is no room for all of them there".into() };
                    }
                } else if by.abs() > 1e-9 || up != 0 {
                    let was = self.project.clone();
                    if !self.project.move_several(&ids, by, up) {
                        self.status = "There is no room for all of them there".into();
                    } else if !self.project.carry(&was, &ids) {
                        self.status = TITLES_STAYED.into();
                    }
                }
            } else if let Some(Drag::Move { id, to_track, to_start, .. }) = self.tl.drag
                && let Some((_, after, along)) = self.drop_behind(id, to_track, to_start)
            {
                self.project = after;
                self.status = if along { "Put behind it: the place it came from is closed" } else { "Put behind it, but the titles above it stayed: they would have been on top of each other" }.into();
            } else if let Some(Drag::Move { id, to_track, to_start, .. }) = self.tl.drag
                && self.project.clip(id).is_some_and(|c| (c.start - to_start).abs() > 1e-9 || self.project.find_clip(id).is_some_and(|(ti, _)| ti != to_track))
                && let was = self.project.clone()
                && if self.project.move_linked(id, to_start, to_track) {
                    let ids = self.project.company(&[id], false);
                    if !self.project.carry(&was, &ids) {
                        self.status = TITLES_STAYED.into();
                    }
                    false
                } else {
                    true
                }
            {
                let between = self.drop_between(id, to_track, to_start);
                self.status = if let Some((_, after, along)) = between {
                    self.project = after;
                    if along { "Put in between: what comes after it made room" } else { "Put in between, but the titles above it stayed: they would have been on top of each other" }.into()
                } else if self.project.tracks.get(to_track).is_some_and(|t| t.locked) {
                    "That track is locked".into()
                } else if self.project.linked(id).is_empty() {
                    "There is no room for it there".into()
                } else {
                    "No room there for this clip and what was recorded with it (right-click › Unlink to move it alone)".into()
                };
            }
            self.tl.drag = None;
            if std::mem::take(&mut self.tl.resume) && self.playhead < self.project.duration() - 0.05 {
                self.toggle_play();
            }
        }
        if resp.clicked()
            && let Some(p) = resp.interact_pointer_pos() {
                if p.y < rect.top() + ruler_h && p.x >= lane_x0 {
                    // a marker's flag, a zoom's bar: go to it; else the time
                    let zoom = self.project.zooms.iter().find(|z| (times_b - 9.0..=times_b).contains(&p.y) && p.x >= t2x(z.time) - 2.0 && p.x <= t2x(z.time) + ((z.ramp as f64 * pps) as f32).max(3.0) + 2.0).map(|z| (z.id, z.time + z.ramp as f64));
                    let marker = pills.iter().find(|(r, _)| r.expand(1.0).contains(p)).map(|(_, t)| *t);
                    if let Some((id, t)) = zoom {
                        self.seek(t);
                        self.selected = None;
                        self.selected_zoom = Some(id);
                        self.left_tab = crate::app::LeftTab::Zoom;
                    } else {
                        self.seek(marker.unwrap_or(self.on_frame(x2t(p.x))));
                    }
                } else if let Some((id, an, _)) = anim_hit(p) {
                    self.selected = Some(id);
                    self.sel_anim = Some(an);
                } else if let Some((_, id, _)) = hit(self, p) {
                    self.click_clip(id, ui.input(|i| i.modifiers));
                    self.sel_anim = None;
                    // (it is under the pointer: no scrolling away from it)
                    self.shown_sel = Some(id);
                    self.selected_zoom = None;
                    self.range = None;
                } else if p.x >= lane_x0 {
                    self.selected = None;
                    self.range = None;
                    self.seek(self.on_frame(x2t(p.x)));
                }
            }
        // a right click is about what it's on
        if resp.secondary_clicked()
            && let Some(p) = resp.interact_pointer_pos()
            // (inside a selected range: about that range)
            && !self.range.is_some_and(|(a, b)| p.x >= t2x(a) && p.x <= t2x(b))
        {
            self.range = None;
            // (on one of several: about all of them)
            let on = hit(self, p).map(|h| h.1);
            match on {
                Some(id) if self.is_selected(id) => {}
                Some(id) => self.click_clip(id, Default::default()),
                None => self.selected = None,
            }
            if self.selected.is_some() {
                self.range = None;
                self.selected_zoom = None;
            }
        }
        if resp.secondary_clicked()
            && let Some(p) = resp.interact_pointer_pos()
        {
            self.tl_menu = track_at(p.y).filter(|_| p.x >= lane_x0).map(|ti| (ti, x2t(p.x)));
        }
        resp.context_menu(|ui| {
            let gap = self.tl_menu.and_then(|(ti, t)| Some((ti, self.project.gap_at(ti, t)?)));
            let mut act: Option<&str> = None;
            let mut item = |ui: &mut egui::Ui, text: &str, key: &str, name: &'static str, on: bool| {
                if ui.add_enabled(on, egui::Button::new(text).shortcut_text(if crate::keymap::action(key).is_some() { crate::keymap::shown(key) } else { crate::system::keys(key) })).clicked() {
                    act = Some(name);
                    ui.close();
                }
            };
            let locked = self.selected.is_some_and(|id| self.project.is_locked(id));
            if self.range.is_some() {
                item(ui, "Cut out and close the gap", "cut", "cut", true);
                item(ui, "Delete, leave a gap", "delete", "delrange", true);
                item(ui, "Silence", "", "silence", true);
                item(ui, "Play", "playsel", "play", true);
                item(ui, "Let go of the selection", "Esc", "norange", true);
            } else if self.selected.is_some() {
                item(ui, "Split at playhead", "split", "split", !locked);
                item(ui, "Cut", "cut", "cut", !locked);
                item(ui, "Copy", "copy", "copy", true);
                item(ui, "Paste at playhead", "paste", "paste", !self.clipboard.is_empty());
                item(ui, "Duplicate", "dup", "dup", true);
                let both = self.selected.and_then(|id| self.project.clip(id)).is_some_and(|c| !c.mute_audio && !c.hide_video && c.media_id().and_then(|m| self.project.media(m)).is_some_and(|m| m.has_audio && m.kind == MediaKind::Video));
                item(ui, "Separate video and audio", "", "separate", !locked && both);
                if self.selected.is_some_and(|id| !self.project.linked(id).is_empty()) {
                    item(ui, "Unlink from its recording", "", "unlink", !locked);
                }
                if self.selected.is_some_and(|id| !self.moves_alone(id) && (!self.project.linked(id).is_empty() || !self.project.grouped(id).is_empty())) {
                    item(ui, "Select only this one", "Alt+click", "alone", true);
                }
                item(ui, "Group", "group", "group", self.several());
                if self.selection().iter().any(|id| self.project.clip(*id).is_some_and(|c| c.group != 0)) {
                    item(ui, "Ungroup", "ungroup", "ungroup", true);
                }
                item(ui, "Select what comes after on this track", "after", "after", true);
                item(ui, "Select what comes after on all tracks", "after-all", "after-all", true);
                ui.separator();
                item(ui, "Delete", "delete", "delete", !locked);
                item(ui, "Delete and close the gap", "rippledel", "rippledel", !locked);
            } else {
                if gap.is_some_and(|(ti, _)| !self.project.tracks[ti].locked) {
                    item(ui, "Close this gap", "", "gap", true);
                    ui.separator();
                }
                item(ui, "Paste at playhead", "paste", "paste", !self.clipboard.is_empty());
                item(ui, "Split everything at playhead", "split", "split", true);
                item(ui, "Select everything", "all", "all", true);
                item(ui, "Select what comes after the playhead", "after-all", "after-all", true);
                item(ui, "Add marker at playhead", "marker", "marker", true);
            }
            let ctx = ui.ctx().clone();
            match act {
                Some("split") => self.split_at_playhead(),
                Some("cut") => self.cut(&ctx),
                Some("copy") => self.copy_selected(&ctx),
                Some("paste") => self.paste(),
                Some("dup") => self.duplicate_selected(),
                Some("group") => self.group_selection(),
                Some("ungroup") => self.ungroup_selection(),
                Some("alone") => {
                    if let Some(id) = self.selected {
                        self.click_clip(id, egui::Modifiers::ALT);
                    }
                }
                Some("all") => self.select_everything(),
                Some("after") => self.select_after(false),
                Some("after-all") => self.select_after(true),
                Some("separate") => self.separate_audio(),
                Some("unlink") => {
                    if let Some(id) = self.selected {
                        self.project.unlink(id);
                        self.status = "It can now be cut and moved on its own".into();
                    }
                }
                Some("delete") => {
                    self.range = None;
                    self.delete_selection();
                }
                Some("rippledel") => self.ripple_delete_selection(),
                Some("delrange") => self.delete_selection(),
                Some("play") => self.play_selection(),
                Some("norange") => self.range = None,
                Some("silence") => {
                    if let Some((a, b)) = self.range {
                        self.project.silence_range(a, b);
                    }
                }
                Some("marker") => self.add_marker(),
                Some("gap") => {
                    if let Some((ti, g)) = gap {
                        self.status = match self.project.close_gap(ti, g) {
                            Some(true) => "Gap closed".into(),
                            Some(false) => "Gap closed, but the titles above it stayed: they would have been on top of each other".into(),
                            None => "Something that belongs with these clips is in the way on another track".into(),
                        };
                    }
                }
                _ => {}
            }
        });
    }

    /// The beginning of the picture nearest to `t`: cuts belong between two
    /// pictures.
    pub fn on_frame(&self, t: f64) -> f64 {
        let fps = self.project.fps.max(1) as f64;
        (t.max(0.0) * fps).round() / fps
    }

    /// A clip that is dropped on others: in between which two? An edge of it
    /// that is on a cut counts most, else what is under the pointer.
    fn drop_between(&self, id: Id, track: usize, start: f64) -> Option<(f64, Project, bool)> {
        let near = 10.0 / self.pps as f64;
        let dur = self.project.clip(id)?.duration;
        let cuts: Vec<f64> = self.project.tracks.get(track)?.clips.iter().filter(|c| c.id != id).flat_map(|c| [c.start, c.end()]).collect();
        let on = |t: f64| cuts.iter().any(|c| (c - t).abs() < near);
        let mut places = [start, start + dur].into_iter().filter(|t| on(*t)).chain([self.tl.at]);
        places.find_map(|t| self.project.fit_between(id, track, t))
    }

    /// A clip that is dropped right at the end of another one on its own
    /// track, and past others: that is changing places, too, so the place
    /// it came from closes. (Elsewhere it goes where it is dropped, and
    /// leaves a gap.)
    fn drop_behind(&self, id: Id, track: usize, start: f64) -> Option<(f64, Project, bool)> {
        let (from, ci) = self.project.find_clip(id)?;
        let t = &self.project.tracks[from];
        let c = &t.clips[ci];
        let near = 10.0 / self.pps as f64;
        let behind = |o: &&Clip| o.id != id && (o.end() - start).abs() < near;
        let past = |o: &Clip| o.id != id && o.start >= c.end() - 0.1 && o.end() <= start + near;
        if from != track || !t.clips.iter().any(past) {
            return None;
        }
        let end = t.clips.iter().find(behind)?.end();
        self.project.fit_between(id, track, end)
    }

    /// Can several clips go so many tracks up (or down) as well? Otherwise
    /// they stay on their own.
    fn lanes_up(&self, ids: &[Id], by: f64, up: isize) -> isize {
        if self.project.room_for(ids, by, up).is_some() { up } else { 0 }
    }

    /// [`Self::snap`], else to a whole frame.
    fn snap_frame(&self, t: f64) -> f64 {
        let s = self.snap(t, &[], 0.0);
        if s == t { self.on_frame(t) } else { s }
    }

    fn snap(&self, t: f64, ignore: &[Id], dur: f64) -> f64 {
        if !self.snapping {
            return t.max(0.0);
        }
        let thr = 8.0 / self.pps as f64;
        let ignore: std::collections::HashSet<Id> = ignore.iter().copied().collect();
        let mut cands = vec![0.0, self.playhead];
        for tr in &self.project.tracks {
            for c in &tr.clips {
                if !ignore.contains(&c.id) {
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
        let t = self.snap(t, &[id], 0.0);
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
                // a start→end animation stays on the content's curve
                cm.set_piece_of(o, ns - o.start, o.duration);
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
                cm.set_piece_of(o, 0.0, cm.duration);
            }
        }
    }

    fn draw_clip(&self, painter: &egui::Painter, c: &Clip, cr: Rect, alpha: f32, muted: bool, hidden: bool) {
        let gone = c.media_id().is_some_and(|m| self.missing.contains(&m));
        let base = if gone { Color32::from_rgb(110, 50, 45) } else { clip_color(&self.project, c) };
        let fill = if hidden { base.linear_multiply(0.4) } else { base }.linear_multiply(alpha);
        // body with a lighter top band (soft gradient look) and a bright edge
        painter.rect_filled(cr, 6.0, fill);
        let band = Rect::from_min_max(cr.min, pos2(cr.right(), cr.top() + (cr.height() * 0.45).min(18.0)));
        painter.rect_filled(band, egui::CornerRadius { nw: 6, ne: 6, sw: 0, se: 0 }, lighten(base, 0.12).linear_multiply(alpha));
        painter.rect_filled(Rect::from_min_size(cr.min, vec2(cr.width(), 1.0)).shrink2(vec2(4.0, 0.0)), 0.0, lighten(base, 0.35).linear_multiply(alpha));
        let inner = painter.with_clip_rect(cr.intersect(painter.clip_rect()));
        // (many tiny ones, zoomed out: nothing in them could be made out)
        if cr.width() < 6.0 && Some(c.id) != self.selected {
            return;
        }
        // the name has a strip of its own at the top, where there is room;
        // picture and waveform begin below it
        const STRIP: f32 = 17.0;
        let strip = cr.height() >= 46.0;
        let body = if strip { Rect::from_min_max(pos2(cr.left(), cr.top() + STRIP), cr.max) } else { cr };
        if strip {
            painter.rect_filled(Rect::from_min_max(cr.min, pos2(cr.right(), cr.top() + STRIP)), egui::CornerRadius { nw: 6, ne: 6, sw: 0, se: 0 }, Color32::from_black_alpha(95));
        }
        let media = c.media_id().and_then(|m| self.project.media(m));
        // thumbnail (how much of the clip's start it takes)
        let mut thumb = 0.0f32;
        let pictures = !c.hide_video && media.is_some_and(|m| m.kind == MediaKind::Video) && self.draw_strip(&inner, c, body, alpha);
        if pictures {
            // (the names and lines over them stay readable)
            inner.rect_filled(body, 0.0, Color32::from_black_alpha(45));
        } else if let (Some(m), false) = (media, c.hide_video)
            && let Some(tex) = self.thumbs.get(&m.id) {
                let h = body.height() - 4.0;
                let sz = tex.resolution_vec2();
                let w = h * sz.x / sz.y.max(1.0);
                // (its middle, when there is less room)
                let part = ((cr.width() - 4.0) / w).min(1.0);
                if w * part > 12.0 {
                    let r = Rect::from_min_size(pos2(cr.left() + 2.0, body.top() + 2.0), vec2(w * part, h));
                    thumb = w * part + 2.0;
                    inner.image(tex.id(), r, Rect::from_min_max(pos2(0.5 - part / 2.0, 0.0), pos2(0.5 + part / 2.0, 1.0)), Color32::WHITE.linear_multiply(alpha));
                }
            }
        // waveform
        if let Some(m) = media
            && m.has_audio && !c.mute_audio
                && let Some(pk) = self.peaks.get(&m.id) {
                    let audio_only = m.kind == MediaKind::Audio || c.hide_video;
                    let wr = if audio_only {
                        body.shrink2(vec2(0.0, 3.0))
                    } else {
                        Rect::from_min_max(pos2(cr.left(), body.center().y + 2.0), pos2(cr.right(), cr.bottom() - 2.0))
                    };
                    let col = if muted { Color32::from_gray(90) } else { Color32::from_rgba_unmultiplied(200, 255, 220, 170) };
                    if pictures && !audio_only {
                        inner.rect_filled(Rect::from_min_max(pos2(cr.left(), body.center().y), cr.max), 0.0, Color32::from_black_alpha(120));
                    }
                    let wave = self.waves.borrow_mut().entry(m.id).or_insert_with(|| Wave::new(pk.clone())).of(pk);
                    let x0 = cr.left().max(painter.clip_rect().left());
                    let x1 = cr.right().min(painter.clip_rect().right());
                    let vol = c.volume.min(2.0);
                    let col = col.linear_multiply(alpha);
                    // (one shape for all of it, two triangles a column)
                    let mut mesh = egui::Mesh::default();
                    let mut x = x0;
                    while x < x1 {
                        let at = |x: f32| (c.src_in + ((x - cr.left()) as f64) / self.pps as f64 * c.speed) * PEAKS_PER_SEC;
                        let (a, b) = (at(x), at(x + 2.0));
                        let v = wave.most(a as usize, (b as usize).max(a as usize + 1)) * vol * if c.envelope.is_empty() { 1.0 } else { c.env_gain(a / PEAKS_PER_SEC).sqrt() };
                        let hh = (v.min(1.0) * wr.height() / 2.0).max(0.5);
                        mesh.add_colored_rect(Rect::from_min_max(pos2(x, wr.center().y - hh), pos2(x + 1.5, wr.center().y + hh)), col);
                        x += 2.0;
                    }
                    inner.add(egui::Shape::mesh(mesh));
                }
        // fades & transitions
        let pps = self.pps;
        if c.fade_in > 0.0 {
            let w = c.fade_in * pps;
            inner.line_segment([body.left_bottom(), pos2(body.left() + w, body.top())], Stroke::new(1.5, Color32::WHITE));
        }
        if c.fade_out > 0.0 {
            let w = c.fade_out * pps;
            inner.line_segment([pos2(body.right() - w, body.top()), body.right_bottom()], Stroke::new(1.5, Color32::WHITE));
        }
        for (tr, left) in [(c.trans_in, true), (c.trans_out, false)] {
            if let Some(tr) = tr {
                let w = (tr.duration * pps).max(8.0).min(body.width() / 2.0);
                let r = if left { Rect::from_min_size(body.min, vec2(w, body.height())) } else { Rect::from_min_size(pos2(body.right() - w, body.top()), vec2(w, body.height())) };
                // the clip comes in (goes out) along the slope
                let (inside, outside) = if left { (r.right(), r.left()) } else { (r.left(), r.right()) };
                inner.rect_filled(r, 0.0, Color32::from_black_alpha(90));
                inner.add(egui::Shape::convex_polygon(vec![pos2(outside, r.bottom()), pos2(inside, r.top()), pos2(inside, r.bottom())], Color32::from_white_alpha(70), Stroke::NONE));
                inner.line_segment([pos2(outside, r.bottom()), pos2(inside, r.top())], Stroke::new(1.0, Color32::from_white_alpha(170)));
                inner.line_segment([pos2(inside, r.top()), pos2(inside, r.bottom())], Stroke::new(1.0, Color32::from_white_alpha(170)));
                let g = inner.layout_no_wrap(tr.kind.label().to_string(), egui::FontId::proportional(10.0), Color32::WHITE);
                if g.size().x + 8.0 < w && body.height() > 34.0 {
                    let x = if left { r.right() - g.size().x - 4.0 } else { r.left() + 4.0 };
                    inner.galley(pos2(x, r.bottom() - g.size().y - 3.0), g, Color32::WHITE);
                }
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
        let label = if gone { format!("⚠ missing: {label}") } else { label };
        let label = if (c.speed - 1.0).abs() > 1e-3 { format!("{label}  ×{:.2}", c.speed) } else { label };
        let galley = inner.layout_no_wrap(label, egui::FontId::proportional(11.5), Color32::WHITE.linear_multiply(alpha.max(0.6)));
        // (beside the transition, when there is room)
        let intro = c.trans_in.map(|tr| (tr.duration * pps).max(8.0)).filter(|w| w + galley.size().x + 14.0 < cr.width()).unwrap_or(0.0);
        // (and beside the thumbnail, on a low track)
        let after = if strip { 0.0 } else { intro.max(if thumb + galley.size().x + 18.0 < cr.width() { thumb } else { 0.0 }) };
        let lp = pos2((cr.left() + after).max(inner.clip_rect().left()) + 8.0, cr.top() + if strip { 1.5 } else { 2.5 });
        let pill = Rect::from_min_size(lp - vec2(4.0, 1.0), galley.size() + vec2(8.0, 2.0));
        if !strip {
            // (nothing shines through it: a fade's line, a waveform)
            let dark = |v: u8| (v as f32 * 0.3) as u8;
            inner.rect_filled(pill, 4.0, Color32::from_rgb(dark(base.r()), dark(base.g()), dark(base.b())).linear_multiply(alpha));
        }
        inner.galley(lp, galley, Color32::WHITE);
        // behavior badge
        if let Some(b) = &c.behavior {
            let g = inner.layout_no_wrap(format!("✦ {}", b.name.label()), egui::FontId::proportional(10.0), Color32::WHITE);
            // (on a low track there is no room under the name: beside it)
            let low = cr.bottom() - g.size().y - 5.0 < pill.bottom();
            let bp = if low { pos2(pill.right() + 8.0, cr.top() + 4.0) } else { pos2(cr.left().max(inner.clip_rect().left()) + 7.0, cr.bottom() - g.size().y - 4.0) };
            inner.rect_filled(Rect::from_min_size(bp - vec2(3.0, 1.0), g.size() + vec2(6.0, 2.0)), 4.0, Color32::from_rgba_unmultiplied(120, 70, 200, 200));
            inner.galley(bp, g, Color32::WHITE);
        }
        // a line of its own colour under every clip of a group
        if c.group != 0 {
            let col = egui::ecolor::Hsva::new((c.group as f32 * 0.381_966) % 1.0, 0.55, 1.0, 1.0);
            let line = Rect::from_min_max(pos2(cr.left() + 3.0, cr.bottom() - 4.0), pos2(cr.right() - 3.0, cr.bottom() - 1.0));
            inner.rect_filled(line, 1.5, Color32::from(col));
            let g = inner.layout_no_wrap("Group".into(), egui::FontId::proportional(9.5), Color32::BLACK);
            let r = Rect::from_min_size(pos2(cr.right() - g.size().x - 12.0, cr.top() + 2.0), g.size() + vec2(8.0, 2.0));
            if cr.width() > 110.0 {
                inner.rect_filled(r, 4.0, Color32::from(col));
                inner.galley(r.min + vec2(4.0, 1.0), g, Color32::BLACK);
            }
        }
        // animation arrows
        for an in &c.anims {
            let x0 = cr.left() + an.start as f32 * pps;
            let x1 = (x0 + an.duration as f32 * pps).max(x0 + 6.0);
            let y = arrow_y(cr);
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
        } else if self.is_selected(c.id) {
            painter.rect_stroke(cr, 6.0, Stroke::new(2.0, ACCENT), StrokeKind::Inside);
        } else {
            painter.rect_stroke(cr, 6.0, Stroke::new(1.0, Color32::from_black_alpha(140)), StrokeKind::Inside);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waveforms_are_right_at_every_scale() {
        let v: Vec<f32> = (0..5003u32).map(|i| (i.wrapping_mul(2654435761) >> 8) as f32 / (1 << 24) as f32).collect();
        let w = Wave::new(std::sync::Arc::new(v.clone()));
        for a in [0usize, 1, 3, 4, 17, 1000, 4990, 5002, 5003, 9000] {
            for n in [0usize, 1, 2, 9, 16, 63, 64, 1000, 6000] {
                let plain = v.get(a.min(v.len())..(a + n).min(v.len()).max(a.min(v.len()))).unwrap().iter().copied().fold(0.0, f32::max);
                assert_eq!(w.most(a, a + n), plain, "{a} + {n}");
            }
        }
    }
}
