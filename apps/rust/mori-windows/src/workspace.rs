//! The desktop header measures glyphs in the current text renderer. Rust
//! arranges the destinations, including fallback density, wrapping and RTL.
//! The same rectangles drive painting, pointer hits and indicator movement.
pub(crate) mod desktop;
mod map;
mod shell;

const LIMIT: usize = 32;
const HEADER: usize = 6;
const GAP: f64 = 4.0;
const HEIGHT: f64 = 38.0;
const MIN_WIDTH: f64 = 78.0;
const ICON_AND_GAP: f64 = 27.0;

fn extent(widths: &[f64]) -> f64 {
    widths.iter().sum::<f64>() + widths.len().saturating_sub(1) as f64 * GAP
}

fn layout(data: &mut [f64], device: bool, rtl: bool) -> bool {
    if data.len() < HEADER || (data.len() - HEADER) % 3 != 0 {
        return false;
    }
    let n = (data.len() - HEADER) / 3;
    if n > LIMIT || n < usize::from(device) {
        return false;
    }
    let mut available = (data[0] - 56.0).max(1.0);
    let mut widths = [0.; LIMIT];
    let mut height = HEIGHT;
    let mut mode = 0;
    if !data[0].is_finite()
        || data[HEADER..]
            .iter()
            .any(|n| !n.is_finite() || *n < 0. || *n > 1e7)
    {
        return false;
    }
    for strength in 0..3 {
        mode = strength;
        for (i, w) in widths[..n].iter_mut().enumerate() {
            if i == 0 && device {
                *w = HEIGHT;
                continue;
            }
            let label = data[HEADER + i * 3];
            height = height.max(data[HEADER + i * 3 + 1] + 14.);
            *w = match mode {
                0 => (label + 26. + ICON_AND_GAP).max(MIN_WIDTH),
                1 => (label + 20. + ICON_AND_GAP).max(72.),
                _ => (label + 20.).max(52.),
            };
        }
        if extent(&widths[..n]) <= available {
            break;
        }
    }
    let widths = &mut widths[..n];
    // The six desktop destinations can give up some outer padding before
    // wrapping. Keep measured text and touch height intact. If they still
    // need a second row, give each row three aligned targets.
    if !device && n == 6 && mode == 2 && extent(widths) > available && data[0] >= 380. {
        available = data[0] - 32.;
        let spare = (available - GAP * 5. - (0..6).map(|i| data[HEADER + i * 3]).sum::<f64>()) / 6.;
        let cell = (available - GAP * 2.) / 3.;
        if spare >= 8. && (0..6).all(|i| data[HEADER + i * 3] + spare >= 38.) {
            for (i, v) in widths.iter_mut().enumerate() {
                *v = data[HEADER + i * 3] + spare;
            }
        } else if (0..6).all(|i| data[HEADER + i * 3] + 8. <= cell) {
            widths.fill(cell);
        }
    }
    for w in widths.iter_mut() {
        *w = w.min(available)
    }
    let width = extent(widths).min(available);
    let mut starts = [0usize; LIMIT + 1];
    let mut used = 0.;
    let mut lines = 1;
    for (i, &w) in widths.iter().enumerate() {
        if i > starts[lines - 1] && used + GAP + w > width + 0.01 {
            starts[lines] = i;
            lines += 1;
            used = 0.;
        }
        used += if i == starts[lines - 1] { w } else { GAP + w };
    }
    // Avoid leaving the last destination alone if the previous one fits.
    if lines == 2
        && n - starts[1] == 1
        && starts[1] > 2
        && widths[n - 2] + GAP + widths[n - 1] <= width
    {
        starts[1] -= 1;
    }
    starts[lines] = n;
    for row in 0..lines {
        let first = starts[row];
        let end = starts[row + 1];
        let mut x = (width - extent(&widths[first..end])) / 2.;
        for (i, &w) in widths[first..end].iter().enumerate() {
            let at = HEADER + (first + i) * 3;
            data[at] = if rtl { width - x - w } else { x };
            data[at + 1] = (row as f64) * (height + GAP);
            data[at + 2] = w;
            x += w + GAP;
        }
    }
    data[..HEADER].copy_from_slice(&[width, height, lines as f64, mode as f64, n as f64, 0.]);
    true
}

/// # Safety
/// The caller lends one pinned list of length `len` for this synchronous call.
/// No pointers or label contents are retained. Iteration is bounded by LIMIT.
#[no_mangle]
pub unsafe extern "C" fn mori_workspace_nav_v1(ptr: *mut f64, len: usize, flags: u32) -> i32 {
    if ptr.is_null() || !ptr.is_aligned() || len > HEADER + 3 * LIMIT || flags > 3 {
        return 0;
    }
    let block = unsafe { std::slice::from_raw_parts_mut(ptr, len) };
    layout(block, flags & 1 != 0, flags & 2 != 0) as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn large_type_fits_before_balanced_wrapping() {
        for (scale, rows) in [(1.6, 1.), (2.25, 2.)] {
            let mut data = [0.; 24];
            data[0] = 420.;
            let labels = [2., 3., 3., 2., 2., 2.];
            for (i, len) in labels.iter().enumerate() {
                data[HEADER + 3 * i] = len * 14. * scale;
                data[HEADER + 3 * i + 1] = 20. * scale;
            }
            assert!(layout(&mut data, false, false));
            assert_eq!(data[2], rows);
            for (i, len) in labels.iter().enumerate() {
                assert!(data[HEADER + 3 * i + 2] + 0.01 >= len * 14. * scale + 8.);
                assert_eq!(data[HEADER + 3 * i + 1] > 0., rows == 2. && i >= 3);
            }
        }
    }
    #[test]
    fn wrapping_and_fractional_widths() {
        for count in 0..=LIMIT {
            for device in [false, true] {
                for width in [60., 320., 422.5, 780., 1100., 1920.] {
                    let mut data = vec![0.; HEADER + count * 3];
                    data[0] = width;
                    for i in 0..count {
                        data[HEADER + i * 3] = if i % 2 == 0 { 28. } else { 42.5 };
                        data[HEADER + i * 3 + 1] = 18.;
                    }
                    let mut rtl = data.clone();
                    if !layout(&mut data, device, false) {
                        assert!(device && count == 0);
                        continue;
                    }
                    assert!(layout(&mut rtl, device, true));
                    assert_eq!(data[..HEADER], rtl[..HEADER]);
                    for i in 0..count {
                        let a = HEADER + i * 3;
                        assert!((data[a] + rtl[a] + data[a + 2] - data[0]).abs() < 1e-6);
                        assert_eq!(data[a + 1..a + 3], rtl[a + 1..a + 3]);
                        assert!(data[a] >= -0.01 && data[a] + data[a + 2] <= data[0] + 0.01);
                    }
                }
            }
        }
    }
}
