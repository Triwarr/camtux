//! Keyboard shortcuts pressed while the screen is recorded, to show them in
//! the video as keycaps.
//!
//! What is typed is never written down: only shortcuts (a key together with
//! Ctrl, Alt or the Windows/Command key) and keys that don't type anything
//! (F5, Esc, the arrows…). So there is nothing of a password, a message or a
//! search in it. [`shortcut`] is the one place that decides. The log stays
//! in the recording's folder ("keys.json" beside "screen.mp4"), and keys are
//! only looked at while a recording runs that asked for it.

use crate::app::App;
use crate::model::*;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// When (seconds), and which: "Ctrl+Shift+S".
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Press(pub f32, pub String);

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct KeyLog {
    pub presses: Vec<Press>,
}

/// More than anybody presses in a day.
const MOST: usize = 50_000;

// -------------------------------------------------------------- the rule

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Held {
    ctrl: bool,
    alt: bool,
    shift: bool,
    /// Windows, Command or Super.
    cmd: bool,
    /// AltGr: it types letters like @ and €.
    altgr: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Key {
    /// One that types this.
    Types(String),
    /// Space and Backspace: part of typing, unless in a shortcut.
    Edit(&'static str),
    /// One that types nothing.
    Named(String),
}

/// How a shortcut is written, or None: it's typing, which is nobody's
/// business.
fn shortcut(h: Held, key: &Key) -> Option<String> {
    let mac = cfg!(target_os = "macos");
    // (Option types letters on a Mac, as AltGr does elsewhere)
    let command = h.ctrl || h.cmd || (h.alt && !mac);
    let name = match key {
        Key::Named(n) => n.as_str(),
        _ if h.altgr || !command => return None,
        Key::Types(n) => n.as_str(),
        Key::Edit(n) => n,
    };
    let mut s = String::new();
    for (on, n) in [(h.ctrl, "Ctrl"), (h.alt, if mac { "Option" } else { "Alt" }), (h.shift, "Shift"), (h.cmd, if mac { "Cmd" } else if cfg!(windows) { "Win" } else { "Super" })] {
        if on {
            s.push_str(n);
            s.push('+');
        }
    }
    s.push_str(name);
    // (those that stop and pause the recording are about CamTux, not the video)
    let own = if mac { ["Shift+Cmd+2", "Option+Cmd+2"] } else { ["Ctrl+Shift+F9", "Ctrl+Shift+F10"] };
    (!own.contains(&s.as_str())).then_some(s)
}

/// Only an arrow, Enter, Tab…: too many of those to show unasked.
fn bare(keys: &str) -> bool {
    let c = chord(keys);
    c.len() == 1 && c[0] != "Esc" && !(c[0].starts_with('F') && c[0].len() > 1)
}

/// "Ctrl+Shift++" is Ctrl, Shift and the plus key.
pub fn chord(s: &str) -> Vec<String> {
    let s = s.trim();
    let (rest, plus) = match s.strip_suffix("++") {
        Some(r) => (r, true),
        None if s == "+" => ("", true),
        None => (s, false),
    };
    let mut v: Vec<String> = rest.split('+').map(|k| k.trim().to_string()).filter(|k| !k.is_empty()).collect();
    if plus {
        v.push("+".into());
    }
    v
}

// -------------------------------------------------------------- the file

/// Where the shortcuts of a recorded screen are.
pub fn file_for(video: &Path) -> Option<PathBuf> {
    let c = crate::media::cursor_log_for(video)?;
    let name = c.file_name()?.to_str()?.replacen("cursor", "keys", 1);
    Some(c.with_file_name(name))
}

pub fn load(f: &Path) -> KeyLog {
    if std::fs::metadata(f).map_or(true, |m| m.len() > 16 << 20) {
        return KeyLog::default();
    }
    let mut l: KeyLog = std::fs::read_to_string(f).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    l.presses.retain(|p| p.0.is_finite() && !p.1.is_empty() && p.1.chars().count() < 60);
    l.presses.truncate(MOST);
    l.presses.sort_by(|a, b| a.0.total_cmp(&b.0));
    l
}

fn write(f: &Path, l: &KeyLog) {
    let tmp = f.with_extension("json.part");
    if serde_json::to_string(l).is_ok_and(|s| std::fs::write(&tmp, s).is_ok()) {
        let _ = crate::proc::rename(&tmp, f);
    }
}

/// Put the log on the clock of each video of the screen. `began`: when the
/// log's clock began, in the same time as the videos' offsets.
pub fn for_each(dir: &Path, screens: &[(PathBuf, f64)], began: f64) {
    let log = dir.join("keys.json");
    let l = load(&log);
    if l.presses.is_empty() {
        let _ = std::fs::remove_file(&log);
        return;
    }
    for (video, offset) in screens {
        if let Some(f) = file_for(video) {
            let lead = (offset - began) as f32;
            write(&f, &KeyLog { presses: l.presses.iter().map(|p| Press(p.0 - lead, p.1.clone())).filter(|p| p.0 > -0.5).collect() });
        }
    }
}

// ------------------------------------------------------------- listening

/// Writes shortcuts down as long as it is there.
pub struct Listener {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// When its clock began.
    pub t0: Instant,
}

impl Listener {
    /// `pace`: in a pause of the recording no key is written down.
    pub fn start(dir: &Path, pace: Arc<crate::record::Pace>) -> Self {
        let (stop, t0) = (Arc::new(AtomicBool::new(false)), pace.t0);
        let (s, f) = (stop.clone(), dir.join("keys.json"));
        let thread = std::thread::spawn(move || {
            let mut k = Keeper { file: f, pace, log: KeyLog::default(), saved: Instant::now(), news: false };
            listen(&s, &mut k);
            k.save(true);
        });
        Self { stop, thread: Some(thread), t0 }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Keeper {
    file: PathBuf,
    pace: Arc<crate::record::Pace>,
    log: KeyLog,
    saved: Instant,
    news: bool,
}

impl Keeper {
    fn pressed(&mut self, h: Held, key: &Key) {
        if let Some(t) = self.pace.now()
            && let Some(s) = shortcut(h, key)
            && self.log.presses.len() < MOST
        {
            self.log.presses.push(Press(t, s));
            self.news = true;
        }
    }
    /// (every few seconds: a crash must not take them away)
    fn save(&mut self, now: bool) {
        if self.news && (now || self.saved.elapsed() > Duration::from_secs(5)) {
            write(&self.file, &self.log);
            (self.saved, self.news) = (Instant::now(), false);
        }
    }
}

/// Can shortcuts be recorded here? If only partly: what to say about it.
pub fn note() -> Option<&'static str> {
    if cfg!(target_os = "linux") && crate::record::is_wayland() {
        return Some(if std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_uppercase().contains("KDE") {
            "On Wayland your desktop decides what CamTux sees. In KDE: System Settings › Legacy X11 App Support must allow keys typed with Ctrl, Alt or Meta (it does unless you changed it)."
        } else {
            "On Wayland your desktop decides what CamTux sees; many show it nothing. You can still add keys by hand: Annotate › Keys."
        });
    }
    None
}

/// X11, and Wayland's X11 where the desktop passes shortcuts on to it.
#[cfg(target_os = "linux")]
fn listen(stop: &AtomicBool, k: &mut Keeper) {
    use std::collections::HashMap;
    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    use x11rb::protocol::xinput::{ConnectionExt as _, Device, EventMask, XIEventMask};
    use x11rb::protocol::xproto::ConnectionExt as _;
    let Ok((conn, screen)) = x11rb::connect(None) else { return };
    let root = conn.setup().roots[screen].root;
    if conn.xinput_xi_query_version(2, 2).ok().and_then(|c| c.reply().ok()).is_none() {
        return;
    }
    let _ = conn.xinput_xi_select_events(root, &[EventMask { deviceid: Device::ALL_MASTER.into(), mask: vec![XIEventMask::RAW_KEY_PRESS | XIEventMask::RAW_KEY_RELEASE] }]);
    let _ = conn.flush();
    let (lo, hi) = (conn.setup().min_keycode, conn.setup().max_keycode);
    let read_map = || conn.get_keyboard_mapping(lo, hi - lo + 1).ok().and_then(|c| c.reply().ok());
    let mut map = read_map();
    // what the server says is held now, and which layout is on
    let state = || {
        let m = conn.query_pointer(root).ok().and_then(|c| c.reply().ok()).map_or(0, |r| u16::from(r.mask));
        (Held { shift: m & 1 != 0, ctrl: m & 4 != 0, alt: m & 8 != 0, cmd: m & 64 != 0, altgr: m & 128 != 0 }, (m >> 13 & 3) as usize)
    };
    let (mut held, mut group) = state();
    // (a key that stays down repeats itself)
    let mut last: HashMap<u32, Instant> = HashMap::new();
    while !stop.load(Ordering::Relaxed) {
        let mut any = false;
        while let Ok(Some(ev)) = conn.poll_for_event() {
            let (code, down) = match ev {
                Event::XinputRawKeyPress(e) => (e.detail, true),
                Event::XinputRawKeyRelease(e) => (e.detail, false),
                Event::MappingNotify(_) => {
                    map = read_map();
                    continue;
                }
                _ => continue,
            };
            any = true;
            let sym = |g: usize| {
                let m = map.as_ref()?;
                let per = m.keysyms_per_keycode as usize;
                (2 * g < per).then(|| m.keysyms.get((code as usize).checked_sub(lo as usize)? * per + 2 * g).copied()).flatten().filter(|s| *s != 0)
            };
            let Some(first) = sym(0).or(sym(group)) else { continue };
            match first {
                0xffe1 | 0xffe2 => held.shift = down,
                0xffe3 | 0xffe4 => held.ctrl = down,
                0xffe7..=0xffea => held.alt = down,
                0xffeb | 0xffec => held.cmd = down,
                0xfe03 | 0xff7e => held.altgr = down,
                _ if !down => {
                    last.remove(&code);
                }
                _ => {
                    let again = last.insert(code, Instant::now()).is_some_and(|t| t.elapsed() < Duration::from_millis(700));
                    // (letters as they are on this layout; one with another
                    // alphabet has Latin ones as its first)
                    if let Some(key) = sym(group).and_then(of_keysym).or_else(|| of_keysym(first)).filter(|_| !again) {
                        k.pressed(held, &key);
                    }
                }
            }
        }
        if any {
            (held, group) = state();
        }
        k.save(false);
        std::thread::sleep(Duration::from_millis(8));
    }
}

#[cfg(target_os = "linux")]
fn of_keysym(s: u32) -> Option<Key> {
    let named = |n: &str| Some(Key::Named(n.into()));
    match s {
        0x20 => Some(Key::Edit("Space")),
        0xff08 => Some(Key::Edit("Backspace")),
        0x21..=0x7e | 0xa1..=0xff => char::from_u32(s).map(|c| Key::Types(c.to_uppercase().to_string())),
        0x0100_00a1..=0x0110_ffff => char::from_u32(s - 0x0100_0000).map(|c| Key::Types(c.to_uppercase().to_string())),
        0xffb0..=0xffb9 => Some(Key::Types((s - 0xffb0).to_string())),
        0xffaa => Some(Key::Types("*".into())),
        0xffab => Some(Key::Types("+".into())),
        0xffad => Some(Key::Types("-".into())),
        0xffae | 0xffac => Some(Key::Types(".".into())),
        0xffaf => Some(Key::Types("/".into())),
        0xffbe..=0xffd5 => named(&format!("F{}", s - 0xffbe + 1)),
        0xff09 | 0xfe20 => named("Tab"),
        0xff0d | 0xff8d => named("Enter"),
        0xff1b => named("Esc"),
        0xffff | 0xff9f => named("Del"),
        0xff63 | 0xff9e => named("Ins"),
        0xff50 | 0xff95 => named("Home"),
        0xff57 | 0xff9c => named("End"),
        0xff55 | 0xff9a => named("PgUp"),
        0xff56 | 0xff9b => named("PgDn"),
        0xff51 | 0xff96 => named("←"),
        0xff52 | 0xff97 => named("↑"),
        0xff53 | 0xff98 => named("→"),
        0xff54 | 0xff99 => named("↓"),
        0xff61 => named("PrtSc"),
        _ => None,
    }
}

/// Look, many times a second, at which keys are down (Windows and the Mac).
/// The keys that type are only looked at while Ctrl, Alt or Command is held;
/// one that was down before that belongs to what was being typed.
#[cfg(any(windows, target_os = "macos", test))]
#[derive(Default)]
struct Watch {
    down: std::collections::BTreeSet<u16>,
    armed: bool,
}

#[cfg(any(windows, target_os = "macos", test))]
impl Watch {
    /// The keys that went down since the last look.
    fn look(&mut self, h: Held, named: &[u16], typing: &[u16], is_down: impl Fn(u16) -> bool) -> Vec<u16> {
        let armed = (h.ctrl || h.cmd || h.alt) && !h.altgr;
        let fresh = armed && !self.armed;
        self.armed = armed;
        let mut new = vec![];
        for (keys, on, quiet) in [(named, true, false), (typing, armed, fresh)] {
            for k in keys {
                if on && is_down(*k) {
                    if self.down.insert(*k) && !quiet {
                        new.push(*k);
                    }
                } else {
                    self.down.remove(k);
                }
            }
        }
        new
    }
}

#[cfg(windows)]
fn listen(stop: &AtomicBool, k: &mut Keeper) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, MapVirtualKeyW};
    // SAFETY: plain queries. (Only whether it is down now: the other bit
    // would tell of keys pressed earlier.)
    let is_down = |vk: u16| unsafe { GetAsyncKeyState(vk as i32) as u16 & 0x8000 != 0 };
    let named: Vec<u16> = [0x1B, 0x0D, 0x09, 0x2E, 0x2D, 0x24, 0x23, 0x21, 0x22, 0x25, 0x26, 0x27, 0x28, 0x2C].into_iter().chain(0x70..=0x87).collect();
    let typing: Vec<u16> = [0x20, 0x08, 0xE2].into_iter().chain(0x30..=0x39).chain(0x41..=0x5A).chain(0x60..=0x6F).chain(0xBA..=0xC0).chain(0xDB..=0xDF).collect();
    let key = |vk: u16| -> Option<Key> {
        Some(match vk {
            0x20 => Key::Edit("Space"),
            0x08 => Key::Edit("Backspace"),
            0x30..=0x39 | 0x41..=0x5A => Key::Types((vk as u8 as char).to_string()),
            0x60..=0x69 => Key::Types((vk - 0x60).to_string()),
            0x6A => Key::Types("*".into()),
            0x6B => Key::Types("+".into()),
            0x6D => Key::Types("-".into()),
            0x6E => Key::Types(".".into()),
            0x6F => Key::Types("/".into()),
            0x70..=0x87 => Key::Named(format!("F{}", vk - 0x6F)),
            0x1B => Key::Named("Esc".into()),
            0x0D => Key::Named("Enter".into()),
            0x09 => Key::Named("Tab".into()),
            0x2E => Key::Named("Del".into()),
            0x2D => Key::Named("Ins".into()),
            0x24 => Key::Named("Home".into()),
            0x23 => Key::Named("End".into()),
            0x21 => Key::Named("PgUp".into()),
            0x22 => Key::Named("PgDn".into()),
            0x25 => Key::Named("←".into()),
            0x26 => Key::Named("↑".into()),
            0x27 => Key::Named("→".into()),
            0x28 => Key::Named("↓".into()),
            0x2C => Key::Named("PrtSc".into()),
            _ => {
                // SAFETY: a plain query (which letter this key has).
                let c = unsafe { MapVirtualKeyW(vk as u32, 2) } & 0x7FFF;
                Key::Types(char::from_u32(c).filter(|c| !c.is_control())?.to_uppercase().to_string())
            }
        })
    };
    let mut w = Watch::default();
    // (what is down already doesn't count)
    let _ = w.look(Held::default(), &named, &typing, is_down);
    while !stop.load(Ordering::Relaxed) {
        // (AltGr is left Ctrl and right Alt together)
        let (lc, rc, la, ra) = (is_down(0xA2), is_down(0xA3), is_down(0xA4), is_down(0xA5));
        let altgr = lc && ra;
        let h = Held { ctrl: rc || (lc && !altgr), alt: la || (ra && !altgr), shift: is_down(0x10), cmd: is_down(0x5B) || is_down(0x5C), altgr };
        for vk in w.look(h, &named, &typing, is_down) {
            if let Some(key) = key(vk) {
                k.pressed(h, &key);
            }
        }
        k.save(false);
        std::thread::sleep(Duration::from_millis(8));
    }
}

#[cfg(target_os = "macos")]
fn listen(stop: &AtomicBool, k: &mut Keeper) {
    // (numbers of the keys, as on every Apple keyboard)
    const NAMED: [(u16, &str); 34] = [
        (0x35, "Esc"), (0x24, "Enter"), (0x4C, "Enter"), (0x30, "Tab"), (0x75, "Del"), (0x73, "Home"), (0x77, "End"), (0x74, "PgUp"), (0x79, "PgDn"), (0x7B, "←"), (0x7E, "↑"), (0x7C, "→"), (0x7D, "↓"),
        (0x7A, "F1"), (0x78, "F2"), (0x63, "F3"), (0x76, "F4"), (0x60, "F5"), (0x61, "F6"), (0x62, "F7"), (0x64, "F8"), (0x65, "F9"), (0x6D, "F10"), (0x67, "F11"), (0x6F, "F12"), (0x69, "F13"), (0x6B, "F14"), (0x71, "F15"), (0x6A, "F16"), (0x40, "F17"), (0x4F, "F18"), (0x50, "F19"), (0x5A, "F20"), (0x72, "Ins"),
    ];
    let named: Vec<u16> = NAMED.iter().map(|n| n.0).collect();
    let typing: Vec<u16> = (0x00..=0x32).filter(|c| ![0x24, 0x30, 0x0A].contains(c)).chain(0x41..=0x5C).filter(|c| !named.contains(c)).collect();
    let mut w = Watch::default();
    let _ = w.look(Held::default(), &named, &typing, crate::mac::key_down);
    while !stop.load(Ordering::Relaxed) {
        let f = crate::mac::modifiers();
        let h = Held { shift: f & 1 << 17 != 0, ctrl: f & 1 << 18 != 0, alt: f & 1 << 19 != 0, cmd: f & 1 << 20 != 0, altgr: false };
        for c in w.look(h, &named, &typing, crate::mac::key_down) {
            let key = match (c, NAMED.iter().find(|n| n.0 == c)) {
                (_, Some((_, n))) => Key::Named(n.to_string()),
                (0x31, _) => Key::Edit("Space"),
                (0x33, _) => Key::Edit("Backspace"),
                _ => match crate::mac::letter_of(c) {
                    Some(l) => Key::Types(l),
                    None => continue,
                },
            };
            k.pressed(h, &key);
        }
        k.save(false);
        std::thread::sleep(Duration::from_millis(8));
    }
}

// ------------------------------------------------------- on the timeline

/// One keycap clip: when, how long, and its text ("Ctrl+Z ×3").
type Shown = (f64, f64, String);

/// Which presses are shown, and for how long: until `secs` after the last of
/// several quick ones, or until the next comes.
fn shown(presses: &[(f64, String)], all: bool, secs: f64) -> Vec<Shown> {
    let mut groups: Vec<(f64, f64, &str, u32)> = vec![];
    for (t, k) in presses.iter().filter(|p| all || !bare(&p.1)) {
        match groups.last_mut() {
            Some(g) if g.2 == k && t - g.1 < 1.0 => (g.1, g.3) = (*t, g.3 + 1),
            _ => groups.push((*t, *t, k, 1)),
        }
    }
    let mut out = vec![];
    for (i, (from, last, k, n)) in groups.iter().enumerate() {
        let next = groups.get(i + 1).map_or(f64::MAX, |g| g.0);
        let dur = (last + secs).min(next) - from;
        if dur > 0.05 {
            out.push((*from, dur, if *n > 1 { format!("{k} ×{n}") } else { k.to_string() }));
        }
    }
    out
}

/// The track they are on.
pub const TRACK: &str = "Keys";

impl App {
    /// A text drawn as keycaps, near the bottom of the picture.
    pub fn keys_clip(&mut self, start: f64, dur: f64, text: String) -> Clip {
        let (w, h) = (self.project.width as f32, self.project.height as f32);
        let size = (h * 0.042).min(w * 0.05).max(16.0).round();
        let ann = TextAnn { text, size, keycaps: true, background: [36, 40, 52, 242], color: [255, 255, 255, 255], padding: 0.0, corner: (size * 0.28).round(), ..Default::default() };
        let mut c = self.project.make_clip(ClipContent::Text(ann), start, dur.max(0.1));
        // (above captions, if there are any)
        let captions = self.project.tracks.iter().flat_map(|t| &t.clips).any(|c| matches!(&c.content, ClipContent::Text(t) if t.caption));
        c.xform.cy = h * if captions { 0.77 } else { 0.9 };
        c.pinned = true;
        self.styles.for_new(&self.project, &mut c);
        c
    }

    /// Annotate › Keys.
    pub fn add_keys(&mut self) {
        let (at, dur) = self.project.on_top(self.playhead, 2.0);
        let c = self.keys_clip(at, dur, "Ctrl+S".into());
        let id = c.id;
        let own = self.project.tracks.iter().position(|t| t.name == TRACK && !t.locked && t.fits(at, dur, None));
        let ti = own.unwrap_or_else(|| self.project.track_above(at, dur));
        let ti = self.project.place_clip(c, ti);
        // (the next ones come there, too)
        if self.project.tracks[ti].clips.len() == 1 && !self.project.tracks.iter().any(|t| t.name == TRACK) {
            self.project.tracks[ti].name = TRACK.into();
        }
        (self.selected, self.type_into, self.reveal) = (Some(id), Some(id), true);
    }

    /// The part of the Cursor panel about shortcuts.
    pub fn keys_ui(&mut self, ui: &mut eframe::egui::Ui, c: &Clip) {
        use eframe::egui::RichText;
        if !self.has_keys(c) {
            return;
        }
        crate::theme::section(ui, "Keyboard shortcuts");
        let track = self.project.tracks.iter().position(|t| t.name == TRACK && t.clips.iter().any(|k| k.start < c.end() && k.end() > c.start));
        if let Some(ti) = track {
            let mut on = !self.project.tracks[ti].hidden;
            if ui.checkbox(&mut on, "Show them").on_hover_text("The eye of the track \"Keys\"").changed() {
                self.project.tracks[ti].hidden = !on;
            }
        }
        let mut again = false;
        again |= ui.checkbox(&mut self.keys_all, "Also Enter, Tab and the arrows").changed();
        ui.horizontal(|ui| {
            ui.label("Each for");
            again |= ui.add(crate::theme::num(&mut self.keys_secs).speed(0.05).range(0.3..=10.0).suffix(" s").fixed_decimals(1)).changed();
        });
        let press = ui.button(if track.is_some() { "Put them on the timeline again" } else { "Put them on the timeline" }).on_hover_text("As they were recorded: changes you made to them are lost").clicked();
        // (changes on their own only count while nothing was changed by hand)
        if press || (again && track.is_some()) {
            let n = self.show_keys(&[c.id], self.keys_all, self.keys_secs);
            self.status = if n > 0 { format!("{n} shortcuts are on the track \"{TRACK}\"") } else { "No shortcuts were pressed during this clip".into() };
        }
        ui.label(RichText::new("Click one on the timeline to change what it says, its size and its colours.").weak().small());
    }

    /// The shortcuts recorded with a clip of the screen, as they are on the
    /// timeline now.
    fn presses_of(&self, c: &Clip) -> Vec<(f64, String)> {
        let Some(f) = c.media_id().and_then(|m| self.project.media(m)).and_then(|m| file_for(&m.path)) else { return vec![] };
        let on = |t: f64| c.start + (t - c.src_in) / c.speed.max(1e-6);
        load(&f).presses.into_iter().map(|p| (on(p.0 as f64), p.1)).filter(|p| p.0 >= c.start - 1e-6 && p.0 < c.end() - 0.05).collect()
    }

    /// Has this clip a log of shortcuts? (looked up once a file)
    pub fn has_keys(&mut self, c: &Clip) -> bool {
        let Some(m) = c.media_id().and_then(|m| self.project.media(m)) else { return false };
        let path = m.path.clone();
        *self.keys_known.entry(path.clone()).or_insert_with(|| file_for(&path).is_some_and(|f| f.is_file()))
    }

    /// Show the shortcuts of these clips of the screen, in place of those
    /// that are shown there now. Returns how many.
    pub fn show_keys(&mut self, clips: &[Id], all: bool, secs: f64) -> usize {
        let mut n = 0;
        for id in clips {
            let Some(c) = self.project.clip(*id).cloned() else { continue };
            let end = c.end();
            let list = shown(&self.presses_of(&c), all, secs);
            let ti = match self.project.tracks.iter().position(|t| t.name == TRACK && !t.locked) {
                Some(ti) => ti,
                None if list.is_empty() => continue,
                None => {
                    let ti = self.project.add_track();
                    self.project.tracks[ti].name = TRACK.into();
                    ti
                }
            };
            self.project.tracks[ti].clips.retain(|k| k.end() <= c.start + 1e-6 || k.start >= end - 1e-6);
            for (at, dur, text) in list {
                let k = self.keys_clip(at, dur.min(end - at), text);
                self.project.tracks[ti].clips.push(k);
                n += 1;
            }
            self.project.tracks[ti].sort();
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(s: &str) -> Held {
        Held { ctrl: s.contains('c'), alt: s.contains('a'), shift: s.contains('s'), cmd: s.contains('w'), altgr: s.contains('g') }
    }

    #[test]
    fn typing_is_never_written_down() {
        let t = |k: &str| Key::Types(k.into());
        for (h, k) in [("", t("A")), ("s", t("A")), ("g", t("@")), ("gs", t("€")), ("cag", t("Q")), ("", Key::Edit("Space")), ("s", Key::Edit("Space")), ("", Key::Edit("Backspace"))] {
            assert_eq!(shortcut(held(h), &k), None, "{h} {k:?}");
        }
        assert_eq!(shortcut(held("cs"), &t("S")).unwrap(), "Ctrl+Shift+S");
        assert_eq!(shortcut(held("c"), &Key::Edit("Space")).unwrap(), "Ctrl+Space");
        assert_eq!(shortcut(held(""), &Key::Named("F5".into())).unwrap(), "F5");
        assert!(shortcut(held("w"), &t("D")).unwrap().ends_with("+D"));
        assert_eq!(shortcut(held("a"), &t("E")).is_none(), cfg!(target_os = "macos"));
    }

    /// A key that was being typed when Ctrl went down is no shortcut.
    #[test]
    fn keys_from_before_the_shortcut_dont_count() {
        let mut w = Watch::default();
        let mut look = |h: &str, down: &[u16]| w.look(held(h), &[1, 2], &[10, 11], |k| down.contains(&k));
        assert!(look("", &[10]).is_empty());
        assert!(look("c", &[10]).is_empty(), "typed before");
        assert_eq!(look("c", &[10, 11]), [11]);
        assert!(look("c", &[10, 11]).is_empty(), "held");
        assert!(look("c", &[]).is_empty());
        assert_eq!(look("c", &[10]), [10]);
        assert!(look("g", &[11]).is_empty());
        assert_eq!(look("", &[2]), [2]);
        assert!(look("", &[2, 10, 11]).is_empty());
    }

    #[test]
    fn chords_and_groups() {
        assert_eq!(chord("Ctrl+Shift++"), ["Ctrl", "Shift", "+"]);
        assert_eq!(chord("+"), ["+"]);
        assert_eq!(chord(" Ctrl + S "), ["Ctrl", "S"]);
        let p = |v: &[(f64, &str)]| v.iter().map(|x| (x.0, x.1.to_string())).collect::<Vec<_>>();
        let l = p(&[(1.0, "Ctrl+C"), (2.0, "Ctrl+V"), (2.4, "Ctrl+V"), (2.9, "Ctrl+V"), (3.0, "Enter"), (6.0, "F5")]);
        assert_eq!(shown(&l, false, 1.5), [(1.0, 1.0, "Ctrl+C".into()), (2.0, 2.9 + 1.5 - 2.0, "Ctrl+V ×3".to_string()), (6.0, 1.5, "F5".into())]);
        assert_eq!(shown(&l, true, 1.5).len(), 4);
    }

    #[test]
    fn logs_follow_the_videos_clock() {
        let d = std::env::temp_dir().join(format!("camtux-keys-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        write(&d.join("keys.json"), &KeyLog { presses: vec![Press(1.0, "Ctrl+A".into()), Press(9.0, "Ctrl+B".into())] });
        let v = |n: &str| d.join(n);
        // (the log began 0.4 s before the first video; the second at 8 s)
        for_each(&d, &[(v("screen.mp4"), 0.0), (v("screen-2.mp4"), 8.0)], -0.4);
        let l = load(&file_for(&v("screen.mp4")).unwrap());
        assert!((l.presses[0].0 - 0.6).abs() < 1e-4 && l.presses.len() == 2);
        let l = load(&d.join("keys-2.json"));
        assert!(l.presses.len() == 1 && (l.presses[0].0 - 0.6).abs() < 1e-4);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The real thing, on a real (X) screen: shortcuts are there, what was
    /// typed isn't, nor anything from after it stopped.
    #[cfg(target_os = "linux")]
    #[test]
    fn listens_to_shortcuts_only() {
        if std::env::var_os("CAMTUX_REC_TEST").is_none() || !crate::proc::on_path("xdotool") {
            return;
        }
        let d = std::env::temp_dir().join(format!("camtux-listen-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let x = |a: &[&str]| {
            assert!(crate::proc::command("xdotool").args(a).status().unwrap().success());
            std::thread::sleep(Duration::from_millis(60));
        };
        let l = Listener::start(&d, crate::record::Pace::new());
        std::thread::sleep(Duration::from_millis(400));
        x(&["key", "ctrl+shift+s"]);
        x(&["type", "--delay", "15", "Hunter2 secret!"]);
        x(&["key", "F5"]);
        x(&["key", "Return"]);
        x(&["key", "alt+Tab"]);
        x(&["key", "super+e"]);
        x(&["key", "ctrl+z"]);
        x(&["key", "ctrl+z"]);
        std::thread::sleep(Duration::from_millis(200));
        drop(l);
        x(&["key", "ctrl+q"]);
        let s = std::fs::read_to_string(d.join("keys.json")).unwrap();
        let got: Vec<String> = load(&d.join("keys.json")).presses.into_iter().map(|p| p.1).collect();
        assert_eq!(got, ["Ctrl+Shift+S", "F5", "Enter", "Alt+Tab", "Super+E", "Ctrl+Z", "Ctrl+Z"], "{s}");
        std::fs::remove_dir_all(&d).unwrap();
    }
}
