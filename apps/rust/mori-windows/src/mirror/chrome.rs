//! Two non-activating, alpha-composited layers. Border and tooltip rendering
//! is independent of frame delivery and never reads the phone texture.
use super::geometry::Chrome;
use std::{
    ffi::c_void,
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    slice,
    sync::OnceLock,
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{HWND, POINT, RECT, SIZE},
        Graphics::{Gdi::*, GdiPlus as gp},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    },
};

#[derive(Clone, Copy)]
struct BoxF {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}
impl BoxF {
    fn from(rect: RECT) -> Self {
        Self {
            x: rect.left as f32,
            y: rect.top as f32,
            w: (rect.right - rect.left) as f32,
            h: (rect.bottom - rect.top) as f32,
        }
    }
    fn inset(self, d: f32) -> Self {
        Self {
            x: self.x + d,
            y: self.y + d,
            w: self.w - 2. * d,
            h: self.h - 2. * d,
        }
    }
}

struct Path(*mut gp::GpPath);
impl Drop for Path {
    fn drop(&mut self) {
        unsafe {
            gp::GdipDeletePath(self.0);
        }
    }
}
impl Path {
    unsafe fn new() -> Option<Self> {
        let mut p = null_mut();
        if gp::GdipCreatePath(gp::FillModeAlternate, &mut p) == gp::Ok {
            Some(Self(p))
        } else {
            None
        }
    }
    unsafe fn round(&self, b: BoxF, radius: f32) {
        let d = (radius * 2.).min(b.w.min(b.h));
        let x = b.x + b.w - d;
        let y = b.y + b.h - d;
        gp::GdipStartPathFigure(self.0);
        for (left, top, angle) in [(b.x, b.y, 180.), (x, b.y, 270.), (x, y, 0.), (b.x, y, 90.)] {
            gp::GdipAddPathArc(self.0, left, top, d, d, angle, 90.);
        }
        gp::GdipClosePathFigure(self.0);
    }
    unsafe fn fill(&self, g: *mut gp::GpGraphics, color: u32) -> bool {
        let mut paint = null_mut();
        if gp::GdipCreateSolidFill(color, &mut paint) != gp::Ok {
            return false;
        }
        let ok = gp::GdipFillPath(g, paint.cast(), self.0) == gp::Ok;
        gp::GdipDeleteBrush(paint.cast());
        ok
    }
    unsafe fn stroke(&self, g: *mut gp::GpGraphics, color: u32) -> bool {
        let mut pen = null_mut();
        if gp::GdipCreatePen1(color, 1., gp::UnitWorld, &mut pen) != gp::Ok {
            return false;
        }
        let ok = gp::GdipDrawPath(g, pen, self.0) == gp::Ok;
        gp::GdipDeletePen(pen);
        ok
    }
}

unsafe fn ring(g: *mut gp::GpGraphics, bounds: RECT, radius: f32, fill: u32, line: u32) -> bool {
    let b = BoxF::from(bounds);
    let (Some(ring), Some(outline)) = (Path::new(), Path::new()) else {
        return false;
    };
    ring.round(b, radius);
    ring.round(b.inset(3.), (radius - 3.).max(1.));
    outline.round(b.inset(0.5), radius - 0.5);
    ring.fill(g, fill) && outline.stroke(g, line)
}

unsafe fn draw(pixels: *mut u8, size: SIZE, geometry: &Chrome, edge: bool, dark: bool) -> bool {
    const PARGB: i32 = 0x000e200b;
    let mut bitmap = null_mut();
    if gp::GdipCreateBitmapFromScan0(size.cx, size.cy, size.cx * 4, PARGB, pixels, &mut bitmap)
        != gp::Ok
    {
        return false;
    }
    let mut g = null_mut();
    if gp::GdipGetImageGraphicsContext(bitmap.cast(), &mut g) != gp::Ok {
        gp::GdipDisposeImage(bitmap.cast());
        return false;
    }
    gp::GdipSetSmoothingMode(g, gp::SmoothingModeAntiAlias);
    gp::GdipSetPixelOffsetMode(g, gp::PixelOffsetModeHighQuality);
    let scale = geometry.scale;
    let ok = if edge {
        ring(
            g,
            geometry.body,
            (28. * scale) as f32,
            0xff101114,
            0xc444474f,
        ) && ring(
            g,
            geometry.tools,
            (14. * scale) as f32,
            if dark { 0xff16161b } else { 0xffffffff },
            if dark { 0xff2c2c36 } else { 0xffe0e4ec },
        )
    } else if let Some(bg) = Path::new() {
        bg.round(
            BoxF {
                x: 0.5,
                y: 0.5,
                w: size.cx as f32 - 1.,
                h: size.cy as f32 - 1.,
            },
            (8. * scale) as f32,
        );
        bg.fill(g, 0xf816171c) && bg.stroke(g, 0xff3c3e4a)
    } else {
        false
    };
    gp::GdipFlush(g, gp::FlushIntentionFlush);
    gp::GdipDeleteGraphics(g);
    gp::GdipDisposeImage(bitmap.cast());
    ok
}

type Finish = unsafe extern "C" fn(*mut c_void, *mut u8, i32, i32);

