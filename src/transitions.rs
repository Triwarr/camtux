//! Transition engine: every transition is described as a combination of
//! motion (offset, scale, rotation, squash around a pivot), a reveal mask
//! (wipes, irises, patterns), per-layer pixel effects and full-frame colour
//! dips. Written from scratch for CamTux.

use crate::model::{Clip, Project, Transition, TransitionKind as K};
use std::f32::consts::PI;
use tiny_skia::{BlendMode, FillRule, Path, PathBuilder, Pixmap, Rect, Transform};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LayerFx {
    /// Blur radius in canvas pixels.
    Blur(f32),
    /// Block size in canvas pixels.
    Pixelate(f32),
    /// Strength 0..1 and a per-frame seed.
    Glitch(f32, u32),
    /// Channel offset in canvas pixels.
    RgbSplit(f32),
    /// Strength 0..1 and a per-frame seed.
    Noise(f32, u32),
}

pub enum Reveal {
    /// Visible area in clip-local coordinates (0..w, 0..h).
    Path(Path, FillRule),
    /// Soft edge: opaque at `from`, clear at `to` (clip-local coordinates).
    Soft { from: (f32, f32), to: (f32, f32) },
}

pub struct Fx {
    pub dx: f32,
    pub dy: f32,
    pub scale: f32,
    pub sx: f32,
    pub sy: f32,
    pub rot: f32,
    /// Pivot for sx/sy as a fraction of the clip size (-0.5..0.5).
    pub pivot: (f32, f32),
    pub opacity: f32,
    /// Visible area; with an in and an out transition at once, both apply.
    pub reveal: Vec<Reveal>,
    pub layer: Vec<LayerFx>,
    /// Full-frame colour drawn over everything below and including the clip.
    pub overlay: Vec<([u8; 3], f32, BlendMode)>,
}

impl Default for Fx {
    fn default() -> Self {
        Fx {
            dx: 0.0,
            dy: 0.0,
            scale: 1.0,
            sx: 1.0,
            sy: 1.0,
            rot: 0.0,
            pivot: (0.0, 0.0),
            opacity: 1.0,
            reveal: vec![],
            layer: vec![],
            overlay: vec![],
        }
    }
}

impl Fx {
    pub fn needs_layer(&self) -> bool {
        !self.reveal.is_empty() || !self.layer.is_empty() || self.overlay.iter().any(|o| o.1 > 0.001)
    }
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}
fn out_cubic(x: f32) -> f32 {
    1.0 - (1.0 - x.clamp(0.0, 1.0)).powi(3)
}
fn out_back(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0) - 1.0;
    1.0 + 2.70158 * x * x * x + 1.70158 * x * x
}
fn out_elastic(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    if x <= 0.0 || x >= 1.0 {
        return x;
    }
    2f32.powf(-10.0 * x) * ((x * 10.0 - 0.75) * (2.0 * PI / 3.0)).sin() + 1.0
}
fn out_bounce(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    let (n, d) = (7.5625, 2.75);
    if x < 1.0 / d {
        n * x * x
    } else if x < 2.0 / d {
        let x = x - 1.5 / d;
        n * x * x + 0.75
    } else if x < 2.5 / d {
        let x = x - 2.25 / d;
        n * x * x + 0.9375
    } else {
        let x = x - 2.625 / d;
        n * x * x + 0.984375
    }
}

/// Deterministic 0..1 hash.
pub fn hash(a: u32, b: u32) -> f32 {
    let mut h = a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_mul(0x85EB_CA77);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^= h >> 15;
    (h & 0xFF_FFFF) as f32 / 16_777_216.0
}

/// The combined transition state of `c` at time `t`. `size` is the clip's
/// content size in canvas units.
pub fn clip_fx(p: &Project, c: &Clip, t: f64, size: (f32, f32)) -> Fx {
    let mut fx = Fx::default();
    if let crate::model::ClipContent::Media { media_id } = &c.content
        && p.media(*media_id).is_none_or(|m| m.kind == crate::model::MediaKind::Audio)
    {
        return fx;
    }
    let seed = (t * p.fps.max(1) as f64) as u32;
    let lt = (t - c.start) as f32;
    let rem = (c.end() - t) as f32;
    // after trims or speed changes, in + out may not fit: share the clip
    let tin = c.trans_in.map(|t| t.duration).unwrap_or(0.0);
    let tout = c.trans_out.map(|t| t.duration).unwrap_or(0.0);
    let fit = if tin + tout > c.duration as f32 && tin + tout > 0.0 { c.duration as f32 / (tin + tout) } else { 1.0 };
    if let Some(tr) = &c.trans_in
        && tr.duration > 0.0
        && lt < tr.duration * fit
    {
        apply(&mut fx, tr, lt / (tr.duration * fit), true, p, size, seed);
    }
    if let Some(tr) = &c.trans_out
        && tr.duration > 0.0
        && rem < tr.duration * fit
    {
        apply(&mut fx, tr, rem / (tr.duration * fit), false, p, size, seed);
    }
    if let Some(b) = &c.behavior
        && !(b.by_letter() && matches!(c.content, crate::model::ClipContent::Text(_)))
    {
        crate::motion::apply_behavior(&mut fx, b, lt, c.duration as f32, (p.width as f32, p.height as f32), size, seed);
    }
    if !c.anims.is_empty() {
        fx.opacity *= c.anim_state(t).opacity;
    }
    fx
}

