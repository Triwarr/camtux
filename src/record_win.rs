//! Windows recorders.
//!
//! * Screen: ffmpeg `gdigrab` (the whole desktop or an area), cursor drawn in.
//! * Microphone and system audio: CamTux's own WASAPI capture helper
//!   (`camtux --capture-audio …`, a second copy of this program). System
//!   audio is WASAPI loopback of an output device. The helper behaves like
//!   an ffmpeg recorder: it stops on "q" on stdin and reports its progress
//!   (`out_time_us=`) on stderr, so start-time alignment works the same.
//! * Webcam: ffmpeg DirectShow.
//! * Cursor log: polled position and buttons, for cursor effects and click
//!   sounds.

use super::{FirstSample, mp4_flags, Proc, RecordSettings, RecordedFiles, Recording, Stop, check_started, ff, keep_sample, watch_first_sample, write_cursor_log};
use anyhow::{Context, Result};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

pub fn is_wayland() -> bool {
    false
}

fn host() -> cpal::Host {
    cpal::default_host()
}

/// A device's name (cpal's `Display` can fail, so never `to_string` it).
fn dev_name(d: &cpal::Device) -> Option<String> {
    use cpal::traits::DeviceTrait;
    d.description().ok().map(|x| x.name().to_string()).filter(|n| !n.is_empty())
}

/// (name, label) of the microphones.
pub fn list_mics() -> Vec<(String, String)> {
    use cpal::traits::HostTrait;
    let mut v = vec![("default".to_string(), "Default microphone".to_string())];
    if let Ok(devs) = host().input_devices() {
        for d in devs {
            if let Some(n) = dev_name(&d)
                && !v.iter().any(|x| x.0 == n)
            {
                v.push((n.clone(), n));
            }
        }
    }
    v
}

/// (name, label) of the outputs whose sound can be recorded (loopback).
pub fn list_outputs() -> Vec<(String, String)> {
    use cpal::traits::HostTrait;
    let mut v: Vec<(String, String)> = vec![];
    if let Ok(devs) = host().output_devices() {
        for d in devs {
            if let Some(n) = dev_name(&d)
                && !v.iter().any(|x| x.0 == n)
            {
                v.push((n.clone(), n));
            }
        }
    }
    v
}

/// DirectShow cameras, as ffmpeg lists them.
pub fn list_webcams() -> Vec<(String, String)> {
    let Ok(out) = crate::proc::command("ffmpeg").args(["-hide_banner", "-list_devices", "true", "-f", "dshow", "-i", "dummy"]).stdin(Stdio::null()).output() else {
        return vec![];
    };
    parse_dshow_cameras(&String::from_utf8_lossy(&out.stderr))
}

/// The `"Name" (video)` lines of `ffmpeg -list_devices true -f dshow`.
fn parse_dshow_cameras(s: &str) -> Vec<(String, String)> {
    let mut v = vec![];
    for line in s.lines() {
        if !line.trim_end().ends_with("(video)") {
            continue;
        }
        let Some(a) = line.find('"') else { continue };
        let Some(b) = line[a + 1..].find('"') else { continue };
        let name = line[a + 1..a + 1 + b].to_string();
        if !name.is_empty() && !v.iter().any(|x: &(String, String)| x.0 == name) {
            v.push((name.clone(), name));
        }
    }
    v
}

/// The capture helper for a microphone (`kind` "mic") or an output's sound
/// ("system"); `device` "default" = the default one.
fn audio_cmd(kind: &str, device: &str, out: &Path) -> Command {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("camtux.exe"));
    let mut c = crate::proc::command(exe);
    c.args(["--capture-audio", kind, device]).arg(out);
    c.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped());
    c
}

/// Voice narration: record a microphone (None = the default one) to a WAV
/// file. Stop with [`super::stop_narration`].
pub fn start_narration(mic: Option<&str>, out: &Path) -> Result<(std::process::Child, FirstSample)> {
    if let Some(d) = out.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut child = audio_cmd("mic", mic.unwrap_or("default"), out).spawn().context("could not start the microphone recorder")?;
    let first = watch_first_sample(&mut child);
    Ok((child, first))
}

/// The whole desktop (all monitors): left, top, width, height in pixels.
fn virtual_screen() -> (i32, i32, i32, i32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN};
    // SAFETY: plain system metric queries.
    unsafe { (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN).max(16), GetSystemMetrics(SM_CYVIRTUALSCREEN).max(16)) }
}

