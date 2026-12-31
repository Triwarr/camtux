//! The sound recorder: a second copy of CamTux (`camtux --capture-audio …`)
//! that writes what a microphone or an output plays to a WAV file. Windows
//! hears it through WASAPI (record_win.rs), Linux through `parec`, which
//! PulseAudio and PipeWire both understand.
use anyhow::Result;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

/// Becomes true with "q" on stdin, or when the recorder closes our input.
pub fn until_quit() -> Arc<AtomicBool> {
    let stop = Arc::new(AtomicBool::new(false));
    let s = stop.clone();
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
        s.store(true, Ordering::SeqCst);
    });
    stop
}

/// How much earlier than it looks the first sound was heard, in microseconds:
/// the time it spent inside the system before it got here.
pub static EARLIER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Write what arrives until `stop`: progress lines for the recorder's
/// first-sample clock, a header kept current, and silence where nothing came
/// for `fill` (an output that plays nothing may deliver nothing), so that the
/// file keeps real time. An empty buffer says that sound was missed there.
pub fn record_loop(rx: &Receiver<Vec<i16>>, stop: &AtomicBool, wav: &mut WavWriter, fill: Option<Duration>, progress: &mut impl Write) -> Result<()> {
    let mut t0 = Instant::now();
    let mut last_data = Instant::now();
    let mut last_report = Instant::now();
    let mut last_header = Instant::now();
    let mut missed = false;
    // has anything real arrived? (A microphone can take seconds to wake up.)
    let (mut heard, mut said) = (false, false);
    let rate = wav.rate.max(1) as u64;
    let ch = wav.channels.max(1) as u64;
    while !stop.load(Ordering::SeqCst) {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(buf) if buf.is_empty() => missed = true,
            Ok(buf) => {
                if !std::mem::replace(&mut heard, true) && said {
                    let _ = writeln!(progress, "heard=1");
                }
                let mut bufs = vec![buf];
                let late = missed || fill.is_some_and(|f| last_data.elapsed() > f / 2);
                if late {
                    // (all that is there already: it was heard before now)
                    bufs.extend(rx.try_iter().filter(|b| !b.is_empty()));
                }
                let len = bufs.iter().map(|b| b.len() as u64).sum::<u64>() / wav.from.max(1) as u64;
                if wav.samples == 0 {
                    t0 = Instant::now().checked_sub(Duration::from_secs_f64(len as f64 / rate as f64)).unwrap_or(t0);
                } else if late {
                    // sound after a silence belongs where the clock is now,
                    // not where the last sound ended
                    let due = (t0.elapsed().as_secs_f64() * rate as f64) as u64;
                    let have = wav.samples / ch + len;
                    if due > have + rate / 100 {
                        wav.write_silence((due - have) * ch)?;
                    }
                }
                missed = false;
                for b in bufs {
                    let new = wav.stereo(b);
                    wav.write(&new)?;
                }
                last_data = Instant::now();
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if fill.is_some_and(|f| last_data.elapsed() > f) {
            let expected = (t0.elapsed().as_secs_f64() * rate as f64) as u64;
            let have = wav.samples / ch;
            if expected > have + rate / 10 {
                // (so that nobody takes this silence for its beginning)
                if !heard && !std::mem::replace(&mut said, true) {
                    let _ = writeln!(progress, "asleep=1");
                }
                wav.write_silence((expected - have) * ch)?;
            }
        }
        let frames = wav.samples / ch;
        if frames > 0 && last_report.elapsed() >= Duration::from_millis(if wav.file.is_none() { 40 } else { 100 }) {
            last_report = Instant::now();
            if wav.file.is_none() {
                let _ = writeln!(progress, "level={:.5}", std::mem::take(&mut wav.loudest) as f32 / 32768.0);
            }
            let _ = writeln!(progress, "out_time_us={}", frames * 1_000_000 / rate + EARLIER.load(Ordering::SeqCst));
        }
        if last_header.elapsed() >= Duration::from_secs(1) {
            last_header = Instant::now();
            wav.update_header()?;
        }
    }
    // (the silence at the end counts as well, also when this thread hardly
    // got a turn lately)
    if fill.is_some() {
        let expected = (t0.elapsed().as_secs_f64() * rate as f64) as u64;
        let have = wav.samples / ch;
        if expected > have + rate / 10 {
            wav.write_silence((expected - have) * ch)?;
        }
    }
    Ok(())
}

/// Instead of a file: nothing is kept, only how loud it is is told.
pub const NOWHERE: &str = "-";

/// A 16-bit PCM WAV file written as it grows.
pub struct WavWriter {
    /// (None: somebody only wants to know how loud it is, see [`NOWHERE`])
    file: Option<std::io::BufWriter<std::fs::File>>,
    /// The loudest since that was last told.
    loudest: u16,
    /// Samples written (all channels).
    pub samples: u64,
    rate: u32,
    channels: u16,
    /// Channels of what comes in, and whether that is a microphone array
    /// (every channel hears the same) or surround sound.
    pub from: u16,
    pub array: bool,
}

impl WavWriter {
    /// More than two channels as two.
    pub fn stereo(&self, buf: Vec<i16>) -> Vec<i16> {
        let n = self.from as usize;
        if n <= 2 {
            return buf;
        }
        buf.chunks_exact(n)
            .flat_map(|c| {
                let v = |i: usize| c.get(i).map(|s| *s as f32).unwrap_or(0.0);
                let (l, r) = if self.array {
                    let m = c.iter().map(|s| *s as f32).sum::<f32>() / n as f32;
                    (m, m)
                } else {
                    // left, right, centre, (bass), back, side
                    let centre = if n >= 5 { 0.7 * v(2) } else { 0.0 };
                    let (bl, br) = if n >= 6 { (v(4) + v(6), v(5) + v(7)) } else { (v(n - 2), v(n - 1)) };
                    ((v(0) + centre + 0.6 * bl) * 0.75, (v(1) + centre + 0.6 * br) * 0.75)
                };
                [l.clamp(-32768.0, 32767.0) as i16, r.clamp(-32768.0, 32767.0) as i16]
            })
            .collect()
    }

    pub fn create(path: &Path, rate: u32, channels: u16) -> Result<Self> {
        let channels = channels.max(1);
        let mut w = WavWriter { file: None, loudest: 0, samples: 0, rate, channels, from: channels, array: false };
        if path == Path::new(NOWHERE) {
            return Ok(w);
        }
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
        }
        let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);
        f.write_all(&wav_header(rate, channels, 0))?;
        w.file = Some(f);
        Ok(w)
    }

    pub fn write(&mut self, s: &[i16]) -> Result<()> {
        self.samples += s.len() as u64;
        let Some(file) = &mut self.file else {
            self.loudest = s.iter().map(|v| v.unsigned_abs()).fold(self.loudest, u16::max);
            return Ok(());
        };
        let mut bytes = Vec::with_capacity(s.len() * 2);
        for v in s {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        file.write_all(&bytes)?;
        Ok(())
    }

    fn write_silence(&mut self, n: u64) -> Result<()> {
        self.samples += n;
        let Some(file) = &mut self.file else { return Ok(()) };
        let zeros = vec![0u8; (n as usize).min(1 << 22) * 2];
        let mut left = n;
        while left > 0 {
            let k = left.min(zeros.len() as u64 / 2);
            file.write_all(&zeros[..k as usize * 2])?;
            left -= k;
        }
        Ok(())
    }

    pub fn update_header(&mut self) -> Result<()> {
        use std::io::Seek;
        let Some(file) = &mut self.file else { return Ok(()) };
        file.flush()?;
        let data = (self.samples * 2).min(u32::MAX as u64 - 36) as u32;
        let f = file.get_mut();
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

// ------------------------------------------------------------ PulseAudio, PipeWire

#[cfg(target_os = "linux")]
pub use linux::*;

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use crate::record::pactl;
    use anyhow::Context;
    use std::io::{BufRead, Read};
    use std::process::{Child, Stdio};
    use std::sync::OnceLock;
    use std::sync::atomic::AtomicU32;
    use std::sync::mpsc::{Sender, channel};

    /// Is `parec` there? (It comes with PulseAudio's programs.)
    pub fn have_parec() -> bool {
        static HAVE: OnceLock<bool> = OnceLock::new();
        *HAVE.get_or_init(|| crate::export::which("parec"))
    }

    /// The source to listen to right now. An error when it isn't there.
    pub fn source_now(kind: &str, device: &str) -> Result<String> {
        let ask = |what: &str| pactl(&[what]).ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|s| !s.is_empty() && !s.starts_with('@'));
        let default = device == "default";
        let name = match (kind == "system", default) {
            (true, true) => ask("get-default-sink").map(|s| format!("{s}.monitor")).unwrap_or_else(|| "@DEFAULT_MONITOR@".into()),
            (true, false) => format!("{device}.monitor"),
            (false, true) => ask("get-default-source").unwrap_or_else(|| "@DEFAULT_SOURCE@".into()),
            (false, false) => device.to_string(),
        };
        if name.starts_with('@') {
            return Ok(name);
        }
        // (without a microphone the server offers what the speakers play)
        anyhow::ensure!(kind == "system" || !default || !name.ends_with(".monitor"), "no microphone is connected");
        let all = sources();
        anyhow::ensure!(all.is_empty() || all.contains(&name), "it isn't connected");
        Ok(name)
    }

    /// The names of all sources there are.
    fn sources() -> Vec<String> {
        let o = pactl(&["list", "short", "sources"]).ok().filter(|o| o.status.success());
        o.map(|o| String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| l.split('\t').nth(1)).map(str::to_string).collect()).unwrap_or_default()
    }

    /// The server may move a recorder along when another default is chosen,
    /// also one that listens to a certain device: back where it belongs.
    fn keep_at(source: &str, pid: u32) {
        let ask = |a: &[&str]| pactl(a).ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
        let id = ask(&["list", "short", "sources"]).lines().find_map(|l| l.split('\t').nth(1).filter(|n| *n == source).and(l.split('\t').next()).map(str::to_string));
        let all = ask(&["list", "source-outputs"]);
        let ours = all.split("Source Output #").find(|b| b.contains(&format!("application.process.id = \"{pid}\"")));
        let (Some(id), Some(ours)) = (id, ours) else { return };
        let now = ours.lines().find_map(|l| l.trim().strip_prefix("Source: "));
        if let (Some(n), Some(at)) = (ours.lines().next(), now)
            && at.trim() != id
        {
            let _ = pactl(&["move-source-output", n.trim(), source]);
        }
    }

    /// Listen to `source`; what comes goes to `tx`. As soon as listener
    /// `turn` hears something, those before it are not listened to any more.
    fn listen(source: &str, tx: &Sender<Vec<i16>>, now: &Arc<AtomicU32>, turn: u32) -> Result<Child> {
        let mut c = crate::proc::command("parec");
        c.args(["-d", source, "--format=s16le", "--rate=48000", "--channels=2", "--latency-msec=40", "--client-name=CamTux", "--stream-name=Recording"]);
        // (what it says itself means little to people)
        c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = crate::system::spawn_tied(c).context("could not start parec")?;
        let mut out = child.stdout.take().context("parec has no output")?;
        let (tx, now) = (tx.clone(), now.clone());
        std::thread::spawn(move || {
            let (mut buf, mut have) = ([0u8; 16384], 0);
            loop {
                match out.read(&mut buf[have..]) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => have += n,
                }
                let was = now.fetch_max(turn, Ordering::SeqCst);
                if was > turn {
                    break;
                }
                if was < turn && tx.send(vec![]).is_err() {
                    break;
                }
                // (whole frames)
                let whole = have / 4 * 4;
                if whole > 0 && tx.send(buf[..whole].as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect()).is_err() {
                    break;
                }
                buf.copy_within(whole..have, 0);
                have -= whole;
            }
        });
        Ok(child)
    }

    /// Says so whenever sources come and go, or another default is chosen.
    fn changes() -> (Option<Child>, Receiver<()>) {
        let (tx, rx) = channel();
        let mut c = crate::proc::command("pactl");
        c.arg("subscribe").env("LC_ALL", "C").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        let mut child = crate::system::spawn_tied(c).ok();
        if let Some(out) = child.as_mut().and_then(|c| c.stdout.take()) {
            std::thread::spawn(move || {
                for l in std::io::BufReader::new(out).lines().map_while(|l| l.ok()) {
                    let come_or_gone = l.contains(" on source #") && !l.contains("'change'");
                    if (come_or_gone || l.contains(" on server")) && tx.send(()).is_err() {
                        break;
                    }
                }
            });
        }
        (child, rx)
    }

    /// Record until told to stop. PulseAudio moves a recorder to another
    /// source when its own goes away: that must not end up in the file. The
    /// default one is followed when another is chosen; a certain one that
    /// goes away ends the recorder, and CamTux tries again.
    pub fn capture(kind: &str, device: &str, out: &Path) -> Result<()> {
        // (it ends when its input does, not with Ctrl+C in a terminal)
        // SAFETY: a plain signal setting.
        unsafe { libc::signal(libc::SIGINT, libc::SIG_IGN) };
        let stop = until_quit();
        record(kind, device, out, &stop, &mut std::io::stderr())
    }

    pub fn record(kind: &str, device: &str, out: &Path, stop: &Arc<AtomicBool>, progress: &mut impl Write) -> Result<()> {
        let mut source = source_now(kind, device)?;
        let mut wav = WavWriter::create(out, 48000, 2)?;
        let (tx, rx) = channel();
        let (mut subscribed, news) = changes();
        let now = Arc::new(AtomicU32::new(0));
        let mut turn = 0;
        let mut child = listen(&source, &tx, &now, turn)?;
        let over = Arc::new(AtomicBool::new(false));
        let (kind, device, done) = (kind.to_string(), device.to_string(), over.clone());
        let keeper = std::thread::spawn(move || {
            let mut looked = Instant::now();
            // when to see whether we were moved
            let mut moved: Vec<Instant> = vec![];
            // the one before, until the new one hears something
            let mut leaving: Option<(Child, Instant)> = None;
            let why = loop {
                if let Some((c, since)) = &mut leaving
                    && (now.load(Ordering::SeqCst) >= turn || since.elapsed() > Duration::from_secs(3))
                {
                    let _ = c.kill();
                    let _ = c.wait();
                    leaving = None;
                }
                if done.load(Ordering::SeqCst) {
                    break None;
                }
                let changed = match news.recv_timeout(Duration::from_millis(50)) {
                    Ok(()) => {
                        while news.try_recv().is_ok() {}
                        true
                    }
                    Err(RecvTimeoutError::Timeout) => false,
                    Err(RecvTimeoutError::Disconnected) => {
                        std::thread::sleep(Duration::from_millis(50));
                        false
                    }
                };
                if changed {
                    moved = [50, 300, 1000].iter().map(|ms| Instant::now() + Duration::from_millis(*ms)).collect();
                } else if moved.first().is_some_and(|t| *t <= Instant::now()) {
                    moved.remove(0);
                    if !source.starts_with('@') {
                        keep_at(&source, child.id());
                    }
                }
                let ended = child.try_wait().is_ok_and(|s| s.is_some());
                if ended {
                    // (its device went, or the sound server itself)
                    std::thread::sleep(Duration::from_millis(100));
                }
                if !(changed || ended || looked.elapsed() > Duration::from_secs(5)) {
                    continue;
                }
                looked = Instant::now();
                match source_now(&kind, &device) {
                    Ok(s) if s != source && !s.starts_with('@') => {
                        // (when its device has gone, it already hears
                        // something else)
                        let gone = !sources().contains(&source);
                        if gone {
                            let _ = child.kill();
                            let _ = child.wait();
                        }
                        source = s;
                        turn += 1;
                        match listen(&source, &tx, &now, turn) {
                            Ok(c) => {
                                let mut before = std::mem::replace(&mut child, c);
                                if gone {
                                    let _ = before.wait();
                                } else {
                                    leaving = Some((before, Instant::now()));
                                }
                            }
                            Err(e) => break Some(e),
                        }
                        if kind == "mic" {
                            let name = crate::record::list_mics().into_iter().find(|m| m.0 == source).map(|m| m.1).unwrap_or_else(|| source.clone());
                            eprintln!("switched={name}");
                        }
                    }
                    Ok(_) if ended => break Some(anyhow::anyhow!("the computer's sound system stopped or was started again")),
                    Ok(_) => {}
                    Err(e) => break Some(e),
                }
            };
            for c in std::iter::once(&mut child).chain(leaving.as_mut().map(|l| &mut l.0)) {
                let _ = c.kill();
                let _ = c.wait();
            }
            why
        });
        let written = record_loop(&rx, stop, &mut wav, Some(Duration::from_secs(1)), progress);
        over.store(true, Ordering::SeqCst);
        let why = keeper.join().ok().flatten();
        if let Some(c) = &mut subscribed {
            let _ = c.kill();
            let _ = c.wait();
        }
        for b in rx.try_iter() {
            wav.write(&b)?;
        }
        wav.update_header()?;
        written?;
        why.map_or(Ok(()), Err)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A microphone that takes long to wake up: the silence before it isn't
    /// taken for its beginning, and what it hears is at its place.
    #[test]
    fn a_sleepy_microphone_says_so() {
        let f = std::env::temp_dir().join(format!("camtux-sleepy-{}.wav", std::process::id()));
        let mut wav = WavWriter::create(&f, 8000, 1).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let stop = AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(700));
                for _ in 0..5 {
                    tx.send(vec![5000i16; 800]).unwrap();
                    std::thread::sleep(Duration::from_millis(100));
                }
                stop.store(true, Ordering::SeqCst);
            });
            let mut said = vec![];
            record_loop(&rx, &stop, &mut wav, Some(Duration::from_millis(200)), &mut said).unwrap();
            let said = String::from_utf8(said).unwrap();
            let (asleep, first, heard) = (said.find("asleep=1"), said.find("out_time_us"), said.find("heard=1"));
            assert!(asleep.is_some() && asleep < first && first < heard, "{said}");
        });
        let _ = std::fs::remove_file(&f);
    }

    /// Only listened to: it says how loud it is, and writes no file.
    #[test]
    fn the_loudest_is_told() {
        let mut wav = WavWriter::create(Path::new(NOWHERE), 8000, 1).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // (a busy computer may put two of them together, but not five)
            for v in [0i16, -16384, i16::MIN].into_iter().flat_map(|v| [v; 5]) {
                let _ = tx.send(vec![v; 480]);
                std::thread::sleep(Duration::from_millis(60));
            }
        });
        let mut said = vec![];
        record_loop(&rx, &AtomicBool::new(false), &mut wav, None, &mut said).unwrap();
        wav.update_header().unwrap();
        let said = String::from_utf8(said).unwrap();
        let v: Vec<f32> = said.lines().filter_map(|l| l.strip_prefix("level=")?.parse().ok()).collect();
        assert!(v.contains(&0.0) && v.contains(&0.5) && v.contains(&1.0), "{said}");
        assert!(!Path::new(NOWHERE).exists());
    }

    /// With a sound server of our own: what plays after a silence is found
    /// at its place, also when the output is changed in between, and a
    /// microphone that goes away isn't replaced by something else.
    #[cfg(target_os = "linux")]
    #[test]
    fn sound_is_recorded_where_it_was_heard() {
        use std::process::{Command, Stdio};
        if !crate::export::which("pulseaudio") || !have_parec() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("camtux-pulse-{}", std::process::id()));
        if std::env::var_os("CAMTUX_PULSE_TEST").is_none() {
            // once more, with that server
            std::fs::create_dir_all(&dir).unwrap();
            let sock = dir.join("sock");
            let mut c = Command::new("pulseaudio");
            c.args(["-n", "--daemonize=no", "--exit-idle-time=-1", "--use-pid-file=no", "--disallow-exit", "-L", &format!("module-native-protocol-unix socket={} auth-anonymous=1", sock.display())]);
            for m in ["module-null-sink sink_name=one", "module-null-sink sink_name=two", "module-null-sink sink_name=voice", "module-remap-source master=voice.monitor source_name=mic"] {
                c.args(["-L", m]);
            }
            let mut server = c.env("HOME", &dir).env("XDG_RUNTIME_DIR", &dir).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
            let t0 = Instant::now();
            while !sock.exists() && t0.elapsed().as_secs() < 10 {
                std::thread::sleep(Duration::from_millis(50));
            }
            std::thread::sleep(Duration::from_millis(500));
            let o = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "sound_in::tests::sound_is_recorded_where_it_was_heard", "--nocapture"])
                .env("CAMTUX_PULSE_TEST", &dir)
                .env("PULSE_SERVER", format!("unix:{}", sock.display()))
                .output()
                .unwrap();
            let _ = server.kill();
            let _ = server.wait();
            let _ = std::fs::remove_dir_all(&dir);
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
            return;
        }
        let dir = std::path::PathBuf::from(std::env::var_os("CAMTUX_PULSE_TEST").unwrap());
        let pactl = |a: &[&str]| assert!(crate::record::pactl(a).unwrap().status.success(), "{a:?}");
        pactl(&["set-default-sink", "one"]);
        pactl(&["set-default-source", "mic"]);
        // 0.2 s of a tone
        let tone: Vec<u8> = (0..9600).flat_map(|i| (((i as f32 * 0.13).sin() * 12000.0) as i16).to_le_bytes().repeat(2)).collect();
        std::fs::write(dir.join("tone.raw"), &tone).unwrap();
        let play = |sink: &str| {
            let mut c = Command::new("pacat");
            c.args(["-d", sink, "--format=s16le", "--rate=48000", "--channels=2", "--latency-msec=20"]).arg(dir.join("tone.raw"));
            assert!(c.status().unwrap().success());
        };
        // the bar in the recording window: silence, then a voice
        {
            let ear = crate::record::Ear::listen("mic").unwrap();
            let hear = |ear: &crate::record::Ear| {
                std::thread::sleep(Duration::from_millis(600));
                ear.level()
            };
            std::thread::sleep(Duration::from_millis(1200));
            ear.level();
            assert!(hear(&ear).is_some_and(|l| l < 0.001));
            play("voice");
            assert!(hear(&ear).is_some_and(|l| (0.3..0.45).contains(&l)));
        }
        // where the sound begins after a silence, in seconds
        // the other way round: what CamTux plays is heard on time
        {
            let wav = dir.join("beep.wav");
            let mut w = WavWriter::create(&wav, 48000, 2).unwrap();
            w.write_silence(96_000).unwrap();
            w.write(&tone.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect::<Vec<_>>()).unwrap();
            w.write_silence(96_000).unwrap();
            w.update_header().unwrap();
            drop(w);
            let mut p = crate::model::Project::default();
            p.media.push(crate::media::probe(&wav, 1).unwrap());
            let c = p.make_clip(crate::model::ClipContent::Media { media_id: 1 }, 0.0, 2.2);
            p.tracks[0].clips.push(c);
            let mut a = crate::export::AudioPreview::with_player(crate::player::Player::new());
            let mut ear = Command::new("parec").args(["-d", "one.monitor", "--format=s16le", "--rate=48000", "--channels=2", "--latency-msec=10"]).stdout(Stdio::piped()).spawn().unwrap();
            let mut out = ear.stdout.take().unwrap();
            let heard: Arc<std::sync::Mutex<Vec<Instant>>> = Default::default();
            let h = heard.clone();
            std::thread::spawn(move || {
                let mut b = [0u8; 384];
                while std::io::Read::read_exact(&mut out, &mut b).is_ok() {
                    if b.as_chunks::<2>().0.iter().any(|x| i16::from_le_bytes(*x).abs() > 3000) {
                        h.lock().unwrap().push(Instant::now());
                    }
                }
            });
            for turn in 0..4 {
                heard.lock().unwrap().clear();
                let gate = crate::player::Gate::new(1);
                a.start(&p, 0.0, &gate);
                std::thread::sleep(Duration::from_millis(2300));
                let off = heard.lock().unwrap().first().map(|h| h.duration_since(gate.start().unwrap()).as_secs_f64() - 1.0);
                eprintln!("a beep at 1.000 is heard {off:?} s late");
                a.stop();
                // (the first time a make-believe output has to wake up)
                assert!(turn == 0 || off.is_some_and(|o| o.abs() < 0.045), "{off:?}");
            }
            let _ = ear.kill();
            let _ = ear.wait();
        }
        // a certain output stays the one, whatever the default is
        let named = {
            let s = crate::record::RecordSettings { record_screen: false, mic: None, system_audio: true, system_device: Some("one".into()), countdown: 0, out_root: dir.join("named"), ..Default::default() };
            let r = crate::record::start(&s).unwrap();
            std::thread::sleep(Duration::from_millis(500));
            pactl(&["set-default-sink", "two"]);
            std::thread::sleep(Duration::from_millis(1500));
            play("two");
            pactl(&["set-default-sink", "one"]);
            r.stop()
        };
        let find = |v: &[i16]| {
            let (mut on, mut quiet) = (vec![], 48000);
            for (i, s) in v.iter().enumerate() {
                quiet += 1;
                if s.abs() > 3000 {
                    if quiet > 4800 {
                        on.push(i as f64 / 48000.0);
                    }
                    quiet = 0;
                }
            }
            on
        };
        let onsets = |f: &Path| {
            let b = std::fs::read(f).unwrap();
            let v: Vec<i16> = b[44..].as_chunks::<4>().0.iter().map(|x| i16::from_le_bytes([x[0], x[1]])).collect();
            (find(&v), v.len() as f64 / 48000.0)
        };
        let (on, _) = onsets(&named.file(crate::record::Source::System).unwrap());
        assert!(on.is_empty(), "it heard another output: {on:?}");
        // someone who listens and looks at the clock: how long pacat takes to
        // begin isn't known
        let t0 = Instant::now();
        let at: Arc<std::sync::Mutex<Vec<f64>>> = Default::default();
        let ears: Vec<_> = ["one.monitor", "two.monitor"]
            .iter()
            .map(|m| {
                let mut c = Command::new("parec").args(["-d", m, "--format=s16le", "--rate=48000", "--channels=2", "--latency-msec=10"]).stdout(Stdio::piped()).spawn().unwrap();
                let (mut out, at) = (c.stdout.take().unwrap(), at.clone());
                std::thread::spawn(move || {
                    use std::io::Read;
                    let (mut b, mut last) = ([0u8; 1920], -1.0);
                    while out.read_exact(&mut b).is_ok() {
                        let now = t0.elapsed().as_secs_f64();
                        if b.as_chunks::<2>().0.iter().any(|x| i16::from_le_bytes(*x).abs() > 3000) {
                            let mut at = at.lock().unwrap();
                            // (a server may let both hear the same)
                            if now - last > 0.1 && at.last().is_none_or(|t| now - t > 0.1) {
                                at.push(now);
                            }
                            last = now;
                        }
                    }
                });
                c
            })
            .collect();
        let s = crate::record::RecordSettings { record_screen: false, mic: Some("default".into()), system_audio: true, countdown: 0, out_root: dir.join("rec"), ..Default::default() };
        let mut r = crate::record::start(&s).unwrap();
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        std::thread::sleep(Duration::from_millis(1500));
        play("one");
        // headphones are put in
        pactl(&["set-default-sink", "two"]);
        std::thread::sleep(Duration::from_millis(1200));
        play("two");
        // and pulled out again
        crate::record::pactl(&["unload-module", "module-remap-source"]).unwrap();
        std::thread::sleep(Duration::from_millis(700));
        play("two");
        std::thread::sleep(Duration::from_millis(500));
        let news = r.watch();
        assert!(news.troubles.iter().any(|t| t.contains("Microphone")), "{:?}", news.troubles);
        assert!(!news.troubles.iter().any(|t| t.contains("System")), "{:?}", news.troubles);
        let f = r.stop();
        let (on, len) = onsets(&f.file(crate::record::Source::System).unwrap());
        assert_eq!(on.len(), 3, "{on:?}");
        for mut e in ears {
            let _ = e.kill();
            let _ = e.wait();
        }
        let at = at.lock().unwrap().clone();
        for (a, b) in at.windows(2).zip(on.windows(2)) {
            assert!(((a[1] - a[0]) - (b[1] - b[0])).abs() < 0.05, "played {at:?} heard {on:?}");
        }
        eprintln!("played {at:.3?} heard {on:.3?} of {len:.3}, takes {:?}", f.takes);
        let (on, len) = onsets(&f.file(crate::record::Source::Microphone).unwrap());
        let len = len + f.takes.iter().find(|t| t.source == crate::record::Source::Microphone).unwrap().offset;
        assert!(on.is_empty() && (len - at[1] - 0.2).abs() < 0.3, "the microphone has {on:?} in {len}");
    }

    /// The capture loop: real audio is written as it comes, a silent
    /// loopback is filled so the file keeps real time, progress is reported
    /// for the start-time alignment, and the file is a valid WAV.
    #[test]
    fn capture_loop_keeps_real_time() {
        let p = std::env::temp_dir().join(format!("camtux-loop-{}.wav", std::process::id()));
        let mut wav = WavWriter::create(&p, 48000, 2).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let s2 = stop.clone();
        let began = Instant::now();
        std::thread::spawn(move || {
            // 0.25 s of sound, then nothing (nothing playing) for 1 s
            for _ in 0..5 {
                tx.send(vec![1000i16; 4800]).unwrap();
                std::thread::sleep(Duration::from_millis(50));
            }
            std::thread::sleep(Duration::from_millis(1000));
            s2.store(true, Ordering::SeqCst);
            drop(tx);
        });
        let mut progress = Vec::new();
        record_loop(&rx, &stop, &mut wav, Some(Duration::from_millis(150)), &mut progress).unwrap();
        // (a busy test machine takes longer over the sleeps)
        let real = began.elapsed().as_secs_f64();
        wav.update_header().unwrap();
        drop(wav);
        let secs = (std::fs::metadata(&p).unwrap().len() - 44) as f64 / (48000.0 * 4.0);
        assert!((secs - real).abs() < 0.2, "{secs} s for {real} s of real time");
        let text = String::from_utf8(progress).unwrap();
        assert!(text.lines().any(|l| l.starts_with("out_time_us=")), "{text}");
        let m = crate::media::probe(&p, 1).unwrap();
        assert!((m.duration - secs).abs() < 0.05, "{} vs {secs}", m.duration);
        // a busy computer: the sound comes late, but all of it. With the
        // patience that Windows gets there is no silence in the middle
        {
            let p = p.with_extension("late.wav");
            let mut wav = WavWriter::create(&p, 48000, 2).unwrap();
            let (tx, rx) = std::sync::mpsc::channel();
            let stop = std::sync::Arc::new(AtomicBool::new(false));
            let s2 = stop.clone();
            std::thread::spawn(move || {
                let began = Instant::now();
                let mut sent = 0;
                for pause in [0, 450, 30, 620, 10] {
                    std::thread::sleep(Duration::from_millis(pause));
                    // everything that was heard until now, 10 ms at a time
                    while sent as f64 * 0.01 <= began.elapsed().as_secs_f64() {
                        tx.send(vec![1000i16; 960]).unwrap();
                        sent += 1;
                    }
                }
                s2.store(true, Ordering::SeqCst);
            });
            record_loop(&rx, &stop, &mut wav, Some(Duration::from_millis(1500)), &mut Vec::new()).unwrap();
            for b in rx.try_iter() {
                wav.write(&b).unwrap();
            }
            wav.update_header().unwrap();
            let b = std::fs::read(&p).unwrap();
            let silent = b[44..].as_chunks::<2>().0.iter().filter(|x| i16::from_le_bytes(**x) == 0).count();
            assert!(b.len() > 48000 * 4 && silent < 48000 * 2 / 50, "{silent} samples of silence in {}", b.len());
            let _ = std::fs::remove_file(&p);
        }
        // a microphone isn't filled: only what arrived
        let p2 = p.with_extension("mic.wav");
        let mut wav = WavWriter::create(&p2, 48000, 2).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(vec![5i16; 9600]).unwrap();
        drop(tx);
        record_loop(&rx, &AtomicBool::new(false), &mut wav, None, &mut Vec::new()).unwrap();
        wav.update_header().unwrap();
        assert_eq!(std::fs::metadata(&p2).unwrap().len(), 44 + 9600 * 2);
        let _ = std::fs::remove_file(&p);
        let _ = std::fs::remove_file(&p2);
    }

    #[test]
    fn wav_header_is_valid() {
        let h = wav_header(48000, 2, 400);
        assert_eq!(h.len(), 44);
        assert_eq!(&h[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes([h[4], h[5], h[6], h[7]]), 436);
        assert_eq!(u32::from_le_bytes([h[28], h[29], h[30], h[31]]), 192_000);
    }
}
