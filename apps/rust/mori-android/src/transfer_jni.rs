//! Transfer JNI passes bounded protocol tags and scalar state, never file
//! contents, identifiers, account credentials or destination paths.
#![allow(non_snake_case)]
use crate::transfer::{self as core, Flow, Selection, INVALID, WORDS};
use jni_sys::{jboolean, jint, jlong, jlongArray, jobject, jstring, JNIEnv};

/// Read a short protocol tag from the VM with no modified UTF-8 lifetime.
unsafe fn tag(env: *mut JNIEnv, text: jstring, bytes: &mut [u8; 48]) -> &str {
    if text.is_null() {
        return "";
    }
    // SAFETY: these values are non-null Java Strings, and GetStringRegion
    // copies exactly the bounded number of UTF-16 units into our local array.
    let api = unsafe { &**env };
    let (Some(len), Some(read)) = (api.GetStringLength, api.GetStringRegion) else {
        return "";
    };
    let n = unsafe { len(env, text) };
    if !(1..=48).contains(&n) {
        return "";
    }
    let mut chars = [0_u16; 48];
    unsafe { read(env, text, 0, n, chars.as_mut_ptr()) }
    for i in 0..n as usize {
        if chars[i] > 127 {
            return "";
        }
        bytes[i] = chars[i] as u8;
    }
    std::str::from_utf8(&bytes[..n as usize]).unwrap_or("")
}

/// The private six-word record belongs to a single coroutine. Copy by
/// region, release all Java references on return and never pin the payload.
#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriTransfer_step(
    env: *mut JNIEnv,
    _: jobject,
    words: jlongArray,
    command: jint,
    a: jlong,
    b: jlong,
    flags: jint,
) -> jint {
    let api = unsafe { &**env };
    let (Some(len), Some(read), Some(write)) = (
        api.GetArrayLength,
        api.GetLongArrayRegion,
        api.SetLongArrayRegion,
    ) else {
        return INVALID;
    };
    if words.is_null() || unsafe { len(env, words) } != WORDS as i32 {
        return INVALID;
    }
    let mut raw = [0i64; WORDS];
    // SAFETY: length above is exact and both copies are bounded and local.
    unsafe { read(env, words, 0, WORDS as i32, raw.as_mut_ptr()) }
    let Some(mut flow) = Flow::from_words(raw) else {
        return INVALID;
    };
    let yes = flags & 1 != 0;
    let result = match command {
        1 => flow.upload_ready(yes, a),
        2 => flow.prefix(yes),
        3 => flow.add(a.try_into().unwrap_or(-1), b),
        4 => flow.flushed(),
        5 => flow.receipt(yes, flags & 2 != 0, a),
        6 => i32::from(flow.uncertain_legacy()),
        7 => flow.fetch(yes, a),
        8 => i32::from(flow.space(a)),
        9 => flow.download_ready(yes, flags & 2 != 0, a),
        10 => flow.verified(yes, flags & 2 != 0),
        11 => flow.progress(),
        _ => INVALID,
    };
    unsafe { write(env, words, 0, WORDS as i32, flow.words().as_ptr()) }
    result
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriTransfer_outgoingFailure(
    env: *mut JNIEnv,
    _: jobject,
    code: jstring,
    io: jboolean,
    connection: jboolean,
) -> jint {
    core::outgoing_failure(
        unsafe { tag(env, code, &mut [0; 48]) },
        io != 0,
        connection != 0,
    )
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriTransfer_incomingTransient(
    env: *mut JNIEnv,
    _: jobject,
    code: jstring,
    network_io: jboolean,
    disk_full: jboolean,
) -> jboolean {
    core::incoming_transient(
        unsafe { tag(env, code, &mut [0; 48]) },
        network_io != 0,
        disk_full != 0,
    ) as jboolean
}
#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriTransfer_jobFlags(
    env: *mut JNIEnv,
    _: jobject,
    phase: jstring,
    awaiting: jboolean,
) -> jint {
    core::job_flags(unsafe { tag(env, phase, &mut [0; 48]) }, awaiting != 0)
}
#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriTransfer_mayMark(
    env: *mut JNIEnv,
    _: jobject,
    current: jstring,
    next: jstring,
    same_owner: jboolean,
    same_wire: jboolean,
    retired_pair: jboolean,
) -> jboolean {
    core::may_mark(
        unsafe { tag(env, current, &mut [0; 48]) },
        unsafe { tag(env, next, &mut [0; 48]) },
        same_owner != 0,
        same_wire != 0,
        retired_pair != 0,
    ) as jboolean
}
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriTransfer_knownReceipt(
    _: *mut JNIEnv,
    _: jobject,
    peer_known: jboolean,
    same_peer: jboolean,
    same_hash: jboolean,
) -> jint {
    core::known_receipt(peer_known != 0, same_peer != 0, same_hash != 0)
}
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriTransfer_batchFlags(
    _: *mut JNIEnv,
    _: jobject,
    visible: jboolean,
    current: jboolean,
    busy: jboolean,
    empty: jboolean,
) -> jint {
    core::batch_flags(visible != 0, current != 0, busy != 0, empty != 0)
}
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriTransfer_backoff(
    _: *mut JNIEnv,
    _: jobject,
    attempts: jint,
) -> jlong {
    core::backoff(attempts)
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriTransfer_select(
    env: *mut JNIEnv,
    _: jobject,
    items: jlongArray,
    count: jint,
    network_after: jlong,
    now: jlong,
) -> jlong {
    let api = unsafe { &**env };
    let (Some(len), Some(read)) = (api.GetArrayLength, api.GetLongArrayRegion) else {
        return -1;
    };
    if items.is_null() || count < 0 || unsafe { len(env, items) } / 3 < count {
        return -1;
    }
    // Read in bounded batches instead of calling back into Java per item.
    let mut values = [0_i64; 3 * 64];
    let mut first = 0;
    let mut selection = Selection::default();
    while first < count {
        let n = (count - first).min(64);
        // SAFETY: count is validated against the array length, and n*3
        // cannot exceed the capacity of the temporary stack buffer.
        unsafe { read(env, items, first * 3, n * 3, values.as_mut_ptr()) }
        for (i, row) in values[..(n * 3) as usize].chunks_exact(3).enumerate() {
            selection.add(first + i as i32, row[0], row[1], row[2], network_after, now);
        }
        first += n;
    }
    selection.result(now)
}