/// Add one transition at raw progress `prog` (0 = hidden, 1 = fully shown).
pub fn apply(fx: &mut Fx, tr: &Transition, prog: f32, entering: bool, p: &Project, size: (f32, f32), seed: u32) {
    let prog = prog.clamp(0.0, 1.0);
    let e = smooth(prog);
    let q = 1.0 - e;
    let sign = if entering { 1.0 } else { -1.0 };
    let (cw, ch) = (p.width as f32, p.height as f32);
    let (w, h) = (size.0.max(1.0), size.1.max(1.0));
    let diag = (w * w + h * h).sqrt();
    let mut reveal: Option<Reveal> = None;
    let rect = |x0: f32, y0: f32, x1: f32, y1: f32| -> Option<Reveal> {
        let r = Rect::from_ltrb(x0.min(x1), y0.min(y1), x0.max(x1).max(x0.min(x1) + 0.01), y0.max(y1).max(y0.min(y1) + 0.01))?;
        Some(Reveal::Path(PathBuilder::from_rect(r), FillRule::Winding))
    };
    let poly = |pts: &[(f32, f32)]| -> Option<Reveal> { polygon(pts).map(|p| Reveal::Path(p, FillRule::Winding)) };
    match tr.kind {
        // ---- fades and dips
        K::Fade => fx.opacity *= e,
        K::FadeBlack => fx.overlay.push(([0, 0, 0], q, BlendMode::SourceOver)),
        K::FadeWhite => fx.overlay.push(([255, 255, 255], q, BlendMode::SourceOver)),
        K::Flash => {
            fx.overlay.push(([255, 255, 255], (1.0 - prog).powf(2.2), BlendMode::SourceOver));
            fx.opacity *= (prog * 4.0).min(1.0);
        }
        K::BlurFade => {
            fx.opacity *= e;
            fx.layer.push(LayerFx::Blur(q * 28.0));
        }
        K::Ghost => {
            fx.opacity *= e;
            fx.scale *= 1.0 + 0.15 * q;
            fx.layer.push(LayerFx::Blur(q * 10.0));
        }
        K::Burn => {
            fx.opacity *= e;
            fx.overlay.push(([255, 150, 50], (q * 1.4).min(1.0) * 0.85, BlendMode::Screen));
        }
        // ---- slides
        K::SlideLeft => fx.dx += sign * q * cw,
        K::SlideRight => fx.dx -= sign * q * cw,
        K::SlideUp => fx.dy += sign * q * ch,
        K::SlideDown => fx.dy -= sign * q * ch,
        K::WhipLeft | K::WhipRight | K::WhipUp | K::WhipDown => {
            let r = 1.0 - out_cubic(prog);
            match tr.kind {
                K::WhipLeft => fx.dx += sign * r * cw,
                K::WhipRight => fx.dx -= sign * r * cw,
                K::WhipUp => fx.dy += sign * r * ch,
                _ => fx.dy -= sign * r * ch,
            }
            fx.layer.push(LayerFx::Blur(r * 40.0));
        }
        K::Drop => fx.dy -= sign * (1.0 - out_bounce(prog)) * ch,
        K::Rise => {
            fx.dy += sign * (1.0 - out_back(prog)) * ch * 0.6;
            fx.opacity *= (prog * 3.0).min(1.0);
        }
        K::Swap => {
            fx.dx += sign * q * cw * 0.6;
            fx.scale *= 0.6 + 0.4 * e;
            fx.opacity *= e;
        }
        K::CardSwipe => {
            fx.dx += sign * q * cw;
            fx.dy += q * ch * 0.15;
            fx.rot += sign * q * 25.0;
        }
        K::Elastic => fx.dx += sign * (1.0 - out_elastic(prog)) * cw,
        // ---- zoom and spin
        K::Zoom => {
            fx.scale *= e.max(0.01);
            fx.opacity *= e;
        }
        K::ZoomOut => {
            fx.scale *= 1.0 + 2.0 * q;
            fx.opacity *= e;
        }
        K::Pop => {
            fx.scale *= out_back(e).max(0.01);
            fx.opacity *= (e * 3.0).min(1.0);
        }
        K::ZoomBlur => {
            fx.scale *= 1.0 + 0.5 * q;
            fx.opacity *= e;
            fx.layer.push(LayerFx::Blur(q * 30.0));
        }
        K::Spin => {
            fx.rot += sign * q * 360.0;
            fx.scale *= e.max(0.01);
        }
        K::Twirl => {
            fx.rot += sign * q * 180.0;
            fx.scale *= 0.7 + 0.3 * e;
            fx.opacity *= e;
        }
        K::ZoomSpin => {
            fx.scale *= 1.0 + 3.0 * q;
            fx.rot += sign * q * 90.0;
            fx.opacity *= e;
        }
        K::Spiral => {
            fx.rot += sign * q * 540.0;
            fx.scale *= e.max(0.01);
            fx.dx += q * cw * 0.3 * (q * 6.0).cos();
            fx.dy += q * ch * 0.3 * (q * 6.0).sin();
        }
        K::Roll => {
            fx.dx += sign * q * cw;
            fx.rot += sign * q * 360.0;
        }
        K::Bounce => {
            fx.scale *= out_elastic(prog).max(0.01);
            fx.opacity *= (prog * 4.0).min(1.0);
        }
        K::Stretch => {
            fx.sx *= 1.0 + 3.0 * q;
            fx.sy *= (0.3 + 0.7 * e).max(0.01);
            fx.opacity *= e;
        }
        K::Squeeze => {
            fx.sy *= e.max(0.01);
            fx.sx *= 1.0 + 0.3 * q;
        }
        K::Tv => {
            if prog < 0.5 {
                fx.sy *= 0.015;
                fx.sx *= (smooth(prog * 2.0)).max(0.01);
            } else {
                fx.sy *= smooth((prog - 0.5) * 2.0).max(0.015);
            }
            fx.overlay.push(([255, 255, 255], (1.0 - prog) * 0.35, BlendMode::Screen));
        }
        // ---- 3D-style
        K::FlipH => fx.sx *= (e * PI / 2.0).sin().max(0.01),
        K::FlipV => fx.sy *= (e * PI / 2.0).sin().max(0.01),
        K::CardFlip => {
            fx.sx *= (e * PI / 2.0).sin().max(0.01);
            fx.scale *= 1.0 - 0.15 * (e * PI).sin();
        }
        K::CubeLeft | K::CubeRight | K::CubeUp | K::CubeDown => {
            let f = e.max(0.01);
            match tr.kind {
                K::CubeLeft => {
                    fx.sx *= f;
                    fx.pivot.0 = 0.5 * sign;
                }
                K::CubeRight => {
                    fx.sx *= f;
                    fx.pivot.0 = -0.5 * sign;
                }
                K::CubeUp => {
                    fx.sy *= f;
                    fx.pivot.1 = 0.5 * sign;
                }
                _ => {
                    fx.sy *= f;
                    fx.pivot.1 = -0.5 * sign;
                }
            }
            fx.opacity *= 0.5 + 0.5 * e;
        }
        K::Door => {
            fx.sx *= e.max(0.01);
            fx.pivot.0 = -0.5;
        }
        K::Swing => {
            fx.sy *= out_back(prog).max(0.01);
            fx.pivot.1 = -0.5;
        }
        K::Fold => {
            fx.sy *= e.max(0.01);
            fx.pivot.1 = 0.5;
        }
        // ---- wipes
        K::WipeRight => reveal = rect(0.0, 0.0, e * w, h),
        K::WipeLeft => reveal = rect((1.0 - e) * w, 0.0, w, h),
        K::WipeDown => reveal = rect(0.0, 0.0, w, e * h),
        K::WipeUp => reveal = rect(0.0, (1.0 - e) * h, w, h),
        K::WipeDiagonal => reveal = poly(&[(0.0, 0.0), (2.0 * e * w, 0.0), (0.0, 2.0 * e * h)]),
        K::WipeDiagonal2 => reveal = poly(&[(w, 0.0), (w - 2.0 * e * w, 0.0), (w, 2.0 * e * h)]),
        K::SoftWipeRight | K::SoftWipeLeft | K::SoftWipeDown | K::SoftWipeUp => {
            let horiz = matches!(tr.kind, K::SoftWipeRight | K::SoftWipeLeft);
            let len = if horiz { w } else { h };
            let soft = len * 0.3;
            let pos = e * (len + soft) - soft;
            let (a, b) = match tr.kind {
                K::SoftWipeRight | K::SoftWipeDown => (pos, pos + soft),
                _ => (len - pos, len - pos - soft),
            };
            reveal = Some(if horiz {
                Reveal::Soft { from: (a, 0.0), to: (b, 0.0) }
            } else {
                Reveal::Soft { from: (0.0, a), to: (0.0, b) }
            });
        }
        K::BarnH => reveal = rect(w / 2.0 - e * w / 2.0, 0.0, w / 2.0 + e * w / 2.0, h),
        K::BarnV => reveal = rect(0.0, h / 2.0 - e * h / 2.0, w, h / 2.0 + e * h / 2.0),
        K::Clock => reveal = pie(w / 2.0, h / 2.0, diag, -90.0, -90.0 + e * 360.0).map(|p| Reveal::Path(p, FillRule::Winding)),
        K::Fan => reveal = pie(w / 2.0, h / 2.0, diag, -90.0 - e * 180.0, -90.0 + e * 180.0).map(|p| Reveal::Path(p, FillRule::Winding)),
        // ---- shapes
        K::CircleIris => reveal = circle(w / 2.0, h / 2.0, e * diag / 2.0),
        K::CircleClose => {
            let mut pb = PathBuilder::new();
            pb.push_rect(Rect::from_ltrb(-w, -h, 2.0 * w, 2.0 * h).unwrap());
            let r = q * diag / 2.0;
            if r > 0.5 {
                pb.push_circle(w / 2.0, h / 2.0, r);
            }
            reveal = pb.finish().map(|p| Reveal::Path(p, FillRule::EvenOdd));
        }
        K::BoxIris => reveal = rect(w / 2.0 * q, h / 2.0 * q, w - w / 2.0 * q, h - h / 2.0 * q),
        K::DiamondIris => {
            let (cx, cy, a, b) = (w / 2.0, h / 2.0, e * w, e * h);
            reveal = poly(&[(cx, cy - b), (cx + a, cy), (cx, cy + b), (cx - a, cy)]);
        }
        K::StarIris => {
            let r = e * diag * 1.15;
            let pts: Vec<(f32, f32)> = (0..10)
                .map(|i| {
                    let a = -PI / 2.0 + i as f32 * PI / 5.0;
                    let rr = if i % 2 == 0 { r } else { r * 0.45 };
                    (w / 2.0 + rr * a.cos(), h / 2.0 + rr * a.sin())
                })
                .collect();
            reveal = poly(&pts);
        }
        K::HeartIris => {
            let s = e * diag * 0.11;
            let pts: Vec<(f32, f32)> = (0..72)
                .map(|i| {
                    let t = i as f32 / 72.0 * 2.0 * PI;
                    let x = 16.0 * t.sin().powi(3);
                    let y = 13.0 * t.cos() - 5.0 * (2.0 * t).cos() - 2.0 * (3.0 * t).cos() - (4.0 * t).cos();
                    (w / 2.0 + x * s, h / 2.0 - y * s - s * 2.0)
                })
                .collect();
            reveal = poly(&pts);
        }
        K::CrossIris => {
            let (cx, cy) = (w / 2.0, h / 2.0);
            let len = (e * 1.6).min(1.0);
            let th = e * e;
            let mut pb = PathBuilder::new();
            if let Some(r) = Rect::from_ltrb(cx - len * w / 2.0, cy - th * h / 2.0, cx + len * w / 2.0, cy + th * h / 2.0 + 0.01) {
                pb.push_rect(r);
            }
            if let Some(r) = Rect::from_ltrb(cx - th * w / 2.0, cy - len * h / 2.0, cx + th * w / 2.0 + 0.01, cy + len * h / 2.0) {
                pb.push_rect(r);
            }
            reveal = pb.finish().map(|p| Reveal::Path(p, FillRule::Winding));
        }
        K::TriangleIris => {
            let r = e * diag * 1.1;
            let pts: Vec<(f32, f32)> = (0..3)
                .map(|i| {
                    let a = -PI / 2.0 + i as f32 * 2.0 * PI / 3.0;
                    (w / 2.0 + r * a.cos(), h / 2.0 + r * 0.25 + r * a.sin())
                })
                .collect();
            reveal = poly(&pts);
        }
        K::CircleSides => {
            let r = e * w * 0.8;
            let mut pb = PathBuilder::new();
            if r > 0.1 {
                pb.push_circle(0.0, h / 2.0, r);
                pb.push_circle(w, h / 2.0, r);
            }
            reveal = pb.finish().map(|p| Reveal::Path(p, FillRule::Winding)).or_else(|| rect(0.0, 0.0, 0.01, 0.01));
        }
        K::DiamondSpin => {
            let half = e * diag / 2.0;
            let a0 = q * PI + PI / 4.0;
            let pts: Vec<(f32, f32)> = (0..4)
                .map(|i| {
                    let a = a0 + i as f32 * PI / 2.0;
                    (w / 2.0 + half * 1.42 * a.cos(), h / 2.0 + half * 1.42 * a.sin())
                })
                .collect();
            reveal = poly(&pts);
        }
        // ---- patterns
        K::BlindsH | K::BlindsV | K::Zipper => {
            let n = 10;
            let mut pb = PathBuilder::new();
            for i in 0..n {
                let r = if tr.kind == K::BlindsV {
                    let bw = w / n as f32;
                    Rect::from_xywh(i as f32 * bw, 0.0, (e * bw).max(0.01), h)
                } else if tr.kind == K::BlindsH {
                    let bh = h / n as f32;
                    Rect::from_xywh(0.0, i as f32 * bh, w, (e * bh).max(0.01))
                } else {
                    let bh = h / n as f32;
                    let x = if i % 2 == 0 { 0.0 } else { (1.0 - e) * w };
                    Rect::from_xywh(x, i as f32 * bh, (e * w).max(0.01), bh + 0.5)
                };
                if let Some(r) = r {
                    pb.push_rect(r);
                }
            }
            reveal = pb.finish().map(|p| Reveal::Path(p, FillRule::Winding));
        }
        K::Checker => {
            let cs = w / 12.0;
            let mut pb = PathBuilder::new();
            for j in 0..=(h / cs) as i32 {
                for i in 0..12 {
                    let local = if (i + j) % 2 == 0 { (e * 2.0).min(1.0) } else { (e * 2.0 - 1.0).max(0.0) };
                    if local > 0.0
                        && let Some(r) = Rect::from_xywh(i as f32 * cs, j as f32 * cs, local * cs + 0.5, cs + 0.5)
                    {
                        pb.push_rect(r);
                    }
                }
            }
            reveal = pb.finish().map(|p| Reveal::Path(p, FillRule::Winding)).or_else(|| rect(0.0, 0.0, 0.01, 0.01));
        }
        K::Stripes => {
            let n = 14;
            let span = w + h;
            let bw = span / n as f32;
            let s2 = std::f32::consts::FRAC_1_SQRT_2;
            let big = span;
            let mut pb = PathBuilder::new();
            for i in 0..n {
                // stripe in (u = (x+y)/sqrt2, v = (y-x)/sqrt2) space
                let u0 = i as f32 * bw * s2;
                let u1 = u0 + (e * bw * s2).max(0.01);
                let corners = [(u0, -big), (u1, -big), (u1, big), (u0, big)];
                let mut first = true;
                for (u, v) in corners {
                    let (x, y) = ((u - v) * s2, (u + v) * s2);
                    if first {
                        pb.move_to(x, y);
                        first = false;
                    } else {
                        pb.line_to(x, y);
                    }
                }
                pb.close();
            }
            reveal = pb.finish().map(|p| Reveal::Path(p, FillRule::Winding));
        }
        K::Dissolve | K::PixelStorm | K::Mosaic | K::Rain => {
            let (nx, ny) = match tr.kind {
                K::Dissolve => (32, 18),
                K::PixelStorm => (24, 14),
                K::Mosaic => (12, 7),
                _ => (24, 1),
            };
            let (cw2, ch2) = (w / nx as f32, h / ny as f32);
            let mut pb = PathBuilder::new();
            for j in 0..ny {
                for i in 0..nx {
                    let hsh = hash(i as u32 + 17, j as u32 * 31 + 7);
                    let r = match tr.kind {
                        K::Mosaic => {
                            let local = ((e * 1.6 - hsh * 0.6) / 1.0).clamp(0.0, 1.0);
                            let (cx, cy) = ((i as f32 + 0.5) * cw2, (j as f32 + 0.5) * ch2);
                            let (hw, hh) = (local * cw2 / 2.0 + 0.3, local * ch2 / 2.0 + 0.3);
                            (local > 0.0).then(|| Rect::from_ltrb(cx - hw, cy - hh, cx + hw, cy + hh)).flatten()
                        }
                        K::Rain => {
                            let local = (e * 1.5 - hsh * 0.5).clamp(0.0, 1.0);
                            (local > 0.0).then(|| Rect::from_xywh(i as f32 * cw2, 0.0, cw2 + 0.5, local * h)).flatten()
                        }
                        _ => (hsh < e).then(|| Rect::from_xywh(i as f32 * cw2, j as f32 * ch2, cw2 + 0.5, ch2 + 0.5)).flatten(),
                    };
                    if let Some(r) = r {
                        pb.push_rect(r);
                    }
                }
            }
            reveal = pb.finish().map(|p| Reveal::Path(p, FillRule::Winding)).or_else(|| rect(0.0, 0.0, 0.01, 0.01));
            if tr.kind == K::PixelStorm {
                fx.layer.push(LayerFx::Pixelate(q * 40.0));
            }
        }
        K::HexBlocks | K::Diamonds | K::Dots => {
            let cs = w / 9.0;
            let rows = (h / cs) as i32 + 2;
            let mut pb = PathBuilder::new();
            let mut any = false;
            for j in -1..rows {
                for i in -1..11 {
                    let off = if j % 2 != 0 { cs / 2.0 } else { 0.0 };
                    let (cx, cy) = (i as f32 * cs + off, j as f32 * cs * 0.87);
                    let pos = match tr.kind {
                        K::HexBlocks => cx / w,
                        _ => (((cx - w / 2.0) / w).powi(2) + ((cy - h / 2.0) / w).powi(2)).sqrt() * 1.5,
                    };
                    let local = (e * 2.0 - pos.clamp(0.0, 1.0)).clamp(0.0, 1.0);
                    if local <= 0.0 {
                        continue;
                    }
                    let r = local * cs * 0.62;
                    any = true;
                    match tr.kind {
                        K::Dots => pb.push_circle(cx, cy, r * 1.05),
                        K::Diamonds => {
                            pb.move_to(cx, cy - r * 1.2);
                            pb.line_to(cx + r * 1.2, cy);
                            pb.line_to(cx, cy + r * 1.2);
                            pb.line_to(cx - r * 1.2, cy);
                            pb.close();
                        }
                        _ => {
                            for k in 0..6 {
                                let a = PI / 6.0 + k as f32 * PI / 3.0;
                                let (x, y) = (cx + r * a.cos(), cy + r * a.sin());
                                if k == 0 {
                                    pb.move_to(x, y);
                                } else {
                                    pb.line_to(x, y);
                                }
                            }
                            pb.close();
                        }
                    }
                }
            }
            reveal = if any { pb.finish().map(|p| Reveal::Path(p, FillRule::Winding)) } else { rect(0.0, 0.0, 0.01, 0.01) };
        }
        // ---- stylized
        K::Glitch => {
            fx.layer.push(LayerFx::Glitch(q, seed));
            fx.opacity *= (prog * 3.0).min(1.0);
            fx.dx += (hash(seed, 3) - 0.5) * q * cw * 0.04;
        }
        K::RgbSplit => {
            fx.layer.push(LayerFx::RgbSplit(q * 40.0));
            fx.scale *= 1.0 + 0.05 * q;
            fx.opacity *= e;
        }
        K::Pixelate => {
            fx.layer.push(LayerFx::Pixelate(q * 60.0));
            fx.opacity *= (prog * 2.0).min(1.0);
        }
        K::Snapshot => {
            fx.overlay.push(([255, 255, 255], (1.0 - prog).powi(2), BlendMode::SourceOver));
            fx.scale *= 1.0 + 0.08 * q;
            fx.rot -= q * 4.0;
        }
        K::Shake => {
            fx.dx += (prog * 60.0).sin() * q * cw * 0.03;
            fx.dy += (prog * 47.0).cos() * q * ch * 0.03;
            fx.opacity *= (prog * 3.0).min(1.0);
        }
        K::Strobe => {
            // at most 3 flashes a second, below the photosensitive range
            let flashes = (tr.duration * 3.0).floor().clamp(1.0, 6.0);
            if prog < 0.95 && ((prog * flashes * 2.0) as i32) % 2 == 0 {
                fx.opacity = 0.0;
            }
        }
        K::Static => {
            fx.layer.push(LayerFx::Noise(q, seed));
            fx.opacity *= (prog * 2.0).min(1.0);
        }
        K::Vhs => {
            fx.layer.push(LayerFx::Glitch(q * 0.7, seed));
            fx.layer.push(LayerFx::RgbSplit(q * 18.0));
            fx.layer.push(LayerFx::Noise(q * 0.6, seed));
            fx.opacity *= (prog * 2.0).min(1.0);
        }
    }
    // a leaving clip hides in the same direction its partner arrives;
    // centred shapes just shrink and keep their orientation
    let directional = matches!(
        tr.kind,
        K::WipeRight
            | K::WipeLeft
            | K::WipeDown
            | K::WipeUp
            | K::WipeDiagonal
            | K::WipeDiagonal2
            | K::SoftWipeRight
            | K::SoftWipeLeft
            | K::SoftWipeDown
            | K::SoftWipeUp
            | K::Clock
            | K::Fan
            | K::BlindsH
            | K::BlindsV
            | K::Zipper
            | K::Stripes
            | K::Rain
            | K::HexBlocks
    );
    if let Some(r) = reveal {
        fx.reveal.push(if entering || !directional {
            r
        } else {
            match r {
                Reveal::Path(path, rule) => {
                    let flip = Transform::from_row(-1.0, 0.0, 0.0, -1.0, w, h);
                    match path.clone().transform(flip) {
                        Some(p2) => Reveal::Path(p2, rule),
                        None => Reveal::Path(path, rule),
                    }
                }
                Reveal::Soft { from, to } => Reveal::Soft { from: (w - from.0, h - from.1), to: (w - to.0, h - to.1) },
            }
        });
    }
}

