//! Prepare every format before opening the clipboard. A recipient that
//! understands PNG receives the original. Win32 editors can use CF_DIB.
use super::*;
use crate::todo::picture::{decode_bounded, Pixels};
use std::cell::Cell;

type Shared = windows_sys::Win32::Foundation::HGLOBAL;
pub(super) struct Block(pub(super) u32, pub(super) Shared);
impl Drop for Block {
    fn drop(&mut self) {
        if !self.1.is_null() {
            unsafe {
                windows_sys::Win32::Foundation::GlobalFree(self.1);
            }
        }
    }
}

thread_local! {static LATEST:Cell<u64>=const{Cell::new(0)};}
/// A copy which has to wait for disk or decoding. A later user gesture
/// wins even if two reads were started at the same clipboard sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) struct Write {
    pub sequence: u32,
    gesture: u64,
}
impl Write {
    pub fn begin() -> Self {
        Self::at(sequence())
    }
    pub fn at(sequence: u32) -> Self {
        let gesture = LATEST.get().wrapping_add(1);
        LATEST.set(gesture);
        Self { sequence, gesture }
    }
    pub fn latest(self) -> bool {
        LATEST.get() == self.gesture
    }
    pub fn current(self) -> bool {
        self.check().is_ok()
    }
    fn check(self) -> Result<(), &'static str> {
        if !self.latest() {
            return Err("已切换到新的复制操作。");
        }
        check_copy_sequence(self.sequence)
    }
}

impl Block {
    unsafe fn from_parts(format: u32, head: &[u8], pixels: &[u8]) -> Option<Self> {
        if format == 0 || pixels.is_empty() {
            return None;
        }
        let b = Self(
            format,
            GlobalAlloc(
                GMEM_MOVEABLE | GMEM_ZEROINIT,
                head.len().checked_add(pixels.len())?,
            ),
        );
        if b.1.is_null() {
            return None;
        }
        let dst = GlobalLock(b.1).cast::<u8>();
        if dst.is_null() {
            return None;
        }
        std::ptr::copy_nonoverlapping(head.as_ptr(), dst, head.len());
        std::ptr::copy_nonoverlapping(pixels.as_ptr(), dst.add(head.len()), pixels.len());
        GlobalUnlock(b.1);
        Some(b)
    }
    unsafe fn put(&mut self) -> bool {
        if SetClipboardData(self.0, self.1).is_null() {
            return false;
        }
        self.1 = null_mut();
        true
    }
}

// Limit the optional second representation to the existing picture budget.
// Larger sources still copy at their full resolution as PNG.
const COMPAT_PIXELS: u32 = 12_000_000;
pub(in super::super) fn compatibility_pixels(data: &[u8]) -> Option<Pixels> {
    decode_bounded(data, 32768, COMPAT_PIXELS).map(white_matte)
}
pub(in super::super) fn white_matte(mut raw: Pixels) -> Pixels {
    // Both decoders return premultiplied BGRA. Flatten over white only
    // for legacy clients which ignore alpha in a BI_RGB bitmap.
    for p in raw.2.chunks_exact_mut(4) {
        if p[3] != 255 {
            let base = 255 - p[3];
            for c in &mut p[..3] {
                *c = c.saturating_add(base)
            }
            p[3] = 255;
        }
    }
    raw
}

pub(in super::super) struct Bitmap(Block);
impl Bitmap {
    pub fn from_pixels(p: &Pixels) -> Option<Self> {
        Self::new(p.0, p.1, &p.2)
    }
    pub fn new(w: u32, h: u32, bgra: &[u8]) -> Option<Self> {
        if w == 0
            || h == 0
            || w > 32768
            || h > 32768
            || w.checked_mul(h)? > 64_000_000
            || bgra.len() != w as usize * h as usize * 4
        {
            return None;
        }
        let mut header = [0u8; 40];
        header[..4].copy_from_slice(&40u32.to_le_bytes());
        header[4..8].copy_from_slice(&w.to_le_bytes());
        header[8..12].copy_from_slice(&(-(h as i32)).to_le_bytes());
        header[12..16].copy_from_slice(&0x200001u32.to_le_bytes());
        unsafe { Block::from_parts(DIB, &header, bgra).map(Self) }
    }
    pub fn straight(w: u32, h: u32, bgra: &[u8]) -> Option<Self> {
        let dib = Self::new(w, h, bgra)?;
        unsafe {
            let h = dib.0 .1;
            let start = GlobalLock(h).cast::<u8>();
            if start.is_null() {
                return None;
            }
            for px in std::slice::from_raw_parts_mut(start.add(40), bgra.len()).chunks_exact_mut(4)
            {
                if px[3] != 255 {
                    let a = u32::from(px[3]);
                    for c in &mut px[..3] {
                        *c = (255 - a + (u32::from(*c) * a + 127) / 255) as u8;
                    }
                    px[3] = 255;
                }
            }
            GlobalUnlock(h);
        }
        Some(dib)
    }
    pub fn compatible(w: u32, h: u32) -> bool {
        w.checked_mul(h).is_some_and(|p| p <= COMPAT_PIXELS)
    }
}

pub(in super::super) unsafe fn publish_picture(
    owner: HWND,
    png: Option<&[u8]>,
    bitmap: Option<Bitmap>,
    guard: Option<Write>,
) -> Result<(), &'static str> {
    if let Some(write) = guard {
        write.check()?;
    }
    let mut original = png.and_then(|data| {
        Block::from_parts(RegisterClipboardFormatW(wide("PNG").as_ptr()), &[], data)
    });
    if original.is_none() && bitmap.is_none() {
        return Err("无法生成图片，请重试。");
    }
    if OpenClipboard(owner) == 0 {
        return Err("暂时无法打开剪贴板，请重试。");
    }
    let _guard = Open;
    if let Some(write) = guard {
        write.check()?;
    }
    if EmptyClipboard() == 0 {
        return Err("无法写入剪贴板，请重试。");
    }
    let png_ok = original.as_mut().is_some_and(|b| b.put());
    let dib_ok = bitmap.is_some_and(|mut d| d.0.put());
    if png_ok || dib_ok {
        Ok(())
    } else {
        Err("无法写入剪贴板，请重试。")
    }
}
