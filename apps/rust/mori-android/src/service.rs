//! Plan the lifetime of the shared Android peer connections. An Activity
//! and the foreground service each own a lease. Losing one must not tear
//! down live channels held by the other.
use jni_sys::{jint, jlong, jobject, JNIEnv};

const VISIBLE: i32 = 1;
const RUNNING: i32 = 2;
const WANTED: i32 = 4;
const PAIRED: i32 = 8;
const PERMITTED: i32 = 16;
const NETWORK: i32 = 32;
const FILES: i32 = 64;
const SYNC: i32 = 128;
const CURRENT: i32 = 256;
const WAKE: i32 = 512;

const OPEN: i32 = 0;
const RELEASE: i32 = 1;
const RESTORE: i32 = 2;
const RECOVER: i32 = 3;
const RECHECK: i32 = 4;

const WATCH_NETWORK: i32 = 1;
const PROBE: i32 = 2;
const PRESENCE: i32 = 4;
const START_FILES: i32 = 8;
const START_SYNC: i32 = 16;
const SIGNAL: i32 = 32;
const STOP: i32 = 64;
const START_SERVICE: i32 = 128;

fn plan(event: i32, bits: i32, watch: i64, epoch: i64) -> i32 {
    if bits & !1023 != 0 {
        return 0;
    }
    let has = |mask| bits & mask == mask;
    let files = has(FILES | CURRENT) && watch == epoch && epoch > 0;
    let missing = (!files as i32) * START_FILES + (!has(SYNC) as i32) * START_SYNC;
    match event {
        OPEN if has(VISIBLE) => {
            if !has(PAIRED) {
                WATCH_NETWORK
            } else {
                // An already running background owner may be in the long
                // retry interval. Opening the app should not wait for it.
                let retry = if has(NETWORK) && missing != 0 {
                    SIGNAL
                } else {
                    0
                };
                WATCH_NETWORK | PRESENCE | missing | retry
            }
        }
        RELEASE if bits & (VISIBLE | RUNNING) == 0 => STOP,
        RESTORE if !has(RUNNING) && has(WANTED | PAIRED | PERMITTED) => START_SERVICE,
        RECOVER if has(RUNNING | WANTED | PAIRED) && (has(WAKE) || missing != 0) => {
            WATCH_NETWORK | PROBE
        }
        RECHECK if has(RUNNING | WANTED | PAIRED | NETWORK) => {
            PRESENCE | missing | if has(WAKE) && missing != 0 { SIGNAL } else { 0 }
        }
        _ => 0,
    }
}

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriLink_service(
    _: *mut JNIEnv,
    _: jobject,
    event: jint,
    bits: jint,
    watch: jlong,
    epoch: jlong,
) -> jint {
    plan(event, bits, watch, epoch)
}

// Authenticated device watch. Only the owning attempt may update presence.
// A remembered computer can request selection without waking other peers.
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriLink_presence(
    _: *mut JNIEnv,
    _: jobject,
    bits: jint,
    ticket: jlong,
    generation: jlong,
) -> jint {
    const OWNER: i32 = 1;
    const FIRST: i32 = 2;
    const ACTIVE: i32 = 4;
    const SELECTED: i32 = 8;
    const RETRY: i32 = 16;
    const SELECT: i32 = 32;
    const NAME_CHANGED: i32 = 64;
    const ENDPOINT_CHANGED: i32 = 128;
    if bits & !255 != 0 || !crate::connection::can_publish(bits & OWNER != 0, ticket, generation) {
        return 0;
    }
    let has = |mask| bits & mask == mask;
    let mut actions = 1; // online
    if has(NAME_CHANGED) || has(FIRST | ENDPOINT_CHANGED) {
        actions |= 2;
    }
    if has(ACTIVE) && !has(SELECTED) {
        actions |= 4;
    }
    if has(ACTIVE | FIRST) || has(ACTIVE | SELECTED | RETRY) {
        actions |= 8;
    }
    if has(SELECTED | SELECT) {
        actions |= 16;
    }
    if has(ACTIVE | SELECTED | RETRY) {
        actions |= 32;
    }
    actions
}

#[test]
fn leases_network_and_epoch_limit_recovery() {
    let ready = RUNNING | WANTED | PAIRED | NETWORK | CURRENT | FILES | SYNC;
    assert_eq!(plan(OPEN, ready | VISIBLE, 2, 2), WATCH_NETWORK | PRESENCE);
    assert_eq!(
        plan(OPEN, ready | VISIBLE, 1, 2),
        WATCH_NETWORK | PRESENCE | START_FILES | SIGNAL
    );
    assert_eq!(
        plan(OPEN, (ready | VISIBLE) & !NETWORK, 1, 2),
        WATCH_NETWORK | PRESENCE | START_FILES
    );
    assert_eq!(plan(RELEASE, RUNNING, 0, 1), 0);
    assert_eq!(plan(RELEASE, VISIBLE, 0, 1), 0);
    assert_eq!(plan(RELEASE, 0, 0, 1), STOP);
    assert_eq!(plan(RECOVER, ready, 2, 2), 0);
    assert_eq!(plan(RECOVER, ready, 1, 2), WATCH_NETWORK | PROBE);
    assert_eq!(
        plan(RECHECK, ready | WAKE, 1, 2),
        PRESENCE | START_FILES | SIGNAL
    );
    assert_eq!(plan(RECHECK, ready & !NETWORK, 1, 2), 0);
    assert_eq!(plan(RECHECK, ready & !SYNC, 2, 2), PRESENCE | START_SYNC);
    assert_eq!(plan(RESTORE, WANTED | PAIRED, 0, 1), 0);
    assert_eq!(
        plan(RESTORE, WANTED | PAIRED | PERMITTED, 0, 1),
        START_SERVICE
    );
    assert_eq!(plan(RESTORE, ready | PERMITTED, 1, 1), 0);
}
