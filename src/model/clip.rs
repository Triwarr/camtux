//! A clip and its animations.

use super::*;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ClipContent {
    Media { media_id: Id },
    Text(TextAnn),
    Shape(ShapeAnn),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: Id,
    /// Position on the timeline, seconds.
    pub start: f64,
    pub duration: f64,
    /// Offset into the source media, seconds.
    pub src_in: f64,
    pub content: ClipContent,
    pub xform: Xform,
    pub opacity: f32,
    pub volume: f32,
    pub fade_in: f32,
    pub fade_out: f32,
    pub trans_in: Option<Transition>,
    pub trans_out: Option<Transition>,
    #[serde(default)]
    pub audio_fx: AudioFx,
    #[serde(default)]
    pub cursor: CursorFx,
    /// Clips with the same number (not 0) belong together: the picture and
    /// the sounds of one recording. They are cut, moved and sped up together.
    #[serde(default, skip_serializing_if = "is_no_link")]
    pub link: u64,
    /// Clips with the same number (not 0) are a group the user made: they are
    /// selected and moved together.
    #[serde(default, skip_serializing_if = "is_no_link")]
    pub group: u64,
    /// Stays put while the picture is zoomed (watermarks, titles).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    /// The place for the next recording, in a project made from a template.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub slot: bool,
    /// Don't play this clip's audio (after "separate audio").
    #[serde(default)]
    pub mute_audio: bool,
    /// Don't draw this clip's picture (the audio half of a separated clip).
    #[serde(default)]
    pub hide_video: bool,
    /// Volume envelope: (time in the SOURCE media, gain 0..=2). Stored in
    /// source time so trimming and splitting never move the points.
    #[serde(default)]
    pub envelope: Vec<(f64, f32)>,
    /// Playback speed (1.0 = normal). Applies to picture and sound.
    #[serde(default = "one")]
    pub speed: f64,
    #[serde(default)]
    pub look: Look,
    /// Animate from `xform` at the clip start to this at the clip end.
    #[serde(default)]
    pub end_xform: Option<Xform>,
    /// The part of the original start→end ease this clip plays, after it
    /// was split or trimmed (0..1 of the original's progress): a piece
    /// stays on the original curve instead of easing in and out by itself.
    #[serde(default = "full_span", skip_serializing_if = "is_full_span")]
    pub move_span: [f32; 2],
    /// In / During / Out motion preset.
    #[serde(default)]
    pub behavior: Option<crate::motion::Behavior>,
    /// Animation arrows (scale up, tilt, restore…).
    #[serde(default)]
    pub anims: Vec<crate::motion::Anim>,
}

pub(super) fn full_span() -> [f32; 2] {
    [0.0, 1.0]
}

pub(super) fn is_full_span(s: &[f32; 2]) -> bool {
    *s == [0.0, 1.0]
}

pub(super) fn is_no_link(v: &u64) -> bool {
    *v == 0
}

pub(super) fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

pub(super) fn one() -> f64 {
    1.0
}

