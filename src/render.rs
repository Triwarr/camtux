//! Frame compositor. The same code renders the editor preview (at a reduced
//! size) and the final export (at full size), so what you see is what you get.

use crate::media;
use crate::transitions;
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
        if !media::is_safe_media_path(path) {
            return None;
        }
        let mut cmd = media::ffmpeg();
        if realtime {
            cmd.arg("-re");
        }
        if start > 0.0 {
            cmd.args(["-ss", &format!("{start:.4}")]);
        }
        cmd.args(["-protocol_whitelist", media::PROTOCOLS, "-i"])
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

#[derive(Default)]
pub struct TextEngine {
    fonts: HashMap<String, FontArc>,
    cache: HashMap<u64, Pixmap>,
}


fn find_font_file(family: &str) -> Option<PathBuf> {
    if let Ok(out) = std::process::Command::new("fc-match").args(["-f", "%{file}", "--", family]).output() {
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
        if self.fonts.len() >= 12 {
            // the font box is free text: don't keep a font for every keystroke
            self.fonts.clear();
            self.cache.clear();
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
    pub fn render(&mut self, ann: &TextAnn, scale: f32, visible: usize) -> Option<&Pixmap> {
        // never rasterise a text box bigger than 4096 px on a side; the
        // compositor scales the bitmap to its on-screen size anyway
        let (bw, bh) = self.measure(ann);
        let scale = scale.min(4096.0 / bw.max(bh).max(1.0)).max(0.01);
        let scale = (scale * 64.0).round() / 64.0;
        let key = media::hash_str(&format!("{:?}|{:.3}|{visible}", ann, scale));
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
            let mut shown = 0usize;
            for (li, (lw, line)) in lines.iter().enumerate() {
                let mut x = pad + (tw - lw) / 2.0;
                let y = pad + li as f32 * line_h + sf.ascent();
                let mut prev = None;
                for ch in line.chars() {
                    shown += 1;
                    if shown > visible {
                        break;
                    }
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

#[derive(Default)]
pub struct Renderer {
    decoders: HashMap<Id, VideoDecoder>,
    images: HashMap<Id, Pixmap>,
    cursor_logs: HashMap<Id, std::sync::Arc<media::CursorLog>>,
    /// Cursor images from editable-cursor recordings, by (media, serial).
    cursor_imgs: HashMap<(Id, u32), (Pixmap, Pixmap)>,
    luts: HashMap<PathBuf, Option<std::sync::Arc<crate::color::Cube>>>,
    /// Reused clip mask (crop / rounded corners), cleared per use.
    mask_buf: Option<tiny_skia::Mask>,
    /// Reused full-frame layer for clips with masked or filtered transitions.
    scratch: Option<Pixmap>,
    pub text: TextEngine,
    /// Decoders pace themselves at real time (preview playback).
    pub realtime: bool,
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
    let fx = transitions::clip_fx(p, c, t, size);
    clip_transform_fx(c, t, k, size, &fx)
}

pub fn clip_transform_fx(c: &Clip, t: f64, k: f32, size: (f32, f32), fx: &transitions::Fx) -> (Transform, f32) {
    let x = c.xform_at(t);
    let s = x.scale * fx.scale * k;
    let (px, py) = (fx.pivot.0 * size.0, fx.pivot.1 * size.1);
    let ts = Transform::from_translate((x.cx + fx.dx) * k, (x.cy + fx.dy) * k)
        .pre_rotate(x.rotation + fx.rot)
        .pre_scale(s, s)
        .pre_translate(px, py)
        .pre_scale(fx.sx, fx.sy)
        .pre_translate(-px, -py)
        .pre_translate(-size.0 / 2.0, -size.1 / 2.0);
    (ts, (c.opacity * fx.opacity).clamp(0.0, 1.0))
}

/// Build the visible-area mask for a clip's reveals into `buf`. With an in
/// and an out reveal at once the two masks intersect. Returns false when the
/// clip has no reveal (draw unmasked).
pub(crate) fn reveal_mask(buf: &mut Option<tiny_skia::Mask>, reveals: &[transitions::Reveal], out_w: u32, out_h: u32, size: (f32, f32), ts: Transform) -> bool {
    let mut have_mask = false;
    for rv in reveals {
        if buf.as_ref().map(|m| m.width() != out_w || m.height() != out_h).unwrap_or(true) {
            *buf = tiny_skia::Mask::new(out_w, out_h);
        }
        let Some(m) = buf.as_mut() else { return false };
        let piece = match rv {
            transitions::Reveal::Path(path, rule) => {
                if !have_mask {
                    m.clear();
                    m.fill_path(path, *rule, true, ts);
                    None
                } else {
                    let mut extra = tiny_skia::Mask::new(out_w, out_h);
                    if let Some(e) = extra.as_mut() {
                        e.fill_path(path, *rule, true, ts);
                    }
                    extra
                }
            }
            transitions::Reveal::Soft { from, to } => soft_mask(out_w, out_h, *from, *to, size, ts),
        };
        match piece {
            Some(pm) if have_mask => {
                for (a, b) in m.data_mut().iter_mut().zip(pm.data()) {
                    *a = ((*a as u16 * *b as u16 + 127) / 255) as u8;
                }
            }
            Some(pm) => m.data_mut().copy_from_slice(pm.data()),
            None => {}
        }
        have_mask = true;
    }
    have_mask
}

/// XFixes cursor image (premultiplied ARGB) to a pixmap plus a black
/// silhouette for its drop shadow.
fn cursor_pixmaps(img: &media::CursorImage) -> Option<(Pixmap, Pixmap)> {
    let (w, h) = (img.w as u32, img.h as u32);
    if w == 0 || h == 0 || img.argb.len() < (w * h) as usize {
        return None;
    }
    let mut pm = Pixmap::new(w, h)?;
    let mut sh = Pixmap::new(w, h)?;
    for ((d, s), v) in pm.data_mut().chunks_exact_mut(4).zip(sh.data_mut().chunks_exact_mut(4)).zip(&img.argb) {
        let a = (v >> 24) as u8;
        d[0] = ((v >> 16) as u8).min(a);
        d[1] = ((v >> 8) as u8).min(a);
        d[2] = (*v as u8).min(a);
        d[3] = a;
        s[3] = a;
    }
    Some((pm, sh))
}

#[allow(clippy::too_many_arguments)]
fn draw_click(out: &mut Pixmap, kind: crate::model::ClickFx, px: f32, py: f32, prog: f32, sc: f32, color: [u8; 4], opacity: f32) {
    use crate::model::ClickFx as C;
    let fade = (1.0 - prog) * opacity;
    let mut paint = paint_rgba([color[0], color[1], color[2], (color[3] as f32 * fade) as u8]);
    paint.anti_alias = true;
    let stroke = |w: f32| tiny_skia::Stroke { width: (w * sc).max(1.0), line_cap: tiny_skia::LineCap::Round, ..Default::default() };
    let ease = 1.0 - (1.0 - prog).powi(3);
    match kind {
        C::None => {}
        C::Rings => {
            for (delay, w) in [(0.0, 3.0), (0.2, 2.0)] {
                let p = ((prog - delay) / (1.0 - delay)).clamp(0.0, 1.0);
                if p <= 0.0 {
                    continue;
                }
                if let Some(c) = PathBuilder::from_circle(px, py, (8.0 + 38.0 * (1.0 - (1.0 - p).powi(3))) * sc) {
                    out.stroke_path(&c, &paint, &stroke(w), Transform::identity(), None);
                }
            }
        }
        C::Ripple => {
            let mut p2 = paint.clone();
            p2.set_color_rgba8(color[0], color[1], color[2], (color[3] as f32 * fade * 0.45) as u8);
            if let Some(c) = PathBuilder::from_circle(px, py, (6.0 + 44.0 * ease) * sc) {
                out.fill_path(&c, &p2, FillRule::Winding, Transform::identity(), None);
                out.stroke_path(&c, &paint, &stroke(1.5), Transform::identity(), None);
            }
        }
        C::Burst => {
            let mut pb = PathBuilder::new();
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::PI / 4.0;
                let (r0, r1) = ((10.0 + 22.0 * ease) * sc, (10.0 + 22.0 * ease + 14.0 * (1.0 - prog)) * sc);
                pb.move_to(px + r0 * a.cos(), py + r0 * a.sin());
                pb.line_to(px + r1 * a.cos(), py + r1 * a.sin());
            }
            if let Some(p) = pb.finish() {
                out.stroke_path(&p, &paint, &stroke(3.0), Transform::identity(), None);
            }
        }
        C::Target => {
            if let Some(c) = PathBuilder::from_circle(px, py, (50.0 - 40.0 * ease) * sc) {
                out.stroke_path(&c, &paint, &stroke(3.0), Transform::identity(), None);
            }
        }
        C::Dot => {
            if let Some(c) = PathBuilder::from_circle(px, py, 10.0 * sc * (1.0 + 0.3 * prog)) {
                out.fill_path(&c, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
    }
}

fn soft_mask(w: u32, h: u32, from: (f32, f32), to: (f32, f32), size: (f32, f32), ts: Transform) -> Option<tiny_skia::Mask> {
    let mut pm = Pixmap::new(w, h)?;
    let paint = Paint {
        shader: tiny_skia::LinearGradient::new(
        tiny_skia::Point::from_xy(from.0, from.1),
        tiny_skia::Point::from_xy(to.0 + 0.01, to.1 + 0.01),
        vec![tiny_skia::GradientStop::new(0.0, Color::BLACK), tiny_skia::GradientStop::new(1.0, Color::TRANSPARENT)],
        tiny_skia::SpreadMode::Pad,
        Transform::identity(),
        )?,
        ..Default::default()
    };
    pm.fill_rect(Rect::from_xywh(0.0, 0.0, size.0.max(1.0), size.1.max(1.0))?, &paint, ts, None);
    Some(tiny_skia::Mask::from_pixmap(pm.as_ref(), tiny_skia::MaskType::Alpha))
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

    /// Use `pm` (premultiplied) as the picture for image media `id`.
    pub fn preload_image(&mut self, id: Id, pm: Pixmap) {
        self.images.insert(id, pm);
    }

    fn lut(&mut self, look: &Look) -> Option<std::sync::Arc<crate::color::Cube>> {
        let p = look.lut.as_ref()?;
        self.luts
            .entry(p.clone())
            .or_insert_with(|| crate::color::Cube::load(p).ok().map(std::sync::Arc::new))
            .clone()
    }

    fn image(&mut self, m: &MediaItem) -> Option<&Pixmap> {
        if !self.images.contains_key(&m.id) {
            if self.images.len() >= 12 {
                self.images.clear();
            }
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

    /// Cursor effects for a screen recording with a cursor log: spotlight,
    /// magnifier, glow, highlight, the cursor itself (editable-cursor
    /// recordings) and click effects.
    #[allow(clippy::too_many_arguments)]
    fn draw_cursor_fx(&mut self, out: &mut Pixmap, m: &crate::model::MediaItem, c: &crate::model::CursorFx, t: f32, ts: Transform, size: (f32, f32), opacity: f32) {
        let Some(path) = &m.cursor_log else { return };
        let log = self.cursor_logs.entry(m.id).or_insert_with(|| std::sync::Arc::new(media::load_cursor_log(path))).clone();
        let draw_cursor = log.layer && !c.hide_cursor && !log.images.is_empty();
        if !c.any() && !draw_cursor {
            return;
        }
        let Some((cx, cy)) = log.smooth_at(t, c.smoothing) else { return };
        let mut pt = [tiny_skia::Point::from_xy(cx, cy)];
        ts.map_points(&mut pt);
        let (px, py) = (pt[0].x, pt[0].y);
        // device pixels per recording pixel
        let sc = (ts.sx * ts.sx + ts.ky * ts.ky).sqrt().max(0.01);
        // the clip's outline on screen
        let quad = {
            let mut q = [(0.0, 0.0), (size.0, 0.0), (size.0, size.1), (0.0, size.1)].map(|(x, y)| tiny_skia::Point::from_xy(x, y));
            ts.map_points(&mut q);
            let mut pb = PathBuilder::new();
            pb.move_to(q[0].x, q[0].y);
            for p in &q[1..] {
                pb.line_to(p.x, p.y);
            }
            pb.close();
            pb.finish()
        };
        let col = |c: [u8; 4], a: f32| Color::from_rgba8(c[0], c[1], c[2], (c[3] as f32 * a.clamp(0.0, 1.0)) as u8);
        if c.spotlight
            && let Some(q) = &quad
        {
            let r = c.spot_radius * sc;
            let mut paint = Paint { anti_alias: true, ..Default::default() };
            if let Some(sh) = tiny_skia::RadialGradient::new(
                tiny_skia::Point::from_xy(px, py),
                0.0,
                tiny_skia::Point::from_xy(px, py),
                r,
                vec![
                    tiny_skia::GradientStop::new(0.0, Color::TRANSPARENT),
                    tiny_skia::GradientStop::new(0.75, Color::TRANSPARENT),
                    tiny_skia::GradientStop::new(1.0, Color::from_rgba(0.0, 0.0, 0.0, (c.spot_dim * opacity).clamp(0.0, 1.0)).unwrap_or(Color::BLACK)),
                ],
                tiny_skia::SpreadMode::Pad,
                Transform::identity(),
            ) {
                paint.shader = sh;
                out.fill_path(q, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
        if c.glow {
            let r = c.radius * 2.2 * sc;
            let mut paint = Paint { anti_alias: true, ..Default::default() };
            if let Some(sh) = tiny_skia::RadialGradient::new(
                tiny_skia::Point::from_xy(px, py),
                0.0,
                tiny_skia::Point::from_xy(px, py),
                r,
                vec![tiny_skia::GradientStop::new(0.0, col(c.color, 1.4 * opacity)), tiny_skia::GradientStop::new(1.0, Color::TRANSPARENT)],
                tiny_skia::SpreadMode::Pad,
                Transform::identity(),
            ) && let Some(circ) = PathBuilder::from_circle(px, py, r)
            {
                paint.shader = sh;
                out.fill_path(&circ, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
        if c.highlight
            && let Some(circ) = PathBuilder::from_circle(px, py, c.radius * sc)
        {
            out.fill_path(&circ, &paint_rgba(with_alpha(c.color, opacity)), FillRule::Winding, Transform::identity(), None);
        }
        if draw_cursor {
            let serial = log.sample(t).map(|s| s.4).unwrap_or(0);
            let img = log.images.iter().find(|i| i.serial == serial).or(log.images.first());
            if let Some(img) = img {
                let key = (m.id, img.serial);
                if !self.cursor_imgs.contains_key(&key)
                    && let Some(pair) = cursor_pixmaps(img)
                {
                    self.cursor_imgs.insert(key, pair);
                }
                if let Some((pm, shadow)) = self.cursor_imgs.get(&key) {
                    let s = sc * c.cursor_scale;
                    let at = Transform::from_translate(px, py).pre_scale(s, s).pre_translate(-(img.xhot as f32), -(img.yhot as f32));
                    let paint = PixmapPaint { opacity, blend_mode: BlendMode::SourceOver, quality: FilterQuality::Bicubic };
                    if c.shadow {
                        let sp = PixmapPaint { opacity: opacity * 0.45, ..paint };
                        out.draw_pixmap(0, 0, shadow.as_ref(), &sp, at.post_translate(3.0 * s, 4.0 * s), None);
                    }
                    out.draw_pixmap(0, 0, pm.as_ref(), &paint, at, None);
                }
            }
        }
        if c.magnify {
            let r = (c.mag_radius * sc).max(4.0);
            let src_r = r / c.mag_zoom.max(1.0);
            let (x0, y0) = ((px - src_r).floor() as i32, (py - src_r).floor() as i32);
            let side = (src_r * 2.0).ceil() as u32 + 2;
            if let Some(mut region) = Pixmap::new(side, side) {
                region.draw_pixmap(-x0, -y0, out.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                let z = c.mag_zoom.max(1.0);
                let st = Transform::from_translate(px, py).pre_scale(z, z).pre_translate(x0 as f32 - px, y0 as f32 - py);
                let paint = Paint {
                    anti_alias: true,
                    shader: tiny_skia::Pattern::new(region.as_ref(), tiny_skia::SpreadMode::Pad, FilterQuality::Bilinear, opacity, st),
                    ..Default::default()
                };
                if let Some(circ) = PathBuilder::from_circle(px, py, r) {
                    let mut shadow = paint_rgba([0, 0, 0, (70.0 * opacity) as u8]);
                    shadow.anti_alias = true;
                    if let Some(sh) = PathBuilder::from_circle(px + 3.0, py + 5.0, r + 2.0) {
                        out.fill_path(&sh, &shadow, FillRule::Winding, Transform::identity(), None);
                    }
                    out.fill_path(&circ, &paint, FillRule::Winding, Transform::identity(), None);
                    let mut ring = paint_rgba([255, 255, 255, (220.0 * opacity) as u8]);
                    ring.anti_alias = true;
                    out.stroke_path(&circ, &ring, &tiny_skia::Stroke { width: (2.5 * sc).max(1.5), ..Default::default() }, Transform::identity(), None);
                }
            }
        }
        // click effects
        const CLICK: f32 = 0.7;
        for (when, bit) in log.presses(t - CLICK, t) {
            let kind = if bit == 1 { c.left_click } else { c.right_click };
            let prog = ((t - when) / CLICK).clamp(0.0, 1.0);
            draw_click(out, kind, px, py, prog, sc, c.click_color, opacity);
        }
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
                        if let Some(img) = self.image(m) {
                            draw_media(out, &mut mask_buf, img, &clip.look, cube.as_deref(), ts, size, &ppaint, k * z, xs);
                        }
                        self.mask_buf = mask_buf;
                    }
                    MediaKind::Video => {
                        let ds = (clip.xform_at(t).scale * k * z).min(1.0);
                        let dw = (((m.width as f32 * ds) as u32).max(2)) & !1;
                        let dh = (((m.height as f32 * ds) as u32).max(2)) & !1;
                        used.push(clip.id);
                        let xs = clip.xform_at(t).scale;
                        let cube = self.lut(&clip.look);
                        let mut mask_buf = self.mask_buf.take();
                        if let Some(fr) = self.video_frame(clip.id, m, src_t, dw, dh, p.fps as f64) {
                            draw_media(out, &mut mask_buf, fr, &clip.look, cube.as_deref(), ts, size, &ppaint, k * z, xs);
                        }
                        self.mask_buf = mask_buf;
                        self.draw_cursor_fx(out, m, &clip.cursor, src_t as f32, ts, size, opacity);
                    }
                }
            }
            ClipContent::Text(ann) => {
                // rasterise at device resolution, then place
                let dev_scale = (clip.xform_at(t).scale * k * z).max(0.01);
                let visible = if ann.typewriter > 0.0 {
                    let n = ann.text.chars().filter(|c| *c != '\n').count() as f64;
                    ((t - clip.start) / ann.typewriter as f64 * n).ceil().max(0.0) as usize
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
            ClipContent::Shape(s) => draw_shape(out, s, ts, opacity, k * z * clip.xform_at(t).scale),
        }
    }

    pub fn render(&mut self, p: &Project, t: f64, out_w: u32) -> Pixmap {
        let out_w = out_w.max(2);
        let out_h = ((out_w as f64 * p.height as f64 / p.width as f64).round() as u32).max(2);
        let k = out_w as f32 / p.width as f32;
        let out_w = out_w.min(8192);
        let out_h = out_h.clamp(2, 8192);
        let Some(mut out) = Pixmap::new(out_w, out_h) else { return Pixmap::new(2, 2).unwrap() };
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
                let fx = transitions::clip_fx(p, clip, t, size);
                let (ts, opacity) = clip_transform_fx(clip, t, k, size, &fx);
                let ts = view.pre_concat(ts);
                if opacity > 0.001 {
                    if fx.needs_layer() {
                        // draw into a scratch layer, run pixel effects, then
                        // composite through the reveal mask
                        let mut layer = match self.scratch.take() {
                            Some(mut l) if l.width() == out_w && l.height() == out_h => {
                                l.fill(Color::TRANSPARENT);
                                l
                            }
                            _ => Pixmap::new(out_w, out_h).unwrap_or_else(|| Pixmap::new(2, 2).unwrap()),
                        };
                        self.draw_clip(&mut layer, p, clip, t, ts, size, opacity, k, z, &mut used);
                        transitions::apply_layer(&mut layer, &fx.layer, k * z);
                        // dips tint only the pixels the clip itself draws
                        transitions::apply_overlays(&mut layer, &fx.overlay);
                        let have_mask = reveal_mask(&mut self.mask_buf, &fx.reveal, out_w, out_h, size, ts);
                        let mask = if have_mask { self.mask_buf.as_ref() } else { None };
                        out.draw_pixmap(0, 0, layer.as_ref(), &PixmapPaint::default(), Transform::identity(), mask);
                        self.scratch = Some(layer);
                    } else {
                        self.draw_clip(&mut out, p, clip, t, ts, size, opacity, k, z, &mut used);
                    }
                }
            }
        }
        self.decoders.retain(|id, _| used.contains(id));

        out
    }
}

/// Draw a media frame with its Look: colour adjustments, colour key,
/// crop/rounded corners (as a mask), drop shadow and border.
#[allow(clippy::too_many_arguments)]
fn draw_media(out: &mut Pixmap, mask_buf: &mut Option<tiny_skia::Mask>, fr: &Pixmap, look: &Look, cube: Option<&crate::color::Cube>, ts: Transform, size: (f32, f32), ppaint: &PixmapPaint, dev: f32, xscale: f32) {
    let (fw, fh) = (fr.width() as f32, fr.height() as f32);
    let ts2 = ts.pre_scale(size.0 / fw, size.1 / fh);
    let processed;
    let src: &Pixmap = if look.adjusts_pixels() {
        processed = adjust_pixels(fr, look, cube);
        &processed
    } else {
        fr
    };
    let [cl, ct, cr, cb] = look.crop.map(|v| v.max(0.0));
    let (x0, y0) = (cl.min(size.0 - 2.0), ct.min(size.1 - 2.0));
    let (w, h) = ((size.0 - cl - cr).max(2.0), (size.1 - ct - cb).max(2.0));
    let xscale = xscale.max(0.01);
    let Some(path) = rounded_rect(x0, y0, w, h, look.corner / xscale) else { return };
    let (ow, oh) = (out.width(), out.height());

    if look.blur_fill {
        // enlarged, blurred copy behind the clip at 1/8 size, then scaled up
        let (sw, shh) = ((ow / 8).max(2), (oh / 8).max(2));
        if let Some(mut small) = Pixmap::new(sw, shh) {
            let s = (sw as f32 / fw).max(shh as f32 / fh) * 1.05;
            let t = Transform::from_translate((sw as f32 - fw * s) / 2.0, (shh as f32 - fh * s) / 2.0).pre_scale(s, s);
            small.draw_pixmap(0, 0, src.as_ref(), &PixmapPaint { quality: FilterQuality::Bilinear, ..Default::default() }, t, None);
            box_blur_region(&mut small, 0, 0, sw as usize, shh as usize, ((sw.min(shh) as usize) / 12).max(3));
            let pp = PixmapPaint { opacity: ppaint.opacity, quality: FilterQuality::Bilinear, ..Default::default() };
            out.draw_pixmap(0, 0, small.as_ref(), &pp, Transform::from_scale(ow as f32 / sw as f32, oh as f32 / shh as f32), None);
        }
    }

    if look.shadow > 0.0 && look.shadow_opacity > 0.0 {
        // the shadow buffer only covers the clip's on-screen box plus blur room
        let off = look.shadow * 0.35 * dev;
        let r = (look.shadow * dev * 0.5).clamp(1.0, 200.0);
        let pad = (r * 3.0) as usize;
        let (bx0, by0, bx1, by1) = device_bbox(ts.post_translate(off, off), size.0, size.1, ow, oh);
        let (bx0, by0) = (bx0.saturating_sub(pad), by0.saturating_sub(pad));
        let (bx1, by1) = ((bx1 + pad).min(ow as usize), (by1 + pad).min(oh as usize));
        if bx1 > bx0 && by1 > by0
            && let Some(mut sh) = Pixmap::new((bx1 - bx0) as u32, (by1 - by0) as u32) {
                let a = (look.shadow_opacity * ppaint.opacity * 255.0).clamp(0.0, 255.0) as u8;
                let local = ts.post_translate(off - bx0 as f32, off - by0 as f32);
                sh.fill_path(&path, &paint_rgba([0, 0, 0, a]), FillRule::Winding, local, None);
                let (sw, shh) = (sh.width() as usize, sh.height() as usize);
                box_blur_region(&mut sh, 0, 0, sw, shh, r as usize);
                out.draw_pixmap(bx0 as i32, by0 as i32, sh.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
            }
    }
    let mask = if look.needs_mask() {
        // reuse one frame-sized mask instead of allocating per clip per frame
        if mask_buf.as_ref().map(|m| m.width() != ow || m.height() != oh).unwrap_or(true) {
            *mask_buf = tiny_skia::Mask::new(ow, oh);
        }
        mask_buf.as_mut().map(|m| {
            m.clear();
            m.fill_path(&path, FillRule::Winding, true, ts);
            &*m
        })
    } else {
        None
    };
    out.draw_pixmap(0, 0, src.as_ref(), ppaint, ts2, mask);
    if look.vignette > 0.0 {
        let c = tiny_skia::Point::from_xy(x0 + w / 2.0, y0 + h / 2.0);
        let r = (w * w + h * h).sqrt() / 2.0;
        let a = (look.vignette.clamp(0.0, 1.0) * ppaint.opacity * 255.0) as u8;
        if let Some(shader) = tiny_skia::RadialGradient::new(
            c,
            0.0,
            c,
            r,
            vec![
                tiny_skia::GradientStop::new(0.45, Color::from_rgba8(0, 0, 0, 0)),
                tiny_skia::GradientStop::new(1.0, Color::from_rgba8(0, 0, 0, a)),
            ],
            tiny_skia::SpreadMode::Pad,
            Transform::identity(),
        ) {
            let paint = Paint { shader, anti_alias: true, ..Default::default() };
            out.fill_path(&path, &paint, FillRule::Winding, ts, None);
        }
    }
    if look.border > 0.0 && look.border_color[3] > 0 {
        let stroke = Stroke { width: look.border / xscale, ..Default::default() };
        out.stroke_path(&path, &paint_rgba(with_alpha(look.border_color, ppaint.opacity)), &stroke, ts, None);
    }
}

/// Brightness / contrast / saturation and colour key on a premultiplied frame.
fn adjust_pixels(fr: &Pixmap, look: &Look, cube: Option<&crate::color::Cube>) -> Pixmap {
    let mut pm = fr.clone();
    let mut luts = [[0u8; 256]; 3];
    let warm = [look.temperature * 28.0, look.temperature * 6.0, -look.temperature * 30.0];
    for (ch, lut) in luts.iter_mut().enumerate() {
        for (i, v) in lut.iter_mut().enumerate() {
            let x = (i as f32 - 128.0) * look.contrast + 128.0 + look.brightness * 255.0 + warm[ch];
            // colour wheels: lift / gamma / gain
            let mut n = (x / 255.0).clamp(0.0, 1.0);
            n = look.gain[ch] * (n + look.lift[ch] * (1.0 - n));
            n = n.clamp(0.0, 1.0).powf(1.0 / look.gamma[ch].max(0.05));
            *v = (n * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    let sat = look.saturation;
    let key = look.chroma_color.map(|c| c as f32);
    let tol = look.chroma_tolerance.clamp(0.01, 1.0) * 441.0;
    let soft = 0.15 * 441.0;
    for px in pm.data_mut().chunks_exact_mut(4) {
        let a = px[3];
        if a == 0 {
            continue;
        }
        if look.chroma {
            let d = ((px[0] as f32 - key[0]).powi(2) + (px[1] as f32 - key[1]).powi(2) + (px[2] as f32 - key[2]).powi(2)).sqrt();
            if d < tol + soft {
                let k = ((d - tol) / soft).clamp(0.0, 1.0);
                for c in px.iter_mut() {
                    *c = (*c as f32 * k) as u8;
                }
                if px[3] == 0 {
                    continue;
                }
            }
        }
        let (mut r, mut g, mut b) = (luts[0][px[0] as usize] as f32, luts[1][px[1] as usize] as f32, luts[2][px[2] as usize] as f32);
        if (sat - 1.0).abs() > 0.001 {
            let l = 0.299 * r + 0.587 * g + 0.114 * b;
            r = l + (r - l) * sat;
            g = l + (g - l) * sat;
            b = l + (b - l) * sat;
        }
        let amax = px[3] as f32;
        if let Some(cube) = cube {
            let o = cube.apply([r / amax, g / amax, b / amax]);
            let m = look.lut_mix.clamp(0.0, 1.0);
            r += (o[0] * amax - r) * m;
            g += (o[1] * amax - g) * m;
            b += (o[2] * amax - b) * m;
        }
        px[0] = r.clamp(0.0, amax) as u8;
        px[1] = g.clamp(0.0, amax) as u8;
        px[2] = b.clamp(0.0, amax) as u8;
    }
    pm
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

#[cfg(test)]
mod cursor_tests {
    use super::*;
    

    #[test]
    fn cursor_effects_draw() {
        let dir = std::env::temp_dir().join(format!("camtux-cursor-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let video = dir.join("screen.mp4");
        let ok = std::process::Command::new("ffmpeg")
            .args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=c=0x808080:s=320x180:d=2", "-pix_fmt", "yuv420p"])
            .arg(&video)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            eprintln!("no ffmpeg");
            return;
        }
        // a 4x4 opaque red cursor, a click at 0.5 s, cursor at (100, 60)
        let log = crate::media::CursorLog {
            layer: true,
            samples: vec![crate::media::CursorSample(0.0, 100.0, 60.0, 0, 7), crate::media::CursorSample(0.5, 100.0, 60.0, 1, 7), crate::media::CursorSample(0.6, 100.0, 60.0, 0, 7)],
            images: vec![crate::media::CursorImage { serial: 7, w: 4, h: 4, xhot: 0, yhot: 0, argb: vec![0xFFFF0000; 16] }],
        };
        let lp = dir.join("cursor.json");
        std::fs::write(&lp, serde_json::to_string(&log).unwrap()).unwrap();
        let mut p = Project { width: 320, height: 180, ..Default::default() };
        let id = p.new_id();
        p.media.push(MediaItem { id, path: video.clone(), kind: MediaKind::Video, duration: 2.0, width: 320, height: 180, has_audio: false, cursor_log: Some(lp) });
        let mut c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 2.0);
        c.xform = Xform { cx: 160.0, cy: 90.0, scale: 1.0, rotation: 0.0 };
        p.tracks[0].clips.push(c);
        let mut r = Renderer::new(false);
        let plain = r.render(&p, 0.7, 320);
        // the cursor itself is drawn from the log (red at its hotspot)
        let cur = plain.pixel(101, 61).unwrap();
        assert!(cur.red() > 200 && cur.green() < 60, "cursor not drawn: {cur:?}");
        // hidden cursor: grey again
        p.tracks[0].clips[0].cursor.hide_cursor = true;
        let hidden = r.render(&p, 0.7, 320);
        assert!(hidden.pixel(101, 61).unwrap().red() < 160);
        // spotlight dims the far corner, not the cursor area
        let fx = &mut p.tracks[0].clips[0].cursor;
        fx.spotlight = true;
        fx.spot_radius = 40.0;
        let lit = r.render(&p, 0.7, 320);
        assert!(lit.pixel(310, 170).unwrap().red() < plain.pixel(310, 170).unwrap().red(), "corner not dimmed");
        assert_eq!(lit.pixel(100, 60).unwrap().red(), hidden.pixel(100, 60).unwrap().red(), "cursor area dimmed");
        // click rings appear right after the click and are gone later
        let fx = &mut p.tracks[0].clips[0].cursor;
        fx.spotlight = false;
        fx.left_click = ClickFx::Ripple;
        let during = r.render(&p, 0.75, 320);
        let after = r.render(&p, 1.6, 320);
        assert!(during.data() != after.data(), "no click effect");
        // the magnifier changes the picture around the cursor
        let fx = &mut p.tracks[0].clips[0].cursor;
        fx.left_click = ClickFx::None;
        fx.hide_cursor = false;
        fx.magnify = true;
        fx.mag_radius = 30.0;
        let mag = r.render(&p, 1.6, 320);
        assert!(mag.pixel(104, 64).unwrap().red() > 200, "magnified cursor should be bigger");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
