//! The pictures of an export, drawn by several processors at a time.
//!
//! One thread reads the videos, picture after picture. The others get those,
//! and draw: one the first picture, the next the second… They come out in
//! order, and exactly as they would one at a time.

use super::*;
use crate::render::{Given, Renderer, SharedImages};
use std::collections::BTreeMap;
use std::sync::mpsc::{channel, sync_channel};
use tiny_skia::Pixmap;

/// How many draw. (The encoder wants something to do, too, and each keeps
/// pictures in memory.)
fn hands(n: u64, w: u32, h: u32) -> usize {
    let cores = std::thread::available_parallelism().map(|c| c.get()).unwrap_or(1);
    let big = (w as u64 * h as u64 * 4) >> 20;
    // (1 GB of pictures at most)
    let room = (1024 / (big.max(1) * 3)).max(1) as usize;
    (cores - 1).clamp(1, 8).min(room).min(1 + n as usize / 15)
}

/// Draw `n` pictures from `from` on and hand them to `to` in order, until it
/// says no.
pub(super) fn draw(p: &Project, from: f64, n: u64, w: u32, to: &mut dyn FnMut(u64, &Pixmap) -> bool) {
    let h = (w as f64 * p.height as f64 / p.width as f64) as u32;
    draw_with(hands(n, w, h), p, from, n, w, to);
}

fn draw_with(hands: usize, p: &Project, from: f64, n: u64, w: u32, to: &mut dyn FnMut(u64, &Pixmap) -> bool) {
    let at = |i: u64| from + i as f64 / p.fps as f64;
    if hands < 2 {
        let mut r = Renderer::new(false);
        for i in 0..n {
            if !to(i, &r.render(p, at(i), w)) {
                break;
            }
        }
        return;
    }
    let images = SharedImages::default();
    std::thread::scope(|s| {
        // (so many pictures are under way at most)
        let (free, wait_free) = channel::<()>();
        for _ in 0..hands * 2 + 1 {
            let _ = free.send(());
        }
        let (work, todo) = sync_channel::<(u64, Given)>(hands);
        let todo = Arc::new(Mutex::new(todo));
        // (or what went wrong with it)
        let (done, drawn) = channel::<(u64, Result<Pixmap, String>)>();
        for _ in 0..hands {
            let (todo, done, images) = (todo.clone(), done.clone(), images.clone());
            s.spawn(move || {
                crate::system::be_gentle();
                let mut r = Renderer::handed(images);
                loop {
                    let next = todo.lock().unwrap_or_else(|e| e.into_inner()).recv();
                    let Ok((i, given)) = next else { break };
                    let pm = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        #[cfg(test)]
                        assert!(p.markers.iter().all(|m| m.name != "break here" || (at(i) - m.time).abs() > 1e-3), "made to break");
                        r.draw_given(p, at(i), w, given)
                    })).map_err(|e| crate::log::said(&*e));
                    let bad = pm.is_err();
                    if done.send((i, pm)).is_err() || bad {
                        break;
                    }
                }
            });
        }
        s.spawn(move || {
            let mut r = Renderer::new(false);
            for i in 0..n {
                if wait_free.recv().is_err() {
                    break;
                }
                match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| r.gather(p, at(i), w))) {
                    Ok(g) => {
                        if work.send((i, g)).is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        let _ = done.send((i, Err(crate::log::said(&*e))));
                        break;
                    }
                }
            }
        });
        drop(todo);
        let mut early: BTreeMap<u64, Pixmap> = BTreeMap::new();
        for i in 0..n {
            let pm = loop {
                if let Some(pm) = early.remove(&i) {
                    break pm;
                }
                match drawn.recv() {
                    Ok((k, Ok(pm))) => {
                        early.insert(k, pm);
                    }
                    // (the threads end by themselves: nobody frees them)
                    bad => {
                        drop(free);
                        let (k, why) = bad.map_or_else(|_| (i, "it stopped by itself".into()), |(k, r)| (k, r.err().unwrap_or_default()));
                        panic!("the picture at {:.2} s could not be drawn: {why}", at(k));
                    }
                }
            };
            if !to(i, &pm) {
                break;
            }
            let _ = free.send(());
        }
        drop(free);
        drop(drawn);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Many hands draw what one does, to the last bit, in order.
    #[test]
    fn many_hands_draw_the_same() {
        if !crate::media::tool_available("ffmpeg") {
            return;
        }
        let d = std::env::temp_dir().join(format!("camtux-hands-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (vid, pic) = (d.join("v.mp4"), d.join("p.png"));
        assert!(crate::media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "testsrc2=s=640x360:r=24:d=3", "-c:v", "libx264", "-pix_fmt", "yuv420p"]).arg(&vid).status().unwrap().success());
        assert!(crate::media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "mandelbrot=s=900x700", "-frames:v", "1"]).arg(&pic).status().unwrap().success());
        let mut p = Project { width: 640, height: 360, fps: 30, ..Default::default() };
        p.media.push(media::probe(&vid, 1).unwrap());
        p.media.push(media::probe(&pic, 2).unwrap());
        while p.tracks.len() < 3 {
            p.add_track();
        }
        // two clips of the same video with a cut, the second one faster and
        // cropped; a small picture; a text that comes in letter by letter
        let mut a = p.make_clip(ClipContent::Media { media_id: 1 }, 0.0, 1.0);
        a.look.brightness = 0.1;
        let mut b = p.make_clip(ClipContent::Media { media_id: 1 }, 1.0, 1.0);
        (b.src_in, b.speed, b.look.corner) = (0.4, 1.7, 30.0);
        p.tracks[0].clips.extend([a, b]);
        let mut c = p.make_clip(ClipContent::Media { media_id: 2 }, 0.3, 1.2);
        c.xform.scale = 0.2;
        p.tracks[1].clips.push(c);
        let mut c = p.make_clip(ClipContent::Text(TextAnn { text: "Many hands".into(), typewriter: 0.8, ..Default::default() }), 0.5, 1.4);
        c.behavior = Some(crate::motion::BehaviorPreset::Fade.behavior());
        p.tracks[2].clips.push(c);
        p.zooms.push(ZoomKey { id: 900, time: 1.2, ramp: 0.6, scale: 1.6, cx: 200.0, cy: 150.0, auto: false });
        let sums = |hands: usize| {
            let mut v = vec![];
            draw_with(hands, &p, 0.05, 58, 480, &mut |i, pm| {
                assert_eq!(i as usize, v.len());
                v.push(crate::media::hash_bytes(pm.data()));
                true
            });
            v
        };
        let one = sums(1);
        assert_eq!(one.len(), 58);
        let different = one.iter().collect::<std::collections::HashSet<_>>().len();
        assert!(different > 50, "{different}");
        for hands in [2, 5] {
            let many = sums(hands);
            let bad: Vec<usize> = (0..58).filter(|i| one[*i] != many[*i]).collect();
            assert!(bad.is_empty() && many.len() == 58, "{hands} hands: {bad:?}");
        }
        // one that can't be drawn says which and why
        let mut q = p.clone();
        q.markers.push(Marker { id: 901, time: 0.5, name: "break here".into() });
        let e = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| draw_with(3, &q, 0.0, 58, 480, &mut |_, _| true))).unwrap_err();
        assert_eq!(crate::log::said(&*e), "the picture at 0.50 s could not be drawn: made to break");
        // stopped in the middle, and nobody waits for anybody
        let mut n = 0;
        draw_with(4, &p, 0.0, 1000, 480, &mut |_, _| {
            n += 1;
            n < 7
        });
        assert_eq!(n, 7);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
