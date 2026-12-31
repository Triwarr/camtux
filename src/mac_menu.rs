//! The menu bar at the top of a Mac's screen. What is chosen there reaches
//! the editor as the key press it stands for, so both do the same.
//!
//! The Edit menu also gives the Mac's own dialogs their Copy, Paste and Undo:
//! those keys come from the menu there.

use eframe::egui::{Event, Key, Modifiers};
use objc2::rc::{Allocated, Retained};
use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{class, define_class, msg_send, sel};
use objc2_foundation::{NSObject, NSString};
use std::sync::Mutex;

/// What was chosen since the last picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Chosen {
    /// From the Edit menu: for the text that is being typed, or the project.
    Edit(&'static str),
    /// Something without a key: its name.
    Do(&'static str),
}

static CHOSEN: Mutex<Vec<Chosen>> = Mutex::new(vec![]);

/// Is a menu's key being held? (Undo goes on then, everything else is done
/// once.)
fn held() -> bool {
    // SAFETY: documented queries, on the main thread; only the press of a key
    // is asked whether it repeats.
    unsafe {
        let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
        let e: Option<Retained<AnyObject>> = msg_send![&*app, currentEvent];
        e.is_some_and(|e| {
            let kind: usize = msg_send![&*e, type];
            let again: Bool = if kind == 10 { msg_send![&*e, isARepeat] } else { Bool::NO };
            again.as_bool()
        })
    }
}

fn choose(c: Chosen) {
    if !matches!(c, Chosen::Edit("undo" | "redo")) && held() {
        return;
    }
    if let Ok(mut v) = CHOSEN.lock() {
        v.push(c);
    }
    crate::mac::wake();
}

const SHIFT: u64 = 1 << 17;
const CONTROL: u64 = 1 << 18;
const OPTION: u64 = 1 << 19;
const COMMAND: u64 = 1 << 20;

/// The editor's own entries: label, key, with Shift, what it does.
type Entry = (&'static str, &'static str, bool, Chosen);
const LINE: Entry = ("", "", false, Chosen::Do(""));

// (their keys are the ones of `keymap`, which people can change)
const FILE: &[Entry] = &[
    ("New Project", "", false, Chosen::Do("new")),
    ("Open Project…", "", false, Chosen::Do("open")),
    LINE,
    ("Save", "", false, Chosen::Do("save")),
    ("Save As…", "", false, Chosen::Do("saveas")),
    ("Save a Copy with All Media…", "", false, Chosen::Do("pack")),
    LINE,
    ("Import Media…", "", false, Chosen::Do("import")),
    ("Export…", "", false, Chosen::Do("export")),
];
const RECORD: &[Entry] = &[("New Recording…", "", false, Chosen::Do("record")), ("Start or Stop Recording", "2", true, Chosen::Do("toggle"))];
const APP: &[Entry] = &[("Settings…", ",", false, Chosen::Do("settings"))];
const HELP: &[Entry] = &[("Keyboard Shortcuts", "", false, Chosen::Do("shortcuts")), ("User Guide", "", false, Chosen::Do("guide")), ("Enable or Disable Tutorial", "", false, Chosen::Do("tutorial")), ("Report a Problem or Idea…", "", false, Chosen::Do("report")), ("Save Log for a Report…", "", false, Chosen::Do("log")), LINE, ("What’s New", "", false, Chosen::Do("changelog")), ("Check for Updates…", "", false, Chosen::Do("update")), LINE, ("About CamTux", "", false, Chosen::Do("about"))];
const OWN: [&[Entry]; 4] = [FILE, RECORD, HELP, APP];

/// The key of an entry and what goes with it. (Only letters and digits: for
/// the others the menu shows none, and the editor gets the key itself.)
fn key_of(e: &Entry) -> (String, u64) {
    let Chosen::Do(id) = e.3 else { return (e.1.into(), COMMAND) };
    if crate::keymap::action(id).is_none() {
        return (e.1.into(), COMMAND | if e.2 { SHIFT } else { 0 });
    }
    let b = crate::keymap::of(id).into_iter().find(|b| b.mods.command && b.key.name().len() == 1);
    b.map_or((String::new(), 0), |b| (b.key.name().to_lowercase(), COMMAND | if b.mods.shift { SHIFT } else { 0 } | if b.mods.alt { OPTION } else { 0 }))
}

/// What the entries of the Edit menu are called in `keymap`.
fn edits(action: &[u8]) -> Option<&'static str> {
    Some(match action {
        b"undo:" => "undo",
        b"redo:" => "redo",
        b"cut:" => "cut",
        b"copy:" => "copy",
        b"paste:" => "paste",
        b"selectAll:" => "all",
        b"terminate:" => "quit",
        _ => return None,
    })
}

