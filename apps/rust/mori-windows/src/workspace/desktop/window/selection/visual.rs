//! Bounded OCR for explicit translation gestures. No screen access during
//! discovery. A double-click or multi-line drag needs a visible selection.
use super::*;
use crate::graphics::Buffer;
use crate::translation::ocr::{self, Line};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};

type Point = (i32, i32);
const MAX_PIXELS: usize = 1_200_000;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Region {
    origin: Point,
    size: Point,
    from: Point,
    to: Point,
    scale: i32,
    plain: bool,
}
pub(super) struct Patch {
    pub pixels: Arc<Vec<u8>>,
    pub width: usize,
    pub height: usize,
    pub band: Band,
}
#[derive(Clone, Copy)]
pub(super) enum Band {
    Marked,
    Line(f32),
}

fn client(root: HWND) -> Option<[i32; 4]> {
    unsafe {
        let mut b: RECT = zeroed();
        let mut pt = POINT { x: 0, y: 0 };
        if GetClientRect(root, &mut b) == 0 || ClientToScreen(root, &mut pt) == 0 {
            return None;
        }
        Some([
            pt.x,
            pt.y,
            pt.x.checked_add(b.right)?,
            pt.y.checked_add(b.bottom)?,
        ])
    }
}
impl Region {
    pub fn from_window(
        root: usize,
        a: Point,
        b: Point,
        element: [i32; 4],
        plain: bool,
    ) -> Option<Self> {
        let win = root as HWND;
        let [l, t, r, bottom] = client(win)?;
        let surface = [
            l.max(element[0]),
            t.max(element[1]),
            r.min(element[2]),
            bottom.min(element[3]),
        ];
        Self::plan(a, b, surface, unsafe { GetDpiForWindow(win) }, plain)
    }
    fn plan(
        mut a: Point,
        mut b: Point,
        [left, top, right, bottom]: [i32; 4],
        dpi: u32,
        plain: bool,
    ) -> Option<Self> {
        if ![a, b]
            .iter()
            .all(|&(x, y)| (left..right).contains(&x) && (top..bottom).contains(&y))
        {
            return None;
        }
        let scale = dpi.clamp(96, 384) as i32;
        let px = |d: i32| (d * scale + 48) / 96;
        let dx = a.0.abs_diff(b.0);
        let dy = a.1.abs_diff(b.1);
        if dx > px(1440) as u32 || dy > px(240) as u32 {
            return None;
        }
        let multi = dy > px(10) as u32;
        let word = !multi && dx <= 6;
        if multi && a.1 > b.1 || !multi && a.0 > b.0 {
            std::mem::swap(&mut a, &mut b);
        }
        let grow = px(if word {
            164
        } else if multi {
            360
        } else {
            10
        });
        let x = left.max(a.0.min(b.0).saturating_sub(grow));
        let y = top.max(a.1.min(b.1).saturating_sub(px(21)));
        let w = right.min(a.0.max(b.0).saturating_add(grow)) - x;
        let h = bottom.min(a.1.max(b.1).saturating_add(px(21))) - y;
        if w < 8 || h < 8 || w as usize * h as usize > MAX_PIXELS {
            return None;
        }
        Some(Self {
            origin: (x, y),
            size: (w, h),
            from: (a.0 - x, a.1 - y),
            to: (b.0 - x, b.1 - y),
            scale,
            plain: plain && !multi && dx >= px(14) as u32,
        })
    }
    // Reject a changed owner, a capture-restricted surface, a partially
    // hidden crop or an overlay. Do not capture behind other windows.
    unsafe fn exposed(&self, owner: HWND) -> bool {
        let (x, y) = self.origin;
        let (w, h) = self.size;
        let mut affinity = 0;
        if GetForegroundWindow() != owner
            || IsIconic(owner) != 0
            || IsWindowVisible(owner) == 0
            || (GetWindowDisplayAffinity(owner, &mut affinity) != 0 && affinity != 0)
        {
            return false;
        }
        let Some([l, t, r, b]) = client(owner) else {
            return false;
        };
        if x < l || y < t || x + w > r || y + h > b {
            return false;
        }
        for (cx, cy) in [
            (x, y),
            (x + w - 1, y),
            (x, y + h - 1),
            (x + w - 1, y + h - 1),
            (x + w / 2, y + h / 2),
        ] {
            if GetAncestor(WindowFromPoint(POINT { x: cx, y: cy }), GA_ROOT) != owner {
                return false;
            }
        }
        let mut prev = owner;
        for _ in 0..128 {
            prev = GetWindow(prev, GW_HWNDPREV);
            if prev.is_null() {
                return true;
            }
            if IsWindowVisible(prev) == 0 || IsIconic(prev) != 0 {
                continue;
            }
            let mut rect: RECT = zeroed();
            if GetWindowRect(prev, &mut rect) == 0 {
                return false;
            }
            if rect.left < x + w && rect.right > x && rect.top < y + h && rect.bottom > y {
                let mut cloak = 0u32;
                DwmGetWindowAttribute(
                    prev,
                    DWMWA_CLOAKED as u32,
                    (&mut cloak as *mut u32).cast(),
                    4,
                );
                if cloak == 0 {
                    return false;
                }
            }
        }
        false
    }
    pub unsafe fn capture(&self, owner: HWND, current: impl Fn() -> bool) -> Option<Patch> {
        if cfg!(test) || !current() || !self.exposed(owner) {
            return None;
        }
        let (w, h) = self.size;
        let mut image = Buffer::alloc(w, h).ok()?;
        let screen = GetDC(null_mut());
        if screen.is_null() {
            return None;
        }
        let copied = BitBlt(
            image.dc,
            0,
            0,
            w,
            h,
            screen,
            self.origin.0,
            self.origin.1,
            SRCCOPY | CAPTUREBLT,
        );
        ReleaseDC(null_mut(), screen);
        if copied == 0 || !current() || !self.exposed(owner) {
            return None;
        }
        self.prepare(image.pixels())
    }

