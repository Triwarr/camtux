//! What people see on their screen while CamTux records it: a red frame
//! around the area, and how long it has been recording. Neither may ever be in
//! the video. So the frame lies outside of what is recorded, and the timer
//! where there is room outside of it, too. (Windows can keep a window out of
//! recordings: there it can be shown anywhere.)

use crate::system::Screen;
#[cfg(not(target_os = "macos"))]
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
#[cfg(not(target_os = "macos"))]
use std::time::Duration;
use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, PixmapPaint, Transform};

/// (x, y, w, h) on the whole desktop.
pub type Part = (i32, i32, u32, u32);

const THICK: i32 = 4;
/// Between the frame and what is recorded. (An encoder wants even sizes, and a
/// desktop's effects may reach a little beyond a window.)
const GAP: i32 = 2;
const RED: [u8; 3] = [230, 45, 45];

/// Where it all goes.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Places {
    /// The four sides of the frame.
    pub frame: Vec<Part>,
    pub timer: Option<Part>,
    /// How large the timer is drawn.
    pub scale: u32,
}

fn meet(a: Part, b: Part) -> bool {
    a.0 < b.0 + b.2 as i32 && b.0 < a.0 + a.2 as i32 && a.1 < b.1 + b.3 as i32 && b.1 < a.1 + a.3 as i32
}

fn within(a: Part, b: Part) -> bool {
    a.0 >= b.0 && a.1 >= b.1 && a.0 + a.2 as i32 <= b.0 + b.2 as i32 && a.1 + a.3 as i32 <= b.1 + b.3 as i32
}

/// `part`: what is recorded (None: every screen). `hidden`: can a window be
/// kept out of the recording?
/// `big`: how much larger than on an ordinary screen things are shown.
pub fn places(part: Option<Part>, screens: &[Screen], hidden: bool, big: f32) -> Places {
    let main = screens.iter().find(|s| s.primary).or(screens.first());
    let on = part.and_then(|p| screens.iter().find(|s| meet(s.area, p))).or(main);
    let scale = on.map_or(1, |s| if s.area.3 >= 1800 { 2 } else { 1 }).max((big + 0.25).round().clamp(1.0, 4.0) as u32);
    let (tw, th) = (SIZE.0 * scale, SIZE.1 * scale);
    let (w, h) = (tw as i32, th as i32);
    let corner = |s: &Screen| (s.area.0 + s.area.2 as i32 - w - 24, s.area.1 + 24, tw, th);
    let Some(p) = part else {
        return Places { frame: vec![], timer: main.filter(|_| hidden).map(corner), scale };
    };
    let whole = screens.iter().any(|s| s.area == p);
    let (x, y, pw, ph) = (p.0, p.1, p.2 as i32, p.3 as i32);
    let out = GAP + THICK;
    let frame = if whole {
        vec![]
    } else {
        let long = (pw + 2 * out) as u32;
        let side = (ph + 2 * GAP) as u32;
        vec![(x - out, y - out, long, THICK as u32), (x - out, y + ph + GAP, long, THICK as u32), (x - out, y - GAP, THICK as u32, side), (x + pw + GAP, y - GAP, THICK as u32, side)]
    };
    // next to the area, else on a screen that isn't recorded, else (when
    // nobody can see it there) on the recorded one
    let away = out + 4;
    // (an area at the edge of the screen: not beyond that edge)
    let s = on.map_or(p, |s| s.area);
    let (ax, ay) = ((x - out).clamp(s.0, (s.0 + s.2 as i32 - w).max(s.0)), (y - out).clamp(s.1, (s.1 + s.3 as i32 - h).max(s.1)));
    let beside = [(ax, y - away - h), (ax, y + ph + away), (x + pw + away, ay), (x - away - w, ay)].map(|(x, y)| (x, y, tw, th));
    let free = |t: &Part| !meet(*t, p) && screens.iter().any(|s| within(*t, s.area));
    let timer = (if whole { None } else { beside.into_iter().find(free) })
        .or_else(|| screens.iter().filter(|s| !meet(s.area, p)).map(corner).find(free))
        .or_else(|| on.filter(|_| hidden).map(corner));
    Places { frame, timer, scale }
}

/// The timer, in pixels of an ordinary screen.
const SIZE: (u32, u32) = (92, 28);

