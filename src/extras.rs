//! Editing extras: markers & chapters, captions (manual, SRT, automatic via
//! Whisper), auto-ducking, freeze frame, frame export, clipboard, autosave and
//! recent projects.

use crate::app::{App, fmt_time};
use crate::export;
use crate::media;
use crate::model::*;
use crate::render::Renderer;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

/// Pinned to a fixed revision so an upstream update can't change the file.
pub const WHISPER_MODEL_URL: &str =
    "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-base.bin";
/// SHA-256 of that file (Hugging Face LFS object id); the download is only
/// accepted if it matches.
pub const WHISPER_MODEL_SHA256: &str = "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe";

/// Run a background job, turning a panic into an error result.
fn guarded<T: Send + 'static>(tx: std::sync::mpsc::Sender<Result<T, String>>, f: impl FnOnce() -> Result<T, String> + Send + 'static) {
    std::thread::spawn(move || {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_else(|_| Err("internal error".into()));
        let _ = tx.send(r);
    });
}

/// Time ranges (start, end) from a background job.
pub type RangesResult = Result<Vec<(f64, f64)>, String>;
/// Timed caption lines from a background job.
pub type CaptionsResult = Result<Vec<(f64, f64, String)>, String>;

/// A freeze frame waiting for its picture.
pub struct Freeze {
    clip: Id,
    t: f64,
    secs: f64,
    /// The edit it was asked in (a later one makes it stale).
    asked_in: u64,
    rx: Receiver<Result<MediaItem, String>>,
}

#[derive(Default)]
pub struct Jobs {
    pub captions: Option<(u64, Receiver<CaptionsResult>)>,
    pub duck: Option<(Id, u64, Receiver<RangesResult>)>,
    pub model_dl: Option<Receiver<Result<PathBuf, String>>>,
    pub png: Option<Receiver<Result<PathBuf, String>>>,
    pub freeze: Option<Freeze>,
    pub emoji_dl: Option<Receiver<Result<PathBuf, String>>>,
}

impl Jobs {
    pub fn busy(&self) -> bool {
        self.captions.is_some() || self.duck.is_some() || self.model_dl.is_some() || self.png.is_some() || self.freeze.is_some() || self.emoji_dl.is_some()
    }
}

pub fn config_dir() -> PathBuf {
    let d = dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("camtux");
    let _ = std::fs::create_dir_all(&d);
    d
}

pub fn whisper_model_path() -> PathBuf {
    if let Some(p) = std::env::var_os("CAMTUX_WHISPER_MODEL") {
        return PathBuf::from(p);
    }
    dirs::data_dir().unwrap_or_else(std::env::temp_dir).join("camtux").join("ggml-base.bin")
}

/// Which speech-to-text engine is installed, if any.
pub fn whisper_engine() -> Option<&'static str> {
    ["whisper-cli", "whisper-cpp", "whisper"].into_iter().find(|b| export::which(b))
}

pub fn parse_srt(s: &str) -> Vec<(f64, f64, String)> {
    let ts = |x: &str| -> Option<f64> {
        let x = x.trim().replace(',', ".");
        let mut it = x.split(':');
        let h: f64 = it.next()?.parse().ok()?;
        let m: f64 = it.next()?.parse().ok()?;
        let s: f64 = it.next()?.parse().ok()?;
        Some(h * 3600.0 + m * 60.0 + s)
    };
    let mut out = vec![];
    for block in s.replace("\r\n", "\n").split("\n\n") {
        let lines: Vec<&str> = block.lines().filter(|l| !l.trim().is_empty()).collect();
        let Some(i) = lines.iter().position(|l| l.contains("-->")) else { continue };
        let mut parts = lines[i].split("-->");
        let (Some(a), Some(b)) = (parts.next().and_then(ts), parts.next().and_then(|p| ts(p.split_whitespace().next().unwrap_or("")))) else { continue };
        let text = lines[i + 1..].join("\n").trim().to_string();
        if !text.is_empty() && b > a {
            out.push((a, b, text));
        }
    }
    out
}

