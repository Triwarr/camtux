use super::*;
use std::collections::{HashMap, HashSet};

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

/// Moving several pieces of a recording: each zoom moves once.
#[test]
fn zooms_move_once_with_several_clips() {
    for by in [10.0, -5.0] {
        let (mut p, ids) = recording();
        p.media[0].cursor_log = Some("/r/log".into());
        p.move_linked(ids[0], 5.0, 0);
        for t in [8.0, 15.0, 22.0] {
            let id = p.new_id();
            p.zooms.push(ZoomKey { id, time: t, ramp: 0.5, scale: 2.0, cx: 0.0, cy: 0.0, auto: true });
        }
        let right = p.split_linked(ids[0], 15.0).unwrap();
        let all = p.company(&[ids[0], right], true);
        assert_eq!(all.len(), 6);
        assert!(p.move_several(&all, by, 0));
        assert_eq!(p.zooms.iter().map(|z| z.time).collect::<Vec<_>>(), [8.0 + by, 15.0 + by, 22.0 + by]);
        together(&p);
    }
}

fn texts(p: &mut Project, at: &[(usize, f64, f64)]) -> Vec<Id> {
    at.iter()
        .map(|(ti, start, dur)| {
            let c = p.make_clip(ClipContent::Text(Default::default()), *start, *dur);
            let id = c.id;
            p.tracks[*ti].clips.push(c);
            p.tracks[*ti].sort();
            id
        })
        .collect()
}

/// A group after saving and opening isn't mixed up with a new one.
#[test]
fn a_new_group_is_a_new_one_after_opening() {
    let mut p = Project::default();
    let ids = texts(&mut p, &[(0, 0.0, 1.0), (0, 2.0, 1.0), (0, 4.0, 1.0), (0, 6.0, 1.0)]);
    p.group(&ids[..2]);
    let mut q = Project::parse(&p.text().unwrap()).unwrap().0;
    q.group(&ids[2..]);
    assert_eq!((q.grouped(ids[0]), q.grouped(ids[2])), (vec![ids[1]], vec![ids[3]]));
    // one that is alone isn't in a group
    q.remove_clip(ids[1]);
    q.tidy_groups();
    assert!(q.clip(ids[0]).unwrap().group == 0 && q.clip(ids[2]).unwrap().group != 0);
}

/// Cutting something out of a group: what is before and after are two.
#[test]
fn a_cut_group_is_two() {
    let mut p = Project::default();
    let ids = texts(&mut p, &[(0, 0.0, 10.0), (1, 0.0, 10.0), (1, 12.0, 1.0)]);
    p.group(&ids);
    p.cut_range(4.0, 6.0, true);
    p.tidy_groups();
    let after: Vec<Id> = p.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.start >= 4.0).map(|c| c.id).collect();
    assert_eq!((p.grouped(ids[0]), p.grouped(after[0]).len(), after.len()), (vec![ids[1]], 2, 3));
}

/// Picture and its longer sound, both deleted with the gap: nothing of them
/// is left, and what comes after stays in step.
#[test]
fn deleting_several_leaves_no_pieces() {
    let (mut p, [v, a, s]) = recording();
    p.clip_mut(v).unwrap().start = 2.0;
    p.clip_mut(v).unwrap().duration = 6.0;
    let next = texts(&mut p, &[(0, 25.0, 2.0), (1, 25.0, 2.0), (2, 25.0, 2.0)]);
    p.ripple_delete_several(&[v, a, s]);
    let at: Vec<f64> = next.iter().map(|id| p.clip(*id).unwrap().start).collect();
    assert_eq!(p.tracks.iter().map(|t| t.clips.len()).sum::<usize>(), 3);
    assert!(at.iter().all(|t| (t - at[0]).abs() < 1e-6 && (*t - 4.98).abs() < 0.01), "{at:?}");
    // only the picture's middle piece: its sound loses that piece too
    let (mut p, ids) = recording();
    let r = p.split_linked(ids[0], 5.0).unwrap();
    p.split_linked(r, 10.0).unwrap();
    let extra = texts(&mut p, &[(0, 30.0, 1.0)]);
    p.ripple_delete_several(&[r, extra[0]]);
    together_after(&p);
    // clips that have nothing to do with each other: each on its track
    let mut p = Project::default();
    let ids = texts(&mut p, &[(0, 0.0, 1.0), (0, 1.0, 2.0), (0, 3.0, 1.0), (1, 0.0, 5.0), (1, 5.0, 1.0)]);
    p.ripple_delete_several(&[ids[0], ids[1], ids[3]]);
    assert_eq!((p.clip(ids[2]).unwrap().start, p.clip(ids[4]).unwrap().start), (0.0, 0.0));
}

fn together_after(p: &Project) {
    for s in [2.0, 7.0, 12.0] {
        let w = when(p, s);
        assert!(w.iter().all(|x| x.is_some() == w[0].is_some()), "second {s}: {w:?}");
        if let Some(v) = w[0] {
            assert!(w.iter().flatten().all(|x| (x - v).abs() < 0.03), "second {s}: {w:?}");
        }
    }
}

