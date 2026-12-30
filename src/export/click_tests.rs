use super::*;

/// Tests that make click windows fail, or forget failures (which is
/// process-wide), take turns.
static FAILURES: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn press_log(dir: &std::path::Path, name: &str, times: &[f32]) -> PathBuf {
    let mut samples = vec![crate::media::CursorSample(0.0, 0.0, 0.0, 0, 0)];
    for &t in times {
        samples.push(crate::media::CursorSample(t, 0.0, 0.0, 1, 0));
        samples.push(crate::media::CursorSample(t + 0.1, 0.0, 0.0, 0, 0));
    }
    let lp = dir.join(name);
    std::fs::write(&lp, serde_json::to_string(&crate::media::CursorLog { layer: false, samples, images: vec![] }).unwrap()).unwrap();
    lp
}

fn gray_video(path: &std::path::Path, secs: f64) -> bool {
    crate::proc::command("ffmpeg")
        .args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", &format!("color=c=gray:s=160x90:d={secs}"), "-pix_fmt", "yuv420p"])
        .arg(path)
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Export `p` as WAV on its own thread (export threads may block), with
/// a timeout so a hang fails the test; returns mono 48 kHz samples.
fn export_pcm(p: &Project, dir: &std::path::Path, name: &str) -> Vec<i16> {
    let out = dir.join(name);
    let (tx, rx) = std::sync::mpsc::channel();
    let (p2, o2, d2) = (p.clone(), out.clone(), dir.to_path_buf());
    std::thread::spawn(move || {
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = Some(d2));
        let job = ExportJob::new(o2.clone());
        let _ = tx.send(run_export(&p2, &o2, ExportKind::Wav, None, 1.0, None, &job).map_err(|e| e.to_string()));
    });
    rx.recv_timeout(std::time::Duration::from_secs(90)).expect("export hung").unwrap();
    let pcm = crate::proc::command("ffmpeg").args(["-loglevel", "error", "-i"]).arg(&out).args(["-f", "s16le", "-ac", "1", "-ar", "48000", "-"]).output().unwrap().stdout;
    pcm.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).collect()
}

fn loud(s: &[i16], t: f64, len: f64) -> u16 {
    let a = ((t * 48000.0) as usize).min(s.len());
    let b = (((t + len) * 48000.0) as usize).min(s.len());
    s[a..b].iter().map(|v| v.unsigned_abs()).max().unwrap_or(0)
}

