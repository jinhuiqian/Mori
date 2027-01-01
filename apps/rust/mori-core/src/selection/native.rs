//! Window-local drawing resources for layered selection surfaces.
use std::{ffi::c_void, ptr::null_mut};
use windows::{
    core::w,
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
use windows_sys::Win32::{
    Foundation::{HWND, POINT, SIZE},
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::{UpdateLayeredWindow, ULW_ALPHA},
};

pub struct Image {
    pub dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    pixels: *mut u32,
    pub w: i32,
    pub h: i32,
}

impl Image {
    pub fn new(w: i32, h: i32) -> Option<Self> {
        if w <= 0 || h <= 0 || i64::from(w) * i64::from(h) > 16_000_000 {
            return None;
        }
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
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
            let mut data: *mut c_void = null_mut();
            let bitmap = CreateDIBSection(dc, &b, DIB_RGB_COLORS, &mut data, null_mut(), 0);
            if bitmap.is_null() || data.is_null() {
                if !bitmap.is_null() {
                    DeleteObject(bitmap);
                }
                DeleteDC(dc);
                return None;
            }
            let old = SelectObject(dc, bitmap);
            if old.is_null() || old as isize == -1 {
                DeleteObject(bitmap);
                DeleteDC(dc);
                return None;
            }
            Some(Self {
                dc,
                bitmap,
                old,
                pixels: data.cast(),
                w,
                h,
            })
        }
    }

    #[cfg(test)]
    pub fn save_fixture(&self, name: &str) {
        use std::io::Write;
        if let Some(dir) = std::env::var_os("MORI_DESKTOP_TEST_FRAMES") {
            let mut file =
                std::fs::File::create(std::path::PathBuf::from(dir).join(format!("{name}.bgra")))
                    .unwrap();
            file.write_all(&self.w.to_le_bytes()).unwrap();
            file.write_all(&self.h.to_le_bytes()).unwrap();
            let pixels = unsafe {
                std::slice::from_raw_parts(self.pixels.cast::<u8>(), (self.w * self.h * 4) as usize)
            };
            file.write_all(pixels).unwrap();
        }
    }
    pub fn pixels(&mut self) -> &mut [u32] {
        unsafe { std::slice::from_raw_parts_mut(self.pixels, (self.w * self.h) as usize) }
    }

    pub fn present(&self, hwnd: HWND, x: i32, y: i32, opacity: u8) -> bool {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: opacity,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            UpdateLayeredWindow(
                hwnd,
                null_mut(),
                &POINT { x, y },
                &SIZE {
                    cx: self.w,
                    cy: self.h,
                },
                self.dc,
                &POINT { x: 0, y: 0 },
                0,
                &blend,
                ULW_ALPHA,
            ) != 0
        }
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

pub struct Text {
    pub shape: IDWriteTextLayout,
    pub width: f32,
    pub height: f32,
}

pub struct Typography {
    factory: IDWriteFactory,
    format: IDWriteTextFormat,
}
impl Typography {
    pub fn new(size: f32, weight: i32) -> Option<Self> {
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
            let format = factory
                .CreateTextFormat(
                    w!("Microsoft YaHei UI"),
                    None,
                    DWRITE_FONT_WEIGHT(weight),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("zh-CN"),
                )
                .ok()?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP).ok()?;
            Some(Self { factory, format })
        }
    }
    pub fn line(&self, text: &[u16]) -> Option<Text> {
        unsafe {
            let shape = self
                .factory
                .CreateTextLayout(text, &self.format, 8192.0, 192.0)
                .ok()?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            shape.GetMetrics(&mut metrics).ok()?;
            Some(Text {
                shape,
                width: metrics.widthIncludingTrailingWhitespace,
                height: metrics.height,
            })
        }
    }
}

pub(super) fn color(rgb: u32, alpha: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((rgb >> 16) & 255) as f32 / 255.0,
        g: ((rgb >> 8) & 255) as f32 / 255.0,
        b: (rgb & 255) as f32 / 255.0,
        a: alpha,
    }
}

pub struct Board {
    pub target: ID2D1DCRenderTarget,
    pub(super) brush: ID2D1SolidColorBrush,
    pub image: Image,
}

impl Board {
    pub fn new(width: i32, height: i32, dpi: f32) -> Option<Self> {
        unsafe {
            let factory: ID2D1Factory =
                D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok()?;
            let props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0 * dpi,
                dpiY: 96.0 * dpi,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
            };
            let target = factory.CreateDCRenderTarget(&props).ok()?;
            let image = Image::new(width, height)?;
            target
                .BindDC(
                    WinDC(image.dc),
                    &WinRect {
                        left: 0,
                        top: 0,
                        right: width,
                        bottom: height,
                    },
                )
                .ok()?;
            target.SetDpi(96.0 * dpi, 96.0 * dpi);
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            // Match the main workspace on a premultiplied transparent layer.
            // The default grid fit snaps fine CJK strokes together at 100%.
            if let Ok(write) = DWriteCreateFactory::<IDWriteFactory2>(DWRITE_FACTORY_TYPE_SHARED) {
                if let Ok(params) = write.CreateCustomRenderingParams(
                    2.2,
                    0.,
                    0.16,
                    0.,
                    DWRITE_PIXEL_GEOMETRY_FLAT,
                    DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
                    DWRITE_GRID_FIT_MODE_DISABLED,
                ) {
                    target.SetTextRenderingParams(&params);
                }
            }
            let brush = target.CreateSolidColorBrush(&color(0, 1.0), None).ok()?;
            Some(Self {
                target,
                brush,
                image,
            })
        }
    }

    pub fn begin(&self) {
        unsafe {
            self.target.BeginDraw();
            self.target.Clear(Some(&color(0, 1.0 / 255.0)));
        }
    }

    pub fn end(&self) -> bool {
        unsafe { self.target.EndDraw(None, None).is_ok() }
    }

    pub fn round(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        r: f32,
        rgb: u32,
        alpha: f32,
        stroke: bool,
    ) {
        let shape = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: x,
                top: y,
                right: x + w,
                bottom: y + h,
            },
            radiusX: r,
            radiusY: r,
        };
        unsafe {
            self.brush.SetColor(&color(rgb, alpha));
            if stroke {
                self.target
                    .DrawRoundedRectangle(&shape, &self.brush, 1.0, None);
            } else {
                self.target.FillRoundedRectangle(&shape, &self.brush);
            }
        }
    }
    pub fn text(&self, text: &Text, x: f32, y: f32, rgb: u32) {
        unsafe {
            self.brush.SetColor(&color(rgb, 1.0));
            self.target.DrawTextLayout(
                D2D_POINT_2F { x, y },
                &text.shape,
                &self.brush,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
    }
}
