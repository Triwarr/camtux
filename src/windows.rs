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
    one(id)
}

/// Wait until CamTux's own window is gone from the screen (minimised), and say
/// when that was. A busy computer takes its time. None: it stays, or this
/// desktop doesn't tell.
pub fn wait_until_gone(most: std::time::Duration) -> Option<std::time::Instant> {
    let t0 = std::time::Instant::now();
    while t0.elapsed() < most {
        if !ours_shown()? {
            return Some(std::time::Instant::now());
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    None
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
    use x11rb::errors::ReplyError;
    use x11rb::rust_connection::RustConnection;

    type Oops = Box<dyn std::error::Error>;

    x11rb::atom_manager! {
        Names: NamesCookie {
            _NET_CLIENT_LIST_STACKING,
            _NET_CLIENT_LIST,
            _NET_WM_NAME,
            _NET_WM_PID,
            _NET_WM_STATE,
            _NET_WM_STATE_HIDDEN,
            _NET_WM_WINDOW_TYPE,
            _NET_WM_WINDOW_TYPE_DESKTOP,
            _NET_WM_WINDOW_TYPE_DOCK,
            _NET_FRAME_EXTENTS,
            _GTK_FRAME_EXTENTS,
            _NET_ACTIVE_WINDOW,
        }
    }

    pub struct Desk {
        c: RustConnection,
        root: u32,
        n: Names,
    }

    /// The connection stays: a new one each time takes long on a busy desktop.
    pub fn with<T>(f: impl Fn(&Desk) -> Result<T, Oops>) -> Option<T> {
        static DESK: std::sync::Mutex<Option<Desk>> = std::sync::Mutex::new(None);
        let mut d = DESK.lock().unwrap_or_else(|e| e.into_inner());
        if d.is_none() {
            *d = Desk::open().ok();
        }
        let r = f(d.as_ref()?);
        // (a window that has gone is an answer; anything else: begin anew)
        if r.as_ref().is_err_and(|e| !matches!(e.downcast_ref::<ReplyError>(), Some(ReplyError::X11Error(_)))) {
            *d = None;
        }
        r.ok()
    }

    impl Desk {
        fn open() -> Result<Desk, Oops> {
            let (c, screen) = x11rb::connect(None)?;
            let root = c.setup().roots[screen].root;
            let n = Names::new(&c)?.reply()?;
            Ok(Desk { c, root, n })
        }

        fn numbers(&self, w: u32, name: Atom) -> Result<Vec<u32>, Oops> {
            let r = self.c.get_property(false, w, name, AtomEnum::ANY, 0, 4096)?.reply()?;
            Ok(r.value32().map(|v| v.collect()).unwrap_or_default())
        }

        fn text(&self, w: u32, name: Atom) -> Result<String, Oops> {
            let r = self.c.get_property(false, w, name, AtomEnum::ANY, 0, 1024)?.reply()?;
            Ok(String::from_utf8_lossy(&r.value).trim_end_matches('\0').to_string())
        }

        /// Is there a window of CamTux to be seen? (The frame and the timer
        /// aren't in the desktop's list.)
        pub fn ours_shown(&self) -> Result<bool, Oops> {
            let me = std::process::id();
            for id in self.numbers(self.root, self.n._NET_CLIENT_LIST)? {
                if self.numbers(id, self.n._NET_WM_PID).is_ok_and(|p| p.first() == Some(&me)) && !self.away(id)? {
                    return Ok(true);
                }
            }
            Ok(false)
        }

        fn away(&self, id: u32) -> Result<bool, Oops> {
            Ok(self.numbers(id, self.n._NET_WM_STATE)?.contains(&self.n._NET_WM_STATE_HIDDEN) || self.c.get_window_attributes(id)?.reply()?.map_state != MapState::VIEWABLE)
        }

        /// (None: a panel, the desktop itself, or CamTux)
        pub fn one(&self, id: u32) -> Result<Option<Window>, Oops> {
            let (c, n) = (&self.c, &self.n);
            let not = [n._NET_WM_WINDOW_TYPE_DESKTOP, n._NET_WM_WINDOW_TYPE_DOCK];
            if self.numbers(id, n._NET_WM_WINDOW_TYPE)?.iter().any(|t| not.contains(t)) || self.numbers(id, n._NET_WM_PID)?.first() == Some(&std::process::id()) {
                return Ok(None);
            }
            let mut title = self.text(id, n._NET_WM_NAME)?;
            if title.is_empty() {
                title = self.text(id, AtomEnum::WM_NAME.into())?;
            }
            let g = c.get_geometry(id)?.reply()?;
            let at = c.translate_coordinates(id, self.root, 0, 0)?.reply()?;
            let (mut x, mut y, mut w, mut h) = (at.dst_x as i32, at.dst_y as i32, g.width as i32, g.height as i32);
            // left, right, top, bottom: what the desktop puts around it, or
            // the shadow that it draws itself
            if let [l, r, t, b] = self.numbers(id, n._GTK_FRAME_EXTENTS)?[..] {
                (x, y, w, h) = (x + l as i32, y + t as i32, w - (l + r) as i32, h - (t + b) as i32);
            } else if let [l, r, t, b] = self.numbers(id, n._NET_FRAME_EXTENTS)?[..] {
                (x, y, w, h) = (x - l as i32, y - t as i32, w + (l + r) as i32, h + (t + b) as i32);
            }
            Ok(Some(Window { id: id as u64, title, area: (x, y, w.max(0) as u32, h.max(0) as u32), away: self.away(id)? }))
        }

        pub fn list(&self) -> Result<Vec<Window>, Oops> {
            let mut ids = self.numbers(self.root, self.n._NET_CLIENT_LIST_STACKING)?;
            if ids.is_empty() {
                ids = self.numbers(self.root, self.n._NET_CLIENT_LIST)?;
            }
            // (one that is closed just now is left out)
            Ok(ids.into_iter().rev().filter_map(|id| self.one(id).ok().flatten()).collect())
        }

        pub fn raise(&self, id: u32) -> Result<(), Oops> {
            // (2: asked for by the user, not by the window itself)
            let m = ClientMessageEvent::new(32, id, self.n._NET_ACTIVE_WINDOW, [2u32, 0, 0, 0, 0]);
            self.c.send_event(false, self.root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, m)?;
            self.c.flush()?;
            Ok(())
        }
    }
}

#[cfg(target_os = "linux")]
fn list() -> Option<Vec<Window>> {
    x11::with(|d| d.list())
}

#[cfg(target_os = "linux")]
fn ours_shown() -> Option<bool> {
    if crate::record::is_wayland() {
        return None;
    }
    x11::with(|d| d.ours_shown())
}

#[cfg(target_os = "linux")]
fn one(id: u64) -> Option<Window> {
    x11::with(|d| d.one(id as u32))?
}

/// To the front, and out of the taskbar.
#[cfg(target_os = "linux")]
pub fn raise(id: u64) {
    x11::with(|d| d.raise(id as u32));
}

/// Every window there is, the one in front first.
#[cfg(windows)]
fn handles() -> Vec<windows_sys::Win32::Foundation::HWND> {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::EnumWindows;
    unsafe extern "system" fn each(w: HWND, out: LPARAM) -> i32 {
        // SAFETY: `out` is the list given below, for the length of the call.
        unsafe { (*(out as *mut Vec<HWND>)).push(w) };
        1
    }
    let mut all: Vec<HWND> = vec![];
    // SAFETY: the callback only runs during this call.
    unsafe { EnumWindows(Some(each), &mut all as *mut _ as LPARAM) };
    all
}

#[cfg(windows)]
fn list() -> Option<Vec<Window>> {
    Some(handles().into_iter().filter_map(|w| one(w as usize as u64)).collect())
}

/// Is there a window of CamTux to be seen, other than the frame and the timer?
#[cfg(windows)]
fn ours_shown() -> Option<bool> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetWindowLongPtrW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, WS_EX_TOOLWINDOW};
    // SAFETY: queries about windows; one that has gone just fails.
    Some(handles().into_iter().any(|w| unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(w, &mut pid);
        pid == std::process::id() && IsWindowVisible(w) != 0 && IsIconic(w) == 0 && GetWindowLongPtrW(w, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW == 0
    }))
}

