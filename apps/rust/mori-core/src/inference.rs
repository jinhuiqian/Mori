//! CPU post-processing for local model workers. All buffers are borrowed
//! synchronously. This module cannot open a desktop, clipboard or audio device.
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::slice;

const INVALID: i32 = -1;
const VOCAB: usize = 65_000; // exclude the trailing PAD logit
const BEST: usize = 6;
const MAX_PLANE: usize = 64_000_000;

#[no_mangle]
pub extern "C" fn mori_inference_abi() -> i32 {
    1
}

fn dispatch(call: impl FnOnce() -> i32) -> i32 {
    catch_unwind(AssertUnwindSafe(call)).unwrap_or(INVALID)
}

// Each table entry has the same f32 operation order as PP-OCR's managed
// preprocessor. The final table is shared by all recognition channels.
const fn scales() -> [[f32; 256]; 4] {
    let mut table = [[0.0; 256]; 4];
    let mut n = 0;
    while n < 256 {
        let p = n as f32 / 255.0;
        table[0][n] = (p - 0.485) / 0.229;
        table[1][n] = (p - 0.456) / 0.224;
        table[2][n] = (p - 0.406) / 0.225;
        table[3][n] = n as f32 / 127.5 - 1.0;
        n += 1;
    }
    table
}

static SCALE: [[f32; 256]; 4] = scales();

fn pixels(bgr: &[u8], stride: usize, width: usize, pitch: usize, tensor: &mut [f32], detect: bool) {
    let plane = tensor.len() / 3;
    let (blue, rest) = tensor.split_at_mut(plane);
    let (green, red) = rest.split_at_mut(plane);
    let [b, g, r] = if detect {
        [&SCALE[0], &SCALE[1], &SCALE[2]]
    } else {
        [&SCALE[3]; 3]
    };
    for (y, row) in bgr.chunks(stride).enumerate() {
        let start = y * pitch;
        // A narrower image in a recognition batch leaves the padding untouched.
        let b_out = &mut blue[start..start + width];
        let g_out = &mut green[start..start + width];
        let r_out = &mut red[start..start + width];
        for (x, p) in row[..3 * width].chunks_exact(3).enumerate() {
            b_out[x] = b[p[0] as usize];
            g_out[x] = g[p[1] as usize];
            r_out[x] = r[p[2] as usize];
        }
    }
}

/// # Safety
/// Source contains height BGR rows of width pixels at the given byte stride.
/// The caller owns count writable, aligned f32s disjoint from the source.
#[no_mangle]
pub unsafe extern "C" fn mori_ocr_pixels(
    source: *const u8,
    stride: i32,
    width: i32,
    height: i32,
    pitch: i32,
    detector: i32,
    target: *mut f32,
    count: i32,
) -> i32 {
    if source.is_null()
        || target.is_null()
        || !target.is_aligned()
        || !(1..=32768).contains(&pitch)
        || !(1..=pitch).contains(&width)
        || !(1..=32768).contains(&height)
        || !(3 * width..=3 * 32768 + 256).contains(&stride)
        || !(0..=1).contains(&detector)
    {
        return INVALID;
    }
    let plane = pitch as usize * height as usize;
    if plane > MAX_PLANE || count as usize != 3 * plane {
        return INVALID;
    }
    let bytes = stride as usize * (height as usize - 1) + width as usize * 3;
    if bytes > isize::MAX as usize {
        return INVALID;
    }
    dispatch(|| {
        let src = unsafe { slice::from_raw_parts(source, bytes) };
        let dst = unsafe { slice::from_raw_parts_mut(target, count as usize) };
        pixels(
            src,
            stride as usize,
            width as usize,
            pitch as usize,
            dst,
            detector != 0,
        );
        0
    })
}

