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
    /// The cursor is not in the video: CamTux draws it from the log.
    #[serde(default)]
    pub cursor_layer: bool,
}

impl MediaItem {
    pub fn name(&self) -> String {
        // a recording's files are all called the same: say when it was
        // ("recording-2026-12-22_14-05-31/screen.mp4")
        if let Some(s) = crate::record::Source::of(&self.path)
            && let Some(d) = self.path.parent().and_then(|d| d.file_name()).and_then(|d| d.to_str()).and_then(|d| d.strip_prefix("recording-"))
            && let (Some(date), Some(time)) = (d.get(5..10), d.get(11..16))
            && d.as_bytes().get(10) == Some(&b'_')
        {
            return format!("{} {date} {}", s.label(), time.replace('-', ":"));
        }
        let name = self.path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "media".into());
        // ("Frozen screen 1766400000123-1.png": the number only keeps the
        // files apart)
        if let Some(f) = name.strip_suffix(".png").filter(|f| f.starts_with("Frozen "))
            && let Some((f, n)) = f.rsplit_once(' ')
            && n.len() >= 13
            && n.bytes().all(|b| b.is_ascii_digit() || b == b'-')
        {
            return f.to_string();
        }
        name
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TransitionCat {
    Fade,
    Slide,
    Zoom,
    Flip,
    Wipe,
    Shape,
    Pattern,
    Stylized,
}

impl TransitionCat {
    pub const ALL: [TransitionCat; 8] = [
        TransitionCat::Fade,
        TransitionCat::Slide,
        TransitionCat::Zoom,
        TransitionCat::Flip,
        TransitionCat::Wipe,
        TransitionCat::Shape,
        TransitionCat::Pattern,
        TransitionCat::Stylized,
    ];
    pub fn label(self) -> &'static str {
        match self {
            TransitionCat::Fade => "Fade & dip",
            TransitionCat::Slide => "Slide & whip",
            TransitionCat::Zoom => "Zoom & spin",
            TransitionCat::Flip => "3D & flip",
            TransitionCat::Wipe => "Wipes",
            TransitionCat::Shape => "Shapes",
            TransitionCat::Pattern => "Patterns",
            TransitionCat::Stylized => "Stylized",
        }
    }
}

macro_rules! transitions {
    ($($v:ident => $label:expr, $cat:ident;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum TransitionKind { $($v),* }
        impl TransitionKind {
            pub const ALL: &'static [TransitionKind] = &[$(TransitionKind::$v),*];
            pub fn label(self) -> &'static str {
                match self { $(TransitionKind::$v => $label),* }
            }
            pub fn category(self) -> TransitionCat {
                match self { $(TransitionKind::$v => TransitionCat::$cat),* }
            }
        }
    };
}

transitions! {
    Fade => "Fade", Fade;
    FadeBlack => "Fade through black", Fade;
    FadeWhite => "Fade through white", Fade;
    Flash => "Flash", Fade;
    BlurFade => "Blur dissolve", Fade;
    Ghost => "Ghost", Fade;
    Burn => "Light burn", Fade;
    SlideLeft => "Slide left", Slide;
    SlideRight => "Slide right", Slide;
    SlideUp => "Slide up", Slide;
    SlideDown => "Slide down", Slide;
    WhipLeft => "Whip pan left", Slide;
    WhipRight => "Whip pan right", Slide;
    WhipUp => "Whip pan up", Slide;
    WhipDown => "Whip pan down", Slide;
    Drop => "Drop in", Slide;
    Rise => "Rise up", Slide;
    Swap => "Swap", Slide;
    CardSwipe => "Card swipe", Slide;
    Elastic => "Elastic slide", Slide;
    Zoom => "Zoom in", Zoom;
    ZoomOut => "Zoom out", Zoom;
    Pop => "Pop", Zoom;
    ZoomBlur => "Zoom blur", Zoom;
    Spin => "Spin", Zoom;
    Twirl => "Twirl", Zoom;
    ZoomSpin => "Zoom spin", Zoom;
    Spiral => "Spiral", Zoom;
    Roll => "Roll in", Zoom;
    Bounce => "Bounce", Zoom;
    Stretch => "Stretch", Zoom;
    Squeeze => "Squeeze", Zoom;
    Tv => "TV switch", Zoom;
    FlipH => "Flip horizontal", Flip;
    FlipV => "Flip vertical", Flip;
    CardFlip => "Card flip", Flip;
    CubeLeft => "Cube left", Flip;
    CubeRight => "Cube right", Flip;
    CubeUp => "Cube up", Flip;
    CubeDown => "Cube down", Flip;
    Door => "Door", Flip;
    Swing => "Swing", Flip;
    Fold => "Fold up", Flip;
    WipeRight => "Wipe right", Wipe;
    WipeLeft => "Wipe left", Wipe;
    WipeDown => "Wipe down", Wipe;
    WipeUp => "Wipe up", Wipe;
    WipeDiagonal => "Diagonal wipe", Wipe;
    WipeDiagonal2 => "Diagonal wipe (reverse)", Wipe;
    SoftWipeRight => "Gradient wipe right", Wipe;
    SoftWipeLeft => "Gradient wipe left", Wipe;
    SoftWipeDown => "Gradient wipe down", Wipe;
    SoftWipeUp => "Gradient wipe up", Wipe;
    BarnH => "Barn doors", Wipe;
    BarnV => "Barn doors (horizontal)", Wipe;
    Clock => "Clock wipe", Wipe;
    Fan => "Fan", Wipe;
    CircleIris => "Circle grow", Shape;
    CircleClose => "Circle close", Shape;
    BoxIris => "Box", Shape;
    DiamondIris => "Diamond", Shape;
    StarIris => "Star", Shape;
    HeartIris => "Heart", Shape;
    CrossIris => "Plus", Shape;
    TriangleIris => "Triangle", Shape;
    CircleSides => "Circle sides", Shape;
    DiamondSpin => "Diamond spin", Shape;
    BlindsH => "Blinds", Pattern;
    BlindsV => "Blinds (vertical)", Pattern;
    Checker => "Checkerboard", Pattern;
    Stripes => "Diagonal stripes", Pattern;
    Dissolve => "Pixel dissolve", Pattern;
    HexBlocks => "Hex blocks", Pattern;
    Diamonds => "Diamonds", Pattern;
    Dots => "Dots", Pattern;
    Zipper => "Zipper", Pattern;
    Mosaic => "Mosaic", Pattern;
    Rain => "Rain", Pattern;
    Glitch => "Glitch", Stylized;
    RgbSplit => "RGB split", Stylized;
    Pixelate => "Pixelate", Stylized;
    PixelStorm => "Pixel storm", Stylized;
    Snapshot => "Snapshot", Stylized;
    Shake => "Shake", Stylized;
    Strobe => "Strobe", Stylized;
    Static => "Static noise", Stylized;
    Vhs => "VHS", Stylized;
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
    /// An emoji from the emoji pack (see `ShapeAnn::emoji`).
    Emoji,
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
            ShapeKind::Emoji => "Emoji",
        }
    }
}

/// The shape behind a text callout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum BoxStyle {
    /// Rounded rectangle (the original look).
    #[default]
    Box,
    Pill,
    Speech,
    Thought,
    Burst,
    Banner,
    ArrowTag,
    Ribbon,
    Oval,
    Sticky,
}

impl BoxStyle {
    pub const ALL: [BoxStyle; 10] = [
        BoxStyle::Box,
        BoxStyle::Pill,
        BoxStyle::Speech,
        BoxStyle::Thought,
        BoxStyle::Burst,
        BoxStyle::Banner,
        BoxStyle::ArrowTag,
        BoxStyle::Ribbon,
        BoxStyle::Oval,
        BoxStyle::Sticky,
    ];
    pub fn label(self) -> &'static str {
        match self {
            BoxStyle::Box => "Box",
            BoxStyle::Pill => "Pill",
            BoxStyle::Speech => "Speech bubble",
            BoxStyle::Thought => "Thought cloud",
            BoxStyle::Burst => "Burst",
            BoxStyle::Banner => "Banner",
            BoxStyle::ArrowTag => "Arrow tag",
            BoxStyle::Ribbon => "Ribbon",
            BoxStyle::Oval => "Oval",
            BoxStyle::Sticky => "Sticky note",
        }
    }
    /// Has a tail that points somewhere.
    pub fn has_tail(self) -> bool {
        matches!(self, BoxStyle::Speech | BoxStyle::Thought)
    }
}

fn d_tail() -> (f32, f32) {
    (-0.25, 1.1)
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
    /// Lines longer than this (canvas units) are broken; 0 = never.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub wrap: f32,
    /// Typewriter reveal time in seconds (0 = off).
    #[serde(default)]
    pub typewriter: f32,
    /// How much of the reveal was over when this clip starts (the second
    /// half of a split one), in seconds.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub typed: f32,
    /// Marks the text as a caption (exported to .srt).
    #[serde(default)]
    pub caption: bool,
    /// Callout shape behind the text.
    #[serde(default)]
    pub style: BoxStyle,
    /// Tail tip for speech/thought callouts, relative to the box centre in
    /// box widths/heights.
    #[serde(default = "d_tail")]
    pub tail: (f32, f32),
    /// Outline around the callout shape (width 0 = none).
    #[serde(default)]
    pub outline: [u8; 4],
    #[serde(default)]
    pub outline_width: f32,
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
            wrap: 0.0,
            typewriter: 0.0,
            typed: 0.0,
            caption: false,
            style: BoxStyle::Box,
            tail: d_tail(),
            outline: [0, 0, 0, 0],
            outline_width: 0.0,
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
    /// Emoji pack file name (without .svg) for `ShapeKind::Emoji`.
    #[serde(default)]
    pub emoji: String,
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
            ShapeKind::Emoji => (220.0, 220.0, [0, 0, 0, 0], [0, 0, 0, 0], 0.0, 0.0),
        };
        Self { kind, w, h, stroke, fill, stroke_width: sw, amount, emoji: String::new() }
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

