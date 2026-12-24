use super::*;
use eframe::App as _;

fn app() -> (App, egui::Context) {
    // never the real session and recovery folders
    let state = std::env::temp_dir().join(format!("camtux-app-test-{}", std::process::id()));
    crate::extras::STATE_OVERRIDE.with(|s| *s.borrow_mut() = Some(state));
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut a = App::new(&cc, vec![]);
    // whatever another run left behind isn't this test's business
    a.recover = None;
    a.recover_lock = None;
    // a 20 s project (a title), so playback has somewhere to go
    let c = a.project.make_clip(ClipContent::Text(TextAnn::default()), 0.0, 20.0);
    a.project.tracks[0].clips.push(c);
    (a, ctx)
}

/// M2 from re-review #12: with the window minimised eframe runs only
/// `logic`, and the click wait must use where playback really is.
#[test]
fn hidden_playback_follows_the_clock() {
    let _g = APP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (mut a, ctx) = app();
    let dir = std::env::temp_dir().join(format!("camtux-hidden-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ready = dir.join("w.mka");
    std::fs::write(&ready, "x").unwrap();
    // playing for 5 s, `ui` never ran (playhead still 0), and a window
    // from 4.5 s on that has become ready
    a.playing = Some((Instant::now() - std::time::Duration::from_secs(5), 0.0));
    a.playhead = 0.0;
    *a.audio.pending_clicks_mut() = vec![crate::export::PendingClick::new(ready.clone(), 4.5, 300.0)];
    let mut frame = eframe::Frame::_new_kittest();
    a.logic(&ctx, &mut frame);
    assert!((a.playhead - 5.0).abs() < 0.5, "playhead {}", a.playhead);
    // restarted from where playback is (not rewound to 0)
    let (_, t0) = a.playing.expect("still playing");
    assert!((t0 - 5.0).abs() < 0.5, "restarted from {t0}");
    assert!(a.audio.pending_clicks().is_empty());
    // a window playback went past while hidden is dropped, not restarted for
    a.playing = Some((Instant::now() - std::time::Duration::from_secs(12), 0.0));
    a.playhead = 0.0;
    *a.audio.pending_clicks_mut() = vec![crate::export::PendingClick::new(ready.clone(), 2.0, 6.0)];
    a.logic(&ctx, &mut frame);
    let (_, t0) = a.playing.expect("still playing");
    assert_eq!(t0, 0.0, "it restarted for a window already passed");
    assert!(a.audio.pending_clicks().is_empty());
    a.stop_playback();
    let _ = std::fs::remove_dir_all(&dir);
}

/// One frame of the whole window at `time`, with `events`.
fn frame(a: &mut App, ctx: &egui::Context, time: f64, mut events: Vec<egui::Event>, modifiers: egui::Modifiers) -> egui::FullOutput {
    if !events.is_empty() {
        events.insert(0, egui::Event::ModifiersChanged(modifiers));
    }
    let input = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1440.0, 900.0))), time: Some(time), events, ..Default::default() };
    let mut f = eframe::Frame::_new_kittest();
    let mut out = ctx.run_ui(input, |ui| {
        let c = ui.ctx().clone();
        a.logic(&c, &mut f);
        a.ui(ui, &mut f);
    });
    // (there is no graphics card here to hand them to)
    out.textures_delta.clear();
    out
}

/// Issue #3: Ctrl+wheel zooms the timeline (and only that), at the
/// pointer; the plain wheel scrolls it.
#[test]
fn ctrl_wheel_zooms_the_timeline() {
    let _g = APP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (mut a, ctx) = app();
    let at = egui::pos2(900.0, 780.0);
    let none = egui::Modifiers::NONE;
    for i in 0..3 {
        frame(&mut a, &ctx, i as f64 / 60.0, vec![egui::Event::PointerMoved(at)], none);
    }
    let wheel = |y: f32, m: egui::Modifiers| egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: egui::vec2(0.0, y), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: m };
    let (pps, scroll) = (a.pps, a.scroll_x);
    let ctrl = egui::Modifiers::CTRL | egui::Modifiers::COMMAND;
    let mut t = 0.1;
    for i in 0..40 {
        frame(&mut a, &ctx, t, if i < 3 { vec![wheel(1.0, ctrl)] } else { vec![] }, ctrl);
        t += 1.0 / 60.0;
    }
    assert!(a.pps > pps * 1.3, "Ctrl+wheel: {pps} -> {}", a.pps);
    assert!(a.scroll_x > scroll, "zooms at the pointer");
    let zoomed = a.pps;
    for i in 0..40 {
        frame(&mut a, &ctx, t, if i < 3 { vec![wheel(-1.0, ctrl)] } else { vec![] }, ctrl);
        t += 1.0 / 60.0;
    }
    assert!((a.pps / pps - 1.0).abs() < 0.02, "and back: {zoomed} -> {}", a.pps);
    let (pps, scroll) = (a.pps, a.scroll_x);
    for i in 0..40 {
        frame(&mut a, &ctx, t, if i < 3 { vec![wheel(-1.0, none)] } else { vec![] }, none);
        t += 1.0 / 60.0;
    }
    assert_eq!(a.pps, pps);
    assert!(a.scroll_x > scroll + 20.0, "the wheel scrolls: {scroll} -> {}", a.scroll_x);
}

/// A window nobody touches doesn't keep redrawing itself.
#[test]
fn an_idle_window_rests() {
    let _g = APP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (mut a, ctx) = app();
    let mut waits = vec![];
    let t0 = Instant::now();
    // until the startup lookups are done and the panels have settled
    for i in 0..400 {
        let o = frame(&mut a, &ctx, i as f64 / 60.0, vec![], egui::Modifiers::NONE);
        waits.push(o.viewport_output.values().map(|v| v.repaint_delay).min().unwrap_or_default());
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let busy = waits[300..].iter().filter(|w| w.as_millis() < 100).count();
    // (preview copies other tests are making show their progress here)
    assert!(busy < 10, "{busy} of the last 100 frames asked for another one at once ({:?})", t0.elapsed());
}

/// M3 from re-review #12: a recording started while a question is open
/// can't be lost by answering it.
#[test]
fn answering_a_question_never_drops_a_recording() {
    let _g = APP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let (mut a, ctx) = app();
    // a recording is still on its way into the project
    a.rec_imports.insert(PathBuf::from("/tmp/camtux-take/screen.mp4"));
    assert!(a.recording_busy());
    // "Don't save" on the quit question: doesn't quit past it
    a.do_pending(Pending::Quit, &ctx);
    assert!(!a.allow_close, "quit without the take");
    // the Recover question: not now either
    let before = a.project.clone();
    a.recover = Some(PathBuf::from("/tmp/camtux-no-such-autosave.camtux"));
    a.recover_now(&PathBuf::from("/tmp/camtux-no-such-autosave.camtux"));
    assert!(a.recover.is_some() && a.project == before && a.error.is_none());
    a.recover = None;
    a.rec_imports.clear();
    // and no recording starts while a question is open
    a.pending = Some(Pending::Quit);
    a.begin_recording();
    assert!(matches!(a.rec_state, RecState::Idle));
    assert!(a.status.contains("Answer the open question"), "{}", a.status);
    a.pending = None;
    // without a recording, Quit quits
    a.do_pending(Pending::Quit, &ctx);
    assert!(a.allow_close);
}
