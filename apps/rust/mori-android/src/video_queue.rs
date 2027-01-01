//! Bounded packet ordering for a single encoder session.
//!
//! Queue entries contain only metadata and a slot number. The JVM owns the
//! corresponding ByteArrays, which can be sent to the TLS stream as-is. No
//! codec bytes or JNI references are ever retained by native code.

const SLOTS: usize = 64;
// A lock/consent notification must still fit behind a full control backlog.
pub const FENCE: u8 = SLOTS as u8;
pub const DROP: u8 = FENCE + 1;
pub const CLOSED: u8 = DROP + 1;
pub const BACKLOG: u8 = CLOSED + 1;
const REQUEST_SYNC: u64 = 1 << 8;
const RETIRED: u64 = 1 << 9;
const RETIRED_FENCE: u64 = 1 << 10;
const MAX_FRAME: u32 = 256 * 1024;
const SPARE_BUDGET: u32 = 512 * 1024;
const SPARES: usize = 4;

#[derive(Default, Clone, Copy)]
#[repr(C)]
struct Packet {
    pts: i64,
    queued: i64,
    kind: i32,
    length: u32,
}
impl Packet {
    fn frame(self) -> bool {
        matches!(self.kind, 3 | 4)
    }
}

/// Fixed-size storage with no native heap allocation. State is owned and
/// synchronized by the Java queue. All fields permit zero initialization.
#[repr(C)]
pub struct Queue {
    slots: [Packet; SLOTS + 1],
    order: [u8; SLOTS + 1],
    len: u8,
    frames: u8,
    high: u8,
    frame_bytes: u64,
    live: u64,
    retired: u64,
    flags: u64,
    dropped: u32,
    max_frames: i32,
    max_bytes: i32,
    max_wait: i64,
    closed: u8,
    need_key: u8,
    pool: Pool,
}

impl Queue {
    pub fn new(max_frames: i32, max_bytes: i32, max_wait: i64) -> Self {
        Self {
            slots: [Packet::default(); SLOTS + 1],
            order: [0; SLOTS + 1],
            len: 0,
            frames: 0,
            high: 0,
            frame_bytes: 0,
            live: 0,
            retired: 0,
            flags: 0,
            dropped: 0,
            max_frames,
            max_bytes,
            max_wait,
            closed: 0,
            need_key: 1,
            pool: Pool::default(),
        }
    }
    fn begin(&mut self) {
        self.retired = 0;
        self.flags = 0;
    }
    /// Low byte is a JVM packet slot or outcome. Bits 8–10 indicate actions
    /// for its owner. Upper bytes carry the counters without another JNI call.
    fn finish(&self, status: u8) -> i64 {
        ((self.dropped as u64) << 32 | (self.high as u64) << 16 | self.flags | status as u64) as i64
    }
    pub fn retired(&self) -> i64 {
        self.retired as i64
    }

