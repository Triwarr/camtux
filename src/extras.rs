//! Editing extras: markers & chapters, captions (manual, SRT, automatic via
//! Whisper), auto-ducking, freeze frame, frame export, clipboard, autosave and
//! recent projects.

use crate::app::{App, fmt_time};
use crate::export;
use crate::media;
use crate::model::*;
use crate::render::Renderer;
use std::sync::atomic::Ordering;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

/// Pinned to a fixed revision so an upstream update can't change the file.
pub const WHISPER_MODEL_URL: &str =
    "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-base.bin";
/// SHA-256 of that file (Hugging Face LFS object id); the download is only
/// accepted if it matches.
pub const WHISPER_MODEL_SHA256: &str = "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe";

/// Run a background job, turning a panic into an error result.
fn guarded<T: Send + 'static>(tx: std::sync::mpsc::Sender<Result<T, String>>, f: impl FnOnce() -> Result<T, String> + Send + 'static) {
    std::thread::spawn(move || {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err("internal error".into()));
        let _ = tx.send(r);
    });
}

/// Time ranges (start, end) from a background job.
pub type RangesResult = Result<Vec<(f64, f64)>, String>;
/// Timed caption lines from a background job.
pub type CaptionsResult = Result<Vec<(f64, f64, String)>, String>;

/// A freeze frame waiting for its picture.
pub struct Freeze {
    /// The videos in the picture, and the moment of each that is wanted.
    pub clips: Vec<(Id, f64)>,
    pub main: Id,
    pub t: f64,
    pub secs: f64,
    pub rx: Receiver<Result<Vec<MediaItem>, String>>,
}

#[derive(Default)]
pub struct Jobs {
    pub captions: Option<(Box<Project>, Receiver<CaptionsResult>)>,
    pub duck: Option<(Id, Box<Project>, Receiver<RangesResult>)>,
    pub model_dl: Option<Receiver<Result<PathBuf, String>>>,
    pub png: Option<Receiver<Result<PathBuf, String>>>,
    pub freeze: Option<Freeze>,
    pub emoji_dl: Option<Receiver<Result<PathBuf, String>>>,
}

impl Jobs {
    pub fn busy(&self) -> bool {
        self.captions.is_some() || self.duck.is_some() || self.model_dl.is_some() || self.png.is_some() || self.freeze.is_some() || self.emoji_dl.is_some()
    }
}

pub fn config_dir() -> PathBuf {
    let d = dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("camtux");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Autosaves are written one at a time, in the background; one that was
/// started before the last save, close or discard is dropped.
static AUTOSAVE: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// Why the last autosave failed, until the window has shown it.
static AUTOSAVE_FAILED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

static AUTOSAVE_TURN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn whisper_model_path() -> PathBuf {
    if let Some(p) = std::env::var_os("CAMTUX_WHISPER_MODEL") {
        return PathBuf::from(p);
    }
    dirs::data_dir().unwrap_or_else(std::env::temp_dir).join("camtux").join("ggml-base.bin")
}

/// The speech recognition that CamTux gets by itself (whisper.cpp as one
/// program), as it is called in its release. None: there is none for this
/// kind of computer.
const SPEECH: Option<&str> = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    Some("speech-linux-x86_64")
} else if cfg!(all(windows, target_arch = "x86_64")) {
    Some("speech-windows-x64.exe")
} else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
    Some("speech-macos-x86_64")
} else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    Some("speech-macos-arm64")
} else {
    None
};

/// Where it is once it was downloaded.
fn speech_path() -> PathBuf {
    whisper_model_path().with_file_name(SPEECH.unwrap_or("speech"))
}

/// Can CamTux get everything for auto captions with one button?
pub fn can_get_speech() -> bool {
    SPEECH.is_some()
}

/// How much of a download is there, in MB.
pub fn speech_so_far() -> u64 {
    std::fs::metadata(whisper_model_path().with_extension("part")).map_or(0, |m| m.len() / 1_000_000)
}

/// Fetch a file, and keep it only if it is the right one.
fn fetch(url: &str, sum: &str, to: &std::path::Path) -> Result<(), String> {
    let tmp = to.with_extension("part");
    let mut c = crate::proc::command("curl");
    c.args(["-L", "--fail", "--silent", "--show-error", "--proto", "=https", "-o"]).arg(&tmp).arg(url);
    let r = match crate::system::run(c) {
        Err(e) => Err(format!("could not run curl: {e}")),
        Ok(o) if !o.status.success() => Err(format!("The download failed: {}", String::from_utf8_lossy(&o.stderr).trim())),
        Ok(_) if crate::proc::sha256_file(&tmp).as_deref() != Some(sum) => Err("What was downloaded isn't what it should be, so it was thrown away. Please try again later.".to_string()),
        Ok(_) => crate::proc::rename(&tmp, to).map(|_| ()).map_err(|e| e.to_string()),
    };
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// Which speech-to-text engine is installed, if any.
pub fn whisper_engine() -> Option<&'static str> {
    static C: Cached<Option<&'static str>> = Cached::new(|| {
        let own = speech_path().is_file().then_some("whisper-cli");
        own.or_else(|| ["whisper-cli", "whisper-cpp", "whisper"].into_iter().find(|b| export::which(b)))
    });
    C.get()
}

/// Something looked up on disk that panels ask for in every frame: the
/// answer is kept, and looked up again every few seconds in the background.
pub struct Cached<T: 'static> {
    look: fn() -> T,
    state: std::sync::Mutex<(Option<T>, Option<std::time::Instant>, bool)>,
}

impl<T: Copy + Send> Cached<T> {
    pub const fn new(look: fn() -> T) -> Self {
        Self { look, state: std::sync::Mutex::new((None, None, false)) }
    }

    pub fn get(&'static self) -> T {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(v) = s.0 else {
            let v = (self.look)();
            (s.0, s.1) = (Some(v), Some(std::time::Instant::now()));
            return v;
        };
        if !s.2 && s.1.is_none_or(|t| t.elapsed().as_secs() >= 3) {
            s.2 = true;
            std::thread::spawn(move || {
                let v = (self.look)();
                let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
                *s = (Some(v), Some(std::time::Instant::now()), false);
            });
        }
        v
    }
}

