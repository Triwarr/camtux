//! The windows of other programs: which there are, where they are, and how to
//! bring one to the front. For recording one of them.

/// (x, y, w, h) on the whole desktop, as in `system::Screen`.
pub type Part = (i32, i32, u32, u32);

#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub id: u64,
    pub title: String,
    /// What is to be seen of it: with its title bar, without its shadow.
    pub area: Part,
    /// It is in the taskbar (or on another desktop) only.
    pub away: bool,
}

/// Too small to be what somebody wants to record.
const LEAST: u32 = 64;

/// The windows people can see, the one in front first. Not those of CamTux.
pub fn all() -> Vec<Window> {
    let mut v = list().unwrap_or_default();
    v.retain(|w| !w.away && w.area.2 >= LEAST && w.area.3 >= LEAST && !w.title.trim().is_empty());
    v.truncate(40);
    v
}

/// Where that window is now. None: it has been closed.
pub fn find(id: u64) -> Option<Window> {
    list()?.into_iter().find(|w| w.id == id)
}

/// What of a window can be recorded: what lies on the screens, in the even
/// size that videos need. None: nothing of it is on a screen.
pub fn recordable(area: Part, screens: &[Part]) -> Option<Part> {
    let l = screens.iter().map(|s| s.0).min()?;
    let t = screens.iter().map(|s| s.1).min()?;
    let r = screens.iter().map(|s| s.0 + s.2 as i32).max()?;
    let b = screens.iter().map(|s| s.1 + s.3 as i32).max()?;
    let (x0, y0) = (area.0.max(l), area.1.max(t));
    let (x1, y1) = ((area.0 + area.2 as i32).min(r), (area.1 + area.3 as i32).min(b));
    let (w, h) = ((x1 - x0) & !1, (y1 - y0) & !1);
    (w >= 16 && h >= 16).then_some((x0, y0, w as u32, h as u32))
}

#[cfg(target_os = "linux")]
mod x11 {
    use super::Window;
    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{Atom, AtomEnum, ClientMessageEvent, ConnectionExt, EventMask, MapState};
    use x11rb::rust_connection::RustConnection;

    type Oops = Box<dyn std::error::Error>;

    fn atom(c: &RustConnection, name: &str) -> Result<Atom, Oops> {
        Ok(c.intern_atom(false, name.as_bytes())?.reply()?.atom)
    }

    fn numbers(c: &RustConnection, w: u32, name: &str) -> Result<Vec<u32>, Oops> {
        let r = c.get_property(false, w, atom(c, name)?, AtomEnum::ANY, 0, 4096)?.reply()?;
        Ok(r.value32().map(|v| v.collect()).unwrap_or_default())
    }

    fn text(c: &RustConnection, w: u32, name: Atom) -> Result<String, Oops> {
        let r = c.get_property(false, w, name, AtomEnum::ANY, 0, 1024)?.reply()?;
        Ok(String::from_utf8_lossy(&r.value).trim_end_matches('\0').to_string())
    }

    pub fn list() -> Result<Vec<Window>, Oops> {
        let (c, screen) = x11rb::connect(None)?;
        let root = c.setup().roots[screen].root;
        let mut ids = numbers(&c, root, "_NET_CLIENT_LIST_STACKING")?;
        if ids.is_empty() {
            ids = numbers(&c, root, "_NET_CLIENT_LIST")?;
        }
        let name = atom(&c, "_NET_WM_NAME")?;
        let hidden = atom(&c, "_NET_WM_STATE_HIDDEN")?;
        let not = [atom(&c, "_NET_WM_WINDOW_TYPE_DESKTOP")?, atom(&c, "_NET_WM_WINDOW_TYPE_DOCK")?];
        let one = |id: u32| -> Result<Option<Window>, Oops> {
            if numbers(&c, id, "_NET_WM_WINDOW_TYPE")?.iter().any(|t| not.contains(t)) || numbers(&c, id, "_NET_WM_PID")?.first() == Some(&std::process::id()) {
                return Ok(None);
            }
            let mut title = text(&c, id, name)?;
            if title.is_empty() {
                title = text(&c, id, AtomEnum::WM_NAME.into())?;
            }
            let g = c.get_geometry(id)?.reply()?;
            let at = c.translate_coordinates(id, root, 0, 0)?.reply()?;
            let (mut x, mut y, mut w, mut h) = (at.dst_x as i32, at.dst_y as i32, g.width as i32, g.height as i32);
            // left, right, top, bottom: what the desktop puts around it, or
            // the shadow that it draws itself
            if let [l, r, t, b] = numbers(&c, id, "_GTK_FRAME_EXTENTS")?[..] {
                (x, y, w, h) = (x + l as i32, y + t as i32, w - (l + r) as i32, h - (t + b) as i32);
            } else if let [l, r, t, b] = numbers(&c, id, "_NET_FRAME_EXTENTS")?[..] {
                (x, y, w, h) = (x - l as i32, y - t as i32, w + (l + r) as i32, h + (t + b) as i32);
            }
            let away = numbers(&c, id, "_NET_WM_STATE")?.contains(&hidden) || c.get_window_attributes(id)?.reply()?.map_state != MapState::VIEWABLE;
            Ok(Some(Window { id: id as u64, title, area: (x, y, w.max(0) as u32, h.max(0) as u32), away }))
        };
        // (one that is closed just now is left out)
        Ok(ids.into_iter().rev().filter_map(|id| one(id).ok().flatten()).collect())
    }

