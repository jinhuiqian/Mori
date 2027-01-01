//! The magnifier reads the immutable capture. Repainting the two affected
//! rectangles never includes the magnifier in copied or saved pixels.
use super::*;
use crate::{capture::editor::calculate, graphics::Buffer};
pub(super) const FEEDBACK: usize = 0x710;
const EDGE: f32 = 210.;

#[derive(Default)]
pub(super) struct Loupe {
    panel: Option<Canvas>,
    cursor: Option<Point>,
    bounds: Option<RECT>,
    side: Option<i32>,
    hex: bool,
    pending: Option<String>,
    feedback: Option<String>,
}
fn value(bytes: &[u8], size: Size, p: Point) -> Option<u32> {
    if !(0..size.w).contains(&p.x) || !(0..size.h).contains(&p.y) {
        return None;
    }
    let pos = (p.y as usize * size.w as usize + p.x as usize) * 4;
    let b = bytes.get(pos..pos + 3)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], 0]))
}
fn formatted(color: u32, hex: bool) -> String {
    if hex {
        format!("#{color:06X}")
    } else {
        format!(
            "rgb({}, {}, {})",
            color >> 16,
            (color >> 8) & 255,
            color & 255
        )
    }
}
impl Loupe {
    pub(super) unsafe fn clear(&mut self, w: HWND) {
        if let Some(old) = self.bounds.take() {
            InvalidateRect(w, &old, 0);
        }
        self.cursor = None;
    }
    pub(super) unsafe fn follow(
        &mut self,
        w: HWND,
        p: Point,
        origin: Point,
        size: Size,
        scale: f32,
        avoid: Option<Rect>,
    ) {
        if self.cursor == Some(p) {
            return;
        }
        self.clear(w);
        if !(0..size.w).contains(&p.x) || !(0..size.h).contains(&p.y) {
            return;
        }
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        let mon = MonitorFromPoint(
            POINT {
                x: p.x + origin.x,
                y: p.y + origin.y,
            },
            MONITOR_DEFAULTTONULL,
        );
        if mon.is_null() || GetMonitorInfoW(mon, &mut info) == 0 {
            return;
        }
        let (left, top) = (
            info.rcMonitor.left - origin.x,
            info.rcMonitor.top - origin.y,
        );
        let s = scale as f64;
        let x = |x: i32| (x - left) as f64 / s;
        let y = |y: i32| (y - top) as f64 / s;
        let mut args = [
            x(p.x),
            y(p.y),
            x(info.rcMonitor.right - origin.x),
            y(info.rcMonitor.bottom - origin.y),
            self.side.unwrap_or(-1) as f64,
            0.,
            0.,
            0.,
            0.,
        ];
        let count = if let Some(b) = avoid {
            args[5..].copy_from_slice(&[x(b.left), y(b.top), x(b.right), y(b.bottom)]);
            9
        } else {
            5
        };
        let Some([dx, dy, side, _]) = calculate(8, &args[..count]) else {
            return;
        };
        self.side = Some(side as i32);
        let left = left + (dx * s).round() as i32;
        let top = top + (dy * s).round() as i32;
        let edge = (EDGE * scale).round() as i32;
        let b = RECT {
            left,
            top,
            right: left + edge,
            bottom: top + edge,
        };
        self.cursor = Some(p);
        self.bounds = Some(b);
        InvalidateRect(w, &b, 0);
    }
    pub(super) unsafe fn key(&mut self, w: HWND, key: u16, raw: &mut Buffer, size: Size) -> bool {
        let Some(p) = self.cursor else { return false };
        match key {
            VK_SHIFT | VK_LSHIFT | VK_RSHIFT => {
                self.hex = !self.hex;
                self.feedback = None;
            }
            VK_C => {
                let Some(color) = value(raw.pixels(), size, p) else {
                    return false;
                };
                self.pending = Some(formatted(color, self.hex));
                dispatch(w, 18);
            }
            _ => return false,
        }
        if let Some(b) = &self.bounds {
            InvalidateRect(w, b, 0);
        }
        true
    }
    pub(super) fn take(&mut self) -> Option<String> {
        self.pending.take()
    }
    pub(super) unsafe fn copied(&mut self, w: HWND, feedback: Option<String>) {
        self.feedback = feedback;
        if self.feedback.is_some() {
            SetTimer(w, FEEDBACK, 1200, None);
        } else {
            KillTimer(w, FEEDBACK);
        }
        if let Some(b) = &self.bounds {
            InvalidateRect(w, b, 0);
        }
    }
    pub(super) unsafe fn draw(
        &mut self,
        dc: HDC,
        raw: &mut Buffer,
        origin: Point,
        size: Size,
        scale: f32,
    ) {
        let (Some(p), Some(b)) = (self.cursor, self.bounds) else {
            return;
        };
        let edge = b.right - b.left;
        if self.panel.is_none() {
            self.panel = Canvas::new(edge, edge, scale, &font_root()).ok();
        }
        let Some(c) = self.panel.as_mut() else {
            return;
        };
        let bytes = raw.pixels();
        let Some(color) = value(bytes, size, p) else {
            return;
        };
        c.start_transparent();
        c.round(r(0., 0., EDGE, EDGE), 10., 0x14151a);
        for j in 0..13 {
            for i in 0..13 {
                if let Some(rgb) = value(
                    bytes,
                    size,
                    Point {
                        x: p.x + i - 6,
                        y: p.y + j - 6,
                    },
                ) {
                    c.rect(r(40. + i as f32 * 10., 8. + j as f32 * 10., 10., 10.), rgb);
                }
            }
        }
        for (sz, ink) in [(14., 0x101114), (11., 0xffffff)] {
            c.outline(r(105. - sz / 2., 73. - sz / 2., sz, sz), false, 1.3, ink);
        }
        c.text(
            r(10., 141., 190., 20.),
            &format!("X {}   Y {}", origin.x + p.x, origin.y + p.y),
            12.5,
            500,
            0xc9cad4,
        );
        c.round(r(10., 166., 14., 14.), 4., color);
        c.text(
            r(31., 161., 170., 22.),
            &formatted(color, self.hex),
            13.,
            600,
            0xf4f4f6,
        );
        c.text(
            r(10., 185., 190., 20.),
            self.feedback
                .as_deref()
                .unwrap_or("C 复制颜色 · Shift 切换格式"),
            11.5,
            500,
            if self.feedback.is_some() {
                0x54dab1
            } else {
                0xb4b8c6
            },
        );
        if c.finish() {
            c.composite(dc, b.left, b.top, edge, edge);
        }
    }
}