/// Random editing with several clips: never two on top of each other, no
/// number twice, nothing before the start, and saving gives the same back.
#[test]
fn random_edits_keep_a_project_whole() {
    let mut seed = 12345u64;
    let mut dice = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    for _ in 0..60 {
        let (mut p, _) = recording();
        p.add_track();
        texts(&mut p, &[(3, 1.0, 3.0), (3, 6.0, 2.0), (3, 9.0, 4.0), (0, 22.0, 3.0), (1, 24.0, 2.0)]);
        for (id, time, scale) in [(9001, 3.0, 2.0), (9002, 8.0, 1.0), (9003, 14.0, 1.5)] {
            p.zooms.push(ZoomKey { id, time, ramp: 0.6, scale, cx: 500.0, cy: 400.0, auto: false });
        }
        // (and a photo that a title is about)
        p.media.push(MediaItem { id: 9010, path: "/r/photo.jpg".into(), kind: MediaKind::Image, duration: 5.0, width: 1920, height: 1080, has_audio: false, cursor_log: None, cursor_layer: false });
        let photo = p.make_clip(ClipContent::Media { media_id: 9010 }, 26.0, 5.0);
        p.tracks[0].clips.push(photo);
        texts(&mut p, &[(3, 27.0, 2.0)]);
        p.markers.push(Marker { id: 9004, time: 11.0, name: "m".into() });
        for _ in 0..40 {
            let all: Vec<Id> = p.tracks.iter().flat_map(|t| &t.clips).map(|c| c.id).collect();
            if all.is_empty() {
                break;
            }
            let some: Vec<Id> = (0..1 + dice(4)).map(|_| all[dice(all.len())]).collect();
            let what = dice(13);
            let before = p.clone();
            let mut along = false;
            let t = dice(300) as f64 / 10.0;
            match what {
                0 => p.group(&some),
                1 => p.ungroup(&some),
                2 | 3 => {
                    let ids = p.company(&some, true);
                    if !p.move_several(&ids, t - 15.0, dice(3) as isize - 1) {
                        assert_eq!(p, before);
                    }
                }
                4 => {
                    p.split_linked(some[0], t);
                }
                5 => p.cut_range(t, t + 1.5, true),
                6 if dice(3) == 0 => {
                    let media = some.iter().any(|i| before.clip(*i).is_some_and(|c| c.media_id().is_some()));
                    along = p.ripple_delete_several(&some) == Closed::All && media;
                }
                7 => {
                    let ti = dice(p.tracks.len());
                    if let Some(g) = p.gap_at(ti, t) {
                        let media = p.tracks[ti].clips.iter().any(|c| c.media_id().is_some());
                        along = p.close_gap(ti, g) == Some(true) && media;
                    }
                }
                8 => {
                    let ti = dice(p.tracks.len());
                    if let Some((_, q, a)) = p.fit_between(some[0], ti, t) {
                        along = a && p.clip(some[0]).is_some_and(|c| c.media_id().is_some());
                        p = q;
                    }
                }
                9 => {
                    let from = p.clip(some[0]).unwrap().start;
                    let after: Vec<Id> = p.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.start >= from).map(|c| c.id).collect();
                    let ids = p.company(&after, true);
                    p.push(&ids, from, dice(5) as f64);
                }
                10 => {
                    // only the picture (or the sound) begins later
                    let c = p.clip_mut(some[0]).unwrap();
                    if c.duration > 4.0 {
                        c.start += 1.5;
                        c.src_in += 1.5 * c.speed;
                        c.duration -= 1.5;
                    }
                }
                _ => {
                    p.move_linked(some[0], t, 0);
                }
            }
            // titles are at the same moment of their video, when that is there
            let cards = before.cards();
            if along {
                for c in before.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.media_id().is_none() && !some.contains(&c.id) && !cards.contains(&c.id)) {
                    let Some(m) = before.main_at(c.start) else { continue };
                    let (Some(now), Some(n)) = (p.clip(c.id), p.clip(m.id)) else { continue };
                    let want = n.start + (m.src_at(c.start) - n.src_in) / n.speed;
                    assert!((now.start - want).abs() < 1e-3 || want > n.end() - 1e-3 || want < n.start - 1e-3, "step {what}: a title is at {}, its moment at {want}", now.start);
                }
            }
            // so are zooms and markers; and title cards stay on their track
            if along {
                for (id, t) in before.zooms.iter().map(|z| (z.id, z.time)).chain(before.markers.iter().map(|m| (m.id, m.time))) {
                    let Some(m) = before.main_at(t) else { continue };
                    let now = p.zooms.iter().map(|z| (z.id, z.time)).chain(p.markers.iter().map(|m| (m.id, m.time))).find(|x| x.0 == id).map(|x| x.1);
                    let Some(n) = p.clip(m.id) else { continue };
                    let want = n.start + (m.src_at(t) - n.src_in) / n.speed;
                    assert!(now.is_some_and(|x| (x - want).abs() < 1e-3) || want > n.end() - 1e-3 || want < n.start - 1e-3, "step {what}: a mark is at {now:?}, its moment at {want}");
                }
                for c in cards.iter().filter(|c| !some.contains(c)) {
                    let track = |p: &Project| p.find_clip(*c).map(|x| x.0);
                    assert!(track(&p).is_none() || track(&p) == track(&before), "step {what}: a title card changed tracks");
                }
            }
            p.tidy_groups();
            // what was recorded together is still in step
            let zero = |c: &Clip| c.start - c.src_in / c.speed;
            for (link, x, y) in pairs(&p) {
                let (Some(a), Some(b)) = (before.clip(x), before.clip(y)) else { continue };
                if a.link == b.link && a.link != 0 {
                    let (was, is) = (zero(a) - zero(b), zero(p.clip(x).unwrap()) - zero(p.clip(y).unwrap()));
                    assert!((was - is).abs() < 1e-3, "step {what}: link {link} was {was} apart, is {is}");
                }
            }
            let mut seen = HashSet::new();
            for tr in &p.tracks {
                for c in &tr.clips {
                    assert!(seen.insert(c.id) && c.start >= 0.0 && c.duration > 0.0, "step {what}: {c:?}");
                }
                for w in tr.clips.windows(2) {
                    assert!(w[0].end() <= w[1].start + 1e-5, "step {what}: {} ends after {}", w[0].end(), w[1].start);
                }
            }
            let back = Project::parse(&p.text().unwrap()).unwrap().0;
            assert_eq!(back.tracks.iter().map(|t| t.clips.len()).collect::<Vec<_>>(), p.tracks.iter().map(|t| t.clips.len()).collect::<Vec<_>>());
            let g = |p: &Project| p.tracks.iter().flat_map(|t| &t.clips).map(|c| (c.id, c.group, c.link)).collect::<Vec<_>>();
            assert_eq!(g(&back), g(&p));
        }
    }
}

