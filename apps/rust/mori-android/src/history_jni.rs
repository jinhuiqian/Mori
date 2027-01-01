//! Read-only JNI view. The caller filters protected entries first.
use jni_sys::{jint, jlong, jobject, jstring, JNIEnv};
use mori_workspace::history::tools;

fn public_text(env: *mut JNIEnv, text: jstring) -> Option<String> {
    if text.is_null() {
        return None;
    }
    unsafe {
        let api = &**env;
        let n = api.GetStringLength?(env, text);
        if !(1..=16384).contains(&n) {
            return None;
        }
        let mut data = vec![0u16; n as usize];
        api.GetStringRegion?(env, text, 0, n, data.as_mut_ptr());
        String::from_utf16(&data).ok()
    }
}
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriHistoryText_formats(
    env: *mut JNIEnv,
    _: jobject,
    text: jstring,
) -> jint {
    public_text(env, text).map_or(0, |s| tools::available(&s))
}
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriHistoryText_swatch(
    env: *mut JNIEnv,
    _: jobject,
    text: jstring,
) -> jlong {
    public_text(env, text)
        .and_then(|s| tools::argb(&s.encode_utf16().collect::<Vec<_>>()))
        .map_or(-1, i64::from)
}
#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriHistoryText_formatted(
    env: *mut JNIEnv,
    _: jobject,
    text: jstring,
    kind: jint,
) -> jstring {
    let Some(value) = public_text(env, text).and_then(|s| tools::transform(&s, kind)) else {
        return std::ptr::null_mut();
    };
    let utf16 = value.encode_utf16().collect::<Vec<_>>();
    unsafe {
        let Some(make) = (**env).NewString else {
            return std::ptr::null_mut();
        };
        make(env, utf16.as_ptr(), utf16.len() as jint)
    }
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriHistoryText_inspect(
    env: *mut JNIEnv,
    _: jobject,
    text: jstring,
) -> jint {
    if text.is_null() {
        return 0;
    }
    let api = unsafe { &**env };
    let (Some(length), Some(get), Some(release)) = (
        api.GetStringLength,
        api.GetStringChars,
        api.ReleaseStringChars,
    ) else {
        return 0;
    };
    let n = unsafe { length(env, text) };
    if n <= 0 {
        return 0;
    }
    let chars = unsafe { get(env, text, std::ptr::null_mut()) };
    if chars.is_null() {
        return 0;
    }
    let value = mori_workspace::history::summary(
        unsafe { std::slice::from_raw_parts(chars, n as usize) },
        true,
    );
    unsafe { release(env, text, chars) };
    value
}
