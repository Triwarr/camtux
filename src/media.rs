//! Media import helpers built on the ffmpeg/ffprobe command-line tools.

use crate::model::{Id, MediaItem, MediaKind};
use anyhow::{Context, Result, anyhow};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "bmp", "webp", "gif", "tif", "tiff", "avif"];
pub const MEDIA_EXTS: &[&str] = &[
    "mp4", "mkv", "mov", "webm", "avi", "m4v", "flv", "mpg", "mpeg", "ts", "mp3", "wav", "flac",
    "ogg", "oga", "opus", "m4a", "aac", "wma", "png", "jpg", "jpeg", "bmp", "webp", "gif", "tif",
    "tiff", "mts", "m2ts", "3gp", "wmv", "ogv", "aif", "aiff", "mka", "avif",
];
/// What the import dialog offers.
pub fn importable() -> Vec<&'static str> {
    let mut v = MEDIA_EXTS.to_vec();
    if cfg!(target_os = "macos") {
        v.extend(HEIC);
    }
    v
}
const HEIC: [&str; 2] = ["heic", "heif"];

fn is_heic(p: &Path) -> bool {
    p.extension().is_some_and(|e| HEIC.iter().any(|h| e.eq_ignore_ascii_case(h)))
}

/// Something to do before a file can be read.
pub type Before = Option<Box<dyn FnOnce() + Send>>;

/// An iPhone's photo (HEIC): on a Mac the system makes a JPEG of it, which is
/// what CamTux uses. Everything else stays as it is.
pub fn from_iphone(p: PathBuf) -> (PathBuf, Before) {
    if !cfg!(target_os = "macos") || !is_heic(&p) || !p.is_absolute() || !p.is_file() {
        return (p, None);
    }
    let dir = dirs::video_dir().or_else(dirs::home_dir).unwrap_or_default().join("CamTux").join("Imported photos");
    // (its size and place in the name: two IMG_0001 are two photos)
    let key = crate::media::hash_str(&format!("{}|{}", p.display(), std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0)));
    let out = dir.join(format!("{} {:06x}.jpg", p.file_stem().unwrap_or_default().to_string_lossy(), key & 0xff_ffff));
    if out.is_file() {
        return (out, None);
    }
    let to = out.clone();
    (
        out,
        Some(Box::new(move || {
            let _ = std::fs::create_dir_all(&dir);
            let mut c = crate::proc::command("sips");
            c.args(["-s", "format", "jpeg", "-s", "formatOptions", "95"]).arg(&p).arg("--out").arg(&to);
            let _ = crate::system::run(c);
        })),
    )
}

/// Why a file can't be imported (None: it can).
pub fn why_not(p: &Path) -> Option<String> {
    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    if p.is_dir() {
        return Some(format!("{name} is a folder: drop the files in it instead."));
    }
    if !p.is_file() {
        return Some(format!("{name} isn't there any more."));
    }
    if !is_safe_media_path(p) && !(cfg!(target_os = "macos") && is_heic(p)) {
        return Some("CamTux can't import this kind of file. It takes video (MP4, MKV, MOV, WebM, AVI…), sound (MP3, WAV, FLAC, OGG, M4A…), pictures (PNG, JPG, WebP, GIF…) and subtitles (SRT).".to_string());
    }
    None
}
pub const DEFAULT_IMAGE_SECS: f64 = 5.0;

/// Only allow ffmpeg to read local files and pipes: a media path can never
/// make it fetch URLs or follow references inside playlists.
pub const PROTOCOLS: &str = "file,pipe,fd";

/// A media path is acceptable if it's an absolute path to an existing
/// regular file (no URLs, protocol prefixes or relative paths).
/// Only known media extensions are accepted, so a project can't point ffmpeg
/// at playlists (.m3u8, ffconcat) that would pull in other local files.
pub fn is_safe_media_path(p: &Path) -> bool {
    let ext_ok = p
        .extension()
        .map(|e| MEDIA_EXTS.contains(&e.to_string_lossy().to_lowercase().as_str()))
        .unwrap_or(false);
    ext_ok && p.is_absolute() && p.is_file()
}

pub fn ffmpeg() -> Command {
    let mut c = crate::proc::command("ffmpeg");
    c.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    c.stdin(Stdio::null());
    c
}

/// [`ffmpeg`] for the preview: on Windows it runs below normal priority, so
/// that decoding never takes the processor from the picture and the interface.
/// (Its options are those of the video that follows.)
pub fn ffmpeg_for_preview() -> Command {
    let mut c = crate::proc::gentle("ffmpeg");
    // (one processor stays free for the picture itself: a very heavy video
    // would take all of them)
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2).saturating_sub(1).clamp(1, 16);
    c.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-threads", &threads.to_string()]);
    c.stdin(Stdio::null());
    c
}

/// ffprobe restricted to local files.
pub fn ffprobe() -> Command {
    let mut c = crate::proc::command("ffprobe");
    c.args(["-protocol_whitelist", PROTOCOLS]);
    c.stdin(Stdio::null());
    c
}

