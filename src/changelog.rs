//! What's new: the changelog, read inside CamTux.

use crate::app::App;
use crate::theme::{ACCENT, BG0, BG2, LINE, MUTED, TEXT};
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke, vec2};

/// The changelog of this CamTux.
const OURS: &str = include_str!("../CHANGELOG.md");

/// One version's part of the changelog.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub version: String,
    pub date: String,
    blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq)]
enum Block {
    Title(Vec<Span>),
    Text(Vec<Span>),
    Item(usize, Vec<Span>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Span {
    Plain(String),
    Bold(String),
    Code(String),
    Link(String, String),
}

/// The versions in a changelog, in its order (newest first).
fn sections(md: &str) -> Vec<Section> {
    let md = md.replace('\r', "");
    let mut out: Vec<(String, String, Vec<&str>)> = vec![];
    for line in md.lines() {
        if let Some(t) = line.strip_prefix("## ") {
            let mut w = t.split_whitespace();
            let version = w.next().unwrap_or("").trim_start_matches('v').to_string();
            let date = w.find(|x| x.starts_with("20")).unwrap_or("").to_string();
            out.push((version, date, vec![]));
        } else if let Some(s) = out.last_mut() {
            s.2.push(line);
        }
    }
    out.into_iter().map(|(version, date, lines)| Section { version, date, blocks: blocks(&lines) }).collect()
}

/// The part of the Markdown that changelogs use: headings, lists, wrapped
/// paragraphs.
fn blocks(lines: &[&str]) -> Vec<Block> {
    enum Raw {
        Title,
        Text,
        Item(usize),
    }
    let mut raw: Vec<(Raw, String)> = vec![];
    let mut fresh = true;
    for (i, line) in lines.iter().enumerate() {
        let t = line.trim();
        let deep = line.len() - line.trim_start().len();
        if t.is_empty() {
            fresh = true;
        } else if t.starts_with('#') {
            raw.push((Raw::Title, t.trim_start_matches('#').trim().into()));
            fresh = true;
        } else if let Some(item) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
            raw.push((Raw::Item(deep / 2), item.into()));
            fresh = false;
        } else if fresh || raw.is_empty() {
            // a line of its own right above a list is that list's title
            let titled = lines.get(i + 1).is_some_and(|n| n.starts_with("- ")) && !t.ends_with(['.', ':', '!']);
            raw.push((if titled { Raw::Title } else { Raw::Text }, t.into()));
            fresh = false;
        } else if let Some(l) = raw.last_mut() {
            l.1.push(' ');
            l.1.push_str(t);
        }
    }
    raw.into_iter()
        .map(|(k, s)| match k {
            Raw::Title => Block::Title(spans(&s, false)),
            Raw::Text => Block::Text(spans(&s, false)),
            Raw::Item(n) => Block::Item(n.min(3), spans(&s, false)),
        })
        .collect()
}

/// `inside`: links that don't lead to the web are kept as well.
pub fn spans(s: &str, inside: bool) -> Vec<Span> {
    let mut out: Vec<Span> = vec![];
    let mut plain = String::new();
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        let found = if let Some(r) = rest.strip_prefix("**") {
            r.split_once("**").map(|(a, b)| (Span::Bold(a.replace('`', "")), b))
        } else if let Some(r) = rest.strip_prefix('`') {
            r.split_once('`').map(|(a, b)| (Span::Code(a.into()), b))
        } else if let Some(r) = rest.strip_prefix('[') {
            r.split_once("](").and_then(|(text, r)| r.split_once(')').map(|(to, b)| (text, to, b))).filter(|(text, ..)| !text.contains(['[', ']'])).map(|(text, to, b)| {
                // (only the web: a changelog has no business opening files)
                let span = if inside || to.starts_with("https://") { Span::Link(text.into(), to.into()) } else { Span::Plain(text.into()) };
                (span, b)
            })
        } else {
            None
        };
        match found {
            Some((span, r)) => {
                if !plain.is_empty() {
                    out.push(Span::Plain(std::mem::take(&mut plain)));
                }
                out.push(span);
                rest = r;
            }
            None => {
                plain.push(c);
                rest = &rest[c.len_utf8()..];
            }
        }
    }
    if !plain.is_empty() {
        out.push(Span::Plain(plain));
    }
    out
}