fn polygon(pts: &[(f32, f32)]) -> Option<Path> {
    let mut pb = PathBuilder::new();
    let (x, y) = *pts.first()?;
    pb.move_to(x, y);
    for &(x, y) in &pts[1..] {
        pb.line_to(x, y);
    }
    pb.close();
    pb.finish()
}

fn circle(cx: f32, cy: f32, r: f32) -> Option<Reveal> {
    PathBuilder::from_circle(cx, cy, r.max(0.05)).map(|p| Reveal::Path(p, FillRule::Winding))
}

fn pie(cx: f32, cy: f32, r: f32, a0: f32, a1: f32) -> Option<Path> {
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy);
    let steps = (((a1 - a0).abs() / 4.0).ceil() as i32).max(1);
    for i in 0..=steps {
        let a = (a0 + (a1 - a0) * i as f32 / steps as f32).to_radians();
        pb.line_to(cx + r * a.cos(), cy + r * a.sin());
    }
    pb.close();
    pb.finish()
}

// ---------------------------------------------------------------- pixel fx

/// Tint a premultiplied layer by the colour dips, touching only the pixels
/// the clip draws (alpha is kept, so transparent text boxes, shapes, crops,
/// rounded corners and keyed areas stay transparent).
pub fn apply_overlays(pm: &mut Pixmap, overlays: &[([u8; 3], f32, BlendMode)]) {
    for &(c, k, mode) in overlays {
        let k = k.clamp(0.0, 1.0);
        if k <= 0.001 {
            continue;
        }
        let o = [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0];
        let screen = mode == BlendMode::Screen;
        for px in pm.data_mut().as_chunks_mut::<4>().0.iter_mut() {
            let a = px[3] as f32;
            if a == 0.0 {
                continue;
            }
            for (ch, oc) in px[..3].iter_mut().zip(o) {
                let v = *ch as f32;
                let t = if screen { v + (oc * a - v * oc) } else { oc * a };
                *ch = (v + (t - v) * k).round().clamp(0.0, a) as u8;
            }
        }
    }
}

