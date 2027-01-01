//! Windows-only: a Direct2D DC target over a top-down DIB, DirectWrite layout,
//! and a single screen blit. Bitmap and glyph caches are window-local.
mod artwork;
mod icon_scale;
pub(crate) mod matches;
mod shadow;
mod symbols;
use crate::model::Entry;
use base64::{engine::general_purpose::STANDARD, Engine};
use mori_workspace::markup;
use std::rc::Rc;
use std::{collections::HashMap, ffi::c_void, io::Cursor, path::Path, ptr::null_mut};
use windows::{
    core::{w, Interface},
    Foundation::Numerics::Matrix3x2,
    Win32::{
        Foundation::RECT as WinRect,
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::HDC as WinDC,
        },
    },
};
use windows_sys::Win32::Graphics::Gdi::*;
pub type Color = u32;
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct R {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
pub fn r(x: f32, y: f32, w: f32, h: f32) -> R {
    R { x, y, w, h }
}
impl R {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
    pub fn inset(self, i: f32) -> R {
        r(self.x + i, self.y + i, self.w - 2. * i, self.h - 2. * i)
    }
    pub fn offset(self, x: f32, y: f32) -> R {
        r(self.x + x, self.y + y, self.w, self.h)
    }
    pub fn mid(self) -> (f32, f32) {
        (self.x + self.w / 2., self.y + self.h / 2.)
    }
    /// Preserve the full width of wide captures. Very tall screenshots
    /// start at the top rather than showing a strip from their middle.
    pub(crate) fn thumbnail(self, w: u32, h: u32) -> (R, R) {
        let (w, h) = (w.max(1) as f32, h.max(1) as f32);
        let (sx, sy) = (self.w / w, self.h / h);
        let tall = h > w * 2.4;
        let scale = if tall {
            (self.h.min(self.w) * 0.76 / w).max(sy)
        } else if sx.max(sy) > 1.48 * sx.min(sy) {
            sx.min(sy)
        } else {
            sx.max(sy)
        };
        let (dw, dh) = (scale * w, scale * h);
        let (cx, cy) = self.mid();
        let place = r(
            cx - dw / 2.,
            if tall { self.y } else { cy - dh / 2. },
            dw,
            dh,
        );
        let visible = r(
            self.x.max(place.x),
            self.y.max(place.y),
            dw.min(self.w),
            dh.min(self.h),
        );
        (visible, place)
    }
    pub(crate) fn d2d(self) -> D2D_RECT_F {
        D2D_RECT_F {
            left: self.x,
            top: self.y,
            right: self.x + self.w,
            bottom: self.y + self.h,
        }
    }
}
pub fn blend(a: u32, b: u32, t: f32) -> u32 {
    let f = |n: u32| {
        let x = ((a >> n) & 255) as f32;
        let y = ((b >> n) & 255) as f32;
        (x + (y - x) * t).clamp(0., 255.).round() as u32
    };
    f(16) << 16 | f(8) << 8 | f(0)
}
pub(crate) fn color(c: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (c >> 16 & 255) as f32 / 255.,
        g: (c >> 8 & 255) as f32 / 255.,
        b: (c & 255) as f32 / 255.,
        a,
    }
}
#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub bg: Color,
    pub ink: Color,
    pub muted: Color,
    pub sub: Color,
    pub accent: Color,
    pub blue: Color,
    pub soft: Color,
    pub selected: Color,
    pub line: Color,
    pub red: Color,
}
impl Palette {
    pub fn new(dark: bool) -> Self {
        if dark {
            Self {
                dark,
                bg: 0x111114,
                ink: 0xf4f4f6,
                muted: 0x9e9ea8,
                sub: blend(0x9e9ea8, 0xf4f4f6, 0.18),
                accent: 0x2d68df,
                blue: 0x6da3ff,
                soft: 0x18181d,
                selected: 0x182338,
                line: 0x242429,
                red: 0xff9696,
            }
        } else {
            Self {
                dark,
                bg: 0xffffff,
                ink: 0x1d2a42,
                muted: 0x58657a,
                sub: blend(0x58657a, 0x1d2a42, 0.18),
                accent: 0x2d68df,
                blue: 0x2459bd,
                soft: 0xe8eef6,
                selected: 0xe6efff,
                line: 0xdce3ee,
                red: 0xb73545,
            }
        }
    }
}
pub(crate) struct Buffer {
    pub(crate) dc: HDC,
    pixels: *mut u8,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    w: i32,
    h: i32,
}
impl Buffer {
    #[cfg(test)]
    pub(crate) fn fixture_frame(&mut self, name: &str) {
        let Some(directory) = std::env::var_os("MORI_DESKTOP_TEST_FRAMES") else {
            return;
        };
        let file = std::fs::File::create(std::path::PathBuf::from(directory).join(name)).unwrap();
        let mut png = png::Encoder::new(file, self.w as u32, self.h as u32);
        png.set_color(png::ColorType::Rgb);
        png.set_depth(png::BitDepth::Eight);
        let rgb: Vec<u8> = self
            .pixels()
            .chunks_exact(4)
            .flat_map(|p| [p[2], p[1], p[0]])
            .collect();
        png.write_header().unwrap().write_image_data(&rgb).unwrap();
    }
    pub(crate) fn pixels(&mut self) -> &mut [u8] {
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts_mut(self.pixels, self.w as usize * self.h as usize * 4)
        }
    }
    pub(crate) unsafe fn alloc(w: i32, h: i32) -> Result<Self, String> {
        let dc = CreateCompatibleDC(null_mut());
        if dc.is_null() {
            return Err("CreateCompatibleDC".into());
        }
        let mut b: BITMAPINFO = std::mem::zeroed();
        b.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut pixels: *mut c_void = null_mut();
        let bitmap = CreateDIBSection(dc, &b, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
        if bitmap.is_null() || pixels.is_null() {
            DeleteDC(dc);
            return Err("CreateDIBSection".into());
        }
        let old = SelectObject(dc, bitmap);
        Ok(Self {
            dc,
            bitmap,
            pixels: pixels.cast(),
            old,
            w,
            h,
        })
    }
}
impl Drop for Buffer {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}
// Same single-line metrics as LumaType.lineHeight on the Windows host.
// Keep the text origin used by caret/selection hit tests in sync with paint.
fn line_height(size: f32) -> f32 {
    match size {
        12. => 16.,
        13. => 18.,
        14. | 15. => 20.,
        16. | 17. => 22.,
        18. => 24.,
        20. => 25.,
        24. => 30.,
        _ => size * 1.3,
    }
}

// DirectWrite uses the shared factory on this UI thread. Reuse the
// immutable font set while a window still owns it. A weak handle cannot
// keep a mapping alive after all surfaces (or a fixture) have closed.
fn typeface(factory: &IDWriteFactory, root: &Path) -> Option<Rc<IDWriteFontCollection>> {
    use std::{cell::RefCell, path::PathBuf, rc::Weak};
    thread_local! {
        static FACES: RefCell<(PathBuf,Weak<IDWriteFontCollection>)> = RefCell::default();
    }
    if let Some(existing) = FACES.with(|slot| {
        let (path, weak) = &*slot.borrow();
        if path == root {
            weak.upgrade()
        } else {
            None
        }
    }) {
        return Some(existing);
    }
    let fresh = Rc::new(load_typeface(factory, root)?);
    FACES.with(|slot| *slot.borrow_mut() = (root.to_path_buf(), Rc::downgrade(&fresh)));
    Some(fresh)
}
fn load_typeface(factory: &IDWriteFactory, root: &Path) -> Option<IDWriteFontCollection> {
    unsafe {
        let f: IDWriteFactory5 = factory.cast().ok()?;
        let builder = f.CreateFontSetBuilder().ok()?;
        for weight in [400, 500, 600] {
            let file = root.join(format!("NotoSansSC-{weight}.ttf"));
            let path = windows::core::HSTRING::from(file.as_os_str());
            let font = f.CreateFontFileReference(&path, None).ok()?;
            builder.AddFontFile(&font).ok()?;
        }
        let set = builder.CreateFontSet().ok()?;
        f.CreateFontCollectionFromFontSet(&set).ok()?.cast().ok()
    }
}
fn rgba(data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    bounded_rgba(data, 1024, 1024)
}
fn bounded_rgba(data: &[u8], width: u32, height: u32) -> Option<(u32, u32, Vec<u8>)> {
    let mut decoder = png::Decoder::new(Cursor::new(data));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    if reader.info().width > width || reader.info().height > height {
        return None;
    }
    let mut bytes = vec![0; reader.output_buffer_size()];
    let meta = reader.next_frame(&mut bytes).ok()?;
    let px = match meta.color_type {
        png::ColorType::Rgba => bytes,
        png::ColorType::Rgb => bytes
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        _ => return None,
    };
    Some((meta.width, meta.height, px))
}
fn premultiply(pixels: &mut [u8], tint: Option<u32>) {
    for px in pixels.chunks_exact_mut(4) {
        let a = px[3] as u32;
        if let Some(c) = tint {
            px[0] = (c >> 16) as u8;
            px[1] = (c >> 8) as u8;
            px[2] = c as u8
        }
        px.swap(0, 2);
        for x in &mut px[..3] {
            *x = (((*x as u32) * a + 127) / 255) as u8;
        }
    }
}
#[derive(PartialEq, Eq, Hash, Clone, Copy)]
pub(crate) enum PrivateView {
    Clipboard,
    Note,
    Script,
}

