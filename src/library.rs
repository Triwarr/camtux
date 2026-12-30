//! The Library: ready-made, animated assets (titles, lower thirds, calls to
//! action…) plus the user's own saved clip groups. All built-in designs are
//! original to CamTux.

use crate::model::{Clip, ClipContent, MediaItem, Project, ShapeAnn, ShapeKind, TextAnn, Xform};
use crate::motion::{BehaviorPreset, Stage};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// A reusable group of clips. `layer` 0 is the bottom track of the group.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Asset {
    pub name: String,
    pub category: String,
    /// Canvas size the asset was designed for (positions scale to fit).
    pub canvas: (u32, u32),
    pub clips: Vec<(usize, Clip)>,
    #[serde(default)]
    pub media: Vec<MediaItem>,
    /// Built-in (not saved on disk).
    #[serde(skip)]
    pub builtin: bool,
    #[serde(skip)]
    pub file: Option<PathBuf>,
}

impl Asset {
    pub fn duration(&self) -> f64 {
        self.clips.iter().map(|(_, c)| c.end()).fold(0.0, f64::max)
    }
    pub fn key(&self) -> String {
        format!("{}/{}", if self.builtin { "b" } else { "u" }, self.name)
    }
}

const ACCENT: [u8; 4] = [46, 204, 170, 255];
const WARM: [u8; 4] = [255, 138, 61, 255];
const DARK: [u8; 4] = [16, 20, 30, 235];
const WHITE: [u8; 4] = [255, 255, 255, 255];
const MUTED: [u8; 4] = [178, 188, 206, 255];
const CLEAR: [u8; 4] = [0, 0, 0, 0];

fn text(s: &str, size: f32, color: [u8; 4], bg: [u8; 4], pad: f32, corner: f32) -> ClipContent {
    ClipContent::Text(TextAnn { text: s.into(), family: "sans-serif:bold".into(), size, color, background: bg, padding: pad, corner, ..Default::default() })
}

fn rect(w: f32, h: f32, fill: [u8; 4]) -> ClipContent {
    ClipContent::Shape(ShapeAnn { fill, stroke: CLEAR, stroke_width: 0.0, w, h, ..ShapeAnn::new(ShapeKind::Rectangle) })
}

struct Builder {
    p: Project,
    clips: Vec<(usize, Clip)>,
}

impl Builder {
    fn new() -> Self {
        Builder { p: Project { width: 1920, height: 1080, ..Default::default() }, clips: vec![] }
    }
    #[allow(clippy::too_many_arguments)]
    fn add(&mut self, layer: usize, content: ClipContent, at: (f32, f32), start: f64, dur: f64, beh: Option<BehaviorPreset>) -> &mut Clip {
        let mut c = self.p.make_clip(content, start, dur);
        c.xform = Xform { cx: at.0, cy: at.1, scale: 1.0, rotation: 0.0 };
        c.behavior = beh.map(|b| b.behavior());
        self.clips.push((layer, c));
        &mut self.clips.last_mut().unwrap().1
    }
    fn done(self, name: &str, category: &str) -> Asset {
        Asset { name: name.into(), category: category.into(), canvas: (1920, 1080), clips: self.clips, media: vec![], builtin: true, file: None }
    }
}

