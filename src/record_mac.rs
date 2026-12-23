//! Mac recorders.
//!
//! * Screen: ffmpeg `avfoundation` ("Capture screen N"), pointer drawn in, in
//!   the screen's own pixels (on a Retina display twice the size in points).
//! * Microphone and system audio: `sound_card.rs`, a second copy of this
//!   program. System audio needs macOS 14.6.
//! * Webcam: ffmpeg `avfoundation`.
//! * Cursor log: polled position and buttons, for cursor effects and click
//!   sounds.
//!
//! macOS asks the user before a program may see the screen, the microphone or
//! the camera: that is settled before a recording starts.

use super::{CAMERA_ENCODER, DesktopPicture, Plan, RecordSettings, Recording, Region, SCREEN_ENCODER, Source, audio_cmd, begin, ff, mp4_flags, new_dir};
pub use crate::sound_card::{list_mics, list_outputs};
use crate::system::Screen;
use anyhow::Result;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// What to do when macOS doesn't show CamTux the screen.
pub const NO_SCREEN: &str = "macOS doesn't let CamTux see the screen yet.\n\n1. In System Settings › Privacy & Security › Screen & System Audio Recording, switch on CamTux.\n2. Close CamTux and open it again.\n\nIf it still doesn't work after that, remove CamTux from that list with −, and try again: the permission was for an earlier version.";

pub fn is_wayland() -> bool {
    false
}

/// Cameras, as ffmpeg lists them.
pub fn list_webcams() -> Vec<(String, String)> {
    let Ok(out) = crate::proc::command("ffmpeg").args(["-hide_banner", "-f", "avfoundation", "-list_devices", "true", "-i", ""]).stdin(Stdio::null()).output() else {
        return vec![];
    };
    parse_cameras(&String::from_utf8_lossy(&out.stderr))
}

/// The `[0] Name` lines between "video devices:" and "audio devices:",
/// without the screens.
fn parse_cameras(s: &str) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = vec![];
    for l in s.lines().skip_while(|l| !l.contains("video devices:")).skip(1).take_while(|l| !l.contains("audio devices:")) {
        // "[AVFoundation indev @ 0x7f8] [0] FaceTime HD Camera"
        let Some(rest) = l.split_once("] [").map(|x| x.1) else { continue };
        let Some((n, name)) = rest.split_once("] ") else { continue };
        let name = name.trim();
        if n.bytes().all(|b| b.is_ascii_digit()) && !name.is_empty() && !name.starts_with("Capture screen ") && !v.iter().any(|x| x.0 == name) {
            v.push((name.to_string(), name.to_string()));
        }
    }
    v
}

/// Which screen to record, and which part of it in its own pixels. `scale`:
/// pixels per point.
fn what(screens: &[Screen], region: Region, scale: impl Fn(usize) -> f64) -> Option<(usize, [i32; 4])> {
    let main = screens.iter().position(|s| s.primary).unwrap_or(0);
    let (n, part) = match region {
        Region::Screen(n) if n < screens.len() => (n, None),
        Region::Screen(_) | Region::All => (main, None),
        Region::Area(x, y, w, h) => {
            // (ffmpeg records one screen: the one that has most of the area)
            let shared = |s: &Screen| {
                let (sx, sy, sw, sh) = s.area;
                let over = |a: i32, al: i32, b: i32, bl: i32| ((a + al).min(b + bl) - a.max(b)).max(0) as i64;
                over(x, w as i32, sx, sw as i32) * over(y, h as i32, sy, sh as i32)
            };
            let n = (0..screens.len()).max_by_key(|n| (shared(&screens[*n]), *n == main))?;
            (n, Some((x, y, w as i32, h as i32)))
        }
    };
    let (sx, sy, sw, sh) = screens.get(n)?.area;
    let (sw, sh) = (sw as i32, sh as i32);
    let (x, y, w, h) = part
        .map(|(x, y, w, h)| {
            let (x, y) = ((x - sx).clamp(0, (sw - 16).max(0)), (y - sy).clamp(0, (sh - 16).max(0)));
            (x, y, w.clamp(16, (sw - x).max(16)), h.clamp(16, (sh - y).max(16)))
        })
        .unwrap_or((0, 0, sw, sh));
    let k = scale(n);
    let px = |v: i32| (v as f64 * k).round() as i32;
    Some((n, [px(x), px(y), px(w) & !1, px(h) & !1]))
}

