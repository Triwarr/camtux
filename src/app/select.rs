//! Several clips at once: selecting, grouping, moving and changing them.
//!
//! `selected` is the clip whose properties are shown. The others belong to
//! it: as soon as anything selects another clip, they aren't selected any more.

use super::*;

/// The clips that are selected together with `main`.
#[derive(Clone, Default)]
pub struct Also {
    main: Option<Id>,
    others: Vec<Id>,
    /// Picked with Alt: it moves without its group.
    alone: bool,
}

/// What to say when a gap wasn't closed as usual. (Moving what comes after
/// would put a sound and its picture out of step.)
pub(super) fn said(c: Closed, locked: bool) -> &'static str {
    match c {
        Closed::All => "",
        Closed::TitlesStay => "Deleted, and the gap is closed. Titles stayed where they were: they would have been on top of each other",
        Closed::GapStays if locked => "Deleted. The gap stays: a locked track, or something on another one, is in the way of what comes after",
        Closed::GapStays => "Deleted. The gap stays: something on another track is in the way of what comes after",
    }
}

impl App {
    /// Every selected clip, the one whose properties are shown first.
    pub fn selection(&self) -> Vec<Id> {
        let Some(main) = self.selected else { return vec![] };
        if self.also.main != Some(main) || self.also.others.is_empty() {
            return vec![main];
        }
        let there: std::collections::HashSet<Id> = self.project.tracks.iter().flat_map(|t| &t.clips).map(|c| c.id).collect();
        std::iter::once(main).chain(self.also.others.iter().copied().filter(|o| *o != main && there.contains(o))).collect()
    }

    /// Once a frame: when anything selected another clip (or none), the
    /// others are forgotten, and don't come back with it later.
    pub(super) fn tidy_selection(&mut self) {
        if self.also.main != self.selected {
            self.also = Also { main: self.selected, ..Default::default() };
        }
    }

    /// The selected clips with what was recorded together with them: that is
    /// one piece, unless one was picked with Alt.
    pub fn picked(&self) -> Vec<Id> {
        let ids = self.selection();
        if ids.first().is_some_and(|id| self.moves_alone(*id)) { ids } else { self.project.company(&ids, false) }
    }

    /// Does this clip move without the others of its group?
    pub fn moves_alone(&self, id: Id) -> bool {
        self.also.alone && self.also.main == Some(id) && self.selected == Some(id)
    }

    /// Is the selected clip a piece of a recording's sound that was silenced?
    /// Deleting that takes nothing else along: nobody hears it.
    pub(super) fn silent_piece(&self) -> Option<Id> {
        let id = self.selected.filter(|_| !self.several())?;
        let (ti, ci) = self.project.find_clip(id)?;
        let t = &self.project.tracks[ti];
        let c = &t.clips[ci];
        let sound = c.media_id().and_then(|m| self.project.media(m)).is_some_and(|m| m.kind == MediaKind::Audio);
        (c.link != 0 && c.mute_audio && sound && !t.locked && t.clips.iter().any(|o| o.id != id && o.link == c.link)).then_some(id)
    }

    pub fn is_selected(&self, id: Id) -> bool {
        self.selected == Some(id) || (self.also.main == self.selected && self.also.others.contains(&id))
    }

    pub fn several(&self) -> bool {
        self.selection().len() > 1
    }

    /// Select these; `main` is the one whose properties are shown.
    pub fn select(&mut self, main: Option<Id>, others: Vec<Id>) {
        self.selected = main;
        self.also = Also { main, others, alone: false };
        self.sel_anim = None;
        self.selected_zoom = None;
        if main.is_some() {
            self.range = None;
        }
    }

    /// The same in one go: the first is the main one.
    fn select_all_of(&mut self, ids: Vec<Id>) {
        let n = ids.len();
        // (what was selected stays the main one if it's among them)
        let main = self.selected.filter(|s| ids.contains(s)).or(ids.first().copied());
        self.select(main, ids);
        self.shown_sel = main;
        self.status = match n {
            0 => "There is nothing to select".into(),
            1 => "1 clip selected".into(),
            n => format!("{n} clips selected"),
        };
    }

