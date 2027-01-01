//! Folder authorization belongs to a computer. Each word describes one
//! locally mapped URI. No provider identifiers or document paths cross JNI.
use crate::sync_jni::process;
use jni_sys::{jboolean, jint, jlongArray, jobject, JNIEnv};

const READ: i64 = 1;
const OWN: i64 = 2;
const OTHER: i64 = 4;
const UNASSIGNED: i64 = 8;
const LEGACY: i64 = 16;
const SELECTED: i64 = 32;

const VISIBLE: i64 = 64;
const TAKE: i64 = 128;
const RELEASE: i64 = 256;
const FORGET_STALE: i64 = 512;
const CLAIM_ALIAS: i64 = 1024;

fn decide(data: &mut [i64], op: i32, unique: bool) -> i32 {
    if !(0..=3).contains(&op) || data.iter().any(|v| v & !63 != 0) {
        return -1;
    }
    let selected = data.iter().filter(|v| **v & SELECTED != 0).count();
    if selected != usize::from(matches!(op, 1 | 2)) {
        return -1;
    }
    let mut occupied = data
        .iter()
        .filter(|v| **v & OWN != 0 && (op == 3 || **v & READ != 0))
        .count();
    for flags in data.iter_mut() {
        let v = *flags;
        let mut next = v & (OWN | UNASSIGNED);
        match op {
            1 if v & SELECTED != 0 => {
                if occupied >= 8 && v & (READ | OWN) != READ | OWN {
                    return -2;
                }
                next = OWN;
                // A new system grant cannot silently reactivate another
                // computer's selection after Android revoked its access.
                if v & READ == 0 {
                    next |= TAKE | FORGET_STALE;
                }
            }
            2 if v & SELECTED != 0 => {
                if v & OWN == 0 {
                    return -1;
                }
                next &= !OWN;
                if v & READ != 0 && v & (OTHER | UNASSIGNED | LEGACY) == 0 {
                    next |= RELEASE;
                }
            }
            3 if v & LEGACY != 0 => {
                if unique && (v & OWN != 0 || occupied < 8) {
                    if v & OWN == 0 {
                        occupied += 1;
                    }
                    next = OWN | CLAIM_ALIAS;
                } else {
                    next |= UNASSIGNED;
                }
            }
            _ => {}
        }
        if next & OWN != 0 && (v & READ != 0 || next & TAKE != 0) {
            next |= VISIBLE;
        }
        *flags = next;
    }
    data.len() as i32
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriFolders_plan(
    env: *mut JNIEnv,
    _: jobject,
    data: jlongArray,
    used: jint,
    op: jint,
    unique: jboolean,
) -> jint {
    unsafe {
        process(env, data, used, 4096, 0, 1, |rows| {
            decide(rows, op, unique != 0)
        })
    }
}
