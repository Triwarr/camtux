//! One frame of the window: background jobs first, then everything that is drawn.

use super::*;

/// A side panel's contents. The panel keeps the width it has, whatever is in
/// it: otherwise the picture next to it jumps when a clip is selected.
pub(super) fn fixed<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let r = ui.available_rect_before_wrap();
    let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(r));
    let out = add(&mut inside);
    ui.allocate_rect(r, egui::Sense::hover());
    out
}

impl eframe::App for App {
    /// Runs every frame *and* while the window is minimised (when `ui` is not
    /// called), so recording control, close requests and background jobs keep
    /// working during a minimised recording.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let ctx = ctx.clone();
        self.frame_began = Instant::now();
        if self.playing.is_some() {
            // (`ui` doesn't run while the window is minimised or hidden)
            self.advance_playhead();
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            if self.audio.lost() && self.narration.is_none() {
                self.restart_playback();
            }
        }
        // click sounds this playback is waiting for: say so, and when one
        // becomes ready restart the preview (same mode) so this play has it.
        // Tracks that failed or have no clicks are reported once, never
        // retried in a loop.
        // (not during a narration take: it plays nothing of the timeline's
        // and its timing must not be disturbed)
        if self.narration.is_some() {
            self.audio.clear_pending_clicks();
        }
        if (self.playing.is_some() || self.ahead.is_some()) && !self.audio.pending_clicks().is_empty() {
            // only what playback is about to reach matters: later windows are
            // built in order meanwhile and picked up by the restart that
            // brings in the next one (see export::click_wait)
            let w = crate::export::click_wait_now(self.audio.pending_clicks_mut(), self.playhead);
            for (key, need) in &w.retry {
                crate::export::retry_click(key, *need);
            }
            if let Some(e) = w.failed {
                self.status = format!("Click sounds unavailable: {e}");
            } else if w.preparing && self.playing.is_some() {
                self.status = "Preparing click sounds…".into();
            } else if self.status == "Preparing click sounds…" {
                self.status.clear();
            }
            if w.restart && self.playing.is_none() {
                // (it was only being made ready: once more, with these)
                self.not_ready();
            } else if w.restart {
                if self.status == "Preparing click sounds…" {
                    self.status = "Click sounds ready".into();
                }
                self.restart_playback();
            }
            if !self.audio.pending_clicks().is_empty() {
                ctx.request_repaint_after(std::time::Duration::from_millis(250));
            }
        }
        // window close with unsaved changes
        if self.close_again.is_some() && self.close_drawn {
            self.close_again = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if self.close_again.is_some_and(|t| t.elapsed().as_millis() > 1200) {
            // (some desktops don't say that it is minimised, and then nothing
            // is drawn: what was typed isn't lost, the question waits there)
            let busy = self.recording_busy() || self.exporting();
            // (nothing is unsaved but perhaps that: as soon as it is drawn)
            self.close_again = (!busy && !self.dirty()).then(|| Instant::now() + std::time::Duration::from_secs(3600));
            if busy {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                self.stop_playback();
                self.pending = self.dirty().then_some(Pending::Quit);
                self.restore_window = true;
            }
        }
        let closing = ctx.input(|i| i.viewport().close_requested()) && !self.allow_close;
        if closing && let Some(f) = ctx.memory(|m| m.focused()).filter(|_| ctx.text_edit_focused()) {
            // (a number that is still being typed counts first)
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            ctx.memory_mut(|m| m.surrender_focus(f));
            (self.close_again, self.close_drawn) = (Some(Instant::now()), false);
            ctx.request_repaint_after(std::time::Duration::from_millis(1300));
            // (nothing is drawn while it is minimised)
            if ctx.input(|i| i.viewport().minimized) == Some(true) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            }
            ctx.request_repaint();
        } else if closing {
            // a recording running, stopping, or its files still on their
            // way into the project
            let recording = self.recording_busy();
            if recording {
                // finish the recording properly first, then close
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.close_after_stop = true;
                self.status = "Finishing the recording before closing…".into();
                match self.rec_state {
                    RecState::Countdown(_) | RecState::Starting => self.stop_recording(),
                    RecState::Recording(_) => self.stop_recording(),
                    RecState::Idle if self.narration.is_some() => self.stop_narration(),
                    _ => {} // Starting/Stopping: handled when the worker reports back
                }
            } else if self.exporting() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.quit_export = true;
            } else if self.dirty() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.stop_playback();
                self.pending = Some(Pending::Quit);
            } else {
                App::end_session();
            }
        }
        // close only once the recording has been stopped *and* imported
        if self.close_after_stop && matches!(self.rec_state, RecState::Idle) && self.stop_rx.is_none() && self.rec_rx.is_none() && self.rec_gone.is_none() && self.rec_imports.is_empty() {
            self.close_after_stop = false;
            if self.dirty() {
                self.pending = Some(Pending::Quit);
            } else {
                App::end_session();
                self.allow_close = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        #[cfg(target_os = "macos")]
        {
            for w in std::mem::take(&mut self.mac_menu) {
                // (a key is being chosen: nothing else happens then)
                if self.chose_in_menu(w) {
                    continue;
                }
                match w {
                    "toggle" => self.toggle_recording(),
                    "shortcuts" => self.show_shortcuts = true,
                    "changelog" => self.open_changelog(),
                    "update" => self.updater.open(&ctx),
                    "about" => self.show_about = true,
                    "guide" => self.open_guide("README"),
                    "tutorial" => self.set_tutorial(!self.tutorial),
                    "report" => crate::links::report(false),
                    "log" => self.save_log(),
                    "settings" => self.settings = Some(settings::Page::General),
                    // (a number still being typed counts first; a window that
                    // has to be answered comes first, too)
                    id if !self.modal_open() && self.guide.is_none() => {
                        self.typing_first = ctx.text_edit_focused();
                        if let Some(f) = ctx.memory(|m| m.focused()) {
                            ctx.memory_mut(|m| m.surrender_focus(f));
                        }
                        self.after_typing.push(id);
                    }
                    _ => {}
                }
            }
            // (⌘Q and the like are the menu's, unless a key is being chosen)
            if self.choosing.is_some() != self.menu_quiet {
                self.menu_quiet = self.choosing.is_some();
                crate::mac_menu::quiet(self.menu_quiet);
            }
            let files = crate::mac::opened();
            if !files.is_empty() {
                self.open_files(files);
            }
            crate::mac::free_to_quit(!self.dirty() && !ctx.text_edit_focused() && !self.recording_busy() && self.narration.is_none() && !self.exporting() && !self.updater.restart);
            if crate::mac::wants_to_quit() {
                self.restore_window = true;
                self.request(Pending::Quit, &ctx);
            }
        }
        self.poll_lookups(&ctx);
        self.poll_missing();
        self.poll_imports(&ctx);
        self.poll_recording(&ctx);
        self.poll_silences();
        self.poll_jobs();
        self.poll_exports();
        if self.exporting() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        let mut title = format!(
            "{}{} — CamTux",
            if self.dirty() { "● " } else { "" },
            self.path.as_ref().and_then(|p| p.file_name()).map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "Untitled".into())
        );
        // (the taskbar shows it, also while the window is away)
        if let RecState::Recording(r) = &self.rec_state {
            let s = r.shown_length().as_secs();
            title = if r.paused() { format!("⏸ {:02}:{:02} paused — CamTux", s / 60, s % 60) } else { format!("⏺ {:02}:{:02} — CamTux", s / 60, s % 60) };
        }
        // only when it changes: every window command asks for another frame,
        // so sending it each time redraws the window without end
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }

        self.autosave_tick();
        if self.dirty() {
            // (also when nothing moves: the last change must be saved too)
            ctx.request_repaint_after(std::time::Duration::from_secs(self.autosave_secs() + 1).saturating_sub(self.last_autosave.elapsed()).max(std::time::Duration::from_secs(1)));
        }
        if self.jobs.busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        if self.sil_busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }

    /// A Mac's menu bar, and its Control-click, as what the editor knows.
    #[cfg(target_os = "macos")]
    fn raw_input_hook(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        let (events, names) = crate::mac_menu::events(ctx.text_edit_focused() || self.guide.is_some() || self.changelog.is_some() || self.modal_open() && self.choosing.is_none());
        input.events.extend(events);
        self.mac_menu.extend(names);
        for e in &mut input.events {
            if let egui::Event::PointerButton { button, pressed, modifiers, .. } = e
                && *button == egui::PointerButton::Primary
                && if *pressed { modifiers.ctrl } else { self.mac_ctrl }
            {
                *button = egui::PointerButton::Secondary;
                self.mac_ctrl = *pressed;
            }
        }
    }

    fn on_exit(&mut self) {
        crate::proxy::shutdown();
        self.end_packing();
        crate::log::end();
        self.updater.stop();
        if let Some(r) = self.updater.handover() {
            self.preview.stop();
            crate::update::hand_over(r, self.path.as_deref());
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.close_drawn = true;
        // files dropped from the desktop: X11 through egui, Wayland through
        // our own data-device listener
        let pointer = ctx.input(|i| i.pointer.latest_pos());
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| Some(f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty())).collect());
        let x11_hover = ctx.input(|i| !i.raw.hovered_files.is_empty());
        // (during a drag the window isn't told where the pointer is)
        let pointer = if x11_hover || !dropped.is_empty() {
            let place = ctx.input(|i| (i.viewport().inner_rect, i.pixels_per_point));
            crate::system::pointer().zip(place.0).map(|((x, y), r)| {
                // (a Mac counts in points, like egui)
                let k = if cfg!(target_os = "macos") { 1.0 } else { place.1 };
                egui::pos2(x as f32 / k, y as f32 / k) - r.min.to_vec2()
            }).or(pointer)
        } else {
            pointer
        };
        if x11_hover {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        if !dropped.is_empty() {
            self.drop_files(dropped, pointer);
        }
        #[cfg(target_os = "linux")]
        let zoom = ctx.zoom_factor().max(0.1);
        #[cfg(target_os = "linux")]
        while let Ok(ev) = self.dnd_rx.try_recv() {
            match ev {
                crate::wayland_dnd::DndEvent::Hover(p) => self.dnd_hover = p.map(|(x, y)| egui::pos2(x / zoom, y / zoom)),
                crate::wayland_dnd::DndEvent::Drop(paths, (x, y)) => {
                    self.dnd_hover = None;
                    self.drop_files(paths, Some(egui::pos2(x / zoom, y / zoom)));
                }
            }
        }

        self.shortcuts(&ctx);
        self.poll_strips(&ctx);
        // a question comes first: what is behind it waits
        if self.asking() {
            ui.disable();
        }

        let bar = |fill: Color32| egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(12, 0));
        egui::Panel::top("header").exact_size(50.0).frame(bar(theme::BG1).stroke(egui::Stroke::new(1.0, theme::LINE))).show(ui, |ui| {
            self.toolbar(ui);
        });
        // what was said some time ago isn't about now (what is still going on
        // ends in "…")
        if self.status_was.0 != self.status {
            self.status_was = (self.status.clone(), Instant::now());
        }
        if !self.status.is_empty() && !self.status.ends_with('…') {
            const SHOWN: std::time::Duration = std::time::Duration::from_secs(15);
            match SHOWN.checked_sub(self.status_was.1.elapsed()) {
                Some(left) if !left.is_zero() => ctx.request_repaint_after(left),
                _ => self.status.clear(),
            }
        }
        egui::Panel::bottom("status").exact_size(24.0).frame(bar(theme::BG0)).show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.label(RichText::new(&self.status).size(11.0).color(theme::MUTED));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(format!("CamTux {}", env!("CARGO_PKG_VERSION"))).size(11.0).color(theme::MUTED));
                });
            });
        });
        let tl = egui::Panel::bottom("timeline")
            .resizable(true)
            .default_size(338.0)
            .min_size(170.0)
            .frame(egui::Frame::new().fill(theme::BG1).inner_margin(egui::Margin::symmetric(10, 8)).stroke(egui::Stroke::new(1.0, theme::LINE)))
            .show(ui, |ui| fixed(ui, |ui| {
                self.timeline_ui(ui);
            }));
        self.timeline_rect = tl.response.rect;
        self.say(&ctx);
        egui::Panel::left("rail").resizable(false).exact_size(72.0).frame(egui::Frame::new().fill(theme::BG0).inner_margin(egui::Margin::symmetric(4, 6))).show(ui, |ui| {
            let to = egui::Id::unique("rail scrolls to");
            let mut area = egui::ScrollArea::vertical().scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
            if let Some(y) = ui.data_mut(|d| d.remove_temp::<f32>(to)) {
                area = area.vertical_scroll_offset(y);
            }
            let room = ui.available_height();
            let o = area.show(ui, |ui| {
                self.tool_rail(ui, room);
            });
            // there is more below (or above): say so
            let r = o.inner_rect;
            let (down, up) = (o.content_size.y - o.state.clamped_offset().y > r.height() + 2.0, o.state.clamped_offset().y > 2.0);
            for (on, y, arrow) in [(down, r.bottom() - 7.0, "▼"), (up, r.top() + 7.0, "▲")] {
                if on {
                    let b = egui::Rect::from_center_size(egui::pos2(r.center().x, y), egui::vec2(r.width(), 14.0));
                    ui.painter().rect_filled(b, 0.0, theme::BG1.gamma_multiply(0.92));
                    ui.painter().text(b.center(), egui::Align2::CENTER_CENTER, arrow, egui::FontId::proportional(9.0), theme::ACCENT);
                    // (it lies over the last button: a click goes on, too)
                    if ui.interact(b, ui.scope_id().with(arrow), egui::Sense::click()).clicked() {
                        let y = if arrow == "▼" { o.content_size.y - r.height() } else { 0.0 };
                        ui.data_mut(|d| d.insert_temp(to, y));
                        ui.ctx().request_repaint();
                    }
                }
            }
        });
        let tools = egui::Panel::left("tools")
            .resizable(true)
            .default_size(290.0)
            .min_size(220.0)
            .frame(egui::Frame::new().fill(theme::BG1).inner_margin(egui::Margin { left: 14, right: 9, top: 12, bottom: 12 }))
            .show(ui, |ui| fixed(ui, |ui| {
                self.left_panel(ui);
            }));
        self.tools_rect = tools.response.rect;
        if x11_hover || self.dnd_hover.is_some() {
            self.paint_drop_zones(&ctx, self.dnd_hover.or(pointer));
        }
        egui::Panel::right("props")
            .resizable(true)
            .default_size(316.0)
            .min_size(230.0)
            .frame(egui::Frame::new().fill(theme::BG1).inner_margin(egui::Margin { left: 14, right: 9, top: 12, bottom: 12 }))
            .show(ui, |ui| {
                fixed(ui, |ui| {
                    let mut area = egui::ScrollArea::vertical().auto_shrink(false);
                    // (another clip: from the top, where its name is)
                    if self.props_of != self.selected {
                        self.props_of = self.selected;
                        area = area.vertical_scroll_offset(0.0);
                    }
                    area.show(ui, |ui| self.properties(ui));
                });
            });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(theme::BG0)).show(ui, |ui| {
            self.canvas_ui(ui);
        });

        // (rfd panics when macOS has no file window to give)
        if let Err(e) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.dialogs(&ctx))) {
            if !cfg!(target_os = "macos") {
                std::panic::resume_unwind(e);
            }
            self.add_error("macOS didn't open its window for choosing a file. Try again; if it stays away, restart the Mac.".into());
        }
        // picking something lets go of what was picked before it
        if self.selected != self.picked.0 && self.selected.is_some() {
            self.range = None;
            if self.selected_zoom == self.picked.1 {
                self.selected_zoom = None;
            }
            if self.sel_anim.is_some_and(|a| self.selected.and_then(|id| self.project.clip(id)).is_none_or(|c| c.anims.iter().all(|x| x.id != a))) {
                self.sel_anim = None;
            }
        }
        self.picked = (self.selected, self.selected_zoom);
        self.track_undo(&ctx);
        self.update_preview(&ctx);
        if !crate::log::DIALOG.swap(false, std::sync::atomic::Ordering::Relaxed) {
            crate::log::slow("one picture of the window (it stood still)", self.frame_began.elapsed(), 0.4);
        }
        // web pages are opened our own way (see `links`)
        let mut pages = vec![];
        ctx.output_mut(|o| {
            o.commands.retain(|c| match c {
                egui::OutputCommand::OpenUrl(u) => {
                    pages.push(u.url.clone());
                    false
                }
                _ => true,
            })
        });
        pages.iter().for_each(|u| crate::links::open(u));
        if let Some(e) = crate::choose::failed() {
            self.add_error(e);
        }
        if let Some(u) = crate::links::failed() {
            ctx.copy_text(u.clone());
            self.add_error(format!("No web browser could be opened for this page:\n\n{u}\n\nThe address is copied: paste it in your browser."));
        }
    }
}

