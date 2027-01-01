//! Minify premultiplied BGRA artwork at cache insertion. Sampling just four
//! neighbours of a 96 px tile loses narrow outlines at 14–20 logical pixels.
use super::{r, R};

/// The remaining rows in the legacy PNGs contain monochrome glyphs.
/// Those paths now live in symbols.bin. Never decode or retain their tiles.
#[cfg(test)]
pub(super) fn color_rows(src: &[u8], height: u32) -> Option<Vec<u8>> {
    let decoder = png::Decoder::new(std::io::Cursor::new(src));
    let mut reader = decoder.read_info().ok()?;
    let info = reader.info();
    if info.interlaced
        || info.width != 960
        || info.height != height
        || info.color_type != png::ColorType::Rgba
        || info.bit_depth != png::BitDepth::Eight
    {
        return None;
    }
    let mut pixels = Vec::with_capacity(960 * 288 * 4);
    for _ in 0..288 {
        pixels.extend_from_slice(reader.next_row().ok()??.data());
    }
    Some(pixels)
}

/// Same 85% saturation matrix as the previous desktop capsule.
/// The matrix is linear, so transparent edge pixels stay premultiplied.
pub(super) fn quiet(pixels: &mut [u8]) {
    for pixel in pixels.chunks_exact_mut(4) {
        let luma = 3189 * pixel[2] as u32 + 10728 * pixel[1] as u32 + 1083 * pixel[0] as u32;
        for v in &mut pixel[..3] {
            *v = ((85000 * u32::from(*v) + luma + 50000) / 100000) as u8;
        }
    }
}

pub(super) fn bounds(cx: f32, cy: f32, size: f32, scale: f32) -> (R, u32) {
    let pixels = (size * scale).round().clamp(1., 4096.);
    let start = |v: f32| (v * scale - pixels * 0.5).round() / scale;
    let edge = pixels / scale;
    (r(start(cx), start(cy), edge, edge), pixels as u32)
}

/// Maintain fractional centers at e.g. 125% DPI. The physical extent
/// and fractional translation, never the screen position, key the cache.
/// This keeps small curves stable without shifting the whole glyph.
#[derive(Clone, Copy, Eq, PartialEq, Hash)]
pub(super) struct Footprint {
    span: u16,
    x: i16,
    y: i16,
}
impl Footprint {
    pub(super) fn place(cx: f32, cy: f32, edge: f32, dpi: f32) -> (R, u32, Self) {
        let span = (edge * dpi * 256.).round().clamp(256., 24576.) as u16;
        let side = (u32::from(span).div_ceil(256) + 2).min(98);
        let start = |v: f32| {
            let origin = (v * dpi - side as f32 / 2.).round();
            let delta = (v * dpi - origin - side as f32 / 2.) * 256.;
            (origin / dpi, delta.round() as i16)
        };
        let (left, x) = start(cx);
        let (top, y) = start(cy);
        (
            r(left, top, side as f32 / dpi, side as f32 / dpi),
            side,
            Self { span, x, y },
        )
    }

    pub(super) fn geometry(self) -> (f32, f32, f32) {
        (
            self.span as f32 / 256.,
            self.x as f32 / 256.,
            self.y as f32 / 256.,
        )
    }

    pub(super) fn filter(self, input: &[u8], side: u32) -> Vec<u8> {
        let (span, dx, dy) = self.geometry();
        minify(input, 96, [0., 0., 96., 96.], side, (span, dx, dy), 0.755)
    }
}

