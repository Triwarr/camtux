//! Background threads that render preview frames so the UI never blocks on
//! video decoding.
//!
//! One thread answers at once, from preview copies of the videos where they
//! exist (see [`crate::proxy`]). When the playhead then rests somewhere, a
//! second one draws the same moment from the originals at full quality and
//! replaces the picture; it never holds up the first.

use crate::model::Project;
use crate::render::Renderer;
use std::sync::atomic::{AtomicU64, Ordering};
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
    Still { project: Arc<Project>, t: f64, width: u32 },
    Play { project: Arc<Project>, t0: f64, clock: Instant, width: u32 },
    Stop,
}

/// The playhead has to rest this long before the picture is drawn again from
/// the originals.
const REST: Duration = Duration::from_millis(180);
/// Playback is drawn at most this wide (the graphics card scales it up).
const PLAY_W: u32 = 1280;
const PLAY_MIN_W: u32 = 480;

pub struct PreviewWorker {
    tx: Sender<Req>,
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
        let o2 = out.clone();
        std::thread::spawn(move || refiner(rrx, o2));
        std::thread::spawn(move || worker(rx, rtx, out));
        Self { tx, latest }
    }
    pub fn still(&self, project: Arc<Project>, t: f64, width: u32) {
        let _ = self.tx.send(Req::Still { project, t, width });
    }
    pub fn play(&self, project: Arc<Project>, t0: f64, clock: Instant, width: u32) {
        let _ = self.tx.send(Req::Play { project, t0, clock, width });
    }
    pub fn stop(&self) {
        let _ = self.tx.send(Req::Stop);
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

/// A moment to draw again from the originals.
struct Refine {
    project: Arc<Project>,
    t: f64,
    width: u32,
    req: u64,
}

fn refiner(rx: Receiver<Refine>, out: Out) {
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
        if let Some(pm) = safe_render(&mut r, &job.project, job.t, job.width) {
            out.publish(pm, job.t, job.req);
        }
    }
}

/// Picks the size playback is drawn at: smaller when frames take longer than
/// there is time for.
struct Pace {
    width: u32,
    /// Smoothed time per frame, and how many it is based on.
    avg: f64,
    n: u32,
}

impl Pace {
    fn new(width: u32) -> Self {
        Self { width, avg: 0.0, n: 0 }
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
            return true;
        }
        false
    }
}

fn worker(rx: Receiver<Req>, refine: Sender<Refine>, out: Out) {
    let mut still_r = Renderer::for_preview(false);
    let mut play_r = Renderer::for_preview(true);
    let mut playing: Option<(Arc<Project>, f64, Instant)> = None;
    // (kept between playbacks: the machine doesn't get faster by pausing)
    let mut pace = Pace::new(PLAY_W);
    let mut limit = PLAY_W;
    // what is on screen from preview copies, waiting to be drawn properly
    let mut rest: Option<Refine> = None;
    let mut req_no = 0u64;
    loop {
        // gather the most recent request
        let mut req = None;
        if playing.is_none() {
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
                Ok(r) => req = Some(r),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        if req.is_some() {
            rest = None;
            req_no += 1;
            // under the lock, so an older picture can't slip in after this
            let _l = out.latest.lock();
            out.current.store(req_no, Ordering::SeqCst);
        }
        match req {
            Some(Req::Still { project, t, width }) => {
                if playing.take().is_some() {
                    play_r = Renderer::for_preview(true);
                }
                // with preview copies: quick now, exact when it rests
                let quick = project.tracks.iter().filter(|tr| !tr.hidden).flat_map(|tr| tr.clips.iter()).filter(|c| c.active_at(t) && !c.hide_video).any(|c| {
                    c.media_id().and_then(|id| project.media(id)).is_some_and(|m| m.kind == crate::model::MediaKind::Video && crate::proxy::ready(&m.path).is_some())
                });
                let w = if quick { width.min(PLAY_W) } else { width };
                if let Some(pm) = safe_render(&mut still_r, &project, t, w) {
                    out.publish(pm, t, req_no);
                }
                if quick {
                    rest = Some(Refine { project, t, width, req: req_no });
                }
            }
            Some(Req::Play { project, t0, clock, width }) => {
                still_r = Renderer::for_preview(false);
                limit = width.min(PLAY_W);
                pace.n = 0;
                playing = Some((project, t0, clock));
            }
            Some(Req::Stop) => {
                playing = None;
                play_r = Renderer::for_preview(true);
            }
            None => {}
        }
        if let Some((p, t0, clock)) = &playing {
            let frame_dur = 1.0 / p.fps.max(1) as f64;
            let t = t0 + clock.elapsed().as_secs_f64();
            let a = Instant::now();
            if let Some(pm) = safe_render(&mut play_r, p, t, pace.width.min(limit)) {
                out.publish(pm, t, req_no);
            }
            pace.took(a.elapsed().as_secs_f64(), frame_dur);
            // sleep until the next frame is due
            let next = ((t - t0) / frame_dur).floor() + 1.0;
            let due = Duration::from_secs_f64((next * frame_dur).max(0.0));
            let el = clock.elapsed();
            if due > el {
                std::thread::sleep((due - el).min(Duration::from_millis(100)));
            }
        }
    }
}

#[cfg(test)]
mod pace_tests {
    use super::*;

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
        w.play(p.clone(), from, clock, 1280);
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
        crate::proxy::request(std::path::Path::new(&clip));
        let t0 = Instant::now();
        assert!(crate::proxy::wait_ready(std::path::Path::new(&clip), Duration::from_secs(300)).is_some());
        eprintln!("PERF preview copy of {dur:.0} s made in {:.1} s", t0.elapsed().as_secs_f64());
        run("preview copies");
    }
}
