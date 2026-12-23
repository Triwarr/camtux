//! Opening web pages, and what goes into a problem report.

use std::sync::Mutex;

const REPO: &str = "https://github.com/Triwarr/camtux";
/// The user guide, with its questions and answers.
pub const GUIDE: &str = "https://github.com/Triwarr/camtux/blob/main/docs/guide/README.md";

/// Pages no browser could be found for.
static FAILED: Mutex<Vec<String>> = Mutex::new(vec![]);

/// An address that didn't open, to tell about (once).
pub fn failed() -> Option<String> {
    FAILED.lock().ok()?.pop()
}

/// Open a web page in the browser. When that fails, [`failed`] knows.
pub fn open(url: &str) {
    let url = url.to_string();
    std::thread::spawn(move || {
        if !open_now(&url)
            && let Ok(mut f) = FAILED.lock()
        {
            f.push(url);
        }
    });
}

#[cfg(windows)]
fn open_now(url: &str) -> bool {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (verb, url) = (wide("open"), wide(url));
    // SAFETY: both texts end in a zero and live until the call returns.
    let r = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), url.as_ptr(), std::ptr::null(), std::ptr::null(), 1) };
    r as usize > 32
}

#[cfg(target_os = "macos")]
fn open_now(url: &str) -> bool {
    crate::proc::command("open").arg(url).status().is_ok_and(|s| s.success())
}

/// The desktop's own way first; then, because it isn't set up right on every
/// system, every other one there is.
#[cfg(target_os = "linux")]
fn open_now(url: &str) -> bool {
    let own = std::env::var("BROWSER").unwrap_or_default();
    let mut ways: Vec<Vec<&str>> = vec![vec!["xdg-open"], vec!["kde-open"], vec!["kde-open6"], vec!["kde-open5"], vec!["gio", "open"], vec!["exo-open"]];
    ways.extend(own.split(':').filter(|b| !b.is_empty() && !b.contains('%')).map(|b| b.split_whitespace().collect::<Vec<_>>()));
    for b in ["x-www-browser", "firefox", "firefox-esr", "librewolf", "cachy-browser", "zen-browser", "google-chrome-stable", "google-chrome", "chromium", "chromium-browser", "brave", "brave-browser", "vivaldi-stable", "microsoft-edge-stable", "opera", "falkon", "epiphany"] {
        ways.push(vec![b]);
    }
    ways.iter().any(|w| !w.is_empty() && works(w, url))
}

/// Start `way` with the address. It works when it ends well, or when it goes
/// on running (then it is the browser itself).
#[cfg(target_os = "linux")]
fn works(way: &[&str], url: &str) -> bool {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    let mut c = crate::proc::command(way[0]);
    c.args(&way[1..]).arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // (a browser stays when CamTux is closed)
    c.process_group(0);
    let Ok(mut child) = c.spawn() else { return false };
    let from = std::time::Instant::now();
    while from.elapsed().as_secs() < 6 {
        match child.try_wait() {
            Ok(Some(s)) => return s.success(),
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(30)),
            Err(_) => return false,
        }
    }
    std::thread::spawn(move || child.wait());
    true
}

// ---------------------------------------------------------------- reports

pub fn system() -> String {
    #[cfg(target_os = "linux")]
    {
        let os = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
        let name = os.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).map(|n| n.trim_matches('"').to_string()).unwrap_or_else(|| "Linux".into());
        let env = |k| std::env::var(k).ok().filter(|v| !v.is_empty());
        [Some(name), env("XDG_CURRENT_DESKTOP"), env("XDG_SESSION_TYPE")].into_iter().flatten().collect::<Vec<_>>().join(", ")
    }
    #[cfg(windows)]
    {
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
        format!("Windows {} (build {})", if v.dwBuildNumber >= 22000 { 11 } else { v.dwMajorVersion }, v.dwBuildNumber)
    }
    #[cfg(target_os = "macos")]
    {
        let o = crate::proc::command("sw_vers").arg("-productVersion").output();
        format!("macOS {} ({})", o.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default(), std::env::consts::ARCH)
    }
}

/// The page for a new report, with what CamTux knows filled in. `cut_off`:
/// it is about CamTux having ended by itself, and the end of the log goes
/// along.
pub fn report_page(cut_off: bool) -> String {
    let mut body = String::from("\n\n\n---\n");
    if cut_off {
        body.insert_str(0, "CamTux didn't close properly. This is what I was doing: ");
    }
    body.push_str(&format!("CamTux {}\n{}\n", crate::update::CURRENT, crate::log::computer().join("\n")));
    if cut_off {
        body.push_str(&format!("\n```\n{}\n```\n", crate::log::last_lines(25)));
    } else {
        body.push_str("\n(Is it slow, or does it hang? In CamTux choose Help › Save log for a report, and drag that file here.)");
    }
    let mut quoted = String::new();
    for b in body.bytes() {
        // (GitHub takes no longer addresses)
        if quoted.len() > 7000 {
            break;
        }
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { quoted.push(b as char) } else { quoted.push_str(&format!("%{b:02X}")) }
    }
    format!("{REPO}/issues/new?body={quoted}")
}

/// Open that page. (The details take a moment: not on the window's thread.)
pub fn report(cut_off: bool) {
    std::thread::spawn(move || open(&report_page(cut_off)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_are_proper_addresses() {
        let p = report_page(false);
        assert!(p.starts_with("https://github.com/Triwarr/camtux/issues/new?body=%0A") && p.contains("CamTux%20") && p.len() < 3000, "{p}");
        assert!(p.bytes().all(|b| b.is_ascii_graphic()));
    }

    /// A way that fails is followed by the next one, and one that starts a
    /// browser which goes on running counts.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_next_way_is_tried() {
        assert!(!works(&["camtux-no-such-program"], "https://example.org/"));
        assert!(!works(&["false"], "https://example.org/"));
        assert!(works(&["true"], "https://example.org/"));
        assert!(works(&["sh", "-c", "sleep 7"], "https://example.org/"));
    }
}