/// What happens where the mouse is clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ClickFx {
    #[default]
    None,
    Rings,
    Ripple,
    Burst,
    Target,
    Dot,
}

impl ClickFx {
    pub const ALL: [ClickFx; 6] = [ClickFx::None, ClickFx::Rings, ClickFx::Ripple, ClickFx::Burst, ClickFx::Target, ClickFx::Dot];
    pub fn label(self) -> &'static str {
        match self {
            ClickFx::None => "None",
            ClickFx::Rings => "Rings",
            ClickFx::Ripple => "Ripple",
            ClickFx::Burst => "Burst",
            ClickFx::Target => "Target",
            ClickFx::Dot => "Dot",
        }
    }
}

fn d_dim() -> f32 {
    0.6
}
fn d_spot_r() -> f32 {
    170.0
}
fn d_mag() -> f32 {
    2.0
}
fn d_mag_r() -> f32 {
    120.0
}
fn d_click_color() -> [u8; 4] {
    [255, 255, 255, 230]
}
fn one32() -> f32 {
    1.0
}

/// Cursor effects for a screen recording with a cursor log.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CursorFx {
    pub highlight: bool,
    pub color: [u8; 4],
    pub radius: f32,
    /// Dim everything but a circle around the cursor.
    #[serde(default)]
    pub spotlight: bool,
    #[serde(default = "d_dim")]
    pub spot_dim: f32,
    #[serde(default = "d_spot_r")]
    pub spot_radius: f32,
    /// A magnifying lens that follows the cursor.
    #[serde(default)]
    pub magnify: bool,
    #[serde(default = "d_mag")]
    pub mag_zoom: f32,
    #[serde(default = "d_mag_r")]
    pub mag_radius: f32,
    /// Soft glow around the cursor.
    #[serde(default)]
    pub glow: bool,
    #[serde(default)]
    pub left_click: ClickFx,
    #[serde(default)]
    pub right_click: ClickFx,
    #[serde(default = "d_click_color")]
    pub click_color: [u8; 4],
    /// Editable-cursor recordings only: size, hiding, drop shadow.
    #[serde(default = "one32")]
    pub cursor_scale: f32,
    #[serde(default)]
    pub hide_cursor: bool,
    #[serde(default)]
    pub shadow: bool,
    /// Seconds of smoothing either side (0 = off).
    #[serde(default)]
    pub smoothing: f32,
    /// Play a click sound at every mouse click.
    #[serde(default)]
    pub click_sound: bool,
    #[serde(default = "one32")]
    pub click_volume: f32,
}

impl Default for CursorFx {
    fn default() -> Self {
        Self {
            highlight: false,
            color: [255, 220, 40, 110],
            radius: 34.0,
            spotlight: false,
            spot_dim: d_dim(),
            spot_radius: d_spot_r(),
            magnify: false,
            mag_zoom: d_mag(),
            mag_radius: d_mag_r(),
            glow: false,
            left_click: ClickFx::None,
            right_click: ClickFx::None,
            // (white rings are lost on a white window)
            click_color: [255, 196, 0, 240],
            cursor_scale: 1.0,
            hide_cursor: false,
            shadow: false,
            smoothing: 0.0,
            click_sound: false,
            click_volume: 1.0,
        }
    }
}

impl CursorFx {
    /// Anything to draw on top of the video?
    pub fn any(&self) -> bool {
        self.highlight || self.spotlight || self.magnify || self.glow || self.left_click != ClickFx::None || self.right_click != ClickFx::None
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
    /// Clips with the same number (not 0) belong together: the picture and
    /// the sounds of one recording. They are cut, moved and sped up together.
    #[serde(default, skip_serializing_if = "is_no_link")]
    pub link: u64,
    /// Stays put while the picture is zoomed (watermarks, titles).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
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

fn full_span() -> [f32; 2] {
    [0.0, 1.0]
}

fn is_full_span(s: &[f32; 2]) -> bool {
    *s == [0.0, 1.0]
}

fn is_no_link(v: &u64) -> bool {
    *v == 0
}

fn is_zero(v: &f32) -> bool {
    *v == 0.0
}

fn one() -> f64 {
    1.0
}

impl Clip {
    /// Is it left alone by zoom-n-pan? Captions always are.
    pub fn stays_put(&self) -> bool {
        self.pinned || matches!(&self.content, ClipContent::Text(t) if t.caption)
    }

    /// The second half of a split title goes on typing where it was.
    fn typed_before(&mut self, secs: f64) {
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
    /// Made by smart focus (replaced when it runs again); hand-placed keys
    /// are never touched by it.
    #[serde(default)]
    pub auto: bool,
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
    /// The CamTux that saved it (for the message when it's a newer one).
    #[serde(default)]
    pub app: String,
}

/// Goes up when projects get to hold something older versions would lose or
/// can't read.
pub const FORMAT: u32 = 2;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub id: Id,
    pub time: f64,
    pub name: String,
}

impl Default for Project {
    fn default() -> Self {
        let mut p = Project {
            version: FORMAT,
            width: 1920,
            height: 1080,
            fps: 30,
            background: [0, 0, 0, 255],
            media: vec![],
            tracks: vec![],
            zooms: vec![],
            next_id: 1,
            markers: vec![],
            app: env!("CARGO_PKG_VERSION").into(),
        };
        p.add_track();
        p.add_track();
        p
    }
}

/// How wide a caption's lines may be, in its own units, to stay inside a
/// canvas `w` wide.
pub fn caption_wrap(w: u32, scale: f32, padding: f32) -> f32 {
    (w as f32 * 0.9 / scale.max(0.01) - padding * 2.0).max(40.0)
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
            pinned: false,
            link: 0,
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
            move_span: full_span(),
            behavior: None,
            anims: vec![],
        }
    }

    /// Put a clip on the given track at `start`, or the first track (from
    /// `track` upwards, creating one if needed) where it fits.
    pub fn place_clip(&mut self, mut clip: Clip, track: usize) -> usize {
        clip.start = clip.start.max(0.0);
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
        self.tracks[ti].clips.push(clip);
        self.tracks[ti].sort();
        ti
    }

