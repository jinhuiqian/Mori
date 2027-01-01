use super::*;
mod pan;
mod windows;
use self::windows::Windows;
use crate::{
    capture::{
        editor::calculate,
        geometry::{mori_capture_allowed, mori_capture_clip},
    },
    graphics::Buffer,
};
#[derive(Clone, Copy)]
struct Drag {
    prior: Rect,
    rect: Rect,
    at: Point,
    handle: i32,
}
#[derive(Default)]
struct Crop {
    rect: Rect,
    drag: Option<Drag>,
}
impl Crop {
    fn hit(&self, p: Point, dpi: f32) -> i32 {
        let r = self.rect;
        if r.right <= r.left || r.bottom <= r.top {
            return -1;
        }
        let inside = p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom;
        let mut tolerance = 6. * dpi as f64;
        if inside {
            // Keep the centre draggable even for a tiny icon or a single line.
            tolerance = tolerance.min(f64::from((r.right - r.left).min(r.bottom - r.top)) * 0.25);
        }
        let i = calculate(
            0,
            &[
                r.left as f64,
                r.top as f64,
                r.right as f64,
                r.bottom as f64,
                p.x as f64,
                p.y as f64,
                tolerance,
            ],
        )
        .unwrap()[0] as i32;
        if i < 0 && inside {
            8
        } else {
            i
        }
    }
    fn start(&mut self, p: Point, dpi: f32) {
        let prior = self.rect;
        let mut handle = self.hit(p, dpi);
        if handle < 0 {
            self.rect = Rect {
                left: p.x,
                right: p.x,
                top: p.y,
                bottom: p.y,
            };
            handle = 4
        }
        self.drag = Some(Drag {
            prior,
            rect: self.rect,
            at: p,
            handle,
        });
    }
    fn nudge(&mut self, key: u16, large: bool, size: Size) -> bool {
        if self.drag.is_some() || self.rect == Rect::default() {
            return false;
        }
        let step = if large { 10. } else { 1. };
        let (x, y) = match key {
            VK_LEFT => (-step, 0.),
            VK_RIGHT => (step, 0.),
            VK_UP => (0., -step),
            VK_DOWN => (0., step),
            _ => return false,
        };
        let r = self.rect;
        if let Some([l, t, r, b]) = calculate(
            2,
            &[
                r.left as f64,
                r.top as f64,
                r.right as f64,
                r.bottom as f64,
                x,
                y,
                size.w as f64,
                size.h as f64,
            ],
        ) {
            self.rect = Rect {
                left: l as i32,
                top: t as i32,
                right: r as i32,
                bottom: b as i32,
            };
        }
        true
    }
    fn update(&mut self, p: Point, size: Size) {
        let Some(d) = self.drag else { return };
        let r = d.rect;
        // Mouse moves can arrive at touchpad polling speed. Use fixed inputs
        // instead of growing a short Vec for each drag update.
        let [l, t, x, b] = [r.left as f64, r.top as f64, r.right as f64, r.bottom as f64];
        let (w, h) = (size.w as f64, size.h as f64);
        let frame = if d.handle == 8 {
            calculate(
                2,
                &[
                    l,
                    t,
                    x,
                    b,
                    (p.x - d.at.x) as f64,
                    (p.y - d.at.y) as f64,
                    w,
                    h,
                ],
            )
        } else {
            calculate(
                1,
                &[l, t, x, b, p.x as f64, p.y as f64, d.handle as f64, w, h],
            )
        };
        if let Some([l, t, r, b]) = frame {
            self.rect = Rect {
                left: l as i32,
                top: t as i32,
                right: r as i32,
                bottom: b as i32,
            }
        }
    }
}
// Any previous and next selection include their edge grips and dimension
// badge. The first drag frame separately erases the window preview.
fn drag_damage(old: Rect, next: Rect, scale: f32) -> RECT {
    let dx = (156. * scale).ceil() as i32 + 2;
    let dy = (44. * scale).ceil() as i32 + 2;
    RECT {
        left: old.left.min(next.left) - dx,
        top: old.top.min(next.top) - dy,
        right: old.right.max(next.right) + dx,
        bottom: old.bottom.max(next.bottom) + dy,
    }
}
pub(super) struct Picker {
    raw: Buffer,
    dim: Buffer,
    frame: Buffer,
    origin: Point,
    size: Size,
    crop: Crop,
    targets: Windows,
    pub(super) editor: drawing::Editor,
    recognize_selection: bool,
    pub(super) modal: bool,
    pub(super) recipient: Option<files::Recipient>,
    pub(super) saving: Option<u64>,
    notice: Option<&'static str>,
    scale: f32,
    toolbar: Canvas,
    tip: Option<usize>,
    down: Option<usize>,
    hot: Option<usize>,
    qr: Option<qr::Panel>,
    pub(super) loupe: loupe::Loupe,
    panning: Option<pan::Drag>,
    page: Option<(Size, Option<&'static str>)>,
}
fn ui_text_scale() -> f32 {
    if cfg!(test) {
        1.
    } else {
        crate::window::text_scale()
    }
}
const TOOLTIP: usize = 0x784;
const NOTICE: usize = 0x786;
const TOOL_ANIMATION: usize = 0x78f;
// Operate in one BGRA word, with independent per-channel shifts. Both
// the screenshot and its dimmed view are opaque after this single pass.
fn dim_capture(raw: &mut [u8], dim: &mut [u8]) {
    debug_assert_eq!(raw.len(), dim.len());
    for (pixel, shade) in raw.chunks_exact_mut(4).zip(dim.chunks_exact_mut(4)) {
        let word = u32::from_le_bytes([pixel[0], pixel[1], pixel[2], pixel[3]]);
        pixel[3] = 255;
        let value = ((word & 0x00fe_fefe) >> 1) + 0xff07_0a0e;
        shade.copy_from_slice(&value.to_le_bytes());
    }
}
#[test]
fn capture_dimming_matches_each_original_channel() {
    let mut src: Vec<u8> = (0..=255u8)
        .flat_map(|n| [n, n.rotate_left(3), 255 - n, n])
        .collect();
    let mut dst = vec![0; src.len()];
    let before = src.clone();
    dim_capture(&mut src, &mut dst);
    for (i, c) in before.chunks_exact(4).enumerate() {
        assert_eq!(&src[i * 4..i * 4 + 4], &[c[0], c[1], c[2], 255]);
        assert_eq!(
            &dst[i * 4..i * 4 + 4],
            &[c[0] / 2 + 14, c[1] / 2 + 10, c[2] / 2 + 7, 255]
        );
    }
}
impl Picker {
    pub unsafe fn capture() -> Option<Self> {
        if cfg!(test) {
            return None;
        }
        let origin = Point {
            x: GetSystemMetrics(SM_XVIRTUALSCREEN),
            y: GetSystemMetrics(SM_YVIRTUALSCREEN),
        };
        let size = Size {
            w: GetSystemMetrics(SM_CXVIRTUALSCREEN),
            h: GetSystemMetrics(SM_CYVIRTUALSCREEN),
        };
        if !mori_capture_allowed(size.w, size.h, false) {
            return None;
        }
        let targets = Windows::snapshot(origin, size);
        let raw = Buffer::alloc(size.w, size.h).ok()?;
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return None;
        }
        let ok = BitBlt(
            raw.dc,
            0,
            0,
            size.w,
            size.h,
            screen,
            origin.x,
            origin.y,
            SRCCOPY | CAPTUREBLT,
        );
        ReleaseDC(null_mut(), screen);
        if ok == 0 {
            return None;
        }
        let mut p = Self::new(raw, origin, size, GetDpiForSystem().max(96) as f32 / 96.)?;
        p.targets = targets;
        Some(p)
    }
    unsafe fn new(mut raw: Buffer, origin: Point, size: Size, scale: f32) -> Option<Self> {
        let mut dim = Buffer::alloc(size.w, size.h).ok()?;
        dim_capture(raw.pixels(), dim.pixels());
        let scale = scale.min((size.w as f32 - 8.) / 320.).max(0.1);
        let text_scale = ui_text_scale();
        let toolbar = Canvas::new(
            (drawing::width_limit(text_scale) * scale).round() as i32,
            (drawing::MAX_HEIGHT * scale).round() as i32,
            scale,
            &font_root(),
        )
        .ok()?;
        let mut editor = drawing::Editor::default();
        editor.toolbar_scale = text_scale;
        editor.available_width = size.w as f32 / scale - 24.;
        Some(Self {
            raw,
            dim,
            frame: Buffer::alloc(size.w, size.h).ok()?,
            origin,
            size,
            scale,
            toolbar,
            tip: None,
            down: None,
            hot: None,
            qr: None,
            loupe: Default::default(),
            panning: None,
            page: None,
            crop: Default::default(),
            editor,
            targets: Default::default(),
            recognize_selection: false,
            modal: false,
            recipient: None,
            saving: None,
            notice: None,
        })
    }
    pub(super) unsafe fn problem(&mut self, w: HWND, reason: &'static str) {
        self.notice = Some(reason);
        self.tip = None;
        self.loupe.clear(w);
        KillTimer(w, TOOLTIP);
        SetTimer(w, NOTICE, 3200, None);
        InvalidateRect(w, null(), 0);
    }
    pub fn motion(&mut self, enabled: bool) {
        self.editor.motion = enabled;
        self.targets.motion = enabled
    }
    pub fn for_action(mut self, slot: usize) -> Self {
        self.editor.record_only = slot == 2;
        self.recognize_selection = slot == 3;
        self
    }
    fn take_ocr_selection(&mut self) -> bool {
        let b = self.crop.rect;
        b.right - b.left >= 3
            && b.bottom - b.top >= 3
            && std::mem::take(&mut self.recognize_selection)
    }
    pub fn record_area(&self) -> Option<(Point, Size, bool, bool)> {
        if self.page.is_some() || self.editor.has_marks() || self.crop.drag.is_some() {
            return None;
        }
        let r = self.crop.rect;
        Some((
            Point {
                x: self.origin.x + r.left,
                y: self.origin.y + r.top,
            },
            Size {
                w: r.right - r.left,
                h: r.bottom - r.top,
            },
            self.editor.countdown,
            !self.editor.no_ripples,
        ))
    }
    pub unsafe fn from_long(image: Image, note: Option<&'static str>) -> Option<Self> {
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        let m = MonitorFromPoint(
            POINT {
                x: image.at.x,
                y: image.at.y,
            },
            MONITOR_DEFAULTTONEAREST,
        );
        if GetMonitorInfoW(m, &mut mi) == 0 {
            return None;
        }
        let b = mi.rcWork;
        let size = image.size;
        if size.w < 1
            || size.h < 1
            || size.w as usize * size.h as usize > 64_000_000
            || image.bits.len() != size.w as usize * size.h as usize * 4
        {
            return None;
        }
        let mut raw = Buffer::alloc(size.w, size.h).ok()?;
        raw.pixels().copy_from_slice(&image.bits);
        drop(image.bits);
        let mut dx = 96;
        let mut dy = 96;
        GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let scale = (dx as f32 / 96.)
            .min((b.right - b.left - 50) as f32 / 320.)
            .max(0.1);
        let text_scale = ui_text_scale();
        let tw = (drawing::width_limit(text_scale) * scale).round() as i32;
        let th = (drawing::MAX_HEIGHT * scale).round().max(1.) as i32;
        let width = (size.w + 20).max(tw + 12).min(b.right - b.left - 24);
        let mut editor = drawing::Editor::default();
        editor.still = true;
        editor.options_above = true;
        editor.toolbar_scale = text_scale;
        editor.available_width = width as f32 / scale - 12.;
        let (bar, _, main) = editor.bar_size();
        let max_total = main + if bar < 480. { 94. } else { 54. };
        let page = Size {
            w: width,
            h: (size.h + ((max_total + 29.) * scale).ceil() as i32 + 6).min(b.bottom - b.top - 24),
        };
        editor.view_offset = Point {
            x: ((size.w - page.w) / 2).min(0),
            y: 0,
        };
        Some(Self {
            origin: Point {
                x: b.left + (b.right - b.left - page.w) / 2,
                y: b.top + (b.bottom - b.top - page.h) / 2,
            },
            size,
            raw,
            dim: Buffer::alloc(1, 1).ok()?,
            frame: Buffer::alloc(page.w, page.h).ok()?,
            crop: Crop {
                rect: Rect {
                    left: 0,
                    top: 0,
                    right: size.w,
                    bottom: size.h,
                },
                drag: None,
            },
            editor,
            targets: Default::default(),
            recognize_selection: false,
            modal: false,
            recipient: None,
            saving: None,
            notice: None,
            scale,
            toolbar: Canvas::new(tw, th, scale, &font_root()).ok()?,
            tip: None,
            down: None,
            hot: None,
            qr: None,
            loupe: Default::default(),
            panning: None,
            page: Some((page, note)),
        })
    }
    pub fn bounds(&self) -> (Point, Size) {
        (self.origin, self.page.map_or(self.size, |p| p.0))
    }
    fn fit_screen(&mut self, screen: Rect) {
        let width = (screen.right - screen.left).max(1) as f32;
        let scale = self
            .targets
            .scale_on(screen)
            .unwrap_or(self.scale)
            .min((width - 8.) / 320.)
            .max(0.1);
        // Keep all capture and annotation coordinates in physical pixels.
        // Reallocate only the small overlay when its monitor changes DPI.
        if scale != self.scale {
            let w = (drawing::width_limit(self.editor.toolbar_scale) * scale).round() as i32;
            let h = (drawing::MAX_HEIGHT * scale).round() as i32;
            if let Ok(canvas) = Canvas::new(w, h, scale, &font_root()) {
                self.toolbar = canvas;
                self.scale = scale;
                self.hot = None;
                self.tip = None;
            }
        }
        self.editor.available_width = width / self.scale - 24.;
        self.editor.options_above = self.toolbar_anchor(screen, self.editor.bar_size()).1;
    }
    fn toolbar_anchor(&self, display: Rect, (width, _, main): (f32, f32, f32)) -> (i32, bool) {
        let px = |v: f32| (v * self.scale).round() as i32;
        let reserve = if self.editor.record_only {
            0.
        } else if width < 480. {
            94.
        } else {
            54.
        };
        let needed = px(main + reserve) + px(10.) + px(12.);
        let r = self.crop.rect;
        let below = display.bottom - r.bottom;
        let above = r.top - display.top;
        // Prefer the entire toolbar outside the selection. When the selection
        // fills the screen, dock to the roomier edge and expand back inwards.
        if below >= needed {
            (r.bottom + px(10.), false)
        } else if above >= needed {
            (r.top - px(10.) - px(main), true)
        } else if below >= above {
            // If the strip would straddle the bottom edge, dock it just
            // inside the selection instead. Keep the resize grips exposed.
            let edge = display.bottom - px(12.) - px(main);
            if edge >= r.bottom + px(8.) {
                (edge, true)
            } else {
                ((r.bottom - px(10.) - px(main)).min(edge), true)
            }
        } else {
            let edge = display.top + px(12.);
            if edge + px(main) <= r.top - px(8.) {
                (edge, false)
            } else {
                ((r.top + px(10.)).max(edge), false)
            }
        }
    }
    fn toolbar_rect(&self) -> RECT {
        let size = self.editor.bar_size();
        let px = |v: f32| (v * self.scale).round() as i32;
        let (w, h) = (px(size.0), px(size.1));
        let (x, y) = if let Some((page, _)) = self.page {
            ((page.w - w) / 2, (page.h - h - 5).max(0))
        } else {
            let r = self.crop.rect;
            let display = self.targets.selected(r, self.size);
            let edge = px(12.);
            let (main_top, _) = self.toolbar_anchor(display, size);
            let y = main_top
                - if self.editor.options_above {
                    h - px(size.2)
                } else {
                    0
                };
            (
                (r.right - w).clamp(
                    display.left + edge,
                    (display.right - w - edge).max(display.left + edge),
                ),
                y.clamp(
                    display.top + edge,
                    (display.bottom - h - edge).max(display.top + edge),
                ),
            )
        };
        RECT {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        }
    }
    fn position(&self) -> Point {
        let b = self.toolbar_rect();
        Point {
            x: b.left,
            y: b.top,
        }
    }
    unsafe fn invalidate_toolbar(&self, w: HWND, hints: bool) {
        let mut b = self.toolbar_rect();
        let (x, y) = if hints {
            (
                (152. * self.scale).ceil() as i32,
                (36. * self.scale).ceil() as i32,
            )
        } else {
            (1, 1)
        };
        b.left -= x;
        b.top -= y;
        b.right += x;
        b.bottom += y;
        InvalidateRect(w, &b, 0);
    }
    fn button(&self, p: Point) -> Option<usize> {
        if self.crop.drag.is_some() || self.crop.rect == Rect::default() {
            return None;
        }
        let b = self.toolbar_rect();
        if p.x < b.left || p.x >= b.right || p.y < b.top || p.y >= b.bottom {
            return None;
        }
        let x = (p.x - b.left) as f32 / self.scale;
        let y = (p.y - b.top) as f32 / self.scale;
        self.editor.hover(x, y)
    }
    fn pointer(&self, cursor: Point) -> *const u16 {
        if self.saving.is_some() {
            return IDC_APPSTARTING;
        }
        if self.modal {
            return IDC_ARROW;
        }
        if self.panning.is_some()
            || self.button(cursor).is_some()
            || (self.page.is_some() && self.pan_at(cursor).is_some())
        {
            return IDC_HAND;
        }
        let offset = self.editor.view_offset;
        let p = Point {
            x: cursor.x + offset.x,
            y: cursor.y + offset.y,
        };
        let h = if let Some(edge) = self.editor.text_handle(p) {
            edge
        } else {
            let hit = self.crop.hit(p, self.scale);
            if hit == 8 && self.over_picture(cursor) {
                return self.editor.pointer(p, self.page.is_none());
            }
            if self.page.is_some() {
                return IDC_ARROW;
            }
            hit
        };
        match h {
            0 | 4 => IDC_SIZENWSE,
            2 | 6 => IDC_SIZENESW,
            1 | 5 => IDC_SIZENS,
            3 | 7 => IDC_SIZEWE,
            8 => IDC_SIZEALL,
            _ => IDC_CROSS,
        }
    }
    pub fn pixels(&mut self) -> Option<Image> {
        unsafe { self.editor.finish_text(true) }
        self.selected_image(true)
    }
    fn selected_image(&mut self, marks: bool) -> Option<Image> {
        let r = mori_capture_clip(self.crop.rect, Point::default(), self.size);
        if r == Rect::default() || self.crop.drag.is_some() {
            return None;
        }
        let w = r.right - r.left;
        let h = r.bottom - r.top;
        if marks && self.editor.has_marks() {
            let canvas = self.editor.render(r, self.size.w, &mut self.raw)?;
            let mut bits = canvas.snapshot()?.to_vec();
            for pixel in bits.chunks_exact_mut(4) {
                pixel[3] = 255
            }
            return Some(Image {
                size: Size { w, h },
                at: Point {
                    x: self.origin.x + r.left,
                    y: self.origin.y + r.top,
                },
                bits,
            });
        }
        let mut bits = Vec::with_capacity((w * h * 4) as usize);
        let src = self.raw.pixels();
        for y in r.top..r.bottom {
            let i = ((y * self.size.w + r.left) * 4) as usize;
            bits.extend_from_slice(&src[i..i + w as usize * 4]);
        }
        Some(Image {
            size: Size { w, h },
            at: Point {
                x: self.origin.x + r.left,
                y: self.origin.y + r.top,
            },
            bits,
        })
    }
    pub(super) unsafe fn qr_action(
        &mut self,
        w: HWND,
        id: usize,
        privacy: &std::sync::atomic::AtomicU64,
    ) -> Option<(u64, String)> {
        let epoch = privacy.load(std::sync::atomic::Ordering::Acquire);
        if id == 15 && self.qr.is_none() {
            self.loupe.clear(w);
            let image = self.selected_image(false)?;
            self.qr = qr::Panel::new(w, image, epoch, self.scale);
            InvalidateRect(w, null(), 0);
            return None;
        }
        self.qr.as_mut()?.claim(id, epoch)
    }
    pub(super) unsafe fn qr_failed(&mut self, w: HWND, id: usize) {
        if let Some(panel) = &mut self.qr {
            panel.failed(id);
            InvalidateRect(w, null(), 0);
        }
    }
    unsafe fn paint(&mut self, w: HWND) {
        let preview =
            self.page.is_none() && self.crop.rect == Rect::default() && self.crop.drag.is_none();
        let region = if preview {
            CreateRectRgn(0, 0, 0, 0)
        } else {
            null_mut()
        };
        let clipped = !region.is_null() && GetUpdateRgn(w, region, 0) == COMPLEXREGION;
        let mut ps = zeroed();
        let dc = BeginPaint(w, &mut ps);
        if !dc.is_null() {
            self.editor.moving_bar = false;
            let saved = if clipped { SaveDC(self.frame.dc) } else { 0 };
            if saved != 0 {
                ExtSelectClipRgn(self.frame.dc, region, RGN_AND);
            }
            self.present(dc, ps.rcPaint);
            if saved != 0 {
                RestoreDC(self.frame.dc, saved);
            }
            if self.editor.moving_bar && !self.modal {
                SetTimer(w, TOOL_ANIMATION, 12, None);
            }
        }
        EndPaint(w, &ps);
        if !region.is_null() {
            DeleteObject(region);
        }
    }
    // The dim screen, clear selection and floating controls must become
    // visible together. Reuse one viewport-sized surface until the picker closes.
    unsafe fn present(&mut self, target: HDC, dirty: RECT) {
        let (x, y) = (dirty.left, dirty.top);
        let (width, height) = (dirty.right - x, dirty.bottom - y);
        if width <= 0 || height <= 0 {
            return;
        }
        let dc = self.frame.dc;
        let saved = SaveDC(dc);
        if saved == 0 {
            return;
        }
        IntersectClipRect(dc, x, y, dirty.right, dirty.bottom);
        self.paint_into(dc);
        if self.modal {
            if let Ok(mut tint) = Buffer::alloc(1, 1) {
                tint.pixels().copy_from_slice(&[0, 0, 0, 255]);
                let size = self.bounds().1;
                GdiAlphaBlend(
                    dc,
                    0,
                    0,
                    size.w,
                    size.h,
                    tint.dc,
                    0,
                    0,
                    1,
                    1,
                    BLENDFUNCTION {
                        BlendOp: AC_SRC_OVER as u8,
                        BlendFlags: 0,
                        SourceConstantAlpha: 138,
                        AlphaFormat: 0,
                    },
                );
            }
        } else if let Some(qr) = &mut self.qr {
            qr.paint(dc);
        } else if self.notice.is_none() {
            self.loupe
                .draw(dc, &mut self.raw, self.origin, self.size, self.scale);
        }
        RestoreDC(dc, saved);
        BitBlt(target, x, y, width, height, dc, x, y, SRCCOPY);
    }
    unsafe fn capture_hint(&mut self, dc: HDC, area: Rect, preview: bool) {
        let s = self.scale;
        let px = |v: f32| (v * s).round() as i32;
        let screen = self.targets.selected(area, self.size);
        let text = if preview {
            if self.editor.record_only {
                "单击选窗或拖动框选录屏区域".into()
            } else {
                "单击选窗 · 拖动框选 · C 取色".into()
            }
        } else {
            format!("{} × {}", area.right - area.left, area.bottom - area.top)
        };
        let c = &mut self.toolbar;
        let size = if preview { 12.5 } else { 12. };
        let width = (c.measure(&text, size, 500) + if preview { 28. } else { 16. }).ceil();
        let height = if preview { 36. } else { 24. };
        let (w, h) = (px(width), px(height));
        let b = r(0., 0., width, height);
        let radius = if preview { 12. } else { 7. };
        c.start_transparent();
        c.round(b, radius, 0x14151b);
        c.rim(b, radius, 0xffffff, 0.14);
        c.center(b, &text, size, 500, 0xf4f4f6);
        if !c.finish() {
            return;
        }
        let (x, y) = if preview {
            (screen.left + px(24.), screen.bottom - px(24.) - h)
        } else {
            (
                (area.left.max(screen.left + px(4.)))
                    .min((screen.right - w - px(4.)).max(screen.left)),
                (area.top - px(29.)).max(screen.top + px(4.)),
            )
        };
        c.composite(dc, x, y, w, h);
    }
    unsafe fn paint_into(&mut self, dc: HDC) {
        let s = self.size;
        let hovering =
            self.page.is_none() && self.crop.rect == Rect::default() && self.crop.drag.is_none();
        let area = if hovering {
            self.targets.displayed().unwrap_or_default()
        } else {
            self.crop.rect
        };
        let state = SaveDC(dc);
        if let Some((page, _)) = self.page {
            let bg = CreateSolidBrush(bgr(0x101218));
            FillRect(
                dc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: page.w,
                    bottom: page.h,
                },
                bg,
            );
            DeleteObject(bg);
            IntersectClipRect(dc, 0, 0, page.w, self.view_height());
            let p = self.editor.view_offset;
            SetViewportOrgEx(dc, -p.x, -p.y, null_mut());
        } else {
            // Skip the selected interior when it will be copied from the source.
            let background = SaveDC(dc);
            if background != 0
                && area.right > area.left
                && area.bottom > area.top
                && !self.editor.has_marks()
            {
                ExcludeClipRect(dc, area.left, area.top, area.right, area.bottom);
            }
            BitBlt(dc, 0, 0, s.w, s.h, self.dim.dc, 0, 0, SRCCOPY);
            if background != 0 {
                RestoreDC(dc, background);
            }
        }
        let (x, y) = (area.left, area.top);
        let (width, height) = (area.right - x, area.bottom - y);
        if width > 0 && height > 0 {
            if !hovering && self.editor.has_marks() {
                if let Some(c) = self.editor.render(area, s.w, &mut self.raw) {
                    BitBlt(dc, x, y, width, height, c.dc(), 0, 0, SRCCOPY);
                }
            } else {
                BitBlt(dc, x, y, width, height, self.raw.dc, x, y, SRCCOPY);
            }
            if self.page.is_none() {
                let blue = CreateSolidBrush(bgr(0x3479ed));
                FrameRect(
                    dc,
                    &RECT {
                        left: x - 1,
                        top: y - 1,
                        right: area.right + 1,
                        bottom: area.bottom + 1,
                    },
                    blue,
                );
                if !hovering {
                    let mid_x = x + width / 2;
                    let mid_y = y + height / 2;
                    let d = (3. * self.scale).round() as i32;
                    for x in [x, mid_x, area.right] {
                        for y in [y, mid_y, area.bottom] {
                            if x == mid_x && y == mid_y {
                                continue;
                            }
                            let dot = RECT {
                                left: x - d,
                                top: y - d,
                                right: x + d + 1,
                                bottom: y + d + 1,
                            };
                            FillRect(dc, &dot, GetStockObject(WHITE_BRUSH) as _);
                            FrameRect(dc, &dot, blue);
                        }
                    }
                }
                DeleteObject(blue);
            }
            if !hovering {
                self.editor.guide(dc);
            }
            RestoreDC(dc, state);
            if self.page.is_none() {
                self.capture_hint(dc, area, hovering);
                if hovering {
                    return;
                }
            }
            if self.crop.drag.is_none() && (!self.editor.drawing() || !self.editor.editing().is_null()) {
                let at = self.position();
                if let Some((_, note)) = self.page {
                    self.draw_rails(dc);
                    let text = match note {
                        Some(note) => format!("{} × {}    {note}", s.w, s.h),
                        None => format!("{} × {}", s.w, s.h),
                    };
                    let width = self.editor.bar_width();
                    let c = &mut self.toolbar;
                    c.start_transparent();
                    c.set_text_scale(self.editor.toolbar_scale.clamp(1., 1.3));
                    c.text(
                        r(8., 0., width - 16., 21.),
                        &text,
                        12.,
                        500,
                        if note.is_some() { 0xffdfbf } else { 0xb0b7c6 },
                    );
                    if c.finish() {
                        let h = (21. * self.scale).round() as i32;
                        c.composite(dc, at.x, at.y - h, (width * self.scale).round() as i32, h);
                    }
                }
                let display = self.bounds().1;
                let c = &mut self.toolbar;
                self.editor.bar(c, self.hot);
                if c.finish() {
                    let px = |v: f32| (v * self.scale).round() as i32;
                    // One blend into the scratch frame. A binary GDI region
                    // would throw away the fractional alpha at each corner.
                    c.composite(
                        dc,
                        at.x,
                        at.y,
                        px(self.editor.bar_width()),
                        px(self.editor.height()),
                    );
                    if let Some(message) = self.saving.map(|_| "正在保存…").or(self.notice) {
                        let width = (c.measure(message, 13., 500) + 28.).ceil().min(316.);
                        let (tw, th) = (px(width), px(34.));
                        let x = at.x + (px(self.editor.bar_width()) - tw).max(0) / 2;
                        let above = at.y - th - px(7.);
                        let (top, bottom) = if self.page.is_some() {
                            (0, display.h)
                        } else {
                            let monitor = self.targets.selected(area, self.size);
                            (monitor.top, monitor.bottom)
                        };
                        let below = at.y + px(self.editor.height() + 7.);
                        // Keep retry information in the dimmed margin when possible.
                        let y = if (above < top || at.y >= area.bottom) && below + th <= bottom {
                            below
                        } else {
                            above.clamp(top, (bottom - th).max(top))
                        };
                        c.start_transparent();
                        c.round(r(0., 0., width, 34.), 9., 0x191a20);
                        c.center(r(0., 0., width, 34.), message, 13., 500, 0xffdfbf);
                        if c.finish() {
                            c.composite(dc, x, y, tw, th);
                        }
                    } else if let Some(i) = self
                        .tip
                        .filter(|i| Some(*i) == self.hot && self.down.is_none())
                    {
                        if let (Some(label), Some(b)) =
                            (self.editor.tooltip(i), self.editor.element(i))
                        {
                            let width = (c.measure(&label, 12., 500) + 20.).ceil().min(300.);
                            let (tw, th) = (px(width), px(28.));
                            let x = (at.x + px(b.mid().0) - tw / 2)
                                .clamp(2, (display.w - tw - 2).max(2));
                            let above = at.y - px(33.);
                            let y = if above >= 0 {
                                above
                            } else {
                                (at.y + px(self.editor.height() + 5.)).min(display.h - th - 2)
                            };
                            c.start_transparent();
                            c.round(r(0., 0., width, 28.), 6., 0x15161d);
                            c.center(r(0., 0., width, 28.), &label, 12., 500, 0xf6f8ff);
                            if c.finish() {
                                c.composite(dc, x, y, tw, th);
                            }
                        }
                    }
                }
            }
        } else {
            RestoreDC(dc, state);
        }
    }
    pub unsafe fn event(&mut self, w: HWND, msg: u32, wp: usize, lp: isize) -> Option<isize> {
        if (self.modal || self.saving.is_some())
            && matches!(
                msg,
                WM_ACTIVATE
                    | WM_CANCELMODE
                    | WM_MOUSEHWHEEL
                    | WM_MOUSEMOVE
                    | WM_MOUSEWHEEL
                    | WM_LBUTTONDOWN
                    | WM_LBUTTONUP
                    | WM_LBUTTONDBLCLK
                    | WM_RBUTTONUP
                    | WM_KEYDOWN
            )
        {
            return Some(0);
        }
        if msg == WM_TIMER && wp == TOOL_ANIMATION {
            KillTimer(w, TOOL_ANIMATION);
            if !self.modal
                && self.editor.moving_bar
                && self.crop.drag.is_none()
                && !self.editor.drawing()
            {
                self.invalidate_toolbar(w, false);
            }
            return Some(0);
        }
        if msg == WM_TIMER && wp == windows::STEP {
            self.targets.refresh(w, self.size, Instant::now());
            return Some(0);
        }
        if msg == WM_TIMER && wp == NOTICE {
            KillTimer(w, NOTICE);
            self.notice = None;
            InvalidateRect(w, null(), 0);
            return Some(0);
        }
        if msg == WM_TIMER && wp == TOOLTIP {
            KillTimer(w, TOOLTIP);
            if self.down.is_none() && self.hot.is_some() && self.tip != self.hot {
                self.tip = self.hot;
                self.invalidate_toolbar(w, true);
            }
            return Some(0);
        }
        if msg == WM_TIMER && wp == loupe::FEEDBACK {
            self.loupe.copied(w, None);
            return Some(0);
        }
        if let Some(qr) = &mut self.qr {
            match qr.event(w, msg, wp, lp) {
                qr::Event::Handled => return Some(0),
                qr::Event::Dismiss => {
                    self.qr = None;
                    self.hot = None;
                    InvalidateRect(w, null(), 0);
                    return Some(0);
                }
                qr::Event::Pass => {}
            }
        }
        let cursor = Point {
            x: lp as i16 as i32,
            y: (lp >> 16) as i16 as i32,
        };
        let offset = self.editor.view_offset;
        let mut p = Point {
            x: cursor.x + offset.x,
            y: cursor.y + offset.y,
        };
        if self.page.is_some()
            && self.editor.drawing()
            && matches!(msg, WM_MOUSEMOVE | WM_LBUTTONUP)
        {
            let page = self.bounds().1;
            p.x = p.x.clamp(offset.x, offset.x + (page.w - 1).max(0));
            p.y = p.y.clamp(offset.y, offset.y + self.view_height() - 1);
        }
        match msg {
            WM_COMMAND
                if !self.editor.editing().is_null()
                    && lp as HWND == self.editor.editing()
                    && (wp >> 16) as u32 == EN_CHANGE =>
            {
                PostMessageW(w, drawing::FIT_TEXT, lp as usize, 0);
            }
            WM_CTLCOLOREDIT
                if !self.editor.editing().is_null() && lp as HWND == self.editor.editing() =>
            {
                return Some(self.editor.edit_color(wp as HDC));
            }
            drawing::FIT_TEXT if wp != 0 && wp as HWND == self.editor.editing() => {
                if lp == 0 {
                    self.editor.fit_text(self.annotation_area());
                }
                self.invalidate_toolbar(w, false);
            }
            drawing::TEXT_WHEEL if wp != 0 && wp as HWND == self.editor.editing() => {
                if self.editor.wheel(lp as i16) {
                    self.invalidate_toolbar(w, false);
                }
            }
            WM_MOUSEWHEEL
                if self.page.is_none() && self.editor.editing().is_null()
                    && self.crop.drag.is_none()
                    && self.crop.rect != Rect::default()
                    && self.editor.wheel((wp >> 16) as i16) =>
            {
                InvalidateRect(w, null(), 0);
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL if self.page.is_some() => {
                let horizontal = msg == WM_MOUSEHWHEEL || GetKeyState(VK_SHIFT as i32) < 0;
                let step = (wp >> 16) as i16 as i32;
                if self.scroll_page(horizontal, if msg == WM_MOUSEHWHEEL { step } else { -step }) {
                    self.redraw_page(w);
                }
            }
            WM_ERASEBKGND => return Some(1),
            WM_PAINT => self.paint(w),
            drawing::END_TEXT if wp as HWND == self.editor.editing() => {
                if lp == 0 && self.editor.drawing() {
                    self.editor.cancel_edit();
                } else {
                    self.editor.finish_text(lp != 0);
                    SetFocus(w);
                }
                if GetCapture() == w {
                    ReleaseCapture();
                }
                InvalidateRect(w, null(), 0);
            }
            WM_SETCURSOR if wp as HWND == w => {
                let mut q: POINT = zeroed();
                if GetCursorPos(&mut q) == 0 || ScreenToClient(w, &mut q) == 0 {
                    return None;
                }
                let id = self.pointer(Point { x: q.x, y: q.y });
                SetCursor(LoadCursorW(null_mut(), id));
                return Some(1);
            }
            WM_MOUSEMOVE | WM_LBUTTONUP if self.panning.is_some() => {
                let changed = self.pan_to(self.panning.unwrap(), cursor);
                if msg == WM_LBUTTONUP {
                    self.panning = None;
                    if GetCapture() == w {
                        ReleaseCapture();
                    }
                }
                if changed || msg == WM_LBUTTONUP {
                    self.redraw_page(w);
                }
                return Some(0);
            }
            WM_MOUSEMOVE => {
                if self.page.is_none()
                    && self.crop.rect == Rect::default()
                    && self.crop.drag.is_none()
                {
                    if !self.targets.pending() {
                        self.fit_screen(self.targets.screen(cursor, self.size));
                    }
                    if self.targets.pending() {
                        if let Some(start) = self.targets.drag(cursor, self.scale) {
                            self.crop.start(start, self.scale);
                            InvalidateRect(w, null(), 0);
                        } else {
                            return Some(0);
                        }
                    } else if self
                        .targets
                        .hover(cursor, self.size, self.scale, Instant::now())
                    {
                        let now = Instant::now();
                        if self.targets.moving(now) && SetTimer(w, windows::STEP, 12, None) == 0 {
                            self.targets.refresh(
                                w,
                                self.size,
                                now + std::time::Duration::from_millis(150),
                            );
                        } else {
                            self.targets.refresh(w, self.size, now);
                        }
                    }
                }
                if self.editor.place_to(p, self.annotation_area(), self.scale) {
                    InvalidateRect(w, null(), 0);
                    return Some(0);
                }
                if self.editor.drawing() && !self.editor.editing().is_null() {
                    self.editor.update(p, self.annotation_area());
                    return Some(0);
                }
                let prev = self.hot;
                let erase_tip = self.tip.is_some();
                self.hot = self.button(cursor);
                if self.down == Some(drawing::SLIDER) {
                    self.editor
                        .slide((cursor.x - self.position().x) as f32 / self.scale);
                    InvalidateRect(w, null(), 0);
                    return Some(0);
                }
                if self.hot != prev {
                    self.tip = None;
                    KillTimer(w, TOOLTIP);
                    if self.down.is_none()
                        && self.hot.is_some_and(|i| self.editor.tooltip(i).is_some())
                    {
                        SetTimer(w, TOOLTIP, 500, None);
                    }
                }
                if self.page.is_none()
                    && self.hot.is_none()
                    && !self.editor.record_only
                    && (self.crop.rect == Rect::default() || !self.editor.selected())
                    && !self.editor.drawing()
                    && self.crop.drag.is_none()
                    && self.down.is_none()
                {
                    let avoid = (self.crop.rect != Rect::default()).then(|| {
                        let pos = self.position();
                        Rect {
                            left: pos.x,
                            top: pos.y,
                            right: pos.x + (self.editor.bar_width() * self.scale).ceil() as i32,
                            bottom: pos.y + (self.editor.height() * self.scale).ceil() as i32,
                        }
                    });
                    self.loupe
                        .follow(w, cursor, self.origin, self.size, self.scale, avoid);
                } else {
                    self.loupe.clear(w);
                }
                if self.editor.drawing() {
                    self.editor.update(p, self.annotation_area());
                    if self.page.is_none() {
                        let r = self.crop.rect;
                        let pad = (8. * self.scale).ceil() as i32;
                        InvalidateRect(
                            w,
                            &RECT {
                                left: r.left - pad,
                                top: r.top - pad,
                                right: r.right + pad,
                                bottom: r.bottom + pad,
                            },
                            0,
                        );
                        return Some(0);
                    }
                } else if self.crop.drag.is_some() {
                    let old = self.crop.rect;
                    self.crop.update(p, self.size);
                    if old != self.crop.rect {
                        let dirty = drag_damage(old, self.crop.rect, self.scale);
                        InvalidateRect(w, &dirty, 0);
                    }
                    return Some(0);
                } else {
                    if prev != self.hot {
                        self.invalidate_toolbar(w, erase_tip);
                    }
                    return Some(0);
                }
                InvalidateRect(w, null(), 0);
            }
            WM_LBUTTONDOWN => {
                if self.notice.take().is_some() {
                    KillTimer(w, NOTICE);
                }
                self.loupe.clear(w);
                self.tip = None;
                KillTimer(w, TOOLTIP);
                if self.page.is_none() && self.crop.rect == Rect::default() {
                    KillTimer(w, windows::STEP);
                    self.targets.press(cursor, self.size);
                    SetCapture(w);
                    InvalidateRect(w, null(), 0);
                    return Some(0);
                }
                if let Some(drag) = self.pan_at(cursor) {
                    if self.editor.editing().is_null() {
                        self.hot = None;
                        self.panning = Some(drag);
                        self.pan_to(drag, cursor);
                        SetCapture(w);
                        InvalidateRect(w, null(), 0);
                    }
                    return Some(0);
                }
                self.down = self.button(cursor);
                if self.down == Some(drawing::SLIDER) {
                    self.editor
                        .start_slider((cursor.x - self.position().x) as f32 / self.scale);
                    SetCapture(w);
                    InvalidateRect(w, null(), 0);
                    return Some(0);
                }
                if self.down.is_none() && self.editor.start_resize(p) {
                    SetCapture(w);
                    return Some(0);
                }
                let editing = !self.editor.editing().is_null();
                if !editing || !matches!(self.down, Some(19..=28)) {
                    self.editor.finish_text(true);
                    SetFocus(w);
                }
                if self.down.is_none() && editing {
                    InvalidateRect(w, null(), 0);
                    return Some(0);
                }
                if self.down.is_none() {
                    if self.over_picture(cursor)
                        && self.crop.hit(p, self.scale) == 8
                        && (self.editor.grab(p)
                            || self.editor.start_placement(p)
                            || self.editor.begin(w, p, self.annotation_area(), self.scale))
                    {
                        if !self.editor.editing().is_null() {
                            return Some(0);
                        }
                    } else if self.page.is_none() {
                        self.crop.start(p, self.scale)
                    }
                }
                SetCapture(w);
                InvalidateRect(w, null(), 0);
            }
            WM_LBUTTONUP => {
                if let Some(start) = self.targets.drag(cursor, self.scale) {
                    self.crop.start(start, self.scale);
                }
                if let Some(selected) = self.targets.release() {
                    self.crop.rect = selected;
                    if self.take_ocr_selection() {
                        dispatch(w, 2)
                    }
                } else if self.down == Some(drawing::SLIDER) {
                    self.editor
                        .slide((cursor.x - self.position().x) as f32 / self.scale);
                    self.editor.end_slider();
                    self.down = None;
                } else if self.editor.drawing() {
                    if !self.editor.finish_placement(w, p, self.annotation_area(), self.scale) {
                        self.editor.update(p, self.annotation_area());
                        self.editor.finish()
                    }
                } else if self.crop.drag.is_some() {
                    self.crop.update(p, self.size);
                    self.crop.drag = None;
                    self.crop.rect = mori_capture_clip(self.crop.rect, Point::default(), self.size);
                    if self.take_ocr_selection() {
                        dispatch(w, 2)
                    }
                } else if let Some(i) = self.down.take().filter(|v| Some(*v) == self.button(cursor))
                {
                    let height = self.page.map(|_| self.view_height());
                    if let Some(id) = self.editor.press(i) {
                        dispatch(w, id)
                    }
                    self.refresh_page_offset(height);
                    self.hot = None;
                }
                if self.page.is_none() && self.crop.rect != Rect::default() {
                    self.fit_screen(self.targets.selected(self.crop.rect, self.size));
                }
                ReleaseCapture();
                InvalidateRect(w, null(), 0);
            }
            WM_LBUTTONDBLCLK
                if self.over_picture(cursor)
                    && self.button(cursor).is_none()
                    && self.crop.hit(p, self.scale) == 8 =>
            {
                if !self
                    .editor
                    .rewrite(w, p, self.annotation_area(), self.scale)
                    && !self.editor.selected()
                {
                    dispatch(w, if self.editor.record_only { 31 } else { 1 })
                }
            }
            WM_CAPTURECHANGED if self.panning.take().is_some() => {
                self.redraw_page(w);
            }
            WM_CAPTURECHANGED if self.targets.pending() => {
                self.targets.release();
                InvalidateRect(w, null(), 0);
            }
            WM_CAPTURECHANGED if self.down == Some(drawing::SLIDER) => {
                self.editor.end_slider();
                self.down = None;
                InvalidateRect(w, null(), 0);
            }
            WM_CAPTURECHANGED if self.editor.drawing() || self.crop.drag.is_some() => {
                if let Some(drag) = self.crop.drag.take() {
                    self.crop.rect = drag.prior;
                } else {
                    self.editor.cancel_edit();
                }
                self.down = None;
                InvalidateRect(w, null(), 0);
            }
            WM_CAPTURECHANGED if self.down.take().is_some() => {
                InvalidateRect(w, null(), 0);
            }
            WM_KEYDOWN => {
                let key = wp as u16;
                let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
                let shift = GetKeyState(VK_SHIFT as i32) < 0;
                let plain = !ctrl
                    && GetKeyState(VK_MENU as i32) >= 0
                    && GetKeyState(VK_LWIN as i32) >= 0
                    && GetKeyState(VK_RWIN as i32) >= 0;
                let fresh = lp & (1 << 30) == 0;
                if self.panning.is_some() {
                    if key == VK_ESCAPE {
                        self.panning = None;
                        if GetCapture() == w {
                            ReleaseCapture();
                        }
                        self.redraw_page(w);
                    }
                    return Some(0);
                }
                if self.page.is_some()
                    && plain
                    && matches!(key, VK_PRIOR | VK_NEXT | VK_HOME | VK_END)
                {
                    let step = (self.view_height() - (32. * self.scale).round() as i32).max(1);
                    let amount = match key {
                        VK_PRIOR => -step,
                        VK_NEXT => step,
                        VK_HOME => i32::MIN,
                        _ => i32::MAX,
                    };
                    if self.scroll_page(false, amount) {
                        self.redraw_page(w);
                    }
                    return Some(0);
                }
                if plain
                    && self.page.is_none()
                    && self.editor.can_nudge()
                    && self.crop.nudge(key, shift, self.size)
                {
                    self.fit_screen(self.targets.selected(self.crop.rect, self.size));
                    self.loupe.clear(w);
                    InvalidateRect(w, null(), 0);
                    return Some(0);
                }
                if !fresh {
                    return Some(0);
                }
                if key == VK_ESCAPE {
                    self.editor.end_slider();
                    if let Some(d) = self.crop.drag.take() {
                        self.crop.rect = d.prior;
                    } else if !self.editor.cancel_edit() {
                        dispatch(w, 10);
                        return Some(0);
                    }
                    self.down = None;
                    if GetCapture() == w {
                        ReleaseCapture();
                    }
                    InvalidateRect(w, null(), 0);
                    return Some(0);
                }
                if self.editor.drawing() || self.crop.drag.is_some() {
                    return Some(0);
                }
                if plain && self.loupe.key(w, key, &mut self.raw, self.size) {
                    return Some(0);
                }
                let height = self.page.map(|_| self.view_height());
                if plain && self.crop.rect != Rect::default() && self.editor.quick_tool(key) {
                    self.refresh_page_offset(height);
                    self.loupe.clear(w);
                    self.hot = None;
                    InvalidateRect(w, null(), 0);
                    return Some(0);
                }
                match key {
                    VK_RETURN if self.editor.record_only => dispatch(w, 31),
                    VK_G if self.editor.record_only && plain => dispatch(w, 32),
                    VK_T if self.editor.record_only && plain => {
                        self.editor.countdown = !self.editor.countdown;
                        InvalidateRect(w, null(), 0);
                    }
                    _ if self.editor.record_only => {}
                    VK_DELETE | VK_BACK if plain => {
                        self.editor.delete_mark();
                        InvalidateRect(w, null(), 0);
                    }
                    VK_RETURN => dispatch(w, 1),
                    VK_Z | VK_Y if ctrl => {
                        self.editor
                            .press(if key == VK_Z && !shift { 11 } else { 12 });
                        InvalidateRect(w, null(), 0);
                    }
                    VK_O if plain => dispatch(w, 2),
                    VK_T if ctrl => dispatch(w, 4),
                    VK_C if ctrl => dispatch(w, 1),
                    VK_S if ctrl => dispatch(w, 3),
                    _ => return None,
                }
            }
            WM_CANCELMODE | WM_DISPLAYCHANGE | WM_RBUTTONUP | WM_CLOSE => dispatch(w, 10),
            WM_ACTIVATE
                if wp as u16 == WA_INACTIVE as u16
                    && (lp == 0 || GetWindow(lp as HWND, GW_OWNER) != w) =>
            {
                dispatch(w, 10)
            }
            _ => return None,
        }
        Some(0)
    }
}
#[test]
fn keyboard_nudge_clamps_and_escape_can_restore_the_previous_edit() {
    let size = Size { w: 160, h: 96 };
    let mut crop = Crop {
        rect: Rect {
            left: 4,
            top: 0,
            right: 104,
            bottom: 60,
        },
        drag: None,
    };
    assert!(crop.nudge(VK_LEFT, true, size));
    assert_eq!((crop.rect.left, crop.rect.right), (0, 100));
    assert!(crop.nudge(VK_DOWN, false, size));
    assert_eq!(crop.rect.top, 1);
    let before = crop.rect;
    crop.start(Point { x: 154, y: 86 }, 1.);
    crop.update(Point { x: 140, y: 80 }, size);
    assert_eq!(crop.drag.take().unwrap().prior, before);
    let mut editor = drawing::Editor::default();
    assert!(editor.quick_tool(VK_1));
    unsafe {
        assert!(editor.begin(null_mut(), Point { x: 20, y: 15 }, before, 1.));
    }
    editor.update(Point { x: 80, y: 45 }, before);
    assert!(editor.cancel_edit());
    assert!(!editor.has_marks());
    assert!(!editor.cancel_edit());
    assert!(editor.quick_tool(VK_0));
    assert!(!editor.selected());
}

