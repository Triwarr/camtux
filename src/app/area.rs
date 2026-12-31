//! Choosing the part of the desktop that is recorded: on a small picture in
//! the recording window, or on the screens themselves.

use super::*;
use egui::{Pos2, Rect, Sense, Vec2, pos2, vec2};

/// Left, top, width, height in the desktop's own units.
pub(super) type Part = (i32, i32, u32, u32);

/// What a drag does: it draws a new frame, moves the one there is, or pulls
/// at some of its sides (left/right, top/bottom: -1, 0, 1).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hold {
    New,
    Move,
    Side(i8, i8),
}

/// The least there is to record.
const LEAST: i32 = 16;

/// Where the frame is when the pointer went from `from` to `to`. It stays in
/// `all`, and has an even size (videos need that).
fn dragged(hold: Hold, (x, y, w, h): Part, from: (i32, i32), to: (i32, i32), all: Part) -> Part {
    let (ax, ay, aw, ah) = (all.0, all.1, all.2 as i32, all.3 as i32);
    let keep = |v: i32, lo: i32, hi: i32| v.max(lo).min(hi.max(lo));
    let to = (keep(to.0, ax, ax + aw), keep(to.1, ay, ay + ah));
    let from = (keep(from.0, ax, ax + aw), keep(from.1, ay, ay + ah));
    let (w, h) = (w as i32, h as i32);
    // one direction: the side at `a`, the one at `b`, which of them moves
    let pull = |a: i32, b: i32, side: i8, d: i32, lo: i32, hi: i32| match side {
        -1 => {
            let n = ((b - keep(a + d, lo, b - LEAST)) & !1).max(LEAST);
            (b - n, n)
        }
        1 => (a, ((keep(b + d, a + LEAST, hi) - a) & !1).max(LEAST)),
        _ => (a, b - a),
    };
    let (d, e) = (to.0 - from.0, to.1 - from.1);
    let (x, y, w, h) = match hold {
        Hold::Move => (keep(x + d, ax, ax + aw - w), keep(y + e, ay, ay + ah - h), w, h),
        Hold::New => {
            let one = |a: i32, b: i32, lo: i32, hi: i32| {
                let n = ((a - b).abs() & !1).max(LEAST);
                (keep(if b < a { a - n } else { a }, lo, hi - n), n)
            };
            let ((x, w), (y, h)) = (one(from.0, to.0, ax, ax + aw), one(from.1, to.1, ay, ay + ah));
            (x, y, w, h)
        }
        Hold::Side(sx, sy) => {
            let ((x, w), (y, h)) = (pull(x, x + w, sx, d, ax, ax + aw), pull(y, y + h, sy, e, ay, ay + ah));
            (x, y, w, h)
        }
    };
    (x, y, w as u32, h as u32)
}

/// The same middle, another size, still in `all`.
fn sized((x, y, w, h): Part, (nw, nh): (u32, u32), all: Part) -> Part {
    let (nw, nh) = ((nw.min(all.2) & !1).max(16), (nh.min(all.3) & !1).max(16));
    let at = |a: i32, was: u32, new: u32, lo: i32, room: u32| (a + (was as i32 - new as i32) / 2).max(lo).min((lo + room as i32 - new as i32).max(lo));
    (at(x, w, nw, all.0, all.2), at(y, h, nh, all.1, all.3), nw, nh)
}

/// The area as it can be recorded on a Mac: all of it on the screen that has
/// most of it.
#[cfg(any(test, target_os = "macos"))]
pub(super) fn on_one_screen(p: Part, screens: &[Part]) -> Part {
    let shared = |s: &&Part| {
        let over = |a: i32, al: u32, b: i32, bl: u32| ((a + al as i32).min(b + bl as i32) - a.max(b)).max(0) as i64;
        over(p.0, p.2, s.0, s.2) * over(p.1, p.3, s.1, s.3)
    };
    let Some(s) = screens.iter().max_by_key(shared) else { return p };
    let (w, h) = (p.2.min(s.2) & !1, p.3.min(s.3) & !1);
    (p.0.clamp(s.0, s.0 + (s.2 - w) as i32), p.1.clamp(s.1, s.1 + (s.3 - h) as i32), w, h)
}

