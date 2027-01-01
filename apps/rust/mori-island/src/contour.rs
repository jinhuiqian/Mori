//! Continuous capsule-to-panel contour. The low-resolution mask is rasterized
//! with the same GDI+ path the panel uses. All filtering is done in-place
//! against the existing Win32 host buffers, with no heap work per frame.

use crate::layout::Rect;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Contour {
    anchor: Rect,
    panel: Rect,
    pub(crate) bounds: Rect,
    pub(crate) reveal: Rect,
    up: bool,
    scale: f32,
    amount: f32,
    height: f32,
    left: f32,
    right: f32,
    top: f32,
    shoulder: f32,
    radius: f32,
}

const _: () = {
    assert!(std::mem::offset_of!(Contour, scale) == 68);
    assert!(std::mem::size_of::<Contour>() == 100);
};

impl Contour {
    // Keep the same compositor surface for the whole transition. All
    // coordinates in the path are local to the left edge and face baseline.
    pub(crate) fn in_frame(mut self, frame: Rect) -> Self {
        let dx = (self.bounds.left - frame.left) as f32;
        self.left += dx;
        self.right += dx;
        self.bounds = frame;
        self
    }
    pub(crate) fn new(face: Rect, panel: Rect, dpi: u32, progress: f32) -> Self {
        let scale = dpi.max(1) as f32 / 96.;
        let amount = progress.clamp(0., 1.);
        let up = panel.bottom <= face.top;
        let padding = ((26 * u64::from(dpi) + 48) / 96) as i32;
        let bounds = Rect {
            left: panel.left.min(face.left).saturating_sub(padding),
            top: panel.top.min(face.top).saturating_sub(padding),
            right: panel.right.max(face.right).saturating_add(padding),
            bottom: panel.bottom.max(face.bottom).saturating_add(padding),
        };
        let mix =
            |a: i32, b: i32| a.saturating_add((b.saturating_sub(a) as f32 * amount).round() as i32);
        let reveal = Rect {
            left: mix(face.left, panel.left),
            right: mix(face.right, panel.right),
            top: if up {
                mix(face.top, panel.top)
            } else {
                panel.top
            },
            bottom: if up {
                panel.bottom
            } else {
                mix(face.bottom, panel.bottom)
            },
        };
        let height = face.bottom.saturating_sub(face.top) as f32;
        let left = reveal.left.saturating_sub(bounds.left) as f32;
        let right = reveal.right.saturating_sub(bounds.left) as f32;
        let top = if up {
            face.top.saturating_sub(reveal.top)
        } else {
            reveal.bottom.saturating_sub(face.bottom)
        } as f32;
        let radius =
            ((height + top) * 0.5).min((height * 0.5 + 2. * scale).clamp(18. * scale, 22. * scale));
        let shoulder = (top * 0.45).min(16. * scale);
        Self {
            anchor: face,
            panel,
            bounds,
            reveal,
            up,
            scale,
            amount,
            height,
            left,
            right,
            top,
            shoulder,
            radius,
        }
    }
}

/// # Safety
/// The C++ constructor provides initialized RECTs and writable storage for
/// one Contour. It never consumes any of the output before this call returns.
#[no_mangle]
pub unsafe extern "C" fn mori_island_contour(
    out: *mut Contour,
    face: Rect,
    panel: Rect,
    dpi: u32,
    amount: f32,
) {
    unsafe { out.write(Contour::new(face, panel, dpi, amount)) }
}

