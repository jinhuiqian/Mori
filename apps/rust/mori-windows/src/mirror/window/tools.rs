use super::*;
use windows_sys::Win32::UI::Controls::*;

pub(super) const HINT_DELAY: usize = 0x417;
pub(super) const PAUSE_COMMAND: usize = 0x1810;
pub(super) struct Hint {
    control: HWND,
    owner: HWND,
    caption: RefCell<Vec<u16>>,
}
impl Hint {
    unsafe fn info(&self) -> TTTOOLINFOW {
        TTTOOLINFOW {
            cbSize: size_of::<TTTOOLINFOW>() as u32,
            uFlags: TTF_TRACK | TTF_ABSOLUTE,
            hwnd: self.owner,
            uId: 1,
            lpszText: self.caption.borrow_mut().as_mut_ptr(),
            ..zeroed()
        }
    }
    pub unsafe fn new(owner: HWND) -> Self {
        let ctrl = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            TOOLTIPS_CLASSW,
            null(),
            WS_POPUP | TTS_NOPREFIX | TTS_ALWAYSTIP,
            0,
            0,
            0,
            0,
            owner,
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        let out = Self {
            control: ctrl,
            owner,
            caption: RefCell::new(wide("Mori")),
        };
        if !ctrl.is_null() {
            SendMessageW(ctrl, TTM_ADDTOOLW, 0, &out.info() as *const _ as isize);
        }
        out
    }
    pub unsafe fn show(&self, text: String) {
        if self.control.is_null() {
            return;
        }
        if !text.is_empty() {
            let mut pt = zeroed();
            GetCursorPos(&mut pt);
            *self.caption.borrow_mut() = wide(&text);
            SendMessageW(
                self.control,
                TTM_UPDATETIPTEXTW,
                0,
                &self.info() as *const _ as isize,
            );
            let mut monitor: MONITORINFO = zeroed();
            monitor.cbSize = size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mut monitor);
            let space = monitor.rcWork;
            let x = (pt.x + 22)
                .min(space.right - (text.chars().count() as i32 * 16 + 28))
                .max(space.left);
            let y = (pt.y + 17).min(space.bottom - 35);
            SendMessageW(
                self.control,
                TTM_TRACKPOSITION,
                0,
                (x as u16 as isize) | ((y as u16 as isize) << 16),
            );
        }
        SendMessageW(
            self.control,
            TTM_TRACKACTIVATE,
            usize::from(!text.is_empty()),
            &self.info() as *const _ as isize,
        );
    }
}
impl Window {
    pub(super) unsafe fn hint(&self, tool: Option<Tool>) {
        use Tool::*;
        KillTimer(self.hwnd, HINT_DELAY);
        let Some(t) = tool else {
            self.hint.show(String::new());
            return;
        };
        let s = self.session.state.lock().unwrap();
        let tip = match t {
            Stop => "结束投屏".into(),
            Move => "移动投屏窗口".into(),
            Back => "返回".into(),
            Home => "主屏幕".into(),
            Recent => "最近任务".into(),
            Pause => if s.paused {
                "继续投屏"
            } else {
                "暂停投屏"
            }
            .into(),
            Full => if self.full.get().is_some() {
                "退出全屏（Esc）"
            } else {
                "全屏（F11）"
            }
            .into(),
            Pin => if self.memory.get().pinned == 0 {
                "置顶窗口"
            } else {
                "取消置顶"
            }
            .into(),
            Quality => format!(
                "投屏画质 · {}",
                ["自动", "清晰", "流畅", "兼容"][s.format.mode.min(3) as usize]
            ),
            Minimize => "最小化".into(),
            Status => rail::State::read(
                &s,
                self.ready.get(),
                self.full.get().is_some(),
                self.memory.get().pinned != 0,
            )
            .status()
            .into(),
            More => "更多投屏操作".into(),
            Volume => format!("投屏音量 · {}%", s.volume),
            Audio => {
                if s.sound_status == "permission" {
                    "请在手机 Mori 设置中允许投屏声音".into()
                } else {
                    format!(
                        "{} · 滚轮调节音量 {}%",
                        if s.audio { "静音" } else { "开启声音" },
                        s.volume
                    )
                }
            }
        };
        drop(s);
        self.hint.show(tip)
    }
    // Keep the standalone host's manual pause in the standard window
    // menu. Minimize/restore still use the visibility protocol automatically.
    pub(super) unsafe fn update_system_menu(&self, menu: HMENU) {
        if menu.is_null() || menu != GetSystemMenu(self.hwnd, 0) {
            return;
        }
        let s = self.controls();
        let name = wide(if s.paused {
            "继续投屏"
        } else {
            "暂停投屏"
        });
        let mode = MF_BYCOMMAND
            | MF_STRING
            | if s.live || s.paused {
                MF_ENABLED
            } else {
                MF_GRAYED
            };
        if GetMenuState(menu, PAUSE_COMMAND as u32, MF_BYCOMMAND) == u32::MAX {
            InsertMenuW(menu, SC_CLOSE, mode, PAUSE_COMMAND, name.as_ptr());
        } else {
            ModifyMenuW(
                menu,
                PAUSE_COMMAND as u32,
                mode,
                PAUSE_COMMAND,
                name.as_ptr(),
            );
        }
    }
    pub(super) unsafe fn window_menu(&self) {
        let menu = GetSystemMenu(self.hwnd, 0);
        if menu.is_null() {
            return;
        }
        self.update_system_menu(menu);
        self.hint(None);
        let mut cursor = zeroed();
        if GetCursorPos(&mut cursor) == 0 {
            return;
        }
        let id = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
            cursor.x,
            cursor.y,
            0,
            self.hwnd,
            null(),
        );
        if id != 0 && self.session.alive() {
            PostMessageW(self.hwnd, WM_SYSCOMMAND, id as usize, 0);
        }
    }
    /// Match the original mirror's local shortcuts. Never forward a
    /// command while composing text or to a revoked control session.
    pub(super) unsafe fn alt_key(&self, key: u16, lp: isize) -> bool {
        if lp & (1 << 29) == 0
            || self.ime.get().is_some()
            || [VK_LWIN, VK_RWIN, VK_CONTROL]
                .iter()
                .any(|key| GetKeyState(*key as i32) < 0)
        {
            return false;
        }
        let live = self.controls();
        let action = match key {
            VK_T => Tool::Pin,
            VK_M if live.audio => Tool::Audio,
            VK_LEFT | VK_BACK if live.controls => Tool::Back,
            VK_H | VK_HOME if live.controls => Tool::Home,
            VK_R if live.controls => Tool::Recent,
            _ => return false,
        };
        if lp & (1 << 30) == 0 {
            self.execute(action)
        }
        true
    }
}
