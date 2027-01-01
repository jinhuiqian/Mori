//! Leaf calls for the screenshot translation layer. These routines only
//! inspect the capture already owned by Dart. No allocation, callbacks, window
//! operations or retained pointers are allowed while typed data is borrowed.
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::slice;

struct Plane<'a> {
    bytes: &'a [u8],
    width: i32,
    height: i32,
}

impl<'a> Plane<'a> {
    unsafe fn read(bytes: *const u8, len: usize, width: i32) -> Option<Self> {
        if bytes.is_null()
            || !(1..=32768).contains(&width)
            || len == 0
            || len > 64_000_000 * 4
            || len % (width as usize * 4) != 0
        {
            return None;
        }
        let height = (len / (width as usize * 4)) as i32;
        if height > 32768 {
            return None;
        }
        Some(Self {
            bytes: unsafe { slice::from_raw_parts(bytes, len) },
            width,
            height,
        })
    }

    #[inline]
    fn rgb(&self, x: i32, y: i32) -> [u8; 3] {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [self.bytes[i + 2], self.bytes[i + 1], self.bytes[i]]
    }

    fn paper(&self, left: f64, top: f64, right: f64, bottom: f64) -> [u8; 3] {
        let mut values = [[0u8; 60]; 3];
        let h = bottom - top;
        let ys = [top + 0.5, bottom - 0.5, top + h * 0.19, bottom - h * 0.19];
        for column in 0..15 {
            let x = left + (column as f64 + 0.5) * (right - left) / 15.0;
            let x = (x.floor() as i32).clamp(0, self.width - 1);
            for (row, y) in ys.iter().enumerate() {
                let y = (y.floor() as i32).clamp(0, self.height - 1);
                let pixel = self.rgb(x, y);
                for i in 0..3 {
                    values[i][column * 4 + row] = pixel[i];
                }
            }
        }
        values.map(|mut v| {
            v.sort_unstable();
            v[30]
        })
    }
}

#[inline]
fn rgb(color: u32) -> [u8; 3] {
    [(color >> 16) as u8, (color >> 8) as u8, color as u8]
}

#[inline]
fn contrast([r, g, b]: [u8; 3], [pr, pg, pb]: [u8; 3]) -> u8 {
    r.abs_diff(pr).max(g.abs_diff(pg)).max(b.abs_diff(pb))
}

/// # Safety
/// The immutable BGRA span stays live for len bytes. The last parameter
/// points at a separate, aligned and writable Uint32List of seven entries.
#[no_mangle]
pub unsafe extern "C" fn mori_capture_ink_v1(
    bytes: *const u8,
    len: usize,
    width: i32,
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
    step: i32,
    result: *mut [u32; 7],
) -> i32 {
    let Some(p) = (unsafe { Plane::read(bytes, len, width) }) else {
        return 0;
    };
    if result.is_null()
        || !result.is_aligned()
        || step < 1
        || !(0.0 <= left
            && left < right
            && right <= width as f64
            && 0.0 <= top
            && top < bottom
            && bottom <= p.height as f64)
    {
        return 0;
    }
    let nx = ((right - left).ceil() as usize).div_ceil(step as usize);
    let ny = ((bottom - top).ceil() as usize).div_ceil(step as usize);
    if nx * ny > 65_536 {
        return 0;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let paper = p.paper(left, top, right, bottom);
        let mut buckets = [[0u32; 4]; 16];
        let (mut sampled, mut strokes) = (0u32, 0u32);
        for y in (top.ceil() as i32..bottom.floor() as i32).step_by(step as usize) {
            for x in (left.ceil() as i32..right.floor() as i32).step_by(step as usize) {
                let ink = p.rgb(x, y);
                let delta = contrast(ink, paper);
                sampled += 1;
                if delta < 42 {
                    continue;
                }
                strokes += 1;
                let bucket = &mut buckets[(delta >> 4) as usize];
                for i in 0..3 {
                    bucket[i] += ink[i] as u32;
                }
                bucket[3] += 1;
            }
        }
        let mut strongest = [0u32; 4];
        let limit = (strokes as f64 * 0.15).max(4.0);
        for bucket in buckets[2..].iter().rev() {
            if strongest[3] as f64 >= limit {
                break;
            }
            for i in 0..4 {
                strongest[i] += bucket[i];
            }
        }
        let [r, g, b] = paper;
        let color = u32::from_be_bytes([255, r, g, b]);
        let [red, green, blue, total] = strongest;
        unsafe {
            *result = [color, sampled, strokes, red, green, blue, total];
        }
        1
    }))
    .unwrap_or(0)
}

