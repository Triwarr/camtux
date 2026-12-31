//! Editing: annotations, splitting, deleting, undo, silences.

use super::*;

/// Intersection of two sorted-or-not interval lists.
pub(super) fn intersect(a: &[(f64, f64)], b: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut out = vec![];
    for x in a {
        for y in b {
            let lo = x.0.max(y.0);
            let hi = x.1.min(y.1);
            if hi > lo {
                out.push((lo, hi));
            }
        }
    }
    out.sort_by(|p, q| p.0.total_cmp(&q.0));
    out
}

impl App {
    pub fn add_annotation(&mut self, content: ClipContent) {
        let (start, dur) = self.project.on_top(self.playhead, 5.0);
        if dur < 5.0 {
            self.status = format!("It ends with the video, after {dur:.1} s. Drag its edge to make it longer.");
        }
        // on top of what is visible at this moment (not of the whole
        // timeline: every callout would get a track of its own)
        let ti = self.project.track_above(start, dur);
        let mut c = self.project.make_clip(content, start, dur);
        // (a long text goes on in a new line, instead of off the picture)
        if let ClipContent::Text(t) = &mut c.content
            && t.wrap == 0.0
            && !t.keycaps
        {
            t.wrap = crate::model::caption_wrap(self.project.width, c.xform.scale, t.padding);
        }
        // in the middle of what is seen, also while the picture is zoomed in
        let (z, zx, zy) = self.project.zoom_at(self.playhead);
        if z > 1.001 && !c.stays_put() {
            let (zx, zy) = crate::render::clamp_zoom_centre(&self.project, z, zx, zy);
            let (w, h) = (self.project.width as f32, self.project.height as f32);
            (c.xform.cx, c.xform.cy) = (zx + (c.xform.cx - w / 2.0) / z, zy + (c.xform.cy - h / 2.0) / z);
            c.xform.scale /= z;
        }
        // not exactly on top of the one added before
        let step = self.project.height as f32 * 0.06;
        let taken = |x: &Xform| self.project.tracks.iter().flat_map(|t| &t.clips).any(|o| o.active_at(start) && o.media_id().is_none() && (o.xform.cx - x.cx).abs() < 2.0 && (o.xform.cy - x.cy).abs() < 2.0);
        while taken(&c.xform) && c.xform.cy < self.project.height as f32 * 0.85 {
            c.xform.cx += step;
            c.xform.cy += step;
        }
        if matches!(&c.content, ClipContent::Text(t) if t.typewriter > 0.0) {
            self.status = "Its letters appear while it plays".into();
        }
        let id = c.id;
        self.project.place_clip(c, ti);
        self.selected = Some(id);
        self.reveal = true;
    }

    // ------------------------------------------------------------ editing

    /// Split the selected clip at the playhead. If the playhead isn't on it:
    /// what is there on its track, else on every unlocked track.
    pub fn split_at_playhead(&mut self) {
        if self.several() {
            return self.split_several();
        }
        let t = self.playhead;
        let under = |tr: &Track| tr.clips.iter().find(|c| c.active_at(t)).map(|c| c.id);
        let own = self.selected.and_then(|id| self.project.find_clip(id)).map(|(ti, _)| ti);
        let here = own.and_then(|ti| under(&self.project.tracks[ti]));
        if let Some(id) = here {
            if self.project.is_locked(id) {
                self.status = "That clip's track is locked".into();
            } else if let group = self.project.clip(id).map(|c| c.group).unwrap_or(0)
                && let Some(right) = self.project.split_linked(id, t)
            {
                self.project.part_groups(&[group].into(), t);
                // the part after the cut stays selected: S again further on
                // cuts it again
                self.selected = Some(right);
            } else {
                self.status = "Too close to the clip's edge to split".into();
            }
            return;
        }
        let ids: Vec<Id> = self.project.tracks.iter().filter(|tr| !tr.locked).filter_map(under).collect();
        // (its sound may be cut along with the picture: not twice)
        let mut n = 0;
        let groups = ids.iter().filter_map(|id| self.project.clip(*id)).map(|c| c.group).collect();
        for id in ids {
            if self.project.clip(id).is_some_and(|c| c.active_at(t)) && self.project.split_linked(id, t).is_some() {
                n += 1;
            }
        }
        self.project.part_groups(&groups, t);
        if n == 0 {
            self.status = "Nothing to split at the playhead".into();
        }
    }

    /// Is the selected clip on a locked track? (Says so.)
    pub(super) fn selection_locked(&mut self) -> bool {
        let locked = self.selected.is_some_and(|id| self.project.is_locked(id));
        if locked {
            self.status = "That clip's track is locked".into();
        }
        locked
    }

