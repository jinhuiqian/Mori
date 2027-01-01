//! Android draft and picker lifetime. Each editor has a private request;
//! Uri grants, the temporary camera file and the draft stay on Android.
#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriEditor_order(
    env: *mut JNIEnv,
    _: jobject,
    count: jint,
    from: jint,
    to: jint,
    visible: jintArray,
) -> jintArray {
    let output = || -> Option<jintArray> {
        if !(2..=1000).contains(&count) {
            return None;
        }
        let mut flags = Vec::new();
        if !visible.is_null() {
            let jni = unsafe { &**env };
            if unsafe { jni.GetArrayLength?(env, visible) } != count {
                return None;
            }
            flags.resize(count as usize, 0);
            unsafe { jni.GetIntArrayRegion?(env, visible, 0, count, flags.as_mut_ptr()) }
            if unsafe { jni.ExceptionCheck?(env) } != 0 || flags.iter().any(|n| !matches!(n, 0 | 1))
            {
                return None;
            }
        }
        let order =
            mori_workspace::task_order::moved(count as usize, from as usize, to as usize, |i| {
                flags.is_empty() || flags[i] == 1
            })?;
        let api = unsafe { &**env };
        let ret = unsafe { api.NewIntArray?(env, count) };
        if ret.is_null() {
            return None;
        }
        let values = order.into_iter().map(|k| k as jint).collect::<Vec<_>>();
        unsafe { api.SetIntArrayRegion?(env, ret, 0, count, values.as_ptr()) }
        Some(ret)
    };
    output().unwrap_or(std::ptr::null_mut())
}
use jni_sys::{jint, jintArray, jlong, jobject, jstring, JNIEnv};

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriEditor_fileName(
    env: *mut JNIEnv,
    _: jobject,
    input: jstring,
    graphemes: jint,
) -> jintArray {
    let run = || -> Option<jintArray> {
        let text = unsafe { crate::journal::string(env, input, 2048) }?;
        let suffix = mori_workspace::file_name::suffix(&text)?;
        let length = usize::try_from(graphemes)
            .ok()?
            .checked_sub(suffix.extension)?;
        let choices = suffix.choices(length);
        let mut data = [0i32; 7];
        data[0] = suffix.extension as jint;
        for (to, value) in data[1..].iter_mut().zip(choices) {
            *to = value as jint
        }
        let api = unsafe { &**env };
        let result = unsafe { api.NewIntArray?(env, data.len() as jint) };
        if result.is_null() {
            return None;
        }
        unsafe { api.SetIntArrayRegion?(env, result, 0, data.len() as jint, data.as_ptr()) }
        Some(result)
    };
    run().unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriEditor_deletion(
    env: *mut JNIEnv,
    _: jobject,
    peer: jstring,
    status: jint,
    kind: jint,
) -> jstring {
    use mori_workspace::deletion::{Scope, Subject};
    let run = || -> Option<jstring> {
        let peer = unsafe { crate::journal::string(env, peer, 256) }.unwrap_or_default();
        let scope = match status {
            0 => Scope::Offline,
            3 => Scope::Shared,
            _ => Scope::Paused,
        };
        let subject = match kind {
            0 => Subject::Task,
            1 => Subject::TaskWithFiles,
            2 => Subject::Attachment,
            3 => Subject::Clips,
            4 => Subject::AllClips,
            5 => Subject::Occurrence,
            _ => return None,
        };
        let text: Vec<u16> = scope
            .describe(&peer, subject, false)
            .encode_utf16()
            .collect();
        Some(unsafe { (**env).NewString?(env, text.as_ptr(), text.len().try_into().ok()?) })
    };
    run().unwrap_or(std::ptr::null_mut())
}

// Only the text excerpt crosses JNI. The Kotlin side owns any provider
// URI, the device scope, and the attachment lifecycle.
#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriEditor_previewTable(
    env: *mut JNIEnv,
    _: jobject,
    input: jstring,
) -> jstring {
    let run = || -> Option<jstring> {
        let text = unsafe { crate::journal::string(env, input, 16384) }?;
        let rows = mori_workspace::document::records(&text, "csv")?;
        let raw = serde_json::to_string(&rows).ok()?;
        let units: Vec<u16> = raw.encode_utf16().collect();
        Some(unsafe { (**env).NewString?(env, units.as_ptr(), units.len().try_into().ok()?) })
    };
    run().unwrap_or(std::ptr::null_mut())
}

