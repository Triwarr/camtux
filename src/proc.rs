//! Starting helper programs (ffmpeg, ffprobe, whisper, …) the same way on
//! every platform.

use std::ffi::OsStr;
use std::path::Path;
use std::process::Command;

/// A command for a helper program. On Windows it gets no console window of
/// its own: CamTux is a windowed app, and every ffmpeg it runs would flash one.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// Like [`command`], but it gives way to the program itself (Windows only:
/// elsewhere the scheduler shares well enough, and `nice` costs time).
pub fn gentle(program: impl AsRef<OsStr>) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x0000_4000;
        let mut c = Command::new(program);
        c.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
        c
    }
    #[cfg(not(windows))]
    command(program)
}

/// Let a helper stand still, or go on.
pub fn freeze(child: &std::process::Child, on: bool) {
    #[cfg(unix)]
    // SAFETY: a signal to a child of ours that hasn't been waited for.
    unsafe {
        libc::kill(child.id() as i32, if on { libc::SIGSTOP } else { libc::SIGCONT });
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        #[link(name = "ntdll")]
        unsafe extern "system" {
            fn NtSuspendProcess(process: *mut std::ffi::c_void) -> i32;
            fn NtResumeProcess(process: *mut std::ffi::c_void) -> i32;
        }
        let h = child.as_raw_handle() as *mut std::ffi::c_void;
        // SAFETY: the handle is open as long as `child` is there.
        unsafe { if on { NtSuspendProcess(h) } else { NtResumeProcess(h) } };
    }
}

/// Like [`command`], for long work in the background: it runs at the lowest
/// priority, so it never makes the editor stutter.
pub fn background(program: impl AsRef<OsStr>) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const IDLE_PRIORITY_CLASS: u32 = 0x0000_0040;
        let mut c = Command::new(program);
        c.creation_flags(CREATE_NO_WINDOW | IDLE_PRIORITY_CLASS);
        c
    }
    #[cfg(not(windows))]
    {
        if !on_path("nice") {
            return command(program);
        }
        let mut c = command("nice");
        c.args(["-n", "10"]).arg(program);
        c
    }
}

/// Rename, with some patience: on Windows a virus scanner or the search index
/// often still has a file open that was written a moment ago.
pub fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut tries = if cfg!(windows) { 20 } else { 1 };
    loop {
        tries -= 1;
        match std::fs::rename(from, to) {
            Err(_) if tries > 0 => std::thread::sleep(std::time::Duration::from_millis(100)),
            r => return r,
        }
    }
}

/// Open a file or folder with the desktop's default app.
pub fn open(path: &Path) {
    #[cfg(windows)]
    let _ = Command::new("explorer").arg(path).spawn();
    #[cfg(target_os = "macos")]
    let _ = command("open").arg(path).spawn();
    #[cfg(target_os = "linux")]
    let _ = command("xdg-open").arg(path).spawn();
}

/// Show a file in its folder, selected.
pub fn show(path: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // (explorer has its own way with quotes)
        let _ = Command::new("explorer").raw_arg(format!("/select,\"{}\"", path.display())).spawn();
    }
    #[cfg(target_os = "macos")]
    let _ = command("open").arg("-R").arg(path).spawn();
    #[cfg(target_os = "linux")]
    {
        let path = path.to_path_buf();
        std::thread::spawn(move || {
            // the file managers of the usual desktops answer to this
            let bytes = std::os::unix::ffi::OsStrExt::as_bytes(path.as_os_str());
            let url: String = bytes.iter().map(|b| if b.is_ascii_alphanumeric() || b"/-_.~".contains(b) { (*b as char).to_string() } else { format!("%{b:02X}") }).collect();
            let mut c = command("dbus-send");
            c.args(["--session", "--print-reply", "--dest=org.freedesktop.FileManager1", "/org/freedesktop/FileManager1", "org.freedesktop.FileManager1.ShowItems"]).arg(format!("array:string:file://{url}")).arg("string:");
            if !crate::system::run(c).is_ok_and(|o| o.status.success())
                && let Some(d) = path.parent()
            {
                open(d);
            }
        });
    }
}

/// Is `bin` a program on the PATH? (On Windows `ffmpeg` also matches
/// `ffmpeg.exe`.)
pub fn on_path(bin: &str) -> bool {
    let Some(paths) = std::env::var_os("PATH") else { return false };
    std::env::split_paths(&paths).any(|d| {
        if d.join(bin).is_file() {
            return true;
        }
        cfg!(windows) && d.join(format!("{bin}.exe")).is_file()
    })
}

/// SHA-256 of a file, as lowercase hex (None if it can't be read).
pub fn sha256_file(path: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    #[test]
    fn sha256_matches_known_value() {
        let p = std::env::temp_dir().join(format!("camtux-sha-{}", std::process::id()));
        std::fs::write(&p, b"abc").unwrap();
        assert_eq!(super::sha256_file(&p).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let _ = std::fs::remove_file(&p);
    }
}