#[cfg(test)]
#[test]
fn markup_clipboard_and_ocr_share_pixels() {
    unsafe {
        let size = Size { w: 1080, h: 530 };
        let mut source = Canvas::new(size.w, size.h, 1., &font_root()).unwrap();
        source.start(0xf1f4fa);
        source.round(r(92., 34., 896., 392.), 16., 0xffffff);
        source.text(r(144., 76., 700., 54.), "项目进展", 28., 700, 0x18233b);
        source.text(
            r(144., 133., 690., 34.),
            "请在周五前确认交付日期和负责人。",
            18.,
            400,
            0x425069,
        );
        for (i, (a, b, c)) in [
            ("任务", "负责人", "交付日期"),
            ("首页设计", "王小雨", "12 月 23 日"),
            ("文档校对", "李林", "12 月 25 日"),
        ]
        .into_iter()
        .enumerate()
        {
            let y = 198. + 56. * i as f32;
            if i == 0 {
                source.round(r(144., y, 784., 48.), 7., 0xf1f5fb)
            }
            for (x, value) in [(164., a), (493., b), (745., c)] {
                source.text(
                    r(x, y, 178., 48.),
                    value,
                    17.,
                    if i == 0 { 600 } else { 400 },
                    0x293751,
                )
            }
        }
        assert!(source.finish());
        let raw = Buffer::alloc(size.w, size.h).unwrap();
        BitBlt(raw.dc, 0, 0, size.w, size.h, source.dc(), 0, 0, SRCCOPY);
        let mut picker = Picker::new(raw, Point::default(), size, 1.).unwrap();
        picker.crop.rect = Rect {
            left: 108,
            top: 54,
            right: 953,
            bottom: 394,
        };
        let original = picker.pixels().unwrap();
        let mut stroke = |tool, x, y, u, v| {
            let e = &mut picker.editor;
            e.press(tool);
            assert!(e.begin(null_mut(), Point { x, y }, picker.crop.rect, 1.));
            e.update(Point { x: u, y: v }, picker.crop.rect);
            e.finish();
        };
        stroke(0, 725, 314, 855, 352);
        stroke(3, 654, 288, 716, 327);
        stroke(9, 493, 276, 547, 276);
        let redacted = picker.pixels().unwrap();
        assert_ne!(redacted.bits, original.bits);
        picker.editor.press(11);
        let undo = picker.pixels().unwrap();
        assert!(undo.bits != redacted.bits);
        picker.editor.press(12);
        let restored = picker.pixels().unwrap();
        assert!(restored.bits == redacted.bits);
        assert!(picker.editor.hit(25., 67.).is_none());
        let mut preview = Buffer::alloc(size.w, size.h).unwrap();
        picker.present(
            preview.dc,
            RECT {
                left: 0,
                top: 0,
                right: size.w,
                bottom: size.h,
            },
        );
        let pixels = preview.pixels();
        for yy in 264..284 {
            let i = (yy * size.w + 484) as usize * 4;
            let j = ((yy - 54) * 845 + 484 - 108) as usize * 4;
            assert!(pixels[i..i + 256] == restored.bits[j..j + 256])
        }
        if let Some(dir) = std::env::var_os("MORI_DESKTOP_TEST_FRAMES") {
            let mut bits = pixels.to_vec();
            for p in bits.chunks_exact_mut(4) {
                p[3] = 255
            }
            let data = Image {
                size,
                bits,
                at: Point::default(),
            }
            .png()
            .unwrap();
            std::fs::write(PathBuf::from(&dir).join("mori-editor.png"), data).unwrap();
            picker.notice = Some("剪贴板正忙，请重试。");
            picker.present(
                preview.dc,
                RECT {
                    left: 0,
                    top: 0,
                    right: size.w,
                    bottom: size.h,
                },
            );
            let mut bits = preview.pixels().to_vec();
            for p in bits.chunks_exact_mut(4) {
                p[3] = 255;
            }
            let result = Image {
                size,
                at: Point::default(),
                bits,
            }
            .png()
            .unwrap();
            std::fs::write(PathBuf::from(dir).join("capture-message.png"), result).unwrap();
            assert_eq!(
                picker.pixels().unwrap().bits,
                restored.bits,
                "feedback must not appear in the captured image"
            );
        }
        // Filters straddling a subsequently reduced crop stay bounded.
        stroke_after_resize(&mut picker);
    }
}
#[cfg(test)]
unsafe fn stroke_after_resize(picker: &mut Picker) {
    let crop = picker.crop.rect;
    picker.editor.press(10);
    picker
        .editor
        .begin(null_mut(), Point { x: 720, y: 180 }, crop, 1.);
    picker.editor.update(Point { x: 925, y: 370 }, crop);
    picker.editor.finish();
    picker.crop.rect = Rect {
        left: 510,
        top: 190,
        right: 774,
        bottom: 301,
    };
    assert_eq!(picker.pixels().unwrap().bits.len(), 264 * 111 * 4);
}
#[cfg(test)]
#[test]
fn capture_expands_styles_without_moving_actions_at_screen_edges() {
    let size = Size { w: 1200, h: 800 };
    let mut p = unsafe {
        Picker::new(
            Buffer::alloc(size.w, size.h).unwrap(),
            Point::default(),
            size,
            1.,
        )
        .unwrap()
    };
    for (left, dpi) in [(0, 1.), (568, 1.5)] {
        let screen = Rect {
            left,
            top: 0,
            right: size.w,
            bottom: size.h,
        };
        p.targets.screens = vec![screen];
        p.targets.scales = vec![dpi];
        for (top, bottom, above) in [(21, 354, false), (401, 782, true), (28, 764, true)] {
            p.crop.rect = Rect {
                left: left + 44,
                top,
                right: 1120,
                bottom,
            };
            p.fit_screen(screen);
            let center = |p: &Picker, i| {
                let b = p.editor.element(i).unwrap();
                let a = p.position();
                Point {
                    x: a.x + (b.mid().0 * dpi).round() as i32,
                    y: a.y + (b.mid().1 * dpi).round() as i32,
                }
            };
            let before = center(&p, 18);
            p.editor.press(3);
            let after = center(&p, 18);
            assert_eq!(p.editor.options_above, above);
            assert_eq!(after.x, before.x);
            assert!((after.y - before.y).abs() <= 1);
            let bar = p.toolbar_rect();
            assert!(
                bar.left >= left
                    && bar.right <= screen.right
                    && bar.top >= 0
                    && bar.bottom <= size.h
            );
            for i in [18, 3, 19, drawing::SLIDER] {
                assert_eq!(p.button(center(&p, i)), Some(i));
            }
            assert_eq!(center(&p, 19).y < after.y, above);
            p.editor.press(3);
        }
    }
}

