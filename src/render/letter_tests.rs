use super::*;

#[test]
fn tall_callouts_with_any_tail_do_not_panic() {
    // a tall, narrow speech bubble used to give clamp() min > max
    let mut te = TextEngine::default();
    for style in [BoxStyle::Speech, BoxStyle::Thought, BoxStyle::Burst, BoxStyle::Banner, BoxStyle::ArrowTag, BoxStyle::Ribbon] {
        for tail in [(-1.0, -1.0), (1.0, 1.0), (0.0, 0.0), (-1.0, 1.0)] {
            for text in ["Hello\nworld\nagain\nnow", "I", "a\nb\nc\nd\ne\nf\ng\nh"] {
                let t = TextAnn { text: text.into(), size: 40.0, style, tail, ..Default::default() };
                assert!(te.render(&t, 1.0, usize::MAX).is_some());
            }
        }
    }
}

#[test]
fn letters_arrive_one_by_one() {
    let mut p = Project { width: 640, height: 360, background: [0, 0, 0, 255], ..Default::default() };
    let t = TextAnn { text: "ABCDEFGH".into(), size: 60.0, background: [0, 0, 0, 0], ..Default::default() };
    let mut c = p.make_clip(ClipContent::Text(t), 0.0, 5.0);
    c.xform = Xform { cx: 320.0, cy: 180.0, scale: 1.0, rotation: 0.0 };
    let mut b = crate::motion::BehaviorPreset::Fade.behavior();
    b.letters = true;
    b.stagger = 0.2;
    b.in_dur = 0.2;
    c.behavior = Some(b);
    p.tracks[0].clips.push(c);
    let mut r = Renderer::new(false);
    let lit = |pm: &Pixmap, x0: u32, x1: u32| (x0..x1).flat_map(|x| (150..210).map(move |y| (x, y))).filter(|&(x, y)| pm.pixel(x, y).map(|p| p.red() > 120).unwrap_or(false)).count();
    // early: the first letters are in, the last ones not yet
    let early = r.render(&p, 0.45, 640);
    assert!(lit(&early, 160, 260) > 20, "first letters missing");
    assert_eq!(lit(&early, 400, 480), 0, "last letters too early");
    // later: all there
    let late = r.render(&p, 2.5, 640);
    assert!(lit(&late, 400, 480) > 20, "last letters never arrive");
    // typewriter + letters with spaces: the reveal follows typed letters
    let mut q = Project { width: 640, height: 360, background: [0, 0, 0, 255], ..Default::default() };
    let t = TextAnn { text: "A B C D".into(), size: 60.0, background: [0, 0, 0, 0], typewriter: 7.0, ..Default::default() };
    let mut c = q.make_clip(ClipContent::Text(t), 0.0, 9.0);
    c.xform = Xform { cx: 320.0, cy: 180.0, scale: 1.0, rotation: 0.0 };
    let mut b2 = crate::motion::BehaviorPreset::Fade.behavior();
    b2.letters = true;
    b2.in_dur = 0.0;
    b2.stagger = 0.0;
    c.behavior = Some(b2);
    q.tracks[0].clips.push(c);
    // 3 of 7 characters typed ("A B"): A and B show, C doesn't
    let three = r.render(&q, 2.5, 640);
    let cols = |pm: &Pixmap| (0..640u32).filter(|&x| (150..210).any(|y| pm.pixel(x, y).map(|p| p.red() > 120).unwrap_or(false))).count();
    let full = r.render(&q, 8.5, 640);
    assert!(cols(&three) > 0 && cols(&three) < cols(&full) * 3 / 4, "typed {} of {} columns", cols(&three), cols(&full));
    // the callout shapes all draw something
    for st in BoxStyle::ALL {
        let mut q = Project { width: 640, height: 360, background: [0, 0, 0, 255], ..Default::default() };
        let mut c = q.make_clip(ClipContent::Text(crate::studio::callout_preset(st)), 0.0, 2.0);
        c.xform = Xform { cx: 320.0, cy: 180.0, scale: 1.0, rotation: 0.0 };
        q.tracks[0].clips.push(c);
        let pm = r.render(&q, 1.0, 320);
        assert!(pm.data().as_chunks::<4>().0.iter().filter(|p| p[0] > 60 || p[1] > 60 || p[2] > 60).count() > 200, "{st:?} draws nothing");
    }
}

#[test]
fn emoji_clips_render() {
    if !crate::emoji::installed() {
        return;
    }
    let mut p = Project { width: 320, height: 180, background: [0, 0, 0, 255], ..Default::default() };
    let s = ShapeAnn { emoji: "grinning-face".into(), w: 120.0, h: 120.0, ..ShapeAnn::new(ShapeKind::Emoji) };
    let mut c = p.make_clip(ClipContent::Shape(s), 0.0, 2.0);
    c.xform = Xform { cx: 160.0, cy: 90.0, scale: 1.0, rotation: 0.0 };
    p.tracks[0].clips.push(c);
    let pm = Renderer::new(false).render(&p, 1.0, 320);
    let px = pm.pixel(160, 70).unwrap();
    assert!(px.red() > 150 && px.green() > 100, "emoji not drawn: {px:?}");
}
