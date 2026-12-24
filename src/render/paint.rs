//! Pixels: looks, crops, shadows, shapes, blur.

use super::*;

pub(super) fn paint_rgba(c: [u8; 4]) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c[0], c[1], c[2], c[3]);
    p.anti_alias = true;
    p
}

pub(super) fn with_alpha(c: [u8; 4], o: f32) -> [u8; 4] {
    [c[0], c[1], c[2], (c[3] as f32 * o).round() as u8]
}

/// Draw a media frame with its Look: colour adjustments, colour key,
/// crop/rounded corners (as a mask), drop shadow and border.
#[allow(clippy::too_many_arguments)]
pub(super) fn draw_media(out: &mut Pixmap, mask_buf: &mut Option<tiny_skia::Mask>, fr: &Pixmap, look: &Look, cube: Option<&crate::color::Cube>, ts: Transform, size: (f32, f32), ppaint: &PixmapPaint, dev: f32, xscale: f32) {
    let (fw, fh) = (fr.width() as f32, fr.height() as f32);
    let ts2 = ts.pre_scale(size.0 / fw, size.1 / fh);
    let processed;
    let src: &Pixmap = if look.adjusts_pixels() {
        processed = adjust_pixels(fr, look, cube);
        &processed
    } else {
        fr
    };
    // see-through in places (a cut-out logo, a person before a green screen)?
    let cut_out = (look.shadow > 0.0 || look.vignette > 0.0) && src.data().as_chunks::<4>().0.iter().any(|p| p[3] < 250);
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
        // (a wide blur has no fine detail: made small, it is quick)
        let f = (r / 5.0).floor().clamp(1.0, 12.0);
        if bx1 > bx0 && by1 > by0
            && let Some(mut sh) = Pixmap::new(((bx1 - bx0) as f32 / f).ceil() as u32 + 1, ((by1 - by0) as f32 / f).ceil() as u32 + 1) {
                let a = (look.shadow_opacity * ppaint.opacity * 255.0).clamp(0.0, 255.0) as u8;
                let local = ts.post_translate(off - bx0 as f32, off - by0 as f32).post_scale(1.0 / f, 1.0 / f);
                if cut_out {
                    // the picture's own outline, in black
                    let mask = tiny_skia::Mask::new(sh.width(), sh.height()).map(|mut m| {
                        m.fill_path(&path, FillRule::Winding, true, local);
                        m
                    });
                    let pp = PixmapPaint { opacity: a as f32 / 255.0, quality: FilterQuality::Bilinear, ..Default::default() };
                    sh.draw_pixmap(0, 0, src.as_ref(), &pp, local.pre_scale(size.0 / fw, size.1 / fh), mask.as_ref());
                    for p in sh.data_mut().as_chunks_mut::<4>().0 {
                        (p[0], p[1], p[2]) = (0, 0, 0);
                    }
                } else {
                    sh.fill_path(&path, &paint_rgba([0, 0, 0, a]), FillRule::Winding, local, None);
                }
                let (sw, shh) = (sh.width() as usize, sh.height() as usize);
                box_blur_region(&mut sh, 0, 0, sw, shh, (r / f) as usize);
                let pp = PixmapPaint { quality: if f > 1.0 { FilterQuality::Bilinear } else { FilterQuality::Nearest }, ..Default::default() };
                out.draw_pixmap(0, 0, sh.as_ref(), &pp, Transform::from_translate(bx0 as f32, by0 as f32).pre_scale(f, f), None);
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
    let vignetted;
    let src = if look.vignette > 0.0 && cut_out {
        // on the picture itself, so it only darkens what is there
        let mut v = src.clone();
        let (sx, sy) = (fw / size.0, fh / size.1);
        if let Some(paint) = vignette((x0, y0, w, h), look.vignette, 1.0)
            && let Some(r) = Rect::from_xywh(0.0, 0.0, size.0, size.1)
        {
            v.fill_rect(r, &Paint { blend_mode: BlendMode::SourceAtop, ..paint }, Transform::from_scale(sx, sy), None);
        }
        vignetted = v;
        &vignetted
    } else {
        src
    };
    out.draw_pixmap(0, 0, src.as_ref(), ppaint, ts2, mask);
    if look.vignette > 0.0
        && !cut_out
        && let Some(paint) = vignette((x0, y0, w, h), look.vignette, ppaint.opacity)
    {
        out.fill_path(&path, &paint, FillRule::Winding, ts, None);
    }
    if look.border > 0.0 && look.border_color[3] > 0 {
        let stroke = Stroke { width: look.border / xscale, ..Default::default() };
        out.stroke_path(&path, &paint_rgba(with_alpha(look.border_color, ppaint.opacity)), &stroke, ts, None);
    }
}

/// Dark towards the corners of a box.
pub(super) fn vignette((x, y, w, h): (f32, f32, f32, f32), strength: f32, opacity: f32) -> Option<Paint<'static>> {
    let c = tiny_skia::Point::from_xy(x + w / 2.0, y + h / 2.0);
    let r = (w * w + h * h).sqrt() / 2.0;
    let a = (strength.clamp(0.0, 1.0) * opacity * 255.0) as u8;
    let stops = vec![tiny_skia::GradientStop::new(0.45, Color::from_rgba8(0, 0, 0, 0)), tiny_skia::GradientStop::new(1.0, Color::from_rgba8(0, 0, 0, a))];
    let shader = tiny_skia::RadialGradient::new(c, 0.0, c, r, stops, tiny_skia::SpreadMode::Pad, Transform::identity())?;
    Some(Paint { shader, anti_alias: true, ..Default::default() })
}

