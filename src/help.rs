//! The Help menu and its windows: keyboard shortcuts and About.

use crate::app::{ACCENT, App};
use crate::theme::{BG0, BG2, BG3, LINE, MUTED, TEXT};
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke, vec2};

const REPO: &str = "https://github.com/Triwarr/camtux";

/// The shortcuts, by what they're for. Keys that go together are joined by
/// "+", alternatives separated by a space; words after `~` are not keys.
type Group = (&'static str, &'static [(&'static str, &'static str)]);

/// `@split` is the key that does that now (see `keymap`).
const LEFT: &[Group] = &[
    ("Playback", &[
        ("@play", "Play / pause"),
        ("@playsel", "Play the selection"),
        ("@jback @kstop @lplay", "Back 5 s / stop / play"),
        ("@left @right", "One frame back / forward"),
        ("@home @end", "Start / end"),
    ]),
    ("Recording", &[
        ("@record", "New recording, or stop"),
        (crate::system::HOTKEY, "Start / stop from any program"),
        (crate::system::PAUSE_KEY, "Pause, from any program"),
        ("Esc", "Cancel the countdown"),
    ]),
    ("Project", &[
        ("@new", "New"),
        ("@open", "Open"),
        ("@save", "Save"),
        ("@saveas", "Save as"),
        ("@import", "Import media"),
        ("@export", "Export"),
        ("@quit", "Quit"),
    ]),
];

const RIGHT: &[Group] = &[
    ("Editing", &[
        ("@split", "Split at the playhead"),
        ("@delete", "Delete, leave a gap"),
        ("@rippledel", "Delete and close the gap"),
        ("@cut", "Cut (a range: closes the gap)"),
        ("@copy @paste", "Copy / paste"),
        ("@dup", "Duplicate"),
        ("@group @ungroup", "Group / ungroup"),
        ("@freeze", "Freeze the frame for 3 s"),
        ("@undo @redo", "Undo / redo"),
        ("Esc", "Deselect"),
    ]),
    ("Selecting clips", &[
        ("Ctrl+~click", "One more, or one less"),
        ("Shift+~click", "Everything up to there"),
        ("Alt+~click", "Only this one of a group"),
        ("~Drag an empty lane", "What is in the box"),
        ("@all", "Everything"),
        ("@after", "All after it on its track"),
        ("@after-all", "All after it, all tracks"),
        ("Shift+~drag a clip", "Push all that comes after along"),
    ]),
    ("Timeline", &[
        ("Ctrl+~wheel", "Zoom at the pointer"),
        ("~Wheel", "Move through time"),
        ("Shift+~drag the ruler", "Select a range"),
        ("@marker", "Add a marker"),
        ("@prevmarker @nextmarker", "Previous / next marker"),
        ("~Double-click its line", "Volume point: add, remove"),
    ]),
];

/// One key, drawn like the cap of one.
fn key_cap(ui: &mut egui::Ui, key: &str) {
    egui::Frame::new()
        .fill(BG3)
        .stroke(Stroke::new(1.0, Color32::from_rgb(70, 76, 92)))
        .corner_radius(CornerRadius::same(5))
        .inner_margin(Margin::symmetric(6, 1))
        .shadow(egui::Shadow { offset: [0, 2], blur: 0, spread: 0, color: Color32::from_black_alpha(130) })
        .show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(key).size(11.5).strong().color(TEXT)).selectable(false));
        });
}

/// Splits "Ctrl+Shift+S" and "Shift+~drag the ruler" into caps and words.
fn parts(keys: &str) -> Vec<Vec<(String, bool)>> {
    let now: Vec<String> = keys.split(' ').map(|k| k.strip_prefix('@').map_or_else(|| k.to_string(), |id| crate::keymap::of(id).first().map_or("–".into(), |b| b.plain()))).collect();
    let mut v = split_keys(&now.join(" "));
    if cfg!(target_os = "macos") {
        // (there it is ⇧⌘S)
        for k in v.iter_mut().filter(|k| k.len() > 2 && k[0].0 == "Ctrl" && k[1].0 == "Shift") {
            k.swap(0, 1);
        }
        for (k, _) in v.iter_mut().flatten().filter(|k| k.1) {
            *k = match k.as_str() {
                "Ctrl" | "Cmd" => "⌘".into(),
                "Shift" => "⇧".into(),
                "Del" => "⌫".into(),
                "Home" => "fn ←".into(),
                "End" => "fn →".into(),
                k => k.into(),
            };
        }
    }
    v
}

