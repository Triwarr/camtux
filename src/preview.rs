//! Background threads that render preview frames so the UI never blocks on
//! video decoding.
//!
//! One thread answers at once, from preview copies of the videos where they
//! exist (see [`crate::proxy`]). When the playhead then rests somewhere, a
//! second one draws the same moment from the originals at full quality and
//! replaces the picture; it never holds up the first.

use crate::model::Project;
use crate::player::Gate;
use crate::render::{GiveUp, Renderer};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct Frame {
    #[allow(dead_code)]
    pub t: f64,
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
    pub serial: u64,
}

enum Req {
    Still { project: Arc<Project>, t: f64, width: u32, asked: u64 },
    Play { project: Arc<Project>, t0: f64, gate: Arc<Gate>, width: u32, asked: u64 },
    /// Get ready to play from there, without showing anything; and: play it,
    /// or let go of it.
    Ahead { project: Arc<Project>, t0: f64, gate: Arc<Gate>, width: u32, asked: u64 },
    Go { project: Arc<Project>, t0: f64, gate: Arc<Gate>, width: u32, asked: u64 },
    LetGo,
    /// Close every file.
    Close,
    /// An edit while playing: go on with this version.
    Update(Arc<Project>),
    Stop(u64),
}

/// The playhead has to rest this long before the picture is drawn again from
/// the originals.
const REST: Duration = Duration::from_millis(180);
/// Playback is drawn at most this wide (the graphics card scales it up).
const PLAY_W: u32 = 1280;
const PLAY_MIN_W: u32 = 480;

/// Counts what the editor asks for, so that a picture that takes long can be
/// given up once it isn't wanted any more.
#[derive(Clone, Default)]
struct Asked {
    /// Everything.
    any: Arc<AtomicU64>,
    /// Starting and stopping only.
    switch: Arc<AtomicU64>,
    /// The start that was made ready in advance.
    go: Arc<AtomicU64>,
}

impl Asked {
    /// Called off at once by a start or stop; by another still picture only
    /// after a while (while scrubbing, a picture now and then beats none).
    fn give_up_still(&self, asked: u64) -> GiveUp {
        const LONG: Duration = Duration::from_millis(1500);
        let (me, switch, from) = (self.clone(), self.switch.load(Ordering::SeqCst), Instant::now());
        Arc::new(move || me.switch.load(Ordering::SeqCst) != switch || (me.any.load(Ordering::SeqCst) != asked && from.elapsed() > LONG))
    }
    /// Has nothing been started or stopped since?
    fn is_newest_switch(&self, asked: u64) -> bool {
        self.any.load(Ordering::SeqCst) == asked
    }
    /// Called off by anything newer.
    fn give_up(&self, asked: u64) -> GiveUp {
        let me = self.clone();
        Arc::new(move || me.any.load(Ordering::SeqCst) != asked)
    }
    /// Called off by anything newer, except by the start it is meant for.
    fn give_up_ahead(&self, asked: u64) -> GiveUp {
        let me = self.clone();
        Arc::new(move || {
            let now = me.any.load(Ordering::SeqCst);
            now != asked && now != me.go.load(Ordering::SeqCst)
        })
    }
    fn next(&self, switch: bool) -> u64 {
        if switch {
            self.switch.fetch_add(1, Ordering::SeqCst);
        }
        self.any.fetch_add(1, Ordering::SeqCst) + 1
    }
}

pub struct PreviewWorker {
    tx: Sender<Req>,
    asked: Asked,
    late: Arc<AtomicU32>,
    /// The last request that has been dealt with.
    answered: Arc<AtomicU64>,
    pub latest: Arc<Mutex<Option<Frame>>>,
}

/// Where both threads put their pictures.
#[derive(Clone)]
struct Out {
    latest: Arc<Mutex<Option<Frame>>>,
    serial: Arc<AtomicU64>,
    /// Counts requests: a picture for an older one isn't shown any more.
    current: Arc<AtomicU64>,
    repaint: Arc<dyn Fn() + Send + Sync>,
}

