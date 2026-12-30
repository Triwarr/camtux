//! Windows recorders.
//!
//! * Screen: ffmpeg `ddagrab` (Windows' desktop duplication, which hands over
//!   what the graphics card shows), or `gdigrab` where that doesn't work and
//!   for several screens at once. Cursor drawn in. A large screen's pictures
//!   stay on the graphics card until they are encoded, if that is quicker.
//! * Microphone and system audio: CamTux's own WASAPI capture helper
//!   (`camtux --capture-audio …`, a second copy of this program). System
//!   audio is WASAPI loopback of an output device. The helper behaves like
//!   an ffmpeg recorder: it stops on "q" on stdin and reports its progress
//!   (`out_time_us=`) on stderr, so start-time alignment works the same.
//! * Webcam: ffmpeg DirectShow.
//! * Cursor log: polled position and buttons, for cursor effects and click
//!   sounds.

pub use crate::sound_card::{list_mics, list_outputs};
use super::{audio_cmd, CAMERA_ENCODER, Pace, Plan, RecordSettings, Recording, Source, begin, ff, mp4_flags, new_dir, screen};
use anyhow::Result;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

pub fn is_wayland() -> bool {
    false
}

/// DirectShow cameras, as ffmpeg lists them.
pub fn list_webcams() -> Vec<(String, String)> {
    let Ok(out) = crate::proc::command("ffmpeg").args(["-hide_banner", "-list_devices", "true", "-f", "dshow", "-i", "dummy"]).stdin(Stdio::null()).output() else {
        return vec![];
    };
    parse_dshow_cameras(&String::from_utf8_lossy(&out.stderr))
}

/// The `"Name" (video)` lines of `ffmpeg -list_devices true -f dshow`.
fn parse_dshow_cameras(s: &str) -> Vec<(String, String)> {
    let mut v = vec![];
    for line in s.lines() {
        if !line.trim_end().ends_with("(video)") {
            continue;
        }
        let Some(a) = line.find('"') else { continue };
        let Some(b) = line[a + 1..].find('"') else { continue };
        let name = line[a + 1..a + 1 + b].to_string();
        if !name.is_empty() && !v.iter().any(|x: &(String, String)| x.0 == name) {
            v.push((name.clone(), name));
        }
    }
    v
}

/// The whole desktop (all monitors): left, top, width, height in pixels.
fn virtual_screen() -> (i32, i32, i32, i32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN};
    // SAFETY: plain system metric queries.
    unsafe { (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN).max(16), GetSystemMetrics(SM_CYVIRTUALSCREEN).max(16)) }
}

/// The area to record: the user's area kept inside the desktop, or the whole
/// desktop; even sizes (H.264 needs them).
fn capture_area(desk: (i32, i32, i32, i32), area: Option<(i32, i32, u32, u32)>) -> (i32, i32, i32, i32) {
    let (dx, dy, dw, dh) = desk;
    let (x, y, w, h) = match area {
        Some((x, y, w, h)) => {
            let x = x.clamp(dx, dx + dw - 16);
            let y = y.clamp(dy, dy + dh - 16);
            (x, y, (w as i32).clamp(16, dx + dw - x), (h as i32).clamp(16, dy + dh - y))
        }
        None => desk,
    };
    (x, y, w & !1, h & !1)
}

/// Log cursor position and pressed buttons ~60 times a second into `path`
/// as a [`crate::media::CursorLog`] (positions relative to the recorded
/// area's corner).
fn cursor_logger(path: PathBuf, stop: Arc<AtomicBool>, origin: (f32, f32), pace: Arc<Pace>) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        use crate::media::CursorSample;
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
        use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let mut keeper = super::CursorKeeper::new(path, false);
        // held now, or pressed since the last look (a quick click fits in
        // between two looks)
        // SAFETY: takes a virtual-key code.
        let pressed = |key: u16| unsafe { GetAsyncKeyState(key as i32) as u16 & 0x8001 != 0 };
        // (with the buttons swapped the right one is the first)
        // SAFETY: a plain query.
        let swapped = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetSystemMetrics(windows_sys::Win32::UI::WindowsAndMessaging::SM_SWAPBUTTON) != 0 };
        let (first, second) = if swapped { (VK_RBUTTON, VK_LBUTTON) } else { (VK_LBUTTON, VK_RBUTTON) };
        // (what was clicked before doesn't count)
        let _ = (pressed(first), pressed(second));
        while !stop.load(Ordering::Relaxed) {
            let mut pt = POINT { x: 0, y: 0 };
            // SAFETY: GetCursorPos writes into the POINT we own.
            let ok = unsafe { GetCursorPos(&mut pt) != 0 };
            let (left, right) = (pressed(first), pressed(second));
            if ok && let Some(t) = pace.now() {
                let buttons = u8::from(left) | (u8::from(right) << 1);
                let p = CursorSample(t, pt.x as f32 - origin.0, pt.y as f32 - origin.1, buttons, 0);
                keeper.add(p);
            }
            keeper.save_now_and_then();
            std::thread::sleep(Duration::from_millis(16));
        }
        keeper.finish();
    })
}

