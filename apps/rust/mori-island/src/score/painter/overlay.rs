//! Click-through overlay. All presentation and DIB access runs on the taskbar
//! UI thread. The host's existing frame clock and sampler supply observations;
//! the window has no timer, focus path, global input hook or screen capture.
use super::{Expression, Painter, Point};
use crate::{
    bands::Sound,
    layout::Rect,
    performance::{mori_lyrics_delivery, mori_lyrics_focus, Delivery, Performance, VocalFocus},
    placement::mori_lyrics_opacity,
    timeline::Row,
};
use std::ptr::{null, null_mut};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
};

#[repr(C)]
#[derive(Default)]
pub struct Contrast {
    pub(crate) dark: bool,
    pub(crate) initialized: bool,
    pub(crate) split: i32,
    pub(crate) texture: i32,
}

#[no_mangle]
pub extern "C" fn mori_lyrics_contrast(state: &mut Contrast, levels: &[i32; 5]) -> bool {
    let bright = |a: i32, b: i32| a >= 172 && b >= 172;
    let dark = |a: i32, b: i32| (0..=94).contains(&a) && (0..=94).contains(&b);
    let [a, b, _, c, d] = *levels;
    let sides = if bright(a, b) && dark(c, d) {
        -1
    } else if dark(a, b) && bright(c, d) {
        1
    } else {
        0
    };
    let mut valid = [0i32; 5];
    let mut n = 0;
    for &v in levels {
        if v != -1 {
            valid[n] = v;
            n += 1;
        }
    }
    if n < 3 {
        return false;
    }
    valid[..n].sort_unstable();
    let level = (valid[(n - 1) / 2] + valid[n / 2]) / 2;
    if n >= 4 {
        let spread = valid[n - 2] - valid[1];
        state.texture = if sides != 0 {
            1
        } else if spread >= if state.texture == 2 { 100 } else { 134 } {
            2
        } else if spread >= if state.texture != 0 { 40 } else { 62 } {
            1
        } else {
            0
        };
    }
    let before = state.dark;
    if !state.initialized {
        state.dark = level >= 132;
    } else if level >= 155 {
        state.dark = true;
    } else if level <= 108 {
        state.dark = false;
    }
    state.initialized = true;
    let changed = before != state.dark || state.split != sides;
    state.split = sides;
    changed
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => HTTRANSPARENT as isize,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        WM_ERASEBKGND => 1,
        WM_CLOSE => 0,
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

fn create() -> HWND {
    unsafe {
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: instance,
            lpszClassName: w!("MoriDesktopLyrics"),
            ..std::mem::zeroed()
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return null_mut();
        }
        let window = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            wc.lpszClassName,
            w!("Mori 歌词"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if !window.is_null() {
            let off: BOOL = 1;
            DwmSetWindowAttribute(
                window,
                DWMWA_TRANSITIONS_FORCEDISABLED as u32,
                (&off as *const BOOL).cast(),
                4,
            );
            SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE);
        }
        window
    }
}

#[repr(C)]
pub struct Present {
    pub(crate) now_ns: i64,
    pub(crate) rate: f64,
    pub(crate) bounds: Rect,
    pub(crate) sound: Sound,
    pub(crate) time: i32,
    pub(crate) split: i32,
    pub(crate) delta: f32,
    pub(crate) intro: f32,
    pub(crate) pulse: f32,
    pub(crate) space: f32,
    pub(crate) texture: f32,
    pub(crate) moving: bool,
    pub(crate) muted: bool,
    pub(crate) moved: bool,
    pub(crate) avoiding: bool,
    pub(crate) rebuild: bool,
    pub(crate) new_page: bool,
    pub(crate) recolor: bool,
    pub(crate) dark: bool,
}

const _: () = {
    assert!(std::mem::size_of::<Present>() == 112 && std::mem::offset_of!(Present, moving) == 100);
    assert!(std::mem::size_of::<Contrast>() == 12);
};

pub struct Overlay {
    window: HWND,
    shown: bool,
    opacity: u8,
    pub(super) last_present: i64,
    last_pulse: f32,
    texture: f32,
    presented: Sound,
    voice_state: i32,
    vocal: VocalFocus,
    performance: Performance,
}