/// Recordings the way CamTux makes them: four files that began at different
/// moments (the countdown is cut off), sound cards with clocks of their own,
/// one after the other on the same tracks. Whatever is cut, deleted, moved or
/// pushed: what belongs together keeps the distance it was recorded with, and
/// deleting takes nothing from what has nothing to do with it.
#[test]
fn recordings_stay_in_step_whatever_is_cut() {
    let mut seed = 99u64;
    let mut dice = move |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n as u64) as usize
    };
    let zero = |c: &Clip| c.start - c.src_in / c.speed;
    for round in 0..150 {
        let mut p = Project::default();
        while p.tracks.len() < 5 {
            p.add_track();
        }
        let mut at = 0.0;
        for n in 0..3u64 {
            let link = p.new_id();
            let mut end = at;
            for (i, kind) in [MediaKind::Video, MediaKind::Video, MediaKind::Audio, MediaKind::Audio].into_iter().enumerate() {
                let id = 9100 + n * 10 + i as u64;
                let dur = 10.0 + dice(30) as f64 / 10.0;
                p.media.push(MediaItem { id, path: format!("/r/{n}/{i}").into(), kind, duration: dur + 2.0, width: 1920, height: 1080, has_audio: kind == MediaKind::Audio, cursor_log: None, cursor_layer: false });
                // (a camera that woke up later begins later)
                let late = if i == 1 { dice(8) as f64 / 10.0 } else { 0.0 };
                let mut c = p.make_clip(ClipContent::Media { media_id: id }, at + late, dur - late);
                c.src_in = if late > 0.0 { 0.0 } else { dice(1900) as f64 / 1000.0 };
                c.speed = if kind == MediaKind::Audio { 1.0 + dice(5) as f64 * 1e-4 } else { 1.0 };
                c.link = link;
                end = f64::max(end, c.end());
                p.tracks[i].clips.push(c);
            }
            at = end + dice(3) as f64;
        }
        texts(&mut p, &[(4, 1.0, 3.0), (4, 12.0, 5.0), (4, 24.0, 4.0)]);
        // how far apart the files of a recording began
        let began: HashMap<Id, f64> = p.tracks.iter().flat_map(|t| &t.clips).filter_map(|c| Some((c.media_id()?, zero(c)))).collect();
        if round % 5 == 4 {
            p.tracks[dice(4)].locked = true;
        }
        for _ in 0..30 {
            let all: Vec<Id> = p.tracks.iter().flat_map(|t| &t.clips).map(|c| c.id).collect();
            if all.is_empty() {
                break;
            }
            let one = all[dice(all.len())];
            let (t, before) = (dice(450) as f64 / 10.0 + dice(100) as f64 / 1000.0, p.clone());
            let what = dice(9);
            match what {
                // (the app doesn't split what is locked)
                0..=2 if p.is_locked(one) => {}
                0..=2 => {
                    p.split_linked(one, t);
                }
                // (a locked track stays where it is then, and CamTux says so)
                3 if p.tracks.iter().all(|t| !t.locked) => p.cut_range(t, t + 0.3 + dice(30) as f64 / 10.0, true),
                3 | 4 => p.cut_range(t, t + 1.0, false),
                5 | 6 => {
                    let gone = if what == 5 { vec![one] } else { p.company(&[one, all[dice(all.len())]], true) };
                    let gone: Vec<Id> = gone.into_iter().filter(|i| !p.is_locked(*i)).collect();
                    p.ripple_delete_several(&gone);
                    let links: HashSet<Id> = gone.iter().filter_map(|i| before.clip(*i)).map(|c| c.link).filter(|l| *l != 0).collect();
                    for c in before.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.media_id().is_some() && !gone.contains(&c.id) && !links.contains(&c.link)) {
                        let n = p.clip(c.id).map(|n| (n.src_in, n.duration));
                        assert!(n.is_some_and(|n| (n.0 - c.src_in).abs() < 1e-6 && (n.1 - c.duration).abs() < 1e-6), "round {round}: deleting {gone:?} changed {}: {n:?}", c.id);
                    }
                }
                7 => {
                    let ti = dice(5);
                    if let Some(g) = p.gap_at(ti, t) {
                        p.close_gap(ti, g);
                    }
                }
                _ => {
                    let ids = p.company(&[one], true);
                    p.move_several(&ids, t - 20.0, 0);
                }
            }
            p.tidy_groups();
            for (link, x, y) in pairs(&p) {
                let (a, b) = (p.clip(x).unwrap(), p.clip(y).unwrap());
                let (Some(ma), Some(mb)) = (a.media_id(), b.media_id()) else { continue };
                let (was, is) = (began[&ma] - began[&mb], zero(a) - zero(b));
                assert!((was - is).abs() < 2e-3, "round {round}, step {what}: in link {link} {ma} and {mb} are {is} apart, recorded {was}");
            }
            for (i, tr) in p.tracks.iter().enumerate() {
                assert!(!tr.locked || tr.clips.iter().map(|c| (c.id, c.start, c.src_in, c.duration)).eq(before.tracks[i].clips.iter().map(|c| (c.id, c.start, c.src_in, c.duration))), "round {round}, step {what}: a locked track changed");
                assert!(tr.clips.windows(2).all(|w| w[0].end() <= w[1].start + 1e-5) && tr.clips.iter().all(|c| c.start >= -1e-9), "round {round}, step {what}");
            }
        }
    }
}

