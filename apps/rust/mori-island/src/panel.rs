//! One frame borrowed from the taskbar compositor on the Windows UI thread.
//! Pixels are opaque BGRA8, tightly packed and pre-shaded for dark panels.

pub use crate::background::{Background, BackgroundSetting};

/// Matches NativePanelFrame from island_panel_frame.h on Windows x64.
#[repr(C)]
pub struct Frame {
    pixels: *const u8,
    length: usize,
    width: u32,
    height: u32,
}

pub struct Image<'a> {
    pub pixels: &'a [u8],
    pub width: u32,
    pub height: u32,
}

impl Image<'_> {
    /// For synchronous upload only. Frame::read requires the source pixels
    /// to be live for the whole call.
    pub fn borrowed_frame(&self) -> Frame {
        Frame {
            pixels: self.pixels.as_ptr(),
            length: self.pixels.len(),
            width: self.width,
            height: self.height,
        }
    }
}

impl Frame {
    /// Read a frame for immediate upload. A null or empty view means the
    /// panel should discard its previous bitmap and paint its normal fill.
    ///
    /// # Safety
    /// The caller must hold the C++ PanelFrame lease for all of 'a. Non-null
    /// pointers refer to an initialized Frame and a length-byte pixel buffer.
    /// Never retain the returned slice after returning to the host.
    pub unsafe fn read<'a>(raw: *const Self) -> Option<Image<'a>> {
        let f = unsafe { raw.as_ref() }?;
        if f.pixels.is_null()
            || !(1..=1536).contains(&f.width)
            || !(1..=1536).contains(&f.height)
            || f.length != (f.width * f.height * 4) as usize
        {
            return None;
        }
        Some(Image {
            pixels: unsafe { std::slice::from_raw_parts(f.pixels, f.length) },
            width: f.width,
            height: f.height,
        })
    }
}

const _: () = {
    assert!(std::mem::size_of::<Frame>() == 24);
    assert!(std::mem::offset_of!(Frame, width) == 16);
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leases_are_borrowed_and_incomplete_uploads_are_rejected() {
        let bytes = [9, 17, 46, 255, 76, 49, 22, 255];
        let mut frame = Frame {
            pixels: bytes.as_ptr(),
            length: bytes.len(),
            width: 2,
            height: 1,
        };
        let image = unsafe { Frame::read(&frame) }.expect("2x1 image");
        assert_eq!(image.pixels.as_ptr(), bytes.as_ptr());
        assert_eq!(image.pixels, bytes);
        frame.width = 1;
        assert!(unsafe { Frame::read(&frame) }.is_none());
        frame.width = u32::MAX;
        assert!(unsafe { Frame::read(&frame) }.is_none());
        assert!(unsafe { Frame::read(std::ptr::null()) }.is_none());
    }
}