    fn push(&mut self, slot: u8, packet: Packet) {
        if packet.frame() {
            self.frames += 1;
            self.frame_bytes += u64::from(packet.length);
            self.high = self.high.max(self.frames);
        }
        if slot != FENCE {
            self.live |= 1u64 << slot;
        }
        self.slots[slot as usize] = packet;
        self.order[self.len as usize] = slot;
        self.len += 1;
    }
    fn remove(&mut self, slot: u8, discarded: bool) {
        let packet = self.slots[slot as usize];
        if packet.frame() {
            self.frames -= 1;
            self.frame_bytes -= u64::from(packet.length);
            if discarded {
                self.dropped = self.dropped.wrapping_add(1)
            }
        }
        if slot == FENCE {
            if discarded {
                self.flags |= RETIRED_FENCE
            }
        } else {
            let mask = 1u64 << slot;
            self.live &= !mask;
            if discarded {
                self.retired |= mask;
                self.flags |= RETIRED;
            }
        }
    }
    fn discard(&mut self, mut predicate: impl FnMut(usize, Packet) -> bool) {
        let mut count = 0;
        for n in 0..self.len as usize {
            let slot = self.order[n];
            if predicate(n, self.slots[slot as usize]) {
                self.remove(slot, true);
            } else {
                self.order[count] = slot;
                count += 1;
            }
        }
        self.len = count as u8;
    }
    fn entries(&self) -> impl DoubleEndedIterator<Item = Packet> + ExactSizeIterator + '_ {
        self.order[..self.len as usize]
            .iter()
            .map(|&index| self.slots[index as usize])
    }
    pub fn offer(&mut self, kind: i32, pts: i64, length: i32, replace: bool, now: i64) -> i64 {
        self.begin();
        if self.closed != 0 {
            return self.finish(CLOSED);
        }
        if length < 0 {
            return self.finish(BACKLOG);
        }
        let packet = Packet {
            kind,
            pts,
            queued: now,
            length: length as u32,
        };
        if kind == 1 {
            self.discard(|_, p| p.frame());
            self.need_key = 1;
            self.pool.paused = 0;
        }
        if packet.frame() {
            if self.need_key != 0 && kind != 4 {
                self.dropped = self.dropped.wrapping_add(1);
                return self.finish(DROP);
            }
            let overflow = i32::from(self.frames) >= self.max_frames
                || (self.frames > 0
                    && ((self.frame_bytes + i64::from(length) as u64) as i64
                        > i64::from(self.max_bytes)
                        || self
                            .entries()
                            .find(|p| p.frame())
                            .is_some_and(|p| now.wrapping_sub(p.queued) > self.max_wait)));
            if overflow {
                self.discard(|_, p| p.frame());
                self.need_key = 1;
                if kind != 4 {
                    self.dropped = self.dropped.wrapping_add(1);
                    self.flags |= REQUEST_SYNC;
                    return self.finish(DROP);
                }
            }
            if kind == 4 {
                self.need_key = 0
            }
        } else if replace {
            self.discard(|_, p| p.kind == kind)
        }
        if self.len as usize >= SLOTS {
            return self.finish(BACKLOG);
        }
        // Slots released by this operation are recycled by the Java caller
        // before it installs the incoming owner, even if the slot is reused.
        let slot = (!self.live).trailing_zeros() as u8;
        self.push(slot, packet);
        self.finish(slot)
    }
    pub fn pop(&mut self) -> i32 {
        if self.closed != 0 {
            return -2;
        }
        if self.len == 0 {
            return -1;
        }
        let slot = self.order[0];
        self.order.copy_within(1..self.len as usize, 0);
        self.len -= 1;
        self.remove(slot, false);
        i32::from(slot)
    }
    pub fn has_newer(&self, pts: i64) -> bool {
        self.entries().any(|p| p.frame() && p.pts > pts)
    }
    pub fn stale(&self, pts: i64, queued: i64, now: i64) -> bool {
        now.wrapping_sub(queued) > self.max_wait && self.has_newer(pts)
    }
    pub fn resync(&mut self) -> i64 {
        self.begin();
        if self.closed != 0 {
            return self.finish(CLOSED);
        }
        // Keep all control packets, plus a fresh group from the latest IDR.
        let key = self.entries().rposition(|p| p.kind == 4);
        self.discard(|i, p| p.frame() && key.is_none_or(|key| i < key));
        self.need_key = u8::from(key.is_none());
        if key.is_none() {
            self.flags |= REQUEST_SYNC
        }
        self.finish(DROP)
    }
    pub fn suspend(&mut self, now: i64) -> i64 {
        self.begin();
        if self.closed != 0 {
            return self.finish(CLOSED);
        }
        // Retire the old generation before any API can return its arrays.
        self.pool.retire();
        self.discard(|_, p| matches!(p.kind, 1..=6 | 8));
        self.need_key = 1;
        self.push(
            FENCE,
            Packet {
                kind: 8,
                pts: 0,
                queued: now,
                length: 1,
            },
        );
        self.finish(FENCE)
    }
    pub fn close(&mut self) {
        self.closed = 1;
        self.pool.retire();
        self.len = 0;
        self.frames = 0;
        self.frame_bytes = 0;
        self.live = 0;
    }
    pub fn acquire(&mut self, length: i32) -> i64 {
        self.pool.acquire(length)
    }
    pub fn release(&mut self, generation: i64, length: i32) -> i32 {
        self.pool.release(generation, length)
    }
}

#[derive(Default)]
#[repr(C)]
struct Pool {
    bytes: [u32; SPARES],
    order: [u8; SPARES],
    count: u8,
    paused: u8,
    total: u32,
    generation: i32,
}

impl Pool {
    fn retire(&mut self) {
        self.bytes.fill(0);
        self.count = 0;
        self.total = 0;
        self.paused = 1;
        self.generation = self.generation.wrapping_add(1) & i32::MAX;
    }
    fn remove(&mut self, n: usize) -> usize {
        let slot = self.order[n] as usize;
        self.total -= self.bytes[slot];
        self.bytes[slot] = 0;
        self.order.copy_within(n + 1..self.count as usize, n);
        self.count -= 1;
        slot
    }
    // High word: generation (-1 means unpooled). Low word: capacity and
    // one-based reusable slot, with zero requesting a fresh ByteArray.
    fn acquire(&mut self, length: i32) -> i64 {
        let size = length.max(0) as u32;
        let capacity = if size <= MAX_FRAME {
            (size + 4095) & !4095
        } else {
            size
        };
        let reusable = capacity > 0 && capacity <= MAX_FRAME && self.paused == 0;
        let mut slot = 0;
        if reusable {
            if let Some(n) = (0..self.count as usize)
                .filter(|&i| {
                    (capacity..=capacity + capacity / 2)
                        .contains(&self.bytes[self.order[i] as usize])
                })
                .min_by_key(|&i| self.bytes[self.order[i] as usize])
            {
                slot = self.remove(n) as u32 + 1;
            }
        }
        let generation = if reusable { self.generation } else { -1 };
        (i64::from(generation) << 32) | (i64::from(capacity) << 3) | i64::from(slot)
    }
    // Low nibble: slots to release first. Upper nibble: new one-based slot.
    fn release(&mut self, generation: i64, length: i32) -> i32 {
        if !(1..=MAX_FRAME as i32).contains(&length)
            || self.paused != 0
            || i64::from(self.generation) != generation
        {
            return 0;
        }
        let size = length as u32;
        let mut evicted = 0;
        while self.count as usize >= SPARES || self.total + size > SPARE_BUDGET {
            evicted |= 1 << self.remove(0);
        }
        let Some(slot) = self.bytes.iter().position(|&b| b == 0) else {
            return 0;
        };
        self.bytes[slot] = size;
        self.order[self.count as usize] = slot as u8;
        self.count += 1;
        self.total += size;
        ((slot as i32 + 1) << 4) | evicted
    }
}