/// Freezing the picture in the middle: what is before and after are two, and
/// sound that is locked keeps its picture where it is.
#[test]
fn a_pause_in_a_recording_makes_two() {
    let (mut p, [v, a, s]) = recording();
    p.split_clip(v, 5.0).unwrap();
    p.insert_gap(5.0, 3.0);
    assert_eq!(p.tracks.iter().map(|t| t.clips.len()).collect::<Vec<_>>(), [2, 2, 2]);
    let after: Vec<&Clip> = p.tracks.iter().map(|t| &t.clips[1]).collect();
    assert!(after.iter().all(|c| c.link == after[0].link && c.link != 0 && (c.start - 8.0).abs() < 0.03));
    assert!([v, a, s].iter().all(|i| p.clip(*i).unwrap().link != after[0].link) && p.linked(v).len() == 2);
    // a group on both sides, of which nothing is cut, stays one
    let mut q = Project::default();
    let ids = texts(&mut q, &[(0, 0.0, 2.0), (0, 10.0, 2.0)]);
    q.group(&ids);
    q.insert_gap(5.0, 3.0);
    assert_eq!(q.grouped(ids[0]), [ids[1]]);
    // a piece of the picture goes, but its sound is locked
    let (mut p, [v, a, _]) = recording();
    let mid = p.split_linked(v, 5.0).unwrap();
    p.split_linked(mid, 8.0).unwrap();
    p.tracks[1].locked = true;
    let before = p.clone();
    assert_eq!(p.ripple_delete_several(&[mid]), Closed::GapStays);
    assert!(p.clip(mid).is_none() && p.tracks[1] == before.tracks[1] && p.clip(a).is_some());
    assert!(p.tracks[0].clips.iter().all(|c| before.clip(c.id).unwrap().start == c.start), "the picture stays with its sound");
}

/// A later recording can't move up when its sound is on a locked track, also
/// when that track has nothing to do with what is deleted.
#[test]
fn a_locked_track_holds_its_picture() {
    let (mut p, [v, a, _]) = recording();
    // a clip before it, on the picture's track only
    let (ti, _) = p.find_clip(v).unwrap();
    for t in &mut p.tracks {
        for c in &mut t.clips {
            c.start += 3.0;
        }
    }
    let intro = texts(&mut p, &[(ti, 0.0, 3.0)])[0];
    let at = p.find_clip(a).unwrap().0;
    p.tracks[at].locked = true;
    let was = p.clone();
    assert_eq!(p.ripple_delete_several(&[intro]), Closed::GapStays);
    assert!(p.tracks[at] == was.tracks[at] && p.clip(v).unwrap().start == was.clip(v).unwrap().start);
}

/// Every two clips that belong together.
fn pairs(p: &Project) -> Vec<(Id, Id, Id)> {
    let all: Vec<&Clip> = p.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.link != 0).collect();
    all.iter().enumerate().flat_map(|(i, a)| all[i + 1..].iter().filter(|b| b.link == a.link).map(|b| (a.link, a.id, b.id)).collect::<Vec<_>>()).collect()
}