// Separable Lanczos-2. Each output pixel samples the entire source
// footprint, including partial coverage at the outer edge. Keep the
// coefficients contiguous so a cache miss doesn't allocate per pixel.
struct Axis {
    taps: Vec<(usize, std::ops::Range<usize>)>,
    weights: Vec<f32>,
}
impl Axis {
    fn new(n: usize, span: f32, phase: f32, origin: f32, size: f32, len: usize, band: f32) -> Self {
        let step = size / span;
        let radius = (step * band).max(1.);
        let mut taps = Vec::with_capacity(n);
        let mut weights = Vec::with_capacity(n * (4. * radius).ceil() as usize);
        for i in 0..n {
            let center =
                origin + size * 0.5 - 0.5 + (i as f32 + 0.5 - n as f32 * 0.5 - phase) * step;
            let first = (center - 2. * radius).ceil() as i32;
            let end = (center + 2. * radius).ceil() as i32;
            let begin = weights.len();
            let mut sum = 0.;
            for j in first..end {
                let t = (j as f32 - center) * std::f32::consts::PI / radius;
                let w = if t.abs() < 0.0001 {
                    1.
                } else {
                    t.sin() * (0.5 * t).sin() * 2. / (t * t)
                };
                // The packed sheet keeps only this tile. Outside it is
                // transparent, never extend a rim or read its neighbour.
                sum += w;
                if (0..len as i32).contains(&j) {
                    weights.push(w);
                }
            }
            if sum.abs() > 0.0001 {
                for w in &mut weights[begin..] {
                    *w /= sum;
                }
            }
            taps.push((first.clamp(0, len as i32) as usize, begin..weights.len()));
        }
        Self { taps, weights }
    }
    fn iter(&self) -> impl Iterator<Item = (usize, &[f32])> {
        self.taps
            .iter()
            .map(|(i, range)| (*i, &self.weights[range.clone()]))
    }
}

pub(super) fn minify(
    input: &[u8],
    stride: usize,
    [x, y, w, h]: [f32; 4],
    side: u32,
    (span, dx, dy): (f32, f32, f32),
    band: f32,
) -> Vec<u8> {
    let n = side as usize;
    let height = input.len() / (4 * stride);
    let horiz = Axis::new(n, span, dx, x, w, stride, band);
    let separate = (dx != dy || x != y || w != h || stride != height)
        .then(|| Axis::new(n, span, dy, y, h, height, band));
    let vert = separate.as_ref().unwrap_or(&horiz);
    let mut temp = vec![[0f32; 4]; height * n];
    for (src, dst) in input.chunks_exact(stride * 4).zip(temp.chunks_exact_mut(n)) {
        for (pixel, (first, coef)) in dst.iter_mut().zip(horiz.iter()) {
            for (v, w) in src[first * 4..].chunks_exact(4).zip(coef) {
                for c in 0..4 {
                    pixel[c] += v[c] as f32 * w;
                }
            }
        }
    }
    let mut pixels = Vec::with_capacity(n * n * 4);
    let mut line = vec![[0f32; 4]; n];
    for (first, coef) in vert.iter() {
        line.fill([0.; 4]);
        for (src, w) in temp[first * n..].chunks_exact(n).zip(coef) {
            for (color, pixel) in line.iter_mut().zip(src) {
                for c in 0..4 {
                    color[c] += pixel[c] * w;
                }
            }
        }
        for value in &line {
            let alpha = value[3].round() as u8;
            pixels.extend(value.map(|v| (v.round() as u8).min(alpha)));
        }
    }
    pixels
}

// Area coverage in integer units of 1 / dst of a source pixel. At these
// sizes the largest channel sum is 255 * 1024 * 1024, well within u32.
pub(super) fn reduce(input: &[u8], w: u32, h: u32, dst: u32) -> Vec<u8> {
    debug_assert!(dst > 0 && dst < w.min(h) && w.max(h) <= 1024);
    reduce_rect(input, w, h, dst, dst)
}

/// Integrate the whole source footprint in premultiplied space. A
/// non-square thumbnail must keep its aspect ratio during downsampling.
pub(super) fn reduce_rect(input: &[u8], w: u32, h: u32, dw: u32, dh: u32) -> Vec<u8> {
    debug_assert!(dw > 0 && dh > 0 && dw <= w && dh <= h && w.max(h) <= 1024);
    let mut pixels = Vec::with_capacity((dw * dh * 4) as usize);
    let area = w * h;
    for y in 0..dh {
        let (top, bottom) = (y * h, (y + 1) * h);
        for x in 0..dw {
            let (left, right) = (x * w, (x + 1) * w);
            let mut sum = [0u32; 4];
            for sy in top / dh..bottom.div_ceil(dh) {
                let dy = bottom.min((sy + 1) * dh) - top.max(sy * dh);
                for sx in left / dw..right.div_ceil(dw) {
                    let dx = right.min((sx + 1) * dw) - left.max(sx * dw);
                    let i = ((sy * w + sx) * 4) as usize;
                    let coverage = dx * dy;
                    for c in 0..4 {
                        sum[c] += coverage * u32::from(input[i + c]);
                    }
                }
            }
            pixels.extend(sum.map(|v| ((v + area / 2) / area) as u8));
        }
    }
    pixels
}

