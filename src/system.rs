//! What CamTux asks of the system around it: a shortcut that works in every
//! program, screens, free disk space, staying awake, and helper programs that
//! never outlive it.

use std::path::Path;
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(not(target_os = "macos"))]
use std::sync::mpsc::Sender;
use std::sync::mpsc::{Receiver, channel};
#[cfg(target_os = "linux")]
use std::sync::Mutex;
#[cfg(not(target_os = "macos"))]
use std::sync::OnceLock;

/// The date and time here, as in "2026-12-22_14-05-31".
pub fn stamp() -> String {
    let [y, mo, d, h, mi, s] = local_time();
    format!("{y:04}-{mo:02}-{d:02}_{h:02}-{mi:02}-{s:02}")
}

#[cfg(not(windows))]
fn local_time() -> [i32; 6] {
    // SAFETY: `tm` is plain data that localtime_r fills in.
    unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        [tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec]
    }
}

#[cfg(windows)]
fn local_time() -> [i32; 6] {
    // SAFETY: plain data that GetLocalTime fills in.
    unsafe {
        let mut t = std::mem::zeroed();
        windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t);
        [t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond].map(|v| v as i32)
    }
}

/// Bytes that can still be written where `p` is (None: no idea).
pub fn free_space(p: &Path) -> Option<u64> {
    // (the folder may still have to be made)
    let p = p.ancestors().find(|p| p.exists())?;
    #[cfg(not(windows))]
    {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(p.as_os_str().as_bytes()).ok()?;
        // SAFETY: a valid C string and a struct of our own to fill in.
        unsafe {
            let mut s: libc::statvfs = std::mem::zeroed();
            #[allow(clippy::unnecessary_cast)]
            (libc::statvfs(c.as_ptr(), &mut s) == 0).then(|| s.f_bavail as u64 * s.f_frsize as u64)
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let w: Vec<u16> = p.as_os_str().encode_wide().chain([0]).collect();
        let mut free = 0u64;
        // SAFETY: a null-terminated path and a number of our own to fill in.
        let ok = unsafe { windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(w.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
        (ok != 0).then_some(free)
    }
}

// ---------------------------------------------------------------- staying awake

/// While this exists, the computer doesn't sleep and its screen stays on.
pub struct Awake {
    #[cfg(target_os = "linux")]
    helper: Option<Child>,
    #[cfg(windows)]
    _stop: Sender<()>,
    #[cfg(target_os = "macos")]
    _busy: Option<crate::mac::Busy>,
}

impl Awake {
    pub fn new(why: &str) -> Self {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Power::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
            let _ = why;
            let (tx, rx) = channel::<()>();
            // (it holds for the thread that asks, for as long as that runs)
            std::thread::spawn(move || {
                // SAFETY: only sets flags for this thread.
                unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED) };
                let _ = rx.recv();
                // SAFETY: as above.
                unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
            });
            Awake { _stop: tx }
        }
        #[cfg(target_os = "macos")]
        {
            Awake { _busy: crate::mac::Busy::new(why) }
        }
        #[cfg(target_os = "linux")]
        {
            // systemd's own tool, on every desktop; it ends with its input
            let helper = crate::proc::on_path("systemd-inhibit")
                .then(|| {
                    crate::proc::command("systemd-inhibit")
                        .args(["--what=idle:sleep:handle-lid-switch", "--who=CamTux", "--mode=block"])
                        .arg(format!("--why={why}"))
                        .arg("cat")
                        .stdin(std::process::Stdio::piped())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn()
                        .ok()
                })
                .flatten();
            Awake { helper }
        }
    }
}

#[cfg(target_os = "linux")]
impl Drop for Awake {
    fn drop(&mut self) {
        if let Some(mut c) = self.helper.take() {
            drop(c.stdin.take());
            std::thread::spawn(move || c.wait());
        }
    }
}

// ---------------------------------------------------------------- helpers

/// Start a recorder that ends when CamTux does, even if CamTux crashes: one
/// that is left behind would fill the disk.
pub fn spawn_tied(c: Command) -> std::io::Result<Child> {
    spawn_with(c, true)
}

