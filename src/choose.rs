//! Choosing files. The desktop's own file window does it; a Linux desktop may
//! have none (no portal, no zenity). CamTux has one of its own for that, so
//! that a button never does nothing.

use crate::app::Parent;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Debug)]
enum What {
    File,
    Files,
    Folder,
    Save,
}

/// A file window, before it is opened.
pub struct Dialog {
    title: String,
    filters: Vec<(String, Vec<String>)>,
    dir: Option<PathBuf>,
    name: Option<String>,
    parent: Option<Parent>,
}

impl Dialog {
    pub fn new(title: impl Into<String>, parent: Option<Parent>) -> Self {
        Self { title: title.into(), filters: vec![], dir: None, name: None, parent }
    }
    pub fn add_filter(mut self, name: &str, exts: &[impl ToString]) -> Self {
        self.filters.push((name.into(), exts.iter().map(|e| e.to_string()).collect()));
        self
    }
    pub fn set_file_name(mut self, n: impl Into<String>) -> Self {
        self.name = Some(n.into());
        self
    }
    pub fn set_directory(mut self, d: impl Into<PathBuf>) -> Self {
        self.dir = Some(d.into());
        self
    }
    pub fn pick_file(self) -> Option<PathBuf> {
        self.run(What::File)?.into_iter().next()
    }
    pub fn pick_files(self) -> Option<Vec<PathBuf>> {
        self.run(What::Files)
    }
    pub fn pick_folder(self) -> Option<PathBuf> {
        self.run(What::Folder)?.into_iter().next()
    }
    pub fn save_file(self) -> Option<PathBuf> {
        self.run(What::Save)?.into_iter().next()
    }

    fn run(self, what: What) -> Option<Vec<PathBuf>> {
        crate::log::DIALOG.store(true, std::sync::atomic::Ordering::Relaxed);
        #[cfg(target_os = "linux")]
        return linux::run(&self, what);
        #[cfg(not(target_os = "linux"))]
        self.desktop(what)
    }

    /// The desktop's own.
    fn desktop(&self, what: What) -> Option<Vec<PathBuf>> {
        let mut d = rfd::FileDialog::new().set_title(&self.title);
        if let Some(w) = &self.parent {
            d = d.set_parent(w);
        }
        for (n, e) in &self.filters {
            d = d.add_filter(n, e);
        }
        // (some of Linux's desktops show no name when they don't know the
        // folder; the others remember the last one themselves)
        let some = || {
            let film = self.name.as_ref().is_some_and(|n| [".mp4", ".webm", ".gif"].iter().any(|e| n.ends_with(e)));
            let ask = cfg!(target_os = "linux") && what == What::Save && self.name.is_some();
            [if film { dirs::video_dir() } else { dirs::document_dir() }, dirs::home_dir()].into_iter().flatten().find(|d| ask && d.is_dir())
        };
        if let Some(p) = self.dir.clone().or_else(some) {
            d = d.set_directory(p);
        }
        if let Some(n) = &self.name {
            d = d.set_file_name(n);
        }
        match what {
            What::File => d.pick_file().map(|p| vec![p]),
            What::Files => d.pick_files(),
            What::Folder => d.pick_folder().map(|p| vec![p]),
            What::Save => d.save_file().map(|p| vec![p]),
        }
        .filter(|v| !v.is_empty())
    }
}

/// A question with Yes and No, in a window of its own.
pub fn ask(text: &str, parent: Option<&Parent>) -> bool {
    crate::log::DIALOG.store(true, std::sync::atomic::Ordering::Relaxed);
    #[cfg(target_os = "linux")]
    if !crate::proc::on_path("zenity") {
        return linux::ask(text);
    }
    let q = rfd::MessageDialog::new().set_title("CamTux").set_description(text).set_level(rfd::MessageLevel::Warning).set_buttons(rfd::MessageButtons::YesNo);
    let q = match parent {
        Some(w) => q.set_parent(w),
        None => q,
    };
    q.show() == rfd::MessageDialogResult::Yes
}

/// Why no file window could be opened, to tell about (once).
pub fn failed() -> Option<String> {
    #[cfg(target_os = "linux")]
    return linux::FAILED.lock().ok()?.take();
    #[cfg(not(target_os = "linux"))]
    None
}

#[cfg(target_os = "linux")]
pub use linux::{begin, window_main};