/// Other keys were chosen: the menus show them.
pub fn show_keys() {
    keys(false);
}

/// While a key is being chosen the menu bar has none of its own: the
/// settings hear of each.
pub fn quiet(on: bool) {
    keys(on);
}

/// The keys of macOS's own entries.
fn native(action: &[u8]) -> Option<(&'static str, u64)> {
    Some(match action {
        b"performClose:" => ("w", COMMAND),
        b"performMiniaturize:" => ("m", COMMAND),
        b"hide:" => ("h", COMMAND),
        b"hideOtherApplications:" => ("h", COMMAND | OPTION),
        b"toggleFullScreen:" => ("f", COMMAND | CONTROL),
        _ => return None,
    })
}

fn keys(quiet: bool) {
    // SAFETY: on the main thread; documented queries, and only the entries
    // made below have these numbers together with that action.
    unsafe {
        let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
        let bar: Option<Retained<AnyObject>> = msg_send![&*app, mainMenu];
        let Some(bar) = bar else { return };
        let menus: isize = msg_send![&*bar, numberOfItems];
        for i in 0..menus {
            let top: Retained<AnyObject> = msg_send![&*bar, itemAtIndex: i];
            let sub: Option<Retained<AnyObject>> = msg_send![&*top, submenu];
            let Some(sub) = sub else { continue };
            let n: isize = msg_send![&*sub, numberOfItems];
            for k in 0..n {
                let it: Retained<AnyObject> = msg_send![&*sub, itemAtIndex: k];
                let action: Option<Sel> = msg_send![&*it, action];
                let (key, mods) = if let Some(id) = action.and_then(|a| edits(a.name().to_bytes())) {
                    key_of(&("", "", false, Chosen::Do(id)))
                } else if action == Some(sel!(chosen:)) {
                    let tag: isize = msg_send![&*it, tag];
                    let Some(e) = OWN.get(tag as usize / 100).and_then(|m| m.get(tag as usize % 100)) else { continue };
                    key_of(e)
                } else if let Some((key, mods)) = action.and_then(|a| native(a.name().to_bytes())) {
                    (key.into(), mods)
                } else {
                    continue;
                };
                let (key, mods) = if quiet { (String::new(), 0) } else { (key, mods) };
                let key = NSString::from_str(&key);
                let _: () = msg_send![&*it, setKeyEquivalent: &*key];
                let _: () = msg_send![&*it, setKeyEquivalentModifierMask: mods];
            }
        }
    }
}

/// Is one of the Mac's own dialogs open? The editor waits for it.
pub fn dialog() -> Option<Retained<AnyObject>> {
    // SAFETY: on the main thread; a documented query.
    unsafe {
        let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
        msg_send![&*app, modalWindow]
    }
}

define_class!(
    // SAFETY: a plain NSObject without fields of its own.
    #[unsafe(super(NSObject))]
    #[name = "CamTuxMenu"]
    struct Menu;

    impl Menu {
        #[unsafe(method(chosen:))]
        fn chosen(&self, item: &AnyObject) {
            // SAFETY: the sender is one of the entries made below.
            let tag: isize = unsafe { msg_send![item, tag] };
            if let Some(e) = OWN.get(tag as usize / 100).and_then(|m| m.get(tag as usize % 100)) {
                choose(e.3);
            }
        }

        #[unsafe(method(validateMenuItem:))]
        fn validate(&self, _item: &AnyObject) -> Bool {
            Bool::new(dialog().is_none())
        }
    }
);

