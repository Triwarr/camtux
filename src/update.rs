//! Updates: look for a newer release on GitHub, download the package that
//! matches how this CamTux was installed, check it against the release's
//! checksums and put it in place. Nothing is installed without a click.

use crate::app::App;
use eframe::egui::{self, RichText};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::Arc;
use std::time::Duration;

const API: &str = "https://api.github.com/repos/Triwarr/camtux/releases/latest";
const DOWNLOADS: &str = "https://github.com/Triwarr/camtux/releases/download/";
/// The source of a version, as plain files.
const SOURCE: &str = "https://raw.githubusercontent.com/Triwarr/camtux";
pub const PAGE: &str = "https://github.com/Triwarr/camtux/releases/latest";
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
/// The key that releases are signed with: the public half, made with
/// `tools/signing-key.sh`. (Empty: they aren't signed yet.)
const KEY: &str = include_str!("../assets/update.pub");

// ---------------------------------------------------------------- releases

#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    name: String,
    url: String,
    size: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    /// What's new, in Markdown.
    pub notes: String,
    /// The whole changelog of that version.
    pub changelog: Option<String>,
    assets: Vec<Asset>,
}

#[cfg(test)]
impl Release {
    pub fn for_test(version: &str, notes: &str, changelog: Option<String>) -> Self {
        Self { version: version.into(), notes: notes.into(), changelog, assets: vec![] }
    }
}

fn numbers(v: &str) -> Option<[u64; 3]> {
    let mut it = v.trim().trim_start_matches('v').split('.');
    let mut n = || it.next()?.parse::<u64>().ok();
    let r = [n()?, n()?, n()?];
    it.next().is_none().then_some(r)
}

/// Is version `a` newer than `b`? (Anything that isn't x.y.z isn't.)
pub fn newer(a: &str, b: &str) -> bool {
    matches!((numbers(a), numbers(b)), (Some(a), Some(b)) if a > b)
}

/// Package tests use a feed of their own; everyone else gets GitHub's.
fn test_feed() -> Option<String> {
    std::env::var_os("CAMTUX_REC_TEST")?;
    std::env::var("CAMTUX_UPDATE_URL").ok()
}

/// The key itself, without the comment above it.
fn key_in(file: &str) -> Option<&str> {
    file.lines().map(str::trim).rfind(|l| !l.is_empty() && !l.starts_with("untrusted comment"))
}

/// The key that updates must be signed with, if there is one.
fn update_key() -> Option<String> {
    match test_feed() {
        Some(_) => std::env::var("CAMTUX_UPDATE_KEY").ok(),
        None => key_in(KEY).map(str::to_string),
    }
}

/// Were these checksums signed with `key`? Whoever could put other files into
/// a release still couldn't do that.
fn check_signature(sums: &str, signature: &str, key: &str) -> Result<(), String> {
    let wrong = || "The release's signature isn't right, so it wasn't used: these files may not come from CamTux's makers. Please report this at https://github.com/Triwarr/camtux/issues.".to_string();
    let key = minisign_verify::PublicKey::from_base64(key).map_err(|_| "CamTux's own key can't be read, so the update couldn't be checked.".to_string())?;
    let sig = minisign_verify::Signature::decode(signature).map_err(|_| wrong())?;
    key.verify(sums.as_bytes(), &sig, false).map_err(|_| wrong())
}

fn parse_release(json: &str, prefix: Option<&str>) -> Result<Release, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|_| "GitHub's answer couldn't be read.".to_string())?;
    let version = v["tag_name"].as_str().unwrap_or("").trim_start_matches('v').to_string();
    if numbers(&version).is_none() {
        return Err("GitHub's answer has no version in it.".into());
    }
    let assets = v["assets"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| Some(Asset { name: x["name"].as_str()?.to_string(), url: x["browser_download_url"].as_str()?.to_string(), size: x["size"].as_u64()? }))
                // only files of this project's releases, with plain names
                .filter(|a| prefix.is_none_or(|p| a.url.starts_with(p)))
                .filter(|a| !a.name.contains(['/', '\\', ':']) && !a.name.contains(".."))
                .collect()
        })
        .unwrap_or_default();
    // the download table at the top is for the web page
    let body = v["body"].as_str().unwrap_or("").replace('\r', "");
    let notes = body.split_once("## What's new").map(|x| x.1).unwrap_or(&body).trim().to_string();
    Ok(Release { version, notes, changelog: None, assets })
}

fn curl() -> std::process::Command {
    // Windows brings its own
    let sys = std::env::var_os("SystemRoot").map(|r| Path::new(&r).join("System32").join("curl.exe")).filter(|p| cfg!(windows) && p.is_file());
    let mut c = crate::proc::command(sys.unwrap_or_else(|| "curl".into()));
    c.args(["-sSL", "--fail", "--connect-timeout", "15", "-A", concat!("CamTux/", env!("CARGO_PKG_VERSION"))]);
    if test_feed().is_none() {
        c.args(["--proto", "=https", "--proto-redir", "=https"]);
    }
    c.stdin(Stdio::null());
    c
}

