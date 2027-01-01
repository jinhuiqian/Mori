//! Main workspace non-client frame. The UI thread owns the frame and the
//! embedded view. Win32 can synchronously re-enter while capturing or resizing.
use std::{
    cell::Cell,
    ffi::c_void,
    mem::{size_of, zeroed},
    ptr::null_mut,
    rc::Rc,
};
use windows_sys::Win32::{
    Foundation::{E_NOTIMPL, HWND, POINT, RECT, SIZE},
    Graphics::{Dwm::*, Gdi::*},
    UI::{
        HiDpi::*,
        Input::KeyboardAndMouse::*,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};

/// For ordinary opaque popups let the compositor own the antialiased edge.
/// Older Windows builds fall back to the same radius as before.
pub(crate) unsafe fn popup_corners(w: HWND, width: i32, height: i32, diameter: i32) {
    let value = DWMWCP_ROUND as u32;
    if DwmSetWindowAttribute(
        w,
        DWMWA_WINDOW_CORNER_PREFERENCE as u32,
        (&value as *const u32).cast(),
        size_of::<u32>() as u32,
    ) >= 0
    {
        return;
    }
    let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, diameter, diameter);
    if !region.is_null() && SetWindowRgn(w, region, 0) == 0 {
        DeleteObject(region);
    }
}
const SUBCLASS: usize = 0x4c434852;
pub(crate) const HEIGHT: i64 = 32;
pub(crate) const BUTTON: i64 = 46;

fn hit(p: POINT, size: SIZE, dpi: u32, zoomed: bool, edge_x: i32, edge_y: i32) -> u32 {
    if p.x < 0 || p.y < 0 || p.x >= size.cx || p.y >= size.cy {
        return HTNOWHERE;
    }
    if !zoomed {
        let left = p.x < edge_x;
        let right = p.x >= size.cx.saturating_sub(edge_x);
        let top = p.y < edge_y;
        let bottom = p.y >= size.cy.saturating_sub(edge_y);
        match (left, right, top, bottom) {
            (true, _, true, _) => return HTTOPLEFT,
            (_, true, true, _) => return HTTOPRIGHT,
            (true, _, _, true) => return HTBOTTOMLEFT,
            (_, true, _, true) => return HTBOTTOMRIGHT,
            (true, _, _, _) => return HTLEFT,
            (_, true, _, _) => return HTRIGHT,
            (_, _, true, _) => return HTTOP,
            (_, _, _, true) => return HTBOTTOM,
            _ => {}
        }
    }
    // Compare unrounded DIP edges at fractional scales so the entire hit
    // interval always matches the caption painted by the current workspace.
    if i64::from(p.y) * 96 >= HEIGHT * i64::from(dpi) {
        return HTCLIENT;
    }
    let gap = i64::from(size.cx - p.x) * 96;
    let button = BUTTON * i64::from(dpi);
    if gap <= button {
        HTCLOSE
    } else if gap <= button * 2 {
        HTMAXBUTTON
    } else if gap <= button * 3 {
        HTMINBUTTON
    } else {
        HTCAPTION
    }
}

#[no_mangle]
pub extern "C" fn mori_chrome_hit(
    p: POINT,
    sz: SIZE,
    dpi: u32,
    maximized: i32,
    x: i32,
    y: i32,
) -> isize {
    hit(p, sz, dpi, maximized != 0, x, y) as isize
}

fn button(code: usize) -> i32 {
    match code as u32 {
        HTMINBUTTON => 1,
        HTMAXBUTTON => 2,
        HTCLOSE => 3,
        _ => 0,
    }
}

fn coords(lp: isize) -> POINT {
    POINT {
        x: lp as i16 as i32,
        y: (lp >> 16) as i16 as i32,
    }
}

type Suspended = unsafe extern "C" fn(*mut c_void) -> i32;
type Changed = unsafe extern "C" fn(*mut c_void, i32, i32, i32);

