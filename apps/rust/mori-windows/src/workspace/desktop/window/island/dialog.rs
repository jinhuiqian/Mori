//! The sidecar only acts on a validated common file dialog. No keyboard
//! injection or clipboard transfer, and never confirm a Save As operation.
use super::*;
use windows_sys::Win32::Storage::FileSystem::{
    GetFileAttributesW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_OFFLINE,
    FILE_ATTRIBUTE_REPARSE_POINT, INVALID_FILE_ATTRIBUTES,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Dialog {
    window: HWND,
    edit: HWND,
    button: HWND,
    pid: u32,
    thread: u32,
    pub mode: &'static str,
}
#[cfg(test)]
mod integration;
unsafe fn foreground() -> HWND {
    // A non-input desktop has no foreground window. Only the two-process
    // acceptance fixture supplies the dialog from that desktop.
    #[cfg(test)]
    if let Some(w) = integration::TARGET.get() {
        return w;
    }
    GetForegroundWindow()
}
fn mode(label: &str) -> Option<&'static str> {
    let label = label.trim().trim_end_matches(['.', '…']).trim_end();
    // Windows and browser shells use both localized accelerator forms.
    // Never accept a generic OK/确认 button as an upload decision.
    let base = label
        .strip_suffix([')', '）'])
        .and_then(|v| v.rsplit_once(['(', '（']))
        .filter(|(_, hint)| {
            let key = hint.strip_prefix('&').unwrap_or(hint);
            key.len() == 1 && key.as_bytes()[0].is_ascii_alphabetic()
        })
        .map_or(label, |(title, _)| title);
    let key: String = base
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '&')
        .collect();
    match key.to_ascii_lowercase().as_str() {
        "打开" | "打开文件" | "開啟" | "open" | "openfile" | "openfiles" | "选择文件"
        | "選擇檔案" | "selectfile" | "selectfiles" | "choosefile" | "choosefiles" | "插入文件"
        | "上传" | "上传文件" | "上傳" | "upload" | "uploadfile" | "uploadfiles" | "附加文件"
        | "attachfile" | "attachfiles" | "insertfile" | "開啟舊檔" => Some("open"),
        "保存" | "储存" | "儲存" | "另存为" | "另存為" | "另存新檔" | "保存文件" | "保存为"
        | "save" | "saveas" | "savefile" => Some("save"),
        "选择文件夹" | "选择目录" | "選取資料夾" | "選擇資料夾" | "selectfolder"
        | "choosefolder" | "selectdirectory" | "choosedirectory" => Some("folder"),
        _ => None,
    }
}
unsafe fn class(w: HWND, name: &str) -> bool {
    let mut buf = [0; 64];
    let n = GetClassNameW(w, buf.as_mut_ptr(), buf.len() as i32);
    n > 0 && buf[..n as usize].iter().copied().eq(name.encode_utf16())
}
unsafe fn child(w: HWND, name: &str) -> HWND {
    FindWindowExW(w, null_mut(), wide(name).as_ptr(), null())
}
unsafe fn send(w: HWND, id: u32, wp: usize, lp: isize, timeout: u32) -> Option<usize> {
    let mut result = 0;
    (SendMessageTimeoutW(
        w,
        id,
        wp,
        lp,
        SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT,
        timeout,
        &mut result,
    ) != 0)
        .then_some(result)
}
unsafe fn read(w: HWND) -> Option<String> {
    let mut buf = [0u16; 2048];
    let n = send(w, WM_GETTEXT, buf.len(), buf.as_mut_ptr() as isize, 80)?;
    if n >= buf.len() - 1 {
        return None;
    }
    String::from_utf16(&buf[..n]).ok()
}
unsafe extern "system" fn find_edit(w: HWND, data: isize) -> i32 {
    if GetDlgCtrlID(w) == 1001
        && IsWindowVisible(w) != 0
        && class(w, "Edit")
        && class(GetParent(w), "ComboBox")
        && GetDlgCtrlID(GetParent(w)) == 0
    {
        let found = &mut *(data as *mut HWND);
        if !found.is_null() {
            *found = null_mut();
            return 0;
        }
        *found = w;
    }
    1
}
fn position(r: [i32; 4], work: [i32; 4], dpi: i32) -> [i32; 4] {
    let px = |dip: i32| (dip * dpi + 48) / 96;
    let preferred = px(356).min(work[2] - work[0]);
    let min_width = px(288).min(preferred);
    let mut h = (r[3] - r[1]).clamp(px(404), px(548)).min(work[3] - work[1]);
    let gap = px(8);
    let right = work[2] - r[2] - gap;
    let left = r[0] - work[0] - gap;
    let to_right = right >= min_width || right >= left;
    let room = if to_right { right } else { left };
    let w = room.clamp(min_width, preferred);
    let x = if to_right { r[2] + gap } else { r[0] - gap - w }.clamp(work[0], work[2] - w);
    let mut y = r[1].clamp(work[1], work[3] - h);
    if room < w {
        // A maximised picker has no free side. Keep the address field,
        // filename input and confirmation buttons usable.
        let header = (r[1] + px(72)).max(work[1]);
        let footer = (r[3] - px(112)).min(work[3]);
        let minimum = px(190).min(h);
        if footer - header >= minimum {
            h = h.min(footer - header);
            y = header;
        } else if work[3] - r[3] - gap >= minimum {
            y = r[3] + gap;
            h = h.min(work[3] - y);
        } else if r[1] - work[1] - gap >= minimum {
            h = h.min(r[1] - work[1] - gap);
            y = r[1] - h - gap;
        } else if footer - work[1] >= minimum {
            h = h.min(footer - work[1]);
            y = work[1];
        }
    }
    [x, y, x + w, y + h]
}
fn preferred_types(label: &str) -> Vec<String> {
    if label.contains("*.*") {
        return vec![];
    }
    let mut types = Vec::new();
    for token in label.split(|ch: char| {
        ch.is_whitespace() || matches!(ch, ';' | ',' | '(' | ')' | '（' | '）' | '，' | '；')
    }) {
        if let Some(ext) = token.strip_prefix("*.").filter(|v| {
            !v.is_empty()
                && v.len() <= 16
                && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.')
        }) {
            let value = ext.to_ascii_lowercase();
            if !types.contains(&value) {
                types.push(value)
            }
            if types.len() >= 32 {
                break;
            }
        }
    }
    types
}
#[derive(Default)]
pub(super) struct FileType {
    last: Option<u32>,
    next: u64,
    selected: Option<(usize, usize)>,
}
impl FileType {
    // Only the fixed-list file-type combo is eligible. User-entered text
    // never leaves the owning dialog. Keep its caption out of the panel.
    pub(super) unsafe fn update(&mut self, d: Dialog) -> Option<Vec<String>> {
        let now = millis();
        if d.mode != "open" || now < self.next || foreground() != d.window {
            return None;
        }
        self.next = now + 420;
        let mut input: LASTINPUTINFO = zeroed();
        input.cbSize = size_of::<LASTINPUTINFO>() as u32;
        let tick = (GetLastInputInfo(&mut input) != 0).then_some(input.dwTime);
        if tick.is_some() && self.last == tick {
            return None;
        }
        let combo = GetDlgItem(d.window, 1136);
        if !class(combo, "ComboBox")
            || IsWindowVisible(combo) == 0
            || GetWindowLongW(combo, GWL_STYLE) & 3 != CBS_DROPDOWNLIST as i32
        {
            return self.selected.take().map(|_| vec![]);
        }
        let index = send(combo, CB_GETCURSEL, 0, 0, 12)?;
        if index > 4096 {
            return None;
        }
        let key = (combo as usize, index);
        if self.selected == Some(key) {
            self.last = tick;
            return None;
        }
        let mut label = [0u16; 384];
        let n = send(
            combo,
            WM_GETTEXT,
            label.len(),
            label.as_mut_ptr() as isize,
            16,
        )?;
        if n == 0 || n >= label.len() - 1 {
            return None;
        }
        self.selected = Some(key);
        self.last = tick;
        Some(preferred_types(&String::from_utf16_lossy(&label[..n])))
    }
}
fn local_path(path: &str, folder: bool, mode: &str) -> Option<String> {
    let p = path.as_bytes();
    if (!folder && mode != "open")
        || p.len() < 3
        || !p[0].is_ascii_alphabetic()
        || &p[1..3] != b":\\"
        || path[2..].contains(['\0', '\r', '\n', '"', ':', '*', '?', '|', '<', '>', '/'])
        || path.encode_utf16().count() >= 2000
        || path.split('\\').any(|v| matches!(v, "." | ".."))
    {
        return None;
    }
    Some(if folder {
        format!("{}\\", path.trim_end_matches('\\'))
    } else {
        path.to_owned()
    })
}
// Only consulted after the user asks to add a shortcut. The visible
// breadcrumb is a navigation hint, never authority to create a pin.
fn breadcrumb(text: &str) -> Option<PathBuf> {
    let text = text.trim();
    let raw = if text.as_bytes().get(1) == Some(&b':') {
        text
    } else {
        text.split_once([':', '：'])?.1.trim()
    };
    local_path(raw, true, "folder")?;
    Some(PathBuf::from(raw))
}
unsafe extern "system" fn find_breadcrumb(w: HWND, data: isize) -> i32 {
    if IsWindowVisible(w) != 0
        && class(w, "ToolbarWindow32")
        && class(GetParent(w), "Breadcrumb Parent")
    {
        let found = &mut *(data as *mut HWND);
        *found = w;
        return 0;
    }
    1
}
/// Remains inside the native owner. Never include user-entered filenames
/// in the worker request or in the view-model passed to the side panel.
pub(super) struct Choice {
    pub serial: u64,
    origin: Dialog,
    original: String,
    folder: bool,
}
pub(super) struct Pending {
    pub serial: u64,
    pub due: u64,
    original: String,
    selection: Option<(usize, isize)>,
    navigating: bool,
    next: String,
}
impl Dialog {
    // The shell can rename Save to Open while a folder is highlighted.
    // A changed caption must never turn that dialog into an upload target.
    fn with_intent(self, prior: Self) -> Self {
        if self.mode == "open"
            && prior.mode != "open"
            && (Self {
                mode: prior.mode,
                ..self
            }) == prior
        {
            prior
        } else {
            self
        }
    }
    unsafe fn live_controls(self) -> bool {
        Self::detect(self.window).is_some_and(|now| now.with_intent(self) == self)
    }
    unsafe fn detect(w: HWND) -> Option<Self> {
        if w.is_null()
            || !class(w, "#32770")
            || IsWindowVisible(w) == 0
            || IsWindowEnabled(w) == 0
            || IsIconic(w) != 0
        {
            return None;
        }
        let mut pid = 0;
        let thread = GetWindowThreadProcessId(w, &mut pid);
        let button = GetDlgItem(w, IDOK);
        if thread == 0
            || pid == std::process::id()
            || !class(button, "Button")
            || IsWindowVisible(button) == 0
            || GetDlgItem(w, IDCANCEL).is_null()
            || child(w, "DUIViewWndClassName").is_null() && child(w, "SHELLDLL_DefView").is_null()
        {
            return None;
        }
        let mut intent = mode(&read(button)?)?;
        if intent == "open" {
            // This can also be the very first observation of a newly shown
            // picker. Title can restrict a recognized action, never grant one.
            let mut caption = [0u16; 96];
            let count =
                GetWindowTextW(w, caption.as_mut_ptr(), caption.len() as i32).max(0) as usize;
            if let Some(restricted @ ("save" | "folder")) =
                mode(&String::from_utf16_lossy(&caption[..count]))
            {
                intent = restricted;
            }
        }
        let mut combo = GetDlgItem(w, 1148);
        if class(combo, "ComboBoxEx32") {
            combo = child(combo, "ComboBox")
        }
        let mut edit = if class(combo, "ComboBox") {
            child(combo, "Edit")
        } else {
            null_mut()
        };
        if edit.is_null() {
            edit = GetDlgItem(w, 1152)
        }
        if !class(edit, "Edit") && intent != "folder" {
            edit = null_mut();
            EnumChildWindows(w, Some(find_edit), (&mut edit as *mut HWND) as isize);
        }
        if !class(edit, "Edit")
            || IsWindowVisible(edit) == 0
            || IsWindowEnabled(edit) == 0
            || GetWindowLongW(edit, GWL_STYLE) & (ES_PASSWORD | ES_READONLY) as i32 != 0
        {
            return None;
        }
        Some(Self {
            window: w,
            edit,
            button,
            pid,
            thread,
            mode: intent,
        })
    }
    // Dragging out of another Explorer window activates the source
    // before OLE reaches us. Keep only the existing shortcut drop target,
    // never the authority to select a file in an inactive dialog.
    pub(super) unsafe fn hold_for_folder_drag(
        self,
        carry: &mut Option<(usize, u64)>,
        now: u64,
        reading_drop: bool,
    ) -> bool {
        let source = foreground();
        if source == self.window || source.is_null() {
            *carry = None;
            return false;
        }
        let mut pid = 0;
        if GetWindowThreadProcessId(self.window, &mut pid) != self.thread
            || pid != self.pid
            || IsWindowVisible(self.window) == 0
            || IsWindowEnabled(self.window) == 0
            || IsIconic(self.window) != 0
            || IsChild(self.window, self.edit) == 0
            || IsChild(self.window, self.button) == 0
        {
            *carry = None;
            return false;
        }
        let shell = ["CabinetWClass", "ExploreWClass", "Progman", "WorkerW"]
            .iter()
            .any(|name| class(source, name));
        let button = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
            VK_RBUTTON
        } else {
            VK_LBUTTON
        };
        let held = GetAsyncKeyState(button as i32) < 0;
        #[cfg(test)]
        let (shell, held) = integration::SHELL_PRESS
            .get()
            .map_or((shell, held), |down| (true, down));
        if !shell {
            *carry = None;
            return false;
        }
        if held || reading_drop {
            *carry = Some((source as usize, now + 210));
            return true;
        }
        // The shell can post button-up before its final IDropTarget::Drop.
        carry.is_some_and(|(w, until)| w == source as usize && now < until)
    }
    pub(super) unsafe fn folder_hint(self) -> Option<PathBuf> {
        if !self.current() {
            return None;
        }
        let mut bar: HWND = null_mut();
        EnumChildWindows(
            self.window,
            Some(find_breadcrumb),
            (&mut bar as *mut HWND) as isize,
        );
        if bar.is_null() {
            return None;
        }
        let hint = breadcrumb(&read(bar)?)?;
        (self.current() && IsChild(self.window, bar) != 0).then_some(hint)
    }
    pub(super) unsafe fn resume_after_pick(self, sidecar: HWND) {
        // Never take foreground back from a different application.
        let active = foreground();
        if (active == sidecar || GetAncestor(active, GA_ROOT) == sidecar) && self.live_controls() {
            SetForegroundWindow(self.window);
        }
    }
    unsafe fn current(self) -> bool {
        foreground() == self.window && self.live_controls()
    }
    pub unsafe fn area(self) -> Option<[i32; 4]> {
        if foreground() != self.window {
            return None;
        }
        let mut r: RECT = zeroed();
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetWindowRect(self.window, &mut r) == 0
            || GetMonitorInfoW(
                MonitorFromWindow(self.window, MONITOR_DEFAULTTONEAREST),
                &mut mi,
            ) == 0
        {
            return None;
        }
        let m = mi.rcWork;
        Some(position(
            [r.left, r.top, r.right, r.bottom],
            [m.left, m.top, m.right, m.bottom],
            GetDpiForWindow(self.window).max(96) as i32,
        ))
    }
    // The common dialog may clear the name *after* BM_CLICK returns.
    // Only restore the value we inserted or an unmodified, shell-cleared
    // field. A newer edit (including deliberately clearing it) always wins.
    unsafe fn restore(self, p: &Pending) -> bool {
        if !self.current() {
            return false;
        }
        let Some(value) = read(self.edit) else {
            return false;
        };
        if value == p.original {
            return true;
        }
        if value != p.next {
            if !p.navigating || !value.is_empty() {
                return true;
            }
            if send(
                self.edit,
                windows_sys::Win32::UI::Controls::EM_GETMODIFY,
                0,
                0,
                60,
            ) != Some(0)
            {
                return true;
            }
        }
        if foreground() != self.window || read(self.edit).as_deref() != Some(&value) {
            return false;
        }
        let written = send(
            self.edit,
            WM_SETTEXT,
            0,
            wide(&p.original).as_ptr() as isize,
            80,
        ) == Some(1);
        if written && foreground() == self.window {
            if let Some((start, end)) = p.selection {
                send(
                    self.edit,
                    windows_sys::Win32::UI::Controls::EM_SETSEL,
                    start,
                    end,
                    60,
                );
            }
        }
        written
    }
    pub unsafe fn settle(self, p: &Pending) -> Result<(), &'static str> {
        let restored = self.restore(p);
        if !p.navigating {
            return Err("文件未选入，请检查文件类型。");
        }
        if !restored {
            return Err("请在原窗口核对文件名。");
        }
        Ok(())
    }
    pub unsafe fn capture(self, serial: u64, folder: bool) -> Option<Choice> {
        if !self.current() || self.mode != "open" && !folder {
            return None;
        }
        Some(Choice {
            serial,
            origin: self,
            original: read(self.edit)?,
            folder,
        })
    }
    pub unsafe fn apply(
        self,
        path: &std::path::Path,
        choice: Choice,
    ) -> Result<Option<Pending>, &'static str> {
        const FAILED: &str = "没有选入，请检查文件选择窗口。";
        let Choice {
            serial,
            origin,
            original,
            folder,
        } = choice;
        if self != origin || !self.current() {
            return Err(FAILED);
        }
        let name = path.to_str().ok_or(FAILED)?;
        let next = local_path(name, folder, self.mode).ok_or(FAILED)?;
        let attrs = GetFileAttributesW(wide(name).as_ptr());
        if attrs == INVALID_FILE_ATTRIBUTES
            || attrs & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_REPARSE_POINT) != 0
            || (attrs & FILE_ATTRIBUTE_DIRECTORY != 0) != folder
        {
            return Err(if folder {
                "文件夹已移动或暂不可用"
            } else {
                "文件已移动或暂不可用"
            });
        }
        let selection = if original.is_empty() {
            None
        } else {
            send(
                self.edit,
                windows_sys::Win32::UI::Controls::EM_GETSEL,
                0,
                0,
                60,
            )
            .filter(|v| *v <= u32::MAX as usize && *v != u32::MAX as usize)
            .map(|v| (v & 0xffff, (v >> 16) as isize))
        };
        if !self.current() {
            return Err(FAILED);
        }
        if read(self.edit).as_deref() != Some(&original) {
            return Err("文件名已更改，已保留你的输入");
        }
        if foreground() != self.window
            || send(self.edit, WM_SETTEXT, 0, wide(&next).as_ptr() as isize, 90) != Some(1)
        {
            return Err(FAILED);
        }
        let mut pending = Pending {
            serial,
            original,
            selection,
            navigating: folder && self.mode != "folder",
            next,
            due: 0,
        };
        if !self.current()
            || read(self.edit).as_deref() != Some(&pending.next)
            || IsWindowEnabled(self.button) == 0
            || foreground() != self.window
        {
            self.restore(&pending);
            return Err(FAILED);
        }
        if folder {
            let current_attrs = GetFileAttributesW(wide(name).as_ptr());
            if current_attrs == INVALID_FILE_ATTRIBUTES
                || current_attrs & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_REPARSE_POINT) != 0
                || current_attrs & FILE_ATTRIBUTE_DIRECTORY == 0
            {
                self.restore(&pending);
                return Err(FAILED);
            }
            let sent = send(self.button, BM_CLICK, 0, 0, 350);
            self.restore(&pending);
            if sent.is_none() && IsWindow(self.window) != 0 {
                return Err(FAILED);
            }
            if pending.navigating && !pending.original.is_empty() {
                pending.due = millis() + 170;
                return Ok(Some(pending));
            }
            return Ok(None);
        }
        // Queue the verified Open button command instead of re-entering
        // IFileDialog::Show during shell initialization. The caller still
        // requires dismissal and restores the original field on timeout.
        if PostMessageW(self.window, WM_COMMAND, IDOK as usize, self.button as isize) == 0 {
            self.restore(&pending);
            return Err(FAILED);
        }
        if IsWindowVisible(self.window) == 0 {
            return Ok(None);
        }
        pending.due = millis() + 800;
        Ok(Some(pending))
    }
}
#[derive(Default)]
pub(super) struct Probe {
    last: usize,
    next: u64,
    pending: Option<Dialog>,
    active: Option<Dialog>,
    dismissed: Option<Dialog>,
    destinations: Vec<Dialog>,
    parked: Option<(u64, Dialog, String, store::island::recent::Places)>,
}
impl Probe {
    pub(super) fn keep_navigation(
        &mut self,
        d: Dialog,
        device: &str,
        nav: store::island::recent::Places,
        now: u64,
    ) {
        if self.dismissed != Some(d) {
            self.parked = Some((now.saturating_add(20_000), d, device.to_owned(), nav));
        }
    }
    pub(super) fn clear_navigation(&mut self) {
        self.parked = None;
    }
    pub(super) fn resume(
        &mut self,
        d: Dialog,
        device: &str,
        now: u64,
    ) -> Option<store::island::recent::Places> {
        self.parked
            .take()
            .filter(|(until, prior, peer, _)| *until > now && *prior == d && peer == device)
            .map(|v| v.3)
    }
    pub fn dismiss(&mut self, dialog: Dialog) {
        self.clear_navigation();
        self.dismissed = Some(dialog);
    }
    fn eligible(&mut self, invoke: bool) -> Option<Dialog> {
        let dialog = self.active?;
        if invoke {
            self.dismissed = None;
        }
        if self.dismissed == Some(dialog) {
            None
        } else {
            Some(dialog)
        }
    }
    fn remember_intent(&mut self, d: Dialog) -> Dialog {
        if d.mode == "open" {
            return self
                .destinations
                .iter()
                .fold(d, |observed, old| observed.with_intent(*old));
        }
        if !self.destinations.contains(&d) {
            self.destinations.retain(|v| v.window != d.window);
            self.destinations.push(d);
        }
        d
    }
    pub unsafe fn scan(&mut self, invoke: bool) -> Option<Dialog> {
        let front = foreground();
        let now = millis();
        if self.last != front as usize {
            self.destinations.retain(|v| IsWindow(v.window) != 0);
            self.last = front as usize;
            self.next = 0;
            self.active = None;
            self.pending = None;
            // A brief Alt-Tab or a validation prompt isn't a request to
            // reopen a sidecar the user deliberately closed.
            if self.dismissed.is_some_and(|d| IsWindow(d.window) == 0) {
                self.dismissed = None;
            }
        }
        if now >= self.next {
            if self.parked.as_ref().is_some_and(|(expires, d, ..)| {
                *expires <= now
                    || IsWindow(d.window) == 0
                    || IsChild(d.window, d.button) == 0
                    || IsChild(d.window, d.edit) == 0
            }) {
                self.parked = None;
            }
            // Windows exposes IDOK and the filename edit while the shell view
            // is still initializing. Submitting from that nested message loop
            // can fire OnFileOk before Show() is ready to return. Require the
            // same window, controls, thread and mode on two separate ticks.
            let candidate = Dialog::detect(front).map(|d| self.remember_intent(d));
            if candidate.is_some() && candidate != self.active && candidate != self.pending {
                self.active = None;
                self.pending = candidate;
                self.next = now + 150;
            } else {
                self.active = candidate;
                self.pending = None;
                self.next = now + 300;
            }
        }
        self.eligible(invoke)
    }
}
#[test]
fn sidecar_respects_dismissal_and_save_dialog_intent() {
    let mut p = Probe::default();
    let open = Dialog {
        window: null_mut(),
        edit: null_mut(),
        button: null_mut(),
        pid: 1,
        thread: 1,
        mode: "open",
    };
    p.active = Some(open);
    assert_eq!(p.eligible(false).map(|d| d.mode), Some("open"));
    p.dismiss(open);
    assert!(p.eligible(false).is_none());
    assert!(p.eligible(true).is_some() && p.eligible(false).is_some());
    for mode in ["save", "folder"] {
        let dialog = Dialog { mode, ..open };
        p = Probe {
            active: Some(dialog),
            ..Default::default()
        };
        assert_eq!(p.remember_intent(dialog).mode, mode);
        assert_eq!(p.remember_intent(open).mode, mode);
        assert_eq!(p.remember_intent(Dialog { pid: 2, ..open }).mode, "open");
        assert_eq!(p.eligible(false).map(|d| d.mode), Some(mode));
        assert!(p.eligible(true).is_some() && p.eligible(false).is_some());
        p.dismiss(dialog);
        assert!(p.eligible(false).is_none());
    }
    for dpi in [96, 120, 144, 192] {
        let work = [-1920, 0, 0, 1040];
        let [l, t, r, b] = position(work, work, dpi);
        assert!(l >= work[0] && r <= 0 && t >= 72 * dpi / 96 && b <= 1040 - 112 * dpi / 96);
        assert!(b - t >= 190 * dpi / 96 && r - l >= 288 * dpi / 96);
    }
    // Neither side has 356 DIP, but the compact panel fits without overlap.
    assert_eq!(
        position([110, 80, 960, 710], [0, 0, 1280, 740], 96),
        [968, 80, 1280, 628]
    );
}
#[test]
fn picker_guards_mode_and_placement() {
    assert_eq!(mode("打开(&O)"), Some("open"));
    assert_eq!(
        preferred_types("图片（*.JPG; *.png, *.jpg）"),
        vec!["jpg", "png"]
    );
    assert!(preferred_types("所有文件 (*.*)").is_empty());
    assert!(preferred_types("其他类型").is_empty());
    assert_eq!(mode("另存為(&S)"), Some("save"));
    assert_eq!(mode("打开（O）"), Some("open"));
    assert_eq!(mode("Upload files…"), Some("open"));
    assert_eq!(mode("Choose Files (&C)"), Some("open"));
    assert_eq!(mode("Open (read only)"), None);
    assert_eq!(mode("OK"), None);
    assert_eq!(mode("&Save As"), Some("save"));
    assert_eq!(mode("选择文件夹"), Some("folder"));
    assert_eq!(mode("确定"), None);
    assert_eq!(
        local_path(r"C:\Work", true, "save").as_deref(),
        Some("C:\\Work\\")
    );
    for f in [
        r"\\server\name",
        r"C:\file:stream",
        r"C:\..\file",
        "C:\\test\n",
    ] {
        assert!(local_path(f, false, "open").is_none())
    }
    assert!(local_path(r"C:\Work\report.txt", false, "save").is_none());
    assert_eq!(
        position([300, 100, 1200, 900], [0, 0, 1920, 1040], 96),
        [1208, 100, 1564, 648]
    );
    assert_eq!(
        position([-1400, 800, -100, 1000], [-1920, 0, 0, 1040], 120),
        [-1855, 535, -1410, 1040]
    );
}