unsafe extern "C-unwind" fn edit(_this: *mut AnyObject, cmd: Sel, _sender: *mut AnyObject) {
    if let Some(id) = edits(cmd.name().to_bytes()) {
        choose(Chosen::Edit(id));
    }
}

unsafe extern "C-unwind" fn may_edit(_this: *mut AnyObject, _cmd: Sel, _item: *mut AnyObject) -> Bool {
    Bool::new(dialog().is_none())
}

/// What the Edit menu asks for when no dialog answers: it ends up at the
/// application's delegate.
///
/// # Safety
/// `class` is the class of that delegate, on the main thread.
pub unsafe fn teach(class: *mut AnyClass) {
    // SAFETY: methods the class doesn't have, with the types they have in
    // Apple's documentation.
    unsafe {
        let imp: Imp = std::mem::transmute::<unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject), Imp>(edit);
        for s in [sel!(undo:), sel!(redo:), sel!(cut:), sel!(copy:), sel!(paste:), sel!(selectAll:)] {
            objc2::ffi::class_addMethod(class, s, imp, c"v@:@".as_ptr());
        }
        let imp: Imp = std::mem::transmute::<unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> Bool, Imp>(may_edit);
        objc2::ffi::class_addMethod(class, sel!(validateMenuItem:), imp, c"B@:@".as_ptr());
    }
}

fn menu(title: &str) -> Retained<AnyObject> {
    let t = NSString::from_str(title);
    // SAFETY: documented calls.
    unsafe {
        let m: Allocated<AnyObject> = msg_send![class!(NSMenu), alloc];
        msg_send![m, initWithTitle: &*t]
    }
}

fn add(m: &AnyObject, label: &str, action: Option<Sel>, key: &str, mods: u64) -> Retained<AnyObject> {
    let (label, key) = (NSString::from_str(label), NSString::from_str(key));
    // SAFETY: as above.
    unsafe {
        let i: Retained<AnyObject> = msg_send![m, addItemWithTitle: &*label, action: action, keyEquivalent: &*key];
        let _: () = msg_send![&*i, setKeyEquivalentModifierMask: mods];
        i
    }
}

fn line(m: &AnyObject) {
    // SAFETY: as above.
    unsafe {
        let i: Retained<AnyObject> = msg_send![class!(NSMenuItem), separatorItem];
        let _: () = msg_send![m, addItem: &*i];
    }
}