/// The built-in library.
pub fn builtins() -> Vec<Asset> {
    use BehaviorPreset as B;
    let mut v = vec![];

    let mut b = Builder::new();
    b.add(0, rect(1920.0, 1080.0, [14, 18, 28, 255]), (960.0, 540.0), 0.0, 5.0, Some(B::Fade));
    b.add(1, text("Your title", 120.0, WHITE, CLEAR, 0.0, 0.0), (960.0, 490.0), 0.2, 4.8, Some(B::PopUp));
    b.add(2, text("A short subtitle", 46.0, MUTED, CLEAR, 0.0, 0.0), (960.0, 620.0), 0.5, 4.5, Some(B::Shift));
    v.push(b.done("Title card", "Titles"));

    let mut b = Builder::new();
    b.add(0, rect(1920.0, 1080.0, ACCENT), (960.0, 540.0), 0.0, 5.0, Some(B::Fade));
    b.add(1, text("BIG IDEA", 150.0, [12, 30, 28, 255], CLEAR, 0.0, 0.0), (960.0, 540.0), 0.15, 4.85, Some(B::Explode));
    v.push(b.done("Bold title", "Titles"));

    let mut b = Builder::new();
    b.add(0, rect(1920.0, 1080.0, [246, 246, 242, 255]), (960.0, 540.0), 0.0, 5.0, Some(B::Fade));
    b.add(1, rect(520.0, 8.0, WARM), (960.0, 600.0), 0.3, 4.7, Some(B::Reveal));
    b.add(2, text("Clean & simple", 104.0, [24, 26, 32, 255], CLEAR, 0.0, 0.0), (960.0, 500.0), 0.1, 4.9, Some(B::Shift));
    v.push(b.done("Light title", "Titles"));

    let mut b = Builder::new();
    b.add(0, rect(10.0, 130.0, ACCENT), (120.0, 900.0), 0.0, 6.0, Some(B::Unfold));
    b.add(1, text("Jane Doe", 58.0, WHITE, DARK, 16.0, 6.0), (360.0, 872.0), 0.15, 5.85, Some(B::FlyIn));
    b.add(2, text("Product designer", 34.0, MUTED, CLEAR, 0.0, 0.0), (300.0, 952.0), 0.4, 5.6, Some(B::Fade));
    v.push(b.done("Lower third", "Lower thirds"));

    let mut b = Builder::new();
    b.add(0, text("Jane Doe  ·  Host", 44.0, [12, 30, 28, 255], ACCENT, 22.0, 40.0), (380.0, 940.0), 0.0, 6.0, Some(B::PopUp));
    v.push(b.done("Lower third (pill)", "Lower thirds"));

    let mut b = Builder::new();
    let c = b.add(0, text("Alex Smith", 54.0, WHITE, [30, 34, 48, 235], 18.0, 8.0), (1560.0, 880.0), 0.0, 6.0, Some(B::FlyIn));
    if let Some(beh) = &mut c.behavior {
        beh.in_style = Stage::FlyRight;
        beh.out_style = Stage::FlyLeft;
    }
    let c = b.add(1, text("Guest speaker", 32.0, WARM, CLEAR, 0.0, 0.0), (1620.0, 950.0), 0.3, 5.7, Some(B::Fade));
    c.xform.cx = 1620.0;
    v.push(b.done("Lower third (right)", "Lower thirds"));

    let mut b = Builder::new();
    b.add(0, text("01", 170.0, ACCENT, CLEAR, 0.0, 0.0), (960.0, 420.0), 0.0, 4.0, Some(B::PopUp));
    b.add(1, rect(420.0, 6.0, ACCENT), (960.0, 530.0), 0.25, 3.75, Some(B::Reveal));
    b.add(2, text("Chapter title", 76.0, WHITE, CLEAR, 0.0, 0.0), (960.0, 620.0), 0.35, 3.65, Some(B::Shift));
    v.push(b.done("Chapter", "Chapters"));

    let mut b = Builder::new();
    b.add(0, text("STEP 1", 36.0, [12, 30, 28, 255], ACCENT, 14.0, 22.0), (220.0, 130.0), 0.0, 5.0, Some(B::PopUp));
    b.add(1, text("Do this first", 50.0, WHITE, DARK, 16.0, 10.0), (330.0, 225.0), 0.25, 4.75, Some(B::Shift));
    v.push(b.done("Step label", "Chapters"));

    let mut b = Builder::new();
    b.add(0, text("Try it now  →", 64.0, [12, 30, 28, 255], ACCENT, 30.0, 60.0), (960.0, 880.0), 0.0, 5.0, Some(B::Pulse));
    v.push(b.done("Call to action", "Calls to action"));

    let mut b = Builder::new();
    b.add(0, text("♥  Like & share", 56.0, WHITE, [220, 60, 90, 255], 24.0, 50.0), (1600.0, 900.0), 0.0, 5.0, Some(B::Heartbeat));
    v.push(b.done("Like & share", "Calls to action"));

    let mut b = Builder::new();
    b.add(0, text("@yourname", 40.0, WHITE, [30, 30, 40, 220], 16.0, 30.0), (1680.0, 1000.0), 0.0, 6.0, Some(B::Drift));
    v.push(b.done("Social handle", "Calls to action"));

    let mut b = Builder::new();
    b.add(0, text("Click here", 46.0, [30, 24, 4, 255], [255, 214, 64, 255], 18.0, 30.0), (1240.0, 380.0), 0.0, 4.0, Some(B::Wiggle));
    let a = b.add(1, ClipContent::Shape(ShapeAnn { w: 220.0, h: 60.0, stroke: [255, 214, 64, 255], ..ShapeAnn::new(ShapeKind::Arrow) }), (1080.0, 470.0), 0.15, 3.85, Some(B::PopUp));
    a.xform.rotation = 150.0;
    v.push(b.done("Click here", "Callouts"));

    let mut b = Builder::new();
    b.add(0, ClipContent::Shape(ShapeAnn::new(ShapeKind::Highlight)), (960.0, 540.0), 0.0, 4.0, Some(B::Fade));
    b.add(1, text("Important", 34.0, [30, 24, 4, 255], [255, 235, 60, 255], 10.0, 8.0), (800.0, 460.0), 0.2, 3.8, Some(B::PopUp));
    v.push(b.done("Highlight + label", "Callouts"));

    let mut b = Builder::new();
    b.add(0, rect(1920.0, 110.0, WARM), (960.0, 985.0), 0.0, 6.0, Some(B::Reveal));
    b.add(1, text("Big news headline here", 50.0, WHITE, CLEAR, 0.0, 0.0), (960.0, 985.0), 0.3, 5.7, Some(B::FlyIn));
    v.push(b.done("Headline banner", "Callouts"));

    let mut b = Builder::new();
    b.add(0, text("“", 320.0, ACCENT, CLEAR, 0.0, 0.0), (470.0, 400.0), 0.0, 6.0, Some(B::PopUp));
    b.add(1, text("A great quote goes here.", 66.0, WHITE, CLEAR, 0.0, 0.0), (960.0, 540.0), 0.2, 5.8, Some(B::Reveal));
    b.add(2, text("— Someone wise", 40.0, MUTED, CLEAR, 0.0, 0.0), (1240.0, 660.0), 0.7, 5.3, Some(B::Fade));
    v.push(b.done("Quote", "Titles"));

    let mut b = Builder::new();
    b.add(0, rect(1920.0, 1080.0, [12, 14, 22, 255]), (960.0, 540.0), 0.0, 3.0, None);
    for (i, n) in ["3", "2", "1"].iter().enumerate() {
        let c = b.add(1, text(n, 320.0, WHITE, CLEAR, 0.0, 0.0), (960.0, 540.0), i as f64, 1.0, Some(B::PopUp));
        if let Some(beh) = &mut c.behavior {
            beh.in_dur = 0.35;
            beh.out_dur = 0.2;
        }
    }
    v.push(b.done("Countdown 3-2-1", "Intros & outros"));

    let mut b = Builder::new();
    b.add(0, rect(1920.0, 1080.0, [14, 18, 28, 255]), (960.0, 540.0), 0.0, 6.0, Some(B::Fade));
    b.add(1, text("Thanks for watching", 104.0, WHITE, CLEAR, 0.0, 0.0), (960.0, 480.0), 0.2, 5.8, Some(B::Float));
    b.add(2, text("See you next time", 44.0, MUTED, CLEAR, 0.0, 0.0), (960.0, 610.0), 0.6, 5.4, Some(B::Fade));
    v.push(b.done("End card", "Intros & outros"));

    for (name, col) in [("Backdrop (dark)", [14, 18, 28, 255]), ("Backdrop (light)", [244, 244, 240, 255]), ("Backdrop (accent)", ACCENT), ("Backdrop (warm)", WARM)] {
        let mut b = Builder::new();
        b.add(0, rect(1920.0, 1080.0, col), (960.0, 540.0), 0.0, 10.0, None);
        v.push(b.done(name, "Backgrounds"));
    }
    v
}

