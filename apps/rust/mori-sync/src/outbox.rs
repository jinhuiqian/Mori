//! Companion channel arbitration. A bounded metadata array is owned by the
//! platform queue under its existing lock. The host keeps the actual JSON and
//! computes an ID-equality mask only for a library cancellation request.

const HEADER: usize = 4;
const REGULAR: usize = 64;
const COALESCED: usize = 5;
const CAPACITY: usize = REGULAR + COALESCED;
pub const OUTBOX_WORDS: usize = HEADER + CAPACITY;

const COUNT: usize = 0;
const BYTES: usize = 1;
const BURST: usize = 2;
const FREE: usize = 3; // .NET Dictionary recycles the most recently freed position.

const OFFER: i32 = 1;
const TAKE: i32 = 2;
const REMOVE_CLIPBOARD: i32 = 3;
const REMOVE_NOTICES: i32 = 4;
const CLOSE: i32 = 5;
const EMPTY: i32 = -1;
const OVERFLOW: i32 = -2;
const CLOSED: i32 = -3;
const INVALID: i32 = -4;
const REMOVED: i32 = 69;

const URGENT: i32 = 1;
const REQUEST: i32 = 2;
const CANCEL: i32 = 3;
const NOTICE: i32 = 4;
const CLIPBOARD: i32 = 5;
const LAST_KIND: i32 = 9;
pub const MAX_PACKET: i64 = 131_072;
const BYTE_BUDGET: i64 = 1_048_576;

// Bits 0..6 select a host slot. Bits 7..10 identify the policy. Bits 11..13
// hold the reusable Dictionary position. The remaining bits store byte cost.
#[derive(Clone, Copy)]
struct Entry(i64);
impl Entry {
    fn new(slot: usize, kind: i32, position: usize, bytes: i64) -> Self {
        Entry(slot as i64 | i64::from(kind) << 7 | (position as i64) << 11 | bytes << 14)
    }
    fn slot(self) -> usize {
        (self.0 & 127) as usize
    }
    fn kind(self) -> i32 {
        ((self.0 >> 7) & 15) as i32
    }
    fn position(self) -> usize {
        ((self.0 >> 11) & 7) as usize
    }
    fn bytes(self) -> i64 {
        self.0 >> 14
    }
    fn urgent(self) -> bool {
        matches!(self.kind(), URGENT | CANCEL)
    }
}

#[derive(Default)]
struct Summary {
    used: u64,
    requests: u64,
    urgent: Option<usize>,
    ordinary: Option<usize>,
    latest: [Option<usize>; COALESCED],
    first_latest: Option<usize>,
    windows_latest: Option<(usize, usize)>,
}

fn inspect(state: &[i64]) -> Option<Summary> {
    if !(0..=CAPACITY as i64).contains(&state[COUNT])
        || !(0..=BYTE_BUDGET).contains(&state[BYTES])
        || !(0..=4).contains(&state[BURST])
        || !(0..=0xfffff).contains(&state[FREE])
    {
        return None;
    }
    let count = state[COUNT] as usize;
    let mut info = Summary::default();
    let mut occupied = 0u8;
    let mut total = 0;
    for (ix, &raw) in state[HEADER..HEADER + count].iter().enumerate() {
        let entry = Entry(raw);
        if !(0..=MAX_PACKET).contains(&entry.bytes()) || entry.kind() > LAST_KIND {
            return None;
        }
        total += entry.bytes();
        if entry.kind() >= CLIPBOARD {
            let n = (entry.kind() - CLIPBOARD) as usize;
            let pos = entry.position();
            if entry.slot() != REGULAR + n
                || info.latest[n].is_some()
                || pos >= COALESCED
                || occupied & (1 << pos) != 0
            {
                return None;
            }
            occupied |= 1 << pos;
            info.latest[n] = Some(ix);
            info.first_latest.get_or_insert(ix);
            if info.windows_latest.is_none_or(|(first, _)| pos < first) {
                info.windows_latest = Some((pos, ix))
            }
        } else {
            if entry.slot() >= REGULAR || entry.position() != 0 {
                return None;
            }
            let bit = 1u64 << entry.slot();
            if info.used & bit != 0 {
                return None;
            }
            info.used |= bit;
            if entry.kind() == REQUEST {
                info.requests |= bit
            }
            if entry.urgent() {
                info.urgent.get_or_insert(ix);
            } else {
                info.ordinary.get_or_insert(ix);
            }
        }
    }
    // The reusable positions form a dense prefix when combined with live keys.
    let mut free = state[FREE];
    while free != 0 {
        let tag = free & 15;
        if !(1..=COALESCED as i64).contains(&tag) {
            return None;
        }
        let bit = 1u8 << (tag - 1);
        if occupied & bit != 0 {
            return None;
        }
        occupied |= bit;
        free >>= 4;
    }
    if total != state[BYTES] || occupied & (occupied + 1) != 0 {
        return None;
    }
    Some(info)
}