struct Frame {
    window: HWND,
    view: HWND,
    context: Cell<*mut c_void>,
    suspended: Suspended,
    changed: Changed,
    corners: Cell<i32>,
    hover: Cell<i32>,
    pressed: Cell<i32>,
    last: Cell<Option<(bool, i32, bool)>>,
}

impl Frame {
    fn enabled(&self) -> bool {
        let host = self.context.get();
        !host.is_null() && unsafe { (self.suspended)(host) == 0 }
    }

    unsafe fn publish(&self) {
        let host = self.context.get();
        if host.is_null() {
            return;
        }
        let state = (
            IsZoomed(self.window) != 0,
            self.hover.get(),
            self.pressed.get() != 0,
        );
        if self.last.replace(Some(state)) != Some(state) {
            (self.changed)(host, state.0 as i32, state.1, state.2 as i32);
        }
    }

    unsafe fn corners(&self, square: bool) {
        let pref: u32 = if square { 1 } else { 2 };
        self.corners.set(DwmSetWindowAttribute(
            self.window,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&pref as *const u32).cast(),
            size_of::<u32>() as u32,
        ));
    }

    unsafe fn apply(&self) {
        self.corners(false);
        SetWindowPos(
            self.window,
            null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        self.publish();
    }

    unsafe fn command(&self, id: u32) {
        if !self.enabled() {
            return;
        }
        if id == SC_CLOSE {
            PostMessageW(self.window, WM_CLOSE, 0, 0);
        } else {
            PostMessageW(self.window, WM_SYSCOMMAND, id as usize, 0);
        }
    }

    unsafe fn hit_at(&self, mut pt: POINT) -> u32 {
        let mut rc: RECT = zeroed();
        ScreenToClient(self.window, &mut pt);
        GetClientRect(self.window, &mut rc);
        let dpi = GetDpiForWindow(self.window);
        let pad = GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
        hit(
            pt,
            SIZE {
                cx: rc.right,
                cy: rc.bottom,
            },
            dpi,
            IsZoomed(self.window) != 0,
            GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) + pad,
            GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) + pad,
        )
    }

    unsafe fn message(&self, msg: u32, wp: usize, lp: isize) -> Option<isize> {
        let hwnd = self.window;
        if msg == WM_STYLECHANGED && wp as i32 == GWL_STYLE && lp != 0 {
            // Capture temporarily takes over the workspace as a square popup.
            let style = (*(lp as *const STYLESTRUCT)).styleNew;
            self.corners(style & WS_CAPTION != WS_CAPTION);
        }
        if !self.enabled() {
            if self.hover.get() != 0 || self.pressed.get() != 0 {
                self.hover.set(0);
                self.pressed.set(0);
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
                self.publish();
            }
            return None;
        }
        match msg {
            WM_NCCALCSIZE => {
                if wp != 0 && IsZoomed(hwnd) != 0 && lp != 0 {
                    let area = lp as *mut NCCALCSIZE_PARAMS;
                    if let Some(info) =
                        monitor(MonitorFromRect(&(*area).rgrc[0], MONITOR_DEFAULTTONEAREST))
                    {
                        (*area).rgrc[0] = info.rcWork;
                    }
                }
                Some(0)
            }
            WM_GETMINMAXINFO if lp != 0 => {
                if let Some(m) = monitor(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)) {
                    let dpi = GetDpiForWindow(hwnd) as i64;
                    let work = m.rcWork;
                    let info = &mut *(lp as *mut MINMAXINFO);
                    info.ptMaxPosition = POINT {
                        x: work.left - m.rcMonitor.left,
                        y: work.top - m.rcMonitor.top,
                    };
                    info.ptMaxSize = POINT {
                        x: work.right - work.left,
                        y: work.bottom - work.top,
                    };
                    info.ptMinTrackSize = POINT {
                        x: (((420 * dpi + 48) / 96) as i32).min((work.right - work.left).max(1)),
                        y: (((360 * dpi + 48) / 96) as i32).min((work.bottom - work.top).max(1)),
                    };
                }
                Some(0)
            }
            WM_NCHITTEST => Some(self.hit_at(coords(lp)) as isize),
            WM_NCMOUSEMOVE => {
                let next = button(wp);
                if self.hover.replace(next) != next {
                    self.publish();
                }
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE | TME_NONCLIENT,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut track);
                // Let the system display Snap Layouts for HTMAXBUTTON.
                let mut result = 0;
                if DwmDefWindowProc(hwnd, msg, wp, lp, &mut result) == 0 {
                    result = DefWindowProcW(hwnd, msg, wp, lp);
                }
                Some(result)
            }
            WM_NCMOUSELEAVE if self.pressed.get() == 0 => {
                self.hover.set(0);
                self.publish();
                None
            }
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if button(wp) != 0 => {
                self.pressed.set(button(wp));
                self.hover.set(button(wp));
                SetCapture(hwnd);
                self.publish();
                Some(0)
            }
            WM_MOUSEMOVE | WM_LBUTTONUP | WM_NCLBUTTONUP if self.pressed.get() != 0 => {
                let mut p = coords(lp);
                if msg != WM_NCLBUTTONUP {
                    ClientToScreen(hwnd, &mut p);
                }
                let target = button(self.hit_at(p) as usize);
                self.hover.set(target);
                if msg == WM_MOUSEMOVE {
                    self.publish();
                    return Some(0);
                }
                let pressed = self.pressed.replace(0);
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
                self.publish();
                if target == pressed {
                    self.command(match pressed {
                        1 => SC_MINIMIZE,
                        3 => SC_CLOSE,
                        _ if IsZoomed(hwnd) != 0 => SC_RESTORE,
                        _ => SC_MAXIMIZE,
                    });
                }
                Some(0)
            }
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                if self.pressed.replace(0) != 0 {
                    self.publish();
                }
                None
            }
            WM_SIZE | WM_WINDOWPOSCHANGED | WM_ACTIVATE => {
                self.publish();
                None
            }
            _ => None,
        }
    }
}

