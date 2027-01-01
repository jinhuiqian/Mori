//! Off-screen equivalents of the pre-migration Visual.cpp cases.
use super::*;
use crate::desktop::*;
use crate::devices::{endpoints::Endpoint as Output, Device as Accessory};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

pub(in crate::devices) fn read_only_panel(data: Arc<Status>) {
    let mut center = ControlCenter::default();
    center.data = data;
    frame("island-connected.png", &center);
}

fn frame(name: &str, center: &ControlCenter) {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Graphics::{Gdi::*, GdiPlus::*};
    let Some(dir) = std::env::var_os("MORI_DESKTOP_TEST_FRAMES") else {
        return;
    };
    let h = center.height();
    let mut v = View::new().unwrap();
    let m = Model {
        track: &Track::default(),
        recording: None,
        count: 0,
        done: 0,
        overdue: false,
        hot: Hit::None,
        pressed: Hit::None,
        motion: false,
        panel: Panel::Computer,
        lyrics: false,
        notice: "",
        devices: Some(center),
        transfer: None,
    };
    let (dc, [x, y, width, height]) = v
        .panel(&m, [113, h, 343, h + 36], [0, 0, 456, h], 96, 1.)
        .unwrap();
    assert!(x <= 0 && y <= 0 && x + width >= 456 && y + height >= h);
    let file = std::path::PathBuf::from(dir).join(name);
    let mut path = wide(file.to_str().unwrap());
    path.push(0);
    // The View owns the top-down BGRA DIB and GDI+ until encoding returns.
    unsafe {
        GdiFlush();
        let mut bmp: BITMAP = std::mem::zeroed();
        assert_ne!(
            GetObjectW(
                GetCurrentObject(dc, OBJ_BITMAP as u32),
                std::mem::size_of::<BITMAP>() as i32,
                (&mut bmp as *mut BITMAP).cast()
            ),
            0
        );
        assert!(!bmp.bmBits.is_null() && bmp.bmWidthBytes == width * 4 && bmp.bmHeight == height);
        let mut image = null_mut();
        let begin = bmp.bmBits.cast::<u8>().add(((-y * width - x) * 4) as usize);
        assert_eq!(
            GdipCreateBitmapFromScan0(456, h, width * 4, 0xe200b, begin, &mut image),
            0
        );
        let png = windows_sys::core::GUID::from_u128(0x557cf406_1a04_11d3_9a73_0000f81ef32e);
        let result = GdipSaveImageToFile(image.cast(), path.as_ptr(), &png, null());
        GdipDisposeImage(image.cast());
        assert_eq!(result, 0);
    }
}
#[test]
fn pending_accessory_keeps_the_chosen_name_until_windows_confirms() {
    use crate::devices::job::{DISCONNECT, PAIR, REMOVE};
    let mut center = ControlCenter::default();
    center.active = true;
    let sample = Accessory {
        id: wide("id1"),
        name: wide("Studio Buds"),
        kind: 1,
        classic: 31,
        battery: 76,
        paired: true,
        connected: true,
        ..Default::default()
    };
    let pending = Accessory {
        id: wide("id2"),
        name: wide("蓝牙耳机"),
        kind: 1,
        classic: 32,
        nearby: true,
        battery: -1,
        ..Default::default()
    };
    let mut data = Status {
        bluetooth: 1,
        radio_ready: true,
        audio_ready: true,
        devices: vec![sample.clone()],
        ..Default::default()
    };
    data.speakers.push(Output {
        id: wide("sink"),
        name: wide("Studio Buds"),
        selected: true,
        secondary: false,
    });
    data.microphones.push(Output {
        id: wide("mic"),
        name: wide("麦克风阵列"),
        selected: true,
        secondary: false,
    });
    center.accept(Arc::new(data.clone()));
    let mut unplug = data.clone();
    unplug.pending_device(&sample, DISCONNECT);
    assert!(unplug.devices[0].connected && unplug.devices[0].battery == 76);
    center.accept(Arc::new(unplug));
    assert_eq!(center.hit(260., 71., 456.), Hit::None);
    frame("island-bluetooth-busy.png", &center);
    center.accept(Arc::new(data.clone()));
    center.apply(center.serial, ControlHit::Search);
    let mut found = data.clone();
    found.scanning = true;
    found.devices.push(pending.clone());
    center.accept(Arc::new(found.clone()));
    assert!(center.discover);
    let height = center.height();
    let original = center.serial;
    assert_eq!(
        center.hit(260., 71., 456.),
        Hit::Control(original, ControlHit::Link(1))
    );
    let results = found.clone();
    found.pending_device(&pending, PAIR);
    center.accept(Arc::new(found));
    assert!(center.discover && center.pairing_new());
    assert_eq!(center.height(), height);
    assert_ne!(original, center.serial);
    assert!(center.pairing_in_progress());
    assert!(center.pairing_feedback());
    assert!(center
        .accessible_buttons(456.)
        .iter()
        .all(|v| !matches!(v.hit, Hit::Exit | Hit::Control(_, ControlHit::Link(_)))));
    // Immediate rejection must not navigate away, even if the next
    // worker tick is already the final result. A retry has a fresh token.
    let mut rejected = results.clone();
    rejected.note = wide("设备拒绝了配对");
    center.accept(Arc::new(rejected));
    assert!(center.discover && !center.pairing_new() && center.pairing_feedback());
    assert_eq!(center.height(), height);
    assert_eq!(
        center.hit(260., 71., 456.),
        Hit::Control(center.serial, ControlHit::Link(1))
    );
    frame("island-pair-retry.png", &center);
    let mut interrupted = data.clone();
    interrupted.search_end = Some(SearchEnd::Interrupted);
    center.accept(Arc::new(interrupted));
    assert!(center.discover && center.retry_search());
    assert_eq!(center.search_label(), "重新查找");
    center.apply(center.serial, ControlHit::Search);
    assert!(center.discover && !center.retry_search());
    center.accept(Arc::new(results.clone()));
    let mut multi = results;
    multi.devices.push(Accessory {
        id: wide("id3"),
        name: wide("蓝牙手柄"),
        classic: 33,
        ..pending.clone()
    });
    multi.pending_device(&pending, PAIR);
    center.accept(Arc::new(multi));
    assert_eq!(center.total(), 2);
    assert_eq!(center.hit(260., 71., 456.), Hit::None);
    // Late Windows refreshes may lack a scanner flag and the unpaired row.
    let mut delayed = data.clone();
    delayed.pending_device(&pending, PAIR);
    center.accept(Arc::new(delayed));
    assert!(center.discover);
    assert_eq!(center.height(), height);
    let chosen = center.accessories().next().unwrap().1;
    assert_eq!(chosen.id, pending.id);
    assert_eq!(chosen.action, 6);
    assert!(!chosen.connected && !chosen.paired);
    frame("island-pairing.png", &center);
    let mut compare = (*center.data).clone();
    compare.verify_pin = Some(42);
    compare.note = wide("核对配对码  002145");
    let stale = center.serial;
    center.accept(Arc::new(compare));
    assert_ne!(center.serial, stale);
    let grid = Geometry::new(456., center.height() as f32);
    let hit = |b: R| center.hit(b.mid().0, b.mid().1, 456.);
    assert_eq!(hit(grid.confirm(0)), Hit::Control(center.serial, ControlHit::Verify(true)));
    assert_eq!(hit(grid.cancel(0)), Hit::Control(center.serial, ControlHit::Verify(false)));
    frame("island-compare.png", &center);
    let mut connecting = (*center.data).clone();
    connecting.verify_pin = None;
    connecting.connecting_after_pair(&pending);
    center.accept(Arc::new(connecting));
    assert!(center.pairing_feedback());
    assert!(center.pairing_in_progress());
    assert_eq!(center.accessories().next().unwrap().1.action, 8);
    assert_eq!(center.hit(260., 71., 456.), Hit::None);
    frame("island-linking.png", &center);
    let mut done = data.clone();
    done.note = wide("已配对，尚未连接");
    done.search_end = Some(SearchEnd::Paired);
    center.accept(Arc::new(done));
    assert!(!center.discover);
    assert!(center.pairing_feedback());
    assert!(!center.pairing_in_progress());
    center.accept(Arc::new(data.clone()));
    assert!(!center.pairing_feedback());
    assert_eq!(center.total(), 1);
    assert_eq!(
        center.hit(260., 71., 456.),
        Hit::Control(center.serial, ControlHit::Link(0))
    );
    data.pending_device(&sample, REMOVE);
    assert!(data.devices[0].paired && data.devices[0].action == 7);
}
#[test]
fn updates_preserve_the_pressed_target_but_reject_a_changed_command() {
    let mut c = ControlCenter::default();
    c.active = true;
    let mut s = Status::default();
    s.bluetooth = 1;
    s.radio_ready = true;
    s.devices.push(Accessory {
        id: wide("buds"),
        name: wide("耳机"),
        paired: true,
        connected: true,
        kind: 1,
        classic: 123,
        battery: 98,
        ..Default::default()
    });
    s.speakers.push(Output {
        name: wide("Speaker"),
        id: wide("s"),
        selected: true,
        secondary: false,
    });
    c.accept(Arc::new(s.clone()));
    let pressed = c.serial;
    s.devices[0].battery = 97;
    s.microphones = s.speakers.clone();
    c.accept(Arc::new(s.clone()));
    assert_eq!(pressed, c.serial);
    c.apply(pressed, ControlHit::Remove(0));
    assert!(c.confirm.is_some());
    let confirm = c.serial;
    s.devices[0].id = wide("different");
    c.accept(Arc::new(s.clone()));
    assert!(c.confirm.is_none());
    assert_ne!(confirm, c.serial);
    c.apply(c.serial, ControlHit::Audio(true));
    let mic = c.serial;
    s.devices[0].action = 2;
    s.speakers.clear();
    c.accept(Arc::new(s.clone()));
    assert_eq!(mic, c.serial);
    s.microphones.clear();
    c.accept(Arc::new(s));
    assert_ne!(c.serial, mic);
    c.apply(mic, ControlHit::Endpoint(0));
    assert_eq!(c.picker, Some(true));
    assert!(c.back());
    assert_eq!(c.hit(200., 80., 456.), Hit::None);
}
#[test]
fn device_scroll_rail_does_not_submit_the_adjacent_connection_or_menu() {
    let mut c = ControlCenter::default();
    c.active = true;
    let mut s = Status::default();
    s.bluetooth = 1;
    s.radio_ready = true;
    s.devices = (1..=16)
        .map(|i| Accessory {
            id: vec![i],
            name: wide(&format!("办公室耳机 {i:02}")),
            kind: 1,
            paired: true,
            classic: i as u64,
            ..Default::default()
        })
        .collect();
    c.accept(Arc::new(s.clone()));
    c.fit(456, FIXED + PITCH * 4);
    assert_eq!(
        c.hit(449., 62., 456.),
        Hit::Control(c.serial, ControlHit::Scroll)
    );
    assert_eq!(
        c.hit(425., 62., 456.),
        Hit::Control(c.serial, ControlHit::Remove(0))
    );
    assert!(!c.wheel_at(-120, 18.));
    assert!(!c.wheel_at(-120, c.height() as f32 - 44.));
    let serial = c.serial;
    assert!(c.start_scroll(serial, 61.));
    assert!(c.drag_scroll(500.));
    assert_eq!(c.offset, 12);
    assert!(!c.wheel_at(120, 70.));
    assert!(c.drag_scroll(150.));
    frame("island-accessory-drag.png", &c);
    assert!(c.offset > 0 && c.offset < 12);
    c.apply(serial, ControlHit::Remove(0));
    assert!(c.confirm.is_none());
    s.devices[0].paired = false;
    c.accept(Arc::new(s));
    let kept = c.offset;
    assert!(!c.drag_scroll(60.));
    assert_eq!(c.offset, kept);
    assert!(c.start_scroll(c.serial, 50.));
    assert_eq!(c.offset, 0);
    c.end_scroll();
    assert!(!c.drag_scroll(500.));
    assert_eq!(c.offset, 0);
}
#[test]
fn device_scroll_tracks_the_reading_position_and_reopen_reserves_rows_only() {
    let mut c = ControlCenter::default();
    c.active = true;
    let mut s = Status::default();
    s.bluetooth = 1;
    s.radio_ready = true;
    s.devices = (1u16..=5)
        .map(|i| Accessory {
            id: vec![i],
            name: vec![i],
            kind: 1,
            paired: true,
            classic: i as u64,
            ..Default::default()
        })
        .collect();
    c.accept(Arc::new(s.clone()));
    c.fit(456, FIXED + PITCH * 2);
    let key = c.paint_key();
    assert!(!c.wheel_delta(120));
    for _ in 0..3 {
        assert!(!c.wheel_delta(-30));
    }
    assert_eq!(c.paint_key(), key);
    assert!(c.wheel_delta(-30));
    assert_eq!(c.offset, 1);
    s.devices[4].connected = true;
    c.accept(Arc::new(s));
    assert_eq!(c.offset, 2);
    assert_eq!(c.accessories().nth(c.offset).unwrap().1.id, vec![2]);
    assert!(c.wheel_delta(240));
    assert_eq!(c.offset, 0);
    c.hide();
    assert!(c.data.devices.is_empty());
    c.active = true;
    c.accept(Arc::new(Status {
        audio_ready: true,
        ..Default::default()
    }));
    assert_eq!(c.height(), FIXED + 2 * PITCH);
    assert_eq!(c.hit(190., 80., 456.), Hit::None);
    c.accept(Arc::new(Status {
        audio_ready: true,
        radio_ready: true,
        ..Default::default()
    }));
    assert_eq!(c.height(), FIXED + PITCH);
}
#[test]
fn audio_picker_reveals_the_current_selection_and_keeps_a_reading_anchor() {
    let mut c = ControlCenter::default();
    c.active = true;
    c.fit(456, FIXED + 3 * PITCH);
    let endpoint = |n: u8| Output {
        id: vec![n as u16],
        name: wide(&format!("耳机 {n}")),
        selected: n == 8,
        secondary: false,
    };
    let s = Arc::make_mut(&mut c.data);
    s.bluetooth = 1;
    s.speakers = (1..=9).map(endpoint).collect();
    c.apply(c.serial, ControlHit::Audio(false));
    assert!(c.offset <= 7 && c.offset + 3 > 7);
    assert_ne!(c.hit(410., 24., 456.), Hit::Exit);
    c.wheel(1);
    let top = c.sound(false)[c.offset].id.clone();
    let mut changed = (*c.data).clone();
    changed.speakers.insert(0, endpoint(11));
    c.accept(Arc::new(changed));
    assert_eq!(c.sound(false)[c.offset].id, top);
    c.back();
    assert_eq!(c.hit(410., 24., 456.), Hit::Exit);
}
#[test]
fn change_endpoint_waits_for_its_direction_and_survives_unplug() {
    let mut c = ControlCenter::default();
    c.active = true;
    let mut s = Status::default();
    s.audio_ready = true;
    let row = |id: &str, name: &str, selected| Output {
        id: wide(id),
        name: wide(name),
        selected,
        secondary: false,
    };
    s.speakers = vec![
        row("usb-2", "扬声器 (同款音箱)", true),
        row("usb-1", "扬声器 (同款音箱)", false),
        row("bt", "耳机 (蓝牙耳机)", false),
    ];
    s.microphones = vec![row("usb", "麦克风 (同款音箱)", true)];
    super::super::endpoints::display_names(&mut s.speakers);
    super::super::endpoints::display_names(&mut s.microphones);
    c.accept(Arc::new(s.clone()));
    assert_eq!(c.caption(false), wide("2 · 同款音箱"));
    assert_eq!(s.speakers[1].name, wide("1 · 同款音箱"));
    assert_eq!(s.speakers[2].name, wide("蓝牙耳机"));
    c.apply(c.serial, ControlHit::Audio(false));
    c.choosing = Some((false, 9));
    assert_eq!(c.hit(205., 80., 456.), Hit::None);
    c.apply(c.serial, ControlHit::Audio(true));
    assert_eq!(c.choosing, Some((false, 9)));
    assert_eq!(c.picker, Some(false));
    s.confirm_audio(&[None, Some(wide("usb"))], [0, 9], 0);
    c.accept(Arc::new(s.clone()));
    assert_eq!(c.choosing, Some((false, 9)));
    s.confirm_audio(&[Some(wide("usb-2")), None], [8, 0], 0);
    c.accept(Arc::new(s.clone()));
    assert!(c.choosing.is_some());
    frame("island-audio-wait.png", &c);
    s.speakers.pop();
    s.confirm_audio(&[Some(wide("bt")), None], [9, 0], 0);
    c.accept(Arc::new(s.clone()));
    assert_eq!(c.picker, Some(false));
    assert!(c.choice_error.is_some() && c.choosing.is_none());
    frame("island-audio-retry.png", &c);
    c.choosing = Some((false, 10));
    c.choice_error = None;
    s.speakers[0].selected = false;
    s.speakers[1].selected = true;
    s.confirm_audio(&[Some(wide("usb-1")), None], [10, 0], 0);
    c.accept(Arc::new(s.clone()));
    assert!(c.picker.is_none() && c.choosing.is_none());
    assert_eq!(c.caption(false), wide("1 · 同款音箱"));
    let mut mixed = vec![
        row("abc", "耳机 (组合设备)", false),
        row("def", "扬声器 (组合设备)", true),
    ];
    super::super::endpoints::display_names(&mut mixed);
    assert_eq!(mixed[0].name, wide("耳机 (组合设备)"));
    assert_eq!(mixed[1].name, wide("扬声器 (组合设备)"));
}

