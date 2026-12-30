//! The user guide, read inside CamTux. Its pages and pictures are those of
//! `docs/guide` (build.rs puts them in the program), so there is one guide,
//! and it always is about this version.

use crate::app::{App, LeftTab};
use crate::changelog::{Span, spans};
use crate::theme::{ACCENT, BG0, BG2, LINE, MUTED, TEXT};
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke, vec2};
use std::collections::HashMap;

// PAGES: &[(name, text)] and PICTURES: &[(name, png)]
include!(concat!(env!("OUT_DIR"), "/guide.rs"));

/// The page with the questions.
const HOME: &str = "README";

#[derive(Clone, Debug, PartialEq)]
enum Block {
    Title(u8, Vec<Span>),
    Text(Vec<Span>),
    /// How deep, its number (none: a dot), the words.
    Item(usize, Option<String>, Vec<Span>),
    Picture(String, f32),
    Table(Vec<Vec<Vec<Span>>>),
    Note(Vec<Span>),
    Question(String, Vec<Block>),
}

struct Page {
    name: &'static str,
    title: String,
    blocks: Vec<Block>,
    /// Its words in small letters, for the search.
    words: String,
}

/// A topic and its pages.
struct Topic {
    title: String,
    pages: Vec<usize>,
}

pub struct Guide {
    pages: Vec<Page>,
    topics: Vec<Topic>,
    at: usize,
    back: Vec<usize>,
    find: String,
    top: bool,
    /// The "?" it was opened with: the window stays off it.
    mark: Option<egui::Rect>,
    /// Where it was drawn last.
    pub shown: egui::Rect,
    pictures: HashMap<String, egui::TextureHandle>,
}

fn attr(s: &str, name: &str) -> Option<String> {
    s.split_once(&format!("{name}=\""))?.1.split_once('"').map(|(v, _)| v.to_string())
}

/// Where a link on a page leads: another page's name, or a web address.
fn target(page: &str, link: &str) -> Option<String> {
    if link.starts_with("https://") {
        return Some(link.into());
    }
    let mut at: Vec<&str> = page.split('/').collect();
    at.pop();
    let mut up = 0;
    for p in link.split('#').next()?.split('/') {
        match p {
            ".." if at.pop().is_none() => up += 1,
            ".." | "." | "" => {}
            p => at.push(p),
        }
    }
    let path = at.join("/");
    if up > 0 {
        // (out of the guide: the changelog, the licence)
        return Some(format!("https://github.com/Triwarr/camtux/blob/main/{path}"));
    }
    path.strip_suffix(".md").map(String::from)
}

fn parse(md: &str) -> Vec<Block> {
    let mut out: Vec<Block> = vec![];
    // (what the last line can go on with)
    let mut fresh = true;
    let mut lines = md.lines().peekable();
    while let Some(line) = lines.next() {
        let t = line.trim();
        let deep = (line.len() - line.trim_start().len()) / 2;
        let number = t.split_once(". ").filter(|(n, _)| n.len() < 3 && n.bytes().all(|b| b.is_ascii_digit()));
        if t.is_empty() {
            fresh = true;
            continue;
        }
        if t == "---" {
            break; // (the way to the next page is on the left)
        }
        if t == "<details>" {
            let mut inner = String::new();
            let mut q = String::new();
            for l in lines.by_ref() {
                if l.trim() == "</details>" {
                    break;
                }
                match l.trim().strip_prefix("<summary><b>") {
                    Some(s) => q = s.trim_end_matches("</b></summary>").into(),
                    None => {
                        inner.push_str(l);
                        inner.push('\n');
                    }
                }
            }
            out.push(Block::Question(q, parse(&inner)));
        } else if t.starts_with("<img") {
            if let Some(n) = attr(t, "src").and_then(|s| Some(s.rsplit('/').next()?.trim_end_matches(".png").to_string())) {
                out.push(Block::Picture(n, attr(t, "width").and_then(|w| w.parse().ok()).unwrap_or(0.0)));
            }
        } else if t.starts_with('<') {
        } else if t.starts_with('#') {
            let n = t.bytes().take_while(|b| *b == b'#').count();
            out.push(Block::Title(n as u8, spans(&t[n..].trim().replace("**", ""), true)));
        } else if t.starts_with('|') {
            let row = |l: &str| l.trim().trim_matches('|').split('|').map(|c| spans(c.trim(), true)).collect::<Vec<_>>();
            let mut rows = vec![row(t)];
            while let Some(l) = lines.next_if(|l| l.trim().starts_with('|')) {
                if !l.contains("---") {
                    rows.push(row(l));
                }
            }
            rows.retain(|r| r.iter().any(|c| !c.is_empty()));
            out.push(Block::Table(rows));
        } else if let Some(q) = t.strip_prefix('>') {
            let q = q.trim();
            if q.starts_with("[!") {
                out.push(Block::Note(vec![]));
            } else if let Some(Block::Note(n)) = out.last_mut() {
                n.extend(spans(q, true));
            }
        } else if let Some(i) = t.strip_prefix("- ") {
            out.push(Block::Item(deep, None, spans(i, true)));
        } else if let Some((n, i)) = number {
            out.push(Block::Item(deep, Some(format!("{n}.")), spans(i, true)));
        } else if fresh {
            out.push(Block::Text(spans(t, true)));
        } else if let Some(Block::Text(s) | Block::Item(_, _, s)) = out.last_mut() {
            s.push(Span::Plain(" ".into()));
            s.extend(spans(t, true));
        }
        fresh = false;
    }
    out
}

