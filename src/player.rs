//! Timeline playback in step: one clock for picture and sound.
//!
//! Pressing Play doesn't start the clock. It starts the decoders, and when
//! the first picture is drawn and the first stretch of sound is buffered,
//! both begin at the same instant (a [`Gate`]). From then on everything goes
//! by that clock: the preview draws the moment it shows, and the sound
//! corrects itself if it ever drifts from it.

use crate::export::{AudioGraph, graph_args, which};
use crate::media;
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::process::{Child, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------------------------------------------------------------- the common start

/// Where playback waits until everyone who takes part is ready.
pub struct Gate {
    m: Mutex<Waiting>,
}

struct Waiting {
    parties: u32,
    lead: Duration,
    start: Option<Instant>,
    /// Since when it is waited for, and what was ready when (for the log).
    began: Instant,
    ready: Vec<(&'static str, f64)>,
}

impl Gate {
    pub fn new(parties: u32) -> Arc<Self> {
        Arc::new(Self { m: Mutex::new(Waiting { parties, lead: Duration::ZERO, start: None, began: Instant::now(), ready: vec![] }) })
    }

    /// One participant is ready; what it starts takes `lead` to come out (a
    /// sound card's buffer).
    pub fn arrive(&self, who: &'static str, lead: Duration) {
        let mut g = lock(&self.m);
        let after = g.began.elapsed().as_secs_f64();
        g.ready.push((who, after));
        g.lead = g.lead.max(lead);
        g.parties = g.parties.saturating_sub(1);
        if g.parties == 0 && g.start.is_none() {
            g.start = Some(Instant::now() + g.lead);
        }
    }

    /// How long each of them took, in words.
    pub fn took(&self) -> String {
        lock(&self.m).ready.iter().map(|(who, s)| format!("{who} {s:.2} s")).collect::<Vec<_>>().join(", ")
    }

    /// Don't wait any longer (someone is stuck).
    pub fn force(&self) {
        let mut g = lock(&self.m);
        if g.start.is_none() {
            g.start = Some(Instant::now() + g.lead);
        }
    }

    /// The sound leads: what is heard is `behind` seconds behind the clock
    /// (negative: ahead of it), so the clock gives way a little. Picture, text
    /// and playhead all read this clock. (Little by little: at most 2 % quicker
    /// or slower, which nobody sees; a sound that jumped would be heard.)
    fn follow(&self, behind: f64, since_last: f64) {
        const MOST: f64 = 0.02;
        let by = (behind * 0.02).clamp(-MOST * since_last, MOST * since_last);
        let mut g = lock(&self.m);
        if let Some(s) = g.start {
            let d = Duration::from_secs_f64(by.abs());
            g.start = if by > 0.0 { Some(s + d) } else { s.checked_sub(d).or(Some(s)) };
        }
    }

    /// The instant playback starts, once that is known (it can lie a few
    /// milliseconds ahead).
    pub fn start(&self) -> Option<Instant> {
        lock(&self.m).start
    }
}

// ---------------------------------------------------------------- buffered sound

/// Decoded stereo sound waiting to be played.
#[derive(Default)]
pub struct Ring {
    buf: VecDeque<[f32; 2]>,
    /// Position (in frames from the start) of the first one in `buf`.
    head: i64,
    /// Everything has been decoded.
    done: bool,
    stop: bool,
    /// Which feed fills it: after an edit a new one takes over.
    turn: u32,
}

impl Ring {
    fn skip(&mut self, n: i64) {
        let k = (n.max(0) as usize).min(self.buf.len());
        self.buf.drain(..k);
        self.head += k as i64;
    }

    /// Fill `out`, whose first frame is heard at position `want` (negative
    /// before the start). Small differences are left to the clock (they are
    /// what this returns, in frames); bigger ones, when sound was missing, are
    /// corrected by skipping or waiting.
    #[cfg(any(windows, target_os = "macos", test))]
    fn fill(&mut self, out: &mut [[f32; 2]], want: i64, slack: i64) -> Option<i64> {
        out.fill([0.0; 2]);
        let mut i = 0usize;
        if want < 0 {
            i = (want.unsigned_abs() as usize).min(out.len());
        }
        if i >= out.len() {
            return None;
        }
        let behind = want + i as i64 - self.head;
        if behind > slack {
            self.skip(behind);
        } else if behind < -slack {
            i = (i + behind.unsigned_abs() as usize).min(out.len());
        }
        let n = (out.len() - i).min(self.buf.len());
        for (o, s) in out[i..].iter_mut().zip(self.buf.drain(..n)) {
            *o = s;
        }
        self.head += n as i64;
        (n > 0 && behind.abs() <= slack).then_some(behind)
    }
}

type Shared = Arc<(Mutex<Ring>, Condvar)>;

/// Seconds of sound decoded ahead.
const BUFFER: f64 = 10.0;
/// Seconds that must be there before playback starts.
const PRIME: f64 = 0.3;

/// Decodes the mix, piece after piece, into the ring.
struct Feed {
    ring: Shared,
    child: Arc<Mutex<Option<Child>>>,
    turn: u32,
}

/// One feed's place at the ring.
struct Turn {
    ring: Shared,
    child: Arc<Mutex<Option<Child>>>,
    turn: u32,
    /// The frame it begins at; until its first sound is there, the feed
    /// before it goes on.
    from: i64,
}

impl Turn {
    /// Add sound that begins at frame `at`. False when it isn't wanted any
    /// more.
    fn push(&self, frames: &mut dyn Iterator<Item = [f32; 2]>, at: i64, rate: u32) -> bool {
        let mut g = lock(&self.ring.0);
        if g.turn < self.turn {
            // take over: what the other one had ready from here on is old
            let (from, head) = (self.from, g.head);
            g.turn = self.turn;
            g.done = false;
            g.buf.truncate((from - head).max(0) as usize);
            while head + (g.buf.len() as i64) < from {
                g.buf.push_back([0.0; 2]);
            }
        }
        while !g.stop && g.turn == self.turn && g.buf.len() as f64 > BUFFER * rate as f64 {
            g = self.ring.1.wait_timeout(g, Duration::from_millis(100)).unwrap_or_else(|e| e.into_inner()).0;
        }
        if g.stop || g.turn != self.turn {
            return false;
        }
        // (played already, when this feed took long to start)
        let end = g.head + g.buf.len() as i64;
        g.buf.extend(frames.skip((end - at).max(0) as usize));
        true
    }
}

impl Feed {
    fn start(parts: Vec<Part>, rate: u32) -> Self {
        let mut f = Self { ring: Shared::default(), child: Default::default(), turn: 0 };
        f.go(parts, rate, 0);
        f
    }

    /// From frame `from` on `parts` is what sounds, without a break.
    fn follow(&mut self, parts: Vec<Part>, rate: u32, from: i64) {
        self.turn += 1;
        self.child = Default::default();
        self.go(parts, rate, from);
    }

    fn go(&mut self, parts: Vec<Part>, rate: u32, from: i64) {
        let me = Turn { ring: self.ring.clone(), child: self.child.clone(), turn: self.turn, from };
        std::thread::spawn(move || {
            let (mut secs, mut at) = (0.0, from);
            for p in &parts {
                secs += p.secs;
                let end = from + (secs * rate as f64).round() as i64;
                if !feed_part(p, at, end, rate, &me) {
                    return;
                }
                at = end;
            }
            // (also when there was nothing: silence is what sounds now)
            me.push(&mut std::iter::empty(), at, rate);
            let mut g = lock(&me.ring.0);
            if g.turn == me.turn {
                g.done = true;
            }
            drop(g);
            me.ring.1.notify_all();
        });
    }

    fn primed(&self, rate: u32) -> bool {
        let g = lock(&self.ring.0);
        g.done || g.buf.len() as f64 >= PRIME * rate as f64
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        lock(&self.ring.0).stop = true;
        self.ring.1.notify_all();
        if let Some(mut c) = lock(&self.child).take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// What this ffmpeg gives, from frame `at` on. False when playback has stopped.
fn feed_from(mut spawned: Option<std::process::Child>, at: &mut i64, end: i64, rate: u32, me: &Turn) -> bool {
    let (ring, child) = (&me.ring, &*me.child);
    let out = spawned.as_mut().and_then(|c| c.stdout.take());
    {
        // (under the ring's lock, so a stop can't miss it)
        let g = lock(&ring.0);
        if g.stop {
            if let Some(c) = &mut spawned {
                let _ = c.kill();
                let _ = c.wait();
            }
        } else {
            *lock(child) = spawned;
        }
    }
    let mut go_on = true;
    if let Some(mut out) = out {
        let mut buf = vec![0u8; 16384];
        let mut have = 0;
        while *at < end {
            match out.read(&mut buf[have..]) {
                Ok(0) | Err(_) => break,
                Ok(n) => have += n,
            }
            let whole = have / 4 * 4;
            let n = (whole / 4).min((end - *at) as usize);
            let s = |b: &[u8]| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0;
            go_on = me.push(&mut buf[..n * 4].as_chunks::<4>().0.iter().map(|f| [s(f), s(&f[2..])]), *at, rate);
            if !go_on {
                break;
            }
            *at += n as i64;
            buf.copy_within(whole..have, 0);
            have -= whole;
        }
    }
    if let Some(mut c) = lock(child).take() {
        let _ = c.kill();
        let _ = c.wait();
    }
    go_on
}

/// Decode one piece: frames `at` to `end`. False when playback has stopped.
fn feed_part(p: &Part, mut at: i64, end: i64, rate: u32, me: &Turn) -> bool {
    let ring = &me.ring;
    if p.graph.audible_clips > 0 {
        #[cfg(test)]
        if let Some(f) = p.graph.inputs.iter().map(|i| i.to_string_lossy()).find(|i| i.contains("takes-long-")) {
            media::test_delay(&f);
        }
        let (gargs, gfile) = graph_args(&p.graph.filter);
        let ordinary = || {
            let mut c = media::ffmpeg();
            c.args(&p.graph.inputs)
                .args(&gargs)
                .args(["-map", "[aout]", "-f", "s16le", "-ar", &rate.to_string(), "-ac", "2", "-"])
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            crate::system::spawn_helper(c).ok()
        };
        let waited = crate::warm::which_sound(&p.graph).and_then(|w| crate::warm::start(&crate::warm::sound(rate), &w));
        if crate::warm::needed() {
            crate::log::note(format!("the sound was {}", if waited.is_some() { "started in advance" } else { "started for it" }));
        }
        // (one that was started in advance and gives nothing at all: the
        // ordinary way, once)
        let (from, again) = (at, waited.is_some());
        let mut go_on = feed_from(waited.or_else(ordinary), &mut at, end, rate, me);
        if go_on && at == from && again && !lock(&ring.0).stop {
            go_on = feed_from(ordinary(), &mut at, end, rate, me);
        }
        if let Some(f) = gfile {
            let _ = std::fs::remove_file(f);
        }
        if !go_on {
            return false;
        }
    }
    // silence for what is missing, so the next piece starts on time
    while at < end {
        let n = (end - at).min(rate as i64 / 10);
        if !me.push(&mut std::iter::repeat_n([0.0; 2], n as usize), at, rate) {
            return false;
        }
        at += n;
    }
    !lock(&ring.0).stop
}

// ---------------------------------------------------------------- the player

/// A piece of the timeline's sound.
pub struct Part {
    pub graph: AudioGraph,
    pub secs: f64,
}

struct Job {
    parts: Vec<Part>,
    gate: Arc<Gate>,
}

enum Wish {
    Play(Job),
    /// The same, but nothing is heard before `Go`: it only gets ready.
    Ahead(Job),
    Go,
    /// From so many seconds after the start on, something else.
    Change(Vec<Part>, f64),
    Stop,
}

/// Plays the timeline's mix, on a thread of its own.
pub struct Player {
    tx: Sender<Wish>,
    /// The sound can't go on by itself: playback has to start again.
    lost: Arc<AtomicBool>,
    /// Decoding hasn't kept up: there is nothing to play right now.
    hungry: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Player {
    pub fn new() -> Self {
        Self::with(open_sink)
    }

    fn with(open: impl FnMut(&mut Option<Sink>) + Send + 'static) -> Self {
        let (tx, rx) = channel();
        let lost: Arc<AtomicBool> = Default::default();
        let hungry: Arc<AtomicBool> = Default::default();
        let (l, h) = (lost.clone(), hungry.clone());
        let thread = std::thread::spawn(move || run(rx, open, &l, &h));
        Self { tx, lost, hungry, thread: Some(thread) }
    }

    /// Get ready to play `parts`; they are heard from the gate's start on.
    pub fn play(&self, parts: Vec<Part>, gate: Arc<Gate>) {
        let _ = self.tx.send(Wish::Play(Job { parts, gate }));
    }

    /// Decode the beginning of `parts` now; it is played after `go`.
    pub fn ahead(&self, parts: Vec<Part>, gate: Arc<Gate>) {
        let _ = self.tx.send(Wish::Ahead(Job { parts, gate }));
    }

    pub fn go(&self) {
        let _ = self.tx.send(Wish::Go);
    }

    /// The sound was edited while it plays: from `secs` after the start on
    /// it is `parts`. What plays goes on until that is ready.
    pub fn change(&self, parts: Vec<Part>, secs: f64) {
        let _ = self.tx.send(Wish::Change(parts, secs));
    }

    pub fn stop(&self) {
        let _ = self.tx.send(Wish::Stop);
    }

    /// Did the sound card change to one that needs the sound prepared anew?
    /// (Asked once.)
    pub fn lost(&self) -> bool {
        self.lost.swap(false, Ordering::SeqCst)
    }

    /// Is the sound missing because decoding hasn't kept up? (Asked once.)
    pub fn hungry(&self) -> bool {
        self.hungry.swap(false, Ordering::SeqCst)
    }

    /// False when its thread has ended (something in a sound driver broke).
    pub fn works(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }
}

impl Drop for Player {
    /// CamTux closes: silence first.
    fn drop(&mut self) {
        let (dead, _) = channel();
        self.tx = dead;
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// What a sink plays from.
#[derive(Clone)]
struct Playing {
    ring: Shared,
    gate: Arc<Gate>,
}

/// Tests that play or listen for real do so one at a time.
#[cfg(all(test, not(target_os = "linux")))]
pub static LOUD: Mutex<()> = Mutex::new(());

#[cfg(test)]
pub type Heard = Arc<Mutex<Vec<(Instant, f32)>>>;

/// Where the sound goes.
enum Sink {
    /// A sound card stream that asks for samples (Windows).
    #[cfg(any(windows, target_os = "macos"))]
    Device(device::Device),
    /// A program that plays what is written to it.
    Program { bin: &'static str, args: &'static [&'static str], lead: Duration, child: Option<Child> },
    /// Tests: writes down which frame was heard when.
    #[cfg(test)]
    Test(Heard),
    /// Tests: a sound card that is unplugged at that moment.
    #[cfg(test)]
    Breaks(Heard, Instant),
}

impl Sink {
    fn rate(&self) -> u32 {
        match self {
            #[cfg(any(windows, target_os = "macos"))]
            Sink::Device(d) => d.rate,
            _ => 48000,
        }
    }

    fn lead(&self) -> Duration {
        match self {
            #[cfg(any(windows, target_os = "macos"))]
            Sink::Device(_) => Duration::from_millis(60),
            Sink::Program { lead, .. } => *lead,
            #[cfg(test)]
            Sink::Test(_) | Sink::Breaks(..) => Duration::from_millis(20),
        }
    }

    fn start(&mut self, p: Playing) {
        match self {
            #[cfg(any(windows, target_os = "macos"))]
            Sink::Device(d) => *lock(&d.now) = Some(p),
            Sink::Program { bin, args, child, lead } => {
                let lead = *lead;
                let mut c = crate::proc::command(*bin);
                c.args(*args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null());
                let Ok(mut c) = crate::system::spawn_helper(c) else { return };
                if let Some(to) = c.stdin.take() {
                    std::thread::spawn(move || write_out(to, p, lead));
                }
                *child = Some(c);
            }
            #[cfg(test)]
            Sink::Test(_) | Sink::Breaks(..) => {
                let (log, until) = match self {
                    Sink::Test(l) => (l.clone(), None),
                    Sink::Breaks(l, at) => (l.clone(), Some(*at)),
                    _ => return,
                };
                std::thread::spawn(move || {
                    // like a sound card: 10 ms at a time
                    let mut out = vec![[0.0; 2]; 480];
                    while !lock(&p.ring.0).stop && until.is_none_or(|at| Instant::now() < at) {
                        std::thread::sleep(Duration::from_millis(10));
                        let Some(start) = p.gate.start() else { continue };
                        let now = Instant::now();
                        let off = lock(&p.ring.0).fill(&mut out, position(start, now, 48000), 48000 / 25);
                        if let Some(off) = off {
                            p.gate.follow(off as f64 / 48000.0, 0.01);
                        }
                        p.ring.1.notify_all();
                        let mut l = lock(&log);
                        for (i, f) in out.iter().enumerate() {
                            l.push((now + Duration::from_secs_f64(i as f64 / 48000.0), f[0]));
                        }
                    }
                });
            }
        }
    }

    /// Is what was started still being heard? (`done`: everything was
    /// handed over, so a program may have ended.)
    fn works(&mut self, done: bool) -> bool {
        match self {
            #[cfg(any(windows, target_os = "macos"))]
            Sink::Device(d) => d.current(),
            Sink::Program { child, .. } => done || child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None))),
            #[cfg(test)]
            Sink::Test(_) => true,
            #[cfg(test)]
            Sink::Breaks(_, at) => Instant::now() < *at,
        }
    }

    fn stop(&mut self) {
        match self {
            #[cfg(any(windows, target_os = "macos"))]
            Sink::Device(d) => *lock(&d.now) = None,
            Sink::Program { child, .. } => {
                if let Some(mut c) = child.take() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
            }
            #[cfg(test)]
            Sink::Test(_) | Sink::Breaks(..) => {}
        }
    }
}

/// The frame heard at `at` when playback starts at `start` (negative before).
fn position(start: Instant, at: Instant, rate: u32) -> i64 {
    let secs = match at.checked_duration_since(start) {
        Some(d) => d.as_secs_f64(),
        None => -start.saturating_duration_since(at).as_secs_f64(),
    };
    (secs * rate as f64).round() as i64
}

/// Feed a player program: as fast as it takes it, from the start on.
fn write_out(mut to: std::process::ChildStdin, p: Playing, lead: Duration) {
    const RATE: u32 = 48000;
    // little on its way at once: what is written is soon heard
    #[cfg(target_os = "linux")]
    // SAFETY: a plain call on our own pipe; when it fails nothing changes.
    unsafe {
        use std::os::fd::AsRawFd;
        libc::fcntl(to.as_raw_fd(), libc::F_SETPIPE_SZ, 8192);
    }
    let start = loop {
        if lock(&p.ring.0).stop {
            return;
        }
        if let Some(s) = p.gate.start() {
            break s;
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    // pacat and the like begin to play as soon as they have their few
    // milliseconds: not before it is time
    let lead = if lead < Duration::from_millis(100) { Duration::from_millis(20) } else { lead };
    if let Some(at) = start.checked_sub(lead) {
        std::thread::sleep(at.saturating_duration_since(Instant::now()));
    }
    let mut bytes: Vec<u8> = vec![];
    loop {
        {
            let mut g = lock(&p.ring.0);
            while !g.stop && !g.done && g.buf.is_empty() {
                g = p.ring.1.wait_timeout(g, Duration::from_millis(50)).unwrap_or_else(|e| e.into_inner()).0;
            }
            if g.stop || (g.done && g.buf.is_empty()) {
                return;
            }
            // decoding fell behind: go on where the clock is
            // (what is written now is heard `lead` later)
            let late = position(start, Instant::now() + lead, RATE) - g.head;
            if late > RATE as i64 / 25 {
                g.skip(late);
            } else if late > -(RATE as i64) / 25 {
                p.gate.follow(late as f64 / RATE as f64, 0.02);
            }
            let n = g.buf.len().min(RATE as usize / 50);
            bytes.clear();
            for f in g.buf.drain(..n) {
                for s in f {
                    bytes.extend_from_slice(&((s * 32767.0) as i16).to_le_bytes());
                }
            }
            g.head += n as i64;
        }
        p.ring.1.notify_all();
        if to.write_all(&bytes).is_err() {
            return;
        }
    }
}

fn program(bin: &'static str, args: &'static [&'static str], lead_ms: u64) -> Option<Sink> {
    which(bin).then(|| Sink::Program { bin, args, lead: Duration::from_millis(lead_ms), child: None })
}

/// Make sure `sink` is one that works now.
#[cfg(target_os = "linux")]
fn open_sink(sink: &mut Option<Sink>) {
    if sink.is_none() {
        *sink = program("pacat", &["--format=s16le", "--rate=48000", "--channels=2", "--latency-msec=60", "--client-name=CamTux"], 60)
            .or_else(|| program("pw-cat", &["--playback", "--format", "s16", "--rate", "48000", "--channels", "2", "-"], 60))
            .or_else(|| program("aplay", &["-q", "-f", "S16_LE", "-r", "48000", "-c", "2"], 60));
    }
}

#[cfg(any(windows, target_os = "macos"))]
fn open_sink(sink: &mut Option<Sink>) {
    if let Some(Sink::Device(d)) = sink
        && d.current()
    {
        return;
    }
    *sink = None; // (closes the old device first)
    *sink = match device::Device::open() {
        Some(d) => Some(Sink::Device(d)),
        // ffplay (shipped next to ffmpeg on Windows), without a window
        None => ffplay(),
    };
}

#[cfg(any(windows, target_os = "macos"))]
fn ffplay() -> Option<Sink> {
    program("ffplay", &["-hide_banner", "-loglevel", "quiet", "-nodisp", "-autoexit", "-fflags", "nobuffer", "-f", "s16le", "-ar", "48000", "-ch_layout", "stereo", "-i", "-"], 150)
}

fn run(rx: Receiver<Wish>, mut open: impl FnMut(&mut Option<Sink>), lost: &AtomicBool, hungry: &AtomicBool) {
    let mut sink: Option<Sink> = None;
    let mut feed: Option<(Feed, Arc<Gate>, bool)> = None;
    // decoded in advance, for a sound card with this rate
    let mut ahead: Option<(Feed, Arc<Gate>, u32)> = None;
    loop {
        // while priming, look often; an idle sound card is let go after a bit
        let wait = match &feed {
            Some((_, _, false)) => Duration::from_millis(3),
            Some(_) => Duration::from_millis(500),
            None => Duration::from_secs(20),
        };
        match rx.recv_timeout(wait) {
            Ok(mut want) => {
                // only the newest wish counts (J J J …); a change belongs to
                // the playback before it
                while let Ok(w) = rx.try_recv() {
                    match (&mut want, w) {
                        (Wish::Play(_) | Wish::Ahead(_), Wish::Change(..)) => {}
                        // (both at once: that is playing)
                        (Wish::Ahead(j), Wish::Go) => {
                            let j = Job { parts: std::mem::take(&mut j.parts), gate: j.gate.clone() };
                            want = Wish::Play(j);
                        }
                        (Wish::Play(_), Wish::Go) => {}
                        (_, w) => want = w,
                    }
                }
                if let Wish::Change(parts, secs) = want {
                    if let (Some((f, gate, _)), Some(s)) = (&mut feed, &mut sink) {
                        let over = {
                            let g = lock(&f.ring.0);
                            g.done && g.buf.is_empty()
                        };
                        f.follow(parts, s.rate(), (secs * s.rate() as f64).round() as i64);
                        if over {
                            // (a program that played it has ended with it)
                            lock(&f.ring.0).done = false;
                            s.stop();
                            s.start(Playing { ring: f.ring.clone(), gate: gate.clone() });
                        }
                    } else {
                        lost.store(true, Ordering::SeqCst);
                    }
                    continue;
                }
                if let Wish::Go = want {
                    let Some((f, gate, rate)) = ahead.take() else { continue };
                    lost.store(false, Ordering::SeqCst);
                    hungry.store(false, Ordering::SeqCst);
                    open(&mut sink);
                    match &mut sink {
                        Some(s) if s.rate() == rate => {
                            s.start(Playing { ring: f.ring.clone(), gate: gate.clone() });
                            feed = Some((f, gate, false));
                        }
                        // (another sound card since then, with another rate:
                        // start again)
                        Some(_) => {
                            lost.store(true, Ordering::SeqCst);
                            gate.arrive("sound", Duration::ZERO);
                        }
                        None => gate.arrive("sound", Duration::ZERO),
                    }
                    continue;
                }
                if let Some(s) = &mut sink {
                    s.stop();
                }
                (feed, ahead) = (None, None);
                lost.store(false, Ordering::SeqCst);
                hungry.store(false, Ordering::SeqCst);
                if let Wish::Ahead(job) = want {
                    // (the sound card is let go again after a while)
                    open(&mut sink);
                    let rate = sink.as_ref().map_or(48000, |s| s.rate());
                    ahead = Some((Feed::start(job.parts, rate), job.gate, rate));
                } else if let Wish::Play(job) = want {
                    open(&mut sink);
                    match &mut sink {
                        Some(s) => {
                            let f = Feed::start(job.parts, s.rate());
                            s.start(Playing { ring: f.ring.clone(), gate: job.gate.clone() });
                            feed = Some((f, job.gate, false));
                        }
                        // no way to make a sound: the picture plays alone
                        None => job.gate.arrive("sound", Duration::ZERO),
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => match (&mut feed, &mut sink) {
                (Some((f, gate, ready)), Some(s)) if !*ready => {
                    if f.primed(s.rate()) {
                        gate.arrive("sound", s.lead());
                        *ready = true;
                    }
                }
                // the headphones were unplugged, or another output was
                // chosen: go on there, in step with the picture
                (Some((f, gate, true)), Some(s)) => {
                    let (done, empty) = {
                        let g = lock(&f.ring.0);
                        (g.done && g.buf.is_empty(), !g.done && g.buf.is_empty())
                    };
                    if empty && gate.start().is_some_and(|s| s.elapsed().as_secs_f64() > 0.5) {
                        hungry.store(true, Ordering::SeqCst);
                    }
                    if !s.works(done) {
                        let rate = s.rate();
                        s.stop();
                        sink = None;
                        open(&mut sink);
                        match &mut sink {
                            Some(s) if s.rate() == rate => s.start(Playing { ring: f.ring.clone(), gate: gate.clone() }),
                            // (this one plays at another rate)
                            Some(_) => lost.store(true, Ordering::SeqCst),
                            None => {}
                        }
                    }
                }
                // it had gone: is there one again?
                (Some(_), None) => {
                    open(&mut sink);
                    lost.store(sink.is_some(), Ordering::SeqCst);
                }
                (None, _) => sink = None,
                _ => {}
            },
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    if let Some(s) = &mut sink {
        s.stop();
    }
}

/// The sound card, through WASAPI (Windows) or CoreAudio (Mac).
#[cfg(any(windows, target_os = "macos"))]
mod device {
    use super::*;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{FromSample, SizedSample};

    /// Tests: what each buffer asked for (position, ring head, ring length, delay).
    #[cfg(test)]
    pub static ASKED: Mutex<Vec<(i64, i64, usize, Duration)>> = Mutex::new(vec![]);

    pub struct Device {
        pub rate: u32,
        name: String,
        pub now: Arc<Mutex<Option<Playing>>>,
        dead: Arc<AtomicBool>,
        _stream: cpal::Stream,
    }

    fn name(d: &cpal::Device) -> String {
        d.description().map(|x| x.name().to_string()).unwrap_or_default()
    }

    impl Device {
        pub fn open() -> Option<Self> {
            let dev = cpal::default_host().default_output_device()?;
            let sup = dev.default_output_config().ok()?;
            #[allow(unused_mut)]
            let mut cfg = sup.config();
            #[cfg(target_os = "macos")]
            if let cpal::SupportedBufferSize::Range { min, max } = sup.buffer_size() {
                cfg.buffer_size = cpal::BufferSize::Fixed((cfg.sample_rate / 40).clamp(*min, *max));
            }
            let now: Arc<Mutex<Option<Playing>>> = Default::default();
            let dead = Arc::new(AtomicBool::new(false));
            let (n, d) = (now.clone(), dead.clone());
            use cpal::SampleFormat as F;
            let stream = match sup.sample_format() {
                F::F32 => build::<f32>(&dev, &cfg, n, d),
                F::I16 => build::<i16>(&dev, &cfg, n, d),
                F::I32 => build::<i32>(&dev, &cfg, n, d),
                F::U8 => build::<u8>(&dev, &cfg, n, d),
                F::F64 => build::<f64>(&dev, &cfg, n, d),
                _ => None,
            }?;
            stream.play().ok()?;
            Some(Self { rate: cfg.sample_rate, name: name(&dev), now, dead, _stream: stream })
        }

        /// Still there, and still the output the system uses?
        pub fn current(&self) -> bool {
            !self.dead.load(Ordering::SeqCst) && cpal::default_host().default_output_device().is_some_and(|d| name(&d) == self.name)
        }
    }

    fn build<T: SizedSample + FromSample<f32>>(dev: &cpal::Device, cfg: &cpal::StreamConfig, now: Arc<Mutex<Option<Playing>>>, dead: Arc<AtomicBool>) -> Option<cpal::Stream> {
        let (ch, rate) = (cfg.channels.max(1) as usize, cfg.sample_rate);
        let mut mix: Vec<[f32; 2]> = vec![];
        dev.build_output_stream::<T, _, _>(
            *cfg,
            move |out: &mut [T], info| {
                mix.clear();
                mix.resize(out.len() / ch, [0.0; 2]);
                let p = lock(&now).clone();
                if let Some(p) = p
                    && let Some(start) = p.gate.start()
                {
                    // when this buffer will be heard
                    let ts = info.timestamp();
                    let ahead = ts.playback.duration_since(ts.callback);
                    let heard = Instant::now() + ahead.min(Duration::from_millis(500));
                    let mut ring = lock(&p.ring.0);
                    #[cfg(test)]
                    lock(&ASKED).push((position(start, heard, rate), ring.head, ring.buf.len(), ahead));
                    let off = ring.fill(&mut mix, position(start, heard, rate), rate as i64 / 25);
                    drop(ring);
                    if let Some(off) = off {
                        p.gate.follow(off as f64 / rate as f64, mix.len() as f64 / rate as f64);
                    }
                    p.ring.1.notify_all();
                }
                for (o, s) in out.chunks_mut(ch).zip(&mix) {
                    match o {
                        [m] => *m = T::from_sample((s[0] + s[1]) * 0.5),
                        [l, r, rest @ ..] => {
                            *l = T::from_sample(s[0]);
                            *r = T::from_sample(s[1]);
                            rest.fill(T::from_sample(0.0));
                        }
                        [] => {}
                    }
                }
            },
            move |e| {
                // (these are remarks: the sound goes on)
                use cpal::ErrorKind as K;
                if !matches!(e.kind(), K::RealtimeDenied | K::Xrun | K::DeviceChanged) {
                    dead.store(true, Ordering::SeqCst);
                }
            },
            None,
        )
        .ok()
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// The sound of a mix, as it is made for playback.
    pub fn decoded(graph: AudioGraph, secs: f64, rate: u32) -> Vec<[f32; 2]> {
        let f = Feed::start(vec![Part { graph, secs }], rate);
        let t = Instant::now();
        while !f.primed(rate) || !lock(&f.ring.0).done {
            assert!(t.elapsed().as_secs() < 20);
            std::thread::sleep(Duration::from_millis(5));
        }
        lock(&f.ring.0).buf.iter().copied().collect()
    }

    /// A player that writes down what would be heard, and when.
    pub fn listening() -> (Player, Heard) {
        let log = Heard::default();
        let l = log.clone();
        (Player::with(move |s| *s = Some(Sink::Test(l.clone()))), log)
    }

    fn ring(n: usize) -> Ring {
        Ring { buf: (0..n).map(|i| [i as f32; 2]).collect(), ..Default::default() }
    }

    #[test]
    fn sound_follows_the_clock() {
        let first = |o: &[[f32; 2]]| o.iter().map(|f| f[0]).collect::<Vec<_>>();
        // before the start: silence, then exactly the first sample
        let mut r = ring(100);
        let mut o = [[9.0; 2]; 6];
        r.fill(&mut o, -4, 10);
        assert_eq!(first(&o), [0.0, 0.0, 0.0, 0.0, 0.0, 1.0]);
        // small differences are left alone
        r.fill(&mut o, 7, 10);
        assert_eq!(first(&o), [2.0, 3.0, 4.0, 5.0, 6.0, 7.0]);
        // fallen behind: skips to where the clock is
        r.fill(&mut o, 50, 10);
        assert_eq!(first(&o), [50.0, 51.0, 52.0, 53.0, 54.0, 55.0]);
        // ahead: waits
        r.fill(&mut o, 40, 10);
        assert_eq!(first(&o), [0.0; 6]);
        assert_eq!(r.head, 56);
        // runs dry: silence, and no lost place
        let mut r = ring(3);
        r.fill(&mut o, 0, 10);
        assert_eq!(first(&o), [0.0, 1.0, 2.0, 0.0, 0.0, 0.0]);
        assert_eq!(r.head, 3);
    }

    /// A sound card whose clock isn't quite the computer's (all of them): the
    /// clock goes along with it, and no sound is left out or stretched.
    #[test]
    fn the_sound_card_leads_the_clock() {
        for card in [1.0f64, 0.998, 1.002] {
            let gate = Gate::new(1);
            gate.arrive("one", Duration::ZERO);
            let from = gate.start().unwrap();
            let mut r = ring(48000 * 60);
            let mut o = vec![[0.0; 2]; 480];
            let (mut worst, mut last) = (0.0f64, 0.0f32);
            // half a minute, 10 ms of sound at a time
            for i in 0..3000 {
                let at = from + Duration::from_secs_f64(i as f64 * 0.01 / card);
                let want = position(gate.start().unwrap(), at, 48000);
                let off = r.fill(&mut o, want, 48000 / 25).expect("never far off");
                gate.follow(off as f64 / 48000.0, 0.01);
                if i > 0 {
                    assert_eq!(o[0][0], last + 1.0, "a piece of sound is missing at {i} (card {card})");
                }
                last = o[479][0];
                // what the picture is drawn for, against what is heard
                if i > 300 {
                    let clock = at.saturating_duration_since(gate.start().unwrap()).as_secs_f64();
                    worst = worst.max((clock - i as f64 * 0.01).abs());
                }
            }
            assert!(worst < 0.012, "card {card}: {worst}");
        }
    }

    #[test]
    fn the_gate_waits_for_everyone() {
        let g = Gate::new(2);
        g.arrive("one", Duration::from_millis(50));
        assert!(g.start().is_none());
        g.arrive("one", Duration::ZERO);
        let s = g.start().unwrap();
        assert!(s > Instant::now() + Duration::from_millis(30));
        g.force();
        g.arrive("one", Duration::ZERO);
        assert_eq!(g.start(), Some(s), "the start is fixed once known");
        let g = Gate::new(2);
        g.force();
        assert!(g.start().is_some());
    }

    /// Issue #4: picture, sound and annotations start together and stay
    /// together, in a timeline with many clips.
    #[test]
    fn everything_plays_in_step() {
        use crate::model::*;
        let dir = std::env::temp_dir().join(format!("camtux-instep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // white and a tone from 2 s to 3 s, black and silence around it
        let v = dir.join("flash.mp4");
        let ok = media::ffmpeg()
            .args(["-y", "-f", "lavfi", "-i", "color=black:s=1920x1080:r=60:d=8,geq=lum='if(between(T,2,3),235,16)':cb=128:cr=128:enable='between(t,1.9,3.1)'"])
            .args(["-f", "lavfi", "-i", "aevalsrc='if(between(t,2,3),0.5*sin(2*PI*440*t),0)':s=48000:d=8"])
            .args(["-c:v", "libx264", "-preset", "ultrafast", "-g", "250", "-pix_fmt", "yuv420p", "-c:a", "aac"])
            .arg(&v)
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            return;
        }
        let mut p = Project { width: 1920, height: 1080, fps: 30, ..Default::default() };
        let id = p.new_id();
        p.media.push(media::probe(&v, id).unwrap());
        let c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 8.0);
        p.tracks[0].clips.push(c);
        // a second copy in the corner, and the rest of the project: 40 more
        // clips with sound after this part
        let mut c = p.make_clip(ClipContent::Media { media_id: id }, 0.5, 6.0);
        c.src_in = 0.5;
        c.volume = 0.0;
        c.xform = Xform { cx: 1700.0, cy: 950.0, scale: 0.2, rotation: 0.0 };
        p.tracks[1].clips.push(c);
        for i in 0..40 {
            let mut c = p.make_clip(ClipContent::Media { media_id: id }, 20.0 + i as f64 * 5.0, 4.0);
            c.src_in = 1.0;
            p.tracks[0].clips.push(c);
        }
        // a red box that appears at 2.0 with a reveal of 0.5 s
        let ti = p.add_track();
        let mut b = p.make_clip(ClipContent::Shape(ShapeAnn { fill: [255, 0, 0, 255], ..ShapeAnn::new(ShapeKind::Rectangle) }), 2.0, 2.0);
        b.xform = Xform { cx: 300.0, cy: 300.0, scale: 1.0, rotation: 0.0 };
        p.place_clip(b, ti);
        crate::proxy::request(&v);
        let _ = crate::proxy::wait_ready(&v, Duration::from_secs(60));

        let (player, heard) = listening();
        let mut audio = crate::export::AudioPreview::with_player(player);
        let w = crate::preview::PreviewWorker::new(|| {});
        for from in [0.9, 1.5] {
            lock(&heard).clear();
            let asked = Instant::now();
            let gate = Gate::new(2);
            audio.start(&p, from, &gate);
            w.play(Arc::new(p.clone()), from, gate.clone(), 1280);
            let start = loop {
                if let Some(s) = gate.start() {
                    break s;
                }
                assert!(asked.elapsed().as_secs() < 10, "never got ready");
                std::thread::sleep(Duration::from_millis(1));
            };
            let ready = start.saturating_duration_since(asked).as_secs_f64();
            let (mut last, mut white, mut red, mut lag, mut n) = (0, None, None, 0.0f64, 0);
            while start.elapsed().as_secs_f64() < 4.4 - from {
                {
                    let l = lock(&w.latest);
                    if let Some(f) = l.as_ref()
                        && f.serial > last
                    {
                        last = f.serial;
                        let el = start.elapsed().as_secs_f64();
                        let px = |x: f32, y: f32| {
                            let i = ((y * f.h as f32) as usize * f.w as usize + (x * f.w as f32) as usize) * 4;
                            [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]]
                        };
                        if el > 0.0 {
                            n += 1;
                            lag = lag.max(from + el - f.t);
                            if white.is_none() && px(0.5, 0.5)[1] > 200 {
                                white = Some(from + el);
                            }
                            let r = px(300.0 / 1920.0, 300.0 / 1080.0);
                            if red.is_none() && r[0] > 200 && r[1] < 60 {
                                red = Some(from + el);
                            }
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            let l = lock(&heard).clone();
            // (where the clock has gone with the sound)
            let start = gate.start().unwrap_or(start);
            let at = |i: usize| from + l[i].0.saturating_duration_since(start).as_secs_f64();
            let on = l.iter().position(|s| s.1.abs() > 0.1).expect("a tone");
            let off = l.iter().rposition(|s| s.1.abs() > 0.1).unwrap();
            let gap = l[on..off].chunks(480).filter(|c| c.iter().all(|s| s.1.abs() < 0.01)).count();
            eprintln!("SYNC from {from}: ready in {:.0} ms; at 2.000 s: tone {:.3}, video {:.3}, box {:.3}; tone ends {:.3}; pictures at most {:.0} ms late, {:.0}/s", ready * 1000.0, at(on), white.unwrap_or(-1.0), red.unwrap_or(-1.0), at(off), lag * 1000.0, n as f64 / (4.4 - from));
            // (a virtual Mac that runs other tests meanwhile can be far too
            // slow; there it counts when the test has it for itself)
            let busy = cfg!(target_os = "macos") && std::env::var_os("CAMTUX_SOUND_TEST").is_none();
            let near = if busy { 0.2 } else { 0.06 };
            assert!((at(on) - 2.0).abs() < near, "tone at {}", at(on));
            assert!((at(off) - 3.0).abs() < near, "tone until {}", at(off));
            assert_eq!(gap, 0, "holes in the sound");
            for (what, t) in [("video", white), ("box", red)] {
                let t = t.unwrap_or_else(|| panic!("no {what}"));
                let most = if busy { 2.0 } else { 0.15 };
                assert!((-0.09..most).contains(&(t - 2.0)), "{what} at {t}");
            }
        }
        audio.stop();
        w.stop();
        // a video too heavy for this computer lags; the box doesn't
        let big = dir.join("big.mp4");
        let ok = media::ffmpeg()
            .args(["-y", "-f", "lavfi", "-i", "nullsrc=s=3840x2160:r=60:d=5,geq=random(1)*255:128:128", "-frames:v", "20"])
            .args(["-c:v", "libx264", "-preset", "ultrafast", "-qp", "20", "-pix_fmt", "yuv420p"])
            .arg(dir.join("noise.mp4"))
            .status()
            .is_ok_and(|s| s.success())
            && media::ffmpeg().args(["-y", "-stream_loop", "14", "-i"]).arg(dir.join("noise.mp4")).args(["-c", "copy"]).arg(&big).status().is_ok_and(|s| s.success());
        assert!(ok);
        let mut q = p.clone();
        q.media[0] = media::probe(&big, id).unwrap();
        let gate = Gate::new(1);
        w.play(Arc::new(q), 1.0, gate.clone(), 1280);
        let t0 = Instant::now();
        while gate.start().is_none() && t0.elapsed().as_secs() < 30 {
            std::thread::sleep(Duration::from_millis(2));
        }
        let start = gate.start().expect("ready");
        let (mut red, mut n, mut last) = (None, 0, 0);
        while start.elapsed().as_secs_f64() < 2.5 {
            if let Some(f) = lock(&w.latest).as_ref()
                && f.serial > last
            {
                last = f.serial;
                n += 1;
                let i = ((300.0 / 1080.0 * f.h as f32) as usize * f.w as usize + (300.0 / 1920.0 * f.w as f32) as usize) * 4;
                if red.is_none() && f.rgba[i] > 200 && f.rgba[i + 1] < 60 && f.rgba[i + 2] < 60 {
                    red = Some(1.0 + start.elapsed().as_secs_f64());
                }
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        eprintln!("SYNC heavy video: box at {:.3} s, {:.0} pictures/s", red.unwrap_or(-1.0), n as f64 / 2.5);
        assert!((red.expect("box") - 2.0).abs() < if cfg!(windows) { 0.4 } else { 0.25 }, "a slow video held up the box: {red:?}");
        w.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The real sound card: play a tone and record what comes out of it.
    /// (CAMTUX_SOUND_TEST: needs a sound card, a virtual one will do.)
    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn the_sound_card_plays_in_step() {
        use crate::model::*;
        use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
        if std::env::var_os("CAMTUX_SOUND_TEST").is_none() {
            return;
        }
        let _one = lock(&LOUD);
        let dir = std::env::temp_dir().join(format!("camtux-card-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("tone.wav");
        assert!(media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "aevalsrc='if(between(t,1,2),0.5*sin(2*PI*440*t),0)':s=48000:d=4"]).arg(&f).status().is_ok_and(|s| s.success()));
        let mut p = Project::default();
        let id = p.new_id();
        p.media.push(media::probe(&f, id).unwrap());
        let c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 4.0);
        p.tracks[0].clips.push(c);

        // record the output, noting when each buffer came: as loopback, and
        // from the other end of a virtual cable if there is one
        let host = cpal::default_host();
        let dev = host.default_output_device().expect("a sound card");
        let nm = |d: &cpal::Device| d.description().map(|d| d.name().to_string()).unwrap_or_default();
        let listen = |dev: &cpal::Device, sup: cpal::SupportedStreamConfig| {
            eprintln!("SOUND listening on {:?}, {:?}", nm(dev), sup);
            let cfg = sup.config();
            let (ch, rate) = (cfg.channels as usize, cfg.sample_rate as f64);
            let log = Heard::default();
            let l2 = log.clone();
            assert_eq!(sup.sample_format(), cpal::SampleFormat::F32);
            let rec = dev.build_input_stream::<f32, _, _>(
                cfg,
                move |d: &[f32], _| {
                    let now = Instant::now();
                    let n = d.len() / ch;
                    let mut l = lock(&l2);
                    for (i, f) in d.chunks(ch).enumerate() {
                        l.push((now - Duration::from_secs_f64((n - i) as f64 / rate), f[0]));
                    }
                },
                |e| eprintln!("SOUND rec error {e}"),
                None,
            );
            let rec = rec.and_then(|r| r.play().map(|()| r));
            if let Err(e) = &rec {
                eprintln!("SOUND can't listen: {e}");
            }
            (rec.ok(), log)
        };
        let mut ears = vec![];
        if let Ok(c) = dev.default_output_config() {
            ears.push(("loopback", listen(&dev, c)));
        }
        if let Some(d) = host.default_input_device()
            && let Ok(c) = d.default_input_config()
        {
            ears.push(("cable", listen(&d, c)));
        }
        let mut bad = vec![];
        let mut check = |name: &str, player: Player, most: f64| {
            let mut a = crate::export::AudioPreview::with_player(player);
            for turn in 1..=3 {
                for e in &ears {
                    lock(&e.1.1).clear();
                }
                let gate = Gate::new(1);
                let asked = Instant::now();
                a.start(&p, 0.0, &gate);
                while gate.start().is_none() && asked.elapsed().as_secs() < 10 {
                    std::thread::sleep(Duration::from_millis(1));
                }
                let start = gate.start().expect("never ready");
                std::thread::sleep(Duration::from_millis(3000));
                a.stop();
                {
                    let mut a = lock(&device::ASKED);
                    eprintln!("SOUND   {} buffers asked for; first {:?}, later {:?}", a.len(), a.first(), a.get(150));
                    a.clear();
                }
                let mut good = false;
                for (ear, (_, log)) in &ears {
                    let l = lock(log).clone();
                    let peak = l.iter().fold(0.0f32, |m, s| m.max(s.1.abs()));
                    let at = |s: Option<&(Instant, f32)>| s.map(|s| s.0.saturating_duration_since(start).as_secs_f64()).unwrap_or(-1.0);
                    let (on, off) = (at(l.iter().find(|s| s.1.abs() > 0.05)), at(l.iter().rev().find(|s| s.1.abs() > 0.05)));
                    eprintln!("SOUND {name} #{turn} {ear}: ready in {:.0} ms, tone 1.000-2.000 heard {on:.3}-{off:.3} ({} samples, peak {peak:.3})", start.saturating_duration_since(asked).as_secs_f64() * 1000.0, l.len());
                    good |= (on - 1.0).abs() < most && (off - 2.0).abs() < most;
                }
                if !good {
                    bad.push(format!("{name} #{turn}"));
                }
            }
        };
        check("sound card", Player::new(), 0.08);
        // (the Mac package has no ffplay)
        if crate::media::tool_available("ffplay") {
            check("ffplay", Player::with(|s| if s.is_none() { *s = ffplay() }), 0.6);
        }
        assert!(bad.is_empty(), "not heard on time: {bad:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An edit while it plays: no gap, and from the moment asked for the new
    /// sound, at the right place.
    #[test]
    fn an_edit_changes_the_sound_without_a_gap() {
        let dir = std::env::temp_dir().join(format!("camtux-change-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut p = crate::model::Project::default();
        // the value says which moment of which sound it is
        for (n, e) in [(1, "0.1+t/40"), (2, "-0.1-t/40")] {
            let wav = dir.join(format!("{n}.wav"));
            assert!(media::ffmpeg().args(["-y", "-f", "lavfi", "-i", &format!("aevalsrc={e}|{e}:d=8:s=48000"), "-c:a", "pcm_s16le"]).arg(&wav).status().unwrap().success());
            p.media.push(media::probe(&wav, n).unwrap());
        }
        let with = |m: u64| {
            let mut q = p.clone();
            let c = q.make_clip(crate::model::ClipContent::Media { media_id: m }, 0.0, 8.0);
            q.tracks[0].clips.push(c);
            q
        };
        let heard = Heard::default();
        let h = heard.clone();
        let mut out = crate::export::AudioPreview::with_player(Player::with(move |s| {
            if s.is_none() {
                *s = Some(Sink::Test(h.clone()));
            }
        }));
        let gate = Gate::new(1);
        out.start(&with(1), 1.0, &gate);
        let t0 = Instant::now();
        while gate.start().is_none() && t0.elapsed().as_secs() < 10 {
            std::thread::sleep(Duration::from_millis(5));
        }
        let start = gate.start().unwrap();
        std::thread::sleep(Duration::from_millis(1000));
        assert!(out.change(&with(2), 1.0, start.elapsed().as_secs_f64()));
        std::thread::sleep(Duration::from_millis(2500));
        out.stop();
        let l = lock(&heard).clone();
        let l: Vec<_> = l.into_iter().filter(|x| x.0 >= start + Duration::from_millis(50)).collect();
        let silent = l.iter().filter(|x| x.1.abs() < 0.05).count();
        assert!(silent < 480, "{silent} silent samples of {}", l.len());
        let turn = l.iter().position(|x| x.1 < 0.0).expect("the new sound");
        let at = (l[turn].0 - start).as_secs_f64();
        assert!((1.0..3.0).contains(&at), "changed at {at}");
        assert!(l[turn..].iter().all(|x| x.1 < 0.0), "it went back");
        let gave = gate.start().unwrap().saturating_duration_since(start).as_secs_f64();
        for x in l.iter().step_by(4000) {
            let (is, should) = ((x.1.abs() as f64 - 0.1) * 40.0 - 1.0, x.0.saturating_duration_since(start).as_secs_f64());
            // (on a busy computer this test's "sound card" is late, and the
            // clock goes along with it)
            assert!((-0.08 - gave.max(0.0)..0.08).contains(&(is - should)), "heard {is:.3} at {should:.3}, the clock gave way {gave:.3}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Headphones pulled out in the middle: the sound goes on somewhere else,
    /// at the right place.
    #[test]
    fn another_sound_card_takes_over() {
        let dir = std::env::temp_dir().join(format!("camtux-unplug-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("t.wav");
        assert!(media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "aevalsrc=t/8|t/8:d=4:s=48000", "-c:a", "pcm_s16le"]).arg(&wav).status().unwrap().success());
        let (first, second) = (Heard::default(), Heard::default());
        let (a, b) = (first.clone(), second.clone());
        let broken = Instant::now() + Duration::from_millis(1500);
        let mut n = 0;
        let player = Player::with(move |s| {
            if s.is_none() {
                n += 1;
                *s = Some(if n == 1 { Sink::Breaks(a.clone(), broken) } else { Sink::Test(b.clone()) });
            }
        });
        let mut p = crate::model::Project::default();
        let m = media::probe(&wav, 1).unwrap();
        p.media.push(m);
        let c = p.make_clip(crate::model::ClipContent::Media { media_id: 1 }, 0.0, 4.0);
        p.tracks[0].clips.push(c);
        let gate = Gate::new(1);
        let mut out = crate::export::AudioPreview::with_player(player);
        out.start(&p, 0.0, &gate);
        std::thread::sleep(Duration::from_millis(3000));
        let start = gate.start().expect("never started");
        assert!(!out.lost());
        out.stop();
        let l = lock(&second).clone();
        // (a virtual Mac sleeps far longer than it is asked to)
        assert!(l.len() > if cfg!(target_os = "macos") { 4800 } else { 24000 }, "only {} samples on the second one", l.len());
        // the value says which moment of the sound it is
        let (at, v) = l[l.len() / 2];
        let (is, should) = (v as f64 * 8.0, at.saturating_duration_since(start).as_secs_f64());
        assert!((is - should).abs() < 0.08, "heard {is:.3} at {should:.3}");
        assert!(!lock(&first).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
