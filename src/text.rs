//! Text layout: which font each character comes from, how a script's letters
//! join and stack, which way they run, and where lines break.
//!
//! The chosen font is used for everything it has. What it lacks (other
//! scripts, symbols) comes from other fonts on the system, and emoji come from
//! the emoji pack when that is installed.

use ab_glyph::{Font as _, FontArc, FontRef, GlyphId, PxScale, ScaleFont as _, VariableFont as _};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// One font face, for shaping and for drawing.
pub struct Face {
    pub ab: FontArc,
    hb: harfrust::Font,
}

impl Face {
    fn load(path: &Path, index: u32, bold: bool) -> Option<Face> {
        Face::from_bytes(font_bytes(path)?, index, bold)
    }

    fn from_bytes(data: &'static [u8], index: u32, bold: bool) -> Option<Face> {
        let mut ab = FontRef::try_from_slice_and_index(data, index).ok()?;
        let mut hb = harfrust::Font::new(data, index)?;
        // one file for all weights: ask it for the bold one
        if bold && ab.variations().iter().any(|v| &v.tag == b"wght") {
            ab.set_variation(b"wght", 700.0);
            hb = hb.instance_builder().variations([("wght", 700.0)]).build();
        }
        Some(Face { ab: FontArc::new(ab), hb })
    }

    /// Has the font something to draw for this character? (Colour emoji
    /// fonts often have only pictures, which can't be drawn as outlines.)
    fn has(&self, c: char) -> bool {
        let id = self.ab.glyph_id(c);
        id.0 != 0 && (c.is_whitespace() || self.ab.outline(id).is_some())
    }

    /// Scale for an em of `em` pixels.
    fn scale(&self, em: f32) -> PxScale {
        let upem = self.ab.units_per_em().unwrap_or(1000.0);
        PxScale::from(em / upem * self.ab.height_unscaled())
    }
}

/// A font file's bytes. They stay in memory: every renderer shares them.
fn font_bytes(path: &Path) -> Option<&'static [u8]> {
    static FILES: OnceLock<Mutex<HashMap<PathBuf, &'static [u8]>>> = OnceLock::new();
    let mut g = FILES.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(b) = g.get(path) {
        return Some(b);
    }
    let b: &'static [u8] = Box::leak(std::fs::read(path).ok()?.into_boxed_slice());
    g.insert(path.to_path_buf(), b);
    Some(b)
}

/// What is drawn at a place in the text.
#[derive(Clone, Debug, PartialEq)]
pub enum Ink {
    Glyph { face: usize, id: u16, scale: f32 },
    /// A picture from the emoji pack, `size` pixels square.
    Emoji { slug: String, size: f32 },
}

#[derive(Clone, Debug)]
pub struct Placed {
    pub ink: Ink,
    /// Pen position in pixels; `y` is the baseline.
    pub x: f32,
    pub y: f32,
    /// Which character of the text (line ends don't count).
    pub ch: usize,
}

/// A laid-out text, in pixels from its top left corner.
pub struct Layout {
    pub glyphs: Vec<Placed>,
    pub w: f32,
    pub h: f32,
}

impl Layout {
    pub fn scaled(&self, k: f32) -> Layout {
        let glyphs = self
            .glyphs
            .iter()
            .map(|g| Placed {
                ink: match &g.ink {
                    Ink::Glyph { face, id, scale } => Ink::Glyph { face: *face, id: *id, scale: scale * k },
                    Ink::Emoji { slug, size } => Ink::Emoji { slug: slug.clone(), size: size * k },
                },
                x: g.x * k,
                y: g.y * k,
                ch: g.ch,
            })
            .collect();
        Layout { glyphs, w: self.w * k, h: self.h * k }
    }
}

#[derive(Default)]
pub struct Fonts {
    faces: Vec<Arc<Face>>,
    by_name: HashMap<String, usize>,
    /// Fonts for what the chosen ones lack: file and index.
    others: HashMap<(PathBuf, u32), Option<usize>>,
    /// Which of them has a character (None: no font has it).
    for_char: HashMap<(char, bool), Option<usize>>,
    layouts: HashMap<u64, Arc<Layout>>,
}

/// A piece of text that is shaped in one go.
struct Run {
    from: usize,
    to: usize,
    level: unicode_bidi::Level,
    what: What,
    script: harfrust::Script,
}

#[derive(Clone, PartialEq)]
enum What {
    Face(usize),
    Emoji(String),
}

struct Shaped {
    ink: Ink,
    x: f32,
    dx: f32,
    dy: f32,
    /// Byte offset in the paragraph.
    at: usize,
}

impl Fonts {
    pub fn face(&self, i: usize) -> Arc<Face> {
        self.faces[i].clone()
    }

    fn push(&mut self, f: Face) -> usize {
        self.faces.push(Arc::new(f));
        self.faces.len() - 1
    }

