use crate::connection as link;
use jni_sys::{jboolean, jint, jlong, jobject, JNIEnv};

// No JNI calls, object handles or memory copies are needed for link policy.
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriLink_transition(
    _: *mut JNIEnv,
    _: jobject,
    state: jlong,
    ticket: jlong,
    event: jint,
) -> jlong {
    link::transition(state, ticket, event)
}

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriLink_canPublish(
    _: *mut JNIEnv,
    _: jobject,
    same: jboolean,
    expected: jlong,
    current: jlong,
) -> jboolean {
    link::can_publish(same != 0, expected, current) as jboolean
}

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriLink_nextDelay(
    _: *mut JNIEnv,
    _: jobject,
    current: jlong,
) -> jlong {
    link::next_delay(current)
}

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriLink_manualRetry(
    _: *mut JNIEnv,
    _: jobject,
    paired: jboolean,
    active: jboolean,
    available: jboolean,
    last: jlong,
    now: jlong,
) -> jint {
    link::manual_retry(paired != 0, active != 0, available != 0, last, now)
}

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriLink_route(
    _: *mut JNIEnv,
    _: jobject,
    active: jboolean,
    paired: jboolean,
    changed: jboolean,
    new_path: jboolean,
    available: jboolean,
) -> jint {
    link::route(
        active != 0,
        paired != 0,
        changed != 0,
        new_path != 0,
        available != 0,
    )
}

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriLink_health(
    _: *mut JNIEnv,
    _: jobject,
    facts: jint,
    watch_epoch: jlong,
    selected_epoch: jlong,
    error: jint,
) -> jint {
    link::health(facts, watch_epoch, selected_epoch, error)
}

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriLink_notification(
    _: *mut JNIEnv,
    _: jobject,
    online: jboolean,
    clipboard: jboolean,
    pending: jint,
    locked: jboolean,
) -> jlong {
    link::notification(online != 0, clipboard != 0, pending, locked != 0)
}

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriLink_syncStatus(
    _: *mut JNIEnv,
    _: jobject,
    connected: jboolean,
    version: jint,
    blocked: jboolean,
) -> jint {
    link::sync_status(connected != 0, version, blocked != 0)
}
