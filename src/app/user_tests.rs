//! The window as somebody uses it: the mouse and the keyboard, and what is on the
//! screen afterwards.

use super::*;
use eframe::App as _;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, pos2};

struct User {
    a: App,
    ctx: egui::Context,
    t: f64,
    at: Pos2,
    mods: Modifiers,
    /// Every text on the screen, and where.
    seen: Vec<(String, egui::Rect)>,
    size: egui::Vec2,
    tessellate: bool,
    triangles: usize,
    _g: std::sync::MutexGuard<'static, ()>,
}

const NONE: Modifiers = Modifiers::NONE;
const CTRL: Modifiers = Modifiers { ctrl: !cfg!(target_os = "macos"), mac_cmd: cfg!(target_os = "macos"), command: true, ..Modifiers::NONE };
const SHIFT: Modifiers = Modifiers { shift: true, ..Modifiers::NONE };

impl User {
    fn new() -> Self {
        let g = APP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let state = std::env::temp_dir().join(format!("camtux-user-test-{}", std::process::id()));
        crate::extras::STATE_OVERRIDE.with(|s| *s.borrow_mut() = Some(state));
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut a = App::new(&cc, vec![]);
        (a.recover, a.recover_lock) = (None, None);
        a.project.add_track();
        let mut u = User { a, ctx, t: 0.0, at: pos2(5.0, 5.0), mods: NONE, seen: vec![], size: egui::vec2(1440.0, 900.0), tessellate: false, triangles: 0, _g: g };
        u.wait(4);
        u
    }
    fn step(&mut self, mut events: Vec<Event>) {
        self.t += 1.0 / 60.0;
        events.insert(0, Event::ModifiersChanged(self.mods));
        let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, self.size)), time: Some(self.t), events, focused: true, ..Default::default() };
        let mut f = eframe::Frame::_new_kittest();
        let mut o = self.ctx.run_ui(input, |ui| {
            let c = ui.ctx().clone();
            self.a.logic(&c, &mut f);
            self.a.ui(ui, &mut f);
        });
        o.textures_delta.clear();
        if self.tessellate {
            self.triangles = self.ctx.tessellate(o.shapes.clone(), 1.0).iter().map(|p| if let egui::epaint::Primitive::Mesh(m) = &p.primitive { m.indices.len() / 3 } else { 0 }).sum();
        }
        self.seen.clear();
        fn walk(s: &egui::Shape, clip: egui::Rect, out: &mut Vec<(String, egui::Rect)>) {
            match s {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
                egui::Shape::Text(t) => {
                    let r = t.visual_bounding_rect();
                    if clip.intersects(r) {
                        out.push((t.galley.text().to_string(), r));
                    }
                }
                _ => {}
            }
        }
        for s in &o.shapes {
            walk(&s.shape, s.clip_rect, &mut self.seen);
        }
    }
    fn wait(&mut self, frames: usize) {
        for _ in 0..frames {
            self.step(vec![]);
        }
    }
    fn mv(&mut self, p: Pos2) {
        self.at = p;
        self.step(vec![Event::PointerMoved(p)]);
    }
    fn button(&mut self, b: PointerButton, pressed: bool) {
        self.step(vec![Event::PointerButton { pos: self.at, button: b, pressed, modifiers: self.mods }]);
    }
    fn click(&mut self, p: Pos2) {
        self.mv(p);
        self.button(PointerButton::Primary, true);
        self.button(PointerButton::Primary, false);
        self.t += 0.6; // (not a double click with the next one)
        self.wait(2);
    }
    fn drag_with(&mut self, b: PointerButton, from: Pos2, to: Pos2) {
        self.grab(b, from, to);
        self.button(b, false);
        self.t += 0.6;
        self.wait(2);
    }
    fn grab(&mut self, b: PointerButton, from: Pos2, to: Pos2) {
        self.mv(from);
        self.button(b, true);
        for i in 1..=6 {
            self.mv(from + (to - from) * (i as f32 / 6.0));
        }
    }
    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.drag_with(PointerButton::Primary, from, to);
    }
    fn key(&mut self, key: Key, m: Modifiers) {
        self.mods = m;
        for pressed in [true, false] {
            self.step(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: m }]);
        }
        self.mods = NONE;
        self.wait(2);
    }
    fn type_text(&mut self, s: &str) {
        for c in s.chars() {
            self.step(vec![Event::Text(c.to_string())]);
        }
    }
    /// Where a text stands on the screen.
    #[track_caller]
    fn find(&self, s: &str) -> Pos2 {
        self.seen.iter().find(|x| x.0 == s).unwrap_or_else(|| panic!("no {s:?} on the screen: {:?}", self.seen.iter().map(|s| &s.0).collect::<Vec<_>>())).1.center()
    }
    /// What stands to the right of a label.
    #[track_caller]
    fn beside(&self, s: &str) -> Pos2 {
        let l = self.seen.iter().find(|x| x.0 == s).unwrap_or_else(|| panic!("no {s:?}")).1;
        self.seen.iter().filter(|x| x.1.left() > l.right() && (x.1.center().y - l.center().y).abs() < 8.0).min_by(|a, b| a.1.left().total_cmp(&b.1.left())).unwrap().1.center()
    }
    /// The one that is furthest down (a tile, not the search box above).
    fn lowest(&self, s: &str) -> egui::Rect {
        self.seen.iter().filter(|x| x.0 == s).max_by(|a, b| a.1.top().total_cmp(&b.1.top())).unwrap_or_else(|| panic!("no {s:?} on the screen: {:?}", self.seen.iter().map(|s| &s.0).collect::<Vec<_>>())).1
    }
    fn sees(&self, s: &str) -> bool {
        self.seen.iter().any(|x| x.0.contains(s))
    }
    fn text(&mut self, text: &str, track: usize, start: f64, dur: f64) -> Id {
        let mut c = self.a.project.make_clip(ClipContent::Text(TextAnn { text: text.into(), ..Default::default() }), start, dur);
        let id = c.id;
        c.start = start;
        self.a.project.tracks[track].clips.push(c);
        self.wait(1);
        // (that is not one of the user's edits)
        self.a.history.clear();
        self.a.saved = self.a.project.clone();
        self.wait(1);
        id
    }
    /// A place on the timeline.
    fn tl(&self, t: f64, track: usize) -> Pos2 {
        let m = self.a.tl_map.as_ref().unwrap();
        pos2(m.x(t), m.y(track))
    }
    fn clip(&self, id: Id) -> &Clip {
        self.a.project.clip(id).unwrap()
    }
    fn words(&self, id: Id) -> String {
        match &self.clip(id).content {
            ClipContent::Text(t) => t.text.clone(),
            _ => String::new(),
        }
    }
}

/// A number typed for one clip never ends up in another one.
#[test]
fn typed_numbers_stay_with_their_clip() {
    let mut u = User::new();
    let (a, b) = (u.text("A", 0, 0.0, 5.0), u.text("B", 1, 0.0, 5.0));
    u.click(u.tl(2.0, 0));
    assert_eq!(u.a.selected, Some(a));
    let field = u.find("5.00");
    u.click(field);
    u.key(Key::A, CTRL);
    u.type_text("2");
    // no Enter: straight on to the other clip
    u.click(u.tl(3.0, 1));
    assert_eq!(u.a.selected, Some(b));
    assert!((u.clip(a).duration - 2.0).abs() < 1e-6 && (u.clip(b).duration - 5.0).abs() < 1e-6, "A {} B {}", u.clip(a).duration, u.clip(b).duration);
    // one step back brings back A's length, and nothing else
    u.key(Key::Z, CTRL);
    assert!((u.clip(a).duration - 5.0).abs() < 1e-6);
}

/// Issues #13 and #14: several clips are selected, grouped, moved, copied and
/// deleted together, each in one step back.
#[test]
fn several_clips_at_once() {
    const SHIFT: Modifiers = Modifiers::SHIFT;
    const ALT: Modifiers = Modifiers::ALT;
    let both = CTRL | SHIFT;
    let mut u = User::new();
    u.a.snapping = false;
    let ids = [u.text("A", 0, 1.0, 2.0), u.text("B", 0, 4.0, 2.0), u.text("C", 1, 2.0, 2.0), u.text("D", 1, 8.0, 2.0)];
    let [a, b, c, d] = ids;
    let sorted = |u: &User| {
        let mut v = u.a.selection();
        v.sort();
        v
    };
    let click = |u: &mut User, m: Modifiers, at: Pos2| {
        u.mods = m;
        u.click(at);
        u.mods = NONE;
        u.wait(1);
    };
    let starts = |u: &User| ids.map(|i| u.a.project.clip(i).map(|c| ((c.start * 100.0).round() / 100.0, u.a.project.find_clip(i).unwrap().0)));
    // Ctrl+click: one more, one less
    let (pa, pb, pc, pd) = (u.tl(2.0, 0), u.tl(5.0, 0), u.tl(3.0, 1), u.tl(9.0, 1));
    click(&mut u, NONE, pa);
    click(&mut u, CTRL, pc);
    assert_eq!(sorted(&u), [a, c]);
    click(&mut u, CTRL, pa);
    assert_eq!(sorted(&u), [c]);
    // Shift+click: all in between
    click(&mut u, NONE, pa);
    click(&mut u, SHIFT, pd);
    assert_eq!(sorted(&u), [a, b, c, d]);
    // anything that selects another clip ends it
    click(&mut u, NONE, pb);
    assert_eq!(sorted(&u), [b]);
    u.key(Key::A, CTRL);
    assert_eq!(sorted(&u), [a, b, c, d]);
    // dragging one of several moves them all, and one undo brings them back
    click(&mut u, NONE, pa);
    click(&mut u, CTRL, pc);
    let was = starts(&u);
    let to = u.tl(2.5, 0);
    u.drag(pa, to);
    let now = starts(&u);
    assert!((now[0].unwrap().0 - 1.5).abs() < 0.06 && (now[2].unwrap().0 - 2.5).abs() < 0.06 && now[1] == was[1] && now[3] == was[3], "{now:?}");
    assert_eq!(sorted(&u), [a, c]);
    u.key(Key::Z, CTRL);
    assert_eq!(starts(&u), was);
    // no room for one of them: nothing moves
    let to = u.tl(4.0, 0);
    u.drag(pa, to);
    assert_eq!(starts(&u), was);
    // a group: one click selects it, Alt+click only one of it
    click(&mut u, NONE, pa);
    click(&mut u, CTRL, pd);
    u.key(Key::G, CTRL);
    click(&mut u, NONE, pb);
    click(&mut u, NONE, pa);
    assert_eq!(sorted(&u), [a, d]);
    click(&mut u, ALT, pa);
    assert_eq!(sorted(&u), [a]);
    // (and it moves alone then)
    let to = u.tl(2.5, 0);
    u.drag(pa, to);
    let now = starts(&u);
    assert!((now[0].unwrap().0 - 1.5).abs() < 0.06 && now[3] == was[3], "{now:?}");
    u.key(Key::Z, CTRL);
    // what was let go of doesn't come back with a clip that is picked
    // some other way (on the picture)
    click(&mut u, NONE, pb);
    click(&mut u, CTRL, pc);
    u.key(Key::Escape, NONE);
    u.a.selected = Some(c);
    u.wait(1);
    assert_eq!(sorted(&u), [c]);
    // it survives saving, and makes a file that older versions refuse
    let text = u.a.project.text().unwrap();
    assert!(text.contains("\"version\": 3") && Project::parse(&text).unwrap().0.grouped(a) == [d]);
    // a copy of it is a group of its own
    click(&mut u, NONE, pa);
    u.key(Key::D, CTRL);
    let new = u.a.selection();
    assert_eq!(new.len(), 2);
    assert!(u.a.project.grouped(new[0]) == [new[1]] && u.a.project.grouped(a) == [d]);
    u.key(Key::Z, CTRL);
    click(&mut u, NONE, pd);
    u.key(Key::G, both);
    click(&mut u, NONE, pa);
    assert_eq!(sorted(&u), [a]);
    assert!(u.a.project.text().unwrap().contains("\"version\": 2"));
    // Shift+drag pushes all that comes after along, on every track
    let to = u.tl(3.0, 0);
    u.mods = SHIFT;
    u.drag(pa, to);
    u.mods = NONE;
    let now = starts(&u);
    assert!((now[0].unwrap().0 - 2.0).abs() < 0.06 && (now[1].unwrap().0 - 5.0).abs() < 0.06 && (now[2].unwrap().0 - 3.0).abs() < 0.06 && (now[3].unwrap().0 - 9.0).abs() < 0.06, "{now:?}");
    u.key(Key::Z, CTRL);
    assert_eq!(starts(&u), was);
    // all that comes after: on its track, on all, and from the playhead
    click(&mut u, NONE, pc);
    u.key(Key::ArrowRight, SHIFT);
    assert_eq!(sorted(&u), [c, d]);
    click(&mut u, NONE, pc);
    u.key(Key::ArrowRight, both);
    assert_eq!(sorted(&u), [b, c, d]);
    u.key(Key::Escape, NONE);
    u.a.seek(5.0);
    u.key(Key::ArrowRight, both);
    assert_eq!(sorted(&u), [d]);
    // a box with Ctrl
    u.key(Key::Escape, NONE);
    let (from, to) = (u.tl(0.4, 0), u.tl(3.2, 1));
    u.mods = CTRL;
    u.drag(from, to);
    u.mods = NONE;
    assert_eq!(sorted(&u), [a, c]);
    // split at the playhead, copy and paste, delete: all of them
    u.a.seek(2.5);
    u.key(Key::S, NONE);
    assert_eq!(u.a.project.tracks.iter().map(|t| t.clips.len()).sum::<usize>(), 6);
    assert!(u.a.selection().iter().all(|i| (u.clip(*i).start - 2.5).abs() < 1e-6) && u.a.selection().len() == 2);
    u.key(Key::Delete, NONE);
    assert_eq!(u.a.project.tracks.iter().map(|t| t.clips.len()).sum::<usize>(), 4);
    assert!(u.a.selection().is_empty());
    u.key(Key::Z, CTRL);
    u.key(Key::Z, CTRL);
    assert_eq!(starts(&u), was);
    // one on a locked track stays
    u.a.project.tracks[1].locked = true;
    u.a.select(Some(a), vec![c]);
    u.key(Key::Delete, NONE);
    assert!(u.a.project.clip(a).is_none() && u.a.project.clip(c).is_some());
}

