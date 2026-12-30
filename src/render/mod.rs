//! The compositor: draws one picture of the project, for the preview and for exports alike.
//! What you see is what you get: the preview is only smaller.

mod cursor;
mod decoder;
mod paint;
mod place;
mod videos;
mod words;
#[cfg(test)]
mod cursor_tests;
#[cfg(test)]
mod letter_tests;
#[cfg(test)]
mod seen_tests;

use cursor::*;
pub use decoder::*;
use paint::*;
pub use place::*;
pub use words::*;

use crate::media;
use crate::transitions;
use crate::model::*;
use std::collections::HashMap;
use std::io::Read;
use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel, sync_channel};
use std::time::Instant;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Stdio};
use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, Paint, PathBuilder, Pixmap, PixmapPaint, Rect,
    Stroke, Transform,
};

/// The pictures of the videos for one moment, by clip.
pub type Given = Vec<(Id, Arc<Pixmap>)>;

/// Image files that several renderers draw, loaded once.
pub type SharedImages = Arc<Mutex<HashMap<PathBuf, std::sync::Weak<Pixmap>>>>;

#[derive(Default)]
pub struct Renderer {
    decoders: HashMap<Id, VideoDecoder>,
    images: HashMap<Id, Arc<Pixmap>>,
    shared: Option<SharedImages>,
    /// Only the videos' pictures are looked up, for others to draw…
    collect: Option<Given>,
    /// …and these are to be used by one who draws.
    given: Option<Given>,
    /// Cursor images from editable-cursor recordings, by (media, serial).
    cursor_imgs: HashMap<(Id, u32), (Pixmap, Pixmap)>,
    /// Rasterised emoji by (file, size).
    emoji_cache: HashMap<(String, u32), Option<Pixmap>>,
    luts: HashMap<PathBuf, Option<std::sync::Arc<crate::color::Cube>>>,
    /// Reused clip mask (crop / rounded corners), cleared per use.
    mask_buf: Option<tiny_skia::Mask>,
    /// Reused full-frame layer for clips with masked or filtered transitions.
    scratch: Option<Pixmap>,
    pub text: TextEngine,
    /// Show preview copies of videos where they exist (see [`crate::proxy`]),
    /// carry decoders over cuts and start the next clip's early. Only for
    /// the editor's preview: exports read the originals.
    pub preview: bool,
    /// Clips on screen in the frame being drawn: their decoders are taken.
    active: Vec<Id>,
    /// The clock is running: don't wait for videos and pictures longer than
    /// this, draw everything else on time.
    pub deadline: Option<Instant>,
    /// Says when what is being drawn isn't needed any more, and whether it
    /// said so during the last drawing.
    give_up: Option<GiveUp>,
    gave_up: bool,
    /// Time spent waiting for videos.
    waited: std::time::Duration,
    /// How long the picture being drawn has been waiting for a video that
    /// hasn't begun to come, in seconds.
    late: f64,
    /// How long a file took to its first frame, by size.
    startup: HashMap<(PathBuf, u32, u32), f64>,
    /// Pictures being loaded meanwhile.
    loading: HashMap<Id, Receiver<Option<Pixmap>>>,
    /// Half, a quarter… of the size of those pictures.
    smaller: HashMap<Id, Vec<Pixmap>>,
    /// Frame counter, and when each picture was last used.
    frame_no: u64,
    image_used: HashMap<Id, u64>,
    /// Pictures that can't be read.
    image_bad: HashMap<Id, PathBuf>,
    /// The file each loaded picture came from.
    image_src: HashMap<Id, PathBuf>,
    /// Consecutive frames are being asked for (playback).
    pub playing: bool,
    /// Decoders pace themselves at real time (preview playback).
    pub realtime: bool,
}

/// Decode an image file to premultiplied RGBA.
fn load_image(path: &Path, most: u32) -> Option<Pixmap> {
    let (w, h, mut data) = media::grab_frame(path, 0.0, most, most).ok()?;
    for px in data.as_chunks_mut::<4>().0.iter_mut() {
        let a = px[3] as u32;
        for c in &mut px[..3] {
            *c = ((*c as u32 * a + 127) / 255) as u8;
        }
    }
    Pixmap::from_vec(data, tiny_skia::IntSize::from_wh(w, h)?)
}

