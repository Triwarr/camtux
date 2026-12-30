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

/// Issue #4: a video took very long to open once (its preview copy was being
/// made at the same time). Jumping in it later must not mean reading through
/// all the pictures up to there.
#[test]
fn one_slow_start_is_not_held_against_a_video() {
    let d = dir("oneslow");
    let v = clock_video(&d, 40);
    let mut p = project(&[&v], 320, 180);
    put(&mut p, 0, 0, 0.0, 0.0, 40.0);
    let mut r = Renderer::for_preview(true);
    r.startup.insert((v.clone(), 1920, 1080), 38.0);
    assert!((time_of(&r.render(&p, 0.0, 320)) - 0.0).abs() < 0.4);
    // (as the interface does all the time: this is where it notes how long
    // the video has taken now)
    std::thread::sleep(std::time::Duration::from_millis(300));
    r.render(&p, 0.1, 320);
    STARTED.with(|n| n.set(0));
    let seen: Vec<f64> = [18.0, 30.0, 8.0, 17.0].iter().map(|t| time_of(&r.render(&p, *t, 320)) - t).collect();
    let started = STARTED.with(|n| n.get());
    eprintln!("ONESLOW {started} started, takes {:.2} s", r.takes(&p.media[0]));
    // (the clock in the picture begins again every 12.8 s)
    let off = |o: f64| (o + 0.4).rem_euclid(12.81) - 0.4;
    assert!(seen.iter().all(|o| off(*o).abs() < 0.4) && started == 4, "{seen:?} {started}");
    let _ = std::fs::remove_dir_all(&d);
}
