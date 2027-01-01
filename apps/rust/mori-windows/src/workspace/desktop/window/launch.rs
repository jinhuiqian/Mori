mod paste;
use super::*;
use crate::{codec, launcher::Op, window as native};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc, Arc,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
pub const TOGGLE: u32 = WM_APP + 0x742;
pub const PUMP: u32 = WM_APP + 0x743;
pub const LOST: u32 = WM_APP + 0x744;
pub(super) const OUTSIDE: isize = 1;
pub(super) const CLOSE: isize = 2;
pub(super) const RETIRE_FRAME: usize = 0x28a;
const KEEP_MS: u32 = 8000;
const CHECK_FOCUS: u32 = WM_APP + 0x745;

#[derive(Clone, Copy)]
struct Origin {
    window: HWND,
    process: u32,
    thread: u32,
    press: usize,
}

impl Origin {
    unsafe fn capture() -> Self {
        let window = GetForegroundWindow();
        let mut process = 0;
        let thread = if window.is_null() { 0 } else {
            GetWindowThreadProcessId(window, &mut process)
        };
        Self { window, process, thread, press: bindings::press_epoch() }
    }

    unsafe fn current(self) -> bool {
        let mut process = 0;
        self.press == bindings::press_epoch()
            && GetForegroundWindow() == self.window
            && (self.window.is_null()
                || (GetWindowThreadProcessId(self.window, &mut process) == self.thread
                    && process == self.process))
    }

    // Some applications keep the foreground when the shortcut was observed
    // by a keyboard hook rather than delivered via WM_HOTKEY. One synchronous
    // handoff is allowed only to finish this particular user action.
    unsafe fn handoff(self, popup: HWND) {
        use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
        let ours = GetCurrentThreadId();
        if self.thread == 0 || self.thread == ours || !self.current()
            || IsHungAppWindow(self.window) != 0
        {
            return;
        }
        let mut info: GUITHREADINFO = zeroed();
        info.cbSize = size_of::<GUITHREADINFO>() as u32;
        if GetGUIThreadInfo(self.thread, &mut info) == 0
            || info.hwndActive != self.window
            || !info.hwndCapture.is_null()
            || info.flags & (GUI_INMENUMODE | GUI_INMOVESIZE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE) != 0
            || SendMessageTimeoutW(self.window, WM_NULL, 0, 0,
                SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT, 20, null_mut()) == 0
            || !self.current()
        {
            return;
        }
        // Never wait for a worker or paint with the input queues joined.
        struct Joined(u32, u32);
        impl Drop for Joined {
            fn drop(&mut self) {
                unsafe { AttachThreadInput(self.0, self.1, 0); }
            }
        }
        if AttachThreadInput(ours, self.thread, 1) != 0 {
            let _joined = Joined(ours, self.thread);
            if self.current() {
                SetForegroundWindow(popup);
                if self.current() {
                    SetActiveWindow(popup);
                }
            }
        }
    }

    unsafe fn show(self, popup: HWND, edit: HWND) {
        if !self.current() { return; }
        ShowWindow(popup, SW_SHOWNORMAL);
        if self.current() {
            SetForegroundWindow(popup);
            if self.current() {
                self.handoff(popup);
            }
        }
        if GetForegroundWindow() == popup {
            if GetActiveWindow() != popup {
                SetActiveWindow(popup);
            }
            if GetActiveWindow() == popup && GetFocus() != edit && IsWindowVisible(edit) != 0 {
                SetFocus(edit);
            }
        }
    }
}

