//! NetEase queue projection. Walk one bounded local document at a time,
//! retaining at most five display rows, never the full player library.
use super::Text;
use serde::{
    de::{SeqAccess, Visitor},
    Deserialize, Deserializer,
};
use serde_json::value::RawValue;
use std::{
    ffi::{c_void, OsString},
    fmt,
    fs::OpenOptions,
    io::Read,
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt},
    path::PathBuf,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

const LIMIT: usize = 5;
const MAX_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Deserialize)]
struct QueueFile<'a> {
    #[serde(borrow)]
    list: Option<&'a RawValue>,
    #[serde(borrow)]
    queue: Option<&'a RawValue>,
}
#[derive(Deserialize)]
struct Entry<'a> {
    #[serde(borrow)]
    track: Option<&'a RawValue>,
    #[serde(borrow)]
    id: Option<&'a RawValue>,
    #[serde(borrow)]
    duration: Option<&'a RawValue>,
    #[serde(borrow)]
    name: Option<&'a RawValue>,
    #[serde(borrow)]
    artists: Option<&'a RawValue>,
}
struct Each<F>(F);
impl<'de, F: FnMut(&'de RawValue)> Visitor<'de> for Each<F> {
    type Value = ();
    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("an array")
    }
    fn visit_seq<A: SeqAccess<'de>>(mut self, mut input: A) -> Result<(), A::Error> {
        while let Some(token) = input.next_element::<&RawValue>()? {
            (self.0)(token)
        }
        Ok(())
    }
}
fn each<'a>(value: &'a RawValue, f: impl FnMut(&'a RawValue)) -> Option<()> {
    let mut parser = serde_json::Deserializer::from_str(value.get());
    parser.deserialize_seq(Each(f)).ok()
}

pub(super) fn song_id(id: &RawValue) -> Option<u64> {
    let value = id.get();
    if value.starts_with('"') {
        let s = serde_json::from_str::<String>(value).ok()?;
        if s.len() > 16 || s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        return s.parse().ok().filter(|n| *n != 0);
    }
    let v = serde_json::from_str::<f64>(value).ok()?;
    (v > 0. && v < 9007199254740992. && v.fract() == 0.).then_some(v as u64)
}

fn field(raw: &RawValue) -> Option<Vec<u16>> {
    let value = serde_json::from_str::<String>(raw.get()).ok()?;
    let mut units = Vec::with_capacity(value.len().min(256));
    let mut space = false;
    for c in value.encode_utf16() {
        if matches!(c, 9..=13 | 32 | 0x3000) {
            space = !units.is_empty();
        } else if c >= 32 {
            if space {
                units.push(32);
                space = false;
            }
            units.push(c);
            if units.len() > 256 {
                break;
            }
        }
    }
    Some(units)
}

#[derive(Default)]
pub(super) struct Song {
    pub(super) id: u64,
    pub(super) title: Vec<u16>,
    pub(super) artist: Vec<u16>,
    pub(super) duration: i32,
    index: i32,
    current: bool,
}
pub(super) fn parse_song(raw: &RawValue, strict: bool) -> Option<Song> {
    let mut item = serde_json::from_str::<Entry<'_>>(raw.get()).ok()?;
    if let Some(wrapped) = item.track.filter(|v| v.get().starts_with('{')) {
        item = serde_json::from_str(wrapped.get()).ok()?;
    }
    let id = song_id(item.id?)?;
    let title = field(item.name?)?;
    if title.is_empty() || title.len() > 256 {
        return None;
    }
    let mut artist = Vec::new();
    if let Some(values) = item.artists {
        let mut invalid = false;
        let _ = each(values, |value| {
            if invalid {
                return;
            }
            let Ok(row) = serde_json::from_str::<Entry<'_>>(value.get()) else {
                invalid = strict;
                return;
            };
            let Some(name) = row.name.and_then(field).filter(|v| !v.is_empty()) else {
                return;
            };
            if !artist.is_empty() {
                artist.extend(" / ".encode_utf16());
            }
            artist.extend(name);
            invalid = artist.len() > 256;
        });
        if invalid {
            return None;
        }
    }
    let millis = item
        .duration
        .and_then(|v| serde_json::from_str::<f64>(v.get()).ok())
        .unwrap_or(0.);
    let duration = if (0.0..=86_400_000.0).contains(&millis) {
        millis as i32
    } else if strict {
        return None;
    } else {
        0
    };
    Some(Song {
        id,
        title,
        artist,
        duration,
        ..Default::default()
    })
}