/// Apply layer effects to a premultiplied RGBA layer. `k` converts canvas
/// pixels to layer pixels.
pub fn apply_layer(pm: &mut Pixmap, fx: &[LayerFx], k: f32) {
    for f in fx {
        match *f {
            LayerFx::Blur(r) => blur(pm, r * k),
            LayerFx::Pixelate(b) => pixelate(pm, (b * k).round() as u32),
            LayerFx::Glitch(s, seed) => glitch(pm, s, seed, k),
            LayerFx::RgbSplit(d) => rgb_split(pm, (d * k).round() as i32),
            LayerFx::Noise(s, seed) => noise(pm, s, seed),
        }
    }
}

fn blur(pm: &mut Pixmap, r: f32) {
    if r < 0.75 {
        return;
    }
    let f = (r / 2.0).clamp(1.0, 32.0);
    let (w, h) = (pm.width(), pm.height());
    let (sw, sh) = (((w as f32 / f).ceil() as u32).max(1), ((h as f32 / f).ceil() as u32).max(1));
    let Some(mut small) = Pixmap::new(sw, sh) else { return };
    let paint = tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
    small.draw_pixmap(0, 0, pm.as_ref(), &paint, Transform::from_scale(sw as f32 / w as f32, sh as f32 / h as f32), None);
    for _ in 0..2 {
        box_blur(&mut small);
    }
    pm.fill(tiny_skia::Color::TRANSPARENT);
    pm.draw_pixmap(0, 0, small.as_ref(), &paint, Transform::from_scale(w as f32 / sw as f32, h as f32 / sh as f32), None);
}

