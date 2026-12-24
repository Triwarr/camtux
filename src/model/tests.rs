use super::*;

fn proj_with_clip(dur: f64) -> (Project, Id) {
    let mut p = Project::default();
    p.media.push(MediaItem {
        id: 999,
        path: "a.mp3".into(),
        kind: MediaKind::Audio,
        duration: dur,
        width: 0,
        height: 0,
        has_audio: true,
        cursor_log: None,
        cursor_layer: false,
    });
    let c = p.make_clip(ClipContent::Media { media_id: 999 }, 0.0, dur);
    let id = c.id;
    p.place_clip(c, 0);
    (p, id)
}

fn arrow(id: u64, start: f64, duration: f64, ease: crate::motion::Ease, scale: f32) -> crate::motion::Anim {
    crate::motion::Anim { id, kind: crate::motion::AnimKind::Custom, start, duration, ease, to: crate::motion::AnimState { scale, ..Default::default() }, phase: 0.0, norm: 0.0, from: None }
}

#[test]
fn cut_keeps_blocked_arrows_and_their_progress() {
    use crate::motion::{Ease, anim_state};
    // A 0–4 s → scale 2, B 1–11 s → scale 0.5 (blocked until A ends)
    let (mut p, id) = proj_with_clip(20.0);
    p.clip_mut(id).unwrap().anims = vec![arrow(1, 0.0, 4.0, Ease::Linear, 2.0), arrow(2, 1.0, 10.0, Ease::Linear, 0.5)];
    let whole = p.clip(id).unwrap().anims.clone();
    assert!((anim_state(&whole, 5.0).scale - 1.4).abs() < 1e-4);
    for cut in [0.5, 2.0, 3.5, 4.5, 6.0] {
        let (mut q, qid) = (p.clone(), id);
        let r = q.split_clip(qid, cut).unwrap();
        let right = q.clip(r).unwrap();
        for t in [cut + 0.01, 4.0, 5.0, 7.0, 10.0, 12.0] {
            if t < cut {
                continue;
            }
            let want = anim_state(&whole, t).scale;
            let got = anim_state(&right.anims, t - cut).scale;
            assert!((want - got).abs() < 1e-3, "cut {cut} t {t}: {want} vs {got}");
        }
    }
}

/// Note 3 of re-review #8: every curve, cut anywhere (also exactly where
/// a bounce or elastic touches its end value), twice, keeps its shape.
#[test]
fn cuts_keep_every_ease_exactly() {
    use crate::motion::{Ease, anim_state};
    let mut cuts: Vec<f64> = (1..100).map(|i| i as f64 * 0.1).collect();
    // bounce touches 1 at x = 1/2.75, 2/2.75; elastic at x = 0.075 + 0.15k
    cuts.extend([1.0 / 2.75 * 10.0, 2.0 / 2.75 * 10.0, 0.75, 2.25, 3.75]);
    for ease in Ease::ALL {
        for &cut in &cuts {
            let (mut p, id) = proj_with_clip(20.0);
            let mut a2 = arrow(2, 12.0, 3.0, Ease::Out, 0.5);
            a2.to.rot = 30.0;
            p.clip_mut(id).unwrap().anims = vec![arrow(1, 0.0, 10.0, ease, 3.0), a2];
            let whole = p.clip(id).unwrap().anims.clone();
            let r = p.split_clip(id, cut).unwrap();
            let second = (cut + 20.0) / 2.0;
            let r2 = p.split_clip(r, second).unwrap();
            let (right, last) = (p.clip(r).unwrap().anims.clone(), p.clip(r2).unwrap().anims.clone());
            for i in 0..=200 {
                let t = i as f64 * 0.1;
                let want = anim_state(&whole, t);
                let got = if t < cut {
                    continue;
                } else if t < second {
                    anim_state(&right, t - cut)
                } else {
                    anim_state(&last, t - second)
                };
                assert!((want.scale - got.scale).abs() < 1e-3 && (want.rot - got.rot).abs() < 1e-2, "{ease:?} cut {cut} t {t}: {want:?} vs {got:?}");
            }
        }
    }
}