    fn named(&mut self, family: &str) -> usize {
        if let Some(i) = self.by_name.get(family) {
            return *i;
        }
        // (the font box is free text: a name for every keystroke)
        if self.by_name.len() >= 40 {
            *self = Fonts::default();
        }
        let bold = family.to_lowercase().contains("bold");
        let face = find_font(family)
            .and_then(|(p, i)| Face::load(&p, i, bold))
            .or_else(|| Face::from_bytes(epaint_default_fonts::UBUNTU_LIGHT, 0, false))
            .expect("bundled font");
        let i = self.push(face);
        self.by_name.insert(family.to_string(), i);
        i
    }

    /// The font for `c`: the chosen one if it has it, else another.
    fn face_for(&mut self, c: char, main: usize, bold: bool) -> usize {
        if c.is_control() || self.faces[main].has(c) {
            return main;
        }
        if let Some(f) = self.for_char.get(&(c, bold)) {
            return f.unwrap_or(main);
        }
        // one that already helped out
        let known = self.others.values().flatten().copied().find(|i| self.faces[*i].has(c));
        let found = known.or_else(|| {
            for (path, index) in fonts_with(c, bold) {
                let key = (path.clone(), index);
                let i = match self.others.get(&key) {
                    Some(i) => *i,
                    None => {
                        let i = Face::load(&path, index, bold).map(|f| self.push(f));
                        self.others.insert(key, i);
                        i
                    }
                };
                if let Some(i) = i.filter(|i| self.faces[*i].has(c)) {
                    return Some(i);
                }
            }
            // emoji without the pack: in black and white at least
            let key = (PathBuf::from("(emoji)"), 0);
            let i = self.others.get(&key).copied().unwrap_or_else(|| {
                let i = Face::from_bytes(epaint_default_fonts::NOTO_EMOJI_REGULAR, 0, false).map(|f| self.push(f));
                self.others.insert(key, i);
                i
            });
            i.filter(|i| self.faces[*i].has(c))
        });
        self.for_char.insert((c, bold), found);
        found.unwrap_or(main)
    }

    /// Lay out `text` at `size` pixels; lines longer than `wrap` (0: never)
    /// are broken. Lines are centred.
    pub fn layout(&mut self, text: &str, family: &str, size: f32, wrap: f32) -> Arc<Layout> {
        let key = crate::media::hash_str(&format!("{family}|{size:.3}|{wrap:.2}|{}|{text}", crate::emoji::installed()));
        if let Some(l) = self.layouts.get(&key) {
            return l.clone();
        }
        if self.layouts.len() > 200 {
            self.layouts.clear();
        }
        let main = self.named(family);
        let bold = family.to_lowercase().contains("bold");
        let face = self.faces[main].clone();
        let px = PxScale::from(size);
        let sf = face.ab.as_scaled(px);
        let line_h = sf.height() + sf.line_gap();
        let ascent = sf.ascent();
        let em = sf.h_scale_factor() * face.ab.units_per_em().unwrap_or(1000.0);

        let mut lines: Vec<(f32, Vec<Placed>)> = vec![];
        let mut chars_before = 0;
        for para in text.split('\n') {
            let para = para.trim_end_matches('\r');
            let bidi = unicode_bidi::BidiInfo::new(para, None);
            let runs = self.runs(para, &bidi.levels, main, bold);
            // how far each byte's cluster reaches, to find the line ends
            let mut adv = vec![0.0f32; para.len() + 1];
            for r in &runs {
                for g in self.shape(para, r, r.from, r.to, em) {
                    adv[g.at] += g.x;
                }
            }
            let char_no: HashMap<usize, usize> = para.char_indices().enumerate().map(|(n, (b, _))| (b, chars_before + n)).collect();
            for (a, b) in break_lines(para, &adv, wrap) {
                // (spaces at a line's end don't count for centring)
                let mut glyphs = vec![];
                let mut x = 0.0;
                let ordered: Vec<(usize, usize)> = match bidi.paragraphs.first() {
                    Some(p) if a < b => {
                        let (_, vis) = bidi.visual_runs(p, a..b);
                        vis.into_iter().map(|r| (r.start, r.end)).collect()
                    }
                    _ => vec![],
                };
                for (ra, rb) in ordered {
                    let mut inside: Vec<&Run> = runs.iter().filter(|r| r.from < rb && r.to > ra).collect();
                    if inside.first().is_some_and(|r| r.level.is_rtl()) {
                        inside.reverse();
                    }
                    for r in inside {
                        for g in self.shape(para, r, r.from.max(ra), r.to.min(rb), em) {
                            glyphs.push(Placed { ink: g.ink, x: x + g.dx, y: g.dy, ch: char_no.get(&g.at).copied().unwrap_or(chars_before) });
                            x += g.x;
                        }
                    }
                }
                lines.push((x, glyphs));
            }
            chars_before += para.chars().count();
        }
        let w = lines.iter().map(|l| l.0).fold(0.0, f32::max);
        let h = line_h * lines.len().max(1) as f32;
        let mut glyphs = vec![];
        for (li, (lw, line)) in lines.into_iter().enumerate() {
            let y = li as f32 * line_h + ascent;
            glyphs.extend(line.into_iter().map(|g| Placed { x: g.x + (w - lw) / 2.0, y: y + g.y, ..g }));
        }
        let l = Arc::new(Layout { glyphs, w, h });
        self.layouts.insert(key, l.clone());
        l
    }

