//! Behaviors (In / During / Out motion presets) and Animations (timed
//! transform changes drawn as arrows on a clip). Written from scratch for
//! CamTux.

use crate::model::Xform;
use crate::transitions::{Fx, LayerFx, Reveal};
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;
use tiny_skia::{FillRule, PathBuilder, Rect};

// ------------------------------------------------------------------ easing

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Ease {
    Linear,
    In,
    Out,
    #[default]
    InOut,
    Back,
    Bounce,
    Elastic,
}

impl Ease {
    pub const ALL: [Ease; 7] = [Ease::Linear, Ease::In, Ease::Out, Ease::InOut, Ease::Back, Ease::Bounce, Ease::Elastic];
    pub fn label(self) -> &'static str {
        match self {
            Ease::Linear => "Linear",
            Ease::In => "Ease in",
            Ease::Out => "Ease out",
            Ease::InOut => "Ease in & out",
            Ease::Back => "Overshoot",
            Ease::Bounce => "Bounce",
            Ease::Elastic => "Elastic",
        }
    }
    pub fn apply(self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Ease::Linear => x,
            Ease::In => x * x * x,
            Ease::Out => 1.0 - (1.0 - x).powi(3),
            Ease::InOut => x * x * (3.0 - 2.0 * x),
            Ease::Back => {
                let y = x - 1.0;
                1.0 + 2.70158 * y * y * y + 1.70158 * y * y
            }
            Ease::Bounce => bounce(x),
            Ease::Elastic => {
                if x <= 0.0 || x >= 1.0 {
                    x
                } else {
                    2f32.powf(-10.0 * x) * ((x * 10.0 - 0.75) * (2.0 * PI / 3.0)).sin() + 1.0
                }
            }
        }
    }
}

fn bounce(x: f32) -> f32 {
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

// --------------------------------------------------------------- behaviors

/// How a clip arrives (and, played backwards, how it leaves).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Stage {
    None,
    Fade,
    Pop,
    FlyLeft,
    FlyRight,
    Rise,
    Sink,
    Drop,
    Zoom,
    Explode,
    Spin,
    Wipe,
    Unfold,
    Blur,
}

impl Stage {
    pub const ALL: [Stage; 14] = [
        Stage::None,
        Stage::Fade,
        Stage::Pop,
        Stage::FlyLeft,
        Stage::FlyRight,
        Stage::Rise,
        Stage::Sink,
        Stage::Drop,
        Stage::Zoom,
        Stage::Explode,
        Stage::Spin,
        Stage::Wipe,
        Stage::Unfold,
        Stage::Blur,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Stage::None => "None",
            Stage::Fade => "Fade",
            Stage::Pop => "Pop",
            Stage::FlyLeft => "Fly from left",
            Stage::FlyRight => "Fly from right",
            Stage::Rise => "Rise",
            Stage::Sink => "Sink",
            Stage::Drop => "Drop & bounce",
            Stage::Zoom => "Zoom",
            Stage::Explode => "Explode",
            Stage::Spin => "Spin",
            Stage::Wipe => "Wipe",
            Stage::Unfold => "Unfold",
            Stage::Blur => "Blur",
        }
    }
}

/// What a clip does while it's on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum During {
    None,
    Pulse,
    Wiggle,
    Float,
    Drift,
    Jump,
    Heartbeat,
    Shake,
    Swing,
    Blink,
    Spin,
    Breathe,
}

