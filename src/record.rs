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
#![cfg_attr(windows, allow(unused_imports, dead_code))]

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

#[derive(Clone, Debug)]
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
    /// X11 only: (x, y, w, h) instead of the whole screen.
    pub area: Option<(u32, u32, u32, u32)>,
    /// X11: record the cursor as its own layer (resize, hide, smooth later).
    pub cursor_layer: bool,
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
            area: None,
            cursor_layer: true,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct RecordedFiles {
    /// Seconds each file started after the first one (for A/V alignment).
    pub offsets: Vec<(PathBuf, f64)>,
    pub dir: PathBuf,
    pub screen: Option<PathBuf>,
    pub mic: Option<PathBuf>,
    pub system: Option<PathBuf>,
    pub webcam: Option<PathBuf>,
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
fn pactl(args: &[&str]) -> std::io::Result<std::process::Output> {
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

struct Proc {
    name: &'static str,
    child: Child,
    stop: Stop,
    started: Instant,
    file: Option<PathBuf>,
    first_sample: Option<FirstSample>,
}

impl Proc {
    fn new(name: &'static str, mut child: Child, stop: Stop, file: Option<PathBuf>) -> Self {
        let first_sample = file.as_ref().map(|_| watch_first_sample(&mut child));
        Proc { name, child, stop, started: Instant::now(), file, first_sample }
    }
    /// When this stream's first sample arrived (falls back to spawn time).
    fn start_time(&self) -> Instant {
        self.first_sample.as_ref().and_then(|f| f.lock().ok().and_then(|g| *g)).unwrap_or(self.started)
    }
}

pub struct Recording {
    procs: Vec<Proc>,
    #[cfg(target_os = "linux")]
    portal_stop: Option<Sender<()>>,
    #[cfg(target_os = "linux")]
    _fd: Option<OwnedFd>,
    /// Cursor logger: stop flag, thread, its clock start and its file.
    cursor: Option<(Arc<AtomicBool>, std::thread::JoinHandle<()>, Instant, PathBuf)>,
    pub started: Instant,
    pub files: RecordedFiles,
    pub warnings: Vec<String>,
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

/// Estimate the wall-clock moment of a recorder's first sample: each
/// progress report says how much media has been written (`out_time_us`) at
/// the moment it is printed, so `now - out_time` is the start time plus a
/// small reporting delay. The smallest estimate is the most accurate one.
fn watch_first_sample(child: &mut Child) -> FirstSample {
    let first: FirstSample = Arc::new(std::sync::Mutex::new(None));
    if let Some(err) = child.stderr.take() {
        let f = first.clone();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(err).lines() {
                let Ok(line) = line else { break };
                let Some(v) = line.strip_prefix("out_time_us=") else { continue };
                let Ok(us) = v.trim().parse::<u64>() else { continue };
                if us == 0 {
                    continue;
                }
                let Some(est) = Instant::now().checked_sub(Duration::from_micros(us)) else { continue };
                if let Ok(mut g) = f.lock()
                    && g.map(|old| est < old).unwrap_or(true) {
                        *g = Some(est);
                    }
            }
        });
    }
    first
}

#[cfg(target_os = "linux")]
fn audio_cmd(source: &str, out: &Path) -> Command {
    let mut c = ff();
    c.args(["-f", "pulse", "-i", source, "-ac", "2", "-ar", "48000", "-c:a", "pcm_s16le"]).arg(out);
    c
}

#[cfg(target_os = "linux")]
/// Voice narration: record a microphone (None = the default one) to a WAV
/// file. Stop with [`stop_narration`].
pub fn start_narration(mic: Option<&str>, out: &Path) -> Result<(std::process::Child, FirstSample)> {
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut child = audio_cmd(mic.unwrap_or("default"), out).spawn().context("could not start ffmpeg for the microphone")?;
    let first = watch_first_sample(&mut child);
    Ok((child, first))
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
fn cursor_logger(path: PathBuf, stop: Arc<AtomicBool>, origin: (f32, f32), layer: bool, t0: Instant) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        use crate::media::{CursorImage, CursorLog, CursorSample};
        use x11rb::protocol::xfixes::ConnectionExt as _;
        use x11rb::protocol::xproto::ConnectionExt;
        let Ok((conn, screen)) = x11rb::connect(None) else { return };
        if layer {
            let _ = conn.xfixes_query_version(4, 0).map(|c| c.reply());
        }
        let root = conn.setup().roots[screen].root;
        let mut log = CursorLog { layer, ..Default::default() };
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
                if let x11rb::protocol::Event::XfixesCursorNotify(n) = ev {
                    serial = n.cursor_serial;
                    changed = true;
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
                if !log.images.iter().any(|i| i.serial == serial)
                    && log.images.len() < 256
                    && img.width <= 512
                    && img.height <= 512
                    && image_px + img.cursor_image.len() <= MAX_IMAGE_PX
                {
                    image_px += img.cursor_image.len();
                    log.images.push(CursorImage { serial, w: img.width, h: img.height, xhot: img.xhot, yhot: img.yhot, argb: img.cursor_image });
                }
            }
            if let Ok(cookie) = conn.query_pointer(root)
                && let Ok(r) = cookie.reply()
            {
                if layer && r.child != last_child {
                    // pointer moved onto another window: its cursor may differ
                    last_child = r.child;
                    changed = true;
                }
                let t = t0.elapsed().as_secs_f32();
                let m = u16::from(r.mask);
                let buttons = u8::from(m & (1 << 8) != 0) | (u8::from(m & (1 << 10) != 0) << 1);
                let p = CursorSample(t, r.root_x as f32 - origin.0, r.root_y as f32 - origin.1, buttons, serial);
                if keep_sample(&log, &p) {
                    log.samples.push(p);
                }
            }
            std::thread::sleep(Duration::from_millis(16));
        }
        write_cursor_log(&path, &log);
    })
}

