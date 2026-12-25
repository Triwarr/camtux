//! Recording sound with cpal: WASAPI on Windows, CoreAudio on the Mac. An
//! output is recorded by listening along with it (loopback; on the Mac a
//! "tap", from macOS 14.6 on).

use crate::sound_in::{WavWriter, record_loop, until_quit};
use anyhow::{Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

/// A device's name (cpal's `Display` can fail, so never `to_string` it).
fn dev_name(d: &cpal::Device) -> Option<String> {
    d.description().ok().map(|x| x.name().to_string()).filter(|n| !n.is_empty())
}

fn names(devs: impl Iterator<Item = cpal::Device>, v: &mut Vec<(String, String)>) {
    for n in devs.filter_map(|d| dev_name(&d)) {
        if !v.iter().any(|x| x.0 == n) {
            v.push((n.clone(), n));
        }
    }
}

/// (name, label) of the microphones.
pub fn list_mics() -> Vec<(String, String)> {
    let mut v = vec![("default".to_string(), "Default microphone".to_string())];
    if let Ok(devs) = cpal::default_host().input_devices() {
        names(devs, &mut v);
    }
    v
}

/// (name, label) of the outputs whose sound can be recorded.
pub fn list_outputs() -> Vec<(String, String)> {
    let mut v = vec![];
    if let Ok(devs) = cpal::default_host().output_devices() {
        names(devs, &mut v);
    }
    v
}

/// The device meant by `device` right now.
fn find(kind: &str, device: &str) -> Result<cpal::Device> {
    let host = cpal::default_host();
    let system = kind == "system";
    let same = |d: &cpal::Device| dev_name(d).as_deref() == Some(device);
    let found = match (system, device == "default") {
        (true, true) => host.default_output_device(),
        (true, false) => host.output_devices()?.find(same),
        (false, true) => host.default_input_device(),
        (false, false) => host.input_devices()?.find(same),
    };
    found.with_context(|| if device != "default" { "it isn't connected" } else if system { "the computer has no sound output" } else { "no microphone is connected" })
}

/// One device being listened to.
struct Ear {
    _stream: cpal::Stream,
    #[cfg(target_os = "macos")]
    _tap: Option<crate::mac::Tap>,
    #[cfg(windows)]
    _quiet: Option<cpal::Stream>,
    name: Option<String>,
    rate: u32,
    channels: u16,
    /// Why nothing comes any more.
    broken: Arc<std::sync::Mutex<Option<String>>>,
}

fn listen(kind: &str, dev: &cpal::Device, tx: Sender<Vec<i16>>) -> Result<Ear> {
    use cpal::SampleFormat as F;
    #[cfg(target_os = "macos")]
    let (name, tap) = (dev_name(dev), if kind == "system" { Some(crate::mac::Tap::on(dev.id()?.id()).map_err(|e| anyhow::anyhow!(e))?) } else { None });
    #[cfg(target_os = "macos")]
    let tapped = match &tap {
        // (it can take a moment to appear)
        Some(t) => Some((0..50).find_map(|i| {
            std::thread::sleep(Duration::from_millis(if i == 0 { 0 } else { 20 }));
            cpal::default_host().input_devices().ok()?.find(|d| dev_name(d).as_deref() == Some(&t.name))
        }).context("this output can't be listened to")?),
        None => None,
    };
    #[cfg(target_os = "macos")]
    let (kind, dev) = tapped.as_ref().map_or((kind, dev), |d| ("mic", d));
    #[cfg(not(target_os = "macos"))]
    let name = dev_name(dev);
    // loopback records an output in its own (mix) format
    let supported = if kind == "system" { dev.default_output_config()? } else { dev.default_input_config()? };
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut cfg = supported.config();
    // (by itself Windows keeps only some 20 ms: a computer that is busy for
    // a moment would lose sound)
    #[cfg(windows)]
    {
        cfg.buffer_size = cpal::BufferSize::Fixed(cfg.sample_rate / 5);
    }
    // An output that plays nothing delivers nothing. With silence playing on
    // it, it always does, and nobody has to guess what was quiet and what was
    // late.
    #[cfg(windows)]
    let quiet = if kind == "system" { hush(dev) } else { None };
    let broken = Arc::new(std::sync::Mutex::new(None));
    let b = broken.clone();
    let stream = match supported.sample_format() {
        F::F32 => build::<f32>(dev, &cfg, tx, b)?,
        F::I16 => build::<i16>(dev, &cfg, tx, b)?,
        F::I32 => build::<i32>(dev, &cfg, tx, b)?,
        F::U16 => build::<u16>(dev, &cfg, tx, b)?,
        F::U8 => build::<u8>(dev, &cfg, tx, b)?,
        F::F64 => build::<f64>(dev, &cfg, tx, b)?,
        f => anyhow::bail!("unsupported sample format {f:?}"),
    };
    stream.play()?;
    Ok(Ear {
        _stream: stream,
        #[cfg(target_os = "macos")]
        _tap: tap,
        #[cfg(windows)]
        _quiet: quiet,
        name, rate: cfg.sample_rate, channels: cfg.channels, broken })
}

/// Plays silence on an output.
#[cfg(windows)]
fn hush(dev: &cpal::Device) -> Option<cpal::Stream> {
    let c = dev.default_output_config().ok()?;
    let s = dev.build_output_stream_raw(c.config(), c.sample_format(), |_, _| {}, |_| {}, None).ok()?;
    s.play().ok()?;
    Some(s)
}

/// How many samples are missing before a buffer that was heard `late` seconds
/// after the one before it ended. `lost`: the system says that it lost some.
/// (Without that a few milliseconds are only its clock, which isn't exact:
/// silence there would be heard as clicks. More than two seconds isn't a
/// hiccup but something else, which the caller finds by the clock.)
#[cfg(any(windows, test))]
fn missing(late: f64, lost: bool, rate: u32, channels: u16) -> usize {
    let least = if lost { 0.002 } else { 0.05 };
    if (least..2.0).contains(&late) { (late * rate as f64).round() as usize * channels.max(1) as usize } else { 0 }
}

fn build<T>(dev: &cpal::Device, cfg: &cpal::StreamConfig, tx: Sender<Vec<i16>>, broken: Arc<std::sync::Mutex<Option<String>>>) -> Result<cpal::Stream>
where
    T: cpal::SizedSample + Send + 'static,
    i16: cpal::FromSample<T>,
{
    // On a Mac that is very busy some sound can be left out; its clock tells.
    #[cfg(target_os = "macos")]
    let (mut next, mut timed, frame) = (None::<cpal::StreamInstant>, crate::sound_in::EARLIER.load(Ordering::SeqCst) > 0, 1.0 / (cfg.channels.max(1) as f64 * cfg.sample_rate.max(1) as f64));
    // Windows says when each buffer was heard: what it lost is known exactly,
    // and what only comes late isn't taken for a silence.
    #[cfg(windows)]
    let (mut next, rate, channels) = (None::<cpal::StreamInstant>, cfg.sample_rate, cfg.channels);
    #[cfg(windows)]
    let (said, lost) = { let l = Arc::new(AtomicBool::new(false)); (l.clone(), l) };
    let stream = dev.build_input_stream::<T, _, _>(
        *cfg,
        move |data: &[T], _info| {
            #[cfg(target_os = "macos")]
            {
                let at = _info.timestamp().capture;
                if next.is_none() && !std::mem::replace(&mut timed, true) {
                    let own = data.len() as f64 * frame;
                    let age = crate::mac::now().saturating_sub(Duration::from_nanos(at.as_nanos() as u64)).as_secs_f64();
                    crate::sound_in::EARLIER.store(((age - own).clamp(0.0, 0.5) * 1e6) as u64, Ordering::SeqCst);
                }
                if next.is_some_and(|n| at.saturating_duration_since(n) > Duration::from_millis(15)) {
                    let _ = tx.send(vec![]);
                }
                next = at.checked_add(Duration::from_secs_f64(data.len() as f64 * frame));
            }
            #[cfg(windows)]
            {
                let at = _info.timestamp().capture;
                let late = next.map_or(0.0, |n| at.saturating_duration_since(n).as_secs_f64());
                let n = missing(late, lost.swap(false, Ordering::Relaxed), rate, channels);
                if n > 0 {
                    LOST.fetch_add((late * 1e3) as u64, Ordering::Relaxed);
                    let _ = tx.send(vec![0; n]);
                } else if late >= 2.0 {
                    let _ = tx.send(vec![]);
                }
                next = at.checked_add(Duration::from_secs_f64(data.len() as f64 / (rate.max(1) as f64 * channels.max(1) as f64)));
            }
            let _ = tx.send(data.iter().map(|&s| s.to_sample::<i16>()).collect());
        },
        move |e| {
            // (some are only remarks: the sound goes on)
            use cpal::ErrorKind as K;
            #[cfg(windows)]
            if matches!(e.kind(), K::Xrun) {
                said.store(true, Ordering::Relaxed);
            }
            if !matches!(e.kind(), K::RealtimeDenied | K::Xrun | K::DeviceChanged)
                && let Ok(mut b) = broken.lock()
            {
                *b = Some("its device is gone".into());
            }
        },
        None,
    )?;
    Ok(stream)
}

/// Milliseconds of sound that the system lost.
#[cfg(windows)]
static LOST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Record until told to stop. The default device is followed when another
/// one is chosen; a certain one that goes away ends the recorder, and CamTux
/// tries again.
pub fn capture(kind: &str, device: &str, out: &Path) -> Result<()> {
    let system = kind == "system";
    let (tx, rx) = channel::<Vec<i16>>();
    let dev = find(kind, device)?;
    let mut ear = listen(kind, &dev, tx.clone())?;
    // (surround sound and microphone arrays come out as stereo)
    let mut wav = WavWriter::create(out, ear.rate, ear.channels.min(2))?;
    wav.from = ear.channels.max(1);
    wav.array = !system;
    let stop = until_quit();
    // (an output that plays nothing may deliver nothing)
    // (On Windows silence is played on it, so what is missing is only late: a
    // busy computer mustn't get silence in the middle of its sound.)
    let fill = system.then_some(Duration::from_millis(if cfg!(windows) { 1500 } else { 150 }));
    let over = Arc::new(AtomicBool::new(false));
    let writer = {
        let over = over.clone();
        std::thread::spawn(move || -> Result<()> {
            let r = record_loop(&rx, &over, &mut wav, fill, &mut std::io::stderr());
            for b in rx.try_iter() {
                let new = wav.stereo(b);
                wav.write(&new)?;
            }
            wav.update_header()?;
            r
        })
    };
    let mut looked = Instant::now();
    let why = loop {
        if stop.load(Ordering::SeqCst) || writer.is_finished() {
            break None;
        }
        std::thread::sleep(Duration::from_millis(20));
        let broke = ear.broken.lock().ok().and_then(|mut b| b.take());
        if broke.is_none() && (device != "default" || looked.elapsed() < Duration::from_secs(1)) {
            continue;
        }
        looked = Instant::now();
        let now = match find(kind, device) {
            Ok(d) => d,
            Err(e) => break Some(e),
        };
        let name = dev_name(&now);
        if broke.is_none() && name == ear.name {
            continue;
        }
        if device != "default" {
            break Some(anyhow::anyhow!(broke.unwrap_or_default()));
        }
        // another one is the default now (or the same one came back)
        match listen(kind, &now, tx.clone()) {
            Ok(e) if (e.rate, e.channels) == (ear.rate, ear.channels) => {
                let _ = tx.send(vec![]);
                ear = e;
                if !system {
                    eprintln!("switched={}", ear.name.as_deref().unwrap_or("another one"));
                }
            }
            // (it doesn't fit into the same file: a new one is begun)
            Ok(_) => break Some(anyhow::anyhow!("another device was chosen")),
            Err(e) => break Some(e),
        }
    };
    drop(ear);
    over.store(true, Ordering::SeqCst);
    let written = writer.join().map_err(|_| anyhow::anyhow!("the sound couldn't be written"))?;
    written?;
    #[cfg(windows)]
    {
        let ms = LOST.load(Ordering::Relaxed);
        if ms > 0 {
            eprintln!("lost={ms}");
        }
    }
    why.map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    /// Only sound that is really gone becomes silence.
    #[test]
    fn lost_sound_is_known_exactly() {
        use super::missing;
        assert_eq!(missing(0.01, true, 48000, 2), 960);
        assert_eq!(missing(0.25, false, 44100, 1), 11025);
        // a clock that isn't exact, sound that comes in time, a long pause
        assert_eq!((missing(0.01, false, 48000, 2), missing(0.0, true, 48000, 2), missing(5.0, true, 48000, 2)), (0, 0, 0));
    }
}
