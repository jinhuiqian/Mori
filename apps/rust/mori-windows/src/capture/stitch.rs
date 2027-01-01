//! Bounded, synchronous operations on pixels owned by the capture worker.
//! The scrolling matcher returns scores for the caller's ambiguity checks.
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::slice;

const COLUMNS: usize = 40;
const ROW: usize = COLUMNS * 3;
const MAX_PIXELS: usize = 64_000_000;
const MAX_HEIGHT: usize = 16_000;
const MAX_WIDTH: usize = 32_768;
const MAX_PREVIEW: usize = 280;

fn guarded(call: impl FnOnce() -> i32) -> i32 {
    catch_unwind(AssertUnwindSafe(call)).unwrap_or(-1)
}

fn sampled(bytes: &[u8]) -> impl Iterator<Item = [u8; 3]> + '_ {
    bytes
        .chunks_exact(4)
        .step_by((bytes.len() / 4 / 5000).max(1))
        .map(|p| [p[0], p[1], p[2]])
}
fn matches_samples(old: impl Iterator<Item = [u8; 3]>, new: &[u8]) -> bool {
    let (mut sum, mut changed, mut count) = (0usize, 0usize, 0usize);
    for (a, b) in old.zip(sampled(new)) {
        let delta = a[0].abs_diff(b[0]) as usize
            + a[1].abs_diff(b[1]) as usize
            + a[2].abs_diff(b[2]) as usize;
        sum += delta;
        changed += usize::from(delta > 24);
        count += 1;
    }
    count != 0 && sum as f64 / ((count * 3) as f64) < 0.8 && changed as f64 / (count as f64) < 0.015
}

/// Store exactly the same sample as the frame comparison, without retaining
/// a second copy of a full-resolution screen while waiting for scrolling.
#[derive(Default)]
pub(crate) struct StabilitySample {
    len: usize,
    pixels: Vec<[u8; 3]>,
}
impl StabilitySample {
    pub(crate) fn update(&mut self, bytes: &[u8]) {
        self.len = bytes.len();
        self.pixels.clear();
        self.pixels.extend(sampled(bytes));
    }
    pub(crate) fn matches(&self, bytes: &[u8]) -> bool {
        self.len == bytes.len() && matches_samples(self.pixels.iter().copied(), bytes)
    }
}
/// # Safety
/// Each source is immutable and spans len BGRA bytes for this leaf call.
#[no_mangle]
pub unsafe extern "C" fn mori_scroll_stable_v1(old: *const u8, new: *const u8, len: usize) -> i32 {
    if old.is_null() || new.is_null() || len == 0 || len % 4 != 0 || len > MAX_PIXELS * 4 {
        return -1;
    }
    guarded(|| {
        let old = unsafe { slice::from_raw_parts(old, len) };
        let new = unsafe { slice::from_raw_parts(new, len) };
        i32::from(matches_samples(sampled(old), new))
    })
}

/// # Safety
/// Source spans len immutable bytes, and target spans capacity writable
/// bytes disjoint from source. No buffer is retained.
#[no_mangle]
pub unsafe extern "C" fn mori_scroll_sample_v1(
    source: *const u8,
    len: usize,
    width: i32,
    first: i32,
    count: i32,
    target: *mut u8,
    capacity: usize,
) -> i32 {
    if source.is_null()
        || target.is_null()
        || !(16..=MAX_WIDTH as i32).contains(&width)
        || len > MAX_PIXELS * 4
        || len % (width as usize * 4) != 0
        || first < 0
        || !(1..=512).contains(&count)
    {
        return -1;
    }
    let width = width as usize;
    let height = len / (width * 4);
    let range = first as usize..first as usize + count as usize;
    if height > MAX_HEIGHT || range.end > height || capacity != ROW * height {
        return -1;
    }
    guarded(|| {
        let source = unsafe { slice::from_raw_parts(source, len) };
        // Only borrow this call's output range, at most 512 x 120 bytes.
        let dest =
            unsafe { slice::from_raw_parts_mut(target.add(range.start * ROW), range.len() * ROW) };
        let columns: [usize; COLUMNS] = std::array::from_fn(|x| {
            let at =
                (width as f64 * (0.035 + 0.93 * x as f64 / (COLUMNS - 1) as f64)).floor() as usize;
            at.min(width - 1) * 4
        });
        for (y, row) in range.zip(dest.chunks_exact_mut(ROW)) {
            let start = y * width * 4;
            for (out, &x) in row.chunks_exact_mut(3).zip(columns.iter()) {
                out.copy_from_slice(&source[start + x..start + x + 3]);
            }
        }
        0
    })
}

