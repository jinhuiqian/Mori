//! Pointer intent, click suppression, notice disclosure and recording controls.
//! Coordinates enter this boundary without text, device IDs or clipboard data.

#[repr(C)]
#[derive(Default)]
pub struct Pointer {
    zone: i32,
    x: i32,
    y: i32,
    sampled: bool,
    allowed: bool,
}

#[no_mangle]
pub extern "C" fn mori_island_observe(p: &mut Pointer, zone: i32, x: i32, y: i32) -> bool {
    // Explorer can move a window under a parked cursor.
    p.allowed = p.sampled && ((p.zone == zone && p.allowed) || x != p.x || y != p.y);
    p.sampled = true;
    p.zone = zone;
    p.x = x;
    p.y = y;
    p.allowed
}

#[repr(C)]
#[derive(Default)]
pub struct Hover {
    active: u32,
    candidate: u32,
    dismissed: u32,
    since: u64,
    last: u64,
}

const NONE: u32 = 0;
const TOOLS: u32 = 1;

#[no_mangle]
pub extern "C" fn mori_island_dwell(h: &Hover) -> u64 {
    if h.candidate == NONE {
        return 0;
    }
    let delay = if h.active != NONE {
        85
    } else if h.candidate == TOOLS {
        160
    } else {
        130
    };
    h.since.saturating_add(delay)
}
#[no_mangle]
pub extern "C" fn mori_island_hover(h: &mut Hover, mut face: u32, panel: u32, now: u64) -> u32 {
    if h.dismissed != NONE {
        if face == h.dismissed {
            face = NONE
        } else {
            h.dismissed = NONE
        }
    }
    if face == NONE {
        h.candidate = NONE;
        if panel != NONE {
            h.active = panel;
            h.last = now
        } else if h.active != NONE && now.wrapping_sub(h.last) >= 210 {
            h.active = NONE
        }
    } else {
        h.last = now;
        if face == h.active {
            h.candidate = NONE
        } else if face != h.candidate {
            h.candidate = face;
            h.since = now
        } else if now >= mori_island_dwell(h) {
            h.active = face;
            h.candidate = NONE
        }
    }
    h.active
}

#[no_mangle]
pub extern "C" fn mori_island_hover_close(h: &mut Hover, face: u32) {
    h.dismissed = face;
    if h.active == face {
        h.active = NONE;
    }
    if h.candidate == face {
        h.candidate = NONE;
    }
}
#[no_mangle]
pub extern "C" fn mori_island_hover_open(h: &mut Hover, face: u32, now: u64) {
    h.dismissed = NONE;
    h.candidate = NONE;
    h.active = face;
    h.last = now;
}

#[repr(C)]
#[derive(Default)]
pub struct CodePreview {
    pub(crate) revealed: bool,
    x: i32,
    y: i32,
    deadline: u64,
}
#[no_mangle]
pub extern "C" fn mori_island_code_track(
    state: &mut CodePreview,
    eligible: bool,
    x: i32,
    y: i32,
    threshold: i32,
    now: u64,
) -> bool {
    let before = state.revealed;
    if !eligible {
        *state = CodePreview {
            x,
            y,
            ..CodePreview::default()
        };
    } else if state.deadline != 0 {
        state.revealed = now >= state.deadline;
    } else if x.abs_diff(state.x).max(y.abs_diff(state.y)) >= threshold.max(0) as u32 {
        state.deadline = now.saturating_add(280);
    }
    state.revealed != before
}

