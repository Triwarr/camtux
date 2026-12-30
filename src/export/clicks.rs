//! Click sounds: made in pieces, in the background, and kept in the cache.

use super::*;

/// A click window (or a cursor log's press list) a playback left out because
/// it wasn't ready yet, and the part of the timeline that needs it.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingClick {
    pub key: std::path::PathBuf,
    pub from: f64,
    pub to: f64,
    /// Its failure has been reported (once per failure).
    pub reported: bool,
}

impl PendingClick {
    pub fn new(key: std::path::PathBuf, from: f64, to: f64) -> Self {
        PendingClick { key, from, to, reported: false }
    }
}

thread_local! {
    /// Tests: a private cache folder for this thread (no process-wide env).
    pub(super) static CACHE_OVERRIDE: std::cell::RefCell<Option<std::path::PathBuf>> = const { std::cell::RefCell::new(None) };
    /// Set on export threads: click tracks may be built there and then.
    /// On the UI thread a missing track is built in the background instead.
    pub(super) static MAY_BLOCK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Click tracks are cut into fixed windows of the recording's own timeline:
/// a window always covers the same stretch, whatever media uses the log or
/// however long it is, and a short preview never encodes the whole recording.
pub const CLICK_CHUNK: f64 = 300.0;

/// Clicks are only made in a recording's first 24 hours (a crafted log
/// can't ask for an endless track).
pub const CLICK_MAX_T: f64 = 24.0 * 3600.0;

/// Length of one click sound.
pub const CLICK_LEN: f64 = 1.0 / 40.0;

/// A failed click window is tried again after this long (a disk that was
/// full, a cache drive that was unmounted), never in a loop.
pub(super) const CLICK_RETRY: std::time::Duration = std::time::Duration::from_secs(60);

/// Where click tracks are cached (`CAMTUX_CACHE_DIR` overrides, for tests).
pub fn clicks_dir() -> std::path::PathBuf {
    if let Some(d) = CACHE_OVERRIDE.with(|c| c.borrow().clone()) {
        return d.join("camtux").join("clicks");
    }
    let cache = std::env::var_os("CAMTUX_CACHE_DIR").map_or_else(media::cache_dir, |d| std::path::PathBuf::from(d).join("camtux"));
    cache.join("clicks")
}

/// Is this one of the click sounds CamTux has made?
pub fn is_click(path: &std::path::Path) -> bool {
    path.extension().is_some_and(|e| e == "mka") && path.parent() == Some(clicks_dir().as_path()) && !path.to_string_lossy().contains(['\n', '\r'])
}

/// Remove click windows unused for 30 days, interrupted builds, and tracks
/// in older formats.
pub fn prune_clicks() {
    let Ok(rd) = std::fs::read_dir(clicks_dir()) else { return };
    let old = std::time::Duration::from_secs(30 * 24 * 3600);
    for e in rd.flatten() {
        let age = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok());
        let stale = age.is_some_and(|a| a > old);
        // leftovers from interrupted builds (older than a day)
        let partial = e.path().extension().is_some_and(|x| x == "part") && age.is_some_and(|a| a.as_secs() > 86_400);
        // 0.7.3: raw FLAC (not seekable); 0.7.4: one whole-recording track
        let name = e.file_name().to_string_lossy().into_owned();
        if !media::is_work_file(&name) {
            continue;
        }
        let old_format = name.ends_with(".flac") || (name.ends_with(".mka") && !name.contains('-'));
        if stale || partial || old_format {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

pub(super) type Presses = std::sync::Arc<Vec<f64>>;

pub(super) fn press_cache() -> &'static std::sync::Mutex<std::collections::HashMap<(std::path::PathBuf, std::time::SystemTime), Presses>> {
    use std::sync::{Mutex, OnceLock};
    static C: OnceLock<Mutex<std::collections::HashMap<(std::path::PathBuf, std::time::SystemTime), Presses>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(Default::default()))
}

/// The key a playback waits on while a cursor log's presses are being read.
pub fn presses_key(log_path: &std::path::Path) -> std::path::PathBuf {
    clicks_dir().join(format!("{:016x}.presses", media::hash_str(&log_path.display().to_string())))
}

pub(super) fn read_presses(log_path: &std::path::Path) -> Presses {
    let mut v: Vec<f64> = media::cursor_log_cached(log_path).presses(0.0, CLICK_MAX_T as f32).into_iter().map(|(t, _)| t as f64).filter(|t| (0.0..CLICK_MAX_T).contains(t)).collect();
    v.sort_by(f64::total_cmp);
    std::sync::Arc::new(v)
}

/// The mouse-press times of a cursor log (source seconds, sorted, within
/// [`CLICK_MAX_T`]). An export thread reads the log there and then; the UI
/// thread never parses it: it starts a background read and gets None (the
/// read shows as `Building` under [`presses_key`]).
pub fn cursor_presses(log_path: &std::path::Path) -> Option<Presses> {
    let Ok(mtime) = std::fs::metadata(log_path).and_then(|m| m.modified()) else {
        return Some(Default::default());
    };
    let key = (log_path.to_path_buf(), mtime);
    if let Some(p) = press_cache().lock().ok().and_then(|c| c.get(&key).cloned()) {
        return Some(p);
    }
    let store = move |key: (std::path::PathBuf, std::time::SystemTime), p: Presses| {
        if let Ok(mut c) = press_cache().lock() {
            if c.len() > 64 {
                c.clear();
            }
            c.insert(key, p);
        }
    };
    if MAY_BLOCK.with(|b| b.get()) {
        let p = read_presses(log_path);
        store(key, p.clone());
        return Some(p);
    }
    let wait = presses_key(log_path);
    let busy = building();
    if busy.lock().map(|mut b| b.insert(wait.clone())).unwrap_or(false) {
        std::thread::spawn(move || {
            let p = read_presses(&key.0);
            store(key, p);
            set_outcome(&wait, ClickState::Ready);
            if let Ok(mut b) = busy.lock() {
                b.remove(&wait);
            }
        });
    }
    None
}

/// Any click audible in `[a, b)` (source seconds)?
pub fn presses_in(presses: &[f64], a: f64, b: f64) -> bool {
    let i = presses.partition_point(|&t| t <= a - CLICK_LEN);
    presses.get(i).is_some_and(|&t| t < b)
}

/// Where click window `k` for a cursor log and volume lives (or will).
pub fn click_chunk_path(log_path: &std::path::Path, volume: f32, k: usize) -> Option<std::path::PathBuf> {
    let mtime = std::fs::metadata(log_path).and_then(|m| m.modified()).ok()?;
    let key = media::hash_str(&format!("{}|{mtime:?}|{volume:.3}|{CLICK_CHUNK}", log_path.display()));
    Some(clicks_dir().join(format!("{key:016x}-{k}.mka")))
}

/// Window `k` of a recording's click track: a short synthesised click at
/// every mouse press in `[k·CLICK_CHUNK, (k+1)·CLICK_CHUNK)` of the
/// recording's own timeline, always exactly [`CLICK_CHUNK`] long, as mono
/// FLAC in Matroska (silence costs next to nothing, and the index lets
/// ffmpeg seek). Returns None while it is still being built in the
/// background (UI thread), when it failed (retried after a minute), or when
/// the window has no clicks.
#[cfg(test)]
pub fn click_chunk(log_path: &std::path::Path, volume: f32, k: usize, presses: &[f64]) -> Option<std::path::PathBuf> {
    match request_click_chunk(log_path, volume, k, presses, 0.0) {
        ChunkReq::Ready(p) => Some(p),
        _ => None,
    }
}

/// What asking for a click window gave.
#[derive(Debug, PartialEq)]
pub enum ChunkReq {
    /// Here it is.
    Ready(std::path::PathBuf),
    /// Queued or being built (UI thread): wait for this key.
    Building(std::path::PathBuf),
    /// Its build failed (retried after a minute).
    Failed(std::path::PathBuf),
    /// No clicks there (or no log).
    Nothing,
}

/// [`click_chunk`], for a playback that needs the window `need` seconds
/// after it starts (the build queue's order).
pub fn request_click_chunk(log_path: &std::path::Path, volume: f32, k: usize, presses: &[f64], need: f64) -> ChunkReq {
    let Some(path) = click_chunk_path(log_path, volume, k) else { return ChunkReq::Nothing };
    if path.exists() {
        if let Ok(f) = std::fs::File::options().write(true).open(&path) {
            let _ = f.set_modified(std::time::SystemTime::now());
        }
        return ChunkReq::Ready(path);
    }
    let may_block = MAY_BLOCK.with(|b| b.get());
    match click_state(&path) {
        ClickState::NoClicks => return ChunkReq::Nothing,
        // queued or building: a newer playback may need it sooner
        ClickState::Building if !may_block => {
            queue_click_job(None, path.clone(), need);
            // (it may have finished meanwhile: then say so)
            return if path.exists() { ChunkReq::Ready(path) } else { ChunkReq::Building(path) };
        }
        ClickState::Failed(_) if !retry_due(&path) => return ChunkReq::Failed(path),
        _ => {}
    }
    let cs = k as f64 * CLICK_CHUNK;
    if cs >= CLICK_MAX_T || !presses_in(presses, cs, cs + CLICK_CHUNK) {
        set_outcome(&path, ClickState::NoClicks);
        return ChunkReq::Nothing;
    }
    let mine: Vec<f64> = presses.iter().copied().filter(|&t| t > cs - CLICK_LEN && t < cs + CLICK_CHUNK).collect();
    if may_block {
        // an export builds in range order right here (a queued build of the
        // same window may finish first: either works)
        let r = build_click_chunk(&mine, volume, cs, &path);
        if path.exists() {
            return ChunkReq::Ready(path);
        }
        if let Err(e) = r {
            fail(&path, e);
        }
        return ChunkReq::Failed(path);
    }
    // the preview's windows go to the shared build queue; the app restarts
    // the preview when the one playback reaches is ready
    queue_click_job(Some(ClickBuild { presses: mine, volume, cs }), path.clone(), need);
    if path.exists() { ChunkReq::Ready(path) } else { ChunkReq::Building(path) }
}

/// Try a failed window again now (it is due: see [`click_wait`]). False if
/// there is nothing to retry with.
pub fn retry_click(key: &std::path::Path, need: f64) -> bool {
    let Some(build) = failed_builds().lock().ok().and_then(|mut f| f.remove(key)) else { return false };
    if let Ok(mut o) = outcomes().lock() {
        o.remove(key);
    }
    queue_click_job(Some(build), key.to_path_buf(), need);
    true
}

/// What failed windows were built from, for a retry during playback.
pub(super) fn failed_builds() -> &'static std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, ClickBuild>> {
    use std::sync::{Mutex, OnceLock};
    static F: OnceLock<Mutex<std::collections::HashMap<std::path::PathBuf, ClickBuild>>> = OnceLock::new();
    F.get_or_init(|| Mutex::new(Default::default()))
}