pub fn user_dir() -> Option<PathBuf> {
    let d = dirs::data_dir()?.join("camtux").join("library");
    std::fs::create_dir_all(&d).ok()?;
    Some(d)
}

/// An asset never spans more tracks than this.
pub const MAX_LAYERS: usize = 64;

/// The user's saved assets.
pub fn load_user() -> Vec<Asset> {
    let Some(d) = user_dir() else { return vec![] };
    let mut v: Vec<Asset> = std::fs::read_dir(d)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter(|e| e.metadata().map(|m| m.len() < 16 << 20).unwrap_or(false))
        .filter_map(|e| {
            let mut a: Asset = serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok()?;
            a.file = Some(e.path());
            a.builtin = false;
            // shared files are untrusted: sane layer numbers and sizes only
            a.clips.retain(|(l, _)| *l < MAX_LAYERS);
            a.clips.truncate(2000);
            a.media.truncate(500);
            a.canvas = (a.canvas.0.clamp(16, 16384), a.canvas.1.clamp(16, 16384));
            Some(a)
        })
        .collect();
    v.sort_by_key(|a| a.name.to_lowercase());
    v
}

/// Save clips from `p` as a library asset. Times become relative to the
/// earliest clip; tracks become layers (bottom first).
/// Why saving didn't happen.
#[derive(Debug, PartialEq)]
pub enum SaveError {
    /// An asset with this name exists; ask before replacing it.
    Exists(String),
    Other(String),
}