#[derive(Default)]
struct Page {
    rows: Vec<Song>,
    total: usize,
}
impl Page {
    fn parse(data: &[u8], fm: bool, id: u64, wanted: u64, metadata: bool) -> Option<Self> {
        let file = serde_json::from_slice::<QueueFile<'_>>(data).ok()?;
        let list = if fm { file.queue } else { file.list }?;
        let mut rows = Vec::with_capacity(LIMIT);
        let mut current = None;
        let mut total = 0usize;
        each(list, |item| {
            if metadata && current.is_some() {
                return;
            }
            let Some(mut track) = parse_song(item, false) else {
                return;
            };
            track.current = current.is_none() && track.id == id;
            if track.current {
                current = Some(total);
            }
            track.index = total as i32;
            total += 1;
            if metadata {
                if track.current {
                    rows.push(track);
                }
            } else if wanted != 0 {
                if rows.is_empty() && track.id == wanted {
                    rows.push(track);
                }
            } else {
                // Keep one predecessor unless the end of the queue needs more.
                let first = current.unwrap_or(total).saturating_sub(1);
                if total <= first + LIMIT {
                    if rows.len() == LIMIT {
                        rows.remove(0);
                    }
                    rows.push(track);
                }
            }
        })?;
        current?;
        Some(Self { rows, total })
    }
    fn read(log: &[u16], id: u64, wanted: u64, metadata: bool) -> Self {
        if log.is_empty() || id == 0 {
            return Self::default();
        }
        let path = PathBuf::from(OsString::from_wide(log));
        let Some(parent) = path.parent() else {
            return Self::default();
        };
        let root = parent.join("webdata").join("file");
        let mut best = Self::default();
        for (name, fm) in [("playingList", false), ("fmPlay", true)] {
            let Ok(file) = OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
                .open(root.join(name))
            else {
                continue;
            };
            let Ok(info) = file.metadata() else { continue };
            let size = info.len();
            if !(1..=MAX_BYTES).contains(&size) {
                continue;
            }
            let mut data = Vec::with_capacity(size as usize + 1);
            if file.take(size).read_to_end(&mut data).is_err() {
                continue;
            }
            let Some(page) = Self::parse(&data, fm, id, wanted, metadata) else {
                continue;
            };
            if metadata {
                return page;
            }
            if page.total.min(LIMIT) > best.total.min(LIMIT) {
                best = page
            }
            if best.total >= LIMIT {
                break;
            }
        }
        best
    }
    fn emit(&self, ctx: *mut c_void, send: Emit) -> bool {
        self.rows.iter().all(|row| {
            let view = QueueView {
                id: row.id,
                title: Text::borrow(&row.title),
                artist: Text::borrow(&row.artist),
                duration: row.duration,
                index: row.index,
                total: self.total as i32,
                current: row.current,
            };
            unsafe { send(ctx, &view) }
        })
    }
}

