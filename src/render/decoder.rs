//! Reading videos: frames from an ffmpeg child process.

use super::*;

// ---------------------------------------------------------------- video decoding

/// Streams frames of one video file at a fixed rate and size from an ffmpeg
/// child process.
pub struct VideoDecoder {
    /// Dropped: nobody waits for a picture any more.
    unwanted: Arc<std::sync::atomic::AtomicBool>,
    /// (gone once dropped: see `reap`)
    pub(super) child: Option<Child>,
    pub(super) frames: Frames,
    pub w: u32,
    pub h: u32,
    pub(super) fps: f64,
    pub(super) start: f64,
    pub(super) next_idx: i64,
    pub(super) cur: Pixmap,
    pub(super) have: bool,
    pub(super) eof: bool,
    /// The media file this shows (not the preview copy it may read).
    pub(super) src: PathBuf,
    /// How many seconds further on reading is still quicker than starting
    /// again there.
    pub(super) ahead: f64,
    /// It was started this many seconds of the file ahead of the playhead,
    /// on purpose, and waits there for it.
    pub(super) lead: f64,
    pub(super) born: Instant,
    /// The frame that was wanted last.
    pub(super) asked: Option<i64>,
    /// Since when a picture of it is wanted.
    pub(super) wanted: Option<Instant>,
    /// So many frames it may be ahead, having left some out.
    pub(super) jumped: i64,
    /// It had been started in advance (see `warm`).
    pub(super) warm: bool,
    /// Milliseconds until its first frame was there (0 = not yet).
    pub(super) first_after: Arc<AtomicU32>,
}

/// How long a decoder may take to its first frame before another one is
/// tried. (A 4K file far from its key frame takes seconds.)
pub(super) const STARTUP_LIMIT: f64 = 40.0;

/// Decoders are started at most this far ahead of the playhead, in seconds,
/// however long they take to start.
pub(super) const MOST_LEAD: f64 = 20.0;
/// Seconds of video that are read through at most, rather than starting at
/// the new place.
pub(super) const MOST_AHEAD: f64 = 5.0;

/// Wait for a stopped ffmpeg on another thread: a big one takes tens of
/// milliseconds to go, a frame or two of the playback.
pub(super) fn reap(mut child: Child) {
    use std::sync::OnceLock;
    static REAPER: OnceLock<Mutex<Sender<Child>>> = OnceLock::new();
    let _ = child.kill();
    let tx = REAPER.get_or_init(|| {
        let (tx, rx) = channel::<Child>();
        std::thread::spawn(move || {
            for mut c in rx {
                let _ = c.wait();
            }
        });
        Mutex::new(tx)
    });
    if let Ok(tx) = tx.lock() {
        let _ = tx.send(child);
    }
}

/// When to stop waiting for a frame nobody needs any more.
pub type GiveUp = Arc<dyn Fn() -> bool + Send + Sync>;

/// How long a frame may be waited for.
#[derive(Clone, Default)]
pub(super) struct Patience {
    /// Playback: what isn't there by then is late.
    pub(super) deadline: Option<Instant>,
    /// A still picture: until it's there, or this says so.
    pub(super) give_up: Option<GiveUp>,
}

/// ffmpeg's straight alpha to the premultiplied kind everything here is drawn
/// with. (Nearly every video is opaque: that is checked quickly.)
pub(super) fn premultiply(data: &mut [u8]) {
    let px = data.as_chunks_mut::<4>().0;
    if px.iter().fold(255u8, |a, p| a & p[3]) == 255 {
        return;
    }
    for p in px {
        let a = p[3] as u32;
        for c in &mut p[..3] {
            *c = ((*c as u32 * a + 127) / 255) as u8;
        }
    }
}

/// Where a decoder's frames come from.
pub(super) enum Frames {
    /// Read when asked for (exports: every frame counts).
    Pipe(ChildStdout),
    /// Read ahead by a thread (the preview: what is on time counts). Used
    /// buffers go back for the next frame.
    /// Each comes with its number: those that will be too late once the
    /// next picture is drawn are left out (see `skip_to`).
    Ahead(Receiver<(i64, Vec<u8>)>, Sender<Vec<u8>>, Arc<AtomicI64>),
}

/// Frames a preview decoder keeps ready.
pub(super) const READ_AHEAD: usize = 8;

