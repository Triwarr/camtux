//! Screen / audio / webcam recorder.
//!
//! * X11: ffmpeg x11grab, plus a cursor-position log for cursor effects.
//! * Wayland: xdg-desktop-portal ScreenCast -> PipeWire -> gst-launch
//!   (pipewiresrc) -> raw frames -> ffmpeg encoder.
//! * Microphone and system audio via PulseAudio/PipeWire-pulse (ffmpeg -f pulse),
//!   webcam via V4L2. Each source is written to its own file so they land
//!   on separate timeline tracks.
//! * Windows: see `record_win.rs` (gdigrab, WASAPI, DirectShow).
// (the Linux recorders use more of this module's shared pieces)
#![cfg_attr(not(target_os = "linux"), allow(unused_imports, dead_code))]

#[cfg(target_os = "linux")]
use anyhow::anyhow;
use anyhow::{Context, Result};
use std::io::Write;
#[cfg(target_os = "linux")]
use std::os::fd::{AsRawFd, OwnedFd};
#[cfg(target_os = "linux")]
use std::os::unix::process::CommandExt;
#[cfg(target_os = "linux")]
use std::sync::mpsc::Sender;
#[cfg(target_os = "linux")]
use x11rb::connection::Connection;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[cfg(windows)]
#[path = "record_win.rs"]
mod win;
#[cfg(windows)]
pub use win::*;

#[cfg(target_os = "macos")]
#[path = "record_mac.rs"]
mod mac;
#[cfg(target_os = "macos")]
pub use mac::*;

#[path = "record_pause.rs"]
mod pause;
pub use pause::Pace;
#[path = "record_screen.rs"]
mod screen;

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct RecordSettings {
    pub fps: u32,
    pub record_screen: bool,
    pub mic: Option<String>,
    pub system_audio: bool,
    /// Output device to capture for system audio (None = the default output).
    pub system_device: Option<String>,
    pub webcam: Option<String>,
    pub countdown: u32,
    pub minimize: bool,
    pub out_root: PathBuf,
    /// Which part of the desktop.
    pub region: Region,
    /// X11: record the cursor as its own layer (resize, hide, smooth later).
    pub cursor_layer: bool,
    /// Note the keyboard shortcuts, to show them in the video (see `keys`).
    pub keys: bool,
    /// Show a frame around the area and the time on the screen (see `marks`).
    pub marks: bool,
}

impl Default for RecordSettings {
    fn default() -> Self {
        Self {
            fps: 30,
            record_screen: true,
            mic: Some("default".into()),
            system_audio: true,
            system_device: None,
            webcam: None,
            countdown: 3,
            minimize: true,
            out_root: dirs::video_dir()
                .unwrap_or_else(|| dirs::home_dir().unwrap_or_default())
                .join("CamTux"),
            region: Region::Screen(0),
            cursor_layer: true,
            keys: false,
            marks: true,
        }
    }
}

/// What is recorded of the desktop: (x, y, w, h) in pixels where it's an area.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Region {
    /// One screen (0: the main one).
    Screen(usize),
    /// Every screen together.
    All,
    Area(i32, i32, u32, u32),
}

impl Region {
    /// Where that is now (None: the whole desktop). A screen that isn't
    /// there any more gives the main one.
    pub fn area(self) -> Option<(i32, i32, u32, u32)> {
        match self {
            Region::All => None,
            Region::Area(x, y, w, h) => Some((x, y, w, h)),
            Region::Screen(n) => {
                let s = crate::system::screens();
                s.get(n).or(s.iter().find(|s| s.primary)).or(s.first()).map(|s| s.area)
            }
        }
    }
}

/// What of an area lies on the desktop: that is recorded. (One that lies
/// outside of it altogether, on a screen that is gone, is moved to its edge.)
pub fn on_the_desktop(area: (i32, i32, u32, u32), screens: &[crate::system::Screen]) -> (i32, i32, u32, u32) {
    let Some((l, t, w, h)) = whole_desktop(screens) else { return area };
    let one = |at: i32, long: u32, from: i32, all: u32| {
        let (end, to) = (at.saturating_add_unsigned(long), from + all as i32);
        if end - 16 < from || at > to - 16 {
            let at = at.clamp(from, (to - long.min(all) as i32).max(from));
            return (at, long.min(all) & !1);
        }
        (at.max(from), (end.min(to) - at.max(from)) as u32 & !1)
    };
    let ((x, w), (y, h)) = (one(area.0, area.2, l, w), one(area.1, area.3, t, h));
    (x, y, w.max(16), h.max(16))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Source {
    Screen,
    Camera,
    Microphone,
    System,
}

impl Source {
    pub const ALL: [Source; 4] = [Source::Screen, Source::Camera, Source::Microphone, Source::System];
    pub fn label(self) -> &'static str {
        match self {
            Source::Screen => "Screen",
            Source::Camera => "Camera",
            Source::Microphone => "Microphone",
            Source::System => "System audio",
        }
    }
    fn file(self) -> (&'static str, &'static str) {
        match self {
            Source::Screen => ("screen", "mp4"),
            Source::Camera => ("webcam", "mp4"),
            Source::Microphone => ("microphone", "wav"),
            Source::System => ("system-audio", "wav"),
        }
    }
    /// What a file of a recording is, by its name ("screen-2.mp4").
    pub fn of(path: &Path) -> Option<Source> {
        let stem = path.file_stem()?.to_string_lossy().to_string();
        let ext = path.extension()?.to_string_lossy().to_string();
        Source::ALL.into_iter().find(|s| {
            let (n, e) = s.file();
            ext == e && stem.strip_prefix(n).is_some_and(|r| r.is_empty() || r.strip_prefix('-').is_some_and(|d| d.parse::<u32>().is_ok()))
        })
    }
    fn sound(self) -> bool {
        matches!(self, Source::Microphone | Source::System)
    }
}

/// One recorded file.
#[derive(Clone, Debug)]
pub struct Take {
    pub source: Source,
    pub file: PathBuf,
    /// Seconds it began after the first one.
    pub offset: f64,
    /// Its clock against the computer's: 1.0001 is a sound card that runs a
    /// little fast (a third of a second in an hour).
    pub speed: f64,
}

#[derive(Clone, Debug, Default)]
pub struct RecordedFiles {
    pub dir: PathBuf,
    pub takes: Vec<Take>,
    /// Seconds after the first one began when the countdown was over. What
    /// is before that isn't shown.
    pub begins: f64,
    /// What went wrong on the way.
    pub troubles: Vec<String>,
}

impl RecordedFiles {
    #[cfg(test)]
    pub fn file(&self, s: Source) -> Option<PathBuf> {
        self.takes.iter().find(|t| t.source == s).map(|t| t.file.clone())
    }
}

/// The mark in a recording's folder until it is on a timeline: one that is
/// still there later belongs to a recording that CamTux never finished.
const UNFINISHED: &str = "unfinished";

pub fn mark_finished(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(UNFINISHED));
    let _ = std::fs::remove_file(dir.join(TIMES));
}

/// When each file of a recording began, noted while it runs: after a crash
/// this is all there is to line them up by.
const TIMES: &str = "times.json";

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Times {
    /// Seconds after the first of them began, by file name.
    files: std::collections::BTreeMap<String, f64>,
    /// When the cursor log's clock began, likewise (None: the log is on the
    /// video's clock already).
    cursor: Option<f64>,
    /// The same for the log of shortcuts.
    #[serde(default)]
    keys: Option<f64>,
    /// See [`RecordedFiles::begins`].
    #[serde(default)]
    begins: f64,
}

impl Times {
    fn read(dir: &Path) -> Times {
        std::fs::read_to_string(dir.join(TIMES)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }
    fn write(&self, dir: &Path) {
        let (f, tmp) = (dir.join(TIMES), dir.join("times.part"));
        if serde_json::to_string(self).is_ok_and(|s| std::fs::write(&tmp, s).is_ok()) {
            let _ = crate::proc::rename(&tmp, &f);
        }
    }
}

/// Put the cursor log on the clock of each video of the screen (there is
/// more than one when the recorder had to be started again). `began`: when
/// the log's clock began, in the same time as the takes' offsets.
fn cursor_for_each(dir: &Path, takes: &[Take], began: f64) {
    let log = dir.join("cursor.json");
    if !log.is_file() {
        return;
    }
    let screens = || takes.iter().filter(|t| t.source == Source::Screen);
    for t in screens() {
        let Some(own) = crate::media::cursor_log_for(&t.file).filter(|p| *p != log) else { continue };
        if std::fs::copy(&log, &own).is_ok() {
            shift_cursor_log(&own, (t.offset - began) as f32);
        }
    }
    if let Some(t) = screens().find(|t| crate::media::cursor_log_for(&t.file).is_some_and(|p| p == log)) {
        shift_cursor_log(&log, (t.offset - began) as f32);
    }
}

/// The videos of the screen, and when each began.
fn screens_of(takes: &[Take]) -> Vec<(PathBuf, f64)> {
    takes.iter().filter(|t| t.source == Source::Screen).map(|t| (t.file.clone(), t.offset)).collect()
}

/// `a` - `b` in seconds, whichever came first.
fn between(a: Instant, b: Instant) -> f64 {
    a.saturating_duration_since(b).as_secs_f64() - b.saturating_duration_since(a).as_secs_f64()
}

/// Recordings that were never finished (a crash, a power cut), newest first,
/// and whether there is one that is still being written to: just after a
/// crash that is settled in a few seconds, so look again then.
pub fn unfinished(root: &Path) -> (Vec<RecordedFiles>, bool) {
    let Ok(rd) = std::fs::read_dir(root) else { return (vec![], false) };
    let mut busy = false;
    let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|d| d.join(UNFINISHED).is_file()).collect();
    dirs.sort();
    dirs.reverse();
    let found = dirs
        .into_iter()
        .filter_map(|d| {
            // (one that another CamTux is making right now is still growing)
            let files: Vec<PathBuf> = std::fs::read_dir(&d).ok()?.flatten().map(|e| e.path()).filter(|p| Source::of(p).is_some()).collect();
            let growing = files.iter().any(|f| std::fs::metadata(f).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a.as_secs() < 4));
            busy |= growing;
            if growing {
                return None;
            }
            let times = Times::read(&d);
            let mut takes: Vec<Take> = files.into_iter().filter(|f| std::fs::metadata(f).is_ok_and(|m| m.len() > 1024)).filter_map(|f| Some(Take { source: Source::of(&f)?, offset: f.file_name().and_then(|n| times.files.get(n.to_string_lossy().as_ref())).copied().unwrap_or(0.0).max(0.0), file: f, speed: 1.0 })).collect();
            takes.sort_by(|a, b| a.offset.total_cmp(&b.offset).then(a.file.cmp(&b.file)));
            if takes.is_empty() {
                return None;
            }
            if let Some(began) = times.cursor {
                cursor_for_each(&d, &takes, began);
            }
            let times_begin = if times.begins.is_finite() { times.begins.clamp(0.0, 60.0) } else { 0.0 };
            if let Some(began) = times.keys {
                crate::keys::for_each(&d, &screens_of(&takes), began);
            }
            if times.cursor.is_some() || times.keys.is_some() {
                Times { cursor: None, keys: None, ..times }.write(&d);
            }
            let begins = times_begin;
            Some(RecordedFiles { dir: d, takes, begins, troubles: vec![] })
        })
        .collect();
    (found, busy)
}

#[cfg(target_os = "linux")]
pub fn is_wayland() -> bool {
    match std::env::var("XDG_SESSION_TYPE").as_deref() {
        Ok("wayland") => true,
        Ok("x11") => false,
        _ => std::env::var("WAYLAND_DISPLAY").map(|v| !v.is_empty()).unwrap_or(false),
    }
}

#[cfg(target_os = "linux")]
/// (name, description) of capture sources, excluding monitors.
/// Run `pactl` with untranslated labels but UTF-8 intact (`C.UTF-8`),
/// falling back to plain `C` where that locale doesn't exist.
pub fn pactl(args: &[&str]) -> std::io::Result<std::process::Output> {
    let run = |loc: &str| crate::proc::command("pactl").env("LC_ALL", loc).args(args).output();
    match run("C.UTF-8") {
        Ok(o) if o.status.success() && !String::from_utf8_lossy(&o.stderr).contains("locale") => Ok(o),
        _ => run("C"),
    }
}

#[cfg(target_os = "linux")]
pub fn list_mics() -> Vec<(String, String)> {
    let mut v = vec![("default".to_string(), "Default microphone".to_string())];
    if let Ok(out) = pactl(&["list", "sources"]) {
        let s = String::from_utf8_lossy(&out.stdout);
        let mut name = String::new();
        for line in s.lines() {
            let l = line.trim();
            if let Some(n) = l.strip_prefix("Name: ") {
                name = n.to_string();
            } else if let Some(d) = l.strip_prefix("Description: ")
                && !name.ends_with(".monitor") && !name.is_empty() {
                    v.push((name.clone(), d.to_string()));
                }
        }
    }
    v
}