#[inline]
fn difference(a: &[u8; ROW], b: &[u8; ROW]) -> u16 {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::*;
        // Seven full unaligned vectors and one final half-vector. SAD
        // is exact here: the largest row sum is 120 * 255 = 30,600.
        unsafe {
            let mut acc = _mm_setzero_si128();
            for offset in (0..112).step_by(16) {
                let l = _mm_loadu_si128(a.as_ptr().add(offset).cast());
                let r = _mm_loadu_si128(b.as_ptr().add(offset).cast());
                acc = _mm_add_epi64(acc, _mm_sad_epu8(l, r));
            }
            let tail = |row: &[u8; ROW]| {
                _mm_cvtsi64_si128(row.as_ptr().add(112).cast::<i64>().read_unaligned())
            };
            acc = _mm_add_epi64(acc, _mm_sad_epu8(tail(a), tail(b)));
            _mm_cvtsi128_si32(_mm_add_epi64(acc, _mm_srli_si128::<8>(acc))) as u16
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    a.iter().zip(b).map(|(l, r)| l.abs_diff(*r) as u16).sum()
}

fn score(old: &[[u8; ROW]], new: &[[u8; ROW]], header: usize, footer: usize, shift: usize) -> f64 {
    let end = new.len() - footer - shift;
    let step = ((end - header) / 90).max(1);
    // Maximum is 177 rows when the span is 179 and step is one. A
    // fixed scratch buffer avoids a growable Dart list per candidate.
    let mut errors = [0u16; 180];
    let mut n = 0;
    let mut texture = 0.0;
    for y in (header + 1..end - 1).step_by(step) {
        errors[n] = difference(&old[y + shift], &new[y]);
        texture += difference(&new[y], &new[y - 1]) as f64 / ROW as f64;
        n += 1;
    }
    if n < 12 || texture / (n as f64) < 0.35 {
        return -1.0;
    }
    errors[..n].sort_unstable();
    let keep = (n as f64 * 0.9).floor() as usize;
    let mut sum = 0.0;
    for &delta in &errors[..keep] {
        // Preserve the original f64 accumulation order after trimming.
        sum += delta as f64 / ROW as f64;
    }
    sum / keep as f64
}

/// # Safety
/// Each input is a packed read-only BGR sample of len bytes. Target is
/// disjoint, aligned and writable for capacity f64 entries.
#[no_mangle]
pub unsafe extern "C" fn mori_scroll_scores_v1(
    before: *const u8,
    after: *const u8,
    len: usize,
    header: i32,
    footer: i32,
    first: i32,
    count: i32,
    target: *mut f64,
    capacity: i32,
) -> i32 {
    if before.is_null()
        || after.is_null()
        || target.is_null()
        || !target.is_aligned()
        || len % ROW != 0
        || len > MAX_HEIGHT * ROW
        || header < 0
        || footer < 0
        || first < 1
        || !(1..=32).contains(&count)
        || !(count..=32).contains(&capacity)
    {
        return -1;
    }
    let height = len / ROW;
    if i64::from(header) + i64::from(footer) + i64::from(first) + i64::from(count) > height as i64 {
        return -1;
    }
    guarded(|| {
        let a = unsafe { slice::from_raw_parts(before.cast::<[u8; ROW]>(), height) };
        let b = unsafe { slice::from_raw_parts(after.cast::<[u8; ROW]>(), height) };
        let out = unsafe { slice::from_raw_parts_mut(target, count as usize) };
        for (i, value) in out.iter_mut().enumerate() {
            *value = score(a, b, header as usize, footer as usize, first as usize + i);
        }
        0
    })
}

/// # Safety
/// A single immutable captured segment spans len bytes. Target is a
/// separate writable BGRA buffer of capacity bytes, shared only between calls.
#[no_mangle]
pub unsafe extern "C" fn mori_scroll_preview_v1(
    source: *const u8,
    len: usize,
    width: i32,
    origin: i32,
    first: i32,
    count: i32,
    target: *mut u8,
    capacity: usize,
) -> i32 {
    if source.is_null()
        || target.is_null()
        || !(1..=MAX_WIDTH as i32).contains(&width)
        || !(0..MAX_HEIGHT as i32).contains(&origin)
        || !(0..MAX_HEIGHT as i32).contains(&first)
        || !(1..=256).contains(&count)
        || len % (width as usize * 4) != 0
        || len > MAX_PIXELS * 4
    {
        return -1;
    }
    let (width, origin, first, count) = (
        width as usize,
        origin as usize,
        first as usize,
        count as usize,
    );
    let preview = width.min(MAX_PREVIEW);
    let height = len / (width * 4);
    let stride = preview * 4;
    if origin + height > MAX_HEIGHT
        || (first + count) * stride > capacity
        || capacity > MAX_HEIGHT * stride
        || first * width / preview < origin
        || (first + count - 1) * width / preview >= origin + height
    {
        return -1;
    }
    guarded(|| {
        let source = unsafe { slice::from_raw_parts(source, len) };
        let dest = unsafe { slice::from_raw_parts_mut(target.add(first * stride), count * stride) };
        let mut columns = [0usize; MAX_PREVIEW];
        for (x, offset) in columns[..preview].iter_mut().enumerate() {
            *offset = x * width / preview * 4;
        }
        for (row, dst) in dest.chunks_exact_mut(stride).enumerate() {
            let y = (first + row) * width / preview - origin;
            let src = &source[y * width * 4..][..width * 4];
            if preview == width {
                dst.copy_from_slice(src);
                for p in dst.chunks_exact_mut(4) {
                    p[3] = 255;
                }
            } else {
                for (p, &x) in dst.chunks_exact_mut(4).zip(columns.iter()) {
                    p.copy_from_slice(&[src[x], src[x + 1], src[x + 2], 255]);
                }
            }
        }
        0
    })
}

/// # Safety
/// The caller grants exclusive access to the indicated mutable RGBA
/// buffer. Only this chunk is modified, without touching alpha.
#[no_mangle]
pub unsafe extern "C" fn mori_capture_swap_rb_v1(
    bytes: *mut u8,
    len: usize,
    first: usize,
    count: usize,
) -> i32 {
    if bytes.is_null()
        || len > MAX_PIXELS * 4
        || len % 4 != 0
        || first % 4 != 0
        || count % 4 != 0
        || count > 256 * 1024
        || first > len
        || count > len - first
    {
        return -1;
    }
    guarded(|| {
        let span = unsafe { slice::from_raw_parts_mut(bytes.add(first), count) };
        #[cfg(target_arch = "x86_64")]
        let span = {
            use std::arch::x86_64::*;
            let mut chunks = span.chunks_exact_mut(16);
            unsafe {
                let mask = _mm_set1_epi32(0x00ff00ff);
                for part in &mut chunks {
                    let p = part.as_mut_ptr().cast();
                    let all = _mm_loadu_si128(p);
                    let rb = _mm_and_si128(all, mask);
                    let swapped = _mm_or_si128(_mm_srli_epi32::<16>(rb), _mm_slli_epi32::<16>(rb));
                    _mm_storeu_si128(p, _mm_or_si128(_mm_andnot_si128(mask, all), swapped));
                }
            }
            chunks.into_remainder()
        };
        for p in span.chunks_exact_mut(4) {
            p.swap(0, 2);
        }
        0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scores_preserve_blinking_area_and_reject_uniform_samples() {
        let mut old = [[0; ROW]; 300];
        for (i, row) in old.iter_mut().enumerate() {
            for (j, b) in row.iter_mut().enumerate() {
                *b = (i * 37 + j * 17 + (i >> 2)) as u8;
            }
        }
        let mut next = [[0; ROW]; 300];
        next[..230].copy_from_slice(&old[70..]);
        next[62].fill(254);
        assert_eq!(score(&old, &next, 0, 0, 70), 0.0);
        assert!(score(&old, &next, 0, 0, 69) > 3.0);
        assert_eq!(score(&old, &[[7; ROW]; 300], 0, 0, 70), -1.0);
        assert_eq!(difference(&[0; ROW], &[255; ROW]), 30600);
    }

    #[test]
    fn retained_scroll_samples_match_the_original_even_at_step_boundaries() {
        let mut sample = StabilitySample::default();
        for pixels in [4999, 5000, 9999, 10000, 15001, 640 * 480, 1920 * 1080] {
            let old = vec![80; 4 * pixels];
            sample.update(&old);
            assert!(sample.pixels.len() < 10000);
            let mut current = old.clone();
            for step in [0, 113, 30, 8] {
                if step != 0 {
                    for i in (0..current.len()).step_by(4 * step) {
                        current[i] = 188;
                    }
                }
                let expected = unsafe {
                    mori_scroll_stable_v1(old.as_ptr(), current.as_ptr(), old.len()) == 1
                };
                assert_eq!(sample.matches(&current), expected);
            }
            assert!(!sample.matches(&old[4..]));
        }
    }
    #[test]
    fn stable_ignores_alpha_and_preserves_both_thresholds() {
        let a = [0; 400];
        let mut b = [0; 400];
        for p in b.chunks_exact_mut(4) {
            p[3] = 255;
        }
        let compare = |b: &[u8]| unsafe { mori_scroll_stable_v1(a.as_ptr(), b.as_ptr(), a.len()) };
        assert_eq!(compare(&b), 1);
        b[0] = 25;
        assert_eq!(compare(&b), 1);
        b[4] = 25;
        assert_eq!(compare(&b), 0);
        b[4] = 0;
        b[0] = 240;
        assert_eq!(compare(&b), 0);
    }

    #[test]
    fn unaligned_preview_sample_and_channel_swap_stay_in_bounds() {
        let mut src = vec![37u8; 1 + 32 * 32 * 4 + 1];
        let pixels = &mut src[1..1 + 32 * 32 * 4];
        for (i, p) in pixels.chunks_exact_mut(4).enumerate() {
            p.copy_from_slice(&[i as u8, (i / 32) as u8, 17, 92]);
        }
        let mut rows = [0u8; 32 * ROW];
        assert_eq!(
            unsafe {
                mori_scroll_sample_v1(
                    pixels.as_ptr(),
                    pixels.len(),
                    32,
                    0,
                    32,
                    rows.as_mut_ptr(),
                    rows.len(),
                )
            },
            0
        );
        assert_eq!(&rows[..3], &[1, 0, 17]);
        let mut preview = vec![0; pixels.len()];
        assert_eq!(
            unsafe {
                mori_scroll_preview_v1(
                    pixels.as_ptr(),
                    pixels.len(),
                    32,
                    0,
                    0,
                    32,
                    preview.as_mut_ptr(),
                    preview.len(),
                )
            },
            0
        );
        assert_eq!(&preview[128..132], &[32, 1, 17, 255]);
        assert_eq!(
            unsafe { mori_capture_swap_rb_v1(pixels.as_mut_ptr(), pixels.len(), 4, 20) },
            0
        );
        assert_eq!(&pixels[0..8], &[0, 0, 17, 92, 17, 0, 1, 92]);
        assert_eq!(&pixels[20..28], &[17, 0, 5, 92, 6, 0, 17, 92]);
        assert_eq!((src[0], *src.last().unwrap()), (37, 37));
    }

    #[test]
    fn malformed_segments_never_modify_the_target() {
        let mut output = [22u8; 16];
        let pixels = [3u8; 16];
        assert_eq!(
            unsafe {
                mori_scroll_preview_v1(pixels.as_ptr(), 16, 1, 1, 0, 4, output.as_mut_ptr(), 16)
            },
            -1
        );
        assert_eq!(
            unsafe { mori_capture_swap_rb_v1(output.as_mut_ptr(), 16, 8, 12) },
            -1
        );
        assert_eq!(output, [22u8; 16]);
    }
}
