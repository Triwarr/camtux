//! Pausing a recording.
//!
//! At a pause every recorder finishes its file; going on starts them again in
//! new ones ("screen-2.mp4"), on a clock that stood still in between. When
//! the recording ends, the pieces of each source become one file, so that
//! nothing of it shows on the timeline. Where that isn't possible (no room on
//! the disk, a camera that came back in another size) they stay separate
//! and lie next to each other.

use super::*;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::sync::Mutex;

/// A recording's clock: it stands still in a pause.
pub struct Pace {
    pub t0: Instant,
    /// Since when it is paused, and how long the earlier pauses were.
    state: Mutex<(Option<Instant>, Duration)>,
}

impl Pace {
    pub fn new() -> Arc<Pace> {
        Arc::new(Pace { t0: Instant::now(), state: Mutex::new((None, Duration::ZERO)) })
    }
    fn state(&self) -> (Option<Instant>, Duration) {
        *self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// Seconds, or None in a pause: then nothing is to be noted.
    pub fn now(&self) -> Option<f32> {
        let (since, gone) = self.state();
        since.is_none().then(|| self.t0.elapsed().saturating_sub(gone).as_secs_f32())
    }
    /// How long it stood still, without the pause that is on now.
    pub(super) fn gone(&self) -> Duration {
        self.state().1
    }
    pub(super) fn since(&self) -> Option<Instant> {
        self.state().0
    }
    fn hold(&self) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).0 = Some(Instant::now());
    }
    /// It goes on as if it had been going since `from`.
    fn go_on(&self, from: Instant) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(since) = s.0.take() {
            s.1 += from.saturating_duration_since(since);
        }
    }
}

impl Recording {
    pub fn paused(&self) -> bool {
        self.pace.since().is_some()
    }

    /// How long the recording is, without its pauses.
    pub fn length(&self) -> Duration {
        let end = self.pace.since().unwrap_or_else(Instant::now);
        end.saturating_duration_since(self.began()).saturating_sub(self.pace.gone())
    }

    /// Nothing is recorded or noted from here on. (Returns at once; the
    /// recorders finish their files by themselves.)
    pub fn pause(&mut self) {
        if self.paused() {
            return;
        }
        self.cuts.push(self.length().as_secs_f64());
        self.pace.hold();
        self.say_who_is_back();
        for p in self.procs.iter_mut().filter(|p| !p.over) {
            p.ask_to_stop();
            p.over = true;
            if let (Some(s), Some(make)) = (p.source, p.again.take()) {
                self.waiting.push((s, make));
            }
        }
        self.waiting.extend(self.retries.drain(..).map(|r| (r.source, r.make)));
        self.noted = None;
        self.note_times();
    }

    /// Start everything again. This takes a moment (and on Wayland the
    /// desktop may ask its question again), so not on the window's thread.
    pub fn resume(&mut self) {
        if !self.paused() {
            return;
        }
        self.reap();
        let old = self.procs.len();
        // the sounds first: they need the longest, and nothing of what is
        // said once the picture runs may be missing
        let (sounds, pictures): (Vec<_>, Vec<_>) = std::mem::take(&mut self.waiting).into_iter().partition(|w| w.0.sound());
        for (list, most) in [(sounds, 1200), (pictures, 2500)] {
            for (source, make) in list {
                self.spawn(source, make, 0, false);
            }
            #[cfg(target_os = "linux")]
            if most > 2000 {
                self.wayland_again();
            }
            self.wait_for_first(old, most);
        }
        // the recording goes on where the picture does
        let known = |s: Source| self.procs[old..].iter().filter(move |p| p.source == Some(s)).filter_map(|p| p.first()).next();
        let from = known(Source::Screen).or_else(|| known(Source::Camera)).or_else(|| known(Source::Microphone).max(known(Source::System))).unwrap_or_else(Instant::now);
        self.pace.go_on(from);
        for p in &mut self.procs[old..] {
            p.skipped = self.pace.gone();
            p.part = self.cuts.len();
        }
        self.noted = None;
        self.note_times();
    }

