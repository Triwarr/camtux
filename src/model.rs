//! Project data model: media bin, tracks, clips, annotations, effects.
//! Everything here is plain data (serde) so projects save as JSON and
//! undo/redo is a simple snapshot stack.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub type Id = u64;

pub const PROJECT_EXT: &str = "camtux";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaKind {
    Video,
    Audio,
    Image,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MediaItem {
    pub id: Id,
    pub path: PathBuf,
    pub kind: MediaKind,
    /// Seconds. Images get a nominal duration.
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub has_audio: bool,
    /// Optional cursor log recorded alongside a screen recording (X11).
    #[serde(default)]
    pub cursor_log: Option<PathBuf>,
}

impl MediaItem {
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "media".into())
    }
    pub fn has_video(&self) -> bool {
        matches!(self.kind, MediaKind::Video | MediaKind::Image)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Xform {
    /// Centre of the item on the canvas, in project pixels.
    pub cx: f32,
    pub cy: f32,
    pub scale: f32,
    pub rotation: f32, // degrees
}

impl Default for Xform {
    fn default() -> Self {
        Self { cx: 960.0, cy: 540.0, scale: 1.0, rotation: 0.0 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransitionKind {
    Fade,
    SlideLeft,
    SlideRight,
    SlideUp,
    SlideDown,
    Zoom,
    Pop,
}

impl TransitionKind {
    pub const ALL: [TransitionKind; 7] = [
        TransitionKind::Fade,
        TransitionKind::SlideLeft,
        TransitionKind::SlideRight,
        TransitionKind::SlideUp,
        TransitionKind::SlideDown,
        TransitionKind::Zoom,
        TransitionKind::Pop,
    ];
    pub fn label(self) -> &'static str {
        match self {
            TransitionKind::Fade => "Fade",
            TransitionKind::SlideLeft => "Slide left",
            TransitionKind::SlideRight => "Slide right",
            TransitionKind::SlideUp => "Slide up",
            TransitionKind::SlideDown => "Slide down",
            TransitionKind::Zoom => "Zoom",
            TransitionKind::Pop => "Pop",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    pub kind: TransitionKind,
    pub duration: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShapeKind {
    Arrow,
    Rectangle,
    Ellipse,
    Line,
    Highlight,
    Blur,
    Spotlight,
}

impl ShapeKind {
    pub fn label(self) -> &'static str {
        match self {
            ShapeKind::Arrow => "Arrow",
            ShapeKind::Rectangle => "Rectangle",
            ShapeKind::Ellipse => "Ellipse",
            ShapeKind::Line => "Line",
            ShapeKind::Highlight => "Highlight",
            ShapeKind::Blur => "Blur region",
            ShapeKind::Spotlight => "Spotlight",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TextAnn {
    pub text: String,
    pub family: String,
    pub size: f32,
    pub color: [u8; 4],
    pub background: [u8; 4],
    pub padding: f32,
    pub corner: f32,
    /// Typewriter reveal time in seconds (0 = off).
    #[serde(default)]
    pub typewriter: f32,
    /// Marks the text as a caption (exported to .srt).
    #[serde(default)]
    pub caption: bool,
}

impl Default for TextAnn {
    fn default() -> Self {
        Self {
            text: "Your text".into(),
            family: "sans-serif:bold".into(),
            size: 64.0,
            color: [255, 255, 255, 255],
            background: [20, 24, 34, 200],
            padding: 18.0,
            corner: 12.0,
            typewriter: 0.0,
            caption: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShapeAnn {
    pub kind: ShapeKind,
    pub w: f32,
    pub h: f32,
    pub stroke: [u8; 4],
    pub fill: [u8; 4],
    pub stroke_width: f32,
    /// Blur radius for Blur, darkness (0-255) for Spotlight.
    pub amount: f32,
}

impl ShapeAnn {
    pub fn new(kind: ShapeKind) -> Self {
        let (w, h, stroke, fill, sw, amount) = match kind {
            ShapeKind::Arrow => (360.0, 60.0, [255, 70, 60, 255], [0, 0, 0, 0], 12.0, 0.0),
            ShapeKind::Line => (360.0, 20.0, [255, 70, 60, 255], [0, 0, 0, 0], 8.0, 0.0),
            ShapeKind::Rectangle => (420.0, 240.0, [255, 70, 60, 255], [0, 0, 0, 0], 8.0, 0.0),
            ShapeKind::Ellipse => (360.0, 240.0, [255, 70, 60, 255], [0, 0, 0, 0], 8.0, 0.0),
            ShapeKind::Highlight => (480.0, 90.0, [0, 0, 0, 0], [255, 235, 60, 110], 0.0, 0.0),
            ShapeKind::Blur => (480.0, 270.0, [0, 0, 0, 0], [0, 0, 0, 0], 0.0, 18.0),
            ShapeKind::Spotlight => (480.0, 270.0, [0, 0, 0, 0], [0, 0, 0, 0], 0.0, 170.0),
        };
        Self { kind, w, h, stroke, fill, stroke_width: sw, amount }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ClipContent {
    Media { media_id: Id },
    Text(TextAnn),
    Shape(ShapeAnn),
}

#[derive(Clone, Copy, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioFx {
    pub noise_reduction: bool,
    pub leveling: bool,
    pub compressor: bool,
    pub mono: bool,
    /// Low/high shelf gain in dB (0 = off).
    pub bass: f32,
    pub treble: f32,
}


/// Visual styling of a media clip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub brightness: f32, // -1..1
    pub contrast: f32,   // 0..3, 1 = unchanged
    pub saturation: f32, // 0..3, 1 = unchanged
    /// Crop in source pixels: left, top, right, bottom.
    pub crop: [f32; 4],
    pub corner: f32,
    pub border: f32,
    pub border_color: [u8; 4],
    /// Drop shadow softness in canvas pixels (0 = none).
    pub shadow: f32,
    pub shadow_opacity: f32,
    /// Remove a colour (green screen).
    pub chroma: bool,
    pub chroma_color: [u8; 3],
    pub chroma_tolerance: f32,
    /// -1 (cool/blue) .. 1 (warm/orange).
    pub temperature: f32,
    /// 0..1 darkening towards the edges.
    pub vignette: f32,
    /// Fill the rest of the canvas with a blurred, enlarged copy (vertical video).
    pub blur_fill: bool,
    /// Colour wheels (per R, G, B): lift raises shadows, gamma bends
    /// midtones, gain scales highlights.
    pub lift: [f32; 3],
    pub gamma: [f32; 3],
    pub gain: [f32; 3],
    /// A .cube 3D LUT applied after the other adjustments.
    pub lut: Option<PathBuf>,
    pub lut_mix: f32,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            crop: [0.0; 4],
            corner: 0.0,
            border: 0.0,
            border_color: [255, 255, 255, 255],
            shadow: 0.0,
            shadow_opacity: 0.6,
            chroma: false,
            chroma_color: [0, 255, 0],
            chroma_tolerance: 0.35,
            temperature: 0.0,
            vignette: 0.0,
            blur_fill: false,
            lift: [0.0; 3],
            gamma: [1.0; 3],
            gain: [1.0; 3],
            lut: None,
            lut_mix: 1.0,
        }
    }
}

impl Look {
    pub fn adjusts_pixels(&self) -> bool {
        self.brightness.abs() > 0.001
            || (self.contrast - 1.0).abs() > 0.001
            || (self.saturation - 1.0).abs() > 0.001
            || self.temperature.abs() > 0.001
            || self.chroma
            || self.lut.is_some()
            || self.lift.iter().any(|v| v.abs() > 0.001)
            || self.gamma.iter().any(|v| (v - 1.0).abs() > 0.001)
            || self.gain.iter().any(|v| (v - 1.0).abs() > 0.001)
    }
    pub fn needs_mask(&self) -> bool {
        self.crop.iter().any(|v| *v > 0.0) || self.corner > 0.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CursorFx {
    pub highlight: bool,
    pub color: [u8; 4],
    pub radius: f32,
}

impl Default for CursorFx {
    fn default() -> Self {
        Self { highlight: false, color: [255, 220, 40, 110], radius: 34.0 }
    }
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
}

fn one() -> f64 {
    1.0
}

impl Clip {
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
        match self.end_xform {
            None => self.xform,
            Some(e) => {
                let p = (((t - self.start) / self.duration.max(1e-6)) as f32).clamp(0.0, 1.0);
                let k = p * p * (3.0 - 2.0 * p);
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
    }
    pub fn end(&self) -> f64 {
        self.start + self.duration
    }
    pub fn active_at(&self, t: f64) -> bool {
        t >= self.start && t < self.end()
    }
    pub fn media_id(&self) -> Option<Id> {
        match self.content {
            ClipContent::Media { media_id } => Some(media_id),
            _ => None,
        }
    }
    pub fn label(&self, project: &Project) -> String {
        match &self.content {
            ClipContent::Media { media_id } => project
                .media(*media_id)
                .map(|m| m.name())
                .unwrap_or_else(|| "missing media".into()),
            ClipContent::Text(t) => format!("T  {}", t.text.lines().next().unwrap_or("")),
            ClipContent::Shape(s) => s.kind.label().to_string(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: Id,
    pub name: String,
    pub muted: bool,
    pub hidden: bool,
    pub locked: bool,
    pub clips: Vec<Clip>,
}

impl Track {
    pub fn fits(&self, start: f64, dur: f64, ignore: Option<Id>) -> bool {
        let end = start + dur;
        self.clips
            .iter()
            .filter(|c| Some(c.id) != ignore)
            .all(|c| end <= c.start + 1e-6 || start >= c.end() - 1e-6)
    }
    pub fn sort(&mut self) {
        self.clips.sort_by(|a, b| a.start.total_cmp(&b.start));
    }
}

/// Zoom-n-pan keyframe: from `time`, over `ramp` seconds, move the view to
/// show the canvas at `scale`x centred on (cx, cy).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ZoomKey {
    pub id: Id,
    pub time: f64,
    pub ramp: f32,
    pub scale: f32,
    pub cx: f32,
    pub cy: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub version: u32,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub background: [u8; 4],
    pub media: Vec<MediaItem>,
    /// Index 0 is the bottom layer; the UI shows the last track on top.
    pub tracks: Vec<Track>,
    pub zooms: Vec<ZoomKey>,
    pub next_id: Id,
    #[serde(default)]
    pub markers: Vec<Marker>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub id: Id,
    pub time: f64,
    pub name: String,
}

impl Default for Project {
    fn default() -> Self {
        let mut p = Project {
            version: 1,
            width: 1920,
            height: 1080,
            fps: 30,
            background: [0, 0, 0, 255],
            media: vec![],
            tracks: vec![],
            zooms: vec![],
            next_id: 1,
            markers: vec![],
        };
        p.add_track();
        p.add_track();
        p
    }
}

impl Project {
    pub fn new_id(&mut self) -> Id {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn add_track(&mut self) -> usize {
        let id = self.new_id();
        let n = self.tracks.len() + 1;
        self.tracks.push(Track {
            id,
            name: format!("Track {n}"),
            muted: false,
            hidden: false,
            locked: false,
            clips: vec![],
        });
        self.tracks.len() - 1
    }

    pub fn media(&self, id: Id) -> Option<&MediaItem> {
        self.media.iter().find(|m| m.id == id)
    }

    pub fn duration(&self) -> f64 {
        self.tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .map(|c| c.end())
            .fold(0.0, f64::max)
    }

    pub fn find_clip(&self, id: Id) -> Option<(usize, usize)> {
        for (ti, t) in self.tracks.iter().enumerate() {
            if let Some(ci) = t.clips.iter().position(|c| c.id == id) {
                return Some((ti, ci));
            }
        }
        None
    }

    pub fn clip(&self, id: Id) -> Option<&Clip> {
        self.find_clip(id).map(|(t, c)| &self.tracks[t].clips[c])
    }

    pub fn clip_mut(&mut self, id: Id) -> Option<&mut Clip> {
        self.find_clip(id).map(|(t, c)| &mut self.tracks[t].clips[c])
    }

    /// Default placement for media: scale to fit the canvas, centred.
    pub fn fit_xform(&self, w: u32, h: u32) -> Xform {
        let s = if w == 0 || h == 0 {
            1.0
        } else {
            (self.width as f32 / w as f32).min(self.height as f32 / h as f32)
        };
        Xform { cx: self.width as f32 / 2.0, cy: self.height as f32 / 2.0, scale: s, rotation: 0.0 }
    }

    pub fn make_clip(&mut self, content: ClipContent, start: f64, duration: f64) -> Clip {
        let id = self.new_id();
        let xform = match &content {
            ClipContent::Media { media_id } => self
                .media(*media_id)
                .map(|m| self.fit_xform(m.width, m.height))
                .unwrap_or_default(),
            _ => Xform {
                cx: self.width as f32 / 2.0,
                cy: self.height as f32 / 2.0,
                scale: 1.0,
                rotation: 0.0,
            },
        };
        Clip {
            id,
            start,
            duration,
            src_in: 0.0,
            content,
            xform,
            opacity: 1.0,
            volume: 1.0,
            fade_in: 0.0,
            fade_out: 0.0,
            trans_in: None,
            trans_out: None,
            audio_fx: AudioFx::default(),
            cursor: CursorFx::default(),
            mute_audio: false,
            hide_video: false,
            envelope: vec![],
            speed: 1.0,
            look: Look::default(),
            end_xform: None,
        }
    }

    /// Put a clip on the given track at `start`, or the first track (from
    /// `track` upwards, creating one if needed) where it fits.
    pub fn place_clip(&mut self, mut clip: Clip, track: usize) -> usize {
        let mut ti = track.min(self.tracks.len().saturating_sub(1));
        loop {
            if ti >= self.tracks.len() {
                self.add_track();
            }
            let t = &self.tracks[ti];
            if !t.locked && t.fits(clip.start, clip.duration, None) {
                break;
            }
            ti += 1;
        }
        clip.start = clip.start.max(0.0);
        self.tracks[ti].clips.push(clip);
        self.tracks[ti].sort();
        ti
    }

    /// Split the clip at timeline time `t`. Returns the id of the new right half.
    pub fn split_clip(&mut self, id: Id, t: f64) -> Option<Id> {
        let (ti, ci) = self.find_clip(id)?;
        let c = self.tracks[ti].clips[ci].clone();
        if t <= c.start + 0.01 || t >= c.end() - 0.01 {
            return None;
        }
        let new_id = self.new_id();
        let left_dur = t - c.start;
        let mut right = c.clone();
        right.id = new_id;
        right.start = t;
        right.duration = c.duration - left_dur;
        right.src_in = c.src_in + left_dur * c.speed;
        right.trans_in = None;
        right.fade_in = 0.0;
        let left = &mut self.tracks[ti].clips[ci];
        left.duration = left_dur;
        left.trans_out = None;
        left.fade_out = 0.0;
        self.tracks[ti].clips.push(right);
        self.tracks[ti].sort();
        Some(new_id)
    }

    pub fn remove_clip(&mut self, id: Id) -> Option<Clip> {
        let (ti, ci) = self.find_clip(id)?;
        Some(self.tracks[ti].clips.remove(ci))
    }

    /// Remove the time range [a, b) from every unlocked track. With `ripple`,
    /// everything after `b` moves left to close the gap.
    pub fn cut_range(&mut self, a: f64, b: f64, ripple: bool) {
        if b <= a {
            return;
        }
        let gap = b - a;
        for ti in 0..self.tracks.len() {
            if self.tracks[ti].locked {
                continue;
            }
            let clips = std::mem::take(&mut self.tracks[ti].clips);
            let mut out = Vec::with_capacity(clips.len() + 1);
            for c in clips {
                let (cs, ce) = (c.start, c.end());
                if ce <= a || cs >= b {
                    let mut c = c;
                    if ripple && cs >= b {
                        c.start -= gap;
                    }
                    out.push(c);
                } else if cs >= a && ce <= b {
                    // fully inside: drop
                } else if cs < a && ce > b {
                    // spans the range: keep both sides
                    let mut left = c.clone();
                    left.duration = a - cs;
                    left.trans_out = None;
                    left.fade_out = 0.0;
                    let mut right = c;
                    let cut = b - cs;
                    right.src_in += cut * right.speed;
                    right.duration -= cut;
                    right.start = if ripple { a } else { b };
                    right.trans_in = None;
                    right.fade_in = 0.0;
                    out.push(left);
                    out.push(right);
                } else if cs < a {
                    // overlaps the start of the range: trim tail
                    let mut c = c;
                    c.duration = a - cs;
                    c.trans_out = None;
                    out.push(c);
                } else {
                    // overlaps the end of the range: trim head
                    let mut c = c;
                    let cut = b - cs;
                    c.src_in += cut * c.speed;
                    c.duration -= cut;
                    c.start = if ripple { a } else { b };
                    c.trans_in = None;
                    out.push(c);
                }
            }
            self.tracks[ti].clips = out;
        }
        // fresh ids for duplicated halves
        for ti in 0..self.tracks.len() {
            let mut seen = std::collections::HashSet::new();
            for ci in 0..self.tracks[ti].clips.len() {
                let id = self.tracks[ti].clips[ci].id;
                if !seen.insert(id) {
                    let nid = self.new_id();
                    self.tracks[ti].clips[ci].id = nid;
                }
            }
            self.tracks[ti].sort();
        }
        if ripple {
            self.markers.retain(|m| m.time < a || m.time >= b);
            for m in &mut self.markers {
                if m.time >= b {
                    m.time -= gap;
                }
            }
            for z in &mut self.zooms {
                if z.time >= b {
                    z.time -= gap;
                } else if z.time >= a {
                    z.time = a;
                }
            }
        }
    }

    /// Push everything at or after `t` later by `dur` (unlocked tracks).
    pub fn insert_gap(&mut self, t: f64, dur: f64) {
        for tr in self.tracks.iter_mut().filter(|tr| !tr.locked) {
            for c in tr.clips.iter_mut().filter(|c| c.start >= t - 1e-6) {
                c.start += dur;
            }
        }
        for z in &mut self.zooms {
            if z.time >= t {
                z.time += dur;
            }
        }
        for m in &mut self.markers {
            if m.time >= t {
                m.time += dur;
            }
        }
    }

    /// Remove a clip and pull later clips on its track left to close the gap.
    pub fn ripple_delete(&mut self, id: Id) {
        let Some((ti, ci)) = self.find_clip(id) else { return };
        let c = self.tracks[ti].clips.remove(ci);
        for o in self.tracks[ti].clips.iter_mut().filter(|o| o.start >= c.end() - 1e-6) {
            o.start -= c.duration;
        }
    }

    /// Silence the audio in [a, b) on unlocked tracks: sound-bearing clips are
    /// split at the range edges and the middle pieces muted. Video is kept.
    pub fn silence_range(&mut self, a: f64, b: f64) {
        if b <= a {
            return;
        }
        let ids: Vec<Id> = self
            .tracks
            .iter()
            .filter(|t| !t.locked)
            .flat_map(|t| t.clips.iter())
            .filter(|c| c.start < b && c.end() > a)
            .filter(|c| c.media_id().and_then(|m| self.media(m)).map(|m| m.has_audio).unwrap_or(false))
            .map(|c| c.id)
            .collect();
        for id in ids {
            let mut mid = id;
            if let Some(r) = self.split_clip(id, a) {
                mid = r;
            }
            self.split_clip(mid, b);
            if let Some(c) = self.clip_mut(mid) {
                c.mute_audio = true;
            }
        }
    }

    /// Zoom state (scale, cx, cy) at time t.
    pub fn zoom_at(&self, t: f64) -> (f32, f32, f32) {
        let mut keys: Vec<&ZoomKey> = self.zooms.iter().collect();
        keys.sort_by(|a, b| a.time.total_cmp(&b.time));
        let mut cur = (1.0f32, self.width as f32 / 2.0, self.height as f32 / 2.0);
        for k in keys {
            if t < k.time {
                break;
            }
            let target = (k.scale.max(1.0), k.cx, k.cy);
            let p = if k.ramp <= 0.0 { 1.0 } else { ((t - k.time) as f32 / k.ramp).clamp(0.0, 1.0) };
            let e = p * p * (3.0 - 2.0 * p); // smoothstep
            cur = (
                cur.0 + (target.0 - cur.0) * e,
                cur.1 + (target.1 - cur.1) * e,
                cur.2 + (target.2 - cur.2) * e,
            );
        }
        cur
    }

    pub fn save(&self, path: &std::path::Path) -> anyhow::Result<()> {
        let s = serde_json::to_string_pretty(self)?;
        std::fs::write(path, s)?;
        Ok(())
    }

    pub fn load(path: &std::path::Path) -> anyhow::Result<Project> {
        let s = std::fs::read_to_string(path)?;
        Ok(serde_json::from_str(&s)?)
    }
}

/// Snapshot-based undo history.
#[derive(Default)]
pub struct History {
    undo: Vec<Project>,
    redo: Vec<Project>,
}

impl History {
    pub fn push(&mut self, before: Project) {
        if self.undo.last() == Some(&before) {
            return;
        }
        self.undo.push(before);
        if self.undo.len() > 200 {
            self.undo.remove(0);
        }
        self.redo.clear();
    }
    pub fn undo(&mut self, current: &mut Project) -> bool {
        if let Some(p) = self.undo.pop() {
            self.redo.push(std::mem::replace(current, p));
            true
        } else {
            false
        }
    }
    pub fn redo(&mut self, current: &mut Project) -> bool {
        if let Some(p) = self.redo.pop() {
            self.undo.push(std::mem::replace(current, p));
            true
        } else {
            false
        }
    }
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proj_with_clip(dur: f64) -> (Project, Id) {
        let mut p = Project::default();
        p.media.push(MediaItem {
            id: 999,
            path: "a.mp3".into(),
            kind: MediaKind::Audio,
            duration: dur,
            width: 0,
            height: 0,
            has_audio: true,
            cursor_log: None,
        });
        let c = p.make_clip(ClipContent::Media { media_id: 999 }, 0.0, dur);
        let id = c.id;
        p.place_clip(c, 0);
        (p, id)
    }

    #[test]
    fn split_and_cut() {
        let (mut p, id) = proj_with_clip(10.0);
        let r = p.split_clip(id, 4.0).unwrap();
        assert_eq!(p.clip(id).unwrap().duration, 4.0);
        assert_eq!(p.clip(r).unwrap().src_in, 4.0);
        let (mut p, _) = proj_with_clip(10.0);
        p.cut_range(2.0, 5.0, true);
        let clips = &p.tracks[0].clips;
        assert_eq!(clips.len(), 2);
        assert_eq!(clips[1].start, 2.0);
        assert_eq!(clips[1].src_in, 5.0);
        assert!((p.duration() - 7.0).abs() < 1e-9);
        assert_ne!(clips[0].id, clips[1].id);
    }

    #[test]
    fn envelope_and_silence() {
        let (mut p, id) = proj_with_clip(10.0);
        let c = p.clip_mut(id).unwrap();
        c.envelope = vec![(2.0, 1.0), (4.0, 0.0)];
        assert_eq!(c.env_gain(1.0), 1.0);
        assert!((c.env_gain(3.0) - 0.5).abs() < 1e-6);
        assert_eq!(c.env_gain(9.0), 0.0);
        p.silence_range(3.0, 5.0);
        let clips = &p.tracks[0].clips;
        assert_eq!(clips.len(), 3);
        assert!(!clips[0].mute_audio && clips[1].mute_audio && !clips[2].mute_audio);
        assert_eq!(clips[1].start, 3.0);
        assert_eq!(clips[2].src_in, 5.0);
    }
}
