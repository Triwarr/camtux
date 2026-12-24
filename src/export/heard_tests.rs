use super::*;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("camtux-heard-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}
fn tone(d: &std::path::Path, name: &str, expr: &str, secs: u32) -> PathBuf {
    let f = d.join(name);
    assert!(media::ffmpeg().args(["-y", "-f", "lavfi", "-i", &format!("aevalsrc='{expr}':s=48000:d={secs}")]).arg(&f).status().unwrap().success());
    f
}
fn project(f: &std::path::Path) -> (Project, Id) {
    let mut p = Project::default();
    let id = p.new_id();
    p.media.push(media::probe(f, id).unwrap());
    (p, id)
}
/// The left channel of an export, -1..1.
fn wav(p: &Project, d: &std::path::Path) -> Vec<f32> {
    let out = d.join("out.wav");
    export_to(p, &out, ExportKind::Wav, None, 1.0, None, &ExportJob::new(out.clone())).unwrap();
    let o = media::ffmpeg().arg("-i").arg(&out).args(["-f", "f32le", "-ac", "2", "-"]).output().unwrap();
    o.stdout.as_chunks::<8>().0.iter().map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect()
}
fn peak(v: &[f32], a: f64, b: f64) -> f32 {
    v[(a * 48000.0) as usize..(b * 48000.0) as usize].iter().fold(0.0, |m, s| m.max(s.abs()))
}

/// Cutting a clip changes nothing you can hear: no click at the cut.
#[test]
fn cuts_are_silent() {
    let d = dir("cuts");
    let f = tone(&d, "t.wav", "0.5*sin(2*PI*220*t)", 10);
    let (mut p, id) = project(&f);
    let c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 10.0);
    p.tracks[0].clips.push(c);
    let whole = wav(&p, &d);
    for t in [1.2345, 3.3333, 4.00071, 6.789, 8.1] {
        let c = p.tracks[0].clips.iter().find(|c| c.active_at(t)).unwrap().id;
        p.split_clip(c, t).unwrap();
    }
    let cut = wav(&p, &d);
    assert_eq!(whole.len(), cut.len());
    // (a tone of 220 Hz at 0.5 changes at most 0.0145 per sample)
    let jump = cut.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f32::max);
    assert!(jump < 0.03, "a click: {jump}");
    let off = whole.iter().zip(&cut).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(off < 0.03, "{off}");
    let _ = std::fs::remove_dir_all(&d);
}

/// Hundreds of cuts: the same sound as without them, in a video and as
/// sound alone, and in playback.
#[test]
fn hundreds_of_cuts_export() {
    let d = dir("many");
    let f = tone(&d, "a file with quite a long name, as recordings have them, to make the command long.wav", "0.4*sin(2*PI*330*t)*(0.6+0.4*sin(2*PI*0.5*t))", 60);
    let (mut p, id) = project(&f);
    (p.width, p.height) = (64, 36);
    let c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 60.0);
    p.tracks[0].clips.push(c);
    let whole = wav(&p, &d);
    for i in 1..400 {
        let t = i as f64 * 0.15;
        let c = p.tracks[0].clips.iter().find(|c| c.active_at(t)).unwrap().id;
        p.split_clip(c, t);
    }
    assert!(p.tracks[0].clips.len() > 380);
    let cut = wav(&p, &d);
    assert_eq!(whole.len(), cut.len());
    let off = whole.iter().zip(&cut).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(off < 0.03, "differs by {off}");
    // a video, with progress and nothing left behind
    let out = d.join("v.mp4");
    let job = ExportJob::new(out.clone());
    export_to(&p, &out, ExportKind::Mp4 { crf: 40 }, Some((0.0, 20.0)), 1.0, None, &job).unwrap();
    assert!((media::probe(&out, 1).unwrap().duration - 20.0).abs() < 0.1 && job.fraction() == 1.0);
    // playing it: no command longer than Windows takes
    let (parts, _) = audio_parts(&p, 0.0, 60.0);
    for q in &parts {
        let len: usize = q.graph.inputs.iter().map(|i| i.len() + 3).sum::<usize>() + q.graph.filter.len().min(24_000);
        assert!(q.graph.audible_clips <= MOST_INPUTS + 2 && len < 30_000, "{} clips, {len} characters", q.graph.audible_clips);
    }
    assert!((parts.iter().map(|q| q.secs).sum::<f64>() - 60.0).abs() < 1e-6);
    let left: Vec<_> = std::fs::read_dir(media::cache_dir()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).filter(|n| n.starts_with(&format!("work-{}-", std::process::id())) && n.ends_with("f32")).collect();
    assert!(left.is_empty(), "{left:?}");
    let _ = std::fs::remove_dir_all(&d);
}