fn fetch(url: &str) -> Result<String, String> {
    let out = {
        let mut c = curl();
        c.args(["--max-time", "30", "--max-filesize", "4000000"]).arg(url);
        crate::system::run(c).map_err(|_| "curl is needed to look for updates, and it isn't installed.".to_string())?
    };
    let said = String::from_utf8_lossy(&out.stderr).to_string();
    if !out.status.success() && ["403", "429"].iter().any(|n| said.contains(n)) {
        // (it counts the questions per internet address)
        return Err("GitHub gets too many questions from this internet connection right now. Try again in an hour.".into());
    }
    if !out.status.success() {
        return Err(format!("GitHub couldn't be reached.\n{}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

pub fn latest() -> Result<Release, String> {
    match test_feed() {
        Some(u) => parse_release(&fetch(&u)?, None),
        None => {
            let mut r = parse_release(&fetch(API)?, Some(DOWNLOADS))?;
            if newer(&r.version, CURRENT) {
                // (without it, the release notes have to do)
                r.changelog = fetch(&format!("{SOURCE}/v{}/CHANGELOG.md", r.version)).ok();
            }
            Ok(r)
        }
    }
}

// ---------------------------------------------------------------- how this CamTux is installed

#[derive(Clone, Debug, PartialEq)]
enum Kind {
    /// The portable Linux package: one file, replaced where it is.
    AppImage(PathBuf),
    /// Installed for this user on Linux (`~/.local/bin/camtux`).
    LinuxUser(PathBuf),
    /// Installed with the Windows installer.
    WinInstalled(PathBuf),
    /// The unzipped portable Windows package (its folder).
    WinPortable(PathBuf),
    /// CamTux.app on a Mac, in a folder where it can be replaced.
    MacApp(PathBuf),
    /// Anything else (system-wide, built by hand somewhere): the package is
    /// only downloaded.
    Other,
}

fn writable(dir: &Path) -> bool {
    let p = dir.join(format!(".camtux-write-{}", std::process::id()));
    let ok = std::fs::write(&p, b"").is_ok();
    let _ = std::fs::remove_file(p);
    ok
}

fn kind_of(exe: &Path, appimage: Option<PathBuf>, home: Option<PathBuf>, windows: bool) -> Kind {
    let Some(dir) = exe.parent() else { return Kind::Other };
    if windows {
        if dir.join("uninstall.exe").is_file() {
            return Kind::WinInstalled(exe.to_path_buf());
        }
        if dir.join("ffmpeg.exe").is_file() && writable(dir) {
            return Kind::WinPortable(dir.to_path_buf());
        }
        return Kind::Other;
    }
    if let Some(a) = appimage.filter(|a| a.is_file() && a.parent().is_some_and(writable)) {
        return Kind::AppImage(a);
    }
    if home.is_some_and(|h| h.join(".local/bin") == dir) && writable(dir) {
        return Kind::LinuxUser(exe.to_path_buf());
    }
    Kind::Other
}

fn kind() -> Kind {
    // (once: on Linux the path of a replaced program reads "… (deleted)")
    static K: std::sync::OnceLock<Kind> = std::sync::OnceLock::new();
    K.get_or_init(|| {
        let Ok(exe) = std::env::current_exe() else { return Kind::Other };
        if cfg!(target_os = "macos") {
            return bundle_of(&exe).filter(|a| mac_replaceable(a)).map(Kind::MacApp).unwrap_or(Kind::Other);
        }
        kind_of(&exe, std::env::var_os("APPIMAGE").map(PathBuf::from), dirs::home_dir(), cfg!(windows))
    })
    .clone()
}

/// The CamTux.app a program is in: CamTux.app/Contents/MacOS/camtux.
pub fn bundle_of(exe: &Path) -> Option<PathBuf> {
    let app = exe.parent()?.parent()?.parent()?;
    app.extension().is_some_and(|e| e == "app").then(|| app.to_path_buf())
}

/// Can this CamTux.app be replaced where it is? (Not on its disk image, nor
/// where macOS runs a freshly downloaded one from: a hidden, read-only copy.)
fn mac_replaceable(app: &Path) -> bool {
    !app.starts_with("/Volumes") && !app.components().any(|c| c.as_os_str() == "AppTranslocation") && app.parent().is_some_and(writable)
}

fn mac_package(v: &str) -> String {
    format!("CamTux-{v}-macos.dmg")
}

fn asset_name(k: &Kind, v: &str) -> String {
    match k {
        Kind::AppImage(_) => format!("CamTux-{v}-x86_64.AppImage"),
        Kind::LinuxUser(_) => format!("camtux-{v}-linux-x86_64.tar.gz"),
        Kind::WinInstalled(_) => format!("CamTux-{v}-windows-x64-setup.exe"),
        Kind::WinPortable(_) => format!("CamTux-{v}-windows-x64-portable.zip"),
        Kind::MacApp(_) => mac_package(v),
        Kind::Other if cfg!(target_os = "macos") => mac_package(v),
        Kind::Other if cfg!(windows) => format!("CamTux-{v}-windows-x64-setup.exe"),
        Kind::Other => format!("camtux-{v}-linux-x86_64.tar.gz"),
    }
}

// ---------------------------------------------------------------- download and install

/// What is left to do once the update is downloaded.
#[derive(Clone, Debug, PartialEq)]
pub enum Ready {
    /// In place: start this program again.
    Restart(PathBuf),
    /// Run this installer once CamTux has closed (it starts CamTux again).
    Setup(PathBuf),
    /// Only downloaded.
    Saved(PathBuf),
}

#[derive(Default)]
struct Progress {
    done: AtomicU64,
    cancel: AtomicBool,
}

fn expected_sum(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|l| {
        let (sum, n) = l.split_once(char::is_whitespace)?;
        (n.trim().trim_start_matches('*') == name && sum.len() == 64).then(|| sum.to_lowercase())
    })
}

fn download(a: &Asset, to: &Path, pr: &Progress) -> Result<(), String> {
    let mut c = curl();
    // give up when it stalls, not when it is slow
    c.args(["--speed-limit", "1000", "--speed-time", "45", "--retry", "2", "-o"]).arg(to).arg(&a.url).stderr(Stdio::piped());
    let mut child = crate::system::spawn_helper(c).map_err(|e| format!("curl couldn't be started: {e}"))?;
    loop {
        if pr.cancel.load(Ordering::SeqCst) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("cancelled".into());
        }
        pr.done.store(std::fs::metadata(to).map(|m| m.len()).unwrap_or(0), Ordering::Relaxed);
        match child.try_wait() {
            Ok(Some(s)) if s.success() => return Ok(()),
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                let mut e = String::new();
                if let Some(mut s) = child.stderr.take() {
                    let _ = std::io::Read::read_to_string(&mut s, &mut e);
                }
                return Err(format!("The download failed.\n{}", e.trim()));
            }
        }
    }
}

fn get(rel: &Release, k: &Kind, pr: &Progress) -> Result<Ready, String> {
    let name = asset_name(k, &rel.version);
    let find = |n: &str| rel.assets.iter().find(|a| a.name == n).ok_or_else(|| format!("The release has no {n}."));
    let asset = find(&name)?;
    let sums = fetch(&find("SHA256SUMS.txt")?.url)?;
    if let Some(key) = update_key() {
        let s = find("SHA256SUMS.txt.minisig").map_err(|_| "This release isn't signed, so it wasn't used. Try again later, or look at the release's page.".to_string())?;
        check_signature(&sums, &fetch(&s.url)?, &key)?;
    }
    let sum = expected_sum(&sums, &name).ok_or("The release has no checksum for this package, so it wasn't used.")?;
    // next to where it goes when it is moved there, so that is instant
    let dir = match k {
        Kind::AppImage(p) => p.parent().map(Path::to_path_buf).unwrap_or_default(),
        Kind::WinPortable(d) => d.clone(),
        Kind::Other => dirs::download_dir().or_else(dirs::home_dir).unwrap_or_else(std::env::temp_dir),
        _ => crate::media::system_cache_dir(),
    };
    let part = dir.join(format!(".{name}.{}.part", std::process::id()));
    let r = download(asset, &part, pr).and_then(|()| {
        if crate::proc::sha256_file(&part).as_deref() != Some(sum.as_str()) {
            return Err("The downloaded file doesn't match the release's checksum, so it was thrown away. Try again later.".into());
        }
        install(k, &part, &dir.join(&name))
    });
    let _ = std::fs::remove_file(&part);
    r
}

/// A file that comes with this version's release, checked like an update.
pub fn extra(name: &str, to: &Path) -> Result<(), String> {
    let from = test_feed().map_or_else(|| format!("{DOWNLOADS}v{CURRENT}/"), |u| u.trim_end_matches("latest").to_string());
    let sums = fetch(&format!("{from}SHA256SUMS.txt")).map_err(|e| if e.contains("404") { format!("CamTux {CURRENT} has no download page (yet).") } else { e })?;
    if let Some(key) = update_key() {
        check_signature(&sums, &fetch(&format!("{from}SHA256SUMS.txt.minisig"))?, &key)?;
    }
    let sum = expected_sum(&sums, name).ok_or("This version's release doesn't have it. Update CamTux, and try again.")?;
    let part = to.with_extension("part");
    let mut c = curl();
    c.args(["--max-time", "600", "-o"]).arg(&part).arg(format!("{from}{name}"));
    let out = crate::system::run(c).map_err(|e| e.to_string())?;
    let r = if !out.status.success() {
        Err(format!("The download failed.\n{}", String::from_utf8_lossy(&out.stderr).trim()))
    } else if crate::proc::sha256_file(&part).as_deref() != Some(sum.as_str()) {
        Err("The downloaded file doesn't match the release's checksum, so it was thrown away. Try again later.".into())
    } else {
        crate::proc::rename(&part, to).map(|_| ()).map_err(|e| e.to_string())
    };
    let _ = std::fs::remove_file(&part);
    r
}

fn say(what: &str) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{what}: {e}")
}