    /// Cut a paragraph where direction, font or script change.
    fn runs(&mut self, para: &str, levels: &[unicode_bidi::Level], main: usize, bold: bool) -> Vec<Run> {
        use harfrust::Script;
        let mut out: Vec<Run> = vec![];
        let mut skip_to = 0;
        for (i, c) in para.char_indices() {
            if i < skip_to {
                continue;
            }
            let level = levels[i];
            if let Some((len, slug)) = emoji_at(&para[i..], |c| self.faces[main].has(c)) {
                out.push(Run { from: i, to: i + len, level, what: What::Emoji(slug), script: Script::COMMON });
                skip_to = i + len;
                continue;
            }
            let end = i + c.len_utf8();
            let script = harfrust::unicode::script(c as u32);
            let neutral = matches!(script, Script::COMMON | Script::INHERITED | Script::UNKNOWN);
            // marks and joiners belong to the letter before them, and spaces
            // go along with whatever they are in
            let clings = script == Script::INHERITED || matches!(c, '\u{200c}' | '\u{200d}' | '\u{fe00}'..='\u{fe0f}');
            if let Some(last) = out.last_mut()
                && let What::Face(f) = last.what
                && last.level == level
                && (neutral || last.script == script || matches!(last.script, Script::COMMON | Script::UNKNOWN))
                && (clings || c == ' ' || self.face_for(c, main, bold) == f)
            {
                last.to = end;
                if !neutral {
                    last.script = script;
                }
                continue;
            }
            let f = self.face_for(c, main, bold);
            out.push(Run { from: i, to: end, level, what: What::Face(f), script: if neutral { Script::COMMON } else { script } });
        }
        out
    }

    /// The glyphs of (part of) a run, in the order they are drawn.
    fn shape(&self, para: &str, r: &Run, from: usize, to: usize, em: f32) -> Vec<Shaped> {
        if from >= to {
            return vec![];
        }
        let f = match &r.what {
            What::Emoji(slug) => {
                let size = em * 1.18;
                return vec![Shaped { ink: Ink::Emoji { slug: slug.clone(), size }, x: em * 1.28, dx: em * 0.05, dy: em * 0.22, at: r.from }];
            }
            What::Face(f) => *f,
        };
        let face = &self.faces[f];
        let k = em / face.ab.units_per_em().unwrap_or(1000.0);
        let scale = face.scale(em).x;
        let mut buf = harfrust::Buffer::new();
        for (i, c) in para[from..to].char_indices() {
            buf.push(c as u32, (from + i) as u32);
        }
        buf.set_direction(if r.level.is_rtl() { harfrust::Direction::RightToLeft } else { harfrust::Direction::LeftToRight });
        buf.set_script(Some(r.script));
        let font = harfrust::ShaperFont::new(&face.hb);
        if harfrust::shape(&font, &mut buf, harfrust::ShapeOptions::new()).is_err() {
            // (a font without the tables for it: letter by letter)
            let sf = face.ab.as_scaled(PxScale::from(scale));
            return para[from..to].char_indices().map(|(i, c)| Shaped { ink: Ink::Glyph { face: f, id: sf.glyph_id(c).0, scale }, x: sf.h_advance(sf.glyph_id(c)), dx: 0.0, dy: 0.0, at: from + i }).collect();
        }
        buf.glyph_infos()
            .iter()
            .zip(buf.glyph_positions())
            // (a skin tone of its own that the font doesn't know isn't a box)
            .filter(|(g, _)| g.glyph_id != 0 || !para[g.cluster as usize..].starts_with(|c| ('\u{1F3FB}'..='\u{1F3FF}').contains(&c)))
            .map(|(g, p)| Shaped {
                ink: Ink::Glyph { face: f, id: g.glyph_id as u16, scale },
                x: p.x_advance as f32 * k,
                dx: p.x_offset as f32 * k,
                dy: -(p.y_offset as f32) * k,
                at: g.cluster as usize,
            })
            .collect()
    }
}

/// Outline of a placed glyph (None for spaces).
pub fn outline(face: &Face, id: u16, scale: f32, x: f32, y: f32) -> Option<ab_glyph::OutlinedGlyph> {
    face.ab.outline_glyph(GlyphId(id).with_scale_and_position(PxScale::from(scale), ab_glyph::point(x, y)))
}