/// The same for a helper that has nothing to finish: a decoder, an encoder.
/// (With an endless filter ffmpeg 8.1 doesn't stop when nobody reads its
/// pictures any more, nor when it is asked to end.)
pub fn spawn_helper(c: Command) -> std::io::Result<Child> {
    spawn_with(c, false)
}

/// Run a helper to its end, and take what it says. It goes with CamTux too.
pub fn run(mut c: Command) -> std::io::Result<std::process::Output> {
    use std::process::Stdio;
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    spawn_helper(c)?.wait_with_output()
}

/// This thread has time: what the user does with the computer goes first.
pub fn be_gentle() {
    #[cfg(target_os = "linux")]
    // SAFETY: a plain system call; 0 is the calling thread.
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, 5);
    }
    #[cfg(target_os = "macos")]
    // SAFETY: about the calling thread only.
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0);
    }
    #[cfg(windows)]
    // SAFETY: a handle that stands for the calling thread.
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}

/// `gently`: it may finish its file when CamTux is gone.
#[cfg_attr(not(target_os = "linux"), allow(unused_variables))]
fn spawn_with(mut c: Command, gently: bool) -> std::io::Result<Child> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        type Ask = (Command, Sender<std::io::Result<Child>>);
        static KEEPER: OnceLock<Mutex<Sender<Ask>>> = OnceLock::new();
        // SAFETY: only an async-signal-safe call between fork and exec.
        unsafe {
            let signal = if gently { libc::SIGINT } else { libc::SIGKILL };
            c.pre_exec(move || {
                libc::prctl(libc::PR_SET_PDEATHSIG, signal);
                Ok(())
            });
        }
        // Linux ties them to the *thread* that starts them: one that stays
        let keeper = KEEPER.get_or_init(|| {
            let (tx, rx) = channel::<Ask>();
            std::thread::spawn(move || {
                for (mut c, back) in rx {
                    let _ = back.send(c.spawn());
                }
            });
            Mutex::new(tx)
        });
        let (tx, rx) = channel();
        keeper.lock().unwrap_or_else(|e| e.into_inner()).send((c, tx)).map_err(std::io::Error::other)?;
        rx.recv().map_err(std::io::Error::other)?
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::*;
        // a job that ends everything in it when its last handle goes, which
        // is when this process does
        static JOB: OnceLock<usize> = OnceLock::new();
        let job = *JOB.get_or_init(|| {
            // SAFETY: a job of our own; the struct is plain data.
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                let mut i: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                i.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(job, JobObjectExtendedLimitInformation, &i as *const _ as *const _, size_of_val(&i) as u32);
                job as usize
            }
        });
        let child = c.spawn()?;
        // SAFETY: both handles are open.
        unsafe { AssignProcessToJobObject(job as _, child.as_raw_handle() as _) };
        Ok(child)
    }
    #[cfg(target_os = "macos")]
    {
        // macOS has nothing for this: a small script waits until CamTux is
        // gone, and ends the helpers it left behind (recorders first get a
        // moment to finish)
        static KEEPER: std::sync::OnceLock<Option<Child>> = std::sync::OnceLock::new();
        KEEPER.get_or_init(|| {
            let script = "trap '' INT TERM HUP; read x; pkill -KILL -P 1 -g $1 -x 'ffprobe|curl|tar|whisper.*|[Pp]ython.*'; for p in $(pgrep -P 1 -g $1 -x ffmpeg); do case $(ps -o args= -p $p) in *avfoundation*) kill -INT $p;; *) kill -KILL $p;; esac; done; for i in 1 2 3 4 5; do sleep 1; pgrep -P 1 -g $1 -x ffmpeg >/dev/null || exit; done; pkill -KILL -P 1 -g $1 -x ffmpeg";
            // SAFETY: a plain query.
            let group = unsafe { libc::getpgrp() }.to_string();
            let null = std::process::Stdio::null;
            crate::proc::command("/bin/sh").args(["-c", script, "camtux-keeper", &group]).stdin(std::process::Stdio::piped()).stdout(null()).stderr(null()).spawn().ok()
        });
        c.spawn()
    }
}

