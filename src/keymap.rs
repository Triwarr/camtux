//! What the keys do. One list for the editor, the menus, the F1 window and
//! the settings, where people can choose other keys.

use eframe::egui::{Event, Key, Modifiers};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bind {
    pub mods: Modifiers,
    pub key: Key,
}

pub struct Action {
    pub id: &'static str,
    pub label: &'static str,
    pub group: &'static str,
    /// As CamTux comes: one or more, with a space between them.
    keys: &'static str,
    /// Also in the middle of typing a text (saving, above all).
    pub typing: bool,
    /// Again and again while the key is held.
    pub repeats: bool,
}

const fn a(group: &'static str, id: &'static str, label: &'static str, keys: &'static str) -> Action {
    Action { id, label, group, keys, typing: false, repeats: false }
}
const fn typing(a: Action) -> Action {
    Action { typing: true, ..a }
}
const fn repeats(a: Action) -> Action {
    Action { repeats: true, ..a }
}

pub const GROUPS: [&str; 5] = ["Project", "Playback", "Editing", "Selecting", "Timeline"];

pub const ACTIONS: &[Action] = &[
    typing(a("Project", "new", "New project", "Ctrl+N")),
    typing(a("Project", "open", "Open a project", "Ctrl+O")),
    typing(a("Project", "save", "Save", "Ctrl+S")),
    typing(a("Project", "saveas", "Save as", "Ctrl+Shift+S")),
    typing(a("Project", "import", "Import media", "Ctrl+I")),
    typing(a("Project", "export", "Export", "Ctrl+E")),
    typing(a("Project", "record", "New recording, or stop", "Ctrl+R")),
    typing(a("Project", "quit", "Quit", "Ctrl+Q")),
    a("Playback", "play", "Play / pause", "Space"),
    a("Playback", "playsel", "Play the selection", "Shift+Space"),
    repeats(a("Playback", "jback", "Back 5 s", "J")),
    a("Playback", "kstop", "Stop", "K"),
    a("Playback", "lplay", "Play", "L"),
    repeats(a("Playback", "left", "One frame back", "ArrowLeft")),
    repeats(a("Playback", "right", "One frame forward", "ArrowRight")),
    a("Playback", "home", "To the start", "Home"),
    a("Playback", "end", "To the end", "End"),
    a("Editing", "split", "Split at the playhead", "S"),
    a("Editing", "delete", "Delete, leave a gap", "Delete Backspace"),
    a("Editing", "rippledel", "Delete and close the gap", "Shift+Delete Shift+Backspace"),
    a("Editing", "cut", "Cut (a range: closes the gap)", "Ctrl+X"),
    a("Editing", "copy", "Copy", "Ctrl+C"),
    a("Editing", "paste", "Paste at the playhead", "Ctrl+V"),
    a("Editing", "dup", "Duplicate", "Ctrl+D"),
    a("Editing", "group", "Group", "Ctrl+G"),
    a("Editing", "ungroup", "Ungroup", "Ctrl+Shift+G"),
    a("Editing", "freeze", "Freeze the frame for 3 s", "F"),
    repeats(a("Editing", "undo", "Undo", "Ctrl+Z")),
    repeats(a("Editing", "redo", "Redo", if cfg!(target_os = "macos") { "Ctrl+Shift+Z Ctrl+Y" } else { "Ctrl+Y Ctrl+Shift+Z" })),
    a("Selecting", "all", "Everything", "Ctrl+A"),
    a("Selecting", "after", "All after it on its track", "Shift+ArrowRight"),
    a("Selecting", "after-all", "All after it, all tracks", "Ctrl+Shift+ArrowRight"),
    a("Timeline", "marker", "Add a marker", "M"),
    repeats(a("Timeline", "prevmarker", "Previous marker", "OpenBracket")),
    repeats(a("Timeline", "nextmarker", "Next marker", "CloseBracket")),
];

/// The keys people chose themselves: by the name of what they do. Empty: no
/// key at all.
pub type Own = BTreeMap<String, String>;

#[cfg(not(test))]
static OWN: std::sync::RwLock<Own> = std::sync::RwLock::new(BTreeMap::new());
// (tests run side by side, each with its own keys)
#[cfg(test)]
thread_local! {
    static OWN: std::cell::RefCell<Own> = const { std::cell::RefCell::new(BTreeMap::new()) };
}

fn with_own<T>(f: impl FnOnce(&mut Own) -> T) -> T {
    #[cfg(not(test))]
    return f(&mut OWN.write().unwrap_or_else(|e| e.into_inner()));
    #[cfg(test)]
    OWN.with(|o| f(&mut o.borrow_mut()))
}

