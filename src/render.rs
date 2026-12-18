//! Frame compositor. The same code renders the editor preview (at a reduced
//! size) and the final export (at full size), so what you see is what you get.

use crate::media;
use crate::model::*;
use ab_glyph::{Font, FontArc, PxScale, ScaleFont, point};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Stdio};
use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, Paint, PathBuilder, Pixmap, PixmapPaint, Rect,
    Stroke, Transform,
};

// ---------------------------------------------------------------- video decoding

/// Streams frames of one video file at a fixed rate and size from an ffmpeg
/// child process.
pub struct VideoDecoder {
    child: Child,
    stdout: ChildStdout,
    pub w: u32,
    pub h: u32,
    fps: f64,
    start: f64,
    next_idx: i64,
    cur: Pixmap,
    have: bool,
    eof: bool,
}

impl VideoDecoder {
    pub fn new(path: &Path, start: f64, w: u32, h: u32, fps: f64, realtime: bool) -> Option<Self> {
        let mut cmd = media::ffmpeg();
        if realtime {
            cmd.arg("-re");
        }
        if start > 0.0 {
            cmd.args(["-ss", &format!("{start:.4}")]);
        }
        cmd.arg("-i")
            .arg(path)
            .args(["-an", "-sn", "-vf"])
            .arg(format!("fps={fps},scale={w}:{h}:flags=bilinear,format=rgba"))
            .args(["-f", "rawvideo", "-"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = cmd.spawn().ok()?;
        let stdout = child.stdout.take()?;
        Some(Self {
            child,
            stdout,
            w,
            h,
            fps,
            start,
            next_idx: 0,
            cur: Pixmap::new(w, h)?,
            have: false,
            eof: false,
        })
    }

    /// Frame for source time `t`, or None if the decoder can't reach it by
    /// reading forward (caller should restart it).
    pub fn frame_at(&mut self, t: f64) -> Option<&Pixmap> {
        let target = ((t - self.start) * self.fps + 1e-4).floor() as i64;
        if target < self.next_idx - 1 || target > self.next_idx + (self.fps * 3.0) as i64 {
            return None;
        }
        while self.next_idx <= target && !self.eof {
            match self.stdout.read_exact(self.cur.data_mut()) {
                Ok(()) => {
                    self.have = true;
                    self.next_idx += 1;
                }
                Err(_) => self.eof = true,
            }
        }
        if self.have { Some(&self.cur) } else { None }
    }
}

impl Drop for VideoDecoder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ---------------------------------------------------------------- text

pub struct TextEngine {
    fonts: HashMap<String, FontArc>,
    cache: HashMap<u64, Pixmap>,
}

impl Default for TextEngine {
    fn default() -> Self {
        Self { fonts: HashMap::new(), cache: HashMap::new() }
    }
}

fn find_font_file(family: &str) -> Option<PathBuf> {
    if let Ok(out) = std::process::Command::new("fc-match").args(["-f", "%{file}", family]).output() {
        let p = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
        if p.is_file() {
            return Some(p);
        }
    }
    [
        "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/noto/NotoSans-Bold.ttf",
        "/usr/share/fonts/liberation/LiberationSans-Bold.ttf",
    ]
    .iter()
    .map(PathBuf::from)
    .find(|p| p.is_file())
}

impl TextEngine {
    pub fn font(&mut self, family: &str) -> FontArc {
        if let Some(f) = self.fonts.get(family) {
            return f.clone();
        }
        let f = find_font_file(family)
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| FontArc::try_from_vec(b).ok())
            .unwrap_or_else(|| {
                FontArc::try_from_slice(epaint_default_fonts::UBUNTU_LIGHT).expect("bundled font")
            });
        self.fonts.insert(family.to_string(), f.clone());
        f
    }

    fn layout(&mut self, ann: &TextAnn, scale: f32) -> (FontArc, PxScale, Vec<(f32, String)>, f32, f32) {
        let font = self.font(&ann.family);
        let px = PxScale::from((ann.size * scale).max(1.0));
        let sf = font.as_scaled(px);
        let line_h = sf.height() + sf.line_gap();
        let mut lines = vec![];
        let mut max_w: f32 = 0.0;
        for line in ann.text.split('\n') {
            let mut w = 0.0;
            let mut prev = None;
            for ch in line.chars() {
                let id = sf.glyph_id(ch);
                if let Some(p) = prev {
                    w += sf.kern(p, id);
                }
                w += sf.h_advance(id);
                prev = Some(id);
            }
            max_w = max_w.max(w);
            lines.push((w, line.to_string()));
        }
        let h = line_h * lines.len().max(1) as f32;
        (font, px, lines, max_w, h)
    }

    /// Box size (with padding) in canvas units.
    pub fn measure(&mut self, ann: &TextAnn) -> (f32, f32) {
        let (_, _, _, w, h) = self.layout(ann, 1.0);
        (w + ann.padding * 2.0, h + ann.padding * 2.0)
    }

    /// Rasterise the text box at `scale` (device pixels per canvas unit).
    pub fn render(&mut self, ann: &TextAnn, scale: f32) -> Option<&Pixmap> {
        let key = media::hash_str(&format!("{:?}|{:.3}", ann, scale));
        if !self.cache.contains_key(&key) {
            if self.cache.len() > 64 {
                self.cache.clear();
            }
            let (font, px, lines, tw, th) = self.layout(ann, scale);
            let pad = ann.padding * scale;
            let w = (tw + pad * 2.0).ceil().max(1.0) as u32;
            let h = (th + pad * 2.0).ceil().max(1.0) as u32;
            let mut pm = Pixmap::new(w, h)?;
            if ann.background[3] > 0 {
                let mut paint = Paint::default();
                paint.set_color_rgba8(ann.background[0], ann.background[1], ann.background[2], ann.background[3]);
                paint.anti_alias = true;
                if let Some(path) = rounded_rect(0.0, 0.0, w as f32, h as f32, ann.corner * scale) {
                    pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
                }
            }
            let sf = font.as_scaled(px);
            let line_h = sf.height() + sf.line_gap();
            let [cr, cg, cb, ca] = ann.color;
            let (pw, ph) = (w as i32, h as i32);
            let data = pm.data_mut();
            for (li, (lw, line)) in lines.iter().enumerate() {
                let mut x = pad + (tw - lw) / 2.0;
                let y = pad + li as f32 * line_h + sf.ascent();
                let mut prev = None;
                for ch in line.chars() {
                    let id = sf.glyph_id(ch);
                    if let Some(p) = prev {
                        x += sf.kern(p, id);
                    }
                    let g = id.with_scale_and_position(px, point(x, y));
                    x += sf.h_advance(id);
                    prev = Some(id);
                    if let Some(og) = font.outline_glyph(g) {
                        let b = og.px_bounds();
                        og.draw(|gx, gy, cov| {
                            let ix = b.min.x as i32 + gx as i32;
                            let iy = b.min.y as i32 + gy as i32;
                            if ix < 0 || iy < 0 || ix >= pw || iy >= ph {
                                return;
                            }
                            let a = cov.clamp(0.0, 1.0) * ca as f32 / 255.0;
                            let i = ((iy * pw + ix) * 4) as usize;
                            for (c, v) in [cr, cg, cb].iter().enumerate() {
                                let d = data[i + c] as f32;
                                data[i + c] = (*v as f32 * a + d * (1.0 - a)).round() as u8;
                            }
                            let da = data[i + 3] as f32;
                            data[i + 3] = (255.0 * a + da * (1.0 - a)).round() as u8;
                        });
                    }
                }
            }
            self.cache.insert(key, pm);
        }
        self.cache.get(&key)
    }
}

pub fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let mut pb = PathBuilder::new();
    if r <= 0.5 {
        pb.push_rect(Rect::from_xywh(x, y, w, h)?);
        return pb.finish();
    }
    let k = 0.5523 * r;
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

// ---------------------------------------------------------------- compositor

pub struct Renderer {
    decoders: HashMap<Id, VideoDecoder>,
    images: HashMap<Id, Pixmap>,
    cursor_logs: HashMap<Id, Vec<(f32, f32, f32)>>,
    pub text: TextEngine,
    /// Decoders pace themselves at real time (preview playback).
    pub realtime: bool,
}

impl Default for Renderer {
    fn default() -> Self {
        Self {
            decoders: HashMap::new(),
            images: HashMap::new(),
            cursor_logs: HashMap::new(),
            text: TextEngine::default(),
            realtime: false,
        }
    }
}

/// Size of a clip's content in canvas units (before its own scale).
pub fn content_size(p: &Project, clip: &Clip, text: &mut TextEngine) -> (f32, f32) {
    match &clip.content {
        ClipContent::Media { media_id } => p
            .media(*media_id)
            .map(|m| (m.width.max(1) as f32, m.height.max(1) as f32))
            .unwrap_or((1.0, 1.0)),
        ClipContent::Text(t) => text.measure(t),
        ClipContent::Shape(s) => (s.w, s.h),
    }
}

/// Transition-adjusted (dx, dy, scale multiplier, opacity multiplier).
fn transition_mods(p: &Project, c: &Clip, t: f64) -> (f32, f32, f32, f32) {
    let (mut dx, mut dy, mut sm, mut om) = (0.0, 0.0, 1.0, 1.0);
    let w = p.width as f32;
    let h = p.height as f32;
    let mut apply = |tr: &Transition, prog: f32, entering: bool| {
        let q = 1.0 - prog;
        let sign = if entering { 1.0 } else { -1.0 };
        match tr.kind {
            TransitionKind::Fade => om *= prog,
            TransitionKind::SlideLeft => dx += sign * q * w,
            TransitionKind::SlideRight => dx -= sign * q * w,
            TransitionKind::SlideUp => dy += sign * q * h,
            TransitionKind::SlideDown => dy -= sign * q * h,
            TransitionKind::Zoom => {
                sm *= prog.max(0.01);
                om *= prog;
            }
        }
    };
    let lt = (t - c.start) as f32;
    let rem = (c.end() - t) as f32;
    if let Some(tr) = &c.trans_in {
        if tr.duration > 0.0 && lt < tr.duration {
            apply(tr, ease(lt / tr.duration), true);
        }
    }
    if let Some(tr) = &c.trans_out {
        if tr.duration > 0.0 && rem < tr.duration {
            apply(tr, ease(rem / tr.duration), false);
        }
    }
    (dx, dy, sm, om)
}

fn ease(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Zoom-n-pan view transform for an output `out_w` pixels wide, and the
/// zoom factor (>= 1).
pub fn view_transform(p: &Project, t: f64, out_w: f32) -> (Transform, f32) {
    let (z, zx, zy) = p.zoom_at(t);
    if z <= 1.001 {
        return (Transform::identity(), 1.0);
    }
    let k = out_w / p.width as f32;
    let out_h = out_w * p.height as f32 / p.width as f32;
    let (cx, cy) = clamp_zoom_centre(p, z, zx, zy);
    let ts = Transform::from_translate(out_w / 2.0, out_h / 2.0)
        .pre_scale(z, z)
        .pre_translate(-cx * k, -cy * k);
    (ts, z)
}

/// Keep the zoomed view inside the canvas.
pub fn clamp_zoom_centre(p: &Project, z: f32, cx: f32, cy: f32) -> (f32, f32) {
    let w = p.width as f32;
    let h = p.height as f32;
    let half_w = w / (2.0 * z.max(1.0));
    let half_h = h / (2.0 * z.max(1.0));
    (cx.clamp(half_w, w - half_w), cy.clamp(half_h, h - half_h))
}

/// Clip-local -> output-device transform.
pub fn clip_transform(p: &Project, c: &Clip, t: f64, k: f32, size: (f32, f32)) -> (Transform, f32) {
    let (dx, dy, sm, om) = transition_mods(p, c, t);
    let s = c.xform.scale * sm * k;
    let ts = Transform::from_translate((c.xform.cx + dx) * k, (c.xform.cy + dy) * k)
        .pre_rotate(c.xform.rotation)
        .pre_scale(s, s)
        .pre_translate(-size.0 / 2.0, -size.1 / 2.0);
    (ts, (c.opacity * om).clamp(0.0, 1.0))
}

fn paint_rgba(c: [u8; 4]) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c[0], c[1], c[2], c[3]);
    p.anti_alias = true;
    p
}