fn remove(state: &mut [i64], ix: usize) -> i32 {
    let at = HEADER + ix;
    let end = HEADER + state[COUNT] as usize;
    let entry = Entry(state[at]);
    if entry.kind() >= CLIPBOARD {
        state[FREE] = (state[FREE] << 4) | (entry.position() as i64 + 1)
    }
    state.copy_within(at + 1..end, at);
    state[end - 1] = 0;
    state[COUNT] -= 1;
    state[BYTES] -= entry.bytes();
    entry.slot() as i32
}

fn discard(state: &mut [i64], matched: impl Fn(Entry) -> bool) -> i32 {
    let mut write = HEADER;
    let end = HEADER + state[COUNT] as usize;
    for read in HEADER..end {
        let entry = Entry(state[read]);
        if matched(entry) {
            state[BYTES] -= entry.bytes()
        } else {
            state[write] = entry.0;
            write += 1
        }
    }
    if write == end {
        return EMPTY;
    }
    state[write..end].fill(0);
    state[COUNT] = (write - HEADER) as i64;
    REMOVED
}

fn offer(state: &mut [i64], info: &Summary, kind: i32, bytes: i64, mask: u64) -> i32 {
    if !(0..=LAST_KIND).contains(&kind) || bytes < 0 {
        return INVALID;
    }
    if kind == CANCEL && mask != 0 {
        if mask & !info.requests != 0 {
            return INVALID;
        }
        return discard(state, |entry| {
            entry.kind() == REQUEST && (mask >> entry.slot()) & 1 != 0
        });
    }
    if bytes > MAX_PACKET {
        return OVERFLOW;
    }
    let index = state[COUNT] as usize;
    let (slot, position) = if kind >= CLIPBOARD {
        let n = (kind - CLIPBOARD) as usize;
        let slot = REGULAR + n;
        if let Some(ix) = info.latest[n] {
            // Replacing a coalesced message preserves its position in both
            // platforms' ordering and subtracts its old byte charge first.
            let existing = Entry(state[HEADER + ix]);
            let next = state[BYTES] - existing.bytes() + bytes;
            if next > BYTE_BUDGET {
                return OVERFLOW;
            }
            state[HEADER + ix] = Entry::new(slot, kind, existing.position(), bytes).0;
            state[BYTES] = next;
            return slot as i32;
        }
        if state[BYTES] + bytes > BYTE_BUDGET {
            return OVERFLOW;
        }
        let pos = if state[FREE] == 0 {
            index - info.used.count_ones() as usize
        } else {
            let position = (state[FREE] & 15) as usize - 1;
            state[FREE] >>= 4;
            position
        };
        (slot, pos)
    } else {
        if info.used == u64::MAX || state[BYTES] + bytes > BYTE_BUDGET {
            return OVERFLOW;
        }
        ((!info.used).trailing_zeros() as usize, 0)
    };
    state[HEADER + index] = Entry::new(slot, kind, position, bytes).0;
    state[COUNT] += 1;
    state[BYTES] += bytes;
    slot as i32
}

fn take(state: &mut [i64], info: &Summary, windows: bool) -> i32 {
    // An urgent burst yields to a normal item after at most four deliveries.
    if let Some(ix) = info.ordinary.filter(|_| state[BURST] >= 4) {
        state[BURST] = 0;
        return remove(state, ix);
    }
    if let Some(ix) = info.urgent.or(info.latest[0]) {
        state[BURST] = (state[BURST] + 1).min(4);
        return remove(state, ix);
    }
    if let Some(ix) = info.ordinary {
        state[BURST] = 0;
        return remove(state, ix);
    }
    let first = if windows {
        info.windows_latest.map(|(_, ix)| ix)
    } else {
        info.first_latest
    };
    first.map_or(EMPTY, |ix| remove(state, ix))
}