#[cfg(target_os = "linux")]
/// (sink name, description) of the outputs whose sound can be recorded.
pub fn list_outputs() -> Vec<(String, String)> {
    let mut v = vec![];
    if let Ok(out) = pactl(&["list", "sinks"]) {
        let s = String::from_utf8_lossy(&out.stdout);
        let mut name = String::new();
        for line in s.lines() {
            let l = line.trim();
            if let Some(n) = l.strip_prefix("Name: ") {
                name = n.to_string();
            } else if let Some(d) = l.strip_prefix("Description: ")
                && !name.is_empty()
            {
                v.push((name.clone(), d.to_string()));
            }
        }
    }
    v
}

#[cfg(target_os = "linux")]
/// The monitor source that carries an output's sound. Without a named
/// output, the current default one: PulseAudio and PipeWire both accept
/// `@DEFAULT_MONITOR@`, so this works even when `pactl` isn't installed.
pub fn monitor_source(output: Option<&str>) -> String {
    match output {
        Some(sink) if !sink.is_empty() => format!("{sink}.monitor"),
        _ => {
            let s = pactl(&["get-default-sink"]).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
            if s.is_empty() { "@DEFAULT_MONITOR@".into() } else { format!("{s}.monitor") }
        }
    }
}

#[cfg(target_os = "linux")]
pub fn list_webcams() -> Vec<(String, String)> {
    let mut v = vec![];
    if let Ok(rd) = std::fs::read_dir("/sys/class/video4linux") {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            // only capture nodes (index 0) of each device
            let idx = std::fs::read_to_string(e.path().join("index")).unwrap_or_default();
            if idx.trim() != "0" && !idx.trim().is_empty() {
                continue;
            }
            let label = std::fs::read_to_string(e.path().join("name")).unwrap_or_else(|_| n.clone());
            v.push((format!("/dev/{n}"), label.trim().to_string()));
        }
    }
    v.sort();
    v
}

enum Stop {
    /// Write "q" to ffmpeg's stdin.
    Quit,
    /// Send SIGINT (gst-launch -e turns it into EOS).
    #[cfg(target_os = "linux")]
    Interrupt,
    /// Wait for it to exit on its own (stage after a SIGINT'd producer).
    Wait,
}

/// Makes the command that records a source into a file. `true`: the last one
/// failed within moments, so another way may be better.
type Make = Box<dyn Fn(&Path, bool) -> Command + Send>;

struct Proc {
    /// (None: a stage in between, without a file of its own)
    source: Option<Source>,
    child: Child,
    stop: Stop,
    started: Instant,
    file: Option<PathBuf>,
    monitor: Option<Monitor>,
    /// How to start it again when it stops by itself.
    again: Option<Make>,
    /// It ended before the recording did.
    over: bool,
    /// Which attempt in a row this is, after one that stopped by itself.
    tries: u32,
    /// It finished its file properly.
    clean: bool,
    /// The pauses before it, and how many.
    skipped: Duration,
    part: usize,
}

/// A recorder that stopped, to be started again.
struct Retry {
    source: Source,
    make: Make,
    at: Instant,
    tries: u32,
    /// It hardly ran.
    failed: bool,
}

impl Proc {
    fn new(source: Option<Source>, mut child: Child, stop: Stop, file: Option<PathBuf>, again: Option<Make>) -> Self {
        let monitor = file.as_ref().map(|_| Monitor::of(&mut child));
        Proc { source, child, stop, started: Instant::now(), file, monitor, again, over: false, tries: 0, clean: false, skipped: Duration::ZERO, part: 0 }
    }
    /// When its first sample arrived, once that is known.
    fn first(&self) -> Option<Instant> {
        self.monitor.as_ref().and_then(|m| m.first.lock().ok().and_then(|g| *g))
    }
    /// The same (or when it was started) on the recording's clock, which
    /// stands still in a pause.
    fn start_time(&self) -> Instant {
        let t = self.first().unwrap_or(self.started);
        t.checked_sub(self.skipped).unwrap_or(t)
    }
    /// Have it finish its file.
    fn ask_to_stop(&mut self) {
        match self.stop {
            Stop::Quit => {
                if let Some(stdin) = self.child.stdin.as_mut() {
                    let _ = stdin.write_all(b"q");
                    let _ = stdin.flush();
                }
            }
            #[cfg(target_os = "linux")]
            Stop::Interrupt => {
                // (only while it is there: its number may be another's later)
                if matches!(self.child.try_wait(), Ok(None)) {
                    unsafe { libc::kill(self.child.id() as i32, libc::SIGINT) };
                }
            }
            Stop::Wait => {}
        }
    }
    /// (one that was started again) From when on it recorded.
    fn back(&self, s: Source, began: Instant) -> String {
        format!("{} went on at {}: the moment in between is missing.", s.label(), fmt_secs(self.start_time().saturating_duration_since(began).as_secs()))
    }
    /// The last thing it said that wasn't progress.
    fn said(&self) -> String {
        self.monitor.as_ref().map(|m| m.said()).unwrap_or_default()
    }
}

pub struct Recording {
    /// See [`Recording::when_off`].
    off: Option<std::sync::mpsc::Sender<()>>,
    procs: Vec<Proc>,
    #[cfg(target_os = "linux")]
    portal: Option<Portal>,
    #[cfg(target_os = "linux")]
    _fd: Option<OwnedFd>,
    /// Cursor logger: stop flag, thread, its clock start and its file.
    cursor: Option<(Arc<AtomicBool>, std::thread::JoinHandle<()>, Instant, PathBuf)>,
    /// Notes the shortcuts, when that was asked for.
    keys: Option<crate::keys::Listener>,
    pub started: Instant,
    /// The countdown was over (see [`RecordedFiles::begins`]).
    go: Option<Instant>,
    pub files: RecordedFiles,
    pub warnings: Vec<String>,
    _awake: crate::system::Awake,
    looked: Instant,
    retries: Vec<Retry>,
    /// What isn't being recorded just now, and since when.
    pub lost: Vec<(Source, String)>,
    /// When [`Times`] were written, and for how many files.
    noted: Option<(Instant, usize)>,
    /// Its clock, where it was paused (seconds), and what goes on after that.
    pace: Arc<Pace>,
    cuts: Vec<f64>,
    waiting: Vec<(Source, Make)>,
    /// The screen can't go on (Wayland): the recording has to end.
    lost_screen: bool,
    fps: u32,
}

/// How a running recording is doing.
#[derive(Default)]
pub struct News {
    /// To tell the user now.
    pub troubles: Vec<String>,
    /// It has to stop.
    pub over: bool,
}

/// ffmpeg's complaint without its technical dressing: the first line, minus
/// "[in#0 @ 0x55…]".
fn plain(said: &str) -> String {
    let l = said.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let l = if l.starts_with('[') { l.split_once("] ").map(|x| x.1).unwrap_or(l) } else { l };
    l.trim_end_matches('.').to_string()
}

/// Free space a recording needs to begin, and at which it stops, so that
/// what there is can still be finished properly.
const ROOM_TO_START: u64 = 500 << 20;
const ROOM_TO_GO_ON: u64 = 200 << 20;

/// A source to record.
struct Plan {
    source: Source,
    make: Make,
}

/// A new folder for a recording, named after the moment.
fn new_dir(settings: &RecordSettings) -> Result<PathBuf> {
    if let Some(free) = crate::system::free_space(&settings.out_root)
        && free < ROOM_TO_START
    {
        anyhow::bail!("There is almost no space left where recordings are saved ({}): {} MB. Make some room, or choose another folder.", settings.out_root.display(), free >> 20);
    }
    let name = format!("recording-{}", crate::system::stamp());
    let dir = (0..100).map(|n| settings.out_root.join(if n == 0 { name.clone() } else { format!("{name}-{n}") })).find(|d| !d.exists()).unwrap_or_else(|| settings.out_root.join(&name));
    std::fs::create_dir_all(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let _ = std::fs::write(dir.join(UNFINISHED), "This recording isn't on a timeline yet. CamTux offers to add it when it starts.\n");
    Ok(dir)
}

/// Start the sources, on top of those that run already. The ones that can't
/// start are left out, with a warning; the screen has to work.
/// Until every microphone (or other sound) has begun, or doesn't seem to.
fn wait_for_sound(procs: &mut [Proc]) {
    let t0 = Instant::now();
    // (an output that plays nothing may never say anything; a microphone does,
    // however long it takes to wake up)
    let awake = |p: &Proc| p.first().is_some() && !(p.source == Some(Source::Microphone) && p.monitor.as_ref().is_some_and(|m| m.asleep.load(Ordering::Relaxed)));
    let going = |p: &mut Proc| !p.source.is_some_and(Source::sound) || awake(p) || p.child.try_wait().is_ok_and(|s| s.is_some());
    while t0.elapsed() < Duration::from_secs(5) && !procs.iter_mut().all(going) {
        std::thread::sleep(Duration::from_millis(5));
    }
    if t0.elapsed() > Duration::from_millis(1000) {
        crate::log::note(format!("the sound took {:.1} s to begin", t0.elapsed().as_secs_f64()));
    }
}

fn begin(settings: &RecordSettings, dir: PathBuf, mut procs: Vec<Proc>, mut plans: Vec<Plan>, mut warnings: Vec<String>, pace: Arc<Pace>) -> Result<Recording> {
    // sound first: a microphone can take a second to wake up, and the first
    // word would be lost. (What it hears before the picture is left out.)
    plans.sort_by_key(|p| !p.source.sound());
    let mut waited = !plans.iter().any(|p| p.source == Source::Screen);
    for p in plans {
        if !p.source.sound() && !std::mem::replace(&mut waited, true) {
            wait_for_sound(&mut procs);
        }
        let (stem, ext) = p.source.file();
        let f = dir.join(format!("{stem}.{ext}"));
        match crate::system::spawn_tied((p.make)(&f, false)) {
            Ok(c) => procs.push(Proc::new(Some(p.source), c, Stop::Quit, Some(f), Some(p.make))),
            Err(e) if p.source == Source::Screen => {
                // (the sound runs already)
                for p in &mut procs {
                    let _ = p.child.kill();
                    let _ = p.child.wait();
                }
                let _ = std::fs::remove_dir_all(&dir);
                anyhow::bail!("ffmpeg could not be started: {e}");
            }
            Err(e) => warnings.push(format!("{} could not be started ({e}).", p.source.label())),
        }
    }
    let nothing = |w: &[String]| {
        let _ = std::fs::remove_dir_all(&dir);
        if w.is_empty() { anyhow::anyhow!("Nothing to record: switch on the screen, a microphone, system audio or a camera.") } else { anyhow::anyhow!("None of the chosen sources could be opened.\n\n{}", w.join("\n")) }
    };
    if procs.is_empty() {
        return Err(nothing(&warnings));
    }
    let fatal = check_started(&mut procs, &mut warnings);
    let mut rec = Recording {
        off: None,
        procs,
        #[cfg(target_os = "linux")]
        portal: None,
        #[cfg(target_os = "linux")]
        _fd: None,
        cursor: None,
        keys: None,
        started: Instant::now(),
        go: None,
        files: RecordedFiles { dir: dir.clone(), ..Default::default() },
        warnings,
        _awake: crate::system::Awake::new("Recording"),
        looked: Instant::now(),
        retries: vec![],
        lost: vec![],
        noted: None,
        pace,
        cuts: vec![],
        waiting: vec![],
        lost_screen: false,
        fps: settings.fps,
    };
    if let Some(f) = fatal {
        let _ = rec.stop_inner();
        let _ = std::fs::remove_dir_all(&dir);
        anyhow::bail!("{f}");
    }
    if rec.procs.is_empty() {
        let w = std::mem::take(&mut rec.warnings);
        let _ = rec.stop_inner();
        return Err(nothing(&w));
    }
    if settings.keys && settings.record_screen {
        rec.keys = Some(crate::keys::Listener::start(&rec.files.dir, rec.pace.clone()));
    }
    Ok(rec)
}

/// ffmpeg for recording: reports its progress on stderr so we can tell when
/// the first sample really arrived (see `watch_first_sample`).
fn ff() -> Command {
    let mut c = crate::proc::command("ffmpeg");
    c.args(["-hide_banner", "-loglevel", "error", "-nostats", "-y", "-progress", "pipe:2", "-stats_period", "0.1"]);
    c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
    c
}

/// Does this ffmpeg's MP4 writer have `flag`?
fn mp4_has(flag: &str) -> bool {
    crate::proc::command("ffmpeg")
        .args(["-hide_banner", "-h", "muxer=mp4"])
        .stdin(Stdio::null())
        .output()
        .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains(flag))
}