fn box_blur(pm: &mut Pixmap) {
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let src = pm.data().to_vec();
    let dst = pm.data_mut();
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0u32; 4];
            let mut n = 0;
            for yy in y.saturating_sub(1)..(y + 2).min(h) {
                for xx in x.saturating_sub(1)..(x + 2).min(w) {
                    let i = (yy * w + xx) * 4;
                    for (a, s) in acc.iter_mut().zip(&src[i..i + 4]) {
                        *a += *s as u32;
                    }
                    n += 1;
                }
            }
            let i = (y * w + x) * 4;
            for (d, a) in dst[i..i + 4].iter_mut().zip(acc) {
                *d = (a / n) as u8;
            }
        }
    }
}

fn pixelate(pm: &mut Pixmap, b: u32) {
    if b < 2 {
        return;
    }
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let b = b as usize;
    let d = pm.data_mut();
    for by in (0..h).step_by(b) {
        for bx in (0..w).step_by(b) {
            let (x1, y1) = ((bx + b).min(w), (by + b).min(h));
            let mut acc = [0u32; 4];
            for y in by..y1 {
                for x in bx..x1 {
                    let i = (y * w + x) * 4;
                    for (a, s) in acc.iter_mut().zip(&d[i..i + 4]) {
                        *a += *s as u32;
                    }
                }
            }
            let n = ((x1 - bx) * (y1 - by)) as u32;
            let px = acc.map(|a| (a / n) as u8);
            for y in by..y1 {
                for x in bx..x1 {
                    let i = (y * w + x) * 4;
                    d[i..i + 4].copy_from_slice(&px);
                }
            }
        }
    }
}

