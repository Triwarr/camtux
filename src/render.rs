//! Frame compositor. The same code renders the editor preview (at a reduced
//! size) and the final export (at full size), so what you see is what you get.

use crate::media;
use crate::transitions;
use crate::model::*;
use std::collections::HashMap;
use std::io::Read;
use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel, sync_channel};
use std::time::Instant;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Stdio};
use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, Paint, PathBuilder, Pixmap, PixmapPaint, Rect,
    Stroke, Transform,
};

// ---------------------------------------------------------------- video decoding

/// Streams frames of one video file at a fixed rate and size from an ffmpeg
/// child process.
pub struct VideoDecoder {
    /// (gone once dropped: see `reap`)
    child: Option<Child>,
    frames: Frames,
    pub w: u32,
    pub h: u32,
    fps: f64,
    start: f64,
    next_idx: i64,
    cur: Pixmap,
    have: bool,
    eof: bool,
    /// The media file this shows (not the preview copy it may read).
    src: PathBuf,
    /// How many seconds further on reading is still quicker than starting
    /// again there.
    ahead: f64,
    /// It was started this many seconds of the file ahead of the playhead,
    /// on purpose, and waits there for it.
    lead: f64,
    born: Instant,
    /// The frame that was wanted last.
    asked: Option<i64>,
    /// Since when a picture of it is wanted.
    wanted: Option<Instant>,
    /// So many frames it may be ahead, having left some out.
    jumped: i64,
    /// Milliseconds until its first frame was there (0 = not yet).
    first_after: Arc<AtomicU32>,
}

/// How long a decoder may take to its first frame before another one is
/// tried. (A 4K file far from its key frame takes seconds.)
const STARTUP_LIMIT: f64 = 40.0;
/// Decoders are started at most this far ahead of the playhead, in seconds,
/// however long they take to start.
const MOST_LEAD: f64 = 20.0;