/// The emoji `s` starts with, if the pack has it: its length and picture.
/// Characters like © or ❤ on their own are text when the font has them.
fn emoji_at(s: &str, in_font: impl Fn(char) -> bool) -> Option<(usize, String)> {
    let first = s.chars().next()?;
    if (first as u32) < 0xa9 && !s.chars().nth(1).is_some_and(|c| matches!(c, '\u{fe0f}' | '\u{20e3}')) {
        return None;
    }
    if !crate::emoji::installed() {
        return None;
    }
    // the longest sequence that is one emoji (families, flags, skin tones)
    let mut best = None;
    for (n, (i, c)) in s.char_indices().enumerate() {
        if n >= 12 {
            break;
        }
        let end = i + c.len_utf8();
        if let Some(slug) = crate::emoji::slug_of(&s[..end]) {
            best = Some((end, n + 1, slug));
        }
    }
    let (len, chars, slug) = best?;
    let plain = chars == 1 && (first as u32) < 0x1f000 && in_font(first) && !s[len..].starts_with('\u{fe0f}');
    if plain || s[len..].starts_with('\u{fe0e}') {
        return None;
    }
    let len = if s[len..].starts_with('\u{fe0f}') { len + 3 } else { len };
    Some((len, slug))
}

/// Can a line end after `a` (before `b`)?
fn breaks_between(a: char, b: char) -> bool {
    let wide = |c: char| matches!(c as u32, 0x2e80..=0x9fff | 0xf900..=0xfaff | 0xff00..=0xffef | 0x20000..=0x3ffff);
    // what doesn't start, or end, a line
    let never_first = |c: char| "、。，．：；？！）］｝」』】〉》・ーぁぃぅぇぉっゃゅょァィゥェォッャュョ%)]}!?,.:;".contains(c);
    let never_last = |c: char| "（［｛「『【〈《([{".contains(c);
    if b.is_whitespace() {
        return false;
    }
    if a.is_whitespace() || matches!(a, '-' | '\u{2010}' | '\u{2013}' | '\u{2014}' | '\u{200b}') {
        return a != '\u{a0}' && a != '\u{202f}';
    }
    (wide(a) || wide(b)) && !never_first(b) && !never_last(a)
}

/// Byte ranges of the lines of a paragraph (without the space at their ends).
fn break_lines(para: &str, adv: &[f32], wrap: f32) -> Vec<(usize, usize)> {
    if wrap <= 0.0 || para.is_empty() {
        return vec![(0, para.len())];
    }
    let mut out = vec![];
    let chars: Vec<(usize, char)> = para.char_indices().collect();
    let (mut from, mut w) = (0usize, 0.0f32); // (from: index in chars)
    let mut last: Option<usize> = None; // a line can end before this one
    let mut i = 0;
    while i < chars.len() {
        let (at, c) = chars[i];
        if i > from && breaks_between(chars[i - 1].1, c) {
            last = Some(i);
        }
        let a = adv[at];
        if w + a > wrap && !c.is_whitespace() && i > from && a > 0.0 {
            // too long: at the last place it can break, or right here
            let cut = last.filter(|l| *l > from).unwrap_or(i);
            out.push((from, cut));
            from = cut;
            last = None;
            w = chars[from..i].iter().map(|(b, _)| adv[*b]).sum();
            if cut == i {
                w = 0.0;
            }
            // (look at this character again, on the new line)
            if w + a > wrap && from < i {
                continue;
            }
        }
        w += a;
        i += 1;
    }
    out.push((from, chars.len()));
    let byte = |n: usize| chars.get(n).map(|c| c.0).unwrap_or(para.len());
    let lines = out.len();
    out.into_iter()
        .enumerate()
        .map(|(n, (a, b))| {
            let (a, b) = (byte(a), byte(b));
            // the space a line was broken at isn't drawn
            let b = if n + 1 < lines { a + para[a..b].trim_end_matches(' ').len() } else { b };
            (a, b)
        })
        .collect()
}

// ------------------------------------------------------------- finding fonts

/// Font file for a fontconfig-style name ("Noto Serif:italic", "monospace").
#[cfg(target_os = "linux")]
fn find_font(family: &str) -> Option<(PathBuf, u32)> {
    if let Ok(out) = crate::proc::command("fc-match").args(["-f", "%{index}|%{file}", "--", family]).output()
        && let Some(f) = fc_line(&String::from_utf8_lossy(&out.stdout))
    {
        return Some(f);
    }
    [
        "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
        "/usr/share/fonts/noto/NotoSans-Bold.ttf",
        "/usr/share/fonts/liberation/LiberationSans-Bold.ttf",
    ]
    .iter()
    .map(PathBuf::from)
    .find(|p| p.is_file())
    .map(|p| (p, 0))
}

/// "index|file" (the index's upper half is a named style of a variable font).
#[cfg(target_os = "linux")]
fn fc_line(l: &str) -> Option<(PathBuf, u32)> {
    let (i, f) = l.trim().split_once('|')?;
    let p = PathBuf::from(f);
    p.is_file().then(|| (p, i.parse::<u32>().unwrap_or(0) & 0xffff))
}

/// Fonts that may have `c`, best first.
#[cfg(target_os = "linux")]
fn fonts_with(c: char, bold: bool) -> Vec<(PathBuf, u32)> {
    let want = format!("sans-serif{}:charset={:x}", if bold { ":bold" } else { "" }, c as u32);
    // (-s: the first few, since the best match may be a picture font)
    let Ok(out) = crate::proc::command("fc-match").args(["-s", "-f", "%{index}|%{file}\n", "--", &want]).output() else { return vec![] };
    String::from_utf8_lossy(&out.stdout).lines().filter_map(fc_line).take(12).collect()
}

