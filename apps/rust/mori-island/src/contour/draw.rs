//! The outline is rendered in the same GDI+ session and premultiplied DIB
//! as the native taskbar surface. Keep all GDI+ resources scoped to a single
//! call. The only persistent memory is the pair of small shadow buffers.
use super::Contour;
use std::{cell::RefCell, ffi::c_void, ptr::null_mut};

type Raw = *mut c_void;
type Release = unsafe extern "system" fn(Raw) -> i32;
const PARGB_32: i32 = 0x000e200b;
// GDI+ 1.0 rejects the 1.1-only 8x8 mode and leaves paths aliased.
const ANTI_ALIAS: i32 = 4; // SmoothingModeAntiAlias
const WRAP_FLIP_Y: i32 = 2;
const PIXEL_HIGH_QUALITY: i32 = 2;
const PREPEND: i32 = 0;
const SOURCE_COPY: i32 = 1;
const SYNC: i32 = 1;

#[repr(C)]
struct Pt {
    x: f32,
    y: f32,
}

#[link(name = "gdiplus")]
extern "system" {
    fn GdipCreateBitmapFromScan0(
        w: i32,
        h: i32,
        stride: i32,
        format: i32,
        scan0: *mut u8,
        image: *mut Raw,
    ) -> i32;
    fn GdipGetImageGraphicsContext(image: Raw, g: *mut Raw) -> i32;
    fn GdipDisposeImage(image: Raw) -> i32;
    fn GdipDeleteGraphics(graphics: Raw) -> i32;
    fn GdipCreatePath(mode: i32, path: *mut Raw) -> i32;
    fn GdipAddPathArc(path: Raw, x: f32, y: f32, w: f32, h: f32, start: f32, sweep: f32) -> i32;
    fn GdipAddPathLine(path: Raw, x: f32, y: f32, x2: f32, y2: f32) -> i32;
    fn GdipAddPathBezier(
        path: Raw,
        x: f32,
        y: f32,
        x2: f32,
        y2: f32,
        x3: f32,
        y3: f32,
        x4: f32,
        y4: f32,
    ) -> i32;
    fn GdipClosePathFigure(path: Raw) -> i32;
    fn GdipDeletePath(path: Raw) -> i32;
    fn GdipSetSmoothingMode(g: Raw, mode: i32) -> i32;
    fn GdipSetPixelOffsetMode(g: Raw, mode: i32) -> i32;
    fn GdipSetCompositingMode(g: Raw, mode: i32) -> i32;
    fn GdipScaleWorldTransform(g: Raw, x: f32, y: f32, order: i32) -> i32;
    fn GdipTranslateWorldTransform(g: Raw, x: f32, y: f32, order: i32) -> i32;
    fn GdipSetLinePresetBlend(g: Raw, colors: *const u32, positions: *const f32, count: i32)
        -> i32;
    fn GdipCreateSolidFill(color: u32, brush: *mut Raw) -> i32;
    fn GdipCreateLineBrush(
        a: *const Pt,
        b: *const Pt,
        color1: u32,
        color2: u32,
        mode: i32,
        brush: *mut Raw,
    ) -> i32;
    fn GdipSetLineWrapMode(brush: Raw, mode: i32) -> i32;
    fn GdipDeleteBrush(brush: Raw) -> i32;
    fn GdipFillPath(g: Raw, brush: Raw, path: Raw) -> i32;
    fn GdipCreatePen1(color: u32, width: f32, unit: i32, pen: *mut Raw) -> i32;
    fn GdipDeletePen(pen: Raw) -> i32;
    fn GdipDrawPath(g: Raw, pen: Raw, path: Raw) -> i32;
    fn GdipFlush(g: Raw, intention: i32) -> i32;
}

struct Handle {
    ptr: Raw,
    release: Release,
}
impl Drop for Handle {
    fn drop(&mut self) {
        // Each constructor below pairs the successful allocation and disposer.
        unsafe {
            (self.release)(self.ptr);
        }
    }
}
impl Handle {
    fn new(release: Release, create: impl FnOnce(*mut Raw) -> i32) -> Option<Self> {
        let mut ptr = null_mut();
        if create(&mut ptr) != 0 || ptr.is_null() {
            return None;
        }
        Some(Self { ptr, release })
    }
    fn path() -> Option<Self> {
        Self::new(GdipDeletePath, |out| unsafe { GdipCreatePath(0, out) })
    }
    fn solid(argb: u32) -> Option<Self> {
        Self::new(GdipDeleteBrush, |out| unsafe {
            GdipCreateSolidFill(argb, out)
        })
    }
    fn pen(argb: u32, width: f32) -> Option<Self> {
        Self::new(GdipDeletePen, |out| unsafe {
            GdipCreatePen1(argb, width, 0, out)
        })
    }
}