pub(super) fn unique(media: &super::identity::Track) -> Option<u64> {
    let base =
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"NetEase\CloudMusic\webdata\file");
    let mut found = None;
    for (name, fm) in [("playingList", false), ("fmPlay", true)] {
        let Ok(file) = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(base.join(name))
        else {
            continue;
        };
        let size = file.metadata().ok()?.len();
        if !(1..=MAX_BYTES).contains(&size) {
            continue;
        }
        let mut data = Vec::with_capacity(size as usize);
        file.take(size).read_to_end(&mut data).ok()?;
        let Ok(doc) = serde_json::from_slice::<QueueFile>(&data) else {
            continue;
        };
        let Some(list) = (if fm { doc.queue } else { doc.list }) else {
            continue;
        };
        if !find_unique(list, media, &mut found) {
            return None;
        }
    }
    found
}
#[test]
fn standalone_rejects_ambiguous_queues() {
    let title = "Amber".encode_utf16().collect::<Vec<_>>();
    let artist = "Mori".encode_utf16().collect::<Vec<_>>();
    let media = super::identity::Track {
        title: Text::borrow(&title),
        artist: Text::borrow(&artist),
        duration: 160000,
    };
    let queue = serde_json::value::RawValue::from_string(
        r#"[{"id":51,"name":"Amber","duration":160000,"artists":[{"name":"Mori"}]}]"#.into(),
    )
    .unwrap();
    let mut id = None;
    assert!(find_unique(&queue, &media, &mut id));
    assert_eq!(id, Some(51));
    let mut other = Some(52);
    assert!(!find_unique(&queue, &media, &mut other));
}
fn find_unique(list: &RawValue, media: &super::identity::Track, found: &mut Option<u64>) -> bool {
    let mut conflict = false;
    each(list, |row| {
        if conflict {
            return;
        }
        let Some(s) = parse_song(row, false) else {
            return;
        };
        if s.artist.is_empty() || s.duration <= 0 {
            return;
        }
        let candidate = super::identity::Track {
            title: Text::borrow(&s.title),
            artist: Text::borrow(&s.artist),
            duration: s.duration,
        };
        if unsafe { super::identity::mori_island_same_recording(media, &candidate, s.id) } {
            conflict = found.is_some_and(|v| v != s.id);
            *found = Some(s.id);
        }
    })
    .is_some()
        && !conflict
}
pub fn around(title: &str, artist: &str, length: i32) -> Vec<crate::desktop::Song> {
    let Some(current) = super::resolve_track(title, artist, length) else {
        return vec![];
    };
    around_id(current)
}
pub fn around_id(current: u64) -> Vec<crate::desktop::Song> {
    let Some(base) = std::env::var_os("LOCALAPPDATA") else {
        return vec![];
    };
    use std::os::windows::ffi::OsStrExt;
    let path = PathBuf::from(base).join(r"NetEase\CloudMusic\cloudmusic.elog");
    let page = Page::read(
        &path.as_os_str().encode_wide().collect::<Vec<_>>(),
        current,
        0,
        false,
    );
    let queue_count = page.total as i32;
    page.rows
        .into_iter()
        .map(|r| crate::desktop::Song {
            queue_count,
            id: r.id,
            index: r.index,
            current: r.current,
            title: r.title,
            artist: r.artist,
            length: r.duration,
        })
        .collect()
}
pub(super) fn metadata(path: &[u16], id: u64) -> Option<Song> {
    Page::read(path, id, 0, true).rows.pop()
}

impl Text {
    pub(super) fn borrow(units: &[u16]) -> Self {
        Self {
            ptr: units.as_ptr(),
            len: units.len(),
        }
    }
}

#[repr(C)]
pub struct QueueView {
    id: u64,
    title: Text,
    artist: Text,
    duration: i32,
    index: i32,
    total: i32,
    current: bool,
}
type Emit = unsafe extern "C" fn(*mut c_void, &QueueView) -> bool;
const _: () = assert!(
    std::mem::size_of::<QueueView>() == 56 && std::mem::offset_of!(QueueView, current) == 52
);
#[derive(Default)]
pub struct Cache {
    page: Page,
    current: u64,
    until: i64,
}