    /// Wait until the recorders from `old` on have something, or have given
    /// up.
    fn wait_for_first(&mut self, old: usize, most_ms: u64) {
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(most_ms) && self.procs[old..].iter_mut().any(|p| p.file.is_some() && p.first().is_none() && !matches!(p.child.try_wait(), Ok(Some(_)))) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The screen on Wayland: the same choice again, if the desktop lets us.
    #[cfg(target_os = "linux")]
    fn wayland_again(&mut self) {
        // (it is given back below; if not, the sharing ends with it)
        let Some(portal) = self.portal.take() else { return };
        let old = self.procs.len();
        let out = self.next_file(Source::Screen);
        let again = portal.again().and_then(|fd| {
            let r = portal.record(&fd, &out);
            self._fd = Some(fd);
            r
        });
        if let Ok(p) = again {
            self.procs.extend(p);
            self.wait_for_first(old, 4000);
            if self.procs[old..].iter().any(|p| p.first().is_some()) {
                self.portal = Some(portal);
                return;
            }
        }
        // (that is over: ask for it anew)
        for mut p in self.procs.drain(old..) {
            let _ = p.child.kill();
            let _ = p.child.wait();
        }
        let _ = std::fs::remove_file(&out);
        let fresh = Portal::open(portal.fps, false).and_then(|(portal, fd)| {
            let p = portal.record(&fd, &out)?;
            (self.portal, self._fd) = (Some(portal), Some(fd));
            Ok(p)
        });
        match fresh {
            Ok(p) => {
                self.procs.extend(p);
                self.wait_for_first(old, 4000);
            }
            Err(e) => {
                self.files.troubles.push(format!("The screen could not go on after the pause at {}: {e:#}", fmt_secs(self.length().as_secs())));
                self.lost_screen = true;
            }
        }
    }

    /// Make one file of the pieces that a pause cut. `parts`: which part of
    /// the recording each take is from.
    pub(super) fn join(&self, takes: Vec<Take>, parts: Vec<usize>) -> Vec<Take> {
        if self.cuts.is_empty() {
            return takes;
        }
        struct Piece {
            take: Take,
            part: usize,
            secs: f64,
            size: (u32, u32),
            /// (another encoder's pictures can't follow without encoding)
            kind: Option<String>,
        }
        let mut rest: Vec<Piece> = vec![];
        for (take, part) in takes.into_iter().zip(parts) {
            // (one that was paused before its first picture)
            let Ok(m) = crate::media::probe(&take.file, 0) else { continue };
            rest.push(Piece { kind: (!take.source.sound()).then(|| kind_of_stream(&take.file)).flatten(), secs: m.duration / take.speed, size: (m.width, m.height), take, part });
        }
        rest.sort_by(|a, b| a.take.source.label().cmp(b.take.source.label()).then(a.take.offset.total_cmp(&b.take.offset)));
        let mut groups: Vec<Vec<Piece>> = vec![];
        for p in rest {
            if let Some(l) = groups.last().and_then(|g| g.last())
                && l.take.source == p.take.source
                && l.part != p.part
                && l.size == p.size
                && l.kind == p.kind
                && p.take.offset - (l.take.offset + l.secs) < 1.0
            {
                groups.last_mut().unwrap().push(p);
            } else {
                groups.push(vec![p]);
            }
        }
        let mut done: Vec<Take> = vec![];
        for g in groups {
            if g.len() > 1 {
                let bytes: u64 = g.iter().filter_map(|p| std::fs::metadata(&p.take.file).ok()).map(|m| m.len()).sum();
                let room = crate::system::free_space(&self.files.dir).is_none_or(|f| f > bytes + ROOM_TO_GO_ON);
                let first = &g[0].take;
                let tmp = first.file.with_file_name(format!("joining.{}", first.source.file().1));
                let last = g.last().unwrap();
                let secs = last.take.offset - first.offset + last.secs;
                let ok = room && {
                    let pieces: Vec<&Take> = g.iter().map(|p| &p.take).collect();
                    if first.source.sound() {
                        // where each piece takes over: at the pause
                        let at: Vec<f64> = g[1..].iter().map(|p| self.cuts.get(p.part - 1).copied().unwrap_or(p.take.offset).max(p.take.offset)).collect();
                        join_sounds(&pieces, &at, &tmp).is_ok()
                    } else {
                        join_pictures(&pieces, &tmp)
                    }
                };
                // (looked at before the pieces go)
                if ok && crate::media::probe(&tmp, 0).is_ok_and(|m| (m.duration - secs).abs() < 0.5) && crate::proc::rename(&tmp, &first.file).is_ok() {
                    for p in &g[1..] {
                        let _ = std::fs::remove_file(&p.take.file);
                    }
                    done.push(Take { speed: if first.source.sound() { 1.0 } else { first.speed }, ..first.clone() });
                    continue;
                }
                let _ = std::fs::remove_file(&tmp);
                crate::log::note("the pieces of a paused recording were left apart");
            }
            done.extend(g.into_iter().map(|p| p.take));
        }
        done.sort_by(|a, b| a.offset.total_cmp(&b.offset));
        done
    }
}

/// Which encoder made a video, and how: the same for all that one makes with
/// the same settings. (Its own data would also hold the frame rate that a busy
/// screen seemed to have.)
pub(super) fn kind_of_stream(f: &Path) -> Option<String> {
    let mut c = crate::media::ffprobe();
    c.args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=codec_name,profile,pix_fmt,time_base:stream_tags=encoder", "-of", "csv=p=0"]).arg(f);
    let s = String::from_utf8_lossy(&crate::system::run(c).ok()?.stdout).trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Videos one after the other, without encoding them again. Each begins at
/// its own moment: what the one before has too much is left out, and where
/// it is a moment short its last picture stays.
fn join_pictures(p: &[&Take], out: &Path) -> bool {
    let mut list = String::from("ffconcat version 1.0\n");
    for (i, t) in p.iter().enumerate() {
        // (absolute, and with ' written the way ffmpeg wants it)
        let f = std::path::absolute(&t.file).unwrap_or_else(|_| t.file.clone()).to_string_lossy().replace('\\', "/").replace('\'', "'\\''");
        list.push_str(&format!("file 'file:{f}'\n"));
        if let Some(n) = p.get(i + 1) {
            let secs = (n.offset - t.offset).max(0.0);
            list.push_str(&format!("outpoint {secs:.6}\nduration {secs:.6}\n"));
        }
    }
    let txt = out.with_extension("txt");
    if std::fs::write(&txt, list).is_err() {
        return false;
    }
    let ok = crate::proc::command("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-f", "concat", "-safe", "0", "-i"])
        .arg(&txt)
        .args(["-map", "0:v:0", "-c", "copy"])
        .arg(out)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    let _ = std::fs::remove_file(&txt);
    ok
}

/// Reads a 16-bit WAV file, one moment after the other.
struct Wav {
    r: BufReader<std::fs::File>,
    rate: u32,
    channels: u16,
    data: u64,
    /// The four moments around where we are; the second is number `at`.
    near: [[f32; 2]; 4],
    at: i64,
    frames: i64,
}

impl Wav {
    fn open(f: &Path) -> Result<Wav> {
        let mut r = BufReader::with_capacity(1 << 18, std::fs::File::open(f)?);
        let len = r.get_ref().metadata()?.len();
        let mut h = [0u8; 12];
        r.read_exact(&mut h)?;
        anyhow::ensure!(&h[..4] == b"RIFF" && &h[8..] == b"WAVE", "not a WAV file");
        let (mut at, mut fmt) = (12u64, None);
        loop {
            let mut c = [0u8; 8];
            r.read_exact(&mut c)?;
            at += 8;
            let n = u32::from_le_bytes([c[4], c[5], c[6], c[7]]) as u64;
            if &c[..4] == b"data" {
                break;
            }
            let mut b = vec![0u8; n.min(1 << 16) as usize];
            r.read_exact(&mut b)?;
            if &c[..4] == b"fmt " && b.len() >= 16 {
                fmt = Some((u16::from_le_bytes([b[2], b[3]]), u32::from_le_bytes([b[4], b[5], b[6], b[7]]), u16::from_le_bytes([b[14], b[15]])));
            }
            at += n + n % 2;
            r.seek(SeekFrom::Start(at))?;
        }
        let Some((channels @ 1..=2, rate @ 1.., 16)) = fmt else { anyhow::bail!("another kind of WAV file") };
        // (the size in the header stops at 4 GB; the file goes on)
        let frames = (len.saturating_sub(at) / (2 * channels as u64)) as i64;
        let mut w = Wav { r, rate, channels, data: at, near: [[0.0; 2]; 4], at: 0, frames };
        w.seek(0)?;
        Ok(w)
    }