    /// A click on a clip: it with its group, or with Alt only itself. With
    /// Ctrl it is added or taken away, with Shift everything up to it is
    /// selected.
    pub fn click_clip(&mut self, id: Id, how: egui::Modifiers) {
        let group = if how.alt { vec![] } else { self.project.grouped(id) };
        if how.command {
            let mut all = self.selection();
            if self.is_selected(id) {
                all.retain(|o| *o != id && !group.contains(o));
            } else {
                all.extend(group);
                all.push(id);
            }
            let main = if all.contains(&id) { Some(id) } else { all.first().copied() };
            self.select(main, all);
        } else if let Some(from) = self.selected.filter(|_| how.shift) {
            let all = self.between(from, id);
            self.select(Some(from), all);
        } else {
            self.select(Some(id), group);
            self.also.alone = how.alt;
        }
    }

    /// Everything from one clip to another: in time, and on the tracks from
    /// the one to the other.
    fn between(&self, a: Id, b: Id) -> Vec<Id> {
        let p = &self.project;
        let (Some((ta, ca)), Some((tb, cb))) = (p.find_clip(a), p.find_clip(b)) else { return vec![] };
        let (ca, cb) = (&p.tracks[ta].clips[ca], &p.tracks[tb].clips[cb]);
        self.inside(ca.start.min(cb.start), ca.end().max(cb.end()), ta.min(tb), ta.max(tb))
    }

    /// The clips that are at least partly in a box, on tracks that aren't locked.
    pub fn inside(&self, from: f64, to: f64, first: usize, last: usize) -> Vec<Id> {
        let tracks = self.project.tracks.iter().enumerate().filter(|(i, t)| (first..=last).contains(i) && !t.locked);
        tracks.flat_map(|(_, t)| &t.clips).filter(|c| c.start < to - 1e-6 && c.end() > from + 1e-6).map(|c| c.id).collect()
    }

    /// Ctrl+A.
    pub fn select_everything(&mut self) {
        self.select_all_of(self.inside(f64::MIN, f64::MAX, 0, usize::MAX));
    }

    /// Everything from the selected clip on, else from the playhead on: on
    /// its track, or on all of them.
    pub fn select_after(&mut self, all_tracks: bool) {
        let at = self.selected.and_then(|id| self.project.find_clip(id));
        let from = at.map_or(self.playhead, |(ti, ci)| self.project.tracks[ti].clips[ci].start);
        let (first, last) = match at {
            Some((ti, _)) if !all_tracks => (ti, ti),
            _ => (0, usize::MAX),
        };
        // (a clip that began before stays where it is)
        let mut ids = self.inside(from, f64::MAX, first, last);
        ids.retain(|id| self.project.clip(*id).is_some_and(|c| c.start >= from - 1e-6));
        self.select_all_of(ids);
    }

    /// The clips that go along when `id` is moved: what is selected with it,
    /// or with `ripple` everything that comes after it, on every track.
    pub fn moves_with(&self, id: Id, ripple: bool) -> Vec<Id> {
        let mut ids = if self.is_selected(id) { self.selection() } else { vec![id] };
        if ripple && let Some((ti, ci)) = self.project.find_clip(id) {
            let from = self.project.tracks[ti].clips[ci].start;
            let after: Vec<&Clip> = self.project.tracks.iter().filter(|t| !t.locked).flat_map(|t| &t.clips).filter(|c| c.start >= from - 1e-9).collect();
            // (pushing a video leaves the titles of one that stays)
            let video = self.project.clip(id).is_some_and(|c| c.media_id().is_some());
            let stays = |c: &Clip| video && c.media_id().is_none() && self.project.main_at(c.start).is_some_and(|m| m.start < from - 1e-9);
            ids.extend(after.into_iter().filter(|c| !stays(c)).map(|c| c.id));
        }
        self.project.company(&ids, !self.moves_alone(id))
    }

    pub fn group_selection(&mut self) {
        let ids = self.selection();
        if ids.len() < 2 {
            self.status = "Select two or more clips first (Ctrl+click)".into();
            return;
        }
        self.project.group(&ids);
        self.status = format!("{} clips are a group now: they are selected and moved together", ids.len());
    }

    pub fn ungroup_selection(&mut self) {
        let ids = self.selection();
        if ids.iter().all(|id| self.project.clip(*id).is_none_or(|c| c.group == 0)) {
            self.status = "There is no group here".into();
            return;
        }
        self.project.ungroup(&ids);
        self.status = "Not a group any more".into();
    }

    /// What goes when the selection is deleted. What is locked doesn't, and
    /// takes nothing along either.
    pub(super) fn going(&self) -> Vec<Id> {
        let mut free = self.selection();
        free.retain(|id| !self.project.is_locked(*id));
        if free.first().is_some_and(|id| self.moves_alone(*id)) {
            return free;
        }
        free = self.project.company(&free, false);
        free.retain(|id| !self.project.is_locked(*id));
        free
    }

