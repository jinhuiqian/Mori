//! Paired-computer transitions. Only slot numbers enter this module. The
//! Android system key and pairing URIs stay with the platform.
use jni_sys::{jint, jobject, JNIEnv};

const PAIR: i32 = 0;
const LOCAL: i32 = 1;
const REMOTE: i32 = 2;
const FULL: i32 = -1;
const MISSING: i32 = -2;
const INVALID: i32 = -3;
const INSERT_PREVIOUS: i32 = 1;
const SWITCH: i32 = 2;
const PENDING: i32 = 4;

// previous = -3 same as target, -2 no active computer, -1 pre-index pairing.
// The old active pairing and new pairing must both fit before either is saved.
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriComputers_plan(
    _: *mut JNIEnv,
    _: jobject,
    count: jint,
    previous: jint,
    target: jint,
    mode: jint,
) -> jint {
    if !(0..=8).contains(&count)
        || !(-3..count).contains(&previous)
        || !(-1..count).contains(&target)
        || !(PAIR..=REMOTE).contains(&mode)
        || previous >= 0 && previous == target
    {
        return INVALID;
    }
    if mode != PAIR && target < 0 {
        return MISSING;
    }
    let remember = previous == -1;
    if count + i32::from(remember) + i32::from(target < 0) > 8 {
        return FULL;
    }
    let mut flags = 0;
    if remember {
        flags |= INSERT_PREVIOUS;
    }
    if mode == PAIR || previous != -3 {
        flags |= SWITCH;
    }
    if mode == LOCAL {
        flags |= PENDING;
    }
    flags
}
