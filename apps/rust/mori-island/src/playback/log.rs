//! NetEase's local playback clock. Read only the most recent 2 MiB on
//! attach, carry at most a single incomplete line, and accept events only
//! from the player process selected by the existing Win32 window resolver.
use super::{
    mori_island_log_age,
    queue::{metadata, parse_song, song_id, Song},
    Text,
};
use serde::Deserialize;
use serde_json::value::RawValue;
use std::{
    ffi::OsString,
    fs::OpenOptions,
    io::{Read, Seek, SeekFrom},
    mem::zeroed,
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle},
    str,
};
use windows_sys::Win32::Storage::FileSystem::{
    GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE,
};

const READ_LIMIT: u64 = 2 * 1024 * 1024;
const LINE_LIMIT: usize = 65536;

mod native;
pub use native::NetEaseClock;
#[derive(Default)]
#[repr(C)]
pub struct Clocks {
    wall_ns: i64,
    steady_ns: i64,
    uptime: u64,
}
type Sample = extern "C" fn(&mut Clocks);
type Age = extern "C" fn(*const u8, usize, i64) -> i64;

#[derive(Default)]
pub struct Log {
    pid: u32,
    index: u64,
    offset: u64,
    event: u64,
    discontinuity: u64,
    position: i32,
    observed: i64,
    ready: bool,
    playing: bool,
    skip: bool,
    song: Song,
    carry: Vec<u8>,
}
#[repr(C)]
pub struct Observation {
    id: u64,
    discontinuity: u64,
    title: Text,
    artist: Text,
    duration: i32,
    ready: bool,
    playing: bool,
    reset: bool,
}
const _: () = assert!(
    std::mem::size_of::<Observation>() == 56 && std::mem::offset_of!(Observation, ready) == 52
);

#[derive(Deserialize)]
struct Loaded<'a> {
    #[serde(borrow, rename = "songId")]
    id: &'a RawValue,
}
fn unsigned(bytes: &[u8]) -> Option<u64> {
    let start = bytes.iter().position(|b| !b.is_ascii_whitespace())?;
    let digits = &bytes[start + usize::from(bytes[start] == b'+')..];
    let len = digits.iter().take_while(|b| b.is_ascii_digit()).count();
    str::from_utf8(&digits[..len]).ok()?.parse().ok()
}
fn seconds(bytes: &[u8]) -> Option<f64> {
    let start = bytes.iter().position(|b| !b.is_ascii_whitespace())?;
    let value = &bytes[start..];
    let len = value
        .iter()
        .take_while(|b| matches!(**b, b'0'..=b'9' | b'+' | b'-' | b'.' | b'e' | b'E'))
        .count();
    str::from_utf8(&value[..len]).ok()?.parse().ok()
}
fn find(data: &[u8], needle: &[u8]) -> Option<usize> {
    data.windows(needle.len()).position(|v| v == needle)
}