/// A recording (screen sound and voice, a few milliseconds apart) slowed
/// down: the whole sound is in the video.
#[test]
fn slowed_recordings_keep_their_sound() {
    let d = dir("slow");
    let a = tone(&d, "a.wav", "0.3*sin(2*PI*330*t)", 6);
    let b = tone(&d, "b.wav", "0.3*sin(2*PI*440*t)", 6);
    let (mut p, id) = project(&a);
    let two = p.new_id();
    p.media.push(media::probe(&b, two).unwrap());
    (p.width, p.height) = (64, 36);
    for speed in [0.5, 0.75, 2.0] {
        let mut q = p.clone();
        for (m, at, src) in [(two, 0.024011 / speed, 0.0), (id, 0.0, 0.05604)] {
            let ti = q.add_track();
            let mut c = q.make_clip(ClipContent::Media { media_id: m }, at, 4.176 / speed);
            c.speed = speed;
            c.src_in = src;
            q.tracks[ti].clips.push(c);
        }
        for (kind, name) in [(ExportKind::Mp4 { crf: 40 }, "v.mp4"), (ExportKind::Mp3 { kbps: 128 }, "v.mp3")] {
            let out = d.join(name);
            export_to(&q, &out, kind, None, 1.0, None, &ExportJob::new(out.clone())).unwrap();
            let w = d.join("back.wav");
            assert!(media::ffmpeg().args(["-y", "-i"]).arg(&out).args(["-ac", "1", "-ar", "8000"]).arg(&w).status().unwrap().success());
            let secs = (std::fs::metadata(&w).unwrap().len() as f64 - 44.0) / 16000.0;
            assert!((secs - q.duration()).abs() < 0.2, "{name} at {speed}: {secs} s of sound in {} s", q.duration());
        }
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// Noise removal doesn't make the voice late, and a normalised export has
/// its last moment too.
#[test]
fn filters_keep_the_time() {
    let d = dir("filters");
    let f = tone(&d, "t.wav", "0.5*sin(2*PI*440*t)*(between(t,1,1.5)+gt(t,3.9))", 4);
    let (mut p, id) = project(&f);
    let mut c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 4.0);
    c.audio_fx.noise_reduction = true;
    p.tracks[0].clips.push(c);
    let w = wav(&p, &d);
    let rate = w.len() as f64 / 4.0;
    let on = w.iter().position(|v| v.abs() > 0.15).unwrap() as f64 / rate;
    assert!((on - 1.0).abs() < 0.008, "the tone begins at {on}");
    let out = d.join("loud.wav");
    export_to(&p, &out, ExportKind::Wav, None, 1.0, Some(-16.0), &ExportJob::new(out.clone())).unwrap();
    assert!((media::probe(&out, 1).unwrap().duration - 4.0).abs() < 0.002);
    let o = media::ffmpeg().arg("-i").arg(&out).args(["-ac", "1", "-f", "f32le", "-"]).output().unwrap();
    let end: Vec<f32> = o.stdout.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).rev().take(1000).collect();
    assert!(end.iter().any(|v| v.abs() > 0.1), "the end is missing");
    // several clips, a length that isn't round, and two tracks
    p.tracks[0].clips.clear();
    for (t, a, b) in [(0, 0.0, 3.1), (0, 3.1, 6.2), (0, 6.2, 9.0), (1, 5.0, 9.106)] {
        let mut c = p.make_clip(ClipContent::Media { media_id: id }, a, b - a);
        c.speed = 0.9;
        c.duration = b - a;
        p.tracks[t].clips.push(c);
    }
    for (kind, ext) in [(ExportKind::Wav, "wav"), (ExportKind::Mp3 { kbps: 192 }, "mp3"), (ExportKind::Mp4 { crf: 30 }, "mp4")] {
        for loud in [None, Some(-16.0)] {
            let out = d.join(format!("many.{ext}"));
            export_to(&p, &out, kind, None, 0.1, loud, &ExportJob::new(out.clone())).unwrap();
            let secs = media::probe(&out, 1).unwrap().duration;
            assert!((secs - 9.106).abs() < 0.05, "{ext} {loud:?}: {secs}");
        }
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// Levelling evens out the sound; the volume and the fades still count.
#[test]
fn levelling_leaves_fades_alone() {
    let d = dir("level");
    let f = tone(&d, "t.wav", "0.3*sin(2*PI*330*t)", 12);
    let (mut p, id) = project(&f);
    let mut c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 12.0);
    c.audio_fx.leveling = true;
    c.audio_fx.compressor = true;
    p.tracks[0].clips.push(c);
    let full = wav(&p, &d);
    p.tracks[0].clips[0].fade_out = 4.0;
    p.tracks[0].clips[0].volume = 0.25;
    let v = wav(&p, &d);
    let quiet = peak(&v, 6.0, 7.0) / peak(&full, 6.0, 7.0);
    assert!((quiet - 0.25).abs() < 0.03, "volume 25 % gives {quiet}");
    let half = peak(&v, 9.9, 10.1) / peak(&v, 6.0, 7.0);
    assert!((half - 0.5).abs() < 0.08, "halfway the fade: {half}");
    assert!(peak(&v, 11.8, 12.0) < 0.06 * peak(&full, 6.0, 7.0));
    let _ = std::fs::remove_dir_all(&d);
}

/// Sound that begins later than the picture in its file stays that much
/// later.
#[test]
fn late_sound_stays_late() {
    let d = dir("late");
    let t = tone(&d, "t.wav", "0.5*sin(2*PI*440*t)", 3);
    let v = d.join("v.mkv");
    assert!(media::ffmpeg().args(["-y", "-f", "lavfi", "-i", "color=black:s=64x36:d=4", "-itsoffset", "0.7", "-i"]).arg(&t).args(["-c:v", "libx264", "-c:a", "flac"]).arg(&v).status().unwrap().success());
    let (mut p, id) = project(&v);
    let c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 3.5);
    p.tracks[0].clips.push(c);
    let w = wav(&p, &d);
    let on = w.iter().position(|s| s.abs() > 0.1).unwrap() as f64 / 48000.0;
    assert!((on - 0.7).abs() < 0.03, "heard at {on}");
    let _ = std::fs::remove_dir_all(&d);
}

