//! CamTux — a screen recorder and video/audio editor for Linux.

mod app;
mod canvas;
mod color;
mod export;
mod extras;
mod media;
mod model;
mod panels;
mod preview;
mod record;
mod render;
mod timeline;

use std::path::PathBuf;

const HELP: &str = "CamTux — screen recorder and video editor

Usage:
  camtux [FILE]            open a .camtux project or import a media file
  camtux --toggle-record   start/stop recording in the running CamTux
  camtux --start-record    start recording in the running CamTux
  camtux --stop-record     stop recording in the running CamTux

Bind --toggle-record to a keyboard shortcut in your desktop settings to
start and stop recordings without switching windows.";

fn main() -> eframe::Result {
    let mut open: Option<PathBuf> = None;
    for a in std::env::args().skip(1) {
        let cmd = match a.as_str() {
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(());
            }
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

    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("CamTux")
            .with_app_id("camtux")
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([960.0, 600.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native("CamTux", options, Box::new(move |cc| Ok(Box::new(app::App::new(cc, open)))))
}