#[cfg(test)]
#[test]
fn capture_toolbar_reflows_on_second_monitor_without_rescaling_the_selection() {
    let size = Size { w: 2240, h: 760 };
    let mut picker = unsafe {
        let raw = Buffer::alloc(size.w, size.h).unwrap();
        Picker::new(raw, Point::default(), size, 1.).unwrap()
    };
    let left = Rect {
        left: 0,
        top: 0,
        right: 1280,
        bottom: 720,
    };
    let right = Rect {
        left: 1280,
        top: 80,
        right: 2240,
        bottom: 760,
    };
    picker.targets.screens = vec![left, right];
    picker.targets.scales = vec![1., 1.5];
    picker.editor.press(3);
    picker.crop.rect = Rect {
        left: 1490,
        top: 160,
        right: 2070,
        bottom: 485,
    };
    let selected = picker.crop.rect;
    picker.fit_screen(picker.targets.selected(picker.crop.rect, size));
    assert_eq!(picker.scale, 1.5);
    let at = picker.position();
    let button = picker.editor.element(18).unwrap();
    let point = Point {
        x: at.x + (button.mid().0 * 1.5).round() as i32,
        y: at.y + (button.mid().1 * 1.5).round() as i32,
    };
    assert_eq!(picker.button(point), Some(18));
    assert!(at.x >= right.left && point.x < right.right && point.y < right.bottom);
    assert_eq!(picker.crop.rect, selected);
    picker.fit_screen(left);
    assert_eq!(picker.scale, 1.);
    assert_eq!(picker.crop.rect, selected);
    picker.targets.screens[1].top = 400;
    let across = Rect {
        left: 1210,
        top: 180,
        right: 1990,
        bottom: 520,
    };
    assert_eq!(
        picker.targets.selected(across, size),
        picker.targets.screens[1]
    );
}

