//! Export (MP4 / MP3 / WAV) and the audio mixing graph shared with preview.

use crate::media;
use crate::model::*;
use crate::render::Renderer;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

pub struct AudioGraph {
    pub inputs: Vec<OsString>,
    pub filter: String,
    pub audible_clips: usize,
    /// Click windows this graph wanted that were still being built (left
    /// out), with the stretch of the timeline each one covers.
    pub pending_clicks: Vec<PendingClick>,
}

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

/// The mixer hands out blocks whose times can run backwards when a slowed-down
/// clip starts a few milliseconds after another one; encoders then give up,
/// and the video has no sound. What it hands out is complete and in order: so
/// time is simply counted.
const IN_ORDER: &str = "asetpts=N/SR/TB";

/// Build ffmpeg inputs + filter_complex that mix every audible clip in
/// [from, to) into `[aout]` (48 kHz stereo). Input indices start at `first`.
/// Sound that starts late in its file, or has holes, keeps its timing.
const FROM_ZERO: &str = "aresample=48000:async=1:first_pts=0";

pub fn audio_graph(p: &Project, from: f64, to: f64, first: usize) -> AudioGraph {
    audio_graph_with(p, from, to, first, true)
}

/// [`audio_graph`] without click sounds, for work that isn't playback or an
/// export (speech recognition): it neither waits for nor queues windows.
pub fn audio_graph_without_clicks(p: &Project, from: f64, to: f64, first: usize) -> AudioGraph {
    audio_graph_with(p, from, to, first, false)
}

fn audio_graph_with(p: &Project, from: f64, to: f64, first: usize, clicks: bool) -> AudioGraph {
    let total = (to - from).max(0.01);
    // windows this graph asks for are built before anything asked earlier,
    // in the order playback reaches them
    if clicks {
        begin_click_requests();
    }
    let mut inputs: Vec<OsString> = vec![];
    let mut chains: Vec<String> = vec![];
    let mut labels: Vec<String> = vec![];
    let mut pending_clicks = vec![];
    let mut there: std::collections::HashMap<Id, bool> = Default::default();
    for track in &p.tracks {
        if track.muted {
            continue;
        }
        for c in &track.clips {
            let Some(m) = c.media_id().and_then(|id| p.media(id)) else { continue };
            if !m.has_audio || c.volume <= 0.0 || c.mute_audio {
                continue;
            }
            let vs = c.start.max(from);
            let ve = c.end().min(to);
            // (cheap questions first: the last one goes to the disk)
            if ve - vs < 0.005 || !*there.entry(m.id).or_insert_with(|| media::is_safe_media_path(&m.path)) {
                continue;
            }
            let off = c.src_at(vs);
            let dur = ve - vs;
            let o = vs - c.start;
            let src_dur = dur * c.speed;
            let idx = first + labels.len();
            inputs.extend([
                "-ss".into(),
                format!("{off:.6}").into(),
                "-t".into(),
                format!("{src_dur:.6}").into(),
                "-protocol_whitelist".into(),
                media::PROTOCOLS.into(),
                "-i".into(),
                m.path.clone().into_os_string(),
            ]);
            let mut vol = format!("{:.4}", c.volume);
            if !c.envelope.is_empty() {
                // envelope is in source time: T = src_in + (t + o) * speed
                let tsrc = format!("({:.4}+(t+{o:.4})*{:.4})", c.src_in, c.speed);
                vol.push_str(&format!("*({})", envelope_expr(&c.envelope, &tsrc)));
            }
            if c.fade_in > 0.0 {
                vol.push_str(&format!("*min(1,(t+{o:.4})/{:.4})", c.fade_in));
            }
            if c.fade_out > 0.0 {
                vol.push_str(&format!(
                    "*min(1,max(0,({:.4}-(t+{o:.4}))/{:.4}))",
                    c.duration, c.fade_out
                ));
            }
            let mut ch = format!("[{idx}:a]{FROM_ZERO},{}aformat=sample_fmts=fltp:channel_layouts=stereo:sample_rates=48000{}", media::mono(&m.path), atempo_chain(c.speed));
            let fx = &c.audio_fx;
            if fx.mono {
                ch.push_str(",pan=stereo|c0=0.5*c0+0.5*c1|c1=0.5*c0+0.5*c1");
            }
            if fx.bass.abs() > 0.05 {
                ch.push_str(&format!(",bass=g={:.1}", fx.bass));
            }
            if fx.treble.abs() > 0.05 {
                ch.push_str(&format!(",treble=g={:.1}", fx.treble));
            }
            if fx.noise_reduction {
                // (this filter hands everything on 25 ms late)
                ch.push_str(",apad=pad_len=1200,afftdn=nf=-25,atrim=start_sample=1200,asetpts=N/SR/TB");
            }
            if fx.leveling {
                ch.push_str(",dynaudnorm=f=150:g=15");
            }
            if fx.compressor {
                ch.push_str(",acompressor=threshold=0.089:ratio=4:attack=5:release=120:makeup=2");
            }
            // the volume, its points and the fades come last: levelling before
            // them would undo them, not the other way round
            ch.push_str(&format!(",volume='{vol}':eval=frame"));
            let delay = ((vs - from) * 48000.0).round() as i64;
            let label = format!("a{}", labels.len());
            ch.push_str(&format!(",adelay={delay}S:all=1,apad=whole_dur={total:.4}[{label}]"));
            chains.push(ch);
            labels.push(label);
        }
    }
    // click sounds: fixed windows of each recording's click track, laid out
    // on the recording's own timeline, trimmed and timed like the clip's
    // audio (same mute rules as the clip's own audio: muted track, muted clip)
    for track in p.tracks.iter().filter(|_| clicks) {
        if track.muted {
            continue;
        }
        for c in &track.clips {
            if !c.cursor.click_sound || c.cursor.click_volume <= 0.0 || c.mute_audio {
                continue;
            }
            let Some(m) = c.media_id().and_then(|id| p.media(id)) else { continue };
            let Some(log_path) = &m.cursor_log else { continue };
            let vs = c.start.max(from);
            let ve = c.end().min(to);
            if ve - vs < 0.005 {
                continue;
            }
            let off = c.src_at(vs);
            let src_dur = (ve - vs) * c.speed;
            // the press list is read off the UI thread; until then this
            // playback waits for it like for a window being built, as needed
            // right away: once it's read, the restart queues the clip's
            // windows well before playback gets there
            let Some(presses) = cursor_presses(log_path) else {
                pending_clicks.push(PendingClick::new(presses_key(log_path), from, ve));
                continue;
            };
            let (a, b) = (off, (off + src_dur).min(CLICK_MAX_T));
            if !presses_in(&presses, a, b) {
                continue;
            }
            for k in (a / CLICK_CHUNK).floor().max(0.0) as usize..=((b - 1e-9) / CLICK_CHUNK).floor().max(0.0) as usize {
                let cs = k as f64 * CLICK_CHUNK;
                let (sa, sb) = (a.max(cs), b.min(cs + CLICK_CHUNK));
                // only stretches with a click: every window is a full
                // CLICK_CHUNK long, so a seek inside it always has audio
                if sb - sa < 0.005 || !presses_in(&presses, sa, sb) {
                    continue;
                }
                let at = vs + (sa - off) / c.speed;
                let until = vs + (sb - off) / c.speed;
                // (the answer is used as is: re-reading the state could miss a
                // window finishing in between)
                let file = match request_click_chunk(log_path, c.cursor.click_volume, k, &presses, at - from) {
                    ChunkReq::Ready(f) => f,
                    ChunkReq::Building(key) | ChunkReq::Failed(key) => {
                        pending_clicks.push(PendingClick::new(key, at, until));
                        continue;
                    }
                    ChunkReq::Nothing => continue,
                };
                let idx = first + labels.len();
                inputs.extend([
                    "-ss".into(),
                    format!("{:.6}", sa - cs).into(),
                    "-t".into(),
                    format!("{:.6}", sb - sa).into(),
                    "-protocol_whitelist".into(),
                    media::PROTOCOLS.into(),
                    "-i".into(),
                    file.into_os_string(),
                ]);
                let delay = ((at - from) * 48000.0).round().max(0.0) as i64;
                let label = format!("a{}", labels.len());
                chains.push(format!(
                    "[{idx}:a]{FROM_ZERO},aformat=sample_fmts=fltp:channel_layouts=stereo:sample_rates=48000{},adelay={delay}S:all=1,apad=whole_dur={total:.4}[{label}]",
                    atempo_chain(c.speed)
                ));
                labels.push(label);
            }
        }
    }
    // Every input is padded to the full length before mixing (amix can drop
    // the last frame of an input that ends early: a click at the end of a
    // click window), and the mix is cut by sample count (`atrim=duration`
    // stopped early on a lone seeked Matroska input, as in a click-only
    // export).
    let end = (total * 48000.0).round() as u64;
    let n = labels.len();
    let mix = if n == 0 {
        format!("anullsrc=r=48000:cl=stereo,atrim=end_sample={end}[aout]")
    } else if n == 1 {
        format!("[{}]apad,atrim=end_sample={end}[aout]", labels[0])
    } else {
        let ins: String = labels.iter().map(|l| format!("[{l}]")).collect();
        format!("{ins}amix=inputs={n}:normalize=0:dropout_transition=0,{IN_ORDER},apad,atrim=end_sample={end}[aout]")
    };
    chains.push(mix);
    AudioGraph { inputs, filter: chains.join(";"), audible_clips: n, pending_clicks }
}