    pub fn delete_selection(&mut self) {
        // what was picked last goes: a zoom or an arrow before the clip
        if self.left_tab == LeftTab::Zoom
            && let Some(z) = self.selected_zoom.take()
        {
            self.project.zooms.retain(|k| k.id != z);
            self.status = "Zoom deleted".into();
        } else if let Some(an) = self.sel_anim.filter(|_| !self.selection_locked())
            && let Some(c) = self.selected.and_then(|id| self.project.clip_mut(id))
            && c.anims.iter().any(|a| a.id == an)
        {
            c.anims.retain(|a| a.id != an);
            self.sel_anim = None;
            self.status = "Animation deleted".into();
        } else if let Some((a, b)) = self.range {
            // (the gap stays, so nothing gets out of step)
            let locked: Vec<String> = self.project.tracks.iter().filter(|t| t.locked && t.clips.iter().any(|c| c.start < b - 1e-6 && c.end() > a + 1e-6)).map(|t| format!("\"{}\"", t.name)).collect();
            self.project.cut_range(a, b, false);
            self.range = None;
            if !locked.is_empty() {
                self.status = format!("Deleted, but not on {}: {} locked", locked.join(", "), if locked.len() == 1 { "that track is" } else { "those tracks are" });
            }
        } else if !self.selection_locked()
            && self.selected.is_none()
        {
            self.status = "Nothing is selected".into();
        } else if let Some(id) = self.silent_piece() {
            self.delete_silent(id);
        } else if self.picked().len() > 1 {
            self.delete_several(false);
        } else if !self.selection_locked()
            && let Some(id) = self.selected.take()
        {
            self.project.remove_clip(id);
        }
    }

    /// (Its gap can't be closed: the picture is still there.)
    fn delete_silent(&mut self, id: Id) {
        self.project.remove_clip(id);
        self.selected = None;
        self.status = "Deleted the silent piece; the picture and the rest of the sound stay".into();
    }

    pub fn ripple_delete_selection(&mut self) {
        if self.range.is_some() {
            self.ripple_cut_range();
        } else if let Some(id) = self.silent_piece() {
            self.delete_silent(id);
        } else if self.picked().len() > 1 {
            self.delete_several(true);
        } else if !self.selection_locked()
            && let Some(id) = self.selected
            // (Alt+click: this one and nothing that was recorded with it)
            && (!self.moves_alone(id) || { self.project.unlink(id); true })
            && self.selected.take().is_some()
            && let closed = self.project.ripple_delete_several(&[id])
            && closed != Closed::All
        {
            self.status = select::said(closed, self.project.tracks.iter().any(|t| t.locked)).into();
        }
    }

    pub fn ripple_cut_range(&mut self) {
        if let Some((a, b)) = self.range.take() {
            let stays = self.locked_after(a);
            self.project.cut_range(a, b, true);
            self.seek(a);
            if let Some(s) = stays {
                self.status = s;
            }
        }
    }

    /// What to say when everything after `t` moves up, but not what is on a
    /// locked track.
    pub fn locked_after(&self, t: f64) -> Option<String> {
        let names: Vec<_> = self.project.tracks.iter().filter(|tr| tr.locked && tr.clips.iter().any(|c| c.end() > t + 1e-6)).map(|tr| format!("\"{}\"", tr.name)).collect();
        (!names.is_empty()).then(|| format!("{} {} locked and stayed where {}: that no longer fits the rest. {}", names.join(", "), if names.len() == 1 { "is" } else { "are" }, if names.len() == 1 { "it is" } else { "they are" }, crate::keymap::hint("Undo ({undo}), unlock and do it again to keep them together.")))
    }

    /// Ctrl+X: the selected range (closing the gap), else the selected clip.
    pub fn cut(&mut self, ctx: &egui::Context) {
        if let Some((a, b)) = self.range {
            self.copy_range(ctx, a, b);
            self.ripple_cut_range();
        } else if self.selected.is_some() && !self.selection_locked() {
            // (exactly what goes away then)
            let ids = self.silent_piece().map_or_else(|| self.going(), |id| vec![id]);
            self.copy_clips(ctx, ids);
            self.delete_selection();
        }
    }

    pub fn duplicate_selected(&mut self) {
        if self.picked().len() > 1 {
            return self.duplicate_several();
        }
        let Some(id) = self.selected else { return };
        let Some((ti, ci)) = self.project.find_clip(id) else { return };
        let mut c = self.project.tracks[ti].clips[ci].clone();
        c.id = self.project.new_id();
        c.start = c.end();
        (c.link, c.group) = (0, 0);
        let nid = c.id;
        let ti = self.free_track_from(ti, c.start, c.duration);
        self.project.place_clip(c, ti);
        self.selected = Some(nid);
    }

