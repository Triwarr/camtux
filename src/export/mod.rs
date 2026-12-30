//! Making a video or sound file of the timeline: the job, what it says on the way, and
//! giving the finished file its name.

mod clicks;
mod drawing;
mod encoder;
mod heard;
mod mix;
mod presets;
mod video;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod click_tests;
#[cfg(test)]
mod heard_tests;

pub use clicks::*;
#[cfg(any(windows, test))]
pub use encoder::card_for_its_own;
pub use encoder::{Engines, card_for_screen, hardware};
use encoder::Engine;
pub use heard::*;
pub use mix::*;
pub use presets::*;
pub use video::*;

use crate::media;
use crate::model::*;
#[cfg(test)]
use crate::render::Renderer;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

/// ffmpeg's major version (0 if unknown).
pub fn ffmpeg_major() -> u32 {
    static V: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        let out = crate::proc::command("ffmpeg").arg("-version").stdin(Stdio::null()).output();
        let s = out.map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
        s.split_whitespace()
            .nth(2)
            .map(|v| v.trim_start_matches('n'))
            .and_then(|v| v.split(|c: char| !c.is_ascii_digit()).next().and_then(|d| d.parse().ok()))
            .unwrap_or(8)
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ExportKind {
    Mp4 { crf: u32 },
    /// An MP4 that is no larger than this.
    Fit { bytes: u64 },
    WebM { crf: u32 },
    Gif { fps: u32 },
    Mp3 { kbps: u32 },
    M4a { kbps: u32 },
    Ogg { kbps: u32 },
    Flac,
    Wav,
}

impl ExportKind {
    pub fn is_video(self) -> bool {
        matches!(self, ExportKind::Mp4 { .. } | ExportKind::Fit { .. } | ExportKind::WebM { .. } | ExportKind::Gif { .. })
    }
    pub fn ext(self) -> &'static str {
        match self {
            ExportKind::Mp4 { .. } | ExportKind::Fit { .. } => "mp4",
            ExportKind::WebM { .. } => "webm",
            ExportKind::Gif { .. } => "gif",
            ExportKind::Mp3 { .. } => "mp3",
            ExportKind::M4a { .. } => "m4a",
            ExportKind::Ogg { .. } => "ogg",
            ExportKind::Flac => "flac",
            ExportKind::Wav => "wav",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            ExportKind::Mp4 { .. } | ExportKind::Fit { .. } => "MP4 video",
            ExportKind::WebM { .. } => "WebM video",
            ExportKind::Gif { .. } => "Animated GIF",
            ExportKind::Mp3 { .. } => "MP3 audio",
            ExportKind::M4a { .. } => "M4A (AAC) audio",
            ExportKind::Ogg { .. } => "OGG Vorbis audio",
            ExportKind::Flac => "FLAC audio",
            ExportKind::Wav => "WAV audio",
        }
    }
}

#[derive(Clone)]
pub struct ExportJob {
    pub progress: Arc<AtomicU32>, // 0..=1000
    pub cancel: Arc<AtomicBool>,
    pub result: Arc<Mutex<Option<Result<PathBuf, String>>>>,
    /// What it is doing now, in a few words.
    pub stage: Arc<Mutex<&'static str>>,
    pub out: PathBuf,
    /// Who may make the H.264, and who does.
    pub engines: Engines,
    pub made_by: Arc<Mutex<&'static str>>,
    began: std::time::Instant,
    ended: Arc<Mutex<Option<f64>>>,
    #[cfg(test)]
    pub(super) force: Option<encoder::Engine>,
}

impl ExportJob {
    pub fn new(out: PathBuf) -> Self {
        Self {
            progress: Arc::new(AtomicU32::new(0)),
            cancel: Arc::new(AtomicBool::new(false)),
            result: Arc::new(Mutex::new(None)),
            stage: Default::default(),
            out,
            engines: Engines::Software,
            made_by: Default::default(),
            began: std::time::Instant::now(),
            ended: Default::default(),
            #[cfg(test)]
            force: None,
        }
    }
    fn say(&self, what: &'static str) {
        if let Ok(mut s) = self.stage.lock() {
            *s = what;
        }
    }
    fn at(&self, share: f64) {
        self.progress.store((share.clamp(0.0, 1.0) * 1000.0) as u32, Ordering::Relaxed);
    }
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
    /// How long it took, in seconds.
    pub fn took(&self) -> f64 {
        self.ended.lock().ok().and_then(|e| *e).unwrap_or_else(|| self.began.elapsed().as_secs_f64())
    }
    pub fn fraction(&self) -> f32 {
        self.progress.load(Ordering::Relaxed) as f32 / 1000.0
    }
}