#[no_mangle]
pub unsafe extern "C" fn mori_phone_paint(
    hwnd: HWND,
    origin: POINT,
    size: SIZE,
    geometry: &Chrome,
    dark: i32,
    partial: *mut i32,
    finish: Option<Finish>,
    ctx: *mut c_void,
) -> i32 {
    if hwnd.is_null() || !(1..=16384).contains(&size.cx) || !(1..=16384).contains(&size.cy) {
        return 0;
    }
    let dc = CreateCompatibleDC(null_mut());
    if dc.is_null() {
        return 0;
    }
    let mut info: BITMAPINFO = zeroed();
    info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = size.cx;
    info.bmiHeader.biHeight = -size.cy;
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    info.bmiHeader.biCompression = BI_RGB;
    let mut pixels = null_mut();
    let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
    if bitmap.is_null() || pixels.is_null() {
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        DeleteDC(dc);
        return 0;
    }
    let previous = SelectObject(dc, bitmap);
    let bytes = size.cx as usize * size.cy as usize * 4;
    std::ptr::write_bytes(pixels.cast::<u8>(), 0, bytes);
    let ok = draw(pixels.cast(), size, geometry, !partial.is_null(), dark != 0);
    let presented = if ok {
        if let Some(finish) = finish {
            finish(ctx, pixels.cast(), size.cx, size.cy);
        }
        if !partial.is_null() {
            *partial = slice::from_raw_parts(pixels.cast::<u8>(), bytes)
                .chunks_exact(4)
                .filter(|rgba| matches!(rgba[3], 1..=254))
                .count() as i32;
        }
        let source = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        UpdateLayeredWindow(
            hwnd,
            null_mut(),
            &origin,
            &size,
            dc,
            &source,
            0,
            &blend,
            ULW_ALPHA,
        )
    } else {
        0
    };
    SelectObject(dc, previous);
    DeleteObject(bitmap);
    DeleteDC(dc);
    presented
}

unsafe extern "system" fn layer_proc(hwnd: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    match msg {
        WM_NCHITTEST => HTTRANSPARENT as isize,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
#[no_mangle]
pub unsafe extern "C" fn mori_phone_layer(owner: HWND) -> HWND {
    static CLASS: OnceLock<u16> = OnceLock::new();
    let h = GetModuleHandleW(null());
    let name = w!("Mori.Mirror.StaticChrome");
    if *CLASS.get_or_init(|| {
        let mut cls: WNDCLASSW = zeroed();
        cls.hInstance = h;
        cls.lpfnWndProc = Some(layer_proc);
        cls.lpszClassName = name;
        RegisterClassW(&cls)
    }) == 0
    {
        return null_mut();
    }
    CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        name,
        w!(""),
        WS_POPUP,
        0,
        0,
        1,
        1,
        owner,
        null_mut(),
        h,
        null(),
    )
}

#[no_mangle]
pub unsafe extern "C" fn mori_phone_region(
    window: HWND,
    geometry: Chrome,
    fullscreen: i32,
    ready: i32,
) {
    if fullscreen != 0 {
        SetWindowRgn(window, null_mut(), 1);
        return;
    }
    // The hard host boundary is covered by the opaque part of the ring.
    let inset = if ready != 0 { 2 } else { 0 };
    let rounded = |r: RECT, d: f64| {
        let diameter = (d * geometry.scale) as i32 - 2 * inset;
        CreateRoundRectRgn(
            r.left + inset,
            r.top + inset,
            r.right - inset + 1,
            r.bottom - inset + 1,
            diameter,
            diameter,
        )
    };
    let body = rounded(geometry.body, 56.);
    let tools = rounded(geometry.tools, 28.);
    if !body.is_null() && !tools.is_null() {
        CombineRgn(body, body, tools, RGN_OR);
        if SetWindowRgn(window, body, 1) == 0 {
            DeleteObject(body);
        }
    } else if !body.is_null() {
        DeleteObject(body);
    }
    if !tools.is_null() {
        DeleteObject(tools);
    }
}

#[no_mangle]
pub unsafe extern "C" fn mori_phone_sync(owner: HWND, edge: HWND, hint: HWND, draw: i32) -> i32 {
    let pinned = |w: HWND| GetWindowLongPtrW(w, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0;
    let topmost = pinned(owner);
    for layer in [edge, hint] {
        if !layer.is_null() && pinned(layer) != topmost {
            SetWindowPos(
                layer,
                if topmost {
                    HWND_TOPMOST
                } else {
                    HWND_NOTOPMOST
                },
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
        }
    }
    let visible = IsWindowVisible(owner) != 0 && IsIconic(owner) == 0;
    if !edge.is_null() {
        if draw != 0 && visible {
            let mut origin = POINT { x: 0, y: 0 };
            ClientToScreen(owner, &mut origin);
            let mut before = GetWindow(owner, GW_HWNDPREV);
            if !before.is_null() && pinned(before) != topmost {
                before = null_mut()
            }
            let flags = SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW;
            SetWindowPos(
                edge,
                if before == edge { null_mut() } else { before },
                origin.x,
                origin.y,
                0,
                0,
                flags | if before == edge { SWP_NOZORDER } else { 0 },
            );
        } else {
            ShowWindow(edge, SW_HIDE);
        }
    }
    (visible && GetForegroundWindow() == owner) as i32
}
