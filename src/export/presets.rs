//! Ready-made exports: for a place, not for a bitrate.

use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Preset {
    YouTube1080,
    YouTube4K,
    Discord10,
    Discord25,
    Vertical,
}

/// How a wide picture gets into a tall one.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Framing {
    /// Fill it, and leave out what is at the sides; or all of the picture,
    /// with a blurred copy above and below.
    pub fill: bool,
    /// Which part is kept: 0 left, 0.5 the middle, 1 right.
    pub at: f32,
}

impl Default for Framing {
    fn default() -> Self {
        Self { fill: true, at: 0.5 }
    }
}

impl Preset {
    pub const ALL: [Preset; 5] = [Preset::YouTube1080, Preset::YouTube4K, Preset::Discord10, Preset::Discord25, Preset::Vertical];
    pub fn label(self) -> &'static str {
        match self {
            Preset::YouTube1080 => "YouTube 1080p",
            Preset::YouTube4K => "YouTube 4K",
            Preset::Discord10 => "Discord 10 MB",
            Preset::Discord25 => "Discord 25 MB",
            Preset::Vertical => "Vertical 9:16 (TikTok)",
        }
    }
    /// The most it may be, in bytes.
    pub fn limit(self) -> Option<u64> {
        match self {
            Preset::Discord10 => Some(10_000_000),
            Preset::Discord25 => Some(25_000_000),
            _ => None,
        }
    }
    /// What is exported for it: the project as it has to be, how, and how
    /// large it gets (1: as the project). (The export window has settings for
    /// all of it now: this is what they have to come to.)
    #[cfg(test)]
    pub fn plan(self, p: &Project, f: Framing) -> (Project, ExportKind, f32) {
        // (a tall video is measured by its width)
        let short = p.width.min(p.height).max(1) as f32;
        match self {
            Preset::YouTube1080 => (p.clone(), ExportKind::Mp4 { crf: 18 }, 1080.0 / short),
            Preset::YouTube4K => (p.clone(), ExportKind::Mp4 { crf: 18 }, 2160.0 / short),
            Preset::Vertical => (upright(p, f), ExportKind::Mp4 { crf: 19 }, 1.0),
            Preset::Discord10 | Preset::Discord25 => (p.clone(), ExportKind::Fit { bytes: self.limit().unwrap_or(10_000_000), most: 0 }, 1.0),
        }
    }
}

/// How a video of `secs` seconds is made to fit into so many bytes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Squeeze {
    pub w: u32,
    pub h: u32,
    pub fps: u32,
    pub video_kbps: u32,
    pub audio_kbps: u32,
}

/// Room for the file's own bookkeeping.
const SPARE: f64 = 0.965;

/// No higher than `most` (0: than 1080). None: it is too long for that; see
/// [`longest`].
pub fn squeeze(p: &Project, secs: f64, bytes: u64, most: u32) -> Option<Squeeze> {
    let all = bytes as f64 * SPARE * 8.0 / 1000.0 / secs.max(0.1);
    let audio = match all {
        a if a >= 1500.0 => 128,
        a if a >= 500.0 => 96,
        a if a >= 220.0 => 64,
        _ => 40,
    };
    // (more than this isn't seen any more)
    let video = (all - audio as f64 - 4.0).min(16_000.0);
    if video < LEAST {
        return None;
    }
    // as large as it can be and still look good: what is on a screen mostly
    // stands still, and needs few bits a pixel
    let fps = if p.fps > 30 && video < 5000.0 { 30 } else { p.fps };
    let (pw, ph) = (p.width.max(2) as f64, p.height.max(2) as f64);
    let short = pw.min(ph);
    let most = if most == 0 { 1080.0 } else { most as f64 };
    let mut k = 1.0f64.min(most / short);
    for s in std::iter::once(most).chain([1440.0, 1080.0, 900.0, 720.0, 540.0, 480.0, 360.0, 270.0].into_iter().filter(|s| *s < most)) {
        k = 1.0f64.min(s / short);
        if video * 1000.0 / (pw * k * ph * k * fps as f64) >= 0.035 {
            break;
        }
    }
    let even = |v: f64| ((v / 2.0).round() as u32 * 2).max(2);
    Some(Squeeze { w: even(pw * k), h: even(ph * k), fps, video_kbps: video as u32, audio_kbps: audio })
}