/// The area to record: the user's area kept inside the desktop, or the whole
/// desktop; even sizes (H.264 needs them).
fn capture_area(desk: (i32, i32, i32, i32), area: Option<(u32, u32, u32, u32)>) -> (i32, i32, i32, i32) {
    let (dx, dy, dw, dh) = desk;
    let (x, y, w, h) = match area {
        Some((x, y, w, h)) => {
            let x = (x as i32).clamp(dx, dx + dw - 16);
            let y = (y as i32).clamp(dy, dy + dh - 16);
            (x, y, (w as i32).clamp(16, dx + dw - x), (h as i32).clamp(16, dy + dh - y))
        }
        None => desk,
    };
    (x, y, w & !1, h & !1)
}

/// Log cursor position and pressed buttons ~60 times a second into `path`
/// as a [`crate::media::CursorLog`] (positions relative to the recorded
/// area's corner).
fn cursor_logger(path: PathBuf, stop: Arc<AtomicBool>, origin: (f32, f32), t0: Instant) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        use crate::media::{CursorLog, CursorSample};
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
        use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let mut log = CursorLog { layer: false, ..Default::default() };
        while !stop.load(Ordering::Relaxed) {
            let mut pt = POINT { x: 0, y: 0 };
            // SAFETY: GetCursorPos writes into the POINT we own; the key
            // state queries take a virtual-key code.
            let (ok, left, right) = unsafe { (GetCursorPos(&mut pt) != 0, GetAsyncKeyState(VK_LBUTTON as i32) as u16 & 0x8000 != 0, GetAsyncKeyState(VK_RBUTTON as i32) as u16 & 0x8000 != 0) };
            if ok {
                let buttons = u8::from(left) | (u8::from(right) << 1);
                let p = CursorSample(t0.elapsed().as_secs_f32(), pt.x as f32 - origin.0, pt.y as f32 - origin.1, buttons, 0);
                if keep_sample(&log, &p) {
                    log.samples.push(p);
                }
            }
            std::thread::sleep(Duration::from_millis(16));
        }
        write_cursor_log(&path, &log);
    })
}