    // The selection fill occupies a large part of the pixels around the
    // pointer. Estimate it locally, including grey and dark mode highlights.
    fn marked(&self, raw: &[u8]) -> Option<Vec<(usize, usize, usize, [u8; 3])>> {
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        let px = |n: usize| (n * self.scale as usize + 48) / 96;
        let (x, y) = (self.from.0 as usize, self.from.1 as usize);
        let (x2, y2) = (self.to.0 as usize, self.to.1 as usize);
        let multi = y.abs_diff(y2) > px(10);
        let word = !multi && x.abs_diff(x2) <= 6;
        let sample = if word {
            x
        } else if multi {
            (x + px(6)).min(w - 1)
        } else {
            x + (x2 - x) / 2
        };
        let at = |x: usize, y: usize| -> [u8; 3] {
            let n = (y * w + x) * 4;
            [raw[n], raw[n + 1], raw[n + 2]]
        };
        let mut colors = Vec::new();
        for cy in y.saturating_sub(px(9))..(y + px(10)).min(h) {
            for cx in sample.saturating_sub(px(8))..(sample + px(9)).min(w) {
                colors.push(at(cx, cy));
            }
        }
        colors.sort_unstable();
        let dominant = colors.chunk_by(|a, b| a == b).max_by_key(|row| row.len())?;
        if dominant.len() * 5 < colors.len() {
            return None;
        }
        let fill = dominant[0];
        let is_fill = |x, y| distance(at(x, y), fill) <= 12;
        // A page background or a full-width uniform panel is not evidence
        // of a marked word. No guessing from a nearby unselected line.
        if [0, h - 1]
            .into_iter()
            .all(|row| (0..w).step_by(2).filter(|&col| is_fill(col, row)).count() * 4 >= w)
        {
            return None;
        }
        let mut rows = Vec::new();
        for row in 0..h {
            let mut first = w;
            let mut last = 0;
            let mut count = 0;
            let mut gap = 0;
            let mut max_gap = 0;
            for col in 0..w {
                if is_fill(col, row) {
                    first = first.min(col);
                    last = col + 1;
                    count += 1;
                    max_gap = max_gap.max(gap);
                    gap = 0;
                } else if count > 0 {
                    gap += 1;
                }
            }
            if max_gap > px(22) {
                return None;
            }
            if count < 5 || count * 5 < last - first || (word && (first == 0 || last == w)) {
                continue;
            }
            if !multi && (first > x + px(5) || last + px(5) < x2) {
                continue;
            }
            if !word && !multi {
                first = first.max(x.saturating_sub(px(2)));
                last = last.min(x2 + px(2));
                if last <= first {
                    continue;
                }
            }
            rows.push((row, first, last, fill));
        }
        let first = rows.first()?;
        let last = rows.last()?;
        if rows.len() < px(6)
            || first.0 > y + px(4)
            || last.0 + px(4) < y2
            || first.0 + px(24) < y
            || last.0 > y2 + px(24)
            || rows.windows(2).any(|pair| pair[1].0 - pair[0].0 > px(9))
        {
            return None;
        }
        if multi && (first.1.abs_diff(x) > px(14) || last.2.abs_diff(x2) > px(14)) {
            return None;
        }
        Some(rows)
    }
    fn prepare(&self, raw: &[u8]) -> Option<Patch> {
        let (w, h) = (self.size.0 as usize, self.size.1 as usize);
        if raw.len() != w * h * 4 {
            return None;
        }
        let rows = self.marked(raw);
        let (left, top, right, bottom, band) = if let Some(mask) = &rows {
            let x = mask.iter().map(|v| v.1).min()?;
            let end = mask.iter().map(|v| v.2).max()?;
            (x, mask.first()?.0, end, mask.last()?.0 + 1, Band::Marked)
        } else if self.plain {
            let mid = ((self.from.1 + self.to.1) / 2) as usize;
            let dy = (13 * self.scale / 96) as usize;
            let top = mid.saturating_sub(dy);
            (
                self.from.0 as usize,
                top,
                self.to.0 as usize,
                (mid + dy + 1).min(h),
                Band::Line((mid - top) as f32),
            )
        } else {
            return None;
        };
        let zoom = if bottom - top <= 38 && right - left <= 680 {
            2
        } else {
            1
        };
        let pad = 8;
        let width = (right - left) * zoom + 2 * pad;
        let height = (bottom - top) * zoom + 2 * pad;
        if width * height > MAX_PIXELS {
            return None;
        }
        let mut pixels = vec![255u8; width * height * 4];
        let mut ink = 0;
        let mut write = |x: usize, y: usize, v: u8| {
            if v < 172 {
                ink += 1;
            }
            for dy in 0..zoom {
                let n = ((pad + (y - top) * zoom + dy) * width + pad + (x - left) * zoom) * 4;
                pixels[n..n + zoom * 4].fill(v);
            }
        };
        let band = match rows {
            Some(rows) => {
                for (y, l, r, color) in rows {
                    for x in l..r {
                        let n = (y * w + x) * 4;
                        let diff = distance([raw[n], raw[n + 1], raw[n + 2]], color);
                        write(x, y, 255 - diff.saturating_sub(10).saturating_mul(2));
                    }
                }
                band
            }
            None => {
                let luma = |x: usize, y: usize| {
                    let n = (y * w + x) * 4;
                    ((raw[n] as u32 * 29 + raw[n + 1] as u32 * 150 + raw[n + 2] as u32 * 77) >> 8)
                        as u8
                };
                let mid = (top + bottom) / 2;
                let dark = [
                    luma(left, mid),
                    luma(right - 1, mid),
                    luma(left, top),
                    luma(right - 1, top),
                ]
                .into_iter()
                .filter(|&v| v < 128)
                .count()
                    >= 3;
                for y in top..bottom {
                    for x in left..right {
                        let v = luma(x, y);
                        write(x, y, if dark { 255 - v } else { v });
                    }
                }
                let Band::Line(y) = band else { return None };
                Band::Line(y * zoom as f32 + pad as f32)
            }
        };
        if ink < 6 || ink * 2 > (right - left) * (bottom - top) {
            return None;
        }
        Some(Patch {
            pixels: Arc::new(pixels),
            width,
            height,
            band,
        })
    }
}
fn distance(a: [u8; 3], b: [u8; 3]) -> u8 {
    a[0].abs_diff(b[0])
        .max(a[1].abs_diff(b[1]))
        .max(a[2].abs_diff(b[2]))
}
impl Band {
    pub fn read(&self, lines: Vec<Line>) -> Option<String> {
        let lines: Vec<_> = lines
            .into_iter()
            .filter(|l| match self {
                Self::Marked => true,
                Self::Line(y) => (*y - l.y - l.h * 0.5).abs() <= l.h * 0.52,
            })
            .collect();
        if lines.is_empty() || lines.iter().any(|l| l.score < 0.70 || !l.score.is_finite()) {
            return None;
        }
        let text = ocr::formatted(&lines);
        let value = text.trim();
        (value.chars().any(char::is_alphanumeric)
            && value.encode_utf16().count() <= MAX_UNITS
            && !value.contains('\0'))
        .then(|| value.to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_selection_limits_and_local_masks() {
        assert!(Region::plan((-80, 0), (21, 0), [-200, -100, 0, 200], 96, true).is_none());
        assert!(Region::plan((0, 0), (800, 500), [0, 0, 900, 700], 96, true).is_none());
        let mark = Region::plan((-110, 0), (-110, 0), [-300, -100, 0, 120], 96, false).unwrap();
        let (w, h) = (mark.size.0 as usize, mark.size.1 as usize);
        let mut pixels = vec![255; w * h * 4];
        assert!(mark.prepare(&pixels).is_none());
        let x = mark.from.0 as usize;
        let mut fill = |x1, x2, y1, y2, c: &[u8]| {
            for y in y1..y2 {
                for x in x1..x2 {
                    let n = (y * w + x) * 4;
                    pixels[n..n + 3].copy_from_slice(c);
                }
            }
        };
        fill(x - 36, x + 36, 11usize, 31usize, &[234, 150, 80]);
        fill(x - 13, x - 10, 14, 28, &[255, 255, 255]);
        fill(x + 57, x + 72, 14, 28, &[0, 0, 0]);
        let p = mark.prepare(&pixels).unwrap();
        assert_eq!(p.width, 72 * 2 + 16);
        assert_eq!(p.height, 20 * 2 + 16);
        let mut line = Line {
            text: "Project".into(),
            score: 0.96,
            x: 8.,
            y: 7.,
            w: 80.,
            h: 24.,
            keep: false,
        };
        assert_eq!(p.band.read(vec![line.clone()]).as_deref(), Some("Project"));
        line.score = 0.55;
        assert!(p.band.read(vec![line.clone()]).is_none());
        line.score = 0.94;
        assert!(Band::Line(61.).read(vec![line]).is_none());
    }

    #[test]
    fn reverse_drag_and_multiline_selection_do_not_include_the_other_column() {
        let bounds = [-500, 0, 0, 500];
        let a = (-230, 100);
        let b = (-390, 142);
        let region = Region::plan(b, a, bounds, 96, true).unwrap();
        assert_eq!(region, Region::plan(a, b, bounds, 96, false).unwrap());
        let (w, h) = (region.size.0 as usize, region.size.1 as usize);
        let mut src = vec![34; 4 * w * h];
        assert!(region.prepare(&src).is_none());
        for (l, r, y) in [(270, 430, 12), (48, 430, 33), (48, 110, 54)] {
            for row in y..y + 18 {
                let n = (row * w + l) * 4;
                src[n..n + (r - l) * 4].fill(141);
                if row > y + 2 && row < y + 15 {
                    src[n + 48..n + 60].fill(0);
                }
            }
        }
        let masked = region.prepare(&src).unwrap();
        assert_eq!(masked.width, 430 - 48 + 16);
        assert!(
            masked.pixels[(8 * masked.width + 8) * 4..(8 * masked.width + 212) * 4]
                .iter()
                .all(|v| *v == 255)
        );
    }

    #[test]
    #[ignore = "requires packaged OCR and ONNX runtime"]
    fn read_selected_glyphs_with_the_packaged_model() {
        use crate::graphics::{r, Canvas};
        let (width, height) = (400, 44);
        let start = Instant::now();
        let ocr = ocr::Reader::open().unwrap();
        let load = start.elapsed();
        for highlighted in [true, false] {
            let mut c = Canvas::new(width, height, 1., &crate::data::fonts()).unwrap();
            c.start(0xffffff);
            if highlighted {
                c.round(r(110., 10., 150., 24.), 0., 0x2473de);
            }
            for (x, text) in [(8., "Ignore"), (114., "Project notes"), (278., "Other")] {
                c.text(
                    r(x, 10., 145., 24.),
                    text,
                    18.,
                    500,
                    if highlighted && x == 114. {
                        0xffffff
                    } else {
                        0x202029
                    },
                );
            }
            assert!(c.finish());
            let (a, b) = if highlighted {
                ((185, 22), (185, 22))
            } else {
                ((261, 22), (110, 22))
            };
            let region = Region::plan(a, b, [0, 0, width, height], 96, !highlighted).unwrap();
            let (w, h) = region.size;
            let mut raw = unsafe { Buffer::alloc(w, h).unwrap() };
            unsafe {
                assert_ne!(
                    BitBlt(
                        raw.dc,
                        0,
                        0,
                        w,
                        h,
                        c.dc(),
                        region.origin.0,
                        region.origin.1,
                        SRCCOPY
                    ),
                    0
                );
            }
            let now = Instant::now();
            let patch = region
                .prepare(raw.pixels())
                .expect("bounded selection pixels");
            let lines = ocr.read(&patch.pixels, patch.width, patch.height).unwrap();
            println!(
                "selected={highlighted} load={load:?} inference={:?} result={lines:?}",
                now.elapsed()
            );
            let value = patch.band.read(ocr::paragraphs(lines)).unwrap();
            assert_eq!(value.replace(' ', "").to_lowercase(), "projectnotes");
        }
    }
}