pub fn tool_available(name: &str) -> bool {
    crate::proc::command(name)
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Where the system wants such files: what CamTux itself needs (updates, the
/// notes about a crash).
pub fn system_cache_dir() -> PathBuf {
    let d = dirs::cache_dir().unwrap_or_else(std::env::temp_dir).join("camtux");
    let _ = std::fs::create_dir_all(&d);
    d
}

/// Preview copies, pictures of sounds and what an export works with: large
/// files. They can have a folder of their own, on another disk.
pub fn cache_dir() -> PathBuf {
    static CHOSEN: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    let own = CHOSEN.get_or_init(|| crate::app::Settings::load().cache_dir.filter(|d| work_folder(d).is_ok()).map(|d| d.join(WORK)));
    match own {
        // (a disk can be pulled out: a folder of the same name where it was
        // isn't it)
        Some(d) if d.join(OURS).is_file() => d.clone(),
        _ => system_cache_dir(),
    }
}

/// The folder that CamTux makes in the one people choose. (Never simply
/// "camtux": in the Videos folder of Windows and the Mac that is where the
/// recordings are.)
pub const WORK: &str = "CamTux working files";
/// The file in it that says it is ours.
const OURS: &str = ".made-by-camtux";

/// Make the folder for working files in `d`, or say why not.
pub fn work_folder(d: &Path) -> Result<(), String> {
    let (own, sign) = (d.join(WORK), d.join(WORK).join(OURS));
    if !d.is_dir() {
        return Err(format!("{} isn't there.", d.display()));
    }
    // (what others put there must never be taken for ours)
    if !sign.is_file() && std::fs::read_dir(&own).is_ok_and(|mut r| r.next().is_some()) {
        return Err(format!("There is a folder \"{WORK}\" with other files in {} already.", d.display()));
    }
    let say = |e: std::io::Error| format!("CamTux can't write in {}: {e}", d.display());
    std::fs::create_dir_all(&own).map_err(say)?;
    std::fs::write(&sign, "The files here are CamTux's. It makes them again when it needs them, so they can be deleted.\n").map_err(say)
}

/// How the names of an export's files begin. (Nobody else calls one that:
/// "work-2026-12.mp4" could be anybody's.)
pub const WORK_FILE: &str = "camtux-work-";
pub const GRAPH_FILE: &str = "camtux-graph-";

fn of_an_export(name: &str, cache: &Path) -> bool {
    if name.starts_with(WORK_FILE) || name.starts_with(GRAPH_FILE) {
        return is_work_file(name);
    }
    // (before 0.19 they had simpler names, but only in CamTux's own folder)
    // (and never what looks like a date)
    let date = || {
        let n: Vec<&str> = name.split('.').next().unwrap_or(name).split('-').skip(1).collect();
        n.iter().any(|n| n.len() > 1 && n.starts_with('0')) || n.first().and_then(|y| y.parse().ok()).is_some_and(|y: u32| (1900..=2100).contains(&y))
    };
    (name.starts_with("work-") || name.starts_with("graph-")) && cache == system_cache_dir() && is_work_file(&format!("camtux-{name}")) && !date()
}

/// Is this a name that CamTux gives its working files? Only those are ever
/// deleted. (`1f….v3.mp4`, `1f…-0.mka`, `camtux-work-812-3.wav` and the like.)
pub fn is_work_file(name: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let hash = |s: &str| (10..=16).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) && !digits(s);
    let p: Vec<&str> = name.split('.').collect();
    let (Some(first), Some(end)) = (p.first(), p.last()) else { return false };
    let middle = &p[1..p.len().max(2) - 1];
    let version = |s: &&str| s.strip_prefix('v').is_some_and(digits);
    if let Some(rest) = first.strip_prefix(WORK_FILE).or(first.strip_prefix(GRAPH_FILE)) {
        let kind = p[1..].join(".");
        let known = if first.starts_with(GRAPH_FILE) { kind == "txt" } else { ["mp4", "mkv", "f32", "png", "pass-0.log", "pass-0.log.mbtree"].contains(&kind.as_str()) };
        return known && rest.split_once('-').is_some_and(|(a, b)| digits(a) && digits(b));
    }
    let (h, n) = first.split_once('-').map_or((*first, None), |(h, n)| (h, Some(n)));
    if !hash(h) || n.is_some_and(|n| !digits(n)) {
        return false;
    }
    match *end {
        "mp4" => middle.len() == 1 && version(&middle[0]) || middle.is_empty() && h.len() > 14,
        "peaks" => middle.is_empty() || middle.len() == 1 && version(&middle[0]),
        "mka" | "flac" => middle.is_empty() && h.len() == 16,
        "part" => !middle.is_empty() && middle.iter().all(|m| m.split('-').all(digits) || version(m) || ["mka", "mp4", "peaks", "flac"].contains(m)),
        _ => false,
    }
}

/// What can be made again in such a folder, and nothing else: preview copies,
/// clicks and pictures of sounds.
fn made_again(cache: &Path) -> Vec<PathBuf> {
    let files = |d: PathBuf| -> Vec<PathBuf> {
        let rd = std::fs::read_dir(d).into_iter().flatten().flatten();
        let ours = |e: &std::fs::DirEntry| e.file_type().is_ok_and(|t| t.is_file()) && Some(e.file_name().to_string_lossy()).is_some_and(|n| is_work_file(&n) && !n.starts_with(WORK_FILE) && !n.starts_with(GRAPH_FILE));
        rd.filter(ours).map(|e| e.path()).collect()
    };
    [files(cache.join("preview")), files(cache.join("clicks")), files(cache.to_path_buf())].concat()
}

/// What exports and auto captions work with, or left behind.
fn left_behind(cache: &Path) -> Vec<PathBuf> {
    let mut all = vec![];
    for e in std::fs::read_dir(cache).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        let kind = e.file_type();
        if of_an_export(&n, cache) && kind.as_ref().is_ok_and(|t| t.is_file()) {
            all.push(e.path());
        } else if of_speech(&n) && kind.is_ok_and(|t| t.is_dir()) {
            all.extend(SPEECH.map(|f| e.path().join(f)).into_iter().filter(|f| f.is_file()));
        }
    }
    all
}

/// Which CamTux is, or was, writing this file? (`….812-3.part`,
/// `camtux-work-812-3.f32`, `asr-812/speech.wav`)
fn whose(f: &Path) -> Option<u32> {
    let n = f.file_name()?.to_string_lossy().to_string();
    let first = |s: &str| s.split('-').next().and_then(|p| p.parse().ok());
    if let Some(r) = n.strip_suffix(".part") {
        return r.rsplit('.').next().and_then(first);
    }
    if SPEECH.contains(&n.as_str()) {
        return f.parent()?.file_name()?.to_str()?.strip_prefix("asr-")?.parse().ok();
    }
    ["camtux-work-", "camtux-graph-", "work-", "graph-"].iter().find_map(|p| n.strip_prefix(p)).and_then(|r| first(r.split('.').next()?))
}