#[cfg(test)]
#[test]
fn capture_presents_complete_frames_and_only_updates_the_dirty_area() {
    unsafe {
        let size = Size { w: 960, h: 600 };
        let mut raw = Buffer::alloc(size.w, size.h).unwrap();
        raw.pixels().fill(180);
        let mut picker = Picker::new(raw, Point::default(), size, 1.).unwrap();
        let full = RECT {
            left: 0,
            top: 0,
            right: size.w,
            bottom: size.h,
        };
        let mut screen = Buffer::alloc(size.w, size.h).unwrap();
        let sample = |b: &mut Buffer, x: usize| b.pixels()[(200 * size.w as usize + x) * 4];
        picker.crop.rect = Rect {
            left: 40,
            top: 80,
            right: 400,
            bottom: 360,
        };
        picker.present(screen.dc, full);
        let at = picker.position();
        let edge = |b: &mut Buffer, dx: usize| {
            b.pixels()[((at.y as usize) * size.w as usize + at.x as usize + dx) * 4]
        };
        assert_eq!(
            edge(&mut screen, 0),
            104,
            "the transparent corner shows the dimmed desktop"
        );
        let center = edge(&mut screen, 24);
        assert!(center < 85);
        assert!(
            (1..12).any(|dx| {
                let b = edge(&mut screen, dx);
                b > center && b < 104
            }),
            "the curved border retains partial coverage"
        );
        assert_eq!(
            (sample(&mut screen, 150), sample(&mut screen, 500)),
            (180, 104)
        );
        picker.crop.rect = Rect {
            left: 440,
            top: 80,
            right: 700,
            bottom: 360,
        };
        picker.present(screen.dc, RECT { left: 420, ..full });
        assert_eq!(
            (sample(&mut screen, 150), sample(&mut screen, 500)),
            (180, 180)
        );
        let dirty = drag_damage(
            Rect {
                left: 40,
                top: 80,
                right: 400,
                bottom: 360,
            },
            picker.crop.rect,
            picker.scale,
        );
        assert!(dirty.right < size.w && dirty.bottom < size.h);
        picker.present(screen.dc, dirty);
        assert_eq!(
            (sample(&mut screen, 150), sample(&mut screen, 500)),
            (104, 180)
        );
        assert_eq!(sample(&mut picker.raw, 150), 180);
    }
}
#[cfg(test)]
#[test]
fn capture_text_draw_move_and_reedit_use_the_same_frame() {
    unsafe {
        let size = Size { w: 900, h: 600 };
        let w = CreateWindowExW(
            WS_EX_TOOLWINDOW, wide("STATIC").as_ptr(), null(), WS_POPUP,
            0, 0, size.w, size.h, null_mut(), null_mut(), GetModuleHandleW(null()), null(),
        );
        assert!(!w.is_null());
        let mut raw = Buffer::alloc(size.w, size.h).unwrap();
        raw.pixels().fill(249);
        let mut picker = Picker::new(raw, Point::default(), size, 1.).unwrap();
        let area = Rect { left: 20, top: 20, right: 810, bottom: 370 };
        picker.crop.rect = area;
        picker.editor.press(7);
        let xy = |x: i32, y: i32| x as isize | ((y as isize) << 16);
        let bounds = |e| {
            let mut rect: RECT = zeroed();
            assert_ne!(GetWindowRect(e, &mut rect), 0);
            (rect.left, rect.top, rect.right, rect.bottom)
        };
        picker.event(w, WM_LBUTTONDOWN, 1, xy(400, 188));
        picker.event(w, WM_MOUSEMOVE, 1, xy(120, 88));
        assert!(picker.editor.editing().is_null());
        picker.event(w, WM_LBUTTONUP, 0, xy(120, 88));
        let edit = picker.editor.editing();
        assert_eq!(bounds(edit), (120, 88, 400, 188));
        SetWindowTextW(edit, wide("项目评审 · Mori 2027 年度计划").as_ptr());
        picker.editor.fit_text(area);
        assert_eq!(bounds(edit).2, 400);
        SendMessageW(edit, EM_SETSEL, 1, 3);
        let selection = || SendMessageW(edit, windows_sys::Win32::UI::Controls::EM_GETSEL, 0, 0);
        assert_eq!(picker.pointer(Point { x: 179, y: 86 }), IDC_SIZEALL);
        picker.event(w, WM_LBUTTONDOWN, 1, xy(179, 86));
        picker.event(w, WM_MOUSEMOVE, 1, xy(231, 110));
        picker.event(w, WM_LBUTTONUP, 0, xy(231, 110));
        assert_eq!(bounds(edit), (172, 112, 452, 212));
        assert_eq!(selection(), 0x30001);
        picker.event(w, drawing::TEXT_WHEEL, edit as usize, 120);
        assert_eq!(selection(), 0x30001);
        picker.editor.finish_text(true);
        picker.event(w, WM_LBUTTONDBLCLK, 1, xy(236, 126));
        let edit = picker.editor.editing();
        assert!(!edit.is_null());
        let caret = SendMessageW(edit, windows_sys::Win32::UI::Controls::EM_GETSEL, 0, 0);
        picker.editor.finish_text(false);
        assert_eq!(caret & 0xffff, caret >> 16);
        assert!(caret & 0xffff > 0 && caret & 0xffff < 6, "caret={caret}");
        // A click with minor pointer jitter creates an elastic caption.
        picker.event(w, WM_LBUTTONDOWN, 1, xy(80, 256));
        picker.event(w, WM_LBUTTONUP, 0, xy(82, 255));
        let edit = picker.editor.editing();
        let width = bounds(edit).2;
        SetWindowTextW(edit, wide("先检查版本，然后再确认发布时间").as_ptr());
        picker.editor.fit_text(area);
        assert!(bounds(edit).2 > width && bounds(edit).2 <= area.right);
        assert_eq!(SendMessageW(edit, windows_sys::Win32::UI::Controls::EM_GETLINECOUNT, 0, 0), 1);
        picker.editor.finish_text(true);
        assert_eq!(picker.crop.rect, area);
        let frame = picker.editor.render(area, size.w, &mut picker.raw).unwrap();
        let pixels = frame.snapshot().unwrap();
        let mut output = Buffer::alloc(area.right-area.left, area.bottom-area.top).unwrap();
        output.pixels().copy_from_slice(&pixels);
        output.fixture_frame("screenshot-text32.png");
        DestroyWindow(w);
    }
}