/// Put the checked download in place.
fn install(k: &Kind, part: &Path, named: &Path) -> Result<Ready, String> {
    match k {
        Kind::AppImage(p) => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(part, std::fs::Permissions::from_mode(0o755)).map_err(say("The new AppImage couldn't be made executable"))?;
            }
            // under the same name, so menu entries and shortcuts keep working
            crate::proc::rename(part, p).map_err(say("The AppImage couldn't be replaced"))?;
            Ok(Ready::Restart(p.clone()))
        }
        Kind::LinuxUser(exe) => {
            let tmp = unpack(part, &crate::media::system_cache_dir())?;
            let script = only_dir(&tmp).map(|d| d.join("install.sh")).filter(|s| s.is_file());
            let r = match script {
                Some(s) => match crate::proc::command("bash").arg(s).stdin(Stdio::null()).output() {
                    Ok(o) if o.status.success() => Ok(Ready::Restart(exe.clone())),
                    Ok(o) => Err(format!("The installer failed.\n{}", String::from_utf8_lossy(&o.stderr).trim())),
                    Err(e) => Err(format!("The installer couldn't be started: {e}")),
                },
                None => Err("The package has no installer in it.".into()),
            };
            let _ = std::fs::remove_dir_all(&tmp);
            r
        }
        Kind::WinInstalled(_) => {
            let _ = std::fs::remove_file(named);
            crate::proc::rename(part, named).map_err(say("The installer couldn't be saved"))?;
            Ok(Ready::Setup(named.to_path_buf()))
        }
        Kind::WinPortable(dir) => {
            let tmp = unpack(part, dir)?;
            let r = match only_dir(&tmp).filter(|d| d.join("camtux.exe").is_file()) {
                Some(new) => swap_in(&new, dir).map(|()| Ready::Restart(dir.join("camtux.exe"))),
                None => Err("The package has no camtux.exe in it.".into()),
            };
            let _ = std::fs::remove_dir_all(&tmp);
            r
        }
        Kind::MacApp(app) => install_mac(part, app).map(|()| Ready::Restart(app.clone())),
        Kind::Other => {
            let _ = std::fs::remove_file(named);
            crate::proc::rename(part, named).map_err(say("The download couldn't be saved"))?;
            Ok(Ready::Saved(named.to_path_buf()))
        }
    }
}