/// A 0.7.4 project has `norm` on arrows cut then; cutting them again
/// converts them and keeps the curve.
#[test]
fn arrows_cut_by_0_7_4_still_cut_right() {
    use crate::motion::{Ease, anim_state};
    let (mut p, id) = proj_with_clip(20.0);
    let whole = vec![arrow(1, 0.0, 10.0, Ease::In, 3.0)];
    // what 0.7.4 wrote for a cut at 4 s
    let k: f32 = 0.4;
    let n = Ease::In.apply(k);
    let bake = crate::motion::Anim { id: 9, kind: crate::motion::AnimKind::Custom, start: 0.0, duration: 0.0, ease: Ease::Linear, to: anim_state(&whole, 4.0), phase: 0.0, norm: 0.0, from: None };
    let mut old = arrow(1, 0.0, 6.0, Ease::In, 3.0);
    old.phase = k;
    old.norm = n;
    p.clip_mut(id).unwrap().anims = vec![bake, old];
    let r = p.split_clip(id, 3.0).unwrap();
    let right = p.clip(r).unwrap().anims.clone();
    assert!(right.iter().all(|a| a.norm == 0.0));
    for t in [7.0, 8.0, 9.5, 12.0] {
        let want = anim_state(&whole, t).scale;
        let got = anim_state(&right, t - 7.0).scale;
        assert!((want - got).abs() < 1e-3, "t {t}: {want} vs {got}");
    }
}

/// Note 1 of re-review #8: hand-edited arrow and move values are tamed.
#[test]
fn validate_tames_cut_state() {
    use crate::motion::{Ease, anim_state};
    let (mut p, id) = proj_with_clip(10.0);
    {
        let c = p.clip_mut(id).unwrap();
        // a norm that doesn't belong to its arrow, and a broken phase
        let mut a = arrow(1, 0.0, 4.0, Ease::Linear, 2.0);
        a.norm = 1.5;
        a.phase = f32::NAN;
        c.anims = vec![a];
        c.move_span = [0.8, 0.2];
    }
    p.validate();
    let c = p.clip(id).unwrap();
    assert_eq!((c.anims[0].phase, c.anims[0].norm), (0.0, 0.0));
    assert_eq!(c.move_span, [0.0, 1.0]);
    // it's an ordinary linear arrow 1 → 2 over 4 s again: exact values
    for (t, want) in [(0.0, 1.0), (1.0, 1.25), (2.0, 1.5), (4.0, 2.0), (6.0, 2.0)] {
        let got = anim_state(&c.anims, t).scale;
        assert!((got - want).abs() < 1e-5, "t {t}: {got} vs {want}");
    }
}

/// H1 from re-review #12: projects saved by 0.7.4 with an overshooting
/// arrow (Back, Elastic) cut mid-way: their `norm` is above 1, and they
/// must load (and cut again) on the original curve.
#[test]
fn overshooting_arrows_cut_by_0_7_4_survive_loading() {
    use crate::motion::{Anim, AnimKind, Ease, anim_state};
    for ease in [Ease::Back, Ease::Elastic, Ease::Bounce, Ease::InOut] {
        for cut in [2.0f64, 5.0, 7.5] {
            let whole = vec![arrow(1, 0.0, 10.0, ease, 3.0)];
            // exactly what 0.7.4 wrote for the right piece of a cut
            let k = (cut / 10.0) as f32;
            let bake = Anim { id: 9, kind: AnimKind::Custom, start: 0.0, duration: 0.0, ease: Ease::Linear, to: anim_state(&whole, cut), phase: 0.0, norm: 0.0, from: None };
            let mut old = arrow(1, 0.0, 10.0 - cut, ease, 3.0);
            old.phase = k;
            old.norm = ease.apply(k);
            let (mut p, id) = proj_with_clip(20.0);
            p.clip_mut(id).unwrap().anims = vec![bake, old];
            // what 0.7.4 showed, before and after loading
            let before: Vec<f32> = (0..=40).map(|i| anim_state(&p.clip(id).unwrap().anims, i as f64 * 0.25).scale).collect();
            // through a save and load
            let json = serde_json::to_string(&p).unwrap();
            let mut q: Project = serde_json::from_str(&json).unwrap();
            q.validate();
            let loaded = q.clip(id).unwrap().anims.clone();
            for (i, b) in before.iter().enumerate() {
                let t = i as f64 * 0.25;
                let want = anim_state(&whole, t + cut).scale;
                let got = anim_state(&loaded, t).scale;
                assert!((b - want).abs() < 1e-3, "{ease:?} cut {cut}: 0.7.4 itself differs at {t}");
                assert!((got - want).abs() < 1e-3, "{ease:?} cut {cut} t {t}: {got} vs {want}");
            }
            // and a second cut, now
            let r = q.split_clip(id, 1.5).unwrap();
            let again = q.clip(r).unwrap().anims.clone();
            for i in 0..=30 {
                let t = i as f64 * 0.25;
                let want = anim_state(&whole, t + cut + 1.5).scale;
                let got = anim_state(&again, t).scale;
                assert!((got - want).abs() < 1e-3, "{ease:?} cut {cut}, then 1.5, t {t}: {got} vs {want}");
            }
        }
    }
}