// ---------------------------------------------------------------- screens

/// A screen: what to call it, and where it is on the whole desktop.
#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    pub name: String,
    pub area: (i32, i32, u32, u32),
    pub primary: bool,
}

fn screen_name(n: usize, w: u32, h: u32, primary: bool) -> String {
    format!("Screen {n} ({w} × {h}{})", if primary { ", main" } else { "" })
}

#[cfg(target_os = "linux")]
pub fn screens() -> Vec<Screen> {
    use x11rb::connection::Connection;
    use x11rb::protocol::randr::ConnectionExt;
    let Ok((conn, screen)) = x11rb::connect(None) else { return vec![] };
    let root = conn.setup().roots[screen].root;
    let Ok(Ok(r)) = conn.randr_get_monitors(root, true).map(|c| c.reply()) else { return vec![] };
    r.monitors
        .iter()
        .filter(|m| m.width >= 16 && m.height >= 16)
        .enumerate()
        .map(|(i, m)| Screen { name: screen_name(i + 1, m.width as u32, m.height as u32, m.primary), area: (m.x as i32, m.y as i32, m.width as u32, m.height as u32), primary: m.primary })
        .collect()
}

#[cfg(windows)]
pub fn screens() -> Vec<Screen> {
    use windows_sys::Win32::Foundation::{LPARAM, RECT};
    use windows_sys::Win32::Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO};
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> i32 {
        // SAFETY: `out` is the list given below, for the length of the call.
        unsafe {
            let mut i: MONITORINFO = std::mem::zeroed();
            i.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(m, &mut i) != 0 {
                (*(out as *mut Vec<(RECT, bool)>)).push((i.rcMonitor, i.dwFlags & 1 != 0));
            }
        }
        1
    }
    let mut v: Vec<(RECT, bool)> = vec![];
    // SAFETY: the callback only runs during this call.
    unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each), &mut v as *mut _ as LPARAM) };
    v.sort_by_key(|(r, p)| (!p, r.left, r.top));
    v.into_iter()
        .enumerate()
        .map(|(i, (r, primary))| {
            let (w, h) = ((r.right - r.left).max(0) as u32, (r.bottom - r.top).max(0) as u32);
            Screen { name: screen_name(i + 1, w, h, primary), area: (r.left, r.top, w, h), primary }
        })
        .collect()
}

#[cfg(target_os = "macos")]
pub fn screens() -> Vec<Screen> {
    let all = crate::mac::screens();
    all.into_iter()
        .enumerate()
        .map(|(i, (x, y, w, h, primary))| {
            let k = crate::mac::screen_scale(i);
            Screen { name: screen_name(i + 1, (w as f64 * k) as u32, (h as f64 * k) as u32, primary), area: (x, y, w, h), primary }
        })
        .collect()
}

/// Where the pointer is on the desktop (in points).
#[cfg(target_os = "macos")]
pub fn pointer() -> Option<(i32, i32)> {
    crate::mac::pointer().map(|(x, y)| (x as i32, y as i32))
}

/// Where the pointer is on the desktop, in pixels. (While files are dragged
/// over a window the window isn't told.)
#[cfg(windows)]
pub fn pointer() -> Option<(i32, i32)> {
    let mut p = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
    // SAFETY: fills in the point given.
    (unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut p) } != 0).then_some((p.x, p.y))
}

#[cfg(target_os = "linux")]
pub fn pointer() -> Option<(i32, i32)> {
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::ConnectionExt;
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        return None; // (Wayland tells)
    }
    static X: OnceLock<Option<(x11rb::rust_connection::RustConnection, u32)>> = OnceLock::new();
    let (conn, root) = X
        .get_or_init(|| {
            let (conn, screen) = x11rb::connect(None).ok()?;
            let root = conn.setup().roots[screen].root;
            Some((conn, root))
        })
        .as_ref()?;
    let p = conn.query_pointer(*root).ok()?.reply().ok()?;
    Some((p.root_x as i32, p.root_y as i32))
}

