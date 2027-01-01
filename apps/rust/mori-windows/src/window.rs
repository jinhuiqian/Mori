//! Native Win32 client attached to the desktop host's existing popup.
//! There is a single desktop launcher per UI thread. The host owns the HWND,
//! authorization, material and focus handoff. Rust owns the view, native EDIT
//! controls, hit testing, animations and asynchronous view-model state.
use crate::{
    codec,
    data::{self, wide},
    graphics::{Canvas, Palette},
    launcher::{Packet, Session},
    model::Model,
    ui::{Act, Page, View},
};
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{LibraryLoader::GetModuleHandleW, Threading::*},
    UI::{
        Controls::{
            EM_GETFIRSTVISIBLELINE, EM_GETSEL, EM_LIMITTEXT, EM_SETMARGINS, EM_SETREADONLY,
            EM_SETSEL, WM_MOUSELEAVE,
        },
        HiDpi::*,
        Input::KeyboardAndMouse::*,
        Shell::{DefSubclassProc, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};
pub const REQUESTS: u32 = WM_APP + 0x520;
const KEY: u32 = WM_APP + 0x524;
const COMPOSE: u32 = WM_APP + 0x525;
pub(crate) const FRAME: u32 = WM_APP + 0x526;
#[cfg(test)]
mod input_tests;
const TIMER_TIP: usize = 0x524c01;
const TIMER_EXPIRE: usize = 0x524c02;
pub const TIMER_SEARCH: usize = 0x524c03;
const TIMER_DRAG: usize = 0x524c04;
pub(crate) const TIMER_FRAME: usize = 0x524c05;

#[derive(Clone, Copy, Default)]
struct EditSurface {
    dc: HDC,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    overlay: bool,
    control: HWND,
    stops: Option<[i32; 65]>,
    brush: HBRUSH,
    bg: u32,
    ink: u32,
}
thread_local! {
 static HOST:RefCell<Option<Host>> = const{RefCell::new(None)};
 static EDIT_LAYER:Cell<EditSurface>=Cell::new(EditSurface::default());
 static HANDLED_RETURN:Cell<HWND>=const{Cell::new(null_mut())};
}
fn bgr(c: u32) -> u32 {
    (c & 255) << 16 | (c & 0xff00) | (c >> 16 & 255)
}
fn points(value: isize, scale: f32) -> (f32, f32) {
    (
        (value as i16) as f32 / scale,
        ((value >> 16) as i16) as f32 / scale,
    )
}
fn caption(control: HWND) -> String {
    unsafe {
        let size = GetWindowTextLengthW(control).clamp(0, 20000);
        let mut data = vec![0u16; size as usize + 1];
        let n = GetWindowTextW(control, data.as_mut_ptr(), size + 1);
        String::from_utf16_lossy(&data[..n.max(0) as usize])
    }
}
fn obtain<T>(f: impl FnOnce(&mut Host) -> T) -> Option<T> {
    HOST.with(|h| {
        let mut root = h.try_borrow_mut().ok()?;
        root.as_mut().map(f)
    })
}
impl EditSurface {
    unsafe fn shown(&self, w: HWND) -> bool {
        w == self.control
            && self.overlay
            && !self.dc.is_null()
            && SendMessageW(w, EM_GETFIRSTVISIBLELINE, 0, 0) == 0
    }
    fn edge(&self, i: usize) -> Option<i32> {
        self.stops
            .as_ref()?
            .get(i)
            .copied()
            .filter(|v| *v >= 0 && *v < self.w)
    }
    /// Translate just the pointer coordinate. Selection, undo, word
    /// navigation, and accessibility remain owned by the standard EDIT.
    unsafe fn pointer(&self, w: HWND, lp: isize) -> isize {
        use windows_sys::Win32::UI::Controls::EM_POSFROMCHAR;
        let x = lp as i16 as i32;
        let Some(positions) = self.stops.as_ref() else {
            return lp;
        };
        if x < 0 || x >= self.w || !self.shown(w) {
            return lp;
        }
        let count = GetWindowTextLengthW(w) as usize;
        if count == 0 || self.edge(count).is_none() {
            return lp;
        }
        let Some((index, _)) = positions[..=count]
            .iter()
            .enumerate()
            .filter(|(_, n)| **n >= 0)
            .min_by_key(|(_, n)| (**n - x).abs())
        else {
            return lp;
        };
        let px = if index == count {
            self.w - 1
        } else {
            SendMessageW(w, EM_POSFROMCHAR, index, 0) as i16 as i32
        };
        if px < 0 || px >= self.w {
            return lp;
        }
        (lp & !0xffff) | px as isize
    }
    unsafe fn align(&self, w: HWND) {
        if self.stops.is_none() || GetFocus() != w || !self.shown(w) {
            return;
        }
        let range = SendMessageW(w, EM_GETSEL, 0, 0) as u32;
        if range & 0xffff != range >> 16 {
            return;
        }
        let Some(x) = self.edge((range & 0xffff) as usize) else {
            return;
        };
        let mut pos = POINT { x: 0, y: 0 };
        if GetCaretPos(&mut pos) != 0 && pos.x != x {
            SetCaretPos(x, pos.y);
        }
    }
    unsafe fn draw(&self, w: HWND) -> bool {
        if !self.shown(w) {
            return false;
        }
        let selection = SendMessageW(w, EM_GETSEL, 0, 0) as u32;
        let (start, end) = ((selection & 0xffff) as usize, (selection >> 16) as usize);
        let fill = if start != end && GetFocus() == w {
            let (Some(x), Some(last)) = (self.edge(start), self.edge(end)) else {
                return false;
            };
            if x >= last {
                return false;
            }
            let Ok(mut tint) = crate::graphics::Buffer::alloc(1, 1) else {
                return false;
            };
            // Premultiplied DIB in BGRA, constant alpha applied on blit.
            tint.pixels().copy_from_slice(&[0xdf, 0x68, 0x2d, 0xff]);
            Some((tint, x, last - x))
        } else {
            None
        };
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(w, &mut ps);
        if !dc.is_null() {
            BitBlt(dc, 0, 0, self.w, self.h, self.dc, self.x, self.y, SRCCOPY);
            if let Some((tint, x, width)) = fill {
                GdiAlphaBlend(
                    dc,
                    x,
                    0,
                    width,
                    self.h,
                    tint.dc,
                    0,
                    0,
                    1,
                    1,
                    BLENDFUNCTION {
                        BlendOp: AC_SRC_OVER as u8,
                        BlendFlags: 0,
                        SourceConstantAlpha: 58,
                        AlphaFormat: 0,
                    },
                );
            }
        }
        EndPaint(w, &ps);
        self.align(w);
        true
    }
}
unsafe extern "system" fn input_proc(
    w: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    _state: usize,
) -> LRESULT {
    match msg {
        WM_KEYDOWN => {
            let handled = SendMessageW(GetParent(w), KEY, wp, lp) != 0;
            // TranslateMessage may already have queued a CR. Choosing a
            // language by keyboard must not also edit the source.
            HANDLED_RETURN.set(if handled && wp == VK_RETURN as usize {
                w
            } else {
                null_mut()
            });
            if handled {
                return 0;
            }
        }
        WM_CHAR if matches!(wp, 9 | 13 | 27) => {
            if wp != 13
                || HANDLED_RETURN.replace(null_mut()) == w
                || GetKeyState(VK_CONTROL as i32) < 0
                || !obtain(|h| h.view.page == Page::Translate || h.view.url_index.is_some())
                    .unwrap_or(false)
            {
                return 0;
            }
        }
        WM_IME_STARTCOMPOSITION => {
            let mut layer = EDIT_LAYER.get();
            layer.overlay = false;
            layer.stops = None;
            EDIT_LAYER.set(layer);
            SendMessageW(GetParent(w), COMPOSE, 1, 0);
        }
        WM_IME_ENDCOMPOSITION => {
            let result = DefSubclassProc(w, msg, wp, lp);
            SendMessageW(GetParent(w), COMPOSE, 0, 0);
            return result;
        }
        WM_MOUSEWHEEL => {
            let single = GetWindowLongW(w, GWL_STYLE) & ES_MULTILINE == 0;
            if single || obtain(|h| h.view.url_index.is_some()).unwrap_or(false) {
                let mut si: SCROLLINFO = std::mem::zeroed();
                si.cbSize = std::mem::size_of::<SCROLLINFO>() as u32;
                si.fMask = SIF_RANGE | SIF_PAGE | SIF_POS;
                let inner = !single
                    && GetScrollInfo(w, SB_VERT, &mut si) != 0
                    && si.nPage > 0
                    && if (wp >> 16) as i16 > 0 {
                        si.nPos > si.nMin
                    } else {
                        si.nPos + si.nPage as i32 <= si.nMax
                    };
                if !inner {
                    return SendMessageW(GetParent(w), msg, wp, lp);
                }
            }
        }
        WM_PAINT if EDIT_LAYER.get().draw(w) => return 0,
        WM_ERASEBKGND if EDIT_LAYER.get().shown(w) => return 1,
        _ => {}
    }
    let mouse = matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP)
        || msg == WM_MOUSEMOVE && wp & 1 != 0;
    let mapped = if mouse {
        EDIT_LAYER.get().pointer(w, lp)
    } else {
        lp
    };
    let result = DefSubclassProc(w, msg, wp, mapped);
    if mouse || matches!(msg, WM_KEYDOWN | WM_SETFOCUS | WM_KILLFOCUS | EM_SETSEL) {
        let layer = EDIT_LAYER.get();
        if !layer.control.is_null() && layer.control == w && layer.stops.is_some() {
            layer.align(w);
            InvalidateRect(w, null(), 0);
        }
    }
    result
}
pub fn motion() -> bool {
    let mut enabled = 1i32;
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            (&mut enabled as *mut i32).cast(),
            0,
        );
        enabled != 0
    }
}
pub fn text_scale() -> f32 {
    use windows_sys::Win32::System::Registry::*;
    let mut n = 100u32;
    let mut len = 4;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(r"Software\Microsoft\Accessibility").as_ptr(),
            wide("TextScaleFactor").as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut n as *mut u32).cast(),
            &mut len,
        );
    }
    (n as f32 / 100.).clamp(1., 2.25)
}