/// Start everything.
pub fn start(settings: &RecordSettings) -> Result<Recording> {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let dir = settings.out_root.join(format!("recording-{stamp}"));
    std::fs::create_dir_all(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let mut files = RecordedFiles { dir: dir.clone(), ..Default::default() };
    let mut procs: Vec<Proc> = vec![];
    let mut cursor = None;
    let fps = settings.fps.clamp(5, 120);

    if settings.record_screen {
        let screen = dir.join("screen.mp4");
        let (x, y, w, h) = capture_area(virtual_screen(), settings.area);
        let mut c = ff();
        c.args(["-f", "gdigrab", "-draw_mouse", "1", "-framerate", &fps.to_string()])
            .args(["-offset_x", &x.to_string(), "-offset_y", &y.to_string(), "-video_size", &format!("{w}x{h}")])
            .args(["-i", "desktop"])
            .args(["-c:v", "libx264", "-preset", "veryfast", "-tune", "zerolatency", "-crf", "20", "-pix_fmt", "yuv420p", "-movflags", mp4_flags(), "-force_key_frames", "expr:gte(t,n_forced)"])
            .arg(&screen);
        procs.push(Proc::new("screen", c.spawn().context("could not start ffmpeg (is it next to camtux.exe or on the PATH?)")?, Stop::Quit, Some(screen.clone())));
        let stop = Arc::new(AtomicBool::new(false));
        let t0 = Instant::now();
        let cpath = dir.join("cursor.json");
        cursor = Some((stop.clone(), cursor_logger(cpath.clone(), stop, (x as f32, y as f32), t0), t0, cpath));
        files.screen = Some(screen);
    }

    let mut warnings: Vec<String> = vec![];
    if let Some(src) = &settings.mic {
        let p = dir.join("microphone.wav");
        match audio_cmd("mic", src, &p).spawn() {
            Ok(c) => {
                procs.push(Proc::new("mic", c, Stop::Quit, Some(p.clone())));
                files.mic = Some(p);
            }
            Err(e) => warnings.push(format!("The microphone could not be started ({e}); recording without it.")),
        }
    }
    if settings.system_audio {
        let p = dir.join("system-audio.wav");
        match audio_cmd("system", settings.system_device.as_deref().unwrap_or("default"), &p).spawn() {
            Ok(c) => {
                procs.push(Proc::new("system", c, Stop::Quit, Some(p.clone())));
                files.system = Some(p);
            }
            Err(e) => warnings.push(format!("System audio could not be started ({e}); recording without it.")),
        }
    }
    if let Some(dev) = &settings.webcam {
        let p = dir.join("webcam.mp4");
        let mut c = ff();
        c.args(["-f", "dshow", "-rtbufsize", "256M"])
            .arg("-i")
            .arg(format!("video={dev}"))
            .args(["-c:v", "libx264", "-preset", "veryfast", "-tune", "zerolatency", "-crf", "23", "-pix_fmt", "yuv420p", "-movflags", mp4_flags(), "-force_key_frames", "expr:gte(t,n_forced)"])
            .arg(&p);
        if let Ok(ch) = c.spawn() {
            procs.push(Proc::new("webcam", ch, Stop::Quit, Some(p.clone())));
            files.webcam = Some(p);
        }
    }
    if procs.is_empty() {
        anyhow::bail!("Nothing to record: enable the screen, a microphone, system audio or a webcam");
    }
    let fatal = check_started(&mut procs, &mut files, &mut warnings);
    let mut rec = Recording { procs, cursor, started: Instant::now(), files, warnings };
    if let Some(f) = fatal {
        let _ = rec.stop_inner();
        anyhow::bail!("{f} Check that ffmpeg (with gdigrab and libx264) is next to camtux.exe or on the PATH.");
    }
    if rec.procs.is_empty() {
        let _ = rec.stop_inner();
        anyhow::bail!("None of the selected sources could be opened.\n{}", rec.warnings.join("\n"));
    }
    Ok(rec)
}

// ------------------------------------------------------------ audio capture helper

/// `camtux --capture-audio <mic|system> <device|default> <out.wav>`: record
/// until "q" (or end of input) on stdin. Returns the exit code.
pub fn capture_audio_main(kind: &str, device: &str, out: &Path) -> i32 {
    match capture_audio(kind, device, out) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("audio capture failed: {e:#}");
            1
        }
    }
}

fn capture_audio(kind: &str, device: &str, out: &Path) -> Result<()> {
    use cpal::SampleFormat as F;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let host = host();
    let system = kind == "system";
    let dev = if system {
        if device == "default" { host.default_output_device() } else { host.output_devices()?.find(|d| dev_name(d).as_deref() == Some(device)) }
    } else if device == "default" {
        host.default_input_device()
    } else {
        host.input_devices()?.find(|d| dev_name(d).as_deref() == Some(device))
    }
    .with_context(|| format!("no audio device \"{device}\""))?;
    // loopback records an output in its own (mix) format
    let supported = if system { dev.default_output_config()? } else { dev.default_input_config()? };
    let cfg = supported.config();
    let (rate, channels) = (cfg.sample_rate, cfg.channels);
    let (tx, rx) = channel::<Vec<i16>>();
    let stream = match supported.sample_format() {
        F::F32 => build::<f32>(&dev, &cfg, tx)?,
        F::I16 => build::<i16>(&dev, &cfg, tx)?,
        F::I32 => build::<i32>(&dev, &cfg, tx)?,
        F::U16 => build::<u16>(&dev, &cfg, tx)?,
        F::U8 => build::<u8>(&dev, &cfg, tx)?,
        F::F64 => build::<f64>(&dev, &cfg, tx)?,
        f => anyhow::bail!("unsupported sample format {f:?}"),
    };
    stream.play()?;
    let mut wav = WavWriter::create(out, rate, channels)?;
    // stop on "q" or when the recorder closes our input
    let stop = Arc::new(AtomicBool::new(false));
    {
        let stop = stop.clone();
        std::thread::spawn(move || {
            use std::io::Read;
            let mut b = [0u8; 1];
            let mut input = std::io::stdin();
            loop {
                match input.read(&mut b) {
                    Ok(1) if b[0] != b'q' => continue,
                    _ => break,
                }
            }
            stop.store(true, Ordering::SeqCst);
        });
    }
    record_loop(&rx, &stop, &mut wav, system, &mut std::io::stderr())?;
    drop(stream);
    while let Ok(buf) = rx.try_recv() {
        wav.write(&buf)?;
    }
    wav.update_header()?;
    Ok(())
}