#[test]
fn cut_through_an_eased_arrow_follows_the_curve() {
    use crate::motion::{Ease, anim_state};
    let (mut p, id) = proj_with_clip(20.0);
    p.clip_mut(id).unwrap().anims = vec![arrow(1, 0.0, 10.0, Ease::In, 3.0)];
    let whole = p.clip(id).unwrap().anims.clone();
    assert!((anim_state(&whole, 6.0).scale - 1.432).abs() < 1e-3);
    let r = p.split_clip(id, 4.0).unwrap();
    let right = p.clip(r).unwrap();
    for t in [4.0, 5.0, 6.0, 8.0, 10.0, 15.0] {
        let want = anim_state(&whole, t).scale;
        let got = anim_state(&right.anims, t - 4.0).scale;
        assert!((want - got).abs() < 1e-3, "t {t}: {want} vs {got}");
    }
    // cut again inside the piece: still on the curve
    let r2 = p.split_clip(r, 7.0).unwrap();
    let again = p.clip(r2).unwrap();
    assert!((anim_state(&again.anims, 1.0).scale - anim_state(&whole, 8.0).scale).abs() < 1e-3);
}

/// Every piece of a split / cut / trimmed clip shows exactly what the
/// whole clip showed at that moment (M2b from re-review #8: not just at
/// the ends; a piece used to ease in and out on its own).
#[test]
fn split_keeps_a_start_to_end_move_continuous() {
    let mk = || {
        let (mut p, id) = proj_with_clip(10.0);
        let c = p.clip_mut(id).unwrap();
        c.xform = Xform { cx: 0.0, cy: 100.0, scale: 1.0, rotation: 0.0 };
        c.end_xform = Some(Xform { cx: 1000.0, cy: 500.0, scale: 3.0, rotation: 90.0 });
        (p, id)
    };
    let close = |a: Xform, b: Xform, what: &str| {
        assert!((a.cx - b.cx).abs() < 0.05 && (a.cy - b.cy).abs() < 0.05 && (a.scale - b.scale).abs() < 1e-4 && (a.rotation - b.rotation).abs() < 0.01, "{what}: {a:?} vs {b:?}");
    };
    let samples: Vec<f64> = (0..=200).map(|i| i as f64 * 0.05).collect();
    let (p0, id) = mk();
    let whole = p0.clip(id).unwrap().clone();
    // the reviewers' numbers
    assert!((whole.base_xform_at(6.0).scale - 2.296).abs() < 1e-3);
    // split at 5, then the right piece again at 7.3
    let (mut p, id) = mk();
    let r = p.split_clip(id, 5.0).unwrap();
    let r2 = p.split_clip(r, 7.3).unwrap();
    for &t in &samples {
        let c = [id, r, r2].into_iter().map(|i| p.clip(i).unwrap()).find(|c| t >= c.start && t <= c.end()).unwrap();
        close(c.base_xform_at(t), whole.base_xform_at(t), &format!("split, t {t}"));
    }
    // speed through the cut: the same on both sides
    let v = |c: &Clip, t: f64| (c.base_xform_at(t + 0.01).cx - c.base_xform_at(t - 0.01).cx) / 0.02;
    let (l, rc) = (p.clip(id).unwrap(), p.clip(r).unwrap());
    assert!((v(l, 4.99) - v(&whole, 4.99)).abs() < 1.0 && (v(rc, 5.01) - v(&whole, 5.01)).abs() < 1.0);
    // cut_range: 2–5 s removed without ripple, kept parts stay put
    let (mut p, _) = mk();
    p.cut_range(2.0, 5.0, false);
    for &t in &samples {
        if let Some(c) = p.tracks[0].clips.iter().find(|c| t >= c.start && t <= c.end()) {
            close(c.base_xform_at(t), whole.base_xform_at(t), &format!("cut_range, t {t}"));
        }
    }
    // cut_range with ripple: the right part shows the source from 5 s on
    let (mut p, _) = mk();
    p.cut_range(2.0, 5.0, true);
    let right = p.tracks[0].clips.iter().find(|c| c.start == 2.0).unwrap().clone();
    for &t in &samples {
        if t >= 5.0 {
            close(right.base_xform_at(t - 3.0), whole.base_xform_at(t), &format!("ripple, t {t}"));
        }
    }
    // trims (the timeline drag uses the same helper from the clip as it
    // was when the drag began): head to 3 s, tail to 8 s
    let mut head = whole.clone();
    head.start = 3.0;
    head.duration = 7.0;
    head.set_piece_of(&whole, 3.0, 10.0);
    let mut tail = whole.clone();
    tail.duration = 8.0;
    tail.set_piece_of(&whole, 0.0, 8.0);
    for &t in &samples {
        if t >= 3.0 {
            close(head.base_xform_at(t), whole.base_xform_at(t), &format!("head trim, t {t}"));
        }
        if t <= 8.0 {
            close(tail.base_xform_at(t), whole.base_xform_at(t), &format!("tail trim, t {t}"));
        }
    }
    // trimming back out to full length gives the original back
    let mut back = whole.clone();
    back.set_piece_of(&whole, 0.0, 10.0);
    assert_eq!((back.xform, back.end_xform, back.move_span), (whole.xform, whole.end_xform, whole.move_span));
    // and the span survives a save
    let json = serde_json::to_string(p.clip(r2).unwrap_or(&head)).unwrap();
    let again: Clip = serde_json::from_str(&json).unwrap();
    assert_eq!(again.move_span, head.move_span);
    // clips from before move_span load as the full curve
    assert!(!serde_json::to_string(&whole).unwrap().contains("move_span"));
}

