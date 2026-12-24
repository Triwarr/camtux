//! Texts, shapes and callouts.

use super::*;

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

pub(super) fn d_tail() -> (f32, f32) {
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
    /// Drawn as the keys of a keyboard: "Ctrl+Shift+S" (see `keys`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub keycaps: bool,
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
            keycaps: false,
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

/// How wide a caption's lines may be, in its own units, to stay inside a
/// canvas `w` wide.
pub fn caption_wrap(w: u32, scale: f32, padding: f32) -> f32 {
    (w as f32 * 0.9 / scale.max(0.01) - padding * 2.0).max(40.0)
}