    pub fn separate_audio(&mut self) {
        let Some(id) = self.selected else {
            self.status = "Select a video clip with sound first".into();
            return;
        };
        let Some(c) = self.project.clip(id).cloned() else { return };
        let Some(m) = c.media_id().and_then(|mid| self.project.media(mid)) else { return };
        if !(m.has_audio && m.kind == MediaKind::Video) {
            self.status = "Select a video clip with sound to separate them".into();
            return;
        }
        if c.mute_audio || c.hide_video {
            self.status = "This clip's video and sound are already separate".into();
            return;
        }
        if self.selection_locked() {
            return;
        }
        let mut a = c.clone();
        a.id = self.project.new_id();
        a.hide_video = true;
        a.link = 0;
        a.trans_in = None;
        a.trans_out = None;
        let (ti, _) = self.project.find_clip(id).unwrap();
        let target = self.free_track_from(ti + 1, a.start, a.duration);
        self.project.place_clip(a, target);
        if let Some(v) = self.project.clip_mut(id) {
            v.mute_audio = true;
        }
    }

    pub fn undo(&mut self) {
        // what is being made hasn't changed anything yet: it is called off
        if self.jobs.freeze.take().is_some() {
            self.status = "The frame wasn't frozen".into();
            return;
        }
        // an edit that is still going on (typing) is a step of its own
        if let Some(b) = self.edit_base.take()
            && b != self.project
        {
            self.history.push(b);
        }
        let was = self.project.clone();
        if self.history.undo(&mut self.project) {
            self.status = format!("Undone: {}", crate::model::what_changed(&self.project, &was));
            self.after_history();
        }
    }

    pub fn redo(&mut self) {
        self.edit_base = None;
        let was = self.project.clone();
        if self.history.redo(&mut self.project) {
            self.status = format!("Done again: {}", crate::model::what_changed(&was, &self.project));
            self.after_history();
        }
    }

    pub(super) fn after_history(&mut self) {
        self.edit_gen += 1;
        self.frame_base = self.project.clone();
        if self.selected.is_some_and(|id| self.project.clip(id).is_none()) {
            self.selected = None;
        }
        if self.selected_zoom.is_some_and(|z| self.project.zooms.iter().all(|k| k.id != z)) {
            self.selected_zoom = None;
        }
        // media that came back needs its thumbnail and waveform
        let missing: Vec<MediaItem> = self
            .project
            .media
            .iter()
            .filter(|m| (m.has_video() && !self.thumbs.contains_key(&m.id)) || (m.has_audio && !self.peaks.contains_key(&m.id)) || self.asked_assets.iter().any(|(id, p)| *id == m.id && *p != m.path))
            .filter(|m| !self.asked_assets.contains(&(m.id, m.path.clone())))
            .cloned()
            .collect();
        for m in missing {
            self.spawn_assets(m);
        }
    }

