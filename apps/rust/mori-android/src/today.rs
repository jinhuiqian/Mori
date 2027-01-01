//! Android calendar rows and notification counts. Only view flags, counts,
//! ordinal priorities and timestamps cross JNI. The host resolves civil dates,
//! owns labels and builds immutable Android intents for the visible rows.
use jni_sys::{jboolean, jint, jlong, jlongArray, jobject, JNIEnv};
use mori_sync::{INVALID, MAX_TODO_ROWS};

const HEADER: usize = 2;
const SUMMARY: usize = 3;
const DETAIL: usize = 5;
const ROUTINE: i64 = 1;
const COMPLETE: i64 = 2;
const OMIT: i64 = 4;
const TASK: i64 = 8;
const REPEATED_DONE: i64 = 16;
const DONE: i64 = 1;
const TOGGLE: i64 = 2;
const SKIPPED: i64 = 4;
const TOGGLE_CHILDREN: i64 = 8;

fn status(source: i64, checks: i64, finished: i64) -> Option<i64> {
    if source & !31 != 0 || !(0..=50).contains(&checks) || !(0..=checks).contains(&finished) {
        return None;
    }
    if source & ROUTINE == 0 {
        if checks != 0 {
            return None;
        }
        let done = if source & (COMPLETE | REPEATED_DONE) != 0 {
            DONE
        } else {
            0
        };
        return Some(done | if source & TASK != 0 { TOGGLE } else { 0 });
    }
    let complete = if checks == 0 {
        source & COMPLETE != 0
    } else {
        checks == finished
    };
    let control = if source & OMIT != 0 {
        SKIPPED
    } else if checks == 0 {
        TOGGLE
    } else {
        TOGGLE_CHILDREN
    };
    Some(control | if complete { DONE } else { 0 })
}

fn project(data: &mut [i64]) -> i32 {
    if data.len() < HEADER || data.len() > HEADER + MAX_TODO_ROWS * DETAIL {
        return INVALID;
    }
    let stride = match data[0] {
        0 => SUMMARY,
        1 => DETAIL,
        _ => return INVALID,
    };
    let count = (data.len() - HEADER) / stride;
    if count > MAX_TODO_ROWS || data.len() != HEADER + count * stride {
        return INVALID;
    }
    let mut completed = 0;
    let mut order = Vec::with_capacity(if stride == DETAIL { count } else { 0 });
    for (i, row) in data[HEADER..].chunks_exact(stride).enumerate() {
        let Some(state) = status(row[0], row[1], row[2]) else {
            return INVALID;
        };
        completed += state & DONE;
        if stride == DETAIL {
            // Input ordinals break ties by the host's original UTF-16 ID order.
            order.push((row[3], row[4], i, state));
        }
    }
    data[0] = count as i64;
    data[1] = completed;
    if stride == SUMMARY {
        return 0;
    }
    order.sort_unstable();
    for (output, (_, _, ordinal, state)) in order.into_iter().enumerate() {
        data[HEADER + output * 2] = ordinal as i64;
        data[HEADER + output * 2 + 1] = state;
    }
    count as i32
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriToday_project(
    env: *mut JNIEnv,
    _: jobject,
    data: jlongArray,
    used: jint,
) -> jint {
    // SAFETY: bounded, copied on entry. Only the two counts and requested
    // row plan are written back, not a native object or pointer.
    unsafe {
        super::sync_jni::process(
            env,
            data,
            used,
            HEADER + MAX_TODO_ROWS * DETAIL,
            HEADER,
            2,
            project,
        )
    }
}

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriToday_accepts(
    _: *mut JNIEnv,
    _: jobject,
    flags: jint,
    revision: jlong,
    current_revision: jlong,
    generation: jlong,
    current_generation: jlong,
) -> jboolean {
    // The five checks are live widget, fresh nonce, peer, day and unlocked.
    (flags == 31 && revision == current_revision && generation == current_generation) as jboolean
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_exclude_child_rows_and_match_interactive_plan() {
        let mut counts = [
            0,
            0,
            TASK,
            0,
            0,
            ROUTINE | COMPLETE,
            2,
            1,
            ROUTINE | OMIT,
            2,
            2,
            REPEATED_DONE,
            0,
            0,
        ];
        let mut rows = [
            1,
            0,
            TASK,
            0,
            0,
            4,
            33,
            ROUTINE | COMPLETE,
            2,
            1,
            3,
            10,
            ROUTINE | OMIT,
            2,
            2,
            2,
            12,
            REPEATED_DONE,
            0,
            0,
            3,
            10,
        ];
        assert_eq!(project(&mut counts), 0);
        assert_eq!(project(&mut rows), 4);
        assert_eq!(&counts[..2], &[4, 2]);
        assert_eq!(&rows[..2], &counts[..2]);
        assert_eq!(
            &rows[2..10],
            &[2, SKIPPED | DONE, 1, TOGGLE_CHILDREN, 3, DONE, 0, TOGGLE]
        );
    }

    #[test]
    fn malformed_counts_cannot_enable_a_parent_button() {
        assert_eq!(project(&mut [1, 0, ROUTINE, 3, 4, 0, 0]), INVALID);
        assert_eq!(project(&mut [0, 0, ROUTINE, 51, 5]), INVALID);
        assert_eq!(project(&mut [1, 0, TASK, 0, 0]), INVALID);
        assert_eq!(project(&mut [0, 0, TASK, 3, 2]), INVALID);
    }
}
