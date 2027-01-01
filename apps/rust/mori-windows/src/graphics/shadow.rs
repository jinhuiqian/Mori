//! Shared, bounded Gaussian masks. Repeated full-surface inset rectangles
//! over-darken the rim and turn soft shadows into visible rings.
use super::*;
use std::cell::RefCell;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    w: usize,
    h: usize,
    radius: u32,
    sigma: u32,
    color: u32,
}
impl Key {
    fn grid(self) -> (usize, usize, usize) {
        let pad = (self.sigma as f32 * (3. / 16.)).ceil() as usize;
        (self.w + 2 * pad, self.h + 2 * pad, pad)
    }

    fn mask(self) -> Vec<u8> {
        let (w, h, pad) = self.grid();
        let s = self.sigma as f32 / 16.;
        let r = (self.radius as f32 / 16.).min(self.w.min(self.h) as f32 / 2.);
        let mut kernel: Vec<f32> = (0..=2 * pad)
            .map(|i| {
                let d = (i as f32 - pad as f32) / s;
                (-0.5 * d * d).exp()
            })
            .collect();
        let sum: f32 = kernel.iter().sum();
        for v in &mut kernel {
            *v /= sum;
        }
        let mut cdf = Vec::with_capacity(kernel.len() + 1);
        cdf.push(0.);
        for sample in &kernel {
            cdf.push(cdf.last().copied().unwrap() + sample);
        }
        let coverage = |u: f32| {
            let u = u.clamp(0., kernel.len() as f32);
            let i = u as usize;
            cdf[i] + kernel.get(i).copied().unwrap_or(0.) * u.fract()
        };
        // Convolve only a quadrant. The analytic horizontal integral also
        // covers fractional corner radii and very narrow capsules.
        let cols = w.div_ceil(2);
        let mut rows = vec![0f32; cols * self.h];
        for y in 0..self.h {
            let dy = (r - (y.min(self.h - 1 - y) as f32 + 0.5)).max(0.);
            let indent = r - (r * r - dy * dy).max(0.).sqrt();
            for x in 0..cols {
                let right = x as f32 + 1.;
                rows[y * cols + x] =
                    coverage(right - indent) - coverage(right - self.w as f32 + indent);
            }
        }
        let mut pixels = vec![0; w * h * 4];
        let mut accum = vec![0f32; cols];
        for y in 0..h.div_ceil(2) {
            accum.fill(0.);
            for j in y.saturating_sub(2 * pad)..=(self.h - 1).min(y) {
                let k = kernel[y - j];
                for (v, sample) in accum.iter_mut().zip(&rows[j * cols..(j + 1) * cols]) {
                    *v += sample * k;
                }
            }
            for (x, &a) in accum.iter().enumerate() {
                let opacity = (a * 255.).round() as u8;
                let channel =
                    |n: u32| ((((self.color >> n) & 255) * opacity as u32 + 127) / 255) as u8;
                let color = [channel(0), channel(8), channel(16), opacity];
                for (i, j) in [
                    (x, y),
                    (w - 1 - x, y),
                    (x, h - 1 - y),
                    (w - 1 - x, h - 1 - y),
                ] {
                    let pos = (j * w + i) * 4;
                    pixels[pos..pos + 4].copy_from_slice(&color);
                }
            }
        }
        pixels
    }
}

#[derive(Default)]
pub(super) struct Shadows(RefCell<HashMap<Key, ID2D1Bitmap>>);

impl Canvas {
    pub fn shadow(&self, b: R, radius: f32, ink: u32, alpha: f32, blur: i32, offset: f32) {
        if b.w <= 0. || b.h <= 0. || alpha <= 0. {
            return;
        }
        if blur <= 0 {
            self.round_a(b.offset(0., offset), radius, ink, alpha);
            return;
        }
        let d = self.scale;
        let sigma = (blur as f32 * 0.57735 + 0.5) * d;
        let arc = (radius * d).max(0.);
        let margin = (3. * sigma).ceil();
        let cap = (arc.ceil() + margin).clamp(1., 120.) as usize;
        let size = |v: f32| ((v * d).round() as usize).clamp(1, cap * 2 + 1);
        let key = Key {
            w: size(b.w),
            h: size(b.h),
            radius: (arc * 16.).round() as u32,
            sigma: (sigma.min(42.) * 16.).round().max(1.) as u32,
            color: ink,
        };
        let (w, h, pad) = key.grid();
        let mut cache = self.shadows.0.borrow_mut();
        if !cache.contains_key(&key) {
            let Some(img) = self.bitmap(w as u32, h as u32, &key.mask()) else {
                return;
            };
            if cache.len() >= 16 {
                cache.clear();
            }
            cache.insert(key, img);
        }
        let img = &cache[&key];
        let axis = |start: f32, len: f32, src: usize| {
            let n = src as f32;
            let a = (start * d).round() - pad as f32;
            let end = a + (len * d).round().max(1.) + 2. * pad as f32;
            let fixed = (pad + cap) as f32;
            if end - a <= n || 2. * fixed >= n {
                ([0., n, n, n], [a / d, end / d, end / d, end / d])
            } else {
                (
                    [0., fixed, n - fixed, n],
                    [a / d, (a + fixed) / d, (end - fixed) / d, end / d],
                )
            }
        };
        let (xs, xd) = axis(b.x, b.w, w);
        let (ys, yd) = axis(b.y + offset, b.h, h);
        for j in 0..3 {
            if ys[j] >= ys[j + 1] {
                break;
            }
            for i in 0..3 {
                if xs[i] >= xs[i + 1] {
                    break;
                }
                let src = r(xs[i], ys[j], xs[i + 1] - xs[i], ys[j + 1] - ys[j]);
                let dst = r(xd[i], yd[j], xd[i + 1] - xd[i], yd[j + 1] - yd[j]);
                unsafe {
                    self.target.DrawBitmap(
                        img,
                        Some(&dst.d2d()),
                        alpha.clamp(0., 1.),
                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                        Some(&src.d2d()),
                    )
                };
            }
        }
    }
}

#[test]
fn blur_has_continuous_premultiplied_edges() {
    for (w, h) in [(77, 77), (24, 26), (129, 34)] {
        let k = Key {
            w,
            h,
            radius: 256,
            sigma: 118,
            color: 0x1d2a42,
        };
        let (x, y, margin) = k.grid();
        let pixels = k.mask();
        let a = |i: usize, j: usize| pixels[(j * x + i) * 4 + 3];
        for i in 0..x / 2 {
            assert_eq!(a(i, y / 2), a(x - 1 - i, y / 2));
            assert!(a(i, y / 2) <= a(i + 1, y / 2));
        }
        assert!(a(0, 0) <= 1);
        assert!(a(x / 2, y / 2) > a(margin, y / 2));
        assert!(pixels
            .chunks_exact(4)
            .all(|p| p[..3].iter().all(|&v| v <= p[3])));
    }
}
