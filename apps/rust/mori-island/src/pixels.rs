//! The text engine owns shaped glyphs. For each word, build a reusable coverage
//! and contact mask once. Animation changes lighting and focus without another
//! shaping pass, new bitmap, or allocation in the draw loop.

use crate::performance::WordPose;

#[repr(C)]
#[derive(Default)]
pub(crate) struct Plane {
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) em: f32,
    pub(crate) pad: i32,
    pub(crate) ss: i32,
    pub(crate) slope: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Hue {
    pub(crate) red: i32,
    pub(crate) green: i32,
    pub(crate) blue: i32,
}
#[repr(C)]
pub(crate) struct InkStyle {
    pub(crate) hue: Hue,
    pub(crate) dark: bool,
    pub(crate) texture: f32,
    pub(crate) cool: f32,
    pub(crate) join: f32,
}

#[derive(Default, Clone, Copy)]
struct Span {
    left: u16,
    right: u16,
}
#[derive(Default)]
pub struct Image {
    x: i32,
    y: i32,
    width: usize,
    height: usize,
    coverage: Vec<u32>,
    spans: Vec<Span>,
}

pub(crate) struct Mask<'a> {
    pub(crate) pixels: &'a [u32],
    pub(crate) w: usize,
    pub(crate) h: usize,
}

struct Projection<'a> {
    plane: &'a Plane,
    rotation: f32,
    depth: f32,
    bias: f32,
}

impl Plane {
    pub(crate) fn width(&self) -> i32 {
        ((self.width.ceil() as i32 + 1) & !1) + 2 * self.pad
    }
    pub(crate) fn height(&self) -> i32 {
        ((self.height.ceil() as i32 + 1) & !1)
            + 2 * self.pad
            + 2 * (self.slope.abs() * self.width * 0.5).ceil() as i32
    }
    fn project(&self) -> Projection<'_> {
        let depth = 0.046 / self.width.max(self.em).max(1.);
        let rotate = 1. / (1. + self.slope * self.slope);
        let apply = |x: f32| x / (1. - depth * x);
        let bias = (apply(-self.width * 0.5) + apply(self.width * 0.5)) * 0.5;
        Projection {
            plane: self,
            rotation: rotate,
            depth,
            bias,
        }
    }
}

impl Projection<'_> {
    fn bounds(&self, left: f32, right: f32) -> [i32; 4] {
        let p = self.plane;
        let width = p.width;
        let left = left.clamp(0., width);
        let right = right.clamp(left, width);
        let project = |x: f32| x / (1. - self.depth * x) - self.bias;
        let a = project(left - width * 0.5);
        let b = project(right - width * 0.5);
        let half = p.height * 0.5 / (1. - self.depth * width * 0.5);
        let extra = p.slope.abs() * half;
        let cx = p.width() as f32 * 0.5;
        let cy = p.height() as f32 * 0.5;
        [
            (cx + a - extra).floor() as i32,
            (cy + (p.slope * a).min(p.slope * b) - half).floor() as i32,
            (cx + b + extra).ceil() as i32,
            (cy + (p.slope * a).max(p.slope * b) + half).ceil() as i32,
        ]
    }
    fn alpha(&self, mask: &Mask<'_>, x: f32, y: f32, left: f32, right: f32) -> u8 {
        let p = self.plane;
        let horizontal = (x + p.slope * y) * self.rotation;
        let f = 1. / (1. + self.depth * horizontal);
        let u = horizontal * f + p.width * 0.5;
        let v = (y - p.slope * horizontal) * f + p.height * 0.5;
        if u < left || u >= right || v < 0. || v >= p.height {
            return 0;
        }
        let sx = (u + 2.) * p.ss as f32 - 0.5;
        let sy = (v + 2.) * p.ss as f32 - 0.5;
        let ix = sx.round() as usize;
        let iy = sy.round() as usize;
        if ix < 1 || ix + 1 >= mask.w || iy < 1 || iy + 1 >= mask.h {
            return 0;
        }
        let fx = sx - ix as f32;
        let fy = sy - iy as f32;
        let sample = |row: usize| {
            let index = row * mask.w + ix;
            let a = |n: usize| (mask.pixels[n] >> 24) as f32;
            if p.ss == 1 {
                let dx = fx.abs();
                a(index) * (1. - dx) + a(if fx >= 0. { index + 1 } else { index - 1 }) * dx
            } else {
                (a(index - 1) * (0.5 - fx) + a(index) + a(index + 1) * (0.5 + fx)) * 0.5
            }
        };
        let a = if p.ss == 1 {
            let dy = fy.abs();
            sample(iy) * (1. - dy) + sample(if fy >= 0. { iy + 1 } else { iy - 1 }) * dy
        } else {
            (sample(iy - 1) * (0.5 - fy) + sample(iy) + sample(iy + 1) * (0.5 + fy)) * 0.5
        };
        (a * (1.27 - 0.27 * a / 255.) + 0.5) as u8
    }
}

