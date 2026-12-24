//! Looks for texts, saved under a name: the font, colours, padding, corners
//! and shape of a callout, a caption or a keycap. One of them can be the look
//! that new ones get.

use crate::app::{ACCENT, App};
use crate::model::*;
use eframe::egui::{self, RichText};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum For {
    Callouts,
    Captions,
    Keys,
}

impl For {
    pub fn of(t: &TextAnn) -> For {
        match t {
            t if t.keycaps => For::Keys,
            t if t.caption => For::Captions,
            _ => For::Callouts,
        }
    }
    fn name(self) -> &'static str {
        match self {
            For::Callouts => "callouts",
            For::Captions => "captions",
            For::Keys => "keys",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Style {
    pub name: String,
    /// How high the picture was it was made for: sizes go along.
    height: u32,
    look: TextAnn,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Styles {
    pub list: Vec<Style>,
    /// The ones new texts get, by name.
    new: Vec<(For, String)>,
}

fn file() -> Option<PathBuf> {
    #[cfg(test)]
    return crate::extras::STATE_OVERRIDE.with(|o| o.borrow().clone()).map(|d| d.join("styles.json"));
    #[cfg(not(test))]
    Some(dirs::data_dir()?.join("camtux").join("styles.json"))
}

/// Give `t` this look; `k`: how much larger this picture is than the one the
/// look was made in.
fn put_on(look: &TextAnn, k: f32, t: &mut TextAnn) {
    let was = t.clone();
    *t = TextAnn {
        size: (look.size * k).clamp(6.0, 600.0),
        padding: look.padding * k,
        corner: look.corner * k,
        outline_width: look.outline_width * k,
        // what it says and how it comes stays its own
        text: was.text,
        wrap: was.wrap,
        typewriter: was.typewriter,
        typed: was.typed,
        caption: was.caption,
        keycaps: was.keycaps,
        tail: if was.style == look.style { was.tail } else { look.tail },
        ..look.clone()
    };
}

impl Styles {
    pub fn load() -> Self {
        let f = file().filter(|f| std::fs::metadata(f).is_ok_and(|m| m.len() < 4 << 20));
        let mut s: Styles = f.and_then(|f| std::fs::read_to_string(f).ok()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        s.list.truncate(500);
        s.list.retain(|s| s.height >= 16 && [s.look.size, s.look.padding, s.look.corner, s.look.outline_width].iter().all(|v| v.is_finite()));
        s
    }

    fn save(&self) -> Result<(), String> {
        let f = file().ok_or("there is no folder for it")?;
        if let Some(d) = f.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let tmp = f.with_extension("json.part");
        std::fs::write(&tmp, serde_json::to_string_pretty(self).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        crate::proc::rename(&tmp, &f).map_err(|e| e.to_string())
    }

    /// Keep a look under a name (in place of one that had it).
    pub fn keep(&mut self, name: &str, t: &TextAnn, height: u32) -> Result<(), String> {
        let s = Style { name: name.trim().chars().take(60).collect(), height, look: TextAnn { text: String::new(), typewriter: 0.0, typed: 0.0, ..t.clone() } };
        match self.list.iter_mut().find(|o| o.name == s.name) {
            Some(o) => *o = s,
            None => self.list.push(s),
        }
        self.list.sort_by_key(|s| s.name.to_lowercase());
        self.save()
    }

    pub fn remove(&mut self, name: &str) -> Result<(), String> {
        self.list.retain(|s| s.name != name);
        self.new.retain(|n| n.1 != name);
        self.save()
    }

    pub fn apply(&self, name: &str, height: u32, t: &mut TextAnn) {
        if let Some(s) = self.list.iter().find(|s| s.name == name) {
            put_on(&s.look, height as f32 / s.height as f32, t);
        }
    }

    pub fn new_ones(&self, f: For) -> Option<&str> {
        self.new.iter().find(|n| n.0 == f).map(|n| n.1.as_str())
    }

    /// New callouts (captions, keys) get this look, or their usual one.
    pub fn use_for_new(&mut self, f: For, name: Option<&str>) -> Result<(), String> {
        self.new.retain(|n| n.0 != f);
        self.new.extend(name.map(|n| (f, n.to_string())));
        self.save()
    }

    /// The look a new text is to have.
    pub fn for_new(&self, p: &Project, c: &mut Clip) {
        let scale = c.xform.scale;
        if let ClipContent::Text(t) = &mut c.content
            && let Some(n) = self.new_ones(For::of(t))
        {
            self.apply(n, p.height, t);
            if t.caption && t.wrap > 0.0 {
                t.wrap = caption_wrap(p.width, scale, t.padding);
            }
        }
    }
}

impl App {
    fn styles_did(&mut self, r: Result<(), String>, ok: String) {
        match r {
            Ok(()) => self.status = ok,
            Err(e) => self.add_error(format!("Your styles could not be saved: {e}")),
        }
    }

    /// The callout that was just added gets the look the user chose for new
    /// ones.
    pub fn usual_look(&mut self) {
        if let Some(c) = self.selected.and_then(|id| self.project.clip(id)).cloned() {
            let mut c = c;
            self.styles.for_new(&self.project, &mut c);
            if let Some(o) = self.project.clip_mut(c.id) {
                *o = c;
            }
        }
    }

    /// The part of Properties about the look of a text.
    pub fn style_ui(&mut self, ui: &mut egui::Ui, id: Id) {
        let Some(ClipContent::Text(t)) = self.project.clip(id).map(|c| c.content.clone()) else { return };
        let (kind, h) = (For::of(&t), self.project.height);
        // (which one it has now)
        let mut on: Option<String> = None;
        for s in &self.styles.list {
            let mut x = t.clone();
            put_on(&s.look, h as f32 / s.height as f32, &mut x);
            if x == t {
                on = Some(s.name.clone());
                break;
            }
        }
        crate::theme::section(ui, "Style");
        let mut wear = None;
        let mut asked = false;
        ui.horizontal(|ui| {
            let shown = on.clone().unwrap_or_else(|| if self.styles.list.is_empty() { "None saved yet".into() } else { "Choose…".into() });
            ui.add_enabled_ui(!self.styles.list.is_empty(), |ui| {
                egui::ComboBox::from_id_salt("my-styles").width(150.0).selected_text(shown).show_ui(ui, |ui| {
                    for s in &self.styles.list {
                        if ui.selectable_label(on.as_ref() == Some(&s.name), &s.name).clicked() {
                            wear = Some(s.name.clone());
                        }
                    }
                });
            });
            if ui.button("Save…").on_hover_text("Keep this font, size, these colours, padding, corners and shape under a name").clicked() {
                self.style_name = Some(on.clone().unwrap_or_default());
                asked = true;
            }
            if let Some(n) = &on
                && ui.button("🗑").on_hover_text(format!("Forget \"{n}\". Texts that have this look keep it.")).clicked()
            {
                let r = self.styles.remove(n);
                self.styles_did(r, format!("\"{n}\" is no longer in your styles"));
            }
        });
        if let Some(mut n) = self.style_name.take() {
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut n).hint_text("Name").desired_width(ui.available_width() - 130.0));
                if asked {
                    r.request_focus();
                }
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let there = self.styles.list.iter().any(|s| s.name == n.trim());
                let go = ui.add_enabled(!n.trim().is_empty(), egui::Button::new(if there { "Replace" } else { "Save" })).clicked() || (enter && !n.trim().is_empty());
                let no = ui.button("✕").clicked();
                if go {
                    let r = self.styles.keep(&n, &t, h);
                    self.styles_did(r, format!("Saved \"{}\" in your styles", n.trim()));
                } else if !no {
                    self.style_name = Some(n);
                }
            });
        }
        if let Some(n) = &on {
            let mut new = self.styles.new_ones(kind) == Some(n);
            if ui.checkbox(&mut new, format!("New {} look like this", kind.name())).changed() {
                let r = self.styles.use_for_new(kind, new.then_some(n));
                self.styles_did(r, if new { format!("New {} get \"{n}\"", kind.name()) } else { format!("New {} have their usual look again", kind.name()) });
            }
        }
        // captions and keys come by the dozen
        let others = self.others_like(id).len();
        if kind != For::Callouts && others > 0 && ui.button(RichText::new(format!("Give all {} {} this look", others + 1, kind.name())).color(ACCENT)).on_hover_text("Also their place in the picture").clicked() {
            self.same_look(id);
        }
        if let Some(n) = wear {
            let w = self.project.width;
            if let Some(c) = self.project.clip_mut(id) {
                let scale = c.xform.scale;
                if let ClipContent::Text(t) = &mut c.content {
                    self.styles.apply(&n, h, t);
                    if t.caption && t.wrap > 0.0 {
                        t.wrap = caption_wrap(w, scale, t.padding);
                    }
                }
            }
        }
    }

    /// The other captions (keys), on tracks that aren't locked.
    fn others_like(&self, id: Id) -> Vec<Id> {
        let kind = |c: &Clip| if let ClipContent::Text(t) = &c.content { Some(For::of(t)) } else { None };
        let Some(k) = self.project.clip(id).and_then(kind) else { return vec![] };
        self.project.tracks.iter().filter(|t| !t.locked).flat_map(|t| &t.clips).filter(|c| c.id != id && kind(c) == Some(k)).map(|c| c.id).collect()
    }

    fn same_look(&mut self, id: Id) {
        let Some(c) = self.project.clip(id).cloned() else { return };
        let ClipContent::Text(look) = &c.content else { return };
        let all = self.others_like(id);
        for o in &all {
            if let Some(o) = self.project.clip_mut(*o)
                && let ClipContent::Text(t) = &mut o.content
            {
                put_on(look, 1.0, t);
                t.wrap = look.wrap;
                (o.xform, o.opacity, o.behavior) = (c.xform, c.opacity, c.behavior);
            }
        }
        self.status = format!("{} look like this one now", all.len() + 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_are_kept_and_put_on() {
        let d = std::env::temp_dir().join(format!("camtux-styles-{}", std::process::id()));
        crate::extras::STATE_OVERRIDE.with(|s| *s.borrow_mut() = Some(d.clone()));
        let mut s = Styles::load();
        let look = TextAnn { text: "secret".into(), size: 40.0, color: [1, 2, 3, 255], padding: 10.0, corner: 6.0, style: BoxStyle::Pill, ..Default::default() };
        s.keep(" Mine ", &look, 1080).unwrap();
        s.use_for_new(For::Captions, Some("Mine")).unwrap();
        let s = Styles::load();
        assert!(!std::fs::read_to_string(d.join("styles.json")).unwrap().contains("secret"));
        // twice as large a picture: twice as large
        let mut p = Project { width: 3840, height: 2160, ..Default::default() };
        let mut c = p.make_clip(ClipContent::Text(TextAnn { text: "hi".into(), caption: true, wrap: 100.0, typewriter: 2.0, ..Default::default() }), 0.0, 2.0);
        s.for_new(&p, &mut c);
        let ClipContent::Text(t) = &c.content else { panic!() };
        assert_eq!((t.text.as_str(), t.size, t.padding, t.corner, t.color, t.style, t.caption, t.typewriter), ("hi", 80.0, 20.0, 12.0, [1, 2, 3, 255], BoxStyle::Pill, true, 2.0));
        assert!(t.wrap > 3000.0);
        // a callout keeps its usual look
        let mut c = p.make_clip(ClipContent::Text(TextAnn::default()), 0.0, 2.0);
        let was = c.clone();
        s.for_new(&p, &mut c);
        assert_eq!(c, was);
        let mut s = s;
        s.remove("Mine").unwrap();
        assert_eq!(Styles::load(), Styles::default());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