/// Copy CamTux.app from the disk image `dmg` over `app`.
fn install_mac(dmg: &Path, app: &Path) -> Result<(), String> {
    let id = std::process::id();
    let quiet = |mut c: std::process::Command| c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    let mount = std::env::temp_dir().join(format!("camtux-update-{id}"));
    std::fs::create_dir_all(&mount).map_err(say("The update couldn't be opened"))?;
    let mut c = crate::proc::command("hdiutil");
    c.args(["attach", "-nobrowse", "-readonly", "-noverify", "-noautoopen", "-mountpoint"]).arg(&mount).arg(dmg);
    if !quiet(c) {
        let _ = std::fs::remove_dir(&mount);
        return Err("The update couldn't be opened.".into());
    }
    // next to the old one first, so that changing places takes no time
    let dir = app.parent().map(Path::to_path_buf).unwrap_or_default();
    let (new, old) = (dir.join(format!(".CamTux-new-{id}.app")), dir.join(format!(".CamTux-old-{id}.app")));
    let mut c = crate::proc::command("ditto");
    c.arg(mount.join("CamTux.app")).arg(&new);
    let copied = quiet(c) && new.join("Contents/MacOS/camtux").is_file();
    let mut c = crate::proc::command("hdiutil");
    c.args(["detach", "-force"]).arg(&mount);
    let _ = quiet(c);
    let _ = std::fs::remove_dir(&mount);
    let r = if copied {
        std::fs::rename(app, &old).map_err(say("CamTux.app couldn't be replaced")).and_then(|()| {
            std::fs::rename(&new, app).map_err(|e| {
                let _ = std::fs::rename(&old, app);
                format!("CamTux.app couldn't be replaced: {e}")
            })
        })
    } else {
        Err("The update couldn't be copied.".into())
    };
    let _ = std::fs::remove_dir_all(&new);
    // (this program goes on running from the old one's open file)
    let _ = std::fs::remove_dir_all(&old);
    r
}

/// Unpack a .tar.gz or .zip into a new folder inside `dir`.
fn unpack(pkg: &Path, dir: &Path) -> Result<PathBuf, String> {
    let to = dir.join(format!(".camtux-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&to);
    std::fs::create_dir_all(&to).map_err(say("The update couldn't be unpacked"))?;
    // Windows' own tar reads zip files (another one on the PATH may not)
    let sys = std::env::var_os("SystemRoot").map(|r| Path::new(&r).join("System32").join("tar.exe")).filter(|p| cfg!(windows) && p.is_file());
    let mut c = crate::proc::command(sys.unwrap_or_else(|| "tar".into()));
    c.arg("-xf").arg(pkg).arg("-C").arg(&to);
    if !cfg!(windows) {
        c.arg("--no-same-owner");
    }
    let ok = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    if !ok {
        let _ = std::fs::remove_dir_all(&to);
        return Err("The update couldn't be unpacked.".into());
    }
    Ok(to)
}

fn only_dir(d: &Path) -> Option<PathBuf> {
    std::fs::read_dir(d).ok()?.flatten().map(|e| e.path()).find(|p| p.is_dir())
}

const OLD: &str = "camtux-old";

/// Replace the files in `dir` by those in `new`. Programs that are running
/// can't be overwritten on Windows, but they can be renamed: the old ones
/// step aside and are deleted at the next start. All or nothing.
fn swap_in(new: &Path, dir: &Path) -> Result<(), String> {
    let files: Vec<PathBuf> = std::fs::read_dir(new).map_err(say("The update couldn't be read"))?.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    let mut done: Vec<(PathBuf, Option<PathBuf>)> = vec![];
    for f in files {
        let Some(name) = f.file_name() else { continue };
        let target = dir.join(name);
        let step = || -> std::io::Result<Option<PathBuf>> {
            let mut aside = None;
            if target.exists() {
                let old = dir.join(format!("{}.{}.{OLD}", name.to_string_lossy(), std::process::id()));
                let _ = std::fs::remove_file(&old);
                crate::proc::rename(&target, &old)?;
                aside = Some(old);
            }
            if let Err(e) = crate::proc::rename(&f, &target) {
                if let Some(o) = &aside {
                    let _ = std::fs::rename(o, &target);
                }
                return Err(e);
            }
            Ok(aside)
        };
        match step() {
            Ok(aside) => done.push((target, aside)),
            Err(e) => {
                for (target, aside) in done.into_iter().rev() {
                    let _ = std::fs::remove_file(&target);
                    if let Some(o) = aside {
                        let _ = std::fs::rename(o, target);
                    }
                }
                return Err(format!("The files couldn't be replaced, so nothing was changed: {e}"));
            }
        }
    }
    Ok(())
}

/// Delete what an earlier update left (old programs, its installer).
pub fn clean_up() {
    if cfg!(windows)
        && let Some(d) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf))
    {
        clean_dir(&d, |n| n.ends_with(&format!(".{OLD}")));
    }
    // (one for a newer version may be waiting for its turn)
    clean_dir(&crate::media::system_cache_dir(), |n| n.strip_prefix("CamTux-").and_then(|n| n.strip_suffix("-windows-x64-setup.exe")).is_some_and(|v| !newer(v, CURRENT)));
}

