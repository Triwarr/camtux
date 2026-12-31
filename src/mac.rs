//! What CamTux asks of macOS: permissions, the pointer, the screens, a
//! shortcut that works in every program, files opened from the Finder, and
//! quitting without losing anything.

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{class, define_class, msg_send, sel};
use objc2_foundation::{NSObject, NSString};
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

// ---------------------------------------------------------------- CoreGraphics

#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CgRect {
    origin: Point,
    size: Point,
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
    fn CGGetActiveDisplayList(max: u32, ids: *mut u32, count: *mut u32) -> i32;
    fn CGMainDisplayID() -> u32;
    fn CGDisplayBounds(id: u32) -> CgRect;
    fn CGDisplayCopyDisplayMode(id: u32) -> *mut c_void;
    fn CGDisplayModeGetPixelWidth(mode: *mut c_void) -> usize;
    fn CGDisplayModeRelease(mode: *mut c_void);
    fn CGEventCreate(source: *const c_void) -> *mut c_void;
    fn CGEventGetLocation(event: *mut c_void) -> Point;
    fn CGEventSourceButtonState(state: i32, button: u32) -> bool;
    fn CGEventSourceCounterForEventType(state: i32, kind: u32) -> u32;
    fn CGEventSourceKeyState(state: i32, key: u16) -> bool;
    fn CGEventSourceFlagsState(state: i32) -> u64;
    fn CGWindowListCopyWindowInfo(option: u32, relative_to: u32) -> *mut AnyObject;
    #[cfg(test)]
    fn CGEventCreateKeyboardEvent(source: *const c_void, key: u16, down: bool) -> *mut c_void;
    #[cfg(test)]
    fn CGEventPost(tap: u32, event: *mut c_void);
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(x: *const c_void);
}

fn displays() -> Vec<u32> {
    let mut ids = [0u32; 32];
    let mut n = 0u32;
    // SAFETY: a list of ours, with its length.
    let ok = unsafe { CGGetActiveDisplayList(32, ids.as_mut_ptr(), &mut n) == 0 };
    if ok { ids[..n.min(32) as usize].to_vec() } else { vec![] }
}

/// (left, top, width, height in points, is it the main one), in the order in
/// which ffmpeg and `screencapture` count them.
pub fn screens() -> Vec<(i32, i32, u32, u32, bool)> {
    // SAFETY: plain queries.
    let main = unsafe { CGMainDisplayID() };
    displays()
        .into_iter()
        .map(|d| {
            // SAFETY: as above.
            let r = unsafe { CGDisplayBounds(d) };
            (r.origin.x as i32, r.origin.y as i32, r.size.x.max(0.0) as u32, r.size.y.max(0.0) as u32, d == main)
        })
        .collect()
}

/// Pixels per point of screen `n` (2 on a Retina display).
pub fn screen_scale(n: usize) -> f64 {
    let Some(d) = displays().get(n).copied() else { return 1.0 };
    // SAFETY: the mode is ours until it is released.
    unsafe {
        let mode = CGDisplayCopyDisplayMode(d);
        if mode.is_null() {
            return 1.0;
        }
        let px = CGDisplayModeGetPixelWidth(mode) as f64;
        CGDisplayModeRelease(mode);
        let k = px / CGDisplayBounds(d).size.x.max(1.0);
        if k.is_finite() && k >= 0.5 { k } else { 1.0 }
    }
}

/// A window: its number, its title, where it is in points, and whether it is
/// in the Dock or on another desktop.
pub type MacWindow = (u64, String, (i32, i32, u32, u32), bool);

/// What macOS says about windows (`shown`: those on the screen now, the one in
/// front first): the window, and whose it is.
fn window_list(shown: bool) -> Vec<(MacWindow, i32)> {
    // SAFETY: the list is ours to release (a CFArray of CFDictionaries, which
    // are an NSArray and NSDictionaries too); its keys have numbers and texts
    // as Apple documents them, and one that is missing gives null, to which
    // every message answers 0.
    unsafe {
        let Some(list) = Retained::from_raw(CGWindowListCopyWindowInfo(16 | shown as u32, 0)) else { return vec![] };
        let n: usize = msg_send![&*list, count];
        let get = |d: &AnyObject, key: &str| -> Option<Retained<AnyObject>> { msg_send![d, objectForKey: &*NSString::from_str(key)] };
        let number = |d: &AnyObject, key: &str| -> f64 { get(d, key).map_or(0.0, |v| msg_send![&*v, doubleValue]) };
        let text = |d: &AnyObject, key: &str| -> String {
            let Some(v) = get(d, key) else { return String::new() };
            let s: Option<Retained<NSString>> = msg_send![&*v, description];
            s.map(|s| s.to_string()).unwrap_or_default()
        };
        let one = |i: usize| {
            let d: Retained<AnyObject> = msg_send![&*list, objectAtIndex: i];
            // (0: ordinary windows; menus, the Dock and such are above them)
            if number(&d, "kCGWindowLayer") != 0.0 || number(&d, "kCGWindowAlpha") == 0.0 {
                return None;
            }
            let b = get(&d, "kCGWindowBounds")?;
            let area = (number(&b, "X") as i32, number(&b, "Y") as i32, number(&b, "Width").max(0.0) as u32, number(&b, "Height").max(0.0) as u32);
            let (app, name) = (text(&d, "kCGWindowOwnerName"), text(&d, "kCGWindowName"));
            let title = if name.is_empty() || name == app { app } else { format!("{app}: {name}") };
            Some(((number(&d, "kCGWindowNumber") as u64, title, area, !shown), number(&d, "kCGWindowOwnerPID") as i32))
        };
        (0..n).filter_map(one).collect()
    }
}

