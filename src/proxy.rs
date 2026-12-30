//! Preview copies ("proxies"): small versions of the project's videos that
//! are quick to jump around in. A recording or camera file only has a key
//! frame every few seconds, so showing one frame of it can mean decoding
//! hundreds; a preview copy has one every few frames.
//!
//! Only the editor's preview uses them. Export, exact stills and every
//! analysis read the original. They are built in the background at low
//! priority, kept in the cache folder, and rebuilt when missing.

use crate::media;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

/// Preview copies are at most this wide.
pub const MAX_W: u32 = 1280;
/// Videos shorter than this are quick enough as they are.
const MIN_SECS: f64 = 2.0;
/// Preview copies not used for this long are deleted…
const MAX_AGE: Duration = Duration::from_secs(30 * 24 * 3600);
/// …and the least recently used ones when all of them take more than this.
const MAX_BYTES: u64 = 10 << 30;
/// Key frame distance, in frames.
const GOP: u32 = 12;

#[derive(Clone, Debug, PartialEq)]
pub struct Proxy {
    pub path: PathBuf,
    pub w: u32,
    pub h: u32,
}

#[derive(Clone, PartialEq)]
enum State {
    Queued,
    Ready(Proxy),
    /// Not possible (or not useful) for this file: use the original.
    No,
}

/// What identifies a version of a source file.
type Stamp = (u64, Option<SystemTime>);

#[derive(Default)]
struct Shared {
    known: HashMap<PathBuf, (Stamp, State)>,
    queue: Vec<PathBuf>,
    started: bool,
}

fn shared() -> &'static (Mutex<Shared>, Condvar) {
    static S: OnceLock<(Mutex<Shared>, Condvar)> = OnceLock::new();
    S.get_or_init(Default::default)
}

fn lock() -> std::sync::MutexGuard<'static, Shared> {
    shared().0.lock().unwrap_or_else(|e| e.into_inner())
}

/// No new preview copy is started while this is set (a recording needs the
/// processor).
static HOLD: AtomicBool = AtomicBool::new(false);
static QUIT: AtomicBool = AtomicBool::new(false);
/// Preview copies queued or being built.
static BUSY: AtomicUsize = AtomicUsize::new(0);
/// Goes up with every file dealt with.
#[cfg(test)]
static READY: AtomicUsize = AtomicUsize::new(0);
/// 0..=1000 for the one being built.
static PROGRESS: AtomicUsize = AtomicUsize::new(0);

pub fn hold(on: bool) {
    if HOLD.swap(on, Ordering::SeqCst) != on {
        shared().1.notify_all();
        // one that is running stops, and is made again afterwards
        if on
            && let Ok(mut c) = current().lock()
            && let Some((ch, _)) = c.as_mut()
        {
            let _ = ch.kill();
        }
    }
}

/// The one being built stands still while this is set (something plays, and
/// decoding that needs the processor), and goes on after that.
static REST: AtomicBool = AtomicBool::new(false);

pub fn rest(on: bool) {
    if REST.swap(on, Ordering::SeqCst) != on
        && let Ok(c) = current().lock()
        && let Some((ch, _)) = c.as_ref()
    {
        crate::proc::freeze(ch, on);
    }
}

/// (how many are queued or building, progress of the current one 0..1)
pub fn status() -> (usize, f32) {
    (BUSY.load(Ordering::Relaxed), PROGRESS.load(Ordering::Relaxed) as f32 / 1000.0)
}

#[cfg(test)]
fn generation() -> usize {
    READY.load(Ordering::Relaxed)
}

fn stamp(src: &Path) -> Option<Stamp> {
    let m = std::fs::metadata(src).ok()?;
    Some((m.len(), m.modified().ok()))
}

pub fn dir() -> PathBuf {
    let d = media::cache_dir().join("preview");
    let _ = std::fs::create_dir_all(&d);
    d
}

fn proxy_path(src: &Path, st: &Stamp) -> PathBuf {
    dir().join(format!("{:x}.v3.mp4", media::hash_str(&format!("{}|{}|{:?}", src.display(), st.0, st.1))))
}

/// The finished preview copy of `src`, if there is one for the file as it is
/// now.
pub fn ready(src: &Path) -> Option<Proxy> {
    let g = lock();
    let Some((st, State::Ready(p))) = g.known.get(src) else { return None };
    let (st, p) = (*st, p.clone());
    drop(g);
    let there = stamp(src) == Some(st) && p.path.is_file();
    if there && media::begins_at(&p.path).is_none() {
        media::is_a_copy(&p.path);
    }
    there.then_some(p)
}