/// Recordings survive a crash (they are written in fragments). ffmpeg 7.1+
/// turns the file into a regular MP4 by itself when it ends, in no time;
/// older versions need [`finalize_mp4`] to copy the whole file.
fn mp4_flags() -> &'static str {
    if hybrid_mp4() { "+hybrid_fragmented+frag_keyframe" } else { "+frag_keyframe+empty_moov+default_base_moof" }
}

fn hybrid_mp4() -> bool {
    static H: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *H.get_or_init(|| mp4_has("hybrid_fragmented"))
}

pub type FirstSample = Arc<std::sync::Mutex<Option<Instant>>>;

/// Seconds after which the start is known as well as it will be. (Looking on
/// for longer, a sound card that runs a little fast would seem to have
/// started earlier and earlier.)
const SETTLED: f64 = 5.0;

/// When a recorder's first sample arrived, and how its clock runs: each
/// progress report says how much media has been written at the moment it is
/// printed, so `now - written` is the start plus a small reporting delay. The
/// smallest estimate is the most accurate one.
#[derive(Default)]
struct Clock {
    first: Option<Instant>,
    lately: std::collections::VecDeque<(f64, Instant)>,
    /// Seconds recorded so far, and how much later than expected.
    drift: (f64, f64),
}

impl Clock {
    fn report(&mut self, secs: f64, now: Instant) {
        let Some(est) = now.checked_sub(Duration::from_secs_f64(secs)) else { return };
        if self.first.is_none_or(|old| secs < SETTLED && est < old) {
            self.first = Some(est);
        }
        let start = self.first.unwrap_or(est);
        self.lately.push_back((secs, est));
        while self.lately.front().is_some_and(|f| f.0 < secs - SETTLED) {
            self.lately.pop_front();
        }
        if let Some(best) = self.lately.iter().map(|l| l.1).min() {
            self.drift = (secs, best.saturating_duration_since(start).as_secs_f64() - start.saturating_duration_since(best).as_secs_f64());
        }
    }

    /// See [`Take::speed`].
    fn speed(&self) -> f64 {
        let (secs, late) = self.drift;
        if secs < 60.0 || late.abs() < 0.015 || late.abs() > secs * 0.005 {
            return 1.0;
        }
        secs / (secs + late)
    }
}

/// Follows a recorder through what it writes to stderr.
pub struct Monitor {
    pub first: FirstSample,
    clock: Arc<std::sync::Mutex<Clock>>,
    said: Arc<std::sync::Mutex<String>>,
    /// What it has recorded so far is only silence: nothing came yet.
    asleep: Arc<AtomicBool>,
    /// Another microphone took over: when, and which.
    switched: Arc<std::sync::Mutex<Vec<(Instant, String)>>>,
    /// The loudest since that was last asked (see [`Ear`]).
    level: Arc<std::sync::Mutex<Option<f32>>>,
}

impl Monitor {
    fn of(child: &mut Child) -> Monitor {
        let m = Monitor { first: Default::default(), clock: Default::default(), said: Default::default(), asleep: Default::default(), switched: Default::default(), level: Default::default() };
        let Some(err) = child.stderr.take() else { return m };
        let (first, clock, said, switched) = (m.first.clone(), m.clock.clone(), m.said.clone(), m.switched.clone());
        let (asleep, level) = (m.asleep.clone(), m.level.clone());
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(err).lines() {
                let Ok(line) = line else { break };
                let Some((key, v)) = line.split_once('=').filter(|(k, _)| !k.contains(' ')) else {
                    if !line.trim().is_empty()
                        && let Ok(mut s) = said.lock()
                    {
                        // (the last few lines)
                        let keep: Vec<&str> = s.lines().rev().take(2).collect();
                        let keep: String = keep.into_iter().rev().map(|l| format!("{l}\n")).collect();
                        *s = format!("{keep}{line}\n");
                    }
                    continue;
                };
                if key == "level"
                    && let (Ok(v), Ok(mut l)) = (v.trim().parse::<f32>(), level.lock())
                {
                    *l = Some(l.unwrap_or(0.0).max(v));
                }
                if key == "switched"
                    && let Ok(mut s) = switched.lock()
                {
                    s.push((Instant::now(), v.trim().to_string()));
                }
                if key == "asleep" || key == "heard" {
                    asleep.store(key == "asleep", Ordering::Relaxed);
                }
                if key == "lost" {
                    crate::log::note(format!("the computer was too busy: {} ms of sound were lost", v.trim()));
                }
                let (true, Ok(us)) = (key == "out_time_us", v.trim().parse::<u64>()) else { continue };
                if us == 0 {
                    continue;
                }
                let (Ok(mut c), Ok(mut f)) = (clock.lock(), first.lock()) else { break };
                c.report(us as f64 / 1e6, Instant::now());
                *f = c.first;
            }
        });
        m
    }

    fn speed(&self) -> f64 {
        self.clock.lock().map(|c| c.speed()).unwrap_or(1.0)
    }

    /// The last thing it said that wasn't progress.
    pub fn said(&self) -> String {
        self.said.lock().map(|s| plain(&s)).unwrap_or_default()
    }

    /// The changes of microphone since the last time, in words.
    pub fn switched(&self, began: Instant) -> Vec<String> {
        let all = self.switched.lock().map(|mut s| std::mem::take(&mut *s)).unwrap_or_default();
        all.into_iter().map(|(t, name)| format!("From {} on another microphone was used: {name}.", fmt_secs(t.saturating_duration_since(began).as_secs()))).collect()
    }
}

/// Listens to a microphone, only to show how loud it is: nothing is written
/// down. It ends with this.
pub struct Ear {
    child: Child,
    heard: Monitor,
}

impl Ear {
    /// None: this computer can't, or not now.
    pub fn listen(mic: &str) -> Option<Ear> {
        #[cfg(target_os = "linux")]
        if !crate::sound_in::have_parec() {
            return None;
        }
        // (never the one that makes macOS ask)
        #[cfg(target_os = "macos")]
        if crate::mac::undecided(crate::mac::Ask::Microphone) || !crate::mac::may(crate::mac::Ask::Microphone) {
            return None;
        }
        let mut child = crate::system::spawn_tied(audio_cmd("mic", mic, Path::new(crate::sound_in::NOWHERE))).ok()?;
        let heard = Monitor::of(&mut child);
        Some(Ear { child, heard })
    }

    /// How loud it was since this was last asked (0..1). None: nothing came.
    pub fn level(&self) -> Option<f32> {
        self.heard.level.lock().ok()?.take()
    }

    pub fn over(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Ear {
    fn drop(&mut self) {
        // (it has nothing to finish)
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// When a recorder's first sample arrived (see [`Monitor`]).
#[cfg(test)]
fn watch_first_sample(child: &mut Child) -> FirstSample {
    Monitor::of(child).first
}

/// The command that records a sound: this program again (see `sound_in`).
fn audio_cmd(kind: &str, device: &str, out: &Path) -> Command {
    #[cfg(target_os = "linux")]
    if !crate::sound_in::have_parec() {
        let mut c = ff();
        let source = if kind == "system" { monitor_source(Some(device).filter(|d| *d != "default")) } else { device.to_string() };
        // (in small pieces: by itself PulseAudio may hand out two seconds at
        // once, and then nobody knows when they were heard)
        c.args(["-f", "pulse", "-fragment_size", "9600", "-i", &source, "-ac", "2", "-ar", "48000", "-c:a", "pcm_s16le"]).arg(out);
        return c;
    }
    // (also when an update has replaced the file on the disk)
    #[cfg(target_os = "linux")]
    let exe = PathBuf::from("/proc/self/exe");
    #[cfg(not(target_os = "linux"))]
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from(if cfg!(windows) { "camtux.exe" } else { "camtux" }));
    let mut c = crate::proc::command(exe);
    if cfg!(test) {
        // the tests are a program of their own
        c.args(["--exact", "record::take_tests::the_sound_recorder", "--nocapture"]).env("CAMTUX_SOUND", format!("{kind}\n{device}\n{}", out.display()));
    } else {
        c.args(["--capture-audio", kind, device]).arg(out);
    }
    // (it does little, but on time: a busy computer mustn't keep it waiting)
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const HIGH_PRIORITY_CLASS: u32 = 0x0000_0080;
        c.creation_flags(CREATE_NO_WINDOW | HIGH_PRIORITY_CLASS);
    }
    c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
    c
}

/// `camtux --capture-audio <mic|system> <device|default> <out.wav>`: record
/// until "q" (or end of input) on stdin. Returns the exit code.
pub fn capture_audio_main(kind: &str, device: &str, out: &Path) -> i32 {
    #[cfg(not(target_os = "linux"))]
    let done = crate::sound_card::capture(kind, device, out);
    #[cfg(target_os = "linux")]
    let done = crate::sound_in::capture(kind, device, out);
    match done {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e:#}");
            1
        }
    }
}

/// Voice narration: record a microphone (None = the default one) to a WAV
/// file. Stop with [`stop_narration`].
pub fn start_narration(mic: Option<&str>, out: &Path) -> Result<(std::process::Child, Monitor)> {
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut child = crate::system::spawn_tied(audio_cmd("mic", mic.unwrap_or("default"), out)).context("could not start the microphone recorder")?;
    let m = Monitor::of(&mut child);
    Ok((child, m))
}

/// Ask a narration recorder to finish its file, then wait for it (≤ 5 s).
pub fn stop_narration(mut child: std::process::Child) {
    if let Some(stdin) = child.stdin.as_mut() {
        let _ = stdin.write_all(b"q");
        let _ = stdin.flush();
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        if let Ok(Some(_)) = child.try_wait() {
            return;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(target_os = "linux")]
fn x11_screen_size() -> Option<(u32, u32)> {
    let (conn, screen) = x11rb::connect(None).ok()?;
    let s = &conn.setup().roots[screen];
    Some((s.width_in_pixels as u32, s.height_in_pixels as u32))
}

#[cfg(target_os = "linux")]
/// True when the X server can hand out cursor images (XFixes 4+), so the
/// cursor can be recorded as its own editable layer.
fn xfixes_cursor_images() -> bool {
    use x11rb::protocol::xfixes::ConnectionExt;
    let Ok((conn, _)) = x11rb::connect(None) else { return false };
    conn.xfixes_query_version(4, 0).ok().and_then(|c| c.reply().ok()).is_some_and(|v| v.major_version >= 2)
}

#[cfg(target_os = "linux")]
/// Log cursor position, pressed buttons and (when `layer`) every cursor
/// image, ~60 times a second, into `path` as a [`crate::media::CursorLog`].
fn cursor_logger(path: PathBuf, stop: Arc<AtomicBool>, origin: (f32, f32), layer: bool, pace: Arc<Pace>) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        use crate::media::{CursorImage, CursorSample};
        use x11rb::protocol::xfixes::ConnectionExt as _;
        use x11rb::protocol::xproto::ConnectionExt;
        let Ok((conn, screen)) = x11rb::connect(None) else { return };
        if layer {
            let _ = conn.xfixes_query_version(4, 0).map(|c| c.reply());
        }
        let root = conn.setup().roots[screen].root;
        let mut keeper = CursorKeeper::new(path, layer);
        // every click, also one that is over before the next look
        let mut clicked = 0u8;
        {
            use x11rb::protocol::xinput::{ConnectionExt as _, Device, EventMask, XIEventMask};
            if conn.xinput_xi_query_version(2, 2).ok().and_then(|c| c.reply().ok()).is_some() {
                let _ = conn.xinput_xi_select_events(root, &[EventMask { deviceid: Device::ALL_MASTER.into(), mask: vec![XIEventMask::RAW_BUTTON_PRESS] }]);
                let _ = x11rb::connection::Connection::flush(&conn);
            }
        }
        let mut serial = 0u32;
        // fetch a cursor image only when the cursor changes (XFixes tells us)
        let mut changed = layer;
        if layer {
            use x11rb::protocol::xfixes::CursorNotifyMask;
            let _ = conn.xfixes_select_cursor_input(root, CursorNotifyMask::DISPLAY_CURSOR);
            let _ = x11rb::connection::Connection::flush(&conn);
        }
        let mut last_fetch = Instant::now();
        let mut last_child = 0u32;
        let mut image_px = 0usize;
        while !stop.load(Ordering::Relaxed) {
            // safety net for X servers that don't send cursor events
            if layer && last_fetch.elapsed() >= Duration::from_secs(1) {
                changed = true;
            }
            while let Ok(Some(ev)) = x11rb::connection::Connection::poll_for_event(&conn) {
                match ev {
                    x11rb::protocol::Event::XfixesCursorNotify(n) => {
                        serial = n.cursor_serial;
                        changed = true;
                    }
                    x11rb::protocol::Event::XinputRawButtonPress(b) => match b.detail {
                        1 => clicked |= 1,
                        3 => clicked |= 2,
                        _ => {}
                    },
                    _ => {}
                }
            }
            if layer
                && changed
                && let Ok(c) = conn.xfixes_get_cursor_image()
                && let Ok(img) = c.reply()
            {
                changed = false;
                last_fetch = Instant::now();
                serial = img.cursor_serial;
                if !keeper.log.images.iter().any(|i| i.serial == serial)
                    && keeper.log.images.len() < 256
                    && img.width <= 512
                    && img.height <= 512
                    && image_px + img.cursor_image.len() <= MAX_IMAGE_PX
                {
                    image_px += img.cursor_image.len();
                    keeper.log.images.push(CursorImage { serial, w: img.width, h: img.height, xhot: img.xhot, yhot: img.yhot, argb: img.cursor_image });
                }
            }
            let Some(t) = pace.now() else {
                clicked = 0;
                std::thread::sleep(Duration::from_millis(16));
                continue;
            };
            if let Ok(cookie) = conn.query_pointer(root)
                && let Ok(r) = cookie.reply()
            {
                if layer && r.child != last_child {
                    // pointer moved onto another window: its cursor may differ
                    last_child = r.child;
                    changed = true;
                }
                let m = u16::from(r.mask);
                let buttons = u8::from(m & (1 << 8) != 0) | (u8::from(m & (1 << 10) != 0) << 1) | std::mem::take(&mut clicked);
                let p = CursorSample(t, r.root_x as f32 - origin.0, r.root_y as f32 - origin.1, buttons, serial);
                keeper.add(p);
            }
            keeper.save_now_and_then();
            std::thread::sleep(Duration::from_millis(16));
        }
        keeper.finish();
    })
}

