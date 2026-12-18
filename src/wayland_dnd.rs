//! Native Wayland file drag-and-drop.
//!
//! winit 0.30 (under eframe) does not implement drag-and-drop on Wayland, so
//! files dragged from a file manager never reach the app there. This module
//! binds `wl_data_device` on its own event queue over the app's existing
//! Wayland connection and reports hover positions and dropped file paths.
//! On X11 egui's own drop events are used instead.

use eframe::egui;
use std::collections::HashMap;
use std::io::Read;
use std::os::fd::AsFd;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::protocol::wl_data_device::{self, WlDataDevice};
use wayland_client::protocol::wl_data_device_manager::{DndAction, WlDataDeviceManager};
use wayland_client::protocol::wl_data_offer::{self, WlDataOffer};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};

const URI_LIST: &str = "text/uri-list";

pub enum DndEvent {
    /// Pointer position (logical pixels) while files are dragged over the
    /// window, or None when the drag leaves.
    Hover(Option<(f32, f32)>),
    /// Files dropped at a position.
    Drop(Vec<PathBuf>, (f32, f32)),
}

struct State {
    tx: Sender<DndEvent>,
    ctx: egui::Context,
    seat: Option<WlSeat>,
    ddm: Option<WlDataDeviceManager>,
    mimes: HashMap<ObjectId, Vec<String>>,
    current: Option<(WlDataOffer, bool)>,
    pos: (f32, f32),
    dropped: Option<WlDataOffer>,
}

impl State {
    fn send(&self, e: DndEvent) {
        let _ = self.tx.send(e);
        self.ctx.request_repaint();
    }
}

/// Start listening for drops on the app's Wayland connection. `display` is
/// the `wl_display*` from the window's raw display handle.
pub fn start(display: *mut std::ffi::c_void, ctx: egui::Context, tx: Sender<DndEvent>) {
    if display.is_null() {
        return;
    }
    // SAFETY: the display belongs to the running event loop and outlives the
    // app; libwayland allows several queues on one connection.
    let backend = unsafe { Backend::from_foreign_display(display as *mut _) };
    let conn = Connection::from_backend(backend);
    std::thread::Builder::new()
        .name("wayland-dnd".into())
        .spawn(move || {
            if let Err(e) = run(conn, ctx, tx) {
                eprintln!("camtux: Wayland drag-and-drop unavailable: {e}");
            }
        })
        .ok();
}

fn run(conn: Connection, ctx: egui::Context, tx: Sender<DndEvent>) -> Result<(), String> {
    let mut queue = conn.new_event_queue::<State>();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());
    let mut st = State { tx, ctx, seat: None, ddm: None, mimes: HashMap::new(), current: None, pos: (0.0, 0.0), dropped: None };
    queue.roundtrip(&mut st).map_err(|e| e.to_string())?;
    let (Some(seat), Some(ddm)) = (st.seat.clone(), st.ddm.clone()) else {
        return Err("no seat or data device manager".into());
    };
    let _device = ddm.get_data_device(&seat, &qh, ());
    if debug() {
        eprintln!("camtux dnd: listening (data device v{})", ddm.version());
    }
    loop {
        queue.blocking_dispatch(&mut st).map_err(|e| e.to_string())?;
        if let Some(offer) = st.dropped.take() {
            let paths = receive_paths(&conn, &offer);
            if offer.version() >= 3 {
                offer.finish();
            }
            st.mimes.remove(&offer.id());
            offer.destroy();
            let _ = conn.flush();
            if !paths.is_empty() {
                st.send(DndEvent::Drop(paths, st.pos));
            }
            st.send(DndEvent::Hover(None));
        }
    }
}

/// Ask the drag source for its uri-list and read it (5 s limit).
fn receive_paths(conn: &Connection, offer: &WlDataOffer) -> Vec<PathBuf> {
    let Ok((mut reader, writer)) = std::io::pipe() else { return vec![] };
    offer.receive(URI_LIST.into(), writer.as_fd());
    let _ = conn.flush();
    drop(writer);
    let mut data = vec![];
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let fd = std::os::fd::AsRawFd::as_raw_fd(&reader);
    let mut buf = [0u8; 8192];
    while std::time::Instant::now() < deadline && data.len() < 4 << 20 {
        let mut pfd = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
        // SAFETY: one valid pollfd for the duration of the call
        let n = unsafe { libc::poll(&mut pfd, 1, 200) };
        if n < 0 {
            break;
        }
        if n == 0 {
            continue;
        }
        match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(k) => data.extend_from_slice(&buf[..k]),
        }
    }
    parse_uri_list(&data)
}