/// Make sure `src` has (or gets) a preview copy.
pub fn request(src: &Path) {
    if !media::is_safe_media_path(src) {
        return;
    }
    let Some(st) = stamp(src) else { return };
    let mut g = lock();
    if let Some((s, state)) = g.known.get(src)
        && *s == st
        && match state {
            State::Ready(p) => p.path.is_file(),
            _ => true,
        }
    {
        return;
    }
    let queued = g.queue.iter().any(|q| q == src);
    g.known.insert(src.to_path_buf(), (st, State::Queued));
    if !queued {
        g.queue.push(src.to_path_buf());
        BUSY.fetch_add(1, Ordering::Relaxed);
    }
    if !g.started {
        g.started = true;
        std::thread::spawn(worker);
    }
    drop(g);
    shared().1.notify_all();
}

/// Stop building (CamTux is closing).
pub fn shutdown() {
    QUIT.store(true, Ordering::SeqCst);
    shared().1.notify_all();
    if let Ok(mut c) = current().lock()
        && let Some((ch, part)) = c.as_mut()
    {
        let _ = ch.kill();
        let _ = ch.wait();
        let _ = std::fs::remove_file(part);
    }
}

/// The running build and the file it writes.
fn current() -> &'static Mutex<Option<(Child, PathBuf)>> {
    static C: Mutex<Option<(Child, PathBuf)>> = Mutex::new(None);
    &C
}

fn worker() {
    prune();
    loop {
        let src = {
            let mut g = lock();
            loop {
                if QUIT.load(Ordering::SeqCst) {
                    return;
                }
                if !HOLD.load(Ordering::SeqCst) && !g.queue.is_empty() {
                    break g.queue.remove(0);
                }
                g = shared().1.wait(g).unwrap_or_else(|e| e.into_inner());
            }
        };
        PROGRESS.store(0, Ordering::Relaxed);
        let st = stamp(&src);
        let from = std::time::Instant::now();
        let built = st.and_then(|st| std::panic::catch_unwind(|| build(&src, &st)).ok().flatten());
        if from.elapsed().as_secs() > 0 {
            crate::log::note(format!("preview copy {} after {:.0} s", if built.is_some() { "made" } else { "not made" }, from.elapsed().as_secs_f64()));
        }
        let mut g = lock();
        if built.is_none() && HOLD.load(Ordering::SeqCst) && !QUIT.load(Ordering::SeqCst) {
            g.queue.insert(0, src);
            continue;
        }
        if let Some(st) = st {
            g.known.insert(src, (st, built.map(State::Ready).unwrap_or(State::No)));
            #[cfg(test)]
            READY.fetch_add(1, Ordering::Relaxed);
        } else {
            g.known.remove(&src);
        }
        drop(g);
        BUSY.fetch_sub(1, Ordering::Relaxed);
    }
}

struct Info {
    w: u32,
    h: u32,
    fps: f64,
    secs: f64,
}

fn rate(s: &str) -> Option<f64> {
    let (a, b) = s.split_once('/').unwrap_or((s, "1"));
    let (a, b) = (a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?);
    (a > 0.0 && b > 0.0).then_some(a / b)
}

/// Pixel formats that carry transparency: a preview copy would lose it.
fn has_alpha(pix_fmt: &str) -> bool {
    ["yuva", "rgba", "bgra", "argb", "abgr", "gbrap", "ya8", "ya16", "pal8"].iter().any(|p| pix_fmt.starts_with(p))
}

/// Stream facts, or None if this file gets no preview copy.
fn inspect(src: &Path) -> Option<Info> {
    let mut c = media::ffprobe();
    c.args(["-v", "error", "-select_streams", "V:0", "-show_entries", "stream=codec_name,pix_fmt,avg_frame_rate,r_frame_rate:stream_tags=alpha_mode:format=duration", "-of", "json"]).arg(src);
    let out = media::output_within(c, media::READ_LIMIT).ok()?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let s = v["streams"].as_array()?.first()?;
    if has_alpha(s["pix_fmt"].as_str().unwrap_or("")) || s["tags"]["alpha_mode"].as_str() == Some("1") || s["codec_name"].as_str() == Some("gif") {
        return None;
    }
    // (the average of a recording that often stood still is far too low)
    let fps = s["r_frame_rate"].as_str().and_then(rate).filter(|r| *r <= 240.0).or_else(|| s["avg_frame_rate"].as_str().and_then(rate)).unwrap_or(30.0);
    let secs = v["format"]["duration"].as_str().and_then(|d| d.parse::<f64>().ok()).unwrap_or(0.0);
    if secs < MIN_SECS {
        return None;
    }
    // the size of a decoded frame (rotated phone videos come out turned)
    let (w, h, _) = media::grab_frame(src, 0.0, MAX_W, MAX_W * 4).ok()?;
    Some(Info { w, h, fps: fps.clamp(1.0, 60.0), secs })
}

