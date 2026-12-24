use super::*;

/// Test media: $CAMTUX_TESTMEDIA if set, otherwise generated once with
/// ffmpeg's built-in test sources (skipped when ffmpeg is unavailable).
fn test_media() -> Option<PathBuf> {
    if let Some(d) = std::env::var_os("CAMTUX_TESTMEDIA") {
        return Some(PathBuf::from(d));
    }
    if !crate::media::tool_available("ffmpeg") {
        return None;
    }
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let d = std::env::temp_dir().join(format!("camtux-gen-media-{}", std::process::id()));
        std::fs::create_dir_all(&d).ok()?;
        let make = |args: &[&str], out: &str| -> bool {
            crate::proc::command("ffmpeg")
                .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
                .args(args)
                .arg(d.join(out))
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        };
        let ok = make(&["-f", "lavfi", "-i", "testsrc2=size=1280x720:rate=30:duration=6", "-f", "lavfi", "-i", "sine=frequency=440:duration=6", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"], "clip.mp4")
            && make(&["-f", "lavfi", "-i", "sine=frequency=220:duration=8", "-c:a", "libmp3lame"], "song.mp3")
            && make(&["-f", "lavfi", "-i", "color=c=orange:size=400x300,format=rgba", "-frames:v", "1"], "logo.png")
            && make(&["-f", "lavfi", "-i", "aevalsrc='if(between(t,2,4),0,0.3*sin(2*PI*440*t))':s=44100:d=6", "-c:a", "libmp3lame"], "gap.mp3");
        ok.then_some(d)
    })
    .clone()
}


/// End-to-end: needs ffmpeg and the media in $CAMTUX_TESTMEDIA.
#[test]
fn export_everything() {
    let Some(dir) = test_media() else { return };
    let mut p = Project { width: 1280, height: 720, ..Default::default() };
    let mut ids = vec![];
    for f in ["clip.mp4", "song.mp3", "logo.png"] {
        let id = p.new_id();
        p.media.push(crate::media::probe(&dir.join(f), id).unwrap());
        ids.push(id);
    }
    assert_eq!(p.media[1].kind, MediaKind::Audio);
    assert_eq!(p.media[2].kind, MediaKind::Image);
    // video 0-6 with fade-in transition
    let mut v = p.make_clip(ClipContent::Media { media_id: ids[0] }, 0.0, 6.0);
    v.trans_in = Some(Transition { kind: TransitionKind::Fade, duration: 1.0 });
    v.trans_out = Some(Transition { kind: TransitionKind::SlideLeft, duration: 1.0 });
    p.place_clip(v, 0);
    // mp3 under it, trimmed, with fades and volume
    let mut a = p.make_clip(ClipContent::Media { media_id: ids[1] }, 1.0, 4.0);
    a.src_in = 2.0;
    a.fade_in = 0.5;
    a.fade_out = 1.0;
    a.volume = 0.5;
    p.place_clip(a, 1);
    let mut img = p.make_clip(ClipContent::Media { media_id: ids[2] }, 0.5, 3.0);
    img.xform = Xform { cx: 1050.0, cy: 160.0, scale: 0.5, rotation: 10.0 };
    let ti = p.add_track();
    p.place_clip(img, ti);
    let ti = p.add_track();
    let mut t = p.make_clip(ClipContent::Text(TextAnn { text: "Hello CamTux\nsecond line".into(), ..Default::default() }), 0.0, 6.0);
    t.xform = Xform { cx: 640.0, cy: 600.0, scale: 1.0, rotation: 0.0 };
    p.place_clip(t, ti);
    let ti = p.add_track();
    let mut ar = p.make_clip(ClipContent::Shape(ShapeAnn::new(ShapeKind::Arrow)), 0.0, 6.0);
    ar.xform = Xform { cx: 300.0, cy: 300.0, scale: 1.0, rotation: -30.0 };
    p.place_clip(ar, ti);
    let ti = p.add_track();
    let mut bl = p.make_clip(ClipContent::Shape(ShapeAnn::new(ShapeKind::Blur)), 0.0, 3.0);
    bl.xform = Xform { cx: 900.0, cy: 450.0, scale: 0.8, rotation: 0.0 };
    p.place_clip(bl, ti);
    let mut sp = p.make_clip(ClipContent::Shape(ShapeAnn::new(ShapeKind::Spotlight)), 3.0, 3.0);
    sp.xform = Xform { cx: 640.0, cy: 360.0, scale: 0.8, rotation: 0.0 };
    p.place_clip(sp, ti);
    let zid = p.new_id();
    p.zooms.push(ZoomKey { id: zid, time: 2.0, ramp: 0.5, scale: 2.0, cx: 300.0, cy: 300.0, auto: false });
    let zid = p.new_id();
    p.zooms.push(ZoomKey { id: zid, time: 3.0, ramp: 0.5, scale: 1.0, cx: 640.0, cy: 360.0, auto: false });

    // project round trip
    let out_dir = std::env::temp_dir().join("camtux-test");
    let _ = std::fs::create_dir_all(&out_dir);
    p.save(&out_dir.join("t.camtux")).unwrap();
    let p = Project::load(&out_dir.join("t.camtux")).unwrap();

    // stills via the preview renderer
    let mut r = Renderer::new(false);
    for t in [0.5, 1.5, 2.6, 4.0, 5.7] {
        r.render(&p, t, 1280).save_png(out_dir.join(format!("still_{t}.png"))).unwrap();
    }

    for (name, kind) in [
        ("out.mp4", ExportKind::Mp4 { crf: 23 }),
        ("out.mp3", ExportKind::Mp3 { kbps: 192 }),
        ("out.webm", ExportKind::WebM { crf: 36 }),
        ("out.gif", ExportKind::Gif { fps: 12 }),
        ("out.flac", ExportKind::Flac),
        ("out.m4a", ExportKind::M4a { kbps: 128 }),
        ("out.ogg", ExportKind::Ogg { kbps: 128 }),
    ] {
        let job = ExportJob::new(out_dir.join(name));
        let t0 = std::time::Instant::now();
        run_export(&p, &out_dir.join(name), kind, None, if matches!(kind, ExportKind::Gif { .. }) { 0.4 } else { 1.0 }, None, &job).unwrap();
        eprintln!("{name}: {:.1}s", t0.elapsed().as_secs_f32());
        assert_eq!(job.fraction(), 1.0);
    }
    // mp3-only editing: cut a range out of the song and export
    let mut q = Project::default();
    let id = q.new_id();
    q.media.push(crate::media::probe(&dir.join("song.mp3"), id).unwrap());
    let c = q.make_clip(ClipContent::Media { media_id: id }, 0.0, 8.0);
    q.place_clip(c, 0);
    q.cut_range(2.0, 5.0, true);
    let job = ExportJob::new(out_dir.join("cut.mp3"));
    run_export(&q, &out_dir.join("cut.mp3"), ExportKind::Mp3 { kbps: 128 }, None, 1.0, Some(-14.0), &job).unwrap();
}