thread_local! {
    /// Tests: a private cache folder for this thread (no process-wide env).
    static CACHE_OVERRIDE: std::cell::RefCell<Option<std::path::PathBuf>> = const { std::cell::RefCell::new(None) };
    /// Set on export threads: click tracks may be built there and then.
    /// On the UI thread a missing track is built in the background instead.
    static MAY_BLOCK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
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
const CLICK_RETRY: std::time::Duration = std::time::Duration::from_secs(60);

/// Where click tracks are cached (`CAMTUX_CACHE_DIR` overrides, for tests).
pub fn clicks_dir() -> std::path::PathBuf {
    if let Some(d) = CACHE_OVERRIDE.with(|c| c.borrow().clone()) {
        return d.join("camtux").join("clicks");
    }
    std::env::var_os("CAMTUX_CACHE_DIR")
        .map(std::path::PathBuf::from)
        .or_else(dirs::cache_dir)
        .unwrap_or_else(std::env::temp_dir)
        .join("camtux")
        .join("clicks")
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
        let old_format = name.ends_with(".flac") || (name.ends_with(".mka") && !name.contains('-'));
        if stale || partial || old_format {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

type Presses = std::sync::Arc<Vec<f64>>;

fn press_cache() -> &'static std::sync::Mutex<std::collections::HashMap<(std::path::PathBuf, std::time::SystemTime), Presses>> {
    use std::sync::{Mutex, OnceLock};
    static C: OnceLock<Mutex<std::collections::HashMap<(std::path::PathBuf, std::time::SystemTime), Presses>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(Default::default()))
}

/// The key a playback waits on while a cursor log's presses are being read.
pub fn presses_key(log_path: &std::path::Path) -> std::path::PathBuf {
    clicks_dir().join(format!("{:016x}.presses", media::hash_str(&log_path.display().to_string())))
}

fn read_presses(log_path: &std::path::Path) -> Presses {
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
fn failed_builds() -> &'static std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, ClickBuild>> {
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
fn have_nice() -> bool {
    use std::sync::OnceLock;
    static N: OnceLock<bool> = OnceLock::new();
    *N.get_or_init(|| cfg!(unix) && crate::proc::command("nice").args(["-n", "10", "true"]).status().is_ok_and(|s| s.success()))
}

/// What a queued click window needs to be built.
struct ClickBuild {
    presses: Vec<f64>,
    volume: f32,
    cs: f64,
}

struct ClickJob {
    path: std::path::PathBuf,
    build: ClickBuild,
    /// Requests from the newest playback come first…
    epoch: u64,
    /// …in the order it reaches them (seconds after it starts).
    need: f64,
}

#[derive(Default)]
struct ClickQueue {
    jobs: Vec<ClickJob>,
    epoch: u64,
    workers: usize,
}

fn click_queue() -> &'static (std::sync::Mutex<ClickQueue>, std::sync::Condvar) {
    use std::sync::{Condvar, Mutex, OnceLock};
    static Q: OnceLock<(Mutex<ClickQueue>, Condvar)> = OnceLock::new();
    Q.get_or_init(|| (Mutex::new(ClickQueue::default()), Condvar::new()))
}

/// Click windows are built by this many shared workers (one ffmpeg each), so
/// pressing Play on a long recording never starts a crowd of encoders.
pub const CLICK_WORKERS: usize = 2;

/// A playback is about to ask for its windows: they go before older asks.
fn begin_click_requests() {
    if !MAY_BLOCK.with(|b| b.get())
        && let Ok(mut q) = click_queue().0.lock()
    {
        q.epoch += 1;
    }
}

/// Queue (or re-prioritise, with `build` None) the window at `path`.
fn queue_click_job(build: Option<ClickBuild>, path: std::path::PathBuf, need: f64) {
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

fn click_worker() {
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
static BUILDS_RUNNING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(test)]
static BUILDS_PEAK: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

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

type Outcomes = std::collections::HashMap<std::path::PathBuf, (ClickState, std::time::Instant)>;

fn outcomes() -> &'static std::sync::Mutex<Outcomes> {
    use std::sync::{Mutex, OnceLock};
    static OUT: OnceLock<Mutex<Outcomes>> = OnceLock::new();
    OUT.get_or_init(|| Mutex::new(Default::default()))
}

fn set_outcome(path: &std::path::Path, s: ClickState) {
    if let Ok(mut o) = outcomes().lock() {
        o.insert(path.to_path_buf(), (s, std::time::Instant::now()));
    }
}

fn fail(path: &std::path::Path, e: String) {
    set_outcome(path, ClickState::Failed(e));
}

fn retry_due(path: &std::path::Path) -> bool {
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

fn building() -> &'static std::sync::Mutex<std::collections::HashSet<std::path::PathBuf>> {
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
fn click_sample(sr: usize) -> Vec<f32> {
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
fn build_click_chunk(presses: &[f64], volume: f32, cs: f64, out: &std::path::Path) -> Result<(), String> {
    build_click_chunk_niced(presses, volume, cs, out, false)
}

/// (`niced`: background prefetching, at a lower priority than the editor)
fn build_click_chunk_niced(presses: &[f64], volume: f32, cs: f64, out: &std::path::Path, niced: bool) -> Result<(), String> {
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

/// ffmpeg atempo filters for a speed factor (each stage limited to 0.5..2).
pub fn atempo_chain(speed: f64) -> String {
    if (speed - 1.0).abs() < 1e-4 {
        return String::new();
    }
    let mut s = String::new();
    let mut r = speed.clamp(0.1, 16.0);
    while r > 2.0 {
        s.push_str(",atempo=2.0");
        r /= 2.0;
    }
    while r < 0.5 {
        s.push_str(",atempo=0.5");
        r /= 0.5;
    }
    s.push_str(&format!(",atempo={r:.5}"));
    s
}

/// Most envelope points kept per clip (the curve is simplified beyond that).
pub const MAX_ENVELOPE_POINTS: usize = 8000;

/// Drop points that lie on a straight line between their neighbours, then,
/// if still too many, keep an evenly spread subset (always first and last).
pub fn simplify_envelope(pts: &[(f64, f32)]) -> Vec<(f64, f32)> {
    let mut v: Vec<(f64, f32)> = pts.to_vec();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    if v.len() > 2 {
        let mut out = vec![v[0]];
        for i in 1..v.len() - 1 {
            let (a, b, c) = (out[out.len() - 1], v[i], v[i + 1]);
            let k = ((b.0 - a.0) / (c.0 - a.0).max(1e-9)) as f32;
            if (a.1 + (c.1 - a.1) * k - b.1).abs() > 0.005 {
                out.push(b);
            }
        }
        out.push(v[v.len() - 1]);
        v = out;
    }
    // still too many: drop the points that change the curve least
    // (smallest triangle area with their neighbours), keeping the ends
    while v.len() > MAX_ENVELOPE_POINTS {
        let mut areas: Vec<(f64, usize)> = (1..v.len() - 1)
            .map(|i| {
                let (a, b, c) = (v[i - 1], v[i], v[i + 1]);
                let area = ((b.0 - a.0) * (c.1 - a.1) as f64 - (c.0 - a.0) * (b.1 - a.1) as f64).abs();
                (area, i)
            })
            .collect();
        areas.sort_by(|x, y| x.0.total_cmp(&y.0));
        let excess = v.len() - MAX_ENVELOPE_POINTS;
        let mut drop = vec![false; v.len()];
        let mut removed = 0;
        for (_, i) in areas {
            if removed >= excess.div_ceil(4).max(1) {
                break;
            }
            if !drop[i - 1] && !drop[i + 1] {
                drop[i] = true;
                removed += 1;
            }
        }
        v = v.into_iter().enumerate().filter(|(i, _)| !drop[*i]).map(|(_, p)| p).collect();
    }
    v
}

/// Piecewise-linear ffmpeg expression for envelope points over variable `x`.
/// Built as a balanced tree of `if(lt(x, t), left, right)`, so ffmpeg only
/// evaluates about log2(points) comparisons per audio frame (a flat sum
/// costs one term per point, a linear `if` chain hits the parser's nesting
/// limit).
pub fn envelope_expr(pts: &[(f64, f32)], x: &str) -> String {
    let pts = simplify_envelope(pts);
    let n = pts.len();
    if n == 0 {
        return "1".into();
    }
    // segment i: -1 = before the first point, n-1 = after the last,
    // otherwise the ramp from point i to point i+1
    let seg = |i: isize| -> String {
        if i < 0 {
            format!("{:.4}", pts[0].1)
        } else if i as usize >= n - 1 {
            format!("{:.4}", pts[n - 1].1)
        } else {
            let ((t0, g0), (t1, g1)) = (pts[i as usize], pts[i as usize + 1]);
            format!("({g0:.4}+({:.4})*({x}-{t0:.4})/{:.6})", g1 - g0, (t1 - t0).max(1e-6))
        }
    };
    fn build(lo: isize, hi: isize, pts: &[(f64, f32)], x: &str, seg: &dyn Fn(isize) -> String, out: &mut String) {
        if lo == hi {
            out.push_str(&seg(lo));
            return;
        }
        let mid = lo + (hi - lo) / 2;
        // boundary between segment `mid` and `mid + 1` is point mid+1
        let t = pts[(mid + 1) as usize].0;
        out.push_str(&format!("if(lt({x},{t:.4}),"));
        build(lo, mid, pts, x, seg, out);
        out.push(',');
        build(mid + 1, hi, pts, x, seg, out);
        out.push(')');
    }
    let mut out = String::with_capacity(n * 64);
    build(-1, n as isize - 1, &pts, x, &seg, &mut out);
    out
}

/// Arguments that pass a filter graph to ffmpeg. Long graphs go through a
/// script file so they never hit the command-line length limit. The returned
/// path (if any) should be removed once ffmpeg has finished.
pub fn graph_args(filter: &str) -> (Vec<OsString>, Option<PathBuf>) {
    if filter.len() < 24_000 {
        return (vec!["-filter_complex".into(), filter.into()], None);
    }
    static N: AtomicU32 = AtomicU32::new(0);
    let path = media::cache_dir().join(format!("graph-{}-{}.txt", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    if std::fs::write(&path, filter).is_err() {
        return (vec!["-filter_complex".into(), filter.into()], None);
    }
    let opt = if ffmpeg_major() >= 7 { "-/filter_complex" } else { "-filter_complex_script" };
    (vec![opt.into(), path.clone().into_os_string()], Some(path))
}

/// ffmpeg's major version (0 if unknown).
pub fn ffmpeg_major() -> u32 {
    static V: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        let out = crate::proc::command("ffmpeg").arg("-version").stdin(Stdio::null()).output();
        let s = out.map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
        s.split_whitespace()
            .nth(2)
            .map(|v| v.trim_start_matches('n'))
            .and_then(|v| v.split(|c: char| !c.is_ascii_digit()).next().and_then(|d| d.parse().ok()))
            .unwrap_or(8)
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ExportKind {
    Mp4 { crf: u32 },
    WebM { crf: u32 },
    Gif { fps: u32 },
    Mp3 { kbps: u32 },
    M4a { kbps: u32 },
    Ogg { kbps: u32 },
    Flac,
    Wav,
}

impl ExportKind {
    pub fn is_video(self) -> bool {
        matches!(self, ExportKind::Mp4 { .. } | ExportKind::WebM { .. } | ExportKind::Gif { .. })
    }
    pub fn ext(self) -> &'static str {
        match self {
            ExportKind::Mp4 { .. } => "mp4",
            ExportKind::WebM { .. } => "webm",
            ExportKind::Gif { .. } => "gif",
            ExportKind::Mp3 { .. } => "mp3",
            ExportKind::M4a { .. } => "m4a",
            ExportKind::Ogg { .. } => "ogg",
            ExportKind::Flac => "flac",
            ExportKind::Wav => "wav",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            ExportKind::Mp4 { .. } => "MP4 video",
            ExportKind::WebM { .. } => "WebM video",
            ExportKind::Gif { .. } => "Animated GIF",
            ExportKind::Mp3 { .. } => "MP3 audio",
            ExportKind::M4a { .. } => "M4A (AAC) audio",
            ExportKind::Ogg { .. } => "OGG Vorbis audio",
            ExportKind::Flac => "FLAC audio",
            ExportKind::Wav => "WAV audio",
        }
    }
}

#[derive(Clone)]
pub struct ExportJob {
    pub progress: Arc<AtomicU32>, // 0..=1000
    pub cancel: Arc<AtomicBool>,
    pub result: Arc<Mutex<Option<Result<PathBuf, String>>>>,
    /// What it is doing now, in a few words.
    pub stage: Arc<Mutex<&'static str>>,
    pub out: PathBuf,
}

impl ExportJob {
    pub fn new(out: PathBuf) -> Self {
        Self {
            progress: Arc::new(AtomicU32::new(0)),
            cancel: Arc::new(AtomicBool::new(false)),
            result: Arc::new(Mutex::new(None)),
            stage: Default::default(),
            out,
        }
    }
    fn say(&self, what: &'static str) {
        if let Ok(mut s) = self.stage.lock() {
            *s = what;
        }
    }
    fn at(&self, share: f64) {
        self.progress.store((share.clamp(0.0, 1.0) * 1000.0) as u32, Ordering::Relaxed);
    }
    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
    pub fn fraction(&self) -> f32 {
        self.progress.load(Ordering::Relaxed) as f32 / 1000.0
    }
}

/// `scale` is the output size as a fraction of the project size (video only).
pub fn start_export(p: Project, out: PathBuf, kind: ExportKind, range: Option<(f64, f64)>, scale: f32, loudness: Option<f32>) -> ExportJob {
    let job = ExportJob::new(out.clone());
    let j = job.clone();
    std::thread::spawn(move || {
        let from = std::time::Instant::now();
        crate::log::note(format!("export starts: {} of {:.0} s, {}×{} at {} fps", kind.ext(), range.map_or(p.duration(), |r| r.1 - r.0), (p.width as f32 * scale) as u32, (p.height as f32 * scale) as u32, p.fps));
        let r = export_to(&p, &out, kind, range, scale, loudness, &j);
        crate::log::note(format!("export {} after {:.0} s", if r.is_ok() { "done" } else if j.cancelled() { "cancelled" } else { "failed" }, from.elapsed().as_secs_f64()));
        // (cancelled when it was just finished: it is finished)
        let r = if r.is_err() && j.cancelled() { Err(CANCELLED.into()) } else { r };
        if let Ok(mut g) = j.result.lock() {
            *g = Some(r);
        }
    });
    job
}

/// Refuse to overwrite any of the project's own media, render into a hidden
/// temporary file next to the target, and only replace the target once the
/// export has fully succeeded. Panics inside the export become errors.
pub fn export_to(
    p: &Project,
    out: &std::path::Path,
    kind: ExportKind,
    range: Option<(f64, f64)>,
    scale: f32,
    loudness: Option<f32>,
    job: &ExportJob,
) -> Result<PathBuf, String> {
    let canon = |q: &std::path::Path| std::fs::canonicalize(q).ok();
    if let Some(o) = canon(out)
        && p.media.iter().any(|m| canon(&m.path).as_ref() == Some(&o)) {
            return Err("That file is used in this project. Choose a different name so the original isn't overwritten.".into());
        }
    // find out now, not after an hour of work, that it can't be written there
    if out.exists()
        && let Err(e) = std::fs::OpenOptions::new().write(true).open(out)
    {
        return Err(format!("{} can't be replaced: {e}.\n\nIf it is open in another program (a video player, for example), close it there, or choose another name.", out.display()));
    }
    let name = out.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "export".into());
    let ext = out.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_else(|| kind.ext().into());
    let tmp = out.with_file_name(format!(".{name}.camtux-part.{ext}"));
    if let Err(e) = std::fs::File::create(&tmp) {
        return Err(format!("CamTux can't write in {}: {e}", out.parent().unwrap_or(out).display()));
    }
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_export(p, &tmp, kind, range, scale, loudness, job)));
    let r = match r {
        Ok(Ok(())) if !job.cancelled() => put_in_place(&tmp, out),
        Ok(Ok(())) => Err(CANCELLED.into()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("internal error while exporting (please report it)".into()),
    };
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// Give a finished export its name. If the old file of that name can't be
/// replaced (on Windows: because a player has it open), the work isn't thrown
/// away: it gets the next free name.
fn put_in_place(tmp: &std::path::Path, out: &std::path::Path) -> Result<PathBuf, String> {
    let mut last = None;
    for _ in 0..10 {
        match crate::proc::rename(tmp, out) {
            Ok(()) => return Ok(out.to_path_buf()),
            Err(e) => last = Some(e),
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    let stem = out.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = out.extension().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    for n in 2..100 {
        let other = out.with_file_name(format!("{stem} ({n}).{ext}"));
        if !other.exists() && crate::proc::rename(tmp, &other).is_ok() {
            return Ok(other);
        }
    }
    Err(format!("could not move the export into place: {}", last.map(|e| e.to_string()).unwrap_or_default()))
}

/// Most files one ffmpeg opens for the sound. (With hundreds of cuts the
/// command would be longer than Windows allows, and slow everywhere.)
const MOST_INPUTS: usize = 24;

/// A file that goes when this does.
pub struct TempFile(pub PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn temp_name(ext: &str) -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    media::cache_dir().join(format!("work-{}-{}.{ext}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)))
}

/// The timeline's sound from `from` to `to`, ready to be put into another
/// ffmpeg command: a graph as it is, or, with many clips, one file mixed
/// beforehand (a few clips at a time, each one whole, so effects have no
/// seams).
/// What an export that was called off says.
pub const CANCELLED: &str = "Export cancelled";

fn sound(p: &Project, from: f64, to: f64, first: usize, clicks: bool, cancelled: &dyn Fn() -> bool, progress: &dyn Fn(f64)) -> anyhow::Result<(AudioGraph, Option<TempFile>)> {
    let graph = audio_graph_with(p, from, to, first, clicks);
    if graph.audible_clips <= MOST_INPUTS {
        return Ok((graph, None));
    }
    // the clips that sound, by when they start
    let mut ids: Vec<(f64, f64, Id)> = p.tracks.iter().filter(|t| !t.muted).flat_map(|t| &t.clips).filter(|c| c.end() > from && c.start < to && c.media_id().is_some()).map(|c| (c.start.max(from), c.end().min(to), c.id)).collect();
    ids.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mix = TempFile(temp_name("f32"));
    let rate = 48000.0;
    let total = ((to - from) * rate).round() as u64;
    let mut f = std::fs::OpenOptions::new().create(true).truncate(true).read(true).write(true).open(&mix.0)?;
    f.set_len(total * 8)?;
    let groups: Vec<_> = ids.chunks(MOST_INPUTS / 2).collect();
    for (n, g) in groups.iter().enumerate() {
        let mine: std::collections::HashSet<Id> = g.iter().map(|x| x.2).collect();
        let mut q = p.clone();
        for t in &mut q.tracks {
            t.clips.retain(|c| mine.contains(&c.id));
        }
        // (whole samples from the start)
        let a = from + ((g[0].0 - from) * rate).floor() / rate;
        let b = g.iter().map(|x| x.1).fold(a, f64::max);
        let part = audio_graph_with(&q, a, b, 0, clicks);
        if part.audible_clips == 0 {
            continue;
        }
        let (gargs, gfile) = graph_args(&part.filter);
        let _gfile = gfile.map(TempFile);
        let mut c = media::ffmpeg();
        c.args(&part.inputs).args(&gargs).args(["-map", "[aout]", "-f", "f32le", "-ar", "48000", "-ac", "2", "-"]).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = crate::system::spawn_helper(c)?;
        let err = collect_stderr(&mut child);
        let mut out = child.stdout.take().ok_or_else(|| anyhow::anyhow!("no output"))?;
        let mut at = ((a - from) * rate).round() as u64 * 8;
        let mut new = vec![0u8; 1 << 18];
        let mut old = vec![0u8; 1 << 18];
        loop {
            if cancelled() {
                let _ = child.kill();
                let _ = child.wait();
                anyhow::bail!("cancelled");
            }
            let mut have = 0;
            while have < new.len() {
                match out.read(&mut new[have..]) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => have += n,
                }
            }
            let have = (have / 8 * 8).min((total * 8).saturating_sub(at) as usize);
            if have == 0 {
                break;
            }
            use std::io::{Seek, SeekFrom};
            f.seek(SeekFrom::Start(at))?;
            f.read_exact(&mut old[..have])?;
            for (o, n) in old[..have].as_chunks_mut::<4>().0.iter_mut().zip(new[..have].as_chunks::<4>().0) {
                *o = (f32::from_le_bytes(*o) + f32::from_le_bytes(*n)).to_le_bytes();
            }
            f.seek(SeekFrom::Start(at))?;
            f.write_all(&old[..have])?;
            at += have as u64;
        }
        drop(out);
        let st = child.wait()?;
        if !st.success() {
            std::thread::sleep(std::time::Duration::from_millis(100));
            anyhow::bail!("could not mix the sound: {}", err.lock().map(|e| e.trim().to_string()).unwrap_or_default());
        }
        progress((n + 1) as f64 / groups.len() as f64);
    }
    drop(f);
    let inputs: Vec<OsString> = ["-f", "f32le", "-ar", "48000", "-ac", "2", "-i"].iter().map(OsString::from).chain([mix.0.clone().into_os_string()]).collect();
    let filter = format!("[{first}:a]aformat=sample_fmts=fltp:channel_layouts=stereo:sample_rates=48000,atrim=end_sample={total}[aout]");
    Ok((AudioGraph { inputs, filter, audible_clips: graph.audible_clips, pending_clicks: graph.pending_clicks }, Some(mix)))
}

/// Mix the timeline's speech into a 16 kHz mono file (no click sounds).
pub fn speech_wav(p: &Project, from: f64, to: f64, wav: &std::path::Path) -> anyhow::Result<()> {
    let (g, _mix) = sound(p, from, to, 0, false, &|| false, &|_| {})?;
    if g.audible_clips == 0 {
        anyhow::bail!("There is no sound to transcribe");
    }
    let (gargs, gfile) = graph_args(&g.filter);
    let _gfile = gfile.map(TempFile);
    let mut c = media::ffmpeg();
    c.arg("-y").args(&g.inputs).args(&gargs).args(["-map", "[aout]", "-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le"]).arg(wav);
    anyhow::ensure!(crate::system::run(c)?.status.success(), "could not mix the audio");
    Ok(())
}

/// Wait for ffmpeg to finish, or stop it when the export is cancelled.
/// False: cancelled.
fn finish_up(child: &mut Child, job: &ExportJob) -> anyhow::Result<Option<std::process::ExitStatus>> {
    loop {
        if let Some(st) = child.try_wait()? {
            return Ok(Some(st));
        }
        if job.cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(None);
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// A last look at what was made: a video whose sound is missing must never be
/// called finished.
fn check_sound(out: &std::path::Path, total: f64) -> anyhow::Result<()> {
    let mut c = media::ffprobe();
    c.args(["-v", "error", "-select_streams", "a:0", "-show_entries", "stream=duration", "-of", "csv=p=0"]).arg(out);
    let secs = crate::system::run(c).ok().and_then(|o| String::from_utf8_lossy(&o.stdout).trim().trim_end_matches(',').parse::<f64>().ok());
    match secs {
        Some(s) if s < total * 0.9 - 0.5 => anyhow::bail!("The video was made, but its sound stops after {s:.1} of {total:.1} seconds. Please report this at https://github.com/Triwarr/camtux/issues, with your project if you can."),
        _ => Ok(()),
    }
}

/// Colours of a video file: what every player assumes, and says so.
/// (Without it, players guess by the picture's size, and greens and reds come
/// out differently.)
pub const HD_COLOURS: [&str; 8] = ["-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv"];
/// The filter that goes with [`HD_COLOURS`].
pub const TO_HD: &str = "out_color_matrix=bt709:out_range=tv";
/// Filter that says so on every picture (ffmpeg 8 goes by the pictures, not
/// by the options).
pub const SAY_HD: &str = "setparams=color_primaries=bt709:color_trc=bt709:colorspace=bt709:range=tv";

fn collect_stderr(child: &mut Child) -> Arc<Mutex<String>> {
    let buf = Arc::new(Mutex::new(String::new()));
    if let Some(mut e) = child.stderr.take() {
        let b = buf.clone();
        std::thread::spawn(move || {
            let mut s = String::new();
            let _ = e.read_to_string(&mut s);
            *b.lock().unwrap() = s;
        });
    }
    buf
}

pub fn run_export(
    p: &Project,
    out: &std::path::Path,
    kind: ExportKind,
    range: Option<(f64, f64)>,
    scale: f32,
    loudness: Option<f32>,
    job: &ExportJob,
) -> anyhow::Result<()> {
    // export threads may build click tracks right away
    MAY_BLOCK.with(|b| b.set(true));
    let (from, to) = range.unwrap_or((0.0, p.duration()));
    if to - from < 0.05 {
        anyhow::bail!("Nothing to export: the timeline is empty");
    }
    let total = to - from;
    // optional loudness normalisation of the final mix (EBU R128 / LUFS)
    let finish = |g: &AudioGraph| -> (String, &'static str) {
        match loudness {
            // (it swallows the last tenth of a second: give it some more; and
            // it works at 192 kHz, which must not reach back into the mix,
            // where times are counted in samples; its own times skip, and
            // `-t` believes them)
            Some(i) => (format!("{};[aout]aformat=sample_rates=48000,apad=pad_dur=1,aresample=192000,loudnorm=I={i}:TP=-1.5:LRA=11,aresample=48000,asetpts=N/SR/TB,atrim=end_sample={}[afin]", g.filter, (total * 48000.0).round() as u64), "[afin]"),
            None => (g.filter.clone(), "[aout]"),
        }
    };
    if kind.is_video() {
        let out_w = ((p.width as f32 * scale.clamp(0.1, 1.0)).round() as u32).max(16);
        let out_h = ((out_w as f64 * p.height as f64 / p.width as f64).round() as u32).max(2);
        let even = format!("scale=trunc(iw/2)*2:trunc(ih/2)*2:{TO_HD},format=yuv420p,{SAY_HD}");
        let mut temps: Vec<TempFile> = vec![];
        let mut cmd = crate::proc::command("ffmpeg");
        cmd.args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(["-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{out_w}x{out_h}")])
            .args(["-r", &p.fps.to_string(), "-i", "-"]);
        // a GIF needs to know all its colours before the first picture is
        // written: the pictures wait in a file, not in memory
        let mut gif: Option<(PathBuf, PathBuf)> = None;
        let mut has_sound = false;
        match kind {
            ExportKind::Gif { fps } => {
                let (pics, colours) = (temp_name("mkv"), temp_name("png"));
                temps.extend([TempFile(pics.clone()), TempFile(colours.clone())]);
                cmd.args(["-filter_complex", &format!("[0:v]fps={fps},split[a][b];[a]palettegen=stats_mode=full[pal]")])
                    .args(["-map", "[b]", "-c:v", "ffv1", "-pix_fmt", "bgr0", "-t", &format!("{total:.3}")])
                    .arg(&pics)
                    .args(["-map", "[pal]", "-frames:v", "1", "-update", "1"])
                    .arg(&colours);
                gif = Some((pics, colours));
            }
            _ => {
                job.say("Mixing the sound…");
                let (graph, mix) = sound(p, from, to, 1, true, &|| job.cancelled(), &|s| job.at(s * 0.1))?;
                temps.extend(mix);
                has_sound = graph.audible_clips > 0;
                let (af, alabel) = finish(&graph);
                let (gargs, gfile) = graph_args(&format!("[0:v]{even}[v];{af}"));
                temps.extend(gfile.map(TempFile));
                cmd.args(&graph.inputs)
                    .args(&gargs)
                    .args(["-map", "[v]", "-map", alabel])
                    .args(HD_COLOURS);
                if let ExportKind::WebM { crf } = kind {
                    cmd.args(["-c:v", "libvpx-vp9", "-b:v", "0", "-crf", &crf.to_string(), "-row-mt", "1", "-deadline", "good", "-cpu-used", "4"])
                        .args(["-pix_fmt", "yuv420p", "-c:a", "libopus", "-b:a", "128k"]);
                } else if let ExportKind::Mp4 { crf } = kind {
                    cmd.args(["-c:v", "libx264", "-preset", "medium", "-crf", &crf.to_string(), "-pix_fmt", "yuv420p"])
                        .args(["-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart"]);
                }
                // backstop: never longer than the export range, whatever an
                // input does
                cmd.args(["-t", &format!("{total:.3}")]).arg(out);
            }
        }
        job.say("");
        cmd.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
        let mut child = crate::system::spawn_helper(cmd).map_err(|e| anyhow::anyhow!("could not start ffmpeg: {e}"))?;
        let err = collect_stderr(&mut child);
        let failed = |err: &Arc<Mutex<String>>| {
            std::thread::sleep(std::time::Duration::from_millis(100));
            anyhow::anyhow!("ffmpeg failed: {}", err.lock().map(|e| e.trim().to_string()).unwrap_or_default())
        };
        let mut stdin = child.stdin.take().unwrap();
        let mut renderer = Renderer::new(false);
        let n = (total * p.fps as f64).ceil() as u64;
        let share = if gif.is_some() { 0.8 } else { 1.0 };
        for i in 0..n {
            if job.cancelled() {
                break;
            }
            let t = from + i as f64 / p.fps as f64;
            let frame = renderer.render(p, t, out_w);
            if stdin.write_all(frame.data()).is_err() {
                break;
            }
            job.at((i + 1) as f64 / n.max(1) as f64 * share);
        }
        drop(stdin);
        drop(renderer);
        if job.cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(());
        }
        job.say("Finishing the file…");
        match finish_up(&mut child, job)? {
            None => return Ok(()),
            Some(st) if !st.success() => return Err(failed(&err)),
            _ => {}
        }
        if let Some((pics, colours)) = gif {
            job.say("Making the GIF…");
            let mut c = media::ffmpeg();
            c.args(["-y", "-i"])
                .arg(&pics)
                .arg("-i")
                .arg(&colours)
                .args(["-lavfi", "[0:v][1:v]paletteuse=dither=bayer:bayer_scale=4", "-loop", "0", "-t", &format!("{total:.3}")])
                .arg(out)
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
            let mut child = crate::system::spawn_helper(c)?;
            let err = collect_stderr(&mut child);
            match finish_up(&mut child, job)? {
                None => return Ok(()),
                Some(st) if !st.success() => return Err(failed(&err)),
                _ => {}
            }
        }
        if matches!(kind, ExportKind::Mp4 { .. }) && has_sound {
            check_sound(out, total)?;
        }
        job.at(1.0);
        return Ok(());
    }

    job.say("Mixing the sound…");
    let (graph, _mix) = sound(p, from, to, 0, true, &|| job.cancelled(), &|s| job.at(s * 0.7))?;
    let before = if _mix.is_some() { 0.7 } else { 0.0 };
    job.say("");
    if graph.audible_clips == 0 {
        anyhow::bail!("There is no audio on the timeline to export");
    }
    let (af, alabel) = finish(&graph);
    let (gargs, graph_file) = graph_args(&af);
    let _graph_file = graph_file.map(TempFile);
    let mut cmd = crate::proc::command("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-progress", "pipe:1"])
        .stdin(Stdio::null())
        .args(&graph.inputs)
        .args(&gargs)
        .args(["-map", alabel]);
    match kind {
        ExportKind::Mp3 { kbps } => cmd.args(["-c:a", "libmp3lame", "-b:a", &format!("{kbps}k")]),
        ExportKind::M4a { kbps } => cmd.args(["-c:a", "aac", "-b:a", &format!("{kbps}k"), "-movflags", "+faststart"]),
        ExportKind::Ogg { kbps } => cmd.args(["-c:a", "libvorbis", "-b:a", &format!("{kbps}k")]),
        ExportKind::Flac => cmd.args(["-c:a", "flac"]),
        _ => cmd.args(["-c:a", "pcm_s16le"]),
    };
    cmd.args(["-t", &format!("{total:.3}")]);
    cmd.arg(out).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = crate::system::spawn_helper(cmd).map_err(|e| anyhow::anyhow!("could not start ffmpeg: {e}"))?;
    let err = collect_stderr(&mut child);
    let stdout = child.stdout.take().unwrap();
    let j2 = job.clone();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if let Some(v) = line.strip_prefix("out_time_us=")
                && let Ok(us) = v.trim().parse::<f64>()
            {
                j2.at(before + (us / 1e6 / total).clamp(0.0, 1.0) * (1.0 - before));
            }
        }
    });
    let st = finish_up(&mut child, job)?;
    let _ = reader.join();
    let Some(st) = st else { return Ok(()) };
    if !st.success() {
        std::thread::sleep(std::time::Duration::from_millis(100));
        anyhow::bail!("ffmpeg failed: {}", err.lock().map(|e| e.trim().to_string()).unwrap_or_default());
    }
    job.at(1.0);
    Ok(())
}

/// Silent stretches inside a clip, as timeline (start, end) pairs, found with
/// ffmpeg silencedetect. `pad` seconds of each silence are kept on both sides.
pub fn detect_silences(p: &Project, clip: &Clip, noise_db: f32, min_len: f32, pad: f32) -> anyhow::Result<Vec<(f64, f64)>> {
    let m = clip.media_id().and_then(|id| p.media(id)).ok_or_else(|| anyhow::anyhow!("not a media clip"))?;
    if !media::is_safe_media_path(&m.path) {
        anyhow::bail!("media file is missing or not allowed: {}", m.path.display());
    }
    let mut c = crate::proc::command("ffmpeg");
    c.args(["-hide_banner", "-nostdin", "-loglevel", "info"])
        .args(["-ss", &format!("{:.4}", clip.src_in), "-t", &format!("{:.4}", clip.src_len())])
        .args(["-protocol_whitelist", media::PROTOCOLS, "-i"])
        .arg(&m.path)
        // (as it will sound: a hum that noise removal takes away is silence)
        .args(["-vn", "-af", &format!("{}silencedetect=noise={noise_db}dB:d={min_len}", if clip.audio_fx.noise_reduction { "aresample=48000,apad=pad_len=1200,afftdn=nf=-25,atrim=start_sample=1200,asetpts=N/SR/TB," } else { "" }), "-f", "null", "-"]);
    let out = crate::system::run(c)?;
    let log = String::from_utf8_lossy(&out.stderr);
    let mut res = vec![];
    let mut start: Option<f64> = None;
    let num = |l: &str, key: &str| -> Option<f64> {
        let i = l.find(key)? + key.len();
        l[i..].trim().split([' ', '|']).next()?.trim().parse().ok()
    };
    for l in log.lines() {
        if let Some(v) = num(l, "silence_start:") {
            start = Some(v.max(0.0));
        } else if let Some(v) = num(l, "silence_end:")
            && let Some(s0) = start.take() {
                res.push((s0, v));
            }
    }
    if let Some(s0) = start {
        res.push((s0, clip.src_len()));
    }
    let pad = pad as f64;
    Ok(res
        .into_iter()
        .map(|(a, b)| (clip.start + a / clip.speed + pad, clip.start + b / clip.speed - pad))
        .map(|(a, b)| (a.max(clip.start), b.min(clip.end())))
        .filter(|(a, b)| b - a > 0.05)
        .collect())
}

/// The sound of the editor's playback (see [`crate::player`]).
#[derive(Default)]
pub struct AudioPreview {
    player: Option<crate::player::Player>,
    /// Click windows this playback is waiting for.
    pending_clicks: Vec<PendingClick>,
    /// The player has something to play (not: the picture plays alone).
    sounding: bool,
}

/// The timeline's sound from `from` to `to`, in pieces. Opening every clip
/// up to the end takes long when there are many, and nothing is heard until
/// all are open: so only what comes first is opened first.
pub fn audio_parts(p: &Project, from: f64, to: f64) -> (Vec<crate::player::Part>, Vec<PendingClick>) {
    const FEW: usize = 8;
    const FIRST: f64 = 12.0;
    const NEXT: f64 = 45.0;
    let sounding = p.tracks.iter().filter(|t| !t.muted).flat_map(|t| &t.clips).filter(|c| c.end() > from && c.start < to && !c.mute_audio && c.media_id().is_some()).count();
    let mut cuts = vec![from];
    if sounding > FEW {
        let mut starts: Vec<f64> = p.tracks.iter().filter(|t| !t.muted).flat_map(|t| &t.clips).filter(|c| !c.mute_audio && c.media_id().is_some()).map(|c| c.start).collect();
        starts.sort_by(f64::total_cmp);
        // (many short clips: shorter pieces, or the command gets too long)
        let reach = |a: f64, most: f64| {
            let i = starts.partition_point(|s| *s <= a);
            starts.get(i + MOST_INPUTS).copied().unwrap_or(f64::MAX).clamp(a + 1.0, a + most)
        };
        let mut t = reach(from, FIRST);
        while t < to - 2.0 {
            cuts.push(t);
            t = reach(t, NEXT);
        }
    }
    cuts.push(to);
    let mut pending: Vec<PendingClick> = vec![];
    // last piece first: click windows asked for last are built first
    let mut parts: Vec<_> = cuts
        .windows(2)
        .rev()
        .map(|w| {
            let graph = audio_graph(p, w[0], w[1], 0);
            for n in &graph.pending_clicks {
                match pending.iter_mut().find(|q| q.key == n.key) {
                    Some(q) => (q.from, q.to) = (q.from.min(n.from), q.to.max(n.to)),
                    None => pending.push(n.clone()),
                }
            }
            crate::player::Part { graph, secs: w[1] - w[0] }
        })
        .collect();
    parts.reverse();
    pending.sort_by(|a, b| a.from.total_cmp(&b.from));
    (parts, pending)
}

/// Do two versions of a project sound the same? (Then an edit needn't
/// interrupt the sound of a running playback.)
pub fn sounds_the_same(a: &Project, b: &Project) -> bool {
    let what = |p: &Project| {
        // (a clip that is cut without anything else sounds like before)
        let mut p = p.clone();
        for t in &mut p.tracks {
            t.sort();
            let mut i = 0;
            while i + 1 < t.clips.len() {
                let (a, b) = (&t.clips[i], &t.clips[i + 1]);
                let plain = |c: &Clip| (c.fade_in, c.fade_out) == (0.0, 0.0) && c.audio_fx == Default::default();
                let seamless = a.media_id().is_some()
                    && a.media_id() == b.media_id()
                    && (a.end() - b.start).abs() < 1e-4
                    && (a.src_in + a.src_len() - b.src_in).abs() < 1e-4
                    && (a.speed, a.volume, a.mute_audio) == (b.speed, b.volume, b.mute_audio)
                    && a.envelope == b.envelope
                    && a.cursor == b.cursor
                    && plain(a)
                    && plain(b);
                if seamless {
                    let end = b.end();
                    t.clips.remove(i + 1);
                    t.clips[i].duration = end - t.clips[i].start;
                } else {
                    i += 1;
                }
            }
        }
        let p = &p;
        let g = audio_graph_without_clicks(p, 0.0, p.duration(), 0);
        let clicks: Vec<_> = p
            .tracks
            .iter()
            .filter(|t| !t.muted)
            .flat_map(|t| &t.clips)
            .filter(|c| c.cursor.click_sound && !c.mute_audio)
            .map(|c| (c.media_id(), c.start, c.duration, c.src_in, c.speed, c.cursor.click_volume))
            .collect();
        (g.inputs, g.filter, clicks)
    };
    what(a) == what(b)
}

impl AudioPreview {
    /// Click windows this playback left out because they were still building.
    pub fn pending_clicks(&self) -> &[PendingClick] {
        &self.pending_clicks
    }
    pub fn pending_clicks_mut(&mut self) -> &mut Vec<PendingClick> {
        &mut self.pending_clicks
    }
    pub fn clear_pending_clicks(&mut self) {
        self.pending_clicks.clear();
    }

    /// The sound card changed: playback has to start again (asked once).
    pub fn lost(&self) -> bool {
        self.player.as_ref().is_some_and(|p| p.lost())
    }

    /// The sound has run dry: decoding didn't keep up (asked once).
    pub fn hungry(&self) -> bool {
        self.sounding && self.player.as_ref().is_some_and(|p| p.hungry())
    }

    /// The files whose sound playing from `from` on needs, and about which
    /// ffprobe has to be asked first (which can take a while).
    pub fn unknown(p: &Project, from: f64) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = vec![];
        for c in p.tracks.iter().filter(|t| !t.muted).flat_map(|t| &t.clips).filter(|c| c.end() > from && !c.mute_audio && c.volume > 0.0) {
            if let Some(m) = c.media_id().and_then(|id| p.media(id)).filter(|m| m.has_audio && !v.contains(&m.path))
                && media::is_safe_media_path(&m.path)
                && !media::sound_known(&m.path)
            {
                v.push(m.path.clone());
            }
        }
        v
    }

    /// Get the sound from `from` on ready; it plays from the gate's start.
    pub fn start(&mut self, p: &Project, from: f64, gate: &std::sync::Arc<crate::player::Gate>) {
        self.stop();
        let to = p.duration();
        let (parts, pending) = if to - from < 0.05 { Default::default() } else { audio_parts(p, from, to) };
        self.pending_clicks = pending;
        self.sounding = false;
        if parts.iter().all(|p| p.graph.audible_clips == 0) {
            gate.arrive(std::time::Duration::ZERO);
            return;
        }
        if self.player.as_ref().is_some_and(|p| !p.works()) {
            self.player = None;
        }
        self.sounding = true;
        self.player.get_or_insert_with(crate::player::Player::new).play(parts, gate.clone());
    }

    /// The project was edited while it plays (from `began` on the timeline,
    /// `ago` seconds ago): the sound changes over without a gap. False: it
    /// has to start again for that.
    pub fn change(&mut self, p: &Project, began: f64, ago: f64) -> bool {
        let Some(player) = self.player.as_ref().filter(|p| self.sounding && p.works()) else { return false };
        // (time to get it ready; what plays meanwhile is the old one)
        let secs = ago + 0.25;
        let (from, to) = (began + secs, p.duration());
        let (parts, pending) = if to - from < 0.05 { Default::default() } else { audio_parts(p, from, to) };
        self.pending_clicks = pending;
        player.change(parts, secs);
        true
    }

    #[cfg(test)]
    pub fn with_player(player: crate::player::Player) -> Self {
        Self { player: Some(player), ..Default::default() }
    }

    pub fn stop(&mut self) {
        self.sounding = false;
        // what a stopped playback waited for is nobody's business any more,
        // and windows it queued but nobody started aren't built (a restart
        // asks again for what it needs)
        let keys: Vec<PathBuf> = self.pending_clicks.drain(..).map(|p| p.key).collect();
        cancel_queued_clicks(&keys);
        if let Some(p) = &self.player {
            p.stop();
        }
    }
}

pub fn which(bin: &str) -> bool {
    crate::proc::on_path(bin)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Test media: $CAMTUX_TESTMEDIA if set, otherwise generated once with
    /// ffmpeg's built-in test sources (skipped when ffmpeg is unavailable).
    fn test_media() -> Option<PathBuf> {
        if let Some(d) = std::env::var_os("CAMTUX_TESTMEDIA") {
            return Some(PathBuf::from(d));
        }
        if !crate::media::tool_available("ffmpeg") {
            return None;
        }
        static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
        DIR.get_or_init(|| {
            let d = std::env::temp_dir().join(format!("camtux-gen-media-{}", std::process::id()));
            std::fs::create_dir_all(&d).ok()?;
            let make = |args: &[&str], out: &str| -> bool {
                crate::proc::command("ffmpeg")
                    .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
                    .args(args)
                    .arg(d.join(out))
                    .status()
                    .map(|s| s.success())
                    .unwrap_or(false)
            };
            let ok = make(&["-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=30:duration=6", "-f", "lavfi", "-i", "sine=frequency=440:duration=6", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"], "clip.mp4")
                && make(&["-f", "lavfi", "-i", "sine=frequency=220:duration=8", "-c:a", "libmp3lame"], "song.mp3")
                && make(&["-f", "lavfi", "-i", "color=c=orange:size=400x300,format=rgba", "-frames:v", "1"], "logo.png")
                && make(&["-f", "lavfi", "-i", "aevalsrc='if(between(t,2,4),0,0.3*sin(2*PI*440*t))':s=44100:d=6", "-c:a", "libmp3lame"], "gap.mp3");
            ok.then_some(d)
        })
        .clone()
    }
    

    /// End-to-end: needs ffmpeg and the media in $CAMTUX_TESTMEDIA.
    #[test]
    fn export_everything() {
        let Some(dir) = test_media() else { return };
        let mut p = Project { width: 1280, height: 720, ..Default::default() };
        let mut ids = vec![];
        for f in ["clip.mp4", "song.mp3", "logo.png"] {
            let id = p.new_id();
            p.media.push(crate::media::probe(&dir.join(f), id).unwrap());
            ids.push(id);
        }
        assert_eq!(p.media[1].kind, MediaKind::Audio);
        assert_eq!(p.media[2].kind, MediaKind::Image);
        // video 0-6 with fade-in transition
        let mut v = p.make_clip(ClipContent::Media { media_id: ids[0] }, 0.0, 6.0);
        v.trans_in = Some(Transition { kind: TransitionKind::Fade, duration: 1.0 });
        v.trans_out = Some(Transition { kind: TransitionKind::SlideLeft, duration: 1.0 });
        p.place_clip(v, 0);
        // mp3 under it, trimmed, with fades and volume
        let mut a = p.make_clip(ClipContent::Media { media_id: ids[1] }, 1.0, 4.0);
        a.src_in = 2.0;
        a.fade_in = 0.5;
        a.fade_out = 1.0;
        a.volume = 0.5;
        p.place_clip(a, 1);
        let mut img = p.make_clip(ClipContent::Media { media_id: ids[2] }, 0.5, 3.0);
        img.xform = Xform { cx: 1050.0, cy: 160.0, scale: 0.5, rotation: 10.0 };
        let ti = p.add_track();
        p.place_clip(img, ti);
        let ti = p.add_track();
        let mut t = p.make_clip(ClipContent::Text(TextAnn { text: "Hello CamTux\nsecond line".into(), ..Default::default() }), 0.0, 6.0);
        t.xform = Xform { cx: 640.0, cy: 600.0, scale: 1.0, rotation: 0.0 };
        p.place_clip(t, ti);
        let ti = p.add_track();
        let mut ar = p.make_clip(ClipContent::Shape(ShapeAnn::new(ShapeKind::Arrow)), 0.0, 6.0);
        ar.xform = Xform { cx: 300.0, cy: 300.0, scale: 1.0, rotation: -30.0 };
        p.place_clip(ar, ti);
        let ti = p.add_track();
        let mut bl = p.make_clip(ClipContent::Shape(ShapeAnn::new(ShapeKind::Blur)), 0.0, 3.0);
        bl.xform = Xform { cx: 900.0, cy: 450.0, scale: 0.8, rotation: 0.0 };
        p.place_clip(bl, ti);
        let mut sp = p.make_clip(ClipContent::Shape(ShapeAnn::new(ShapeKind::Spotlight)), 3.0, 3.0);
        sp.xform = Xform { cx: 640.0, cy: 360.0, scale: 0.8, rotation: 0.0 };
        p.place_clip(sp, ti);
        let zid = p.new_id();
        p.zooms.push(ZoomKey { id: zid, time: 2.0, ramp: 0.5, scale: 2.0, cx: 300.0, cy: 300.0, auto: false });
        let zid = p.new_id();
        p.zooms.push(ZoomKey { id: zid, time: 3.0, ramp: 0.5, scale: 1.0, cx: 640.0, cy: 360.0, auto: false });

        // project round trip
        let out_dir = std::env::temp_dir().join("camtux-test");
        let _ = std::fs::create_dir_all(&out_dir);
        p.save(&out_dir.join("t.camtux")).unwrap();
        let p = Project::load(&out_dir.join("t.camtux")).unwrap();

        // stills via the preview renderer
        let mut r = Renderer::new(false);
        for t in [0.5, 1.5, 2.6, 4.0, 5.7] {
            r.render(&p, t, 1280).save_png(out_dir.join(format!("still_{t}.png"))).unwrap();
        }

        for (name, kind) in [
            ("out.mp4", ExportKind::Mp4 { crf: 23 }),
            ("out.mp3", ExportKind::Mp3 { kbps: 192 }),
            ("out.webm", ExportKind::WebM { crf: 36 }),
            ("out.gif", ExportKind::Gif { fps: 12 }),
            ("out.flac", ExportKind::Flac),
            ("out.m4a", ExportKind::M4a { kbps: 128 }),
            ("out.ogg", ExportKind::Ogg { kbps: 128 }),
        ] {
            let job = ExportJob::new(out_dir.join(name));
            let t0 = std::time::Instant::now();
            run_export(&p, &out_dir.join(name), kind, None, if matches!(kind, ExportKind::Gif { .. }) { 0.4 } else { 1.0 }, None, &job).unwrap();
            eprintln!("{name}: {:.1}s", t0.elapsed().as_secs_f32());
            assert_eq!(job.fraction(), 1.0);
        }
        // mp3-only editing: cut a range out of the song and export
        let mut q = Project::default();
        let id = q.new_id();
        q.media.push(crate::media::probe(&dir.join("song.mp3"), id).unwrap());
        let c = q.make_clip(ClipContent::Media { media_id: id }, 0.0, 8.0);
        q.place_clip(c, 0);
        q.cut_range(2.0, 5.0, true);
        let job = ExportJob::new(out_dir.join("cut.mp3"));
        run_export(&q, &out_dir.join("cut.mp3"), ExportKind::Mp3 { kbps: 128 }, None, 1.0, Some(-14.0), &job).unwrap();
    }

    #[test]
    fn audio_features() {
        let Some(dir) = test_media() else { return };
        let gap = dir.join("gap.mp3");
        assert!(gap.exists(), "make gap.mp3 first");
        let mut p = Project::default();
        let id = p.new_id();
        p.media.push(crate::media::probe(&gap, id).unwrap());
        let mut c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 6.0);
        let sil = detect_silences(&p, &c, -40.0, 0.8, 0.1).unwrap();
        eprintln!("silences: {sil:?}");
        assert_eq!(sil.len(), 1);
        assert!((sil[0].0 - 2.1).abs() < 0.1 && (sil[0].1 - 3.9).abs() < 0.1);
        // 2x speed, fade the first second down to zero, effects on
        c.speed = 2.0;
        c.duration = 3.0;
        c.envelope = vec![(0.0, 1.0), (1.0, 0.0)];
        c.audio_fx = AudioFx { compressor: true, mono: true, bass: 6.0, treble: -3.0, noise_reduction: true, leveling: false };
        p.place_clip(c, 0);
        let out = std::env::temp_dir().join("camtux-test/env.wav");
        // (its own folder: don't rely on another test having made it)
        let _ = std::fs::create_dir_all(out.parent().unwrap());
        let job = ExportJob::new(out.clone());
        run_export(&p, &out, ExportKind::Wav, None, 1.0, None, &job).unwrap();
        let m = crate::media::probe(&out, 9).unwrap();
        eprintln!("env.wav duration {}", m.duration);
        assert!((m.duration - 3.0).abs() < 0.05);
    }

    #[test]
    fn video_looks() {
        let Some(dir) = test_media() else { return };
        let mut p = Project { width: 1280, height: 720, ..Default::default() };
        let id = p.new_id();
        p.media.push(crate::media::probe(&dir.join("clip.mp4"), id).unwrap());
        // background clip: warm, vignette, lift/gain
        let mut a = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 6.0);
        a.look.temperature = 0.8;
        a.look.vignette = 0.8;
        a.look.gain = [1.0, 0.9, 0.9];
        a.look.lift = [0.0, 0.0, 0.15];
        p.place_clip(a, 0);
        // picture-in-picture: cropped, rounded, border, shadow, animated, green keyed out, grey
        let mut b = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 6.0);
        b.xform = Xform { cx: 900.0, cy: 220.0, scale: 0.35, rotation: 0.0 };
        b.end_xform = Some(Xform { cx: 380.0, cy: 470.0, scale: 0.45, rotation: -8.0 });
        b.look.crop = [100.0, 40.0, 100.0, 40.0];
        b.look.corner = 30.0;
        b.look.border = 6.0;
        b.look.shadow = 40.0;
        b.look.chroma = true;
        b.look.chroma_color = [0, 255, 0];
        b.look.saturation = 0.0;
        b.trans_in = Some(Transition { kind: TransitionKind::Pop, duration: 0.6 });
        let ti = p.add_track();
        p.place_clip(b, ti);
        let mut t = p.make_clip(ClipContent::Text(TextAnn { text: "typewriter effect".into(), typewriter: 2.0, ..Default::default() }), 0.0, 6.0);
        t.xform.cy = 640.0;
        let ti = p.add_track();
        p.place_clip(t, ti);
        let out_dir = std::env::temp_dir().join("camtux-test");
        let _ = std::fs::create_dir_all(&out_dir);
        let mut r = Renderer::new(false);
        for t in [0.3, 1.0, 3.0, 5.5] {
            r.render(&p, t, 1280).save_png(out_dir.join(format!("look_{t}.png"))).unwrap();
        }
        // vertical canvas with blurred background fill + an inverting LUT
        let lut = out_dir.join("invert.cube");
        let mut txt = String::from("LUT_3D_SIZE 2\n");
        for bb in 0..2 { for g in 0..2 { for rr in 0..2 { txt.push_str(&format!("{} {} {}\n", 1 - rr, 1 - g, 1 - bb)); } } }
        std::fs::write(&lut, txt).unwrap();
        let mut q = Project { width: 720, height: 1280, ..Default::default() };
        let id = q.new_id();
        q.media.push(crate::media::probe(&dir.join("clip.mp4"), id).unwrap());
        let mut c = q.make_clip(ClipContent::Media { media_id: id }, 0.0, 6.0);
        c.look.blur_fill = true;
        c.look.lut = Some(lut);
        c.look.lut_mix = 1.0;
        q.place_clip(c, 0);
        r.render(&q, 2.0, 720).save_png(out_dir.join("vertical.png")).unwrap();
    }

    #[test]
    fn long_envelope_exports() {
        let Some(dir) = test_media() else { return };
        let mut p = Project::default();
        let id = p.new_id();
        p.media.push(crate::media::probe(&dir.join("song.mp3"), id).unwrap());
        let mut c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 8.0);
        // 1200 alternating points: far beyond the old nesting limit
        c.envelope = (0..1200).map(|i| (i as f64 * 0.0066, if i % 2 == 0 { 1.0 } else { 0.3 })).collect();
        p.place_clip(c, 0);
        let out = std::env::temp_dir().join("camtux-test/long_env.mp3");
        // (its own folder: don't rely on another test having made it)
        let _ = std::fs::create_dir_all(out.parent().unwrap());
        let job = ExportJob::new(out.clone());
        export_to(&p, &out, ExportKind::Mp3 { kbps: 128 }, None, 1.0, None, &job).unwrap();
        assert!(out.exists());
        // exporting over a source file is refused and leaves it intact
        let src = dir.join("song.mp3");
        let before = std::fs::metadata(&src).unwrap().len();
        assert!(export_to(&p, &src, ExportKind::Mp3 { kbps: 128 }, None, 1.0, None, &job).is_err());
        assert_eq!(std::fs::metadata(&src).unwrap().len(), before);
    }

    #[test]
    fn envelope_simplification_keeps_duck_shapes() {
        // 1500 ducked phrases = 6000 corner points: all must survive exactly
        let mut pts = vec![];
        for k in 0..1500 {
            let t = k as f64 * 3.0;
            pts.extend([(t, 1.0), (t + 0.4, 0.25), (t + 1.6, 0.25), (t + 2.0, 1.0)]);
        }
        assert_eq!(simplify_envelope(&pts).len(), pts.len());
        // collinear points are dropped, ends kept
        let line: Vec<(f64, f32)> = (0..100).map(|i| (i as f64, 0.5)).collect();
        assert_eq!(simplify_envelope(&line), vec![(0.0, 0.5), (99.0, 0.5)]);
        // far beyond the cap: reduced, first and last kept
        let noisy: Vec<(f64, f32)> = (0..20000).map(|i| (i as f64 * 0.01, ((i * 7919) % 100) as f32 / 50.0)).collect();
        let s = simplify_envelope(&noisy);
        assert!(s.len() <= MAX_ENVELOPE_POINTS);
        assert_eq!(s.first(), noisy.first());
        assert_eq!(s.last(), noisy.last());
    }

    #[test]
    fn envelope_tree_matches_model() {
        if !crate::media::tool_available("ffmpeg") {
            return;
        }
        let mut c = Project::default().make_clip(ClipContent::Text(TextAnn::default()), 0.0, 10.0);
        c.envelope = (0..500).map(|i| (i as f64 * 0.017, ((i * 37) % 21) as f32 / 10.0)).collect();
        c.sort_envelope();
        let expr = envelope_expr(&c.envelope, "t");
        // feed a constant 1.0 signal through the envelope and read it back
        let out = crate::proc::command("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-f", "lavfi", "-i", "aevalsrc=1:s=8000:d=10:n=1"])
            .args(["-af", &format!("volume='{expr}':eval=frame"), "-f", "f32le", "-ac", "1", "-"])
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let samples: Vec<f32> = out.stdout.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
        for i in (0..samples.len()).step_by(97) {
            let t = i as f64 / 8000.0;
            let want = c.env_gain(t);
            assert!((samples[i] - want).abs() < 0.01, "t={t}: ffmpeg {} vs model {want}", samples[i]);
        }
    }
}