/// What is said about an area that became another one.
#[cfg(any(test, target_os = "macos"))]
fn told(was: Part, is: Part) -> &'static str {
    if (was.0, was.1, was.2 & !1, was.3 & !1) == is {
        "The area is one pixel smaller now: a video needs an even width and height."
    } else {
        "A Mac records one screen: the area was moved onto one."
    }
}

/// What is under the pointer at `p`, for a frame that is seen at `f`.
fn hold_at(f: Rect, p: Pos2) -> Hold {
    let near = (f.width().min(f.height()) / 3.0).clamp(4.0, 9.0);
    if !f.expand(near).contains(p) {
        return Hold::New;
    }
    let side = |v: f32, lo: f32, hi: f32| if (v - lo).abs() <= near { -1 } else if (v - hi).abs() <= near { 1 } else { 0 };
    match (side(p.x, f.left(), f.right()), side(p.y, f.top(), f.bottom())) {
        (0, 0) => Hold::Move,
        (x, y) => Hold::Side(x, y),
    }
}

/// A picture of `shown` in `r`, with the frame on it that can be drawn,
/// moved and pulled at. It can go anywhere in `all`.
fn frame_on(ui: &mut egui::Ui, id: egui::Id, r: Rect, tex: &egui::TextureHandle, shown: Part, all: Part, part: &mut Part) {
    let k = vec2(r.width() / shown.2.max(1) as f32, r.height() / shown.3.max(1) as f32);
    let resp = ui.interact(r, id, Sense::click_and_drag());
    let at = |p: Pos2| ((shown.0 as f32 + (p.x - r.left()) / k.x).round() as i32, (shown.1 as f32 + (p.y - r.top()) / k.y).round() as i32);
    let seen = |p: &Part| Rect::from_min_size(r.min + vec2((p.0 - shown.0) as f32 * k.x, (p.1 - shown.1) as f32 * k.y), vec2(p.2 as f32 * k.x, p.3 as f32 * k.y));
    if resp.drag_started()
        && let Some(p) = ui.input(|i| i.pointer.press_origin())
    {
        ui.data_mut(|d| d.insert_temp(id, (hold_at(seen(part), p), *part, at(p))));
    }
    if resp.dragged()
        && let Some(p) = resp.interact_pointer_pos()
        && let Some((hold, was, from)) = ui.data(|d| d.get_temp::<(Hold, Part, (i32, i32))>(id))
    {
        // (one that is drawn stays on the screen it was begun on)
        *part = dragged(hold, was, from, at(p), if hold == Hold::New { shown } else { all });
    }
    let hold = if resp.dragged() { ui.data(|d| d.get_temp::<(Hold, Part, (i32, i32))>(id)).map(|h| h.0) } else { resp.hover_pos().map(|p| hold_at(seen(part), p)) };
    if let Some(h) = hold {
        use egui::CursorIcon as C;
        ui.ctx().set_cursor_icon(match h {
            Hold::New => C::Crosshair,
            Hold::Move => if resp.dragged() { C::Grabbing } else { C::Grab },
            Hold::Side(0, _) => C::ResizeVertical,
            Hold::Side(_, 0) => C::ResizeHorizontal,
            Hold::Side(a, b) if a == b => C::ResizeNwSe,
            _ => C::ResizeNeSw,
        });
    }
    let p = ui.painter_at(r);
    p.image(tex.id(), r, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::from_gray(130));
    let f = seen(part);
    let s = f.intersect(r);
    if s.is_positive() {
        let uv = |p: Pos2| pos2((p.x - r.left()) / r.width(), (p.y - r.top()) / r.height());
        p.image(tex.id(), s, Rect::from_min_max(uv(s.min), uv(s.max)), Color32::WHITE);
    }
    p.rect_stroke(f, 0.0, egui::Stroke::new(1.5, REC_RED), egui::StrokeKind::Outside);
    if f.width() > 40.0 && f.height() > 30.0 {
        for (x, y) in [(0.0, 0.0), (0.5, 0.0), (1.0, 0.0), (0.0, 0.5), (1.0, 0.5), (0.0, 1.0), (0.5, 1.0), (1.0, 1.0)] {
            p.rect_filled(Rect::from_center_size(f.min + vec2(f.width() * x, f.height() * y), Vec2::splat(6.0)), 1.0, REC_RED);
        }
    }
}

/// Pictures of the desktop: a small one of all of it, and (when asked for)
/// one of each screen as large as it is.
pub(super) type Pictures = (record::DesktopPicture, Vec<record::DesktopPicture>);

