//! What can be set for a clip: colours, sound effects, cursor effects.

use super::*;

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

pub(super) fn d_dim() -> f32 {
    0.6
}

pub(super) fn d_spot_r() -> f32 {
    170.0
}

pub(super) fn d_mag() -> f32 {
    2.0
}

pub(super) fn d_mag_r() -> f32 {
    120.0
}

pub(super) fn d_click_color() -> [u8; 4] {
    [255, 255, 255, 230]
}

pub(super) fn one32() -> f32 {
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
