//! The mouse pointer and its effects.

use super::*;

/// XFixes cursor image (premultiplied ARGB) to a pixmap plus a black
/// silhouette for its drop shadow.
pub(super) fn cursor_pixmaps(img: &media::CursorImage) -> Option<(Pixmap, Pixmap)> {
    let (w, h) = (img.w as u32, img.h as u32);
    if w == 0 || h == 0 || img.argb.len() < (w * h) as usize {
        return None;
    }
    let mut pm = Pixmap::new(w, h)?;
    let mut sh = Pixmap::new(w, h)?;
    for ((d, s), v) in pm.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(sh.data_mut().as_chunks_mut::<4>().0.iter_mut()).zip(&img.argb) {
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
pub(super) fn draw_click(out: &mut Pixmap, kind: crate::model::ClickFx, px: f32, py: f32, prog: f32, sc: f32, color: [u8; 4], opacity: f32) {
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

pub(super) fn soft_mask(w: u32, h: u32, from: (f32, f32), to: (f32, f32), size: (f32, f32), ts: Transform) -> Option<tiny_skia::Mask> {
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

impl Renderer {
    /// The cursor and its effects, kept inside a cropped picture.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_cursor(&mut self, out: &mut Pixmap, m: &crate::model::MediaItem, clip: &Clip, t: f32, ts: Transform, size: (f32, f32), opacity: f32) {
        let [l, tp, r, b] = clip.look.crop;
        if m.cursor_log.is_none() || (l <= 0.0 && tp <= 0.0 && r <= 0.0 && b <= 0.0) {
            return self.draw_cursor_fx(out, m, &clip.cursor, t, ts, size, opacity);
        }
        let before = out.clone();
        self.draw_cursor_fx(out, m, &clip.cursor, t, ts, size, opacity);
        // put back what lies outside
        if let Some(rect) = Rect::from_ltrb(l, tp, (size.0 - r).max(l + 1.0), (size.1 - b).max(tp + 1.0))
            && let Some(mut mask) = tiny_skia::Mask::new(out.width(), out.height())
        {
            mask.fill_path(&PathBuilder::from_rect(rect), FillRule::Winding, true, ts);
            mask.invert();
            let pp = PixmapPaint { blend_mode: BlendMode::Source, ..Default::default() };
            out.draw_pixmap(0, 0, before.as_ref(), &pp, Transform::identity(), Some(&mask));
        }
    }

    /// Cursor effects for a screen recording with a cursor log: spotlight,
    /// magnifier, glow, highlight, the cursor itself (editable-cursor
    /// recordings) and click effects.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_cursor_fx(&mut self, out: &mut Pixmap, m: &crate::model::MediaItem, c: &crate::model::CursorFx, t: f32, ts: Transform, size: (f32, f32), opacity: f32) {
        let Some(path) = &m.cursor_log else { return };
        let log = media::cursor_log_cached(path);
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
            // where it was clicked, not where the pointer has gone since
            let mut at = [log.smooth_at(when, c.smoothing).map(|(x, y)| tiny_skia::Point::from_xy(x, y)).unwrap_or(tiny_skia::Point::from_xy(cx, cy))];
            ts.map_points(&mut at);
            draw_click(out, kind, at[0].x, at[0].y, prog, sc, c.click_color, opacity);
        }
    }
}
