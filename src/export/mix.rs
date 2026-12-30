//! The timeline's sound as one ffmpeg filter graph, for exports and for playback.

use super::*;

pub struct AudioGraph {
    pub inputs: Vec<OsString>,
    pub filter: String,
    pub audible_clips: usize,
    /// Click windows this graph wanted that were still being built (left
    /// out), with the stretch of the timeline each one covers.
    pub pending_clicks: Vec<PendingClick>,
}

/// The mixer hands out blocks whose times can run backwards when a slowed-down
/// clip starts a few milliseconds after another one; encoders then give up,
/// and the video has no sound. What it hands out is complete and in order: so
/// time is simply counted.
pub(super) const IN_ORDER: &str = "asetpts=N/SR/TB";

/// Build ffmpeg inputs + filter_complex that mix every audible clip in
/// [from, to) into `[aout]` (48 kHz stereo). Input indices start at `first`.
/// Sound that starts late in its file, or has holes, keeps its timing.
pub(super) const FROM_ZERO: &str = "aresample=48000:async=1:first_pts=0";

pub fn audio_graph(p: &Project, from: f64, to: f64, first: usize) -> AudioGraph {
    audio_graph_with(p, from, to, first, true)
}

/// [`audio_graph`] without click sounds, for work that isn't playback or an
/// export (speech recognition): it neither waits for nor queues windows.
pub fn audio_graph_without_clicks(p: &Project, from: f64, to: f64, first: usize) -> AudioGraph {
    audio_graph_with(p, from, to, first, false)
}

pub(super) fn audio_graph_with(p: &Project, from: f64, to: f64, first: usize, clicks: bool) -> AudioGraph {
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
    let path = media::cache_dir().join(format!("{}{}-{}.txt", media::GRAPH_FILE, std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    if std::fs::write(&path, filter).is_err() {
        return (vec!["-filter_complex".into(), filter.into()], None);
    }
    let opt = if ffmpeg_major() >= 7 { "-/filter_complex" } else { "-filter_complex_script" };
    (vec![opt.into(), path.clone().into_os_string()], Some(path))
}

/// Most files one ffmpeg opens for the sound. (With hundreds of cuts the
/// command would be longer than Windows allows, and slow everywhere.)
pub(super) const MOST_INPUTS: usize = 24;

pub(super) fn sound(p: &Project, from: f64, to: f64, first: usize, clicks: bool, cancelled: &dyn Fn() -> bool, progress: &dyn Fn(f64)) -> anyhow::Result<(AudioGraph, Option<TempFile>)> {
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