/// Subtitles from a .srt (or .vtt) file: times, and the text without its
/// formatting marks.
pub fn parse_srt(s: &str) -> Vec<(f64, f64, String)> {
    let ts = |x: &str| -> Option<f64> {
        let x = x.trim().replace(',', ".");
        // (.vtt leaves out the hours)
        x.split(':').try_fold(0.0, |t, p| Some(t * 60.0 + p.trim().parse::<f64>().ok()?))
    };
    let s = s.replace("\r\n", "\n").replace('\r', "\n");
    // a block ends at an empty line (one that may hold spaces)
    let mut blocks: Vec<Vec<&str>> = vec![vec![]];
    for l in s.lines() {
        if l.trim().is_empty() {
            blocks.push(vec![]);
        } else if let Some(b) = blocks.last_mut() {
            b.push(l);
        }
    }
    let mut out = vec![];
    for lines in blocks {
        let Some(i) = lines.iter().position(|l| l.contains("-->")) else { continue };
        let mut parts = lines[i].split("-->");
        let (Some(a), Some(b)) = (parts.next().and_then(ts), parts.next().and_then(|p| ts(p.split_whitespace().next().unwrap_or("")))) else { continue };
        let text = strip_marks(&lines[i + 1..].join("\n")).trim().to_string();
        if !text.is_empty() && b > a {
            out.push((a, b, text));
        }
    }
    out
}