impl Default for Overlay {
    fn default() -> Self {
        Self {
            window: null_mut(),
            shown: false,
            opacity: 0,
            last_present: 0,
            last_pulse: 0.,
            texture: 0.,
            presented: Sound::default(),
            voice_state: -1,
            vocal: VocalFocus::default(),
            performance: Performance::default(),
        }
    }
}
impl Drop for Overlay {
    fn drop(&mut self) {
        self.remove();
    }
}
impl Overlay {
    fn remove(&mut self) {
        let window = std::mem::replace(&mut self.window, null_mut());
        self.shown = false;
        if !window.is_null() {
            unsafe {
                DestroyWindow(window);
            }
        }
    }
    fn verify(&mut self) {
        if cfg!(test) && self.window.is_null() {
            return;
        }
        unsafe {
            if self.shown && (IsWindowVisible(self.window) == 0 || IsIconic(self.window) != 0) {
                if IsWindow(self.window) != 0 {
                    self.remove()
                } else {
                    self.window = null_mut();
                    self.shown = false;
                }
            }
        }
    }
    fn preview(&self, painter: &Painter, center: Point) -> bool {
        if !self.shown || self.window.is_null() {
            return false;
        }
        unsafe {
            let monitor = MonitorFromPoint(
                POINT {
                    x: center.x,
                    y: center.y,
                },
                MONITOR_DEFAULTTONEAREST,
            );
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..std::mem::zeroed()
            };
            if GetMonitorInfoW(monitor, &mut info) == 0 {
                return false;
            }
            let area = info.rcWork;
            let size = &painter.output;
            let x = (center.x - size.w / 2).clamp(area.left, (area.right - size.w).max(area.left));
            let y = (center.y - size.h / 2 + painter.offset)
                .clamp(area.top, (area.bottom - size.h).max(area.top));
            SetWindowPos(
                self.window,
                null_mut(),
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
            ) != 0
        }
    }
    fn present(&mut self, painter: &Painter, bounds: Rect) -> bool {
        if self.window.is_null() {
            self.window = create();
        }
        if self.window.is_null() {
            return false;
        }
        let dest = POINT {
            x: bounds.left,
            y: bounds.top,
        };
        let src = POINT { x: 0, y: 0 };
        let size = SIZE {
            cx: painter.output.w,
            cy: painter.output.h,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: self.opacity,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            if UpdateLayeredWindow(
                self.window,
                null_mut(),
                &dest,
                &size,
                painter.output.dc,
                &src,
                0,
                &blend,
                ULW_ALPHA,
            ) == 0
            {
                return false;
            }
            if !self.shown {
                if SetWindowPos(
                    self.window,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                ) == 0
                    || IsWindowVisible(self.window) == 0
                {
                    return false;
                }
                self.shown = true;
            }
        }
        true
    }
    fn render(&mut self, p: &mut Painter, row: &Row, req: &Present) -> bool {
        if req.moved && self.shown && req.moving {
            self.opacity = 183;
        }
        let previous = self.opacity;
        let dt = req.delta.max(0.);
        self.opacity = mori_lyrics_opacity(
            i32::from(previous),
            req.avoiding,
            self.shown,
            req.moving,
            dt,
        ) as u8;
        if !req.moving || req.moved || !self.shown {
            self.texture = req.texture;
        } else {
            self.texture += (req.texture - self.texture).clamp(-dt * 5., dt * 5.);
        }
        let moving = req.moving && !req.muted;
        let normal = (req.rate - 1.).abs() <= 0.001;
        if !moving || !normal {
            self.vocal = VocalFocus::default();
        }
        if !moving {
            self.performance = Performance::default();
        }
        let mut delivery = Delivery {
            quiet: 0.,
            energy: 0.,
            accent: 0.,
            onset: -1,
        };
        if moving {
            mori_lyrics_delivery(
                &mut self.performance,
                row,
                req.time,
                &req.sound,
                &mut delivery,
            );
        }
        let delay = if moving && normal {
            mori_lyrics_focus(&mut self.vocal, row, req.time, &req.sound)
        } else {
            0.
        };
        let response = mori_lyrics_voices(p, req.time);
        let s = &req.sound;
        let old = &self.presented;
        let accent = if s.available {
            delivery.accent > 0.01
                || s.accent - old.accent > 0.20
                || s.rhythm - old.rhythm > 0.15
                || (s.voice - old.voice).abs() > 0.24
        } else {
            req.pulse - self.last_pulse > 0.17
        };
        let quiet_limit = if req.space > 0.45 && s.available {
            31_000_000
        } else {
            49_000_000
        };
        if !req.rebuild
            && !req.new_page
            && !req.recolor
            && self.shown
            && response == self.voice_state
            && previous == self.opacity
            && (!req.moving
                || (!accent
                    && req.intro >= 1.
                    && req.now_ns - self.last_present < quiet_limit
                    && !mori_lyrics_animate(p, req.time)))
        {
            return true;
        }
        self.last_pulse = req.pulse;
        self.presented = *s;
        self.voice_state = response;
        let expression = Expression {
            sound: req.sound,
            space: req.space,
            split: req.split,
            emphasis_delay: delay,
            texture: self.texture,
            delivery,
            ..Expression::default()
        };
        if !p.paint(req.time, req.pulse, req.intro, req.dark, expression) {
            return false;
        }
        self.last_present = req.now_ns;
        if cfg!(test) {
            self.shown = true;
            return true;
        }
        self.present(p, req.bounds)
    }
}