/// The windows of other programs, the one in front first.
pub fn windows() -> Vec<MacWindow> {
    let me = std::process::id() as i32;
    let mut v = window_list(true);
    let rest: Vec<_> = window_list(false).into_iter().filter(|w| v.iter().all(|x| x.0.0 != w.0.0)).collect();
    v.extend(rest);
    v.into_iter().filter(|w| w.1 != me).map(|w| w.0).collect()
}

/// Another window of the same program that lies over this one: its title.
pub fn lies_over(id: u64) -> Option<String> {
    let all = window_list(true);
    let me = all.iter().position(|w| w.0.0 == id)?;
    let (a, pid) = (all[me].0.2, all[me].1);
    // (a tenth of it: small panels belong to it)
    let along = |a: i32, al: u32, b: i32, bl: u32| ((a + al as i32).min(b + bl as i32) - a.max(b)).max(0) as i64;
    let meets = |b: (i32, i32, u32, u32)| along(a.0, a.2, b.0, b.2) * along(a.1, a.3, b.1, b.3) * 10 >= a.2 as i64 * a.3 as i64;
    all[..me].iter().find(|w| w.1 == pid && meets(w.0.2)).map(|w| w.0.1.clone())
}

/// Is a window of CamTux to be seen, other than the frame and the timer (which
/// are above the ordinary ones)?
pub fn own_window_shown() -> bool {
    window_list(true).iter().any(|w| w.1 == std::process::id() as i32)
}

/// The program that window belongs to comes to the front, with it.
pub fn raise_window(id: u64) {
    let Some(pid) = [true, false].into_iter().flat_map(window_list).find(|w| w.0.0 == id).map(|w| w.1) else { return };
    // SAFETY: documented calls; a program that has ended gives null.
    unsafe {
        let app: Option<Retained<AnyObject>> = msg_send![class!(NSRunningApplication), runningApplicationWithProcessIdentifier: pid];
        if let Some(app) = app {
            let _: bool = msg_send![&*app, activateWithOptions: 2usize];
        }
    }
}

/// Where the pointer is on the desktop, in points from the top left.
pub fn pointer() -> Option<(f64, f64)> {
    // SAFETY: the event is ours until it is released.
    unsafe {
        let e = CGEventCreate(std::ptr::null());
        if e.is_null() {
            return None;
        }
        let p = CGEventGetLocation(e);
        CFRelease(e);
        Some((p.x, p.y))
    }
}

/// Is that mouse button held (0: left, 1: right)?
pub fn button_down(b: u32) -> bool {
    // SAFETY: a plain query.
    unsafe { CGEventSourceButtonState(0, b) }
}

/// How often the left and the right button have been pressed so far.
pub fn clicks() -> (u32, u32) {
    // SAFETY: plain queries.
    unsafe { (CGEventSourceCounterForEventType(0, 1), CGEventSourceCounterForEventType(0, 3)) }
}

/// Is the key with this number held?
pub fn key_down(key: u16) -> bool {
    // SAFETY: a plain query.
    unsafe { CGEventSourceKeyState(0, key) }
}

/// Which of Shift, Control, Option and Command are held (as in CGEventFlags).
pub fn modifiers() -> u64 {
    // SAFETY: a plain query.
    unsafe { CGEventSourceFlagsState(0) }
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyUnicodeKeyLayoutData: *const c_void;
    fn TISCopyCurrentKeyboardLayoutInputSource() -> *const c_void;
    fn TISGetInputSourceProperty(source: *const c_void, key: *const c_void) -> *const c_void;
    fn LMGetKbdType() -> u8;
    fn UCKeyTranslate(layout: *const c_void, key: u16, action: u16, modifiers: u32, keyboard: u32, options: u32, dead: *mut u32, most: usize, len: *mut usize, s: *mut u16) -> i32;
    fn CFDataGetBytePtr(d: *const c_void) -> *const u8;
    fn CFDataGetLength(d: *const c_void) -> isize;
}

