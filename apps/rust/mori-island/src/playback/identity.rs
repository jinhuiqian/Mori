//! Local-only recording matching. A title by itself never supplies an ID.
use super::Text;
use windows_sys::Win32::Globalization::{CompareStringOrdinal, CSTR_EQUAL};

fn equivalent(a: &[u16], b: &[u16]) -> bool {
    if a.is_empty() || b.is_empty() {
        return a.is_empty() && b.is_empty();
    }
    unsafe {
        CompareStringOrdinal(a.as_ptr(), a.len() as i32, b.as_ptr(), b.len() as i32, 1)
            == CSTR_EQUAL
    }
}

pub(super) fn clean(input: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(input.len());
    let mut space = false;
    for &ch in input {
        if matches!(ch, 9..=13 | 32 | 0x3000) {
            space = !out.is_empty();
        } else if ch >= 32 {
            if space {
                out.push(32);
                space = false;
            }
            out.push(ch);
        }
    }
    out
}
fn artists(value: &[u16]) -> impl Iterator<Item = Vec<u16>> + '_ {
    value
        .split(|ch| matches!(*ch, 47 | 0xff0f | 59 | 0xff1b | 0x3001))
        .map(clean)
        .filter(|v| !v.is_empty())
}
#[repr(C)]
pub struct Track {
    pub(crate) title: Text,
    pub(crate) artist: Text,
    pub(crate) duration: i32,
}
const _: () = assert!(std::mem::size_of::<Track>() == 40);

/// # Safety
/// All UTF-16 pointers describe live title and artist fields owned by the
/// media poll. Matching must finish before any metadata update.
#[no_mangle]
pub unsafe extern "C" fn mori_island_same_recording(media: &Track, local: &Track, id: u64) -> bool {
    if id == 0
        || media.title.units().is_empty()
        || !equivalent(media.title.units(), local.title.units())
    {
        return false;
    }
    if media.duration != 0 && local.duration != 0 && media.duration.abs_diff(local.duration) > 4000
    {
        return false;
    }
    let (a, b) = (media.artist.units(), local.artist.units());
    if a.is_empty() || b.is_empty() || equivalent(a, b) {
        return true;
    }
    let mut a = artists(a);
    let mut b = artists(b);
    let (Some(first), Some(other)) = (a.next(), b.next()) else {
        return false;
    };
    if !equivalent(&first, &other) {
        return false;
    }
    // Media keys for duets may expose only the lead artist.
    let Some(second) = a.next() else { return true };
    if !b.next().is_some_and(|peer| equivalent(&peer, &second)) {
        return false;
    }
    for item in a {
        if !b.next().is_some_and(|peer| equivalent(&item, &peer)) {
            return false;
        }
    }
    b.next().is_none()
}

fn ascii_eq(value: &[u16], label: &str) -> bool {
    value.len() == label.len()
        && value
            .iter()
            .zip(label.bytes())
            .all(|(&unit, byte)| unit < 128 && (unit as u8).eq_ignore_ascii_case(&byte))
}
fn concert(title: &[u16]) -> bool {
    if ["现场", "演唱会", "音乐节"].iter().any(|s| {
        title
            .windows(s.encode_utf16().count())
            .any(|w| w.iter().copied().eq(s.encode_utf16()))
    }) {
        return true;
    }
    let letter = |ch: u16| matches!(ch,65..=90|97..=122);
    for (i, window) in title.windows(4).enumerate() {
        if !ascii_eq(window, "live") || i != 0 && letter(title[i - 1]) {
            continue;
        }
        let tail = &title[i + 4..];
        if tail.first().is_some_and(|&ch| letter(ch)) {
            continue;
        }
        if tail.is_empty()
            || tail[0] == '版' as u16
            || tail
                .get(..4)
                .is_some_and(|p| ascii_eq(p, " at ") || ascii_eq(p, " in "))
        {
            return true;
        }
        let prefix = title[..i].iter().rev().find(|&&ch| !matches!(ch, 32 | 9));
        if prefix.is_some_and(|p| "(（[【-/·".encode_utf16().any(|c| c == *p)) {
            return true;
        }
    }
    false
}

/// # Safety
/// title is a UTF-16 view of the current player title. It is never retained.
#[no_mangle]
pub unsafe extern "C" fn mori_island_live_edition(title: Text) -> bool {
    concert(title.units())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn title_matching_requires_a_live_version_tag() {
        let check = |s: &str| concert(&s.encode_utf16().collect::<Vec<_>>());
        assert!(check("曲目（Live）") && check("曲目 LIVE at Venue") && check("音乐节"));
        assert!(!check("Live and Learn") && !check("Olive") && !check("Deliver"));
    }
}