impl During {
    pub const ALL: [During; 12] = [
        During::None,
        During::Pulse,
        During::Wiggle,
        During::Float,
        During::Drift,
        During::Jump,
        During::Heartbeat,
        During::Shake,
        During::Swing,
        During::Blink,
        During::Spin,
        During::Breathe,
    ];
    pub fn label(self) -> &'static str {
        match self {
            During::None => "None",
            During::Pulse => "Pulse",
            During::Wiggle => "Wiggle",
            During::Float => "Float",
            During::Drift => "Drift",
            During::Jump => "Jump",
            During::Heartbeat => "Heartbeat",
            During::Shake => "Shake",
            During::Swing => "Swing",
            During::Blink => "Blink",
            During::Spin => "Spin",
            During::Breathe => "Breathe",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Behavior {
    pub name: BehaviorPreset,
    pub in_style: Stage,
    pub in_dur: f32,
    pub during: During,
    /// Seconds per loop of the During motion.
    pub loop_secs: f32,
    pub out_style: Stage,
    pub out_dur: f32,
    /// 0.25 (subtle) .. 2 (strong).
    pub intensity: f32,
    /// Text only: animate each letter on its own, one after another.
    #[serde(default)]
    pub letters: bool,
    /// Seconds between letters.
    #[serde(default = "d_stagger")]
    pub stagger: f32,
}

impl Behavior {
    /// Moves letter by letter. (A wipe or blur is one movement of the whole
    /// text.)
    pub fn by_letter(&self) -> bool {
        let whole = |s: Stage| matches!(s, Stage::Wipe | Stage::Blur | Stage::Explode);
        self.letters && !whole(self.in_style) && !whole(self.out_style)
    }
}

fn d_stagger() -> f32 {
    0.05
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BehaviorPreset {
    PopUp,
    Fade,
    FlyIn,
    Shift,
    Drift,
    Pulse,
    Wiggle,
    JumpFall,
    Explode,
    Reveal,
    Spin,
    Float,
    Heartbeat,
    Swing,
    Shake,
    Blink,
    Unfold,
    Dream,
    Custom,
}

impl BehaviorPreset {
    pub const ALL: [BehaviorPreset; 18] = [
        BehaviorPreset::PopUp,
        BehaviorPreset::Fade,
        BehaviorPreset::FlyIn,
        BehaviorPreset::Shift,
        BehaviorPreset::Drift,
        BehaviorPreset::Pulse,
        BehaviorPreset::Wiggle,
        BehaviorPreset::JumpFall,
        BehaviorPreset::Explode,
        BehaviorPreset::Reveal,
        BehaviorPreset::Spin,
        BehaviorPreset::Float,
        BehaviorPreset::Heartbeat,
        BehaviorPreset::Swing,
        BehaviorPreset::Shake,
        BehaviorPreset::Blink,
        BehaviorPreset::Unfold,
        BehaviorPreset::Dream,
    ];
    pub fn label(self) -> &'static str {
        match self {
            BehaviorPreset::PopUp => "Pop up",
            BehaviorPreset::Fade => "Fade",
            BehaviorPreset::FlyIn => "Fly in",
            BehaviorPreset::Shift => "Shift",
            BehaviorPreset::Drift => "Drift",
            BehaviorPreset::Pulse => "Pulse",
            BehaviorPreset::Wiggle => "Wiggle",
            BehaviorPreset::JumpFall => "Jump & fall",
            BehaviorPreset::Explode => "Explode",
            BehaviorPreset::Reveal => "Reveal",
            BehaviorPreset::Spin => "Spin",
            BehaviorPreset::Float => "Float",
            BehaviorPreset::Heartbeat => "Heartbeat",
            BehaviorPreset::Swing => "Swing",
            BehaviorPreset::Shake => "Shake",
            BehaviorPreset::Blink => "Blink",
            BehaviorPreset::Unfold => "Unfold",
            BehaviorPreset::Dream => "Dream",
            BehaviorPreset::Custom => "Custom",
        }
    }
    pub fn behavior(self) -> Behavior {
        use During as D;
        use Stage as S;
        let (i, d, o) = match self {
            BehaviorPreset::PopUp => (S::Pop, D::None, S::Pop),
            BehaviorPreset::Fade => (S::Fade, D::None, S::Fade),
            BehaviorPreset::FlyIn => (S::FlyLeft, D::None, S::FlyRight),
            BehaviorPreset::Shift => (S::Rise, D::None, S::Rise),
            BehaviorPreset::Drift => (S::Fade, D::Drift, S::Fade),
            BehaviorPreset::Pulse => (S::Pop, D::Pulse, S::Pop),
            BehaviorPreset::Wiggle => (S::Pop, D::Wiggle, S::Pop),
            BehaviorPreset::JumpFall => (S::Drop, D::Jump, S::Sink),
            BehaviorPreset::Explode => (S::Zoom, D::None, S::Explode),
            BehaviorPreset::Reveal => (S::Wipe, D::None, S::Wipe),
            BehaviorPreset::Spin => (S::Spin, D::None, S::Spin),
            BehaviorPreset::Float => (S::Fade, D::Float, S::Fade),
            BehaviorPreset::Heartbeat => (S::Pop, D::Heartbeat, S::Pop),
            BehaviorPreset::Swing => (S::Unfold, D::Swing, S::Unfold),
            BehaviorPreset::Shake => (S::Fade, D::Shake, S::Fade),
            BehaviorPreset::Blink => (S::Fade, D::Blink, S::Fade),
            BehaviorPreset::Unfold => (S::Unfold, D::None, S::Unfold),
            BehaviorPreset::Dream => (S::Blur, D::Breathe, S::Blur),
            BehaviorPreset::Custom => (S::Fade, D::None, S::Fade),
        };
        Behavior { name: self, in_style: i, in_dur: 0.6, during: d, loop_secs: 1.6, out_style: o, out_dur: 0.5, intensity: 1.0, letters: false, stagger: d_stagger() }
    }
}

/// One In/Out stage at progress `prog` (0 = hidden, 1 = settled).
#[allow(clippy::too_many_arguments)]
fn stage(fx: &mut Fx, s: Stage, prog: f32, entering: bool, amt: f32, canvas: (f32, f32), size: (f32, f32), reveal: &mut Option<Reveal>) {
    let e = Ease::InOut.apply(prog);
    let q = 1.0 - e;
    let (cw, ch) = canvas;
    match s {
        Stage::None => {}
        Stage::Fade => fx.opacity *= e,
        Stage::Pop => {
            fx.scale *= Ease::Back.apply(prog).max(0.01);
            fx.opacity *= (prog * 3.0).min(1.0);
        }
        Stage::FlyLeft | Stage::FlyRight => {
            // a leaving clip keeps flying the same way it came in
            let dir = if s == Stage::FlyLeft { -1.0 } else { 1.0 };
            let side = if entering { dir } else { -dir };
            let r = 1.0 - Ease::Out.apply(prog);
            fx.dx += side * r * (cw / 2.0 + size.0 / 2.0) * amt.max(0.3);
        }
        Stage::Rise => {
            fx.dy += if entering { 1.0 } else { -1.0 } * q * 80.0 * amt;
            fx.opacity *= e;
        }
        Stage::Sink => {
            fx.dy += q * 120.0 * amt * if entering { -1.0 } else { 1.0 };
            fx.opacity *= e;
        }
        Stage::Drop => {
            if entering {
                fx.dy -= (1.0 - bounce(prog)) * (ch / 2.0 + size.1) * amt.max(0.3);
            } else {
                fx.dy += q * q * (ch / 2.0 + size.1) * amt.max(0.3);
            }
        }
        Stage::Zoom => {
            fx.scale *= e.max(0.01);
            fx.opacity *= e;
        }
        Stage::Explode => {
            fx.scale *= 1.0 + 1.5 * q * amt;
            fx.opacity *= e;
            fx.layer.push(LayerFx::Blur(q * 18.0 * amt));
        }
        Stage::Spin => {
            fx.rot += if entering { -1.0 } else { 1.0 } * q * 360.0 * amt;
            fx.scale *= e.max(0.01);
        }
        Stage::Wipe => {
            let (w, h) = size;
            let r = if entering { Rect::from_ltrb(0.0, 0.0, (e * w).max(0.01), h) } else { Rect::from_ltrb(w - (e * w).max(0.01), 0.0, w, h) };
            if let Some(r) = r {
                *reveal = Some(Reveal::Path(PathBuilder::from_rect(r), FillRule::Winding));
            }
        }
        Stage::Unfold => {
            fx.sy *= Ease::Back.apply(prog).max(0.01);
            fx.pivot.1 = -0.5;
        }
        Stage::Blur => {
            fx.opacity *= e;
            fx.layer.push(LayerFx::Blur(q * 24.0 * amt));
        }
    }
}

fn during(fx: &mut Fx, d: During, phase: f32, amt: f32, seed: u32) {
    let s = (phase * 2.0 * PI).sin();
    match d {
        During::None => {}
        During::Pulse => fx.scale *= 1.0 + 0.06 * amt * s,
        During::Wiggle => fx.rot += 4.0 * amt * (phase * 4.0 * PI).sin() * (phase * 2.0 * PI).cos().abs(),
        During::Float => fx.dy += 10.0 * amt * s,
        During::Drift => fx.dx += 14.0 * amt * s,
        During::Jump => fx.dy -= 30.0 * amt * (phase * 2.0 * PI).sin().abs(),
        During::Heartbeat => {
            let p = phase.fract();
            let beat = |c: f32| (-((p - c) * 14.0).powi(2)).exp();
            fx.scale *= 1.0 + 0.08 * amt * (beat(0.15) + 0.7 * beat(0.4));
        }
        During::Shake => {
            let j = |k: u32| crate::transitions::hash(seed, k) - 0.5;
            fx.dx += j(1) * 8.0 * amt;
            fx.dy += j(2) * 8.0 * amt;
        }
        During::Swing => {
            fx.rot += 6.0 * amt * s;
        }
        During::Blink => {
            let p = phase.fract();
            if p > 0.85 {
                fx.opacity *= ((p - 0.925).abs() / 0.075).clamp(0.15, 1.0);
            }
        }
        During::Spin => fx.rot += 360.0 * phase.fract(),
        During::Breathe => {
            fx.scale *= 1.0 + 0.03 * amt * s;
            fx.opacity *= 0.85 + 0.15 * (0.5 + 0.5 * s);
        }
    }
}

/// Add a clip's behavior at clip-local time `lt` to `fx`.
pub fn apply_behavior(fx: &mut Fx, b: &Behavior, lt: f32, clip_dur: f32, canvas: (f32, f32), size: (f32, f32), seed: u32) {
    let amt = b.intensity.clamp(0.1, 3.0);
    // in + out share short clips
    let (mut din, mut dout) = (b.in_dur.max(0.0), b.out_dur.max(0.0));
    if din + dout > clip_dur && din + dout > 0.0 {
        let k = clip_dur / (din + dout);
        din *= k;
        dout *= k;
    }
    let mut reveal = None;
    let rem = clip_dur - lt;
    if b.in_style != Stage::None && din > 0.0 && lt < din {
        stage(fx, b.in_style, lt / din, true, amt, canvas, size, &mut reveal);
    } else if b.out_style != Stage::None && dout > 0.0 && rem < dout {
        stage(fx, b.out_style, rem / dout, false, amt, canvas, size, &mut reveal);
    }
    if b.during != During::None {
        // ease the loop in after the entrance so nothing jumps
        let since = (lt - din).max(0.0);
        let ramp = (since / 0.3).min(1.0) * (rem / 0.3).min(1.0);
        let mut d = Fx::default();
        during(&mut d, b.during, since / b.loop_secs.max(0.1), amt, seed);
        fx.dx += d.dx * ramp;
        fx.dy += d.dy * ramp;
        // (a spin begins upright by itself, and easing it out would turn it
        // back)
        fx.rot += if b.during == During::Spin { d.rot } else { d.rot * ramp };
        fx.scale *= 1.0 + (d.scale - 1.0) * ramp;
        fx.opacity *= 1.0 + (d.opacity - 1.0) * ramp;
    }
    if let Some(r) = reveal {
        fx.reveal.push(r);
    }
}

// --------------------------------------------------------------- animations

/// A clip's animated state relative to its base position.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimState {
    pub scale: f32,
    pub dx: f32,
    pub dy: f32,
    pub rot: f32,
    pub opacity: f32,
}

impl Default for AnimState {
    fn default() -> Self {
        AnimState { scale: 1.0, dx: 0.0, dy: 0.0, rot: 0.0, opacity: 1.0 }
    }
}

impl AnimState {
    pub fn lerp(a: AnimState, b: AnimState, k: f32) -> AnimState {
        AnimState {
            scale: a.scale + (b.scale - a.scale) * k,
            dx: a.dx + (b.dx - a.dx) * k,
            dy: a.dy + (b.dy - a.dy) * k,
            rot: a.rot + (b.rot - a.rot) * k,
            opacity: a.opacity + (b.opacity - a.opacity) * k,
        }
    }
    pub fn is_identity(&self) -> bool {
        *self == AnimState::default()
    }
    pub fn apply(&self, x: Xform) -> Xform {
        Xform { cx: x.cx + self.dx, cy: x.cy + self.dy, scale: x.scale * self.scale, rotation: x.rotation + self.rot }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AnimKind {
    ScaleUp,
    ScaleDown,
    ScaleToFit,
    TiltLeft,
    TiltRight,
    FadeOut,
    FadeIn,
    MoveLeft,
    MoveRight,
    MoveUp,
    MoveDown,
    Restore,
    Custom,
}

impl AnimKind {
    pub const ALL: [AnimKind; 13] = [
        AnimKind::ScaleUp,
        AnimKind::ScaleDown,
        AnimKind::ScaleToFit,
        AnimKind::TiltLeft,
        AnimKind::TiltRight,
        AnimKind::FadeOut,
        AnimKind::FadeIn,
        AnimKind::MoveLeft,
        AnimKind::MoveRight,
        AnimKind::MoveUp,
        AnimKind::MoveDown,
        AnimKind::Restore,
        AnimKind::Custom,
    ];
    pub fn label(self) -> &'static str {
        match self {
            AnimKind::ScaleUp => "Scale up",
            AnimKind::ScaleDown => "Scale down",
            AnimKind::ScaleToFit => "Scale to fit",
            AnimKind::TiltLeft => "Tilt left",
            AnimKind::TiltRight => "Tilt right",
            AnimKind::FadeOut => "Fade out",
            AnimKind::FadeIn => "Fade in",
            AnimKind::MoveLeft => "Move left",
            AnimKind::MoveRight => "Move right",
            AnimKind::MoveUp => "Move up",
            AnimKind::MoveDown => "Move down",
            AnimKind::Restore => "Restore",
            AnimKind::Custom => "Custom",
        }
    }
    pub fn hint(self) -> &'static str {
        match self {
            AnimKind::ScaleUp => "Zoom the clip in to 150 %",
            AnimKind::ScaleDown => "Shrink the clip to two-thirds",
            AnimKind::ScaleToFit => "Fit the clip to the canvas, centred",
            AnimKind::TiltLeft | AnimKind::TiltRight => "Rotate the clip a little",
            AnimKind::FadeOut => "Fade the clip to transparent",
            AnimKind::FadeIn => "Fade the clip back to fully visible",
            AnimKind::MoveLeft | AnimKind::MoveRight | AnimKind::MoveUp | AnimKind::MoveDown => "Slide the clip",
            AnimKind::Restore => "Undo the earlier animations: back to how the clip started",
            AnimKind::Custom => "Keeps things as they are; set the end values yourself",
        }
    }
    /// End state of this animation given the state before it.
    pub fn target(self, prev: AnimState, base: Xform, fit_scale: f32, canvas: (f32, f32)) -> AnimState {
        let mut t = prev;
        match self {
            AnimKind::ScaleUp => t.scale = prev.scale * 1.5,
            AnimKind::ScaleDown => t.scale = prev.scale / 1.5,
            AnimKind::ScaleToFit => {
                t.scale = fit_scale / base.scale.max(0.001);
                t.dx = canvas.0 / 2.0 - base.cx;
                t.dy = canvas.1 / 2.0 - base.cy;
                t.rot = -base.rotation;
            }
            AnimKind::TiltLeft => t.rot = prev.rot - 8.0,
            AnimKind::TiltRight => t.rot = prev.rot + 8.0,
            AnimKind::FadeOut => t.opacity = 0.0,
            AnimKind::FadeIn => t.opacity = 1.0,
            AnimKind::MoveLeft => t.dx = prev.dx - canvas.0 * 0.25,
            AnimKind::MoveRight => t.dx = prev.dx + canvas.0 * 0.25,
            AnimKind::MoveUp => t.dy = prev.dy - canvas.1 * 0.25,
            AnimKind::MoveDown => t.dy = prev.dy + canvas.1 * 0.25,
            AnimKind::Restore => t = AnimState::default(),
            AnimKind::Custom => {}
        }
        t
    }
}

/// An animation arrow on a clip.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Anim {
    pub id: u64,
    pub kind: AnimKind,
    /// Clip-local start, seconds.
    pub start: f64,
    pub duration: f64,
    pub ease: Ease,
    /// State at the end of the arrow.
    pub to: AnimState,
    /// How far along the arrow already was when its clip was cut (0..1):
    /// the arrow continues from there instead of starting over.
    #[serde(default)]
    pub phase: f32,
    /// Older (0.7.4) form of `from` for an arrow cut mid-way: the eased
    /// value it had reached. Read for old projects; cuts now write `from`.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub norm: f32,
    /// For an arrow that was mid-way at a cut: the state it started from
    /// before the cut, so it continues exactly on its original curve
    /// (elastic and bounce wobbles included).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<AnimState>,
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

/// State at clip-local time `lt`: each arrow eases from the state the
/// previous ones left to its own end state.
pub fn anim_state(anims: &[Anim], lt: f64) -> AnimState {
    let mut cur = AnimState::default();
    let mut sorted: Vec<&Anim> = anims.iter().collect();
    sorted.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut running = false;
    for a in sorted {
        if lt < a.start {
            break;
        }
        let u = if a.duration <= 0.0 { 1.0 } else { ((lt - a.start) / a.duration).clamp(0.0, 1.0) as f32 };
        cur = match a.from {
            // (one that begins while another still runs goes on from there)
            Some(from) if !running => AnimState::lerp(from, a.to, a.ease.apply(a.overall(u))),
            _ => AnimState::lerp(cur, a.to, a.progress(u)),
        };
        running |= u < 1.0;
    }
    cur
}

impl Anim {
    /// Overall progress (0..1, including the part before a cut) at local
    /// progress `u` through what's left of the arrow.
    pub fn overall(&self, u: f32) -> f32 {
        let p = self.phase.clamp(0.0, 1.0);
        p + (1.0 - p) * u.clamp(0.0, 1.0)
    }
    /// Blend factor from the state before this arrow to its end state
    /// (arrows without `from`).
    pub fn progress(&self, u: f32) -> f32 {
        let e = self.ease.apply(self.overall(u));
        let n = self.norm;
        if n == 0.0 {
            e
        } else if (1.0 - n).abs() < 1e-6 {
            1.0
        } else {
            (e - n) / (1.0 - n)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrows_chain_and_restore() {
        let mk = |id, start, to| Anim { id, kind: AnimKind::Custom, start, duration: 1.0, ease: Ease::Linear, to, phase: 0.0, norm: 0.0, from: None };
        let up = AnimState { scale: 2.0, ..Default::default() };
        let anims = vec![mk(2, 3.0, AnimState::default()), mk(1, 1.0, up)];
        assert_eq!(anim_state(&anims, 0.5), AnimState::default());
        assert!((anim_state(&anims, 1.5).scale - 1.5).abs() < 1e-5);
        assert!((anim_state(&anims, 2.5).scale - 2.0).abs() < 1e-5);
        assert!((anim_state(&anims, 3.5).scale - 1.5).abs() < 1e-5);
        assert!((anim_state(&anims, 9.0).scale - 1.0).abs() < 1e-5);
    }

    #[test]
    fn trims_keep_arrows_on_the_footage() {
        use crate::model::*;
        let mut p = Project::default();
        let mut c = p.make_clip(ClipContent::Text(TextAnn::default()), 0.0, 10.0);
        let up = AnimState { scale: 2.0, ..Default::default() };
        c.anims = vec![Anim { id: 1, kind: AnimKind::ScaleUp, start: 5.0, duration: 1.0, ease: Ease::Linear, to: up, phase: 0.0, norm: 0.0, from: None }, Anim { id: 2, kind: AnimKind::Restore, start: 8.0, duration: 1.0, ease: Ease::Linear, to: AnimState::default(), phase: 0.0, norm: 0.0, from: None }];
        let before = |lt: f64| anim_state(&c.anims, lt).scale;
        let (s55, s7, s85) = (before(5.5), before(7.0), before(8.5));
        // trim 2 s off the head: the same footage moments keep their state
        let mut t = c.clone();
        t.duration -= 2.0;
        t.cut_head_anims(2.0);
        assert!((anim_state(&t.anims, 3.5).scale - s55).abs() < 1e-5);
        assert!((anim_state(&t.anims, 5.0).scale - s7).abs() < 1e-5);
        assert!((anim_state(&t.anims, 6.5).scale - s85).abs() < 1e-5);
        // a cut in the middle of an arrow keeps its state and the rest of it
        let mut m = c.clone();
        m.cut_head_anims(5.5);
        assert!((anim_state(&m.anims, 0.0).scale - s55).abs() < 1e-5);
        assert!((anim_state(&m.anims, 1.5).scale - s7).abs() < 1e-5);
        // tail trim drops arrows past the end; the one at it keeps its pace
        let mut r = c.clone();
        r.duration = 8.5;
        r.clip_tail_anims();
        assert_eq!(r.anims.len(), 2);
        assert!((r.anims[1].duration - 1.0).abs() < 1e-9);
        assert!((anim_state(&r.anims, 8.4).scale - anim_state(&c.anims, 8.4).scale).abs() < 1e-6);
        r.duration = 6.0;
        r.clip_tail_anims();
        assert_eq!(r.anims.len(), 1);
    }

    #[test]
    fn behaviors_settle() {
        for p in BehaviorPreset::ALL {
            let b = p.behavior();
            // after the entrance, without a During motion, nothing moves
            let mut fx = Fx::default();
            apply_behavior(&mut fx, &b, 2.0, 5.0, (1920.0, 1080.0), (400.0, 100.0), 1);
            if b.during == During::None {
                assert!((fx.scale - 1.0).abs() < 1e-4 && fx.dx.abs() < 1e-3 && fx.dy.abs() < 1e-3 && fx.rot.abs() < 1e-3 && (fx.opacity - 1.0).abs() < 1e-4, "{p:?} not settled");
            }
            // at the very start it is not simply sitting there
            let mut f0 = Fx::default();
            apply_behavior(&mut f0, &b, 0.01, 5.0, (1920.0, 1080.0), (400.0, 100.0), 1);
            let moved = (f0.scale - 1.0).abs() > 0.05 || f0.dx.abs() > 5.0 || f0.dy.abs() > 5.0 || f0.opacity < 0.9 || !f0.reveal.is_empty() || (f0.sy - 1.0).abs() > 0.05 || f0.rot.abs() > 5.0 || !f0.layer.is_empty();
            assert!(moved, "{p:?} has no entrance");
        }
    }
}
