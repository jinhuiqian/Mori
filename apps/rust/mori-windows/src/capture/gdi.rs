//! Same Windows rasterizer, pixel format and interpolation as the original
//! pin and indicator. Native handles are released on every failure path.
use super::{null_mut, Raw};
type Release = unsafe extern "system" fn(Raw) -> i32;
pub const PARGB: i32 = 0x000e200b;
const BICUBIC: i32 = 7;
const ANTI_ALIAS: i32 = 4;
const GRID_FIT: i32 = 3;
const ROUND: i32 = 2;
const PIXEL: i32 = 2;
#[repr(C)]
struct FloatBox {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

#[link(name = "gdiplus")]
extern "system" {
    fn GdipCreateBitmapFromStream(stream: Raw, out: *mut Raw) -> i32;
    fn GdipGetImageWidth(image: Raw, width: *mut u32) -> i32;
    fn GdipGetImageHeight(image: Raw, height: *mut u32) -> i32;
    fn GdipCloneBitmapAreaI(
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        format: i32,
        image: Raw,
        copy: *mut Raw,
    ) -> i32;
    fn GdipImageRotateFlip(image: Raw, transform: i32) -> i32;
    fn GdipCreateBitmapFromScan0(
        w: i32,
        h: i32,
        stride: i32,
        format: i32,
        scan0: *mut u8,
        image: *mut Raw,
    ) -> i32;
    fn GdipGetImageGraphicsContext(image: Raw, context: *mut Raw) -> i32;
    fn GdipDeleteGraphics(g: Raw) -> i32;
    fn GdipDisposeImage(image: Raw) -> i32;
    fn GdipSetInterpolationMode(g: Raw, mode: i32) -> i32;
    fn GdipSetSmoothingMode(g: Raw, mode: i32) -> i32;
    fn GdipSetTextRenderingHint(g: Raw, hint: i32) -> i32;
    fn GdipDrawImageRectI(g: Raw, image: Raw, x: i32, y: i32, w: i32, h: i32) -> i32;
    fn GdipCreatePen1(argb: u32, width: f32, unit: i32, pen: *mut Raw) -> i32;
    fn GdipDeletePen(pen: Raw) -> i32;
    fn GdipDrawRectangleI(g: Raw, pen: Raw, x: i32, y: i32, w: i32, h: i32) -> i32;
    fn GdipDrawRectangle(g: Raw, pen: Raw, x: f32, y: f32, w: f32, h: f32) -> i32;
    fn GdipSetPenDashArray(pen: Raw, dashes: *const f32, count: i32) -> i32;
    fn GdipSetPenStartCap(pen: Raw, mode: i32) -> i32;
    fn GdipSetPenEndCap(pen: Raw, mode: i32) -> i32;
    fn GdipSetPenLineJoin(pen: Raw, mode: i32) -> i32;
    fn GdipDrawLine(g: Raw, pen: Raw, x: f32, y: f32, x2: f32, y2: f32) -> i32;
    fn GdipCreatePath(mode: i32, path: *mut Raw) -> i32;
    fn GdipDeletePath(path: Raw) -> i32;
    fn GdipAddPathArc(path: Raw, x: f32, y: f32, w: f32, h: f32, start: f32, sweep: f32) -> i32;
    fn GdipClosePathFigure(path: Raw) -> i32;
    fn GdipFillPath(g: Raw, brush: Raw, path: Raw) -> i32;
    fn GdipDrawPath(g: Raw, pen: Raw, path: Raw) -> i32;
    fn GdipCreateSolidFill(argb: u32, brush: *mut Raw) -> i32;
    fn GdipDeleteBrush(brush: Raw) -> i32;
    fn GdipFillEllipse(g: Raw, brush: Raw, x: f32, y: f32, w: f32, h: f32) -> i32;
    fn GdipDrawEllipse(g: Raw, pen: Raw, x: f32, y: f32, w: f32, h: f32) -> i32;
    fn GdipCreateFontFamilyFromName(name: *const u16, collection: Raw, output: *mut Raw) -> i32;
    fn GdipDeleteFontFamily(family: Raw) -> i32;
    fn GdipCreateFont(family: Raw, size: f32, style: i32, unit: i32, font: *mut Raw) -> i32;
    fn GdipDeleteFont(font: Raw) -> i32;
    fn GdipCreateStringFormat(flags: i32, language: u16, output: *mut Raw) -> i32;
    fn GdipDeleteStringFormat(format: Raw) -> i32;
    fn GdipSetStringFormatAlign(format: Raw, alignment: i32) -> i32;
    fn GdipSetStringFormatLineAlign(format: Raw, alignment: i32) -> i32;
    fn GdipDrawString(
        g: Raw,
        s: *const u16,
        len: i32,
        font: Raw,
        rect: *const FloatBox,
        format: Raw,
        brush: Raw,
    ) -> i32;
}
pub struct Object(Raw, Release);
impl Drop for Object {
    fn drop(&mut self) {
        unsafe {
            (self.1)(self.0);
        }
    }
}
impl Object {
    fn make(release: Release, f: impl FnOnce(*mut Raw) -> i32) -> Option<Self> {
        let mut handle = null_mut();
        let ok = f(&mut handle) == 0;
        if handle.is_null() {
            return None;
        }
        let value = Self(handle, release);
        ok.then_some(value)
    }
    fn pen(argb: u32, width: f32) -> Option<Self> {
        Self::make(GdipDeletePen, |p| unsafe {
            GdipCreatePen1(argb, width, 0, p)
        })
    }
    fn brush(argb: u32) -> Option<Self> {
        Self::make(GdipDeleteBrush, |p| unsafe { GdipCreateSolidFill(argb, p) })
    }
    pub unsafe fn from_stream(stream: Raw) -> Option<(Self, i32, i32)> {
        let original = Self::make(GdipDisposeImage, |p| GdipCreateBitmapFromStream(stream, p))?;
        let (mut w, mut h) = (0u32, 0u32);
        if GdipGetImageWidth(original.0, &mut w) != 0
            || GdipGetImageHeight(original.0, &mut h) != 0
            || w == 0
            || h == 0
            || u64::from(w) * u64::from(h) > 64_000_000
        {
            return None;
        }
        let (w, h) = (w as i32, h as i32);
        Some((original.transform(w, h, 0)?, w, h))
    }
    // Copy the decoded bitmap at its natural resolution. GDI+ handles the
    // RotateFlip order and unpremultiplication for the PNG encoder.
    pub(super) fn straight_bgra(&self, w: i32, h: i32) -> Option<Vec<u8>> {
        use windows_sys::Win32::Graphics::GdiPlus as gp;
        const ARGB: i32 = 0x0026200a;
        let size = super::checked_len(w, h, 64_000_000)?;
        let mut bits = Vec::<u8>::new();
        bits.try_reserve_exact(size).ok()?;
        bits.resize(size, 0);
        let region = gp::Rect {
            X: 0,
            Y: 0,
            Width: w,
            Height: h,
        };
        let mut data = gp::BitmapData {
            Width: w as u32,
            Height: h as u32,
            Stride: 4 * w,
            PixelFormat: ARGB,
            Scan0: bits.as_mut_ptr().cast(),
            Reserved: 0,
        };
        unsafe {
            if gp::GdipBitmapLockBits(
                self.0.cast(),
                &region,
                (gp::ImageLockModeRead | gp::ImageLockModeUserInputBuf) as u32,
                ARGB,
                &mut data,
            ) != gp::Ok
            {
                return None;
            }
            let valid = data.Scan0 == bits.as_mut_ptr().cast()
                && data.Stride == 4 * w
                && data.Width == w as u32
                && data.Height == h as u32;
            if gp::GdipBitmapUnlockBits(self.0.cast(), &mut data) != gp::Ok || !valid {
                return None;
            }
        }
        Some(bits)
    }
    pub fn transform(&self, w: i32, h: i32, how: i32) -> Option<Self> {
        let copy = Self::make(GdipDisposeImage, |p| unsafe {
            GdipCloneBitmapAreaI(0, 0, w, h, PARGB, self.0, p)
        })?;
        if how != 0 && unsafe { GdipImageRotateFlip(copy.0, how) } != 0 {
            return None;
        }
        Some(copy)
    }
}
pub struct Surface<'a> {
    graphics: Object,
    // Owned in this order so that graphics is destroyed before the bitmap.
    _bitmap: Object,
    _bits: std::marker::PhantomData<&'a mut [u8]>,
}
impl<'a> Surface<'a> {
    pub fn new(bgra: &'a mut [u8], width: i32, height: i32) -> Option<Self> {
        if super::checked_len(width, height, 128_000_000)? != bgra.len() {
            return None;
        }
        let bitmap = Object::make(GdipDisposeImage, |p| unsafe {
            GdipCreateBitmapFromScan0(width, height, width * 4, PARGB, bgra.as_mut_ptr(), p)
        })?;
        let graphics = Object::make(GdipDeleteGraphics, |p| unsafe {
            GdipGetImageGraphicsContext(bitmap.0, p)
        })?;
        Some(Self {
            graphics,
            _bitmap: bitmap,
            _bits: std::marker::PhantomData,
        })
    }
    pub fn picture(
        &self,
        image: &Object,
        offset: i32,
        w: i32,
        h: i32,
        focused: bool,
    ) -> Option<()> {
        let outer = Object::pen(
            if focused { 0xe14b8bff } else { 0x78000000 },
            if focused { 1.75 } else { 1. },
        )?;
        let inner = Object::pen(if focused { 0x78ffffff } else { 0x58ffffff }, 1.)?;
        let g = self.graphics.0;
        unsafe {
            GdipSetInterpolationMode(g, BICUBIC);
            if GdipDrawImageRectI(g, image.0, offset, offset, w, h) != 0 {
                return None;
            }
            GdipDrawRectangleI(g, outer.0, offset - 1, offset - 1, w + 1, h + 1);
            GdipDrawRectangleI(g, inner.0, offset, offset, w - 1, h - 1);
        }
        Some(())
    }
    pub fn feedback(&self, w: f32, h: f32, dpi: f32) -> Option<()> {
        let path = Object::make(GdipDeletePath, |p| unsafe { GdipCreatePath(0, p) })?;
        let fill = Object::brush(0xf014151b)?;
        let border = Object::pen(0x28ffffff, 1.)?;
        let diameter = 18. * dpi;
        let g = self.graphics.0;
        unsafe {
            GdipSetSmoothingMode(g, ANTI_ALIAS);
            for (x, y, angle) in [
                (0.5, 0.5, 180.),
                (w - diameter - 0.5, 0.5, 270.),
                (w - diameter - 0.5, h - diameter - 0.5, 0.),
                (0.5, h - diameter - 0.5, 90.),
            ] {
                GdipAddPathArc(path.0, x, y, diameter, diameter, angle, 90.);
            }
            GdipClosePathFigure(path.0);
            GdipFillPath(g, fill.0, path.0);
            GdipDrawPath(g, border.0, path.0);
        }
        Some(())
    }
    pub fn border(&self, w: f32, h: f32, gif: bool, paused: bool, countdown: i32) -> Option<()> {
        let g = self.graphics.0;
        let (main, subtle) = if paused {
            (0xc894a3b8, 0x5f94a3b8)
        } else if gif {
            (0xf03ee0a2, 0x733ee0a2)
        } else {
            (0xf0f84f62, 0x73f84f62)
        };
        let guide = Object::pen(subtle, 1.3)?;
        let bracket = Object::pen(main, 2.6)?;
        unsafe {
            GdipSetSmoothingMode(g, ANTI_ALIAS);
            GdipSetTextRenderingHint(g, GRID_FIT);
            if paused || countdown > 0 {
                GdipSetPenDashArray(guide.0, [5f32, 4.].as_ptr(), 2);
            }
            GdipDrawRectangle(g, guide.0, 2., 2., w - 4., h - 4.);
            GdipSetPenStartCap(bracket.0, ROUND);
            GdipSetPenEndCap(bracket.0, ROUND);
            GdipSetPenLineJoin(bracket.0, ROUND);
            let n = (w * 0.22).min(h * 0.22).min(16.);
            let (r, b) = (w - 2., h - 2.);
            for (x0, y0, x1, y1) in [
                (2., 2. + n, 2., 2.),
                (2., 2., 2. + n, 2.),
                (r - n, 2., r, 2.),
                (r, 2., r, 2. + n),
                (2., b - n, 2., b),
                (2., b, 2. + n, b),
                (r - n, b, r, b),
                (r, b - n, r, b),
            ] {
                GdipDrawLine(g, bracket.0, x0, y0, x1, y1);
            }
            if countdown > 0 && w >= 88. && h >= 88. {
                let (x, y) = (w / 2. - 32., h / 2. - 32.);
                let halo = Object::brush(0x30000000 | (main & 0x00ffffff))?;
                let fill = Object::brush(0xe40e0f14)?;
                let ring = Object::pen(main, 2.2)?;
                GdipFillEllipse(g, halo.0, x - 6., y - 6., 76., 76.);
                GdipFillEllipse(g, fill.0, x, y, 64., 64.);
                GdipDrawEllipse(g, ring.0, x + 1., y + 1., 62., 62.);
                let name: [u16; 9] = [83, 101, 103, 111, 101, 32, 85, 73, 0];
                let family = Object::make(GdipDeleteFontFamily, |p| {
                    GdipCreateFontFamilyFromName(name.as_ptr(), null_mut(), p)
                })?;
                let font = Object::make(GdipDeleteFont, |p| {
                    GdipCreateFont(family.0, 30., 1, PIXEL, p)
                })?;
                let fmt =
                    Object::make(GdipDeleteStringFormat, |p| GdipCreateStringFormat(0, 0, p))?;
                GdipSetStringFormatAlign(fmt.0, 1);
                GdipSetStringFormatLineAlign(fmt.0, 1);
                let digit: Vec<u16> = countdown.to_string().encode_utf16().collect();
                let ink = Object::brush(0xfff8faff)?;
                GdipDrawString(
                    g,
                    digit.as_ptr(),
                    digit.len() as i32,
                    font.0,
                    &FloatBox {
                        x,
                        y: y - 1.5,
                        w: 64.,
                        h: 64.,
                    },
                    fmt.0,
                    ink.0,
                );
            }
        }
        Some(())
    }
}
