//! Texts and the shapes around them.

use super::*;

// ---------------------------------------------------------------- text

#[derive(Default)]
pub struct TextEngine {
    pub(super) fonts: crate::text::Fonts,
    pub(super) cache: HashMap<u64, Pixmap>,
    /// Bytes held by `cache` (each entry can be up to 4096² RGBA).
    pub(super) cache_bytes: usize,
    pub(super) letters: HashMap<u64, LetterParts>,
}

/// Text rasters kept between frames, at most.
pub(super) const TEXT_CACHE_BYTES: usize = 128 << 20;

/// A text box split for letter-by-letter animation.
pub struct LetterParts {
    pub bg: Pixmap,
    /// In reading order.
    pub glyphs: Vec<Letter>,
}

pub struct Letter {
    pub pm: Pixmap,
    /// Left and top in box pixels.
    pub x: f32,
    pub y: f32,
    /// Which character of the text it belongs to.
    pub ch: usize,
}

/// One key of a shortcut.
struct Cap {
    x: f32,
    w: f32,
    l: crate::text::Layout,
    /// "×3": not a key.
    plain: bool,
}

impl TextEngine {
    /// The text at its own size, times `scale`. (Laid out once: lines never
    /// break differently at another size.)
    pub(super) fn layout(&mut self, ann: &TextAnn, scale: f32) -> crate::text::Layout {
        self.fonts.layout(&ann.text, &ann.family, ann.size.max(1.0), ann.wrap).scaled(scale)
    }
    /// The keys of a shortcut, next to each other: where each is, how wide,
    /// and its name. "Ctrl+K Ctrl+S" is two of them, "Ctrl+Z ×3" says how
    /// often. Then the size of it all.
    fn keycaps(&mut self, ann: &TextAnn, scale: f32) -> (Vec<Cap>, f32, f32) {
        let size = ann.size.max(1.0) * scale;
        let h = (size * 1.62 + ann.padding * scale * 2.0).round();
        let edge = ann.outline_width * scale;
        let mut x = edge;
        let mut caps = vec![];
        for (n, word) in ann.text.split_whitespace().enumerate() {
            if n > 0 {
                x += size * 0.34;
            }
            let times = word.starts_with('×') && word.chars().count() > 1;
            let names = if times { vec![word.to_string()] } else { crate::keys::chord(word) };
            for name in names {
                let l = self.fonts.layout(&name, &ann.family, ann.size.max(1.0), 0.0).scaled(scale);
                let w = (l.w + size * 0.84 + ann.padding * scale * 2.0).max(h).round();
                caps.push(Cap { x, w, l, plain: times });
                x += w + size * 0.2;
            }
        }
        let w = if caps.is_empty() { size } else { x - size * 0.2 } + edge;
        (caps, w, h + size * 0.14 + edge * 2.0)
    }
    fn draw_keycaps(&mut self, ann: &TextAnn, scale: f32) -> Option<Pixmap> {
        let (caps, w, h) = self.keycaps(ann, scale);
        let mut pm = Pixmap::new(w.ceil().max(1.0) as u32, h.ceil().max(1.0) as u32)?;
        let size = ann.size.max(1.0) * scale;
        let (edge, lip) = (ann.outline_width * scale, size * 0.14);
        let top = h - lip - edge * 2.0;
        let paint = |c: [u8; 4]| {
            let mut p = Paint::default();
            p.set_color_rgba8(c[0], c[1], c[2], c[3]);
            p.anti_alias = true;
            p
        };
        let id = Transform::identity();
        for c in caps {
            let r = ann.corner * scale;
            if ann.background[3] > 0 && !c.plain {
                if edge > 0.0
                    && ann.outline[3] > 0
                    && let Some(p) = rounded_rect(c.x - edge, 0.0, c.w + edge * 2.0, h, r + edge)
                {
                    pm.fill_path(&p, &paint(ann.outline), FillRule::Winding, id, None);
                }
                // the key's side, its top, and the light on its upper edge
                let light = |k: f32| ann.background.map(|v| (v as f32 + (255.0 - v as f32) * k) as u8);
                let mut shine = light(0.22);
                shine[3] = ann.background[3];
                for (y, hh, col) in [(edge + lip, top, darker(ann.background, 0.5)), (edge, top, shine), (edge + (size * 0.035).max(1.0), top - (size * 0.035).max(1.0), ann.background)] {
                    if let Some(p) = rounded_rect(c.x, y, c.w, hh, r) {
                        pm.fill_path(&p, &paint(col), FillRule::Winding, id, None);
                    }
                }
            } else if c.plain
                && let Some(p) = rounded_rect(c.x, edge + top * 0.12, c.w, top * 0.76, top * 0.38)
            {
                pm.fill_path(&p, &paint(ann.background), FillRule::Winding, id, None);
            }
            let (ox, oy) = (c.x + (c.w - c.l.w) / 2.0, edge + (top - c.l.h) / 2.0);
            for g in &c.l.glyphs {
                if let Some((gp, x, y)) = self.letter(g, ann.color, ox + g.x, oy + g.y) {
                    pm.draw_pixmap(x as i32, y as i32, gp.as_ref(), &PixmapPaint::default(), id, None);
                }
            }
        }
        Some(pm)
    }
    /// Box size (with padding and any callout shape around it) in canvas
    /// units.
    pub fn measure(&mut self, ann: &TextAnn) -> (f32, f32) {
        if ann.keycaps {
            let (_, w, h) = self.keycaps(ann, 1.0);
            return (w, h);
        }
        let l = self.layout(ann, 1.0);
        let (bw, bh) = (l.w + ann.padding * 2.0, l.h + ann.padding * 2.0);
        let (mx, my) = callout_margins(ann, bw, bh, 1.0);
        (bw + mx * 2.0, bh + my * 2.0)
    }
    /// One glyph or emoji as a small bitmap with its top-left corner.
    pub(super) fn letter(&mut self, g: &crate::text::Placed, color: [u8; 4], x: f32, y: f32) -> Option<(Pixmap, f32, f32)> {
        let [cr, cg, cb, ca] = color;
        match &g.ink {
            crate::text::Ink::Glyph { face, id, scale } => {
                let face = self.fonts.face(*face);
                let og = crate::text::outline(&face, *id, *scale, x, y)?;
                let b = og.px_bounds();
                let (gw, gh) = ((b.width().ceil() as u32).max(1), (b.height().ceil() as u32).max(1));
                let mut gp = Pixmap::new(gw, gh)?;
                let data = gp.data_mut();
                og.draw(|gx, gy, cov| {
                    if gx >= gw || gy >= gh {
                        return;
                    }
                    let a = cov.clamp(0.0, 1.0) * ca as f32 / 255.0;
                    let i = ((gy * gw + gx) * 4) as usize;
                    data[i] = (cr as f32 * a).round() as u8;
                    data[i + 1] = (cg as f32 * a).round() as u8;
                    data[i + 2] = (cb as f32 * a).round() as u8;
                    data[i + 3] = (255.0 * a).round() as u8;
                });
                Some((gp, b.min.x, b.min.y))
            }
            crate::text::Ink::Emoji { slug, size } => {
                let px = (size.round() as u32).clamp(8, 1024);
                let mut pm = crate::emoji::rasterize(slug, px)?;
                if ca < 255 {
                    for v in pm.data_mut() {
                        *v = (*v as u32 * ca as u32 / 255) as u8;
                    }
                }
                Some((pm, x.round(), (y - size).round()))
            }
        }
    }
    /// For letter-by-letter animation: the box/callout alone plus each
    /// glyph as its own small bitmap with its top-left in box pixels.
    pub fn render_letters(&mut self, ann: &TextAnn, scale: f32) -> Option<&LetterParts> {
        let (bw0, bh0) = self.measure(ann);
        let scale = scale.min(4096.0 / bw0.max(bh0).max(1.0)).max(0.01);
        let scale = (scale * 64.0).round() / 64.0;
        let key = media::hash_str(&format!("letters|{:?}|{:.3}", ann, scale));
        if !self.letters.contains_key(&key) {
            // keep the cache under ~128 MB whatever the text sizes
            let bytes: usize = self.letters.values().map(|l| l.bg.data().len() + l.glyphs.iter().map(|g| g.pm.data().len()).sum::<usize>()).sum();
            if self.letters.len() > 16 || bytes > 128 << 20 {
                self.letters.clear();
            }
            if ann.keycaps {
                // (keys come as a whole)
                let pm = self.draw_keycaps(ann, scale)?;
                let bg = Pixmap::new(pm.width(), pm.height())?;
                self.letters.insert(key, LetterParts { bg, glyphs: vec![Letter { pm, x: 0.0, y: 0.0, ch: 0 }] });
                return self.letters.get(&key);
            }
            let l = self.layout(ann, scale);
            let pad = ann.padding * scale;
            let (bw, bh) = (l.w + pad * 2.0, l.h + pad * 2.0);
            let (mx, my) = callout_margins(ann, bw, bh, scale);
            let w = (bw + mx * 2.0).ceil().max(1.0) as u32;
            let h = (bh + my * 2.0).ceil().max(1.0) as u32;
            let mut bg = Pixmap::new(w, h)?;
            draw_callout(&mut bg, ann, mx, my, bw, bh, scale);
            let mut order: Vec<&crate::text::Placed> = l.glyphs.iter().collect();
            order.sort_by_key(|g| g.ch);
            let mut glyphs = vec![];
            for g in order {
                let (x, y) = (mx + pad + g.x, my + pad + g.y);
                let (pm, x, y) = match self.letter(g, ann.color, x, y) {
                    Some(p) => p,
                    // spaces have no outline but still count as typed letters
                    None => (Pixmap::new(1, 1)?, x, y),
                };
                glyphs.push(Letter { pm, x, y, ch: g.ch });
            }
            self.letters.insert(key, LetterParts { bg, glyphs });
        }
        self.letters.get(&key)
    }
    /// Rasterise the text box at `scale` (device pixels per canvas unit),
    /// with its first `visible` characters.
    pub fn render(&mut self, ann: &TextAnn, scale: f32, visible: usize) -> Option<&Pixmap> {
        // never rasterise a text box bigger than 4096 px on a side; the
        // compositor scales the bitmap to its on-screen size anyway
        let (bw, bh) = self.measure(ann);
        let scale = scale.min(4096.0 / bw.max(bh).max(1.0)).max(0.01);
        let scale = (scale * 64.0).round() / 64.0;
        let key = media::hash_str(&format!("{:?}|{:.3}|{visible}|{}", ann, scale, crate::emoji::installed()));
        if !self.cache.contains_key(&key) {
            if self.cache.len() > 64 || self.cache_bytes > TEXT_CACHE_BYTES {
                self.cache.clear();
                self.cache_bytes = 0;
            }
            if ann.keycaps {
                let pm = self.draw_keycaps(ann, scale)?;
                self.cache_bytes += pm.data().len();
                self.cache.insert(key, pm);
                return self.cache.get(&key);
            }
            let l = self.layout(ann, scale);
            let pad = ann.padding * scale;
            let (bw, bh) = (l.w + pad * 2.0, l.h + pad * 2.0);
            let (mx, my) = callout_margins(ann, bw, bh, scale);
            let w = (bw + mx * 2.0).ceil().max(1.0) as u32;
            let h = (bh + my * 2.0).ceil().max(1.0) as u32;
            let mut pm = Pixmap::new(w, h)?;
            draw_callout(&mut pm, ann, mx, my, bw, bh, scale);
            for g in l.glyphs.iter().filter(|g| g.ch < visible) {
                if let Some((gp, x, y)) = self.letter(g, ann.color, mx + pad + g.x, my + pad + g.y) {
                    pm.draw_pixmap(x as i32, y as i32, gp.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                }
            }
            self.cache_bytes += pm.data().len();
            self.cache.insert(key, pm);
        }
        self.cache.get(&key)
    }
}

/// Room the callout shape needs around the text box (each side, symmetric
/// so the text stays centred on the clip). `bw`/`bh` are the box size.
pub(super) fn callout_margins(ann: &TextAnn, bw: f32, bh: f32, scale: f32) -> (f32, f32) {
    let ow = ann.outline_width * scale;
    let (mx, my) = match ann.style {
        BoxStyle::Box | BoxStyle::Pill => (0.0, 0.0),
        BoxStyle::Speech | BoxStyle::Thought => {
            let (tx, ty) = (ann.tail.0 * bw, ann.tail.1 * bh);
            let extra = if ann.style == BoxStyle::Thought { bh * 0.22 } else { 0.0 };
            ((tx.abs() - bw / 2.0).max(0.0) + extra + 2.0, (ty.abs() - bh / 2.0).max(0.0) + extra + 2.0)
        }
        BoxStyle::Burst => (bw * 0.22, bh * 0.42),
        BoxStyle::Banner => (bh * 0.55, 0.0),
        BoxStyle::ArrowTag => (bh * 0.5, 0.0),
        BoxStyle::Ribbon => (bh * 0.75, bh * 0.3),
        BoxStyle::Oval => (bw * 0.22, bh * 0.25),
        BoxStyle::Sticky => (bh * 0.06, bh * 0.08),
    };
    (mx + ow, my + ow)
}

pub(super) fn darker(c: [u8; 4], k: f32) -> [u8; 4] {
    [(c[0] as f32 * k) as u8, (c[1] as f32 * k) as u8, (c[2] as f32 * k) as u8, c[3]]
}

/// Draw the callout shape behind a text box whose body is at (x, y, bw, bh).
pub(super) fn draw_callout(pm: &mut Pixmap, ann: &TextAnn, x: f32, y: f32, bw: f32, bh: f32, scale: f32) {
    if ann.background[3] == 0 && (ann.outline[3] == 0 || ann.outline_width <= 0.0) {
        return;
    }
    let (cx, cy) = (x + bw / 2.0, y + bh / 2.0);
    let poly = |pts: &[(f32, f32)]| -> Option<tiny_skia::Path> {
        let mut pb = PathBuilder::new();
        pb.move_to(pts[0].0, pts[0].1);
        for p in &pts[1..] {
            pb.line_to(p.0, p.1);
        }
        pb.close();
        pb.finish()
    };
    // (path, colour); later parts draw over earlier ones
    let bg = ann.background;
    let mut back: Vec<tiny_skia::Path> = vec![];
    let mut main: Vec<tiny_skia::Path> = vec![];
    let mut detail: Vec<(tiny_skia::Path, [u8; 4])> = vec![];
    match ann.style {
        BoxStyle::Box => main.extend(rounded_rect(x, y, bw, bh, ann.corner * scale)),
        BoxStyle::Pill => main.extend(rounded_rect(x, y, bw, bh, bh / 2.0)),
        BoxStyle::Speech => {
            main.extend(rounded_rect(x, y, bw, bh, (ann.corner * scale).max(bh * 0.18)));
            let (tx, ty) = (cx + ann.tail.0 * bw, cy + ann.tail.1 * bh);
            // the tail leaves from the side facing the tip
            let vertical = (ann.tail.1.abs() * bh) / (bh / 2.0) >= (ann.tail.0.abs() * bw) / (bw / 2.0);
            let base = if vertical {
                // tall, narrow boxes (several short lines): keep the bounds ordered
                let lo = x + (bh * 0.3).min(bw * 0.3);
                let hi = (x + bw - (bh * 0.3).min(bw * 0.3)).max(lo);
                let ex = (cx + ann.tail.0 * bw * 0.4).clamp(lo, hi);
                let ey = if ann.tail.1 > 0.0 { y + bh - 2.0 } else { y + 2.0 };
                let half = (bw * 0.07).clamp(bh * 0.12, bh * 0.35).min(bw * 0.4);
                [(ex - half, ey), (ex + half, ey)]
            } else {
                let ey = (cy + ann.tail.1 * bh * 0.4).clamp(y + bh * 0.25, (y + bh - bh * 0.25).max(y + bh * 0.25));
                let ex = if ann.tail.0 > 0.0 { x + bw - 2.0 } else { x + 2.0 };
                let half = bh * 0.16;
                [(ex, ey - half), (ex, ey + half)]
            };
            main.extend(poly(&[base[0], (tx, ty), base[1]]));
        }
        BoxStyle::Thought => {
            // a cloud: an oval body edged with puffs, and bubbles to the tip
            let (rx, ry) = (bw / 2.0, bh / 2.0);
            if let Some(r) = Rect::from_xywh(x, y, bw, bh) {
                main.extend(PathBuilder::from_oval(r));
            }
            let n = ((bw + bh) / (bh * 0.32)).clamp(8.0, 40.0) as usize;
            let pr = bh * 0.24;
            for i in 0..n {
                let a = i as f32 / n as f32 * std::f32::consts::TAU;
                main.extend(PathBuilder::from_circle(cx + rx * 0.98 * a.cos(), cy + ry * 0.98 * a.sin(), pr * (1.0 + 0.15 * ((i * 7 % 3) as f32 - 1.0))));
            }
            let (tx, ty) = (cx + ann.tail.0 * bw, cy + ann.tail.1 * bh);
            for (k, r) in [(0.55, bh * 0.13), (0.78, bh * 0.09), (1.0, bh * 0.06)] {
                // bubbles from the cloud's edge towards the tip
                let ex = cx + (tx - cx) * (0.55 + 0.45 * k);
                let ey = cy + (ty - cy) * (0.55 + 0.45 * k);
                main.extend(PathBuilder::from_circle(ex, ey, r));
            }
        }
        BoxStyle::Burst => {
            let (rx, ry) = (bw / 2.0 * 1.38, bh / 2.0 * 1.75);
            let n = 22;
            let pts: Vec<(f32, f32)> = (0..n * 2)
                .map(|i| {
                    let a = i as f32 / (n * 2) as f32 * std::f32::consts::TAU;
                    let k = if i % 2 == 0 { 1.0 } else { 0.8 };
                    (cx + rx * k * a.cos(), cy + ry * k * a.sin())
                })
                .collect();
            main.extend(poly(&pts));
        }
        BoxStyle::Banner => {
            let e = bh * 0.55;
            main.extend(poly(&[(x - e, y), (x + bw + e, y), (x + bw + e * 0.55, cy), (x + bw + e, y + bh), (x - e, y + bh), (x - e * 0.55, cy)]));
        }
        BoxStyle::ArrowTag => {
            let e = bh * 0.5;
            let r = (ann.corner * scale).min(bh * 0.3);
            let mut pb = PathBuilder::new();
            pb.move_to(x - e + r, y);
            pb.line_to(x + bw, y);
            pb.line_to(x + bw + e, cy);
            pb.line_to(x + bw, y + bh);
            pb.line_to(x - e + r, y + bh);
            pb.quad_to(x - e, y + bh, x - e, y + bh - r);
            pb.line_to(x - e, y + r);
            pb.quad_to(x - e, y, x - e + r, y);
            pb.close();
            main.extend(pb.finish());
        }
        BoxStyle::Ribbon => {
            let e = bh * 0.75;
            let d = bh * 0.3;
            // tails behind, lower down, with a notch
            back.extend(poly(&[(x - e, y + d), (x + bh * 0.2, y + d), (x + bh * 0.2, y + bh + d), (x - e, y + bh + d), (x - e + bh * 0.35, y + bh / 2.0 + d)]));
            back.extend(poly(&[(x + bw + e, y + d), (x + bw - bh * 0.2, y + d), (x + bw - bh * 0.2, y + bh + d), (x + bw + e, y + bh + d), (x + bw + e - bh * 0.35, y + bh / 2.0 + d)]));
            main.extend(Rect::from_xywh(x, y, bw, bh).map(PathBuilder::from_rect));
            // folds
            detail.extend(poly(&[(x, y + bh), (x + bh * 0.2, y + bh + d), (x + bh * 0.2, y + bh)]).map(|p| (p, darker(bg, 0.45))));
            detail.extend(poly(&[(x + bw, y + bh), (x + bw - bh * 0.2, y + bh + d), (x + bw - bh * 0.2, y + bh)]).map(|p| (p, darker(bg, 0.45))));
        }
        BoxStyle::Oval => {
            if let Some(r) = Rect::from_xywh(cx - bw / 2.0 * 1.42, cy - bh / 2.0 * 1.5, bw * 1.42, bh * 1.5) {
                main.extend(PathBuilder::from_oval(r));
            }
        }
        BoxStyle::Sticky => {
            let f = bh * 0.28;
            let sh = bh * 0.06;
            detail.extend(poly(&[(x + sh, y + sh * 1.3), (x + bw + sh, y + sh * 1.3), (x + bw + sh, y + bh + sh * 1.3 - f), (x + bw + sh - f, y + bh + sh * 1.3), (x + sh, y + bh + sh * 1.3)]).map(|p| (p, [0, 0, 0, 60])));
            main.extend(poly(&[(x, y), (x + bw, y), (x + bw, y + bh - f), (x + bw - f, y + bh), (x, y + bh)]));
            detail.extend(poly(&[(x + bw, y + bh - f), (x + bw - f, y + bh - f), (x + bw - f, y + bh)]).map(|p| (p, darker(bg, 0.75))));
        }
    }
    let paint = |c: [u8; 4]| {
        let mut p = Paint::default();
        p.set_color_rgba8(c[0], c[1], c[2], c[3]);
        p.anti_alias = true;
        p
    };
    let id = Transform::identity();
    // shadows/details that sit behind everything
    if ann.style == BoxStyle::Sticky {
        for (p, c) in detail.iter().take(1) {
            pm.fill_path(p, &paint(*c), FillRule::Winding, id, None);
        }
    }
    // outline: fill every part in the outline colour, grown by the stroke,
    // so overlapping parts (cloud puffs, tails) share one clean edge
    let ow = ann.outline_width * scale;
    if ann.outline[3] > 0 && ow > 0.0 {
        let op = paint(ann.outline);
        let st = Stroke { width: ow * 2.0, line_join: tiny_skia::LineJoin::Round, ..Default::default() };
        for p in back.iter().chain(main.iter()) {
            pm.stroke_path(p, &op, &st, id, None);
            pm.fill_path(p, &op, FillRule::Winding, id, None);
        }
    }
    if bg[3] > 0 {
        let bp = paint(darker(bg, 0.7));
        for p in &back {
            pm.fill_path(p, &bp, FillRule::Winding, id, None);
        }
        let mp = paint(bg);
        for p in &main {
            pm.fill_path(p, &mp, FillRule::Winding, id, None);
        }
        let skip = usize::from(ann.style == BoxStyle::Sticky);
        for (p, c) in detail.iter().skip(skip) {
            pm.fill_path(p, &paint(*c), FillRule::Winding, id, None);
        }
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