/// # Safety
/// The caller lends a valid immutable BGRA span of len bytes.
/// High 32 bits return the unused scan budget, low bits the available space.
/// A negative result requests the original platform implementation.
#[no_mangle]
pub unsafe extern "C" fn mori_capture_space_v1(
    bytes: *const u8,
    len: usize,
    width: i32,
    color: u32,
    horizontal: i32,
    step: i32,
    first: i32,
    start: i32,
    end: i32,
    limit: i32,
    budget: i32,
) -> i64 {
    let Some(p) = (unsafe { Plane::read(bytes, len, width) }) else {
        return -1;
    };
    let (extent, span) = if horizontal != 0 {
        (width, p.height)
    } else {
        (p.height, width)
    };
    if !matches!(step, -1 | 1)
        || !matches!(horizontal, 0 | 1)
        || !(0..extent).contains(&first)
        || start < 0
        || end <= start
        || end > span
        || !(0..=32768).contains(&limit)
        || !(0..=96000).contains(&budget)
    {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let ink = rgb(color);
        let mut remaining = budget;
        let mut free = 0;
        'probe: while free < limit && remaining >= end - start {
            let pos = first + step * free;
            if pos < 0 || pos >= extent {
                break;
            }
            remaining -= end - start;
            for n in start..end {
                let (x, y) = if horizontal != 0 { (pos, n) } else { (n, pos) };
                if contrast(p.rgb(x, y), ink) > 12 {
                    free = (free - 1).max(0);
                    break 'probe;
                }
            }
            free += 1;
        }
        (i64::from(remaining) << 32) | i64::from(free)
    }))
    .unwrap_or(-1)
}

/// # Safety
/// The caller lends a valid immutable BGRA span of len bytes. A zero step
/// checks both neighbouring rows. A signed step follows a cut-off stroke.
#[no_mangle]
pub unsafe extern "C" fn mori_capture_row_v1(
    bytes: *const u8,
    len: usize,
    width: i32,
    y: i32,
    start: i32,
    end: i32,
    step: i32,
    color: u32,
) -> i32 {
    let Some(p) = (unsafe { Plane::read(bytes, len, width) }) else {
        return -1;
    };
    if !(-1..=1).contains(&step)
        || y < 1
        || y >= p.height - 1
        || start < 0
        || end > width
        || end <= start
    {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        if step == 0 {
            for x in start..end {
                let pixel = p.rgb(x, y);
                if contrast(pixel, p.rgb(x, y - 1)) > 10 || contrast(pixel, p.rgb(x, y + 1)) > 10 {
                    return 0;
                }
            }
            return 1;
        }
        let paper = rgb(color);
        let mut touched = 0;
        let mut linked = false;
        for x in start..end {
            if contrast(p.rgb(x, y), paper) <= 12 {
                continue;
            }
            touched += 1;
            linked |= contrast(p.rgb(x, y - step), paper) > 12;
        }
        i32::from(linked && (touched as f64) <= (end - start) as f64 * 0.46)
    }))
    .unwrap_or(-1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ink_keeps_white_control_text_on_saturated_paper() {
        let mut image = [0u8; 20 * 10 * 4];
        for p in image.chunks_exact_mut(4) {
            p.copy_from_slice(&[17, 48, 255, 255]);
        }
        for y in 4..6 {
            for x in 8..12 {
                let i = (y * 20 + x) * 4;
                image[i..i + 3].fill(255);
            }
        }
        let mut output = [0; 7];
        assert_eq!(
            unsafe {
                mori_capture_ink_v1(
                    image.as_ptr(),
                    image.len(),
                    20,
                    0.0,
                    0.0,
                    20.0,
                    10.0,
                    1,
                    &mut output,
                )
            },
            1
        );
        assert_eq!(output, [0xffff3011, 200, 8, 2040, 2040, 2040, 8]);
    }

    #[test]
    fn space_stops_before_a_divider_and_debits_attempted_columns() {
        let mut image = [255u8; 8 * 4 * 4];
        image[(8 + 4) * 4] = 242;
        let n = unsafe {
            mori_capture_space_v1(
                image.as_ptr(),
                image.len(),
                8,
                0xffffffff,
                1,
                1,
                1,
                0,
                4,
                6,
                20,
            )
        };
        assert_eq!(n, (4 << 32) | 2);
        let n = unsafe {
            mori_capture_space_v1(
                image.as_ptr(),
                image.len(),
                8,
                0xffffffff,
                1,
                -1,
                7,
                0,
                4,
                6,
                9,
            )
        };
        assert_eq!(n, (1 << 32) | 2);
    }

    #[test]
    fn rows_preserve_flat_tolerance_and_connected_strokes() {
        let mut image = [255u8; 8 * 4 * 4];
        let probe = |img: &[u8], step: i32| unsafe {
            mori_capture_row_v1(img.as_ptr(), img.len(), 8, 1, 0, 8, step, 0xffffffff)
        };
        image[8 * 4] = 245;
        assert_eq!(probe(&image, 0), 1);
        image[8 * 4] = 244;
        assert_eq!(probe(&image, 0), 0);
        image[8 * 4] = 1;
        assert_eq!(probe(&image, 1), 0);
        image[0] = 1;
        assert_eq!(probe(&image, 1), 1);
        for i in 1..4 {
            image[(8 + i) * 4] = 1;
        }
        assert_eq!(probe(&image, 1), 0);
    }

    #[test]
    fn invalid_extents_request_fallback_without_reading_past_the_buffer() {
        let image = [0u8; 3];
        let mut ink = [1u32; 7];
        assert_eq!(
            unsafe { mori_capture_ink_v1(image.as_ptr(), 3, 1, 0.0, 0.0, 1.0, 1.0, 1, &mut ink) },
            0
        );
        assert_eq!(ink, [1u32; 7]);
        assert_eq!(
            unsafe { mori_capture_row_v1(image.as_ptr(), 3, 1, 0, 0, 1, 0, 0) },
            -1
        );
    }
}