fn blur(alpha: &mut [u8], temp: &mut [u8], w: usize, h: usize) {
    for (row, filtered) in alpha.chunks_exact(w * 4).zip(temp.chunks_exact_mut(w)) {
        let mut sum = u32::from(row[3]);
        if w > 1 {
            sum += u32::from(row[7])
        }
        for (x, cell) in filtered.iter_mut().enumerate() {
            if x + 2 < w {
                sum += u32::from(row[(x + 2) * 4 + 3])
            }
            if x >= 3 {
                sum -= u32::from(row[(x - 3) * 4 + 3])
            }
            *cell = ((sum + 2) / 5) as u8;
        }
    }
    for x in 0..w {
        let mut sum = u32::from(temp[x]);
        if h > 1 {
            sum += u32::from(temp[w + x])
        }
        for y in 0..h {
            if y + 2 < h {
                sum += u32::from(temp[(y + 2) * w + x])
            }
            if y >= 3 {
                sum -= u32::from(temp[(y - 3) * w + x])
            }
            alpha[(y * w + x) * 4 + 3] = ((sum + 2) / 5) as u8;
        }
    }
}

fn mix(a: u8, b: u8, v: i32) -> u8 {
    ((i32::from(a) * (256 - v) + i32::from(b) * v + 128) >> 8) as u8
}

impl Contour {
    fn shadow(
        &self,
        output: &mut [u32],
        pixels: &mut [u8],
        row: &mut [u8],
        w: usize,
        h: usize,
        cols: usize,
        rows: usize,
    ) {
        for _ in 0..2 {
            blur(pixels, row, w, h)
        }
        let mut palette = [0u32; 256];
        for (i, color) in palette.iter_mut().enumerate() {
            let s = (i as f32 * 0.28 * self.amount).round() as u32;
            *color = s << 24 | ((s * 5 / 255) << 16) | ((s * 12 / 255) << 8) | (s * 26 / 255);
        }
        let pitch = (65536. / (4. * self.scale)).round() as i32;
        let first = pitch / 2 - 32768;
        for y in 0..rows {
            let fy = (first + pitch * y as i32).clamp(0, (h as i32 - 1) * 65536);
            let y0 = (fy >> 16) as usize;
            let v = (fy >> 8) & 255;
            let above = y0 * w * 4 + 3;
            let below = (y0 + 1).min(h - 1) * w * 4 + 3;
            for (x, a) in row[..w].iter_mut().enumerate() {
                *a = mix(pixels[above + x * 4], pixels[below + x * 4], v);
            }
            let start = if self.up { y } else { rows - y - 1 } * cols;
            for (x, cell) in output[start..start + cols].iter_mut().enumerate() {
                let fx = (first + pitch * x as i32).clamp(0, (w as i32 - 1) * 65536);
                let x0 = (fx >> 16) as usize;
                let tone = mix(row[x0], row[(x0 + 1).min(w - 1)], (fx >> 8) & 255);
                *cell = palette[tone as usize];
            }
        }
    }
}

mod draw;
pub(crate) use draw::mori_island_paint_contour;

/// # Safety
/// Scan0 must point to row zero of a locked 32-bit premultiplied GDI+ bitmap.
/// Each signed-stride row contains at least 4*side bytes.
#[no_mangle]
pub unsafe extern "C" fn mori_island_round_image(
    scan: *mut u8,
    stride: i32,
    side: i32,
    radius: f32,
) {
    if scan.is_null()
        || !(1..=1024).contains(&side)
        || stride.unsigned_abs() < (4 * side) as u32
        || radius <= 0.
    {
        return;
    }
    let radius = radius.min(side as f32 * 0.5);
    let boundary = |n: i32| radius - n.min(side - 1 - n) as f32 - 0.5;
    for y in 0..side {
        let dy = boundary(y);
        if dy <= 0. {
            continue;
        }
        let data = unsafe {
            std::slice::from_raw_parts_mut(
                scan.offset(y as isize * stride as isize),
                4 * side as usize,
            )
        };
        for (x, pixel) in data.chunks_exact_mut(4).enumerate() {
            let dx = boundary(x as i32);
            if dx <= 0. {
                continue;
            }
            let d = (dx * dx + dy * dy).sqrt();
            if d <= radius - 0.75 {
                continue;
            }
            let t = ((radius + 0.75 - d) / 1.5).clamp(0., 1.);
            let alpha = (255. * (t * t * (3. - 2. * t))).round() as u16;
            for channel in pixel {
                *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8
            }
        }
    }
}