/// What the timer says.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Time {
    pub secs: u64,
    pub paused: bool,
}

/// Draws the timer.
struct Draw {
    text: crate::render::TextEngine,
    scale: u32,
}

impl Draw {
    /// `lit`: the red dot is on (it blinks).
    fn timer(&mut self, t: Time, lit: bool) -> Option<Pixmap> {
        let k = self.scale as f32;
        let mut pm = Pixmap::new(SIZE.0 * self.scale, SIZE.1 * self.scale)?;
        pm.fill(Color::from_rgba8(24, 24, 28, 255));
        let mut paint = Paint { anti_alias: true, ..Default::default() };
        let mut path = PathBuilder::new();
        if t.paused {
            paint.set_color_rgba8(255, 190, 60, 255);
            for x in [10.0, 16.0] {
                path.push_rect(tiny_skia::Rect::from_xywh(x * k, 8.0 * k, 4.0 * k, 12.0 * k)?);
            }
        } else {
            let [r, g, b] = if lit { RED } else { [90, 40, 42] };
            paint.set_color_rgba8(r, g, b, 255);
            path.push_circle(15.0 * k, 14.0 * k, 5.5 * k);
        }
        pm.fill_path(&path.finish()?, &paint, FillRule::Winding, Transform::identity(), None);
        let text = if t.secs >= 3600 { format!("{}:{:02}:{:02}", t.secs / 3600, t.secs / 60 % 60, t.secs % 60) } else { format!("{:02}:{:02}", t.secs / 60, t.secs % 60) };
        let ann = crate::model::TextAnn { text, size: 15.0, color: [255; 4], background: [0; 4], padding: 0.0, outline_width: 0.0, ..Default::default() };
        let img = self.text.render(&ann, k, usize::MAX)?;
        let y = (pm.height() as i32 - img.height() as i32) / 2;
        pm.draw_pixmap((27.0 * k) as i32, y, img.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        Some(pm)
    }
}

/// They are there as long as this is.
#[cfg(not(target_os = "macos"))]
pub struct Marks {
    tx: Sender<Option<Time>>,
    told: Option<Time>,
}

#[cfg(not(target_os = "macos"))]
impl Marks {
    /// None: there is nothing to show, or nowhere to show it.
    pub fn show(part: Option<Part>, big: f32) -> Option<Marks> {
        if crate::record::is_wayland() {
            // (there a program can't put anything over the others)
            return None;
        }
        let p = places(part, &crate::system::screens(), can_hide(), big);
        if p.frame.is_empty() && p.timer.is_none() {
            return None;
        }
        let (tx, rx) = channel();
        std::thread::Builder::new()
            .name("marks".into())
            .spawn(move || {
                if let Err(e) = run(&p, &rx) {
                    crate::log::note(format!("no frame or timer on the screen: {e}"));
                }
            })
            .ok()?;
        Some(Marks { tx, told: None })
    }

    /// What the timer says from now on. (None: nothing yet.)
    pub fn tell(&mut self, t: Option<Time>) {
        if t != self.told {
            self.told = t;
            let _ = self.tx.send(t);
        }
    }
}

#[cfg(not(target_os = "macos"))]
/// Wait for the next thing to draw, for half a second at most. None: it is
/// over. `meanwhile` is done several times.
fn next(rx: &Receiver<Option<Time>>, time: &mut Option<Time>, lit: &mut bool, meanwhile: impl Fn()) -> Option<()> {
    for _ in 0..10 {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(t) => {
                *time = t;
                *lit = true;
                return Some(());
            }
            Err(RecvTimeoutError::Timeout) => meanwhile(),
            Err(RecvTimeoutError::Disconnected) => return None,
        }
    }
    *lit = !*lit;
    Some(())
}

#[cfg(target_os = "linux")]
fn can_hide() -> bool {
    false
}

#[cfg(target_os = "linux")]
fn run(p: &Places, rx: &Receiver<Option<Time>>) -> Result<(), String> {
    x11(p, rx).map_err(|e| e.to_string())
}