/// Write what arrives until `stop`: progress lines for the recorder's
/// first-sample clock, a header kept current, and (for loopback, which
/// delivers nothing while nothing plays) silence filling the gaps so the
/// file keeps real time.
fn record_loop(rx: &Receiver<Vec<i16>>, stop: &AtomicBool, wav: &mut WavWriter, fill_gaps: bool, progress: &mut impl Write) -> Result<()> {
    let t0 = Instant::now();
    let mut last_data = Instant::now();
    let mut last_report = Instant::now();
    let mut last_header = Instant::now();
    let rate = wav.rate.max(1) as u64;
    let ch = wav.channels.max(1) as u64;
    while !stop.load(Ordering::SeqCst) {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(buf) => {
                wav.write(&buf)?;
                last_data = Instant::now();
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if fill_gaps && last_data.elapsed() > Duration::from_millis(150) {
            let expected = (t0.elapsed().as_secs_f64() * rate as f64) as u64;
            let have = wav.samples / ch;
            if expected > have + rate / 10 {
                wav.write_silence((expected - have) * ch)?;
            }
        }
        let frames = wav.samples / ch;
        if frames > 0 && last_report.elapsed() >= Duration::from_millis(100) {
            last_report = Instant::now();
            let _ = writeln!(progress, "out_time_us={}", frames * 1_000_000 / rate);
        }
        if last_header.elapsed() >= Duration::from_secs(1) {
            last_header = Instant::now();
            wav.update_header()?;
        }
    }
    Ok(())
}

fn build<T>(dev: &cpal::Device, cfg: &cpal::StreamConfig, tx: std::sync::mpsc::Sender<Vec<i16>>) -> Result<cpal::Stream>
where
    T: cpal::SizedSample + Send + 'static,
    i16: cpal::FromSample<T>,
{
    use cpal::Sample;
    use cpal::traits::DeviceTrait;
    let stream = dev.build_input_stream::<T, _, _>(
        *cfg,
        move |data: &[T], _| {
            let _ = tx.send(data.iter().map(|&s| s.to_sample::<i16>()).collect());
        },
        |e| eprintln!("audio stream error: {e}"),
        None,
    )?;
    Ok(stream)
}

/// A 16-bit PCM WAV file written as it grows.
struct WavWriter {
    file: std::io::BufWriter<std::fs::File>,
    /// Samples written (all channels).
    samples: u64,
    rate: u32,
    channels: u16,
}

impl WavWriter {
    fn create(path: &Path, rate: u32, channels: u16) -> Result<Self> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let mut w = WavWriter { file: std::io::BufWriter::new(std::fs::File::create(path)?), samples: 0, rate, channels: channels.max(1) };
        w.file.write_all(&wav_header(rate, w.channels, 0))?;
        Ok(w)
    }

    fn write(&mut self, s: &[i16]) -> Result<()> {
        let mut bytes = Vec::with_capacity(s.len() * 2);
        for v in s {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        self.file.write_all(&bytes)?;
        self.samples += s.len() as u64;
        Ok(())
    }

    fn write_silence(&mut self, n: u64) -> Result<()> {
        let zeros = vec![0u8; (n as usize).min(1 << 22) * 2];
        let mut left = n;
        while left > 0 {
            let k = left.min(zeros.len() as u64 / 2);
            self.file.write_all(&zeros[..k as usize * 2])?;
            left -= k;
        }
        self.samples += n;
        Ok(())
    }

    fn update_header(&mut self) -> Result<()> {
        use std::io::Seek;
        self.file.flush()?;
        let data = (self.samples * 2).min(u32::MAX as u64 - 36) as u32;
        let f = self.file.get_mut();
        f.seek(std::io::SeekFrom::Start(0))?;
        f.write_all(&wav_header(self.rate, self.channels, data))?;
        f.seek(std::io::SeekFrom::End(0))?;
        Ok(())
    }
}

fn wav_header(rate: u32, channels: u16, data_bytes: u32) -> Vec<u8> {
    let mut h = Vec::with_capacity(44);
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    h.extend_from_slice(b"WAVEfmt ");
    h.extend_from_slice(&16u32.to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes());
    h.extend_from_slice(&channels.to_le_bytes());
    h.extend_from_slice(&rate.to_le_bytes());
    h.extend_from_slice(&(rate * channels as u32 * 2).to_le_bytes());
    h.extend_from_slice(&(channels * 2).to_le_bytes());
    h.extend_from_slice(&16u16.to_le_bytes());
    h.extend_from_slice(b"data");
    h.extend_from_slice(&data_bytes.to_le_bytes());
    h
}

// ------------------------------------------------------------ global toggle

/// `camtux --toggle-record` and friends: a message file dropped in a
/// per-user folder that the running CamTux watches. Whether one is running
/// is told by the lock it holds on `listener.lock`.
fn ipc_dir() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(d) = IPC_OVERRIDE.with(|o| o.borrow().clone()) {
        std::fs::create_dir_all(&d).ok()?;
        return Some(d);
    }
    let d = dirs::data_local_dir()?.join("CamTux").join("ipc");
    std::fs::create_dir_all(&d).ok()?;
    Some(d)
}