unsafe fn monitor(handle: HMONITOR) -> Option<MONITORINFO> {
    let mut m: MONITORINFO = zeroed();
    m.cbSize = size_of::<MONITORINFO>() as u32;
    (GetMonitorInfoW(handle, &mut m) != 0).then_some(m)
}

// Coordinates are physical pixels and may be negative on either axis.
// A transient empty work area is common during docking and resume.
pub(crate) fn fit_work_area(rect: RECT, work: RECT) -> Option<RECT> {
    let w = (rect.right - rect.left).min(work.right - work.left);
    let h = (rect.bottom - rect.top).min(work.bottom - work.top);
    if w <= 0 || h <= 0 {
        return None;
    }
    let left = rect.left.clamp(work.left, work.right - w);
    let top = rect.top.clamp(work.top, work.bottom - h);
    Some(RECT {
        left,
        top,
        right: left + w,
        bottom: top + h,
    })
}
pub(crate) unsafe fn nearest_work(rect: &RECT) -> Option<RECT> {
    let b = monitor(MonitorFromRect(rect, MONITOR_DEFAULTTONEAREST))?.rcWork;
    (b.right > b.left && b.bottom > b.top).then_some(b)
}
pub(crate) unsafe fn recover_window(w: HWND) {
    if w.is_null() || IsIconic(w) != 0 || IsZoomed(w) != 0 {
        return;
    }
    let mut old = zeroed();
    if GetWindowRect(w, &mut old) == 0 {
        return;
    }
    let Some(work) = nearest_work(&old) else {
        return;
    };
    let Some(next) = fit_work_area(old, work) else {
        return;
    };
    if [old.left, old.top, old.right, old.bottom] == [next.left, next.top, next.right, next.bottom]
    {
        return;
    }
    // Preserve deliberate spans across live monitors. The caption corners
    // must actually be accessible, not behind a relocated taskbar.
    let corner = |x| {
        let pt = POINT { x, y: old.top };
        monitor(MonitorFromPoint(pt, MONITOR_DEFAULTTONULL))
            .filter(|m| PtInRect(&m.rcWork, pt) != 0)
            .map(|m| (m.rcMonitor.left, m.rcMonitor.top))
    };
    if old.bottom - old.top <= work.bottom - work.top
        && matches!((corner(old.left),corner(old.right-1)),(Some(a),Some(b)) if a!=b)
    {
        return;
    }
    SetWindowPos(
        w,
        null_mut(),
        next.left,
        next.top,
        next.right - next.left,
        next.bottom - next.top,
        SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER,
    );
}
#[test]
fn unplugging_a_monitor_preserves_size_until_the_work_area_is_smaller() {
    let area = RECT {
        left: -1600,
        top: -900,
        right: 0,
        bottom: -40,
    };
    let old = RECT {
        left: 2240,
        top: 64,
        right: 3440,
        bottom: 864,
    };
    let moved = fit_work_area(old, area).unwrap();
    assert_eq!(
        [moved.left, moved.top, moved.right, moved.bottom],
        [-1200, -840, 0, -40]
    );
    let tiny = RECT {
        left: 56,
        top: 0,
        right: 800,
        bottom: 560,
    };
    let fit = fit_work_area(moved, tiny).unwrap();
    assert_eq!(
        [fit.left, fit.top, fit.right, fit.bottom],
        [56, 0, 800, 560]
    );
    assert!(fit_work_area(old, RECT { right: 56, ..tiny }).is_none());
}