/// # Safety
/// Input and mask contain count aligned f32 values and count writable bytes
/// respectively. They stay live and disjoint until the synchronous call returns.
#[no_mangle]
pub unsafe extern "C" fn mori_ocr_mask(input: *const f32, mask: *mut u8, count: i32) -> i32 {
    if input.is_null()
        || !input.is_aligned()
        || mask.is_null()
        || count <= 0
        || count as usize > MAX_PLANE
    {
        return INVALID;
    }
    dispatch(|| {
        let src = unsafe { slice::from_raw_parts(input, count as usize) };
        let out = unsafe { slice::from_raw_parts_mut(mask, count as usize) };
        for (&probability, pixel) in src.iter().zip(out) {
            *pixel = if probability > 0.2 { 255 } else { 0 };
        }
        0
    })
}

fn argmax(row: &[f32]) -> usize {
    let mut best = 0;
    let mut offset = 1;
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::*;
        // Compare blocks to the current winner. Only a block containing a
        // strict improvement needs a scalar pass, retaining the first tie.
        // SSE2 is guaranteed on x86-64; loads are bounded by the row.
        unsafe {
            let mut threshold = _mm_set1_ps(row[0]);
            while offset + 8 <= row.len() {
                let p = row.as_ptr().add(offset);
                let a = _mm_cmpgt_ps(_mm_loadu_ps(p), threshold);
                let b = _mm_cmpgt_ps(_mm_loadu_ps(p.add(4)), threshold);
                if _mm_movemask_ps(_mm_or_ps(a, b)) != 0 {
                    for i in offset..offset + 8 {
                        if row[i] > row[best] {
                            best = i;
                        }
                    }
                    threshold = _mm_set1_ps(row[best]);
                }
                offset += 8;
            }
        }
    }
    for i in offset..row.len() {
        if row[i] > row[best] {
            best = i;
        }
    }
    best
}

fn ctc(values: &[f32], classes: usize, symbols: &mut [i32]) -> (usize, f32) {
    let mut last = 0;
    let mut selected = 0;
    let mut sum = 0.0;
    for step in values.chunks_exact(classes) {
        let token = argmax(step);
        if token != 0 && token != last {
            symbols[selected] = token as i32;
            selected += 1;
            sum += step[token];
        }
        last = token;
    }
    (
        selected,
        if selected == 0 {
            0.0
        } else {
            sum / selected as f32
        },
    )
}

/// # Safety
/// Input is an aligned immutable tensor of count floats. The caller provides
/// separate aligned writable buffers of capacity i32 values and one f32.
#[no_mangle]
pub unsafe extern "C" fn mori_ocr_ctc(
    input: *const f32,
    count: i32,
    classes: i32,
    symbols: *mut i32,
    capacity: i32,
    score: *mut f32,
) -> i32 {
    if input.is_null()
        || !input.is_aligned()
        || symbols.is_null()
        || !symbols.is_aligned()
        || score.is_null()
        || !score.is_aligned()
        || !(1..=100_000).contains(&classes)
        || !(1..=32768).contains(&capacity)
        || count <= 0
        || count as usize > isize::MAX as usize / size_of::<f32>()
        || capacity.checked_mul(classes) != Some(count)
    {
        return INVALID;
    }
    dispatch(|| {
        let src = unsafe { slice::from_raw_parts(input, count as usize) };
        let out = unsafe { slice::from_raw_parts_mut(symbols, capacity as usize) };
        let (selected, average) = ctc(src, classes as usize, out);
        unsafe {
            *score = average;
        }
        selected as i32
    })
}

#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct Candidate {
    pub parent: i32,
    pub token: i32,
    pub score: f32,
}

fn insert(top: &mut [Candidate; BEST], parent: i32, token: i32, score: f32, blocked: i32) {
    if score <= top[BEST - 1].score || token == 1 || token == blocked {
        return;
    }
    let mut i = BEST - 1;
    while i > 0 && top[i - 1].score < score {
        top[i] = top[i - 1];
        i -= 1;
    }
    top[i] = Candidate {
        parent,
        token,
        score,
    };
}

