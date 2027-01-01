//! Bounded recording geometry, pacing, UI overlay and pixel kernels.
//! Tables belong to one recording session. No per-frame heap allocation.
use super::{checked_len, gdi::Surface, limit, protect, Rect, Size};

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Plan {
    pub(crate) frame: Size,
    pub(crate) fps: i32,
    pub(crate) interval_us: i32,
}
#[repr(C)]
pub struct Tick {
    pub(crate) delta_us: i64,
    pub(crate) mp4_time: i64,
    pub(crate) mp4_duration: i64,
    pub(crate) gif_delay: i32,
    pub(crate) seconds: i32,
}
#[repr(C)]
pub struct Ripple {
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) start_ms: u64,
    pub(crate) right: bool,
}

#[no_mangle]
pub extern "C" fn mori_record_clip(selection: Rect, area: Rect) -> Rect {
    let x = |v| limit(v, area.left, area.right);
    let y = |v| limit(v, area.top, area.bottom);
    let out = Rect {
        left: x(selection.left),
        right: x(selection.right),
        top: y(selection.top),
        bottom: y(selection.bottom),
    };
    if out.right.saturating_sub(out.left) < 24 || out.bottom.saturating_sub(out.top) < 24 {
        Rect::default()
    } else {
        out
    }
}
#[no_mangle]
pub extern "C" fn mori_record_plan(source: Size, gif: bool) -> Plan {
    if source.w <= 0 || source.h <= 0 {
        return Plan::default();
    }
    let (mut w, mut h) = (i64::from(source.w), i64::from(source.h));
    let maximum = if gif { 960 } else { 1920 };
    if w > maximum {
        h = (h * maximum / w).max(16);
        w = maximum;
    }
    if !gif {
        if h > 1200 {
            w = (w * 1200 / h).max(16);
            h = 1200;
        }
        w &= !1;
        h &= !1;
    }
    let fps = if gif { 12 } else { 30 };
    Plan {
        frame: Size {
            w: w as i32,
            h: h as i32,
        },
        fps,
        interval_us: 1_000_000 / fps,
    }
}
#[no_mangle]
pub extern "C" fn mori_record_tick(elapsed: i64, delta: i64, period: i32) -> Tick {
    let dt = if elapsed == 0 {
        i64::from(period)
    } else {
        delta.clamp(10_000, 250_000)
    };
    Tick {
        delta_us: dt,
        mp4_time: elapsed.saturating_mul(10),
        mp4_duration: dt * 10,
        // Quantize the timeline instead of each frame. At 12 fps rounding
        // every frame to 8 cs shortens a minute by about 2.4 seconds.
        gif_delay: ((elapsed.rem_euclid(10_000) + 5000)
            .rem_euclid(10_000)
            .saturating_add(dt)
            / 10_000)
            .clamp(4, 30) as i32,
        seconds: (elapsed.saturating_add(dt) / 1_000_000) as i32,
    }
}
#[no_mangle]
pub extern "C" fn mori_record_bitrate(w: i32, h: i32) -> u32 {
    (i64::from(w) * i64::from(h))
        .saturating_mul(5)
        .clamp(2_800_000, 12_000_000) as u32
}
#[no_mangle]
pub unsafe extern "C" fn mori_record_border(
    pixels: *mut u8,
    n: usize,
    w: i32,
    h: i32,
    gif: bool,
    paused: bool,
    countdown: i32,
) -> bool {
    protect(|| {
        if pixels.is_null() || checked_len(w, h, 128_000_000) != Some(n) {
            return false;
        }
        let bgra = std::slice::from_raw_parts_mut(pixels, n);
        bgra.fill(0);
        let Some(surface) = Surface::new(bgra, w, h) else {
            return false;
        };
        surface
            .border(w as f32, h as f32, gif, paused, countdown)
            .is_some()
    })
}
fn draw_ripples(bgra: &mut [u8], w: i32, h: i32, ripples: &[Ripple], now: u64) {
    use std::sync::OnceLock;
    static RADII: OnceLock<[[f32; 27]; 27]> = OnceLock::new();
    let distances = RADII.get_or_init(|| {
        std::array::from_fn(|y| std::array::from_fn(|x| ((x * x + y * y) as f32).sqrt()))
    });
    for p in ripples {
        let Some(elapsed) = now.checked_sub(p.start_ms).filter(|n| *n <= 340) else {
            continue;
        };
        let t = elapsed as f32 / 340.;
        let eased = 1. - (1. - t) * (1. - t);
        let radius = 6. + eased * 18.;
        let opacity = (1. - t) * 0.72;
        let rgb = if p.right {
            [250., 165., 96.]
        } else {
            [104., 88., 248.]
        };
        let n = (radius + 2.).ceil() as i32;
        for dy in -n..=n {
            let dest_y = p.y.saturating_add(dy);
            if dest_y < 0 || dest_y >= h {
                continue;
            }
            let distances = &distances[dy.unsigned_abs() as usize];
            for dx in -n..=n {
                let ring = (distances[dx.unsigned_abs() as usize] - radius).abs();
                if ring >= 2.2 {
                    continue;
                }
                let x = p.x.saturating_add(dx);
                if x < 0 || x >= w {
                    continue;
                }
                let a = (1. - ring / 2.2) * opacity;
                if a <= 0.005 {
                    continue;
                }
                let offset = (dest_y as usize * w as usize + x as usize) * 4;
                for (d, s) in bgra[offset..offset + 3].iter_mut().zip(rgb) {
                    *d = (f32::from(*d) * (1. - a) + s * a).clamp(0., 255.) as u8;
                }
            }
        }
    }
}
#[no_mangle]
pub unsafe extern "C" fn mori_record_ripples(
    dst: *mut u8,
    n: usize,
    w: i32,
    h: i32,
    marks: *const Ripple,
    count: usize,
    now: u64,
) {
    if dst.is_null()
        || marks.is_null()
        || count > 4096
        || checked_len(w, h, isize::MAX as usize / 4) != Some(n)
    {
        return;
    }
    protect(|| {
        draw_ripples(
            std::slice::from_raw_parts_mut(dst, n),
            w,
            h,
            std::slice::from_raw_parts(marks, count),
            now,
        )
    })
}