/// `text/uri-list` (RFC 2483) to local paths; non-file URIs are skipped.
pub fn parse_uri_list(data: &[u8]) -> Vec<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    String::from_utf8_lossy(data)
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let rest = l.strip_prefix("file://")?;
            // file:///path or file://localhost/path
            let path = if rest.starts_with('/') {
                rest
            } else {
                let i = rest.find('/')?;
                let host = &rest[..i];
                if !(host.is_empty() || host == "localhost") {
                    return None;
                }
                &rest[i..]
            };
            let bytes = percent_decode(path.as_bytes());
            Some(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
        })
        .collect()
}

fn percent_decode(s: &[u8]) -> Vec<u8> {
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == b'%'
            && let (Some(a), Some(b)) = (s.get(i + 1).copied().and_then(hex), s.get(i + 2).copied().and_then(hex))
        {
            out.push(a * 16 + b);
            i += 3;
        } else {
            out.push(s[i]);
            i += 1;
        }
    }
    out
}

impl Dispatch<WlRegistry, ()> for State {
    fn event(st: &mut Self, reg: &WlRegistry, ev: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_registry::Event::Global { name, interface, version } = ev {
            match interface.as_str() {
                "wl_seat" if st.seat.is_none() => st.seat = Some(reg.bind(name, version.min(5), qh, ())),
                "wl_data_device_manager" if st.ddm.is_none() => st.ddm = Some(reg.bind(name, version.min(3), qh, ())),
                _ => {}
            }
        }
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(_: &mut Self, _: &WlSeat, _: wayland_client::protocol::wl_seat::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlDataDeviceManager, ()> for State {
    fn event(_: &mut Self, _: &WlDataDeviceManager, _: wayland_client::protocol::wl_data_device_manager::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlDataOffer, ()> for State {
    fn event(st: &mut Self, offer: &WlDataOffer, ev: wl_data_offer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_data_offer::Event::Offer { mime_type } = ev {
            st.mimes.entry(offer.id()).or_default().push(mime_type);
        }
    }
}

fn debug() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("CAMTUX_DND_DEBUG").is_some())
}

impl Dispatch<WlDataDevice, ()> for State {
    fn event(st: &mut Self, _: &WlDataDevice, ev: wl_data_device::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if debug() {
            eprintln!("camtux dnd: {ev:?}");
        }
        match ev {
            wl_data_device::Event::DataOffer { id } => {
                st.mimes.insert(id.id(), vec![]);
            }
            wl_data_device::Event::Enter { serial, x, y, id, .. } => {
                st.pos = (x as f32, y as f32);
                if let Some(offer) = id {
                    let files = st.mimes.get(&offer.id()).is_some_and(|m| m.iter().any(|t| t == URI_LIST));
                    offer.accept(serial, files.then(|| URI_LIST.to_string()));
                    if offer.version() >= 3 {
                        let a = if files { DndAction::Copy } else { DndAction::empty() };
                        offer.set_actions(a, a);
                    }
                    if files {
                        st.send(DndEvent::Hover(Some(st.pos)));
                    }
                    st.current = Some((offer, files));
                }
            }
            wl_data_device::Event::Motion { x, y, .. } => {
                st.pos = (x as f32, y as f32);
                if st.current.as_ref().is_some_and(|c| c.1) {
                    st.send(DndEvent::Hover(Some(st.pos)));
                }
            }
            wl_data_device::Event::Leave => {
                if let Some((offer, _)) = st.current.take()
                    && st.dropped.as_ref() != Some(&offer)
                {
                    st.mimes.remove(&offer.id());
                    offer.destroy();
                }
                st.send(DndEvent::Hover(None));
            }
            wl_data_device::Event::Drop => {
                if let Some((offer, files)) = st.current.take() {
                    if files {
                        st.dropped = Some(offer);
                    } else {
                        st.mimes.remove(&offer.id());
                        offer.destroy();
                    }
                }
            }
            // clipboard offers: not ours to keep
            wl_data_device::Event::Selection { id: Some(offer) } => {
                st.mimes.remove(&offer.id());
                offer.destroy();
            }
            _ => {}
        }
    }

    event_created_child!(State, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ()),
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_lists() {
        let l = b"# comment\r\nfile:///home/peter/My%20Video.mp4\r\nfile://localhost/tmp/a%25b.mp3\r\nhttps://example.com/x.mp4\r\nfile://otherhost/x.png\r\nfile:///tmp/caf%C3%A9.png\n";
        let p = parse_uri_list(l);
        assert_eq!(p, vec![PathBuf::from("/home/peter/My Video.mp4"), PathBuf::from("/tmp/a%b.mp3"), PathBuf::from("/tmp/café.png")]);
        assert!(parse_uri_list(b"").is_empty());
        // a stray % is kept as is
        assert_eq!(parse_uri_list(b"file:///tmp/100%.png"), vec![PathBuf::from("/tmp/100%.png")]);
    }
}
