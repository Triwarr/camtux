//! CamTux — a screen recorder and video/audio editor for Linux and Windows.

// a windowed app on Windows (no console window behind it)
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod canvas;
mod color;
mod emoji;
mod export;
mod extras;
mod library;
mod media;
mod model;
mod motion;
mod panels;
mod preview;
mod proc;
mod proxy;
mod record;
mod render;
mod studio;
mod theme;
mod timeline;
mod transitions;
mod update;
#[cfg(target_os = "linux")]
mod wayland_dnd;

use std::path::PathBuf;

const HELP: &str = "CamTux — screen recorder and video editor

Usage:
  camtux [FILE]            open a .camtux project or import a media file
  camtux --toggle-record   start/stop recording in the running CamTux
  camtux --start-record    start recording in the running CamTux
  camtux --stop-record     stop recording in the running CamTux
  camtux --update          download and install the latest release

Bind --toggle-record to a keyboard shortcut in your desktop settings to
start and stop recordings without switching windows.";

/// Tools installed per-user (whisper-cli, CamTux itself) live in
/// ~/.local/bin, which app launchers don't always put on PATH. On Windows
/// the tools CamTux ships with (ffmpeg, ffprobe, ffplay) sit next to it.
fn add_user_bin_to_path() {
    #[cfg(windows)]
    let Some(bin) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())) else { return };
    #[cfg(not(windows))]
    let Some(bin) = dirs::home_dir().map(|h| h.join(".local").join("bin")) else { return };
    let path = std::env::var_os("PATH").unwrap_or_default();
    if std::env::split_paths(&path).any(|p| p == bin) {
        return;
    }
    let mut parts: Vec<std::path::PathBuf> = std::env::split_paths(&path).collect();
    if cfg!(windows) {
        parts.insert(0, bin);
    } else {
        parts.push(bin);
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
    // Windows: CamTux records sound with a helper copy of itself
    #[cfg(windows)]
    if args.first().map(String::as_str) == Some("--capture-audio") && args.len() == 4 {
        std::process::exit(record::capture_audio_main(&args[1], &args[2], std::path::Path::new(&args[3])));
    }
    let mut open: Option<PathBuf> = None;
    for a in args {
        let cmd = match a.as_str() {
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(());
            }
            "-V" | "--version" => {
                println!("CamTux {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--update" => std::process::exit(update::update_main()),
            "--toggle-record" => Some("toggle"),
            "--start-record" => Some("start"),
            "--stop-record" => Some("stop"),
            _ => None,
        };
        if let Some(cmd) = cmd {
            if record::ipc_send(cmd) {
                return Ok(());
            }
            eprintln!("CamTux is not running.");
            std::process::exit(1);
        }
        open = Some(PathBuf::from(a));
    }

    std::thread::spawn(media::prune_peaks_cache);
    std::thread::spawn(export::prune_clicks);

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("CamTux")
            .with_app_id("camtux")
            // the window / taskbar icon (on Wayland the desktop entry's icon,
            // found through the app id, is used)
            .with_icon(std::sync::Arc::new(eframe::icon_data::from_png_bytes(include_bytes!("../assets/icons/camtux-256.png")).unwrap_or_default()))
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([960.0, 600.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native("CamTux", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, open)))))
}