fn blur(data: &mut [u8], temp: &mut [u8], w: usize, h: usize, radius: usize) {
    let weight = (1u32 << 20) / (radius as u32 * 2 + 1);
    let pass = |src: &[u8], dst: &mut [u8], n: usize, runs: usize, step: usize, stride: usize| {
        for row in 0..runs {
            let mut sum = 0u32;
            let base = row * stride;
            for i in 0..n.min(radius) {
                sum += u32::from(src[base + i * step]);
            }
            for i in 0..n {
                if i + radius < n {
                    sum += u32::from(src[base + (i + radius) * step]);
                }
                if i > radius {
                    sum -= u32::from(src[base + (i - radius - 1) * step]);
                }
                dst[base + i * step] = ((sum * weight) >> 20) as u8;
            }
        }
    };
    pass(data, temp, w, h, 1, w);
    pass(temp, data, h, w, w, 1);
}

impl Image {
    pub(crate) fn prepare(&mut self, src: Mask<'_>, p: &Plane, left: f32, right: f32) {
        self.width = 0;
        self.height = 0;
        if !p.width.is_finite()
            || !p.height.is_finite()
            || !p.em.is_finite()
            || !p.slope.is_finite()
            || p.width <= 0.
            || p.height <= 0.
            || p.em <= 0.
            || p.em > 512.
            || p.slope.abs() > 0.3
            || p.width > 4096.
            || p.height > 2048.
            || !(0..=1024).contains(&p.pad)
            || !(1..=2).contains(&p.ss)
            || !left.is_finite()
            || !right.is_finite()
        {
            return;
        }
        let width = p.width();
        let height = p.height();
        let rows = p.height.ceil() as i32;
        let cols = p.width.ceil() as i32;
        if width > 4096
            || height > 2048
            || width * height > 2_400_000
            || (rows + 2) * p.ss > src.h as i32
            || (cols + 2) * p.ss > src.w as i32
        {
            return;
        }
        let start = (left - 0.5).ceil().clamp(0., cols as f32) as i32;
        let end = (right - 0.5).ceil().clamp(start as f32, cols as f32) as i32;
        let projection = p.project();
        let bounds = if p.slope == 0. {
            [start, 0, end, rows]
        } else {
            projection.bounds(left, right)
        };
        let [l, t, r, b] = bounds;
        let (x, y, w, h) = if p.slope == 0. {
            (start, 0, end - start + 2 * p.pad, height)
        } else {
            let x = (l - p.pad).max(0);
            let y = (t - p.pad).max(0);
            (x, y, width.min(r + p.pad) - x, height.min(b + p.pad) - y)
        };
        if w < 2 || h < 2 || w > width || h > height {
            return;
        }
        self.x = x;
        self.y = y;
        self.width = w as usize;
        self.height = h as usize;
        let (w, h) = (self.width, self.height);
        let n = w * h;
        // All four original integer masks have 8-bit range. Reuse one scratch
        // allocation for these planes and the vertical convolution buffer.
        let mut storage = vec![0u8; 4 * n];
        let (mask, others) = storage.split_at_mut(n);
        let (contact, others) = others.split_at_mut(n);
        let (glow, scratch) = others.split_at_mut(n);
        if p.slope == 0. {
            let ss = p.ss as usize;
            for row in 0..rows as usize {
                let src_base = (row + 2) * ss * src.w + (start as usize + 2) * ss;
                let out_base = (row + p.pad as usize) * w + p.pad as usize;
                for col in 0..(end - start) as usize {
                    let i = src_base + col * ss;
                    let mut a = src.pixels[i] >> 24;
                    if ss == 2 {
                        a = (a
                            + (src.pixels[i + 1] >> 24)
                            + (src.pixels[i + src.w] >> 24)
                            + (src.pixels[i + src.w + 1] >> 24)
                            + 2)
                            / 4;
                    }
                    mask[out_base + col] = (a + (a * (255 - a) * 27 + 12750) / 25500) as u8;
                }
            }
        } else {
            let cx = width as f32 * 0.5 - projection.bias;
            let cy = height as f32 * 0.5 - p.slope * projection.bias;
            for row in y.max(t)..(y + h as i32).min(b) {
                let base = (row - y) as usize * w;
                for col in x.max(l)..(x + w as i32).min(r) {
                    mask[base + (col - x) as usize] = projection.alpha(
                        &src,
                        col as f32 + 0.5 - cx,
                        row as f32 + 0.5 - cy,
                        left,
                        right,
                    );
                }
            }
        }
        contact.copy_from_slice(mask);
        glow.copy_from_slice(mask);
        blur(
            contact,
            scratch,
            w,
            h,
            (p.em * 0.032).round().max(1.) as usize,
        );
        blur(glow, scratch, w, h, (p.em * 0.205).round().max(2.) as usize);
        blur(glow, scratch, w, h, (p.em * 0.256).round().max(2.) as usize);
        let drop = (0.036 * p.em).round().max(1.) as usize * w;
        self.coverage.resize(n, 0);
        for i in 0..n {
            let edge = u32::from(contact[i]);
            let cast = u32::from(contact[i.saturating_sub(drop)]);
            let body = u32::from(mask[i]);
            let shade = (edge / 2 + cast).min(162) * (255 - body) / 255;
            let bloom = (u32::from(glow[i]) * 5 / 2).min(172) * (255 - body - shade) / 255;
            self.coverage[i] = body | (shade << 8) | (edge << 16) | (bloom << 24);
        }
        self.spans.resize(h, Span::default());
        for row in 0..h - 1 {
            let at = row * w;
            let next = &self.coverage[at..at + 2 * w];
            let blank = |x: usize| next[x] | next[x + w] == 0;
            let mut l = 0;
            let mut r = w;
            while l < r && blank(l) {
                l += 1
            }
            while r > l && blank(r - 1) {
                r -= 1
            }
            self.spans[row] = if l == r {
                Span::default()
            } else {
                Span {
                    left: l.saturating_sub(1) as u16,
                    right: r.min(w - 1) as u16,
                }
            };
        }
    }
}