    /// Find silent stretches in the selected clip (or every sound clip in the
    /// selected range) and ripple-cut them, in the background.
    pub fn remove_silences(&mut self) {
        // a selected clip limits the search to its time span, but every
        // audible clip there must be silent too, because the ripple cut
        // affects all tracks
        let span = self.selected.and_then(|id| self.project.clip(id)).map(|c| (c.start, c.end()));
        if span.is_none() && self.range.is_none() {
            self.error = Some("Select a clip with sound, or hold Shift and drag over the row of times to select a part, first.".into());
            return;
        }
        let clips: Vec<Clip> = {
            let (a, b) = span.or(self.range).unwrap_or((0.0, f64::MAX));
            self.project
                .tracks
                .iter()
                .filter(|t| !t.muted)
                .flat_map(|t| t.clips.iter())
                .filter(|c| c.start < b && c.end() > a && !c.mute_audio)
                .filter(|c| c.media_id().and_then(|m| self.project.media(m)).map(|m| m.has_audio).unwrap_or(false))
                .cloned()
                .collect()
        };
        if clips.is_empty() {
            self.error = Some("Select a clip with sound (or a range containing some) first.".into());
            return;
        }
        let p = self.project.clone();
        let (db, len) = (self.sil_db, self.sil_len);
        let range = span.or(self.range);
        let (tx, rx) = channel();
        self.sil_gen = self.edit_gen;
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            // a silence counts only where *every* chosen clip is silent
            let mut common: Option<Vec<(f64, f64)>> = None;
            for c in &clips {
                match export::detect_silences(&p, c, db, len, 0.12) {
                    Ok(mut v) => {
                        // outside its own span a clip doesn't make sound
                        v.push((f64::MIN, c.start));
                        v.push((c.end(), f64::MAX));
                        common = Some(match common {
                            None => v,
                            Some(prev) => intersect(&prev, &v),
                        });
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e.to_string()));
                        return;
                    }
                }
            }
            let (lo, hi) = range.unwrap_or((
                clips.iter().map(|c| c.start).fold(f64::MAX, f64::min),
                clips.iter().map(|c| c.end()).fold(0.0, f64::max),
            ));
            // (where none of them plays there is no pause to take out: that is
            // a title, or a part without narration)
            let mut spans: Vec<(f64, f64)> = vec![];
            let mut sorted: Vec<(f64, f64)> = clips.iter().map(|c| (c.start, c.end())).collect();
            sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (a, b) in sorted {
                match spans.last_mut() {
                    Some(l) if a <= l.1 + 1e-6 => l.1 = l.1.max(b),
                    _ => spans.push((a, b)),
                }
            }
            let v: Vec<(f64, f64)> = intersect(&common.unwrap_or_default(), &spans)
                .into_iter()
                .map(|(a, b)| (a.max(lo), b.min(hi)))
                .filter(|(a, b)| b - a > 0.05)
                .collect();
            let _ = tx.send(Ok(v));
            }));
            if r.is_err() {
                let _ = tx2.send(Err("internal error".into()));
            }
        });
        self.sil_rx = Some(rx);
        self.sil_busy = true;
        self.status = "Looking for silences…".into();
    }

    pub(super) fn poll_silences(&mut self) {
        let Some(rx) = &self.sil_rx else { return };
        let Ok(r) = rx.try_recv() else { return };
        self.sil_rx = None;
        self.sil_busy = false;
        if self.sil_gen != self.edit_gen {
            self.status = "The project changed while looking for silences, so nothing was cut. Run it again.".into();
            return;
        }
        match r {
            Ok(mut v) => {
                let total: f64 = v.iter().map(|(a, b)| b - a).sum();
                v.sort_by(|a, b| b.0.total_cmp(&a.0));
                let stays = v.last().and_then(|f| self.locked_after(f.0));
                for (a, b) in &v {
                    self.project.cut_range(*a, *b, true);
                }
                self.range = None;
                self.status = format!("Removed {} silence{} ({:.1} s). {}", v.len(), if v.len() == 1 { "" } else { "s" }, total, crate::keymap::hint("Undo ({undo}) brings them back."));
                if let Some(s) = stays {
                    self.status = s;
                }
            }
            Err(e) => self.error = Some(format!("Silence detection failed: {e}")),
        }
    }

    pub(super) fn track_undo(&mut self, ctx: &egui::Context) {
        // one comparison per frame; clone only when something changed
        let mut changed = self.project != self.frame_base;
        // whatever tried to: clips on a locked track don't change (unless
        // the canvas or the media did, which concerns everything)
        if changed && (self.project.width, self.project.height) == (self.frame_base.width, self.frame_base.height) && self.project.media.len() == self.frame_base.media.len() {
            let mut kept = false;
            for t in self.project.tracks.iter_mut().filter(|t| t.locked) {
                if let Some(b) = self.frame_base.tracks.iter().find(|b| b.id == t.id && b.locked)
                    && b.clips != t.clips
                {
                    t.clips = b.clips.clone();
                    kept = true;
                }
            }
            if kept {
                self.status = "That track is locked: unlock it to change it".into();
                changed = self.project != self.frame_base;
            }
        }
        self.tidy_selection();
        if changed {
            self.project.tidy_groups();
            self.edit_gen += 1;
            if self.edit_base.is_none() {
                self.edit_base = Some(self.frame_base.clone());
            }
        }
        let typing = ctx.text_edit_focused();
        // a double-click on a number (or a one-line text) means all of it, not
        // the digits after the point
        if typing
            && ctx.input(|i| i.pointer.button_double_clicked(egui::PointerButton::Primary))
            && let Some(id) = ctx.memory(|m| m.focused())
            && self.long_text != Some(id)
            && let Some(mut st) = egui::TextEdit::load_state(ctx, id)
        {
            use egui::text::{CCursor, CCursorRange};
            st.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(10_000))));
            st.store(ctx, id);
            ctx.request_repaint();
        }
        // typing is over: a step of its own, also when the mouse is already
        // down for the next thing
        let typed = std::mem::replace(&mut self.was_typing, typing) && !typing;
        let busy = ctx.input(|i| i.pointer.any_down()) || ctx.egui_wants_keyboard_input() || self.hold_step;
        if (!busy || typed)
            && let Some(b) = self.edit_base.take()
                && b != self.project {
                    self.history.push(b);
                }
        if changed {
            self.frame_base = self.project.clone();
        }
    }
}