/// Colours come out as they are in CamTux, also at full HD, and the file
/// says which kind they are.
#[test]
fn exported_colours_are_right() {
    let d = dir("colour");
    for (c, name) in [([0u8, 255, 0], "green"), ([255, 0, 0], "red"), ([46, 204, 113], "accent")] {
        let mut p = Project { width: 1280, height: 720, fps: 10, background: [c[0], c[1], c[2], 255], ..Default::default() };
        let s = p.make_clip(ClipContent::Shape(ShapeAnn { w: 1.0, h: 1.0, ..ShapeAnn::new(ShapeKind::Rectangle) }), 0.0, 0.5);
        p.tracks[0].clips.push(s);
        for (kind, ext) in [(ExportKind::Mp4 { crf: 10 }, "mp4"), (ExportKind::WebM { crf: 10 }, "webm")] {
            let out = d.join(format!("{name}.{ext}"));
            export_to(&p, &out, kind, None, 1.0, None, &ExportJob::new(out.clone())).unwrap();
            let o = media::ffprobe().args(["-v", "error", "-select_streams", "v", "-show_entries", "stream=color_space,color_primaries,color_transfer", "-of", "csv=p=0"]).arg(&out).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), "bt709,bt709,bt709", "{ext}");
            // as an HD player shows it
            let o = media::ffmpeg().arg("-i").arg(&out).args(["-frames:v", "1", "-vf", "scale=in_color_matrix=bt709:in_range=tv,format=rgb24", "-f", "rawvideo", "-"]).output().unwrap();
            let i = (300 * 1280 + 300) * 3;
            let got = &o.stdout[i..i + 3];
            assert!(got.iter().zip(&c).all(|(a, b)| (*a as i32 - *b as i32).abs() <= 6), "{name}.{ext}: {got:?}, not {c:?}");
        }
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// A long GIF doesn't take all memory, has its colours, and leaves
/// nothing behind.
#[test]
fn gifs_are_made_in_two_goes() {
    let d = dir("gif");
    let mut p = Project { width: 320, height: 180, fps: 10, background: [200, 30, 90, 255], ..Default::default() };
    let s = p.make_clip(ClipContent::Text(TextAnn::default()), 0.0, 3.0);
    p.tracks[0].clips.push(s);
    // something white that comes later
    let mut w = p.make_clip(ClipContent::Shape(crate::model::ShapeAnn { fill: [255; 4], w: 60.0, h: 60.0, stroke_width: 0.0, ..crate::model::ShapeAnn::new(crate::model::ShapeKind::Rectangle) }), 1.5, 1.5);
    (w.xform.cx, w.xform.cy) = (40.0, 140.0);
    p.tracks[1].clips.push(w);
    let out = d.join("a.gif");
    export_to(&p, &out, ExportKind::Gif { fps: 10 }, None, 1.0, None, &ExportJob::new(out.clone())).unwrap();
    let m = media::probe(&out, 1).unwrap();
    assert!((m.duration - 3.0).abs() < 0.2, "{}", m.duration);
    let (_, _, px) = media::grab_frame(&out, 1.0, 320, 180).unwrap();
    assert!((px[0] as i32 - 200).abs() < 12 && (px[1] as i32 - 30).abs() < 12, "{:?}", &px[..4]);
    let (_, _, px) = media::grab_frame(&out, 2.0, 320, 180).unwrap();
    let white = &px[(140 * 320 + 40) * 4..][..3];
    assert!(white.iter().all(|v| *v > 248), "white is {white:?}");
    assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
    let _ = std::fs::remove_dir_all(&d);
}

