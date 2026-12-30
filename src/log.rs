//! The log for problem reports: how long things took, and on what kind of
//! computer. Never the name of a file, of a computer or of a person, nor
//! anything that is in a project. It stays on the computer until someone
//! saves a copy (Help › Save log for a report) and sends it.

use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

/// The file grows to this; then it becomes the old one, and a new one begins.
const MOST: u64 = 700_000;

static TO: Mutex<Option<Sender<String>>> = Mutex::new(None);
/// A window of the desktop (to choose a file) is or was open: CamTux itself
/// stands still behind it, and that is as it should be.
pub static DIALOG: AtomicBool = AtomicBool::new(false);
/// CamTux was open last time and never got to close: it broke, or something
/// ended it.
pub static CUT_OFF: AtomicBool = AtomicBool::new(false);
/// This session's mark: a file that is there as long as CamTux runs, locked.
static MARK: Mutex<Option<(PathBuf, std::fs::File)>> = Mutex::new(None);
static GRAPHICS: OnceLock<String> = OnceLock::new();
/// Milliseconds a fixed bit of arithmetic takes (times 100), at its fastest.
static QUICKEST: AtomicU32 = AtomicU32::new(u32::MAX);

fn file() -> PathBuf {
    crate::app::App::autosave_dir().parent().map(|p| p.join("camtux.log")).unwrap_or_else(|| std::env::temp_dir().join("camtux.log"))
}

/// Write a line. (Free of names: see above.)
pub fn note(what: impl Into<String>) {
    if let Ok(g) = TO.lock()
        && let Some(tx) = g.as_ref()
    {
        let _ = tx.send(format!("{} [{}] {}\n", crate::system::stamp().replacen('_', " ", 1), std::process::id(), what.into()));
    }
}

/// The words of an error without names: files, folders and pieces of text
/// that are in it are left out.
pub fn nameless(what: &str) -> String {
    // (Rust shows a text that it couldn't cut between backticks)
    let what = match (what.find('`'), what.rfind('`')) {
        (Some(a), Some(b)) if b > a => format!("{}(…){}", &what[..a], &what[b + 1..]),
        _ => what.to_string(),
    };
    // (and an error it didn't expect after this word, names and all)
    let what = match what.split_once(" value: ") {
        Some((a, _)) => format!("{a} value: (…)"),
        None => what,
    };
    let lines = what.lines().filter(|l| !l.trim().is_empty()).map(|l| {
        let c: Vec<char> = l.chars().collect();
        let begins = |i: usize| {
            let free = i == 0 || !(c[i - 1].is_alphanumeric() || matches!(c[i - 1], '.' | '/' | '_' | ')'));
            let at = |k: usize| c.get(i + k).copied().unwrap_or(' ');
            free && (at(0) == '/' && !at(1).is_whitespace() || at(0) == '\\' && at(1) == '\\' || at(0).is_ascii_alphabetic() && at(1) == ':' && matches!(at(2), '/' | '\\'))
        };
        let Some(a) = (0..c.len()).find(|i| begins(*i)) else { return l.trim().to_string() };
        // its end: after the last quote, or after its kind (".mp4: "), or
        // that of the line, as names can have anything in them
        let quote = a.checked_sub(1).map(|i| c[i]).filter(|q| matches!(q, '\'' | '"')).and_then(|q| c.iter().rposition(|x| *x == q)).filter(|b| *b > a);
        let kind = || (a..c.len()).rev().find(|i| {
            let ext = c[a..*i].iter().rev().take_while(|x| x.is_ascii_alphanumeric()).count();
            c[*i] == ':' && c.get(i + 1) == Some(&' ') && (2..=6).contains(&ext) && c.get((i - ext).wrapping_sub(1)) == Some(&'.')
        });
        let b = quote.or_else(kind).unwrap_or(c.len());
        // (what comes after it stays if it can't be more of a name)
        let rest = &c[b..];
        let clean = (0..rest.len()).all(|i| !matches!(rest[i], '/' | '\\' | '"') && (rest[i] != '.' || !rest.get(i + 1).is_some_and(|x| x.is_ascii_alphanumeric())));
        let rest: String = if clean { rest.iter().collect() } else { String::new() };
        format!("{}(a file){rest}", c[..a].iter().collect::<String>()).trim().to_string()
    });
    let mut s = lines.collect::<Vec<_>>().join(" | ");
    if let Some((i, _)) = s.char_indices().nth(400) {
        s.truncate(i);
        s.push('…');
    }
    s
}