/// What first-time users ran into: clips change places by dragging, a gap
/// can be closed, titles stay in the picture, a chosen size stays.
#[test]
fn first_steps_of_a_new_user() {
    let mut u = User::new();
    u.a.snapping = false;
    let [a, b, c] = [u.text("A", 0, 0.0, 2.0), u.text("B", 0, 2.0, 3.0), u.text("C", 0, 5.0, 1.0)];
    let starts = |u: &User| [a, b, c].map(|i| u.a.project.clip(i).map(|c| (c.start * 100.0).round() / 100.0).unwrap_or(-1.0));
    // the last one to the front, and the first one to the end
    let (from, to) = (u.tl(5.5, 0), u.tl(0.3, 0));
    u.drag(from, to);
    assert_eq!(starts(&u), [1.0, 3.0, 0.0]);
    assert!(u.a.status.contains("in between"), "{}", u.a.status);
    u.key(Key::Z, CTRL);
    assert_eq!(starts(&u), [0.0, 2.0, 5.0]);
    assert!(u.a.status.starts_with("Undone: moving"), "{}", u.a.status);
    let (from, to) = (u.tl(1.0, 0), u.tl(4.6, 0));
    u.drag(from, to);
    assert_eq!(starts(&u), [3.0, 0.0, 5.0]);
    u.key(Key::Z, CTRL);
    // held by its middle, with its front edge on a cut (the pointer is
    // somewhere else then)
    u.a.snapping = true;
    let (from, to) = (u.tl(5.5, 0), u.tl(2.5, 0));
    u.drag(from, to);
    u.a.snapping = false;
    assert_eq!(starts(&u), [0.0, 3.0, 2.0], "{}", u.a.status);
    u.key(Key::Z, CTRL);
    // the first one behind the last, its front edge at the end of that: the
    // hole it came from closes; further on it stays where it is dropped
    u.a.snapping = true;
    let (from, to) = (u.tl(1.0, 0), u.tl(7.0, 0));
    u.drag(from, to);
    assert_eq!(starts(&u), [4.0, 0.0, 3.0], "{}", u.a.status);
    u.key(Key::Z, CTRL);
    u.a.snapping = false;
    let to = u.tl(9.0, 0);
    u.drag(from, to);
    let now = starts(&u);
    assert!((now[0] - 8.0).abs() < 0.06 && now[1..] == [2.0, 5.0], "{now:?}");
    u.key(Key::Z, CTRL);
    // deleting leaves a gap, and that closes
    let at = u.tl(3.0, 0);
    u.click(at);
    u.key(Key::Delete, NONE);
    assert_eq!(u.a.project.gap_at(0, 3.0), Some((2.0, 5.0)));
    assert!(u.a.project.close_gap(0, (2.0, 5.0)).is_some() && starts(&u) == [0.0, -1.0, 2.0]);
    // dragging where nothing is selects with a box; with Shift a time
    let (from, to) = (u.tl(4.5, 0), u.tl(1.0, 0));
    u.drag(from, to);
    assert!(u.a.selection().len() == 2 && u.a.range.is_none());
    u.mods = Modifiers::SHIFT;
    u.drag(from, to);
    u.mods = NONE;
    assert!(u.a.range.is_some());
    // a long title in an upright video goes on in a new line
    u.a.project = Project::default();
    u.a.project.resize_canvas(1080, 1920);
    u.a.add_annotation(ClipContent::Text(TextAnn { text: "Easy apple pie for beginners".into(), size: 110.0, ..Default::default() }));
    let ClipContent::Text(t) = &u.a.project.tracks.iter().flat_map(|t| &t.clips).next().unwrap().content else { panic!() };
    assert!(t.wrap > 400.0 && t.wrap <= 1080.0 * 0.9);
}

/// A teacher's points: a recording is deleted as one piece, pushing it moves
/// what is said about it, a zoom doesn't leak into the next recording, and an
/// arrow is aimed by its ends.
#[test]
fn a_recording_and_what_is_about_it() {
    let mut u = User::new();
    u.a.snapping = false;
    let p = &mut u.a.project;
    *p = Project::default();
    for (id, kind) in [(1, MediaKind::Video), (2, MediaKind::Audio)] {
        p.media.push(MediaItem { id, path: format!("/r/{id}").into(), kind, duration: 60.0, width: 1920, height: 1080, has_audio: id == 2, cursor_log: None, cursor_layer: false });
    }
    while p.tracks.len() < 3 {
        p.add_track();
    }
    let mut ids = vec![];
    for (n, (at, dur)) in [(0.0, 4.0), (4.0, 3.0), (7.0, 3.0)].into_iter().enumerate() {
        for m in [1, 2] {
            let mut c = p.make_clip(ClipContent::Media { media_id: m }, at, dur);
            (c.src_in, c.link) = (at, 1000 + n as u64);
            ids.push(c.id);
            p.tracks[m as usize - 1].clips.push(c);
        }
    }
    let arrow = u.text("about the last", 2, 8.0, 1.0);
    u.a.playhead = 8.0;
    u.a.add_marker();
    u.a.playhead = 0.0;
    let zoom = |time, scale, id| ZoomKey { id, time, ramp: 0.5, scale, cx: 400.0, cy: 300.0, auto: false };
    u.a.project.zooms = vec![zoom(7.5, 2.0, 900)];
    let was = u.a.project.clone();
    // pushed: the arrow, the marker and the zoom go along
    let (from, to) = (u.tl(8.5, 0), u.tl(10.5, 0));
    u.mods = Modifiers::SHIFT;
    u.drag(from, to);
    u.mods = NONE;
    let near = |a: f64, b: f64| (a - b).abs() < 0.06;
    assert!(near(u.clip(ids[4]).start, 9.0) && near(u.clip(ids[5]).start, 9.0) && near(u.clip(arrow).start, 10.0) && u.clip(ids[2]).start == 4.0);
    assert!(near(u.a.project.zooms[0].time, 9.5) && near(u.a.project.markers[0].time, 10.0));
    u.key(Key::Z, CTRL);
    assert_eq!(u.a.project, was);
    // Del takes picture and sound; with Alt only the one that was clicked
    let at = u.tl(5.0, 0);
    u.click(at);
    u.key(Key::Delete, NONE);
    assert!(u.a.project.clip(ids[2]).is_none() && u.a.project.clip(ids[3]).is_none() && u.a.project.clip(ids[4]).is_some());
    u.key(Key::Z, CTRL);
    u.mods = Modifiers::ALT;
    u.click(at);
    u.mods = NONE;
    u.key(Key::Delete, NONE);
    assert!(u.a.project.clip(ids[2]).is_none() && u.a.project.clip(ids[3]).is_some());
    u.key(Key::Z, CTRL);
    // Shift+Del: what is about the rest stays with it
    u.click(at);
    u.key(Key::Delete, Modifiers::SHIFT);
    assert!(near(u.clip(ids[4]).start, 4.0) && near(u.clip(ids[5]).start, 4.0) && near(u.clip(arrow).start, 5.0) && near(u.a.project.zooms[0].time, 4.5));
    u.key(Key::Z, CTRL);
    // the zoom ends where something new begins
    assert!(u.a.project.zoom_at(12.0).0 > 1.9);
    u.a.project.end_zoom_at(10.0);
    assert!(u.a.project.zoom_at(9.9).0 > 1.9 && u.a.project.zoom_at(10.1).0 == 1.0);
    // an arrow is aimed by dragging its ends
    u.a.project = Project::default();
    u.a.add_annotation(ClipContent::Shape(ShapeAnn::new(ShapeKind::Arrow)));
    u.wait(2);
    let r = u.a.canvas_rect.unwrap();
    let k = r.width() / 1920.0;
    let on = |x: f32, y: f32| r.min + egui::vec2(x * k, y * k);
    let c = u.a.project.tracks.iter().flat_map(|t| &t.clips).next().unwrap().clone();
    let ClipContent::Shape(s) = &c.content else { panic!() };
    let tip = on(c.xform.cx + s.w / 2.0, c.xform.cy);
    let tail = (c.xform.cx - s.w / 2.0, c.xform.cy);
    u.drag(tip, on(tail.0, tail.1 + 300.0));
    let c = u.clip(c.id).clone();
    let ClipContent::Shape(s) = &c.content else { panic!() };
    assert!((c.xform.rotation - 90.0).abs() < 2.0 && (s.w - 300.0).abs() < 12.0 && (c.xform.cx - tail.0).abs() < 8.0 && (c.xform.cy - tail.1 - 150.0).abs() < 8.0, "{:?} {}", c.xform, s.w);
}

