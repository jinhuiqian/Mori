//! Binary-compatible with the original Pin (WCHAR[32] and two signed ints).
//! Work-area fractions, not virtual-screen coordinates, survive taskbar moves.
use super::*;
const POSITION: &str = "island-lyrics-position.bin";
const ENABLED: &str = "island-lyrics.bin";
// Existing NetEase users opted in to an ID-only lookup. QQ Music sends
// track text, so the two choices must never implicitly enable each other.
const QQ_ENABLED: &str = "island-qq-lyrics.bin";
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub(in super::super) struct Pin {
    name: [u16; 32],
    x: i32,
    y: i32,
}
fn rounded(n: i32, by: i32, over: i32) -> i32 {
    ((n as i64 * by as i64 + over as i64 / 2) / over.max(1) as i64) as i32
}
pub(in super::super) fn enabled(base: &std::path::Path, qq: bool) -> bool {
    store::bounded(&base.join(if qq { QQ_ENABLED } else { ENABLED }), 1).is_ok_and(|v| v == [1])
}
pub(in super::super) fn set_enabled(base: &std::path::Path, qq: bool, on: bool) -> bool {
    store::atomic(&base.join(if qq { QQ_ENABLED } else { ENABLED }), &[u8::from(on)]).is_ok()
}
pub(super) unsafe fn screen(m: HMONITOR) -> Option<MONITORINFOEXW> {
    let mut info: MONITORINFOEXW = zeroed();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    (GetMonitorInfoW(m, &mut info.monitorInfo) != 0).then_some(info)
}
impl Pin {
    pub(in super::super) fn read(base: &std::path::Path) -> Option<Self> {
        let bytes = store::bounded(&base.join(POSITION), 72).ok()?;
        let bytes: [u8; 72] = bytes.try_into().ok()?;
        let mut name = [0; 32];
        for (to, p) in name.iter_mut().zip(bytes[..64].chunks_exact(2)) {
            *to = u16::from_le_bytes([p[0], p[1]])
        }
        let x = i32::from_le_bytes(bytes[64..68].try_into().ok()?);
        let y = i32::from_le_bytes(bytes[68..].try_into().ok()?);
        if name[0] == 0 || name[31] != 0 || !(0..=10000).contains(&x) || !(0..=10000).contains(&y) {
            return None;
        }
        Some(Self { name, x, y })
    }
    pub(in super::super) fn save(self, base: &std::path::Path) -> bool {
        let mut bytes = [0u8; 72];
        for (pair, v) in bytes[..64].chunks_exact_mut(2).zip(self.name) {
            pair.copy_from_slice(&v.to_le_bytes())
        }
        bytes[64..68].copy_from_slice(&self.x.to_le_bytes());
        bytes[68..].copy_from_slice(&self.y.to_le_bytes());
        store::atomic(&base.join(POSITION), &bytes).is_ok()
    }
    fn from_work(name: [u16; 32], r: RECT, p: POINT) -> Option<Self> {
        if p.x < r.left || p.x >= r.right || p.y < r.top || p.y >= r.bottom || name[0] == 0 {
            return None;
        }
        Some(Self {
            name,
            x: rounded(p.x - r.left, 10000, r.right - r.left),
            y: rounded(p.y - r.top, 10000, r.bottom - r.top),
        })
    }
    pub(in super::super) unsafe fn from_point(point: POINT) -> Option<Self> {
        let info = screen(MonitorFromPoint(point, MONITOR_DEFAULTTONULL))?;
        Self::from_work(info.szDevice, info.monitorInfo.rcWork, point)
    }
    pub(super) fn center(self, r: RECT) -> (i32, i32) {
        (
            r.left + rounded(self.x, r.right - r.left, 10000),
            r.top + rounded(self.y, r.bottom - r.top, 10000),
        )
    }
    pub(super) unsafe fn find(self, current: HMONITOR) -> HMONITOR {
        if !current.is_null() && screen(current).is_some_and(|v| self.matches(v.szDevice)) {
            return current;
        }
        unsafe extern "system" fn visit(m: HMONITOR, _: HDC, _: *mut RECT, param: LPARAM) -> i32 {
            let state = &mut *(param as *mut (Pin, HMONITOR));
            if screen(m).is_some_and(|v| state.0.matches(v.szDevice)) {
                state.1 = m;
                0
            } else {
                1
            }
        }
        let mut request = (self, null_mut::<std::ffi::c_void>());
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(visit),
            (&mut request as *mut (Pin, HMONITOR)) as isize,
        );
        request.1
    }
    pub(super) fn matches(self, name: [u16; 32]) -> bool {
        let end = self.name.iter().position(|&v| v == 0).unwrap_or(31);
        self.name[..=end] == name[..=end]
    }
}
#[test]
fn original_lyric_settings_normalize_only_a_valid_user_choice() {
    let dir = std::env::temp_dir().join(format!("mori-placement-{}", draft::id().unwrap()));
    std::fs::create_dir(&dir).unwrap();
    assert!(!enabled(&dir, false));
    std::fs::write(dir.join(ENABLED), [1, 0]).unwrap();
    assert!(!enabled(&dir, false));
    assert!(set_enabled(&dir, false, true) && enabled(&dir, false));
    assert!(!enabled(&dir, true));
    assert!(set_enabled(&dir, true, true) && enabled(&dir, true));
    assert!(set_enabled(&dir, false, false) && enabled(&dir, true));
    let mut name = [0; 32];
    name[0] = b'A' as u16;
    let work = RECT {
        left: -1920,
        top: 12,
        right: 0,
        bottom: 1012,
    };
    let pin = Pin::from_work(name, work, POINT { x: -480, y: 262 }).unwrap();
    assert!(Pin::from_work(name, work, POINT { x: -450, y: 1024 }).is_none());
    assert!(pin.save(&dir));
    assert_eq!(Pin::read(&dir), Some(pin));
    assert_eq!(
        pin.center(RECT {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1400
        }),
        (1920, 350)
    );
    assert!(Pin::default().save(&dir));
    assert_eq!(Pin::read(&dir), None);
    for f in [ENABLED, QQ_ENABLED, POSITION] {
        std::fs::remove_file(dir.join(f)).unwrap();
    }
    std::fs::remove_dir(dir).unwrap();
}
