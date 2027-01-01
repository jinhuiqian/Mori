//! Panel travel and reversible animation trajectories, in DIPs and milliseconds.

use std::f32::consts::PI;

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub(crate) struct Lifecycle {
    pub(crate) scale_x: f32,
    pub(crate) scale_y: f32,
    pub(crate) alpha: f32,
    pub(crate) offset_y: f32,
    pub(crate) eye_open: f32,
    pub(crate) retract: f32,
    pub(crate) done: bool,
}

fn ease_out(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0., 1.);
    1.0 - inv * inv * inv
}

pub(crate) fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

#[no_mangle]
pub extern "C" fn mori_island_lifecycle(elapsed_ms: f32, exiting: bool) -> Lifecycle {
    if exiting {
        let p = (elapsed_ms / 240.).clamp(0., 1.);
        let t = ((p - 0.1) / 0.9).clamp(0., 1.);
        let tuck = t * t * t;
        let scale = 1. - 0.48 * tuck;
        Lifecycle {
            scale_x: scale,
            scale_y: scale,
            alpha: 1. - smooth((p - 0.14) / 0.86),
            offset_y: 6. * tuck,
            eye_open: if p >= 1. {
                0.08
            } else {
                1. - 0.92 * ease_out(p / 0.36)
            },
            retract: 1. - smooth(p / 0.55),
            done: p >= 1.,
        }
    } else {
        let p = (elapsed_ms / 340.).clamp(0., 1.);
        let ease = ease_out(p);
        let bloom = (p * PI).sin() * (1. - p) * 0.14;
        Lifecycle {
            scale_x: 0.54 + 0.46 * ease + bloom,
            scale_y: (0.54 + 0.46 * ease + 0.5 * bloom).min(1.),
            alpha: ease_out(p / 0.52),
            offset_y: 5.5 * (1. - ease),
            eye_open: 0.14 + 0.86 * ease_out((p - 0.18) / 0.68),
            retract: 1.,
            done: p >= 1.,
        }
    }
}

#[repr(C)]
pub struct Trajectory {
    position: f32,
    velocity: f32,
}

#[no_mangle]
pub extern "C" fn mori_island_reversal(
    start: f32,
    velocity: f32,
    target: f32,
    elapsed_ms: f32,
) -> Trajectory {
    const FREQ: f32 = 0.036;
    let displacement = start - target;
    let correction = velocity + FREQ * displacement;
    let decay = (-FREQ * elapsed_ms).exp();
    Trajectory {
        position: (target + (displacement + correction * elapsed_ms) * decay).clamp(0., 1.),
        velocity: (velocity - FREQ * correction * elapsed_ms) * decay,
    }
}

#[no_mangle]
pub extern "C" fn mori_island_panel_time(from: f32, closing: bool) -> f32 {
    let (duration, distance): (f32, f32) = if closing {
        (160., from)
    } else {
        (208., 1. - from)
    };
    duration * distance.clamp(0.12, 1.).sqrt()
}

#[no_mangle]
pub extern "C" fn mori_island_panel_ease(time: f32, closing: bool) -> f32 {
    let t = time.clamp(0., 1.);
    if closing {
        smooth(t)
    } else {
        t * t * (6. - t * (8. - 3. * t))
    }
}

#[no_mangle]
pub extern "C" fn mori_island_entry_amount(visible: f32, height: f32) -> f32 {
    if height > 0. {
        (visible / height).clamp(0., 0.92)
    } else {
        0.
    }
}

#[no_mangle]
pub extern "C" fn mori_island_panel_center(
    start: i32,
    end: i32,
    width: i32,
    left: i32,
    right: i32,
) -> i32 {
    let mid = i64::from(start) + (i64::from(end) - i64::from(start) - i64::from(width)) / 2;
    mid.clamp(
        i64::from(left),
        i64::from(right.saturating_sub(width).max(left)),
    ) as i32
}