/// Give the recorders a moment, then drop the optional sources that failed
/// to start (bad device, missing pulse support, …) with a warning. A
/// failing screen capture is fatal: its message is returned.
fn check_started(procs: &mut Vec<Proc>, files: &mut RecordedFiles, warnings: &mut Vec<String>) -> Option<String> {
    std::thread::sleep(Duration::from_millis(600));
    let mut fatal = None;
    procs.retain_mut(|p| match p.child.try_wait() {
        Ok(Some(st)) => {
            match p.name {
                "mic" => {
                    files.mic = None;
                    warnings.push("Microphone could not be opened; recording without it.".to_string());
                }
                "system" => {
                    files.system = None;
                    warnings.push("System audio could not be captured; recording without it.".to_string());
                }
                "webcam" => {
                    files.webcam = None;
                    warnings.push("Camera could not be opened; recording without it.".to_string());
                }
                name => fatal = Some(format!("The {name} recorder stopped immediately ({st}).")),
            }
            false
        }
        _ => true,
    });
    fatal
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
        let _ = std::fs::rename(&tmp, path);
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
    if lead <= 0.0 {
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
    if std::fs::write(&tmp, json).is_ok() && std::fs::rename(&tmp, path).is_ok() {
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

/// Ask the portal for a screencast. Returns (pipewire fd, node id, size) and
/// a sender that ends the portal session when the recording stops.
/// Screencast stream fd, PipeWire node, optional stream size and a sender
/// that closes the portal session when dropped.
#[cfg(target_os = "linux")]
type PortalStream = (OwnedFd, u32, Option<(i32, i32)>, Sender<()>);

#[cfg(target_os = "linux")]
fn open_portal() -> Result<PortalStream> {
    let (tx, rx) = channel::<Result<(OwnedFd, u32, Option<(i32, i32)>)>>();
    let (stop_tx, stop_rx) = channel::<()>();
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
                Ok((fd, node, size, session))
            }
            .await;
            match res {
                Ok((fd, node, size, session)) => {
                    let _ = tx.send(Ok((fd, node, size)));
                    let _ = stop_rx.recv();
                    let _ = session.close().await;
                }
                Err(e) => {
                    let _ = tx.send(Err(e));
                }
            }
        });
    });
    let (fd, node, size) = rx.recv().map_err(|_| anyhow!("portal thread died"))??;
    Ok((fd, node, size, stop_tx))
}

