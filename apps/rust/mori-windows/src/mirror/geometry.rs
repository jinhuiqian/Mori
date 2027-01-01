//! Physical display coordinates include negative origins. Saved positions are
//! in logical pixels relative to the monitor work area. Keep the original
//! 204-byte local file layout for portrait, landscape and pin preference.
use std::{
    ffi::{OsStr, OsString},
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    mem::{offset_of, size_of},
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    slice,
};
use windows_sys::Win32::{
    Foundation::RECT,
    Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH},
    System::SystemInformation::GetTickCount64,
};

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Saved {
    valid: i32,
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    screen_x: i32,
    screen_y: i32,
    monitor: [u16; 32],
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Memory {
    magic: u32,
    version: u32,
    pub(super) pinned: u32,
    reserved: u32,
    pub(super) portrait: Saved,
    pub(super) landscape: Saved,
    checksum: u32,
}
const MAGIC: u32 = 0x314d574c;
const _: () = assert!(
    size_of::<Saved>() == 92 && size_of::<Memory>() == 204 && offset_of!(Memory, checksum) == 200
);

impl Saved {
    fn valid(&self) -> bool {
        self.valid == 0
            || self.valid == 1
                && (-65536..=65536).contains(&self.left)
                && (-65536..=65536).contains(&self.top)
                && (80..=32768).contains(&self.width)
                && (80..=32768).contains(&self.height)
                && (-1_000_000..=1_000_000).contains(&self.screen_x)
                && (-1_000_000..=1_000_000).contains(&self.screen_y)
                && self.monitor[31] == 0
    }
}
impl Memory {
    fn bytes(&self) -> &[u8] {
        // All fields are initialized integers. The ABI assertions above
        // exclude internal or trailing padding.
        unsafe { slice::from_raw_parts((self as *const Self).cast(), size_of::<Self>()) }
    }
    fn checksum(&self) -> u32 {
        self.bytes()[..200].iter().fold(2166136261, |acc, &v| {
            (acc ^ u32::from(v)).wrapping_mul(16777619)
        })
    }
    fn valid(&self) -> bool {
        self.magic == MAGIC
            && self.version == 1
            && self.pinned <= 1
            && self.reserved == 0
            && self.portrait.valid()
            && self.landscape.valid()
            && self.checksum == self.checksum()
    }
}

fn scale_ratio(scale: f64, ratio: f64) -> (f64, f64) {
    let scale = if (0.5..=8.).contains(&scale) {
        scale
    } else {
        1.
    };
    let ratio = if ratio > 0. && ratio <= 100. {
        ratio
    } else {
        9. / 20.
    };
    (scale, ratio)
}
fn round(n: f64) -> i32 {
    n.round() as i32
}
fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x.saturating_add(w),
        bottom: y.saturating_add(h),
    }
}
fn frame(
    work: RECT,
    scale: f64,
    ratio: f64,
    saved: Option<&Saved>,
    previous: Option<RECT>,
) -> RECT {
    let (scale, ratio) = scale_ratio(scale, ratio);
    let w = work.right.saturating_sub(work.left).max(0);
    let h = work.bottom.saturating_sub(work.top).max(0);
    let saved = saved.filter(|s| s.valid == 1 && s.valid());
    let viewport = if let Some(s) = saved {
        let max_h = (h as f64 - 12. * scale)
            .min((w as f64 - 74. * scale) / ratio)
            .max(1.);
        ((s.height as f64 - 12.) * scale).clamp(1., max_h)
    } else {
        let max_w = (w as f64 * 0.9).max(1.);
        let max_h = (h as f64 * 0.9).max(1.);
        (max_h - 12. * scale)
            .min((max_w - 74. * scale) / ratio)
            .max(1.)
    };
    let width = round(viewport * ratio + 74. * scale).min(w);
    let height = round(viewport + 12. * scale).min(h);
    let (x, y) = if let Some(s) = saved {
        (
            round(work.left as f64 + s.left as f64 * scale),
            round(work.top as f64 + s.top as f64 * scale),
        )
    } else if let Some(p) = previous {
        (p.left, p.top)
    } else {
        (
            work.right
                .saturating_sub(round(16. * scale))
                .saturating_sub(width),
            work.top.saturating_add((h - height) / 2),
        )
    };
    rect(
        x.clamp(work.left, work.right.saturating_sub(width).max(work.left)),
        y.clamp(work.top, work.bottom.saturating_sub(height).max(work.top)),
        width,
        height,
    )
}

#[no_mangle]
pub extern "C" fn mori_mirror_fit(
    work: RECT,
    scale: f64,
    ratio: f64,
    first: i32,
    previous: RECT,
) -> RECT {
    frame(work, scale, ratio, None, (first == 0).then_some(previous))
}
#[no_mangle]
pub extern "C" fn mori_mirror_restore(work: RECT, scale: f64, ratio: f64, saved: &Saved) -> RECT {
    frame(work, scale, ratio, Some(saved), None)
}
#[no_mangle]
pub unsafe extern "C" fn mori_mirror_capture_bounds(
    f: RECT,
    w: RECT,
    scale: f64,
    monitor: *const u16,
) -> Saved {
    if !(0.5..=8.).contains(&scale) || f.right <= f.left || f.bottom <= f.top {
        return Saved::default();
    }
    let mut s = Saved {
        valid: 1,
        left: round((f.left as f64 - w.left as f64) / scale),
        top: round((f.top as f64 - w.top as f64) / scale),
        width: round((f.right as f64 - f.left as f64) / scale),
        height: round((f.bottom as f64 - f.top as f64) / scale),
        screen_x: f.left,
        screen_y: f.top,
        ..Default::default()
    };
    if !monitor.is_null() {
        for i in 0..31 {
            let code = unsafe { *monitor.add(i) };
            if code == 0 {
                break;
            }
            s.monitor[i] = code;
        }
    }
    if s.valid() {
        s
    } else {
        Saved::default()
    }
}

