//! Drawing and encoding: what `run_export` does with ffmpeg.

use super::*;

/// Wait for ffmpeg to finish, or stop it when the export is cancelled.
/// False: cancelled.
pub(super) fn finish_up(child: &mut Child, job: &ExportJob) -> anyhow::Result<Option<std::process::ExitStatus>> {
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
pub(super) fn check_sound(out: &std::path::Path, total: f64) -> anyhow::Result<()> {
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

pub(super) fn collect_stderr(child: &mut Child) -> Arc<Mutex<String>> {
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