/// The cases of the second code review: nothing gets out of step.
#[test]
fn what_comes_after_stays_in_step() {
    let base = || {
        let mut p = Project::default();
        while p.tracks.len() < 4 {
            p.add_track();
        }
        for (id, kind) in [(1, MediaKind::Video), (2, MediaKind::Audio), (3, MediaKind::Video)] {
            p.media.push(MediaItem { id, path: format!("/r/{id}").into(), kind, duration: 100.0, width: 1920, height: 1080, has_audio: true, cursor_log: None, cursor_layer: false });
        }
        p
    };
    let put = |p: &mut Project, ti: usize, m: Id, start: f64, dur: f64, src: f64, link: Id| {
        let mut c = p.make_clip(ClipContent::Media { media_id: m }, start, dur);
        (c.src_in, c.link) = (src, link);
        let id = c.id;
        p.tracks[ti].clips.push(c);
        p.tracks[ti].sort();
        id
    };
    let at = |p: &Project, id: Id| p.clip(id).unwrap().start;
    let zoom = |id, time| ZoomKey { id, time, ramp: 0.5, scale: 2.0, cx: 0.0, cy: 0.0, auto: false };
    // 1: only the picture's start was trimmed: the gap before it can't close
    let mut p = base();
    let v = put(&mut p, 0, 1, 3.0, 17.0, 3.0, 500);
    put(&mut p, 1, 2, 0.0, 20.0, 0.0, 500);
    assert!(p.close_gap(0, (0.0, 3.0)).is_none() && at(&p, v) == 3.0);
    // 2: a sound that begins before its picture goes along when room is made
    let mut p = base();
    put(&mut p, 0, 3, 0.0, 10.0, 0.0, 0);
    let v = put(&mut p, 0, 1, 10.0, 10.0, 10.0, 500);
    let s = put(&mut p, 1, 2, 8.0, 12.0, 8.0, 500);
    let new = put(&mut p, 2, 3, 40.0, 5.0, 50.0, 0);
    let q = p.fit_between(new, 0, 10.5).unwrap().1;
    assert_eq!((at(&q, new), at(&q, v), at(&q, s)), (10.0, 15.0, 13.0));
    // 3: an intro goes: the recording after it stays one
    let mut p = base();
    let intro = put(&mut p, 0, 3, 0.0, 10.0, 0.0, 0);
    let v = put(&mut p, 0, 1, 10.0, 20.0, 0.0, 500);
    let s = put(&mut p, 1, 2, 10.0, 20.0, 0.0, 500);
    let title = texts(&mut p, &[(2, 12.0, 2.0)])[0];
    p.zooms = vec![zoom(900, 15.0)];
    assert_eq!(p.ripple_delete_several(&[intro]), Closed::All);
    assert_eq!((at(&p, v), at(&p, s), at(&p, title), p.zooms[0].time), (0.0, 0.0, 2.0, 5.0));
    // (and when it can't, the gap stays and nothing else changes)
    let mut p = base();
    let intro = put(&mut p, 0, 3, 0.0, 10.0, 0.0, 0);
    let v = put(&mut p, 0, 1, 10.0, 20.0, 0.0, 500);
    let s = put(&mut p, 1, 2, 10.0, 20.0, 0.0, 500);
    put(&mut p, 1, 2, 0.0, 9.0, 60.0, 0);
    assert!(p.ripple_delete_several(&[intro]) == Closed::GapStays && p.clip(intro).is_none());
    assert_eq!((at(&p, v), at(&p, s)), (10.0, 10.0));
    // 4: pushing a title leaves the zooms of a recording that stays
    let mut p = base();
    put(&mut p, 0, 1, 0.0, 60.0, 0.0, 0);
    let title = texts(&mut p, &[(2, 10.0, 2.0)])[0];
    p.zooms = vec![zoom(900, 20.0), zoom(901, 40.0)];
    assert!(p.push(&[title], 10.0, 5.0) && at(&p, title) == 15.0);
    assert_eq!(p.zooms.iter().map(|z| z.time).collect::<Vec<_>>(), [20.0, 40.0]);
    // 5: captions, markers and zooms go with the video they are about
    let mut p = base();
    let a = put(&mut p, 0, 1, 0.0, 10.0, 0.0, 0);
    let b = put(&mut p, 0, 1, 10.0, 10.0, 10.0, 0);
    let new = put(&mut p, 1, 3, 40.0, 5.0, 50.0, 0);
    let t = texts(&mut p, &[(2, 4.0, 1.0), (2, 15.0, 2.0)]);
    p.zooms = vec![zoom(900, 16.0)];
    p.markers = vec![Marker { id: 901, time: 17.0, name: "x".into() }];
    let q = p.fit_between(new, 0, 10.2).unwrap().1;
    assert_eq!((at(&q, b), at(&q, t[0]), at(&q, t[1]), q.zooms[0].time, q.markers[0].time), (15.0, 4.0, 20.0, 21.0, 22.0));
    // (two change places: so do their captions)
    let q = p.fit_between(b, 0, 1.0).unwrap().1;
    assert_eq!((at(&q, b), at(&q, a), at(&q, t[0]), at(&q, t[1]), q.zooms[0].time), (0.0, 10.0, 14.0, 5.0, 6.0));
}

