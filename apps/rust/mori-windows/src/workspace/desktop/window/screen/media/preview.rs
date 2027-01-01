//! The worker owns the full-resolution image. Only a reduced, append-only
//! view is shared with the tool window. Redraw the fixed footer on each join.
use super::*;
use crate::capture::stitch::mori_scroll_preview_v1;
pub(super) const UPDATED: u32 = WM_APP + 0x763;
const WIDTH: f32 = 310.;
const HEIGHT: f32 = 460.;

#[derive(Default)]
pub(super) struct Thumbnail {
    pixels: Vec<u8>,
    w: i32,
    pub(super) h: i32,
    width: i32,
    height: i32,
    pub(super) complete: bool,
    pub(super) note: Option<&'static str>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scroll_preview_renders_tail_in_offscreen_buffer() {
        unsafe {
            let mut source = Canvas::new(560, 1200, 1., &font_root()).unwrap();
            source.start(0xf4f6fb);
            for i in 0..12 {
                let y = 8. + i as f32 * 100.;
                source.round(r(8., y, 544., 86.), 10., 0xffffff);
                source.text(
                    r(30., y + 6., 480., 38.),
                    &format!("项目周报 · 第 {} 周", i + 1),
                    24.,
                    600,
                    0x182442,
                );
                source.text(
                    r(30., y + 46., 480., 28.),
                    "里程碑、交付计划与待确认事项",
                    20.,
                    400,
                    0x596781,
                );
            }
            assert!(source.finish());
            let img = Image {
                size: Size { w: 560, h: 1200 },
                bits: source.snapshot().unwrap().to_vec(),
                at: Point::default(),
            };
            let mut thumb = Thumbnail::default();
            assert!(thumb.extend(&img, 0));
            let mut bar = Canvas::new(310, 460, 1., &font_root()).unwrap();
            let mut dst = Buffer::alloc(310, 460).unwrap();
            let mut state = State::default();
            state.paint(&thumb, &mut bar, 1., dst.dc, false);
            assert_eq!(state.offset, 301);
            let sample = |y: usize, x: usize| &thumb.pixels[(y * 280 + x) * 4..][..3];
            for y in [0, 27, 298] {
                assert_eq!(
                    &dst.pixels()[((76 + y) * 310 + 119) * 4..][..3],
                    sample(y + 301, 104)
                );
            }
            dst.fixture_frame("long-preview.png");
        }
    }

    #[test]
    fn preview_bypasses_scroll_probes_on_a_negative_origin_and_high_dpi() {
        for (width, height, dpi) in [
            (1920, 1040, 1.),
            (2560, 1400, 1.5),
            (1280, 680, 1.25),
            (1024, 720, 1.),
        ] {
            let work = RECT {
                left: -width,
                top: 40,
                right: 0,
                bottom: 40 + height,
            };
            let at = Point { x: -width, y: 40 };
            let (p, s, _) = position(
                at,
                Size {
                    w: width,
                    h: height,
                },
                work,
                dpi,
            )
            .unwrap();
            assert!(p.x >= -width && p.y >= 40 && p.x + s.w <= 0 && p.y + s.h <= work.bottom);
            for i in 1..=3 {
                for j in 1..=3 {
                    assert!(
                        !(p.x..p.x + s.w).contains(&(at.x + width * i / 4))
                            || !(p.y..p.y + s.h).contains(&(at.y + height * j / 4))
                    );
                }
            }
        }
    }

    #[test]
    fn live_preview_updates_only_shifted_footer_and_follows_the_tail() {
        let mut thumb = Thumbnail::default();
        let mut img = Image {
            at: Point::default(),
            size: Size { w: 560, h: 640 },
            bits: vec![100; 560 * 640 * 4],
        };
        assert!(thumb.extend(&img, 0));
        assert_eq!((thumb.w, thumb.h), (280, 320));
        img.size.h = 800;
        img.bits.resize(560 * 800 * 4, 7);
        img.bits[560 * 620 * 4..].fill(42);
        assert!(thumb.extend(&img, 620));
        assert_eq!(thumb.pixels.len(), 280 * 400 * 4);
        assert_eq!(&thumb.pixels[309 * 280 * 4..][..4], &[100, 100, 100, 255]);
        assert_eq!(&thumb.pixels[310 * 280 * 4..][..4], &[42, 42, 42, 255]);
        let mut ui = State::default();
        ui.follow(640, 22);
        assert_eq!(ui.offset, 22);
        ui.offset = 2;
        ui.follow(640, 22);
        assert_eq!(ui.offset, 2);
        ui.follow(800, 102);
        assert_eq!(
            ui.offset, 2,
            "reading earlier rows should survive an incoming screen"
        );
        ui.offset = 102;
        ui.follow(960, 182);
        assert_eq!(
            ui.offset, 182,
            "scrolling back to the tail resumes following"
        );
        ui.drag = Some(2);
        ui.follow(1100, 252);
        assert_eq!(ui.offset, 182);
        assert_eq!(State::hit(250., 431., 460.), 2);
        assert_eq!(State::hit(28., 431., 460.), 1);
        assert_eq!(State::hit(250., 235., 460.), 0);
    }
}
impl Thumbnail {
    pub(super) fn extend(&mut self, image: &Image, keep: i32) -> bool {
        let Size { w, h } = image.size;
        if w < 1
            || h < 1
            || h > 16000
            || w > 32768
            || image.bits.len() != w as usize * h as usize * 4
        {
            return false;
        }
        let tw = w.min(280);
        let th = ((h * tw + w / 2) / w).max(1);
        let mut first = if self.width == w {
            (keep.clamp(0, self.height) * tw / w).min(self.h).min(th)
        } else {
            0
        };
        self.pixels.resize((th * tw * 4) as usize, 0);
        while first < th {
            let count = (th - first).min(256);
            // The immutable capture and the owned thumbnail do not alias.
            let status = unsafe {
                mori_scroll_preview_v1(
                    image.bits.as_ptr(),
                    image.bits.len(),
                    w,
                    0,
                    first,
                    count,
                    self.pixels.as_mut_ptr(),
                    self.pixels.len(),
                )
            };
            if status != 0 {
                self.h = 0;
                return false;
            }
            first += count;
        }
        self.width = w;
        self.height = h;
        self.w = tw;
        self.h = th;
        true
    }
}

