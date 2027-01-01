//! Task editor shared by clipboard, history and screenshot actions.
use super::*;
use std::sync::Arc;
use windows_sys::Win32::UI::Controls::{DRAWITEMSTRUCT, ODS_SELECTED};
mod card;
use card::{Quick, LAST};
pub(super) const FORM: u32 = WM_APP + 0x755;

#[derive(Default)]
pub(super) struct Dialog {
    serial: Cell<u32>,
    editor: RefCell<Option<Box<Editor>>>,
}
impl Dialog {
    pub(super) unsafe fn apply_theme(&self, dark: bool) {
        let hwnd = {
            let Ok(current) = self.editor.try_borrow() else {
                return;
            };
            let Some(e) = current.as_ref() else {
                return;
            };
            if e.quick.dark.replace(dark) == dark {
                return;
            }
            for face in &e.faces {
                face.reset();
            }
            e.hwnd
        };
        launch::chrome(hwnd, dark);
        RedrawWindow(hwnd, null(), null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN);
    }
    pub(super) unsafe fn fit_display(&self) {
        let Some(w) = self
            .editor
            .try_borrow()
            .ok()
            .and_then(|e| e.as_ref().map(|v| v.hwnd))
        else {
            return;
        };
        SendMessageW(w, REFIT, 0, 0);
    }
    pub(super) fn open(&self) -> bool {
        self.editor.borrow().is_some()
    }
    pub(super) unsafe fn recall(&self) -> bool {
        let Some((window, body)) = self
            .editor
            .borrow()
            .as_ref()
            .map(|e| (e.hwnd, e.children[0]))
        else {
            return false;
        };
        // Don't hold a RefCell borrow across native activation callbacks.
        if !cfg!(test) && IsWindow(window) != 0 {
            SetForegroundWindow(window);
            if GetForegroundWindow() == window
                && (GetFocus().is_null() || GetFocus() == window)
                && IsWindowEnabled(body) != 0
                && IsWindowVisible(body) != 0
            {
                SetFocus(body);
            }
        }
        true
    }
    pub(super) fn accepts(&self, ticket: usize) -> bool {
        self.serial.get() as usize == ticket && self.open()
    }
    pub(super) fn dismiss(&self) {
        self.serial.set(self.serial.get().wrapping_add(1).max(1));
        self.editor.take();
    }
}
const BODY: usize = 1;
const DATE: usize = 2;
const TIME: usize = 3;
const SUBMIT: usize = 4;
const CLOSE: usize = 5;
const FADE: usize = 13;
const REFIT: u32 = WM_APP + 0x756;
#[derive(Clone, Copy, Default)]
struct Layout {
    width: f32,
    height: f32,
    fields: [R; LAST],
}
impl Layout {
    fn fit(&self, dpi: f32, area: RECT) -> f32 {
        let width = (area.right - area.left).max(1) as f32;
        let height = (area.bottom - area.top).max(1) as f32;
        dpi.min(width / (self.width + 12.))
            .min(height / (self.height + 19.))
            .max(0.1)
    }
}
struct Editor {
    hwnd: HWND,
    host: HWND,
    ticket: u32,
    scope: String,
    source: String,
    children: [HWND; LAST],
    quick: Quick,
    layout: Layout,
    scale: Cell<f32>,
    font: Cell<HFONT>,
    canvas: RefCell<Option<Canvas>>,
    fields: [crate::accessible::Field; 3],
    faces: [edit_face::Face; 3],
    composing: Cell<HWND>,
    submitting: Cell<bool>,
    feedback: Cell<&'static str>,
    opened: Cell<Option<Instant>>,
    anchor: (i32, i32),
    monitor: RECT,
}
impl Drop for Editor {
    fn drop(&mut self) {
        unsafe {
            for field in &mut self.fields {
                field.clear();
            }
            if !self.hwnd.is_null()
                && GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) == self as *const _ as isize
            {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                DestroyWindow(self.hwnd);
            }
            if !self.font.get().is_null() {
                DeleteObject(self.font.get());
            }
        }
    }
}
fn narrow(s: &str) -> String {
    s.trim()
        .chars()
        .map(|c| match c {
            '０'..='９' => char::from(b'0' + (c as u32 - '０' as u32) as u8),
            '：' => ':',
            '/' | '.' | '／' | '－' => '-',
            _ => c,
        })
        .collect::<String>()
}
fn input_day(day: &str) -> Option<Day> {
    let mut date = narrow(day);
    if date.len() == 8 && date.bytes().all(|v| v.is_ascii_digit()) {
        date.insert(6, '-');
        date.insert(4, '-');
    }
    Day::parse(&date).filter(|d| (2000..=2099).contains(&d.year))
}
fn task(title: String, day: &str, time: &str) -> Result<draft::Draft, &'static str> {
    let title = title.replace("\r\n", "\n").trim().to_string();
    if title.is_empty() {
        return Err("请填写待办内容。");
    }
    if title.encode_utf16().count() > 8448 {
        return Err("内容太长，请缩短后保存。");
    }
    let day = input_day(day)
        .ok_or("请填写有效日期，如 2027-01-15。")?
        .iso();
    let mut raw = narrow(time);
    if matches!(raw.len(), 3 | 4) && raw.bytes().all(|v| v.is_ascii_digit()) {
        raw.insert(raw.len() - 2, ':');
    }
    let minute = if raw.is_empty() {
        -1
    } else {
        let (h, m) = raw
            .split_once(':')
            .filter(|(h, m)| {
                (1..=2).contains(&h.len())
                    && m.len() == 2
                    && h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit())
            })
            .ok_or("请按 14:00 的格式填写时间。")?;
        let (h, m) = (
            h.parse::<i32>().unwrap_or(24),
            m.parse::<i32>().unwrap_or(60),
        );
        if h >= 24 || m >= 60 {
            return Err("请填写有效时间，或清空取消提醒。");
        }
        h * 60 + m
    };
    Ok(draft::Draft {
        title,
        day,
        minute,
        ..Default::default()
    })
}
fn wide_lines(s: &str) -> Vec<u16> {
    wide(&s.replace("\r\n", "\n").replace('\n', "\r\n"))
}
unsafe fn read(w: HWND) -> String {
    let mut text = vec![0; GetWindowTextLengthW(w).clamp(0, 131072) as usize + 1];
    let n = GetWindowTextW(w, text.as_mut_ptr(), text.len() as i32);
    String::from_utf16_lossy(&text[..n.max(0) as usize])
}
impl Editor {
    unsafe fn new(host: &Host, source: String, quick: Quick) -> Option<Box<Self>> {
        let owner = quick.owner();
        let mut cursor: POINT = zeroed();
        GetCursorPos(&mut cursor);
        let (mut ax, mut ay) = (cursor.x, cursor.y);
        let mut rc: RECT = zeroed();
        if !owner.is_null() && GetWindowRect(owner, &mut rc) != 0 {
            ax = rc.left + (rc.right - rc.left) / 2;
            ay = rc.top + (rc.bottom - rc.top) / 2;
        }
        let app = host.app.borrow();
        let scope = "保存在这台电脑".to_owned();
        let motion = app.motion && !cfg!(test);
        drop(app);
        let layout = quick.layout();
        let class = wide("Mori.QuickTask");
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            lpfnWndProc: Some(procedure),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            ..zeroed()
        };
        if RegisterClassW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return None;
        }
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(
            MonitorFromPoint(POINT { x: ax, y: ay }, MONITOR_DEFAULTTONEAREST),
            &mut info,
        ) == 0
        {
            return None;
        }
        let w = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            class.as_ptr(),
            wide("转为待办").as_ptr(),
            WS_POPUP | WS_CLIPCHILDREN,
            ax,
            ay,
            1,
            1,
            owner,
            null_mut(),
            instance,
            null(),
        );
        if w.is_null() {
            return None;
        }
        let mut editor = Box::new(Self {
            hwnd: w,
            host: host.hwnd,
            ticket: host.quick_task.serial.get(),
            scope,
            source,
            children: [null_mut(); LAST],
            quick,
            layout,
            scale: Cell::new(1.),
            font: Cell::new(null_mut()),
            canvas: Default::default(),
            fields: Default::default(),
            faces: Default::default(),
            composing: Cell::new(null_mut()),
            submitting: Cell::new(false),
            feedback: Cell::new(""),
            opened: Cell::new(motion.then(Instant::now)),
            anchor: (ax, ay),
            monitor: info.rcWork,
        });
        let address = &*editor as *const Editor as usize;
        let date = editor.quick.today.iso();
        let labels = [
            "待办内容",
            "日期",
            "提醒时间，留空不提醒",
            "保存待办",
            "取消",
            "明天",
            "下周一",
            "今晚 20:00",
            "明早 09:00",
            "取消提醒",
        ];
        for i in 0..LAST {
            if editor.layout.fields[i].w == 0. {
                continue;
            }
            let edit = i < 3;
            let value = match i {
                0 => &editor.source,
                1 => date.as_str(),
                2 => "",
                _ => labels[i],
            };
            let flags = if edit {
                if i == 0 {
                    (ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN) as u32
                } else {
                    (ES_MULTILINE | ES_AUTOHSCROLL) as u32
                }
            } else {
                BS_OWNERDRAW as u32
            };
            let child = CreateWindowExW(
                0,
                wide(if edit { "EDIT" } else { "BUTTON" }).as_ptr(),
                wide_lines(if edit { "" } else { value }).as_ptr(),
                WS_CHILD | WS_TABSTOP | WS_VISIBLE | flags,
                0,
                0,
                layout.fields[i].w as i32,
                layout.fields[i].h as i32,
                w,
                (i + 1) as HMENU,
                instance,
                null(),
            );
            if child.is_null() {
                // Before GWLP_USERDATA is set Drop cannot identify this window.
                DestroyWindow(w);
                return None;
            }
            editor.children[i] = child;
            if edit {
                SendMessageW(child, EM_SETMARGINS, 3, 0);
                SetWindowTextW(child, wide_lines(value).as_ptr());
                SendMessageW(child, EM_LIMITTEXT, [131072, 16, 12][i], 0);
                editor.fields[i].update(child, labels[i], (), String::new);
            }
            if SetWindowSubclass(child, Some(child_proc), i + 1, address) == 0 {
                DestroyWindow(w);
                return None;
            }
        }
        SetWindowLongPtrW(w, GWLP_USERDATA, address as isize);
        launch::chrome(w, editor.quick.dark.get());
        editor.arrange(layout.fit(GetDpiForWindow(w).max(96) as f32 / 96., info.rcWork));
        editor.quick.set_when(&editor, &date, "");
        editor.quick.attached();
        editor.enable(true);
        editor.enter(if editor.opened.get().is_some() {
            0.
        } else {
            1.
        });
        if !cfg!(test) {
            ShowWindow(w, SW_SHOWNORMAL);
            SetForegroundWindow(w);
            SetFocus(editor.children[0]);
            if editor.quick.photo.is_some() {
                SendMessageW(editor.children[0], EM_SETSEL, 0, -1);
            } else {
                let end = GetWindowTextLengthW(editor.children[0]);
                SendMessageW(editor.children[0], EM_SETSEL, end as usize, end as isize);
            }
            if editor.opened.get().is_some() && SetTimer(w, FADE, 12, None) == 0 {
                editor.opened.set(None);
                editor.enter(1.);
            }
        }
        Some(editor)
    }
    unsafe fn arrange(&self, scale: f32) {
        self.scale.set(scale);
        self.canvas.take();
        let px = |n: f32| (n * scale).round() as i32;
        let font = CreateFontW(
            -px(14.),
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
        for (i, child) in self.children.iter().copied().enumerate() {
            if child.is_null() {
                continue;
            }
            if !font.is_null() {
                SendMessageW(child, WM_SETFONT, font as usize, 0);
            }
            let mut b = self.layout.fields[i];
            if i == 0 {
                b = b.inset(11.);
            } else if i < 3 {
                b = r(b.x + 34., b.mid().1 - 10., b.w - 39., 21.);
            }
            if i < 3 {
                SendMessageW(child, EM_SETMARGINS, 3, 0);
                self.faces[i].configure(scale, 14., px(b.w), px(b.h));
            }
            SetWindowPos(
                child,
                null_mut(),
                px(b.x),
                px(b.y),
                px(b.w),
                px(b.h),
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            if i == 1 || i == 2 {
                SendMessageW(child, EM_SETSEL, 0, 0);
                SendMessageW(
                    child,
                    windows_sys::Win32::UI::Controls::EM_SCROLLCARET,
                    0,
                    0,
                );
            }
        }
        self.quick.arrange_picker(self);
        if !font.is_null() {
            let old = self.font.replace(font);
            if !old.is_null() {
                DeleteObject(old);
            }
        }
    }
    unsafe fn fit_to(&self, p: RECT, work: RECT, dpi: u32) {
        let s = self.layout.fit(dpi.max(96) as f32 / 96., work);
        if self.scale.get() != s {
            self.arrange(s);
        }
        let width = (self.layout.width * s).round() as i32;
        let height = (self.layout.height * s).round() as i32;
        let next = RECT {
            right: p.left + width,
            bottom: p.top + height,
            ..p
        };
        if let Some(r) = fit_work_area(next, work) {
            SetWindowPos(
                self.hwnd,
                null_mut(),
                r.left,
                r.top,
                width,
                height,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            InvalidateRect(self.hwnd, null(), 0);
        }
    }
    unsafe fn end_arrival(&self) {
        if self.opened.take().is_some() {
            KillTimer(self.hwnd, FADE);
            SetLayeredWindowAttributes(self.hwnd, 0, 255, LWA_ALPHA);
        }
    }
    unsafe fn enter(&self, f: f32) {
        let s = self.scale.get();
        let px = |n: f32| (n * s).round() as i32;
        let (a, b) = self.anchor;
        let (w, h) = (px(self.layout.width), px(self.layout.height));
        let screen = self.monitor;
        let gap = px(6.);
        let (x, y) = (
            (a - w / 2)
                .min(screen.right - w - gap)
                .max(screen.left + gap),
            (b - h / 2)
                .min(screen.bottom - h - gap)
                .max(screen.top + gap),
        );
        let left = (1. - f.clamp(0., 1.)).powi(3);
        let alpha = 1. - (1. - (f * 145. / 120.).min(1.)).powi(3);
        SetLayeredWindowAttributes(self.hwnd, 0, (255. * alpha).round() as u8, LWA_ALPHA);
        SetWindowPos(
            self.hwnd,
            null_mut(),
            x,
            y + px(7. * left),
            w,
            h,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
    unsafe fn enable(&self, active: bool) {
        self.submitting.set(!active);
        for &w in &self.children {
            if !w.is_null() {
                EnableWindow(w, active as i32);
            }
        }
        EnableWindow(
            self.children[SUBMIT - 1],
            (active && GetWindowTextLengthW(self.children[0]) > 0) as i32,
        );
        InvalidateRect(self.children[SUBMIT - 1], null(), 0);
    }
    fn ink(&self) -> edit_face::FieldInk {
        let palette = Colors::new(self.quick.dark.get());
        edit_face::FieldInk {
            bg: palette.paper,
            text: palette.ink,
            accent: palette.accent,
            mono: false,
            hint: None,
        }
    }
    unsafe fn note(&self, text: &'static str) {
        self.feedback.set(text);
        InvalidateRect(self.hwnd, null(), 0);
    }
    unsafe fn post(&self, id: usize) {
        PostMessageW(self.host, FORM, self.ticket as usize, id as isize);
    }

    unsafe fn paint(&self, dc: HDC, button: Option<&DRAWITEMSTRUCT>) {
        let s = self.scale.get();
        let px = |v: f32| (v * s).round() as i32;
        let (w, h) = (self.layout.width, self.layout.height);
        let Ok(mut holder) = self.canvas.try_borrow_mut() else {
            return;
        };
        if holder.is_none() {
            *holder = Canvas::panel(px(w), px(h), s, &font_root()).ok();
        }
        let Some(c) = holder.as_mut() else {
            return;
        };
        self.quick.paint(self, c, button);
        if !c.finish() {
            return;
        }
        if let Some(info) = button {
            let Some(b) = self
                .layout
                .fields
                .get((info.CtlID as usize).wrapping_sub(1))
            else {
                return;
            };
            BitBlt(
                dc,
                0,
                0,
                px(b.w),
                px(b.h),
                c.dc(),
                px(b.x),
                px(b.y),
                SRCCOPY,
            );
        } else {
            BitBlt(dc, 0, 0, px(w), px(h), c.dc(), 0, 0, SRCCOPY);
        }
    }
    unsafe fn message(&self, msg: u32, wp: usize, lp: isize) -> Option<isize> {
        let w = self.hwnd;
        if self.quick.message(self, msg, wp, lp) {
            return Some(0);
        }
        match msg {
            WM_PAINT => {
                let mut paint = zeroed();
                let dc = BeginPaint(w, &mut paint);
                self.paint(dc, None);
                EndPaint(w, &paint);
            }
            WM_DRAWITEM if (SUBMIT..=LAST).contains(&wp) && lp != 0 => {
                let d = &*(lp as *const DRAWITEMSTRUCT);
                self.paint(d.hDC, Some(d));
                return Some(1);
            }
            WM_ERASEBKGND => return Some(1),
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
                let dc = wp as HDC;
                let palette = Colors::new(self.quick.dark.get());
                let (ink, bg) = (palette.ink, palette.paper);
                SetTextColor(dc, bgr(ink));
                SetBkColor(dc, bgr(bg));
                SetDCBrushColor(dc, bgr(bg));
                return Some(GetStockObject(DC_BRUSH) as isize);
            }
            WM_CLOSE => self.post(CLOSE),
            REFIT => {
                let mut p = zeroed();
                if GetWindowRect(w, &mut p) != 0 {
                    if let Some(work) = nearest_work(&p) {
                        self.end_arrival();
                        self.fit_to(p, work, GetDpiForWindow(w));
                    }
                }
            }
            WM_TIMER if wp == FADE => {
                let Some(opened) = self.opened.get() else {
                    return Some(0);
                };
                let t = opened.elapsed().as_secs_f32() / 0.145;
                self.enter(t);
                if t >= 1. {
                    self.end_arrival();
                }
            }
            WM_DPICHANGED if lp != 0 => {
                self.end_arrival();
                let p = *(lp as *const RECT);
                let mut monitor: MONITORINFO = zeroed();
                monitor.cbSize = size_of::<MONITORINFO>() as u32;
                let work =
                    if GetMonitorInfoW(MonitorFromRect(&p, MONITOR_DEFAULTTONEAREST), &mut monitor)
                        != 0
                    {
                        monitor.rcWork
                    } else {
                        self.monitor
                    };
                self.fit_to(p, work, wp as u16 as u32);
            }
            WM_COMMAND => {
                let id = wp & 0xffff;
                let code = wp >> 16;
                if (BODY..=TIME).contains(&id) && code == EN_CHANGE as usize {
                    self.faces[id - 1].changed();
                    self.quick.changed(self, id);
                    if self.quick.choosing() {
                        return Some(0);
                    }
                    if !self.submitting.get() {
                        EnableWindow(
                            self.children[SUBMIT - 1],
                            (GetWindowTextLengthW(self.children[0]) > 0) as i32,
                        );
                    }
                    if !self.feedback.get().is_empty() {
                        self.note("")
                    }
                } else if (SUBMIT..=LAST).contains(&id)
                    && code == BN_CLICKED as usize
                    && lp as HWND == self.children[id - 1]
                {
                    if id > CLOSE {
                        self.quick.apply(self, id)
                    } else {
                        self.post(id)
                    }
                }
            }
            WM_LBUTTONDOWN if ((lp >> 16) as i16 as f32) < 44. * self.scale.get() => {
                self.end_arrival();
                ReleaseCapture();
                SendMessageW(w, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
            }
            _ => return None,
        }
        Some(0)
    }
}

unsafe extern "system" fn procedure(w: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    let ptr = GetWindowLongPtrW(w, GWLP_USERDATA) as *const Editor;
    if !ptr.is_null() {
        if let Some(v) = (*ptr).message(msg, wp, lp) {
            return v;
        }
    }
    DefWindowProcW(w, msg, wp, lp)
}
unsafe extern "system" fn child_proc(
    w: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    id: usize,
    data: usize,
) -> isize {
    let editor = &*(data as *const Editor);
    let field = matches!(id, BODY | DATE | TIME);
    if field {
        let face = &editor.faces[id - 1];
        match msg {
            WM_IME_STARTCOMPOSITION => {
                editor.composing.set(w);
                face.changed();
                InvalidateRect(w, null(), 1);
            }
            WM_IME_ENDCOMPOSITION => {
                let result = DefSubclassProc(w, msg, wp, lp);
                editor.composing.set(null_mut());
                editor.quick.changed(editor, id);
                InvalidateRect(w, null(), 1);
                return result;
            }
            WM_PAINT | WM_PRINTCLIENT
                if editor.composing.get() != w
                    && face.paint_input(
                        w,
                        (msg == WM_PRINTCLIENT).then_some(wp as HDC),
                        editor.ink(),
                    ) =>
            {
                return 0
            }
            _ => {}
        }
    }
    if msg == WM_KEYDOWN && id <= TIME && matches!(wp as u16, VK_RETURN | VK_ESCAPE | VK_TAB) {
        use windows_sys::Win32::UI::Input::Ime::*;
        let input = ImmGetContext(w);
        if !input.is_null() {
            let composing = ImmGetCompositionStringW(input, GCS_COMPSTR, null_mut(), 0) > 0;
            ImmReleaseContext(w, input);
            if composing {
                return DefSubclassProc(w, msg, wp, lp);
            }
        }
    }
    if editor.quick.input(editor, id, msg, wp) {
        return 0;
    }
    match msg {
        WM_SETTEXT if id <= TIME => {
            // A multiline EDIT does not notify its owner when its entire
            // text is replaced (e.g. by an access technology).
            let result = DefSubclassProc(w, msg, wp, lp);
            SendMessageW(
                editor.hwnd,
                WM_COMMAND,
                id | ((EN_CHANGE as usize) << 16),
                w as isize,
            );
            return result;
        }
        WM_KEYDOWN if wp == VK_ESCAPE as usize => {
            editor.post(CLOSE);
            return 0;
        }
        WM_KEYDOWN if wp == VK_TAB as usize => {
            let n = editor.children.len();
            for offset in 1..=n {
                let step = if GetKeyState(VK_SHIFT as i32) < 0 {
                    n - offset
                } else {
                    offset
                };
                let next = editor.children[(id - 1 + step) % n];
                if !next.is_null()
                    && IsWindowEnabled(next) != 0
                    && GetWindowLongW(next, GWL_STYLE) as u32 & WS_VISIBLE != 0
                {
                    SetFocus(next);
                    break;
                }
            }
            return 0;
        }
        WM_KEYDOWN
            if wp == VK_RETURN as usize
                && (GetKeyState(VK_SHIFT as i32) >= 0
                    || id >= SUBMIT
                    || GetKeyState(VK_CONTROL as i32) < 0) =>
        {
            if id >= SUBMIT {
                SendMessageW(w, BM_CLICK, 0, 0);
            } else {
                editor.post(SUBMIT);
            }
            return 0;
        }
        WM_CHAR if wp == 9 || wp == 27 || wp == 13 && GetKeyState(VK_SHIFT as i32) >= 0 => {
            return 0
        }
        WM_KEYDOWN if wp == VK_A as usize && id <= TIME && GetKeyState(VK_CONTROL as i32) < 0 => {
            SendMessageW(w, EM_SETSEL, 0, -1);
            return 0;
        }
        WM_KILLFOCUS | WM_SETFOCUS => {
            InvalidateRect(editor.hwnd, null(), 0);
        }
        WM_NCDESTROY => {
            RemoveWindowSubclass(w, Some(child_proc), id);
        }
        _ => {}
    }
    if field && msg != WM_NCDESTROY {
        return editor.faces[id - 1].forward_input(w, msg, wp, lp, editor.composing.get() == w);
    }
    DefSubclassProc(w, msg, wp, lp)
}

impl Host {
    #[cfg(test)]
    pub(super) unsafe fn pending_quick_title(&self) -> Option<String> {
        let holding = self.quick_task.editor.borrow();
        Some(read(holding.as_ref()?.children[0]))
    }
    pub(super) unsafe fn form_command(&self, id: usize) {
        let holding = self.quick_task.editor.borrow();
        let Some(e) = holding.as_ref() else {
            return;
        };
        if e.quick.choosing() {
            if matches!(id, CLOSE | SUBMIT) {
                e.quick.finish(e, id == SUBMIT);
            }
            return;
        }
        if id == CLOSE {
            if e.submitting.get() {
                return;
            }
            let picker = e.quick.picker;
            drop(holding);
            self.quick_task.dismiss();
            self.finish_quick_capture(picker, false);
            return;
        }
        if id != SUBMIT || e.submitting.get() {
            return;
        }
        let value = read(e.children[0]);
        let mut app = self.app.borrow_mut();
        if !app.loaded || app.busy || app.switching {
            e.note("正在保存，请稍后重试。");
            return;
        }
        match e.quick.draft(e, value) {
            Ok(draft) => {
                let image = e.quick.photo.clone();
                app.request(Command::Add(draft, image));
                if app.busy {
                    e.enable(false);
                    e.note("");
                } else {
                    e.note("未能提交，请重试。");
                }
            }
            Err(reason) => e.note(reason),
        }
    }
    pub(super) unsafe fn editor_receipt(&self) {
        let holding = self.quick_task.editor.borrow();
        let Some(e) = holding.as_ref().filter(|v| v.submitting.get()) else {
            return;
        };
        let app = self.app.borrow();
        if app.busy {
            return;
        }
        if let Some(reason) = app.error {
            e.enable(true);
            e.note(reason);
            return;
        }
        let (picker, photo) = (e.quick.picker, e.quick.photo.clone());
        drop(app);
        drop(holding);
        self.quick_task.dismiss();
        if let Some(photo) = photo {
            let mut app = self.app.borrow_mut();
            app.photos.add(&photo);
            if !picker.is_null() {
                app.shot(history::Op::Add(photo.png, None));
            }
        }
        self.finish_quick_capture(picker, true);
    }
}

#[cfg(test)]
unsafe fn capture_form(e: &Editor, name: &str) {
    let Some(dir) = std::env::var_os("MORI_DESKTOP_TEST_FRAMES") else {
        return;
    };
    let mut rect: RECT = zeroed();
    GetClientRect(e.hwnd, &mut rect);
    let mut frame = crate::graphics::Buffer::alloc(rect.right, rect.bottom).unwrap();
    e.paint(frame.dc, None);
    for &input in &e.children[..3] {
        if input.is_null() || GetWindowLongW(input, GWL_STYLE) as u32 & WS_VISIBLE == 0 {
            continue;
        }
        let mut pos: RECT = zeroed();
        GetWindowRect(input, &mut pos);
        let mut p = POINT {
            x: pos.left,
            y: pos.top,
        };
        ScreenToClient(e.hwnd, &mut p);
        let saved = SaveDC(frame.dc);
        SetViewportOrgEx(frame.dc, p.x, p.y, null_mut());
        IntersectClipRect(frame.dc, 0, 0, pos.right - pos.left, pos.bottom - pos.top);
        SendMessageW(
            input,
            WM_PRINTCLIENT,
            frame.dc as usize,
            (PRF_CLIENT | PRF_ERASEBKGND) as isize,
        );
        RestoreDC(frame.dc, saved);
    }
    GdiFlush();
    let file = std::fs::File::create(PathBuf::from(dir).join(name)).unwrap();
    let mut png = png::Encoder::new(file, rect.right as u32, rect.bottom as u32);
    png.set_color(png::ColorType::Rgba);
    let bits = frame.pixels();
    for p in bits.chunks_exact_mut(4) {
        p.swap(0, 2);
        p[3] = 255;
    }
    png.write_header().unwrap().write_image_data(bits).unwrap();
}

#[test]
fn task_fields_accept_fullwidth_dates_and_reject_invalid_times() {
    assert_eq!(
        task("核对".into(), "２０２７／２／２８", "９：１２")
            .unwrap()
            .minute,
        552
    );
    assert_eq!(task("核对".into(), "20270228", "935").unwrap().minute, 575);
    assert!(task("核对".into(), "20270229", "1200").is_err());
    assert!(task("核对".into(), "20270228", "2760").is_err());
}