/// One picture with a look, for the tiles that show what it does. `framed`:
/// with room around it.
pub fn sample(pic: &Pixmap, look: &Look, framed: bool) -> Pixmap {
    let (w, h) = (pic.width() as f32, pic.height() as f32);
    let mut out = Pixmap::new(pic.width(), pic.height()).expect("as large as the other");
    let k = if framed { 0.78 } else { 1.0 };
    let ts = Transform::from_translate(w * (1.0 - k) / 2.0, h * (1.0 - k) / 2.0).pre_scale(k, k);
    draw_media(&mut out, &mut None, pic, look, None, ts, (w, h), &PixmapPaint::default(), 1.0, k);
    out
}

impl Renderer {
    pub fn new(realtime: bool) -> Self {
        Self { realtime, ..Default::default() }
    }

    /// For the editor's preview: uses preview copies where they exist.
    pub fn for_preview(playing: bool) -> Self {
        Self { preview: true, playing, ..Default::default() }
    }

    /// Draws what another one gathered.
    pub fn handed(images: SharedImages) -> Self {
        Self { shared: Some(images), given: Some(vec![]), ..Default::default() }
    }

    /// The pictures of the videos that are on screen at `t`.
    pub fn gather(&mut self, p: &Project, t: f64, out_w: u32) -> Given {
        self.collect = Some(vec![]);
        self.render(p, t, out_w);
        self.collect.take().unwrap_or_default()
    }

    /// Draw the moment that these were gathered for.
    pub fn draw_given(&mut self, p: &Project, t: f64, out_w: u32, given: Given) -> Pixmap {
        self.given = Some(given);
        self.render(p, t, out_w)
    }