#[derive(Default)]
pub struct Launcher {
    root: Cell<HWND>,
    outside: Cell<Option<bindings::OutsideWatch>>,
    spare: RefCell<Option<native::SpareFrame>>,
    paste: Cell<Option<paste::Target>>,
    clipboard: Cell<Option<(u64, clip::Write)>>,
    previous: Cell<(HWND, u32)>,
    epoch: Arc<AtomicU64>,
    connection: Cell<Option<u64>>,
    env: RefCell<Arc<quick::environment::Session>>,
    channel: RefCell<Option<(mpsc::Sender<quick::Answer>, mpsc::Receiver<quick::Answer>)>>,
    files: RefCell<Option<quick::FileQueries>>,
}
// Flutter +200 used the work area's upper third, a 16 px vertical margin
// and transient Windows chrome. Keep it fixed throughout a query.
fn position(rc: RECT, dpi: u32) -> [i32; 4] {
    let px = |n: i32| n * dpi.max(96) as i32 / 96;
    let w = px(840).min((rc.right - rc.left - 24).max(1));
    let h = px(446).min((rc.bottom - rc.top - 32).max(1));
    [
        rc.left + (rc.right - rc.left - w) / 2,
        rc.top + ((rc.bottom - rc.top - h) / 3).max(16),
        w,
        h,
    ]
}
pub(super) unsafe fn chrome(w: HWND, dark: bool) {
    use windows::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    use windows_sys::Win32::Graphics::Dwm::*;
    let attr = |key: u32, value: u32| {
        DwmSetWindowAttribute(
            w,
            key,
            (&value as *const u32).cast(),
            size_of::<u32>() as u32,
        );
    };
    attr(DWMWA_WINDOW_CORNER_PREFERENCE as u32, DWMWCP_ROUND as u32);
    attr(DWMWA_USE_IMMERSIVE_DARK_MODE as u32, u32::from(dark));
    let mut hc: HIGHCONTRASTW = zeroed();
    hc.cbSize = size_of::<HIGHCONTRASTW>() as u32;
    if SystemParametersInfoW(
        SPI_GETHIGHCONTRAST,
        hc.cbSize,
        (&mut hc as *mut HIGHCONTRASTW).cast(),
        0,
    ) != 0
        && hc.dwFlags.0 & HCF_HIGHCONTRASTON.0 != 0
    {
        return;
    }
    attr(
        DWMWA_BORDER_COLOR as u32,
        if dark { 0x382e2c } else { 0xece4e0 },
    );
    let mut enabled = 1u32;
    let mut n = 4u32;
    RegGetValueW(
        HKEY_CURRENT_USER,
        wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").as_ptr(),
        wide("EnableTransparency").as_ptr(),
        RRF_RT_REG_DWORD,
        null_mut(),
        (&mut enabled as *mut u32).cast(),
        &mut n,
    );
    if enabled != 0 {
        attr(
            DWMWA_SYSTEMBACKDROP_TYPE as u32,
            DWMSBT_TRANSIENTWINDOW as u32,
        );
    }
}