// Keep both the image and its graphics context alive until draw returns,
// disposing the graphics object first. scan0 is the supplied live DIB.
fn with_surface(
    pixels: &mut [u8],
    w: i32,
    h: i32,
    draw: impl FnOnce(Raw) -> Option<()>,
) -> Option<()> {
    if pixels.len() != w as usize * h as usize * 4 {
        return None;
    }
    unsafe {
        let image = Handle::new(GdipDisposeImage, |out| {
            GdipCreateBitmapFromScan0(w, h, w * 4, PARGB_32, pixels.as_mut_ptr(), out)
        })?;
        let g = Handle::new(GdipDeleteGraphics, |out| {
            GdipGetImageGraphicsContext(image.ptr, out)
        })?;
        if GdipSetSmoothingMode(g.ptr, ANTI_ALIAS) != 0 {
            return None;
        }
        draw(g.ptr)
    }
}

thread_local! {
 static SCRATCH:RefCell<(Vec<u8>,Vec<u8>)>=const{RefCell::new((Vec::new(),Vec::new()))};
}

impl Contour {
    fn cast_shadow(&self, path: &Handle, dst: &mut [u32], w: i32, h: i32) -> Option<()> {
        if self.amount < 0.01 {
            return Some(());
        }
        let step = 4. * self.scale;
        let cols = (w as f32 / step).ceil() as i32;
        let rows = (h as f32 / step).ceil() as i32;
        let baseline = if self.up {
            self.anchor.top - self.bounds.top
        } else {
            self.bounds.bottom - self.anchor.bottom
        } as f32;
        if !(1..=8192).contains(&cols) || !(1..=8192).contains(&rows) {
            return None;
        }
        let count = (cols * rows) as usize;
        SCRATCH
            .try_with(|scratch| {
                let mut buffers = scratch.try_borrow_mut().ok()?;
                let (mask, line) = &mut *buffers;
                mask.clear();
                mask.resize(count * 4, 0);
                line.resize(count, 0);
                with_surface(mask, cols, rows, |g| {
                    let ink = Handle::solid(0xffffffff)?;
                    unsafe {
                        GdipScaleWorldTransform(g, 1. / step, 1. / step, PREPEND);
                        GdipTranslateWorldTransform(g, 0., baseline + 5. * self.scale, PREPEND);
                        (GdipFillPath(g, ink.ptr, path.ptr) == 0).then_some(())
                    }
                })?;
                self.shadow(
                    dst,
                    mask,
                    line,
                    cols as usize,
                    rows as usize,
                    w as usize,
                    h as usize,
                );
                Some(())
            })
            .ok()?
    }

