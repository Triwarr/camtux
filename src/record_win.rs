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

use crate::sound_in::{WavWriter, record_loop};
use super::{audio_cmd, CAMERA_ENCODER, Plan, RecordSettings, Recording, SCREEN_ENCODER, Source, begin, ff, mp4_flags, new_dir};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::Stdio;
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

/// The whole desktop (all monitors): left, top, width, height in pixels.
fn virtual_screen() -> (i32, i32, i32, i32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN};
    // SAFETY: plain system metric queries.
    unsafe { (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN).max(16), GetSystemMetrics(SM_CYVIRTUALSCREEN).max(16)) }
}

/// The area to record: the user's area kept inside the desktop, or the whole
/// desktop; even sizes (H.264 needs them).
fn capture_area(desk: (i32, i32, i32, i32), area: Option<(i32, i32, u32, u32)>) -> (i32, i32, i32, i32) {
    let (dx, dy, dw, dh) = desk;
    let (x, y, w, h) = match area {
        Some((x, y, w, h)) => {
            let x = x.clamp(dx, dx + dw - 16);
            let y = y.clamp(dy, dy + dh - 16);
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
        use crate::media::CursorSample;
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
        use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let mut keeper = super::CursorKeeper::new(path, false);
        // held now, or pressed since the last look (a quick click fits in
        // between two looks)
        // SAFETY: takes a virtual-key code.
        let pressed = |key: u16| unsafe { GetAsyncKeyState(key as i32) as u16 & 0x8001 != 0 };
        // (with the buttons swapped the right one is the first)
        // SAFETY: a plain query.
        let swapped = unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetSystemMetrics(windows_sys::Win32::UI::WindowsAndMessaging::SM_SWAPBUTTON) != 0 };
        let (first, second) = if swapped { (VK_RBUTTON, VK_LBUTTON) } else { (VK_LBUTTON, VK_RBUTTON) };
        // (what was clicked before doesn't count)
        let _ = (pressed(first), pressed(second));
        while !stop.load(Ordering::Relaxed) {
            let mut pt = POINT { x: 0, y: 0 };
            // SAFETY: GetCursorPos writes into the POINT we own.
            let ok = unsafe { GetCursorPos(&mut pt) != 0 };
            let (left, right) = (pressed(first), pressed(second));
            if ok {
                let buttons = u8::from(left) | (u8::from(right) << 1);
                let p = CursorSample(t0.elapsed().as_secs_f32(), pt.x as f32 - origin.0, pt.y as f32 - origin.1, buttons, 0);
                keeper.add(p);
            }
            keeper.save_now_and_then();
            std::thread::sleep(Duration::from_millis(16));
        }
        keeper.finish();
    })
}

/// Start everything.
pub fn start(settings: &RecordSettings) -> Result<Recording> {
    let dir = new_dir(settings)?;
    let mut plans: Vec<Plan> = vec![];
    let mut cursor = None;
    let fps = settings.fps.clamp(5, 120);
    if settings.record_screen {
        let (x, y, w, h) = capture_area(virtual_screen(), settings.region.area());
        let make = move |out: &Path| {
            let mut c = ff();
            c.args(["-f", "gdigrab", "-draw_mouse", "1", "-framerate", &fps.to_string()])
                .args(["-offset_x", &x.to_string(), "-offset_y", &y.to_string(), "-video_size", &format!("{w}x{h}")])
                .args(["-i", "desktop"])
                .args(SCREEN_ENCODER)
                .args(["-flush_packets", "1", "-movflags", mp4_flags()])
                .arg(out);
            c
        };
        plans.push(Plan { source: Source::Screen, make: Box::new(make) });
        let stop = Arc::new(AtomicBool::new(false));
        let t0 = Instant::now();
        let cpath = dir.join("cursor.json");
        cursor = Some((stop.clone(), cursor_logger(cpath.clone(), stop, (x as f32, y as f32), t0), t0, cpath));
    }
    if let Some(src) = settings.mic.clone() {
        plans.push(Plan { source: Source::Microphone, make: Box::new(move |out| audio_cmd("mic", &src, out)) });
    }
    if settings.system_audio {
        let dev = settings.system_device.clone().unwrap_or_else(|| "default".into());
        plans.push(Plan { source: Source::System, make: Box::new(move |out| audio_cmd("system", &dev, out)) });
    }
    if let Some(dev) = settings.webcam.clone() {
        let make = move |out: &Path| {
            let mut c = ff();
            c.args(["-f", "dshow", "-rtbufsize", "256M", "-i"]).arg(format!("video={dev}")).args(CAMERA_ENCODER).args(["-flush_packets", "1", "-movflags", mp4_flags()]).arg(out);
            c
        };
        plans.push(Plan { source: Source::Camera, make: Box::new(make) });
    }
    match begin(settings, dir, vec![], plans, vec![]) {
        Ok(mut rec) => {
            rec.cursor = cursor;
            Ok(rec)
        }
        Err(e) => {
            if let Some((stop, ..)) = cursor {
                stop.store(true, Ordering::Relaxed);
            }
            Err(e)
        }
    }
}

// ------------------------------------------------------------ audio capture helper

pub(super) fn capture_audio(kind: &str, device: &str, out: &Path) -> Result<()> {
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
    // (surround sound and microphone arrays come out as stereo)
    let mut wav = WavWriter::create(out, rate, channels.min(2))?;
    wav.from = channels.max(1);
    wav.array = !system;
    let stop = crate::sound_in::until_quit();
    record_loop(&rx, &stop, &mut wav, system.then_some(Duration::from_millis(150)), &mut std::io::stderr())?;
    drop(stream);
    while let Ok(buf) = rx.try_recv() {
        let new = wav.stereo(buf);
        wav.write(&new)?;
    }
    wav.update_header()?;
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
                    let msg = std::fs::read_to_string(&p).unwrap_or_default().trim().chars().take(1 << 20).collect::<String>();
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
        let screen = f.file(super::super::Source::Screen).expect("screen file");
        let m = crate::media::probe(&screen, 1).unwrap();
        eprintln!("screen: {} s {}x{}", m.duration, m.width, m.height);
        assert!(m.duration > 2.0);
        let log = crate::media::load_cursor_log(&f.dir.join("cursor.json"));
        eprintln!("cursor samples: {}", log.samples.len());
        assert!(!log.samples.is_empty());
    }
}
