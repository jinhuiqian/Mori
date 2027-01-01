//! Per-attempt transfer decisions. No sockets, device credentials, paths,
//! transfer identifiers or content bytes are stored here. Android binds these
//! transitions to one live, authenticated job and owns all durable writes.

pub const MAX_SIZE: i64 = 1024 * 1024 * 1024;
const RECEIVE_RESERVE: i64 = 64 * 1024 * 1024;

const OFFER: i64 = 0;
const CHECK_PREFIX: i64 = 1;
const SENDING: i64 = 2;
const RECEIPT: i64 = 3;
const FETCH: i64 = 4;
const RECEIVING: i64 = 5;
const VERIFY: i64 = 6;
const SAVED: i64 = 7;
const STOPPED: i64 = 8;
const RETRIED: i64 = 1;
const RESUMABLE: i64 = 2;
const PAYLOAD_STARTED: i64 = 4;

pub const READY: i32 = 0;
pub const PREFIX: i32 = 1;
pub const RESTART: i32 = 2;
pub const RESET_PART: i32 = 3;
pub const WAIT: i32 = 4;
pub const INVALID: i32 = -1;
pub const HASH_MISMATCH: i32 = -2;
pub const BAD_RECEIPT: i32 = -3;
pub const PEER_CHANGED: i32 = -4;
pub const NO_PROGRESS: i32 = -5;

pub const WORDS: usize = 6;