unsafe extern "system" fn procedure(w: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    let owner = GetWindowLongPtrW(w, GWLP_USERDATA) as HWND;
    if !owner.is_null() {
        if msg == WM_NCDESTROY {
            // Normal retirement clears the owner first. Recover a session
            // whose native window disappeared during a nested input loop.
            SetWindowLongPtrW(w, GWLP_USERDATA, 0);
            PostMessageW(owner, LOST, w as usize, CLOSE);
            return DefWindowProcW(w, msg, wp, lp);
        }
        if msg == WM_DPICHANGED && lp != 0 {
            let mut monitor: MONITORINFO = zeroed();
            monitor.cbSize = size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(
                MonitorFromRect(lp as *const RECT, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            ) != 0
            {
                let [x, y, width, height] = position(monitor.rcWork, wp as u16 as u32);
                SetWindowPos(w, HWND_TOPMOST, x, y, width, height, SWP_NOACTIVATE);
                native::native_display_changed(w, wp as u16 as u32);
                return 0;
            }
        }
        if msg == CHECK_FOCUS {
            // Deferred messages can restore the caret only inside an already
            // active launcher. They must never reactivate a dismissed popup.
            if GetForegroundWindow() == w {
                native::native_restore_query(w);
            }
            return 0;
        }
        if msg == WM_ACTIVATE && wp as u16 != WA_INACTIVE as u16 {
            PostMessageW(w, CHECK_FOCUS, 0, 0);
        }
        if msg == native::REQUESTS {
            PostMessageW(owner, PUMP, w as usize, 0);
            return 0;
        }
        if msg == WM_CLOSE {
            PostMessageW(owner, LOST, w as usize, CLOSE);
            return 0;
        }
        if msg == WM_ACTIVATE && wp as u16 == WA_INACTIVE as u16 || msg == WM_ACTIVATEAPP && wp == 0
        {
            PostMessageW(owner, LOST, w as usize, 0);
        }
        let mut reply = 0;
        if native::mori_launcher_message(w, msg, wp, lp, &mut reply) {
            return reply;
        }
    }
    DefWindowProcW(w, msg, wp, lp)
}
pub(super) unsafe fn target(w: HWND) -> (HWND, u32) {
    let mut pid = 0;
    if !w.is_null() {
        GetWindowThreadProcessId(w, &mut pid);
    }
    (w, pid)
}
impl Launcher {
    fn prepare_clipboard(&self, serial: u64, request: &serde_json::Value) {
        let method = crate::data::text(request, "method");
        let action = crate::data::text(&request["arguments"], "action");
        if matches!(
            method,
            "launcher.workspace" | "favorites.use" | "fileSearch.action"
        ) && matches!(action, "copy" | "copyTitle" | "copyFile")
        {
            self.clipboard.set(Some((serial, clip::Write::begin())));
        }
    }
    fn take_clipboard(&self, serial: u64) -> Option<clip::Write> {
        let (_, guard) = self.clipboard.get().filter(|(id, _)| *id == serial)?;
        self.clipboard.set(None);
        Some(guard)
    }
    pub fn current(&self) -> HWND {
        self.root.get()
    }
    pub(super) unsafe fn apply_theme(&self, dark: bool) {
        let w = self.current();
        if !w.is_null() {
            self.event(6, if dark { "dark" } else { "light" });
            chrome(w, dark);
            RedrawWindow(w, null(), null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN);
        }
    }
    pub(super) unsafe fn fit_display(&self) {
        let w = self.current();
        if w.is_null() || IsWindow(w) == 0 {
            return;
        }
        let mut area = zeroed();
        if GetWindowRect(w, &mut area) == 0 {
            return;
        }
        if let Some(work) = nearest_work(&area) {
            let [x, y, width, height] = position(work, GetDpiForWindow(w));
            if [
                area.left,
                area.top,
                area.right - area.left,
                area.bottom - area.top,
            ] != [x, y, width, height]
            {
                SetWindowPos(
                    w,
                    null_mut(),
                    x,
                    y,
                    width,
                    height,
                    SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
        }
    }
    unsafe fn event(&self, kind: u32, value: &str) {
        native::mori_launcher_event(
            self.current(),
            kind,
            self.epoch.load(Ordering::Acquire),
            value.as_ptr(),
            value.len(),
        );
    }
    #[cfg(test)]
    pub(super) fn blank_frame(&self) -> Option<bool> {
        self.spare
            .borrow_mut()
            .as_mut()
            .map(native::SpareFrame::neutral)
    }
    pub(super) unsafe fn schedule_idle(&self, owner: HWND) {
        if self.current().is_null() && self.spare.borrow().is_none() {
            SetTimer(owner, RETIRE_FRAME, KEEP_MS, None);
        }
    }
    pub(super) unsafe fn discard_frame(&self, owner: HWND) {
        KillTimer(owner, RETIRE_FRAME);
        self.spare.borrow_mut().take();
    }
    pub(super) unsafe fn shutdown(&self, owner: HWND) {
        self.discard_frame(owner);
        self.release(false, false);
    }
    pub unsafe fn close(&self, restore: bool) {
        self.release(restore, true);
    }
    unsafe fn release(&self, restore: bool, keep: bool) {
        let w = self.root.replace(null_mut());
        if w.is_null() {
            return;
        }
        self.epoch.fetch_add(1, Ordering::AcqRel);
        let restore = restore && GetForegroundWindow() == w;
        self.outside.take();
        self.clipboard.set(None);
        self.connection.set(None);
        self.files.borrow_mut().take();
        self.channel.borrow_mut().take();
        self.env.take();
        self.paste.set(None);
        if IsWindow(w) == 0 {
            native::mori_launcher_destroy(w);
            self.previous.set((null_mut(), 0));
            return;
        }
        let owner = SetWindowLongPtrW(w, GWLP_USERDATA, 0) as HWND;
        ShowWindow(w, SW_HIDE);
        let spare = native::retire(w, keep && !owner.is_null());
        DestroyWindow(w);
        if spare.is_some() && SetTimer(owner, RETIRE_FRAME, KEEP_MS, None) != 0 {
            *self.spare.borrow_mut() = spare;
        }
        let (old, pid) = self.previous.replace((null_mut(), 0));
        if restore
            && pid != 0
            && target(old).1 == pid
            && IsWindowVisible(old) != 0
            && IsIconic(old) == 0
            && IsWindowEnabled(old) != 0
        {
            SetForegroundWindow(old);
        }
    }
    pub(super) unsafe fn connection_changed(&self, a: &App) {
        let current = a.peer.as_ref().and_then(|v| v.connection());
        if !self.current().is_null() && self.connection.replace(current) != current {
            self.event(0, "")
        }
    }
    unsafe fn open(&self, owner: HWND, dark: bool, present: bool) -> bool {
        let origin = Origin::capture();
        let module = GetModuleHandleW(null());
        let name = windows::core::w!("Mori.Native.Launcher");
        static CLASS: std::sync::OnceLock<()> = std::sync::OnceLock::new();
        if CLASS.get().is_none() {
            let wc = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(procedure),
                hInstance: module,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                lpszClassName: name.as_ptr(),
                ..zeroed()
            };
            if RegisterClassExW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
                return false;
            }
            let _ = CLASS.set(());
        }
        let mut pt: POINT = zeroed();
        GetCursorPos(&mut pt);
        let monitor = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return false;
        }
        let rc = info.rcWork;
        // Size the fresh window at creation. Verify against its actual monitor
        // before attaching the edit, particularly on mixed-DPI desktops.
        let initial = position(rc, windows_sys::Win32::UI::HiDpi::GetDpiForSystem());
        let w = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            name.as_ptr(),
            windows::core::w!("Mori · 快速启动").as_ptr(),
            WS_POPUP | WS_CLIPCHILDREN,
            initial[0],
            initial[1],
            initial[2],
            initial[3],
            null_mut(),
            null_mut(),
            module,
            null(),
        );
        if w.is_null() {
            return false;
        }
        let [x, y, width, height] = position(rc, GetDpiForWindow(w));
        chrome(w, dark);
        if [x, y, width, height] != initial {
            SetWindowPos(w, HWND_TOPMOST, x, y, width, height, SWP_NOACTIVATE);
        }
        KillTimer(owner, RETIRE_FRAME);
        let spare = self.spare.borrow_mut().take();
        let edit = native::create_with_frame(w, dark, spare);
        if edit.is_null() {
            DestroyWindow(w);
            return false;
        }
        if !native::native_attach(w) {
            native::mori_launcher_destroy(w);
            DestroyWindow(w);
            return false;
        }
        SetWindowLongPtrW(w, GWLP_USERDATA, owner as isize);
        self.root.set(w);
        self.epoch.fetch_add(1, Ordering::AcqRel);
        *self.channel.borrow_mut() = Some(mpsc::channel());
        let destination = if cfg!(test) {
            None
        } else {
            paste::Target::capture(origin.window)
        };
        self.paste.set(destination.as_ref().map(|(t, _)| *t));
        self.event(1, destination.as_ref().map_or("", |(_, s)| s.as_str()));
        self.outside.set(Some(bindings::OutsideWatch::start(w)));
        if present {
            self.previous.set((origin.window, origin.process));
            origin.show(w, edit);
        }
        // Activating the fresh main page schedules the catalog exactly once.
        // A second invalidate here would redraw the same empty grid before
        // the worker can return the icon rows.
        self.event(4, "");
        if present && GetForegroundWindow() != w {
            // A rejected handoff must not leave a topmost search box over
            // another application's active editor. LOST rechecks ownership.
            PostMessageW(owner, LOST, w as usize, 0);
        }
        true
    }
}
#[cfg(test)]
#[test]
#[ignore = "requires an idle interactive desktop; uses only its own two test windows"]
fn shortcut_handoff_from_another_input_queue_owns_the_first_character() {
    use std::{fs, process::Command, time::Duration};
    if std::env::var("MORI_TEST_LAUNCHER_FOREGROUND").as_deref() != Ok("1") { return; }
    const SOURCE: &str = "MORI_LAUNCHER_FIXTURE";
    unsafe {
        if let Some(path) = std::env::var_os(SOURCE) {
            let start = Origin::capture();
            let other = CreateWindowExW(WS_EX_TOOLWINDOW, wide("EDIT").as_ptr(),
                wide("Mori test").as_ptr(), WS_POPUP | WS_BORDER,
                50, 50, 240, 42, null_mut(), null_mut(), GetModuleHandleW(null()), null());
            assert!(!other.is_null());
            start.show(other, other);
            fs::write(path, (other as usize).to_string()).unwrap();
            SetTimer(other, 1, 3500, None);
            let mut msg = zeroed();
            while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                if msg.message == WM_CLOSE || msg.message == WM_TIMER && msg.wParam == 1 { break; }
                DispatchMessageW(&msg);
            }
            assert_eq!(GetWindowTextLengthW(other), 9);
            DestroyWindow(other);
            return;
        }

        let base = std::env::temp_dir().join(format!("mori-focus-{}", draft::id().unwrap()));
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(base.clone()).unwrap();
            let h = &*win.0;
            super::tests::receipt(h);
            let path = base.join("source.hwnd");
            let restore = target(GetForegroundWindow());
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args(["--ignored", "--exact", std::thread::current().name().unwrap()])
                .env(SOURCE, &path).spawn().unwrap();
            let until = Instant::now() + Duration::from_secs(3);
            let other = loop {
                if let Some(id) = fs::read_to_string(&path).ok().and_then(|v| v.parse::<usize>().ok()) {
                    break id as HWND;
                }
                assert!(Instant::now() < until, "second editor did not start");
                std::thread::sleep(Duration::from_millis(5));
            };
            assert_eq!(target(other).1, child.id());
            let origin = Origin::capture();
            assert_eq!(origin.window, other, "test editor did not receive foreground");
            // A delayed toggle after a click in the original app is stale.
            h.message(TOGGLE, other as usize, origin.press.wrapping_sub(1) as isize);
            assert!(h.launcher.current().is_null());
            assert!(h.launcher.open(h.hwnd, false, true));
            let root = h.launcher.current();
            let edit = native::native_test_state(root).0;
            assert_eq!(GetForegroundWindow(), root);
            assert_eq!(GetFocus(), edit);
            SendMessageW(edit, WM_CHAR, 'x' as usize, 1);
            assert_eq!(native::native_test_query(root).0, "x");

            // A pending activation callback must not undo a deliberate switch.
            SetForegroundWindow(other);
            let mut result = 0;
            assert_ne!(SendMessageTimeoutW(other, WM_NULL, 0, 0, SMTO_ABORTIFHUNG, 500, &mut result), 0);
            assert_eq!(GetForegroundWindow(), other);
            SendMessageW(root, CHECK_FOCUS, 0, 0);
            assert_eq!(GetForegroundWindow(), other);

            // Exercise the fallback even if normal activation succeeded above.
            origin.handoff(root);
            native::native_restore_query(root);
            assert_eq!(GetForegroundWindow(), root);
            assert_eq!(GetFocus(), edit);
            assert_eq!(native::native_test_query(root).0, "x");
            if GetForegroundWindow() == root && restore.1 != 0 && target(restore.0) == restore {
                SetForegroundWindow(restore.0);
            }
            h.launcher.close(false);
            PostMessageW(other, WM_CLOSE, 0, 0);
            assert!(child.wait().unwrap().success());
        }
        CoUninitialize();
        fs::remove_dir_all(base).unwrap();
    }
}