// The C++ host holds a strong reference. Keep the frame alive if dispatch
// destroys the host or synchronously publishes a new view state.
unsafe fn borrow(raw: *const c_void) -> Rc<Frame> {
    let ptr = raw.cast::<Frame>();
    Rc::increment_strong_count(ptr);
    Rc::from_raw(ptr)
}

unsafe extern "system" fn view_proc(
    hwnd: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    _id: usize,
    data: usize,
) -> isize {
    if msg == WM_NCHITTEST && data != 0 {
        let frame = borrow(data as *const c_void);
        if frame.enabled() {
            let code = frame.hit_at(coords(lp));
            if code != HTCLIENT && code != HTNOWHERE {
                return HTTRANSPARENT as isize;
            }
        }
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}

#[no_mangle]
pub unsafe extern "C" fn mori_chrome_create(
    window: HWND,
    view: HWND,
    host: *mut c_void,
    suspended: Suspended,
    changed: Changed,
) -> *const c_void {
    let raw = Rc::into_raw(Rc::new(Frame {
        window,
        view,
        context: Cell::new(host),
        suspended,
        changed,
        corners: Cell::new(E_NOTIMPL),
        hover: Cell::new(0),
        pressed: Cell::new(0),
        last: Cell::new(None),
    }));
    if !view.is_null() {
        SetWindowSubclass(view, Some(view_proc), SUBCLASS, raw as usize);
    }
    raw.cast()
}

#[no_mangle]
pub unsafe extern "C" fn mori_chrome_drop(raw: *const c_void) {
    let frame = Rc::from_raw(raw.cast::<Frame>());
    frame.context.set(null_mut());
    if !frame.view.is_null() {
        RemoveWindowSubclass(frame.view, Some(view_proc), SUBCLASS);
    }
}

#[no_mangle]
pub unsafe extern "C" fn mori_chrome_apply(raw: *const c_void) {
    borrow(raw).apply();
}
#[no_mangle]
pub unsafe extern "C" fn mori_chrome_corner_result(raw: *const c_void) -> i32 {
    borrow(raw).corners.get()
}
#[no_mangle]
pub unsafe extern "C" fn mori_chrome_command(raw: *const c_void, cmd: u32) {
    borrow(raw).command(cmd);
}
#[no_mangle]
pub unsafe extern "C" fn mori_chrome_message(
    raw: *const c_void,
    msg: u32,
    wp: usize,
    lp: isize,
    out: *mut isize,
) -> i32 {
    if let Some(r) = borrow(raw).message(msg, wp, lp) {
        *out = r;
        1
    } else {
        0
    }
}