unsafe extern "C" {
    fn pthread_main_np() -> i32;
}

/// The keyboard layout that is on: its table (kept as u32, which it has to be
/// aligned to), and the kind of keyboard.
static LAYOUT: Mutex<Option<(Vec<u32>, u32)>> = Mutex::new(None);

/// Look which keyboard layout is on. Only the main thread may ask macOS that.
pub fn note_layout() -> bool {
    // SAFETY: called on the main thread only; what is copied is released, and
    // the table is read within its length.
    unsafe {
        if pthread_main_np() != 1 {
            return false;
        }
        let source = TISCopyCurrentKeyboardLayoutInputSource();
        if source.is_null() {
            return false;
        }
        let data = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
        let table = (!data.is_null()).then(|| {
            let n = CFDataGetLength(data).max(0) as usize;
            let mut v = vec![0u32; n.div_ceil(4)];
            std::ptr::copy_nonoverlapping(CFDataGetBytePtr(data), v.as_mut_ptr().cast::<u8>(), n);
            v
        });
        CFRelease(source);
        let found = table.as_ref().is_some_and(|t| !t.is_empty());
        if let Ok(mut l) = LAYOUT.lock() {
            *l = table.filter(|t| !t.is_empty()).map(|t| (t, LMGetKbdType() as u32));
        }
        found
    }
}

/// What the keys of an American keyboard type, by their numbers.
const AMERICAN: &str = "ASDFHGZXCV\u{a7}BQWERYT123465=97-80]OU[IP\u{0}LJ'K;\\,/NM.\u{0} `";

/// What a key types by itself, on the keyboard layout that was on when it was
/// looked at last.
pub fn letter_of(key: u16) -> Option<String> {
    let l = LAYOUT.lock().ok()?;
    let s = match &*l {
        Some((table, keyboard)) => {
            let (mut buf, mut n, mut dead) = ([0u16; 4], 0usize, 0u32);
            // SAFETY: the table is a whole one; the buffer's size is given.
            // (3: as it is printed on the key; 1: no waiting for an accent)
            let r = unsafe { UCKeyTranslate(table.as_ptr().cast(), key, 3, 0, *keyboard, 1, &mut dead, buf.len(), &mut n, buf.as_mut_ptr()) };
            if r != 0 {
                return None;
            }
            String::from_utf16_lossy(&buf[..n.min(4)])
        }
        None => AMERICAN.chars().nth(key as usize)?.to_string(),
    };
    let s = s.trim().to_uppercase();
    (!s.is_empty() && !s.chars().any(|c| c.is_control())).then_some(s)
}

#[test]
fn keys_have_letters() {
    let all = || (0..=50).filter_map(|k| Some((k, letter_of(k)?))).collect::<Vec<(u16, String)>>();
    let has = |v: &[(u16, String)], k: u16, l: &str| v.iter().any(|x| x.0 == k && x.1 == l);
    // without a layout: S, 1, comma and M are where they are in America
    if LAYOUT.lock().unwrap().is_none() {
        let v = all();
        assert!(has(&v, 1, "S") && has(&v, 18, "1") && has(&v, 43, ",") && has(&v, 46, "M") && has(&v, 50, "`") && has(&v, 40, "K") && has(&v, 31, "O"), "{v:?}");
    }
    // (tests run on the main thread only one at a time)
    if note_layout() {
        let v = all();
        eprintln!("KEYS {v:?}");
        // (on any layout the runners have)
        assert!(v.iter().any(|l| l.1 == "A") && v.len() > 40, "{v:?}");
    }
    if std::env::var_os("CAMTUX_REC_TEST").is_some() {
        // does this Mac show a key that is held? (F16: it does nothing)
        // SAFETY: the events are ours until they are released.
        unsafe {
            for down in [true, false] {
                let e = CGEventCreateKeyboardEvent(std::ptr::null(), 0x6A, down);
                if !e.is_null() {
                    CGEventPost(0, e);
                    CFRelease(e);
                }
                std::thread::sleep(std::time::Duration::from_millis(120));
                eprintln!("KEYS F16 {}: seen {}", if down { "down" } else { "up" }, key_down(0x6A));
            }
        }
    }
}

// ---------------------------------------------------------------- permissions

const BUNDLE_ID: &str = "com.triwarr.camtux";

