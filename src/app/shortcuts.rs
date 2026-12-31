//! The keyboard.

use super::*;
use crate::keymap;

/// The command that starts and stops a recording from outside: this very
/// program, wherever it is.
pub(super) fn toggle_command() -> String {
    let exe = std::env::var_os("APPIMAGE").map(PathBuf::from).or_else(|| std::env::current_exe().ok()).unwrap_or_else(|| "camtux".into());
    let exe = exe.display().to_string();
    if exe.contains(' ') { format!("\"{exe}\" --toggle-record") } else { format!("{exe} --toggle-record") }
}

/// The shortcut for recording that works in every program.
pub(super) fn hotkey(ctx: &egui::Context) -> Receiver<crate::system::Hot> {
    if cfg!(test) {
        return channel().1;
    }
    let ctx = ctx.clone();
    #[cfg(target_os = "macos")]
    {
        let ctx = ctx.clone();
        crate::mac::with_window(move || ctx.request_repaint());
    }
    crate::system::hotkey(move || ctx.request_repaint())
}

/// Pressing the mouse anywhere takes the keyboard out of a text box: at once,
/// so that what was typed counts before anything else is selected or dragged.
pub fn set_input_options(ctx: &egui::Context) {
    ctx.options_mut(|o| o.input_options.surrender_focus_on = egui::SurrenderFocusOn::Presses);
}

impl App {
    /// What is said next is shown, also when it was said just now.
    pub fn say_again(&mut self) {
        self.status_was.0.clear();
    }

    // ------------------------------------------------------------ shortcuts

    /// A window that has to be answered first is open.
    pub(super) fn modal_open(&self) -> bool {
        self.asking() || self.rec_dialog || self.export_dialog.is_some() || self.settings.is_some()
    }

    /// Esc closes the topmost window.
    pub(super) fn close_modal(&mut self) {
        if self.guide.take().is_some() || self.error.take().is_some() {
        } else if self.pending.take().is_some() {
            self.updater.restart = false;
        } else if std::mem::take(&mut self.cut_off) {
        } else if self.ask_tutorial {
            self.set_tutorial(false);
        } else if self.unpack_ask.take().is_some() || self.pack_job.is_some() {
            self.stop_packing();
        } else if self.remove_sure.take().is_some() {
        } else if std::mem::take(&mut self.quit_export) {
            // (it goes on exporting)
            self.updater.restart = false;
        } else if self.settings.take().is_some() {
        } else if self.rec_dialog {
            self.rec_dialog = false;
        } else {
            self.close_export();
        }
    }