#[cfg(windows)]
fn fonts_dir() -> PathBuf {
    std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\Windows")).join("Fonts")
}

#[cfg(windows)]
fn find_font(family: &str) -> Option<(PathBuf, u32)> {
    let fonts = fonts_dir();
    windows_font(family).or_else(|| ["segoeuib.ttf", "arialbd.ttf", "segoeui.ttf", "arial.ttf"].iter().map(|f| fonts.join(f)).find(|p| p.is_file()).map(|p| (p, 0)))
}

/// What Windows has for other scripts and symbols.
#[cfg(windows)]
fn fonts_with(_c: char, bold: bool) -> Vec<(PathBuf, u32)> {
    let dir = fonts_dir();
    let heavy = ["segoeuib.ttf", "YuGothB.ttc", "msyhbd.ttc", "malgunbd.ttf", "msjhbd.ttc", "NirmalaB.ttf", "LeelaUIb.ttf", "tahomabd.ttf"];
    let all = [
        "segoeui.ttf", "seguisym.ttf", "seguiemj.ttf", "YuGothM.ttc", "YuGothR.ttc", "msgothic.ttc", "msyh.ttc", "malgun.ttf", "msjh.ttc", "Nirmala.ttc", "Nirmala.ttf", "LeelawUI.ttf", "ebrima.ttf", "gadugi.ttf", "mmrtext.ttf",
        "himalaya.ttf", "monbaiti.ttf", "msyi.ttf", "taile.ttf", "ntailu.ttf", "javatext.ttf", "phagspa.ttf", "sylfaen.ttf", "tahoma.ttf", "arial.ttf", "simsun.ttc", "simsunb.ttf", "mingliub.ttc",
    ];
    let order: Vec<&str> = if bold { heavy.iter().chain(&all).copied().collect() } else { all.to_vec() };
    order.into_iter().map(|f| dir.join(f)).filter(|p| p.is_file()).map(|p| (p, 0)).collect()
}

/// Windows has no fontconfig: find a font file by family name in the
/// registry's font list. Takes fontconfig-style names ("Segoe UI:bold",
/// "sans-serif:bold", "monospace") so projects work on both systems.
#[cfg(windows)]
pub fn windows_font(family: &str) -> Option<(PathBuf, u32)> {
    let (base, bold, italic) = parse_family(family);
    // the usual ones without asking the registry (starting a program for it
    // takes a moment, and this is needed for the first picture)
    let file = match (base.as_str(), bold, italic) {
        ("segoe ui", false, false) => "segoeui.ttf",
        ("segoe ui", true, false) => "segoeuib.ttf",
        ("segoe ui", false, true) => "segoeuii.ttf",
        ("segoe ui", true, true) => "segoeuiz.ttf",
        ("segoe ui symbol", ..) => "seguisym.ttf",
        ("georgia", false, false) => "georgia.ttf",
        ("georgia", true, false) => "georgiab.ttf",
        ("consolas", false, false) => "consola.ttf",
        ("consolas", true, false) => "consolab.ttf",
        _ => "",
    };
    let direct = fonts_dir().join(file);
    if !file.is_empty() && direct.is_file() {
        return Some((direct, 0));
    }
    static INDEX: OnceLock<Vec<(String, PathBuf, u32)>> = OnceLock::new();
    let index = INDEX.get_or_init(|| {
        let mut v = vec![];
        let fonts = fonts_dir();
        for key in [r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts", r"HKCU\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts"] {
            let Ok(out) = crate::proc::command("reg").args(["query", key]).output() else { continue };
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let Some((name, file)) = line.split_once("REG_SZ") else { continue };
                let name = name.trim().trim_end_matches("(TrueType)").trim_end_matches("(OpenType)").trim().to_lowercase();
                let file = file.trim();
                let p = if std::path::Path::new(file).is_absolute() { PathBuf::from(file) } else { fonts.join(file) };
                let ext = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                if ext == "ttf" || ext == "otf" {
                    v.push((name, p, 0));
                } else if ext == "ttc" {
                    // several in one file: "Yu Gothic Bold & Yu Gothic UI Bold"
                    for (i, n) in name.split(" & ").enumerate() {
                        v.push((n.trim().to_string(), p.clone(), i as u32));
                    }
                }
            }
        }
        v
    });
    let want = match (bold, italic) {
        (false, false) => base.clone(),
        (true, false) => format!("{base} bold"),
        (false, true) => format!("{base} italic"),
        (true, true) => format!("{base} bold italic"),
    };
    index
        .iter()
        .find(|(n, ..)| *n == want)
        .or_else(|| index.iter().find(|(n, ..)| *n == base))
        .or_else(|| index.iter().find(|(n, ..)| n.starts_with(&base)))
        .map(|(_, p, i)| (p.clone(), *i))
        .filter(|(p, _)| p.is_file())
}