impl Out {
    fn publish(&self, pm: tiny_skia::Pixmap, t: f64, req: u64) {
        if let Ok(mut l) = self.latest.lock() {
            if self.current.load(Ordering::SeqCst) != req {
                return;
            }
            let serial = self.serial.fetch_add(1, Ordering::SeqCst) + 1;
            *l = Some(Frame { t, w: pm.width(), h: pm.height(), rgba: pm.take(), serial });
        }
        (self.repaint)();
    }
}

impl PreviewWorker {
    pub fn new(repaint: impl Fn() + Send + Sync + 'static) -> Self {
        let (tx, rx) = channel();
        let latest = Arc::new(Mutex::new(None));
        let out = Out { latest: latest.clone(), serial: Default::default(), current: Default::default(), repaint: Arc::new(repaint) };
        let (rtx, rrx) = channel();
        let asked = Asked::default();
        let (o2, a1, a2) = (out.clone(), asked.clone(), asked.clone());
        std::thread::spawn(move || refiner(rrx, o2, a1));
        let late: Arc<AtomicU32> = Default::default();
        let l = late.clone();
        let answered: Arc<AtomicU64> = Default::default();
        let ans = answered.clone();
        std::thread::spawn(move || worker(rx, rtx, out, a2, l, ans));
        Self { tx, asked, late, answered, latest }
    }
    /// Tests: how much has been asked for.
    #[cfg(test)]
    pub fn requests(&self) -> u64 {
        self.asked.any.load(Ordering::SeqCst)
    }
    /// Is a picture that was asked for still on its way?
    pub fn waiting(&self) -> bool {
        self.answered.load(Ordering::SeqCst) != self.asked.any.load(Ordering::SeqCst)
    }
    /// For how many seconds playback has been waiting for a video that
    /// hasn't begun to come.
    pub fn late(&self) -> f64 {
        self.late.load(Ordering::SeqCst) as f64 / 1000.0
    }
    pub fn still(&self, project: Arc<Project>, t: f64, width: u32) {
        let _ = self.tx.send(Req::Still { project, t, width, asked: self.asked.next(false) });
    }
    /// Play from `t0`, from the gate's start on (the first picture is one of
    /// the things it waits for).
    pub fn play(&self, project: Arc<Project>, t0: f64, gate: Arc<Gate>, width: u32) {
        self.late.store(0, Ordering::SeqCst);
        let _ = self.tx.send(Req::Play { project, t0, gate, width, asked: self.asked.next(true) });
    }
    /// Open the videos for playing from `t0`, before anyone has asked to
    /// play. What is on screen stays; anything else that is asked for comes
    /// first and ends it.
    pub fn ahead(&self, project: Arc<Project>, t0: f64, gate: Arc<Gate>, width: u32) {
        let _ = self.tx.send(Req::Ahead { project, t0, gate, width, asked: self.asked.any.load(Ordering::SeqCst) });
    }
    /// Now play what `ahead` made ready.
    pub fn go(&self, project: Arc<Project>, t0: f64, gate: Arc<Gate>, width: u32) {
        self.late.store(0, Ordering::SeqCst);
        self.asked.go.store(self.asked.any.load(Ordering::SeqCst) + 1, Ordering::SeqCst);
        let _ = self.tx.send(Req::Go { project, t0, gate, width, asked: self.asked.next(true) });
    }
    pub fn let_go(&self) {
        let _ = self.tx.send(Req::LetGo);
    }
    /// Close all files. (The next picture opens them again.)
    pub fn close(&self) {
        let _ = self.tx.send(Req::Close);
    }
    pub fn update(&self, project: Arc<Project>) {
        let _ = self.tx.send(Req::Update(project));
    }
    pub fn stop(&self) {
        let _ = self.tx.send(Req::Stop(self.asked.next(true)));
    }
}

