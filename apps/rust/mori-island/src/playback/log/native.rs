//! Adapt the existing local player timeline to the native desktop host.
//! Only the media worker reads it. No disk IO or title matching per frame.
use super::{Clocks, Log, Text};
use crate::{desktop::Track, playback::identity};
use std::{mem::zeroed, os::windows::ffi::OsStrExt, path::PathBuf};
use windows_sys::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    System::{
        SystemInformation::{GetLocalTime, GetSystemTimeAsFileTime, GetTickCount64},
        Time::{SystemTimeToFileTime, TzSpecificLocalTimeToSystemTime},
    },
};

fn ticks(t: FILETIME) -> i64 {
    ((t.dwHighDateTime as i64) << 32) | t.dwLowDateTime as i64
}
extern "C" fn sample(c: &mut Clocks) {
    unsafe {
        let mut utc = zeroed();
        GetSystemTimeAsFileTime(&mut utc);
        c.uptime = GetTickCount64();
        c.steady_ns = c.uptime as i64 * 1_000_000;
        c.wall_ns = (ticks(utc) - 116_444_736_000_000_000) * 100;
    }
}
fn event_time(s: &[u8], today: SYSTEMTIME) -> Option<SYSTEMTIME> {
    if s.len() != 11 || s[4] != b'/' {
        return None;
    }
    let pair = |i: usize| {
        let (a, b) = (s[i], s[i + 1]);
        (a.is_ascii_digit() && b.is_ascii_digit()).then(|| u16::from((a - b'0') * 10 + b - b'0'))
    };
    let month = pair(0)?;
    Some(SYSTEMTIME {
        wYear: today.wYear - u16::from(today.wMonth == 1 && month == 12),
        wMonth: month,
        wDay: pair(2)?,
        wHour: pair(5)?,
        wMinute: pair(7)?,
        wSecond: pair(9)?,
        wMilliseconds: 0,
        wDayOfWeek: 0,
    })
}
extern "C" fn age(ptr: *const u8, n: usize, wall_ns: i64) -> i64 {
    // Private callback invoked synchronously with a borrowed event field.
    unsafe {
        let mut today = zeroed();
        GetLocalTime(&mut today);
        let Some(stamp) = event_time(std::slice::from_raw_parts(ptr, n), today) else {
            return i64::MIN;
        };
        let mut utc = zeroed();
        let mut file = zeroed();
        if TzSpecificLocalTimeToSystemTime(std::ptr::null(), &stamp, &mut utc) == 0
            || SystemTimeToFileTime(&utc, &mut file) == 0
        {
            return i64::MIN;
        }
        wall_ns / 1_000_000 - (ticks(file) / 10_000 - 11_644_473_600_000)
    }
}

