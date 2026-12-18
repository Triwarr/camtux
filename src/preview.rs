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