#[cfg(test)]
#[test]
fn live_text_grip_wins_over_crop_and_escape_only_reverts_drag() {
    unsafe {
        let size = Size { w: 800, h: 600 };
        let w = CreateWindowExW(
            WS_EX_TOOLWINDOW, wide("STATIC").as_ptr(), null(), WS_POPUP,
            0, 0, size.w, size.h, null_mut(), null_mut(), GetModuleHandleW(null()), null(),
        );
        assert!(!w.is_null());
        let raw = Buffer::alloc(size.w, size.h).unwrap();
        let mut picker = Picker::new(raw, Point::default(), size, 1.).unwrap();
        let area = Rect { left: 30, top: 30, right: 600, bottom: 350 };
        picker.crop.rect = area;
        picker.editor.press(7);
        assert!(picker.editor.begin(w, Point { x: 585, y: 140 }, area, 1.));
        let edit = picker.editor.editing();
        SetWindowTextW(edit, wide("保留输入").as_ptr());
        let bounds = || {
            let mut rect: RECT = zeroed();
            assert_ne!(GetWindowRect(edit, &mut rect), 0);
            (rect.left, rect.top, rect.right, rect.bottom)
        };
        let initial = bounds();
        assert_eq!(initial.2, area.right);
        let at = Point { x: initial.2, y: initial.1 };
        assert_eq!(picker.crop.hit(at, 1.), 3);
        assert_eq!(picker.pointer(at), IDC_SIZENESW);
        let xy = |x: i32, y: i32| x as isize | ((y as isize) << 16);
        assert_eq!(
            SendMessageW(edit, WM_NCHITTEST, 0, xy(at.x - 1, at.y + 1)),
            HTTRANSPARENT as isize
        );
        picker.event(w, WM_LBUTTONDOWN, 1, xy(at.x, at.y));
        picker.event(w, WM_MOUSEMOVE, 1, xy(at.x - 30, at.y + 12));
        let after = bounds();
        assert_eq!((after.0, after.3), (initial.0, initial.3));
        assert!(after.1 > initial.1 && after.2 < initial.2);
        picker.event(w, drawing::END_TEXT, edit as usize, 0);
        assert_eq!(bounds(), initial);
        assert_eq!(picker.crop.rect, area);
        assert_eq!(picker.editor.editing(), edit);
        assert_eq!(GetWindowTextLengthW(edit), 4);
        assert!(!picker.editor.drawing() && picker.crop.drag.is_none());
        picker.editor.finish_text(false);
        DestroyWindow(w);
    }
}

