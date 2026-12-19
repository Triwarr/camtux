//! Export (MP4 / MP3 / WAV) and the audio mixing graph shared with preview.

use crate::media;
use crate::model::*;
use crate::render::Renderer;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

pub struct AudioGraph {
    pub inputs: Vec<OsString>,
    pub filter: String,
    pub audible_clips: usize,
    /// Click tracks this graph wanted that were still being built (left out).
    pub pending_clicks: Vec<std::path::PathBuf>,
}

/// Build ffmpeg inputs + filter_complex that mix every audible clip in
/// [from, to) into `[aout]` (48 kHz stereo). Input indices start at `first`.
pub fn audio_graph(p: &Project, from: f64, to: f64, first: usize) -> AudioGraph {
    let total = (to - from).max(0.01);
    let mut inputs: Vec<OsString> = vec![];
    let mut chains: Vec<String> = vec![];
    let mut labels: Vec<String> = vec![];
    let mut pending_clicks = vec![];
    for track in &p.tracks {
        if track.muted {
            continue;
        }
        for c in &track.clips {
            let Some(m) = c.media_id().and_then(|id| p.media(id)) else { continue };
            if !media::is_safe_media_path(&m.path) {
                continue;
            }
            if !m.has_audio || c.volume <= 0.0 || c.mute_audio {
                continue;
            }
            let vs = c.start.max(from);
            let ve = c.end().min(to);
            if ve - vs < 0.005 {
                continue;
            }
            let off = c.src_at(vs);
            let dur = ve - vs;
            let o = vs - c.start;
            let src_dur = dur * c.speed;
            let idx = first + labels.len();
            inputs.extend([
                "-ss".into(),
                format!("{off:.4}").into(),
                "-t".into(),
                format!("{src_dur:.4}").into(),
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
            let mut ch = format!(
                "[{idx}:a]asetpts=PTS-STARTPTS,aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo{},volume='{vol}':eval=frame",
                atempo_chain(c.speed)
            );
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
            if fx.compressor {
                ch.push_str(",acompressor=threshold=0.089:ratio=4:attack=5:release=120:makeup=2");
            }
            if c.audio_fx.noise_reduction {
                ch.push_str(",afftdn=nf=-25");
            }
            if c.audio_fx.leveling {
                ch.push_str(",dynaudnorm=f=150:g=15");
            }
            let delay = ((vs - from) * 1000.0).round() as i64;
            let label = format!("a{}", labels.len());
            ch.push_str(&format!(",adelay={delay}:all=1[{label}]"));
            chains.push(ch);
            labels.push(label);
        }
    }
    // click sounds: one compact track per recording, laid out on the
    // recording's own timeline, trimmed and timed like the clip's audio
    // (same mute rules as the clip's own audio: muted track, muted clip)
    for track in &p.tracks {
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
            // only when this stretch of the recording has a click: an input
            // that's empty after seeking stalls ffmpeg's mixer
            if media::cursor_log_cached(log_path).presses(off as f32 - 0.05, (off + src_dur) as f32).is_empty() {
                continue;
            }
            let Some(track_file) = click_track(log_path, c.cursor.click_volume, m.duration) else {
                if let Some(pth) = click_track_path(log_path, c.cursor.click_volume)
                    && click_state(&pth) == ClickState::Building
                {
                    pending_clicks.push(pth);
                }
                continue;
            };
            let idx = first + labels.len();
            inputs.extend([
                "-ss".into(),
                format!("{off:.4}").into(),
                "-t".into(),
                format!("{src_dur:.4}").into(),
                "-protocol_whitelist".into(),
                media::PROTOCOLS.into(),
                "-i".into(),
                track_file.into_os_string(),
            ]);
            let delay = ((vs - from) * 1000.0).round() as i64;
            let label = format!("a{}", labels.len());
            chains.push(format!(
                "[{idx}:a]asetpts=PTS-STARTPTS,aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo{},adelay={delay}:all=1[{label}]",
                atempo_chain(c.speed)
            ));
            labels.push(label);
        }
    }
    let n = labels.len();
    let mix = if n == 0 {
        format!("anullsrc=r=48000:cl=stereo,atrim=duration={total:.4}[aout]")
    } else if n == 1 {
        format!("[{}]apad,atrim=duration={total:.4}[aout]", labels[0])
    } else {
        let ins: String = labels.iter().map(|l| format!("[{l}]")).collect();
        format!("{ins}amix=inputs={n}:normalize=0:dropout_transition=0,apad,atrim=duration={total:.4}[aout]")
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

/// Remove click tracks unused for 30 days.
pub fn prune_clicks() {
    let Ok(rd) = std::fs::read_dir(clicks_dir()) else { return };
    let old = std::time::Duration::from_secs(30 * 24 * 3600);
    for e in rd.flatten() {
        let stale = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).map(|a| a > old).unwrap_or(false);
        // leftovers from interrupted builds (older than a day)
        let partial = e.path().extension().is_some_and(|x| x == "part")
            && e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|a| a.as_secs() > 86_400);
        // tracks from before 0.7.4 were raw FLAC, which ffmpeg can't seek
        let old_format = e.path().extension().is_some_and(|x| x == "flac");
        if stale || partial || old_format {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// The click track for a recording's cursor log: a short synthesised click
/// at every mouse press, on the recording's own timeline (source time), as a
/// mono FLAC in Matroska (silence costs next to nothing, and its index lets
/// ffmpeg seek into it: a raw piped FLAC has no seek table). One file per
/// log and volume, whatever is trimmed or played. Returns None while it is still being built
/// in the background (UI thread) or when there are no clicks.
pub fn click_track(log_path: &std::path::Path, volume: f32, media_len: f64) -> Option<std::path::PathBuf> {
    let path = click_track_path(log_path, volume)?;
    if path.exists() {
        if let Ok(f) = std::fs::File::options().write(true).open(&path) {
            let _ = f.set_modified(std::time::SystemTime::now());
        }
        return Some(path);
    }
    // a track that failed or has nothing to play is never retried in a loop
    if matches!(click_state(&path), ClickState::Failed(_) | ClickState::NoClicks) {
        return None;
    }
    // clicks only within the recording itself (a crafted log can't make an
    // endless track)
    let limit = media_len.clamp(0.0, 24.0 * 3600.0) as f32 + 0.5;
    if media::cursor_log_cached(log_path).presses(0.0, limit).is_empty() {
        set_outcome(&path, ClickState::NoClicks);
        return None;
    }
    if MAY_BLOCK.with(|b| b.get()) {
        // a background build of the same track may finish first: either works
        let r = build_click_track(log_path, volume, limit, &path);
        if path.exists() {
            return Some(path);
        }
        if let Err(e) = r {
            set_outcome(&path, ClickState::Failed(e));
        }
        return None;
    }
    // build it in the background; the app restarts preview audio when done
    let busy = building();
    if busy.lock().map(|mut b| b.insert(path.clone())).unwrap_or(false) {
        let (lp, out) = (log_path.to_path_buf(), path.clone());
        std::thread::spawn(move || {
            if let Err(e) = build_click_track(&lp, volume, limit, &out)
                && !out.exists()
            {
                set_outcome(&out, ClickState::Failed(e));
            }
            if let Ok(mut b) = busy.lock() {
                b.remove(&out);
            }
        });
    }
    None
}

/// Where the click track for a cursor log and volume lives (or will).
pub fn click_track_path(log_path: &std::path::Path, volume: f32) -> Option<std::path::PathBuf> {
    let mtime = std::fs::metadata(log_path).and_then(|m| m.modified()).ok()?;
    let key = media::hash_str(&format!("{}|{mtime:?}|{volume:.3}", log_path.display()));
    Some(clicks_dir().join(format!("{key:016x}.mka")))
}

#[derive(Clone, Debug, PartialEq)]
pub enum ClickState {
    Ready,
    Building,
    Failed(String),
    /// The recording has no mouse clicks.
    NoClicks,
    /// Never asked for.
    Unknown,
}

fn outcomes() -> &'static std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, ClickState>> {
    use std::sync::{Mutex, OnceLock};
    static OUT: OnceLock<Mutex<std::collections::HashMap<std::path::PathBuf, ClickState>>> = OnceLock::new();
    OUT.get_or_init(|| Mutex::new(Default::default()))
}

fn set_outcome(path: &std::path::Path, s: ClickState) {
    if let Ok(mut o) = outcomes().lock() {
        o.insert(path.to_path_buf(), s);
    }
}

/// Where a click track stands.
pub fn click_state(path: &std::path::Path) -> ClickState {
    if path.exists() {
        return ClickState::Ready;
    }
    if building().lock().map(|b| b.contains(path)).unwrap_or(false) {
        return ClickState::Building;
    }
    outcomes().lock().ok().and_then(|o| o.get(path).cloned()).unwrap_or(ClickState::Unknown)
}

fn building() -> &'static std::sync::Mutex<std::collections::HashSet<std::path::PathBuf>> {
    use std::sync::{Mutex, OnceLock};
    static BUSY: OnceLock<Mutex<std::collections::HashSet<std::path::PathBuf>>> = OnceLock::new();
    BUSY.get_or_init(|| Mutex::new(Default::default()))
}

/// True while click tracks are being built in the background.
#[cfg(test)]
pub fn click_tracks_building() -> bool {
    building().lock().map(|b| !b.is_empty()).unwrap_or(false)
}

/// The click sound itself: a short noise tick over a fast-fading 3 kHz ping.
fn click_sample(sr: usize) -> Vec<f32> {
    (0..(sr / 40))
        .map(|i| {
            let t = i as f32 / sr as f32;
            let noise = (((i as u32).wrapping_mul(2_654_435_761) >> 16) as f32 / 32768.0 - 1.0) * (-t * 900.0).exp();
            let ping = (t * 3000.0 * std::f32::consts::TAU).sin() * (-t * 260.0).exp();
            0.55 * noise + 0.45 * ping
        })
        .collect()
}

/// Write the click track, streaming one second at a time into ffmpeg's
/// FLAC encoder (no full-length buffer in memory).
fn build_click_track(log_path: &std::path::Path, volume: f32, limit: f32, out: &std::path::Path) -> Result<(), String> {
    use std::io::Write;
    const SR: usize = 48000;
    let log = media::cursor_log_cached(log_path);
    let presses: Vec<f64> = log.presses(0.0, limit).into_iter().map(|(t, _)| t as f64).collect();
    if presses.is_empty() {
        return Err("no mouse clicks in this recording".into());
    }
    let Some(dir) = out.parent() else { return Err("no cache folder".into()) };
    std::fs::create_dir_all(dir).map_err(|e| format!("cache folder: {e}"))?;
    // own temporary name: a background and an export build may race
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let tmp = out.with_extension(format!("{}-{}.part", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    let Ok(mut child) = std::process::Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "s16le", "-ar", "48000", "-ac", "1", "-i", "pipe:0", "-c:a", "flac", "-f", "matroska"])
        .arg(&tmp)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return Err("ffmpeg could not be started".into());
    };
    let click = click_sample(SR);
    let end = ((presses.last().copied().unwrap_or(0.0) + 0.2) * SR as f64) as usize;
    let mut ok = true;
    if let Some(stdin) = child.stdin.as_mut() {
        let mut next = 0usize; // first press that may still reach this chunk
        let mut chunk = vec![0f32; SR];
        let mut bytes = Vec::with_capacity(SR * 2);
        let mut at = 0usize;
        while at < end {
            let n = SR.min(end - at);
            chunk[..n].fill(0.0);
            while next < presses.len() && (presses[next] * SR as f64) as usize + click.len() < at {
                next += 1;
            }
            for &pt in &presses[next..] {
                let p0 = (pt * SR as f64) as usize;
                if p0 >= at + n {
                    break;
                }
                for (j, v) in click.iter().enumerate() {
                    let k = p0 + j;
                    if k >= at && k < at + n {
                        chunk[k - at] += v * 0.6 * volume;
                    }
                }
            }
            bytes.clear();
            for s in &chunk[..n] {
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
    std::fs::rename(&tmp, out).map_err(|e| format!("cache folder: {e}"))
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
        let out = Command::new("ffmpeg").arg("-version").stdin(Stdio::null()).output();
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
    pub out: PathBuf,
}

impl ExportJob {
    pub fn new(out: PathBuf) -> Self {
        Self {
            progress: Arc::new(AtomicU32::new(0)),
            cancel: Arc::new(AtomicBool::new(false)),
            result: Arc::new(Mutex::new(None)),
            out,
        }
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
        let r = export_to(&p, &out, kind, range, scale, loudness, &j);
        let r = if j.cancel.load(Ordering::Relaxed) { Err("Export cancelled".into()) } else { r };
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
    let name = out.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "export".into());
    let ext = out.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_else(|| kind.ext().into());
    let tmp = out.with_file_name(format!(".{name}.camtux-part.{ext}"));
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_export(p, &tmp, kind, range, scale, loudness, job)));
    let r = match r {
        Ok(Ok(())) if !job.cancel.load(Ordering::Relaxed) => std::fs::rename(&tmp, out).map(|_| out.to_path_buf()).map_err(|e| format!("could not move the export into place: {e}")),
        Ok(Ok(())) => Err("Export cancelled".into()),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("internal error while exporting (please report it)".into()),
    };
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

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
    // optional loudness normalisation of the final mix (EBU R128 / LUFS)
    let finish = |g: &AudioGraph| -> (String, &'static str) {
        match loudness {
            Some(i) => (format!("{};[aout]loudnorm=I={i}:TP=-1.5:LRA=11,aresample=48000[afin]", g.filter), "[afin]"),
            None => (g.filter.clone(), "[aout]"),
        }
    };
    let (from, to) = range.unwrap_or((0.0, p.duration()));
    if to - from < 0.05 {
        anyhow::bail!("Nothing to export: the timeline is empty");
    }
    let total = to - from;
    if kind.is_video() {
        let out_w = ((p.width as f32 * scale.clamp(0.1, 1.0)).round() as u32).max(16);
        let out_h = ((out_w as f64 * p.height as f64 / p.width as f64).round() as u32).max(2);
        let even = "scale=trunc(iw/2)*2:trunc(ih/2)*2";
        let mut graph_file: Option<PathBuf> = None;
        let mut cmd = Command::new("ffmpeg");
        cmd.args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(["-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{out_w}x{out_h}")])
            .args(["-r", &p.fps.to_string(), "-i", "-"]);
        match kind {
            ExportKind::Gif { fps } => {
                cmd.args([
                    "-filter_complex",
                    &format!("[0:v]fps={fps},split[a][b];[a]palettegen=stats_mode=diff[pal];[b][pal]paletteuse=dither=bayer:bayer_scale=4[v]"),
                    "-map",
                    "[v]",
                    "-loop",
                    "0",
                ]);
            }
            _ => {
                let graph = audio_graph(p, from, to, 1);
                let (af, alabel) = finish(&graph);
                let (gargs, gfile) = graph_args(&format!("[0:v]{even}[v];{af}"));
                graph_file = gfile;
                cmd.args(&graph.inputs)
                    .args(&gargs)
                    .args(["-map", "[v]", "-map", alabel]);
                if let ExportKind::WebM { crf } = kind {
                    cmd.args(["-c:v", "libvpx-vp9", "-b:v", "0", "-crf", &crf.to_string(), "-row-mt", "1", "-deadline", "good", "-cpu-used", "4"])
                        .args(["-pix_fmt", "yuv420p", "-c:a", "libopus", "-b:a", "128k"]);
                } else if let ExportKind::Mp4 { crf } = kind {
                    cmd.args(["-c:v", "libx264", "-preset", "medium", "-crf", &crf.to_string(), "-pix_fmt", "yuv420p"])
                        .args(["-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart"]);
                }
            }
        }
        // backstop: never longer than the export range, whatever an input does
        cmd.args(["-t", &format!("{total:.3}")]);
        cmd.arg(out).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| anyhow::anyhow!("could not start ffmpeg: {e}"))?;
        let err = collect_stderr(&mut child);
        let mut stdin = child.stdin.take().unwrap();
        let mut renderer = Renderer::new(false);
        let n = (total * p.fps as f64).ceil() as u64;
        for i in 0..n {
            if job.cancel.load(Ordering::Relaxed) {
                break;
            }
            let t = from + i as f64 / p.fps as f64;
            let frame = renderer.render(p, t, out_w);
            if stdin.write_all(frame.data()).is_err() {
                break;
            }
            job.progress.store(((i + 1) * 1000 / n.max(1)) as u32, Ordering::Relaxed);
        }
        drop(stdin);
        drop(renderer);
        if job.cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(());
        }
        let st = child.wait()?;
        if let Some(f) = graph_file {
            let _ = std::fs::remove_file(f);
        }
        if !st.success() {
            std::thread::sleep(std::time::Duration::from_millis(100));
            anyhow::bail!("ffmpeg failed: {}", err.lock().map(|e| e.trim().to_string()).unwrap_or_default());
        }
        return Ok(());
    }

    let graph = audio_graph(p, from, to, 0);
    if graph.audible_clips == 0 {
        anyhow::bail!("There is no audio on the timeline to export");
    }
    let (af, alabel) = finish(&graph);
    let (gargs, graph_file) = graph_args(&af);
    let mut cmd = Command::new("ffmpeg");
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
    let mut child = cmd.spawn().map_err(|e| anyhow::anyhow!("could not start ffmpeg: {e}"))?;
    let err = collect_stderr(&mut child);
    let stdout = child.stdout.take().unwrap();
    for line in BufReader::new(stdout).lines() {
        let Ok(line) = line else { break };
        if job.cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            break;
        }
        if let Some(v) = line.strip_prefix("out_time_us=")
            && let Ok(us) = v.trim().parse::<f64>() {
                let f = (us / 1e6 / total).clamp(0.0, 1.0);
                job.progress.store((f * 1000.0) as u32, Ordering::Relaxed);
            }
    }
    let st = child.wait()?;
    if let Some(f) = graph_file {
        let _ = std::fs::remove_file(f);
    }
    if !st.success() && !job.cancel.load(Ordering::Relaxed) {
        std::thread::sleep(std::time::Duration::from_millis(100));
        anyhow::bail!("ffmpeg failed: {}", err.lock().map(|e| e.trim().to_string()).unwrap_or_default());
    }
    job.progress.store(1000, Ordering::Relaxed);
    Ok(())
}