#[derive(PartialEq, Eq, Hash, Clone, Copy)]
enum TextStyle {
    Plain,
    Heading,
    Code,
    Record,
    Bilingual,
    Task { accent: u32, muted: u32, done: bool },
    Document(bool),
    Private(PrivateView),
}
#[derive(PartialEq, Eq, Hash, Clone)]
struct TextKey<'a> {
    txt: std::borrow::Cow<'a, str>,
    size: u16,
    weight: i32,
    width: i32,
    lines: u8,
    center: bool,
    style: TextStyle,
}
#[derive(Clone)]
struct TextLayout {
    layout: IDWriteTextLayout,
    width: f32,
    height: f32,
    baseline: f32,
    line_height: f32,
    projection: Option<Rc<markup::Text>>,
    trimmed: bool,
}
#[derive(Clone)]
pub(crate) struct DocumentText {
    layout: IDWriteTextLayout,
    pub height: f32,
}
impl DocumentText {
    pub fn offset(&self, x: f32, y: f32) -> usize {
        let (mut trailing, mut inside, mut hit) = Default::default();
        if unsafe {
            self.layout
                .HitTestPoint(x, y, &mut trailing, &mut inside, &mut hit)
        }
        .is_err()
        {
            return 0;
        }
        hit.textPosition as usize
            + if trailing.as_bool() {
                hit.length as usize
            } else {
                0
            }
    }
}
#[derive(Clone, Copy)]
pub(crate) struct TaskInk {
    pub body: u32,
    pub muted: u32,
    pub accent: u32,
    pub done: bool,
}
pub(crate) struct TaskLine {
    area: R,
    top: f32,
    text: TextLayout,
}
impl TaskLine {
    pub fn height(&self) -> f32 {
        self.area.h
    }
    // Use the exact shaped clusters we drew rather than guessing by glyph width.
    pub fn hit(&self, x: f32, y: f32) -> Option<(usize, Option<std::ops::Range<usize>>)> {
        if !self.area.contains(x, y) {
            return None;
        }
        let (mut trailing, mut inside, mut hit) = Default::default();
        unsafe {
            self.text
                .layout
                .HitTestPoint(
                    x - self.area.x,
                    y - self.top,
                    &mut trailing,
                    &mut inside,
                    &mut hit,
                )
                .ok()?;
        }
        let pos = hit.textPosition as usize;
        let at = pos
            + if trailing.as_bool() {
                hit.length as usize
            } else {
                0
            };
        let Some(ref projection) = self.text.projection else {
            return Some((at, None));
        };
        let url = if inside.as_bool() && !hit.isTrimmed.as_bool() {
            projection
                .spans
                .iter()
                .find(|span| span.range.contains(&pos))
                .and_then(|span| span.url.clone())
        } else {
            None
        };
        Some((projection.source_offset(at), url))
    }
}
enum Surface {
    Memory(Buffer),
    Window(ID2D1HwndRenderTarget),
}
// Cache lookups borrow the label for this draw only. Evict a cold group
// on overflow instead of reshaping every visible label/icon next frame.
struct Painted<T> {
    value: T,
    last: std::cell::Cell<u32>,
}
impl<T: Clone> Painted<T> {
    fn read(&self, clock: u32) -> T {
        self.last.set(clock);
        self.value.clone()
    }
}
fn cache_draw<K: std::hash::Hash + Eq, T>(
    map: &mut HashMap<K, Painted<T>>,
    max: usize,
    clock: u32,
    key: K,
    value: T,
) {
    if map.len() >= max {
        let keep = (max * 3 / 4) as u32;
        map.retain(|_, entry| clock.wrapping_sub(entry.last.get()) < keep);
    }
    map.insert(
        key,
        Painted {
            value,
            last: std::cell::Cell::new(clock),
        },
    );
}
type IconKey<'a> = (
    std::borrow::Cow<'a, str>,
    Option<u32>,
    bool,
    u32,
    Option<icon_scale::Footprint>,
);