/// What a panic said.
pub fn said(e: &(dyn std::any::Any + Send)) -> String {
    e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_else(|| "no reason given".into())
}

/// Note how long something took, when that was long.
pub fn slow(what: &str, took: Duration, most: f64) {
    if took.as_secs_f64() > most {
        note(format!("slow: {what} took {:.1} s", took.as_secs_f64()));
    }
}

/// What the graphics card, or its driver, refused to do last.
static REFUSED: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// To be told when that happens. (By itself it would end CamTux.)
pub fn refused(why: String) {
    // (the same again and again says nothing new)
    let mut r = REFUSED.lock().unwrap_or_else(|e| e.into_inner());
    if r.as_ref() != Some(&why) {
        note(format!("graphics: {}", why.split_whitespace().collect::<Vec<_>>().join(" ")));
        *r = Some(why);
    }
}

/// Asked once: did it refuse something?
pub fn was_refused() -> bool {
    REFUSED.lock().unwrap_or_else(|e| e.into_inner()).take().is_some()
}

pub fn graphics(card: String) {
    let _ = GRAPHICS.set(card);
}

/// CamTux starts: open the file, and look at the computer now and then.
pub fn begin() {
    if cfg!(test) {
        return;
    }
    let (tx, rx) = channel::<String>();
    if let Ok(mut g) = TO.lock() {
        *g = Some(tx);
    }
    std::thread::spawn(move || {
        let f = file();
        for line in rx {
            if std::fs::metadata(&f).is_ok_and(|m| m.len() > MOST) {
                let _ = std::fs::rename(&f, f.with_extension("old.log"));
            }
            if let Ok(mut o) = std::fs::OpenOptions::new().create(true).append(true).open(&f) {
                let _ = o.write_all(line.as_bytes());
            }
        }
    });
    if let Some(dir) = file().parent() {
        CUT_OFF.store(cut_off(dir, since()), Ordering::SeqCst);
        mark(dir);
    }
    note(format!("--- CamTux {} starts{}", crate::update::CURRENT, if CUT_OFF.load(Ordering::SeqCst) { " (it was cut off last time)" } else { "" }));
    std::thread::spawn(|| {
        // (the graphics card is known once there is a window)
        std::thread::sleep(Duration::from_secs(8));
        for l in computer() {
            note(l);
        }
        let mut was = (Instant::now(), SystemTime::now(), busy());
        loop {
            std::thread::sleep(Duration::from_secs(60));
            // the clock on the wall went on without us: the computer slept
            let (ran, passed) = (was.0.elapsed(), was.1.elapsed().unwrap_or_default());
            if passed.max(ran) > Duration::from_secs(120) {
                note(format!("the computer slept for about {} min", passed.max(ran).as_secs() / 60));
            }
            let now = busy();
            note(format!("each minute: CamTux uses {}, processor {} busy, its speed {}%{}", memory(), share(was.2, now), speed(), power()));
            was = (Instant::now(), SystemTime::now(), now);
            // (a sign of life)
            if let Ok(g) = MARK.lock()
                && let Some((_, f)) = g.as_ref()
            {
                let _ = f.set_modified(SystemTime::now());
            }
        }
    });
}

/// Are there marks of a CamTux that is gone? (They are cleared away.) One
/// from before `since`, when the computer started or the user logged in,
/// doesn't count: it was switched off with CamTux open.
fn cut_off(dir: &std::path::Path, since: SystemTime) -> bool {
    let mut any = false;
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if !e.file_name().to_string_lossy().starts_with("running-") {
            continue;
        }
        let Ok(f) = std::fs::OpenOptions::new().write(true).open(&p) else { continue };
        if f.try_lock().is_err() {
            continue; // that one is running
        }
        any |= f.metadata().and_then(|m| m.modified()).is_ok_and(|t| t > since);
        drop(f);
        let _ = std::fs::remove_file(p);
    }
    any
}

fn mark(dir: &std::path::Path) {
    let p = dir.join(format!("running-{}-{}", crate::system::stamp(), std::process::id()));
    let Ok(f) = std::fs::File::create(&p) else { return };
    if f.try_lock().is_err() {
        return;
    }
    #[cfg(unix)]
    polite_ends(&p);
    if let Ok(mut g) = MARK.lock() {
        *g = Some((p, f));
    }
}

