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

/// Open a file or folder with the desktop's default app.
pub fn open(path: &Path) {
    #[cfg(windows)]
    let _ = Command::new("explorer").arg(path).spawn();
    #[cfg(not(windows))]
    let _ = command("xdg-open").arg(path).spawn();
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