// One bounded transfer for a styled row. The returned positions refer to
// UTF-16, including source ranges for web links. No Java references escape.
#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriEditor_markup(
    env: *mut JNIEnv,
    _: jobject,
    input: jstring,
) -> jintArray {
    let run = || -> Option<jintArray> {
        let text = unsafe { crate::journal::string(env, input, 16384) }?;
        let parsed = mori_workspace::markup::parse(&text);
        let mut data = Vec::with_capacity(1 + parsed.units.len() + parsed.spans.len() * 5);
        data.push(parsed.units.len() as jint);
        data.extend(parsed.units.iter().map(|v| *v as jint));
        for span in parsed.spans {
            let url = span.url.unwrap_or_default();
            data.extend([
                span.range.start as jint,
                span.range.end as jint,
                span.style as jint,
                url.start as jint,
                url.end as jint,
            ]);
        }
        let api = unsafe { &**env };
        let array = unsafe { api.NewIntArray?(env, data.len() as jint) };
        if array.is_null() {
            return None;
        }
        unsafe {
            api.SetIntArrayRegion?(env, array, 0, data.len() as jint, data.as_ptr());
        }
        Some(array)
    };
    run().unwrap_or(std::ptr::null_mut())
}
// Stateless JNI binding. The activity retains the time anchor and ignored
// date. Explicit labels/person are input only, never returned as parser state.
#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriEditor_schedule(
    env: *mut JNIEnv,
    _: jobject,
    input: jstring,
    selected: jint,
    today: jint,
    minute: jint,
    prior: jstring,
    dismiss: jint,
) -> jstring {
    use mori_workspace::draft::{Day, Parser};
    use serde_json::{json, Value};
    let run = || -> Option<jstring> {
        if !(0..1440).contains(&minute) {
            return None;
        }
        let selected = Day::from_epoch(selected as i64)?;
        let today = Day::from_epoch(today as i64)?;
        let text = unsafe { crate::journal::string(env, input, 8448) }?;
        let state: Value = unsafe { crate::journal::string(env, prior, 2048) }
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default();
        let minutes = |v: &Value| {
            v.as_i64()
                .filter(|n| (-1..1440).contains(n))
                .map(|n| n as i32)
        };
        let anchor = state["anchor"]
            .as_array()
            .filter(|a| a.len() == 3)
            .and_then(|a| {
                Some((
                    a[0].as_str()?.to_string(),
                    Day::from_epoch(a[1].as_i64()?)?,
                    minutes(&a[2]).filter(|n| *n >= 0)?,
                ))
            });
        let ignored = state["ignored"]
            .as_array()
            .filter(|a| a.len() == 3)
            .and_then(|a| {
                Some((
                    Day::from_epoch(a[0].as_i64()?)?,
                    minutes(&a[1])?,
                    a[2].as_bool()?,
                ))
            });
        let valid = |s: &str, limit| {
            !s.is_empty() && s.encode_utf16().count() <= limit && !s.chars().any(char::is_control)
        };
        let labels: Vec<String> = state["labels"]
            .as_array()
            .into_iter()
            .flatten()
            .take(6)
            .filter_map(Value::as_str)
            .filter(|s| valid(s, 24))
            .map(str::to_owned)
            .collect();
        let person = state["person"]
            .as_str()
            .filter(|s| valid(s, 80))
            .unwrap_or_default();
        let mut parser = Parser::resume(anchor, ignored);
        let parse = |p: &mut Parser| {
            p.parse_on_with_details(&text, today, minute, selected, &labels, person)
        };
        let mut d = parse(&mut parser)?;
        if dismiss != 0 && !d.badge.is_empty() {
            parser.dismiss();
            d = parse(&mut parser)?;
        }
        if !d.meta() && parser.ignored().is_none() {
            return None;
        }
        let (anchor, ignored) = (
            parser.anchor().map(|(s, d, t)| (s, d.epoch(), t)),
            parser.ignored().map(|(d, t, e)| (d.epoch(), t, e)),
        );
        let out=json!({"content":d.title,"day":d.day,"minute":d.minute,"badge":d.badge,"labels":d.labels,"person":d.person,
            "state":{"anchor":anchor,"ignored":ignored}}).to_string();
        let units: Vec<_> = out.encode_utf16().collect();
        Some(unsafe { (**env).NewString?(env, units.as_ptr(), units.len().try_into().ok()?) })
    };
    run().unwrap_or(std::ptr::null_mut())
}