    pub fn raise(id: u32) -> Result<(), Oops> {
        let (c, screen) = x11rb::connect(None)?;
        let root = c.setup().roots[screen].root;
        // (2: asked for by the user, not by the window itself)
        let m = ClientMessageEvent::new(32, id, atom(&c, "_NET_ACTIVE_WINDOW")?, [2u32, 0, 0, 0, 0]);
        c.send_event(false, root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, m)?;
        c.get_input_focus()?.reply()?;
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn list() -> Option<Vec<Window>> {
    x11::list().ok()
}

/// To the front, and out of the taskbar.
#[cfg(target_os = "linux")]
pub fn raise(id: u64) {
    let _ = x11::raise(id as u32);
}

#[cfg(windows)]
fn list() -> Option<Vec<Window>> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GW_OWNER, GWL_EXSTYLE, GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };
    unsafe extern "system" fn each(w: HWND, out: LPARAM) -> i32 {
        // SAFETY: `out` is the list given below, for the length of the call.
        unsafe { (*(out as *mut Vec<HWND>)).push(w) };
        1
    }
    let mut all: Vec<HWND> = vec![];
    // SAFETY: the callback only runs during this call.
    unsafe { EnumWindows(Some(each), &mut all as *mut _ as LPARAM) };
    let one = |w: HWND| {
        // SAFETY: queries about a window (one that has gone just fails), into
        // places of ours with their sizes.
        unsafe {
            let style = GetWindowLongPtrW(w, GWL_EXSTYLE) as u32;
            let listed = style & WS_EX_APPWINDOW != 0 || (GetWindow(w, GW_OWNER).is_null() && style & WS_EX_TOOLWINDOW == 0);
            let mut pid = 0;
            GetWindowThreadProcessId(w, &mut pid);
            if IsWindowVisible(w) == 0 || !listed || pid == std::process::id() {
                return None;
            }
            // (apps that sleep, and what is on another desktop)
            let mut cloaked = 0u32;
            DwmGetWindowAttribute(w, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4);
            let mut r: RECT = std::mem::zeroed();
            // (without the shadow, which belongs to the window otherwise)
            if DwmGetWindowAttribute(w, DWMWA_EXTENDED_FRAME_BOUNDS as u32, (&raw mut r).cast(), size_of::<RECT>() as u32) != 0 && GetWindowRect(w, &mut r) == 0 {
                return None;
            }
            let mut name = [0u16; 512];
            let n = GetWindowTextW(w, name.as_mut_ptr(), name.len() as i32).max(0) as usize;
            Some(Window {
                id: w as usize as u64,
                title: String::from_utf16_lossy(&name[..n]),
                area: (r.left, r.top, (r.right - r.left).max(0) as u32, (r.bottom - r.top).max(0) as u32),
                away: cloaked != 0 || IsIconic(w) != 0,
            })
        }
    };
    // (they come with the one in front first)
    Some(all.into_iter().filter_map(one).collect())
}

#[cfg(windows)]
pub fn raise(id: u64) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindowAsync};
    let w = id as usize as windows_sys::Win32::Foundation::HWND;
    // SAFETY: a window that has gone is refused.
    unsafe {
        if IsIconic(w) != 0 {
            ShowWindowAsync(w, SW_RESTORE);
        }
        SetForegroundWindow(w);
    }
}

#[cfg(target_os = "macos")]
fn list() -> Option<Vec<Window>> {
    // (macOS says the titles only to a program that may see the screen)
    if !crate::mac::may_see_screen() {
        return None;
    }
    Some(crate::mac::windows().into_iter().map(|(id, title, area, away)| Window { id, title, area, away }).collect())
}

#[cfg(target_os = "macos")]
pub fn raise(id: u64) {
    crate::mac::raise_window(id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_can_be_recorded_of_a_window() {
        let one = [(0, 0, 1920, 1080)];
        assert_eq!(recordable((100, 50, 801, 601), &one), Some((100, 50, 800, 600)));
        // half off the screen: the rest of it
        assert_eq!(recordable((-300, 900, 800, 600), &one), Some((0, 900, 500, 180)));
        // a maximised one reaches over the edges
        assert_eq!(recordable((-8, -8, 1936, 1096), &one), Some((0, 0, 1920, 1080)));
        assert_eq!(recordable((3000, 0, 800, 600), &one), None);
        assert_eq!(recordable((-32000, -32000, 160, 28), &one), None);
        assert_eq!(recordable((0, 0, 100, 100), &[]), None);
        // a second screen to the left
        assert_eq!(recordable((-500, 10, 400, 300), &[(0, 0, 1920, 1080), (-1920, 0, 1920, 1080)]), Some((-500, 10, 400, 300)));
    }
}