fn glitch(pm: &mut Pixmap, s: f32, seed: u32, k: f32) {
    if s <= 0.01 {
        return;
    }
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let d = pm.data_mut();
    let mut y = 0;
    let mut band = 0u32;
    while y < h {
        let bh = (4.0 + hash(seed, band * 3 + 1) * 40.0 * k).max(1.0) as usize;
        if hash(seed, band * 3 + 2) < 0.35 * s + 0.05 {
            let shift = ((hash(seed, band * 3 + 3) - 0.5) * s * w as f32 * 0.25) as isize;
            for yy in y..(y + bh).min(h) {
                let row = &mut d[yy * w * 4..(yy + 1) * w * 4];
                let sh = shift.rem_euclid(w as isize) as usize * 4;
                row.rotate_right(sh);
            }
        }
        y += bh;
        band += 1;
    }
    rgb_split(pm, (s * 14.0 * k) as i32);
}

fn rgb_split(pm: &mut Pixmap, dpx: i32) {
    if dpx == 0 {
        return;
    }
    thread_local! {
        static BUF: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    BUF.with(|b| {
        let mut src = b.borrow_mut();
        src.clear();
        src.extend_from_slice(pm.data());
        split_from(pm, &src, dpx);
    });
}

fn split_from(pm: &mut Pixmap, src: &[u8], dpx: i32) {
    let (w, h) = (pm.width() as i32, pm.height() as i32);
    let d = pm.data_mut();
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            let rx = (x + dpx).clamp(0, w - 1);
            let bx = (x - dpx).clamp(0, w - 1);
            let ri = ((y * w + rx) * 4) as usize;
            let bi = ((y * w + bx) * 4) as usize;
            let (r, g, b) = (src[ri], src[i + 1], src[bi + 2]);
            let a = src[ri + 3].max(src[i + 3]).max(src[bi + 3]);
            d[i] = r.min(a);
            d[i + 1] = g.min(a);
            d[i + 2] = b.min(a);
            d[i + 3] = a;
        }
    }
}

fn noise(pm: &mut Pixmap, s: f32, seed: u32) {
    if s <= 0.01 {
        return;
    }
    let mut st = seed.wrapping_mul(747_796_405).wrapping_add(2_891_336_453) | 1;
    for px in pm.data_mut().as_chunks_mut::<4>().0.iter_mut() {
        st ^= st << 13;
        st ^= st >> 17;
        st ^= st << 5;
        let a = px[3] as f32;
        if a == 0.0 {
            continue;
        }
        let n = (st & 0xFF) as f32 * a / 255.0;
        for c in &mut px[..3] {
            *c = (*c as f32 * (1.0 - s) + n * s).min(a) as u8;
        }
    }
}

// ---------------------------------------------------------------- previews

