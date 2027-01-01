//! Common easing for desktop and mobile, independent of the frame scheduler.
//! Only the two page positions and visibility facts enter the transition plan.
#[derive(Clone, Copy)]
pub struct Cubic {
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
}

const STANDARD: Cubic = Cubic {
    x1: 0.22,
    y1: 1.0,
    x2: 0.36,
    y2: 1.0,
};
const SPRING: Cubic = Cubic {
    x1: 0.34,
    y1: 1.28,
    x2: 0.64,
    y2: 1.0,
};

fn coordinate(x1: f64, x2: f64, u: f64) -> f64 {
    let v = 1.0 - u;
    3.0 * v * v * u * x1 + 3.0 * v * u * u * x2 + u * u * u
}
impl Cubic {
    fn sample(self, t: f64) -> f64 {
        if !t.is_finite() || t >= 1.0 {
            return 1.0;
        }
        if t <= 0.0 {
            return 0.0;
        }
        let (mut lo, mut hi) = (0., 1.);
        let mut u = 0.5;
        // Match the timing tolerance of existing controls, including the
        // spring's small overshoot. A broken input cannot stall a frame.
        for _ in 0..20 {
            u = (lo + hi) * 0.5;
            let delta = coordinate(self.x1, self.x2, u) - t;
            if delta.abs() < 0.001 {
                break;
            }
            if delta < 0. {
                lo = u
            } else {
                hi = u
            }
        }
        coordinate(self.y1, self.y2, u)
    }
}

#[derive(Debug, PartialEq)]
pub struct Entry {
    pub milliseconds: u16,
    pub shift: i8,
    pub opacity_percent: u8,
}
impl Entry {
    pub fn for_change(spatial: bool, restricted: bool, from: i32, to: i32) -> Self {
        if restricted {
            return Self {
                milliseconds: 0,
                shift: 0,
                opacity_percent: 100,
            };
        }
        if spatial {
            Self {
                milliseconds: 170,
                shift: if to < from { -5 } else { 5 },
                opacity_percent: 76,
            }
        } else {
            Self {
                milliseconds: 130,
                shift: 0,
                opacity_percent: 52,
            }
        }
    }
}

#[no_mangle]
pub extern "C" fn mori_workspace_ease_v1(spring: u32, t: f64) -> f64 {
    if spring == 1 { SPRING } else { STANDARD }.sample(t)
}

/// Low 16 bits: duration in ms. Next byte: signed offset in logical pixels.
/// High byte: starting opacity in percent. Any unknown flag fails closed.
#[no_mangle]
pub extern "C" fn mori_workspace_entry_v1(flags: u32, from: i32, to: i32) -> u32 {
    let spec = Entry::for_change(flags & 1 != 0, flags & !1 != 0, from, to);
    u32::from(spec.milliseconds)
        | (u32::from(spec.shift as u8) << 16)
        | (u32::from(spec.opacity_percent) << 24)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn boundaries_and_reduced_motion_are_immediate() {
        for flags in [2, 3, 4, 5, 6, 7, u32::MAX] {
            assert_eq!(mori_workspace_entry_v1(flags, 4, 0), 100 << 24);
        }
        assert_eq!(mori_workspace_entry_v1(1, 2, 0), 76 << 24 | 251 << 16 | 170);
        assert_eq!(mori_workspace_entry_v1(1, 0, 2), 76 << 24 | 5 << 16 | 170);
        assert_eq!(mori_workspace_entry_v1(0, 2, 0), 52 << 24 | 130);
    }
    #[test]
    fn timings_start_and_end_exactly_and_preserve_rebound() {
        for curve in [STANDARD, SPRING] {
            assert_eq!(curve.sample(0.), 0.);
            assert_eq!(curve.sample(1.), 1.);
        }
        assert!(SPRING.sample(0.7) > 1.);
        let mut previous = 0.;
        for i in 0..=240 {
            let eased = STANDARD.sample(f64::from(i) / 240.);
            assert!(eased >= previous && eased <= 1.);
            previous = eased;
        }
    }
}
