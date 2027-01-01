//! Music meter and seek strip. The capsule runs the original eight staggered
//! curves; the mixer indicators still follow the actual focus audio peak.

use crate::motion::smooth;

#[derive(Default)]
#[repr(C)]
pub struct Wave {
    pub(crate) phase: [f32; 8],
    pub(crate) heights: [f32; 8],
}

impl Wave {
    fn step(&mut self, seconds: f32, initial: bool) {
        const LIFT: [f32; 8] = [7., 13., 19., 11., 16., 8., 13., 6.];
        for (index, phase) in self.phase.iter_mut().enumerate() {
            let period = 0.52 + 0.08 * index as f32;
            *phase = if initial {
                index as f32 * 0.21 / period
            } else {
                (*phase + seconds / period) % 2.
            };
            let t = 1. - (*phase - 1.).abs();
            let (start, end, from, to) = if t < 0.46 {
                (0., 0.46, 0.28, 0.83)
            } else if t < 0.70 {
                (0.46, 0.70, 0.83, 0.40)
            } else {
                (0.70, 1., 0.40, 1.)
            };
            // Invert the x coordinate of cubic-bezier(.42,0,.58,1).
            let at = (t - start) / (end - start);
            let mut u = at;
            for _ in 0..3 {
                u -= (u * (1.26 + u * (-0.78 + 0.52 * u)) - at) / (1.26 - 1.56 * u * (1. - u))
            }
            self.heights[index] = LIFT[index] * (from + (to - from) * smooth(u));
        }
    }
}

#[no_mangle]
pub extern "C" fn mori_island_wave_init(wave: &mut Wave) {
    wave.step(0., true);
}

#[no_mangle]
pub extern "C" fn mori_island_equalizer(
    wave: &mut Wave,
    phase: &mut f32,
    bars: &mut [f32; 3],
    seconds: f32,
    active: bool,
    peak: f32,
) {
    let dt = seconds.clamp(0.004, 0.08);
    let energy = if active {
        wave.step(dt, false);
        (peak.max(0.).sqrt() * 1.18).clamp(0.24, 1.)
    } else {
        0.
    };
    *phase += dt * (2.6 + energy * 4.4);
    let channels = [(1., 0.), (1.43, 1.7), (0.87, 3.4)];
    for (b, (scale, offset)) in bars.iter_mut().zip(channels) {
        let level = 0.45 + 0.55 * (0.5 + 0.5 * (*phase * scale + offset).sin());
        let target = if active {
            (0.14 + energy * level * 0.86).clamp(0.14, 1.)
        } else {
            0.08
        };
        let attack = if target > *b { 0.36 } else { 0.16 };
        *b += (target - *b) * attack;
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Tick {
    pub(crate) left: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

pub(crate) fn timeline(output: &mut [Tick; 88], left: f32, width: f32, scale: f32) -> i32 {
    let ticks = ((width / 4.6) as usize).clamp(16, 88);
    let gap = ((width - ticks as f32) / (ticks as f32 - 1.)).clamp(0., 2.);
    let pitch = (width + gap) / ticks as f32;
    for (i, tick) in output[..ticks].iter_mut().enumerate() {
        let t = i as f32;
        let height = 4.
            + 21.
                * (0.46 * (t * 0.54).sin()
                    + 0.25 * (t * 0.29).sin()
                    + 0.29 * (t * 1.54 + 0.15).sin())
                .abs();
        let x = ((left + pitch * t) * scale).round() / scale;
        let end = ((left + pitch * (t + 1.) - gap) * scale).round() / scale;
        *tick = Tick {
            left: x,
            width: end - x,
            height,
        };
    }
    ticks as i32
}

const _: () = {
    assert!(std::mem::size_of::<Tick>() == 12);
    assert!(std::mem::size_of::<Wave>() == 64);
};