impl Clip {
    /// Is it left alone by zoom-n-pan? Captions always are.
    pub fn stays_put(&self) -> bool {
        self.pinned || matches!(&self.content, ClipContent::Text(t) if t.caption)
    }
    /// The second half of a split title goes on typing where it was.
    pub(super) fn typed_before(&mut self, secs: f64) {
        if let ClipContent::Text(t) = &mut self.content
            && t.typewriter > 0.0
        {
            t.typed += secs as f32;
        }
    }
    /// Envelope gain at source time `t` (1.0 without points).
    pub fn env_gain(&self, t: f64) -> f32 {
        let e = &self.envelope;
        match e.len() {
            0 => 1.0,
            _ if t <= e[0].0 => e[0].1,
            _ if t >= e[e.len() - 1].0 => e[e.len() - 1].1,
            _ => {
                let i = e.partition_point(|p| p.0 <= t);
                let (a, b) = (e[i - 1], e[i]);
                let k = ((t - a.0) / (b.0 - a.0).max(1e-9)) as f32;
                a.1 + (b.1 - a.1) * k
            }
        }
    }
    /// Source-media time shown at timeline time `t`.
    pub fn src_at(&self, t: f64) -> f64 {
        self.src_in + (t - self.start) * self.speed
    }
    /// Length of source media the clip covers.
    pub fn src_len(&self) -> f64 {
        self.duration * self.speed
    }
    /// Position/size at timeline time `t`, including any animation.
    pub fn xform_at(&self, t: f64) -> Xform {
        let base = self.base_xform_at(t);
        if self.anims.is_empty() {
            base
        } else {
            crate::motion::anim_state(&self.anims, t - self.start).apply(base)
        }
    }
    /// Animation-arrow state at timeline time `t`.
    pub fn anim_state(&self, t: f64) -> crate::motion::AnimState {
        crate::motion::anim_state(&self.anims, t - self.start)
    }
    /// Make the clip appear at `want` at time `t`. Edits after an animation
    /// arrow change that arrow's end position (so the move stays animated);
    /// otherwise the clip's own position changes.
    pub fn set_visible_xform(&mut self, t: f64, want: Xform) {
        let lt = t - self.start;
        let base = self.base_xform_at(t);
        let last = self.anims.iter_mut().filter(|a| a.start < lt).max_by(|a, b| a.start.total_cmp(&b.start));
        if let Some(a) = last {
            a.to.scale = want.scale / base.scale.max(0.001);
            a.to.dx = want.cx - base.cx;
            a.to.dy = want.cy - base.cy;
            a.to.rot = want.rotation - base.rotation;
            return;
        }
        *self.xform_mut_at(t) = want;
    }
    /// `cut` seconds were removed from the clip's head (negative: added):
    /// keep every arrow on the same moment of the footage. An arrow already
    /// under way at the cut becomes the clip's starting state.
    pub fn cut_head_anims(&mut self, cut: f64) {
        use crate::motion::{Anim, AnimKind, Ease};
        if self.anims.is_empty() || cut == 0.0 {
            return;
        }
        if cut < 0.0 {
            for a in &mut self.anims {
                a.start -= cut;
            }
            return;
        }
        let at_cut = crate::motion::anim_state(&self.anims, cut);
        let mut sorted = self.anims.clone();
        sorted.sort_by(|a, b| a.start.total_cmp(&b.start));
        // the arrow under way at the cut (arrows apply one after another:
        // the first unfinished one blocks the ones after it)
        let mut active = None;
        for (i, a) in sorted.iter().enumerate() {
            if cut < a.start {
                break;
            }
            let u = if a.duration <= 0.0 { 1.0 } else { ((cut - a.start) / a.duration) as f32 };
            if u < 1.0 {
                active = Some(i);
                break;
            }
        }
        let first_id = self.anims.iter().map(|a| a.id).max().unwrap_or(0);
        let mut out: Vec<Anim> = vec![];
        if !at_cut.is_identity() {
            out.push(Anim { id: first_id.wrapping_add(1) | (1 << 62), kind: AnimKind::Custom, start: 0.0, duration: 0.0, ease: Ease::Linear, to: at_cut, phase: 0.0, norm: 0.0, from: None });
        }
        for (i, a) in sorted.iter().enumerate() {
            let before_active = match active {
                Some(ai) => i < ai,
                None => a.start < cut,
            };
            if before_active {
                continue; // finished before the cut: baked into the state
            }
            let mut n = *a;
            if a.start >= cut {
                n.start = a.start - cut;
            } else {
                // crosses the cut: continue from how far along it was
                let u = if a.duration <= 0.0 { 1.0 } else { ((cut - a.start) / a.duration).clamp(0.0, 1.0) as f32 };
                let k = a.overall(u);
                n.start = 0.0;
                n.duration = (a.start + a.duration - cut).max(0.0);
                n.phase = k;
                if Some(i) == active && n.from.is_none() {
                    // remember where it started, so it keeps its exact
                    // curve (no division by what's left of the ease)
                    n.from = Some(start_state(&sorted, i));
                    n.norm = 0.0;
                }
            }
            out.push(n);
        }
        self.anims = out;
    }
    /// Make this clip's start→end animation the piece `[a, b]` (clip-local
    /// seconds) of `whole`'s: it goes from where `whole` was at `a` to where
    /// it was at `b`, along `whole`'s curve (so the motion neither stalls
    /// nor jumps at a cut). Outside `whole` (a trim that extends it) the
    /// animation stretches as before.
    pub fn set_piece_of(&mut self, whole: &Clip, a: f64, b: f64) {
        self.xform = whole.xform;
        self.end_xform = whole.end_xform;
        self.move_span = whole.move_span;
        if whole.end_xform.is_none() {
            return;
        }
        let d = whole.duration.max(1e-9);
        let (pa, pb) = ((a / d).clamp(0.0, 1.0) as f32, (b / d).clamp(0.0, 1.0) as f32);
        if pa <= 0.0 && pb >= 1.0 {
            return;
        }
        self.xform = whole.base_xform_at(whole.start + a.clamp(0.0, d));
        self.end_xform = Some(whole.base_xform_at(whole.start + b.clamp(0.0, d)));
        let [s0, s1] = whole.move_span;
        self.move_span = [s0 + (s1 - s0) * pa, s0 + (s1 - s0) * pb];
    }
    /// Drop arrows that start past the clip's end. One that runs over the
    /// end keeps its timing and is simply cut off there, like the footage
    /// (squeezing it into what's left would speed it up at every cut).
    pub fn clip_tail_anims(&mut self) {
        let d = self.duration;
        self.anims.retain(|a| a.start < d);
    }
    /// Position before animation arrows (includes the start→end animation).
    pub fn base_xform_at(&self, t: f64) -> Xform {
        match self.end_xform {
            None => self.xform,
            Some(e) => {
                let p = ((t - self.start) / self.duration.max(1e-6)).clamp(0.0, 1.0);
                let ease = |p: f64| p * p * (3.0 - 2.0 * p);
                let [s0, s1] = self.move_span.map(|v| (v as f64).clamp(0.0, 1.0));
                let (e0, e1) = (ease(s0), ease(s1));
                // the piece [s0, s1] of the original curve, from xform to end
                let k = if e1 - e0 > 1e-9 { (ease(s0 + (s1 - s0) * p) - e0) / (e1 - e0) } else { p };
                let k = k as f32;
                let a = self.xform;
                Xform {
                    cx: a.cx + (e.cx - a.cx) * k,
                    cy: a.cy + (e.cy - a.cy) * k,
                    scale: a.scale + (e.scale - a.scale) * k,
                    rotation: a.rotation + (e.rotation - a.rotation) * k,
                }
            }
        }
    }
    /// With animation on, edits at the playhead go to the end keyframe when
    /// the playhead is in the second half of the clip.
    pub fn edits_end(&self, t: f64) -> bool {
        self.end_xform.is_some() && t >= self.start + self.duration / 2.0
    }
    pub fn xform_mut_at(&mut self, t: f64) -> &mut Xform {
        if self.edits_end(t) {
            self.end_xform.as_mut().unwrap()
        } else {
            &mut self.xform
        }
    }
    pub fn sort_envelope(&mut self) {
        self.envelope.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.envelope.dedup_by(|b, a| {
            // (two on one spot: the newer one counts)
            let same = (a.0 - b.0).abs() < 1e-6;
            if same {
                a.1 = b.1;
            }
            same
        });
    }
    pub fn end(&self) -> f64 {
        self.start + self.duration
    }
    pub fn active_at(&self, t: f64) -> bool {
        // (a cut may be a rounding error beside the picture that is shown)
        let t = t + 1e-6;
        t >= self.start && t < self.end()
    }
    pub fn media_id(&self) -> Option<Id> {
        match self.content {
            ClipContent::Media { media_id } => Some(media_id),
            _ => None,
        }
    }
    pub fn set_media_id(&mut self, id: Id) {
        if let ClipContent::Media { media_id } = &mut self.content {
            *media_id = id;
        }
    }
    pub fn label(&self, project: &Project) -> String {
        match &self.content {
            ClipContent::Media { media_id } => project
                .media(*media_id)
                .map(|m| m.name())
                .unwrap_or_else(|| "missing media".into()),
            ClipContent::Text(t) if t.keycaps => format!("⌨  {}", t.text),
            ClipContent::Text(t) => format!("T  {}", t.text.lines().next().unwrap_or("")),
            ClipContent::Shape(s) => s.kind.label().to_string(),
        }
    }
}
