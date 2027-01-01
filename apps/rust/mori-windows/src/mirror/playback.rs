//! Epoch-bound visibility, desktop input permission, resume and timing policy.
//! Snapshot storage is fixed-size, including the percentile scratch space.
use std::slice;

#[repr(C)]
#[derive(Clone, Copy)]
struct Sample {
    age: f64,
    at: u64,
}
#[repr(C)]
pub struct Timing {
    samples: [Sample; 60],
    epoch: u64,
    serial: u64,
    len: u32,
    next: u32,
}
#[repr(C)]
#[derive(Default)]
pub struct Summary {
    median: i32,
    p95: i32,
    count: i32,
    reserved: u32,
    measured_at: u64,
}

#[no_mangle]
pub extern "C" fn mori_timing_reset(s: &mut Timing, epoch: u64) {
    s.epoch = epoch;
    s.serial = 0;
    s.len = 0;
    s.next = 0;
}

#[no_mangle]
pub extern "C" fn mori_timing_observe(
    s: &mut Timing,
    epoch: u64,
    serial: u64,
    capture: f64,
    now: f64,
    tick: u64,
) {
    if epoch != s.epoch || serial <= s.serial {
        return;
    }
    s.serial = serial;
    let age = now - capture;
    if capture <= 0. || !(0.0..=1000.0).contains(&age) {
        return;
    }
    s.samples[(s.next % 60) as usize] = Sample { age, at: tick };
    s.next = (s.next + 1) % 60;
    s.len = (s.len + 1).min(60);
}

#[no_mangle]
pub extern "C" fn mori_timing_summary(s: &Timing, now: u64) -> Summary {
    let mut out = Summary::default();
    let mut ages = [0.; 60];
    let mut n = 0;
    for sample in &s.samples[..(s.len.min(60) as usize)] {
        if now >= sample.at && now - sample.at <= 1500 {
            out.measured_at = out.measured_at.max(sample.at);
            ages[n] = sample.age;
            n += 1;
        }
    }
    if n > 0 {
        ages[..n].sort_unstable_by(f64::total_cmp);
        out.median = ages[(n - 1) / 2].round() as i32;
        out.p95 = ages[(95 * n).div_ceil(100) - 1].round() as i32;
        out.count = n as i32;
    }
    out
}

#[no_mangle]
pub extern "C" fn mori_mirror_may_input(
    foreground: i32,
    visible: i32,
    minimized: i32,
    closing: i32,
    streaming: i32,
    allowed: i32,
    display: i32,
    permission: i64,
    epoch: i64,
    requested_epoch: i64,
    focus: i64,
    requested_focus: i64,
    requested_generation: i64,
) -> i32 {
    (foreground != 0
        && visible != 0
        && minimized == 0
        && closing == 0
        && streaming != 0
        && allowed != 0
        && display > 0
        && i64::from(display) == permission
        && requested_generation == permission
        && epoch > 0
        && epoch == requested_epoch
        && focus == requested_focus) as i32
}

#[no_mangle]
pub unsafe extern "C" fn mori_mirror_invite(
    token: *const u8,
    length: usize,
    peer_len: usize,
    epoch: i64,
    now: u64,
) -> u64 {
    if length != 32 || token.is_null() || !(1..=512).contains(&peer_len) || epoch <= 0 {
        return 0;
    }
    let valid = slice::from_raw_parts(token, length)
        .iter()
        .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'));
    if valid {
        now.saturating_add(60_000)
    } else {
        0
    }
}

#[no_mangle]
pub extern "C" fn mori_mirror_claim(
    used: i32,
    same_token: i32,
    same_peer: i32,
    epoch: i64,
    current: i64,
    now: u64,
    deadline: u64,
) -> i32 {
    (used == 0
        && same_token != 0
        && same_peer != 0
        && epoch > 0
        && epoch == current
        && now < deadline) as i32
}

#[no_mangle]
pub extern "C" fn mori_mirror_resume(
    waiting: i32,
    request: i64,
    decoded: i32,
    streaming: i32,
    format: i32,
    fresh: i32,
    applied: i64,
    stamp: i64,
) -> i32 {
    if format != 0
        && (fresh == 0 || (streaming != 0 && i64::from(decoded) == applied && stamp >= request))
    {
        0
    } else {
        waiting
    }
}

const HIDDEN: u32 = 1;
const CLOSED: u32 = 2;
const REVEALED: u32 = 4;

#[no_mangle]
pub extern "C" fn mori_mirror_visible(state: &mut u32, op: u32, current: i64, ack: i64) -> i32 {
    let active = *state & (HIDDEN | CLOSED) == 0;
    match op {
        0 => *state &= !HIDDEN,
        1 => *state |= HIDDEN,
        2 => *state |= CLOSED,
        3 => return active as i32,
        4 => return (active && current == ack) as i32,
        5 if active && current == ack && *state & REVEALED == 0 => {
            *state |= REVEALED;
            return 1;
        }
        6 => return (*state & REVEALED != 0) as i32,
        _ => {}
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timing_has_no_allocations_and_rejects_other_generations() {
        let mut tracker: Timing = unsafe { std::mem::zeroed() };
        mori_timing_reset(&mut tracker, 7);
        for serial in 1..=100 {
            mori_timing_observe(&mut tracker, 7, serial, 500., 500. + serial as f64, serial);
            mori_timing_observe(&mut tracker, 8, serial + 500, 200., 201., serial);
        }
        let t = mori_timing_summary(&tracker, 100);
        assert_eq!((t.median, t.p95, t.count, t.measured_at), (70, 97, 60, 100));
        assert_eq!(mori_timing_summary(&tracker, 1601).count, 0);
        mori_timing_reset(&mut tracker, 8);
        assert_eq!(mori_timing_summary(&tracker, 100).count, 0);
    }
}