/// Render, turning a panic into "no frame" and a fresh renderer instead of a
/// dead preview thread.
fn safe_render(r: &mut Renderer, p: &Project, t: f64, w: u32) -> Option<tiny_skia::Pixmap> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| r.render(p, t, w))) {
        Ok(pm) => Some(pm),
        Err(_) => {
            *r = if r.preview { Renderer::for_preview(r.playing) } else { Renderer::new(false) };
            None
        }
    }
}

/// How long it takes from a finished picture until it is on the screen, about:
/// the window picks it up with its next frame, and the graphics card and the
/// desktop each hold on to one.
const SHOWN_AFTER: f64 = 0.034;

/// A moment to draw again from the originals.
struct Refine {
    project: Arc<Project>,
    t: f64,
    width: u32,
    req: u64,
    asked: u64,
}

fn refiner(rx: Receiver<Refine>, out: Out, asked: Asked) {
    let mut r = Renderer::new(false);
    loop {
        // the newest request only; after a while without any, let go of the
        // decoders
        let mut job = match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(j) => j,
            Err(RecvTimeoutError::Timeout) => {
                r = Renderer::new(false);
                match rx.recv() {
                    Ok(j) => j,
                    Err(_) => return,
                }
            }
            Err(RecvTimeoutError::Disconnected) => return,
        };
        while let Ok(j) = rx.try_recv() {
            job = j;
        }
        if out.current.load(Ordering::SeqCst) != job.req {
            continue;
        }
        r.can_give_up(Some(asked.give_up(job.asked)));
        if let Some(pm) = safe_render(&mut r, &job.project, job.t, job.width)
            && !r.gave_up()
        {
            out.publish(pm, job.t, job.req);
        }
    }
}

/// Picks the size playback is drawn at: smaller when frames take longer than
/// there is time for, bigger again when there is time to spare.
struct Pace {
    width: u32,
    /// Smoothed time per frame, and how many it is based on.
    avg: f64,
    n: u32,
    /// This many quick frames before it gets bigger again (more each time
    /// that turned out too much), and whether the last change was that.
    patience: u32,
    grew: bool,
}

impl Pace {
    fn new(width: u32) -> Self {
        Self { width, avg: 0.0, n: 0, patience: 60, grew: false }
    }
    /// A frame took `secs`; returns whether the size changed.
    fn took(&mut self, secs: f64, budget: f64) -> bool {
        self.n += 1;
        if self.n <= 3 {
            return false; // decoders starting up
        }
        self.avg = if self.n == 4 { secs } else { self.avg * 0.85 + secs * 0.15 };
        if self.n > 15 && self.avg > budget * 0.95 && self.width > PLAY_MIN_W {
            self.width = (self.width * 3 / 4).max(PLAY_MIN_W) & !1;
            self.n = 3;
            if std::mem::take(&mut self.grew) {
                self.patience = (self.patience * 4).min(3600);
            }
            return true;
        }
        if self.n > self.patience && self.avg < budget * 0.45 && self.width < PLAY_W {
            self.width = (self.width * 4 / 3 + 2).min(PLAY_W) & !1;
            self.n = 3;
            self.grew = true;
            return true;
        }
        false
    }
}