/// Wait until all recorders really record (or have failed), then leave out
/// the optional ones that couldn't start, with a warning. A failing screen
/// recorder is fatal: its message is returned.
fn check_started(procs: &mut Vec<Proc>, warnings: &mut Vec<String>) -> Option<String> {
    let t0 = Instant::now();
    let going = |p: &mut Proc| p.monitor.as_ref().is_none_or(|m| m.first.lock().is_ok_and(|f| f.is_some())) || p.child.try_wait().is_ok_and(|s| s.is_some());
    while t0.elapsed() < Duration::from_millis(2500) && !(t0.elapsed() > Duration::from_millis(250) && procs.iter_mut().all(going)) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut fatal = None;
    procs.retain_mut(|p| match p.child.try_wait() {
        Ok(Some(_)) => {
            // (what it said last arrives a moment after it ended)
            std::thread::sleep(Duration::from_millis(50));
            let why = p.said();
            let why = if why.is_empty() { String::new() } else { format!(" ({why})") };
            match p.source {
                Some(s) if s != Source::Screen => {
                    let hint = match s {
                        Source::Microphone if cfg!(windows) => " If Windows keeps it from CamTux: Settings › Privacy & security › Microphone, and switch on \"Let desktop apps access your microphone\".",
                        Source::Camera => " Is another program using it?",
                        _ => "",
                    };
                    warnings.push(format!("{} can't be recorded{why}.{hint}", s.label()));
                    if let Some(f) = &p.file {
                        let _ = std::fs::remove_file(f);
                    }
                }
                _ => fatal = Some(format!("The screen can't be recorded{why}.")),
            }
            false
        }
        _ => true,
    });
    fatal
}

/// Collects a cursor log, and saves it every few seconds: a crash must not
/// take the pointer away.
struct CursorKeeper {
    path: PathBuf,
    log: crate::media::CursorLog,
    /// The last sample that said nothing new (the pointer rests).
    resting: Option<crate::media::CursorSample>,
    saved: Instant,
    news: bool,
    saver: Option<std::thread::JoinHandle<()>>,
}

impl CursorKeeper {
    fn new(path: PathBuf, layer: bool) -> Self {
        Self { path, log: crate::media::CursorLog { layer, ..Default::default() }, resting: None, saved: Instant::now(), news: false, saver: None }
    }

    fn add(&mut self, p: crate::media::CursorSample) {
        if !keep_sample(&self.log, &p) {
            self.resting = Some(p);
            return;
        }
        // it rested until just now: without this it would seem to have crept
        // to its new place all that time
        if let (Some(r), Some(l)) = (self.resting.take(), self.log.samples.last())
            && r.0 - l.0 > 0.03
            && (r.1, r.2, r.3, r.4) == (l.1, l.2, l.3, l.4)
        {
            self.log.samples.push(r);
        }
        self.log.samples.push(p);
        self.news = true;
    }

    /// (every 5 s; less often when the log is long)
    fn save_now_and_then(&mut self) {
        let every = Duration::from_secs(5 + self.log.samples.len() as u64 / 10_000);
        if !self.news || self.saved.elapsed() < every || self.saver.as_ref().is_some_and(|s| !s.is_finished()) {
            return;
        }
        (self.saved, self.news) = (Instant::now(), false);
        let (log, path) = (self.log.clone(), self.path.clone());
        self.saver = Some(std::thread::spawn(move || write_cursor_log(&path, &log)));
    }

    fn finish(mut self) {
        if let Some(s) = self.saver.take() {
            let _ = s.join();
        }
        write_cursor_log(&self.path, &self.log);
    }
}

/// Whether a new cursor sample is worth keeping. Keeps the log readable
/// however long the recording runs: past SOFT samples only ~10 a second
/// (button changes always), and nothing past HARD.
fn keep_sample(log: &crate::media::CursorLog, p: &crate::media::CursorSample) -> bool {
    let n = log.samples.len();
    match log.samples.last() {
        None => true,
        Some(l) if l.3 != p.3 => n < HARD_SAMPLES,
        Some(l) if n >= SOFT_SAMPLES => n < HARD_SAMPLES - 50_000 && p.0 - l.0 >= 0.1 && (l.1 != p.1 || l.2 != p.2 || l.4 != p.4),
        Some(l) => l.1 != p.1 || l.2 != p.2 || l.4 != p.4,
    }
}

/// Write a finished cursor log atomically: a reader never sees half a log.
fn write_cursor_log(path: &Path, log: &crate::media::CursorLog) {
    let tmp = path.with_extension("json.part");
    if std::fs::write(&tmp, serde_json::to_string(log).unwrap_or_default()).is_ok() {
        let _ = crate::proc::rename(&tmp, path);
    }
}

/// Cursor samples a recording logs at full rate (~4 h of constant
/// movement), and in total: each is ~40 bytes of JSON, so a full log stays
/// under [`crate::media::CURSOR_LOG_MAX_BYTES`].
const SOFT_SAMPLES: usize = 900_000;
const HARD_SAMPLES: usize = 1_300_000;
/// Cursor image pixels kept (each is up to ~11 bytes of JSON).
const MAX_IMAGE_PX: usize = 600_000;

/// Move a cursor log's samples `lead` seconds earlier, so they line up with
/// a video whose first frame arrived `lead` seconds after logging began.
fn shift_cursor_log(path: &Path, lead: f32) {
    if lead == 0.0 {
        return;
    }
    let mut log = crate::media::load_cursor_log(path);
    if log.samples.is_empty() {
        return;
    }
    for s in &mut log.samples {
        s.0 -= lead;
    }
    // the log may be the only copy of the cursor: never leave it half-written
    let Ok(json) = serde_json::to_string(&log) else { return };
    let tmp = path.with_extension("json.part");
    if std::fs::write(&tmp, json).is_ok() && crate::proc::rename(&tmp, path).is_ok() {
        return;
    }
    let _ = std::fs::remove_file(&tmp);
}

#[cfg(target_os = "linux")]
fn token_path() -> PathBuf {
    let d = dirs::config_dir().unwrap_or_default().join("camtux");
    let _ = std::fs::create_dir_all(&d);
    d.join("portal-restore-token")
}

/// A screen or window the desktop shares with us (Wayland).
#[cfg(target_os = "linux")]
struct Portal {
    /// Asks for another way into the same stream; the sharing ends when this
    /// goes.
    ask: Sender<Sender<Option<OwnedFd>>>,
    node: u32,
    size: (u32, u32),
    fps: u32,
    enc: screen::Encoder,
}

#[cfg(target_os = "linux")]
impl Portal {
    /// Have the user choose (or use what was chosen last time).
    fn open(fps: u32, safe: bool) -> Result<(Portal, OwnedFd)> {
        type Stream = (OwnedFd, u32, Option<(i32, i32)>);
        let (tx, rx) = channel::<Result<Stream>>();
        let (ask, asked) = channel::<Sender<Option<OwnedFd>>>();
        std::thread::spawn(move || {
            use ashpd::desktop::PersistMode;
            use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
            pollster::block_on(async move {
                let res: Result<_> = async {
                    let proxy = Screencast::new().await.context("screen-cast portal unavailable")?;
                    let session = proxy.create_session(Default::default()).await?;
                    let token = std::fs::read_to_string(token_path()).ok();
                    let cursor = proxy.available_cursor_modes().await.unwrap_or(CursorMode::EMBEDDED);
                    let mode = if cursor.contains(CursorMode::EMBEDDED) { CursorMode::EMBEDDED } else { CursorMode::HIDDEN };
                    let opts = SelectSourcesOptions::default()
                        .set_cursor_mode(mode)
                        .set_sources(SourceType::MONITOR | SourceType::WINDOW)
                        .set_multiple(false)
                        .set_persist_mode(PersistMode::ExplicitlyRevoked)
                        .set_restore_token(token.as_deref().map(str::trim));
                    proxy.select_sources(&session, opts).await?.response()?;
                    let streams = proxy.start(&session, None, Default::default()).await?.response()?;
                    if let Some(tok) = streams.restore_token() {
                        use std::os::unix::fs::OpenOptionsExt;
                        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).truncate(true).write(true).mode(0o600).open(token_path()) {
                            let _ = f.write_all(tok.as_bytes());
                        }
                    }
                    let stream = streams.streams().first().ok_or_else(|| anyhow!("no stream selected"))?;
                    let node = stream.pipe_wire_node_id();
                    let size = stream.size();
                    let fd = proxy.open_pipe_wire_remote(&session, Default::default()).await?;
                    Ok((fd, node, size, session, proxy))
                }
                .await;
                match res {
                    Ok((fd, node, size, session, proxy)) => {
                        let _ = tx.send(Ok((fd, node, size)));
                        while let Ok(back) = asked.recv() {
                            let _ = back.send(proxy.open_pipe_wire_remote(&session, Default::default()).await.ok());
                        }
                        let _ = session.close().await;
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e));
                    }
                }
            });
        });
        let (fd, node, size) = rx.recv().map_err(|_| anyhow!("portal thread died"))??;
        let (w, h) = size.map(|(w, h)| (w.max(2) as u32, h.max(2) as u32)).unwrap_or((1920, 1080));
        let enc = if safe { screen::plain(w, h, fps) } else { screen::best(w, h, fps) };
        Ok((Portal { ask, node, size: (w & !1, h & !1), fps, enc }, fd))
    }

    /// The same stream once more, after a pause.
    fn again(&self) -> Result<OwnedFd> {
        let (tx, rx) = channel();
        self.ask.send(tx).map_err(|_| anyhow!("the sharing has ended"))?;
        rx.recv_timeout(Duration::from_secs(5)).ok().flatten().ok_or_else(|| anyhow!("the sharing has ended"))
    }

    /// Record it into `out`: GStreamer hands ffmpeg the pictures.
    fn record(&self, fd: &OwnedFd, out: &Path) -> Result<Vec<Proc>> {
        let raw = fd.as_raw_fd();
        let ((w, h), fps) = (self.size, self.fps);
        let mut gst = crate::proc::command("gst-launch-1.0");
        gst.args(["-q", "-e", "pipewiresrc"])
            .arg(format!("fd={raw}"))
            .arg(format!("path={}", self.node))
            .args(["do-timestamp=true", "keepalive-time=1000", "always-copy=true", "!", "queue", "!", "videoconvert"])
            .args(gst_threads())
            .args(["!", "videoscale", "add-borders=true"])
            .args(gst_threads())
            .args(["!", "videorate", "!"])
            .arg(format!("video/x-raw,format=I420,width={w},height={h},framerate={fps}/1"))
            .args(["!", "fdsink", "fd=1", "sync=false"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        unsafe {
            gst.pre_exec(move || {
                let flags = libc::fcntl(raw, libc::F_GETFD);
                if flags >= 0 {
                    libc::fcntl(raw, libc::F_SETFD, flags & !libc::FD_CLOEXEC);
                }
                Ok(())
            });
        }
        let mut gchild = crate::system::spawn_tied(gst).context("could not start gst-launch-1.0")?;
        let pipe = gchild.stdout.take().unwrap();
        let mut enc = ff();
        enc.args(&self.enc.before).args(["-f", "rawvideo", "-pix_fmt", "yuv420p", "-s", &format!("{w}x{h}"), "-r", &fps.to_string(), "-i", "-"])
            .args(["-vf", &self.enc.filter_yuv()])
            .args(&self.enc.args)
            .args(["-flush_packets", "1", "-movflags", mp4_flags()])
            .arg(out)
            .stdin(Stdio::from(pipe));
        let echild = match crate::system::spawn_tied(enc) {
            Ok(c) => c,
            Err(e) => {
                let _ = gchild.kill();
                let _ = gchild.wait();
                return Err(e).context("could not start ffmpeg");
            }
        };
        Ok(vec![Proc::new(None, gchild, Stop::Interrupt, None, None), Proc::new(Some(Source::Screen), echild, Stop::Wait, Some(out.to_path_buf()), None)])
    }
}

/// GStreamer's conversion of colours takes one core by default, which is too
/// slow for a 4K screen. (Older ones can't be told.)
#[cfg(target_os = "linux")]
fn gst_threads() -> &'static [String] {
    static T: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        let has = |e: &str| crate::proc::command("gst-inspect-1.0").arg(e).stdin(Stdio::null()).stderr(Stdio::null()).output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("n-threads"));
        let n = std::thread::available_parallelism().map_or(2, |c| c.get() / 2).clamp(1, 6);
        if has("videoconvert") && has("videoscale") { vec![format!("n-threads={n}")] } else { vec![] }
    })
}