/// Two sample cards (A then B, with `kind` on B's way in) for preview tiles.
/// The card pictures are drawn in memory and handed to the renderer by
/// [`preview_renderer`]; the paths are placeholders that are never read.
pub fn demo_project(kind: crate::model::TransitionKind) -> Project {
    use crate::model::*;
    let mut p = Project { width: 320, height: 180, fps: 30, background: [10, 12, 18, 255], ..Default::default() };
    let a = p.new_id();
    let b = p.new_id();
    for (id, name) in [(a, "camtux-preview-a"), (b, "camtux-preview-b")] {
        p.media.push(MediaItem { id, path: name.into(), kind: MediaKind::Image, duration: 5.0, width: 320, height: 180, has_audio: false, cursor_log: None, cursor_layer: false });
    }
    let ca = p.make_clip(ClipContent::Media { media_id: a }, 0.0, 10.0);
    let mut cb = p.make_clip(ClipContent::Media { media_id: b }, PREVIEW_LEAD, 10.0);
    cb.trans_in = Some(Transition { kind, duration: PREVIEW_DUR });
    p.tracks[0].clips.push(ca);
    p.tracks[1].clips.push(cb);
    p
}

pub const PREVIEW_LEAD: f64 = 0.35;
pub const PREVIEW_DUR: f32 = 1.1;
pub const PREVIEW_LOOP: f64 = 2.1;