/// Half the size, each pixel the average of four.
pub(super) fn halve(p: &Pixmap) -> Option<Pixmap> {
    let (w, h) = (p.width() / 2, p.height() / 2);
    let mut out = Pixmap::new(w.max(1), h.max(1))?;
    if w == 0 || h == 0 {
        return None;
    }
    let sw = p.width() as usize * 4;
    let src = p.data();
    for (y, row) in out.data_mut().chunks_exact_mut(w as usize * 4).enumerate() {
        let (a, b) = (&src[y * 2 * sw..], &src[(y * 2 + 1) * sw..]);
        for (x, d) in row.iter_mut().enumerate() {
            let i = x / 4 * 8 + x % 4;
            *d = ((a[i] as u16 + a[i + 4] as u16 + b[i] as u16 + b[i + 4] as u16 + 2) / 4) as u8;
        }
    }
    Some(out)
}

/// Work on a big picture's pixels with several processors.
pub(super) fn in_bands(data: &mut [u8], work: impl Fn(&mut [u8]) + Sync) {
    static CORES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let cores = *CORES.get_or_init(|| std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).clamp(1, 6));
    if cores == 1 || data.len() < 400_000 {
        return work(data);
    }
    let band = (data.len() / 4).div_ceil(cores) * 4;
    std::thread::scope(|s| {
        let mut parts = data.chunks_mut(band);
        let first = parts.next();
        for p in parts {
            s.spawn(|| work(p));
        }
        if let Some(p) = first {
            work(p);
        }
    });
}

/// Brightness / contrast / saturation and colour key on a premultiplied frame.
pub(super) fn adjust_pixels(fr: &Pixmap, look: &Look, cube: Option<&crate::color::Cube>) -> Pixmap {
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
    let one = |px: &mut [u8; 4]| {
        if px[3] == 0 {
            return;
        }
        if look.chroma {
            let d = ((px[0] as f32 - key[0]).powi(2) + (px[1] as f32 - key[1]).powi(2) + (px[2] as f32 - key[2]).powi(2)).sqrt();
            if d < tol + soft {
                let k = ((d - tol) / soft).clamp(0.0, 1.0);
                for c in px.iter_mut() {
                    *c = (*c as f32 * k) as u8;
                }
                if px[3] == 0 {
                    return;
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
    };
    in_bands(pm.data_mut(), |part| {
        // a recorded screen has the same colour many times in a row
        let (mut was, mut is) = ([0u8; 4], [0u8; 4]);
        for px in part.as_chunks_mut::<4>().0 {
            if *px == was {
                *px = is;
            } else {
                was = *px;
                one(px);
                is = *px;
            }
        }
    });
    pm
}

pub(super) fn draw_shape(out: &mut Pixmap, s: &ShapeAnn, ts: Transform, opacity: f32, dev_scale: f32, mask: Option<&tiny_skia::Mask>) {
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
                out.fill_path(&path, &fp, FillRule::Winding, ts, mask);
            }
            if s.stroke[3] > 0 && s.stroke_width > 0.0 {
                out.stroke_path(&path, &sp, &stroke, ts, mask);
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
        // drawn by the renderer (needs its emoji cache)
        ShapeKind::Emoji => {}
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

pub(super) fn device_bbox(ts: Transform, w: f32, h: f32, ow: u32, oh: u32) -> (usize, usize, usize, usize) {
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
pub(super) fn box_blur_region(pm: &mut Pixmap, x0: usize, y0: usize, x1: usize, y1: usize, r: usize) {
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

pub(super) fn blur_line(src: &[u8], dst: &mut [u8], n: usize, step: usize, r: usize) {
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
