//! Settings kept under a name: of recordings ("Full HD, 60 fps, microphone")
//! and of exports ("For the school website").

use super::*;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

/// What can be kept.
pub(super) trait Keep: Clone + PartialEq + Serialize + DeserializeOwned {
    const FILE: &'static str;
    /// Without what belongs to one time only, like the folder.
    fn bare(&self) -> Self;
    /// Does CamTux bring one of that name?
    fn brought(_name: &str) -> bool {
        false
    }
    /// Nothing out of bounds, whatever is in the file.
    fn tidy(&mut self) {}
    /// Put it on; what isn't part of it stays.
    fn put_on(&self, to: &mut Self);
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Preset<T> {
    pub(super) name: String,
    settings: T,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, bound(deserialize = "T: DeserializeOwned"))]
pub(super) struct Presets<T> {
    pub(super) list: Vec<Preset<T>>,
    /// The one that was chosen last.
    last: Option<String>,
}

impl<T> Default for Presets<T> {
    fn default() -> Self {
        Self { list: vec![], last: None }
    }
}

fn file(name: &str) -> Option<PathBuf> {
    #[cfg(test)]
    return crate::extras::STATE_OVERRIDE.with(|o| o.borrow().clone()).map(|d| d.join(name));
    #[cfg(not(test))]
    Some(dirs::data_dir()?.join("camtux").join(name))
}

fn tidy(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect()
}

impl<T: Keep> Presets<T> {
    pub(super) fn load() -> Self {
        let f = file(T::FILE).filter(|f| std::fs::metadata(f).is_ok_and(|m| m.len() < 1 << 20));
        let text = f.as_ref().and_then(|f| std::fs::read_to_string(f).ok());
        let all: Option<serde_json::Value> = text.as_ref().and_then(|s| serde_json::from_str(s).ok());
        // (one that can't be read doesn't take the others with it)
        let list = all.as_ref().and_then(|v| v["list"].as_array());
        let good: Vec<Preset<T>> = list.into_iter().flatten().filter_map(|v| serde_json::from_value(v.clone()).ok()).collect();
        if let (Some(f), Some(_)) = (&f, &text)
            && list.is_none_or(|l| l.len() != good.len())
        {
            let _ = std::fs::copy(f, f.with_extension("json.unreadable"));
        }
        let mut p = Self { list: good, last: all.as_ref().and_then(|v| v["last"].as_str()).map(str::to_string) };
        p.list.truncate(200);
        p.list.iter_mut().for_each(|x| x.settings.tidy());
        p
    }

