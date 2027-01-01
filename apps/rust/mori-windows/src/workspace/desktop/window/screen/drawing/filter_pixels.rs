//! A filter receives only the finished DIB, never the original capture.
//! Reuse one scanline or a map of visited 8×8 blocks for the whole stroke.
use super::*;
impl Mark {
    pub(super) fn filter_pixels(&self, area: Rect, pixels: &mut [u8]) -> Option<()> {
        let (w, h) = (area.right - area.left, area.bottom - area.top);
        if w < 1 || h < 1 || w > 16384 || h > 16384 || pixels.len() < (w * h * 4) as usize {
            return None;
        }
        let stride = w;
        // Resizing the crop cannot push an excluded stroke back onto an edge.
        if self.points.iter().all(|p| p.x < area.left)
            || self.points.iter().all(|p| p.x >= area.right)
            || self.points.iter().all(|p| p.y < area.top)
            || self.points.iter().all(|p| p.y >= area.bottom)
        {
            return Some(());
        }
        let local = |p: Point| {
            (
                (p.x.clamp(area.left, area.right) - area.left) as f32,
                (p.y.clamp(area.top, area.bottom) - area.top) as f32,
            )
        };
        let (a, b) = (local(*self.points.first()?), local(*self.points.last()?));
        let rect = r(
            a.0.min(b.0),
            a.1.min(b.1),
            (a.0 - b.0).abs(),
            (a.1 - b.1).abs(),
        );
        let pen = self.width;
        match self.tool {
            9 => {
                let cols = (w + 7) / 8;
                let radius = (pen * 4.).clamp(10., 80.);
                let mut seen = vec![0u64; (cols as usize * ((h + 7) / 8) as usize).div_ceil(64)];
                let mut prev = a;
                for &pt in &self.points {
                    let end = local(pt);
                    let mut row = ((prev.1.min(end.1) - radius).max(0.) / 8.) as i32;
                    let limit = ((prev.1.max(end.1) + radius).ceil() as i32 + 8).min(h + 7) / 8;
                    while row < limit {
                        let mut ranges = [0u32; 128];
                        let n = (limit - row).min(64);
                        if unsafe {
                            mori_capture_mosaic_v1(
                                prev.0 as f64,
                                prev.1 as f64,
                                end.0 as f64,
                                end.1 as f64,
                                radius as f64,
                                cols,
                                row,
                                n,
                                ranges.as_mut_ptr(),
                                128,
                            )
                        } != 0
                        {
                            return None;
                        }
                        for (j, pair) in ranges[..2 * n as usize].chunks_exact(2).enumerate() {
                            let y = (row + j as i32) * 8;
                            for x in pair[0]..pair[1] {
                                let x = x as i32 * 8;

                                let tile = (y / 8 * cols + x / 8) as usize;
                                let word = seen.get_mut(tile / 64)?;
                                let bit = 1u64 << (tile % 64);
                                if *word & bit != 0 {
                                    continue;
                                }
                                *word |= bit;
                                let mut rgb = [0u32; 3];
                                let mut count = 0;
                                for v in y..(y + 8).min(h) {
                                    for u in x..(x + 8).min(w) {
                                        let offset = (v * stride + u) as usize * 4;
                                        for k in 0..3 {
                                            rgb[k] += pixels[offset + k] as u32
                                        }
                                        count += 1
                                    }
                                }
                                if count > 0 {
                                    let ink = rgb.map(|v| (v / count) as u8);
                                    for v in y..(y + 8).min(h) {
                                        let start = (v * stride + x) as usize * 4;
                                        let end = (v * stride + (x + 8).min(w)) as usize * 4;
                                        for px in pixels[start..end].chunks_exact_mut(4) {
                                            px[..3].copy_from_slice(&ink);
                                        }
                                    }
                                }
                            }
                        }
                        row += n;
                    }
                    prev = end;
                }
            }
            10 if rect.w >= 1. && rect.h >= 1. => {
                let (w, h) = (rect.w as usize, rect.h as usize);
                let pitch = stride as usize * 4;
                let origin = rect.y as usize * pitch + rect.x as usize * 4;
                let bytes = pixels.get_mut(origin..)?;
                let mut line = vec![0u8; w.max(h) * 4];
                for (len, lines, dx, dy) in [(w, h, 4, pitch), (h, w, pitch, 4)] {
                    let rad = (pen as usize * 3).clamp(4, 36);
                    for n in 0..lines {
                        let base = n * dy;
                        let (mut sum, mut left, mut right) = ([0u32; 3], 0, 0);
                        for i in 0..len {
                            while right < (i + rad + 1).min(len) {
                                for j in 0..3 {
                                    sum[j] += bytes[base + right * dx + j] as u32
                                }
                                right += 1
                            }
                            while left < i.saturating_sub(rad) {
                                for j in 0..3 {
                                    sum[j] -= bytes[base + left * dx + j] as u32
                                }
                                left += 1
                            }
                            for j in 0..3 {
                                line[i * 4 + j] = (sum[j] / (right - left) as u32) as u8
                            }
                        }
                        for i in 0..len {
                            bytes[base + i * dx..base + i * dx + 3]
                                .copy_from_slice(&line[i * 4..i * 4 + 3]);
                        }
                    }
                }
            }
            _ => {}
        }
        Some(())
    }
}