/// A screen as a graphics card has it: the card, its number there, its place
/// on the desktop, and who made the card.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Output {
    card: u32,
    screen: u32,
    at: (i32, i32, i32, i32),
    maker: u32,
}

/// All of them. Those that are turned are left out: their pictures lie on their
/// side.
fn outputs() -> Vec<Output> {
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_MODE_ROTATION_IDENTITY, DXGI_MODE_ROTATION_UNSPECIFIED};
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};
    let mut v = vec![];
    // SAFETY: plain queries; the objects release themselves.
    unsafe {
        let Ok(f) = CreateDXGIFactory1::<IDXGIFactory1>() else { return v };
        for card in 0..16 {
            let Ok(a) = f.EnumAdapters(card) else { break };
            let maker = a.GetDesc().map_or(0, |d| d.VendorId);
            for screen in 0..16 {
                let Ok(o) = a.EnumOutputs(screen) else { break };
                let Ok(d) = o.GetDesc() else { continue };
                let r = d.DesktopCoordinates;
                if d.AttachedToDesktop.as_bool() && (d.Rotation == DXGI_MODE_ROTATION_IDENTITY || d.Rotation == DXGI_MODE_ROTATION_UNSPECIFIED) {
                    v.push(Output { card, screen, at: (r.left, r.top, r.right - r.left, r.bottom - r.top), maker });
                }
            }
        }
    }
    v
}

/// A part of one screen, as Windows' desktop duplication knows it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Quick {
    on: Output,
    /// Its corner on that screen, and its size.
    part: (i32, i32, i32, i32),
}

/// How a screen's pictures get to the encoder.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Way {
    /// They stay on the graphics card, in one of the ways there are for it
    /// ([`screen::stays_on_card`]); otherwise they are fetched into the
    /// computer's memory first.
    stays: Option<usize>,
    /// Taking, converting and encoding happen at the same time.
    side_by_side: bool,
}

/// The simplest, for screens that aren't large.
const SIMPLE: Way = Way { stays: None, side_by_side: false };

/// The part (x, y, w, h) of the desktop on the one screen that has all of it.
fn quick(outputs: &[Output], (x, y, w, h): (i32, i32, i32, i32)) -> Option<Quick> {
    outputs.iter().find(|Output { at: s, .. }| x >= s.0 && y >= s.1 && x + w <= s.0 + s.2 && y + h <= s.1 + s.3).map(|o| Quick { on: *o, part: (x - o.at.0, y - o.at.1, w, h) })
}

/// Brings a picture from the graphics card into the computer's memory.
const FETCH: &str = "hwdownload,format=bgra,";

/// A recording is about to begin, so there's no time to try out more.
static HURRY: AtomicBool = AtomicBool::new(false);

/// Held while something is tried out: two at once would slow each other down,
/// and a recording even more.
static TRYING: std::sync::Mutex<()> = std::sync::Mutex::new(());

impl Quick {
    /// ffmpeg's options for the graphics card.
    fn device(&self) -> Vec<String> {
        ["-init_hw_device", &format!("d3d11va=screen:{}", self.on.card), "-filter_hw_device", "screen"].iter().map(|s| s.to_string()).collect()
    }

    /// The filter that the pictures come from.
    fn source(&self, fps: u32) -> String {
        let (x, y, w, h) = self.part;
        format!("ddagrab=output_idx={}:draw_mouse=1:framerate={fps}:video_size={w}x{h}:offset_x={x}:offset_y={y}", self.on.screen)
    }