/// How much that is, in bytes.
pub fn cache_size(cache: &Path) -> u64 {
    [made_again(cache), left_behind(cache)].concat().iter().filter_map(|f| std::fs::metadata(f).ok()).map(|m| m.len()).sum()
}

/// Is there nothing more to do in a folder that isn't used any more? (While
/// it isn't there nobody knows: its disk may be away.)
pub fn emptied(cache: &Path) -> bool {
    cache.is_dir() && cache_size(cache) == 0
}

/// Delete it. How much there is room for now, in bytes.
pub fn clear_cache(cache: &Path) -> u64 {
    // (a folder of people's choice may be shared with another computer, whose
    // programs nobody knows here)
    clear(cache, cache == system_cache_dir())
}

fn clear(cache: &Path, only_here: bool) -> u64 {
    // (one that is just being written, here or by a second CamTux, is finished
    // first)
    let young = |f: &PathBuf, secs: u64| std::fs::metadata(f).ok().and_then(|m| m.modified().ok()).is_some_and(|t| t.elapsed().map_or(true, |a| a.as_secs() < secs));
    let busy = |f: &PathBuf, secs: u64| young(f, secs) && (!only_here || whose(f).is_none_or(crate::system::is_there));
    let mut all = made_again(cache);
    all.retain(|f| f.extension().is_none_or(|e| e != "part") || !busy(f, 600));
    all.extend(left_behind(cache).into_iter().filter(|f| !busy(f, 24 * 3600)));
    let freed = all.iter().filter_map(|f| std::fs::metadata(f).ok().filter(|_| std::fs::remove_file(f).is_ok())).map(|m| m.len()).sum();
    for d in all.iter().filter(|f| f.file_name().is_some_and(|n| SPEECH.iter().any(|s| n == *s))).filter_map(|f| f.parent()) {
        // (only when nothing else is in it)
        let _ = std::fs::remove_dir(d);
    }
    freed
}

/// What is in the folder of auto captions.
const SPEECH: [&str; 2] = ["speech.wav", "speech.srt"];

/// The folder of auto captions being made: `asr-812`.
fn of_speech(name: &str) -> bool {
    name.strip_prefix("asr-").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Remove what a crashed export left behind (a mix can be big), and
/// auto captions that were cut off.
pub fn prune_work_files(cache: &Path) {
    let Ok(rd) = std::fs::read_dir(cache) else { return };
    let old = std::time::Duration::from_secs(24 * 3600);
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|a| a > old) {
            continue;
        }
        if of_an_export(&name, cache) {
            let _ = std::fs::remove_file(e.path());
        } else if of_speech(&name) {
            for f in SPEECH {
                let _ = std::fs::remove_file(e.path().join(f));
            }
            // (only when nothing else is in it)
            let _ = std::fs::remove_dir(e.path());
        }
    }
}