fn with_cache(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("camtux-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    CACHE_OVERRIDE.with(|c| *c.borrow_mut() = Some(dir.clone()));
    dir
}

/// (Generous: under a parallel test run other tests' windows share the
/// two workers.)
fn wait_for(key: &std::path::Path) {
    for _ in 0..4800 {
        if !is_building(key) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    panic!("{} still building", key.display());
}

/// H2 from re-review #7: a recording with no other audio, split in two;
/// the first piece has no clicks, the second does. The export must finish.
#[test]
fn click_only_export_with_an_empty_first_piece_finishes() {
    let dir = with_cache("h2");
    let video = dir.join("screen.mp4");
    if !gray_video(&video, 4.0) {
        return;
    }
    let lp = press_log(&dir, "cursor.json", &[3.0]);
    let mut p = Project { width: 160, height: 90, ..Default::default() };
    let id = p.new_id();
    p.media.push(MediaItem { id, path: video, kind: MediaKind::Video, duration: 4.0, width: 160, height: 90, has_audio: false, cursor_log: Some(lp), cursor_layer: false });
    let mut c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 4.0);
    c.cursor.click_sound = true;
    let cid = c.id;
    p.tracks[0].clips.push(c);
    p.split_clip(cid, 2.0).unwrap();
    MAY_BLOCK.with(|b| b.set(true));
    let graph = audio_graph(&p, 0.0, 4.0, 0);
    MAY_BLOCK.with(|b| b.set(false));
    assert_eq!(graph.inputs.iter().filter(|a| a.to_string_lossy().ends_with(".mka")).count(), 1, "only the piece with a click gets an input");
    // it goes into the mix of one that was started in advance, too, and
    // sounds the same there
    let warm = crate::warm::which_sound(&graph).expect("the click keeps the sound from starting quickly");
    let sound = |inputs: &[std::ffi::OsString], filter: &str| {
        let o = media::ffmpeg().args(inputs).args(["-filter_complex", filter, "-map", "[aout]", "-f", "s16le", "-ar", "48000", "-ac", "2", "-"]).output().unwrap();
        o.stdout.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b) as i32).collect::<Vec<_>>()
    };
    let (a, b) = (sound(&[], &warm), sound(&graph.inputs, &graph.filter));
    assert!(a.len() == b.len() && a.iter().any(|s| s.abs() > 500) && a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 50), "{} and {} samples", a.len(), b.len());
    // an MP4 too (video + click-only audio)
    let out = dir.join("h2.mp4");
    let (tx, rx) = std::sync::mpsc::channel();
    let (p2, o2, d2) = (p.clone(), out.clone(), dir.clone());
    std::thread::spawn(move || {
        CACHE_OVERRIDE.with(|c| *c.borrow_mut() = Some(d2));
        let job = ExportJob::new(o2.clone());
        let _ = tx.send(run_export(&p2, &o2, ExportKind::Mp4 { crf: 30 }, None, 1.0, None, &job).map_err(|e| e.to_string()));
    });
    rx.recv_timeout(std::time::Duration::from_secs(90)).expect("export hung").unwrap();
    assert!((crate::media::probe(&out, 1).unwrap().duration - 4.0).abs() < 0.2);
    let s = export_pcm(&p, &dir, "h2.wav");
    assert!((s.len() as f64 / 48000.0 - 4.0).abs() < 0.1, "{} s", s.len() as f64 / 48000.0);
    assert!(loud(&s, 3.0, 0.02) > 2000, "no click at 3 s");
    assert!(loud(&s, 1.0, 0.5) < 50);
    CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A1 from re-review #9: two media of different lengths share one cursor
