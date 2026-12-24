//! Recording settings kept under a name: "Full HD, 60 fps, microphone".
//! Where recordings are saved isn't part of them.

use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Preset {
    pub(super) name: String,
    settings: RecordSettings,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct RecPresets {
    pub(super) list: Vec<Preset>,
    /// The one that was chosen last.
    last: Option<String>,
}

fn file() -> Option<PathBuf> {
    #[cfg(test)]
    return crate::extras::STATE_OVERRIDE.with(|o| o.borrow().clone()).map(|d| d.join("recording-presets.json"));
    #[cfg(not(test))]
    Some(dirs::data_dir()?.join("camtux").join("recording-presets.json"))
}

fn tidy(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect()
}

/// The same recording, wherever it is saved?
fn same(a: &RecordSettings, b: &RecordSettings) -> bool {
    RecordSettings { out_root: PathBuf::new(), ..a.clone() } == RecordSettings { out_root: PathBuf::new(), ..b.clone() }
}

impl RecPresets {
    pub(super) fn load() -> Self {
        let f = file().filter(|f| std::fs::metadata(f).is_ok_and(|m| m.len() < 1 << 20));
        let mut p: RecPresets = f.and_then(|f| std::fs::read_to_string(f).ok()).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        p.list.truncate(200);
        for x in &mut p.list {
            x.settings.fps = x.settings.fps.clamp(5, 120);
            x.settings.countdown = x.settings.countdown.min(10);
        }
        p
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

    /// Keep these settings under a name, in place of what had it.
    pub(super) fn keep(&mut self, name: &str, s: &RecordSettings) -> Result<(), String> {
        let p = Preset { name: tidy(name), settings: RecordSettings { out_root: PathBuf::new(), ..s.clone() } };
        self.last = Some(p.name.clone());
        match self.list.iter_mut().find(|o| o.name == p.name) {
            Some(o) => *o = p,
            None => self.list.push(p),
        }
        self.list.sort_by_key(|p| p.name.to_lowercase());
        self.save()
    }

    /// (False: another one has that name.)
    pub(super) fn rename(&mut self, old: &str, new: &str) -> Result<bool, String> {
        let new = tidy(new);
        if new.is_empty() || (new != old && self.list.iter().any(|p| p.name == new)) {
            return Ok(false);
        }
        if let Some(p) = self.list.iter_mut().find(|p| p.name == old) {
            p.name.clone_from(&new);
        }
        if self.last.as_deref() == Some(old) {
            self.last = Some(new);
        }
        self.list.sort_by_key(|p| p.name.to_lowercase());
        self.save().map(|()| true)
    }

    pub(super) fn remove(&mut self, name: &str) -> Result<(), String> {
        self.list.retain(|p| p.name != name);
        self.last = self.last.take().filter(|l| l != name);
        self.save()
    }

    /// Put its settings in place; the folder stays.
    pub(super) fn apply(&mut self, name: &str, s: &mut RecordSettings) -> bool {
        let Some(p) = self.list.iter().find(|p| p.name == name) else { return false };
        *s = RecordSettings { out_root: std::mem::take(&mut s.out_root), ..p.settings.clone() };
        self.last = Some(name.to_string());
        let _ = self.save();
        true
    }

    /// The one these settings are, or were before something was changed.
    pub(super) fn now(&self, s: &RecordSettings) -> Option<(&str, bool)> {
        let last = self.last.as_ref().and_then(|l| self.list.iter().find(|p| p.name == *l));
        match last.filter(|p| same(&p.settings, s)).or_else(|| self.list.iter().find(|p| same(&p.settings, s))) {
            Some(p) => Some((&p.name, false)),
            None => last.map(|p| (p.name.as_str(), true)),
        }
    }
}

/// A name that is being typed: for a new one, or for this one.
pub(super) struct Naming {
    of: Option<String>,
    name: String,
    fresh: bool,
}

impl App {
    fn presets_did(&mut self, r: Result<(), String>, what: String) {
        match r {
            Ok(()) => self.status = what,
            Err(e) => self.add_error(format!("The recording presets couldn't be saved: {e}")),
        }
    }

    /// The first row of the recording window.
    pub(super) fn presets_ui(&mut self, ui: &mut egui::Ui) {
        let now = self.rec_presets.now(&self.rec_settings).map(|(n, c)| (n.to_string(), c));
        let mut wear = None;
        ui.horizontal(|ui| {
            let some = !self.rec_presets.list.is_empty();
            let shown = match &now {
                Some((n, true)) => format!("{n} (changed)"),
                Some((n, false)) => n.clone(),
                None if some => "Choose…".into(),
                None => "None saved yet".into(),
            };
            ui.add_enabled_ui(some, |ui| {
                egui::ComboBox::from_id_salt("rec-preset").width(178.0).truncate().selected_text(shown).show_ui(ui, |ui| {
                    for p in &self.rec_presets.list {
                        if ui.selectable_label(now.as_ref().is_some_and(|n| n.0 == p.name), &p.name).clicked() {
                            wear = Some(p.name.clone());
                        }
                    }
                });
            });
            match &now {
                Some((n, changed)) => {
                    let n = n.clone();
                    ui.menu_button("⋯", |ui| {
                        ui.set_min_width(190.0);
                        if ui.add_enabled(*changed, egui::Button::new(format!("Update \"{n}\""))).on_hover_text("Keep the settings below under this name").clicked() {
                            let r = self.rec_presets.keep(&n, &self.rec_settings);
                            self.presets_did(r, format!("Updated the preset \"{n}\""));
                        }
                        if ui.add_enabled(*changed, egui::Button::new("Undo the changes")).clicked() {
                            wear = Some(n.clone());
                        }
                        if ui.button("Save as a new one…").clicked() {
                            self.rec_naming = Some(Naming { of: None, name: String::new(), fresh: true });
                        }
                        if ui.button("Rename…").clicked() {
                            self.rec_naming = Some(Naming { of: Some(n.clone()), name: n.clone(), fresh: true });
                        }
                        ui.separator();
                        if ui.button(RichText::new(format!("Delete \"{n}\"")).color(REC_RED)).clicked() {
                            let r = self.rec_presets.remove(&n);
                            self.presets_did(r, format!("Deleted the preset \"{n}\""));
                        }
                    })
                    .response
                    .on_hover_text("Update, rename or delete this preset, or save a new one");
                }
                None => {
                    if ui.button("Save…").on_hover_text("Keep the settings below under a name").clicked() {
                        self.rec_naming = Some(Naming { of: None, name: String::new(), fresh: true });
                    }
                }
            }
        });
        if let Some(mut n) = self.rec_naming.take() {
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut n.name).hint_text("Name, for example: Full HD 60 fps").desired_width(178.0));
                if std::mem::take(&mut n.fresh) {
                    r.request_focus();
                }
                let name = tidy(&n.name);
                let there = n.of.as_ref() != Some(&name) && self.rec_presets.list.iter().any(|p| p.name == name);
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let may = !name.is_empty() && !(there && n.of.is_some());
                let text = if n.of.is_some() { "Rename" } else if there { "Replace" } else { "Save" };
                let go = ui.add_enabled(may, egui::Button::new(text)).on_disabled_hover_text("Another preset has that name").clicked() || (enter && may);
                if go {
                    match &n.of {
                        Some(old) => {
                            let r = self.rec_presets.rename(old, &name).map(|_| ());
                            self.presets_did(r, format!("The preset is called \"{name}\" now"));
                        }
                        None => {
                            let r = self.rec_presets.keep(&name, &self.rec_settings);
                            self.presets_did(r, format!("Saved the preset \"{name}\""));
                        }
                    }
                } else if !ui.button("✕").clicked() {
                    self.rec_naming = Some(n);
                }
            });
        }
        if let Some(n) = wear {
            self.use_preset(&n);
        }
    }

    fn use_preset(&mut self, name: &str) {
        if self.rec_presets.apply(name, &mut self.rec_settings) {
            record::prepare(&self.rec_settings);
        }
    }

    /// Record › Start with: no window in between.
    pub(super) fn presets_menu(&mut self, ui: &mut egui::Ui) {
        if self.rec_presets.list.is_empty() {
            return;
        }
        let idle = matches!(self.rec_state, RecState::Idle) && !self.recording_busy();
        ui.add_enabled_ui(idle, |ui| {
            ui.menu_button("Start with a preset", |ui| {
                ui.set_min_width(180.0);
                let names: Vec<String> = self.rec_presets.list.iter().map(|p| p.name.clone()).collect();
                for n in names {
                    if ui.button(&n).clicked() {
                        self.use_preset(&n);
                        self.begin_recording();
                    }
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_made_changed_and_deleted() {
        let d = std::env::temp_dir().join(format!("camtux-recpre-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        crate::extras::STATE_OVERRIDE.with(|o| *o.borrow_mut() = Some(d.clone()));
        let mut p = RecPresets::load();
        let hd = RecordSettings { fps: 60, region: record::Region::Area(10, 20, 1920, 1080), system_audio: false, out_root: "/a".into(), ..Default::default() };
        let quiet = RecordSettings { mic: None, system_audio: false, out_root: "/a".into(), ..Default::default() };
        assert_eq!(p.now(&hd), None);
        p.keep("  Full HD\n 60 fps ", &hd).unwrap();
        p.keep("4K, no sound", &quiet).unwrap();
        // it is on the disk, and the folder isn't part of it
        let mut p = RecPresets::load();
        assert_eq!(p.list.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["4K, no sound", "Full HD 60 fps"]);
        assert!(!std::fs::read_to_string(d.join("recording-presets.json")).unwrap().contains("/a"));
        let mut s = RecordSettings { out_root: "/b".into(), ..Default::default() };
        assert!(p.apply("Full HD 60 fps", &mut s) && !p.apply("nothing", &mut s));
        assert_eq!(s, RecordSettings { out_root: "/b".into(), ..hd.clone() });
        assert_eq!(p.now(&s), Some(("Full HD 60 fps", false)));
        // changed, then kept
        s.fps = 30;
        assert_eq!(p.now(&s), Some(("Full HD 60 fps", true)));
        p.keep("Full HD 60 fps", &s).unwrap();
        assert_eq!((p.now(&s), p.list.len()), (Some(("Full HD 60 fps", false)), 2));
        assert_eq!(p.rename("Full HD 60 fps", "4K, no sound"), Ok(false));
        assert_eq!(p.rename("Full HD 60 fps", "Full HD"), Ok(true));
        assert_eq!(RecPresets::load().now(&s), Some(("Full HD", false)));
        // settings that happen to be another preset's are that one
        assert_eq!(p.now(&quiet), Some(("4K, no sound", false)));
        p.remove("Full HD").unwrap();
        assert_eq!(RecPresets::load().list.len(), 1);
        assert_eq!(p.now(&s), None);
        std::fs::write(d.join("recording-presets.json"), "not json").unwrap();
        assert!(RecPresets::load().list.is_empty());
        crate::extras::STATE_OVERRIDE.with(|o| *o.borrow_mut() = None);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