#[derive(Clone, Copy)]
struct Sample {
    first: usize,
    second: usize,
    weight: u32,
}
fn axis(src: i32, dst: i32, stride: usize) -> Vec<Sample> {
    let ratio = src as f32 / dst as f32;
    (0..dst)
        .map(|p| {
            let pos = ((p as f32 + 0.5) * ratio - 0.5).clamp(0., (src - 1) as f32);
            let first = pos as i32;
            Sample {
                first: first as usize * stride,
                second: (first + 1).min(src - 1) as usize * stride,
                weight: ((pos - first as f32) * 256. + 0.5) as u32,
            }
        })
        .collect()
}
enum Method {
    Identity,
    Half,
    Linear {
        columns: Vec<Sample>,
        rows: Vec<Sample>,
        #[cfg(target_arch = "x86_64")]
        packed: Vec<Bilinear>,
    },
}
#[cfg(target_arch = "x86_64")]
struct Bilinear {
    byte: usize,
    weights: [i16; 8],
}
pub struct Scale {
    input: usize,
    output: usize,
    stride: usize,
    width: usize,
    method: Method,
}
impl Scale {
    fn new(from: Size, to: Size) -> Option<Self> {
        let input = checked_len(from.w, from.h, isize::MAX as usize / 4)?;
        let output = checked_len(to.w, to.h, isize::MAX as usize / 4)?;
        if from.w > 16_777_216 || from.h > 16_777_216 || to.w > 16_777_216 || to.h > 16_777_216 {
            return None;
        }
        let stride = from.w as usize * 4;
        let method = if from == to {
            Method::Identity
        } else if from.w == 2 * to.w && from.h == 2 * to.h {
            Method::Half
        } else {
            let columns = axis(from.w, to.w, 4);
            #[cfg(target_arch = "x86_64")]
            let packed = columns
                .iter()
                .take_while(|c| c.second == c.first + 4 && c.first + 8 <= stride)
                .map(|c| {
                    let r = c.weight as i16;
                    let l = 256 - r;
                    Bilinear {
                        byte: c.first,
                        weights: [l, l, l, l, r, r, r, r],
                    }
                })
                .collect();
            Method::Linear {
                columns,
                rows: axis(from.h, to.h, stride),
                #[cfg(target_arch = "x86_64")]
                packed,
            }
        };
        Some(Self {
            input,
            output,
            stride,
            width: to.w as usize,
            method,
        })
    }
    fn run(&self, source: &[u8], out: &mut [u8]) {
        match &self.method {
            Method::Identity => out.copy_from_slice(source),
            Method::Half => {
                for (rows, dest) in source
                    .chunks_exact(self.stride * 2)
                    .zip(out.chunks_exact_mut(self.width * 4))
                {
                    let (a, b) = rows.split_at(self.stride);
                    half(a, b, dest);
                }
            }
            Method::Linear {
                columns,
                rows,
                #[cfg(target_arch = "x86_64")]
                packed,
            } => {
                for (pair, dest) in rows.iter().zip(out.chunks_exact_mut(self.width * 4)) {
                    let a = &source[pair.first..pair.first + self.stride];
                    let b = &source[pair.second..pair.second + self.stride];
                    #[cfg(target_arch = "x86_64")]
                    let begin = bilinear_pairs(a, b, pair.weight, packed, dest);
                    #[cfg(not(target_arch = "x86_64"))]
                    let begin = 0;
                    for (span, pixel) in columns[begin..]
                        .iter()
                        .zip(dest[begin * 4..].chunks_exact_mut(4))
                    {
                        let left = 256 - span.weight;
                        for (i, channel) in pixel[..3].iter_mut().enumerate() {
                            let top = u32::from(a[span.first + i]) * left
                                + u32::from(a[span.second + i]) * span.weight;
                            let low = u32::from(b[span.first + i]) * left
                                + u32::from(b[span.second + i]) * span.weight;
                            *channel = ((top * (256 - pair.weight) + low * pair.weight + 32768)
                                >> 16) as u8;
                        }
                        pixel[3] = 255;
                    }
                }
            }
        }
    }
}

