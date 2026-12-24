//! Projects to begin others from: an intro, an outro, a logo in its corner,
//! and between them a place for the next video. What is recorded (or added)
//! next goes into that place, and what lay over it grows or shrinks along.
//!
//! A template is a folder of its own with the project and a copy of the files
//! it keeps, so it goes on working when the originals are gone.

use crate::app::{App, Pending};
use crate::model::*;
use eframe::egui::{self, RichText};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};

/// How long the place for the video is until there is one.
const ROOM: f64 = 5.0;

/// A stretch of time that gets another length: `a` to `b` becomes `len`.
#[derive(Clone, Copy)]
struct Stretch {
    a: f64,
    b: f64,
    len: f64,
}

impl Stretch {
    fn at(&self, t: f64) -> f64 {
        if t <= self.a {
            t
        } else if t >= self.b {
            t - (self.b - self.a) + self.len
        } else {
            self.a + (t - self.a) / (self.b - self.a) * self.len
        }
    }
    /// Lies over (nearly) all of it: a logo, music, a frame.
    fn covered(&self, c: &Clip) -> bool {
        c.end().min(self.b) - c.start.max(self.a) >= (self.b - self.a) * 0.8
    }
}

impl Project {
    /// Where a video goes that comes next, if this is still a template.
    pub fn slot(&self) -> Option<Id> {
        self.tracks.iter().flat_map(|t| &t.clips).find(|c| c.slot).map(|c| c.id)
    }

    fn stretch(&mut self, s: Stretch) {
        let lengths: std::collections::HashMap<Id, f64> = self.media.iter().filter(|m| m.kind != MediaKind::Image).map(|m| (m.id, m.duration)).collect();
        for c in self.tracks.iter_mut().flat_map(|t| &mut t.clips) {
            let (from, to) = (s.at(c.start), s.at(c.end()));
            // (sound and moving pictures: no longer than they are)
            let most = c.media_id().and_then(|m| lengths.get(&m)).map_or(f64::MAX, |d| (d - c.src_in) / c.speed.max(1e-6));
            c.start = from;
            c.duration = (to - from).min(most).max(0.05);
        }
        for z in &mut self.zooms {
            z.time = s.at(z.time);
        }
        for m in &mut self.markers {
            m.time = s.at(m.time);
        }
    }

    /// This project without the media in `drop`: in their place comes one
    /// spot for another video. What belonged to them (callouts, captions,
    /// zooms in that time) goes too; what lies over all of them stays.
    fn as_template(&self, drop: &BTreeSet<Id>) -> Project {
        let mut p = self.clone();
        let gone = |c: &Clip| c.media_id().is_some_and(|m| drop.contains(&m));
        let all = || self.tracks.iter().flat_map(|t| &t.clips).filter(|c| gone(c));
        let (a, b) = all().fold((f64::MAX, 0.0f64), |(a, b), c| (a.min(c.start), b.max(c.end())));
        if b > a {
            // (the lowest picture is the main one)
            let picture = |c: &Clip| !c.hide_video && c.media_id().and_then(|m| self.media(m)).is_some_and(|m| m.has_video());
            let ti = self.tracks.iter().position(|t| t.clips.iter().any(|c| gone(c) && picture(c))).or_else(|| self.tracks.iter().position(|t| t.clips.iter().any(gone))).unwrap_or(0);
            let s = Stretch { a, b, len: ROOM };
            for t in &mut p.tracks {
                t.clips.retain(|c| !gone(c) && (c.end() <= a + 1e-3 || c.start >= b - 1e-3 || s.covered(c) || (c.start < a - 1e-3 && c.media_id().is_some())));
            }
            p.zooms.retain(|z| z.time < a - 1e-3 || z.time > b + 1e-3);
            p.markers.retain(|m| m.time < a + 1e-3 || m.time > b - 1e-3);
            p.stretch(s);
            let size = (p.height as f32 * 0.06).min(p.width as f32 * 0.06).max(16.0).round();
            let mut c = p.make_clip(ClipContent::Text(TextAnn { text: "Your video goes here".into(), size, padding: size, corner: size * 0.4, background: [30, 74, 66, 235], ..Default::default() }), a, ROOM);
            c.slot = true;
            p.tracks[ti].clips.push(c);
            p.tracks[ti].sort();
        }
        let used: BTreeSet<Id> = p.tracks.iter().flat_map(|t| &t.clips).filter_map(|c| c.media_id()).collect();
        p.media.retain(|m| used.contains(&m.id));
        p.tracks.retain(|t| !t.clips.is_empty());
        if p.tracks.is_empty() {
            p.add_track();
        }
        p
    }

