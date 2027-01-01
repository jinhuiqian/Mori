//! Only a separate Paste action can send WM_PASTE. Never synthesize keys.
use super::*;
use windows_sys::Win32::{
    System::Threading::*,
    UI::Controls::{EM_GETPASSWORDCHAR, EM_GETSEL},
};
#[derive(Clone, Copy)]
pub(super) struct Target {
    root: HWND,
    edit: HWND,
    pid: u32,
    thread: u32,
    range: usize,
}
unsafe fn timed(w: HWND, msg: u32, ms: u32) -> Option<usize> {
    let mut result = 0;
    (SendMessageTimeoutW(
        w,
        msg,
        0,
        0,
        SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT,
        ms,
        &mut result,
    ) != 0)
        .then_some(result)
}
unsafe fn editable(w: HWND) -> Option<usize> {
    if w.is_null()
        || IsWindowVisible(w) == 0
        || IsWindowEnabled(w) == 0
        || GetWindowLongW(w, GWL_STYLE) & (ES_PASSWORD | ES_READONLY) != 0
    {
        return None;
    }
    let mut name = [0u16; 80];
    let n = GetClassNameW(w, name.as_mut_ptr(), 80);
    if !matches!(
        String::from_utf16_lossy(&name[..n as usize])
            .to_ascii_lowercase()
            .as_str(),
        "edit" | "richedit" | "richedit20w" | "richedit20a" | "richedit50w" | "richeditd2dpt"
    ) {
        return None;
    }
    if timed(w, EM_GETPASSWORDCHAR, 30)? != 0 {
        return None;
    }
    timed(w, EM_GETSEL, 30).filter(|range| *range as u32 != u32::MAX)
}
unsafe fn focus(root: HWND, thread: u32) -> Option<HWND> {
    let mut info: GUITHREADINFO = zeroed();
    info.cbSize = size_of::<GUITHREADINFO>() as u32;
    if thread == 0
        || GetForegroundWindow() != root
        || GetGUIThreadInfo(thread, &mut info) == 0
        || info.hwndActive != root
        || GetAncestor(info.hwndFocus, GA_ROOT) != root
        || GetWindowThreadProcessId(info.hwndFocus, null_mut()) != thread
    {
        return None;
    }
    Some(info.hwndFocus)
}
impl Target {
    pub(super) unsafe fn capture(root: HWND) -> Option<(Self, String)> {
        let mut pid = 0;
        let thread = GetWindowThreadProcessId(root, &mut pid);
        let edit = focus(root, thread)?;
        let range = editable(edit)?;
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buf = [0u16; 1024];
        let mut n = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut n);
        CloseHandle(handle);
        if ok == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..n as usize]);
        let name = std::path::Path::new(&path)
            .file_stem()?
            .to_str()?
            .to_owned();
        Some((
            Self {
                root,
                edit,
                pid,
                thread,
                range,
            },
            name,
        ))
    }
    unsafe fn valid(self) -> bool {
        let mut pid = 0;
        GetWindowThreadProcessId(self.root, &mut pid) == self.thread
            && pid == self.pid
            && GetWindowThreadProcessId(self.edit, null_mut()) == self.thread
            && GetAncestor(self.edit, GA_ROOT) == self.root
            && IsWindowVisible(self.root) != 0
            && IsIconic(self.root) == 0
            && editable(self.edit) == Some(self.range)
    }
    pub(super) unsafe fn send(self, launcher: HWND, seq: u32) -> bool {
        !cfg!(test)
            && seq != 0
            && GetForegroundWindow() == launcher
            && self.valid()
            && GetClipboardSequenceNumber() == seq
            && SetForegroundWindow(self.root) != 0
            && timed(self.root, WM_NULL, 150).is_some()
            && self.valid()
            && focus(self.root, self.thread) == Some(self.edit)
            && GetClipboardSequenceNumber() == seq
            && timed(self.edit, WM_PASTE, 350).is_some()
    }
}