pub fn chosen() -> Own {
    with_own(|o| o.clone())
}

/// (What an older or newer CamTux, or a hand, wrote there and this one
/// doesn't know or can't use is left out, and no key does two things.)
pub fn set(keys: Own) {
    let mut good = Own::new();
    for (id, k) in &keys {
        let Some(a) = action(id) else { continue };
        match parse(k) {
            Some(b) if refused(a.id, b).is_none() => give(&mut good, a.id, Some(b)),
            None if k.is_empty() => give(&mut good, a.id, None),
            _ => {}
        }
    }
    with_own(|o| *o = good);
}

pub fn action(id: &str) -> Option<&'static Action> {
    ACTIONS.iter().find(|a| a.id == id)
}

/// "Ctrl+Shift+S", as it is written down.
pub fn parse(s: &str) -> Option<Bind> {
    let mut mods = Modifiers::NONE;
    let mut key = None;
    for p in s.split('+') {
        match p.trim() {
            "Ctrl" => mods |= Modifiers::COMMAND,
            "Shift" => mods |= Modifiers::SHIFT,
            "Alt" => mods |= Modifiers::ALT,
            k if key.is_none() => key = Some(Key::from_name(k)?),
            _ => return None,
        }
    }
    Some(Bind { mods, key: key.filter(|k| !only_with_another(*k))? })
}

impl Bind {
    fn with(self, key: &str) -> String {
        let m = [(self.mods.command, "Ctrl+"), (self.mods.shift, "Shift+"), (self.mods.alt, "Alt+")];
        m.iter().filter(|m| m.0).map(|m| m.1).chain([key]).collect()
    }
    /// The way [`parse`] reads it.
    pub fn written(self) -> String {
        self.with(self.key.name())
    }
    /// The way people know it (a Mac's signs are up to who shows it).
    pub fn plain(self) -> String {
        self.with(match self.key {
            Key::ArrowLeft => "←",
            Key::ArrowRight => "→",
            Key::ArrowUp => "↑",
            Key::ArrowDown => "↓",
            Key::Delete => "Del",
            Key::OpenBracket => "[",
            Key::CloseBracket => "]",
            // (as a sign it would look like the one between keys)
            Key::Plus => "Plus",
            k => k.symbol_or_name(),
        })
    }
    /// In menus and hints on this system: "Ctrl+Shift+S", "⇧⌘S" on a Mac.
    pub fn shown(self) -> String {
        if cfg!(target_os = "macos") { self.on_a_mac() } else { self.plain() }
    }
    fn on_a_mac(self) -> String {
        let key = Bind { mods: Modifiers::NONE, key: self.key }.plain();
        let m = [(self.mods.alt, "⌥"), (self.mods.shift, "⇧"), (self.mods.command, "⌘")];
        m.iter().filter(|m| m.0).map(|m| m.1).chain([if self.key == Key::Delete || self.key == Key::Backspace { "⌫" } else { &key }]).collect()
    }
    fn many(self) -> u32 {
        self.mods.command as u32 + self.mods.shift as u32 + self.mods.alt as u32
    }
}

/// The keys of something, the usual ones or people's own.
pub fn of(id: &str) -> Vec<Bind> {
    match with_own(|o| o.get(id).cloned()) {
        Some(k) => parse(&k).into_iter().collect(),
        None => usual(id),
    }
}

fn usual(id: &str) -> Vec<Bind> {
    action(id).map(|a| a.keys.split(' ').filter_map(parse).collect()).unwrap_or_default()
}

/// For the end of a menu's row. Empty without a key.
pub fn shown(id: &str) -> String {
    of(id).first().map(|b| b.shown()).unwrap_or_default()
}

/// A hint with the keys that are in it: "Split the clip ({split})" is "Split
/// the clip (S)". Without a key it is "Split the clip", and elsewhere in a
/// sentence what the key would do.
pub fn hint(text: &str) -> String {
    let mut s = text.to_string();
    for a in ACTIONS {
        let at = format!("{{{}}}", a.id);
        if s.contains(&at) {
            let k = shown(a.id);
            s = if k.is_empty() { s.replace(&format!(" ({at})"), "").replace(&at, &format!("\"{}\"", a.label)) } else { s.replace(&at, &k) };
        }
    }
    s
}