#[no_mangle]
pub extern "C" fn mori_mirror_bounds_valid(b: &Saved) -> i32 {
    b.valid() as i32
}
#[no_mangle]
pub extern "C" fn mori_mirror_memory_valid(m: &Memory) -> i32 {
    m.valid() as i32
}
#[no_mangle]
pub extern "C" fn mori_mirror_checksum(m: &Memory) -> u32 {
    m.checksum()
}

unsafe fn storage(path: *const u16, len: usize) -> Option<PathBuf> {
    if path.is_null() || !(1..=32767).contains(&len) {
        return None;
    }
    let units = unsafe { slice::from_raw_parts(path, len) };
    if units.contains(&0) {
        return None;
    }
    let path = PathBuf::from(OsString::from_wide(units));
    (path.is_absolute() && path.file_name() == Some(OsStr::new("mirror-window.bin")))
        .then_some(path)
}
fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain([0]).collect()
}
pub(super) fn load(path: &Path) -> Option<Memory> {
    let mut file = File::open(path).ok()?;
    if file.metadata().ok()?.len() != size_of::<Memory>() as u64 {
        return None;
    }
    let mut bytes = [0u8; size_of::<Memory>()];
    file.read_exact(&mut bytes).ok()?;
    let m = unsafe { std::ptr::read_unaligned(bytes.as_ptr().cast::<Memory>()) };
    m.valid().then_some(m)
}
pub(super) fn save(path: &Path, mut m: Memory) -> io::Result<bool> {
    m.magic = MAGIC;
    m.version = 1;
    m.reserved = 0;
    m.checksum = m.checksum();
    if !m.valid() {
        return Ok(false);
    }
    let Some(dir) = path.parent() else {
        return Ok(false);
    };
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(
        "mirror-window.bin.tmp.{}.{}",
        std::process::id(),
        unsafe { GetTickCount64() }
    ));
    let mut file = OpenOptions::new().create_new(true).write(true).open(&tmp)?;
    let ok = file
        .write_all(m.bytes())
        .and_then(|_| file.sync_all())
        .is_ok();
    drop(file);
    if ok
        && unsafe {
            MoveFileExW(
                wide(&tmp).as_ptr(),
                wide(path).as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        } != 0
    {
        return Ok(true);
    }
    let _ = fs::remove_file(tmp);
    Ok(false)
}

#[no_mangle]
pub unsafe extern "C" fn mori_mirror_load(path: *const u16, len: usize, m: &mut Memory) -> i32 {
    let Some(memory) = unsafe { storage(path, len) }.and_then(|f| load(&f)) else {
        return 0;
    };
    *m = memory;
    1
}
#[no_mangle]
pub unsafe extern "C" fn mori_mirror_save(path: *const u16, len: usize, m: &Memory) -> i32 {
    unsafe { storage(path, len) }.is_some_and(|path| save(&path, *m).unwrap_or(false)) as i32
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Chrome {
    pub(super) body: RECT,
    pub(super) tools: RECT,
    pub(super) scale: f64,
}

#[no_mangle]
pub extern "C" fn mori_phone_chrome(
    width: i32,
    height: i32,
    scale: f64,
    ratio: f64,
    tools: i32,
) -> Chrome {
    let (scale, ratio) = scale_ratio(scale, ratio);
    let screen = (height as f64 - 12. * scale)
        .min((width as f64 - 74. * scale) / ratio)
        .max(1.);
    let w = round(screen * ratio + 12. * scale);
    let h = round(screen + 12. * scale);
    let x = round((width as f64 - w as f64 - 62. * scale) / 2.);
    let y = round((height as f64 - h as f64) / 2.);
    let tool_x = round(x as f64 + w as f64 + 10. * scale);
    let tool_h = h.min(round(tools.clamp(44, 580) as f64 * scale));
    Chrome {
        body: rect(x, y, w, h),
        tools: RECT {
            left: tool_x,
            top: y,
            right: round(tool_x as f64 + 52. * scale),
            bottom: y.saturating_add(tool_h),
        },
        scale,
    }
}

#[no_mangle]
pub extern "C" fn mori_phone_hint(
    width: i32,
    height: i32,
    work: RECT,
    body: RECT,
    tools: RECT,
    anchor: i32,
    gap: i32,
) -> RECT {
    let w = width.min(work.right - work.left);
    let h = height.min(work.bottom - work.top);
    let x = (tools.left + (tools.right - tools.left - w) / 2)
        .clamp(work.left, (work.right - w).max(work.left));
    let y = (anchor - h / 2).clamp(work.top, (work.bottom - h).max(work.top));
    if tools.right + gap + w <= work.right {
        return rect(tools.right + gap, y, w, h);
    }
    if body.top - gap - h >= work.top {
        return rect(x, body.top - gap - h, w, h);
    }
    if body.bottom + gap + h <= work.bottom {
        return rect(x, body.bottom + gap, w, h);
    }
    if body.left - gap - w >= work.left {
        return rect(body.left - gap - w, y, w, h);
    }
    // A full-screen preview cannot spare an exterior margin. Wrap inside
    // the toolbar and keep the captured phone content free of labels.
    let w = w.min(tools.right - tools.left);
    let h = h.min(tools.bottom - tools.top);
    let y = (anchor + gap).clamp(tools.top, (tools.bottom - h).max(tools.top));
    rect(tools.left, y, w, h)
}