#[cfg(target_os = "linux")]
/// Start everything. Blocks while the Wayland portal dialog is open, so call
/// from a worker thread.
fn start_with(settings: &RecordSettings, safe: bool) -> Result<Recording> {
    let dir = new_dir(settings)?;
    let mut procs: Vec<Proc> = vec![];
    let mut plans: Vec<Plan> = vec![];
    let mut portal = None;
    let pace = Pace::new();
    let mut keep_fd = None;
    let mut cursor = None;
    let fps = settings.fps.clamp(5, 120);

    let sounds = || {
        let mut v = vec![];
        if let Some(src) = settings.mic.clone() {
            v.push(Plan { source: Source::Microphone, make: Box::new(move |out: &Path, _| audio_cmd("mic", &src, out)) });
        }
        if settings.system_audio {
            let dev = settings.system_device.clone().filter(|d| !d.is_empty()).unwrap_or_else(|| "default".into());
            v.push(Plan { source: Source::System, make: Box::new(move |out: &Path, _| audio_cmd("system", &dev, out)) });
        }
        v
    };
    if settings.record_screen {
        if is_wayland() {
            let screen = dir.join("screen.mp4");
            let plugin = || crate::proc::command("gst-inspect-1.0").arg("pipewiresrc").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
            if !crate::export::which("gst-launch-1.0") || !plugin() {
                let _ = std::fs::remove_dir_all(&dir);
                anyhow::bail!(
                    "Wayland recording needs GStreamer with the PipeWire plugin.\nOn CachyOS/Arch: sudo pacman -S gstreamer gst-plugins-base gst-plugin-pipewire"
                );
            }
            let mut early: Vec<Proc> = vec![];
            let made = Portal::open(fps, safe).and_then(|(p, fd)| {
                // (sound first, see `begin`; one that can't be started is
                // tried again there, which says why)
                for s in sounds() {
                    let (stem, ext) = s.source.file();
                    let f = dir.join(format!("{stem}.{ext}"));
                    if let Ok(c) = crate::system::spawn_tied((s.make)(&f, false)) {
                        early.push(Proc::new(Some(s.source), c, Stop::Quit, Some(f), Some(s.make)));
                    }
                }
                wait_for_sound(&mut early);
                Ok((p.record(&fd, &screen)?, p, fd))
            });
            let (p, share, fd) = match made {
                Ok(m) => m,
                Err(e) => {
                    for p in &mut early {
                        let _ = p.child.kill();
                        let _ = p.child.wait();
                    }
                    let _ = std::fs::remove_dir_all(&dir);
                    return Err(e);
                }
            };
            procs.extend(early);
            procs.extend(p);
            portal = Some(share);
            keep_fd = Some(fd);
        } else {
            let display = std::env::var("DISPLAY").unwrap_or_else(|_| ":0".into());
            let (sw, sh) = x11_screen_size().unwrap_or((1920, 1080));
            let (x, y, w, h) = match settings.region.area() {
                Some((x, y, w, h)) => {
                    let x = (x.max(0) as u32).min(sw.saturating_sub(16));
                    let y = (y.max(0) as u32).min(sh.saturating_sub(16));
                    (x, y, w.clamp(16, sw.saturating_sub(x).max(16)), h.clamp(16, sh.saturating_sub(y).max(16)))
                }
                None => (0, 0, sw, sh),
            };
            // with an editable cursor layer the video has no cursor and
            // CamTux draws the logged one (resizable, hideable, smoothable)
            let layer = settings.cursor_layer && xfixes_cursor_images();
            let (plain, enc) = (screen::plain(w, h, fps), if safe { screen::plain(w, h, fps) } else { screen::best(w, h, fps) });
            crate::log::note(format!("screen: {}×{} at {fps}, x11grab, {}", w & !1, h & !1, enc.name));
            let make = move |out: &Path, failed: bool| {
                let mut c = ff();
                let enc = if failed { &plain } else { &enc };
                c.args(&enc.before).args(["-f", "x11grab", "-draw_mouse", if layer { "0" } else { "1" }, "-framerate", &fps.to_string()])
                    .args(["-video_size", &format!("{}x{}", w & !1, h & !1)])
                    .args(["-i", &format!("{display}+{x},{y}")])
                    // (when it was held up, x11grab catches up with a burst of
                    // pictures of the same moment: they only cost time. One for
                    // each moment, or nearly that long after the last: its
                    // clock and ours drift apart, and then two can come at the
                    // two ends of one moment)
                    .args(["-vf", &format!("select='isnan(prev_selected_t)+gt(round(t*{fps}),round(prev_selected_t*{fps}))+gte(t-prev_selected_t,{:.5})',{}", 0.7 / fps as f64, enc.filter())])
                    .args(&enc.args)
                    .args(["-flush_packets", "1", "-movflags", mp4_flags()])
                    .arg(out);
                c
            };
            plans.push(Plan { source: Source::Screen, make: Box::new(make) });
            let stop = Arc::new(AtomicBool::new(false));
            let cpath = dir.join("cursor.json");
            cursor = Some((stop.clone(), cursor_logger(cpath.clone(), stop, (x as f32, y as f32), layer, pace.clone()), pace.t0, cpath));
        }
    }
    // (on Wayland they run already)
    plans.extend(sounds().into_iter().filter(|s| procs.iter().all(|p| p.source != Some(s.source))));
    if let Some(dev) = settings.webcam.clone() {
        let make = move |out: &Path, _: bool| {
            let mut c = ff();
            c.args(["-f", "v4l2", "-i", &dev]).args(CAMERA_ENCODER).args(["-flush_packets", "1", "-movflags", mp4_flags()]).arg(out);
            c
        };
        plans.push(Plan { source: Source::Camera, make: Box::new(make) });
    }
    let mut rec = match begin(settings, dir, procs, plans, vec![], pace) {
        Ok(r) => r,
        Err(e) => {
            if let Some((stop, ..)) = cursor {
                stop.store(true, Ordering::Relaxed);
            }
            return Err(e);
        }
    };
    rec.portal = portal;
    rec._fd = keep_fd;
    rec.cursor = cursor;
    Ok(rec)
}

const CAMERA_ENCODER: [&str; 14] = ["-c:v", "libx264", "-preset", "veryfast", "-tune", "zerolatency", "-crf", "23", "-pix_fmt", "yuv420p", "-force_key_frames", "expr:gte(t,n_forced)", "-video_track_timescale", "90000"];

impl Drop for Recording {
    /// Never leave recorders running: if a Recording is dropped without
    /// stop() (app closing, panic), stop and reap every child process.
    fn drop(&mut self) {
        if !self.procs.is_empty() {
            let _ = self.stop_inner();
        }
    }
}

