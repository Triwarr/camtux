//! CamTux — a screen recorder and video/audio editor for Linux and Windows.

// a windowed app on Windows (no console window behind it)
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod canvas;
mod choose;
mod changelog;
mod color;
mod effects;
mod emoji;
mod export;
mod extras;
mod guide;
mod help;
mod keymap;
mod keys;
mod library;
mod links;
mod log;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
mod mac_menu;
mod media;
mod model;
mod motion;
mod pack;
mod panels;
mod preview;
mod player;
mod proc;
mod proxy;
mod record;
mod render;
#[cfg(any(windows, target_os = "macos"))]
mod sound_card;
mod sound_in;
mod studio;
mod strips;
mod styles;
mod system;
mod templates;
mod text;
mod theme;
mod timeline;
mod transitions;
mod update;
mod warm;
#[cfg(target_os = "linux")]
mod wayland_dnd;

use std::path::PathBuf;

const HELP: &str = "CamTux — screen recorder and video editor

Usage:
  camtux [FILES]           open a .camtux project, or put videos, pictures
                           and sounds on the timeline
  camtux --toggle-record   start/stop recording in the running CamTux
  camtux --start-record    start recording in the running CamTux
  camtux --stop-record     stop recording in the running CamTux
  camtux --pause-record    pause a recording, or go on with it
  camtux --update          download and install the latest release
  camtux --new-window      open a second CamTux next to the running one

Ctrl+Shift+F9 (on a Mac Shift+Cmd+2) starts and stops a recording in any
program, Ctrl+Shift+F10 (Option+Cmd+2) pauses it. Where that isn't possible
(Wayland), bind --toggle-record and --pause-record to keys in your desktop
settings.";

/// Print to the terminal CamTux was started from. (A program with a window
/// has none of its own on Windows.)
fn terminal() {
    #[cfg(windows)]
    // SAFETY: a plain system call; it fails harmlessly without a terminal.
    unsafe {
        windows_sys::Win32::System::Console::AttachConsole(windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS);
    }
}

/// Say something when there is no window to say it in.
fn complain(text: &str) {
    eprintln!("{text}");
    rfd::MessageDialog::new().set_title("CamTux").set_level(rfd::MessageLevel::Error).set_description(text).show();
}

/// What went wrong is written down: without a terminal nobody would ever
/// know.
fn keep_crash_notes() {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |i| {
        use std::io::Write;
        let f = media::system_cache_dir().join("crash.log");
        let big = std::fs::metadata(&f).is_ok_and(|m| m.len() > 1 << 20);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(!big).write(true).truncate(big).open(f) {
            let _ = writeln!(f, "{} CamTux {}: {i}\n{}", system::stamp(), env!("CARGO_PKG_VERSION"), std::backtrace::Backtrace::force_capture());
        }
        log::note(format!("something broke at {}", i.location().map(|l| format!("{}:{}", l.file().rsplit(['/', '\\']).next().unwrap_or(""), l.line())).unwrap_or_default()));
        // (what these say is about the graphics card, never about files)
        if i.location().is_some_and(|l| ["wgpu", "naga", "winit"].iter().any(|n| l.file().contains(n))) {
            let what = i.payload_as_str().unwrap_or("").split_whitespace().take(60).collect::<Vec<_>>().join(" ");
            log::note(format!("it said: {what}"));
        }
        before(i);
    }));
}

/// Tools installed per-user (whisper-cli, CamTux itself) live in
/// ~/.local/bin, which app launchers don't always put on PATH. On Windows
/// and the Mac the tools CamTux ships with (ffmpeg, ffprobe) sit next to it.
fn add_user_bin_to_path() {
    #[cfg(any(windows, target_os = "macos"))]
    let Some(bin) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())) else { return };
    #[cfg(target_os = "linux")]
    let Some(bin) = dirs::home_dir().map(|h| h.join(".local").join("bin")) else { return };
    let path = std::env::var_os("PATH").unwrap_or_default();
    if std::env::split_paths(&path).any(|p| p == bin) {
        return;
    }
    let mut parts: Vec<std::path::PathBuf> = std::env::split_paths(&path).collect();
    if cfg!(target_os = "linux") {
        parts.push(bin);
    } else {
        parts.insert(0, bin);
    }
    // (Homebrew: a program started from the Dock doesn't have it)
    if cfg!(target_os = "macos") {
        parts.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(std::path::PathBuf::from));
    }
    if let Ok(new) = std::env::join_paths(parts) {
        // SAFETY: called at the very start of main, before any thread exists.
        unsafe { std::env::set_var("PATH", new) };
    }
}

