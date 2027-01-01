//! Eye expressions and bilingual translation geometry.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct Eyes {
    pub(super) width: f64,
    pub(super) height: f64,
    pub(super) left: f64,
    pub(super) right: f64,
    pub(super) y: f64,
    pub(super) span: f64,
    pub(super) extent: f64,
    pub(super) radius: f64,
    pub(super) stroke: f64,
    pub(super) state: i32,
    pub(super) delay_ms: i32,
}

// Low two bits: resting, looking left, looking right, or smiling.
// Bit 2 tracks the pulse phase independently of the visible expression.
#[no_mangle]
pub extern "C" fn mori_selection_eyes_v1(
    popup: i32,
    current: i32,
    event: i32,
    motion: i32,
) -> Eyes {
    let phase = current & 4;
    let (state, delay_ms) = match event {
        1 => (phase | 3, 0), // badge hover
        2 => {
            // start/local progress
            let normal = if current & 3 == 3 { phase } else { current };
            (normal, if motion != 0 { 360 } else { 0 })
        }
        3 => (if phase == 0 { 4 | 2 } else { 1 }, 0),
        4 if motion != 0 => (phase | 3, 680),
        _ => (phase, 0),
    };
    let look = state & 3;
    let (width, height, left, right, y, span, extent, radius, stroke) = match (popup != 0, look) {
        (false, 3) => (22.0, 16.0, 3.2, 12.8, 9.8, 6.0, 5.0, 0.0, 2.15),
        (false, _) => (22.0, 16.0, 4.0, 13.7, 3.8, 3.7, 7.2, 1.85, 0.0),
        (true, 3) => (18.0, 12.0, 2.6, 10.6, 7.6, 4.8, 3.6, 0.0, 1.9),
        (true, side) => {
            let (l, r) = match side {
                1 => (2.4, 10.8),
                2 => (4.4, 12.8),
                _ => (3.3, 11.7),
            };
            (18.0, 12.0, l, r, 3.0, 3.0, 6.0, 1.5, 0.0)
        }
    };
    Eyes {
        width,
        height,
        left,
        right,
        y,
        span,
        extent,
        radius,
        stroke,
        state,
        delay_ms,
    }
}

#[repr(C)]
pub struct Popup {
    pub(super) width: f64,
    pub(super) source_height: f64,
    pub(super) flags: i32,
}

/// Decide the compact, expanded and paired views after measuring
/// the uncollapsed source. Explicit sources and providers stay in the host.
#[no_mangle]
pub extern "C" fn mori_translation_view_v1(length: i32, expanded: i32, paired: i32) -> Popup {
    let width = if length <= 32 {
        388.0
    } else if length <= 160 {
        428.0
    } else {
        504.0
    };
    let compare = expanded != 0 && paired != 0;
    let plain = expanded != 0 && !compare;
    let flags =
        (plain as i32) | ((compare as i32) << 1) | (((paired != 0 && !compare) as i32) << 2);
    Popup {
        width,
        source_height: if plain { 108.0 } else { 36.0 },
        flags,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_setting_controls_pulse_and_result_smile() {
        let start = mori_selection_eyes_v1(1, 0, 2, 1);
        assert_eq!(start.delay_ms, 360);
        let pulse = mori_selection_eyes_v1(1, start.state, 3, 1);
        assert_eq!(pulse.left, 4.4);
        let smile = mori_selection_eyes_v1(1, pulse.state, 4, 1);
        assert_eq!(smile.delay_ms, 680);
        let rest = mori_selection_eyes_v1(1, smile.state, 0, 1);
        assert_eq!(rest.left, 3.3);
        assert_eq!(mori_selection_eyes_v1(1, rest.state, 3, 1).left, 2.4);
        assert_eq!(mori_selection_eyes_v1(1, 0, 2, 0).delay_ms, 0);
        assert_eq!(mori_selection_eyes_v1(1, 0, 4, 0).stroke, 0.0);
    }

    #[test]
    fn popup_scale_and_bilingual_source_are_distinct() {
        assert_eq!(mori_translation_view_v1(32, 0, 0).width, 388.0);
        assert_eq!(mori_translation_view_v1(33, 0, 0).width, 428.0);
        assert_eq!(mori_translation_view_v1(160, 1, 0).source_height, 108.0);
        assert_eq!(mori_translation_view_v1(161, 0, 1).width, 504.0);
        assert_eq!(mori_translation_view_v1(12, 0, 1).flags, 4);
        assert_eq!(mori_translation_view_v1(12, 1, 1).flags, 2);
    }
}