impl From<String> for SaveError {
    fn from(s: String) -> Self {
        SaveError::Other(s)
    }
}
impl From<&str> for SaveError {
    fn from(s: &str) -> Self {
        SaveError::Other(s.into())
    }
}

/// The name a library asset is saved under (also its file name).
pub fn clean_name(name: &str) -> String {
    let clean: String = name.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { '_' }).collect();
    clean.trim().to_string()
}

pub fn save_user(p: &Project, ids: &[crate::model::Id], name: &str, replace: bool) -> Result<PathBuf, SaveError> {
    let mut picked: Vec<(usize, Clip)> = vec![];
    for (ti, t) in p.tracks.iter().enumerate() {
        for c in &t.clips {
            if ids.contains(&c.id) {
                picked.push((ti, c.clone()));
            }
        }
    }
    if picked.is_empty() {
        return Err("Select one or more clips first.".into());
    }
    let t0 = picked.iter().map(|(_, c)| c.start).fold(f64::MAX, f64::min);
    let mut layers: Vec<usize> = picked.iter().map(|(t, _)| *t).collect();
    layers.sort();
    layers.dedup();
    let mut media = vec![];
    for (t, c) in &mut picked {
        c.start -= t0;
        *t = layers.iter().position(|l| l == t).unwrap_or(0);
        if let Some(mid) = c.media_id()
            && let Some(m) = p.media(mid)
            && !media.iter().any(|x: &MediaItem| x.id == mid)
        {
            media.push(m.clone());
        }
    }
    let clean = clean_name(name);
    let clean = clean.as_str();
    if clean.is_empty() {
        return Err("Give it a name.".into());
    }
    let a = Asset { name: clean.to_string(), category: "My assets".into(), canvas: (p.width, p.height), clips: picked, media, builtin: false, file: None };
    let path = user_dir().ok_or("no data folder")?.join(format!("{clean}.json"));
    if path.exists() && !replace {
        return Err(SaveError::Exists(clean.to_string()));
    }
    let json = serde_json::to_string_pretty(&a).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.part");
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    crate::proc::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(path)
}