#[cfg(target_os = "linux")]
/// Start everything. Blocks while the Wayland portal dialog is open, so call
/// from a worker thread.
pub fn start(settings: &RecordSettings) -> Result<Recording> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let dir = settings.out_root.join(format!("recording-{stamp}"));
    std::fs::create_dir_all(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let mut files = RecordedFiles { dir: dir.clone(), ..Default::default() };
    let mut procs: Vec<Proc> = vec![];
    let mut portal_stop = None;
    let mut keep_fd = None;
    let mut cursor = None;
    let fps = settings.fps.clamp(5, 120);

    if settings.record_screen {
        let screen = dir.join("screen.mp4");
        if is_wayland() {
            if !crate::export::which("gst-launch-1.0") {
                anyhow::bail!(
                    "Wayland recording needs GStreamer with the PipeWire plugin.\nOn CachyOS/Arch: sudo pacman -S gstreamer gst-plugins-base gst-plugin-pipewire"
                );
            }
            let (fd, node, size, stop) = open_portal()?;
            let (w, h) = size.map(|(w, h)| (w.max(2) as u32, h.max(2) as u32)).unwrap_or((1920, 1080));
            let (w, h) = (w & !1, h & !1);
            let raw = fd.as_raw_fd();
            let mut gst = crate::proc::command("gst-launch-1.0");
            gst.args(["-q", "-e", "pipewiresrc"])
                .arg(format!("fd={raw}"))
                .arg(format!("path={node}"))
                .args(["do-timestamp=true", "keepalive-time=1000", "always-copy=true", "!", "queue", "!", "videoconvert", "!", "videoscale", "!", "videorate", "!"])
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
            let mut gchild = gst.spawn().context("could not start gst-launch-1.0")?;
            let pipe = gchild.stdout.take().unwrap();
            let mut enc = ff();
            enc.args(["-f", "rawvideo", "-pix_fmt", "yuv420p", "-s", &format!("{w}x{h}"), "-r", &fps.to_string(), "-i", "-"])
                .args(["-c:v", "libx264", "-preset", "veryfast", "-tune", "zerolatency", "-crf", "20", "-pix_fmt", "yuv420p", "-movflags", mp4_flags(), "-force_key_frames", "expr:gte(t,n_forced)"])
                .arg(&screen)
                .stdin(Stdio::from(pipe));
            let echild = enc.spawn().context("could not start ffmpeg")?;
            procs.push(Proc::new("screen-capture", gchild, Stop::Interrupt, None));
            procs.push(Proc::new("screen-encode", echild, Stop::Wait, Some(screen.clone())));
            portal_stop = Some(stop);
            keep_fd = Some(fd);
        } else {
            let display = std::env::var("DISPLAY").unwrap_or_else(|_| ":0".into());
            let (sw, sh) = x11_screen_size().unwrap_or((1920, 1080));
            let (x, y, w, h) = match settings.area {
                Some((x, y, w, h)) => {
                    let x = x.min(sw.saturating_sub(16));
                    let y = y.min(sh.saturating_sub(16));
                    (x, y, w.clamp(16, sw.saturating_sub(x).max(16)), h.clamp(16, sh.saturating_sub(y).max(16)))
                }
                None => (0, 0, sw, sh),
            };
            // with an editable cursor layer the video has no cursor and
            // CamTux draws the logged one (resizable, hideable, smoothable)
            let layer = settings.cursor_layer && xfixes_cursor_images();
            let mut c = ff();
            c.args(["-f", "x11grab", "-draw_mouse", if layer { "0" } else { "1" }, "-framerate", &fps.to_string()])
                .args(["-video_size", &format!("{}x{}", w & !1, h & !1)])
                .args(["-i", &format!("{display}+{x},{y}")])
                .args(["-c:v", "libx264", "-preset", "veryfast", "-tune", "zerolatency", "-crf", "20", "-pix_fmt", "yuv420p", "-movflags", mp4_flags(), "-force_key_frames", "expr:gte(t,n_forced)"])
                .arg(&screen);
            procs.push(Proc::new("screen", c.spawn().context("could not start ffmpeg")?, Stop::Quit, Some(screen.clone())));
            let stop = Arc::new(AtomicBool::new(false));
            let t0 = Instant::now();
            let cpath = dir.join("cursor.json");
            cursor = Some((stop.clone(), cursor_logger(cpath.clone(), stop, (x as f32, y as f32), layer, t0), t0, cpath));
        }
        files.screen = Some(screen);
    }

    let mut early_warnings: Vec<String> = vec![];
    if let Some(src) = &settings.mic {
        let p = dir.join("microphone.wav");
        if let Ok(c) = audio_cmd(src, &p).spawn() {
            procs.push(Proc::new("mic", c, Stop::Quit, Some(p.clone())));
            files.mic = Some(p);
        }
    }
    if settings.system_audio {
        let mon = monitor_source(settings.system_device.as_deref());
        let p = dir.join("system-audio.wav");
        match audio_cmd(&mon, &p).spawn() {
            Ok(c) => {
                procs.push(Proc::new("system", c, Stop::Quit, Some(p.clone())));
                files.system = Some(p);
            }
            Err(e) => early_warnings.push(format!("System audio could not be started ({e}); recording without it.")),
        }
    }
    if let Some(dev) = &settings.webcam {
        let p = dir.join("webcam.mp4");
        let mut c = ff();
        c.args(["-f", "v4l2", "-i", dev])
            .args(["-c:v", "libx264", "-preset", "veryfast", "-tune", "zerolatency", "-crf", "23", "-pix_fmt", "yuv420p", "-movflags", mp4_flags(), "-force_key_frames", "expr:gte(t,n_forced)"])
            .arg(&p);
        if let Ok(ch) = c.spawn() {
            procs.push(Proc::new("webcam", ch, Stop::Quit, Some(p.clone())));
            files.webcam = Some(p);
        }
    }
    if procs.is_empty() {
        anyhow::bail!("Nothing to record: enable the screen, a microphone, system audio or a webcam");
    }

    let mut warnings = early_warnings;
    let fatal = check_started(&mut procs, &mut files, &mut warnings);
    let mut rec = Recording { procs, portal_stop, _fd: keep_fd, cursor, started: Instant::now(), files, warnings };
    if let Some(f) = fatal {
        let _ = rec.stop_inner();
        anyhow::bail!("{f} Check that ffmpeg is installed with x11grab/libx264 support.");
    }
    if rec.procs.is_empty() {
        let _ = rec.stop_inner();
        anyhow::bail!("None of the selected sources could be opened.\n{}", rec.warnings.join("\n"));
    }
    Ok(rec)
}