#[cfg(test)]
thread_local! {
    /// Tests: a private message folder for this thread (an App built by
    /// another test holds the real one).
    static IPC_OVERRIDE: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

/// Send a command to a running CamTux.
pub fn ipc_send(cmd: &str) -> bool {
    let Some(dir) = ipc_dir() else { return false };
    let Ok(lock) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("listener.lock")) else { return false };
    if lock.try_lock().is_ok() {
        return false; // nobody holds it: CamTux isn't running
    }
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let tmp = dir.join(format!("{stamp}.part"));
    std::fs::write(&tmp, cmd).is_ok() && std::fs::rename(&tmp, dir.join(format!("{stamp}.msg"))).is_ok()
}

/// Watch for commands; each one is forwarded on the channel.
pub fn ipc_listen(on_msg: impl Fn() + Send + 'static) -> Receiver<String> {
    let (tx, rx) = channel();
    let Some(dir) = ipc_dir() else { return rx };
    let Ok(lock) = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(dir.join("listener.lock")) else { return rx };
    if lock.try_lock().is_err() {
        return rx; // another CamTux has the shortcut
    }
    std::thread::spawn(move || {
        let _held = lock;
        loop {
            if let Ok(rd) = std::fs::read_dir(&dir) {
                let mut msgs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "msg")).collect();
                msgs.sort();
                for p in msgs {
                    let msg = std::fs::read_to_string(&p).unwrap_or_default().trim().chars().take(64).collect::<String>();
                    let _ = std::fs::remove_file(&p);
                    if msg.is_empty() {
                        continue;
                    }
                    if tx.send(msg).is_err() {
                        return;
                    }
                    on_msg();
                }
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    });
    rx
}

