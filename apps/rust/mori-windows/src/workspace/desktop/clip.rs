//! Explicit paste is independent of history recording. Never sample the
//! existing clipboard on startup. Only handle fresh, permitted sequences.
mod images;
mod selection;
pub(super) use images::{compatibility_pixels, publish_picture, white_matte, Bitmap, Write};
#[cfg(test)]
mod station;
use super::photos;
use crate::data::wide;
pub(super) use selection::{can_read_region, suppressed, with_copy, SelectionCopy};
#[cfg(test)]
use station::*;
use std::{ptr::null_mut, sync::OnceLock};
#[cfg(not(test))]
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::{Foundation::HWND, System::Memory::*};
const TEXT: u32 = 13;
const DIB: u32 = 8;
struct Open;
impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}
unsafe fn read(format: u32, limit: usize) -> Option<Vec<u8>> {
    let h = GetClipboardData(format);
    if h.is_null() {
        return None;
    }
    let n = GlobalSize(h);
    if n == 0 || n > limit {
        return None;
    }
    let p = GlobalLock(h).cast::<u8>();
    if p.is_null() {
        return None;
    }
    let bytes = std::slice::from_raw_parts(p, n).to_vec();
    GlobalUnlock(h);
    Some(bytes)
}
pub(super) fn paste_image() -> Option<Result<photos::Raw, ()>> {
    image_format(false).map(|v| v.map_err(|_| ()))
}
pub(super) fn pin_image() -> Result<photos::Raw, &'static str> {
    image_format(true).unwrap_or(Err("剪贴板里没有图片"))
}
fn image_format(explicit: bool) -> Option<Result<photos::Raw, &'static str>> {
    const DIB_V5: u32 = 17;
    unsafe {
        let png = RegisterClipboardFormatW(wide("PNG").as_ptr());
        let formats = [png, DIB_V5, DIB];
        let present = |format: u32| format != 0 && IsClipboardFormatAvailable(format) != 0;
        if !explicit && present(TEXT) || !formats.iter().copied().any(present) {
            return None;
        }
        if OpenClipboard(null_mut()) == 0 {
            return Some(Err("剪贴板正被占用，请重试"));
        }
        let _guard = Open;
        // Office and browsers often expose a caption and a picture together.
        // A normal paste keeps the text. Only an explicit desktop pin may
        // pick the image, and must not archive a protected selection.
        if present(TEXT) {
            if !explicit {
                return None;
            }
            if privacy() != Some(false) {
                return Some(Err("受保护的内容无法贴图"));
            }
        }
        for format in formats.into_iter().filter(|&id| present(id)) {
            let Some(data) = read(format, photos::MAX + 1024) else {
                continue;
            };
            if format == png {
                if data.len() >= 33
                    && data.starts_with(b"\x89PNG\r\n\x1a\n")
                    && data[12..16] == *b"IHDR"
                {
                    return Some(Ok(photos::Raw::Png(data)));
                }
            } else if photos::dib_supported(&data) {
                return Some(Ok(photos::Raw::Dib(data)));
            }
        }
        Some(Err("图片格式不支持或尺寸过大"))
    }
}
pub(super) fn shelf_allowed() -> bool {
    unsafe {
        [
            "ExcludeClipboardContentFromMonitorProcessing",
            "Mori.PrivateClipboard",
            "Mori.TransientVerificationCode",
        ]
        .into_iter()
        .all(|v| {
            let code = RegisterClipboardFormatW(wide(v).as_ptr());
            code != 0 && IsClipboardFormatAvailable(code) == 0
        })
    }
}
unsafe fn privacy() -> Option<bool> {
    static TAGS: OnceLock<[u32; 5]> = OnceLock::new();
    let tags = TAGS.get_or_init(|| {
        [
            "ExcludeClipboardContentFromMonitorProcessing",
            "Mori.PrivateClipboard",
            "Mori.TransientVerificationCode",
            "CanIncludeInClipboardHistory",
            "CanUploadToCloudClipboard",
        ]
        .map(|s| RegisterClipboardFormatW(wide(s).as_ptr()))
    });
    if tags.contains(&0)
        || tags[1..3]
            .iter()
            .any(|&id| IsClipboardFormatAvailable(id) != 0)
    {
        return None;
    }
    if tags[3..].iter().any(|&id| {
        IsClipboardFormatAvailable(id) != 0
            && read(id, 64).is_none_or(|v| v.get(..4) != Some(&1u32.to_le_bytes()))
    }) {
        return None;
    }
    Some(IsClipboardFormatAvailable(tags[0]) != 0)
}
fn decode_text(data: &[u8]) -> Option<String> {
    let mut units = Vec::new();
    for pair in data.chunks_exact(2) {
        let ch = u16::from_le_bytes([pair[0], pair[1]]);
        if ch == 0 {
            return if units.is_empty() {
                None
            } else {
                String::from_utf16(&units).ok()
            };
        }
        if units.len() >= 16384 {
            return None;
        }
        units.push(ch)
    }
    None
}
pub(super) fn capture(seq: u32, include_sensitive: bool) -> Option<(String, bool)> {
    unsafe {
        if seq == 0
            || suppressed(seq)
            || GetClipboardSequenceNumber() != seq
            || IsClipboardFormatAvailable(TEXT) == 0
        {
            return None;
        }
        for _ in 0..4 {
            if GetClipboardSequenceNumber() != seq {
                return None;
            }
            if OpenClipboard(null_mut()) != 0 {
                let _guard = Open;
                let secret = privacy()?;
                if GetClipboardSequenceNumber() != seq || secret && !include_sensitive {
                    return None;
                }
                let raw = read(TEXT, 65536)?;
                if GetClipboardSequenceNumber() != seq || privacy()? != secret {
                    return None;
                }
                return Some((decode_text(&raw)?, secret));
            }
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        None
    }
}
pub(super) unsafe fn copy(w: HWND, text: &str) -> bool {
    copy_guarded(w, text, false)
}
#[cfg(not(test))]
pub(super) unsafe fn copy_guarded(w: HWND, text: &str, private: bool) -> bool {
    publish(w, text, private, || true)
}
pub(super) fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}
// A fresh Windows session can have an empty clipboard numbered zero.
// Zero can also mean access failed. Only explicit copies can start from
// that state, and they must verify emptiness again under OpenClipboard.
fn check_copy_sequence(expected: u32) -> Result<(), &'static str> {
    if sequence() != expected {
        return Err("剪贴板已更新，请重新复制。");
    }
    if expected != 0 {
        return Ok(());
    }
    use windows_sys::Win32::Foundation::{GetLastError, SetLastError, ERROR_SUCCESS};
    unsafe {
        SetLastError(ERROR_SUCCESS);
        if CountClipboardFormats() == 0 && GetLastError() == ERROR_SUCCESS {
            Ok(())
        } else {
            Err("无法确认剪贴板状态，请重试。")
        }
    }
}
pub(super) unsafe fn publish_private(w: HWND, text: &str, expected: u32) -> bool {
    // Recheck while the clipboard is open, before erasing its current owner.
    publish(w, text, true, || expected != 0 && sequence() == expected)
}
pub(super) unsafe fn publish(
    w: HWND,
    text: &str,
    private: bool,
    allowed: impl FnOnce() -> bool,
) -> bool {
    use std::ptr::copy_nonoverlapping;
    use windows_sys::Win32::Foundation::GlobalFree;
    if text.is_empty() || text.contains('\0') {
        return false;
    }
    let units = zeroize::Zeroizing::new(wide(text));
    let h = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2);
    if h.is_null() {
        return false;
    }
    let p = GlobalLock(h).cast::<u16>();
    if p.is_null() {
        GlobalFree(h);
        return false;
    }
    copy_nonoverlapping(units.as_ptr(), p, units.len());
    GlobalUnlock(h);
    if OpenClipboard(w) != 0 {
        let _guard = Open;
        let mut ready = allowed() && EmptyClipboard() != 0;
        if private && ready {
            for name in [
                "Mori.PrivateClipboard",
                "ExcludeClipboardContentFromMonitorProcessing",
                "CanIncludeInClipboardHistory",
                "CanUploadToCloudClipboard",
            ] {
                let format = RegisterClipboardFormatW(wide(name).as_ptr());
                let flag = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, 4);
                if format == 0 || flag.is_null() || SetClipboardData(format, flag).is_null() {
                    if !flag.is_null() {
                        GlobalFree(flag);
                    }
                    ready = false;
                    break;
                }
            }
        }
        if ready && !SetClipboardData(TEXT, h).is_null() {
            return true;
        }
    }
    GlobalFree(h);
    false
}
#[cfg(test)]
pub(super) unsafe fn copy_guarded(_: HWND, text: &str, _: bool) -> bool {
    TEST_COPY.with(|v| *v.borrow_mut() = text.into());
    true
}
#[cfg(test)]
thread_local! {pub(super) static TEST_COPY:std::cell::RefCell<String>=std::cell::RefCell::default();}
#[cfg(not(test))]
pub(super) unsafe fn copy_file(hwnd: HWND, path: &std::path::Path) -> bool {
    copy_file_if(hwnd, path, None)
}
#[cfg(test)]
pub(super) unsafe fn copy_file_if(_: HWND, _: &std::path::Path, _: Option<u32>) -> bool {
    false
}
#[cfg(not(test))]
pub(super) unsafe fn copy_file_if(
    hwnd: HWND,
    path: &std::path::Path,
    expected: Option<u32>,
) -> bool {
    copy_paths(hwnd, &[path.to_owned()], expected)
}
pub(super) unsafe fn copy_paths(
    hwnd: HWND,
    paths: &[std::path::PathBuf],
    expected: Option<u32>,
) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::GlobalFree;
    if paths.is_empty()
        || paths.len() > 128
        || paths
            .iter()
            .any(|path| !super::documents::regular(path) && (!path.is_dir() || path.is_symlink()))
    {
        return false;
    }
    let units = paths
        .iter()
        .flat_map(|v| v.as_os_str().encode_wide().chain([0]))
        .chain([0])
        .collect::<Vec<_>>();
    let h = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, 20 + 2 * units.len());
    if h.is_null() {
        return false;
    }
    let p = GlobalLock(h).cast::<u8>();
    if p.is_null() {
        GlobalFree(h);
        return false;
    }
    // DROPFILES followed by a double-NUL terminated file list.
    p.cast::<u32>().write(20);
    p.add(16).cast::<u32>().write(1);
    std::ptr::copy_nonoverlapping(units.as_ptr(), p.add(20).cast(), units.len());
    GlobalUnlock(h);
    if OpenClipboard(hwnd) != 0 {
        let _guard = Open;
        if expected.is_none_or(|seq| check_copy_sequence(seq).is_ok())
            && EmptyClipboard() != 0
            && !SetClipboardData(15, h).is_null()
        {
            return true;
        }
    }
    GlobalFree(h);
    false
}
#[cfg(test)]
pub(super) unsafe fn copy_file(w: HWND, p: &std::path::Path) -> bool {
    copy(w, &p.to_string_lossy())
}
#[cfg(test)]
pub(super) unsafe fn fixture_drop_paths() -> Vec<std::path::PathBuf> {
    // In tests these APIs address only clip::station's thread-local board.
    assert_ne!(OpenClipboard(null_mut()), 0);
    let _guard = Open;
    let bytes = read(15, 1 << 20).expect("CF_HDROP");
    assert_eq!(u32::from_le_bytes(bytes[..4].try_into().unwrap()), 20);
    let units = bytes[20..]
        .chunks_exact(2)
        .map(|v| u16::from_le_bytes([v[0], v[1]]))
        .collect::<Vec<_>>();
    units
        .split(|v| *v == 0)
        .take_while(|part| !part.is_empty())
        .map(|part| std::path::PathBuf::from(String::from_utf16_lossy(part)))
        .collect()
}
#[test]
fn bounded_terminated_text() {
    assert_eq!(decode_text(&[65, 0, 0, 0, 89, 0]).as_deref(), Some("A"));
    assert_eq!(decode_text(&[0, 216, 0, 0]), None);
    assert_eq!(decode_text(&[65, 0]), None);
    assert_eq!(decode_text(&[0, 0]), None);
}