pub struct Canvas {
    pub(crate) target: ID2D1RenderTarget,
    pub(crate) brush: ID2D1SolidColorBrush,
    pub(crate) write: IDWriteFactory,
    pub(crate) fonts: Option<Rc<IDWriteFontCollection>>,
    text_cache: HashMap<TextKey<'static>, Painted<TextLayout>>,
    text_use: u32,
    image_use: u32,
    // Only the main workspace sets this. Overlay, launcher and bitmap
    // surfaces already supply their own logical font sizes.
    text_scale: f32,
    scale: f32,
    images: HashMap<IconKey<'static>, Painted<ID2D1Bitmap>>,
    symbols: symbols::Symbols,
    shadows: shadow::Shadows,
    light_marks: std::cell::Cell<bool>,
    background_image: Option<ID2D1Bitmap>,
    menu_layer: Option<ID2D1Layer>,
    surface: Surface,
    resolved: Option<Box<Buffer>>,
}
impl Canvas {
    pub fn new(w: i32, h: i32, scale: f32, fonts: &Path) -> Result<Self, String> {
        unsafe {
            let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
                .map_err(|e| e.to_string())?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: Self::format(),
                dpiX: 96. * scale,
                dpiY: 96. * scale,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let target = factory
                .CreateDCRenderTarget(&props)
                .map_err(|e| e.to_string())?;
            let buf = Buffer::alloc(w, h)?;
            target
                .BindDC(
                    WinDC(buf.dc),
                    &WinRect {
                        left: 0,
                        top: 0,
                        right: w,
                        bottom: h,
                    },
                )
                .map_err(|e| e.to_string())?;
            Self::from_target(
                target.cast().map_err(|e| e.to_string())?,
                Surface::Memory(buf),
                scale,
                fonts,
            )
        }
    }
    /// Small popups have tightly packed icons on dark backgrounds. Keep input
    /// coordinates and editor DCs at display resolution, and resolve the whole
    /// frame just once. Large/high-DPI surfaces keep the native Direct2D path.
    pub(crate) fn panel(w: i32, h: i32, scale: f32, fonts: &Path) -> Result<Self, String> {
        if scale < 1.75 && w > 0 && h > 0 && w <= 2048 && h <= 2048 && w * h <= 384 * 1024 {
            if let Ok(mut canvas) = Self::new(w * 2, h * 2, scale * 2., fonts) {
                if let Ok(buffer) = unsafe { Buffer::alloc(w, h) } {
                    canvas.resolved = Some(Box::new(buffer));
                    return Ok(canvas);
                }
            }
        }
        Self::new(w, h, scale, fonts)
    }
    fn display(&self) -> Option<&Buffer> {
        self.resolved.as_deref().or_else(|| match &self.surface {
            Surface::Memory(b) => Some(b),
            Surface::Window(_) => None,
        })
    }
    fn display_scale(&self) -> f32 {
        if self.resolved.is_some() {
            self.scale * 0.5
        } else {
            self.scale
        }
    }
    // Paint the main window directly. Smaller layered windows keep their
    // premultiplied DIBs for UpdateLayeredWindow.
    pub(crate) unsafe fn window(
        hwnd: windows_sys::Win32::Foundation::HWND,
        w: u32,
        h: u32,
        scale: f32,
        fonts: &Path,
    ) -> Result<Self, String> {
        Self::window_target(hwnd, w, h, scale, fonts, false)
    }
    pub(crate) unsafe fn window_target(
        hwnd: windows_sys::Win32::Foundation::HWND,
        w: u32,
        h: u32,
        scale: f32,
        fonts: &Path,
        light: bool,
    ) -> Result<Self, String> {
        let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)
            .map_err(|e| e.to_string())?;
        let props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd: windows::Win32::Foundation::HWND(hwnd),
            pixelSize: D2D_SIZE_U {
                width: w,
                height: h,
            },
            ..Default::default()
        };
        // Both paths use the same Direct2D HWND renderer, brush pipeline,
        // DirectWrite settings and presentation flags. Avoid creating the
        // full GPU device for a small, mostly static workspace.
        let automatic =
            || factory.CreateHwndRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES::default(), &props);
        let target = if light {
            let cpu = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                ..Default::default()
            };
            factory
                .CreateHwndRenderTarget(&cpu, &props)
                .or_else(|_| automatic())
        } else {
            automatic()
        }
        .map_err(|e| e.to_string())?;
        Self::from_target(
            target.cast().map_err(|e| e.to_string())?,
            Surface::Window(target),
            scale,
            fonts,
        )
    }
    pub(crate) fn resize_window(&mut self, w: u32, h: u32, scale: f32) -> bool {
        let Surface::Window(t) = &self.surface else {
            return false;
        };
        unsafe {
            let size = t.GetPixelSize();
            if (size.width != w || size.height != h)
                && t.Resize(&D2D_SIZE_U {
                    width: w,
                    height: h,
                })
                .is_err()
            {
                return false;
            }
            if self.scale != scale {
                self.scale = scale;
                t.SetDpi(96. * scale, 96. * scale);
            }
        }
        true
    }
    fn from_target(
        target: ID2D1RenderTarget,
        surface: Surface,
        scale: f32,
        fonts: &Path,
    ) -> Result<Self, String> {
        unsafe {
            target.SetDpi(96. * scale, 96. * scale);
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = target
                .CreateSolidColorBrush(&color(0, 1.), None)
                .map_err(|e| e.to_string())?;
            let write: IDWriteFactory =
                DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).map_err(|e| e.to_string())?;
            // Grayscale masks also work on translucent popups. Preserve
            // fractional stroke coverage instead of grid-fitting small CJK.
            if let Ok(params) = write.cast::<IDWriteFactory2>().and_then(|f| {
                f.CreateCustomRenderingParams(
                    2.2,
                    0.,
                    // Give fine grayscale strokes a little more ink on both
                    // themes, without RGB fringing on translucent surfaces.
                    0.16,
                    0.,
                    DWRITE_PIXEL_GEOMETRY_FLAT,
                    DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
                    DWRITE_GRID_FIT_MODE_DISABLED,
                )
            }) {
                target.SetTextRenderingParams(&params);
            }
            let fonts = typeface(&write, fonts);
            Ok(Self {
                target,
                brush,
                write,
                fonts,
                scale,
                text_cache: HashMap::new(),
                text_use: 0,
                image_use: 0,
                text_scale: 1.,
                images: HashMap::new(),
                symbols: symbols::Symbols::default(),
                shadows: shadow::Shadows::default(),
                light_marks: std::cell::Cell::new(false),
                background_image: None,
                menu_layer: None,
                surface,
                resolved: None,
            })
        }
    }
    fn format() -> D2D1_PIXEL_FORMAT {
        D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        }
    }
    pub(crate) fn target_scale(&self) -> f32 {
        self.scale
    }
    pub fn size(&self) -> (i32, i32) {
        if let Some(out) = &self.resolved {
            return (out.w, out.h);
        }
        match &self.surface {
            Surface::Memory(b) => (b.w, b.h),
            Surface::Window(t) => {
                let s = unsafe { t.GetPixelSize() };
                (s.width as i32, s.height as i32)
            }
        }
    }
    pub fn dc(&self) -> HDC {
        self.display().map_or(null_mut(), |b| b.dc)
    }
    pub fn clear_cache(&mut self) {
        self.text_cache.clear();
        self.menu_layer = None;
    }
    pub fn invalidate_icons(&mut self) {
        self.images.clear();
    }
    #[cfg(test)]
    pub(crate) fn neutral_frame(&mut self) -> bool {
        let Surface::Memory(buffer) = &mut self.surface else {
            return false;
        };
        let image = buffer.pixels();
        let bg = &image[..4];
        self.text_cache.is_empty()
            && self.images.is_empty()
            && self.background_image.is_none()
            && image.chunks_exact(4).all(|pixel| pixel == bg)
    }

    /// A launcher may lend its window-independent DIB to a new HWND. No
    /// text layout, external icon or application pixel survives the handoff.
    pub(crate) fn neutralize(&mut self, col: u32) -> bool {
        if !matches!(self.surface, Surface::Memory(_)) {
            return false;
        }
        self.clear_cache();
        self.invalidate_icons();
        self.background_image = None;
        self.start(col);
        self.finish()
    }
    pub fn erase(&mut self, col: u32) {
        self.clear_cache();
        self.start(col);
        let _ = self.finish();
    }
    pub fn begin_popup(&mut self, b: R, opacity: f32, origin: (f32, f32)) -> bool {
        if opacity >= 1. {
            return false;
        }
        unsafe {
            if self.menu_layer.is_none() {
                self.menu_layer = self.target.CreateLayer(None).ok();
            }
            let Some(layer) = &self.menu_layer else {
                return false;
            };
            let unit = Matrix3x2 {
                M11: 1.,
                M22: 1.,
                ..Default::default()
            };
            let params = D2D1_LAYER_PARAMETERS {
                contentBounds: b.inset(-30.).d2d(),
                opacity,
                maskTransform: unit,
                ..Default::default()
            };
            self.target.PushLayer(&params, layer);
            // Keep the visible edge within two DIPs of its live hit target
            // even when a long menu opens above the pointer.
            let shrink = (0.04 * (1. - opacity)).min(2. / b.w.max(b.h).max(1.));
            self.target.SetTransform(&Matrix3x2 {
                M11: 1. - shrink,
                M22: 1. - shrink,
                M31: shrink * origin.0,
                M32: shrink * origin.1,
                ..Default::default()
            });
        }
        true
    }
    /// Native EDIT windows and pointer hit areas keep their final bounds.
    /// Only the drawn surface participates in the opacity transition.
    pub fn begin_fade(&mut self, b: R, opacity: f32) -> bool {
        if !self.begin_popup(b, opacity, b.mid()) {
            return false;
        }
        unsafe {
            self.target.SetTransform(&Matrix3x2 {
                M11: 1.,
                M22: 1.,
                ..Default::default()
            })
        }
        true
    }
    pub fn end_popup(&self) {
        unsafe {
            self.target.SetTransform(&Matrix3x2 {
                M11: 1.,
                M22: 1.,
                ..Default::default()
            });
            self.target.PopLayer();
        }
    }
    fn environment_mark(&self, x: f32, y: f32, size: f32, name: &str) {
        let palette = [
            (0x56b0ff, 0x3154d9),
            (0x43cca7, 0x087c80),
            (0xb395ff, 0x6d41cf),
            (0xffab65, 0xde5447),
        ];
        let i = name.chars().fold(0usize, |sum, c| sum + c as usize) % palette.len();
        let (a, b) = palette[i];
        let box_ = r(x - size / 2., y - size / 2., size, size);
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.,
                color: color(a, 1.),
            },
            D2D1_GRADIENT_STOP {
                position: 1.,
                color: color(b, 1.),
            },
        ];
        unsafe {
            let gradient = self
                .target
                .CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                .and_then(|stops| {
                    self.target.CreateLinearGradientBrush(
                        &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                            startPoint: D2D_POINT_2F {
                                x: box_.x,
                                y: box_.y,
                            },
                            endPoint: D2D_POINT_2F {
                                x: box_.x + size,
                                y: box_.y + size,
                            },
                        },
                        None,
                        &stops,
                    )
                });
            if let Ok(brush) = gradient {
                self.target.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: box_.d2d(),
                        radiusX: size * 0.24,
                        radiusY: size * 0.24,
                    },
                    &brush,
                );
            } else {
                self.round(box_, size * 0.24, a)
            }
        }
    }
    /// Upload during the source lease. A null frame clears the previous
    /// image. Existing storage is reused when the panel stays the same size.
    /// # Safety
    /// The compositor must keep the frame and its pixels alive for this call.
    pub(crate) unsafe fn background(&mut self, raw: *const mori_island::panel::Frame) -> bool {
        let Some(image) = (unsafe { mori_island::panel::Frame::read(raw) }) else {
            self.background_image = None;
            return false;
        };
        if let Some(existing) = &self.background_image {
            let size = unsafe { existing.GetPixelSize() };
            if size.width == image.width
                && size.height == image.height
                && unsafe {
                    existing.CopyFromMemory(None, image.pixels.as_ptr().cast(), image.width * 4)
                }
                .is_ok()
            {
                return true;
            }
        }
        self.background_image = self.bitmap(image.width, image.height, image.pixels);
        self.background_image.is_some()
    }
    pub(crate) fn paint_background(&self, rect: R, opacity: f32) -> bool {
        let Some(image) = &self.background_image else {
            return false;
        };
        unsafe {
            self.target.DrawBitmap(
                image,
                Some(&rect.d2d()),
                opacity.clamp(0., 1.),
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            )
        }
        true
    }
    /// Draw premultiplied pixels directly into the off-screen DIB. A
    /// transparent clear preserves partial coverage at rounded corners.
    pub(crate) fn start_transparent(&self) {
        self.light_marks.set(false);
        unsafe {
            self.target.BeginDraw();
            self.target.Clear(Some(&color(0, 0.)));
        }
    }
    pub(crate) unsafe fn composite(
        &self,
        dc: HDC,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    ) -> bool {
        let Some(image) = self.display() else {
            return false;
        };
        if width < 1 || height < 1 || width > image.w || height > image.h {
            return false;
        }
        GdiAlphaBlend(
            dc,
            x,
            y,
            width,
            height,
            image.dc,
            0,
            0,
            width,
            height,
            BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            },
        ) != 0
    }
    pub fn start(&self, c: Color) {
        // Workspace and island keep separate targets. Match each canvas'
        // base surface, also when Windows changes brightness at runtime.
        self.light_marks.set(((c >> 8) & 255) >= 128);
        unsafe {
            self.target.BeginDraw();
            self.target.Clear(Some(&color(c, 1.)));
        }
    }
    pub fn finish(&self) -> bool {
        if unsafe { self.target.EndDraw(None, None) }.is_err() {
            return false;
        }
        if let (Some(out), Surface::Memory(src)) = (&self.resolved, &self.surface) {
            // EndDraw followed by GdiFlush completes D2D and any outstanding
            // BitBlt before the two private, non-overlapping DIBs are mapped.
            unsafe {
                GdiFlush();
                let output = std::slice::from_raw_parts_mut(
                    out.pixels.cast::<u32>(),
                    (out.w * out.h) as usize,
                );
                let input =
                    std::slice::from_raw_parts(src.pixels.cast::<u32>(), (src.w * src.h) as usize);
                return mori_island::resolve_2x(output, input, out.w as usize);
            }
        }
        true
    }
    pub fn blit(&self, dc: HDC) {
        unsafe {
            if let Some(b) = self.display() {
                BitBlt(dc, 0, 0, b.w, b.h, b.dc, 0, 0, SRCCOPY);
            }
        }
    }
    pub(crate) fn stroke(&self, start: (f32, f32), end: (f32, f32), width: f32, ink: u32) {
        self.stroke_alpha(start, end, width, ink, 1.)
    }
    pub(crate) fn stroke_alpha(
        &self,
        start: (f32, f32),
        end: (f32, f32),
        width: f32,
        ink: u32,
        alpha: f32,
    ) {
        let pt = |(x, y)| D2D_POINT_2F { x, y };
        unsafe {
            self.brush.SetColor(&color(ink, alpha));
            self.target
                .DrawLine(pt(start), pt(end), &self.brush, width, None);
        }
    }
    pub(crate) fn outline(&self, b: R, oval: bool, width: f32, ink: u32) {
        unsafe {
            self.brush.SetColor(&color(ink, 1.));
            if oval {
                let (x, y) = b.mid();
                self.target.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: D2D_POINT_2F { x, y },
                        radiusX: b.w / 2.,
                        radiusY: b.h / 2.,
                    },
                    &self.brush,
                    width,
                    None,
                )
            } else {
                self.target
                    .DrawRectangle(&b.d2d(), &self.brush, width, None)
            }
        }
    }
    pub(crate) fn progress_arc(&self, x: f32, y: f32, fraction: f32, ink: u32) {
        self.ring_arc(x, y, 6.3, 2.4, fraction, ink);
    }
    pub(crate) fn ring_arc(&self, x: f32, y: f32, radius: f32, stroke: f32, fraction: f32, ink: u32) {
        if fraction <= 0. {
            return;
        }
        if fraction >= 1. {
            self.outline(
                r(x - radius, y - radius, 2. * radius, 2. * radius),
                true,
                stroke,
                ink,
            );
            return;
        }
        let angle = std::f32::consts::TAU * fraction;
        let start = D2D_POINT_2F { x, y: y - radius };
        let end = D2D_POINT_2F {
            x: x + radius * angle.sin(),
            y: y - radius * angle.cos(),
        };
        unsafe {
            let Ok(path) = self
                .target
                .GetFactory()
                .and_then(|factory| factory.CreatePathGeometry())
            else {
                return;
            };
            let Ok(sink) = path.Open() else { return };
            sink.BeginFigure(start, D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: end,
                size: D2D_SIZE_F {
                    width: radius,
                    height: radius,
                },
                rotationAngle: 0.,
                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                arcSize: if fraction > 0.5 {
                    D2D1_ARC_SIZE_LARGE
                } else {
                    D2D1_ARC_SIZE_SMALL
                },
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            if sink.Close().is_err() {
                return;
            }
            self.brush.SetColor(&color(ink, 1.));
            self.target.DrawGeometry(&path, &self.brush, stroke, None);
            for point in [start, end] {
                self.target.FillEllipse(
                    &D2D1_ELLIPSE {
                        point,
                        radiusX: stroke * 0.5,
                        radiusY: stroke * 0.5,
                    },
                    &self.brush,
                );
            }
        }
    }
    pub(crate) fn snapshot(&mut self) -> Option<&mut [u8]> {
        if let Some(out) = &mut self.resolved {
            return Some(out.pixels());
        }
        if let Surface::Memory(b) = &mut self.surface {
            Some(b.pixels())
        } else {
            None
        }
    }
    pub fn rect(&self, b: R, c: u32) {
        self.round_a(b, 0., c, 1.)
    }
    pub fn round(&self, b: R, rad: f32, c: u32) {
        self.round_a(b, rad, c, 1.)
    }
    pub fn round_a(&self, b: R, rad: f32, c: Color, a: f32) {
        if b.w <= 0. || b.h <= 0. {
            return;
        }
        unsafe {
            self.brush.SetColor(&color(c, a));
            if rad <= 0. {
                self.target.FillRectangle(&b.d2d(), &self.brush)
            } else {
                self.target.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: b.d2d(),
                        radiusX: rad,
                        radiusY: rad,
                    },
                    &self.brush,
                )
            }
        }
    }
    /// Keep a divider on full physical rows. Match integrated coverage at
    /// fractional DPI without rounding the surrounding controls.
    pub(crate) fn separator(&self, b: R, ink: Color, alpha: f32) {
        if b.h <= 0. || b.w <= 0. {
            return;
        }
        let physical = b.h * self.scale;
        let h = physical.round().max(1.);
        let y = ((b.y + b.h * 0.5) * self.scale - h * 0.5).round();
        self.round_a(
            r(b.x, y / self.scale, b.w, h / self.scale),
            0.,
            ink,
            (alpha * physical / h).min(1.),
        );
    }
    /// Hairline borders use one logical pixel and a variable opacity.
    pub fn rim(&self, b: R, radius: f32, ink: Color, opacity: f32) {
        self.border(b, radius, ink, 1., opacity)
    }
    /// Keep the outside contour fixed at every thickness and DPI. Passing a
    /// thickness as brush alpha used to silently lose the fractional stroke.
    pub(crate) fn stroke_round(&self, b: R, radius: f32, ink: Color, width: f32) {
        self.border(b, radius, ink, width, 1.)
    }
    fn border(&self, b: R, radius: f32, ink: Color, width: f32, opacity: f32) {
        if b.w <= 0. || b.h <= 0. || width <= 0. || opacity <= 0. {
            return;
        }
        let width = width.min(b.w).min(b.h);
        let inset = width * 0.5;
        let radius = (radius - inset).max(0.);
        unsafe {
            self.brush.SetColor(&color(ink, opacity.min(1.)));
            self.target.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: b.inset(inset).d2d(),
                    radiusX: radius,
                    radiusY: radius,
                },
                &self.brush,
                width,
                None,
            );
        }
    }
    pub fn clip(&self, b: R) {
        unsafe {
            self.target
                .PushAxisAlignedClip(&b.d2d(), D2D1_ANTIALIAS_MODE_ALIASED)
        }
    }
    pub fn pop(&self) {
        unsafe {
            self.target.PopAxisAlignedClip();
        }
    }
    pub(crate) fn text_scale(&self) -> f32 {
        self.text_scale
    }

    pub(crate) fn set_text_scale(&mut self, factor: f32) {
        let factor = factor.clamp(1., 2.25);
        if self.text_scale != factor {
            self.text_cache.clear();
            self.text_scale = factor;
        }
    }

    fn shape(
        &mut self,
        text: &str,
        b: R,
        size: f32,
        weight: i32,
        center: bool,
        lines: u8,
    ) -> Option<TextLayout> {
        self.styled_shape(text, b, size, weight, center, lines, TextStyle::Plain)
    }
    fn styled_shape(
        &mut self,
        text: &str,
        b: R,
        size: f32,
        weight: i32,
        center: bool,
        lines: u8,
        style: TextStyle,
    ) -> Option<TextLayout> {
        let width = b.w.max(1.);
        let transient = matches!(style, TextStyle::Private(_));
        let mono = matches!(
            style,
            TextStyle::Code | TextStyle::Private(PrivateView::Script)
        );
        let logical = size;
        let size = logical * self.text_scale;
        let k = TextKey {
            // Most frames reuse every visible label. Borrow while looking up;
            // allocate an owned key only when installing a public layout.
            txt: std::borrow::Cow::Borrowed(text),
            size: (size * 64.) as u16,
            weight,
            width: (width * 16.) as i32,
            lines,
            center,
            style,
        };
        if !transient {
            self.text_use = self.text_use.wrapping_add(1);
            let cache: &HashMap<TextKey<'_>, Painted<TextLayout>> = &self.text_cache;
            if let Some(t) = cache.get(&k) {
                return Some(t.read(self.text_use));
            }
        }
        let (task_accent, document) = match style {
            TextStyle::Task { accent, .. } => (Some(accent), None),
            TextStyle::Document(right) => (None, Some(right)),
            TextStyle::Bilingual => (None, Some(false)),
            _ => (None, None),
        };
        let paragraph = task_accent.is_some()
            || document.is_some()
            || style == TextStyle::Private(PrivateView::Clipboard);
        let limit = if transient {
            65536
        } else if paragraph {
            16384
        } else {
            8192
        };
        let projection = task_accent
            .filter(|_| text.contains(['*', '_', '\u{60}', '[', '#', '>', '-']))
            .map(|_| Rc::new(markup::parse(text)));
        let raw;
        let encoded = if let Some(value) = projection.as_ref() {
            let mut end = value.units.len().min(limit);
            if value
                .units
                .get(end)
                .is_some_and(|u| (0xdc00..=0xdfff).contains(u))
            {
                end = end.saturating_sub(1);
            }
            &value.units[..end]
        } else {
            raw = zeroize::Zeroizing::new(text.encode_utf16().take(limit).collect::<Vec<_>>());
            // A limit in UTF-16 units can split an emoji or a supplementary
            // ideograph. Never feed an isolated high surrogate to DirectWrite.
            let end =
                raw.len() - usize::from(raw.last().is_some_and(|c| (0xd800..=0xdbff).contains(c)));
            &raw[..end]
        };
        unsafe {
            let fmt = self
                .write
                .CreateTextFormat(
                    if mono { w!("Consolas") } else { w!("Segoe UI") },
                    None,
                    // Segoe UI has Regular and Semibold here. DirectWrite
                    // resolves a requested Medium to Semibold, while +200
                    // uses Regular for digits and Latin at this weight.
                    DWRITE_FONT_WEIGHT(if weight == 500 { 400 } else { weight }),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("zh-CN"),
                )
                .ok()?;
            let line_height = if style == TextStyle::Bilingual {
                size * 1.55
            } else if mono && lines > 1 {
                size * 1.42
            } else if task_accent.is_some() || transient || style == TextStyle::Record {
                (line_height(logical) * self.text_scale).round()
            } else if document.is_some() {
                size * 1.4
            } else if lines > 1 {
                size * 1.16
            } else {
                let h = line_height(logical) * self.text_scale;
                if self.text_scale == 1. {
                    h
                } else {
                    h.round()
                }
            };
            let _ = fmt.SetWordWrapping(if paragraph || lines > 1 {
                DWRITE_WORD_WRAPPING_WRAP
            } else {
                DWRITE_WORD_WRAPPING_NO_WRAP
            });
            // Match the baseline of the font used for each run. At 14 DIP
            // the Noto line is 16.10 DIP above the baseline, whereas a
            // Segoe-only run is 15.80. Position the baseline in device
            // pixels; never round the hit box or the glyph advances.
            let cjk = |ch: u16| matches!(ch,0x3000..=0x9fff | 0xf900..=0xfaff | 0xff00..=0xffef);
            let has_cjk = encoded.iter().copied().any(cjk);
            let offset = if has_cjk {
                0.436
            } else if mono {
                0.3345
            } else {
                0.4140625
            };
            let baseline = line_height * 0.5 + size * offset;
            let _ = fmt.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line_height, baseline);
            let _ = fmt.SetTextAlignment(if document == Some(true) {
                DWRITE_TEXT_ALIGNMENT_TRAILING
            } else if center {
                DWRITE_TEXT_ALIGNMENT_CENTER
            } else {
                DWRITE_TEXT_ALIGNMENT_LEADING
            });
            let opt = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                ..Default::default()
            };
            if !paragraph {
                // A fallback run changes the visible font, but DirectWrite
                // keeps the trimming sign from the base format. Use the
                // original CJK advance and vertical position for excerpts.
                let sign_font = if has_cjk
                    && (transient || matches!(style, TextStyle::Code | TextStyle::Record))
                {
                    self.fonts.as_ref().and_then(|fonts| {
                        self.write
                            .CreateTextFormat(
                                w!("Noto Sans SC"),
                                fonts.as_ref(),
                                DWRITE_FONT_WEIGHT(400),
                                DWRITE_FONT_STYLE_NORMAL,
                                DWRITE_FONT_STRETCH_NORMAL,
                                size,
                                w!("zh-CN"),
                            )
                            .ok()
                    })
                } else {
                    None
                };
                if let Ok(sign) = self
                    .write
                    .CreateEllipsisTrimmingSign(sign_font.as_ref().unwrap_or(&fmt))
                {
                    let _ = fmt.SetTrimming(&opt, &sign);
                }
            }
            let layout = self
                .write
                .CreateTextLayout(
                    &encoded,
                    &fmt,
                    width,
                    if paragraph {
                        line_height * (limit + 1) as f32
                    } else {
                        line_height * lines as f32 + 0.2
                    },
                )
                .ok()?;
            if style == TextStyle::Heading {
                // The workspace heading has tighter tracking. Both halves
                // belong to the layout, so count placement and trimming see
                // the same advances as the glyph renderer.
                if let Ok(advanced) = layout.cast::<IDWriteTextLayout1>() {
                    let half = if logical < 16. { -0.10 } else { -0.175 };
                    let _ = advanced.SetCharacterSpacing(
                        half,
                        half,
                        0.,
                        DWRITE_TEXT_RANGE {
                            startPosition: 0,
                            length: encoded.len() as u32,
                        },
                    );
                }
            }
            let mut i = 0;
            while i < encoded.len() {
                let chinese = |index: usize| {
                    cjk(encoded[index])
                        || (encoded[index] == 0x2026 && index != 0 && cjk(encoded[index - 1]))
                };
                if !chinese(i) {
                    i += 1;
                    continue;
                }
                let begin = i;
                i += 1;
                while i < encoded.len() && chinese(i) {
                    i += 1
                }
                let rng = DWRITE_TEXT_RANGE {
                    startPosition: begin as u32,
                    length: (i - begin) as u32,
                };
                if let Some(f) = &self.fonts {
                    let _ = layout.SetFontCollection(f.as_ref(), rng);
                    let _ = layout.SetFontFamilyName(w!("Noto Sans SC"), rng);
                    if weight == 500 {
                        let _ = layout.SetFontWeight(DWRITE_FONT_WEIGHT(500), rng);
                    }
                } else {
                    let _ = layout.SetFontFamilyName(w!("Microsoft YaHei UI"), rng);
                }
            }
            if let TextStyle::Task { done: true, .. } = style {
                let _ = layout.SetStrikethrough(
                    true,
                    DWRITE_TEXT_RANGE {
                        startPosition: 0,
                        length: encoded.len() as u32,
                    },
                );
            }
            if let Some(projected) = projection.as_ref() {
                let mut accent = None;
                let mut quote = None;
                for span in &projected.spans {
                    let length = span
                        .range
                        .end
                        .min(encoded.len())
                        .saturating_sub(span.range.start);
                    if length == 0 {
                        continue;
                    }
                    let range = DWRITE_TEXT_RANGE {
                        startPosition: span.range.start as u32,
                        length: length as u32,
                    };
                    if span.style & (markup::BOLD | markup::HEADING) != 0 {
                        let _ = layout.SetFontWeight(DWRITE_FONT_WEIGHT_SEMI_BOLD, range);
                    }
                    if span.style & markup::HEADING != 0 {
                        let _ = layout.SetFontSize(17. * self.text_scale, range);
                    }
                    if span.style & (markup::ITALIC | markup::QUOTE) != 0 {
                        let _ = layout.SetFontStyle(DWRITE_FONT_STYLE_ITALIC, range);
                    }
                    if span.style & markup::CODE != 0 {
                        let _ = layout.SetFontFamilyName(w!("Consolas"), range);
                    }
                    if span.style & markup::QUOTE != 0 {
                        if let TextStyle::Task { muted, .. } = style {
                            let ink = quote.get_or_insert_with(|| {
                                self.target
                                    .CreateSolidColorBrush(&color(muted, 1.), None)
                                    .ok()
                            });
                            if let Some(b) = ink.as_ref() {
                                let _ = layout.SetDrawingEffect(b, range);
                            }
                        }
                    }
                    if span.style & markup::LINK != 0 {
                        let _ = layout.SetUnderline(true, range);
                        let brush = accent.get_or_insert_with(|| {
                            self.target
                                .CreateSolidColorBrush(
                                    &color(task_accent.unwrap_or_default(), 1.),
                                    None,
                                )
                                .ok()
                        });
                        if let Some(b) = brush.as_ref() {
                            let _ = layout.SetDrawingEffect(b, range);
                        }
                    }
                }
            }
            let mut m = DWRITE_TEXT_METRICS::default();
            let _ = layout.GetMetrics(&mut m);
            let trimmed = if lines == 1 && matches!(style, TextStyle::Code | TextStyle::Record) {
                let mut row = [DWRITE_LINE_METRICS::default()];
                let mut count = 0;
                layout.GetLineMetrics(Some(&mut row), &mut count).is_err()
                    || row[0].isTrimmed.as_bool()
            } else {
                false
            };
            let t = TextLayout {
                trimmed,
                layout,
                baseline,
                line_height,
                projection,
                width: m.widthIncludingTrailingWhitespace,
                height: m.height,
            };
            if transient {
                return Some(t);
            }
            cache_draw(
                &mut self.text_cache,
                380,
                self.text_use,
                TextKey {
                    txt: std::borrow::Cow::Owned(text.to_owned()),
                    ..k
                },
                t.clone(),
            );
            Some(t)
        }
    }
    // Tables have a separate bounded source. Measure and select the same
    // shaped clusters, without trimming wrapped cells to a single line.
    /// Secret layouts live only in the expiring disclosure. Never use
    /// decrypted text as a key, history excerpt or Win32 child-window value.
    pub(crate) fn private_text(
        &mut self,
        raw: &str,
        width: f32,
        view: PrivateView,
    ) -> Option<DocumentText> {
        let history = view == PrivateView::Clipboard;
        let shape = self.styled_shape(
            raw,
            r(0., 0., width, 1.),
            if view == PrivateView::Script {
                13.5
            } else {
                15.
            },
            400,
            false,
            if history { 2 } else { 3 },
            TextStyle::Private(view),
        )?;
        Some(DocumentText {
            layout: shape.layout,
            height: if history {
                shape.height
            } else {
                shape.height.min(shape.line_height * 3.)
            },
        })
    }
    /// Three lines in Favorites. The cache stores only the bounded public
    /// excerpt, never a whole long script and never a protected value.
    pub(crate) fn record_text(
        &mut self,
        raw: &str,
        width: f32,
        code: bool,
    ) -> Option<DocumentText> {
        if raw.is_empty() {
            return None;
        }
        let cap = raw.floor_char_boundary(4096);
        let value = &raw[..cap];
        let style = if code {
            TextStyle::Code
        } else {
            TextStyle::Record
        };
        let shape = self.styled_shape(
            value,
            r(0., 0., width.max(1.), 1.),
            if code { 13.5 } else { 15. },
            400,
            false,
            3,
            style,
        )?;
        Some(DocumentText {
            layout: shape.layout,
            height: shape.height.min(shape.line_height * 3.),
        })
    }
    pub(crate) fn bilingual(&mut self, raw: &str, width: f32, em: f32) -> Option<DocumentText> {
        let t = self.styled_shape(
            raw,
            r(0., 0., width, 1.),
            em,
            400,
            false,
            2,
            TextStyle::Bilingual,
        )?;
        Some(DocumentText {
            layout: t.layout,
            height: t.height.round().max(1.),
        })
    }
    pub(crate) fn document_text(
        &mut self,
        raw: &str,
        width: f32,
        em: f32,
        weight: i32,
        right: bool,
    ) -> Option<DocumentText> {
        if raw.is_empty() {
            return None;
        }
        let shape = self.styled_shape(
            raw,
            r(0., 0., width, 1.),
            em,
            weight,
            false,
            2,
            TextStyle::Document(right),
        )?;
        // styled_shape already measured the full DirectWrite layout.
        Some(DocumentText {
            layout: shape.layout,
            height: shape.height,
        })
    }
    pub(crate) fn draw_document_text(
        &mut self,
        text: &DocumentText,
        x: f32,
        y: f32,
        ink: u32,
        selection: std::ops::Range<usize>,
        mark: u32,
    ) {
        unsafe {
            if !selection.is_empty() {
                let mut count = 0;
                let mut sections = [DWRITE_HIT_TEST_METRICS::default(); 8];
                let mut more;
                let layout = &text.layout;
                let get = |buffer: &mut [DWRITE_HIT_TEST_METRICS], count: &mut u32| {
                    layout.HitTestTextRange(
                        selection.start as u32,
                        selection.len() as u32,
                        x,
                        y,
                        Some(buffer),
                        count,
                    )
                };
                let hits = if get(&mut sections, &mut count).is_ok() {
                    &sections[..count as usize]
                } else if count > 8 && count <= 32768 {
                    more = vec![DWRITE_HIT_TEST_METRICS::default(); count as usize];
                    if get(&mut more, &mut count).is_ok() {
                        &more[..count as usize]
                    } else {
                        &[]
                    }
                } else {
                    &[]
                };
                for hit in hits {
                    self.round(r(hit.left, hit.top, hit.width, hit.height), 1., mark);
                }
            }
            self.brush.SetColor(&color(ink, 1.));
            self.target.DrawTextLayout(
                D2D_POINT_2F { x, y },
                &text.layout,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
    }
    /// The list measures, paints, strikes through and hit-tests a single
    /// DirectWrite paragraph. Keep source anchors intact across visual wraps.
    fn task_layout(&mut self, raw: &str, width: f32, ink: TaskInk) -> Option<TextLayout> {
        if width < 1. || raw.is_empty() {
            return None;
        }
        self.styled_shape(
            raw,
            r(0., 0., width, 1.),
            16.,
            400,
            false,
            1,
            TextStyle::Task {
                accent: ink.accent,
                muted: ink.muted,
                done: ink.done,
            },
        )
    }
    pub(crate) fn task_height(&mut self, raw: &str, width: f32, ink: TaskInk) -> f32 {
        // The great majority of short tasks fit even with full-width glyphs.
        // Avoid creating layouts for thousands of offscreen single lines.
        let row = (22. * self.text_scale).round();
        if !raw.contains(['\n', '\r', '\t']) && raw.len() as f32 * 17. * self.text_scale <= width {
            return row;
        }
        self.task_layout(raw, width, ink)
            .map_or(row, |t| t.height.max(row))
    }
    pub(crate) fn task_paragraph(
        &mut self,
        raw: &str,
        x: f32,
        top: f32,
        width: f32,
        ink: TaskInk,
    ) -> Option<TaskLine> {
        let text = self.task_layout(raw, width, ink)?;
        let area = r(x, top, width, text.height.max(text.line_height));
        // The fixed 22 DIP task line uses a logical 18 DIP baseline.
        // Rounding only after DPI conversion moves half-aligned rows up
        // one device pixel at 200% scale.
        // Dart rounds the natural first baseline independently of the
        // per-line height. Keep that order when Windows enlarges text.
        let baseline = text.baseline + (22. * self.text_scale - text.line_height) * 0.5;
        let top = ((top + baseline.round()) * self.scale).round() / self.scale - text.baseline;
        unsafe {
            self.brush.SetColor(&color(ink.body, 1.));
            self.target.DrawTextLayout(
                D2D_POINT_2F { x, y: top },
                &text.layout,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
        Some(TaskLine { area, top, text })
    }
    // Measure with a tall layout so an ellipsis can never count as a fit.
    pub(crate) fn fits(&mut self, text: &str, b: R, size: f32, weight: i32, lines: u8) -> bool {
        let Some(t) = self.shape(text, b, size, weight, false, 200) else {
            return false;
        };
        let mut m: DWRITE_TEXT_METRICS = unsafe { std::mem::zeroed() };
        (unsafe { t.layout.GetMetrics(&mut m).is_ok() })
            && m.lineCount <= lines as u32
            && m.width <= b.w + 0.1
    }
    pub(crate) fn wrapped_lines(
        &mut self,
        text: &str,
        width: f32,
        size: f32,
        weight: i32,
    ) -> Option<u8> {
        if text.encode_utf16().count() > 8192 {
            return None;
        }
        let shape = self.shape(text, r(0., 0., width, 1.), size, weight, false, 255)?;
        let mut metrics: DWRITE_TEXT_METRICS = unsafe { std::mem::zeroed() };
        unsafe { shape.layout.GetMetrics(&mut metrics) }.ok()?;
        (metrics.lineCount > 0 && metrics.lineCount < 255 && metrics.width <= width + 0.5)
            .then_some(metrics.lineCount as u8)
    }
    /// Match the launcher's two-line layout decision using the line break
    /// DirectWrite actually picked, including mixed CJK and Latin names.
    pub(crate) fn short_last_line(
        &mut self,
        text: &str,
        width: f32,
        size: f32,
        weight: i32,
    ) -> bool {
        let Some(shape) = self.shape(text, r(0., 0., width, 1.), size, weight, false, 255) else {
            return false;
        };
        let mut rows = [DWRITE_LINE_METRICS::default(); 2];
        let mut count = 0;
        if unsafe { shape.layout.GetLineMetrics(Some(&mut rows), &mut count) }.is_err()
            || count != 2
        {
            return false;
        }
        let mut units = rows[0].length as usize;
        for (at, ch) in text.char_indices() {
            if units == 0 {
                let a = self.measure(text[..at].trim_end(), size, weight);
                let b = self.measure(text[at..].trim_start(), size, weight);
                return b < a * 0.43;
            }
            units = units.saturating_sub(ch.len_utf16());
        }
        false
    }
    pub(crate) fn fit_name<'a>(
        &mut self,
        name: &'a str,
        width: f32,
        size: f32,
        weight: i32,
        lines: u8,
    ) -> std::borrow::Cow<'a, str> {
        use std::borrow::Cow;
        use unicode_segmentation::UnicodeSegmentation;
        let original = Cow::Borrowed(name);
        if width < 1. || !name.contains('.') || name.len() as f32 * size * 1.15 <= width {
            return original;
        }
        let Some(suffix) = mori_workspace::file_name::suffix(name) else {
            return original;
        };
        let mut fits = |s: &str| {
            if lines <= 1 {
                self.measure(s, size, weight) <= width
            } else {
                self.fits(
                    s,
                    r(0., 0., width, size * 1.65 * lines as f32),
                    size,
                    weight,
                    lines,
                )
            }
        };
        if fits(name) {
            return original;
        }
        let (stem, ext) = name.split_at(name.len() - suffix.extension);
        let offsets = stem
            .grapheme_indices(true)
            .map(|(i, _)| i)
            .chain(std::iter::once(stem.len()))
            .collect::<Vec<_>>();
        let n = offsets.len() - 1;
        let [minimum, tail @ ..] = suffix.choices(n);
        let mut kept = 0;
        let mut ending = ext;
        for k in tail {
            if k == 0 || k >= n {
                continue;
            }
            let suffix = &name[offsets[n - k]..];
            if fits(&format!("{}…{suffix}", &stem[..offsets[minimum.min(n)]])) {
                kept = k;
                ending = suffix;
                break;
            }
        }
        let mut low = 0;
        let mut high = if minimum == 0 { 0 } else { n - kept };
        while low < high {
            let mid = low + (high - low).div_ceil(2);
            if fits(&format!("{}…{ending}", &stem[..offsets[mid]])) {
                low = mid
            } else {
                high = mid - 1
            }
        }
        if low > 0 || fits(&format!("…{ending}")) {
            Cow::Owned(format!("{}…{ending}", stem[..offsets[low]].trim_end()))
        } else if fits(ext) {
            Cow::Borrowed(ext)
        } else {
            original
        }
    }
    pub(crate) fn file_name(&mut self, b: R, text: &str, size: f32, weight: i32, ink: u32) {
        let rendered = self.fit_name(text, b.w, size, weight, 1);
        self.text(b, &rendered, size, weight, ink)
    }
    /// The single-line EDIT draws the same DirectWrite overlay as the
    /// launcher. Return cluster boundaries in child-client pixels. -1 is
    /// inside a grapheme and cannot be a caret or hit on the overlay.
    pub(crate) fn input_stops(&mut self, area: R, text: &str, size: f32) -> Option<[i32; 65]> {
        self.field_stops(area, text, size, false)
    }
    pub(crate) fn field_stops(
        &mut self,
        area: R,
        text: &str,
        size: f32,
        mono: bool,
    ) -> Option<[i32; 65]> {
        self.weighted_stops(area, text, size, mono, 400)
    }
    pub(crate) fn weighted_stops(
        &mut self,
        area: R,
        text: &str,
        size: f32,
        mono: bool,
        weight: i32,
    ) -> Option<[i32; 65]> {
        let mut positions = [-1; 65];
        positions[0] = 0;
        if text.is_empty() {
            return Some(positions);
        }
        let length = text.encode_utf16().count();
        if length > 64 {
            return None;
        }
        let style = if mono {
            TextStyle::Code
        } else {
            TextStyle::Plain
        };
        let shaped = self.styled_shape(text, area, size, weight, false, 1, style)?;
        if shaped.width > area.w {
            return None;
        }
        let mut metrics = [DWRITE_CLUSTER_METRICS::default(); 64];
        let mut count = 0;
        unsafe {
            shaped
                .layout
                .GetClusterMetrics(Some(&mut metrics), &mut count)
                .ok()?;
        }
        let mut offset = 0;
        let mut width = 0.;
        let x = area.x * self.scale;
        for cluster in metrics.get(..count as usize)? {
            // A bidi or trimmed line must use the system's full editing
            // machinery. Only monotonically positioned clusters can map.
            if cluster._bitfield & 0x10 != 0 || cluster.length == 0 || cluster.width < 0. {
                return None;
            }
            width += cluster.width;
            offset += cluster.length as usize;
            *positions.get_mut(offset)? =
                (x + width * self.scale).round() as i32 - x.round() as i32;
        }
        (offset == length && width <= area.w).then_some(positions)
    }
    pub fn measure(&mut self, text: &str, size: f32, weight: i32) -> f32 {
        self.shape(text, r(0., 0., 32760., size * 2.), size, weight, false, 1)
            .map(|v| v.width)
            .unwrap_or(0.)
    }
    pub(crate) fn heading(&mut self, b: R, text: &str, size: f32, ink: u32) -> f32 {
        let Some(t) = self.styled_shape(text, b, size, 600, false, 1, TextStyle::Heading) else {
            return 0.;
        };
        self.draw_label(&t, b, size, 1, ink);
        t.width.min(b.w)
    }
    pub fn text(&mut self, b: R, text: &str, size: f32, weight: i32, c: u32) {
        self.label(b, text, size, weight, c, false, 1)
    }
    pub fn center(&mut self, b: R, text: &str, size: f32, weight: i32, c: u32) {
        // Fixed-size controls can get narrower than a caption at the
        // largest accessibility setting. Fit only short labels and never
        // shrink below their normal size. Paragraphs still reflow in full.
        let mut adjusted = size;
        if self.text_scale > 1. && b.w > 0. && text.len() <= 48 {
            let em = size * self.text_scale;
            let mut fit = (b.h / line_height(size) / self.text_scale).min(1.);
            if b.w < (text.len() as f32) * em {
                let natural = self.measure(text, size, weight);
                if natural > b.w {
                    fit = fit.min((b.w - 2.).max(1.) / natural);
                }
            }
            adjusted = size * fit.max(1. / self.text_scale);
        }
        self.label(b, text, adjusted, weight, c, true, 1)
    }
    pub fn label(
        &mut self,
        b: R,
        text: &str,
        size: f32,
        weight: i32,
        c: u32,
        center: bool,
        lines: u8,
    ) {
        if b.w < 1. || text.is_empty() {
            return;
        }
        if let Some(t) = self.shape(text, b, size, weight, center, lines) {
            self.draw_label(&t, b, size, lines, c);
        }
    }
    /// Decide whether a one-line history preview fits *before* reserving
    /// space for the expand action. Code must be measured in Consolas.
    pub(crate) fn preview_fits(&mut self, text: &str, width: f32, size: f32, mono: bool) -> bool {
        if text.is_empty() {
            return true;
        }
        if width <= 0. {
            return false;
        }
        let style = if mono {
            TextStyle::Code
        } else {
            TextStyle::Record
        };
        let Some(t) = self.styled_shape(text, r(0., 0., width, 1.), size, 400, false, 1, style)
        else {
            return false;
        };
        !t.trimmed
    }

    pub(crate) fn preview_line(
        &mut self,
        b: R,
        text: &str,
        size: f32,
        ink: u32,
        mono: bool,
    ) -> bool {
        self.field_preview(b, text, size, ink, mono, 1)
    }
    pub(crate) fn field_preview(
        &mut self,
        b: R,
        text: &str,
        size: f32,
        ink: u32,
        mono: bool,
        lines: u8,
    ) -> bool {
        if b.w < 1. || text.is_empty() {
            return !text.is_empty();
        }
        let style = if mono {
            TextStyle::Code
        } else {
            TextStyle::Record
        };
        let Some(t) = self.styled_shape(text, b, size, 400, false, lines, style) else {
            return true;
        };
        self.draw_label(&t, b, size, lines, ink);
        t.trimmed
    }
    fn label_y(&self, t: &TextLayout, b: R, lines: u8) -> f32 {
        let y = if lines > 1 {
            b.y
        } else {
            b.y + (b.h - t.line_height.round()) / 2.
        };
        ((y + t.baseline) * self.scale).round() / self.scale - t.baseline
    }
    fn mark_text(
        &self,
        layout: &IDWriteTextLayout,
        b: R,
        y: f32,
        matches: &[std::ops::Range<u32>],
        accent: u32,
    ) {
        for span in matches {
            let mut count = 0;
            let mut parts = [DWRITE_HIT_TEST_METRICS::default(); 8];
            if unsafe {
                layout.HitTestTextRange(
                    span.start,
                    span.end - span.start,
                    b.x,
                    y,
                    Some(&mut parts),
                    &mut count,
                )
            }
            .is_err()
            {
                continue;
            }
            for part in &parts[..(count as usize).min(parts.len())] {
                if part.isTrimmed.as_bool() || part.width <= 0. {
                    continue;
                }
                let left = (part.left - 0.8).max(b.x);
                let top = (part.top + 0.5).max(b.y);
                let right = (part.left + part.width + 0.8).min(b.x + b.w);
                let bottom = (part.top + part.height - 0.5).min(b.y + b.h);
                if right > left && bottom > top {
                    self.round_a(r(left, top, right - left, bottom - top), 3., accent, 0.16);
                }
            }
        }
    }
    pub(crate) fn matched_line(
        &mut self,
        b: R,
        text: &str,
        size: f32,
        weight: i32,
        ink: u32,
        mono: Option<bool>,
        matches: &[std::ops::Range<u32>],
        accent: u32,
    ) {
        if b.w < 1. || text.is_empty() {
            return;
        }
        let style = match mono {
            None => TextStyle::Plain,
            Some(true) => TextStyle::Code,
            Some(false) => TextStyle::Record,
        };
        if let Some(t) = self.styled_shape(text, b, size, weight, false, 1, style) {
            self.mark_text(&t.layout, b, self.label_y(&t, b, 1), matches, accent);
            self.draw_label(&t, b, size, 1, ink);
        }
    }
    pub(crate) fn mark_document(
        &self,
        doc: &DocumentText,
        b: R,
        matches: &[std::ops::Range<u32>],
        accent: u32,
    ) {
        self.mark_text(&doc.layout, b, b.y, matches, accent);
    }
    fn draw_label(&self, t: &TextLayout, b: R, _size: f32, lines: u8, c: u32) {
        let y = self.label_y(t, b, lines);
        unsafe {
            self.brush.SetColor(&color(c, 1.));
            self.target.DrawTextLayout(
                D2D_POINT_2F { x: b.x, y },
                &t.layout,
                &self.brush,
                // Snap every baseline of a paragraph, not just the first.
                if lines == 1 {
                    D2D1_DRAW_TEXT_OPTIONS_NO_SNAP
                } else {
                    D2D1_DRAW_TEXT_OPTIONS_NONE
                },
            )
        }
    }
    pub(crate) fn bitmap(&self, w: u32, h: u32, bytes: &[u8]) -> Option<ID2D1Bitmap> {
        self.bitmap_rows(w, h, w, bytes)
    }
    /// Filter the whole footprint of a destination pixel when reducing a
    /// document. Direct2D linear sampling alone drops fine, isolated strokes.
    pub(crate) fn reduced_bitmap(
        &self,
        source: (u32, u32),
        bytes: &[u8],
        output: (u32, u32),
    ) -> Option<ID2D1Bitmap> {
        use windows::Win32::{
            Graphics::Imaging::*,
            System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
        };
        let ((sw, sh), (w, h)) = (source, output);
        if w == 0
            || h == 0
            || sw.max(sh) > 16384
            || w > sw
            || h > sh
            || sw.checked_mul(sh)? > 12_000_000
            || bytes.len() != sw as usize * sh as usize * 4
        {
            return None;
        }
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: Self::format(),
            dpiX: 96.,
            dpiY: 96.,
        };
        unsafe {
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            let src = factory
                .CreateBitmapFromMemory(sw, sh, &GUID_WICPixelFormat32bppPBGRA, sw * 4, bytes)
                .ok()?;
            let scaler = factory.CreateBitmapScaler().ok()?;
            scaler
                .Initialize(&src, w, h, WICBitmapInterpolationModeFant)
                .ok()?;
            self.target
                .CreateBitmapFromWicBitmap(&scaler, Some(&props))
                .ok()
        }
    }
    /// Upload a rectangular selection directly from the top-down DIB.
    /// Pitch is the width of the original row, in pixels.
    pub(crate) fn bitmap_rows(
        &self,
        w: u32,
        h: u32,
        pitch: u32,
        bytes: &[u8],
    ) -> Option<ID2D1Bitmap> {
        Self::upload_rows(&self.target, w, h, pitch, bytes)
    }
    pub(crate) fn committed_bitmap(&mut self) -> Option<ID2D1Bitmap> {
        let (w, h) = self.size();
        let target = self.target.clone();
        Self::upload_rows(&target, w as u32, h as u32, w as u32, self.snapshot()?)
    }
    fn upload_rows(
        target: &ID2D1RenderTarget,
        w: u32,
        h: u32,
        pitch: u32,
        bytes: &[u8],
    ) -> Option<ID2D1Bitmap> {
        if w == 0 || h == 0 || w > 16384 || h > 16384 || pitch < w {
            return None;
        }
        let stride = pitch.checked_mul(4)?;
        let need = (stride as usize)
            .checked_mul((h - 1) as usize)?
            .checked_add(w as usize * 4)?;
        if bytes.len() < need {
            return None;
        }
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: Self::format(),
            dpiX: 96.,
            dpiY: 96.,
        };
        unsafe {
            target
                .CreateBitmap(
                    D2D_SIZE_U {
                        width: w,
                        height: h,
                    },
                    Some(bytes.as_ptr().cast()),
                    stride,
                    &props,
                )
                .ok()
        }
    }
    fn art(
        &mut self,
        key: &str,
        tint: Option<u32>,
        external: Option<&str>,
        side: u32,
        quiet: bool,
        footprint: Option<icon_scale::Footprint>,
    ) -> Option<ID2D1Bitmap> {
        use std::borrow::Cow;
        self.image_use = self.image_use.wrapping_add(1);
        let cache: &HashMap<IconKey<'_>, Painted<ID2D1Bitmap>> = &self.images;
        if let Some(bitmap) = cache.get(&(Cow::Borrowed(key), tint, quiet, side, footprint)) {
            return Some(bitmap.read(self.image_use));
        }
        let sprite = if external.is_none() && side <= 256 {
            artwork::render(key, side, footprint, tint, quiet)
        } else {
            None
        };
        let img = if let Some(sprite) = sprite {
            self.bitmap(side, side, &sprite)?
        } else {
            self.other_art(key, tint, external, side, quiet, footprint)?
        };
        let id = (Cow::Owned(key.to_owned()), tint, quiet, side, footprint);
        cache_draw(&mut self.images, 184, self.image_use, id, img.clone());
        Some(img)
    }
    fn other_art(
        &self,
        key: &str,
        tint: Option<u32>,
        external: Option<&str>,
        side: u32,
        quiet: bool,
        footprint: Option<icon_scale::Footprint>,
    ) -> Option<ID2D1Bitmap> {
        let (w, h, mut bytes) = if let Some(s) = external {
            if s.len() > 150000 {
                return None;
            }
            rgba(&STANDARD.decode(s).ok()?)?
        } else if key == "brand" {
            (
                96,
                96,
                include_bytes!(concat!(env!("OUT_DIR"), "/brand.rgba")).to_vec(),
            )
        } else if key == "command:favorites" {
            (
                96,
                96,
                include_bytes!(concat!(env!("OUT_DIR"), "/favorites.rgba")).to_vec(),
            )
        } else {
            rgba(artwork::panel_tile(key)?)?
        };
        premultiply(&mut bytes, tint);
        if quiet {
            icon_scale::quiet(&mut bytes);
        }
        let img = if let Some(filter) = footprint.filter(|_| w == 96 && h == 96) {
            self.bitmap(side, side, &filter.filter(&bytes, side))?
        } else if side < w.min(h) {
            self.bitmap(side, side, &icon_scale::reduce(&bytes, w, h, side))?
        } else {
            self.bitmap(w, h, &bytes)?
        };
        Some(img)
    }
    #[cfg(test)]
    pub(crate) fn cold_icons_test(&mut self) {
        for key in [
            "feature:cleanup",
            "feature:fileSearch",
            "mark:docx",
            "light:mark:docx",
            "light:mark:other",
            "material:history_rounded",
            "material:computer_outlined",
            "material:sync_disabled_rounded",
            "material:sync_problem_rounded",
            "material:visibility_outlined",
            "material:search_rounded",
        ] {
            assert!(
                self.symbol(key, 0., 0., 18., 0x283849)
                    || self.art(key, None, None, 18, false, None).is_some(),
                "missing graphics for {key}"
            );
        }
    }
    pub fn icon(&mut self, key: &str, x: f32, y: f32, size: f32, tint: Option<Color>) {
        if size <= 0. || self.symbol(key, x, y, size, tint.unwrap_or(0xffffff)) {
            return;
        }
        // Full-colour badges are not masks. A generic button's foreground
        // must not fill in their white glyphs and turn them into solid tiles.
        let tint = tint.filter(|_| {
            key != "brand"
                && !["feature:", "command:", "system:", "mark:", "light:mark:"]
                    .iter()
                    .any(|prefix| key.starts_with(prefix))
        });
        self.paint_icon(key, tint, None, x, y, size * (32. / 30.));
    }
    pub(crate) fn gradient(&self, b: R, top: u32, middle: u32, bottom: u32, at: f32) {
        self.gradient_round(b, 0., top, middle, bottom, at);
    }
    pub(crate) fn gradient_round(
        &self,
        b: R,
        radius: f32,
        top: u32,
        middle: u32,
        bottom: u32,
        at: f32,
    ) {
        self.gradient_direction(b, radius, [top, middle, bottom], at, false)
    }
    pub(crate) fn gradient_direction(
        &self,
        b: R,
        radius: f32,
        [top, middle, bottom]: [u32; 3],
        at: f32,
        diagonal: bool,
    ) {
        let stops = [
            D2D1_GRADIENT_STOP {
                position: 0.,
                color: color(top, 1.),
            },
            D2D1_GRADIENT_STOP {
                position: at,
                color: color(middle, 1.),
            },
            D2D1_GRADIENT_STOP {
                position: 1.,
                color: color(bottom, 1.),
            },
        ];
        unsafe {
            let brush = self
                .target
                .CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                .and_then(|s| {
                    self.target.CreateLinearGradientBrush(
                        &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                            startPoint: D2D_POINT_2F { x: b.x, y: b.y },
                            endPoint: D2D_POINT_2F {
                                x: if diagonal { b.x + b.w } else { b.x },
                                y: b.y + b.h,
                            },
                        },
                        None,
                        &s,
                    )
                });
            if let Ok(brush) = brush {
                if radius > 0. {
                    self.target.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: b.d2d(),
                            radiusX: radius,
                            radiusY: radius,
                        },
                        &brush,
                    )
                } else {
                    self.target.FillRectangle(&b.d2d(), &brush)
                }
            } else {
                self.rect(b, middle)
            }
        }
    }
    pub(crate) fn panel_image(&self, encoded: &str, media: bool) -> Option<ID2D1Bitmap> {
        if encoded.len() > 2 * 1024 * 1024 {
            return None;
        }
        let (w, h, mut bytes) = rgba(&STANDARD.decode(encoded).ok()?)?;
        premultiply(&mut bytes, None);
        // Shelf photos fill a square. Crop the decoded thumbnail before
        // reducing it, so a tall phone picture is never enlarged from a
        // narrow letterboxed strip. Only the preview copy is touched.
        let (w, h) = if media && w != h {
            let side = w.min(h);
            let x = (w - side) / 2;
            let y = (h - side) / 2;
            for row in 0..side {
                let from = ((row + y) * w + x) as usize * 4;
                let stride = side as usize * 4;
                bytes.copy_within(from..from + stride, row as usize * stride);
            }
            bytes.truncate((side * side * 4) as usize);
            (side, side)
        } else {
            (w, h)
        };
        let (mw, mh) = if media { (42., 42.) } else { (26., 26.) };
        let scale = self.scale * (mw / w as f32).min(mh / h as f32);
        if scale < 1. {
            let (dw, dh) = (
                ((w as f32 * scale).round() as u32).clamp(1, w),
                ((h as f32 * scale).round() as u32).clamp(1, h),
            );
            return self.bitmap(dw, dh, &icon_scale::reduce_rect(&bytes, w, h, dw, dh));
        }
        self.bitmap(w, h, &bytes)
    }
    pub(crate) fn cover(&self, image: &ID2D1Bitmap, area: R) {
        if area.w <= 0. || area.h <= 0. {
            return;
        }
        unsafe {
            let size = image.GetSize();
            let scale = (size.width / area.w).min(size.height / area.h);
            let (w, h) = (area.w * scale, area.h * scale);
            let crop = r((size.width - w) / 2., (size.height - h) / 2., w, h);
            self.target.DrawBitmap(
                image,
                Some(&area.d2d()),
                1.,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                Some(&crop.d2d()),
            )
        }
    }
    /// Clip at the tile boundary, keeping letterbox margins for media.
    pub(crate) fn rounded_image(&self, image: &ID2D1Bitmap, area: R, radius: f32, cover: bool) {
        if area.w <= 0. || area.h <= 0. {
            return;
        }
        unsafe {
            let src = image.GetSize();
            let (sx, sy) = (area.w / src.width.max(1.), area.h / src.height.max(1.));
            let zoom = if cover { sx.max(sy) } else { sx.min(sy) };
            let w = src.width * zoom;
            let h = src.height * zoom;
            let (cx, cy) = area.mid();
            let (x, y) = (cx - w * 0.5, cy - h * 0.5);
            self.rounded_view(image, area, r(x, y, w, h), radius, !cover);
        }
    }
    /// The crop can move under the fixed rounded viewport while panning.
    pub(crate) fn rounded_view(
        &self,
        image: &ID2D1Bitmap,
        area: R,
        placement: R,
        radius: f32,
        inset: bool,
    ) {
        unsafe {
            let R { x, y, w, h } = placement;
            let src = image.GetSize();
            let props = D2D1_BRUSH_PROPERTIES {
                opacity: 1.,
                transform: Matrix3x2 {
                    M11: w / src.width.max(1.),
                    M22: h / src.height.max(1.),
                    M31: x,
                    M32: y,
                    ..Default::default()
                },
            };
            if let Ok(brush) = self.target.CreateBitmapBrush(image, None, Some(&props)) {
                if inset {
                    self.clip(r(x, y, w, h));
                }
                self.target.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: area.d2d(),
                        radiusX: radius,
                        radiusY: radius,
                    },
                    &brush,
                );
                if inset {
                    self.pop();
                }
            } else {
                self.clip(area);
                self.fitted(image, placement);
                self.pop();
            }
        }
    }
    pub(crate) fn fitted(&self, image: &ID2D1Bitmap, box_: R) {
        unsafe {
            let size = image.GetPixelSize();
            let scale = (box_.w / size.width.max(1) as f32).min(box_.h / size.height.max(1) as f32);
            let (w, h) = (size.width as f32 * scale, size.height as f32 * scale);
            let (x, y) = box_.mid();
            let b = r(x - w / 2., y - h / 2., w, h);
            self.target.DrawBitmap(
                image,
                Some(&b.d2d()),
                1.,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
    }
    pub(crate) fn material(&mut self, key: &str, x: f32, y: f32, size: f32, col: u32) {
        self.icon(&format!("material:{key}"), x, y, size, Some(col));
    }
    pub(crate) fn file_mark(&mut self, name: &str, x: f32, y: f32, size: f32) {
        let ext = name
            .rsplit_once('.')
            .map_or("", |(_, e)| e)
            .to_ascii_lowercase();
        let key = match ext.as_str() {
            "doc" | "docx" | "rtf" | "wps" => "docx",
            "xls" | "xlsx" | "xlsm" | "csv" | "tsv" | "et" => "xlsx",
            "ppt" | "pptx" | "dps" | "key" => "pptx",
            "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "svg" | "ico" | "heic" | "heif"
            | "avif" => "jpg",
            "tar" | "rar" | "7z" | "gz" | "iso" | "zip" => "zip",
            "mp4" | "mkv" | "mov" | "avi" | "wmv" | "webm" | "flv" | "3gp" | "m4v" => "mp4",
            "mp3" | "wav" | "flac" | "aac" | "m4a" | "ogg" | "opus" => "mp3",
            "appx" | "exe" | "msi" | "msix" => "exe",
            "pdf" => "pdf",
            "md" => "md",
            "txt" | "log" | "markdown" | "ini" => "txt",
            "cs" | "dart" | "ts" | "tsx" | "js" | "py" | "json" | "yaml" | "yml" | "xml"
            | "html" | "cpp" | "rs" | "kt" | "java" | "bat" | "cmd" | "sql" | "ps1" | "sh" => "cs",
            _ => "other",
        };
        let variant = if self.light_marks.get() { "light:" } else { "" };
        self.icon(&format!("{variant}mark:{key}"), x, y, size, None);
    }
    pub(crate) fn with_scale(
        &mut self,
        pivot: (f32, f32),
        scale: f32,
        draw: impl FnOnce(&mut Self),
    ) {
        if scale == 1. {
            draw(self);
            return;
        }
        unsafe {
            let mut previous = Matrix3x2::default();
            self.target.GetTransform(&mut previous);
            let (x, y) = (pivot.0 * (1. - scale), pivot.1 * (1. - scale));
            self.target.SetTransform(&Matrix3x2 {
                M11: previous.M11 * scale,
                M12: previous.M12 * scale,
                M21: previous.M21 * scale,
                M22: previous.M22 * scale,
                M31: previous.M31 + x * previous.M11 + y * previous.M21,
                M32: previous.M32 + x * previous.M12 + y * previous.M22,
            });
            draw(self);
            self.target.SetTransform(&previous);
        }
    }
    pub(crate) fn nav_icon(
        &mut self,
        key: &str,
        x: f32,
        y: f32,
        extent: f32,
        quiet: bool,
        moving: bool,
    ) {
        self.draw_colored(key, x, y, extent, quiet, moving, 1.);
    }
    pub(crate) fn colored_icon(
        &mut self,
        key: &str,
        x: f32,
        y: f32,
        extent: f32,
        quiet: bool,
        opacity: f32,
    ) {
        self.draw_colored(key, x, y, extent, quiet, false, opacity);
    }
    fn draw_colored(
        &mut self,
        key: &str,
        x: f32,
        y: f32,
        extent: f32,
        quiet: bool,
        moving: bool,
        opacity: f32,
    ) {
        // Sample in physical pixels once. During the short hover/selection
        // tween, scale the cached middle pose, including its transparent
        // gutter, about the same fractional centre. No texture per frame.
        let edge = extent * (32. / 30.);
        let reference = if moving { 20. * (32. / 30.) } else { edge };
        let (mut rect, pixels, filter) = icon_scale::Footprint::place(x, y, reference, self.scale);
        if moving {
            let zoom = edge / reference;
            rect = r(
                x + (rect.x - x) * zoom,
                y + (rect.y - y) * zoom,
                rect.w * zoom,
                rect.h * zoom,
            );
        }
        if let Some(img) = self.art(
            key,
            None,
            None,
            pixels,
            quiet,
            (reference * self.scale <= 96.).then_some(filter),
        ) {
            unsafe {
                self.target.DrawBitmap(
                    &img,
                    Some(&rect.d2d()),
                    opacity.clamp(0., 1.),
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                )
            }
        }
    }
    fn paint_icon(
        &mut self,
        key: &str,
        tint: Option<u32>,
        external: Option<&str>,
        x: f32,
        y: f32,
        size: f32,
    ) -> bool {
        if size <= 0. {
            return false;
        }
        let (dest, side, footprint) =
            if external.is_none() && (8.0..=96.).contains(&(size * self.scale)) {
                let (dest, side, filter) = icon_scale::Footprint::place(x, y, size, self.scale);
                (dest, side, Some(filter))
            } else {
                let (dest, side) = icon_scale::bounds(x, y, size, self.scale);
                (dest, side, None)
            };
        let Some(img) = self.art(key, tint, external, side, false, footprint) else {
            return false;
        };
        unsafe {
            self.target.DrawBitmap(
                &img,
                Some(&dest.d2d()),
                1.,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            )
        }
        true
    }
    pub fn entry(&mut self, e: &Entry, x: f32, y: f32, size: f32, p: Palette) {
        if (e.id.starts_with("system:") || e.id.starts_with("command:"))
            && self.paint_icon(
                if e.action == "devices" {
                    "system:network"
                } else {
                    &e.id
                },
                None,
                None,
                x,
                y,
                size * (32. / 30.),
            )
        {
            return;
        }
        if !e.icon.is_empty() && self.paint_icon(&e.id, None, Some(&e.icon), x, y, size) {
            return;
        }
        if e.file() {
            if e.is_directory {
                self.icon("feature:folder", x, y, size, None);
            } else {
                // A favorite can have a friendly title with no extension.
                let filename = match &e.source {
                    crate::model::Source::Favorite { file_name, .. } if !file_name.is_empty() => {
                        file_name
                    }
                    _ => &e.name,
                };
                self.file_mark(filename, x, y, size);
            }
            return;
        }
        let mark = match e.kind.as_str() {
            "todo" => Some("command:todo"),
            "clipboard" => Some("feature:clipboardText"),
            "text" => Some("command:favorites"),
            "script" => Some("feature:clipboardCode"),
            _ => None,
        };
        if let Some(key) = mark {
            self.icon(key, x, y, size, None);
            return;
        }
        let (glyph, tint) = {
            match e.kind.as_str() {
                "tool" => (
                    if e.id.contains("taskmanager") || e.name == "任务管理器" {
                        "taskmgr"
                    } else {
                        "terminal"
                    },
                    p.ink,
                ),
                "environment" => {
                    self.environment_mark(x, y, size, &e.name);
                    self.icon("env", x, y, size * 0.68, Some(0xffffff));
                    return;
                }
                _ => {
                    use unicode_segmentation::UnicodeSegmentation;
                    let mut parts = e.name.split_whitespace();
                    let first = parts.next().unwrap_or("");
                    let acronym = (2..=3).contains(&first.len())
                        && first.bytes().all(|c| c.is_ascii_uppercase());
                    let key = if acronym { first } else { &e.id };
                    let seed = key
                        .encode_utf16()
                        .fold(0u16, |a, c| a.wrapping_mul(31).wrapping_add(c));
                    let mut text = if acronym {
                        first.into()
                    } else {
                        first.graphemes(true).next().unwrap_or("").to_uppercase()
                    };
                    if !acronym && first.starts_with(|ch: char| ch.is_ascii_alphabetic()) {
                        if let Some(second) = parts
                            .next()
                            .filter(|s| s.starts_with(|ch: char| ch.is_ascii_alphabetic()))
                        {
                            text.push_str(
                                &second.graphemes(true).next().unwrap_or("").to_uppercase(),
                            );
                        }
                    }
                    let b = r(x - size / 2., y - size / 2., size, size);
                    self.round(
                        b,
                        size * 0.24,
                        [0x355d9f, 0x2b736d, 0x68548e, 0x49617e][seed as usize % 4],
                    );
                    let fit = (size * 0.82 / self.measure(&text, size * 0.57, 600).max(1.)).min(1.);
                    self.center(b, &text, size * 0.57 * fit, 600, 0xffffff);
                    return;
                }
            }
        };
        self.icon(
            glyph,
            x,
            y,
            if e.kind == "tool" {
                size
            } else {
                size.min(23.)
            },
            Some(tint),
        );
    }
}

#[test]
fn launcher_keeps_hot_layouts_and_coloured_badges_but_releases_the_frame() {
    use windows_sys::Win32::System::Com::*;
    unsafe { assert!(CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) >= 0) }
    {
        let mut c = Canvas::new(88, 48, 1., &crate::data::fonts()).unwrap();
        c.start(0xffffff);
        c.icon("feature:apps", 22., 24., 18., Some(0x172133));
        c.icon("feature:apps", 66., 24., 18., None);
        assert!(c.finish());
        let pixels = c.snapshot().unwrap();
        let mut opaque = std::collections::HashSet::new();
        for row in pixels.chunks_exact(88 * 4) {
            assert_eq!(&row[..44 * 4], &row[44 * 4..]);
            for pixel in row[..44 * 4].chunks_exact(4) {
                opaque.insert(pixel);
            }
        }
        assert!(opaque.len() > 8);
        assert_eq!(c.images.len(), 1);
        c.measure("过期行", 14., 400);
        for i in 0..415 {
            c.measure(&format!("切换 {i}"), 14., 400);
            if i % 7 == 0 {
                c.measure("在用行", 14., 400);
            }
        }
        assert!(c.text_cache.len() <= 380);
        assert!(c.text_cache.keys().any(|k| k.txt == "在用行"));
        assert!(!c.text_cache.keys().any(|k| k.txt == "过期行"));
        assert!(c.neutralize(0xffffff) && c.neutral_frame());
    }
    unsafe { CoUninitialize() }
}
