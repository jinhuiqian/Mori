mod automation;
mod bindings;
mod dock;
mod edit_face;
mod excerpt;
mod island;
mod launch;
mod quick_task;
mod save_copy;
mod screen;
mod selection;
mod tag_field;
mod tray;
use super::records::Button;
use super::*;
use crate::{
    chrome::*,
    data::wide,
    window::{FrameClock, FRAME, TIMER_FRAME},
};
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    mem::{size_of, zeroed},
    path::PathBuf,
    ptr::{null, null_mut},
};
use windows_sys::Win32::System::{
    DataExchange::{
        AddClipboardFormatListener, GetClipboardSequenceNumber, RemoveClipboardFormatListener,
    },
    RemoteDesktop::{WTSRegisterSessionNotification, WTSUnRegisterSessionNotification},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{Com::*, LibraryLoader::GetModuleHandleW, Registry::*},
    UI::{
        Controls::{
            EM_LIMITTEXT, EM_REPLACESEL, EM_SETMARGINS, EM_SETREADONLY, EM_SETSEL, WM_MOUSELEAVE,
        },
        HiDpi::*,
        Input::KeyboardAndMouse::*,
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};
const ALARM: usize = 0x250;
const CAPTURE: usize = 0x251;
const FEEDBACK: usize = 0x252;
const FILE_HIGHLIGHT: usize = 0x286;
const TASK_HIGHLIGHT: usize = 0x28b;
const TASK_DRAG: usize = 0x253;
const PENDING_TAP: usize = 0x287;
const FILE_TAP: usize = 0x289;
const CONCEAL: usize = 0x288;
const REMOVE_CLIPS: usize = 0x254;
const LINK_RETRY: usize = 0x28e;
const DISPLAY_SETTLED: usize = 0x290;
const PAIRING: usize = 0x255;
const MOVE_FOCUS: u32 = WM_APP + 2;
const TEXT_CHANGED: u32 = WM_APP + 3;
const EXCERPT_KEY: u32 = WM_APP + 4;
#[cfg(not(test))]
const CLASS: &str = "Mori.Native.Workspace";
#[cfg(test)]
const CLASS: &str = "Mori.Native.Workspace.Test";
pub(super) fn font_root() -> PathBuf {
    crate::data::fonts()
}
fn system_dark() -> bool {
    let mut value = 1u32;
    let mut bytes = 4;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").as_ptr(),
            wide("AppsUseLightTheme").as_ptr(),
            RRF_RT_REG_DWORD,
            null_mut(),
            (&mut value as *mut u32).cast(),
            &mut bytes,
        );
    }
    value == 0
}
fn bgr(c: u32) -> u32 {
    (c & 255) << 16 | (c & 0xff00) | c >> 16
}
#[derive(Default, Clone, Copy)]
struct PaintBudget {
    light: bool,
    slow: u8,
    use_default: bool,
}
impl PaintBudget {
    fn fits(self, w: u32, h: u32, period: std::time::Duration) -> bool {
        let pixels = u64::from(w) * u64::from(h);
        !self.use_default && pixels <= 1_600_000 && pixels <= period.as_micros() as u64 * 200
    }
    fn observe(&mut self, took: std::time::Duration, budget: std::time::Duration, animated: bool) {
        if !self.light || !animated {
            return;
        }
        if took < budget {
            self.slow = 0;
            return;
        }
        self.slow = self.slow.saturating_add(1);
        if self.slow >= 3 {
            self.use_default = true;
        }
    }
}
#[test]
fn workspace_surface_budgets_large_and_sustained_expensive_frames() {
    use std::time::Duration as D;
    let mut choice = PaintBudget {
        light: true,
        ..Default::default()
    };
    let frame = D::from_micros(5556);
    assert!(choice.fits(1200, 800, frame));
    assert!(!choice.fits(1920, 1080, D::from_millis(16)));
    assert!(!choice.fits(1200, 800, D::from_micros(3000)));
    choice.observe(frame * 2, frame, true);
    choice.observe(frame / 2, frame, true);
    assert!(choice.fits(1200, 800, frame));
    for _ in 0..3 {
        choice.observe(frame * 2, frame, true);
    }
    assert!(!choice.fits(1200, 800, frame));
}
struct Host {
    paint_budget: Cell<PaintBudget>,
    hwnd: HWND,
    edit: HWND,
    excerpt: excerpt::Excerpt,
    phone_copy: RefCell<Option<(u32, Vec<std::sync::Arc<link::gallery::TempFile>>)>>,
    pending_tap: Cell<Option<(u64, usize, f32, f32)>>,
    font: Cell<HFONT>,
    font_size: Cell<i32>,
    mono: Cell<bool>,
    edit_pos: Cell<Option<(i32, i32, i32, i32)>>,
    edit_face: edit_face::Face,
    tag: tag_field::TagField,
    caption: Cell<(bool, i32, bool)>,
    chrome: Cell<*const c_void>,
    app: RefCell<App>,
    reader: RefCell<crate::accessible::Field>,
    automation: RefCell<Option<automation::Tree>>,
    focused: RefCell<crate::accessible::Field>,
    clock: RefCell<FrameClock>,
    canvas: RefCell<Option<Canvas>>,
    dark: Cell<bool>,
    edit_tint: Cell<Option<u32>>,
    edit_hint: Cell<Option<&'static str>>,
    composing: Cell<bool>,
    input_pending: Cell<bool>,
    paint_failed: Cell<bool>,
    sequence: Cell<u32>,
    dock: RefCell<dock::Dock>,
    island: RefCell<island::Island>,
    profile_base: PathBuf,
    tray: tray::Tray,
    launcher: launch::Launcher,
    bindings: bindings::Input,
    selection: selection::Selection,
    quick_task: quick_task::Dialog,
    screen: screen::Screen,
    notified: Cell<i64>,
    privacy: std::sync::Arc<std::sync::atomic::AtomicU64>,
    locked: Cell<bool>,
    drag_origin: Cell<(f32, f32)>,
    monitor: Cell<bool>,
    ready: Cell<HANDLE>,
}
unsafe extern "C" fn enabled(_: *mut c_void) -> i32 {
    0
}
unsafe extern "C" fn caption(context: *mut c_void, zoom: i32, over: i32, pressed: i32) {
    let host = &*context.cast::<Host>();
    host.caption.set((zoom != 0, over, pressed != 0));
    InvalidateRect(host.hwnd, null(), 0);
}
// The native multiline EDIT has no cue-banner support. Draw only when
// empty, without placing placeholder text into IME, undo or clipboard data.
unsafe fn paint_hint(w: HWND, dc: HDC, hint: &str, dark: bool) {
    let mut b: RECT = zeroed();
    if dc.is_null() || GetClientRect(w, &mut b) == 0 {
        return;
    }
    let saved = SaveDC(dc);
    if saved == 0 {
        return;
    }
    let font = SendMessageW(w, WM_GETFONT, 0, 0) as HFONT;
    if !font.is_null() {
        SelectObject(dc, font);
    }
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, bgr(Colors::new(dark).muted));
    DrawTextW(
        dc,
        wide(hint).as_ptr(),
        -1,
        &mut b,
        DT_NOPREFIX | DT_SINGLELINE | DT_END_ELLIPSIS,
    );
    RestoreDC(dc, saved);
}
unsafe extern "system" fn edit_proc(
    w: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    _id: usize,
    data: usize,
) -> isize {
    let host = &*(data as *const Host);
    match msg {
        WM_SETCURSOR if lp as u16 == HTCLIENT as u16 => {
            // The child receives mouse input directly. The parent's last
            // hovered action can still be the button that opened the dialog.
            SetCursor(LoadCursorW(null_mut(), IDC_IBEAM));
            return 1;
        }
        WM_NCDESTROY => {
            host.edit_face.reset();
            RemoveWindowSubclass(w, Some(edit_proc), 1);
        }
        WM_CHAR | WM_PASTE | WM_COPY | WM_CUT if host.locked.get() => return 0,
        WM_COPY | WM_CUT
            if host
                .app
                .borrow()
                .panel
                .as_ref()
                .is_some_and(|p| p.sensitive) =>
        {
            let (mut start, mut end) = (0u32, 0u32);
            SendMessageW(
                w,
                windows_sys::Win32::UI::Controls::EM_GETSEL,
                (&mut start as *mut u32) as usize,
                (&mut end as *mut u32) as isize,
            );
            let text = host
                .app
                .borrow()
                .editor_text()
                .encode_utf16()
                .skip(start as usize)
                .take(end.saturating_sub(start) as usize)
                .collect::<Vec<_>>();
            if let Ok(s) = String::from_utf16(&text) {
                clip::copy_guarded(host.hwnd, &s, true);
            }
            return 0;
        }
        WM_CHAR if wp == 22 && !host.composing.get() => return SendMessageW(w, WM_PASTE, 0, 0),
        WM_PASTE
            if !host.composing.get() && {
                let a = host.app.borrow();
                a.panel.is_none()
                    && !a.switching
                    && !a.busy
                    && a.route.page == Page::Favorites
                    && !a.editing_fav()
            } =>
        {
            let paths = pasted_paths();
            if !paths.is_empty() {
                host.app.borrow_mut().import_references(paths, None);
                InvalidateRect(host.hwnd, null(), 0);
                return 0;
            }
        }
        WM_PASTE
            if host.app.borrow().panel.is_none()
                && !host.composing.get()
                && host.app.borrow().route.page == Page::Todo =>
        {
            let paths = pasted_paths();
            if !paths.is_empty() {
                host.app.borrow_mut().stage_files(paths);
                InvalidateRect(host.hwnd, null(), 0);
                return 0;
            }
            if let Some(bytes) = clip::paste_image() {
                let mut app = host.app.borrow_mut();
                if app.busy || app.photos.preparing || app.editing.is_some() {
                    app.error = Some("请等当前操作完成后再粘贴。");
                } else if app.staged.len() >= photos::DRAFT_ITEMS {
                    app.error = Some(photos::DRAFT_LIMIT);
                } else if let Ok(raw) = bytes {
                    app.error = None;
                    app.photos.preparing =
                        app.worker.send(Command::Photo(photos::Job::Prepare(raw)));
                    if !app.photos.preparing {
                        app.error = Some("暂时无法读取图片，请重试。");
                    }
                } else {
                    app.error = Some("暂时无法读取图片，请重试。");
                }
                InvalidateRect(host.hwnd, null(), 0);
                return 0;
            }
        }
        WM_DROPFILES => return SendMessageW(host.hwnd, WM_DROPFILES, wp, lp),
        WM_IME_STARTCOMPOSITION | WM_IME_ENDCOMPOSITION => {
            host.composing.set(msg == WM_IME_STARTCOMPOSITION);
            host.edit_face.changed();
            InvalidateRect(w, null(), 0);
            if host.edit_hint.get().is_some() {
                InvalidateRect(w, null(), 1);
            }
        }
        WM_PAINT | WM_PRINTCLIENT
            if host
                .edit_face
                .paint(host, w, (msg == WM_PRINTCLIENT).then_some(wp as HDC)) =>
        {
            return 0
        }
        WM_PAINT | WM_PRINTCLIENT
            if host.edit_hint.get().is_some()
                && !host.locked.get()
                && !host.composing.get()
                && GetWindowTextLengthW(w) == 0 =>
        {
            let result = DefSubclassProc(w, msg, wp, lp);
            if let Some(hint) = host.edit_hint.get() {
                let print = msg == WM_PRINTCLIENT;
                let hidden = !print && GetFocus() == w && HideCaret(w) != 0;
                let dc = if print { wp as HDC } else { GetDC(w) };
                paint_hint(w, dc, hint, host.dark.get());
                if !print && !dc.is_null() {
                    ReleaseDC(w, dc);
                }
                if hidden {
                    ShowCaret(w);
                }
            }
            return result;
        }
        WM_KEYDOWN if !host.composing.get() => match wp as u16 {
            VK_TAB | VK_ESCAPE => {
                if wp as u16 != VK_ESCAPE || lp & (1 << 30) == 0 {
                    PostMessageW(host.hwnd, MOVE_FOCUS, wp, 0);
                }
                return 0;
            }
            VK_RETURN
                if GetKeyState(VK_CONTROL as i32) < 0
                    || GetKeyState(VK_SHIFT as i32) >= 0
                        && host.app.try_borrow().ok().is_some_and(|a| {
                            a.panel
                                .as_ref()
                                .map_or(a.route.page == Page::Todo, |p| p.accepts_enter())
                        }) =>
            {
                if lp & (1 << 30) == 0 {
                    PostMessageW(host.hwnd, MOVE_FOCUS, wp, 0);
                }
                return 0;
            }
            VK_A if GetKeyState(VK_CONTROL as i32) < 0 => {
                SendMessageW(w, EM_SETSEL, 0, -1);
                return 0;
            }
            _ => {}
        },
        WM_CHAR if matches!(wp, 9 | 27) => return 0,
        WM_CHAR
            if matches!(wp, 10 | 13) && !host.composing.get() && {
                let a = host.app.borrow();
                (a.panel
                    .as_ref()
                    .map_or(a.route.page == Page::Todo, |p| p.accepts_enter())
                    && GetKeyState(VK_SHIFT as i32) >= 0)
                    || a.panel.is_none()
                        && a.is_records()
                        && (!a.editing_fav() || a.records.field() != records::Field::Content)
                    || a.route.page == Page::Disk
            } =>
        {
            return 0
        }
        WM_CHAR if matches!(wp, 10 | 13) && GetKeyState(VK_CONTROL as i32) < 0 => return 0,
        WM_SETFOCUS | WM_KILLFOCUS => {
            InvalidateRect(host.hwnd, null(), 0);
        }
        _ => {}
    }
    host.edit_face.forward(host, w, msg, wp, lp)
}
unsafe fn choose_folder(
    owner: HWND,
    initial: Option<&std::path::Path>,
    title: Option<&str>,
    suggested: impl FnOnce() -> Vec<PathBuf>,
    multiple: bool,
) -> Option<Vec<PathBuf>> {
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::{System::Com::*, UI::Shell::*};
    let picker: IFileOpenDialog =
        CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
    let mut opts = FOS_PICKFOLDERS
        | FOS_FORCEFILESYSTEM
        | FOS_PATHMUSTEXIST
        | FOS_DONTADDTORECENT
        | FOS_NOCHANGEDIR;
    if multiple {
        opts |= FOS_ALLOWMULTISELECT;
        let _ = picker.SetOkButtonLabel(&windows::core::HSTRING::from("添加"));
    }
    picker.SetOptions(opts).ok()?;
    if let Some(title) = title {
        let _ = picker.SetTitle(&windows::core::HSTRING::from(title));
    }
    for path in suggested().into_iter().rev() {
        if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(
            &windows::core::HSTRING::from(path.as_os_str()),
            None,
        ) {
            let _ = picker.AddPlace(&item, FDAP_TOP);
        }
    }
    if let Some(current) = initial {
        if let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(
            &windows::core::HSTRING::from(current.as_os_str()),
            None,
        ) {
            let _ = picker.SetFolder(&item);
        }
    }
    picker.Show(windows::Win32::Foundation::HWND(owner)).ok()?;
    let local = |item: IShellItem| -> Option<PathBuf> {
        let path = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let result = PathBuf::from(std::ffi::OsString::from_wide(path.as_wide()));
        CoTaskMemFree(Some(path.0.cast()));
        Some(result)
    };
    if multiple {
        let items = picker.GetResults().ok()?;
        let n = items.GetCount().ok()?;
        if n > 0 {
            // Preserve the over-limit case for validation. Never silently
            // import a partial batch or materialize thousands of selections.
            return (0..n.min(65))
                .map(|i| local(items.GetItemAt(i).ok()?))
                .collect();
        }
    }
    Some(vec![local(picker.GetResult().ok()?)?])
}
unsafe fn paths_from_drop(handle: windows_sys::Win32::UI::Shell::HDROP) -> Vec<PathBuf> {
    paths_from_drop_limit(handle, 31)
}
unsafe fn paths_from_drop_limit(
    handle: windows_sys::Win32::UI::Shell::HDROP,
    limit: u32,
) -> Vec<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::UI::Shell::DragQueryFileW;
    let count = DragQueryFileW(handle, u32::MAX, null_mut(), 0).min(limit);
    (0..count)
        .filter_map(|i| {
            let len = DragQueryFileW(handle, i, null_mut(), 0);
            if len == 0 || len > 32767 {
                return None;
            }
            let mut buf = vec![0u16; len as usize + 1];
            if DragQueryFileW(handle, i, buf.as_mut_ptr(), len + 1) != len {
                return None;
            }
            Some(PathBuf::from(std::ffi::OsString::from_wide(
                &buf[..len as usize],
            )))
        })
        .collect()
}
unsafe fn pasted_paths() -> Vec<PathBuf> {
    use windows_sys::Win32::System::DataExchange::*;
    if IsClipboardFormatAvailable(15) == 0 || OpenClipboard(null_mut()) == 0 {
        return vec![];
    }
    let handle = GetClipboardData(15);
    let result = if handle.is_null() {
        vec![]
    } else {
        paths_from_drop(handle)
    };
    CloseClipboard();
    result
}
unsafe fn drag_file(w: HWND, path: &std::path::Path) {
    if documents::regular(path) {
        drag_paths(w, std::slice::from_ref(&path.to_owned()));
    }
}
unsafe fn drag_paths(w: HWND, paths: &[std::path::PathBuf]) -> bool {
    drag_with_effect(w, paths, false) != 0
}
unsafe fn drag_with_effect(w: HWND, paths: &[std::path::PathBuf], managed: bool) -> u32 {
    use windows::core::Interface;
    use windows::Win32::{
        System::Com::IDataObject,
        UI::Shell::{BHID_DataObject, IShellItemArray},
    };
    use windows_sys::Win32::System::Ole::{DROPEFFECT_COPY, DROPEFFECT_MOVE};
    use windows_sys::Win32::UI::Shell::{
        ILCreateFromPathW, SHCreateShellItemArrayFromIDLists, SHDoDragDrop,
    };
    if paths.is_empty() || paths.len() > 128 {
        return 0;
    }
    // Absolute PIDLs let Explorer build a single data object across directories.
    let ids: Vec<*const windows_sys::Win32::UI::Shell::Common::ITEMIDLIST> = paths
        .iter()
        .map(|path| ILCreateFromPathW(wide(&path.to_string_lossy()).as_ptr()) as *const _)
        .collect();
    let mut raw = null_mut();
    let ok = ids.iter().all(|p| !p.is_null())
        && SHCreateShellItemArrayFromIDLists(ids.len() as u32, ids.as_ptr(), &mut raw) >= 0;
    for id in ids {
        if !id.is_null() {
            CoTaskMemFree(id.cast())
        }
    }
    if !ok || raw.is_null() {
        return 0;
    }
    let items = IShellItemArray::from_raw(raw);
    let Ok(data): windows::core::Result<IDataObject> = items.BindToHandler(None, &BHID_DataObject)
    else {
        return 0;
    };
    let mut effect = 0;
    let allowed = if managed {
        DROPEFFECT_COPY | DROPEFFECT_MOVE
    } else {
        DROPEFFECT_COPY
    };
    if SHDoDragDrop(w, data.as_raw(), null_mut(), allowed, &mut effect) >= 0 {
        effect & allowed
    } else {
        0
    }
}
unsafe fn open_workspace_item(w: HWND, path: &std::path::Path, folder: bool, locate: bool) -> bool {
    if locate {
        return launch(w, &path.to_string_lossy(), true);
    }
    let allowed = if folder {
        path.is_dir() && !path.is_symlink()
    } else {
        documents::regular(path)
            && path
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(documents::viewable)
    };
    allowed
        && windows_sys::Win32::UI::Shell::ShellExecuteW(
            w,
            wide("open").as_ptr(),
            wide(&path.to_string_lossy()).as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        ) as isize
            > 32
}
unsafe fn launch(w: HWND, s: &str, locate: bool) -> bool {
    use windows_sys::Win32::UI::Shell::*;
    let s = s.trim();
    if s.contains(['\0', '\r', '\n', '"']) {
        return false;
    }
    let target = wide(s);
    if locate {
        let path = std::path::Path::new(s);
        if !path.is_absolute() || !path.exists() {
            return false;
        }
        let pidl = ILCreateFromPathW(target.as_ptr());
        if pidl.is_null() {
            return false;
        }
        let hr = SHOpenFolderAndSelectItems(pidl, 0, null(), 0);
        CoTaskMemFree(pidl.cast());
        return hr >= 0;
    }
    if !s.split_once("://").is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http")
    }) {
        return false;
    }
    ShellExecuteW(
        w,
        wide("open").as_ptr(),
        target.as_ptr(),
        null(),
        null(),
        SW_SHOWNORMAL,
    ) as isize
        > 32
}
unsafe fn editor(parent: HWND) -> HWND {
    let edit = CreateWindowExW(
        0,
        wide("EDIT").as_ptr(),
        null(),
        WS_CHILD | WS_TABSTOP | (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32,
        0,
        0,
        0,
        0,
        parent,
        1usize as HMENU,
        GetModuleHandleW(null()),
        null(),
    );
    if !edit.is_null() {
        windows_sys::Win32::UI::Shell::DragAcceptFiles(edit, 1);
        SendMessageW(edit, EM_SETMARGINS, 3, 0);
        SendMessageW(edit, EM_LIMITTEXT, 8448, 0);
    }
    edit
}
impl App {
    fn scroll_value(&mut self) -> &mut f32 {
        let files = self.file_mode() || self.route.page == Page::Files && self.file_view.album;
        let images = self.images();
        let records = self.is_records();
        if let Some(p) = &mut self.panel {
            &mut p.scroll
        } else if self.route.page == Page::Settings {
            self.preferences.manual_scroll()
        } else if self.route.page == Page::Disk {
            &mut self.disk.scroll
        } else if files {
            self.file_view.scroll_value()
        } else if images {
            &mut self.shots.scroll
        } else if records {
            &mut self.records.scroll
        } else {
            &mut self.scroll
        }
    }

    fn scroll_pane(&self) -> Option<ScrollPane> {
        if self.switching
            || self.panel.is_some()
            || self.preview.is_some()
            || self.photos.viewer.is_some()
            || self.editing_fav()
            || self.controls.drag.is_some()
        {
            return None;
        }
        match self.route.page {
            Page::Settings => Some(if self.preferences.showing_storage() {
                ScrollPane::Storage
            } else {
                ScrollPane::Settings
            }),
            Page::Disk => Some(ScrollPane::Disk(self.disk.active_view())),
            Page::Files if self.file_view.album => Some(ScrollPane::Album),
            Page::Files if self.file_mode() && self.file_view.expanded_queue() => {
                Some(ScrollPane::TransferQueue)
            }
            Page::Files if self.file_mode() => Some(ScrollPane::Transfers(self.file_view.sent())),
            Page::Todo if !self.calendar_open => Some(ScrollPane::Tasks),
            Page::Clipboard if self.images() => Some(ScrollPane::Images),
            Page::Clipboard => Some(ScrollPane::Clipboard),
            Page::Favorites => Some(ScrollPane::Favorites),
            _ => None,
        }
    }
}

impl Host {
    fn refresh_day(app: &mut App, now: Day, input_pending: bool) {
        if now == app.today {
            return;
        }
        let follow = app.today == app.selected
            && !input_pending
            && app.input.is_empty()
            && app.staged.is_empty()
            && !app.photos.preparing
            && app.draft_labels.is_empty()
            && app.draft_person.is_empty()
            && app.editing.is_none()
            && !app.pending
            && !app.calendar_open
            && app.controls.drag.is_none()
            && (app.route.page != Page::Todo || app.panel.is_none());
        app.today = now;
        if follow {
            app.pick_day(now)
        } else {
            app.reindex()
        }
    }
    unsafe fn update_system(&self) {
        let mut app = self.app.borrow_mut();
        app.motion = crate::window::motion();
        if !cfg!(test) {
            app.text_scale = crate::window::text_scale();
        }
        let mut refresh_edit = false;
        let previous_dark = app.dark();
        app.system_dark = system_dark();
        let dark = app.dark();
        if let Some((now, _)) = draft::clock("") {
            let previous = app.selected;
            Self::refresh_day(
                &mut app,
                now,
                self.input_pending.get() || self.composing.get(),
            );
            refresh_edit =
                app.selected != previous && app.route.page == Page::Todo && app.panel.is_none();
        }
        drop(app);
        if refresh_edit {
            self.sync_editor(true);
        }
        if dark != previous_dark {
            self.launcher.apply_theme(dark);
            self.quick_task.apply_theme(dark);
        }
    }
    // During resume Explorer can send several changes before it restores
    // the taskbar. Resolve work areas only after that burst has settled.
    unsafe fn refresh_displays(&self) {
        let w = self.hwnd;
        KillTimer(w, DISPLAY_SETTLED);
        if self.locked.get() {
            return;
        }
        recover_window(w);
        if let Ok(mut clock) = self.clock.try_borrow_mut() {
            clock.refresh_period(w, true);
        }
        self.launcher.fit_display();
        self.quick_task.fit_display();
        self.relocate_island(null_mut());
        InvalidateRect(w, null(), 0);
    }
    unsafe fn display_changed(&self) {
        if SetTimer(self.hwnd, DISPLAY_SETTLED, 160, None) == 0 {
            self.refresh_displays();
        }
    }
    unsafe fn place(
        &self,
        rect: Option<R>,
        scale: f32,
        show: bool,
        clock: bool,
        em: f32,
        private: bool,
        mono: bool,
    ) {
        let edit = self.edit;
        if let Some(rect) = rect {
            let size = (if clock { 32. } else { em } * scale).round() as i32;
            let style = GetWindowLongW(edit, GWL_STYLE);
            let align = if clock { ES_CENTER as i32 } else { 0 };
            if style & ES_CENTER as i32 != align {
                SetWindowLongW(edit, GWL_STYLE, (style & !(ES_CENTER as i32)) | align);
                InvalidateRect(edit, null(), 1);
            }
            if size != self.font_size.get() || self.mono.get() != mono {
                let font = CreateFontW(
                    -size,
                    0,
                    0,
                    0,
                    if clock { 600 } else { 400 },
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as u32,
                    0,
                    0,
                    ANTIALIASED_QUALITY as u32,
                    0,
                    wide(if mono {
                        "Consolas"
                    } else {
                        "Microsoft YaHei UI"
                    })
                    .as_ptr(),
                );
                if !font.is_null() {
                    SendMessageW(edit, WM_SETFONT, font as usize, 0);
                    // EDIT restores font-dependent margins on WM_SETFONT.
                    // Field rectangles already include the Flutter inset.
                    SendMessageW(edit, EM_SETMARGINS, 3, 0);
                    let old = self.font.replace(font);
                    if !old.is_null() {
                        DeleteObject(old);
                    }
                    self.font_size.set(size);
                    self.mono.set(mono);
                    self.edit_face.changed();
                }
            }
            let px = |v: f32| (v * scale).round() as i32;
            let pos = (px(rect.x), px(rect.y), px(rect.w), px(rect.h));
            if show && !clock && !private && !self.locked.get() {
                self.edit_face.configure(scale, em, pos.2, pos.3);
            } else {
                self.edit_face.reset();
            }
            if self.edit_pos.replace(Some(pos)) != Some(pos) {
                SetWindowPos(
                    edit,
                    null_mut(),
                    pos.0,
                    pos.1,
                    pos.2,
                    pos.3,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
        let visible = rect.is_some() && show;
        if !visible {
            self.edit_face.reset();
        }
        if (GetWindowLongW(edit, GWL_STYLE) as u32 & WS_VISIBLE != 0) != visible {
            ShowWindow(edit, if visible { SW_SHOWNA } else { SW_HIDE });
        }
    }
    unsafe fn paint(&self) -> bool {
        self.paint_for_input(false)
    }
    unsafe fn paint_for_input(&self, focus_input: bool) -> bool {
        let w = self.hwnd;
        let mut rc = zeroed();
        if GetClientRect(w, &mut rc) == 0 || rc.right < 1 || rc.bottom < 1 || IsIconic(w) != 0 {
            return true;
        }
        let dpi = GetDpiForWindow(w).max(96) as f32 / 96.;
        let (width, height) = (rc.right as u32, rc.bottom as u32);
        let now = Instant::now();
        let (dark, edit, show, animating) = {
            let mut canvas = self.canvas.borrow_mut();
            let period = self.clock.borrow().period();
            let mut budget = self.paint_budget.get();
            let fits = budget.fits(width, height, period);
            // A larger screen or repeated missed deadlines promote the next
            // target. Never oscillate between renderers during a resize.
            // Defer a measured fallback until the next reveal, so a cold
            // driver initialization can never split an animation in two.
            let promote = budget.light && !PaintBudget::default().fits(width, height, period);
            if promote
                || !canvas
                    .as_mut()
                    .is_some_and(|c| c.resize_window(width, height, dpi))
            {
                *canvas = Canvas::window_target(w, width, height, dpi, &font_root(), fits).ok();
                budget.light = fits;
                budget.slow = 0;
            }
            let Some(c) = canvas.as_mut() else {
                return false;
            };
            let paint_start = Instant::now();
            let mut app = self.app.borrow_mut();
            // The same EDIT also hosts modal fields. Do not light the
            // obscured search box while typing in a favorite or dialog.
            let owns_focus = focus_input || GetFocus() == self.edit;
            app.edit_focused = owns_focus && app.panel.is_none() && !app.editing_fav();
            app.task_rail.editing = self.tag.active();
            let dark = app.dark();
            c.start(Colors::new(dark).canvas);
            let file_start = app.file_view.highlight_since();
            let locating = app.located_task.is_some() && app.saved_task_position.is_some();
            let animated = app.draw(
                c,
                width as f32 / dpi,
                height as f32 / dpi,
                self.caption.get(),
                now,
            );
            if app
                .file_view
                .highlight_since()
                .is_some_and(|at| Some(at) != file_start)
            {
                SetTimer(w, FILE_HIGHLIGHT, 2100, None);
            }
            if locating
                && app.saved_task_position.is_none()
                && SetTimer(w, TASK_HIGHLIGHT, 2100, None) == 0
            {
                app.located_task = None;
            }
            if !c.finish() {
                *canvas = None;
                return false;
            }
            budget.observe(paint_start.elapsed(), period, animated);
            self.paint_budget.set(budget);
            (
                dark,
                app.controls.edit,
                (app.controls.calendar_overlay.is_none() || app.panel.is_some())
                    && (owns_focus
                        || app.panel.as_ref().is_some_and(Panel::person_input)
                        || (app.route.page != Page::Disk || app.panel.is_some())
                            && !app.editor_text().is_empty()),
                animated,
            )
        };
        let tint = self.app.borrow().controls.edit_tint;
        let tint_changed = self.edit_tint.replace(tint) != tint;
        let hint = self.app.borrow().controls.edit_hint;
        let hint_changed = self.edit_hint.replace(hint) != hint;
        if self.dark.replace(dark) != dark || tint_changed || hint_changed {
            InvalidateRect(self.edit, null(), 1);
        }
        if !self.locked.get() && edit.is_some() {
            let name = self.app.borrow().field_name();
            self.reader
                .borrow_mut()
                .update(self.edit, name, (), String::new);
        } else {
            self.reader.borrow_mut().clear();
        }
        let clock = self
            .app
            .borrow()
            .panel
            .as_ref()
            .and_then(Panel::clock_typing)
            .is_some();
        let em = self.app.borrow().editor_size();
        let private = self.app.borrow().protected_input();
        let mono = self.app.borrow().monospace_input();
        self.place(edit, dpi, show, clock, em, private, mono);
        self.tag.sync(self, dpi, false);
        self.excerpt.sync(self, &self.app.borrow(), dpi);
        self.update_access(&self.app.borrow());
        if animating {
            self.clock.borrow_mut().schedule(w, now)
        } else {
            self.clock.borrow_mut().cancel(w)
        }
        true
    }
    unsafe fn sync_notifications(&self, ask: bool) {
        // RequestAccessAsync can pump window messages. Never hold a RefCell
        // borrow of the UI across a Windows permission prompt.
        let active = |app: &App| {
            // Keep the existing short delivery queue through a transient loss
            // of signal, but never start a reader or prompt for an offline phone.
            !self.locked.get() && app.loaded && !app.switching
                && app.preferences.run.codex && app.notification_change != Some(false)
                && app.paired && app.link_allowed
                && app.peer.as_ref().is_some_and(|p| p.connected()
                    || !ask && app.notifications.watching(&app.book.current))
                && app.notifications.installed()
        };
        let request = if ask {
            let device = {
                let app = self.app.borrow();
                if !active(&app) { return; }
                app.book.current.clone()
            };
            let permission = notifications::request_permission();
            if self.app.borrow().book.current != device { return; }
            Some(permission)
        } else {
            None
        };
        let mut app = self.app.borrow_mut();
        let app = &mut *app;
        if !active(app) {
            app.notifications.stop()
        } else {
            app.notifications.sync(
                self.hwnd as usize,
                &app.book.current,
                app.peer.as_ref(),
                request,
            )
        }
    }
    unsafe fn refresh_alarm_clock(&self) {
        if self.locked.get() {
            return;
        }
        let previous = self.app.borrow().today;
        self.update_system();
        // A day change already rebuilt the projection, including reminders.
        // Unlocking within one day still needs to catch timers missed on lock.
        if self.app.borrow().today == previous {
            self.app.borrow_mut().refresh_alarm();
        }
        self.arm_alarm();
    }
    unsafe fn arm_alarm(&self) {
        KillTimer(self.hwnd, ALARM);
        if self.locked.get() {
            return;
        }
        let app = self.app.borrow();
        let now = planner::now();
        if app.switching {
            return;
        }
        self.island_tasks(&app);
        if let Some(peer) = app.peer.as_ref() {
            self.dock
                .borrow_mut()
                .receive(self.hwnd, peer, app.preferences.run.otp_sound)
        }
        self.dock.borrow_mut().update(self.hwnd, app.alarm.as_ref());
        let mut next = alarms::midnight(app.today)
            .unwrap_or(now + 3600000)
            .min(app.next_alarm);
        if let Some(v) = &app.alarm {
            if v.at > now {
                next = next.min(v.at)
            } else if self.notified.replace(v.at) != v.at {
                if IsWindowVisible(self.hwnd) != 0 && GetForegroundWindow() != self.hwnd {
                    FlashWindowEx(&FLASHWINFO {
                        cbSize: size_of::<FLASHWINFO>() as u32,
                        hwnd: self.hwnd,
                        dwFlags: FLASHW_TRAY,
                        uCount: 3,
                        dwTimeout: 0,
                    });
                }
            }
        }
        SetTimer(
            self.hwnd,
            ALARM,
            (next - now).clamp(200, 86400000) as u32,
            None,
        );
    }
    unsafe fn intent(&self) {
        let effect = self.app.borrow_mut().intent.take();
        let Some(effect) = effect else { return };
        let epoch = self.privacy.load(std::sync::atomic::Ordering::SeqCst);
        match effect {
            Intent::CheckRelease => self.app.borrow_mut().preferences.check_release(self.hwnd as isize),
            Intent::Picture(image) => self.history_picture(image),
            Intent::CaptureSaved(id, error) => self.finish_capture_save(id, error),
            Intent::RefreshTaskPicture(id) => self.board_picture_ready(&id),
            Intent::TryLauncher => {
                if self.launcher.current().is_null() {
                    self.toggle_launcher();
                }
            }
            Intent::OcrSaved(token, ok) => self.favorite_receipt(token, ok),
            Intent::DragPicture(name, mut png) => {
                if !self.locked.get()
                    && GetCapture() == self.hwnd
                    && GetKeyState(VK_LBUTTON as i32) < 0
                {
                    ReleaseCapture();
                    island::cards::virtual_file::drag(self.hwnd, &name, png);
                } else {
                    png.fill(0)
                }
            }
            Intent::Deck(answer) => self.board_reply(*answer),
            Intent::Pins(hidden) => self.pins_visible(!hidden),
            Intent::DefaultScreenKeys => self.restore_screen_keys(),
            Intent::Bindings(next) => self.change_input(next),
            Intent::RetrySelection => self.retry_selection(),
            Intent::RemovalTimer => {
                if SetTimer(self.hwnd, REMOVE_CLIPS, 1000, None) == 0 {
                    let mut app = self.app.borrow_mut();
                    app.cancel_removals();
                    app.error = Some("未能开始撤销计时，记录已保留。");
                }
            }
            Intent::CopyRecord(i) => self.select(Action::Record(Button::Copy(i))),
            Intent::PanelPicture => {
                let result = save_copy::open(self.hwnd, &self.profile_base, false, true);
                let Ok(mut paths) = result else {
                    self.app.borrow_mut().error = result.err();
                    return;
                };
                if let Some(path) = paths.pop() {
                    let mut app = self.app.borrow_mut();
                    if !self.locked.get()
                        && epoch == self.privacy.load(std::sync::atomic::Ordering::SeqCst)
                        && app.route.page == Page::Settings
                        && !app.switching
                        && !app.busy
                    {
                        app.request(Command::Preference(settings::Change::Wallpaper(
                            3,
                            Some(path),
                        )));
                    }
                }
            }
            Intent::InboxFolder(id) => {
                let current = self
                    .app
                    .borrow()
                    .transfers
                    .as_ref()
                    .and_then(|hub| hub.inbox_path().ok());
                let places = store::island::recent::save_places(&self.profile_base);
                if let Some(path) = choose_folder(
                    self.hwnd,
                    current.as_deref(),
                    Some("选择接收文件夹"),
                    places,
                    false,
                )
                .and_then(|mut paths| paths.pop())
                {
                    let mut app = self.app.borrow_mut();
                    if !self.locked.get()
                        && epoch == self.privacy.load(std::sync::atomic::Ordering::SeqCst)
                        && app.route.page == Page::Settings
                        && app.book.current == id
                        && !app.switching
                        && !app.busy
                        && current.as_ref() != Some(&path)
                    {
                        app.request(Command::Preference(settings::Change::Inbox(Some(path))))
                    }
                }
            }
            Intent::DiskFolder => {
                let disk = self.app.borrow().disk.active_view();
                let title = "选择扫描位置";
                let places = store::island::recent::save_places(&self.profile_base);
                if let Some(path) =
                    choose_folder(self.hwnd, None, Some(title), places, false)
                        .and_then(|mut v| v.pop())
                {
                    if !self.locked.get()
                        && epoch == self.privacy.load(std::sync::atomic::Ordering::SeqCst)
                        && self.app.borrow().disk.active_view() == disk
                    {
                        self.app.borrow_mut().select_folder(path);
                    }
                }
            }
            Intent::NotificationAccess => self.sync_notifications(true),
            Intent::System(uri) => {
                if matches!(
                    uri,
                    "ms-settings:privacy-notifications" | "shell:RecycleBinFolder"
                ) {
                    if windows_sys::Win32::UI::Shell::ShellExecuteW(
                        self.hwnd,
                        wide("open").as_ptr(),
                        wide(uri).as_ptr(),
                        null(),
                        null(),
                        SW_SHOWNORMAL,
                    ) as isize
                        <= 32
                    {
                        self.app.borrow_mut().error = Some(if uri == "shell:RecycleBinFolder" {
                            "无法打开系统回收站。"
                        } else {
                            "无法打开 Windows 设置。"
                        });
                    }
                }
            }
            Intent::SaveCopy(name, then) => {
                let session = self.app.borrow().recent_saves.clone();
                let dest = save_copy::choose(self.hwnd, &self.profile_base, &name);
                if !self.locked.get()
                    && epoch == self.privacy.load(std::sync::atomic::Ordering::SeqCst)
                {
                    let mut a = self.app.borrow_mut();
                    match dest {
                        Ok(Some(target))
                            if !a.switching
                                && std::sync::Arc::ptr_eq(&session, &a.recent_saves) =>
                        {
                            then(&mut a, target.offer_to(&session))
                        }
                        Ok(Some(_)) => a.error = Some("已切换设备，请重新选择要保存的文件。"),
                        Err(reason) => a.error = Some(reason),
                        _ => {}
                    }
                }
            }
            Intent::Pick { multi, title, then } => {
                let paths = match save_copy::open_named(
                    self.hwnd,
                    &self.profile_base,
                    multi,
                    false,
                    title.as_deref(),
                ) {
                    Ok(paths) => paths,
                    Err(reason) => {
                        self.app.borrow_mut().error = Some(reason);
                        return;
                    }
                };
                if !paths.is_empty()
                    && !self.locked.get()
                    && epoch == self.privacy.load(std::sync::atomic::Ordering::SeqCst)
                {
                    then(&mut self.app.borrow_mut(), paths)
                }
            }
            Intent::PhoneFiles(connection, ready) => {
                let current = {
                    let a = self.app.borrow();
                    !self.locked.get()
                        && !a.switching
                        && a.route.page == Page::Files
                        && a.file_view.album
                        && a.peer.as_ref().is_some_and(|s| {
                            s.connection() == Some(connection)
                                && s.gallery().is_some_and(|g| g.epoch() == ready.epoch)
                        })
                };
                if current {
                    let paths = ready
                        .files
                        .iter()
                        .map(|f| f.path.clone())
                        .collect::<Vec<_>>();
                    let feedback = if let Some(seq) = ready.copy {
                        if seq.current() && clip::copy_paths(self.hwnd, &paths, Some(seq.sequence))
                        {
                            for file in &ready.files {
                                file.publish();
                            }
                            self.phone_copy
                                .replace(Some((GetClipboardSequenceNumber(), ready.files)));
                            "已复制原件"
                        } else {
                            "剪贴板已变化，请重新复制。"
                        }
                    } else if GetCapture() == self.hwnd && GetKeyState(VK_LBUTTON as i32) < 0 {
                        ReleaseCapture();
                        if drag_paths(self.hwnd, &paths) {
                            for file in &ready.files {
                                file.publish();
                            }
                            "已拖出原件"
                        } else {
                            "已取消拖动"
                        }
                    } else {
                        "已取消拖动"
                    };
                    if let Some(mut g) = self
                        .app
                        .borrow()
                        .peer
                        .as_ref()
                        .filter(|s| s.connection() == Some(connection))
                        .and_then(|s| s.gallery())
                    {
                        if g.epoch() == ready.epoch {
                            g.note(feedback);
                        }
                    }
                }
            }
            Intent::PhoneFile(seq, file) => {
                let ok = !self.locked.get()
                    && self.app.borrow().publishable_phone_file(&file)
                    && seq.current()
                    && clip::copy_paths(
                        self.hwnd,
                        std::slice::from_ref(&file.path),
                        Some(seq.sequence),
                    );
                if ok {
                    file.publish();
                    self.phone_copy
                        .replace(Some((GetClipboardSequenceNumber(), vec![file])));
                }
                self.app.borrow_mut().visual_feedback(if ok {
                    "已复制原件"
                } else {
                    "文件或剪贴板已变化，请重新复制。"
                });
            }
            Intent::TransferReceipt(id, label) => {
                self.app.borrow_mut().file_view.set_receipt(id, label);
                SetTimer(self.hwnd, FILE_HIGHLIGHT, 2100, None);
            }
            Intent::CopyTaskImage(request, image) => {
                if self.locked.get()
                    || self.tray.hidden.get()
                    || !request.current(&self.app.borrow())
                {
                    return;
                }
                let guard = request.guard;
                let bitmap = if guard.current() {
                    image.bitmap.as_ref().and_then(clip::Bitmap::from_pixels)
                } else {
                    None
                };
                if let Err(reason) =
                    clip::publish_picture(self.hwnd, image.png.as_deref(), bitmap, Some(guard))
                {
                    self.app.borrow_mut().error = Some(reason);
                } else {
                    self.app.borrow_mut().copied_task = Some((request.row, request.day));
                    SetTimer(self.hwnd, FEEDBACK, 1400, None);
                }
            }
            Intent::CopyTask(id, day, text) => {
                if clip::copy_guarded(self.hwnd, &text, false) {
                    self.app.borrow_mut().copied_task = Some((id, day));
                    SetTimer(self.hwnd, FEEDBACK, 1400, None);
                } else {
                    self.app.borrow_mut().error = Some("剪贴板暂时不可用。")
                }
            }
            Intent::CopyPrivate(copy) => {
                if self.locked.get() || self.tray.hidden.get() || GetForegroundWindow() != self.hwnd
                {
                    return;
                }
                if clip::publish_private(self.hwnd, &copy.text, copy.sequence) {
                    let mut app = self.app.borrow_mut();
                    app.records.copied_id = Some(copy.id.clone());
                    if app.route.page == Page::Favorites {
                        app.request_library(library::Op::Used(copy.id, copy.stamp));
                    }
                    app.records.feedback = Some("已复制");
                    SetTimer(self.hwnd, FEEDBACK, 1400, None);
                } else {
                    self.app.borrow_mut().error = Some(if clip::sequence() != copy.sequence {
                        "剪贴板已更新，本次未复制。"
                    } else {
                        "剪贴板暂时不可用。"
                    });
                }
            }
            Intent::CopyFavoriteFiles(copy) => {
                if self.locked.get() || self.tray.hidden.get() {
                    return;
                }
                let mut app = self.app.borrow_mut();
                if app.switching
                    || app.panel.is_some()
                    || app.route.page != Page::Favorites
                    || !app.records.current_files(&copy)
                {
                    return;
                }
                if !copy.guard.current() {
                    app.error = Some("剪贴板已变化，请重新复制。");
                    return;
                }
                if copy.files.iter().any(|(_, _, f)| !f.current()) {
                    app.error = Some("所选文件已变化，请重新复制。");
                    return;
                }
                let files = copy
                    .files
                    .into_iter()
                    .map(|(_, _, f)| f.path)
                    .collect::<Vec<_>>();
                drop(app);
                if clip::copy_paths(self.hwnd, &files, Some(copy.guard.sequence)) {
                    self.app.borrow_mut().finish_merge(true);
                    SetTimer(self.hwnd, FEEDBACK, 1400, None);
                } else {
                    self.app.borrow_mut().error = Some("文件或剪贴板已变化，未复制。");
                }
            }
            Intent::CopyBatch(value) => {
                let copied = clip::copy_guarded(self.hwnd, &value, false);
                self.app.borrow_mut().finish_merge(copied);
                if copied {
                    SetTimer(self.hwnd, FEEDBACK, 1400, None);
                }
            }
            Intent::Copy(text, secret) => {
                if !clip::copy_guarded(self.hwnd, &text, secret) {
                    self.app.borrow_mut().error = Some("剪贴板暂时不可用。")
                }
            }
            Intent::Open(target, locate) => {
                if !launch(self.hwnd, &target, locate) {
                    self.app.borrow_mut().error = Some("链接或路径不可用。")
                }
            }
            Intent::Folder(path) => {
                if !open_workspace_item(self.hwnd, &path, true, false) {
                    self.app.borrow_mut().error = Some("接收文件夹不可用。")
                }
            }
            Intent::File(path, locate) => {
                if !open_workspace_item(self.hwnd, &path, false, locate) {
                    self.app.borrow_mut().error = Some("文件不可用。")
                }
            }
        }
    }
    unsafe fn clear_device_context(&self) {
        self.phone_copy.borrow_mut().take();
        self.island.borrow_mut().detach_phone();
        self.island.borrow_mut().reset_transfer();
        self.screen.close_review();
        self.launcher.shutdown(self.hwnd);
        self.privacy
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.sequence.set(0);
        KillTimer(self.hwnd, CAPTURE);
        self.dock.borrow_mut().reset(self.hwnd);
        self.notified.set(0);
    }
    unsafe fn arm_link_retry(&self) {
        let mut app = self.app.borrow_mut();
        if let Some(delay) = app.arm_link_retry() {
            if SetTimer(self.hwnd, LINK_RETRY, delay, None) == 0 {
                app.retry_timer_failed();
            }
        }
    }
    unsafe fn read_input(&self) {
        let mut buf = vec![
            0u16;
            GetWindowTextLengthW(self.edit).clamp(0, self.app.borrow().edit_limit() as i32)
                as usize
                + 1
        ];
        let len = GetWindowTextW(self.edit, buf.as_mut_ptr(), buf.len() as i32);
        let text = String::from_utf16_lossy(&buf[..len.max(0) as usize]);
        let mut app = self.app.borrow_mut();
        app.read_text(text);
        if app.route.page == Page::Todo && app.panel.is_none() && app.editing.is_none() {
            let (mut start, mut end) = (0u32, 0u32);
            SendMessageW(
                self.edit,
                windows_sys::Win32::UI::Controls::EM_GETSEL,
                (&mut start as *mut u32) as usize,
                (&mut end as *mut u32) as isize,
            );
            app.calendar_drafts.cursor = Some((start, end));
        }
    }
    unsafe fn sync_editor(&self, reset: bool) {
        if let Ok(mut app) = self.app.try_borrow_mut() {
            if app.deferred_prompt && !self.locked.get() && app.ready_for_prompt() {
                // Only recheck once when input is free, not on a timer.
                app.deferred_prompt = PostMessageW(self.hwnd, link::CHANGED, 0, 0) == 0;
            }
        }
        if self.app.borrow().protected_input() {
            self.edit_face.reset();
        }
        if self
            .app
            .borrow()
            .panel
            .as_ref()
            .is_some_and(Panel::waiting_for_phone)
        {
            SetTimer(self.hwnd, PAIRING, 1000, None);
        } else {
            KillTimer(self.hwnd, PAIRING);
        }
        let (value, cursor, locked) = {
            let app = self.app.borrow();
            (
                reset.then(|| wide(app.editor_text())),
                if app.route.page == Page::Todo && app.panel.is_none() && app.editing.is_none() {
                    app.calendar_drafts.cursor
                } else {
                    None
                },
                if let Some(p) = &app.panel {
                    p.sensitive || p.saving_details
                } else if app.is_records() {
                    app.editing_fav() && app.records.saving
                } else {
                    app.editing.is_some() && app.busy
                },
            )
        };
        if (GetWindowLongW(self.edit, GWL_STYLE) & ES_READONLY != 0) != locked {
            SendMessageW(self.edit, EM_SETREADONLY, locked as usize, 0);
        }
        if let Some(text) = value {
            let limit = self.app.borrow().edit_limit();
            SendMessageW(self.edit, EM_LIMITTEXT, limit, 0);
            SetWindowTextW(self.edit, text.as_ptr());
            if let Some((start, end)) = cursor {
                let limit = text.len().saturating_sub(1);
                SendMessageW(
                    self.edit,
                    EM_SETSEL,
                    (start as usize).min(limit),
                    (end as usize).min(limit) as isize,
                );
                SendMessageW(
                    self.edit,
                    windows_sys::Win32::UI::Controls::EM_SCROLLCARET,
                    0,
                    0,
                );
            }
        }
    }
    fn cancel_tap(&self) {
        if self
            .app
            .try_borrow_mut()
            .is_ok_and(|mut a| a.file_view.cancel_tap())
        {
            unsafe {
                KillTimer(self.hwnd, FILE_TAP);
            }
        }
        if self.pending_tap.take().is_some() {
            unsafe {
                KillTimer(self.hwnd, PENDING_TAP);
            }
        }
    }
    unsafe fn select(&self, a: Action) {
        self.cancel_tap();
        if !matches!(a, Action::Setting(settings::Button::CaptureKey(_))) {
            self.app.borrow_mut().preferences.recording = None;
        }
        if self.locked.get() {
            return;
        }
        if self.app.borrow().leaving_edit(a) {
            self.read_input();
            let defer = self.app.borrow_mut().save_before_click(a);
            self.sync_editor(!defer);
            InvalidateRect(self.hwnd, null(), 0);
            if defer {
                return;
            }
        }
        if matches!(a, Action::Cancel | Action::Remove) && self.app.borrow().editing.is_some() {
            if self.composing.get() {
                return;
            }
            self.read_input();
        }
        if a == Action::NewLabel && self.app.borrow().controls.rail_view.is_some() {
            self.read_input();
            self.app.borrow_mut().task_rail.follow_input = true;
            self.paint();
            let scale = GetDpiForWindow(self.hwnd).max(96) as f32 / 96.;
            self.tag.sync(self, scale, true);
            InvalidateRect(self.hwnd, null(), 0);
            return;
        }
        if a == Action::CreateLabel {
            self.app.borrow_mut().submit_rail_label();
            InvalidateRect(self.hwnd, null(), 0);
            return;
        }
        if matches!(a, Action::RemoveStaged(..) | Action::Dismiss) {
            // Removing a chip doesn't replace any text. Leave the native
            // undo stack, IME, selection and focus in the composer.
            if self.app.borrow().panel.is_none() {
                self.read_input();
                self.app.borrow_mut().activate(a);
                InvalidateRect(self.hwnd, null(), 0);
            }
            return;
        }
        if let Action::Format(list) = a {
            self.read_input();
            let (mut start, mut end) = (0u32, 0u32);
            SendMessageW(
                self.edit,
                windows_sys::Win32::UI::Controls::EM_GETSEL,
                (&mut start as *mut u32) as usize,
                (&mut end as *mut u32) as isize,
            );
            let edit = editing::format_text(
                self.app.borrow().editor_text(),
                start as usize,
                end as usize,
                list,
            );
            if let Some((first, last, s, x, y)) = edit {
                ShowWindow(self.edit, SW_SHOWNA);
                SetFocus(self.edit);
                SendMessageW(self.edit, EM_SETSEL, first, last as isize);
                SendMessageW(self.edit, EM_REPLACESEL, 1, wide(&s).as_ptr() as isize);
                SendMessageW(self.edit, EM_SETSEL, x, y as isize);
            }
            return;
        }
        if a == Action::PanelBody {
            return;
        }
        if matches!(
            a,
            Action::Disk(_)
                | Action::Shots(_)
                | Action::Files(_)
                | Action::Preview(_)
                | Action::Attach
                | Action::StagedFiles
                | Action::ManageLabels
                | Action::NewLabel
                | Action::SetRoutine
                | Action::Insert(_)
                | Action::UseLabel(_)
                | Action::ForgetLabel(_)
                | Action::TaskFile(..)
                | Action::TaskDetails(_)
                | Action::TaskTime(_)
                | Action::Checklist(_)
                | Action::CheckItem(..)
                | Action::Clock(_)
                | Action::TaskCopy(_)
                | Action::TaskContext(_)
                | Action::Labels(_)
                | Action::TaskFileMenu(..)
                | Action::TaskReader(_)
                | Action::ManageDevices
                | Action::Switch(_)
                | Action::Connect
                | Action::Disconnect
                | Action::Revoke
                | Action::Tools
                | Action::Options(_)
                | Action::Record(
                    Button::Context(_)
                        | Button::More(_)
                        | Button::AddCategory
                        | Button::CategoryEdit(_)
                        | Button::CategoryRemove(_)
                )
                | Action::Choice(_)
                | Action::ClosePanel
                | Action::Alarm
        ) {
            let person = self
                .app
                .borrow()
                .panel
                .as_ref()
                .is_some_and(Panel::person_input);
            let resume = self
                .app
                .borrow()
                .panel
                .as_ref()
                .is_some_and(|p| p.resume_inline);
            self.read_input();
            SetFocus(self.hwnd);
            self.app.borrow_mut().activate(a);
            let to_person = self.app.borrow().panel.as_ref().is_some_and(Panel::person_input);
            let to_composer = person && {
                let state = self.app.borrow();
                state.panel.is_none() && state.route.page == Page::Todo
            };
            // The modal and composer share one EDIT. Replace its contents
            // offscreen so Windows cannot paint the draft in the old field.
            if to_person || to_composer {
                ShowWindow(self.edit, SW_HIDE);
            }
            if self.app.borrow().switching {
                self.clear_device_context();
            }
            self.intent();
            let resume = resume && {
                let app = self.app.borrow();
                app.editing.is_some() && app.panel.is_none() && !app.busy && !app.switching
            };
            // WM_SETTEXT would reset the selection and native undo buffer.
            self.sync_editor(!resume);
            if resume {
                if self.paint()
                    && self.app.borrow().controls.edit.is_some()
                    && !self.locked.get()
                    && GetActiveWindow() == self.hwnd
                {
                    ShowWindow(self.edit, SW_SHOWNA);
                    SetFocus(self.edit);
                }
                InvalidateRect(self.hwnd, null(), 0);
                return;
            }
            if to_composer {
                // The first frame must already have the final tint, hint and
                // outline, including when returning to an empty draft.
                let focus = !self.locked.get() && GetActiveWindow() == self.hwnd;
                if self.paint_for_input(focus) && focus && self.app.borrow().controls.edit.is_some() {
                    SetFocus(self.edit);
                    UpdateWindow(self.edit);
                }
                return;
            }
            if (a == Action::Files(files::Button::Search) && self.app.borrow().file_view.search)
                || matches!(
                    a,
                    Action::Shots(history::Button::Clear)
                        | Action::Files(files::Button::Clear | files::Button::ClearType)
                        | Action::Disk(disk::Button::Clear)
                )
                || (a == Action::Shots(history::Button::Search) && self.app.borrow().shots.search)
            {
                self.paint();
                if self.app.borrow().controls.edit.is_some()
                    && !self.locked.get()
                    && GetActiveWindow() == self.hwnd
                {
                    ShowWindow(self.edit, SW_SHOWNA);
                    SetFocus(self.edit);
                }
            } else if self
                .app
                .borrow()
                .panel
                .as_ref()
                .is_some_and(|p| p.text.is_some())
                || matches!(a, Action::Choice(_) | Action::ClosePanel) && {
                    let state = self.app.borrow();
                    state.panel.is_none() && state.editing_fav()
                }
            {
                // The shared child may still sit over the previous field.
                self.paint();
                ShowWindow(self.edit, SW_SHOWNA);
                SetFocus(self.edit);
                let select_all = self
                    .app
                    .borrow()
                    .panel
                    .as_ref()
                    .is_some_and(|p| p.clock_typing().is_some());
                SendMessageW(
                    self.edit,
                    EM_SETSEL,
                    if select_all { 0 } else { -1isize as usize },
                    -1,
                );
            } else {
                ShowWindow(self.edit, SW_HIDE);
            }
            InvalidateRect(self.hwnd, null(), 0);
            return;
        }
        if a == Action::Record(Button::Undo) {
            KillTimer(self.hwnd, REMOVE_CLIPS);
        }
        if matches!(a, Action::Record(Button::Recording | Button::Sensitive)) {
            KillTimer(self.hwnd, CAPTURE);
            self.sequence.set(0);
            self.privacy
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        if let Action::Record(Button::Copy(i)) = a {
            let file = self.app.borrow().file_target(i);
            let value = self.app.borrow().copy_target(i);
            if let Some(value) = value {
                let copied = if let Some(path) = file {
                    clip::copy_file(self.hwnd, &path)
                } else {
                    clip::copy(self.hwnd, &value)
                };
                self.app.borrow_mut().copied(i, copied);
                SetTimer(self.hwnd, FEEDBACK, 1400, None);
            }
        } else if a == Action::Edit || a == Action::Composer {
            if a == Action::Composer {
                self.paint();
                if self.app.borrow().controls.edit.is_none() {
                    return;
                }
            }
            ShowWindow(self.edit, SW_SHOWNA);
            SetFocus(self.edit);
        } else {
            SetFocus(self.hwnd);
            if matches!(
                a,
                Action::Save
                    | Action::Revise(_)
                    | Action::Page(_)
                    | Action::Record(_)
                    | Action::Pending
                    | Action::PendingDay(_)
                    | Action::Day(_)
                    | Action::Month(_)
                    | Action::Today
            ) {
                self.read_input()
            }
            let (changed_page, changed_composer) = {
                let mut app = self.app.borrow_mut();
                let previous = app.route.page;
                let date = app.selected;
                app.activate(a);
                (
                    app.route.page != previous,
                    date != app.selected && app.editing.is_none(),
                )
            };
            // Native child windows outlive a rendered frame. Retire the old
            // excerpt before the new page can take focus or handle input.
            if changed_page {
                self.excerpt.clear();
            }
            self.intent();
            self.sync_editor(
                changed_composer
                    || a == Action::Cancel && self.app.borrow().panel.is_none()
                    || matches!(
                        a,
                        Action::Revise(_)
                            | Action::Page(_)
                            | Action::PendingDay(_)
                            | Action::Pending
                            | Action::Record(
                                Button::Edit(_)
                                    | Button::New
                                    | Button::Cancel
                                    | Button::Clear
                                    | Button::Field(_)
                                    | Button::File
                            )
                    ),
            );
            if matches!(
                a,
                Action::Record(
                    Button::Edit(_) | Button::New | Button::Field(_) | Button::File | Button::Clear
                )
            ) || matches!(a, Action::Revise(_)) && self.app.borrow().editing.is_some()
            {
                self.paint();
                if self.app.borrow().controls.edit.is_none() {
                    return;
                }
                ShowWindow(self.edit, SW_SHOWNA);
                SetFocus(self.edit);
                SendMessageW(self.edit, EM_SETSEL, 0, 0);
            }
        }
        InvalidateRect(self.hwnd, null(), 0);
    }
    unsafe fn drag_wake(&self, delay: Option<u32>) {
        KillTimer(self.hwnd, TASK_DRAG);
        if let Some(ms) = delay {
            SetTimer(self.hwnd, TASK_DRAG, ms, None);
        }
    }
    // Mouse and keyboard context menus resolve to the same row, even
    // over a pin, link glyph, preview or another inline action.
    fn context_action(app: &App, action: Action) -> Option<Action> {
        use files::Button as F;
        if app.panel.is_some() || app.switching || app.controls.drag.is_some() {
            return None;
        }
        if app.is_records() {
            match records::hover_row(action) {
                Some(Action::Record(Button::Copy(i))) => {
                    return Some(Action::Record(Button::Context(i)))
                }
                Some(Action::Record(Button::PrivateCopy(i))) => {
                    return Some(Action::Record(Button::SecretMenu(i)))
                }
                _ => {}
            }
        }
        Some(match action {
            Action::Shots(
                history::Button::View(i)
                | history::Button::More(i)
                | history::Button::Copy(i)
                | history::Button::Delete(i),
            ) => Action::Shots(history::Button::Menu(i)),
            Action::Disk(disk::Button::Tile(g, i) | disk::Button::Rank(g, i)) => {
                Action::Disk(disk::Button::TileOptions(g, i))
            }
            Action::TaskFile(i, j) => Action::TaskFileMenu(i, j),
            Action::Revise(i)
            | Action::TaskCopy(i)
            | Action::TaskDetails(i)
            | Action::TaskTime(i) => Action::TaskContext(i),
            Action::Options(i) if app.route.page == Page::Todo => Action::TaskContext(i),
            Action::Files(
                F::Row(id)
                | F::Menu(id)
                | F::Preview(id)
                | F::Retry(id, _)
                | F::Cancel(id, _)
                | F::Forget(id, _),
            ) => Action::Files(F::Context(id)),
            _ => return None,
        })
    }
    unsafe fn show_context(&self, action: Action, anchor: R) {
        self.select(action);
        if let Some(panel) = self.app.borrow_mut().panel.as_mut() {
            panel.place_at(anchor);
        }
    }
    unsafe fn key(&self, key: u16, from_edit: bool) -> bool {
        let mut app = self.app.borrow_mut();
        if app.preferences.light.dragging() {
            if key == VK_ESCAPE {
                app.preferences.light.cancel();
                drop(app);
                if GetCapture() == self.hwnd {
                    ReleaseCapture();
                }
                InvalidateRect(self.hwnd, null(), 0);
                self.island_tick();
            }
            return true;
        }
        if !from_edit && app.brightness_key(key) {
            drop(app);
            InvalidateRect(self.hwnd, null(), 0);
            self.island_tick();
            return true;
        }
        if app.photos.viewer.is_some() && app.panel.is_none() {
            match key {
                VK_ESCAPE => {
                    drop(app);
                    self.select(Action::ClosePhoto);
                }
                VK_TAB => {
                    let next = app.controls.tab(GetKeyState(VK_SHIFT as i32) < 0);
                    let label = next.map(|a| app.spoken(a)).unwrap_or_default();
                    drop(app);
                    SetFocus(self.hwnd);
                    if !label.is_empty() {
                        crate::accessible::notify(self.hwnd, &label);
                    }
                    InvalidateRect(self.hwnd, null(), 0);
                }
                VK_RETURN | VK_SPACE => {
                    let act = app.controls.focus.unwrap_or(Action::ClosePhoto);
                    drop(app);
                    self.select(act);
                }
                VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_HOME | VK_END | VK_PRIOR | VK_NEXT => {
                    let view = &mut app.photos.viewer.as_mut().unwrap().view;
                    let step = if matches!(key, VK_PRIOR | VK_NEXT) {
                        view.area.h * 0.85
                    } else {
                        66.
                    };
                    match key {
                        VK_LEFT => view.pan(step, 0.),
                        VK_RIGHT => view.pan(-step, 0.),
                        VK_UP | VK_PRIOR => view.pan(0., step),
                        VK_HOME => view.pan(0., f32::MAX),
                        VK_END => view.pan(0., f32::MIN),
                        _ => view.pan(0., -step),
                    }
                    InvalidateRect(self.hwnd, null(), 0);
                }
                _ => {}
            }
            return true;
        }
        if app.panel.is_none() && app.route.page == Page::Files && app.file_view.album && !from_edit
        {
            let control = GetKeyState(VK_CONTROL as i32) < 0;
            let action = app.peer.as_ref().and_then(|s| {
                use link::gallery::Pick;
                let g = s.gallery()?;
                let cmd = if key == VK_ESCAPE && app.preview.is_none() {
                    g.back_action()?
                } else if control && key == VK_A && app.preview.is_none() {
                    Pick::All
                } else if control && key == VK_C && g.multi() {
                    Pick::Copy(g.epoch(), None)
                } else if control
                    && key == VK_C
                    && app
                        .preview
                        .as_ref()
                        .is_some_and(|v| v.visual() && !v.is_video())
                {
                    return Some(Action::Preview(inspector::Button::Visual(
                        inspector::MediaButton::CopyOriginal,
                    )));
                } else {
                    return None;
                };
                Some(Action::Files(files::Button::Album(cmd)))
            });
            if let Some(command) = action {
                drop(app);
                self.select(command);
                return true;
            }
        }
        if key == VK_ESCAPE
            && app.panel.is_none()
            && app.file_mode()
            && app.preview.is_none()
            && app.file_view.queue_open()
        {
            drop(app);
            self.select(Action::Files(files::Button::CloseQueue));
            return true;
        }
        if app.panel.is_none() && app.preview.is_some() {
            if !from_edit && GetKeyState(VK_CONTROL as i32) >= 0 && GetKeyState(VK_MENU as i32) >= 0
            {
                if let Some(action) = app.preview.as_ref().and_then(|v| v.visual_key(key)) {
                    drop(app);
                    self.select(action);
                    return true;
                }
            }
            if !from_edit
                && matches!(key, VK_A | VK_C)
                && GetKeyState(VK_CONTROL as i32) < 0
                && GetKeyState(VK_MENU as i32) >= 0
                && app.select_table(key == VK_C)
            {
                drop(app);
                if key == VK_C {
                    self.intent();
                }
                InvalidateRect(self.hwnd, null(), 0);
                return true;
            }
            if key == VK_ESCAPE {
                drop(app);
                self.select(Action::Preview(inspector::Button::Close));
                return true;
            }
            if let Some(view) = app.preview.as_mut().filter(|v| v.full) {
                if !from_edit
                    && matches!(key, VK_PRIOR | VK_NEXT)
                    && GetKeyState(VK_CONTROL as i32) >= 0
                    && GetKeyState(VK_MENU as i32) >= 0
                    && view.page_key(self.hwnd as usize, key == VK_NEXT)
                {
                    InvalidateRect(self.hwnd, null(), 0);
                    return true;
                }
                match key {
                    VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT | VK_LEFT | VK_RIGHT => {
                        let amount = match key {
                            VK_UP => -48.,
                            VK_DOWN => 48.,
                            VK_PRIOR => -view.area.h * 0.9,
                            VK_NEXT => view.area.h * 0.9,
                            VK_LEFT => -134.,
                            _ => 134.,
                        };
                        view.scroll(matches!(key, VK_LEFT | VK_RIGHT), amount);
                        InvalidateRect(self.hwnd, null(), 0);
                        return true;
                    }
                    _ => {}
                }
            }
        }
        if app.controls.drag.is_some() {
            if key == VK_ESCAPE {
                app.controls.cancel_task_drag();
                drop(app);
                self.drag_wake(None);
                if GetCapture() == self.hwnd {
                    ReleaseCapture();
                }
                InvalidateRect(self.hwnd, null(), 0);
            }
            return true;
        }
        if key == VK_ESCAPE
            && app.route.page == Page::Settings
            && app.panel.is_none()
            && app.preferences.showing_storage()
        {
            app.leave_storage();
            drop(app);
            InvalidateRect(self.hwnd, null(), 0);
            return true;
        }
        if app.route.page == Page::Settings
            && app.panel.is_none()
            && matches!(key, VK_HOME | VK_END | VK_PRIOR | VK_NEXT)
        {
            let max = app.controls.max_scroll;
            let y = app.preferences.manual_scroll();
            *y = match key {
                VK_HOME => 0.,
                VK_END => max,
                VK_PRIOR => (*y - 166.).max(0.),
                _ => (*y + 166.).min(max),
            };
            drop(app);
            InvalidateRect(self.hwnd, null(), 0);
            return true;
        }
        if app.route.page == Page::Disk && app.panel.is_none() {
            if !from_edit && app.disk.lens_open() && matches!(key, VK_SPACE | VK_DELETE) {
                let target = [app.controls.focus, app.controls.hot]
                    .into_iter()
                    .find_map(|item| match item {
                        Some(Action::Disk(
                            disk::Button::Row(g, i)
                            | disk::Button::PreviewRow(g, i)
                            | disk::Button::ShowRow(g, i)
                            | disk::Button::RowRecycle(g, i),
                        )) => Some((g, i)),
                        _ => None,
                    });
                if let Some((g, i)) = target {
                    drop(app);
                    let action = if key == VK_SPACE {
                        disk::Button::PreviewRow(g, i)
                    } else {
                        disk::Button::RowRecycle(g, i)
                    };
                    self.select(Action::Disk(action));
                    return true;
                }
            }
            if app.disk.lens_open()
                && (key == VK_ESCAPE && (!from_edit || app.disk.text().is_empty())
                    || key == VK_BACK && !from_edit
                    || key == VK_LEFT && GetKeyState(VK_MENU as i32) < 0)
            {
                drop(app);
                self.select(Action::Disk(disk::Button::Tab(disk::View::Map)));
                return true;
            }
            if app.disk.at_map() && key == VK_ESCAPE && app.disk.map_selection() {
                drop(app);
                self.select(Action::Disk(disk::Button::BackToRank));
                return true;
            }
            if key == VK_ESCAPE && !app.disk.text().is_empty() {
                drop(app);
                self.select(Action::Disk(disk::Button::Clear));
                return true;
            }
            if from_edit && key == VK_RETURN {
                app.disk.submit();
                InvalidateRect(self.hwnd, null(), 0);
                return true;
            }
        }
        if key == VK_ESCAPE && app.calendar_open {
            app.calendar_open = false;
            InvalidateRect(self.hwnd, null(), 0);
            return true;
        }
        if app.panel.is_some() && key == VK_ESCAPE {
            let origin = app.panel.as_ref().and_then(|p| p.return_focus);
            drop(app);
            self.select(Action::ClosePanel);
            // An asynchronously refreshed list can invalidate the invoking
            // control. Rebuild the actual hit map before restoring Tab order.
            if let Some(action) = origin.filter(|_| !self.locked.get()) {
                if self.paint() {
                    let mut state = self.app.borrow_mut();
                    if state.panel.is_none()
                        && !state.switching
                        && state.controls.areas.iter().any(|(a, _)| *a == action)
                    {
                        state.controls.focus = Some(action);
                        InvalidateRect(self.hwnd, null(), 0);
                    }
                }
            }
            return true;
        }
        if from_edit && key == VK_TAB {
            if let Some(minutes) = app.panel.as_ref().and_then(|p| p.clock_typing()) {
                if (!minutes && GetKeyState(VK_SHIFT as i32) >= 0)
                    || (minutes && GetKeyState(VK_SHIFT as i32) < 0)
                {
                    drop(app);
                    self.select(Action::Clock(panel::TimeButton::Field(!minutes)));
                    return true;
                }
            }
        }
        if app.panel.is_some() && from_edit && key == VK_RETURN {
            let action = app.panel.as_ref().unwrap().enter_action();
            drop(app);
            self.select(action);
            return true;
        }
        if from_edit && key == VK_RETURN && app.is_records() && !app.editing_fav() {
            return true;
        }
        if app.panel.is_none() && app.images() && key == VK_ESCAPE {
            let action = if app.photos.viewer.is_some() {
                Action::ClosePhoto
            } else if app.shots.search {
                Action::Shots(history::Button::Search)
            } else if app.shots.query.is_empty() {
                Action::Shots(history::Button::Switch)
            } else {
                Action::Shots(history::Button::Clear)
            };
            drop(app);
            self.select(action);
            return true;
        }
        if app.panel.is_none() && app.is_records() && key == VK_ESCAPE {
            let fav = app.route.page == Page::Favorites;
            let action = app.records.escape(fav);
            if action.is_none() {
                app.controls.areas.clear();
                app.controls.down = None;
            }
            drop(app);
            if let Some(action) = action {
                self.select(Action::Record(action));
            } else {
                SetFocus(self.hwnd);
                InvalidateRect(self.hwnd, null(), 0);
            }
            return true;
        }
        if key == VK_ESCAPE && app.panel.is_none() && app.file_mode() && !app.file_view.album {
            let action = if !app.file_view.query.is_empty() {
                Some(files::Button::Clear)
            } else if app.file_view.search {
                Some(files::Button::Search)
            } else {
                None
            };
            if let Some(action) = action {
                drop(app);
                self.select(Action::Files(action));
                return true;
            }
        }
        // Restore the original list navigation only when no editor or
        // overlay owns input. Keep the row, its scroll and reader in sync.
        if !from_edit
            && app.route.page == Page::Todo
            && app.loaded
            && !app.busy
            && !app.switching
            && !app.pending
            && app.panel.is_none()
            && app.preview.is_none()
            && app.editing.is_none()
            && !app.calendar_open
            && app.controls.drag.is_none()
            && GetKeyState(VK_CONTROL as i32) >= 0
            && GetKeyState(VK_MENU as i32) >= 0
            && GetKeyState(VK_LWIN as i32) >= 0
            && GetKeyState(VK_RWIN as i32) >= 0
        {
            if matches!(key, VK_UP | VK_DOWN) && !app.visible.is_empty() {
                if let Some(viewport) = app.controls.task_list {
                    let forward = key == VK_DOWN;
                    let last = app.visible.len() - 1;
                    let index = app
                        .controls
                        .focus
                        .and_then(|f| editing::row_index(Some(f)))
                        .and_then(|i| app.visible.iter().position(|x| *x == i));
                    let at = if forward {
                        index.map_or(0, |n| (n + 1).min(last))
                    } else {
                        index.map_or(last, |n| n.saturating_sub(1))
                    };
                    let action = Action::Revise(app.visible[at]);
                    let top = app.task_offsets[at];
                    let end = app.task_offsets[at + 1].min(top + viewport.h);
                    app.scroll = app.scroll.min(top).max(end - viewport.h).max(0.);
                    app.controls.focus = Some(action);
                    let label = app.spoken(action);
                    drop(app);
                    self.focused
                        .borrow_mut()
                        .update(self.hwnd, "Mori", &label, || label.clone());
                    InvalidateRect(self.hwnd, null(), 0);
                    return true;
                }
            }
            if let Some(Action::Revise(i)) = app.controls.focus {
                if matches!(key, VK_SPACE | VK_E) && app.visible.contains(&i) {
                    if key == VK_SPACE && app.checklists.get(i).is_some() {
                        return true;
                    }
                    drop(app);
                    self.select(if key == VK_SPACE {
                        Action::Toggle(i)
                    } else {
                        Action::Revise(i)
                    });
                    return true;
                }
            }
        }
        let a = match key {
            VK_APPS | VK_F10
                if !from_edit && (key == VK_APPS || GetKeyState(VK_SHIFT as i32) < 0) =>
            {
                let Some((target, b, origin)) = app.controls.focus.and_then(|focus| {
                    let b = app.controls.areas.iter().find(|v| v.0 == focus)?.1;
                    Some((Self::context_action(&app, focus)?, b, focus))
                }) else {
                    return false;
                };
                drop(app);
                self.show_context(target, b);
                if let Some(menu) = self
                    .app
                    .borrow_mut()
                    .panel
                    .as_mut()
                    .filter(|v| v.floating_menu())
                {
                    menu.return_focus = Some(origin);
                }
                return true;
            }
            VK_TAB => {
                if from_edit {
                    app.controls.focus = Some(Action::Edit)
                }
                let a = app.controls.tab(GetKeyState(VK_SHIFT as i32) < 0);
                let label = a.map(|action| app.spoken(action)).unwrap_or_default();
                drop(app);
                if matches!(a, Some(Action::Edit | Action::Record(Button::Field(_)))) {
                    self.select(a.unwrap())
                } else {
                    SetFocus(self.hwnd);
                    self.focused
                        .borrow_mut()
                        .update(self.hwnd, "Mori", &label, || label.clone());
                }
                InvalidateRect(self.hwnd, null(), 0);
                return true;
            }
            VK_ESCAPE => {
                app.controls.focus = None;
                if app.editing.is_some() && app.route.page == Page::Todo {
                    drop(app);
                    self.select(Action::Cancel);
                    return true;
                }
                if app.pending && app.route.page == Page::Todo {
                    app.activate(Action::Pending)
                }
                drop(app);
                SetFocus(self.hwnd);
                InvalidateRect(self.hwnd, null(), 0);
                return true;
            }
            VK_RETURN if from_edit && app.editing_fav() => Some(Action::Record(Button::Save)),
            VK_RETURN if from_edit && app.route.page == Page::Todo => Some(Action::Save),
            VK_SPACE | VK_RETURN => app
                .controls
                .focus
                .filter(|a| app.controls.areas.iter().any(|v| v.0 == *a))
                .and_then(|a| match a {
                    Action::Files(files::Button::Row(id)) if key == VK_RETURN => {
                        app.transfer_enter(id).map(Action::Files)
                    }
                    _ => Some(a),
                }),
            _ => None,
        };
        drop(app);
        if let Some(a) = a {
            self.select(a);
            true
        } else {
            false
        }
    }
    unsafe fn message(&self, msg: u32, wp: usize, lp: isize) -> Option<isize> {
        let w = self.hwnd;
        let raw = self.chrome.get();
        let mut answer = 0;
        if !raw.is_null() && mori_chrome_message(raw, msg, wp, lp, &mut answer) != 0 {
            return Some(answer);
        }
        match msg {
            WM_GETOBJECT => return self.object(wp, lp),
            island::OBJECT => return self.island_object(wp as HWND, lp as usize),
            island::FOCUS | island::INVOKE | island::KEY | island::LOST => {
                self.island_access(wp as HWND, msg, lp);
                return Some(0);
            }
            automation::PERFORM => {
                self.access_action(wp as u32, lp != 0);
                return Some(0);
            }
            WM_MOVE => {
                if let Ok(mut clock) = self.clock.try_borrow_mut() {
                    clock.refresh_period(w, false);
                }
                if let Ok(app) = self.app.try_borrow() {
                    self.update_access(&app);
                }
                return None;
            }
            WM_SHOWWINDOW if wp == 0 => {
                self.edit_face.reset();
                KillTimer(w, CONCEAL);
                self.excerpt.clear();
                KillTimer(w, PAIRING);
                if let Ok(mut app) = self.app.try_borrow_mut() {
                    app.records.conceal();
                    app.records.release_images();
                    if app.panel.as_ref().is_some_and(Panel::waiting_for_phone) {
                        app.activate(Action::ClosePanel);
                    }
                    app.dismiss_viewer();
                    app.photos.viewer = None;
                    app.photos.reset_cache();
                    app.shots.release_images();
                    app.draft_files.reset();
                    app.disk.visibility(false);
                    app.file_view.clear_images()
                }
                self.clear_access();
                return None;
            }
            WM_SHOWWINDOW if wp != 0 => {
                if let Ok(mut app) = self.app.try_borrow_mut() {
                    app.disk.visibility(true);
                }
                return None;
            }
            WM_ERASEBKGND => return Some(1),
            launch::TOGGLE => {
                if wp != 0 && (GetForegroundWindow() != wp as HWND
                    || lp as usize != bindings::press_epoch())
                {
                    return Some(0);
                }
                if self
                    .bindings
                    .active
                    .get()
                    .is_some_and(|b| b.shortcut == settings::Shortcut::DoubleCtrl)
                    && self.app.borrow().preferences.recording.is_none()
                {
                    self.toggle_launcher()
                }
                return Some(0);
            }
            island::ANIMATE | island::POINTER => {
                self.island_wake(wp as HWND, msg == island::ANIMATE);
                return Some(0);
            }
            island::SURFACE_LOST => {
                self.relocate_island(wp as HWND);
                return Some(0);
            }
            WM_TIMER if wp == island::STEP => {
                self.island_tick();
                return Some(0);
            }
            island::cards::PUMP => {
                if lp == 3 {
                    self.board_scale_changed(wp as HWND);
                } else if lp == 2 {
                    self.board_deactivated(wp as HWND)
                } else {
                    self.pump_board(wp as HWND, lp != 0);
                }
                return Some(0);
            }
            island::DRAG => {
                self.island_drag(wp as HWND);
                return Some(0);
            }
            island::cards::DROP => {
                self.board_drop(lp as HWND, wp);
                return Some(0);
            }
            island::OUTSIDE => {
                self.island_outside(wp as HWND, lp);
                return Some(0);
            }
            island::CAPTURE_END => {
                self.island_release_capture(wp as HWND);
                return Some(0);
            }
            island::STATUS | island::WHEEL => {
                self.device_event(wp, (msg == island::WHEEL).then_some(lp));
                return Some(0);
            }
            island::DOWN | island::UP | island::GREET_DOWN | island::GREET_UP => {
                self.island_press(
                    wp as HWND,
                    matches!(msg, island::DOWN | island::GREET_DOWN),
                    matches!(msg, island::GREET_DOWN | island::GREET_UP),
                    lp,
                );
                return Some(0);
            }
            screen::media::FINISHED => {
                self.end_media(wp as HWND);
                return Some(0);
            }
            screen::PIN_MOVE => {
                self.move_pin_to_shelf(wp as HWND, lp as u32);
                return Some(0);
            }
            screen::RETIRED => {
                self.screen.retired(wp as HWND);
                return Some(0);
            }
            screen::COMMAND => {
                self.surface_command(lp as HWND, wp);
                return Some(0);
            }
            WM_HOTKEY if self.screen.slot(wp).is_some() => {
                if !self.locked.get() && !self.record_key((lp >> 16) as u16, lp as u16 & 15) {
                    if let Some(slot) = self.screen.slot(wp) {
                        if slot == 2 {
                            self.recall_pin()
                        } else {
                            self.screen_action(slot)
                        }
                    }
                }
                return Some(0);
            }
            WM_HOTKEY if self.bindings.matches(wp) => {
                if !self.locked.get() && !self.record_key((lp >> 16) as u16, lp as u16 & 15) {
                    self.toggle_launcher();
                }
                return Some(0);
            }
            WM_TIMER if wp == launch::RETIRE_FRAME => {
                self.launcher.discard_frame(w);
                self.release_idle_pages();
                return Some(0);
            }
            launch::PUMP => {
                self.pump_launcher(wp as HWND);
                return Some(0);
            }
            launch::LOST => {
                let popup = self.launcher.current();
                if !popup.is_null()
                    && popup == wp as HWND
                    && (lp == launch::CLOSE
                        || GetForegroundWindow() != popup
                        || lp == launch::OUTSIDE && !crate::window::native_composing(popup))
                {
                    self.launcher.close(false)
                }
                return Some(0);
            }
            quick::DONE => {
                self.reply_launcher();
                return Some(0);
            }
            crate::translation::worker::RESULT => {
                if !self.locked.get() {
                    self.selection.translated(w, Some(wp));
                }
                return Some(0);
            }
            WM_TIMER if wp == crate::translation::worker::TIMEOUT => {
                self.selection.translated(w, None);
                return Some(0);
            }
            WM_TIMER if matches!(wp, selection::FEEDBACK_TIMER | selection::COPY_TIMER) => {
                if !self.locked.get() && !self.app.borrow().switching {
                    self.selection.timer(w, wp);
                } else {
                    self.selection.dismiss()
                }
                return Some(0);
            }
            quick_task::FORM => {
                if !self.locked.get() && !self.app.borrow().switching && self.quick_task.accepts(wp)
                {
                    self.form_command(lp as usize);
                }
                return Some(0);
            }
            bindings::GESTURE
            | selection::READ_AVAILABLE
            | selection::COPY_DONE
            | selection::READY_TEXT
            | selection::PACK_READY
            | selection::SIGNAL => {
                self.selection_message(msg, wp, lp);
                return Some(0);
            }
            tray::UPDATE_EXIT => {
                if !self.locked.get()
                    && self.app.try_borrow().is_ok_and(|app| app.loaded)
                    && tray::update_requested(wp)
                {
                    DestroyWindow(self.hwnd);
                }
                return Some(0);
            }
            tray::ACTIVATE => {
                self.reveal(true);
                return Some(0);
            }
            tray::CALLBACK => {
                self.tray_event(wp, lp);
                return Some(0);
            }
            n if n != 0 && n == self.tray.restart => {
                self.relocate_island(null_mut());
                self.restart_tray();
                return Some(0);
            }
            WM_TIMER if wp == tray::RETRY_ICON => {
                self.retry_tray();
                return Some(0);
            }
            WM_CLOSE => {
                let background = {
                    let a = self.app.borrow();
                    a.loaded && a.preferences.run.tray
                };
                if background {
                    self.hide_to_tray();
                    return Some(0);
                }
                return None;
            }
            WM_PAINT if self.tray.hidden.get() => {
                ValidateRect(w, null());
                return Some(0);
            }
            disk::LIVE => {
                let mut app = self.app.borrow_mut();
                if self.locked.get() || app.route.page != Page::Disk || !app.disk.live() {
                    return Some(0);
                }
                app.controls.down = None;
                app.controls.hot = None;
                app.controls.areas.clear();
            }
            disk::READY_DISK => {
                let mut app = self.app.borrow_mut();
                if self.locked.get() {
                    return Some(0);
                }
                if app.route.page != Page::Disk {
                    app.disk.finish_away(wp);
                    return Some(0);
                }
                if app.disk.receive(wp) {
                    app.controls.down = None;
                    app.controls.hot = None;
                    app.controls.areas.clear();
                }
            }
            WM_TIMER if wp == disk::TYPING => {
                KillTimer(w, disk::TYPING);
                if !self.locked.get() {
                    self.app.borrow_mut().disk.submit()
                }
            }
            history::THUMB_READY => {
                if !self.locked.get()
                    && (self.app.borrow().images()
                        || matches!(self.app.borrow().route.page, Page::Favorites | Page::Todo))
                {
                    InvalidateRect(w, null(), 0);
                }
                return Some(0);
            }
            inspector::MOVIE_FRAME => {
                if !self.locked.get()
                    && self
                        .app
                        .borrow_mut()
                        .preview
                        .as_mut()
                        .is_some_and(inspector::Inspector::next_frame)
                {
                    if IsIconic(w) == 0 {
                        InvalidateRect(w, null(), 0);
                    }
                }
                return Some(0);
            }
            WM_TIMER if wp == inspector::READ_HINT => {
                let mut app = self.app.borrow_mut();
                if let Some(view) = app.preview.as_mut().filter(|view| view.pending_hint()) {
                    // A stale WM_TIMER may precede a replacement preview.
                    if !view.hint_due() {
                        return Some(0);
                    }
                    if !self.locked.get() {
                        InvalidateRect(w, null(), 0);
                    }
                }
                KillTimer(w, wp);
                return Some(0);
            }
            inspector::READY => {
                if !self.locked.get() {
                    self.app.borrow_mut().document_ready();
                    InvalidateRect(w, null(), 0);
                }
                return Some(0);
            }
            files::CHANGED => {
                if let Ok(mut state) = self.island.try_borrow_mut() {
                    state.transfer.refresh = true;
                }
                if let Ok(mut a) = self.app.try_borrow_mut() {
                    a.board_change();
                    if !a.file_mode() {
                        return Some(0);
                    }
                }
            }
            notifications::CHANGED => {
                if !self.locked.get() && self.app.borrow().route.page == Page::Settings {
                    InvalidateRect(w, null(), 0);
                }
                return Some(0);
            }
            link::SELECT_DEVICE => {
                if !self.locked.get() {
                    self.read_input();
                    if self.app.borrow_mut().requested_switch() {
                        self.clear_device_context();
                        self.sync_editor(true);
                        InvalidateRect(w, null(), 0);
                    }
                }
            }
            link::CHANGED => {
                if !self.locked.get() {
                    self.app.borrow_mut().refresh_connection();
                    self.sync_notifications(false);
                    if !self.tray.hidden.get() && IsIconic(w) == 0
                        || self.app.borrow().preview.is_some()
                    {
                        self.app.borrow_mut().sync_gallery_viewer();
                        if matches!(
                            self.app.borrow().intent,
                            Some(Intent::PhoneFile(..) | Intent::PhoneFiles(..))
                        ) {
                            self.intent();
                        }
                    }
                    {
                        let a = self.app.borrow();
                        self.launcher.connection_changed(&a);
                        if let Some(peer) = a.peer.as_ref().filter(|_| !a.switching) {
                            self.dock
                                .borrow_mut()
                                .receive(w, peer, a.preferences.run.otp_sound);
                        }
                    }
                    if self.input_pending.get() {
                        self.read_input()
                    }
                    let prompt = self.app.borrow_mut().phone_prompts();
                    if prompt {
                        let showing = self.app.borrow().panel.is_some();
                        if showing && self.tray.hidden.get() {
                            self.reveal(false)
                        }
                        self.sync_editor(true);
                        if showing && GetForegroundWindow() != w {
                            FlashWindowEx(&FLASHWINFO {
                                cbSize: size_of::<FLASHWINFO>() as u32,
                                hwnd: w,
                                dwFlags: FLASHW_TRAY,
                                uCount: 3,
                                dwTimeout: 0,
                            });
                        }
                    }
                }
            }
            WM_WTSSESSION_CHANGE => match wp {
                7 => {
                    self.locked.set(true);
                    self.app.borrow_mut().recent_saves = Default::default();
                    self.tag.clear();
                    self.app.borrow_mut().task_rail = Default::default();
                    self.edit_face.reset();
                    self.cancel_tap();
                    self.app.borrow_mut().leave_storage();
                    self.phone_copy.borrow_mut().take();
                    self.excerpt.clear();
                    self.app.borrow_mut().calendar_open = false;
                    self.clear_access();
                    self.reader.borrow_mut().clear();
                    self.focused.borrow_mut().clear();
                    self.app.borrow_mut().notifications.stop();
                    self.app.borrow_mut().notification_change = None;
                    self.stop_island();
                    self.bindings.stop(w);
                    self.screen.stop(w);
                    self.launcher.shutdown(w);
                    self.quick_task.dismiss();
                    self.selection.shutdown();
                    self.dock.borrow_mut().reset(w);
                    self.privacy
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    KillTimer(w, CAPTURE);
                    KillTimer(w, TASK_DRAG);
                    self.sequence.set(0);
                    self.clock.borrow_mut().cancel(w);
                    ShowWindow(self.edit, SW_HIDE);
                    self.canvas.borrow_mut().take();
                    let mut app = self.app.borrow_mut();
                    app.photos.viewer = None;
                    app.photos.reset_cache();
                    app.disk.leave();
                    app.shots.lock();
                    app.draft_files.reset();
                    app.file_view.clear_images();
                    app.preview = None;
                    app.records.close_private();
                    app.records.clear_places();
                    app.records.release_images();
                    KillTimer(w, CONCEAL);
                    app.cancel_removals();
                    KillTimer(w, REMOVE_CLIPS);
                    app.close_connections();
                    app.controls = Controls::default();
                    app.panel = None;
                    app.intent = None;
                    app.records.token = app.records.token.wrapping_add(1);
                    app.records.saving = false;
                    app.records.writing = false;
                    drop(app);
                    self.sync_editor(true);
                    KillTimer(w, ALARM);
                }
                8 => {
                    self.locked.set(false);
                    self.display_changed();
                    self.app.borrow_mut().resume_session();
                    self.sync_notifications(false);
                    if self.monitor.get() {
                        self.start_island()
                    }
                    if !cfg!(test) {
                        self.app.borrow_mut().shot(history::Op::Restore)
                    }
                    self.sync_bindings();
                    self.resume_tray();
                    {
                        let mut app = self.app.borrow_mut();
                        if app.route.page == Page::Disk {
                            app.disk.enter()
                        }
                    }
                    self.refresh_alarm_clock();
                    self.app.borrow_mut().request_library(library::Op::Open);
                }
                _ => return Some(0),
            },
            WM_PAINT if self.locked.get() => {
                let mut ps = zeroed();
                let dc = BeginPaint(w, &mut ps);
                FillRect(dc, &ps.rcPaint, GetStockObject(BLACK_BRUSH) as HBRUSH);
                EndPaint(w, &ps);
                return Some(0);
            }
            WM_CLIPBOARDUPDATE => {
                if self
                    .phone_copy
                    .borrow()
                    .as_ref()
                    .is_some_and(|(n, _)| *n != GetClipboardSequenceNumber())
                {
                    self.phone_copy.borrow_mut().take();
                }
                if self.monitor.get() && !self.locked.get() {
                    let seq = GetClipboardSequenceNumber();
                    if clip::suppressed(seq) {
                        return Some(0);
                    }
                    self.sequence.set(seq);
                    if let Ok(app) = self.app.try_borrow() {
                        if let Some(peer) = &app.peer {
                            peer.copied(self.sequence.get());
                        }
                    }
                    SetTimer(w, CAPTURE, 80, None);
                }
                return Some(0);
            }
            dock::ADVANCE => self.arm_alarm(),
            WM_TIMER if wp == dock::TICK => {
                if !self.locked.get() {
                    let (motion, pending) = {
                        let a = self.app.borrow();
                        (a.motion, a.busy)
                    };
                    let space = self
                        .island
                        .try_borrow()
                        .map_or(dock::Space::InUse, |island| island.notice_space());
                    let changed = {
                        let mut dock = self.dock.borrow_mut();
                        let was = dock.occupied();
                        dock.tick(w, motion, pending, space);
                        was != dock.occupied()
                    };
                    if changed {
                        // Hand the slot back on the next frame, not on the idle timer.
                        SetTimer(w, island::STEP, 1, None);
                    }
                }
                return Some(0);
            }
            dock::CLICK if !self.locked.get() => {
                use crate::mori_island::reminder::Hit;
                if self.dock.borrow_mut().private_action(w, wp, lp) {
                    return Some(0);
                }
                let mut a = self.app.borrow_mut();
                let Some(hit) = self.dock.borrow().action(wp, lp, a.alarm.as_ref()) else {
                    return Some(0);
                };
                let Some(alarm) = a
                    .alarm
                    .clone()
                    .filter(|v| !a.busy && v.at <= planner::now())
                else {
                    return Some(0);
                };
                match hit {
                    Hit::Complete | Hit::Snooze => {
                        a.answer_alarm(
                            alarm,
                            if hit == Hit::Complete {
                                "complete"
                            } else {
                                "snooze"
                            },
                        );
                        if a.busy {
                            self.dock.borrow_mut().requested = Some(hit);
                        }
                    }
                    Hit::Open => {
                        drop(a);
                        self.read_input();
                        let moved = self.app.borrow_mut().open_alarm(&alarm);
                        if moved {
                            self.dock.borrow_mut().viewed(w, wp);
                            self.sync_editor(true);
                        }
                        self.reveal(true);
                    }
                    Hit::None => {}
                }
            }
            WM_TIMER if wp == ALARM => {
                KillTimer(w, ALARM);
                self.refresh_alarm_clock();
            }
            WM_TIMER if wp == screen::PIN_NOTICE => {
                self.screen.clear_pin_notice();
                return Some(0);
            }
            WM_TIMER if wp == CAPTURE => {
                KillTimer(w, CAPTURE);
                let seq = self.sequence.replace(0);
                let app = self.app.borrow();
                if !self.locked.get()
                    && app.loaded
                    && !app.switching
                    && seq != 0
                    && !clip::suppressed(seq)
                    && seq == GetClipboardSequenceNumber()
                {
                    let token = if app.route.page == Page::Clipboard {
                        app.records.token
                    } else {
                        0
                    };
                    app.worker.send(Command::Library(library::Request {
                        page: Page::Clipboard,
                        token,
                        op: library::Op::Capture(
                            seq,
                            self.privacy.clone(),
                            self.privacy.load(std::sync::atomic::Ordering::SeqCst),
                        ),
                    }));
                }
                return Some(0);
            }
            WM_TIMER if wp == FILE_TAP => {
                KillTimer(w, FILE_TAP);
                let act = self.app.borrow_mut().finish_transfer_click();
                if !self.locked.get() && !self.tray.hidden.get() {
                    if let Some(button) = act {
                        self.select(Action::Files(button));
                    }
                }
                return Some(0);
            }
            WM_TIMER if wp == PENDING_TAP => {
                KillTimer(w, PENDING_TAP);
                if let Some((revision, i, _, _)) = self.pending_tap.take() {
                    let valid = {
                        let app = self.app.borrow();
                        !self.locked.get()
                            && !self.tray.hidden.get()
                            && app.pending
                            && app.panel.is_none()
                            && !app.busy
                            && app.route.page == Page::Todo
                            && app.deck_revision == revision
                            && app.controls.down.is_none()
                            && app.visible.contains(&i)
                    };
                    if valid {
                        self.select(Action::PendingDay(i))
                    }
                }
                return Some(0);
            }
            WM_TIMER if wp == TASK_DRAG => {
                self.drag_wake(None);
                let mut app = self.app.borrow_mut();
                let Some(d) = app.controls.drag else {
                    return Some(0);
                };
                if self.locked.get() || GetCapture() != w {
                    app.controls.cancel_task_drag()
                } else {
                    self.drag_wake(app.move_task_drag(d.point, Instant::now()))
                }
            }
            WM_TIMER if wp == PAIRING => {
                let active = !self.locked.get()
                    && self
                        .app
                        .borrow()
                        .panel
                        .as_ref()
                        .is_some_and(Panel::waiting_for_phone);
                if !active {
                    KillTimer(w, PAIRING);
                } else {
                    if self.app.borrow_mut().nearby_request() {
                        self.sync_editor(true);
                    }
                    if self
                        .app
                        .borrow()
                        .panel
                        .as_ref()
                        .is_some_and(|p| p.pairing.is_some())
                    {
                        InvalidateRect(w, null(), 0);
                    }
                }
                return Some(0);
            }
            WM_TIMER if wp == LINK_RETRY => {
                KillTimer(w, LINK_RETRY);
                if !self.locked.get() {
                    self.app.borrow_mut().retry_listener(false);
                    self.arm_link_retry();
                }
                return Some(0);
            }
            WM_TIMER if wp == REMOVE_CLIPS => {
                KillTimer(w, REMOVE_CLIPS);
                if !self.locked.get() {
                    let mut app = self.app.borrow_mut();
                    if let Some(delay) = app.commit_removals(Instant::now(), self.privacy.clone()) {
                        if SetTimer(w, REMOVE_CLIPS, delay.min(1000), None) == 0 {
                            app.cancel_removals();
                            app.error = Some("未能完成删除，记录已保留。");
                        }
                    }
                    if app.route.page == Page::Clipboard
                        && IsWindowVisible(w) != 0
                        && IsIconic(w) == 0
                    {
                        InvalidateRect(w, null(), 0);
                    }
                }
                return Some(0);
            }
            WM_TIMER if wp == TASK_HIGHLIGHT => {
                KillTimer(w, TASK_HIGHLIGHT);
                let mut app = self.app.borrow_mut();
                if app.saved_task_position.is_some() || app.located_task.take().is_none() {
                    return Some(0);
                }
            }
            WM_TIMER if wp == FILE_HIGHLIGHT => {
                KillTimer(w, FILE_HIGHLIGHT);
            }
            WM_TIMER if wp == CONCEAL => {
                KillTimer(w, CONCEAL);
                let mut app = self.app.borrow_mut();
                let now = Instant::now();
                if app.records.expire_disclosure(now) {
                    app.controls.down = None;
                    app.controls.areas.clear();
                } else if let Some(delay) = app.records.disclosure_delay(now) {
                    if SetTimer(w, CONCEAL, delay, None) == 0 {
                        app.records.conceal();
                    }
                }
            }
            WM_TIMER if wp == FEEDBACK => {
                KillTimer(w, FEEDBACK);
                self.app.borrow_mut().shots.copied = None;
                self.app.borrow_mut().records.feedback = None;
                self.app.borrow_mut().copied_task = None;
            }
            WM_KEYDOWN | MOVE_FOCUS | WM_LBUTTONDOWN | WM_LBUTTONUP if self.locked.get() => {
                return Some(0)
            }
            WM_PAINT => {
                let mut ps = zeroed();
                BeginPaint(w, &mut ps);
                let ok = self.paint();
                EndPaint(w, &ps);
                if !ok && !self.paint_failed.replace(true) {
                    InvalidateRect(w, null(), 0);
                }
                if ok {
                    self.paint_failed.set(false)
                }
                return Some(0);
            }
            FRAME => self.clock.borrow_mut().consumed(),
            WM_TIMER if wp == TIMER_FRAME => {
                KillTimer(w, TIMER_FRAME);
                self.clock.borrow_mut().consumed()
            }
            WM_SIZE => {
                if let Ok(mut app) = self.app.try_borrow_mut() {
                    app.disk
                        .visibility(wp != SIZE_MINIMIZED as usize && IsWindowVisible(w) != 0);
                }
                if wp == SIZE_MINIMIZED as usize {
                    KillTimer(w, CONCEAL);
                    if let Ok(mut app) = self.app.try_borrow_mut() {
                        app.records.conceal();
                        app.photos.release_hidden_tiles();
                        app.shots.release_images();
                        app.records.release_images();
                        app.draft_files.clear_bitmaps();
                        app.file_view.release_surfaces();
                        if app.file_view.album {
                            if let Some(mut gallery) =
                                app.peer.as_ref().and_then(|peer| peer.gallery())
                            {
                                gallery.suspend_tiles();
                            }
                        }
                        if let Some(view) = app.preview.as_mut() {
                            view.picture.replace_pixels();
                            view.pause_video();
                        }
                    }
                    self.clear_access();
                    self.clock.borrow_mut().cancel(w);
                    self.canvas.borrow_mut().take();
                }
            }
            WM_DPICHANGED if lp != 0 => {
                let p = *(lp as *const RECT);
                SetWindowPos(
                    w,
                    null_mut(),
                    p.left,
                    p.top,
                    p.right - p.left,
                    p.bottom - p.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                if let Ok(mut clock) = self.clock.try_borrow_mut() {
                    clock.refresh_period(w, false);
                }
            }
            WM_EXITSIZEMOVE => {
                if let Ok(mut clock) = self.clock.try_borrow_mut() {
                    clock.refresh_period(w, false);
                }
                return None;
            }
            WM_TIMER if wp == DISPLAY_SETTLED => {
                self.refresh_displays();
                return Some(0);
            }
            WM_DISPLAYCHANGE => {
                self.display_changed();
                return None;
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED | WM_TIMECHANGE | WM_POWERBROADCAST => {
                if msg == WM_SETTINGCHANGE {
                    crate::window::refresh_wheel_lines();
                    if wp == SPI_SETWORKAREA as usize {
                        self.display_changed();
                    }
                }
                if msg == WM_POWERBROADCAST {
                    link::network_changed();
                    // PBT_APMRESUMEAUTOMATIC and PBT_APMRESUMESUSPEND.
                    if matches!(wp, 18 | 7) && !self.locked.get() {
                        self.display_changed();
                        self.app.borrow_mut().retry_listener(true);
                    }
                }
                self.refresh_alarm_clock();
            }
            WM_KILLFOCUS => {
                if let Ok(mut field) = self.focused.try_borrow_mut() {
                    field.clear()
                }
                return None;
            }
            WM_ACTIVATE if wp & 0xffff == WA_INACTIVE as usize => {
                self.cancel_tap();
                if let Ok(mut field) = self.focused.try_borrow_mut() {
                    field.clear()
                }
                self.drag_wake(None);
                if let Ok(mut app) = self.app.try_borrow_mut() {
                    // A release delivered after Alt+Tab must not activate the
                    // control that was pressed in the previous foreground.
                    let pointer = app.preferences.light.cancel()
                        || app.controls.down.is_some()
                        || app.controls.hot.is_some()
                        || app.controls.wheel_pointer.is_some();
                    app.controls.down = None;
                    app.controls.hot = None;
                    app.controls.wheel_pointer = None;
                    app.controls.cancel_task_drag();
                    app.controls.scrollbar.cancel();
                    app.controls.rail_bar.cancel();
                    let was_recording = app.preferences.recording.take().is_some();
                    KillTimer(w, CONCEAL);
                    let popup = app.panel.as_ref().is_some_and(|p| p.anchor.is_some());
                    if popup {
                        app.panel_action(Action::ClosePanel);
                        app.controls.focus = None;
                        app.controls.hot = None;
                    }
                    if app.records.conceal() || popup || was_recording || pointer {
                        app.controls.areas.clear();
                        InvalidateRect(w, null(), 0);
                    }
                    drop(app);
                    if popup {
                        self.sync_editor(true);
                    }
                }
                return None;
            }
            WM_ACTIVATE if wp & 0xffff != WA_INACTIVE as usize => {
                self.update_system();
                return None;
            }
            READY => {
                self.clear_access();
                if self.app.borrow().submitted.is_some()
                    || self.input_pending.get() && !self.composing.get()
                {
                    self.read_input();
                }
                let mut clear = self.app.borrow_mut().receive();
                self.app.borrow_mut().restore_link();
                self.arm_link_retry();
                self.editor_receipt();
                if !matches!(self.app.borrow().intent, Some(Intent::NotificationAccess)) {
                    self.sync_notifications(false);
                }
                self.sync_bindings();
                self.finish_startup();
                {
                    let a = self.app.borrow();
                    // A translation worker has the same executable but never
                    // owns a workspace. Signal only after profile loading.
                    if !cfg!(test) && a.loaded && self.ready.get().is_null() && self.monitor.get() {
                        let name = wide(&format!(
                            r"Local\Mori.Native.Ready.{}",
                            windows_sys::Win32::System::Threading::GetCurrentProcessId()
                        ));
                        let ready = windows_sys::Win32::System::Threading::CreateEventW(
                            null(),
                            1,
                            1,
                            name.as_ptr(),
                        );
                        self.ready.set(ready);
                    }
                    if !a.busy {
                        self.dock.borrow_mut().resolved(w, a.error.is_some());
                    }
                }
                if let Some(hub) = &self.app.borrow().transfers {
                    hub.attach(w as usize)
                }
                if self.locked.get() {
                    let mut a = self.app.borrow_mut();
                    a.panel = None;
                    a.intent = None;
                    clear = true;
                }
                {
                    let mut app = self.app.borrow_mut();
                    if self.locked.get()
                        || !cfg!(test) && (GetForegroundWindow() != w || self.tray.hidden.get())
                    {
                        app.records.conceal();
                    } else if let Some(delay) = app.records.disclosure_delay(Instant::now()) {
                        if SetTimer(w, CONCEAL, delay, None) == 0 {
                            app.records.conceal();
                        }
                    }
                }
                let todo = self.app.borrow().route.page == Page::Todo;
                self.intent();
                self.sync_editor(clear);
                let resume = self.app.borrow_mut().resume_click();
                if !self.locked.get() && !self.tray.hidden.get() {
                    if let Some((a, arrival)) = resume {
                        self.select(a);
                        if let (Action::Page(page), Some(arrival)) = (a, arrival) {
                            self.launcher_arrival(page, arrival);
                        }
                    }
                }
                self.arm_alarm();
                if !todo && self.app.borrow().records.feedback.is_some() {
                    SetTimer(w, FEEDBACK, 1500, None);
                }
            }
            WM_CTLCOLORSTATIC if lp != 0 && lp == self.excerpt.window.get() as isize => {
                return Some(self.excerpt.colors(wp as HDC, self.dark.get()));
            }
            EXCERPT_KEY => {
                if !self.locked.get() && lp != 0 && lp == self.excerpt.window.get() as isize {
                    let current = self.app.borrow().controls.excerpt;
                    if let Some((i, _, _)) = current {
                        if wp == VK_ESCAPE as usize {
                            self.select(match i {
                                ui::ExcerptSource::History(index) => {
                                    Action::Record(Button::Expand(index))
                                }
                                ui::ExcerptSource::Document => {
                                    Action::Preview(inspector::Button::Close)
                                }
                            });
                        } else {
                            SetFocus(w);
                            self.key(VK_TAB, false);
                        }
                    }
                }
                return Some(0);
            }
            tag_field::KEY => {
                if self.locked.get() || lp != self.tag.window.get() as isize || !self.tag.active() {
                    return Some(0);
                }
                if wp as u16 == VK_RETURN {
                    self.select(Action::CreateLabel);
                } else {
                    SetFocus(w);
                    self.app.borrow_mut().controls.focus = Some(Action::NewLabel);
                    if wp as u16 == VK_TAB {
                        self.key(VK_TAB, false);
                    }
                }
                InvalidateRect(w, null(), 0);
                return Some(0);
            }
            WM_COMMAND
                if lp != 0
                    && lp == self.tag.window.get() as isize
                    && wp >> 16 == EN_CHANGE as usize =>
            {
                self.tag.changed(self);
                return Some(0);
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC
                if lp != 0 && lp == self.tag.window.get() as isize =>
            {
                let p = Colors::new(self.dark.get());
                SetTextColor(wp as HDC, bgr(p.ink));
                SetBkColor(wp as HDC, bgr(p.paper));
                SetDCBrushColor(wp as HDC, bgr(p.paper));
                return Some(GetStockObject(DC_BRUSH) as isize);
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC if lp == self.edit as isize => {
                let p = Colors::new(self.dark.get());
                let dc = wp as HDC;
                SetTextColor(dc, bgr(p.ink));
                let background = self.edit_tint.get().unwrap_or(p.paper);
                SetBkColor(dc, bgr(background));
                SetDCBrushColor(dc, bgr(background));
                return Some(GetStockObject(DC_BRUSH) as isize);
            }
            WM_COMMAND if lp == self.edit as isize && wp >> 16 == EN_CHANGE as usize => {
                self.edit_face.changed();
                InvalidateRect(self.edit, null(), 0);
                if !self.input_pending.replace(true) && PostMessageW(w, TEXT_CHANGED, 0, 0) == 0 {
                    self.input_pending.set(false);
                }
                return Some(0);
            }
            TEXT_CHANGED => {
                self.input_pending.set(false);
                self.read_input();
            }
            WM_SYSKEYDOWN | WM_KEYDOWN | WM_SYSKEYUP | WM_KEYUP
                if !self.locked.get() && self.app.borrow().preferences.recording.is_some() =>
            {
                if matches!(msg, WM_KEYUP | WM_SYSKEYUP) {
                    if !matches!(
                        wp as u16,
                        VK_CONTROL | VK_MENU | VK_SHIFT | VK_LWIN | VK_RWIN
                    ) {
                        return Some(0);
                    }
                } else if lp & (1 << 30) != 0 {
                    return Some(0);
                }
                let mods = u16::from(GetKeyState(VK_MENU as i32) < 0)
                    | 2 * u16::from(GetKeyState(VK_CONTROL as i32) < 0)
                    | 4 * u16::from(GetKeyState(VK_SHIFT as i32) < 0)
                    | 8 * u16::from(
                        GetKeyState(VK_LWIN as i32) < 0 || GetKeyState(VK_RWIN as i32) < 0,
                    );
                self.record_key(wp as u16, mods);
                return Some(0);
            }
            MOVE_FOCUS | WM_KEYDOWN => {
                if msg == WM_KEYDOWN
                    && lp & (1 << 30) != 0
                    && matches!(wp as u16, VK_RETURN | VK_ESCAPE)
                {
                    return Some(0);
                }
                if self.key(wp as u16, msg == MOVE_FOCUS) {
                    return Some(0);
                } else {
                    return None;
                }
            }
            WM_DROPFILES => {
                let mut point: POINT = zeroed();
                windows_sys::Win32::UI::Shell::DragQueryPoint(wp as _, &mut point);
                let paths = paths_from_drop(wp as _);
                windows_sys::Win32::UI::Shell::DragFinish(wp as _);
                if self.locked.get() || paths.is_empty() {
                    return Some(0);
                }
                let mut app = self.app.borrow_mut();
                if !app.switching && app.panel.is_none() && !app.busy {
                    match app.route.page {
                        Page::Files => app.queue_files(paths),
                        Page::Disk if paths.len() == 1 && paths[0].is_dir() => {
                            app.select_folder(paths[0].clone())
                        }
                        Page::Todo => app.stage_files(paths),
                        Page::Favorites => {
                            let scale = GetDpiForWindow(w).max(96) as f32 / 96.;
                            let over = app
                                .controls
                                .pick(point.x as f32 / scale, point.y as f32 / scale);
                            app.import_references(paths, over)
                        }
                        _ => {}
                    }
                }
            }
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
                // A second click can arrive before WM_PAINT after a route or
                // viewer change. Never hit-test the retired surface.
                if msg != WM_MOUSEMOVE && {
                    let a = self.app.borrow();
                    a.controls.wheel_pointer.is_some()
                        || a.controls.areas.is_empty()
                            && (msg == WM_LBUTTONDOWN
                                || a.route.page == Page::Clipboard && a.controls.down.is_some())
                } {
                    if !self.paint() && msg == WM_LBUTTONDOWN {
                        return Some(0);
                    }
                }
                let scale = GetDpiForWindow(w).max(96) as f32 / 96.;
                let x = lp as i16 as f32 / scale;
                let y = (lp >> 16) as i16 as f32 / scale;
                if msg == WM_LBUTTONDOWN {
                    let outside = {
                        let a = self.app.borrow();
                        a.panel
                            .as_ref()
                            .filter(|p| p.floating_menu() && !a.editing_fav())
                            .and_then(|p| p.anchor)
                            .filter(|_| a.controls.pick(x, y) == Some(Action::ClosePanel))
                    };
                    if let Some(anchor) = outside {
                        self.select(Action::ClosePanel);
                        // A different menu or page can be reached in one click.
                        // Never pass a dismissal through to a file, check box,
                        // delete, paste, or other action behind the popup.
                        if anchor.contains(x, y) || !self.paint() {
                            return Some(0);
                        }
                        let a = self.app.borrow();
                        let next = a.controls.pick(x, y);
                        if a.panel.is_some()
                            || !matches!(
                                next,
                                Some(
                                    Action::Page(_)
                                        | Action::Tools
                                        | Action::Options(_)
                                        | Action::Record(Button::More(_) | Button::SecretMenu(_))
                                        | Action::Shots(history::Button::More(_))
                                        | Action::Files(
                                            files::Button::Menu(_) | files::Button::Options
                                        )
                                )
                            )
                        {
                            return Some(0);
                        }
                    }
                }
                let mut app = self.app.borrow_mut();
                if msg != WM_MOUSEMOVE {
                    app.shots.cancel_drag()
                }
                if (msg == WM_LBUTTONDOWN || app.preferences.light.dragging())
                    && !self.locked.get()
                    && app.brightness_pointer(x, y, msg == WM_LBUTTONDOWN, msg == WM_LBUTTONUP)
                {
                    drop(app);
                    if msg == WM_LBUTTONDOWN {
                        SetFocus(w);
                        SetCapture(w);
                    }
                    if msg == WM_LBUTTONUP && GetCapture() == w {
                        ReleaseCapture();
                    }
                    // The island's frame clock coalesces pointer motion.
                    if msg != WM_MOUSEMOVE {
                        self.island_tick();
                    }
                    InvalidateRect(w, null(), 0);
                    return Some(0);
                }
                let motion = app.motion;
                let pane = if self.locked.get() {
                    None
                } else {
                    app.scroll_pane()
                };
                let thumb_hover = app.controls.scrollbar.hover || app.controls.rail_bar.hover;
                let side = app.controls.rail_bar.held()
                    || (!app.controls.scrollbar.held()
                        && app
                            .controls
                            .rail_view
                            .is_some_and(|(area, _)| area.inset(-12.).contains(x, y)));
                let bar = if side {
                    app.controls.scrollbar.hover = false;
                    &mut app.controls.rail_bar
                } else {
                    app.controls.rail_bar.hover = false;
                    &mut app.controls.scrollbar
                };
                let grab = bar.pointer(
                    match (side, pane) {
                        (true, Some(ScrollPane::Tasks)) => Some(ScrollPane::TaskRail),
                        (true, Some(ScrollPane::Favorites)) => Some(ScrollPane::Categories),
                        _ => pane,
                    },
                    x,
                    y,
                    msg == WM_LBUTTONDOWN,
                    msg == WM_LBUTTONUP,
                );
                if !matches!(grab, ui::ThumbEvent::Pass) {
                    if let ui::ThumbEvent::Move(value) = grab {
                        if side && pane == Some(ScrollPane::Favorites) {
                            app.records.category_scroll = value;
                        } else if side {
                            app.task_rail.offset = value
                        } else {
                            *app.scroll_value() = value
                        }
                    } else if msg == WM_LBUTTONDOWN && pane == Some(ScrollPane::Settings) {
                        // Stop any rail jump at the currently visible position.
                        let _ = app.preferences.manual_scroll();
                    }
                    app.controls.down = None;
                    app.controls.hot = None;
                    if app.file_view.cancel_tap() {
                        KillTimer(w, FILE_TAP);
                    }
                    drop(app);
                    if msg == WM_LBUTTONDOWN {
                        SetCapture(w);
                    }
                    if msg == WM_LBUTTONUP && GetCapture() == w {
                        ReleaseCapture();
                    }
                    InvalidateRect(w, null(), 0);
                    return Some(0);
                }
                if app.panel.as_mut().is_some_and(|p| {
                    p.clock_pointer((x, y), msg == WM_LBUTTONDOWN, msg == WM_LBUTTONUP, motion)
                }) {
                    app.controls.down = None;
                    app.controls.hot = None;
                    drop(app);
                    if msg == WM_LBUTTONDOWN {
                        SetFocus(w);
                        SetCapture(w);
                    }
                    if msg == WM_LBUTTONUP && GetCapture() == w {
                        ReleaseCapture();
                    }
                    InvalidateRect(w, null(), 0);
                    return Some(0);
                }
                if app.panel.is_none() && app.photos.viewer.is_none() && !app.switching {
                    if let Some(v) = app.preview.as_mut() {
                        if v.slider(x, y, msg == WM_LBUTTONDOWN, msg == WM_LBUTTONUP) {
                            app.controls.down = None;
                            drop(app);
                            if msg == WM_LBUTTONDOWN {
                                SetFocus(w);
                                SetCapture(w);
                            }
                            if msg == WM_LBUTTONUP && GetCapture() == w {
                                ReleaseCapture();
                            }
                            InvalidateRect(w, null(), 0);
                            return Some(0);
                        }
                        let start = msg == WM_LBUTTONDOWN && v.sheet_start(x, y);
                        if start || v.sheet_move(x, y, msg == WM_LBUTTONUP) {
                            app.controls.down = None;
                            drop(app);
                            if start {
                                SetFocus(w);
                                SetCapture(w);
                            }
                            if msg == WM_LBUTTONUP && GetCapture() == w {
                                ReleaseCapture();
                            }
                            InvalidateRect(w, null(), 0);
                            return Some(0);
                        }
                    }
                }
                // Capture only a zoomed image. A release after panning must not
                // also activate the backdrop or the document's zoom toggle.
                let document = app.photos.viewer.is_none();
                let separate = document
                    && app
                        .preview
                        .as_ref()
                        .is_some_and(inspector::Inspector::visual);
                if let Some(view) = app.picture_viewport() {
                    if msg == WM_LBUTTONDOWN && view.begin(x, y) {
                        app.controls.down = None;
                        drop(app);
                        SetCapture(w);
                        return Some(0);
                    }
                    if view.dragging() {
                        view.drag(x, y);
                        if msg == WM_LBUTTONUP {
                            let clicked = view.clicked();
                            if document && clicked && !separate {
                                view.reset(false);
                            }
                            view.cancel();
                            if clicked && separate {
                                if let Some(v) = app.preview.as_mut() {
                                    v.tap_photo(x, y);
                                }
                            }
                        }
                        drop(app);
                        if msg == WM_LBUTTONUP && GetCapture() == w {
                            ReleaseCapture();
                        }
                        InvalidateRect(w, null(), 0);
                        return Some(0);
                    }
                }
                let controls = &mut app.controls;
                if msg == WM_MOUSEMOVE && controls.wheel_pointer.is_some() {
                    controls.wheel_pointer = Some((x, y));
                    return Some(0);
                }
                let on_thumb = controls.scrollbar.hover || controls.rail_bar.hover;
                let over_thumb = on_thumb && controls.down.is_none();
                let at = if over_thumb {
                    None
                } else {
                    controls.pick(x, y)
                };
                let hovered = at.or_else(|| {
                    if over_thumb {
                        return None;
                    }
                    controls
                        .record_rows
                        .iter()
                        .find(|v| v.1.contains(x, y))
                        .map(|v| v.0)
                });
                let changed = controls.hot != hovered || on_thumb != thumb_hover;
                controls.hot = hovered;
                match msg {
                    WM_MOUSEMOVE => {
                        let (x0, y0) = self.drag_origin.get();
                        let moved = (x - x0).abs().max((y - y0).abs()) >= 5.;
                        let pressed = controls.down;
                        if controls.drag.is_some()
                            || moved
                                && editing::row_index(pressed).is_some()
                                && app.begin_task_drag(Instant::now())
                        {
                            self.drag_wake(app.move_task_drag((x, y), Instant::now()));
                            InvalidateRect(w, null(), 0);
                            return Some(0);
                        }
                        if moved {
                            if let Some(Action::Shots(history::Button::View(i))) = pressed {
                                app.controls.down = None;
                                app.drag_shot(i);
                                InvalidateRect(w, null(), 0);
                                return Some(0);
                            }
                            if let Some(Action::Files(files::Button::Album(
                                link::gallery::Pick::Item(epoch, i),
                            ))) = pressed
                            {
                                if (x - x0).abs().max((y - y0).abs()) >= 10. {
                                    let started =
                                        app.peer.as_ref().and_then(|s| s.gallery()).is_some_and(
                                            |mut g| g.begin_export(epoch, Some(i), None),
                                        );
                                    app.controls.down = None;
                                    if !started {
                                        drop(app);
                                        if GetCapture() == w {
                                            ReleaseCapture();
                                        }
                                    }
                                    InvalidateRect(w, null(), 0);
                                    return Some(0);
                                }
                            }
                            if matches!(
                                pressed,
                                Some(Action::Files(files::Button::Album(
                                    link::gallery::Pick::OpenOriginal
                                )))
                            ) {
                                let file = app
                                    .peer
                                    .as_ref()
                                    .and_then(|peer| peer.gallery()?.original_path());
                                if let Some(path) = file {
                                    app.controls.down = None;
                                    drop(app);
                                    if GetCapture() == w {
                                        ReleaseCapture();
                                    }
                                    if !self.locked.get() {
                                        drag_file(w, &path);
                                    }
                                    InvalidateRect(w, null(), 0);
                                    return Some(0);
                                }
                            }
                            if let Some(Action::Disk(disk::Button::Row(g, i))) = pressed {
                                if let Some(paths) = app.disk.drag(g, i) {
                                    app.controls.down = None;
                                    drop(app);
                                    if GetCapture() == w {
                                        ReleaseCapture();
                                    }
                                    if !self.locked.get() {
                                        drag_paths(w, &paths);
                                    }
                                    InvalidateRect(w, null(), 0);
                                    return Some(0);
                                }
                            }
                            if let Some(Action::Files(files::Button::Row(key))) = pressed {
                                app.file_view.cancel_tap();
                                KillTimer(w, FILE_TAP);
                                if let Some(path) = app.file_path(key) {
                                    app.controls.down = None;
                                    drop(app);
                                    if GetCapture() == w {
                                        ReleaseCapture();
                                    }
                                    if !self.locked.get() {
                                        drag_file(w, &path)
                                    }
                                    InvalidateRect(w, null(), 0);
                                    return Some(0);
                                }
                            }
                            if let Some(Action::Record(Button::Copy(i) | Button::Preview(i))) =
                                pressed
                            {
                                if let Some(path) = app.file_target(i) {
                                    app.controls.down = None;
                                    drop(app);
                                    if GetCapture() == w {
                                        ReleaseCapture();
                                    }
                                    if !self.locked.get() {
                                        drag_file(w, &path);
                                    }
                                    InvalidateRect(w, null(), 0);
                                    return Some(0);
                                }
                            }
                        }
                        let mut track = TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: w,
                            dwHoverTime: 0,
                        };
                        TrackMouseEvent(&mut track);
                        if !changed {
                            return Some(0);
                        }
                    }
                    WM_LBUTTONDOWN => {
                        self.focused.borrow_mut().clear();
                        self.drag_origin.set((x, y));
                        controls.down = at;
                        controls.focus = None;
                        if let Some(action @ Action::Record(Button::Field(field))) = at {
                            // Activate the single native EDIT on press. It owns the
                            // original click and subsequent selection drag.
                            controls.down = None;
                            drop(app);
                            self.select(action);
                            let active = {
                                let app = self.app.borrow();
                                app.editing_fav()
                                    && app.panel.is_none()
                                    && app.records.field() == field
                                    && !app.records.saving
                            };
                            if let Some((left, top, width, height)) =
                                self.edit_pos.get().filter(|_| active)
                            {
                                let local_x =
                                    (lp as i16 as i32 - left).clamp(0, (width - 1).max(0));
                                let local_y =
                                    ((lp >> 16) as i16 as i32 - top).clamp(0, (height - 1).max(0));
                                UpdateWindow(self.edit);
                                SendMessageW(
                                    self.edit,
                                    WM_LBUTTONDOWN,
                                    wp,
                                    local_x as isize | ((local_y as isize) << 16),
                                );
                            }
                            return Some(0);
                        }
                        if !matches!(at, Some(Action::Setting(settings::Button::CaptureKey(_)))) {
                            app.preferences.recording = None;
                        }
                        if let Some(Action::Files(files::Button::Row(id))) = at {
                            app.file_view.select_file(id);
                        } else if app.file_view.cancel_tap() {
                            KillTimer(w, FILE_TAP);
                        }
                        drop(app);
                        if at.is_some() {
                            SetCapture(w);
                        }
                    }
                    _ => {
                        let pressed = controls.down;
                        let (x0, y0) = self.drag_origin.get();
                        let reordered = controls.drag.is_some()
                            || editing::row_index(pressed).is_some()
                                && (x - x0).abs().max((y - y0).abs()) >= 5.
                                && app.begin_task_drag(Instant::now());
                        if reordered {
                            self.drag_wake(None);
                            app.finish_task_drag(x, y);
                            app.controls.hot = None;
                        }
                        app.controls.down = None;
                        drop(app);
                        if GetCapture() == w {
                            ReleaseCapture();
                        }
                        if !reordered
                            && pressed.is_none()
                            && at.is_none()
                            && self.app.borrow().leaving_edit(Action::Page(Page::Todo))
                        {
                            self.select(Action::Page(Page::Todo))
                        } else if let Some(a) = at.filter(|v| !reordered && Some(*v) == pressed) {
                            let a = match a {
                                Action::Files(files::Button::Album(link::gallery::Pick::Item(
                                    epoch,
                                    i,
                                ))) if GetKeyState(VK_CONTROL as i32) < 0
                                    || GetKeyState(VK_SHIFT as i32) < 0 =>
                                {
                                    Action::Files(files::Button::Album(link::gallery::Pick::Mark(
                                        epoch,
                                        i,
                                        GetKeyState(VK_SHIFT as i32) < 0,
                                    )))
                                }
                                _ => a,
                            };
                            if a == Action::Preview(inspector::Button::Content)
                                && self
                                    .app
                                    .borrow_mut()
                                    .preview
                                    .as_mut()
                                    .is_some_and(|v| v.tap_photo(x, y))
                            {
                                InvalidateRect(w, null(), 0);
                            } else if let Action::Disk(disk::Button::Tile(g, i)) = a {
                                let hit = self.app.borrow_mut().disk.pointer_tile(g, i, x, y);
                                self.select(Action::Disk(hit));
                            } else if let Action::Files(files::Button::Row(id)) = a {
                                let timeout = GetDoubleClickTime().clamp(140, 300);
                                KillTimer(w, FILE_TAP);
                                let action = {
                                    let mut app = self.app.borrow_mut();
                                    app.controls.focus = Some(a);
                                    app.transfer_click(
                                        id,
                                        x,
                                        y,
                                        std::time::Duration::from_millis(timeout.into()),
                                    )
                                };
                                if let Some(action) = action {
                                    self.select(Action::Files(action));
                                } else if self.app.borrow().file_view.waiting_for_tap()
                                    && SetTimer(w, FILE_TAP, timeout, None) == 0
                                {
                                    let action = self.app.borrow_mut().finish_transfer_click();
                                    if let Some(action) = action {
                                        self.select(Action::Files(action));
                                    }
                                }
                            } else if let Action::PendingDay(i) = a {
                                let (revision, editable) = {
                                    let app = self.app.borrow();
                                    (
                                        app.deck_revision,
                                        app.editing.is_none()
                                            && app.items.get(i).is_some_and(|row| {
                                                !row.routine && !row.repeated && !row.undated
                                            }),
                                    )
                                };
                                let twice =
                                    self.pending_tap.take().is_some_and(|(prior, j, px, py)| {
                                        prior == revision
                                            && j == i
                                            && (x - px).abs().max((y - py).abs()) < 7.
                                    });
                                KillTimer(w, PENDING_TAP);
                                if !editable {
                                    self.select(a)
                                } else if twice {
                                    self.select(Action::Revise(i))
                                } else if SetTimer(
                                    w,
                                    PENDING_TAP,
                                    GetDoubleClickTime().clamp(140, 300),
                                    None,
                                ) != 0
                                {
                                    self.pending_tap.set(Some((revision, i, x, y)));
                                } else {
                                    self.select(a)
                                }
                            } else if let Action::Revise(i) = a {
                                let hit = self.app.borrow().task_hit(i, x, y);
                                if let Some((_, Some(link))) = hit.as_ref() {
                                    if !launch(w, link, false) {
                                        self.app.borrow_mut().error = Some("无法打开此链接。");
                                    }
                                } else {
                                    self.select(a);
                                    if let Some((pos, _)) =
                                        hit.filter(|_| self.app.borrow().editing.is_some())
                                    {
                                        SendMessageW(self.edit, EM_SETSEL, pos, pos as isize);
                                        SendMessageW(
                                            self.edit,
                                            windows_sys::Win32::UI::Controls::EM_SCROLLCARET,
                                            0,
                                            0,
                                        );
                                    }
                                }
                            } else {
                                self.select(a)
                            }
                        }
                    }
                }
            }
            WM_MOUSELEAVE => {
                let mut app = self.app.borrow_mut();
                app.controls.wheel_pointer = None;
                app.controls.hot = None;
                app.controls.scrollbar.hover = false;
                app.controls.rail_bar.hover = false;
            }
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                self.drag_wake(None);
                let mut a = self.app.borrow_mut();
                if a.preferences.light.cancel() {
                    InvalidateRect(w, null(), 0);
                }
                a.controls.cancel_task_drag();
                a.controls.scrollbar.cancel();
                a.controls.rail_bar.cancel();
                if let Some(panel) = a.panel.as_mut() {
                    panel.stop_clock_drag()
                }
                a.shots.cancel_drag();
                if a.file_view.album {
                    if let Some(mut g) = a.peer.as_ref().and_then(|s| s.gallery()) {
                        g.cancel_export(true);
                    }
                }
                if let Some(p) = a.preview.as_mut() {
                    p.sheet_cancel();
                    p.cancel_slider();
                }
                if let Some(view) = a.picture_viewport() {
                    view.cancel();
                }
                a.controls.down = None;
                drop(a);
                // WM_CANCELMODE must reach DefWindowProc to release actual
                // pointer capture, after mutable state has been released.
                // Otherwise the next SetCapture cancels that new click.
                if msg == WM_CANCELMODE {
                    InvalidateRect(w, null(), 0);
                    return None;
                }
            }
            WM_RBUTTONUP if !self.locked.get() && self.app.borrow().controls.drag.is_none() => {
                if self.app.borrow().controls.areas.is_empty()
                    || self.app.borrow().controls.wheel_pointer.is_some()
                {
                    if !self.paint() {
                        return Some(0);
                    }
                }
                let scale = GetDpiForWindow(w).max(96) as f32 / 96.;
                let (x, y) = (lp as i16 as f32 / scale, (lp >> 16) as i16 as f32 / scale);
                let action = {
                    let app = self.app.borrow();
                    app.controls.pick(x, y).or_else(|| {
                        if app.panel.is_some() || !app.is_records() {
                            return None;
                        }
                        app.controls
                            .record_rows
                            .iter()
                            .find(|(k, b)| {
                                matches!(k, Action::Record(Button::PrivateCopy(_)))
                                    && b.contains(x, y)
                            })
                            .map(|(k, _)| *k)
                    })
                };
                let context =
                    action.and_then(|target| Self::context_action(&self.app.borrow(), target));
                if let Some(action) = context {
                    self.show_context(action, r(x, y, 1., 1.));
                } else if action == Some(Action::ClosePanel)
                    && self
                        .app
                        .borrow()
                        .panel
                        .as_ref()
                        .is_some_and(|p| p.anchor.is_some())
                {
                    self.select(Action::ClosePanel);
                }
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                self.cancel_tap();
                let mut app = self.app.borrow_mut();
                if app.preferences.light.dragging() || app.controls.rail_bar.held() || app.controls.scrollbar.held() {
                    return Some(0);
                }
                // Do not move the pressed object out from under a button-up.
                if app.controls.down.is_some() || app.controls.drag.is_some() {
                    return Some(0);
                }
                let notches = -((wp >> 16) as i16 as f32) / 120.;
                if notches == 0. {
                    return Some(0);
                }
                let mut mouse = POINT {
                    x: lp as i16 as i32,
                    y: (lp >> 16) as i16 as i32,
                };
                if ScreenToClient(w, &mut mouse) == 0 {
                    return Some(0);
                }
                let unit = 96. / GetDpiForWindow(w).max(96) as f32;
                let (mx, my) = (mouse.x as f32 * unit, mouse.y as f32 * unit);
                if msg == WM_MOUSEWHEEL
                    && !app.preview.as_ref().is_some_and(|v| v.full)
                    && app.photos.viewer.is_none()
                    && matches!(
                        app.scroll_pane(),
                        Some(ScrollPane::Tasks | ScrollPane::Favorites)
                    )
                {
                    if let Some((rail, max)) = app.controls.rail_view.filter(|(_, max)| *max > 0.) {
                        if rail.inset(-12.).contains(mx, my) {
                            let offset = if app.route.page == Page::Favorites {
                                &mut app.records.category_scroll
                            } else {
                                &mut app.task_rail.offset
                            };
                            let next = (*offset + crate::window::list_wheel(notches, 108., rail.h))
                                .clamp(0., max);
                            if next == *offset {
                                return Some(0);
                            }
                            *offset = next;
                            app.controls.after_wheel(mx, my);
                            InvalidateRect(w, null(), 0);
                            return Some(0);
                        }
                    }
                }
                if app.panel.is_none() {
                    if let Some(viewer) = &mut app.photos.viewer {
                        if msg == WM_MOUSEHWHEEL {
                            viewer.view.pan(80. * notches, 0.)
                        } else {
                            viewer.wheel(mx, my, -notches, GetKeyState(VK_CONTROL as i32) < 0);
                        }
                        InvalidateRect(w, null(), 0);
                        return Some(0);
                    }
                    if let Some(panel) = app.preview.as_mut() {
                        if panel.full || panel.area.contains(mx, my) {
                            let delta = (wp >> 16) as i16;
                            if msg == WM_MOUSEWHEEL
                                && GetKeyState(VK_CONTROL as i32) >= 0
                                && GetKeyState(VK_SHIFT as i32) >= 0
                                && panel.page_wheel(self.hwnd as usize, delta)
                            {
                                InvalidateRect(w, null(), 0);
                                return Some(0);
                            }
                            let dy = delta as f32 / 120.;
                            if msg == WM_MOUSEHWHEEL
                                || !panel.zoom_at(mx, my, dy, GetKeyState(VK_CONTROL as i32) < 0)
                            {
                                panel.scroll(
                                    msg == WM_MOUSEHWHEEL || GetKeyState(VK_SHIFT as i32) < 0,
                                    dy * if msg == WM_MOUSEHWHEEL { 82. } else { -82. },
                                );
                            }
                            InvalidateRect(w, null(), 0);
                            return Some(0);
                        }
                    }
                }
                if msg == WM_MOUSEHWHEEL {
                    return None;
                }
                let max = app.controls.max_scroll;
                if max <= 0. {
                    return Some(0);
                }
                let viewport = app.controls.scrollbar.viewport();
                let delta = crate::window::list_wheel(notches, 108., viewport);
                let scroll = app.scroll_value();
                let next = (*scroll + delta).clamp(0., max);
                if next == *scroll {
                    return Some(0);
                }
                *scroll = next;
                app.controls.after_wheel(mx, my);
            }
            WM_SETCURSOR if lp as u16 == HTCLIENT as u16 => {
                let state = self.app.borrow();
                let mut hit = state.controls.hot;
                if state.panel.as_ref().is_some_and(Panel::person_input) {
                    let mut p: POINT = zeroed();
                    if GetCursorPos(&mut p) != 0 && ScreenToClient(w, &mut p) != 0 {
                        let dpi = GetDpiForWindow(w).max(96) as f32 / 96.;
                        hit = state.controls.pick(p.x as f32 / dpi, p.y as f32 / dpi);
                    }
                }
                let cursor = match hit {
                    Some(Action::Edit | Action::Record(Button::Field(_))) => IDC_IBEAM,
                    Some(_) => IDC_HAND,
                    _ => IDC_ARROW,
                };
                SetCursor(LoadCursorW(null_mut(), cursor));
                return Some(1);
            }
            WM_DESTROY => {
                self.tag.clear();
                self.app.borrow_mut().leave_storage();
                self.clear_access();
                drop(self.automation.take());
                let ready = self.ready.replace(null_mut());
                if !ready.is_null() {
                    CloseHandle(ready);
                }
                self.reader.borrow_mut().clear();
                self.focused.borrow_mut().clear();
                self.app.borrow_mut().notifications.stop();
                self.stop_island();
                self.bindings.stop(w);
                self.screen.stop(w);
                self.launcher.shutdown(w);
                self.quick_task.dismiss();
                self.selection.shutdown();
                self.tray.remove(w);
                self.dock.borrow_mut().reset(w);
                {
                    let mut a = self.app.borrow_mut();
                    a.close_connections();
                }
                self.privacy
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if self.monitor.get() {
                    RemoveClipboardFormatListener(w);
                }
                WTSUnRegisterSessionNotification(w);
                self.clock.borrow_mut().cancel(w);
                self.canvas.borrow_mut().take();
                PostQuitMessage(0);
                return Some(0);
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(w, GWLP_USERDATA, 0);
                if !raw.is_null() {
                    mori_chrome_drop(raw);
                    self.chrome.set(null());
                }
                return None;
            }
            _ => return None,
        }
        InvalidateRect(w, null(), 0);
        Some(0)
    }
}
unsafe extern "system" fn proc(w: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    let raw = GetWindowLongPtrW(w, GWLP_USERDATA) as *const Host;
    if !raw.is_null() {
        if let Some(answer) = (*raw).message(msg, wp, lp) {
            return answer;
        }
    }
    DefWindowProcW(w, msg, wp, lp)
}
struct Window(Box<Host>);
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            let h = &self.0;
            h.excerpt.clear();
            if IsWindow(h.hwnd) != 0 {
                DestroyWindow(h.hwnd);
            }
            if !h.font.get().is_null() {
                DeleteObject(h.font.get());
            }
        }
    }
}

// The class owns these two icons for the lifetime of this executable.
unsafe fn app_icon(side: i32) -> HICON {
    static ICONS: [std::sync::OnceLock<usize>; 2] = [const { std::sync::OnceLock::new() }; 2];
    *ICONS[usize::from(side > 16)].get_or_init(|| {
        let bytes = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../assets/brand/mori-icon.ico"
        ));
        let count = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
        let record = bytes[6..]
            .chunks_exact(16)
            .take(count)
            .min_by_key(|entry| {
                let width = if entry[0] == 0 { 256 } else { entry[0] as i32 };
                (side - width).abs()
            })
            .unwrap();
        let size = u32::from_le_bytes(record[8..12].try_into().unwrap());
        let offset = u32::from_le_bytes(record[12..16].try_into().unwrap()) as usize;
        let image = &bytes[offset..offset + size as usize];
        CreateIconFromResourceEx(
            image.as_ptr(),
            size,
            1,
            0x30000,
            side,
            side,
            LR_DEFAULTCOLOR,
        ) as usize
    }) as HICON
}
unsafe fn create(root: PathBuf) -> Result<Window, String> {
    let module = GetModuleHandleW(null());
    let class = wide(CLASS);
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(proc),
        hInstance: module,
        hIcon: app_icon(32),
        hIconSm: app_icon(16),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        lpszClassName: class.as_ptr(),
        ..zeroed()
    };
    if RegisterClassExW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
        return Err("register".into());
    }
    let mut area = RECT {
        left: 0,
        top: 0,
        right: GetSystemMetrics(SM_CXSCREEN),
        bottom: GetSystemMetrics(SM_CYSCREEN),
    };
    SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut area as *mut RECT).cast(), 0);
    let dpi = GetDpiForSystem() as f32 / 96.;
    let width = ((1200. * dpi) as i32).min(area.right - area.left);
    let height = ((800. * dpi) as i32).min(area.bottom - area.top);
    let w = CreateWindowExW(
        0,
        class.as_ptr(),
        wide("Mori").as_ptr(),
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
        (area.left + area.right - width) / 2,
        (area.top + area.bottom - height) / 2,
        width,
        height,
        null_mut(),
        null_mut(),
        module,
        null(),
    );
    if w.is_null() {
        return Err("create".into());
    }
    windows_sys::Win32::UI::Shell::DragAcceptFiles(w, 1);
    let edit = editor(w);
    if edit.is_null() {
        DestroyWindow(w);
        return Err("edit".into());
    }
    let mut app = match Worker::start(w as usize, root.clone())
        .map_err(|e| e.to_string())
        .and_then(App::new)
    {
        Ok(v) => v,
        Err(e) => {
            DestroyWindow(w);
            return Err(e);
        }
    };
    app.disk.bind(w as usize, root.clone());
    let win = Window(Box::new(Host {
        paint_budget: Cell::default(),
        hwnd: w,
        edit,
        pending_tap: Cell::default(),
        font: Cell::default(),
        font_size: Cell::new(0),
        mono: Cell::new(false),
        edit_pos: Cell::new(None),
        edit_face: Default::default(),
        tag: Default::default(),
        reader: Default::default(),
        automation: Default::default(),
        focused: Default::default(),
        chrome: Cell::new(null()),
        caption: Cell::default(),
        clock: RefCell::new(FrameClock::new(w)),
        app: RefCell::new(app),
        canvas: RefCell::default(),
        dark: Cell::new(false),
        edit_tint: Cell::new(None),
        excerpt: Default::default(),
        phone_copy: Default::default(),
        edit_hint: Cell::new(None),
        composing: Cell::new(false),
        input_pending: Cell::new(false),
        paint_failed: Cell::new(false),
        sequence: Cell::new(0),
        dock: RefCell::default(),
        island: Default::default(),
        profile_base: root.clone(),
        tray: tray::Tray::new(),
        launcher: Default::default(),
        bindings: Default::default(),
        selection: Default::default(),
        quick_task: Default::default(),
        screen: screen::Screen::new(root),
        notified: Cell::new(0),
        privacy: Default::default(),
        locked: Cell::new(false),
        drag_origin: Cell::new((0., 0.)),
        monitor: Cell::new(false),
        ready: Cell::new(null_mut()),
    }));
    let host = &*win.0;
    let address = host as *const Host as usize;
    SetWindowLongPtrW(w, GWLP_USERDATA, address as isize);
    if GetWindowLongPtrW(w, GWLP_USERDATA) != address as isize {
        return Err("window state".into());
    }
    if SetWindowSubclass(edit, Some(edit_proc), 1, address) == 0 {
        return Err("edit subclass".into());
    }
    host.update_system();
    let frame = mori_chrome_create(w, null_mut(), address as *mut c_void, enabled, caption);
    host.chrome.set(frame);
    mori_chrome_apply(frame);
    Ok(win)
}
#[cfg(test)]
mod tests;
pub(super) fn run(root: PathBuf) -> Result<(), String> {
    unsafe {
        let quiet = std::env::args_os()
            .nth(1)
            .is_some_and(|a| a == "--background");
        let Some(_owner) = tray::Owner::acquire(quiet)? else {
            return Ok(());
        };
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        if windows_sys::Win32::System::Ole::OleInitialize(null()) < 0 {
            return Err("COM".into());
        }
        let result = create(root).and_then(|win| {
            if !cfg!(test) {
                win.0.app.borrow_mut().shot(history::Op::Restore)
            }
            if WTSRegisterSessionNotification(win.0.hwnd, 0) != 0
                && AddClipboardFormatListener(win.0.hwnd) != 0
            {
                win.0.monitor.set(true);
                win.0.dock.borrow_mut().enabled = true;
                win.0.start_island();
            } else {
                win.0.app.borrow_mut().error = Some("剪贴板监听未能启动。");
            }
            win.0.tray.quiet.set(quiet);
            if !quiet {
                ShowWindow(win.0.hwnd, SW_SHOWNORMAL);
            }
            let mut msg = zeroed();
            loop {
                match GetMessageW(&mut msg, null_mut(), 0, 0) {
                    -1 => return Err("messages".into()),
                    0 => break,
                    _ => {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }
            Ok(())
        });
        windows_sys::Win32::System::Ole::OleUninitialize();
        result
    }
}