/// Is this CamTux signed with a certificate (see packaging/macos/bundle.sh),
/// and not by nobody in particular?
fn has_certificate() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    crate::proc::command("codesign").arg("-dv").arg(exe).output().is_ok_and(|o| {
        let said = String::from_utf8_lossy(&o.stderr).to_string();
        o.status.success() && !said.contains("Signature=adhoc") && !said.contains("flags=0x2(adhoc)")
    })
}

/// May CamTux see the screen? The first time macOS asks the user; the answer
/// counts from the next start on.
pub fn may_see_screen() -> bool {
    // SAFETY: plain queries.
    if unsafe { CGPreflightScreenCaptureAccess() } {
        return true;
    }
    // the permission belongs to one exact program. After an update the list
    // in System Settings shows CamTux as allowed, but it isn't: the old entry
    // has to go before macOS asks again.
    static ASKED: AtomicBool = AtomicBool::new(false);
    if !ASKED.swap(true, Ordering::SeqCst) && bundled() {
        let note = crate::extras::config_dir().join("screen-permission");
        // (signed with a certificate it stays the same program: unless the
        // one before wasn't)
        let version = if has_certificate() { "certificate" } else { env!("CARGO_PKG_VERSION") };
        if std::fs::read_to_string(&note).is_ok_and(|v| v != version) {
            let _ = crate::proc::command("tccutil").args(["reset", "ScreenCapture", BUNDLE_ID]).output();
        }
        let _ = std::fs::write(note, version);
    }
    // SAFETY: shows the system's own question.
    unsafe { CGRequestScreenCaptureAccess() }
}

/// From macOS 15 on there is a second question ("… is requesting to bypass the
/// system private window picker"), when a program really looks at the screen,
/// and again every few weeks. It is asked for here, while the user still
/// chooses what to record, so that it doesn't end up in the recording.
pub fn ask_early() {
    static ASKED: AtomicBool = AtomicBool::new(false);
    // SAFETY: a plain query.
    if !version_is(15, 0) || !unsafe { CGPreflightScreenCaptureAccess() } || ASKED.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| {
        let mut c = crate::proc::command("ffmpeg");
        c.args(["-v", "quiet", "-f", "avfoundation", "-framerate", "30", "-i", "Capture screen 0:none", "-frames:v", "1", "-f", "null", "-"]);
        let _ = c.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
    });
}

/// Is CamTux's window in the Dock?
pub fn in_the_dock() -> bool {
    // SAFETY: called on the main thread; documented queries.
    unsafe {
        let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
        let windows: Retained<AnyObject> = msg_send![&*app, windows];
        let n: usize = msg_send![&*windows, count];
        (0..n).any(|i| {
            let w: Retained<AnyObject> = msg_send![&*windows, objectAtIndex: i];
            msg_send![&*w, isMiniaturized]
        })
    }
}

/// Bring CamTux in front of the other programs.
pub fn come_forward() {
    // SAFETY: called on the main thread; documented calls.
    unsafe {
        let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![&*app, activateIgnoringOtherApps: true];
    }
}

/// Is this the CamTux of an app bundle?
fn bundled() -> bool {
    app_bundle().is_some()
}

/// The CamTux.app this runs from.
pub fn app_bundle() -> Option<PathBuf> {
    crate::update::bundle_of(&std::env::current_exe().ok()?)
}

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {}
#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {}

#[derive(Clone, Copy, PartialEq)]
pub enum Ask {
    Microphone,
    Camera,
    /// What the Mac plays.
    Sound,
}

impl Ask {
    fn media(self) -> Option<Retained<NSString>> {
        match self {
            Ask::Microphone => Some(NSString::from_str("soun")),
            Ask::Camera => Some(NSString::from_str("vide")),
            Ask::Sound => None,
        }
    }

    /// What to say when it was refused.
    pub fn refused(self) -> &'static str {
        match self {
            Ask::Microphone => "The microphone can't be recorded: macOS keeps it from CamTux. Switch CamTux on in System Settings › Privacy & Security › Microphone.",
            Ask::Camera => "The camera can't be recorded: macOS keeps it from CamTux. Switch CamTux on in System Settings › Privacy & Security › Camera.",
            Ask::Sound => "System audio can't be recorded: macOS keeps it from CamTux. Switch CamTux on in System Settings › Privacy & Security › Screen & System Audio Recording.",
        }
    }
}

/// Open that page of System Settings; `text` is the message that mentions it.
pub fn open_settings(text: &str) {
    let page = if text.contains("› Microphone") { "Privacy_Microphone" } else if text.contains("› Camera") { "Privacy_Camera" } else { "Privacy_ScreenCapture" };
    let _ = crate::proc::command("open").arg(format!("x-apple.systempreferences:com.apple.preference.security?{page}")).spawn();
}

