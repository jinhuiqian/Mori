//! The shared crate works on integer-only metadata. JNI copies bounded array
//! regions, never thread-local Java pointers or payloads, and never pins memory
//! while sorting. Keep the Android copy-back size limited to the result.
use jni_sys::{jint, jlong, jlongArray, jobject, JNIEnv};
use mori_sync::{INVALID, MAX_CLIPBOARD_WORDS, MAX_PRUNE_WORDS, MAX_TODO_WORDS};

pub(crate) unsafe fn process(
    env: *mut JNIEnv,
    array: jlongArray,
    used: jint,
    limit: usize,
    result_header: usize,
    result_fields: usize,
    plan: impl FnOnce(&mut [i64]) -> i32,
) -> i32 {
    if used < 0 || used as usize > limit || array.is_null() {
        return INVALID;
    }
    let api = unsafe { &**env };
    let (Some(len), Some(read), Some(write)) = (
        api.GetArrayLength,
        api.GetLongArrayRegion,
        api.SetLongArrayRegion,
    ) else {
        return INVALID;
    };
    if unsafe { len(env, array) } < used {
        return INVALID;
    }
    let mut words = vec![0i64; used as usize];
    if used != 0 {
        // SAFETY: the Java array contains at least used elements and the
        // destination has exactly that size. No reference outlives the call.
        unsafe { read(env, array, 0, used, words.as_mut_ptr()) };
    }
    let count = plan(&mut words);
    if count < 0 {
        return count;
    }
    let changed = result_header + count as usize * result_fields;
    if changed > words.len() {
        return INVALID;
    }
    if changed != 0 {
        // SAFETY: proof above covers the compact output and the Java array.
        unsafe { write(env, array, 0, changed as jint, words.as_ptr()) };
    }
    count
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriSync_exchange(
    env: *mut JNIEnv,
    _: jobject,
    state: jlongArray,
    history: jni_sys::jboolean,
    event: jint,
    index: jlong,
    value: jlong,
) -> jint {
    use mori_sync::{ExchangeCursor, EXCHANGE_WORDS, MAX_HISTORY_COST, MAX_WIRE_BYTES};
    let api = unsafe { &**env };
    let (Some(len), Some(read), Some(write), Some(pending)) = (
        api.GetArrayLength,
        api.GetLongArrayRegion,
        api.SetLongArrayRegion,
        api.ExceptionCheck,
    ) else {
        return INVALID;
    };
    const N: jint = EXCHANGE_WORDS as jint;
    if state.is_null() || unsafe { len(env, state) } != N {
        return INVALID;
    }
    let mut words = [0; EXCHANGE_WORDS];
    // The exchange monitor protects this fixed-size, per-connection array.
    unsafe { read(env, state, 0, N, words.as_mut_ptr()) }
    if unsafe { pending(env) } != 0 {
        return INVALID;
    }
    let history = history != 0;
    let Some(mut cursor) = ExchangeCursor::restore(words, history) else {
        return INVALID;
    };
    let action = match event {
        0 => cursor.offer(history, index).map(|_| false),
        1 => cursor.next_row(index),
        2 => cursor.acknowledge().map(|_| false),
        3 => cursor.begin(history, index, value).map(|_| false),
        4 => cursor
            .receive(
                index,
                value,
                if history {
                    MAX_HISTORY_COST
                } else {
                    MAX_WIRE_BYTES
                },
            )
            .map(|_| false),
        5 => cursor.finish().map(|_| false),
        _ => None,
    };
    let Some(emit_end) = action else {
        return INVALID;
    };
    unsafe { write(env, state, 0, N, cursor.words().as_ptr()) }
    i32::from(emit_end)
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriSync_mergeClipboard(
    env: *mut JNIEnv,
    _: jobject,
    data: jlongArray,
    used: jint,
    now: jlong,
) -> jint {
    unsafe {
        process(env, data, used, MAX_CLIPBOARD_WORDS, 10, 5, |words| {
            mori_sync::clipboard_merge(words, now)
        })
    }
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriSync_pruneClipboard(
    env: *mut JNIEnv,
    _: jobject,
    data: jlongArray,
    used: jint,
    now: jlong,
) -> jint {
    unsafe {
        process(env, data, used, MAX_PRUNE_WORDS, 0, 1, |words| {
            mori_sync::clipboard_prune(words, now)
        })
    }
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriSync_mergeTodos(
    env: *mut JNIEnv,
    _: jobject,
    data: jlongArray,
    used: jint,
) -> jint {
    unsafe { process(env, data, used, MAX_TODO_WORDS, 0, 1, mori_sync::todo_merge) }
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriSync_clipboardDelivery(
    env: *mut JNIEnv,
    _: jobject,
    state: jlongArray,
    event: jint,
    argument: jlong,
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
    const N: i32 = mori_sync::DELIVERY_WORDS as i32;
    if state.is_null() || unsafe { len(env, state) } != N {
        return INVALID;
    }
    // SAFETY: this private per-session array is synchronized by the Kotlin
    // delivery owner. The array length equals the storage for both copies.
    let mut words = [0i64; mori_sync::DELIVERY_WORDS];
    unsafe { read(env, state, 0, N, words.as_mut_ptr()) }
    let result = mori_sync::clipboard_delivery(&mut words, event, argument, flags);
    if result >= 0 {
        unsafe { write(env, state, 0, N, words.as_ptr()) }
    }
    result
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriSync_companionOutbox(
    env: *mut JNIEnv,
    _: jobject,
    state: jlongArray,
    event: jint,
    kind: jint,
    bytes: jint,
    mask: jlong,
) -> jint {
    let api = unsafe { &**env };
    let (Some(len), Some(read), Some(write)) = (
        api.GetArrayLength,
        api.GetLongArrayRegion,
        api.SetLongArrayRegion,
    ) else {
        return -4;
    };
    const N: i32 = mori_sync::OUTBOX_WORDS as i32;
    if state.is_null() || unsafe { len(env, state) } != N {
        return -4;
    }
    // SAFETY: the Java owner serializes its own control array. JNI copies
    // only the length validated above into and out of a bounded stack record.
    let mut words = [0i64; mori_sync::OUTBOX_WORDS];
    unsafe { read(env, state, 0, N, words.as_mut_ptr()) }
    let result = mori_sync::companion_outbox(&mut words, event, kind, bytes, mask);
    if result >= 0 {
        unsafe { write(env, state, 0, N, words.as_ptr()) }
    }
    result
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriSync_pendingPage(
    env: *mut JNIEnv,
    _: jobject,
    data: jlongArray,
    used: jint,
) -> jint {
    unsafe {
        process(
            env,
            data,
            used,
            mori_sync::MAX_PENDING_WORDS,
            3,
            3,
            mori_sync::pending_page,
        )
    }
}