    /// Delete everything that is selected and not locked. `close`: what
    /// comes after moves up.
    pub(super) fn delete_several(&mut self, close: bool) {
        let sel = self.selection();
        let ids = self.going();
        if ids.is_empty() {
            self.status = "That clip's track is locked".into();
            return;
        }
        let one = sel.len() == 1;
        // (with what stays because it is locked)
        let all = ids.len() + sel.iter().copied().chain(self.picked()).filter(|id| self.project.is_locked(*id)).collect::<std::collections::BTreeSet<_>>().len();
        let n = ids.len();
        let mut closed = Closed::All;
        let count = |a: &App| a.project.tracks.iter().flat_map(|t| &t.clips).filter(|c| c.media_id().is_none()).count();
        let titles = ids.iter().filter(|id| self.project.clip(**id).is_some_and(|c| c.media_id().is_none())).count();
        let before = count(self);
        if close {
            closed = self.project.ripple_delete_several(&ids);
        } else {
            for id in ids {
                self.project.remove_clip(id);
            }
        }
        self.select(None, vec![]);
        self.status = match all - n {
            k if k > 0 && closed == Closed::GapStays => "Deleted. What is on a locked track stays, and so does the gap: picture and sound would get out of step".into(),
            _ if closed != Closed::All => said(closed, self.project.tracks.iter().any(|t| t.locked)).into(),
            _ if before > count(self) + titles => match before - count(self) - titles {
                1 => "Deleted, with 1 title or arrow that was about it".into(),
                k => format!("Deleted, with {k} titles or arrows that were about it"),
            },
            0 if one => crate::system::keys("Deleted, with what was recorded with it. (Alt+click picks only one of them.)").to_string(),
            0 => format!("{n} clips deleted"),
            k => {
                let clips = |n: usize| if n == 1 { "1 clip".to_string() } else { format!("{n} clips") };
                format!("{} deleted. {} on a locked track stayed", clips(n), clips(k))
            }
        };
    }

    /// Split every selected clip that is at the playhead.
    pub(super) fn split_several(&mut self) {
        let t = self.playhead;
        let mut halves = vec![];
        let ids = self.selection();
        let groups = ids.iter().filter_map(|id| self.project.clip(*id)).filter(|c| c.active_at(t)).map(|c| c.group).collect();
        for id in ids {
            // (its sound may be cut along with the picture: not twice)
            if !self.project.is_locked(id) && self.project.clip(id).is_some_and(|c| c.active_at(t)) && let Some(r) = self.project.split_linked(id, t) {
                halves.push(r);
            }
        }
        if halves.is_empty() {
            self.status = "None of the selected clips is at the playhead".into();
        } else {
            self.project.part_groups(&groups, t);
            self.select(halves.first().copied(), halves);
        }
    }

    /// The same clips once more, right behind the last of them.
    pub(super) fn duplicate_several(&mut self) {
        let ids = self.picked();
        let clips: Vec<(usize, Clip)> = ids.iter().filter_map(|id| self.project.find_clip(*id)).map(|(ti, ci)| (ti, self.project.tracks[ti].clips[ci].clone())).collect();
        let from = clips.iter().map(|c| c.1.start).fold(f64::MAX, f64::min);
        let to = clips.iter().map(|c| c.1.end()).fold(0.0, f64::max);
        let mut fresh = Fresh::default();
        let mut new = vec![];
        for (ti, mut c) in clips {
            c.id = self.project.new_id();
            c.start += to - from;
            fresh.own(&mut c, &mut self.project);
            new.push(c.id);
            let ti = self.free_track_from(ti, c.start, c.duration);
            self.project.place_clip(c, ti);
        }
        self.select(new.first().copied(), new);
    }
}

/// Copies belong together like the originals did, but not with them.
#[derive(Default)]
pub struct Fresh {
    links: std::collections::HashMap<Id, Id>,
    groups: std::collections::HashMap<Id, Id>,
}

impl Fresh {
    pub fn own(&mut self, c: &mut Clip, p: &mut Project) {
        if c.link != 0 {
            c.link = *self.links.entry(c.link).or_insert_with(|| p.new_id());
        }
        if c.group != 0 {
            c.group = *self.groups.entry(c.group).or_insert_with(|| p.new_id());
        }
    }
}
