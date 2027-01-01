//! One geometry snapshot per screenshot, ordered like EnumWindows. No
//! captions or pixels are inspected to choose the window under the pointer.
use super::*;
use windows_sys::Win32::Graphics::Dwm::*;

pub(super) const STEP: usize = 0x785;
#[derive(Default)]
pub(super) struct Windows {
    pub screens: Vec<Rect>,
    pub scales: Vec<f32>,
    windows: Vec<Rect>,
    target: Option<Rect>,
    sampled: Option<Rect>,
    animation: Option<(Instant, Rect)>,
    down: Option<(Point, Rect)>,
    pub motion: bool,
}
fn contains(b: Rect, p: Point, inset: i32) -> bool {
    p.x >= b.left + inset && p.x < b.right - inset && p.y >= b.top + inset && p.y < b.bottom - inset
}
fn mix(a: Rect, b: Rect, t: f32) -> Rect {
    let x = |a: i32, b: i32| (a as f32 + (b - a) as f32 * t).round() as i32;
    Rect {
        left: x(a.left, b.left),
        right: x(a.right, b.right),
        top: x(a.top, b.top),
        bottom: x(a.bottom, b.bottom),
    }
}
impl Windows {
    pub unsafe fn snapshot(origin: Point, size: Size) -> Self {
        struct Areas {
            output: Windows,
            origin: Point,
            size: Size,
        }
        impl Areas {
            fn local(&self, rc: RECT) -> Rect {
                let x = |v: i32| v.saturating_sub(self.origin.x).clamp(0, self.size.w);
                let y = |v: i32| v.saturating_sub(self.origin.y).clamp(0, self.size.h);
                Rect {
                    left: x(rc.left),
                    right: x(rc.right),
                    top: y(rc.top),
                    bottom: y(rc.bottom),
                }
            }
        }
        unsafe extern "system" fn collect(w: HWND, lp: isize) -> i32 {
            if IsWindowVisible(w) == 0
                || IsIconic(w) != 0
                || GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT != 0
            {
                return 1;
            }
            let mut cloak = 0u32;
            DwmGetWindowAttribute(w, DWMWA_CLOAKED as u32, (&mut cloak as *mut u32).cast(), 4);
            if cloak != 0 {
                return 1;
            }
            let mut name = [0u16; 64];
            let n = GetClassNameW(w, name.as_mut_ptr(), 64).max(0) as usize;
            if ["Progman", "WorkerW"]
                .iter()
                .any(|v| name[..n].iter().copied().eq(v.encode_utf16()))
            {
                return 1;
            }
            let mut b: RECT = zeroed();
            if DwmGetWindowAttribute(
                w,
                DWMWA_EXTENDED_FRAME_BOUNDS as u32,
                (&mut b as *mut RECT).cast(),
                size_of::<RECT>() as u32,
            ) < 0
                && GetWindowRect(w, &mut b) == 0
            {
                return 1;
            }
            let state = &mut *(lp as *mut Areas);
            let r = state.local(b);
            if r.right - r.left >= 8 && r.bottom - r.top >= 8 {
                state.output.windows.push(r);
            }
            (state.output.windows.len() < 256) as i32
        }
        unsafe extern "system" fn screen(m: HMONITOR, _: HDC, rc: *mut RECT, lp: isize) -> i32 {
            let state = &mut *(lp as *mut Areas);
            let b = state.local(*rc);
            if b.right > b.left && b.bottom > b.top {
                let (mut dx, mut dy) = (96, 96);
                let dpi = if GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) >= 0 {
                    dx
                } else {
                    GetDpiForSystem()
                };
                state.output.screens.push(b);
                state.output.scales.push((dpi as f32 / 96.).max(1.));
            }
            1
        }
        let mut areas = Areas {
            output: Self::default(),
            origin,
            size,
        };
        EnumWindows(Some(collect), (&mut areas as *mut Areas) as isize);
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(screen),
            (&mut areas as *mut Areas) as isize,
        );
        let mut pointer: POINT = zeroed();
        if GetCursorPos(&mut pointer) != 0 {
            areas.output.target = Some(areas.output.at(
                Point {
                    x: pointer.x - origin.x,
                    y: pointer.y - origin.y,
                },
                size,
            ));
        }
        areas.output
    }
    pub fn screen(&self, p: Point, size: Size) -> Rect {
        self.screens
            .iter()
            .copied()
            .find(|&r| contains(r, p, 0))
            .unwrap_or(Rect {
                left: 0,
                top: 0,
                right: size.w,
                bottom: size.h,
            })
    }
    fn at(&self, p: Point, size: Size) -> Rect {
        self.windows
            .iter()
            .copied()
            .find(|&r| contains(r, p, 0))
            .unwrap_or_else(|| self.screen(p, size))
    }
    pub fn hover(&mut self, p: Point, size: Size, scale: f32, now: Instant) -> bool {
        let next = self.at(p, size);
        if let Some(prev) = self.target {
            if prev == next {
                return false;
            }
            let tol = (2. * scale).round().max(1.) as i32;
            let near = |r| contains(r, p, -tol) && !contains(r, p, tol);
            if contains(prev, p, -tol) && (near(prev) || near(next)) {
                return false;
            }
            let shown = self.sampled.unwrap_or(prev);
            self.sampled = Some(shown);
            self.animation = (self.motion && shown != next).then_some((now, shown));
        }
        self.target = Some(next);
        true
    }
    pub fn frame(&self, now: Instant) -> Option<Rect> {
        let to = self.target?;
        let Some((start, from)) = self.animation else {
            return Some(to);
        };
        let t = (now.saturating_duration_since(start).as_secs_f32() / 0.12).min(1.);
        Some(mix(from, to, 1. - (1. - t).powi(3)))
    }
    pub fn moving(&mut self, now: Instant) -> bool {
        if self.animation.is_some_and(|(start, _)| {
            !self.motion
                || now.saturating_duration_since(start) >= std::time::Duration::from_millis(120)
        }) {
            self.animation = None;
        }
        self.animation.is_some()
    }
    pub fn displayed(&self) -> Option<Rect> {
        self.sampled.or(self.target)
    }
    // Paint the exact geometry used to compute damage. Advancing again
    // inside WM_PAINT would leave a blue edge behind on a busy machine.
    pub unsafe fn refresh(&mut self, w: HWND, size: Size, now: Instant) {
        if !self.moving(now) {
            KillTimer(w, STEP);
        }
        let Some(next) = self.frame(now) else { return };
        let Some(old) = self.sampled.replace(next) else {
            InvalidateRect(w, null(), 0);
            return;
        };
        if old == next {
            return;
        }
        if self.selected(old, size) != self.selected(next, size) {
            // The capture hint lives on the selected monitor.
            InvalidateRect(w, null(), 0);
            return;
        }
        damage(old, next, |r| {
            InvalidateRect(w, &r, 0);
        });
    }
    pub fn press(&mut self, p: Point, size: Size) {
        self.animation = None;
        let b = self.at(p, size);
        self.target = Some(b);
        self.sampled = Some(b);
        self.down = Some((p, b));
    }
    pub fn pending(&self) -> bool {
        self.down.is_some()
    }
    pub fn release(&mut self) -> Option<Rect> {
        self.target = None;
        self.sampled = None;
        self.animation = None;
        self.down.take().map(|(_, b)| b)
    }
    pub fn drag(&mut self, p: Point, scale: f32) -> Option<Point> {
        let (start, _) = self.down?;
        if ((start.x - p.x) as f32).hypot((start.y - p.y) as f32) < 4. * scale {
            return None;
        }
        self.release();
        Some(start)
    }
    pub fn scale_on(&self, screen: Rect) -> Option<f32> {
        self.screens
            .iter()
            .position(|s| *s == screen)
            .and_then(|i| self.scales.get(i).copied())
    }
    pub fn selected(&self, crop: Rect, size: Size) -> Rect {
        let point = Point {
            x: crop.left + (crop.right - crop.left) / 2,
            y: crop.top + (crop.bottom - crop.top) / 2,
        };
        // On an L-shaped desktop the centre of a spanning selection can
        // be in a gap. Anchor the controls on the largest visible overlap.
        self.screens
            .iter()
            .copied()
            .filter_map(|s| {
                let width = s.right.min(crop.right) - s.left.max(crop.left);
                let height = s.bottom.min(crop.bottom) - s.top.max(crop.top);
                (width > 0 && height > 0).then_some((
                    width as i64 * height as i64,
                    contains(s, point, 0),
                    s,
                ))
            })
            .max_by_key(|(area, center, _)| (*area, *center))
            .map(|v| v.2)
            .unwrap_or_else(|| self.screen(point, size))
    }
}