pub(super) fn read_ahead(mut from: ChildStdout, size: usize, frames: usize, first_after: Arc<AtomicU32>, mut again: Option<std::process::Command>, unwanted: Arc<std::sync::atomic::AtomicBool>, #[cfg_attr(not(test), allow(unused_variables))] path: &Path) -> Frames {
    let (tx, rx) = sync_channel::<(i64, Vec<u8>)>(frames);
    let skip_to = Arc::new(AtomicI64::new(0));
    let skip = skip_to.clone();
    let (back_tx, back) = channel::<Vec<u8>>();
    let born = Instant::now();
    #[cfg(test)]
    let path = path.to_string_lossy().to_string();
    std::thread::spawn(move || {
        #[cfg(test)]
        media::test_delay(&path);
        let mut spare: Option<Vec<u8>> = None;
        let mut second = None;
        for n in 0i64.. {
            let mut buf = spare.take().or_else(|| back.try_recv().ok()).filter(|b| b.len() == size).unwrap_or_else(|| vec![0; size]);
            if from.read_exact(&mut buf).is_err() {
                // one that was started in advance and shows nothing at all:
                // the ordinary way, once
                let Some((c, out)) = again.take().filter(|_| n == 0 && !unwanted.load(Ordering::Relaxed)).and_then(|c| crate::system::spawn_helper(c).ok()).and_then(|mut c| c.stdout.take().map(|o| (c, o))) else { break };
                (second, from) = (Some(c), out);
                if from.read_exact(&mut buf).is_err() {
                    break;
                }
            }
            if first_after.load(Ordering::Relaxed) == 0 {
                first_after.store((born.elapsed().as_millis() as u32).max(1), Ordering::Relaxed);
            }
            if n > 0 && n < skip.load(Ordering::Relaxed) {
                spare = Some(buf);
                continue;
            }
            premultiply(&mut buf);
            if tx.send((n, buf)).is_err() {
                break;
            }
        }
        if let Some(mut c) = second {
            let _ = c.kill();
            let _ = c.wait();
        }
    });
    Frames::Ahead(rx, back_tx, skip_to)
}

/// Decoded size for a needed scale (≤ 1) when that scale keeps changing
/// (an animation, a zoom): the next step up, so one decoder lasts for many
/// frames instead of being restarted for every one.
pub(super) fn step_scale(ds: f32) -> f32 {
    [0.0625, 0.09375, 0.125, 0.1875, 0.25, 0.375, 0.5, 0.75].into_iter().find(|s| *s >= ds).unwrap_or(1.0)
}

pub(super) fn dec_size(m: &MediaItem, ds: f32) -> (u32, u32) {
    ((((m.width as f32 * ds) as u32).max(2)) & !1, (((m.height as f32 * ds) as u32).max(2)) & !1)
}