#[test]
fn split_and_cut() {
    let (mut p, id) = proj_with_clip(10.0);
    let r = p.split_clip(id, 4.0).unwrap();
    assert_eq!(p.clip(id).unwrap().duration, 4.0);
    assert_eq!(p.clip(r).unwrap().src_in, 4.0);
    let (mut p, _) = proj_with_clip(10.0);
    p.cut_range(2.0, 5.0, true);
    let clips = &p.tracks[0].clips;
    assert_eq!(clips.len(), 2);
    assert_eq!(clips[1].start, 2.0);
    assert_eq!(clips[1].src_in, 5.0);
    assert!((p.duration() - 7.0).abs() < 1e-9);
    assert_ne!(clips[0].id, clips[1].id);
}

#[test]
fn review_regressions() {
    // M3: a clip at negative time must not end up overlapping
    let (mut p, _) = proj_with_clip(5.0);
    p.tracks[0].clips[0].start = 1.0;
    let mut c = p.make_clip(ClipContent::Media { media_id: 999 }, -3.0, 3.5);
    c.start = -3.0;
    let ti = p.place_clip(c, 0);
    assert_ne!(ti, 0, "overlapping clip must go to another track");
    // stale fades after cut_range (tail trim)
    let (mut p, id) = proj_with_clip(10.0);
    p.clip_mut(id).unwrap().fade_out = 3.0;
    p.cut_range(2.0, 10.0, false);
    assert_eq!(p.tracks[0].clips[0].fade_out, 0.0);
    // validate: hostile numbers and paths
    let (mut p, id) = proj_with_clip(10.0);
    p.width = 0;
    p.fps = 0;
    p.next_id = u64::MAX;
    p.media[0].path = "https://example.com/x.mp3".into();
    p.clip_mut(id).unwrap().speed = 0.0;
    let mut dup = p.clip(id).unwrap().clone();
    dup.start = 1.0;
    p.tracks[0].clips.push(dup);
    let notes = p.validate();
    assert!(notes.iter().any(|n| n.contains("overlapping")), "{notes:?}");
    assert!(p.width >= 16 && p.fps >= 1 && p.next_id < u64::MAX / 2);
    assert!(!crate::media::is_safe_media_path(&p.media[0].path), "URL media must never be considered readable");
    assert!(p.clip(id).unwrap().speed >= 0.1);
    let ids: std::collections::HashSet<_> = p.tracks.iter().flat_map(|t| t.clips.iter().map(|c| c.id)).collect();
    assert_eq!(ids.len(), 2, "duplicate clip id must be renumbered");
    for t in &p.tracks {
        for w in t.clips.windows(2) {
            assert!(w[1].start >= w[0].end() - 1e-9);
        }
    }
    // split never leaves a clip shorter than one frame
    let (mut p, id) = proj_with_clip(10.0);
    assert!(p.split_clip(id, 10.0 - 0.02).is_none());
    // fix_clip keeps a clip inside its gap
    let (mut p, id) = proj_with_clip(4.0);
    let c2 = p.make_clip(ClipContent::Media { media_id: 999 }, 5.0, 2.0);
    p.place_clip(c2, 0);
    p.clip_mut(id).unwrap().duration = 9.0;
    p.fix_clip(id);
    assert!(p.clip(id).unwrap().end() <= 5.0 + 1e-9);
}