/// What a key press does. The one with the most of Ctrl, Shift and Alt wins:
/// Ctrl+Shift+S isn't Ctrl+S.
pub fn meant(mods: Modifiers, key: Key) -> Option<&'static Action> {
    // (a Mac's Control isn't its Command, and nothing here is for it)
    if mods.ctrl && (cfg!(target_os = "macos") || !mods.command) {
        return None;
    }
    // (some keyboards need Shift or Alt to type a bracket or a comma)
    let sign = matches!(key, Key::OpenBracket | Key::CloseBracket | Key::OpenCurlyBracket | Key::CloseCurlyBracket | Key::Comma | Key::Period | Key::Semicolon | Key::Colon | Key::Slash | Key::Backslash | Key::Pipe | Key::Questionmark | Key::Exclamationmark | Key::Plus | Key::Minus | Key::Equals | Key::Quote | Key::Backtick);
    let fits = |b: &Bind| b.key == key && mods.command == b.mods.command && (sign && mods.matches_logically(b.mods) || (mods.shift, mods.alt) == (b.mods.shift, b.mods.alt));
    ACTIONS.iter().filter_map(|a| of(a.id).iter().filter(|b| fits(b)).map(|b| b.many()).max().map(|n| (n, a))).max_by_key(|x| x.0).map(|x| x.1)
}

/// The key press an event is. (The window makes events of their own of
/// Ctrl+X, C and V, and of Shift+Del on Windows.)
pub fn press(e: &Event, now: Modifiers) -> Option<(Modifiers, Key, bool)> {
    match e {
        // (Ctrl, Shift and Alt are pressed first, and mean nothing yet)
        Event::Key { key, .. } if only_with_another(*key) => None,
        Event::Key { key, pressed: true, repeat, modifiers, .. } => Some((*modifiers, *key, *repeat)),
        Event::Cut if now.shift => Some((Modifiers::SHIFT, Key::Delete, false)),
        Event::Cut => Some((Modifiers::COMMAND, Key::X, false)),
        Event::Copy => Some((Modifiers::COMMAND, Key::C, false)),
        Event::Paste(_) => Some((Modifiers::COMMAND, Key::V, false)),
        _ => None,
    }
}

fn only_with_another(k: Key) -> bool {
    matches!(k, Key::ShiftLeft | Key::ShiftRight | Key::ControlLeft | Key::ControlRight | Key::AltLeft | Key::AltRight | Key::SuperLeft | Key::SuperRight)
}

/// Why a key can't be chosen, if it can't.
pub fn refused(id: &str, b: Bind) -> Option<&'static str> {
    match b.key {
        // (the window says nothing at all when there is nothing to paste)
        Key::V if id != "paste" && b.mods == Modifiers::COMMAND => Some("That key can only paste."),
        Key::Escape | Key::F1 | Key::Tab | Key::Enter => Some("CamTux needs that key itself."),
        Key::Copy | Key::Cut | Key::Paste => Some("That key belongs to the clipboard."),
        Key::W | Key::H | Key::M if cfg!(target_os = "macos") && b.mods.command => Some("macOS needs that key itself."),
        Key::Q if cfg!(target_os = "macos") && b.mods.command && id != "quit" => Some("macOS needs that key itself."),
        Key::Comma if cfg!(target_os = "macos") && b.mods.command => Some("That key opens these settings."),
        Key::Num2 if cfg!(target_os = "macos") && b.mods.command && b.mods.shift => Some("That key starts and stops a recording."),
        Key::F4 if cfg!(not(target_os = "macos")) && b.mods.alt => Some("That key closes the window."),
        _ => None,
    }
}

/// Who has this key already?
pub fn used_by(b: Bind, but: &str) -> Option<&'static Action> {
    ACTIONS.iter().find(|a| a.id != but && of(a.id).contains(&b))
}

/// This key (none: no key) does that from now on, and nothing else.
pub fn choose(id: &'static str, b: Option<Bind>) {
    let mut keys = chosen();
    give(&mut keys, id, b);
    with_own(|o| *o = keys);
}

fn give(keys: &mut Own, id: &str, b: Option<Bind>) {
    if let Some(b) = b {
        while let Some(o) = ACTIONS.iter().find(|a| a.id != id && now(keys, a.id).contains(&b)) {
            // (its other key stays, if it has two)
            let left = now(keys, o.id).into_iter().find(|x| *x != b).map(|x| x.written()).unwrap_or_default();
            keys.insert(o.id.into(), left);
        }
    }
    // (the key it comes with isn't one's own)
    if b.is_some_and(|b| usual(id) == [b]) {
        keys.remove(id);
    } else {
        keys.insert(id.into(), b.map(|b| b.written()).unwrap_or_default());
    }
}

fn now(keys: &Own, id: &str) -> Vec<Bind> {
    keys.get(id).map_or_else(|| usual(id), |k| parse(k).into_iter().collect())
}