/// `scale` is the output size as a fraction of the project size (video only).
pub fn start_export(p: Project, out: PathBuf, kind: ExportKind, range: Option<(f64, f64)>, scale: f32, loudness: Option<f32>, engines: Engines) -> ExportJob {
    let job = ExportJob { engines, ..ExportJob::new(out.clone()) };
    let j = job.clone();
    std::thread::spawn(move || {
        let from = std::time::Instant::now();
        crate::log::note(format!("export starts: {} of {:.0} s, {}×{} at {} fps", kind.ext(), range.map_or(p.duration(), |r| r.1 - r.0), (p.width as f32 * scale) as u32, (p.height as f32 * scale) as u32, p.fps));
        let r = export_to(&p, &out, kind, range, scale, loudness, &j);
        crate::log::note(format!("export {} after {:.0} s", if r.is_ok() { "done" } else if j.cancelled() { "cancelled" } else { "failed" }, from.elapsed().as_secs_f64()));
        // (cancelled when it was just finished: it is finished)
        let r = if r.is_err() && j.cancelled() { Err(CANCELLED.into()) } else { r };
        if let Ok(mut e) = j.ended.lock() {
            *e = Some(from.elapsed().as_secs_f64());
        }
        if let Ok(mut g) = j.result.lock() {
            *g = Some(r);
        }
    });
    job
}

/// Refuse to overwrite any of the project's own media, render into a hidden
/// temporary file next to the target, and only replace the target once the
/// export has fully succeeded. Panics inside the export become errors.
pub fn export_to(
    p: &Project,
    out: &std::path::Path,
    kind: ExportKind,
    range: Option<(f64, f64)>,
    scale: f32,
    loudness: Option<f32>,
    job: &ExportJob,
) -> Result<PathBuf, String> {
    let canon = |q: &std::path::Path| std::fs::canonicalize(q).ok();
    if let Some(o) = canon(out)
        && p.media.iter().any(|m| canon(&m.path).as_ref() == Some(&o)) {
            return Err("That file is used in this project. Choose a different name so the original isn't overwritten.".into());
        }
    // find out now, not after an hour of work, that it can't be written there
    if out.exists()
        && let Err(e) = std::fs::OpenOptions::new().write(true).open(out)
    {
        return Err(format!("{} can't be replaced: {e}.\n\nIf it is open in another program (a video player, for example), close it there, or choose another name.", out.display()));
    }
    let name = out.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "export".into());
    let ext = out.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_else(|| kind.ext().into());
    let tmp = out.with_file_name(format!(".{name}.camtux-part.{ext}"));
    if let Err(e) = std::fs::File::create(&tmp) {
        return Err(format!("CamTux can't write in {}: {e}", out.parent().unwrap_or(out).display()));
    }
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_export(p, &tmp, kind, range, scale, loudness, job)));
    let r = match r {
        Ok(Ok(())) if !job.cancelled() => put_in_place(&tmp, out),
        Ok(Ok(())) => Err(CANCELLED.into()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(e) => {
            let why = e.downcast_ref::<String>().map(String::as_str).or_else(|| e.downcast_ref::<&str>().copied()).unwrap_or("no reason given");
            crate::log::note(format!("export broke off: {why}"));
            Err(format!("internal error while exporting: {why} (please report it)"))
        }
    };
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// Give a finished export its name. If the old file of that name can't be
/// replaced (on Windows: because a player has it open), the work isn't thrown
/// away: it gets the next free name.
fn put_in_place(tmp: &std::path::Path, out: &std::path::Path) -> Result<PathBuf, String> {
    let mut last = None;
    for _ in 0..10 {
        match crate::proc::rename(tmp, out) {
            Ok(()) => return Ok(out.to_path_buf()),
            Err(e) => last = Some(e),
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    let stem = out.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = out.extension().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    for n in 2..100 {
        let other = out.with_file_name(format!("{stem} ({n}).{ext}"));
        if !other.exists() && crate::proc::rename(tmp, &other).is_ok() {
            return Ok(other);
        }
    }
    Err(format!("could not move the export into place: {}", last.map(|e| e.to_string()).unwrap_or_default()))
}

/// A file that goes when this does.
pub struct TempFile(pub PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

pub fn temp_name(ext: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    media::cache_dir().join(format!("work-{}-{}.{ext}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)))
}

/// The timeline's sound from `from` to `to`, ready to be put into another
/// ffmpeg command: a graph as it is, or, with many clips, one file mixed
/// beforehand (a few clips at a time, each one whole, so effects have no
/// seams).
/// What an export that was called off says.
pub const CANCELLED: &str = "Export cancelled";

pub fn which(bin: &str) -> bool {
    crate::proc::on_path(bin)
}