fn build(src: &Path, st: &Stamp) -> Option<Proxy> {
    let out = proxy_path(src, st);
    if out.is_file()
        && let Some((w, h)) = size_of(&out)
    {
        if let Ok(f) = std::fs::File::options().write(true).open(&out) {
            let _ = f.set_modified(SystemTime::now());
        }
        return Some(Proxy { path: out, w, h });
    }
    let i = inspect(src)?;
    let part = out.with_extension(format!("{}.part", std::process::id()));
    // half the processor at most, so the editor itself stays quick
    let threads = std::thread::available_parallelism().map(|n| n.get() / 2).unwrap_or(1).clamp(1, 8).to_string();
    let mut c = crate::proc::background("ffmpeg");
    c.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-progress", "pipe:1", "-threads", &threads])
        .args(["-protocol_whitelist", media::PROTOCOLS, "-i"])
        .arg(src)
        .args(["-map", "0:V:0", "-an", "-sn", "-dn", "-map_metadata", "-1"])
        // a constant rate from time 0, so times mean the same as in the original
        .args(["-vf", &format!("fps={:.4}:start_time=0,scale={}:{}:flags=bilinear,{}format=yuv420p", i.fps, i.w, i.h, media::sdr(src))])
        .args(["-c:v", "libx264", "-preset", "ultrafast", "-tune", "fastdecode", "-crf", "21", "-bf", "0"])
        .args(["-g", &GOP.to_string(), "-threads", &threads, "-movflags", "+faststart", "-f", "mp4"])
        .arg(&part)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = crate::system::spawn_helper(c).ok()?;
    let progress = child.stdout.take()?;
    if let Ok(mut c) = current().lock() {
        if REST.load(Ordering::SeqCst) {
            crate::proc::freeze(&child, true);
        }
        *c = Some((child, part.clone()));
    }
    if QUIT.load(Ordering::SeqCst) {
        shutdown();
    }
    {
        use std::io::BufRead;
        for line in std::io::BufReader::new(progress).lines() {
            let Ok(line) = line else { break };
            if let Some(us) = line.strip_prefix("out_time_us=").and_then(|v| v.trim().parse::<f64>().ok()) {
                PROGRESS.store(((us / 1e6 / i.secs).clamp(0.0, 1.0) * 1000.0) as usize, Ordering::Relaxed);
            }
        }
    }
    let child = current().lock().ok().and_then(|mut c| c.take());
    let ok = child.is_some_and(|(mut c, _)| c.wait().is_ok_and(|s| s.success()));
    if ok && crate::proc::rename(&part, &out).is_ok() {
        return Some(Proxy { path: out, w: i.w, h: i.h });
    }
    let _ = std::fs::remove_file(&part);
    None
}

fn size_of(p: &Path) -> Option<(u32, u32)> {
    let m = media::probe(p, 0).ok()?;
    (m.width >= 2 && m.height >= 2).then_some((m.width, m.height))
}

/// Delete preview copies that haven't been used in a while, the oldest ones
/// over the size limit, and what an interrupted build left behind.
fn prune() {
    prune_dir(&dir(), MAX_AGE, MAX_BYTES);
}

fn prune_dir(d: &Path, max_age: Duration, max_bytes: u64) {
    let Ok(rd) = std::fs::read_dir(d) else { return };
    let mut keep: Vec<(SystemTime, u64, PathBuf)> = vec![];
    for e in rd.flatten() {
        if !media::is_work_file(&e.file_name().to_string_lossy()) {
            continue;
        }
        let Ok(m) = e.metadata() else { continue };
        let t = m.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let age = t.elapsed().unwrap_or_default();
        let part = e.path().extension().is_some_and(|x| x == "part");
        if age > max_age || (part && age > Duration::from_secs(3600)) {
            let _ = std::fs::remove_file(e.path());
        } else if !part {
            keep.push((t, m.len(), e.path()));
        }
    }
    keep.sort_by_key(|k| std::cmp::Reverse(k.0));
    let mut total = 0;
    for (_, len, p) in keep {
        total += len;
        if total > max_bytes {
            let _ = std::fs::remove_file(p);
        }
    }
}

