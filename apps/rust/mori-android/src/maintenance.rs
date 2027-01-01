//! Android supplies the OS grants and performs I/O. Only the current
//! presentation can consume a picker result or continue an installation.
use crate::sync_jni::process;
use jni_sys::{jboolean, jint, jlong, jlongArray, jobject, JNIEnv};
use std::collections::HashMap;

const CURRENT: i32 = 1;
const VISIBLE: i32 = 2;
const ENABLED: i32 = 4;
const IMAGES: i32 = 8;
const VIDEO: i32 = 16;
const SELECTED: i32 = 32;
const SHARING: i32 = 64;
const BUSY: i32 = 128;

const ALLOW_BROWSE: i32 = 1;
const ALLOW_MEDIA: i32 = 2;
const MEDIA_ON: i32 = 4;
const CAN_ADD: i32 = 8;
const CAN_MANAGE: i32 = 16;
const PARTIAL: i32 = 32;
const FULL: i32 = 64;
const ASK_PERMISSION: i32 = 128;

fn library(bits: i32, folders: i32) -> i32 {
    if bits & !255 != 0 || !(0..=8).contains(&folders) {
        return 0;
    }
    let has = |mask| bits & mask == mask;
    let mut plan = if has(IMAGES | VIDEO) {
        FULL
    } else if bits & (IMAGES | VIDEO | SELECTED) != 0 {
        PARTIAL
    } else {
        0
    };
    let can_read = plan != 0;
    if can_read && has(ENABLED | SHARING) {
        plan |= MEDIA_ON
    }
    if has(CURRENT | VISIBLE) && !has(BUSY) {
        plan |= ALLOW_BROWSE;
        if has(ENABLED) {
            plan |= ALLOW_MEDIA;
            if !can_read {
                plan |= ASK_PERMISSION
            }
        }
        if folders < 8 {
            plan |= CAN_ADD
        }
        if folders > 0 {
            plan |= CAN_MANAGE
        }
    }
    plan
}

// Actions returned after a platform request. Re-selecting photos alone must
// never grant a computer permission to browse the selection.
fn result(request: i32, bits: i32, expected: i64, current: i64) -> i32 {
    if expected <= 0 || expected != current || bits & 3 != 3 || bits & !255 != 0 {
        return 0;
    }
    match request {
        1 | 2 if bits & (IMAGES | VIDEO | SELECTED) == 0 => 1, // revoked / denied
        1 if bits & ENABLED != 0 => 2,                         // explicit enable
        1 | 2 => 3,                                            // refresh only
        3 => 4, // apply a persisted, read-only folder grant
        _ => 0,
    }
}

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriMaintenance_library(
    _: *mut JNIEnv,
    _: jobject,
    bits: jint,
    folders: jint,
) -> jint {
    library(bits, folders)
}
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriMaintenance_result(
    _: *mut JNIEnv,
    _: jobject,
    request: jint,
    bits: jint,
    expected: jlong,
    current: jlong,
) -> jint {
    result(request, bits, expected, current)
}

// Fixed-size blocks in MediaStore order. Each key is a lossless, length-
// prefixed ASCII bucket ID. Keep only the first 300 buckets but continue
// counting matches past the cap. Names and URIs never cross this boundary.
const CAP: usize = 300;
const BATCH: usize = 512;
const WIDTH: usize = 5;
fn albums(data: &mut [i64]) -> i32 {
    if data.len() < 2 {
        return -1;
    }
    let (mut used, n) = (data[0] as usize, data[1] as usize);
    if used > CAP || n > BATCH || data.len() != 2 + (used + n) * WIDTH {
        return -1;
    }
    let mut by_id = HashMap::<[i64; 3], usize>::with_capacity((used + n).min(CAP));
    let start = used;
    for index in 0..start + n {
        let i = 2 + index * WIDTH;
        let id = [data[i], data[i + 1], data[i + 2]];
        if !(1..=21).contains(&(id[0] & 255)) {
            return -1;
        }
        if index < start {
            if !(1..=i32::MAX as i64).contains(&data[i + 3]) || by_id.insert(id, i).is_some() {
                return -1;
            }
        } else if let Some(&at) = by_id.get(&id) {
            if data[at + 3] >= i32::MAX as i64 {
                return -1;
            }
            data[at + 3] += 1;
        } else if used < CAP {
            let at = 2 + used * WIDTH;
            data[at..at + 3].copy_from_slice(&id);
            data[at + 3] = 1;
            data[at + 4] = (index - start) as i64;
            by_id.insert(id, at);
            used += 1;
        }
    }
    data[0] = used as i64;
    data[1] = 0;
    used as i32
}
#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriMaintenance_albums(
    env: *mut JNIEnv,
    _: jobject,
    data: jlongArray,
    used: jint,
) -> jint {
    unsafe { process(env, data, used, 2 + WIDTH * (CAP + BATCH), 2, WIDTH, albums) }
}

// Keep cache eligibility and byte range arithmetic independent of provider
// behaviour. Never add offset + count before checking the remaining length.
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriMaintenance_cached(
    _: *mut JNIEnv,
    _: jobject,
    full: jboolean,
    revision: jlong,
    current: jlong,
    created: jlong,
    now: jlong,
) -> jboolean {
    (full != 0 && revision == current && created >= 0 && now >= created && now - created < 15000)
        as jboolean
}