/// CamTux closes the way it should.
pub fn end() {
    if let Some((p, f)) = MARK.lock().ok().and_then(|mut g| g.take()) {
        note("CamTux closes");
        // (closed first: Windows can't delete an open file)
        drop(f);
        let _ = std::fs::remove_file(p);
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Being asked to end (logging out, switching off, `kill`) isn't being cut
/// off: take the mark away, then end as always.
#[cfg(unix)]
fn polite_ends(mark: &std::path::Path) {
    use std::os::unix::ffi::OsStrExt;
    static PATH: OnceLock<std::ffi::CString> = OnceLock::new();
    extern "C" fn ended(sig: libc::c_int) {
        // SAFETY: only calls that are allowed in a signal handler.
        unsafe {
            if let Some(p) = PATH.get() {
                libc::unlink(p.as_ptr());
            }
            libc::signal(sig, libc::SIG_DFL);
            libc::raise(sig);
        }
    }
    let Ok(p) = std::ffi::CString::new(mark.as_os_str().as_bytes()) else { return };
    if PATH.set(p).is_ok() {
        for sig in [libc::SIGTERM, libc::SIGHUP, libc::SIGINT] {
            // SAFETY: a handler of our own, for signals nobody handles yet.
            unsafe {
                if libc::signal(sig, ended as extern "C" fn(libc::c_int) as libc::sighandler_t) != libc::SIG_DFL {
                    // (someone does, or it is ignored: leave it that way)
                    libc::signal(sig, libc::SIG_IGN);
                }
            }
        }
    }
}

/// When this computer was started, or the user logged in.
fn since() -> SystemTime {
    #[cfg(target_os = "linux")]
    let secs = std::fs::read_to_string("/proc/stat").ok().and_then(|s| s.lines().find_map(|l| l.strip_prefix("btime "))?.trim().parse::<u64>().ok());
    #[cfg(target_os = "macos")]
    let secs = {
        // ("{ sec = 1766400000, usec = 0 } …")
        let o = crate::proc::command("sysctl").args(["-n", "kern.boottime"]).output().ok();
        o.and_then(|o| String::from_utf8_lossy(&o.stdout).split("sec = ").nth(1)?.split(',').next()?.trim().parse::<u64>().ok())
    };
    #[cfg(windows)]
    let secs = {
        // (Windows doesn't really start anew after being switched off, but it
        // does log in)
        use windows_sys::Win32::System::RemoteDesktop::{WTS_CURRENT_SESSION, WTSFreeMemory, WTSINFOW, WTSQuerySessionInformationW, WTSSessionInfo};
        // SAFETY: the call hands over a WTSINFOW, which is read once and given
        // back.
        unsafe {
            let (mut p, mut n) = (std::ptr::null_mut::<u16>(), 0u32);
            let ok = WTSQuerySessionInformationW(std::ptr::null_mut(), WTS_CURRENT_SESSION, WTSSessionInfo, &mut p, &mut n) != 0;
            let at = (ok && n as usize >= size_of::<WTSINFOW>()).then(|| (*(p as *const WTSINFOW)).LogonTime);
            if !p.is_null() {
                WTSFreeMemory(p as _);
            }
            // (tenths of microseconds since 1601)
            at.filter(|t| *t > 0).and_then(|t| (t as u64 / 10_000_000).checked_sub(11_644_473_600))
        }
    };
    secs.map_or(SystemTime::UNIX_EPOCH, |s| SystemTime::UNIX_EPOCH + Duration::from_secs(s))
}

/// How fast the processor is now, compared with the fastest it has been:
/// one that is too hot, or saves power, gets slow.
fn speed() -> u32 {
    let from = Instant::now();
    let mut x = 1u64;
    for i in 0..2_000_000u64 {
        x = std::hint::black_box(x.wrapping_mul(6364136223846793005).wrapping_add(i));
    }
    std::hint::black_box(x);
    let t = ((from.elapsed().as_secs_f64() * 1e5) as u32).max(1);
    let best = QUICKEST.fetch_min(t, Ordering::Relaxed).min(t);
    (best as f64 / t as f64 * 100.0).round() as u32
}

/// (busy, total) processor time so far, of the whole computer.
type Busy = Option<(u64, u64)>;

fn share(a: Busy, b: Busy) -> String {
    match (a, b) {
        (Some(a), Some(b)) if b.1 > a.1 => format!("{}%", (b.0.saturating_sub(a.0)) * 100 / (b.1 - a.1)),
        _ => "?".into(),
    }
}

#[cfg(target_os = "linux")]
fn busy() -> Busy {
    let s = std::fs::read_to_string("/proc/stat").ok()?;
    let v: Vec<u64> = s.lines().next()?.split_whitespace().skip(1).take(8).filter_map(|n| n.parse().ok()).collect();
    let total: u64 = v.iter().sum();
    Some((total - v.get(3)? - v.get(4)?, total))
}

#[cfg(windows)]
fn busy() -> Busy {
    use windows_sys::Win32::Foundation::FILETIME;
    let n = |f: FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
    let z = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut idle, mut kernel, mut user) = (z, z, z);
    // SAFETY: three structs of our own to fill in.
    let ok = unsafe { windows_sys::Win32::System::Threading::GetSystemTimes(&mut idle, &mut kernel, &mut user) } != 0;
    // (the kernel's time includes the idle time)
    let total = n(kernel) + n(user);
    ok.then(|| (total - n(idle), total))
}

#[cfg(target_os = "macos")]
fn busy() -> Busy {
    None
}

/// Memory CamTux itself uses.
fn memory() -> String {
    #[cfg(target_os = "linux")]
    let b = std::fs::read_to_string("/proc/self/statm").ok().and_then(|s| s.split_whitespace().nth(1)?.parse::<u64>().ok()).map(|p| p * 4096);
    #[cfg(windows)]
    let b = {
        use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
        // SAFETY: plain data of the size that is passed along; the handle is
        // the process itself.
        unsafe {
            let mut c: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            let size = size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
            (K32GetProcessMemoryInfo(windows_sys::Win32::System::Threading::GetCurrentProcess(), &mut c, size) != 0).then_some(c.PagefileUsage as u64)
        }
    };
    #[cfg(target_os = "macos")]
    let b = crate::proc::command("ps").args(["-o", "rss=", "-p", &std::process::id().to_string()]).output().ok().and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<u64>().ok()).map(|k| k * 1024);
    b.map_or("?".into(), |b| format!("{} MB", b >> 20))
}