fn plain(s: &[Span]) -> String {
    s.iter().map(|s| match s { Span::Plain(t) | Span::Bold(t) | Span::Code(t) | Span::Link(t, _) => t.as_str() }).collect()
}

fn words(b: &[Block], out: &mut String) {
    for b in b {
        match b {
            Block::Title(_, s) | Block::Text(s) | Block::Item(_, _, s) | Block::Note(s) => out.push_str(&plain(s)),
            Block::Table(r) => r.iter().flatten().for_each(|c| out.push_str(&(plain(c) + " "))),
            Block::Question(q, b) => {
                out.push_str(q);
                out.push(' ');
                words(b, out);
            }
            Block::Picture(..) => {}
        }
        out.push(' ');
    }
}

impl Guide {
    pub fn new(page: &str) -> Self {
        let mut pages = vec![];
        let mut topics: Vec<Topic> = vec![];
        for (name, md) in PAGES {
            let md = md.replace('\r', "");
            let title = md.lines().find_map(|l| l.strip_prefix("# ")).unwrap_or(name).to_string();
            if name.ends_with("/README") {
                // (only gives its topic a name; the icon in front goes)
                topics.push(Topic { title: title.split_once(' ').map_or(title.clone(), |t| t.1.into()), pages: vec![] });
                continue;
            }
            // (from the title on; the list of topics is on the left)
            let body = md.split_once("\n# ").map_or(md.as_str(), |b| b.1);
            let body = body.split_once('\n').map_or("", |b| b.1);
            let body = body.split("\n## How do I").next().unwrap_or(body);
            let mut blocks = parse(body);
            // (what is only for getting around on the web page)
            blocks.retain(|b| !matches!(b, Block::Item(_, _, s) if matches!(s.first(), Some(Span::Link(_, to)) if to.starts_with('#'))) && !(*name == HOME && matches!(b, Block::Title(..))));
            let mut w = String::new();
            words(&blocks, &mut w);
            pages.push(Page { name, title, blocks, words: w.to_lowercase() });
        }
        // in the order of the guide's first page
        let home = PAGES.iter().find(|p| p.0 == HOME).map_or("", |p| p.1);
        let place = |n: &str| home.find(&format!("- [{}", n)).unwrap_or(0).max(home.rfind(&format!("]({n}.md)")).unwrap_or(0));
        pages.sort_by_key(|p| place(p.name));
        let folders: Vec<&str> = PAGES.iter().filter_map(|p| p.0.strip_suffix("/README")).collect();
        for (t, f) in topics.iter_mut().zip(folders) {
            t.pages = pages.iter().enumerate().filter(|(_, p)| p.name.split_once('/').is_some_and(|x| x.0 == f)).map(|(i, _)| i).collect();
        }
        let mut g = Self { pages, topics, at: 0, back: vec![], find: String::new(), top: true, mark: None, shown: egui::Rect::NOTHING, pictures: Default::default() };
        g.at = g.index(page).unwrap_or(0);
        g
    }