/// Does macOS still have to ask about it?
pub fn undecided(what: Ask) -> bool {
    let Some(kind) = what.media() else { return tcc::status() == Some(2) };
    // SAFETY: a documented query.
    let status: isize = unsafe { msg_send![class!(AVCaptureDevice), authorizationStatusForMediaType: &*kind] };
    status == 0
}

/// May CamTux use the microphone (the camera)? If that hasn't been settled,
/// macOS asks, and this waits for the answer.
pub fn may(what: Ask) -> bool {
    let (tx, rx) = channel::<bool>();
    let tx = Mutex::new(tx);
    let answer = RcBlock::new(move |ok: Bool| {
        if let Ok(tx) = tx.lock() {
            let _ = tx.send(ok.as_bool());
        }
    });
    let Some(kind) = what.media() else {
        return match tcc::status() {
            Some(1) => false,
            Some(2) if tcc::request(&answer) => rx.recv_timeout(Duration::from_secs(120)).unwrap_or(false),
            _ => true,
        };
    };
    // SAFETY: documented calls with arguments of the right types; the block
    // only sends on a channel.
    unsafe {
        let status: isize = msg_send![class!(AVCaptureDevice), authorizationStatusForMediaType: &*kind];
        match status {
            3 => return true,
            0 => {}
            _ => return false,
        }
        let _: () = msg_send![class!(AVCaptureDevice), requestAccessForMediaType: &*kind, completionHandler: &*answer];
        rx.recv_timeout(Duration::from_secs(120)).unwrap_or(false)
    }
}

/// The clock CoreAudio's times are from.
pub fn now() -> Duration {
    #[repr(C)]
    struct Base {
        numer: u32,
        denom: u32,
    }
    unsafe extern "C" {
        fn mach_absolute_time() -> u64;
        fn mach_timebase_info(b: *mut Base) -> i32;
    }
    let mut b = Base { numer: 1, denom: 1 };
    // SAFETY: plain queries.
    let t = unsafe {
        mach_timebase_info(&mut b);
        mach_absolute_time()
    };
    Duration::from_nanos((t as u128 * b.numer as u128 / b.denom.max(1) as u128) as u64)
}

/// Is this macOS at least that version?
pub fn version_is(major: u32, minor: u32) -> bool {
    let mut b = [0u8; 32];
    let mut n = b.len();
    // SAFETY: a buffer of ours, with its length.
    let ok = unsafe { libc::sysctlbyname(c"kern.osproductversion".as_ptr(), b.as_mut_ptr().cast(), &mut n, std::ptr::null_mut(), 0) == 0 };
    if !ok {
        return true;
    }
    let s = String::from_utf8_lossy(&b[..n.min(b.len())]).trim_end_matches('\0').to_string();
    let mut v = s.split('.').map(|x| x.parse::<u32>().unwrap_or(0));
    (v.next().unwrap_or(0), v.next().unwrap_or(0)) >= (major, minor)
}

// ---------------------------------------------------------------- what the Mac plays

/// macOS's permission to record what other programs play. There is no public
/// way to ask about it; without one a refusal would only be heard afterwards,
/// as a silent recording. (None: this macOS can't say.)
mod tcc {
    use super::*;

    type Preflight = unsafe extern "C" fn(*const c_void, *const c_void) -> i32;
    type Request = unsafe extern "C" fn(*const c_void, *const c_void, *const c_void);

    fn find(name: &std::ffi::CStr) -> Option<*mut c_void> {
        // SAFETY: a system library; nothing is freed.
        unsafe {
            let lib = libc::dlopen(c"/System/Library/PrivateFrameworks/TCC.framework/Versions/A/TCC".as_ptr(), libc::RTLD_NOW);
            if lib.is_null() {
                return None;
            }
            let f = libc::dlsym(lib, name.as_ptr());
            (!f.is_null()).then_some(f)
        }
    }

    fn service() -> Retained<NSString> {
        NSString::from_str("kTCCServiceAudioCapture")
    }

    /// 0: yes, 1: no, 2: not asked yet.
    pub fn status() -> Option<i32> {
        let f = find(c"TCCAccessPreflight")?;
        // SAFETY: the function of that name takes a service and options.
        Some(unsafe { std::mem::transmute::<*mut c_void, Preflight>(f)(Retained::as_ptr(&service()).cast(), std::ptr::null()) })
    }