fn clean_dir(d: &Path, which: impl Fn(&str) -> bool) {
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        if which(&e.file_name().to_string_lossy()) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Start the updated CamTux, or the installer that brings it. Called as the
/// last thing before this one ends.
pub fn hand_over(r: &Ready, open: Option<&Path>) {
    let mut c = match r {
        Ready::Restart(app) if app.extension().is_some_and(|e| e == "app") => {
            let mut c = crate::proc::command("open");
            // (a file goes along the way the Finder hands it over)
            c.args(["-n", "--env", "CAMTUX_RESTARTED=1", "-a"]).arg(app).args(open);
            c
        }
        Ready::Restart(exe) => {
            let mut c = crate::proc::command(exe);
            c.args(open).env("CAMTUX_RESTARTED", "1");
            c
        }
        Ready::Setup(s) => {
            // (the installer opens it again: see its "Restart" section)
            if let (Some(p), Some(d)) = (open, std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf))) {
                let text: Vec<u8> = format!("\u{feff}{}", p.display()).encode_utf16().flat_map(u16::to_le_bytes).collect();
                let _ = std::fs::write(d.join("reopen.txt"), text);
            }
            let mut c = crate::proc::command(s);
            c.args(["/S", "/UPDATE"]);
            c
        }
        Ready::Saved(_) => return,
    };
    let _ = c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
}

/// `camtux --update`: the same without a window. Returns the exit code.
pub fn update_main() -> i32 {
    let r = latest().and_then(|rel| {
        if !newer(&rel.version, CURRENT) {
            println!("CamTux {CURRENT} is the latest version.");
            return Ok(());
        }
        println!("Downloading CamTux {}…", rel.version);
        match get(&rel, &kind(), &Progress::default())? {
            Ready::Restart(p) => println!("Updated {}", p.display()),
            Ready::Saved(p) => println!("Downloaded {}", p.display()),
            s @ Ready::Setup(_) => {
                println!("Installing…");
                hand_over(&s, None);
            }
        }
        Ok(())
    });
    match r {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}

// ---------------------------------------------------------------- settings

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Prefs {
    /// Look for updates when CamTux starts.
    pub at_start: bool,
    /// A version the user doesn't want to be asked about.
    pub skip: String,
}

impl Default for Prefs {
    fn default() -> Self {
        Self { at_start: true, skip: String::new() }
    }
}

fn prefs_file() -> PathBuf {
    crate::extras::config_dir().join("updates.json")
}

impl Prefs {
    fn load() -> Self {
        std::fs::read_to_string(prefs_file()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }
    pub fn save(&self) {
        let _ = std::fs::write(prefs_file(), serde_json::to_string(self).unwrap_or_default());
    }
}

// ---------------------------------------------------------------- in the app

/// The button that opens the changelog.
const CHANGES: &str = "📖  Changelog";

enum State {
    Idle,
    /// Asked for from the menu (or quietly at startup).
    Checking(Receiver<Result<Release, String>>),
    UpToDate,
    Available,
    Loading(Arc<Progress>, u64, Receiver<Result<Ready, String>>),
    Ready(Ready),
    Failed(String),
}

pub struct Updater {
    pub prefs: Prefs,
    state: State,
    release: Option<Release>,
    /// The window is open.
    show: bool,
    /// Close CamTux and hand over to the update.
    pub restart: bool,
}

impl Updater {
    /// `look`: check now, if the user hasn't switched that off.
    pub fn new(ctx: &egui::Context, look: bool) -> Self {
        let mut u = Self { prefs: if look { Prefs::load() } else { Prefs::default() }, state: State::Idle, release: None, show: false, restart: false };
        if look {
            std::thread::spawn(clean_up);
            let _ = kind(); // while the program is still where it was started
            if u.prefs.at_start {
                u.check(ctx);
            }
        }
        u
    }

    fn check(&mut self, ctx: &egui::Context) {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(latest());
            ctx.request_repaint();
        });
        self.state = State::Checking(rx);
    }

    /// The menu's button.
    pub fn open(&mut self, ctx: &egui::Context) {
        self.show = true;
        match self.state {
            State::Idle | State::UpToDate | State::Failed(_) => self.check(ctx),
            _ => {}
        }
    }

    /// Is the window open?
    pub fn shown(&self) -> bool {
        self.show
    }

    /// The same as Later.
    pub fn hide(&mut self) {
        self.show = false;
    }

    /// The newer version that was found.
    pub fn found(&self) -> Option<&Release> {
        self.release.as_ref()
    }

    pub fn menu_label(&self) -> String {
        match (&self.state, &self.release) {
            (State::Ready(Ready::Restart(_) | Ready::Setup(_)), Some(r)) => format!("⟳  Restart to update to {}…", r.version),
            (State::Available | State::Loading(..), Some(r)) => format!("⬇  Download CamTux {}…", r.version),
            _ => "⬇  Look for updates…".into(),
        }
    }

    /// What to start when CamTux closes to update.
    pub fn handover(&self) -> Option<&Ready> {
        match &self.state {
            State::Ready(r) if self.restart => Some(r),
            _ => None,
        }
    }

    fn poll(&mut self) {
        match &self.state {
            State::Checking(rx) => {
                let Ok(r) = rx.try_recv() else { return };
                self.checked(r);
            }
            State::Loading(_, _, rx) => {
                let Ok(r) = rx.try_recv() else { return };
                self.state = match r {
                    Ok(Ready::Saved(p)) => {
                        if let Some(d) = p.parent() {
                            crate::proc::open(d);
                        }
                        State::Ready(Ready::Saved(p))
                    }
                    Ok(r) => State::Ready(r),
                    Err(e) if e == "cancelled" => State::Available,
                    Err(e) => State::Failed(e),
                };
                self.show |= !matches!(self.state, State::Available);
            }
            _ => {}
        }
    }

    fn checked(&mut self, r: Result<Release, String>) {
        self.state = match r {
            Ok(rel) if newer(&rel.version, CURRENT) => {
                // at startup: ask, unless this one was skipped
                self.show |= rel.version != self.prefs.skip;
                self.release = Some(rel);
                State::Available
            }
            Ok(_) => State::UpToDate,
            // offline at startup is nobody's problem (the window is closed)
            Err(e) => State::Failed(e),
        };
    }

    fn load(&mut self, ctx: &egui::Context) {
        let Some(rel) = self.release.clone() else { return };
        let k = kind();
        let name = asset_name(&k, &rel.version);
        let size = rel.assets.iter().find(|a| a.name == name).map(|a| a.size).unwrap_or(0);
        let pr = Arc::new(Progress::default());
        let (tx, rx) = channel();
        let (p2, ctx) = (pr.clone(), ctx.clone());
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| get(&rel, &k, &p2))).unwrap_or_else(|_| Err("The update failed.".into()));
            let _ = tx.send(r);
            ctx.request_repaint();
        });
        self.state = State::Loading(pr, size, rx);
    }

    /// CamTux closes: stop a download that is still running.
    pub fn stop(&self) {
        if let State::Loading(p, _, _) = &self.state {
            p.cancel.store(true, Ordering::SeqCst);
        }
    }
}