fn fmt_secs(s: u64) -> String {
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// Width, height, RGBA, and the part of the desktop it shows.
pub type DesktopPicture = (usize, usize, Vec<u8>, (i32, i32, u32, u32));

/// Left, top, width and height of all screens together.
fn whole_desktop(s: &[crate::system::Screen]) -> Option<(i32, i32, u32, u32)> {
    let x0 = s.iter().map(|s| s.area.0).min()?;
    let y0 = s.iter().map(|s| s.area.1).min()?;
    let x1 = s.iter().map(|s| s.area.0 + s.area.2 as i32).max()?;
    let y1 = s.iter().map(|s| s.area.1 + s.area.3 as i32).max()?;
    let (w, h) = ((x1 - x0).max(0) as u32, (y1 - y0).max(0) as u32);
    (w >= 16 && h >= 16).then_some((x0, y0, w, h))
}

/// A picture of that part of the desktop, `w` pixels wide.
#[cfg(not(target_os = "macos"))]
fn picture((x, y, dw, dh): (i32, i32, u32, u32), w: usize) -> Result<DesktopPicture, String> {
    let h = ((w as f64 * dh as f64 / dw as f64).round() as usize).clamp(16, 8192);
    // (at once, without starting a program: on some computers that takes seconds)
    #[cfg(windows)]
    if let Some(px) = win::picture((x, y, dw, dh)) {
        return Ok((w, h, shrink(px, (dw as usize, dh as usize), (w, h)), (x, y, dw, dh)));
    }
    let mut c = crate::media::ffmpeg();
    let size = format!("{dw}x{dh}");
    if cfg!(windows) {
        c.args(["-f", "gdigrab", "-draw_mouse", "0", "-offset_x", &x.to_string(), "-offset_y", &y.to_string(), "-video_size", &size, "-i", "desktop"]);
    } else {
        let display = std::env::var("DISPLAY").unwrap_or_else(|_| ":0".into());
        c.args(["-f", "x11grab", "-draw_mouse", "0", "-video_size", &size, "-i", &format!("{display}+{x},{y}")]);
    }
    c.args(["-frames:v", "1", "-vf", &format!("scale={w}:{h}"), "-f", "rawvideo", "-pix_fmt", "rgba", "-"]);
    let o = crate::media::output_within(c, Duration::from_secs(10)).map_err(|e| format!("No picture of the screen: {e}"))?;
    if o.stdout.len() != w * h * 4 {
        return Err("No picture of the screen could be taken".into());
    }
    Ok((w, h, o.stdout, (x, y, dw, dh)))
}

/// Make a picture smaller: each new point is the average of what it covers.
#[cfg(any(windows, all(test, not(target_os = "macos"))))]
fn shrink(px: Vec<u8>, (w, h): (usize, usize), (nw, nh): (usize, usize)) -> Vec<u8> {
    if (w, h) == (nw, nh) {
        return px;
    }
    let mut out = Vec::with_capacity(nw * nh * 4);
    for y in 0..nh {
        let (a, b) = (y * h / nh, ((y + 1) * h / nh).max(y * h / nh + 1).min(h));
        for x in 0..nw {
            let (l, r) = (x * w / nw, ((x + 1) * w / nw).max(x * w / nw + 1).min(w));
            let mut sum = [0u32; 4];
            for row in a..b {
                for p in px[(row * w + l) * 4..(row * w + r) * 4].as_chunks::<4>().0 {
                    for (s, v) in sum.iter_mut().zip(p) {
                        *s += *v as u32;
                    }
                }
            }
            let n = ((b - a) * (r - l)) as u32;
            out.extend(sum.map(|s| (s / n) as u8));
        }
    }
    out
}

/// A small picture of the whole desktop, to choose an area on.
#[cfg(not(target_os = "macos"))]
pub fn picture_of_desktop() -> Result<DesktopPicture, String> {
    picture(whole_desktop(&crate::system::screens()).ok_or("The screens couldn't be found")?, 960)
}

/// Each screen as it is now, in its real size.
#[cfg(not(target_os = "macos"))]
pub fn pictures_of_screens() -> Result<Vec<DesktopPicture>, String> {
    // (graphics cards take pictures up to 8192 wide)
    crate::system::screens().iter().map(|s| picture(s.area, s.area.2.min(8192) as usize)).collect()
}

/// Start everything. When the quick ways of recording a large screen don't
/// work after all, once more the plain way.
pub fn start(settings: &RecordSettings) -> Result<Recording> {
    start_with(settings, false).or_else(|e| {
        let (w, h) = settings.region.area().map_or((9999, 9999), |a| (a.2, a.3));
        if !settings.record_screen || (cfg!(not(windows)) && screen::plain(w, h, settings.fps).name == screen::best(w, h, settings.fps).name) {
            return Err(e);
        }
        crate::log::note("the quick way of recording the screen failed, once more the plain way");
        start_with(settings, true).map_err(|_| e)
    })
}

/// Find out now what recording will need to know, not when it starts.
pub fn warm_up() {
    std::thread::spawn(hybrid_mp4);
}

/// The same for these settings: which encoder a large screen gets, and how
/// it can be recorded.
pub fn prepare(settings: &RecordSettings) {
    let s = settings.clone();
    #[cfg(windows)]
    win::no_hurry();
    std::thread::spawn(move || {
        if !s.record_screen || is_wayland() {
            return;
        }
        if let Some((_, _, w, h)) = s.region.area() {
            screen::best(w, h, s.fps.clamp(5, 120));
        }
        #[cfg(windows)]
        win::try_quick(&s);
    });
}

/// Rewrite a fragmented recording as a regular, seekable MP4. The fragmented
/// original is kept if remuxing fails (it is still playable).
fn finalize_mp4(path: &Path) {
    if !path.exists() {
        return;
    }
    let tmp = path.with_extension("remux.mp4");
    let ok = crate::proc::command("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-i"])
        .arg(path)
        .args(["-c", "copy", "-movflags", "+faststart"])
        .arg(&tmp)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok {
        let _ = crate::proc::rename(&tmp, path);
    } else {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Has the countdown waited long enough for one that says nothing? (Each has
/// its own time: the screen is only started when there is sound.)
fn waited_enough(s: Option<Source>, for_: Duration) -> bool {
    for_ > Duration::from_secs(if s == Some(Source::Screen) { 10 } else { 6 })
}

/// A recorder that needs longer than this to end isn't waited for.
pub const SCREEN_ENDS: Duration = Duration::from_millis(1500);

impl Recording {
    /// Does everything really run: is there a picture, and does the
    /// microphone hear something? (Or it isn't going to, by the look of it.)
    pub fn runs(&mut self) -> bool {
        // (one that stopped already isn't waited for: that is looked into as
        // soon as the recording has begun)
        let ended: Vec<bool> = self.procs.iter_mut().map(|p| matches!(p.child.try_wait(), Ok(Some(_)))).collect();
        let on = |p: &Proc| p.over || p.file.is_none() || p.first().is_some() && !(p.source == Some(Source::Microphone) && p.monitor.as_ref().is_some_and(|m| m.asleep.load(Ordering::Relaxed)));
        self.procs.iter().zip(ended).all(|(p, ended)| ended || on(p) || waited_enough(p.source, p.started.elapsed()))
    }

    /// The countdown has gone, but there is nothing to keep yet: who stops
    /// now rather didn't want to record.
    pub fn waits(&self) -> bool {
        self.go.is_some_and(|g| Instant::now() < g + Duration::from_millis(500))
    }

    /// The countdown is over: what people see begins at this moment.
    pub fn go(&mut self, at: Instant) {
        self.go = Some(at);
        // (should CamTux end now, that is known)
        self.noted = None;
        self.note_times();
    }

    /// Has the screen's recorder ended? Until then what appears on the screen
    /// is in the video.
    pub fn screen_is_off(&mut self) -> bool {
        self.procs.iter_mut().filter(|p| p.source == Some(Source::Screen)).all(|p| !matches!(p.child.try_wait(), Ok(None)))
    }

    /// Tells when that is so, once it is stopped.
    pub fn when_off(&mut self) -> Receiver<()> {
        let (tx, rx) = channel();
        self.off = Some(tx);
        rx
    }

    /// It begins at that moment, if it was to begin earlier.
    pub fn go_not_before(&mut self, at: Instant) -> bool {
        let later = self.go.is_some_and(|g| g < at);
        if later {
            self.go(at);
        }
        later
    }

    fn begins(&self, first: Instant) -> f64 {
        self.go.map_or(0.0, |g| between(g, first).max(0.0))
    }

    /// How long it is, as people count: from the end of the countdown.
    pub fn shown_length(&self) -> Duration {
        self.length().saturating_sub(self.go.map_or(Duration::ZERO, |g| g.saturating_duration_since(self.began())))
    }
    /// Where people begin to count.
    fn counts_from(&self) -> Instant {
        self.go.map_or(self.began(), |g| g.max(self.began()))
    }

    /// When what is being recorded began: the first picture or sound.
    pub fn began(&self) -> Instant {
        self.procs.iter().filter_map(Proc::first).min().unwrap_or(self.started)
    }

    /// Look after the recorders (about once a second): one that stopped by
    /// itself is started again, in a new file.
    pub fn watch(&mut self) -> News {
        let mut news = News::default();
        if self.paused() {
            return news;
        }
        news.over = self.lost_screen;
        let began = self.counts_from();
        let at = fmt_secs(self.shown_length().as_secs());
        for p in self.procs.iter_mut().filter(|p| !p.over) {
            if !matches!(p.child.try_wait(), Ok(Some(_))) {
                continue;
            }
            p.over = true;
            let Some(source) = p.source.filter(|_| p.again.is_some()) else {
                // (sharing was ended in the desktop's own menu)
                news.over = true;
                continue;
            };
            let why = p.said();
            let why = if why.is_empty() { String::new() } else { format!(" ({why})") };
            // one that ran for a while starts counting anew
            let failed = p.started.elapsed() < Duration::from_secs(4);
            let tries = if failed { p.tries + 1 } else { 1 };
            if p.tries == 0 {
                news.troubles.push(format!("{} stopped at {at}{why}. CamTux starts it again; a moment is missing there.", source.label()));
                self.files.troubles.push(format!("{} stopped at {at}{why}.", source.label()));
                self.lost.push((source, at.clone()));
            }
            if source == Source::Screen && tries >= 4 {
                let t = format!("{} kept stopping{why}: the recording ended at {at}.", source.label());
                self.files.troubles.push(t.clone());
                news.troubles.push(t);
                news.over = true;
                continue;
            }
            // a microphone or headset that went away may be back in a moment,
            // or in ten minutes
            let wait = if source.sound() { (tries as u64 - 1).min(2) } else { [0, 1, 2, 4, 8][(tries as usize - 1).min(4)] };
            if let Some(make) = p.again.take() {
                self.retries.push(Retry { source, make, at: Instant::now() + Duration::from_secs(wait), tries, failed });
            }
        }
        for p in self.procs.iter_mut().filter(|p| !p.over && p.tries > 0 && p.started.elapsed() >= Duration::from_secs(4)) {
            p.tries = 0;
            if let Some(s) = p.source {
                self.files.troubles.push(p.back(s, began));
            }
        }
        for p in self.procs.iter().filter(|p| !p.over) {
            if p.monitor.as_ref().is_some_and(|m| m.first.lock().is_ok_and(|f| f.is_some())) {
                self.lost.retain(|l| Some(l.0) != p.source);
            }
            if let Some(m) = &p.monitor {
                self.files.troubles.extend(m.switched(began + p.skipped));
            }
        }
        let due: Vec<Retry> = {
            let (due, later) = self.retries.drain(..).partition(|r| r.at <= Instant::now());
            self.retries = later;
            due
        };
        for r in due {
            self.spawn(r.source, r.make, r.tries, r.failed);
        }
        if self.procs.iter().all(|p| p.over) && self.retries.is_empty() {
            news.over = true;
        }
        self.note_times();
        if self.looked.elapsed() >= Duration::from_secs(5) {
            self.looked = Instant::now();
            if crate::system::free_space(&self.files.dir).is_some_and(|f| f < ROOM_TO_GO_ON) {
                let t = format!("The disk is full: the recording was stopped at {at}.");
                self.files.troubles.push(t.clone());
                news.troubles.push(t);
                news.over = true;
            }
        }
        news
    }

    /// The file for a source that is started once more. (Every attempt has a
    /// name of its own: one that fails may not even make its file.)
    fn next_file(&self, source: Source) -> PathBuf {
        let (stem, ext) = source.file();
        let n = 1 + self.procs.iter().filter(|p| p.source == Some(source)).count();
        self.files.dir.join(if n < 2 { format!("{stem}.{ext}") } else { format!("{stem}-{n}.{ext}") })
    }

    fn spawn(&mut self, source: Source, make: Make, tries: u32, failed: bool) {
        let f = self.next_file(source);
        match crate::system::spawn_tied(make(&f, failed)) {
            Ok(c) => {
                let mut p = Proc::new(Some(source), c, Stop::Quit, Some(f), Some(make));
                (p.tries, p.skipped, p.part) = (tries, self.pace.gone(), self.cuts.len());
                self.procs.push(p);
            }
            Err(_) => self.retries.push(Retry { source, make, at: Instant::now() + Duration::from_secs(4), tries: tries + 1, failed: true }),
        }
    }

    /// What stopped by itself and came back only just now.
    fn say_who_is_back(&mut self) {
        let began = self.counts_from();
        for p in self.procs.iter().filter(|p| p.tries > 0 && !p.over) {
            if p.first().is_some()
                && let Some(s) = p.source
            {
                self.lost.retain(|l| l.0 != s);
                self.files.troubles.push(p.back(s, began));
            }
        }
    }

    /// Wait until the recorders that were asked to stop have finished.
    fn reap(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(8);
        for p in &mut self.procs {
            loop {
                match p.child.try_wait() {
                    Ok(Some(st)) => {
                        p.clean = st.success();
                        break;
                    }
                    Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
                    _ => {
                        let _ = p.child.kill();
                        let _ = p.child.wait();
                        break;
                    }
                }
            }
        }
    }

    /// Write down when each file began (see [`Times`]).
    fn note_times(&mut self) {
        let n = self.procs.iter().filter(|p| p.file.is_some()).count();
        // (the first seconds make it more precise)
        let every = if self.started.elapsed() < Duration::from_secs(12) { 2 } else { 60 };
        if self.noted.is_some_and(|(t, m)| m == n && t.elapsed() < Duration::from_secs(every)) {
            return;
        }
        self.noted = Some((Instant::now(), n));
        let recorded = || self.procs.iter().filter(|p| p.file.is_some());
        let Some(first) = recorded().map(|p| p.start_time()).min() else { return };
        let name = |p: &Proc| p.file.as_ref().and_then(|f| f.file_name()).map(|n| n.to_string_lossy().to_string());
        Times {
            files: recorded().filter_map(|p| Some((name(p)?, between(p.start_time(), first)))).collect(),
            cursor: self.cursor.as_ref().map(|c| between(c.2, first)),
            keys: self.keys.as_ref().map(|k| between(k.t0, first)),
            begins: self.begins(first),
        }
        .write(&self.files.dir);
    }

    /// Stop, and keep nothing of it.
    pub fn discard(mut self) {
        let dir = self.files.dir.clone();
        // (nobody needs these files: there is nothing to finish)
        self.retries.clear();
        for p in &mut self.procs {
            let _ = p.child.kill();
            let _ = p.child.wait();
        }
        self.procs.clear();
        let _ = self.stop_inner();
        // (should something keep a file: it isn't offered as one that was lost)
        mark_finished(&dir);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn stop_inner(&mut self) -> RecordedFiles {
        // (first of all: from now on no key is looked at)
        let keys = self.keys.take().map(|k| k.t0);
        self.say_who_is_back();
        self.waiting.clear();
        // (one that is just being tried once more isn't back)
        self.retries.clear();
        for (s, _) in std::mem::take(&mut self.lost) {
            self.files.troubles.push(format!("{} didn't come back: its end is missing.", s.label()));
        }
        for p in self.procs.iter_mut().filter(|p| !p.over) {
            p.ask_to_stop();
        }
        // (whoever wants to show a window waits for this)
        let t0 = Instant::now();
        while t0.elapsed() < SCREEN_ENDS && !self.screen_is_off() {
            std::thread::sleep(Duration::from_millis(10));
        }
        if let Some(tx) = self.off.take() {
            let _ = tx.send(());
        }
        self.reap();
        // files their recorder has finished properly
        let finished: Vec<PathBuf> = self.procs.iter().filter(|p| p.clean && hybrid_mp4()).filter_map(|p| p.file.clone()).collect();
        // align streams by when their first sample arrived
        let recorded: Vec<&Proc> = self.procs.iter().filter(|p| p.file.is_some()).collect();
        let first = recorded.iter().map(|p| p.start_time()).min();
        let begins = first.map_or(0.0, |f| self.begins(f));
        let (mut takes, mut parts) = (vec![], vec![]);
        for p in recorded {
            if let (Some(f), Some(first), Some(source)) = (&p.file, first, p.source) {
                let speed = p.monitor.as_ref().filter(|_| source.sound()).map(|m| m.speed()).unwrap_or(1.0);
                takes.push(Take { source, file: f.clone(), offset: p.start_time().duration_since(first).as_secs_f64(), speed });
                parts.push(p.part);
            }
        }
        self.procs.clear();
        self.files.begins = begins;
        std::thread::scope(|s| {
            for t in &takes {
                if t.file.extension().is_some_and(|e| e == "mp4") && !finished.contains(&t.file) {
                    s.spawn(|| finalize_mp4(&t.file));
                }
            }
        });
        for t in takes.iter().filter(|t| t.source == Source::Screen) {
            let Some(got) = screen::pictures_a_second(&t.file) else { continue };
            crate::log::note(format!("screen: {got:.1} of {} pictures a second", self.fps));
            // (tests keep a computer busy with other things)
            if !cfg!(test) && let Some(s) = screen::too_slow(got, self.fps) && !self.files.troubles.contains(&s) {
                self.files.troubles.push(s);
            }
        }
        let mut takes = self.join(takes, parts);
        if let Some((stop, h, t0, _)) = self.cursor.take() {
            stop.store(true, Ordering::Relaxed);
            let _ = h.join();
            // the log's clock started before the video's first frame: put
            // its samples on the video's clock
            if let Some(first) = first {
                cursor_for_each(&self.files.dir, &takes, between(t0, first));
            }
        }
        if let Some(k) = keys
            && let Some(first) = first
        {
            crate::keys::for_each(&self.files.dir, &screens_of(&takes), between(k, first));
        }
        // (from here on the log is right, should the program end now)
        if self.files.dir.join(UNFINISHED).is_file() {
            let name = |t: &Take| t.file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            Times { files: takes.iter().map(|t| (name(t), t.offset)).collect(), cursor: None, keys: None, begins: self.files.begins }.write(&self.files.dir);
        }
        #[cfg(target_os = "linux")]
        drop(self.portal.take());
        // (one that stopped before its first picture is no use; one that was
        // finished properly needn't be looked into for that)
        takes.retain(|t| if t.source.sound() || finished.contains(&t.file) { std::fs::metadata(&t.file).is_ok_and(|m| m.len() > 1024) } else { crate::media::probe(&t.file, 0).is_ok() });
        self.files.takes = takes;
        self.files.clone()
    }

    pub fn stop(mut self) -> RecordedFiles {
        self.stop_inner()
    }
}

// ------------------------------------------------------------ global toggle

#[cfg(unix)]
/// Per-user socket location: $XDG_RUNTIME_DIR, or a private 0700 directory
/// in the user's cache (never a world-shared path like /tmp).
fn socket_path() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|d| d.is_dir()) {
        return Some(d.join("camtux.sock"));
    }
    use std::os::unix::fs::PermissionsExt;
    let d = dirs::cache_dir()?.join("camtux").join("run");
    std::fs::create_dir_all(&d).ok()?;
    std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).ok()?;
    Some(d.join("camtux.sock"))
}

#[cfg(unix)]
/// Send a command to a running CamTux (`camtux --toggle-record`).
pub fn ipc_send(cmd: &str) -> bool {
    let Some(path) = socket_path() else { return false };
    match std::os::unix::net::UnixStream::connect(path) {
        Ok(mut s) => s.write_all(cmd.as_bytes()).is_ok(),
        Err(_) => false,
    }
}

#[cfg(unix)]
/// Listen for commands; each received message is forwarded on the channel.
/// A socket that still belongs to another running instance is left alone.
pub fn ipc_listen(on_msg: impl Fn() + Send + 'static) -> Receiver<String> {
    let (tx, rx) = channel();
    let Some(path) = socket_path() else { return rx };
    if std::os::unix::net::UnixStream::connect(&path).is_ok() {
        return rx; // another CamTux owns the shortcut socket
    }
    let _ = std::fs::remove_file(&path);
    if let Ok(listener) = std::os::unix::net::UnixListener::bind(&path) {
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
                let mut buf = Vec::new();
                let _ = std::io::Read::read_to_end(&mut std::io::Read::take(&stream, 1 << 20), &mut buf);
                let msg = String::from_utf8_lossy(&buf).trim().to_string();
                if msg.is_empty() {
                    continue;
                }
                if tx.send(msg).is_err() {
                    break;
                }
                on_msg();
            }
        });
    }
    rx
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_countdown_waits_for_each() {
        use super::{Duration, Source, waited_enough};
        // a microphone that took long to wake up, then the screen: that one
        // still gets its time
        let s = Duration::from_secs;
        assert!(waited_enough(Some(Source::Microphone), s(7)) && !waited_enough(Some(Source::Screen), s(7)) && !waited_enough(Some(Source::Camera), s(1)) && waited_enough(Some(Source::Screen), s(11)));
    }

    /// N7: offsets come from the first sample, not from process spawn.
    #[cfg(unix)]
    #[test]
    fn first_sample_is_measured() {
        if !crate::media::tool_available("ffmpeg") {
            return;
        }
        let spawn = std::time::Instant::now();
        // a recorder that only starts producing (real-time) audio after 0.6 s
        let mut child = crate::proc::command("sh")
            .args(["-c", "sleep 0.6; exec ffmpeg -hide_banner -loglevel error -nostats -progress pipe:2 -stats_period 0.1 -f lavfi -i sine=d=1.5,arealtime -f null -"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let first = super::watch_first_sample(&mut child);
        let _ = child.wait();
        let end = std::time::Instant::now();
        std::thread::sleep(std::time::Duration::from_millis(100));
        let at = first.lock().unwrap().expect("progress reports");
        let t = at.duration_since(spawn).as_secs_f64();
        eprintln!("first sample after {t:.3} s");
        // after the delayed start, and at the start of the 1.5 s of real-time
        // audio, not its end (a busy machine may start ffmpeg late, so no
        // fixed upper bound)
        assert!(t >= 0.55, "first sample at {t}, before the recorder started");
        assert!(end.duration_since(at).as_secs_f64() > 1.0, "first sample at {t} came near the end");
    }

    /// Needs an X server in $DISPLAY: CAMTUX_REC_TEST=1 cargo test record_x11
    #[cfg(target_os = "linux")]
    #[test]
    fn record_x11() {
        if std::env::var_os("CAMTUX_REC_TEST").is_none() {
            return;
        }
        let s = super::RecordSettings {
            mic: Some("nonexistent-source".into()),
            system_audio: true,
            countdown: 0,
            out_root: std::env::temp_dir().join("camtux-rec"),
            ..Default::default()
        };
        let r = super::start(&s).expect("start");
        eprintln!("warnings: {:?}", r.warnings);
        std::thread::sleep(std::time::Duration::from_secs(3));
        let f = r.stop();
        eprintln!("{f:?}");
        let screen = f.file(super::Source::Screen).expect("screen file");
        let m = crate::media::probe(&screen, 1).unwrap();
        eprintln!("duration {} {}x{}", m.duration, m.width, m.height);
        assert!(m.duration > 2.0);
        let log = crate::media::load_cursor_log(&f.dir.join("cursor.json"));
        eprintln!("cursor samples: {} images: {} layer: {}", log.samples.len(), log.images.len(), log.layer);
    }
}

#[cfg(test)]
mod sync_tests {
    #[test]
    fn cursor_log_moves_onto_the_video_clock() {
        let dir = std::env::temp_dir().join(format!("camtux-sync-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("cursor.json");
        let log = crate::media::CursorLog { layer: true, samples: vec![crate::media::CursorSample(0.0, 1.0, 1.0, 0, 0), crate::media::CursorSample(1.0, 5.0, 5.0, 1, 0)], images: vec![] };
        std::fs::write(&p, serde_json::to_string(&log).unwrap()).unwrap();
        super::shift_cursor_log(&p, 0.3);
        let l = crate::media::load_cursor_log(&p);
        assert!((l.samples[1].0 - 0.7).abs() < 1e-5);
        assert!(l.layer);
        assert_eq!(l.presses(0.0, 1.0), vec![(0.7, 1)]);
        // written atomically: no temporary file left behind
        assert!(!dir.join("cursor.json.part").exists());
        // an unreadable log is left exactly as it is
        std::fs::write(&p, "not json").unwrap();
        super::shift_cursor_log(&p, 0.3);
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "not json");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(all(test, not(target_os = "linux")))]
mod sound_tests {
    use super::*;

    /// Sound is recorded where it is heard: a tone played by CamTux's own
    /// player, whose moment is known. (CAMTUX_SOUND_TEST: needs a virtual
    /// sound card that feeds what is played back in as a microphone.)
    #[test]
    fn recorded_sound_is_on_time() {
        if std::env::var_os("CAMTUX_SOUND_TEST").is_none() {
            return;
        }
        let _one = crate::player::LOUD.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("camtux-tap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tone = dir.join("tone.wav");
        assert!(crate::media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "aevalsrc='if(between(t,1,1.5),0.5*sin(2*PI*880*t),0)':s=48000:d=2"]).arg(&tone).status().unwrap().success());
        let mut p = crate::model::Project::default();
        p.media.push(crate::media::probe(&tone, 1).unwrap());
        let c = p.make_clip(crate::model::ClipContent::Media { media_id: 1 }, 0.0, 2.0);
        p.tracks[0].clips.push(c);
        for kind in ["mic", "system"] {
            let out = dir.join(format!("{kind}.wav"));
            let mut child = crate::system::spawn_tied(audio_cmd(kind, "default", &out)).unwrap();
            let m = super::Monitor::of(&mut child);
            let t = Instant::now();
            while m.first.lock().unwrap().is_none() {
                assert!(t.elapsed().as_secs() < 10, "nothing comes: {}", m.said());
                std::thread::sleep(Duration::from_millis(5));
            }
            std::thread::sleep(Duration::from_millis(1000));
            let gate = crate::player::Gate::new(1);
            let mut a = crate::export::AudioPreview::with_player(crate::player::Player::new());
            a.start(&p, 0.0, &gate);
            std::thread::sleep(Duration::from_millis(3000));
            a.stop();
            super::stop_narration(child);
            let first = m.first.lock().unwrap().unwrap();
            let heard = gate.start().expect("it played") + Duration::from_secs(1);
            let o = crate::media::ffmpeg().arg("-i").arg(&out).args(["-ac", "1", "-ar", "48000", "-f", "f32le", "-"]).output().unwrap();
            let s: Vec<f32> = o.stdout.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
            // how much of a tone there is in a piece of 10 ms
            let tone_in = |c: &[f32], hz: f64| {
                let (a, b) = c.iter().enumerate().fold((0.0, 0.0), |(a, b), (i, x)| {
                    let w = std::f64::consts::TAU * hz * i as f64 / 48000.0;
                    (a + *x as f64 * w.cos(), b + *x as f64 * w.sin())
                });
                (a * a + b * b).sqrt() * 2.0 / c.len() as f64
            };
            // (something else that is heard before it, like the rest of what
            // was played last in the test machine's sound card, isn't the tone)
            let begins = |i: &usize| (0..3).all(|k| s.get(i + k * 480..i + (k + 1) * 480).is_some_and(|c| tone_in(c, 880.0) > 0.1 && tone_in(c, 440.0) < tone_in(c, 880.0) / 3.0));
            let at = (0..s.len()).filter(|i| s[*i].abs() > 0.05).find(begins).map(|i| i as f64 / 48000.0);
            if let Some(i) = s.iter().position(|x| x.abs() > 0.05).filter(|i| at.is_none_or(|a| a - *i as f64 / 48000.0 > 0.02)) {
                let loud = s[i..].iter().take(48000).rposition(|x| x.abs() > 0.05).unwrap_or(0);
                let c = &s[i..(i + 480).min(s.len())];
                eprintln!("SOUND {kind}: something else at {:.3}, within {:.3} s of it; 440 Hz: {:.3}, 880 Hz: {:.3}", i as f64 / 48000.0, loud as f64 / 48000.0, tone_in(c, 440.0), tone_in(c, 880.0));
            }
            // (the test machine's sound card for Windows can't be listened along with)
            if cfg!(windows) && kind == "system" && at.is_none() {
                eprintln!("SOUND system: {} samples, all silent", s.len());
                continue;
            }
            let at = at.expect("the tone was recorded");
            let should = heard.duration_since(first).as_secs_f64();
            eprintln!("SOUND {kind} heard at {should:.3}, recorded at {at:.3}: {:+.0} ms ({})", (at - should) * 1000.0, m.said());
            // (the virtual cable on the Windows test machine takes 50 ms itself)
            assert!((at - should).abs() < if cfg!(windows) { 0.1 } else { 0.06 }, "{at} instead of {should}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Issue #10: the processor has far more to do than it can, as when a
    /// large screen is encoded on a laptop. The sound has no holes.
    #[test]
    fn recorded_sound_is_whole_on_a_busy_computer() {
        if std::env::var_os("CAMTUX_SOUND_TEST").is_none() {
            return;
        }
        let _one = crate::player::LOUD.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("camtux-busy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tone = dir.join("tone.wav");
        assert!(crate::media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "aevalsrc='0.5*sin(2*PI*440*t)':s=48000:d=40"]).arg(&tone).status().unwrap().success());
        let mut p = crate::model::Project::default();
        p.media.push(crate::media::probe(&tone, 1).unwrap());
        let c = p.make_clip(crate::model::ClipContent::Media { media_id: 1 }, 0.0, 40.0);
        p.tracks[0].clips.push(c);
        // how often the wave breaks off, and seconds of silence in it
        let look = |f: &Path| {
            let o = crate::media::ffmpeg().arg("-i").arg(f).args(["-ac", "1", "-ar", "48000", "-f", "f32le", "-"]).output().unwrap();
            let s: Vec<f64> = o.stdout.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b) as f64).collect();
            let loud = |x: &f64| x.abs() > 0.05;
            let (Some(a), Some(b)) = (s.iter().position(loud), s.iter().rposition(loud)) else { return (999, 0.0, 0.0) };
            let s = &s[(a + 4800).min(b)..b.saturating_sub(4800).max(a + 4800).min(b)];
            let k = 2.0 * (std::f64::consts::TAU * 440.0 / 48000.0).cos();
            let (mut breaks, mut last) = (0, -10_000i64);
            for (i, w) in s.windows(3).enumerate() {
                if (w[2] + w[0] - k * w[1]).abs() > 0.02 {
                    if i as i64 - last > 480 {
                        breaks += 1;
                    }
                    last = i as i64;
                }
            }
            let quiet = s.chunks(96).filter(|c| c.iter().all(|x| x.abs() < 0.005)).count() as f64 * 0.002;
            (breaks, quiet, s.len() as f64 / 48000.0)
        };
        // (also when something goes wrong here: they would go on for minutes)
        struct Load(Vec<Child>);
        impl Drop for Load {
            fn drop(&mut self) {
                for l in &mut self.0 {
                    let _ = l.kill();
                    let _ = l.wait();
                }
            }
        }
        let mut all = vec![];
        for busy in [false, true] {
            let load = Load((0..if busy { 3 } else { 0 }).map(|_| crate::media::ffmpeg().args(["-loglevel", "quiet", "-f", "lavfi", "-i", "testsrc2=s=1920x1080:r=60", "-t", "600", "-c:v", "libx264", "-preset", "medium", "-f", "null", "-"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap()).collect());
            std::thread::sleep(Duration::from_secs(if busy { 3 } else { 0 }));
            let out = dir.join(format!("mic-{busy}.wav"));
            let gate = crate::player::Gate::new(1);
            let mut a = crate::export::AudioPreview::with_player(crate::player::Player::new());
            a.start(&p, 0.0, &gate);
            std::thread::sleep(Duration::from_millis(3000));
            let mut child = crate::system::spawn_tied(audio_cmd("mic", "default", &out)).unwrap();
            let m = super::Monitor::of(&mut child);
            std::thread::sleep(Duration::from_secs(20));
            super::stop_narration(child);
            a.stop();
            drop(load);
            let (breaks, quiet, secs) = look(&out);
            eprintln!("BUSY {busy}: {secs:.1} s of sound, it breaks off {breaks} times, {:.0} ms silent ({})", quiet * 1000.0, m.said());
            all.push((busy, breaks, quiet, secs));
        }
        let _ = std::fs::remove_dir_all(&dir);
        // (the virtual cable on the test machine skips once in a while by itself)
        for (busy, breaks, quiet, secs) in all {
            assert!(secs > 15.0 && breaks <= 2 && quiet < 0.05, "busy: {busy}: {breaks} breaks, {quiet} s silent, {secs} s");
        }
    }
}

#[cfg(test)]
mod take_tests {
    use super::*;

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn pictures_are_made_smaller() {
        // left half red, right half blue, any size
        let px: Vec<u8> = (0..30 * 20).flat_map(|i| if i % 30 < 15 { [200, 0, 0, 255] } else { [0, 0, 200, 255] }).collect();
        let s = super::shrink(px.clone(), (30, 20), (10, 7));
        assert_eq!(s.len(), 10 * 7 * 4);
        assert!(s[..4] == [200, 0, 0, 255] && s[9 * 4..40] == [0, 0, 200, 255] && s[5 * 4..24] == [0, 0, 200, 255]);
        assert_eq!(super::shrink(px.clone(), (30, 20), (30, 20)), px);
    }

    /// Not a test by itself: what `audio_cmd` starts while testing.
    #[test]
    fn the_sound_recorder() {
        if let Ok(s) = std::env::var("CAMTUX_SOUND") {
            let v: Vec<&str> = s.lines().collect();
            std::process::exit(capture_audio_main(v[0], v[1], Path::new(v[2])));
        }
    }

    #[test]
    fn files_say_what_they_are() {
        let of = |f: &str| Source::of(Path::new(f));
        assert_eq!(of("/a/screen.mp4"), Some(Source::Screen));
        assert_eq!(of("/a/system-audio-3.wav"), Some(Source::System));
        assert_eq!((of("/a/screen-old.mp4"), of("/a/screen.wav"), of("/a/x.mp4")), (None, None, None));
        let m = |p: &str| crate::model::MediaItem { id: 1, path: p.into(), kind: crate::model::MediaKind::Video, duration: 1.0, width: 1, height: 1, has_audio: false, cursor_log: None, cursor_layer: false }.name();
        assert_eq!(m("/v/recording-2026-12-22_14-05-31/screen.mp4"), "Screen 12-22 14:05");
        assert_eq!(m("/v/recording-1766400000/screen.mp4"), "screen.mp4");
        assert_eq!(m("/v/holiday.mp4"), "holiday.mp4");
    }

    /// A sound card that runs a little fast: its start doesn't move, and its
    /// speed is found.
    #[test]
    fn sound_card_clocks_are_measured() {
        for (real, name) in [(1.0001, "fast"), (0.99995, "slow"), (1.0, "right")] {
            let t0 = Instant::now();
            let mut c = Clock::default();
            for i in 1..36_000 {
                let t = i as f64 / 10.0;
                // (reports come up to 90 ms late)
                let late = 0.01 + (i * 37 % 80) as f64 / 1000.0;
                c.report(t * real, t0 + Duration::from_secs_f64(t + late));
            }
            let first = c.first.unwrap().saturating_duration_since(t0).as_secs_f64();
            assert!(first < 0.02, "{name}: starts at {first}");
            assert!((c.speed() - real).abs() < 1e-5, "{name}: {} for {real}", c.speed());
        }
    }

    /// The recorder of the screen stops in the middle: it goes on in a new
    /// file, at the right moment. (Needs a screen: runs where there is one.)
    #[cfg(target_os = "linux")]
    #[test]
    fn a_recorder_that_stops_is_started_again() {
        if std::env::var_os("DISPLAY").is_none() || is_wayland() {
            return;
        }
        let root = std::env::temp_dir().join(format!("camtux-again-{}", std::process::id()));
        let s = RecordSettings { mic: Some("no-such-device".into()), system_audio: false, fps: 15, region: Region::Area(0, 0, 320, 240), out_root: root.clone(), ..Default::default() };
        let mut r = start(&s).unwrap();
        assert!(r.warnings.iter().any(|w| w.contains("Microphone can't be recorded")), "{:?}", r.warnings);
        assert_eq!(unfinished(&root).0.len(), 0, "one that is running isn't a leftover");
        std::thread::sleep(Duration::from_millis(1500));
        assert!(r.watch().troubles.is_empty());
        r.procs[0].child.kill().unwrap();
        let _ = r.procs[0].child.wait();
        std::thread::sleep(Duration::from_millis(500));
        let news = r.watch();
        assert!(news.troubles[0].contains("Screen stopped at 0:0") && !news.over, "{:?}", news.troubles);
        std::thread::sleep(Duration::from_millis(5500));
        r.watch();
        std::thread::sleep(Duration::from_millis(500));
        // what a crash would leave behind now
        let left = root.with_extension("left");
        let to = left.join("recording-x");
        std::fs::create_dir_all(&to).unwrap();
        for e in std::fs::read_dir(&r.files.dir).unwrap().flatten() {
            std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
        }
        assert!(unfinished(&left).1, "it is still being written to");
        let f = r.stop();
        std::thread::sleep(Duration::from_millis(4200));
        let (l, busy) = unfinished(&left);
        assert!(!busy && l.len() == 1 && l[0].takes.len() == 2, "{l:?}");
        for r in [&f, &l[0]] {
            assert!((r.takes[1].offset - f.takes[1].offset).abs() < 0.1, "{l:?} {f:?}");
            // each piece has the pointer, at its own time
            let logs: Vec<_> = r.takes.iter().map(|t| crate::media::load_cursor_log(&crate::media::probe(&t.file, 1).unwrap().cursor_log.expect("a cursor log"))).collect();
            assert!(logs.iter().all(|l| l.layer && !l.samples.is_empty() && !l.images.is_empty()), "{:?}", logs.iter().map(|l| (l.layer, l.samples.len(), l.images.len())).collect::<Vec<_>>());
            let apart = (logs[0].samples[0].0 - logs[1].samples[0].0) as f64;
            assert!((apart - (r.takes[1].offset - r.takes[0].offset)).abs() < 0.05, "{apart} {:?}", r.takes);
        }
        let _ = std::fs::remove_dir_all(&left);
        assert_eq!(f.takes.len(), 2, "{f:?}");
        let secs: Vec<f64> = f.takes.iter().map(|t| crate::media::probe(&t.file, 1).unwrap().duration).collect();
        eprintln!("pieces of {secs:?} s, the second at {}", f.takes[1].offset);
        assert!(f.takes[1].offset > secs[0] && f.takes[1].offset < secs[0] + 2.0);
        assert!(secs[1] > 1.5);
        let colours = crate::media::ffprobe().args(["-v", "error", "-select_streams", "v", "-show_entries", "stream=color_space", "-of", "csv=p=0"]).arg(&f.takes[1].file).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&colours.stdout).trim(), "bt709");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A microphone that goes away and comes back: attempts in between leave
    /// nothing behind, and what comes after is at the right place.
    #[test]
    fn a_microphone_comes_back() {
        let root = std::env::temp_dir().join(format!("camtux-mic-{}", std::process::id()));
        let s = RecordSettings { out_root: root.clone(), ..Default::default() };
        let dir = new_dir(&s).unwrap();
        let n = std::cell::Cell::new(0);
        let make = move |out: &Path, _: bool| {
            n.set(n.get() + 1);
            let mut c = ff();
            match n.get() {
                1 => c.args(["-re", "-f", "lavfi", "-i", "sine=d=4.5"]),
                2 | 3 => c.args(["-f", "lavfi", "-i", "nothing_like_this"]),
                _ => c.args(["-re", "-f", "lavfi", "-i", "sine=d=60"]),
            };
            c.arg(out);
            c
        };
        let mut r = begin(&s, dir, vec![], vec![Plan { source: Source::Microphone, make: Box::new(make) }], vec![], Pace::new()).unwrap();
        let t0 = Instant::now();
        let mut told = vec![];
        while t0.elapsed().as_secs_f64() < 14.5 {
            let news = r.watch();
            assert!(!news.over);
            told.extend(news.troubles);
            std::thread::sleep(Duration::from_millis(200));
        }
        assert!(told.len() == 1 && told[0].contains("Microphone stopped at 0:0"), "{told:?}");
        let f = r.stop();
        assert_eq!(f.takes.len(), 2, "{f:?}");
        assert!(f.takes[1].offset > 7.0 && f.takes[1].offset < 10.0, "{f:?}");
        assert!(f.troubles.len() == 2 && f.troubles[1].contains("went on at 0:0"), "{:?}", f.troubles);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A pointer that rests stays where it is until it moves.
    #[test]
    fn a_resting_pointer_does_not_creep() {
        use crate::media::CursorSample as S;
        let mut k = CursorKeeper::new(PathBuf::from("/nowhere/cursor.json"), true);
        for i in 0..200 {
            let t = i as f32 * 0.016;
            let x = if i < 150 { 100.0 } else { 500.0 };
            k.add(S(t, x, 50.0, 0, 0));
        }
        assert_eq!(k.log.at(149.0 * 0.016 - 0.001).unwrap().0, 100.0);
        assert_eq!(k.log.at(2.5).unwrap().0, 500.0);
        assert!(k.log.samples.len() <= 4);
    }
}