/// Remove waveform caches from older naming schemes and ones unused for 90 days.
pub fn prune_peaks_cache() {
    let Ok(rd) = std::fs::read_dir(cache_dir()) else { return };
    let old = std::time::Duration::from_secs(90 * 24 * 3600);
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !name.ends_with(".peaks") || !is_work_file(&name) {
            continue;
        }
        let stale = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).map(|a| a > old).unwrap_or(false);
        if !name.ends_with(".v2.peaks") || stale {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

pub fn probe(path: &Path, id: Id) -> Result<MediaItem> {
    let path = &std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    if let Some(why) = why_not(path) {
        return Err(anyhow!(why));
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let mut out = ffprobe();
    out.args([
            "-v",
            "error",
            "-show_entries",
            &format!("format=duration,start_time:stream=codec_type,duration,channels,color_transfer,{SIZE_ENTRIES}:stream_disposition=attached_pic"),
            "-of",
            "json",
        ])
        .arg(path);
    let out = output_within(out, READ_LIMIT).context("could not read the file with ffprobe")?;
    if !out.status.success() {
        return Err(anyhow!(
            "ffprobe failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    let mut has_video = false;
    let mut has_audio = false;
    let (mut w, mut h) = (0u32, 0u32);
    let (mut one, mut hdr) = (None, None);
    let mut dur = v["format"]["duration"]
        .as_str()
        .and_then(|s| s.parse::<f64>().ok())
        .unwrap_or(0.0);
    if let Some(streams) = v["streams"].as_array() {
        for s in streams {
            match s["codec_type"].as_str() {
                Some("video") => {
                    // cover art in mp3 files is a "video" stream: ignore it
                    if s["disposition"]["attached_pic"].as_i64() == Some(1) {
                        continue;
                    }
                    if !has_video {
                        (w, h) = shown_size(s);
                        hdr = Some(is_hdr(s["color_transfer"].as_str().unwrap_or("")));
                    }
                    has_video = true;
                }
                Some("audio") => {
                    if !has_audio {
                        one = s["channels"].as_i64().map(|n| n == 1);
                    }
                    has_audio = true;
                }
                _ => {}
            }
            if dur <= 0.0 {
                dur = s["duration"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0.0);
            }
        }
    }
    // (what playback asks about it later is known now)
    BEGINS.note(path, begins(&v));
    if let Some(one) = one {
        MONO.note(path, one);
    }
    if let Some(hdr) = hdr {
        HDR.note(path, hdr);
    }
    let is_image = IMAGE_EXTS.contains(&ext.as_str()) && !(ext == "gif" && dur > 0.2);
    let kind = if is_image {
        MediaKind::Image
    } else if has_video {
        MediaKind::Video
    } else if has_audio {
        MediaKind::Audio
    } else {
        return Err(anyhow!("no audio or video streams found"));
    };
    if kind == MediaKind::Image {
        dur = DEFAULT_IMAGE_SECS;
    }
    if dur <= 0.0 {
        return Err(anyhow!("could not determine duration"));
    }
    let cursor_log = cursor_log_for(path).filter(|p| p.exists());
    Ok(MediaItem {
        id,
        path: path.to_path_buf(),
        kind,
        duration: dur,
        width: w,
        height: h,
        has_audio,
        cursor_layer: cursor_log.as_ref().is_some_and(|l| cursor_log_cached(l).layer),
        cursor_log,
    })
}

/// Filter that keeps showing a video's last picture after its end (sound
/// often goes on a little longer than the picture).
pub const HOLD_LAST: &str = "tpad=stop=-1:stop_mode=clone";

type FactKey = (PathBuf, u64);

/// Something about files that ffprobe has to be asked for, remembered.
struct Fact<T = bool>(std::sync::Mutex<std::collections::BTreeMap<FactKey, T>>);

static MONO: Fact = Fact::new();
static HDR: Fact = Fact::new();
/// The time of its first moment: not always 0. (None: it doesn't say.)
static BEGINS: Fact<Option<f64>> = Fact::new();
/// Files that couldn't be asked, and when: not again right away.
static UNKNOWN: Fact<std::time::Instant> = Fact::new();

impl<T: Copy> Fact<T> {
    const fn new() -> Self {
        Self(std::sync::Mutex::new(std::collections::BTreeMap::new()))
    }
    fn key(path: &Path) -> FactKey {
        (path.to_path_buf(), std::fs::metadata(path).map(|m| m.len()).unwrap_or(0))
    }
    fn note(&self, path: &Path, yes: T) {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).insert(Self::key(path), yes);
    }
    fn known(&self, path: &Path) -> Option<T> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).get(&Self::key(path)).copied()
    }
}

impl Fact {
    /// The answer. It is found out first, if need be (which can take long: a helper program
    /// has to start) unless this is the interface's own thread.
    fn get(&self, path: &Path) -> bool {
        self.known(path).unwrap_or_else(|| {
            // (a failure isn't an answer: it is asked again a little later)
            if ON_SCREEN.get() || UNKNOWN.known(path).is_some_and(|t| t.elapsed().as_secs() < 10) {
                return false;
            }
            #[cfg(test)]
            test_delay(&path.to_string_lossy());
            if !find_out(path) {
                UNKNOWN.note(path, std::time::Instant::now());
            }
            self.known(path) == Some(true)
        })
    }
}

/// ffprobe's answer to what playback wants to know about a file, all at once:
/// a helper program can take long to start. False: it couldn't say.
fn find_out(path: &Path) -> bool {
    let mut c = ffprobe();
    c.args(["-v", "error", "-show_entries", "format=start_time:stream=codec_type,channels,color_transfer:stream_disposition=attached_pic", "-of", "json"]).arg(path);
    let Ok(o) = output_within(c, READ_LIMIT) else { return false };
    let Some(v) = serde_json::from_slice::<serde_json::Value>(&o.stdout).ok().filter(|_| o.status.success()) else { return false };
    let none = vec![];
    let streams = v["streams"].as_array().unwrap_or(&none);
    let first = |what: &str| streams.iter().find(|s| s["codec_type"] == what && s["disposition"]["attached_pic"].as_i64() != Some(1));
    MONO.note(path, first("audio").is_some_and(|s| s["channels"].as_i64() == Some(1)));
    HDR.note(path, first("video").is_some_and(|s| is_hdr(s["color_transfer"].as_str().unwrap_or(""))));
    BEGINS.note(path, begins(&v));
    true
}

fn begins(v: &serde_json::Value) -> Option<f64> {
    v["format"]["start_time"].as_str()?.parse().ok()
}

/// The time of a file's first moment, if that has been looked up. (Kinds of
/// files that don't say begin at 0.)
pub fn begins_at(path: &Path) -> Option<f64> {
    BEGINS.known(path).map(|b| b.unwrap_or(0.0))
}

/// A preview copy: made by CamTux, so there is nothing to find out.
pub fn is_a_copy(path: &Path) {
    HDR.note(path, false);
    BEGINS.note(path, Some(0.0));
}

/// Tests: pretend a helper program takes long to start for this file
/// ("takes-long-1200.mp4": 1.2 seconds).
#[cfg(test)]
pub fn test_delay(path: &str) {
    if let Some(ms) = path.split_once("takes-long-").and_then(|(_, r)| r.split_once('.')).and_then(|(n, _)| n.parse().ok()) {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}

#[cfg(test)]
pub fn forget_facts(path: &Path) {
    let key = Fact::<bool>::key(path);
    for f in [&MONO, &HDR] {
        f.0.lock().unwrap().remove(&key);
    }
    BEGINS.0.lock().unwrap().remove(&key);
}

thread_local! {
    static ON_SCREEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// This thread draws the window: it never waits for a helper program.
pub fn never_wait_here() {
    ON_SCREEN.set(true);
}

/// Is everything known that playing this file's sound needs?
pub fn sound_known(path: &Path) -> bool {
    MONO.known(path).is_some()
}

/// Filter for the sound of a file with one channel: heard at full strength on
/// both sides. (ffmpeg's own way makes it 3 dB quieter.) Empty for
/// everything else. Ends in a comma.
pub fn mono(path: &Path) -> &'static str {
    let one = MONO.get(path);
    if one { "pan=stereo|c0=c0|c1=c0," } else { "" }
}

fn is_hdr(transfer: &str) -> bool {
    transfer.contains("smpte2084") || transfer.contains("arib-std-b67")
}

/// Filters that bring an HDR video (most newer phones record that) back to
/// ordinary colours; without them it looks grey and washed out. Empty for
/// everything else. Ends in a comma.
pub fn sdr(path: &Path) -> &'static str {
    static CAN: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let hdr = HDR.get(path);
    // (an ffmpeg built without zimg can't do it)
    if hdr && *CAN.get_or_init(|| ffmpeg().arg("-filters").output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(" zscale "))) {
        "zscale=t=linear:npl=203,format=gbrpf32le,zscale=p=bt709,tonemap=mobius:desat=0,zscale=t=bt709:m=bt709:r=tv,format=yuv420p,"
    } else {
        ""
    }
}

/// Size as shown: the stored size, turned by a phone's rotation flag and
/// widened by non-square pixels (ffmpeg turns the picture itself).
fn shown_size(s: &serde_json::Value) -> (u32, u32) {
    let (mut w, mut h) = (s["width"].as_u64().unwrap_or(0) as u32, s["height"].as_u64().unwrap_or(0) as u32);
    if let Some((a, b)) = s["sample_aspect_ratio"].as_str().and_then(|r| r.split_once(':')).and_then(|(a, b)| Some((a.parse::<f64>().ok()?, b.parse::<f64>().ok()?)))
        && a > 0.0
        && b > 0.0
        && (a / b - 1.0).abs() > 0.01
        && (0.2..5.0).contains(&(a / b))
    {
        w = (w as f64 * a / b).round() as u32;
    }
    let turn = s["side_data_list"]
        .as_array()
        .and_then(|l| l.iter().find_map(|d| d["rotation"].as_f64()))
        .or_else(|| s["tags"]["rotate"].as_str().and_then(|r| r.parse().ok()))
        .unwrap_or(0.0);
    if ((turn / 90.0).round() as i64).rem_euclid(2) == 1 {
        std::mem::swap(&mut w, &mut h);
    }
    (w, h)
}

const SIZE_ENTRIES: &str = "width,height,sample_aspect_ratio:stream_side_data=rotation:stream_tags=rotate";

/// Decode a single frame (RGBA, straight alpha) scaled to fit in max_w x max_h.
pub fn grab_frame(path: &Path, at: f64, max_w: u32, max_h: u32) -> Result<(u32, u32, Vec<u8>)> {
    if !is_safe_media_path(path) {
        return Err(anyhow!("not a local file"));
    }
    let mut tmp_probe = ffprobe();
    tmp_probe.args(["-v", "error", "-select_streams", "v:0", "-show_entries", &format!("stream={SIZE_ENTRIES}"), "-of", "json"]).arg(path);
    let tmp_probe = output_within(tmp_probe, READ_LIMIT)?;
    let v: serde_json::Value = serde_json::from_slice(&tmp_probe.stdout).unwrap_or_default();
    let (sw, sh) = match shown_size(&v["streams"][0]) {
        (0, _) | (_, 0) => (16.0, 9.0),
        (w, h) => (w as f64, h as f64),
    };
    let k = (max_w as f64 / sw).min(max_h as f64 / sh).min(1.0);
    let w = ((sw * k) as u32).max(2) & !1;
    let h = ((sh * k) as u32).max(2) & !1;
    let mut cmd = ffmpeg();
    let mut pick = String::new();
    if at > 0.0 {
        // what is on screen at that moment, even if it came long before or
        // was the last one
        cmd.args(["-noaccurate_seek", "-ss", &format!("{at:.6}")]);
        pick = format!("{HOLD_LAST},fps=100:start_time=0,");
    }
    cmd.args(["-protocol_whitelist", PROTOCOLS, "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-an", "-vf"])
        .arg(format!("{pick}scale={w}:{h},{}format=rgba", if !IMAGE_EXTS.iter().any(|e| path.extension().is_some_and(|x| x.eq_ignore_ascii_case(e))) { sdr(path) } else { "" }))
        .args(["-f", "rawvideo", "-pix_fmt", "rgba", "-"]);
    let out = output_within(cmd, READ_LIMIT)?;
    let need = (w * h * 4) as usize;
    if out.stdout.len() < need {
        return Err(anyhow!("frame decode failed"));
    }
    Ok((w, h, out.stdout[..need].to_vec()))
}

pub const PEAKS_PER_SEC: f64 = 100.0;

/// Peak amplitude (0..1) per 10 ms of audio, cached on disk.
pub fn peaks(path: &Path) -> Result<Vec<f32>> {
    if !is_safe_media_path(path) {
        return Err(anyhow!("not a local file"));
    }
    let meta = std::fs::metadata(path)?;
    let key = format!(
        "{:x}",
        hash_str(&format!(
            "{}|{}|{:?}",
            path.display(),
            meta.len(),
            meta.modified().ok()
        ))
    );
    let cache = cache_dir().join(format!("{key}.v2.peaks"));
    if let Ok(bytes) = std::fs::read(&cache) {
        // mark it as used so the 90-day prune keeps caches in active use
        if let Ok(f) = std::fs::File::options().write(true).open(&cache) {
            let _ = f.set_modified(std::time::SystemTime::now());
        }
        return Ok(bytes.iter().map(|b| *b as f32 / 255.0).collect());
    }
    let rate = 8000u32;
    let mut cmd = ffmpeg();
    cmd.args(["-protocol_whitelist", PROTOCOLS, "-i"]).arg(path).args(["-vn", "-ac", "1", "-ar", &rate.to_string(), "-f", "s16le", "-"]);
    // decoding to 8 kHz mono runs hundreds of times faster than real time:
    // allow 10 minutes for the longest recordings, then give up on a stall
    let bytes = peak_bytes(cmd, rate, PEAKS_LIMIT)?;
    let _ = std::fs::write(&cache, &bytes);
    Ok(bytes.iter().map(|b| *b as f32 / 255.0).collect())
}

/// How long one ffprobe / frame grab may take before it counts as stalled.
pub const READ_LIMIT: std::time::Duration = std::time::Duration::from_secs(30);
/// How long a waveform decode may take.
pub const PEAKS_LIMIT: std::time::Duration = std::time::Duration::from_secs(600);

/// Run a reader with a time limit: a stalled ffprobe or ffmpeg (a hung
/// network mount, a file that never ends) is killed instead of keeping an
/// import, and everything waiting for it, busy forever.
pub fn output_within(mut cmd: Command, limit: std::time::Duration) -> std::io::Result<std::process::Output> {
    use std::io::Read;
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = crate::system::spawn_helper(cmd)?;
    let (mut so, mut se) = (child.stdout.take(), child.stderr.take());
    let out = std::thread::spawn(move || {
        let mut v = vec![];
        if let Some(s) = so.as_mut() {
            let _ = s.read_to_end(&mut v);
        }
        v
    });
    let err = std::thread::spawn(move || {
        let mut v = vec![];
        if let Some(s) = se.as_mut() {
            let _ = s.read_to_end(&mut v);
        }
        v
    });
    let deadline = std::time::Instant::now() + limit;
    let status = loop {
        if let Some(st) = child.try_wait()? {
            break st;
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "the file took too long to read"));
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    };
    Ok(std::process::Output { status, stdout: out.join().unwrap_or_default(), stderr: err.join().unwrap_or_default() })
}

