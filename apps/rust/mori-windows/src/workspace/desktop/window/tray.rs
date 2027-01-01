//! Only remove the last visible surface after Explorer accepts the icon.
//! A second launch activates the owner in this logon session.
use super::*;
use windows_sys::Win32::{System::Threading::CreateMutexW, UI::Shell::*};
pub const CALLBACK: u32 = WM_APP + 0x730;
pub const ACTIVATE: u32 = WM_APP + 0x731;
pub const UPDATE_EXIT: u32 = WM_APP + 0x732;

// Ignore a queued exit if the installer has already abandoned the update.
pub(super) unsafe fn update_requested(pid: usize) -> bool {
    use windows_sys::Win32::System::Threading::{OpenEventW, WaitForSingleObject};
    if pid != std::process::id() as usize {
        return false;
    }
    let name = wide(&format!(r"Local\Mori.Native.Update.{pid}"));
    let event = OpenEventW(0x0010_0000, 0, name.as_ptr()); // SYNCHRONIZE
    if event.is_null() {
        return false;
    }
    let requested = WaitForSingleObject(event, 0) == WAIT_OBJECT_0;
    CloseHandle(event);
    requested
}
pub(super) const RETRY_ICON: usize = 0x28f;
const ICON_DELAYS: [u32; 4] = [200, 500, 1000, 2000];
const ID: u32 = 41;
pub struct Owner(HANDLE);
impl Owner {
    pub unsafe fn acquire(quiet: bool) -> Result<Option<Self>, String> {
        let gate = CreateMutexW(
            null(),
            0,
            wide(r"Local\Mori.Native.Workspace.Owner").as_ptr(),
        );
        if gate.is_null() {
            return Err("无法启动工作区。".into());
        }
        let exists = GetLastError() == ERROR_ALREADY_EXISTS;
        let held = Self(gate);
        if !exists {
            return Ok(Some(held));
        }
        if quiet {
            return Ok(None);
        }
        let class = wide(CLASS);
        for _ in 0..40 {
            let existing = FindWindowW(class.as_ptr(), null());
            if !existing.is_null()
                && GetWindowLongPtrW(existing, GWLP_USERDATA) != 0
                && PostMessageW(existing, ACTIVATE, 0, 0) != 0
            {
                return Ok(None);
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        Err("主窗口暂时无法响应。".into())
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
pub struct Tray {
    pub restart: u32,
    pub quiet: Cell<bool>,
    pub hidden: Cell<bool>,
    last_heap_release: Cell<Option<Instant>>,
    installed: Cell<bool>,
    retry: Cell<usize>,
    #[cfg(test)]
    pub accept: Cell<bool>,
}
impl Tray {
    pub unsafe fn new() -> Self {
        Self {
            restart: RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()),
            quiet: Cell::new(false),
            installed: Cell::new(false),
            retry: Cell::new(0),
            hidden: Cell::new(false),
            last_heap_release: Cell::new(None),
            #[cfg(test)]
            accept: Cell::new(true),
        }
    }
    #[cfg(not(test))]
    unsafe fn data(w: HWND) -> NOTIFYICONDATAW {
        let mut d: NOTIFYICONDATAW = zeroed();
        d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        d.hWnd = w;
        d.uID = ID;
        d
    }
    unsafe fn add(&self, _w: HWND) -> bool {
        if self.installed.get() {
            return true;
        }
        if self.restart == 0 {
            return false;
        }
        #[cfg(test)]
        if !self.accept.get() {
            return false;
        }
        #[cfg(not(test))]
        {
            let mut d = Self::data(_w);
            d.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
            d.uCallbackMessage = CALLBACK;
            d.hIcon = app_icon(16);
            let tip = wide("Mori");
            d.szTip[..tip.len()].copy_from_slice(&tip);
            if d.hIcon.is_null() || Shell_NotifyIconW(NIM_ADD, &d) == 0 {
                return false;
            }
            d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            if Shell_NotifyIconW(NIM_SETVERSION, &d) == 0 {
                Shell_NotifyIconW(NIM_DELETE, &d);
                return false;
            }
        }
        self.installed.set(true);
        true
    }
    pub unsafe fn remove(&self, _w: HWND) {
        if self.installed.replace(false) {
            #[cfg(not(test))]
            Shell_NotifyIconW(NIM_DELETE, &Self::data(_w));
        }
    }
}
// Ask the process heap to return unused pages after a burst of UI work.
// Do not evict live data, trim the working set, or set a memory quota.
unsafe extern "system" fn release_free_pages(_: *mut std::ffi::c_void) -> u32 {
    use windows_sys::Win32::System::Memory::{
        GetProcessHeap, HeapOptimizeResources, HeapSetInformation,
    };
    // HEAP_OPTIMIZE_RESOURCES_INFORMATION from winnt.h (version 1, flags 0).
    let info = [1u32, 0];
    let heap = GetProcessHeap();
    if !heap.is_null() {
        HeapSetInformation(
            heap,
            HeapOptimizeResources,
            info.as_ptr().cast(),
            size_of::<[u32; 2]>(),
        );
    }
    0
}
impl Host {
    pub(super) unsafe fn release_idle_pages(&self) {
        use windows_sys::Win32::System::Threading::{QueueUserWorkItem, WT_EXECUTEDEFAULT};
        if !self.tray.hidden.get()
            || !self.launcher.current().is_null()
            || self.screen.active()
            || self
                .tray
                .last_heap_release
                .get()
                .is_some_and(|last| last.elapsed().as_secs() < 60)
        {
            return;
        }
        if QueueUserWorkItem(Some(release_free_pages), null(), WT_EXECUTEDEFAULT) != 0 {
            self.tray.last_heap_release.set(Some(Instant::now()));
        }
    }
    pub(super) unsafe fn hide_to_tray(&self) -> bool {
        if !self.tray.add(self.hwnd) {
            self.app.borrow_mut().error = Some("系统托盘暂不可用，已保留主窗口。");
            InvalidateRect(self.hwnd, null(), 0);
            return false;
        }
        self.tray.hidden.set(true);
        #[cfg(not(test))]
        ShowWindow(self.hwnd, SW_HIDE);
        self.clock.borrow_mut().cancel(self.hwnd);
        if self.canvas.borrow_mut().take().is_some() {
            // Share the one-shot timer used to retire the warm launcher.
            // A new launch cancels it. Quiet startup never schedules it.
            self.launcher.schedule_idle(self.hwnd);
        }
        let mut app = self.app.borrow_mut();
        app.leave_storage();
        app.controls.down = None;
        app.controls.hot = None;
        app.entry = None;
        true
    }
    pub(super) unsafe fn reveal(&self, active: bool) {
        self.cancel_tray_retry();
        self.tray.quiet.set(false);
        if self.locked.get() {
            return;
        }
        self.tray.hidden.set(false);
        self.tray.remove(self.hwnd);
        #[cfg(not(test))]
        {
            let w = self.hwnd;
            ShowWindow(
                w,
                if IsIconic(w) != 0 {
                    SW_RESTORE
                } else if active {
                    SW_SHOW
                } else {
                    SW_SHOWNA
                },
            );
            if active {
                if !self.quick_task.recall() {
                    SetForegroundWindow(w);
                }
            }
            InvalidateRect(w, null(), 0);
        }
        #[cfg(test)]
        let _ = active;
    }
    pub(super) unsafe fn resume_tray(&self) {
        if self.tray.hidden.get() && !self.tray.add(self.hwnd) {
            self.reveal(false)
        }
    }
    pub(super) unsafe fn restart_tray(&self) {
        self.cancel_tray_retry();
        if self.tray.hidden.get() {
            self.tray.remove(self.hwnd);
            self.restore_icon(0);
        }
    }
    unsafe fn cancel_tray_retry(&self) {
        if self.tray.retry.replace(0) != 0 {
            KillTimer(self.hwnd, RETRY_ICON);
        }
    }
    pub(super) unsafe fn retry_tray(&self) {
        let attempt = self.tray.retry.get();
        if attempt == 0 {
            return;
        }
        self.cancel_tray_retry();
        if self.tray.hidden.get() {
            self.restore_icon(attempt);
        }
    }
    unsafe fn restore_icon(&self, attempt: usize) {
        // Only an Explorer restart gets a grace period. A user closing a
        // visible window still gets immediate feedback if no icon is possible.
        if self.locked.get() || self.tray.add(self.hwnd) {
            return;
        }
        if let Some(&delay) = ICON_DELAYS.get(attempt) {
            if SetTimer(self.hwnd, RETRY_ICON, delay, None) != 0 {
                self.tray.retry.set(attempt + 1);
                return;
            }
        }
        self.reveal(false);
    }
    pub(super) unsafe fn tray_event(&self, wp: usize, lp: isize) {
        if !self.tray.installed.get() || self.locked.get() || (lp as u32 >> 16) != ID {
            return;
        }
        let event = lp as u16 as u32;
        match event {
            n if n == NIN_SELECT || n == NIN_SELECT + 1 => self.reveal(true),
            WM_CONTEXTMENU => {
                let menu = CreatePopupMenu();
                if menu.is_null() {
                    self.reveal(true);
                    return;
                }
                AppendMenuW(menu, MF_STRING, 1, wide("打开主窗口").as_ptr());
                AppendMenuW(menu, MF_STRING, 2, wide("退出 Mori").as_ptr());
                let (x, y) = (wp as i16 as i32, (wp >> 16) as i16 as i32);
                SetForegroundWindow(self.hwnd);
                let item = TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
                    x,
                    y,
                    0,
                    self.hwnd,
                    null(),
                );
                DestroyMenu(menu);
                PostMessageW(self.hwnd, WM_NULL, 0, 0);
                if self.locked.get() || !self.tray.hidden.get() {
                    return;
                }
                if item == 1 {
                    self.reveal(true)
                } else if item == 2 {
                    DestroyWindow(self.hwnd);
                }
            }
            _ => {}
        }
    }
    pub(super) unsafe fn finish_startup(&self) {
        if !self.tray.quiet.get() {
            return;
        }
        let quiet = {
            let a = self.app.borrow();
            if !a.loaded && a.error.is_none() {
                return;
            }
            a.loaded && a.error.is_none() && a.preferences.run.launch == Some(true)
        };
        self.tray.quiet.set(false);
        if !quiet || !self.hide_to_tray() {
            self.reveal(false)
        }
    }
}

#[test]
fn update_exit_is_limited_to_the_live_request() {
    use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent, SetEvent};
    let pid = std::process::id() as usize;
    let name = wide(&format!(r"Local\Mori.Native.Update.{pid}"));
    unsafe {
        let event = CreateEventW(null(), 1, 0, name.as_ptr());
        assert!(!event.is_null());
        assert!(!update_requested(pid));
        SetEvent(event);
        assert!(update_requested(pid));
        assert!(!update_requested(pid + 1));
        ResetEvent(event);
        assert!(!update_requested(pid));
        CloseHandle(event);
    }
}
