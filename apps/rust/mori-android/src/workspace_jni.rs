//! JNI adapters for the workspace policy. No encoded request, lease, device
//! identifier or user text is copied into the policy module.
use crate::workspace as core;
use jni_sys::{jboolean, jint, jlong, jlongArray, jobject, jstring, JNIEnv};

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriWorkspace_route(
    env: *mut JNIEnv,
    _: jobject,
    name: jstring,
    version: jboolean,
    id_length: jint,
) -> jint {
    if name.is_null() {
        return -1;
    }
    let api = unsafe { &**env };
    let (Some(len), Some(read)) = (api.GetStringLength, api.GetStringRegion) else {
        return -1;
    };
    // Every public command is ASCII. Preserve unknown family prefixes, but
    // never let a non-ASCII suffix alias the name of a supported operation.
    let n = unsafe { len(env, name) }.clamp(0, 96);
    let mut utf16 = [0u16; 96];
    if n != 0 {
        unsafe { read(env, name, 0, n, utf16.as_mut_ptr()) }
    }
    let mut ascii = [0u8; 96];
    for i in 0..n as usize {
        ascii[i] = if utf16[i] < 128 { utf16[i] as u8 } else { b'?' }
    }
    core::route(
        std::str::from_utf8(&ascii[..n as usize]).unwrap_or(""),
        version != 0,
        id_length,
    )
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriWorkspace_event(
    env: *mut JNIEnv,
    _: jobject,
    array: jlongArray,
    op: jint,
    a: jlong,
    b: jlong,
    flag: jboolean,
) -> jlong {
    let api = unsafe { &**env };
    let (Some(len), Some(read), Some(write)) = (
        api.GetArrayLength,
        api.GetLongArrayRegion,
        api.SetLongArrayRegion,
    ) else {
        return -1;
    };
    const N: i32 = core::MAILBOX as i32;
    if array.is_null() || unsafe { len(env, array) } != N {
        return -1;
    }
    // SAFETY: exact-length region copies from the Kotlin owner's synchronized
    // state. No reference, Java array or native allocation is retained.
    let mut state = [0i64; core::MAILBOX];
    unsafe { read(env, array, 0, N, state.as_mut_ptr()) }
    let result = core::event(&mut state, op, a, b, flag != 0);
    if result >= 0 {
        unsafe { write(env, array, 0, N, state.as_ptr()) }
    }
    result
}

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriWorkspace_current(
    _: *mut JNIEnv,
    _: jobject,
    same: jboolean,
    expected: jlong,
    now: jlong,
) -> jboolean {
    core::current(same != 0, expected, now) as jboolean
}

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriWorkspace_page(
    _: *mut JNIEnv,
    _: jobject,
    bits: jint,
) -> jint {
    core::initial_page(bits)
}

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriWorkspace_fileRoute(
    _: *mut JNIEnv,
    _: jobject,
    flags: jint,
) -> jint {
    core::file_route(flags)
}

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriWorkspace_snapshot(
    _: *mut JNIEnv,
    _: jobject,
    flags: jint,
    visibility: jlong,
    current: jlong,
) -> jint {
    core::snapshot(flags, visibility, current)
}

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriWorkspace_routeState(
    _: *mut JNIEnv,
    _: jobject,
    flags: jint,
    expected: jlong,
    current: jlong,
) -> jint {
    core::route_readiness(flags, expected, current)
}

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriWorkspace_sameRequest(
    _: *mut JNIEnv,
    _: jobject,
    sequence: jlong,
    route: jlong,
    current: jlong,
    current_route: jlong,
) -> jboolean {
    core::same_request(sequence, route, current, current_route) as jboolean
}