fn line(ui: &mut egui::Ui, spans: &[Span], size: f32) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
        for s in spans {
            match s {
                Span::Plain(t) => ui.label(RichText::new(t).size(size).color(TEXT)),
                Span::Bold(t) => ui.label(RichText::new(t).size(size).strong().color(Color32::WHITE)),
                Span::Code(t) => ui.label(RichText::new(t).size(size - 0.5).monospace().color(Color32::WHITE)),
                Span::Link(t, to) => ui.hyperlink_to(RichText::new(t).size(size), to),
            };
        }
    });
}

/// One version's changes.
fn show(ui: &mut egui::Ui, s: &Section, size: f32) {
    ui.spacing_mut().item_spacing.y = 5.0;
    // (rows as high as their text, not as a button)
    ui.spacing_mut().interact_size.y = 0.0;
    for (i, b) in s.blocks.iter().enumerate() {
        match b {
            Block::Title(t) => {
                if i > 0 {
                    ui.add_space(8.0);
                }
                let text: String = t.iter().map(|s| match s { Span::Plain(t) | Span::Bold(t) | Span::Code(t) | Span::Link(t, _) => t.as_str() }).collect();
                ui.label(RichText::new(text).size(size + 1.5).strong().color(ACCENT));
            }
            Block::Text(t) => {
                line(ui, t, size);
                ui.add_space(4.0);
            }
            Block::Item(deep, t) => {
                ui.horizontal_top(|ui| {
                    ui.add_space(6.0 + 14.0 * *deep as f32);
                    ui.label(RichText::new("•").size(size).color(ACCENT));
                    ui.vertical(|ui| line(ui, t, size));
                });
            }
        }
    }
}

/// The window's contents while it is open.
pub struct Changelog {
    all: Vec<Section>,
    chosen: usize,
    /// Scroll back to the top (another version was chosen).
    top: bool,
}

impl Changelog {
    /// Everything there is to read: the newest CamTux's changelog, if an
    /// update was found, or this one's.
    pub fn new(release: Option<&crate::update::Release>) -> Self {
        let mut all = release.and_then(|r| r.changelog.as_deref()).map(sections).unwrap_or_default();
        // (it couldn't be fetched, or isn't one)
        if !all.iter().any(|s| s.version == crate::update::CURRENT) {
            all = sections(OURS);
        }
        if let Some(r) = release
            && !all.iter().any(|s| s.version == r.version)
        {
            let lines: Vec<&str> = r.notes.lines().collect();
            all.insert(0, Section { version: r.version.clone(), date: String::new(), blocks: blocks(&lines) });
        }
        let chosen = release.and_then(|r| all.iter().position(|s| s.version == r.version)).or_else(|| all.iter().position(|s| s.version == crate::update::CURRENT)).unwrap_or(0);
        Self { all, chosen, top: true }
    }
}

/// The new version's changes, for the update window.
pub fn show_notes(ui: &mut egui::Ui, notes: &str) {
    let lines: Vec<&str> = notes.lines().collect();
    ui.set_max_width(ui.available_width() - 14.0);
    show(ui, &Section { version: String::new(), date: String::new(), blocks: blocks(&lines) }, 12.5);
}

impl App {
    /// Open the changelog: on the update's version, if there is one.
    pub fn open_changelog(&mut self) {
        self.changelog = Some(Changelog::new(self.updater.found()));
    }