/// Log pointer position and pressed buttons ~60 times a second into `path`,
/// in pixels of the recorded part (`origin` is its corner on the desktop, in
/// points).
fn cursor_logger(path: PathBuf, stop: Arc<AtomicBool>, origin: (f64, f64), scale: f64, t0: Instant) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        use crate::mac::{button_down, clicks, pointer};
        let mut keeper = super::CursorKeeper::new(path, false);
        let mut counted = clicks();
        while !stop.load(Ordering::Relaxed) {
            // held now, or pressed since the last look (a quick click fits
            // in between two looks)
            let now = clicks();
            let (left, right) = (button_down(0) || now.0 != counted.0, button_down(1) || now.1 != counted.1);
            counted = now;
            if let Some((x, y)) = pointer() {
                let buttons = u8::from(left) | (u8::from(right) << 1);
                keeper.add(crate::media::CursorSample(t0.elapsed().as_secs_f32(), ((x - origin.0) * scale) as f32, ((y - origin.1) * scale) as f32, buttons, 0));
            }
            keeper.save_now_and_then();
            std::thread::sleep(Duration::from_millis(16));
        }
        keeper.finish();
    })
}

/// Start everything. (Waits while macOS asks its questions, so not on the
/// window's thread.)
pub fn start(settings: &RecordSettings) -> Result<Recording> {
    use crate::mac::{Ask, may};
    if settings.record_screen && !crate::mac::may_see_screen() {
        anyhow::bail!(
            NO_SCREEN
        );
    }
    let mut warnings = vec![];
    let mut extra = None;
    let mic = settings.mic.clone().filter(|_| {
        let ok = may(Ask::Microphone);
        if !ok {
            warnings.push(Ask::Microphone.refused().to_string());
        }
        ok
    });
    let webcam = settings.webcam.clone().filter(|_| {
        let ok = may(Ask::Camera);
        if !ok {
            warnings.push(Ask::Camera.refused().to_string());
        }
        ok
    });
    let dir = new_dir(settings)?;
    let mut plans: Vec<Plan> = vec![];
    let mut cursor = None;
    let fps = settings.fps.clamp(5, 120);
    if settings.record_screen {
        let screens = crate::system::screens();
        let Some((n, [x, y, w, h])) = what(&screens, settings.region, crate::mac::screen_scale) else {
            let _ = std::fs::remove_dir_all(&dir);
            anyhow::bail!("No screen could be found to record.");
        };
        let mut enc: Vec<String> = SCREEN_ENCODER.iter().map(|s| s.to_string()).collect();
        enc[1] = format!("crop={w}:{h}:{x}:{y},{}", enc[1]);
        let make = move |out: &Path| {
            let mut c = ff();
            c.args(["-f", "avfoundation", "-capture_cursor", "1", "-framerate", &fps.to_string(), "-pixel_format", "bgr0", "-i", &format!("Capture screen {n}:none")])
                .args(&enc)
                .args(["-r", &fps.to_string(), "-flush_packets", "1", "-movflags", mp4_flags()])
                .arg(out);
            c
        };
        plans.push(Plan { source: Source::Screen, make: Box::new(make) });
        let stop = Arc::new(AtomicBool::new(false));
        let t0 = Instant::now();
        let cpath = dir.join("cursor.json");
        let k = crate::mac::screen_scale(n);
        let corner = (screens[n].area.0 as f64 + x as f64 / k, screens[n].area.1 as f64 + y as f64 / k);
        cursor = Some((stop.clone(), cursor_logger(cpath.clone(), stop, corner, k, t0), t0, cpath));
    }
    if let Some(src) = mic {
        plans.push(Plan { source: Source::Microphone, make: Box::new(move |out| audio_cmd("mic", &src, out)) });
    }
    let system_audio = settings.system_audio && {
        let new = crate::mac::version_is(14, 6);
        let ok = new && may(Ask::Sound);
        if !ok {
            extra = Some(if new { Ask::Sound.refused().to_string() } else { "System audio can't be recorded: that needs macOS 14.6 or newer.".to_string() });
        }
        ok
    };
    if system_audio {
        let dev = settings.system_device.clone().unwrap_or_else(|| "default".into());
        plans.push(Plan { source: Source::System, make: Box::new(move |out| audio_cmd("system", &dev, out)) });
    }
    if let Some(dev) = webcam {
        let make = move |out: &Path| {
            let mut c = ff();
            c.args(["-f", "avfoundation", "-framerate", "30", "-i"]).arg(format!("{dev}:none")).args(CAMERA_ENCODER).args(["-flush_packets", "1", "-movflags", mp4_flags()]).arg(out);
            c
        };
        plans.push(Plan { source: Source::Camera, make: Box::new(make) });
    }
    match begin(settings, dir, vec![], plans, warnings.into_iter().chain(extra).collect()) {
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

/// A small picture of the whole desktop, to choose an area on.
pub fn picture_of_desktop() -> Result<DesktopPicture, String> {
    if !crate::mac::may_see_screen() {
        return Err("Switch on CamTux in System Settings › Privacy & Security › Screen & System Audio Recording, then open it again".into());
    }
    let s = crate::system::screens();
    let (x0, y0, dw, dh) = super::whole_desktop(&s).ok_or("The screens couldn't be found")?;
    let k = 960.0 / dw as f32;
    let (w, h) = (960u32, ((dh as f32 * k) as u32).clamp(16, 4000));
    let mut all = tiny_skia::Pixmap::new(w, h).ok_or("The screens couldn't be found")?;
    let mut some = false;
    for (i, s) in s.iter().enumerate() {
        let png = std::env::temp_dir().join(format!("camtux-screen-{}-{i}.png", std::process::id()));
        let ok = crate::proc::command("screencapture").args(["-x", "-D", &(i + 1).to_string()]).arg(&png).stdin(Stdio::null()).status().is_ok_and(|s| s.success());
        let pic = ok.then(|| tiny_skia::Pixmap::load_png(&png).ok()).flatten();
        let _ = std::fs::remove_file(&png);
        let Some(pic) = pic else { continue };
        some = true;
        let f = s.area.2 as f32 * k / pic.width() as f32;
        let at = tiny_skia::Transform::from_translate((s.area.0 - x0) as f32 * k, (s.area.1 - y0) as f32 * k).pre_scale(f, f);
        let paint = tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
        all.draw_pixmap(0, 0, pic.as_ref(), &paint, at, None);
    }
    if !some {
        return Err("No picture of the screen could be taken".into());
    }
    Ok((w as usize, h as usize, all.take(), (x0, y0, dw, dh)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cameras_are_parsed() {
        let s = "[AVFoundation indev @ 0x7fa] AVFoundation video devices:\n[AVFoundation indev @ 0x7fa] [0] FaceTime HD Camera\n[AVFoundation indev @ 0x7fa] [1] iPhone [1] Camera\n[AVFoundation indev @ 0x7fa] [2] Capture screen 0\n[AVFoundation indev @ 0x7fa] AVFoundation audio devices:\n[AVFoundation indev @ 0x7fa] [0] MacBook Pro Microphone\n";
        assert_eq!(parse_cameras(s).iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["FaceTime HD Camera", "iPhone [1] Camera"]);
        assert!(parse_cameras("nothing").is_empty());
    }

    /// What the Mac plays is recorded where it is heard: a tone played by
    /// CamTux's own player, whose moment is known.
    #[test]
    fn system_audio_is_on_time() {
        if std::env::var_os("CAMTUX_SOUND_TEST").is_none() {
            return;
        }
        let _one = crate::player::LOUD.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("camtux-tap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tone = dir.join("tone.wav");
        assert!(crate::media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "aevalsrc='if(between(t,1,1.5),0.5*sin(2*PI*880*t),0)':s=48000:d=2"]).arg(&tone).status().unwrap().success());
        let mut p = crate::model::Project::default();
        p.media.push(crate::media::probe(&tone, 1).unwrap());
        let c = p.make_clip(crate::model::ClipContent::Media { media_id: 1 }, 0.0, 2.0);
        p.tracks[0].clips.push(c);
        let out = dir.join("tap.wav");
        let mut child = crate::system::spawn_tied(audio_cmd("system", "default", &out)).unwrap();
        let m = super::super::Monitor::of(&mut child);
        let t = Instant::now();
        while m.first.lock().unwrap().is_none() {
            assert!(t.elapsed().as_secs() < 10, "nothing comes: {}", m.said());
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(1000));
        let gate = crate::player::Gate::new(1);
        let mut a = crate::export::AudioPreview::with_player(crate::player::Player::new());
        a.start(&p, 0.0, &gate);
        std::thread::sleep(Duration::from_millis(3000));
        a.stop();
        super::super::stop_narration(child);
        let first = m.first.lock().unwrap().unwrap();
        let heard = gate.start().expect("it played") + Duration::from_secs(1);
        let o = crate::media::ffmpeg().arg("-i").arg(&out).args(["-ac", "1", "-ar", "48000", "-f", "f32le", "-"]).output().unwrap();
        let s: Vec<f32> = o.stdout.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
        let at = s.iter().position(|x| x.abs() > 0.05).expect("the tone was recorded") as f64 / 48000.0;
        let should = heard.duration_since(first).as_secs_f64();
        eprintln!("TAP heard at {should:.3}, recorded at {at:.3}: {:+.0} ms ({})", (at - should) * 1000.0, m.said());
        assert!((at - should).abs() < 0.06, "{at} instead of {should}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The screen, the microphone and what the Mac plays, all at once
    /// (CAMTUX_REC_TEST: needs the permissions, and a virtual sound card that
    /// feeds what is played back in as a microphone).
    #[test]
    fn everything_is_recorded_in_step() {
        if std::env::var_os("CAMTUX_REC_TEST").is_none() {
            return;
        }
        let _one = crate::player::LOUD.lock().unwrap_or_else(|e| e.into_inner());
        // (an area with the menu bar in it: the desktop itself can be black)
        let dir = std::env::temp_dir().join(format!("camtux-rec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 0.2 s of a tone after 0.3 s
        let beep = dir.join("beep.wav");
        assert!(crate::media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "aevalsrc='if(between(t,0.3,0.5),0.5*sin(2*PI*880*t),0)':s=48000:d=0.8"]).arg(&beep).status().unwrap().success());
        let s = RecordSettings { mic: Some("default".into()), system_audio: true, countdown: 0, fps: 30, region: Region::Area(100, 0, 640, 360), out_root: dir.clone(), ..Default::default() };
        let t0 = Instant::now();
        let mut r = start(&s).expect("start");
        eprintln!("REC started in {:.2} s, warnings {:?}", t0.elapsed().as_secs_f64(), r.warnings);
        for wait in [1.0, 1.7] {
            std::thread::sleep(Duration::from_secs_f64(wait));
            let _ = crate::proc::command("afplay").arg(&beep).status();
        }
        std::thread::sleep(Duration::from_millis(500));
        let news = r.watch();
        assert!(news.troubles.is_empty() && !news.over, "{:?}", news.troubles);
        let f = r.stop();
        eprintln!("REC {:?} {:?}", f.takes, f.troubles);
        let screen = crate::media::probe(&f.file(Source::Screen).expect("the screen"), 1).unwrap();
        eprintln!("REC screen {}x{} {:.2} s", screen.width, screen.height, screen.duration);
        assert_eq!((screen.width, screen.height), (640, 360));
        assert!(screen.duration > 4.0);
        let (_, _, px) = crate::media::grab_frame(&f.file(Source::Screen).unwrap(), 1.0, 640, 360).unwrap();
        let (lo, hi) = px.as_chunks::<4>().0.iter().fold((255, 0), |(l, h), p| (p[1].min(l), p[1].max(h)));
        eprintln!("REC brightness {lo}..{hi}");
        assert!(hi > 20, "the picture is black: no permission?");
        let log = crate::media::load_cursor_log(&screen.cursor_log.clone().expect("a pointer log"));
        eprintln!("REC pointer: {} samples, first {:?}", log.samples.len(), log.samples.first().map(|s| (s.0, s.1, s.2)));
        assert!(!log.samples.is_empty());
        // both sounds have both beeps, at the same moments
        let mut heard = vec![];
        for src in [Source::System, Source::Microphone] {
            let Some(t) = f.takes.iter().find(|t| t.source == src) else {
                eprintln!("REC no {}", src.label());
                continue;
            };
            let m = crate::media::probe(&t.file, 1).unwrap();
            let o = crate::media::ffmpeg().arg("-i").arg(&t.file).args(["-ac", "1", "-ar", "48000", "-f", "f32le", "-"]).output().unwrap();
            let (mut on, mut quiet) = (vec![], 48000);
            for (i, b) in o.stdout.as_chunks::<4>().0.iter().enumerate() {
                quiet += 1;
                if f32::from_le_bytes(*b).abs() > 0.05 {
                    if quiet > 4800 {
                        on.push(t.offset + i as f64 / 48000.0);
                    }
                    quiet = 0;
                }
            }
            eprintln!("REC {} {:.2} s, starts {:.3}, beeps at {on:.3?}", src.label(), m.duration, t.offset);
            heard.push(on);
        }
        assert_eq!(heard.len(), 2, "a sound is missing");
        assert!(heard.iter().all(|h| h.len() == 2), "{heard:?}");
        assert!(heard[0].iter().zip(&heard[1]).all(|(a, b)| (a - b).abs() < 0.08), "{heard:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parts_of_a_screen_are_in_its_own_pixels() {
        let s = |area, primary| Screen { name: String::new(), area, primary };
        // a Retina display and a plain one to its left
        let all = [s((0, 0, 1512, 982), true), s((-1920, 0, 1920, 1080), false)];
        let k = |n: usize| if n == 0 { 2.0 } else { 1.0 };
        assert_eq!(what(&all, Region::Screen(0), k), Some((0, [0, 0, 3024, 1964])));
        assert_eq!(what(&all, Region::Screen(7), k), Some((0, [0, 0, 3024, 1964])));
        assert_eq!(what(&all, Region::All, k), Some((0, [0, 0, 3024, 1964])));
        assert_eq!(what(&all, Region::Area(100, 50, 301, 200), k), Some((0, [200, 100, 602, 400])));
        assert_eq!(what(&all, Region::Area(-500, 10, 300, 201), k), Some((1, [1420, 10, 300, 200])));
        assert_eq!(what(&all, Region::Area(1400, 900, 800, 800), k), Some((0, [2800, 1800, 224, 164])));
        assert_eq!(what(&[], Region::All, k), None);
    }
}