/// Drop these windows from the queue if no worker has started them
/// (their playback stopped, or another project was opened): only builds
/// already running finish.
pub fn cancel_queued_clicks(keys: &[std::path::PathBuf]) {
    let Ok(mut q) = click_queue().0.lock() else { return };
    let mut gone = vec![];
    q.jobs.retain(|j| {
        let keep = !keys.contains(&j.path);
        if !keep {
            gone.push(j.path.clone());
        }
        keep
    });
    drop(q);
    if let Ok(mut b) = building().lock() {
        for p in &gone {
            b.remove(p);
        }
    }
}

/// `nice` exists: encoders run at a lower priority than the editor.
pub(super) fn have_nice() -> bool {
    use std::sync::OnceLock;
    static N: OnceLock<bool> = OnceLock::new();
    *N.get_or_init(|| cfg!(unix) && crate::proc::command("nice").args(["-n", "10", "true"]).status().is_ok_and(|s| s.success()))
}

/// What a queued click window needs to be built.
pub(super) struct ClickBuild {
    pub(super) presses: Vec<f64>,
    pub(super) volume: f32,
    pub(super) cs: f64,
}

pub(super) struct ClickJob {
    pub(super) path: std::path::PathBuf,
    pub(super) build: ClickBuild,
    /// Requests from the newest playback come first…
    pub(super) epoch: u64,
    /// …in the order it reaches them (seconds after it starts).
    pub(super) need: f64,
}