#[cfg(test)]
mod tests {
    #[test]
    fn dshow_cameras_are_parsed() {
        let s = r#"[dshow @ 0000020c] "Integrated Camera" (video)
[dshow @ 0000020c]   Alternative name "@device_pnp_\\?\usb#vid_04f2"
[dshow @ 0000020c] "OBS Virtual Camera" (video)
[dshow @ 0000020c] "Microphone (Realtek(R) Audio)" (audio)"#;
        let v = super::parse_dshow_cameras(s);
        assert_eq!(v.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), vec!["Integrated Camera", "OBS Virtual Camera"]);
    }

    #[test]
    fn areas_stay_on_the_desktop_with_even_sizes() {
        // two monitors, the left one at negative x
        let desk = (-1920, 0, 3840, 1080);
        assert_eq!(super::capture_area(desk, None), desk);
        assert_eq!(super::capture_area(desk, Some((100, 50, 801, 601))), (100, 50, 800, 600));
        assert_eq!(super::capture_area(desk, Some((5000, 5000, 400, 400))), (1904, 1064, 16, 16));
    }

    /// The capture loop: real audio is written as it comes, a silent
    /// loopback is filled so the file keeps real time, progress is reported
    /// for the start-time alignment, and the file is a valid WAV.
    #[test]
    fn capture_loop_keeps_real_time() {
        use std::sync::atomic::AtomicBool;
        let p = std::env::temp_dir().join(format!("camtux-loop-{}.wav", std::process::id()));
        let mut wav = super::WavWriter::create(&p, 48000, 2).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let s2 = stop.clone();
        std::thread::spawn(move || {
            // 0.25 s of sound, then nothing (nothing playing) for 1 s
            for _ in 0..5 {
                tx.send(vec![1000i16; 4800]).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            std::thread::sleep(std::time::Duration::from_millis(1000));
            s2.store(true, std::sync::atomic::Ordering::SeqCst);
            drop(tx);
        });
        let mut progress = Vec::new();
        super::record_loop(&rx, &stop, &mut wav, true, &mut progress).unwrap();
        wav.update_header().unwrap();
        drop(wav);
        let secs = (std::fs::metadata(&p).unwrap().len() - 44) as f64 / (48000.0 * 4.0);
        assert!((secs - 1.25).abs() < 0.2, "{secs} s for 1.25 s of real time");
        let text = String::from_utf8(progress).unwrap();
        assert!(text.lines().any(|l| l.starts_with("out_time_us=")), "{text}");
        let m = crate::media::probe(&p, 1).unwrap();
        assert!((m.duration - secs).abs() < 0.05, "{} vs {secs}", m.duration);
        // a microphone isn't filled: only what arrived
        let p2 = p.with_extension("mic.wav");
        let mut wav = super::WavWriter::create(&p2, 48000, 2).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(vec![5i16; 9600]).unwrap();
        drop(tx);
        super::record_loop(&rx, &AtomicBool::new(false), &mut wav, false, &mut Vec::new()).unwrap();
        wav.update_header().unwrap();
        assert_eq!(std::fs::metadata(&p2).unwrap().len(), 44 + 9600 * 2);
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(&p2);
    }

    #[test]
    fn wav_header_is_valid() {
        let h = super::wav_header(48000, 2, 400);
        assert_eq!(h.len(), 44);
        assert_eq!(&h[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes([h[4], h[5], h[6], h[7]]), 436);
        assert_eq!(u32::from_le_bytes([h[28], h[29], h[30], h[31]]), 192_000);
    }

    /// The toggle shortcut reaches a running CamTux, and says when none runs.
    #[test]
    fn toggle_messages_arrive() {
        let dir = std::env::temp_dir().join(format!("camtux-ipc-{}", std::process::id()));
        super::IPC_OVERRIDE.with(|o| *o.borrow_mut() = Some(dir));
        // nobody listening yet
        assert!(!super::ipc_send("toggle"));
        let rx = super::ipc_listen(|| {});
        assert!(super::ipc_send("toggle"));
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap(), "toggle");
    }

    /// Records two seconds of the desktop and the default output's sound
    /// (CAMTUX_REC_TEST=1; the helper is the test binary itself, so only the
    /// screen and a direct helper run are checked).
    #[test]
    fn record_screen_and_capture_helper() {
        if std::env::var_os("CAMTUX_REC_TEST").is_none() {
            return;
        }
        // the helper, run in-process: loopback of the default output for 1.5 s
        let wav = std::env::temp_dir().join(format!("camtux-loop-{}.wav", std::process::id()));
        let w2 = wav.clone();
        let h = std::thread::spawn(move || super::capture_audio("system", "default", &w2));
        std::thread::sleep(std::time::Duration::from_millis(1500));
        // (it stops when stdin ends; in a test stdin is closed or empty)
        match h.join().unwrap() {
            Ok(()) => {
                let m = crate::media::probe(&wav, 1).unwrap();
                eprintln!("loopback wav: {} s", m.duration);
            }
            Err(e) => eprintln!("no audio device on this machine: {e:#}"),
        }
        let s = super::RecordSettings { mic: None, system_audio: false, countdown: 0, out_root: std::env::temp_dir().join("camtux-rec"), ..Default::default() };
        let r = super::start(&s).expect("start");
        std::thread::sleep(std::time::Duration::from_secs(3));
        let t0 = std::time::Instant::now();
        let f = r.stop();
        eprintln!("PERF stop took {:.0} ms", t0.elapsed().as_secs_f64() * 1000.0);
        let screen = f.screen.expect("screen file");
        let m = crate::media::probe(&screen, 1).unwrap();
        eprintln!("screen: {} s {}x{}", m.duration, m.width, m.height);
        assert!(m.duration > 2.0);
        let log = crate::media::load_cursor_log(&f.dir.join("cursor.json"));
        eprintln!("cursor samples: {}", log.samples.len());
        assert!(!log.samples.is_empty());
    }
}
