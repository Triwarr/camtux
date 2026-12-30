//! Small pictures along a video's clips on the timeline, so every piece shows
//! what is in it. One helper makes all of them for a file, in one go.

use crate::app::App;
use crate::media;
use crate::model::{Clip, Id, MediaKind};
use eframe::egui::{self, Color32, Rect, pos2, vec2};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::{Receiver, channel};

/// Most pictures of one file, their height, and how many are in a row.
const MOST: usize = 160;
const HIGH: u32 = 54;
const ROW: usize = 16;

/// One picture every `step` seconds, `n` of them, next to each other.
pub struct Strip {
    tex: egui::TextureHandle,
    pub n: usize,
    step: f64,
    one: egui::Vec2,
}

struct Made {
    n: usize,
    step: f64,
    w: usize,
    rgba: Vec<u8>,
}

/// The strips there are, and the one that is being made.
#[derive(Default)]
pub struct Strips {
    /// (Of which file, from which moment on.)
    done: std::collections::HashMap<Id, (PathBuf, f64, Option<Strip>)>,
    making: Option<(Id, PathBuf, f64, Receiver<Option<Made>>)>,
}

/// How far apart a recording's complete pictures are, in seconds.
const KEY: f64 = 1.0;

/// Pictures of a file from its beginning to its end. What is before `from`
/// (the countdown of a recording) isn't shown.
fn make(path: &Path, secs: f64, w: u32, from: f64) -> Option<Made> {
    if !media::is_safe_media_path(path) {
        return None;
    }
    let step = (secs / MOST as f64).max(0.5);
    let n = ((secs / step).ceil() as usize).clamp(1, MOST);
    // (only complete pictures are read: quick, also with an hour of video)
    let filter = format!("fps={:.6}:start_time=0:round=up,scale={w}:{HIGH}:flags=bilinear,{}format=rgba", 1.0 / step, media::sdr(path));
    let mut c = media::ffmpeg_for_preview();
    if secs > 20.0 {
        c.args(["-skip_frame", "nokey"]);
    }
    c.args(["-protocol_whitelist", media::PROTOCOLS, "-i"]).arg(path).args(["-an", "-sn", "-vf", &filter, "-frames:v", &n.to_string(), "-f", "rawvideo", "-"]).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = crate::system::spawn_helper(c).ok()?;
    let mut rgba = vec![];
    let _ = child.stdout.take()?.take((n * (w * HIGH * 4) as usize) as u64).read_to_end(&mut rgba);
    let _ = child.kill();
    let _ = child.wait();
    let n = rgba.len() / (w * HIGH * 4) as usize;
    rgba.truncate(n * (w * HIGH * 4) as usize);
    if from > 0.0
        && n > 0
        && let Ok((iw, ih, px)) = media::grab_frame(path, from, w, HIGH)
        && px.len() == (iw * ih * 4) as usize
    {
        // (that can be a line or two smaller)
        let at = |x: u32, y: u32| ((y * ih / HIGH * iw + x * iw / w) * 4) as usize;
        let one: Vec<u8> = (0..HIGH).flat_map(|y| (0..w).map(move |x| (x, y))).flat_map(|(x, y)| px[at(x, y)..][..4].to_vec()).collect();
        for (i, o) in rgba.chunks_exact_mut(one.len()).enumerate() {
            // (made of complete pictures only, one can be that much older)
            if i as f64 * step < from + KEY {
                o.copy_from_slice(&one);
            }
        }
    }
    (n > 0).then_some(Made { n, step, w: w as usize, rgba })
}

/// The colour in the middle of the first pictures.
#[cfg(test)]
pub fn first_colors(path: &Path, secs: f64, w: u32, from: f64, n: usize) -> Vec<[u8; 3]> {
    let m = make(path, secs, w, from).unwrap();
    let one = m.w * HIGH as usize * 4;
    m.rgba.chunks_exact(one).take(n).map(|p| [0, 1, 2].map(|c| p[one / 2 + m.w / 2 * 4 + c])).collect()
}