/// Wait for a stopped ffmpeg on another thread: a big one takes tens of
/// milliseconds to go, a frame or two of the playback.
fn reap(mut child: Child) {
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
struct Patience {
    /// Playback: what isn't there by then is late.
    deadline: Option<Instant>,
    /// A still picture: until it's there, or this says so.
    give_up: Option<GiveUp>,
}

/// ffmpeg's straight alpha to the premultiplied kind everything here is drawn
/// with. (Nearly every video is opaque: that is checked quickly.)
fn premultiply(data: &mut [u8]) {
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
enum Frames {
    /// Read when asked for (exports: every frame counts).
    Pipe(ChildStdout),
    /// Read ahead by a thread (the preview: what is on time counts). Used
    /// buffers go back for the next frame.
    /// Each comes with its number: those that will be too late once the
    /// next picture is drawn are left out (see `skip_to`).
    Ahead(Receiver<(i64, Vec<u8>)>, Sender<Vec<u8>>, Arc<AtomicI64>),
}

/// Frames a preview decoder keeps ready.
const READ_AHEAD: usize = 8;

fn read_ahead(mut from: ChildStdout, size: usize, frames: usize, first_after: Arc<AtomicU32>, #[cfg_attr(not(test), allow(unused_variables))] path: &Path) -> Frames {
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
        for n in 0i64.. {
            let mut buf = spare.take().or_else(|| back.try_recv().ok()).filter(|b| b.len() == size).unwrap_or_else(|| vec![0; size]);
            if from.read_exact(&mut buf).is_err() {
                break;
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
    });
    Frames::Ahead(rx, back_tx, skip_to)
}

/// Decoded size for a needed scale (≤ 1) when that scale keeps changing
/// (an animation, a zoom): the next step up, so one decoder lasts for many
/// frames instead of being restarted for every one.
fn step_scale(ds: f32) -> f32 {
    [0.0625, 0.09375, 0.125, 0.1875, 0.25, 0.375, 0.5, 0.75].into_iter().find(|s| *s >= ds).unwrap_or(1.0)
}

fn dec_size(m: &MediaItem, ds: f32) -> (u32, u32) {
    ((((m.width as f32 * ds) as u32).max(2)) & !1, (((m.height as f32 * ds) as u32).max(2)) & !1)
}

#[cfg(test)]
thread_local! {
    /// Decoders this thread has started.
    static STARTED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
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
        cmd.args(["-protocol_whitelist", media::PROTOCOLS, "-i"])
            .arg(path)
            .args(["-an", "-sn", "-vf"])
            // the last picture stays for as long as anyone asks
            .arg(format!("{},fps={fps:.6}:start_time=0,scale={w}:{h}:flags=bilinear,{}format=rgba", media::HOLD_LAST, media::sdr(path)))
            .args(["-f", "rawvideo", "-"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        #[cfg(test)]
        STARTED.with(|n| n.set(n.get() + 1));
        let mut child = crate::system::spawn_helper(cmd).ok()?;
        let stdout = child.stdout.take()?;
        let first_after = Arc::new(AtomicU32::new(0));
        Some(Self {
            child: Some(child),
            frames: if ahead > 0 { read_ahead(stdout, w as usize * h as usize * 4, ahead, first_after.clone(), path) } else { Frames::Pipe(stdout) },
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

    fn index(&self, t: f64) -> i64 {
        ((t - self.start) * self.fps + 1e-4).floor() as i64
    }

    /// Can reading on get to source time `t`?
    fn reaches(&self, t: f64) -> bool {
        let target = self.index(t);
        // (one that was started a little ahead of the playhead on purpose
        // waits there for it)
        let early = self.next_idx == 0 && !self.eof && self.lead > 0.0 && target < 0 && target >= -(self.fps * (self.lead + self.ahead * 2.0)) as i64;
        early || (target >= self.next_idx - 1 - self.jumped && target <= self.next_idx + (self.fps * self.ahead) as i64)
    }

    /// Still on its way to its first frame, for source time `t` or one a
    /// little before. While the clock runs such a decoder gets its chance:
    /// starting another one instead would never end.
    fn starting(&self, t: f64, speed: f64) -> bool {
        let behind = t - self.start;
        self.next_idx == 0 && !self.eof && self.born.elapsed().as_secs_f64() < STARTUP_LIMIT && behind > -(self.lead + self.ahead * 2.0) && behind < STARTUP_LIMIT * speed.max(1.0)
    }

    /// Frame for source time `t`, reading on until it's there (the caller
    /// has made sure this decoder gets there). With a deadline, the newest
    /// frame there is by then, even if it is an older one. The time spent
    /// waiting is added to `waited`.
    fn frame_at(&mut self, t: f64, patience: &Patience, waited: &mut std::time::Duration) {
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
        if let Some(c) = self.child.take() {
            reap(c);
        }
    }
}

// ---------------------------------------------------------------- text

#[derive(Default)]
pub struct TextEngine {
    fonts: crate::text::Fonts,
    cache: HashMap<u64, Pixmap>,
    /// Bytes held by `cache` (each entry can be up to 4096² RGBA).
    cache_bytes: usize,
    letters: HashMap<u64, LetterParts>,
}

/// Text rasters kept between frames, at most.
const TEXT_CACHE_BYTES: usize = 128 << 20;


/// A text box split for letter-by-letter animation.
pub struct LetterParts {
    pub bg: Pixmap,
    /// In reading order.
    pub glyphs: Vec<Letter>,
}

pub struct Letter {
    pub pm: Pixmap,
    /// Left and top in box pixels.
    pub x: f32,
    pub y: f32,
    /// Which character of the text it belongs to.
    pub ch: usize,
}

impl TextEngine {
    /// The text at its own size, times `scale`. (Laid out once: lines never
    /// break differently at another size.)
    fn layout(&mut self, ann: &TextAnn, scale: f32) -> crate::text::Layout {
        self.fonts.layout(&ann.text, &ann.family, ann.size.max(1.0), ann.wrap).scaled(scale)
    }

    /// Box size (with padding and any callout shape around it) in canvas
    /// units.
    pub fn measure(&mut self, ann: &TextAnn) -> (f32, f32) {
        let l = self.layout(ann, 1.0);
        let (bw, bh) = (l.w + ann.padding * 2.0, l.h + ann.padding * 2.0);
        let (mx, my) = callout_margins(ann, bw, bh, 1.0);
        (bw + mx * 2.0, bh + my * 2.0)
    }

    /// One glyph or emoji as a small bitmap with its top-left corner.
    fn letter(&mut self, g: &crate::text::Placed, color: [u8; 4], x: f32, y: f32) -> Option<(Pixmap, f32, f32)> {
        let [cr, cg, cb, ca] = color;
        match &g.ink {
            crate::text::Ink::Glyph { face, id, scale } => {
                let face = self.fonts.face(*face);
                let og = crate::text::outline(&face, *id, *scale, x, y)?;
                let b = og.px_bounds();
                let (gw, gh) = ((b.width().ceil() as u32).max(1), (b.height().ceil() as u32).max(1));
                let mut gp = Pixmap::new(gw, gh)?;
                let data = gp.data_mut();
                og.draw(|gx, gy, cov| {
                    if gx >= gw || gy >= gh {
                        return;
                    }
                    let a = cov.clamp(0.0, 1.0) * ca as f32 / 255.0;
                    let i = ((gy * gw + gx) * 4) as usize;
                    data[i] = (cr as f32 * a).round() as u8;
                    data[i + 1] = (cg as f32 * a).round() as u8;
                    data[i + 2] = (cb as f32 * a).round() as u8;
                    data[i + 3] = (255.0 * a).round() as u8;
                });
                Some((gp, b.min.x, b.min.y))
            }
            crate::text::Ink::Emoji { slug, size } => {
                let px = (size.round() as u32).clamp(8, 1024);
                let mut pm = crate::emoji::rasterize(slug, px)?;
                if ca < 255 {
                    for v in pm.data_mut() {
                        *v = (*v as u32 * ca as u32 / 255) as u8;
                    }
                }
                Some((pm, x.round(), (y - size).round()))
            }
        }
    }

    /// For letter-by-letter animation: the box/callout alone plus each
    /// glyph as its own small bitmap with its top-left in box pixels.
    pub fn render_letters(&mut self, ann: &TextAnn, scale: f32) -> Option<&LetterParts> {
        let (bw0, bh0) = self.measure(ann);
        let scale = scale.min(4096.0 / bw0.max(bh0).max(1.0)).max(0.01);
        let scale = (scale * 64.0).round() / 64.0;
        let key = media::hash_str(&format!("letters|{:?}|{:.3}", ann, scale));
        if !self.letters.contains_key(&key) {
            // keep the cache under ~128 MB whatever the text sizes
            let bytes: usize = self.letters.values().map(|l| l.bg.data().len() + l.glyphs.iter().map(|g| g.pm.data().len()).sum::<usize>()).sum();
            if self.letters.len() > 16 || bytes > 128 << 20 {
                self.letters.clear();
            }
            let l = self.layout(ann, scale);
            let pad = ann.padding * scale;
            let (bw, bh) = (l.w + pad * 2.0, l.h + pad * 2.0);
            let (mx, my) = callout_margins(ann, bw, bh, scale);
            let w = (bw + mx * 2.0).ceil().max(1.0) as u32;
            let h = (bh + my * 2.0).ceil().max(1.0) as u32;
            let mut bg = Pixmap::new(w, h)?;
            draw_callout(&mut bg, ann, mx, my, bw, bh, scale);
            let mut order: Vec<&crate::text::Placed> = l.glyphs.iter().collect();
            order.sort_by_key(|g| g.ch);
            let mut glyphs = vec![];
            for g in order {
                let (x, y) = (mx + pad + g.x, my + pad + g.y);
                let (pm, x, y) = match self.letter(g, ann.color, x, y) {
                    Some(p) => p,
                    // spaces have no outline but still count as typed letters
                    None => (Pixmap::new(1, 1)?, x, y),
                };
                glyphs.push(Letter { pm, x, y, ch: g.ch });
            }
            self.letters.insert(key, LetterParts { bg, glyphs });
        }
        self.letters.get(&key)
    }

    /// Rasterise the text box at `scale` (device pixels per canvas unit),
    /// with its first `visible` characters.
    pub fn render(&mut self, ann: &TextAnn, scale: f32, visible: usize) -> Option<&Pixmap> {
        // never rasterise a text box bigger than 4096 px on a side; the
        // compositor scales the bitmap to its on-screen size anyway
        let (bw, bh) = self.measure(ann);
        let scale = scale.min(4096.0 / bw.max(bh).max(1.0)).max(0.01);
        let scale = (scale * 64.0).round() / 64.0;
        let key = media::hash_str(&format!("{:?}|{:.3}|{visible}|{}", ann, scale, crate::emoji::installed()));
        if !self.cache.contains_key(&key) {
            if self.cache.len() > 64 || self.cache_bytes > TEXT_CACHE_BYTES {
                self.cache.clear();
                self.cache_bytes = 0;
            }
            let l = self.layout(ann, scale);
            let pad = ann.padding * scale;
            let (bw, bh) = (l.w + pad * 2.0, l.h + pad * 2.0);
            let (mx, my) = callout_margins(ann, bw, bh, scale);
            let w = (bw + mx * 2.0).ceil().max(1.0) as u32;
            let h = (bh + my * 2.0).ceil().max(1.0) as u32;
            let mut pm = Pixmap::new(w, h)?;
            draw_callout(&mut pm, ann, mx, my, bw, bh, scale);
            for g in l.glyphs.iter().filter(|g| g.ch < visible) {
                if let Some((gp, x, y)) = self.letter(g, ann.color, mx + pad + g.x, my + pad + g.y) {
                    pm.draw_pixmap(x as i32, y as i32, gp.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                }
            }
            self.cache_bytes += pm.data().len();
            self.cache.insert(key, pm);
        }
        self.cache.get(&key)
    }
}

/// Room the callout shape needs around the text box (each side, symmetric
/// so the text stays centred on the clip). `bw`/`bh` are the box size.
fn callout_margins(ann: &TextAnn, bw: f32, bh: f32, scale: f32) -> (f32, f32) {
    let ow = ann.outline_width * scale;
    let (mx, my) = match ann.style {
        BoxStyle::Box | BoxStyle::Pill => (0.0, 0.0),
        BoxStyle::Speech | BoxStyle::Thought => {
            let (tx, ty) = (ann.tail.0 * bw, ann.tail.1 * bh);
            let extra = if ann.style == BoxStyle::Thought { bh * 0.22 } else { 0.0 };
            ((tx.abs() - bw / 2.0).max(0.0) + extra + 2.0, (ty.abs() - bh / 2.0).max(0.0) + extra + 2.0)
        }
        BoxStyle::Burst => (bw * 0.22, bh * 0.42),
        BoxStyle::Banner => (bh * 0.55, 0.0),
        BoxStyle::ArrowTag => (bh * 0.5, 0.0),
        BoxStyle::Ribbon => (bh * 0.75, bh * 0.3),
        BoxStyle::Oval => (bw * 0.22, bh * 0.25),
        BoxStyle::Sticky => (bh * 0.06, bh * 0.08),
    };
    (mx + ow, my + ow)
}

fn darker(c: [u8; 4], k: f32) -> [u8; 4] {
    [(c[0] as f32 * k) as u8, (c[1] as f32 * k) as u8, (c[2] as f32 * k) as u8, c[3]]
}

/// Draw the callout shape behind a text box whose body is at (x, y, bw, bh).
fn draw_callout(pm: &mut Pixmap, ann: &TextAnn, x: f32, y: f32, bw: f32, bh: f32, scale: f32) {
    if ann.background[3] == 0 && (ann.outline[3] == 0 || ann.outline_width <= 0.0) {
        return;
    }
    let (cx, cy) = (x + bw / 2.0, y + bh / 2.0);
    let poly = |pts: &[(f32, f32)]| -> Option<tiny_skia::Path> {
        let mut pb = PathBuilder::new();
        pb.move_to(pts[0].0, pts[0].1);
        for p in &pts[1..] {
            pb.line_to(p.0, p.1);
        }
        pb.close();
        pb.finish()
    };
    // (path, colour); later parts draw over earlier ones
    let bg = ann.background;
    let mut back: Vec<tiny_skia::Path> = vec![];
    let mut main: Vec<tiny_skia::Path> = vec![];
    let mut detail: Vec<(tiny_skia::Path, [u8; 4])> = vec![];
    match ann.style {
        BoxStyle::Box => main.extend(rounded_rect(x, y, bw, bh, ann.corner * scale)),
        BoxStyle::Pill => main.extend(rounded_rect(x, y, bw, bh, bh / 2.0)),
        BoxStyle::Speech => {
            main.extend(rounded_rect(x, y, bw, bh, (ann.corner * scale).max(bh * 0.18)));
            let (tx, ty) = (cx + ann.tail.0 * bw, cy + ann.tail.1 * bh);
            // the tail leaves from the side facing the tip
            let vertical = (ann.tail.1.abs() * bh) / (bh / 2.0) >= (ann.tail.0.abs() * bw) / (bw / 2.0);
            let base = if vertical {
                // tall, narrow boxes (several short lines): keep the bounds ordered
                let lo = x + (bh * 0.3).min(bw * 0.3);
                let hi = (x + bw - (bh * 0.3).min(bw * 0.3)).max(lo);
                let ex = (cx + ann.tail.0 * bw * 0.4).clamp(lo, hi);
                let ey = if ann.tail.1 > 0.0 { y + bh - 2.0 } else { y + 2.0 };
                let half = (bw * 0.07).clamp(bh * 0.12, bh * 0.35).min(bw * 0.4);
                [(ex - half, ey), (ex + half, ey)]
            } else {
                let ey = (cy + ann.tail.1 * bh * 0.4).clamp(y + bh * 0.25, (y + bh - bh * 0.25).max(y + bh * 0.25));
                let ex = if ann.tail.0 > 0.0 { x + bw - 2.0 } else { x + 2.0 };
                let half = bh * 0.16;
                [(ex, ey - half), (ex, ey + half)]
            };
            main.extend(poly(&[base[0], (tx, ty), base[1]]));
        }
        BoxStyle::Thought => {
            // a cloud: an oval body edged with puffs, and bubbles to the tip
            let (rx, ry) = (bw / 2.0, bh / 2.0);
            if let Some(r) = Rect::from_xywh(x, y, bw, bh) {
                main.extend(PathBuilder::from_oval(r));
            }
            let n = ((bw + bh) / (bh * 0.32)).clamp(8.0, 40.0) as usize;
            let pr = bh * 0.24;
            for i in 0..n {
                let a = i as f32 / n as f32 * std::f32::consts::TAU;
                main.extend(PathBuilder::from_circle(cx + rx * 0.98 * a.cos(), cy + ry * 0.98 * a.sin(), pr * (1.0 + 0.15 * ((i * 7 % 3) as f32 - 1.0))));
            }
            let (tx, ty) = (cx + ann.tail.0 * bw, cy + ann.tail.1 * bh);
            for (k, r) in [(0.55, bh * 0.13), (0.78, bh * 0.09), (1.0, bh * 0.06)] {
                // bubbles from the cloud's edge towards the tip
                let ex = cx + (tx - cx) * (0.55 + 0.45 * k);
                let ey = cy + (ty - cy) * (0.55 + 0.45 * k);
                main.extend(PathBuilder::from_circle(ex, ey, r));
            }
        }
        BoxStyle::Burst => {
            let (rx, ry) = (bw / 2.0 * 1.38, bh / 2.0 * 1.75);
            let n = 22;
            let pts: Vec<(f32, f32)> = (0..n * 2)
                .map(|i| {
                    let a = i as f32 / (n * 2) as f32 * std::f32::consts::TAU;
                    let k = if i % 2 == 0 { 1.0 } else { 0.8 };
                    (cx + rx * k * a.cos(), cy + ry * k * a.sin())
                })
                .collect();
            main.extend(poly(&pts));
        }
        BoxStyle::Banner => {
            let e = bh * 0.55;
            main.extend(poly(&[(x - e, y), (x + bw + e, y), (x + bw + e * 0.55, cy), (x + bw + e, y + bh), (x - e, y + bh), (x - e * 0.55, cy)]));
        }
        BoxStyle::ArrowTag => {
            let e = bh * 0.5;
            let r = (ann.corner * scale).min(bh * 0.3);
            let mut pb = PathBuilder::new();
            pb.move_to(x - e + r, y);
            pb.line_to(x + bw, y);
            pb.line_to(x + bw + e, cy);
            pb.line_to(x + bw, y + bh);
            pb.line_to(x - e + r, y + bh);
            pb.quad_to(x - e, y + bh, x - e, y + bh - r);
            pb.line_to(x - e, y + r);
            pb.quad_to(x - e, y, x - e + r, y);
            pb.close();
            main.extend(pb.finish());
        }
        BoxStyle::Ribbon => {
            let e = bh * 0.75;
            let d = bh * 0.3;
            // tails behind, lower down, with a notch
            back.extend(poly(&[(x - e, y + d), (x + bh * 0.2, y + d), (x + bh * 0.2, y + bh + d), (x - e, y + bh + d), (x - e + bh * 0.35, y + bh / 2.0 + d)]));
            back.extend(poly(&[(x + bw + e, y + d), (x + bw - bh * 0.2, y + d), (x + bw - bh * 0.2, y + bh + d), (x + bw + e, y + bh + d), (x + bw + e - bh * 0.35, y + bh / 2.0 + d)]));
            main.extend(Rect::from_xywh(x, y, bw, bh).map(PathBuilder::from_rect));
            // folds
            detail.extend(poly(&[(x, y + bh), (x + bh * 0.2, y + bh + d), (x + bh * 0.2, y + bh)]).map(|p| (p, darker(bg, 0.45))));
            detail.extend(poly(&[(x + bw, y + bh), (x + bw - bh * 0.2, y + bh + d), (x + bw - bh * 0.2, y + bh)]).map(|p| (p, darker(bg, 0.45))));
        }
        BoxStyle::Oval => {
            if let Some(r) = Rect::from_xywh(cx - bw / 2.0 * 1.42, cy - bh / 2.0 * 1.5, bw * 1.42, bh * 1.5) {
                main.extend(PathBuilder::from_oval(r));
            }
        }
        BoxStyle::Sticky => {
            let f = bh * 0.28;
            let sh = bh * 0.06;
            detail.extend(poly(&[(x + sh, y + sh * 1.3), (x + bw + sh, y + sh * 1.3), (x + bw + sh, y + bh + sh * 1.3 - f), (x + bw + sh - f, y + bh + sh * 1.3), (x + sh, y + bh + sh * 1.3)]).map(|p| (p, [0, 0, 0, 60])));
            main.extend(poly(&[(x, y), (x + bw, y), (x + bw, y + bh - f), (x + bw - f, y + bh), (x, y + bh)]));
            detail.extend(poly(&[(x + bw, y + bh - f), (x + bw - f, y + bh - f), (x + bw - f, y + bh)]).map(|p| (p, darker(bg, 0.75))));
        }
    }
    let paint = |c: [u8; 4]| {
        let mut p = Paint::default();
        p.set_color_rgba8(c[0], c[1], c[2], c[3]);
        p.anti_alias = true;
        p
    };
    let id = Transform::identity();
    // shadows/details that sit behind everything
    if ann.style == BoxStyle::Sticky {
        for (p, c) in detail.iter().take(1) {
            pm.fill_path(p, &paint(*c), FillRule::Winding, id, None);
        }
    }
    // outline: fill every part in the outline colour, grown by the stroke,
    // so overlapping parts (cloud puffs, tails) share one clean edge
    let ow = ann.outline_width * scale;
    if ann.outline[3] > 0 && ow > 0.0 {
        let op = paint(ann.outline);
        let st = Stroke { width: ow * 2.0, line_join: tiny_skia::LineJoin::Round, ..Default::default() };
        for p in back.iter().chain(main.iter()) {
            pm.stroke_path(p, &op, &st, id, None);
            pm.fill_path(p, &op, FillRule::Winding, id, None);
        }
    }
    if bg[3] > 0 {
        let bp = paint(darker(bg, 0.7));
        for p in &back {
            pm.fill_path(p, &bp, FillRule::Winding, id, None);
        }
        let mp = paint(bg);
        for p in &main {
            pm.fill_path(p, &mp, FillRule::Winding, id, None);
        }
        let skip = usize::from(ann.style == BoxStyle::Sticky);
        for (p, c) in detail.iter().skip(skip) {
            pm.fill_path(p, &paint(*c), FillRule::Winding, id, None);
        }
    }
}

pub fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    let mut pb = PathBuilder::new();
    if r <= 0.5 {
        pb.push_rect(Rect::from_xywh(x, y, w, h)?);
        return pb.finish();
    }
    let k = 0.5523 * r;
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

// ---------------------------------------------------------------- compositor

/// What a decoder has to deliver for a clip.
struct Want {
    proxy: Option<crate::proxy::Proxy>,
    w: u32,
    h: u32,
    ds: f32,
    fps: f64,
    speed: f64,
}

#[derive(Default)]
pub struct Renderer {
    decoders: HashMap<Id, VideoDecoder>,
    images: HashMap<Id, Pixmap>,
    /// Cursor images from editable-cursor recordings, by (media, serial).
    cursor_imgs: HashMap<(Id, u32), (Pixmap, Pixmap)>,
    /// Rasterised emoji by (file, size).
    emoji_cache: HashMap<(String, u32), Option<Pixmap>>,
    luts: HashMap<PathBuf, Option<std::sync::Arc<crate::color::Cube>>>,
    /// Reused clip mask (crop / rounded corners), cleared per use.
    mask_buf: Option<tiny_skia::Mask>,
    /// Reused full-frame layer for clips with masked or filtered transitions.
    scratch: Option<Pixmap>,
    pub text: TextEngine,
    /// Show preview copies of videos where they exist (see [`crate::proxy`]),
    /// carry decoders over cuts and start the next clip's early. Only for
    /// the editor's preview: exports read the originals.
    pub preview: bool,
    /// Clips on screen in the frame being drawn: their decoders are taken.
    active: Vec<Id>,
    /// The clock is running: don't wait for videos and pictures longer than
    /// this, draw everything else on time.
    pub deadline: Option<Instant>,
    /// Says when what is being drawn isn't needed any more, and whether it
    /// said so during the last drawing.
    give_up: Option<GiveUp>,
    gave_up: bool,
    /// Time spent waiting for videos.
    waited: std::time::Duration,
    /// How long the picture being drawn has been waiting for a video that
    /// hasn't begun to come, in seconds.
    late: f64,
    /// How long a file took to its first frame, by size.
    startup: HashMap<(PathBuf, u32, u32), f64>,
    /// Pictures being loaded meanwhile.
    loading: HashMap<Id, Receiver<Option<Pixmap>>>,
    /// Half, a quarter… of the size of those pictures.
    smaller: HashMap<Id, Vec<Pixmap>>,
    /// Frame counter, and when each picture was last used.
    frame_no: u64,
    image_used: HashMap<Id, u64>,
    /// Pictures that can't be read.
    image_bad: HashMap<Id, PathBuf>,
    /// The file each loaded picture came from.
    image_src: HashMap<Id, PathBuf>,
    /// Consecutive frames are being asked for (playback).
    pub playing: bool,
    /// Decoders pace themselves at real time (preview playback).
    pub realtime: bool,
}


/// Size of a clip's content in canvas units (before its own scale).
pub fn content_size(p: &Project, clip: &Clip, text: &mut TextEngine) -> (f32, f32) {
    match &clip.content {
        ClipContent::Media { media_id } => p
            .media(*media_id)
            .map(|m| (m.width.max(1) as f32, m.height.max(1) as f32))
            .unwrap_or((1.0, 1.0)),
        ClipContent::Text(t) => text.measure(t),
        ClipContent::Shape(s) => (s.w, s.h),
    }
}

/// Zoom-n-pan view transform for an output `out_w` pixels wide, and the
/// zoom factor (>= 1).
pub fn view_transform(p: &Project, t: f64, out_w: f32) -> (Transform, f32) {
    let (z, zx, zy) = p.zoom_at(t);
    if z <= 1.001 {
        return (Transform::identity(), 1.0);
    }
    let k = out_w / p.width as f32;
    let out_h = out_w * p.height as f32 / p.width as f32;
    let (cx, cy) = clamp_zoom_centre(p, z, zx, zy);
    let ts = Transform::from_translate(out_w / 2.0, out_h / 2.0)
        .pre_scale(z, z)
        .pre_translate(-cx * k, -cy * k);
    (ts, z)
}

/// Keep the zoomed view inside the canvas.
pub fn clamp_zoom_centre(p: &Project, z: f32, cx: f32, cy: f32) -> (f32, f32) {
    let w = p.width as f32;
    let h = p.height as f32;
    let half_w = w / (2.0 * z.max(1.0));
    let half_h = h / (2.0 * z.max(1.0));
    (cx.clamp(half_w, w - half_w), cy.clamp(half_h, h - half_h))
}

/// Clip-local -> output-device transform.
pub fn clip_transform(p: &Project, c: &Clip, t: f64, k: f32, size: (f32, f32)) -> (Transform, f32) {
    let fx = transitions::clip_fx(p, c, t, size);
    clip_transform_fx(c, t, k, size, &fx)
}

pub fn clip_transform_fx(c: &Clip, t: f64, k: f32, size: (f32, f32), fx: &transitions::Fx) -> (Transform, f32) {
    let x = c.xform_at(t);
    let s = x.scale * fx.scale * k;
    let (px, py) = (fx.pivot.0 * size.0, fx.pivot.1 * size.1);
    let ts = Transform::from_translate((x.cx + fx.dx) * k, (x.cy + fx.dy) * k)
        .pre_rotate(x.rotation + fx.rot)
        .pre_scale(s, s)
        .pre_translate(px, py)
        .pre_scale(fx.sx, fx.sy)
        .pre_translate(-px, -py)
        .pre_translate(-size.0 / 2.0, -size.1 / 2.0);
    (ts, (c.opacity * fx.opacity).clamp(0.0, 1.0))
}

/// The clip that `clip` comes in over: one that ends right where it starts,
/// while its incoming transition runs. With the moment of it to show (its
/// last picture) and how much of it is left.
fn clip_behind<'a>(p: &Project, track: &'a crate::model::Track, clip: &Clip, t: f64) -> Option<(&'a Clip, f64, f32)> {
    let tr = clip.trans_in.filter(|tr| tr.duration > 0.0)?;
    let tout = clip.trans_out.map(|t| t.duration).unwrap_or(0.0);
    let fit = if tr.duration + tout > clip.duration as f32 { clip.duration as f32 / (tr.duration + tout) } else { 1.0 };
    let prog = (t - clip.start) as f32 / (tr.duration * fit);
    if prog >= 1.0 {
        return None;
    }
    let frame = 1.0 / p.fps.max(1) as f64;
    let prev = track.clips.iter().find(|c| c.id != clip.id && (c.end() - clip.start).abs() < frame * 0.5 && !c.hide_video)?;
    // (one that leaves with a transition of its own is gone by now)
    if prev.trans_out.is_some_and(|t| t.duration > 0.0) {
        return None;
    }
    let whole = |c: &Clip| match c.media_id().and_then(|m| p.media(m)) {
        Some(m) if m.has_video() => {
            let x = c.xform_at(clip.start);
            let (w, h) = (m.width as f32 * x.scale, m.height as f32 * x.scale);
            Some((x.cx - w / 2.0, x.cy - h / 2.0, x.cx + w / 2.0, x.cy + h / 2.0, x.rotation))
        }
        _ => None,
    };
    // is it covered completely in the end? Then it simply stays; what sticks
    // out has to fade away
    let see_through = clip.look.chroma || clip.opacity < 1.0 || clip.look.crop != [0.0; 4];
    let covered = match (whole(prev), whole(clip)) {
        (Some(a), Some(b)) => !see_through && a.4 == b.4 && a.0 >= b.0 - 2.0 && a.1 >= b.1 - 2.0 && a.2 <= b.2 + 2.0 && a.3 <= b.3 + 2.0,
        _ => false,
    };
    let at = (prev.end() - frame * 0.5).max(prev.start);
    Some((prev, at, if covered { 1.0 } else { 1.0 - prog.clamp(0.0, 1.0) }))
}

/// Build the visible-area mask for a clip's reveals into `buf`. With an in
/// and an out reveal at once the two masks intersect. Returns false when the
/// clip has no reveal (draw unmasked).
pub(crate) fn reveal_mask(buf: &mut Option<tiny_skia::Mask>, reveals: &[transitions::Reveal], out_w: u32, out_h: u32, size: (f32, f32), ts: Transform) -> bool {
    let mut have_mask = false;
    for rv in reveals {
        if buf.as_ref().map(|m| m.width() != out_w || m.height() != out_h).unwrap_or(true) {
            *buf = tiny_skia::Mask::new(out_w, out_h);
        }
        let Some(m) = buf.as_mut() else { return false };
        let piece = match rv {
            transitions::Reveal::Path(path, rule) => {
                if !have_mask {
                    m.clear();
                    m.fill_path(path, *rule, true, ts);
                    None
                } else {
                    let mut extra = tiny_skia::Mask::new(out_w, out_h);
                    if let Some(e) = extra.as_mut() {
                        e.fill_path(path, *rule, true, ts);
                    }
                    extra
                }
            }
            transitions::Reveal::Soft { from, to } => soft_mask(out_w, out_h, *from, *to, size, ts),
        };
        match piece {
            Some(pm) if have_mask => {
                for (a, b) in m.data_mut().iter_mut().zip(pm.data()) {
                    *a = ((*a as u16 * *b as u16 + 127) / 255) as u8;
                }
            }
            Some(pm) => m.data_mut().copy_from_slice(pm.data()),
            None => {}
        }
        have_mask = true;
    }
    have_mask
}

/// XFixes cursor image (premultiplied ARGB) to a pixmap plus a black
/// silhouette for its drop shadow.
fn cursor_pixmaps(img: &media::CursorImage) -> Option<(Pixmap, Pixmap)> {
    let (w, h) = (img.w as u32, img.h as u32);
    if w == 0 || h == 0 || img.argb.len() < (w * h) as usize {
        return None;
    }
    let mut pm = Pixmap::new(w, h)?;
    let mut sh = Pixmap::new(w, h)?;
    for ((d, s), v) in pm.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(sh.data_mut().as_chunks_mut::<4>().0.iter_mut()).zip(&img.argb) {
        let a = (v >> 24) as u8;
        d[0] = ((v >> 16) as u8).min(a);
        d[1] = ((v >> 8) as u8).min(a);
        d[2] = (*v as u8).min(a);
        d[3] = a;
        s[3] = a;
    }
    Some((pm, sh))
}

#[allow(clippy::too_many_arguments)]
fn draw_click(out: &mut Pixmap, kind: crate::model::ClickFx, px: f32, py: f32, prog: f32, sc: f32, color: [u8; 4], opacity: f32) {
    use crate::model::ClickFx as C;
    let fade = (1.0 - prog) * opacity;
    let mut paint = paint_rgba([color[0], color[1], color[2], (color[3] as f32 * fade) as u8]);
    paint.anti_alias = true;
    let stroke = |w: f32| tiny_skia::Stroke { width: (w * sc).max(1.0), line_cap: tiny_skia::LineCap::Round, ..Default::default() };
    let ease = 1.0 - (1.0 - prog).powi(3);
    match kind {
        C::None => {}
        C::Rings => {
            for (delay, w) in [(0.0, 3.0), (0.2, 2.0)] {
                let p = ((prog - delay) / (1.0 - delay)).clamp(0.0, 1.0);
                if p <= 0.0 {
                    continue;
                }
                if let Some(c) = PathBuilder::from_circle(px, py, (8.0 + 38.0 * (1.0 - (1.0 - p).powi(3))) * sc) {
                    out.stroke_path(&c, &paint, &stroke(w), Transform::identity(), None);
                }
            }
        }
        C::Ripple => {
            let mut p2 = paint.clone();
            p2.set_color_rgba8(color[0], color[1], color[2], (color[3] as f32 * fade * 0.45) as u8);
            if let Some(c) = PathBuilder::from_circle(px, py, (6.0 + 44.0 * ease) * sc) {
                out.fill_path(&c, &p2, FillRule::Winding, Transform::identity(), None);
                out.stroke_path(&c, &paint, &stroke(1.5), Transform::identity(), None);
            }
        }
        C::Burst => {
            let mut pb = PathBuilder::new();
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::PI / 4.0;
                let (r0, r1) = ((10.0 + 22.0 * ease) * sc, (10.0 + 22.0 * ease + 14.0 * (1.0 - prog)) * sc);
                pb.move_to(px + r0 * a.cos(), py + r0 * a.sin());
                pb.line_to(px + r1 * a.cos(), py + r1 * a.sin());
            }
            if let Some(p) = pb.finish() {
                out.stroke_path(&p, &paint, &stroke(3.0), Transform::identity(), None);
            }
        }
        C::Target => {
            if let Some(c) = PathBuilder::from_circle(px, py, (50.0 - 40.0 * ease) * sc) {
                out.stroke_path(&c, &paint, &stroke(3.0), Transform::identity(), None);
            }
        }
        C::Dot => {
            if let Some(c) = PathBuilder::from_circle(px, py, 10.0 * sc * (1.0 + 0.3 * prog)) {
                out.fill_path(&c, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
    }
}

fn soft_mask(w: u32, h: u32, from: (f32, f32), to: (f32, f32), size: (f32, f32), ts: Transform) -> Option<tiny_skia::Mask> {
    let mut pm = Pixmap::new(w, h)?;
    let paint = Paint {
        shader: tiny_skia::LinearGradient::new(
        tiny_skia::Point::from_xy(from.0, from.1),
        tiny_skia::Point::from_xy(to.0 + 0.01, to.1 + 0.01),
        vec![tiny_skia::GradientStop::new(0.0, Color::BLACK), tiny_skia::GradientStop::new(1.0, Color::TRANSPARENT)],
        tiny_skia::SpreadMode::Pad,
        Transform::identity(),
        )?,
        ..Default::default()
    };
    pm.fill_rect(Rect::from_xywh(0.0, 0.0, size.0.max(1.0), size.1.max(1.0))?, &paint, ts, None);
    Some(tiny_skia::Mask::from_pixmap(pm.as_ref(), tiny_skia::MaskType::Alpha))
}

fn paint_rgba(c: [u8; 4]) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color_rgba8(c[0], c[1], c[2], c[3]);
    p.anti_alias = true;
    p
}

fn with_alpha(c: [u8; 4], o: f32) -> [u8; 4] {
    [c[0], c[1], c[2], (c[3] as f32 * o).round() as u8]
}

/// Decode an image file to premultiplied RGBA.
fn load_image(path: &Path, most: u32) -> Option<Pixmap> {
    let (w, h, mut data) = media::grab_frame(path, 0.0, most, most).ok()?;
    for px in data.as_chunks_mut::<4>().0.iter_mut() {
        let a = px[3] as u32;
        for c in &mut px[..3] {
            *c = ((*c as u32 * a + 127) / 255) as u8;
        }
    }
    Pixmap::from_vec(data, tiny_skia::IntSize::from_wh(w, h)?)
}

impl Renderer {
    pub fn new(realtime: bool) -> Self {
        Self { realtime, ..Default::default() }
    }

    /// For the editor's preview: uses preview copies where they exist.
    pub fn for_preview(playing: bool) -> Self {
        Self { preview: true, playing, ..Default::default() }
    }

    /// Use `pm` (premultiplied) as the picture for image media `id`.
    pub fn preload_image(&mut self, id: Id, pm: Pixmap) {
        self.images.insert(id, pm);
        self.smaller.remove(&id);
    }

    fn lut(&mut self, look: &Look) -> Option<std::sync::Arc<crate::color::Cube>> {
        let p = look.lut.as_ref()?;
        if self.luts.len() >= 8 && !self.luts.contains_key(p) {
            self.luts.clear();
        }
        self.luts
            .entry(p.clone())
            .or_insert_with(|| crate::color::Cube::load(p).ok().map(std::sync::Arc::new))
            .clone()
    }

    fn image(&mut self, m: &MediaItem) -> Option<&Pixmap> {
        // (the ids of another project mean other pictures)
        if self.image_src.get(&m.id).is_some_and(|p| *p != m.path) {
            self.images.remove(&m.id);
            self.image_src.remove(&m.id);
            self.loading.remove(&m.id);
        }
        // (one that can't be read isn't tried again for every frame)
        if self.image_bad.get(&m.id).is_some_and(|p| *p == m.path) {
            return None;
        }
        let most = if self.preview { 1920 } else { 4096 };
        if !self.images.contains_key(&m.id) {
            let pm = match self.deadline {
                None => match self.loading.remove(&m.id) {
                    Some(rx) => rx.recv().unwrap_or(None),
                    None => load_image(&m.path, most),
                },
                Some(_) => {
                    let rx = self.loading.entry(m.id).or_insert_with(|| {
                        let (tx, rx) = channel();
                        let path = m.path.clone();
                        std::thread::spawn(move || {
                            let _ = tx.send(load_image(&path, most));
                        });
                        rx
                    });
                    self.image_src.insert(m.id, m.path.clone());
                    match rx.try_recv() {
                        Ok(r) => r,
                        Err(TryRecvError::Empty) => return None,
                        Err(TryRecvError::Disconnected) => None,
                    }
                }
            };
            let Some(pm) = pm else {
                self.loading.remove(&m.id);
                self.image_bad.insert(m.id, m.path.clone());
                return None;
            };
            self.loading.remove(&m.id);
            self.images.insert(m.id, pm);
            self.smaller.remove(&m.id);
            self.image_src.insert(m.id, m.path.clone());
            // over the limit: the ones not used for longest go (never one
            // that was used in this or the last few frames)
            const MOST: usize = 300 << 20;
            while self.images.values().map(|p| p.data().len()).sum::<usize>() > MOST {
                let old = self.images.keys().filter(|k| **k != m.id).min_by_key(|k| self.image_used.get(k).copied().unwrap_or(0)).copied();
                match old {
                    Some(k) if self.image_used.get(&k).copied().unwrap_or(0) + 8 < self.frame_no => {
                        self.images.remove(&k);
                        self.smaller.remove(&k);
                    }
                    _ => break,
                }
            }
        }
        self.image_used.insert(m.id, self.frame_no);
        self.images.get(&m.id)
    }

    fn video_frame(&mut self, clip_id: Id, m: &MediaItem, src_t: f64, ds: f32, fps: f64, speed: f64) -> Option<&Pixmap> {
        let want = self.want(m, ds, fps, speed);
        self.ready_decoder(clip_id, m, src_t, &want, false)?;
        let patience = Patience { deadline: self.deadline, give_up: self.give_up.clone() };
        let d = self.decoders.get_mut(&clip_id)?;
        d.frame_at(src_t, &patience, &mut self.waited);
        if d.next_idx == 0 && !d.eof && d.first_after.load(Ordering::Relaxed) == 0 {
            self.late = self.late.max(d.wanted.get_or_insert_with(Instant::now).elapsed().as_secs_f64());
        }
        let fr = d.have.then_some(&d.cur);
        if self.give_up.as_ref().is_some_and(|g| g()) {
            self.gave_up = true;
        }
        fr
    }

    /// What a decoder for this file has to deliver.
    fn want(&self, m: &MediaItem, ds: f32, fps: f64, speed: f64) -> Want {
        let proxy = if self.preview { crate::proxy::ready(&m.path) } else { None };
        let (w, h) = dec_size(m, ds);
        // frames per second of the *source*: one for every frame shown (a
        // sped-up clip needs fewer, a slowed-down one can use more)
        Want { proxy, w, h, ds, fps: (fps / speed.max(0.01)).clamp(0.5, 480.0), speed: speed.max(0.01) }
    }

    fn fits(&self, d: &VideoDecoder, m: &MediaItem, want: &Want) -> bool {
        if d.src != m.path || (d.fps - want.fps).abs() > 1e-6 {
            return false;
        }
        match &want.proxy {
            // (a copy that has just become ready is picked up at the next jump)
            Some(p) if d.w == p.w && d.h == p.h => true,
            // without a copy a restart is slow: rather a little soft for a moment
            _ if self.preview => d.w >= want.w * 11 / 20 && d.w <= want.w * 2 + 2,
            _ => d.w >= want.w && d.h >= want.h && d.w <= want.w * 8 / 5 + 2,
        }
    }

    /// Make sure the clip has a decoder that can show source time `src_t` big
    /// enough: the one it has, one a finished clip of the same file leaves
    /// behind, or a new one. `early`: for a clip that is still to come.
    fn ready_decoder(&mut self, clip_id: Id, m: &MediaItem, src_t: f64, want: &Want, early: bool) -> Option<()> {
        let running = self.deadline.is_some();
        // how long this file takes to its first frame, as it turns out
        for d in self.decoders.values() {
            // (0: not yet; 1: noted already. It must never go back to 0, or
            // the reader would report the decoder's age as its start-up time)
            let ms = d.first_after.load(Ordering::Relaxed);
            if ms > 1 {
                self.startup.insert((d.src.clone(), d.w, d.h), ms as f64 / 1000.0);
                crate::log::slow("opening a video", std::time::Duration::from_millis(ms as u64), 1.0);
                d.first_after.store(1, Ordering::Relaxed);
            }
        }
        let had = self.decoders.get(&clip_id).map(|d| self.fits(d, m, want));
        let usable = had == Some(true) && self.decoders.get(&clip_id).is_some_and(|d| d.reaches(src_t) || (running && d.starting(src_t, want.speed)));
        if usable {
            return Some(());
        }
        let old = self.decoders.remove(&clip_id);
        // the clip before a cut has often just been here (never one that is
        // waiting for a clip of its own)
        let heir = if self.preview && !early {
            self.decoders
                .iter()
                .filter(|(id, d)| !self.active.contains(id) && d.next_idx > 0 && self.fits(d, m, want) && d.reaches(src_t))
                .min_by_key(|(_, d)| (d.index(src_t) - d.next_idx).abs())
                .map(|(id, _)| *id)
        } else {
            None
        };
        let mut d = match heir {
            Some(id) => self.decoders.remove(&id)?,
            None => {
                let (path, w, h) = match &want.proxy {
                    Some(p) => (&p.path, p.w, p.h),
                    // exact size first; if that keeps changing, a step up
                    None if had == Some(false) => {
                        let (w, h) = dec_size(m, step_scale(want.ds));
                        (&m.path, w, h)
                    }
                    None => (&m.path, want.w, want.h),
                };
                // while the clock runs, a decoder that starts here is late
                // before its first frame: start it where the playhead will be
                let lead = if running && !early {
                    (self.takes(m) * 1.25).clamp(0.25, MOST_LEAD) * want.speed
                } else {
                    0.0
                };
                let mut d = VideoDecoder::new(path, src_t.max(0.0) + lead, w, h, want.fps, self.realtime, self.read_ahead())?;
                d.src = m.path.clone();
                // (reading on is quicker than starting again: a lot, where
                // starting takes long)
                d.ahead = if want.proxy.is_some() { 0.75f64 } else { 3.0 }.max(self.takes(m) * 1.5) * want.speed.max(1.0);
                d.lead = if early { 1e-3 } else { lead };
                d
            }
        };
        // meanwhile the last picture stays (never for a still picture: it
        // would be the wrong one)
        if let Some(mut o) = old.filter(|o| running && o.have && !d.have && o.src == d.src)
            && matches!(d.frames, Frames::Ahead(..))
        {
            std::mem::swap(&mut d.cur, &mut o.cur);
            d.have = true;
        }
        // none at all yet: rather than nothing (black), what another clip has
        // just shown of the same video around this moment
        if running
            && !early
            && !d.have
            && let Some(o) = self.decoders.values().find(|o| o.have && o.src == d.src && (o.w, o.h) == (d.w, d.h) && (o.start + (o.next_idx - 1) as f64 / o.fps - src_t).abs() < 2.0)
        {
            d.cur.data_mut().copy_from_slice(o.cur.data());
            d.have = true;
        }
        self.decoders.insert(clip_id, d);
        Some(())
    }

    /// How long this file takes to its first frame, in seconds.
    fn takes(&self, m: &MediaItem) -> f64 {
        self.startup.iter().filter(|(k, _)| k.0 == m.path).map(|(_, s)| *s).reduce(f64::max).unwrap_or(0.2)
    }

    fn read_ahead(&self) -> usize {
        match (self.preview, &self.give_up) {
            (true, _) => READ_AHEAD,
            // the exact picture: read on a thread, so it can be given up
            (false, Some(_)) => 1,
            // an export: every frame counts
            (false, None) => 0,
        }
    }

    /// Start a drawing that can be called off: it returns early, with
    /// whatever is there, once `give_up` says so.
    pub fn can_give_up(&mut self, give_up: Option<GiveUp>) {
        self.give_up = give_up;
        self.gave_up = false;
    }

    /// How long the last picture has been waiting for a video that hasn't
    /// begun to come, in seconds (0: nothing is late).
    pub fn late(&self) -> f64 {
        self.late
    }

    /// Let go of the decoders; pictures and fonts stay loaded.
    pub fn rest(&mut self) {
        self.rest_for(None);
    }

    /// The same, before playing from `t` on: those that are ready for a clip
    /// that comes later stay.
    pub fn rest_for(&mut self, next: Option<(&Project, f64)>) {
        self.late = 0.0;
        self.decoders.retain(|id, d| {
            next.is_some_and(|(p, t)| d.next_idx == 0 && !d.eof && p.clip(*id).is_some_and(|c| c.start > t && (d.start - c.src_at(c.start).max(0.0) - d.lead).abs() < 0.01 && d.lead < 0.01))
        });
        self.image_bad.clear();
        self.deadline = None;
    }

    /// Was the last drawing called off (so it isn't complete)?
    pub fn gave_up(&self) -> bool {
        self.gave_up
    }

    /// Time spent waiting for videos since this was last asked.
    pub fn take_waited(&mut self) -> std::time::Duration {
        std::mem::take(&mut self.waited)
    }

    /// Start decoding clips that are about to come up, so playback doesn't
    /// stop at the cut to wait for them.
    fn prewarm(&mut self, p: &Project, t: f64, k: f32, z: f32, used: &mut Vec<Id>) {
        const AHEAD: f64 = 1.5;
        let slowest = self.startup.values().copied().fold(0.0, f64::max);
        let ahead = (slowest * 1.6 + 0.5).clamp(AHEAD, MOST_LEAD);
        let mut started = 0;
        for track in p.tracks.iter().filter(|tr| !tr.hidden) {
            for clip in track.clips.iter().filter(|c| !c.hide_video && c.start > t && c.start <= t + ahead) {
                let Some(m) = clip.media_id().and_then(|id| p.media(id)) else { continue };
                if m.kind == MediaKind::Image {
                    self.image(m);
                }
                if m.kind != MediaKind::Video {
                    continue;
                }
                let at = clip.xform_at(clip.start);
                let ds = (at.scale * k * z).min(1.0);
                let want = self.want(m, ds, p.fps as f64, clip.speed);
                let mine = self.decoders.contains_key(&clip.id);
                // a cut within one shot: the running decoder carries on (only
                // if the clip it belongs to ends there: one on another track
                // goes on needing it)
                let ends = |id: &Id| p.clip(*id).is_none_or(|c| c.end() <= clip.start + 1e-6);
                // (with a transition both are seen for a while: each needs
                // its own)
                let both = clip_behind(p, track, clip, clip.start).is_some();
                let carried = !mine
                    && !both
                    && self.decoders.iter().any(|(id, d)| {
                        d.next_idx > 0 && ends(id) && self.fits(d, m, &want) && {
                            let at = d.start + d.next_idx as f64 / d.fps;
                            let then = clip.src_at(clip.start);
                            then >= at - 0.05 && then <= at + (clip.start - t) * clip.speed + 0.3
                        }
                    });
                if !mine && (carried || started >= 2 || (clip.start > t + AHEAD && self.decoders.len() >= 8)) {
                    continue;
                }
                if !mine {
                    started += 1;
                    let _ = self.ready_decoder(clip.id, m, clip.src_at(clip.start), &want, true);
                }
                used.push(clip.id);
            }
        }
    }

    /// The cursor and its effects, kept inside a cropped picture.
    #[allow(clippy::too_many_arguments)]
    fn draw_cursor(&mut self, out: &mut Pixmap, m: &crate::model::MediaItem, clip: &Clip, t: f32, ts: Transform, size: (f32, f32), opacity: f32) {
        let [l, tp, r, b] = clip.look.crop;
        if m.cursor_log.is_none() || (l <= 0.0 && tp <= 0.0 && r <= 0.0 && b <= 0.0) {
            return self.draw_cursor_fx(out, m, &clip.cursor, t, ts, size, opacity);
        }
        let before = out.clone();
        self.draw_cursor_fx(out, m, &clip.cursor, t, ts, size, opacity);
        // put back what lies outside
        if let Some(rect) = Rect::from_ltrb(l, tp, (size.0 - r).max(l + 1.0), (size.1 - b).max(tp + 1.0))
            && let Some(mut mask) = tiny_skia::Mask::new(out.width(), out.height())
        {
            mask.fill_path(&PathBuilder::from_rect(rect), FillRule::Winding, true, ts);
            mask.invert();
            let pp = PixmapPaint { blend_mode: BlendMode::Source, ..Default::default() };
            out.draw_pixmap(0, 0, before.as_ref(), &pp, Transform::identity(), Some(&mask));
        }
    }

    /// Cursor effects for a screen recording with a cursor log: spotlight,
    /// magnifier, glow, highlight, the cursor itself (editable-cursor
    /// recordings) and click effects.
    #[allow(clippy::too_many_arguments)]
    fn draw_cursor_fx(&mut self, out: &mut Pixmap, m: &crate::model::MediaItem, c: &crate::model::CursorFx, t: f32, ts: Transform, size: (f32, f32), opacity: f32) {
        let Some(path) = &m.cursor_log else { return };
        let log = media::cursor_log_cached(path);
        let draw_cursor = log.layer && !c.hide_cursor && !log.images.is_empty();
        if !c.any() && !draw_cursor {
            return;
        }
        let Some((cx, cy)) = log.smooth_at(t, c.smoothing) else { return };
        let mut pt = [tiny_skia::Point::from_xy(cx, cy)];
        ts.map_points(&mut pt);
        let (px, py) = (pt[0].x, pt[0].y);
        // device pixels per recording pixel
        let sc = (ts.sx * ts.sx + ts.ky * ts.ky).sqrt().max(0.01);
        // the clip's outline on screen
        let quad = {
            let mut q = [(0.0, 0.0), (size.0, 0.0), (size.0, size.1), (0.0, size.1)].map(|(x, y)| tiny_skia::Point::from_xy(x, y));
            ts.map_points(&mut q);
            let mut pb = PathBuilder::new();
            pb.move_to(q[0].x, q[0].y);
            for p in &q[1..] {
                pb.line_to(p.x, p.y);
            }
            pb.close();
            pb.finish()
        };
        let col = |c: [u8; 4], a: f32| Color::from_rgba8(c[0], c[1], c[2], (c[3] as f32 * a.clamp(0.0, 1.0)) as u8);
        if c.spotlight
            && let Some(q) = &quad
        {
            let r = c.spot_radius * sc;
            let mut paint = Paint { anti_alias: true, ..Default::default() };
            if let Some(sh) = tiny_skia::RadialGradient::new(
                tiny_skia::Point::from_xy(px, py),
                0.0,
                tiny_skia::Point::from_xy(px, py),
                r,
                vec![
                    tiny_skia::GradientStop::new(0.0, Color::TRANSPARENT),
                    tiny_skia::GradientStop::new(0.75, Color::TRANSPARENT),
                    tiny_skia::GradientStop::new(1.0, Color::from_rgba(0.0, 0.0, 0.0, (c.spot_dim * opacity).clamp(0.0, 1.0)).unwrap_or(Color::BLACK)),
                ],
                tiny_skia::SpreadMode::Pad,
                Transform::identity(),
            ) {
                paint.shader = sh;
                out.fill_path(q, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
        if c.glow {
            let r = c.radius * 2.2 * sc;
            let mut paint = Paint { anti_alias: true, ..Default::default() };
            if let Some(sh) = tiny_skia::RadialGradient::new(
                tiny_skia::Point::from_xy(px, py),
                0.0,
                tiny_skia::Point::from_xy(px, py),
                r,
                vec![tiny_skia::GradientStop::new(0.0, col(c.color, 1.4 * opacity)), tiny_skia::GradientStop::new(1.0, Color::TRANSPARENT)],
                tiny_skia::SpreadMode::Pad,
                Transform::identity(),
            ) && let Some(circ) = PathBuilder::from_circle(px, py, r)
            {
                paint.shader = sh;
                out.fill_path(&circ, &paint, FillRule::Winding, Transform::identity(), None);
            }
        }
        if c.highlight
            && let Some(circ) = PathBuilder::from_circle(px, py, c.radius * sc)
        {
            out.fill_path(&circ, &paint_rgba(with_alpha(c.color, opacity)), FillRule::Winding, Transform::identity(), None);
        }
        if draw_cursor {
            let serial = log.sample(t).map(|s| s.4).unwrap_or(0);
            let img = log.images.iter().find(|i| i.serial == serial).or(log.images.first());
            if let Some(img) = img {
                let key = (m.id, img.serial);
                if !self.cursor_imgs.contains_key(&key)
                    && let Some(pair) = cursor_pixmaps(img)
                {
                    self.cursor_imgs.insert(key, pair);
                }
                if let Some((pm, shadow)) = self.cursor_imgs.get(&key) {
                    let s = sc * c.cursor_scale;
                    let at = Transform::from_translate(px, py).pre_scale(s, s).pre_translate(-(img.xhot as f32), -(img.yhot as f32));
                    let paint = PixmapPaint { opacity, blend_mode: BlendMode::SourceOver, quality: FilterQuality::Bicubic };
                    if c.shadow {
                        let sp = PixmapPaint { opacity: opacity * 0.45, ..paint };
                        out.draw_pixmap(0, 0, shadow.as_ref(), &sp, at.post_translate(3.0 * s, 4.0 * s), None);
                    }
                    out.draw_pixmap(0, 0, pm.as_ref(), &paint, at, None);
                }
            }
        }
        if c.magnify {
            let r = (c.mag_radius * sc).max(4.0);
            let src_r = r / c.mag_zoom.max(1.0);
            let (x0, y0) = ((px - src_r).floor() as i32, (py - src_r).floor() as i32);
            let side = (src_r * 2.0).ceil() as u32 + 2;
            if let Some(mut region) = Pixmap::new(side, side) {
                region.draw_pixmap(-x0, -y0, out.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                let z = c.mag_zoom.max(1.0);
                let st = Transform::from_translate(px, py).pre_scale(z, z).pre_translate(x0 as f32 - px, y0 as f32 - py);
                let paint = Paint {
                    anti_alias: true,
                    shader: tiny_skia::Pattern::new(region.as_ref(), tiny_skia::SpreadMode::Pad, FilterQuality::Bilinear, opacity, st),
                    ..Default::default()
                };
                if let Some(circ) = PathBuilder::from_circle(px, py, r) {
                    let mut shadow = paint_rgba([0, 0, 0, (70.0 * opacity) as u8]);
                    shadow.anti_alias = true;
                    if let Some(sh) = PathBuilder::from_circle(px + 3.0, py + 5.0, r + 2.0) {
                        out.fill_path(&sh, &shadow, FillRule::Winding, Transform::identity(), None);
                    }
                    out.fill_path(&circ, &paint, FillRule::Winding, Transform::identity(), None);
                    let mut ring = paint_rgba([255, 255, 255, (220.0 * opacity) as u8]);
                    ring.anti_alias = true;
                    out.stroke_path(&circ, &ring, &tiny_skia::Stroke { width: (2.5 * sc).max(1.5), ..Default::default() }, Transform::identity(), None);
                }
            }
        }
        // click effects
        const CLICK: f32 = 0.7;
        for (when, bit) in log.presses(t - CLICK, t) {
            let kind = if bit == 1 { c.left_click } else { c.right_click };
            let prog = ((t - when) / CLICK).clamp(0.0, 1.0);
            // where it was clicked, not where the pointer has gone since
            let mut at = [log.smooth_at(when, c.smoothing).map(|(x, y)| tiny_skia::Point::from_xy(x, y)).unwrap_or(tiny_skia::Point::from_xy(cx, cy))];
            ts.map_points(&mut at);
            draw_click(out, kind, at[0].x, at[0].y, prog, sc, c.click_color, opacity);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_clip(&mut self, out: &mut Pixmap, p: &Project, clip: &Clip, t: f64, ts: Transform, size: (f32, f32), opacity: f32, k: f32, z: f32, used: &mut Vec<Id>) {
        match &clip.content {
            ClipContent::Media { media_id } => {
                let Some(m) = p.media(*media_id) else { return };
                let src_t = clip.src_at(t);
                let ppaint = PixmapPaint {
                    opacity,
                    blend_mode: BlendMode::SourceOver,
                    quality: FilterQuality::Bilinear,
                };
                match m.kind {
                    MediaKind::Audio => {}
                    MediaKind::Image => {
                        let cube = self.lut(&clip.look);
                        let xs = clip.xform_at(t).scale;
                        let mut mask_buf = self.mask_buf.take();
                        if self.image(m).is_some() {
                            // much smaller on screen: from a smaller copy, or
                            // it looks jagged and shimmers when it moves
                            let sharp = xs * k * z * size.0;
                            let levels = self.smaller.entry(m.id).or_default();
                            let full = &self.images[&m.id];
                            let mut n = 0;
                            while sharp * 2.0 <= (full.width() >> n) as f32 && (full.width() >> (n + 1)) > 8 && (full.height() >> (n + 1)) > 8 {
                                if levels.len() <= n
                                    && let Some(half) = halve(if n == 0 { full } else { &levels[n - 1] })
                                {
                                    levels.push(half);
                                }
                                if levels.len() <= n {
                                    break;
                                }
                                n += 1;
                            }
                            let img = if n == 0 { full } else { &levels[n - 1] };
                            draw_media(out, &mut mask_buf, img, &clip.look, cube.as_deref(), ts, size, &ppaint, k * z, xs);
                        }
                        self.mask_buf = mask_buf;
                    }
                    MediaKind::Video => {
                        let ds = (clip.xform_at(t).scale * k * z).min(1.0);
                        used.push(clip.id);
                        let xs = clip.xform_at(t).scale;
                        let cube = self.lut(&clip.look);
                        let mut mask_buf = self.mask_buf.take();
                        if let Some(fr) = self.video_frame(clip.id, m, src_t, ds, p.fps as f64, clip.speed) {
                            draw_media(out, &mut mask_buf, fr, &clip.look, cube.as_deref(), ts, size, &ppaint, k * z, xs);
                        }
                        self.mask_buf = mask_buf;
                        self.draw_cursor(out, m, clip, src_t as f32, ts, size, opacity);
                    }
                }
            }
            ClipContent::Text(ann) if clip.behavior.is_some_and(|b| b.by_letter()) => {
                let b = clip.behavior.unwrap_or_else(|| crate::motion::BehaviorPreset::Fade.behavior());
                let dev_scale = (clip.xform_at(t).scale * k * z).max(0.01);
                let visible = if ann.typewriter > 0.0 {
                    let n = ann.text.chars().filter(|c| *c != '\n').count() as f64;
                    ((t - clip.start + ann.typed as f64) / ann.typewriter as f64 * n).ceil().max(0.0) as usize
                } else {
                    usize::MAX
                };
                let lt = (t - clip.start) as f32;
                let dur = clip.duration as f32;
                let canvas = (p.width as f32, p.height as f32);
                let seed = (t * p.fps.max(1) as f64) as u32;
                let Some(parts) = self.text.render_letters(ann, dev_scale) else { return };
                let (bw, bh) = (parts.bg.width() as f32, parts.bg.height() as f32);
                let ts2 = ts.pre_scale(size.0 / bw, size.1 / bh);
                let rs = bw / size.0.max(1.0); // box pixels per canvas unit
                let pp = |o: f32| PixmapPaint { opacity: o.clamp(0.0, 1.0), blend_mode: BlendMode::SourceOver, quality: FilterQuality::Bilinear };
                // the box itself moves as a whole
                let mut bfx = crate::transitions::Fx::default();
                let whole = crate::motion::Behavior { letters: false, during: crate::motion::During::None, ..b };
                crate::motion::apply_behavior(&mut bfx, &whole, lt, dur, canvas, size, seed);
                let bt = ts2
                    .pre_translate(bw / 2.0 + bfx.dx * rs, bh / 2.0 + bfx.dy * rs)
                    .pre_rotate(bfx.rot)
                    .pre_scale(bfx.scale * bfx.sx, bfx.scale * bfx.sy)
                    .pre_translate(-bw / 2.0, -bh / 2.0);
                out.draw_pixmap(0, 0, parts.bg.as_ref(), &pp(opacity * bfx.opacity), bt, None);
                // then each letter, staggered
                let n = parts.glyphs.len().max(1);
                let stg = b.stagger.clamp(0.0, 1.0).min((dur * 0.6) / n as f32);
                let ldur = (dur - stg * (n - 1) as f32).max(0.05);
                for (i, l) in parts.glyphs.iter().enumerate().filter(|(_, l)| l.ch < visible) {
                    let (gp, gx, gy) = (&l.pm, l.x, l.y);
                    let mut fx = crate::transitions::Fx::default();
                    let (gw, gh) = (gp.width() as f32, gp.height() as f32);
                    crate::motion::apply_behavior(&mut fx, &b, lt - i as f32 * stg, ldur, canvas, (gw / rs, gh / rs), seed.wrapping_add(i as u32 * 7919));
                    let lt2 = ts2
                        .pre_translate(gx + gw / 2.0 + fx.dx * rs, gy + gh / 2.0 + fx.dy * rs)
                        .pre_rotate(fx.rot)
                        .pre_scale(fx.scale * fx.sx, fx.scale * fx.sy)
                        .pre_translate(-gw / 2.0, -gh / 2.0);
                    if fx.opacity > 0.002 {
                        out.draw_pixmap(0, 0, gp.as_ref(), &pp(opacity * fx.opacity), lt2, None);
                    }
                }
            }
            ClipContent::Text(ann) => {
                // rasterise at device resolution, then place
                let dev_scale = (clip.xform_at(t).scale * k * z).max(0.01);
                let visible = if ann.typewriter > 0.0 {
                    let n = ann.text.chars().filter(|c| *c != '\n').count() as f64;
                    ((t - clip.start + ann.typed as f64) / ann.typewriter as f64 * n).ceil().max(0.0) as usize
                } else {
                    usize::MAX
                };
                if let Some(pm) = self.text.render(ann, dev_scale, visible) {
                    let ts2 = ts.pre_scale(size.0 / pm.width() as f32, size.1 / pm.height() as f32);
                    let pp = PixmapPaint {
                        opacity,
                        blend_mode: BlendMode::SourceOver,
                        quality: FilterQuality::Bilinear,
                    };
                    out.draw_pixmap(0, 0, pm.as_ref(), &pp, ts2, None);
                }
            }
            ClipContent::Shape(s) if s.kind == ShapeKind::Emoji => {
                let dev = k * z * clip.xform_at(t).scale;
                let want = (s.w.max(s.h) * dev).ceil().clamp(8.0, 1024.0) as u32;
                // rasterise at the next power of two (≤1024, then scaled
                // smoothly) so zooming reuses bitmaps
                let px = want.next_power_of_two().clamp(32, 1024);
                let key = (s.emoji.clone(), px);
                if !self.emoji_cache.contains_key(&key) {
                    // keep the cache under ~192 MB
                    let bytes: usize = self.emoji_cache.values().flatten().map(|p| p.data().len()).sum();
                    if self.emoji_cache.len() > 96 || bytes > 192 << 20 {
                        self.emoji_cache.clear();
                    }
                    let pm = crate::emoji::rasterize(&s.emoji, px);
                    self.emoji_cache.insert(key.clone(), pm);
                }
                match self.emoji_cache.get(&key).and_then(|p| p.as_ref()) {
                    Some(pm) => {
                        let ts2 = ts.pre_scale(s.w / pm.width() as f32, s.h / pm.height() as f32);
                        let pp = PixmapPaint { opacity, blend_mode: BlendMode::SourceOver, quality: if want > px { FilterQuality::Bicubic } else { FilterQuality::Bilinear } };
                        out.draw_pixmap(0, 0, pm.as_ref(), &pp, ts2, None);
                    }
                    None => {
                        // pack not installed (or file missing): a dashed placeholder
                        if let Some(r) = rounded_rect(0.0, 0.0, s.w, s.h, s.w * 0.2) {
                            let p = paint_rgba([255, 255, 255, (120.0 * opacity) as u8]);
                            let st = Stroke { width: (s.w * 0.04).max(2.0), dash: tiny_skia::StrokeDash::new(vec![s.w * 0.08, s.w * 0.06], 0.0), ..Default::default() };
                            out.stroke_path(&r, &p, &st, ts, None);
                        }
                    }
                }
            }
            ClipContent::Shape(s) => draw_shape(out, s, ts, opacity, k * z * clip.xform_at(t).scale, None),
        }
    }

    /// One clip with its transitions and behaviour, `share` of its opacity.
    #[allow(clippy::too_many_arguments)]
    fn draw_one(&mut self, out: &mut Pixmap, p: &Project, clip: &Clip, t: f64, share: f32, view: Transform, z: f32, k: f32, used: &mut Vec<Id>) {
        let (out_w, out_h) = (out.width(), out.height());
        let (view, z) = if clip.stays_put() { (Transform::identity(), 1.0) } else { (view, z) };
        let size = content_size(p, clip, &mut self.text);
        let fx = transitions::clip_fx(p, clip, t, size);
        // what hides something hides it from its first moment to its last,
        // whatever effects it was given
        if let ClipContent::Shape(s) = &clip.content
            && s.kind == ShapeKind::Blur
        {
            let (ts, _) = clip_transform_fx(clip, t, k, size, &transitions::Fx::default());
            if clip.opacity > 0.001 {
                draw_shape(out, s, view.pre_concat(ts), 1.0, k * z * clip.xform_at(t).scale, None);
            }
            return;
        }
        let (ts, opacity) = clip_transform_fx(clip, t, k, size, &fx);
        let ts = view.pre_concat(ts);
        let opacity = opacity * share;
        if opacity <= 0.001 {
            return;
        }
        if !fx.needs_layer() {
            self.draw_clip(out, p, clip, t, ts, size, opacity, k, z, used);
            return;
        }
        // (a highlighter colours what is under it, so it can't be drawn on a
        // layer of its own)
        if let ClipContent::Shape(s) = &clip.content
            && s.kind == ShapeKind::Highlight
        {
            let masked = reveal_mask(&mut self.mask_buf, &fx.reveal, out_w, out_h, size, ts);
            draw_shape(out, s, ts, opacity, k * z * clip.xform_at(t).scale, self.mask_buf.as_ref().filter(|_| masked));
            return;
        }
        // draw into a scratch layer, run pixel effects, then composite
        // through the reveal mask
        let mut layer = match self.scratch.take() {
            Some(mut l) if l.width() == out_w && l.height() == out_h => {
                l.fill(Color::TRANSPARENT);
                l
            }
            _ => Pixmap::new(out_w, out_h).unwrap_or_else(|| Pixmap::new(2, 2).unwrap()),
        };
        self.draw_clip(&mut layer, p, clip, t, ts, size, opacity, k, z, used);
        transitions::apply_layer(&mut layer, &fx.layer, k * z);
        // dips tint only the pixels the clip itself draws
        transitions::apply_overlays(&mut layer, &fx.overlay);
        let have_mask = reveal_mask(&mut self.mask_buf, &fx.reveal, out_w, out_h, size, ts);
        let mask = if have_mask { self.mask_buf.as_ref() } else { None };
        out.draw_pixmap(0, 0, layer.as_ref(), &PixmapPaint::default(), Transform::identity(), mask);
        self.scratch = Some(layer);
    }

    pub fn render(&mut self, p: &Project, t: f64, out_w: u32) -> Pixmap {
        self.late = 0.0;
        let out_w = out_w.clamp(2, 8192);
        let out_h = ((out_w as f64 * p.height as f64 / p.width as f64).round() as u32).max(2);
        let k = out_w as f32 / p.width as f32;
        let out_h = out_h.clamp(2, 8192);
        let Some(mut out) = Pixmap::new(out_w, out_h) else { return Pixmap::new(2, 2).unwrap() };
        let bg = p.background;
        out.fill(Color::from_rgba8(bg[0], bg[1], bg[2], 255));
        let mut used: Vec<Id> = vec![];
        self.frame_no += 1;
        self.active.clear();
        self.active.extend(p.tracks.iter().filter(|tr| !tr.hidden).flat_map(|tr| tr.clips.iter()).filter(|c| c.active_at(t) && !c.hide_video).map(|c| c.id));

        // zoom-n-pan is a view transform applied to every layer, so sources
        // are sampled at the zoomed resolution instead of upscaling the frame
        let (view, z) = view_transform(p, t, out_w as f32);

        for track in &p.tracks {
            if track.hidden {
                continue;
            }
            for clip in track.clips.iter().filter(|c| c.active_at(t) && !c.hide_video) {
                // coming in right after another clip: that one stays behind
                // it until the transition is over
                if let Some((prev, at, share)) = clip_behind(p, track, clip, t) {
                    self.active.push(prev.id);
                    self.draw_one(&mut out, p, prev, at, share, view, z, k, &mut used);
                }
                self.draw_one(&mut out, p, clip, t, 1.0, view, z, k, &mut used);
            }
        }
        if self.preview && self.playing {
            self.prewarm(p, t, k, z, &mut used);
        }
        // (also of a clip that is invisible for a moment, as in a fade or strobe)
        let active = std::mem::take(&mut self.active);
        self.decoders.retain(|id, _| used.contains(id) || active.contains(id));
        self.active = active;

        out
    }
}

/// Draw a media frame with its Look: colour adjustments, colour key,
/// crop/rounded corners (as a mask), drop shadow and border.
#[allow(clippy::too_many_arguments)]
fn draw_media(out: &mut Pixmap, mask_buf: &mut Option<tiny_skia::Mask>, fr: &Pixmap, look: &Look, cube: Option<&crate::color::Cube>, ts: Transform, size: (f32, f32), ppaint: &PixmapPaint, dev: f32, xscale: f32) {
    let (fw, fh) = (fr.width() as f32, fr.height() as f32);
    let ts2 = ts.pre_scale(size.0 / fw, size.1 / fh);
    let processed;
    let src: &Pixmap = if look.adjusts_pixels() {
        processed = adjust_pixels(fr, look, cube);
        &processed
    } else {
        fr
    };
    // see-through in places (a cut-out logo, a person before a green screen)?
    let cut_out = (look.shadow > 0.0 || look.vignette > 0.0) && src.data().as_chunks::<4>().0.iter().any(|p| p[3] < 250);
    let [cl, ct, cr, cb] = look.crop.map(|v| v.max(0.0));
    let (x0, y0) = (cl.min(size.0 - 2.0), ct.min(size.1 - 2.0));
    let (w, h) = ((size.0 - cl - cr).max(2.0), (size.1 - ct - cb).max(2.0));
    let xscale = xscale.max(0.01);
    let Some(path) = rounded_rect(x0, y0, w, h, look.corner / xscale) else { return };
    let (ow, oh) = (out.width(), out.height());

    if look.blur_fill {
        // enlarged, blurred copy behind the clip at 1/8 size, then scaled up
        let (sw, shh) = ((ow / 8).max(2), (oh / 8).max(2));
        if let Some(mut small) = Pixmap::new(sw, shh) {
            let s = (sw as f32 / fw).max(shh as f32 / fh) * 1.05;
            let t = Transform::from_translate((sw as f32 - fw * s) / 2.0, (shh as f32 - fh * s) / 2.0).pre_scale(s, s);
            small.draw_pixmap(0, 0, src.as_ref(), &PixmapPaint { quality: FilterQuality::Bilinear, ..Default::default() }, t, None);
            box_blur_region(&mut small, 0, 0, sw as usize, shh as usize, ((sw.min(shh) as usize) / 12).max(3));
            let pp = PixmapPaint { opacity: ppaint.opacity, quality: FilterQuality::Bilinear, ..Default::default() };
            out.draw_pixmap(0, 0, small.as_ref(), &pp, Transform::from_scale(ow as f32 / sw as f32, oh as f32 / shh as f32), None);
        }
    }

    if look.shadow > 0.0 && look.shadow_opacity > 0.0 {
        // the shadow buffer only covers the clip's on-screen box plus blur room
        let off = look.shadow * 0.35 * dev;
        let r = (look.shadow * dev * 0.5).clamp(1.0, 200.0);
        let pad = (r * 3.0) as usize;
        let (bx0, by0, bx1, by1) = device_bbox(ts.post_translate(off, off), size.0, size.1, ow, oh);
        let (bx0, by0) = (bx0.saturating_sub(pad), by0.saturating_sub(pad));
        let (bx1, by1) = ((bx1 + pad).min(ow as usize), (by1 + pad).min(oh as usize));
        // (a wide blur has no fine detail: made small, it is quick)
        let f = (r / 5.0).floor().clamp(1.0, 12.0);
        if bx1 > bx0 && by1 > by0
            && let Some(mut sh) = Pixmap::new(((bx1 - bx0) as f32 / f).ceil() as u32 + 1, ((by1 - by0) as f32 / f).ceil() as u32 + 1) {
                let a = (look.shadow_opacity * ppaint.opacity * 255.0).clamp(0.0, 255.0) as u8;
                let local = ts.post_translate(off - bx0 as f32, off - by0 as f32).post_scale(1.0 / f, 1.0 / f);
                if cut_out {
                    // the picture's own outline, in black
                    let mask = tiny_skia::Mask::new(sh.width(), sh.height()).map(|mut m| {
                        m.fill_path(&path, FillRule::Winding, true, local);
                        m
                    });
                    let pp = PixmapPaint { opacity: a as f32 / 255.0, quality: FilterQuality::Bilinear, ..Default::default() };
                    sh.draw_pixmap(0, 0, src.as_ref(), &pp, local.pre_scale(size.0 / fw, size.1 / fh), mask.as_ref());
                    for p in sh.data_mut().as_chunks_mut::<4>().0 {
                        (p[0], p[1], p[2]) = (0, 0, 0);
                    }
                } else {
                    sh.fill_path(&path, &paint_rgba([0, 0, 0, a]), FillRule::Winding, local, None);
                }
                let (sw, shh) = (sh.width() as usize, sh.height() as usize);
                box_blur_region(&mut sh, 0, 0, sw, shh, (r / f) as usize);
                let pp = PixmapPaint { quality: if f > 1.0 { FilterQuality::Bilinear } else { FilterQuality::Nearest }, ..Default::default() };
                out.draw_pixmap(0, 0, sh.as_ref(), &pp, Transform::from_translate(bx0 as f32, by0 as f32).pre_scale(f, f), None);
            }
    }
    let mask = if look.needs_mask() {
        // reuse one frame-sized mask instead of allocating per clip per frame
        if mask_buf.as_ref().map(|m| m.width() != ow || m.height() != oh).unwrap_or(true) {
            *mask_buf = tiny_skia::Mask::new(ow, oh);
        }
        mask_buf.as_mut().map(|m| {
            m.clear();
            m.fill_path(&path, FillRule::Winding, true, ts);
            &*m
        })
    } else {
        None
    };
    let vignetted;
    let src = if look.vignette > 0.0 && cut_out {
        // on the picture itself, so it only darkens what is there
        let mut v = src.clone();
        let (sx, sy) = (fw / size.0, fh / size.1);
        if let Some(paint) = vignette((x0, y0, w, h), look.vignette, 1.0)
            && let Some(r) = Rect::from_xywh(0.0, 0.0, size.0, size.1)
        {
            v.fill_rect(r, &Paint { blend_mode: BlendMode::SourceAtop, ..paint }, Transform::from_scale(sx, sy), None);
        }
        vignetted = v;
        &vignetted
    } else {
        src
    };
    out.draw_pixmap(0, 0, src.as_ref(), ppaint, ts2, mask);
    if look.vignette > 0.0
        && !cut_out
        && let Some(paint) = vignette((x0, y0, w, h), look.vignette, ppaint.opacity)
    {
        out.fill_path(&path, &paint, FillRule::Winding, ts, None);
    }
    if look.border > 0.0 && look.border_color[3] > 0 {
        let stroke = Stroke { width: look.border / xscale, ..Default::default() };
        out.stroke_path(&path, &paint_rgba(with_alpha(look.border_color, ppaint.opacity)), &stroke, ts, None);
    }
}

/// Dark towards the corners of a box.
fn vignette((x, y, w, h): (f32, f32, f32, f32), strength: f32, opacity: f32) -> Option<Paint<'static>> {
    let c = tiny_skia::Point::from_xy(x + w / 2.0, y + h / 2.0);
    let r = (w * w + h * h).sqrt() / 2.0;
    let a = (strength.clamp(0.0, 1.0) * opacity * 255.0) as u8;
    let stops = vec![tiny_skia::GradientStop::new(0.45, Color::from_rgba8(0, 0, 0, 0)), tiny_skia::GradientStop::new(1.0, Color::from_rgba8(0, 0, 0, a))];
    let shader = tiny_skia::RadialGradient::new(c, 0.0, c, r, stops, tiny_skia::SpreadMode::Pad, Transform::identity())?;
    Some(Paint { shader, anti_alias: true, ..Default::default() })
}

/// Half the size, each pixel the average of four.
fn halve(p: &Pixmap) -> Option<Pixmap> {
    let (w, h) = (p.width() / 2, p.height() / 2);
    let mut out = Pixmap::new(w.max(1), h.max(1))?;
    if w == 0 || h == 0 {
        return None;
    }
    let sw = p.width() as usize * 4;
    let src = p.data();
    for (y, row) in out.data_mut().chunks_exact_mut(w as usize * 4).enumerate() {
        let (a, b) = (&src[y * 2 * sw..], &src[(y * 2 + 1) * sw..]);
        for (x, d) in row.iter_mut().enumerate() {
            let i = x / 4 * 8 + x % 4;
            *d = ((a[i] as u16 + a[i + 4] as u16 + b[i] as u16 + b[i + 4] as u16 + 2) / 4) as u8;
        }
    }
    Some(out)
}

/// Work on a big picture's pixels with several processors.
fn in_bands(data: &mut [u8], work: impl Fn(&mut [u8]) + Sync) {
    static CORES: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let cores = *CORES.get_or_init(|| std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).clamp(1, 6));
    if cores == 1 || data.len() < 400_000 {
        return work(data);
    }
    let band = (data.len() / 4).div_ceil(cores) * 4;
    std::thread::scope(|s| {
        let mut parts = data.chunks_mut(band);
        let first = parts.next();
        for p in parts {
            s.spawn(|| work(p));
        }
        if let Some(p) = first {
            work(p);
        }
    });
}

/// Brightness / contrast / saturation and colour key on a premultiplied frame.
fn adjust_pixels(fr: &Pixmap, look: &Look, cube: Option<&crate::color::Cube>) -> Pixmap {
    let mut pm = fr.clone();
    let mut luts = [[0u8; 256]; 3];
    let warm = [look.temperature * 28.0, look.temperature * 6.0, -look.temperature * 30.0];
    for (ch, lut) in luts.iter_mut().enumerate() {
        for (i, v) in lut.iter_mut().enumerate() {
            let x = (i as f32 - 128.0) * look.contrast + 128.0 + look.brightness * 255.0 + warm[ch];
            // colour wheels: lift / gamma / gain
            let mut n = (x / 255.0).clamp(0.0, 1.0);
            n = look.gain[ch] * (n + look.lift[ch] * (1.0 - n));
            n = n.clamp(0.0, 1.0).powf(1.0 / look.gamma[ch].max(0.05));
            *v = (n * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    let sat = look.saturation;
    let key = look.chroma_color.map(|c| c as f32);
    let tol = look.chroma_tolerance.clamp(0.01, 1.0) * 441.0;
    let soft = 0.15 * 441.0;
    let one = |px: &mut [u8; 4]| {
        if px[3] == 0 {
            return;
        }
        if look.chroma {
            let d = ((px[0] as f32 - key[0]).powi(2) + (px[1] as f32 - key[1]).powi(2) + (px[2] as f32 - key[2]).powi(2)).sqrt();
            if d < tol + soft {
                let k = ((d - tol) / soft).clamp(0.0, 1.0);
                for c in px.iter_mut() {
                    *c = (*c as f32 * k) as u8;
                }
                if px[3] == 0 {
                    return;
                }
            }
        }
        let (mut r, mut g, mut b) = (luts[0][px[0] as usize] as f32, luts[1][px[1] as usize] as f32, luts[2][px[2] as usize] as f32);
        if (sat - 1.0).abs() > 0.001 {
            let l = 0.299 * r + 0.587 * g + 0.114 * b;
            r = l + (r - l) * sat;
            g = l + (g - l) * sat;
            b = l + (b - l) * sat;
        }
        let amax = px[3] as f32;
        if let Some(cube) = cube {
            let o = cube.apply([r / amax, g / amax, b / amax]);
            let m = look.lut_mix.clamp(0.0, 1.0);
            r += (o[0] * amax - r) * m;
            g += (o[1] * amax - g) * m;
            b += (o[2] * amax - b) * m;
        }
        px[0] = r.clamp(0.0, amax) as u8;
        px[1] = g.clamp(0.0, amax) as u8;
        px[2] = b.clamp(0.0, amax) as u8;
    };
    in_bands(pm.data_mut(), |part| {
        // a recorded screen has the same colour many times in a row
        let (mut was, mut is) = ([0u8; 4], [0u8; 4]);
        for px in part.as_chunks_mut::<4>().0 {
            if *px == was {
                *px = is;
            } else {
                was = *px;
                one(px);
                is = *px;
            }
        }
    });
    pm
}

fn draw_shape(out: &mut Pixmap, s: &ShapeAnn, ts: Transform, opacity: f32, dev_scale: f32, mask: Option<&tiny_skia::Mask>) {
    let (w, h) = (s.w.max(1.0), s.h.max(1.0));
    let stroke = Stroke { width: s.stroke_width, line_cap: tiny_skia::LineCap::Round, ..Default::default() };
    let sp = paint_rgba(with_alpha(s.stroke, opacity));
    let fp = paint_rgba(with_alpha(s.fill, opacity));
    match s.kind {
        ShapeKind::Rectangle | ShapeKind::Ellipse | ShapeKind::Highlight => {
            let path = if s.kind == ShapeKind::Ellipse {
                Rect::from_xywh(0.0, 0.0, w, h).and_then(PathBuilder::from_oval)
            } else {
                rounded_rect(0.0, 0.0, w, h, if s.kind == ShapeKind::Highlight { 6.0 } else { 0.0 })
            };
            let Some(path) = path else { return };
            if s.fill[3] > 0 {
                let mut fp = fp;
                if s.kind == ShapeKind::Highlight {
                    fp.blend_mode = BlendMode::Multiply;
                }
                out.fill_path(&path, &fp, FillRule::Winding, ts, mask);
            }
            if s.stroke[3] > 0 && s.stroke_width > 0.0 {
                out.stroke_path(&path, &sp, &stroke, ts, mask);
            }
        }
        ShapeKind::Line | ShapeKind::Arrow => {
            let y = h / 2.0;
            let head_len = if s.kind == ShapeKind::Arrow { (s.stroke_width * 3.0).max(h * 0.6).min(w * 0.5) } else { 0.0 };
            let half = (s.stroke_width * 2.0).max(h * 0.5);
            let mut pb = PathBuilder::new();
            pb.move_to(s.stroke_width / 2.0, y);
            pb.line_to(w - head_len * 0.8, y);
            if let Some(path) = pb.finish() {
                out.stroke_path(&path, &sp, &stroke, ts, None);
            }
            if s.kind == ShapeKind::Arrow {
                let mut pb = PathBuilder::new();
                pb.move_to(w, y);
                pb.line_to(w - head_len, y - half);
                pb.line_to(w - head_len, y + half);
                pb.close();
                if let Some(path) = pb.finish() {
                    out.fill_path(&path, &sp, FillRule::Winding, ts, None);
                }
            }
        }
        // drawn by the renderer (needs its emoji cache)
        ShapeKind::Emoji => {}
        ShapeKind::Blur => {
            let (x0, y0, x1, y1) = device_bbox(ts, w, h, out.width(), out.height());
            if x1 > x0 && y1 > y0 {
                let r = (s.amount * dev_scale).round().max(1.0) as usize;
                box_blur_region(out, x0, y0, x1, y1, r);
            }
        }
        ShapeKind::Spotlight => {
            let mut pts = [
                tiny_skia::Point::from_xy(0.0, 0.0),
                tiny_skia::Point::from_xy(w, 0.0),
                tiny_skia::Point::from_xy(w, h),
                tiny_skia::Point::from_xy(0.0, h),
            ];
            ts.map_points(&mut pts);
            let mut pb = PathBuilder::new();
            if let Some(r) = Rect::from_xywh(0.0, 0.0, out.width() as f32, out.height() as f32) {
                pb.push_rect(r);
            }
            pb.move_to(pts[0].x, pts[0].y);
            for q in &pts[1..] {
                pb.line_to(q.x, q.y);
            }
            pb.close();
            if let Some(path) = pb.finish() {
                let a = (s.amount.clamp(0.0, 255.0) * opacity) as u8;
                out.fill_path(&path, &paint_rgba([0, 0, 0, a]), FillRule::EvenOdd, Transform::identity(), None);
            }
        }
    }
}

fn device_bbox(ts: Transform, w: f32, h: f32, ow: u32, oh: u32) -> (usize, usize, usize, usize) {
    let mut pts = [
        tiny_skia::Point::from_xy(0.0, 0.0),
        tiny_skia::Point::from_xy(w, 0.0),
        tiny_skia::Point::from_xy(w, h),
        tiny_skia::Point::from_xy(0.0, h),
    ];
    ts.map_points(&mut pts);
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for p in pts {
        x0 = x0.min(p.x);
        y0 = y0.min(p.y);
        x1 = x1.max(p.x);
        y1 = y1.max(p.y);
    }
    (
        x0.max(0.0) as usize,
        y0.max(0.0) as usize,
        (x1.min(ow as f32)).max(0.0) as usize,
        (y1.min(oh as f32)).max(0.0) as usize,
    )
}

/// Three-pass box blur (approximates a Gaussian) of a region, in place.
fn box_blur_region(pm: &mut Pixmap, x0: usize, y0: usize, x1: usize, y1: usize, r: usize) {
    let stride = pm.width() as usize * 4;
    let rw = x1 - x0;
    let rh = y1 - y0;
    let data = pm.data_mut();
    let mut line: Vec<u8> = vec![];
    for _ in 0..3 {
        // horizontal
        for y in y0..y1 {
            line.clear();
            line.extend_from_slice(&data[y * stride + x0 * 4..y * stride + x1 * 4]);
            blur_line(&line, &mut data[y * stride + x0 * 4..y * stride + x1 * 4], rw, 4, r);
        }
        // vertical
        let mut col = vec![0u8; rh * 4];
        let mut res = vec![0u8; rh * 4];
        for x in x0..x1 {
            for y in 0..rh {
                let i = (y0 + y) * stride + x * 4;
                col[y * 4..y * 4 + 4].copy_from_slice(&data[i..i + 4]);
            }
            blur_line(&col, &mut res, rh, 4, r);
            for y in 0..rh {
                let i = (y0 + y) * stride + x * 4;
                data[i..i + 4].copy_from_slice(&res[y * 4..y * 4 + 4]);
            }
        }
    }
}

fn blur_line(src: &[u8], dst: &mut [u8], n: usize, step: usize, r: usize) {
    if n == 0 {
        return;
    }
    let r = r.min(n);
    let win = (2 * r + 1) as u32;
    for c in 0..4 {
        let at = |i: isize| -> u32 {
            let i = i.clamp(0, n as isize - 1) as usize;
            src[i * step + c] as u32
        };
        let mut sum: u32 = 0;
        for i in -(r as isize)..=(r as isize) {
            sum += at(i);
        }
        for i in 0..n {
            dst[i * step + c] = (sum / win) as u8;
            sum += at(i as isize + r as isize + 1);
            sum -= at(i as isize - r as isize);
        }
    }
}

#[cfg(test)]
mod cursor_tests {
    use super::*;
    

    /// Issue #3: a zoom changes the size a video is needed at with every
    /// frame. That used to restart its decoder for every frame.
    #[test]
    fn zooms_and_cuts_keep_the_decoder() {
        let dir = std::env::temp_dir().join(format!("camtux-dec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let v = dir.join("v.mp4");
        // brightness tells the time: 16 + 40 per second
        let ok = media::ffmpeg()
            .args(["-y", "-f", "lavfi", "-i", "color=black:s=640x360:r=30:d=4,geq=lum='16+T*40':cb=128:cr=128", "-pix_fmt", "yuv420p"])
            .arg(&v)
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            return;
        }
        let mut p = Project { width: 640, height: 360, fps: 30, ..Default::default() };
        let id = p.new_id();
        p.media.push(MediaItem { id, path: v.clone(), kind: MediaKind::Video, duration: 4.0, width: 640, height: 360, has_audio: false, cursor_log: None, cursor_layer: false });
        let c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 4.0);
        let cid = c.id;
        p.tracks[0].clips.push(c);
        let whole = p.clone();
        let zid = p.new_id();
        p.zooms.push(ZoomKey { id: zid, time: 0.5, ramp: 2.0, scale: 2.5, cx: 320.0, cy: 180.0, auto: false });
        let lum = |pm: &Pixmap| pm.pixel(pm.width() / 2, pm.height() / 2).unwrap().red() as f32;
        let count = |p: &Project, r: &mut Renderer, w: u32| {
            STARTED.with(|n| n.set(0));
            let mut shown = vec![];
            for i in 0..100 {
                shown.push(lum(&r.render(p, i as f64 / 30.0, w)));
            }
            // it really shows each moment, in order
            assert!(shown.windows(2).all(|w| w[1] >= w[0] - 1.0), "{shown:?}");
            assert!(shown[99] > shown[0] + 100.0, "{shown:?}");
            STARTED.with(|n| n.get())
        };
        let n = count(&p, &mut Renderer::for_preview(true), 256);
        assert!(n <= 3, "{n} decoders for one zoom in the preview");
        let n = count(&p, &mut Renderer::new(false), 256);
        assert!(n <= 5, "{n} decoders for one zoom in an export");
        // cutting a clip in two costs playback nothing: the decoder goes on
        let mut p = whole;
        p.split_clip(cid, 1.0);
        p.split_clip(p.tracks[0].clips[1].id, 2.0);
        assert_eq!(p.tracks[0].clips.len(), 3);
        assert_eq!(count(&p, &mut Renderer::for_preview(true), 256), 1);
        // a piece taken out: the next one was started before the cut
        let (b, e) = (p.tracks[0].clips[1].start, p.tracks[0].clips[1].end());
        p.cut_range(b, e, true);
        STARTED.with(|n| n.set(0));
        let mut r = Renderer::for_preview(true);
        for i in 0..30 {
            r.render(&p, i as f64 / 30.0, 256);
        }
        let before = STARTED.with(|n| n.get());
        let after_cut = lum(&r.render(&p, 1.0, 256));
        assert_eq!((before, STARTED.with(|n| n.get())), (2, 2), "the clip after the cut wasn't ready");
        let exact = lum(&Renderer::new(false).render(&p, 1.0, 256));
        assert!((after_cut - exact).abs() <= 3.0, "{after_cut} vs {exact}");
        // two clips of one file on screen together each keep their own
        let mut p2 = p.clone();
        let mut c2 = p2.tracks[0].clips[0].clone();
        c2.id = p2.new_id();
        c2.src_in = 0.3;
        c2.duration = 0.6;
        c2.start = 0.1;
        let ti = p2.add_track();
        p2.tracks[ti].clips.push(c2);
        STARTED.with(|n| n.set(0));
        let mut r = Renderer::for_preview(false);
        for i in 0..18 {
            r.render(&p2, i as f64 / 30.0, 256);
        }
        assert_eq!(STARTED.with(|n| n.get()), 2);
        drop(r);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cursor_effects_draw() {
        let dir = std::env::temp_dir().join(format!("camtux-cursor-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let video = dir.join("screen.mp4");
        let ok = crate::proc::command("ffmpeg")
            .args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", "color=c=0x808080:s=320x180:d=2", "-pix_fmt", "yuv420p"])
            .arg(&video)
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !ok {
            eprintln!("no ffmpeg");
            return;
        }
        // a 4x4 opaque red cursor, a click at 0.5 s, cursor at (100, 60)
        let log = crate::media::CursorLog {
            layer: true,
            samples: vec![crate::media::CursorSample(0.0, 100.0, 60.0, 0, 7), crate::media::CursorSample(0.5, 100.0, 60.0, 1, 7), crate::media::CursorSample(0.6, 100.0, 60.0, 0, 7)],
            images: vec![crate::media::CursorImage { serial: 7, w: 4, h: 4, xhot: 0, yhot: 0, argb: vec![0xFFFF0000; 16] }],
        };
        let lp = dir.join("cursor.json");
        std::fs::write(&lp, serde_json::to_string(&log).unwrap()).unwrap();
        let mut p = Project { width: 320, height: 180, ..Default::default() };
        let id = p.new_id();
        p.media.push(MediaItem { id, path: video.clone(), kind: MediaKind::Video, duration: 2.0, width: 320, height: 180, has_audio: false, cursor_log: Some(lp), cursor_layer: true });
        let mut c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 2.0);
        c.xform = Xform { cx: 160.0, cy: 90.0, scale: 1.0, rotation: 0.0 };
        p.tracks[0].clips.push(c);
        let mut r = Renderer::new(false);
        let plain = r.render(&p, 0.7, 320);
        // the cursor itself is drawn from the log (red at its hotspot)
        let cur = plain.pixel(101, 61).unwrap();
        assert!(cur.red() > 200 && cur.green() < 60, "cursor not drawn: {cur:?}");
        // hidden cursor: grey again
        p.tracks[0].clips[0].cursor.hide_cursor = true;
        let hidden = r.render(&p, 0.7, 320);
        assert!(hidden.pixel(101, 61).unwrap().red() < 160);
        // spotlight dims the far corner, not the cursor area
        let fx = &mut p.tracks[0].clips[0].cursor;
        fx.spotlight = true;
        fx.spot_radius = 40.0;
        let lit = r.render(&p, 0.7, 320);
        assert!(lit.pixel(310, 170).unwrap().red() < plain.pixel(310, 170).unwrap().red(), "corner not dimmed");
        assert_eq!(lit.pixel(100, 60).unwrap().red(), hidden.pixel(100, 60).unwrap().red(), "cursor area dimmed");
        // click rings appear right after the click and are gone later
        let fx = &mut p.tracks[0].clips[0].cursor;
        fx.spotlight = false;
        fx.left_click = ClickFx::Ripple;
        let during = r.render(&p, 0.75, 320);
        let after = r.render(&p, 1.6, 320);
        assert!(during.data() != after.data(), "no click effect");
        // the magnifier changes the picture around the cursor
        let fx = &mut p.tracks[0].clips[0].cursor;
        fx.left_click = ClickFx::None;
        fx.hide_cursor = false;
        fx.magnify = true;
        fx.mag_radius = 30.0;
        let mag = r.render(&p, 1.6, 320);
        assert!(mag.pixel(104, 64).unwrap().red() > 200, "magnified cursor should be bigger");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod letter_tests {
    use super::*;

    #[test]
    fn tall_callouts_with_any_tail_do_not_panic() {
        // a tall, narrow speech bubble used to give clamp() min > max
        let mut te = TextEngine::default();
        for style in [BoxStyle::Speech, BoxStyle::Thought, BoxStyle::Burst, BoxStyle::Banner, BoxStyle::ArrowTag, BoxStyle::Ribbon] {
            for tail in [(-1.0, -1.0), (1.0, 1.0), (0.0, 0.0), (-1.0, 1.0)] {
                for text in ["Hello\nworld\nagain\nnow", "I", "a\nb\nc\nd\ne\nf\ng\nh"] {
                    let t = TextAnn { text: text.into(), size: 40.0, style, tail, ..Default::default() };
                    assert!(te.render(&t, 1.0, usize::MAX).is_some());
                }
            }
        }
    }

    #[test]
    fn letters_arrive_one_by_one() {
        let mut p = Project { width: 640, height: 360, background: [0, 0, 0, 255], ..Default::default() };
        let t = TextAnn { text: "ABCDEFGH".into(), size: 60.0, background: [0, 0, 0, 0], ..Default::default() };
        let mut c = p.make_clip(ClipContent::Text(t), 0.0, 5.0);
        c.xform = Xform { cx: 320.0, cy: 180.0, scale: 1.0, rotation: 0.0 };
        let mut b = crate::motion::BehaviorPreset::Fade.behavior();
        b.letters = true;
        b.stagger = 0.2;
        b.in_dur = 0.2;
        c.behavior = Some(b);
        p.tracks[0].clips.push(c);
        let mut r = Renderer::new(false);
        let lit = |pm: &Pixmap, x0: u32, x1: u32| (x0..x1).flat_map(|x| (150..210).map(move |y| (x, y))).filter(|&(x, y)| pm.pixel(x, y).map(|p| p.red() > 120).unwrap_or(false)).count();
        // early: the first letters are in, the last ones not yet
        let early = r.render(&p, 0.45, 640);
        assert!(lit(&early, 160, 260) > 20, "first letters missing");
        assert_eq!(lit(&early, 400, 480), 0, "last letters too early");
        // later: all there
        let late = r.render(&p, 2.5, 640);
        assert!(lit(&late, 400, 480) > 20, "last letters never arrive");
        // typewriter + letters with spaces: the reveal follows typed letters
        let mut q = Project { width: 640, height: 360, background: [0, 0, 0, 255], ..Default::default() };
        let t = TextAnn { text: "A B C D".into(), size: 60.0, background: [0, 0, 0, 0], typewriter: 7.0, ..Default::default() };
        let mut c = q.make_clip(ClipContent::Text(t), 0.0, 9.0);
        c.xform = Xform { cx: 320.0, cy: 180.0, scale: 1.0, rotation: 0.0 };
        let mut b2 = crate::motion::BehaviorPreset::Fade.behavior();
        b2.letters = true;
        b2.in_dur = 0.0;
        b2.stagger = 0.0;
        c.behavior = Some(b2);
        q.tracks[0].clips.push(c);
        // 3 of 7 characters typed ("A B"): A and B show, C doesn't
        let three = r.render(&q, 2.5, 640);
        let cols = |pm: &Pixmap| (0..640u32).filter(|&x| (150..210).any(|y| pm.pixel(x, y).map(|p| p.red() > 120).unwrap_or(false))).count();
        let full = r.render(&q, 8.5, 640);
        assert!(cols(&three) > 0 && cols(&three) < cols(&full) * 3 / 4, "typed {} of {} columns", cols(&three), cols(&full));
        // the callout shapes all draw something
        for st in BoxStyle::ALL {
            let mut q = Project { width: 640, height: 360, background: [0, 0, 0, 255], ..Default::default() };
            let mut c = q.make_clip(ClipContent::Text(crate::studio::callout_preset(st)), 0.0, 2.0);
            c.xform = Xform { cx: 320.0, cy: 180.0, scale: 1.0, rotation: 0.0 };
            q.tracks[0].clips.push(c);
            let pm = r.render(&q, 1.0, 320);
            assert!(pm.data().as_chunks::<4>().0.iter().filter(|p| p[0] > 60 || p[1] > 60 || p[2] > 60).count() > 200, "{st:?} draws nothing");
        }
    }

    #[test]
    fn emoji_clips_render() {
        if !crate::emoji::installed() {
            return;
        }
        let mut p = Project { width: 320, height: 180, background: [0, 0, 0, 255], ..Default::default() };
        let s = ShapeAnn { emoji: "grinning-face".into(), w: 120.0, h: 120.0, ..ShapeAnn::new(ShapeKind::Emoji) };
        let mut c = p.make_clip(ClipContent::Shape(s), 0.0, 2.0);
        c.xform = Xform { cx: 160.0, cy: 90.0, scale: 1.0, rotation: 0.0 };
        p.tracks[0].clips.push(c);
        let pm = Renderer::new(false).render(&p, 1.0, 320);
        let px = pm.pixel(160, 70).unwrap();
        assert!(px.red() > 150 && px.green() > 100, "emoji not drawn: {px:?}");
    }
}

#[cfg(test)]
mod seen_tests {
    use super::*;
    use crate::model::Transition;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("camtux-seen-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn make(args: &[&str], out: &Path) {
        assert!(media::ffmpeg().arg("-y").args(args).arg(out).status().unwrap().success(), "{args:?}");
    }

    fn project(files: &[&Path], w: u32, h: u32) -> Project {
        let mut p = Project { width: w, height: h, fps: 30, ..Default::default() };
        for f in files {
            let id = p.new_id();
            p.media.push(media::probe(f, id).unwrap());
        }
        p
    }

    fn put(p: &mut Project, m: usize, track: usize, start: f64, src_in: f64, dur: f64) -> Id {
        let id = p.media[m].id;
        let mut c = p.make_clip(ClipContent::Media { media_id: id }, start, dur);
        c.src_in = src_in;
        let cid = c.id;
        p.tracks[track].clips.push(c);
        cid
    }

    fn px(pm: &Pixmap, x: f32, y: f32) -> [u8; 3] {
        let p = pm.pixel((x * pm.width() as f32) as u32, (y * pm.height() as f32) as u32).unwrap();
        [p.red(), p.green(), p.blue()]
    }

    /// Brightness tells the time: 16 + 20 per second.
    fn clock_video(d: &Path, secs: u32) -> PathBuf {
        let v = d.join("clock.mp4");
        make(&["-f", "lavfi", "-i", &format!("color=black:s=320x180:r=30:d={secs},geq=lum='16+T*20':cb=128:cr=128"), "-g", "250", "-pix_fmt", "yuv420p"], &v);
        v
    }

    fn time_of(pm: &Pixmap) -> f64 {
        (px(pm, 0.5, 0.5)[0] as f64 * 219.0 / 255.0) / 20.0
    }

    /// Stepping back frame by frame shows each frame, not the one it began at.
    #[test]
    fn stepping_back_shows_the_right_picture() {
        let d = dir("back");
        let v = clock_video(&d, 8);
        let mut p = project(&[&v], 320, 180);
        put(&mut p, 0, 0, 0.0, 0.0, 8.0);
        for mut r in [Renderer::for_preview(false), Renderer::new(false)] {
            for t in [4.0, 3.9, 3.5, 3.0, 2.6, 6.0, 5.95, 0.5, 7.9] {
                let got = time_of(&r.render(&p, t, 320));
                assert!((got - t).abs() < 0.12, "asked for {t}, shows {got}");
            }
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A recording that stood still (few frames, far apart) and sound that
    /// goes on after the last picture.
    #[test]
    fn still_screens_and_late_ends_keep_their_picture() {
        let d = dir("vfr");
        let v = d.join("v.mp4");
        // pictures at 0, 1 and 4 s only: red, green, blue
        make(
            &["-f", "lavfi", "-i", "color=red:s=320x180:r=1:d=1", "-f", "lavfi", "-i", "color=lime:s=320x180:r=1:d=1", "-f", "lavfi", "-i", "color=blue:s=320x180:r=1:d=1", "-f", "lavfi", "-i", "sine=d=8", "-filter_complex", "[0][1][2]concat=n=3,settb=1/1000,setpts='if(eq(N,2),4000,N*1000)'[v]", "-map", "[v]", "-map", "3:a", "-fps_mode", "passthrough", "-pix_fmt", "yuv420p"],
            &v,
        );
        let mut p = project(&[&v], 320, 180);
        assert!(p.media[0].duration > 7.5);
        put(&mut p, 0, 0, 0.0, 0.0, 7.5);
        let is = |c: [u8; 3], n: usize| c[n] > 150 && c[(n + 1) % 3] < 90 && c[(n + 2) % 3] < 90;
        for preview in [true, false] {
            for (t, n) in [(0.5, 0), (3.5, 1), (2.0, 1), (4.5, 2), (7.2, 2), (1.5, 1), (6.0, 2)] {
                let mut r = if preview { Renderer::for_preview(false) } else { Renderer::new(false) };
                let c = px(&r.render(&p, t, 320), 0.5, 0.5);
                assert!(is(c, n), "at {t} ({preview}): {c:?}");
            }
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A phone held upright: the picture stands, and has a tall canvas.
    #[test]
    fn upright_phone_videos_stand() {
        let d = dir("phone");
        let (flat, v) = (d.join("flat.mp4"), d.join("v.mp4"));
        make(&["-f", "lavfi", "-i", "color=red:s=320x180:d=1,drawbox=w=160:h=180:color=blue:t=fill", "-pix_fmt", "yuv420p"], &flat);
        assert!(media::ffmpeg().args(["-y", "-display_rotation", "90", "-i"]).arg(&flat).args(["-c", "copy"]).arg(&v).status().unwrap().success());
        let mut p = project(&[&v], 180, 320);
        assert_eq!((p.media[0].width, p.media[0].height), (180, 320));
        put(&mut p, 0, 0, 0.0, 0.0, 1.0);
        let pm = Renderer::new(false).render(&p, 0.5, 180);
        let (a, b) = (px(&pm, 0.5, 0.2), px(&pm, 0.5, 0.8));
        assert!((a[0] > 150) != (b[0] > 150) && (a[2] > 150) != (b[2] > 150), "{a:?} {b:?}");
        let (w, h, _) = media::grab_frame(&v, 0.0, 192, 108).unwrap();
        assert!(h > w, "thumbnail {w}x{h}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Playback (with its deadline) through cuts, sped-up clips and size
    /// changes: always the right moment, and few decoders.
    #[test]
    fn playback_never_loses_the_picture() {
        let d = dir("cuts");
        let v = clock_video(&d, 11);
        let mut p = project(&[&v], 320, 180);
        // 8x as fast; a jump back; the second half smaller; on another track
        let a = put(&mut p, 0, 0, 0.0, 0.0, 1.0);
        p.clip_mut(a).unwrap().speed = 8.0;
        put(&mut p, 0, 0, 1.0, 2.0, 0.8);
        let s = put(&mut p, 0, 0, 1.8, 2.8, 0.8);
        p.clip_mut(s).unwrap().xform.scale = 0.5;
        put(&mut p, 0, 1, 2.6, 9.0, 0.8);
        let mut r = Renderer::for_preview(true);
        // (the start waits for the first picture, as playback does)
        r.render(&p, 0.0, 320);
        STARTED.with(|n| n.set(0));
        std::thread::sleep(std::time::Duration::from_millis(400));
        let start = Instant::now();
        let mut wrong = vec![];
        let mut n = 0;
        while start.elapsed().as_secs_f64() < 3.3 {
            let t = start.elapsed().as_secs_f64();
            r.deadline = Some(Instant::now() + std::time::Duration::from_millis(8));
            let got = time_of(&r.render(&p, t, 320));
            let c = p.tracks.iter().flat_map(|t| &t.clips).find(|c| c.active_at(t)).unwrap();
            let want = c.src_at(t);
            if (got - want).abs() > 0.2 * c.speed.max(1.0) {
                wrong.push((t, got, want));
            }
            n += 1;
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        let started = STARTED.with(|n| n.get());
        eprintln!("CUTS {} of {n} pictures off, {started} decoders", wrong.len());
        assert!(wrong.len() <= 3, "{wrong:?}");
        assert!(started <= 6, "{started} decoders started");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A slow computer: a few pictures a second, but each of them the right
    /// one, and no decoder started over and over.
    #[test]
    fn slow_drawing_keeps_up() {
        let d = dir("slowdraw");
        let v = clock_video(&d, 12);
        let mut p = project(&[&v], 320, 180);
        put(&mut p, 0, 0, 0.0, 0.0, 10.0);
        let mut r = Renderer::for_preview(true);
        r.render(&p, 0.0, 320);
        STARTED.with(|n| n.set(0));
        std::thread::sleep(std::time::Duration::from_millis(400));
        let start = Instant::now();
        let mut off = vec![];
        let mut n = 0;
        while start.elapsed().as_secs_f64() < 7.0 {
            let t = start.elapsed().as_secs_f64();
            r.deadline = Some(Instant::now() + std::time::Duration::from_millis(8));
            let got = time_of(&r.render(&p, t, 320));
            off.push((t, got - t));
            n += 1;
            // slow, then quick, then slow again
            std::thread::sleep(std::time::Duration::from_millis(if (3.0..4.0).contains(&t) { 30 } else { 600 }));
        }
        let started = STARTED.with(|n| n.get());
        let worst = off.iter().skip(2).map(|o| o.1.abs()).fold(0.0, f64::max);
        eprintln!("SLOWDRAW {n} pictures, worst {worst:.2} s off, {started} decoders");
        assert!(worst < 0.5 && started == 0, "{off:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A cut with a transition over it: both halves are seen at once, and
    /// neither goes black. And a decoder that has to be started again isn't
    /// sent seconds ahead.
    #[test]
    fn a_transition_over_a_cut_is_never_black() {
        let d = dir("cutfade");
        let v = clock_video(&d, 12);
        let mut p = project(&[&v], 320, 180);
        put(&mut p, 0, 0, 0.0, 0.0, 4.0);
        let b = put(&mut p, 0, 0, 4.0, 4.0, 6.0);
        p.clip_mut(b).unwrap().trans_in = Some(Transition { kind: crate::model::TransitionKind::Fade, duration: 0.6 });
        let mut r = Renderer::for_preview(true);
        r.render(&p, 0.0, 320);
        std::thread::sleep(std::time::Duration::from_millis(400));
        let start = Instant::now();
        let mut wrong = vec![];
        while start.elapsed().as_secs_f64() < 7.0 {
            let t = start.elapsed().as_secs_f64();
            r.deadline = Some(Instant::now() + std::time::Duration::from_millis(8));
            let got = time_of(&r.render(&p, t, 320));
            if (got - t).abs() > 0.4 {
                wrong.push((t, got));
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        for (k, s) in &r.startup {
            assert!(*s < 3.0, "{k:?} took {s} s to start?");
        }
        eprintln!("CUTFADE {} off", wrong.len());
        assert!(wrong.len() <= 6, "{wrong:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A blur hides what it is there to hide in every frame, whatever effects
    /// it has.
    #[test]
    fn a_blur_always_hides() {
        let mut p = Project { width: 320, height: 180, fps: 30, background: [255, 255, 255, 255], ..Default::default() };
        // the secret: thin black lines
        for i in 0..20 {
            let mut c = p.make_clip(ClipContent::Shape(ShapeAnn { w: 4.0, h: 60.0, fill: [0, 0, 0, 255], stroke: [0; 4], ..ShapeAnn::new(ShapeKind::Rectangle) }), 0.0, 4.0);
            c.xform = Xform { cx: 84.0 + i as f32 * 8.0, cy: 90.0, scale: 1.0, rotation: 0.0 };
            if i > 0 {
                p.add_track();
            }
            let ti = i.min(p.tracks.len() - 1);
            p.tracks[ti].clips.push(c);
        }
        let sharp = |pm: &Pixmap| (90..230u32).map(|x| (pm.pixel(x, 90).unwrap().red() as i32 - pm.pixel(x + 1, 90).unwrap().red() as i32).abs()).max().unwrap();
        let mut b = p.make_clip(ClipContent::Shape(ShapeAnn { w: 200.0, h: 80.0, amount: 12.0, ..ShapeAnn::new(ShapeKind::Blur) }), 0.0, 4.0);
        b.xform = Xform { cx: 160.0, cy: 90.0, scale: 1.0, rotation: 0.0 };
        let bid = b.id;
        let ti = p.add_track();
        p.tracks[ti].clips.push(b);
        let mut r = Renderer::new(false);
        assert!(sharp(&r.render(&Project { tracks: p.tracks[..ti].to_vec(), ..p.clone() }, 1.0, 320)) > 200);
        let plain = sharp(&r.render(&p, 1.0, 320));
        type Change = Box<dyn Fn(&mut Clip)>;
        let mut effects: Vec<(String, Change)> = vec![];
        for k in [crate::model::TransitionKind::WipeRight, crate::model::TransitionKind::Fade, crate::model::TransitionKind::Dissolve] {
            effects.push((format!("{k:?}"), Box::new(move |c| (c.trans_in, c.trans_out) = (Some(Transition { kind: k, duration: 1.0 }), Some(Transition { kind: k, duration: 1.0 })))));
        }
        for b in crate::motion::BehaviorPreset::ALL {
            effects.push((format!("{b:?}"), Box::new(move |c| c.behavior = Some(b.behavior()))));
        }
        for (name, f) in effects {
            let mut q = p.clone();
            f(q.clip_mut(bid).unwrap());
            for i in 0..40 {
                let t = i as f64 / 10.0 + 0.01;
                let s = sharp(&r.render(&q, t, 320));
                assert!(s <= plain + 6, "{name} at {t}: the secret can be read ({s}, normally {plain})");
            }
        }
    }

    /// Two clips that touch: the second comes in over the first, not over
    /// the background.
    #[test]
    fn transitions_run_from_one_clip_to_the_next() {
        let d = dir("trans");
        let (a, b) = (d.join("a.mp4"), d.join("b.mp4"));
        make(&["-f", "lavfi", "-i", "color=red:s=320x180:d=3", "-pix_fmt", "yuv420p"], &a);
        make(&["-f", "lavfi", "-i", "color=blue:s=320x180:d=3", "-pix_fmt", "yuv420p"], &b);
        let mut p = project(&[&a, &b], 320, 180);
        put(&mut p, 0, 0, 0.0, 0.0, 2.0);
        let c = put(&mut p, 1, 0, 2.0, 0.0, 2.0);
        p.clip_mut(c).unwrap().trans_in = Some(Transition { kind: crate::model::TransitionKind::Fade, duration: 1.0 });
        for mut r in [Renderer::new(false), Renderer::for_preview(false)] {
            let m = px(&r.render(&p, 2.5, 320), 0.5, 0.5);
            assert!(m[0] > 80 && m[2] > 80 && m[0] as u32 + m[2] as u32 > 220, "halfway: {m:?}");
            let e = px(&r.render(&p, 2.02, 320), 0.5, 0.5);
            assert!(e[0] > 200, "just begun: {e:?}");
            let l = px(&r.render(&p, 3.1, 320), 0.5, 0.5);
            assert!(l[0] < 30 && l[2] > 200, "over: {l:?}");
        }
        // a gap between them: over the background, as before
        p.clip_mut(c).unwrap().start = 2.3;
        let m = px(&Renderer::new(false).render(&p, 2.8, 320), 0.5, 0.5);
        assert!(m[0] < 30, "{m:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Zooming in on the picture leaves captions and pinned clips alone.
    #[test]
    fn captions_stay_put_in_a_zoom() {
        let mut p = Project { width: 640, height: 360, fps: 30, background: [0, 0, 0, 255], ..Default::default() };
        let t = TextAnn { text: "CAPTION".into(), size: 30.0, background: [255, 255, 255, 255], color: [255, 255, 255, 255], caption: true, ..Default::default() };
        let mut c = p.make_clip(ClipContent::Text(t), 0.0, 5.0);
        c.xform.cy = 320.0;
        let id = c.id;
        p.tracks[0].clips.push(c);
        let zid = p.new_id();
        let mut r = Renderer::new(false);
        let before = r.render(&p, 3.0, 640);
        p.zooms.push(ZoomKey { id: zid, time: 0.0, ramp: 0.5, scale: 3.0, cx: 200.0, cy: 100.0, auto: false });
        assert!(r.render(&p, 3.0, 640).data() == before.data(), "the caption moved");
        if let ClipContent::Text(t) = &mut p.clip_mut(id).unwrap().content {
            t.caption = false;
        }
        assert!(r.render(&p, 3.0, 640).data() != before.data(), "an ordinary title zooms");
        p.clip_mut(id).unwrap().pinned = true;
        assert!(r.render(&p, 3.0, 640).data() == before.data(), "the pinned title moved");
    }

    /// See-through video (a sticker) shows what is under it.
    #[test]
    fn transparent_videos_are_transparent() {
        let d = dir("alpha");
        let v = d.join("v.mov");
        make(&["-f", "lavfi", "-i", "color=white@0.0:s=320x180:d=1,format=rgba,drawbox=x=100:y=50:w=120:h=80:color=red@1.0:t=fill:replace=1", "-c:v", "qtrle", "-pix_fmt", "argb"], &v);
        let mut p = project(&[&v], 320, 180);
        p.background = [0, 90, 0, 255];
        put(&mut p, 0, 0, 0.0, 0.0, 1.0);
        for mut r in [Renderer::new(false), Renderer::for_preview(false)] {
            let pm = r.render(&p, 0.5, 320);
            let (o, i) = (px(&pm, 0.05, 0.1), px(&pm, 0.5, 0.5));
            assert!(o[0] < 20 && o[1] > 70 && o[1] < 110, "outside: {o:?}");
            assert!(i[0] > 200 && i[1] < 60, "inside: {i:?}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Clicks are marked where they were made, and nothing is drawn beside a
    /// cropped picture.
    #[test]
    fn click_marks_stay_and_crops_are_kept() {
        let d = dir("click");
        let v = d.join("screen.mp4");
        make(&["-f", "lavfi", "-i", "color=gray:s=320x180:d=2", "-pix_fmt", "yuv420p"], &v);
        let s = |t: f32, x: f32, b: u8| crate::media::CursorSample(t, x, 90.0, b, 7);
        let log = crate::media::CursorLog { layer: true, samples: vec![s(0.0, 60.0, 0), s(0.5, 60.0, 1), s(0.55, 60.0, 0), s(0.7, 260.0, 0), s(1.9, 260.0, 0)], images: vec![] };
        std::fs::write(d.join("cursor.json"), serde_json::to_string(&log).unwrap()).unwrap();
        let mut p = project(&[&v], 320, 180);
        assert!(p.media[0].cursor_log.is_some());
        let id = put(&mut p, 0, 0, 0.0, 0.0, 2.0);
        let mut r = Renderer::new(false);
        let plain = r.render(&p, 0.8, 320);
        p.clip_mut(id).unwrap().cursor.left_click = crate::model::ClickFx::Ripple;
        let pm = r.render(&p, 0.8, 320);
        let changed = |a: &Pixmap, b: &Pixmap, x0: u32, x1: u32| (x0..x1).filter(|x| (0..180).any(|y| a.pixel(*x, y) != b.pixel(*x, y))).count();
        assert!(changed(&plain, &pm, 20, 110) > 10, "no mark where it was clicked");
        assert_eq!(changed(&plain, &pm, 200, 320), 0, "the mark followed the pointer");
        // the spotlight stops at the edge of a cropped picture
        let c = p.clip_mut(id).unwrap();
        c.look.crop = [0.0, 0.0, 160.0, 0.0];
        c.cursor.left_click = crate::model::ClickFx::None;
        p.background = [200, 200, 200, 255];
        let before = r.render(&p, 0.3, 320);
        p.clip_mut(id).unwrap().cursor.spotlight = true;
        p.clip_mut(id).unwrap().cursor.spot_radius = 40.0;
        let after = r.render(&p, 0.3, 320);
        assert!(changed(&before, &after, 0, 158) > 20);
        assert_eq!(changed(&before, &after, 165, 320), 0, "drawn beside the picture");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A phone's HDR video looks like it did on the phone, not grey.
    #[test]
    fn hdr_videos_have_their_colours() {
        let d = dir("hdr");
        let v = d.join("phone.mp4");
        make(
            &[
                "-f", "lavfi", "-i", "color=c=0xC83C28:s=320x180:r=10:d=1,format=gbrp", "-vf",
                "setparams=color_primaries=bt709:color_trc=bt709:colorspace=gbr,zscale=t=linear:npl=203,format=gbrpf32le,zscale=p=bt2020:t=smpte2084:m=bt2020nc:r=tv:npl=203,format=yuv420p10le",
                "-c:v", "libx264", "-color_primaries", "bt2020", "-color_trc", "smpte2084", "-colorspace", "bt2020nc",
            ],
            &v,
        );
        let mut p = project(&[&v], 320, 180);
        put(&mut p, 0, 0, 0.0, 0.0, 1.0);
        for mut r in [Renderer::new(false), Renderer::for_preview(false)] {
            let c = px(&r.render(&p, 0.5, 320), 0.5, 0.5).map(i32::from);
            assert!((c[0] - 200).abs() < 25 && (c[1] - 60).abs() < 20 && (c[2] - 40).abs() < 20, "{c:?}");
        }
        let (_, _, thumb) = media::grab_frame(&v, 0.3, 64, 64).unwrap();
        assert!((thumb[0] as i32 - 200).abs() < 25 && (thumb[1] as i32 - 60).abs() < 20, "{:?}", &thumb[..4]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
