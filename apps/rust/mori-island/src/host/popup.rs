//! Shared opening, handoff and reversal state for the computer, media and
//! transfer panels. DIPs describe the design, physical pixels anchor the
//! input window, contour and content at exactly the same taskbar edge.
use crate::{
    layout::{px, Rect},
    motion::{
        mori_island_entry_amount, mori_island_panel_center, mori_island_panel_ease,
        mori_island_panel_time,
    },
};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::{Input::KeyboardAndMouse::SetFocus, WindowsAndMessaging::*},
};

const CLOSED: u32 = 0;
const OPENING: u32 = 1;
const OPEN: u32 = 2;
const CLOSING: u32 = 3;
#[derive(Default)]
#[repr(C)]
pub struct Popup {
    phase: u32,
    amount: [f32; 2],
    from: [f32; 2],
    gaze: f32,
    from_gaze: f32,
    from_height: f32,
    from_alpha: f32,
    height: f32,
    alpha: f32,
    cached_dpi: u32,
    animated: bool,
}
#[derive(Default)]
#[repr(C)]
pub struct Sample {
    progress: f32,
    amount: f32,
    closing: bool,
    opening: bool,
    settled: bool,
    gaze_changed: bool,
}
#[repr(C)]
pub struct Layout {
    face: Rect,
    bar: Rect,
    dpi: i32,
    anchor: i32,
    width: i32,
    height: i32,
}
#[repr(C)]
pub struct Placement {
    rect: Rect,
    axis: i32,
    fraction: f32,
}
const _: () = {
    assert!(std::mem::size_of::<Popup>() == 52 && std::mem::offset_of!(Popup, animated) == 48);
    assert!(std::mem::size_of::<Sample>() == 12 && std::mem::size_of::<Layout>() == 48);
    assert!(std::mem::size_of::<Placement>() == 24);
};
impl Popup {
    fn anchor(&mut self) {
        self.from = self.amount;
        self.from_height = self.height;
        self.from_alpha = self.alpha;
        self.from_gaze = self.gaze;
    }
    fn sample(&mut self, elapsed: f32) -> Sample {
        let opening = self.phase == OPENING;
        let closing = self.phase == CLOSING;
        let duration = if opening && self.from[0] == 1. {
            245.
        } else {
            mori_island_panel_time(self.from[0], closing)
        };
        let t = if !self.animated || (!closing && !opening) {
            1.
        } else {
            elapsed / duration
        };
        let progress = mori_island_panel_ease(t, closing);
        let mut out = Sample {
            progress,
            closing,
            opening,
            settled: t >= 1.,
            ..Default::default()
        };
        if closing && out.settled {
            return out;
        }
        let target = if closing { 0. } else { 1. };
        out.amount = self.from[0] + (target - self.from[0]) * progress;
        self.amount.fill(out.amount);
        let look = self.from_gaze + (target - self.from_gaze) * progress;
        out.gaze_changed = self.gaze != look;
        self.gaze = look;
        out
    }
}
#[no_mangle]
pub extern "C" fn mori_island_popup_open(
    state: &mut Popup,
    resume: bool,
    inherited: f32,
    height: i32,
    animate: bool,
) {
    if !resume {
        let entry = mori_island_entry_amount(inherited, height as f32);
        state.height = entry * height as f32;
        state.alpha = if entry > 0. { 1. } else { 0. };
        state.amount.fill(entry);
        if entry > 0. {
            state.gaze = 1.;
        }
    }
    state.animated = animate;
    state.anchor();
    state.phase = OPENING;
}
#[no_mangle]
pub extern "C" fn mori_island_popup_close(
    state: &mut Popup,
    immediate: bool,
    music: bool,
    dpi: u32,
) -> bool {
    if state.phase == CLOSED || (!immediate && state.phase == CLOSING) {
        return false;
    }
    // A closing player reuses the last fully presented frame at its exact DPI.
    state.cached_dpi = if music && state.phase == OPEN { dpi } else { 0 };
    state.phase = CLOSING;
    true
}
#[no_mangle]
pub extern "C" fn mori_island_popup_retract(state: &mut Popup, immediate: bool) -> bool {
    if !immediate && state.animated && (state.amount[0] > 0. || state.gaze > 0.) {
        state.anchor();
        return true;
    }
    state.phase = CLOSED;
    state.amount.fill(0.);
    state.gaze = 0.;
    false
}
#[no_mangle]
pub extern "C" fn mori_island_popup_sample(state: &mut Popup, ms: f32) -> Sample {
    state.sample(ms)
}
#[no_mangle]
pub extern "C" fn mori_island_popup_place(
    state: &mut Popup,
    sample: &Sample,
    layout: &Layout,
) -> Placement {
    let f = layout.face;
    let dpi = layout.dpi;
    let w = layout.width;
    let h = layout.height;
    let margin = px(6, dpi);
    let x = mori_island_panel_center(
        f.right - px(layout.anchor, dpi),
        f.right,
        w,
        layout.bar.left + margin,
        layout.bar.right - margin,
    );
    let y = f.top - px(20, dpi) - h;
    let target = if sample.closing { 0. } else { 1. };
    state.height = state.from_height + (target * h as f32 - state.from_height) * sample.progress;
    state.alpha = state.from_alpha + (target - state.from_alpha) * sample.progress;
    let fraction = if h > 0 {
        (state.height / h as f32).clamp(0.001, 1.)
    } else {
        0.001
    };
    Placement {
        rect: Rect {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        },
        axis: f.right - (f.bottom - f.top) / 2 - x,
        fraction,
    }
}
#[no_mangle]
pub extern "C" fn mori_island_popup_focus(panel: HWND, button: HWND) {
    if panel.is_null() {
        return;
    }
    unsafe {
        SetForegroundWindow(panel);
        if !button.is_null() {
            SetFocus(button);
        }
    }
}
#[no_mangle]
pub extern "C" fn mori_island_popup_hide(panel: HWND, previous: HWND, restore: bool) {
    unsafe {
        if restore
            && !previous.is_null()
            && IsWindowVisible(previous) != 0
            && IsIconic(previous) == 0
        {
            SetForegroundWindow(previous);
        }
        if !panel.is_null() {
            ShowWindow(panel, SW_HIDE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_fast_return_reverses_from_the_exact_closing_height_and_opacity() {
        let mut popup = Popup::default();
        let layout = Layout {
            face: Rect {
                left: 940,
                top: 960,
                right: 1280,
                bottom: 1005,
            },
            bar: Rect {
                left: 0,
                right: 1440,
                ..Default::default()
            },
            dpi: 120,
            anchor: 272,
            width: 576,
            height: 304,
        };
        mori_island_popup_open(&mut popup, false, 100., 304, true);
        let open = popup.sample(300.);
        let frame = mori_island_popup_place(&mut popup, &open, &layout);
        assert_eq!(frame.rect.bottom, 935);
        assert_eq!(frame.rect.right, 1398);
        popup.phase = OPEN;
        assert!(mori_island_popup_close(&mut popup, false, true, 120));
        assert!(mori_island_popup_retract(&mut popup, false));
        let closing = popup.sample(95.);
        mori_island_popup_place(&mut popup, &closing, &layout);
        let last = (popup.height, popup.alpha, popup.gaze);
        assert!(last.1 > 0. && last.1 < 0.6);
        mori_island_popup_open(&mut popup, true, 0., 0, true);
        let resume = popup.sample(0.);
        mori_island_popup_place(&mut popup, &resume, &layout);
        assert_eq!(last, (popup.height, popup.alpha, popup.gaze));
    }
}