// ---- the Mac: no fontconfig either

/// Where macOS keeps fonts, the usual ones first.
#[cfg(target_os = "macos")]
fn font_folders() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = ["/System/Library/Fonts/Supplemental", "/System/Library/Fonts", "/Library/Fonts"].map(PathBuf::from).to_vec();
    v.extend(dirs::home_dir().map(|h| h.join("Library/Fonts")));
    v
}

#[cfg(target_os = "macos")]
fn find_font(family: &str) -> Option<(PathBuf, u32)> {
    mac_font(family).or_else(|| ["Arial Bold.ttf", "Arial.ttf"].iter().map(|f| PathBuf::from("/System/Library/Fonts/Supplemental").join(f)).chain([PathBuf::from("/System/Library/Fonts/Helvetica.ttc")]).find(|p| p.is_file()).map(|p| (p, 0)))
}

/// What macOS has for other scripts and symbols.
#[cfg(target_os = "macos")]
fn fonts_with(_c: char, bold: bool) -> Vec<(PathBuf, u32)> {
    let heavy = ["Hiragino Sans GB.ttc", "STHeiti Medium.ttc"];
    let all = [
        "SFNS.ttf", "SFHebrew.ttf", "SFArabic.ttf", "SFArmenian.ttf", "SFGeorgian.ttf", "Hiragino Sans GB.ttc", "AppleSDGothicNeo.ttc", "ヒラギノ角ゴシック W4.ttc", "STHeiti Light.ttc", "GeezaPro.ttc", "ArialHB.ttc", "Kohinoor.ttc", "KohinoorBangla.ttc", "KohinoorGujarati.ttc", "KohinoorTelugu.ttc", "Thonburi.ttc", "ThonburiUI.ttc",
        "MuktaMahee.ttc", "NotoSansArmenian.ttc", "NotoSansKannada.ttc", "NotoSansMyanmar.ttc", "NotoSansOriya.ttc", "Tamil Sangam MN.ttc", "Malayalam Sangam MN.ttc", "Sinhala Sangam MN.ttc", "Khmer Sangam MN.ttf", "Lao Sangam MN.ttf", "Kefa.ttc", "Kailasa.ttc", "Apple Symbols.ttf", "ZapfDingbats.ttf", "Menlo.ttc", "Arial Unicode.ttf",
    ];
    let order = if bold { heavy.iter().chain(&all).copied().collect::<Vec<_>>() } else { all.to_vec() };
    let dirs = font_folders();
    order.into_iter().filter_map(|f| dirs.iter().map(|d| d.join(f)).find(|p| p.is_file())).map(|p| (p, 0)).collect()
}

/// Find a font file by family name: the common ones by their file, the
/// others by the names inside the files.
#[cfg(target_os = "macos")]
pub fn mac_font(family: &str) -> Option<(PathBuf, u32)> {
    let (base, bold, italic) = parse_family(family);
    let style = match (bold, italic) {
        (false, false) => "",
        (true, false) => " Bold",
        (false, true) => " Italic",
        (true, true) => " Bold Italic",
    };
    let usual = ["Arial", "Georgia", "Verdana", "Trebuchet MS", "Times New Roman", "Courier New"];
    if let Some(n) = usual.iter().find(|n| n.to_lowercase() == base) {
        let p = PathBuf::from("/System/Library/Fonts/Supplemental").join(format!("{n}{style}.ttf"));
        if p.is_file() {
            return Some((p, 0));
        }
    }
    let index = mac_fonts();
    let of = |b: Option<bool>, i: Option<bool>| index.iter().find(|x| x.0.to_lowercase() == base && b.is_none_or(|b| b == x.1) && i.is_none_or(|i| i == x.2)).map(|x| (x.3.clone(), x.4));
    of(Some(bold), Some(italic)).or_else(|| of(Some(bold), None)).or_else(|| of(None, None))
}

/// Family, bold, italic, file, face.
#[cfg(target_os = "macos")]
type Known = (String, bool, bool, PathBuf, u32);

#[cfg(target_os = "macos")]
fn mac_fonts() -> &'static [Known] {
    static INDEX: OnceLock<Vec<Known>> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut v = vec![];
        for f in font_folders().iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten().map(|e| e.path()) {
            let ext = f.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            // (the big ones are emoji and Chinese: `fonts_with` knows those)
            if !["ttf", "otf", "ttc"].contains(&ext.as_str()) || std::fs::metadata(&f).is_ok_and(|m| m.len() > 40 << 20) {
                continue;
            }
            let Ok(data) = std::fs::read(&f) else { continue };
            for i in 0..ttf_parser::fonts_in_collection(&data).unwrap_or(1) {
                let Ok(face) = ttf_parser::Face::parse(&data, i) else { continue };
                let mut names: Vec<String> = face.names().into_iter().filter(|n| [ttf_parser::name_id::FAMILY, ttf_parser::name_id::TYPOGRAPHIC_FAMILY].contains(&n.name_id)).filter_map(|n| n.to_string()).collect();
                names.sort();
                names.dedup();
                // (a medium or a condensed one isn't meant)
                let plain = [ttf_parser::Weight::Normal, ttf_parser::Weight::Bold].contains(&face.weight()) && face.width() == ttf_parser::Width::Normal;
                for n in names.into_iter().filter(|_| plain) {
                    v.push((n, face.is_bold(), face.is_italic(), f.clone(), i));
                }
            }
        }
        v
    })
}