#[cfg(test)]
#[test]
fn activation_returns_to_edit_without_stealing_the_next_window() {
    if super::tests::fresh_desktop_process() {
        return;
    }
    use windows_sys::Win32::{
        System::StationsAndDesktops::*,
        System::Threading::GetCurrentThreadId,
        UI::Input::KeyboardAndMouse::{GetFocus, SetActiveWindow, SetFocus},
    };
    let name = format!("Mori-Launcher-Focus-{}", draft::id().unwrap());
    let base = std::env::temp_dir().join(&name);
    unsafe {
        let old = GetThreadDesktop(GetCurrentThreadId());
        let desk = CreateDesktopW(wide(&name).as_ptr(), null(), null(), 0, GENERIC_ALL, null());
        assert!(!desk.is_null() && SetThreadDesktop(desk) != 0);
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(base.clone()).unwrap();
            let h = &*win.0;
            super::tests::receipt(h);
            h.message(TOGGLE, 0, 0);
            let root = h.launcher.current();
            assert!(!root.is_null());
            ShowWindow(root, SW_SHOWNOACTIVATE);
            SetActiveWindow(root);
            let edit = native::native_test_state(root).0;
            SetFocus(root);
            assert_eq!(GetFocus(), edit);
            SendMessageW(edit, WM_CHAR, 'M' as usize, 1);
            SetFocus(root);
            assert_eq!(GetFocus(), edit);
            assert_eq!(GetWindowTextLengthW(edit), 1);
            let initial = native::native_test_query(root);
            assert_eq!(initial.0, "M");
            SendMessageW(edit, WM_IME_STARTCOMPOSITION, 0, 0);
            SetWindowTextW(edit, wide("Mxiangmu").as_ptr());
            // Only this process's test windows are moved. The host must
            // recover without toggling the launcher or committing the IME.
            h.launcher.apply_theme(true);
            native::native_display_changed(root, 144);
            native::native_display_changed(root, GetDpiForWindow(root));
            SetWindowPos(
                root,
                null_mut(),
                -30000,
                -30000,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
            h.message(WM_DISPLAYCHANGE, 0, 0);
            h.message(WM_POWERBROADCAST, 18, 0);
            h.message(WM_TIMER, DISPLAY_SETTLED, 0);
            let mut after: RECT = zeroed();
            GetWindowRect(root, &mut after);
            let work = nearest_work(&after).unwrap();
            assert!(
                after.left >= work.left
                    && after.top >= work.top
                    && after.right <= work.right
                    && after.bottom <= work.bottom
            );
            assert_eq!(h.launcher.current(), root);
            assert_eq!(GetFocus(), edit);
            assert_eq!(GetWindowTextLengthW(edit), 8);
            h.launcher.apply_theme(false);
            assert_eq!(native::native_test_query(root), initial);
            SetWindowTextW(edit, wide("M项目").as_ptr());
            SendMessageW(edit, WM_IME_ENDCOMPOSITION, 0, 0);
            assert_eq!(
                native::native_test_query(root),
                ("M项目".to_owned(), initial.1 + 1)
            );
            SetActiveWindow(h.hwnd);
            SetFocus(h.hwnd);
            native::native_restore_query(root);
            assert_ne!(GetFocus(), edit);
            h.launcher.close(false);
        }
        CoUninitialize();
        SetThreadDesktop(old);
        CloseDesktop(desk);
    }
    std::fs::remove_dir_all(base).unwrap();
}