#[inline(always)]
fn mix(a: u32, b: u32, t: u32) -> u32 {
    const LANES: u32 = 0x00ff00ff;
    let rb = ((a & LANES) * (256 - t) + (b & LANES) * t) >> 8;
    let ag = ((a >> 8 & LANES) * (256 - t) + (b >> 8 & LANES) * t) >> 8;
    (rb & LANES) | ((ag & LANES) << 8)
}
#[inline(always)]
fn over(front: u32, back: u32) -> u32 {
    let alpha = front >> 24;
    if alpha == 0 {
        return back;
    }
    if back == 0 || alpha == 255 {
        return front;
    }
    front.wrapping_add(mix(0, back, 256 - alpha))
}
impl Hue {
    fn ink(self, value: i32) -> u32 {
        let a = value.clamp(0, 255) as u32;
        let channel = |n: i32| n.clamp(0, 255) as u32 * a / 255;
        a << 24 | channel(self.red) << 16 | channel(self.green) << 8 | channel(self.blue)
    }
}

struct Paint {
    letters: [u32; 256],
    shadows: [u32; 256],
    lights: [u32; 256],
    together: u32,
    shadow_gain: u32,
    intensity: u32,
    wrap: u32,
    blur: u32,
    inner_gain: u32,
}
impl Paint {
    fn new(p: &WordPose, style: &InkStyle) -> Self {
        let alpha = (p.opacity.clamp(0., 1.) * 256.) as u32;
        let light = (p.light.clamp(0., 1.) * 256.).round() as i32;
        let blur = (p.softness.clamp(0., 1.) * 256.).round() as u32;
        let together = (style.join.clamp(0., 1.) * 52.).round() as u32;
        let cool = style.cool.clamp(0., 1.);
        let dark = style.dark;
        let face = if dark {
            Hue {
                red: 32 - light / 13 - (6. * cool).round() as i32,
                green: 40 - light / 14 + (9. * cool).round() as i32,
                blue: 55 - light / 17 + (24. * cool).round() as i32,
            }
        } else {
            Hue {
                red: 248 + light / 37 - (31. * cool).round() as i32,
                green: 245 + light / 29 - (13. * cool).round() as i32,
                blue: (239 + light / 21 + (13. * cool).round() as i32).min(255),
            }
        };
        let shade = if dark {
            Hue {
                red: 255,
                green: 254,
                blue: 250,
            }
        } else {
            Hue {
                red: 10,
                green: 17,
                blue: 31,
            }
        };
        let hue = style.hue;
        let tint = if dark {
            Hue {
                red: hue.red / 3,
                green: hue.green / 3,
                blue: hue.blue / 3,
            }
        } else {
            hue
        };
        let halo = (p.halo.clamp(0., 1.) * 256.).round() as u32;
        let detail = (style.texture.clamp(0., 1.) * 112.).round() as u32;
        let shadow_gain = 256 - blur / 2 + detail / 2;
        let intensity = (if dark {
            8 + halo / 11
        } else {
            24 + halo * 3 / 4
        }) * (256 - detail)
            / 256;
        let wrap = if dark {
            0
        } else {
            (light as u32 + halo) * (256 - detail) / 512
        };
        let inner_gain = if dark { 0 } else { light as u32 };
        let mut letters = [0; 256];
        let mut shadows = [0; 256];
        let mut lights = [0; 256];
        for level in 0..256 {
            let value = ((level as u32 * alpha) >> 8) as i32;
            letters[level] = face.ink(value);
            shadows[level] = shade.ink(value);
            lights[level] = tint.ink(value);
        }
        Self {
            letters,
            shadows,
            lights,
            together,
            shadow_gain,
            intensity,
            wrap,
            blur,
            inner_gain,
        }
    }
    #[inline(always)]
    fn shade(&self, m: u32) -> u32 {
        let sharp = m & 255;
        let soft = m >> 16 & 255;
        let diffuse = ((m >> 24) * self.intensity) >> 8;
        if m & 0xffffff == 0 {
            return self.lights[diffuse.min(255) as usize];
        }
        let mut body = (sharp * (256 - self.blur) + soft * self.blur) >> 8;
        body += ((255 - body) * soft * self.together) >> 16;
        let shadow = (255 - body).min(((m >> 8 & 255) * self.shadow_gain) >> 8);
        let edge = shadow.min((soft * (255 - body)) / (3 * 255));
        let hot = (edge * self.wrap) >> 8;
        let inner = (soft * self.inner_gain) >> 11;
        let spill = (255 - body - shadow).min(diffuse + inner);
        self.letters[body as usize]
            + self.shadows[(shadow - hot) as usize]
            + self.lights[(spill + hot) as usize]
    }
}
impl Image {
    pub(crate) fn draw(
        &self,
        output: &mut [u32],
        width: i32,
        height: i32,
        x: i32,
        y: i32,
        p: &WordPose,
        em: f32,
        style: &InkStyle,
    ) {
        if !(p.opacity >= 1. / 256.)
            || self.width < 2
            || self.height < 2
            || !(-0.5..=0.5).contains(&p.depth)
        {
            return;
        }
        let (w, h) = (self.width as i32, self.height as i32);
        let inv = 1. / (1. + p.depth);
        let lift = em * p.lift;
        let step = (inv * 65536.).round() as i32;
        let origin = (65536 - step) * (w / 2);
        let Some(x) = x.checked_add(self.x) else {
            return;
        };
        let Some(y) = y.checked_add(self.y) else {
            return;
        };
        if x <= -w || y <= -h || x >= width || y >= height {
            return;
        }
        let paint = Paint::new(p, style);
        // Clip the output once per row. Masks reserve both neighboring samples
        // so interpolation can never fetch from the next scanline by accident.
        for row in 0.max(-y)..h.min(height - y) {
            let sy = (row as f32 + lift - h as f32 * 0.5) * inv + h as f32 * 0.5;
            if !(0.0..((h - 1) as f32)).contains(&sy) {
                continue;
            }
            let iy = sy as usize;
            let span = self.spans[iy];
            if span.right == 0 {
                continue;
            }
            let from = 0
                .max(-x)
                .max(((i32::from(span.left) << 16) - origin + step - 1) / step);
            let until = w
                .min(width - x)
                .min(((i32::from(span.right) << 16) - origin + step - 1) / step);
            if from >= until {
                continue;
            }
            let sub = ((sy - iy as f32) * 256.) as u32;
            let start = ((y + row) * width + x + from) as usize;
            let line = &mut output[start..start + (until - from) as usize];
            let base = iy * self.width;
            let pixels = &self.coverage[base..base + 2 * self.width];
            let mut sx = origin + from * step;
            for dst in line {
                let ix = (sx >> 16) as usize;
                let fx = ((sx >> 8) & 255) as u32;
                sx += step;
                let a = pixels[ix];
                let b = pixels[ix + 1];
                let c = pixels[ix + self.width];
                let d = pixels[ix + self.width + 1];
                if a | b | c | d == 0 {
                    continue;
                }
                let top = if fx != 0 { mix(a, b, fx) } else { a };
                let bottom = if fx != 0 { mix(c, d, fx) } else { c };
                let mask = if sub != 0 { mix(top, bottom, sub) } else { top };
                *dst = over(paint.shade(mask), *dst);
            }
        }
    }
}