/// The third review: captions are about the lowest video under them, and
/// time isn't taken out twice.
#[test]
fn captions_belong_to_the_main_video() {
    let media = |p: &mut Project| {
        while p.tracks.len() < 4 {
            p.add_track();
        }
        p.media.push(MediaItem { id: 1, path: "/r/1".into(), kind: MediaKind::Video, duration: 100.0, width: 1920, height: 1080, has_audio: true, cursor_log: None, cursor_layer: false });
    };
    let put = |p: &mut Project, ti: usize, start: f64, dur: f64, src: f64| {
        let mut c = p.make_clip(ClipContent::Media { media_id: 1 }, start, dur);
        c.src_in = src;
        let id = c.id;
        p.tracks[ti].clips.push(c);
        p.tracks[ti].sort();
        id
    };
    let starts = |p: &Project, ids: &[Id]| ids.iter().map(|i| p.clip(*i).map(|c| c.start)).collect::<Vec<_>>();
    // A: overlays come and go, the captions of the recording stay
    let mut p = Project::default();
    media(&mut p);
    put(&mut p, 0, 0.0, 60.0, 0.0);
    let over = put(&mut p, 1, 10.0, 5.0, 70.0);
    let later = put(&mut p, 1, 30.0, 5.0, 80.0);
    let t = texts(&mut p, &[(2, 11.0, 2.0), (2, 20.0, 2.0), (2, 32.0, 2.0)]);
    let at = [Some(11.0), Some(20.0), Some(32.0)];
    p.zooms = vec![ZoomKey { id: 900, time: 12.0, ramp: 0.5, scale: 2.0, cx: 0.0, cy: 0.0, auto: false }];
    let mut q = p.clone();
    assert!(q.close_gap(1, (15.0, 30.0)) == Some(true) && starts(&q, &t) == at && starts(&q, &[later]) == [Some(15.0)]);
    let mut q = p.clone();
    assert!(q.ripple_delete_several(&[over]) == Closed::All && starts(&q, &t) == at && q.zooms == p.zooms && starts(&q, &[later]) == [Some(25.0)]);
    let mut q = p.clone();
    assert!(q.push(&[over, later], 10.0, 5.0) && q.zooms == p.zooms);
    let q = p.fit_between(later, 1, 10.0).unwrap().1;
    assert_eq!(starts(&q, &t), at);
    // an intro on another track than the recording: that stays, and so do
    // its captions; on the same track all of it moves up
    for (track, by) in [(0, 0.0), (1, 10.0)] {
        let mut p = Project::default();
        media(&mut p);
        let intro = put(&mut p, 1, 0.0, 10.0, 0.0);
        let rec = put(&mut p, track, 10.0, 60.0, 0.0);
        let t = texts(&mut p, &[(2, 12.0, 2.0), (2, 30.0, 2.0)]);
        let closed = p.ripple_delete_several(&[intro]);
        assert_eq!(closed, Closed::All);
        assert_eq!(starts(&p, &[rec, t[0], t[1]]), [Some(10.0 - by), Some(12.0 - by), Some(30.0 - by)]);
    }
    // captions that would lie on top of each other stay, and it says so
    let mut p = Project::default();
    media(&mut p);
    put(&mut p, 0, 0.0, 10.0, 0.0);
    let b = put(&mut p, 0, 10.0, 10.0, 10.0);
    let t = texts(&mut p, &[(2, 0.0, 2.0), (2, 19.5, 1.0)]);
    let (_, q, along) = p.fit_between(b, 0, 0.0).unwrap();
    assert!(!along && starts(&q, &t) == [Some(0.0), Some(19.5)] && starts(&q, &[b]) == [Some(0.0)]);
    // B: a video and a caption over its edge, both deleted
    for (video, title) in [(0, 1), (1, 0)] {
        let mut p = Project::default();
        media(&mut p);
        let v = put(&mut p, video, 0.0, 10.0, 0.0);
        let w = put(&mut p, video, 10.0, 10.0, 10.0);
        let t = texts(&mut p, &[(title, 8.0, 4.0), (title, 15.0, 1.0)]);
        assert_eq!(p.ripple_delete_several(&[v, t[0]]), Closed::All);
        assert_eq!(starts(&p, &[w, t[0], t[1]]), [Some(0.0), None, Some(5.0)]);
    }
}

