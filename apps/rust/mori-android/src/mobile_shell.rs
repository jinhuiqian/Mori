//! Single-frame Android workspace plan. Reuses the existing engine and view
//! tree for app-wide animations; no extra platform view, timer or decoded atlas.
//! Page ordinals 0..8 match MoriWorkspace's Android launch destinations.
use mori_workspace::Page;
const TODO: u32 = Page::Todo as u32;
const CLIPBOARD: u32 = Page::Clipboard as u32;
const LIBRARY: u32 = Page::Library as u32;
const SETUP: u32 = Page::Setup as u32;
const UPDATES: u32 = Page::Updates as u32;
const DIAGNOSTICS: u32 = Page::Diagnostics as u32;
const MESSAGES: u32 = Page::Messages as u32;
const SETTINGS: u32 = Page::Settings as u32;
const FILES: u32 = Page::Files as u32;
const STORAGE: u32 = Page::Storage as u32;

const HAS_TODO: u32 = 1;
const HAS_CLIPBOARD: u32 = 2;
const CAN_PAIR: u32 = 4;
const HAS_DEVICES: u32 = 8;
const LOCKED: u32 = 16;
const OFFLINE: u32 = 32;
const HAS_HISTORY: u32 = 64;
const CAN_MIRROR: u32 = 128;
const CONSENT_NEEDED: u32 = 256;

fn set(mask: &mut u32, bit: u32, value: bool) {
    if value {
        *mask |= 1 << bit;
    }
}

// The small scalar ABI is also safe on 32-bit Android. Never retain Dart
// pointers or allocate JNI objects in the live workspace layout path.
#[no_mangle]
pub extern "C" fn mori_android_shell_v1(
    page: u32,
    content: u32,
    flags: u32,
    width: f64,
    height: f64,
    label: f64,
) -> u32 {
    if !width.is_finite()
        || !height.is_finite()
        || !label.is_finite()
        || width < 0.0
        || height < 0.0
        || label <= 0.0
    {
        return u32::MAX;
    }
    let tabs = flags & (HAS_TODO | HAS_CLIPBOARD);
    let selected = match content {
        FILES => tabs.count_ones(),
        CLIPBOARD if tabs & HAS_CLIPBOARD != 0 => tabs & HAS_TODO,
        _ => 0,
    };
    let welcome = matches!(page, TODO | CLIPBOARD | FILES)
        && flags & (CAN_PAIR | HAS_DEVICES | LOCKED | OFFLINE | HAS_HISTORY) == CAN_PAIR;
    let maintenance = matches!(page, SETUP | STORAGE | DIAGNOSTICS | UPDATES | LIBRARY);
    let settings = maintenance || page == SETTINGS;
    let top = width >= 820.0 || (height < 500.0 && width >= 640.0);
    let section = !settings && !welcome && page != MESSAGES;
    let devices = !welcome && page != MESSAGES && flags & (HAS_DEVICES | CAN_PAIR) != 0;

    let mut plan = tabs | (selected << 2);
    set(&mut plan, 4, welcome);
    set(&mut plan, 5, maintenance);
    set(&mut plan, 6, settings);
    set(&mut plan, 7, top);
    set(&mut plan, 8, width < 820.0 || label > 18.0);
    set(&mut plan, 9, width < 695.0 || label > 22.0);
    set(&mut plan, 10, section && !top && tabs != 0);
    set(&mut plan, 11, section && top && tabs != 0);
    set(&mut plan, 12, devices && !top && !settings);
    set(&mut plan, 13, devices && top);
    set(&mut plan, 14, section && flags & CAN_MIRROR != 0);
    set(&mut plan, 15, !settings && flags & CONSENT_NEEDED != 0);
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_and_device_control_move_together_at_the_safe_area_boundary() {
        let flags = HAS_TODO | HAS_CLIPBOARD | HAS_DEVICES;
        for (width, height, wide) in [
            (639.0, 360.0, false),
            (640.0, 499.9, true),
            (640.0, 500.0, false),
            (819.9, 710.0, false),
            (820.0, 710.0, true),
        ] {
            let layout = mori_android_shell_v1(FILES, FILES, flags, width, height, 14.0);
            assert_eq!(layout & 15, 11);
            assert_eq!(layout >> 10 & 15, if wide { 10 } else { 5 });
        }
    }

    #[test]
    fn locked_or_stored_data_is_never_replaced_by_pairing() {
        for condition in [HAS_DEVICES, LOCKED, OFFLINE, HAS_HISTORY] {
            let layout =
                mori_android_shell_v1(TODO, TODO, CAN_PAIR | condition, 400.0, 800.0, 14.0);
            assert_eq!(layout & 16, 0);
        }
        let empty = mori_android_shell_v1(TODO, TODO, CAN_PAIR | HAS_TODO, 400.0, 800.0, 14.0);
        assert_eq!(empty & 16, 16);
        assert_eq!(empty >> 10, 0);
        let tools = mori_android_shell_v1(
            LIBRARY,
            FILES,
            CAN_PAIR | HAS_TODO | CAN_MIRROR,
            400.0,
            800.0,
            14.0,
        );
        assert_eq!(tools & (32 | 64), 32 | 64);
        assert_eq!(tools >> 10, 0);
    }
}
