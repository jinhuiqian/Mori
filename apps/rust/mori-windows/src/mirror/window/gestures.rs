//! High-resolution deltas belong to one focused capture. At most one
//! pending gesture, and no repeating timer when the surface is idle.
use super::*;
use std::time::Duration;

pub(super) const WHEEL: usize = 0x406;
pub(super) const HOLD: usize = 0x407;
const GAP: Duration = Duration::from_millis(85);
const EXPIRY: Duration = Duration::from_millis(250);

#[derive(Clone, Copy)]
pub(super) struct Shortcut {
    pub down: u32,
    pub x: i32,
    pub y: i32,
    pub epoch: i64,
}
impl Shortcut {
    fn release(self, msg: u32, x: i32, y: i32, dpi: f64, epoch: i64) -> Option<&'static str> {
        if epoch != self.epoch || ((x - self.x) as f64).hypot((y - self.y) as f64) > 16. * dpi {
            return None;
        }
        match (self.down, msg) {
            (WM_MBUTTONDOWN, WM_MBUTTONUP) => Some("home"),
            (WM_RBUTTONDOWN, WM_RBUTTONUP) | (WM_XBUTTONDOWN, WM_XBUTTONUP) => Some("back"),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(super) struct Wheel {
    epoch: i64,
    last: Option<Instant>,
    queued: Option<Instant>,
    dx: f64,
    dy: f64,
    x: f64,
    y: f64,
}
#[derive(Debug, PartialEq)]
enum Flush {
    Idle,
    After(u32),
    Swipe(f64, f64, f64, f64),
}
impl Wheel {
    fn push(
        &mut self,
        now: Instant,
        epoch: i64,
        point: (f64, f64),
        delta: i16,
        horizontal: bool,
        shift: bool,
    ) {
        if self.epoch != epoch
            || self.queued.is_some_and(|t| {
                now.duration_since(t) >= EXPIRY
                    || (point.0 - self.x).abs().max((point.1 - self.y).abs()) > 0.18
            })
        {
            *self = Self::default();
        }
        self.epoch = epoch;
        (self.x, self.y) = point;
        let steps = delta as f64 / 120.;
        if horizontal || shift {
            self.dx = (self.dx + if horizontal { -steps } else { steps }).clamp(-3., 3.);
        } else {
            self.dy = (self.dy + steps).clamp(-3., 3.);
        }
        self.queued = Some(now);
    }
    fn flush(&mut self, now: Instant, epoch: i64) -> Flush {
        if self.epoch != epoch
            || self.queued.is_none_or(|t| now.duration_since(t) >= EXPIRY)
            || (self.dx == 0. && self.dy == 0.)
        {
            self.dx = 0.;
            self.dy = 0.;
            self.queued = None;
            return Flush::Idle;
        }
        // Android treats a very short accessibility path as a tap. Precision
        // trackpads send many sub-notch messages, often on both axes at once.
        // Keep the remainder without a timer until a real scroll is clear.
        if self.dx.abs().max(self.dy.abs()) < 0.20 {
            return Flush::Idle;
        }
        if let Some(t) = self.last {
            let left = GAP.saturating_sub(now.duration_since(t));
            if !left.is_zero() {
                return Flush::After(left.as_millis() as u32 + 1);
            }
        }
        self.queued = None;
        self.last = Some(now);
        let dx = std::mem::take(&mut self.dx);
        let dy = std::mem::take(&mut self.dy);
        if dy.abs() >= dx.abs() {
            let x = self.x.clamp(0.06, 0.94);
            let y = self.y.clamp(0.18, 0.82);
            Flush::Swipe(
                x,
                y,
                x,
                (y + dy.signum() * (dy.abs() * 0.10).max(0.04)).clamp(0.06, 0.94),
            )
        } else {
            let x = self.x.clamp(0.18, 0.82);
            let y = self.y.clamp(0.06, 0.94);
            Flush::Swipe(
                x,
                y,
                (x + dx.signum() * (dx.abs() * 0.12).max(0.04)).clamp(0.06, 0.94),
                y,
            )
        }
    }
}

impl Window {
    pub(super) unsafe fn reset_gestures(&self) {
        KillTimer(self.hwnd, WHEEL);
        KillTimer(self.hwnd, HOLD);
        self.shortcut.take();
        self.wheel.take();
        self.volume_remainder.set(0);
    }
    pub(super) unsafe fn flush_scroll(&self) {
        KillTimer(self.hwnd, WHEEL);
        let mut state = self.session.state.lock().unwrap();
        if !state.can_input() || self.start.get().is_some() || self.shortcut.get().is_some() {
            self.wheel.take();
            return;
        }
        match self.wheel.borrow_mut().flush(Instant::now(), state.epoch) {
            Flush::Swipe(x, y, u, v) => state.swipe(x, y, u, v, 70),
            Flush::After(ms) => {
                SetTimer(self.hwnd, WHEEL, ms, None);
            }
            Flush::Idle => {}
        }
    }
    pub(super) unsafe fn scroll(&self, msg: u32, wp: usize, lp: isize) {
        let mut at = POINT {
            x: lp as i16 as i32,
            y: (lp >> 16) as i16 as i32,
        };
        if ScreenToClient(self.hwnd, &mut at) == 0
            || self.start.get().is_some()
            || self.shortcut.get().is_some()
        {
            return;
        }
        let delta = (wp >> 16) as i16;
        if delta == 0 {
            return;
        }
        if self.pressed.get().is_some() {
            return;
        }
        let (chrome, rail) = self.layout_for(self.controls());
        if point(chrome.tools, at.x, at.y, false).is_some() {
            KillTimer(self.hwnd, WHEEL);
            self.wheel.take();
        }
        if rail.overflow > 0.
            && msg == WM_MOUSEWHEEL
            && point(chrome.tools, at.x, at.y, false).is_some()
        {
            self.offset
                .set((rail.offset - delta as f32 * 44. / 120.).clamp(0., rail.overflow));
            self.hover.take();
            self.pressed.take();
            self.press_lease.take();
            self.hint(None);
            InvalidateRect(self.hwnd, null(), 0);
            return;
        }
        if let Some(p) = point(self.area.get(), at.x, at.y, false) {
            let state = self.session.state.lock().unwrap();
            if !state.can_input() {
                return;
            }
            self.wheel.borrow_mut().push(
                Instant::now(),
                state.epoch,
                p,
                delta,
                msg == WM_MOUSEHWHEEL,
                wp & 4 != 0,
            );
            drop(state);
            self.flush_scroll();
        } else if msg == WM_MOUSEWHEEL {
            let tool = rail.hit(
                (at.x - chrome.tools.left) as f32 / chrome.scale as f32,
                (at.y - chrome.tools.top) as f32 / chrome.scale as f32,
            );
            if !matches!(tool, Some(Tool::Audio | Tool::Volume)) {
                return;
            }
            let mut s = self.session.state.lock().unwrap();
            let Some(source) = volume::Source::read(&s) else {
                return;
            };
            if !source.wheel(&mut s, delta, &self.volume_remainder, &self.last_volume) {
                return;
            }
            drop(s);
            self.hint(tool);
            InvalidateRect(self.hwnd, null(), 0);
        }
    }
    pub(super) unsafe fn shortcut_button(&self, msg: u32, wp: usize, lp: isize) {
        let x = lp as i16 as i32;
        let y = (lp >> 16) as i16 as i32;
        if matches!(msg, WM_XBUTTONDOWN | WM_XBUTTONUP) && wp >> 16 != 1 {
            return;
        }
        let down = matches!(msg, WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN);
        if down {
            if self.start.get().is_some()
                || self.pressed.get().is_some()
                || self.shortcut.get().is_some()
                || point(self.area.get(), x, y, false).is_none()
            {
                return;
            }
            let s = self.session.state.lock().unwrap();
            if !s.can_input() {
                return;
            }
            let epoch = s.epoch;
            drop(s);
            self.reset_gestures();
            self.shortcut.set(Some(Shortcut {
                down: msg,
                x,
                y,
                epoch,
            }));
            SetCapture(self.hwnd);
        } else if let Some(key) = self.shortcut.take() {
            if GetCapture() == self.hwnd {
                ReleaseCapture();
            }
            if point(self.area.get(), x, y, false).is_none() {
                return;
            }
            let mut s = self.session.state.lock().unwrap();
            if let Some(action) = key.release(msg, x, y, self.scale(), s.epoch) {
                s.navigate(action)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wheel_combines_small_deltas_expires_and_rejects_previous_capture() {
        let mut wheel = Wheel::default();
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        wheel.push(t, 1, (0., 1.), 120, false, false);
        assert_eq!(
            wheel.flush(t, 1),
            Flush::Swipe(0.06, 0.82, 0.06, 0.82 + 0.1)
        );
        for ms in 1..=4 {
            wheel.push(at(ms), 1, (0.5, 0.5), 30, true, false);
        }
        assert!(matches!(wheel.flush(at(6), 1), Flush::After(_)));
        assert_eq!(wheel.flush(at(85), 1), Flush::Swipe(0.5, 0.5, 0.38, 0.5));
        wheel.push(at(90), 1, (0.5, 0.5), 120, false, true);
        assert_eq!(wheel.flush(at(170), 2), Flush::Idle);
        wheel.push(at(180), 2, (0.5, 0.5), 120, false, true);
        assert_eq!(wheel.flush(at(180), 2), Flush::Swipe(0.5, 0.5, 0.62, 0.5));
        wheel.push(at(181), 2, (0.5, 0.5), -120, false, false);
        assert_eq!(wheel.flush(at(440), 2), Flush::Idle);
    }
    #[test]
    fn trackpad_noise_is_not_a_tap_and_larger_axis_wins() {
        let start = Instant::now();
        let mut wheel = Wheel::default();
        for n in 0..8 {
            let now = start + Duration::from_millis(n);
            wheel.push(now, 1, (0.5, 0.5), 2, false, false);
            assert_eq!(wheel.flush(now, 1), Flush::Idle);
        }
        let now = start + Duration::from_millis(9);
        wheel.push(now, 1, (0.5, 0.5), -60, true, false);
        assert_eq!(wheel.flush(now, 1), Flush::Swipe(0.5, 0.5, 0.56, 0.5));
        // Residual motion over the list is never replayed over a different target.
        let later = start + Duration::from_millis(100);
        wheel.push(later, 1, (0.5, 0.5), 15, false, false);
        wheel.push(later, 1, (0.5, 0.93), 15, false, false);
        assert_eq!(wheel.flush(later, 1), Flush::Idle);
        wheel.push(later, 1, (0.5, 0.93), 10, false, false);
        let Flush::Swipe(_, a, _, b) = wheel.flush(later, 1) else {
            panic!("expected scroll")
        };
        assert!((b - a).abs() >= 0.039);
    }
    #[test]
    fn shortcut_needs_matching_release_origin_and_epoch() {
        let s = Shortcut {
            down: WM_RBUTTONDOWN,
            x: 12,
            y: 10,
            epoch: 3,
        };
        assert_eq!(s.release(WM_RBUTTONUP, 15, 10, 1., 3), Some("back"));
        assert_eq!(s.release(WM_RBUTTONUP, 32, 10, 1., 3), None);
        assert_eq!(s.release(WM_RBUTTONUP, 14, 10, 1., 4), None);
        assert_eq!(s.release(WM_MBUTTONUP, 14, 10, 1., 3), None);
        let middle = Shortcut {
            down: WM_MBUTTONDOWN,
            ..s
        };
        assert_eq!(middle.release(WM_MBUTTONUP, 20, 12, 1., 3), Some("home"));
    }
}
