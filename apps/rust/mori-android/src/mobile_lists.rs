//! Disposable Android list projections. Clipboard contents, private row IDs,
//! filesystem paths and URI grants stay on the Android side of the boundary.
use crate::sync_jni::process;
use jni_sys::{jint, jlongArray, jobject, JNIEnv};
use mori_workspace::wire::mori_workspace_files_v1;

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriLists_files(
    env: *mut JNIEnv,
    _: jobject,
    data: jlongArray,
    used: jint,
) -> jint {
    // The native file projection and the desktop share the same checked
    // UTF-16 buffer format. Only resulting indices are copied back to Java.
    unsafe {
        process(env, data, used, 1 << 20, 0, 1, |buf| {
            mori_workspace_files_v1(1, buf.as_mut_ptr(), buf.len())
        })
    }
}

// [kind (0=all, 1..5=public type + 1), searching, maximum, ...metadata].
// Private rows use -1, never a length, text classification or search match.
fn history(words: &mut [i64]) -> i32 {
    if !(3..=1003).contains(&words.len()) {
        return -1;
    }
    let (kind, searching, max) = (words[0], words[1], words[2]);
    if !(0..=5).contains(&kind) || !(0..=1).contains(&searching) || !(1..=1000).contains(&max) {
        return -1;
    }
    let mut found = 0;
    let mut shown = 0;
    for i in 3..words.len() {
        let value = words[i];
        let visible = match value {
            -1 => kind == 0 && searching == 0,
            0..=9 => (kind == 0 || kind == value / 2 + 1) && (searching == 0 || value & 1 != 0),
            _ => return -1,
        };
        if visible {
            found += 1;
            if shown < max as usize {
                words[1 + shown] = (i - 3) as i64;
                shown += 1;
            }
        }
    }
    words[0] = found;
    shown as i32
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriLists_history(
    env: *mut JNIEnv,
    _: jobject,
    data: jlongArray,
    used: jint,
) -> jint {
    unsafe { process(env, data, used, 1003, 1, 1, history) }
}

// Validate the complete edit before the store starts its atomic transaction.
// A changed repeat without a time must not silently become a one-time task.
fn edit(length: i32, minute: i32, repeat: i32, labels: i32, attachments: i32) -> i32 {
    if !(0..=8448).contains(&length) || length == 0 && attachments == 0 {
        return 1;
    }
    if !(-1..1440).contains(&minute) || !(0..4).contains(&repeat) || minute < 0 && repeat != 0 {
        return 2;
    }
    if !(0..=6).contains(&labels) {
        return 3;
    }
    if !(0..=8).contains(&attachments) {
        return 4;
    }
    0
}
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriLists_edit(
    _: *mut JNIEnv,
    _: jobject,
    length: jint,
    minute: jint,
    repeat: jint,
    labels: jint,
    attachments: jint,
) -> jint {
    edit(length, minute, repeat, labels, attachments)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn masked_rows_are_only_in_unfiltered_history() {
        let mut rows = [0, 0, 2, 1, -1, 7, 8];
        assert_eq!(history(&mut rows), 2);
        assert_eq!(&rows[..3], &[4, 0, 1]);
        let mut links = [4, 1, 30, 1, -1, 7, 8];
        assert_eq!(history(&mut links), 1);
        assert_eq!(&links[..2], &[1, 2]);
        assert_eq!(history(&mut [0, 1, 30, -1]), 0);
        assert_eq!(history(&mut [0, 0, 30, 10]), -1);
        assert_eq!(edit(0, -1, 0, 0, 1), 0);
        assert_eq!(edit(12, -1, 1, 0, 0), 2);
        assert_eq!(edit(12, 1439, 3, 6, 0), 0);
        assert_eq!(edit(12, 0, 0, 7, 0), 3);
    }
}