#[cfg(test)]
thread_local! {
    /// Decoders this thread has started.
    pub(super) static STARTED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

impl VideoDecoder {
    pub fn new(path: &Path, start: f64, w: u32, h: u32, fps: f64, realtime: bool, ahead: usize) -> Option<Self> {
        if !media::is_safe_media_path(path) {
            return None;
        }
        // (a preview's decoders give way to the picture and the interface)
        let mut cmd = if ahead > 1 { media::ffmpeg_for_preview() } else { media::ffmpeg() };
        if realtime {
            cmd.arg("-re");
        }
        if start > 0.0 {
            // (from the key frame before it: what is on screen at `start` may
            // have come long before, in a recording that stood still)
            cmd.args(["-noaccurate_seek", "-ss", &format!("{start:.6}")]);
        }
        // the last picture stays for as long as anyone asks
        let filter = format!("{},fps={fps:.6}:start_time=0,scale={w}:{h}:flags=bilinear,{}format=rgba", media::HOLD_LAST, media::sdr(path));
        // (one that was started in advance, where starting takes long)
        let waited = (!realtime && ahead > 0).then(|| crate::warm::which_picture(path, start)).flatten().and_then(|which| crate::warm::start(&crate::warm::picture(&filter), &which));
        cmd.args(["-protocol_whitelist", media::PROTOCOLS, "-i"])
            .arg(path)
            .args(["-an", "-sn", "-vf", &filter])
            .args(["-f", "rawvideo", "-"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(test)]
        STARTED.with(|n| n.set(n.get() + 1));
        let warm = waited.is_some();
        let (mut child, again) = match waited {
            Some(c) => (c, Some(cmd)),
            None => (crate::system::spawn_helper(cmd).ok()?, None),
        };
        let stdout = child.stdout.take()?;
        let first_after = Arc::new(AtomicU32::new(0));
        let unwanted = Arc::new(std::sync::atomic::AtomicBool::new(false));
        Some(Self {
            unwanted: unwanted.clone(),
            warm,
            child: Some(child),
            frames: if ahead > 0 { read_ahead(stdout, w as usize * h as usize * 4, ahead, first_after.clone(), again, unwanted.clone(), path) } else { Frames::Pipe(stdout) },
            w,
            h,
            fps,
            start,
            next_idx: 0,
            cur: Pixmap::new(w, h)?,
            have: false,
            eof: false,
            src: path.to_path_buf(),
            ahead: 3.0,
            lead: 0.0,
            born: Instant::now(),
            first_after,
            asked: None,
            wanted: None,
            jumped: 0,
        })
    }
    /// For the log: how it was started, and how large it is.
    pub(super) fn how(&self) -> String {
        format!("{}, {}×{} from {:.0} s", if self.warm { "started in advance" } else { "started for it" }, self.w, self.h, self.start)
    }
    pub(super) fn index(&self, t: f64) -> i64 {
        ((t - self.start) * self.fps + 1e-4).floor() as i64
    }
    /// Can reading on get to source time `t`?
    pub(super) fn reaches(&self, t: f64) -> bool {
        let target = self.index(t);
        // (one that was started a little ahead of the playhead on purpose
        // waits there for it)
        let early = self.next_idx == 0 && !self.eof && self.lead > 0.0 && target < 0 && target >= -(self.fps * (self.lead + self.ahead * 2.0)) as i64;
        early || (target >= self.next_idx - 1 - self.jumped && target <= self.next_idx + (self.fps * self.ahead) as i64)
    }
    /// Still on its way to its first frame, for source time `t` or one a
    /// little before. While the clock runs such a decoder gets its chance:
    /// starting another one instead would never end.
    pub(super) fn starting(&self, t: f64, speed: f64) -> bool {
        let behind = t - self.start;
        self.next_idx == 0 && !self.eof && self.born.elapsed().as_secs_f64() < STARTUP_LIMIT && behind > -(self.lead + self.ahead * 2.0) && behind < STARTUP_LIMIT * speed.max(1.0)
    }
    /// Frame for source time `t`, reading on until it's there (the caller
    /// has made sure this decoder gets there). With a deadline, the newest
    /// frame there is by then, even if it is an older one. The time spent
    /// waiting is added to `waited`.
    pub(super) fn frame_at(&mut self, t: f64, patience: &Patience, waited: &mut std::time::Duration) {
        let target = self.index(t);
        while self.next_idx <= target && !self.eof {
            match &mut self.frames {
                Frames::Pipe(p) => match p.read_exact(self.cur.data_mut()) {
                    Ok(()) => {
                        premultiply(self.cur.data_mut());
                        self.have = true;
                        self.next_idx += 1;
                    }
                    Err(_) => self.eof = true,
                },
                Frames::Ahead(rx, back, _) => {
                    let from = Instant::now();
                    let got = match patience.deadline {
                        None => loop {
                            match rx.recv_timeout(std::time::Duration::from_millis(20)) {
                                Err(RecvTimeoutError::Timeout) if patience.give_up.as_ref().is_none_or(|g| !g()) => {}
                                r => break r,
                            }
                        },
                        // (short sleeps: a timed wait on a channel can take
                        // 15 ms on Windows, a whole frame)
                        Some(d) => loop {
                            match rx.try_recv() {
                                Ok(b) => break Ok(b),
                                Err(TryRecvError::Disconnected) => break Err(RecvTimeoutError::Disconnected),
                                Err(TryRecvError::Empty) if Instant::now() >= d => break Err(RecvTimeoutError::Timeout),
                                Err(TryRecvError::Empty) => std::thread::sleep(std::time::Duration::from_millis(1)),
                            }
                        },
                    };
                    *waited += from.elapsed();
                    match got {
                        Ok((n, buf)) => {
                            self.next_idx = n + 1;
                            self.jumped = (n - target).max(0);
                            if let Some(pm) = tiny_skia::IntSize::from_wh(self.w, self.h).and_then(|s| Pixmap::from_vec(buf, s)) {
                                let _ = back.send(std::mem::replace(&mut self.cur, pm).take());
                                self.have = true;
                            }
                        }
                        Err(RecvTimeoutError::Disconnected) => self.eof = true,
                        Err(RecvTimeoutError::Timeout) => break,
                    }
                }
            }
        }
        // drawing takes long (an old computer, many effects): the frames that
        // pass meanwhile needn't be handed over, or the video would fall
        // further and further behind
        if let Frames::Ahead(_, _, skip) = &self.frames {
            let to = match (patience.deadline, self.asked) {
                (Some(_), Some(last)) if target > last + 1 && target - last < 200 => target + (target - last) * 3 / 4,
                _ => 0,
            };
            skip.store(to, Ordering::Relaxed);
            self.asked = Some(target);
        }
    }
}

impl Drop for VideoDecoder {
    fn drop(&mut self) {
        self.unwanted.store(true, Ordering::Relaxed);
        let waited = self.born.elapsed().as_secs_f64();
        if waited > 1.0 && self.first_after.load(Ordering::Relaxed) == 0 && matches!(self.frames, Frames::Ahead(..)) {
            crate::log::note(format!("a video ({}) was let go after {waited:.1} s without a picture", self.how()));
        }
        if let Some(c) = self.child.take() {
            reap(c);
        }
    }
}

/// The first value of the picture at `t`, as the preview gets it.
#[cfg(test)]
pub fn first_pixel(path: &Path, t: f64) -> Option<u8> {
    let mut d = VideoDecoder::new(path, t, 64, 36, 30.0, false, 3)?;
    d.frame_at(t, &Patience { deadline: None, give_up: None }, &mut Default::default());
    d.have.then(|| d.cur.data()[0])
}