/// Operate on a zero-initialized 73-word state. Return a packet slot 0..68,
/// 69 for a completed cancellation, -1 for empty, -2 for overflow, -3 for a
/// closed channel, or -4 for invalid metadata. State[0] is the item count, or
/// -1 after close. bytes is the length of the serialized UTF-8 payload.
pub fn companion_outbox(state: &mut [i64], event: i32, kind: i32, bytes: i32, mask: i64) -> i32 {
    if state.len() != OUTBOX_WORDS {
        return INVALID;
    }
    if state[COUNT] == -1 {
        return CLOSED;
    }
    if event == CLOSE {
        state.fill(0);
        state[COUNT] = -1;
        return 0;
    }
    let Some(info) = inspect(state) else {
        return INVALID;
    };
    match event {
        OFFER => offer(state, &info, kind, i64::from(bytes), mask as u64),
        TAKE if matches!(kind, 0 | 1) => take(state, &info, kind == 1),
        REMOVE_CLIPBOARD => info.latest[0].map_or(EMPTY, |ix| remove(state, ix)),
        REMOVE_NOTICES => discard(state, |entry| entry.kind() == NOTICE),
        _ => INVALID,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn latest_drop_order_matches_both_host_collections() {
        let mut q = [0; OUTBOX_WORDS];
        assert_eq!(companion_outbox(&mut q, OFFER, 7, 12, 0), 66);
        assert_eq!(companion_outbox(&mut q, OFFER, 8, 13, 0), 67);
        assert_eq!(companion_outbox(&mut q, TAKE, 0, 0, 0), 66);
        assert_eq!(companion_outbox(&mut q, OFFER, 9, 14, 0), 68);
        let mut windows = q;
        assert_eq!(companion_outbox(&mut q, TAKE, 0, 0, 0), 67);
        assert_eq!(companion_outbox(&mut windows, TAKE, 1, 0, 0), 68);
        assert_eq!(companion_outbox(&mut q, TAKE, 0, 0, 0), 68);
        assert_eq!(companion_outbox(&mut windows, TAKE, 1, 0, 0), 67);
        assert_eq!(companion_outbox(&mut q, TAKE, 0, 0, 0), EMPTY);
        assert_eq!(companion_outbox(&mut windows, TAKE, 1, 0, 0), EMPTY);
    }
    #[test]
    fn highest_mask_bit_and_all_latest_slots_can_be_occupied_together() {
        let mut q = [0; OUTBOX_WORDS];
        for i in 0..64 {
            assert_eq!(companion_outbox(&mut q, OFFER, REQUEST, 4, 0), i);
        }
        assert_eq!(companion_outbox(&mut q, OFFER, URGENT, 12, 0), OVERFLOW);
        for kind in 5..=9 {
            assert_eq!(companion_outbox(&mut q, OFFER, kind, 9, 0), 64 + kind - 5);
        }
        assert_eq!(q[COUNT], 69);
        assert_eq!(
            companion_outbox(&mut q, OFFER, CANCEL, 30, i64::MIN | 1),
            REMOVED
        );
        assert_eq!(q[COUNT], 67);
        assert_eq!(companion_outbox(&mut q, OFFER, NOTICE, 8, 0), 0);
        assert_eq!(companion_outbox(&mut q, OFFER, URGENT, 8, 0), 63);
        assert_eq!(companion_outbox(&mut q, REMOVE_NOTICES, 0, 0, 0), REMOVED);
        assert_eq!(companion_outbox(&mut q, REMOVE_CLIPBOARD, 0, 0, 0), 64);
        assert_eq!(companion_outbox(&mut q, TAKE, 1, 0, 0), 63);
        assert_eq!(companion_outbox(&mut q, TAKE, 1, 0, 0), 1);
        assert_eq!(companion_outbox(&mut q, CLOSE, 0, 0, 0), 0);
        assert_eq!(companion_outbox(&mut q, OFFER, 1, 2, 0), CLOSED);
        assert_eq!(companion_outbox(&mut q, CLOSE, 0, 0, 0), CLOSED);
    }
    #[test]
    fn byte_budget_accounts_for_replacement_before_committing_a_slot() {
        let mut state = [0; OUTBOX_WORDS];
        for i in 0..7 {
            assert_eq!(companion_outbox(&mut state, OFFER, 0, 131072, 0), i);
        }
        assert_eq!(
            companion_outbox(&mut state, OFFER, CLIPBOARD, 131072, 0),
            64
        );
        assert_eq!(
            companion_outbox(&mut state, OFFER, CLIPBOARD, 131071, 0),
            64
        );
        assert_eq!(companion_outbox(&mut state, OFFER, 0, 1, 0), 7);
        let before = state;
        assert_eq!(
            companion_outbox(&mut state, OFFER, CLIPBOARD, 131072, 0),
            OVERFLOW
        );
        assert_eq!(state, before);
        assert_eq!(
            companion_outbox(&mut state, OFFER, CLIPBOARD, 131073, 0),
            OVERFLOW
        );
        assert_eq!(state, before);
        assert_eq!(companion_outbox(&mut state, OFFER, CANCEL, 1, 1), INVALID);
        assert_eq!(state, before);
    }
    #[test]
    fn four_urgent_packets_yield_to_a_normal_packet() {
        let mut state = [0; OUTBOX_WORDS];
        assert_eq!(companion_outbox(&mut state, OFFER, 0, 5, 0), 0);
        for i in 1..=5 {
            assert_eq!(companion_outbox(&mut state, OFFER, URGENT, 2, 0), i)
        }
        for i in 1..=4 {
            assert_eq!(companion_outbox(&mut state, TAKE, 0, 0, 0), i)
        }
        assert_eq!(companion_outbox(&mut state, TAKE, 0, 0, 0), 0);
        assert_eq!(companion_outbox(&mut state, TAKE, 0, 0, 0), 5);
    }
}