#[test]
fn audio_features() {
    let Some(dir) = test_media() else { return };
    let gap = dir.join("gap.mp3");
    assert!(gap.exists(), "make gap.mp3 first");
    let mut p = Project::default();
    let id = p.new_id();
    p.media.push(crate::media::probe(&gap, id).unwrap());
    let mut c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 6.0);
    let sil = detect_silences(&p, &c, -40.0, 0.8, 0.1).unwrap();
    eprintln!("silences: {sil:?}");
    assert_eq!(sil.len(), 1);
    assert!((sil[0].0 - 2.1).abs() < 0.1 && (sil[0].1 - 3.9).abs() < 0.1);
    // 2x speed, fade the first second down to zero, effects on
    c.speed = 2.0;
    c.duration = 3.0;
    c.envelope = vec![(0.0, 1.0), (1.0, 0.0)];
    c.audio_fx = AudioFx { compressor: true, mono: true, bass: 6.0, treble: -3.0, noise_reduction: true, leveling: false };
    p.place_clip(c, 0);
    let out = std::env::temp_dir().join("camtux-test/env.wav");
    // (its own folder: don't rely on another test having made it)
    let _ = std::fs::create_dir_all(out.parent().unwrap());
    let job = ExportJob::new(out.clone());
    run_export(&p, &out, ExportKind::Wav, None, 1.0, None, &job).unwrap();
    let m = crate::media::probe(&out, 9).unwrap();
    eprintln!("env.wav duration {}", m.duration);
    assert!((m.duration - 3.0).abs() < 0.05);
}

