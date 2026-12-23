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
    Press(Key, bool),
    Cut,
    Copy,
    Paste,
    /// Something without a key: its name.
    Do(&'static str),
}

static CHOSEN: Mutex<Vec<Chosen>> = Mutex::new(vec![]);

fn choose(c: Chosen) {
    if let Ok(mut v) = CHOSEN.lock() {
        v.push(c);
    }
    crate::mac::wake();
}

const SHIFT: u64 = 1 << 17;
const CONTROL: u64 = 1 << 18;
const COMMAND: u64 = 1 << 20;

/// The editor's own entries: label, key, with Shift, what it does.
type Entry = (&'static str, &'static str, bool, Chosen);
const LINE: Entry = ("", "", false, Chosen::Do(""));

const FILE: &[Entry] = &[
    ("New Project", "n", false, Chosen::Press(Key::N, false)),
    ("Open Project…", "o", false, Chosen::Press(Key::O, false)),
    LINE,
    ("Save", "s", false, Chosen::Press(Key::S, false)),
    ("Save As…", "s", true, Chosen::Press(Key::S, true)),
    ("Save a Copy with All Media…", "", false, Chosen::Do("pack")),
    LINE,
    ("Import Media…", "i", false, Chosen::Press(Key::I, false)),
    ("Export…", "e", false, Chosen::Press(Key::E, false)),
];
const RECORD: &[Entry] = &[("New Recording…", "r", false, Chosen::Press(Key::R, false)), ("Start or Stop Recording", "2", true, Chosen::Do("toggle"))];
const HELP: &[Entry] = &[("Keyboard Shortcuts", "", false, Chosen::Do("shortcuts")), ("User Guide", "", false, Chosen::Do("guide")), ("Enable or Disable Tutorial", "", false, Chosen::Do("tutorial")), ("Report a Problem or Idea…", "", false, Chosen::Do("report")), ("Save Log for a Report…", "", false, Chosen::Do("log")), LINE, ("What’s New", "", false, Chosen::Do("changelog")), ("Check for Updates…", "", false, Chosen::Do("update")), LINE, ("About CamTux", "", false, Chosen::Do("about"))];
const OWN: [&[Entry]; 3] = [FILE, RECORD, HELP];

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
    choose(match cmd.name().to_bytes() {
        b"undo:" => Chosen::Press(Key::Z, false),
        b"redo:" => Chosen::Press(Key::Z, true),
        b"cut:" => Chosen::Cut,
        b"copy:" => Chosen::Copy,
        b"paste:" => Chosen::Paste,
        _ => Chosen::Press(Key::A, false),
    });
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
            for (i, (label, key, shift, _)) in OWN[n].iter().enumerate() {
                if label.is_empty() {
                    line(m);
                    continue;
                }
                let it = add(m, label, Some(sel!(chosen:)), key, COMMAND | if *shift { SHIFT } else { 0 });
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

/// What was chosen, as the events the editor knows, and the names of the
/// rest.
pub fn events() -> (Vec<Event>, Vec<&'static str>) {
    let v = CHOSEN.lock().map(|mut v| std::mem::take(&mut *v)).unwrap_or_default();
    let (mut out, mut names) = (vec![], vec![]);
    for c in v {
        match c {
            Chosen::Press(key, shift) => {
                let modifiers = Modifiers { shift, mac_cmd: true, command: true, ..Default::default() };
                for pressed in [true, false] {
                    out.push(Event::Key { key, physical_key: None, pressed, repeat: false, modifiers });
                }
            }
            Chosen::Cut => out.push(Event::Cut),
            Chosen::Copy => out.push(Event::Copy),
            Chosen::Paste => out.extend(clipboard().map(Event::Paste)),
            Chosen::Do(n) => names.push(n),
        }
    }
    (out, names)
}