impl App {
    /// Close CamTux to finish the update.
    fn restart_for_update(&mut self, ctx: &egui::Context) {
        // (a cleaning program may have taken the installer away meanwhile)
        if let State::Ready(Ready::Setup(s)) = &self.updater.state
            && !s.is_file()
        {
            self.updater.load(ctx);
            return;
        }
        if self.exporting() {
            self.status = "The update can start when the export is done.".into();
            return;
        }
        self.updater.restart = true;
        // the normal way out: it finishes recordings and asks about changes
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    pub fn update_window(&mut self, ctx: &egui::Context) {
        self.updater.poll();
        // never over a recording or another question
        let busy = self.recording_busy() || self.narration.is_some() || self.asking();
        if !self.updater.show || busy {
            return;
        }
        #[derive(PartialEq)]
        enum Do {
            Nothing,
            Close,
            Load,
            Skip,
            Cancel,
            Restart,
            Page,
            Changes,
        }
        let mut act = Do::Nothing;
        egui::Window::new("Update CamTux").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.set_width(440.0);
            let version = self.updater.release.as_ref().map(|r| r.version.clone()).unwrap_or_default();
            match &self.updater.state {
                State::Idle | State::Checking(_) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Looking for a newer version…");
                    });
                    if ui.button("Close").clicked() {
                        act = Do::Close;
                    }
                }
                State::UpToDate => {
                    ui.label(format!("You have the latest version, {CURRENT}."));
                    ui.horizontal(|ui| {
                        if ui.button("OK").clicked() {
                            act = Do::Close;
                        }
                        if ui.button(CHANGES).clicked() {
                            act = Do::Changes;
                        }
                    });
                }
                State::Available => {
                    ui.label(RichText::new(format!("CamTux {version} is available")).size(16.0).strong());
                    ui.label(RichText::new(format!("You have {CURRENT}.")).weak());
                    if let Some(r) = &self.updater.release
                        && !r.notes.is_empty()
                    {
                        ui.add_space(4.0);
                        egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            crate::changelog::show_notes(ui, &r.notes);
                        });
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.add(crate::theme::primary("⬇  Update")).clicked() {
                            act = Do::Load;
                        }
                        if ui.button("Later").clicked() {
                            act = Do::Close;
                        }
                        if ui.button("Skip this version").on_hover_text("Don't ask about it again (the Help menu still has it)").clicked() {
                            act = Do::Skip;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button(CHANGES).on_hover_text("What changed in every version").clicked() {
                                act = Do::Changes;
                            }
                        });
                    });
                }
                State::Loading(p, size, _) => {
                    let done = p.done.load(Ordering::Relaxed);
                    let frac = if *size > 0 { (done as f32 / *size as f32).min(1.0) } else { 0.0 };
                    ui.label(if done < *size { format!("Downloading CamTux {version}…") } else { "Checking and installing…".into() });
                    ui.add(egui::ProgressBar::new(frac).text(format!("{:.0} of {:.0} MB", done as f64 / 1e6, *size as f64 / 1e6)));
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            act = Do::Cancel;
                        }
                        if ui.button("Hide").on_hover_text("Keep working; CamTux says when it's ready").clicked() {
                            act = Do::Close;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button(CHANGES).clicked() {
                                act = Do::Changes;
                            }
                        });
                    });
                    ui.ctx().request_repaint_after(Duration::from_millis(100));
                }
                State::Ready(Ready::Saved(p)) => {
                    ui.label(format!("CamTux {version} is downloaded:"));
                    ui.label(RichText::new(p.display().to_string()).monospace().size(11.0));
                    ui.label(if cfg!(windows) { "Close CamTux and run it to update." } else if cfg!(target_os = "macos") { "Close CamTux, open the disk image and drag CamTux to Applications." } else { "This CamTux isn't installed in your home folder, so it can't replace itself: unpack the package and run ./install.sh (with sudo and --system for a system-wide CamTux)." });
                    if ui.button("OK").clicked() {
                        act = Do::Close;
                    }
                }
                State::Ready(r) => {
                    ui.label(RichText::new(format!("CamTux {version} is ready")).size(16.0).strong());
                    ui.label("Restart CamTux to use it. You're asked to save your project first if it has changes.");
                    if matches!(r, Ready::Setup(_)) {
                        ui.label(RichText::new("CamTux closes, installs the update and opens again by itself. That takes about half a minute.").weak());
                    }
                    ui.horizontal(|ui| {
                        if ui.add(crate::theme::primary("⟳  Restart now")).clicked() {
                            act = Do::Restart;
                        }
                        if ui.button("Later").clicked() {
                            act = Do::Close;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button(CHANGES).clicked() {
                                act = Do::Changes;
                            }
                        });
                    });
                }
                State::Failed(e) => {
                    ui.label(e);
                    ui.horizontal(|ui| {
                        if ui.button("Open the download page").clicked() {
                            act = Do::Page;
                        }
                        if ui.button("Close").clicked() {
                            act = Do::Close;
                        }
                    });
                }
            }
        });
        match act {
            Do::Nothing => {}
            Do::Close => self.updater.show = false,
            Do::Load => self.updater.load(ctx),
            Do::Skip => {
                self.updater.prefs.skip = self.updater.release.as_ref().map(|r| r.version.clone()).unwrap_or_default();
                self.updater.prefs.save();
                self.updater.show = false;
            }
            Do::Changes => self.open_changelog(),
            Do::Cancel => self.updater.stop(),
            Do::Restart => self.restart_for_update(ctx),
            Do::Page => {
                ctx.open_url(egui::OpenUrl::new_tab(PAGE));
                self.updater.show = false;
            }
        }
    }

    /// The update entries of the Help menu.
    pub fn update_menu(&mut self, ui: &mut egui::Ui) {
        // (its window waits for these: better to say so than to do nothing)
        let waits = if self.recording_busy() || self.narration.is_some() {
            Some("Not during a recording: stop it first")
        } else if self.asking() {
            Some("Answer the question in the window first")
        } else {
            None
        };
        if ui.add_enabled(waits.is_none(), egui::Button::new(self.updater.menu_label())).on_hover_text(format!("Get the newest CamTux from GitHub. This is {CURRENT}.")).on_disabled_hover_text(waits.unwrap_or_default()).clicked() {
            let ctx = ui.ctx().clone();
            self.updater.open(&ctx);
            ui.close();
        }
        if ui.checkbox(&mut self.updater.prefs.at_start, "Look for updates at startup").changed() {
            self.updater.prefs.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("camtux-upd-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert!(newer("0.10.0", "0.9.1") && newer("v1.0.0", "0.99.99") && newer("0.10.2", "0.10.1"));
        assert!(!newer("0.9.1", "0.10.0") && !newer("0.10.0", "0.10.0"));
        assert!(!newer("latest", "0.1.0") && !newer("1.0.0-beta", "0.1.0") && !newer("", "0.1.0"));
    }

    #[test]
    fn only_this_projects_files_are_accepted() {
        let j = r###"{"tag_name":"v9.1.0","body":"## Downloads\n| table |\n\n## What's new\n\n**Fast** things","assets":[
            {"name":"CamTux-9.1.0-x86_64.AppImage","size":5,"browser_download_url":"https://github.com/Triwarr/camtux/releases/download/v9.1.0/CamTux-9.1.0-x86_64.AppImage"},
            {"name":"SHA256SUMS.txt","size":5,"browser_download_url":"https://evil.example/SHA256SUMS.txt"},
            {"name":"../x","size":5,"browser_download_url":"https://github.com/Triwarr/camtux/releases/download/v9.1.0/x"}]}"###;
        let r = parse_release(j, Some(DOWNLOADS)).unwrap();
        assert_eq!((r.version.as_str(), r.notes.as_str(), r.assets.len()), ("9.1.0", "**Fast** things", 1));
        assert!(parse_release("{}", None).is_err() && parse_release("<html>", None).is_err());
        let s = format!("{}  a.zip\n{} *b.exe\nshort  c\n", "A".repeat(64), "b".repeat(64));
        assert_eq!(expected_sum(&s, "a.zip"), Some("a".repeat(64)));
        assert_eq!(expected_sum(&s, "b.exe"), Some("b".repeat(64)));
        assert!(expected_sum(&s, "c").is_none() && expected_sum(&s, "zip").is_none());
    }

    /// Only what was signed with the right key is taken, unchanged.
    #[test]
    fn updates_have_to_be_signed() {
        // (made with `minisign`, with a key that was thrown away)
        const TEST_KEY: &str = "RWTyo5kpi3RbJXBLq71Kiy+hu57DQkpW6RYDBOu6msE0AGfyqjTKyaFK";
        const SUMS: &str = "2d711642b726b04401627ca9fbac32f5c8530fb1903cc4db02258717921a4881  camtux-999.0.0-linux-x86_64.tar.gz\n";
        const SIG: &str = "untrusted comment: signature from minisign secret key\nRUTyo5kpi3RbJRijJwBhwzdkJCfRxbZTfwaeAANgct4u6TtE0S5aj6JXDNKlr7VPQBfCvYZG4XKOxa5ss1aibW+y2+NkwPfAjQI=\ntrusted comment: CamTux 999.0.0\n6WidQCyyqzDgHkR8nF2cWoVKVjY7geloteL/rEZ7GXdq4+Jnm1knIwmmHTo7DtgSTltvT6/EV9vz/y5MLxsuAA==\n";
        assert!(check_signature(SUMS, SIG, TEST_KEY).is_ok());
        assert!(check_signature(&SUMS.replace("2d71", "2d72"), SIG, TEST_KEY).unwrap_err().contains("isn't right"));
        assert!(check_signature(SUMS, &SIG.replace("CamTux 999.0.0", "CamTux 999.0.1"), TEST_KEY).is_err());
        assert!(check_signature(SUMS, "", TEST_KEY).is_err() && check_signature(SUMS, "<html>", TEST_KEY).is_err());
        let other = "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";
        assert!(check_signature(SUMS, SIG, other).is_err());
        // the keys that minisign makes since version 2 (this one was thrown away, too)
        const NEW_KEY: &str = "U0wjjLpo2ejkUvR0w1EhnQ4emmYFLotP4JnXN6GD7LnG88Y21b/jwrqT";
        const NEW_SIG: &str = include_str!("update_test.minisig");
        assert_eq!(check_signature(SUMS, NEW_SIG, NEW_KEY), Ok(()));
        assert!(check_signature(&SUMS.replace("2d71", "2d72"), NEW_SIG, NEW_KEY).is_err() && check_signature(SUMS, &NEW_SIG.replace("CamTux 999.0.0", "CamTux 999.0.1"), NEW_KEY).is_err());
        assert!(check_signature(SUMS, NEW_SIG, TEST_KEY).is_err() && check_signature(SUMS, SIG, NEW_KEY).is_err());
        // the key that is built in is either none or a proper one
        assert_eq!(key_in(""), None);
        assert_eq!(key_in(&format!("untrusted comment: x\n{TEST_KEY}\n")), Some(TEST_KEY));
        if let Some(k) = key_in(KEY) {
            assert!(minisign_verify::PublicKey::from_base64(k).is_ok(), "assets/update.pub isn't a key");
        }
    }

    #[test]
    fn it_knows_how_it_was_installed() {
        let d = dir("kind");
        let w = d.join("win");
        std::fs::create_dir_all(&w).unwrap();
        let exe = w.join("camtux.exe");
        assert_eq!(kind_of(&exe, None, None, true), Kind::Other);
        std::fs::write(w.join("ffmpeg.exe"), "x").unwrap();
        assert_eq!(kind_of(&exe, None, None, true), Kind::WinPortable(w.clone()));
        std::fs::write(w.join("uninstall.exe"), "x").unwrap();
        assert_eq!(kind_of(&exe, None, None, true), Kind::WinInstalled(exe));
        let b = d.join(".local/bin");
        std::fs::create_dir_all(&b).unwrap();
        assert_eq!(kind_of(&b.join("camtux"), None, Some(d.clone()), false), Kind::LinuxUser(b.join("camtux")));
        assert_eq!(kind_of(Path::new("/usr/bin/camtux"), None, Some(d.clone()), false), Kind::Other);
        let a = d.join("My.AppImage");
        std::fs::write(&a, "x").unwrap();
        assert_eq!(kind_of(Path::new("/tmp/.mount/usr/bin/camtux"), Some(a.clone()), Some(d.clone()), false), Kind::AppImage(a));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn swapping_files_is_all_or_nothing() {
        let d = dir("swap");
        let (new, old) = (d.join("new"), d.join("old"));
        std::fs::create_dir_all(&new).unwrap();
        std::fs::create_dir_all(&old).unwrap();
        for n in ["a", "b", "c"] {
            std::fs::write(new.join(n), "new").unwrap();
            std::fs::write(old.join(n), "old").unwrap();
        }
        std::fs::write(old.join("mine.txt"), "keep").unwrap();
        swap_in(&new, &old).unwrap();
        let read = |n: &str| std::fs::read_to_string(old.join(n)).unwrap();
        assert!(["a", "b", "c"].iter().all(|n| read(n) == "new") && read("mine.txt") == "keep");
        clean_dir(&old, |n| n.ends_with(&format!(".{OLD}")));
        assert_eq!(std::fs::read_dir(&old).unwrap().count(), 4);
        // one file can't step aside: everything is as before
        for n in ["a", "b", "c"] {
            std::fs::write(new.join(n), "newer").unwrap();
        }
        let blocked = old.join(format!("b.{}.{OLD}", std::process::id()));
        std::fs::create_dir_all(blocked.join("x")).unwrap();
        assert!(swap_in(&new, &old).is_err());
        assert!(["a", "b", "c"].iter().all(|n| read(n) == "new"), "half an update");
        let _ = std::fs::remove_dir_all(&d);
    }

    fn rel(v: &str) -> Release {
        Release { version: v.into(), notes: String::new(), changelog: None, assets: vec![] }
    }

    #[test]
    fn it_asks_about_new_versions_only() {
        let ctx = egui::Context::default();
        let mut u = Updater::new(&ctx, false);
        u.checked(Ok(rel(CURRENT)));
        assert!(!u.show && matches!(u.state, State::UpToDate));
        u.checked(Err("offline".into()));
        assert!(!u.show, "being offline at startup isn't worth a window");
        u.checked(Ok(rel("999.0.0")));
        assert!(u.show && u.menu_label().contains("999.0.0"));
        // skipped: quiet at startup, still in the menu
        let mut u = Updater::new(&ctx, false);
        u.prefs.skip = "999.0.0".into();
        u.checked(Ok(rel("999.0.0")));
        assert!(!u.show);
        u.open(&ctx);
        assert!(u.show && matches!(u.state, State::Available));
        // an older settings file keeps working
        assert_eq!(serde_json::from_str::<Prefs>("{}").unwrap(), Prefs::default());
        // nothing is handed over unless a restart was asked for
        u.state = State::Ready(Ready::Restart("/x".into()));
        assert!(u.handover().is_none());
        u.restart = true;
        assert!(u.handover().is_some());
    }
}