/// The control block belongs to the single sending or receiving coroutine.
/// Restarts reuse this record. Reconnection gets a new one and revalidates
/// against the durable job and the selected device before sending more bytes.
#[derive(Debug)]
pub struct Flow {
    total: i64,
    phase: i64,
    offset: i64,
    transferred: i64,
    last_report_ms: i64,
    flags: i64,
}
impl Flow {
    pub fn from_words(
        [total, phase, offset, transferred, last_report_ms, flags]: [i64; WORDS],
    ) -> Option<Self> {
        if !(0..=MAX_SIZE).contains(&total)
            || !(0..=total).contains(&offset)
            || !(offset..=total).contains(&transferred)
            || !(OFFER..=STOPPED).contains(&phase)
            || flags & !7 != 0
        {
            return None;
        }
        Some(Self {
            total,
            phase,
            offset,
            transferred,
            last_report_ms,
            flags,
        })
    }
    pub fn words(&self) -> [i64; WORDS] {
        [
            self.total,
            self.phase,
            self.offset,
            self.transferred,
            self.last_report_ms,
            self.flags,
        ]
    }
    fn stop(&mut self, why: i32) -> i32 {
        self.phase = STOPPED;
        why
    }
    pub fn upload_ready(&mut self, resume: bool, offset: i64) -> i32 {
        if self.phase != OFFER {
            return self.stop(INVALID);
        }
        if !resume {
            // An older receiver advertises no negotiated range. An offset
            // in that reply is not trustworthy and must never skip bytes.
            self.phase = SENDING;
            self.flags |= PAYLOAD_STARTED;
            return READY;
        }
        if !(0..=self.total).contains(&offset) {
            return self.stop(INVALID);
        }
        self.phase = CHECK_PREFIX;
        self.offset = offset;
        self.transferred = offset;
        self.flags |= RESUMABLE;
        PREFIX
    }
    pub fn prefix(&mut self, matches: bool) -> i32 {
        if self.phase != CHECK_PREFIX {
            return self.stop(INVALID);
        }
        if matches {
            self.phase = SENDING;
            self.flags |= PAYLOAD_STARTED;
            READY
        } else if self.flags & RETRIED == 0 {
            // A single restart on a *new* authenticated connection. No prefix
            // from the failed attempt survives into the next file offer.
            self.phase = OFFER;
            self.offset = 0;
            self.transferred = 0;
            self.flags = RETRIED;
            RESTART
        } else {
            self.stop(HASH_MISMATCH)
        }
    }
    pub fn fetch(&mut self, resume: bool, local_length: i64) -> i32 {
        if self.phase != OFFER {
            return self.stop(INVALID);
        }
        self.phase = FETCH;
        if resume {
            self.flags |= RESUMABLE
        }
        if !resume || !(0..=self.total).contains(&local_length) {
            return RESET_PART;
        }
        self.offset = local_length;
        self.transferred = local_length;
        READY
    }
    pub fn space(&self, available: i64) -> bool {
        self.phase == FETCH && available >= self.total - self.offset + RECEIVE_RESERVE
    }
    pub fn download_ready(&mut self, reset: bool, metadata: bool, server_offset: i64) -> i32 {
        if self.phase != FETCH {
            return self.stop(INVALID);
        }
        if reset {
            return self.stop(WAIT);
        }
        if !metadata || (self.flags & RESUMABLE != 0 && self.offset != server_offset) {
            return self.stop(INVALID);
        }
        self.phase = RECEIVING;
        READY
    }
    pub fn payload_left(&self) -> Option<i64> {
        matches!(self.phase, SENDING | RECEIVING).then_some(self.total - self.transferred)
    }
    pub fn progress(&self) -> i32 {
        (self.transferred * 100 / self.total.max(1)) as i32
    }
    pub fn add(&mut self, bytes: i32, now_ms: i64) -> i32 {
        let interval = match self.phase {
            SENDING => 150,
            RECEIVING => 200,
            _ => return self.stop(INVALID),
        };
        if bytes < 0 || i64::from(bytes) > self.total - self.transferred {
            return self.stop(INVALID);
        }
        self.transferred += i64::from(bytes);
        if now_ms.wrapping_sub(self.last_report_ms) <= interval {
            return NO_PROGRESS;
        }
        self.last_report_ms = now_ms;
        self.progress()
    }
    pub fn flushed(&mut self) -> i32 {
        if self.transferred != self.total {
            return self.stop(INVALID);
        }
        self.phase = match self.phase {
            SENDING => RECEIPT,
            RECEIVING => VERIFY,
            _ => return self.stop(INVALID),
        };
        READY
    }
    pub fn receipt(&mut self, success: bool, matching_hash: bool, size: i64) -> i32 {
        // A duplicate may already be saved before the first byte. A second
        // receipt on a completed attempt may not commit the job a second time.
        if !matches!(self.phase, OFFER | RECEIPT) {
            return self.stop(INVALID);
        }
        if !success || !matching_hash || size != self.total {
            return self.stop(BAD_RECEIPT);
        }
        self.phase = SAVED;
        READY
    }
    pub fn verified(&mut self, matching_hash: bool, same_peer: bool) -> i32 {
        if self.phase != VERIFY {
            return self.stop(INVALID);
        }
        if !matching_hash {
            return self.stop(HASH_MISMATCH);
        }
        if !same_peer {
            return self.stop(PEER_CHANGED);
        }
        self.phase = SAVED;
        READY
    }
    pub fn uncertain_legacy(&self) -> bool {
        // Keep the existing no-retry rule through TLS shutdown. An older
        // peer cannot safely deduplicate a retry caused by a close failure.
        self.flags & PAYLOAD_STARTED != 0 && self.flags & RESUMABLE == 0
    }
}

pub const FAIL: i32 = 0;
pub const RETRY_JOB: i32 = 1;
pub const RETRY_LINK: i32 = 2;
pub const CANCEL: i32 = 3;

pub fn outgoing_failure(code: &str, io: bool, connection: bool) -> i32 {
    if connection
        || matches!(
            code,
            "PC_NOT_FOUND"
                | "CONNECT_TIMEOUT"
                | "PC_OFFLINE"
                | "CONNECT_FAILED"
                | "FILE_BUSY"
                | "WIFI_REQUIRED"
                | "DEVICE_INACTIVE"
        )
    {
        RETRY_LINK
    } else if io || matches!(code, "PC_CLOSED" | "FILE_NETWORK") {
        RETRY_JOB
    } else if code == "FILE_CANCELLED" {
        CANCEL
    } else {
        FAIL
    }
}
pub fn incoming_transient(code: &str, network_io: bool, out_of_space: bool) -> bool {
    !out_of_space
        && (network_io
            || matches!(
                code,
                "PC_NOT_FOUND" | "PC_CLOSED" | "FILE_BUSY" | "WIFI_REQUIRED" | "DEVICE_INACTIVE"
            ))
}