const _: () = {
    assert!(std::mem::size_of::<Plane>() == 24);
    assert!(std::mem::size_of::<InkStyle>() == 28);
    assert!(std::mem::offset_of!(InkStyle, texture) == 16);
};
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_outside_write_on_projected_and_horizontal_words() {
        let src = vec![0xff000000u32; 88 * 56];
        let pose = WordPose {
            opacity: 1.,
            light: 0.65,
            lift: 0.02,
            softness: 0.25,
            depth: -0.012,
            halo: 0.13,
        };
        let ink = InkStyle {
            hue: Hue {
                red: 189,
                green: 213,
                blue: 229,
            },
            dark: true,
            texture: 0.3,
            cool: 0.8,
            join: 0.6,
        };
        for slope in [0., -0.083] {
            let plane = Plane {
                width: 40.,
                height: 24.,
                em: 22.,
                pad: 16,
                ss: 2,
                slope,
            };
            let mut art = Image::default();
            art.prepare(
                Mask {
                    pixels: &src,
                    w: 88,
                    h: 56,
                },
                &plane,
                0.,
                40.,
            );
            assert!(art.width > 0);
            let mut dst = [0u32; 1920];
            art.draw(&mut dst, 48, 40, -10, -4, &pose, 22., &ink);
            assert!(dst.iter().any(|p| p >> 24 > 180));
            let previous = dst;
            art.draw(&mut dst, 48, 40, 48, 0, &pose, 22., &ink);
            assert_eq!(dst, previous);
        }
    }
}