/// Peak bytes (sqrt-scaled, 0..255, one per 10 ms) from a decoder writing
/// s16le mono at `rate` to stdout, killed if it runs past `limit`.
fn peak_bytes(mut cmd: Command, rate: u32, limit: std::time::Duration) -> Result<Vec<u8>> {
    cmd.stdout(Stdio::piped());
    let mut child = crate::system::spawn_helper(cmd)?;
    let mut stdout = child.stdout.take().ok_or_else(|| anyhow!("no output"))?;
    // read on a thread of its own: a stalled decoder (or something holding
    // its pipe open) can't keep this one waiting past the limit
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(read_peaks(&mut stdout, rate));
    });
    let r = rx.recv_timeout(limit);
    if r.is_err() {
        let _ = child.kill();
    }
    let _ = child.wait();
    let out = match r {
        Ok(r) => r?,
        Err(_) => return Err(anyhow!("the waveform took too long to read")),
    };
    Ok(out.iter().map(|v| (v.sqrt() * 255.0) as u8).collect())
}

fn read_peaks(stdout: &mut impl std::io::Read, rate: u32) -> std::io::Result<Vec<f32>> {
    let per = (rate as f64 / PEAKS_PER_SEC) as usize;
    let mut buf = vec![0u8; per * 2 * 256];
    let mut out = Vec::new();
    let mut cur_max = 0i32;
    let mut count = 0usize;
    let mut carry: Option<u8> = None;
    loop {
        let n = stdout.read(&mut buf)?;
        if n == 0 {
            break;
        }
        let mut i = 0;
        let mut data: Vec<u8> = Vec::with_capacity(n + 1);
        if let Some(c) = carry.take() {
            data.push(c);
        }
        data.extend_from_slice(&buf[..n]);
        while i + 1 < data.len() {
            let s = i16::from_le_bytes([data[i], data[i + 1]]) as i32;
            cur_max = cur_max.max(s.abs());
            count += 1;
            if count == per {
                out.push((cur_max as f32 / 32768.0).min(1.0));
                cur_max = 0;
                count = 0;
            }
            i += 2;
        }
        if i < data.len() {
            carry = Some(data[i]);
        }
    }
    if count > 0 {
        out.push((cur_max as f32 / 32768.0).min(1.0));
    }
    Ok(out)
}

