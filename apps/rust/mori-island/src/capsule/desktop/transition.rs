//! A direct change of taskbar panels keeps the shoulder attached to the
//! strip. Content is clipped at native resolution, never stretched. Only
//! the two already rendered layers and one temporary DIB are used.
use super::*;

const DURATION: u64 = 154;
type Area = [i32; 4];
fn rect([left, top, right, bottom]: Area) -> Rect {
    Rect {
        left,
        top,
        right,
        bottom,
    }
}
fn area(r: Rect) -> Area {
    [r.left, r.top, r.right, r.bottom]
}
fn size(r: Rect) -> (i32, i32) {
    (r.right - r.left, r.bottom - r.top)
}

struct Snapshot {
    canvas: Canvas,
    frame: Rect,
    body: Area,
}
impl Snapshot {
    fn rows(&self) -> Option<&[u8]> {
        let (w, h) = size(self.frame);
        self.canvas.board_rows(w, h)
    }
}

pub struct PanelChange {
    start: u64,
    dpi: u32,
    anchor: Area,
    target: Area,
    from: Snapshot,
    current: Snapshot,
    ready: bool,
    last_t: f32,
}

impl View {
    /// Refresh only the content inside the cached outline. A native child
    /// may have received a scroll, a draft or a new thumbnail since opening.
    pub fn refresh_board(&mut self, body: Area, print: impl FnOnce(HDC) -> bool) {
        let Some((anchor, cached, dpi)) = self.cached else {
            return;
        };
        if body != cached {
            return;
        }
        let frame = Contour::new(rect(anchor), rect(body), dpi, 1.).bounds;
        let (w, h) = size(frame);
        let (cw, ch) = size(rect(body));
        if self.back.board_rows(w, h).is_none()
            || self.content.board_rows(cw, ch).is_none()
            || !print(self.content.dc)
        {
            return;
        }
        unsafe {
            GdiFlush();
        }
        let Some(src) = self.content.board_rows(cw, ch) else {
            return;
        };
        let out = unsafe { std::slice::from_raw_parts_mut(self.back.pixels, (w * h * 4) as usize) };
        for (y, line) in src.chunks_exact(cw as usize * 4).enumerate() {
            let offset = ((body[1] - frame.top + y as i32) * w + body[0] - frame.left) as usize * 4;
            for (dst, p) in out[offset..offset + line.len()]
                .chunks_exact_mut(4)
                .zip(line.chunks_exact(4))
            {
                if dst[3] == 255 {
                    dst[..3].copy_from_slice(&p[..3]);
                }
            }
        }
    }

    /// Consume the previous native frame, or the exact intermediate
    /// composition when the pointer changes direction mid-transition.
    pub fn begin_change(
        &mut self,
        prior: Option<PanelChange>,
        anchor: Area,
        target: Area,
        dpi: u32,
        now: u64,
    ) -> Option<PanelChange> {
        let from = if let Some(old) = prior {
            if old.dpi != dpi || !old.ready {
                return None;
            }
            old.current
        } else {
            let (old_anchor, body, old_dpi) = self.cached?;
            if old_dpi != dpi {
                return None;
            }
            let frame = Contour::new(rect(old_anchor), rect(body), dpi, 1.).bounds;
            Snapshot {
                canvas: std::mem::take(&mut self.back),
                frame,
                body,
            }
        };
        from.rows()?;
        let a = from.body;
        if (a[3] <= anchor[1]) != (target[3] <= anchor[1]) {
            return None;
        }
        let union = [
            a[0].min(target[0]),
            a[1].min(target[1]),
            a[2].max(target[2]),
            a[3].max(target[3]),
        ];
        let frame = Contour::new(rect(anchor), rect(union), dpi, 1.).bounds;
        let (w, h) = size(frame);
        // Large high-DPI panels can always take the normal direct path.
        if !(1..=4096).contains(&w) || !(1..=4096).contains(&h) || w * h > 2_000_000 {
            return None;
        }
        let mut canvas = Canvas::default();
        if !canvas.prepare(w, h, false) {
            return None;
        }
        Some(PanelChange {
            start: now,
            dpi,
            anchor,
            target,
            from,
            current: Snapshot {
                canvas,
                frame,
                body: a,
            },
            ready: false,
            last_t: 0.,
        })
    }
}