// The common interior is still the original image. Include both one-pixel
// frames, including their outside edges, but leave unchanged pixels alone.
fn damage(a: Rect, b: Rect, mut invalidate: impl FnMut(RECT)) {
    let (left, right) = (a.left.min(b.left) - 1, a.right.max(b.right) + 1);
    let (top, bottom) = (a.top.min(b.top) - 1, a.bottom.max(b.bottom) + 1);
    let (x0, x1) = (a.left.max(b.left) + 1, a.right.min(b.right) - 1);
    let (y0, y1) = (a.top.max(b.top) + 1, a.bottom.min(b.bottom) - 1);
    if x0 >= x1 || y0 >= y1 {
        for r in [a, b] {
            invalidate(RECT {
                left: r.left - 1,
                top: r.top - 1,
                right: r.right + 1,
                bottom: r.bottom + 1,
            });
        }
        return;
    }
    if a.top != b.top {
        invalidate(RECT {
            left,
            top,
            right,
            bottom: y0,
        });
    }
    if a.bottom != b.bottom {
        invalidate(RECT {
            left,
            top: y1,
            right,
            bottom,
        });
    }
    if a.left != b.left {
        invalidate(RECT {
            left,
            top,
            right: x0,
            bottom,
        });
    }
    if a.right != b.right {
        invalidate(RECT {
            left: x1,
            top,
            right,
            bottom,
        });
    }
}