#[cfg(test)]
mod click_tests {
    use super::*;

    /// Tests that make click windows fail, or forget failures (which is
    /// process-wide), take turns.
    static FAILURES: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn press_log(dir: &std::path::Path, name: &str, times: &[f32]) -> PathBuf {
        let mut samples = vec![crate::media::CursorSample(0.0, 0.0, 0.0, 0, 0)];
        for &t in times {
            samples.push(crate::media::CursorSample(t, 0.0, 0.0, 1, 0));
            samples.push(crate::media::CursorSample(t + 0.1, 0.0, 0.0, 0, 0));
        }
        let lp = dir.join(name);
        std::fs::write(&lp, serde_json::to_string(&crate::media::CursorLog { layer: false, samples, images: vec![] }).unwrap()).unwrap();
        lp
    }

    fn gray_video(path: &std::path::Path, secs: f64) -> bool {
        crate::proc::command("ffmpeg")
            .args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", &format!("color=c=gray:s=160x90:d={secs}"), "-pix_fmt", "yuv420p"])
            .arg(path)
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    /// Export `p` as WAV on its own thread (export threads may block), with
    /// a timeout so a hang fails the test; returns mono 48 kHz samples.
    fn export_pcm(p: &Project, dir: &std::path::Path, name: &str) -> Vec<i16> {
        let out = dir.join(name);
        let (tx, rx) = std::sync::mpsc::channel();
        let (p2, o2, d2) = (p.clone(), out.clone(), dir.to_path_buf());
        std::thread::spawn(move || {
            CACHE_OVERRIDE.with(|c| *c.borrow_mut() = Some(d2));
            let job = ExportJob::new(o2.clone());
            let _ = tx.send(run_export(&p2, &o2, ExportKind::Wav, None, 1.0, None, &job).map_err(|e| e.to_string()));
        });
        rx.recv_timeout(std::time::Duration::from_secs(90)).expect("export hung").unwrap();
        let pcm = crate::proc::command("ffmpeg").args(["-loglevel", "error", "-i"]).arg(&out).args(["-f", "s16le", "-ac", "1", "-ar", "48000", "-"]).output().unwrap().stdout;
        pcm.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).collect()
    }

