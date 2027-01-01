//! Local connection policy only. All socket I/O, endpoint selection, system
//! permissions, pairing identities and TLS verification stay on Android.

const CLOSED: i64 = 1;
const OWNED: i64 = 2;
const FLAGS: i64 = 3;
const NO_TICKET: i64 = -1;

pub const STALE: i64 = -1;
pub const STOPPED: i64 = -2;
pub const CHECK: i32 = 0;
pub const TRACK: i32 = 1;
pub const RELEASE: i32 = 2;
pub const STOP: i32 = 3;

/// A route change releases a transport without ending the owner's lifetime.
/// A delayed raw or TLS socket from a previous attempt cannot then be adopted.
/// The generation is part of the same word as its state to avoid torn reads.
pub fn transition(state: i64, ticket: i64, event: i32) -> i64 {
    if state < 0 || state & CLOSED != 0 {
        return STOPPED;
    }
    let generation = state & !FLAGS;
    if ticket != NO_TICKET && (ticket < 0 || ticket & !FLAGS != generation) {
        return STALE;
    }
    match event {
        CHECK => state,
        TRACK => state | OWNED,
        RELEASE | STOP => {
            let next = generation.checked_add(4).unwrap_or(CLOSED);
            if event == STOP {
                next | CLOSED
            } else {
                next
            }
        }
        _ => STOPPED,
    }
}

pub fn can_publish(same_owner: bool, expected: i64, current: i64) -> bool {
    same_owner && expected == current
}

/// Keep the current 1, 2, 4, 8, 15 second retry sequence across failures.
/// A successful authenticated reply resets it in the owner.
pub fn next_delay(current: i64) -> i64 {
    current.clamp(1000, 15000).saturating_mul(2).min(15000)
}

pub fn manual_retry(paired: bool, active: bool, available: bool, last: i64, now: i64) -> i32 {
    if !paired {
        1
    } else if !active {
        2
    } else if !available {
        3
    } else if now.wrapping_sub(last) < 3000 {
        4
    } else {
        0
    }
}

pub const PATH_UNCHANGED: i32 = 0;
pub const PATH_LOST: i32 = 1;
pub const PATH_REPLACED: i32 = 2;
pub const OTHER_INTERFACE: i32 = 3;

/// Availability and the route to the paired computer are separate. A new
/// gateway on an unrelated interface must not interrupt a direct connection.
pub fn route(active: bool, paired: bool, changed: bool, new_path: bool, available: bool) -> i32 {
    if !active || !paired || !changed {
        PATH_UNCHANGED
    } else if !new_path {
        OTHER_INTERFACE
    } else if !available {
        PATH_LOST
    } else {
        PATH_REPLACED
    }
}

pub const PAIRED: i32 = 1;
pub const NETWORK: i32 = 1 << 1;
pub const SAME_PEER: i32 = 1 << 2;
pub const WATCH_CONNECTED: i32 = 1 << 3;
pub const SYNC_CONNECTED: i32 = 1 << 4;
pub const BACKGROUND: i32 = 1 << 5;
pub const CLIPBOARD: i32 = 1 << 6;
pub const NOTICES: i32 = 1 << 7;
pub const NOTIFICATIONS: i32 = 1 << 8;

const UNPAIRED: i32 = 0;
const READY: i32 = 1;
const PARTIAL: i32 = 2;
const NO_NETWORK: i32 = 3;
const INACTIVE: i32 = 4;
const ATTENTION: i32 = 5;
const RECONNECTING: i32 = 6;

/// Return localization IDs and service status bits. The presentation layer
/// receives no stale diagnostics from another device or an earlier selection.
pub fn health(facts: i32, watch_epoch: i64, selected_epoch: i64, watch_error: i32) -> i32 {
    let has = |bit| facts & bit != 0;
    let current = can_publish(has(SAME_PEER), watch_epoch, selected_epoch);
    let files = current && has(WATCH_CONNECTED);
    let sync = has(SYNC_CONNECTED);
    let error = if current { watch_error } else { 0 };
    let phase = if !has(PAIRED) {
        UNPAIRED
    } else if files && sync {
        READY
    } else if files || sync {
        PARTIAL
    } else if !has(NETWORK) {
        NO_NETWORK
    } else if error == 1 {
        INACTIVE
    } else if (2..=5).contains(&error) {
        ATTENTION
    } else {
        RECONNECTING
    };
    let detail = match phase {
        UNPAIRED => 0,
        NO_NETWORK => 1,
        INACTIVE => 2,
        PARTIAL if files => 3,
        PARTIAL => 4,
        _ if (2..=5).contains(&error) => error + 3,
        READY if has(BACKGROUND) => 9,
        READY => 10,
        _ => 11,
    };
    let retry = has(PAIRED) && has(NETWORK) && matches!(phase, PARTIAL | RECONNECTING);
    let clipboard = if !has(CLIPBOARD) {
        0
    } else if sync {
        1
    } else {
        2
    };
    let notices = if !has(NOTICES) {
        0
    } else if !has(NOTIFICATIONS) {
        1
    } else if sync {
        2
    } else {
        3
    };
    phase
        | (detail << 4)
        | (i32::from(retry) << 8)
        | (i32::from(files) << 9)
        | (clipboard << 10)
        | (notices << 12)
}

/// Never put a pending-task count in the display state while locked. Only
/// the count and the status code cross the native boundary, never task text.
pub fn notification(online: bool, clipboard: bool, pending: i32, locked: bool) -> i64 {
    let visible = if locked { 0 } else { pending.max(0) };
    let message = match (online, locked, visible > 0, clipboard) {
        (true, true, _, _) => 1,
        (true, false, true, _) => 2,
        (true, false, false, true) => 3,
        (true, false, false, false) => 4,
        (false, false, true, _) => 5,
        _ => 0,
    };
    (i64::from(visible) << 32) | message
}

/// Existing sync capability and paused-store precedence for the foreground
/// workspace. The negotiated capability version itself remains unchanged.
pub fn sync_status(connected: bool, version: i32, blocked: bool) -> i32 {
    if !connected {
        0
    } else if version < 1 {
        1
    } else if blocked {
        2
    } else {
        3
    }
}