impl Host {
    pub(super) unsafe fn toggle_launcher(&self) {
        if self.screen.active() {
            return;
        }
        if self.locked.get() {
            return;
        }
        if !self.launcher.current().is_null() {
            if IsWindow(self.launcher.current()) != 0 {
                self.launcher.close(true);
                return;
            }
            self.launcher.close(false);
        }
        let dark = {
            let a = self.app.borrow();
            if !a.loaded || a.switching || a.panel.as_ref().is_some_and(|p| p.cast.is_some()) {
                return;
            }
            a.dark()
        };
        self.launcher
            .connection
            .set(self.app.borrow().peer.as_ref().and_then(|p| p.connection()));
        self.selection.dismiss_transient(self.hwnd);
        if self.launcher.open(self.hwnd, dark, !cfg!(test)) {
            if self.app.borrow().first_open {
                self.app.borrow_mut().first_open = false;
                InvalidateRect(self.hwnd, null(), 0);
            }
            self.yield_island();
        } else {
            self.app.borrow_mut().error = Some("快速启动窗口无法打开。");
            self.reveal(true)
        }
    }
    pub(super) unsafe fn pump_launcher(&self, w: HWND) {
        let view = &self.launcher;
        if self.locked.get() || w.is_null() || w != view.current() {
            return;
        }
        while let Some(packet) = native::native_packet(w) {
            if packet.presentation != view.epoch.load(Ordering::Acquire) {
                continue;
            }
            match packet.op {
                Op::Hide | Op::Restore => {
                    view.close(packet.op == Op::Restore);
                    break;
                }
                Op::Paste => {
                    if view
                        .paste
                        .take()
                        .is_some_and(|t| t.send(w, packet.serial as u32))
                    {
                        view.close(false);
                        return;
                    }
                    view.event(9, "");
                    continue;
                }
                _ => {}
            }
            let Some(request) = codec::decode(&packet.bytes) else {
                continue;
            };
            // The brand button brings the existing workspace forward, keeping
            // its current page, editor and modal. No catalog worker is involved.
            if packet.op == Op::Perform && request["method"] == "home" {
                view.close(false);
                self.reveal(true);
                return;
            }
            // The selection popup needs no profile, files, or peer. Keep a
            // local translation off the profile queue even during imports.
            if packet.op == Op::Request && request["method"] == "launcher.translate" {
                if !native::native_active(w, packet.serial) {
                    continue;
                }
                let args = &request["arguments"];
                let input = crate::data::text(args, "text");
                let target = crate::data::text(args, "target");
                if self.app.borrow().switching
                    || input.trim().is_empty()
                    || input.encode_utf16().count() > crate::ui::TRANSLATE_LIMIT
                    || !crate::ui::LANGUAGE_CODES.contains(&target)
                {
                    native::native_reply(
                        w,
                        packet.serial,
                        serde_json::json!({"ok":false,"message":"请检查原文后重试。"}),
                    );
                    continue;
                }
                view.close(false);
                self.selection
                    .translate(self.hwnd, input.to_owned(), target);
                return;
            }
            let Some(out) = view.channel.borrow().as_ref().map(|p| p.0.clone()) else {
                return;
            };
            view.prepare_clipboard(packet.serial, &request);
            let app = self.app.borrow();
            let c = quick::Call {
                owner: self.hwnd as usize,
                device: app.book.current.clone(),
                epoch: view.epoch.clone(),
                env: view.env.borrow().clone(),
                recipient: app
                    .peer
                    .as_ref()
                    .and_then(|v| v.connection())
                    .map(|id| (app.book.label().to_owned(), id)),
                request,
                serial: packet.serial,
                token: packet.presentation,
                out,
            };
            let sent = if c.method().starts_with("fileSearch.") {
                let mut files = view.files.borrow_mut();
                if files.is_none() {
                    *files = quick::FileQueries::start(app.disk.profile.clone());
                }
                files.as_mut().is_some_and(|p| p.send(c))
            } else if packet.op == Op::Cleanup {
                if c.method() == "launcher.environmentDiscard" {
                    c.env
                        .discard(crate::data::text(&c.request["arguments"], "draft"))
                }
                true
            } else {
                app.worker.send(Command::Quick(Box::new(c)))
            };
            drop(app);
            if !sent {
                native::native_reply(
                    w,
                    packet.serial,
                    serde_json::json!({"ok":false,"message":"请稍后重试。"}),
                )
            }
        }
    }
    fn visit_blocked(app: &App, page: Page, targeting: bool) -> bool {
        app.panel.is_some()
            || app.records.writing
            || app.disk.writing()
            || app.after_save.is_some()
            || (app.busy && app.editing.is_some())
            || (app.editing_fav() && page == Page::Favorites && targeting)
    }
    unsafe fn launcher_visit(&self, page: Page, arrival: Option<quick::Arrival>) {
        let view = &self.launcher;
        if self.quick_task.open() {
            view.event(7, "请先完成正在编辑的待办。");
            return;
        }
        if let Some(quick::Arrival::Todo(_, day)) = &arrival {
            if let Some(message) = self.app.borrow().task_draft_block(*day) {
                view.event(7, message);
                return;
            }
        }
        if Self::visit_blocked(&self.app.borrow(), page, arrival.is_some()) {
            view.event(7, "请先完成主窗口中的操作。");
            return;
        }
        if let Some(quick::Arrival::Files("send" | "mirror" | "library", connection)) = &arrival {
            if self.app.borrow().peer.as_ref().and_then(|p| p.connection()) != *connection {
                view.event(7, "手机连接已变化，请重新选择。");
                return;
            }
        }
        view.close(false);
        self.visit_workspace(page, arrival);
    }