    /// Make the slot `len` seconds long and take its sign away: the start,
    /// and the track the picture goes on.
    pub fn open_slot(&mut self, len: f64) -> Option<(f64, usize)> {
        let (ti, ci) = self.find_clip(self.slot()?)?;
        let c = self.tracks[ti].clips.remove(ci);
        let s = Stretch { a: c.start, b: c.end(), len };
        self.stretch(s);
        // (one that was cut in two: the rest is only its sign)
        for t in &mut self.tracks {
            t.clips.retain(|c| !c.slot);
        }
        Some((c.start, ti))
    }
}

// ------------------------------------------------------------- the folder

fn folder() -> Option<PathBuf> {
    #[cfg(test)]
    let d = crate::extras::STATE_OVERRIDE.with(|o| o.borrow().clone())?.join("templates");
    #[cfg(not(test))]
    let d = dirs::data_dir()?.join("camtux").join("templates");
    std::fs::create_dir_all(&d).ok()?;
    Some(d)
}

fn project_in(dir: &Path) -> PathBuf {
    dir.join(format!("template.{PROJECT_EXT}"))
}

/// The templates there are, by name.
pub fn list() -> Vec<(String, PathBuf)> {
    let mut v: Vec<_> = folder().and_then(|d| std::fs::read_dir(d).ok()).into_iter().flatten().flatten().map(|e| e.path()).filter(|d| project_in(d).is_file()).filter_map(|d| Some((d.file_name()?.to_str()?.to_string(), project_in(&d)))).collect();
    v.sort_by_key(|x| x.0.to_lowercase());
    v
}

/// Put a template and copies of its files into a folder.
fn save(mut p: Project, dir: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut taken = BTreeSet::new();
    let mut bring = |f: &Path| -> anyhow::Result<PathBuf> {
        if f.parent() == Some(dir) {
            taken.insert(f.file_name().unwrap_or_default().to_string_lossy().to_lowercase());
            return Ok(f.to_path_buf());
        }
        let (stem, ext) = (f.file_stem().unwrap_or_default().to_string_lossy().to_string(), f.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default());
        // (never over a file that projects made from it may be using)
        let name = (1..).map(|n| if n == 1 { format!("{stem}{ext}") } else { format!("{stem} {n}{ext}") }).find(|n| !taken.contains(&n.to_lowercase()) && !dir.join(n).exists()).unwrap_or_default();
        taken.insert(name.to_lowercase());
        let to = dir.join(name);
        std::fs::copy(f, &to).map_err(|e| anyhow::anyhow!("{}: {e}", f.display()))?;
        Ok(to)
    };
    for m in &mut p.media {
        m.path = bring(&m.path)?;
        if let Some(l) = &m.cursor_log {
            m.cursor_log = bring(l).ok();
        }
    }
    for c in p.tracks.iter_mut().flat_map(|t| &mut t.clips) {
        if let Some(l) = &c.look.lut {
            c.look.lut = bring(l).ok();
        }
    }
    p.save(&project_in(dir))
}

/// The window that asks what to keep.
pub struct SaveAs {
    name: String,
    /// A file, its name, how large it is, and whether it stays.
    keep: Vec<(Id, String, u64, bool)>,
    busy: Option<Receiver<Result<String, String>>>,
}

impl App {
    pub fn template_dialog(&mut self) {
        if self.project.duration() <= 0.0 {
            self.status = "Put on the timeline first what every video is to have: an intro, a logo, an outro…".into();
            return;
        }
        let used = |id: Id| self.project.tracks.iter().flat_map(|t| &t.clips).any(|c| c.media_id() == Some(id));
        let keep = self
            .project
            .media
            .iter()
            .filter(|m| used(m.id))
            // (a recording is what changes from video to video)
            .map(|m| (m.id, m.name(), std::fs::metadata(&m.path).map_or(0, |x| x.len()), crate::record::Source::of(&m.path).is_none()))
            .collect();
        let name = self.path.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        self.template_save = Some(SaveAs { name, keep, busy: None });
    }