    pub fn changelog_window(&mut self, ctx: &egui::Context) {
        let Some(log) = &mut self.changelog else { return };
        let mut open = true;
        let room = (ctx.content_rect().height() - 150.0).clamp(220.0, 560.0);
        egui::Window::new("What's new in CamTux").open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(150.0);
                    egui::ScrollArea::vertical().id_salt("versions").max_height(room).min_scrolled_height(room).show(ui, |ui| {
                        ui.set_width(138.0);
                        for (i, s) in log.all.iter().enumerate() {
                            let on = i == log.chosen;
                            let new = crate::update::newer(&s.version, crate::update::CURRENT);
                            let note = if new { "new" } else if s.version == crate::update::CURRENT { "yours" } else { "" };
                            let r = ui.add(
                                egui::Button::new(RichText::new(&s.version).size(13.5).color(if on { Color32::WHITE } else { TEXT }))
                                    .shortcut_text(RichText::new(note).size(11.0).color(if new { ACCENT } else { MUTED }))
                                    .fill(if on { BG2 } else { Color32::TRANSPARENT })
                                    .stroke(if on { Stroke::new(1.0, ACCENT) } else { Stroke::NONE })
                                    .min_size(vec2(130.0, 28.0)),
                            );
                            if r.clicked() {
                                log.chosen = i;
                                log.top = true;
                            }
                        }
                    });
                });
                let Some(s) = log.all.get(log.chosen) else { return };
                egui::Frame::new().fill(BG0).stroke(Stroke::new(1.0, LINE)).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(16, 12)).show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.set_width(540.0);
                        let mut a = egui::ScrollArea::vertical().id_salt("changes").max_height(room - 24.0).min_scrolled_height(room - 24.0).auto_shrink([false, false]);
                        if std::mem::take(&mut log.top) {
                            a = a.vertical_scroll_offset(0.0);
                        }
                        a.show(ui, |ui| {
                            ui.set_width(520.0);
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(format!("CamTux {}", s.version)).size(19.0).strong().color(Color32::WHITE));
                                ui.label(RichText::new(&s.date).size(12.0).color(MUTED));
                            });
                            ui.add_space(4.0);
                            show(ui, s, 13.0);
                        });
                    });
                });
            });
        });
        if !open {
            self.changelog = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_changelog_is_readable() {
        let all = sections(OURS);
        assert_eq!(all[0].version, crate::update::CURRENT, "the changelog begins with this version");
        assert!(all.len() > 15 && all.iter().all(|s| s.date.len() == 10 && !s.blocks.is_empty()), "{:?}", all.iter().map(|s| (&s.version, &s.date)).collect::<Vec<_>>());
        // nothing of the Markdown is left over
        for s in &all {
            for b in &s.blocks {
                let (Block::Title(v) | Block::Text(v) | Block::Item(_, v)) = b;
                for t in v {
                    if let Span::Plain(t) | Span::Bold(t) = t {
                        assert!(!t.contains("**") && !t.contains("](") && !t.contains('`'), "{}: {t}", s.version);
                    }
                }
            }
        }
    }

    #[test]
    fn markdown_as_changelogs_use_it() {
        let s = sections("# Changelog\n\n## 1.2.0 — 2026-01-02\n\n**Big** news\nwith `code`.\n\nPlayback\n- one\n  goes on\n  - deeper\n- see [#4](https://x.y/4) and [a file](file:///etc)\n\n## 1.1.0\n- old\n");
        assert_eq!((s.len(), s[0].version.as_str(), s[0].date.as_str(), s[1].version.as_str()), (2, "1.2.0", "2026-01-02", "1.1.0"));
        let p = |t: &str| Span::Plain(t.into());
        assert_eq!(
            s[0].blocks,
            [
                Block::Text(vec![Span::Bold("Big".into()), p(" news with "), Span::Code("code".into()), p(".")]),
                Block::Title(vec![p("Playback")]),
                Block::Item(0, vec![p("one goes on")]),
                Block::Item(1, vec![p("deeper")]),
                Block::Item(0, vec![p("see "), Span::Link("#4".into(), "https://x.y/4".into()), p(" and "), p("a file")]),
            ]
        );
        assert_eq!(spans("a [ b ** c ` d", false), [p("a [ b ** c ` d")]);
    }

    /// The update's changelog has every version since this one; without it,
    /// its release notes come first.
    #[test]
    fn the_newest_version_comes_first() {
        let release = |changelog: Option<String>| crate::update::Release::for_test("999.0.0", "Big\n- things", changelog);
        let l = Changelog::new(Some(&release(Some(format!("## 999.0.0 — 2027-01-01\n- x\n\n## 998.0.0 — 2026-12-30\n- y\n\n{OURS}")))));
        assert_eq!((l.all[0].version.as_str(), l.all[1].version.as_str(), l.chosen), ("999.0.0", "998.0.0", 0));
        for other in [None, Some("<html>404</html>".to_string())] {
            let l = Changelog::new(Some(&release(other)));
            assert_eq!((l.all[0].version.as_str(), l.all[1].version.as_str(), l.chosen), ("999.0.0", crate::update::CURRENT, 0));
        }
        let l = Changelog::new(None);
        assert_eq!(l.all[l.chosen].version, crate::update::CURRENT);
    }
}
