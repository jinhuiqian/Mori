//! Reliable live-clipboard arbitration for two replicas. The platform keeps
//! the ID and the pending packet; the core decides only from equality bits,
//! logical clocks, retry timing and terminal acknowledgement status.
use crate::INVALID;

pub const DELIVERY_WORDS: usize = 9;

const LOCAL_RANK: usize = 0;
const CLOCK: usize = 1;
const WINNER: usize = 2;
const RANK: usize = 3; // 0 = no winner yet. Otherwise 1 + the replica rank.
const APPLIED: usize = 4;
const PENDING: usize = 5;
const BORN: usize = 6;
const DUE: usize = 7;
const ATTEMPTS: usize = 8;

const LOCAL: i32 = 1;
const LOCAL_CHANGED: i32 = 2;
const RECEIVE: i32 = 3;
const CURRENT: i32 = 4;
const MARK_APPLIED: i32 = 5;
const POLL: i32 = 6;
const ACK: i32 = 7;
const CLEAR: i32 = 8;

const SAME_ID: i32 = 1;
const BUSY: i32 = 2;
const ACCEPTED: i32 = 4;

fn drop_pending(state: &mut [i64]) {
    state[PENDING..].fill(0);
}

/// A fresh state has only the caller's local rank in word zero. No operation
/// borrows a pointer after returning. The owner serializes calls per channel.
/// Action codes and return values are documented in the shared crate README.
pub fn clipboard_delivery(state: &mut [i64], event: i32, argument: i64, flags: i32) -> i32 {
    if state.len() != DELIVERY_WORDS
        || !(0..=1).contains(&state[LOCAL_RANK])
        || !(0..=state[CLOCK]).contains(&state[WINNER])
        || !(0..=2).contains(&state[RANK])
        || !(0..=1).contains(&state[APPLIED])
        || !(0..=1).contains(&state[PENDING])
        || !(0..=5).contains(&state[ATTEMPTS])
        || flags & !(SAME_ID | BUSY | ACCEPTED) != 0
    {
        return INVALID;
    }
    let local = state[LOCAL_RANK] + 1;
    let remote = 2 - state[LOCAL_RANK];
    let same = flags & SAME_ID != 0;
    match event {
        LOCAL | LOCAL_CHANGED | CLEAR => {
            let Some(next) = state[CLOCK].checked_add(1) else {
                return INVALID;
            };
            state[CLOCK] = next;
            state[WINNER] = next;
            if event != CLEAR {
                state[RANK] = local
            }
            state[APPLIED] = 1;
            drop_pending(state);
            if event == LOCAL {
                state[PENDING] = 1;
                state[BORN] = argument;
                state[DUE] = argument;
            }
            1
        }
        RECEIVE => {
            let seq = argument;
            if !(1..=1_000_000_000_000).contains(&seq) {
                return 0;
            }
            state[CLOCK] = state[CLOCK].max(seq);
            if (seq, remote) < (state[WINNER], state[RANK]) {
                return 1;
            }
            if (seq, remote) == (state[WINNER], state[RANK]) {
                if !same {
                    return 1;
                }
                return if state[APPLIED] != 0 { 2 } else { 3 };
            }
            state[WINNER] = seq;
            state[RANK] = remote;
            state[APPLIED] = 0;
            drop_pending(state);
            3
        }
        CURRENT | MARK_APPLIED => {
            let current =
                same && state[WINNER] == argument && state[RANK] == remote && state[APPLIED] == 0;
            if current && event == MARK_APPLIED {
                state[APPLIED] = 1
            }
            i32::from(current)
        }
        POLL => {
            if state[PENDING] == 0 {
                return 0;
            }
            let now = argument;
            let age = now.wrapping_sub(state[BORN]);
            if age >= 6000 || (state[ATTEMPTS] >= 5 && now >= state[DUE]) {
                drop_pending(state);
                return 2;
            }
            if now < state[DUE] {
                return 0;
            }
            let delay = (300i64 << state[ATTEMPTS].min(3)).min(1600);
            // A sleeping sender must wake for expiry even after a late poll.
            state[DUE] = now.wrapping_add(delay.min(6000 - age.max(0)));
            state[ATTEMPTS] += 1;
            1
        }
        ACK => {
            if state[PENDING] == 0 || !same || flags & BUSY != 0 {
                return 0;
            }
            drop_pending(state);
            i32::from(flags & ACCEPTED != 0)
        }
        _ => INVALID,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_numbers_prefer_windows_but_later_local_change_invalidates_old_reply() {
        let mut phone = [0; DELIVERY_WORDS];
        let mut pc = phone;
        pc[0] = 1;
        clipboard_delivery(&mut phone, LOCAL, 100, 0);
        clipboard_delivery(&mut pc, LOCAL, 200, 0);
        assert_eq!(clipboard_delivery(&mut pc, RECEIVE, 1, 0), 1);
        assert_eq!(clipboard_delivery(&mut phone, RECEIVE, 1, 0), 3);
        assert_eq!(phone[PENDING], 0);
        assert_eq!(clipboard_delivery(&mut phone, MARK_APPLIED, 1, 0), 0);
        assert_eq!(clipboard_delivery(&mut phone, MARK_APPLIED, 1, SAME_ID), 1);
        assert_eq!(clipboard_delivery(&mut phone, RECEIVE, 1, SAME_ID), 2);
        assert_eq!(clipboard_delivery(&mut phone, RECEIVE, 1, 0), 1);
        clipboard_delivery(&mut phone, LOCAL_CHANGED, 0, 0);
        assert_eq!(clipboard_delivery(&mut phone, CURRENT, 1, SAME_ID), 0);
    }

    #[test]
    fn retries_are_bounded_by_both_age_and_attempt_count() {
        let mut words = [0; DELIVERY_WORDS];
        clipboard_delivery(&mut words, LOCAL, 0, 0);
        for stamp in [0, 300, 900, 2100, 3700] {
            assert_eq!(clipboard_delivery(&mut words, POLL, stamp, 0), 1);
            assert_eq!(clipboard_delivery(&mut words, ACK, 0, SAME_ID | BUSY), 0);
            assert_eq!(clipboard_delivery(&mut words, POLL, stamp + 1, 0), 0);
        }
        assert_eq!(clipboard_delivery(&mut words, POLL, 5299, 0), 0);
        assert_eq!(clipboard_delivery(&mut words, POLL, 5300, 0), 2);
        assert_eq!(clipboard_delivery(&mut words, POLL, 6000, 0), 0);
        clipboard_delivery(&mut words, LOCAL, 7000, 0);
        assert_eq!(clipboard_delivery(&mut words, POLL, 12995, 0), 1);
        assert_eq!(words[DUE], 13000);
        assert_eq!(clipboard_delivery(&mut words, POLL, 13000, 0), 2);
    }

    #[test]
    fn stale_ack_is_ignored_and_terminal_ack_retires_exactly_one_packet() {
        let mut words = [0; DELIVERY_WORDS];
        clipboard_delivery(&mut words, LOCAL, 0, 0);
        assert_eq!(clipboard_delivery(&mut words, ACK, 0, ACCEPTED), 0);
        assert_eq!(words[PENDING], 1);
        assert_eq!(
            clipboard_delivery(&mut words, ACK, 0, SAME_ID | ACCEPTED),
            1
        );
        assert_eq!(
            clipboard_delivery(&mut words, ACK, 0, SAME_ID | ACCEPTED),
            0
        );
        clipboard_delivery(&mut words, LOCAL, 1, 0);
        assert_eq!(clipboard_delivery(&mut words, ACK, 0, SAME_ID), 0);
        assert_eq!(words[PENDING], 0);
        let before = words;
        assert_eq!(clipboard_delivery(&mut words, RECEIVE, i64::MAX, 0), 0);
        assert_eq!(words, before);
        assert_eq!(clipboard_delivery(&mut words, 22, 0, 0), INVALID);
        assert_eq!(words, before);
    }
}