    pub fn template_window(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.template_save.take() else { return };
        if let Some(rx) = &d.busy {
            match rx.try_recv() {
                Ok(Ok(n)) => {
                    self.status = format!("Saved the template \"{n}\": File › New from template");
                    return;
                }
                Ok(Err(e)) => {
                    self.add_error(format!("The template could not be saved: {e}"));
                    return;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => return,
                Err(_) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
            }
        }
        let (mut open, mut go) = (true, false);
        egui::Window::new("Save as template").open(&mut open).collapsible(false).resizable(false).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
            ui.set_width(430.0);
            self.help_mark(ui, "7-export-save/templates");
            ui.add_enabled_ui(d.busy.is_none(), |ui| {
                ui.horizontal(|ui| {
                    ui.label("Name");
                    ui.add(egui::TextEdit::singleline(&mut d.name).hint_text("My weekly video").desired_width(ui.available_width()));
                });
                if !d.keep.is_empty() {
                    ui.add_space(6.0);
                    ui.label("Which files belong in every video?");
                    ui.label(RichText::new("Leave out what you recorded for this one: your next recording comes in its place. A logo or music that lies over it is made longer or shorter to fit.").weak().small());
                    egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        for (_, name, size, on) in &mut d.keep {
                            ui.horizontal(|ui| {
                                ui.checkbox(on, name.as_str());
                                ui.label(RichText::new(crate::pack::megabytes(*size)).weak().small());
                            });
                        }
                    });
                }
                ui.add_space(8.0);
                let there = list().iter().any(|t| t.0 == crate::library::clean_name(&d.name));
                ui.horizontal(|ui| {
                    if ui.add_enabled(!crate::library::clean_name(&d.name).is_empty(), crate::theme::primary(if there { "Replace the template" } else { "Save template" })).clicked() {
                        go = true;
                    }
                    if d.busy.is_some() {
                        ui.spinner();
                        ui.label("Copying its files…");
                    } else if there {
                        ui.label(RichText::new("There is one with this name").weak());
                    }
                });
            });
        });
        if go {
            let name = crate::library::clean_name(&d.name);
            let drop: BTreeSet<Id> = d.keep.iter().filter(|k| !k.3).map(|k| k.0).collect();
            let (p, dir) = (self.project.as_template(&drop), folder().map(|f| f.join(&name)));
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let r = dir.ok_or_else(|| anyhow::anyhow!("there is no folder for it")).and_then(|d| save(p, &d));
                let _ = tx.send(r.map(|()| name).map_err(|e| format!("{e:#}")));
            });
            d.busy = Some(rx);
        }
        if open || d.busy.is_some() {
            self.template_save = Some(d);
        }
    }

    /// File › New from template.
    pub fn template_menu(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let all = list();
        if all.is_empty() {
            ui.label(RichText::new("None yet. Make a project with what every video of yours has,\nthen choose File › Save as template.").weak());
            return;
        }
        for (n, f) in &all {
            if ui.button(n).clicked() {
                self.request(Pending::Template(f.clone()), ctx);
                ui.close();
            }
        }
        ui.separator();
        ui.menu_button("Remove a template", |ui| {
            for (n, f) in &all {
                if ui.button(n).on_hover_text("Projects you made from it keep working").clicked() {
                    // (its files stay: such projects use them)
                    match std::fs::remove_file(f) {
                        Ok(()) => self.status = format!("Removed the template \"{n}\""),
                        Err(e) => self.add_error(format!("The template could not be removed: {e}")),
                    }
                    ui.close();
                }
            }
        });
    }

    pub fn new_from_template(&mut self, f: &Path) {
        match Project::load(f) {
            Ok(p) => {
                self.reset_with(p, None);
                self.selected = self.project.slot();
                self.status = if self.project.slot().is_some() { "Record, or double-click a video in Media: it goes where the green sign is".into() } else { "A new project from your template".into() };
            }
            Err(e) => self.add_error(format!("This template can't be opened: {e}")),
        }
    }

    /// Put a video from Media where the template has room for it.
    pub fn put_in_slot(&mut self, media: Id) -> bool {
        let Some(m) = self.project.media(media).filter(|m| m.kind == MediaKind::Video).cloned() else { return false };
        let Some((at, ti)) = self.project.open_slot(m.duration) else { return false };
        let c = self.project.make_clip(ClipContent::Media { media_id: media }, at, m.duration);
        self.selected = Some(c.id);
        self.project.place_clip(c, ti);
        self.playhead = at;
        self.reveal = true;
        self.status = "Your video is in its place; the rest moved along".into();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn media(p: &mut Project, name: &str, kind: MediaKind, d: f64) -> Id {
        let id = p.new_id();
        p.media.push(MediaItem { id, path: name.into(), kind, duration: d, width: if kind == MediaKind::Audio { 0 } else { 1920 }, height: if kind == MediaKind::Audio { 0 } else { 1080 }, has_audio: kind == MediaKind::Audio, cursor_log: None, cursor_layer: false });
        id
    }
    fn put(p: &mut Project, ti: usize, c: ClipContent, at: f64, d: f64) -> Id {
        while p.tracks.len() <= ti {
            p.add_track();
        }
        let c = p.make_clip(c, at, d);
        let id = c.id;
        p.tracks[ti].clips.push(c);
        id
    }

    /// Intro 0–3, recording 3–63, outro 63–67; a logo over the recording,
    /// music under everything, a callout in the middle.
    fn show() -> (Project, Id, [Id; 5]) {
        let mut p = Project { tracks: vec![], ..Default::default() };
        let intro = media(&mut p, "intro.mp4", MediaKind::Video, 3.0);
        let rec = media(&mut p, "screen.mp4", MediaKind::Video, 60.0);
        let logo = media(&mut p, "logo.png", MediaKind::Image, 5.0);
        let music = media(&mut p, "music.mp3", MediaKind::Audio, 200.0);
        let m = |id| ClipContent::Media { media_id: id };
        let a = put(&mut p, 0, m(intro), 0.0, 3.0);
        put(&mut p, 0, m(rec), 3.0, 60.0);
        let end = put(&mut p, 0, ClipContent::Text(TextAnn { text: "Bye".into(), ..Default::default() }), 63.0, 4.0);
        let l = put(&mut p, 2, m(logo), 3.0, 60.0);
        let mu = put(&mut p, 1, m(music), 0.0, 67.0);
        let call = put(&mut p, 3, ClipContent::Text(TextAnn::default()), 20.0, 5.0);
        p.markers.push(Marker { id: 900, time: 30.0, name: "here".into() });
        p.markers.push(Marker { id: 901, time: 63.0, name: "end".into() });
        p.zooms.push(ZoomKey { id: 902, time: 25.0, ramp: 1.0, scale: 2.0, cx: 0.0, cy: 0.0, auto: false });
        (p, rec, [a, end, l, mu, call])
    }

    #[test]
    fn a_template_makes_room_and_fills_it() {
        let (p, rec, [intro, end, logo, music, call]) = show();
        let t = p.as_template(&[rec].into());
        let at = |p: &Project, id| p.clip(id).map(|c| (c.start, c.end())).unwrap();
        assert_eq!((at(&t, intro), at(&t, end), at(&t, logo), at(&t, music)), ((0.0, 3.0), (8.0, 12.0), (3.0, 8.0), (0.0, 12.0)));
        assert!(t.clip(call).is_none() && t.zooms.is_empty() && t.media.len() == 3);
        assert_eq!(t.markers.iter().map(|m| m.time).collect::<Vec<_>>(), [8.0]);
        let s = t.clip(t.slot().unwrap()).unwrap();
        assert_eq!((s.start, s.end(), t.find_clip(s.id).unwrap().0), (3.0, 8.0, 0));
        // the next video is longer than the music
        let mut n = t.clone();
        assert_eq!(n.open_slot(300.0), Some((3.0, 0)));
        assert!(n.slot().is_none());
        assert_eq!((at(&n, intro), at(&n, end), at(&n, logo), at(&n, music)), ((0.0, 3.0), (303.0, 307.0), (3.0, 303.0), (0.0, 200.0)));
        // nothing left out: just the project
        assert_eq!(p.as_template(&BTreeSet::new()).tracks, p.tracks);
    }

    #[test]
    fn templates_are_kept_with_their_files() {
        let d = std::env::temp_dir().join(format!("camtux-templates-{}", std::process::id()));
        crate::extras::STATE_OVERRIDE.with(|s| *s.borrow_mut() = Some(d.clone()));
        std::fs::create_dir_all(d.join("a")).unwrap();
        std::fs::create_dir_all(d.join("b")).unwrap();
        let mut p = Project::default();
        for (n, f) in ["a/logo.png", "b/logo.png"].iter().enumerate() {
            let f = d.join(f);
            std::fs::write(&f, vec![n as u8; 10]).unwrap();
            let id = media(&mut p, f.to_str().unwrap(), MediaKind::Image, 5.0);
            put(&mut p, n, ClipContent::Media { media_id: id }, 0.0, 5.0);
        }
        let dir = folder().unwrap().join("Weekly");
        save(p.clone(), &dir).unwrap();
        // the originals go; the template doesn't mind
        std::fs::remove_dir_all(d.join("a")).unwrap();
        std::fs::remove_dir_all(d.join("b")).unwrap();
        let l = list();
        assert_eq!(l[0].0, "Weekly");
        let q = Project::load(&l[0].1).unwrap();
        let bytes: Vec<_> = q.media.iter().map(|m| std::fs::read(&m.path).unwrap()[0]).collect();
        assert_eq!(bytes, [0, 1]);
        // saved again from a project made of it: no second copies
        save(q, &dir).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