#[test]
fn loupe_renders_the_captured_center_without_mutating_the_source() {
    unsafe {
        let mut raw = Buffer::alloc(13, 13).unwrap();
        for (i, p) in raw.pixels().chunks_exact_mut(4).enumerate() {
            p.copy_from_slice(if i % 13 + i / 13 <= 12 {
                &[0xf2, 0xb0, 0x54, 255]
            } else {
                &[0xcc, 0x55, 0x32, 255]
            });
        }
        let before = raw.pixels().to_vec();
        let mut dst = Buffer::alloc(210, 210).unwrap();
        dst.pixels().fill(0);
        let mut loupe = Loupe {
            cursor: Some(Point { x: 6, y: 6 }),
            bounds: Some(RECT {
                left: 0,
                top: 0,
                right: 210,
                bottom: 210,
            }),
            ..Default::default()
        };
        loupe.draw(
            dst.dc,
            &mut raw,
            Point { x: -1920, y: -128 },
            Size { w: 13, h: 13 },
            1.,
        );
        assert_eq!(
            &dst.pixels()[(73 * 210 + 105) * 4..][..3],
            &[0xf2, 0xb0, 0x54]
        );
        assert_eq!(&before[..], raw.pixels());
        dst.fixture_frame("color-sample.png");
    }
}
#[test]
fn rgb_hex_and_edge_samples_use_bgra() {
    let bytes = [0x36, 0x12, 0xf4, 0];
    let size = Size { w: 1, h: 1 };
    let color = value(&bytes, size, Point::default()).unwrap();
    assert_eq!(formatted(color, true), "#F41236");
    assert_eq!(formatted(color, false), "rgb(244, 18, 54)");
    assert_eq!(value(&bytes, size, Point { x: -1, y: 0 }), None);
    assert_eq!(value(&bytes, size, Point { x: 0, y: 1 }), None);
}