impl Drop for Recording {
    /// Never leave recorders running: if a Recording is dropped without
    /// stop() (app closing, panic), stop and reap every child process.
    fn drop(&mut self) {
        if !self.procs.is_empty() {
            let _ = self.stop_inner();
        }
    }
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
        let _ = std::fs::rename(&tmp, path);
    } else {
        let _ = std::fs::remove_file(&tmp);
    }
}

impl Recording {
    fn stop_inner(&mut self) -> RecordedFiles {
        for p in &mut self.procs {
            match p.stop {
                Stop::Quit => {
                    if let Some(stdin) = p.child.stdin.as_mut() {
                        let _ = stdin.write_all(b"q");
                        let _ = stdin.flush();
                    }
                }
                #[cfg(target_os = "linux")]
                Stop::Interrupt => unsafe {
                    libc::kill(p.child.id() as i32, libc::SIGINT);
                },
                Stop::Wait => {}
            }
        }
        let deadline = Instant::now() + Duration::from_secs(8);
        // files their recorder has finished properly
        let mut finished: Vec<PathBuf> = vec![];
        for p in &mut self.procs {
            loop {
                match p.child.try_wait() {
                    Ok(Some(st)) => {
                        if st.success() && hybrid_mp4() {
                            finished.extend(p.file.clone());
                        }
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
        // align streams by when their first sample arrived
        let recorded: Vec<&Proc> = self.procs.iter().filter(|p| p.file.is_some()).collect();
        let first = recorded.iter().map(|p| p.start_time()).min();
        let mut offsets = vec![];
        for p in recorded {
            if let (Some(f), Some(first)) = (&p.file, first) {
                offsets.push((f.clone(), p.start_time().duration_since(first).as_secs_f64()));
            }
        }
        let screen_start = self.procs.iter().find(|p| p.name == "screen").map(|p| p.start_time());
        self.procs.clear();
        for f in [&self.files.screen, &self.files.webcam].into_iter().flatten() {
            if !finished.contains(f) {
                finalize_mp4(f);
            }
        }
        self.files.offsets = offsets;
        if let Some((stop, h, t0, cpath)) = self.cursor.take() {
            stop.store(true, Ordering::Relaxed);
            let _ = h.join();
            // the log's clock started before the video's first frame: put
            // its samples on the video's clock
            if let Some(ss) = screen_start {
                shift_cursor_log(&cpath, ss.saturating_duration_since(t0).as_secs_f32());
            }
        }
        #[cfg(target_os = "linux")]
        if let Some(s) = self.portal_stop.take() {
            let _ = s.send(());
        }
        // fragmented writes need a moment to flush
        let mut f = self.files.clone();
        let ok = |p: &Option<PathBuf>| p.clone().filter(|p| std::fs::metadata(p).map(|m| m.len() > 1024).unwrap_or(false));
        f.screen = ok(&f.screen);
        f.mic = ok(&f.mic);
        f.system = ok(&f.system);
        f.webcam = ok(&f.webcam);
        f
    }

    pub fn stop(mut self) -> RecordedFiles {
        self.stop_inner()
    }
}

// ------------------------------------------------------------ global toggle

#[cfg(target_os = "linux")]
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

#[cfg(target_os = "linux")]
/// Send a command to a running CamTux (`camtux --toggle-record`).
pub fn ipc_send(cmd: &str) -> bool {
    let Some(path) = socket_path() else { return false };
    match std::os::unix::net::UnixStream::connect(path) {
        Ok(mut s) => s.write_all(cmd.as_bytes()).is_ok(),
        Err(_) => false,
    }
}

#[cfg(target_os = "linux")]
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
                let _ = std::io::Read::read_to_end(&mut std::io::Read::take(&stream, 64), &mut buf);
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
        let screen = f.screen.expect("screen file");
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