impl App {
    /// Once a frame: take what is ready, begin with the next file. Not while
    /// it plays, records or exports: that needs the computer more.
    pub fn poll_strips(&mut self, ctx: &egui::Context) {
        if let Some((id, path, from, rx)) = &self.strips.making {
            let made = match rx.try_recv() {
                Ok(m) => m,
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(_) => None,
            };
            let strip = made.map(|m| {
                // (all in one row would be wider than a texture may be)
                let (w, h) = (m.w, HIGH as usize);
                let rows = m.n.div_ceil(ROW);
                let mut img = vec![0u8; w * ROW * h * rows * 4];
                for i in 0..m.n {
                    let (cx, cy) = (i % ROW * w, i / ROW * h);
                    for y in 0..h {
                        let from = (i * h + y) * w * 4;
                        let to = ((cy + y) * w * ROW + cx) * 4;
                        img[to..to + w * 4].copy_from_slice(&m.rgba[from..from + w * 4]);
                    }
                }
                let img = egui::ColorImage::from_rgba_unmultiplied([w * ROW, h * rows], &img);
                Strip { tex: ctx.load_texture(format!("strip{id}"), img, Default::default()), n: m.n, step: m.step, one: vec2(w as f32, h as f32) }
            });
            self.strips.done.insert(*id, (path.clone(), *from, strip));
            self.strips.making = None;
        }
        if self.playing.is_some() || self.importing > 0 || self.recording_busy() || self.exporting() || ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        let done = &self.strips.done;
        let used = self.project.tracks.iter().flat_map(|t| &t.clips).filter(|c| !c.hide_video).filter_map(|c| c.media_id()).find(|id| {
            self.project.media(*id).is_some_and(|m| m.kind == MediaKind::Video && m.width > 0 && m.height > 0 && done.get(id).is_none_or(|d| d.0 != m.path || d.1 > self.shown_from(m) + 0.5)) && !self.missing.contains(id)
        });
        let Some(m) = used.and_then(|id| self.project.media(id)) else { return };
        let (id, path, secs) = (m.id, m.path.clone(), m.duration);
        let w = ((HIGH as f32 * m.width as f32 / m.height as f32) as u32).clamp(16, 200) & !1;
        let from = self.shown_from(m);
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        let file = path.clone();
        std::thread::spawn(move || {
            let _ = tx.send(make(&file, secs, w, from));
            ctx.request_repaint();
        });
        self.strips.making = Some((id, path, from, rx));
    }

    /// Where what is shown of a recording's file begins: before that the
    /// countdown and CamTux's own window are in it.
    pub fn shown_from(&self, m: &crate::model::MediaItem) -> f64 {
        if !matches!(crate::record::Source::of(&m.path), Some(crate::record::Source::Screen | crate::record::Source::Camera)) {
            return 0.0;
        }
        let first = self.project.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.media_id() == Some(m.id)).map(|c| c.src_in).reduce(f64::min);
        first.filter(|t| (0.0..=30.0).contains(t)).unwrap_or(0.0)
    }

    pub fn forget_strips(&mut self) {
        self.strips = Default::default();
    }

    /// Draw them into a clip's rectangle. False: there are none (yet).
    pub fn draw_strip(&self, p: &egui::Painter, c: &Clip, body: Rect, alpha: f32) -> bool {
        let Some((_, _, Some(s))) = c.media_id().and_then(|m| self.strips.done.get(&m)) else { return false };
        let h = body.height();
        let w = (h * s.one.x / s.one.y).max(8.0);
        let mut mesh = egui::Mesh::with_texture(s.tex.id());
        let rows = s.n.div_ceil(ROW) as f32;
        let tint = Color32::WHITE.linear_multiply(alpha);
        let view = p.clip_rect();
        let mut k = ((view.left() - body.left()) / w).floor().max(0.0);
        while body.left() + k * w < body.right().min(view.right()) {
            let x = body.left() + k * w;
            // (what is at its left edge: the first is the clip's first picture)
            let t = c.src_in + (k * w / self.pps) as f64 * c.speed;
            let i = ((t / s.step).round() as usize).min(s.n - 1);
            let (cx, cy) = ((i % ROW) as f32, (i / ROW) as f32);
            let part = ((body.right() - x) / w).min(1.0);
            let uv = |x: f32, y: f32| pos2((cx + x) / ROW as f32, (cy + y) / rows);
            mesh.add_rect_with_uv(Rect::from_min_size(pos2(x, body.top()), vec2(w * part - if part < 1.0 { 0.0 } else { 1.0 }, h)), Rect::from_min_max(uv(0.004, 0.01), uv(part - 0.004, 0.99)), tint);
            k += 1.0;
        }
        p.add(egui::Shape::mesh(mesh));
        true
    }

    #[cfg(test)]
    pub fn strip_of(&self, id: Id) -> Option<&Strip> {
        self.strips.done.get(&id).and_then(|s| s.2.as_ref())
    }
}