/// The least a picture needs, in kbit/s.
const LEAST: f64 = 70.0;

/// How long a video can be that still fits.
pub fn longest(bytes: u64) -> f64 {
    bytes as f64 * SPARE * 8.0 / 1000.0 / (LEAST + 44.0)
}

/// The project as a tall one, 1080 by 1920.
pub fn upright(p: &Project, f: Framing) -> Project {
    const W: u32 = 1080;
    const H: u32 = 1920;
    let mut q = p.clone();
    let (pw, ph) = (p.width as f32, p.height as f32);
    if (pw / ph - W as f32 / H as f32).abs() < 0.01 {
        q.resize_canvas(W, H);
        return q;
    }
    if !f.fill {
        q.resize_canvas(W, H);
        // (behind what is there, wherever that leaves room)
        for (ti, c) in q.tracks.iter_mut().enumerate().flat_map(|(ti, t)| t.clips.iter_mut().map(move |c| (ti, c))) {
            // (one that fills the picture from left to right, or, with
            // nothing under it, from top to bottom: not a camera at the side)
            let alone = || !p.tracks[..ti].iter().filter(|t| !t.hidden).flat_map(|t| &t.clips).any(|o| o.start < c.end() && o.end() > c.start && o.media_id().and_then(|m| p.media(m)).is_some_and(|m| m.has_video()));
            let fills = |m: &MediaItem| p.clip(c.id).is_some_and(|c| m.width as f32 * c.xform.scale > pw * 0.9 || m.height as f32 * c.xform.scale > ph * 0.9 && alone());
            if let ClipContent::Media { media_id } = c.content
                && p.media(media_id).is_some_and(|m| m.has_video() && fills(m))
            {
                c.look.blur_fill = true;
            }
        }
        return q;
    }
    // the part of the picture that is kept
    let ratio = W as f32 / H as f32;
    let (fw, fh) = if pw / ph > ratio { (ph * ratio, ph) } else { (pw, pw / ratio) };
    let at = f.at.clamp(0.0, 1.0);
    let (x0, y0) = ((pw - fw) * at, (ph - fh) * at);
    let k = H as f32 / fh;
    let mut text = crate::render::TextEngine::default();
    for c in q.tracks.iter_mut().flat_map(|t| &mut t.clips) {
        let media = c.media_id().and_then(|m| p.media(m));
        // what a text or a logo says must stay readable: it comes along into
        // the picture; what points at something stays where that is
        let size = match (&c.content, media) {
            (ClipContent::Text(t), _) => Some(text.measure(t)),
            // (and so does the camera in its corner, but not a video or photo
            // that is simply narrow)
            (_, Some(m)) if m.has_video() && (m.width as f32 * c.xform.scale) < pw * 0.5 && (m.height as f32 * c.xform.scale) < ph * 0.6 => Some((m.width as f32, m.height as f32)),
            _ => None,
        };
        for x in std::iter::once(&mut c.xform).chain(c.end_xform.as_mut()) {
            (x.cx, x.cy) = (x.cx - x0, x.cy - y0);
            if let Some((w, h)) = size {
                let (room, high) = (fw * 0.92, fh * 0.92);
                x.scale = x.scale.min(room / w.max(1.0)).min(high / h.max(1.0));
                let (w, h) = (w * x.scale / 2.0, h * x.scale / 2.0);
                x.cx = x.cx.clamp(fw * 0.04 + w, (fw * 0.96 - w).max(fw * 0.04 + w));
                x.cy = x.cy.clamp(fh * 0.04 + h, (fh * 0.96 - h).max(fh * 0.04 + h));
            }
            (x.cx, x.cy, x.scale) = (x.cx * k, x.cy * k, x.scale * k);
        }
        for a in &mut c.anims {
            for s in std::iter::once(&mut a.to).chain(a.from.as_mut()) {
                s.dx *= k;
                s.dy *= k;
            }
        }
    }
    for z in &mut q.zooms {
        (z.cx, z.cy) = ((z.cx - x0) * k, (z.cy - y0) * k);
        // (zoomed out: the middle of what is kept)
        if z.scale <= 1.001 {
            (z.cx, z.cy) = (W as f32 / 2.0, H as f32 / 2.0);
        }
    }
    (q.width, q.height) = (W, H);
    q
}