/// Let another CamTux come to the front (Windows only allows that to the
/// program the user is busy with, which hands it on here).
pub fn let_others_forward() {
    #[cfg(windows)]
    // SAFETY: a plain system call.
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(u32::MAX);
    }
}

// ---------------------------------------------------------------- shortcut

/// What the shortcut is called.
pub const HOTKEY: &str = if cfg!(target_os = "macos") { "Shift+Cmd+2" } else { "Ctrl+Shift+F9" };
/// The one that pauses a recording and goes on with it.
pub const PAUSE_KEY: &str = if cfg!(target_os = "macos") { "Option+Cmd+2" } else { "Ctrl+Shift+F10" };
static HOTKEY_WORKS: AtomicBool = AtomicBool::new(false);
static PAUSE_WORKS: AtomicBool = AtomicBool::new(false);

/// What a shortcut that works in every program asks for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hot {
    /// Start or stop a recording.
    Record,
    Pause,
}

/// Does the shortcut work here? (Not on Wayland, or when another program has
/// it already.)
pub fn hotkey_works() -> bool {
    HOTKEY_WORKS.load(Ordering::Relaxed)
}

pub fn pause_key_works() -> bool {
    PAUSE_WORKS.load(Ordering::Relaxed)
}

/// Tell each time one of the shortcuts for recording is pressed, in whatever
/// program.
pub fn hotkey(pressed: impl Fn() + Send + Sync + 'static) -> Receiver<Hot> {
    let (tx, rx) = channel();
    #[cfg(target_os = "macos")]
    {
        // (here the window's own thread hears it)
        let (ok, pause) = crate::mac::hotkey(Box::new(move |h| {
            let _ = tx.send(h);
            pressed();
        }));
        HOTKEY_WORKS.store(ok, Ordering::Relaxed);
        PAUSE_WORKS.store(pause, Ordering::Relaxed);
    }
    #[cfg(not(target_os = "macos"))]
    std::thread::spawn(move || {
        let _ = hotkey_loop(tx, pressed);
        HOTKEY_WORKS.store(false, Ordering::Relaxed);
        PAUSE_WORKS.store(false, Ordering::Relaxed);
    });
    rx
}

/// Which Windows: its version, and the build that tells them apart.
#[cfg(windows)]
pub fn windows_version() -> (u32, u32) {
    use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;
    // (the usual question gets an old answer from Windows)
    #[link(name = "ntdll")]
    unsafe extern "system" {
        fn RtlGetVersion(info: *mut OSVERSIONINFOW) -> i32;
    }
    // SAFETY: plain data, with its size filled in as documented.
    let v = unsafe {
        let mut v: OSVERSIONINFOW = std::mem::zeroed();
        v.dwOSVersionInfoSize = size_of::<OSVERSIONINFOW>() as u32;
        RtlGetVersion(&mut v);
        v
    };
    (v.dwMajorVersion, v.dwBuildNumber)
}

/// Is there a program with this number? (Then it may be a CamTux that is
/// writing something.)
#[cfg(unix)]
pub fn is_there(pid: u32) -> bool {
    let Ok(pid) = i32::try_from(pid) else { return false };
    // SAFETY: signal 0 only asks whether it is there.
    pid > 0 && (unsafe { libc::kill(pid, 0) } == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM))
}

#[cfg(windows)]
pub fn is_there(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, GetLastError};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    // SAFETY: documented calls; the handle is only used while it is open.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return GetLastError() == ERROR_ACCESS_DENIED;
        }
        let mut code = 0;
        let runs = GetExitCodeProcess(h, &mut code) == 0 || code == 259;
        CloseHandle(h);
        runs
    }
}

/// Tells a new press from a key that is held: that comes again and again,
/// each time as if it had been let go for no time at all.
#[cfg(target_os = "linux")]
#[derive(Default)]
struct Held {
    key: Option<u8>,
    /// Let go, at that moment (in milliseconds; it starts anew after 49 days).
    up: Option<u32>,
    last: u32,
}