fn main() -> eframe::Result {
    add_user_bin_to_path();
    if std::env::var_os("CAMTUX_RESTARTED").is_some() {
        // started by the CamTux that has just updated itself: let it finish
        std::thread::sleep(std::time::Duration::from_millis(800));
        // SAFETY: still before any thread exists.
        unsafe { std::env::remove_var("CAMTUX_RESTARTED") };
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    // CamTux records sound with a second copy of itself
    if args.first().map(String::as_str) == Some("--capture-audio") && args.len() == 4 {
        std::process::exit(record::capture_audio_main(&args[1], &args[2], std::path::Path::new(&args[3])));
    }
    // ... and its own file window, where the desktop has none
    #[cfg(target_os = "linux")]
    if args.first().map(String::as_str) == Some("--choose") && args.len() == 2 {
        std::process::exit(choose::window_main(&args[1]));
    }
    // (for tests of the package: macOS tells the keyboard's layout only to a
    // program's first thread, which a unit test never has)
    #[cfg(target_os = "macos")]
    if args.first().map(String::as_str) == Some("--check-keys") {
        let found = mac::note_layout();
        println!("{found} {}", (0..=50).filter_map(mac::letter_of).collect::<String>());
        std::process::exit(i32::from(!found));
    }
    let mut open: Vec<PathBuf> = vec![];
    let mut second = false;
    for a in args {
        let cmd = match a.as_str() {
            "-h" | "--help" => {
                terminal();
                println!("{HELP}");
                return Ok(());
            }
            "-V" | "--version" => {
                terminal();
                println!("CamTux {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--new-window" => {
                second = true;
                continue;
            }
            "--update" => std::process::exit(update::update_main()),
            "--toggle-record" => Some("toggle"),
            "--start-record" => Some("start"),
            "--stop-record" => Some("stop"),
            "--pause-record" => Some("pause"),
            _ => None,
        };
        if let Some(cmd) = cmd {
            if record::ipc_send(cmd) {
                return Ok(());
            }
            terminal();
            eprintln!("CamTux is not running.");
            std::process::exit(1);
        }
        // (from a terminal: seen from where that is)
        open.push(std::path::absolute(&a).unwrap_or_else(|_| PathBuf::from(a)));
    }
    // CamTux is running already: it opens the file, or shows itself
    if !second {
        let ask = if open.is_empty() { "show".into() } else { format!("open {}", open.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n")) };
        system::let_others_forward();
        if record::ipc_send(&ask) {
            return Ok(());
        }
    }
    keep_crash_notes();
    log::begin();
    #[cfg(target_os = "linux")]
    choose::begin();
    // Windows: Direct3D first. It is what every graphics driver there is
    // tested with.
    if cfg!(windows) && std::env::var_os("WGPU_BACKEND").is_none() {
        // SAFETY: still before any thread exists.
        unsafe { std::env::set_var("WGPU_BACKEND", "dx12") };
    }

    let mut settings = app::Settings::load();
    keymap::set(std::mem::take(&mut settings.keys));
    // (the working files have another folder now: nobody needs the old ones.
    // Next to a CamTux that runs, that one may: the next start does it.)
    let old = if second { None } else { settings.cache_left.take_if(|d| *d != media::cache_dir()) };
    // (what a crashed export left there is deleted when it is a day old: until
    // then the folder stays noted. So it does while its disk isn't there)
    if old.as_ref().is_some_and(|d| !d.is_dir() && !d.parent().is_some_and(|p| p.is_dir()) || media::has_export_files(d)) {
        settings.cache_left.clone_from(&old);
    } else if old.is_some() {
        app::Settings { keys: keymap::chosen(), ..settings }.save();
    }
    std::thread::spawn(move || {
        // (while the disk of the chosen folder was away, the usual one was used)
        if !second && media::cache_dir() != media::system_cache_dir() {
            media::clear_cache(&media::system_cache_dir());
            media::prune_work_files(&media::system_cache_dir());
        }
        if let Some(d) = old {
            media::clear_cache(&d);
            media::prune_work_files(&d);
        }
        media::prune_peaks_cache();
        media::prune_work_files(&media::cache_dir());
    });
    std::thread::spawn(export::prune_clicks);

    // on a small screen it fills the screen
    let small = system::screens().iter().find(|s| s.primary).is_some_and(|s| s.area.2 < 1500 || s.area.3 < 1000);
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("CamTux")
            .with_app_id("camtux")
            // the window / taskbar icon (on Wayland the desktop entry's icon,
            // found through the app id, is used)
            .with_icon(std::sync::Arc::new(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icons/camtux-256.png")).unwrap_or_default()))
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([960.0, 600.0])
            .with_clamp_size_to_monitor_size(true)
            .with_maximized(small)
            .with_drag_and_drop(true),
        // (a Mac shows pictures late enough by itself)
        wgpu_options: if cfg!(target_os = "macos") { eframe::egui_wgpu::WgpuConfiguration::default().with_surface_config(eframe::egui_wgpu::SurfaceConfig::LOW_LATENCY) } else { Default::default() },
        ..Default::default()
    };
    #[cfg(target_os = "macos")]
    mac::before_window();
    let file = open.clone();
    let r = eframe::run_native("CamTux", options, Box::new(move |cc| {
        warm::look();
        Ok(Box::new(app::App::new(cc, open)))
    }));
    log::end();
    if let Err(e) = &r {
        // no Direct3D (an old computer, a remote desktop): once more, with
        // whatever else there is
        if cfg!(windows) && std::env::var("WGPU_BACKEND").as_deref() == Ok("dx12") {
            let again = std::env::current_exe().and_then(|x| std::process::Command::new(x).args(["--new-window"]).args(file).env("WGPU_BACKEND", "vulkan,gl").spawn());
            if again.is_ok() {
                return Ok(());
            }
        }
        complain(&format!("CamTux can't open its window: {e}\n\nIt needs a graphics driver with Direct3D 12, Vulkan or OpenGL. Installing the newest driver for your graphics card usually solves this."));
    }
    r
}