/// The old file can't be replaced: said at once, or, if that turns out
/// later, the new one gets another name.
#[test]
fn a_busy_target_loses_nothing() {
    let d = dir("busy");
    let (tmp, out) = (d.join(".tmp.mp4"), d.join("film.mp4"));
    std::fs::write(&tmp, b"new").unwrap();
    // (a folder in its place can't be replaced on any system)
    std::fs::create_dir_all(out.join("x")).unwrap();
    assert_eq!(put_in_place(&tmp, &out).unwrap(), d.join("film (2).mp4"));
    std::fs::write(&tmp, b"newer").unwrap();
    assert_eq!(put_in_place(&tmp, &out).unwrap(), d.join("film (3).mp4"));
    assert_eq!(std::fs::read(d.join("film (2).mp4")).unwrap(), b"new");
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let f = d.join("open.mp4");
        std::fs::write(&f, b"old").unwrap();
        let _playing = std::fs::OpenOptions::new().read(true).share_mode(1).open(&f).unwrap();
        let mut p = Project::default();
        let s = p.make_clip(ClipContent::Text(TextAnn::default()), 0.0, 1.0);
        p.tracks[0].clips.push(s);
        let e = export_to(&p, &f, ExportKind::Mp4 { crf: 40 }, None, 0.2, None, &ExportJob::new(f.clone())).unwrap_err();
        assert!(e.contains("open in another program"), "{e}");
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// Cancelling stops at any moment, also while the file is finished.
#[test]
fn cancelling_is_quick() {
    let d = dir("cancel");
    let mut p = Project { width: 640, height: 360, fps: 30, ..Default::default() };
    let s = p.make_clip(ClipContent::Text(TextAnn::default()), 0.0, 600.0);
    p.tracks[0].clips.push(s);
    for wait in [50, 700] {
        let job = start_export(p.clone(), d.join("x.mp4"), ExportKind::Mp4 { crf: 20 }, None, 1.0, None, Engines::Software);
        std::thread::sleep(std::time::Duration::from_millis(wait));
        job.cancel.store(true, Ordering::Relaxed);
        let t0 = std::time::Instant::now();
        while job.result.lock().unwrap().is_none() {
            assert!(t0.elapsed().as_secs() < 5, "still going");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(job.result.lock().unwrap().as_ref().unwrap().is_err());
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0, "left something behind");
    }
    let _ = std::fs::remove_dir_all(&d);
}