/// On battery?
fn power() -> String {
    #[cfg(target_os = "linux")]
    let on = std::fs::read_dir("/sys/class/power_supply").ok().and_then(|d| d.flatten().find_map(|e| std::fs::read_to_string(e.path().join("online")).ok())).map(|s| s.trim() != "1");
    #[cfg(windows)]
    let on = {
        use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
        // SAFETY: a struct of our own to fill in.
        unsafe {
            let mut s: SYSTEM_POWER_STATUS = std::mem::zeroed();
            (GetSystemPowerStatus(&mut s) != 0 && s.ACLineStatus < 2).then_some(s.ACLineStatus == 0)
        }
    };
    #[cfg(target_os = "macos")]
    let on = crate::proc::command("pmset").args(["-g", "batt"]).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).contains("Battery Power"));
    if on == Some(true) { ", on battery".into() } else { String::new() }
}

fn processor() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        let s = std::fs::read_to_string("/proc/cpuinfo").ok()?;
        s.lines().find_map(|l| l.strip_prefix("model name")).and_then(|l| l.split_once(':')).map(|(_, n)| n.trim().to_string())
    }
    #[cfg(windows)]
    {
        let o = crate::proc::command("reg").args(["query", r"HKLM\HARDWARE\DESCRIPTION\System\CentralProcessor\0", "/v", "ProcessorNameString"]).output().ok()?;
        String::from_utf8_lossy(&o.stdout).split_once("REG_SZ").map(|(_, n)| n.trim().to_string())
    }
    #[cfg(target_os = "macos")]
    {
        let o = crate::proc::command("sysctl").args(["-n", "machdep.cpu.brand_string"]).output().ok()?;
        Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
    }
}

fn installed_memory() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let s = std::fs::read_to_string("/proc/meminfo").ok()?;
        s.lines().find_map(|l| l.strip_prefix("MemTotal:")).and_then(|l| l.split_whitespace().next()?.parse::<u64>().ok()).map(|k| k * 1024)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        // SAFETY: plain data, with its size filled in as documented.
        unsafe {
            let mut m: MEMORYSTATUSEX = std::mem::zeroed();
            m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
            (GlobalMemoryStatusEx(&mut m) != 0).then_some(m.ullTotalPhys)
        }
    }
    #[cfg(target_os = "macos")]
    {
        let o = crate::proc::command("sysctl").args(["-n", "hw.memsize"]).output().ok()?;
        String::from_utf8_lossy(&o.stdout).trim().parse().ok()
    }
}

/// What kind of computer it is, in a few lines.
pub fn computer() -> Vec<String> {
    let cpus = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0);
    let mut v = vec![format!("system: {}, ffmpeg {}", crate::links::system(), crate::export::ffmpeg_major())];
    v.push(format!("processor: {} ({cpus} threads)", processor().filter(|p| !p.is_empty()).unwrap_or_else(|| "?".into())));
    v.push(format!("memory: {} GB", installed_memory().map_or("?".into(), |b| (b as f64 / (1u64 << 30) as f64).round().to_string())));
    v.push(format!("graphics: {}", GRAPHICS.get().map(String::as_str).unwrap_or("?")));
    v.push(format!("screens: {}{}", crate::system::screens().iter().map(|s| format!("{}×{}", s.area.2, s.area.3)).collect::<Vec<_>>().join(", "), power()));
    v
}

