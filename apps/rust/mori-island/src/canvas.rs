//! Owned top-down BGRA surfaces for the taskbar strip and its floating panels.
//! The HWND, its position and activation policy stay in the Win32 host.
use crate::{panel::Frame, panel_draw::copy_layer};
use std::{
    ffi::c_void,
    mem::{size_of, take},
    ptr::null_mut,
};
use windows_sys::Win32::Graphics::Gdi::*;

#[derive(Default)]
#[repr(C)]
pub struct Canvas {
    pub(crate) dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    pub(crate) pixels: *mut u8,
    width: i32,
    height: i32,
}
const _: () = assert!(size_of::<Canvas>() == 40 && std::mem::offset_of!(Canvas, width) == 32);

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            if !self.dc.is_null() && !self.previous.is_null() {
                SelectObject(self.dc, self.previous);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
        }
    }
}
impl Canvas {
    pub(crate) fn prepare(&mut self, w: i32, h: i32, clear: bool) -> bool {
        if w <= 0 || h <= 0 || w > i32::MAX / 4 {
            return false;
        }
        let bytes = w as usize * h as usize * 4;
        if self.width != w || self.height != h || self.dc.is_null() {
            drop(take(self));
            let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = w;
            info.bmiHeader.biHeight = -h;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            // Only publish the new dimensions and handles after the whole
            // allocation succeeds, including the bitmap selection.
            let mut next = Canvas {
                width: w,
                height: h,
                ..Default::default()
            };
            unsafe {
                next.dc = CreateCompatibleDC(null_mut());
                if next.dc.is_null() {
                    return false;
                }
                let mut pixels: *mut c_void = null_mut();
                next.bitmap =
                    CreateDIBSection(next.dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
                if next.bitmap.is_null() || pixels.is_null() {
                    return false;
                }
                let previous = SelectObject(next.dc, next.bitmap);
                if previous.is_null() || previous as isize == -1 {
                    return false;
                }
                next.previous = previous;
                next.pixels = pixels.cast();
            }
            *self = next;
        }
        if clear {
            unsafe { self.pixels.write_bytes(0, bytes) }
        }
        true
    }
    // During a live vertical resize the board is top-down and its stride
    // never changes. Reuse the taller allocation until the final frame.
    pub(crate) fn prepare_board(&mut self, w: i32, h: i32, extra: i32, clear: bool) -> bool {
        if extra < 0 || w <= 0 || h <= 0 {
            return self.prepare(w, h, clear);
        }
        let capacity = h.saturating_add(extra).min(4096).max(h);
        if self.width == w && self.height >= capacity && self.valid() {
            if clear {
                unsafe { self.pixels.write_bytes(0, w as usize * h as usize * 4) }
            }
            return true;
        }
        self.prepare(w, capacity, clear)
    }
    // Panel transitions can be interrupted at any point during that resize.
    // No other surface uses a subrectangle of a reserved bitmap.
    pub(crate) fn board_rows(&self, w: i32, h: i32) -> Option<&[u8]> {
        if w != self.width || h <= 0 || h > self.height {
            return None;
        }
        self.pixels_for(w, self.height)?
            .get(..w as usize * h as usize * 4)
    }
    // The dimensions describe the allocation, not just the last requested
    // viewport. Only expose the exact valid DIB to the compositor.
    pub(crate) fn pixels_for(&self, width: i32, height: i32) -> Option<&[u8]> {
        if !self.valid() || (width, height) != (self.width, self.height) {
            return None;
        }
        Some(unsafe {
            std::slice::from_raw_parts(self.pixels, self.width as usize * self.height as usize * 4)
        })
    }
    fn valid(&self) -> bool {
        !self.dc.is_null() && !self.pixels.is_null() && self.width > 0 && self.height > 0
    }
}

/// # Safety
/// The host owns one zero-initialized, noncopyable Canvas. Calls are confined
/// to its owning thread. No DC may be in use during a resize or reset.
#[no_mangle]
pub unsafe extern "C" fn mori_island_canvas_prepare(
    out: &mut Canvas,
    w: i32,
    h: i32,
    clear: bool,
) -> bool {
    out.prepare(w, h, clear)
}
/// # Safety
/// The canvas was created by mori_island_canvas_prepare or is all zero.
#[no_mangle]
pub unsafe extern "C" fn mori_island_canvas_reset(out: &mut Canvas) {
    drop(take(out));
}

// Four 8-bit channels are averaged in pairs. Carry never reaches the second
// channel, preserving (sum + 2) / 4 rounding on premultiplied edge pixels.
fn average(a: u32, b: u32, c: u32, d: u32) -> u32 {
    const MASK: u32 = 0x00ff00ff;
    let channels = |v: u32| v & MASK;
    let pair = |shift: u32| {
        let sum = channels(a >> shift)
            + channels(b >> shift)
            + channels(c >> shift)
            + channels(d >> shift);
        channels((sum + 0x00020002) >> 2)
    };
    pair(0) | (pair(8) << 8)
}

/// # Safety
/// Both surfaces are outstanding allocations made by this module. They do
/// not overlap. No GDI draw or lock is outstanding while resolving them.
#[no_mangle]
pub unsafe extern "C" fn mori_island_canvas_resolve(out: &mut Canvas, source: &Canvas) -> bool {
    if !out.valid()
        || !source.valid()
        || out.width.checked_mul(2) != Some(source.width)
        || out.height.checked_mul(2) != Some(source.height)
    {
        return false;
    }
    let width = out.width as usize;
    let len = width * out.height as usize;
    let dst = unsafe { std::slice::from_raw_parts_mut(out.pixels.cast::<u32>(), len) };
    let src = unsafe { std::slice::from_raw_parts(source.pixels.cast::<u32>(), len * 4) };
    resolve_2x(dst, src, width)
}

/// Resolve a premultiplied 2x BGRA image into a caller-owned display buffer.
/// Both native panel renderers use the same filter and rounding.
pub fn resolve_2x(dst: &mut [u32], src: &[u32], width: usize) -> bool {
    if width == 0
        || width > dst.len()
        || dst.len() % width != 0
        || dst.len().checked_mul(4) != Some(src.len())
    {
        return false;
    }
    for (dst, rows) in dst.chunks_exact_mut(width).zip(src.chunks_exact(width * 4)) {
        let (top, bottom) = rows.split_at(width * 2);
        for ((pixel, a), b) in dst
            .iter_mut()
            .zip(top.chunks_exact(2))
            .zip(bottom.chunks_exact(2))
        {
            *pixel = average(a[0], a[1], b[0], b[1]);
        }
    }
    true
}

/// # Safety
/// Content, destination and the background lease belong to the UI thread,
/// do not overlap and stay live until this synchronous blend finishes.
#[no_mangle]
pub unsafe extern "C" fn mori_island_canvas_compose(
    out: &mut Canvas,
    content: &Canvas,
    frame: *const Frame,
) -> bool {
    let Some(bg) = (unsafe { Frame::read(frame) }) else {
        return false;
    };
    let w = content.width;
    let h = content.height;
    if !content.valid() || !out.prepare(w, h, false) {
        return false;
    }
    if w == bg.width as i32 && h == bg.height as i32 {
        unsafe {
            std::ptr::copy_nonoverlapping(bg.pixels.as_ptr(), out.pixels, bg.pixels.len());
        }
    } else if unsafe { copy_layer(&bg, w, h, out.pixels, false) }.is_none() {
        return false;
    }
    let blend = BLENDFUNCTION {
        BlendOp: AC_SRC_OVER as u8,
        BlendFlags: 0,
        SourceConstantAlpha: 255,
        AlphaFormat: AC_SRC_ALPHA as u8,
    };
    unsafe {
        if GdiAlphaBlend(out.dc, 0, 0, w, h, content.dc, 0, 0, w, h, blend) == 0 {
            return false;
        }
        GdiFlush();
    }
    true
}

#[cfg(test)]
mod tests {
    #[test]
    fn vertical_reflow_keeps_the_bitmap_but_never_exposes_spare_rows() {
        let mut layer = super::Canvas::default();
        assert!(layer.prepare_board(456, 175, 51, true));
        let allocation = layer.dc;
        for h in [180, 203, 226, 220, 185] {
            assert!(layer.prepare_board(456, h, (226 - h).max(0), true));
            assert_eq!(layer.dc, allocation);
            assert_eq!(
                layer.board_rows(456, h).unwrap().len(),
                456 * h as usize * 4
            );
        }
        assert!(layer.board_rows(456, 227).is_none());
        assert!(layer.board_rows(455, 185).is_none());
        assert!(layer.prepare_board(456, 175, -1, true));
        assert!(layer.board_rows(456, 176).is_none());
    }
    use super::*;
    #[test]
    fn downsample_preserves_alpha_and_matches_individual_channel_rounding() {
        for (a, b, c, d) in [
            (0, 0, 0, u32::MAX),
            (0xab8a4123, 0xff01f2fa, 0x90242290, 0x01010000),
            (u32::MAX, u32::MAX, u32::MAX, u32::MAX),
        ] {
            let value = average(a, b, c, d);
            for shift in [0, 8, 16, 24] {
                let channel = |v: u32| (v >> shift) & 255u32;
                assert_eq!(
                    channel(value),
                    (channel(a) + channel(b) + channel(c) + channel(d) + 2) / 4
                );
            }
        }
    }
}