    /// ffmpeg's options up to the encoder, whose filters are `more`.
    fn input(&self, fps: u32, way: Way, more: &str) -> Vec<String> {
        let fetch = if way.stays.is_some() { "" } else { FETCH };
        let filters = if !way.side_by_side {
            ["-filter_complex", &format!("{},{fetch}{more}[v]", self.source(fps)), "-map", "[v]"].iter().map(|s| s.to_string()).collect()
        } else if way.stays.is_some() {
            screen::side_by_side(|r| self.source(r), fps, &[more])
        } else {
            screen::side_by_side(|r| self.source(r), fps, &[fetch.trim_end_matches(','), more])
        };
        [self.device(), filters].concat()
    }

    /// Does it work here? (Not over a remote desktop, on a computer without
    /// a proper graphics card, or with an old ffmpeg.) Asked once.
    fn works(&self) -> bool {
        type Tried = std::collections::HashMap<(u32, u32), bool>;
        static TRIED: std::sync::Mutex<Option<Tried>> = std::sync::Mutex::new(None);
        let mut t = TRIED.lock().unwrap_or_else(|e| e.into_inner());
        *t.get_or_insert_default().entry((self.on.card, self.on.screen)).or_insert_with(|| {
            let mut c = crate::media::ffmpeg();
            c.args(self.input(30, SIMPLE, "null")).args(["-frames:v", "5", "-f", "null", "-"]);
            let r = crate::media::output_within(c, Duration::from_secs(8));
            // (that it ran says nothing yet: it also has to have succeeded)
            let why = match &r {
                Ok(o) if o.status.success() => None,
                Ok(o) => Some(String::from_utf8_lossy(&o.stderr).lines().next().unwrap_or("no reason given").to_string()),
                Err(e) => Some(e.to_string()),
            };
            crate::log::note(format!("desktop duplication of screen {}.{}: {}", self.on.card, self.on.screen, why.as_ref().map_or("works".into(), |w| format!("doesn't work ({w})"))));
            why.is_none()
        })
    }

    /// The encoder for this part when it goes this way.
    fn encoder(&self, way: Way, fps: u32) -> screen::Encoder {
        let (w, h) = (self.part.2 as u32, self.part.3 as u32);
        let own = way.stays.and_then(|i| screen::stays_on_card(self.on.maker, w, h, fps).into_iter().nth(i));
        own.unwrap_or_else(|| screen::best(w, h, fps))
    }

    /// The best way for this part. For large ones they are tried out with the
    /// whole screen, which takes a few seconds, once.
    /// `ahead`: nobody is waiting for it yet.
    fn way(&self, fps: u32, ahead: bool) -> Option<Way> {
        if !self.works() {
            return None;
        }
        if !screen::much(self.part.2 as u32, self.part.3 as u32, fps) {
            return Some(SIMPLE);
        }
        // (`true`: all that was worth trying has been tried)
        type Tried = std::collections::HashMap<(u32, u32, i32, i32, u32), (Way, bool)>;
        static TRIED: std::sync::Mutex<Option<Tried>> = std::sync::Mutex::new(None);
        let (w, h) = (self.on.at.2 & !1, self.on.at.3 & !1);
        let key = (self.on.card, self.on.screen, w, h, fps);
        let known = || TRIED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().get(&key).filter(|(_, all)| *all || !ahead).map(|(way, _)| *way);
        if let Some(way) = known() {
            return Some(way);
        }
        let _one_at_a_time = TRYING.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(way) = known() {
            return Some(way);
        }
        let hurry = || HURRY.load(Ordering::Relaxed);
        if ahead && hurry() {
            // a recording has begun in the meantime
            return None;
        }
        let whole = Quick { part: (0, 0, w, h), ..*self };
        let ways = whole.ways(fps);
        let best = screen::quickest(ways.len(), fps, hurry, |i| whole.try_out(ways[i], fps));
        let way = best.map_or(SIMPLE, |(i, _)| ways[i]);
        TRIED.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().insert(key, (way, !hurry()));
        // none keeps up: note which step is the slow one
        if best.is_none_or(|(_, v)| !screen::keeps_up(v, fps)) {
            whole.explain(fps);
        }
        Some(way)
    }

