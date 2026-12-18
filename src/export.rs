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
}

/// Build ffmpeg inputs + filter_complex that mix every audible clip in
/// [from, to) into `[aout]` (48 kHz stereo). Input indices start at `first`.
pub fn audio_graph(p: &Project, from: f64, to: f64, first: usize) -> AudioGraph {
    let total = (to - from).max(0.01);
    let mut inputs: Vec<OsString> = vec![];
    let mut chains: Vec<String> = vec![];
    let mut labels: Vec<String> = vec![];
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
            if ve - vs < 0.005 {
                continue;
            }
            let off = c.src_in + (vs - c.start);
            let dur = ve - vs;
            let o = vs - c.start;
            let idx = first + labels.len();
            inputs.extend([
                "-ss".into(),
                format!("{off:.4}").into(),
                "-t".into(),
                format!("{dur:.4}").into(),
                "-i".into(),
                m.path.clone().into_os_string(),
            ]);
            let mut vol = format!("{:.4}", c.volume);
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
                "[{idx}:a]asetpts=PTS-STARTPTS,aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo,volume='{vol}':eval=frame"
            );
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
    AudioGraph { inputs, filter: chains.join(";"), audible_clips: n }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ExportKind {
    Mp4 { crf: u32 },
    Mp3 { kbps: u32 },
    Wav,
}

#[derive(Clone)]
pub struct ExportJob {
    pub progress: Arc<AtomicU32>, // 0..=1000
    pub cancel: Arc<AtomicBool>,
    pub result: Arc<Mutex<Option<Result<PathBuf, String>>>>,
    pub out: PathBuf,
}

impl ExportJob {
    pub fn fraction(&self) -> f32 {
        self.progress.load(Ordering::Relaxed) as f32 / 1000.0
    }
}

pub fn start_export(p: Project, out: PathBuf, kind: ExportKind, range: Option<(f64, f64)>) -> ExportJob {
    let job = ExportJob {
        progress: Arc::new(AtomicU32::new(0)),
        cancel: Arc::new(AtomicBool::new(false)),
        result: Arc::new(Mutex::new(None)),
        out: out.clone(),
    };
    let j = job.clone();
    std::thread::spawn(move || {
        let r = run_export(&p, &out, kind, range, &j).map(|_| out.clone()).map_err(|e| e.to_string());
        if r.is_err() || j.cancel.load(Ordering::Relaxed) {
            let _ = std::fs::remove_file(&out);
        }
        let r = if j.cancel.load(Ordering::Relaxed) { Err("Export cancelled".into()) } else { r };
        *j.result.lock().unwrap() = Some(r);
    });
    job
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
    job: &ExportJob,
) -> anyhow::Result<()> {
    let (from, to) = range.unwrap_or((0.0, p.duration()));
    if to - from < 0.05 {
        anyhow::bail!("Nothing to export: the timeline is empty");
    }
    let total = to - from;
    match kind {
        ExportKind::Mp4 { crf } => {
            let graph = audio_graph(p, from, to, 1);
            let mut cmd = Command::new("ffmpeg");
            cmd.args(["-hide_banner", "-loglevel", "error", "-y"])
                .args(["-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{}x{}", p.width, p.height)])
                .args(["-r", &p.fps.to_string(), "-i", "-"])
                .args(&graph.inputs)
                .args(["-filter_complex", &graph.filter])
                .args(["-map", "0:v", "-map", "[aout]"])
                .args(["-c:v", "libx264", "-preset", "medium", "-crf", &crf.to_string(), "-pix_fmt", "yuv420p"])
                .args(["-c:a", "aac", "-b:a", "192k", "-movflags", "+faststart"])
                .arg(out)
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::piped());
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
                let frame = renderer.render(p, t, p.width);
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
            if !st.success() {
                std::thread::sleep(std::time::Duration::from_millis(100));
                anyhow::bail!("ffmpeg failed: {}", err.lock().unwrap().trim());
            }
        }
        ExportKind::Mp3 { .. } | ExportKind::Wav => {
            let graph = audio_graph(p, from, to, 0);
            if graph.audible_clips == 0 {
                anyhow::bail!("There is no audio on the timeline to export");
            }
            let mut cmd = Command::new("ffmpeg");
            cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-progress", "pipe:1"])
                .args(&graph.inputs)
                .args(["-filter_complex", &graph.filter, "-map", "[aout]"]);
            match kind {
                ExportKind::Mp3 { kbps } => {
                    cmd.args(["-c:a", "libmp3lame", "-b:a", &format!("{kbps}k")]);
                }
                _ => {
                    cmd.args(["-c:a", "pcm_s16le"]);
                }
            }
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
                if let Some(v) = line.strip_prefix("out_time_us=") {
                    if let Ok(us) = v.trim().parse::<f64>() {
                        let f = (us / 1e6 / total).clamp(0.0, 1.0);
                        job.progress.store((f * 1000.0) as u32, Ordering::Relaxed);
                    }
                }
            }
            let st = child.wait()?;
            if !st.success() && !job.cancel.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(100));
                anyhow::bail!("ffmpeg failed: {}", err.lock().unwrap().trim());
            }
            job.progress.store(1000, Ordering::Relaxed);
        }
    }
    Ok(())
}

/// Plays the timeline mix from a given time through the sound server.
#[derive(Default)]
pub struct AudioPreview {
    procs: Vec<Child>,
}

impl AudioPreview {
    pub fn start(&mut self, p: &Project, from: f64) {
        self.stop();
        let to = p.duration();
        if to - from < 0.05 {
            return;
        }
        let graph = audio_graph(p, from, to, 0);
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
        let dec = media::ffmpeg()
            .args(&graph.inputs)
            .args(["-filter_complex", &graph.filter, "-map", "[aout]"])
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
    use crate::model::*;

    /// End-to-end: needs ffmpeg and the media in $CAMTUX_TESTMEDIA.
    #[test]
    fn export_everything() {
        let Some(dir) = std::env::var_os("CAMTUX_TESTMEDIA").map(PathBuf::from) else { return };
        let mut p = Project::default();
        p.width = 1280;
        p.height = 720;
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
        p.zooms.push(ZoomKey { id: zid, time: 2.0, ramp: 0.5, scale: 2.0, cx: 300.0, cy: 300.0 });
        let zid = p.new_id();
        p.zooms.push(ZoomKey { id: zid, time: 3.0, ramp: 0.5, scale: 1.0, cx: 640.0, cy: 360.0 });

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

        for (name, kind) in [("out.mp4", ExportKind::Mp4 { crf: 23 }), ("out.mp3", ExportKind::Mp3 { kbps: 192 })] {
            let job = ExportJob {
                progress: Default::default(),
                cancel: Default::default(),
                result: Default::default(),
                out: out_dir.join(name),
            };
            let t0 = std::time::Instant::now();
            run_export(&p, &out_dir.join(name), kind, None, &job).unwrap();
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
        let job = ExportJob { progress: Default::default(), cancel: Default::default(), result: Default::default(), out: out_dir.join("cut.mp3") };
        run_export(&q, &out_dir.join("cut.mp3"), ExportKind::Mp3 { kbps: 128 }, None, &job).unwrap();
    }
}
