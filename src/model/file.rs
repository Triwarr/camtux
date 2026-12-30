//! The project file: saving, loading, and making sure of what is in it.

use super::*;

/// The most a text can hold, in bytes.
pub const MOST_TEXT: usize = 20_000;

/// Keep a text within [`MOST_TEXT`], whole letters only. True: some of it had
/// to go.
pub fn cut_text(t: &mut String) -> bool {
    if t.len() <= MOST_TEXT {
        return false;
    }
    t.truncate(t.floor_char_boundary(MOST_TEXT));
    true
}

/// The state arrow `i` of `sorted` (arrows by start time) starts from: the
/// arrows before it have all finished by then.
pub(super) fn start_state(sorted: &[crate::motion::Anim], i: usize) -> crate::motion::AnimState {
    use crate::motion::AnimState;
    let prev = if i == 0 { AnimState::default() } else { sorted[i - 1].to };
    let a = &sorted[i];
    let n = a.norm;
    // (an overshooting ease can have reached above 1; exactly 1 is the one
    // value the start can't be recovered from: the arrow is at its end)
    if n == 0.0 || (1.0 - n).abs() < 1e-6 {
        return prev;
    }
    // a 0.7.4 arrow: it eases from `prev` along the part of its curve after
    // `norm`; the state the whole curve started from is
    let back = |p: f32, t: f32| (p - n * t) / (1.0 - n);
    AnimState { scale: back(prev.scale, a.to.scale), dx: back(prev.dx, a.to.dx), dy: back(prev.dy, a.to.dy), rot: back(prev.rot, a.to.rot), opacity: back(prev.opacity, a.to.opacity) }
}

/// Turn arrows cut by 0.7.4 (`norm`) into the exact `from` form, so they
/// evaluate without dividing by what was left of the ease.
pub(super) fn upgrade_cut_arrows(anims: &mut [crate::motion::Anim]) {
    if !anims.iter().any(|a| a.norm != 0.0 && a.from.is_none()) {
        return;
    }
    let mut order: Vec<usize> = (0..anims.len()).collect();
    order.sort_by(|&a, &b| anims[a].start.total_cmp(&anims[b].start));
    let sorted: Vec<crate::motion::Anim> = order.iter().map(|&i| anims[i]).collect();
    for (pos, &i) in order.iter().enumerate() {
        let a = &sorted[pos];
        if a.norm != 0.0 && a.from.is_none() && (1.0 - a.norm).abs() >= 1e-6 {
            anims[i].from = Some(start_state(&sorted, pos));
            anims[i].norm = 0.0;
        }
    }
}

impl Project {
    /// The project as it is written to a file. Only what older versions of
    /// CamTux would lose makes it a file that they refuse.
    pub fn text(&self) -> anyhow::Result<String> {
        let mut v = serde_json::to_value(self)?;
        let new = self.tracks.iter().flat_map(|t| &t.clips).any(|c| c.group != 0);
        v["version"] = if new { FORMAT } else { 2 }.into();
        Ok(serde_json::to_string_pretty(&v)?)
    }