    /// All the ways for this part, the most promising first. (Those that aren't
    /// side by side are for an ffmpeg that can't do that.)
    fn ways(&self, fps: u32) -> Vec<Way> {
        let n = screen::stays_on_card(self.on.maker, self.part.2 as u32, self.part.3 as u32, fps).len();
        let mut v: Vec<Way> = (0..n).map(Some).chain([None]).map(|stays| Way { stays, side_by_side: true }).collect();
        if n > 1 {
            v.push(Way { stays: Some(1), side_by_side: false });
        }
        v.push(SIMPLE);
        v
    }

    /// Pictures a second in this way, if it works and its colours are right.
    fn try_out(&self, way: Way, fps: u32) -> Option<f64> {
        let enc = self.encoder(way, fps);
        let looks = if way.stays.is_some() { screen::looks_right(&self.device(), &self.source(fps), FETCH, &enc) } else { Ok(()) };
        let r = looks.and_then(|()| screen::speed(&self.input(fps, way, &enc.filter()), &enc));
        let what = r.as_ref().map_or_else(|e| format!("no ({e})"), |v| format!("{v:.1} a second"));
        crate::log::note(format!("tried {}×{} at {fps}, {}, {}: {what}", self.part.2, self.part.3, way.name(), enc.name));
        r.ok()
    }

    /// Notes how quick each step is by itself.
    fn explain(&self, fps: u32) {
        let mut steps = vec![("the screen alone", self.input(fps, Way { stays: Some(0), side_by_side: true }, "null"))];
        for (i, e) in screen::stays_on_card(self.on.maker, self.part.2 as u32, self.part.3 as u32, fps).iter().enumerate().filter(|(i, e)| *i == 0 || e.unsure) {
            steps.push(if i == 0 { ("the screen, and its colours converted", self.input(fps, Way { stays: Some(i), side_by_side: true }, &e.filter())) } else { ("the same by Direct3D", self.input(fps, Way { stays: Some(i), side_by_side: true }, &e.filter())) });
        }
        steps.push(("the screen, fetched", self.input(fps, Way { stays: None, side_by_side: true }, "null")));
        for (name, input) in steps {
            if HURRY.load(Ordering::Relaxed) {
                return;
            }
            let r = screen::speed_alone(&input);
            crate::log::note(format!("{name}: {}", r.map_or_else(|e| format!("no ({e})"), |v| format!("{v:.1} a second"))));
        }
    }
}

impl Way {
    fn name(self) -> &'static str {
        match (self.stays.is_some(), self.side_by_side) {
            (true, true) => "on the graphics card, side by side",
            (true, false) => "on the graphics card",
            (false, true) => "fetched, side by side",
            (false, false) => "fetched",
        }
    }
}

/// There is time again. (To be said before anything starts that may be in a
/// hurry.)
pub(super) fn no_hurry() {
    HURRY.store(false, Ordering::Relaxed);
}

/// Find out before a recording begins how its screen can be recorded.
pub(super) fn try_quick(settings: &RecordSettings) {
    if let Some(q) = quick(&outputs(), capture_area(virtual_screen(), settings.region.area())) {
        q.way(settings.fps.clamp(5, 120), true);
    }
}

