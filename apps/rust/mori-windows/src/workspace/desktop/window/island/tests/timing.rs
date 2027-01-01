//! Optional Windows acceptance probe. Only runs on its own non-input desktop.
//! Use a release build, a disposable profile and a simulated non-Explorer bar.
use super::*;
use std::time::Instant;
use windows_sys::Win32::System::StationsAndDesktops::*;

unsafe fn pump(h: &Host, ms: u64, pages: bool) -> Vec<(f64, f32)> {
    let start = Instant::now();
    let mut samples = Vec::with_capacity(100);
    let frame_state = || {
        let s = h.island.borrow();
        (
            s.animation.amount,
            s.animation.change.as_ref().map(|c| c.visible()),
        )
    };
    let mut progress = frame_state();
    loop {
        let left = Duration::from_millis(ms).saturating_sub(start.elapsed());
        if left.is_zero() {
            break;
        }
        let mut msg = zeroed();
        if PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) == 0 {
            MsgWaitForMultipleObjectsEx(
                0,
                null(),
                left.as_millis().max(1) as u32,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            );
            continue;
        }
        assert_ne!(msg.message, WM_QUIT);
        let frame = msg.hwnd == h.hwnd
            && msg.message == WM_PAINT
            && GetUpdateRect(h.hwnd, null_mut(), 0) != 0;
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
        let at = start.elapsed().as_secs_f64() * 1000.;
        let next = frame_state();
        if if pages { frame } else { next != progress } {
            samples.push((at, next.0));
            progress = next;
        }
    }
    samples
}
fn record(label: &str, cycle: usize, samples: Vec<(f64, f32)>) {
    assert!(samples.len() >= 2, "no animation: {label}");
    for (ms, amount) in samples {
        println!("tick,{label},{cycle},{ms:.3},{amount:.5}");
    }
}
unsafe fn run_fixture() {
    let path = std::env::temp_dir().join(format!("mori-motion-{}", draft::id().unwrap()));
    let win = create(path.clone()).unwrap();
    let h = &win.0;
    let bar = CreateWindowExW(
        WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
        windows_sys::core::w!("STATIC"),
        null(),
        WS_POPUP | WS_VISIBLE,
        50,
        620,
        950,
        40,
        null_mut(),
        null_mut(),
        GetModuleHandleW(null()),
        null(),
    );
    assert!(!bar.is_null());
    SetWindowPos(
        h.hwnd,
        null_mut(),
        0,
        0,
        1100,
        740,
        SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOZORDER,
    );
    pump(h, 350, false);
    assert!(h.app.borrow().loaded);
    h.app.borrow_mut().motion = true;
    let brightness = std::env::var_os("MORI_TEST_BRIGHTNESS_PREVIEW");
    let island_only = std::env::var_os("MORI_TEST_ISLAND_ONLY").is_some();
    for n in 0..if island_only || brightness.is_some() {
        0
    } else {
        4
    } {
        let page = if n % 2 == 0 {
            Page::Clipboard
        } else {
            Page::Todo
        };
        h.select(Action::Page(page));
        InvalidateRect(h.hwnd, null(), 0);
        let frames = pump(h, 310, true);
        assert_eq!(h.app.borrow().route.page, page);
        assert!(!h.paint_failed.get());
        record("page", n, frames);
    }
    ShowWindow(h.hwnd, SW_HIDE);
    {
        let mut s = h.island.borrow_mut();
        s.source = Some(source::Source::fixture());
        s.slot = Some(dock::Slot {
            bar: bar as usize,
            left: 50,
            top: 620,
            width: 810,
            height: 40,
            dpi: 96,
        });
        s.track = Track {
            id: 1,
            title: "傍晚的车站".into(),
            artist: "Mori".into(),
            playing: true,
            elapsed: 76000,
            length: 225000,
            rate: 1.,
            toggle: true,
            ..Track::default()
        };
        s.sampled = millis();
    }
    if std::env::var_os("MORI_TEST_PANEL_WALLPAPER").is_some() {
        assert!(mori_island::panel::BackgroundSetting::save(&path, 1, &[]));
        h.app.borrow_mut().preferences.run.wallpaper =
            mori_island::panel::BackgroundSetting::read(&path);
    }
    h.island_tick();
    pump(h, 140, false);
    assert!(h.island.borrow().face.is_some());
    if let Some(file) = brightness {
        preview_brightness(h, file.into());
        h.stop_island();
        DestroyWindow(bar);
        drop(win);
        std::fs::remove_dir_all(path).unwrap();
        return;
    }
    // No wallpaper, open board or mouse event may be required to deliver
    // the next tick of an independent media width transition.
    let (before, anchor) = {
        let mut s = h.island.borrow_mut();
        s.track.title = "窄".into();
        s.dirty = true;
        (s.layout.w, s.anchor[2])
    };
    h.island_tick();
    pump(h, 100, false);
    let middle = h.island.borrow().layout.w;
    pump(h, 210, false);
    let after = h.island.borrow().layout.w;
    assert!(
        before > middle && middle > after,
        "media edge stuck {before} {middle} {after}"
    );
    assert_eq!(h.island.borrow().anchor[2], anchor);
    {
        let mut s = h.island.borrow_mut();
        s.track.title = "傍晚的车站".into();
        s.dirty = true;
    }
    h.island_tick();
    pump(h, 310, false);
    assert_eq!(h.island.borrow().layout.w, before);
    for (panel, label) in [
        (Panel::Player, "player"),
        (Panel::Todo, "todo"),
        (Panel::Shelf, "shelf"),
    ] {
        for n in 0..if island_only { 1 } else { 3 } {
            for open in [true, false] {
                let dest = if open { panel } else { Panel::Closed };
                {
                    let mut s = h.island.borrow_mut();
                    // Make the motion independent of the real system pointer.
                    s.animation.folded = true;
                    s.animation.to(dest, millis());
                    s.dirty = true;
                }
                h.island_tick();
                let samples = pump(h, if open { 380 } else { 310 }, false);
                let s = h.island.borrow();
                assert_eq!(s.animation.panel, dest);
                assert!(!s.animation.moving());
                assert_eq!(s.popup.is_some(), open);
                if !open {
                    assert!(!s.wallpaper.playing());
                }
                if h.app.borrow().preferences.run.wallpaper.kind != 0 && open {
                    assert!(s.wallpaper.loaded());
                }
                if panel != Panel::Player {
                    assert_eq!(s.board.is_some(), open);
                    if open {
                        assert!(s.board.as_ref().unwrap().backed(s.anchor, s.area, 96));
                        assert!(
                            s.board.as_ref().unwrap().covers(s.area),
                            "interactive child did not take over"
                        );
                    }
                }
                record(
                    &format!("{label}-{}", if open { "open" } else { "close" }),
                    n,
                    samples,
                );
            }
        }
    }
    // A continuous pass across the strip keeps the same popup even when
    // different panels have different preferred sizes.
    let mut popup = None;
    for (cycle, dest) in [
        Panel::Player,
        Panel::Shelf,
        Panel::Todo,
        Panel::Computer,
        Panel::Player,
    ]
    .into_iter()
    .enumerate()
    {
        {
            let mut s = h.island.borrow_mut();
            s.animation.folded = true;
            s.animation.to(dest, millis());
            s.dirty = true;
        }
        h.island_tick();
        {
            let s = h.island.borrow();
            assert!(!s.animation.interactive(dest));
            assert!(s.animation.moving());
            let w = s.popup.as_ref().unwrap().w;
            assert_eq!(*popup.get_or_insert(w), w);
        }
        let samples = pump(h, 370, false);
        record(&format!("switch-{dest:?}"), cycle, samples);
        let s = h.island.borrow();
        assert!(s.animation.interactive(dest));
        assert_eq!(s.popup.as_ref().unwrap().w, popup.unwrap());
    }
    // The reduced-motion path jumps directly to 100%, sometimes before
    // the first worker reply. It must still stage the right backing.
    h.app.borrow_mut().motion = false;
    for dest in [Panel::Todo, Panel::Shelf, Panel::Todo] {
        {
            let mut s = h.island.borrow_mut();
            s.animation.to(dest, millis());
            s.dirty = true;
        }
        h.island_tick();
        pump(h, 240, false);
        h.island.borrow_mut().dirty = true;
        h.island_tick();
        let s = h.island.borrow();
        let b = s.board.as_ref().unwrap();
        assert_eq!(b.panel(), dest);
        assert!(b.covers(s.area) && b.backed(s.anchor, s.area, 96));
    }
    println!("all handoffs completed on one popup");
    h.stop_island();
    DestroyWindow(bar);
    drop(win);
    println!("isolated windows released");
    std::fs::remove_dir_all(path).unwrap();
}
// Run just the slider path against the taskbar fixture, without taking
// control of the interactive desktop, media session or the active profile.
unsafe fn preview_brightness(h: &Host, file: PathBuf) {
    h.select(Action::Page(Page::Settings));
    h.app
        .borrow_mut()
        .request(Command::Preference(settings::Change::Wallpaper(
            3,
            Some(file),
        )));
    let deadline = Instant::now() + Duration::from_secs(5);
    while h.app.borrow().busy {
        assert!(Instant::now() < deadline);
        pump(h, 20, false);
    }
    assert!(h.app.borrow().error.is_none());
    pump(h, 220, false);
    assert!(h.paint());
    let hit = h
        .app
        .borrow()
        .controls
        .areas
        .iter()
        .find(|(a, _)| *a == Action::Setting(settings::Button::Brightness))
        .unwrap()
        .1;
    let mouse = |message, t: f32| {
        let scale = GetDpiForWindow(h.hwnd) as f32 / 96.;
        let x = ((hit.x + 12. + t * (hit.w - 24.)) * scale).round() as isize;
        let y = (hit.mid().1 * scale).round() as isize;
        SendMessageW(h.hwnd, message, 0, x | (y << 16));
    };
    for panel in [Panel::Player, Panel::Computer] {
        if panel == Panel::Computer {
            h.island.borrow_mut().track = Track::default();
        }
        mouse(WM_LBUTTONDOWN, 0.2);
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            assert!(Instant::now() < until, "slider did not open {panel:?}");
            pump(h, 24, false);
            let s = h.island.borrow();
            if s.animation.interactive(panel) && s.wallpaper.loaded() {
                break;
            }
        }
        let sample = || {
            let mut s = h.island.borrow_mut();
            let [l, t, r, b] = s.area;
            let popup = s.popup.as_ref().unwrap().w;
            let image = s.wallpaper.frame(r - l, b - t).unwrap();
            let total = image
                .pixels
                .chunks_exact(4)
                .map(|v| u64::from(v[1]))
                .sum::<u64>();
            (popup, total)
        };
        let (first, dark) = sample();
        mouse(WM_MOUSEMOVE, 0.8);
        pump(h, 140, false);
        let (second, light) = sample();
        assert_eq!(first, second);
        assert!(light > dark && !h.app.borrow().busy);
        mouse(WM_LBUTTONUP, 0.8);
        pump(h, 1800, false);
        assert_eq!(h.island.borrow().animation.panel, Panel::Closed);
        assert_eq!(h.app.borrow().preferences.run.panel_light.unwrap().1, 80);
    }
}
#[test]
#[ignore = "isolated desktop timing, run only for Windows motion acceptance"]
fn isolated_panel_and_page_timing() {
    unsafe {
        let previous =
            GetThreadDesktop(windows_sys::Win32::System::Threading::GetCurrentThreadId());
        let name = wide(&format!("Mori-Motion-{}", draft::id().unwrap()));
        let desktop = CreateDesktopW(name.as_ptr(), null(), null(), 0, GENERIC_ALL, null());
        assert!(!desktop.is_null() && SetThreadDesktop(desktop) != 0);
        assert!(FindWindowW(windows_sys::core::w!("Shell_TrayWnd"), null()).is_null());
        // No text input on a non-interactive desktop. On Windows 11 the
        // per-desktop CTF monitor can wait in the last DestroyWindow forever.
        // Keep this accommodation confined to the motion test thread.
        let tid = windows_sys::Win32::System::Threading::GetCurrentThreadId();
        windows_sys::Win32::UI::Input::Ime::ImmDisableTextFrameService(tid);
        windows_sys::Win32::UI::Input::Ime::ImmDisableIME(tid);
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        run_fixture();
        CoUninitialize();
        assert_ne!(SetThreadDesktop(previous), 0);
        CloseDesktop(desktop);
    }
}