// The application sends geometry and timestamps only. In particular the
// frame sampler cannot retain any message body, title or thumbnail.
#[repr(C)]
#[derive(Default)]
pub struct CapsuleInput {
    motion: u32,
    lifecycle: u32,
    elapsed: f32,
    lifecycle_ms: f32,
    copy_ms: f32,
    record_ms: f32,
    capacity: f32,
    diameter: f32,
    base_width: f32,
    full_width: f32,
    start_width: f32,
    start_gaze: f32,
    exit_width: f32,
    record_from: f32,
    dpi: f32,
    pad: f32,
    drop_width: f32,
    notice: bool,
    recording: bool,
    music: bool,
    retract: bool,
    record_animation: bool,
    copy_blink: bool,
    drop_hint: bool,
}

#[repr(C)]
#[derive(Default)]
pub struct Capsule {
    life: Lifecycle,
    motion: u32,
    eye_open: f32,
    gaze: f32,
    width: f32,
    opacity: f32,
    pixel_width: i32,
    settled: bool,
    record_done: bool,
    copy_done: bool,
}

const _: () = {
    assert!(std::mem::size_of::<Lifecycle>() == 28);
    assert!(std::mem::size_of::<CapsuleInput>() == 76);
    assert!(std::mem::offset_of!(CapsuleInput, notice) == 68);
    assert!(std::mem::size_of::<Capsule>() == 56);
    assert!(std::mem::offset_of!(Capsule, pixel_width) == 48);
};

fn spring(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    if t <= 0. || t >= 1. {
        return t;
    }
    // Exact analytical solution, stiffness 340, damping 29, unit mass.
    let seconds = f64::from(t) * 0.42;
    let omega = 340.0f64.sqrt();
    let zeta = 29. / (2. * omega);
    let wd = omega * (1. - zeta * zeta).sqrt();
    let decay = (-zeta * omega * seconds).exp();
    (1. + decay * (-(wd * seconds).cos() + (-zeta * omega / wd) * (wd * seconds).sin())) as f32
}

const IDLE: u32 = 0;
const ARRIVAL: u32 = 1;
const OPEN: u32 = 2;
const CLOSING: u32 = 3;
const ENTERING: u32 = 1;
const EXITING: u32 = 3;

/// Sample the same width/opacity trajectory when the native host owns
/// both layout and painting. Only dimensions and time enter the sampler.
pub(crate) fn media_transition(from: f32, to: f32, dpi: i32, ms: u64) -> (f32, f32, bool) {
    let opening = to > 0.;
    let input = CapsuleInput {
        motion: if opening { ARRIVAL } else { CLOSING },
        elapsed: ms as f32,
        start_width: from,
        full_width: to,
        capacity: from.max(to),
        dpi: dpi as f32,
        music: opening,
        retract: !opening,
        ..Default::default()
    };
    let mut out = Capsule::default();
    mori_island_capsule(&input, &mut out);
    (
        out.width,
        if opening || out.motion != IDLE {
            out.opacity
        } else {
            0.
        },
        if opening {
            out.motion != OPEN
        } else {
            out.width > 0.
        },
    )
}

