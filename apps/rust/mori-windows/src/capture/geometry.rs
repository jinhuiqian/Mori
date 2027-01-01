//! Screenshot session policy and pixel preparation. No desktop reads, hotkey
//! registration or input synthesis occur in Rust.
use super::{checked_len, limit, Point, Rect, Size};

#[repr(C)]
#[derive(Default, Debug, Clone, Copy)]
pub struct Hotkeys {
    pub active: bool,
    pub suspended: bool,
    pub locked: bool,
    pub presenting: bool,
    pub scrolling: bool,
}

#[no_mangle]
pub extern "C" fn mori_capture_valid_key(key: i32, modifiers: i32) -> bool {
    (0..=7).contains(&modifiers)
        && ((0x70..=0x7a).contains(&key)
            || key == 0x2c
            || (modifiers & 3 != 0
                && ((0x41..=0x5a).contains(&key) || (0x30..=0x39).contains(&key))))
}
#[no_mangle]
pub extern "C" fn mori_capture_event(state: Hotkeys, command: u32) -> u32 {
    let enabled = !state.suspended && !state.locked;
    // Events with no matching state remain available to the underlying
    // workspace. In particular, minimizing before initial reveal is harmless.
    match command {
        1 if enabled && !state.active => 1,
        2 if enabled => 2,
        3 if state.scrolling => 3,
        4 if state.suspended => 4,
        5 if state.active => 5,
        6 if state.active && state.presenting => 6,
        7 if state.active => 7,
        _ => 0,
    }
}
#[no_mangle]
pub extern "C" fn mori_capture_allowed(width: i32, height: i32, scroll: bool) -> bool {
    if scroll {
        width >= 96 && height >= 120 && checked_len(width, height, 16_000_000).is_some()
    } else {
        checked_len(width, height, 64_000_000).is_some()
    }
}
#[no_mangle]
pub extern "C" fn mori_capture_crop(bounds: Rect, corner: Point, size: Size) -> bool {
    size.w > 0
        && size.h > 0
        && corner.x >= bounds.left
        && corner.y >= bounds.top
        && i64::from(corner.x) + i64::from(size.w) <= i64::from(bounds.right)
        && i64::from(corner.y) + i64::from(size.h) <= i64::from(bounds.bottom)
}
#[no_mangle]
pub extern "C" fn mori_capture_clip(rect: Rect, origin: Point, size: Size) -> Rect {
    let x = |v: i32| v.saturating_sub(origin.x).clamp(0, size.w.max(0));
    let y = |v: i32| v.saturating_sub(origin.y).clamp(0, size.h.max(0));
    let result = Rect {
        left: x(rect.left),
        right: x(rect.right),
        top: y(rect.top),
        bottom: y(rect.bottom),
    };
    if result.right - result.left >= 8 && result.bottom - result.top >= 8 {
        result
    } else {
        Rect::default()
    }
}
#[no_mangle]
pub extern "C" fn mori_capture_panel(source: Rect, work: Rect, dpi: f64) -> Rect {
    let width = ((360. * dpi) as i32).min(work.right - work.left);
    let height = ((500. * dpi) as i32).min(work.bottom - work.top);
    let gap = (16. * dpi) as i32;
    let left = if source.right + gap + width <= work.right {
        source.right + gap
    } else if source.left - gap - width >= work.left {
        source.left - gap - width
    } else {
        work.right - width - gap
    };
    let x = limit(left, work.left, work.right - width);
    let y = limit(source.top, work.top, work.bottom - height);
    Rect {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    }
}

// The destination is the EncodableValue vector itself. DIB and destination
// have distinct owners and do not overlap. Fold alpha into the pixel copy.
#[no_mangle]
pub unsafe extern "C" fn mori_capture_pixels(
    src: *const u8,
    dst: *mut u8,
    length: usize,
    w: i32,
    h: i32,
) -> bool {
    if src.is_null()
        || dst.is_null()
        || checked_len(w, h, 64_000_000) != Some(length)
        || (src as usize).abs_diff(dst as usize) < length
    {
        return false;
    }
    let input = std::slice::from_raw_parts(src, length);
    let output = std::slice::from_raw_parts_mut(dst, length);
    for (from, to) in input.chunks_exact(4).zip(output.chunks_exact_mut(4)) {
        to.copy_from_slice(&[from[0], from[1], from[2], 255]);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capture_limits_negative_coordinates_and_preview() {
        let area = Rect {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1040,
        };
        assert!(mori_capture_crop(
            area,
            Point { x: -1800, y: 0 },
            Size { w: 1000, h: 1040 }
        ));
        assert!(!mori_capture_crop(
            area,
            Point { x: -1800, y: 0 },
            Size { w: i32::MAX, h: 1 }
        ));
        assert!(!mori_capture_allowed(95, 120, true));
        assert!(!mori_capture_allowed(8010, 8000, false));
        let source = Rect {
            left: -1700,
            top: 17,
            right: -700,
            bottom: 720,
        };
        assert_eq!(
            mori_capture_panel(source, area, 1.),
            Rect {
                left: -684,
                top: 17,
                right: -324,
                bottom: 517
            }
        );
        assert_eq!(
            mori_capture_clip(source, Point { x: -1210, y: 0 }, Size { w: 1280, h: 520 }),
            Rect {
                left: 0,
                top: 17,
                right: 510,
                bottom: 520
            }
        );
    }
    #[test]
    fn channels_and_opaque_alpha_are_exact() {
        let src = [4, 5, 6, 0, 11, 12, 13, 100];
        let mut target = [0; 8];
        unsafe {
            assert!(mori_capture_pixels(
                src.as_ptr(),
                target.as_mut_ptr(),
                8,
                2,
                1
            ));
            assert_eq!(target, [4, 5, 6, 255, 11, 12, 13, 255]);
            assert!(!mori_capture_pixels(
                src.as_ptr(),
                target.as_mut_ptr(),
                7,
                2,
                1
            ));
        }
    }
    #[test]
    fn locking_suspension_and_shortcut_collisions() {
        assert!(mori_capture_valid_key(0x70, 0));
        assert!(!mori_capture_valid_key(0x7b, 0));
        assert!(!mori_capture_valid_key(0x43, 4));
        assert!(mori_capture_valid_key(0x43, 2));
        for i in 0..32 {
            let state = Hotkeys {
                active: i & 1 != 0,
                suspended: i & 2 != 0,
                locked: i & 4 != 0,
                presenting: i & 8 != 0,
                scrolling: i & 16 != 0,
            };
            assert_eq!(mori_capture_event(state, 1) != 0, i & 7 == 0);
            assert_eq!(mori_capture_event(state, 2) != 0, i & 6 == 0);
            assert_eq!(mori_capture_event(state, 6) != 0, i & 9 == 9);
        }
    }
}