pub(super) fn position(at: Point, size: Size, work: RECT, dpi: f32) -> Option<(Point, Size, f32)> {
    let gap = (12. * dpi).round() as i32;
    let (left, top, right, bottom) = (
        work.left + gap,
        work.top + gap,
        work.right - gap,
        work.bottom - gap,
    );
    let (bw, bh) = (right - left, bottom - top);
    if bw < 160 || bh < 160 {
        return None;
    }
    let end = at.x + size.w;
    let low = at.y + size.h;
    for factor in [1., 0.9, 0.8, 0.7, 0.6, 0.5] {
        let scale = (dpi * factor).min(bw as f32 / WIDTH);
        if scale < 0.55 {
            break;
        }
        let w = (WIDTH * scale).round() as i32;
        let h = ((HEIGHT * scale).round() as i32).min(bh);
        if h < (205. * scale) as i32 {
            continue;
        }
        let x = (end - w).clamp(left, right - w);
        let y = at.y.clamp(top, bottom - h);
        // Prefer outside the capture. At full screen, stay clear of all
        // nine ownership probes, including the scroll target at the center.
        for (x, y) in [
            (end + gap, y),
            (at.x - gap - w, y),
            (x, low + gap),
            (x, at.y - gap - h),
            (right - w, y),
            (left, y),
            (right - w, bottom - h),
            (left, top),
        ] {
            if x < left || x + w > right || y < top || y + h > bottom {
                continue;
            }
            let blocked = (1..=3).any(|i| {
                (1..=3).any(|j| {
                    (x..x + w).contains(&(at.x + size.w * i / 4))
                        && (y..y + h).contains(&(at.y + size.h * j / 4))
                })
            });
            if !blocked {
                return Some((Point { x, y }, Size { w, h }, scale));
            }
        }
    }
    None
}