/// Without `<i>`, `<font color=…>`, `{\an8}` and the like.
fn strip_marks(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find(['<', '{']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let mark = if let Some(name) = rest.strip_prefix('<') {
            let name = name.trim_start_matches('/');
            // (a "<" in a sentence, as in 2 < 3, is just that)
            rest.find('>').filter(|_| name.starts_with(|c: char| c.is_ascii_alphanumeric()))
        } else {
            rest.find('}').filter(|_| rest.starts_with("{\\"))
        };
        match mark {
            Some(e) => rest = &rest[e + 1..],
            None => {
                out.push_str(&rest[..1]);
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&nbsp;", " ")
}

/// A text file's contents: UTF-8, UTF-16, or the Western European encoding
/// older subtitle files use.
pub fn read_text(bytes: &[u8]) -> String {
    let wide = |b: &[u8], big: bool| {
        let u: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| if big { u16::from_be_bytes(*c) } else { u16::from_le_bytes(*c) }).collect();
        String::from_utf16_lossy(&u)
    };
    match bytes {
        [0xff, 0xfe, r @ ..] => wide(r, false),
        [0xfe, 0xff, r @ ..] => wide(r, true),
        [0xef, 0xbb, 0xbf, r @ ..] => String::from_utf8_lossy(r).to_string(),
        b => match std::str::from_utf8(b) {
            Ok(s) => s.to_string(),
            Err(_) => {
                // Windows-1252
                const HIGH: [char; 32] = [
                    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
                ];
                b.iter().map(|&c| if (0x80..0xa0).contains(&c) { HIGH[c as usize - 0x80] } else { c as char }).collect()
            }
        },
    }
}

pub fn to_srt(items: &[(f64, f64, String)]) -> String {
    let f = |t: f64| {
        let ms = (t.max(0.0) * 1000.0).round() as u64;
        format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, (ms / 60_000) % 60, (ms / 1000) % 60, ms % 1000)
    };
    items
        .iter()
        .enumerate()
        .map(|(i, (a, b, t))| format!("{}\n{} --> {}\n{}\n", i + 1, f(*a), f(*b), t))
        .collect::<Vec<_>>()
        .join("\n")
}

fn merge(mut v: Vec<(f64, f64)>, gap: f64) -> Vec<(f64, f64)> {
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = vec![];
    for (a, b) in v {
        if let Some(last) = out.last_mut()
            && a <= last.1 + gap {
                last.1 = last.1.max(b);
                continue;
            }
        out.push((a, b));
    }
    out
}

thread_local! {
    /// Tests: a private state folder for this thread (no process-wide env).
    pub static STATE_OVERRIDE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Seconds between autosaves, unless people choose something else: that much
/// work a crash can take at most.
pub const AUTOSAVE_SECS: u64 = 15;

/// What Whisper can be told is spoken, the most asked for first.
pub const SPOKEN: [(&str, &str); 45] = [
    ("en", "English"), ("es", "Spanish"), ("fr", "French"), ("de", "German"), ("pt", "Portuguese"), ("it", "Italian"), ("nl", "Dutch"), ("ru", "Russian"),
    ("uk", "Ukrainian"), ("pl", "Polish"), ("tr", "Turkish"), ("zh", "Chinese"), ("ja", "Japanese"), ("ko", "Korean"), ("ar", "Arabic"), ("hi", "Hindi"),
    ("af", "Afrikaans"), ("bn", "Bengali"), ("bg", "Bulgarian"), ("ca", "Catalan"), ("hr", "Croatian"), ("cs", "Czech"), ("da", "Danish"), ("et", "Estonian"),
    ("fi", "Finnish"), ("el", "Greek"), ("he", "Hebrew"), ("hu", "Hungarian"), ("is", "Icelandic"), ("id", "Indonesian"), ("lv", "Latvian"), ("lt", "Lithuanian"),
    ("ms", "Malay"), ("no", "Norwegian"), ("fa", "Persian"), ("ro", "Romanian"), ("sr", "Serbian"), ("sk", "Slovak"), ("sl", "Slovenian"), ("sv", "Swedish"),
    ("ta", "Tamil"), ("th", "Thai"), ("ur", "Urdu"), ("vi", "Vietnamese"), ("cy", "Welsh"),
];

impl App {
    // ------------------------------------------------------------ markers

    pub fn add_marker(&mut self) {
        let id = self.project.new_id();
        let n = self.project.markers.len() + 1;
        self.project.markers.push(Marker { id, time: self.playhead, name: format!("Marker {n}") });
        self.project.markers.sort_by(|a, b| a.time.total_cmp(&b.time));
    }

    pub fn jump_marker(&mut self, forward: bool) {
        let t = self.playhead;
        let target = if forward {
            self.project.markers.iter().map(|m| m.time).filter(|m| *m > t + 0.01).fold(f64::MAX, f64::min)
        } else {
            self.project.markers.iter().map(|m| m.time).filter(|m| *m < t - 0.01).fold(f64::MIN, f64::max)
        };
        if target.is_finite() && target != f64::MAX && target != f64::MIN {
            self.seek(target);
        }
    }

    /// "00:00 Intro" lines for a YouTube description.
    pub fn chapters_text(&self) -> String {
        let mut ms: Vec<&Marker> = self.project.markers.iter().collect();
        ms.sort_by(|a, b| a.time.total_cmp(&b.time));
        let mut lines = vec![];
        if ms.first().map(|m| m.time > 0.5).unwrap_or(true) {
            lines.push("0:00 Start".to_string());
        }
        for m in ms {
            let s = m.time.max(0.0) as u64;
            let ts = if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) };
            lines.push(format!("{ts} {}", m.name));
        }
        lines.join("\n")
    }

    // ------------------------------------------------------------ captions

    /// The Captions track, on top of everything there is between `start` and
    /// `end` (captions under the video can't be read).
    fn caption_track(&mut self, start: f64, end: f64) -> usize {
        let p = &mut self.project;
        match p.tracks.iter().position(|t| t.name == "Captions" && !t.locked) {
            Some(i) => {
                p.tracks[i].hidden = false;
                let top = p.tracks.iter().enumerate().filter(|(n, _)| *n != i).filter(|(_, t)| t.clips.iter().any(|c| c.start < end && c.end() > start && !c.hide_video)).map(|(n, _)| n).max();
                if top.is_some_and(|t| t > i) {
                    let t = p.tracks.remove(i);
                    p.tracks.push(t);
                    return p.tracks.len() - 1;
                }
                i
            }
            None => {
                let i = p.add_track();
                p.tracks[i].name = "Captions".into();
                i
            }
        }
    }

    fn caption_clip(&mut self, start: f64, dur: f64, mut text: String) -> Clip {
        cut_text(&mut text);
        let (w, h) = (self.project.width, self.project.height);
        // (in a tall video lines are short: letters sized by its width)
        let size = (h as f32 * 0.042).min(w as f32 * 0.05).max(16.0);
        let padding = (size * 0.27).round();
        let ann = TextAnn {
            text,
            size,
            background: [0, 0, 0, 170],
            padding,
            corner: (size * 0.18).round(),
            caption: true,
            wrap: caption_wrap(w, 1.0, padding),
            ..Default::default()
        };
        let mut c = self.project.make_clip(ClipContent::Text(ann), start, dur.max(0.2));
        c.xform.cy = h as f32 * 0.88;
        self.styles.for_new(&self.project, &mut c);
        c
    }

    /// Add one caption at the playhead, or the given ones: those take the
    /// place of the captions that were there.
    /// (How many captions had to go for them.)
    pub fn add_caption(&mut self, items: Option<Vec<(f64, f64, String)>>) -> usize {
        let many = items.is_some();
        let items = items.unwrap_or_else(|| {
            let (at, dur) = self.project.on_top(self.playhead, 3.0);
            vec![(at, at + dur, "Caption text".into())]
        });
        // (two people at once: one caption with two lines)
        let mut joined: Vec<(f64, f64, String)> = vec![];
        for (a, b, t) in items {
            match joined.iter_mut().find(|j| a >= j.0 - 0.05 && b <= j.1 + 0.05) {
                Some(j) => j.2 = format!("{}\n{t}", j.2),
                None => joined.push((a, b, t)),
            }
        }
        let items = joined;
        let from = items.iter().map(|i| i.0).fold(f64::MAX, f64::min);
        let to = items.iter().map(|i| i.1).fold(0.0, f64::max);
        if items.is_empty() {
            return 0;
        }
        let mut gone = 0;
        if many {
            gone = self.project.tracks.iter().filter(|t| !t.locked).flat_map(|t| &t.clips).filter(|c| c.start < to && c.end() > from && matches!(&c.content, ClipContent::Text(t) if t.caption)).count();
            for t in self.project.tracks.iter_mut().filter(|t| !t.locked) {
                t.clips.retain(|c| !(c.start < to && c.end() > from && matches!(&c.content, ClipContent::Text(t) if t.caption)));
            }
        }
        let ti = self.caption_track(from, to);
        let mut last = None;
        for (a, b, text) in items {
            let mut c = self.caption_clip(a, b - a, text);
            last = Some(c.id);
            // one after the other on one track: up to where the next starts
            let tr = &self.project.tracks[ti];
            if !tr.fits(c.start, c.duration, None) {
                if let Some(e) = tr.clips.iter().filter(|o| o.start <= c.start).map(|o| o.end()).reduce(f64::max).filter(|e| *e > c.start && *e < c.end() - 0.2) {
                    (c.start, c.duration) = (e, c.end() - e);
                }
                if let Some(n) = tr.clips.iter().map(|o| o.start).filter(|s| *s > c.start).reduce(f64::min) {
                    c.duration = c.duration.min(n - c.start);
                }
            }
            let tr = &self.project.tracks[ti];
            if c.duration > 0.05 && tr.fits(c.start, c.duration, None) {
                self.project.tracks[ti].clips.push(c);
            } else {
                self.project.place_clip(c, ti);
            }
        }
        self.project.tracks[ti].sort();
        self.selected = last;
        gone
    }

    pub fn captions(&self) -> Vec<(f64, f64, String)> {
        let mut v: Vec<(f64, f64, String)> = self
            .project
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .filter_map(|c| match &c.content {
                ClipContent::Text(t) if t.caption => Some((c.start, c.end(), t.text.clone())),
                _ => None,
            })
            .collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v
    }

    pub fn export_srt(&mut self) {
        let caps = self.captions();
        if caps.is_empty() {
            self.error = Some("There are no captions yet. Add some from Annotations → Caption, or use Auto captions.".into());
            return;
        }
        if let Some(p) = self.dialog("Export captions").add_filter("Subtitles", &["srt"]).set_file_name("captions.srt").save_file() {
            match std::fs::write(&p, to_srt(&caps)) {
                Ok(()) => self.status = format!("Saved {} captions to {}", caps.len(), p.display()),
                Err(e) => self.error = Some(format!("Could not save: {e}")),
            }
        }
    }

    pub fn import_srt(&mut self) {
        if let Some(p) = self.dialog("Import captions").add_filter("Subtitles", &["srt", "vtt"]).pick_file() {
            self.import_srt_file(&p);
        }
    }

    pub fn import_srt_file(&mut self, p: &std::path::Path) {
        match std::fs::read(p) {
            Ok(b) => {
                let items = parse_srt(&read_text(&b));
                let n = items.len();
                if n == 0 {
                    self.add_error(format!("There are no subtitles in {}.", p.display()));
                    return;
                }
                let gone = self.add_caption(Some(items));
                self.status = format!("Imported {n} captions{}", if gone > 0 { format!("; {gone} that were at the same time are gone (undo brings them back)") } else { String::new() });
            }
            Err(e) => self.add_error(format!("Could not read {}: {e}", p.display())),
        }
    }

    /// Transcribe the timeline's sound with Whisper (whisper.cpp or openai-whisper).
    pub fn auto_captions(&mut self) {
        let Some(engine) = whisper_engine() else {
            if can_get_speech() {
                self.get_speech();
                return;
            }
            self.error = Some(
                "Auto captions use Whisper speech recognition, which isn't installed.\n\n\
                 Install whisper.cpp with your system's software manager (or openai-whisper with pipx), and start CamTux again."
                    .into(),
            );
            return;
        };
        let model = whisper_model_path();
        if engine != "whisper" && !model.exists() {
            self.get_speech();
            return;
        }
        let p = self.project.clone();
        let range = self.range;
        let lang = self.caption_lang.clone().unwrap_or_else(|| "auto".into());
        let (tx, rx) = channel();
        guarded(tx, move || {
            let r = (|| -> anyhow::Result<Vec<(f64, f64, String)>> {
                let (from, to) = range.unwrap_or((0.0, p.duration()));
                let dir = media::cache_dir().join(format!("asr-{}", std::process::id()));
                let _ = std::fs::create_dir_all(&dir);
                // (however this ends: an hour of speech is a large file)
                struct Gone(PathBuf);
                impl Drop for Gone {
                    fn drop(&mut self) {
                        let _ = std::fs::remove_dir_all(&self.0);
                    }
                }
                let _gone = Gone(dir.clone());
                let wav = dir.join("speech.wav");
                export::speech_wav(&p, from, to, &wav)?;
                let srt = if engine == "whisper" {
                    let mut c = crate::proc::command("whisper");
                    c.arg(&wav).args(["--model", "base", "--output_format", "srt", "--output_dir"]).arg(&dir);
                    if lang != "auto" {
                        c.args(["--language", &lang]);
                    }
                    let out = crate::system::run(c)?;
                    if !out.status.success() {
                        anyhow::bail!("whisper failed: {}", String::from_utf8_lossy(&out.stderr));
                    }
                    dir.join("speech.srt")
                } else {
                    let base = dir.join("speech");
                    let own = speech_path();
                    #[cfg(unix)]
                    if own.is_file() {
                        use std::os::unix::fs::PermissionsExt;
                        std::fs::set_permissions(&own, std::fs::Permissions::from_mode(0o755))?;
                    }
                    let mut c = if own.is_file() { crate::proc::command(&own) } else { crate::proc::command(engine) };
                    c.arg("-m").arg(&model).arg("-f").arg(&wav).args(["-l", &lang, "-osrt", "-of"]).arg(&base);
                    let out = crate::system::run(c)?;
                    if !out.status.success() {
                        let said = String::from_utf8_lossy(&out.stderr);
                        let said: Vec<&str> = said.lines().rev().take(6).collect();
                        anyhow::bail!("The speech recognition stopped ({}).\n{}", out.status, said.into_iter().rev().collect::<Vec<_>>().join("\n"));
                    }
                    dir.join("speech.srt")
                };
                let items = parse_srt(&std::fs::read_to_string(&srt)?);
                Ok(items.into_iter().map(|(a, b, t)| (a + from, b + from, t)).collect())
            })();
            r.map_err(|e| format!("{e:#}"))
        });
        self.jobs.captions = Some((Box::new(self.project.clone()), rx));
        self.status = "Transcribing… this can take a while for long recordings.".into();
    }

    /// Everything auto captions need, once: the program (unless there is
    /// one) and what it knows about languages.
    pub fn get_speech(&mut self) {
        if self.jobs.model_dl.is_some() {
            return;
        }
        let model = whisper_model_path();
        let engine = whisper_engine();
        let (tx, rx) = channel();
        guarded(tx, move || {
            let dir = model.parent().ok_or("There is no folder for it")?;
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            let program = speech_path();
            if let (Some(name), None) = (SPEECH, engine) {
                // (an old or simple processor gets one that does without
                // its newer instructions)
                #[cfg(target_arch = "x86_64")]
                let simple = !cfg!(target_os = "macos") && !(is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") && is_x86_feature_detected!("f16c") && is_x86_feature_detected!("bmi2"));
                #[cfg(not(target_arch = "x86_64"))]
                let simple = false;
                crate::update::extra(&if simple { format!("basic-{name}") } else { name.to_string() }, &program)?;
            }
            if !model.exists() {
                fetch(WHISPER_MODEL_URL, WHISPER_MODEL_SHA256, &model)?;
            }
            Ok(model)
        });
        self.jobs.model_dl = Some(rx);
        self.status = "Getting auto captions ready…".into();
    }

    // ------------------------------------------------------------ ducking

    /// Lower the selected clip (music) wherever other clips have speech.
    pub fn auto_duck(&mut self, duck_db: f32) {
        let Some(music_id) = self.selected else {
            self.error = Some("Select the music clip that should get quieter under speech.".into());
            return;
        };
        let Some((mti, _)) = self.project.find_clip(music_id) else { return };
        let voices: Vec<Clip> = self
            .project
            .tracks
            .iter()
            .enumerate()
            .filter(|(i, t)| *i != mti && !t.muted)
            .flat_map(|(_, t)| t.clips.iter())
            .filter(|c| !c.mute_audio && c.media_id().and_then(|m| self.project.media(m)).map(|m| m.has_audio).unwrap_or(false))
            .cloned()
            .collect();
        if voices.is_empty() {
            self.error = Some("Ducking needs speech on another track (e.g. your microphone recording).".into());
            return;
        }
        let p = self.project.clone();
        let (tx, rx) = channel();
        guarded(tx, move || {
            let r = (|| -> anyhow::Result<Vec<(f64, f64)>> {
                let mut speech = vec![];
                for v in &voices {
                    let sil = export::detect_silences(&p, v, -38.0, 0.6, 0.0)?;
                    // speech = clip span minus its silences
                    let mut t = v.start;
                    for (a, b) in sil {
                        if a > t {
                            speech.push((t, a));
                        }
                        t = b;
                    }
                    if v.end() > t {
                        speech.push((t, v.end()));
                    }
                }
                Ok(merge(speech, 0.8))
            })();
            r.map_err(|e| format!("{e:#}"))
        });
        self.duck_db = duck_db;
        self.jobs.duck = Some((music_id, Box::new(self.project.clone()), rx));
        self.status = "Finding speech…".into();
    }

    // ------------------------------------------------------------ frames

    pub fn export_frame_png(&mut self) {
        let Some(path) = self.dialog("Save this frame")
            .add_filter("PNG image", &["png"])
            .set_file_name(format!("frame-{}.png", fmt_time(self.playhead).replace(':', "-")))
            .save_file()
        else {
            return;
        };
        // render at full size in the background (it can take a moment)
        let (p, t) = (self.project.clone(), self.playhead);
        let (tx, rx) = channel();
        guarded(tx, move || {
            let mut r = Renderer::new(false);
            r.render(&p, t, p.width).save_png(&path).map(|_| path.clone()).map_err(|e| format!("Could not save: {e}"))
        });
        self.jobs.png = Some(rx);
        self.status = "Saving frame…".into();
    }

    /// Hold the current frame of the selected video clip for `secs` seconds.
    pub fn freeze_frame(&mut self, secs: f64) {
        if self.jobs.freeze.is_some() {
            return;
        }
        self.stop_playback();
        let t = self.playhead;
        // every video in the picture stands still: a small one in the corner
        // doesn't disappear meanwhile
        let mut videos = vec![];
        for tr in self.project.tracks.iter().filter(|tr| !tr.locked && !tr.hidden) {
            for c in tr.clips.iter().filter(|c| c.active_at(t) && !c.hide_video) {
                if let Some(m) = c.media_id().and_then(|id| self.project.media(id)).filter(|m| m.kind == MediaKind::Video) {
                    videos.push((c.clone(), m.clone()));
                }
            }
        }
        if videos.is_empty() {
            self.status = "There is no video under the playhead to freeze (or its track is locked)".into();
            return;
        }
        if videos.iter().any(|(_, m)| !media::is_safe_media_path(&m.path)) {
            self.status = "The file of the video under the playhead is missing".into();
            return;
        }
        // the one that is selected, else the main one
        let main = videos.iter().find(|(c, _)| Some(c.id) == self.selected).unwrap_or(&videos[0]).0.id;
        let clips: Vec<(Id, f64)> = videos.iter().map(|(c, _)| (c.id, c.src_at(t))).collect();
        let (tx, rx) = channel();
        guarded(tx, move || {
            // (part of the project: not in the cache, which may be emptied)
            let dir = if cfg!(test) { std::env::temp_dir().join("camtux-test-pictures") } else { dirs::data_dir().unwrap_or_else(std::env::temp_dir).join("camtux").join("pictures") };
            std::fs::create_dir_all(&dir).map_err(|e| format!("The picture couldn't be saved: {e}"))?;
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
            let mut pictures = vec![];
            for (n, (c, m)) in videos.into_iter().enumerate() {
                // the whole picture as it is in the recording, with its
                // pointer (crop, colours and so on are applied to the frozen
                // clip again)
                let mut one = Project { width: m.width.max(2), height: m.height.max(2), background: [0, 0, 0, 255], ..Project::default() };
                one.tracks.truncate(1);
                let mut still = one.make_clip(ClipContent::Media { media_id: m.id }, 0.0, 1.0);
                still.xform = Xform { cx: one.width as f32 / 2.0, cy: one.height as f32 / 2.0, scale: 1.0, rotation: 0.0 };
                still.src_in = c.src_at(t);
                still.cursor = c.cursor;
                one.tracks[0].clips = vec![still];
                one.media = vec![m.clone()];
                let png = dir.join(format!("Frozen {} {now}{}.png", m.path.file_stem().map(|s| s.to_string_lossy().chars().take(40).collect::<String>()).unwrap_or_default(), if n == 0 { String::new() } else { format!("-{n}") }));
                Renderer::new(false).render(&one, 0.0, one.width).save_png(&png).map_err(|e| format!("The picture couldn't be saved: {e}"))?;
                pictures.push(media::probe(&png, 0).map_err(|e| e.to_string())?);
            }
            Ok(pictures)
        });
        self.jobs.freeze = Some(Freeze { clips, main, t, secs, rx });
        self.status = "Freezing the frame…".into();
    }

    /// The freeze frame's pictures are ready: put them on the timeline.
    fn place_freeze(&mut self, f: Freeze, pictures: Vec<MediaItem>) {
        let (t, secs) = (f.t, f.secs);
        let clips: Vec<Clip> = f.clips.iter().filter_map(|(id, _)| self.project.clip(*id).cloned()).collect();
        let Some(main) = clips.iter().find(|c| c.id == f.main) else { return };
        // too close to an edge to split: freeze before or after the clip
        let at = if self.project.split_clip(main.id, t).is_some() {
            t
        } else if t - main.start < main.end() - t {
            main.start
        } else {
            main.end()
        };
        let stays = self.locked_after(at);
        self.project.insert_gap(at, secs);
        for (c, mut img) in clips.iter().zip(pictures) {
            let mid = self.project.new_id();
            img.id = mid;
            let Some((ti, _)) = self.project.find_clip(c.id) else { continue };
            // (one that begins or ends right here isn't interrupted)
            if !self.project.tracks[ti].fits(at, secs, None) {
                continue;
            }
            self.project.media.push(img.clone());
            let mut s = self.project.make_clip(ClipContent::Media { media_id: mid }, at, secs);
            s.xform = c.xform_at(t);
            s.look = c.look.clone();
            s.opacity = c.opacity;
            if c.id == f.main {
                self.selected = Some(s.id);
            }
            self.project.tracks[ti].clips.push(s);
            self.project.tracks[ti].sort();
            self.spawn_assets(img);
        }
        self.status = stays.unwrap_or_else(|| format!("The picture stands still for {secs:.0} s, without sound; everything after it comes {secs:.0} s later"));
    }

    // ------------------------------------------------------------ clipboard

    pub fn copy_selected(&mut self, ctx: &eframe::egui::Context) {
        self.copy_clips(ctx, self.picked());
    }

    pub fn copy_clips(&mut self, ctx: &eframe::egui::Context, ids: Vec<Id>) {
        if ids.len() > 1 {
            let of: Vec<(Id, String, Clip)> = self.project.tracks.iter().flat_map(|t| t.clips.iter().filter(|c| ids.contains(&c.id)).map(|c| (t.id, t.name.clone(), c.clone()))).collect();
            let from = of.iter().map(|o| o.2.start).fold(f64::MAX, f64::min);
            self.clipboard_media = self.project.media.iter().filter(|m| of.iter().any(|o| o.2.media_id() == Some(m.id))).cloned().collect();
            self.clipboard_from = of.iter().map(|o| (o.0, o.1.clone())).collect();
            self.clipboard = of.into_iter().map(|o| Clip { start: o.2.start - from, ..o.2 }).collect();
            return ctx.copy_text("camtux clips".into());
        }
        if let Some(c) = ids.first().and_then(|id| self.project.clip(*id)) {
            self.clipboard_media = c.media_id().and_then(|m| self.project.media(m)).cloned().into_iter().collect();
            let from = self.project.find_clip(c.id).map(|(ti, _)| &self.project.tracks[ti]).map(|t| (t.id, t.name.clone())).unwrap_or_default();
            self.clipboard = vec![c.clone()];
            self.clipboard_from = vec![from];
            ctx.copy_text("camtux clip".into());
        }
    }

    /// Everything between `a` and `b` on the clipboard (as Ctrl+X on a range
    /// is about to take it away).
    pub fn copy_range(&mut self, ctx: &eframe::egui::Context, a: f64, b: f64) {
        let mut p = self.project.clone();
        p.tracks.retain(|t| !t.locked);
        p.cut_range(b, f64::MAX / 4.0, false);
        if a > 0.0 {
            p.cut_range(0.0, a, false);
        }
        let mut clips: Vec<Clip> = p.tracks.iter().flat_map(|t| &t.clips).cloned().collect();
        self.clipboard_from = p.tracks.iter().flat_map(|t| t.clips.iter().map(|_| (t.id, t.name.clone()))).collect();
        if clips.is_empty() {
            return;
        }
        for c in &mut clips {
            c.start -= a;
        }
        let used: std::collections::HashSet<Id> = clips.iter().filter_map(|c| c.media_id()).collect();
        self.clipboard_media = self.project.media.iter().filter(|m| used.contains(&m.id)).cloned().collect();
        self.clipboard = clips;
        ctx.copy_text("camtux clips".into());
    }

    pub fn paste(&mut self) {
        if self.clipboard.is_empty() {
            return;
        }
        let t = self.playhead;
        let mut last = None;
        let mut gone = 0;
        // one clip goes to the playhead; several keep their distances, and
        // what belonged together does so again (but not with the originals)
        let several = self.clipboard.len() > 1;
        let mut fresh = crate::app::Fresh::default();
        let mut new = vec![];
        for (n, mut c) in self.clipboard.clone().into_iter().enumerate() {
            // media ids belong to one project: find the copied clip's file
            // in this one by path (adding it if needed)
            if let Some(mid) = c.media_id() {
                match self.paste_media(mid) {
                    Some(id) => c.set_media_id(id),
                    None => {
                        gone += 1;
                        continue;
                    }
                }
            }
            c.id = self.project.new_id();
            let t = if several { t + c.start } else { t };
            c.start = t;
            if several {
                fresh.own(&mut c, &mut self.project);
            } else {
                (c.link, c.group) = (0, 0);
            }
            // on top of what is there, so it can be seen (sound: anywhere)
            let seen = !c.hide_video && c.media_id().and_then(|m| self.project.media(m)).is_none_or(|m| m.has_video());
            // sound, and a part that was cut out, belongs on its own track
            let own = self.clipboard_from.get(n).and_then(|f| self.project.tracks.iter().position(|t| t.id == f.0 && t.name == f.1));
            let own = own.filter(|_| several || !seen).filter(|ti| !self.project.tracks[*ti].locked && self.project.tracks[*ti].fits(t, c.duration, None));
            let ti = if let Some(own) = own { own } else if seen { self.project.track_above(t, c.duration) } else { self.free_track_from(0, t, c.duration) };
            last = Some(c.id);
            new.push(c.id);
            self.project.place_clip(c, ti);
        }
        if gone > 0 {
            self.status = "The copied clip's media file is missing, so it wasn't pasted.".into();
        }
        if last.is_some() {
            self.select(last, new);
        }
    }

    /// This project's media item for the clipboard's media `mid`.
    fn paste_media(&mut self, mid: Id) -> Option<Id> {
        let src = self.clipboard_media.iter().find(|m| m.id == mid)?.clone();
        if let Some(m) = self.project.media.iter().find(|m| m.path == src.path && m.kind == src.kind) {
            return Some(m.id);
        }
        if !media::is_safe_media_path(&src.path) {
            return None;
        }
        let mut m = src;
        m.id = self.project.new_id();
        let id = m.id;
        self.project.media.push(m.clone());
        self.spawn_assets(m);
        Some(id)
    }

    // ------------------------------------------------------------ jobs

    pub fn poll_jobs(&mut self) {
        if let Some((then, rx)) = &self.jobs.captions
            && let Ok(r) = rx.try_recv() {
                // (edits that don't change what is heard don't matter)
                let stale = !export::sounds_the_same(then, &self.project);
                self.jobs.captions = None;
                let r = if stale && r.is_ok() { Err("the sound of the project was changed while CamTux listened to it, so the captions wouldn't fit. Run Auto captions again.".to_string()) } else { r };
                match r {
                    Ok(items) if items.is_empty() => self.status = "No speech found.".into(),
                    Ok(items) => {
                        let n = items.len();
                        self.add_caption(Some(items));
                        self.status = format!("Added {n} captions on the Captions track. Edit them in Properties.");
                    }
                    Err(e) => self.error = Some(format!("Auto captions failed:\n{e}")),
                }
            }
        if let Some((id, then, rx)) = &self.jobs.duck
            && let Ok(r) = rx.try_recv() {
                let id = *id;
                let stale = !export::sounds_the_same(then, &self.project);
                self.jobs.duck = None;
                let r = if stale && r.is_ok() { Err("the sound of the project was changed meanwhile. Run it again.".to_string()) } else { r };
                match r {
                    Ok(speech) => {
                        let g = 10f32.powf(self.duck_db / 20.0);
                        if let Some(c) = self.project.clip_mut(id) {
                            let had = !c.envelope.is_empty();
                            c.envelope.clear();
                            let n = speech.len();
                            for (a, b) in speech {
                                if b < c.start || a > c.end() {
                                    continue;
                                }
                                for (t, gain) in [(a - 0.4, 1.0), (a - 0.05, g), (b + 0.1, g), (b + 0.6, 1.0)] {
                                    let t = t.clamp(c.start, c.end());
                                    c.envelope.push((c.src_at(t), gain));
                                }
                            }
                            c.sort_envelope();
                            self.status = format!("The music is quieter under {n} stretch{} of speech.{}", if n == 1 { "" } else { "es" }, if had { " This replaced the clip's earlier volume points (undo brings them back)." } else { "" });
                        }
                    }
                    Err(e) => self.error = Some(format!("Ducking failed:\n{e}")),
                }
            }
        if let Some(rx) = &self.jobs.emoji_dl
            && let Ok(r) = rx.try_recv()
        {
            self.jobs.emoji_dl = None;
            match r {
                Ok(_) => {
                    self.emoji_index = None;
                    self.status = "Emoji installed".into();
                }
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(f) = &self.jobs.freeze
            && let Ok(r) = f.rx.try_recv()
        {
            // (a clip may have been moved or cut meanwhile)
            let stale = f.clips.iter().any(|(id, src)| self.project.clip(*id).is_none_or(|c| !c.active_at(f.t) || (c.src_at(f.t) - src).abs() > 1e-3));
            let f = self.jobs.freeze.take();
            self.status.clear();
            match r {
                Ok(_) if stale => self.status = "The clip was changed while the frame was being read. Freeze it again.".into(),
                Ok(pictures) => {
                    if let Some(f) = f {
                        self.place_freeze(f, pictures);
                    }
                }
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(rx) = &self.jobs.png
            && let Ok(r) = rx.try_recv()
        {
            self.jobs.png = None;
            match r {
                Ok(p) => self.status = format!("Saved {}", p.display()),
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(rx) = &self.jobs.model_dl
            && let Ok(r) = rx.try_recv() {
                self.jobs.model_dl = None;
                match r {
                    Ok(_) => {
                        crate::log::note("auto captions are ready");
                        self.status = "Auto captions are ready: click Auto captions".into();
                    }
                    Err(e) => {
                        self.status.clear();
                        self.error = Some(format!("Auto captions couldn't be downloaded. Nothing is wrong with your project: check your internet connection, or try again later.\n\n{e}"));
                    }
                }
            }
    }

    // ------------------------------------------------------------ autosave & recents

    /// Recovery data lives in the data dir (cache cleaners don't touch it),
    /// one file per running instance.
    pub fn autosave_dir() -> PathBuf {
        let base = STATE_OVERRIDE
            .with(|s| s.borrow().clone())
            .or_else(|| std::env::var_os("CAMTUX_STATE_DIR").map(PathBuf::from))
            .or_else(|| dirs::state_dir().or_else(dirs::data_dir).map(|d| d.join("camtux")))
            .unwrap_or_else(|| std::env::temp_dir().join("camtux"));
        let d = base.join("autosave");
        let _ = std::fs::create_dir_all(&d);
        d
    }

    /// This session's autosave. The name is unique per session (PID plus
    /// start time), so a reused PID can never collide with an old file.
    pub fn autosave_path() -> PathBuf {
        static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        let id = ID.get_or_init(|| {
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
            format!("{}-{t}", std::process::id())
        });
        Self::autosave_dir().join(format!("autosave-{id}.camtux"))
    }

    /// Hold an exclusive lock for the whole session; another instance can then
    /// tell that our autosave is alive, whatever PIDs get reused.
    pub fn hold_session_lock() {
        static LOCK: std::sync::OnceLock<Option<std::fs::File>> = std::sync::OnceLock::new();
        LOCK.get_or_init(|| {
            let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(Self::autosave_path().with_extension("lock")).ok()?;
            // (std's file lock: flock on Linux, LockFileEx on Windows)
            f.try_lock().is_ok().then_some(f)
        });
    }

    /// The newest autosave whose session lock nobody holds (its instance is
    /// gone), together with that lock, which the caller keeps until the user
    /// chooses Recover or Discard, so two instances can't both claim it.
    /// Lock files left over from clean sessions are tidied up on the way.
    pub fn find_orphan_autosave() -> Option<(PathBuf, std::fs::File)> {
        let mine = Self::autosave_path();
        let rd = std::fs::read_dir(Self::autosave_dir()).ok()?;
        let try_lock = |f: &std::fs::File| f.try_lock().is_ok();
        let open = |p: &std::path::Path| std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(p);
        let mut found: Vec<(std::time::SystemTime, PathBuf, std::fs::File)> = vec![];
        for e in rd.flatten() {
            let p = e.path();
            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if !name.starts_with("autosave-") || p.with_extension("camtux") == mine {
                continue;
            }
            if name.ends_with(".lock") {
                // stray lock of a session that ended without an autosave
                if !p.with_extension("camtux").exists()
                    && let Ok(l) = std::fs::OpenOptions::new().write(true).open(&p)
                        && try_lock(&l) {
                            // (closed first: Windows can't delete an open file)
                            drop(l);
                            let _ = std::fs::remove_file(&p);
                        }
                continue;
            }
            if !name.ends_with(".camtux") {
                continue;
            }
            let Ok(lock) = open(&p.with_extension("lock")) else { continue };
            if try_lock(&lock) {
                found.push((e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), p, lock));
            }
        }
        found.sort_by_key(|a| a.0);
        found.pop().map(|f| (f.1, f.2))
    }

    /// End of a clean session: remove our autosave and our lock file.
    pub fn end_session() {
        AUTOSAVE_TURN.fetch_add(1, Ordering::SeqCst);
        let _one = AUTOSAVE.lock();
        Self::remove_autosave_files(&Self::autosave_path());
    }

    /// Remove an autosave and its sidecar files.
    pub fn remove_autosave_files(p: &std::path::Path) {
        for ext in ["camtux", "origin", "lock"] {
            let _ = std::fs::remove_file(p.with_extension(ext));
        }
    }

    /// Write the autosave, if there is something to lose.
    pub fn autosave_now(&self) {
        if self.recover.is_some() || !self.dirty() {
            return;
        }
        let path = Self::autosave_path();
        // (written on the side: a slow disk mustn't stop the window)
        let (project, origin) = (self.project.clone(), self.path.clone());
        let turn = AUTOSAVE_TURN.load(Ordering::SeqCst);
        std::thread::spawn(move || {
            let _one = AUTOSAVE.lock();
            if AUTOSAVE_TURN.load(Ordering::SeqCst) != turn {
                return; // saved, closed or discarded meanwhile
            }
            if let Err(e) = project.save(&path) {
                crate::log::note(format!("the autosave failed: {}", crate::log::nameless(&format!("{e:#}"))));
                *AUTOSAVE_FAILED.lock().unwrap_or_else(|p| p.into_inner()) = Some(format!("{e:#}"));
                return;
            }
            match origin {
                Some(p) => {
                    let _ = std::fs::write(path.with_extension("origin"), p.to_string_lossy().as_bytes());
                }
                None => {
                    let _ = std::fs::remove_file(path.with_extension("origin"));
                }
            }
        });
    }

    pub fn autosave_tick(&mut self) {
        if let Some(e) = AUTOSAVE_FAILED.lock().unwrap_or_else(|p| p.into_inner()).take() {
            self.status = format!("Autosave failed ({e}): save the project yourself, perhaps on another disk.");
        }
        // (see AUTOSAVE_TURN for what stops one that is on its way)
        if self.recover.is_some() || self.last_autosave.elapsed().as_secs() < self.autosave_secs() {
            return; // never touch autosaves while a recovery is being offered
        }
        self.last_autosave = std::time::Instant::now();
        if self.dirty() {
            self.autosave_now();
        } else {
            Self::clear_autosave();
        }
    }

    pub fn clear_autosave() {
        AUTOSAVE_TURN.fetch_add(1, Ordering::SeqCst);
        let _one = AUTOSAVE.lock();
        let p = Self::autosave_path();
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(p.with_extension("origin"));
    }

    pub fn load_recents() -> Vec<PathBuf> {
        std::fs::read_to_string(config_dir().join("recent.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<PathBuf>>(&s).ok())
            .unwrap_or_default()
    }

    pub fn remember_recent(&mut self, p: &Path) {
        self.recents.retain(|r| r != p);
        self.recents.insert(0, p.to_path_buf());
        self.recents.truncate(10);
        let _ = std::fs::write(config_dir().join("recent.json"), serde_json::to_string(&self.recents).unwrap_or_default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn srt_roundtrip() {
        let items = vec![(1.5, 3.25, "Hello".to_string()), (3600.0, 3601.0, "two\nlines".to_string())];
        let s = to_srt(&items);
        assert!(s.contains("00:00:01,500 --> 00:00:03,250"));
        assert_eq!(parse_srt(&s), items);
        assert_eq!(merge(vec![(0.0, 1.0), (1.5, 2.0), (5.0, 6.0)], 0.8), vec![(0.0, 2.0), (5.0, 6.0)]);
    }

    #[test]
    fn autosave_orphans_use_locks_not_pids() {
        // (an App built by another test looks for orphans too)
        let _g = crate::app::APP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // never touch the real recovery folder
        let tmp = std::env::temp_dir().join(format!("camtux-state-test-{}", std::process::id()));
        STATE_OVERRIDE.with(|s| *s.borrow_mut() = Some(tmp.clone()));
        let dir = App::autosave_dir();
        assert!(dir.starts_with(&tmp));
        // a stray lock without an autosave is cleaned up
        let stray = dir.join("autosave-1-2.lock");
        std::fs::write(&stray, "").unwrap();
        // a file from a dead session (nobody holds its lock) is an orphan,
        // even if its name carries *our* PID (PID reuse)
        let dead = dir.join(format!("autosave-{}-1.camtux", std::process::id()));
        std::fs::write(&dead, "{}").unwrap();
        let (found, held) = App::find_orphan_autosave().expect("orphan");
        assert_eq!(found, dead);
        assert!(!stray.exists(), "stray lock should be removed");
        // while the finder holds the orphan's lock nobody else can claim it
        // (flock locks belong to the open file description)
        assert!(App::find_orphan_autosave().is_none());
        drop(held);
        // other tests spawn ffmpeg meanwhile: a child forked in that moment
        // holds a copy of the lock's fd until its exec closes it (O_CLOEXEC),
        // so the lock frees a moment later
        let mut again = None;
        for _ in 0..150 {
            again = App::find_orphan_autosave();
            if again.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(again.is_some(), "the orphan's lock was never released");
        drop(again);
        App::remove_autosave_files(&dead);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn playlists_are_not_media() {
        let d = std::env::temp_dir().join("camtux-safe-test");
        std::fs::create_dir_all(&d).unwrap();
        for (name, ok) in [("a.m3u8", false), ("b.ffconcat", false), ("c.txt", false), ("d.mp3", true), ("e.MP4", true)] {
            let p = d.join(name);
            std::fs::write(&p, "x").unwrap();
            assert_eq!(crate::media::is_safe_media_path(&p), ok, "{name}");
        }
        assert!(!crate::media::is_safe_media_path(std::path::Path::new("relative.mp3")));
    }
}
