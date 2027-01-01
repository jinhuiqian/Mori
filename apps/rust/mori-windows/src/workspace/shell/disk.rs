//! A bounded batch of transient rectangles. The caller retains tile IDs,
//! names and access policy. Staging a tile here only changes the paint.
use super::{Color, Palette, WHITE};

const HEADER: usize = 56;
const STRIDE: usize = 40;
const MAX: usize = 128;
const OLD_MS: f64 = 90. * 86400000.;
const DARK: [u32; 5] = [0x1c2b42, 0x182538, 0x152030, 0x181a20, 0x141c28];
const LIGHT: [u32; 5] = [0xdfebfc, 0xe8f1fd, 0xf0f5fd, 0xf1f3f6, 0xf5f8fc];

fn color(rgb: u32) -> Color {
    Color::gray((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}
fn header(scale: f64, width: f64) -> f64 {
    if width < 156. * scale {
        38f64.max(36. * scale)
    } else {
        30f64.max(28. * scale)
    }
}
fn load(b: &[f64]) -> Color {
    Color([b[0], b[1], b[2], b[3]])
}
struct Frame {
    p: Palette,
    dark: bool,
    focus: bool,
    stale: bool,
    level: i32,
    today: f64,
    scale: f64,
    support: Color,
    tones: [Color; 5],
}
impl Frame {
    fn tile(&self, row: &mut [f64]) -> bool {
        if !row[..12].iter().all(|v| v.is_finite()) {
            return false;
        }
        let (left, top, right, bottom) = (row[0], row[1], row[2], row[3]);
        let (u, v, a, b) = (row[4], row[5], row[6], row[7]);
        let flags = row[8] as u32;
        let depth = row[9];
        let k = row[10] as usize;
        let modified = row[11];
        if k >= 5 || row[10] != k as f64 || flags > 127 || depth < 0. {
            return false;
        }
        row[0] = 0.;
        let w = right - left;
        let h = bottom - top;
        if w < 4. || h < 4. {
            return true;
        }
        let clip = depth > 0. && a - u > 8. && b - v > 8.;
        if clip {
            let y = b.min(v + header(self.scale, a - u) - 1.);
            if y >= b - 2. {
                return true;
            }
            row[7..11].copy_from_slice(&[u + 2., y, a - 2., b - 2.]);
        }
        let root = depth == 0.;
        let neutral = flags & 1 != 0;
        let dir = flags & 2 != 0;
        let expanded = flags & 4 != 0;
        let selected = flags & 8 != 0;
        let hot = flags & 16 != 0;
        let staged = !neutral && flags & 32 != 0;
        let gap = (w.min(h) / 7.).min(if root { 2.2 } else { 1.5 });
        row[1..5].copy_from_slice(&[left + gap, top + gap, right - gap, bottom - gap]);
        let width = row[3] - row[1];
        let height = row[4] - row[2];
        row[5] = (width.min(height) / 4.).min(if root { 8. } else { 6. });
        let title = height.min(header(self.scale, w) - 0.8);
        row[6] = title;
        let highlighted = selected || hot || staged;
        let sibling = self.focus && root && !expanded && !highlighted;
        let old = modified > 0. && self.today - modified >= OLD_MS;
        let dim = !highlighted
            && ((self.level >= 0 && (neutral || self.level != k as i32))
                || (self.stale && (neutral || !old)));
        let dark = self.dark;
        let p = &self.p;
        let tone = self.tones[k];
        let mut fill = if neutral {
            if dark {
                color(0x16171c)
            } else {
                p.soft
            }
        } else if dark {
            color(DARK[k]).mix(
                WHITE,
                (depth * 0.06 + if dir { 0.02 } else { 0. }).min(0.18),
            )
        } else {
            let base = color(LIGHT[k]);
            let base = if dir { base } else { p.surface.mix(base, 0.78) };
            base.mix(tone, (depth * 0.045).min(0.14))
        };
        fill = if dim {
            p.surface.mix(fill, if dark { 0.30 } else { 0.28 })
        } else if sibling {
            p.surface.mix(fill, if dark { 0.54 } else { 0.56 })
        } else if staged {
            p.surface.mix(fill, if dark { 0.62 } else { 0.68 })
        } else if selected {
            fill.mix(p.accent, if dark { 0.14 } else { 0.055 })
        } else if hot {
            if dark {
                fill.mix(WHITE, 0.07)
            } else {
                fill.mix(p.surface, 0.36)
            }
        } else {
            fill
        };
        let gradient = !neutral && !dim && !sibling && height >= 28.;
        let hatch = staged && width >= 20. && height >= 16.;
        let check = staged && width >= 36. && height >= 24.;
        let label = width >= 56. * self.scale
            && (if expanded { title } else { height }) >= 22. * self.scale;
        let mut mask = 1u32;
        for (i, enabled) in [
            clip,
            expanded && root,
            gradient,
            hatch,
            expanded,
            check,
            dim,
            label,
        ]
        .into_iter()
        .enumerate()
        {
            if enabled {
                mask |= 2 << i;
            }
        }
        row[0] = mask as f64;
        row[11] = if expanded && root {
            1.35
        } else if expanded || width >= 16. && height >= 16. {
            1.
        } else {
            0.
        };
        row[12..16].copy_from_slice(&fill.0);
        if gradient {
            let top = if dark {
                fill.mix(WHITE, 0.05)
            } else {
                fill.mix(p.surface, 0.26)
            };
            row[16..20].copy_from_slice(&top.0);
        }
        let rim = if expanded {
            p.line.mix(tone, if dark { 0.46 } else { 0.40 })
        } else if sibling {
            p.line.alpha(if dark { 0.38 } else { 0.55 })
        } else if neutral || dim {
            p.line.alpha(if dark { 0.48 } else { 0.68 })
        } else {
            p.line.mix(tone, if dark { 0.30 } else { 0.22 })
        };
        row[20..24].copy_from_slice(&rim.0);
        if expanded {
            let title = p.surface.mix(
                if selected { p.accent } else { tone },
                if dark { 0.34 } else { 0.20 },
            );
            row[24..28].copy_from_slice(&title.0);
        }
        row[28] = if selected || staged {
            2.
        } else if hot {
            1.4
        } else {
            0.
        };
        let ink = if selected {
            p.accent
        } else if staged {
            self.tones[0]
        } else if neutral {
            self.support
        } else {
            tone
        };
        row[29..33].copy_from_slice(&ink.0);
        // The final label width depends on live font measurement in the view.
        row[33] = if width >= 160. * self.scale { 11. } else { 8. };
        row[34] = if height >= 80. * self.scale { 10. } else { 6. };
        row[35] =
            if !expanded && !neutral && width >= 188. * self.scale && height >= 92. * self.scale {
                14.5
            } else if expanded || root {
                13.5
            } else {
                12.5
            };
        row[36] = if flags & 64 != 0 && width >= 76. * self.scale && height >= 26. * self.scale {
            22.
        } else {
            0.
        };
        row[37] = if expanded && dir { 15. } else { 0. };
        true
    }
}

/// # Safety
/// The host exclusively lends one aligned numeric buffer for a single call.
/// The first HEADER doubles describe the frame. Only tile records are mutated.
#[no_mangle]
pub unsafe extern "C" fn mori_workspace_tiles_v1(ptr: *mut f64, len: usize) -> i32 {
    if ptr.is_null()
        || !ptr.is_aligned()
        || !(HEADER..=HEADER + MAX * STRIDE).contains(&len)
        || (len - HEADER) % STRIDE != 0
    {
        return 0;
    }
    let data = unsafe { std::slice::from_raw_parts_mut(ptr, len) };
    let (h, rows) = data.split_at_mut(HEADER);
    if !h.iter().all(|v| v.is_finite())
        || h[0] <= 0.
        || h[1] < 0.
        || h[1] > 7.
        || h[2] < -1.
        || h[2] > 4.
    {
        return 0;
    }
    let mask = h[1] as u32;
    let frame = Frame {
        scale: h[0],
        dark: mask & 1 != 0,
        focus: mask & 2 != 0,
        stale: mask & 4 != 0,
        level: h[2] as i32,
        today: h[3],
        p: Palette::read(h),
        support: load(&h[32..]),
        tones: std::array::from_fn(|i| load(&h[36 + i * 4..])),
    };
    if rows.chunks_exact_mut(STRIDE).all(|r| frame.tile(r)) {
        1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selected_and_staged_tiles_survive_filters_and_clip_to_the_parent() {
        let mut data = [0.; HEADER + STRIDE * 3];
        data[..4].copy_from_slice(&[1., 6., 2., OLD_MS + 1.]);
        data[24] = 0.88;
        data[36] = 0.33;
        for (i, flags) in [0., 32., 40.].into_iter().enumerate() {
            let at = HEADER + i * STRIDE;
            data[at..at + 12]
                .copy_from_slice(&[0., 15., 200., 130., 0., 0., 250., 140., flags, 1., 4., 40.]);
        }
        assert_eq!(
            unsafe { mori_workspace_tiles_v1(data.as_mut_ptr(), data.len()) },
            1
        );
        let a = &data[HEADER..];
        assert_eq!(&a[7..11], &[2., 29., 248., 138.]);
        assert_eq!(a[0] as u32 & 128, 128);
        for start in [STRIDE, 2 * STRIDE] {
            let bits = a[start] as u32;
            assert_eq!(bits & (16 | 64 | 128), 16 | 64);
            assert_eq!(a[start + 28], 2.);
        }
        assert_eq!(a[STRIDE + 29], 0.33);
        assert_eq!(a[2 * STRIDE + 29], 0.88);
    }
    #[test]
    fn too_small_or_collapsed_rows_have_no_visible_paint() {
        let mut b = [0.; HEADER + STRIDE];
        b[0] = 1.;
        b[HEADER + 2] = 3.;
        b[HEADER + 3] = 200.;
        assert_eq!(
            unsafe { mori_workspace_tiles_v1(b.as_mut_ptr(), b.len()) },
            1
        );
        assert_eq!(b[HEADER], 0.);
        assert_eq!(
            unsafe { mori_workspace_tiles_v1(b.as_mut_ptr(), b.len() - 1) },
            0
        );
    }
}