/// Encode twice: the first time to see where the difficult parts are, the
/// second time with exactly the bits there are. (What the timeline looks and
/// sounds like is in `from`, once.)
pub(super) fn fit_into(from: &std::path::Path, out: &std::path::Path, s: Squeeze, bytes: u64, secs: f64, sound: bool, job: &ExportJob) -> anyhow::Result<()> {
    let log = temp_name("pass");
    let _logs = [TempFile(PathBuf::from(format!("{}-0.log", log.display()))), TempFile(PathBuf::from(format!("{}-0.log.mbtree", log.display())))];
    let mut kbps = s.video_kbps as f64;
    let filter = format!("fps={},scale={}:{}:flags=lanczos,format=yuv420p", s.fps, s.w, s.h);
    let run = |pass: u32, kbps: f64, a: f64, b: f64| -> anyhow::Result<bool> {
        let mut c = media::ffmpeg();
        c.args(["-y", "-progress", "pipe:1", "-i"]).arg(from).args(["-vf", &filter, "-c:v", "libx264", "-preset", "medium"]);
        c.args(["-b:v", &format!("{kbps:.0}k"), "-maxrate", &format!("{:.0}k", kbps * 2.5), "-bufsize", &format!("{:.0}k", kbps * 5.0), "-pass", &pass.to_string(), "-passlogfile"]).arg(&log).args(HD_COLOURS);
        if pass == 1 {
            c.args(["-an", "-f", "null", "-"]);
        } else {
            if sound {
                c.args(["-c:a", "aac", "-b:a", &format!("{}k", s.audio_kbps)]);
            }
            c.args(["-movflags", "+faststart", "-t", &format!("{secs:.3}")]).arg(out);
        }
        c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = crate::system::spawn_helper(c)?;
        let err = collect_stderr(&mut child);
        let lines = child.stdout.take();
        let j = job.clone();
        let follow = std::thread::spawn(move || {
            for l in lines.into_iter().flat_map(|l| BufReader::new(l).lines()).map_while(Result::ok) {
                if let Some(us) = l.strip_prefix("out_time_us=").and_then(|v| v.trim().parse::<f64>().ok()) {
                    j.at(a + (us / 1e6 / secs).clamp(0.0, 1.0) * (b - a));
                }
            }
        });
        let st = finish_up(&mut child, job)?;
        let _ = follow.join();
        match st {
            None => Ok(false),
            Some(st) if !st.success() => {
                std::thread::sleep(std::time::Duration::from_millis(100));
                anyhow::bail!("ffmpeg failed: {}", err.lock().map(|e| e.trim().to_string()).unwrap_or_default())
            }
            _ => Ok(true),
        }
    };
    job.say("Finding the best quality for this size…");
    if !run(1, kbps, 0.7, 0.82)? {
        return Ok(());
    }
    for _ in 0..4 {
        job.say("Making it fit…");
        if !run(2, kbps, 0.82, 0.99)? {
            return Ok(());
        }
        let is = std::fs::metadata(out)?.len();
        if is <= bytes {
            crate::log::note(format!("fitted into {:.1} MB: {:.2} MB, {}×{} at {} fps, {kbps:.0} kbit/s", bytes as f64 / 1e6, is as f64 / 1e6, s.w, s.h, s.fps));
            return Ok(());
        }
        // (a short or a busy one comes out larger than asked for)
        kbps = (kbps * bytes as f64 / is as f64 * 0.96).max(20.0);
    }
    anyhow::bail!("It could not be made smaller than {:.0} MB. Export a shorter part of it.", bytes as f64 / 1e6)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(p: &mut Project, s: &str, size: f32, at: (f32, f32)) -> Id {
        let mut c = p.make_clip(ClipContent::Text(TextAnn { text: s.into(), size, ..Default::default() }), 0.0, 2.0);
        (c.xform.cx, c.xform.cy) = at;
        let id = c.id;
        p.tracks[1].clips.push(c);
        let n = p.tracks[1].clips.len() as f64;
        p.tracks[1].clips.last_mut().unwrap().start = (n - 1.0) * 2.0;
        id
    }

    #[test]
    fn sizes_are_worked_out() {
        let p = Project { fps: 60, ..Default::default() };
        // short: all there is; long: smaller and at last too long
        let s = squeeze(&p, 5.0, 10_000_000, 0).unwrap();
        assert_eq!((s.w, s.h, s.fps), (1920, 1080, 60));
        let mut last = u32::MAX;
        for secs in [30.0, 60.0, 180.0, 400.0, 650.0] {
            let s = squeeze(&p, secs, 10_000_000, 0).unwrap();
            assert!((s.video_kbps + s.audio_kbps) as f64 * 1000.0 / 8.0 * secs < 9_800_000.0, "{secs}: {s:?}");
            assert!(s.h <= last && s.h.is_multiple_of(2) && s.w.is_multiple_of(2));
            last = s.h;
        }
        assert!(last <= 480, "{last}");
        assert!(squeeze(&p, longest(10_000_000) - 1.0, 10_000_000, 0).is_some());
        assert!(squeeze(&p, longest(10_000_000) + 60.0, 10_000_000, 0).is_none());
        // (4K projects come down to 1080 lines)
        // no higher than asked for, also when more would fit
        assert_eq!(squeeze(&Project { width: 2560, height: 1440, ..Default::default() }, 30.0, 50_000_000, 720).map(|s| (s.w, s.h)), Some((1280, 720)));
        assert_eq!(squeeze(&Project { width: 3840, height: 2160, ..Default::default() }, 3.0, 90_000_000, 2160).unwrap().h, 2160);
        assert_eq!(squeeze(&Project { width: 3840, height: 2160, ..Default::default() }, 3.0, 25_000_000, 0).unwrap().h, 1080);
    }

    #[test]
    fn a_wide_picture_becomes_a_tall_one() {
        let mut p = Project::default();
        let m = p.new_id();
        p.media.push(MediaItem { id: m, path: "/nowhere.mp4".into(), kind: MediaKind::Video, duration: 9.0, width: 1920, height: 1080, has_audio: false, cursor_log: None, cursor_layer: false });
        let c = p.make_clip(ClipContent::Media { media_id: m }, 0.0, 9.0);
        let v = c.id;
        p.tracks[0].clips.push(c);
        let corner = text(&mut p, "logo", 60.0, (1800.0, 1000.0));
        let wide = text(&mut p, "a rather long line of text that is very wide", 80.0, (960.0, 200.0));
        let shape = p.make_clip(ClipContent::Shape(ShapeAnn::new(ShapeKind::Arrow)), 6.0, 1.0);
        let arrow = shape.id;
        p.tracks[1].clips.push(shape);
        // (the camera of a recording, in its corner)
        let cam = p.make_clip(ClipContent::Media { media_id: m }, 0.0, 9.0);
        let cam = Clip { xform: Xform { cx: 1640.0, cy: 905.0, scale: 0.25, rotation: 0.0 }, ..cam };
        let camera = cam.id;
        p.add_track();
        p.tracks.last_mut().unwrap().clips.push(cam);
        let mut e = crate::render::TextEngine::default();
        for at in [0.0, 0.5, 1.0] {
            let q = upright(&p, Framing { fill: true, at });
            assert_eq!((q.width, q.height), (1080, 1920));
            let x = q.clip(v).unwrap().xform;
            let (w, h) = (1920.0 * x.scale, 1080.0 * x.scale);
            assert!((h - 1920.0).abs() < 1.0 && (x.cy - 960.0).abs() < 1.0);
            // the picture covers all of it, from the part that was asked for
            let left = x.cx - w / 2.0;
            assert!((left + (w - 1080.0) * at).abs() < 1.0, "{at}: {left}");
            for id in [corner, wide] {
                let c = q.clip(id).unwrap();
                let ClipContent::Text(t) = &c.content else { panic!() };
                let (tw, th) = e.measure(t);
                let (tw, th) = (tw * c.xform.scale / 2.0, th * c.xform.scale / 2.0);
                assert!(c.xform.cx - tw > 0.0 && c.xform.cx + tw < 1080.0 && c.xform.cy - th > 0.0 && c.xform.cy + th < 1920.0, "{at}: {:?}", c.xform);
            }
            let x = q.clip(camera).unwrap().xform;
            let (w, h) = (1920.0 * x.scale / 2.0, 1080.0 * x.scale / 2.0);
            assert!(w > 200.0 && x.cx - w > 0.0 && x.cx + w < 1080.0 && x.cy + h < 1920.0, "{at}: the camera is at {x:?}");
            let x = q.clip(v).unwrap().xform;
            // (an arrow stays with what it points at)
            let k = x.scale;
            assert!((q.clip(arrow).unwrap().xform.cx - (left + 960.0 * k)).abs() < 1.0);
        }
        // all of it, with a blurred copy behind
        let q = upright(&p, Framing { fill: false, at: 0.5 });
        let c = q.clip(v).unwrap();
        assert!((1920.0 * c.xform.scale - 1080.0).abs() < 1.0 && c.look.blur_fill);
        assert!(!q.clip(camera).unwrap().look.blur_fill);
        // a narrow one too, unless it is next to another
        for (fills, alone) in [(true, true), (false, false)] {
            let mut p = p.clone();
            p.media[0].width = 1440;
            if alone {
                p.tracks.last_mut().unwrap().clips.clear();
            } else {
                let mut side = p.clip(v).unwrap().clone();
                (side.id, side.xform.cx) = (camera, 300.0);
                p.tracks.last_mut().unwrap().clips = vec![side];
            }
            let q = upright(&p, Framing { fill: false, at: 0.5 });
            assert_eq!(q.clip(if alone { v } else { camera }).unwrap().look.blur_fill, fills);
        }
        // a telephone's video, as high as the picture, fills the tall one
        let mut phone = p.clone();
        (phone.media[0].width, phone.media[0].height) = (1080, 1920);
        phone.tracks.last_mut().unwrap().clips.clear();
        phone.clip_mut(v).unwrap().xform.scale = 1080.0 / 1920.0;
        for kind in [MediaKind::Video, MediaKind::Image] {
            phone.media[0].kind = kind;
            let x = upright(&phone, Framing { fill: true, at: 0.5 }).clip(v).unwrap().xform;
            assert!((1080.0 * x.scale - 1080.0).abs() < 1.0 && (x.cx - 540.0).abs() < 1.0 && (x.cy - 960.0).abs() < 1.0, "{kind:?}: {x:?}");
        }
        // one that is upright already only changes size
        let tall = Project { width: 720, height: 1280, ..Default::default() };
        assert_eq!(upright(&tall, Framing::default()).width, 1080);
    }

    /// Real exports: under the limit, whatever is in the picture, and with
    /// its sound; the others at the size they promise.
    #[test]
    fn exports_keep_their_promise() {
        let d = std::env::temp_dir().join(format!("camtux-presets-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let src = d.join("noise.mp4");
        // (noise: the worst there is for an encoder)
        assert!(media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "nullsrc=s=640x360:r=30:d=4,geq=random(1)*255:128:128", "-f", "lavfi", "-i", "sine=440:d=4", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "10"]).arg(&src).status().unwrap().success());
        let mut p = Project { width: 640, height: 360, ..Default::default() };
        let m = media::probe(&src, 77).unwrap();
        p.media.push(m);
        let c = p.make_clip(ClipContent::Media { media_id: 77 }, 0.0, 4.0);
        p.tracks[0].clips.push(c);
        for bytes in [300_000u64, 1_000_000] {
            let out = d.join("small.mp4");
            export_to(&p, &out, ExportKind::Fit { bytes, most: 0 }, None, 1.0, Some(-14.0), &ExportJob::new(out.clone())).unwrap();
            let is = std::fs::metadata(&out).unwrap().len();
            let m = media::probe(&out, 1).unwrap();
            eprintln!("FIT {bytes}: {is}, {}x{}", m.width, m.height);
            assert!(is <= bytes && is > bytes / 3, "{is} of {bytes}");
            assert!((m.duration - 4.0).abs() < 0.2 && m.has_audio);
        }
        let e = export_to(&p, &d.join("no.mp4"), ExportKind::Fit { bytes: 20_000, most: 0 }, None, 1.0, None, &ExportJob::new(d.join("no.mp4"))).unwrap_err();
        assert!(e.contains("too long"), "{e}");
        assert!(!d.join("no.mp4").exists());
        p.tracks[0].clips[0].duration = 0.4;
        for (r, w, h) in [(Preset::YouTube1080, 1920, 1080), (Preset::Vertical, 1080, 1920)] {
            let (q, kind, scale) = r.plan(&p, Framing::default());
            let out = d.join("big.mp4");
            export_to(&q, &out, kind, None, scale, Some(-14.0), &ExportJob::new(out.clone())).unwrap();
            let m = media::probe(&out, 1).unwrap();
            assert_eq!((m.width, m.height), (w, h), "{r:?}");
        }
        // nothing is left behind
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 3);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