#[test]
fn video_looks() {
    let Some(dir) = test_media() else { return };
    let mut p = Project { width: 1280, height: 720, ..Default::default() };
    let id = p.new_id();
    p.media.push(crate::media::probe(&dir.join("clip.mp4"), id).unwrap());
    // background clip: warm, vignette, lift/gain
    let mut a = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 6.0);
    a.look.temperature = 0.8;
    a.look.vignette = 0.8;
    a.look.gain = [1.0, 0.9, 0.9];
    a.look.lift = [0.0, 0.0, 0.15];
    p.place_clip(a, 0);
    // picture-in-picture: cropped, rounded, border, shadow, animated, green keyed out, grey
    let mut b = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 6.0);
    b.xform = Xform { cx: 900.0, cy: 220.0, scale: 0.35, rotation: 0.0 };
    b.end_xform = Some(Xform { cx: 380.0, cy: 470.0, scale: 0.45, rotation: -8.0 });
    b.look.crop = [100.0, 40.0, 100.0, 40.0];
    b.look.corner = 30.0;
    b.look.border = 6.0;
    b.look.shadow = 40.0;
    b.look.chroma = true;
    b.look.chroma_color = [0, 255, 0];
    b.look.saturation = 0.0;
    b.trans_in = Some(Transition { kind: TransitionKind::Pop, duration: 0.6 });
    let ti = p.add_track();
    p.place_clip(b, ti);
    let mut t = p.make_clip(ClipContent::Text(TextAnn { text: "typewriter effect".into(), typewriter: 2.0, ..Default::default() }), 0.0, 6.0);
    t.xform.cy = 640.0;
    let ti = p.add_track();
    p.place_clip(t, ti);
    let out_dir = std::env::temp_dir().join("camtux-test");
    let _ = std::fs::create_dir_all(&out_dir);
    let mut r = Renderer::new(false);
    for t in [0.3, 1.0, 3.0, 5.5] {
        r.render(&p, t, 1280).save_png(out_dir.join(format!("look_{t}.png"))).unwrap();
    }
    // vertical canvas with blurred background fill + an inverting LUT
    let lut = out_dir.join("invert.cube");
    let mut txt = String::from("LUT_3D_SIZE 2\n");
    for bb in 0..2 { for g in 0..2 { for rr in 0..2 { txt.push_str(&format!("{} {} {}\n", 1 - rr, 1 - g, 1 - bb)); } } }
    std::fs::write(&lut, txt).unwrap();
    let mut q = Project { width: 720, height: 1280, ..Default::default() };
    let id = q.new_id();
    q.media.push(crate::media::probe(&dir.join("clip.mp4"), id).unwrap());
    let mut c = q.make_clip(ClipContent::Media { media_id: id }, 0.0, 6.0);
    c.look.blur_fill = true;
    c.look.lut = Some(lut);
    c.look.lut_mix = 1.0;
    q.place_clip(c, 0);
    r.render(&q, 2.0, 720).save_png(out_dir.join("vertical.png")).unwrap();
}

#[test]
fn long_envelope_exports() {
    let Some(dir) = test_media() else { return };
    let mut p = Project::default();
    let id = p.new_id();
    p.media.push(crate::media::probe(&dir.join("song.mp3"), id).unwrap());
    let mut c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 8.0);
    // 1200 alternating points: far beyond the old nesting limit
    c.envelope = (0..1200).map(|i| (i as f64 * 0.0066, if i % 2 == 0 { 1.0 } else { 0.3 })).collect();
    p.place_clip(c, 0);
    let out = std::env::temp_dir().join("camtux-test/long_env.mp3");
    // (its own folder: don't rely on another test having made it)
    let _ = std::fs::create_dir_all(out.parent().unwrap());
    let job = ExportJob::new(out.clone());
    export_to(&p, &out, ExportKind::Mp3 { kbps: 128 }, None, 1.0, None, &job).unwrap();
    assert!(out.exists());
    // exporting over a source file is refused and leaves it intact
    let src = dir.join("song.mp3");
    let before = std::fs::metadata(&src).unwrap().len();
    assert!(export_to(&p, &src, ExportKind::Mp3 { kbps: 128 }, None, 1.0, None, &job).is_err());
    assert_eq!(std::fs::metadata(&src).unwrap().len(), before);
}

