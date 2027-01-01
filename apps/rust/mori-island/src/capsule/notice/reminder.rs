//! Rust-owned reminder surface sharing the capsule's plate, eyes, motion,
//! text and exact pointer boundaries with the existing taskbar renderer.
use super::{Notice, Target, TaskActions, EYE_GAP};
pub use crate::host::mori_island_dock_window;
use crate::{
    canvas::{mori_island_canvas_resolve, Canvas},
    eyes::Life,
    face::Face,
    motion::mori_island_lifecycle,
    panel_draw::{r, Graphics, Silhouette, Text},
};
use std::ptr::null_mut;
use windows_sys::Win32::Graphics::{Gdi::HDC, GdiPlus::*};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    None,
    Open,
    Complete,
    Snooze,
}
pub fn hit(width: f32, height: f32, x: f32, y: f32, checks: bool) -> Hit {
    if !(0.0..height).contains(&y) || !(0.0..width).contains(&x) {
        return Hit::None;
    }
    if x >= width - height {
        return Hit::Open;
    }
    match TaskActions::new(width - height - EYE_GAP as f32, checks).hit(x) {
        Target::NoticeTodoOpen => Hit::Open,
        Target::NoticeTodoPrimary => Hit::Complete,
        Target::NoticeTodoSnooze => Hit::Snooze,
        _ => Hit::None,
    }
}
pub fn code_hit(width: f32, height: f32, x: f32, y: f32) -> bool {
    let end = width - height - EYE_GAP as f32;
    end >= 81. && (0.0..height).contains(&y) && ((end - 110.).max(4.)..end).contains(&x)
}
pub struct Private<'a> {
    pub hovered: bool,
    pub digits: &'a str,
    pub copied: bool,
    pub failed: bool,
}
pub struct View {
    preview: crate::interaction::CodePreview,
    tracking: bool,
    token: usize,
    eyes: Life,
    output: Canvas,
    large: Canvas,
    body: Vec<u16>,
    receipt: Vec<u16>,
    failed: bool,
    checks: bool,
}
impl Drop for View {
    fn drop(&mut self) {
        unsafe {
            GdiplusShutdown(self.token);
        }
    }
}
impl View {
    pub fn new(title: &str, checks: bool) -> Option<Self> {
        let mut token = 0;
        let input = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..unsafe { std::mem::zeroed() }
        };
        if unsafe { GdiplusStartup(&mut token, &input, null_mut()) } != 0 {
            return None;
        }
        Some(Self {
            token,
            eyes: Life::new(),
            preview: Default::default(),
            tracking: false,
            large: Canvas::default(),
            output: Canvas::default(),
            body: title.encode_utf16().take(280).collect(),
            receipt: vec![],
            failed: false,
            checks,
        })
    }
    pub fn outcome(&mut self, receipt: &str, failed: bool) {
        self.receipt = receipt.encode_utf16().collect();
        self.failed = failed;
    }
    pub fn awake(&self, now: u64) -> bool {
        crate::eyes::mori_island_life_wake(&self.eyes, now, 0, false, false, true)
    }
    pub fn frame(
        &mut self,
        w: i32,
        h: i32,
        scale: f32,
        point: (f32, f32),
        elapsed: f32,
        exiting: bool,
        animate: bool,
        now: u64,
        pending: bool,
    ) -> Option<(HDC, u8)> {
        self.render(
            w, h, scale, point, elapsed, exiting, animate, now, pending, None,
        )
    }
    pub fn render(
        &mut self,
        w: i32,
        h: i32,
        scale: f32,
        point: (f32, f32),
        elapsed: f32,
        exiting: bool,
        animate: bool,
        now: u64,
        pending: bool,
        private: Option<Private<'_>>,
    ) -> Option<(HDC, u8)> {
        if !(96..=3072).contains(&w)
            || !(20..=288).contains(&h)
            || !scale.is_finite()
            || !(0.75..=6.).contains(&scale)
        {
            return None;
        }
        if !self.large.prepare(w * 2, h * 2, true) || !self.output.prepare(w, h, false) {
            return None;
        }
        let life = mori_island_lifecycle(if animate { elapsed } else { 400. }, exiting);
        let (width, height) = (w as f32 / scale, h as f32 / scale);
        let hot = hit(width, height, point.0, point.1, self.checks);
        let x = point.0 - width + height / 2.;
        let y = point.1 - height / 2.;
        let pose = self
            .eyes
            .notice(now, x, y, animate, x.hypot(y) < height / 2.);
        let mut grouped = [0u16; 9];
        let notice = if let Some(code) = private {
            let eligible = code.hovered
                && code_hit(width, height, point.0, point.1)
                && !code.copied
                && !code.failed
                && !exiting;
            crate::interaction::mori_island_code_track(
                &mut self.preview,
                self.tracking && eligible,
                (point.0 * scale) as i32,
                (point.1 * scale) as i32,
                (3. * scale).round().max(2.) as i32,
                now,
            );
            self.tracking = true;
            let mut n = 0;
            if eligible && self.preview.revealed && code.digits.len() <= 8 {
                for (i, c) in code.digits.bytes().enumerate() {
                    if code.digits.len() >= 6 && i == code.digits.len().div_ceil(2) {
                        grouped[n] = 32;
                        n += 1
                    }
                    grouped[n] = c as u16;
                    n += 1;
                }
            }
            Notice {
                code: true,
                content_hot: eligible,
                revealed: n > 0,
                content_width: 110.,
                copy_failed: code.failed,
                copied: code.copied,
                digits: code.digits.len() as u32,
                body: if n > 0 {
                    Text {
                        ptr: grouped.as_ptr(),
                        len: n,
                    }
                } else {
                    Text::default()
                },
                ..Default::default()
            }
        } else {
            Notice {
                body: Text {
                    ptr: self.body.as_ptr(),
                    len: self.body.len(),
                },
                receipt: Text {
                    ptr: self.receipt.as_ptr(),
                    len: self.receipt.len(),
                },
                failed: self.failed,
                todo: true,
                checklist: self.checks,
                open_hot: hot == Hit::Open,
                complete_hot: hot == Hit::Complete,
                snooze_hot: hot == Hit::Snooze,
                pending,
                ..Notice::default()
            }
        };
        let scale = scale * 2.;
        let face = Face::notice(width, height, scale, life.eye_open, hot != Hit::None);
        unsafe {
            let mut image = null_mut();
            if GdipCreateBitmapFromScan0(
                w * 2,
                h * 2,
                w * 8,
                0x000e200b,
                self.large.pixels,
                &mut image,
            ) != 0
            {
                return None;
            }
            let mut raw = null_mut();
            if GdipGetImageGraphicsContext(image.cast(), &mut raw) != 0 {
                GdipDisposeImage(image.cast());
                return None;
            }
            GdipSetPixelOffsetMode(raw, PixelOffsetModeHalf);
            GdipSetSmoothingMode(raw, SmoothingModeAntiAlias);
            GdipSetTextRenderingHint(raw, TextRenderingHintAntiAliasGridFit);
            GdipScaleWorldTransform(raw, scale, scale, MatrixOrderPrepend);
            let result = (|| {
                let g = Graphics::borrowed(raw.cast(), scale)?;
                let rect = r(0., 0., width, height);
                let path = Silhouette::pill(rect)?;
                face.plate(&g, &path, &life)?;
                g.inside(&path, |g| {
                    face.eyes(g, &pose)?;
                    notice.draw(
                        g,
                        rect,
                        (if exiting {
                            life.retract
                        } else {
                            (elapsed / 180.).clamp(0., 1.)
                        })
                        .min(life.alpha),
                    )
                })
            })();
            GdipDeleteGraphics(raw);
            GdipDisposeImage(image.cast());
            result?;
            if !mori_island_canvas_resolve(&mut self.output, &self.large) {
                return None;
            }
        }
        Some((self.output.dc, (life.alpha * 255.).round() as u8))
    }
}