    fn index(&self, name: &str) -> Option<usize> {
        let folder = name.strip_suffix("/README");
        self.pages.iter().position(|p| p.name == name || folder.is_some_and(|f| p.name.strip_prefix(f).is_some_and(|r| r.starts_with('/'))))
    }

    fn go(&mut self, i: usize) {
        if i != self.at {
            self.back.push(std::mem::replace(&mut self.at, i));
        }
        self.top = true;
    }

    /// Pages with all these words, best first.
    fn found(&self) -> Vec<usize> {
        let f = self.find.to_lowercase();
        let ws: Vec<&str> = f.split_whitespace().collect();
        let mut v: Vec<(usize, usize)> = self
            .pages
            .iter()
            .enumerate()
            .filter(|(_, p)| ws.iter().all(|w| p.words.contains(w) || p.title.to_lowercase().contains(w)))
            .map(|(i, p)| (ws.iter().map(|w| if p.title.to_lowercase().contains(w) { 1000 } else { p.words.matches(w).count() }).sum(), i))
            .collect();
        v.sort_by_key(|(n, i)| (usize::MAX - n, *i));
        v.into_iter().map(|x| x.1).collect()
    }
}

/// A line of text; the link that was clicked, if any.
fn line(ui: &mut egui::Ui, spans: &[Span], size: f32, go: &mut Option<String>) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 2.0);
        for s in spans {
            let t = |t: &str| RichText::new(crate::system::keys(t)).size(size);
            match s {
                Span::Plain(x) => ui.label(t(x).color(TEXT)),
                Span::Bold(x) => ui.label(t(x).strong().color(Color32::WHITE)),
                Span::Code(x) => ui.label(t(x).monospace().color(Color32::WHITE)),
                Span::Link(x, to) => {
                    let r = ui.link(t(x));
                    if r.clicked() {
                        *go = Some(to.clone());
                    }
                    r
                }
            };
        }
    });
}

fn show(ui: &mut egui::Ui, blocks: &[Block], pictures: &mut HashMap<String, egui::TextureHandle>, go: &mut Option<String>) {
    const SIZE: f32 = 13.5;
    ui.spacing_mut().item_spacing.y = 6.0;
    ui.spacing_mut().interact_size.y = 0.0;
    for (n, b) in blocks.iter().enumerate() {
        match b {
            Block::Title(level, s) => {
                ui.add_space(10.0);
                ui.label(RichText::new(plain(s)).size(if *level < 3 { 16.5 } else { 14.5 }).strong().color(ACCENT));
            }
            Block::Text(s) => line(ui, s, SIZE, go),
            Block::Item(deep, number, s) => {
                ui.horizontal_top(|ui| {
                    ui.add_space(6.0 + 18.0 * *deep as f32);
                    ui.label(RichText::new(number.as_deref().unwrap_or("•")).size(SIZE).strong().color(ACCENT));
                    ui.vertical(|ui| line(ui, s, SIZE, go));
                });
            }
            Block::Note(s) => {
                egui::Frame::new().fill(BG2).stroke(Stroke::new(1.0, LINE)).corner_radius(CornerRadius::same(8)).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| line(ui, s, SIZE, go));
            }
            Block::Picture(name, width) => {
                if !pictures.contains_key(name)
                    && let Some((_, png)) = PICTURES.iter().find(|p| p.0 == name)
                    && let Ok(i) = eframe::icon_data::from_png_bytes(png)
                {
                    let img = egui::ColorImage::from_rgba_unmultiplied([i.width as usize, i.height as usize], &i.rgba);
                    pictures.insert(name.clone(), ui.ctx().load_texture(format!("guide-{name}"), img, egui::TextureOptions::LINEAR));
                }
                if let Some(t) = pictures.get(name) {
                    let s = t.resolution_vec2();
                    let w = if *width > 0.0 { *width } else { s.x }.min(ui.available_width());
                    ui.add(egui::Image::new(t).fit_to_exact_size(vec2(w, s.y * w / s.x)).corner_radius(6));
                }
            }
            Block::Table(rows) => {
                let cols = rows.iter().map(|r| r.len()).max().unwrap_or(1);
                let room = ui.available_width() - 12.0 * cols as f32;
                // (the first ones as narrow as their text)
                let wide = |c: usize| rows.iter().filter_map(|r| r.get(c)).map(|s| plain(s).chars().count()).max().unwrap_or(0) as f32 * 7.6 + 6.0;
                let mut widths: Vec<f32> = (0..cols).map(|c| wide(c).min(room / cols as f32 * 1.4)).collect();
                let over = widths.iter().sum::<f32>() - room;
                if over > 0.0 && let Some(l) = widths.last_mut() {
                    *l = (*l - over).max(120.0);
                }
                egui::Grid::new(("guide table", n)).num_columns(cols).striped(true).spacing([12.0, 6.0]).show(ui, |ui| {
                    for r in rows {
                        for (c, s) in r.iter().enumerate() {
                            ui.vertical(|ui| {
                                ui.set_width(widths[c]);
                                line(ui, s, 13.0, go);
                            });
                        }
                        ui.end_row();
                    }
                });
            }
            Block::Question(q, a) => {
                egui::CollapsingHeader::new(RichText::new(q).size(14.0).strong()).id_salt(("question", n)).show(ui, |ui| show(ui, a, pictures, go));
            }
        }
    }
}

