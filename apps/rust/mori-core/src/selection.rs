//! Shared placement and rendering for the Windows translation badge and popup.
#[cfg(windows)]
mod badge;
#[cfg(windows)]
mod native;
#[cfg(windows)]
mod popup;
mod surface;

#[cfg(windows)]
pub use badge::{create_badge, dismiss_badge, show_badge, BadgeEvent};
#[cfg(windows)]
pub use popup::*;

#[derive(Clone, Copy)]
#[repr(C)]
pub struct Area {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

#[derive(Clone, Copy)]
#[repr(C)]
pub struct Position {
    x: f64,
    y: f64,
}
// Coordinates through placement are DIPs, including on monitors with
// negative origins. The window uses physical pixels only at presentation.
#[no_mangle]
pub extern "C" fn mori_selection_position(
    kind: i32,
    area: Area,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Position {
    let mut left = x;
    let mut top = y;
    match kind {
        0 => {
            // collapsed eyes
            left = x + 6.0 - 10.0;
            top = y + 12.0 - 10.0;
            if left + width > area.right - 4.0 {
                left = x - width - 4.0;
            }
            if top + height > area.bottom - 4.0 {
                top = y - height - 6.0;
            }
            left = left.max(area.left + 4.0);
            top = top.max(area.top + 4.0);
        }
        1 => {
            // translation anchored at the selection
            left = x - 24.0;
            top = y + 10.0;
            if left + width > area.right - 6.0 {
                left = area.right - width - 6.0;
            }
            if top + height > area.bottom - 6.0 {
                top = y - height - 4.0;
            }
            if left < area.left + 6.0 {
                left = area.left + 6.0;
            }
            if top < area.top + 6.0 {
                top = area.top + 6.0;
            }
        }
        2 => {
            // translation opened from an image, without an anchor
            left = area.left + (area.right - area.left - width) / 2.0;
            top = area.top + 48.0f64.max((area.bottom - area.top - height) * 0.32);
        }
        3 => {
            // retain position as translated content changes height
            if left + width > area.right - 6.0 {
                left = area.right - width - 6.0;
            }
            if top + height > area.bottom - 6.0 {
                top = area.bottom - height - 6.0;
            }
            if left < area.left + 6.0 {
                left = area.left + 6.0;
            }
            if top < area.top + 6.0 {
                top = area.top + 6.0;
            }
        }
        _ => {}
    }
    Position { x: left, y: top }
}

#[test]
fn negative_monitor_keeps_the_translation_badge_in_the_work_area() {
    let area = Area {
        left: -1600.,
        top: 0.,
        right: 0.,
        bottom: 900.,
    };
    for (width, height) in [(52., 52.), (254., 80.)] {
        let p = mori_selection_position(0, area, -10., 890., width, height);
        assert_eq!((p.x, p.y), (-14. - width, 884. - height));
    }
}