/// Start everything. `safe`: the plain way, which works everywhere.
pub(super) fn start_with(settings: &RecordSettings, safe: bool) -> Result<Recording> {
    let dir = new_dir(settings)?;
    let mut plans: Vec<Plan> = vec![];
    let mut cursor = None;
    let pace = Pace::new();
    let fps = settings.fps.clamp(5, 120);
    if settings.record_screen {
        let (x, y, w, h) = capture_area(virtual_screen(), settings.region.area());
        let size = (w as u32, h as u32);
        HURRY.store(true, Ordering::Relaxed);
        let duplicate = quick(&outputs(), (x, y, w, h)).filter(|_| !safe).and_then(|q| Some((q, q.way(fps, false)?)));
        let plain = screen::plain(size.0, size.1, fps);
        let enc = match duplicate {
            Some((q, way)) => q.encoder(way, fps),
            None if safe => plain.clone(),
            None => screen::best(size.0, size.1, fps),
        };
        let name = duplicate.map_or("gdigrab".into(), |(_, way)| format!("desktop duplication, {}", way.name()));
        // (whatever is still being tried out would slow the recording down)
        drop(TRYING.lock().unwrap_or_else(|e| e.into_inner()));
        crate::log::note(format!("screen: {w}×{h} at {fps}, {name}, {}", enc.name));
        let make = move |out: &Path, failed: bool| {
            let mut c = ff();
            // (also after a question of Windows itself, during which nobody
            // may see the screen)
            if failed {
                crate::log::note("the screen's recorder failed: gdigrab and x264 from here on");
            }
            if let Some((q, way)) = duplicate.filter(|_| !failed) {
                c.args(&enc.before).args(q.input(fps, way, &enc.filter())).args(&enc.args).args(["-flush_packets", "1", "-movflags", mp4_flags()]).arg(out);
                return c;
            }
            let enc = if failed { &plain } else { &enc };
            c.args(&enc.before).args(["-f", "gdigrab", "-draw_mouse", "1", "-framerate", &fps.to_string()])
                .args(["-offset_x", &x.to_string(), "-offset_y", &y.to_string(), "-video_size", &format!("{w}x{h}")])
                .args(["-i", "desktop"])
                .args(["-vf", &enc.filter()])
                .args(&enc.args)
                .args(["-flush_packets", "1", "-movflags", mp4_flags()])
                .arg(out);
            c
        };
        plans.push(Plan { source: Source::Screen, make: Box::new(make) });
        let stop = Arc::new(AtomicBool::new(false));
        let cpath = dir.join("cursor.json");
        cursor = Some((stop.clone(), cursor_logger(cpath.clone(), stop, (x as f32, y as f32), pace.clone()), pace.t0, cpath));
    }
    if let Some(src) = settings.mic.clone() {
        plans.push(Plan { source: Source::Microphone, make: Box::new(move |out, _| audio_cmd("mic", &src, out)) });
    }
    if settings.system_audio {
        let dev = settings.system_device.clone().unwrap_or_else(|| "default".into());
        plans.push(Plan { source: Source::System, make: Box::new(move |out, _| audio_cmd("system", &dev, out)) });
    }
    if let Some(dev) = settings.webcam.clone() {
        let make = move |out: &Path, _: bool| {
            let mut c = ff();
            c.args(["-f", "dshow", "-rtbufsize", "256M", "-i"]).arg(format!("video={dev}")).args(CAMERA_ENCODER).args(["-flush_packets", "1", "-movflags", mp4_flags()]).arg(out);
            c
        };
        plans.push(Plan { source: Source::Camera, make: Box::new(make) });
    }
    match begin(settings, dir, vec![], plans, vec![], pace) {
        Ok(mut rec) => {
            rec.cursor = cursor;
            Ok(rec)
        }
        Err(e) => {
            if let Some((stop, ..)) = cursor {
                stop.store(true, Ordering::Relaxed);
            }
            Err(e)
        }
    }
}

// ------------------------------------------------------------ global toggle

/// `camtux --toggle-record` and friends: a message file dropped in a
/// per-user folder that the running CamTux watches. Whether one is running
/// is told by the lock it holds on `listener.lock`.
fn ipc_dir() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(d) = IPC_OVERRIDE.with(|o| o.borrow().clone()) {
        std::fs::create_dir_all(&d).ok()?;
        return Some(d);
    }
    let d = dirs::data_local_dir()?.join("CamTux").join("ipc");
    std::fs::create_dir_all(&d).ok()?;
    Some(d)
}

#[cfg(test)]
thread_local! {
    /// Tests: a private message folder for this thread (an App built by
    /// another test holds the real one).
    static IPC_OVERRIDE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Send a command to a running CamTux.
pub fn ipc_send(cmd: &str) -> bool {
    let Some(dir) = ipc_dir() else { return false };
    let Ok(lock) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("listener.lock")) else { return false };
    if lock.try_lock().is_ok() {
        return false; // nobody holds it: CamTux isn't running
    }
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let tmp = dir.join(format!("{stamp}.part"));
    std::fs::write(&tmp, cmd).is_ok() && std::fs::rename(&tmp, dir.join(format!("{stamp}.msg"))).is_ok()
}

/// Watch for commands; each one is forwarded on the channel.
pub fn ipc_listen(on_msg: impl Fn() + Send + 'static) -> Receiver<String> {
    let (tx, rx) = channel();
    let Some(dir) = ipc_dir() else { return rx };
    let Ok(lock) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("listener.lock")) else { return rx };
    if lock.try_lock().is_err() {
        return rx; // another CamTux has the shortcut
    }
    std::thread::spawn(move || {
        let _held = lock;
        loop {
            if let Ok(rd) = std::fs::read_dir(&dir) {
                let mut msgs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "msg")).collect();
                msgs.sort();
                for p in msgs {
                    let msg = std::fs::read_to_string(&p).unwrap_or_default().trim().chars().take(1 << 20).collect::<String>();
                    let _ = std::fs::remove_file(&p);
                    if msg.is_empty() {
                        continue;
                    }
                    if tx.send(msg).is_err() {
                        return;
                    }
                    on_msg();
                }
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    });
    rx
}

