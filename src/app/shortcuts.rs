//! The keyboard.

use super::*;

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
    // ------------------------------------------------------------ shortcuts

    /// A window that has to be answered first is open.
    pub(super) fn modal_open(&self) -> bool {
        self.asking() || self.rec_dialog || self.export_dialog.is_some()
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
        } else if self.rec_dialog {
            self.rec_dialog = false;
        } else {
            self.export_dialog = None;
        }
    }

    pub(super) fn shortcuts(&mut self, ctx: &egui::Context) {
        use egui::{Key, Modifiers};
        // keys pressed in the frame in which Esc ends typing belong to the
        // text (and Esc itself only ends the typing)
        if self.was_typing && ctx.input(|i| i.key_pressed(Key::Escape)) {
            return;
        }
        // an open menu has the keyboard: Esc closes it
        if egui::Popup::is_any_open(ctx) {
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
        // these work while typing too (Ctrl+S above all)
        let mut file: Vec<&'static str> = self.after_typing.take().into_iter().collect();
        let waiting = !file.is_empty();
        ctx.input_mut(|i| {
            for (m, k, name) in [
                (Modifiers::COMMAND | Modifiers::SHIFT, Key::S, "saveas"),
                (Modifiers::COMMAND, Key::S, "save"),
                (Modifiers::COMMAND, Key::O, "open"),
                (Modifiers::COMMAND, Key::N, "new"),
                (Modifiers::COMMAND, Key::I, "import"),
                (Modifiers::COMMAND, Key::E, "export"),
                (Modifiers::COMMAND, Key::R, "record"),
                (Modifiers::COMMAND, Key::Q, "quit"),
            ] {
                if i.consume_key(m, k) {
                    file.push(name);
                }
            }
        });
        // a number still being typed counts first
        if !waiting
            && let Some(f) = file.first()
            && ctx.text_edit_focused()
            && let Some(id) = ctx.memory(|m| m.focused())
        {
            ctx.memory_mut(|m| m.surrender_focus(id));
            self.after_typing = Some(f);
            ctx.request_repaint();
            return;
        }
        for f in file {
            match f {
                "save" => {
                    self.save(false);
                }
                "saveas" => {
                    self.save(true);
                }
                "open" => self.request(Pending::Open, ctx),
                "new" => self.request(Pending::New, ctx),
                "import" => self.import_dialog(),
                "export" => self.open_export_dialog(),
                "quit" => self.request(Pending::Quit, ctx),
                _ => self.record_key(),
            }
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
        ctx.input_mut(|i| {
            // holding a key down repeats only what makes sense repeated
            i.events.retain(|e| match e {
                egui::Event::Key { key, repeat: true, .. } => {
                    matches!(key, Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown | Key::Z | Key::Y | Key::J | Key::OpenBracket | Key::CloseBracket)
                }
                _ => true,
            });
            // egui reports Ctrl+X as a clipboard Cut event, not a key press
            // (and Shift+Delete too, on Windows)
            if i.events.iter().any(|e| matches!(e, egui::Event::Cut)) {
                actions.push(if i.modifiers.shift { "rippledel" } else { "cut" });
            }
            let ctrl = Modifiers::COMMAND;
            let cs = Modifiers::COMMAND | Modifiers::SHIFT;
            let mut sc = |m: Modifiers, k: Key, name: &'static str| {
                if i.consume_key(m, k) {
                    actions.push(name);
                }
            };
            sc(cs, Key::Z, "redo");
            sc(ctrl, Key::Z, "undo");
            sc(ctrl, Key::Y, "redo");
            sc(cs, Key::G, "ungroup");
            sc(ctrl, Key::G, "group");
            sc(ctrl, Key::A, "all");
            sc(cs, Key::ArrowRight, "after-all");
            sc(Modifiers::SHIFT, Key::ArrowRight, "after");
            sc(ctrl, Key::D, "dup");
            sc(ctrl, Key::X, "cut");
            sc(Modifiers::SHIFT, Key::Space, "playsel");
            sc(Modifiers::NONE, Key::Space, "play");
            sc(Modifiers::NONE, Key::S, "split");
            // (before plain Delete, which takes it with Shift as well)
            sc(Modifiers::SHIFT, Key::Delete, "rippledel");
            sc(Modifiers::SHIFT, Key::Backspace, "rippledel");
            sc(Modifiers::NONE, Key::Delete, "delete");
            sc(Modifiers::NONE, Key::Backspace, "delete");
            sc(Modifiers::NONE, Key::Home, "home");
            sc(Modifiers::NONE, Key::End, "end");
            sc(Modifiers::NONE, Key::ArrowLeft, "left");
            sc(Modifiers::NONE, Key::ArrowRight, "right");
            sc(Modifiers::NONE, Key::Escape, "esc");
            sc(Modifiers::NONE, Key::M, "marker");
            sc(Modifiers::NONE, Key::OpenBracket, "prevmarker");
            sc(Modifiers::NONE, Key::CloseBracket, "nextmarker");
            sc(Modifiers::NONE, Key::J, "jback");
            sc(Modifiers::NONE, Key::K, "kstop");
            sc(Modifiers::NONE, Key::L, "lplay");
            sc(Modifiers::NONE, Key::F, "freeze");
        });
        let (copy, paste) = ctx.input(|i| {
            (
                i.events.iter().any(|e| matches!(e, egui::Event::Copy)),
                i.events.iter().any(|e| matches!(e, egui::Event::Paste(_))),
            )
        });
        if copy {
            self.copy_selected(ctx);
        }
        if !paste && ctx.input(|i| !i.modifiers.command || i.key_released(Key::V)) {
            self.paste_held = false;
        }
        if paste {
            // a held key keeps pasting: once is meant
            // (the first repeat comes after half a second, the others quickly)
            let held = std::mem::replace(&mut self.paste_held, true) && self.last_paste.is_some_and(|t| t.elapsed().as_millis() < 1000);
            self.last_paste = Some(Instant::now());
            if !held {
                self.paste();
            }
        }
        for a in actions {
            let frame = 1.0 / self.project.fps as f64;
            match a {
                "undo" => self.undo(),
                "redo" => self.redo(),
                "group" => self.group_selection(),
                "ungroup" => self.ungroup_selection(),
                "all" => self.select_everything(),
                "after" => self.select_after(false),
                "after-all" => self.select_after(true),
                "dup" => self.duplicate_selected(),
                "cut" => self.cut(ctx),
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
                "lplay" => {
                    if self.playing.is_none() {
                        self.toggle_play();
                    }
                }
                "freeze" => self.freeze_frame(3.0),
                "esc" if self.cancel_recording() => {}
                "esc" => {
                    if self.export_job.is_some() && !self.exporting() {
                        self.forget_exports();
                        continue;
                    }
                    self.selected = None;
                    self.range = None;
                    self.selected_zoom = None;
                }
                _ => {}
            }
        }
    }
}
