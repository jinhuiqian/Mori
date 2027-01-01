//! Android activity host for the same navigation and motion core used by the
//! desktop. All state travels by value. No activity, device id or text is retained.
use crate::{mobile_shell::mori_android_shell_v1, workspace};
use jni_sys::{jboolean, jdouble, jint, jlong, jobject, JNIEnv};
use mori_workspace::{dispatch, motion, Page};

const INITIAL: u32 = 0x8f88; // Files, Files, no message return route, Files.
const NONE: u32 = 15;
const HOME: u32 = 0;
const SELECT: u32 = 1;
const NOTIFY: u32 = 2;
const BACK: u32 = 3;
const RESTORE: u32 = 4;
const RESET_PRIVATE: u32 = 5;
const INVALID: u32 = u32::MAX;
const PHONE: u32 = 0x3ff;

fn valid(location: u32) -> bool {
    let page = location & 15;
    let content = (location >> 4) & 15;
    let before = (location >> 8) & 15;
    location >> 12 == Page::Files as u32
        && page <= Page::Storage as u32
        && matches!(content, 0 | 1 | 6 | 8)
        && (before == NONE || matches!(before, 0 | 1 | 8))
        && (!matches!(page, 0 | 1 | 6 | 8) || page == content)
}
fn route(location: u32, op: u32, target: u32) -> u32 {
    let location = if valid(location) {
        location
    } else {
        dispatch(HOME, PHONE, INITIAL, 0)
    };
    match op {
        RESTORE => location,
        RESET_PRIVATE => {
            // Notification back stacks are private to their original computer.
            if (location & 15) == 6 || location >> 4 & 15 == 6 {
                dispatch(HOME, PHONE, INITIAL, 0)
            } else {
                location | 0xf00
            }
        }
        HOME | SELECT | NOTIFY | BACK => {
            if matches!(op, SELECT | NOTIFY) && target > 9 {
                return location;
            }
            let next = dispatch(op, PHONE, location, target);
            if next == INVALID || !valid(next) {
                location
            } else {
                next
            }
        }
        _ => location,
    }
}
fn position(page: u32) -> i32 {
    match page {
        0 => 0,
        1 => 1,
        8 => 2,
        6 => 3,
        7 => 4,
        _ => -1,
    }
}
fn frame(location: u32, flags: u32, width: f64, height: f64, label: f64) -> i64 {
    let page = location & 15;
    if !valid(location) || flags & !511 != 0 {
        return -1;
    }
    let layout = mori_android_shell_v1(page, location >> 4 & 15, flags, width, height, label);
    if layout == INVALID {
        return -1;
    }
    // The low word mirrors the existing Flutter bridge. The next three
    // nibbles carry actual page IDs, not selection indices.
    let mut plan = layout as i64;
    let mut slot = 16;
    for (p, present) in [(0, flags & 1 != 0), (1, flags & 2 != 0), (8, true)] {
        if present {
            plan |= (p as i64) << slot;
            slot += 4;
        }
    }
    while slot < 28 {
        plan |= 15 << slot;
        slot += 4
    }
    // The content margin is also the reference for the asymmetric
    // header insets (start -6, end -8). Even a short landscape header
    // has 48 logical pixels for touch targets plus two 6px margins.
    let inset = if width >= 820. { 36 } else { 20 };
    let header = 60;
    // Reserve both list actions and 48dp hit areas. Keep the compact
    // layout stable when the extra Today action appears on another day.
    let label_scale = (label / 14.).max(1.);
    let short_date = width < 530. * label_scale;
    let two_rows = width < 440. * label_scale;
    plan | (inset << 28)
        | (header << 36)
        | (62 << 44)
        | (i64::from(short_date) << 52)
        | (i64::from(two_rows) << 53)
}

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriWorkspace_homeRoute(
    _: *mut JNIEnv,
    _: jobject,
    location: jint,
    op: jint,
    target: jint,
) -> jint {
    route(location as u32, op as u32, target as u32) as jint
}
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriWorkspace_homeFrame(
    _: *mut JNIEnv,
    _: jobject,
    location: jint,
    flags: jint,
    w: jdouble,
    h: jdouble,
    label: jdouble,
) -> jlong {
    frame(location as u32, flags as u32, w, h, label)
}
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriWorkspace_homeMotion(
    _: *mut JNIEnv,
    _: jobject,
    from: jint,
    to: jint,
    restricted: jboolean,
) -> jint {
    let a = position(from as u32);
    let b = position(to as u32);
    motion::mori_workspace_entry_v1(if restricted != 0 || from == to { 3 } else { 1 }, a, b) as jint
}
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriWorkspace_homeEase(
    _: *mut JNIEnv,
    _: jobject,
    spring: jboolean,
    value: jdouble,
) -> jdouble {
    motion::mori_workspace_ease_v1(spring as u32, value)
}
// Owner, generation, foreground state and lock state are rechecked after
// background reads and immediately before any side effect.
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriWorkspace_homeCurrent(
    _: *mut JNIEnv,
    _: jobject,
    flags: jint,
    expected: jlong,
    actual: jlong,
) -> jboolean {
    (flags == 15 && expected > 0 && workspace::current(true, expected, actual)) as jboolean
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn home_state_round_trips_notification_and_settings() {
        let start = route(0, HOME, 0);
        let clipboard = route(start, SELECT, 1);
        let messages = route(clipboard, NOTIFY, 6);
        assert_eq!(messages & 15, 6);
        let nested = route(route(messages, SELECT, 7), SELECT, 3);
        assert_eq!(route(nested, BACK, 0) & 15, 7);
        assert_eq!(route(route(nested, BACK, 0), BACK, 0) & 15, 6);
        assert_eq!(route(messages, BACK, 0) & 15, 1);
        assert_eq!(route(messages, RESET_PRIVATE, 0), start);
        assert_eq!(route(clipboard, SELECT, 11), clipboard);
        assert_eq!(route(0xffff, RESTORE, 0), start);
        assert_eq!(route(0x8f80, RESTORE, 0), start);
        let narrow = frame(clipboard, 15, 410., 800., 14.);
        assert_eq!((narrow >> 16) & 0xfff, 0x810);
        assert_eq!(narrow >> 2 & 3, 1);
        assert_eq!((narrow >> 28) & 255, 20);
        let landscape = frame(start, 15, 820., 390., 14.);
        assert_eq!((landscape >> 28) & 255, 36);
        assert_eq!((landscape >> 36) & 255, 60);
        assert_eq!(narrow >> 10 & 3, 1);
        assert_eq!(frame(clipboard, 15, 740., 380., 14.) >> 10 & 3, 2);
        assert_eq!(frame(start, 7, 360., 720., 14.) >> 4 & 1, 1);
        assert_eq!(frame(start, 15, 390., 720., 14.) >> 52 & 3, 3);
        assert_eq!(frame(start, 15, 470., 720., 14.) >> 52 & 3, 1);
        assert_eq!(frame(start, 15, 640., 380., 14.) >> 52 & 3, 0);
        assert_eq!(frame(start, 15, 520., 680., 20.) >> 53 & 1, 1);
        assert_eq!(frame(start, 7 | 64, 360., 720., 14.) >> 4 & 1, 0);
    }
}