pub fn to_srt(items: &[(f64, f64, String)]) -> String {
    let f = |t: f64| {
        let ms = (t.max(0.0) * 1000.0).round() as u64;
        format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, (ms / 60_000) % 60, (ms / 1000) % 60, ms % 1000)
    };
    items
        .iter()
        .enumerate()
        .map(|(i, (a, b, t))| format!("{}\n{} --> {}\n{}\n", i + 1, f(*a), f(*b), t))
        .collect::<Vec<_>>()
        .join("\n")
}

fn merge(mut v: Vec<(f64, f64)>, gap: f64) -> Vec<(f64, f64)> {
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = vec![];
    for (a, b) in v {
        if let Some(last) = out.last_mut()
            && a <= last.1 + gap {
                last.1 = last.1.max(b);
                continue;
            }
        out.push((a, b));
    }
    out
}

thread_local! {
    /// Tests: a private state folder for this thread (no process-wide env).
    pub static STATE_OVERRIDE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

impl App {
    // ------------------------------------------------------------ markers

    pub fn add_marker(&mut self) {
        let id = self.project.new_id();
        let n = self.project.markers.len() + 1;
        self.project.markers.push(Marker { id, time: self.playhead, name: format!("Marker {n}") });
        self.project.markers.sort_by(|a, b| a.time.total_cmp(&b.time));
    }

    pub fn jump_marker(&mut self, forward: bool) {
        let t = self.playhead;
        let target = if forward {
            self.project.markers.iter().map(|m| m.time).filter(|m| *m > t + 0.01).fold(f64::MAX, f64::min)
        } else {
            self.project.markers.iter().map(|m| m.time).filter(|m| *m < t - 0.01).fold(f64::MIN, f64::max)
        };
        if target.is_finite() && target != f64::MAX && target != f64::MIN {
            self.seek(target);
        }
    }

    /// "00:00 Intro" lines for a YouTube description.
    pub fn chapters_text(&self) -> String {
        let mut ms: Vec<&Marker> = self.project.markers.iter().collect();
        ms.sort_by(|a, b| a.time.total_cmp(&b.time));
        let mut lines = vec![];
        if ms.first().map(|m| m.time > 0.5).unwrap_or(true) {
            lines.push("0:00 Start".to_string());
        }
        for m in ms {
            let s = m.time.max(0.0) as u64;
            let ts = if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) };
            lines.push(format!("{ts} {}", m.name));
        }
        lines.join("\n")
    }

    // ------------------------------------------------------------ captions

    fn caption_track(&mut self) -> usize {
        if let Some(i) = self.project.tracks.iter().position(|t| t.name == "Captions") {
            return i;
        }
        let i = self.project.add_track();
        self.project.tracks[i].name = "Captions".into();
        i
    }

    fn caption_clip(&mut self, start: f64, dur: f64, text: String) -> Clip {
        let ann = TextAnn {
            text,
            size: (self.project.height as f32 * 0.042).max(20.0),
            background: [0, 0, 0, 170],
            padding: 12.0,
            corner: 8.0,
            caption: true,
            ..Default::default()
        };
        let mut c = self.project.make_clip(ClipContent::Text(ann), start, dur.max(0.2));
        c.xform.cy = self.project.height as f32 * 0.88;
        c
    }

    /// Add one caption at the playhead (or the given items) on the Captions track.
    pub fn add_caption(&mut self, items: Option<Vec<(f64, f64, String)>>) {
        let ti = self.caption_track();
        let items = items.unwrap_or_else(|| vec![(self.playhead, self.playhead + 3.0, "Caption text".into())]);
        let mut last = None;
        for (a, b, text) in items {
            let c = self.caption_clip(a, b - a, text);
            last = Some(c.id);
            // keep captions on one track: trim to fit before the next one
            let tr = &self.project.tracks[ti];
            if tr.fits(c.start, c.duration, None) {
                self.project.tracks[ti].clips.push(c);
            } else {
                self.project.place_clip(c, ti);
            }
        }
        self.project.tracks[ti].sort();
        self.selected = last;
    }

    pub fn captions(&self) -> Vec<(f64, f64, String)> {
        let mut v: Vec<(f64, f64, String)> = self
            .project
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .filter_map(|c| match &c.content {
                ClipContent::Text(t) if t.caption => Some((c.start, c.end(), t.text.clone())),
                _ => None,
            })
            .collect();
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        v
    }

    pub fn export_srt(&mut self) {
        let caps = self.captions();
        if caps.is_empty() {
            self.error = Some("There are no captions yet. Add some from Annotations → Caption, or use Auto captions.".into());
            return;
        }
        if let Some(p) = rfd::FileDialog::new().add_filter("Subtitles", &["srt"]).set_file_name("captions.srt").save_file() {
            match std::fs::write(&p, to_srt(&caps)) {
                Ok(()) => self.status = format!("Saved {} captions to {}", caps.len(), p.display()),
                Err(e) => self.error = Some(format!("Could not save: {e}")),
            }
        }
    }

    pub fn import_srt(&mut self) {
        if let Some(p) = rfd::FileDialog::new().add_filter("Subtitles", &["srt"]).pick_file() {
            match std::fs::read_to_string(&p) {
                Ok(s) => {
                    let items = parse_srt(&s);
                    let n = items.len();
                    self.add_caption(Some(items));
                    self.status = format!("Imported {n} captions");
                }
                Err(e) => self.error = Some(format!("Could not read: {e}")),
            }
        }
    }

    /// Transcribe the timeline's sound with Whisper (whisper.cpp or openai-whisper).
    pub fn auto_captions(&mut self) {
        let Some(engine) = whisper_engine() else {
            self.error = Some(
                "Auto captions use Whisper speech recognition, which isn't installed.\n\n\
                 Easiest on CachyOS/Arch:  paru -S whisper.cpp   (or yay)\n\
                 Alternative:  pipx install openai-whisper\n\n\
                 With whisper.cpp, CamTux also needs a model file; use \"Download speech model\" in the Annotations tab."
                    .into(),
            );
            return;
        };
        let model = whisper_model_path();
        if engine != "whisper" && !model.exists() {
            self.error = Some(format!("whisper.cpp needs a model file at\n{}\n\nClick \"Download speech model\" in the Annotations tab (about 150 MB).", model.display()));
            return;
        }
        let p = self.project.clone();
        let range = self.range;
        let (tx, rx) = channel();
        guarded(tx, move || {
            let r = (|| -> anyhow::Result<Vec<(f64, f64, String)>> {
                let (from, to) = range.unwrap_or((0.0, p.duration()));
                let dir = media::cache_dir().join(format!("asr-{}", std::process::id()));
                let _ = std::fs::create_dir_all(&dir);
                let wav = dir.join("speech.wav");
                // speech only: no click sounds (and no touching the preview's queue)
                let g = export::audio_graph_without_clicks(&p, from, to, 0);
                if g.audible_clips == 0 {
                    anyhow::bail!("There is no sound to transcribe");
                }
                let (gargs, gfile) = export::graph_args(&g.filter);
                let st = crate::proc::command("ffmpeg")
                    .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
                    .stdin(std::process::Stdio::null())
                    .args(&g.inputs)
                    .args(&gargs)
                    .args(["-map", "[aout]", "-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le"])
                    .arg(&wav)
                    .status()?;
                if let Some(f) = gfile {
                    let _ = std::fs::remove_file(f);
                }
                if !st.success() {
                    anyhow::bail!("could not mix the audio");
                }
                let srt = if engine == "whisper" {
                    let out = crate::proc::command("whisper")
                        .arg(&wav)
                        .args(["--model", "base", "--output_format", "srt", "--output_dir"])
                        .arg(&dir)
                        .output()?;
                    if !out.status.success() {
                        anyhow::bail!("whisper failed: {}", String::from_utf8_lossy(&out.stderr));
                    }
                    dir.join("speech.srt")
                } else {
                    let base = dir.join("speech");
                    let out = crate::proc::command(engine).arg("-m").arg(&model).arg("-f").arg(&wav).arg("-osrt").arg("-of").arg(&base).output()?;
                    if !out.status.success() {
                        anyhow::bail!("{engine} failed: {}", String::from_utf8_lossy(&out.stderr));
                    }
                    dir.join("speech.srt")
                };
                let items = parse_srt(&std::fs::read_to_string(&srt)?);
                let _ = std::fs::remove_dir_all(&dir);
                Ok(items.into_iter().map(|(a, b, t)| (a + from, b + from, t)).collect())
            })();
            r.map_err(|e| format!("{e:#}"))
        });
        self.jobs.captions = Some((self.edit_gen, rx));
        self.status = "Transcribing… this can take a while for long recordings.".into();
    }

    pub fn download_whisper_model(&mut self) {
        let path = whisper_model_path();
        let (tx, rx) = channel();
        guarded(tx, move || {
            let Some(dir) = path.parent() else { return Err("bad model path".into()) };
            let _ = std::fs::create_dir_all(dir);
            let tmp = path.with_extension("part");
            let r = crate::proc::command("curl").args(["-L", "--fail", "--proto", "=https", "-o"]).arg(&tmp).arg(WHISPER_MODEL_URL).status();
            let r = match r {
                Ok(s) if s.success() => {
                    let sum = crate::proc::sha256_file(&tmp);
                    if sum.as_deref() == Some(WHISPER_MODEL_SHA256) {
                        std::fs::rename(&tmp, &path).map(|_| path.clone()).map_err(|e| e.to_string())
                    } else {
                        Err("the downloaded model doesn't match the expected checksum, so it was discarded.\nYou can download a whisper.cpp model yourself and point CAMTUX_WHISPER_MODEL at it.".to_string())
                    }
                }
                Ok(s) => Err(format!("download failed ({s})")),
                Err(e) => Err(format!("could not run curl: {e}")),
            };
            if r.is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
            r
        });
        self.jobs.model_dl = Some(rx);
        self.status = "Downloading speech model (≈150 MB)…".into();
    }

    // ------------------------------------------------------------ ducking

    /// Lower the selected clip (music) wherever other clips have speech.
    pub fn auto_duck(&mut self, duck_db: f32) {
        let Some(music_id) = self.selected else {
            self.error = Some("Select the music clip that should get quieter under speech.".into());
            return;
        };
        let Some((mti, _)) = self.project.find_clip(music_id) else { return };
        let voices: Vec<Clip> = self
            .project
            .tracks
            .iter()
            .enumerate()
            .filter(|(i, t)| *i != mti && !t.muted)
            .flat_map(|(_, t)| t.clips.iter())
            .filter(|c| !c.mute_audio && c.media_id().and_then(|m| self.project.media(m)).map(|m| m.has_audio).unwrap_or(false))
            .cloned()
            .collect();
        if voices.is_empty() {
            self.error = Some("Ducking needs speech on another track (e.g. your microphone recording).".into());
            return;
        }
        let p = self.project.clone();
        let (tx, rx) = channel();
        guarded(tx, move || {
            let r = (|| -> anyhow::Result<Vec<(f64, f64)>> {
                let mut speech = vec![];
                for v in &voices {
                    let sil = export::detect_silences(&p, v, -38.0, 0.6, 0.0)?;
                    // speech = clip span minus its silences
                    let mut t = v.start;
                    for (a, b) in sil {
                        if a > t {
                            speech.push((t, a));
                        }
                        t = b;
                    }
                    if v.end() > t {
                        speech.push((t, v.end()));
                    }
                }
                Ok(merge(speech, 0.8))
            })();
            r.map_err(|e| format!("{e:#}"))
        });
        self.duck_db = duck_db;
        self.jobs.duck = Some((music_id, self.edit_gen, rx));
        self.status = "Finding speech…".into();
    }

    // ------------------------------------------------------------ frames

    pub fn export_frame_png(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("PNG image", &["png"])
            .set_file_name(format!("frame-{}.png", fmt_time(self.playhead).replace(':', "-")))
            .save_file()
        else {
            return;
        };
        // render at full size in the background (it can take a moment)
        let (p, t) = (self.project.clone(), self.playhead);
        let (tx, rx) = channel();
        guarded(tx, move || {
            let mut r = Renderer::new(false);
            r.render(&p, t, p.width).save_png(&path).map(|_| path.clone()).map_err(|e| format!("Could not save: {e}"))
        });
        self.jobs.png = Some(rx);
        self.status = "Saving frame…".into();
    }

    /// Hold the current frame of the selected video clip for `secs` seconds.
    pub fn freeze_frame(&mut self, secs: f64) {
        if self.jobs.freeze.is_some() {
            return;
        }
        self.stop_playback();
        let t = self.playhead;
        let Some(c) = self.selected.and_then(|id| self.project.clip(id)).cloned().filter(|c| c.active_at(t)) else {
            self.error = Some("Select a video clip under the playhead first.".into());
            return;
        };
        let Some(m) = c.media_id().and_then(|id| self.project.media(id)).cloned().filter(|m| m.kind == MediaKind::Video) else {
            self.error = Some("Freeze frame works on video clips.".into());
            return;
        };
        if !media::is_safe_media_path(&m.path) {
            self.error = Some("That clip's media file is missing.".into());
            return;
        }
        if self.project.find_clip(c.id).map(|(ti, _)| self.project.tracks[ti].locked).unwrap_or(true) {
            self.error = Some("That clip's track is locked.".into());
            return;
        }
        let png = media::cache_dir().join(format!("freeze-{}-{}.png", c.id, (c.src_at(t) * 1000.0) as u64));
        let (tx, rx) = channel();
        let src_t = c.src_at(t);
        guarded(tx, move || {
            let ok = media::ffmpeg()
                .args(["-y", "-ss", &format!("{src_t:.4}")])
                .args(["-protocol_whitelist", media::PROTOCOLS, "-i"])
                .arg(&m.path)
                .args(["-frames:v", "1"])
                .arg(&png)
                .status()
                .is_ok_and(|s| s.success());
            if !ok {
                return Err("Could not grab the frame.".into());
            }
            media::probe(&png, 0).map_err(|e| e.to_string())
        });
        self.jobs.freeze = Some(Freeze { clip: c.id, t, secs, asked_in: self.edit_gen, rx });
        self.status = "Freezing the frame…".into();
    }

    /// The freeze frame's picture is ready: put it on the timeline.
    fn place_freeze(&mut self, id: Id, t: f64, secs: f64, mut img: MediaItem) {
        let Some(c) = self.project.clip(id).cloned() else { return };
        let mid = self.project.new_id();
        img.id = mid;
        self.project.media.push(img);
        // too close to an edge to split: freeze before or after the clip
        let at = if self.project.split_clip(c.id, t).is_some() {
            t
        } else if t - c.start < c.end() - t {
            c.start
        } else {
            c.end()
        };
        self.project.insert_gap(at, secs);
        let Some((ti, _)) = self.project.find_clip(c.id) else { return };
        let mut f = self.project.make_clip(ClipContent::Media { media_id: mid }, at, secs);
        f.xform = c.xform_at(t);
        f.look = c.look;
        let fid = f.id;
        self.project.tracks[ti].clips.push(f);
        self.project.tracks[ti].sort();
        self.selected = Some(fid);
        if let Some(src) = self.project.media(mid).cloned() {
            self.spawn_assets(src);
        }
    }

    // ------------------------------------------------------------ clipboard

    pub fn copy_selected(&mut self, ctx: &eframe::egui::Context) {
        if let Some(c) = self.selected.and_then(|id| self.project.clip(id)) {
            self.clipboard_media = c.media_id().and_then(|m| self.project.media(m)).cloned().into_iter().collect();
            self.clipboard = vec![c.clone()];
            ctx.copy_text("camtux clip".into());
        }
    }

    pub fn paste(&mut self) {
        if self.clipboard.is_empty() {
            return;
        }
        let t = self.playhead;
        let mut last = None;
        let mut gone = 0;
        for mut c in self.clipboard.clone() {
            // media ids belong to one project: find the copied clip's file
            // in this one by path (adding it if needed)
            if let Some(mid) = c.media_id() {
                match self.paste_media(mid) {
                    Some(id) => c.set_media_id(id),
                    None => {
                        gone += 1;
                        continue;
                    }
                }
            }
            c.id = self.project.new_id();
            c.start = t;
            let ti = self.free_track_from(0, t, c.duration);
            last = Some(c.id);
            self.project.place_clip(c, ti);
        }
        if gone > 0 {
            self.status = "The copied clip's media file is missing, so it wasn't pasted.".into();
        }
        if last.is_some() {
            self.selected = last;
        }
    }

    /// This project's media item for the clipboard's media `mid`.
    fn paste_media(&mut self, mid: Id) -> Option<Id> {
        let src = self.clipboard_media.iter().find(|m| m.id == mid)?.clone();
        if let Some(m) = self.project.media.iter().find(|m| m.path == src.path && m.kind == src.kind) {
            return Some(m.id);
        }
        if !media::is_safe_media_path(&src.path) {
            return None;
        }
        let mut m = src;
        m.id = self.project.new_id();
        let id = m.id;
        self.project.media.push(m.clone());
        self.spawn_assets(m);
        Some(id)
    }

    // ------------------------------------------------------------ jobs

    pub fn poll_jobs(&mut self) {
        if let Some((job_gen, rx)) = &self.jobs.captions
            && let Ok(r) = rx.try_recv() {
                let stale = *job_gen != self.edit_gen;
                self.jobs.captions = None;
                let r = if stale && r.is_ok() { Err("the project changed while transcribing; run Auto captions again.".to_string()) } else { r };
                match r {
                    Ok(items) if items.is_empty() => self.status = "No speech found.".into(),
                    Ok(items) => {
                        let n = items.len();
                        self.add_caption(Some(items));
                        self.status = format!("Added {n} captions on the Captions track. Edit them in Properties.");
                    }
                    Err(e) => self.error = Some(format!("Auto captions failed:\n{e}")),
                }
            }
        if let Some((id, job_gen, rx)) = &self.jobs.duck
            && let Ok(r) = rx.try_recv() {
                let id = *id;
                let stale = *job_gen != self.edit_gen;
                self.jobs.duck = None;
                let r = if stale && r.is_ok() { Err("the project changed while analysing; run ducking again.".to_string()) } else { r };
                match r {
                    Ok(speech) => {
                        let g = 10f32.powf(self.duck_db / 20.0);
                        if let Some(c) = self.project.clip_mut(id) {
                            c.envelope.clear();
                            let n = speech.len();
                            for (a, b) in speech {
                                if b < c.start || a > c.end() {
                                    continue;
                                }
                                for (t, gain) in [(a - 0.4, 1.0), (a - 0.05, g), (b + 0.1, g), (b + 0.6, 1.0)] {
                                    let t = t.clamp(c.start, c.end());
                                    c.envelope.push((c.src_at(t), gain));
                                }
                            }
                            c.sort_envelope();
                            self.status = format!("Ducked the music under {n} stretches of speech.");
                        }
                    }
                    Err(e) => self.error = Some(format!("Ducking failed:\n{e}")),
                }
            }
        if let Some(rx) = &self.jobs.emoji_dl
            && let Ok(r) = rx.try_recv()
        {
            self.jobs.emoji_dl = None;
            match r {
                Ok(_) => {
                    self.emoji_index = None;
                    self.status = "Emoji installed".into();
                }
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(f) = &self.jobs.freeze
            && let Ok(r) = f.rx.try_recv()
        {
            let (id, t, secs, stale) = (f.clip, f.t, f.secs, f.asked_in != self.edit_gen);
            self.jobs.freeze = None;
            self.status.clear();
            match r {
                Ok(_) if stale => self.error = Some("The project changed while the frame was being read; freeze it again.".into()),
                Ok(img) => self.place_freeze(id, t, secs, img),
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(rx) = &self.jobs.png
            && let Ok(r) = rx.try_recv()
        {
            self.jobs.png = None;
            match r {
                Ok(p) => self.status = format!("Saved {}", p.display()),
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(rx) = &self.jobs.model_dl
            && let Ok(r) = rx.try_recv() {
                self.jobs.model_dl = None;
                match r {
                    Ok(p) => self.status = format!("Speech model saved to {}", p.display()),
                    Err(e) => self.error = Some(format!("Model download failed: {e}")),
                }
            }
    }

    // ------------------------------------------------------------ autosave & recents

    /// Recovery data lives in the data dir (cache cleaners don't touch it),
    /// one file per running instance.
    pub fn autosave_dir() -> PathBuf {
        let base = STATE_OVERRIDE
            .with(|s| s.borrow().clone())
            .or_else(|| std::env::var_os("CAMTUX_STATE_DIR").map(PathBuf::from))
            .or_else(|| dirs::state_dir().or_else(dirs::data_dir).map(|d| d.join("camtux")))
            .unwrap_or_else(|| std::env::temp_dir().join("camtux"));
        let d = base.join("autosave");
        let _ = std::fs::create_dir_all(&d);
        d
    }

    /// This session's autosave. The name is unique per session (PID plus
    /// start time), so a reused PID can never collide with an old file.
    pub fn autosave_path() -> PathBuf {
        static ID: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        let id = ID.get_or_init(|| {
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
            format!("{}-{t}", std::process::id())
        });
        Self::autosave_dir().join(format!("autosave-{id}.camtux"))
    }

    /// Hold an exclusive lock for the whole session; another instance can then
    /// tell that our autosave is alive, whatever PIDs get reused.
    pub fn hold_session_lock() {
        static LOCK: std::sync::OnceLock<Option<std::fs::File>> = std::sync::OnceLock::new();
        LOCK.get_or_init(|| {
            let f = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(Self::autosave_path().with_extension("lock")).ok()?;
            // (std's file lock: flock on Linux, LockFileEx on Windows)
            f.try_lock().is_ok().then_some(f)
        });
    }

    /// The newest autosave whose session lock nobody holds (its instance is
    /// gone), together with that lock, which the caller keeps until the user
    /// chooses Recover or Discard, so two instances can't both claim it.
    /// Lock files left over from clean sessions are tidied up on the way.
    pub fn find_orphan_autosave() -> Option<(PathBuf, std::fs::File)> {
        let mine = Self::autosave_path();
        let rd = std::fs::read_dir(Self::autosave_dir()).ok()?;
        let try_lock = |f: &std::fs::File| f.try_lock().is_ok();
        let open = |p: &std::path::Path| std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(p);
        let mut found: Vec<(std::time::SystemTime, PathBuf, std::fs::File)> = vec![];
        for e in rd.flatten() {
            let p = e.path();
            let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            if !name.starts_with("autosave-") || p.with_extension("camtux") == mine {
                continue;
            }
            if name.ends_with(".lock") {
                // stray lock of a session that ended without an autosave
                if !p.with_extension("camtux").exists()
                    && let Ok(l) = std::fs::OpenOptions::new().write(true).open(&p)
                        && try_lock(&l) {
                            // (closed first: Windows can't delete an open file)
                            drop(l);
                            let _ = std::fs::remove_file(&p);
                        }
                continue;
            }
            if !name.ends_with(".camtux") {
                continue;
            }
            let Ok(lock) = open(&p.with_extension("lock")) else { continue };
            if try_lock(&lock) {
                found.push((e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), p, lock));
            }
        }
        found.sort_by_key(|a| a.0);
        found.pop().map(|f| (f.1, f.2))
    }

    /// End of a clean session: remove our autosave and our lock file.
    pub fn end_session() {
        Self::remove_autosave_files(&Self::autosave_path());
    }

    /// Remove an autosave and its sidecar files.
    pub fn remove_autosave_files(p: &std::path::Path) {
        for ext in ["camtux", "origin", "lock"] {
            let _ = std::fs::remove_file(p.with_extension(ext));
        }
    }

    pub fn autosave_tick(&mut self) {
        if self.recover.is_some() || self.last_autosave.elapsed().as_secs() < 60 {
            return; // never touch autosaves while a recovery is being offered
        }
        self.last_autosave = std::time::Instant::now();
        let path = Self::autosave_path();
        if self.dirty() {
            let _ = self.project.save(&path);
            match &self.path {
                Some(p) => {
                    let _ = std::fs::write(path.with_extension("origin"), p.to_string_lossy().as_bytes());
                }
                None => {
                    let _ = std::fs::remove_file(path.with_extension("origin"));
                }
            }
        } else {
            Self::clear_autosave();
        }
    }

    pub fn clear_autosave() {
        let p = Self::autosave_path();
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(p.with_extension("origin"));
    }

    pub fn load_recents() -> Vec<PathBuf> {
        std::fs::read_to_string(config_dir().join("recent.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<PathBuf>>(&s).ok())
            .unwrap_or_default()
            .into_iter()
            .filter(|p| p.exists())
            .collect()
    }

    pub fn remember_recent(&mut self, p: &Path) {
        self.recents.retain(|r| r != p);
        self.recents.insert(0, p.to_path_buf());
        self.recents.truncate(10);
        let _ = std::fs::write(config_dir().join("recent.json"), serde_json::to_string(&self.recents).unwrap_or_default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn srt_roundtrip() {
        let items = vec![(1.5, 3.25, "Hello".to_string()), (3600.0, 3601.0, "two\nlines".to_string())];
        let s = to_srt(&items);
        assert!(s.contains("00:00:01,500 --> 00:00:03,250"));
        assert_eq!(parse_srt(&s), items);
        assert_eq!(merge(vec![(0.0, 1.0), (1.5, 2.0), (5.0, 6.0)], 0.8), vec![(0.0, 2.0), (5.0, 6.0)]);
    }

    #[test]
    fn autosave_orphans_use_locks_not_pids() {
        // (an App built by another test looks for orphans too)
        let _g = crate::app::APP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // never touch the real recovery folder
        let tmp = std::env::temp_dir().join(format!("camtux-state-test-{}", std::process::id()));
        STATE_OVERRIDE.with(|s| *s.borrow_mut() = Some(tmp.clone()));
        let dir = App::autosave_dir();
        assert!(dir.starts_with(&tmp));
        // a stray lock without an autosave is cleaned up
        let stray = dir.join("autosave-1-2.lock");
        std::fs::write(&stray, "").unwrap();
        // a file from a dead session (nobody holds its lock) is an orphan,
        // even if its name carries *our* PID (PID reuse)
        let dead = dir.join(format!("autosave-{}-1.camtux", std::process::id()));
        std::fs::write(&dead, "{}").unwrap();
        let (found, held) = App::find_orphan_autosave().expect("orphan");
        assert_eq!(found, dead);
        assert!(!stray.exists(), "stray lock should be removed");
        // while the finder holds the orphan's lock nobody else can claim it
        // (flock locks belong to the open file description)
        assert!(App::find_orphan_autosave().is_none());
        drop(held);
        // other tests spawn ffmpeg meanwhile: a child forked in that moment
        // holds a copy of the lock's fd until its exec closes it (O_CLOEXEC),
        // so the lock frees a moment later
        let mut again = None;
        for _ in 0..150 {
            again = App::find_orphan_autosave();
            if again.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(again.is_some(), "the orphan's lock was never released");
        drop(again);
        App::remove_autosave_files(&dead);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn playlists_are_not_media() {
        let d = std::env::temp_dir().join("camtux-safe-test");
        std::fs::create_dir_all(&d).unwrap();
        for (name, ok) in [("a.m3u8", false), ("b.ffconcat", false), ("c.txt", false), ("d.mp3", true), ("e.MP4", true)] {
            let p = d.join(name);
            std::fs::write(&p, "x").unwrap();
            assert_eq!(crate::media::is_safe_media_path(&p), ok, "{name}");
        }
        assert!(!crate::media::is_safe_media_path(std::path::Path::new("relative.mp3")));
    }
}