/// Silent stretches inside a clip, as timeline (start, end) pairs, found with
/// ffmpeg silencedetect. `pad` seconds of each silence are kept on both sides.
pub fn detect_silences(p: &Project, clip: &Clip, noise_db: f32, min_len: f32, pad: f32) -> anyhow::Result<Vec<(f64, f64)>> {
    let m = clip.media_id().and_then(|id| p.media(id)).ok_or_else(|| anyhow::anyhow!("not a media clip"))?;
    if !media::is_safe_media_path(&m.path) {
        anyhow::bail!("media file is missing or not allowed: {}", m.path.display());
    }
    let out = Command::new("ffmpeg")
        .stdin(Stdio::null())
        .args(["-hide_banner", "-nostdin", "-loglevel", "info"])
        .args(["-ss", &format!("{:.4}", clip.src_in), "-t", &format!("{:.4}", clip.src_len())])
        .args(["-protocol_whitelist", media::PROTOCOLS, "-i"])
        .arg(&m.path)
        .args(["-vn", "-af", &format!("silencedetect=noise={noise_db}dB:d={min_len}"), "-f", "null", "-"])
        .output()?;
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

/// Plays the timeline mix from a given time through the sound server.
#[derive(Default)]
pub struct AudioPreview {
    procs: Vec<Child>,
    graph_file: Option<PathBuf>,
    /// Click tracks this playback is waiting for.
    pending_clicks: Vec<PathBuf>,
}

impl AudioPreview {
    /// Click tracks this playback left out because they were still building.
    pub fn pending_clicks(&self) -> &[PathBuf] {
        &self.pending_clicks
    }
    pub fn clear_pending_clicks(&mut self) {
        self.pending_clicks.clear();
    }

    pub fn start(&mut self, p: &Project, from: f64) {
        self.stop();
        let to = p.duration();
        if to - from < 0.05 {
            return;
        }
        let graph = audio_graph(p, from, to, 0);
        self.pending_clicks = graph.pending_clicks.clone();
        if graph.audible_clips == 0 {
            return;
        }
        let player: Option<(&str, Vec<&str>)> = [
            ("pacat", vec!["--format=s16le", "--rate=48000", "--channels=2", "--latency-msec=60", "--client-name=CamTux"]),
            ("pw-cat", vec!["--playback", "--format", "s16", "--rate", "48000", "--channels", "2", "-"]),
            ("aplay", vec!["-q", "-f", "S16_LE", "-r", "48000", "-c", "2"]),
        ]
        .into_iter()
        .find(|(bin, _)| which(bin));
        let Some((bin, args)) = player else { return };
        let (gargs, gfile) = graph_args(&graph.filter);
        self.graph_file = gfile;
        let dec = media::ffmpeg()
            .args(&graph.inputs)
            .args(&gargs)
            .args(["-map", "[aout]"])
            .args(["-f", "s16le", "-ar", "48000", "-ac", "2", "-"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut dec) = dec else { return };
        let Some(out) = dec.stdout.take() else { return };
        let play = Command::new(bin)
            .args(args)
            .stdin(Stdio::from(out))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        self.procs.push(dec);
        if let Ok(pl) = play {
            self.procs.push(pl);
        }
    }

    pub fn stop(&mut self) {
        for mut c in self.procs.drain(..) {
            let _ = c.kill();
            let _ = c.wait();
        }
        if let Some(f) = self.graph_file.take() {
            let _ = std::fs::remove_file(f);
        }
    }
}

impl Drop for AudioPreview {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn which(bin: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|d| d.join(bin).is_file()))
        .unwrap_or(false)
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
                Command::new("ffmpeg")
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
        let out = Command::new("ffmpeg")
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

    /// H2 from re-review #7: a recording with no other audio, split in two;
    /// the first piece has no clicks, the second does. The export must finish.
    #[test]
    fn click_only_export_with_an_empty_first_piece_finishes() {
        let dir = std::env::temp_dir().join(format!("camtux-h2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = Some(dir.clone()));
        let video = dir.join("screen.mp4");
        let ok = std::process::Command::new("ffmpeg")
            .args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=c=gray:s=160x90:d=4", "-pix_fmt", "yuv420p"])
            .arg(&video)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            return;
        }
        let log = crate::media::CursorLog {
            layer: false,
            samples: vec![crate::media::CursorSample(0.0, 0.0, 0.0, 0, 0), crate::media::CursorSample(3.0, 0.0, 0.0, 1, 0), crate::media::CursorSample(3.1, 0.0, 0.0, 0, 0)],
            images: vec![],
        };
        let lp = dir.join("cursor.json");
        std::fs::write(&lp, serde_json::to_string(&log).unwrap()).unwrap();
        let mut p = Project { width: 160, height: 90, ..Default::default() };
        let id = p.new_id();
        p.media.push(MediaItem { id, path: video, kind: MediaKind::Video, duration: 4.0, width: 160, height: 90, has_audio: false, cursor_log: Some(lp), cursor_layer: false });
        let mut c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 4.0);
        c.cursor.click_sound = true;
        let cid = c.id;
        p.tracks[0].clips.push(c);
        p.split_clip(cid, 2.0).unwrap();
        let graph = audio_graph(&p, 0.0, 4.0, 0);
        assert_eq!(graph.inputs.iter().filter(|a| a.to_string_lossy().ends_with(".mka")).count() + graph.pending_clicks.len(), 1, "only the piece with a click gets an input");
        for (name, kind) in [("h2.wav", ExportKind::Wav), ("h2.mp4", ExportKind::Mp4 { crf: 30 })] {
            let out = dir.join(name);
            let (tx, rx) = std::sync::mpsc::channel();
            let (p2, o2) = (p.clone(), out.clone());
            let d2 = dir.clone();
            std::thread::spawn(move || {
                CACHE_OVERRIDE.with(|c| *c.borrow_mut() = Some(d2));
                let job = ExportJob::new(o2.clone());
                let _ = tx.send(run_export(&p2, &o2, kind, None, 1.0, None, &job).map_err(|e| e.to_string()));
            });
            let r = rx.recv_timeout(std::time::Duration::from_secs(60)).expect("export hung");
            r.unwrap();
            let m = crate::media::probe(&out, 1).unwrap();
            assert!((m.duration - 4.0).abs() < 0.2, "{name}: {}", m.duration);
        }
        // the click really is at 3 s
        let pcm = std::process::Command::new("ffmpeg")
            .args(["-loglevel", "error", "-i"])
            .arg(dir.join("h2.wav"))
            .args(["-f", "s16le", "-ac", "1", "-ar", "48000", "-"])
            .output()
            .unwrap()
            .stdout;
        let s: Vec<i16> = pcm.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).collect();
        let loud = |t: f64| s[(t * 48000.0) as usize..((t + 0.02) * 48000.0) as usize].iter().map(|v| v.unsigned_abs()).max().unwrap_or(0);
        assert!(loud(3.0) > 2000, "no click at 3 s");
        assert!(loud(1.0) < 50);
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_or_empty_tracks_are_not_retried() {
        let dir = std::env::temp_dir().join(format!("camtux-noclick-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = Some(dir.clone()));
        MAY_BLOCK.with(|b| b.set(false));
        // a keyboard-only recording: no presses at all
        let lp = dir.join("cursor.json");
        let log = crate::media::CursorLog { layer: false, samples: vec![crate::media::CursorSample(0.0, 1.0, 1.0, 0, 0), crate::media::CursorSample(5.0, 9.0, 9.0, 0, 0)], images: vec![] };
        std::fs::write(&lp, serde_json::to_string(&log).unwrap()).unwrap();
        let path = click_track_path(&lp, 1.0).unwrap();
        for _ in 0..5 {
            assert!(click_track(&lp, 1.0, 7200.0).is_none());
            assert_eq!(click_state(&path), ClickState::NoClicks, "no build should start");
        }
        // a graph for it has nothing pending, so playback never waits/restarts
        let mut p = Project::default();
        let id = p.new_id();
        p.media.push(MediaItem { id, path: dir.join("screen.mp4"), kind: MediaKind::Video, duration: 6.0, width: 10, height: 10, has_audio: false, cursor_log: Some(lp.clone()), cursor_layer: false });
        let mut c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 6.0);
        c.cursor.click_sound = true;
        p.tracks[0].clips.push(c);
        assert!(audio_graph(&p, 0.0, 6.0, 0).pending_clicks.is_empty());
        // a track that can't be written: the cache "folder" is a file
        let blocker = dir.join("blocked");
        std::fs::write(&blocker, "x").unwrap();
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = Some(blocker.clone()));
        let lp2 = dir.join("cursor2.json");
        let log2 = crate::media::CursorLog { layer: false, samples: vec![crate::media::CursorSample(1.0, 0.0, 0.0, 1, 0), crate::media::CursorSample(1.1, 0.0, 0.0, 0, 0)], images: vec![] };
        std::fs::write(&lp2, serde_json::to_string(&log2).unwrap()).unwrap();
        let path2 = click_track_path(&lp2, 1.0).unwrap();
        assert!(click_track(&lp2, 1.0, 7200.0).is_none());
        for _ in 0..100 {
            if click_state(&path2) != ClickState::Building {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(matches!(click_state(&path2), ClickState::Failed(_)), "{:?}", click_state(&path2));
        // and it isn't retried
        assert!(click_track(&lp2, 1.0, 7200.0).is_none());
        assert!(matches!(click_state(&path2), ClickState::Failed(_)));
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clicks_land_on_time() {
        let dir = std::env::temp_dir().join(format!("camtux-clicks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // the test's cache stays in its own folder
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = Some(dir.clone()));
        let mut samples = vec![crate::media::CursorSample(0.0, 0.0, 0.0, 0, 0)];
        // a press at 1 s, at 3 s, and one an hour in
        for t in [1.0f32, 3.0, 3600.0] {
            samples.push(crate::media::CursorSample(t, 0.0, 0.0, 1, 0));
            samples.push(crate::media::CursorSample(t + 0.1, 0.0, 0.0, 0, 0));
        }
        let log = crate::media::CursorLog { layer: false, samples, images: vec![] };
        let lp = dir.join("cursor.json");
        std::fs::write(&lp, serde_json::to_string(&log).unwrap()).unwrap();
        // the UI thread doesn't wait: it starts a background build
        MAY_BLOCK.with(|b| b.set(false));
        let started = std::time::Instant::now();
        let first = click_track(&lp, 1.0, 7200.0);
        assert!(started.elapsed().as_millis() < 200, "UI thread blocked");
        MAY_BLOCK.with(|b| b.set(true));
        let t = std::time::Instant::now();
        let flac = first.or_else(|| click_track(&lp, 1.0, 7200.0)).expect("track");
        let built = t.elapsed();
        let size = std::fs::metadata(&flac).unwrap().len();
        assert!(size < 4 << 20, "an hour of mostly silence should be tiny, got {size} bytes");
        assert!(built.as_secs() < 30, "too slow: {built:?}");
        // decode a window and check where the clicks are
        let pcm = std::process::Command::new("ffmpeg")
            .args(["-loglevel", "error", "-ss", "0", "-t", "4", "-i"])
            .arg(&flac)
            .args(["-f", "s16le", "-ac", "1", "-ar", "48000", "-"])
            .output()
            .unwrap()
            .stdout;
        let s: Vec<i16> = pcm.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).collect();
        let loud = |t: f64| s[(t * 48000.0) as usize..((t + 0.01) * 48000.0) as usize].iter().map(|v| v.unsigned_abs()).max().unwrap_or(0);
        assert!(loud(1.0) > 3000, "no click at 1 s");
        assert!(loud(3.0) > 3000, "no click at 3 s");
        assert!(loud(2.0) < 50, "noise between clicks");
        // same log, same file: no rebuild per play position
        assert_eq!(click_track(&lp, 1.0, 7200.0).unwrap(), flac);
        // the background build finished too
        for _ in 0..200 {
            if !click_tracks_building() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
