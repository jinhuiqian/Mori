//! DirectWrite shapes the original UTF-16; Direct2D rasterizes a bounded
//! alpha surface before Rust composes each independently timed mask.

use super::super::{
    pagination::{self, Cluster, Layout, Mark, Page, Timing},
    Line,
};
use crate::timeline::Cue;
use std::{ffi::c_void, ptr::null_mut};
use windows::{
    core::{w, Interface, PCWSTR},
    Foundation::Numerics::Matrix3x2,
    Win32::{
        Foundation::{BOOL, RECT},
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Gdi::HDC as WinDC,
        },
    },
};
use windows_sys::Win32::Graphics::Gdi::*;

#[derive(Default)]
pub(super) struct Surface {
    pub dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    pub bits: *mut u32,
    pub w: i32,
    pub h: i32,
}
impl Surface {
    pub fn resize(&mut self, w: i32, h: i32) -> bool {
        if !(1..=4096).contains(&w) || !(1..=2048).contains(&h) || w * h > 2_400_000 {
            return false;
        }
        if self.w == w && self.h == h {
            return true;
        }
        unsafe {
            if self.dc.is_null() {
                self.dc = CreateCompatibleDC(null_mut());
                if self.dc.is_null() {
                    return false;
                }
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..std::mem::zeroed()
                },
                ..std::mem::zeroed()
            };
            let mut bits: *mut c_void = null_mut();
            let bitmap = CreateDIBSection(self.dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() {
                return false;
            }
            let old = SelectObject(self.dc, bitmap);
            if old.is_null() || old as isize == -1 {
                DeleteObject(bitmap);
                return false;
            }
            if self.old.is_null() {
                self.old = old
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
            self.bitmap = bitmap;
            self.bits = bits.cast();
            self.w = w;
            self.h = h;
            true
        }
    }
    pub fn pixels(&self) -> &[u32] {
        if self.bits.is_null() {
            return &[];
        }
        unsafe { std::slice::from_raw_parts(self.bits, (self.w * self.h) as usize) }
    }
    pub fn pixels_mut(&mut self) -> &mut [u32] {
        if self.bits.is_null() {
            return &mut [];
        }
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize) }
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            if !self.old.is_null() {
                SelectObject(self.dc, self.old);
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

pub(super) struct Engine {
    factory: Option<IDWriteFactory>,
    graphics: Option<ID2D1Factory>,
    target: Option<ID2D1DCRenderTarget>,
    family: PCWSTR,
    latin: PCWSTR,
}
impl Default for Engine {
    fn default() -> Self {
        Self {
            factory: None,
            graphics: None,
            target: None,
            family: w!("Microsoft YaHei UI"),
            latin: w!("Georgia"),
        }
    }
}

impl Engine {
    pub fn ensure(&mut self) -> Option<()> {
        unsafe {
            if self.factory.is_none() {
                let write: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
                let mut collection = None;
                if write
                    .GetSystemFontCollection(&mut collection, false)
                    .is_ok()
                {
                    if let Some(fonts) = collection {
                        let present = |font: PCWSTR| {
                            let mut index = 0;
                            let mut exists = BOOL(0);
                            fonts.FindFamilyName(font, &mut index, &mut exists).is_ok()
                                && exists.as_bool()
                        };
                        if present(w!("Constantia")) {
                            self.latin = w!("Constantia");
                        }
                        let choices = [
                            w!("Noto Serif SC"),
                            w!("思源宋体"),
                            w!("STSong"),
                            w!("华文宋体"),
                            w!("SimSun"),
                            w!("宋体"),
                            w!("STKaiti"),
                            w!("华文楷体"),
                        ];
                        if let Some(font) = choices.into_iter().find(|f| present(*f)) {
                            self.family = font
                        }
                    }
                }
                self.factory = Some(write);
            }
            if self.graphics.is_none() {
                self.graphics =
                    Some(D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).ok()?);
            }
            if self.target.is_none() {
                let properties = D2D1_RENDER_TARGET_PROPERTIES {
                    r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.,
                    dpiY: 96.,
                    usage: D2D1_RENDER_TARGET_USAGE_NONE,
                    minLevel: D2D1_FEATURE_LEVEL_DEFAULT,
                };
                let target = self
                    .graphics
                    .as_ref()?
                    .CreateDCRenderTarget(&properties)
                    .ok()?;
                target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                self.target = Some(target);
            }
        }
        Some(())
    }
    pub fn layout(&self, text: &[u16], size: f32, tracking: f32) -> Option<IDWriteTextLayout> {
        if text.is_empty() || text.len() > 32768 {
            return None;
        }
        let east_asian = text.iter().any(|&c| c >= 0x2e80);
        let factory = self.factory.as_ref()?;
        unsafe {
            let format = factory
                .CreateTextFormat(
                    if east_asian { self.family } else { self.latin },
                    None,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("zh-CN"),
                )
                .ok()?;
            let _ = format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let layout = factory
                .CreateTextLayout(text, &format, 65536., 4096.)
                .ok()?;
            let advanced = layout.cast::<IDWriteTextLayout1>().ok();
            let space = |range, cjk| {
                if let Some(ref typography) = advanced {
                    let side = if cjk {
                        0.038 + tracking
                    } else {
                        0.016 + 0.35 * tracking
                    } * size;
                    let _ = typography.SetCharacterSpacing(side, side, 0., range);
                }
            };
            space(
                DWRITE_TEXT_RANGE {
                    startPosition: 0,
                    length: text.len() as u32,
                },
                east_asian,
            );
            if east_asian {
                let mut i = 0;
                while i < text.len() {
                    if !(0x21..0x0250).contains(&text[i]) {
                        i += 1;
                        continue;
                    }
                    let begin = i;
                    i += 1;
                    while i < text.len() && (0x20..0x0250).contains(&text[i]) {
                        i += 1;
                    }
                    if i < text.len() && matches!(text[i], 0x0300..=0x036f | 0xfe0f) {
                        continue;
                    }
                    let range = DWRITE_TEXT_RANGE {
                        startPosition: begin as u32,
                        length: (i - begin) as u32,
                    };
                    let _ = layout.SetFontFamilyName(self.latin, range);
                    space(range, false);
                }
            }
            Some(layout)
        }
    }
    pub fn mask(
        &mut self,
        layout: &IDWriteTextLayout,
        metrics: &DWRITE_TEXT_METRICS,
        ss: i32,
    ) -> Option<Surface> {
        let mut surface = Surface::default();
        let w = ((metrics.width + 4.).ceil() as i32).checked_mul(ss)?;
        let h = ((metrics.height + 4.).ceil() as i32).checked_mul(ss)?;
        if !surface.resize(w, h) {
            return None;
        }
        let t = self.target.as_ref()?;
        unsafe {
            t.BindDC(
                WinDC(surface.dc),
                &RECT {
                    left: 0,
                    top: 0,
                    right: w,
                    bottom: h,
                },
            )
            .ok()?;
            let brush = t
                .CreateSolidColorBrush(
                    &D2D1_COLOR_F {
                        r: 1.,
                        g: 1.,
                        b: 1.,
                        a: 1.,
                    },
                    None,
                )
                .ok()?;
            t.BeginDraw();
            t.SetTransform(&Matrix3x2 {
                M11: ss as f32,
                M22: ss as f32,
                ..Default::default()
            });
            t.Clear(Some(&D2D1_COLOR_F::default()));
            t.DrawTextLayout(
                D2D_POINT_2F {
                    x: 2. - metrics.left,
                    y: 2. - metrics.top,
                },
                layout,
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_NO_SNAP,
            );
            if t.EndDraw(None, None).is_err() {
                self.target = None;
                return None;
            }
            GdiFlush();
        }
        if !surface.pixels().iter().any(|px| px >> 24 != 0) {
            self.target = None;
            return None;
        }
        Some(surface)
    }
}

pub(super) fn measure(layout: &IDWriteTextLayout) -> Option<DWRITE_TEXT_METRICS> {
    let mut m = DWRITE_TEXT_METRICS::default();
    unsafe {
        layout.GetMetrics(&mut m).ok()?;
    }
    Some(m)
}

fn clusters(layout: &IDWriteTextLayout, n: usize) -> Option<Vec<Cluster>> {
    if n == 0 || n > 32768 {
        return None;
    }
    let mut raw = vec![DWRITE_CLUSTER_METRICS::default(); n];
    let mut count = 0;
    unsafe {
        layout.GetClusterMetrics(Some(&mut raw), &mut count).ok()?;
    }
    if count == 0 || count as usize > n {
        return None;
    }
    let mut total = 0;
    let mut out = Vec::with_capacity(count as usize);
    for c in &raw[..count as usize] {
        if !c.width.is_finite() || c.width < 0. || c.length == 0 {
            return None;
        }
        total += usize::from(c.length);
        out.push(Cluster {
            width: c.width,
            len: c.length,
            wrap: c._bitfield & 1 != 0,
            space: c._bitfield & 2 != 0,
        });
    }
    (total == n).then_some(out)
}

pub(super) fn pages(
    layout: &IDWriteTextLayout,
    line: &Line,
    cue: Cue,
    limit: i32,
) -> Option<Vec<Page>> {
    let clusters = clusters(layout, line.text.len())?;
    let shape = Layout {
        text: &line.text,
        clusters: &clusters,
        words: &line.words,
    };
    let timing = Timing {
        start: cue.start,
        enter: cue.enter,
        end: cue.end,
        sung_end: line.end,
        limit,
        timed: line.timed() || line.phrases,
    };
    let mut pages = vec![Page::default(); clusters.len()];
    let n = shape.split(&timing, &mut pages);
    if n == 0 {
        return None;
    }
    pages.truncate(n);
    pages.push(Page {
        at: cue.end,
        ..Default::default()
    });
    Some(pages)
}

pub(super) fn groups(
    layout: &IDWriteTextLayout,
    text: &[u16],
    width: f32,
    em: f32,
    start: i32,
    end: i32,
) -> Vec<Mark> {
    let Some(clusters) = clusters(layout, text.len()) else {
        return Vec::new();
    };
    let shape = Layout {
        text,
        clusters: &clusters,
        words: &[],
    };
    let mut out = [Mark::default(); 6];
    let n = shape.groups(
        width,
        em,
        start,
        end,
        |offset| {
            let mut x = 0.;
            let mut y = 0.;
            let mut hit = DWRITE_HIT_TEST_METRICS::default();
            unsafe {
                layout
                    .HitTestTextPosition(offset, false, &mut x, &mut y, &mut hit)
                    .ok()?;
            }
            (hit.bidiLevel & 1 == 0).then_some(x)
        },
        &mut out,
    );
    out[..n].to_vec()
}

pub(super) fn marks(layout: &IDWriteTextLayout, line: &Line, page: Page, width: f32) -> Vec<Mark> {
    let mut out = Vec::new();
    if !line.timed() && !line.phrases {
        return out;
    }
    for w in &line.words {
        let start = w.offset.max(page.begin);
        let end = (w.offset + w.length).min(page.end);
        if start >= end {
            continue;
        }
        let mut hits = [DWRITE_HIT_TEST_METRICS::default(); 16];
        let mut count = 0;
        if unsafe {
            layout.HitTestTextRange(
                start - page.begin,
                end - start,
                0.,
                0.,
                Some(&mut hits),
                &mut count,
            )
        }
        .is_err()
        {
            continue;
        }
        for hit in hits.iter().take(count as usize) {
            if hit.width > 0. {
                out.push(Mark {
                    left: hit.left,
                    right: hit.left + hit.width,
                    start: w.start,
                    end: w.end,
                    offset: start,
                    echo_start: -1,
                    echo_end: -1,
                    ..Default::default()
                });
            }
        }
    }
    pagination::finish_marks(&mut out, width);
    out
}