#[test]
fn minification_keeps_fine_strokes_across_sampling_phases() {
    // The source is a narrow bright line crossing the footprint of one
    // output pixel. No phase of an 8:1 reduction may lose it completely.
    for offset in 0..8 {
        let mut tile = vec![0u8; 160 * 160 * 4];
        for row in tile.chunks_exact_mut(160 * 4) {
            let start = (72 + offset) * 4;
            row[start..start + 4].copy_from_slice(&[32, 128, 255, 255]);
        }
        let out = minify(&tile, 160, [0., 0., 160., 160.], 22, (20., 0., 0.), 0.9);
        let energy: u32 = out
            .chunks_exact(22 * 4)
            .nth(11)
            .unwrap()
            .chunks_exact(4)
            .map(|p| u32::from(p[3]))
            .sum();
        assert!((27..=40).contains(&energy), "phase {offset}: {energy}");
    }
}
#[test]
fn non_square_previews_include_every_edge_and_the_alpha_channel() {
    let mut input = vec![0u8; 16 * 5 * 4];
    for (i, p) in input.chunks_exact_mut(4).enumerate() {
        p.copy_from_slice(if i % 16 == 0 || i % 16 == 15 {
            &[8, 40, 96, 140]
        } else {
            &[0; 4]
        });
    }
    let out = reduce_rect(&input, 16, 5, 4, 3);
    for row in out.chunks_exact(16) {
        assert_eq!(&row[..4], &[2, 10, 24, 35]);
        assert_eq!(&row[4..12], &[0; 8]);
        assert_eq!(&row[12..], &[2, 10, 24, 35]);
    }
}

#[test]
fn colored_tiles_preserve_the_center_and_never_leave_a_colored_fringe() {
    let mut tile = vec![0; 96 * 96 * 4];
    for y in 8..88 {
        for x in 8..88 {
            let index = (96 * y + x) * 4;
            tile[index..index + 4].copy_from_slice(&[0, 180, 255, 255]);
        }
    }
    for dpi in [1., 1.25, 1.5, 2.] {
        let (dest, side, filter) = Footprint::place(316., 61., 20.4 * 32. / 30., dpi);
        let image = filter.filter(&tile, side);
        let mut total = 0.;
        let mut centroid = [0.; 2];
        for (i, p) in image.chunks_exact(4).enumerate() {
            assert!(p[0] == 0 && p[1] <= p[3] && p[2] == p[3]);
            let a = p[3] as f32;
            total += a;
            centroid[0] += a * (dest.x * dpi + (i as u32 % side) as f32 + 0.5);
            centroid[1] += a * (dest.y * dpi + (i as u32 / side) as f32 + 0.5);
        }
        assert!((centroid[0] / total - 316. * dpi).abs() < 0.1);
        assert!((centroid[1] / total - 61. * dpi).abs() < 0.1);
    }
}

#[test]
fn thin_strokes_keep_coverage_at_common_scales() {
    let mut tile = vec![0; 96 * 96 * 4];
    for row in tile.chunks_exact_mut(96 * 4) {
        row[44..48].copy_from_slice(&[32, 0, 255, 255]);
    }
    for dpi in [1., 1.25, 1.5, 2.] {
        let (rect, side) = bounds(11.7, 21.25, 16. * 32. / 30., dpi);
        for v in [rect.x, rect.y, rect.x + rect.w, rect.y + rect.h] {
            assert!((v * dpi - (v * dpi).round()).abs() < 0.001);
        }
        let small = reduce(&tile, 96, 96, side);
        for row in small.chunks_exact(side as usize * 4) {
            let coverage: u32 = row.chunks_exact(4).map(|v| u32::from(v[3])).sum();
            assert!(coverage.abs_diff(side * 255 / 96) <= 1);
            assert!(row.chunks_exact(4).all(|p| p[2] == p[3] && p[1] == 0));
        }
    }
}