    pub(super) fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        if self.choose_key(ctx) {
            return;
        }
        // keys pressed in the frame in which Esc ends typing belong to the
        // text (and Esc itself only ends the typing)
        if self.was_typing && ctx.input(|i| i.key_pressed(Key::Escape)) {
            return;
        }
        // an open menu has the keyboard: Esc closes it
        if egui::Popup::is_any_open(ctx) {
            // (nor does the menu bar do something behind it, later)
            self.after_typing.clear();
            return;
        }
        if self.modal_open() {
            // (a message has one button: Enter presses it too)
            if self.error.is_some() && !ctx.text_edit_focused() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
                self.error = None;
                return;
            }
            if !ctx.text_edit_focused() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
                self.close_modal();
            }
            return;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::F1)) {
            self.show_shortcuts ^= true;
        }
        if self.changelog.is_none() && self.guide.is_some() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.guide = None;
            return;
        }
        // (while reading, keys don't edit the project behind the guide)
        if self.guide.is_some() && self.changelog.is_none() {
            return;
        }
        // (the changelog is on top of the others)
        if self.changelog.is_some() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.changelog = None;
            return;
        }
        if (self.show_shortcuts || self.show_about) && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            (self.show_shortcuts, self.show_about) = (false, false);
            return;
        }
        if self.project_dialog && !ctx.text_edit_focused() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.project_dialog = false;
            return;
        }
        if self.updater.shown() && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.updater.hide();
        }
        if std::mem::take(&mut self.typing_first) {
            ctx.request_repaint();
            return;
        }
        // these work while typing too (Ctrl+S above all)
        let mut file = std::mem::take(&mut self.after_typing);
        let waiting = !file.is_empty();
        let writing = ctx.text_edit_focused();
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                let egui::Event::Key { key, pressed: true, modifiers, repeat, .. } = e else { return true };
                // (a plain letter belongs to the text)
                let safe = !writing || modifiers.command || modifiers.alt || key.name().len() > 1 && key.name().starts_with('F');
                let Some(a) = keymap::meant(*modifiers, *key).filter(|a| a.typing && safe) else { return true };
                // (held down, it is done once)
                if !*repeat || a.repeats {
                    file.push(a.id);
                }
                false
            });
        });
        // a number still being typed counts first
        if !waiting
            && let Some(f) = file.first()
            && ctx.text_edit_focused()
            && let Some(id) = ctx.memory(|m| m.focused())
        {
            ctx.memory_mut(|m| m.surrender_focus(id));
            self.after_typing = vec![*f];
            ctx.request_repaint();
            return;
        }
        for f in file {
            // (a menu's key that is held: the first repeat comes after half a
            // second)
            if f == "paste" && self.last_paste.replace(Instant::now()).is_some_and(|t| t.elapsed().as_millis() < 700) {
                continue;
            }
            self.act(f, ctx);
        }
        if ctx.egui_wants_keyboard_input() {
            if ctx.text_edit_focused() {
                return;
            }
            // Tab put the focus on a button: the keys are the editor's again
            if let Some(id) = ctx.memory(|m| m.focused()) {
                ctx.memory_mut(|m| m.surrender_focus(id));
            }
        }
        let mut actions: Vec<&str> = vec![];
        let reading = self.changelog.is_some();
        let arrow = |k: Key| matches!(k, Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown);
        ctx.input_mut(|i| {
            let now = i.modifiers;
            i.events.retain(|e| {
                let Some((mods, key, repeat)) = keymap::press(e, now) else { return true };
                if key == Key::Escape && !mods.command {
                    actions.push("esc");
                    return false;
                }
                // (a text on the screen can be selected and copied, too)
                if matches!(e, egui::Event::Copy) {
                    if !reading && let Some(a) = keymap::meant(mods, key) {
                        actions.push(a.id);
                    }
                    return true;
                }
                match keymap::meant(mods, key) {
                    // (holding a key down repeats only what makes sense
                    // repeated)
                    Some(a) if repeat && !a.repeats => false,
                    Some(a) => {
                        actions.push(a.id);
                        false
                    }
                    None => !repeat || arrow(key),
                }
            });
        });
        let paste = actions.contains(&"paste");
        if !paste && ctx.input(|i| i.modifiers.is_none() || i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: false, .. }))) {
            self.paste_held = false;
        }
        if paste {
            // a held key keeps pasting: once is meant
            // (the first repeat comes after half a second, the others quickly)
            let held = std::mem::replace(&mut self.paste_held, true) && self.last_paste.is_some_and(|t| t.elapsed().as_millis() < 1000);
            self.last_paste = Some(Instant::now());
            if held {
                actions.retain(|a| *a != "paste");
            }
        }
        for a in actions {
            if a != "esc" {
                self.act(a, ctx);
            } else if !self.cancel_recording() {
                if self.export_job.is_some() && !self.exporting() {
                    self.forget_exports();
                    continue;
                }
                self.selected = None;
                self.range = None;
                self.selected_zoom = None;
            }
        }
    }

    /// Do what a key or a menu asks for (see `keymap`).
    pub fn act(&mut self, what: &str, ctx: &egui::Context) {
        let frame = 1.0 / self.project.fps as f64;
        match what {
            "save" => {
                self.save(false);
            }
            "pack" => self.pack_dialog(),
            "saveas" => {
                self.save(true);
            }
            "open" => self.request(Pending::Open, ctx),
            "new" => self.request(Pending::New, ctx),
            "import" => self.import_dialog(),
            "export" => self.open_export_dialog(),
            "quit" => self.request(Pending::Quit, ctx),
            "record" => self.record_key(),
            "undo" => self.undo(),
            "redo" => self.redo(),
            "group" => self.group_selection(),
            "ungroup" => self.ungroup_selection(),
            "all" => self.select_everything(),
            "after" => self.select_after(false),
            "after-all" => self.select_after(true),
            "dup" => self.duplicate_selected(),
            "cut" => self.cut(ctx),
            "copy" => self.copy_selected(ctx),
            "paste" => self.paste(),
            "play" => self.toggle_play(),
            "playsel" => self.play_selection(),
            "split" => self.split_at_playhead(),
            "delete" => self.delete_selection(),
            "home" => self.seek(0.0),
            "end" => self.seek(self.project.duration()),
            "left" => self.seek(self.playhead - frame),
            "right" => self.seek(self.playhead + frame),
            "rippledel" => self.ripple_delete_selection(),
            "marker" => self.add_marker(),
            "prevmarker" => self.jump_marker(false),
            "nextmarker" => self.jump_marker(true),
            "jback" => self.seek(self.playhead - 5.0),
            "kstop" => self.stop_playback(),
            "lplay" if self.playing.is_none() => self.toggle_play(),
            "freeze" => self.freeze_frame(3.0),
            _ => {}
        }
    }
}