/// FNV-1a: a fixed hash, so on-disk cache names survive toolchain updates
/// (std's DefaultHasher makes no such promise).
#[cfg(test)]
pub fn hash_bytes(b: &[u8]) -> u64 {
    use std::hash::Hasher;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    h.write(b);
    h.finish()
}

pub fn hash_str(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Cursor samples recorded on X11: (seconds, x, y) in screen pixels.
/// One cursor sample: time (s), position (recording pixels), pressed
/// buttons (bit 0 = left, bit 1 = right) and the cursor image's serial.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CursorSample(pub f32, pub f32, pub f32, #[serde(default)] pub u8, #[serde(default)] pub u32);

/// A cursor image as XFixes reports it (premultiplied ARGB).
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CursorImage {
    pub serial: u32,
    pub w: u16,
    pub h: u16,
    pub xhot: u16,
    pub yhot: u16,
    pub argb: Vec<u32>,
}

/// Where the cursor log of a recorded screen is: "cursor.json" beside
/// "screen.mp4", "cursor-2.json" beside "screen-2.mp4".
pub fn cursor_log_for(video: &Path) -> Option<PathBuf> {
    let stem = video.file_stem()?.to_str()?;
    let n = stem.strip_prefix("screen")?;
    let ok = n.is_empty() || n.strip_prefix('-').is_some_and(|n| n.parse::<u32>().is_ok());
    ok.then(|| video.parent().map(|p| p.join(format!("cursor{n}.json"))))?
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CursorLog {
    /// True when the cursor is NOT in the video and CamTux draws it.
    #[serde(default)]
    pub layer: bool,
    pub samples: Vec<CursorSample>,
    #[serde(default)]
    pub images: Vec<CursorImage>,
}

impl CursorLog {
    pub fn at(&self, t: f32) -> Option<(f32, f32)> {
        let log = &self.samples;
        if log.is_empty() {
            return None;
        }
        let i = log.partition_point(|s| s.0 <= t);
        if i == 0 {
            return Some((log[0].1, log[0].2));
        }
        if i >= log.len() {
            let l = log[log.len() - 1];
            return Some((l.1, l.2));
        }
        let (a, b) = (log[i - 1], log[i]);
        let k = if b.0 > a.0 { (t - a.0) / (b.0 - a.0) } else { 0.0 };
        Some((a.1 + (b.1 - a.1) * k, a.2 + (b.2 - a.2) * k))
    }
    /// Position averaged over `window` seconds either side (smoothing).
    pub fn smooth_at(&self, t: f32, window: f32) -> Option<(f32, f32)> {
        if window <= 0.01 {
            return self.at(t);
        }
        let n = 15;
        let (mut x, mut y, mut wsum) = (0.0, 0.0, 0.0);
        for i in 0..n {
            let u = i as f32 / (n - 1) as f32 * 2.0 - 1.0;
            let w = 1.0 - u.abs() * 0.8;
            let (px, py) = self.at(t + u * window)?;
            x += px * w;
            y += py * w;
            wsum += w;
        }
        Some((x / wsum, y / wsum))
    }
    /// The sample in force at `t`.
    pub fn sample(&self, t: f32) -> Option<CursorSample> {
        let i = self.samples.partition_point(|s| s.0 <= t);
        self.samples.get(i.saturating_sub(1)).copied()
    }
    /// Button presses (time, button bit) in `[t0, t1]`.
    pub fn presses(&self, t0: f32, t1: f32) -> Vec<(f32, u8)> {
        let mut out = vec![];
        let mut prev = 0u8;
        for s in &self.samples {
            let newly = s.3 & !prev;
            prev = s.3;
            if s.0 < t0 {
                continue;
            }
            if s.0 > t1 {
                break;
            }
            for bit in [1u8, 2] {
                if newly & bit != 0 {
                    out.push((s.0, bit));
                }
            }
        }
        out
    }
}

/// A parsed cursor log, shared between the renderer, click sounds and the
/// panels; re-read only when the file changes.
pub fn cursor_log_cached(path: &Path) -> std::sync::Arc<CursorLog> {
    use std::sync::{Arc, Mutex, OnceLock};
    type Cache = Mutex<std::collections::HashMap<PathBuf, (Option<std::time::SystemTime>, Arc<CursorLog>)>>;
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    let cache = CACHE.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
    if let Ok(c) = cache.lock()
        && let Some((t, log)) = c.get(path)
        && *t == mtime
    {
        return log.clone();
    }
    let log = Arc::new(load_cursor_log(path));
    if let Ok(mut c) = cache.lock() {
        if c.len() > 32 {
            c.clear();
        }
        c.insert(path.to_path_buf(), (mtime, log.clone()));
    }
    log
}

/// Read a cursor log: the current format, or the older plain list of
/// (t, x, y) samples.
/// Largest cursor log CamTux reads (the recorder stays well under it).
pub const CURSOR_LOG_MAX_BYTES: u64 = 64 << 20;

/// A cursor log is present but too large to read.
pub fn cursor_log_too_big(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.len() > CURSOR_LOG_MAX_BYTES)
}

pub fn load_cursor_log(path: &Path) -> CursorLog {
    if std::fs::metadata(path).map(|m| m.len() > CURSOR_LOG_MAX_BYTES).unwrap_or(true) {
        return CursorLog::default();
    }
    let Ok(s) = std::fs::read_to_string(path) else { return CursorLog::default() };
    let mut l = serde_json::from_str::<CursorLog>(&s).unwrap_or_else(|_| {
        // logs from before cursor images and buttons
        let old = serde_json::from_str::<Vec<(f32, f32, f32)>>(&s).unwrap_or_default();
        CursorLog { layer: false, samples: old.into_iter().map(|(t, x, y)| CursorSample(t, x, y, 0, 0)).collect(), images: vec![] }
    });
    sanitize_cursor_log(&mut l);
    l
}

/// Finite, sane, in-order samples only (a hand-edited or old log can't make
/// effects or click tracks run off to absurd times), and sane images.
fn sanitize_cursor_log(l: &mut CursorLog) {
    l.samples.retain(|s| s.0.is_finite() && s.1.is_finite() && s.2.is_finite() && (-60.0..=7.0 * 86400.0).contains(&s.0));
    l.samples.sort_by(|a, b| a.0.total_cmp(&b.0));
    l.images.retain(|i| i.w <= 512 && i.h <= 512 && i.argb.len() == i.w as usize * i.h as usize);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// B1 from re-review #9: logs in the old form get the same clean-up, and
    /// a project whose log is too big says so when opened.
    /// Emptying the folder of the working files takes what can be made
    /// again, and nothing that somebody else put there.
    #[test]
    fn only_working_files_are_deleted() {
        let d = std::env::temp_dir().join(format!("camtux-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let c = d.join(WORK);
        // (written by a CamTux that runs: this one)
        let half = format!("preview/1f2e3d4c5b6a7988.v3.{}.part", std::process::id());
        let ours = ["preview/1f2e3d4c5b6a7988.v3.mp4", &half, "clicks/00aa11bb22cc33dd-0.mka", "00aa11bb22cc33dd.v2.peaks"];
        let others = ["preview/holiday.mov", "preview/20261230.mp4", "my film.mp4", "notes.txt", "clicks/song.mp3", "clicks/song.flac", "work-meeting.mp4", "work-1.mp4", "work-2026-07.mp4", "work-2026-07.flac", "preview/20261230.v1.mp4", "camtux-work-1-2.mov", "graph-2026-12.png", "deadbeef.txt", "x.part"];
        std::fs::create_dir_all(&d).unwrap();
        work_folder(&d).unwrap();
        for f in ours.iter().chain(&others) {
            std::fs::create_dir_all(c.join(f).parent().unwrap()).unwrap();
            std::fs::write(c.join(f), "12345").unwrap();
            let name = f.rsplit('/').next().unwrap();
            assert_eq!(is_work_file(name), ours.contains(f), "{f}");
        }
        for real in ["0123456789abcdef-0.812-3.part", "camtux-work-812-3.f32", "camtux-graph-812-0.txt", "camtux-work-812-3.pass-0.log.mbtree", "0123456789abcdef.mka"] {
            assert!(is_work_file(real), "{real}");
        }
        // (one that is being written just now is finished first)
        assert_eq!((cache_size(&c), clear_cache(&c), cache_size(&c)), (20, 15, 5));
        let half = std::fs::File::options().write(true).open(c.join(ours[1])).unwrap();
        half.set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(900)).unwrap();
        drop(half);
        assert_eq!((clear_cache(&c), cache_size(&c)), (5, 0));
        // what an export or auto captions left behind counts, too: at once when
        // the CamTux that made it is gone, else when it is a day old
        const GONE: u32 = 4_294_001;
        assert!(emptied(&c) && !emptied(&d.join("no disk").join(WORK)));
        for (pid, goes) in [(GONE, true), (std::process::id(), false)] {
            let speech = c.join(format!("asr-{pid}"));
            std::fs::create_dir_all(&speech).unwrap();
            let left = [c.join(format!("0123456789abcdef-0.{pid}-3.part")), c.join(format!("camtux-work-{pid}-3.f32")), c.join(format!("camtux-work-{pid}-3.pass-0.log")), speech.join("speech.wav")];
            for f in &left {
                std::fs::write(f, "1").unwrap();
                assert_eq!(whose(f), Some(pid), "{}", f.display());
            }
            // (on a shared disk it could be another computer's)
            assert_eq!((cache_size(&c), emptied(&c), clear_cache(&c)), (4, false, 0));
            assert_eq!(clear(&c, true), if goes { 4 } else { 0 });
            assert!(left.iter().all(|f| f.exists() != goes) && speech.exists() != goes);
        }
        // the names before 0.19, in the folder that is CamTux's anyway: never
        // one that looks like a date
        let s = system_cache_dir();
        assert!(of_an_export("work-48213-3.mp4", &s) && of_an_export("graph-812-0.txt", &s));
        assert!(["work-2026-07.mp4", "work-2026-12.mp4", "work-31-12.txt", "work-1999-1.mp4"].iter().all(|n| !of_an_export(n, &s)) && !of_an_export("work-48213-3.mp4", &c));
        assert!(others.iter().all(|f| c.join(f).exists()) && work_folder(&d).is_ok());
        // a folder of that name that somebody else made isn't taken
        std::fs::remove_file(c.join(OURS)).unwrap();
        assert!(work_folder(&d).is_err() && work_folder(&d.join("nowhere")).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// A file that can't be looked into isn't remembered as one without
    /// anything special.
    #[test]
    fn a_failure_is_no_answer() {
        let f = std::env::temp_dir().join(format!("camtux-no-answer-{}.mp4", std::process::id()));
        std::fs::write(&f, "nothing").unwrap();
        assert_eq!((mono(&f), sdr(&f)), ("", ""));
        assert!(MONO.known(&f).is_none() && HDR.known(&f).is_none() && begins_at(&f).is_none() && UNKNOWN.known(&f).is_some());
        let _ = std::fs::remove_file(&f);
    }

    #[test]
    fn every_cursor_log_form_is_sanitised() {
        let dir = std::env::temp_dir().join(format!("camtux-logs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let old = dir.join("old.json");
        std::fs::write(&old, "[[3.0, 1.0, 1.0], [1e9, 2.0, 2.0], [1.0, 3.0, 3.0], [-500.0, 0.0, 0.0]]").unwrap();
        let l = load_cursor_log(&old);
        let ts: Vec<f32> = l.samples.iter().map(|s| s.0).collect();
        assert_eq!(ts, vec![1.0, 3.0]);
        // current form, too
        let new = dir.join("new.json");
        std::fs::write(&new, r#"{"layer":false,"samples":[[5.0,0,0,0,0],[2.0,0,0,1,0],[1e12,0,0,0,0]],"images":[]}"#).unwrap();
        let ts: Vec<f32> = load_cursor_log(&new).samples.iter().map(|s| s.0).collect();
        assert_eq!(ts, vec![2.0, 5.0]);
        // an oversized log next to a video: a note when the project opens
        let video = dir.join("screen.mp4");
        std::fs::write(&video, "x").unwrap();
        let big = dir.join("cursor.json");
        std::fs::File::create(&big).unwrap().set_len(CURSOR_LOG_MAX_BYTES + 1).unwrap();
        assert!(cursor_log_too_big(&big));
        let mut p = crate::model::Project::default();
        let id = p.new_id();
        p.media.push(MediaItem { id, path: video, kind: MediaKind::Video, duration: 4.0, width: 10, height: 10, has_audio: false, cursor_log: Some(big), cursor_layer: false });
        let notes = p.validate();
        assert!(notes.iter().any(|n| n.contains("cursor log is too large")), "{notes:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(all(test, unix))]
mod limit_tests {
    use super::*;

    /// L4 from re-review #12: a reader that stalls is killed, so an import
    /// (and the recording guard waiting for it) always finishes.
    #[test]
    fn stalled_readers_are_cut_off() {
        let t = std::time::Instant::now();
        let mut cmd = crate::proc::command("sh");
        cmd.args(["-c", "sleep 20"]);
        let r = output_within(cmd, std::time::Duration::from_millis(300));
        assert_eq!(r.unwrap_err().kind(), std::io::ErrorKind::TimedOut);
        assert!(t.elapsed().as_secs_f64() < 2.0, "{:?}", t.elapsed());
        // a waveform decoder that hangs half-way
        let t = std::time::Instant::now();
        let mut cmd = crate::proc::command("sh");
        cmd.args(["-c", "head -c 3200 /dev/zero; sleep 20"]);
        assert!(peak_bytes(cmd, 8000, std::time::Duration::from_millis(300)).is_err());
        assert!(t.elapsed().as_secs_f64() < 2.0, "{:?}", t.elapsed());
        // and ones that finish are read in full
        let mut cmd = crate::proc::command("sh");
        cmd.args(["-c", "printf 'hi'; printf 'oops' >&2"]);
        let o = output_within(cmd, std::time::Duration::from_secs(10)).unwrap();
        assert_eq!((o.stdout.as_slice(), o.stderr.as_slice()), (b"hi".as_slice(), b"oops".as_slice()));
        let mut cmd = crate::proc::command("sh");
        cmd.args(["-c", "head -c 3200 /dev/zero"]);
        // 1600 samples at 8 kHz = 0.2 s = 20 peaks of silence
        assert_eq!(peak_bytes(cmd, 8000, std::time::Duration::from_secs(10)).unwrap(), vec![0u8; 20]);
    }
}
