//! Windows clock and ID adapters for the shared first-line parser.
pub use mori_workspace::draft::{minute, Day, Draft, Parser};
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    Storage::FileSystem::FileTimeToLocalFileTime,
    System::{Com::CoCreateGuid, Time::FileTimeToSystemTime},
};

pub fn local_time(millis: u64) -> Option<SYSTEMTIME> {
    if millis == 0 || millis > 8_640_000_000_000_000 {
        return None;
    }
    let value = millis.checked_add(11_644_473_600_000)?.checked_mul(10000)?;
    let utc = FILETIME {
        dwLowDateTime: value as u32,
        dwHighDateTime: (value >> 32) as u32,
    };
    unsafe {
        let mut local = std::mem::zeroed();
        let mut clock = std::mem::zeroed();
        (FileTimeToLocalFileTime(&utc, &mut local) != 0
            && FileTimeToSystemTime(&local, &mut clock) != 0)
            .then_some(clock)
    }
}
pub fn clock(day: &str) -> Option<(Day, i32)> {
    let t = local_time(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_millis() as u64,
    )?;
    let base =
        Day::parse(day).or_else(|| Day::new(t.wYear as i32, t.wMonth as i32, t.wDay as i32))?;
    Some((base, i32::from(t.wHour) * 60 + i32::from(t.wMinute)))
}
pub fn id() -> Option<String> {
    unsafe {
        let mut g: windows_sys::core::GUID = std::mem::zeroed();
        if CoCreateGuid(&mut g) < 0 {
            return None;
        }
        Some(format!(
            "{:08x}{:04x}{:04x}{:016x}",
            g.data1,
            g.data2,
            g.data3,
            u64::from_be_bytes(g.data4)
        ))
    }
}