    fn loud(s: &[i16], t: f64, len: f64) -> u16 {
        let a = ((t * 48000.0) as usize).min(s.len());
        let b = (((t + len) * 48000.0) as usize).min(s.len());
        s[a..b].iter().map(|v| v.unsigned_abs()).max().unwrap_or(0)
    }

    fn with_cache(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("camtux-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = Some(dir.clone()));
        dir
    }

    /// (Generous: under a parallel test run other tests' windows share the
    /// two workers.)
    fn wait_for(key: &std::path::Path) {
        for _ in 0..4800 {
            if !is_building(key) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        panic!("{} still building", key.display());
    }

    /// H2 from re-review #7: a recording with no other audio, split in two;
    /// the first piece has no clicks, the second does. The export must finish.
    #[test]
    fn click_only_export_with_an_empty_first_piece_finishes() {
        let dir = with_cache("h2");
        let video = dir.join("screen.mp4");
        if !gray_video(&video, 4.0) {
            return;
        }
        let lp = press_log(&dir, "cursor.json", &[3.0]);
        let mut p = Project { width: 160, height: 90, ..Default::default() };
        let id = p.new_id();
        p.media.push(MediaItem { id, path: video, kind: MediaKind::Video, duration: 4.0, width: 160, height: 90, has_audio: false, cursor_log: Some(lp), cursor_layer: false });
        let mut c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 4.0);
        c.cursor.click_sound = true;
        let cid = c.id;
        p.tracks[0].clips.push(c);
        p.split_clip(cid, 2.0).unwrap();
        MAY_BLOCK.with(|b| b.set(true));
        let graph = audio_graph(&p, 0.0, 4.0, 0);
        MAY_BLOCK.with(|b| b.set(false));
        assert_eq!(graph.inputs.iter().filter(|a| a.to_string_lossy().ends_with(".mka")).count(), 1, "only the piece with a click gets an input");
        // an MP4 too (video + click-only audio)
        let out = dir.join("h2.mp4");
        let (tx, rx) = std::sync::mpsc::channel();
        let (p2, o2, d2) = (p.clone(), out.clone(), dir.clone());
        std::thread::spawn(move || {
            CACHE_OVERRIDE.with(|c| *c.borrow_mut() = Some(d2));
            let job = ExportJob::new(o2.clone());
            let _ = tx.send(run_export(&p2, &o2, ExportKind::Mp4 { crf: 30 }, None, 1.0, None, &job).map_err(|e| e.to_string()));
        });
        rx.recv_timeout(std::time::Duration::from_secs(90)).expect("export hung").unwrap();
        assert!((crate::media::probe(&out, 1).unwrap().duration - 4.0).abs() < 0.2);
        let s = export_pcm(&p, &dir, "h2.wav");
        assert!((s.len() as f64 / 48000.0 - 4.0).abs() < 0.1, "{} s", s.len() as f64 / 48000.0);
        assert!(loud(&s, 3.0, 0.02) > 2000, "no click at 3 s");
        assert!(loud(&s, 1.0, 0.5) < 50);
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A1 from re-review #9: two media of different lengths share one cursor
    /// log (`screen.mp4` + `screen.mov`), the short one used first. The long
    /// one's late clicks must still play and the export must not hang.
    #[test]
    fn media_sharing_a_cursor_log_get_all_their_clicks() {
        let dir = with_cache("a1");
        let (short, long) = (dir.join("screen.mp4"), dir.join("screen.mov"));
        if !gray_video(&short, 2.0) || !gray_video(&long, 20.0) {
            return;
        }
        let lp = press_log(&dir, "cursor.json", &[1.0, 10.0]);
        let mut p = Project { width: 160, height: 90, ..Default::default() };
        let (a, b) = (p.new_id(), p.new_id());
        p.media.push(MediaItem { id: a, path: short, kind: MediaKind::Video, duration: 2.0, width: 160, height: 90, has_audio: false, cursor_log: Some(lp.clone()), cursor_layer: false });
        p.media.push(MediaItem { id: b, path: long, kind: MediaKind::Video, duration: 20.0, width: 160, height: 90, has_audio: false, cursor_log: Some(lp), cursor_layer: false });
        // the short one first: its clicks get cached
        let mut c = p.make_clip(ClipContent::Media { media_id: a }, 0.0, 2.0);
        c.cursor.click_sound = true;
        p.tracks[0].clips.push(c);
        let s = export_pcm(&p, &dir, "short.wav");
        assert!(loud(&s, 1.0, 0.02) > 2000);
        // then the long one: source 9–19 s at 0 s and source 0–5 s at 10 s
        p.tracks[0].clips.clear();
        let mut c1 = p.make_clip(ClipContent::Media { media_id: b }, 0.0, 10.0);
        c1.src_in = 9.0;
        c1.cursor.click_sound = true;
        let mut c2 = p.make_clip(ClipContent::Media { media_id: b }, 10.0, 5.0);
        c2.cursor.click_sound = true;
        p.tracks[0].clips.push(c1);
        p.tracks[0].clips.push(c2);
        let s = export_pcm(&p, &dir, "long.wav");
        assert!((s.len() as f64 / 48000.0 - 15.0).abs() < 0.1);
        assert!(loud(&s, 1.0, 0.02) > 2000, "the press at 10 s (source) belongs at 1 s");
        assert!(loud(&s, 11.0, 0.02) > 2000, "the press at 1 s (source) belongs at 11 s");
        assert!(loud(&s, 4.0, 5.0) < 50 && loud(&s, 12.0, 2.5) < 50);
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Windows tile: a click across a window boundary, and a sped-up clip.
    #[test]
    fn clicks_across_windows_and_speeds() {
        let dir = with_cache("tile");
        let video = dir.join("screen.mp4");
        if !gray_video(&video, 2.0) {
            return;
        }
        let edge = CLICK_CHUNK as f32 - 0.01;
        let lp = press_log(&dir, "cursor.json", &[edge, CLICK_CHUNK as f32 + 4.0]);
        let mut p = Project { width: 160, height: 90, ..Default::default() };
        let id = p.new_id();
        // the media is claimed long (the windows don't care)
        p.media.push(MediaItem { id, path: video, kind: MediaKind::Video, duration: CLICK_CHUNK + 10.0, width: 160, height: 90, has_audio: false, cursor_log: Some(lp), cursor_layer: false });
        let mut c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 1.0);
        c.src_in = CLICK_CHUNK - 0.5;
        c.cursor.click_sound = true;
        p.tracks[0].clips.push(c);
        // source 304 s at 2× speed: from 1 s, source starts at 300 s → 3 s
        let mut f = p.make_clip(ClipContent::Media { media_id: id }, 1.0, 3.0);
        f.src_in = CLICK_CHUNK;
        f.speed = 2.0;
        f.cursor.click_sound = true;
        p.tracks[0].clips.push(f);
        let s = export_pcm(&p, &dir, "tile.wav");
        // the boundary click: its head in window 0, its tail in window 1
        let at = 0.49;
        assert!(loud(&s, at, 0.01) > 2000, "head of the boundary click");
        assert!(loud(&s, at + 0.012, 0.01) > 200, "tail of the boundary click");
        assert!(loud(&s, 2.99, 0.03) > 1000, "sped-up click at 3 s: {} / {:?}", loud(&s, 2.99, 0.03), s.iter().enumerate().max_by_key(|(_, v)| v.unsigned_abs()).map(|(i, v)| (i as f64 / 48000.0, *v)));
        assert!(loud(&s, 1.5, 1.2) < 50);
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Every input keeps its last samples and the mix is exactly as long as
    /// the project, with the mixer and without (a lone input).
    #[test]
    fn late_clips_keep_their_end() {
        let dir = with_cache("late");
        let src = dir.join("tone.mp4");
        let ok = crate::proc::command("ffmpeg")
            .args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", "sine=f=440:d=10", "-c:a", "aac"])
            .arg(&src)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            return;
        }
        let mut p = Project::default();
        let id = p.new_id();
        p.media.push(MediaItem { id, path: src, kind: MediaKind::Audio, duration: 10.0, width: 0, height: 0, has_audio: true, cursor_log: None, cursor_layer: false });
        // source 2–5 s at 1–4 s, and source 0–0.5 s at 0–0.5 s on another track
        let mut a = p.make_clip(ClipContent::Media { media_id: id }, 1.0, 3.0);
        a.src_in = 2.0;
        p.tracks[0].clips.push(a);
        let b = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 0.5);
        let ti = p.add_track();
        p.tracks[ti].clips.push(b);
        let s = export_pcm(&p, &dir, "late.wav");
        assert!((s.len() as f64 / 48000.0 - 4.0).abs() < 0.01, "{} s", s.len() as f64 / 48000.0);
        assert!(loud(&s, 3.9, 0.09) > 1500, "the end of the late clip is missing: {}", loud(&s, 3.9, 0.09));
        assert!(loud(&s, 0.493, 0.006) > 1500, "the short clip lost its last frame: {}", loud(&s, 0.493, 0.006));
        assert!(loud(&s, 0.6, 0.3) < 50);
        // the late clip alone (one input, no mixer)
        p.tracks.retain(|t| t.clips.iter().any(|c| c.start == 1.0));
        let s = export_pcm(&p, &dir, "alone.wav");
        assert!((s.len() as f64 / 48000.0 - 4.0).abs() < 0.01, "alone: {} s", s.len() as f64 / 48000.0);
        assert!(loud(&s, 3.9, 0.09) > 1500, "alone: the end is missing");
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// C1 from re-review #10: Play on a 4-hour recording with a click every
    /// 30 s. The windows go through the shared workers (never more than
    /// CLICK_WORKERS encoders), in the order playback reaches them, and a
    /// later Play (a seek) jumps the queue.
    #[test]
    fn preview_builds_windows_in_order_on_shared_workers() {
        let dir = with_cache("queue");
        let times: Vec<f32> = (0..480).map(|i| 15.0 + i as f32 * 30.0).collect();
        let lp = press_log(&dir, "cursor.json", &times);
        let mut p = Project::default();
        let id = p.new_id();
        let hours = 4.0 * 3600.0;
        p.media.push(MediaItem { id, path: dir.join("screen.mp4"), kind: MediaKind::Video, duration: hours, width: 10, height: 10, has_audio: false, cursor_log: Some(lp.clone()), cursor_layer: false });
        let mut c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, hours);
        c.cursor.click_sound = true;
        p.tracks[0].clips.push(c);
        MAY_BLOCK.with(|b| b.set(false));
        // the press list first (read in the background)
        let _ = audio_graph(&p, 0.0, hours, 0);
        wait_for(&presses_key(&lp));
        let win = |k: usize| click_chunk_path(&lp, 1.0, k).unwrap();
        BUILDS_PEAK.store(0, Ordering::SeqCst);
        let t0 = std::time::Instant::now();
        let started = std::time::Instant::now();
        let mut g = audio_graph(&p, 0.0, hours, 0);
        assert!(started.elapsed().as_millis() < 200, "asking for 48 windows blocked the UI thread");
        assert_eq!(g.pending_clicks.len(), 48);
        // one ffmpeg per worker, not one per window
        std::thread::sleep(std::time::Duration::from_millis(300));
        // (counted by the workers: other tests' exports run encoders too)
        let running = BUILDS_RUNNING.load(Ordering::SeqCst);
        assert!((1..=CLICK_WORKERS).contains(&running), "{running} encoders at once");
        assert!(click_queue().0.lock().unwrap().jobs.len() >= 40, "the windows should wait in the queue");
        // the window playback starts in is ready first, quickly
        wait_for(&win(0));
        let first = t0.elapsed();
        assert!(win(0).exists(), "window 0 failed: {:?}", click_state(&win(0)));
        eprintln!("first window ready after {first:?}, all 48 to follow");
        // (seconds on its own; the bound is loose because a parallel test
        // run shares the two workers)
        assert!(first.as_secs_f64() < 20.0, "first window took {first:?}");
        assert!(!win(47).exists(), "the last window was built before the first was ready");
        // seek to 3 h and play: that window jumps ahead of 1–35
        let _ = audio_graph(&p, 36.0 * CLICK_CHUNK, hours, 0);
        wait_for(&win(36));
        let done_early = (1..20).filter(|&k| win(k).exists()).count();
        assert!(done_early < 19, "window 36 waited for windows 1–19 ({done_early} of them were done first)");
        // and everything gets built, never by more than CLICK_WORKERS at once
        for k in 0..48 {
            wait_for(&win(k));
            assert!(win(k).exists(), "window {k}: {:?}", click_state(&win(k)));
        }
        assert!(BUILDS_PEAK.load(Ordering::SeqCst) <= CLICK_WORKERS);
        eprintln!("all 48 windows after {:?}", t0.elapsed());
        // a graph now has every window and waits for nothing
        g = audio_graph(&p, 0.0, hours, 0);
        assert!(g.pending_clicks.is_empty());
        assert_eq!(g.inputs.iter().filter(|a| a.to_string_lossy().ends_with(".mka")).count(), 48);
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// C1: the preview restarts only for the window it's about to reach.
    #[test]
    fn preview_restarts_only_for_the_window_it_reaches() {
        use std::path::Path;
        let key = |k: usize| PathBuf::from(format!("/w{k}"));
        let pend = |k: usize| PendingClick::new(key(k), k as f64 * 300.0, (k + 1) as f64 * 300.0);
        let mut pending: Vec<PendingClick> = (0..4).map(pend).collect();
        // window 0 still building, the others ready: wait, preparing
        let ready_from = |n: usize| move |p: &Path| if (0..n).any(|k| p == key(k)) { ClickState::Building } else { ClickState::Ready };
        let w = click_wait(&mut pending, 1.0, ready_from(1), |_| false);
        assert_eq!(w, ClickWait { preparing: true, ..Default::default() });
        assert_eq!(pending.len(), 4);
        // window 0 ready: restart (the new graph takes everything ready)
        let w = click_wait(&mut pending, 2.0, |_: &Path| ClickState::Ready, |_| false);
        assert!(w.restart);
        // playing window 0 with window 1 ready but 5 minutes away: no restart
        let mut pending = vec![pend(1), pend(2)];
        let w = click_wait(&mut pending, 10.0, |_: &Path| ClickState::Ready, |_| false);
        assert_eq!(w, ClickWait::default());
        assert_eq!(pending.len(), 2);
        // …until playback is about to reach it
        let w = click_wait(&mut pending, 300.0 - CLICK_LEAD / 2.0, |_: &Path| ClickState::Ready, |_| false);
        assert!(w.restart);
        // a later window still building isn't "preparing" yet, and windows
        // playback has passed are dropped
        let mut pending = vec![pend(0), pend(2)];
        let w = click_wait(&mut pending, 301.0, |_: &Path| ClickState::Building, |_| false);
        assert_eq!(w, ClickWait { passed: vec![key(0)], ..Default::default() });
        assert_eq!(pending, vec![pend(2)]);
        // a failure is reported once (and kept: it's retried when due)
        let mut pending = vec![pend(0)];
        let failed = |_: &Path| ClickState::Failed("disk full".into());
        let w = click_wait(&mut pending, 0.0, failed, |_| false);
        assert_eq!(w.failed.as_deref(), Some("disk full"));
        assert_eq!(pending.len(), 1);
        let w = click_wait(&mut pending, 0.1, failed, |_| false);
        assert_eq!(w, ClickWait::default());
        let w = click_wait(&mut pending, 0.2, failed, |_| true);
        assert_eq!(w.retry, vec![(key(0), 0.0)]);
    }

    fn four_hours(dir: &std::path::Path) -> (Project, PathBuf) {
        let times: Vec<f32> = (0..480).map(|i| 15.0 + i as f32 * 30.0).collect();
        let lp = press_log(dir, "cursor.json", &times);
        let mut p = Project::default();
        let id = p.new_id();
        let hours = 4.0 * 3600.0;
        p.media.push(MediaItem { id, path: dir.join("screen.mp4"), kind: MediaKind::Video, duration: hours, width: 10, height: 10, has_audio: false, cursor_log: Some(lp.clone()), cursor_layer: false });
        let mut c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, hours);
        c.cursor.click_sound = true;
        p.tracks[0].clips.push(c);
        (p, lp)
    }

    /// Re-review #11: stopping playback drops the windows it queued; only
    /// builds already running finish.
    #[test]
    fn stopping_playback_stops_prefetching() {
        let dir = with_cache("cancel");
        let (p, lp) = four_hours(&dir);
        MAY_BLOCK.with(|b| b.set(false));
        let _ = audio_graph(&p, 0.0, p.duration(), 0);
        wait_for(&presses_key(&lp));
        let win = |k: usize| click_chunk_path(&lp, 1.0, k).unwrap();
        let g = audio_graph(&p, 0.0, p.duration(), 0);
        assert_eq!(g.pending_clicks.len(), 48);
        std::thread::sleep(std::time::Duration::from_millis(200));
        // Stop (the preview cancels what its playback was waiting for)
        let mut preview = AudioPreview::default();
        *preview.pending_clicks_mut() = g.pending_clicks.clone();
        preview.stop();
        let mine = |q: &ClickQueue| q.jobs.iter().filter(|j| j.path.starts_with(&dir)).count();
        assert_eq!(mine(&click_queue().0.lock().unwrap()), 0, "queued windows survived Stop");
        let done_at_stop = (0..48).filter(|&k| win(k).exists() || is_building(&win(k))).count();
        assert!(done_at_stop <= 8, "{done_at_stop} windows were done or running 0.2 s in");
        // let the builds that were already running finish (slow under a
        // busy parallel test run), then give the queue time to misbehave
        for k in 0..48 {
            wait_for(&win(k));
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
        let done = (0..48).filter(|&k| win(k).exists()).count();
        assert!(done <= done_at_stop, "{done} windows built after Stop (were {done_at_stop})");
        assert!((0..48).all(|k| !is_building(&win(k))));
        // the next Play asks again and gets them
        let g = audio_graph(&p, 0.0, 600.0, 0);
        for pc in &g.pending_clicks {
            wait_for(&pc.key);
        }
        assert!(win(0).exists() && win(1).exists());
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// M1 from re-review #12: speech recognition's mix neither queues click
    /// windows nor jumps the preview's queue, and has no clicks in it.
    #[test]
    fn speech_mix_leaves_the_click_queue_alone() {
        let dir = with_cache("asr");
        let (p, lp) = four_hours(&dir);
        MAY_BLOCK.with(|b| b.set(false));
        let epoch = click_queue().0.lock().unwrap().epoch;
        let g = audio_graph_without_clicks(&p, 0.0, p.duration(), 0);
        assert!(g.pending_clicks.is_empty() && !g.inputs.iter().any(|a| a.to_string_lossy().ends_with(".mka")));
        let q = click_queue().0.lock().unwrap();
        assert!(q.epoch == epoch || q.jobs.iter().all(|j| !j.path.starts_with(&dir)), "the speech mix touched the queue");
        drop(q);
        assert!(!is_building(&presses_key(&lp)), "the speech mix read the press list");
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// L1 from re-review #12: a clip with clicks 20 s ahead gets its windows
    /// queued as soon as its press list is read, not 0.6 s before it.
    #[test]
    fn a_later_clips_windows_are_prefetched() {
        let dir = with_cache("prefetch");
        let lp = press_log(&dir, "cursor.json", &[1.0]);
        let mut p = Project::default();
        let id = p.new_id();
        p.media.push(MediaItem { id, path: dir.join("screen.mp4"), kind: MediaKind::Video, duration: 5.0, width: 10, height: 10, has_audio: false, cursor_log: Some(lp.clone()), cursor_layer: false });
        let mut c = p.make_clip(ClipContent::Media { media_id: id }, 20.0, 5.0);
        c.cursor.click_sound = true;
        p.tracks[0].clips.push(c);
        MAY_BLOCK.with(|b| b.set(false));
        let mut pending = audio_graph(&p, 0.0, 25.0, 0).pending_clicks;
        assert_eq!(pending, vec![PendingClick::new(presses_key(&lp), 0.0, 25.0)]);
        wait_for(&presses_key(&lp));
        // playhead at 0.1 s: the restart is due now, not at 19.4 s
        let w = click_wait(&mut pending, 0.1, click_state, |_| false);
        assert!(w.restart);
        let g = audio_graph(&p, 0.1, 25.0, 0);
        let w0 = click_chunk_path(&lp, 1.0, 0).unwrap();
        assert!(g.pending_clicks.iter().any(|pc| pc.key == w0) || w0.exists(), "{:?}", g.pending_clicks);
        wait_for(&w0);
        assert!(w0.exists());
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// L2 / L3 from re-review #12: what a request says is used as is, and a
    /// failed window is reported once and retried during playback.
    #[test]
    fn failed_windows_are_retried_during_playback() {
        let _g = FAILURES.lock().unwrap_or_else(|e| e.into_inner());
        let dir = with_cache("retry");
        MAY_BLOCK.with(|b| b.set(false));
        let lp = press_log(&dir, "cursor.json", &[1.0]);
        let presses = vec![1.0];
        // a cache "folder" that is a file: the build fails
        let blocked = dir.join("blocked");
        std::fs::write(&blocked, "x").unwrap();
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = Some(blocked.clone()));
        let key = click_chunk_path(&lp, 1.0, 0).unwrap();
        assert_eq!(request_click_chunk(&lp, 1.0, 0, &presses, 0.0), ChunkReq::Building(key.clone()));
        wait_for(&key);
        assert_eq!(request_click_chunk(&lp, 1.0, 0, &presses, 0.0), ChunkReq::Failed(key.clone()));
        let mut pending = vec![PendingClick::new(key.clone(), 0.0, 300.0)];
        let w = click_wait_now(&mut pending, 0.5);
        assert!(w.failed.is_some() && w.retry.is_empty(), "reported, not retried yet: {w:?}");
        let w = click_wait_now(&mut pending, 0.6);
        assert!(w.failed.is_none(), "reported twice");
        assert_eq!(pending.len(), 1, "a failed window playback still needs stays");
        // the cause goes away; a minute later (here: `due`) playback retries
        std::fs::remove_file(&blocked).unwrap();
        let w = click_wait(&mut pending, 0.7, click_state, |_| true);
        assert_eq!(w.retry.len(), 1);
        assert!(retry_click(&w.retry[0].0, w.retry[0].1));
        wait_for(&key);
        assert!(key.exists(), "{:?}", click_state(&key));
        let w = click_wait_now(&mut pending, 0.8);
        assert!(w.restart, "the retried window is picked up");
        // a ready window is reported ready by the request itself
        assert_eq!(request_click_chunk(&lp, 1.0, 0, &presses, 0.0), ChunkReq::Ready(key));
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_or_empty_tracks_are_not_retried() {
        let _g = FAILURES.lock().unwrap_or_else(|e| e.into_inner());
        let dir = with_cache("noclick");
        MAY_BLOCK.with(|b| b.set(false));
        // a keyboard-only recording: no presses at all
        let lp = press_log(&dir, "cursor.json", &[]);
        let mut p = Project::default();
        let id = p.new_id();
        p.media.push(MediaItem { id, path: dir.join("screen.mp4"), kind: MediaKind::Video, duration: 6.0, width: 10, height: 10, has_audio: false, cursor_log: Some(lp.clone()), cursor_layer: false });
        let mut c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 6.0);
        c.cursor.click_sound = true;
        p.tracks[0].clips.push(c);
        // the first graph waits for the press list (read in the background)…
        let g = audio_graph(&p, 0.0, 6.0, 0);
        assert_eq!(g.pending_clicks, vec![PendingClick::new(presses_key(&lp), 0.0, 6.0)]);
        wait_for(&presses_key(&lp));
        assert_eq!(click_state(&presses_key(&lp)), ClickState::Ready);
        // …and then has nothing to wait for, ever
        for _ in 0..5 {
            assert!(audio_graph(&p, 0.0, 6.0, 0).pending_clicks.is_empty());
            assert!(!is_building(&click_chunk_path(&lp, 1.0, 0).unwrap()), "no build should start");
        }
        // a window that can't be written: the cache "folder" is a file
        let blocker = dir.join("blocked");
        std::fs::write(&blocker, "x").unwrap();
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = Some(blocker.clone()));
        let lp2 = press_log(&dir, "cursor2.json", &[1.0]);
        let presses = vec![1.0];
        let path2 = click_chunk_path(&lp2, 1.0, 0).unwrap();
        assert!(click_chunk(&lp2, 1.0, 0, &presses).is_none());
        wait_for(&path2);
        assert!(matches!(click_state(&path2), ClickState::Failed(_)), "{:?}", click_state(&path2));
        // not retried right away…
        assert!(click_chunk(&lp2, 1.0, 0, &presses).is_none());
        assert!(matches!(click_state(&path2), ClickState::Failed(_)));
        assert!(!is_building(&path2));
        // …but once the cause is gone and a project is opened, it works
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = Some(dir.join("ok")));
        let path3 = click_chunk_path(&lp2, 1.0, 0).unwrap();
        let _ = click_chunk(&lp2, 1.0, 0, &presses);
        wait_for(&path3);
        assert_eq!(click_state(&path3), ClickState::Ready);
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = Some(blocker.clone()));
        forget_click_failures();
        assert_eq!(click_state(&path2), ClickState::Unknown);
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clicks_land_on_time() {
        let dir = with_cache("clicks");
        // a press at 1 s, at 3 s, and one an hour in
        let lp = press_log(&dir, "cursor.json", &[1.0, 3.0, 3600.0]);
        // the UI thread neither parses the log nor builds: both happen in
        // the background
        MAY_BLOCK.with(|b| b.set(false));
        let started = std::time::Instant::now();
        assert!(cursor_presses(&lp).is_none());
        assert!(started.elapsed().as_millis() < 100, "UI thread blocked");
        wait_for(&presses_key(&lp));
        let presses = cursor_presses(&lp).expect("read in the background");
        assert_eq!(*presses, vec![1.0, 3.0, 3600.0]);
        assert!(presses_in(&presses, 0.99, 1.001) && presses_in(&presses, 1.02, 2.0) && !presses_in(&presses, 1.03, 2.9));
        let started = std::time::Instant::now();
        assert!(click_chunk(&lp, 1.0, 0, &presses).is_none());
        assert!(started.elapsed().as_millis() < 100, "UI thread blocked");
        MAY_BLOCK.with(|b| b.set(true));
        let t = std::time::Instant::now();
        let w0 = click_chunk(&lp, 1.0, 0, &presses).expect("window 0");
        let built = t.elapsed();
        let size = std::fs::metadata(&w0).unwrap().len();
        assert!(size < 1 << 20, "five minutes of mostly silence should be tiny, got {size} bytes");
        assert!(built.as_secs() < 20, "too slow: {built:?}");
        let dur: f64 = String::from_utf8_lossy(&crate::proc::command("ffprobe").args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"]).arg(&w0).output().unwrap().stdout).trim().parse().unwrap();
        assert!((dur - CLICK_CHUNK).abs() < 0.05, "a window is always full length: {dur}");
        // only the windows with clicks exist
        assert!(click_chunk(&lp, 1.0, 1, &presses).is_none());
        assert_eq!(click_state(&click_chunk_path(&lp, 1.0, 1).unwrap()), ClickState::NoClicks);
        let w12 = click_chunk(&lp, 1.0, 12, &presses).expect("window 12 (the hour)");
        let pcm = |f: &std::path::Path, ss: f64| -> Vec<i16> {
            let out = crate::proc::command("ffmpeg")
                .args(["-loglevel", "error", "-ss", &format!("{ss}"), "-t", "4", "-i"])
                .arg(f)
                .args(["-f", "s16le", "-ac", "1", "-ar", "48000", "-"])
                .output()
                .unwrap()
                .stdout;
            out.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).collect()
        };
        let s = pcm(&w0, 0.0);
        assert!(loud(&s, 1.0, 0.01) > 3000, "no click at 1 s");
        assert!(loud(&s, 3.0, 0.01) > 3000, "no click at 3 s");
        assert!(loud(&s, 2.0, 0.5) < 50, "noise between clicks");
        // 3600 s is exactly where window 12 begins
        let s = pcm(&w12, 0.0);
        assert!(loud(&s, 0.0, 0.01) > 3000, "no click at 1 h");
        assert!(click_chunk(&lp, 1.0, 11, &presses).is_none(), "window 11 ends just before it");
        // same window, same file
        assert_eq!(click_chunk(&lp, 1.0, 0, &presses).unwrap(), w0);
        MAY_BLOCK.with(|b| b.set(false));
        wait_for(&w0);
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod heard_tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("camtux-heard-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn tone(d: &std::path::Path, name: &str, expr: &str, secs: u32) -> PathBuf {
        let f = d.join(name);
        assert!(media::ffmpeg().args(["-y", "-f", "lavfi", "-i", &format!("aevalsrc='{expr}':s=48000:d={secs}")]).arg(&f).status().unwrap().success());
        f
    }
    fn project(f: &std::path::Path) -> (Project, Id) {
        let mut p = Project::default();
        let id = p.new_id();
        p.media.push(media::probe(f, id).unwrap());
        (p, id)
    }
    /// The left channel of an export, -1..1.
    fn wav(p: &Project, d: &std::path::Path) -> Vec<f32> {
        let out = d.join("out.wav");
        export_to(p, &out, ExportKind::Wav, None, 1.0, None, &ExportJob::new(out.clone())).unwrap();
        let o = media::ffmpeg().arg("-i").arg(&out).args(["-f", "f32le", "-ac", "2", "-"]).output().unwrap();
        o.stdout.as_chunks::<8>().0.iter().map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
    }
    fn peak(v: &[f32], a: f64, b: f64) -> f32 {
        v[(a * 48000.0) as usize..(b * 48000.0) as usize].iter().fold(0.0, |m, s| m.max(s.abs()))
    }

    /// Cutting a clip changes nothing you can hear: no click at the cut.
    #[test]
    fn cuts_are_silent() {
        let d = dir("cuts");
        let f = tone(&d, "t.wav", "0.5*sin(2*PI*220*t)", 10);
        let (mut p, id) = project(&f);
        let c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 10.0);
        p.tracks[0].clips.push(c);
        let whole = wav(&p, &d);
        for t in [1.2345, 3.3333, 4.00071, 6.789, 8.1] {
            let c = p.tracks[0].clips.iter().find(|c| c.active_at(t)).unwrap().id;
            p.split_clip(c, t).unwrap();
        }
        let cut = wav(&p, &d);
        assert_eq!(whole.len(), cut.len());
        // (a tone of 220 Hz at 0.5 changes at most 0.0145 per sample)
        let jump = cut.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
        assert!(jump < 0.03, "a click: {jump}");
        let off = whole.iter().zip(&cut).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(off < 0.03, "{off}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Hundreds of cuts: the same sound as without them, in a video and as
    /// sound alone, and in playback.
    #[test]
    fn hundreds_of_cuts_export() {
        let d = dir("many");
        let f = tone(&d, "a file with quite a long name, as recordings have them, to make the command long.wav", "0.4*sin(2*PI*330*t)*(0.6+0.4*sin(2*PI*0.5*t))", 60);
        let (mut p, id) = project(&f);
        (p.width, p.height) = (64, 36);
        let c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 60.0);
        p.tracks[0].clips.push(c);
        let whole = wav(&p, &d);
        for i in 1..400 {
            let t = i as f64 * 0.15;
            let c = p.tracks[0].clips.iter().find(|c| c.active_at(t)).unwrap().id;
            p.split_clip(c, t);
        }
        assert!(p.tracks[0].clips.len() > 380);
        let cut = wav(&p, &d);
        assert_eq!(whole.len(), cut.len());
        let off = whole.iter().zip(&cut).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(off < 0.03, "differs by {off}");
        // a video, with progress and nothing left behind
        let out = d.join("v.mp4");
        let job = ExportJob::new(out.clone());
        export_to(&p, &out, ExportKind::Mp4 { crf: 40 }, Some((0.0, 20.0)), 1.0, None, &job).unwrap();
        assert!((media::probe(&out, 1).unwrap().duration - 20.0).abs() < 0.1 && job.fraction() == 1.0);
        // playing it: no command longer than Windows takes
        let (parts, _) = audio_parts(&p, 0.0, 60.0);
        for q in &parts {
            let len: usize = q.graph.inputs.iter().map(|i| i.len() + 3).sum::<usize>() + q.graph.filter.len().min(24_000);
            assert!(q.graph.audible_clips <= MOST_INPUTS + 2 && len < 30_000, "{} clips, {len} characters", q.graph.audible_clips);
        }
        assert!((parts.iter().map(|q| q.secs).sum::<f64>() - 60.0).abs() < 1e-6);
        let left: Vec<_> = std::fs::read_dir(media::cache_dir()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.starts_with(&format!("work-{}-", std::process::id())) && n.ends_with("f32")).collect();
        assert!(left.is_empty(), "{left:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A recording (screen sound and voice, a few milliseconds apart) slowed
    /// down: the whole sound is in the video.
    #[test]
    fn slowed_recordings_keep_their_sound() {
        let d = dir("slow");
        let a = tone(&d, "a.wav", "0.3*sin(2*PI*330*t)", 6);
        let b = tone(&d, "b.wav", "0.3*sin(2*PI*440*t)", 6);
        let (mut p, id) = project(&a);
        let two = p.new_id();
        p.media.push(media::probe(&b, two).unwrap());
        (p.width, p.height) = (64, 36);
        for speed in [0.5, 0.75, 2.0] {
            let mut q = p.clone();
            for (m, at, src) in [(two, 0.024011 / speed, 0.0), (id, 0.0, 0.05604)] {
                let ti = q.add_track();
                let mut c = q.make_clip(ClipContent::Media { media_id: m }, at, 4.176 / speed);
                c.speed = speed;
                c.src_in = src;
                q.tracks[ti].clips.push(c);
            }
            for (kind, name) in [(ExportKind::Mp4 { crf: 40 }, "v.mp4"), (ExportKind::Mp3 { kbps: 128 }, "v.mp3")] {
                let out = d.join(name);
                export_to(&q, &out, kind, None, 1.0, None, &ExportJob::new(out.clone())).unwrap();
                let w = d.join("back.wav");
                assert!(media::ffmpeg().args(["-y", "-i"]).arg(&out).args(["-ac", "1", "-ar", "8000"]).arg(&w).status().unwrap().success());
                let secs = (std::fs::metadata(&w).unwrap().len() as f64 - 44.0) / 16000.0;
                assert!((secs - q.duration()).abs() < 0.2, "{name} at {speed}: {secs} s of sound in {} s", q.duration());
            }
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Noise removal doesn't make the voice late, and a normalised export has
    /// its last moment too.
    #[test]
    fn filters_keep_the_time() {
        let d = dir("filters");
        let f = tone(&d, "t.wav", "0.5*sin(2*PI*440*t)*(between(t,1,1.5)+gt(t,3.9))", 4);
        let (mut p, id) = project(&f);
        let mut c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 4.0);
        c.audio_fx.noise_reduction = true;
        p.tracks[0].clips.push(c);
        let w = wav(&p, &d);
        let rate = w.len() as f64 / 4.0;
        let on = w.iter().position(|v| v.abs() > 0.15).unwrap() as f64 / rate;
        assert!((on - 1.0).abs() < 0.008, "the tone begins at {on}");
        let out = d.join("loud.wav");
        export_to(&p, &out, ExportKind::Wav, None, 1.0, Some(-16.0), &ExportJob::new(out.clone())).unwrap();
        assert!((media::probe(&out, 1).unwrap().duration - 4.0).abs() < 0.002);
        let o = media::ffmpeg().arg("-i").arg(&out).args(["-ac", "1", "-f", "f32le", "-"]).output().unwrap();
        let end: Vec<f32> = o.stdout.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).rev().take(1000).collect();
        assert!(end.iter().any(|v| v.abs() > 0.1), "the end is missing");
        // several clips, a length that isn't round, and two tracks
        p.tracks[0].clips.clear();
        for (t, a, b) in [(0, 0.0, 3.1), (0, 3.1, 6.2), (0, 6.2, 9.0), (1, 5.0, 9.106)] {
            let mut c = p.make_clip(ClipContent::Media { media_id: id }, a, b - a);
            c.speed = 0.9;
            c.duration = b - a;
            p.tracks[t].clips.push(c);
        }
        for (kind, ext) in [(ExportKind::Wav, "wav"), (ExportKind::Mp3 { kbps: 192 }, "mp3"), (ExportKind::Mp4 { crf: 30 }, "mp4")] {
            for loud in [None, Some(-16.0)] {
                let out = d.join(format!("many.{ext}"));
                export_to(&p, &out, kind, None, 0.1, loud, &ExportJob::new(out.clone())).unwrap();
                let secs = media::probe(&out, 1).unwrap().duration;
                assert!((secs - 9.106).abs() < 0.05, "{ext} {loud:?}: {secs}");
            }
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Levelling evens out the sound; the volume and the fades still count.
    #[test]
    fn levelling_leaves_fades_alone() {
        let d = dir("level");
        let f = tone(&d, "t.wav", "0.3*sin(2*PI*330*t)", 12);
        let (mut p, id) = project(&f);
        let mut c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 12.0);
        c.audio_fx.leveling = true;
        c.audio_fx.compressor = true;
        p.tracks[0].clips.push(c);
        let full = wav(&p, &d);
        p.tracks[0].clips[0].fade_out = 4.0;
        p.tracks[0].clips[0].volume = 0.25;
        let v = wav(&p, &d);
        let quiet = peak(&v, 6.0, 7.0) / peak(&full, 6.0, 7.0);
        assert!((quiet - 0.25).abs() < 0.03, "volume 25 % gives {quiet}");
        let half = peak(&v, 9.9, 10.1) / peak(&v, 6.0, 7.0);
        assert!((half - 0.5).abs() < 0.08, "halfway the fade: {half}");
        assert!(peak(&v, 11.8, 12.0) < 0.06 * peak(&full, 6.0, 7.0));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Sound that begins later than the picture in its file stays that much
    /// later.
    #[test]
    fn late_sound_stays_late() {
        let d = dir("late");
        let t = tone(&d, "t.wav", "0.5*sin(2*PI*440*t)", 3);
        let v = d.join("v.mkv");
        assert!(media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "color=black:s=64x36:d=4", "-itsoffset", "0.7", "-i"]).arg(&t).args(["-c:v", "libx264", "-c:a", "flac"]).arg(&v).status().unwrap().success());
        let (mut p, id) = project(&v);
        let c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 3.5);
        p.tracks[0].clips.push(c);
        let w = wav(&p, &d);
        let on = w.iter().position(|s| s.abs() > 0.1).unwrap() as f64 / 48000.0;
        assert!((on - 0.7).abs() < 0.03, "heard at {on}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Colours come out as they are in CamTux, also at full HD, and the file
    /// says which kind they are.
    #[test]
    fn exported_colours_are_right() {
        let d = dir("colour");
        for (c, name) in [([0u8, 255, 0], "green"), ([255, 0, 0], "red"), ([46, 204, 113], "accent")] {
            let mut p = Project { width: 1280, height: 720, fps: 10, background: [c[0], c[1], c[2], 255], ..Default::default() };
            let s = p.make_clip(ClipContent::Shape(ShapeAnn { w: 1.0, h: 1.0, ..ShapeAnn::new(ShapeKind::Rectangle) }), 0.0, 0.5);
            p.tracks[0].clips.push(s);
            for (kind, ext) in [(ExportKind::Mp4 { crf: 10 }, "mp4"), (ExportKind::WebM { crf: 10 }, "webm")] {
                let out = d.join(format!("{name}.{ext}"));
                export_to(&p, &out, kind, None, 1.0, None, &ExportJob::new(out.clone())).unwrap();
                let o = media::ffprobe().args(["-v", "error", "-select_streams", "v", "-show_entries", "stream=color_space,color_primaries,color_transfer", "-of", "csv=p=0"]).arg(&out).output().unwrap();
                assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "bt709,bt709,bt709", "{ext}");
                // as an HD player shows it
                let o = media::ffmpeg().arg("-i").arg(&out).args(["-frames:v", "1", "-vf", "scale=in_color_matrix=bt709:in_range=tv,format=rgb24", "-f", "rawvideo", "-"]).output().unwrap();
                let i = (300 * 1280 + 300) * 3;
                let got = &o.stdout[i..i + 3];
                assert!(got.iter().zip(&c).all(|(a, b)| (*a as i32 - *b as i32).abs() <= 6), "{name}.{ext}: {got:?}, not {c:?}");
            }
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A long GIF doesn't take all memory, has its colours, and leaves
    /// nothing behind.
    #[test]
    fn gifs_are_made_in_two_goes() {
        let d = dir("gif");
        let mut p = Project { width: 320, height: 180, fps: 10, background: [200, 30, 90, 255], ..Default::default() };
        let s = p.make_clip(ClipContent::Text(TextAnn::default()), 0.0, 3.0);
        p.tracks[0].clips.push(s);
        // something white that comes later
        let mut w = p.make_clip(ClipContent::Shape(crate::model::ShapeAnn { fill: [255; 4], w: 60.0, h: 60.0, stroke_width: 0.0, ..crate::model::ShapeAnn::new(crate::model::ShapeKind::Rectangle) }), 1.5, 1.5);
        (w.xform.cx, w.xform.cy) = (40.0, 140.0);
        p.tracks[1].clips.push(w);
        let out = d.join("a.gif");
        export_to(&p, &out, ExportKind::Gif { fps: 10 }, None, 1.0, None, &ExportJob::new(out.clone())).unwrap();
        let m = media::probe(&out, 1).unwrap();
        assert!((m.duration - 3.0).abs() < 0.2, "{}", m.duration);
        let (_, _, px) = media::grab_frame(&out, 1.0, 320, 180).unwrap();
        assert!((px[0] as i32 - 200).abs() < 12 && (px[1] as i32 - 30).abs() < 12, "{:?}", &px[..4]);
        let (_, _, px) = media::grab_frame(&out, 2.0, 320, 180).unwrap();
        let white = &px[(140 * 320 + 40) * 4..][..3];
        assert!(white.iter().all(|v| *v > 248), "white is {white:?}");
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The old file can't be replaced: said at once, or, if that turns out
    /// later, the new one gets another name.
    #[test]
    fn a_busy_target_loses_nothing() {
        let d = dir("busy");
        let (tmp, out) = (d.join(".tmp.mp4"), d.join("film.mp4"));
        std::fs::write(&tmp, b"new").unwrap();
        // (a folder in its place can't be replaced on any system)
        std::fs::create_dir_all(out.join("x")).unwrap();
        assert_eq!(put_in_place(&tmp, &out).unwrap(), d.join("film (2).mp4"));
        std::fs::write(&tmp, b"newer").unwrap();
        assert_eq!(put_in_place(&tmp, &out).unwrap(), d.join("film (3).mp4"));
        assert_eq!(std::fs::read(d.join("film (2).mp4")).unwrap(), b"new");
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let f = d.join("open.mp4");
            std::fs::write(&f, b"old").unwrap();
            let _playing = std::fs::OpenOptions::new().read(true).share_mode(1).open(&f).unwrap();
            let mut p = Project::default();
            let s = p.make_clip(ClipContent::Text(TextAnn::default()), 0.0, 1.0);
            p.tracks[0].clips.push(s);
            let e = export_to(&p, &f, ExportKind::Mp4 { crf: 40 }, None, 0.2, None, &ExportJob::new(f.clone())).unwrap_err();
            assert!(e.contains("open in another program"), "{e}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Cancelling stops at any moment, also while the file is finished.
    #[test]
    fn cancelling_is_quick() {
        let d = dir("cancel");
        let mut p = Project { width: 640, height: 360, fps: 30, ..Default::default() };
        let s = p.make_clip(ClipContent::Text(TextAnn::default()), 0.0, 600.0);
        p.tracks[0].clips.push(s);
        for wait in [50, 700] {
            let job = start_export(p.clone(), d.join("x.mp4"), ExportKind::Mp4 { crf: 20 }, None, 1.0, None);
            std::thread::sleep(std::time::Duration::from_millis(wait));
            job.cancel.store(true, Ordering::Relaxed);
            let t0 = std::time::Instant::now();
            while job.result.lock().unwrap().is_none() {
                assert!(t0.elapsed().as_secs() < 5, "still going");
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            assert!(job.result.lock().unwrap().as_ref().unwrap().is_err());
            assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0, "left something behind");
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
