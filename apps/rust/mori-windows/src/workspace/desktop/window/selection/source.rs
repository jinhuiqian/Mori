//! Read on the selection apartment. Unsupported is distinct from a real
//! empty selection: never issue Copy in an editor reporting an empty range.
use super::*;
use windows::Win32::{
    System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
    UI::Accessibility::*,
};

pub(super) fn excluded(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "shell_traywnd"
            | "shell_secondarytraywnd"
            | "progman"
            | "workerw"
            | "notifyiconoverflowwindow"
            | "tasklistthumbnailwnd"
            | "xamlexplorerhostislandwindow"
            | "dv2controlhost"
            | "windows.ui.core.corewindow"
            | "multitaskingviewframe"
            | "taskswitcherwnd"
            | "cabinetwclass"
    )
}
fn terminal(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "consolewindowclass" | "cascadia_hosting_window_class" | "mintty" | "virtualconsoleclass"
    )
}
pub(super) unsafe fn class(w: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = GetClassNameW(w, buf.as_mut_ptr(), 128).max(0);
    String::from_utf16_lossy(&buf[..n as usize])
}
// Embedded rendering processes are eligible only when both endpoints
// belong to that same process under the foreground root. Recheck on read.
pub(super) unsafe fn surface_pid(root: usize, a: (i32, i32), b: (i32, i32)) -> Option<u32> {
    let at = |(x, y)| {
        let hwnd = WindowFromPoint(POINT { x, y });
        let mut pid = 0;
        (GetAncestor(hwnd, GA_ROOT) == root as HWND
            && GetWindowThreadProcessId(hwnd, &mut pid) != 0
            && pid != 0
            && pid != windows_sys::Win32::System::Threading::GetCurrentProcessId())
        .then_some(pid)
    };
    let pid = at(a)?;
    (a == b || at(b)? == pid).then_some(pid)
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Origin {
    pub root: usize,
    pub pid: u32,
    pub point: (i32, i32),
    pub end: (i32, i32),
    pub beam: bool,
    pub can_copy: bool,
    pub region: Option<visual::Region>,
    pub terminal: bool,
    thread: u32,
    focus: usize,
    range: Option<EditRange>,
    identity: Vec<i32>,
    hit_identity: Option<Vec<i32>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct EditRange {
    start: u32,
    end: u32,
}

unsafe fn focus(root: usize, pid: u32) -> Option<(u32, usize, Option<EditRange>)> {
    if !same(root, pid) {
        return None;
    }
    let thread = GetWindowThreadProcessId(root as HWND, null_mut());
    let mut info: GUITHREADINFO = zeroed();
    info.cbSize = size_of::<GUITHREADINFO>() as u32;
    if thread == 0 || GetGUIThreadInfo(thread, &mut info) == 0 || info.hwndActive != root as HWND {
        return None;
    }
    let w = info.hwndFocus;
    if w.is_null()
        || GetAncestor(w, GA_ROOT) != root as HWND
        || GetWindowThreadProcessId(w, null_mut()) != thread
        || IsWindowEnabled(w) == 0
        || IsWindowVisible(w) == 0
    {
        return None;
    }
    Some((thread, w as usize, edit_range(w)?))
}

// Some standard EDITs implement EM_GETSEL without exposing TextPattern.
// A present range is evidence for an explicit copy. Never request the
// value of the entire control, even if it contains only one line.
unsafe fn edit_range(w: HWND) -> Option<Option<EditRange>> {
    let kind = class(w).to_ascii_lowercase();
    if kind.is_empty() || excluded(&kind) {
        return None;
    }
    if kind == "edit"
        || kind.starts_with("richedit")
        || kind.starts_with("windowsforms10.edit.")
        || kind.starts_with("windowsforms10.richedit")
    {
        if GetWindowLongW(w, GWL_STYLE) & ES_PASSWORD != 0 {
            return None;
        }
        let timed = |msg| {
            let mut v = 0;
            (SendMessageTimeoutW(
                w,
                msg,
                0,
                0,
                SMTO_BLOCK | SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
                48,
                &mut v,
            ) != 0)
                .then_some(v as u32)
        };
        if timed(windows_sys::Win32::UI::Controls::EM_GETPASSWORDCHAR)? != 0 {
            return None;
        }
        let range = timed(windows_sys::Win32::UI::Controls::EM_GETSEL)?;
        if range == u32::MAX || (range >> 16) <= (range & 0xffff) {
            return None;
        }
        return Some(Some(EditRange {
            start: range & 0xffff,
            end: range >> 16,
        }));
    }
    Some(None)
}
impl Origin {
    pub(super) unsafe fn direct_copy(&self) -> Option<bool> {
        self.range?;
        if cfg!(test) || !self.current() {
            return Some(false);
        }
        let mut result = 0;
        // Only a real, verified edit receives the message. If the control
        // stalls, let the existing clipboard transaction watch for a late write.
        SetLastError(ERROR_SUCCESS);
        let sent = SendMessageTimeoutW(
            self.focus as HWND,
            WM_COPY,
            0,
            0,
            SMTO_BLOCK | SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
            180,
            &mut result,
        );
        Some(sent != 0 || GetLastError() == ERROR_TIMEOUT)
    }
    pub(super) fn on_screen(&self) -> bool {
        unsafe {
            let mut info: GUITHREADINFO = zeroed();
            info.cbSize = size_of::<GUITHREADINFO>() as u32;
            same(self.root, self.pid)
                && GetGUIThreadInfo(self.thread, &mut info) != 0
                && info.hwndFocus as usize == self.focus
                && info.hwndActive as usize == self.root
        }
    }
    pub(super) fn current(&self) -> bool {
        unsafe { focus(self.root, self.pid) == Some((self.thread, self.focus, self.range)) }
    }
}
unsafe fn identity(e: &IUIAutomationElement) -> Option<Vec<i32>> {
    use windows_sys::Win32::System::{Com::SAFEARRAY, Ole::*};
    struct Owned(*const SAFEARRAY);
    impl Drop for Owned {
        fn drop(&mut self) {
            unsafe {
                SafeArrayDestroy(self.0);
            }
        }
    }
    let raw = e.GetRuntimeId().ok()?;
    if raw.is_null() {
        return None;
    }
    let array = Owned(raw.cast());
    let mut lo = 0;
    let mut hi = 0;
    if SafeArrayGetDim(array.0) != 1
        || SafeArrayGetElemsize(array.0) != 4
        || SafeArrayGetLBound(array.0, 1, &mut lo) < 0
        || SafeArrayGetUBound(array.0, 1, &mut hi) < 0
        || !(0..64).contains(&hi.checked_sub(lo)?)
    {
        return None;
    }
    (lo..=hi)
        .map(|i| {
            let mut value = 0i32;
            (SafeArrayGetElement(array.0, &i, (&mut value as *mut i32).cast()) >= 0)
                .then_some(value)
        })
        .collect()
}
fn meaningful(s: &str) -> bool {
    !s.contains('\0') && s.chars().any(char::is_alphanumeric)
}
unsafe fn safe(e: &IUIAutomationElement, pid: u32) -> Option<()> {
    (e.CurrentProcessId().ok()? as u32 == pid && !e.CurrentIsPassword().ok()?.as_bool())
        .then_some(())
}
#[derive(Debug)]
enum Read {
    Missing,
    Empty,
    Text(String),
    TooLong,
}
unsafe fn ranges(e: &IUIAutomationElement, pid: u32) -> Option<Read> {
    let pattern = e
        .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
        .or_else(|_| e.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPattern2Id));
    let Ok(pattern) = pattern else {
        let value = e
            .GetCurrentPropertyValue(UIA_IsTextPatternAvailablePropertyId)
            .ok()?;
        return (value.as_raw().Anonymous.Anonymous.vt
            == windows::Win32::System::Variant::VT_BOOL.0
            && !bool::try_from(&value).ok()?)
        .then_some(Read::Missing);
    };
    let ranges = match pattern.GetSelection() {
        Ok(r) => r,
        Err(_) if pattern.SupportedTextSelection().ok()? == SupportedTextSelection_None => {
            return Some(Read::Missing)
        }
        Err(_) => return None,
    };
    let n = ranges.Length().ok()?;
    if !(0..=128).contains(&n) {
        return None;
    }
    let mut text = String::new();
    let mut used = 0;
    for i in 0..n {
        let r = ranges.GetElement(i).ok()?;
        safe(&r.GetEnclosingElement().ok()?, pid)?;
        let raw = r.GetText((MAX_UNITS + 1 - used) as i32).ok()?;
        if raw.is_empty() {
            continue;
        }
        if !text.is_empty() {
            used += 1;
            text.push('\n')
        }
        used += raw.len();
        if used > MAX_UNITS {
            return Some(Read::TooLong);
        }
        text.push_str(&String::from_utf16(raw.as_wide()).ok()?);
    }
    Some(if meaningful(&text) {
        Read::Text(text)
    } else {
        Read::Empty
    })
}
fn may_copy(beam: bool, focused_missing: bool, reported_empty: bool) -> bool {
    beam && focused_missing && !reported_empty
}
pub(super) fn selected(
    root: usize,
    pid: u32,
    surface: u32,
    point: (i32, i32),
    end: (i32, i32),
    beam: bool,
    expected: Option<&Origin>,
) -> Option<Captured> {
    if !same(root, pid) {
        return None;
    }
    unsafe {
        let client: IUIAutomation =
            CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
        // One hung accessibility provider must not hold the next
        // gesture behind the Windows default multi-second timeouts.
        if let Ok(options) = windows::core::Interface::cast::<IUIAutomation2>(&client) {
            let _ = options.SetConnectionTimeout(180);
            let _ = options.SetTransactionTimeout(260);
        }
        if surface_pid(root, point, end)? != surface {
            return None;
        }
        let focused = client.GetFocusedElement().ok()?;
        let focus_pid = focused.CurrentProcessId().ok()? as u32;
        if focus_pid != pid && focus_pid != surface {
            return None;
        }
        safe(&focused, focus_pid)?;
        if let Some(prior) = expected {
            if prior.root != root
                || prior.pid != pid
                || !prior.current()
                || identity(&focused)? != prior.identity
            {
                return None;
            }
        }
        let (x, y) = point;
        let hit = client
            .ElementFromPoint(windows::Win32::Foundation::POINT { x, y })
            .ok()?;
        let provider = hit.CurrentProcessId().ok()? as u32;
        if provider != surface && provider != pid {
            return None;
        }
        safe(&hit, provider)?;
        if let Some(prior) = expected {
            if provider != pid || prior.hit_identity != identity(&hit) {
                return None;
            }
        }
        let mut node = hit.clone();
        // Never take an unrelated selection from a focused host control
        // when the gesture actually landed in a child document process.
        let first = if focus_pid == provider {
            ranges(&focused, provider)?
        } else {
            Read::Missing
        };
        let missing = matches!(first, Read::Missing);
        let mut editable_empty = matches!(first, Read::Empty)
            && focused.CurrentControlType().ok()? == UIA_EditControlTypeId;
        match first {
            Read::Text(s) => return same(root, pid).then_some(Captured::Text(s)),
            Read::TooLong => return same(root, pid).then_some(Captured::TooLong),
            _ => {}
        }
        if provider == pid
            && surface == pid
            && focus_pid == pid
            && focused.CurrentControlType().ok()? == UIA_EditControlTypeId
        {
            if let Some((thread, hwnd, Some(range))) = focus(root, pid) {
                if WindowFromPoint(POINT { x, y }) as usize != hwnd
                    || WindowFromPoint(POINT { x: end.0, y: end.1 }) as usize != hwnd
                {
                    return None;
                }
                if (range.end - range.start) as usize > MAX_UNITS {
                    return Some(Captured::TooLong);
                }
                let region = hit.CurrentBoundingRectangle().ok().and_then(|b| {
                    visual::Region::from_window(
                        root,
                        point,
                        end,
                        [b.left, b.top, b.right, b.bottom],
                        false,
                    )
                });
                return Some(Captured::NeedCopy(Origin {
                    root,
                    pid,
                    point,
                    end,
                    beam,
                    can_copy: true,
                    region,
                    terminal: false,
                    thread,
                    focus: hwnd,
                    range: Some(range),
                    identity: identity(&focused)?,
                    hit_identity: identity(&hit),
                }));
            }
        }
        // Embedded browser documents can expose TextPattern on a parent.
        let walker = client.RawViewWalker().ok()?;
        let mut empty = false;
        for _ in 0..10 {
            safe(&node, provider)?;
            if !client.CompareElements(&node, &focused).ok()?.as_bool() {
                match ranges(&node, provider)? {
                    Read::Text(s) => return same(root, pid).then_some(Captured::Text(s)),
                    Read::TooLong => return same(root, pid).then_some(Captured::TooLong),
                    Read::Empty => {
                        empty = true;
                        editable_empty |= node.CurrentControlType().ok()? == UIA_EditControlTypeId;
                    }
                    Read::Missing => {}
                }
            }
            if node.CurrentNativeWindowHandle().ok()?.0 as usize == root {
                break;
            }
            let Ok(parent) = walker.GetParentElement(&node) else {
                return None;
            };
            if parent.CurrentProcessId().ok()? as u32 != provider {
                break;
            }
            node = parent;
        }
        // Copy and OCR stay on a single, validated process.
        if surface != pid || editable_empty || !focused.CurrentIsEnabled().ok()?.as_bool() {
            return None;
        }
        let can_copy = may_copy(beam, missing, empty);
        let class_id = hit.CurrentControlType().ok()?;
        let picture = class_id == UIA_ImageControlTypeId;
        let document = class_id == UIA_TextControlTypeId || class_id == UIA_DocumentControlTypeId;
        let drawn = class_id == UIA_CustomControlTypeId || class_id == UIA_PaneControlTypeId;
        let drag = point.0.abs_diff(end.0) >= 18 || point.1.abs_diff(end.1) >= 12;
        let candidate =
            (beam && (document || drawn || picture || can_copy)) || (drag && (picture || document));
        if !can_copy && !candidate {
            return None;
        }
        let (thread, hwnd, range) = focus(root, pid)?;
        if range.is_some() {
            return None;
        }
        let focused_id = identity(&focused)?;
        let hit_identity = identity(&hit);
        let region = if candidate
            && hit_identity.is_some()
            && class_id != UIA_EditControlTypeId
            && hit.CurrentIsOffscreen().is_ok_and(|v| !v.as_bool())
        {
            let checked = if end == point {
                Some(hit.clone())
            } else {
                client
                    .ElementFromPoint(windows::Win32::Foundation::POINT { x: end.0, y: end.1 })
                    .ok()
            };
            checked
                .filter(|e| {
                    safe(e, pid).is_some()
                        && e.CurrentControlType()
                            .is_ok_and(|id| id != UIA_EditControlTypeId)
                })
                .and_then(|_| hit.CurrentBoundingRectangle().ok())
                .and_then(|b| {
                    visual::Region::from_window(
                        root,
                        point,
                        end,
                        [b.left, b.top, b.right, b.bottom],
                        picture
                            || (drawn && beam && missing)
                            || (class_id == UIA_DocumentControlTypeId && !beam && missing),
                    )
                })
        } else {
            None
        };
        if can_copy || region.is_some() {
            return Some(Captured::NeedCopy(Origin {
                root,
                pid,
                point,
                end,
                beam,
                can_copy,
                region,
                thread,
                focus: hwnd,
                range: None,
                identity: focused_id,
                hit_identity,
                terminal: terminal(&class(root as HWND)),
            }));
        }
    }
    None
}
#[test]
fn no_copy_from_empty_controls_or_non_text_gestures() {
    assert!(may_copy(true, true, false));
    assert!(!may_copy(false, true, false));
    assert!(!may_copy(true, false, false));
    assert!(!may_copy(true, true, true));
    assert!(excluded("Shell_SecondaryTrayWnd"));
    assert!(meaningful("JP¥14,500") && !meaningful("[]") && !meaningful(" \r\n"));
    assert!(terminal("CASCADIA_HOSTING_WINDOW_CLASS"));
}

#[test]
#[ignore = "uses native UI Automation on an isolated desktop"]
fn native_edit_reads_only_selected_text_and_excludes_passwords() {
    use windows_sys::Win32::System::{
        StationsAndDesktops::*,
        Threading::{GetCurrentProcessId, GetCurrentThreadId},
    };
    unsafe {
        let name = wide(&format!("Mori-Selection-{}", draft::id().unwrap()));
        let previous = GetThreadDesktop(GetCurrentThreadId());
        let desk = CreateDesktopW(name.as_ptr(), null(), null(), 0, GENERIC_ALL, null());
        assert!(!desk.is_null() && SetThreadDesktop(desk) != 0);
        let parent = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            wide("Mori Selection QA").as_ptr(),
            WS_POPUP | WS_VISIBLE,
            32,
            32,
            440,
            160,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!parent.is_null());
        let make = |style, y| {
            let hwnd = CreateWindowExW(
                0,
                wide("EDIT").as_ptr(),
                wide("Before Project After").as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_TABSTOP | style,
                12,
                y,
                370,
                48,
                parent,
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            assert!(!hwnd.is_null());
            SendMessageW(hwnd, EM_SETSEL, 7, 14);
            hwnd
        };
        let secure = make(ES_PASSWORD as u32, 80);
        let normal = make(0, 8);
        SetActiveWindow(parent);
        SetFocus(normal);
        SendMessageW(normal, EM_SETSEL, 7, 14);
        assert_eq!(
            SendMessageW(normal, windows_sys::Win32::UI::Controls::EM_GETSEL, 0, 0),
            7 | (14 << 16)
        );
        let ids = (normal as usize, secure as usize, desk as usize);
        let reader = std::thread::spawn(move || {
            assert_ne!(SetThreadDesktop(ids.2 as _), 0);
            let _apartment = link::gallery::Apartment::new();
            let client: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).unwrap();
            let control = |w: usize| {
                client
                    .ElementFromHandle(windows::Win32::Foundation::HWND(w as _))
                    .unwrap()
            };
            let pid = GetCurrentProcessId();
            assert!(safe(&control(ids.1), pid).is_none());
            let edit = control(ids.0);
            safe(&edit, pid).expect("normal edit");
            assert!(edit_range(ids.1 as HWND).is_none());
            let range = edit_range(ids.0 as HWND)
                .flatten()
                .expect("native selected range");
            assert_eq!(range, EditRange { start: 7, end: 14 });
            let text = match ranges(&edit, pid) {
                Some(Read::Text(text)) => text,
                Some(Read::Missing | Read::Empty) => {
                    // Model the control's copy in the test-only clipboard.
                    // Never send WM_COPY to a real Windows clipboard here.
                    let owner = ids.0 as HWND;
                    let clipboard = "unrelated clipboard";
                    assert!(clip::publish(owner, clipboard, false, || true));
                    let fixture = "Before Project After";
                    let value = &fixture[range.start as usize..range.end as usize];
                    let copied = clip::with_copy(
                        owner,
                        pid,
                        None,
                        || edit_range(owner).flatten() == Some(range),
                        || clip::publish(owner, value, false, || true),
                    )
                    .unwrap();
                    let clip::SelectionCopy::Text(text) = copied else {
                        panic!("no text")
                    };
                    text
                }
                other => panic!("unexpected read {other:?}"),
            };
            assert_eq!(text, "Project");
        });
        let until = Instant::now() + Duration::from_secs(5);
        while !reader.is_finished() && Instant::now() < until {
            let mut msg = zeroed();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        DestroyWindow(parent);
        SetThreadDesktop(previous);
        CloseDesktop(desk);
        assert!(reader.is_finished(), "UI Automation timed out");
        reader.join().unwrap();
    }
}