/// The guide's page about a tool.
pub fn page_of(tab: LeftTab) -> &'static str {
    match tab {
        LeftTab::Media => "3-edit/import",
        LeftTab::Library | LeftTab::Annotations => "4-explain/text",
        LeftTab::Transitions => "4-explain/transitions",
        LeftTab::Behaviors | LeftTab::Animations => "4-explain/motion",
        LeftTab::Zoom => "4-explain/zoom",
        LeftTab::Effects => "4-explain/effects",
        LeftTab::Cursor => "4-explain/cursor",
        LeftTab::Audio => "5-sound/volume",
        LeftTab::Narration => "2-record/narration",
    }
}

impl App {
    pub fn open_guide(&mut self, page: &str) {
        match &mut self.guide {
            Some(g) => {
                g.mark = None;
                if let Some(i) = g.index(page) {
                    g.go(i);
                }
            }
            None => self.guide = Some(Guide::new(page)),
        }
    }

    /// A small "?" that opens the page about what it stands next to (when the
    /// tutorial is on).
    pub fn help_mark(&mut self, ui: &mut egui::Ui, page: &str) {
        if !self.tutorial {
            return;
        }
        let r = if ui.layout().is_horizontal() { mark(ui) } else { ui.horizontal(mark).inner };
        if r.clicked() {
            self.open_guide(page);
            if let Some(g) = &mut self.guide {
                g.mark = Some(r.rect);
            }
        }
    }

