use super::*;

/// A recording: picture, microphone (20 ms later) and system sound.
fn recording() -> (Project, [Id; 3]) {
    let mut p = Project::default();
    let mut ids = [0; 3];
    let link = p.new_id();
    p.add_track();
    for (i, (kind, start)) in [(MediaKind::Video, 0.0), (MediaKind::Audio, 0.02), (MediaKind::Audio, 0.0)].into_iter().enumerate() {
        let id = p.new_id();
        p.media.push(MediaItem { id, path: format!("/r/{i}").into(), kind, duration: 20.0, width: 1920, height: 1080, has_audio: i > 0, cursor_log: None, cursor_layer: false });
        let mut c = p.make_clip(ClipContent::Media { media_id: id }, start, 20.0);
        c.link = link;
        ids[i] = c.id;
        p.tracks[i].clips.push(c);
    }
    (p, ids)
}

/// Where each source's moment `src` is on the timeline.
fn when(p: &Project, src: f64) -> Vec<Option<f64>> {
    p.tracks.iter().map(|t| t.clips.iter().find(|c| c.src_in <= src && src < c.src_in + c.src_len()).map(|c| c.start + (src - c.src_in) / c.speed)).collect()
}

fn together(p: &Project) {
    for s in [0.5, 4.0, 8.0, 12.0, 19.0] {
        let w = when(p, s);
        let v = w[0];
        for (i, a) in w.iter().enumerate() {
            match (v, a) {
                (Some(v), Some(a)) => assert!((a - v - if i == 1 { 0.02 } else { 0.0 }).abs() < 0.021, "second {s}: picture at {v}, track {i} at {a}"),
                (None, None) => {}
                _ => panic!("second {s} is gone from one track only: {w:?}"),
            }
        }
    }
}

#[test]
fn a_recording_is_cut_and_moved_as_one() {
    let (mut p, ids) = recording();
    // S twice around a mistake, Shift+Del
    let b = p.split_linked(ids[0], 6.0).unwrap();
    let c = p.split_linked(b, 10.0).unwrap();
    assert_eq!(p.linked(b).len(), 2);
    p.ripple_delete_linked(b);
    together(&p);
    assert!(when(&p, 8.0).iter().all(|w| w.is_none()));
    assert!((when(&p, 12.0)[0].unwrap() - 8.0).abs() < 1e-6);
    // the last part moves away with its sound
    assert!(p.move_linked(c, 9.0, 0));
    together(&p);
    // and not where only the picture has room
    let mut block = p.make_clip(ClipContent::Text(TextAnn::default()), 30.0, 5.0);
    block.id = p.new_id();
    p.tracks[2].clips.push(block);
    let before = p.clone();
    assert!(!p.move_linked(c, 28.0, 0));
    assert!(p == before);
    // on its own after unlinking
    p.unlink(c);
    assert!(p.move_linked(c, 28.0, 0));
    // a clip without a recording ripples its own track only
    let (mut p, ids) = recording();
    p.unlink(ids[0]);
    let b = p.split_linked(ids[0], 6.0).unwrap();
    p.ripple_delete_linked(b);
    assert_eq!(p.tracks[1].clips.len(), 1);
}