impl Cache {
    fn update(
        &mut self,
        id: u64,
        open: bool,
        now: i64,
        read: impl FnOnce() -> Page,
    ) -> Option<&Page> {
        if id == 0 {
            return None;
        }
        if !open {
            return (id == self.current).then_some(&self.page);
        }
        if id != self.current || now >= self.until {
            let next = read();
            // A partial write may briefly hide the queue. Reuse old positions
            // only for a known exact new song, and only until the next retry.
            let delay = if next.rows.is_empty()
                && id != self.current
                && self.page.rows.iter().any(|r| r.id == id)
            {
                for item in &mut self.page.rows {
                    item.current = item.id == id;
                }
                250
            } else {
                self.page = next;
                if self.page.rows.is_empty() {
                    200
                } else {
                    1200
                }
            };
            self.current = id;
            self.until = now.saturating_add(delay * 1_000_000);
        }
        Some(&self.page)
    }
}

/// # Safety
/// cache belongs to the media worker. Open-panel reads may create a cache
/// on demand. The path and callback are borrowed for this synchronous call.
#[no_mangle]
pub unsafe extern "C" fn mori_island_nearby(
    cache: &mut *mut Cache,
    path: Text,
    id: u64,
    open: bool,
    now: i64,
    ctx: *mut c_void,
    send: Emit,
) -> bool {
    if id == 0 || path.units().is_empty() {
        return true;
    }
    if cache.is_null() {
        if !open {
            return true;
        }
        *cache = Box::into_raw(Box::default());
    }
    let state = unsafe { &mut **cache };
    let page = state.update(id, open, now, || Page::read(path.units(), id, 0, false));
    page.is_none_or(|p| p.emit(ctx, send))
}
/// # Safety
/// The path and callback are borrowed for this synchronous call only.
#[no_mangle]
pub unsafe extern "C" fn mori_island_queue_read(
    path: Text,
    id: u64,
    wanted: u64,
    metadata: bool,
    ctx: *mut c_void,
    send: Emit,
) -> bool {
    Page::read(path.units(), id, wanted, metadata).emit(ctx, send)
}
/// # Safety
/// Only a handle created by mori_island_nearby may be released.
#[no_mangle]
pub unsafe extern "C" fn mori_island_queue_close(cache: *mut Cache) {
    if !cache.is_null() {
        drop(unsafe { Box::from_raw(cache) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn queue_positions_match_the_valid_recording_order_at_both_ends() {
        let data=br#"{"list":[{"id":"11","name":"one"},{"id":0,"name":"bad"},{"track":{"id":12,"name":"two","artists":[{"name":"A"},{"name":"B"}]}},{"id":13,"name":"three"},{"id":14,"name":"four"},{"id":15,"name":"five"},{"id":16,"name":"six"},{"id":17,"name":"seven"}]}"#;
        for (current, start) in [(11, 0), (12, 0), (13, 1), (14, 2), (16, 2), (17, 2)] {
            let page = Page::parse(data, false, current, 0, false).unwrap();
            assert_eq!(page.total, 7);
            assert_eq!(page.rows.len(), 5);
            assert_eq!(page.rows[0].index, start);
            assert_eq!(page.rows.iter().find(|r| r.current).unwrap().id, current);
        }
        let row = Page::parse(data, false, 17, 12, false).unwrap();
        assert_eq!(row.rows[0].index, 1);
        assert_eq!(String::from_utf16_lossy(&row.rows[0].artist), "A / B");
        assert!(Page::parse(data, false, 999, 12, false).is_none());
    }
    #[test]
    fn no_closed_panel_disk_reads_and_partial_writes_do_not_replace_the_queue() {
        let mut cache = Cache::default();
        let song = |id| Song {
            id,
            ..Song::default()
        };
        assert!(cache.update(3, false, 1, || panic!()).is_none());
        cache.update(3, true, 10, || Page {
            rows: vec![song(3), song(4)],
            total: 2,
        });
        assert_eq!(
            cache.update(3, false, 20, || panic!()).unwrap().rows.len(),
            2
        );
        assert!(cache.update(4, true, 30, Page::default).unwrap().rows[1].current);
        assert_eq!(
            cache
                .update(4, true, 240_000_000, || panic!())
                .unwrap()
                .rows
                .len(),
            2
        );
        assert!(cache
            .update(4, true, 260_000_000, Page::default)
            .unwrap()
            .rows
            .is_empty());
    }
}