fn range(offset: i64, count: i64, size: i64) -> bool {
    (1..=1 << 30).contains(&size)
        && offset >= 0
        && offset < size
        && count > 0
        && count <= size - offset
}
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriMaintenance_range(
    _: *mut JNIEnv,
    _: jobject,
    offset: jlong,
    count: jlong,
    size: jlong,
) -> jboolean {
    range(offset, count, size) as jboolean
}

// Actual file lengths, not declared transfer sizes. The first four words
// are the prior totals for sent copies, receipts, all previews and the
// subset whose source copy is still available. Flags: 0..2 category, 3
// rebuildable preview. The caller may accumulate bounded chunks.
fn usage(data: &mut [i64]) -> i32 {
    if data.len() < 4
        || data.len() % 2 != 0
        || data[..4].iter().any(|n| *n < 0)
        || data[3] > data[2]
    {
        return -1;
    }
    for at in (4..data.len()).step_by(2) {
        let (kind, value) = (data[at], data[at + 1]);
        if !(0..=3).contains(&kind) || value < 0 {
            return -1;
        }
        let bucket = kind.min(2) as usize;
        let Some(next) = data[bucket].checked_add(value) else {
            return -1;
        };
        data[bucket] = next;
        if kind == 3 {
            data[3] += value
        }
    }
    4
}
#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriMaintenance_usage(
    env: *mut JNIEnv,
    _: jobject,
    data: jlongArray,
    used: jint,
) -> jint {
    unsafe { process(env, data, used, 4 + 2 * 1024, 0, 1, usage) }
}

const HAS_RELEASE: i32 = 1;
const VERIFIED: i32 = 2;
const DOWNLOADING: i32 = 4;
const FOREGROUND: i32 = 8;
const SAME_PEER: i32 = 16;
const SAME_FILE: i32 = 32;
const PERMISSION: i32 = 64;
const RETURNED: i32 = 128;

fn update_action(bits: i32, epoch: i64, selected: i64) -> i32 {
    if bits & !255 != 0
        || epoch <= 0
        || epoch != selected
        || bits & SAME_PEER == 0
        || bits & FOREGROUND == 0
    {
        return 0;
    }
    if bits & DOWNLOADING != 0 {
        return 0;
    }
    if bits & HAS_RELEASE == 0 {
        return if bits & RETURNED == 0 { 1 } else { 0 };
    }
    if bits & SAME_FILE == 0 {
        return 0;
    }
    if bits & VERIFIED == 0 {
        return if bits & RETURNED == 0 { 2 } else { 0 };
    }
    if bits & PERMISSION != 0 {
        return 4;
    }
    if bits & RETURNED == 0 {
        3
    } else {
        0
    }
}
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriMaintenance_updateAction(
    _: *mut JNIEnv,
    _: jobject,
    bits: jint,
    epoch: jlong,
    selected: jlong,
) -> jint {
    update_action(bits, epoch, selected)
}

// Diagnostic buttons are scoped to one displayed result. Reaching the
// delivery step is not a pass; only explicit user confirmation can finish it.
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriMaintenance_diagnostics(
    _:*mut JNIEnv,_:jobject,flags:jint,expected:jlong,current:jlong
)->jint{
    if flags & !127!=0 || flags&1==0{return 0}
    if expected<=0||expected!=current{return 1}
    if flags&2!=0{return 2}
    let mut actions=1|8;
    if flags&4!=0{actions|=4}
    else if flags&8!=0{actions|=16}
    else if flags&16!=0{actions|=32}
    else if flags&32!=0{actions|=64}
    if flags&64!=0{actions|=128}
    actions
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn never_promote_a_partial_or_stale_grant() {
        let bits = CURRENT | VISIBLE | ENABLED | SELECTED;
        assert_eq!(
            library(bits, 8) & (FULL | PARTIAL | CAN_ADD | MEDIA_ON),
            PARTIAL
        );
        assert_eq!(result(1, bits, 9, 9), 2);
        assert_eq!(result(2, bits, 9, 9), 3);
        assert_eq!(result(1, bits & !ENABLED, 9, 9), 3);
        assert_eq!(result(3, bits, 9, 10), 0);
        assert_eq!(result(3, bits & !VISIBLE, 9, 9), 0);
        assert_eq!(library(bits | BUSY, 1) & CAN_MANAGE, 0);
        assert!(range(1, 9, 10));
        assert!(!range(i64::MAX, 1, 10));
        assert!(!range(1, i64::MAX, 10));
    }
    #[test]
    fn storage_protects_unrecoverable_copies() {
        let mut v = [1, 2, 3, 1, 2, 7, 3, 6, 0, 2];
        assert_eq!(usage(&mut v), 4);
        assert_eq!(v[..4], [3, 2, 16, 7]);
        assert_eq!(usage(&mut [0, 0, 0, 0, 3, -1]), -1);
        assert_eq!(usage(&mut [i64::MAX, 0, 0, 0, 0, 1]), -1);
    }
    #[test]
    fn installation_requires_the_same_verified_release() {
        let bits = FOREGROUND | HAS_RELEASE | SAME_PEER | SAME_FILE | VERIFIED;
        assert_eq!(update_action(bits, 7, 7), 3);
        assert_eq!(update_action(bits | RETURNED, 7, 7), 0);
        assert_eq!(update_action(bits | RETURNED | PERMISSION, 7, 7), 4);
        assert_eq!(
            update_action((bits | RETURNED | PERMISSION) & !SAME_FILE, 7, 7),
            0
        );
        assert_eq!(update_action(bits | PERMISSION, 7, 8), 0);
        assert_eq!(update_action(bits | DOWNLOADING, 7, 7), 0);
    }
}