#[cfg(windows)]
fn one(id: u64) -> Option<Window> {
    use windows_sys::Win32::Foundation::{HWND, RECT};
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GW_OWNER, GWL_EXSTYLE, GetWindow, GetWindowLongPtrW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };
    let w = id as usize as HWND;
    {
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
    }
}

#[cfg(windows)]
pub fn raise(id: u64) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetForegroundWindow, GetWindowLongPtrW, HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, SW_RESTORE, SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow, SetWindowPos, ShowWindowAsync, WS_EX_TOPMOST,
    };
    let w = id as usize as windows_sys::Win32::Foundation::HWND;
    // SAFETY: a window that has gone is refused.
    unsafe {
        if IsIconic(w) != 0 {
            ShowWindowAsync(w, SW_RESTORE);
        }
        SetForegroundWindow(w);
        // (Windows may refuse that to a program that isn't in front itself.
        // On top of the others without the keyboard is always allowed.)
        if GetForegroundWindow() != w && GetWindowLongPtrW(w, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST == 0 {
            for at in [HWND_TOPMOST, HWND_NOTOPMOST] {
                SetWindowPos(w, at, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
            }
        }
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
fn ours_shown() -> Option<bool> {
    Some(crate::mac::own_window_shown())
}

#[cfg(target_os = "macos")]
fn one(id: u64) -> Option<Window> {
    list()?.into_iter().find(|w| w.id == id)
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