/// The last lines of it, from before this start.
pub fn last_lines(most: usize) -> String {
    let f = file();
    let s = std::fs::read(&f).map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
    // (the computer is described above them)
    let v: Vec<&str> = s.lines().filter(|l| !["system:", "processor:", "memory:", "graphics:", "screens:"].iter().any(|w| l.contains(&format!("] {w}")))).collect();
    let end = v.iter().rposition(|l| l.contains("--- CamTux ")).unwrap_or(v.len());
    v[end.saturating_sub(most)..end].join("\n")
}

/// The whole log, to save somewhere: the computer first.
pub fn text() -> String {
    let f = file();
    let read = |p: PathBuf| std::fs::read(p).map(|b| String::from_utf8_lossy(&b).to_string()).unwrap_or_default();
    format!("CamTux {}\n{}\n\n{}{}", crate::update::CURRENT, computer().join("\n"), read(f.with_extension("old.log")), read(f))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One that was cut off is noticed once; one that runs, one that closed
    /// and one from before the computer started aren't.
    #[test]
    fn being_cut_off_is_noticed() {
        let d = std::env::temp_dir().join(format!("camtux-marks-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let ever = SystemTime::UNIX_EPOCH;
        assert!(!cut_off(&d, ever));
        std::fs::write(d.join("running-a"), "").unwrap();
        assert!(cut_off(&d, ever) && !cut_off(&d, ever));
        let f = std::fs::File::create(d.join("running-b")).unwrap();
        f.try_lock().unwrap();
        assert!(!cut_off(&d, ever) && d.join("running-b").exists());
        drop(f);
        assert!(!cut_off(&d, SystemTime::now() + Duration::from_secs(5)) && !d.join("running-b").exists());
        let up = since().elapsed().unwrap();
        assert!(up > Duration::from_secs(5) && up < Duration::from_secs(400 * 24 * 3600), "{up:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The log says why something failed, and never what a file is called.
    #[test]
    fn errors_without_names() {
        for (was, is) in [
            ("No space left on device (os error 28)", "No space left on device (os error 28)"),
            ("[in#1 @ 0x55] Error opening input: Invalid data\nError opening input file /home/anna/my: film.mp4.\n", "[in#1 @ 0x55] Error opening input: Invalid data | Error opening input file (a file)"),
            ("/home/anna/it's a: film.mp4: No such file or directory", "(a file): No such file or directory"),
            ("can't open 'C:\\Users\\Anna\\it's.mov' for reading", "can't open '(a file)' for reading"),
            ("C:/Users/Anna/x y.wav: Permission denied", "(a file): Permission denied"),
            ("\\\\server\\anna", "(a file)"),
            ("Error opening input file /home/x/Meeting 12.30: Anna.mp4.", "Error opening input file (a file)"),
            ("can't copy '/a/b.mp4' to /home/x/Anna.mp4", "can't copy '(a file)"),
            ("called `Result::unwrap()` on an `Err` value: Custom(\"Anna.mp4\")", "called (…) value: (…)"),
            ("rate 30000/1001, 1920x1080", "rate 30000/1001, 1920x1080"),
            ("byte index 3 is not a char boundary; it is inside 'é' of `caf\nné`", "byte index 3 is not a char boundary; it is inside 'é' of (…)"),
        ] {
            assert_eq!(nameless(was), is);
        }
        assert!(nameless(&"é".repeat(900)).chars().count() == 401);
    }

    #[test]
    fn the_computer_in_a_few_lines() {
        let v = computer();
        eprintln!("{}", v.join("\n"));
        assert_eq!(v.len(), 5);
        assert!(!v[1].contains('?') && !v[2].contains('?'), "{v:?}");
        let me = std::env::var("USER").or_else(|_| std::env::var("USERNAME")).unwrap_or_default();
        assert!(me.len() < 4 || !v.join(" ").contains(&me), "{v:?}");
        assert!((1..=100).contains(&speed()) && memory().ends_with("MB"));
        let (a, b) = (busy(), { std::thread::sleep(Duration::from_millis(200)); busy() });
        assert!(cfg!(target_os = "macos") || share(a, b).ends_with('%'));
    }
}