#[derive(Default)]
pub(super) struct State {
    offset: i32,
    last_height: i32,
    pressed: i32,
    drag: Option<i32>,
    maximum: i32,
    thumb: (i32, i32),
}
impl State {
    fn hit(x: f32, y: f32, h: f32) -> i32 {
        if !(h - 48.0..h - 8.).contains(&y) {
            0
        } else if (12.0..84.).contains(&x) {
            1
        } else if (182.0..WIDTH - 12.).contains(&x) {
            2
        } else {
            0
        }
    }
    fn follow(&mut self, h: i32, max: i32) {
        let at_tail = self.offset >= self.maximum;
        self.maximum = max;
        if self.last_height != h && self.drag.is_none() && at_tail {
            self.offset = max;
        }
        self.last_height = h;
        self.offset = self.offset.clamp(0, max);
    }
}
impl Bar {
    pub(super) unsafe fn preview_event(
        &mut self,
        w: HWND,
        msg: u32,
        wp: usize,
        lp: isize,
    ) -> Option<isize> {
        let sz = self.size();
        let scale = self.scale;
        let height = sz.h as f32 / scale;
        let x = lp as i16 as f32 / scale;
        let y = (lp >> 16) as i16 as i32;
        let hit = State::hit(x, y as f32 / scale, height);
        let state = &mut self.preview;
        match msg {
            WM_MOUSEACTIVATE => return Some(MA_NOACTIVATE as isize),
            WM_ERASEBKGND => return Some(1),
            UPDATED => {}
            WM_PAINT => {
                let mut ps = zeroed();
                let dc = BeginPaint(w, &mut ps);
                if let Ok(thumb) = self.shared.preview.lock() {
                    state.paint(&thumb, &mut self.canvas, scale, dc, self.shared.end());
                }
                EndPaint(w, &ps);
                return Some(0);
            }
            WM_MOUSEWHEEL => {
                let step = ((wp >> 16) as i16 as f32 * 0.6 * scale).round() as i32;
                state.offset = (state.offset - step).clamp(0, state.maximum);
            }
            WM_LBUTTONDOWN => {
                state.pressed = hit;
                if state.maximum > 0
                    && x > WIDTH - 33.
                    && y >= state.thumb.0
                    && y < state.thumb.0 + state.thumb.1
                {
                    state.drag = Some(y - state.thumb.0);
                }
                SetCapture(w);
            }
            WM_MOUSEMOVE => {
                let origin = state.drag?;
                let start = (76. * scale).round() as i32;
                let travel = sz.h - start - (85. * scale).round() as i32 - state.thumb.1;
                if travel > 0 {
                    state.offset = (((y - origin - start).clamp(0, travel) as i64
                        * state.maximum as i64)
                        / travel as i64) as i32;
                }
            }
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                state.drag = None;
                state.pressed = 0;
            }
            WM_CLOSE | WM_LBUTTONUP => {
                let action = if msg == WM_CLOSE {
                    1
                } else if state.pressed == hit {
                    hit
                } else {
                    0
                };
                state.pressed = 0;
                state.drag = None;
                if GetCapture() == w {
                    ReleaseCapture();
                }
                if action == 1 {
                    self.shared.state.store(CANCEL, Ordering::Release);
                } else if action == 2 && self.shared.preview.lock().is_ok_and(|p| p.h > 0) {
                    self.shared.stop();
                }
                if self.shared.end() {
                    notify_finished(w);
                }
            }
            _ => return None,
        }
        InvalidateRect(w, null(), 0);
        Some(0)
    }
}
pub(super) unsafe fn notify_finished(w: HWND) {
    let owner = GetWindowLongPtrW(w, GWLP_USERDATA) as HWND;
    if !owner.is_null() {
        PostMessageW(owner, FINISHED, w as usize, 0);
    }
}
impl State {
    unsafe fn paint(
        &mut self,
        t: &Thumbnail,
        c: &mut Canvas,
        scale: f32,
        dc: HDC,
        finishing: bool,
    ) {
        let (_, ph) = c.size();
        let h = ph as f32 / scale;
        let px = |d: f32| (d * scale).round() as i32;
        let (left, top, width, view) = (px(15.), px(76.), px(280.), ph - px(76.) - px(85.));
        let full = if t.w > 0 {
            ((t.h as i64 * width as i64) / t.w as i64).max(1) as i32
        } else {
            0
        };
        self.follow(t.height, (full - view).max(0));
        c.start(0x171a21);
        c.text(r(16., 9., 240., 30.), "滚动长截图", 17., 600, 0xf4f4f6);
        if !t.complete && !finishing {
            c.round(r(WIDTH - 28., 20., 8., 8.), 4., 0x5de1c1);
        }
        let note = t.note.unwrap_or(if t.complete {
            "长截图已完成"
        } else if t.h == 0 {
            "正在读取页面…"
        } else {
            "自动向下滚动，可随时停止"
        });
        c.label(
            r(16., 37., WIDTH - 32., 35.),
            note,
            12.5,
            400,
            0xc7cbd8,
            false,
            2,
        );
        c.round(r(14., 75., 282., view as f32 / scale + 2.), 4., 0x242832);
        if t.h > 0 {
            c.text(
                r(16., h - 82., WIDTH - 32., 26.),
                &format!("{} × {} 像素", t.width, t.height),
                12.5,
                400,
                0xc7cbd8,
            );
        }
        c.center(r(12., h - 48., 72., 40.), "取消", 14., 500, 0xf1f3f9);
        c.round(
            r(182., h - 47., WIDTH - 194., 37.),
            10.,
            if t.h == 0 || finishing {
                0x343a46
            } else {
                0x2965df
            },
        );
        c.center(
            r(182., h - 47., WIDTH - 194., 37.),
            if finishing {
                "正在准备…"
            } else if t.complete {
                "继续标注"
            } else {
                "停止并编辑"
            },
            14.,
            600,
            0xffffff,
        );
        if !c.finish() {
            return;
        }
        if full > 0 && view > 0 {
            let count = full.min(view);
            let first = (self.offset as i64 * t.h as i64 / full as i64) as i32;
            let last = (((self.offset + count) as i64 * t.h as i64 + full as i64 - 1) / full as i64)
                as i32;
            let rows = last.min(t.h) - first;
            let mut info: BITMAPINFO = zeroed();
            info.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = t.w;
            info.bmiHeader.biHeight = -rows;
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            SetStretchBltMode(c.dc(), HALFTONE);
            StretchDIBits(
                c.dc(),
                left,
                top,
                width,
                count,
                0,
                0,
                t.w,
                rows,
                t.pixels.as_ptr().add((first * t.w * 4) as usize).cast(),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            GdiFlush();
            if self.maximum > 0 {
                let len = (view * view / full).max(px(22.)).min(view);
                let y = top + (view - len) * self.offset / self.maximum;
                self.thumb = (y, len);
                let brush = CreateSolidBrush(bgr(0x8995b1));
                FillRect(
                    c.dc(),
                    &RECT {
                        left: left + width - px(6.),
                        top: y,
                        right: left + width - px(2.),
                        bottom: y + len,
                    },
                    brush,
                );
                DeleteObject(brush);
            }
        }
        c.blit(dc);
    }
}