fn worker(rx: Receiver<Req>, refine: Sender<Refine>, out: Out, asked: Asked, late: Arc<AtomicU32>, answered: Arc<AtomicU64>) {
    let mut still_r = Renderer::for_preview(false);
    let mut play_r = Renderer::for_preview(true);
    let mut playing: Option<(Arc<Project>, f64, Arc<Gate>)> = None;
    let mut play_no = 0;
    // the first picture is drawn and reported
    let mut primed = false;
    // it is only made ready: nobody has asked to play yet
    let mut quiet = false;
    // (kept between playbacks: the machine doesn't get faster by pausing)
    let mut pace = Pace::new(PLAY_W);
    let mut limit = PLAY_W;
    // how long drawing a picture takes, on average
    let mut draw = 0.0f64;
    // what is on screen from preview copies, waiting to be drawn properly
    let mut rest: Option<Refine> = None;
    let mut req_no = 0u64;
    loop {
        // gather the most recent request
        let mut req = None;
        if playing.is_none() || (quiet && primed) {
            match &rest {
                Some(_) => match rx.recv_timeout(REST) {
                    Ok(r) => req = Some(r),
                    Err(RecvTimeoutError::Timeout) => {
                        if let Some(r) = rest.take() {
                            let _ = refine.send(r);
                        }
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                },
                None => match rx.recv() {
                    Ok(r) => req = Some(r),
                    Err(_) => return,
                },
            }
        }
        loop {
            match rx.try_recv() {
                // (an edit doesn't replace the request to play)
                Ok(Req::Update(p)) => match &mut req {
                    Some(Req::Play { project, .. } | Req::Ahead { project, .. } | Req::Go { project, .. }) => *project = p,
                    None => {
                        if let Some(pl) = &mut playing {
                            pl.0 = p;
                        }
                    }
                    _ => {}
                },
                Ok(Req::LetGo) if req.as_ref().is_some_and(|r| !matches!(r, Req::Ahead { .. })) => {}
                Ok(r) => req = Some(r),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        // (getting ready changes nothing about what is on screen)
        if req.as_ref().is_some_and(|r| !matches!(r, Req::Ahead { .. } | Req::LetGo | Req::Close)) {
            rest = None;
            req_no += 1;
            // under the lock, so an older picture can't slip in after this
            let _l = out.latest.lock();
            out.current.store(req_no, Ordering::SeqCst);
        }
        // what was made ready is there: play it (otherwise: from the start)
        if let Some(Req::Go { project, t0, gate, width, asked: no }) = req {
            if quiet && let Some(pl) = playing.as_mut().filter(|pl| Arc::ptr_eq(&pl.2, &gate)) {
                pl.0 = project;
                (play_no, quiet) = (no, false);
                pace.n = 0;
                still_r.rest();
                req = None;
            } else {
                req = Some(Req::Play { project, t0, gate, width, asked: no });
            }
        }
        match req {
            Some(Req::Still { project, t, width, asked: no }) => {
                quiet = false;
                if playing.take().is_some() {
                    play_r.rest();
                }
                // with preview copies: quick now, exact when it rests
                let quick = project.tracks.iter().filter(|tr| !tr.hidden).flat_map(|tr| tr.clips.iter()).filter(|c| c.active_at(t) && !c.hide_video).any(|c| {
                    c.media_id().and_then(|id| project.media(id)).is_some_and(|m| m.kind == crate::model::MediaKind::Video && crate::proxy::ready(&m.path).is_some())
                });
                let w = if quick { width.min(PLAY_W) } else { width };
                still_r.can_give_up(Some(asked.give_up_still(no)));
                if let Some(pm) = safe_render(&mut still_r, &project, t, w)
                    && !still_r.gave_up()
                {
                    out.publish(pm, t, req_no);
                }
                answered.store(no, Ordering::SeqCst);
                if quick {
                    rest = Some(Refine { project, t, width, req: req_no, asked: no });
                }
            }
            Some(Req::Play { project, t0, gate, width, asked: no }) => {
                play_no = no;
                still_r.rest();
                play_r.rest_for(Some((&project, t0)));
                (primed, quiet) = (false, false);
                limit = width.min(PLAY_W);
                pace.n = 0;
                playing = Some((project, t0, gate));
            }
            Some(Req::Ahead { project, t0, gate, width, asked: no }) => {
                play_no = no;
                play_r.rest_for(Some((&project, t0)));
                (primed, quiet) = (false, true);
                limit = width.min(PLAY_W);
                playing = Some((project, t0, gate));
            }
            Some(Req::LetGo) => {
                if std::mem::take(&mut quiet) {
                    playing = None;
                    play_r.rest();
                }
            }
            Some(Req::Close) => {
                (playing, rest, quiet) = (None, None, false);
                play_r.rest();
                still_r.rest();
            }
            Some(Req::Stop(no)) => {
                answered.store(no, Ordering::SeqCst);
                playing = None;
                quiet = false;
                play_r.rest();
            }
            Some(Req::Update(_) | Req::Go { .. }) | None => {}
        }
        if let Some((p, t0, gate)) = &playing {
            let frame_dur = 1.0 / p.fps.max(1) as f64;
            let Some(start) = gate.start() else {
                if !primed {
                    // the first picture, however long it takes; the decoders
                    // then read ahead until the start
                    play_r.deadline = None;
                    let (off, g) = (if quiet { asked.give_up_ahead(play_no) } else { asked.give_up(play_no) }, gate.clone());
                    play_r.can_give_up(Some(Arc::new(move || off() || g.start().is_some())));
                    let pm = safe_render(&mut play_r, p, *t0, pace.width.min(limit));
                    if play_r.gave_up() && gate.start().is_some() {
                        // it starts without
                        primed = true;
                        continue;
                    }
                    if play_r.gave_up() {
                        // stopped, or started somewhere else: see to that
                        playing = None;
                        quiet = false;
                        continue;
                    }
                    if let Some(pm) = pm
                        && !quiet
                    {
                        out.publish(pm, *t0, req_no);
                    }
                    primed = true;
                    gate.arrive("picture", Duration::ZERO);
                } else {
                    std::thread::sleep(Duration::from_millis(2));
                }
                continue;
            };
            // the picture is made for the moment it will be seen: it has to
            // be drawn, handed over and shown first
            let a = Instant::now();
            let ahead = SHOWN_AFTER + draw.min(0.05);
            let el = match a.checked_duration_since(start) {
                Some(d) => d.as_secs_f64() + ahead,
                None => (ahead - (start - a).as_secs_f64()).max(0.0),
            };
            // what is on time is drawn; a video that isn't keeps its last
            // picture, and never holds up the rest
            play_r.deadline = Some(a + Duration::from_secs_f64((frame_dur * 0.3).min(0.008)));
            // (at the end the last picture stays, until playback is stopped)
            let last = p.duration() - frame_dur / 2.0;
            let t = if *t0 < last { (t0 + el).min(last) } else { t0 + el };
            if let Some(pm) = safe_render(&mut play_r, p, t, pace.width.min(limit)) {
                out.publish(pm, t, req_no);
            }
            if asked.is_newest_switch(play_no) {
                late.store((play_r.late() * 1000.0) as u32, Ordering::SeqCst);
            }
            // (waiting for a late video doesn't get shorter in a smaller size)
            let took = a.elapsed().saturating_sub(play_r.take_waited()).as_secs_f64();
            draw += (took - draw) * 0.1;
            pace.took(took, frame_dur);
            // sleep until the next frame is due
            let next = ((el / frame_dur + 1e-6).floor() + 1.0) * frame_dur - ahead;
            let due = if next > 0.0 { start + Duration::from_secs_f64(next) } else { Instant::now() + Duration::from_millis(1) };
            std::thread::sleep(due.saturating_duration_since(Instant::now()).min(Duration::from_millis(100)));
        }
    }
}

#[cfg(test)]
mod pace_tests {
    use super::*;

    #[test]
    fn playback_gets_bigger_again() {
        let mut p = Pace::new(1280);
        for _ in 0..200 {
            p.took(0.030, 1.0 / 60.0);
        }
        assert!(p.width < 1280);
        for _ in 0..2000 {
            p.took(0.003, 1.0 / 60.0);
        }
        assert_eq!(p.width, 1280);
        // a machine that can't keep up at the bigger size: it isn't tried
        // over and over
        let mut p = Pace::new(1280);
        let mut changes = 0;
        for _ in 0..20_000 {
            let secs = if p.width > 900 { 0.030 } else { 0.005 };
            changes += p.took(secs, 1.0 / 60.0) as u32;
        }
        assert!(changes < 20, "{changes} changes");
    }

    #[test]
    fn playback_gets_smaller_only_when_frames_are_late() {
        let mut p = Pace::new(1280);
        for _ in 0..500 {
            p.took(0.010, 1.0 / 60.0);
        }
        assert_eq!(p.width, 1280);
        // one slow start or hiccup doesn't count
        p.n = 0;
        p.took(0.7, 1.0 / 60.0);
        for _ in 0..100 {
            p.took(0.010, 1.0 / 60.0);
        }
        assert_eq!(p.width, 1280);
        for _ in 0..1000 {
            p.took(0.030, 1.0 / 60.0);
        }
        assert_eq!(p.width, PLAY_MIN_W);
    }
}

/// Editor speed, measured through the real preview worker (issue #3):
/// `CAMTUX_PERF_CLIP=/path/1080p60.mp4 cargo test --release preview_speed -- --nocapture`
#[cfg(test)]
mod perf {
    use super::*;
    use crate::model::*;

    fn wait_new(w: &PreviewWorker, last: u64, limit: f64) -> Option<(u64, f64)> {
        let t0 = Instant::now();
        while t0.elapsed().as_secs_f64() < limit {
            if let Some(f) = w.latest.lock().unwrap().as_ref()
                && f.serial > last
            {
                return Some((f.serial, f.t));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        None
    }

    fn play_fps(w: &PreviewWorker, p: &Arc<Project>, from: f64, secs: f64) -> (f64, f64, f64) {
        let mut last = w.latest.lock().unwrap().as_ref().map(|f| f.serial).unwrap_or(0);
        let clock = Instant::now();
        w.play(p.clone(), from, Gate::new(1), 1280);
        let (mut first, mut n, mut worst, mut prev) = (0.0, 0, 0.0f64, 0.0);
        while clock.elapsed().as_secs_f64() < secs {
            if let Some((s, _)) = wait_new(w, last, 3.0) {
                last = s;
                let now = clock.elapsed().as_secs_f64();
                if n == 0 {
                    first = now;
                } else {
                    worst = worst.max(now - prev);
                }
                prev = now;
                n += 1;
            }
        }
        w.stop();
        std::thread::sleep(Duration::from_millis(100));
        (first, n as f64 / secs, worst)
    }

    /// The last picture stays until playback is stopped: no black flash at
    /// the end of every film.
    #[test]
    fn the_end_is_not_black() {
        let mut p = Project { width: 320, height: 180, fps: 30, background: [0, 0, 0, 255], ..Default::default() };
        let mut c = p.make_clip(ClipContent::Shape(ShapeAnn { fill: [255; 4], w: 400.0, h: 400.0, ..ShapeAnn::new(ShapeKind::Rectangle) }), 0.0, 1.0);
        (c.xform.cx, c.xform.cy) = (160.0, 90.0);
        p.tracks[0].clips.push(c);
        let w = PreviewWorker::new(|| {});
        w.play(Arc::new(p), 0.5, Gate::new(1), 320);
        let t0 = Instant::now();
        let mut last = 0;
        while t0.elapsed().as_secs_f64() < 1.5 {
            if let Some((s, t)) = wait_new(&w, last, 0.3) {
                last = s;
                let f = w.latest.lock().unwrap();
                let f = f.as_ref().unwrap();
                let i = (f.h as usize / 2 * f.w as usize + f.w as usize / 2) * 4;
                assert_eq!(f.rgba[i], 255, "black at {t}");
            }
        }
        w.stop();
    }

    #[test]
    fn preview_speed() {
        let Some(clip) = std::env::var_os("CAMTUX_PERF_CLIP") else { return };
        let mut p = Project { fps: 60, ..Default::default() };
        let id = p.new_id();
        let m = crate::media::probe(std::path::Path::new(&clip), id).unwrap();
        let dur = m.duration;
        (p.width, p.height) = (m.width, m.height);
        p.media.push(m);
        let c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, dur);
        p.tracks[0].clips.push(c);
        let plain = Arc::new(p.clone());
        let zid = p.new_id();
        p.zooms.push(ZoomKey { id: zid, time: 3.0, ramp: 3.0, scale: 2.0, cx: 600.0, cy: 400.0, auto: false });
        let zoomed = Arc::new(p);
        let run = |name: &str| {
            let w = PreviewWorker::new(|| {});
            let mut times = vec![];
            let mut last = 0;
            for t in [4.0, 8.2, 2.1, 20.3, 12.3, 7.9, 16.5] {
                let a = Instant::now();
                w.still(plain.clone(), t, 1280);
                if let Some((s, _)) = wait_new(&w, last, 20.0) {
                    last = s;
                    times.push(a.elapsed().as_secs_f64() * 1000.0);
                }
                std::thread::sleep(Duration::from_millis(1500));
                last = last.max(w.latest.lock().unwrap().as_ref().map(|f| f.serial).unwrap_or(0));
            }
            times.sort_by(f64::total_cmp);
            eprintln!("PERF {name}: jump median {:.0} ms, worst {:.0} ms", times[times.len() / 2], times[times.len() - 1]);
            let (f, fps, worst) = play_fps(&w, &plain, 3.9, 5.0);
            eprintln!("PERF {name}: play: first picture {:.0} ms, {fps:.0} pictures/s, longest gap {:.0} ms", f * 1000.0, worst * 1000.0);
            let (f, fps, worst) = play_fps(&w, &zoomed, 3.0, 3.0);
            eprintln!("PERF {name}: play through a zoom: first {:.0} ms, {fps:.0} pictures/s, longest gap {:.0} ms", f * 1000.0, worst * 1000.0);
        };
        run("originals");
        // everything a picture can have done to it, at once and one by one
        let cube = std::env::temp_dir().join(format!("camtux-perf-{}.cube", std::process::id()));
        let mut s = String::from("LUT_3D_SIZE 33\n");
        for i in 0..33 * 33 * 33 {
            let f = |n: i32| (n % 33) as f32 / 32.0;
            s += &format!("{} {} {}\n", f(i).powf(0.8), f(i / 33), f(i / 1089).powf(1.2));
        }
        std::fs::write(&cube, s).unwrap();
        type Change = Box<dyn Fn(&mut Look)>;
        let lut = cube.clone();
        let looks: Vec<(&str, Change)> = vec![
            ("lut", Box::new(move |l| l.lut = Some(lut.clone()))),
            ("colours", Box::new(|l| (l.brightness, l.contrast, l.saturation) = (0.1, 1.2, 1.3))),
            ("blurred copy behind", Box::new(|l| l.blur_fill = true)),
            ("corners and shadow", Box::new(|l| (l.corner, l.shadow) = (40.0, 60.0))),
            ("green screen", Box::new(|l| l.chroma = true)),
        ];
        let mut all = (*plain).clone();
        for (name, change) in &looks {
            let mut q = (*plain).clone();
            change(&mut q.tracks[0].clips[0].look);
            change(&mut all.tracks[0].clips[0].look);
            let w = PreviewWorker::new(|| {});
            let (f, fps, worst) = play_fps(&w, &Arc::new(q), 3.9, 3.0);
            eprintln!("PERF {name}: first {:.0} ms, {fps:.0} pictures/s, longest gap {:.0} ms", f * 1000.0, worst * 1000.0);
        }
        let w = PreviewWorker::new(|| {});
        let (f, fps, worst) = play_fps(&w, &Arc::new(all), 3.9, 3.0);
        eprintln!("PERF all of them: first {:.0} ms, {fps:.0} pictures/s, longest gap {:.0} ms", f * 1000.0, worst * 1000.0);
        let _ = std::fs::remove_file(&cube);
        crate::proxy::request(std::path::Path::new(&clip));
        let t0 = Instant::now();
        assert!(crate::proxy::wait_ready(std::path::Path::new(&clip), Duration::from_secs(300)).is_some());
        eprintln!("PERF preview copy of {dur:.0} s made in {:.1} s", t0.elapsed().as_secs_f64());
        run("preview copies");
    }
}