fn with_alpha(c: [u8; 4], o: f32) -> [u8; 4] {
    [c[0], c[1], c[2], (c[3] as f32 * o).round() as u8]
}

impl Renderer {
    pub fn new(realtime: bool) -> Self {
        Self { realtime, ..Default::default() }
    }

    fn image(&mut self, m: &MediaItem) -> Option<&Pixmap> {
        if !self.images.contains_key(&m.id) {
            let (w, h, mut data) = media::grab_frame(&m.path, 0.0, 4096, 4096).ok()?;
            for px in data.chunks_exact_mut(4) {
                let a = px[3] as u32;
                for c in &mut px[..3] {
                    *c = ((*c as u32 * a + 127) / 255) as u8;
                }
            }
            let pm = Pixmap::from_vec(data, tiny_skia::IntSize::from_wh(w, h)?)?;
            self.images.insert(m.id, pm);
        }
        self.images.get(&m.id)
    }

    fn video_frame(&mut self, clip_id: Id, m: &MediaItem, src_t: f64, dw: u32, dh: u32, fps: f64) -> Option<&Pixmap> {
        let restart = match self.decoders.get_mut(&clip_id) {
            None => true,
            Some(d) => d.w != dw || d.h != dh || d.frame_at(src_t).is_none(),
        };
        if restart {
            self.decoders.remove(&clip_id);
            let d = VideoDecoder::new(&m.path, src_t.max(0.0), dw, dh, fps, self.realtime)?;
            self.decoders.insert(clip_id, d);
        }
        self.decoders.get_mut(&clip_id)?.frame_at(src_t)
    }