    pub fn request(answer: &block2::Block<dyn Fn(Bool)>) -> bool {
        let Some(f) = find(c"TCCAccessRequest") else { return false };
        // SAFETY: as above, with a block that takes the answer.
        unsafe { std::mem::transmute::<*mut c_void, Request>(f)(Retained::as_ptr(&service()).cast(), std::ptr::null(), (answer as *const block2::Block<dyn Fn(Bool)>).cast()) };
        true
    }
}

#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioHardwareCreateProcessTap(description: *const AnyObject, id: *mut u32) -> i32;
    fn AudioHardwareDestroyProcessTap(id: u32) -> i32;
    fn AudioHardwareCreateAggregateDevice(description: *const AnyObject, id: *mut u32) -> i32;
    fn AudioHardwareDestroyAggregateDevice(id: u32) -> i32;
}

/// Listens along with an output: a device that can be recorded like a
/// microphone, for as long as this exists. (cpal has this too, but not for
/// outputs that also have a microphone in them, such as most headsets.)
pub struct Tap {
    tap: u32,
    device: u32,
    /// The name of the device to record.
    pub name: String,
}

impl Tap {
    /// `uid`: CoreAudio's name for the output.
    pub fn on(uid: &str) -> Result<Self, String> {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let name = format!("CamTux system audio {}.{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst));
        let s = |t: &str| NSString::from_str(t);
        let failed = |what: &str, e: i32| format!("macOS doesn't let CamTux listen to this output ({what} {e})");
        // SAFETY: documented calls with the types they take; what is made
        // here is given back in `drop`.
        unsafe {
            let none: Retained<AnyObject> = msg_send![class!(NSArray), array];
            let d: objc2::rc::Allocated<AnyObject> = msg_send![class!(CATapDescription), alloc];
            // (everything but the programs in the list, which is empty)
            let d: Retained<AnyObject> = msg_send![d, initExcludingProcesses: &*none, andDeviceUID: &*s(uid), withStream: 0isize];
            let _: () = msg_send![&*d, setName: &*s(&name)];
            let _: () = msg_send![&*d, setPrivate: true];
            let mut tap = 0u32;
            let e = AudioHardwareCreateProcessTap(&*d, &mut tap);
            if e != 0 {
                return Err(failed("tap", e));
            }
            let mut me = Tap { tap, device: 0, name: name.clone() };
            let id: Retained<AnyObject> = msg_send![&*d, UUID];
            let id: Retained<NSString> = msg_send![&*id, UUIDString];
            let yes: Retained<AnyObject> = msg_send![class!(NSNumber), numberWithBool: true];
            let dict = |pairs: &[(&str, &AnyObject)]| {
                let d: Retained<AnyObject> = msg_send![class!(NSMutableDictionary), dictionary];
                for (k, v) in pairs {
                    let _: () = msg_send![&*d, setObject: *v, forKey: &*s(k)];
                }
                d
            };
            let one = dict(&[("uid", &id), ("drift", &yes)]);
            let taps: Retained<AnyObject> = msg_send![class!(NSArray), arrayWithObject: &*one];
            let all = dict(&[("name", &s(&name)), ("uid", &s(&format!("com.triwarr.camtux.{name}"))), ("taps", &taps), ("tapautostart", &yes), ("private", &yes)]);
            let e = AudioHardwareCreateAggregateDevice(&*all, &mut me.device);
            if e != 0 {
                return Err(failed("device", e));
            }
            Ok(me)
        }
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        // SAFETY: made above, given back once.
        unsafe {
            if self.device != 0 {
                AudioHardwareDestroyAggregateDevice(self.device);
            }
            AudioHardwareDestroyProcessTap(self.tap);
        }
    }
}

// ---------------------------------------------------------------- busy

/// While this exists macOS doesn't put CamTux to rest in the background, nor
/// the computer or its screen to sleep.
pub struct Busy(Retained<AnyObject>);

// SAFETY: an opaque token; NSProcessInfo may be used from any thread.
unsafe impl Send for Busy {}

impl Busy {
    pub fn new(why: &str) -> Option<Self> {
        // user initiated, screen stays on, timers on time
        const OPTIONS: u64 = 0x00FF_FFFF | (1 << 40) | 0xFF_0000_0000;
        let why = NSString::from_str(why);
        // SAFETY: documented calls.
        unsafe {
            let info: Retained<AnyObject> = msg_send![class!(NSProcessInfo), processInfo];
            let t: Option<Retained<AnyObject>> = msg_send![&*info, beginActivityWithOptions: OPTIONS, reason: &*why];
            t.map(Busy)
        }
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        // SAFETY: the token of the call above, once.
        unsafe {
            let info: Retained<AnyObject> = msg_send![class!(NSProcessInfo), processInfo];
            let _: () = msg_send![&*info, endActivity: &*self.0];
        }
    }
}

// ---------------------------------------------------------------- shortcut

#[repr(C)]
struct HotKeyId {
    signature: u32,
    id: u32,
}

#[repr(C)]
struct EventKind {
    class: u32,
    kind: u32,
}

type EventProc = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn GetApplicationEventTarget() -> *mut c_void;
    fn InstallEventHandler(target: *mut c_void, proc_: EventProc, n: usize, kinds: *const EventKind, data: *mut c_void, out: *mut *mut c_void) -> i32;
    fn GetEventParameter(event: *mut c_void, name: u32, kind: u32, actual: *mut u32, size: usize, got: *mut usize, data: *mut c_void) -> i32;
    fn RegisterEventHotKey(key: u32, modifiers: u32, id: HotKeyId, target: *mut c_void, options: u32, out: *mut *mut c_void) -> i32;
}