    /// Save atomically: write a temporary file next to the target, flush it
    /// to disk, then rename it over the target.
    pub fn save(&self, path: &std::path::Path) -> anyhow::Result<()> {
        use std::io::Write;
        let s = self.text()?;
        // write through a symlink to its target, keep the file's permissions
        let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let perms = std::fs::metadata(&target).ok().map(|m| m.permissions());
        let name = target.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "project".into());
        let tmp = target.with_file_name(format!(".{name}.tmp-{}", std::process::id()));
        let res = (|| -> anyhow::Result<()> {
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(s.as_bytes())?;
            if let Some(p) = &perms {
                let _ = f.set_permissions(p.clone());
            }
            f.sync_all()?;
            crate::proc::rename(&tmp, &target)?;
            // make the rename itself durable
            if let Some(dir) = target.parent()
                && let Ok(d) = std::fs::File::open(dir) {
                    let _ = d.sync_all();
                }
            Ok(())
        })();
        if res.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        res
    }

    pub fn load(path: &std::path::Path) -> anyhow::Result<Project> {
        Self::load_with_notes(path).map(|(p, _)| p)
    }

    /// Load and validate, returning human-readable notes about anything
    /// that had to be repaired.
    pub fn load_with_notes(path: &std::path::Path) -> anyhow::Result<(Project, Vec<String>)> {
        let meta = std::fs::metadata(path)?;
        if !meta.is_file() || meta.len() > 64 * 1024 * 1024 {
            anyhow::bail!("not a CamTux project file");
        }
        Self::parse(&std::fs::read_to_string(path)?)
    }

    /// The same from the text of a project file.
    pub fn parse(s: &str) -> anyhow::Result<(Project, Vec<String>)> {
        // (the version first: a newer project may hold things this version
        // can't even read)
        let v: serde_json::Value = serde_json::from_str(s).map_err(|e| anyhow::anyhow!("The file is damaged, or it isn't a CamTux project ({e})."))?;
        let format = v["version"].as_u64().unwrap_or(1);
        let app = v["app"].as_str().unwrap_or("").to_string();
        if format > FORMAT as u64 {
            anyhow::bail!("It was made with a newer version of CamTux{}. Update CamTux to open it (Help › Check for updates).", if app.is_empty() { String::new() } else { format!(" ({app})") });
        }
        let mut p: Project = serde_json::from_value(v).map_err(|e| anyhow::anyhow!("The file is damaged, or it isn't a CamTux project ({e})."))?;
        p.version = FORMAT;
        p.app = env!("CARGO_PKG_VERSION").into();
        let notes = p.validate();
        Ok((p, notes))
    }

    /// Make a loaded (possibly hand-edited or hostile) project safe to use:
    /// clamp every number into range, drop unsafe media paths, give every
    /// object a unique id and remove overlapping clips from their track.
    pub fn validate(&mut self) -> Vec<String> {
        let mut notes = vec![];
        fn fin(v: f64, lo: f64, hi: f64, d: f64) -> f64 {
            if v.is_finite() { v.clamp(lo, hi) } else { d }
        }
        fn finf(v: f32, lo: f32, hi: f32, d: f32) -> f32 {
            if v.is_finite() { v.clamp(lo, hi) } else { d }
        }
        self.width = self.width.clamp(16, 7680) & !1;
        self.height = self.height.clamp(16, 4320) & !1;
        self.fps = self.fps.clamp(1, 120);
        let (w, h) = (self.width as f32, self.height as f32);
        for m in &mut self.media {
            m.duration = fin(m.duration, 0.01, 1e7, 1.0);
            m.width = m.width.min(16384);
            m.height = m.height.min(16384);
            // unsafe paths (URLs, playlists, relative paths) are kept so the
            // user can see and relink them, but every reader checks
            // media::is_safe_media_path before touching the file
            if let Some(log) = &m.cursor_log
                && (log.parent() != m.path.parent() || log.file_name().map(|n| n != "cursor.json").unwrap_or(true)) {
                    m.cursor_log = None;
                }
            if m.cursor_log.as_deref().is_some_and(crate::media::cursor_log_too_big) {
                notes.push(format!("{}: its cursor log is too large to read, so cursor effects, the editable cursor and click sounds are off for it", m.name()));
            }
            if m.cursor_layer && !m.cursor_log.as_ref().is_some_and(|l| l.exists()) && m.path.exists() {
                notes.push(format!("{}: its cursor was recorded separately and the cursor log (cursor.json next to the video) is missing, so no cursor will show", m.name()));
            }
        }
        // unique ids
        let mut seen = std::collections::HashSet::new();
        let mut max_id: Id = 0;
        let mut fresh = Vec::new();
        for m in &self.media {
            if !seen.insert(m.id) {
                fresh.push(m.id);
            }
            max_id = max_id.max(m.id);
        }
        for t in &self.tracks {
            seen.insert(t.id);
            max_id = max_id.max(t.id);
            for c in &t.clips {
                max_id = max_id.max(c.id).max(c.link).max(c.group);
            }
        }
        for z in &self.zooms {
            max_id = max_id.max(z.id);
        }
        for m in &self.markers {
            max_id = max_id.max(m.id);
        }
        self.next_id = max_id.saturating_add(1).min(u64::MAX / 2);
        if !fresh.is_empty() {
            // duplicate media ids: keep the first, drop the rest
            let mut kept = std::collections::HashSet::new();
            self.media.retain(|m| kept.insert(m.id));
        }
        let media_info: std::collections::HashMap<Id, (MediaKind, f64)> = self.media.iter().map(|m| (m.id, (m.kind, m.duration))).collect();
        let min_len = self.min_len();
        let mut dangling = 0;
        for t in &mut self.tracks {
            // clips pointing at media that isn't in the project are dropped
            let before = t.clips.len();
            t.clips.retain(|c| c.media_id().map(|id| media_info.contains_key(&id)).unwrap_or(true));
            dangling += before - t.clips.len();
        }
        if dangling > 0 {
            notes.push(format!("{dangling} clip(s) referred to media that isn't in the project and were removed."));
        }
        let mut clip_ids = std::collections::HashSet::new();
        let mut stray: Vec<Clip> = vec![];
        for ti in 0..self.tracks.len() {
            let mut clips = std::mem::take(&mut self.tracks[ti].clips);
            for c in &mut clips {
                if !clip_ids.insert(c.id) {
                    c.id = self.next_id;
                    self.next_id += 1;
                    clip_ids.insert(c.id);
                }
                c.start = fin(c.start, 0.0, 1e7, 0.0);
                c.duration = fin(c.duration, 0.01, 1e7, 1.0);
                c.src_in = fin(c.src_in, 0.0, 1e7, 0.0);
                c.speed = fin(c.speed, 0.1, 16.0, 1.0);
                if let Some((kind, dur)) = c.media_id().and_then(|id| media_info.get(&id))
                    && *kind != MediaKind::Image {
                        // start inside the media and don't run past its end
                        c.src_in = c.src_in.min((dur - min_len).max(0.0));
                        c.duration = c.duration.min(((dur - c.src_in) / c.speed).max(min_len));
                    }
                c.opacity = finf(c.opacity, 0.0, 1.0, 1.0);
                c.volume = finf(c.volume, 0.0, 4.0, 1.0);
                c.fade_in = finf(c.fade_in, 0.0, 60.0, 0.0);
                c.fade_out = finf(c.fade_out, 0.0, 60.0, 0.0);
                for x in std::iter::once(&mut c.xform).chain(c.end_xform.iter_mut()) {
                    x.cx = finf(x.cx, -4.0 * w, 5.0 * w, w / 2.0);
                    x.cy = finf(x.cy, -4.0 * h, 5.0 * h, h / 2.0);
                    x.scale = finf(x.scale, 0.01, 20.0, 1.0);
                    x.rotation = finf(x.rotation, -3600.0, 3600.0, 0.0);
                }
                for tr in [&mut c.trans_in, &mut c.trans_out].into_iter().flatten() {
                    tr.duration = finf(tr.duration, 0.01, 30.0, 0.5);
                }
                c.envelope.retain(|(t, g)| t.is_finite() && g.is_finite());
                for e in &mut c.envelope {
                    e.0 = e.0.clamp(0.0, 1e7);
                    e.1 = e.1.clamp(0.0, 2.0);
                }
                c.sort_envelope();
                let l = &mut c.look;
                l.brightness = finf(l.brightness, -1.0, 1.0, 0.0);
                l.contrast = finf(l.contrast, 0.0, 4.0, 1.0);
                l.saturation = finf(l.saturation, 0.0, 4.0, 1.0);
                l.temperature = finf(l.temperature, -1.0, 1.0, 0.0);
                l.vignette = finf(l.vignette, 0.0, 1.0, 0.0);
                l.corner = finf(l.corner, 0.0, 2000.0, 0.0);
                l.border = finf(l.border, 0.0, 200.0, 0.0);
                l.shadow = finf(l.shadow, 0.0, 400.0, 0.0);
                l.shadow_opacity = finf(l.shadow_opacity, 0.0, 1.0, 0.6);
                l.chroma_tolerance = finf(l.chroma_tolerance, 0.01, 1.0, 0.35);
                l.lut_mix = finf(l.lut_mix, 0.0, 1.0, 1.0);
                for v in &mut l.crop {
                    *v = finf(*v, 0.0, 16384.0, 0.0);
                }
                for v in &mut l.lift {
                    *v = finf(*v, -1.0, 1.0, 0.0);
                }
                for v in l.gamma.iter_mut().chain(l.gain.iter_mut()) {
                    *v = finf(*v, 0.05, 5.0, 1.0);
                }
                if let Some(lut) = &l.lut
                    && (!lut.is_absolute() || lut.extension().map(|e| !e.eq_ignore_ascii_case("cube")).unwrap_or(true)) {
                        l.lut = None;
                    }
                c.cursor.radius = finf(c.cursor.radius, 1.0, 500.0, 34.0);
                c.cursor.spot_dim = finf(c.cursor.spot_dim, 0.0, 1.0, 0.6);
                c.cursor.spot_radius = finf(c.cursor.spot_radius, 10.0, 2000.0, 170.0);
                c.cursor.mag_zoom = finf(c.cursor.mag_zoom, 1.0, 6.0, 2.0);
                c.cursor.mag_radius = finf(c.cursor.mag_radius, 10.0, 1000.0, 120.0);
                c.cursor.cursor_scale = finf(c.cursor.cursor_scale, 0.25, 8.0, 1.0);
                c.cursor.smoothing = finf(c.cursor.smoothing, 0.0, 2.0, 0.0);
                c.cursor.click_volume = finf(c.cursor.click_volume, 0.0, 2.0, 1.0);
                if let Some(b) = &mut c.behavior {
                    b.in_dur = finf(b.in_dur, 0.0, 30.0, 0.6);
                    b.out_dur = finf(b.out_dur, 0.0, 30.0, 0.5);
                    b.loop_secs = finf(b.loop_secs, 0.1, 60.0, 1.6);
                    b.intensity = finf(b.intensity, 0.1, 3.0, 1.0);
                }
                c.anims.truncate(500);
                let [s0, s1] = c.move_span.map(|v| finf(v, 0.0, 1.0, 0.0));
                c.move_span = if s1 > s0 { [s0, s1] } else { [0.0, 1.0] };
                for a in &mut c.anims {
                    a.start = fin(a.start, 0.0, 1e6, 0.0);
                    a.duration = fin(a.duration, 0.0, 600.0, 1.0);
                    a.phase = finf(a.phase, 0.0, 1.0, 0.0);
                    // a 0.7.4 cut arrow's norm is its ease at `phase`, which
                    // overshooting eases legitimately take above 1: keep it,
                    // but never a value that doesn't belong to the arrow
                    if a.norm != 0.0 {
                        let want = a.ease.apply(a.phase);
                        if !a.norm.is_finite() || (a.norm - want).abs() > 1e-3 {
                            a.norm = want;
                        }
                    }
                    if let Some(f) = &mut a.from {
                        f.scale = finf(f.scale, 0.01, 50.0, 1.0);
                        f.dx = finf(f.dx, -1e5, 1e5, 0.0);
                        f.dy = finf(f.dy, -1e5, 1e5, 0.0);
                        f.rot = finf(f.rot, -3600.0, 3600.0, 0.0);
                        f.opacity = finf(f.opacity, 0.0, 1.0, 1.0);
                    }
                    a.to.scale = finf(a.to.scale, 0.01, 50.0, 1.0);
                    a.to.dx = finf(a.to.dx, -1e5, 1e5, 0.0);
                    a.to.dy = finf(a.to.dy, -1e5, 1e5, 0.0);
                    a.to.rot = finf(a.to.rot, -3600.0, 3600.0, 0.0);
                    a.to.opacity = finf(a.to.opacity, 0.0, 1.0, 1.0);
                }
                upgrade_cut_arrows(&mut c.anims);
                match &mut c.content {
                    ClipContent::Text(t) => {
                        t.size = finf(t.size, 4.0, 600.0, 64.0);
                        t.padding = finf(t.padding, 0.0, 400.0, 18.0);
                        t.corner = finf(t.corner, 0.0, 400.0, 12.0);
                        t.typewriter = finf(t.typewriter, 0.0, 120.0, 0.0);
                        t.typed = finf(t.typed, 0.0, 1e6, 0.0);
                        t.wrap = finf(t.wrap, 0.0, 20000.0, 0.0);
                        // (captions made before long lines were broken)
                        if t.caption && t.wrap == 0.0 {
                            t.wrap = caption_wrap(self.width, c.xform.scale, t.padding);
                        }
                        t.tail = (finf(t.tail.0, -4.0, 4.0, -0.25), finf(t.tail.1, -4.0, 4.0, 1.1));
                        t.outline_width = finf(t.outline_width, 0.0, 60.0, 0.0);
                        if cut_text(&mut t.text) {
                            notes.push(format!("The text \"{}…\" was longer than a callout can be, so its end was left out.", t.text.chars().take(30).collect::<String>().replace('\n', " ")));
                        }
                    }
                    ClipContent::Shape(sh) => {
                        sh.w = finf(sh.w, 1.0, 20000.0, 100.0);
                        sh.h = finf(sh.h, 1.0, 20000.0, 100.0);
                        sh.stroke_width = finf(sh.stroke_width, 0.0, 400.0, 4.0);
                        sh.amount = finf(sh.amount, 0.0, 255.0, 10.0);
                    }
                    ClipContent::Media { .. } => {}
                }
            }
            clips.sort_by(|a, b| a.start.total_cmp(&b.start));
            let mut keep: Vec<Clip> = vec![];
            for c in clips {
                if keep.last().map(|l| c.start < l.end() - 1e-6).unwrap_or(false) {
                    stray.push(c);
                } else {
                    keep.push(c);
                }
            }
            self.tracks[ti].clips = keep;
        }
        let mut tids = std::collections::HashSet::new();
        for t in &mut self.tracks {
            if !tids.insert(t.id) {
                t.id = self.next_id;
                self.next_id += 1;
            }
        }
        if self.tracks.is_empty() {
            self.add_track();
        }
        // overlapping clips move to a free track instead of being lost
        if !stray.is_empty() {
            notes.push(format!("{} overlapping clip(s) were moved to another track.", stray.len()));
        }
        for c in stray {
            let n = self.tracks.len();
            self.place_clip(c, n);
        }
        for z in &mut self.zooms {
            z.time = fin(z.time, 0.0, 1e7, 0.0);
            z.ramp = finf(z.ramp, 0.0, 60.0, 0.5);
            z.scale = finf(z.scale, 1.0, 8.0, 1.0);
            z.cx = finf(z.cx, 0.0, w, w / 2.0);
            z.cy = finf(z.cy, 0.0, h, h / 2.0);
        }
        for m in &mut self.markers {
            m.time = fin(m.time, 0.0, 1e7, 0.0);
        }
        notes
    }
}