// ---- which fonts there are

/// The fonts on this computer by family name, once they are known (the first
/// call starts looking, and `ready` is called when that is done).
pub fn families(ready: impl FnOnce() + Send + 'static) -> Option<&'static [String]> {
    static KNOWN: OnceLock<Vec<String>> = OnceLock::new();
    static ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if let Some(v) = KNOWN.get() {
        return Some(v);
    }
    if !ASKED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        std::thread::spawn(move || {
            let mut v = list_families();
            v.retain(|n| !n.is_empty() && !n.starts_with(['.', '@']));
            v.sort_by_key(|n| n.to_lowercase());
            v.dedup_by_key(|n| n.to_lowercase());
            let _ = KNOWN.set(v);
            ready();
        });
    }
    None
}

#[cfg(target_os = "linux")]
fn list_families() -> Vec<String> {
    let Ok(out) = crate::proc::command("fc-list").args([":", "family"]).output() else { return vec![] };
    String::from_utf8_lossy(&out.stdout).lines().map(|l| l.split(',').next().unwrap_or("").replace('\\', "").trim().to_string()).collect()
}

#[cfg(target_os = "macos")]
fn list_families() -> Vec<String> {
    mac_fonts().iter().map(|k| k.0.clone()).collect()
}

#[cfg(windows)]
fn list_families() -> Vec<String> {
    let mut v = vec![];
    for key in [r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts", r"HKCU\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts"] {
        let Ok(out) = crate::proc::command("reg").args(["query", key]).output() else { continue };
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            let Some((name, file)) = line.split_once("REG_SZ") else { continue };
            // (old bitmap fonts can't be drawn)
            if !file.to_lowercase().contains(".fon") {
                v.extend(name.split(" & ").map(|n| family_of(n).to_string()));
            }
        }
    }
    v
}

/// "Arial Bold Italic (TrueType)" is a font of the family "Arial".
#[cfg(any(windows, test))]
fn family_of(name: &str) -> &str {
    let mut n = name.trim();
    n = n.strip_suffix("(TrueType)").or(n.strip_suffix("(OpenType)")).unwrap_or(n).trim();
    while let Some((rest, last)) = n.rsplit_once(' ') {
        if !["Bold", "Italic", "Regular", "Oblique"].contains(&last) {
            break;
        }
        n = rest.trim();
    }
    n
}

/// A font's name as it is stored ("Georgia:bold:italic") in its parts.
pub fn split_style(family: &str) -> (String, bool, bool) {
    let mut parts = family.split(':');
    let base = parts.next().unwrap_or("").trim().to_string();
    let styles: Vec<String> = parts.map(|s| s.trim().to_lowercase()).collect();
    (base, styles.iter().any(|s| s.contains("bold")), styles.iter().any(|s| s.contains("italic") || s.contains("oblique")))
}