fn split_keys(keys: &str) -> Vec<Vec<(String, bool)>> {
    // words are one alternative, spaces and all
    if let Some((before, word)) = keys.split_once('~') {
        let mut v: Vec<(String, bool)> = before.split('+').filter(|k| !k.is_empty()).map(|k| (k.to_string(), true)).collect();
        v.push((word.to_string(), false));
        return vec![v];
    }
    keys.split(' ').map(|k| k.split('+').map(|k| (k.to_string(), true)).collect()).collect()
}

/// (Inside a layout that runs from right to left: the last key first.)
pub fn keys(ui: &mut egui::Ui, text: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (i, alt) in parts(text).into_iter().rev().enumerate() {
            if i > 0 {
                ui.add_space(4.0);
            }
            for (j, (k, cap)) in alt.into_iter().rev().enumerate() {
                if j > 0 && !cfg!(target_os = "macos") {
                    ui.label(RichText::new("+").size(11.0).color(MUTED));
                }
                if cap {
                    key_cap(ui, &k);
                } else {
                    ui.label(RichText::new(k).size(12.5).color(TEXT));
                }
            }
        }
    });
}

fn column(ui: &mut egui::Ui, groups: &[Group]) {
    ui.vertical(|ui| {
        ui.set_width(350.0);
        for (title, rows) in groups {
            egui::Frame::new().fill(BG0).stroke(Stroke::new(1.0, LINE)).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(14, 11)).show(ui, |ui| {
                ui.set_width(322.0);
                ui.label(RichText::new(*title).size(13.5).strong().color(ACCENT));
                ui.add_space(3.0);
                // (only where it works: not on Wayland)
                for (k, what) in rows.iter().filter(|r| (r.0 != crate::system::HOTKEY || crate::system::hotkey_works()) && (r.0 != crate::system::PAUSE_KEY || crate::system::pause_key_works())) {
                    // (the keys first: people can make them long)
                    ui.allocate_ui_with_layout(vec2(322.0, 22.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // (laid out from the right as one block)
                        ui.horizontal(|ui| keys(ui, k));
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(egui::Label::new(RichText::new(*what).size(12.5).color(TEXT)).truncate());
                        });
                    });
                }
            });
            ui.add_space(6.0);
        }
    });
}