impl Log {
    fn position(&self, now: i64) -> i32 {
        let elapsed = if self.playing {
            now.saturating_sub(self.observed).max(0) / 1_000_000
        } else {
            0
        };
        (i64::from(self.position) + elapsed).clamp(0, i64::from(self.song.duration)) as i32
    }
    fn ingest(
        &mut self,
        line: &[u8],
        path: &[u16],
        clock: &Clocks,
        historical: bool,
        age: Age,
    ) -> Option<()> {
        if line.first() != Some(&b'[') {
            return None;
        }
        let head = line.iter().position(|&c| c == b']')?;
        let mut tags = line.get(1..head)?.splitn(4, |&c| c == b':');
        let id = tags.next()?;
        if !id.iter().all(u8::is_ascii_digit) || unsigned(id)? != self.pid as u64 {
            return None;
        }
        let body = &line[head..];
        let playing = &body[find(body, b"playing")?..];
        let event = &playing[playing.iter().position(|&b| b == b'"')? + 1..];
        let end = find(event, b"\",")?;
        let kind = str::from_utf8(&event[..end]).ok()?;
        let loaded = kind.starts_with("native") && kind.contains("load完成");
        if !loaded
            && !matches!(
                kind,
                "playOneTrackInPlayingList"
                    | "checkPlayPrivilege"
                    | "exitApp"
                    | "setPlayingPosition"
                    | "native播放state"
            )
        {
            return None;
        }
        let _thread = tags.next()?;
        let stamp = tags.next()?;
        let at = unsigned(tags.next()?)?;
        let rollover = (0xf0000000..=u32::MAX as u64).contains(&self.event) && at < 0x10000000;
        if at < self.event && !rollover {
            return None;
        }
        let wall = age(stamp.as_ptr(), stamp.len(), clock.wall_ns);
        let elapsed = if wall != i64::MIN {
            mori_island_log_age(at, clock.uptime, wall, historical)
        } else if historical {
            return None;
        } else {
            0
        };
        let time = clock
            .steady_ns
            .saturating_sub(elapsed.saturating_mul(1_000_000));
        let raw = &event[end + 2..];
        match kind {
            "exitApp" => {
                self.ready = false;
                self.playing = false;
                self.song = Song::default();
            }
            "playOneTrackInPlayingList" | "checkPlayPrivilege" => {
                let data: &RawValue = serde_json::from_slice(raw).ok()?;
                let song = parse_song(data, true)?;
                if kind == "checkPlayPrivilege" && self.song.id != 0 && self.song.id != song.id {
                    return None;
                }
                if self.song.id != song.id {
                    self.playing = false;
                    self.ready = false;
                    self.position = 0;
                }
                self.song = song;
                self.event = at;
                return Some(());
            }
            "setPlayingPosition" => {
                let value = seconds(raw)?;
                if self.song.id == 0 || !(0.0..=86400.0).contains(&value) {
                    return None;
                }
                self.position = (value * 1000.) as i32;
                self.discontinuity = self.discontinuity.wrapping_add(1);
                self.ready = true;
            }
            "native播放state" => {
                let value = unsigned(raw)?;
                if self.song.id == 0 || !matches!(value, 1 | 2) {
                    return None;
                }
                self.position = self.position(time);
                self.playing = value == 1;
                self.ready = true;
            }
            _ if loaded => {
                let payload = serde_json::from_slice::<Loaded<'_>>(raw).ok()?;
                let id = song_id(payload.id)?;
                if self.song.id != id {
                    self.song = metadata(path, id).unwrap_or_default();
                    self.song.id = id;
                }
                self.position = 0;
                self.discontinuity = self.discontinuity.wrapping_add(1);
                self.playing = true;
                self.ready = true;
            }
            _ => return None,
        }
        self.observed = time;
        self.event = at;
        Some(())
    }
    fn consume(
        &mut self,
        bytes: &[u8],
        path: &[u16],
        clock: &Clocks,
        historical: bool,
        age: Age,
    ) -> bool {
        let mut carry = std::mem::take(&mut self.carry);
        let mut changed = false;
        for &b in bytes {
            let high = b >> 4;
            let decoded = ((high ^ ((b.wrapping_add(8)) & 15)) << 4) | (high ^ 3);
            if decoded == b'\n' {
                if !self.skip && self.ingest(&carry, path, clock, historical, age).is_some() {
                    changed = true;
                }
                carry.clear();
                self.skip = false;
            } else if !self.skip {
                if carry.len() < LINE_LIMIT {
                    carry.push(decoded)
                } else {
                    carry.clear();
                    self.skip = true;
                }
            }
        }
        self.carry = carry;
        changed
    }
    fn read(&mut self, path: &[u16], sample: Sample, age: Age) -> Option<bool> {
        if self.pid == 0 || path.is_empty() {
            return None;
        }
        let file = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .open(OsString::from_wide(path))
            .ok()?;
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { zeroed() };
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return None;
        }
        let combine = |a: u32, b: u32| (u64::from(a) << 32) | u64::from(b);
        let index = combine(info.nFileIndexHigh, info.nFileIndexLow);
        let size = combine(info.nFileSizeHigh, info.nFileSizeLow);
        let reset = index != self.index || size < self.offset;
        if reset {
            *self = Self {
                pid: self.pid,
                index,
                discontinuity: self.discontinuity,
                ..Default::default()
            };
        }
        let start = self.offset.max(size.saturating_sub(READ_LIMIT));
        if start == size {
            return reset.then_some(true);
        }
        if start > self.offset {
            self.carry.clear();
            self.skip = true;
        }
        let mut file = file;
        if file.seek(SeekFrom::Start(start)).is_err() {
            return reset.then_some(true);
        }
        let mut bytes = vec![0u8; (size - start) as usize];
        let Ok(count) = file.read(&mut bytes) else {
            return reset.then_some(true);
        };
        let historical = self.offset == 0;
        let mut clocks = Clocks::default();
        sample(&mut clocks);
        self.offset = start + count as u64;
        let changed = self.consume(&bytes[..count], path, &clocks, historical, age);
        (changed || reset).then_some(reset)
    }
}