/// Stable bit assignments for the Android adapter. Transfer phases on the wire
/// and in the local store remain their original strings.
pub const PENDING: i32 = 1;
pub const RETRYABLE: i32 = 2;
pub const NEW_WIRE: i32 = 4;
pub const PRESENT_SHIFT: u32 = 8;
pub fn job_flags(phase: &str, awaiting: bool) -> i32 {
    let (flags, presentation) = match phase {
        "queued" => (PENDING, 1),
        "sending" => (PENDING, if awaiting { 3 } else { 2 }),
        "sent" => (0, 4),
        "paused" => (PENDING | RETRYABLE, 5),
        "cancelled" => (RETRYABLE | NEW_WIRE, 6),
        "failed" => (RETRYABLE, 7),
        _ => (0, 0),
    };
    flags | (presentation << PRESENT_SHIFT)
}
pub fn may_mark(
    current: &str,
    next: &str,
    same_owner: bool,
    same_wire: bool,
    retired_pair: bool,
) -> bool {
    same_owner
        && same_wire
        && !matches!(current, "removed" | "sent")
        && !((current == "cancelled" || retired_pair)
            && matches!(next, "queued" | "sending" | "paused"))
}

/// Delivery is idempotent only for the originating peer. Receipts from older
/// versions have no owner field and keep their historic ID/hash behavior.
pub fn known_receipt(peer_known: bool, same_peer: bool, same_hash: bool) -> i32 {
    if peer_known && !same_peer {
        PEER_CHANGED
    } else if same_hash {
        1
    } else {
        0
    }
}

pub fn batch_flags(
    peer_visible: bool,
    expected_batch: bool,
    busy: bool,
    empty_message: bool,
) -> i32 {
    let mut flags = 0;
    if peer_visible {
        flags |= 1
    }
    if peer_visible && busy {
        flags |= 2
    }
    if peer_visible && busy && expected_batch {
        flags |= 4
    }
    if peer_visible && !empty_message {
        flags |= 8
    }
    if !peer_visible && busy {
        flags |= 16
    }
    flags
}

/// First delay is two seconds. After six failed attempts the original
/// sixty-second ceiling applies, including across a network wakeup.
pub fn backoff(attempts: i32) -> i64 {
    (1000_i64 << attempts.clamp(1, 6)).min(60_000)
}

pub const TIED: u32 = 1 << 31;
#[derive(Default)]
pub struct Selection {
    best: Option<(i64, i64, i32)>,
    tied: bool,
    first_ready: Option<i64>,
}
impl Selection {
    pub fn add(
        &mut self,
        index: i32,
        size: i64,
        updated: i64,
        deadline: i64,
        network_after: i64,
        now: i64,
    ) {
        let ready = network_after.max(deadline);
        self.first_ready = Some(self.first_ready.map_or(ready, |old| old.min(ready)));
        if ready > now {
            return;
        }
        match self.best {
            Some((s, t, _)) if (size, updated) > (s, t) => {}
            Some((s, t, _)) if (size, updated) == (s, t) => self.tied = true,
            _ => {
                self.best = Some((size, updated, index));
                self.tied = false
            }
        }
    }
    /// Return a one-based index plus the next wait, with a tie flag so IDs
    /// stay in the JVM and are consulted only for equal size and update time.
    pub fn result(&self, now: i64) -> i64 {
        let wait = self
            .first_ready
            .map_or(60_000, |t| t.saturating_sub(now).clamp(1, 60_000));
        let index = self.best.map_or(0, |(_, _, i)| i as u32 + 1);
        let tie = if self.tied { TIED } else { 0 };
        (wait << 32) | i64::from(tie | index)
    }
}
