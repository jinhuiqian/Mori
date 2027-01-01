//! Space-map motion, progress gauges and hit testing. Input rectangles are
//! in paint order. Overlapping children are picked before the parent.
const LIMIT: usize = 4096;

/// Both presets start at rest and have unit mass. The folder zoom is slightly
/// underdamped and the drive gauge has two distinct real roots.
#[no_mangle]
pub extern "C" fn mori_workspace_spring_v1(gentle: u32, progress: f64) -> f64 {
    if !progress.is_finite() || progress >= 1. {
        return 1.;
    }
    if progress <= 0. {
        return 0.;
    }
    if gentle == 1 {
        // k=280, damping=34, duration of the sampled interval 380 ms.
        let t = progress * 0.38;
        1. + (14. * (-20. * t).exp() - 20. * (-14. * t).exp()) / 6.
    } else {
        // k=420, damping=40, duration of the sampled interval 300 ms.
        let t = progress * 0.30;
        let omega = 20f64.sqrt();
        let (sin, cos) = (omega * t).sin_cos();
        1. - (-20. * t).exp() * (cos + 20. / omega * sin)
    }
}

fn blend(block: &mut [f64], t: f64) -> i32 {
    if !t.is_finite() || !(0.0..=1.0).contains(&t) || block.len() % 12 != 0 {
        return -1;
    }
    let n = block.len() / 3;
    let (output, endpoints) = block.split_at_mut(n);
    let (from, to) = endpoints.split_at(n);
    for ((v, &a), &b) in output.iter_mut().zip(from).zip(to) {
        *v = if a == b { a } else { a * (1. - t) + b * t };
    }
    1
}

fn pick(rects: &[f64], x: f64, y: f64) -> i32 {
    if rects.len() % 4 != 0 || rects.len() > 4 * LIMIT || !x.is_finite() || !y.is_finite() {
        return -1;
    }
    rects
        .chunks_exact(4)
        .rposition(|r| x >= r[0] && y >= r[1] && x < r[2] && y < r[3])
        .map_or(0, |index| index as i32 + 1)
}

/// # Safety
/// The caller lends the entire aligned block for one synchronous operation.
/// Blend writes the first third only. Hit testing reads just that prefix.
#[no_mangle]
pub unsafe extern "C" fn mori_workspace_rects_v1(
    op: u32,
    ptr: *mut f64,
    len: usize,
    x: f64,
    y: f64,
) -> i32 {
    if ptr.is_null() || !ptr.is_aligned() || len > 12 * LIMIT {
        return -1;
    }
    match op {
        1 => blend(unsafe { std::slice::from_raw_parts_mut(ptr, len) }, x),
        2 => pick(unsafe { std::slice::from_raw_parts(ptr, len) }, x, y),
        _ => -1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn child_hits_track_painted_motion_and_shared_edges() {
        let mut frame = [0.; 24];
        frame[8..].copy_from_slice(&[
            0., 0., 200., 100., 10., 30., 90., 90., 0., 0., 200., 100., 90., 30., 190., 90.,
        ]);
        assert_eq!(blend(&mut frame, 0.5), 1);
        let surface = &frame[..8];
        assert_eq!(pick(surface, 49.999, 30.), 1);
        assert_eq!(pick(surface, 50., 30.), 2);
        assert_eq!(pick(surface, 140., 30.), 1);
        assert_eq!(pick(surface, 200., 30.), 0);
        assert_eq!(pick(surface, 80., 100.), 0);
        assert_eq!(blend(&mut frame[..13], 0.5), -1);
    }
    #[test]
    fn both_curves_are_bounded_and_reach_the_exact_target() {
        for preset in 0..2 {
            let mut old = 0.;
            for frame in 0..=100 {
                let v = mori_workspace_spring_v1(preset, frame as f64 / 100.);
                assert!((old..=1.).contains(&v));
                old = v;
            }
            assert_eq!(old, 1.);
        }
    }
}
