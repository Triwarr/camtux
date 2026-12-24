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
