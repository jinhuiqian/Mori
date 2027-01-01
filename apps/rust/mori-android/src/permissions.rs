//! The activity owns OS permission dialogs. These decisions can only resume
//! an action on its original page, computer and connection generation.
use jni_sys::{jint, jlong, jobject, JNIEnv};

const READY: i32 = 1;
const VISIBLE: i32 = 2;
const UNLOCKED: i32 = 4;
const SAME_PEER: i32 = 8;
const SAME_PAGE: i32 = 16;
const DISPOSED: i32 = 32;
const RETURNED: i32 = 64;

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriPermissions_resume(
    _: *mut JNIEnv,
    _: jobject,
    flags: jint,
    expected: jlong,
    current: jlong,
) -> jint {
    if flags & !127 != 0 || flags & DISPOSED != 0 || expected <= 0 {
        return -1;
    }
    if flags & READY == 0 {
        return 0;
    }
    if flags & SAME_PEER == 0 || expected != current {
        return -2;
    }
    if flags & SAME_PAGE == 0 {
        return -1;
    }
    if flags & (VISIBLE | UNLOCKED | RETURNED) != VISIBLE | UNLOCKED | RETURNED {
        return 0;
    }
    1
}

// The connection banner must never depend on either optional message grant.
// Low two bits: missing core permissions. Other bits select the original
// before-pairing, ready, guide, verification and fallback controls.
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriPermissions_settings(
    _: *mut JNIEnv,
    _: jobject,
    bits: jint,
) -> jint {
    const PAIRED: i32 = 1;
    const NOTIFICATIONS: i32 = 2;
    const BATTERY: i32 = 4;
    const WANTED: i32 = 8;
    const RUNNING: i32 = 16;
    const ACTIVE: i32 = 32;
    const WAITING: i32 = 64;
    const SMS: i32 = 128;
    const LISTENER: i32 = 256;
    if bits & !511 != 0 {
        return 0;
    }
    let has = |f| bits & f == f;
    let mut plan = i32::from(!has(NOTIFICATIONS)) + i32::from(!has(BATTERY));
    if bits & (PAIRED | RUNNING | ACTIVE | WAITING) == 0 {
        plan |= 4;
    }
    if has(PAIRED | NOTIFICATIONS | BATTERY | WANTED | RUNNING) {
        plan |= 8;
    } else if has(ACTIVE) {
        plan |= 16;
    } else if has(PAIRED) && !has(WAITING) {
        plan |= 32;
    }
    if bits & (SMS | LISTENER) != 0 {
        plan |= 64;
    }
    if !has(SMS) || has(LISTENER) {
        plan |= 128;
    }
    plan
}

// 0 already usable, 1 Android runtime prompt, 2 app-specific settings.
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriPermissions_route(
    _: *mut JNIEnv,
    _: jobject,
    bits: jint,
) -> jint {
    const RUNTIME: i32 = 1;
    const GRANTED: i32 = 2;
    const ENABLED: i32 = 4;
    const ASKED: i32 = 8;
    const RATIONALE: i32 = 16;
    if bits & !31 != 0 {
        return 2;
    }
    if bits & RUNTIME != 0 && bits & GRANTED == 0 {
        if bits & ASKED == 0 || bits & RATIONALE != 0 {
            1
        } else {
            2
        }
    } else if bits & ENABLED != 0 {
        0
    } else {
        2
    }
}
