use super::*;

fn location(page: Page) -> Location {
    Location::default().enter(page, Access(WINDOWS), false)
}

#[test]
fn visible_pages_and_routes_agree_for_every_desktop_feature_combination() {
    for mask in 0..4096 {
        let a = Access(WINDOWS | mask);
        let s = Location::default();
        let d = s.desktop(a);
        let pages: Vec<_> = d.order.iter().flatten().copied().collect();
        assert!(pages.contains(&Devices) && pages.last() == Some(&Settings));
        for page in [Todo, Clipboard, Favorites, Disk] {
            assert_eq!(pages.contains(&page), s.select(page, a).is_some());
        }
        assert_eq!(d.selected, Devices);
        assert_eq!(d.library, s.select(Library, a).is_some());
        assert!(s.select(Messages, a).is_none() && s.notify(Messages, a).is_none());
        for page in [Favorites, Disk] {
            assert_eq!(s.notify(page, a), s.select(page, a));
        }
        assert!(s.notify(Devices, a).is_none());
        assert_eq!(
            s.select(a.home(), a).unwrap().page,
            if mask & 1 != 0 { Todo } else { Files }
        );
    }
}

#[test]
fn toolbar_and_keyboard_restore_only_an_available_device_section() {
    let a = Access(WINDOWS | 0xfff);
    let photos = location(Library);
    let tasks = photos.select(Todo, a).unwrap();
    assert_eq!(tasks.select(Devices, a), Some(photos));
    assert_eq!(
        tasks.select(Devices, Access(WINDOWS)),
        Some(location(Files))
    );
    assert!(photos.select(Devices, a).is_none());
    let storage = photos
        .select(Settings, a)
        .unwrap()
        .select(Storage, a)
        .unwrap();
    assert_eq!(storage.back(a), Settings);
    let settings = storage.select(Settings, a).unwrap();
    assert_eq!(settings.back(a), Library);
    assert_eq!(settings.desktop(a).selected, Settings);
}

#[test]
fn mobile_and_desktop_keep_distinct_history() {
    let a = Access(0xfff);
    let todo = Location::default().select(Todo, a).unwrap();
    assert_eq!(todo.select(Library, a).unwrap().back(a), Settings);
    let messages = todo.notify(Messages, a).unwrap();
    assert_eq!(messages.notify(Messages, a).unwrap().back(a), Todo);
    assert!(todo.select(Disk, a).is_none());
    assert!(todo.notify(Disk, a).is_none());
    assert!(todo.select(Devices, a).is_none());
    assert_eq!(Location::unpack(messages.pack()), Some(messages));
}

#[test]
fn pairing_never_hides_saved_data_or_locked_content() {
    let s = Location::default();
    for flag in [0, LOCKED, OFFLINE, HAS_HISTORY, HAS_DEVICES] {
        let a = Access(WINDOWS | CAN_PAIR | flag);
        assert_eq!(s.desktop(a).welcome, flag == 0);
        assert!(!location(Todo).desktop(a).welcome);
    }
    assert_eq!(dispatch(1, WINDOWS, 0x8f88, 99), REJECTED);
    assert_eq!(dispatch(4, 0, 0x8f88, 0), REJECTED);
    assert_eq!(dispatch(3, 0, 0xffff, 0), REJECTED);
}
