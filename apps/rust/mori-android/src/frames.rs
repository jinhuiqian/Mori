//! Only for newline-delimited control streams. The byte budget includes LF.
//! JNI never holds a borrowed buffer across a read, allocation or callback.
use jni_sys::{jbyteArray, jint, jobject, JNIEnv, JNI_ABORT};

fn boundary(chunk: &[u8], partial: usize, short: bool) -> i32 {
    let limit = if short {
        8192
    } else {
        mori_sync::MAX_PACKET as usize
    };
    let room = limit.saturating_sub(partial);
    if let Some(pos) = chunk.iter().take(room).position(|&c| c == b'\n') {
        (pos + 1) as i32
    } else if chunk.len() >= room {
        -1
    } else {
        0
    }
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriFrames_boundary(
    env: *mut JNIEnv,
    _: jobject,
    buffer: jbyteArray,
    start: jint,
    end: jint,
    partial: jint,
    short: jni_sys::jboolean,
) -> jint {
    if buffer.is_null() || start < 0 || end <= start || end - start > 8192 || partial < 0 {
        return -1;
    }
    // SAFETY: the JVM supplies the live array for this synchronous call.
    // Validate the range before pinning. The critical section only scans
    // this small read-only slice, without calling back into the VM.
    unsafe {
        let api = &**env;
        let (Some(len), Some(pin), Some(release)) = (
            api.GetArrayLength,
            api.GetPrimitiveArrayCritical,
            api.ReleasePrimitiveArrayCritical,
        ) else {
            return -1;
        };
        if end > len(env, buffer) {
            return -1;
        }
        let bytes = pin(env, buffer, std::ptr::null_mut());
        if bytes.is_null() {
            return -1;
        }
        let chunk = std::slice::from_raw_parts(
            bytes.cast::<u8>().add(start as usize),
            (end - start) as usize,
        );
        let result = boundary(chunk, partial as usize, short != 0);
        release(env, buffer, bytes, JNI_ABORT);
        result
    }
}