thread_local! {
    static WHEEL_LINES:Cell<Option<u32>>=const {Cell::new(None)};
}
pub(crate) fn refresh_wheel_lines() {
    WHEEL_LINES.set(None);
}
// Use the user's Windows wheel setting. Keep fractional touchpad deltas,
// and leave one visible row on short lists so the reader keeps their place.
pub(crate) fn list_wheel(notches: f32, usual: f32, viewport: f32) -> f32 {
    let lines = WHEEL_LINES.get().unwrap_or_else(|| {
        let mut value = 3u32;
        unsafe {
            SystemParametersInfoW(
                SPI_GETWHEELSCROLLLINES,
                0,
                (&mut value as *mut u32).cast(),
                0,
            );
        }
        WHEEL_LINES.set(Some(value));
        value
    });
    wheel_offset(notches, usual, viewport, lines)
}
#[test]
fn wheel_respects_windows_and_keeps_fractional_steps() {
    assert_eq!(wheel_offset(-0.25, 108., 400., 3), -27.);
    assert_eq!(wheel_offset(1., 108., 400., 1), 36.);
    assert_eq!(wheel_offset(1., 108., 400., 0), 0.);
    assert_eq!(wheel_offset(1., 108., 400., u32::MAX), 364.);
    assert_eq!(wheel_offset(1., 108., 80., 20), 44.);
}
fn wheel_offset(notches: f32, usual: f32, viewport: f32, lines: u32) -> f32 {
    if lines == 0 || !notches.is_finite() {
        return 0.;
    }
    let page = if viewport > 0. {
        (viewport - usual / 3.).max(viewport * 0.5)
    } else {
        usual
    };
    let step = if lines == u32::MAX {
        page
    } else {
        (usual * lines as f32 / 3.).min(page)
    };
    notches * step
}
unsafe fn make_edit(w: HWND, multi: bool) -> HWND {
    let style = WS_CHILD
        | WS_TABSTOP
        | if multi {
            (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32 | WS_VSCROLL
        } else {
            ES_AUTOHSCROLL as u32
        };
    let edit = CreateWindowExW(
        0,
        wide("EDIT").as_ptr(),
        null(),
        style,
        0,
        0,
        2,
        2,
        w,
        if multi {
            2usize as HMENU
        } else {
            1usize as HMENU
        },
        GetModuleHandleW(null()),
        null(),
    );
    if !edit.is_null() {
        SendMessageW(edit, EM_SETMARGINS, 3, 0);
        SendMessageW(edit, EM_LIMITTEXT, if multi { 5000 } else { 1024 }, 0);
        SetWindowSubclass(edit, Some(input_proc), 1, 0);
    }
    edit
}

// GetDeviceCaps(VREFRESH) can describe the primary output even on a
// different screen. Query the window's display only on creation, a
// monitor transition, or a system notification, never per paint.
thread_local! {
    static LAST_DISPLAY: Cell<Option<(usize,Duration)>>=const {Cell::new(None)};
}
pub(crate) fn display_period(hwnd: HWND, refresh: bool) -> Duration {
    unsafe {
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if !refresh {
            if let Some((_, period)) = LAST_DISPLAY.get().filter(|(id, _)| *id == monitor as usize)
            {
                return period;
            }
        }
        let mut info: MONITORINFOEXW = std::mem::zeroed();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        let mut mode: DEVMODEW = std::mem::zeroed();
        mode.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
        let hz = if GetMonitorInfoW(monitor, &mut info.monitorInfo) != 0
            && EnumDisplaySettingsW(info.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) != 0
            && (24..=540).contains(&mode.dmDisplayFrequency)
        {
            mode.dmDisplayFrequency
        } else {
            let dc = GetDC(hwnd);
            let value = GetDeviceCaps(dc, VREFRESH as i32);
            ReleaseDC(hwnd, dc);
            if (24..=540).contains(&value) {
                value as u32
            } else {
                60
            }
        };
        let period = Duration::from_secs_f64(1. / hz as f64);
        LAST_DISPLAY.set(Some((monitor as usize, period)));
        period
    }
}

// A one-shot wakeup at the display period. Idle and hidden instances never poll.
pub(crate) struct FrameClock {
    timer: HANDLE,
    wait: HANDLE,
    initialized: bool,
    next: Option<Instant>,
    period: Duration,
    deadline: Option<Instant>,
    armed: bool,
}
unsafe extern "system" fn wake(context: *mut c_void, _timeout: BOOLEAN) {
    PostMessageW(context as HWND, FRAME, 0, 0);
}
impl FrameClock {
    pub(crate) fn period(&self) -> Duration {
        self.period
    }
    pub(crate) fn new(hwnd: HWND) -> Self {
        Self {
            timer: null_mut(),
            wait: null_mut(),
            initialized: false,
            next: None,
            period: display_period(hwnd, false),
            deadline: None,
            armed: false,
        }
    }
    pub(crate) fn refresh_period(&mut self, hwnd: HWND, force: bool) {
        let period = display_period(hwnd, force);
        if period != self.period {
            self.period = period;
            // A one-shot GIF has its own deadline. Keep it armed.
            self.next = None;
        }
    }
    pub(crate) fn schedule(&mut self, hwnd: HWND, origin: Instant) {
        self.schedule_at_least(hwnd, origin, Duration::ZERO)
    }
    pub(crate) fn schedule_at_least(&mut self, hwnd: HWND, origin: Instant, interval: Duration) {
        let period = self.period.max(interval);
        if self.armed {
            // An input animation preempts a later one-shot GIF deadline.
            if self.deadline.is_some_and(|t| t > origin + period) {
                self.cancel(hwnd);
            } else {
                return;
            }
        }
        self.deadline = None;
        // Reserve a deadline once, even if the wait fires a fraction early.
        // Rebase after a long stall rather than walking every missed refresh.
        let mut next = self.next.unwrap_or(origin + period);
        if next <= origin {
            next += period;
            if next <= origin {
                next = origin + period;
            }
        } else if next > origin + period + period / 2 {
            next = origin + period;
        }
        self.next = Some(next + period);
        self.arm(hwnd, next);
    }
    pub(crate) fn schedule_once(&mut self, hwnd: HWND, at: Instant) {
        if self.armed {
            if self
                .deadline
                .is_some_and(|v| v <= at + Duration::from_millis(1))
            {
                return;
            }
            self.cancel(hwnd);
        }
        self.next = None;
        self.deadline = Some(at);
        self.arm(hwnd, at);
    }
    // Most short launcher visits need no animation deadline. Register a
    // wait only once an animation actually runs, before computing the delay.
    fn initialize_wait(&mut self, hwnd: HWND) {
        unsafe {
            let mut timer = CreateWaitableTimerExW(
                null(),
                null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            );
            if timer.is_null() {
                timer = CreateWaitableTimerExW(null(), null(), 0, TIMER_ALL_ACCESS);
            }
            let mut wait = null_mut();
            if !timer.is_null()
                && RegisterWaitForSingleObject(
                    &mut wait,
                    timer,
                    Some(wake),
                    hwnd,
                    INFINITE,
                    WT_EXECUTEINWAITTHREAD,
                ) == 0
            {
                CloseHandle(timer);
                timer = null_mut();
                wait = null_mut();
            }
            self.timer = timer;
            self.wait = wait;
            self.initialized = true;
        }
    }
    fn arm(&mut self, hwnd: HWND, next: Instant) {
        if !self.initialized {
            self.initialize_wait(hwnd);
        }
        let wait = next.saturating_duration_since(Instant::now());
        let due = -((wait.as_nanos() / 100).max(1) as i64);
        unsafe {
            if self.timer.is_null() || SetWaitableTimer(self.timer, &due, 0, None, null(), 0) == 0 {
                SetTimer(hwnd, TIMER_FRAME, wait.as_millis().max(1) as u32, None);
            }
        }
        self.armed = true;
    }
    pub(crate) fn consumed(&mut self) {
        self.armed = false;
    }
    // When a late notification arrives after cancel, do not reschedule an
    // idle window. Every owner of this clock obeys the same one-shot gate.
    pub(crate) fn take_pending(&mut self) -> bool {
        std::mem::take(&mut self.armed)
    }
    pub(crate) fn cancel(&mut self, hwnd: HWND) {
        unsafe {
            if self.armed {
                if !self.timer.is_null() {
                    CancelWaitableTimer(self.timer);
                }
                KillTimer(hwnd, TIMER_FRAME);
            }
            self.armed = false;
            self.deadline = None;
            self.next = None;
        }
    }
}
#[test]
fn pointer_animation_preempts_a_long_gif_deadline() {
    unsafe {
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            windows_sys::core::w!("STATIC"),
            null(),
            WS_POPUP,
            0,
            0,
            10,
            10,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!hwnd.is_null());
        {
            let mut c = FrameClock::new(hwnd);
            assert!(!c.initialized && c.timer.is_null() && c.wait.is_null());
            let now = Instant::now();
            c.schedule_once(hwnd, now + Duration::from_millis(160));
            assert!(c.initialized && c.armed && c.deadline.is_some());
            c.schedule(hwnd, now);
            assert!(c.armed && c.deadline.is_none() && c.next.is_some());
            c.cancel(hwnd);
            assert!(!c.take_pending() && c.next.is_none());
        }
        DestroyWindow(hwnd);
    }
}
impl Drop for FrameClock {
    fn drop(&mut self) {
        unsafe {
            if !self.wait.is_null() {
                UnregisterWaitEx(self.wait, INVALID_HANDLE_VALUE);
            }
            if !self.timer.is_null() {
                CloseHandle(self.timer);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Press {
    act: Act,
    x: f32,
    y: f32,
    dragged: bool,
}
// A fresh native input control and a fresh model for every presentation.
// Only a cleared, bounded off-screen rendering target may be reused.
pub(crate) struct SpareFrame {
    surface: Canvas,
    scale: f32,
}
#[cfg(test)]
impl SpareFrame {
    pub(crate) fn neutral(&mut self) -> bool {
        self.surface.neutral_frame()
    }
}
pub struct LauncherSurface(Option<Canvas>);
impl std::ops::Deref for LauncherSurface {
    type Target = Canvas;
    fn deref(&self) -> &Canvas {
        self.0.as_ref().expect("live launcher surface")
    }
}
impl std::ops::DerefMut for LauncherSurface {
    fn deref_mut(&mut self) -> &mut Canvas {
        self.0.as_mut().expect("live launcher surface")
    }
}

pub struct Host {
    pub hwnd: HWND,
    pub view: View,
    pub gfx: LauncherSurface,
    pub session: Session,
    pub focus_order: Option<Act>,
    reveal_url: bool,
    pub ime_until: Option<Instant>,
    edit: HWND,
    access: crate::accessible::Field,
    primary: HWND,
    secondary: HWND,
    scale: f32,
    font: HFONT,
    font_size: i32,
    edit_limit: usize,
    stop_key: Option<(u64, u32, u32, u32)>,
    brush: HBRUSH,
    color: u32,
    pressed: Option<Press>,
    last_mouse: Option<(f32, f32)>,
    wheel_dirty: bool,
    drag_page: Option<Act>,
    last_tip: Option<Act>,
    clock: FrameClock,
}
impl Drop for Host {
    fn drop(&mut self) {
        self.access.clear();
        unsafe {
            self.clock.cancel(self.hwnd);
            EDIT_LAYER.set(EditSurface::default());
            for input in [self.primary, self.secondary] {
                if !input.is_null() && IsWindow(input) != 0 && GetParent(input) == self.hwnd {
                    DestroyWindow(input);
                }
            }
            if !self.font.is_null() {
                DeleteObject(self.font);
            }
            if !self.brush.is_null() {
                DeleteObject(self.brush);
            }
        }
    }
}
impl Host {
    fn attach(hwnd: HWND, dark: bool, saved: Option<SpareFrame>) -> Option<Self> {
        unsafe {
            if hwnd.is_null() || IsWindow(hwnd) == 0 {
                return None;
            }
            let mut bounds: RECT = std::mem::zeroed();
            if GetClientRect(hwnd, &mut bounds) == 0 {
                return None;
            }
            let (w, h) = (bounds.right, bounds.bottom);
            if !(200..=8192).contains(&w) || !(120..=5000).contains(&h) {
                return None;
            }
            let scale = (GetDpiForWindow(hwnd).max(96) as f32) / 96.;
            let gfx = match saved {
                Some(previous) if previous.scale == scale && previous.surface.size() == (w, h) => {
                    previous.surface
                }
                _ => Canvas::new(w, h, scale, &data::fonts()).ok()?,
            };
            let mut view = View::new(Model::new(), vec![], dark);
            view.text_scale = text_scale();
            view.reduce_motion = !motion();
            view.size(w as f32 / scale, h as f32 / scale);
            let primary = make_edit(hwnd, false);
            if primary.is_null() {
                return None;
            }
            Some(Self {
                hwnd,
                view,
                gfx: LauncherSurface(Some(gfx)),
                session: Session::default(),
                focus_order: None,
                reveal_url: false,
                ime_until: None,
                primary,
                edit: primary,
                access: Default::default(),
                secondary: null_mut(),
                scale,
                font: null_mut(),
                font_size: 0,
                edit_limit: 0,
                stop_key: None,
                brush: null_mut(),
                color: 0,
                pressed: None,
                last_mouse: None,
                wheel_dirty: false,
                drag_page: None,
                last_tip: None,
                clock: FrameClock::new(hwnd),
            })
        }
    }
    pub fn cancel_interaction(&mut self) {
        self.ime_until = None;
        self.view.bar.reset();
        self.reveal_url = false;
        self.wheel_dirty = false;
        self.focus_order = None;
        self.last_mouse = None;
        self.pressed = None;
        self.last_tip = None;
        self.drag_page = None;
        self.view.drag = None;
        self.view.tip = None;
        self.view.hovered = Act::None;
        unsafe {
            if GetCapture() == self.hwnd {
                ReleaseCapture();
            }
            for id in [TIMER_DRAG, TIMER_SEARCH, TIMER_TIP, TIMER_EXPIRE] {
                KillTimer(self.hwnd, id);
            }
        }
        self.clock.cancel(self.hwnd);
    }
    pub fn replace_rows<T>(&mut self, update: impl FnOnce(&mut Model) -> T) -> T {
        // Numeric row slots can move while an asynchronous file result is in
        // flight. Keep a live gesture only on the same ID AND service identity.
        let id = |i: usize| {
            self.view
                .model
                .items
                .get(i)
                .map(|e| (e.id.clone(), e.server_id.clone(), e.source.clone()))
        };
        let menu = self.view.menu.take();
        let anchor = menu.as_ref().and_then(|m| m.target).and_then(id);
        let pressed = self.pressed.take();
        let held = pressed.and_then(|p| match p.act {
            Act::Open(i)
            | Act::Complete(i)
            | Act::Copy(i)
            | Act::Pin(i)
            | Act::Paste(i)
            | Act::Unhide(i) => id(i),
            _ => None,
        });
        let result = update(&mut self.view.model);
        let model = &self.view.model;
        let resolve = |(key, server_id, src): &(String, String, crate::model::Source)| {
            model.map.get(key).copied().filter(|&i| {
                let entry = &model.items[i];
                entry.source == *src
                    && entry.server_id == *server_id
                    && (model.rows.contains(&i)
                        || (!model.searching() && model.cell(i).is_some())
                        || (self.view.hidden && model.prefs.hidden.contains(key)))
            })
        };
        let next_anchor = anchor.as_ref().and_then(resolve);
        let next_press = held.as_ref().and_then(resolve);
        let mut ended = false;
        if let Some(menu) = menu {
            if menu.target.is_none() {
                self.view.menu = Some(menu);
            } else if let Some(i) = next_anchor {
                self.view.request_menu(Some(i), menu.x, menu.y);
                if let Some(new) = &mut self.view.menu {
                    if new
                        .rows
                        .iter()
                        .map(|v| &v.1)
                        .eq(menu.rows.iter().map(|v| &v.1))
                    {
                        new.start = menu.start;
                        new.hot = menu.hot;
                    } else {
                        ended = true;
                    }
                } else {
                    ended = true;
                }
            } else {
                ended = true;
            }
        }
        if !ended {
            if let Some(mut p) = pressed {
                if let Some(i) = next_press {
                    p.act = match p.act {
                        Act::Open(_) => Act::Open(i),
                        Act::Copy(_) => Act::Copy(i),
                        Act::Pin(_) => Act::Pin(i),
                        Act::Paste(_) => Act::Paste(i),
                        Act::Complete(_) => Act::Complete(i),
                        Act::Unhide(_) => Act::Unhide(i),
                        a => a,
                    };
                    self.pressed = Some(p);
                } else if held.is_none() {
                    self.pressed = Some(p)
                }
            }
        }
        if let (Some((_, x, y)), Some(i)) = (self.view.drag, next_press) {
            self.view.drag = Some((i, x, y));
        } else {
            self.view.drag = None;
            self.drag_page = None;
        }
        self.view.tween = Default::default();
        self.view.tip = None;
        self.view.hovered = Act::None;
        // A catalog or file reply can arrive between mouse down and up.
        // Invalidate row identities without dropping the fixed brand target.
        self.view.hits.retain(|h| {
            matches!(
                h.a,
                Act::Home | Act::Back | Act::Focus | Act::Clear | Act::Envs | Act::Hidden
            )
        });
        self.focus_order = None;
        if ended {
            self.view.menu = None;
            if self.session.active && self.view.page == Page::Main {
                unsafe {
                    ShowWindow(self.primary, SW_SHOWNOACTIVATE);
                    if GetActiveWindow() == self.hwnd {
                        SetFocus(self.primary);
                    }
                }
            }
        }
        result
    }
    pub fn clear_controls(&mut self) {
        self.access.clear();
        unsafe {
            for w in [self.primary, self.secondary] {
                if !w.is_null() {
                    SetWindowTextW(w, wide("").as_ptr());
                    ShowWindow(w, SW_HIDE);
                }
            }
            self.edit = self.primary;
            self.font_size = 0;
            self.edit_limit = 0;
            self.stop_key = None;
            self.view.url_index = None;
            EDIT_LAYER.set(EditSurface::default());
        }
    }
    pub fn set_text(&self, t: &str) {
        unsafe {
            SetWindowTextW(self.edit, wide(t).as_ptr());
            SendMessageW(self.edit, EM_SETSEL, usize::MAX, -1);
        }
    }
    // Windows may assign focus to the top level *after* the EDIT has been
    // shown (notably when a global shortcut crosses input queues).
    pub(crate) unsafe fn restore_query_focus(&self) {
        if self.session.standalone
            && self.session.active
            && self.session.visible
            && self.view.page == Page::Main
            && self.view.menu.is_none()
            && !self.view.hidden
            && !self.view.composing
            && self.focus_order.is_none()
            && !self.primary.is_null()
            && self.edit == self.primary
            && GetActiveWindow() == self.hwnd
            && IsWindowVisible(self.primary) != 0
        {
            let focused = GetFocus();
            if focused.is_null() || focused == self.hwnd {
                SetFocus(self.primary);
            }
        }
    }
    pub fn focus(&self) {
        unsafe {
            // Delayed catalog, layout and editor callbacks may arrive after
            // the user clicked a different window. Only the opening shortcut
            // owns activation. WM_ACTIVATE restores the edit once active.
            if self.session.standalone && GetActiveWindow() != self.hwnd {
                return;
            }
            if self.view.menu.is_some() || self.view.hidden || self.view.page == Page::Environments
            {
                SetFocus(self.hwnd);
            } else if !self.edit.is_null() {
                SetFocus(self.edit);
            }
        }
    }
    pub fn prompt(&mut self, msg: impl Into<String>) {
        self.view.notice(msg);
        unsafe {
            SetTimer(self.hwnd, TIMER_EXPIRE, 2250, None);
        }
        self.invalidate();
    }
    fn edit_text(&self) -> &str {
        if let Some(i) = self.view.url_index {
            if let Some((p, _)) = self.view.env_apps.get(i) {
                return p.extra.as_deref().unwrap_or("");
            }
        }
        self.view.text()
    }
    pub fn changed(&mut self) {
        if !self.session.active || self.view.composing && self.view.page == Page::Main {
            return;
        }
        let t = caption(self.edit);
        if self.edit_text() == t {
            return;
        }
        self.focus_order = None;
        self.view.status.clear();
        self.view.retry = false;
        if let Some(i) = self.view.url_index {
            if let Some((p, _)) = self.view.env_apps.get_mut(i) {
                p.extra = Some(t);
                self.reveal_url = true;
            }
        } else {
            match self.view.page {
                Page::Main => {
                    self.query(t, false);
                    // The selected result changes before the next WM_PAINT.
                    self.describe_input(self.view.menu.is_none() && !self.view.hidden);
                }
                Page::Editing => self.view.edit_name = t,
                Page::Translate => self.view.translation = t,
                Page::Environments => {}
            }
        }
        self.invalidate();
    }
    pub fn end_url(&mut self) {
        if self.view.url_index.is_none() {
            return;
        }
        self.changed();
        self.view.url_index = None;
        self.sync_page();
    }
    pub fn focus_address(&mut self, index: usize, range: (usize, usize)) {
        self.start_url(index);
        if self.view.url_index == Some(index) {
            unsafe {
                SendMessageW(self.edit, EM_SETSEL, range.0, range.1 as isize);
                SendMessageW(
                    self.edit,
                    windows_sys::Win32::UI::Controls::EM_SCROLLCARET,
                    0,
                    0,
                );
            }
        }
    }
    pub fn start_url(&mut self, index: usize) {
        if self.view.url_index == Some(index) {
            self.reveal_url = true;
            self.paint_back();
            self.focus();
            return;
        }
        self.end_url();
        let Some((pos, true)) = self.view.env_apps.get_mut(index) else {
            return;
        };
        pos.expanded = true;
        pos.extra.get_or_insert_with(String::new);
        self.view.url_index = Some(index);
        self.reveal_url = true;
        self.sync_page();
    }
    pub fn sync_page(&mut self) {
        self.paint_back();
        self.set_text(self.edit_text());
        self.present_back();
        self.focus();
    }
    fn resize(&mut self, w: i32, h: i32, dpi: f32) {
        if w < 100 || h < 120 || w > 8192 || h > 5000 {
            return;
        }
        if (w, h) != self.gfx.size() || self.scale != dpi {
            if let Ok(new) = Canvas::new(w, h, dpi, &data::fonts()) {
                EDIT_LAYER.set(EditSurface::default());
                self.gfx = LauncherSurface(Some(new));
                self.scale = dpi;
                self.view.size(w as f32 / dpi, h as f32 / dpi);
                self.view.tween = Default::default();
            }
        }
    }
    fn describe_input(&mut self, shown: bool) {
        use crate::model::{Scope, Source};
        if !shown || !self.session.active || !self.session.visible {
            self.access.clear();
            return;
        }
        let m = &self.view.model;
        let label = match self.view.page {
            _ if self.view.url_index.is_some() => "工作环境网页地址",
            Page::Translate => "待翻译的文字",
            Page::Editing => "工作环境名称",
            Page::Environments => "搜索工作环境",
            Page::Main => match m.scope {
                Scope::Global => "快速启动，搜索应用、命令、文件和收藏",
                Scope::Clipboard => "搜索剪贴板",
                Scope::Todo => "搜索待办",
            },
        };
        let selected = m
            .active
            .filter(|_| self.view.page == Page::Main && m.searching() && !self.view.composing)
            .and_then(|i| m.items.get(i).filter(|e| !e.sensitive).map(|e| (i, e)));
        let Some((i, e)) = selected else {
            self.access.update(self.edit, label, (), String::new);
            return;
        };
        let operation = match &e.source {
            Source::Catalog if e.kind == "environment" => "打开工作环境",
            Source::Catalog if !e.action.is_empty() => "执行",
            Source::Catalog => "打开",
            _ if e.kind == "todo" => "定位",
            _ if e.reveal_only && e.managed => "在收藏夹中显示",
            _ if e.reveal_only => "打开所在位置",
            _ if e.file() => "打开",
            _ => "复制",
        };
        // Never include paths, workspace contents, translations or the query.
        let title = if e.kind == "clipboard" {
            ""
        } else {
            e.name.lines().next().unwrap_or_default()
        };
        let rank = m.rows.iter().position(|v| *v == i);
        self.access.update(
            self.edit,
            label,
            (&e.id, title, rank, m.rows.len(), e.category(), operation),
            || {
                let Some(rank) = rank else {
                    return String::new();
                };
                let short = title
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(72)
                    .collect::<String>();
                format!(
                    "第 {} 项，共 {} 项，{} {}，回车{}",
                    rank + 1,
                    m.rows.len(),
                    e.category(),
                    short,
                    operation
                )
            },
        );
    }
    fn sync_input(&mut self) {
        unsafe {
            let b = if let Some(k) = self.view.url_index {
                self.view.url_boxes.get(&k).copied().unwrap_or_default()
            } else {
                self.view.input
            };
            let visible = self.view.url_index.is_none()
                || (b.y >= 56.
                    && b.y + b.h <= self.view.h - (16. * self.view.text_scale).round() - 14.);
            let should =
                visible && b.w > 0. && b.h > 0. && self.view.menu.is_none() && !self.view.hidden;
            let multi = self.view.page == Page::Translate || self.view.url_index.is_some();
            if multi && self.secondary.is_null() {
                self.secondary = make_edit(self.hwnd, true);
            }
            let control = if multi { self.secondary } else { self.primary };
            if control.is_null() {
                return;
            }
            if self.edit != control {
                ShowWindow(self.edit, SW_HIDE);
                self.edit = control;
                self.font_size = 0;
                self.edit_limit = 0;
                self.stop_key = None;
                EDIT_LAYER.set(EditSurface::default());
            }
            self.describe_input(should);
            let readonly = self.session.busy.is_some()
                && matches!(self.view.page, Page::Translate | Page::Editing);
            if (GetWindowLongW(self.edit, GWL_STYLE) & ES_READONLY != 0) != readonly {
                SendMessageW(self.edit, EM_SETREADONLY, readonly as usize, 0);
            }
            let limit = if self.view.url_index.is_some() {
                16384
            } else {
                match self.view.page {
                    // Leave room to see and shorten an oversized paste. Never
                    // submit just the first 5000 UTF-16 units as the full text.
                    Page::Translate => 20000,
                    Page::Editing => 32,
                    _ => 1024,
                }
            };
            if limit != self.edit_limit {
                SendMessageW(self.edit, EM_LIMITTEXT, limit, 0);
                self.edit_limit = limit;
            }
            let scale = self.scale;
            let em = if self.view.url_index.is_some() {
                13.
            } else if self.view.page == Page::Main {
                17.
            } else {
                16.
            };
            let size = (em * self.view.text_scale * scale).round() as i32;
            if self.font_size != size {
                let f = CreateFontW(
                    -size,
                    0,
                    0,
                    0,
                    400,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as u32,
                    0,
                    0,
                    CLEARTYPE_QUALITY as u32,
                    0,
                    wide("Segoe UI").as_ptr(),
                );
                if !f.is_null() {
                    SendMessageW(self.edit, WM_SETFONT, f as usize, 0);
                    SendMessageW(self.edit, EM_SETMARGINS, 3, 0);
                    if !self.font.is_null() {
                        let other = if multi { self.primary } else { self.secondary };
                        if !other.is_null() {
                            SendMessageW(other, WM_SETFONT, 0, 0);
                        }
                        DeleteObject(self.font);
                    }
                    self.font = f;
                    self.font_size = size;
                }
            }
            let bg = if multi && self.view.url_index.is_none() {
                if self.view.palette.dark {
                    0x1e1e24
                } else {
                    0xf2f5fa
                }
            } else {
                self.view.palette.bg
            };
            if self.brush.is_null() || self.color != bg {
                if !self.brush.is_null() {
                    DeleteObject(self.brush);
                }
                self.brush = CreateSolidBrush(bgr(bg));
                self.color = bg;
            }
            let px = |v: f32| (v * scale).round() as i32;
            let x = px(b.x);
            let font_h = if multi {
                px(b.h)
            } else {
                (size as f32 * 1.31).round() as i32
            };
            let y = if multi {
                px(b.y)
            } else {
                px(b.y + b.h / 2.) - font_h / 2
            };
            let old = EDIT_LAYER.get();
            // A menu, composition or page change invalidates the layer.
            // Reuse only the positions for the same committed query and DPI.
            let key = (should && !multi && !self.view.composing && self.view.page == Page::Main)
                .then_some((
                    self.view.model.generation,
                    b.w.to_bits(),
                    self.view.text_scale.to_bits(),
                    scale.to_bits(),
                ));
            let stops =
                if key.is_some() && self.stop_key == key && old.control == self.edit && old.overlay
                {
                    old.stops
                } else if !multi && !self.view.composing && should {
                    if self.view.page == Page::Editing && !self.view.text().is_empty() {
                        self.gfx.weighted_stops(
                            b,
                            self.view.text(),
                            em * self.view.text_scale,
                            false,
                            600,
                        )
                    } else {
                        self.gfx
                            .input_stops(b, self.view.text(), em * self.view.text_scale)
                    }
                } else {
                    None
                };
            self.stop_key = key;
            let draw = should && (self.edit_text().is_empty() || stops.is_some());
            let layer = EditSurface {
                dc: self.gfx.dc(),
                x,
                y,
                w: px(b.w),
                h: font_h,
                overlay: draw && !self.view.composing,
                control: self.edit,
                stops,
                brush: self.brush,
                bg,
                ink: self.view.palette.ink,
            };
            EDIT_LAYER.set(layer);
            if should {
                if (old.x, old.y, old.w, old.h) != (x, y, layer.w, layer.h)
                    || IsWindowVisible(self.edit) == 0
                {
                    SetWindowPos(
                        self.edit,
                        HWND_TOP,
                        x,
                        y,
                        layer.w,
                        layer.h,
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                }
            } else if IsWindowVisible(self.edit) != 0 {
                if GetFocus() == self.edit {
                    SetFocus(self.hwnd);
                }
                ShowWindow(self.edit, SW_HIDE);
            }
        }
    }
    fn paint_back(&mut self) {
        let now = Instant::now();
        let view = &mut self.view;
        let waiting = self.session.active
            && view.page == Page::Main
            && !view.composing
            && !view.hidden
            && view.model.searching()
            && view.model.rows.is_empty()
            && view.status.is_empty()
            && (view.loading
                || view.pending_files
                || view.model.scope == crate::model::Scope::Global
                    && self.session.waiting_for_favorites(view.model.generation));
        if waiting {
            // One wake-up only. Ordinary local matches skip the waiting
            // message altogether, including while a second source updates.
            view.searching_after
                .get_or_insert(now + Duration::from_millis(180));
        } else {
            view.searching_after = None;
        }
        self.view.draw(&mut self.gfx, now);
        self.wheel_dirty = false;
        let mut scroll = self.view.scroll;
        if std::mem::take(&mut self.reveal_url) {
            if let Some(b) = self
                .view
                .url_index
                .and_then(|k| self.view.url_boxes.get(&k))
            {
                let bottom = self.view.h - (16. * self.view.text_scale).round() - 22.;
                scroll += (b.y + b.h - bottom).max(0.) - (64. - b.y).max(0.);
            }
        }
        scroll = scroll.clamp(0., self.view.max_scroll.max(0.));
        if self.view.scroll != scroll {
            self.view.scroll = scroll;
            self.view.draw(&mut self.gfx, now);
        }
        self.sync_input();
        if self.session.standalone && self.session.active {
            self.visible_icons();
        }
        if self.session.visible && self.view.animating(now) {
            self.clock.schedule(self.hwnd, now);
        } else if let Some(until) = self
            .view
            .searching_after
            .filter(|&t| t > now && self.session.visible)
        {
            self.clock.schedule_once(self.hwnd, until);
        } else if self.clock.deadline.is_some() {
            self.clock.cancel(self.hwnd);
        } else {
            self.clock.next = None;
        }
    }
    pub fn invalidate(&self) {
        if self.session.visible {
            unsafe {
                InvalidateRect(self.hwnd, null(), 0);
            }
        }
    }
    fn refresh_edit(&self) {
        unsafe {
            if IsWindowVisible(self.edit) != 0 {
                InvalidateRect(self.edit, null(), 0);
                UpdateWindow(self.edit);
            }
        }
    }
    fn paint(&mut self) {
        unsafe {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(self.hwnd, &mut ps);
            if !dc.is_null() {
                if self.session.visible {
                    self.paint_back();
                }
                self.gfx.blit(dc);
                self.refresh_edit();
            }
            EndPaint(self.hwnd, &ps);
        }
    }
    pub fn repaint(&mut self) {
        if self.session.visible {
            self.paint_back();
            self.present_back();
        }
    }
    // sync_page already rendered the destination to size the native edit.
    // Setting its text changes the caret, not the painted layout.
    fn present_back(&self) {
        if !self.session.visible {
            return;
        }
        unsafe {
            let dc = GetDC(self.hwnd);
            if !dc.is_null() {
                self.gfx.blit(dc);
                ReleaseDC(self.hwnd, dc);
            }
            self.refresh_edit();
        }
    }
    fn key(&mut self, key: u16, repeat: bool) -> bool {
        if !self.session.active || self.view.composing {
            return false;
        }
        if key == VK_ESCAPE
            && (self.view.drag.is_some() || self.pressed.is_some() || self.view.bar.held())
        {
            self.abort_pointer();
            self.invalidate();
            return true;
        }
        if self.view.url_index.is_some() {
            if key == VK_ESCAPE && self.view.menu.is_none() {
                if !repeat {
                    self.end_url();
                }
                return true;
            }
            if key == VK_RETURN && self.focus_order.is_none() {
                return false;
            }
        }
        if key == VK_RETURN && self.view.drag.is_some() {
            return true;
        }
        if key == VK_RETURN
            && self.view.menu.is_none()
            && !self.view.hidden
            && self.view.input.w > 0.
        {
            // Native multiline EDIT can change without EN_CHANGE (for
            // example through accessibility). Synchronize the buffer before
            // Return, preserving an explicitly focused language control.
            let language = self.focus_order.filter(|a| {
                self.view.page == Page::Translate && matches!(a, Act::Lang(_) | Act::Translate)
            });
            self.changed();
            if language.is_some() {
                self.focus_order = language;
            }
            if self.view.page == Page::Translate && unsafe { GetKeyState(VK_CONTROL as i32) } < 0 {
                if !repeat {
                    self.execute(Act::Translate)
                }
                return true;
            }
        }
        let special =
            unsafe { GetKeyState(VK_CONTROL as i32) < 0 || GetKeyState(VK_MENU as i32) < 0 };
        if special {
            return false;
        }
        if key == VK_ESCAPE {
            if !repeat {
                self.back();
            }
            return true;
        }
        if self.view.menu.is_some() {
            match key {
                VK_UP | VK_DOWN | VK_TAB => {
                    self.view.menu_move(if key == VK_UP { -1 } else { 1 });
                    self.invalidate()
                }
                VK_RETURN if !repeat => {
                    if let Some(n) = self.view.menu.as_ref().and_then(|m| m.hot) {
                        self.execute(Act::MenuItem(n))
                    }
                }
                _ => {}
            }
            return true;
        }
        if key == VK_TAB {
            if !self.view.hidden
                && self.view.page == Page::Main
                && unsafe { GetKeyState(VK_SHIFT as i32) >= 0 }
            {
                if let Some(i) = self.view.model.active {
                    if self.complete_query(i) {
                        return true;
                    }
                }
            }
            let back = unsafe { GetKeyState(VK_SHIFT as i32) < 0 };
            let start = self
                .focus_order
                .or_else(|| self.view.url_index.map(Act::Extra));
            if let Some(hit) = self.view.tab_target(start, back) {
                self.focus_order = Some(hit);
                self.view.hovering(hit, Instant::now());
                self.invalidate();
            }
            return true;
        }
        if key == VK_RETURN {
            if repeat || self.ime_until.is_some_and(|t| Instant::now() < t) {
                return true;
            }
            if let Some(a) = self.focus_order {
                if self.view.hits.iter().any(|h| h.a == a) {
                    self.execute(a);
                } else {
                    self.focus_order = None;
                }
                return true;
            }
            if self.view.hidden {
                return true;
            }
            match self.view.page {
                // The Flutter host authorizes Return separately. The standalone edit already owns this key.
                Page::Main if self.session.standalone => self.submit(),
                Page::Main => {}
                Page::Editing => self.execute(Act::EnvSave),
                Page::Translate => return false,
                _ => {}
            }
            return true;
        }
        if self.view.hidden || self.view.page != Page::Main {
            return false;
        }
        if !self.view.model.searching() {
            if unsafe { GetKeyState(VK_SHIFT as i32) < 0 } {
                return false;
            }
            if matches!(key, VK_LEFT | VK_RIGHT | VK_DOWN | VK_UP) {
                self.focus_order = None;
                let prev = self.view.model.active;
                self.view.model.arrow(
                    if key == VK_LEFT || key == VK_UP {
                        -1
                    } else {
                        1
                    },
                    key == VK_UP || key == VK_DOWN,
                );
                let current = self.view.model.active;
                self.view.model.active = prev;
                if let Some(n) = current {
                    self.view.choose(n, Instant::now());
                    self.view.reveal_selection();
                }
                self.invalidate();
                return true;
            }
            if key == VK_NEXT || key == VK_PRIOR {
                let group = if self.view.model.groups[1].is_empty()
                    || self
                        .view
                        .model
                        .active
                        .and_then(|i| self.view.model.cell(i))
                        .is_some_and(|(g, _)| g == 2)
                {
                    2
                } else {
                    1
                };
                self.execute(Act::Page(group, if key == VK_PRIOR { -1 } else { 1 }));
                return true;
            }
        }
        false
    }
}

impl Host {
    fn abort_pointer(&mut self) {
        self.pressed = None;
        self.view.bar.release();
        self.view.drag = None;
        self.drag_page = None;
        self.last_tip = None;
        self.view.tip = None;
        self.last_mouse = None;
        unsafe {
            KillTimer(self.hwnd, TIMER_DRAG);
            KillTimer(self.hwnd, TIMER_TIP);
            if GetCapture() == self.hwnd {
                ReleaseCapture();
            }
        }
    }
    fn hover(&mut self, x: f32, y: f32) {
        if self.view.bar.held() {
            self.view.move_bar(y);
            self.invalidate();
            return;
        }
        if self.view.bar.hover(x, y) {
            self.invalidate();
        }
        if self.last_mouse == Some((x, y)) {
            return;
        }
        let tip_changed =
            self.last_mouse.and_then(|(a, b)| self.view.tip_at(a, b)) != self.view.tip_at(x, y);
        self.last_mouse = Some((x, y));
        self.focus_order = None;
        let hit = if y < 56. && self.view.menu.is_none() && !self.view.hidden {
            self.view
                .hits
                .iter()
                .find(|p| {
                    matches!(
                        p.a,
                        Act::Focus
                            | Act::Home
                            | Act::Back
                            | Act::Envs
                            | Act::Clear
                            | Act::Complete(_)
                            | Act::Hidden
                            | Act::Record
                            | Act::EnvSave
                    ) && p.b.contains(x, y)
                })
                .map(|v| v.a)
                .unwrap_or(Act::None)
        } else {
            self.view.hit(x, y)
        };
        if let Some(mut down) = self.pressed {
            if let Act::Open(i) = down.act {
                if !down.dragged && (x - down.x).powi(2) + (y - down.y).powi(2) >= 36. {
                    let Some(e) = self.view.model.items.get(i) else {
                        self.pressed = None;
                        return;
                    };
                    if self.view.model.searching() && e.file() && !e.is_directory && !e.reveal_only
                    {
                        self.pressed = None;
                        self.drag_file(i);
                        return;
                    }
                    // A little hand movement on text or an app is still a tap.
                    // Only consume it as a drag when a drag can really begin.
                    if self.view.model.writable
                        && !self.view.model.searching()
                        && !self.view.model.editing
                        && self.view.model.prefs.pinned.contains(&e.id)
                    {
                        down.dragged = true;
                        self.pressed = Some(down);
                    }
                }
                if down.dragged
                    && self.view.model.writable
                    && !self.view.model.searching()
                    && !self.view.model.editing
                    && self
                        .view
                        .model
                        .prefs
                        .pinned
                        .contains(&self.view.model.items[i].id)
                {
                    self.view.drag = Some((i, x, y));
                    self.view.tip = None;
                    if let Act::Page(_, _) = hit {
                        if self.drag_page != Some(hit) {
                            self.drag_page = Some(hit);
                            unsafe {
                                SetTimer(self.hwnd, TIMER_DRAG, 400, None);
                            }
                        }
                    } else {
                        self.drag_page = None;
                    }
                    // The dragged tile keeps its selection until a valid drop.
                    self.invalidate();
                    return;
                }
            }
        }
        if self.view.hovered != hit || tip_changed {
            if self.session.busy.is_none()
                || !matches!(hit, Act::Open(_) | Act::Copy(_) | Act::Paste(_))
            {
                self.view.hovering(hit, Instant::now());
            } else {
                self.view.hovered = hit;
                self.view.tip = None;
            }
            self.last_tip = None;
            unsafe {
                KillTimer(self.hwnd, TIMER_TIP);
            }
            if self.view.tip_at(x, y).is_some() {
                self.last_tip = Some(hit);
                unsafe {
                    SetTimer(self.hwnd, TIMER_TIP, 580, None);
                }
            }
            self.invalidate();
        }
    }
    fn ensure_result_hits(&mut self, y: f32) {
        // A wheel and a press can also arrive together in the hidden-app
        // manager or URL editor, where a stale target may change settings.
        if self.wheel_dirty
            || y >= 56.
                && !self.view.hidden
                && self.view.page == Page::Main
                && self.view.menu.is_none()
                && self.view.model.searching()
                && !self.view.model.rows.is_empty()
                && !self.view.hits.iter().any(|v| matches!(v.a, Act::Open(_)))
        {
            self.paint_back();
        }
    }
    fn left_down(&mut self, x: f32, y: f32) {
        if self.view.composing && self.view.page == Page::Main && y >= 56. {
            return;
        }
        self.ensure_result_hits(y);
        // A wheel scroll or a late result may change the row at a stationary
        // pointer. Treat the actual press as an explicit choice, too.
        if self.view.grab_bar(x, y) {
            self.pressed = None;
            self.last_tip = None;
            self.focus_order = None;
            unsafe {
                KillTimer(self.hwnd, TIMER_TIP);
                SetCapture(self.hwnd);
            }
            self.invalidate();
            return;
        }
        self.hover(x, y);
        let act = self.view.hit(x, y);
        if let Act::Open(i) = act {
            if self.session.busy.is_none() && self.view.model.searching() {
                self.view.choose(i, Instant::now());
            }
        }
        if self.view.url_index.is_some() && !matches!(act, Act::Extra(_)) {
            self.end_url();
        }
        self.view.tip = None;
        self.pressed = Some(Press {
            act,
            x,
            y,
            dragged: false,
        });
        unsafe {
            KillTimer(self.hwnd, TIMER_TIP);
            SetCapture(self.hwnd);
        }
        self.invalidate();
    }
    fn left_up(&mut self, x: f32, y: f32) {
        if self.view.bar.held() {
            self.view.move_bar(y);
            self.view.bar.release();
            self.view.bar.leave();
            self.last_mouse = None;
            unsafe {
                if GetCapture() == self.hwnd {
                    ReleaseCapture();
                }
            }
            self.invalidate();
            return;
        }
        let down = self.pressed.take();
        let drag = self.view.drag.take();
        unsafe {
            ReleaseCapture();
            KillTimer(self.hwnd, TIMER_DRAG);
        }
        self.drag_page = None;
        // A reply between down/up may have refreshed an unchanged item.
        // replace_rows has already checked its stable identity. Refresh the
        // hit map before checking that release still lands on this same item.
        if down.is_some_and(|d| {
            matches!(
                d.act,
                Act::Open(_) | Act::Copy(_) | Act::Paste(_) | Act::Pin(_)
            )
        }) && !self.view.hits.iter().any(|h| matches!(h.a, Act::Open(_)))
        {
            self.paint_back();
        }
        let hit = self.view.hit(x, y);
        if let Some((i, _, _)) = drag {
            if let Act::Open(target) = hit {
                self.move_pin(i, target);
            }
        } else if let Some(down) = down {
            if !down.dragged && down.act == hit {
                self.execute(hit);
            }
        }
        self.invalidate()
    }
    fn right_up(&mut self, x: f32, y: f32) {
        if self.view.composing {
            return;
        }
        if let Some(menu) = self.view.menu.as_ref() {
            if self.pressed.is_some() {
                return;
            }
            if self.view.page == Page::Main
                && self.view.hit(x, y) == Act::CloseOverlay
                && self.session.busy.is_none()
            {
                if let Act::Open(i) | Act::Copy(i) | Act::Paste(i) | Act::Pin(i) =
                    self.view.below_popup(x, y)
                {
                    if menu.target != Some(i) {
                        self.view.model.target(i);
                        self.view.request_menu(Some(i), x, y);
                        self.last_mouse = None;
                        self.focus_order = None;
                        self.repaint();
                        if self.view.menu.is_none() {
                            self.focus()
                        }
                        return;
                    }
                }
            }
            self.back();
            return;
        }
        if self.session.busy.is_some()
            || self.view.hidden
            || self.view.page != Page::Main
            || y < 56.
        {
            return;
        }
        self.ensure_result_hits(y);
        match self.view.hit(x, y) {
            Act::Open(i) | Act::Copy(i) | Act::Paste(i) | Act::Pin(i) => {
                self.view.model.target(i);
                self.view.request_menu(Some(i), x, y);
            }
            Act::None if !self.view.bar.contains(x, y) => self.view.request_menu(None, x, y),
            _ => {}
        }
        self.invalidate()
    }
    fn timer(&mut self, t: usize) {
        unsafe {
            KillTimer(self.hwnd, t);
            match t {
                TIMER_SEARCH => self.search_now(),
                TIMER_FRAME => {
                    self.clock.armed = false;
                    self.invalidate();
                }
                TIMER_DRAG => {
                    if let (Some((i, x, y)), Some(Act::Page(g, d))) =
                        (self.view.drag, self.drag_page.take())
                    {
                        if self.view.model.groups[g].contains(&i) {
                            self.view.model.turn(g, d);
                            self.view.drag = Some((i, x, y));
                            self.invalidate()
                        }
                    }
                }
                TIMER_TIP => {
                    if self.view.drag.is_none() && self.last_tip == Some(self.view.hovered) {
                        if let Some((x, y)) = self.last_mouse {
                            if let Some(tip) = self.view.tip_at(x, y) {
                                self.view.tip = Some((tip.to_owned(), x, y));
                                self.invalidate();
                            }
                        }
                    }
                }
                TIMER_EXPIRE => {
                    if !self.view.retry {
                        self.view.status.clear();
                        self.invalidate()
                    }
                }
                _ => {}
            }
        }
    }
    fn message(&mut self, msg: u32, wp: usize, lp: isize) -> Option<isize> {
        unsafe {
            match msg {
                WM_PAINT => self.paint(),
                WM_ERASEBKGND => return Some(1),
                WM_PRINTCLIENT if wp != 0 => {
                    self.gfx.blit(wp as HDC);
                    return Some(1);
                }
                WM_COMMAND if wp >> 16 == EN_CHANGE as usize && lp == self.edit as isize => {
                    // Invalidate the old coordinates until the next actual
                    // draw. A same-length replacement can change every stop.
                    let mut prev = EDIT_LAYER.get();
                    prev.stops = None;
                    prev.overlay = false;
                    EDIT_LAYER.set(prev);
                    self.changed()
                }
                WM_SIZE if wp != SIZE_MINIMIZED as usize => {
                    self.resize(
                        lp as u16 as i32,
                        (lp >> 16) as u16 as i32,
                        GetDpiForWindow(self.hwnd).max(96) as f32 / 96.,
                    );
                    self.invalidate();
                }
                WM_DISPLAYCHANGE | WM_EXITSIZEMOVE => {
                    self.clock
                        .refresh_period(self.hwnd, msg == WM_DISPLAYCHANGE);
                    return None;
                }
                WM_SETTINGCHANGE | WM_THEMECHANGED => {
                    refresh_wheel_lines();
                    self.view.text_scale = text_scale();
                    self.view.reduce_motion = !motion();
                    self.view.size(self.view.w, self.view.h);
                    self.invalidate();
                    return None;
                }
                FRAME => {
                    self.clock.armed = false;
                    if self.session.active {
                        self.invalidate();
                    }
                }
                WM_TIMER
                    if matches!(
                        wp,
                        TIMER_DRAG | TIMER_TIP | TIMER_SEARCH | TIMER_EXPIRE | TIMER_FRAME
                    ) =>
                {
                    self.timer(wp)
                }
                _ if !self.session.active => return None,
                WM_SETFOCUS if self.session.standalone => {
                    self.restore_query_focus();
                    return None;
                }
                WM_CANCELMODE | WM_CAPTURECHANGED => {
                    self.abort_pointer();
                    self.invalidate();
                    if msg == WM_CANCELMODE {
                        return None;
                    }
                }
                WM_MOUSEMOVE => {
                    let (x, y) = points(lp, self.scale);
                    let mut t = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    };
                    if self.last_mouse.is_none() {
                        TrackMouseEvent(&mut t);
                    }
                    self.hover(x, y);
                }
                WM_LBUTTONDOWN => {
                    let (x, y) = points(lp, self.scale);
                    self.left_down(x, y)
                }
                WM_LBUTTONUP => {
                    let (x, y) = points(lp, self.scale);
                    self.left_up(x, y)
                }
                WM_RBUTTONUP => {
                    let (x, y) = points(lp, self.scale);
                    self.right_up(x, y)
                }
                WM_MOUSELEAVE => {
                    self.view.bar.leave();
                    self.last_mouse = None;
                    self.view.hovered = Act::None;
                    self.view.tip = None;
                    KillTimer(self.hwnd, TIMER_TIP);
                    self.invalidate()
                }
                WM_MOUSEWHEEL => {
                    if self.view.bar.held() || self.view.drag.is_some() || self.pressed.is_some() {
                        return Some(0);
                    }
                    if self.view.menu.is_none() {
                        let wheel = -((wp >> 16) as i16 as f32) / 120.;
                        let delta = list_wheel(wheel, 84., self.view.h - 64.);
                        let (value, limit) = if self.view.hidden {
                            (self.view.hidden_scroll, self.view.offset_max)
                        } else {
                            (self.view.scroll, self.view.max_scroll)
                        };
                        if (value + delta).clamp(0., limit.max(0.)) == value {
                            return Some(0);
                        }
                        // Keep the multiline editor, selection and undo buffer while
                        // scrolling. sync_input clips it out of the fixed bars.
                        if self.view.url_index.is_some() {
                            self.changed();
                        }
                        self.view.tip = None;
                        self.last_tip = None;
                        self.focus_order = None;
                        self.view.hovered = Act::None;
                        KillTimer(self.hwnd, TIMER_TIP);
                        self.last_mouse = None;
                        self.view.scroll_by(delta);
                        self.wheel_dirty = true;
                        self.invalidate();
                    }
                }
                WM_SETCURSOR if lp as u16 == HTCLIENT as u16 => {
                    let hand = !matches!(self.view.hovered, Act::None | Act::Focus);
                    SetCursor(LoadCursorW(
                        null_mut(),
                        if hand { IDC_HAND } else { IDC_ARROW },
                    ));
                    return Some(1);
                }
                KEY => return Some(self.key(wp as u16, lp & (1 << 30) != 0) as isize),
                WM_KEYDOWN => {
                    if !self.key(wp as u16, lp & (1 << 30) != 0) {
                        return None;
                    }
                }
                COMPOSE => {
                    self.view.composing = wp == 1;
                    if self.view.composing && self.view.page == Page::Main {
                        // The edit owns the composition. Leave committed results
                        // alone and never query a half-entered pinyin syllable.
                        self.cancel_interaction();
                    } else {
                        let previous = self.view.model.generation;
                        self.changed();
                        if !self.view.composing {
                            if previous == self.view.model.generation {
                                self.resume_query();
                            }
                            self.ime_until = Some(Instant::now() + Duration::from_millis(48));
                        }
                    }
                    self.invalidate()
                }
                _ => return None,
            }
            Some(0)
        }
    }
    fn event(&mut self, event: u32, presentation: u64, value: &str) -> bool {
        match event {
            0 => self.load_index(false),
            1 => {
                self.session.global_query.clear();
                if self.session.advance(presentation) {
                    self.view.loading = false;
                }
                self.session.visible = true;
                self.session.active = false;
                self.view.reset();
                self.view.can_paste = value.to_owned();
                self.view.retry = false;
                self.set_text("");
                self.gfx.clear_cache();
                // Make the real child EDIT ready while the popup is hidden.
                // The first activation must not wait for the catalog or paint.
                if self.session.standalone {
                    self.view.input = self.view.edit_box();
                    self.sync_input();
                } else {
                    self.repaint();
                }
            }
            2 => {
                self.session.advance(presentation);
                self.clear_session();
            }
            3 => {
                if self.session.advance(presentation) {
                    self.view.loading = false;
                }
                self.session.active = false;
                self.access.clear();
                self.cancel_interaction();
                self.view.menu = None;
                self.view.can_paste.clear();
                self.view.model.generation += 1;
                if self.view.model.scope != crate::model::Scope::Global {
                    self.view.model.scope = crate::model::Scope::Global;
                    self.set_text("");
                    self.query(String::new(), false);
                    self.view.pending_files = false;
                    self.gfx.erase(self.view.palette.bg);
                    self.repaint();
                }
            }
            4 => {
                let resumed = !self.session.active;
                self.session.advance(presentation);
                self.session.active = true;
                self.session.visible = true;
                if resumed {
                    unsafe { self.restore_query_focus() };
                    self.schedule_after_capture();
                }
                // Consume the pending expose in this synchronous draw instead
                // of blitting and then rendering the same grid in WM_PAINT.
                if self.session.standalone && resumed && unsafe { IsWindowVisible(self.hwnd) != 0 }
                {
                    self.invalidate();
                    self.paint();
                } else {
                    self.repaint();
                }
                self.focus();
            }
            5 if self.session.presentation == presentation => self.submit(),
            6 => {
                self.view.palette = Palette::new(value == "dark");
                self.invalidate()
            }
            7 => {
                self.session.abandon_action();
                // Refreshing the search catalog cannot resolve a blocked
                // main-window dialog or a failed environment restore.
                self.view.retry = !self.session.standalone;
                self.prompt(value);
            }
            8 => {
                self.session.presentation = presentation;
                self.session.active = true;
                self.load_index(false);
                self.invalidate()
            }
            9 => self.reject_paste(),
            _ => return false,
        }
        true
    }
}

#[repr(C)]
pub struct Outgoing {
    bytes: *const u8,
    size: usize,
    serial: u64,
    presentation: u64,
    operation: u32,
}
thread_local! {static LAST:RefCell<Option<Packet>>=const{RefCell::new(None)};}
fn protect<T: Default>(f: impl FnOnce() -> T) -> T {
    // Never allow a Rust unwind across a Windows or C++ callback boundary.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_default()
}
fn apply<T: Default>(root: HWND, f: impl FnOnce(&mut Host) -> T) -> T {
    protect(|| {
        obtain(|h| {
            if h.hwnd != root {
                return T::default();
            }
            let result = f(h);
            h.arm();
            result
        })
        .unwrap_or_default()
    })
}
pub(crate) fn native_attach(root: HWND) -> bool {
    apply(root, |h| {
        h.session.standalone = true;
        true
    })
}
pub(crate) unsafe fn native_restore_query(root: HWND) {
    apply(root, |h| h.restore_query_focus());
}
pub(crate) unsafe fn native_display_changed(root: HWND, dpi: u32) {
    // The clamped work area may keep the exact same number of pixels at
    // the new DPI. In that case there is no WM_SIZE to rebuild the DIB.
    apply(root, |h| {
        let mut rect = std::mem::zeroed();
        if GetClientRect(root, &mut rect) != 0 {
            h.resize(rect.right, rect.bottom, dpi.max(96) as f32 / 96.);
            h.clock.refresh_period(root, false);
            h.invalidate();
        }
    });
}
pub(crate) fn native_composing(root: HWND) -> bool {
    apply(root, |h| {
        h.view.composing || h.ime_until.is_some_and(|until| Instant::now() < until)
    })
}
pub(crate) fn native_active(root: HWND, id: u64) -> bool {
    apply(root, |h| {
        h.session.active && (id == 0 || h.session.pending.contains_key(&id))
    })
}
#[cfg(test)]
pub(crate) fn native_test_query(root: HWND) -> (String, u64) {
    apply(root, |h| {
        (h.view.model.query.clone(), h.view.model.generation)
    })
}
#[cfg(test)]
pub(crate) fn native_test_state(root: HWND) -> (HWND, String, usize) {
    obtain(|h| {
        assert_eq!(h.hwnd, root);
        let m = &h.view.model;
        (
            h.primary,
            m.active.map(|i| m.items[i].id.clone()).unwrap_or_default(),
            m.items.len(),
        )
    })
    .unwrap()
}
#[cfg(test)]
pub(crate) fn fixture_translation(root: HWND) -> bool {
    let edit = obtain(|h| {
        h.view.page = Page::Translate;
        h.sync_page();
        h.edit
    })
    .unwrap();
    unsafe {
        use windows_sys::Win32::UI::Controls::EM_REPLACESEL;
        let large = "x".repeat(5001);
        SendMessageW(edit, EM_REPLACESEL, 1, wide(&large).as_ptr() as isize);
        assert_eq!(caption(edit).len(), 5001);
        obtain(|h| {
            h.paint_back();
            assert_eq!(h.view.translation.len(), 5001);
            assert!(!h.view.hits.iter().any(|a| a.a == Act::Translate));
            h.execute(Act::Translate);
            assert!(h.session.busy.is_none());
        })
        .unwrap();
        SetWindowTextW(edit, wide("JP¥14,500").as_ptr());
        obtain(|h| {
            h.paint_back();
            assert_eq!(h.hwnd, root);
            h.focus_order = Some(Act::Lang(2));
        })
        .unwrap();
        SendMessageW(edit, WM_KEYDOWN, VK_RETURN as usize, 1);
        SendMessageW(edit, WM_CHAR, 13, 1);
        assert_eq!(caption(edit), "JP¥14,500");
    }
    obtain(|h| {
        assert_eq!(h.view.language, 2);
        // This desktop is hidden and receives no WM_PAINT between the
        // keyboard commit and the simulated pointer.
        h.paint_back();
        let pt = h
            .view
            .hits
            .iter()
            .find(|v| v.a == Act::Translate)
            .unwrap()
            .b
            .mid();
        h.left_down(pt.0, pt.1);
        h.left_up(pt.0, pt.1);
        h.session.busy.is_some()
    })
    .unwrap()
}
pub(crate) fn native_packet(root: HWND) -> Option<Packet> {
    apply(root, |h| h.session.out.pop_front())
}
pub(crate) fn native_reply(root: HWND, id: u64, answer: serde_json::Value) {
    apply(root, |h| h.reply(id, answer))
}
#[no_mangle]
pub extern "C" fn mori_launcher_create(root: HWND, dark: bool) -> HWND {
    create_with_frame(root, dark, None)
}
pub(crate) fn create_with_frame(root: HWND, dark: bool, saved: Option<SpareFrame>) -> HWND {
    protect(|| {
        HOST.with(|cell| {
            let Ok(mut state) = cell.try_borrow_mut() else {
                return null_mut();
            };
            if state.is_some() {
                return null_mut();
            }
            let Some(mut host) = Host::attach(root, dark, saved) else {
                return null_mut();
            };
            let input = host.primary;
            host.arm();
            *state = Some(host);
            input
        })
    })
}
#[no_mangle]
pub extern "C" fn mori_launcher_destroy(root: HWND) {
    drop(retire(root, false));
}
pub(crate) fn retire(root: HWND, keep: bool) -> Option<SpareFrame> {
    protect(|| {
        let old = HOST.with(|cell| {
            let mut slot = cell.try_borrow_mut().ok()?;
            if slot.as_ref()?.hwnd != root {
                return None;
            }
            slot.take()
        });
        LAST.with(|slot| {
            slot.borrow_mut().take();
        });
        let mut host = old?;
        if !keep || !host.session.standalone {
            return None;
        }
        let (w, h) = host.gfx.size();
        if w as i64 * h as i64 > 1_600_000 {
            return None;
        }
        let mut surface = host.gfx.0.take()?;
        let scale = host.scale;
        let bg = host.view.palette.bg;
        // Retire timers, both edit controls, IME, access nodes, service
        // commands, and the complete view model before caching anything.
        drop(host);
        surface
            .neutralize(bg)
            .then_some(SpareFrame { surface, scale })
    })
}
unsafe fn payload<'a>(p: *const u8, len: usize) -> Option<&'a [u8]> {
    if len == 0 {
        return Some(&[]);
    }
    if p.is_null() || len > 32 * 1024 * 1024 {
        return None;
    }
    Some(std::slice::from_raw_parts(p, len))
}
#[no_mangle]
pub unsafe extern "C" fn mori_launcher_event(
    root: HWND,
    event: u32,
    presentation: u64,
    data: *const u8,
    len: usize,
) -> bool {
    apply(root, |h| {
        let Some(raw) = payload(data, len) else {
            return false;
        };
        h.event(event, presentation, &String::from_utf8_lossy(raw))
    })
}
#[no_mangle]
pub unsafe extern "C" fn mori_launcher_message(
    root: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    out: *mut LRESULT,
) -> bool {
    if out.is_null() {
        return false;
    }
    // EDIT can request these colors synchronously during a paint. Do not
    // re-borrow the parent or trigger the search listener on programmatic changes.
    if msg == WM_CTLCOLOREDIT || msg == WM_CTLCOLORSTATIC {
        let layer = EDIT_LAYER.get();
        if !layer.brush.is_null() {
            let dc = wp as HDC;
            SetTextColor(dc, bgr(layer.ink));
            SetBkColor(dc, bgr(layer.bg));
            *out = layer.brush as isize;
            return true;
        }
    }
    apply(root, |h| {
        if let Some(value) = h.message(msg, wp, lp) {
            *out = value;
            true
        } else {
            false
        }
    })
}
#[no_mangle]
pub extern "C" fn mori_launcher_input(root: HWND) -> u64 {
    protect(|| obtain(|h| if h.hwnd == root { h.session.input() } else { 0 }).unwrap_or(0))
}
#[no_mangle]
pub unsafe extern "C" fn mori_launcher_poll(root: HWND, packet: *mut Outgoing) -> bool {
    if packet.is_null() {
        return false;
    }
    apply(root, |h| {
        LAST.with(|slot| {
            let mut v = slot.borrow_mut();
            *v = h.session.out.pop_front();
            let Some(p) = v.as_ref() else { return false };
            *packet = Outgoing {
                bytes: p.bytes.as_ptr(),
                size: p.bytes.len(),
                serial: p.serial,
                presentation: p.presentation,
                operation: p.op as u32,
            };
            true
        })
    })
}
#[no_mangle]
pub unsafe extern "C" fn mori_launcher_result(root: HWND, id: u64, data: *const u8, len: usize) {
    apply(root, |h| {
        if !h.session.pending.contains_key(&id) {
            return;
        }
        let response = payload(data, len)
            .and_then(codec::decode)
            .unwrap_or_default();
        h.reply(id, response);
    });
}