    fn next(&mut self) -> [f32; 2] {
        let mut b = [0u8; 4];
        let b = &mut b[..2 * self.channels as usize];
        if self.r.read_exact(b).is_err() {
            return [0.0; 2];
        }
        let l = i16::from_le_bytes([b[0], b[1]]) as f32;
        [l, if self.channels == 2 { i16::from_le_bytes([b[2], b[3]]) as f32 } else { l }]
    }

    fn seek(&mut self, to: i64) -> Result<()> {
        let from = (to - 1).max(0);
        self.r.seek(SeekFrom::Start(self.data + from as u64 * 2 * self.channels as u64))?;
        self.near = [[0.0; 2]; 4];
        for i in if to < 1 { 1 } else { 0 }..4 {
            self.near[i] = self.next();
        }
        self.at = to;
        Ok(())
    }

    /// The sound at `pos` (which never goes back), also between two samples.
    fn sound(&mut self, pos: f64) -> [f32; 2] {
        while self.at < pos.floor() as i64 {
            self.near.rotate_left(1);
            self.near[3] = self.next();
            self.at += 1;
        }
        let f = (pos - pos.floor()) as f32;
        let [a, b, c, d] = self.near;
        std::array::from_fn(|i| {
            let (a, b, c, d) = (a[i], b[i], c[i], d[i]);
            b + 0.5 * f * (c - a + f * (2.0 * a - 5.0 * b + 4.0 * c - d + f * (3.0 * (b - c) + d - a)))
        })
    }
}

/// Sounds one after the other: piece `i + 1` takes over at `at[i]`. Each
/// moment stays where the picture has it, whatever the sound card's clock
/// made of it.
fn join_sounds(p: &[&Take], at: &[f64], out: &Path) -> Result<()> {
    let mut wavs = p.iter().map(|t| Wav::open(&t.file)).collect::<Result<Vec<_>>>()?;
    let (rate, channels) = (wavs[0].rate, wavs[0].channels);
    anyhow::ensure!(wavs.iter().all(|w| w.rate == rate && w.channels == channels), "different kinds of sound");
    let zero = p[0].offset;
    let mut w = crate::sound_in::WavWriter::create(out, rate, channels)?;
    let mut n = 0i64;
    let mut buf: Vec<i16> = Vec::with_capacity(1 << 16);
    // (no click where they meet: 4 ms out, 4 ms in)
    let soft = (rate as i64 / 250).max(1);
    let last = p.len() - 1;
    for (i, wav) in wavs.iter_mut().enumerate() {
        let start = ((p[i].offset - zero) * rate as f64).round();
        let speed = p[i].speed;
        let end = match at.get(i) {
            Some(a) => ((a - zero) * rate as f64).round() as i64,
            None => start as i64 + (wav.frames as f64 / speed) as i64,
        };
        let own = |n: i64| (n as f64 - start) * speed;
        let begin = n;
        if own(n) >= 1.0 {
            wav.seek(own(n).floor() as i64)?;
        }
        while n < end {
            let pos = own(n);
            let s = if pos < 0.0 || pos >= wav.frames as f64 { [0.0; 2] } else { wav.sound(pos) };
            let mut g = 1.0;
            if i > 0 {
                g *= ((n - begin) as f32 / soft as f32).min(1.0);
            }
            if i < last {
                g *= ((end - n) as f32 / soft as f32).min(1.0);
            }
            for v in &s[..channels as usize] {
                buf.push((v * g).round().clamp(-32768.0, 32767.0) as i16);
            }
            if buf.len() >= 1 << 16 {
                w.write(&buf)?;
                buf.clear();
            }
            n += 1;
        }
    }
    w.write(&buf)?;
    w.update_header()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_stands_still_in_a_pause() {
        let p = Pace::new();
        assert!(p.now().is_some());
        p.hold();
        let held = p.since().unwrap();
        assert!(p.now().is_none());
        std::thread::sleep(Duration::from_millis(60));
        // (what happened before the first picture came back belongs to the pause)
        p.go_on(held + Duration::from_millis(50));
        assert_eq!(p.gone(), Duration::from_millis(50));
        let t = p.now().unwrap() as f64;
        assert!((t - (p.t0.elapsed().as_secs_f64() - 0.05)).abs() < 0.01);
        // going on twice changes nothing
        p.go_on(Instant::now());
        assert_eq!(p.gone(), Duration::from_millis(50));
    }

    fn take(file: PathBuf, offset: f64, speed: f64) -> Take {
        Take { source: Source::Microphone, file, offset, speed }
    }

    /// Pieces of a sound come at their own moments: what is too much is left
    /// out, what is missing is silent, and a clock that ran fast is put
    /// right.
    #[test]
    fn sounds_are_joined_to_the_sample() {
        let d = std::env::temp_dir().join(format!("camtux-join-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let wav = |name: &str, s: Vec<i16>| {
            let f = d.join(name);
            let mut w = crate::sound_in::WavWriter::create(&f, 48000, 2).unwrap();
            w.write(&s).unwrap();
            w.update_header().unwrap();
            f
        };
        // 1 s of 1000; then 1 s that counts up, of which the first 0.1 s was
        // before the pause ended; then 0.5 s of 3000 after a gap of 0.25 s
        let a = wav("a.wav", vec![1000; 96_000]);
        let b = wav("b.wav", (0..48_000).flat_map(|i| [(i / 2) as i16; 2]).collect());
        let c = wav("c.wav", vec![3000; 48_000]);
        let out = d.join("out.wav");
        let (a, b, c) = (take(a, 0.5, 1.0), take(b, 1.3, 1.0), take(c, 2.55, 1.0));
        join_sounds(&[&a, &b, &c], &[1.4, 2.55], &out).unwrap();
        let mut w = Wav::open(&out).unwrap();
        assert_eq!((w.rate, w.channels, w.frames), (48_000, 2, 122_400));
        let at = |w: &mut Wav, s: f64| {
            let i = (s * 48000.0) as i64;
            w.seek(i).unwrap();
            w.sound(i as f64)[1]
        };
        for (s, v) in [(0.01, 1000.0), (0.89, 1000.0), (0.95, (0.15 * 48000.0) as f32 / 2.0), (1.7, (0.9 * 48000.0) as f32 / 2.0), (1.9, 0.0), (2.03, 0.0), (2.1, 3000.0), (2.5, 3000.0)] {
            let got = at(&mut w, s);
            assert!((got - v).abs() < 1.5, "{got} instead of {v} at {s}");
        }
        // (and no click at the seams)
        assert!(at(&mut w, 0.9).abs() < 30.0);
        // a clock that ran 0.1 % fast: 1.001 s of samples are one second
        let f = wav("f.wav", (0..48_048).flat_map(|i| [((i as f64 * 0.02).sin() * 9000.0) as i16; 2]).collect());
        let (f, g) = (take(f, 0.0, 1.001), take(d.join("c.wav"), 1.0, 1.0));
        join_sounds(&[&f, &g], &[1.0], &out).unwrap();
        let mut w = Wav::open(&out).unwrap();
        assert_eq!(w.frames, 48_000 + 24_000);
        for s in [0.1, 0.5, 0.9] {
            let v = ((s * 48048.0f64).floor() * 0.02).sin() as f32 * 9000.0;
            let got = at(&mut w, s);
            assert!((got - v).abs() < 200.0, "{got} instead of {v} at {s}");
        }
        assert!(join_sounds(&[&f, &take(d.join("nothing.wav"), 1.0, 1.0)], &[1.0], &out).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Colours follow each other at the right moments in the joined video.
    #[test]
    fn videos_are_joined_without_encoding() {
        // (a folder with a name that ffmpeg's lists have to be careful with)
        let d = std::env::temp_dir().join(format!("camtux-join's {}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let made: Vec<Take> = [("red", 2.0, 0.0), ("lime", 1.5, 1.9), ("blue", 1.0, 3.6)]
            .iter()
            .enumerate()
            .map(|(i, (c, secs, at))| {
                let f = d.join(format!("screen-{i}.mp4"));
                assert!(crate::media::ffmpeg().args(["-y", "-f", "lavfi", "-i", &format!("color={c}:s=160x90:r={}:d={secs}", if i == 1 { "30000/1001" } else { "30" })]).args(["-vf", &screen::plain(160, 90, 30).filter()]).args(&screen::plain(160, 90, 30).args).args(["-movflags", mp4_flags()]).arg(&f).status().unwrap().success());
                Take { source: Source::Screen, file: f, offset: *at, speed: 1.0 }
            })
            .collect();
        let out = d.join("joined.mp4");
        assert!(join_pictures(&made.iter().collect::<Vec<_>>(), &out));
        let m = crate::media::probe(&out, 1).unwrap();
        assert!((m.duration - 4.6).abs() < 0.07, "{}", m.duration);
        for (t, want) in [(0.5, 0), (1.8, 0), (2.0, 1), (3.3, 1), (3.5, 1), (3.7, 2), (4.4, 2)] {
            let (_, _, px) = crate::media::grab_frame(&out, t, 16, 16).unwrap();
            let most = (0..3).max_by_key(|i| px[*i]).unwrap();
            assert_eq!(most, want, "at {t}: {:?}", &px[..3]);
        }
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Pausing works the same on every system: stand-ins for the screen and
    /// the microphone, paused twice, and stopped while paused.
    #[test]
    fn pausing_leaves_one_file_each() {
        if !crate::media::tool_available("ffmpeg") {
            return;
        }
        let root = std::env::temp_dir().join(format!("camtux-pause2-{}", std::process::id()));
        let s = RecordSettings { out_root: root.clone(), ..Default::default() };
        let plan = |source: Source, from: &'static str| Plan {
            source,
            make: Box::new(move |out: &Path, failed: bool| {
                // (a pause isn't a failure, however soon it comes)
                assert!(!failed);
                let mut c = ff();
                c.args(["-re", "-f", "lavfi", "-i", from]);
                if source == Source::Screen {
                    c.args(["-vf", &screen::plain(320, 240, 30).filter()]).args(&screen::plain(320, 240, 30).args).args(["-flush_packets", "1", "-movflags", mp4_flags()]);
                }
                c.arg(out);
                c
            }),
        };
        let plans = vec![plan(Source::Screen, "testsrc2=s=320x240:r=30"), plan(Source::Microphone, "sine=r=48000")];
        let mut r = begin(&s, new_dir(&s).unwrap(), vec![], plans, vec![], Pace::new()).unwrap();
        // (on a busy computer the stand-ins can take seconds to start; what they
        // miss then isn't what this looks at)
        let runs = |r: &mut Recording| {
            let t = Instant::now();
            while t.elapsed().as_secs() < 20 && r.procs.iter().any(|p| !p.over && p.first().is_none()) {
                std::thread::sleep(Duration::from_millis(10));
            }
            std::thread::sleep(Duration::from_millis(1200));
        };
        for _ in 0..2 {
            runs(&mut r);
            r.pause();
            r.pause();
            std::thread::sleep(Duration::from_millis(700));
            r.resume();
            r.resume();
            assert!(!r.watch().over);
        }
        runs(&mut r);
        r.pause();
        let long = r.length().as_secs_f64();
        std::thread::sleep(Duration::from_millis(900));
        assert!((r.length().as_secs_f64() - long).abs() < 0.05, "it stands still");
        let f = r.stop();
        eprintln!("PAUSE2 {long:.2} s: {:?} {:?}", f.takes, f.troubles);
        assert!(f.troubles.is_empty() && f.takes.len() == 2);
        for t in &f.takes {
            let m = crate::media::probe(&t.file, 1).unwrap();
            assert!((t.offset + m.duration - long).abs() < 0.5, "{:?}: {} at {} for {long}", t.source, m.duration, t.offset);
        }
        assert_eq!(std::fs::read_dir(&f.dir).unwrap().flatten().filter(|e| Source::of(&e.path()).is_some()).count(), 2);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A real recording of the screen, paused twice: what happened in the
    /// pauses isn't in it, and afterwards picture, pointer and sound are
    /// still together. (Needs a screen of its own; sound if there is one.)
    #[cfg(target_os = "linux")]
    #[test]
    fn a_paused_recording_is_one_file_in_step() {
        use x11rb::protocol::xproto::{ChangeWindowAttributesAux, ConnectionExt};
        if std::env::var_os("CAMTUX_REC_TEST").is_none() || is_wayland() {
            return;
        }
        let root_dir = std::env::temp_dir().join(format!("camtux-pause-{}", std::process::id()));
        std::fs::create_dir_all(&root_dir).unwrap();
        let sound = pactl(&["info"]).is_ok_and(|o| o.status.success());
        let beep = root_dir.join("beep.wav");
        assert!(crate::media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "sine=f=900:d=0.2", "-af", "volume=6", "-ac", "2", "-ar", "48000"]).arg(&beep).status().unwrap().success());
        let (conn, n) = x11rb::connect(None).unwrap();
        let root = conn.setup().roots[n].root;
        // the whole corner in one colour, the pointer somewhere else, a beep
        let show = |rgb: u32, x: i16, noise: bool| {
            conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().background_pixel(rgb)).unwrap();
            conn.clear_area(false, root, 0, 0, 0, 0).unwrap();
            conn.warp_pointer(x11rb::NONE, root, 0, 0, 0, 0, x, 60).unwrap().check().unwrap();
            if noise && sound {
                let _ = crate::proc::command("paplay").args(["--latency-msec=20"]).arg(&beep).spawn();
            }
        };
        let wait = |s: f64| std::thread::sleep(Duration::from_secs_f64(s));
        show(0xff0000, 40, false);
        let s = RecordSettings { mic: None, system_audio: sound, fps: 30, region: Region::Area(0, 0, 320, 240), out_root: root_dir.clone(), ..Default::default() };
        let mut r = start(&s).unwrap();
        wait(1.5);
        r.pause();
        assert!(r.paused());
        let held = r.length();
        // (nothing of this may be seen, nor heard)
        wait(0.2);
        show(0x00ff00, 200, true);
        // (a sound card that isn't real plays up to two seconds late)
        wait(3.0);
        assert!((r.length().as_secs_f64() - held.as_secs_f64()).abs() < 0.05);
        assert!(!r.watch().over);
        show(0x0000ff, 80, false);
        wait(0.3);
        r.resume();
        assert!(!r.paused() && r.length() < held + Duration::from_millis(900), "{:?} {held:?}", r.length());
        wait(1.0);
        // one moment that is seen, heard and pointed at
        show(0xffffff, 160, true);
        wait(1.0);
        r.watch();
        r.pause();
        wait(0.4);
        r.resume();
        wait(1.0);
        show(0xff00ff, 240, true);
        wait(0.8);
        let long = r.length().as_secs_f64();
        // what a crash would leave: the pieces, at their places
        let times = Times::read(&r.files.dir);
        assert_eq!(times.files.len(), if sound { 6 } else { 3 }, "{:?}", times.files);
        let f = r.stop();
        eprintln!("PAUSE {long:.2} s: {:?} {:?}", f.takes, f.troubles);
        assert!(f.troubles.is_empty());
        assert_eq!(f.takes.len(), if sound { 2 } else { 1 });
        let file = f.file(Source::Screen).unwrap();
        assert!(file.ends_with("screen.mp4") && !f.dir.join("screen-2.mp4").exists() && !f.dir.join("joining.txt").exists());
        let m = crate::media::probe(&file, 1).unwrap();
        assert!((m.duration - long).abs() < 0.35, "{} for {long}", m.duration);
        // the colour of every picture
        let o = crate::media::ffmpeg().arg("-i").arg(&file).args(["-vf", "scale=1:1:flags=area,fps=30", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]).output().unwrap();
        let px = o.stdout.as_chunks::<3>().0;
        let on = |p: &[u8; 3]| (p[0] > 128, p[1] > 128, p[2] > 128);
        let mut seen = vec![];
        for (i, p) in px.iter().enumerate() {
            if seen.last().is_none_or(|l: &(_, f64)| l.0 != on(p)) {
                seen.push((on(p), i as f64 / 30.0));
            }
        }
        eprintln!("PAUSE colours {seen:?}");
        assert_eq!(seen.iter().map(|s| s.0).collect::<Vec<_>>(), [(true, false, false), (false, false, true), (true, true, true), (true, false, true)]);
        assert!((seen[1].1 - held.as_secs_f64()).abs() < 0.25);
        let log = crate::media::load_cursor_log(&m.cursor_log.expect("the pointer"));
        let there = |x: f32| log.samples.iter().find(|s| (s.1 - x).abs() < 2.0).map(|s| s.0 as f64);
        assert!(there(200.0).is_none(), "it was there in the pause");
        for (x, k) in [(160.0, 2), (240.0, 3)] {
            let t = there(x).unwrap();
            eprintln!("PAUSE pointer at {t:.3}, picture at {:.3}", seen[k].1);
            assert!((t - seen[k].1).abs() < 0.12);
        }
        if let Some(t) = f.takes.iter().find(|t| t.source == Source::System) {
            let lead = t.offset - f.takes.iter().find(|t| t.source == Source::Screen).unwrap().offset;
            let mut w = Wav::open(&t.file).unwrap();
            let (mut heard, mut quiet) = (vec![], 1.0);
            for i in 0..w.frames {
                quiet += 1.0 / w.rate as f64;
                if w.sound(i as f64)[0].abs() > 2000.0 {
                    if quiet > 0.3 {
                        heard.push(i as f64 / w.rate as f64 + lead);
                    }
                    quiet = 0.0;
                }
            }
            eprintln!("PAUSE heard at {heard:.3?}");
            assert_eq!(heard.len(), 2);
            assert!(heard.iter().zip(&seen[2..]).all(|(h, s)| (h - s.1).abs() < 0.2));
        }
        std::fs::remove_dir_all(&root_dir).unwrap();
    }
}