// Use four unsigned 16-bit horizontal sums per pixel. Recenter these
// around zero for SSE2's signed vertical multiply-add; the constant restores
// 32768*256 and supplies exactly the same rounding as the scalar formula.
#[cfg(target_arch = "x86_64")]
fn bilinear_pairs(a: &[u8], b: &[u8], weight: u32, cols: &[Bilinear], dest: &mut [u8]) -> usize {
    use std::arch::x86_64::*;
    unsafe {
        let v = _mm_set1_epi32(((weight << 16) | (256 - weight)) as i32);
        let midpoint = _mm_set1_epi16(i16::MIN);
        let rounding = _mm_set1_epi32(0x808000);
        let zero = _mm_setzero_si128();
        let opaque = _mm_set1_epi32(0xff000000u32 as i32);
        let one = |sample: &Bilinear| {
            // The packed table ends before the first clamped right-hand
            // neighbour. Both rows have the same verified byte stride.
            let h = _mm_loadu_si128(sample.weights.as_ptr().cast());
            let sum = |line: &[u8]| {
                let px = _mm_loadl_epi64(line.as_ptr().add(sample.byte).cast());
                let products = _mm_mullo_epi16(_mm_unpacklo_epi8(px, zero), h);
                _mm_add_epi16(products, _mm_srli_si128::<8>(products))
            };
            let pair = _mm_unpacklo_epi16(sum(a), sum(b));
            let centered = _mm_xor_si128(pair, midpoint);
            _mm_srli_epi32::<16>(_mm_add_epi32(_mm_madd_epi16(centered, v), rounding))
        };
        let mut written = 0;
        for (samples, target) in cols.chunks_exact(2).zip(dest.chunks_exact_mut(8)) {
            let rgba = _mm_packs_epi32(one(&samples[0]), one(&samples[1]));
            let bytes = _mm_or_si128(_mm_packus_epi16(rgba, zero), opaque);
            _mm_storel_epi64(target.as_mut_ptr().cast(), bytes);
            written += 2;
        }
        written
    }
}