    /// Split the clip at timeline time `t`. Returns the id of the new right half.
    pub fn split_clip(&mut self, id: Id, t: f64) -> Option<Id> {
        let (ti, ci) = self.find_clip(id)?;
        let c = self.tracks[ti].clips[ci].clone();
        let min = self.min_len();
        if t <= c.start + min || t >= c.end() - min {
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
        right.typed_before(left_dur);
        // behaviors: the left half keeps the entrance, the right the exit
        if let Some(b) = &mut right.behavior {
            b.in_style = crate::motion::Stage::None;
        }
        // animation arrows: the right half starts where the left one was
        // at the cut, then continues with the later arrows
        right.anims = c.anims.clone();
        right.cut_head_anims(left_dur);
        // a start→end animation: each half keeps its part of the motion
        right.set_piece_of(&c, left_dur, c.duration);
        let left = &mut self.tracks[ti].clips[ci];
        left.set_piece_of(&c, 0.0, left_dur);
        left.duration = left_dur;
        left.trans_out = None;
        left.fade_out = 0.0;
        if let Some(b) = &mut left.behavior {
            b.out_style = crate::motion::Stage::None;
        }
        left.clip_tail_anims();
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
        // what a cut takes apart no longer belongs together: the parts after
        // it become a group of their own
        let mut after: std::collections::HashMap<Id, Id> = Default::default();
        let cut: std::collections::BTreeSet<Id> = self.tracks.iter().filter(|t| !t.locked).flat_map(|t| &t.clips).filter(|c| c.link != 0 && c.start < a && c.end() > b).map(|c| c.link).collect();
        for l in cut {
            let n = self.new_id();
            after.insert(l, n);
        }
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
                    if cs >= b {
                        if ripple {
                            c.start -= gap;
                        }
                        c.link = after.get(&c.link).copied().unwrap_or(c.link);
                    }
                    out.push(c);
                } else if cs >= a && ce <= b {
                    // fully inside: drop
                } else if cs < a && ce > b {
                    // spans the range: keep both sides
                    let mut left = c.clone();
                    left.set_piece_of(&c, 0.0, a - cs);
                    left.duration = a - cs;
                    left.trans_out = None;
                    left.fade_out = 0.0;
                    left.clip_tail_anims();
                    if let Some(b) = &mut left.behavior {
                        b.out_style = crate::motion::Stage::None;
                    }
                    let mut right = c;
                    if let Some(b) = &mut right.behavior {
                        b.in_style = crate::motion::Stage::None;
                    }
                    right.typed_before(b - cs);
                    let cut = b - cs;
                    let whole = right.clone();
                    right.set_piece_of(&whole, cut, whole.duration);
                    right.src_in += cut * right.speed;
                    right.duration -= cut;
                    right.cut_head_anims(cut);
                    right.start = if ripple { a } else { b };
                    right.link = after.get(&right.link).copied().unwrap_or(right.link);
                    right.trans_in = None;
                    right.fade_in = 0.0;
                    out.push(left);
                    out.push(right);
                } else if cs < a {
                    // overlaps the start of the range: trim tail
                    let whole = c.clone();
                    let mut c = c;
                    c.set_piece_of(&whole, 0.0, a - cs);
                    c.duration = a - cs;
                    c.trans_out = None;
                    c.fade_out = 0.0;
                    c.clip_tail_anims();
                    out.push(c);
                } else {
                    // overlaps the end of the range: trim head
                    let mut c = c;
                    let cut = b - cs;
                    let whole = c.clone();
                    c.set_piece_of(&whole, cut, whole.duration);
                    c.src_in += cut * c.speed;
                    c.duration -= cut;
                    c.cut_head_anims(cut);
                    c.start = if ripple { a } else { b };
                    c.trans_in = None;
                    c.fade_in = 0.0;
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
    ///
    /// What spans `t` stays together with the rest: sound and video are cut
    /// there (their second half moves too), titles and pictures last longer.
    pub fn insert_gap(&mut self, t: f64, dur: f64) {
        let spanning: Vec<Id> = self.tracks.iter().filter(|tr| !tr.locked).flat_map(|tr| &tr.clips).filter(|c| c.start < t - 1e-6 && c.end() > t + 1e-6).map(|c| c.id).collect();
        let mut moved = std::collections::HashSet::new();
        for id in spanning {
            let timed = self.clip(id).and_then(|c| c.media_id()).and_then(|m| self.media(m)).is_some_and(|m| m.kind != MediaKind::Image);
            if !timed {
                if let Some(c) = self.clip_mut(id) {
                    c.duration += dur;
                }
            } else if self.split_clip(id, t).is_none()
                && let Some(c) = self.clip_mut(id)
                && t - c.start <= c.end() - t
            {
                // less than a frame of it lies before `t`: all of it moves
                moved.insert(id);
            }
        }
        for tr in self.tracks.iter_mut().filter(|tr| !tr.locked) {
            for c in tr.clips.iter_mut().filter(|c| c.start >= t - 1e-6 || moved.contains(&c.id)) {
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

    /// Is the clip on a locked track?
    pub fn is_locked(&self, id: Id) -> bool {
        self.find_clip(id).is_some_and(|(ti, _)| self.tracks[ti].locked)
    }

    /// Move a clip along its track, keeping its length: to `start` if it
    /// fits there, otherwise as far as its neighbours let it.
    /// Zooms that smart focus made for a recording go with it: `was` moved
    /// by `by`.
    fn zooms_go(&mut self, was: &Clip, by: f64) {
        let recorded = |p: &Project, c: &Clip| c.media_id().and_then(|m| p.media(m)).is_some_and(|m| m.cursor_log.is_some());
        if by.abs() < 1e-9 || !recorded(self, was) {
            return;
        }
        // (the last zoom out may be right at its end; when another one
        // begins there it is that one's)
        let next = self.tracks.iter().flat_map(|t| &t.clips).any(|c| c.id != was.id && (c.start - was.end()).abs() < 1e-3 && recorded(self, c));
        let end = if next { was.end() - 1e-6 } else { was.end() + 1e-6 };
        for z in self.zooms.iter_mut().filter(|z| z.auto && z.time >= was.start - 1e-6 && z.time <= end) {
            z.time = (z.time + by).max(0.0);
        }
        self.zooms.sort_by(|a, b| a.time.total_cmp(&b.time));
    }

    pub fn move_clip(&mut self, id: Id, start: f64) {
        let was = self.clip(id).cloned();
        self.move_only(id, start);
        if let (Some(w), Some(now)) = (was, self.clip(id).map(|c| c.start)) {
            self.zooms_go(&w, now - w.start);
        }
    }

    fn move_only(&mut self, id: Id, start: f64) {
        let Some((ti, ci)) = self.find_clip(id) else { return };
        let c = &self.tracks[ti].clips[ci];
        let (old, dur) = (c.start, c.duration);
        let start = start.max(0.0);
        let to = if self.tracks[ti].fits(start, dur, Some(id)) {
            start
        } else {
            let others = || self.tracks[ti].clips.iter().filter(|o| o.id != id);
            let lo = others().filter(|o| o.end() <= old + 1e-6).map(|o| o.end()).fold(0.0, f64::max);
            let hi = others().filter(|o| o.start >= old + dur - 1e-6).map(|o| o.start).fold(f64::MAX, f64::min);
            start.clamp(lo, (hi - dur).max(lo))
        };
        self.tracks[ti].clips[ci].start = to;
        self.tracks[ti].sort();
    }

    /// Change a clip's speed so that it shows the same `src` seconds of its
    /// media. When it gets longer than the room it has, the clips after it on
    /// its track move along; nothing is ever cut off. Returns whether they
    /// had to.
    pub fn set_speed(&mut self, id: Id, src: f64, speed: f64) -> bool {
        let speed = speed.clamp(0.1, 16.0);
        let min = self.min_len();
        let Some((ti, ci)) = self.find_clip(id) else { return false };
        let was = self.tracks[ti].clips[ci].end();
        let c = &mut self.tracks[ti].clips[ci];
        c.speed = speed;
        c.duration = (src / speed).max(min);
        let (start, end) = (c.start, c.end());
        let next = self.tracks[ti].clips.iter().filter(|o| o.id != id && o.start > start).map(|o| o.start).fold(f64::MAX, f64::min);
        let push = end - next;
        // (one that came right after it still does when it gets shorter)
        let touched = (next - was).abs() < 1e-3;
        if push > 1e-9 || (touched && push < -1e-9) {
            for o in self.tracks[ti].clips.iter_mut().filter(|o| o.id != id && o.start > start) {
                o.start += push;
            }
        }
        self.fix_clip(id);
        push > 1e-9 || (touched && push < -1e-9)
    }

    /// Change the canvas size and keep everything where it is in the
    /// picture: positions and sizes scale along.
    pub fn resize_canvas(&mut self, w: u32, h: u32) {
        let (ow, oh) = (self.width.max(1) as f32, self.height.max(1) as f32);
        let (w, h) = (w.clamp(16, 7680) & !1, h.clamp(16, 4320) & !1);
        if (w, h) == (self.width, self.height) {
            return;
        }
        // sizes follow how big the main video fits on the canvas: that
        // depends on the canvas alone, not on the sizes tried on the way
        let aspect = self
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .filter_map(|c| c.media_id().and_then(|m| self.media(m)))
            .filter(|m| m.kind == MediaKind::Video && m.width > 0 && m.height > 0)
            .max_by_key(|m| (m.width as u64 * m.height as u64, m.id))
            .map(|m| m.width as f32 / m.height as f32)
            .unwrap_or(16.0 / 9.0);
        let fit = |w: f32, h: f32| (w / aspect).min(h);
        let k = fit(w as f32, h as f32) / fit(ow, oh);
        let px = |x: f32| (x - ow / 2.0) * k + w as f32 / 2.0;
        let py = |y: f32| (y - oh / 2.0) * k + h as f32 / 2.0;
        for c in self.tracks.iter_mut().flat_map(|t| &mut t.clips) {
            for x in std::iter::once(&mut c.xform).chain(c.end_xform.as_mut()) {
                (x.cx, x.cy, x.scale) = (px(x.cx), py(x.cy), x.scale * k);
            }
            let scale = c.xform.scale;
            if let ClipContent::Text(t) = &mut c.content
                && t.caption
            {
                t.wrap = caption_wrap(w, scale, t.padding);
            }
            for a in &mut c.anims {
                for s in std::iter::once(&mut a.to).chain(a.from.as_mut()) {
                    s.dx *= k;
                    s.dy *= k;
                }
            }
        }
        for z in &mut self.zooms {
            // (kept inside the canvas where it is used, so that going back
            // to the old size brings back the old zoom)
            (z.cx, z.cy) = (px(z.cx), py(z.cy));
        }
        (self.width, self.height) = (w, h);
    }

    /// The lowest track where something put at `start` for `dur` seconds
    /// shows above everything visible there. Makes a track if needed.
    pub fn track_above(&mut self, start: f64, dur: f64) -> usize {
        let above = self.top_visible(start, dur);
        for (i, t) in self.tracks.iter().enumerate().skip(above) {
            if !t.locked && !t.hidden && t.name != "Captions" && t.fits(start, dur, None) {
                return i;
            }
        }
        self.add_track()
    }

    /// The first track above everything visible between `start` and
    /// `start + dur` (it may not exist yet).
    pub fn top_visible(&self, start: f64, dur: f64) -> usize {
        let sees = |c: &Clip| {
            !c.hide_video
                && match c.media_id() {
                    Some(m) => self.media(m).is_none_or(|m| m.has_video()),
                    None => true,
                }
        };
        self.tracks.iter().rposition(|t| t.clips.iter().any(|c| c.start < start + dur - 1e-6 && c.end() > start + 1e-6 && sees(c))).map(|i| i + 1).unwrap_or(0)
    }

    /// The other clips that belong with this one.
    pub fn linked(&self, id: Id) -> Vec<Id> {
        let Some(link) = self.clip(id).map(|c| c.link).filter(|l| *l != 0) else { return vec![] };
        self.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.link == link && c.id != id).map(|c| c.id).collect()
    }

    /// Let the clips that belong with this one go their own way.
    pub fn unlink(&mut self, id: Id) {
        let others = self.linked(id);
        // (the last one left belongs to nothing any more)
        let alone = if others.len() == 1 { others.first().copied() } else { None };
        for o in [Some(id), alone].into_iter().flatten() {
            if let Some(c) = self.clip_mut(o) {
                c.link = 0;
            }
        }
    }

    /// [`Self::split_clip`], and what belongs with it is cut there too.
    pub fn split_linked(&mut self, id: Id, t: f64) -> Option<Id> {
        let others: Vec<Id> = self.linked(id).into_iter().filter(|o| !self.is_locked(*o)).collect();
        let right = self.split_clip(id, t)?;
        let mut halves = vec![right];
        // (what starts after the cut goes with the second half)
        for o in others {
            if let Some(r) = self.split_clip(o, t) {
                halves.push(r);
            } else if self.clip(o).is_some_and(|c| c.start >= t - 0.05) {
                halves.push(o);
            }
        }
        if self.clip(id).is_some_and(|c| c.link != 0) {
            let link = self.new_id();
            for h in halves {
                if let Some(c) = self.clip_mut(h) {
                    c.link = link;
                }
            }
        }
        Some(right)
    }

    /// Move a clip to `start` on `track`; what belongs with it moves along
    /// on its own track. Nothing moves if one of them has no room.
    pub fn move_linked(&mut self, id: Id, start: f64, track: usize) -> bool {
        let Some(c) = self.clip(id) else { return false };
        let (by, dur) = (start - c.start, c.duration);
        if track >= self.tracks.len() || self.tracks[track].locked || start < -1e-9 {
            return false;
        }
        let others = self.linked(id);
        let going = |c: &Clip| c.id == id || others.contains(&c.id);
        let room = |tr: &Track, a: f64, d: f64| !tr.clips.iter().any(|o| !going(o) && o.start < a + d - 1e-6 && o.end() > a + 1e-6);
        if !room(&self.tracks[track], start, dur) {
            return false;
        }
        for tr in &self.tracks {
            for c in tr.clips.iter().filter(|c| others.contains(&c.id)) {
                let clash = std::ptr::eq(tr, &self.tracks[track]) && c.start + by < start + dur - 1e-6 && c.end() + by > start + 1e-6;
                if tr.locked || clash || c.start + by < -1e-6 || !room(tr, c.start + by, c.duration) {
                    return false;
                }
            }
        }
        let went: Vec<Clip> = std::iter::once(id).chain(others.iter().copied()).filter_map(|o| self.clip(o).cloned()).collect();
        for w in &went {
            self.zooms_go(w, by);
        }
        for o in &others {
            if let Some(c) = self.clip_mut(*o) {
                c.start = (c.start + by).max(0.0);
            }
        }
        if let Some(mut c) = self.remove_clip(id) {
            c.start = start.max(0.0);
            self.tracks[track].clips.push(c);
        }
        for t in &mut self.tracks {
            t.sort();
        }
        true
    }

    /// Remove a clip and pull later clips on its track left to close the
    /// gap. What belongs with it loses the same stretch, so picture and sound
    /// stay together; zooms and markers move along when nothing else is left
    /// behind.
    pub fn ripple_delete_linked(&mut self, id: Id) {
        let others = self.linked(id);
        if others.is_empty() {
            return self.ripple_delete(id);
        }
        let Some(c) = self.clip(id) else { return };
        let (a, b) = (c.start, c.end());
        let ours: std::collections::HashSet<usize> = others.iter().chain([&id]).filter_map(|o| self.find_clip(*o)).map(|(ti, _)| ti).collect();
        // the tracks these clips are on are cut; the others keep still
        let was: Vec<bool> = self.tracks.iter().map(|t| t.locked).collect();
        let rest_empty = self.tracks.iter().enumerate().all(|(i, t)| ours.contains(&i) || t.clips.iter().all(|c| c.end() <= a + 1e-6));
        for (i, t) in self.tracks.iter_mut().enumerate() {
            t.locked |= !ours.contains(&i);
        }
        let keep = (self.markers.clone(), self.zooms.clone());
        self.cut_range(a, b, true);
        // zooms belong to the picture; markers to the timeline as a whole
        if !rest_empty {
            self.markers = keep.0;
        }
        for (t, l) in self.tracks.iter_mut().zip(was) {
            t.locked = l;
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

    /// Save atomically: write a temporary file next to the target, flush it
    /// to disk, then rename it over the target.
    pub fn save(&self, path: &std::path::Path) -> anyhow::Result<()> {
        use std::io::Write;
        let s = serde_json::to_string_pretty(self)?;
        // write through a symlink to its target, keep the file's permissions
        let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let perms = std::fs::metadata(&target).ok().map(|m| m.permissions());
        let name = target.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "project".into());
        let tmp = target.with_file_name(format!(".{name}.tmp-{}", std::process::id()));
        let res = (|| -> anyhow::Result<()> {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(s.as_bytes())?;
            if let Some(p) = &perms {
                let _ = f.set_permissions(p.clone());
            }
            f.sync_all()?;
            crate::proc::rename(&tmp, &target)?;
            // make the rename itself durable
            if let Some(dir) = target.parent()
                && let Ok(d) = std::fs::File::open(dir) {
                    let _ = d.sync_all();
                }
            Ok(())
        })();
        if res.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        res
    }

    pub fn load(path: &std::path::Path) -> anyhow::Result<Project> {
        Self::load_with_notes(path).map(|(p, _)| p)
    }

    /// Load and validate, returning human-readable notes about anything
    /// that had to be repaired.
    pub fn load_with_notes(path: &std::path::Path) -> anyhow::Result<(Project, Vec<String>)> {
        let meta = std::fs::metadata(path)?;
        if !meta.is_file() || meta.len() > 64 * 1024 * 1024 {
            anyhow::bail!("not a CamTux project file");
        }
        Self::parse(&std::fs::read_to_string(path)?)
    }

    /// The same from the text of a project file.
    pub fn parse(s: &str) -> anyhow::Result<(Project, Vec<String>)> {
        // (the version first: a newer project may hold things this version
        // can't even read)
        let v: serde_json::Value = serde_json::from_str(s).map_err(|e| anyhow::anyhow!("The file is damaged, or it isn't a CamTux project ({e})."))?;
        let format = v["version"].as_u64().unwrap_or(1);
        let app = v["app"].as_str().unwrap_or("").to_string();
        if format > FORMAT as u64 {
            anyhow::bail!("It was made with a newer version of CamTux{}. Update CamTux to open it (Help › Check for updates).", if app.is_empty() { String::new() } else { format!(" ({app})") });
        }
        let mut p: Project = serde_json::from_value(v).map_err(|e| anyhow::anyhow!("The file is damaged, or it isn't a CamTux project ({e})."))?;
        p.version = FORMAT;
        p.app = env!("CARGO_PKG_VERSION").into();
        let notes = p.validate();
        Ok((p, notes))
    }

    /// Shortest allowed clip: one frame.
    pub fn min_len(&self) -> f64 {
        1.0 / self.fps.clamp(1, 240) as f64
    }

    /// Make a loaded (possibly hand-edited or hostile) project safe to use:
    /// clamp every number into range, drop unsafe media paths, give every
    /// object a unique id and remove overlapping clips from their track.
    pub fn validate(&mut self) -> Vec<String> {
        let mut notes = vec![];
        fn fin(v: f64, lo: f64, hi: f64, d: f64) -> f64 {
            if v.is_finite() { v.clamp(lo, hi) } else { d }
        }
        fn finf(v: f32, lo: f32, hi: f32, d: f32) -> f32 {
            if v.is_finite() { v.clamp(lo, hi) } else { d }
        }
        self.width = self.width.clamp(16, 7680) & !1;
        self.height = self.height.clamp(16, 4320) & !1;
        self.fps = self.fps.clamp(1, 120);
        let (w, h) = (self.width as f32, self.height as f32);
        for m in &mut self.media {
            m.duration = fin(m.duration, 0.01, 1e7, 1.0);
            m.width = m.width.min(16384);
            m.height = m.height.min(16384);
            // unsafe paths (URLs, playlists, relative paths) are kept so the
            // user can see and relink them, but every reader checks
            // media::is_safe_media_path before touching the file
            if let Some(log) = &m.cursor_log
                && (log.parent() != m.path.parent() || log.file_name().map(|n| n != "cursor.json").unwrap_or(true)) {
                    m.cursor_log = None;
                }
            if m.cursor_log.as_deref().is_some_and(crate::media::cursor_log_too_big) {
                notes.push(format!("{}: its cursor log is too large to read, so cursor effects, the editable cursor and click sounds are off for it", m.name()));
            }
            if m.cursor_layer && !m.cursor_log.as_ref().is_some_and(|l| l.exists()) && m.path.exists() {
                notes.push(format!("{}: its cursor was recorded separately and the cursor log (cursor.json next to the video) is missing, so no cursor will show", m.name()));
            }
        }
        // unique ids
        let mut seen = std::collections::HashSet::new();
        let mut max_id: Id = 0;
        let mut fresh = Vec::new();
        for m in &self.media {
            if !seen.insert(m.id) {
                fresh.push(m.id);
            }
            max_id = max_id.max(m.id);
        }
        for t in &self.tracks {
            seen.insert(t.id);
            max_id = max_id.max(t.id);
            for c in &t.clips {
                max_id = max_id.max(c.id).max(c.link);
            }
        }
        for z in &self.zooms {
            max_id = max_id.max(z.id);
        }
        for m in &self.markers {
            max_id = max_id.max(m.id);
        }
        self.next_id = max_id.saturating_add(1).min(u64::MAX / 2);
        if !fresh.is_empty() {
            // duplicate media ids: keep the first, drop the rest
            let mut kept = std::collections::HashSet::new();
            self.media.retain(|m| kept.insert(m.id));
        }
        let media_info: std::collections::HashMap<Id, (MediaKind, f64)> = self.media.iter().map(|m| (m.id, (m.kind, m.duration))).collect();
        let min_len = self.min_len();
        let mut dangling = 0;
        for t in &mut self.tracks {
            // clips pointing at media that isn't in the project are dropped
            let before = t.clips.len();
            t.clips.retain(|c| c.media_id().map(|id| media_info.contains_key(&id)).unwrap_or(true));
            dangling += before - t.clips.len();
        }
        if dangling > 0 {
            notes.push(format!("{dangling} clip(s) referred to media that isn't in the project and were removed."));
        }
        let mut clip_ids = std::collections::HashSet::new();
        let mut stray: Vec<Clip> = vec![];
        for ti in 0..self.tracks.len() {
            let mut clips = std::mem::take(&mut self.tracks[ti].clips);
            for c in &mut clips {
                if !clip_ids.insert(c.id) {
                    c.id = self.next_id;
                    self.next_id += 1;
                    clip_ids.insert(c.id);
                }
                c.start = fin(c.start, 0.0, 1e7, 0.0);
                c.duration = fin(c.duration, 0.01, 1e7, 1.0);
                c.src_in = fin(c.src_in, 0.0, 1e7, 0.0);
                c.speed = fin(c.speed, 0.1, 16.0, 1.0);
                if let Some((kind, dur)) = c.media_id().and_then(|id| media_info.get(&id))
                    && *kind != MediaKind::Image {
                        // start inside the media and don't run past its end
                        c.src_in = c.src_in.min((dur - min_len).max(0.0));
                        c.duration = c.duration.min(((dur - c.src_in) / c.speed).max(min_len));
                    }
                c.opacity = finf(c.opacity, 0.0, 1.0, 1.0);
                c.volume = finf(c.volume, 0.0, 4.0, 1.0);
                c.fade_in = finf(c.fade_in, 0.0, 60.0, 0.0);
                c.fade_out = finf(c.fade_out, 0.0, 60.0, 0.0);
                for x in std::iter::once(&mut c.xform).chain(c.end_xform.iter_mut()) {
                    x.cx = finf(x.cx, -4.0 * w, 5.0 * w, w / 2.0);
                    x.cy = finf(x.cy, -4.0 * h, 5.0 * h, h / 2.0);
                    x.scale = finf(x.scale, 0.01, 20.0, 1.0);
                    x.rotation = finf(x.rotation, -3600.0, 3600.0, 0.0);
                }
                for tr in [&mut c.trans_in, &mut c.trans_out].into_iter().flatten() {
                    tr.duration = finf(tr.duration, 0.01, 30.0, 0.5);
                }
                c.envelope.retain(|(t, g)| t.is_finite() && g.is_finite());
                for e in &mut c.envelope {
                    e.0 = e.0.clamp(0.0, 1e7);
                    e.1 = e.1.clamp(0.0, 2.0);
                }
                c.sort_envelope();
                let l = &mut c.look;
                l.brightness = finf(l.brightness, -1.0, 1.0, 0.0);
                l.contrast = finf(l.contrast, 0.0, 4.0, 1.0);
                l.saturation = finf(l.saturation, 0.0, 4.0, 1.0);
                l.temperature = finf(l.temperature, -1.0, 1.0, 0.0);
                l.vignette = finf(l.vignette, 0.0, 1.0, 0.0);
                l.corner = finf(l.corner, 0.0, 2000.0, 0.0);
                l.border = finf(l.border, 0.0, 200.0, 0.0);
                l.shadow = finf(l.shadow, 0.0, 400.0, 0.0);
                l.shadow_opacity = finf(l.shadow_opacity, 0.0, 1.0, 0.6);
                l.chroma_tolerance = finf(l.chroma_tolerance, 0.01, 1.0, 0.35);
                l.lut_mix = finf(l.lut_mix, 0.0, 1.0, 1.0);
                for v in &mut l.crop {
                    *v = finf(*v, 0.0, 16384.0, 0.0);
                }
                for v in &mut l.lift {
                    *v = finf(*v, -1.0, 1.0, 0.0);
                }
                for v in l.gamma.iter_mut().chain(l.gain.iter_mut()) {
                    *v = finf(*v, 0.05, 5.0, 1.0);
                }
                if let Some(lut) = &l.lut
                    && (!lut.is_absolute() || lut.extension().map(|e| !e.eq_ignore_ascii_case("cube")).unwrap_or(true)) {
                        l.lut = None;
                    }
                c.cursor.radius = finf(c.cursor.radius, 1.0, 500.0, 34.0);
                c.cursor.spot_dim = finf(c.cursor.spot_dim, 0.0, 1.0, 0.6);
                c.cursor.spot_radius = finf(c.cursor.spot_radius, 10.0, 2000.0, 170.0);
                c.cursor.mag_zoom = finf(c.cursor.mag_zoom, 1.0, 6.0, 2.0);
                c.cursor.mag_radius = finf(c.cursor.mag_radius, 10.0, 1000.0, 120.0);
                c.cursor.cursor_scale = finf(c.cursor.cursor_scale, 0.25, 8.0, 1.0);
                c.cursor.smoothing = finf(c.cursor.smoothing, 0.0, 2.0, 0.0);
                c.cursor.click_volume = finf(c.cursor.click_volume, 0.0, 2.0, 1.0);
                if let Some(b) = &mut c.behavior {
                    b.in_dur = finf(b.in_dur, 0.0, 30.0, 0.6);
                    b.out_dur = finf(b.out_dur, 0.0, 30.0, 0.5);
                    b.loop_secs = finf(b.loop_secs, 0.1, 60.0, 1.6);
                    b.intensity = finf(b.intensity, 0.1, 3.0, 1.0);
                }
                c.anims.truncate(500);
                let [s0, s1] = c.move_span.map(|v| finf(v, 0.0, 1.0, 0.0));
                c.move_span = if s1 > s0 { [s0, s1] } else { [0.0, 1.0] };
                for a in &mut c.anims {
                    a.start = fin(a.start, 0.0, 1e6, 0.0);
                    a.duration = fin(a.duration, 0.0, 600.0, 1.0);
                    a.phase = finf(a.phase, 0.0, 1.0, 0.0);
                    // a 0.7.4 cut arrow's norm is its ease at `phase`, which
                    // overshooting eases legitimately take above 1: keep it,
                    // but never a value that doesn't belong to the arrow
                    if a.norm != 0.0 {
                        let want = a.ease.apply(a.phase);
                        if !a.norm.is_finite() || (a.norm - want).abs() > 1e-3 {
                            a.norm = want;
                        }
                    }
                    if let Some(f) = &mut a.from {
                        f.scale = finf(f.scale, 0.01, 50.0, 1.0);
                        f.dx = finf(f.dx, -1e5, 1e5, 0.0);
                        f.dy = finf(f.dy, -1e5, 1e5, 0.0);
                        f.rot = finf(f.rot, -3600.0, 3600.0, 0.0);
                        f.opacity = finf(f.opacity, 0.0, 1.0, 1.0);
                    }
                    a.to.scale = finf(a.to.scale, 0.01, 50.0, 1.0);
                    a.to.dx = finf(a.to.dx, -1e5, 1e5, 0.0);
                    a.to.dy = finf(a.to.dy, -1e5, 1e5, 0.0);
                    a.to.rot = finf(a.to.rot, -3600.0, 3600.0, 0.0);
                    a.to.opacity = finf(a.to.opacity, 0.0, 1.0, 1.0);
                }
                upgrade_cut_arrows(&mut c.anims);
                match &mut c.content {
                    ClipContent::Text(t) => {
                        t.size = finf(t.size, 4.0, 600.0, 64.0);
                        t.padding = finf(t.padding, 0.0, 400.0, 18.0);
                        t.corner = finf(t.corner, 0.0, 400.0, 12.0);
                        t.typewriter = finf(t.typewriter, 0.0, 120.0, 0.0);
                        t.typed = finf(t.typed, 0.0, 1e6, 0.0);
                        t.wrap = finf(t.wrap, 0.0, 20000.0, 0.0);
                        // (captions made before long lines were broken)
                        if t.caption && t.wrap == 0.0 {
                            t.wrap = caption_wrap(self.width, c.xform.scale, t.padding);
                        }
                        t.tail = (finf(t.tail.0, -4.0, 4.0, -0.25), finf(t.tail.1, -4.0, 4.0, 1.1));
                        t.outline_width = finf(t.outline_width, 0.0, 60.0, 0.0);
                        if t.text.len() > 20_000 {
                            t.text.truncate(20_000);
                        }
                    }
                    ClipContent::Shape(sh) => {
                        sh.w = finf(sh.w, 1.0, 20000.0, 100.0);
                        sh.h = finf(sh.h, 1.0, 20000.0, 100.0);
                        sh.stroke_width = finf(sh.stroke_width, 0.0, 400.0, 4.0);
                        sh.amount = finf(sh.amount, 0.0, 255.0, 10.0);
                    }
                    ClipContent::Media { .. } => {}
                }
            }
            clips.sort_by(|a, b| a.start.total_cmp(&b.start));
            let mut keep: Vec<Clip> = vec![];
            for c in clips {
                if keep.last().map(|l| c.start < l.end() - 1e-6).unwrap_or(false) {
                    stray.push(c);
                } else {
                    keep.push(c);
                }
            }
            self.tracks[ti].clips = keep;
        }
        let mut tids = std::collections::HashSet::new();
        for t in &mut self.tracks {
            if !tids.insert(t.id) {
                t.id = self.next_id;
                self.next_id += 1;
            }
        }
        if self.tracks.is_empty() {
            self.add_track();
        }
        // overlapping clips move to a free track instead of being lost
        if !stray.is_empty() {
            notes.push(format!("{} overlapping clip(s) were moved to another track.", stray.len()));
        }
        for c in stray {
            let n = self.tracks.len();
            self.place_clip(c, n);
        }
        for z in &mut self.zooms {
            z.time = fin(z.time, 0.0, 1e7, 0.0);
            z.ramp = finf(z.ramp, 0.0, 60.0, 0.5);
            z.scale = finf(z.scale, 1.0, 8.0, 1.0);
            z.cx = finf(z.cx, 0.0, w, w / 2.0);
            z.cy = finf(z.cy, 0.0, h, h / 2.0);
        }
        for m in &mut self.markers {
            m.time = fin(m.time, 0.0, 1e7, 0.0);
        }
        notes
    }

    /// Clamp a clip's start/duration so it doesn't overlap its neighbours
    /// or run past the end of its media.
    pub fn fix_clip(&mut self, id: Id) {
        let min = self.min_len();
        let Some((ti, ci)) = self.find_clip(id) else { return };
        let c = self.tracks[ti].clips[ci].clone();
        let media_max = c
            .media_id()
            .and_then(|m| self.media(m))
            .filter(|m| m.kind != MediaKind::Image)
            .map(|m| ((m.duration - c.src_in) / c.speed).max(min));
        let tr = &self.tracks[ti];
        let prev = tr.clips.iter().filter(|o| o.id != id && o.start < c.start + 1e-6).map(|o| o.end()).fold(0.0, f64::max);
        let next = tr.clips.iter().filter(|o| o.id != id && o.start >= c.start - 1e-6 && o.start > prev).map(|o| o.start).fold(f64::MAX, f64::min);
        let cm = &mut self.tracks[ti].clips[ci];
        cm.start = cm.start.max(prev);
        if next < f64::MAX && cm.start > next - min {
            cm.start = (next - min).max(prev);
        }
        let mut max_dur = next - cm.start;
        if let Some(md) = media_max {
            max_dur = max_dur.min(md);
        }
        cm.duration = cm.duration.min(max_dur).max(min.min(max_dur.max(0.0)));
        // transitions in + out must fit in the clip (trims, splits, speed)
        let d = cm.duration as f32;
        let tin = cm.trans_in.map(|t| t.duration).unwrap_or(0.0);
        let tout = cm.trans_out.map(|t| t.duration).unwrap_or(0.0);
        if tin + tout > d && tin + tout > 0.0 {
            let k = d / (tin + tout);
            if let Some(t) = &mut cm.trans_in {
                t.duration *= k;
            }
            if let Some(t) = &mut cm.trans_out {
                t.duration *= k;
            }
        }
        self.tracks[ti].sort();
    }
}

/// Snapshot-based undo history.
#[derive(Default)]
pub struct History {
    undo: std::collections::VecDeque<Project>,
    redo: Vec<Project>,
}

impl History {
    pub fn push(&mut self, before: Project) {
        if self.undo.back() == Some(&before) {
            return;
        }
        self.undo.push_back(before);
        if self.undo.len() > 200 {
            self.undo.pop_front();
        }
        self.redo.clear();
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn undo(&mut self, current: &mut Project) -> bool {
        if let Some(p) = self.undo.pop_back() {
            self.redo.push(std::mem::replace(current, p));
            true
        } else {
            false
        }
    }
    pub fn redo(&mut self, current: &mut Project) -> bool {
        if let Some(p) = self.redo.pop() {
            self.undo.push_back(std::mem::replace(current, p));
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

/// The state arrow `i` of `sorted` (arrows by start time) starts from: the
/// arrows before it have all finished by then.
fn start_state(sorted: &[crate::motion::Anim], i: usize) -> crate::motion::AnimState {
    use crate::motion::AnimState;
    let prev = if i == 0 { AnimState::default() } else { sorted[i - 1].to };
    let a = &sorted[i];
    let n = a.norm;
    // (an overshooting ease can have reached above 1; exactly 1 is the one
    // value the start can't be recovered from: the arrow is at its end)
    if n == 0.0 || (1.0 - n).abs() < 1e-6 {
        return prev;
    }
    // a 0.7.4 arrow: it eases from `prev` along the part of its curve after
    // `norm`; the state the whole curve started from is
    let back = |p: f32, t: f32| (p - n * t) / (1.0 - n);
    AnimState { scale: back(prev.scale, a.to.scale), dx: back(prev.dx, a.to.dx), dy: back(prev.dy, a.to.dy), rot: back(prev.rot, a.to.rot), opacity: back(prev.opacity, a.to.opacity) }
}

/// Turn arrows cut by 0.7.4 (`norm`) into the exact `from` form, so they
/// evaluate without dividing by what was left of the ease.
fn upgrade_cut_arrows(anims: &mut [crate::motion::Anim]) {
    if !anims.iter().any(|a| a.norm != 0.0 && a.from.is_none()) {
        return;
    }
    let mut order: Vec<usize> = (0..anims.len()).collect();
    order.sort_by(|&a, &b| anims[a].start.total_cmp(&anims[b].start));
    let sorted: Vec<crate::motion::Anim> = order.iter().map(|&i| anims[i]).collect();
    for (pos, &i) in order.iter().enumerate() {
        let a = &sorted[pos];
        if a.norm != 0.0 && a.from.is_none() && (1.0 - a.norm).abs() >= 1e-6 {
            anims[i].from = Some(start_state(&sorted, pos));
            anims[i].norm = 0.0;
        }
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
            cursor_layer: false,
        });
        let c = p.make_clip(ClipContent::Media { media_id: 999 }, 0.0, dur);
        let id = c.id;
        p.place_clip(c, 0);
        (p, id)
    }

    fn arrow(id: u64, start: f64, duration: f64, ease: crate::motion::Ease, scale: f32) -> crate::motion::Anim {
        crate::motion::Anim { id, kind: crate::motion::AnimKind::Custom, start, duration, ease, to: crate::motion::AnimState { scale, ..Default::default() }, phase: 0.0, norm: 0.0, from: None }
    }

    #[test]
    fn cut_keeps_blocked_arrows_and_their_progress() {
        use crate::motion::{Ease, anim_state};
        // A 0–4 s → scale 2, B 1–11 s → scale 0.5 (blocked until A ends)
        let (mut p, id) = proj_with_clip(20.0);
        p.clip_mut(id).unwrap().anims = vec![arrow(1, 0.0, 4.0, Ease::Linear, 2.0), arrow(2, 1.0, 10.0, Ease::Linear, 0.5)];
        let whole = p.clip(id).unwrap().anims.clone();
        assert!((anim_state(&whole, 5.0).scale - 1.4).abs() < 1e-4);
        for cut in [0.5, 2.0, 3.5, 4.5, 6.0] {
            let (mut q, qid) = (p.clone(), id);
            let r = q.split_clip(qid, cut).unwrap();
            let right = q.clip(r).unwrap();
            for t in [cut + 0.01, 4.0, 5.0, 7.0, 10.0, 12.0] {
                if t < cut {
                    continue;
                }
                let want = anim_state(&whole, t).scale;
                let got = anim_state(&right.anims, t - cut).scale;
                assert!((want - got).abs() < 1e-3, "cut {cut} t {t}: {want} vs {got}");
            }
        }
    }

    /// Note 3 of re-review #8: every curve, cut anywhere (also exactly where
    /// a bounce or elastic touches its end value), twice, keeps its shape.
    #[test]
    fn cuts_keep_every_ease_exactly() {
        use crate::motion::{Ease, anim_state};
        let mut cuts: Vec<f64> = (1..100).map(|i| i as f64 * 0.1).collect();
        // bounce touches 1 at x = 1/2.75, 2/2.75; elastic at x = 0.075 + 0.15k
        cuts.extend([1.0 / 2.75 * 10.0, 2.0 / 2.75 * 10.0, 0.75, 2.25, 3.75]);
        for ease in Ease::ALL {
            for &cut in &cuts {
                let (mut p, id) = proj_with_clip(20.0);
                let mut a2 = arrow(2, 12.0, 3.0, Ease::Out, 0.5);
                a2.to.rot = 30.0;
                p.clip_mut(id).unwrap().anims = vec![arrow(1, 0.0, 10.0, ease, 3.0), a2];
                let whole = p.clip(id).unwrap().anims.clone();
                let r = p.split_clip(id, cut).unwrap();
                let second = (cut + 20.0) / 2.0;
                let r2 = p.split_clip(r, second).unwrap();
                let (right, last) = (p.clip(r).unwrap().anims.clone(), p.clip(r2).unwrap().anims.clone());
                for i in 0..=200 {
                    let t = i as f64 * 0.1;
                    let want = anim_state(&whole, t);
                    let got = if t < cut {
                        continue;
                    } else if t < second {
                        anim_state(&right, t - cut)
                    } else {
                        anim_state(&last, t - second)
                    };
                    assert!((want.scale - got.scale).abs() < 1e-3 && (want.rot - got.rot).abs() < 1e-2, "{ease:?} cut {cut} t {t}: {want:?} vs {got:?}");
                }
            }
        }
    }

    /// A 0.7.4 project has `norm` on arrows cut then; cutting them again
    /// converts them and keeps the curve.
    #[test]
    fn arrows_cut_by_0_7_4_still_cut_right() {
        use crate::motion::{Ease, anim_state};
        let (mut p, id) = proj_with_clip(20.0);
        let whole = vec![arrow(1, 0.0, 10.0, Ease::In, 3.0)];
        // what 0.7.4 wrote for a cut at 4 s
        let k: f32 = 0.4;
        let n = Ease::In.apply(k);
        let bake = crate::motion::Anim { id: 9, kind: crate::motion::AnimKind::Custom, start: 0.0, duration: 0.0, ease: Ease::Linear, to: anim_state(&whole, 4.0), phase: 0.0, norm: 0.0, from: None };
        let mut old = arrow(1, 0.0, 6.0, Ease::In, 3.0);
        old.phase = k;
        old.norm = n;
        p.clip_mut(id).unwrap().anims = vec![bake, old];
        let r = p.split_clip(id, 3.0).unwrap();
        let right = p.clip(r).unwrap().anims.clone();
        assert!(right.iter().all(|a| a.norm == 0.0));
        for t in [7.0, 8.0, 9.5, 12.0] {
            let want = anim_state(&whole, t).scale;
            let got = anim_state(&right, t - 7.0).scale;
            assert!((want - got).abs() < 1e-3, "t {t}: {want} vs {got}");
        }
    }

    /// Note 1 of re-review #8: hand-edited arrow and move values are tamed.
    #[test]
    fn validate_tames_cut_state() {
        use crate::motion::{Ease, anim_state};
        let (mut p, id) = proj_with_clip(10.0);
        {
            let c = p.clip_mut(id).unwrap();
            // a norm that doesn't belong to its arrow, and a broken phase
            let mut a = arrow(1, 0.0, 4.0, Ease::Linear, 2.0);
            a.norm = 1.5;
            a.phase = f32::NAN;
            c.anims = vec![a];
            c.move_span = [0.8, 0.2];
        }
        p.validate();
        let c = p.clip(id).unwrap();
        assert_eq!((c.anims[0].phase, c.anims[0].norm), (0.0, 0.0));
        assert_eq!(c.move_span, [0.0, 1.0]);
        // it's an ordinary linear arrow 1 → 2 over 4 s again: exact values
        for (t, want) in [(0.0, 1.0), (1.0, 1.25), (2.0, 1.5), (4.0, 2.0), (6.0, 2.0)] {
            let got = anim_state(&c.anims, t).scale;
            assert!((got - want).abs() < 1e-5, "t {t}: {got} vs {want}");
        }
    }

    /// H1 from re-review #12: projects saved by 0.7.4 with an overshooting
    /// arrow (Back, Elastic) cut mid-way: their `norm` is above 1, and they
    /// must load (and cut again) on the original curve.
    #[test]
    fn overshooting_arrows_cut_by_0_7_4_survive_loading() {
        use crate::motion::{Anim, AnimKind, Ease, anim_state};
        for ease in [Ease::Back, Ease::Elastic, Ease::Bounce, Ease::InOut] {
            for cut in [2.0f64, 5.0, 7.5] {
                let whole = vec![arrow(1, 0.0, 10.0, ease, 3.0)];
                // exactly what 0.7.4 wrote for the right piece of a cut
                let k = (cut / 10.0) as f32;
                let bake = Anim { id: 9, kind: AnimKind::Custom, start: 0.0, duration: 0.0, ease: Ease::Linear, to: anim_state(&whole, cut), phase: 0.0, norm: 0.0, from: None };
                let mut old = arrow(1, 0.0, 10.0 - cut, ease, 3.0);
                old.phase = k;
                old.norm = ease.apply(k);
                let (mut p, id) = proj_with_clip(20.0);
                p.clip_mut(id).unwrap().anims = vec![bake, old];
                // what 0.7.4 showed, before and after loading
                let before: Vec<f32> = (0..=40).map(|i| anim_state(&p.clip(id).unwrap().anims, i as f64 * 0.25).scale).collect();
                // through a save and load
                let json = serde_json::to_string(&p).unwrap();
                let mut q: Project = serde_json::from_str(&json).unwrap();
                q.validate();
                let loaded = q.clip(id).unwrap().anims.clone();
                for (i, b) in before.iter().enumerate() {
                    let t = i as f64 * 0.25;
                    let want = anim_state(&whole, t + cut).scale;
                    let got = anim_state(&loaded, t).scale;
                    assert!((b - want).abs() < 1e-3, "{ease:?} cut {cut}: 0.7.4 itself differs at {t}");
                    assert!((got - want).abs() < 1e-3, "{ease:?} cut {cut} t {t}: {got} vs {want}");
                }
                // and a second cut, now
                let r = q.split_clip(id, 1.5).unwrap();
                let again = q.clip(r).unwrap().anims.clone();
                for i in 0..=30 {
                    let t = i as f64 * 0.25;
                    let want = anim_state(&whole, t + cut + 1.5).scale;
                    let got = anim_state(&again, t).scale;
                    assert!((got - want).abs() < 1e-3, "{ease:?} cut {cut}, then 1.5, t {t}: {got} vs {want}");
                }
            }
        }
    }

    #[test]
    fn cut_through_an_eased_arrow_follows_the_curve() {
        use crate::motion::{Ease, anim_state};
        let (mut p, id) = proj_with_clip(20.0);
        p.clip_mut(id).unwrap().anims = vec![arrow(1, 0.0, 10.0, Ease::In, 3.0)];
        let whole = p.clip(id).unwrap().anims.clone();
        assert!((anim_state(&whole, 6.0).scale - 1.432).abs() < 1e-3);
        let r = p.split_clip(id, 4.0).unwrap();
        let right = p.clip(r).unwrap();
        for t in [4.0, 5.0, 6.0, 8.0, 10.0, 15.0] {
            let want = anim_state(&whole, t).scale;
            let got = anim_state(&right.anims, t - 4.0).scale;
            assert!((want - got).abs() < 1e-3, "t {t}: {want} vs {got}");
        }
        // cut again inside the piece: still on the curve
        let r2 = p.split_clip(r, 7.0).unwrap();
        let again = p.clip(r2).unwrap();
        assert!((anim_state(&again.anims, 1.0).scale - anim_state(&whole, 8.0).scale).abs() < 1e-3);
    }

    /// Every piece of a split / cut / trimmed clip shows exactly what the
    /// whole clip showed at that moment (M2b from re-review #8: not just at
    /// the ends; a piece used to ease in and out on its own).
    #[test]
    fn split_keeps_a_start_to_end_move_continuous() {
        let mk = || {
            let (mut p, id) = proj_with_clip(10.0);
            let c = p.clip_mut(id).unwrap();
            c.xform = Xform { cx: 0.0, cy: 100.0, scale: 1.0, rotation: 0.0 };
            c.end_xform = Some(Xform { cx: 1000.0, cy: 500.0, scale: 3.0, rotation: 90.0 });
            (p, id)
        };
        let close = |a: Xform, b: Xform, what: &str| {
            assert!((a.cx - b.cx).abs() < 0.05 && (a.cy - b.cy).abs() < 0.05 && (a.scale - b.scale).abs() < 1e-4 && (a.rotation - b.rotation).abs() < 0.01, "{what}: {a:?} vs {b:?}");
        };
        let samples: Vec<f64> = (0..=200).map(|i| i as f64 * 0.05).collect();
        let (p0, id) = mk();
        let whole = p0.clip(id).unwrap().clone();
        // the reviewers' numbers
        assert!((whole.base_xform_at(6.0).scale - 2.296).abs() < 1e-3);
        // split at 5, then the right piece again at 7.3
        let (mut p, id) = mk();
        let r = p.split_clip(id, 5.0).unwrap();
        let r2 = p.split_clip(r, 7.3).unwrap();
        for &t in &samples {
            let c = [id, r, r2].into_iter().map(|i| p.clip(i).unwrap()).find(|c| t >= c.start && t <= c.end()).unwrap();
            close(c.base_xform_at(t), whole.base_xform_at(t), &format!("split, t {t}"));
        }
        // speed through the cut: the same on both sides
        let v = |c: &Clip, t: f64| (c.base_xform_at(t + 0.01).cx - c.base_xform_at(t - 0.01).cx) / 0.02;
        let (l, rc) = (p.clip(id).unwrap(), p.clip(r).unwrap());
        assert!((v(l, 4.99) - v(&whole, 4.99)).abs() < 1.0 && (v(rc, 5.01) - v(&whole, 5.01)).abs() < 1.0);
        // cut_range: 2–5 s removed without ripple, kept parts stay put
        let (mut p, _) = mk();
        p.cut_range(2.0, 5.0, false);
        for &t in &samples {
            if let Some(c) = p.tracks[0].clips.iter().find(|c| t >= c.start && t <= c.end()) {
                close(c.base_xform_at(t), whole.base_xform_at(t), &format!("cut_range, t {t}"));
            }
        }
        // cut_range with ripple: the right part shows the source from 5 s on
        let (mut p, _) = mk();
        p.cut_range(2.0, 5.0, true);
        let right = p.tracks[0].clips.iter().find(|c| c.start == 2.0).unwrap().clone();
        for &t in &samples {
            if t >= 5.0 {
                close(right.base_xform_at(t - 3.0), whole.base_xform_at(t), &format!("ripple, t {t}"));
            }
        }
        // trims (the timeline drag uses the same helper from the clip as it
        // was when the drag began): head to 3 s, tail to 8 s
        let mut head = whole.clone();
        head.start = 3.0;
        head.duration = 7.0;
        head.set_piece_of(&whole, 3.0, 10.0);
        let mut tail = whole.clone();
        tail.duration = 8.0;
        tail.set_piece_of(&whole, 0.0, 8.0);
        for &t in &samples {
            if t >= 3.0 {
                close(head.base_xform_at(t), whole.base_xform_at(t), &format!("head trim, t {t}"));
            }
            if t <= 8.0 {
                close(tail.base_xform_at(t), whole.base_xform_at(t), &format!("tail trim, t {t}"));
            }
        }
        // trimming back out to full length gives the original back
        let mut back = whole.clone();
        back.set_piece_of(&whole, 0.0, 10.0);
        assert_eq!((back.xform, back.end_xform, back.move_span), (whole.xform, whole.end_xform, whole.move_span));
        // and the span survives a save
        let json = serde_json::to_string(p.clip(r2).unwrap_or(&head)).unwrap();
        let again: Clip = serde_json::from_str(&json).unwrap();
        assert_eq!(again.move_span, head.move_span);
        // clips from before move_span load as the full curve
        assert!(!serde_json::to_string(&whole).unwrap().contains("move_span"));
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
    fn review_regressions() {
        // M3: a clip at negative time must not end up overlapping
        let (mut p, _) = proj_with_clip(5.0);
        p.tracks[0].clips[0].start = 1.0;
        let mut c = p.make_clip(ClipContent::Media { media_id: 999 }, -3.0, 3.5);
        c.start = -3.0;
        let ti = p.place_clip(c, 0);
        assert_ne!(ti, 0, "overlapping clip must go to another track");
        // stale fades after cut_range (tail trim)
        let (mut p, id) = proj_with_clip(10.0);
        p.clip_mut(id).unwrap().fade_out = 3.0;
        p.cut_range(2.0, 10.0, false);
        assert_eq!(p.tracks[0].clips[0].fade_out, 0.0);
        // validate: hostile numbers and paths
        let (mut p, id) = proj_with_clip(10.0);
        p.width = 0;
        p.fps = 0;
        p.next_id = u64::MAX;
        p.media[0].path = "https://example.com/x.mp3".into();
        p.clip_mut(id).unwrap().speed = 0.0;
        let mut dup = p.clip(id).unwrap().clone();
        dup.start = 1.0;
        p.tracks[0].clips.push(dup);
        let notes = p.validate();
        assert!(notes.iter().any(|n| n.contains("overlapping")), "{notes:?}");
        assert!(p.width >= 16 && p.fps >= 1 && p.next_id < u64::MAX / 2);
        assert!(!crate::media::is_safe_media_path(&p.media[0].path), "URL media must never be considered readable");
        assert!(p.clip(id).unwrap().speed >= 0.1);
        let ids: std::collections::HashSet<_> = p.tracks.iter().flat_map(|t| t.clips.iter().map(|c| c.id)).collect();
        assert_eq!(ids.len(), 2, "duplicate clip id must be renumbered");
        for t in &p.tracks {
            for w in t.clips.windows(2) {
                assert!(w[1].start >= w[0].end() - 1e-9);
            }
        }
        // split never leaves a clip shorter than one frame
        let (mut p, id) = proj_with_clip(10.0);
        assert!(p.split_clip(id, 10.0 - 0.02).is_none());
        // fix_clip keeps a clip inside its gap
        let (mut p, id) = proj_with_clip(4.0);
        let c2 = p.make_clip(ClipContent::Media { media_id: 999 }, 5.0, 2.0);
        p.place_clip(c2, 0);
        p.clip_mut(id).unwrap().duration = 9.0;
        p.fix_clip(id);
        assert!(p.clip(id).unwrap().end() <= 5.0 + 1e-9);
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

#[cfg(test)]
mod edit_tests {
    use super::*;

    /// A recording: picture, microphone (20 ms later) and system sound.
    fn recording() -> (Project, [Id; 3]) {
        let mut p = Project::default();
        let mut ids = [0; 3];
        let link = p.new_id();
        p.add_track();
        for (i, (kind, start)) in [(MediaKind::Video, 0.0), (MediaKind::Audio, 0.02), (MediaKind::Audio, 0.0)].into_iter().enumerate() {
            let id = p.new_id();
            p.media.push(MediaItem { id, path: format!("/r/{i}").into(), kind, duration: 20.0, width: 1920, height: 1080, has_audio: i > 0, cursor_log: None, cursor_layer: false });
            let mut c = p.make_clip(ClipContent::Media { media_id: id }, start, 20.0);
            c.link = link;
            ids[i] = c.id;
            p.tracks[i].clips.push(c);
        }
        (p, ids)
    }

    /// Where each source's moment `src` is on the timeline.
    fn when(p: &Project, src: f64) -> Vec<Option<f64>> {
        p.tracks.iter().map(|t| t.clips.iter().find(|c| c.src_in <= src && src < c.src_in + c.src_len()).map(|c| c.start + (src - c.src_in) / c.speed)).collect()
    }

    fn together(p: &Project) {
        for s in [0.5, 4.0, 8.0, 12.0, 19.0] {
            let w = when(p, s);
            let v = w[0];
            for (i, a) in w.iter().enumerate() {
                match (v, a) {
                    (Some(v), Some(a)) => assert!((a - v - if i == 1 { 0.02 } else { 0.0 }).abs() < 0.021, "second {s}: picture at {v}, track {i} at {a}"),
                    (None, None) => {}
                    _ => panic!("second {s} is gone from one track only: {w:?}"),
                }
            }
        }
    }

    #[test]
    fn a_recording_is_cut_and_moved_as_one() {
        let (mut p, ids) = recording();
        // S twice around a mistake, Shift+Del
        let b = p.split_linked(ids[0], 6.0).unwrap();
        let c = p.split_linked(b, 10.0).unwrap();
        assert_eq!(p.linked(b).len(), 2);
        p.ripple_delete_linked(b);
        together(&p);
        assert!(when(&p, 8.0).iter().all(|w| w.is_none()));
        assert!((when(&p, 12.0)[0].unwrap() - 8.0).abs() < 1e-6);
        // the last part moves away with its sound
        assert!(p.move_linked(c, 9.0, 0));
        together(&p);
        // and not where only the picture has room
        let mut block = p.make_clip(ClipContent::Text(TextAnn::default()), 30.0, 5.0);
        block.id = p.new_id();
        p.tracks[2].clips.push(block);
        let before = p.clone();
        assert!(!p.move_linked(c, 28.0, 0));
        assert!(p == before);
        // on its own after unlinking
        p.unlink(c);
        assert!(p.move_linked(c, 28.0, 0));
        // a clip without a recording ripples its own track only
        let (mut p, ids) = recording();
        p.unlink(ids[0]);
        let b = p.split_linked(ids[0], 6.0).unwrap();
        p.ripple_delete_linked(b);
        assert_eq!(p.tracks[1].clips.len(), 1);
    }

    /// Trying other canvas sizes and coming back changes nothing.
    #[test]
    fn canvas_sizes_leave_no_trace() {
        let (mut p, ids) = recording();
        let mut t = p.make_clip(ClipContent::Text(TextAnn { caption: true, wrap: caption_wrap(1920, 1.0, 12.0), padding: 12.0, ..Default::default() }), 1.0, 2.0);
        t.xform.cy = 950.0;
        t.id = p.new_id();
        p.tracks[1].clips.clear();
        p.tracks[1].clips.push(t);
        let z = p.new_id();
        p.zooms.push(ZoomKey { id: z, time: 1.0, ramp: 1.0, scale: 2.0, cx: 100.0, cy: 1000.0, auto: false });
        let start = p.clone();
        for way in [vec![(1080, 1920)], vec![(1080, 1080), (1080, 1920)], vec![(3840, 1080), (3840, 2160)], vec![(1000, 1080), (640, 360), (2560, 1080)]] {
            let mut q = start.clone();
            for (w, h) in way.iter().copied().chain([(1920, 1080)]) {
                q.resize_canvas(w, h);
            }
            for (a, b) in q.tracks.iter().flat_map(|t| &t.clips).zip(start.tracks.iter().flat_map(|t| &t.clips)) {
                assert!((a.xform.cx - b.xform.cx).abs() < 0.1 && (a.xform.cy - b.xform.cy).abs() < 0.1 && (a.xform.scale - b.xform.scale).abs() < 1e-3, "{way:?}: {:?} {:?}", a.xform, b.xform);
            }
            assert!((q.zooms[0].cx - 100.0).abs() < 0.1 && (q.zooms[0].cy - 1000.0).abs() < 0.1);
        }
        // typing 3840, then 2160 is the same as choosing 4K
        let (mut a, mut b) = (start.clone(), start.clone());
        a.resize_canvas(3840, 1080);
        a.resize_canvas(3840, 2160);
        b.resize_canvas(3840, 2160);
        let s = |p: &Project| p.clip(ids[0]).unwrap().xform.scale;
        assert!((s(&a) - 2.0).abs() < 1e-3 && (s(&a) - s(&b)).abs() < 1e-3);
        // a caption fits the tall canvas
        a.resize_canvas(1080, 1920);
        let c = a.tracks[1].clips.iter().find(|c| matches!(&c.content, ClipContent::Text(_))).unwrap();
        let ClipContent::Text(t) = &c.content else { panic!() };
        assert!((t.wrap + 2.0 * t.padding) * c.xform.scale <= 1080.0 * 0.91);
    }

    /// Making room right after a clip began moves all of it.
    #[test]
    fn a_gap_next_to_an_edge_keeps_everything_together() {
        let (mut p, _) = recording();
        p.insert_gap(0.03, 3.0);
        let w = when(&p, 5.0);
        assert!((w[0].unwrap() - 8.0).abs() < 0.04 && (w[1].unwrap() - w[0].unwrap() - 0.02).abs() < 0.021 && (w[2].unwrap() - 8.0).abs() < 0.04, "{w:?}");
    }

    #[test]
    fn a_split_title_goes_on_typing() {
        let mut p = Project::default();
        let c = p.make_clip(ClipContent::Text(TextAnn { typewriter: 4.0, ..Default::default() }), 0.0, 8.0);
        let id = c.id;
        p.tracks[0].clips.push(c);
        let r = p.split_clip(id, 1.5).unwrap();
        let r2 = p.split_clip(r, 2.5).unwrap();
        let typed = |p: &Project, id: Id| if let ClipContent::Text(t) = &p.clip(id).unwrap().content { t.typed } else { -1.0 };
        assert_eq!((typed(&p, id), typed(&p, r), typed(&p, r2)), (0.0, 1.5, 2.5));
    }

    /// Two arrows that overlap: no standstill, no jump, and both arrive.
    #[test]
    fn overlapping_arrows_flow_into_each_other() {
        use crate::motion::*;
        let a = |id, start, to| Anim { id, kind: AnimKind::Custom, start, duration: 1.0, ease: Ease::Linear, to, phase: 0.0, norm: 0.0, from: None };
        let big = AnimState { scale: 2.0, ..Default::default() };
        let v = vec![a(1, 1.0, big), a(2, 1.5, AnimState { dx: 100.0, ..big })];
        let mut last = anim_state(&v, 1.5);
        for i in 1..=120 {
            let s = anim_state(&v, 1.5 + i as f64 / 100.0);
            assert!((s.dx - last.dx).abs() < 3.0 && (s.scale - last.scale).abs() < 0.05, "a jump at {}: {last:?} {s:?}", 1.5 + i as f64 / 100.0);
            last = s;
        }
        assert!(anim_state(&v, 1.75).dx > 10.0, "stands still");
        assert!((last.dx - 100.0).abs() < 0.1 && (last.scale - 2.0).abs() < 1e-3);
    }

    #[test]
    fn projects_of_newer_versions_say_so() {
        let f = std::env::temp_dir().join(format!("camtux-newer-{}.camtux", std::process::id()));
        std::fs::write(&f, r#"{"version": 99, "app": "2.0.0", "tracks": "something new"}"#).unwrap();
        let e = Project::load(&f).unwrap_err().to_string();
        assert!(e.contains("newer version of CamTux (2.0.0)"), "{e}");
        std::fs::write(&f, r#"{"version": 1, "width": 19"#).unwrap();
        assert!(Project::load(&f).unwrap_err().to_string().contains("damaged"));
        let _ = std::fs::remove_file(&f);
    }
}