impl App {
    /// What was just said, for a few seconds where it can't be missed: over
    /// the timeline's edge. (It stays in the line at the bottom for longer.)
    fn say(&self, ctx: &egui::Context) {
        // (the countdown stands in the same place, and says it itself)
        if matches!(self.rec_state, RecState::Countdown(_)) {
            return;
        }
        const SHOWN: f32 = 4.0;
        let (text, since) = &self.status_was;
        let age = since.elapsed().as_secs_f32();
        // (not what is still going on, and not what can be seen anyway)
        if text.is_empty() || text.ends_with('…') || text.ends_with(" selected") || age > SHOWN || self.asking() {
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(if age > SHOWN - 0.6 { 30 } else { 200 }));
        let fade = ((SHOWN - age) / 0.5).clamp(0.0, 1.0);
        let at = egui::pos2(self.timeline_rect.center().x, self.timeline_rect.top() - 58.0);
        egui::Area::new(egui::Id::unique("said")).order(egui::Order::Foreground).interactable(false).pivot(egui::Align2::CENTER_BOTTOM).fixed_pos(at).show(ctx, |ui| {
            ui.set_opacity(fade);
            ui.set_max_width((self.timeline_rect.width() * 0.6).max(300.0));
            egui::Frame::new().fill(egui::Color32::from_rgb(32, 38, 50)).stroke(egui::Stroke::new(1.0, theme::ACCENT.linear_multiply(0.6))).corner_radius(10.0).inner_margin(egui::Margin::symmetric(14, 8)).show(ui, |ui| {
                ui.label(RichText::new(text).size(14.0).color(egui::Color32::WHITE));
            });
        });
    }
}