fn half(a: &[u8], b: &[u8], out: &mut [u8]) {
    #[allow(unused_mut)]
    let mut x = 0usize;
    #[cfg(target_arch = "x86_64")]
    unsafe {
        // SSE2 is mandatory on x64. Each pair consumes 16 bytes from both
        // validated rows and produces exactly two packed, opaque pixels.
        use std::arch::x86_64::*;
        let zero = _mm_setzero_si128();
        let bias = _mm_set1_epi16(2);
        let alpha = _mm_set1_epi32(0xff000000u32 as i32);
        while x + 8 <= out.len() {
            let top = _mm_loadu_si128(a.as_ptr().add(x * 2).cast());
            let bottom = _mm_loadu_si128(b.as_ptr().add(x * 2).cast());
            let lo = _mm_add_epi16(
                _mm_unpacklo_epi8(top, zero),
                _mm_unpacklo_epi8(bottom, zero),
            );
            let hi = _mm_add_epi16(
                _mm_unpackhi_epi8(top, zero),
                _mm_unpackhi_epi8(bottom, zero),
            );
            let sums = _mm_unpacklo_epi64(
                _mm_add_epi16(lo, _mm_srli_si128::<8>(lo)),
                _mm_add_epi16(hi, _mm_srli_si128::<8>(hi)),
            );
            let avg = _mm_srli_epi16::<2>(_mm_add_epi16(sums, bias));
            _mm_storel_epi64(
                out.as_mut_ptr().add(x).cast(),
                _mm_or_si128(_mm_packus_epi16(avg, zero), alpha),
            );
            x += 8;
        }
    }
    while x < out.len() {
        for c in 0..3 {
            let i = x * 2 + c;
            out[x + c] = ((u16::from(a[i])
                + u16::from(a[i + 4])
                + u16::from(b[i])
                + u16::from(b[i + 4])
                + 2)
                >> 2) as u8;
        }
        out[x + 3] = 255;
        x += 4;
    }
}
#[no_mangle]
pub extern "C" fn mori_screen_scaler(source: Size, dest: Size) -> *mut Scale {
    protect(|| {
        Scale::new(source, dest)
            .map(|s| Box::into_raw(Box::new(s)))
            .unwrap_or_default()
    })
}
#[no_mangle]
pub unsafe extern "C" fn mori_screen_scale_release(plan: *mut Scale) {
    if !plan.is_null() {
        drop(Box::from_raw(plan));
    }
}
#[no_mangle]
pub unsafe extern "C" fn mori_screen_scale(
    plan: *const Scale,
    src: *const u8,
    src_len: usize,
    dst: *mut u8,
    dst_len: usize,
) -> bool {
    let Some(plan) = plan.as_ref() else {
        return false;
    };
    if src.is_null() || dst.is_null() || src_len != plan.input || dst_len != plan.output {
        return false;
    }
    if matches!(plan.method, Method::Identity) {
        std::ptr::copy(src, dst, dst_len);
        return true;
    }
    let a = src as usize;
    let b = dst as usize;
    if a < b.saturating_add(dst_len) && b < a.saturating_add(src_len) {
        return false;
    }
    protect(|| {
        plan.run(
            std::slice::from_raw_parts(src, src_len),
            std::slice::from_raw_parts_mut(dst, dst_len),
        );
        true
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gif_uses_cumulative_time_even_with_variable_frame_pacing() {
        for jitter in [false, true] {
            let mut elapsed = 0i64;
            let mut centis = 0i64;
            for n in 0..720 {
                let extra = if jitter {
                    [-9000, 3700, 5300][n % 3]
                } else {
                    0
                };
                let tick = mori_record_tick(elapsed, 83_333 + extra, 83_333);
                elapsed += tick.delta_us;
                centis += tick.gif_delay as i64;
                assert!((centis * 10_000 - elapsed).abs() <= 5000);
            }
            if !jitter {
                assert_eq!(centis, 6000);
            }
        }
    }
    #[test]
    fn dimensions_and_timestamp_limits() {
        assert_eq!(
            mori_record_plan(Size { w: 3840, h: 2160 }, false).frame,
            Size { w: 1920, h: 1080 }
        );
        assert_eq!(
            mori_record_plan(Size { w: 1200, h: 900 }, true).frame,
            Size { w: 960, h: 720 }
        );
        assert_eq!(
            mori_record_plan(Size { w: 321, h: 181 }, false).frame,
            Size { w: 320, h: 180 }
        );
        assert_eq!(mori_record_tick(0, 320000, 33333).mp4_duration, 333330);
        assert_eq!(mori_record_tick(33000, 700000, 33333).gif_delay, 25);
        assert_eq!(mori_record_tick(10000, 1, 33333).gif_delay, 4);
    }
    #[test]
    fn odd_width_and_simd_half_are_bit_exact() {
        for width in 1..=37 {
            let size = Size {
                w: width * 2,
                h: 44,
            };
            let target = Size { w: width, h: 22 };
            let plan = Scale::new(size, target).unwrap();
            let src: Vec<u8> = (0..plan.input).map(|i| (i * 83 + 3) as u8).collect();
            let mut out = vec![0; plan.output];
            plan.run(&src, &mut out);
            for (i, p) in out.chunks_exact(4).enumerate() {
                let start = (i / width as usize * 2 * plan.stride) + (i % width as usize) * 8;
                for c in 0..3 {
                    let sum = [0, 4, plan.stride, plan.stride + 4]
                        .into_iter()
                        .map(|j| u16::from(src[start + j + c]))
                        .sum::<u16>();
                    assert_eq!(p[c], ((sum + 2) / 4) as u8);
                }
                assert_eq!(p[3], 255);
            }
        }
    }
}