#[test]
fn envelope_and_silence() {
    let (mut p, id) = proj_with_clip(10.0);
    let c = p.clip_mut(id).unwrap();
    c.envelope = vec![(2.0, 1.0), (4.0, 0.0)];
    assert_eq!(c.env_gain(1.0), 1.0);
    assert!((c.env_gain(3.0) - 0.5).abs() < 1e-6);
    assert_eq!(c.env_gain(9.0), 0.0);
    p.silence_range(3.0, 5.0);
    let clips = &p.tracks[0].clips;
    assert_eq!(clips.len(), 3);
    assert!(!clips[0].mute_audio && clips[1].mute_audio && !clips[2].mute_audio);
    assert_eq!(clips[1].start, 3.0);
    assert_eq!(clips[2].src_in, 5.0);
}

/// A text cut in the middle of a letter used to make a project impossible to
/// open.
#[test]
fn long_texts_are_cut_between_letters() {
    // (20,001 bytes: "a", then 10,000 letters of two bytes)
    for (text, left) in [(format!("a{}", "é".repeat(10_000)), 19_999), ("é".repeat(10_001), 20_000), ("漢".repeat(9_000), 19_998), ("x".repeat(20_000), 20_000)] {
        let mut p = Project::default();
        let c = p.make_clip(ClipContent::Text(TextAnn { text: text.clone(), ..Default::default() }), 0.0, 5.0);
        p.tracks[0].clips.push(c);
        let (q, notes) = Project::parse(&serde_json::to_string(&p).unwrap()).unwrap();
        let ClipContent::Text(t) = &q.tracks[0].clips[0].content else { panic!() };
        assert_eq!(t.text.len(), left);
        assert!(text.starts_with(&t.text));
        assert_eq!(notes.len(), usize::from(text.len() > 20_000), "{notes:?}");
        // (what was cut once stays as it is)
        assert!(Project::parse(&serde_json::to_string(&q).unwrap()).unwrap().1.is_empty());
    }
}
