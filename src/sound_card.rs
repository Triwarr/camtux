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
    let cfg = supported.config();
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
        name, rate: cfg.sample_rate, channels: cfg.channels, broken })
}

fn build<T>(dev: &cpal::Device, cfg: &cpal::StreamConfig, tx: Sender<Vec<i16>>, broken: Arc<std::sync::Mutex<Option<String>>>) -> Result<cpal::Stream>
where
    T: cpal::SizedSample + Send + 'static,
    i16: cpal::FromSample<T>,
{
    // On a Mac that is very busy some sound can be left out; its clock tells.
    #[cfg(target_os = "macos")]
    let (mut next, frame) = (None::<cpal::StreamInstant>, 1.0 / (cfg.channels.max(1) as f64 * cfg.sample_rate.max(1) as f64));
    let stream = dev.build_input_stream::<T, _, _>(
        *cfg,
        move |data: &[T], _info| {
            #[cfg(target_os = "macos")]
            {
                let at = _info.timestamp().capture;
                if next.is_none() && std::env::var_os("CAMTUX_SOUND_TEST").is_some() {
                    // SAFETY: a plain query.
                    let now = unsafe { libc::mach_absolute_time() };
                    let mut tb = libc::mach_timebase_info { numer: 0, denom: 0 };
                    unsafe { libc::mach_timebase_info(&mut tb) };
                    let now = now as f64 * tb.numer as f64 / tb.denom as f64 / 1e6;
                    let ts = _info.timestamp();
                    eprintln!("callback {:.1} ms ago, capture {:.1} ms ago, {} samples", now - ts.callback.as_nanos() as f64 / 1e6, now - ts.capture.as_nanos() as f64 / 1e6, data.len());
                }
                if next.is_some_and(|n| at.saturating_duration_since(n) > Duration::from_millis(15)) {
                    let _ = tx.send(vec![]);
                }
                next = at.checked_add(Duration::from_secs_f64(data.len() as f64 * frame));
            }
            let _ = tx.send(data.iter().map(|&s| s.to_sample::<i16>()).collect());
        },
        move |e| {
            // (some are only remarks: the sound goes on)
            use cpal::ErrorKind as K;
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
    let fill = system.then_some(Duration::from_millis(150));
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
    why.map_or(Ok(()), Err)
}