const MIB: i64 = 1024 * 1024;

const IDLE: i32 = 0;
const PERMISSION: i32 = 1;
const READY: i32 = 2;
const CAMERA: i32 = 3;
const DOCUMENTS: i32 = 4;
const INSPECT: i32 = 5;

// Events 1/2 start a file or camera request, 3 is a permission reply,
// 4 resumes after permission, 5/6 are camera/document replies. A negative
// result rejects an out-of-order callback without disturbing the request.
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriEditor_next(
    _: *mut JNIEnv,
    _: jobject,
    stage: jint,
    event: jint,
    flags: jint,
) -> jint {
    const CURRENT: i32 = 1;
    const VISIBLE: i32 = 2;
    const OK: i32 = 4;
    if flags & !7 != 0 || flags & CURRENT == 0 {
        return -1;
    }
    let visible = flags & VISIBLE != 0;
    let ok = flags & OK != 0;
    match (stage, event) {
        (IDLE, 1) if visible => DOCUMENTS,
        (IDLE, 2) if visible => {
            if ok {
                CAMERA
            } else {
                PERMISSION
            }
        }
        (PERMISSION, 3) => {
            if ok {
                READY
            } else {
                IDLE
            }
        }
        (READY, 4) if visible => {
            if ok {
                CAMERA
            } else {
                IDLE
            }
        }
        (CAMERA, 5) | (DOCUMENTS, 6) => {
            if ok {
                INSPECT
            } else {
                IDLE
            }
        }
        _ => -1,
    }
}

// A validated alarm locates its occurrence. A widget body opens the
// matching editor, but never replaces an in-progress edit.
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriEditor_destination(
    _: *mut JNIEnv,
    _: jobject,
    bits: jint,
) -> jint {
    const CURRENT: i32 = 1;
    const EDITING: i32 = 2;
    const DAY: i32 = 4;
    const LOADED: i32 = 8;
    const EXISTS: i32 = 16;
    const WIDGET: i32 = 32;
    const ROUTINE: i32 = 64;
    if bits & !127 != 0 || bits & CURRENT == 0 {
        return -1;
    }
    if bits & EDITING != 0 {
        return 0;
    }
    if bits & DAY == 0 {
        return 1;
    }
    if bits & LOADED == 0 {
        return 0;
    }
    if bits & EXISTS == 0 {
        return 2;
    }
    if bits & WIDGET == 0 {
        return 3;
    }
    if bits & ROUTINE == 0 {
        4
    } else {
        5
    }
}

// Apply identical limits to reported lengths and actual streamed bytes.
// available is the remaining space at the beginning of this batch.
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriEditor_room(
    _: *mut JNIEnv,
    _: jobject,
    count: jint,
    total: jlong,
    available: jlong,
) -> jlong {
    if !(0..8).contains(&count) || total < 0 || total > available || total > 64 * MIB {
        return -1;
    }
    (16 * MIB).min(64 * MIB - total).min(available - total)
}

// List scroll positions are reusable only for the same query and filter.
// A short last page is still kept when the underlying data is refreshed.
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriEditor_page(
    _: *mut JNIEnv,
    _: jobject,
    shown: jint,
    matched: jint,
    changed: jint,
) -> jint {
    if changed != 0 {
        return 30;
    }
    let size = shown.clamp(30, 1000);
    if matched > size {
        (size + 30).min(1000)
    } else {
        size
    }
}