#[derive(Default)]
pub struct NetEaseClock {
    log: Log,
    path: Vec<u16>,
}
impl NetEaseClock {
    /// The caller has verified the player executable and HWND owner.
    pub fn refresh(&mut self, pid: u32, track: &mut Track) -> bool {
        if self.log.pid != pid {
            self.log = Log {
                pid,
                ..Default::default()
            };
        }
        if pid == 0 {
            return false;
        }
        if self.path.is_empty() {
            let Some(base) = std::env::var_os("LOCALAPPDATA") else {
                return false;
            };
            self.path = PathBuf::from(base)
                .join(r"NetEase\CloudMusic\cloudmusic.elog")
                .as_os_str()
                .encode_wide()
                .collect();
        }
        self.log.read(&self.path, sample, age);
        self.apply(track, unsafe { GetTickCount64() } as i64 * 1_000_000)
    }
    /// Some versions retain a paused Windows session for the previous song.
    /// Use a separate presentation ID so its controls cannot target that session.
    pub fn playing_without_session(&self) -> Option<Track> {
        let mut track = Track::default();
        self.apply(&mut track, unsafe { GetTickCount64() } as i64 * 1_000_000)
            .then_some(track)
    }
    fn apply(&self, track: &mut Track, now: i64) -> bool {
        let log = &self.log;
        let song = &log.song;
        if !log.ready || song.id == 0 || song.duration <= 0 || song.title.is_empty() {
            return false;
        }
        let position = log.position(now);
        let standalone = track.id == 0;
        if standalone {
            // Do not resurrect a stale last track when another app is active.
            if !log.playing || position >= song.duration {
                return false;
            }
            track.id = song.id | (1 << 61);
            track.title = String::from_utf16_lossy(&song.title);
            track.artist = String::from_utf16_lossy(&song.artist);
        } else {
            let title = identity::clean(&track.title.encode_utf16().collect::<Vec<_>>());
            let artist = identity::clean(&track.artist.encode_utf16().collect::<Vec<_>>());
            let media = identity::Track {
                title: Text::borrow(&title),
                artist: Text::borrow(&artist),
                duration: track.length,
            };
            let local = identity::Track {
                title: Text::borrow(&song.title),
                artist: Text::borrow(&song.artist),
                duration: song.duration,
            };
            if !unsafe { identity::mori_island_same_recording(&media, &local, song.id) } {
                return false;
            }
        }
        track.netease_id = Some(song.id);
        // Keep a valid system clock for variable-rate playback and when a
        // pause/resume notification got ahead of the last player event.
        if track.length > 0
            && ((track.rate - 1.).abs() > 0.001
                || track.playing != log.playing
                || position >= song.duration)
        {
            return true;
        }
        if track.length == 0 {
            track.playing = log.playing && position < song.duration;
            track.seek = false;
        }
        track.elapsed = position;
        track.length = song.duration;
        track.rate = 1.;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_player_recovers_missing_timeline_without_crossing_recordings() {
        let mut clock = NetEaseClock::default();
        let log = &mut clock.log;
        log.song.id = 42;
        log.song.title = "Sample".encode_utf16().collect();
        log.song.artist = "Test".encode_utf16().collect();
        log.song.duration = 120000;
        log.ready = true;
        log.playing = true;
        log.position = 1200;
        log.observed = 1_000_000_000;
        let mut track = Track {
            id: 1,
            title: "Sample".into(),
            artist: "Test".into(),
            ..Track::default()
        };
        assert!(clock.apply(&mut track, 2_000_000_000));
        assert_eq!(
            (track.netease_id, track.length, track.elapsed),
            (Some(42), 120000, 2200)
        );
        assert!(track.playing && !track.seek);
        track.rate = 1.5;
        assert!(clock.apply(&mut track, 3_000_000_000));
        assert_eq!((track.rate, track.elapsed), (1.5, 2200));
        let mut next = Track {
            id: 2,
            title: "Sample (Live)".into(),
            ..Track::default()
        };
        assert!(!clock.apply(&mut next, 4_000_000_000));
        assert_eq!(next.netease_id, None);
        let mut standalone = Track::default();
        assert!(clock.apply(&mut standalone, 4_000_000_000));
        assert_eq!(standalone.elapsed, 4200);
        clock.log.playing = false;
        track.length = 0;
        assert!(clock.apply(&mut track, 5_000_000_000));
        assert_eq!((track.playing, track.elapsed), (false, 1200));
        assert!(!clock.apply(&mut Track::default(), 5_000_000_000));
    }
    #[test]
    #[ignore = "read-only local playback clock diagnostic; outputs state flags only"]
    fn player_timeline_status() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId};
        let mut pid = 0;
        unsafe {
            let player = FindWindowW(
                windows_sys::core::w!("OrpheusBrowserHost"),
                std::ptr::null(),
            );
            if !player.is_null() {
                GetWindowThreadProcessId(player, &mut pid);
            }
        }
        let mut clock = NetEaseClock::default();
        clock.refresh(pid, &mut Track::default());
        let log = &clock.log;
        println!("player={} opened={} event={} ready={} playing={} id={} title={} duration={} position={}",
            pid != 0,log.offset != 0,log.event != 0,log.ready,log.playing,log.song.id != 0,
            !log.song.title.is_empty(),log.song.duration > 0,log.position > 0);
    }
    #[test]
    fn clock_stamp_across_new_year() {
        let today = SYSTEMTIME {
            wYear: 2026,
            wMonth: 1,
            ..unsafe { zeroed() }
        };
        let time = event_time(b"1231/235958", today).unwrap();
        assert_eq!((time.wYear, time.wMonth, time.wSecond), (2025, 12, 58));
        assert!(event_time(b"0101/12a011", today).is_none());
    }
}