/// Back to the key it comes with. False: something else has that now.
pub fn usual_again(id: &'static str) -> bool {
    if usual(id).iter().any(|b| used_by(*b, id).is_some()) {
        return false;
    }
    let mut keys = chosen();
    keys.remove(id);
    set(keys);
    true
}

pub fn is_own(id: &str) -> bool {
    with_own(|o| o.contains_key(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_does_one_thing() {
        let mut all: Vec<(Bind, &str)> = vec![];
        for a in ACTIONS {
            assert!(GROUPS.contains(&a.group) && !usual(a.id).is_empty(), "{}", a.id);
            assert_eq!(usual(a.id).len(), a.keys.split(' ').count(), "{}", a.keys);
            for b in usual(a.id) {
                assert!(refused(a.id, b).is_none() && parse(&b.written()) == Some(b), "{b:?}");
                assert!(!all.iter().any(|x| x.0 == b), "{b:?} twice");
                all.push((b, a.id));
                assert_eq!(meant(b.mods, b.key).map(|x| x.id), Some(a.id));
            }
        }
        for bad in ["", "Ctrl+", "Ctrl+NoSuchKey", "S+D", "Ctrl", "ControlLeft"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        let b = parse("Ctrl+Shift+Alt+Delete").unwrap();
        assert_eq!((b.plain().as_str(), b.on_a_mac().as_str()), ("Ctrl+Shift+Alt+Del", "⌥⇧⌘⌫"));
        // a Mac's Control is another key
        assert!(meant(Modifiers { ctrl: true, mac_cmd: false, command: false, ..Modifiers::NONE }, Key::S).is_none());
        assert_eq!(parse("Shift+ArrowRight").unwrap().on_a_mac(), "⇧→");
    }

    #[test]
    fn keys_can_be_chosen() {
        let b = |s: &str| parse(s).unwrap();
        let does = |s: &str| meant(b(s).mods, b(s).key).map(|a| a.id);
        // another key for splitting: the old one does nothing then
        choose("split", Some(b("Ctrl+B")));
        assert_eq!((does("Ctrl+B"), does("S"), hint("Split ({split})").contains('B')), (Some("split"), None, true));
        // one that something else had: that keeps its second key, or none
        assert_eq!(used_by(b("Delete"), "split").map(|a| a.id), Some("delete"));
        choose("split", Some(b("Delete")));
        assert_eq!((does("Delete"), does("Backspace"), does("Ctrl+B")), (Some("split"), Some("delete"), None));
        choose("marker", Some(b("Space")));
        assert_eq!((of("play"), shown("play")), (vec![], String::new()));
        assert_eq!(hint("Play ({play}). {play} again stops."), "Play. \"Play / pause\" again stops.");
        // back: only when nothing else has it now
        assert!(!usual_again("play") && usual_again("marker") && usual_again("play") && does("Space") == Some("play"));
        // Shift+Del isn't Del, also when it does nothing any more
        choose("rippledel", Some(b("Ctrl+Backspace")));
        assert_eq!((does("Shift+Delete"), does("Ctrl+Backspace"), does("Shift+S")), (None, Some("rippledel"), None));
        assert_eq!((does("Shift+OpenBracket"), parse("Ctrl+Comma").unwrap().plain().as_str()), (Some("prevmarker"), "Ctrl+,"));
        // with Shift it is another one, also when one of the two is new
        choose("freeze", Some(b("Ctrl+Shift+E")));
        assert_eq!((does("Ctrl+E"), does("Ctrl+Shift+E")), (Some("export"), Some("freeze")));
        // what is in the settings file and makes no sense is left out
        set([("split", "Ctrl+B"), ("nothing", "S"), ("play", "Ctrl+What")].map(|(a, b)| (a.to_string(), b.to_string())).into());
        assert_eq!((chosen().len(), does("Space")), (1, Some("play")));
        // nor one that can't work, and none does two things
        set([("split", "Space"), ("marker", "F1"), ("freeze", "Space")].map(|(a, b)| (a.to_string(), b.to_string())).into());
        let who: Vec<_> = ACTIONS.iter().filter(|a| of(a.id).contains(&b("Space"))).map(|a| a.id).collect();
        assert_eq!((who.len(), does("M")), (1, Some("marker")), "{who:?}");
        set(Own::new());
        // two that change places, saved and read again
        choose("split", Some(b("M")));
        choose("marker", Some(b("S")));
        set(chosen());
        assert_eq!((does("M"), does("S")), (Some("split"), Some("marker")));
        // the key it came with is nothing of one's own
        choose("marker", Some(b("M")));
        choose("split", Some(b("S")));
        assert!(chosen().is_empty(), "{:?}", chosen());
        set(Own::new());
    }
}