/// Put `a` into `p` at time `t0`, on tracks from `first_track` upwards that
/// are free there (new tracks when needed). `on`: the track it was dropped
/// on; else it goes above everything. Returns the new clip ids.
pub fn insert(p: &mut Project, a: &Asset, t0: f64, on: Option<usize>) -> Vec<crate::model::Id> {
    let (sx, sy) = (p.width as f32 / a.canvas.0.max(1) as f32, p.height as f32 / a.canvas.1.max(1) as f32);
    let s = sx.min(sy);
    // media: reuse what's already in the project, add the rest
    let mut remap = std::collections::HashMap::new();
    for m in &a.media {
        let id = match p.media.iter().find(|x| x.path == m.path) {
            Some(x) => x.id,
            None => {
                let id = p.new_id();
                p.media.push(MediaItem { id, ..m.clone() });
                id
            }
        };
        remap.insert(m.id, id);
    }
    let dur = a.duration();
    let nlayers = a.clips.iter().map(|(l, _)| l.saturating_add(1)).max().unwrap_or(0).min(MAX_LAYERS);
    let mut tracks = vec![];
    // above everything visible there
    let mut from = on.unwrap_or_else(|| p.top_visible(t0, dur));
    for _ in 0..nlayers {
        let ti = loop {
            if from >= p.tracks.len() {
                p.add_track();
            }
            let t = &p.tracks[from];
            if !t.locked && t.clips.iter().all(|c| c.end() <= t0 + 1e-6 || c.start >= t0 + dur - 1e-6) {
                break from;
            }
            from += 1;
        };
        tracks.push(ti);
        from = ti + 1;
    }
    // backgrounds cover the canvas whatever its shape; everything else keeps
    // together, at the place the group has on the canvas
    let size = |c: &Clip| match &c.content {
        ClipContent::Shape(s) => (s.w * c.xform.scale, s.h * c.xform.scale),
        _ => (0.0, 0.0),
    };
    let (cw, ch) = (a.canvas.0.max(1) as f32, a.canvas.1.max(1) as f32);
    let wide = |c: &Clip| size(c).0 >= cw * 0.95;
    let high = |c: &Clip| size(c).1 >= ch * 0.95;
    let group: Vec<&Clip> = a.clips.iter().map(|(_, c)| c).filter(|c| !wide(c) && !high(c)).collect();
    let mid = |v: &dyn Fn(&Clip) -> f32, d: f32| {
        let (lo, hi) = group.iter().map(|c| v(c)).fold((f32::MAX, f32::MIN), |(l, h), x| (l.min(x), h.max(x)));
        if lo <= hi { (lo + hi) / 2.0 } else { d / 2.0 }
    };
    let (gx, gy) = (mid(&|c| c.xform.cx, cw), mid(&|c| c.xform.cy, ch));
    let place = move |x: f32, y: f32| (gx * sx + (x - gx) * s, gy * sy + (y - gy) * s);
    let mut ids = vec![];
    let mut fresh = crate::app::Fresh::default();
    for (layer, c) in &a.clips {
        if *layer >= nlayers {
            continue;
        }
        let mut c = c.clone();
        c.id = p.new_id();
        c.start += t0;
        let (fw, fh) = (wide(&c), high(&c));
        if let ClipContent::Shape(sh) = &mut c.content {
            if fw {
                sh.w *= sx / s;
            }
            if fh {
                sh.h *= sy / s;
            }
        }
        for x in std::iter::once(&mut c.xform).chain(c.end_xform.as_mut()) {
            (x.cx, x.cy) = if fw || fh { (x.cx * sx, x.cy * sy) } else { place(x.cx, x.cy) };
            x.scale *= s;
        }
        c.link = 0;
        fresh.own(&mut c, p);
        for an in &mut c.anims {
            an.id = p.new_id();
            an.to.dx *= s;
            an.to.dy *= s;
        }
        if let ClipContent::Media { media_id } = &mut c.content
            && let Some(n) = remap.get(media_id)
        {
            *media_id = *n;
        }
        ids.push(c.id);
        let ti = tracks[*layer];
        p.tracks[ti].clips.push(c);
    }
    for &ti in &tracks {
        p.tracks[ti].sort();
    }
    // the same clamps as opening a project: sizes, arrows, behaviors,
    // media ranges, and clips that overlap are moved to a free track
    p.validate();
    for &id in &ids {
        p.fix_clip(id);
    }
    ids.retain(|id| p.clip(*id).is_some());
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hostile shared assets can't hang CamTux or break the timeline.
    #[test]
    fn hostile_assets_are_tamed() {
        let mut b = Builder::new();
        b.add(0, text("A", 50.0, WHITE, CLEAR, 0.0, 0.0), (960.0, 540.0), 0.0, 3.0, None);
        b.add(0, text("B", 50.0, WHITE, CLEAR, 0.0, 0.0), (960.0, 540.0), 1.0, 3.0, None); // overlaps A
        let mut a = b.done("x", "y");
        let mut far = a.clips[0].1.clone();
        far.xform.scale = f32::NAN;
        a.clips.push((100_000_000, far.clone()));
        a.clips.push((usize::MAX, far));
        let mut p = Project::default();
        let t = std::time::Instant::now();
        let ids = insert(&mut p, &a, 0.0, None);
        assert!(t.elapsed().as_secs() < 2);
        assert!(p.tracks.len() <= MAX_LAYERS + 2);
        assert_eq!(ids.len(), 2);
        for t in &p.tracks {
            assert!(t.clips.windows(2).all(|w| w[0].end() <= w[1].start + 1e-6), "overlap left on a track");
        }
        assert!(p.tracks.iter().flat_map(|t| &t.clips).all(|c| c.xform.scale.is_finite()));
    }

    #[test]
    fn builtins_insert_and_render() {
        let all = builtins();
        assert!(all.len() >= 15);
        let mut r = crate::render::Renderer::new(false);
        for a in &all {
            let mut p = Project { width: 1280, height: 720, ..Default::default() };
            let ids = insert(&mut p, a, 2.0, None);
            assert_eq!(ids.len(), a.clips.len(), "{}", a.name);
            assert!(p.tracks.iter().all(|t| t.clips.windows(2).all(|w| w[0].end() <= w[1].start + 1e-6)), "{} overlaps", a.name);
            let pm = r.render(&p, 2.0 + a.duration() / 2.0, 320);
            let empty = r.render(&Project { width: 1280, height: 720, ..Default::default() }, 0.0, 320);
            assert!(pm.data() != empty.data(), "{} draws nothing", a.name);
        }
        // a second insert at the same time goes onto other tracks
        let mut p = Project::default();
        insert(&mut p, &all[0], 0.0, None);
        let n = p.tracks.len();
        insert(&mut p, &all[0], 0.0, None);
        assert!(p.tracks.len() > n);
    }
}