/// The teacher's last points: captions, arrows, zooms and markers don't come
/// loose from their recording, on whatever track they are.
#[test]
fn nothing_comes_loose_from_its_recording() {
    let setup = || {
        let mut p = Project::default();
        while p.tracks.len() < 4 {
            p.add_track();
        }
        p.media.push(MediaItem { id: 1, path: "/r/1".into(), kind: MediaKind::Video, duration: 200.0, width: 1920, height: 1080, has_audio: true, cursor_log: None, cursor_layer: false });
        let mut put = |ti: usize, start: f64, dur: f64, src: f64| {
            let mut c = p.make_clip(ClipContent::Media { media_id: 1 }, start, dur);
            c.src_in = src;
            let id = c.id;
            p.tracks[ti].clips.push(c);
            id
        };
        // two recordings, and an imported video on the arrow's track
        let ids = [put(0, 0.0, 10.0, 0.0), put(0, 10.0, 10.0, 50.0), put(1, 2.0, 3.0, 100.0)];
        let t = texts(&mut p, &[(1, 13.0, 2.0), (2, 14.0, 2.0)]);
        p.zooms = vec![ZoomKey { id: 900, time: 12.0, ramp: 0.8, scale: 2.0, cx: 400.0, cy: 300.0, auto: false }, ZoomKey { id: 901, time: 16.0, ramp: 0.8, scale: 1.0, cx: 960.0, cy: 540.0, auto: false }];
        p.markers = vec![Marker { id: 902, time: 15.0, name: "x".into() }];
        (p, ids, t)
    };
    let at = |p: &Project, ids: &[Id]| ids.iter().map(|i| p.clip(*i).map(|c| c.start)).collect::<Vec<_>>();
    // simply moved
    let (was, [_, b, over], t) = setup();
    let mut p = was.clone();
    assert!(p.move_linked(b, 30.0, 0) && p.carry(&was, &[b]));
    assert_eq!((at(&p, &t), p.zooms[0].time, p.zooms[1].time, p.markers[0].time), (vec![Some(33.0), Some(34.0)], 32.0, 36.0, 35.0));
    // the one above it: nothing of the recordings goes along
    let mut p = was.clone();
    assert!(p.move_linked(over, 6.0, 1) && p.carry(&was, &[over]) && at(&p, &t) == at(&was, &t) && p.zooms == was.zooms);
    // changed places: the arrow finds room beside the video on its track
    let p = was.fit_between(b, 0, 0.0).unwrap().1;
    assert_eq!((at(&p, &t), p.markers[0].time), (vec![Some(3.0), Some(4.0)], 5.0));
    assert!(p.tracks.iter().all(|t| t.clips.windows(2).all(|w| w[0].end() <= w[1].start + 1e-6)));
    // deleted with its gap: nothing of it is left, also no short bit of an
    // arrow, and the next one isn't zoomed in
    let (mut p, [a, b, _], _) = setup();
    let c = Clip { start: 20.0, src_in: 80.0, id: 5000, ..p.clip(a).unwrap().clone() };
    p.tracks[0].clips.push(c);
    let long = texts(&mut p, &[(3, 18.0, 2.03), (3, 24.0, 1.0)]);
    assert_eq!(p.ripple_delete_several(&[b]), Closed::All);
    assert_eq!(p.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.media_id().is_none()).count(), 1);
    assert_eq!((at(&p, &[5000, long[1]]), p.zooms.len(), p.markers.len()), (vec![Some(10.0), Some(14.0)], 0, 0));
    // zoomed in before, and out in the deleted one: what follows is as it was
    let (mut p, [_, b, _], _) = setup();
    let c = Clip { start: 20.0, src_in: 80.0, id: 5000, ..p.clip(b).unwrap().clone() };
    p.tracks[0].clips.push(c);
    p.zooms[0].time = 5.0;
    p.ripple_delete_several(&[b]);
    assert!(p.zoom_at(9.9).0 > 1.9 && p.zoom_at(10.1).0 < 1.01);
}