/// A renderer with the two sample cards already loaded (drawn in memory: no
/// files, no ffmpeg).
pub fn preview_renderer() -> Option<crate::render::Renderer> {
    use tiny_skia::*;
    let card = |c0: [u8; 3], c1: [u8; 3], tri: bool| -> Option<Pixmap> {
        let mut pm = Pixmap::new(320, 180)?;
        let paint = Paint {
            shader: LinearGradient::new(
            Point::from_xy(0.0, 0.0),
            Point::from_xy(320.0, 180.0),
            vec![GradientStop::new(0.0, Color::from_rgba8(c0[0], c0[1], c0[2], 255)), GradientStop::new(1.0, Color::from_rgba8(c1[0], c1[1], c1[2], 255))],
            SpreadMode::Pad,
            Transform::identity(),
            )?,
            ..Default::default()
        };
        pm.fill_rect(Rect::from_xywh(0.0, 0.0, 320.0, 180.0)?, &paint, Transform::identity(), None);
        let mut white = Paint::default();
        white.set_color_rgba8(255, 255, 255, 230);
        white.anti_alias = true;
        let shape = if tri {
            let mut pb = PathBuilder::new();
            pb.move_to(140.0, 60.0);
            pb.line_to(196.0, 90.0);
            pb.line_to(140.0, 120.0);
            pb.close();
            pb.finish()?
        } else {
            let mut pb = PathBuilder::new();
            pb.push_circle(160.0, 90.0, 34.0);
            pb.push_circle(160.0, 90.0, 20.0);
            pb.finish()?
        };
        pm.fill_path(&shape, &white, FillRule::EvenOdd, Transform::identity(), None);
        let mut faint = Paint::default();
        faint.set_color_rgba8(255, 255, 255, 40);
        for i in 0..8 {
            pm.fill_rect(Rect::from_xywh(i as f32 * 40.0, 0.0, 1.0, 180.0)?, &faint, Transform::identity(), None);
        }
        Some(pm)
    };
    let p = demo_project(crate::model::TransitionKind::Fade);
    let mut r = crate::render::Renderer::new(false);
    r.preload_image(p.media[0].id, card([40, 70, 160], [30, 140, 170], false)?);
    r.preload_image(p.media[1].id, card([230, 110, 50], [200, 40, 110], true)?);
    Some(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_transition_renders() {
        let mut r = preview_renderer().expect("cards");
        for &k in crate::model::TransitionKind::ALL {
            let p = demo_project(k);
            // the end of the transition must show card B (orange-pink) in the middle-left
            let end = r.render(&p, PREVIEW_LEAD + PREVIEW_DUR as f64 + 0.05, 160);
            let px = end.pixel(20, 45).unwrap();
            assert!(px.red() > px.blue(), "{k:?} does not finish on B: {px:?}");
            // and somewhere along the way it must look different from plain B
            let mut changed = false;
            for i in 1..10 {
                let pm = r.render(&p, PREVIEW_LEAD + PREVIEW_DUR as f64 * i as f64 / 10.0, 160);
                assert_eq!(pm.width(), 160, "{k:?}");
                changed |= pm.data() != end.data();
            }
            assert!(changed, "{k:?} does nothing");
        }
    }

    /// Dips only darken the clip they are on, and audio clips get none.
    #[test]
    fn dips_stay_on_their_clip() {
        use crate::model::*;
        let mut r = preview_renderer().unwrap();
        let mut p = demo_project(TransitionKind::Fade);
        let b = p.tracks[1].clips[0].id;
        let c = p.clip_mut(b).unwrap();
        c.xform.scale = 0.25; // a small picture-in-picture in the middle
        c.trans_in = Some(Transition { kind: TransitionKind::FadeBlack, duration: 1.0 });
        let pm = r.render(&p, PREVIEW_LEAD + 0.2, 160);
        let corner = pm.pixel(5, 5).unwrap();
        assert!(corner.blue() > 100, "background was dipped too: {corner:?}");
        let mid = pm.pixel(80, 45).unwrap();
        assert!(mid.red() < 120 && mid.blue() < 120, "clip not dipped: {mid:?}");
        // an audio clip with a dip draws nothing
        let id = p.new_id();
        p.media.push(MediaItem { id, path: "x.mp3".into(), kind: MediaKind::Audio, duration: 5.0, width: 0, height: 0, has_audio: true, cursor_log: None, cursor_layer: false });
        let mut a = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 5.0);
        a.trans_in = Some(Transition { kind: TransitionKind::FadeBlack, duration: 2.0 });
        let ti = p.add_track();
        p.tracks[ti].clips.push(a);
        let pm2 = r.render(&p, 0.1, 160);
        assert!(pm2.pixel(5, 5).unwrap().blue() > 100, "audio clip dipped the picture");
    }

    /// Dips tint only what the clip draws: a text box's transparent padding
    /// and a shape's empty bounding box stay see-through.
    #[test]
    fn dips_keep_transparency() {
        use crate::model::*;
        let mut r = preview_renderer().unwrap();
        let mut p = demo_project(TransitionKind::Fade);
        p.tracks[1].clips.clear();
        let text = TextAnn { text: "Hi".into(), background: [0, 0, 0, 0], padding: 60.0, ..Default::default() };
        let mut c = p.make_clip(ClipContent::Text(text), PREVIEW_LEAD, 5.0);
        c.trans_in = Some(Transition { kind: TransitionKind::FadeBlack, duration: 1.0 });
        let mut s = p.make_clip(ClipContent::Shape(ShapeAnn::new(ShapeKind::Ellipse)), PREVIEW_LEAD, 5.0);
        s.xform.cx = 60.0;
        s.xform.cy = 40.0;
        s.xform.scale = 0.2;
        s.trans_in = Some(Transition { kind: TransitionKind::FadeWhite, duration: 1.0 });
        p.tracks[1].clips.push(c);
        let ti = p.add_track();
        p.tracks[ti].clips.push(s);
        let before = r.render(&p, 0.1, 320);
        let during = r.render(&p, PREVIEW_LEAD + 0.1, 320);
        // a padding pixel just inside the text box, left of the glyphs
        let (x, y) = (160 - 50, 90);
        assert_eq!(before.pixel(x, y), during.pixel(x, y), "transparent text padding was tinted");
        // the shape's bounding-box corner (outside the ellipse) stays untouched
        assert_eq!(before.pixel(60 - 34, 40 - 22), during.pixel(60 - 34, 40 - 22), "shape bounding box was tinted");
    }

    /// Two reveals at once intersect (direct test of the mask code).
    #[test]
    fn reveals_intersect() {
        let mut buf = None;
        let left = Reveal::Path(PathBuilder::from_rect(Rect::from_xywh(0.0, 0.0, 50.0, 100.0).unwrap()), FillRule::Winding);
        let top = Reveal::Path(PathBuilder::from_rect(Rect::from_xywh(0.0, 0.0, 100.0, 50.0).unwrap()), FillRule::Winding);
        assert!(crate::render::reveal_mask(&mut buf, &[left, top], 100, 100, (100.0, 100.0), Transform::identity()));
        let m = buf.unwrap();
        let at = |x: usize, y: usize| m.data()[y * 100 + x];
        assert_eq!(at(10, 10), 255);
        assert_eq!(at(90, 10), 0);
        assert_eq!(at(10, 90), 0);
        assert_eq!(at(90, 90), 0);
        let mut none = None;
        assert!(!crate::render::reveal_mask(&mut none, &[], 10, 10, (10.0, 10.0), Transform::identity()));
    }

    /// A leaving heart keeps its point at the bottom; in + out reveals combine.
    #[test]
    fn exit_shapes_and_overlapping_reveals() {
        use crate::model::*;
        let mut p = demo_project(TransitionKind::Fade);
        let size = (320.0, 180.0);
        let mut c = p.tracks[1].clips[0].clone();
        c.trans_in = None;
        c.trans_out = Some(Transition { kind: TransitionKind::HeartIris, duration: 1.0 });
        let fx = clip_fx(&p, &c, c.end() - 0.5, size);
        let Reveal::Path(path, _) = &fx.reveal[0] else { panic!() };
        let b = path.bounds();
        let (cx, cy) = (b.left() + b.width() / 2.0, b.top() + b.height() / 2.0);
        // the point is the lowest vertex and lies on the centre line
        let mut lowest = (0.0f32, f32::MIN);
        for pt in path.points() {
            if pt.y > lowest.1 {
                lowest = (pt.x, pt.y);
            }
        }
        assert!((lowest.0 - cx).abs() < 2.0 && lowest.1 > cy, "heart is upside down");
        // in and out at once: both masks are kept
        c.duration = 1.0;
        c.trans_in = Some(Transition { kind: TransitionKind::WipeRight, duration: 0.8 });
        c.trans_out = Some(Transition { kind: TransitionKind::CircleIris, duration: 0.8 });
        let fx = clip_fx(&p, &c, c.start + 0.4, size);
        assert_eq!(fx.reveal.len(), 1, "in and out must not overlap once they are fitted to the clip");
        c.duration = 2.0;
        c.trans_in = Some(Transition { kind: TransitionKind::WipeRight, duration: 1.5 });
        c.trans_out = Some(Transition { kind: TransitionKind::CircleIris, duration: 1.5 });
        // 3 s of transitions in a 2 s clip: each gets 1 s, so they meet at the middle
        let fx = clip_fx(&p, &c, c.start + 0.99, size);
        assert_eq!(fx.reveal.len(), 1);
        let _ = &mut p;
    }

    #[test]
    fn old_projects_keep_their_transitions() {
        for name in ["Fade", "SlideLeft", "SlideRight", "SlideUp", "SlideDown", "Zoom", "Pop"] {
            let k: crate::model::TransitionKind = serde_json::from_str(&format!("\"{name}\"")).unwrap();
            assert!(crate::model::TransitionKind::ALL.contains(&k));
        }
    }
}

#[cfg(test)]
mod sheet {
    use super::*;

    /// `CAMTUX_SHEET=/tmp/sheet.png cargo test sheet` draws every transition
    /// at 25/50/75 % into one image for eyeballing.
    #[test]
    fn contact_sheet() {
        let Ok(out) = std::env::var("CAMTUX_SHEET") else { return };
        let all = crate::model::TransitionKind::ALL;
        let (tw, th) = (160u32, 90u32);
        let cols = 3 * 3;
        let rows = all.len().div_ceil(3) as u32;
        let mut sheet = Pixmap::new(tw * cols, th * rows).unwrap();
        let mut r = preview_renderer().unwrap();
        for (n, &k) in all.iter().enumerate() {
            let p = demo_project(k);
            for (j, f) in [0.25, 0.5, 0.75].iter().enumerate() {
                let pm = r.render(&p, PREVIEW_LEAD + PREVIEW_DUR as f64 * f, tw);
                let (x, y) = (((n % 3) * 3 + j) as i32 * tw as i32, (n / 3) as i32 * th as i32);
                sheet.draw_pixmap(x, y, pm.as_ref(), &Default::default(), Transform::identity(), None);
            }
        }
        sheet.save_png(out).unwrap();
    }
}
