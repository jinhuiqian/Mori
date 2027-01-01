//! Android permission guide. The host owns every platform permission and
//! settings call. This module sees only fact bits and a pending step ordinal.
use jni_sys::{jint, jobject, JNIEnv};

const BACKGROUND: i32 = 4;
const READY: i32 = 5;
const ACTIVE: i32 = 1;
const LEASE: i32 = 2;
const SAME_DEVICE: i32 = 4;
const RESUMED: i32 = 8;
const GRANTED: i32 = 16;
const BUSY: i32 = 32;
const SAME_RUN: i32 = 64;

const NONE: i32 = 0;
const CONTINUE: i32 = 1;
const CLEAR: i32 = 2;
const PAUSE: i32 = 3;
const DIFFERENT_DEVICE: i32 = 4;
const DENIED: i32 = 5;
const ALREADY_WAITING: i32 = 6;
const OLD_RUN: i32 = 7;

fn next(facts: i32) -> i32 {
    // Order is saved by enum name, never by this private ordinal. The
    // connectivity-only path treats the SMS step as unnecessary.
    let skip = if facts & 32 != 0 { 2 } else { 0 };
    let missing = !(facts | skip) & 31;
    if missing == 0 {
        READY
    } else {
        missing.trailing_zeros() as i32
    }
}

fn transition(event: i32, flags: i32, waiting: i32) -> i32 {
    let active = flags & ACTIVE != 0;
    match event {
        1 => {
            // explicit Start or Continue
            if flags & LEASE == 0 || active {
                NONE
            } else if waiting >= 0 || flags & BUSY != 0 {
                ALREADY_WAITING
            } else {
                CONTINUE
            }
        }
        2 => {
            if flags & SAME_RUN == 0 {
                OLD_RUN
            } else {
                PAUSE
            }
        }
        3 => {
            // resume / queued step after system callback
            if !active || waiting >= 0 || flags & (LEASE | RESUMED) != LEASE | RESUMED {
                NONE
            } else if flags & SAME_DEVICE == 0 {
                DIFFERENT_DEVICE
            } else {
                CONTINUE
            }
        }
        4 => {
            // return from the system permission dialog or settings
            if waiting < 0 || waiting == BACKGROUND {
                NONE
            } else if !active {
                CLEAR
            } else if flags & SAME_DEVICE == 0 {
                DIFFERENT_DEVICE
            } else if flags & GRANTED == 0 {
                DENIED
            } else {
                CONTINUE
            }
        }
        5 => {
            if active && waiting < 0 {
                PAUSE
            } else {
                NONE
            }
        }
        6 => {
            if waiting == BACKGROUND {
                CLEAR
            } else if waiting >= 0 {
                CONTINUE
            } else {
                NONE
            }
        }
        _ => NONE,
    }
}

fn controls(flags: i32) -> i32 {
    let needs_pair = flags & 1 != 0;
    let active = flags & 2 != 0;
    let complete = flags & 4 != 0;
    let waiting = flags & 8 != 0;
    let working = flags & 16 != 0;
    let ready = flags & 32 != 0;
    let mut shown = if needs_pair { 1 } else { 0 };
    if active {
        shown |= 2;
    } else if !complete && !needs_pair {
        shown |= 4;
    }
    let enabled = if working {
        0
    } else if !ready {
        shown & 1
    } else if waiting {
        shown & !4
    } else {
        shown
    };
    shown | (enabled << 8)
}

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriSetup_next(
    _: *mut JNIEnv,
    _: jobject,
    facts: jint,
) -> jint {
    next(facts)
}

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriSetup_transition(
    _: *mut JNIEnv,
    _: jobject,
    event: jint,
    flags: jint,
    waiting: jint,
) -> jint {
    transition(event, flags, waiting)
}

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriSetup_controls(
    _: *mut JNIEnv,
    _: jobject,
    flags: jint,
) -> jint {
    controls(flags)
}