#[cfg(target_os = "linux")]
fn x11(p: &Places, rx: &Receiver<Option<Time>>) -> Result<(), Box<dyn std::error::Error>> {
    use x11rb::connection::Connection;
    use x11rb::protocol::shape;
    use x11rb::protocol::xfixes::ConnectionExt as _;
    use x11rb::protocol::xproto::{AtomEnum, ConfigureWindowAux, ConnectionExt as _, CreateGCAux, CreateWindowAux, ImageFormat, PropMode, StackMode, WindowClass};
    use x11rb::wrapper::ConnectionExt as _;
    let (conn, screen) = x11rb::connect(None)?;
    let s = conn.setup().roots[screen].clone();
    conn.xfixes_query_version(5, 0)?.reply()?;
    let (kind, dock) = (conn.intern_atom(false, b"_NET_WM_WINDOW_TYPE")?.reply()?.atom, conn.intern_atom(false, b"_NET_WM_WINDOW_TYPE_DOCK")?.reply()?.atom);
    let nothing = conn.generate_id()?;
    conn.xfixes_create_region(nothing, &[])?;
    let colour = |[r, g, b]: [u8; 3]| (r as u32) << 16 | (g as u32) << 8 | b as u32;
    let make = |r: Part, c: [u8; 3]| -> Result<u32, Box<dyn std::error::Error>> {
        let id = conn.generate_id()?;
        // (no window manager: no title, no place in the taskbar)
        let how = CreateWindowAux::new().override_redirect(1).background_pixel(colour(c));
        conn.create_window(s.root_depth, id, s.root, r.0 as i16, r.1 as i16, r.2 as u16, r.3 as u16, 0, WindowClass::INPUT_OUTPUT, 0, &how)?;
        // (a dock has no shadow, which would fall into the picture)
        conn.change_property32(PropMode::REPLACE, id, kind, AtomEnum::ATOM, &[dock])?;
        conn.change_property8(PropMode::REPLACE, id, AtomEnum::WM_NAME, AtomEnum::STRING, b"CamTux is recording")?;
        // (the mouse goes through it)
        conn.xfixes_set_window_shape_region(id, shape::SK::INPUT, 0, 0, nothing)?;
        Ok(id)
    };
    let mut all = vec![];
    for r in &p.frame {
        all.push(make(*r, RED)?);
    }
    let timer = p.timer.map(|r| make(r, [24, 24, 28])).transpose()?;
    for w in &all {
        conn.map_window(*w)?;
    }
    conn.flush()?;
    let gc = conn.generate_id()?;
    if let Some(t) = timer {
        conn.create_gc(gc, t, &CreateGCAux::new())?;
    }
    let mut draw = Draw { text: Default::default(), scale: p.scale };
    let (mut time, mut lit, mut there) = (None, true, false);
    while next(rx, &mut time, &mut lit, || ()).is_some() {
        if let (Some(w), Some(t)) = (timer, time)
            && let Some(pm) = draw.timer(t, lit)
        {
            if !there {
                conn.map_window(w)?;
                all.push(w);
                there = true;
            }
            // (X wants blue first)
            let data: Vec<u8> = pm.pixels().iter().flat_map(|p| [p.blue(), p.green(), p.red(), 255]).collect();
            conn.put_image(ImageFormat::Z_PIXMAP, w, gc, pm.width() as u16, pm.height() as u16, 0, 0, 0, s.root_depth, &data)?;
        }
        // (what was opened later comes on top)
        for w in &all {
            conn.configure_window(*w, &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE))?;
        }
        conn.flush()?;
        while conn.poll_for_event()?.is_some() {}
    }
    Ok(())
}

#[cfg(windows)]
fn can_hide() -> bool {
    // (Windows 10 from May 2020 on: before that the window would be a black
    // spot in the video)
    crate::system::windows_version().1 >= 19041
}