#[derive(Default)]
pub(super) struct ClickQueue {
    pub(super) jobs: Vec<ClickJob>,
    pub(super) epoch: u64,
    pub(super) workers: usize,
}

pub(super) fn click_queue() -> &'static (std::sync::Mutex<ClickQueue>, std::sync::Condvar) {
    use std::sync::{Condvar, Mutex, OnceLock};
    static Q: OnceLock<(Mutex<ClickQueue>, Condvar)> = OnceLock::new();
    Q.get_or_init(|| (Mutex::new(ClickQueue::default()), Condvar::new()))
}

/// Click windows are built by this many shared workers (one ffmpeg each), so
/// pressing Play on a long recording never starts a crowd of encoders.
pub const CLICK_WORKERS: usize = 2;

/// A playback is about to ask for its windows: they go before older asks.
pub(super) fn begin_click_requests() {
    if !MAY_BLOCK.with(|b| b.get())
        && let Ok(mut q) = click_queue().0.lock()
    {
        q.epoch += 1;
    }
}

/// Queue (or re-prioritise, with `build` None) the window at `path`.
pub(super) fn queue_click_job(build: Option<ClickBuild>, path: std::path::PathBuf, need: f64) {
    let (lock, cv) = click_queue();
    let Ok(mut q) = lock.lock() else { return };
    let epoch = q.epoch;
    if let Some(j) = q.jobs.iter_mut().find(|j| j.path == path) {
        if j.epoch < epoch || need < j.need {
            (j.epoch, j.need) = (epoch, need);
        }
        return;
    }
    let Some(build) = build else { return };
    if let Ok(mut b) = building().lock()
        && !b.insert(path.clone())
    {
        return; // being built right now
    }
    q.jobs.push(ClickJob { path, build, epoch, need });
    if q.workers < CLICK_WORKERS {
        q.workers += 1;
        std::thread::spawn(click_worker);
    }
    cv.notify_one();
}

