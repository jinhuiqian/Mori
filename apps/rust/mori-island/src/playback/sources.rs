//! Source ownership and focus. The host retains native media handles, and
//! resolves COM identity before passing a borrowed, handle-free snapshot.
use super::Text;
use std::{collections::BTreeSet, slice};

#[repr(C)]
pub struct Session {
    key: Text,
    app: Text,
    title: Text,
    artist: Text,
    album: Text,
    previous: usize,
}
impl Session {
    fn player(&self) -> bool {
        self.key
            .units()
            .iter()
            .copied()
            .eq("netease".encode_utf16())
    }
    fn matches(&self, row: &Session) -> bool {
        !self.player()
            && self.app.units() == row.app.units()
            && self.title.units() == row.title.units()
            && self.artist.units() == row.artist.units()
            && self.album.units() == row.album.units()
    }
}

/// # Safety
/// The disjoint arrays and all UTF-16 views must be live for this call.
/// previous contains the matching native session index or usize::MAX.
#[no_mangle]
pub unsafe extern "C" fn mori_island_sessions(
    old: *const Session,
    n: usize,
    rows: *mut Session,
    m: usize,
) {
    if m == 0 || rows.is_null() || old.is_null() {
        return;
    }
    let before = unsafe { slice::from_raw_parts(old, n) };
    let current = unsafe { slice::from_raw_parts_mut(rows, m) };
    let mut used = BTreeSet::new();
    for row in current.iter_mut() {
        let Some(old) = before.get(row.previous) else {
            continue;
        };
        if !row.key.units().is_empty()
            || old.player()
            || old.app.units() != row.app.units()
            || !used.insert(old.key.units())
        {
            row.previous = usize::MAX;
        }
    }
    for i in 0..current.len() {
        let row = &current[i];
        if row.previous < n || !row.key.units().is_empty() {
            continue;
        }
        // The OS can recreate a session. Carry the key only if the full
        // metadata tuple is unique in both sets (two identical tabs may coexist).
        if current.iter().filter(|a| a.matches(row)).take(2).count() != 1 {
            continue;
        }
        let mut previous = before.iter().enumerate().filter(|(_, a)| a.matches(row));
        let Some((index, one)) = previous.next() else {
            continue;
        };
        if previous.next().is_none() && used.insert(one.key.units()) {
            current[i].previous = index;
        }
    }
}

#[repr(C)]
pub struct Source {
    key: Text,
    kind: u32,
    transport: bool,
    playing: bool,
    audible: bool,
    recent: bool,
    muted: bool,
}
impl Source {
    fn priority(&self) -> u8 {
        if self.transport {
            if !self.playing {
                3
            } else if self.muted {
                4
            } else {
                5
            }
        } else if self.muted {
            0
        } else if self.audible {
            2
        } else if self.recent {
            1
        } else {
            0
        }
    }
    fn outranks(&self, b: &Self) -> bool {
        self.priority()
            .cmp(&b.priority())
            .then_with(|| b.kind.cmp(&self.kind))
            .then_with(|| b.key.units().cmp(self.key.units()))
            .is_gt()
    }
}
const LIMIT: usize = 6;
#[repr(C)]
#[derive(Default)]
pub struct Selection {
    slots: [usize; LIMIT],
    count: usize,
    focus: usize,
    pinned: bool,
}
const _: () = {
    assert!(std::mem::size_of::<Session>() == 88);
    assert!(std::mem::size_of::<Source>() == 32);
    assert!(
        std::mem::size_of::<Selection>() == 72 && std::mem::offset_of!(Selection, pinned) == 64
    );
};

fn keep(sources: &[Source], key: &[u16], hold: bool) -> bool {
    let Some(item) = sources.iter().find(|s| s.key.units() == key) else {
        return false;
    };
    if hold {
        return true;
    }
    if !item.transport {
        return false;
    }
    if item.playing && !item.muted {
        return true;
    }
    !sources.iter().any(|other| {
        other.key.units() != key
            && other.transport
            && other.playing
            && (!other.muted || !item.playing)
    })
}

/// # Safety
/// All source views and selected key are borrowed from the current poll.
#[no_mangle]
pub unsafe extern "C" fn mori_island_keep_source(
    rows: *const Source,
    n: usize,
    key: Text,
    hold: bool,
) -> bool {
    if rows.is_null() {
        return false;
    }
    keep(unsafe { slice::from_raw_parts(rows, n) }, key.units(), hold)
}

/// # Safety
/// The caller retains the sources and string views until the output order
/// has been computed. Result indices refer to the unmodified input vector.
#[no_mangle]
pub unsafe extern "C" fn mori_island_focus(
    rows: *const Source,
    n: usize,
    pin: Text,
    last: Text,
    hold: bool,
    out: &mut Selection,
) {
    *out = Selection::default();
    if n == 0 || rows.is_null() {
        return;
    }
    let sources = unsafe { slice::from_raw_parts(rows, n) };
    out.pinned = !pin.units().is_empty() && keep(sources, pin.units(), hold);
    let selected = if out.pinned {
        pin.units()
    } else if hold {
        last.units()
    } else {
        &[]
    };
    let mut desired = None;
    // Only the first six rows can appear. Maintain that ordered prefix without
    // allocating or moving player strings on every 75 ms media poll.
    for (i, item) in sources.iter().enumerate() {
        if !selected.is_empty() && item.key.units() == selected {
            desired = Some(i);
        }
        let slot = out.slots[..out.count]
            .iter()
            .position(|&p| item.outranks(&sources[p]))
            .unwrap_or(out.count);
        if slot >= LIMIT {
            continue;
        }
        if out.count < LIMIT {
            out.count += 1;
        }
        out.slots.copy_within(slot..out.count - 1, slot + 1);
        out.slots[slot] = i;
    }
    if let Some(i) = desired {
        out.focus = out.slots[..out.count]
            .iter()
            .position(|&p| p == i)
            .unwrap_or_else(|| {
                out.slots[LIMIT - 1] = i;
                LIMIT - 1
            });
    }
}

/// # Safety
/// The caller supplies old and current keys plus room for m distinct indices.
#[no_mangle]
pub unsafe extern "C" fn mori_island_mixer_order(
    old: *const Text,
    n: usize,
    now: *const Text,
    m: usize,
    order: *mut usize,
) {
    if old.is_null() || now.is_null() || order.is_null() {
        return;
    }
    let before = unsafe { slice::from_raw_parts(old, n) };
    let current = unsafe { slice::from_raw_parts(now, m) };
    let slots = unsafe { slice::from_raw_parts_mut(order, m) };
    for (i, p) in slots.iter_mut().enumerate() {
        *p = i;
    }
    slots.sort_by_key(|&i| {
        before
            .iter()
            .position(|s| s.units() == current[i].units())
            .map_or(0, |i| i + 1)
    });
}

#[repr(C)]
pub struct Audibility {
    update: bool,
    erase: bool,
    audible: bool,
    recent: bool,
}
#[no_mangle]
pub extern "C" fn mori_island_audibility(
    active: bool,
    muted: bool,
    browser: bool,
    peak: f32,
    history: bool,
    silence_ns: i64,
    out: &mut Audibility,
) {
    let update = !muted && active && peak > 0.004;
    let recent = update || (!muted && history && silence_ns < 8_000_000_000);
    let hold = if browser { 400_000_000 } else { 1_800_000_000 };
    let audible = active && recent && (update || silence_ns < hold);
    *out = Audibility {
        update,
        erase: history && !recent,
        audible,
        recent,
    };
}