/// log (`screen.mp4` + `screen.mov`), the short one used first. The long
/// one's late clicks must still play and the export must not hang.
#[test]
fn media_sharing_a_cursor_log_get_all_their_clicks() {
    let dir = with_cache("a1");
    let (short, long) = (dir.join("screen.mp4"), dir.join("screen.mov"));
    if !gray_video(&short, 2.0) || !gray_video(&long, 20.0) {
        return;
    }
    let lp = press_log(&dir, "cursor.json", &[1.0, 10.0]);
    let mut p = Project { width: 160, height: 90, ..Default::default() };
    let (a, b) = (p.new_id(), p.new_id());
    p.media.push(MediaItem { id: a, path: short, kind: MediaKind::Video, duration: 2.0, width: 160, height: 90, has_audio: false, cursor_log: Some(lp.clone()), cursor_layer: false });
    p.media.push(MediaItem { id: b, path: long, kind: MediaKind::Video, duration: 20.0, width: 160, height: 90, has_audio: false, cursor_log: Some(lp), cursor_layer: false });
    // the short one first: its clicks get cached
    let mut c = p.make_clip(ClipContent::Media { media_id: a }, 0.0, 2.0);
    c.cursor.click_sound = true;
    p.tracks[0].clips.push(c);
    let s = export_pcm(&p, &dir, "short.wav");
    assert!(loud(&s, 1.0, 0.02) > 2000);
    // then the long one: source 9–19 s at 0 s and source 0–5 s at 10 s
    p.tracks[0].clips.clear();
    let mut c1 = p.make_clip(ClipContent::Media { media_id: b }, 0.0, 10.0);
    c1.src_in = 9.0;
    c1.cursor.click_sound = true;
    let mut c2 = p.make_clip(ClipContent::Media { media_id: b }, 10.0, 5.0);
    c2.cursor.click_sound = true;
    p.tracks[0].clips.push(c1);
    p.tracks[0].clips.push(c2);
    let s = export_pcm(&p, &dir, "long.wav");
    assert!((s.len() as f64 / 48000.0 - 15.0).abs() < 0.1);
    assert!(loud(&s, 1.0, 0.02) > 2000, "the press at 10 s (source) belongs at 1 s");
    assert!(loud(&s, 11.0, 0.02) > 2000, "the press at 1 s (source) belongs at 11 s");
    assert!(loud(&s, 4.0, 5.0) < 50 && loud(&s, 12.0, 2.5) < 50);
    CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Windows tile: a click across a window boundary, and a sped-up clip.
#[test]
fn clicks_across_windows_and_speeds() {
    let dir = with_cache("tile");
    let video = dir.join("screen.mp4");
    if !gray_video(&video, 2.0) {
        return;
    }
    let edge = CLICK_CHUNK as f32 - 0.01;
    let lp = press_log(&dir, "cursor.json", &[edge, CLICK_CHUNK as f32 + 4.0]);
    let mut p = Project { width: 160, height: 90, ..Default::default() };
    let id = p.new_id();
    // the media is claimed long (the windows don't care)
    p.media.push(MediaItem { id, path: video, kind: MediaKind::Video, duration: CLICK_CHUNK + 10.0, width: 160, height: 90, has_audio: false, cursor_log: Some(lp), cursor_layer: false });
    let mut c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 1.0);
    c.src_in = CLICK_CHUNK - 0.5;
    c.cursor.click_sound = true;
    p.tracks[0].clips.push(c);
    // source 304 s at 2× speed: from 1 s, source starts at 300 s → 3 s
    let mut f = p.make_clip(ClipContent::Media { media_id: id }, 1.0, 3.0);
    f.src_in = CLICK_CHUNK;
    f.speed = 2.0;
    f.cursor.click_sound = true;
    p.tracks[0].clips.push(f);
    let s = export_pcm(&p, &dir, "tile.wav");
    // the boundary click: its head in window 0, its tail in window 1
    let at = 0.49;
    assert!(loud(&s, at, 0.01) > 2000, "head of the boundary click");
    assert!(loud(&s, at + 0.012, 0.01) > 200, "tail of the boundary click");
    assert!(loud(&s, 2.99, 0.03) > 1000, "sped-up click at 3 s: {} / {:?}", loud(&s, 2.99, 0.03), s.iter().enumerate().max_by_key(|(_, v)| v.unsigned_abs()).map(|(i, v)| (i as f64 / 48000.0, *v)));
    assert!(loud(&s, 1.5, 1.2) < 50);
    CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Every input keeps its last samples and the mix is exactly as long as
/// the project, with the mixer and without (a lone input).
#[test]
fn late_clips_keep_their_end() {
    let dir = with_cache("late");
    let src = dir.join("tone.mp4");
    let ok = crate::proc::command("ffmpeg")
        .args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", "sine=f=440:d=10", "-c:a", "aac"])
        .arg(&src)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !ok {
        return;
    }
    let mut p = Project::default();
    let id = p.new_id();
    p.media.push(MediaItem { id, path: src, kind: MediaKind::Audio, duration: 10.0, width: 0, height: 0, has_audio: true, cursor_log: None, cursor_layer: false });
    // source 2–5 s at 1–4 s, and source 0–0.5 s at 0–0.5 s on another track
    let mut a = p.make_clip(ClipContent::Media { media_id: id }, 1.0, 3.0);
    a.src_in = 2.0;
    p.tracks[0].clips.push(a);
    let b = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 0.5);
    let ti = p.add_track();
    p.tracks[ti].clips.push(b);
    let s = export_pcm(&p, &dir, "late.wav");
    assert!((s.len() as f64 / 48000.0 - 4.0).abs() < 0.01, "{} s", s.len() as f64 / 48000.0);
    assert!(loud(&s, 3.9, 0.09) > 1500, "the end of the late clip is missing: {}", loud(&s, 3.9, 0.09));
    assert!(loud(&s, 0.493, 0.006) > 1500, "the short clip lost its last frame: {}", loud(&s, 0.493, 0.006));
    assert!(loud(&s, 0.6, 0.3) < 50);
    // the late clip alone (one input, no mixer)
    p.tracks.retain(|t| t.clips.iter().any(|c| c.start == 1.0));
    let s = export_pcm(&p, &dir, "alone.wav");
    assert!((s.len() as f64 / 48000.0 - 4.0).abs() < 0.01, "alone: {} s", s.len() as f64 / 48000.0);
    assert!(loud(&s, 3.9, 0.09) > 1500, "alone: the end is missing");
    CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// C1 from re-review #10: Play on a 4-hour recording with a click every
/// 30 s. The windows go through the shared workers (never more than
/// CLICK_WORKERS encoders), in the order playback reaches them, and a
/// later Play (a seek) jumps the queue.
#[test]
fn preview_builds_windows_in_order_on_shared_workers() {
    let dir = with_cache("queue");
    let times: Vec<f32> = (0..480).map(|i| 15.0 + i as f32 * 30.0).collect();
    let lp = press_log(&dir, "cursor.json", &times);
    let mut p = Project::default();
    let id = p.new_id();
    let hours = 4.0 * 3600.0;
    p.media.push(MediaItem { id, path: dir.join("screen.mp4"), kind: MediaKind::Video, duration: hours, width: 10, height: 10, has_audio: false, cursor_log: Some(lp.clone()), cursor_layer: false });
    let mut c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, hours);
    c.cursor.click_sound = true;
    p.tracks[0].clips.push(c);
    MAY_BLOCK.with(|b| b.set(false));
    // the press list first (read in the background)
    let _ = audio_graph(&p, 0.0, hours, 0);
    wait_for(&presses_key(&lp));
    let win = |k: usize| click_chunk_path(&lp, 1.0, k).unwrap();
    BUILDS_PEAK.store(0, Ordering::SeqCst);
    let t0 = std::time::Instant::now();
    let started = std::time::Instant::now();
    let mut g = audio_graph(&p, 0.0, hours, 0);
    assert!(started.elapsed().as_millis() < 200, "asking for 48 windows blocked the UI thread");
    assert_eq!(g.pending_clicks.len(), 48);
    // one ffmpeg per worker, not one per window
    std::thread::sleep(std::time::Duration::from_millis(300));
    // (counted by the workers: other tests' exports run encoders too)
    let running = BUILDS_RUNNING.load(Ordering::SeqCst);
    assert!((1..=CLICK_WORKERS).contains(&running), "{running} encoders at once");
    assert!(click_queue().0.lock().unwrap().jobs.len() >= 40, "the windows should wait in the queue");
    // the window playback starts in is ready first, quickly
    wait_for(&win(0));
    let first = t0.elapsed();
    assert!(win(0).exists(), "window 0 failed: {:?}", click_state(&win(0)));
    eprintln!("first window ready after {first:?}, all 48 to follow");
    // (seconds on its own; the bound is loose because a parallel test
    // run shares the two workers)
    assert!(first.as_secs_f64() < 20.0, "first window took {first:?}");
    assert!(!win(47).exists(), "the last window was built before the first was ready");
    // seek to 3 h and play: that window jumps ahead of 1–35
    let _ = audio_graph(&p, 36.0 * CLICK_CHUNK, hours, 0);
    wait_for(&win(36));
    let done_early = (1..20).filter(|&k| win(k).exists()).count();
    assert!(done_early < 19, "window 36 waited for windows 1–19 ({done_early} of them were done first)");
    // and everything gets built, never by more than CLICK_WORKERS at once
    for k in 0..48 {
        wait_for(&win(k));
        assert!(win(k).exists(), "window {k}: {:?}", click_state(&win(k)));
    }
    assert!(BUILDS_PEAK.load(Ordering::SeqCst) <= CLICK_WORKERS);
    eprintln!("all 48 windows after {:?}", t0.elapsed());
    // a graph now has every window and waits for nothing
    g = audio_graph(&p, 0.0, hours, 0);
    assert!(g.pending_clicks.is_empty());
    assert_eq!(g.inputs.iter().filter(|a| a.to_string_lossy().ends_with(".mka")).count(), 48);
    CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// C1: the preview restarts only for the window it's about to reach.
#[test]
fn preview_restarts_only_for_the_window_it_reaches() {
    use std::path::Path;
    let key = |k: usize| PathBuf::from(format!("/w{k}"));
    let pend = |k: usize| PendingClick::new(key(k), k as f64 * 300.0, (k + 1) as f64 * 300.0);
    let mut pending: Vec<PendingClick> = (0..4).map(pend).collect();
    // window 0 still building, the others ready: wait, preparing
    let ready_from = |n: usize| move |p: &Path| if (0..n).any(|k| p == key(k)) { ClickState::Building } else { ClickState::Ready };
    let w = click_wait(&mut pending, 1.0, ready_from(1), |_| false);
    assert_eq!(w, ClickWait { preparing: true, ..Default::default() });
    assert_eq!(pending.len(), 4);
    // window 0 ready: restart (the new graph takes everything ready)
    let w = click_wait(&mut pending, 2.0, |_: &Path| ClickState::Ready, |_| false);
    assert!(w.restart);
    // playing window 0 with window 1 ready but 5 minutes away: no restart
    let mut pending = vec![pend(1), pend(2)];
    let w = click_wait(&mut pending, 10.0, |_: &Path| ClickState::Ready, |_| false);
    assert_eq!(w, ClickWait::default());
    assert_eq!(pending.len(), 2);
    // …until playback is about to reach it
    let w = click_wait(&mut pending, 300.0 - CLICK_LEAD / 2.0, |_: &Path| ClickState::Ready, |_| false);
    assert!(w.restart);
    // a later window still building isn't "preparing" yet, and windows
    // playback has passed are dropped
    let mut pending = vec![pend(0), pend(2)];
    let w = click_wait(&mut pending, 301.0, |_: &Path| ClickState::Building, |_| false);
    assert_eq!(w, ClickWait { passed: vec![key(0)], ..Default::default() });
    assert_eq!(pending, vec![pend(2)]);
    // a failure is reported once (and kept: it's retried when due)
    let mut pending = vec![pend(0)];
    let failed = |_: &Path| ClickState::Failed("disk full".into());
    let w = click_wait(&mut pending, 0.0, failed, |_| false);
    assert_eq!(w.failed.as_deref(), Some("disk full"));
    assert_eq!(pending.len(), 1);
    let w = click_wait(&mut pending, 0.1, failed, |_| false);
    assert_eq!(w, ClickWait::default());
    let w = click_wait(&mut pending, 0.2, failed, |_| true);
    assert_eq!(w.retry, vec![(key(0), 0.0)]);
}

fn four_hours(dir: &std::path::Path) -> (Project, PathBuf) {
    let times: Vec<f32> = (0..480).map(|i| 15.0 + i as f32 * 30.0).collect();
    let lp = press_log(dir, "cursor.json", &times);
    let mut p = Project::default();
    let id = p.new_id();
    let hours = 4.0 * 3600.0;
    p.media.push(MediaItem { id, path: dir.join("screen.mp4"), kind: MediaKind::Video, duration: hours, width: 10, height: 10, has_audio: false, cursor_log: Some(lp.clone()), cursor_layer: false });
    let mut c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, hours);
    c.cursor.click_sound = true;
    p.tracks[0].clips.push(c);
    (p, lp)
}

