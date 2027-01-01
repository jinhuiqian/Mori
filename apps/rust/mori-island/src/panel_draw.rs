//! Small immediate-mode helpers for the taskbar's existing GDI+ session.
//! The host owns the Graphics object, DPI transform, clipping and output DIB.
//! Every font, stroke and mask created here is released before returning.
use std::{ffi::c_void, ptr::null_mut};
use windows_sys::{core::w, Win32::Graphics::GdiPlus::*};

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
pub const fn r(x: f32, y: f32, w: f32, h: f32) -> R {
    R { x, y, w, h }
}
impl R {
    pub fn end(self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(self) -> f32 {
        self.y + self.h
    }
    pub fn mid(self) -> (f32, f32) {
        (self.x + self.w * 0.5, self.y + self.h * 0.5)
    }
}
pub fn argb(a: u8, r: u8, g: u8, b: u8) -> u32 {
    u32::from_be_bytes([a, r, g, b])
}
pub fn alpha(color: u32, opacity: u8) -> u32 {
    (color & 0xffffff) | u32::from(opacity) << 24
}
pub fn reveal(color: u32, opacity: f32) -> u32 {
    alpha(color, ((color >> 24) as f32 * opacity).round() as u8)
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Text {
    pub(crate) ptr: *const u16,
    pub len: usize,
}

pub trait Label {
    fn render(&self, draw: impl FnOnce(*const u16, i32));
}
impl Label for Text {
    fn render(&self, draw: impl FnOnce(*const u16, i32)) {
        if !self.ptr.is_null() && self.ptr.is_aligned() && (1..=32768).contains(&self.len) {
            draw(self.ptr, self.len as i32);
        }
    }
}
impl Label for &str {
    fn render(&self, draw: impl FnOnce(*const u16, i32)) {
        if self.is_empty() {
            return;
        }
        // Only local fixed labels or short numeric labels use this path.
        let mut buffer = [0u16; 96];
        let mut n = 0;
        for c in self.encode_utf16() {
            if n == buffer.len() {
                return;
            }
            buffer[n] = c;
            n += 1;
        }
        draw(buffer.as_ptr(), n as i32);
    }
}
impl Label for String {
    fn render(&self, draw: impl FnOnce(*const u16, i32)) {
        self.as_str().render(draw)
    }
}

/// Same family, em size and GDI+ format as DrawNoticeText in the original
/// taskbar host. Match the 2x caption raster, including fractional DPI.
pub(crate) fn measure_caption(caption: &[u16], dpi: i32) -> Option<f32> {
    if caption.is_empty() || caption.len() > 64 {
        return None;
    }
    let scale = dpi.max(96) as f32 / 48.;
    unsafe {
        let bmp = Resource::new(GdipDisposeImage, |p| {
            GdipCreateBitmapFromScan0(1, 1, 0, 0xe200b, std::ptr::null(), p.cast())
        })?;
        let g = Resource::new(GdipDeleteGraphics, |p| {
            GdipGetImageGraphicsContext(bmp.ptr, p)
        })?;
        GdipSetTextRenderingHint(g.ptr, TextRenderingHintAntiAliasGridFit);
        let name = Resource::new(GdipDeleteFontFamily, |p| {
            GdipCreateFontFamilyFromName(w!("Microsoft YaHei UI"), null_mut(), p)
        })?;
        let font = Resource::new(GdipDeleteFont, |p| {
            GdipCreateFont(
                name.ptr,
                (14. * scale).round(),
                FontStyleRegular,
                UnitPixel,
                p,
            )
        })?;
        let format = Resource::new(GdipDeleteStringFormat, |p| {
            GdipStringFormatGetGenericTypographic(p)
        })?;
        let mut flags = 0;
        GdipGetStringFormatFlags(format.ptr, &mut flags);
        GdipSetStringFormatFlags(format.ptr, flags | StringFormatFlagsNoWrap);
        let origin = RectF {
            X: 0.,
            Y: 0.,
            Width: 0.,
            Height: 0.,
        };
        let mut result = origin;
        let ok = GdipMeasureString(
            g.ptr,
            caption.as_ptr(),
            caption.len() as i32,
            font.ptr,
            &origin,
            format.ptr,
            &mut result,
            null_mut(),
            null_mut(),
        );
        (ok == 0 && result.Width.is_finite() && result.Width > 0.)
            .then(|| ((result.Width + 4.) / scale).ceil())
    }
}

struct Resource<T> {
    ptr: *mut T,
    release: unsafe extern "system" fn(*mut T) -> Status,
}
impl<T> Resource<T> {
    fn new(
        release: unsafe extern "system" fn(*mut T) -> Status,
        build: impl FnOnce(*mut *mut T) -> Status,
    ) -> Option<Self> {
        let mut ptr = null_mut();
        if build(&mut ptr) != 0 || ptr.is_null() {
            return None;
        }
        Some(Self { ptr, release })
    }
}
impl<T> Drop for Resource<T> {
    fn drop(&mut self) {
        unsafe {
            (self.release)(self.ptr);
        }
    }
}

pub struct Brush(Resource<GpBrush>);
impl Brush {
    pub fn solid(color: u32) -> Option<Self> {
        Resource::new(GdipDeleteBrush, |out| unsafe {
            GdipCreateSolidFill(color, out.cast())
        })
        .map(Self)
    }
    pub fn gradient(a: (f32, f32), b: (f32, f32), first: u32, last: u32) -> Option<Self> {
        Resource::new(GdipDeleteBrush, |out| unsafe {
            GdipCreateLineBrush(&pt(a), &pt(b), first, last, WrapModeTile, out.cast())
        })
        .map(Self)
    }
}
fn pt((x, y): (f32, f32)) -> PointF {
    PointF { X: x, Y: y }
}

pub struct Stroke(Resource<GpPen>);
impl Stroke {
    pub fn pen(color: u32, size: f32) -> Option<Self> {
        Resource::new(GdipDeletePen, |out| unsafe {
            GdipCreatePen1(color, size, UnitWorld, out)
        })
        .map(Self)
    }
    pub fn caps(self) -> Self {
        unsafe {
            GdipSetPenStartCap(self.0.ptr, LineCapRound);
            GdipSetPenEndCap(self.0.ptr, LineCapRound);
        }
        self
    }
    pub fn soft_caps(self) -> Self {
        unsafe {
            GdipSetPenLineCap197819(self.0.ptr, LineCapRound, LineCapRound, DashCapRound);
        }
        self
    }
    pub fn joins(self) -> Self {
        unsafe {
            GdipSetPenLineJoin(self.0.ptr, LineJoinRound);
        }
        self
    }
}

fn rounded(b: R, radius: f32) -> Option<Resource<GpPath>> {
    let path = Resource::new(GdipDeletePath, |out| unsafe {
        GdipCreatePath(FillModeAlternate, out)
    })?;
    let d = (2. * radius).min(b.w.min(b.h));
    unsafe {
        if d <= 0. {
            GdipAddPathRectangle(path.ptr, b.x, b.y, b.w, b.h);
            return Some(path);
        }
        GdipAddPathArc(path.ptr, b.x, b.y, d, d, 180., 90.);
        GdipAddPathArc(path.ptr, b.end() - d, b.y, d, d, 270., 90.);
        GdipAddPathArc(path.ptr, b.end() - d, b.bottom() - d, d, d, 0., 90.);
        GdipAddPathArc(path.ptr, b.x, b.bottom() - d, d, d, 90., 90.);
        GdipClosePathFigure(path.ptr);
    }
    Some(path)
}

enum Typography {
    Pill(bool, bool),
    Panel(bool),
    Filename,
    Device,
}

pub const NEAR: i32 = StringAlignmentNear;
pub const FAR: i32 = StringAlignmentFar;
pub const CENTER: i32 = StringAlignmentCenter;

// Never cache text or device names here. Font and format construction
// used to be repeated for every row and battery value. Reuse only within
// one borrowed Graphics lease, so no resource outlives the GDI+ session.
#[derive(Default)]
struct TextStyles {
    fonts: Vec<((bool, bool, u32), Resource<GpFont>)>,
    families: [Option<Resource<GpFontFamily>>; 2],
    formats: [Option<Resource<GpStringFormat>>; 2],
}
impl TextStyles {
    fn font(&mut self, numeric: bool, bold: bool, em: f32) -> Option<*mut GpFont> {
        let key = (numeric, bold, em.to_bits());
        if let Some((_, font)) = self.fonts.iter().find(|(k, _)| *k == key) {
            return Some(font.ptr);
        }
        let family = &mut self.families[numeric as usize];
        if family.is_none() {
            let name = if numeric {
                w!("Segoe UI")
            } else {
                w!("Microsoft YaHei UI")
            };
            *family = Resource::new(GdipDeleteFontFamily, |out| unsafe {
                GdipCreateFontFamilyFromName(name, null_mut(), out)
            })
            .or_else(|| {
                Resource::new(GdipDeleteFontFamily, |out| unsafe {
                    GdipGetGenericFontFamilySansSerif(out)
                })
            });
        }
        let family = family.as_ref()?.ptr;
        let style = if bold {
            FontStyleBold
        } else {
            FontStyleRegular
        };
        let font = Resource::new(GdipDeleteFont, |out| unsafe {
            GdipCreateFont(family, em, style, UnitPixel, out)
        })?;
        let ptr = font.ptr;
        if self.fonts.len() >= 12 {
            self.fonts.swap_remove(0);
        }
        self.fonts.push((key, font));
        Some(ptr)
    }
    fn format(&mut self, panel: bool, align: i32, sides: bool) -> Option<*mut GpStringFormat> {
        let slot = &mut self.formats[panel as usize];
        if slot.is_none() {
            let format = Resource::new(GdipDeleteStringFormat, |out| unsafe {
                if panel {
                    GdipCreateStringFormat(0, 0, out)
                } else {
                    GdipStringFormatGetGenericTypographic(out)
                }
            })?;
            let mut flags = 0;
            unsafe {
                GdipGetStringFormatFlags(format.ptr, &mut flags);
                GdipSetStringFormatFlags(
                    format.ptr,
                    (flags & !StringFormatFlagsNoClip) | StringFormatFlagsNoWrap,
                );
                GdipSetStringFormatLineAlign(format.ptr, CENTER);
            }
            *slot = Some(format);
        }
        let ptr = slot.as_ref()?.ptr;
        unsafe {
            GdipSetStringFormatAlign(ptr, align);
            GdipSetStringFormatTrimming(
                ptr,
                if sides {
                    StringTrimmingEllipsisPath
                } else {
                    StringTrimmingEllipsisCharacter
                },
            );
        }
        Some(ptr)
    }
}
pub struct Graphics {
    styles: std::cell::RefCell<TextStyles>,
    ptr: *mut GpGraphics,
    scale: f32,
}

// Use complete words when a product family and a mode share a long
// prefix. CJK labels and single model numbers fall back to GDI+ grapheme
// trimming. Never shorten the stored or accessible device name.
fn fit_model_name(name: &str, mut fits: impl FnMut(&[u16]) -> bool) -> Option<Vec<u16>> {
    let words = name
        .split(|c: char| c.is_whitespace() || matches!(c, '·' | '|'))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>();
    if words.len() < 3 {
        return None;
    }
    let mut best = None;
    let (mut low, mut high) = (2, words.len() - 1);
    while low <= high {
        let keep = (low + high) / 2;
        let front = words[keep.div_ceil(2) - 1];
        let back = words[words.len() - keep / 2];
        let left = &name[..front.as_ptr() as usize - name.as_ptr() as usize + front.len()];
        let right = &name[back.as_ptr() as usize - name.as_ptr() as usize..];
        let right = if !left.contains(['(', '（']) && !right.contains(['(', '（']) {
            right.trim_end_matches([')', '）'])
        } else {
            right
        };
        let label = format!("{left} … {right}")
            .encode_utf16()
            .collect::<Vec<_>>();
        if fits(&label) {
            best = Some(label);
            low = keep + 1;
        } else {
            high = keep - 1
        }
    }
    best
}
struct Saved(*mut GpGraphics, u32);
impl Drop for Saved {
    fn drop(&mut self) {
        unsafe {
            GdipRestoreGraphics(self.0, self.1);
        }
    }
}

impl Graphics {
    /// The caller owns a live GDI+ Graphics context for this synchronous paint.
    pub unsafe fn borrowed(ptr: *mut c_void, scale: f32) -> Option<Self> {
        if ptr.is_null() || !scale.is_finite() || scale <= 0. {
            return None;
        }
        Some(Self {
            ptr: ptr.cast(),
            styles: Default::default(),
            scale,
        })
    }
    fn save(&self) -> Saved {
        let mut state = 0;
        unsafe {
            GdipSaveGraphics(self.ptr, &mut state);
        }
        Saved(self.ptr, state)
    }
    pub fn translated(
        &self,
        x: f32,
        y: f32,
        scale: f32,
        draw: impl FnOnce(&Self) -> Option<()>,
    ) -> Option<()> {
        let _restore = self.save();
        unsafe {
            GdipTranslateWorldTransform(self.ptr, x, y, MatrixOrderPrepend);
            if scale != 1. {
                GdipScaleWorldTransform(self.ptr, scale, scale, MatrixOrderPrepend);
            }
        }
        draw(self)
    }
    pub fn clipped(&self, b: R, draw: impl FnOnce(&Self) -> Option<()>) -> Option<()> {
        let _restore = self.save();
        unsafe {
            GdipSetClipRect(self.ptr, b.x, b.y, b.w, b.h, CombineModeIntersect);
        }
        draw(self)
    }
    pub fn line(&self, pen: &Stroke, x: f32, y: f32, x2: f32, y2: f32) {
        unsafe {
            GdipDrawLine(self.ptr, pen.0.ptr, x, y, x2, y2);
        }
    }
    pub fn lines<const N: usize>(&self, pen: &Stroke, points: [(f32, f32); N]) {
        let points = points.map(pt);
        unsafe {
            GdipDrawLines(self.ptr, pen.0.ptr, points.as_ptr(), N as i32);
        }
    }
    pub fn polygon<const N: usize>(&self, brush: &Brush, points: [(f32, f32); N]) {
        let points = points.map(pt);
        unsafe {
            GdipFillPolygon2(self.ptr, brush.0.ptr, points.as_ptr(), N as i32);
        }
    }
    pub fn outline(&self, pen: &Stroke, b: R, radius: f32) -> Option<()> {
        let path = rounded(b, radius)?;
        unsafe {
            GdipDrawPath(self.ptr, pen.0.ptr, path.ptr);
        }
        Some(())
    }
    pub fn round(&self, brush: &Brush, b: R, radius: f32) -> Option<()> {
        let path = rounded(b, radius)?;
        unsafe {
            GdipFillPath(self.ptr, brush.0.ptr, path.ptr);
        }
        Some(())
    }
    pub fn pill(&self, brush: &Brush, b: R) -> Option<()> {
        self.fill_shape(&Silhouette::pill(b)?, brush);
        Some(())
    }
    /// Submit equal-colour, non-overlapping bars together. No heap object
    /// per tick during a seek or a new volume meter frame.
    pub fn bars(&self, brush: &Brush, rects: impl Iterator<Item = R>) -> Option<()> {
        let mut rects = rects.filter(|b| b.w > 0. && b.h > 0.);
        let Some(first) = rects.next() else {
            return Some(());
        };
        let path = Silhouette::pill(first)?;
        for b in rects {
            path.add_pill(b);
        }
        self.fill_shape(&path, brush);
        Some(())
    }
    pub fn pill_rim(&self, pen: &Stroke, b: R) -> Option<()> {
        let path = Silhouette::pill(b)?;
        unsafe {
            GdipDrawPath(self.ptr, pen.0.ptr, path.0.ptr);
        }
        Some(())
    }
    pub fn fill(&self, brush: &Brush, b: R) {
        unsafe {
            GdipFillRectangle(self.ptr, brush.0.ptr, b.x, b.y, b.w, b.h);
        }
    }
    pub fn ellipse(&self, pen: &Stroke, b: R) {
        unsafe {
            GdipDrawEllipse(self.ptr, pen.0.ptr, b.x, b.y, b.w, b.h);
        }
    }
    pub fn disk(&self, brush: &Brush, b: R) {
        unsafe {
            GdipFillEllipse(self.ptr, brush.0.ptr, b.x, b.y, b.w, b.h);
        }
    }
    pub fn arc(&self, pen: &Stroke, b: R, start: f32, sweep: f32) {
        unsafe {
            GdipDrawArc(self.ptr, pen.0.ptr, b.x, b.y, b.w, b.h, start, sweep);
        }
    }

    pub fn text(&self, caption: impl Label, size: f32, b: R, color: u32, align: i32) {
        self.label(
            caption,
            size,
            b,
            color,
            align,
            Typography::Pill(false, false),
        )
    }
    pub fn strong(&self, caption: impl Label, size: f32, b: R, color: u32, align: i32) {
        self.label(
            caption,
            size,
            b,
            color,
            align,
            Typography::Pill(true, false),
        )
    }
    pub fn digits(&self, caption: impl Label, size: f32, b: R, color: u32, align: i32) {
        self.label(caption, size, b, color, align, Typography::Pill(true, true))
    }
    pub fn number(&self, caption: impl Label, size: f32, b: R, color: u32, align: i32) {
        self.label(
            caption,
            size,
            b,
            color,
            align,
            Typography::Pill(false, true),
        )
    }
    pub fn panel_label(
        &self,
        caption: impl Label,
        size: f32,
        b: R,
        color: u32,
        align: i32,
        bold: bool,
    ) {
        self.label(caption, size, b, color, align, Typography::Panel(bold))
    }
    pub fn device_name(&self, value: Text, size: f32, bounds: R, color: u32) {
        self.label(value, size, bounds, color, NEAR, Typography::Device)
    }
    pub fn panel_filename(&self, value: Text, size: f32, bounds: R, color: u32) {
        self.label(value, size, bounds, color, NEAR, Typography::Filename)
    }
    fn label(
        &self,
        caption: impl Label,
        size: f32,
        b: R,
        color: u32,
        align: i32,
        font: Typography,
    ) {
        let device = matches!(font, Typography::Device);
        let keep_ends = matches!(font, Typography::Filename | Typography::Device);
        let (bold, numeric, panel) = match font {
            Typography::Pill(b, n) => (b, n, false),
            Typography::Panel(b) => (b, false, true),
            Typography::Filename => (true, false, true),
            Typography::Device => (false, false, false),
        };
        if b.w <= 0. || b.h <= 0. || color >> 24 == 0 {
            return;
        }
        caption.render(|ptr, len| {
            let _restore = self.save();
            let scale = if panel { 1. } else { self.scale };
            let x = (b.x * scale).round();
            let shift = match (bold, numeric) {
                (true, true) => 0.55,
                (true, false) => 0.35,
                (false, true) => 3.,
                _ => 0.,
            };
            let rect = if panel {
                RectF {
                    X: b.x,
                    Y: b.y,
                    Width: b.w,
                    Height: b.h,
                }
            } else {
                RectF {
                    X: x,
                    Y: ((b.y - shift) * scale).round(),
                    Width: (b.end() * scale).round() - x,
                    Height: (b.h * scale).round(),
                }
            };
            unsafe {
                if !panel {
                    GdipResetWorldTransform(self.ptr);
                    GdipSetPixelOffsetMode(self.ptr, PixelOffsetModeNone);
                }
                let mut styles = self.styles.borrow_mut();
                let em = if panel { size } else { (size * scale).round() };
                let Some(font) = styles.font(numeric, bold || numeric, em) else {
                    return;
                };
                let Some(fmt) = styles.format(panel, align, keep_ends) else {
                    return;
                };
                if let Some(ink) = Brush::solid(color) {
                    if device && (4..=512).contains(&len) && len as f32 * em * 1.08 > rect.Width {
                        let fits = |s: &[u16]| {
                            let point = RectF {
                                X: 0.,
                                Y: 0.,
                                Width: 0.,
                                Height: 0.,
                            };
                            let mut size = point;
                            GdipMeasureString(
                                self.ptr,
                                s.as_ptr(),
                                s.len() as i32,
                                font,
                                &point,
                                fmt,
                                &mut size,
                                null_mut(),
                                null_mut(),
                            ) == 0
                                && size.Width <= rect.Width - 1.
                        };
                        // The Label contract lends this UTF-16 buffer for
                        // the duration of the synchronous drawing callback.
                        let text = std::slice::from_raw_parts(ptr, len as usize);
                        if !fits(text) {
                            if let Some(short) =
                                fit_model_name(&String::from_utf16_lossy(text), fits)
                            {
                                GdipDrawString(
                                    self.ptr,
                                    short.as_ptr(),
                                    short.len() as i32,
                                    font,
                                    &rect,
                                    fmt,
                                    ink.0.ptr,
                                );
                                return;
                            }
                        }
                    }
                    GdipDrawString(self.ptr, ptr, len, font, &rect, fmt, ink.0.ptr);
                }
            }
        });
    }

    pub fn speaker(
        &self,
        x: f32,
        y: f32,
        muted: bool,
        volume: f32,
        color: u32,
        scale: f32,
    ) -> Option<()> {
        self.translated(x, y, scale, |g| {
            let ink = Brush::solid(color)?;
            g.polygon(
                &ink,
                [
                    (-5.6, -2.),
                    (-2.8, -2.),
                    (0.8, -5.),
                    (0.8, 5.),
                    (-2.8, 2.),
                    (-5.6, 2.),
                ],
            );
            let stroke = Stroke::pen(color, 1.35)?.caps();
            if muted || volume <= 0.005 {
                g.line(&stroke, 2.8, -2.6, 6.6, 2.6);
                g.line(&stroke, 6.6, -2.6, 2.8, 2.6);
            } else {
                g.arc(&stroke, r(-1.4, -3.1, 5.2, 6.2), -52., 104.);
                if volume > 0.48 {
                    g.arc(&stroke, r(-1.4, -5.1, 8.2, 10.2), -52., 104.);
                }
            }
            Some(())
        })
    }
}
pub struct Silhouette(Resource<GpPath>);
impl Silhouette {
    pub fn pill(b: R) -> Option<Self> {
        let path = Resource::new(GdipDeletePath, |out| unsafe {
            GdipCreatePath(FillModeAlternate, out)
        })?;
        let shape = Self(path);
        shape.add_pill(b);
        Some(shape)
    }
    fn add_pill(&self, b: R) {
        let d = b.h.min(b.w);
        let p = self.0.ptr;
        unsafe {
            if b.w == b.h {
                GdipAddPathEllipse(p, b.x, b.y, d, d);
            } else {
                if b.w < b.h {
                    GdipAddPathArc(p, b.x, b.y, d, d, 180., 180.);
                    GdipAddPathArc(p, b.x, b.bottom() - d, d, d, 0., 180.);
                } else {
                    GdipAddPathArc(p, b.x, b.y, d, d, 90., 180.);
                    GdipAddPathArc(p, b.end() - d, b.y, d, d, 270., 180.);
                }
                GdipClosePathFigure(p);
            }
        }
    }
}
#[test]
fn vertical_caps_keep_straight_sides_and_separate_bars() {
    let _gdiplus = crate::desktop::View::new().unwrap();
    let path = Silhouette::pill(r(2., 0., 8., 60.)).unwrap();
    path.add_pill(r(14., 0., 8., 60.));
    path.add_pill(r(32., 24., 48., 8.));
    let inside = |x, y| unsafe {
        let mut visible = 0;
        assert_eq!(
            GdipIsVisiblePathPoint(path.0.ptr, x, y, null_mut(), &mut visible),
            0
        );
        visible != 0
    };
    assert!(inside(2.8, 6.) && inside(2.8, 54.) && inside(14.8, 6.));
    assert!(!inside(2.1, 0.1) && !inside(12., 30.) && !inside(24., 28.));
    assert!(inside(43., 24.7) && inside(70., 31.) && !inside(79.9, 24.1));
}
impl Graphics {
    pub fn transform(&self, from: (f32, f32), scale: (f32, f32), to: (f32, f32)) {
        unsafe {
            GdipTranslateWorldTransform(self.ptr, from.0, from.1, MatrixOrderPrepend);
            GdipScaleWorldTransform(self.ptr, scale.0, scale.1, MatrixOrderPrepend);
            GdipTranslateWorldTransform(self.ptr, to.0, to.1, MatrixOrderPrepend);
        }
    }
    pub fn fill_shape(&self, path: &Silhouette, fill: &Brush) {
        unsafe {
            GdipFillPath(self.ptr, fill.0.ptr, path.0.ptr);
        }
    }
    pub fn inside(&self, path: &Silhouette, draw: impl FnOnce(&Self) -> Option<()>) -> Option<()> {
        let _restore = self.save();
        unsafe {
            GdipSetClipPath(self.ptr, path.0.ptr, CombineModeReplace);
        }
        draw(self)
    }
    pub fn line_gradient(&self, brush: &Brush, b: R, size: f32) -> Option<()> {
        let stroke = Resource::new(GdipDeletePen, |out| unsafe {
            GdipCreatePen2(brush.0.ptr, size, UnitWorld, out)
        })?;
        self.pill_rim(&Stroke(stroke), b)
    }
    pub fn bezier(&self, pen: &Stroke, p: [(f32, f32); 4]) {
        unsafe {
            GdipDrawBezier(
                self.ptr, pen.0.ptr, p[0].0, p[0].1, p[1].0, p[1].1, p[2].0, p[2].1, p[3].0, p[3].1,
            );
        }
    }
    pub fn glow(&self, b: R, center: u32, edge: u32) -> Option<()> {
        self.glow_at(b, b.mid(), center, edge)
    }
    pub(crate) fn glow_at(&self, b: R, origin: (f32, f32), center: u32, edge: u32) -> Option<()> {
        let path = Resource::new(GdipDeletePath, |out| unsafe {
            GdipCreatePath(FillModeAlternate, out)
        })?;
        unsafe {
            GdipAddPathEllipse(path.ptr, b.x, b.y, b.w, b.h);
            let reflection = Resource::new(GdipDeleteBrush, |out| {
                GdipCreatePathGradientFromPath(path.ptr, out.cast())
            })?;
            let mut count = 1;
            GdipSetPathGradientCenterPoint(reflection.ptr.cast(), &pt(origin));
            GdipSetPathGradientCenterColor(reflection.ptr.cast(), center);
            GdipSetPathGradientSurroundColorsWithCount(reflection.ptr.cast(), &edge, &mut count);
            GdipFillPath(self.ptr, reflection.ptr, path.ptr);
        }
        Some(())
    }
}

/// # Safety
/// The output points to a live w-by-h top-down BGRA8 DIB. The background
/// belongs to a different immutable buffer and stays alive through GdipFlush.
pub(crate) unsafe fn copy_layer(
    bg: &crate::panel::Image<'_>,
    w: i32,
    h: i32,
    out: *mut u8,
    cover: bool,
) -> Option<()> {
    const PARGB: i32 = 0x000e200b; // PixelFormat32bppPARGB
    let bitmap = |width: i32, height: i32, pixels: *const u8| {
        Resource::new(GdipDisposeImage, |image| unsafe {
            GdipCreateBitmapFromScan0(width, height, width * 4, PARGB, pixels, image.cast())
        })
    };
    let sw = bg.width as i32;
    let sh = bg.height as i32;
    let photo = bitmap(sw, sh, bg.pixels.as_ptr())?;
    let surface = bitmap(w, h, out)?;
    unsafe {
        let layer = Resource::new(GdipDeleteGraphics, |o| {
            GdipGetImageGraphicsContext(surface.ptr, o)
        })?;
        GdipSetCompositingMode(layer.ptr, CompositingModeSourceCopy);
        GdipSetPixelOffsetMode(layer.ptr, PixelOffsetModeHalf);
        // Only the cached artwork is reduced with a prefilter. Dynamic
        // backgrounds keep the lower-cost path on every animation frame.
        GdipSetInterpolationMode(
            layer.ptr,
            if cover && (sw > w || sh > h) {
                InterpolationModeHighQualityBicubic
            } else {
                InterpolationModeBilinear
            },
        );
        let edge = Resource::new(GdipDisposeImageAttributes, |out| {
            GdipCreateImageAttributes(out)
        })?;
        GdipSetImageAttributesWrapMode(edge.ptr, WrapModeTileFlipXY, 0, 0);
        // A non-square cover must fill the square album mask without
        // distorting circles, type or faces. Wallpapers use the full frame.
        let (crop_w, crop_h) = if cover && w == h {
            (sw.min(sh), sw.min(sh))
        } else {
            (sw, sh)
        };
        if GdipDrawImageRectRectI(
            layer.ptr,
            photo.ptr,
            0,
            0,
            w,
            h,
            (sw - crop_w) / 2,
            (sh - crop_h) / 2,
            crop_w,
            crop_h,
            UnitPixel,
            edge.ptr,
            0,
            null_mut(),
        ) != 0
        {
            return None;
        }
        GdipFlush(layer.ptr, FlushIntentionSync);
    }
    Some(())
}