#[cfg(target_os = "linux")]
mod linux {
    use super::{Dialog, What};
    use crate::theme::{ACCENT, BG0, BG1, BG2, LINE, MUTED, TEXT};
    use eframe::egui::{self, Align, Color32, Key, Layout, RichText, Sense, vec2};
    use serde::{Deserialize, Serialize};
    use std::collections::BTreeSet;
    use std::ffi::OsString;
    use std::io::Write;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, SystemTime};

    pub static FAILED: Mutex<Option<String>> = Mutex::new(None);
    /// The desktop's file window works (as far as is known).
    static PORTAL: AtomicBool = AtomicBool::new(false);
    /// rfd only writes to the log that it could open nothing.
    static RFD_ERROR: AtomicBool = AtomicBool::new(false);
    /// Where the last file came from.
    static LAST: Mutex<Option<PathBuf>> = Mutex::new(None);

    const INSTALL: &str = "Your desktop has no file window of its own for programs to use. To get one, install xdg-desktop-portal with the backend for your desktop (for example xdg-desktop-portal-kde or xdg-desktop-portal-gtk), or zenity.";

    struct Listen;
    impl ::log::Log for Listen {
        fn enabled(&self, m: &::log::Metadata) -> bool {
            m.level() == ::log::Level::Error && m.target().starts_with("rfd")
        }
        fn log(&self, r: &::log::Record) {
            if self.enabled(r.metadata()) {
                RFD_ERROR.store(true, Ordering::Relaxed);
                crate::log::note(format!("file window: {}", r.args()));
            }
        }
        fn flush(&self) {}
    }

    /// Look already, while CamTux starts, whether the desktop has one.
    pub fn begin() {
        if ::log::set_logger(&Listen).is_ok() {
            ::log::set_max_level(::log::LevelFilter::Error);
        }
        std::thread::spawn(|| portal(Duration::from_secs(20)));
    }

    /// Does the desktop have a file window for programs? (It may have been
    /// installed since the last time.)
    fn portal(wait: Duration) -> bool {
        if PORTAL.load(Ordering::Relaxed) {
            return true;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let there = pollster::block_on(async {
                let c = ashpd::zbus::Connection::session().await.ok()?;
                let at = Some("org.freedesktop.portal.Desktop");
                c.call_method(at, "/org/freedesktop/portal/desktop", Some("org.freedesktop.DBus.Properties"), "Get", &("org.freedesktop.portal.FileChooser", "version")).await.ok()
            })
            .is_some();
            PORTAL.fetch_or(there, Ordering::Relaxed);
            let _ = tx.send(there);
        });
        rx.recv_timeout(wait).unwrap_or(false)
    }

    pub fn run(d: &Dialog, what: What) -> Option<Vec<PathBuf>> {
        let got = pick(d, what);
        if let Some(p) = got.as_ref().and_then(|v| v.first())
            && let Ok(mut l) = LAST.lock()
        {
            *l = if what == What::Folder { Some(p.clone()) } else { p.parent().map(Path::to_path_buf) };
        }
        got
    }

    fn pick(d: &Dialog, what: What) -> Option<Vec<PathBuf>> {
        if portal(Duration::from_secs(4)) {
            RFD_ERROR.store(false, Ordering::Relaxed);
            let got = d.desktop(what);
            if got.is_some() || !RFD_ERROR.load(Ordering::Relaxed) {
                return got;
            }
            PORTAL.store(false, Ordering::Relaxed);
        }
        if crate::proc::on_path("zenity")
            && let Some(got) = zenity(d, what)
        {
            return got;
        }
        match own(&Ask::new(d, what)) {
            Ok(v) => v,
            Err(e) => {
                if let Ok(mut f) = FAILED.lock() {
                    *f = Some(format!("No file window could be opened ({e}).\n\n{INSTALL}\n\nUntil then you can drag files onto the CamTux window."));
                }
                None
            }
        }
    }

    pub fn ask(text: &str) -> bool {
        own(&Ask { kind: 4, title: "CamTux".into(), text: text.into(), ..Default::default() }).is_ok_and(|v| v.is_some())
    }

    /// zenity's. None: it didn't work.
    fn zenity(d: &Dialog, what: What) -> Option<Option<Vec<PathBuf>>> {
        let o = zenity_command(d, what).output().ok()?;
        match o.status.code()? {
            0 => {
                let v: Vec<PathBuf> = o.stdout.split(|b| *b == b'\n').filter(|l| !l.is_empty()).map(|l| PathBuf::from(OsString::from_vec(l.to_vec()))).collect();
                Some(Some(v).filter(|v| !v.is_empty()))
            }
            1 if !String::from_utf8_lossy(&o.stderr).contains("open display") => Some(None),
            _ => None,
        }
    }

    pub fn zenity_command(d: &Dialog, what: What) -> std::process::Command {
        let mut c = crate::proc::command("zenity");
        // (without a language that has them, it refuses letters like —)
        let lang = ["LC_ALL", "LC_CTYPE", "LANG"].iter().filter_map(std::env::var_os).find(|v| !v.is_empty()).unwrap_or_default();
        if !lang.to_string_lossy().to_lowercase().replace('-', "").contains("utf8") {
            c.env("LC_ALL", "C.UTF-8");
        }
        c.args(["--file-selection", "--title"]).arg(titled(&d.title));
        match what {
            What::File => {}
            What::Files => {
                c.args(["--multiple", "--separator=\n"]);
            }
            What::Folder => {
                c.arg("--directory");
            }
            What::Save => {
                c.args(["--save", "--confirm-overwrite"]);
            }
        }
        for (n, e) in d.filters.iter().filter(|_| what != What::Folder) {
            // (it tells capitals apart)
            let all: Vec<String> = e.iter().flat_map(|e| if e == "*" { vec!["*".to_string()] } else { vec![format!("*.{e}"), format!("*.{}", e.to_uppercase())] }).collect();
            c.arg("--file-filter").arg(format!("{n} | {}", all.join(" ")));
        }
        // (a folder itself would be selected, not opened: something in it that
        // isn't there does open it)
        let mut a = OsString::from("--filename=");
        a.push(start_dir(d).join(d.name.as_deref().unwrap_or("*")));
        c.arg(a);
        c
    }

    fn titled(t: &str) -> String {
        format!("{t} — CamTux")
    }

    fn start_dir(d: &Dialog) -> PathBuf {
        let last = LAST.lock().ok().and_then(|l| l.clone());
        d.dir.clone().or(last).filter(|d| d.is_dir()).or_else(dirs::video_dir).filter(|d| d.is_dir()).or_else(dirs::home_dir).unwrap_or_else(|| "/".into())
    }

    // ------------------------------------------------------- CamTux's own

    /// What the window is for. It is a CamTux of its own (`--choose`): this
    /// one waits for the answer, as it does for the desktop's.
    #[derive(Serialize, Deserialize, Default, Clone)]
    pub struct Ask {
        /// 0 a file, 1 files, 2 a folder, 3 a name to save as, 4 a question.
        kind: u8,
        title: String,
        text: String,
        filters: Vec<(String, Vec<String>)>,
        dir: PathBuf,
        name: String,
    }

    impl Ask {
        fn new(d: &Dialog, what: What) -> Self {
            Self { kind: what as u8, title: titled(&d.title), text: INSTALL.into(), filters: if what == What::Folder { vec![] } else { d.filters.clone() }, dir: start_dir(d), name: d.name.clone().unwrap_or_default() }
        }
    }

    fn own(a: &Ask) -> Result<Option<Vec<PathBuf>>, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        // (an update may have put another file in its place)
        let exe = if exe.is_file() { exe } else { "/proc/self/exe".into() };
        let o = crate::proc::command(exe).arg("--choose").arg(serde_json::to_string(a).map_err(|e| e.to_string())?).output().map_err(|e| e.to_string())?;
        match o.status.code() {
            Some(0) => Ok(Some(o.stdout.split(|b| *b == 0).filter(|l| !l.is_empty()).map(|l| PathBuf::from(OsString::from_vec(l.to_vec()))).collect())),
            Some(1) => Ok(None),
            _ => Err(String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("it stopped").to_string()),
        }
    }

    /// `camtux --choose …`: show the window, write what was chosen.
    pub fn window_main(what: &str) -> i32 {
        let Ok(ask) = serde_json::from_str::<Ask>(what) else { return 2 };
        let size = if ask.kind == 4 { [460.0, 160.0] } else { [860.0, 580.0] };
        let options = eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default().with_title(&ask.title).with_app_id("camtux").with_inner_size(size).with_min_inner_size([420.0, 150.0]).with_always_on_top(),
            centered: true,
            ..Default::default()
        };
        let answer = std::sync::Arc::new(Mutex::new(None));
        let to = answer.clone();
        let r = eframe::run_native(
            &ask.title.clone(),
            options,
            Box::new(move |cc| {
                crate::theme::apply(&cc.egui_ctx);
                Ok(Box::new(Window { p: Picker::new(ask), to }))
            }),
        );
        if let Err(e) = r {
            eprintln!("{e}");
            return 3;
        }
        let got: Option<Vec<PathBuf>> = answer.lock().ok().and_then(|mut a| a.take());
        let Some(v) = got else { return 1 };
        let mut out = std::io::stdout().lock();
        for p in v {
            let _ = out.write_all(p.as_os_str().as_bytes()).and_then(|()| out.write_all(&[0]));
        }
        let _ = out.flush();
        0
    }

    struct Window {
        p: Picker,
        to: std::sync::Arc<Mutex<Option<Vec<PathBuf>>>>,
    }

    impl eframe::App for Window {
        fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
            self.p.show(ui);
            if let Some(a) = self.p.done.take() {
                if let Ok(mut t) = self.to.lock() {
                    *t = a;
                }
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    struct Entry {
        name: String,
        path: PathBuf,
        dir: bool,
        size: u64,
        when: Option<SystemTime>,
    }

    struct Picker {
        ask: Ask,
        dir: PathBuf,
        /// The folder as typed.
        typed: String,
        list: Result<Vec<Entry>, String>,
        chosen: BTreeSet<PathBuf>,
        /// (Shift+click chooses from here)
        anchor: Option<usize>,
        filter: usize,
        hidden: bool,
        newest: bool,
        back: Vec<PathBuf>,
        replace: Option<PathBuf>,
        new_folder: Option<String>,
        problem: String,
        places: Vec<(&'static str, PathBuf)>,
        first: bool,
        /// Some(None): cancelled.
        done: Option<Option<Vec<PathBuf>>>,
    }

    impl Picker {
        fn new(ask: Ask) -> Self {
            let mut places: Vec<(&'static str, PathBuf)> = vec![];
            for (n, p) in [("🏠  Home", dirs::home_dir()), ("🖥  Desktop", dirs::desktop_dir()), ("🎞  Videos", dirs::video_dir()), ("♫  Music", dirs::audio_dir()), ("🖼  Pictures", dirs::picture_dir()), ("📄  Documents", dirs::document_dir()), ("⬇  Downloads", dirs::download_dir()), ("🖴  Computer", Some("/".into()))] {
                if let Some(p) = p.filter(|p| p.is_dir())
                    && !places.iter().any(|x| x.1 == p)
                {
                    places.push((n, p));
                }
            }
            let mut p = Self { dir: ask.dir.clone(), typed: String::new(), list: Ok(vec![]), chosen: Default::default(), anchor: None, filter: 0, hidden: false, newest: false, back: vec![], replace: None, new_folder: None, problem: String::new(), places, first: true, done: None, ask };
            p.read();
            p
        }

        fn fits(&self, name: &str) -> bool {
            let Some((_, exts)) = self.ask.filters.get(self.filter) else { return true };
            let ext = name.rsplit_once('.').map(|e| e.1).unwrap_or_default();
            exts.iter().any(|e| e == "*" || e.eq_ignore_ascii_case(ext))
        }

        fn read(&mut self) {
            self.typed = self.dir.display().to_string();
            (self.anchor, self.problem) = (None, String::new());
            self.chosen.clear();
            self.list = std::fs::read_dir(&self.dir).map_err(|e| e.to_string()).map(|d| {
                let mut v: Vec<Entry> = d
                    .flatten()
                    .filter_map(|e| {
                        let name = e.file_name().to_string_lossy().to_string();
                        if name.starts_with('.') && !self.hidden {
                            return None;
                        }
                        let path = e.path();
                        // (through a link: what it leads to)
                        let m = std::fs::metadata(&path).ok()?;
                        let dir = m.is_dir();
                        (dir || (self.ask.kind != 2 && self.fits(&name))).then(|| Entry { name, path, dir, size: m.len(), when: m.modified().ok() })
                    })
                    .collect();
                if self.newest {
                    v.sort_by(|a, b| b.dir.cmp(&a.dir).then(b.when.cmp(&a.when)));
                } else {
                    v.sort_by_cached_key(|e| (!e.dir, e.name.to_lowercase()));
                }
                v
            });
        }

        fn go(&mut self, to: PathBuf) {
            if to != self.dir {
                self.back.push(std::mem::replace(&mut self.dir, to));
            }
            self.read();
        }

        /// What was typed at the top: a folder to go to, or a file.
        fn go_typed(&mut self) {
            let t = self.typed.trim();
            let p = match (t.strip_prefix('~'), dirs::home_dir()) {
                (Some(r), Some(h)) => h.join(r.trim_start_matches('/')),
                _ => self.dir.join(t),
            };
            if p.is_dir() {
                self.go(p);
            } else if p.is_file() && self.ask.kind < 2 {
                self.done = Some(Some(vec![p]));
            } else {
                self.problem = format!("There is no {}", p.display());
            }
        }

        fn accept(&mut self) {
            match self.ask.kind {
                2 => {
                    let v: Vec<PathBuf> = self.chosen.iter().take(1).cloned().collect();
                    self.done = Some(Some(if v.is_empty() { vec![self.dir.clone()] } else { v }));
                }
                3 => {
                    let n = self.ask.name.trim().to_string();
                    if n.is_empty() {
                        self.problem = "Give it a name first".into();
                        return;
                    }
                    let p = self.dir.join(&n);
                    if p.is_dir() {
                        self.go(p);
                    } else if !p.parent().is_some_and(Path::is_dir) {
                        self.problem = "That folder doesn't exist".into();
                    } else if p.exists() {
                        self.replace = Some(p);
                    } else {
                        self.done = Some(Some(vec![p]));
                    }
                }
                _ => {
                    let only = self.chosen.iter().next().cloned().filter(|_| self.chosen.len() == 1);
                    if let Some(d) = only.filter(|p| p.is_dir()) {
                        self.go(d);
                        return;
                    }
                    let v: Vec<PathBuf> = self.chosen.iter().filter(|p| !p.is_dir()).cloned().collect();
                    if v.is_empty() {
                        self.problem = "Choose a file first".into();
                    } else {
                        self.done = Some(Some(v));
                    }
                }
            }
        }

        fn click(&mut self, i: usize, ctrl: bool, shift: bool) {
            let Ok(list) = &self.list else { return };
            let Some(e) = list.get(i) else { return };
            self.problem.clear();
            if self.ask.kind == 3 && !e.dir {
                self.ask.name = e.name.clone();
            }
            let many = self.ask.kind == 1;
            if many && shift && let Some(a) = self.anchor {
                self.chosen = list[a.min(i)..=a.max(i)].iter().filter(|e| !e.dir).map(|e| e.path.clone()).collect();
                return;
            }
            if many && ctrl {
                if !self.chosen.remove(&e.path) {
                    self.chosen.insert(e.path.clone());
                }
            } else {
                self.chosen = [e.path.clone()].into();
            }
            self.anchor = Some(i);
        }

        fn question(&mut self, ui: &mut egui::Ui, text: &str) -> Option<bool> {
            let mut a = None;
            ui.add_space(6.0);
            ui.label(text);
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                if ui.add(crate::theme::primary("Yes")).clicked() {
                    a = Some(true);
                }
                if ui.button("No").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    a = Some(false);
                }
            });
            a
        }

        fn show(&mut self, ui: &mut egui::Ui) {
            egui::Frame::new().fill(BG1).inner_margin(egui::Margin::same(14)).show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                if self.ask.kind == 4 {
                    let t = self.ask.text.clone();
                    if let Some(yes) = self.question(ui, &t) {
                        self.done = Some(yes.then(Vec::new));
                    }
                } else if let Some(p) = self.replace.clone() {
                    let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    match self.question(ui, &format!("{n} already exists here.\n\nReplace it?")) {
                        Some(true) => self.done = Some(Some(vec![p])),
                        Some(false) => self.replace = None,
                        None => {}
                    }
                } else {
                    self.files(ui);
                }
            });
        }

        fn files(&mut self, ui: &mut egui::Ui) {
            ui.horizontal(|ui| {
                if ui.add_enabled(!self.back.is_empty(), egui::Button::new("⬅")).on_hover_text("Back").clicked()
                    && let Some(d) = self.back.pop()
                {
                    self.dir = d;
                    self.read();
                }
                if ui.add_enabled(self.dir.parent().is_some(), egui::Button::new("⬆")).on_hover_text("The folder this one is in").clicked()
                    && let Some(d) = self.dir.parent().map(Path::to_path_buf)
                {
                    self.go(d);
                }
                let more = if self.ask.kind >= 2 { 110.0 } else { 0.0 };
                let r = ui.add(egui::TextEdit::singleline(&mut self.typed).desired_width(ui.available_width() - 48.0 - more));
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if ui.button("Go").clicked() || enter {
                    self.go_typed();
                }
                if self.ask.kind >= 2 && ui.button("New folder…").clicked() {
                    self.new_folder = Some(String::new());
                }
            });
            if let Some(mut n) = self.new_folder.take() {
                ui.horizontal(|ui| {
                    ui.label("Name of the new folder");
                    let r = ui.add(egui::TextEdit::singleline(&mut n).desired_width(220.0));
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    if n.is_empty() && !r.has_focus() {
                        r.request_focus();
                    }
                    let make = ui.button("Make it").clicked() || enter;
                    let stop = ui.button("Cancel").clicked();
                    if make && !n.trim().is_empty() {
                        let p = self.dir.join(n.trim());
                        match std::fs::create_dir(&p) {
                            Ok(()) => self.go(p),
                            Err(e) => self.problem = format!("The folder could not be made: {e}"),
                        }
                    } else if !stop {
                        self.new_folder = Some(n);
                    }
                });
            }
            ui.add_space(4.0);
            let foot = if self.ask.kind == 3 { 122.0 } else { 88.0 };
            let h = (ui.available_height() - foot).max(120.0);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(140.0);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let mut to = None;
                    for (n, p) in &self.places {
                        let on = *p == self.dir;
                        if ui.add(egui::Button::new(RichText::new(*n).color(if on { ACCENT } else { TEXT })).fill(Color32::TRANSPARENT).stroke(egui::Stroke::NONE)).clicked() {
                            to = Some(p.clone());
                        }
                    }
                    if let Some(p) = to {
                        self.go(p);
                    }
                });
                egui::Frame::new().fill(BG0).stroke(egui::Stroke::new(1.0, LINE)).corner_radius(8).inner_margin(6).show(ui, |ui| {
                    ui.set_min_size(vec2(ui.available_width(), h));
                    ui.vertical(|ui| self.rows(ui, h));
                });
            });
            ui.add_space(4.0);
            if self.ask.kind == 3 {
                ui.horizontal(|ui| {
                    ui.label("Name");
                    let r = ui.add(egui::TextEdit::singleline(&mut self.ask.name).desired_width(ui.available_width()));
                    if std::mem::take(&mut self.first) {
                        r.request_focus();
                    }
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        self.accept();
                    }
                });
            }
            ui.horizontal(|ui| {
                if self.ask.filters.len() > 1 {
                    let was = self.filter;
                    egui::ComboBox::from_id_salt("filter").selected_text(&self.ask.filters[self.filter].0).show_ui(ui, |ui| {
                        for (i, f) in self.ask.filters.iter().enumerate() {
                            ui.selectable_value(&mut self.filter, i, &f.0);
                        }
                    });
                    if was != self.filter {
                        self.read();
                    }
                }
                if ui.checkbox(&mut self.newest, "Newest first").changed() | ui.checkbox(&mut self.hidden, "Hidden files").changed() {
                    self.read();
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let what = ["Open", "Open", "Choose this folder", "Save"][self.ask.kind.min(3) as usize];
                    if ui.add(crate::theme::primary(what)).clicked() {
                        self.accept();
                    }
                    if ui.button("Cancel").clicked() {
                        self.done = Some(None);
                    }
                    ui.label(RichText::new(match self.chosen.len() {
                        n if n > 1 => format!("{n} chosen"),
                        _ => String::new(),
                    }).color(MUTED));
                });
            });
            if self.problem.is_empty() {
                ui.label(RichText::new(&self.ask.text).size(11.0).color(MUTED));
            } else {
                ui.label(RichText::new(&self.problem).color(Color32::from_rgb(255, 170, 120)));
            }
            // the keyboard (not while something is typed)
            if !ui.ctx().egui_wants_keyboard_input() {
                if ui.input(|i| i.key_pressed(Key::Escape)) {
                    self.done = Some(None);
                }
                if ui.input(|i| i.key_pressed(Key::Enter)) && self.done.is_none() && !(self.ask.kind != 2 && self.chosen.is_empty()) {
                    self.accept();
                }
                if ui.input(|i| i.key_pressed(Key::Backspace))
                    && let Some(d) = self.dir.parent().map(Path::to_path_buf)
                {
                    self.go(d);
                }
                if self.ask.kind == 1 && ui.input(|i| i.modifiers.command && i.key_pressed(Key::A))
                    && let Ok(l) = &self.list
                {
                    self.chosen = l.iter().filter(|e| !e.dir).map(|e| e.path.clone()).collect();
                }
            }
        }

        fn rows(&mut self, ui: &mut egui::Ui, h: f32) {
            let list = match &self.list {
                Err(e) => {
                    ui.label(RichText::new(format!("This folder can't be shown: {e}")).color(MUTED));
                    return;
                }
                Ok(l) if l.is_empty() => {
                    ui.label(RichText::new(if self.ask.kind == 2 { "No folders in here" } else { "Nothing in here that can be opened" }).color(MUTED));
                    return;
                }
                Ok(l) => l,
            };
            let (mut click, mut open) = (None, None);
            egui::ScrollArea::vertical().id_salt(&self.dir).max_height(h).min_scrolled_height(h).auto_shrink(false).show_rows(ui, 24.0, list.len(), |ui, range| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for i in range {
                    let e = &list[i];
                    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::click());
                    let on = self.chosen.contains(&e.path);
                    let p = ui.painter();
                    if on || resp.hovered() {
                        p.rect_filled(r, 5.0, if on { crate::theme::ACCENT_DIM } else { BG2 });
                    }
                    let small = egui::FontId::proportional(11.5);
                    let mut x = r.right() - 8.0;
                    let say = |x: f32, t: String| p.text(egui::pos2(x, r.center().y), egui::Align2::RIGHT_CENTER, t, small.clone(), MUTED).left();
                    if let Some(w) = e.when {
                        say(x, ago(w));
                    }
                    x -= 110.0;
                    if !e.dir {
                        say(x, size(e.size));
                    }
                    x -= 80.0;
                    let mut job = egui::text::LayoutJob::simple_singleline(format!("{}  {}", if e.dir { "🗀" } else { icon(&e.name) }, e.name), egui::FontId::proportional(13.0), if e.dir { ACCENT } else { TEXT });
                    job.wrap = egui::text::TextWrapping::truncate_at_width(x - r.left() - 8.0);
                    let g = p.layout_job(job);
                    p.galley(egui::pos2(r.left() + 8.0, r.center().y - g.size().y / 2.0), g, TEXT);
                    if resp.double_clicked() {
                        open = Some(i);
                    } else if resp.clicked() {
                        click = Some(i);
                    }
                }
            });
            if let Some(i) = open {
                let (dir, path) = (list[i].dir, list[i].path.clone());
                if dir {
                    self.go(path);
                } else {
                    self.chosen = [path].into();
                    self.accept();
                }
            } else if let Some(i) = click {
                let m = ui.input(|i| i.modifiers);
                self.click(i, m.command, m.shift);
            }
        }
    }

    fn icon(name: &str) -> &'static str {
        let e = name.rsplit_once('.').map(|e| e.1.to_lowercase()).unwrap_or_default();
        match e.as_str() {
            "mp3" | "wav" | "flac" | "ogg" | "m4a" | "opus" | "aac" | "aif" | "aiff" | "mka" => "♫",
            "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif" | "tif" | "tiff" | "avif" => "🖼",
            "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "mpg" | "ts" | "wmv" | "ogv" | "mts" | "m2ts" | "3gp" => "🎞",
            _ => "📄",
        }
    }

    fn size(b: u64) -> String {
        match b {
            0..1_000 => format!("{b} B"),
            1_000..1_000_000 => format!("{} kB", b / 1000),
            1_000_000..1_000_000_000 => format!("{:.1} MB", b as f64 / 1e6),
            _ => format!("{:.1} GB", b as f64 / 1e9),
        }
    }

    fn ago(t: SystemTime) -> String {
        let s = t.elapsed().map(|d| d.as_secs()).unwrap_or(0);
        let (n, what) = match s {
            0..60 => return "just now".into(),
            60..3600 => (s / 60, "minute"),
            3600..86400 => (s / 3600, "hour"),
            86400..2_592_000 => (s / 86400, "day"),
            2_592_000..31_536_000 => (s / 2_592_000, "month"),
            _ => (s / 31_536_000, "year"),
        };
        format!("{n} {what}{} ago", if n == 1 { "" } else { "s" })
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn folder(tag: &str) -> PathBuf {
            let d = std::env::temp_dir().join(format!("camtux-choose-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(d.join("sub")).unwrap();
            for f in ["b.mp4", "A.MP3", "c.txt", ".hidden.mp4", "c d.mkv"] {
                std::fs::write(d.join(f), "x").unwrap();
            }
            std::fs::write(d.join("sub").join("in.mp4"), "x").unwrap();
            d
        }

        fn picker(kind: u8, d: &Path) -> Picker {
            let f = |n: &str, e: &[&str]| (n.to_string(), e.iter().map(|e| e.to_string()).collect());
            Picker::new(Ask { kind, title: "t".into(), text: String::new(), filters: vec![f("Media", &["mp4", "mp3", "mkv"]), f("All files", &["*"])], dir: d.into(), name: "new.mp4".into() })
        }

        #[test]
        fn our_own_file_window() {
            let d = folder("own");
            let names = |p: &Picker| p.list.as_ref().unwrap().iter().map(|e| e.name.clone()).collect::<Vec<_>>();
            let mut p = picker(1, &d);
            assert_eq!(names(&p), ["sub", "A.MP3", "b.mp4", "c d.mkv"]);
            p.accept();
            assert!(p.done.is_none() && !p.problem.is_empty());
            // several, with Shift and Ctrl; folders don't count
            p.click(1, false, false);
            p.click(3, false, true);
            assert_eq!(p.chosen.len(), 3);
            p.click(2, true, false);
            p.click(0, true, false);
            p.accept();
            assert_eq!(p.done.take(), Some(Some(vec![d.join("A.MP3"), d.join("c d.mkv")])));
            p.filter = 1;
            p.hidden = true;
            p.read();
            assert_eq!(names(&p), ["sub", ".hidden.mp4", "A.MP3", "b.mp4", "c d.mkv", "c.txt"]);
            // into a folder, and what is typed
            let mut p = picker(0, &d);
            p.click(0, false, false);
            p.accept();
            assert_eq!((names(&p), p.done.is_none()), (vec!["in.mp4".to_string()], true));
            p.typed = d.join("nothing").display().to_string();
            p.go_typed();
            assert!(p.problem.contains("nothing"));
            p.typed = "in.mp4".into();
            p.go_typed();
            assert_eq!(p.done, Some(Some(vec![d.join("sub/in.mp4")])));
            // saving asks before it replaces
            let mut p = picker(3, &d);
            p.accept();
            assert_eq!(p.done.take(), Some(Some(vec![d.join("new.mp4")])));
            p.click(2, false, false);
            p.accept();
            assert!(p.done.is_none() && p.replace == Some(d.join("b.mp4")));
            // a folder: this one, or the one that is chosen
            let mut p = picker(2, &d);
            assert_eq!(names(&p), ["sub"]);
            p.accept();
            assert_eq!(p.done.take(), Some(Some(vec![d.clone()])));
            p.click(0, false, false);
            p.accept();
            assert_eq!(p.done, Some(Some(vec![d.join("sub")])));
            std::fs::remove_dir_all(&d).unwrap();
        }

        #[test]
        fn zenity_gets_a_title() {
            let d = Dialog::new("Import media", None).add_filter("Media", &["mp4"]).add_filter("All files", &["*"]).set_directory("/tmp");
            let c = zenity_command(&d, What::Files);
            let a: Vec<String> = c.get_args().map(|a| a.to_string_lossy().to_string()).collect();
            assert!(a.windows(2).any(|w| w == ["--title", "Import media — CamTux"]), "{a:?}");
            assert!(a.contains(&"Media | *.mp4 *.MP4".to_string()) && a.contains(&"All files | *".to_string()) && a.contains(&"--multiple".to_string()) && a.contains(&"--filename=/tmp/*".to_string()), "{a:?}");
        }
    }
}