    /// The first time: does the user want the "?" marks?
    pub fn tutorial_window(&mut self, ctx: &egui::Context) {
        if !self.ask_tutorial || self.recover.is_some() || self.cut_off || self.unpack_ask.is_some() || self.pack_job.is_some() || self.error.is_some() || !self.leftovers.is_empty() {
            return;
        }
        let mut answer = None;
        let mut start = None;
        egui::Window::new("Would you like some help on the way?").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.horizontal_wrapped(|ui| {
                ui.label("CamTux can show a small");
                if mark(ui).clicked() {
                    (answer, start) = (Some(true), Some("1-start/window"));
                }
                ui.label("in every panel. Click one to read how that part works.");
            });
            ui.add_space(4.0);
            ui.label(RichText::new("You can switch them on or off at any time: Help › Enable tutorial.").color(MUTED).size(12.5));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.add(crate::theme::primary("Yes, show them")).clicked() {
                    answer = Some(true);
                }
                if ui.button("No, thanks").clicked() {
                    answer = Some(false);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.link("Make my first video").clicked() {
                        (answer, start) = (Some(true), Some("1-start/first-video"));
                    }
                });
            });
        });
        if let Some(on) = answer {
            self.set_tutorial(on);
            if let Some(p) = start {
                self.open_guide(p);
            }
        }
    }

    /// Remembered with the settings, whatever version comes next.
    pub fn set_tutorial(&mut self, on: bool) {
        (self.tutorial, self.ask_tutorial) = (on, false);
        self.remember_settings();
    }

    pub fn guide_window(&mut self, ctx: &egui::Context) {
        let Some(g) = &mut self.guide else { return };
        let mut open = true;
        let mut go = None;
        let (middle, room) = beside(ctx.content_rect(), g.mark);
        let size = room - vec2(60.0, 90.0);
        let (w, h) = (size.x.clamp(560.0, 980.0), size.y.clamp(200.0, 760.0));
        let win = egui::Window::new("User guide").id(egui::Id::unique(("guide window", w as i32, h as i32))).open(&mut open).collapsible(false).resizable(false).pivot(egui::Align2::CENTER_CENTER).fixed_pos(middle).order(egui::Order::Foreground).show(ctx, |ui| {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(210.0);
                    ui.add(egui::TextEdit::singleline(&mut g.find).hint_text("Search the guide").desired_width(196.0));
                    ui.add_space(4.0);
                    let searching = !g.find.trim().is_empty();
                    let mut chosen = None;
                    egui::ScrollArea::vertical().id_salt("guide topics").max_height(h - 74.0).min_scrolled_height(h - 74.0).show(ui, |ui| {
                        ui.set_width(198.0);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let mut entry = |ui: &mut egui::Ui, i: usize, name: &str| {
                            let on = i == g.at;
                            let b = egui::Button::new(RichText::new(name).size(12.5).color(if on { Color32::WHITE } else { TEXT })).wrap().fill(if on { BG2 } else { Color32::TRANSPARENT }).stroke(if on { Stroke::new(1.0, ACCENT) } else { Stroke::NONE });
                            if ui.add(b).clicked() {
                                chosen = Some(i);
                            }
                        };
                        if searching {
                            let v = g.found();
                            if v.is_empty() {
                                ui.label(RichText::new("Nothing found. Try another word.").color(MUTED));
                            }
                            for i in v {
                                entry(ui, i, if g.pages[i].name == HOME { "Questions and answers" } else { &g.pages[i].title });
                            }
                        } else {
                            if let Some(i) = g.index(HOME) {
                                entry(ui, i, "Questions and answers");
                            }
                            for t in &g.topics {
                                ui.add_space(8.0);
                                ui.label(RichText::new(&t.title).size(12.0).strong().color(ACCENT));
                                for i in &t.pages {
                                    entry(ui, *i, &g.pages[*i].title);
                                }
                            }
                        }
                    });
                    if let Some(i) = chosen {
                        g.go(i);
                    }
                    ui.add_space(4.0);
                    if ui.link(RichText::new("Read it in the browser").size(11.5)).clicked() {
                        go = Some(crate::links::GUIDE.to_string());
                    }
                });
                egui::Frame::new().fill(BG0).stroke(Stroke::new(1.0, LINE)).corner_radius(CornerRadius::same(10)).inner_margin(Margin::symmetric(18, 14)).show(ui, |ui| {
                    ui.vertical(|ui| {
                        let wide = w - 270.0;
                        ui.set_width(wide);
                        ui.horizontal(|ui| {
                            if !g.back.is_empty() && ui.button("⬅").on_hover_text("Back").clicked() {
                                g.at = g.back.pop().unwrap_or(0);
                                g.top = true;
                            }
                            let p = &g.pages[g.at];
                            ui.label(RichText::new(if p.name == HOME { "Questions and answers" } else { &p.title }).size(20.0).strong().color(Color32::WHITE));
                        });
                        ui.add_space(4.0);
                        let mut area = egui::ScrollArea::vertical().id_salt(("guide page", g.at)).max_height(h - 70.0).min_scrolled_height(h - 70.0);
                        if std::mem::take(&mut g.top) {
                            area = area.vertical_scroll_offset(0.0);
                        }
                        area.show(ui, |ui| {
                            ui.set_width(wide - 16.0);
                            show(ui, &g.pages[g.at].blocks, &mut g.pictures, &mut go);
                            ui.add_space(12.0);
                        });
                    });
                });
            });
        });
        if let Some(r) = win {
            g.shown = r.response.rect;
        }
        if let Some(l) = go
            && let Some(to) = target(g.pages[g.at].name, &l)
        {
            if to.ends_with("CHANGELOG.md") {
                self.open_changelog();
            } else if to.starts_with("https://") {
                crate::links::open(&to);
            } else if let Some(i) = g.index(&to) {
                g.go(i);
            }
        }
        if !open {
            self.guide = None;
        }
    }
}

