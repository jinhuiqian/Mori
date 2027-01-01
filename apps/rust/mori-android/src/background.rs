//! Policies for Android's background service and in-memory delivery queue.
//! No message contents, credentials or platform handles are passed in.
use jni_sys::{jint, jlong, jobject, JNIEnv};

const LIVE: i32 = 1;
const WANTED: i32 = 2;
const PAIRED: i32 = 4;
const PERMISSION: i32 = 8;
const OWNER: i32 = 16;
const STOP: i32 = 0;
const START: i32 = 1;
const RESTORE: i32 = 2;
const REFRESH: i32 = 3;
const STICKY: i32 = 4;

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriBackground_service(
    _: *mut JNIEnv,
    _: jobject,
    event: jint,
    facts: jint,
) -> jint {
    if facts & !31 != 0 || facts & OWNER == 0 {
        return 0;
    }
    let has = |mask| facts & mask == mask;
    match event {
        STOP => 1,  // explicit disable
        START => 2, // explicit enable
        REFRESH if has(LIVE | WANTED) => 3,
        RESTORE | REFRESH | STICKY if has(WANTED | PAIRED | PERMISSION) => 4,
        _ => 0,
    }
}

const TTL: i64 = 60_000;
const RETAIN: i64 = 120_000;
const RETRY: i64 = 3_000;
fn age(now: i64, start: i64) -> Option<i64> {
    (start >= 0 && now >= start).then(|| now - start)
}

// Queue operations: 0 admission, 1 attempt, 2 retry delay, 3 dedup window,
// 4 foreground/background ownership. Only linear elapsed time is accepted.
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriBackground_delivery(
    _: *mut JNIEnv,
    _: jobject,
    event: jint,
    now: jlong,
    created: jlong,
    bits: jint,
) -> jint {
    if event == 4 {
        return (bits & 3 != 0 && bits & !3 == 0) as i32;
    }
    let Some(elapsed) = age(now, created) else {
        return 0;
    };
    if event == 3 {
        return (elapsed < RETAIN) as i32;
    }
    if elapsed >= TTL {
        return 0;
    }
    match event {
        0 if (0..8).contains(&bits) => 1,
        1 if bits == 7 => 1, // enabled, same peer, task still owns the queued item
        2 if bits == 7 => RETRY.min(TTL - elapsed) as i32,
        _ => 0,
    }
}