pub(super) fn click_worker() {
    let (lock, cv) = click_queue();
    loop {
        let job = {
            let Ok(mut q) = lock.lock() else { return };
            while q.jobs.is_empty() {
                q = match cv.wait(q) {
                    Ok(q) => q,
                    Err(_) => return,
                };
            }
            // newest playback first, then what it reaches first
            let i = (0..q.jobs.len())
                .min_by(|&a, &b| {
                    let (x, y) = (&q.jobs[a], &q.jobs[b]);
                    y.epoch.cmp(&x.epoch).then(x.need.total_cmp(&y.need))
                })
                .unwrap_or(0);
            q.jobs.swap_remove(i)
        };
        BUILDS_RUNNING.fetch_add(1, Ordering::SeqCst);
        #[cfg(test)]
        BUILDS_PEAK.fetch_max(BUILDS_RUNNING.load(Ordering::SeqCst), Ordering::SeqCst);
        let r = build_click_chunk_niced(&job.build.presses, job.build.volume, job.build.cs, &job.path, true);
        if let Err(e) = r
            && !job.path.exists()
        {
            fail(&job.path, e);
            if let Ok(mut f) = failed_builds().lock() {
                f.insert(job.path.clone(), job.build);
            }
        }
        BUILDS_RUNNING.fetch_sub(1, Ordering::SeqCst);
        if let Ok(mut b) = building().lock() {
            b.remove(&job.path);
        }
    }
}

/// Click windows being encoded by the workers right now.
pub(super) static BUILDS_RUNNING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
pub(super) static BUILDS_PEAK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How long before playback reaches a click window that is ready the
/// preview restarts to include it.
pub const CLICK_LEAD: f64 = 0.6;

/// What a playback waiting for click windows should do now (`playhead` in
/// timeline seconds). Windows playback has passed are forgotten. It
/// restarts only when a window it is about to reach, or is in, has become
/// ready (the restart picks up every window ready by then), and says it is
/// preparing while such a window still builds. A failed window is reported
/// once per failure and, once its retry is due (`due`) and playback is near
/// it, handed back for [`retry_click`].
#[derive(Debug, Default, PartialEq)]
pub struct ClickWait {
    pub restart: bool,
    pub preparing: bool,
    pub failed: Option<String>,
    /// Failed windows to build again now, with when playback needs them
    /// (seconds from the playhead).
    pub retry: Vec<(std::path::PathBuf, f64)>,
    /// Windows playback went past while waiting: not worth building now.
    pub passed: Vec<std::path::PathBuf>,
}