use super::{mori_lyrics_animate, mori_lyrics_voices};
#[no_mangle]
pub extern "C" fn mori_lyrics_overlay_new() -> *mut Overlay {
    Box::into_raw(Box::default())
}
/// # Safety
/// Drop the sole window owner's handle on its UI thread after presentation stops.
#[no_mangle]
pub unsafe extern "C" fn mori_lyrics_overlay_drop(o: *mut Overlay) {
    if !o.is_null() {
        drop(unsafe { Box::from_raw(o) })
    }
}
#[no_mangle]
pub extern "C" fn mori_lyrics_overlay_reset(o: &mut Overlay) {
    o.performance = Performance::default();
    o.vocal = VocalFocus::default();
}
#[no_mangle]
pub extern "C" fn mori_lyrics_overlay_verify(o: &mut Overlay) {
    o.verify()
}
#[no_mangle]
pub extern "C" fn mori_lyrics_overlay_shown(o: &Overlay) -> bool {
    o.shown && (cfg!(test) || !o.window.is_null())
}
#[no_mangle]
pub extern "C" fn mori_lyrics_overlay_hide(o: &mut Overlay, release: bool) {
    if o.shown && !o.window.is_null() {
        unsafe {
            ShowWindow(o.window, SW_HIDE);
        }
    }
    o.shown = false;
    o.opacity = 0;
    if release {
        o.remove()
    }
}
#[no_mangle]
pub extern "C" fn mori_lyrics_overlay_frame(
    o: &mut Overlay,
    p: &mut Painter,
    row: &Row,
    req: &Present,
) -> bool {
    o.render(p, row, req)
}
#[no_mangle]
pub extern "C" fn mori_lyrics_overlay_preview(o: &Overlay, p: &Painter, center: Point) -> bool {
    o.preview(p, center)
}
#[no_mangle]
pub extern "C" fn mori_lyrics_glance(eyes: Point, area: Rect, elapsed: f32) -> Point {
    if elapsed >= 1. {
        return Point::default();
    }
    let weight = (elapsed * 5.).min((1. - elapsed) * 2.5).clamp(0., 1.);
    let dx = (area.left + area.right) as f32 * 0.5 - eyes.x as f32;
    let dy = (area.top + area.bottom) as f32 * 0.5 - eyes.y as f32;
    let distance = dx.hypot(dy).max(1.);
    Point {
        x: (weight * 29. * dx / distance).round() as i32,
        y: (weight * 29. * dy / distance).round() as i32,
    }
}