#[cfg(target_os = "linux")]
impl Held {
    fn up(&mut self, key: u8, at: u32) {
        if self.key == Some(key) {
            (self.up, self.last) = (Some(at), at);
        }
    }
    /// Is this a new press?
    fn down(&mut self, key: u8, at: u32) -> bool {
        // (should a release ever get lost: a held key repeats much sooner)
        let again = self.key == Some(key) && self.up.is_none_or(|u| at.wrapping_sub(u) < 20) && at.wrapping_sub(self.last) < 2000;
        (self.key, self.up, self.last) = (Some(key), None, at);
        !again
    }
}

#[cfg(target_os = "linux")]
fn hotkey_loop(tx: Sender<Hot>, pressed: impl Fn()) -> Option<()> {
    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{ConnectionExt, GrabMode, ModMask};
    if crate::record::is_wayland() {
        return None;
    }
    let (conn, screen) = x11rb::connect(None).ok()?;
    let root = conn.setup().roots[screen].root;
    let (lo, hi) = (conn.setup().min_keycode, conn.setup().max_keycode);
    const F9: u32 = 0xffc6;
    const F10: u32 = 0xffc7;
    let map = conn.get_keyboard_mapping(lo, hi - lo + 1).ok()?.reply().ok()?;
    let per = map.keysyms_per_keycode as usize;
    let code = |sym: u32| Some(lo + map.keysyms.chunks(per.max(1)).position(|k| k.contains(&sym))? as u8);
    let want = ModMask::CONTROL | ModMask::SHIFT;
    // (Caps Lock and Num Lock count as held keys here)
    let grab = |code: u8| {
        for extra in [ModMask::default(), ModMask::LOCK, ModMask::M2, ModMask::LOCK | ModMask::M2] {
            conn.grab_key(true, root, want | extra, code, GrabMode::ASYNC, GrabMode::ASYNC).ok()?.check().ok()?;
        }
        Some(code)
    };
    let record = grab(code(F9)?)?;
    let pause = code(F10).and_then(grab);
    conn.flush().ok()?;
    HOTKEY_WORKS.store(true, Ordering::Relaxed);
    PAUSE_WORKS.store(pause.is_some(), Ordering::Relaxed);
    let mut held = Held::default();
    loop {
        let e = conn.wait_for_event().ok()?;
        if let Event::KeyRelease(e) = &e {
            held.up(e.detail, e.time);
        }
        if let Event::KeyPress(e) = e {
            if !held.down(e.detail, e.time) {
                continue;
            }
            let what = if e.detail == record { Hot::Record } else if Some(e.detail) == pause { Hot::Pause } else { continue };
            tx.send(what).ok()?;
            pressed();
        }
    }
}

#[cfg(windows)]
fn hotkey_loop(tx: Sender<Hot>, pressed: impl Fn()) -> Option<()> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, VK_F9, VK_F10};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY};
    // SAFETY: registered for this thread, which reads its own messages.
    unsafe {
        if RegisterHotKey(std::ptr::null_mut(), 1, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, VK_F9 as u32) == 0 {
            return None;
        }
        HOTKEY_WORKS.store(true, Ordering::Relaxed);
        PAUSE_WORKS.store(RegisterHotKey(std::ptr::null_mut(), 2, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, VK_F10 as u32) != 0, Ordering::Relaxed);
        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, std::ptr::null_mut(), 0, 0) > 0 {
            if m.message == WM_HOTKEY {
                tx.send(if m.wParam == 2 { Hot::Pause } else { Hot::Record }).ok()?;
                pressed();
            }
        }
    }
    None
}

/// A shortcut as it is written on this system: "Ctrl+Shift+S" is "⇧⌘S" on a
/// Mac.
pub fn keys(s: &str) -> String {
    #[cfg(target_os = "macos")]
    return mac_keys(s);
    #[cfg(not(target_os = "macos"))]
    s.to_string()
}

