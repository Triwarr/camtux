//! The settings of CamTux itself: where its files go, how often it saves by
//! itself, and what the keys do.

use super::*;
use crate::keymap::{self, Bind};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page {
    General,
    Keys,
}

/// Seconds between two autosaves.
pub const EVERY: std::ops::RangeInclusive<u64> = 5..=300;

/// A key that is being chosen.
pub(super) struct Choosing {
    id: &'static str,
    /// What was pressed, and what has that key now.
    taken: Option<(Bind, &'static keymap::Action)>,
    no: Option<&'static str>,
}

fn size(bytes: u64) -> String {
    match bytes as f64 / 1e6 {
        m if m >= 1000.0 => format!("{:.1} GB", m / 1000.0),
        m => format!("{m:.0} MB"),
    }
}

/// How much is in the cache, counted on the side.
#[derive(Default)]
pub(super) struct CacheSize {
    bytes: Option<u64>,
    rx: Option<Receiver<(u64, Option<u64>)>>,
    /// They are being deleted: nobody opens one now.
    pub(super) deleting: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl App {
    pub fn autosave_secs(&self) -> u64 {
        match self.autosave_every {
            0 => crate::extras::AUTOSAVE_SECS,
            s => s.clamp(*EVERY.start(), *EVERY.end()),
        }
    }

    pub(super) fn settings_window(&mut self, ctx: &egui::Context) {
        let Some(page) = self.settings else {
            self.cache_size = CacheSize { deleting: self.cache_size.deleting.clone(), ..Default::default() };
            return;
        };
        if page != Page::Keys {
            self.choosing = None;
        }
        let mut open = true;
        let mut next = page;
        egui::Window::new("Settings").open(&mut open).collapsible(false).resizable(false).pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
            ui.set_width(520.0);
            ui.horizontal(|ui| {
                ui.selectable_value(&mut next, Page::General, "General");
                ui.selectable_value(&mut next, Page::Keys, "Keyboard shortcuts");
                self.help_mark(ui, "8-help/settings");
                if page == Page::Keys {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.add_enabled(!keymap::chosen().is_empty(), egui::Button::new("All as they were")).clicked() {
                            keymap::set(Default::default());
                            self.choosing = None;
                            self.keys_changed();
                        }
                    });
                }
            });
            let room = (ctx.content_rect().height() - 170.0).clamp(200.0, 560.0);
            egui::ScrollArea::vertical().id_salt(page == Page::Keys).max_height(room).min_scrolled_height(room).show(ui, |ui| {
                ui.set_width(510.0);
                match page {
                    Page::General => self.general_ui(ui),
                    Page::Keys => self.shortcuts_ui(ui),
                }
            });
        });
        if !open || next != page {
            self.choosing = None;
        }
        self.settings = open.then_some(next);
    }

    fn general_ui(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        let small = |ui: &mut egui::Ui, t: &str| {
            ui.label(RichText::new(t).small().weak());
        };
        theme::section(ui, "Recordings");
        let ask = self.plain_dialog("Where to save recordings");
        ui.horizontal(|ui| {
            if ui.button("Choose…").clicked()
                && let Some(d) = ask.set_directory(&self.rec_settings.out_root).pick_folder()
            {
                self.rec_settings.out_root = d;
                changed = true;
            }
            ui.add(egui::Label::new(self.rec_settings.out_root.display().to_string()).truncate());
        });

        theme::section(ui, "Working files");
        small(ui, "Smaller copies of large videos, so that they play smoothly, and what an export needs meanwhile. They can take many gigabytes. CamTux makes them again when it needs them.");
        let usual = crate::media::system_cache_dir();
        let was = self.cache_dir.clone();
        let chosen = self.cache_dir.as_ref().map(|d| d.join(crate::media::WORK));
        let ask = self.plain_dialog("Where to keep working files");
        ui.horizontal(|ui| {
            if ui.button("Choose…").on_hover_text("On another disk, perhaps: a quick one with much room is best").clicked()
                && let Some(d) = ask.pick_folder()
            {
                match crate::media::work_folder(&d) {
                    Ok(()) => {
                        self.cache_dir = Some(d);
                        changed = true;
                    }
                    Err(e) => self.add_error(format!("{e} Choose another folder.")),
                }
            }
            if chosen.is_some() && ui.button("The usual place").clicked() {
                self.cache_dir = None;
                changed = true;
            }
            ui.add(egui::Label::new(chosen.as_ref().unwrap_or(&usual).display().to_string()).truncate());
        });
        let now = crate::media::cache_dir();
        // (as it is after a click on one of these)
        let chosen = self.cache_dir.as_ref().map(|d| d.join(crate::media::WORK));
        if chosen.as_ref().unwrap_or(&usual) != &now {
            let text = if chosen.as_ref().is_some_and(|d| d.parent().is_some_and(|d| !d.is_dir())) { "That folder isn't there now (is its disk connected?): the usual place is used." } else { "From the next start of CamTux on. Then the working files in the old folder are deleted, and nothing else." };
            ui.label(RichText::new(text).small().color(ACCENT));
        }
        // the folder that is left is emptied at the next start, and so is one
        // chosen before (whose disk isn't there now, perhaps)
        let next = chosen.unwrap_or(usual);
        let mut left = self.caches_left.clone();
        let other = self.cache_dir != was;
        left.extend(was.filter(|_| other).map(|d| d.join(crate::media::WORK)));
        if next != now {
            left.push(now.clone());
        }
        let mut seen = vec![next];
        left.retain(|d| !seen.contains(d) && {
            seen.push(d.clone());
            true
        });
        if left != self.caches_left {
            self.caches_left = left;
            changed = true;
        }
        ui.horizontal(|ui| {
            let idle = !self.exporting() && self.narration.is_none() && !self.jobs.busy() && crate::proxy::status().0 == 0;
            let c = &mut self.cache_size;
            if c.bytes.is_none() && c.rx.is_none() {
                let (tx, rx) = channel();
                let (ctx, now) = (ui.ctx().clone(), now.clone());
                std::thread::spawn(move || {
                    let _ = tx.send((crate::media::cache_size(&now), None));
                    ctx.request_repaint();
                });
                c.rx = Some(rx);
            }
            if let Some((left, freed)) = c.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
                (c.bytes, c.rx) = (Some(left), None);
                if let Some(f) = freed {
                    self.status = format!("Working files deleted: {} free again{}", size(f), if left > 0 { format!(". {} is in use or quite new, and stays", size(left)) } else { String::new() });
                }
            }
            if ui.add_enabled(idle && c.bytes.is_some_and(|b| b > 0) && c.rx.is_none(), egui::Button::new("Delete them now")).on_hover_text("Your recordings and projects stay as they are").on_disabled_hover_text(if idle { "There is nothing to delete" } else { "Wait until the export and the preview copies are finished" }).clicked() {
                // (Windows deletes nothing that is still open)
                self.let_files_go();
                let (tx, rx) = channel();
                let ctx = ui.ctx().clone();
                struct Done(std::sync::Arc<std::sync::atomic::AtomicBool>);
                impl Drop for Done {
                    fn drop(&mut self) {
                        self.0.store(false, std::sync::atomic::Ordering::Relaxed);
                    }
                }
                self.cache_size.deleting.store(true, std::sync::atomic::Ordering::Relaxed);
                let done = Done(self.cache_size.deleting.clone());
                std::thread::spawn(move || {
                    let mut freed = 0;
                    for _ in 0..8 {
                        std::thread::sleep(std::time::Duration::from_millis(250));
                        freed += crate::media::clear_cache(&now);
                        if crate::media::cache_size(&now) == 0 {
                            break;
                        }
                    }
                    let _ = tx.send((crate::media::cache_size(&now), Some(freed)));
                    drop(done);
                    ctx.request_repaint();
                });
                self.cache_size.rx = Some(rx);
            }
            match self.cache_size.bytes {
                Some(b) => ui.label(format!("{} in use", size(b))),
                None => ui.add(egui::Spinner::new().size(14.0)),
            };
        });

        theme::section(ui, "Autosave");
        ui.horizontal(|ui| {
            let mut s = self.autosave_secs();
            ui.label("Every");
            if ui.add(theme::slider(&mut s, EVERY).suffix(" s")).changed() {
                self.autosave_every = s;
                changed = true;
            }
        });
        small(ui, "After a crash at most that much work is lost. Your own file isn't touched: that is only saved when you do.");

        theme::section(ui, "Captions");
        self.caption_language_ui(ui);

        theme::section(ui, "Help and updates");
        let mut on = self.tutorial;
        if ui.checkbox(&mut on, "Small ? marks that open the page about each panel").changed() {
            self.set_tutorial(on);
        }
        if ui.checkbox(&mut self.updater.prefs.at_start, "Look for updates at startup").changed() {
            self.updater.prefs.save();
        }
        if changed {
            self.remember_settings();
        }
    }

    fn shortcuts_ui(&mut self, ui: &mut egui::Ui) {
        let mut done = false;
        ui.label(RichText::new("Click a key, then press the new one.").weak());
        for group in keymap::GROUPS {
            theme::section(ui, group);
            for a in keymap::ACTIONS.iter().filter(|a| a.group == group) {
                let on = self.choosing.as_ref().is_some_and(|c| c.id == a.id);
                ui.horizontal(|ui| {
                    ui.label(a.label);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let own = keymap::is_own(a.id);
                        // (its place stays free, so that nothing jumps)
                        let back = ui.add_visible(own, egui::Button::new("↺").small()).on_hover_text("The key it comes with");
                        if back.clicked() {
                            if keymap::usual_again(a.id) {
                                done = true;
                            } else {
                                self.status = "Something else has that key now".into();
                            }
                        }
                        let text = if on { "Press a key…".to_string() } else { keymap::of(a.id).iter().map(|b| b.shown()).collect::<Vec<_>>().join("   ") };
                        let text = if text.is_empty() { "none".into() } else { text };
                        let b = egui::Button::new(RichText::new(text).strong().color(if on { ACCENT } else { theme::TEXT })).fill(theme::BG3).min_size(egui::vec2(120.0, 0.0));
                        if ui.add(b).clicked() {
                            self.choosing = (!on).then_some(Choosing { id: a.id, taken: None, no: None });
                        }
                    });
                });
                let Some(c) = self.choosing.as_ref().filter(|c| c.id == a.id) else { continue };
                let (taken, no) = (c.taken, c.no);
                ui.horizontal(|ui| {
                    if let Some((b, who)) = taken {
                        ui.label(RichText::new(format!("{} is “{}” already.", b.shown(), who.label)).color(REC_RED));
                        if ui.button("Use it here").clicked() {
                            keymap::choose(a.id, Some(b));
                            done = true;
                        }
                    } else {
                        ui.label(RichText::new(no.unwrap_or("With Ctrl, Shift or Alt, if you like. Esc changes nothing.")).weak());
                    }
                    if ui.button("No key").clicked() {
                        keymap::choose(a.id, None);
                        done = true;
                    }
                });
            }
        }
        if done {
            self.choosing = None;
            self.keys_changed();
        }
    }

    fn keys_changed(&mut self) {
        #[cfg(target_os = "macos")]
        crate::mac_menu::show_keys();
        self.remember_settings();
    }

    /// A key is being chosen: what is pressed is that key. True: it was for
    /// us, whatever it was.
    pub(super) fn choose_key(&mut self, ctx: &egui::Context) -> bool {
        let Some(id) = self.choosing.as_ref().map(|c| c.id) else { return false };
        let got = ctx.input_mut(|i| {
            let now = i.modifiers;
            let got = i.events.iter().find_map(|e| crate::keymap::press(e, now).filter(|p| !p.2));
            i.events.retain(|e| crate::keymap::press(e, now).is_none());
            got
        });
        let Some((m, key, _)) = got else { return true };
        if key == egui::Key::Escape {
            self.choosing = None;
            return true;
        }
        if m.ctrl && (cfg!(target_os = "macos") || !m.command) {
            self.choosing = Some(Choosing { id, taken: None, no: Some("CamTux has no keys with Control. Use ⌘, ⇧ or ⌥.") });
            return true;
        }
        let mut mods = egui::Modifiers { alt: m.alt, shift: m.shift, ..Default::default() };
        if m.command {
            mods |= egui::Modifiers::COMMAND;
        }
        self.chose(id, Bind { mods, key });
        true
    }

    /// Say that this key can't be chosen. False: none is being chosen.
    pub(super) fn choosing_no(&mut self, why: &'static str) -> bool {
        let Some(c) = &mut self.choosing else { return false };
        (c.taken, c.no) = (None, Some(why));
        true
    }

    /// (A Mac's menu takes the keys that are in it: then this says which.)
    #[cfg(target_os = "macos")]
    pub(super) fn chose_in_menu(&mut self, what: &str) -> bool {
        let Some(id) = self.choosing.as_ref().map(|c| c.id) else { return false };
        match keymap::of(what).into_iter().next() {
            Some(b) => self.chose(id, b),
            None => self.choosing = Some(Choosing { id, taken: None, no: Some("The menu bar needs that key itself.") }),
        }
        true
    }

    fn chose(&mut self, id: &'static str, b: Bind) {
        if let Some(no) = keymap::refused(id, b) {
            self.choosing = Some(Choosing { id, taken: None, no: Some(no) });
        } else if let Some(who) = keymap::used_by(b, id) {
            self.choosing = Some(Choosing { id, taken: Some((b, who)), no: None });
        } else {
            keymap::choose(id, Some(b));
            self.choosing = None;
            self.keys_changed();
        }
    }
}