    // Taskbar cards and search results can both arrive while an inline edit
    // is saving. Keep the intended destination only for this save receipt.
    pub(super) unsafe fn visit_workspace(&self, page: Page, arrival: Option<quick::Arrival>) {
        if self.locked.get() || self.app.borrow().switching {
            return;
        }
        self.reveal(true);
        {
            let mut app = self.app.borrow_mut();
            if Self::visit_blocked(&app, page, arrival.is_some()) {
                if app.panel.is_none() {
                    app.error = Some("请先完成当前操作。");
                }
                return;
            }
        }
        self.select(Action::Page(page));
        if let Some(arrival) = arrival {
            let mut app = self.app.borrow_mut();
            if let Some(after) = &mut app.after_save {
                // Reuse the task save's owner/revision/lock checks. A failed
                // save or an abandoned edit must also cancel the destination.
                after.arrival = Some(arrival);
            } else {
                drop(app);
                self.launcher_arrival(page, arrival);
            }
        }
    }

    pub(super) unsafe fn launcher_arrival(&self, page: Page, arrival: quick::Arrival) {
        use files::Button as FileAction;
        use quick::Arrival::*;
        let mut app = self.app.borrow_mut();
        if app.route.page != page || app.switching || app.panel.is_some() || app.editing.is_some() {
            return;
        }
        match arrival {
            Files(key, connection) => {
                let connected = app.peer.as_ref().and_then(|p| p.connection());
                if matches!(key, "send" | "mirror" | "library") && connected != connection {
                    app.error = Some("手机连接已变化，请重新选择。");
                    return;
                }
                drop(app);
                self.select(Action::Files(FileAction::Page(matches!(
                    key,
                    "send" | "inbox"
                ))));
                match key {
                    "send" => self.select(Action::Files(FileAction::Pick)),
                    "inbox" => self.select(Action::Files(FileAction::Inbox)),
                    "library" if connected.is_some() => {
                        self.select(Action::Files(FileAction::Album(link::gallery::Pick::Show)))
                    }
                    "mirror" if connected.is_some() => self.select(Action::Cast),
                    _ => {}
                }
                return;
            }
            Record(id) if !app.editing_fav() && !app.records.writing => {
                if app.images() {
                    app.shots.leave()
                }
                app.records.locate(id);
                app.controls = Controls::default();
            }
            Todo(id, day) => app.locate_task(&id, day),
            Transfer(target) if page == Page::Files => {
                if !app.show_transfer(target) {
                    app.error = Some("传输任务已变化。");
                }
            }
            Pending if page == Page::Todo => {
                app.clear_task_preview();
                if !app.pending {
                    app.activate(Action::Pending);
                }
            }
            _ => return,
        }
        drop(app);
        self.sync_editor(true);
        InvalidateRect(self.hwnd, null(), 0);
    }

