//! Background thread that renders preview frames so the UI never blocks on
//! video decoding.

use crate::model::Project;
use crate::render::Renderer;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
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

pub struct PreviewWorker {
    tx: Sender<Req>,
    pub latest: Arc<Mutex<Option<Frame>>>,
}

impl PreviewWorker {
    pub fn new(repaint: impl Fn() + Send + 'static) -> Self {
        let (tx, rx) = channel();
        let latest = Arc::new(Mutex::new(None));
        let l = latest.clone();
        std::thread::spawn(move || worker(rx, l, repaint));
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
            *r = Renderer::new(false);
            None
        }
    }
}

fn worker(rx: Receiver<Req>, latest: Arc<Mutex<Option<Frame>>>, repaint: impl Fn()) {
    let mut still_r = Renderer::new(false);
    let mut play_r = Renderer::new(false);
    let mut playing: Option<(Arc<Project>, f64, Instant, u32)> = None;
    let mut serial = 0u64;
    let publish = |pm: tiny_skia::Pixmap, t: f64, serial: u64| {
        if let Ok(mut l) = latest.lock() {
            *l = Some(Frame { t, w: pm.width(), h: pm.height(), rgba: pm.take(), serial });
        }
    };
    loop {
        // gather the most recent request
        let mut req = None;
        if playing.is_none() {
            match rx.recv() {
                Ok(r) => req = Some(r),
                Err(_) => return,
            }
        }
        loop {
            match rx.try_recv() {
                Ok(r) => req = Some(r),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        match req {
            Some(Req::Still { project, t, width }) => {
                playing = None;
                play_r = Renderer::new(false);
                serial += 1;
                if let Some(pm) = safe_render(&mut still_r, &project, t, width) {
                    publish(pm, t, serial);
                    repaint();
                }
            }
            Some(Req::Play { project, t0, clock, width }) => {
                still_r = Renderer::new(false);
                playing = Some((project, t0, clock, width));
            }
            Some(Req::Stop) => {
                playing = None;
                play_r = Renderer::new(false);
            }
            None => {}
        }
        if let Some((p, t0, clock, width)) = &playing {
            let frame_dur = 1.0 / p.fps.max(1) as f64;
            let t = t0 + clock.elapsed().as_secs_f64();
            serial += 1;
            if let Some(pm) = safe_render(&mut play_r, p, t, *width) {
                publish(pm, t, serial);
                repaint();
            }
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
        let mut p = Project::default();
        p.fps = 60;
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
    }
}