#[no_mangle]
pub extern "C" fn mori_island_wheel(current: f32, delta: i32, volume: &mut f32) -> bool {
    if delta == 0 {
        return false;
    }
    let next = (current + 0.05 * delta as f32 / 120.).clamp(0., 1.);
    if next == current {
        return false;
    }
    *volume = next;
    true
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct Button {
    pub(crate) action: u32,
    pub(crate) from_right: i32,
    pub(crate) half_width: i32,
}
// Numeric values correspond to IslandRecordAction in the Win32 adapter.
pub(crate) const PAUSE: u32 = 1;
pub(crate) const SAVE: u32 = 2;
pub(crate) const CANCEL: u32 = 3;
pub(crate) const DISCARD: u32 = 4;
pub(crate) const BACK: u32 = 5;

const fn button(action: u32, from_right: i32, half_width: i32) -> Button {
    Button {
        action,
        from_right,
        half_width,
    }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct Strip {
    pub(crate) width: i32,
    pub(crate) zone_dip: i32,
    pub(crate) face: bool,
    pub(crate) confirm: bool,
    pub(crate) buttons: [Button; 3],
}

#[no_mangle]
pub extern "C" fn mori_island_record_strip(
    strip: &mut Strip,
    space: i32,
    height: i32,
    dpi: i32,
    countdown: bool,
    finishing: bool,
    confirm: bool,
) {
    *strip = Strip::default();
    if space < height || height <= 0 || dpi <= 0 {
        return;
    }
    let px = |dip: i32| ((i64::from(dip) * i64::from(dpi) + 48) / 96).min(i32::MAX as i64) as i32;
    if let Some(zone) = [188, 150, 96, 66]
        .into_iter()
        .find(|width| px(*width) <= space - height)
    {
        strip.zone_dip = zone;
        strip.face = true;
    } else {
        strip.zone_dip = if px(66) <= space { 66 } else { 36 };
    }
    strip.width = (px(strip.zone_dip) + if strip.face { height } else { 0 }).min(space);
    if finishing {
        return;
    }
    if countdown {
        strip.buttons[0] = button(CANCEL, 18, 14)
    } else if confirm {
        // A recording can move from the floating controls to a different
        // taskbar in the middle of confirmation. Keep a safe way back at
        // every width. A second click over the old X must never discard.
        strip.confirm = true;
        if strip.zone_dip >= 96 {
            strip.buttons[0] = button(BACK, 26, 22);
            strip.buttons[1] = button(DISCARD, 71, 22);
        } else {
            strip.buttons[0] = button(BACK, 18, 15);
            if strip.zone_dip >= 66 {
                strip.buttons[1] = button(DISCARD, 49, 15);
            }
        }
    } else if strip.zone_dip >= 96 {
        strip.buttons = [
            button(CANCEL, 18, 14),
            button(SAVE, 47, 14),
            button(PAUSE, 76, 14),
        ];
    } else {
        strip.buttons[0] = button(SAVE, 18, 14);
        if strip.zone_dip >= 66 {
            strip.buttons[1] = button(PAUSE, 48, 14);
        }
    }
}

#[no_mangle]
pub extern "C" fn mori_island_record_target(strip: &Strip, offset: f32, revealed: f32) -> u32 {
    for b in &strip.buttons {
        let edge = (b.from_right + b.half_width) as f32;
        if b.action != 0
            && edge <= revealed + 0.5
            && offset > (b.from_right - b.half_width) as f32
            && offset <= edge
        {
            return b.action;
        }
    }
    0
}

#[test]
fn recording_confirmation_survives_a_narrower_taskbar() {
    for dpi in [96, 120, 144, 192] {
        let px = |d: i32| (d * dpi + 48) / 96;
        for zone in [36, 66, 96, 150, 188] {
            let mut strip = Strip::default();
            mori_island_record_strip(
                &mut strip,
                px(if zone == 36 { 36 } else { zone + 36 }),
                px(36),
                dpi,
                false,
                false,
                true,
            );
            assert!(strip.confirm);
            assert_eq!(strip.zone_dip, zone);
            let target = |x| mori_island_record_target(&strip, x, zone as f32);
            assert_eq!(target(18.), BACK);
            let actions: Vec<_> = (1..=zone).map(|x| target(x as f32)).collect();
            assert!(!actions.iter().any(|h| matches!(*h, PAUSE | SAVE | CANCEL)));
            assert_eq!(actions.contains(&DISCARD), zone >= 66);
            assert_eq!(mori_island_record_target(&strip, 18., 24.), 0);
        }
    }
}

const _: () = {
    assert!(std::mem::size_of::<Strip>() == 48);
    assert!(std::mem::offset_of!(Strip, buttons) == 12);
    assert!(std::mem::size_of::<CodePreview>() == 24);
    assert!(std::mem::offset_of!(CodePreview, deadline) == 16);
    assert!(std::mem::size_of::<Hover>() == 32);
    assert!(std::mem::offset_of!(Hover, since) == 16);
    assert!(std::mem::size_of::<Pointer>() == 16);
};