#[cfg(test)]
pub fn wait_ready(src: &Path, limit: Duration) -> Option<Proxy> {
    let t0 = std::time::Instant::now();
    while t0.elapsed() < limit {
        if let Some(p) = ready(src) {
            return Some(p);
        }
        if matches!(lock().known.get(src), Some((_, State::No))) {
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make(dir: &Path, name: &str, args: &[&str]) -> Option<PathBuf> {
        let p = dir.join(name);
        let ok = media::ffmpeg().args(["-y", "-f", "lavfi", "-i"]).args(args).arg(&p).status().is_ok_and(|s| s.success());
        ok.then_some(p)
    }

    /// The copy shows the same picture as the original at the same time,
    /// jumps cheaply (dense key frames), and follows the file.
    #[test]
    fn preview_copy_matches_the_original_in_time() {
        let d = std::env::temp_dir().join(format!("camtux-proxy-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        // brightness rises steadily with time, one key frame in the file
        let Some(src) = make(&d, "ramp.mp4", &["color=black:s=1600x900:r=60:d=4,geq=lum='16+T*50':cb=128:cr=128", "-c:v", "libx264", "-preset", "ultrafast", "-g", "9999", "-pix_fmt", "yuv420p"]) else { return };
        request(&src);
        // (other tests that play or record tell the copies to wait)
        let t0 = std::time::Instant::now();
        let p = loop {
            hold(false);
            rest(false);
            if let Some(p) = wait_ready(&src, Duration::from_secs(1)) {
                break p;
            }
            assert!(t0.elapsed().as_secs() < 90, "no preview copy");
        };
        assert_eq!((p.w, p.h), (1280, 720));
        for t in [0.0, 0.7, 1.9, 3.5] {
            let lum = |f: &Path| media::grab_frame(f, t, 64, 36).unwrap().2[0] as i32;
            let (a, b) = (lum(&src), lum(&p.path));
            assert!((a - b).abs() <= 3, "at {t}: {a} vs {b}");
        }
        // asking again doesn't build again
        let (n, g) = (status().0, generation());
        request(&src);
        assert_eq!((status().0, generation()), (n, g));
        // a changed file isn't shown with the old copy
        let mut f = std::fs::File::options().append(true).open(&src).unwrap();
        std::io::Write::write_all(&mut f, b"x").unwrap();
        drop(f);
        assert_eq!(ready(&src), None);
        let _ = std::fs::remove_file(&p.path);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn transparent_and_tiny_videos_keep_the_original() {
        assert!(has_alpha("yuva420p") && has_alpha("rgba") && has_alpha("yuva444p10le"));
        assert!(!has_alpha("yuv420p") && !has_alpha("yuvj420p") && !has_alpha("rgb24"));
        let d = std::env::temp_dir().join(format!("camtux-proxy2-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        if let Some(a) = make(&d, "alpha.mov", &["color=red@0.5:s=320x180:r=10:d=3,format=rgba", "-c:v", "qtrle"]) {
            assert!(inspect(&a).is_none(), "alpha would be lost");
        }
        if let Some(a) = make(&d, "short.mp4", &["color=red:s=320x180:r=10:d=1", "-pix_fmt", "yuv420p"]) {
            assert!(inspect(&a).is_none());
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn old_copies_are_pruned() {
        let d = std::env::temp_dir().join(format!("camtux-proxy3-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let mk = |n: &str, age: u64| {
            std::fs::write(d.join(n), vec![0u8; 1000]).unwrap();
            let f = std::fs::File::options().write(true).open(d.join(n)).unwrap();
            f.set_modified(SystemTime::now() - Duration::from_secs(age)).unwrap();
        };
        mk("a1b2c3d4e5f60001.v3.mp4", 10);
        mk("a1b2c3d4e5f60002.v3.mp4", 100);
        mk("a1b2c3d4e5f60003.v3.mp4", 200);
        mk("a1b2c3d4e5f60004.v3.mp4", 5000);
        mk("a1b2c3d4e5f60005.v3.1.part", 4000);
        mk("a1b2c3d4e5f60006.v3.2.part", 5);
        // (somebody else's: it stays, however old)
        mk("preview.mov", 9000);
        prune_dir(&d, Duration::from_secs(4500), 2500);
        let left = |n: &str| d.join(n).exists();
        assert!(left("a1b2c3d4e5f60001.v3.mp4") && left("a1b2c3d4e5f60002.v3.mp4") && left("a1b2c3d4e5f60006.v3.2.part"));
        assert!(!left("a1b2c3d4e5f60003.v3.mp4") && !left("a1b2c3d4e5f60004.v3.mp4") && !left("a1b2c3d4e5f60005.v3.1.part"));
        assert!(left("preview.mov"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