#[cfg(test)]
#[test]
fn reverse_drag_resize_and_pixels() {
    unsafe {
        let size = Size { w: 560, h: 240 };
        let mut raw = Buffer::alloc(size.w, size.h).unwrap();
        raw.pixels().fill(1);
        raw.pixels()[4 * (40 * 560 + 20)] = 251;
        let mut s = Picker::new(raw, Point { x: -560, y: -140 }, size, 1.)
            .unwrap()
            .for_action(3);
        assert!(!s.take_ocr_selection());
        s.crop.rect = Rect {
            left: 0,
            top: 0,
            right: 30,
            bottom: 20,
        };
        assert!(s.take_ocr_selection());
        assert!(!s.take_ocr_selection());
        s.crop.rect = Rect::default();
        s.crop.start(Point { x: 190, y: 160 }, 1.);
        s.crop.update(Point { x: 20, y: 40 }, size);
        s.crop.drag = None;
        assert_eq!(s.crop.hit(Point { x: 190, y: 160 }, 1.), 4);
        assert_eq!(s.pointer(Point { x: 190, y: 160 }), IDC_SIZENWSE);
        assert_eq!(s.pointer(Point { x: 22, y: 52 }), IDC_SIZEWE);
        assert_eq!(s.pointer(Point { x: 105, y: 52 }), IDC_SIZEALL);
        let tiny = Crop {
            rect: Rect {
                left: 1,
                top: 1,
                right: 11,
                bottom: 11,
            },
            drag: None,
        };
        assert_eq!(tiny.hit(Point { x: 6, y: 6 }, 2.), 8);
        assert_eq!(tiny.hit(Point { x: 2, y: 2 }, 2.), 0);
        s.crop.start(Point { x: 190, y: 160 }, 1.);
        s.crop.update(Point { x: 220, y: 150 }, size);
        s.crop.drag = None;
        let img = s.pixels().unwrap();
        assert_eq!(img.at, Point { x: -540, y: -100 });
        assert_eq!(img.size, Size { w: 200, h: 110 });
        assert_eq!(&img.bits[..4], &[251, 1, 1, 255]);
        assert_eq!(
            s.button(Point {
                x: s.position().x + ((s.editor.bar_width() - 38.) * s.scale) as i32,
                y: s.position().y + ((s.editor.height() - 24.) * s.scale) as i32
            }),
            Some(18)
        )
    }
}