impl App {
    pub fn help_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(230.0);
        if ui.add(egui::Button::new("⌨  Keyboard shortcuts…").shortcut_text("F1")).clicked() {
            self.show_shortcuts = true;
            ui.close();
        }
        if ui.button("📖  User guide").on_hover_text("Questions and answers, and how to do things step by step").clicked() {
            self.open_guide("README");
            ui.close();
        }
        let mut on = self.tutorial;
        if ui.checkbox(&mut on, "Enable tutorial").on_hover_text("Small ? marks in every panel that open the page about it").changed() {
            self.set_tutorial(on);
        }
        if ui.button("💬  Report a problem or idea…").on_hover_text("Opens a new issue on GitHub in your browser, with your version of CamTux and what kind of computer you have filled in. Nothing is sent before you press the button there.").clicked() {
            crate::links::report(false);
            ui.close();
        }
        if ui.button("📋  Save log for a report…").on_hover_text("How long things took, and what kind of computer this is. No file names, nothing from your projects. Attach it to a report when CamTux is slow or hangs.").clicked() {
            ui.close();
            self.save_log();
        }
        ui.separator();
        if ui.button("✨  What's new…").on_hover_text("The changelog").clicked() {
            self.open_changelog();
            ui.close();
        }
        self.update_menu(ui);
        ui.separator();
        if ui.button("ℹ  About CamTux").clicked() {
            self.show_about = true;
            ui.close();
        }
    }

    /// A copy of the log, and the folder it is in, ready to be dragged to a
    /// report.
    pub fn save_log(&mut self) {
        let d = self.dialog("Save log for a report").add_filter("Text", &["txt"]).set_file_name(format!("camtux-log-{}.txt", crate::system::stamp()));
        let Some(p) = d.save_file().and_then(|p| self.with_ending(p, "txt")) else { return };
        match std::fs::write(&p, crate::log::text()) {
            Ok(()) => {
                self.status = format!("Saved {}: drag it into your report on GitHub", p.display());
                crate::proc::show(&p);
            }
            Err(e) => self.error = Some(format!("The log could not be saved: {e}")),
        }
    }

    /// CamTux was cut off last time: offer to report that. Only an offer.
    fn cut_off_window(&mut self, ctx: &egui::Context) {
        if !self.cut_off || self.recover.is_some() || self.unpack_ask.is_some() || self.pack_job.is_some() || self.error.is_some() || !self.leftovers.is_empty() {
            return;
        }
        let mut done = false;
        egui::Window::new("CamTux didn't close properly last time").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.set_width(430.0);
            ui.label("Do you want to report it on GitHub, so that it can be fixed?");
            ui.add_space(4.0);
            ui.label(RichText::new("The report opens in your browser with the end of CamTux's log and what kind of computer you have: how long things took, no file names, nothing from your projects. You can read and change it there, and nothing is sent before you press the button on that page. (It takes a GitHub account.)").color(MUTED).size(12.5));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add(crate::theme::primary("Report it…")).clicked() {
                    crate::links::report(true);
                    done = true;
                }
                if ui.button("Save the log…").clicked() {
                    self.save_log();
                    done = true;
                }
                if ui.button("Not now").clicked() {
                    done = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(RichText::new("Don't ask again").color(MUTED)).clicked() {
                        self.never_report = true;
                        self.remember_settings();
                        done = true;
                    }
                });
            });
        });
        if done {
            self.cut_off = false;
        }
    }

    pub fn help_windows(&mut self, ctx: &egui::Context) {
        self.cut_off_window(ctx);
        if self.show_shortcuts {
            let mut open = true;
            let room = ctx.content_rect().height() - 150.0;
            egui::Window::new("Keyboard shortcuts").open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                if ui.button("Choose other keys…").clicked() {
                    self.settings = Some(crate::app::settings::Page::Keys);
                    self.show_shortcuts = false;
                }
                egui::ScrollArea::vertical().max_height(room.max(200.0)).min_scrolled_height(room.max(200.0)).show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        column(ui, LEFT);
                        ui.add_space(4.0);
                        column(ui, RIGHT);
                    });
                });
            });
            self.show_shortcuts &= open;
        }
        if self.show_about {
            let mut open = true;
            let mut changes = false;
            egui::Window::new("About CamTux").open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.set_width(360.0);
                ui.vertical_centered(|ui| {
                    ui.add_space(8.0);
                    let logo = self
                        .about_tex
                        .get_or_insert_with(|| {
                            let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icons/camtux-256.png")).unwrap_or_default();
                            let img = egui::ColorImage::from_rgba_unmultiplied([icon.width as usize, icon.height as usize], &icon.rgba);
                            ctx.load_texture("camtux-about", img, egui::TextureOptions::LINEAR)
                        })
                        .clone();
                    ui.add(egui::Image::new(&logo).fit_to_exact_size(vec2(112.0, 112.0)));
                    ui.add_space(6.0);
                    ui.label(RichText::new("CamTux").size(24.0).strong().color(Color32::WHITE));
                    ui.label(RichText::new("Screen recorder and video editor").color(MUTED));
                    ui.add_space(6.0);
                    egui::Frame::new().fill(BG2).stroke(Stroke::new(1.0, LINE)).corner_radius(CornerRadius::same(12)).inner_margin(Margin::symmetric(12, 4)).show(ui, |ui| {
                        ui.label(RichText::new(format!("Version {}", crate::update::CURRENT)).strong().color(ACCENT));
                    });
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        let w = 3.0 * 100.0 + 2.0 * 8.0;
                        ui.add_space((ui.available_width() - w).max(0.0) / 2.0);
                        let button = |ui: &mut egui::Ui, text: &str| ui.add(egui::Button::new(text).min_size(vec2(100.0, 28.0))).clicked();
                        if button(ui, "Website") {
                            ctx.open_url(egui::OpenUrl::new_tab(REPO));
                        }
                        changes = button(ui, "What's new");
                        if button(ui, "Licence") {
                            ctx.open_url(egui::OpenUrl::new_tab(format!("{REPO}/blob/main/LICENSE")));
                        }
                    });
                    ui.add_space(8.0);
                    ui.label(RichText::new("Free software under the GNU GPL, version 3 or later.\nCopyright © 2026 Triwar Design. Uses FFmpeg for video and sound.").size(11.5).color(MUTED));
                    ui.add_space(4.0);
                });
            });
            self.show_about = open && !changes;
            if changes {
                self.open_changelog();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_read_as_keys_and_words() {
        let p = split_keys("Ctrl+C Ctrl+V");
        assert_eq!(p.len(), 2);
        assert_eq!(p[0], [("Ctrl".into(), true), ("C".into(), true)]);
        assert_eq!(split_keys("Shift+~drag the ruler"), [vec![("Shift".into(), true), ("drag the ruler".into(), false)]]);
        assert_eq!(parts("[ ]").len(), 2);
    }
}