pub fn click_wait(pending: &mut Vec<PendingClick>, playhead: f64, state: impl Fn(&std::path::Path) -> ClickState, due: impl Fn(&std::path::Path) -> bool) -> ClickWait {
    let mut w = ClickWait::default();
    pending.retain(|p| {
        if p.to > playhead {
            return true;
        }
        w.passed.push(p.key.clone());
        false
    });
    let soon = |p: &PendingClick| p.from <= playhead + CLICK_LEAD;
    let mut keep = vec![];
    for mut p in pending.drain(..) {
        match state(&p.key) {
            ClickState::Building => {
                w.preparing |= soon(&p);
                p.reported = false;
                keep.push(p);
            }
            ClickState::Ready if soon(&p) => w.restart = true,
            ClickState::Ready => keep.push(p),
            ClickState::Failed(e) => {
                if !p.reported {
                    w.failed = w.failed.or(Some(e));
                    p.reported = true;
                }
                if soon(&p) && due(&p.key) {
                    w.retry.push((p.key.clone(), (p.from - playhead).max(0.0)));
                }
                keep.push(p);
            }
            ClickState::NoClicks | ClickState::Unknown => {}
        }
    }
    // a restart builds a new graph (and a new list of what it waits for)
    if !w.restart {
        *pending = keep;
    }
    w
}

/// [`click_wait`] with the real window states and retry clock.
pub fn click_wait_now(pending: &mut Vec<PendingClick>, playhead: f64) -> ClickWait {
    let w = click_wait(pending, playhead, click_state, |k| retry_due(k) && failed_builds().lock().is_ok_and(|f| f.contains_key(k)));
    cancel_queued_clicks(&w.passed);
    w
}

#[derive(Clone, Debug, PartialEq)]
pub enum ClickState {
    Ready,
    Building,
    Failed(String),
    /// That stretch of the recording has no mouse clicks.
    NoClicks,
    /// Never asked for.
    Unknown,
}

pub(super) type Outcomes = std::collections::HashMap<std::path::PathBuf, (ClickState, std::time::Instant)>;

pub(super) fn outcomes() -> &'static std::sync::Mutex<Outcomes> {
    use std::sync::{Mutex, OnceLock};
    static OUT: OnceLock<Mutex<Outcomes>> = OnceLock::new();
    OUT.get_or_init(|| Mutex::new(Default::default()))
}

pub(super) fn set_outcome(path: &std::path::Path, s: ClickState) {
    if let Ok(mut o) = outcomes().lock() {
        o.insert(path.to_path_buf(), (s, std::time::Instant::now()));
    }
}

pub(super) fn fail(path: &std::path::Path, e: String) {
    set_outcome(path, ClickState::Failed(e));
}

pub(super) fn retry_due(path: &std::path::Path) -> bool {
    outcomes().lock().ok().and_then(|o| o.get(path).map(|(_, at)| at.elapsed() >= CLICK_RETRY)).unwrap_or(true)
}

/// Forget click windows that failed, so they are tried again (a project
/// was opened: the cause may well be gone).
pub fn forget_click_failures() {
    if let Ok(mut o) = outcomes().lock() {
        o.retain(|_, (s, _)| !matches!(s, ClickState::Failed(_)));
    }
}

/// Where a click window (or a press list, see [`presses_key`]) stands.
pub fn click_state(path: &std::path::Path) -> ClickState {
    if path.exists() {
        return ClickState::Ready;
    }
    if building().lock().map(|b| b.contains(path)).unwrap_or(false) {
        return ClickState::Building;
    }
    outcomes().lock().ok().and_then(|o| o.get(path).map(|(s, _)| s.clone())).unwrap_or(ClickState::Unknown)
}