    fn save(&self) -> Result<(), String> {
        let f = file(T::FILE).ok_or("there is no folder for it")?;
        if let Some(d) = f.parent() {
            std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
        }
        let tmp = f.with_extension("json.part");
        std::fs::write(&tmp, serde_json::to_string_pretty(self).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        crate::proc::rename(&tmp, &f).map_err(|e| e.to_string())
    }

    /// Keep these settings under a name, in place of what had it.
    pub(super) fn keep(&mut self, name: &str, s: &T) -> Result<(), String> {
        let p = Preset { name: tidy(name), settings: s.bare() };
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
        if new.is_empty() || !self.list.iter().any(|p| p.name == old) || (new != old && self.list.iter().any(|p| p.name == new)) {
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

    pub(super) fn apply(&mut self, name: &str, s: &mut T) -> bool {
        let Some(p) = self.list.iter().find(|p| p.name == name) else { return false };
        p.settings.put_on(s);
        self.last = Some(name.to_string());
        let _ = self.save();
        true
    }

    /// The one these settings are, or were before something was changed.
    pub(super) fn now(&self, s: &T) -> Option<(&str, bool)> {
        let last = self.last.as_ref().and_then(|l| self.list.iter().find(|p| p.name == *l));
        match last.filter(|p| p.settings.bare() == s.bare()).or_else(|| self.list.iter().find(|p| p.settings.bare() == s.bare())) {
            Some(p) => Some((&p.name, false)),
            None => last.map(|p| (p.name.as_str(), true)),
        }
    }
    /// None of them any more.
    pub(super) fn leave(&mut self) {
        if self.last.take().is_some() {
            let _ = self.save();
        }
    }
}

impl Keep for RecordSettings {
    const FILE: &'static str = "recording-presets.json";
    fn bare(&self) -> Self {
        RecordSettings { out_root: PathBuf::new(), ..self.clone() }
    }
    fn tidy(&mut self) {
        self.fps = self.fps.clamp(5, 120);
        self.countdown = self.countdown.min(10);
    }
    fn put_on(&self, to: &mut Self) {
        *to = RecordSettings { out_root: std::mem::take(&mut to.out_root), ..self.clone() };
    }
}

impl Keep for ExportDialog {
    fn brought(name: &str) -> bool {
        // (a project with nothing but sound doesn't show them)
        crate::export::Preset::ALL.iter().any(|p| p.label().eq_ignore_ascii_case(name))
    }
    const FILE: &'static str = "export-presets.json";
    fn bare(&self) -> Self {
        ExportDialog { only_range: false, by_markers: false, others: vec![], from: None, ..self.clone() }
    }
    fn tidy(&mut self) {
        if let Some(p) = self.preset.take() {
            *self = self.made_for(p);
        }
        self.kind = self.kind.min(EXPORT_KINDS.len() - 1);
        self.crf = self.crf.clamp(14, 32);
        self.kbps = self.kbps.clamp(32, 320);
        self.gif_fps = self.gif_fps.clamp(1, 30);
        let part = |v: f32, or: f32| if v.is_finite() { v.clamp(0.1, 1.0) } else { or };
        (self.scale, self.gif_scale) = (part(self.scale, 1.0), part(self.gif_scale, 0.5));
        self.lufs = if self.lufs.is_finite() { self.lufs.clamp(-40.0, -5.0) } else { -14.0 };
        self.short = self.short.map(|s| s.clamp(120, 4320));
        self.fit_mb = self.fit_mb.min(100_000);
    }
    fn put_on(&self, to: &mut Self) {
        let was = std::mem::replace(to, self.clone());
        (to.only_range, to.by_markers, to.others) = (was.only_range, was.by_markers, was.others);
    }
}

/// A name that is being typed: for a new one, or for this one.
pub(super) struct Naming {
    of: Option<String>,
    name: String,
    fresh: bool,
}

/// What came of a row of presets.
#[derive(Default)]
pub(super) struct Row {
    /// Put this one on.
    pub(super) wear: Option<String>,
    /// One of the others was chosen: which.
    pub(super) other: Option<usize>,
    /// What to tell.
    pub(super) said: Option<Result<String, String>>,
}

/// To choose one, and to make, change, rename and delete them. `others` are
/// what CamTux brings itself: name, and whether it is that one now (or was,
/// before something was changed).
pub(super) fn row<T: Keep>(ui: &mut egui::Ui, id: &str, kept: &mut Presets<T>, naming: &mut Option<Naming>, set: &T, (others, other_changed): (&[(&str, bool)], bool), example: &str) -> Row {
    let mut row = Row::default();
    let told = |r: Result<(), String>, what: String| Some(r.map(|()| what));
    let now = kept.now(set).map(|(n, c)| (n.to_string(), c));
    let other = others.iter().position(|o| o.1);
    let new = || Some(Naming { of: None, name: String::new(), fresh: true });
    ui.horizontal(|ui| {
        let some = !kept.list.is_empty() || !others.is_empty();
        let shown = match (&now, other) {
            (Some((n, true)), _) => format!("{n} (changed)"),
            (Some((n, false)), _) => n.clone(),
            (None, Some(i)) if other_changed => format!("{} (changed)", others[i].0),
            (None, Some(i)) => others[i].0.into(),
            (None, None) if some => "Choose…".into(),
            (None, None) => "None saved yet".into(),
        };
        ui.add_enabled_ui(some, |ui| {
            egui::ComboBox::from_id_salt(id).width(178.0).height(420.0).truncate().selected_text(shown).show_ui(ui, |ui| {
                for (i, o) in others.iter().enumerate() {
                    if ui.selectable_label(now.is_none() && other == Some(i), o.0).clicked() {
                        row.other = Some(i);
                    }
                }
                if !others.is_empty() && !kept.list.is_empty() {
                    ui.separator();
                }
                for p in &kept.list {
                    if ui.selectable_label(now.as_ref().is_some_and(|n| n.0 == p.name), &p.name).clicked() {
                        row.wear = Some(p.name.clone());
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
                        row.said = told(kept.keep(&n, set), format!("Updated the preset \"{n}\""));
                    }
                    if ui.add_enabled(*changed, egui::Button::new("Undo the changes")).clicked() {
                        row.wear = Some(n.clone());
                    }
                    if ui.button("Save as a new one…").clicked() {
                        *naming = new();
                    }
                    if ui.button("Rename…").clicked() {
                        *naming = Some(Naming { of: Some(n.clone()), name: n.clone(), fresh: true });
                    }
                    ui.separator();
                    // (there is no way back: a second click)
                    ui.menu_button(RichText::new(format!("Delete \"{n}\"")).color(REC_RED), |ui| {
                        if ui.button("Yes, delete it").clicked() {
                            row.said = told(kept.remove(&n), format!("Deleted the preset \"{n}\""));
                        }
                    });
                })
                .response
                .on_hover_text("Update, rename or delete this preset, or save a new one");
            }
            None => {
                if ui.button("Save…").on_hover_text("Keep the settings below under a name").clicked() {
                    *naming = new();
                }
            }
        }
    });
    // (another one was chosen, or it was deleted: its name isn't being changed
    // any more)
    let now = kept.now(set).map(|n| n.0.to_string());
    if let Some(mut n) = naming.take().filter(|n| n.of.is_none() || n.of == now) {
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut n.name).hint_text(format!("Name, for example: {example}")).desired_width(178.0));
            if std::mem::take(&mut n.fresh) {
                r.request_focus();
            }
            let name = tidy(&n.name);
            let there = n.of.as_ref() != Some(&name) && kept.list.iter().any(|p| p.name == name);
            // (two of the same name in one list would be a riddle)
            let brought = T::brought(&name) || others.iter().any(|o| o.0.eq_ignore_ascii_case(&name));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let may = !name.is_empty() && !brought && !(there && n.of.is_some());
            let text = if n.of.is_some() { "Rename" } else if there { "Replace" } else { "Save" };
            let go = ui.add_enabled(may, egui::Button::new(text)).on_disabled_hover_text(if name.is_empty() { "Type a name first" } else { "Another preset has that name" }).clicked() || (enter && may);
            if go {
                row.said = match &n.of {
                    Some(old) => told(kept.rename(old, &name).and_then(|done| if done { Ok(()) } else { Err("it can't have that name".into()) }), format!("The preset is called \"{name}\" now")),
                    None => told(kept.keep(&name, set), format!("Saved the preset \"{name}\"")),
                };
            } else if !ui.button("✕").clicked() {
                *naming = Some(n);
            }
        });
    }
    row
}