#[no_mangle]
pub extern "C" fn mori_island_capsule(i: &CapsuleInput, o: &mut Capsule) {
    let cap = i.capacity.max(0.);
    let diameter = i.diameter.clamp(0., cap);
    let base = if i.notice {
        diameter
    } else {
        i.base_width.clamp(diameter, cap)
    };
    let full = i.full_width.min(cap);
    let exiting = i.lifecycle == EXITING;
    *o = Capsule {
        life: Lifecycle {
            scale_x: 1.,
            scale_y: 1.,
            alpha: 1.,
            offset_y: 0.,
            eye_open: 1.,
            retract: 1.,
            done: true,
        },
        motion: i.motion,
        eye_open: 1.,
        width: base,
        ..Capsule::default()
    };
    if i.copy_blink {
        let p = i.copy_ms / 176.;
        if p >= 1. {
            o.copy_done = true
        } else {
            let closed = if p < 0.36 {
                smooth(p / 0.36)
            } else {
                1. - smooth((p - 0.36) / 0.64)
            };
            o.eye_open = 1. - 0.88 * closed;
        }
    }
    if exiting {
        o.life = mori_island_lifecycle(i.lifecycle_ms, true);
        o.width = (diameter + (i.exit_width - diameter) * o.life.retract).clamp(diameter, cap);
    } else {
        // A transfer can restore room for music without a new player event.
        if !i.notice && !i.recording {
            o.motion = match (o.motion, i.music) {
                (OPEN, false) => IDLE,
                (IDLE, true) => OPEN,
                _ => o.motion,
            };
        }
        if o.motion == ARRIVAL {
            let from = i.start_width.clamp(diameter, cap);
            let distance = (full - from).abs() * 96. / i.dpi.max(1.);
            let duration = 180. + (distance * 0.31).min(88.);
            o.gaze = i.start_gaze + (1. - i.start_gaze) * ease_out(i.elapsed / 112.);
            o.width = from + (full - from) * smooth(i.elapsed / duration);
            o.opacity = if i.notice {
                0.5 + 0.5 * smooth(i.elapsed / 88.)
            } else {
                1.
            };
            if i.elapsed >= duration {
                o.motion = OPEN;
                o.settled = true;
            }
        }
        if o.motion == OPEN {
            o.width = full;
            o.gaze = 1.;
            o.opacity = 1.;
        }
        if o.motion == CLOSING {
            let span = i.start_width.clamp(diameter, cap) - base;
            let stretch = if span.abs() > 0.5 { 218. } else { 0. };
            o.width = base + span * (1. - smooth(i.elapsed / 218.));
            if i.retract {
                o.opacity = 1. - smooth(i.elapsed / 185.)
            }
            o.gaze = i.start_gaze * (1. - ease_out((i.elapsed - stretch) / 108.));
            if i.elapsed >= stretch + 108. {
                o.motion = IDLE;
                o.settled = true;
            }
        }
        if o.motion == IDLE {
            o.opacity = 1.;
            o.width = base;
            if i.record_animation {
                let t = (i.record_ms / 240.).clamp(0., 1.);
                let min_controls = base.min(diameter + i.dpi);
                let from = i.record_from.max(min_controls);
                o.width = (from + (base - from) * spring(t)).clamp(min_controls, cap);
                if t >= 1. {
                    o.record_done = true;
                    o.width = base;
                }
            }
        }
        if i.lifecycle == ENTERING {
            o.life = mori_island_lifecycle(i.lifecycle_ms, false)
        }
    }
    o.eye_open *= o.life.eye_open;
    // The current drop target cannot retreat from the stationary cursor.
    if i.drop_hint {
        o.width = i.drop_width.clamp(diameter, cap);
        o.gaze = 0.;
    }
    let pad = if o.life.scale_x > 1. {
        ((o.life.scale_x - 1.) * o.width).ceil() + i.pad
    } else {
        0.
    };
    o.pixel_width = cap.min((o.width + pad).ceil()) as i32;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drag_target_stays_fixed_while_record_and_transfer_retarget() {
        let mut req = CapsuleInput {
            diameter: 36.,
            capacity: 460.,
            base_width: 112.,
            full_width: 298.,
            dpi: 96.,
            start_width: 72.,
            drop_hint: true,
            drop_width: 188.,
            motion: ARRIVAL,
            ..Default::default()
        };
        let mut frame = Capsule::default();
        for ms in [0., 20., 70., 200., 350.] {
            req.elapsed = ms;
            mori_island_capsule(&req, &mut frame);
            assert_eq!(
                (frame.width, frame.pixel_width, frame.gaze),
                (188., 188, 0.)
            );
        }
        assert_eq!(frame.motion, OPEN);
    }
}