// Coordinates are physical pixels. Android measures the real system font;
// the original 12dp gap, 6dp wrap and 14dp vertical inset are preserved.
fn row_layout(v: &mut [i32; 24]) -> bool {
    if !(1..=16384).contains(&v[0])
        || !(100..=12000).contains(&v[1])
        || v[2..7].iter().any(|n| !(0..=1_000_000).contains(n))
    {
        return false;
    }
    let (w, density, heading, h, chip, c, detail, working) =
        (v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7] != 0);
    let dp = |value: i32| (density * value + 500) / 1000;
    let wrap = heading + chip + dp(12) > w;
    let first = if wrap { h } else { h.max(c) };
    let y = dp(14);
    let (x2, y2) = if wrap {
        (0, y + first + dp(6))
    } else {
        (w - chip, y + (first - c) / 2)
    };
    let bottom = if wrap { y2 + c } else { y + first };
    let detail_y = bottom + dp(6);
    let progress_y = detail_y + detail + if working { dp(10) } else { 0 };
    let progress_h = if working { dp(4) } else { 0 };
    v[..4].copy_from_slice(&[0, y + (first - h) / 2, heading.min(w), h]);
    v[4..8].copy_from_slice(&[x2, y2, chip.min(w), c]);
    v[8..12].copy_from_slice(&[0, detail_y, w, detail]);
    v[12..16].copy_from_slice(&[0, progress_y, w, progress_h]);
    // Round the combined 14 + 6 + 14 dp body inset once. Rounding
    // every gap separately made five rows drift by several pixels.
    v[16] = progress_y + progress_h + dp(34) - dp(14) - dp(6);
    true
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriSetup_layout(
    env: *mut JNIEnv,
    _: jobject,
    values: jni_sys::jintArray,
) -> jni_sys::jboolean {
    let api = unsafe { &**env };
    let (Some(len), Some(read), Some(write)) = (
        api.GetArrayLength,
        api.GetIntArrayRegion,
        api.SetIntArrayRegion,
    ) else {
        return 0;
    };
    if values.is_null() || unsafe { len(env, values) } != 24 {
        return 0;
    }
    // SAFETY: both buffers have 24 words. No pointer escapes the call.
    let mut words = [0i32; 24];
    unsafe { read(env, values, 0, 8, words.as_mut_ptr()) };
    if !row_layout(&mut words) {
        return 0;
    }
    unsafe { write(env, values, 0, 17, words.as_ptr()) };
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_background_or_stale_system_callback_starts_a_step() {
        for flags in 0..128 {
            for step in -1..=READY {
                let advance = transition(3, flags, step);
                if advance == CONTINUE {
                    assert_eq!(step, -1);
                    assert_eq!(flags & 15, 15);
                }
                if transition(4, flags, step) == CONTINUE {
                    assert_eq!(
                        flags & (ACTIVE | SAME_DEVICE | GRANTED),
                        ACTIVE | SAME_DEVICE | GRANTED
                    );
                    assert!(step >= 0 && step != BACKGROUND);
                }
            }
        }
    }

    #[test]
    fn large_accessibility_labels_wrap_without_overlapping_progress() {
        for w in [220, 480] {
            let mut values = [0; 24];
            values[..8].copy_from_slice(&[w, 1000, 160, 30, 85, 26, 40, 1]);
            assert!(row_layout(&mut values));
            assert_eq!(values[5] > values[1] + values[3], w < 300);
            assert!(values[9] > values[5] + values[7]);
            assert_eq!(values[16], values[13] + values[15] + 14);
        }
    }

    #[test]
    fn controller_never_enables_unavailable_actions() {
        for flags in 0..64 {
            let ui = controls(flags);
            let enabled = ui >> 8;
            assert_eq!(enabled & !(ui & 255), 0);
            if flags & 16 != 0 {
                assert_eq!(enabled, 0);
            }
            if flags & 8 != 0 || flags & 32 == 0 {
                assert_eq!(enabled & 4, 0);
            }
            if flags & 32 != 0 {
                assert_ne!(next(flags), 1);
            }
        }
    }
}