#[test]
fn capture_hover_damage_covers_edges_without_copying_the_common_interior() {
    let a = Rect {
        left: 30,
        top: 25,
        right: 430,
        bottom: 320,
    };
    let b = Rect {
        left: 35,
        top: 21,
        right: 428,
        bottom: 326,
    };
    let mut bands = Vec::new();
    damage(a, b, |r| bands.push(r));
    let dirty = |x, y| {
        bands
            .iter()
            .any(|r| r.left <= x && r.top <= y && x < r.right && y < r.bottom)
    };
    let state = |r: Rect, p: Point| {
        if contains(r, p, 0) {
            2
        } else if contains(r, p, -1) {
            1
        } else {
            0
        }
    };
    for y in 15..335 {
        for x in 20..440 {
            let p = Point { x, y };
            if state(a, p) != state(b, p) {
                assert!(dirty(x, y), "missed edge {x},{y}");
            }
        }
    }
    assert!(!dirty(225, 153));
    let total: i32 = bands
        .iter()
        .map(|r| (r.right - r.left) * (r.bottom - r.top))
        .sum();
    assert!(total < 400 * 300 / 10);
}

#[test]
fn capture_click_prefers_the_top_window_and_drag_overrides_it() {
    let small = Rect {
        left: 125,
        top: 53,
        right: 608,
        bottom: 382,
    };
    let large = Rect {
        left: 93,
        top: 27,
        right: 732,
        bottom: 528,
    };
    let screen = Rect {
        left: 0,
        top: 0,
        right: 760,
        bottom: 540,
    };
    let second = Rect {
        left: 760,
        top: 0,
        right: 1440,
        bottom: 540,
    };
    let size = Size { w: 1440, h: 540 };
    let origin = Point { x: 420, y: 199 };
    let now = Instant::now();
    let mut w = Windows {
        windows: vec![small, large],
        screens: vec![screen, second],
        motion: true,
        ..Default::default()
    };
    assert!(w.hover(origin, size, 1., now));
    assert_eq!(w.frame(now), Some(small));
    assert!(!w.hover(Point { x: 124, y: 60 }, size, 1., now));
    assert!(w.hover(Point { x: 118, y: 60 }, size, 1., now));
    let middle = w.frame(now + std::time::Duration::from_millis(75)).unwrap();
    assert!(middle.left > large.left && middle.left < small.left);
    assert!(!w.moving(now + std::time::Duration::from_millis(150)));
    assert_eq!(w.frame(now), Some(large));
    w.press(origin, size);
    assert!(w.drag(Point { x: 422, y: 199 }, 1.).is_none());
    assert_eq!(w.release(), Some(small));
    w.press(origin, size);
    assert_eq!(w.drag(Point { x: 410, y: 205 }, 1.), Some(origin));
    assert!(w.release().is_none());
    w.press(Point { x: 900, y: 312 }, size);
    assert_eq!(w.release(), Some(second));
}