/// Choosing on the screens themselves.
pub(super) struct Pick {
    screens: Vec<(egui::TextureHandle, Part)>,
    part: Part,
    since: std::time::Instant,
    /// How often it has been drawn, and whether it has had the keyboard.
    drawn: u32,
    keys: bool,
}

fn texture(ctx: &egui::Context, name: String, p: record::DesktopPicture) -> (egui::TextureHandle, Part) {
    let (w, h, rgba, desk) = p;
    (ctx.load_texture(name, egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba), egui::TextureOptions::LINEAR), desk)
}

/// Everything the screens show together.
fn whole(screens: impl Iterator<Item = Part> + Clone) -> Part {
    let (x0, y0) = (screens.clone().map(|s| s.0).min().unwrap_or(0), screens.clone().map(|s| s.1).min().unwrap_or(0));
    let (x1, y1) = (screens.clone().map(|s| s.0 + s.2 as i32).max().unwrap_or(1280), screens.map(|s| s.1 + s.3 as i32).max().unwrap_or(720));
    (x0, y0, (x1 - x0).max(16) as u32, (y1 - y0).max(16) as u32)
}

const SIZES: [(u32, u32, &str); 5] = [(1280, 720, "1280 × 720"), (1920, 1080, "1920 × 1080"), (2560, 1440, "2560 × 1440"), (1080, 1920, "1080 × 1920 (upright)"), (1080, 1080, "1080 × 1080 (square)")];

impl App {
    /// Take pictures of the desktop while CamTux is out of the way. `full`:
    /// also of each screen, to choose on.
    fn take_pictures(&mut self, ctx: &egui::Context, full: bool) {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        std::thread::spawn(move || {
            // (until the window is out of the picture)
            std::thread::sleep(std::time::Duration::from_millis(if cfg!(target_os = "macos") { 1000 } else if cfg!(windows) { 350 } else { 600 }));
            let t = std::time::Instant::now();
            let r = record::picture_of_desktop().and_then(|small| Ok((small, if full { record::pictures_of_screens()? } else { vec![] })));
            crate::log::note(format!("pictures of the screens to choose an area on: {:.2} s", t.elapsed().as_secs_f64()));
            let _ = tx.send(r);
            ctx.request_repaint();
        });
        self.area_rx = Some(rx);
    }

    /// A Mac records one screen: an area that lies on two is moved onto one.
    #[cfg(target_os = "macos")]
    pub(super) fn area_on_one_screen(&mut self) {
        if let record::Region::Area(x, y, w, h) = self.rec_settings.region {
            let screens: Vec<Part> = crate::system::screens().iter().map(|s| s.area).collect();
            let fits = on_one_screen((x, y, w, h), &screens);
            if fits != (x, y, w, h) {
                self.rec_settings.region = record::Region::Area(fits.0, fits.1, fits.2, fits.3);
                self.status = told((x, y, w, h), fits).into();
            }
        }
    }

    /// A check that is made of every CamTux before it is released: choosing an
    /// area on the screen works on this system. `CAMTUX_TRY_AREA` is the file
    /// that says so. (Only together with `CAMTUX_REC_TEST`.)
    pub(super) fn try_area(&mut self, ctx: &egui::Context) {
        static FILE: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
        let Some(f) = FILE.get_or_init(|| std::env::var_os("CAMTUX_REC_TEST").and(std::env::var_os("CAMTUX_TRY_AREA")).map(Into::into)) else { return };
        ctx.request_repaint_after(std::time::Duration::from_millis(50));
        let step = std::fs::read_to_string(f).unwrap_or_default();
        let say = |s: &str| std::fs::write(f, s).unwrap_or_default();
        match (step.as_str(), &self.area_pick) {
            ("", None) => {
                say("asked");
                self.rec_settings.region = record::Region::Area(100, 100, 400, 300);
                self.take_pictures(ctx, true);
            }
            ("asked", Some(p)) if p.drawn > 40 && p.since.elapsed().as_secs() >= 3 => say(if p.keys { "shown" } else { "shown without the keyboard" }),
            // (time for a picture of the screen)
            // (Esc was pressed there)
            ("shown", None) => {
                self.restore_window = true;
                say("closed");
            }
            ("shown" | "shown without the keyboard", Some(p)) if p.since.elapsed().as_secs() >= 60 => {
                self.area_pick = None;
                self.restore_window = true;
                say("closed by itself");
            }
            ("asked", None) if self.area_rx.is_none() && self.error.is_some() => say("refused"),
            _ => {}
        }
    }