impl PanelChange {
    pub fn finished(&self, now: u64, anchor: Area, target: Area, dpi: u32, open: bool) -> bool {
        (open
            && (now.saturating_sub(self.start) >= DURATION
                || self.ready && self.current.body == target && self.last_t >= 0.9))
            || self.dpi != dpi
            || self.anchor != anchor
            || self.target != target
    }
    pub fn visible(&self) -> Area {
        self.current.body
    }
    pub fn staged(&self) -> bool {
        self.ready
    }

    pub fn draw(&mut self, view: &View, now: u64, amount: f32) -> Option<(HDC, [i32; 4], Area)> {
        // If dismissed mid-switch, fold the visible frame, not the target.
        if amount >= 1. {
            self.last_t = (now.saturating_sub(self.start) as f32 / DURATION as f32).clamp(0., 1.);
        }
        let t = self.last_t;
        // Ease in for the first few pixels too. The departing title stays
        // whole while the outline starts moving, even across three columns.
        let f = smooth(t + 0.55 * t * t * (1. - t));
        let body = std::array::from_fn(|i| {
            self.from.body[i] + ((self.target[i] - self.from.body[i]) as f32 * f).round() as i32
        });
        let frame = self.current.frame;
        let shape = Contour::new(rect(self.anchor), rect(body), self.dpi, amount).in_frame(frame);
        let body = area(shape.reveal);
        let (w, h) = size(frame);
        let next_frame = Contour::new(rect(self.anchor), rect(self.target), self.dpi, 1.).bounds;
        let (nw, nh) = size(next_frame);
        let target = view.back.pixels_for(nw, nh)?;
        let old = self.from.rows()?;
        let canvas = &mut self.current.canvas;
        if !canvas.prepare(w, h, true) {
            return None;
        }
        unsafe {
            GdiFlush();
            if !mori_island_paint_contour(&shape, canvas.pixels.cast()) {
                return None;
            }
        }
        let out =
            unsafe { std::slice::from_raw_parts_mut(canvas.pixels, w as usize * h as usize * 4) };
        // Do not cross-dissolve legible glyphs from unrelated panels.
        let enter = smooth((t - 0.26) / 0.60);
        let leave = 1. - smooth((t - 0.02) / 0.38);
        // Retain the common baseline. The old layer fades over a short
        // interval while the destination approaches at its true pixel size.
        for (src, src_frame, b, opacity) in [
            (old, self.from.frame, self.from.body, leave),
            (target, next_frame, self.target, enter),
        ] {
            if opacity <= 0. {
                continue;
            }
            let left = body[0].max(b[0]).max(src_frame.left).max(frame.left);
            let right = body[2].min(b[2]).min(src_frame.right).min(frame.right);
            if left >= right {
                continue;
            }
            let stride = (right - left) as usize * 4;
            let (sw, _) = size(src_frame);
            let alpha = (opacity * panel_ink(amount) * 256.).round() as u32;
            let top = body[1].max(b[1]).max(src_frame.top).max(frame.top);
            let bottom = body[3].min(b[3]).min(src_frame.bottom).min(frame.bottom);
            // Fade at moving crop edges only. Otherwise the outline of the
            // smaller bitmap briefly appears as a rectangle inside the shell.
            let edge = |i: usize| (body[i].abs_diff(b[i]) * 3).min(self.dpi / 3);
            let [l, t, r, bottom_fade] = [edge(0), edge(1), edge(2), edge(3)];
            let coverage = |distance: u32, extent: u32| {
                if distance >= extent {
                    256
                } else {
                    distance * 256 / extent
                }
            };
            for y in top..bottom {
                let row_alpha = alpha
                    * coverage((y - top) as u32, t)
                        .min(coverage((bottom - y - 1) as u32, bottom_fade))
                    >> 8;
                if row_alpha == 0 {
                    continue;
                }
                let d = ((y - frame.top) * w + left - frame.left) as usize * 4;
                let s = ((y - src_frame.top) * sw + left - src_frame.left) as usize * 4;
                for (x, (dst, pixel)) in out[d..d + stride]
                    .chunks_exact_mut(4)
                    .zip(src[s..s + stride].chunks_exact(4))
                    .enumerate()
                {
                    if pixel[3] == 255 {
                        let edge =
                            coverage(x as u32, l).min(coverage((stride / 4 - 1 - x) as u32, r));
                        tint_panel_pixel(dst, pixel, row_alpha * edge >> 8);
                    }
                }
            }
        }
        self.current.body = area(shape.reveal);
        self.ready = true;
        Some((canvas.dc, [frame.left, frame.top, w, h], self.current.body))
    }
}