#[cfg(windows)]
fn run(p: &Places, rx: &Receiver<Option<Time>>) -> Result<(), String> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateSolidBrush, DIB_RGB_COLORS, DeleteObject, GetDC, ReleaseDC, SetDIBitsToDevice};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    unsafe extern "system" fn each(w: HWND, m: u32, a: WPARAM, b: LPARAM) -> LRESULT {
        // SAFETY: the usual answer to everything.
        unsafe { DefWindowProcW(w, m, a, b) }
    }
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    // SAFETY: windows of this thread, which ends with them; every pointer is
    // to something that lives through its call.
    unsafe {
        let make = |r: Part, c: [u8; 3], name: &str, must: bool| -> Option<HWND> {
            let class = wide(name);
            let mut k: WNDCLASSW = std::mem::zeroed();
            k.lpfnWndProc = Some(each);
            k.lpszClassName = class.as_ptr();
            k.hbrBackground = CreateSolidBrush(c[0] as u32 | (c[1] as u32) << 8 | (c[2] as u32) << 16);
            if RegisterClassW(&k) == 0 {
                // (it is there from the last time, with its own brush)
                DeleteObject(k.hbrBackground);
            }
            // (above everything, not in the taskbar, and the mouse goes
            // through it)
            let w = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT, class.as_ptr(), wide("CamTux is recording").as_ptr(), WS_POPUP, r.0, r.1, r.2 as i32, r.3 as i32, null_mut(), null_mut(), null_mut(), null());
            if w.is_null() {
                return None;
            }
            SetLayeredWindowAttributes(w, 0, 255, LWA_ALPHA);
            if SetWindowDisplayAffinity(w, WDA_EXCLUDEFROMCAPTURE) == 0 && must {
                DestroyWindow(w);
                return None;
            }
            Some(w)
        };
        let mut all: Vec<HWND> = p.frame.iter().filter_map(|r| make(*r, RED, "CamTuxFrame", false)).collect();
        // (one that lies over what is recorded has to be hidden)
        let timer = p.timer.and_then(|r| make(r, [24, 24, 28], "CamTuxTimer", can_hide()));
        for w in &all {
            ShowWindow(*w, SW_SHOWNOACTIVATE);
        }
        let mut draw = Draw { text: Default::default(), scale: p.scale };
        let (mut time, mut lit, mut there) = (None, true, false);
        // (whatever Windows tells every window is answered at once)
        let answer = || {
            let mut m: MSG = std::mem::zeroed();
            while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&m);
            }
        };
        while next(rx, &mut time, &mut lit, answer).is_some() {
            if let (Some(w), Some(t)) = (timer, time)
                && let Some(pm) = draw.timer(t, lit)
            {
                if !there {
                    ShowWindow(w, SW_SHOWNOACTIVATE);
                    all.push(w);
                    there = true;
                }
                answer();
                let (pw, ph) = (pm.width(), pm.height());
                let data: Vec<u8> = pm.pixels().iter().flat_map(|p| [p.blue(), p.green(), p.red(), 255]).collect();
                let mut i: BITMAPINFO = std::mem::zeroed();
                i.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: pw as i32, biHeight: -(ph as i32), biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..std::mem::zeroed() };
                let dc = GetDC(w);
                SetDIBitsToDevice(dc, 0, 0, pw, ph, 0, 0, 0, ph, data.as_ptr().cast(), &i, DIB_RGB_COLORS);
                ReleaseDC(w, dc);
            }
            answer();
            for w in &all {
                SetWindowPos(*w, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
        for w in all.into_iter().chain(timer.filter(|_| !there)) {
            DestroyWindow(w);
        }
    }
    Ok(())
}