    pub(super) fn pictures_came(&mut self, ctx: &egui::Context, r: Result<Pictures, String>) {
        match r {
            Ok((small, full)) => {
                self.area_shot = Some(texture(ctx, "desktop".into(), small));
                if !full.is_empty()
                    && let record::Region::Area(x, y, w, h) = self.rec_settings.region
                {
                    let screens = full.into_iter().enumerate().map(|(i, p)| texture(ctx, format!("screen {i}"), p)).collect();
                    crate::log::was_refused();
                    self.area_pick = Some(Pick { screens, part: (x, y, w, h), since: std::time::Instant::now(), drawn: 0, keys: false });
                }
            }
            Err(e) => self.status = e,
        }
    }

    /// The numbers of the area, and the ways to choose it.
    pub(super) fn area_ui(&mut self, ui: &mut egui::Ui) {
        let record::Region::Area(x, y, w, h) = self.rec_settings.region else { return };
        let mut part = (x, y, w, h);
        let all = self.area_shot.as_ref().map(|s| s.1).unwrap_or_else(|| whole(self.screens.iter().map(|s| s.area)));
        ui.horizontal(|ui| {
            ui.add(theme::num(&mut part.0).prefix("x "));
            ui.add(theme::num(&mut part.1).prefix("y "));
            ui.add(theme::num(&mut part.2).prefix("w ").range(16..=8000));
            ui.add(theme::num(&mut part.3).prefix("h ").range(16..=8000));
        });
        let mut take = None;
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("area-size").width(70.0).selected_text("Size").show_ui(ui, |ui| {
                for (w, h, name) in SIZES {
                    if ui.add_enabled(w <= all.2 && h <= all.3, egui::Button::selectable((part.2, part.3) == (w, h), name)).clicked() {
                        part = sized(part, (w, h), all);
                    }
                }
            });
            if self.area_rx.is_some() {
                ui.label(RichText::new("Taking a picture of the screen…").weak());
                return;
            }
            if ui.button("Choose on the screen…").on_hover_text("Draw and move the frame on your screen itself, in its real size").clicked() {
                take = Some(true);
            }
            if ui.button(if self.area_shot.is_some() { "⟳" } else { "Small picture" }).on_hover_text("A small picture of the screen, here. CamTux steps aside for a moment to take it.").clicked() {
                take = Some(false);
            }
        });
        if let Some((tex, desk)) = self.area_shot.clone() {
            let k = (420.0 / desk.2.max(1) as f32).min((ui.ctx().content_rect().height() * 0.27).min((ui.ctx().content_rect().height() - 600.0).max(70.0)) / desk.3.max(1) as f32);
            let (r, _) = ui.allocate_exact_size(vec2(desk.2 as f32 * k, desk.3 as f32 * k), Sense::hover());
            frame_on(ui, egui::Id::unique("area-small"), r, &tex, desk, desk, &mut part);
            ui.label(RichText::new("Drag the frame to move it, its edges for another size. Drag beside it to draw a new one.").small().weak());
        }
        self.rec_settings.region = record::Region::Area(part.0, part.1, part.2, part.3);
        if let Some(full) = take {
            let ctx = ui.ctx().clone();
            self.take_pictures(&ctx, full);
        }
    }

    /// The windows that cover the screens while an area is chosen on them.
    pub(super) fn area_windows(&mut self, ctx: &egui::Context) {
        let Some(mut pick) = self.area_pick.take() else { return };
        let all = whole(pick.screens.iter().map(|s| s.1));
        let mut end = None;
        let n = pick.screens.len();
        for i in 0..n {
            let b = egui::ViewportBuilder::default().with_title("CamTux: choose the area to record").with_app_id("camtux").with_decorations(false).with_taskbar(false);
            // (Windows gives a window that fills the screen and is made to be
            // always on top nothing to draw on; afterwards it may be)
            let b = if cfg!(windows) { b } else { b.with_always_on_top() };
            let (sx, sy, sw, sh) = pick.screens[i].1;
            // (a Mac would make a desktop of its own of a window that fills
            // the screen, and slide there)
            // (elsewhere the place is only for desktops that don't fill it)
            let ppp = if cfg!(target_os = "macos") { 1.0 } else { ctx.pixels_per_point() };
            let b = b.with_position([sx as f32 / ppp, sy as f32 / ppp]).with_inner_size([sw as f32 / ppp, sh as f32 / ppp]);
            let b = if cfg!(target_os = "macos") { b } else { b.with_monitor(i) };
            ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(("area", i)), b, |ui, _| {
                // (until it has them: Windows gives the keyboard to whom it likes)
                if cfg!(windows) && pick.drawn > 0 && pick.since.elapsed().as_millis() < 1500 && (pick.drawn == 1 || !ui.input(|i| i.focused)) {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                pick.keys |= ui.input(|i| i.focused);
                // which screen this is: systems count them each in their own way
                let ppp = ui.ctx().pixels_per_point();
                let at = ui.input(|i| i.viewport().outer_rect).map(|r| r.min.to_vec2() * if cfg!(target_os = "macos") { 1.0 } else { ppp });
                let me = at.and_then(|at| (0..n).min_by_key(|k| ((pick.screens[*k].1.0 as f32 - at.x).abs() + (pick.screens[*k].1.1 as f32 - at.y).abs()) as i64)).unwrap_or(i);
                let (tex, shown) = pick.screens[me].clone();
                let r = ui.ctx().content_rect();
                egui::Area::new(egui::Id::unique(("area-on", i))).order(egui::Order::Background).fixed_pos(r.min).show(ui.ctx(), |ui| {
                    ui.allocate_rect(r, Sense::hover());
                    frame_on(ui, egui::Id::unique(("area-frame", i)), r, &tex, shown, all, &mut pick.part);
                });
                egui::Area::new(egui::Id::unique(("area-bar", i))).order(egui::Order::Foreground).anchor(egui::Align2::CENTER_BOTTOM, [0.0, -40.0]).show(ui.ctx(), |ui| {
                    egui::Frame::popup(ui.style()).inner_margin(12.0).show(ui, |ui| {
                        ui.set_max_width(640.0);
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("{} × {}", pick.part.2, pick.part.3)).strong().size(16.0));
                            ui.separator();
                            for (w, h, name) in SIZES.into_iter().take(3).filter(|s| s.0 <= shown.2 && s.1 <= shown.3) {
                                if ui.selectable_label((pick.part.2, pick.part.3) == (w, h), name).clicked() {
                                    pick.part = sized(pick.part, (w, h), shown);
                                }
                            }
                            if ui.selectable_label(pick.part == shown, "Whole screen").clicked() {
                                pick.part = (shown.0, shown.1, shown.2 & !1, shown.3 & !1);
                            }
                            ui.separator();
                            if ui.add(theme::primary("Use this area")).on_hover_text("Enter").clicked() {
                                end = Some(true);
                            }
                            if ui.button("Cancel").on_hover_text("Esc").clicked() {
                                end = Some(false);
                            }
                        });
                        ui.label(RichText::new("Drag the frame to move it, its edges for another size. Drag beside it to draw a new one.").small().weak());
                    });
                });
                ui.input(|i| {
                    if i.key_pressed(egui::Key::Enter) {
                        end = Some(true);
                    } else if i.key_pressed(egui::Key::Escape) || i.viewport().close_requested() {
                        end = Some(false);
                    }
                });
            });
        }
        pick.drawn = pick.drawn.saturating_add(1);
        // the graphics driver didn't want to: the small picture always works
        if end.is_none() && pick.since.elapsed().as_secs() < 5 && crate::log::was_refused() {
            end = Some(false);
            self.error = Some("The area can't be chosen on the screen itself on this computer: its graphics driver refused. You can draw it on the small picture in the recording window, or type the numbers there.".into());
            self.rec_dialog = true;
        }
        match end {
            Some(true) => {
                self.rec_settings.region = record::Region::Area(pick.part.0, pick.part.1, pick.part.2, pick.part.3);
                #[cfg(target_os = "macos")]
                self.area_on_one_screen();
            }
            Some(false) => {}
            None => {
                self.area_pick = Some(pick);
                return;
            }
        }
        self.restore_window = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Part = (0, 0, 3840, 2160);

    #[test]
    fn a_frame_is_moved_with_its_size() {
        let f = (100, 100, 1920, 1080);
        assert_eq!(dragged(Hold::Move, f, (500, 500), (700, 450), ALL), (300, 50, 1920, 1080));
        // it stops at the edges, however far the pointer goes
        assert_eq!(dragged(Hold::Move, f, (500, 500), (9000, 9000), ALL), (1920, 1080, 1920, 1080));
        assert_eq!(dragged(Hold::Move, f, (500, 500), (-9000, -9000), ALL), (0, 0, 1920, 1080));
        // a second screen to the left has negative places
        assert_eq!(dragged(Hold::Move, f, (500, 500), (-1000, 500), (-1920, 0, 5760, 2160)), (-1400, 100, 1920, 1080));
        // one that is larger than everything stays at the corner
        assert_eq!(dragged(Hold::Move, (0, 0, 5000, 3000), (10, 10), (300, 300), ALL), (0, 0, 5000, 3000));
    }

    #[test]
    fn an_area_that_became_another_one_says_why() {
        let screens = [(0, 0, 1920, 1080), (1920, 0, 1920, 1080)];
        for (was, word) in [((100, 100, 801, 601), "even"), ((1800, 100, 800, 600), "moved"), ((1800, 100, 801, 601), "moved")] {
            let is = on_one_screen(was, &screens);
            assert!(is != was && told(was, is).contains(word), "{was:?} {is:?}");
        }
    }

    #[test]
    fn a_frame_is_drawn_and_pulled_at() {
        assert_eq!(dragged(Hold::New, (0, 0, 20, 20), (100, 200), (501, 403), ALL), (100, 200, 400, 202));
        assert_eq!(dragged(Hold::New, (0, 0, 20, 20), (501, 403), (100, 200), ALL), (101, 201, 400, 202));
        // hardly moved: still something to record, on the screen
        assert_eq!(dragged(Hold::New, (0, 0, 20, 20), (3839, 5), (3840, 6), ALL), (3824, 5, 16, 16));
        let f = (100, 100, 400, 300);
        assert_eq!(dragged(Hold::Side(1, 0), f, (500, 200), (601, 900), ALL), (100, 100, 500, 300));
        assert_eq!(dragged(Hold::Side(-1, -1), f, (100, 100), (50, 40), ALL), (50, 40, 450, 360));
        // pulled past the other side, and past the edge of the screen
        assert_eq!(dragged(Hold::Side(-1, 0), f, (100, 200), (900, 200), ALL), (484, 100, 16, 300));
        assert_eq!(dragged(Hold::Side(1, 1), f, (500, 400), (9000, 9000), ALL), (100, 100, 3740, 2060));
        assert_eq!(sized((100, 100, 400, 300), (1920, 1080), ALL), (0, 0, 1920, 1080));
        assert_eq!(sized((3000, 1500, 400, 300), (1920, 1080), ALL), (1920, 1080, 1920, 1080));
        assert_eq!(sized((0, 0, 400, 300), (1920, 1080), (0, 0, 1366, 768)), (0, 0, 1366, 768));
    }

    #[test]
    fn the_pointer_says_what_a_drag_does() {
        let f = Rect::from_min_size(pos2(100.0, 100.0), vec2(200.0, 100.0));
        assert_eq!(hold_at(f, pos2(200.0, 150.0)), Hold::Move);
        assert_eq!(hold_at(f, pos2(50.0, 150.0)), Hold::New);
        assert_eq!(hold_at(f, pos2(103.0, 98.0)), Hold::Side(-1, -1));
        assert_eq!(hold_at(f, pos2(300.0, 150.0)), Hold::Side(1, 0));
        // a tiny frame can still be moved
        assert_eq!(hold_at(Rect::from_min_size(pos2(0.0, 0.0), vec2(14.0, 14.0)), pos2(7.0, 7.0)), Hold::Move);
    }

    #[test]
    fn an_area_fits_on_one_screen() {
        let screens = [(0, 0, 1512, 982), (1512, 0, 1920, 1080)];
        assert_eq!(on_one_screen((100, 50, 640, 360), &screens), (100, 50, 640, 360));
        assert_eq!(on_one_screen((1400, 100, 800, 400), &screens), (1512, 100, 800, 400));
        assert_eq!(on_one_screen((-50, 900, 3000, 400), &screens), (1512, 680, 1920, 400));
        assert_eq!(on_one_screen((5, 5, 20, 20), &[]), (5, 5, 20, 20));
    }
}