/// Trying other canvas sizes and coming back changes nothing.
#[test]
fn canvas_sizes_leave_no_trace() {
    let (mut p, ids) = recording();
    let mut t = p.make_clip(ClipContent::Text(TextAnn { caption: true, wrap: caption_wrap(1920, 1.0, 12.0), padding: 12.0, ..Default::default() }), 1.0, 2.0);
    t.xform.cy = 950.0;
    t.id = p.new_id();
    p.tracks[1].clips.clear();
    p.tracks[1].clips.push(t);
    let z = p.new_id();
    p.zooms.push(ZoomKey { id: z, time: 1.0, ramp: 1.0, scale: 2.0, cx: 100.0, cy: 1000.0, auto: false });
    let start = p.clone();
    for way in [vec![(1080, 1920)], vec![(1080, 1080), (1080, 1920)], vec![(3840, 1080), (3840, 2160)], vec![(1000, 1080), (640, 360), (2560, 1080)]] {
        let mut q = start.clone();
        for (w, h) in way.iter().copied().chain([(1920, 1080)]) {
            q.resize_canvas(w, h);
        }
        for (a, b) in q.tracks.iter().flat_map(|t| &t.clips).zip(start.tracks.iter().flat_map(|t| &t.clips)) {
            assert!((a.xform.cx - b.xform.cx).abs() < 0.1 && (a.xform.cy - b.xform.cy).abs() < 0.1 && (a.xform.scale - b.xform.scale).abs() < 1e-3, "{way:?}: {:?} {:?}", a.xform, b.xform);
        }
        assert!((q.zooms[0].cx - 100.0).abs() < 0.1 && (q.zooms[0].cy - 1000.0).abs() < 0.1);
    }
    // typing 3840, then 2160 is the same as choosing 4K
    let (mut a, mut b) = (start.clone(), start.clone());
    a.resize_canvas(3840, 1080);
    a.resize_canvas(3840, 2160);
    b.resize_canvas(3840, 2160);
    let s = |p: &Project| p.clip(ids[0]).unwrap().xform.scale;
    assert!((s(&a) - 2.0).abs() < 1e-3 && (s(&a) - s(&b)).abs() < 1e-3);
    // a caption fits the tall canvas
    a.resize_canvas(1080, 1920);
    let c = a.tracks[1].clips.iter().find(|c| matches!(&c.content, ClipContent::Text(_))).unwrap();
    let ClipContent::Text(t) = &c.content else { panic!() };
    assert!((t.wrap + 2.0 * t.padding) * c.xform.scale <= 1080.0 * 0.91);
}

/// Making room right after a clip began moves all of it.
#[test]
fn a_gap_next_to_an_edge_keeps_everything_together() {
    let (mut p, _) = recording();
    p.insert_gap(0.03, 3.0);
    let w = when(&p, 5.0);
    assert!((w[0].unwrap() - 8.0).abs() < 0.04 && (w[1].unwrap() - w[0].unwrap() - 0.02).abs() < 0.021 && (w[2].unwrap() - 8.0).abs() < 0.04, "{w:?}");
}

#[test]
fn a_split_title_goes_on_typing() {
    let mut p = Project::default();
    let c = p.make_clip(ClipContent::Text(TextAnn { typewriter: 4.0, ..Default::default() }), 0.0, 8.0);
    let id = c.id;
    p.tracks[0].clips.push(c);
    let r = p.split_clip(id, 1.5).unwrap();
    let r2 = p.split_clip(r, 2.5).unwrap();
    let typed = |p: &Project, id: Id| if let ClipContent::Text(t) = &p.clip(id).unwrap().content { t.typed } else { -1.0 };
    assert_eq!((typed(&p, id), typed(&p, r), typed(&p, r2)), (0.0, 1.5, 2.5));
}

/// Two arrows that overlap: no standstill, no jump, and both arrive.
#[test]
fn overlapping_arrows_flow_into_each_other() {
    use crate::motion::*;
    let a = |id, start, to| Anim { id, kind: AnimKind::Custom, start, duration: 1.0, ease: Ease::Linear, to, phase: 0.0, norm: 0.0, from: None };
    let big = AnimState { scale: 2.0, ..Default::default() };
    let v = vec![a(1, 1.0, big), a(2, 1.5, AnimState { dx: 100.0, ..big })];
    let mut last = anim_state(&v, 1.5);
    for i in 1..=120 {
        let s = anim_state(&v, 1.5 + i as f64 / 100.0);
        assert!((s.dx - last.dx).abs() < 3.0 && (s.scale - last.scale).abs() < 0.05, "a jump at {}: {last:?} {s:?}", 1.5 + i as f64 / 100.0);
        last = s;
    }
    assert!(anim_state(&v, 1.75).dx > 10.0, "stands still");
    assert!((last.dx - 100.0).abs() < 0.1 && (last.scale - 2.0).abs() < 1e-3);
}

#[test]
fn projects_of_newer_versions_say_so() {
    let f = std::env::temp_dir().join(format!("camtux-newer-{}.camtux", std::process::id()));
    std::fs::write(&f, r#"{"version": 99, "app": "2.0.0", "tracks": "something new"}"#).unwrap();
    let e = Project::load(&f).unwrap_err().to_string();
    assert!(e.contains("newer version of CamTux (2.0.0)"), "{e}");
    std::fs::write(&f, r#"{"version": 1, "width": 19"#).unwrap();
    assert!(Project::load(&f).unwrap_err().to_string().contains("damaged"));
    let _ = std::fs::remove_file(&f);
}
