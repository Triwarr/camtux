//! Where a clip is in the picture: zoom, animations, transitions.

use super::*;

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

/// The clip that `clip` comes in over: one that ends right where it starts,
/// while its incoming transition runs. With the moment of it to show (its
/// last picture) and how much of it is left.
pub(super) fn clip_behind<'a>(p: &Project, track: &'a crate::model::Track, clip: &Clip, t: f64) -> Option<(&'a Clip, f64, f32)> {
    let tr = clip.trans_in.filter(|tr| tr.duration > 0.0)?;
    let tout = clip.trans_out.map(|t| t.duration).unwrap_or(0.0);
    let fit = if tr.duration + tout > clip.duration as f32 { clip.duration as f32 / (tr.duration + tout) } else { 1.0 };
    let prog = (t - clip.start) as f32 / (tr.duration * fit);
    if prog >= 1.0 {
        return None;
    }
    let frame = 1.0 / p.fps.max(1) as f64;
    let prev = track.clips.iter().find(|c| c.id != clip.id && (c.end() - clip.start).abs() < frame * 0.5 && !c.hide_video)?;
    // (one that leaves with a transition of its own is gone by now)
    if prev.trans_out.is_some_and(|t| t.duration > 0.0) {
        return None;
    }
    let whole = |c: &Clip| match c.media_id().and_then(|m| p.media(m)) {
        Some(m) if m.has_video() => {
            let x = c.xform_at(clip.start);
            let (w, h) = (m.width as f32 * x.scale, m.height as f32 * x.scale);
            Some((x.cx - w / 2.0, x.cy - h / 2.0, x.cx + w / 2.0, x.cy + h / 2.0, x.rotation))
        }
        _ => None,
    };
    // is it covered completely in the end? Then it simply stays; what sticks
    // out has to fade away
    let see_through = clip.look.chroma || clip.opacity < 1.0 || clip.look.crop != [0.0; 4];
    let covered = match (whole(prev), whole(clip)) {
        (Some(a), Some(b)) => !see_through && a.4 == b.4 && a.0 >= b.0 - 2.0 && a.1 >= b.1 - 2.0 && a.2 <= b.2 + 2.0 && a.3 <= b.3 + 2.0,
        _ => false,
    };
    let at = (prev.end() - frame * 0.5).max(prev.start);
    Some((prev, at, if covered { 1.0 } else { 1.0 - prog.clamp(0.0, 1.0) }))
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
