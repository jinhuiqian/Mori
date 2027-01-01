//! The label entry has its own focus, undo buffer and IME composition.
//! Only create its child EDIT while the task sidebar is being edited.
use super::*;

const ID: usize = 0x450;
pub(super) const KEY: u32 = WM_APP + 0x7b2;

#[derive(Default)]
pub(super) struct TagField {
    pub window: Cell<HWND>,
    face: edit_face::Face,
    reader: RefCell<crate::accessible::Field>,
    font: Cell<HFONT>,
    size: Cell<i32>,
    editing: Cell<bool>,
    setting: Cell<bool>,
    rect: Cell<Option<[i32; 4]>>,
}

unsafe extern "system" fn input(
    w: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    _id: usize,
    data: usize,
) -> isize {
    let host = &*(data as *const Host);
    let field = &host.tag;
    match msg {
        WM_NCDESTROY => {
            RemoveWindowSubclass(w, Some(input), ID);
            if field.window.get() == w {
                field.window.set(null_mut());
            }
            return DefSubclassProc(w, msg, wp, lp);
        }
        WM_IME_STARTCOMPOSITION | WM_IME_ENDCOMPOSITION => {
            field.editing.set(msg == WM_IME_STARTCOMPOSITION);
            field.face.changed();
            InvalidateRect(w, null(), 1);
        }
        WM_KILLFOCUS => {
            field.editing.set(false);
            InvalidateRect(host.hwnd, null(), 0);
        }
        WM_MOUSEWHEEL => return SendMessageW(host.hwnd, msg, wp, lp),
        WM_CHAR | WM_PASTE | WM_COPY | WM_CUT if host.locked.get() => return 0,
        WM_KEYDOWN if !field.editing.get() => match wp as u16 {
            VK_RETURN | VK_ESCAPE | VK_TAB => {
                PostMessageW(host.hwnd, KEY, wp, w as isize);
                return 0;
            }
            VK_A if GetKeyState(VK_CONTROL as i32) < 0 => {
                SendMessageW(w, EM_SETSEL, 0, -1);
                return 0;
            }
            _ => {}
        },
        WM_CHAR if matches!(wp, 9 | 10 | 13 | 27) && !field.editing.get() => return 0,
        WM_PAINT | WM_PRINTCLIENT
            if !field.editing.get()
                && field
                    .face
                    .paint(host, w, (msg == WM_PRINTCLIENT).then_some(wp as HDC)) =>
        {
            return 0
        }
        _ => {}
    }
    field.face.forward(host, w, msg, wp, lp)
}

impl TagField {
    pub unsafe fn active(&self) -> bool {
        !self.window.get().is_null() && GetFocus() == self.window.get()
    }
    pub unsafe fn clear(&self) {
        let w = self.window.replace(null_mut());
        self.reader.borrow_mut().clear();
        if !w.is_null() && IsWindow(w) != 0 && GetDlgCtrlID(w) == ID as i32 {
            RemoveWindowSubclass(w, Some(input), ID);
            DestroyWindow(w);
        }
        let font = self.font.replace(null_mut());
        if !font.is_null() {
            DeleteObject(font);
        }
        self.size.set(0);
        self.rect.set(None);
        self.editing.set(false);
        self.face.reset();
    }
    pub unsafe fn changed(&self, host: &Host) {
        if self.setting.get() || host.locked.get() {
            return;
        }
        let mut buf = [0u16; 257];
        let n = GetWindowTextW(self.window.get(), buf.as_mut_ptr(), buf.len() as i32);
        if let Ok(mut app) = host.app.try_borrow_mut() {
            let value = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
            if app.task_rail.text != value {
                app.task_rail.text = value;
                app.task_rail.warning = None;
                app.task_rail.follow_input = true;
            }
        }
        self.face.changed();
        InvalidateRect(host.hwnd, null(), 0);
    }
    pub unsafe fn sync(&self, host: &Host, dpi: f32, open: bool) {
        if !open && self.window.get().is_null() {
            return;
        }
        let layout = {
            let a = host.app.borrow();
            a.controls
                .label_edit
                .filter(|_| {
                    !host.locked.get()
                        && !a.switching
                        && a.route.page == Page::Todo
                        && a.panel.is_none()
                        && a.photos.viewer.is_none()
                })
                .map(|rect| (rect, a.text_scale, a.task_rail.text.clone(), a.busy))
        };
        let Some((area, scale, value, busy)) = layout.filter(|_| open || self.active()) else {
            self.clear();
            return;
        };
        let mut w = self.window.get();
        if w.is_null() {
            w = CreateWindowExW(
                0,
                wide("EDIT").as_ptr(),
                null(),
                WS_CHILD | WS_TABSTOP | ES_AUTOHSCROLL as u32,
                0,
                0,
                0,
                0,
                host.hwnd,
                ID as HMENU,
                GetModuleHandleW(null()),
                null(),
            );
            if w.is_null() {
                return;
            }
            if SetWindowSubclass(w, Some(input), ID, host as *const Host as usize) == 0 {
                DestroyWindow(w);
                return;
            }
            self.window.set(w);
            SendMessageW(w, EM_LIMITTEXT, 256, 0);
            self.reader
                .borrow_mut()
                .update(w, "新标签", (), String::new);
        }
        let px = |v: f32| (v * dpi).round() as i32;
        let em = 13. * scale;
        let size = px(em);
        if self.size.get() != size {
            let font = CreateFontW(
                -size,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                ANTIALIASED_QUALITY as u32,
                0,
                wide("Microsoft YaHei UI").as_ptr(),
            );
            if !font.is_null() {
                SendMessageW(w, WM_SETFONT, font as usize, 0);
                SendMessageW(w, EM_SETMARGINS, 3, 0);
                let last = self.font.replace(font);
                if !last.is_null() {
                    DeleteObject(last);
                }
                self.size.set(size);
            }
        }
        let bounds = [px(area.x), px(area.y), px(area.w), px(area.h)];
        self.face.configure(dpi, em, bounds[2], bounds[3]);
        if self.rect.replace(Some(bounds)) != Some(bounds) {
            SetWindowPos(
                w,
                null_mut(),
                bounds[0],
                bounds[1],
                bounds[2],
                bounds[3],
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        if (GetWindowLongW(w, GWL_STYLE) & ES_READONLY != 0) != busy {
            SendMessageW(w, EM_SETREADONLY, busy as usize, 0);
        }
        if !self.editing.get() && (open || value.is_empty() && GetWindowTextLengthW(w) > 0) {
            self.setting.set(true);
            SetWindowTextW(w, wide(&value).as_ptr());
            self.setting.set(false);
            self.face.changed();
        }
        if open {
            ShowWindow(w, SW_SHOWNA);
            SetFocus(w);
            SendMessageW(w, EM_SETSEL, usize::MAX, -1);
        }
    }
}
impl Drop for TagField {
    fn drop(&mut self) {
        unsafe { self.clear() }
    }
}