pub(super) fn building() -> &'static std::sync::Mutex<std::collections::HashSet<std::path::PathBuf>> {
    use std::sync::{Mutex, OnceLock};
    static BUSY: OnceLock<Mutex<std::collections::HashSet<std::path::PathBuf>>> = OnceLock::new();
    BUSY.get_or_init(|| Mutex::new(Default::default()))
}

/// Tests: is this window (or press list) being built in the background?
/// (Per key: other tests build their own at the same time.)
#[cfg(test)]
pub fn is_building(path: &std::path::Path) -> bool {
    building().lock().map(|b| b.contains(path)).unwrap_or(false)
}

/// The click sound itself: a short noise tick over a fast-fading 3 kHz ping.
pub(super) fn click_sample(sr: usize) -> Vec<f32> {
    (0..(sr as f64 * CLICK_LEN) as usize)
        .map(|i| {
            let t = i as f32 / sr as f32;
            let noise = (((i as u32).wrapping_mul(2_654_435_761) >> 16) as f32 / 32768.0 - 1.0) * (-t * 900.0).exp();
            let ping = (t * 3000.0 * std::f32::consts::TAU).sin() * (-t * 260.0).exp();
            0.55 * noise + 0.45 * ping
        })
        .collect()
}

/// Write one click window (`presses` in source seconds, the window starting
/// at `cs`), streaming a second at a time into ffmpeg's FLAC encoder.
pub(super) fn build_click_chunk(presses: &[f64], volume: f32, cs: f64, out: &std::path::Path) -> Result<(), String> {
    build_click_chunk_niced(presses, volume, cs, out, false)
}

/// (`niced`: background prefetching, at a lower priority than the editor)
pub(super) fn build_click_chunk_niced(presses: &[f64], volume: f32, cs: f64, out: &std::path::Path, niced: bool) -> Result<(), String> {
    use std::io::Write;
    const SR: usize = 48000;
    let Some(dir) = out.parent() else { return Err("no cache folder".into()) };
    std::fs::create_dir_all(dir).map_err(|e| format!("cache folder: {e}"))?;
    // own temporary name: a background and an export build may race
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let tmp = out.with_extension(format!("{}-{}.part", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let mut cmd = if niced && have_nice() {
        let mut c = crate::proc::command("nice");
        c.args(["-n", "10", "ffmpeg"]);
        c
    } else {
        crate::proc::command("ffmpeg")
    };
    cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-f", "s16le", "-ar", "48000", "-ac", "1", "-i", "pipe:0", "-c:a", "flac", "-f", "matroska"])
        .arg(&tmp)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let Ok(mut child) = crate::system::spawn_helper(cmd) else {
        return Err("ffmpeg could not be started".into());
    };
    let click = click_sample(SR);
    // sample positions inside the window (a click may start just before it)
    let starts: Vec<i64> = presses.iter().map(|t| ((t - cs) * SR as f64).round() as i64).collect();
    let end = (CLICK_CHUNK * SR as f64) as i64;
    let mut ok = true;
    if let Some(stdin) = child.stdin.as_mut() {
        let mut chunk = vec![0f32; SR];
        let mut bytes = Vec::with_capacity(SR * 2);
        let mut at = 0i64;
        while at < end {
            let n = (SR as i64).min(end - at);
            chunk[..n as usize].fill(0.0);
            for &p0 in &starts {
                if p0 >= at + n || p0 + click.len() as i64 <= at {
                    continue;
                }
                for (j, v) in click.iter().enumerate() {
                    let k = p0 + j as i64;
                    if k >= at && k < at + n {
                        chunk[(k - at) as usize] += v * 0.6 * volume;
                    }
                }
            }
            bytes.clear();
            for s in &chunk[..n as usize] {
                bytes.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
            }
            if stdin.write_all(&bytes).is_err() {
                ok = false;
                break;
            }
            at += n;
        }
    }
    drop(child.stdin.take());
    ok &= child.wait().map(|s| s.success()).unwrap_or(false);
    if !ok {
        let _ = std::fs::remove_file(&tmp);
        return Err("ffmpeg could not write the click track (disk full?)".into());
    }
    crate::proc::rename(&tmp, out).map_err(|e| format!("cache folder: {e}"))
}
