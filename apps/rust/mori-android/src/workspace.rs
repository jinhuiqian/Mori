//! Android presentation policy. Flutter codecs and platform APIs remain in
//! their original owners. Only method names, epochs and equality flags enter.

pub fn route(method: &str, version_one: bool, id_length: i32) -> i32 {
    if !version_one || !(1..=100).contains(&id_length) {
        return -1;
    }
    match method {
        "pairing.open" => 1,
        "pairing.close" => 2,
        "pairing.retry" => 3,
        "pairing.cancel" => 4,
        "pairing.choose" => 5,
        "pairing.probe" => 6,
        "pairing.confirm" => 7,
        value if value.starts_with("pairing.") => 8,
        "setup.close" => 9,
        "diagnostics.close" => 10,
        value if value.starts_with("todo.") => 11,
        "connection.retry" => 12,
        "mirror.start" => 13,
        "mirror.stop" => 14,
        "library.permissions.shareMedia"
        | "library.permissions.media"
        | "library.permissions.addFolder"
        | "library.permissions.system" => 15,
        value if value.starts_with("library.permissions.") => 16,
        value if value.starts_with("setup.") => 17,
        value if value.starts_with("updates.") => 18,
        value if value.starts_with("diagnostics.") => 19,
        "storage.refresh" => 20,
        "storage.clearPreviews" => 21,
        "shares.dismiss" => 22,
        "transfers.cancelBatch" => 23,
        "files.preview" => 24,
        "transfers.preview" => 25,
        "settings.set" => 26,
        "permissions.open" => 27,
        "files.camera" => 28,
        "files.pick" => 29,
        "history.query" => 30,
        "history.get" => 31,
        "history.copy" => 32,
        "history.delete" => 33,
        "history.clear" => 34,
        "history.settings" => 35,
        "history.openUrl" => 36,
        value if value.starts_with("history.") => 37,
        "messages.clear" => 38,
        "messages.remove" => 39,
        "messages.copy" => 40,
        "devices.select" => 41,
        "incoming.cancel" => 42,
        "incoming.retry" => 43,
        "files.delete" => 44,
        "files.share" => 45,
        "transfers.open" => 46,
        "transfers.share" => 47,
        "transfers.remove" => 48,
        "transfers.retry" => 49,
        "files.open" => 50,
        _ => 0,
    }
}

// Mailbox words: emitted sequence, route sequence, visibility generation,
// foreground/invalidation bits and current event listener generation.
pub const MAILBOX: usize = 5;
const LIVE: i64 = 1;
const INVALIDATED: i64 = 2;
pub fn event(s: &mut [i64; MAILBOX], op: i32, a: i64, b: i64, flag: bool) -> i64 {
    match op {
        1 => {
            s[1] = a.max(0);
            s[1]
        }
        2 => {
            s[1] = s[1].saturating_add(1);
            s[3] |= INVALIDATED;
            s[1]
        }
        3 => {
            s[2] = s[2].saturating_add(1);
            s[3] = LIVE | INVALIDATED;
            s[2]
        }
        4 => {
            s[2] = s[2].saturating_add(1);
            s[3] = INVALIDATED;
            if !flag {
                return 0;
            }
            s[0] = s[0].saturating_add(1);
            s[0]
        }
        5 => {
            s[4] = s[4].saturating_add(1);
            s[3] |= INVALIDATED;
            s[4]
        }
        6 => {
            s[3] |= INVALIDATED;
            0
        }
        7 => {
            if a != s[2] || b != s[4] || s[3] & LIVE == 0 || (!flag && s[3] & INVALIDATED == 0) {
                return 0;
            }
            s[3] &= !INVALIDATED;
            s[0] = s[0].saturating_add(1);
            s[0]
        }
        _ => -1,
    }
}

pub fn same_request(sequence: i64, route: i64, current: i64, current_route: i64) -> bool {
    sequence == current && route == current_route && (route == -1 || route == sequence)
}

pub fn route_readiness(flags: i32, expected: i64, current: i64) -> i32 {
    // Bits 0,1: original owner and civil day. Foreground state cannot revive
    // a request that belonged to a different device or selection generation.
    if flags & 3 != 3 || expected != current {
        return 2;
    }
    // Restored, foreground, unlocked, selected and still remembered.
    if flags & 124 != 124 {
        return 0;
    }
    1
}

pub fn snapshot(flags: i32, visibility: i64, active_visibility: i64) -> i32 {
    if flags & 1 == 0 {
        return 3;
    } // not the same workspace
    if visibility != active_visibility || flags & 6 != 6 {
        return 1;
    } // private
    if flags & 8 == 0 {
        return 2;
    } // same workspace, newer navigation
    0
}
pub fn initial_page(bits: i32) -> i32 {
    if bits & 511 == 0 {
        0
    } else {
        bits.trailing_zeros() as i32
    }
}
// A notification can outlive the sending process. Only reject an owner
// mismatch after restoration, and never revive that request after switching.
pub fn file_route(flags: i32) -> i32 {
    const RESTORED: i32 = 1;
    const UNLOCKED: i32 = 2;
    const CURRENT: i32 = 4;
    const DISCARD: i32 = 8;
    if flags & DISCARD != 0 {
        2
    } else if flags & RESTORED == 0 {
        0
    } else if flags & CURRENT == 0 {
        2
    } else if flags & UNLOCKED == 0 {
        0
    } else {
        1
    }
}

pub fn current(same_device: bool, expected: i64, active: i64) -> bool {
    same_device && expected >= 0 && expected == active
}