#[test]
fn status_surface_uses_rows_not_device_count() {
    let mut c = ControlCenter::default();
    c.active = true;
    let sample = |name: &str, battery: i32| Accessory {
        name: wide(name),
        battery,
        connected: true,
        ..Default::default()
    };
    let endpoint = |name: &str, selected, secondary| Output {
        name: wide(name),
        id: wide(name),
        selected,
        secondary,
    };
    let d = Arc::make_mut(&mut c.data);
    d.bluetooth = 1;
    d.audio_ready = true;
    d.devices = vec![
        Accessory {
            kind: 1,
            paired: true,
            id: wide("headset"),
            classic: 1,
            ..sample("Studio Buds", 86)
        },
        Accessory {
            kind: 3,
            id: wide("mouse"),
            ..sample("Basilisk X", 18)
        },
        Accessory {
            kind: 2,
            paired: true,
            id: wide("pad"),
            classic: 2,
            connected: false,
            ..sample("Xbox Wireless Controller", -1)
        },
    ];
    d.speakers = vec![
        endpoint("扬声器 (Realtek Audio)", false, false),
        endpoint("Studio Buds", true, false),
        endpoint("显示器 (NVIDIA High Definition Audio)", false, false),
    ];
    d.microphones = vec![endpoint("麦克风阵列", true, false)];
    assert_eq!(c.height(), FIXED + 3 * PITCH);
    frame("island-tools.png", &c);
    let mouse = &mut Arc::make_mut(&mut c.data).devices[1];
    mouse.battery = -1;
    mouse.connected = false;
    mouse.name = wide("G502 X LS");
    frame("island-power-missing.png", &c);
    let mouse = &mut Arc::make_mut(&mut c.data).devices[1];
    mouse.battery = 18;
    mouse.connected = true;
    mouse.name = wide("Basilisk X");
    c.apply(c.serial, ControlHit::Remove(0));
    frame("island-remove.png", &c);
    let pressed = c.serial;
    assert_eq!(
        c.hit(70., 160., 456.),
        Hit::Control(pressed, ControlHit::Link(2))
    );
    assert_eq!(
        c.hit(423., 160., 456.),
        Hit::Control(pressed, ControlHit::Remove(2))
    );
    c.apply(pressed, ControlHit::Remove(2));
    assert_eq!(c.confirm.as_deref(), Some(wide("pad").as_slice()));
    c.apply(pressed, ControlHit::Confirm(0));
    assert_eq!(c.confirm.as_deref(), Some(wide("pad").as_slice()));
    c.apply(c.serial, ControlHit::Link(0));
    assert!(c.confirm.is_none());
    c.apply(c.serial, ControlHit::Search);
    assert!(c.discover);
    Arc::make_mut(&mut c.data).devices.push(Accessory {
        nearby: true,
        name: wide("蓝牙耳机"),
        id: wide("new"),
        battery: -1,
        ..Default::default()
    });
    assert_eq!(
        c.hit(200., 80., 456.),
        Hit::Control(c.serial, ControlHit::Link(3))
    );
    frame("island-new-devices.png", &c);
    assert!(c.back() && !c.discover);
    c.fit(340, 694);
    assert_eq!(c.height(), FIXED + 3 * PITCH);
    for button in c.accessible_buttons(340.) {
        let [x, y, w, h] = button.bounds;
        assert_eq!(c.hit(x + w * 0.5, y + h * 0.5, 340.), button.hit);
    }
    c.fit(456, 694);
    c.apply(c.serial, ControlHit::Audio(false));
    frame("island-endpoints.png", &c);
    let d = Arc::make_mut(&mut c.data);
    d.speakers = vec![
        endpoint(
            "Studio Wireless Conference Headphones · Room 308 · Hands-Free",
            true,
            false,
        ),
        endpoint(
            "Studio Wireless Conference Headphones · Room 308 · Stereo",
            false,
            false,
        ),
    ];
    frame("island-endpoint-names.png", &c);
    let d = Arc::make_mut(&mut c.data);
    d.speakers = vec![
        endpoint("扬声器 (EDIFIER Halo Soundbar)", true, false),
        endpoint("R27qe (NVIDIA High Definition Audio)", false, true),
        endpoint("扬声器 (ToDesk Virtual Audio)", false, true),
        endpoint("扬声器 (网易虚拟音频设备)", false, true),
    ];
    d.microphones = vec![endpoint("麦克风 (EDIFIER Halo Soundbar)", true, false)];
    super::super::endpoints::display_names(&mut d.speakers);
    super::super::endpoints::display_names(&mut d.microphones);
    assert_eq!(c.caption(false), wide("EDIFIER Halo Soundbar"));
    assert_eq!(c.choices().collect::<Vec<_>>(), vec![Some(0), None]);
    frame("island-audio-primary.png", &c);
    c.apply(c.serial, ControlHit::Secondary);
    assert_eq!(c.height(), FIXED + 5 * PITCH);
    frame("island-audio-all.png", &c);
    assert!(c.back());
    let one = Geometry::new(456., c.height() as f32).audio(true).mid();
    assert_eq!(c.hit(one.0, one.1, 456.), Hit::None);
    c.apply(c.serial, ControlHit::Audio(true));
    frame("island-mic.png", &c);
    assert!(c.picker.is_none());
    let d = Arc::make_mut(&mut c.data);
    d.devices[0].kind = 3;
    d.devices.truncate(1);
    assert_eq!(c.height(), FIXED + PITCH);
    assert_eq!(
        c.device_label(&c.data.devices[0]),
        wide("Studio Buds · 2.4G")
    );
    let d = Arc::make_mut(&mut c.data);
    d.devices = vec![
        Accessory {
            paired: true,
            kind: 1,
            id: wide("b"),
            classic: 1,
            ..sample("耳机", 92)
        },
        Accessory {
            paired: true,
            kind: 1,
            id: wide("a"),
            classic: 2,
            ..sample("耳机", 39)
        },
    ];
    assert_eq!(c.device_label(&c.data.devices[0]), wide("2 · 耳机"));
    assert_eq!(c.device_label(&c.data.devices[1]), wide("1 · 耳机"));
    c.fit(456, 245);
    c.wheel(-1);
    assert_eq!(
        c.hit(91., 80., 456.),
        Hit::Control(c.serial, ControlHit::Link(1))
    );
}