fn largest(logits: &[f32]) -> f32 {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::*;
        // Keep the four partial reductions independent. Any NaN propagates
        // through MathF.Max, unlike MAXPS, so track it separately.
        let mut blocks = logits.chunks_exact(16);
        unsafe {
            let mut acc = [_mm_set1_ps(f32::NEG_INFINITY); 4];
            let mut nan = _mm_setzero_ps();
            for block in &mut blocks {
                for (lane, part) in acc.iter_mut().enumerate() {
                    let value = _mm_loadu_ps(block.as_ptr().add(lane * 4));
                    nan = _mm_or_ps(nan, _mm_cmpunord_ps(value, value));
                    *part = _mm_max_ps(*part, value);
                }
            }
            if _mm_movemask_ps(nan) != 0 {
                return logits
                    .iter()
                    .copied()
                    .find(|x| x.is_nan())
                    .unwrap_or(f32::NAN);
            }
            let v = _mm_max_ps(_mm_max_ps(acc[0], acc[1]), _mm_max_ps(acc[2], acc[3]));
            let mut partial = [0.0; 4];
            _mm_storeu_ps(partial.as_mut_ptr(), v);
            return scalar_max(&partial, blocks.remainder());
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    scalar_max(&[], logits)
}

fn scalar_max(first: &[f32], tail: &[f32]) -> f32 {
    let mut max = f32::NEG_INFINITY;
    for &x in first.iter().chain(tail) {
        if x.is_nan() {
            return x;
        }
        max = max.max(x);
    }
    max
}

fn normalization(logits: &[f32], max: f32) -> f32 {
    let mut sum = 0.0;
    for &value in logits {
        let delta = value - max;
        // This order is observable in the final top six and cannot be
        // replaced by a horizontal SIMD sum or an exp approximation.
        if delta > -18.0 {
            sum += delta.exp();
        }
    }
    sum.ln()
}

fn rank(logits: &[f32], parent: i32, score: f32, blocked: i32, top: &mut [Candidate; BEST]) {
    let max = largest(logits);
    let shift = score - max - normalization(logits, max);
    let mut pos = 0;
    #[cfg(target_arch = "x86_64")]
    if shift.is_finite() {
        use std::arch::x86_64::*;
        // Test four rounded scores at once. A candidate that passes must
        // still beat any earlier token that raised this block's cutoff.
        unsafe {
            let offset = _mm_set1_ps(shift);
            while pos + 4 <= logits.len() {
                let values = _mm_add_ps(_mm_loadu_ps(logits.as_ptr().add(pos)), offset);
                let threshold = _mm_set1_ps(top[BEST - 1].score);
                let mut hits = _mm_movemask_ps(_mm_cmpnle_ps(values, threshold)) as u32;
                while hits != 0 {
                    let index = pos + hits.trailing_zeros() as usize;
                    insert(top, parent, index as i32, logits[index] + shift, blocked);
                    hits &= hits - 1;
                }
                pos += 4;
            }
        }
    }
    for (i, &value) in logits.iter().enumerate().skip(pos) {
        insert(top, parent, i as i32, value + shift, blocked);
    }
}

/// # Safety
/// Input borrows one complete Marian vocabulary row. Top points to exactly
/// six writable repr(C) Candidates and is disjoint from the input.
#[no_mangle]
pub unsafe extern "C" fn mori_marian_rank(
    input: *const f32,
    count: i32,
    parent: i32,
    score: f32,
    blocked: i32,
    top: *mut [Candidate; BEST],
    capacity: i32,
) -> i32 {
    if input.is_null()
        || !input.is_aligned()
        || top.is_null()
        || !top.is_aligned()
        || count as usize != VOCAB + 1
        || capacity as usize != BEST
        || !(0..3).contains(&parent)
        || blocked == 0
        || !(-1..VOCAB as i32).contains(&blocked)
    {
        return INVALID;
    }
    dispatch(|| {
        let logits = unsafe { slice::from_raw_parts(input, VOCAB) };
        rank(logits, parent, score, blocked, unsafe { &mut *top });
        0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_keep_bgr_order_stride_and_batch_padding() {
        let src = [0, 255, 31, 128, 2, 99, 77, 66, 1, 6, 19, 32, 123, 208];
        let mut out = [-42.0; 18];
        for detector in [0, 1] {
            assert_eq!(
                unsafe {
                    mori_ocr_pixels(src.as_ptr(), 8, 2, 2, 3, detector, out.as_mut_ptr(), 18)
                },
                0
            );
            for c in 0..3 {
                for y in 0..2 {
                    for x in 0..2 {
                        let p = src[8 * y + 3 * x + c] as f32;
                        let expected = if detector == 1 {
                            (p / 255.0 - [0.485, 0.456, 0.406][c]) / [0.229, 0.224, 0.225][c]
                        } else {
                            p / 127.5 - 1.0
                        };
                        assert_eq!(out[c * 6 + y * 3 + x].to_bits(), expected.to_bits());
                    }
                    assert_eq!(out[c * 6 + y * 3 + 2], -42.0);
                }
            }
        }
        let logits = [
            0.2,
            f32::from_bits(0.2f32.to_bits() + 1),
            f32::NAN,
            f32::NEG_INFINITY,
        ];
        let mut mask = [33; 4];
        assert_eq!(
            unsafe { mori_ocr_mask(logits.as_ptr(), mask.as_mut_ptr(), 4) },
            0
        );
        assert_eq!(mask, [0, 255, 0, 0]);
    }

    #[test]
    fn ctc_stable_tie_and_blank_allow_repeating_a_character() {
        let mut rows = [0.0; 5 * 18];
        rows[7] = 0.75;
        rows[17] = 0.75; // tie across blocks, earlier wins
        rows[18 + 7] = 0.95;
        rows[2 * 18 + 1] = f32::NAN; // blank
        rows[3 * 18 + 7] = 0.5;
        rows[4 * 18 + 17] = 0.875; // scalar tail
        let mut tokens = [0; 5];
        let (n, score) = ctc(&rows, 18, &mut tokens);
        assert_eq!(&tokens[..n], &[7, 7, 17]);
        assert_eq!(score, (0.75 + 0.5 + 0.875) / 3.0);
    }

    #[test]
    fn rank_excludes_pad_unk_and_blocked_without_changing_ties() {
        let mut logits = vec![-64.0; VOCAB + 1];
        logits[..10].fill(0.0);
        logits[1] = 1.0;
        logits[VOCAB] = 999.0;
        let mut top = [Candidate {
            parent: 0,
            token: 0,
            score: f32::NEG_INFINITY,
        }; BEST];
        for parent in 0..3 {
            assert_eq!(
                unsafe {
                    mori_marian_rank(
                        logits.as_ptr(),
                        logits.len() as i32,
                        parent,
                        0.0,
                        3,
                        &mut top,
                        6,
                    )
                },
                0
            );
        }
        assert_eq!(top.map(|c| c.token), [0, 2, 4, 5, 6, 7]);
        assert!(top.iter().all(|c| c.parent == 0 && c.score == top[0].score));
    }

    #[test]
    fn reject_inconsistent_extents_before_borrowing_a_buffer() {
        let mut token = -19;
        let mut score = -3.0;
        let samples = [1.0, 2.0];
        assert_eq!(
            unsafe { mori_ocr_ctc(samples.as_ptr(), 2, 3, &mut token, 1, &mut score) },
            INVALID
        );
        assert_eq!((token, score), (-19, -3.0));
        assert_eq!(
            unsafe { mori_ocr_pixels([0u8; 3].as_ptr(), 2, 1, 1, 1, 0, &mut score, 1) },
            INVALID
        );
    }
}