/// The size that was chosen stays; a second clip that is double-clicked goes
/// behind the first; and every piece of a clip has its own picture.
#[test]
fn a_chosen_size_stays_and_pieces_show_what_they_are() {
    let dir = std::env::temp_dir().join(format!("camtux-first-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let v = dir.join("wide.mp4");
    assert!(media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "color=black:s=320x180:r=30:d=8,geq=lum='16+floor(T)*25':cb=128:cr=128", "-c:v", "libx264", "-g", "30", "-pix_fmt", "yuv420p"]).arg(&v).status().unwrap().success());
    let mut u = User::new();
    let m = media::probe(&v, 1).unwrap();
    for own in [true, false] {
        u.a.project = Project::default();
        u.a.project.media = vec![m.clone()];
        u.a.project.resize_canvas(1080, 1920);
        u.a.own_size = own;
        let track_id = u.a.project.tracks[0].id;
        u.a.add_media_clip(1, Placement { track_id, start: 0.0, skip: 0.0, role: Role::Normal, batch: None, link: 0 });
        assert_eq!((u.a.project.width, u.a.project.height), if own { (1080, 1920) } else { (320, 180) });
    }
    let t = Instant::now();
    while u.a.strip_of(1).is_none() {
        assert!(t.elapsed().as_secs() < 20);
        u.wait(1);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(u.a.strip_of(1).unwrap().n, 16);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Issues #3 and #4: on a computer where every helper program takes a
/// second and more to start (busy, or a virus scanner looks at each), the
/// window never stands still, and what plays stays in step over the cuts.
#[test]
fn slow_helpers_dont_break_playback() {
    let dir = std::env::temp_dir().join(format!("camtux-slow-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // (`media::test_delay` holds up everything about this file)
    let v = dir.join("takes-long-1200.mp4");
    assert!(media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "color=black:s=320x180:r=30:d=30,geq=lum='16+floor(T)*7':cb=128:cr=128", "-f", "lavfi", "-i", "sine=d=30", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p"]).arg(&v).status().unwrap().success());
    let mut u = User::new();
    let mut m = media::probe(&v, 900).unwrap();
    m.id = u.a.project.new_id();
    media::forget_facts(&v);
    let id = m.id;
    u.a.project.media.push(m);
    // every clip begins somewhere else in the file: second 4, 9, 14…
    for i in 0..5 {
        let mut c = u.a.project.make_clip(ClipContent::Media { media_id: id }, i as f64 * 2.0, 2.0);
        c.src_in = 4.0 + i as f64 * 5.0;
        u.a.project.tracks[0].clips.push(c);
    }
    let from = Instant::now();
    u.key(Key::Space, NONE);
    let (mut longest, mut last, mut wrong, mut seen, mut serial) = (0.0f64, Instant::now(), vec![], 0, 0);
    let mut said = false;
    while u.a.playing.is_some() && from.elapsed().as_secs() < 60 {
        u.wait(1);
        said |= u.sees("Getting ready to play");
        longest = longest.max(last.elapsed().as_secs_f64());
        last = Instant::now();
        if u.a.gate.is_none()
            && u.a.playing.is_some()
            && let Some(f) = u.a.preview.latest.lock().unwrap().as_ref()
            && f.serial > serial
        {
            serial = f.serial;
            seen += 1;
            // which second of the file is it, and which should it be?
            let i = ((f.h / 2 * f.w + f.w / 2) * 4) as usize;
            let is = (f.rgba[i] as f64 * 219.0 / 255.0 / 7.0).round();
            let should = |t: f64| (4.0 + (t / 2.0).floor() * 5.0 + t % 2.0).floor();
            if ![-0.15, 0.0, 0.1].iter().any(|d| (is - should((f.t + d).clamp(0.0, 9.99))).abs() < 0.6) {
                wrong.push((f.t, is));
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    eprintln!("SLOW: {:.1} s for 10 s, {seen} pictures, {} wrong, the window stood still for {longest:.2} s at most", from.elapsed().as_secs_f64(), wrong.len());
    assert!(u.a.playing.is_none() && u.a.playhead > 9.9, "never came to the end: {}", u.a.playhead);
    assert!(said, "nothing said that it takes a moment");
    assert!(longest < 0.8, "the window stood still for {longest} s");
    assert!(seen > 60 && wrong.len() * 8 < seen, "{} of {seen} pictures were of another moment: {wrong:?}", wrong.len());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Issue #4: on that same slow computer Space plays at once, because
/// everything was made ready while the playhead stood still. The picture on
/// screen stays as it is meanwhile, and an edit or a jump makes it ready anew.
#[test]
fn space_plays_at_once() {
    let dir = std::env::temp_dir().join(format!("camtux-ahead-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let v = dir.join("takes-long-1200.mp4");
    assert!(media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "color=black:s=320x180:r=30:d=12,geq=lum='16+floor(T)*17':cb=128:cr=128", "-f", "lavfi", "-i", "sine=d=12", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p"]).arg(&v).status().unwrap().success());
    let mut u = User::new();
    let mut m = media::probe(&v, 900).unwrap();
    m.id = u.a.project.new_id();
    media::forget_facts(&v);
    let id = m.id;
    u.a.project.media.push(m);
    let c = u.a.project.make_clip(ClipContent::Media { media_id: id }, 0.0, 12.0);
    u.a.project.tracks[0].clips.push(c);
    let rest = |u: &mut User, secs: f64| {
        let t = Instant::now();
        while t.elapsed().as_secs_f64() < secs {
            u.wait(1);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    let shade = |u: &User| u.a.preview.latest.lock().unwrap().as_ref().map(|f| (f.serial, (f.rgba[((f.h / 2 * f.w + f.w / 2) * 4) as usize] as f64 * 219.0 / 255.0 / 17.0).round() as i32));
    for (what, at) in [("from the start", 0.0), ("after a jump", 7.2), ("after an edit", 7.2)] {
        u.a.seek(at);
        if what == "after an edit" {
            rest(&mut u, 5.0);
            u.a.project.tracks[0].clips[0].volume = 0.5;
        }
        rest(&mut u, 6.0);
        let seen = shade(&u);
        assert_eq!(seen.map(|s| s.1), Some(at as i32), "the picture {what}");
        assert!(u.a.ahead.is_some() && u.a.playing.is_none());
        rest(&mut u, 0.5);
        assert_eq!(shade(&u), seen, "getting ready changed the picture ({what})");
        let asked = Instant::now();
        u.key(Key::Space, NONE);
        while u.a.gate.is_some() && asked.elapsed().as_secs() < 20 {
            u.wait(1);
            assert!(asked.elapsed().as_millis() > 1000 || !u.sees("Getting ready to play"));
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
        eprintln!("AHEAD {what}: Space plays after {:.2} s", asked.elapsed().as_secs_f64());
        assert!(asked.elapsed().as_secs_f64() < 0.7, "{what}: {:?}", asked.elapsed());
        rest(&mut u, 1.5);
        assert!(u.a.playing.is_some() && u.a.gate.is_none(), "it stopped again ({what})");
        assert!((u.a.playhead - at - 1.5).abs() < 0.7, "{}", u.a.playhead);
        let s = shade(&u).unwrap();
        assert!((s.1 as f64 - u.a.playhead.floor()).abs() <= 1.0, "shows {s:?} at {}", u.a.playhead);
        u.key(Key::Space, NONE);
        assert!(u.a.playing.is_none());
    }
    // Space before anything is ready: it plays as soon as it is
    u.a.seek(3.0);
    rest(&mut u, 1.4);
    u.key(Key::Space, NONE);
    let asked = Instant::now();
    while u.a.gate.is_some() && asked.elapsed().as_secs() < 20 {
        u.wait(1);
        std::thread::sleep(std::time::Duration::from_millis(3));
    }
    eprintln!("AHEAD too early: {:.2} s", asked.elapsed().as_secs_f64());
    assert!(asked.elapsed().as_secs() < 8 && u.a.playing.is_some());
    u.a.stop_playback();
    // nobody there: everything is let go of
    rest(&mut u, 4.0);
    assert!(u.a.ahead.is_some());
    u.a.active = Instant::now().checked_sub(std::time::Duration::from_secs(300)).unwrap();
    u.a.get_ready(&egui::Context::default());
    assert!(u.a.ahead.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

/// An hour of recording in pieces, with sound on three tracks, texts and
/// boxes: what one picture of the window costs while the mouse does this
/// and that. (Issue #3.)
fn long_project(u: &mut User) {
    let p = &mut u.a.project;
    p.tracks.clear();
    for _ in 0..6 {
        p.add_track();
    }
    for (t, kind) in [(0, MediaKind::Video), (1, MediaKind::Audio), (2, MediaKind::Audio)] {
        let id = p.new_id();
        p.media.push(MediaItem { id, path: format!("/nowhere/{id}.mp4").into(), kind, duration: 3600.0, width: 1920, height: 1080, has_audio: true, cursor_log: None, cursor_layer: false });
        for i in 0..60 {
            let mut c = p.make_clip(ClipContent::Media { media_id: id }, i as f64 * 60.0, 60.0);
            c.src_in = i as f64 * 60.0;
            c.envelope = vec![(c.src_in + 5.0, 1.0), (c.src_in + 9.0, 0.4), (c.src_in + 30.0, 1.0)];
            p.tracks[t].clips.push(c);
        }
        u.a.peaks.insert(id, Arc::new((0..360_000).map(|i| ((i as f32 * 0.37).sin() * 0.5 + 0.5) * 0.8).collect()));
        u.a.asked_assets.insert((id, format!("/nowhere/{id}.mp4").into()));
    }
    for i in 0..200 {
        u.text(&format!("Text {i}"), 3 + i % 3, (i / 3) as f64 * 20.0, 6.0);
    }
    u.a.saved = u.a.project.clone();
    u.a.frame_base = u.a.project.clone();
    u.wait(3);
}

#[test]
fn editing_is_quick() {
    let mut u = User::new();
    long_project(&mut u);
    u.tessellate = true;
    // (milliseconds: the middle one, and the worst)
    let cost = |what: &str, pps: f32, u: &mut User, f: &mut dyn FnMut(&mut User, usize)| {
        u.a.pps = pps;
        u.wait(2);
        let mut v: Vec<f64> = (0..60)
            .map(|i| {
                let from = Instant::now();
                f(u, i);
                from.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        v.sort_by(f64::total_cmp);
        eprintln!("EDIT {what} at {pps}: {:.2} ms, at most {:.2}, {} triangles", v[30], v[59], u.triangles);
        v[30]
    };
    let mut all = vec![];
    for pps in [0.35, 4.0, 60.0] {
        all.push(cost("moving the mouse", pps, &mut u, &mut |u, i| u.mv(u.tl(100.0 + i as f64, 1))));
        all.push(cost("standing still", pps, &mut u, &mut |u, _| u.step(vec![])));
    }
    // none of that has anything drawn again
    let asked = u.a.preview.requests();
    u.wait(3);
    for i in 0..20 {
        u.mv(u.tl(50.0 + i as f64, 2));
    }
    assert_eq!(u.a.preview.requests(), asked, "moving the mouse draws the video's picture again");
    let from = u.tl(1.0, 0);
    u.a.pps = 4.0;
    u.wait(2);
    u.mv(from);
    u.button(PointerButton::Primary, true);
    all.push(cost("dragging a clip", 4.0, &mut u, &mut |u, i| u.mv(from + egui::vec2(i as f32 * 3.0, 0.0))));
    u.button(PointerButton::Primary, false);
    all.push(cost("zooming", 4.0, &mut u, &mut |u, i| {
        u.a.pps = 4.0 + i as f32 * 0.5;
        u.step(vec![]);
    }));
    // (a debug build on a busy test computer: only what is far off)
    assert!(all.iter().all(|c| *c < 40.0), "{all:?}");
}

/// Typing, then moving something: two steps to undo, and the keyboard is
/// the editor's again.
#[test]
fn typing_is_a_step_of_its_own() {
    let mut u = User::new();
    let (a, b) = (u.text("first", 0, 0.0, 6.0), u.text("second", 1, 0.0, 6.0));
    u.click(u.tl(3.0, 0));
    // (the text box in Properties)
    let boxes: Vec<_> = u.seen.iter().filter(|s| s.0 == "first").map(|s| s.1).collect();
    let r = boxes.iter().find(|r| r.left() > 1000.0).expect("the text box").center();
    u.click(r);
    u.key(Key::A, CTRL);
    u.type_text("hello");
    assert_eq!(u.words(a), "hello");
    // drag the other clip along the timeline right away
    u.drag(u.tl(3.0, 1), u.tl(5.0, 1));
    assert!((u.clip(b).start - 2.0).abs() < 0.3, "{}", u.clip(b).start);
    // the space bar plays, it doesn't type
    u.key(Key::Space, NONE);
    assert!(u.a.playing.is_some());
    u.key(Key::Space, NONE);
    assert_eq!(u.words(a), "hello");
    u.key(Key::Z, CTRL);
    assert_eq!((u.clip(b).start, u.words(a).as_str()), (0.0, "hello"));
    u.key(Key::Z, CTRL);
    assert_eq!(u.words(a), "first");
    // Ctrl+Z in the other clip's text box doesn't bring in this one's
    u.click(u.tl(3.0, 1));
    let r = u.seen.iter().filter(|s| s.0 == "second").map(|s| s.1).find(|r| r.left() > 1000.0).unwrap().center();
    u.click(r);
    u.key(Key::Z, CTRL);
    assert_eq!(u.words(b), "second");
}

/// Del takes away what was picked last.
#[test]
fn delete_means_what_was_just_picked() {
    let mut u = User::new();
    let a = u.text("A", 0, 0.0, 9.0);
    u.click(u.tl(3.0, 0));
    u.a.left_tab = LeftTab::Zoom;
    let z = u.a.project.new_id();
    u.a.project.zooms.push(ZoomKey { id: z, time: 1.0, ramp: 1.0, scale: 2.0, cx: 900.0, cy: 500.0, auto: false });
    u.a.selected_zoom = Some(z);
    u.wait(2);
    u.key(Key::Delete, NONE);
    assert!(u.a.project.zooms.is_empty() && u.a.project.clip(a).is_some(), "the clip went instead of the zoom");
    // a range, then something new: the new one goes, not the range
    u.a.left_tab = LeftTab::Media;
    u.mods = SHIFT;
    u.drag(u.tl(1.0, 2), u.tl(4.0, 2));
    u.mods = NONE;
    assert!(u.a.range.is_some());
    u.a.add_annotation(ClipContent::Text(TextAnn::default()));
    u.wait(2);
    let new = u.a.selected.unwrap();
    u.key(Key::Delete, NONE);
    assert!(u.a.project.clip(new).is_none() && (u.clip(a).duration - 9.0).abs() < 1e-6);
    // and a range with Shift+Del closes its gap
    u.mods = SHIFT;
    u.drag(u.tl(1.0, 2), u.tl(4.0, 2));
    u.mods = NONE;
    u.key(Key::Delete, SHIFT);
    assert!((u.a.project.duration() - 6.0).abs() < 0.3, "{}", u.a.project.duration());
}

/// Esc while dragging puts everything back; the right button moves
/// nothing.
#[test]
fn drags_can_be_called_off() {
    let mut u = User::new();
    let a = u.text("A", 0, 1.0, 5.0);
    let before = u.a.project.clone();
    // moving, and trimming
    for (from, to) in [(3.0, 7.0), (5.97, 4.0), (1.03, 2.5)] {
        u.grab(PointerButton::Primary, u.tl(from, 0), u.tl(to, 0));
        u.key(Key::Escape, NONE);
        u.button(PointerButton::Primary, false);
        u.wait(2);
        assert!(u.a.project == before, "from {from}: {:?}", (u.clip(a).start, u.clip(a).duration));
    }
    u.key(Key::Z, CTRL);
    assert!(u.a.project == before, "an undo step was left");
    u.drag_with(PointerButton::Secondary, u.tl(3.0, 0), u.tl(3.0, 0) + egui::vec2(40.0, 3.0));
    assert!(u.a.project == before, "the right button moved it");
    // trimming for real still works
    u.key(Key::Escape, NONE);
    u.drag(u.tl(5.97, 0), u.tl(4.0, 0));
    assert!((u.clip(a).duration - 3.0).abs() < 0.2, "{}", u.clip(a).duration);
}

/// Nothing changes on a locked track, whichever way it is tried.
#[test]
fn a_locked_track_is_locked() {
    let mut u = User::new();
    let a = u.text("A", 0, 1.0, 5.0);
    u.a.project.tracks[0].locked = true;
    u.wait(2);
    let before = u.a.project.clone();
    u.click(u.tl(3.0, 0));
    assert_eq!(u.a.selected, Some(a));
    for k in [Key::S, Key::Delete, Key::Backspace] {
        u.key(k, NONE);
    }
    u.key(Key::Delete, SHIFT);
    u.key(Key::X, CTRL);
    u.drag(u.tl(3.0, 0), u.tl(6.0, 0));
    // straight at the clip, as a panel would
    u.a.project.clip_mut(a).unwrap().opacity = 0.3;
    u.wait(2);
    assert!(u.a.project == before);
    assert!(u.a.status.contains("locked"), "{}", u.a.status);
    // unlocked it moves again
    u.a.project.tracks[0].locked = false;
    u.wait(2);
    u.drag(u.tl(3.0, 0), u.tl(6.0, 0));
    assert!(u.clip(a).start > 3.0);
}

/// Two clips that touch: clicking just right of the seam is about the
/// right one.
#[test]
fn the_seam_belongs_to_both() {
    let mut u = User::new();
    let (a, b) = (u.text("A", 0, 0.0, 4.0), u.text("B", 0, 4.0, 4.0));
    let s = u.tl(4.0, 0);
    u.click(s + egui::vec2(1.0, 0.0));

    assert_eq!(u.a.selected, Some(b));
    u.click(s - egui::vec2(1.0, 0.0));
    assert_eq!(u.a.selected, Some(a));
    u.drag(s + egui::vec2(2.0, 0.0), u.tl(5.0, 0));
    assert!((u.clip(b).start - 5.0).abs() < 0.2 && (u.clip(a).duration - 4.0).abs() < 1e-6);
}

/// Ctrl+S while a number is being typed saves that number.
#[test]
fn saving_counts_what_is_being_typed() {
    let mut u = User::new();
    let a = u.text("A", 0, 0.0, 5.0);
    let f = std::env::temp_dir().join(format!("camtux-typed-{}.camtux", std::process::id()));
    u.a.path = Some(f.clone());
    u.click(u.tl(2.0, 0));
    u.click(u.find("5.00"));
    u.key(Key::A, CTRL);
    u.type_text("3");
    u.key(Key::S, CTRL);
    u.wait(3);
    assert!((Project::load(&f).unwrap().clip(a).unwrap().duration - 3.0).abs() < 1e-6);
    assert!(!u.a.dirty());
    let _ = std::fs::remove_file(&f);
}

/// Files dropped together keep their order, also when the first takes
/// longest to read, one can't be read and one is in the project already.
#[test]
fn dropped_files_keep_their_order() {
    let mut u = User::new();
    let d = std::env::temp_dir().join(format!("camtux-order-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let mut files = vec![];
    for (i, secs) in [3, 1, 2, 1].into_iter().enumerate() {
        let f = d.join(format!("{i}.wav"));
        assert!(crate::media::ffmpeg().args(["-y", "-f", "lavfi", "-i", &format!("sine=d={secs}")]).arg(&f).status().unwrap().success());
        files.push(f);
    }
    std::fs::write(d.join("bad.wav"), b"nothing").unwrap();
    // the last one is known already: it is ready first
    u.a.import_paths(vec![files[3].clone()], None);
    let done = |u: &mut User| {
        let t = Instant::now();
        while u.a.importing > 0 && t.elapsed().as_secs() < 20 {
            u.wait(1);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    done(&mut u);
    u.a.import_paths(vec![files[0].clone(), files[1].clone(), d.join("bad.wav"), files[2].clone(), files[3].clone()], Some((1.0, 0)));
    done(&mut u);
    let mut got: Vec<(f64, String)> = u.a.project.tracks.iter().flat_map(|t| &t.clips).map(|c| (c.start, u.a.project.media(c.media_id().unwrap()).unwrap().name())).collect();
    got.sort_by(|a, b| a.0.total_cmp(&b.0));
    let want = [(1.0, "0.wav"), (4.0, "1.wav"), (5.0, "2.wav"), (7.0, "3.wav")];
    assert_eq!(got.len(), 4, "{got:?}");
    assert!(got.iter().zip(want).all(|(g, w)| (g.0 - w.0).abs() < 0.05 && g.1 == w.1), "{got:?}");
    assert!(u.a.error.as_ref().is_some_and(|e| e.contains("bad.wav")));
    // Media shows them as they were chosen too
    let names = |u: &User| u.a.project.media.iter().map(|m| m.name()).collect::<Vec<_>>();
    assert_eq!(names(&u), ["3.wav", "0.wav", "1.wav", "2.wav"]);
    // `camtux 2.wav 0.wav 1.wav`, also when CamTux runs already
    drop(u); // (one at a time)
    let mut u = User::new();
    u.a.open_files(vec![files[2].clone(), files[0].clone(), files[1].clone()]);
    done(&mut u);
    assert_eq!(names(&u), ["2.wav", "0.wav", "1.wav"]);
    let on: Vec<(i32, String)> = u.a.project.tracks[0].clips.iter().map(|c| (c.start.round() as i32, u.a.project.media(c.media_id().unwrap()).unwrap().name())).collect();
    assert_eq!(on, [(0, "2.wav".into()), (2, "0.wav".into()), (5, "1.wav".into())]);
    // another file in the place of one, and back: its waveform follows
    let id = u.a.project.media[0].id;
    u.wait(2);
    let before = u.a.peaks[&id].len();
    u.a.relink(id, &files[0]).unwrap();
    done(&mut u);
    u.wait(2);
    assert!(u.a.peaks[&id].len() > before, "the other file's");
    assert!(u.a.error.take().is_some_and(|e| e.contains("Is it the right one?")));
    u.wait(2);
    u.key(Key::Z, CTRL);
    done(&mut u);
    assert_eq!((names(&u)[0].as_str(), u.a.peaks[&id].len()), ("2.wav", before));
    let _ = std::fs::remove_dir_all(&d);
}

/// A recording lands as one: lined up, linked, and undone in one step.
#[test]
fn a_recording_arrives_whole() {
    use record::{RecordedFiles, Source, Take};
    let mut u = User::new();
    let d = std::env::temp_dir().join(format!("camtux-arrive-{}", std::process::id())).join("recording-2026-12-22_14-05-31");
    std::fs::create_dir_all(&d).unwrap();
    let make = |f: &str, args: &[&str]| {
        let p = d.join(f);
        assert!(crate::media::ffmpeg().arg("-y").args(args).arg(&p).status().unwrap().success());
        p
    };
    let screen = make("screen.mp4", &["-f", "lavfi", "-i", "color=red:s=1366x768:r=60:d=4", "-pix_fmt", "yuv420p"]);
    let again = make("screen-2.mp4", &["-f", "lavfi", "-i", "color=red:s=1366x768:r=60:d=2", "-pix_fmt", "yuv420p"]);
    let mic = make("microphone.wav", &["-f", "lavfi", "-i", "sine=d=7"]);
    let sys = make("system-audio.wav", &["-f", "lavfi", "-i", "sine=d=6"]);
    let take = |source, file: &PathBuf, offset, speed| Take { source, file: file.clone(), offset, speed };
    u.a.rec_settings.fps = 60;
    let before = u.a.project.clone();
    // (the microphone began 0.4 s before the screen, the system 0.1 after)
    u.a.import_recording(RecordedFiles { dir: d.clone(), takes: vec![take(Source::Microphone, &mic, 0.0, 1.0002), take(Source::Screen, &screen, 0.4, 1.0), take(Source::System, &sys, 0.5, 1.0), take(Source::Screen, &again, 5.0, 1.0)], begins: 0.0, troubles: vec!["Screen stopped".into()] });
    assert!(u.a.recording_busy());
    let t = Instant::now();
    while u.a.recording_busy() && t.elapsed().as_secs() < 20 {
        u.wait(1);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let p = &u.a.project;
    assert_eq!((p.width, p.height, p.fps), (1366, 768, 60));
    assert_eq!(p.tracks.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["Screen", "Microphone", "System audio"]);
    let at = |t: usize, c: usize| (p.tracks[t].clips[c].start, p.tracks[t].clips[c].src_in);
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3;
    // everything begins together: with the one that was ready last
    assert!(near(at(0, 0), (0.0, 0.1)) && near(at(0, 1), (4.5, 0.0)) && near(at(1, 0), (0.0, 0.5)) && near(at(2, 0), (0.0, 0.0)), "{:?}", [at(0, 0), at(0, 1), at(1, 0), at(2, 0)]);
    assert_eq!(p.linked(p.tracks[0].clips[0].id).len(), 3);
    assert_eq!((u.a.selected, u.a.playhead), (Some(p.tracks[0].clips[0].id), 0.0));
    assert_eq!(p.media[0].name(), "Screen 12-22 14:05");
    assert!(u.a.error.as_ref().is_some_and(|e| e.contains("Screen stopped")));
    u.a.error = None;
    u.wait(2);
    u.key(Key::Z, CTRL);
    assert!(u.a.project == before, "one step back takes all of it");
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
}

/// Deleting a part and leaving the gap: a locked track that has something
/// there is named, another one isn't.
#[test]
fn deleting_a_part_names_what_is_locked() {
    let mut u = User::new();
    let ti = u.a.project.add_track();
    u.text("a", 0, 0.0, 10.0);
    u.text("b", ti, 3.0, 4.0);
    u.a.project.tracks[ti].name = "Microphone".into();
    u.a.project.tracks[ti].locked = true;
    for (range, named) in [((0.5, 1.0), false), ((4.0, 5.0), true)] {
        u.a.status.clear();
        u.a.range = Some(range);
        u.a.delete_selection();
        assert_eq!(u.a.status.contains("not on \"Microphone\""), named, "{}", u.a.status);
    }
    assert_eq!(u.a.project.tracks[ti].clips.len(), 1);
}

/// Cutting a part out while a track is locked: that one stays, and it is said.
#[test]
fn a_locked_track_that_stays_behind_is_named() {
    let mut u = User::new();
    let ti = u.a.project.add_track();
    u.text("a", 0, 0.0, 10.0);
    u.text("b", ti, 0.0, 10.0);
    u.a.project.tracks[ti].name = "Microphone".into();
    u.a.range = Some((2.0, 4.0));
    u.a.ripple_cut_range();
    assert!(!u.a.status.contains("locked"), "{}", u.a.status);
    u.a.project.tracks[ti].locked = true;
    u.a.range = Some((2.0, 4.0));
    u.a.ripple_cut_range();
    assert!(u.a.status.starts_with("\"Microphone\" is locked"), "{}", u.a.status);
}

/// Alt+click on the sound of a recording, then Shift+Del: only the sound goes.
#[test]
fn one_of_a_recording_goes_alone() {
    for alone in [true, false] {
        let mut u = User::new();
        let link = u.a.project.new_id();
        let mut ids = vec![];
        for ti in 0..2 {
            while u.a.project.tracks.len() <= ti {
                u.a.project.add_track();
            }
            let id = 9300 + ti as Id;
            u.a.project.media.push(MediaItem { id, path: format!("/r/{ti}").into(), kind: if ti == 0 { MediaKind::Video } else { MediaKind::Audio }, duration: 10.0, width: 640, height: 360, has_audio: ti > 0, cursor_log: None, cursor_layer: false });
            let mut c = u.a.project.make_clip(ClipContent::Media { media_id: id }, 0.0, 10.0);
            c.link = link;
            ids.push(c.id);
            u.a.project.tracks[ti].clips.push(c);
        }
        u.a.click_clip(ids[1], if alone { Modifiers::ALT } else { NONE });
        assert_eq!(u.a.moves_alone(ids[1]), alone);
        u.a.ripple_delete_selection();
        assert_eq!((u.a.project.clip(ids[0]).map(|c| c.duration), u.a.project.clip(ids[1]).is_some()), (alone.then_some(10.0), false));
    }
}

/// Holding Ctrl+R doesn't start and stop over and over, and a preset's name
/// that was being changed isn't given to another one.
#[test]
fn held_keys_and_old_names() {
    let mut u = User::new();
    u.text("One", 0, 0.0, 4.0);
    let press = || egui::Event::Key { key: Key::R, physical_key: None, pressed: true, repeat: false, modifiers: CTRL };
    u.step(vec![press()]);
    assert!(u.a.rec_dialog);
    u.key(Key::Escape, NONE);
    assert!(!u.a.rec_dialog);
    // (still held: the window says it again and again)
    u.step(vec![press()]);
    u.wait(2);
    assert!(!u.a.rec_dialog, "a key that is held does nothing more");
    assert_eq!(u.a.export_presets.rename("nobody", "somebody"), Ok(false));
}

/// What was silenced in a recording can be deleted by itself, and an effect
/// for a locked clip isn't given to another one.
#[test]
fn parts_of_a_recording_mind_their_own_business() {
    let mut u = User::new();
    let link = u.a.project.new_id();
    let mut ids = vec![];
    for (ti, kind) in [MediaKind::Video, MediaKind::Audio, MediaKind::Video].into_iter().enumerate() {
        while u.a.project.tracks.len() <= ti {
            u.a.project.add_track();
        }
        let id = 9400 + ti as Id;
        u.a.project.media.push(MediaItem { id, path: format!("/r/{ti}").into(), kind, duration: 10.0, width: 640, height: 360, has_audio: ti == 1, cursor_log: None, cursor_layer: false });
        let mut c = u.a.project.make_clip(ClipContent::Media { media_id: id }, 0.0, 10.0);
        c.link = link;
        ids.push(c.id);
        u.a.project.tracks[ti].clips.push(c);
    }
    let vivid = crate::effects::Effect::Colours(0);
    assert_eq!(u.a.effect_for(vivid, ids[1]), [ids[0], ids[2]]);
    u.a.project.tracks[0].locked = true;
    assert_eq!(u.a.effect_for(vivid, ids[0]), [ids[0]]);
    u.a.project.tracks[0].locked = false;
    u.a.project.silence_range(3.0, 5.0);
    let mid = u.a.project.tracks[1].clips.iter().find(|c| c.mute_audio).unwrap().id;
    u.a.click_clip(mid, NONE);
    u.a.delete_selection();
    assert_eq!(u.a.project.tracks.iter().map(|t| t.clips.len()).collect::<Vec<_>>(), [1, 2, 1]);
    // any other piece takes the recording along, as before
    let first = u.a.project.tracks[1].clips[0].id;
    u.a.click_clip(first, NONE);
    u.a.delete_selection();
    assert!(u.a.project.tracks.iter().all(|t| t.clips.is_empty()));
}

/// Delete on a clip whose track is locked does nothing, and what was recorded
/// with it stays, too. Ctrl+X on a silent piece takes exactly that one.
#[test]
fn a_locked_clip_takes_nothing_along() {
    let mut u = User::new();
    let link = u.a.project.new_id();
    let mut ids = vec![];
    for (ti, kind) in [MediaKind::Video, MediaKind::Audio].into_iter().enumerate() {
        while u.a.project.tracks.len() <= ti {
            u.a.project.add_track();
        }
        let id = 9500 + ti as Id;
        u.a.project.media.push(MediaItem { id, path: format!("/r/{ti}").into(), kind, duration: 10.0, width: 640, height: 360, has_audio: ti == 1, cursor_log: None, cursor_layer: false });
        let mut c = u.a.project.make_clip(ClipContent::Media { media_id: id }, 0.0, 10.0);
        c.link = link;
        ids.push(c.id);
        u.a.project.tracks[ti].clips.push(c);
    }
    let was = u.a.project.clone();
    u.a.project.tracks[1].locked = true;
    for close in [false, true] {
        u.a.click_clip(ids[1], NONE);
        if close { u.a.ripple_delete_selection() } else { u.a.delete_selection() }
        assert!(u.a.project.clip(ids[0]).is_some() && u.a.project.clip(ids[1]).is_some(), "{}", u.a.status);
        assert!(u.a.status.contains("locked"), "{}", u.a.status);
    }
    // the picture can go; its locked sound stays, and that is said
    u.a.click_clip(ids[0], NONE);
    u.a.delete_selection();
    assert!(u.a.project.clip(ids[0]).is_none() && u.a.project.clip(ids[1]).is_some() && u.a.status.starts_with("1 clip deleted. 1 clip on a locked track stayed"), "{}", u.a.status);
    // together with another clip: only what goes is cut
    u.a.project = was.clone();
    u.text("a", 2, 0.0, 4.0);
    let title = u.a.project.tracks[2].clips[0].id;
    u.a.project.tracks[1].locked = true;
    u.a.click_clip(title, NONE);
    u.a.click_clip(ids[1], CTRL);
    assert_eq!(u.a.going(), [title]);
    for shift in [false, true] {
        u.a.project = was.clone();
        u.a.project.silence_range(3.0, 5.0);
        let mid = u.a.project.tracks[1].clips.iter().find(|c| c.mute_audio).unwrap().id;
        u.a.click_clip(mid, NONE);
        if shift {
            u.a.ripple_delete_selection();
        } else {
            let ctx = u.ctx.clone();
            u.a.cut(&ctx);
            assert_eq!(u.a.clipboard.iter().map(|c| c.id).collect::<Vec<_>>(), [mid]);
        }
        assert_eq!([0, 1].map(|i: usize| u.a.project.tracks[i].clips.len()), [1, 2]);
        assert!(u.a.project.tracks[1].clips.iter().all(|c| was.clip(c.id).is_some() || c.start == 5.0), "nothing moved");
    }
}

/// "Delete them now", after playing and then changing the sound: nothing
/// starts to play by itself.
#[test]
fn deleting_working_files_plays_nothing() {
    let mut u = User::new();
    u.text("One", 0, 0.0, 9.0);
    let other = Arc::new(Project::default());
    let id = u.a.project.new_id();
    u.a.project.media.push(MediaItem { id, path: "/r/a.wav".into(), kind: MediaKind::Audio, duration: 5.0, width: 0, height: 0, has_audio: true, cursor_log: None, cursor_layer: false });
    let c = u.a.project.make_clip(ClipContent::Media { media_id: id }, 0.0, 5.0);
    let ti = u.a.project.add_track();
    u.a.project.tracks[ti].clips.push(c);
    u.a.play_base = Some((other.clone(), Arc::new(Project::default())));
    let deleting = u.a.cache_size.deleting.clone();
    deleting.store(true, std::sync::atomic::Ordering::Relaxed);
    u.wait(4);
    assert!(u.a.playing.is_none() && u.a.gate.is_none());
    // closing the settings meanwhile doesn't end it
    u.a.settings = Some(settings::Page::General);
    u.wait(2);
    u.a.settings = None;
    u.wait(2);
    assert!(Arc::ptr_eq(&deleting, &u.a.cache_size.deleting));
}

/// Start was pressed while the last recording was still being thrown away,
/// and then CamTux is closed: nothing begins any more.
#[test]
fn nothing_begins_while_camtux_closes() {
    for closing in [false, true] {
        let mut u = User::new();
        let (tx, rx) = std::sync::mpsc::channel();
        u.a.rec_gone = Some(rx);
        u.a.rec_dialog = true;
        u.a.begin_recording();
        assert!(u.a.rec_again && !u.a.rec_dialog);
        // (the shortcut: rather not; once more: yes)
        for on in [false, true] {
            u.a.toggle_recording();
            assert_eq!((u.a.rec_again, u.a.status.starts_with("Starting")), (on, on));
        }
        if closing {
            // (Esc says so, and it stays that way)
            u.key(Key::Escape, NONE);
            assert!(!u.a.rec_again && u.a.status.starts_with("No new recording"), "{}", u.a.status);
            u.a.toggle_recording();
            assert!(u.a.rec_again);
        }
        u.a.allow_close = closing;
        tx.send(()).unwrap();
        u.wait(3);
        assert_eq!(matches!(u.a.rec_state, RecState::Countdown(_)), !closing);
        u.key(Key::Escape, NONE);
    }
}

/// The range is gone while the export window is open: then it isn't "only
/// the range" any more. And what was chosen there is still there later.
#[test]
fn the_export_window_keeps_up() {
    let mut u = User::new();
    u.text("One", 0, 0.0, 9.0);
    u.a.range = Some((1.0, 2.0));
    u.a.open_export_dialog();
    let d = u.a.export_dialog.as_mut().unwrap();
    (d.only_range, d.crf) = (true, 27);
    u.wait(2);
    assert!(u.a.export_dialog.as_ref().unwrap().only_range);
    u.a.range = None;
    u.wait(2);
    assert!(!u.a.export_dialog.as_ref().unwrap().only_range);
    u.key(Key::Escape, NONE);
    assert!(u.a.export_dialog.is_none());
    u.a.open_export_dialog();
    assert_eq!(u.a.export_dialog.as_ref().unwrap().crf, 27);
    // Esc with Shift still held clears a selection, too
    u.a.export_dialog = None;
    u.a.range = Some((1.0, 2.0));
    u.key(Key::Escape, Modifiers::SHIFT);
    assert!(u.a.range.is_none());
}

/// Esc calls off the countdown; Ctrl+R opens the window with choices.
#[test]
fn a_recording_can_be_called_off() {
    let mut u = User::new();
    u.key(Key::R, CTRL);
    assert!(u.a.rec_dialog && matches!(u.a.rec_state, RecState::Idle));
    u.key(Key::Escape, NONE);
    assert!(!u.a.rec_dialog);
    u.a.begin_recording();
    u.wait(2);
    assert!(matches!(u.a.rec_state, RecState::Countdown(_)));
    u.key(Key::Escape, NONE);
    assert!(matches!(u.a.rec_state, RecState::Idle));
    assert!(u.a.rec_rx.is_none() && u.a.rec_at.is_none());
    // one that ran already: its files are gone before anything else begins
    // or CamTux closes
    let (tx, rx) = std::sync::mpsc::channel();
    u.a.rec_gone = Some(rx);
    assert!(u.a.recording_busy());
    u.a.begin_recording();
    u.wait(2);
    assert!(matches!(u.a.rec_state, RecState::Idle) && u.a.rec_gone.is_some());
    tx.send(()).unwrap();
    u.wait(3);
    assert!(u.a.rec_gone.is_none() && matches!(u.a.rec_state, RecState::Countdown(_)), "begins after that");
    u.key(Key::Escape, NONE);
    assert!(!u.a.recording_busy());
}

/// The countdown at the beginning of a recording's file is seen nowhere: not
/// in the small pictures on the timeline, and not in the Media panel.
#[test]
fn small_pictures_begin_where_the_recording_does() {
    let d = std::env::temp_dir().join(format!("camtux-strip-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let v = d.join("screen.mp4");
    // red for 1.8 s, then green
    assert!(media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "color=red:s=320x180:r=30:d=1.8", "-f", "lavfi", "-i", "color=lime:s=320x180:r=30:d=26", "-filter_complex", "concat=n=2:v=1", "-c:v", "libx264", "-preset", "ultrafast", "-force_key_frames", "expr:gte(t,n_forced)", "-pix_fmt", "yuv420p"]).arg(&v).status().unwrap().success());
    let mut u = User::new();
    let mut m = media::probe(&v, 0).unwrap();
    m.id = u.a.project.new_id();
    u.a.project.media.push(m.clone());
    let ti = u.a.project.add_track();
    let mut c = u.a.project.make_clip(ClipContent::Media { media_id: m.id }, 0.0, 20.0);
    c.src_in = 1.85;
    u.a.project.tracks[ti].clips.push(c);
    assert!((u.a.shown_from(&m) - 1.85).abs() < 1e-9);
    let first = crate::strips::first_colors(&v, m.duration, 96, 1.85, 12);
    assert!(first.len() == 12 && first.iter().all(|c| c[1] > 150 && c[0] < 90), "{first:?}");
    // (as it is without that)
    assert!(crate::strips::first_colors(&v, m.duration, 96, 0.0, 1)[0][0] > 150);
    // any other file is shown from its beginning
    m.path = d.join("holiday.mp4");
    assert_eq!(u.a.shown_from(&m), 0.0);
    let _ = std::fs::remove_dir_all(d);
}

/// Captions: on top, one set, and readable at once.
#[test]
fn captions_are_on_top_and_there_once() {
    let mut u = User::new();
    u.text("bottom", 0, 0.0, 10.0);
    let lines = |n: usize| Some((0..n).map(|i| (i as f64 * 2.0, i as f64 * 2.0 + 2.0, format!("line {i}"))).collect::<Vec<_>>());
    u.a.add_caption(lines(4));
    // something new covers them; then they are made again
    let ti = u.a.project.add_track();
    u.text("cover", ti, 0.0, 10.0);
    u.a.add_caption(lines(5));
    let caps = u.a.captions();
    assert_eq!(caps.len(), 5, "{caps:?}");
    let track = u.a.project.tracks.iter().position(|t| t.name == "Captions").unwrap();
    assert_eq!(track, u.a.project.tracks.len() - 1);
    assert_eq!(u.a.project.tracks[track].clips.len(), 5);
    // ones that overlap stay on that track
    u.a.add_caption(Some(vec![(0.0, 3.0, "a".into()), (2.0, 5.0, "b".into()), (2.0, 5.0, "c".into())]));
    assert!(u.a.project.tracks.iter().filter(|t| t.name != "Captions").all(|t| t.clips.iter().all(|c| !matches!(&c.content, ClipContent::Text(t) if t.caption))));
}

/// The shortcuts window opens with F1, reads the right way round and
/// closes with Esc.
#[test]
fn the_shortcuts_window_reads_well() {
    let mut u = User::new();
    u.key(Key::F1, NONE);
    u.wait(3);
    assert!(u.sees("Split"), "{:?}", u.seen.iter().map(|s| &s.0).collect::<Vec<_>>());
    // "Ctrl" stands left of "S" ("⌘" on a Mac)
    let ctrl: Vec<_> = u.seen.iter().filter(|s| s.0 == if cfg!(target_os = "macos") { "⌘" } else { "Ctrl" }).map(|s| s.1).collect();
    let s: Vec<_> = u.seen.iter().filter(|s| s.0 == "S").map(|s| s.1).collect();
    assert!(ctrl.iter().any(|c| s.iter().any(|s| (s.center().y - c.center().y).abs() < 4.0 && s.left() > c.right() && s.left() - c.right() < 40.0)), "{ctrl:?} {s:?}");
    u.key(Key::Escape, NONE);
    assert!(!u.a.show_shortcuts);
}

/// The picture stays where it is, whatever is selected.
#[test]
fn nothing_jumps_when_a_clip_is_selected() {
    let mut u = User::new();
    u.text("A", 0, 0.0, 5.0);
    u.wait(5);
    let (canvas, clip) = (u.a.canvas_rect, u.tl(2.0, 0));
    u.click(clip);
    u.wait(5);
    assert_eq!(u.a.canvas_rect, canvas);
    assert_eq!(u.tl(2.0, 0), clip, "the clip moved away from under the mouse");
    for tab in [LeftTab::Library, LeftTab::Annotations, LeftTab::Transitions, LeftTab::Behaviors, LeftTab::Animations, LeftTab::Zoom, LeftTab::Effects, LeftTab::Cursor, LeftTab::Audio, LeftTab::Narration] {
        u.a.left_tab = tab;
        u.wait(4);
        assert_eq!(u.a.canvas_rect, canvas, "changed by a tab");
    }
}

/// Double-clicking a text on the picture: type right away.
#[test]
fn double_click_a_text_to_change_it() {
    let mut u = User::new();
    let a = u.text("old", 0, 0.0, 5.0);
    let c = pos2(720.0, 330.0);
    u.wait(2);
    // (find it: it is in the middle of the canvas)
    let mid = u.a.canvas_rect.map(|r| r.center()).unwrap_or(c);
    u.mv(mid);
    for _ in 0..2 {
        u.button(PointerButton::Primary, true);
        u.button(PointerButton::Primary, false);
    }
    u.wait(3);
    assert_eq!(u.a.selected, Some(a));
    u.key(Key::A, CTRL);
    u.type_text("new");
    assert_eq!(u.words(a), "new");
}

/// A new project starts at the beginning of the timeline.
#[test]
fn a_new_project_is_in_view() {
    let mut u = User::new();
    u.text("far", 0, 500.0, 5.0);
    u.a.seek(502.0);
    u.wait(5);
    assert!(u.a.scroll_x > 100.0);
    u.a.saved = u.a.project.clone();
    u.key(Key::N, CTRL);
    assert_eq!((u.a.scroll_x, u.a.playhead), (0.0, 0.0));
}

/// F: the frozen picture is what was on the screen, pointer included, and
/// an edit elsewhere meanwhile doesn't matter.
#[test]
fn freezing_a_frame() {
    let dir = std::env::temp_dir().join(format!("camtux-freeze-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let v = dir.join("v.mp4");
    assert!(crate::media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "color=c=0x204080:s=320x180:r=10:d=3", "-vf", "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p", "-c:v", "libx264", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv"]).arg(&v).status().unwrap().success());
    let mut u = User::new();
    let m = crate::media::probe(&v, 500).unwrap();
    u.a.project.media.push(m);
    let mut c = u.a.project.make_clip(ClipContent::Media { media_id: 500 }, 0.0, 3.0);
    c.look.crop = [10.0, 0.0, 0.0, 0.0];
    let id = c.id;
    u.a.project.tracks[0].clips.push(c);
    u.a.selected = Some(id);
    u.a.playhead = 1.0;
    u.wait(2);
    u.key(Key::F, NONE);
    u.text("meanwhile", 1, 8.0, 1.0);
    for _ in 0..400 {
        if u.a.jobs.freeze.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
        u.wait(1);
    }
    assert!(u.a.error.is_none(), "{:?}", u.a.error);
    let f = u.a.project.clip(u.a.selected.unwrap()).unwrap().clone();
    assert_eq!((f.start, f.duration, f.look.crop[0]), (1.0, 3.0, 10.0));
    let pic = u.a.project.media(f.media_id().unwrap()).unwrap().clone();
    assert_eq!((pic.width, pic.height), (320, 180));
    let px = tiny_skia::Pixmap::load_png(&pic.path).unwrap().pixel(160, 90).unwrap();
    for (is, want) in [px.red(), px.green(), px.blue()].into_iter().zip([0x20i32, 0x40, 0x80]) {
        assert!((is as i32 - want).abs() <= 6, "{px:?}");
    }
    assert_eq!(u.a.project.tracks[0].clips.len(), 3);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A transition dragged from its panel lands on the end of the clip that
/// is nearest, a library item where it's dropped.
#[test]
fn dragging_from_the_panels() {
    let mut u = User::new();
    // (room for a row of tiles, whatever the font)
    u.size.y = 1200.0;
    u.wait(3);
    let id = u.text("one", 0, 1.0, 4.0);
    u.a.left_tab = LeftTab::Transitions;
    u.wait(5);
    // (a short name: long ones are shortened under the tile)
    let kind = crate::model::TransitionKind::ALL.iter().copied().filter(|k| *k != u.a.trans_kind).min_by_key(|k| k.label().len()).unwrap();
    let name = kind.label();
    u.a.trans_search = name.to_string();
    u.wait(3);
    let from = u.lowest(name).center() - egui::vec2(0.0, 30.0);
    u.drag(from, u.tl(4.6, 0));
    let c = u.a.project.clip(id).unwrap();
    assert!(c.trans_out.is_some_and(|t| t.kind == kind) && c.trans_in.is_none(), "{:?} {:?}; from {from:?} to {:?}, status {:?}, seen {:?}", c.trans_in, c.trans_out, u.tl(4.6, 0), u.a.status, u.seen);
    u.drag(from, u.tl(1.3, 0));
    assert!(u.a.project.clip(id).unwrap().trans_in.is_some());
    // on nothing: nothing
    let before = u.a.project.clone();
    u.drag(from, u.tl(8.0, 0));
    assert!(before == u.a.project);
    assert!(u.a.status.contains("Drop a transition on a clip"));
    // the library
    u.a.left_tab = LeftTab::Library;
    u.wait(5);
    let asset = crate::library::builtins().remove(0);
    u.a.lib_search = asset.name.clone();
    u.wait(3);
    let from = u.lowest(&asset.name).center() - egui::vec2(0.0, 30.0);
    let n = u.a.project.tracks.iter().map(|t| t.clips.len()).sum::<usize>();
    u.a.snapping = false;
    u.drag(from, u.tl(7.0, 0));
    let new: Vec<_> = u.a.project.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.id != id).cloned().collect();
    assert!(new.len() + 1 > n && !new.is_empty());
    let start = new.iter().map(|c| c.start).fold(f64::MAX, f64::min);
    assert!((start - 7.0).abs() < 0.1, "{start}");
}

/// The little bar of a zoom on the ruler: a click brings up its settings.
#[test]
fn a_zoom_on_the_ruler_can_be_clicked() {
    let mut u = User::new();
    u.text("one", 0, 0.0, 10.0);
    let z = u.a.project.new_id();
    u.a.project.zooms.push(ZoomKey { id: z, time: 3.0, ramp: 1.0, scale: 2.0, cx: 900.0, cy: 500.0, auto: false });
    u.wait(2);
    let m = u.a.tl_map.unwrap();
    let p = pos2(u.tl(3.5, 0).x, m.rect.top() + 23.0);
    u.click(p);
    assert_eq!(u.a.selected_zoom, Some(z));
    assert!(u.a.left_tab == LeftTab::Zoom);
    assert!((u.a.playhead - 4.0).abs() < 1e-6, "{}", u.a.playhead);
}

/// Every panel, for every kind of clip: nothing runs out of its side.
#[test]
fn nothing_is_cut_off_in_the_panels() {
    let dir = std::env::temp_dir().join(format!("camtux-panels-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let v = dir.join("screen.mp4");
    assert!(crate::media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=10:d=8", "-f", "lavfi", "-i", "sine=d=8", "-pix_fmt", "yuv420p"]).arg(&v).status().unwrap().success());
    std::fs::write(dir.join("cursor.json"), r#"{"layer":true,"samples":[[0.0,10.0,10.0,0,1],[1.0,50.0,50.0,1,1],[2.0,50.0,50.0,0,1]],"images":[]}"#).unwrap();
    let a = dir.join("a.wav");
    assert!(crate::media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "sine=d=8"]).arg(&a).status().unwrap().success());
    let mut u = User::new();
    for (i, f) in [(500, &v), (501, &a)] {
        let m = crate::media::probe(f, i).unwrap();
        u.a.project.media.push(m);
    }
    let mut ids = vec![None];
    for (n, m) in [500, 501].into_iter().enumerate() {
        let ti = u.a.project.add_track();
        let mut c = u.a.project.make_clip(ClipContent::Media { media_id: m }, n as f64 * 10.0, 8.0);
        c.speed = 1.0;
        ids.push(Some(c.id));
        u.a.project.tracks[ti].clips.push(c);
    }
    ids.push(Some(u.text("a title", 0, 20.0, 4.0)));
    for (n, k) in [ShapeKind::Arrow, ShapeKind::Rectangle, ShapeKind::Highlight, ShapeKind::Spotlight, ShapeKind::Blur].iter().enumerate() {
        let c = u.a.project.make_clip(ClipContent::Shape(ShapeAnn::new(*k)), 30.0 + n as f64 * 5.0, 4.0);
        ids.push(Some(c.id));
        u.a.project.tracks[1].clips.push(c);
    }
    u.a.add_marker();
    let mut bad = std::collections::BTreeSet::new();
    let names = ["Media", "Library", "Annotate", "Transitions", "Behaviors", "Animations", "Zoom", "Effects", "Cursor", "Audio", "Narration"];
    for (ti, tab) in [LeftTab::Media, LeftTab::Library, LeftTab::Annotations, LeftTab::Transitions, LeftTab::Behaviors, LeftTab::Animations, LeftTab::Zoom, LeftTab::Effects, LeftTab::Cursor, LeftTab::Audio, LeftTab::Narration].into_iter().enumerate() {
        for id in &ids {
            (u.a.left_tab, u.a.selected) = (tab, *id);
            u.wait(3);
            // everything in the list, also what is further down
            for _ in 0..12 {
                for (panel, r) in [("left", u.a.tools_rect), ("right", egui::Rect::from_min_max(pos2(1140.0, 60.0), pos2(1440.0, 560.0)))] {
                    for (s, t) in &u.seen {
                        if r.contains(t.left_center()) && t.right() > r.right() - 6.0 {
                            bad.insert(format!("{panel} {}: {s:?}", if panel == "left" { names[ti] } else { "Properties" }));
                        }
                    }
                }
                for at in [u.a.tools_rect.center(), pos2(1290.0, 300.0)] {
                    u.step(vec![Event::PointerMoved(at), Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -300.0), modifiers: NONE, source: egui::MouseWheelSource::Wheel, phase: egui::TouchPhase::Move }]);
                }
                u.wait(1);
            }
        }
    }
    assert!(bad.is_empty(), "cut off: {bad:#?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Beta findings: what a quick hand does.
#[test]
fn quick_hands() {
    let mut u = User::new();
    u.a.snapping = false;
    let id = u.text("one", 0, 1.0, 2.0);
    // grabbed, thrown and let go at once: it lands where it was let go
    let (a, b) = (u.tl(1.5, 0), u.tl(6.5, 0));
    let press = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: NONE };
    u.mv(a);
    u.step(vec![press(a, true)]);
    u.mv(a + (b - a) * 0.2);
    u.step(vec![Event::PointerMoved(b), press(b, false)]);
    u.t += 0.6;
    u.wait(2);
    let s = u.a.project.clip(id).unwrap().start;
    assert!((s - 6.0).abs() < 0.05, "landed at {s}");
    // Backspace and Esc in one go while searching: the clip stays
    u.a.left_tab = LeftTab::Transitions;
    u.wait(3);
    u.a.selected = Some(id);
    let at = u.seen.iter().find(|x| x.0.starts_with("Search")).expect("a search box").1.center();
    u.click(at);
    u.type_text("wip");
    assert_eq!(u.a.trans_search, "wip");
    let key = |key| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: NONE };
    u.step(vec![key(Key::Backspace), key(Key::Escape)]);
    u.wait(2);
    assert!(u.a.project.clip(id).is_some(), "deleted the clip");
    // Esc closes a menu
    let f = u.find("File");
    u.click(f);
    u.wait(2);
    assert!(u.sees("Open project"));
    u.key(Key::Escape, NONE);
    u.wait(3);
    assert!(!u.sees("Open project"));
    assert_eq!(u.a.selected, Some(id), "and does nothing else");
}

/// Numbers in Properties: a double-click means the whole number, Esc
/// leaves the old one.
#[test]
fn typing_numbers() {
    let mut u = User::new();
    let id = u.text("one", 0, 1.0, 4.0);
    u.a.selected = Some(id);
    u.wait(3);
    let at = u.beside("Start");
    u.mv(at);
    for down in [true, false, true, false] {
        u.button(PointerButton::Primary, down);
    }
    u.wait(2);
    u.type_text("2.5");
    u.key(Key::Enter, NONE);
    u.wait(2);
    assert!((u.a.project.clip(id).unwrap().start - 2.5).abs() < 1e-6, "{}", u.a.project.clip(id).unwrap().start);
    let at = u.beside("Start");
    u.click(at);
    u.type_text("7");
    u.key(Key::Escape, NONE);
    u.wait(2);
    assert!((u.a.project.clip(id).unwrap().start - 2.5).abs() < 1e-6);
    assert_eq!(u.a.selected, Some(id));
}

/// A track gets its name: the menu stays open while it's typed.
#[test]
fn naming_a_track() {
    let mut u = User::new();
    let at = u.find("Track 1");
    u.mv(at);
    for down in [true, false] {
        u.button(PointerButton::Secondary, down);
    }
    u.wait(3);
    assert!(u.sees("Rename"));
    u.key(Key::A, CTRL);
    u.type_text("Voice over");
    u.wait(2);
    assert!(u.sees("Rename"));
    u.key(Key::Enter, NONE);
    u.wait(3);
    assert_eq!(u.a.project.tracks[0].name, "Voice over");
    assert!(u.a.playing.is_none());
}

/// A range that was cut out can be pasted, everything in its place and
/// belonging together again.
#[test]
fn a_cut_range_can_be_pasted() {
    let mut u = User::new();
    let a = u.text("low", 0, 0.0, 10.0);
    let b = u.text("high", 1, 3.0, 2.0);
    for id in [a, b] {
        u.a.project.clip_mut(id).unwrap().link = 77;
    }
    u.a.range = Some((2.0, 6.0));
    let ctx = u.ctx.clone();
    u.a.cut(&ctx);
    assert!((u.a.project.duration() - 6.0).abs() < 1e-6);
    u.a.playhead = 20.0;
    u.a.paste();
    let mut new: Vec<_> = u.a.project.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.start >= 20.0 - 1e-6).cloned().collect();
    new.sort_by(|a, b| a.start.total_cmp(&b.start));
    assert_eq!(new.iter().map(|c| (c.start.round(), c.duration.round())).collect::<Vec<_>>(), vec![(20.0, 4.0), (21.0, 2.0)]);
    assert!(new[0].link == new[1].link && new[0].link != 77 && new[0].link != 0);
    // each on the track it came from
    assert!(new.iter().zip([0, 1]).all(|(c, ti)| u.a.project.find_clip(c.id).unwrap().0 == ti));
}

/// A file that is in use isn't taken away without a word.
#[test]
fn removing_a_used_file_asks() {
    let mut u = User::new();
    u.a.project.media.push(MediaItem { id: 900, path: "/nowhere/holiday.mp4".into(), kind: MediaKind::Video, duration: 5.0, width: 320, height: 180, has_audio: false, cursor_log: None, cursor_layer: false });
    let c = u.a.project.make_clip(ClipContent::Media { media_id: 900 }, 0.0, 5.0);
    u.a.project.tracks[0].clips.push(c);
    u.a.remove_sure = Some(900);
    u.wait(3);
    assert!(u.sees("is used once on the timeline"));
    let b = u.find("Cancel");
    u.click(b);
    assert_eq!((u.a.project.media.len(), u.a.uses(900)), (1, 1));
    // Esc is Cancel too, and nothing behind the question can be deleted
    u.a.selected = Some(u.a.project.tracks[0].clips[0].id);
    u.a.remove_sure = Some(900);
    u.wait(3);
    u.key(Key::Delete, NONE);
    u.key(Key::Escape, NONE);
    u.wait(2);
    assert_eq!((u.a.remove_sure, u.a.uses(900), u.a.selected.is_some()), (None, 1, true));
    u.a.remove_sure = Some(900);
    u.wait(3);
    let b = u.find("Remove it and its clip");
    u.click(b);
    assert_eq!((u.a.project.media.len(), u.a.uses(900)), (0, 0));
}

/// Two clicks in a row on something that adds: one of it.
#[test]
fn a_double_click_adds_one() {
    let mut u = User::new();
    u.size.y = 1200.0;
    u.a.left_tab = LeftTab::Annotations;
    u.wait(4);
    let b = u.find("T   Text callout");
    u.mv(b);
    for _ in 0..2 {
        u.button(PointerButton::Primary, true);
        u.button(PointerButton::Primary, false);
    }
    u.wait(3);
    assert_eq!(u.a.project.tracks.iter().map(|t| t.clips.len()).sum::<usize>(), 1);
    // and what is said about it goes away again
    u.a.status = "Added".into();
    u.wait(2);
    u.a.status_was.1 = Instant::now().checked_sub(std::time::Duration::from_secs(20)).unwrap();
    u.wait(2);
    assert_eq!(u.a.status, "");
    u.a.status = "Working…".into();
    u.wait(2);
    u.a.status_was.1 = Instant::now().checked_sub(std::time::Duration::from_secs(20)).unwrap();
    u.wait(2);
    assert_eq!(u.a.status, "Working…");
}

/// What was recorded together is split together, also with nothing
/// selected; it gets faster together, and smart focus's zooms with it.
#[test]
fn a_recording_stays_together() {
    let mut u = User::new();
    for (id, kind, log) in [(900, MediaKind::Video, true), (901, MediaKind::Audio, false)] {
        u.a.project.media.push(MediaItem { id, path: format!("/nowhere/{id}").into(), kind, duration: 10.0, width: 320, height: 180, has_audio: true, cursor_log: log.then(|| "/nowhere/cursor.json".into()), cursor_layer: false });
        let mut c = u.a.project.make_clip(ClipContent::Media { media_id: id }, 0.0, 10.0);
        c.link = 77;
        u.a.project.tracks[(id - 900) as usize].clips.push(c);
    }
    u.a.selected = None;
    u.a.playhead = 4.0;
    u.wait(2);
    u.key(Key::S, NONE);
    let links = |u: &User| -> Vec<Vec<Id>> { u.a.project.tracks.iter().map(|t| t.clips.iter().map(|c| c.link).collect()).collect() };
    let l = links(&u);
    assert_eq!((l[0].len(), l[1].len()), (2, 2));
    assert!(l[0] == l[1] && l[0][0] != l[0][1], "{l:?}");
    // a zoom in the first piece, one in the second
    for t in [2.0, 6.0] {
        let id = u.a.project.new_id();
        u.a.project.zooms.push(crate::model::ZoomKey { id, time: t, ramp: 0.6, scale: 1.8, cx: 100.0, cy: 100.0, auto: true });
    }
    u.a.selected = Some(u.a.project.tracks[0].clips[0].id);
    u.a.left_tab = LeftTab::Audio;
    u.size.y = 1600.0;
    u.wait(4);
    let b = u.find("200%");
    u.click(b);
    u.wait(2);
    let at: Vec<(f64, f64)> = u.a.project.tracks.iter().take(2).flat_map(|t| &t.clips).map(|c| (c.start, c.speed)).collect();
    assert_eq!(at, [(0.0, 2.0), (2.0, 1.0), (0.0, 2.0), (2.0, 1.0)]);
    assert_eq!(u.a.project.zooms.iter().map(|z| z.time).collect::<Vec<_>>(), [1.0, 4.0]);
    // moved: the zooms of the piece that moves go along, the others stay
    let second = u.a.project.tracks[0].clips[1].id;
    assert!(u.a.project.move_linked(second, 7.0, 0));
    assert_eq!(u.a.project.zooms.iter().map(|z| z.time).collect::<Vec<_>>(), [1.0, 9.0]);
    // a new link never is one that is in use
    u.a.project.tracks[0].clips[0].link = 5000;
    u.a.project.next_id = 1;
    u.a.project.validate();
    assert!(u.a.project.next_id > 5000);
}

/// Undo while a frame is being frozen means: don't.
#[test]
fn freezing_can_be_called_off() {
    let mut u = User::new();
    let id = u.text("one", 0, 0.0, 3.0);
    let (_tx, rx) = channel();
    u.a.jobs.freeze = Some(crate::extras::Freeze { clips: vec![], main: id, t: 1.0, secs: 3.0, rx });
    u.wait(1);
    u.key(Key::Z, CTRL);
    assert!(u.a.jobs.freeze.is_none());
    assert!(u.a.project.clip(id).is_some(), "nothing else is undone");
}

/// Every "?" opens the page about its panel, in a window of any size, and
/// never on top of itself.
#[test]
fn every_help_mark_opens_its_page() {
    let mut u = User::new();
    let id = u.text("hello", 0, 0.0, 4.0);
    u.a.set_tutorial(true);
    for size in [egui::vec2(1920.0, 1080.0), egui::vec2(1440.0, 900.0), egui::vec2(1280.0, 720.0), egui::vec2(960.0, 600.0)] {
        u.size = size;
        u.a.selected = Some(id);
        u.wait(4);
        for tab in [LeftTab::Media, LeftTab::Library, LeftTab::Annotations, LeftTab::Transitions, LeftTab::Behaviors, LeftTab::Animations, LeftTab::Zoom, LeftTab::Effects, LeftTab::Cursor, LeftTab::Audio, LeftTab::Narration] {
            u.a.left_tab = tab;
            u.a.guide = None;
            u.wait(3);
            let marks: Vec<egui::Rect> = u.seen.iter().filter(|x| x.0 == "?").map(|x| x.1).collect();
            assert_eq!(marks.len(), 3, "{size}");
            for m in marks {
                u.a.guide = None;
                u.click(m.center());
                u.wait(2);
                assert!(u.a.guide.is_some(), "{size}: nothing opened at {m:?}");
                let w = u.a.guide.as_ref().unwrap().shown;
                assert!(!w.intersects(m), "{size}: {w:?} covers {m:?}");
                assert!(w.left() >= -1.0 && w.top() >= -1.0 && w.right() <= size.x + 1.0 && w.bottom() <= size.y + 1.0, "{size}: {w:?} is not all on the screen");
            }
        }
    }
    // the one in the first question works too
    u.a.guide = None;
    u.a.set_tutorial(false);
    u.a.ask_tutorial = true;
    u.size = egui::vec2(1440.0, 900.0);
    u.wait(4);
    u.click(u.find("?"));
    assert!(u.a.guide.is_some() && u.a.tutorial && !u.a.ask_tutorial);
}

/// Properties of another clip begin at the top.
#[test]
fn properties_begin_at_the_top() {
    let mut u = User::new();
    let (a, b) = (u.text("one", 0, 0.0, 4.0), u.text("two", 0, 5.0, 4.0));
    u.size = egui::vec2(1280.0, 720.0);
    u.a.selected = Some(a);
    u.wait(4);
    let top = u.find("Properties").y;
    u.mv(pos2(1150.0, 300.0));
    for _ in 0..12 {
        u.step(vec![Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -80.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: NONE }]);
    }
    u.wait(20);
    assert!(!u.seen.iter().any(|x| x.0 == "Properties" && (x.1.center().y - top).abs() < 2.0), "it scrolled");
    u.a.selected = Some(b);
    u.wait(3);
    assert!((u.find("Properties").y - top).abs() < 2.0);
}

/// What is put on top near the end of a video doesn't make it longer.
#[test]
fn callouts_end_with_the_video() {
    let mut u = User::new();
    let pic = u.a.project.new_id();
    u.a.project.media.push(MediaItem { id: pic, path: "/tmp/none.png".into(), kind: MediaKind::Image, duration: 6.0, width: 100, height: 100, has_audio: false, cursor_log: None, cursor_layer: false });
    let c = u.a.project.make_clip(ClipContent::Media { media_id: pic }, 0.0, 6.0);
    u.a.project.tracks[0].clips.push(c);
    let last = |u: &User| u.a.selected.and_then(|id| u.a.project.clip(id)).map(|c| (c.start, c.end())).unwrap();
    for (at, want) in [(0.0, (0.0, 5.0)), (3.57, (3.57, 6.0)), (5.6, (5.0, 6.0)), (6.0, (6.0, 11.0))] {
        u.a.playhead = at;
        u.a.add_annotation(ClipContent::Text(TextAnn::default()));
        let got = last(&u);
        assert!((got.0 - want.0).abs() < 1e-6 && (got.1 - want.1).abs() < 1e-6, "at {at}: {got:?}");
        u.a.delete_selection();
    }
    u.a.playhead = 4.5;
    u.a.add_caption(None);
    assert_eq!(last(&u).1, 6.0);
    for a in crate::library::builtins() {
        let n = u.a.project.clone();
        u.a.add_asset_at(&a, 3.0, None);
        assert!(u.a.project.duration() <= 6.0 + 1e-6 || a.clips.iter().any(|(_, c)| c.start + 0.5 >= 3.0), "{} goes on until {}", a.name, u.a.project.duration());
        u.a.project = n;
    }
}

/// Two windows, one project: nobody's work is lost without a question.
#[test]
fn a_file_changed_elsewhere_is_not_overwritten() {
    let d = std::env::temp_dir().join(format!("camtux-clash-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let f = d.join("p.camtux");
    let mut u = User::new();
    u.text("mine", 0, 0.0, 4.0);
    u.a.project.save(&f).unwrap();
    u.a.open_path(&f);
    assert!(u.a.path.as_ref() == Some(&f) && u.a.clash.is_none());
    let id = u.a.project.tracks[0].clips[0].id;
    let set = |u: &mut User, s: f64| u.a.project.clip_mut(id).unwrap().duration = s;
    // saving again and again is no clash, nor is a file that was only touched
    set(&mut u, 5.0);
    assert!(u.a.save(false));
    std::fs::write(&f, std::fs::read(&f).unwrap()).unwrap();
    set(&mut u, 6.0);
    assert!(u.a.save(false));
    // somebody else saves it
    let mut other = Project::load(&f).unwrap();
    other.clip_mut(id).unwrap().duration = 9.0;
    other.save(&f).unwrap();
    set(&mut u, 7.0);
    assert!(!u.a.save(false));
    u.wait(3);
    assert!(u.sees("was changed on the disk"));
    assert_eq!(Project::load(&f).unwrap().clip(id).unwrap().duration, 9.0);
    u.click(u.find("Cancel"));
    assert!(u.a.clash.is_none() && u.a.dirty());
    assert!(!u.a.save(false));
    u.wait(3);
    u.click(u.find("Reload"));
    assert_eq!(u.a.project.clip(id).unwrap().duration, 9.0);
    other.clip_mut(id).unwrap().duration = 3.0;
    other.save(&f).unwrap();
    set(&mut u, 8.0);
    assert!(!u.a.save(false));
    u.wait(3);
    u.click(u.find("Overwrite"));
    assert!(!u.a.dirty() && Project::load(&f).unwrap().clip(id).unwrap().duration == 8.0);
    // it is this window's until another project is opened
    assert!(!u.a.open_elsewhere(&f));
    let sign = u.a.mine.take();
    assert!(sign.is_some() && u.a.open_elsewhere(&f), "another window has it");
    u.a.reset_with(Project::default(), None);
    u.a.open_path(&f);
    u.wait(3);
    assert!(u.sees("is open in another CamTux window") && u.a.path.is_none());
    u.click(u.find("Don't open it here"));
    assert!(u.a.path.is_none());
    drop(sign);
    u.a.open_path(&f);
    assert!(u.a.clash.is_none() && u.a.path.as_ref() == Some(&f));
    std::fs::remove_dir_all(&d).unwrap();
}

/// Several exports, one after the other: parts between markers, another
/// project, one that is called off, and one that can't be made.
#[test]
fn exports_wait_for_their_turn() {
    if !crate::media::tool_available("ffmpeg") {
        return;
    }
    let d = std::env::temp_dir().join(format!("camtux-queue-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let mut u = User::new();
    u.text("one", 0, 0.0, 2.0);
    u.a.project.width = 320;
    u.a.project.height = 180;
    let order = |u: &User, name: &str, range| queue::Order { project: u.a.project.clone(), out: d.join(name), kind: ExportKind::Mp4 { crf: 30 }, range, scale: 1.0, loud: None, engines: crate::export::Engines::Software };
    let all = vec![order(&u, "a.mp4", Some((0.0, 1.0))), order(&u, "nowhere/b.mp4", None), order(&u, "c.mp4", None), order(&u, "d.mp4", None)];
    u.a.enqueue(all);
    assert!(u.a.exporting() && u.a.queue.len() == 3);
    u.wait(2);
    assert!(u.sees("Exporting 1 of 4") && u.sees("d.mp4"));
    // editing goes on, and what is added later comes last
    u.a.project.background = [255, 0, 0, 255];
    let late = order(&u, "e.mp4", Some((0.0, 0.5)));
    u.a.enqueue(vec![late]);
    let i = u.a.queue.iter().position(|o| o.out.ends_with("d.mp4")).unwrap();
    u.a.queue.remove(i);
    let t = Instant::now();
    while u.a.exporting() {
        assert!(t.elapsed().as_secs() < 90);
        u.wait(1);
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    u.wait(2);
    assert!(u.sees("Exports finished"));
    let how: Vec<bool> = u.a.exported.iter().map(|d| d.result.is_ok()).collect();
    assert_eq!(how, [true, false, true]);
    for (f, secs) in [("a.mp4", 1.0), ("c.mp4", 2.0), ("e.mp4", 0.5)] {
        let m = media::probe(&d.join(f), 1).unwrap();
        assert!((m.duration - secs).abs() < 0.1, "{f}: {}", m.duration);
    }
    assert!(!d.join("d.mp4").exists());
    let red = |f: &str| media::grab_frame(&d.join(f), 0.1, 32, 18).unwrap().2[0] > 200;
    assert!(red("e.mp4") && !red("c.mp4"), "each is as the project was when it was added");
    u.click(u.find("Close"));
    assert!(u.a.export_job.is_none() && u.a.exported.is_empty());
    // all of them called off
    let (a, b) = (order(&u, "f.mp4", None), order(&u, "g.mp4", None));
    u.a.enqueue(vec![a, b]);
    u.a.cancel_exports();
    let t = Instant::now();
    while u.a.exporting() {
        assert!(t.elapsed().as_secs() < 20);
        u.wait(1);
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    assert!(!d.join("g.mp4").exists() && std::fs::read_dir(&d).unwrap().flatten().all(|f| !f.file_name().to_string_lossy().contains("part")));
    std::fs::remove_dir_all(&d).unwrap();
}

/// Other keys: chosen in the settings by pressing them, and then they work,
/// also in the menus and in the F1 window.
#[test]
fn keys_are_chosen_by_pressing_them() {
    let mut u = User::new();
    let id = u.text("One", 0, 0.0, 4.0);
    u.a.settings = Some(settings::Page::Keys);
    u.wait(4);
    let row = |u: &User, label: &str, key: &str| {
        let l = u.seen.iter().find(|s| s.0 == label).unwrap_or_else(|| panic!("no {label} in {:?}", u.seen.iter().map(|s| &s.0).collect::<Vec<_>>())).1;
        u.seen.iter().find(|s| s.0 == key && (s.1.center().y - l.center().y).abs() < 6.0).unwrap_or_else(|| panic!("no {key} beside {label}")).1.center()
    };
    let p = row(&u, "Play / pause", "Space");
    u.click(p);
    u.wait(2);
    assert!(u.sees("Press a key…"));
    // one that something else has: asked first
    u.key(Key::K, NONE);
    u.wait(2);
    assert!(u.sees("K is “Stop” already.") && crate::keymap::shown("play") == "Space" && u.a.playing.is_none());
    // one that is free (Shift goes down before it)
    u.key(Key::ShiftLeft, NONE);
    u.wait(2);
    assert!(u.sees("K is “Stop” already."));
    u.key(Key::P, SHIFT);
    u.wait(2);
    assert_eq!(crate::keymap::of("play").iter().map(|b| b.plain()).collect::<Vec<_>>(), ["Shift+P"]);
    assert!(u.a.playing.is_none() && !u.sees("Press a key…"));
    // Esc while choosing changes nothing, and the window stays
    let p = row(&u, "Stop", "K");
    u.click(p);
    u.key(Key::Escape, NONE);
    u.wait(2);
    assert!(u.a.settings.is_some() && crate::keymap::shown("kstop") == "K");
    u.key(Key::Escape, NONE);
    u.wait(2);
    assert!(u.a.settings.is_none());
    // the old key does nothing now, the new one plays
    u.key(Key::Space, NONE);
    assert!(u.a.playing.is_none());
    u.key(Key::P, SHIFT);
    assert!(u.a.playing.is_some());
    u.key(Key::K, NONE);
    assert!(u.a.playing.is_none());
    // the editor behind the settings doesn't get them (Lisa lost a clip)
    u.a.click_clip(id, Default::default());
    for page in [settings::Page::General, settings::Page::Keys] {
        u.a.settings = Some(page);
        u.wait(3);
        u.key(Key::Delete, NONE);
        u.key(Key::S, NONE);
        assert!(u.a.project.clip(id).is_some() && u.a.settings.is_some());
    }
    // while a key is being chosen, another page: it is over
    u.a.settings = Some(settings::Page::Keys);
    u.wait(4);
    let p = row(&u, "Stop", "K");
    u.click(p);
    u.a.settings = Some(settings::Page::General);
    u.wait(3);
    u.key(Key::B, NONE);
    assert!(crate::keymap::shown("kstop") == "K" && u.a.choosing.is_none());
    u.a.settings = None;
    u.wait(2);
    assert!(crate::keymap::refused("split", crate::keymap::parse("Ctrl+V").unwrap()).is_some());
    // a key of the clipboard for something else, and copying on another one
    crate::keymap::choose("split", crate::keymap::parse("Ctrl+C"));
    crate::keymap::choose("copy", crate::keymap::parse("Ctrl+K"));
    u.a.click_clip(id, Default::default());
    u.a.playhead = 2.0;
    u.step(vec![Event::Copy]);
    assert_eq!(u.a.project.tracks[0].clips.len(), 2);
    assert!(u.a.clipboard.is_empty());
    u.key(Key::K, CTRL);
    assert_eq!(u.a.clipboard.len(), 1);
    // saving works while typing, on a letter it wouldn't
    u.key(Key::F1, NONE);
    u.wait(3);
    assert!(u.a.show_shortcuts && u.sees("Choose other keys…"));
}

/// The settings window: everything in it is there, and stays on the screen.
#[test]
fn the_settings_window() {
    let mut u = User::new();
    for size in [egui::vec2(1440.0, 900.0), egui::vec2(1000.0, 620.0)] {
        u.size = size;
        for page in [settings::Page::General, settings::Page::Keys] {
            u.a.settings = Some(page);
            u.wait(6);
            let title = u.seen.iter().find(|s| s.0 == "Settings").expect("its title").1;
            assert!(title.top() >= 0.0 && title.right() <= size.x, "{title:?}");
            assert!(u.sees(if page == settings::Page::Keys { "Click a key, then press the new one." } else { "Where they" }) || page == settings::Page::General);
        }
    }
    assert_eq!(u.a.autosave_secs(), 15);
    u.a.autosave_every = 100_000;
    assert_eq!(u.a.autosave_secs(), 300);
}

/// Export presets: made, changed, found again, and right for other projects.
#[test]
fn export_presets_of_ones_own() {
    let mut u = User::new();
    u.text("One", 0, 0.0, 4.0);
    u.a.open_export_dialog();
    u.wait(4);
    assert!(u.sees("My own settings"), "{:?}", u.seen.iter().map(|s| &s.0).collect::<Vec<_>>());
    {
        let d = u.a.export_dialog.as_mut().unwrap();
        (d.short, d.crf) = (Some(720), 26);
    }
    let p = u.find("Save…");
    u.click(p);
    u.wait(3);
    u.type_text("School");
    u.key(Key::Enter, NONE);
    u.wait(3);
    assert!(u.a.export_presets.list.iter().any(|p| p.name == "School") && u.sees("School"));
    // changed: it says so
    u.a.export_dialog.as_mut().unwrap().fit_mb = 16;
    u.wait(3);
    assert!(u.sees("School (changed)"));
    // one of CamTux's own, then back
    let p = u.find("School (changed)");
    u.click(p);
    u.wait(3);
    let p = u.find("YouTube 4K");
    u.click(p);
    u.wait(4);
    let d = u.a.export_dialog.clone().unwrap();
    assert_eq!((d.kind, d.short, d.crf, d.normalize, d.fit_mb), (0, Some(2160), 18, true, 0));
    assert!(u.sees("YouTube 4K") && !u.sees("School (changed)"));
    // what it does can be seen and changed, and kept as one's own
    u.a.export_dialog.as_mut().unwrap().crf = 24;
    u.wait(3);
    let p = u.find("Save…");
    assert!(u.sees("YouTube 4K (changed)"));
    u.click(p);
    u.wait(3);
    u.type_text("Smaller 4K");
    u.key(Key::Enter, NONE);
    u.wait(3);
    assert!(u.sees("Smaller 4K") && u.a.export_presets.list.len() == 2);
    let _ = u.a.export_presets.remove("Smaller 4K");
    u.wait(3);
    let p = u.find("YouTube 4K (changed)");
    u.click(p);
    u.wait(3);
    let p = u.find("School");
    u.click(p);
    u.wait(3);
    let d = u.a.export_dialog.clone().unwrap();
    assert_eq!((d.from, d.short, d.crf, d.fit_mb), (None, Some(720), 26, 0));
    // the same height for every project
    let tall = Project { width: 1080, height: 1920, ..Default::default() };
    assert!((d.size(&tall) - 720.0 / 1080.0).abs() < 1e-6 && (d.size(&Project { width: 3840, height: 2160, ..Default::default() }) - 1.0 / 3.0).abs() < 1e-6);
    assert!(matches!(ExportDialog { fit_mb: 16, ..d.clone() }.kind(), ExportKind::Fit { bytes: 16_000_000, most: 720 }));
    // people's own settings come back after a look at the others
    u.a.export_presets.leave();
    {
        let d = u.a.export_dialog.as_mut().unwrap();
        (d.short, d.crf, d.only_range) = (Some(480), 30, false);
    }
    u.wait(3);
    for (from, to) in [("My own settings", "YouTube 4K"), ("YouTube 4K", "School"), ("School", "My own settings")] {
        let p = u.find(from);
        u.click(p);
        u.wait(3);
        let p = u.find(to);
        u.click(p);
        u.wait(4);
    }
    let own = u.a.export_dialog.clone().unwrap();
    assert_eq!((own.from, own.short, own.crf, own.normalize), (None, Some(480), 30, false));
    let _ = u.a.export_presets.remove("School");
    // what an older CamTux remembered: the same comes out of it
    for p in export::Preset::ALL {
        let mut old = ExportDialog { preset: Some(p), kind: 3, ..d.clone() };
        presets::Keep::tidy(&mut old);
        let q = Project { width: 2560, height: 1440, ..Default::default() };
        let (project, kind, scale) = p.plan(&q, old.framing);
        let new = old.shape(&q);
        assert!(old.as_it_came() && old.preset.is_none() && (new.width, new.height) == (project.width, project.height), "{p:?}");
        assert_eq!(format!("{:?}", old.kind()), format!("{kind:?}"), "{p:?}");
        assert!(old.fit_mb > 0 || (old.size(&new) - scale).abs() < 1e-4, "{p:?}");
    }
}

/// A sound effect for a recording whose picture is selected goes to its
/// sound; only the picked one is asked when it was picked with Alt.
#[test]
fn a_sound_effect_finds_the_sound() {
    let mut u = User::new();
    u.a.project.add_track();
    for (id, kind, sound) in [(1, MediaKind::Video, false), (2, MediaKind::Audio, true), (3, MediaKind::Audio, true)] {
        u.a.project.media.push(MediaItem { id, path: format!("/r/{id}.mp4").into(), kind, duration: 9.0, width: 640, height: 360, has_audio: sound, cursor_log: None, cursor_layer: false });
    }
    let ids: Vec<Id> = (0..3)
        .map(|i| {
            let mut c = u.a.project.make_clip(ClipContent::Media { media_id: i as Id + 1 }, 0.0, 9.0);
            c.link = 77;
            let id = c.id;
            u.a.project.tracks[i].clips.push(c);
            id
        })
        .collect();
    let fx = |u: &User| ids.iter().map(|i| u.clip(*i).audio_fx != AudioFx::default()).collect::<Vec<_>>();
    u.a.click_clip(ids[0], Default::default());
    let sel = u.a.selection();
    u.a.apply_effect(crate::effects::Effect::Sound(0), &sel);
    assert_eq!(fx(&u), [false, true, true]);
    // one of the sounds: only that one
    u.a.project.clip_mut(ids[2]).unwrap().audio_fx = Default::default();
    u.a.project.clip_mut(ids[1]).unwrap().audio_fx = Default::default();
    u.a.apply_effect(crate::effects::Effect::Sound(0), &ids[1..2]);
    assert_eq!(fx(&u), [false, true, false]);
}

/// Closing the window during the countdown calls the recording off, and a
/// size that people chose stays with their first recording.
#[test]
fn a_first_recording_in_a_size_of_ones_own() {
    let dir = std::env::temp_dir().join(format!("camtux-ownsize-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let v = dir.join("screen.mp4");
    assert!(media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "color=red:s=640x360:r=30:d=2", "-c:v", "libx264", "-pix_fmt", "yuv420p"]).arg(&v).status().unwrap().success());
    let mut u = User::new();
    for own in [true, false] {
        u.a.project = Project::default();
        u.a.project.resize_canvas(1080, 1920);
        u.a.own_size = own;
        let take = record::Take { source: record::Source::Screen, file: v.clone(), offset: 0.0, speed: 1.0 };
        u.a.place_recording(Arrived { dir: dir.clone(), takes: vec![(take, media::probe(&v, 1).map_err(|e| e.to_string()))], begins: 0.0, fps: 30 });
        assert_eq!((u.a.project.width, u.a.project.height), if own { (1080, 1920) } else { (640, 360) });
        assert_eq!(u.a.project.tracks.iter().map(|t| t.clips.len()).sum::<usize>(), 1);
    }
    // over before the countdown was: no crumb of it on the timeline
    u.a.project = Project::default();
    let take = record::Take { source: record::Source::Screen, file: v.clone(), offset: 0.0, speed: 1.0 };
    u.a.rec_report = vec!["Screen kept stopping".into()];
    u.a.place_recording(Arrived { dir: dir.clone(), takes: vec![(take.clone(), media::probe(&v, 1).map_err(|e| e.to_string()))], begins: 2.3, fps: 30 });
    assert!(u.a.rec_report.is_empty() && u.a.error.as_ref().is_some_and(|e| e.contains("Screen kept stopping")), "{:?}", u.a.error);
    assert!(u.a.project.tracks.iter().all(|t| t.clips.is_empty()) && u.a.project.media.is_empty() && u.a.error.as_ref().is_some_and(|e| e.contains("over before")));
    // only the screen was: the sound is there, no empty track, and it is told
    u.a.error = None;
    let s = dir.join("late.wav");
    assert!(media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "sine=d=6"]).arg(&s).status().unwrap().success());
    let sound = record::Take { source: record::Source::Microphone, file: s.clone(), offset: 0.0, speed: 1.0 };
    u.a.place_recording(Arrived { dir: dir.clone(), takes: vec![(take, media::probe(&v, 1).map_err(|e| e.to_string())), (sound, media::probe(&s, 2).map_err(|e| e.to_string()))], begins: 2.3, fps: 30 });
    assert_eq!((u.a.project.media.len(), u.a.project.tracks.iter().filter(|t| t.name == record::Source::Screen.label()).count()), (1, 0));
    assert!(u.a.error.as_ref().is_some_and(|e| e.contains("Screen: that had stopped")), "{:?}", u.a.error);
    let _ = std::fs::remove_dir_all(&dir);
}

/// What was recorded during the countdown is there, but not shown: picture
/// and sound begin together where it was over.
#[test]
fn a_recording_begins_where_the_countdown_ends() {
    let dir = std::env::temp_dir().join(format!("camtux-begins-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (v, a) = (dir.join("screen.mp4"), dir.join("mic.wav"));
    assert!(media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "color=red:s=640x360:r=30:d=6", "-c:v", "libx264", "-pix_fmt", "yuv420p"]).arg(&v).status().unwrap().success());
    assert!(media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "sine=d=7"]).arg(&a).status().unwrap().success());
    let mut u = User::new();
    let take = |source, file: &PathBuf, offset| (record::Take { source, file: file.clone(), offset, speed: 1.0 }, media::probe(file, 1).map_err(|e| e.to_string()));
    u.a.place_recording(Arrived { dir: dir.clone(), takes: vec![take(record::Source::Microphone, &a, 0.0), take(record::Source::Screen, &v, 0.9)], begins: 2.0, fps: 30 });
    let mut got: Vec<(f64, f64, f64)> = u.a.project.tracks.iter().flat_map(|t| &t.clips).map(|c| (c.start, c.src_in, c.end())).collect();
    got.sort_by(|a, b| a.1.total_cmp(&b.1));
    assert_eq!(got.len(), 2);
    for (g, w) in got.iter().zip([(0.0, 1.1, 4.9), (0.0, 2.0, 5.0)]) {
        assert!((g.0 - w.0).abs() < 0.02 && (g.1 - w.1).abs() < 0.02 && (g.2 - w.2).abs() < 0.1, "{got:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Another folder for working files: the old one is remembered, so that it is
/// emptied at the next start.
#[test]
fn the_old_working_folder_is_remembered() {
    let mut u = User::new();
    let d = std::env::temp_dir().join(format!("camtux-workdir-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    u.a.settings = Some(settings::Page::General);
    u.wait(3);
    assert!(u.a.caches_left.is_empty());
    media::work_folder(&d).unwrap();
    u.a.cache_dir = Some(d.clone());
    u.wait(2);
    assert_eq!(u.a.caches_left, [media::cache_dir()]);
    // one that is still to be emptied stays noted, next to the new one
    u.a.caches_left.insert(0, d.join("old"));
    u.wait(2);
    assert_eq!(u.a.caches_left, [d.join("old"), media::cache_dir()]);
    u.a.cache_dir = None;
    u.wait(2);
    assert_eq!(u.a.caches_left, [d.join("old")]);
    // (0.19.0 knew one)
    let s: Settings = serde_json::from_str("{\"cache_left\": \"/one\", \"caches_left\": [\"/two\"]}").unwrap();
    assert_eq!(s.folders_left(), [PathBuf::from("/two"), "/one".into()]);
    let _ = std::fs::remove_dir_all(&d);
}

/// The window that was to be recorded has been closed: it says so, and
/// nothing begins.
#[test]
fn a_window_that_is_gone_is_not_recorded() {
    let mut u = User::new();
    let gone = || Some(super::recording::OneWindow::at(u64::MAX, (10, 20, 640, 480)));
    u.a.rec_window = gone();
    u.a.begin_recording();
    assert!(matches!(u.a.rec_state, RecState::Idle) && u.a.rec_at.is_none() && u.a.rec_window.is_none());
    assert!(u.a.rec_dialog && u.a.error.as_ref().is_some_and(|e| e.contains("isn't there any more")));
    // without the screen it doesn't matter
    u.a.error = None;
    (u.a.rec_window, u.a.rec_settings.record_screen) = (gone(), false);
    u.a.begin_recording();
    assert!(matches!(u.a.rec_state, RecState::Countdown(_)) && u.a.error.is_none());
    u.key(Key::Escape, NONE);
    // closed while it counts: nothing is recorded, and it says so
    u.a.error = None;
    (u.a.rec_settings.record_screen, u.a.rec_dialog) = (true, false);
    u.a.rec_state = RecState::Countdown(Instant::now() + std::time::Duration::from_secs(3));
    u.a.rec_window = gone();
    u.a.rec_at = Some(Instant::now());
    u.wait(1);
    assert!(matches!(u.a.rec_state, RecState::Idle) && u.a.rec_rx.is_none() && u.a.error.is_some() && u.a.rec_dialog);
    // a preset says itself what is recorded
    u.a.rec_window = gone();
    u.a.rec_settings.region = record::Region::Screen(0);
    let s = u.a.rec_settings.clone();
    u.a.rec_presets.keep("Full", &s).unwrap();
    assert!(u.a.to_record().region == record::Region::Area(10, 20, 640, 480) && u.a.rec_settings.region == record::Region::Screen(0));
    u.a.use_preset("Full");
    assert_eq!(u.a.to_record().region, record::Region::Screen(0));
}