    pub fn render(&mut self, p: &Project, t: f64, out_w: u32) -> Pixmap {
        let out_w = out_w.max(2);
        let out_h = ((out_w as f64 * p.height as f64 / p.width as f64).round() as u32).max(2);
        let k = out_w as f32 / p.width as f32;
        let mut out = Pixmap::new(out_w, out_h).expect("pixmap");
        let bg = p.background;
        out.fill(Color::from_rgba8(bg[0], bg[1], bg[2], 255));
        let mut used: Vec<Id> = vec![];

        // zoom-n-pan is a view transform applied to every layer, so sources
        // are sampled at the zoomed resolution instead of upscaling the frame
        let (view, z) = view_transform(p, t, out_w as f32);

        for track in &p.tracks {
            if track.hidden {
                continue;
            }
            for clip in track.clips.iter().filter(|c| c.active_at(t) && !c.hide_video) {
                let size = content_size(p, clip, &mut self.text);
                let (ts, opacity) = clip_transform(p, clip, t, k, size);
                let ts = view.pre_concat(ts);
                if opacity <= 0.001 {
                    continue;
                }
                match &clip.content {
                    ClipContent::Media { media_id } => {
                        let Some(m) = p.media(*media_id) else { continue };
                        let src_t = clip.src_in + (t - clip.start);
                        let ppaint = PixmapPaint {
                            opacity,
                            blend_mode: BlendMode::SourceOver,
                            quality: FilterQuality::Bilinear,
                        };
                        match m.kind {
                            MediaKind::Audio => {}
                            MediaKind::Image => {
                                if let Some(img) = self.image(m) {
                                    let (iw, ih) = (img.width() as f32, img.height() as f32);
                                    let ts2 = ts.pre_scale(size.0 / iw, size.1 / ih);
                                    out.draw_pixmap(0, 0, img.as_ref(), &ppaint, ts2, None);
                                }
                            }
                            MediaKind::Video => {
                                let ds = (clip.xform.scale * k * z).min(1.0);
                                let dw = (((m.width as f32 * ds) as u32).max(2)) & !1;
                                let dh = (((m.height as f32 * ds) as u32).max(2)) & !1;
                                used.push(clip.id);
                                if let Some(fr) = self.video_frame(clip.id, m, src_t, dw, dh, p.fps as f64) {
                                    let ts2 = ts.pre_scale(size.0 / dw as f32, size.1 / dh as f32);
                                    out.draw_pixmap(0, 0, fr.as_ref(), &ppaint, ts2, None);
                                }
                                if clip.cursor.highlight {
                                    if let Some(log_path) = &m.cursor_log {
                                        let log = self
                                            .cursor_logs
                                            .entry(m.id)
                                            .or_insert_with(|| media::load_cursor_log(log_path));
                                        if let Some((cx, cy)) = media::cursor_at(log, src_t as f32) {
                                            let mut pt = [tiny_skia::Point::from_xy(cx, cy)];
                                            ts.map_points(&mut pt);
                                            let r = clip.cursor.radius * k * z;
                                            if let Some(c) = PathBuilder::from_circle(pt[0].x, pt[0].y, r) {
                                                out.fill_path(
                                                    &c,
                                                    &paint_rgba(with_alpha(clip.cursor.color, opacity)),
                                                    FillRule::Winding,
                                                    Transform::identity(),
                                                    None,
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    ClipContent::Text(ann) => {
                        // rasterise at device resolution, then place
                        let dev_scale = (clip.xform.scale * k * z).max(0.01);
                        if let Some(pm) = self.text.render(ann, dev_scale) {
                            let ts2 = ts.pre_scale(size.0 / pm.width() as f32, size.1 / pm.height() as f32);
                            let pp = PixmapPaint {
                                opacity,
                                blend_mode: BlendMode::SourceOver,
                                quality: FilterQuality::Bilinear,
                            };
                            out.draw_pixmap(0, 0, pm.as_ref(), &pp, ts2, None);
                        }
                    }
                    ClipContent::Shape(s) => draw_shape(&mut out, s, ts, opacity, k * z * clip.xform.scale),
                }
            }
        }
        self.decoders.retain(|id, _| used.contains(id));

        out
    }
}

fn draw_shape(out: &mut Pixmap, s: &ShapeAnn, ts: Transform, opacity: f32, dev_scale: f32) {
    let (w, h) = (s.w.max(1.0), s.h.max(1.0));
    let stroke = Stroke { width: s.stroke_width, line_cap: tiny_skia::LineCap::Round, ..Default::default() };
    let sp = paint_rgba(with_alpha(s.stroke, opacity));
    let fp = paint_rgba(with_alpha(s.fill, opacity));
    match s.kind {
        ShapeKind::Rectangle | ShapeKind::Ellipse | ShapeKind::Highlight => {
            let path = if s.kind == ShapeKind::Ellipse {
                Rect::from_xywh(0.0, 0.0, w, h).and_then(PathBuilder::from_oval)
            } else {
                rounded_rect(0.0, 0.0, w, h, if s.kind == ShapeKind::Highlight { 6.0 } else { 0.0 })
            };
            let Some(path) = path else { return };
            if s.fill[3] > 0 {
                let mut fp = fp;
                if s.kind == ShapeKind::Highlight {
                    fp.blend_mode = BlendMode::Multiply;
                }
                out.fill_path(&path, &fp, FillRule::Winding, ts, None);
            }
            if s.stroke[3] > 0 && s.stroke_width > 0.0 {
                out.stroke_path(&path, &sp, &stroke, ts, None);
            }
        }
        ShapeKind::Line | ShapeKind::Arrow => {
            let y = h / 2.0;
            let head_len = if s.kind == ShapeKind::Arrow { (s.stroke_width * 3.0).max(h * 0.6).min(w * 0.5) } else { 0.0 };
            let half = (s.stroke_width * 2.0).max(h * 0.5);
            let mut pb = PathBuilder::new();
            pb.move_to(s.stroke_width / 2.0, y);
            pb.line_to(w - head_len * 0.8, y);
            if let Some(path) = pb.finish() {
                out.stroke_path(&path, &sp, &stroke, ts, None);
            }
            if s.kind == ShapeKind::Arrow {
                let mut pb = PathBuilder::new();
                pb.move_to(w, y);
                pb.line_to(w - head_len, y - half);
                pb.line_to(w - head_len, y + half);
                pb.close();
                if let Some(path) = pb.finish() {
                    out.fill_path(&path, &sp, FillRule::Winding, ts, None);
                }
            }
        }
        ShapeKind::Blur => {
            let (x0, y0, x1, y1) = device_bbox(ts, w, h, out.width(), out.height());
            if x1 > x0 && y1 > y0 {
                let r = (s.amount * dev_scale).round().max(1.0) as usize;
                box_blur_region(out, x0, y0, x1, y1, r);
            }
        }
        ShapeKind::Spotlight => {
            let mut pts = [
                tiny_skia::Point::from_xy(0.0, 0.0),
                tiny_skia::Point::from_xy(w, 0.0),
                tiny_skia::Point::from_xy(w, h),
                tiny_skia::Point::from_xy(0.0, h),
            ];
            ts.map_points(&mut pts);
            let mut pb = PathBuilder::new();
            if let Some(r) = Rect::from_xywh(0.0, 0.0, out.width() as f32, out.height() as f32) {
                pb.push_rect(r);
            }
            pb.move_to(pts[0].x, pts[0].y);
            for q in &pts[1..] {
                pb.line_to(q.x, q.y);
            }
            pb.close();
            if let Some(path) = pb.finish() {
                let a = (s.amount.clamp(0.0, 255.0) * opacity) as u8;
                out.fill_path(&path, &paint_rgba([0, 0, 0, a]), FillRule::EvenOdd, Transform::identity(), None);
            }
        }
    }
}

fn device_bbox(ts: Transform, w: f32, h: f32, ow: u32, oh: u32) -> (usize, usize, usize, usize) {
    let mut pts = [
        tiny_skia::Point::from_xy(0.0, 0.0),
        tiny_skia::Point::from_xy(w, 0.0),
        tiny_skia::Point::from_xy(w, h),
        tiny_skia::Point::from_xy(0.0, h),
    ];
    ts.map_points(&mut pts);
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in pts {
        x0 = x0.min(p.x);
        y0 = y0.min(p.y);
        x1 = x1.max(p.x);
        y1 = y1.max(p.y);
    }
    (
        x0.max(0.0) as usize,
        y0.max(0.0) as usize,
        (x1.min(ow as f32)).max(0.0) as usize,
        (y1.min(oh as f32)).max(0.0) as usize,
    )
}

/// Three-pass box blur (approximates a Gaussian) of a region, in place.
fn box_blur_region(pm: &mut Pixmap, x0: usize, y0: usize, x1: usize, y1: usize, r: usize) {
    let stride = pm.width() as usize * 4;
    let rw = x1 - x0;
    let rh = y1 - y0;
    let data = pm.data_mut();
    let mut line: Vec<u8> = vec![];
    for _ in 0..3 {
        // horizontal
        for y in y0..y1 {
            line.clear();
            line.extend_from_slice(&data[y * stride + x0 * 4..y * stride + x1 * 4]);
            blur_line(&line, &mut data[y * stride + x0 * 4..y * stride + x1 * 4], rw, 4, r);
        }
        // vertical
        let mut col = vec![0u8; rh * 4];
        let mut res = vec![0u8; rh * 4];
        for x in x0..x1 {
            for y in 0..rh {
                let i = (y0 + y) * stride + x * 4;
                col[y * 4..y * 4 + 4].copy_from_slice(&data[i..i + 4]);
            }
            blur_line(&col, &mut res, rh, 4, r);
            for y in 0..rh {
                let i = (y0 + y) * stride + x * 4;
                data[i..i + 4].copy_from_slice(&res[y * 4..y * 4 + 4]);
            }
        }
    }
}

fn blur_line(src: &[u8], dst: &mut [u8], n: usize, step: usize, r: usize) {
    if n == 0 {
        return;
    }
    let r = r.min(n);
    let win = (2 * r + 1) as u32;
    for c in 0..4 {
        let at = |i: isize| -> u32 {
            let i = i.clamp(0, n as isize - 1) as usize;
            src[i * step + c] as u32
        };
        let mut sum: u32 = 0;
        for i in -(r as isize)..=(r as isize) {
            sum += at(i);
        }
        for i in 0..n {
            dst[i * step + c] = (sum / win) as u8;
            sum += at(i as isize + r as isize + 1);
            sum -= at(i as isize - r as isize);
        }
    }
}