/// On a Mac only the main thread has windows: there is no thread, and the
/// timer blinks when it is told the time.
#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use objc2::rc::{Allocated, Retained};
    use objc2::runtime::AnyObject;
    use objc2::{Encode, Encoding, class, msg_send};
    use std::time::Instant;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Two(f64, f64);
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Origin(f64, f64);
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Frame(Origin, Two);
    // SAFETY: these are CGSize, CGPoint and CGRect.
    unsafe impl Encode for Two {
        const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
    }
    unsafe impl Encode for Origin {
        const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
    }
    unsafe impl Encode for Frame {
        const ENCODING: Encoding = Encoding::Struct("CGRect", &[Origin::ENCODING, Two::ENCODING]);
    }

    pub struct Marks {
        all: Vec<Retained<AnyObject>>,
        timer: Option<(Retained<AnyObject>, Retained<AnyObject>)>,
        draw: Draw,
        size: Two,
        shown: Option<(Time, bool)>,
        since: Instant,
    }

    fn window(r: Part, high: i32, c: [u8; 3]) -> Retained<AnyObject> {
        // (a Mac counts from the bottom of its main screen)
        let at = Frame(Origin(r.0 as f64, (high - r.1 - r.3 as i32) as f64), Two(r.2 as f64, r.3 as f64));
        // SAFETY: documented calls, on the main thread.
        unsafe {
            let w: Allocated<AnyObject> = msg_send![class!(NSWindow), alloc];
            let w: Retained<AnyObject> = msg_send![w, initWithContentRect: at, styleMask: 0usize, backing: 2usize, defer: false];
            let _: () = msg_send![&*w, setReleasedWhenClosed: false];
            let [r, g, b] = c.map(|v| v as f64 / 255.0);
            let c: Retained<AnyObject> = msg_send![class!(NSColor), colorWithSRGBRed: r, green: g, blue: b, alpha: 1.0f64];
            let _: () = msg_send![&*w, setBackgroundColor: &*c];
            let _: () = msg_send![&*w, setHasShadow: false];
            // (above everything, on every desktop, also next to a program that
            // fills the screen; the mouse goes through it)
            let _: () = msg_send![&*w, setLevel: 25isize];
            let _: () = msg_send![&*w, setIgnoresMouseEvents: true];
            let _: () = msg_send![&*w, setCollectionBehavior: (1usize | 16 | 64 | 256)];
            w
        }
    }

    fn front(w: &AnyObject) {
        // SAFETY: as above.
        unsafe {
            let _: () = msg_send![w, orderFrontRegardless];
        }
    }

    impl Marks {
        /// (Points are as large on every screen.)
        pub fn show(part: Option<Part>, _big: f32) -> Option<Marks> {
            let screens = crate::system::screens();
            let p = places(part, &screens, false, 1.0);
            if p.frame.is_empty() && p.timer.is_none() {
                return None;
            }
            let high = screens.iter().find(|s| s.primary).map_or(0, |s| s.area.1 + s.area.3 as i32);
            let all: Vec<_> = p.frame.iter().map(|r| window(*r, high, RED)).collect();
            all.iter().for_each(|w| front(w));
            let timer = p.timer.map(|r| {
                let w = window(r, high, [24, 24, 28]);
                // SAFETY: as above.
                let v: Retained<AnyObject> = unsafe { msg_send![class!(NSImageView), new] };
                let _: () = unsafe { msg_send![&*w, setContentView: &*v] };
                (w, v)
            });
            let size = p.timer.map_or(Two(0.0, 0.0), |t| Two(t.2 as f64, t.3 as f64));
            // (sharp on a Retina display)
            let text = TEXT.take();
            Some(Marks { all, timer, draw: Draw { text, scale: p.scale * 2 }, size, shown: None, since: Instant::now() })
        }

        pub fn tell(&mut self, t: Option<Time>) {
            let (Some(t), Some((w, v))) = (t, &self.timer) else { return };
            if self.shown.is_none_or(|s| s.0 != t) {
                self.since = Instant::now();
            }
            let now = (t, self.since.elapsed().as_millis() < 500);
            if self.shown == Some(now) {
                return;
            }
            let Some(png) = self.draw.timer(now.0, now.1).and_then(|p| p.encode_png().ok()) else { return };
            // SAFETY: documented calls, on the main thread; the bytes are
            // copied.
            unsafe {
                let d: Retained<AnyObject> = msg_send![class!(NSData), dataWithBytes: png.as_ptr().cast::<std::ffi::c_void>(), length: png.len()];
                let i: Allocated<AnyObject> = msg_send![class!(NSImage), alloc];
                let i: Option<Retained<AnyObject>> = msg_send![i, initWithData: &*d];
                let Some(i) = i else { return };
                let _: () = msg_send![&*i, setSize: self.size];
                let _: () = msg_send![&**v, setImage: &*i];
            }
            if self.shown.is_none() {
                front(w);
            }
            self.shown = Some(now);
        }
    }

    thread_local! {
        /// The fonts, from one recording to the next: reading them takes a
        /// moment, and this is the window's thread.
        static TEXT: std::cell::RefCell<crate::render::TextEngine> = Default::default();
    }

    impl Drop for Marks {
        fn drop(&mut self) {
            TEXT.set(std::mem::take(&mut self.draw.text));
            for w in self.all.iter().chain(self.timer.iter().map(|t| &t.0)) {
                // SAFETY: as above.
                let _: () = unsafe { msg_send![&**w, close] };
            }
        }
    }
}
#[cfg(target_os = "macos")]
pub use mac::Marks;

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(area: Part, primary: bool) -> Screen {
        Screen { name: String::new(), area, primary }
    }

    /// Nothing of it ever lies in what is recorded, whatever that is, unless
    /// Windows keeps it out.
    #[test]
    fn nothing_is_in_the_picture() {
        let one = vec![screen((0, 0, 1920, 1080), true)];
        let two = vec![screen((0, 0, 1920, 1080), true), screen((1920, -200, 2560, 1440), false)];
        let parts = [(400, 300, 640, 480), (0, 0, 1280, 720), (0, 0, 1920, 1080), (0, 0, 1920, 1000), (100, 0, 800, 1080), (1920, -200, 2560, 1440), (1800, 100, 600, 400), (1279, 359, 641, 721), (-50, -50, 300, 300)];
        for s in [&one, &two] {
            for p in parts {
                let got = places(Some(p), s, false, 1.0);
                assert!(got.frame.iter().chain(&got.timer).all(|r| !meet(*r, p)), "{p:?}: {got:?}");
                assert!(got.timer.is_none_or(|t| s.iter().any(|s| within(t, s.area))), "{p:?}: {got:?}");
                assert!(places(Some(p), s, true, 1.0).timer.is_some());
            }
            assert_eq!(places(None, s, false, 1.0), Places { scale: 1, ..Default::default() });
            assert!(places(None, s, true, 1.0).timer.is_some());
        }
        // around an area, with the time above it
        let got = places(Some((400, 300, 640, 480)), &one, false, 1.0);
        assert_eq!((got.frame.len(), got.timer), (4, Some((394, 262, 92, 28))));
        // at the left edge, with room only below it
        let small = [screen((0, 0, 1440, 900), true)];
        assert_eq!(places(Some((0, 0, 1440, 800)), &small, false, 1.0).timer, Some((0, 810, 92, 28)));
        // typed half outside the screen: what is recorded has the frame
        for typed in [(-50, 100, 400, 320), (1300, 700, 400, 320), (-50, -50, 300, 300), (5000, 5000, 640, 480), (-900, 0, 640, 480)] {
            let real = crate::record::on_the_desktop(typed, &small);
            assert!(within(real, small[0].area) && real.2 >= 16 && real.3 >= 16, "{typed:?}: {real:?}");
            let got = places(Some(real), &small, false, 1.0);
            assert!(got.frame.len() == 4 && got.frame.iter().chain(&got.timer).all(|r| !meet(*r, real)), "{typed:?}: {got:?}");
        }
        assert_eq!(crate::record::on_the_desktop((-50, 100, 400, 320), &small), (0, 100, 350, 320));
        assert_eq!(crate::record::on_the_desktop((5000, 5000, 640, 480), &small), (800, 420, 640, 480));
        // the whole of one screen: no frame, and the time on the other
        let got = places(Some((0, 0, 1920, 1080)), &two, false, 1.0);
        assert!(got.frame.is_empty() && got.timer.is_some_and(|t| t.0 > 1920));
        assert_eq!(places(Some((0, 0, 1920, 1080)), &one, false, 1.0).timer, None);
        // large screens: twice the size
        assert_eq!(places(Some((400, 300, 640, 480)), &[screen((0, 0, 3840, 2160), true)], false, 1.0).scale, 2);
        assert_eq!([1.0, 1.25, 1.5, 2.0, 3.0].map(|big| places(Some((400, 300, 640, 480)), &one, false, big).scale), [1, 2, 2, 2, 3]);
    }

    #[test]
    fn the_time_is_drawn() {
        let mut d = Draw { text: Default::default(), scale: 1 };
        let white = |p: &Pixmap| p.pixels().iter().filter(|p| p.red() > 150 && p.blue() > 150).count();
        let red = |p: &Pixmap| p.pixels().iter().filter(|p| p.red() > 200 && p.blue() < 80 && p.green() < 80).count();
        let mut t = Time { secs: 754, paused: false };
        let on = d.timer(t, true).unwrap();
        let off = d.timer(t, false).unwrap();
        assert!(white(&on) > 50 && red(&on) > 60 && red(&off) == 0 && white(&off) > 50, "{} {} {}", white(&on), red(&on), white(&off));
        // an hour and more fits, too
        t.secs = 3 * 3600 + 754;
        let long = d.timer(t, true).unwrap();
        assert!((0..long.height()).all(|y| long.pixel(long.width() - 2, y).unwrap().red() < 60));
        t.paused = true;
        assert_eq!(red(&d.timer(t, true).unwrap()), 0);
    }
}