/// Family name, bold and italic of a fontconfig-style name.
#[cfg(not(target_os = "linux"))]
fn parse_family(family: &str) -> (String, bool, bool) {
    let (base, bold, italic) = split_style(family);
    let base = base.to_lowercase();
    let base = match base.as_str() {
        "" | "sans" | "sans-serif" | "system-ui" => {
            if cfg!(windows) {
                "segoe ui"
            } else {
                "arial"
            }
        }
        "serif" => "georgia",
        "monospace" | "mono" => {
            if cfg!(windows) {
                "consolas"
            } else {
                "menlo"
            }
        }
        b => b,
    };
    (base.to_string(), bold, italic)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn x_of(l: &Layout, ch: usize) -> f32 {
        l.glyphs.iter().filter(|g| g.ch == ch).map(|g| g.x).fold(f32::MAX, f32::min)
    }

    #[test]
    fn long_lines_wrap_at_words() {
        let mut f = Fonts::default();
        let t = "The quick brown fox jumps over the lazy dog and runs away";
        let one = f.layout(t, "sans-serif", 40.0, 0.0);
        let l = f.layout(t, "sans-serif", 40.0, 300.0);
        assert!(one.w > 600.0 && l.w <= 300.0, "{} {}", one.w, l.w);
        assert!(l.h > one.h * 2.5);
        // no word is cut: the first letter of each line follows a space
        let mut last = 0.0;
        for g in &l.glyphs {
            if g.y > last && g.ch > 0 {
                assert_eq!(t.chars().nth(g.ch - 1), Some(' '), "line starts at {}", g.ch);
            }
            last = g.y;
        }
        // every letter is there once
        assert_eq!(l.glyphs.iter().filter(|g| t.chars().nth(g.ch) != Some(' ')).count(), t.chars().filter(|c| *c != ' ').count());
        // a word longer than a line is broken anywhere
        let l = f.layout("Donaudampfschifffahrtsgesellschaft", "sans-serif", 40.0, 200.0);
        assert!(l.w <= 200.0 && l.h > one.h * 1.5);
        // an empty line, and nothing at all
        assert_eq!(f.layout("a\n\nb", "sans-serif", 40.0, 300.0).h, one.h * 3.0);
        assert_eq!(f.layout("", "sans-serif", 40.0, 300.0).h, one.h);
        // Chinese has no spaces
        let l = f.layout("他們為什麼不說中文他們為什麼不說中文", "sans-serif", 40.0, 200.0);
        // (without a font for it the stand-ins are narrower: fewer lines)
        assert!(l.w <= 200.0 && l.h > one.h * 1.5, "{} {}", l.w, l.h);
    }

    #[test]
    fn hebrew_and_arabic_run_right_to_left() {
        let mut f = Fonts::default();
        let l = f.layout("שלום", "sans-serif", 40.0, 0.0);
        assert!(x_of(&l, 0) > x_of(&l, 3), "first letter on the right");
        // within an English line the Hebrew word alone runs the other way
        let l = f.layout("ab שלום cd", "sans-serif", 40.0, 0.0);
        assert!(x_of(&l, 0) < x_of(&l, 6) && x_of(&l, 6) < x_of(&l, 3) && x_of(&l, 3) < x_of(&l, 8));
        // Arabic letters join: other shapes than on their own
        let ids = |l: &Layout| l.glyphs.iter().filter_map(|g| if let Ink::Glyph { id, .. } = g.ink { Some(id) } else { None }).collect::<Vec<_>>();
        let word = ids(&f.layout("سلام", "sans-serif", 40.0, 0.0));
        let mut alone = ids(&f.layout("س ل ا م", "sans-serif", 40.0, 0.0));
        alone.retain(|i| *i != 0);
        if !word.contains(&0) {
            assert!(!word.iter().all(|i| alone.contains(i)), "not joined: {word:?} {alone:?}");
        }
    }

    #[test]
    fn other_scripts_come_from_other_fonts() {
        // (fonts for them are not everywhere: only checked where they are)
        let mut f = Fonts::default();
        for (t, c) in [("日本語", '日'), ("हिन्दी", 'ह'), ("한국어", '한'), ("ไทย", 'ไ')] {
            if !fonts_with(c, false).iter().any(|(p, i)| Face::load(p, *i, false).is_some_and(|f| f.has(c))) {
                eprintln!("no font for {t}");
                continue;
            }
            let l = f.layout(&format!("A {t}"), "sans-serif:bold", 40.0, 0.0);
            assert!(l.glyphs.iter().all(|g| !matches!(g.ink, Ink::Glyph { id: 0, .. })), "{t} shows boxes");
        }
    }

    #[test]
    fn plain_text_is_where_it_always_was() {
        // the old layout: advances and pair kerning straight from the font
        let mut f = Fonts::default();
        let l = f.layout("Hello world", "sans-serif", 64.0, 0.0);
        let face = f.face(0);
        let sf = face.ab.as_scaled(PxScale::from(64.0));
        let old: f32 = "Hello world".chars().map(|c| sf.h_advance(sf.glyph_id(c))).sum();
        assert!((l.w - old).abs() < 64.0 * 0.15, "{} vs {old}", l.w);
    }

    #[test]
    fn fonts_can_be_chosen() {
        assert_eq!(split_style("Georgia:bold:italic"), ("Georgia".into(), true, true));
        assert_eq!(split_style("sans-serif"), ("sans-serif".into(), false, false));
        assert_eq!((family_of("Arial Bold Italic (TrueType)"), family_of("Segoe UI Light (TrueType)"), family_of(" Yu Gothic Bold ")), ("Arial", "Segoe UI Light", "Yu Gothic"));
        let (tx, rx) = std::sync::mpsc::channel();
        let v = families(move || tx.send(()).unwrap()).unwrap_or_else(|| {
            let _ = rx.recv_timeout(std::time::Duration::from_secs(60));
            families(|| {}).expect("the fonts")
        });
        assert!(!v.is_empty() && v.iter().all(|n| !n.contains(['\\', ','])), "{v:?}");
    }

    /// Without the emoji pack and without an emoji font there is still
    /// something to see.
    #[test]
    fn emoji_are_never_empty() {
        let f = Face::from_bytes(epaint_default_fonts::NOTO_EMOJI_REGULAR, 0, false).unwrap();
        assert!("😀🎉👍🔥".chars().all(|c| f.has(c)));
    }

    #[test]
    fn emoji_sequences_are_one_picture() {
        if !crate::emoji::installed() {
            return;
        }
        let mut f = Fonts::default();
        let l = f.layout("Hi 👍🏽 ❤️ ©1", "sans-serif", 40.0, 0.0);
        let e = l.glyphs.iter().filter(|g| matches!(g.ink, Ink::Emoji { .. })).count();
        assert_eq!(e, 2, "{:?}", l.glyphs);
    }
}
