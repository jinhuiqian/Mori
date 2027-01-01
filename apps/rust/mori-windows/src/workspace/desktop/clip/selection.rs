//! An explicit selection-tool click may briefly need Copy. Preallocate all
//! original HGLOBALs first. Never restore over a different clipboard writer.
#[cfg(test)]
use super::station::*;
use super::{privacy, read, Open, TEXT};
use std::{
    ptr::null_mut,
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
    time::{Duration, Instant},
};
#[cfg(not(test))]
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::{
    Foundation::*, System::Memory::*, UI::WindowsAndMessaging::GetWindowThreadProcessId,
};
const LIMIT: usize = 96 << 20;
const BUSY: &str = "剪贴板正忙，请重新划选。";
const PROTECTED: &str = "此处无法安全取词，请使用截图翻译。";
const STALE: &str = "选区或剪贴板已变化，请重新划选。";
const EMPTY: &str = "没有读到选区，请重新划选。";
// Busy/empty are recoverable. Protected data, owner changes and failed
// restoration must never be interpreted as permission to read pixels.
pub(in super::super) fn can_read_region(error: &str) -> bool {
    matches!(error, EMPTY | BUSY)
}
static ACTIVE: AtomicBool = AtomicBool::new(false);
static RESTORED: AtomicU32 = AtomicU32::new(0);
pub(in super::super) fn suppressed(seq: u32) -> bool {
    ACTIVE.load(Ordering::Acquire) || seq != 0 && RESTORED.load(Ordering::Acquire) == seq
}
struct Quiet;
impl Drop for Quiet {
    fn drop(&mut self) {
        ACTIVE.store(false, Ordering::Release)
    }
}
pub(in super::super) enum SelectionCopy {
    Text(String),
    Confirm(u32),
}
type Result<T> = std::result::Result<T, &'static str>;
use super::images::Block;
fn byte_format(id: u32, name: &str) -> bool {
    matches!(id, 1 | 7 | 8 | 13 | 15 | 16 | 17)
        || (0xc000..=0xffff).contains(&id)
            && matches!(
                name,
                "HTML Format"
                    | "Rich Text Format"
                    | "PNG"
                    | "text/html"
                    | "text/plain"
                    | "Chromium internal source RFH token"
                    | "Chromium internal source URL"
                    | "UniformResourceLocator"
                    | "UniformResourceLocatorW"
                    | "text/uri-list"
                    | "FileName"
                    | "FileNameW"
                    | "Preferred DropEffect"
                    | "Shell IDList Array"
                    | "FileGroupDescriptorW"
                    | "image/png"
                    | "image/jpeg"
                    | "JFIF"
                    | "Rich Text Format Without Objects"
                    | "text/rtf"
                    | "Csv"
                    | "text/csv"
                    | "text/plain;charset=utf-8"
                    | "text/plain;charset=UTF-8"
                    | "CanIncludeInClipboardHistory"
                    | "CanUploadToCloudClipboard"
            )
}
unsafe fn open(owner: HWND) -> Result<Open> {
    for _ in 0..8 {
        if OpenClipboard(owner) != 0 {
            return Ok(Open);
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    Err(BUSY)
}
unsafe fn backup() -> Result<Option<Vec<Block>>> {
    let mut items = vec![];
    let mut remaining = LIMIT;
    let mut format = 0;
    let (mut bitmap, mut dib) = (false, false);
    loop {
        SetLastError(ERROR_SUCCESS);
        format = EnumClipboardFormats(format);
        if format == 0 {
            if GetLastError() != ERROR_SUCCESS {
                return Err(BUSY);
            }
            return Ok((!bitmap || dib).then_some(items));
        }
        if format == 2 {
            bitmap = true;
            continue;
        }
        dib |= matches!(format, 8 | 17);
        let mut units = [0; 256];
        let n = if format >= 0xc000 {
            GetClipboardFormatNameW(format, units.as_mut_ptr(), 256).max(0) as usize
        } else {
            0
        };
        if !byte_format(format, &String::from_utf16_lossy(&units[..n])) || items.len() >= 128 {
            return Ok(None);
        }
        let src = GetClipboardData(format);
        if src.is_null() {
            return Err(BUSY);
        }
        let bytes = GlobalSize(src);
        if bytes == 0 || bytes > remaining {
            return Ok(None);
        }
        let block = Block(format, GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes));
        if block.1.is_null() {
            return Err(BUSY);
        }
        let from = GlobalLock(src);
        if from.is_null() {
            return Err(BUSY);
        }
        let to = GlobalLock(block.1);
        if !to.is_null() {
            std::ptr::copy_nonoverlapping(from.cast::<u8>(), to.cast::<u8>(), bytes);
            GlobalUnlock(block.1);
        }
        GlobalUnlock(src);
        if to.is_null() {
            return Err(BUSY);
        }
        items.push(block);
        remaining -= bytes;
    }
}
fn owned(before: u32, copied: u32, now: u32, pid: u32, writer: u32) -> bool {
    before != 0 && copied != 0 && before != copied && copied == now && pid != 0 && writer == pid
}
unsafe fn publish(mut blocks: Vec<Block>) -> bool {
    if EmptyClipboard() == 0 {
        return false;
    }
    let mut ok = true;
    for b in &mut blocks {
        if !SetClipboardData(b.0, b.1).is_null() {
            b.1 = null_mut()
        } else {
            ok = false
        }
    }
    ok
}
fn selected(data: &[u8]) -> Option<String> {
    let mut units = Vec::new();
    for b in data.chunks_exact(2) {
        let word = u16::from_le_bytes([b[0], b[1]]);
        if word == 0 {
            return String::from_utf16(&units)
                .ok()
                .filter(|v| !v.trim().is_empty());
        }
        if units.len() == 65536 {
            return None;
        }
        units.push(word)
    }
    None
}
pub(in super::super) unsafe fn with_copy(
    owner: HWND,
    pid: u32,
    confirm: Option<u32>,
    current: impl Fn() -> bool,
    send: impl FnOnce() -> bool,
) -> Result<SelectionCopy> {
    if owner.is_null() || !current() {
        return Err(STALE);
    }
    let (before, blocks) = {
        let _guard = open(null_mut())?;
        let seq = GetClipboardSequenceNumber();
        if seq == 0 || privacy() != Some(false) {
            return Err(PROTECTED);
        }
        let saved = if let Some(expected) = confirm {
            if expected != seq {
                return Err(STALE);
            }
            None
        } else if let Some(items) = backup()? {
            Some(items)
        } else {
            return Ok(SelectionCopy::Confirm(seq));
        };
        if seq != GetClipboardSequenceNumber() || privacy() != Some(false) {
            return Err(STALE);
        }
        (seq, saved)
    };
    if ACTIVE.swap(true, Ordering::AcqRel) {
        return Err(BUSY);
    }
    let _quiet = Quiet;
    if !current() || before != GetClipboardSequenceNumber() || !send() {
        return Err(STALE);
    }
    let until = Instant::now() + Duration::from_millis(360);
    while GetClipboardSequenceNumber() == before {
        if Instant::now() >= until {
            return Err(EMPTY);
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    let _guard = open(owner)?;
    let copied = GetClipboardSequenceNumber();
    let mut writer = 0;
    GetWindowThreadProcessId(GetClipboardOwner(), &mut writer);
    if !owned(before, copied, GetClipboardSequenceNumber(), pid, writer) {
        return Err(STALE);
    }
    let private = privacy() != Some(false);
    let text = if !private && current() && IsClipboardFormatAvailable(TEXT) != 0 {
        read(TEXT, (65536 + 64) * 2).and_then(|buf| selected(&buf))
    } else {
        None
    };
    if !owned(before, copied, GetClipboardSequenceNumber(), pid, writer) {
        return Err(STALE);
    }
    // Once a confirmed owner copied, cancellation discards the result but
    // still restores the original, while the same clipboard lock is held.
    let restoring = blocks.is_some();
    let restored = blocks.is_none_or(|items| publish(items));
    RESTORED.store(GetClipboardSequenceNumber(), Ordering::Release);
    drop(_guard);
    // Some owners publish the final sequence only after CloseClipboard.
    // Do not suppress a later, unrelated clipboard owner.
    if restoring && GetClipboardOwner() == owner {
        let after = GetClipboardSequenceNumber();
        if GetClipboardOwner() == owner {
            RESTORED.store(after, Ordering::Release);
        }
    }
    if !restored {
        return Err("剪贴板未能完整恢复，请检查原内容。");
    }
    if !current() {
        return Err(STALE);
    }
    if private {
        return Err(PROTECTED);
    }
    text.map(SelectionCopy::Text).ok_or(EMPTY)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn temporary_copy_checks_formats_generation_and_ownership() {
        assert!(can_read_region(EMPTY) && can_read_region(BUSY));
        assert!(!can_read_region(PROTECTED) && !can_read_region(STALE));
        for id in [1, 7, 8, 13, 15, 16, 17] {
            assert!(byte_format(id, ""))
        }
        for id in [2, 3, 5, 9, 14, 0x82, 0x200, 0x300] {
            assert!(!byte_format(id, "PNG"))
        }
        assert!(byte_format(0xc130, "HTML Format"));
        assert!(!byte_format(0xc130, "Unknown"));
        assert!(owned(10, 11, 11, 42, 42));
        for (old, seen, now, writer) in [
            (0, 11, 11, 42),
            (10, 10, 10, 42),
            (10, 11, 12, 42),
            (10, 11, 11, 0),
            (10, 11, 11, 43),
        ] {
            assert!(!owned(old, seen, now, 42, writer))
        }
        assert_eq!(selected(&[0x2d, 0x4e, 0, 0]).as_deref(), Some("中"));
        assert!(selected(&[0, 0xd8, 0, 0]).is_none());
        assert!(selected(&[65, 0]).is_none());
    }
}