type Pressed = Box<dyn Fn() + Send + Sync>;
type Hotkeys = Box<dyn Fn(crate::system::Hot) + Send + Sync>;
static PRESSED: OnceLock<Hotkeys> = OnceLock::new();

unsafe extern "C" fn hot_key_pressed(_: *mut c_void, event: *mut c_void, _: *mut c_void) -> i32 {
    let mut id = HotKeyId { signature: 0, id: 0 };
    let code = |s: &[u8; 4]| u32::from_be_bytes(*s);
    // SAFETY: writes at most the size of the struct that is ours.
    let ok = unsafe { GetEventParameter(event, code(b"----"), code(b"hkid"), std::ptr::null_mut(), size_of::<HotKeyId>(), std::ptr::null_mut(), (&raw mut id).cast()) == 0 };
    if let Some(p) = PRESSED.get() {
        p(if ok && id.id == 2 { crate::system::Hot::Pause } else { crate::system::Hot::Record });
    }
    0
}

/// ⇧⌘2 (start and stop) and ⌥⌘2 (pause) in every program: which of them
/// work, as another program may have them. Only on the main thread.
pub fn hotkey(pressed: Hotkeys) -> (bool, bool) {
    if PRESSED.set(pressed).is_err() {
        return (false, false);
    }
    let kind = EventKind { class: u32::from_be_bytes(*b"keyb"), kind: 5 };
    // SAFETY: documented calls; the handler is a plain function that stays.
    unsafe {
        let target = GetApplicationEventTarget();
        let (mut a, mut b) = (std::ptr::null_mut(), std::ptr::null_mut());
        const KEY_2: u32 = 0x13;
        const COMMAND: u32 = 0x100;
        const SHIFT: u32 = 0x200;
        const OPTION: u32 = 0x800;
        if InstallEventHandler(target, hot_key_pressed, 1, &kind, std::ptr::null_mut(), &mut a) != 0 {
            return (false, false);
        }
        let mut get = |with: u32, id: u32| RegisterEventHotKey(KEY_2, COMMAND | with, HotKeyId { signature: u32::from_be_bytes(*b"CTux"), id }, target, 0, &mut b) == 0;
        (get(SHIFT, 1), get(OPTION, 2))
    }
}

// ---------------------------------------------------------------- files and quitting

/// What the Finder and the Dock ask of CamTux, for the next picture to see to.
#[derive(Default)]
struct Wishes {
    open: Vec<PathBuf>,
    quit: bool,
}

static WISHES: Mutex<Wishes> = Mutex::new(Wishes { open: vec![], quit: false });
static WAKE: OnceLock<Pressed> = OnceLock::new();

/// Have the editor look what there is to do.
pub fn wake() {
    wish(|_| {});
}

fn wish(f: impl FnOnce(&mut Wishes)) {
    if let Ok(mut w) = WISHES.lock() {
        f(&mut w);
    }
    if let Some(w) = WAKE.get() {
        w();
    }
}

/// Files that were opened with CamTux since the last time.
pub fn opened() -> Vec<PathBuf> {
    WISHES.lock().map(|mut w| std::mem::take(&mut w.open)).unwrap_or_default()
}

/// Was "Quit" chosen since the last time?
pub fn wants_to_quit() -> bool {
    WISHES.lock().is_ok_and(|mut w| std::mem::take(&mut w.quit))
}