#[no_mangle]
pub extern "C" fn mori_island_log_new(pid: u32, revision: u64) -> *mut Log {
    Box::into_raw(Box::new(Log {
        pid,
        discontinuity: revision,
        ..Log::default()
    }))
}
/// # Safety
/// The host gives up a unique, valid media-worker handle exactly once.
#[no_mangle]
pub unsafe extern "C" fn mori_island_log_close(log: *mut Log) {
    if !log.is_null() {
        drop(unsafe { Box::from_raw(log) })
    }
}
#[no_mangle]
pub extern "C" fn mori_island_log_position(log: &Log, now: i64) -> i32 {
    log.position(now)
}
/// # Safety
/// The host keeps the path and callbacks live for the duration of this call.
/// Returned title and artist views borrow the log until the next update.
#[no_mangle]
pub unsafe extern "C" fn mori_island_log_update(
    log: &mut Log,
    path: Text,
    sample: Sample,
    age: Age,
    out: &mut Observation,
) -> bool {
    let Some(reset) = log.read(path.units(), sample, age) else {
        return false;
    };
    *out = Observation {
        id: log.song.id,
        discontinuity: log.discontinuity,
        title: Text::borrow(&log.song.title),
        artist: Text::borrow(&log.song.artist),
        duration: log.song.duration,
        ready: log.ready,
        playing: log.playing,
        reset,
    };
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    extern "C" fn wall(_: *const u8, _: usize, _: i64) -> i64 {
        0
    }
    fn packet(pid: u32, at: u64, event: &str, raw: &str) -> Vec<u8> {
        format!("[{pid}:731:1121/160000:{at}] playing \"{event}\",{raw}\n")
            .bytes()
            .map(|c| {
                let hi = (c & 15) ^ 3;
                (hi << 4) | (((c >> 4) ^ hi).wrapping_add(8) & 15)
            })
            .collect()
    }
    #[test]
    fn partial_events_and_transient_player_changes_do_not_replace_the_track() {
        let mut state = Log {
            pid: 45,
            ..Log::default()
        };
        let mut now = Clocks::default();
        let raw =
            r#"{"track":{"id":404,"name":"Song","artists":[{"name":"Author"}],"duration":234000}}"#;
        let bytes = packet(45, 1, "playOneTrackInPlayingList", raw);
        assert!(!state.consume(
            &packet(7, 1, "playOneTrackInPlayingList", raw),
            &[],
            &now,
            false,
            wall
        ));
        assert!(!state.consume(&bytes[..41], &[], &now, false, wall));
        assert!(state.consume(&bytes[41..], &[], &now, false, wall));
        assert_eq!(state.song.id, 404);
        assert!(!state.ready);
        assert!(state.consume(
            &packet(45, 2, "native音源load完成", r#"{"songId":404}"#),
            &[],
            &now,
            false,
            wall
        ));
        assert!(state.ready && state.playing);
        now.steady_ns = 100_000_000;
        assert_eq!(state.position(now.steady_ns), 100);
        assert!(!state.consume(
            &packet(45, 1, "checkPlayPrivilege", raw),
            &[],
            &now,
            false,
            wall
        ));
        assert!(state.consume(
            &packet(45, 3, "setPlayingPosition", "2.375"),
            &[],
            &now,
            false,
            wall
        ));
        assert_eq!(state.position(now.steady_ns), 2375);
        now.steady_ns += 200_000_000;
        assert!(state.consume(
            &packet(45, 4, "native播放state", "2"),
            &[],
            &now,
            false,
            wall
        ));
        assert_eq!(state.position(now.steady_ns + 190_000_000), 2575);
        assert_eq!(state.discontinuity, 2);
        assert!(state.consume(&packet(45, 5, "exitApp", "{}"), &[], &now, false, wall));
        assert_eq!(state.song.id, 0);
        assert!(!state.ready && !state.playing);
    }
}