    fn paint(&self, dst: &mut [u32], w: i32, h: i32) -> Option<()> {
        let a = (self.anchor.left - self.bounds.left) as f32;
        let b = (self.anchor.right - self.bounds.left) as f32;
        let r = self.height * 0.5;
        let s = self.shoulder;
        let l = self.left.min(a);
        let x = self.right.max(b);
        let round = self.radius.min((x - l) * 0.5);
        let bend = (round - self.top).max(-s);
        let reach = (s * 0.62).min(r * 0.78);
        // A very short reveal used to double back from the outside arc,
        // leaving two detached slivers below the corners. Interpolate from
        // a monotone tangent until there is room for the full shoulder.
        let t = ((self.top - r * 0.5) / (r * 1.5).max(1.)).clamp(0., 1.);
        let ease = t * t * (3. - 2. * t);
        let first = (bend + (r - bend) / 3.) * (1. - ease) + reach * ease;
        let second = (r - (r - bend) / 3.) * (1. - ease) - 3. * self.scale * ease;
        let contour = Handle::path()?;
        let path = contour.ptr;
        let top = self.top;
        let height = self.height;
        let scale = self.scale;
        unsafe {
            GdipAddPathArc(path, l, -top, 2. * round, 2. * round, 180., 90.);
            GdipAddPathArc(
                path,
                x - 2. * round,
                -top,
                2. * round,
                2. * round,
                270.,
                90.,
            );
            GdipAddPathLine(path, x, round - top, x, bend);
            GdipAddPathBezier(path, x, bend, x, first, b, second, b, r);
            GdipAddPathArc(path, b - height, 0., height, height, 0., 90.);
            GdipAddPathArc(path, a, 0., height, height, 90., 90.);
            GdipAddPathBezier(path, a, r, a, second, l, first, l, bend);
            GdipClosePathFigure(path);
        }
        self.cast_shadow(&contour, dst, w, h)?;
        let bytes = unsafe {
            std::slice::from_raw_parts_mut(
                dst.as_mut_ptr().cast::<u8>(),
                std::mem::size_of_val(dst),
            )
        };
        let alpha = |value: f32| ((value * self.amount) as u32) << 24;
        with_surface(bytes, w, h, |g| unsafe {
            GdipSetPixelOffsetMode(g, PIXEL_HIGH_QUALITY);
            let y = if self.up {
                self.anchor.top
            } else {
                self.anchor.bottom
            };
            GdipTranslateWorldTransform(g, 0., (y - self.bounds.top) as f32, PREPEND);
            if !self.up {
                GdipScaleWorldTransform(g, 1., -1., PREPEND);
            }
            let ink = Handle::new(GdipDeleteBrush, |out| {
                GdipCreateLineBrush(
                    &Pt { x: l, y: -top },
                    &Pt {
                        x: l,
                        y: height + 1.,
                    },
                    0xff24252c,
                    0xff0c0e13,
                    0,
                    out,
                )
            })?;
            GdipSetLineWrapMode(ink.ptr, WRAP_FLIP_Y);
            // Keep the neck in the same antialiased fill as the upper arc.
            // A separate hard path clip adds an aliased second edge here.
            let stops = [
                0.,
                ((top - s - 1.) / (top + height + 1.)).clamp(0.001, 0.999),
                1.,
            ];
            let colors = [0xff24252c, 0xff0c0e13, 0xff0c0e13];
            GdipSetLinePresetBlend(ink.ptr, colors.as_ptr(), stops.as_ptr(), 3);
            GdipFillPath(g, ink.ptr, path);
            // Let the neck run into the capsule. A separate horizontal
            // hairline split the silhouette, especially over moving artwork.
            let rim = Handle::pen(alpha(34.) | 0xffffff, 0.75 * scale)?;
            GdipDrawPath(g, rim.ptr, path);
            // Reveal the live taskbar child. It still owns drag input and the eyes.
            GdipSetCompositingMode(g, SOURCE_COPY);
            let hole = Handle::solid(0)?;
            let cut = Handle::path()?;
            let d = height - 2.;
            GdipAddPathArc(cut.ptr, a + 1., 1., d, d, 180., 90.);
            GdipAddPathArc(cut.ptr, b - height + 1., 1., d, d, 270., 90.);
            GdipAddPathArc(cut.ptr, b - height + 1., 1., d, d, 0., 90.);
            GdipAddPathArc(cut.ptr, a + 1., 1., d, d, 90., 90.);
            GdipClosePathFigure(cut.ptr);
            GdipFillPath(g, hole.ptr, cut.ptr);
            (GdipFlush(g, SYNC) == 0).then_some(())
        })
    }
}

/// # Safety
/// The host has started GDI+ and provides an exclusive DIB of the exact
/// dimensions returned by mori_island_contour. No handle or output survives.
#[no_mangle]
pub unsafe extern "C" fn mori_island_paint_contour(state: &Contour, output: *mut u32) -> bool {
    let w = state.bounds.right.saturating_sub(state.bounds.left);
    let h = state.bounds.bottom.saturating_sub(state.bounds.top);
    if output.is_null()
        || !output.is_aligned()
        || !(1..=8192).contains(&w)
        || !(1..=8192).contains(&h)
        || state.scale < 0.25
    {
        return false;
    }
    let dst = unsafe { std::slice::from_raw_parts_mut(output, (w * h) as usize) };
    state.paint(dst, w, h).is_some()
}

#[link(name = "gdi32")]
extern "system" {
    fn CreateRectRgn(left: i32, top: i32, right: i32, bottom: i32) -> Raw;
    fn CreateRoundRectRgn(
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        width: i32,
        height: i32,
    ) -> Raw;
    fn DeleteObject(handle: Raw) -> i32;
}
#[link(name = "user32")]
extern "system" {
    fn SetWindowRgn(window: Raw, region: Raw, redraw: i32) -> i32;
}

// Keep the input clip two DIPs inside the antialiased contour. A fully
// retracted panel must not intercept input through a rectangle of old size.
#[no_mangle]
pub extern "C" fn mori_island_contour_region(state: &Contour) -> Raw {
    let r = state.reveal;
    if r.right <= r.left || r.bottom <= r.top {
        return unsafe { CreateRectRgn(0, 0, 0, 0) };
    }
    let d = (2. * (state.radius + 2. * state.scale)).round() as i32;
    unsafe {
        CreateRoundRectRgn(
            r.left - state.panel.left,
            r.top - state.panel.top - if state.up { 0 } else { d },
            r.right - state.panel.left + 1,
            r.bottom - state.panel.top + if state.up { d } else { 0 } + 1,
            d,
            d,
        )
    }
}

#[no_mangle]
pub extern "C" fn mori_island_contour_clip(state: &Contour, window: Raw) {
    if window.is_null() {
        return;
    }
    let region = mori_island_contour_region(state);
    // Windows adopts the region only if the call succeeds.
    if !region.is_null() && unsafe { SetWindowRgn(window, region, 1) } == 0 {
        unsafe {
            DeleteObject(region);
        }
    }
}