#[cfg(any(test, target_os = "macos"))]
fn mac_keys(s: &str) -> String {
    if s == "Del" {
        return "⌫".into();
    }
    s.replace("Ctrl+Y", "⇧⌘Z").replace("Ctrl+Shift+", "⇧⌘").replace("Shift+Cmd+", "⇧⌘").replace("Ctrl+", "⌘").replace("Shift+Space", "⇧Space").replace("Shift+Del", "⇧⌫").replace("(Del)", "(⌫)")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_on_a_mac() {
        for (a, b) in [("Ctrl+Z", "⌘Z"), ("Ctrl+Shift+S", "⇧⌘S"), ("Shift+Cmd+2", "⇧⌘2"), ("Undo (Ctrl+Z)", "Undo (⌘Z)"), ("Shift+Del", "⇧⌫"), ("Delete (Del)", "Delete (⌫)"), ("S", "S"), ("Del", "⌫"), ("Redo (Ctrl+Y)", "Redo (⇧⌘Z)")] {
            assert_eq!(mac_keys(a), b);
        }
    }

    #[test]
    fn programs_are_there_or_not() {
        assert!(is_there(std::process::id()));
        let mut c = Command::new(std::env::current_exe().unwrap());
        let mut c = c.arg("--list").stdout(std::process::Stdio::null()).spawn().unwrap();
        c.wait().unwrap();
        let gone = c.id();
        drop(c);
        assert!(!is_there(gone) && !is_there(u32::MAX - 3));
    }

    #[test]
    #[cfg(target_os = "linux")]
    fn a_held_key_is_one_press() {
        let mut h = Held::default();
        assert!(h.down(75, 1000));
        // held: up and down again at the same moment, or only down
        for t in [1500, 1533, 1566] {
            h.up(75, t);
            assert!(!h.down(75, t));
        }
        assert!(!h.down(75, 1600));
        // let go and pressed once more, quickly; another key; after 49 days
        h.up(75, 1700);
        assert!(h.down(75, 1790) && h.down(76, 1800));
        h.up(76, u32::MAX - 5);
        assert!(!h.down(76, 3));
        h.up(76, u32::MAX - 5);
        assert!(h.down(76, 300));
        assert!(!h.down(76, 900) && h.down(76, 5000));
    }

    #[test]
    fn stamps_and_space() {
        let s = stamp();
        assert!(s.len() == 19 && s.starts_with("20"), "{s}");
        assert!(free_space(&std::env::temp_dir().join("not/there/yet")).unwrap() > 1 << 20);
    }

    /// Helpers work as usual, and are waited for as usual.
    #[test]
    fn tied_helpers_run() {
        let mut c = crate::media::ffmpeg();
        c.args(["-f", "lavfi", "-i", "sine=d=1", "-f", "null", "-"]);
        assert!(spawn_tied(c).unwrap().wait().unwrap().success());
    }

    /// A CamTux that is gone, however it went, leaves no decoder behind.
    /// (This test program plays its part, started again.)
    #[test]
    #[cfg(unix)]
    fn nothing_is_left_behind() {
        use std::io::{BufRead, Read};
        if std::env::var_os("CAMTUX_TEST_LEAVES").is_some() {
            // an endless decoder, of which somebody reads a little
            let mut c = crate::media::ffmpeg();
            c.args(["-nostdin", "-f", "lavfi", "-i", "testsrc=d=1:s=320x180:r=30", "-vf", &format!("{},format=rgba", crate::media::HOLD_LAST), "-f", "rawvideo", "-"]);
            c.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).stdin(std::process::Stdio::null());
            let mut child = spawn_helper(c).unwrap();
            let mut some = vec![0u8; 1 << 20];
            child.stdout.as_mut().unwrap().read_exact(&mut some).unwrap();
            println!("decoder={}", child.id());
            std::process::abort();
        }
        let out = Command::new(std::env::current_exe().unwrap()).args(["--exact", "system::tests::nothing_is_left_behind", "--nocapture"]).env("CAMTUX_TEST_LEAVES", "1").stderr(std::process::Stdio::null()).output().unwrap();
        let line = out.stdout.lines().map_while(Result::ok).find(|l| l.contains("decoder=")).expect("it started a decoder");
        let pid: i32 = line.split("decoder=").nth(1).unwrap().trim().parse().unwrap();
        let t = std::time::Instant::now();
        // SAFETY: signal 0 only asks whether it is there.
        while unsafe { libc::kill(pid, 0) } == 0 {
            assert!(t.elapsed().as_secs() < 12, "the decoder is still running");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}