/// Title cards between the clips are clips like the others, and a section
/// that goes takes its zoom with it, not that of the next one.
#[test]
fn cards_and_zooms_after_a_deleted_section() {
    let setup = || {
        let mut p = Project::default();
        p.add_track();
        p.add_track();
        for (id, kind) in [(1, MediaKind::Video), (2, MediaKind::Image)] {
            p.media.push(MediaItem { id, path: format!("/r/{id}").into(), kind, duration: 200.0, width: 1920, height: 1080, has_audio: false, cursor_log: None, cursor_layer: false });
        }
        p
    };
    let put = |p: &mut Project, m: Id, start: f64, dur: f64, src: f64| {
        let mut c = p.make_clip(ClipContent::Media { media_id: m }, start, dur);
        c.src_in = src;
        let id = c.id;
        p.tracks[0].clips.push(c);
        p.tracks[0].sort();
        id
    };
    let at = |p: &Project, ids: &[Id]| ids.iter().map(|i| p.find_clip(*i).map(|(t, c)| (t, p.tracks[t].clips[c].start))).collect::<Vec<_>>();
    let zoom = |id, time, scale| ZoomKey { id, time, ramp: 0.6, scale, cx: 500.0, cy: 400.0, auto: true };
    // a zoom out right at the end of what goes: the next one isn't zoomed
    for next in [None, Some(20.0)] {
        let mut p = setup();
        let [_, b, _] = [0.0, 10.0, 20.0].map(|t| put(&mut p, 1, t, 10.0, t * 2.0));
        p.zooms = vec![zoom(900, 13.0, 1.8), zoom(901, next.map_or(20.0, |_| 16.0), 1.0)];
        if let Some(t) = next {
            p.zooms.push(zoom(902, t, 2.0));
        }
        assert_eq!(p.ripple_delete_several(&[b]), Closed::All);
        assert!((p.zoom_at(11.0).0 - if next.is_some() { 2.0 } else { 1.0 }).abs() < 0.01 && p.zoom_at(9.9).0 < 1.01, "{next:?} {:?}", p.zooms);
    }
    // two at once, and a zoom that goes on from the first into the last
    let mut p = setup();
    let ids = [0.0, 10.0, 20.0, 30.0, 40.0].map(|t| put(&mut p, 1, t, 10.0, t * 2.0));
    p.zooms = vec![zoom(900, 12.0, 1.8), zoom(901, 35.0, 1.0)];
    assert_eq!(p.ripple_delete_several(&[ids[1], ids[3]]), Closed::All);
    assert!(p.zoom_at(5.0).0 < 1.01 && p.zoom_at(15.0).0 > 1.79 && p.zoom_at(21.0).0 < 1.01, "{:?}", p.zooms);
    // a title card goes: what is about the recording after it stays with it
    let mut p = setup();
    let card = texts(&mut p, &[(0, 0.0, 5.0)])[0];
    let v = put(&mut p, 1, 5.0, 20.0, 0.0);
    let cap = texts(&mut p, &[(2, 9.0, 2.0)])[0];
    p.zooms = vec![zoom(900, 12.0, 2.0)];
    assert_eq!(p.ripple_delete_several(&[card]), Closed::All);
    assert_eq!((at(&p, &[v, cap]), p.zooms[0].time), (vec![Some((0, 0.0)), Some((2, 4.0))], 7.0));
    // a slide show: what is said about a photo goes with it, a logo decides
    // nothing
    let mut p = setup();
    p.media.push(MediaItem { id: 3, path: "/r/logo.png".into(), kind: MediaKind::Image, duration: 5.0, width: 300, height: 300, has_audio: false, cursor_log: None, cursor_layer: false });
    let [a, b, c] = [0.0, 5.0, 10.0].map(|t| put(&mut p, 2, t, 5.0, 0.0));
    let mut logo = p.make_clip(ClipContent::Media { media_id: 3 }, 0.0, 15.0);
    logo.xform.scale = 0.5;
    p.tracks[1].clips.push(logo.clone());
    let [ta, tb, tc] = texts(&mut p, &[(2, 1.0, 2.0), (2, 6.0, 2.0), (2, 11.0, 2.0)])[..] else { panic!() };
    let before = p.clone();
    assert_eq!(p.ripple_delete_several(&[a]), Closed::All);
    assert_eq!(at(&p, &[b, c, tb, tc]), [Some((0, 0.0)), Some((0, 5.0)), Some((2, 1.0)), Some((2, 6.0))]);
    let q = before.fit_between(c, 0, 0.0).unwrap().1;
    assert_eq!(at(&q, &[c, a, b, tc, ta, tb]), [Some((0, 0.0)), Some((0, 5.0)), Some((0, 10.0)), Some((2, 1.0)), Some((2, 6.0)), Some((2, 11.0))]);
    // a card on a track with videos is no title of the background under it
    let mut p = setup();
    let back = put(&mut p, 2, 0.0, 60.0, 0.0);
    let vids = [(0.0, 10.0), (13.0, 17.0)].map(|(t, d)| {
        let mut c = p.make_clip(ClipContent::Media { media_id: 1 }, t, d);
        c.src_in = t;
        p.tracks[1].clips.push(c.clone());
        c.id
    });
    let card = texts(&mut p, &[(1, 10.0, 3.0)])[0];
    assert_eq!(p.ripple_delete_several(&vids[..1]), Closed::All);
    assert_eq!(at(&p, &[back, card, vids[1]]), [Some((0, 0.0)), Some((1, 0.0)), Some((1, 3.0))]);
    // a card stays in its place between the clips
    let base = || {
        let mut p = setup();
        let pic = put(&mut p, 2, 0.0, 5.0, 0.0);
        let card = texts(&mut p, &[(0, 5.0, 3.0)])[0];
        let v = put(&mut p, 1, 8.0, 20.0, 0.0);
        (p, [pic, card, v])
    };
    let (mut p, ids) = base();
    assert_eq!(p.ripple_delete_several(&ids[..1]), Closed::All);
    assert_eq!(at(&p, &ids[1..]), [Some((0, 0.0)), Some((0, 3.0))]);
    let (p, ids) = base();
    let q = p.fit_between(ids[2], 0, 0.0).unwrap().1;
    assert_eq!(at(&q, &ids), [Some((0, 20.0)), Some((0, 25.0)), Some((0, 0.0))]);
    let (mut p, ids) = base();
    p.remove_clip(ids[0]);
    assert!(p.close_gap(0, (0.0, 5.0)) == Some(true) && at(&p, &ids[1..]) == [Some((0, 0.0)), Some((0, 3.0))]);
}

/// 2000 captions, all of them dragged: no waiting.
#[test]
fn many_clips_move_quickly() {
    let mut p = Project::default();
    let ids = texts(&mut p, &(0..2000).map(|i| (0, i as f64 * 2.0, 1.5)).collect::<Vec<_>>());
    p.group(&ids);
    let t = std::time::Instant::now();
    for _ in 0..10 {
        let all = p.company(&ids[..1], true);
        assert!(all.len() == 2000 && p.room_for(&all, 1.0, 0).is_some());
    }
    let each = t.elapsed().as_millis() / 10;
    assert!(each < 60, "{each} ms");
}
