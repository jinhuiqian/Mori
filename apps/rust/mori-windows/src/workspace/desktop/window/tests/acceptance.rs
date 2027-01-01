//! Windows UI Automation round trip in a private, never-switched desktop.
use super::*;
use windows_sys::Win32::System::StationsAndDesktops::*;

unsafe fn drive(h: &Host, deadline: Instant, done: impl Fn() -> bool) {
    loop {
        let mut msg = zeroed();
        while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
            assert_ne!(msg.message, WM_QUIT);
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if done() {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "UIA timeout, requested={}",
            h.automation.borrow().is_some()
        );
        std::thread::sleep(Duration::from_millis(3));
    }
}
unsafe fn exercise(h: &Host, desk: HDESK) {
    SetWindowPos(
        h.hwnd,
        null_mut(),
        80,
        50,
        1100,
        740,
        SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
    );
    h.app.borrow_mut().motion = false;
    UpdateWindow(h.hwnd);
    let handle = h.hwnd as usize;
    let panel = island::reader_panel(h) as usize;
    let desktop = desk as usize;
    let reader = std::thread::spawn(move || unsafe {
        use windows::core::VARIANT;
        use windows::Win32::{
            Foundation::HWND as Win,
            System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
            UI::Accessibility::*,
        };
        assert_ne!(SetThreadDesktop(desktop as HDESK), 0);
        assert!(CoInitializeEx(null(), COINIT_MULTITHREADED as u32) >= 0);
        {
            let api: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
            let root = api.ElementFromHandle(Win(handle as _)).unwrap();
            let cond = api
                .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from("设置"))
                .unwrap();
            let control = root
                .FindFirst(TreeScope_Children, &cond)
                .expect("settings button not exposed");
            assert_eq!(
                control.CurrentControlType().unwrap(),
                UIA_ButtonControlTypeId
            );
            assert!(control.CurrentIsKeyboardFocusable().unwrap().as_bool());
            let bounds = control.CurrentBoundingRectangle().unwrap();
            assert!(bounds.right > bounds.left && bounds.bottom > bounds.top);
            let invoke: IUIAutomationInvokePattern =
                control.GetCurrentPatternAs(UIA_InvokePatternId).unwrap();
            invoke.Invoke().unwrap();
            let root = api.ElementFromHandle(Win(panel as _)).unwrap();
            let cond = api
                .CreatePropertyCondition(UIA_NamePropertyId, &VARIANT::from("收起音乐面板"))
                .unwrap();
            let item = root
                .FindFirst(TreeScope_Children, &cond)
                .expect("missing native player control");
            let b = item.CurrentBoundingRectangle().unwrap();
            assert!(b.left >= 150 && b.right <= 638 && b.bottom <= 315 && b.top >= 170);
            let invoke: IUIAutomationInvokePattern =
                item.GetCurrentPatternAs(UIA_InvokePatternId).unwrap();
            invoke.Invoke().unwrap();
        }
        CoUninitialize();
    });
    let deadline = Instant::now() + Duration::from_secs(12);
    drive(h, deadline, || reader.is_finished());
    reader.join().unwrap();
    drive(h, deadline, || h.app.borrow().route.page == Page::Settings);
    drive(h, deadline, || island::finish_reader_panel(h));
    assert!(!h.paint_failed.get());
    // A retained provider may not invoke an old action while minimized or after hiding.
    let child = {
        use windows::{core::Interface, Win32::UI::Accessibility::*};
        let cache = h.automation.borrow();
        let tree = cache.as_ref().unwrap();
        let fragment = tree
            .provider()
            .cast::<IRawElementProviderFragment>()
            .unwrap();
        fragment
            .Navigate(NavigateDirection_FirstChild)
            .unwrap()
            .cast::<IInvokeProvider>()
            .unwrap()
    };
    ShowWindow(h.hwnd, SW_HIDE);
    assert!(child.Invoke().is_err());
}
#[test]
#[ignore = "must run in a separate process with a private Win32 desktop"]
fn automation_client_invokes_current_control() {
    unsafe {
        let previous =
            GetThreadDesktop(windows_sys::Win32::System::Threading::GetCurrentThreadId());
        let name = wide(&format!("Mori-UIA-{}", draft::id().unwrap()));
        let desk = CreateDesktopW(name.as_ptr(), null(), null(), 0, GENERIC_ALL, null());
        assert!(!desk.is_null() && SetThreadDesktop(desk) != 0);
        assert!(FindWindowW(windows_sys::core::w!("Shell_TrayWnd"), null()).is_null());
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        let dir = std::env::temp_dir().join(format!("mori-automation-{}", draft::id().unwrap()));
        {
            let win = create(dir.clone()).unwrap();
            receipt(&win.0);
            exercise(&win.0, desk);
        }
        fs::remove_dir_all(dir).unwrap();
        CoUninitialize();
        SetThreadDesktop(previous);
        CloseDesktop(desk);
    }
}
#[test]
fn scaled_workspaces_match_physical_hits() {
    let root = std::env::temp_dir().join(format!("mori-scaling-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            for (w, h, dpi, text, theme) in [
                (1366, 768, 1.25, 1., Theme::Light),
                (1920, 1080, 1.5, 1., Theme::Dark),
                (1280, 800, 2., 1., Theme::Light),
                (840, 720, 2., 1., Theme::Dark),
                (1155, 805, 1.75, 1.35, Theme::Light),
                (840, 720, 2., 1.6, Theme::Dark),
            ] {
                let mut c = Canvas::new(w, h, dpi, &font_root()).unwrap();
                let mut app = host.app.borrow_mut();
                app.text_scale = text;
                app.theme = theme;
                for p in [
                    Page::Todo,
                    Page::Clipboard,
                    Page::Favorites,
                    Page::Devices,
                    Page::Disk,
                    Page::Settings,
                ] {
                    app.activate(Action::Page(p));
                    c.start(Colors::new(false).canvas);
                    app.draw(
                        &mut c,
                        w as f32 / dpi,
                        h as f32 / dpi,
                        (false, 0, false),
                        Instant::now() + Duration::from_secs(1),
                    );
                    assert!(c.finish());
                    let mut tabs = 0;
                    for &(action, b) in &app.controls.areas {
                        assert!(
                            b.x >= -0.01
                                && b.y >= -0.01
                                && (b.x + b.w) * dpi <= w as f32 + 0.01
                                && (b.y + b.h) * dpi <= h as f32 + 0.01,
                            "bounds {w}x{h} scale {dpi} {action:?} {b:?}"
                        );
                        if let Action::Page(_) = action {
                            let (x, y) = b.mid();
                            assert_eq!(
                                app.controls
                                    .pick((x * dpi).round() / dpi, (y * dpi).round() / dpi),
                                Some(action)
                            );
                            tabs += 1;
                        }
                    }
                    assert_eq!(tabs, 6);
                    if text > 1. && matches!(p, Page::Todo | Page::Devices | Page::Settings) {
                        drop(app);
                        scaled_frame(
                            host,
                            (w as f32 / dpi) as i32,
                            (h as f32 / dpi) as i32,
                            dpi,
                            &format!("scaled-{w}-{p:?}.png"),
                        );
                        app = host.app.borrow_mut();
                    }
                }
            }
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}
