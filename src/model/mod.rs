//! A project: tracks, clips and what can be done with them. No drawing, no files but its own.
//! Everything here is plain data (serde), so projects save as JSON and undo is a simple stack
//! of snapshots.

mod annotation;
mod clip;
mod edits;
mod file;
mod history;
mod look;
mod transition;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod edit_tests;

pub use annotation::*;
pub use clip::*;
#[allow(unused_imports)]
pub use file::cut_text;
use file::*;
pub use edits::Closed;
pub use history::*;
pub use look::*;
pub use transition::*;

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
/// can't read. (3: groups of clips.)
pub const FORMAT: u32 = 3;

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

    /// When something new that lies on top of the video starts and how long it
    /// lasts: no longer than the video, which would go on with nothing in it.
    pub fn on_top(&self, start: f64, want: f64) -> (f64, f64) {
        let end = self.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.media_id().is_some()).map(|c| c.end()).fold(0.0, f64::max);
        let left = end - start;
        if left >= want || left < 0.05 {
            // (there is room, or it is meant to come after the video)
            return (start, want);
        }
        if left >= 1.0 {
            return (start, left);
        }
        // (too short to read: it begins a little earlier)
        let d = want.min(1.0).min(end);
        (end - d, d)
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

    /// Shortest allowed clip: one frame.
    pub fn min_len(&self) -> f64 {
        1.0 / self.fps.clamp(1, 240) as f64
    }
}