define_class!(
    // SAFETY: a plain NSObject without fields of its own.
    #[unsafe(super(NSObject))]
    #[name = "CamTuxFiles"]
    struct Files;

    impl Files {
        /// The Finder's "open documents".
        #[unsafe(method(open:reply:))]
        fn open(&self, event: &AnyObject, _reply: &AnyObject) {
            let mut files = vec![];
            // SAFETY: documented calls on the event macOS hands over.
            unsafe {
                let list: Option<Retained<AnyObject>> = msg_send![event, paramDescriptorForKeyword: u32::from_be_bytes(*b"----")];
                let Some(list) = list else { return };
                let n: isize = msg_send![&*list, numberOfItems];
                for i in 1..=n {
                    let item: Option<Retained<AnyObject>> = msg_send![&*list, descriptorAtIndex: i];
                    let Some(item) = item else { continue };
                    let url: Option<Retained<AnyObject>> = msg_send![&*item, fileURLValue];
                    let Some(url) = url else { continue };
                    let path: Option<Retained<NSString>> = msg_send![&*url, path];
                    files.extend(path.map(|p| PathBuf::from(p.to_string())));
                }
            }
            wish(|w| w.open.extend(files));
        }

        #[unsafe(method(willFinishLaunching:))]
        fn will_finish_launching(&self, _n: &AnyObject) {
            // SAFETY: as Apple's documentation asks for it: at this moment,
            // with a handler that is never freed.
            unsafe {
                let m: Retained<AnyObject> = msg_send![class!(NSAppleEventManager), sharedAppleEventManager];
                let _: () = msg_send![
                    &*m,
                    setEventHandler: self,
                    andSelector: sel!(open:reply:),
                    forEventClass: u32::from_be_bytes(*b"aevt"),
                    andEventID: u32::from_be_bytes(*b"odoc")
                ];
            }
        }
    }
);

/// Before the window opens: be ready for the file CamTux is started with.
pub fn before_window() {
    // SAFETY: on the main thread, before the application runs.
    unsafe {
        let f: Retained<Files> = msg_send![Files::alloc_class(), new];
        let center: Retained<AnyObject> = msg_send![class!(NSNotificationCenter), defaultCenter];
        let name = NSString::from_str("NSApplicationWillFinishLaunchingNotification");
        let _: () = msg_send![&*center, addObserver: &*f, selector: sel!(willFinishLaunching:), name: &*name, object: std::ptr::null::<AnyObject>()];
        std::mem::forget(f);
        // (the menu says "Quit camtux" otherwise)
        let info: Retained<AnyObject> = msg_send![class!(NSProcessInfo), processInfo];
        let _: () = msg_send![&*info, setProcessName: &*NSString::from_str("CamTux")];
    }
}

impl Files {
    fn alloc_class() -> &'static AnyClass {
        <Files as objc2::ClassType>::class()
    }
}

/// `applicationShouldTerminate:` — not before CamTux has asked about unsaved
/// work and finished a recording.
unsafe extern "C-unwind" fn should_terminate(_this: *mut AnyObject, _cmd: Sel, _app: *mut AnyObject) -> usize {
    // one of the Mac's dialogs is open, and the editor is waiting inside it:
    // that goes first
    if let Some(d) = crate::mac_menu::dialog() {
        // SAFETY: only what the dialog says it can do.
        unsafe {
            let can: bool = msg_send![&*d, respondsToSelector: sel!(cancel:)];
            if can {
                let _: () = msg_send![&*d, cancel: std::ptr::null::<AnyObject>()];
            }
        }
        wish(|w| w.quit = true);
        return 0;
    }
    if FREE.load(Ordering::SeqCst) {
        // (at once: anything else would hold up logging out or a restart)
        crate::app::App::end_session();
        return 1; // NSTerminateNow
    }
    wish(|w| w.quit = true);
    0 // NSTerminateCancel: CamTux closes its window when it is ready
}

static FREE: AtomicBool = AtomicBool::new(false);

/// Can CamTux be closed without a word, right now?
pub fn free_to_quit(yes: bool) {
    FREE.store(yes, Ordering::SeqCst);
}

/// Once the window is there: `wake` makes it look at new wishes.
pub fn with_window(wake: impl Fn() + Send + Sync + 'static) {
    let _ = WAKE.set(Box::new(wake));
    // SAFETY: on the main thread; a method the delegate doesn't have yet, of
    // the type it is documented to have.
    unsafe {
        let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
        let delegate: Option<Retained<AnyObject>> = msg_send![&*app, delegate];
        let Some(d) = delegate else { return };
        let imp: Imp = std::mem::transmute::<unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize, Imp>(should_terminate);
        objc2::ffi::class_addMethod(d.class() as *const AnyClass as *mut AnyClass, sel!(applicationShouldTerminate:), imp, c"Q@:@".as_ptr());
        crate::mac_menu::teach(d.class() as *const AnyClass as *mut AnyClass);
        // (it looks at what the delegate can do when that is set)
        let _: () = msg_send![&*app, setDelegate: &*d];
    }
    crate::mac_menu::build();
}