/// What is on the screens now in this part of the desktop (RGBA), taken by
/// Windows itself.
pub(super) fn picture((x, y, w, h): (i32, i32, u32, u32)) -> Option<Vec<u8>> {
    use windows_sys::Win32::Graphics::Gdi::*;
    let mut px = vec![0u8; w as usize * h as usize * 4];
    // SAFETY: everything that is asked for is given back below; `px` is as
    // large as the picture that is described.
    let ok = unsafe {
        let screen = GetDC(std::ptr::null_mut());
        let mem = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, w as i32, h as i32);
        let old = SelectObject(mem, bmp as _);
        let took = BitBlt(mem, 0, 0, w as i32, h as i32, screen, x, y, SRCCOPY | CAPTUREBLT) != 0;
        SelectObject(mem, old);
        let mut info: BITMAPINFO = std::mem::zeroed();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            // (from the top down)
            biHeight: -(h as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let rows = GetDIBits(mem, bmp, 0, h, px.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS);
        DeleteObject(bmp as _);
        DeleteDC(mem);
        ReleaseDC(std::ptr::null_mut(), screen);
        took && rows == h as i32
    };
    for p in px.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
        p[3] = 255;
    }
    ok.then_some(px)
}

#[cfg(test)]
mod tests {
    #[test]
    fn dshow_cameras_are_parsed() {
        let s = r#"[dshow @ 0000020c] "Integrated Camera" (video)
[dshow @ 0000020c]   Alternative name "@device_pnp_\\?\usb#vid_04f2"
[dshow @ 0000020c] "OBS Virtual Camera" (video)
[dshow @ 0000020c] "Microphone (Realtek(R) Audio)" (audio)"#;
        let v = super::parse_dshow_cameras(s);
        assert_eq!(v.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), vec!["Integrated Camera", "OBS Virtual Camera"]);
    }

    #[test]
    fn areas_stay_on_the_desktop_with_even_sizes() {
        // two monitors, the left one at negative x
        let desk = (-1920, 0, 3840, 1080);
        assert_eq!(super::capture_area(desk, None), desk);
        assert_eq!(super::capture_area(desk, Some((100, 50, 801, 601))), (100, 50, 800, 600));
        assert_eq!(super::capture_area(desk, Some((5000, 5000, 400, 400))), (1904, 1064, 16, 16));
    }

    #[test]
    fn an_area_is_looked_for_on_one_screen() {
        // a 4K screen, a Full HD one to its right on another card
        let all = [(0, (0, 0, 3840, 2160)), (1, (3840, 0, 1920, 1080))].map(|(card, at)| super::Output { card, screen: 0, at, maker: 0x8086 });
        let of = |a| super::quick(&all, a).map(|q| (q.on.card, q.on.screen, q.part));
        assert_eq!(of((0, 0, 3840, 2160)), Some((0, 0, (0, 0, 3840, 2160))));
        assert_eq!(of((4000, 100, 800, 600)), Some((1, 0, (160, 100, 800, 600))));
        // across both, or the whole desktop
        assert_eq!(of((3000, 0, 1920, 1080)), None);
        assert_eq!(of((0, 0, 5760, 2160)), None);
        // what Windows says of this computer agrees with what we know of it
        let screens = crate::system::screens();
        let o = super::outputs();
        eprintln!("SCREENS {screens:?} OUTPUTS {o:?}");
        assert!(o.iter().all(|o| screens.iter().any(|s| (s.area.0, s.area.1, s.area.2 as i32, s.area.3 as i32) == o.at)));
        // ffmpeg knows all of these options (it may still have no card for it)
        let q = super::Quick { on: super::Output { card: 0, screen: 0, at: (0, 0, 1024, 768), maker: 0 }, part: (0, 0, 640, 480) };
        let mut c = crate::media::ffmpeg();
        c.args(q.input(60, super::SIMPLE, "null")).args(["-frames:v", "3", "-f", "null", "-"]);
        let o = c.output().unwrap();
        let said = String::from_utf8_lossy(&o.stderr).to_string();
        eprintln!("DUPLICATION works: {}; {said}", q.works());
        assert_eq!(q.works(), o.status.success(), "{said}");
        // no more is tried out than has to be, and nothing without a card
        assert_eq!(q.way(60, false).is_some(), q.works());
        let large = super::Quick { on: super::Output { at: (0, 0, 3840, 2160), maker: 0x8086, ..q.on }, part: (0, 0, 3840, 2160) };
        assert_eq!(large.way(60, false).is_some(), q.works());
        // every way that Intel has, each side by side, then fetched, then the
        // simple ones
        let ways = large.ways(60);
        assert_eq!(ways.iter().map(|w| (w.stays, w.side_by_side)).collect::<Vec<_>>(), [(Some(0), true), (Some(1), true), (Some(2), true), (None, true), (Some(1), false), (None, false)]);
        let i = |w: super::Way| large.input(60, w, &large.encoder(w, 60).filter()).join(" ");
        assert!(i(ways[0]).contains("framerate=120:") && i(ways[0]).contains("[s0]hwmap=derive_device=qsv,format=qsv,vpp_qsv=format=nv12:") && !i(ways[0]).contains("hwdownload"), "{}", i(ways[0]));
        assert!(i(ways[3]).contains("[s0]hwdownload,format=bgra[s1]") && i(ways[3]).contains("[s1]scale="), "{}", i(ways[3]));
        assert!(i(super::SIMPLE).contains("framerate=60:") && i(super::SIMPLE).contains("hwdownload,format=bgra,scale="), "{}", i(super::SIMPLE));
    }

    /// The toggle shortcut reaches a running CamTux, and says when none runs.
    #[test]
    fn toggle_messages_arrive() {
        let dir = std::env::temp_dir().join(format!("camtux-ipc-{}", std::process::id()));
        super::IPC_OVERRIDE.with(|o| *o.borrow_mut() = Some(dir));
        // nobody listening yet
        assert!(!super::ipc_send("toggle"));
        let rx = super::ipc_listen(|| {});
        assert!(super::ipc_send("toggle"));
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap(), "toggle");
    }

    /// Records two seconds of the desktop and the default output's sound
    /// (CAMTUX_REC_TEST=1; the helper is the test binary itself, so only the
    /// screen and a direct helper run are checked).
    #[test]
    fn record_screen_and_capture_helper() {
        if std::env::var_os("CAMTUX_REC_TEST").is_none() {
            return;
        }
        // the helper, run in-process: loopback of the default output for 1.5 s
        let wav = std::env::temp_dir().join(format!("camtux-loop-{}.wav", std::process::id()));
        let w2 = wav.clone();
        let h = std::thread::spawn(move || crate::sound_card::capture("system", "default", &w2));
        std::thread::sleep(std::time::Duration::from_millis(1500));
        // (it stops when stdin ends; in a test stdin is closed or empty)
        match h.join().unwrap() {
            // (nothing at all, when it was told to stop before the first sound)
            Ok(()) => match crate::media::probe(&wav, 1) {
                Ok(m) => eprintln!("loopback wav: {} s", m.duration),
                Err(e) => eprintln!("loopback: {} bytes, {e:#}", std::fs::metadata(&wav).unwrap().len()),
            },
            Err(e) => eprintln!("no audio device on this machine: {e:#}"),
        }
        let s = super::RecordSettings { mic: None, system_audio: false, countdown: 0, out_root: std::env::temp_dir().join("camtux-rec"), ..Default::default() };
        let r = crate::record::start(&s).expect("start");
        std::thread::sleep(std::time::Duration::from_secs(3));
        let t0 = std::time::Instant::now();
        let f = r.stop();
        eprintln!("PERF stop took {:.0} ms", t0.elapsed().as_secs_f64() * 1000.0);
        let screen = f.file(super::super::Source::Screen).expect("screen file");
        let m = crate::media::probe(&screen, 1).unwrap();
        eprintln!("screen: {} s {}x{}", m.duration, m.width, m.height);
        assert!(m.duration > 2.0);
        let log = crate::media::load_cursor_log(&f.dir.join("cursor.json"));
        eprintln!("cursor samples: {}", log.samples.len());
        assert!(!log.samples.is_empty());
    }
}