    pub(super) unsafe fn reply_launcher(&self) {
        let view = &self.launcher;
        let w = view.current();
        let Some(mut answer) = view
            .channel
            .borrow()
            .as_ref()
            .and_then(|p| p.1.try_recv().ok())
        else {
            return;
        };
        if self.locked.get()
            || self.app.borrow().switching
            || answer.token != view.epoch.load(Ordering::Acquire)
            || !native::native_active(w, answer.serial)
        {
            return;
        }
        // The old Flutter host decorated catalogue replies with the device
        // list. A saved phone keeps the three tools visible even when offline.
        // Sending still requires the original live connection ticket.
        if answer.data["result"]["entries"].is_array() {
            let app = self.app.borrow();
            answer.data["result"]["hasPhone"] =
                serde_json::json!(app.book.devices.iter().any(|d| !d.archived));
        }
        if let Some(effect) = answer.effect {
            use quick::Effect::*;
            let copying =
                matches!(&effect, Copy(_)) || matches!(&effect,File(_,op) if op=="copyFile");
            let guard = view.take_clipboard(answer.serial);
            if copying && !guard.is_some_and(clip::Write::current) {
                view.event(7, "剪贴板已更新，本次未复制。");
                return;
            }
            let mut success = true;
            match effect {
                Capture(slot) => {
                    view.close(true);
                    windows_sys::Win32::Graphics::Dwm::DwmFlush();
                    self.screen_action(slot);
                    return;
                }
                Visit(page, arrival) => return self.launcher_visit(page, Some(arrival)),
                Page(page) => return self.launcher_visit(page, None),
                Environment(id) => {
                    if quick::environment::launch(&id).is_ok() {
                        view.close(false)
                    } else {
                        view.event(7, "未能开始恢复工作环境。")
                    }
                    return;
                }
                Program(path) => {
                    if quick::can_launch(&path)
                        && ShellExecuteW(
                            w,
                            wide("open").as_ptr(),
                            wide(&path.to_string_lossy()).as_ptr(),
                            null(),
                            null(),
                            SW_SHOWNORMAL,
                        ) as isize
                            > 32
                    {
                        view.close(false);
                        return;
                    }
                    view.event(7, "应用无法打开，请刷新列表。");
                    return;
                }
                Copy(body) => {
                    success =
                        clip::publish(w, &body, false, || guard.is_some_and(clip::Write::current));
                    let seq = GetClipboardSequenceNumber();
                    if success && windows_sys::Win32::System::DataExchange::GetClipboardOwner() == w
                    {
                        answer.data["result"]["sequence"] = serde_json::json!(seq)
                    }
                }
                Send {
                    path,
                    device,
                    connection,
                } => {
                    let a = self.app.borrow();
                    if a.book.current != device
                        || a.peer.as_ref().and_then(|v| v.connection()) != Some(connection)
                    {
                        answer.data = serde_json::json!({"ok":false,"message":"手机已切换或断开，请重新选择。"});
                    } else if let Err(error) = a
                        .transfers
                        .as_ref()
                        .ok_or("手机暂不可用。")
                        .and_then(|hub| hub.enqueue(vec![path]))
                    {
                        answer.data = serde_json::json!({"ok":false,"message":error});
                    }
                }
                File(path, action) => match action.as_str() {
                    "copyFile" => success = clip::copy_paths(w, &[path], guard.map(|g| g.sequence)),
                    "drag" => {
                        // Resolution is asynchronous. A released button,
                        // Escape or a newer window cancels the old gesture.
                        let dropped = GetForegroundWindow() == w
                            && GetCapture() == w
                            && GetKeyState(VK_LBUTTON as i32) < 0
                            && documents::regular(&path)
                            && drag_paths(w, std::slice::from_ref(&path));
                        // SHDoDragDrop pumps messages; this may no longer be
                        // the launcher that originated the drag.
                        if view.current() != w
                            || view.epoch.load(Ordering::Acquire) != answer.token
                            || !native::native_active(w, answer.serial)
                        {
                            return;
                        }
                        if GetCapture() == w {
                            ReleaseCapture();
                        }
                        answer.data["result"]["dropped"] = serde_json::json!(dropped);
                        if !dropped {
                            answer.used = None;
                        }
                    }
                    _ => {
                        let folder = path.is_dir();
                        let reveal = action == "reveal"
                            || !folder
                                && !path
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .is_some_and(documents::viewable);
                        // Don't overwrite a queued workspace intent or turn
                        // its older error into a failed file launch.
                        if !open_workspace_item(self.hwnd, &path, folder, reveal) {
                            answer.data = serde_json::json!({"ok":false,"message":"文件或文件夹暂不可用，请重新搜索。"});
                            answer.used = None;
                        }
                    }
                },
            }
            if !success && copying {
                view.event(
                    7,
                    if guard.is_some_and(clip::Write::current) {
                        "未能复制，请重试。"
                    } else {
                        "剪贴板已更新，本次未复制。"
                    },
                );
                return;
            } else if !success {
                answer.data = serde_json::json!({"ok":false,"message":"操作未完成，请重试。"})
            } else if answer.data["ok"] == true {
                if let Some((id, stamp)) = answer.used {
                    // Only count a completed copy, launch, reveal or enqueue. A
                    // background write must not discard a workspace edit.
                    self.app
                        .borrow()
                        .worker
                        .send(Command::Library(library::Request {
                            page: mori_workspace::Page::Favorites,
                            token: 0,
                            op: library::Op::Used(id, stamp),
                        }));
                }
            }
        }
        if answer.serial == 0 {
            view.event(
                7,
                answer.data["message"].as_str().unwrap_or("操作暂不可用。"),
            )
        } else if view.current() == w {
            native::native_reply(w, answer.serial, answer.data)
        }
    }
}