#[test]
fn envelope_simplification_keeps_duck_shapes() {
    // 1500 ducked phrases = 6000 corner points: all must survive exactly
    let mut pts = vec![];
    for k in 0..1500 {
        let t = k as f64 * 3.0;
        pts.extend([(t, 1.0), (t + 0.4, 0.25), (t + 1.6, 0.25), (t + 2.0, 1.0)]);
    }
    assert_eq!(simplify_envelope(&pts).len(), pts.len());
    // collinear points are dropped, ends kept
    let line: Vec<(f64, f32)> = (0..100).map(|i| (i as f64, 0.5)).collect();
    assert_eq!(simplify_envelope(&line), vec![(0.0, 0.5), (99.0, 0.5)]);
    // far beyond the cap: reduced, first and last kept
    let noisy: Vec<(f64, f32)> = (0..20000).map(|i| (i as f64 * 0.01, ((i * 7919) % 100) as f32 / 50.0)).collect();
    let s = simplify_envelope(&noisy);
    assert!(s.len() <= MAX_ENVELOPE_POINTS);
    assert_eq!(s.first(), noisy.first());
    assert_eq!(s.last(), noisy.last());
}

#[test]
fn envelope_tree_matches_model() {
    if !crate::media::tool_available("ffmpeg") {
        return;
    }
    let mut c = Project::default().make_clip(ClipContent::Text(TextAnn::default()), 0.0, 10.0);
    c.envelope = (0..500).map(|i| (i as f64 * 0.017, ((i * 37) % 21) as f32 / 10.0)).collect();
    c.sort_envelope();
    let expr = envelope_expr(&c.envelope, "t");
    // feed a constant 1.0 signal through the envelope and read it back
    let out = crate::proc::command("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-f", "lavfi", "-i", "aevalsrc=1:s=8000:d=10:n=1"])
        .args(["-af", &format!("volume='{expr}':eval=frame"), "-f", "f32le", "-ac", "1", "-"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let samples: Vec<f32> = out.stdout.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    for i in (0..samples.len()).step_by(97) {
        let t = i as f64 / 8000.0;
        let want = c.env_gain(t);
        assert!((samples[i] - want).abs() < 0.01, "t={t}: ffmpeg {} vs model {want}", samples[i]);
    }
}

/// How long an export takes, and what of it.
/// `CAMTUX_PERF_EXPORT=1 cargo test --release export_speed -- --nocapture`
#[test]
fn export_speed() {
    if std::env::var_os("CAMTUX_PERF_EXPORT").is_none() {
        return;
    }
    let d = std::env::temp_dir().join("camtux-perf-export");
    std::fs::create_dir_all(&d).unwrap();
    let src = d.join("screen.mp4");
    if !src.exists() {
        assert!(media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "testsrc2=s=1920x1080:r=30:d=10", "-c:v", "libx264", "-preset", "veryfast", "-tune", "zerolatency", "-crf", "20", "-force_key_frames", "expr:gte(t,n_forced)", "-pix_fmt", "yuv420p"]).arg(&src).status().unwrap().success());
    }
    let mut p = Project { width: 1920, height: 1080, fps: 30, ..Default::default() };
    p.media.push(media::probe(&src, 1).unwrap());
    let c = p.make_clip(ClipContent::Media { media_id: 1 }, 0.0, 10.0);
    p.tracks[0].clips.push(c);
    let plain = p.clone();
    p.add_track();
    for i in 0..5 {
        let c = p.make_clip(ClipContent::Text(TextAnn { text: "A callout with some words".into(), ..Default::default() }), i as f64 * 2.0, 1.8);
        p.tracks[1].clips.push(c);
    }
    p.zooms.push(ZoomKey { id: 900, time: 3.0, ramp: 1.0, scale: 1.8, cx: 600.0, cy: 500.0, auto: false });
    for (name, p) in [("video", &plain), ("video, callouts, zoom", &p)] {
        let mut r = Renderer::new(false);
        let t0 = std::time::Instant::now();
        for i in 0..300 {
            r.render(p, i as f64 / 30.0, 1920);
        }
        eprintln!("PERF {name}: drawing alone {:.1} s, of which waiting for the video {:.1} s", t0.elapsed().as_secs_f64(), r.take_waited().as_secs_f64());
        let t0 = std::time::Instant::now();
        drawing::draw(p, 0.0, 300, 1920, &mut |_, _| true);
        eprintln!("PERF {name}: drawing with several cores {:.1} s", t0.elapsed().as_secs_f64());
        let t0 = std::time::Instant::now();
        export_to(p, &d.join("out.mp4"), ExportKind::Mp4 { crf: 20 }, None, 1.0, None, &ExportJob::new(d.join("out.mp4"))).unwrap();
        eprintln!("PERF {name}: whole export {:.1} s", t0.elapsed().as_secs_f64());
    }
}
