//! The Android alarm scheduler, pending list and routine editor must agree
//! about the winning version on every day. Inputs are sorted by stable row
//! ID so the array index is the final tie-breaker after clock and actor.
use crate::sync_jni::process;
use jni_sys::{jint, jlongArray, jobject, JNIEnv};
use mori_workspace::routines::{changes, next_pending, occurs};

const FIRST: i64 = 10957; // 2000-01-01
const LAST: i64 = 47481; // 2099-12-31
const HEADER: usize = 3;
const LIMIT: usize = HEADER + 4 * 20_000;

#[derive(Clone, Copy)]
struct Rule {
    start: i64,
    rank: (i64, i64, usize),
    weekdays: u8,
}
// In: day, skip reference day, count of resolved days, [day,clock,actor,week mask]..., sorted resolved days.
// Out: active index, next scheduled day, occurs on reference day, timeline indices.
fn timeline(data: &mut [i64]) -> i32 {
    if data.len() < HEADER
        || data.len() > LIMIT
        || data[2] < 0
        || data[2] > (data.len() - HEADER) as i64
    {
        return -1;
    }
    let cutoff = data.len() - data[2] as usize;
    if (cutoff - HEADER) % 4 != 0 {
        return -1;
    }
    let (data, handled) = data.split_at_mut(cutoff);
    if handled.iter().any(|v| !(FIRST..=LAST).contains(v))
        || handled.windows(2).any(|v| v[0] >= v[1])
    {
        return -1;
    }
    let day = data[0];
    if !(FIRST..=LAST).contains(&day) || !(0..=1).contains(&data[1]) {
        return -1;
    }
    let from = day + data[1];
    let mut rows = Vec::with_capacity((data.len() - HEADER) / 4);
    for (index, v) in data[HEADER..].chunks_exact(4).enumerate() {
        if !(FIRST..=LAST).contains(&v[0])
            || v[1] < 1
            || !(0..=1).contains(&v[2])
            || !(0..=127).contains(&v[3])
        {
            return -1;
        }
        rows.push(Rule {
            start: v[0],
            rank: (v[1], v[2], index),
            weekdays: v[3] as u8,
        });
    }
    rows.sort_unstable_by_key(|v| std::cmp::Reverse(v.rank));
    let ordered = changes(rows, |a, b| a.start < b.start);
    let current = ordered.iter().rev().find(|r| r.start <= day);
    data[0] = current.map_or(-1, |r| r.rank.2 as i64);
    data[1] = next_pending(
        from,
        ordered.iter().map(|r| ((), r.start, r.weekdays)),
        |_, n| handled.binary_search(&n).is_ok(),
    )
    .unwrap_or(-1);
    data[2] = i64::from(current.is_some_and(|r| occurs(r.weekdays, day)));
    for (i, rule) in ordered.iter().enumerate() {
        data[HEADER + i] = rule.rank.2 as i64;
    }
    ordered.len() as i32
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriRoutines_timeline(
    env: *mut JNIEnv,
    _: jobject,
    data: jlongArray,
    used: jint,
) -> jint {
    unsafe { process(env, data, used, LIMIT, HEADER, 1, timeline) }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clock_actor_and_id_dominate_dates_and_disabled_intervals() {
        let mon = 20094; // 2025-01-06
        let mut v = [
            mon,
            1,
            0,
            mon,
            4,
            0,
            127,
            mon + 1,
            3,
            1,
            127,
            mon + 1,
            4,
            1,
            127,
            mon + 1,
            4,
            1,
            0,
            mon + 3,
            5,
            0,
            1,
        ];
        assert_eq!(timeline(&mut v), 3);
        assert_eq!(&v[..6], &[0, mon + 7, 1, 0, 3, 4]);
        let mut with_outcomes = [mon, 0, 2, mon, 4, 0, 127, mon, mon + 1];
        assert_eq!(timeline(&mut with_outcomes), 1);
        assert_eq!(with_outcomes[1], mon + 2);
        assert_eq!(timeline(&mut [mon, 0, 2, mon, 4, 0, 127, mon + 1, mon]), -1);
        assert_eq!(timeline(&mut [mon, 0, -1]), -1);
        let mut disabled = [LAST, 1, 0, LAST, 1, 0, 0];
        assert_eq!(timeline(&mut disabled), 1);
        assert_eq!(&disabled[..3], &[0, -1, 0]);
        assert_eq!(timeline(&mut [FIRST, 0, 0, FIRST, 1, 0, 128]), -1);
    }
}