/// Put the menus next to the one that is there (About, Hide, Quit).
pub fn build() {
    // SAFETY: on the main thread, once the application has started.
    unsafe {
        let app: Retained<AnyObject> = msg_send![class!(NSApplication), sharedApplication];
        let bar: Option<Retained<AnyObject>> = msg_send![&*app, mainMenu];
        let Some(bar) = bar else { return };
        let target: Retained<Menu> = msg_send![<Menu as objc2::ClassType>::class(), new];
        let own = |m: &AnyObject, n: usize| {
            for (i, e) in OWN[n].iter().enumerate() {
                let label = e.0;
                if label.is_empty() {
                    line(m);
                    continue;
                }
                let (key, mods) = key_of(e);
                let it = add(m, label, Some(sel!(chosen:)), &key, mods);
                let _: () = msg_send![&*it, setTarget: &*target];
                let _: () = msg_send![&*it, setTag: (n * 100 + i) as isize];
            }
        };
        // "About CamTux" in the menu that is there opens CamTux's own window
        let first: Option<Retained<AnyObject>> = msg_send![&*bar, itemAtIndex: 0isize];
        if let Some(sub) = first.and_then(|f| -> Option<Retained<AnyObject>> { msg_send![&*f, submenu] }) {
            let n: isize = msg_send![&*sub, indexOfItemWithTarget: std::ptr::null::<AnyObject>(), andAction: sel!(orderFrontStandardAboutPanel:)];
            if n >= 0 {
                let i: Retained<AnyObject> = msg_send![&*sub, itemAtIndex: n];
                let _: () = msg_send![&*i, setTarget: &*target];
                let _: () = msg_send![&*i, setAction: sel!(chosen:)];
                let _: () = msg_send![&*i, setTag: (2 * 100 + HELP.len() - 1) as isize];
            }
            // "Settings…" right below it, as every Mac program has it
            let it: Retained<AnyObject> = msg_send![class!(NSMenuItem), new];
            let (title, key) = (NSString::from_str(APP[0].0), NSString::from_str(APP[0].1));
            let _: () = msg_send![&*it, setTitle: &*title];
            let _: () = msg_send![&*it, setAction: sel!(chosen:)];
            let _: () = msg_send![&*it, setTarget: &*target];
            let _: () = msg_send![&*it, setTag: 300isize];
            let _: () = msg_send![&*it, setKeyEquivalent: &*key];
            let _: () = msg_send![&*sub, insertItem: &*it, atIndex: (n + 1).max(0)];
        }
        let put = |m: &AnyObject| {
            let i: Retained<AnyObject> = msg_send![class!(NSMenuItem), new];
            let _: () = msg_send![&*i, setSubmenu: m];
            let _: () = msg_send![&*bar, addItem: &*i];
        };
        let file = menu("File");
        own(&file, 0);
        line(&file);
        add(&file, "Close", Some(sel!(performClose:)), "w", COMMAND);
        put(&file);
        let e = menu("Edit");
        add(&e, "Undo", Some(sel!(undo:)), "z", COMMAND);
        add(&e, "Redo", Some(sel!(redo:)), "z", COMMAND | SHIFT);
        line(&e);
        add(&e, "Cut", Some(sel!(cut:)), "x", COMMAND);
        add(&e, "Copy", Some(sel!(copy:)), "c", COMMAND);
        add(&e, "Paste", Some(sel!(paste:)), "v", COMMAND);
        add(&e, "Select All", Some(sel!(selectAll:)), "a", COMMAND);
        put(&e);
        let r = menu("Record");
        own(&r, 1);
        put(&r);
        let w = menu("Window");
        add(&w, "Minimize", Some(sel!(performMiniaturize:)), "m", COMMAND);
        add(&w, "Zoom", Some(sel!(performZoom:)), "", 0);
        add(&w, "Enter Full Screen", Some(sel!(toggleFullScreen:)), "f", COMMAND | CONTROL);
        put(&w);
        let _: () = msg_send![&*app, setWindowsMenu: &*w];
        let h = menu("Help");
        own(&h, 2);
        put(&h);
        let _: () = msg_send![&*app, setHelpMenu: &*h];
        // (the entries only point at it)
        std::mem::forget(target);
        // (people's own keys, in the Edit menu too)
        show_keys();
    }
}

fn clipboard() -> Option<String> {
    let kind = NSString::from_str("public.utf8-plain-text");
    // SAFETY: documented calls.
    unsafe {
        let p: Retained<AnyObject> = msg_send![class!(NSPasteboard), generalPasteboard];
        let s: Option<Retained<NSString>> = msg_send![&*p, stringForType: &*kind];
        s.map(|s| s.to_string()).filter(|s| !s.is_empty())
    }
}

/// What was chosen: as the key presses egui and the editor know, and the names
/// of the rest. (The Edit menu is about a text that is being typed or a
/// selected one, or about the project. That depends on what is open; only with
/// keys of people's own it has to be the name.)
pub fn events(reading: bool) -> (Vec<Event>, Vec<&'static str>) {
    let v = CHOSEN.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default();
    let (mut out, mut names) = (vec![], vec![]);
    for c in v {
        match c {
            Chosen::Do(n) => names.push(n),
            Chosen::Edit(n) if !reading && crate::keymap::is_own(n) => names.push(n),
            Chosen::Edit("cut") => out.push(Event::Cut),
            Chosen::Edit("copy") => out.push(Event::Copy),
            Chosen::Edit("paste") => out.extend(clipboard().map(Event::Paste)),
            Chosen::Edit(n) => {
                let modifiers = Modifiers { shift: n == "redo", mac_cmd: true, command: true, ..Default::default() };
                for pressed in [true, false] {
                    out.push(Event::Key { key: if n == "all" { Key::A } else { Key::Z }, physical_key: None, pressed, repeat: false, modifiers });
                }
            }
        }
    }
    (out, names)
}