    /// An image file, which another renderer may have already.
    fn load(&self, path: &Path, most: u32) -> Option<Arc<Pixmap>> {
        let Some(s) = &self.shared else { return load_image(path, most).map(Arc::new) };
        // (the others wait: they would only load the same)
        let mut s = s.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pm) = s.get(path).and_then(|w| w.upgrade()) {
            return Some(pm);
        }
        let pm = Arc::new(load_image(path, most)?);
        s.insert(path.to_path_buf(), Arc::downgrade(&pm));
        Some(pm)
    }

    /// Use `pm` (premultiplied) as the picture for image media `id`.
    pub fn preload_image(&mut self, id: Id, pm: Pixmap) {
        self.images.insert(id, Arc::new(pm));
        self.smaller.remove(&id);
    }

    fn lut(&mut self, look: &Look) -> Option<std::sync::Arc<crate::color::Cube>> {
        let p = look.lut.as_ref()?;
        if self.luts.len() >= 8 && !self.luts.contains_key(p) {
            self.luts.clear();
        }
        self.luts
            .entry(p.clone())
            .or_insert_with(|| crate::color::Cube::load(p).ok().map(std::sync::Arc::new))
            .clone()
    }

    fn image(&mut self, m: &MediaItem) -> Option<&Arc<Pixmap>> {
        // (the ids of another project mean other pictures)
        if self.image_src.get(&m.id).is_some_and(|p| *p != m.path) {
            self.images.remove(&m.id);
            self.image_src.remove(&m.id);
            self.loading.remove(&m.id);
        }
        // (one that can't be read isn't tried again for every frame)
        if self.image_bad.get(&m.id).is_some_and(|p| *p == m.path) {
            return None;
        }
        let most = if self.preview { 1920 } else { 4096 };
        if !self.images.contains_key(&m.id) {
            let pm = match self.deadline {
                None => match self.loading.remove(&m.id) {
                    Some(rx) => rx.recv().unwrap_or(None).map(Arc::new),
                    None => self.load(&m.path, most),
                },
                Some(_) => {
                    let rx = self.loading.entry(m.id).or_insert_with(|| {
                        let (tx, rx) = channel();
                        let path = m.path.clone();
                        std::thread::spawn(move || {
                            let _ = tx.send(load_image(&path, most));
                        });
                        rx
                    });
                    self.image_src.insert(m.id, m.path.clone());
                    match rx.try_recv() {
                        Ok(r) => r.map(Arc::new),
                        Err(TryRecvError::Empty) => return None,
                        Err(TryRecvError::Disconnected) => None,
                    }
                }
            };
            let Some(pm) = pm else {
                self.loading.remove(&m.id);
                self.image_bad.insert(m.id, m.path.clone());
                return None;
            };
            self.loading.remove(&m.id);
            self.images.insert(m.id, pm);
            self.smaller.remove(&m.id);
            self.image_src.insert(m.id, m.path.clone());
            // over the limit: the ones not used for longest go (never one
            // that was used in this or the last few frames)
            const MOST: usize = 300 << 20;
            while self.images.values().map(|p| p.data().len()).sum::<usize>() > MOST {
                let old = self.images.keys().filter(|k| **k != m.id).min_by_key(|k| self.image_used.get(k).copied().unwrap_or(0)).copied();
                match old {
                    Some(k) if self.image_used.get(&k).copied().unwrap_or(0) + 8 < self.frame_no => {
                        self.images.remove(&k);
                        self.smaller.remove(&k);
                    }
                    _ => break,
                }
            }
        }
        self.image_used.insert(m.id, self.frame_no);
        self.images.get(&m.id)
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_clip(&mut self, out: &mut Pixmap, p: &Project, clip: &Clip, t: f64, ts: Transform, size: (f32, f32), opacity: f32, k: f32, z: f32, used: &mut Vec<Id>) {
        match &clip.content {
            ClipContent::Media { media_id } => {
                let Some(m) = p.media(*media_id) else { return };
                let src_t = clip.src_at(t);
                let ppaint = PixmapPaint {
                    opacity,
                    blend_mode: BlendMode::SourceOver,
                    quality: FilterQuality::Bilinear,
                };
                match m.kind {
                    MediaKind::Audio => {}
                    MediaKind::Image => {
                        let cube = self.lut(&clip.look);
                        let xs = clip.xform_at(t).scale;
                        let mut mask_buf = self.mask_buf.take();
                        if self.image(m).is_some() {
                            // much smaller on screen: from a smaller copy, or
                            // it looks jagged and shimmers when it moves
                            let sharp = xs * k * z * size.0;
                            let levels = self.smaller.entry(m.id).or_default();
                            let full: &Pixmap = &self.images[&m.id];
                            let mut n = 0;
                            while sharp * 2.0 <= (full.width() >> n) as f32 && (full.width() >> (n + 1)) > 8 && (full.height() >> (n + 1)) > 8 {
                                if levels.len() <= n
                                    && let Some(half) = halve(if n == 0 { full } else { &levels[n - 1] })
                                {
                                    levels.push(half);
                                }
                                if levels.len() <= n {
                                    break;
                                }
                                n += 1;
                            }
                            let img = if n == 0 { full } else { &levels[n - 1] };
                            draw_media(out, &mut mask_buf, img, &clip.look, cube.as_deref(), ts, size, &ppaint, k * z, xs);
                        }
                        self.mask_buf = mask_buf;
                    }
                    MediaKind::Video => {
                        let ds = (clip.xform_at(t).scale * k * z).min(1.0);
                        used.push(clip.id);
                        let xs = clip.xform_at(t).scale;
                        let cube = self.lut(&clip.look);
                        let mut mask_buf = self.mask_buf.take();
                        if let Some(fr) = self.video_frame(clip.id, m, src_t, ds, p.fps as f64, clip.speed) {
                            draw_media(out, &mut mask_buf, fr, &clip.look, cube.as_deref(), ts, size, &ppaint, k * z, xs);
                        }
                        self.mask_buf = mask_buf;
                        self.draw_cursor(out, m, clip, src_t as f32, ts, size, opacity);
                    }
                }
            }
            ClipContent::Text(ann) if clip.behavior.is_some_and(|b| b.by_letter()) => {
                let b = clip.behavior.unwrap_or_else(|| crate::motion::BehaviorPreset::Fade.behavior());
                let dev_scale = (clip.xform_at(t).scale * k * z).max(0.01);
                let visible = if ann.typewriter > 0.0 {
                    let n = ann.text.chars().filter(|c| *c != '\n').count() as f64;
                    ((t - clip.start + ann.typed as f64) / ann.typewriter as f64 * n).ceil().max(0.0) as usize
                } else {
                    usize::MAX
                };
                let lt = (t - clip.start) as f32;
                let dur = clip.duration as f32;
                let canvas = (p.width as f32, p.height as f32);
                let seed = (t * p.fps.max(1) as f64) as u32;
                let Some(parts) = self.text.render_letters(ann, dev_scale) else { return };
                let (bw, bh) = (parts.bg.width() as f32, parts.bg.height() as f32);
                let ts2 = ts.pre_scale(size.0 / bw, size.1 / bh);
                let rs = bw / size.0.max(1.0); // box pixels per canvas unit
                let pp = |o: f32| PixmapPaint { opacity: o.clamp(0.0, 1.0), blend_mode: BlendMode::SourceOver, quality: FilterQuality::Bilinear };
                // the box itself moves as a whole
                let mut bfx = crate::transitions::Fx::default();
                let whole = crate::motion::Behavior { letters: false, during: crate::motion::During::None, ..b };
                crate::motion::apply_behavior(&mut bfx, &whole, lt, dur, canvas, size, seed);
                let bt = ts2
                    .pre_translate(bw / 2.0 + bfx.dx * rs, bh / 2.0 + bfx.dy * rs)
                    .pre_rotate(bfx.rot)
                    .pre_scale(bfx.scale * bfx.sx, bfx.scale * bfx.sy)
                    .pre_translate(-bw / 2.0, -bh / 2.0);
                out.draw_pixmap(0, 0, parts.bg.as_ref(), &pp(opacity * bfx.opacity), bt, None);
                // then each letter, staggered
                let n = parts.glyphs.len().max(1);
                let stg = b.stagger.clamp(0.0, 1.0).min((dur * 0.6) / n as f32);
                let ldur = (dur - stg * (n - 1) as f32).max(0.05);
                for (i, l) in parts.glyphs.iter().enumerate().filter(|(_, l)| l.ch < visible) {
                    let (gp, gx, gy) = (&l.pm, l.x, l.y);
                    let mut fx = crate::transitions::Fx::default();
                    let (gw, gh) = (gp.width() as f32, gp.height() as f32);
                    crate::motion::apply_behavior(&mut fx, &b, lt - i as f32 * stg, ldur, canvas, (gw / rs, gh / rs), seed.wrapping_add(i as u32 * 7919));
                    let lt2 = ts2
                        .pre_translate(gx + gw / 2.0 + fx.dx * rs, gy + gh / 2.0 + fx.dy * rs)
                        .pre_rotate(fx.rot)
                        .pre_scale(fx.scale * fx.sx, fx.scale * fx.sy)
                        .pre_translate(-gw / 2.0, -gh / 2.0);
                    if fx.opacity > 0.002 {
                        out.draw_pixmap(0, 0, gp.as_ref(), &pp(opacity * fx.opacity), lt2, None);
                    }
                }
            }
            ClipContent::Text(ann) => {
                // rasterise at device resolution, then place
                let dev_scale = (clip.xform_at(t).scale * k * z).max(0.01);
                let visible = if ann.typewriter > 0.0 {
                    let n = ann.text.chars().filter(|c| *c != '\n').count() as f64;
                    ((t - clip.start + ann.typed as f64) / ann.typewriter as f64 * n).ceil().max(0.0) as usize
                } else {
                    usize::MAX
                };
                if let Some(pm) = self.text.render(ann, dev_scale, visible) {
                    let ts2 = ts.pre_scale(size.0 / pm.width() as f32, size.1 / pm.height() as f32);
                    let pp = PixmapPaint {
                        opacity,
                        blend_mode: BlendMode::SourceOver,
                        quality: FilterQuality::Bilinear,
                    };
                    out.draw_pixmap(0, 0, pm.as_ref(), &pp, ts2, None);
                }
            }
            ClipContent::Shape(s) if s.kind == ShapeKind::Emoji => {
                let dev = k * z * clip.xform_at(t).scale;
                let want = (s.w.max(s.h) * dev).ceil().clamp(8.0, 1024.0) as u32;
                // rasterise at the next power of two (≤1024, then scaled
                // smoothly) so zooming reuses bitmaps
                let px = want.next_power_of_two().clamp(32, 1024);
                let key = (s.emoji.clone(), px);
                if !self.emoji_cache.contains_key(&key) {
                    // keep the cache under ~192 MB
                    let bytes: usize = self.emoji_cache.values().flatten().map(|p| p.data().len()).sum();
                    if self.emoji_cache.len() > 96 || bytes > 192 << 20 {
                        self.emoji_cache.clear();
                    }
                    let pm = crate::emoji::rasterize(&s.emoji, px);
                    self.emoji_cache.insert(key.clone(), pm);
                }
                match self.emoji_cache.get(&key).and_then(|p| p.as_ref()) {
                    Some(pm) => {
                        let ts2 = ts.pre_scale(s.w / pm.width() as f32, s.h / pm.height() as f32);
                        let pp = PixmapPaint { opacity, blend_mode: BlendMode::SourceOver, quality: if want > px { FilterQuality::Bicubic } else { FilterQuality::Bilinear } };
                        out.draw_pixmap(0, 0, pm.as_ref(), &pp, ts2, None);
                    }
                    None => {
                        // pack not installed (or file missing): a dashed placeholder
                        if let Some(r) = rounded_rect(0.0, 0.0, s.w, s.h, s.w * 0.2) {
                            let p = paint_rgba([255, 255, 255, (120.0 * opacity) as u8]);
                            let st = Stroke { width: (s.w * 0.04).max(2.0), dash: tiny_skia::StrokeDash::new(vec![s.w * 0.08, s.w * 0.06], 0.0), ..Default::default() };
                            out.stroke_path(&r, &p, &st, ts, None);
                        }
                    }
                }
            }
            ClipContent::Shape(s) => draw_shape(out, s, ts, opacity, k * z * clip.xform_at(t).scale, None),
        }
    }

    /// One clip with its transitions and behaviour, `share` of its opacity.
    #[allow(clippy::too_many_arguments)]
    fn draw_one(&mut self, out: &mut Pixmap, p: &Project, clip: &Clip, t: f64, share: f32, view: Transform, z: f32, k: f32, used: &mut Vec<Id>) {
        if self.collect.is_some() && !clip.media_id().and_then(|m| p.media(m)).is_some_and(|m| m.kind == MediaKind::Video) {
            return;
        }
        let (out_w, out_h) = (out.width(), out.height());
        let (view, z) = if clip.stays_put() { (Transform::identity(), 1.0) } else { (view, z) };
        let size = content_size(p, clip, &mut self.text);
        let fx = transitions::clip_fx(p, clip, t, size);
        // what hides something hides it from its first moment to its last,
        // whatever effects it was given
        if let ClipContent::Shape(s) = &clip.content
            && s.kind == ShapeKind::Blur
        {
            let (ts, _) = clip_transform_fx(clip, t, k, size, &transitions::Fx::default());
            if clip.opacity > 0.001 {
                draw_shape(out, s, view.pre_concat(ts), 1.0, k * z * clip.xform_at(t).scale, None);
            }
            return;
        }
        let (ts, opacity) = clip_transform_fx(clip, t, k, size, &fx);
        let ts = view.pre_concat(ts);
        let opacity = opacity * share;
        if opacity <= 0.001 {
            return;
        }
        if self.collect.is_some() {
            if let Some(m) = clip.media_id().and_then(|m| p.media(m)) {
                used.push(clip.id);
                let ds = (clip.xform_at(t).scale * k * z).min(1.0);
                let pm = self.video_frame(clip.id, m, clip.src_at(t), ds, p.fps as f64, clip.speed).map(|pm| Arc::new(pm.clone()));
                if let (Some(pm), Some(c)) = (pm, &mut self.collect) {
                    c.push((clip.id, pm));
                }
            }
            return;
        }
        if !fx.needs_layer() {
            self.draw_clip(out, p, clip, t, ts, size, opacity, k, z, used);
            return;
        }
        // (a highlighter colours what is under it, so it can't be drawn on a
        // layer of its own)
        if let ClipContent::Shape(s) = &clip.content
            && s.kind == ShapeKind::Highlight
        {
            let masked = reveal_mask(&mut self.mask_buf, &fx.reveal, out_w, out_h, size, ts);
            draw_shape(out, s, ts, opacity, k * z * clip.xform_at(t).scale, self.mask_buf.as_ref().filter(|_| masked));
            return;
        }
        // draw into a scratch layer, run pixel effects, then composite
        // through the reveal mask
        let mut layer = match self.scratch.take() {
            Some(mut l) if l.width() == out_w && l.height() == out_h => {
                l.fill(Color::TRANSPARENT);
                l
            }
            _ => Pixmap::new(out_w, out_h).unwrap_or_else(|| Pixmap::new(2, 2).unwrap()),
        };
        self.draw_clip(&mut layer, p, clip, t, ts, size, opacity, k, z, used);
        transitions::apply_layer(&mut layer, &fx.layer, k * z);
        // dips tint only the pixels the clip itself draws
        transitions::apply_overlays(&mut layer, &fx.overlay);
        let have_mask = reveal_mask(&mut self.mask_buf, &fx.reveal, out_w, out_h, size, ts);
        let mask = if have_mask { self.mask_buf.as_ref() } else { None };
        out.draw_pixmap(0, 0, layer.as_ref(), &PixmapPaint::default(), Transform::identity(), mask);
        self.scratch = Some(layer);
    }

    pub fn render(&mut self, p: &Project, t: f64, out_w: u32) -> Pixmap {
        self.late = 0.0;
        let out_w = out_w.clamp(2, 8192);
        let out_h = ((out_w as f64 * p.height as f64 / p.width as f64).round() as u32).max(2);
        let k = out_w as f32 / p.width as f32;
        let out_h = out_h.clamp(2, 8192);
        // (nothing is drawn while gathering)
        let (pw, ph) = if self.collect.is_some() { (2, 2) } else { (out_w, out_h) };
        let Some(mut out) = Pixmap::new(pw, ph) else { return Pixmap::new(2, 2).unwrap() };
        let bg = p.background;
        out.fill(Color::from_rgba8(bg[0], bg[1], bg[2], 255));
        let mut used: Vec<Id> = vec![];
        self.frame_no += 1;
        self.active.clear();
        self.active.extend(p.tracks.iter().filter(|tr| !tr.hidden).flat_map(|tr| tr.clips.iter()).filter(|c| c.active_at(t) && !c.hide_video).map(|c| c.id));

        // zoom-n-pan is a view transform applied to every layer, so sources
        // are sampled at the zoomed resolution instead of upscaling the frame
        let (view, z) = view_transform(p, t, out_w as f32);

        for track in &p.tracks {
            if track.hidden {
                continue;
            }
            for clip in track.clips.iter().filter(|c| c.active_at(t) && !c.hide_video) {
                // coming in right after another clip: that one stays behind
                // it until the transition is over
                if let Some((prev, at, share)) = clip_behind(p, track, clip, t) {
                    self.active.push(prev.id);
                    self.draw_one(&mut out, p, prev, at, share, view, z, k, &mut used);
                }
                self.draw_one(&mut out, p, clip, t, 1.0, view, z, k, &mut used);
            }
        }
        if self.preview && self.playing {
            self.prewarm(p, t, k, z, &mut used);
        }
        // (also of a clip that is invisible for a moment, as in a fade or strobe)
        let active = std::mem::take(&mut self.active);
        self.decoders.retain(|id, _| used.contains(id) || active.contains(id));
        self.active = active;

        out
    }
}
