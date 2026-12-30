//! Undo and redo.

use super::*;

/// Snapshot-based undo history.
#[derive(Default)]
pub struct History {
    pub(super) undo: std::collections::VecDeque<Project>,
    pub(super) redo: Vec<Project>,
}

impl History {
    pub fn push(&mut self, before: Project) {
        if self.undo.back() == Some(&before) {
            return;
        }
        self.undo.push_back(before);
        if self.undo.len() > 200 {
            self.undo.pop_front();
        }
        self.redo.clear();
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn undo(&mut self, current: &mut Project) -> bool {
        if let Some(p) = self.undo.pop_back() {
            self.redo.push(std::mem::replace(current, p));
            true
        } else {
            false
        }
    }
    pub fn redo(&mut self, current: &mut Project) -> bool {
        if let Some(p) = self.redo.pop() {
            self.undo.push_back(std::mem::replace(current, p));
            true
        } else {
            false
        }
    }
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}

/// In a few words, what was done to get from `a` to `b`.
pub fn what_changed(a: &Project, b: &Project) -> String {
    let clips = |p: &Project| p.tracks.iter().enumerate().flat_map(|(i, t)| t.clips.iter().map(move |c| (c.id, (i, c.clone())))).collect::<std::collections::BTreeMap<Id, (usize, Clip)>>();
    let (ca, cb) = (clips(a), clips(b));
    let name = |c: &Clip, p: &Project| {
        let l = c.label(p).replace('\n', " ");
        let short: String = l.chars().take(28).collect();
        if short.len() < l.len() { format!("“{short}…”") } else { format!("“{l}”") }
    };
    let some = |v: &[&(usize, Clip)], p: &Project| if let [one] = v { name(&one.1, p) } else { format!("{} clips", v.len()) };
    let new: Vec<_> = cb.iter().filter(|(id, _)| !ca.contains_key(id)).map(|x| x.1).collect();
    let gone: Vec<_> = ca.iter().filter(|(id, _)| !cb.contains_key(id)).map(|x| x.1).collect();
    if !new.is_empty() || !gone.is_empty() {
        let shorter = ca.iter().any(|(id, (_, c))| cb.get(id).is_some_and(|(_, d)| d.duration < c.duration - 1e-6));
        return if !new.is_empty() && gone.is_empty() && shorter {
            "a cut".into()
        } else if gone.is_empty() {
            format!("adding {}", some(&new, b))
        } else if new.is_empty() {
            format!("deleting {}", some(&gone, a))
        } else {
            "a cut".into()
        };
    }
    let other: Vec<(&(usize, Clip), &(usize, Clip))> = ca.iter().filter_map(|(id, x)| cb.get(id).filter(|y| *y != x).map(|y| (x, y))).collect();
    if let Some((x, y)) = other.first() {
        let (c, d) = (&x.1, &y.1);
        let which = if other.len() == 1 { name(d, b) } else { format!("{} clips", other.len()) };
        let moved = x.0 != y.0 || (c.start - d.start).abs() > 1e-9;
        return if (c.speed - d.speed).abs() > 1e-6 {
            format!("the speed of {which}")
        } else if (c.duration - d.duration).abs() > 1e-9 {
            format!("trimming {which}")
        } else if moved {
            format!("moving {which}")
        } else if c.group != d.group {
            "a group".into()
        } else if c.look != d.look {
            format!("the look of {which}")
        } else if c.content != d.content {
            format!("a change to {which}")
        } else if c.xform != d.xform || c.end_xform != d.end_xform {
            format!("the place of {which} in the picture")
        } else if c.trans_in != d.trans_in || c.trans_out != d.trans_out {
            format!("a transition on {which}")
        } else {
            format!("a change to {which}")
        };
    }
    if (a.width, a.height) != (b.width, b.height) {
        "the size of the video".into()
    } else if a.zooms != b.zooms {
        "a zoom".into()
    } else if a.markers != b.markers {
        "a marker".into()
    } else if a.media.len() != b.media.len() {
        if a.media.len() < b.media.len() { "importing".into() } else { "taking a file out".into() }
    } else if a.tracks.len() != b.tracks.len() {
        "a track".into()
    } else {
        "a setting".into()
    }
}