impl App {
    pub(super) fn presets_said(&mut self, r: Option<Result<String, String>>) {
        match r {
            Some(Ok(what)) => self.status = what,
            Some(Err(e)) => self.add_error(format!("The presets couldn't be saved: {e}")),
            None => {}
        }
    }

    /// The first row of the recording window.
    pub(super) fn presets_ui(&mut self, ui: &mut egui::Ui) {
        // (a window is gone tomorrow: its place is what can be kept)
        let set = if self.rec_window.is_some() { self.to_record() } else { self.rec_settings.clone() };
        let mut r = row(ui, "rec-preset", &mut self.rec_presets, &mut self.rec_naming, &set, (&[], false), "Full HD 60 fps");
        if let Some(Ok(what)) = &mut r.said
            && self.rec_window.is_some()
            && !what.starts_with("Deleted")
        {
            what.push_str(". It keeps the place of the window, not the window itself");
        }
        self.presets_said(r.said);
        if let Some(n) = r.wear {
            self.use_preset(&n);
        }
    }

    pub(super) fn use_preset(&mut self, name: &str) {
        if self.rec_presets.apply(name, &mut self.rec_settings) {
            // (it says what is recorded)
            self.rec_window = None;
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
        let mut p = Presets::<RecordSettings>::load();
        let hd = RecordSettings { fps: 60, region: record::Region::Area(10, 20, 1920, 1080), system_audio: false, out_root: "/a".into(), ..Default::default() };
        let quiet = RecordSettings { mic: None, system_audio: false, out_root: "/a".into(), ..Default::default() };
        assert_eq!(p.now(&hd), None);
        p.keep("  Full HD\n 60 fps ", &hd).unwrap();
        p.keep("4K, no sound", &quiet).unwrap();
        // it is on the disk, and the folder isn't part of it
        let mut p = Presets::<RecordSettings>::load();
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
        assert_eq!(Presets::<RecordSettings>::load().now(&s), Some(("Full HD", false)));
        // settings that happen to be another preset's are that one
        assert_eq!(p.now(&quiet), Some(("4K, no sound", false)));
        p.remove("Full HD").unwrap();
        assert_eq!(Presets::<RecordSettings>::load().list.len(), 1);
        assert_eq!(p.now(&s), None);
        // one damaged entry: the others stay, and the file is kept aside
        let f = d.join("recording-presets.json");
        let mut v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&f).unwrap()).unwrap();
        v["list"].as_array_mut().unwrap().insert(0, serde_json::json!({ "name": "bad", "settings": { "fps": "many" } }));
        std::fs::write(&f, v.to_string()).unwrap();
        assert_eq!(Presets::<RecordSettings>::load().list.len(), 1);
        assert!(std::fs::read_to_string(d.join("recording-presets.json.unreadable")).unwrap().contains("many"));
        std::fs::write(d.join("recording-presets.json"), "not json").unwrap();
        assert!(Presets::<RecordSettings>::load().list.is_empty());
        crate::extras::STATE_OVERRIDE.with(|o| *o.borrow_mut() = None);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