/// The middle and the size of the room for the guide: all of the window, or
/// the largest part next to a "?".
fn beside(all: egui::Rect, mark: Option<egui::Rect>) -> (egui::Pos2, egui::Vec2) {
    let Some(m) = mark.map(|m| m.expand(4.0)) else { return (all.center(), all.size() - vec2(60.0, 50.0)) };
    let mut sides = [all, all, all, all];
    sides[0].min.x = m.right();
    sides[1].max.x = m.left();
    sides[2].max.y = m.top();
    sides[3].min.y = m.bottom();
    // (it needs some width and height to be of use)
    let good = |r: &egui::Rect| ((r.width() / 660.0).min(1.0) * (r.height() / 420.0).min(1.0), r.area());
    let r = sides.into_iter().max_by(|a, b| good(a).partial_cmp(&good(b)).unwrap_or(std::cmp::Ordering::Equal)).unwrap_or(all);
    (r.center(), r.size())
}

/// The "?" itself.
fn mark(ui: &mut egui::Ui) -> egui::Response {
    let b = egui::Button::new(RichText::new("?").size(12.0).strong().color(BG0)).fill(ACCENT).corner_radius(10).min_size(vec2(20.0, 20.0));
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(3.0, 0.0);
        ui.spacing_mut().interact_size.y = 20.0;
        ui.add(b).on_hover_text("How this works")
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every page is there, every link leads somewhere, every picture exists.
    #[test]
    fn the_guide_holds_together() {
        let g = Guide::new(HOME);
        assert_eq!(g.topics.len(), 8);
        assert!(g.topics.iter().all(|t| !t.pages.is_empty()));
        assert_eq!(g.topics.iter().map(|t| t.pages.len()).sum::<usize>() + 1, g.pages.len());
        assert_eq!(g.pages[g.topics[0].pages[0]].name, "1-start/install");
        fn check(g: &Guide, page: &str, b: &[Block]) {
            let links = |s: &[Span]| {
                for l in s {
                    if let Span::Link(_, to) = l {
                        let t = target(page, to).unwrap_or_else(|| panic!("{page}: {to}"));
                        assert!(t.starts_with("https://") || g.index(&t).is_some(), "{page}: {to} -> {t}");
                    }
                    assert!(!matches!(l, Span::Plain(p) if p.contains("](") || p.contains("**") || p.contains("<img")), "{page}: {l:?}");
                }
            };
            for b in b {
                match b {
                    Block::Title(_, s) | Block::Text(s) | Block::Item(_, _, s) | Block::Note(s) => links(s),
                    Block::Table(r) => r.iter().flatten().for_each(|c| links(c)),
                    Block::Picture(n, _) => assert!(PICTURES.iter().any(|p| p.0 == n), "{page}: no picture {n}"),
                    Block::Question(q, a) => {
                        assert!(q.len() > 5 && !a.is_empty());
                        check(g, page, a);
                    }
                }
            }
        }
        for p in &g.pages {
            assert!(!p.blocks.is_empty(), "{} is empty", p.name);
            check(&g, p.name, &p.blocks);
        }
        assert!(g.pages[0].blocks.iter().filter(|b| matches!(b, Block::Question(..))).count() > 10);
        for t in [LeftTab::Media, LeftTab::Library, LeftTab::Transitions, LeftTab::Behaviors, LeftTab::Zoom, LeftTab::Effects, LeftTab::Cursor, LeftTab::Audio, LeftTab::Narration] {
            assert!(g.index(page_of(t)).is_some());
        }
    }

    #[test]
    fn searching_finds_the_right_page() {
        let mut g = Guide::new(HOME);
        for (w, page) in [("blur", "4-explain/arrows-blur"), ("wayland shortcut", "2-record/shortcut"), ("pauses", "5-sound/silences"), ("7-zip", "7-export-save/save-project")] {
            g.find = w.into();
            let v = g.found();
            assert!(v.iter().take(3).any(|i| g.pages[*i].name == page), "{w}: {:?}", v.iter().map(|i| g.pages[*i].name).collect::<Vec<_>>());
        }
        g.find = "xyzzy".into();
        assert!(g.found().is_empty());
    }
}
