//! Passive Win32 child surface. Activation, z ordering, frame clipping and
//! desktop privacy always belong to the existing TodoCardWindow host.
use super::{
    access, forget,
    input::{self, Editor, Press},
    model::Panel,
    picture::{self, Pictures},
    protect,
    view::{Screen, View},
    Bridge,
};
use crate::{
    data::{fonts, wide},
    graphics::Canvas,
    window::{motion, text_scale},
};
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{LibraryLoader::GetModuleHandleW, Threading::*},
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
};

const FRAME: u32 = WM_APP + 0x550;
const TIMER_FRAME: usize = 0x4d5401;
const TIMER_FEEDBACK: usize = 0x4d5402;
pub(super) const TIMER_TIP: usize = 0x4d5403;
const TIMER_THUMB: usize = 0x4d5404;
pub(super) const INPUT: u32 = WM_APP + 0x551;
pub(super) const FOCUS: u32 = WM_APP + 0x552;
pub(super) const COMPOSE: u32 = WM_APP + 0x553;

// A one-shot wakeup at the display period. Idle and hidden instances never poll.
struct FrameClock {
    timer: HANDLE,
    wait: HANDLE,
    next: Option<Instant>,
    period: Duration,
    armed: bool,
}
unsafe extern "system" fn wake(context: *mut c_void, _timeout: BOOLEAN) {
    PostMessageW(context as HWND, FRAME, 0, 0);
}
impl FrameClock {
    fn new(hwnd: HWND) -> Self {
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
            Self {
                timer,
                wait,
                next: None,
                period: crate::window::display_period(hwnd, false),
                armed: false,
            }
        }
    }
    fn schedule(&mut self, hwnd: HWND, origin: Instant) {
        if self.armed {
            return;
        }
        let next = self.next.get_or_insert(origin + self.period);
        while *next <= origin {
            *next += self.period;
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
    fn cancel(&mut self, hwnd: HWND) {
        unsafe {
            if self.armed && !self.timer.is_null() {
                CancelWaitableTimer(self.timer);
            }
            KillTimer(hwnd, TIMER_FRAME);
            self.armed = false;
            self.next = None;
        }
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

pub(super) struct Host {
    pub window: HWND,
    pub parent: HWND,
    pub canvas: Canvas,
    pub panel: Panel,
    pub view: View,
    pub pictures: Pictures,
    pub scale: f32,
    pub bridge: Bridge,
    pub want_focus: bool,
    pub editor: Editor,
    pub pressed: Option<Press>,
    pub last_mouse: Option<(f32, f32)>,
    pub rehover: bool,
    pub ime_end: Option<Instant>,
    clock: FrameClock,
    pub(super) screen: Screen,
}
impl Drop for Host {
    fn drop(&mut self) {
        self.stop();
        self.editor.destroy();
    }
}
unsafe extern "system" fn procedure(window: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    let result: Option<isize> = protect(|| {
        if msg == WM_NCDESTROY {
            forget(window);
            return None;
        }
        if msg == WM_CTLCOLOREDIT || msg == WM_CTLCOLORSTATIC {
            return input::edit_color(lp as HWND, wp as HDC);
        }
        if msg == WM_ERASEBKGND {
            return Some(1);
        }
        access(window, |host| host.message(msg, wp, lp)).flatten()
    });
    result.unwrap_or_else(|| DefWindowProcW(window, msg, wp, lp))
}
impl Host {
    pub fn attach(parent: HWND) -> Option<Self> {
        unsafe {
            if IsWindow(parent) == 0 {
                return None;
            }
            let instance = GetModuleHandleW(null());
            let name = wide("Mori.Rust.Today");
            let class = WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: instance,
                lpszClassName: name.as_ptr(),
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                ..std::mem::zeroed()
            };
            if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return None;
            }
            let mut rc: RECT = std::mem::zeroed();
            if GetClientRect(parent, &mut rc) == 0 {
                return None;
            }
            let (w, h) = (rc.right.max(1), rc.bottom.max(1));
            let scale = GetDpiForWindow(parent).max(96) as f32 / 96.;
            let screen = Screen {
                w: w as f32 / scale,
                h: h as f32 / scale,
                scale: text_scale(),
                motion: motion(),
            };
            let canvas = Canvas::panel(w, h, scale, &fonts()).ok()?;
            canvas.start(0xffffff);
            if !canvas.finish() {
                return None;
            }
            let window = CreateWindowExW(
                0,
                name.as_ptr(),
                wide("今日待办").as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_CLIPCHILDREN,
                0,
                0,
                w,
                h,
                parent,
                null_mut(),
                instance,
                null(),
            );
            if window.is_null() {
                return None;
            }
            Some(Self {
                window,
                parent,
                canvas,
                panel: Panel::default(),
                view: View::default(),
                pictures: Pictures::default(),
                bridge: Bridge::default(),
                scale,
                want_focus: false,
                editor: Editor::default(),
                pressed: None,
                last_mouse: None,
                rehover: false,
                ime_end: None,
                clock: FrameClock::new(window),
                screen,
            })
        }
    }
    pub fn invalidate(&self) {
        if self.panel.card.visible {
            unsafe {
                InvalidateRect(self.window, null(), 0);
            }
        }
    }
    pub fn stop(&mut self) {
        self.clock.cancel(self.window);
        self.want_focus = false;
        self.ime_end = None;
        self.pressed = None;
        self.last_mouse = None;
        self.rehover = false;
        unsafe {
            KillTimer(self.window, TIMER_FEEDBACK);
            KillTimer(self.window, TIMER_THUMB);
            KillTimer(self.window, TIMER_TIP);
        }
    }
    pub fn reveal_thumb(&mut self) {
        if self.panel.card.island && self.panel.max_y > 0. {
            self.panel.scrolling = unsafe { SetTimer(self.window, TIMER_THUMB, 600, None) != 0 };
        }
    }
    pub fn feedback_timer(&self) {
        unsafe {
            SetTimer(self.window, TIMER_FEEDBACK, 2810, None);
        }
    }
    #[cfg(test)]
    pub(super) fn fixture_screen(&mut self, dpi: i32) {
        let scale = dpi as f32 / 96.;
        let (w, h) = self.canvas.size();
        self.canvas = Canvas::panel(w, h, scale, &fonts()).unwrap();
        self.scale = scale;
        self.screen = Screen {
            w: w as f32 / scale,
            h: h as f32 / scale,
            scale: 1.,
            motion: false,
        };
        self.view.changed(&self.panel.card);
        self.pictures.reset_surface(&self.canvas);
    }
    fn refresh_screen(&mut self) {
        let scale = (unsafe { GetDpiForWindow(self.window) }.max(96) as f32 / 96.).max(1.);
        let mut rc: RECT = unsafe { std::mem::zeroed() };
        if unsafe { GetClientRect(self.window, &mut rc) } == 0 {
            return;
        }
        let (w, h) = (rc.right, rc.bottom);
        if !(1..=8192).contains(&w) || !(1..=5000).contains(&h) {
            return;
        }
        self.screen.scale = text_scale();
        self.screen.motion = motion();
        let (cw, ch) = self.canvas.size();
        // Keep one backing store throughout a resize. The HWND clips the
        // blit, so shrinking never recreates fonts, layouts or thumbnails.
        let reserve = if self.view.resizing() {
            h.max(((self.panel.preferred.clamp(0, 610) as f32) * scale).ceil() as i32)
        } else {
            h
        };
        if cw != w || self.scale != scale || ch < h || (ch != h && !self.view.resizing()) {
            if let Ok(canvas) = Canvas::panel(w, reserve, scale, &fonts()) {
                self.editor.clear_overlay();
                self.canvas = canvas;
                self.scale = scale;
                self.screen.w = w as f32 / scale;
                self.screen.h = h as f32 / scale;
                // Text layouts use DIPs. View::paint already remeasures
                // changes in width and text scale. Height alone is harmless.
                self.pictures.reset_surface(&self.canvas);
            }
        } else {
            self.screen.h = h as f32 / scale;
        }
        self.invalidate();
    }
    fn paint_back(&mut self) {
        if !self.panel.card.visible {
            return;
        }
        let start = Instant::now();
        let preferred = self.panel.preferred;
        self.view.paint(
            &mut self.canvas,
            &mut self.panel,
            &self.pictures,
            self.screen,
        );
        if std::mem::take(&mut self.rehover) && self.pressed.is_none() {
            if let Some((x, y)) = self.last_mouse {
                self.hover(x, y);
            }
        }
        if self.panel.card.island {
            self.editor.sync(
                self.window,
                &self.panel,
                &self.view,
                &self.canvas,
                self.scale,
                self.screen.scale,
            );
            if self.panel.preferred > 0 && preferred != self.panel.preferred {
                self.send("preferredHeight",serde_json::json!({"height":self.panel.preferred,"revision":self.panel.card.revision}),None);
            }
            self.request_pictures();
        }
        if self.screen.motion && self.view.anim.playing {
            self.clock.schedule(self.window, start)
        } else if self.clock.armed {
            self.clock.cancel(self.window)
        } else {
            self.clock.next = None;
        }
    }
    fn paint(&mut self) {
        unsafe {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(self.window, &mut ps);
            if !dc.is_null() {
                self.paint_back();
                self.canvas.blit(dc);
                self.editor.refresh();
            }
            EndPaint(self.window, &ps);
        }
    }
    pub fn repaint(&mut self) {
        if !self.panel.card.visible {
            return;
        }
        self.paint_back();
        unsafe {
            let dc = GetDC(self.window);
            if !dc.is_null() {
                self.canvas.blit(dc);
                ReleaseDC(self.window, dc);
            }
        }
        self.editor.refresh();
    }
    fn message(&mut self, msg: u32, wp: usize, lp: isize) -> Option<isize> {
        unsafe {
            match msg {
                WM_PAINT => self.paint(),
                WM_PRINTCLIENT if wp != 0 => {
                    self.canvas.blit(wp as HDC);
                    if self.panel.card.island
                        && !self.panel.composing
                        && !self.panel.text.is_empty()
                    {
                        self.editor.print_line(wp as HDC);
                    }
                    return Some(1);
                }
                WM_SIZE
                | WM_DPICHANGED_AFTERPARENT
                | WM_THEMECHANGED
                | WM_SETTINGCHANGE
                | WM_DISPLAYCHANGE => {
                    if matches!(msg, WM_DISPLAYCHANGE | WM_DPICHANGED_AFTERPARENT) {
                        self.clock.period =
                            crate::window::display_period(self.window, msg == WM_DISPLAYCHANGE);
                        self.clock.next = None;
                    }
                    self.refresh_screen()
                }
                WM_GETDLGCODE => {
                    return Some((DLGC_WANTALLKEYS | DLGC_WANTARROWS | DLGC_WANTTAB) as isize)
                }
                FRAME => {
                    self.clock.armed = false;
                    self.invalidate()
                }
                WM_TIMER if wp == TIMER_FRAME => {
                    KillTimer(self.window, TIMER_FRAME);
                    self.clock.armed = false;
                    self.invalidate();
                }
                WM_TIMER if wp == TIMER_THUMB => {
                    KillTimer(self.window, TIMER_THUMB);
                    self.panel.scrolling = false;
                    self.invalidate();
                }
                WM_TIMER if wp == TIMER_FEEDBACK => {
                    KillTimer(self.window, TIMER_FEEDBACK);
                    self.expire();
                }
                picture::DECODED => {
                    self.pictures.collect(self.window, &self.canvas);
                    self.invalidate();
                }
                _ if !self.panel.card.visible => return None,
                _ => return self.interact(msg, wp, lp),
            }
            Some(0)
        }
    }
}