/// Re-review #11: stopping playback drops the windows it queued; only
/// builds already running finish.
#[test]
fn stopping_playback_stops_prefetching() {
    let dir = with_cache("cancel");
    let (p, lp) = four_hours(&dir);
    MAY_BLOCK.with(|b| b.set(false));
    let _ = audio_graph(&p, 0.0, p.duration(), 0);
    wait_for(&presses_key(&lp));
    let win = |k: usize| click_chunk_path(&lp, 1.0, k).unwrap();
    let g = audio_graph(&p, 0.0, p.duration(), 0);
    assert_eq!(g.pending_clicks.len(), 48);
    std::thread::sleep(std::time::Duration::from_millis(200));
    // Stop (the preview cancels what its playback was waiting for)
    let mut preview = AudioPreview::default();
    *preview.pending_clicks_mut() = g.pending_clicks.clone();
    preview.stop();
    let mine = |q: &ClickQueue| q.jobs.iter().filter(|j| j.path.starts_with(&dir)).count();
    assert_eq!(mine(&click_queue().0.lock().unwrap()), 0, "queued windows survived Stop");
    let done_at_stop = (0..48).filter(|&k| win(k).exists() || is_building(&win(k))).count();
    assert!(done_at_stop <= 8, "{done_at_stop} windows were done or running 0.2 s in");
    // let the builds that were already running finish (slow under a
    // busy parallel test run), then give the queue time to misbehave
    for k in 0..48 {
        wait_for(&win(k));
    }
    std::thread::sleep(std::time::Duration::from_secs(2));
    let done = (0..48).filter(|&k| win(k).exists()).count();
    assert!(done <= done_at_stop, "{done} windows built after Stop (were {done_at_stop})");
    assert!((0..48).all(|k| !is_building(&win(k))));
    // the next Play asks again and gets them
    let g = audio_graph(&p, 0.0, 600.0, 0);
    for pc in &g.pending_clicks {
        wait_for(&pc.key);
    }
    assert!(win(0).exists() && win(1).exists());
    CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// M1 from re-review #12: speech recognition's mix neither queues click
/// windows nor jumps the preview's queue, and has no clicks in it.
#[test]
fn speech_mix_leaves_the_click_queue_alone() {
    let dir = with_cache("asr");
    let (p, lp) = four_hours(&dir);
    MAY_BLOCK.with(|b| b.set(false));
    let epoch = click_queue().0.lock().unwrap().epoch;
    let g = audio_graph_without_clicks(&p, 0.0, p.duration(), 0);
    assert!(g.pending_clicks.is_empty() && !g.inputs.iter().any(|a| a.to_string_lossy().ends_with(".mka")));
    let q = click_queue().0.lock().unwrap();
    assert!(q.epoch == epoch || q.jobs.iter().all(|j| !j.path.starts_with(&dir)), "the speech mix touched the queue");
    drop(q);
    assert!(!is_building(&presses_key(&lp)), "the speech mix read the press list");
    CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// L1 from re-review #12: a clip with clicks 20 s ahead gets its windows
/// queued as soon as its press list is read, not 0.6 s before it.
#[test]
fn a_later_clips_windows_are_prefetched() {
    let dir = with_cache("prefetch");
    let lp = press_log(&dir, "cursor.json", &[1.0]);
    let mut p = Project::default();
    let id = p.new_id();
    p.media.push(MediaItem { id, path: dir.join("screen.mp4"), kind: MediaKind::Video, duration: 5.0, width: 10, height: 10, has_audio: false, cursor_log: Some(lp.clone()), cursor_layer: false });
    let mut c = p.make_clip(ClipContent::Media { media_id: id }, 20.0, 5.0);
    c.cursor.click_sound = true;
    p.tracks[0].clips.push(c);
    MAY_BLOCK.with(|b| b.set(false));
    let mut pending = audio_graph(&p, 0.0, 25.0, 0).pending_clicks;
    assert_eq!(pending, vec![PendingClick::new(presses_key(&lp), 0.0, 25.0)]);
    wait_for(&presses_key(&lp));
    // playhead at 0.1 s: the restart is due now, not at 19.4 s
    let w = click_wait(&mut pending, 0.1, click_state, |_| false);
    assert!(w.restart);
    let g = audio_graph(&p, 0.1, 25.0, 0);
    let w0 = click_chunk_path(&lp, 1.0, 0).unwrap();
    assert!(g.pending_clicks.iter().any(|pc| pc.key == w0) || w0.exists(), "{:?}", g.pending_clicks);
    wait_for(&w0);
    assert!(w0.exists());
    CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// L2 / L3 from re-review #12: what a request says is used as is, and a
/// failed window is reported once and retried during playback.
#[test]
fn failed_windows_are_retried_during_playback() {
    let _g = FAILURES.lock().unwrap_or_else(|e| e.into_inner());
    let dir = with_cache("retry");
    MAY_BLOCK.with(|b| b.set(false));
    let lp = press_log(&dir, "cursor.json", &[1.0]);
    let presses = vec![1.0];
    // a cache "folder" that is a file: the build fails
    let blocked = dir.join("blocked");
    std::fs::write(&blocked, "x").unwrap();
    CACHE_OVERRIDE.with(|c| *c.borrow_mut() = Some(blocked.clone()));
    let key = click_chunk_path(&lp, 1.0, 0).unwrap();
    assert_eq!(request_click_chunk(&lp, 1.0, 0, &presses, 0.0), ChunkReq::Building(key.clone()));
    wait_for(&key);
    assert_eq!(request_click_chunk(&lp, 1.0, 0, &presses, 0.0), ChunkReq::Failed(key.clone()));
    let mut pending = vec![PendingClick::new(key.clone(), 0.0, 300.0)];
    let w = click_wait_now(&mut pending, 0.5);
    assert!(w.failed.is_some() && w.retry.is_empty(), "reported, not retried yet: {w:?}");
    let w = click_wait_now(&mut pending, 0.6);
    assert!(w.failed.is_none(), "reported twice");
    assert_eq!(pending.len(), 1, "a failed window playback still needs stays");
    // the cause goes away; a minute later (here: `due`) playback retries
    std::fs::remove_file(&blocked).unwrap();
    let w = click_wait(&mut pending, 0.7, click_state, |_| true);
    assert_eq!(w.retry.len(), 1);
    assert!(retry_click(&w.retry[0].0, w.retry[0].1));
    wait_for(&key);
    assert!(key.exists(), "{:?}", click_state(&key));
    let w = click_wait_now(&mut pending, 0.8);
    assert!(w.restart, "the retried window is picked up");
    // a ready window is reported ready by the request itself
    assert_eq!(request_click_chunk(&lp, 1.0, 0, &presses, 0.0), ChunkReq::Ready(key));
    CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn failed_or_empty_tracks_are_not_retried() {
    let _g = FAILURES.lock().unwrap_or_else(|e| e.into_inner());
    let dir = with_cache("noclick");
    MAY_BLOCK.with(|b| b.set(false));
    // a keyboard-only recording: no presses at all
    let lp = press_log(&dir, "cursor.json", &[]);
    let mut p = Project::default();
    let id = p.new_id();
    p.media.push(MediaItem { id, path: dir.join("screen.mp4"), kind: MediaKind::Video, duration: 6.0, width: 10, height: 10, has_audio: false, cursor_log: Some(lp.clone()), cursor_layer: false });
    let mut c = p.make_clip(ClipContent::Media { media_id: id }, 0.0, 6.0);
    c.cursor.click_sound = true;
    p.tracks[0].clips.push(c);
    // the first graph waits for the press list (read in the background)…
    let g = audio_graph(&p, 0.0, 6.0, 0);
    assert_eq!(g.pending_clicks, vec![PendingClick::new(presses_key(&lp), 0.0, 6.0)]);
    wait_for(&presses_key(&lp));
    assert_eq!(click_state(&presses_key(&lp)), ClickState::Ready);
    // …and then has nothing to wait for, ever
    for _ in 0..5 {
        assert!(audio_graph(&p, 0.0, 6.0, 0).pending_clicks.is_empty());
        assert!(!is_building(&click_chunk_path(&lp, 1.0, 0).unwrap()), "no build should start");
    }
    // a window that can't be written: the cache "folder" is a file
    let blocker = dir.join("blocked");
    std::fs::write(&blocker, "x").unwrap();
    CACHE_OVERRIDE.with(|c| *c.borrow_mut() = Some(blocker.clone()));
    let lp2 = press_log(&dir, "cursor2.json", &[1.0]);
    let presses = vec![1.0];
    let path2 = click_chunk_path(&lp2, 1.0, 0).unwrap();
    assert!(click_chunk(&lp2, 1.0, 0, &presses).is_none());
    wait_for(&path2);
    assert!(matches!(click_state(&path2), ClickState::Failed(_)), "{:?}", click_state(&path2));
    // not retried right away…
    assert!(click_chunk(&lp2, 1.0, 0, &presses).is_none());
    assert!(matches!(click_state(&path2), ClickState::Failed(_)));
    assert!(!is_building(&path2));
    // …but once the cause is gone and a project is opened, it works
    CACHE_OVERRIDE.with(|c| *c.borrow_mut() = Some(dir.join("ok")));
    let path3 = click_chunk_path(&lp2, 1.0, 0).unwrap();
    let _ = click_chunk(&lp2, 1.0, 0, &presses);
    wait_for(&path3);
    assert_eq!(click_state(&path3), ClickState::Ready);
    CACHE_OVERRIDE.with(|c| *c.borrow_mut() = Some(blocker.clone()));
    forget_click_failures();
    assert_eq!(click_state(&path2), ClickState::Unknown);
    CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn clicks_land_on_time() {
    let dir = with_cache("clicks");
    // a press at 1 s, at 3 s, and one an hour in
    let lp = press_log(&dir, "cursor.json", &[1.0, 3.0, 3600.0]);
    // the UI thread neither parses the log nor builds: both happen in
    // the background
    MAY_BLOCK.with(|b| b.set(false));
    let started = std::time::Instant::now();
    assert!(cursor_presses(&lp).is_none());
    assert!(started.elapsed().as_millis() < 100, "UI thread blocked");
    wait_for(&presses_key(&lp));
    let presses = cursor_presses(&lp).expect("read in the background");
    assert_eq!(*presses, vec![1.0, 3.0, 3600.0]);
    assert!(presses_in(&presses, 0.99, 1.001) && presses_in(&presses, 1.02, 2.0) && !presses_in(&presses, 1.03, 2.9));
    let started = std::time::Instant::now();
    assert!(click_chunk(&lp, 1.0, 0, &presses).is_none());
    assert!(started.elapsed().as_millis() < 100, "UI thread blocked");
    MAY_BLOCK.with(|b| b.set(true));
    let t = std::time::Instant::now();
    let w0 = click_chunk(&lp, 1.0, 0, &presses).expect("window 0");
    let built = t.elapsed();
    let size = std::fs::metadata(&w0).unwrap().len();
    assert!(size < 1 << 20, "five minutes of mostly silence should be tiny, got {size} bytes");
    assert!(built.as_secs() < 20, "too slow: {built:?}");
    let dur: f64 = String::from_utf8_lossy(&crate::proc::command("ffprobe").args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"]).arg(&w0).output().unwrap().stdout).trim().parse().unwrap();
    assert!((dur - CLICK_CHUNK).abs() < 0.05, "a window is always full length: {dur}");
    // only the windows with clicks exist
    assert!(click_chunk(&lp, 1.0, 1, &presses).is_none());
    assert_eq!(click_state(&click_chunk_path(&lp, 1.0, 1).unwrap()), ClickState::NoClicks);
    let w12 = click_chunk(&lp, 1.0, 12, &presses).expect("window 12 (the hour)");
    let pcm = |f: &std::path::Path, ss: f64| -> Vec<i16> {
        let out = crate::proc::command("ffmpeg")
            .args(["-loglevel", "error", "-ss", &format!("{ss}"), "-t", "4", "-i"])
            .arg(f)
            .args(["-f", "s16le", "-ac", "1", "-ar", "48000", "-"])
            .output()
            .unwrap()
            .stdout;
        out.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).collect()
    };
    let s = pcm(&w0, 0.0);
    assert!(loud(&s, 1.0, 0.01) > 3000, "no click at 1 s");
    assert!(loud(&s, 3.0, 0.01) > 3000, "no click at 3 s");
    assert!(loud(&s, 2.0, 0.5) < 50, "noise between clicks");
    // 3600 s is exactly where window 12 begins
    let s = pcm(&w12, 0.0);
    assert!(loud(&s, 0.0, 0.01) > 3000, "no click at 1 h");
    assert!(click_chunk(&lp, 1.0, 11, &presses).is_none(), "window 11 ends just before it");
    // same window, same file
    assert_eq!(click_chunk(&lp, 1.0, 0, &presses).unwrap(), w0);
    MAY_BLOCK.with(|b| b.set(false));
    wait_for(&w0);
    CACHE_OVERRIDE.with(|c| *c.borrow_mut() = None);
    let _ = std::fs::remove_dir_all(&dir);
}
