use super::*;
use windows::Win32::UI::Controls::RichEdit as rich;
use windows_sys::Win32::UI::Controls::EM_GETSEL;
const EDGE_TIMER: usize = 0x774;
const FIELD_ID: *const u16 = windows_sys::core::w!("Mori.Capture.PlainInput");
unsafe extern "system" fn edit_proc(
    w: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    _: usize,
    rich_input: usize,
) -> isize {
    match msg {
        WM_NCDESTROY => {
            RemovePropW(w, FIELD_ID);
            RemoveWindowSubclass(w, Some(edit_proc), 1);
        }
        WM_PASTE if rich_input != 0 => {
            return SendMessageW(w, rich::EM_PASTESPECIAL, 13, 0);
        }
        WM_CHAR if rich_input != 0 && wp == 22 => {
            return SendMessageW(w, rich::EM_PASTESPECIAL, 13, 0);
        }
        WM_KEYDOWN
            if rich_input != 0 && wp == VK_INSERT as usize && GetKeyState(VK_SHIFT as i32) < 0 =>
        {
            return SendMessageW(w, rich::EM_PASTESPECIAL, 13, 0);
        }
        WM_KEYDOWN if wp == VK_ESCAPE as usize => {
            dispatch(GetParent(w), BACK);
            return 0;
        }
        WM_KEYDOWN if wp == VK_RETURN as usize && GetKeyState(VK_CONTROL as i32) < 0 => {
            dispatch(GetParent(w), COPY);
            return 0;
        }
        WM_KEYDOWN if wp == VK_A as usize && GetKeyState(VK_CONTROL as i32) < 0 => {
            SendMessageW(w, EM_SETSEL, 0, -1);
            return 0;
        }
        WM_LBUTTONUP | WM_KEYUP | WM_SETFOCUS | WM_KILLFOCUS => {
            InvalidateRect(GetParent(w), null(), 0);
        }
        _ => {}
    }
    DefSubclassProc(w, msg, wp, lp)
}
fn merge(value: &str) -> String {
    let cjk = |c: char| matches!(c,'\u{3000}'..='\u{303f}'|'\u{3400}'..='\u{9fff}'|'\u{f900}'..='\u{faff}'|'\u{ff00}'..='\u{ffef}');
    let mut out = String::with_capacity(value.len());
    let mut gap = false;
    for line in value.split('\n').map(str::trim) {
        if line.is_empty() {
            gap = true;
            continue;
        }
        if !out.is_empty() {
            if gap {
                out.push_str("\r\n\r\n");
            } else if out
                .strip_suffix('-')
                .is_some_and(|s| s.ends_with(|c: char| c.is_ascii_alphanumeric()))
                && line.starts_with(|c: char| c.is_ascii_alphabetic())
            {
                out.pop();
            } else if !out.ends_with(cjk) && !line.starts_with(cjk) {
                out.push(' ')
            }
        }
        out.push_str(line);
        gap = false;
    }
    out
}
impl Review {
    pub(super) unsafe fn release_input(&mut self) {
        let edit = std::mem::replace(&mut self.input, null_mut());
        if !edit.is_null() && GetPropW(edit, FIELD_ID) as usize == self.save_ticket as usize {
            DestroyWindow(edit);
        }
    }
    pub(in super::super) unsafe fn attach(&mut self, w: HWND) -> bool {
        if self.page == Page::Text && !self.ensure_input(w) {
            return false;
        }
        self.begin(w);
        true
    }
    pub(super) unsafe fn ensure_input(&mut self, w: HWND) -> bool {
        if self.input.is_null() {
            self.rich = drawing::rich::Library::load();
            let (class, flags) = if self.rich.is_some() {
                ("RICHEDIT50W", rich::ES_NOOLEDRAGDROP)
            } else {
                ("EDIT", 0)
            };
            self.input = CreateWindowExW(
                0,
                wide(class).as_ptr(),
                null(),
                WS_CHILD
                    | flags
                    | WS_TABSTOP
                    | WS_VSCROLL
                    | (ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL | ES_NOHIDESEL) as u32,
                0,
                0,
                1,
                1,
                w,
                1 as HMENU,
                GetModuleHandleW(null()),
                null(),
            );
            if self.input.is_null() {
                return false;
            }
            if SetPropW(self.input, FIELD_ID, self.save_ticket as usize as _) == 0
                || SetWindowSubclass(
                    self.input,
                    Some(edit_proc),
                    1,
                    usize::from(self.rich.is_some()),
                ) == 0
            {
                DestroyWindow(self.input);
                self.input = null_mut();
                return false;
            }
            if self.rich.is_some() {
                // Use exact paragraph spacing. Accept Unicode text only
                // on paste and disable OLE drag-in at creation.
                SendMessageW(
                    self.input,
                    rich::EM_SETBKGNDCOLOR,
                    0,
                    bgr(Colors::new(self.dark).paper) as isize,
                );
                SendMessageW(
                    self.input,
                    rich::EM_SETEVENTMASK,
                    0,
                    rich::ENM_CHANGE as isize,
                );
            }
            self.reader.update(self.input, "识别结果", (), String::new);
            self.font = CreateFontW(
                -(15. * self.scale).round() as i32,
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
                CLEARTYPE_QUALITY as u32,
                0,
                wide("Segoe UI").as_ptr(),
            );
            if !self.font.is_null() {
                SendMessageW(self.input, WM_SETFONT, self.font as usize, 0);
            }
            SendMessageW(self.input, EM_SETMARGINS, 3, 0);
            if self.rich.is_some() {
                SendMessageW(self.input, rich::EM_EXLIMITTEXT, 0, 262144);
            } else {
                SendMessageW(self.input, EM_LIMITTEXT, 262144, 0);
            }
        }
        true
    }
    pub(super) unsafe fn set_text(&self, s: &str) {
        if !self.input.is_null() {
            let normalized = s.replace("\r\n", "\n").replace('\r', "\n");
            let s = normalized.replace('\n', if self.rich.is_some() { "\r" } else { "\r\n" });
            SetWindowTextW(self.input, wide(&s).as_ptr());
            if self.rich.is_some() {
                let mut format = rich::CHARFORMATW::default();
                format.cbSize = size_of::<rich::CHARFORMATW>() as u32;
                format.dwMask = rich::CFM_COLOR;
                format.crTextColor =
                    windows::Win32::Foundation::COLORREF(bgr(Colors::new(self.dark).ink));
                SendMessageW(
                    self.input,
                    rich::EM_SETCHARFORMAT,
                    rich::SCF_ALL as usize,
                    &format as *const _ as isize,
                );
                SendMessageW(self.input, EM_SETSEL, 0, -1);
                let mut spacing = rich::PARAFORMAT2::default();
                spacing.Base.cbSize = size_of::<rich::PARAFORMAT2>() as u32;
                spacing.Base.dwMask = rich::PFM_LINESPACING;
                spacing.bLineSpacingRule = 4;
                spacing.dyLineSpacing = 24 * 15;
                SendMessageW(
                    self.input,
                    rich::EM_SETPARAFORMAT,
                    0,
                    &spacing as *const _ as isize,
                );
                SendMessageW(
                    self.input,
                    windows_sys::Win32::UI::Controls::EM_EMPTYUNDOBUFFER,
                    0,
                    0,
                );
            }
            SendMessageW(self.input, EM_SETSEL, 0, 0);
        }
    }
    pub(super) unsafe fn range(&self) -> Option<(u32, u32)> {
        if self.input.is_null() {
            return None;
        }
        let (mut a, mut b) = (0, 0);
        SendMessageW(
            self.input,
            EM_GETSEL,
            (&mut a as *mut u32) as usize,
            (&mut b as *mut u32) as isize,
        );
        Some((a, b))
    }
    unsafe fn value(&self) -> Vec<u16> {
        let mut v = vec![0; GetWindowTextLengthW(self.input).clamp(0, 262144) as usize + 1];
        let n = if self.rich.is_some() {
            // WM_GETTEXT inserts LF after CR, whereas RichEdit selection
            // offsets count a single paragraph separator. Read the raw
            // unit stream and normalise one-to-one, including surrogate pairs.
            let req = rich::GETTEXTEX {
                cb: (v.len() * 2) as u32,
                flags: rich::GT_DEFAULT,
                codepage: 1200,
                ..Default::default()
            };
            let n = SendMessageW(
                self.input,
                rich::EM_GETTEXTEX,
                &req as *const _ as usize,
                v.as_mut_ptr() as isize,
            )
            .max(0) as usize;
            for unit in v.iter_mut().take(n) {
                if *unit == 13 {
                    *unit = 10;
                }
            }
            n
        } else {
            GetWindowTextW(self.input, v.as_mut_ptr(), v.len() as i32).max(0) as usize
        };
        v.truncate(n);
        v
    }
    // A delayed partial-copy command must never fall back to the
    // entire recognized text or translation after selection was cleared.
    pub(super) unsafe fn selection_only(&self) -> String {
        match self.page {
            Page::Pairs => self.pairs.selected(),
            Page::Text => self
                .range()
                .filter(|(start, end)| end > start)
                .and_then(|(start, end)| {
                    let value = self.value();
                    value
                        .get(start as usize..end as usize)
                        .map(String::from_utf16_lossy)
                })
                .unwrap_or_default(),
            _ => String::new(),
        }
    }
    pub(super) unsafe fn selected(&self) -> String {
        if self.page != Page::Text {
            return if self.ready() {
                self.translation()
            } else {
                String::new()
            };
        }
        let v = self.value();
        let (a, b) = self
            .range()
            .filter(|(a, b)| b > a)
            .unwrap_or((0, v.len() as u32));
        String::from_utf16_lossy(v.get(a as usize..b as usize).unwrap_or_default())
    }
    pub(super) unsafe fn merge_lines(&mut self, w: HWND) {
        if let Some((prior, a, b)) = self.merge.take() {
            self.set_text(&prior);
            SendMessageW(self.input, EM_SETSEL, a as usize, b as isize);
            self.edited = prior.replace("\r\n", "\n") != self.original;
        } else {
            let v = self.value();
            let (from, to) = self.range().unwrap_or_default();
            let (a, b) = if from == to {
                (0, v.len())
            } else {
                (from as usize, to as usize)
            };
            let Some(raw) = v.get(a..b).and_then(|s| String::from_utf16(s).ok()) else {
                return;
            };
            let compact = merge(&raw);
            if compact == raw {
                self.status(w, "当前文字没有多余换行");
                return;
            }
            let mut next = String::from_utf16_lossy(&v[..a]);
            next.push_str(&compact);
            next.push_str(&String::from_utf16_lossy(&v[b..]));
            self.set_text(&next);
            self.merge = Some((String::from_utf16_lossy(&v), from, to));
            self.edited = true;
            SendMessageW(
                self.input,
                EM_SETSEL,
                a,
                (a + compact.encode_utf16().count()) as isize,
            );
        }
        self.feedback = "";
        self.has_break = self.value().iter().any(|v| matches!(*v, 10 | 13));
        SetFocus(self.input);
        InvalidateRect(w, null(), 0);
    }
    fn hit(&self, x: f32, y: f32) -> Option<Button> {
        self.buttons
            .iter()
            .find(|(_, r)| r.contains(x, y))
            .map(|(op, _)| *op)
    }
    fn zoom(&mut self, step: i8) {
        self.zoom_at(step, self.geo.source.mid());
    }
    pub(super) fn zoom_at(&mut self, step: i8, anchor: (f32, f32)) {
        if step == 0 {
            self.source_view = Default::default();
            if self.tall_source() {
                let b = self.image_bounds(1.);
                self.source_view.zoom = (self.geo.source.h / b.h.max(1.)).min(1.);
            }
            return;
        }
        self.zoom_steps(step as f32, anchor);
    }
    pub(super) fn zoom_steps(&mut self, steps: f32, anchor: (f32, f32)) {
        if steps == 0. || !steps.is_finite() {
            return;
        }
        let b = self.geo.source;
        let before = self.image_bounds(self.source_view.zoom);
        if before.w <= 0. || before.h <= 0. {
            return;
        }
        let (min, max) = if self.page == Page::Text {
            (
                (self.geo.source.h / self.image_bounds(1.).h.max(1.)).min(0.2),
                256.,
            )
        } else {
            (1., 12.)
        };
        let zoom = (self.source_view.zoom * 1.25f32.powf(steps.clamp(-12., 12.))).clamp(min, max);
        let after = self.image_bounds(zoom);
        let v = &mut self.source_view;
        let x = ((anchor.0 - before.x + v.x) / before.w).clamp(0., 1.);
        let y = ((anchor.1 - before.y + v.y) / before.h).clamp(0., 1.);
        v.x = (after.x + x * after.w - anchor.0).clamp(0., (after.w - b.w).max(0.));
        v.y = (after.y + y * after.h - anchor.1).clamp(0., (after.h - b.h).max(0.));
        v.zoom = zoom;
        v.src = None;
    }
    pub(super) unsafe fn end_edge(&mut self, w: HWND) {
        if self.edge_pointer.take().is_some() && !w.is_null() {
            KillTimer(w, EDGE_TIMER);
        }
    }
    pub(super) fn advance_selection(&mut self, x: f32, y: f32) -> bool {
        if self.page != Page::Pairs || !self.pairs.dragging {
            return false;
        }
        let b = self.geo.frame;
        let distance = y - y.clamp(b.y, b.y + b.h);
        let speed = (distance * 0.38).clamp(-21., 21.);
        let next = (self.scroll + speed).clamp(0., self.max_scroll);
        if self.scroll == next {
            return false;
        }
        self.scroll = next;
        self.pairs.pointer(b, next, x, y, false);
        true
    }
    pub(super) unsafe fn switch_view(&mut self, w: HWND, next: Page) {
        if self.page == next {
            return;
        }
        self.remember_crop();
        self.end_edge(w);
        self.pairs.dragging = false;
        self.source_view.src = None;
        self.thumb_grab = None;
        self.copied_selection = false;
        self.page = next;
        self.image = None;
        self.place(w);
        self.restore_crop();
    }
    unsafe fn execute(&mut self, w: HWND, k: Button) {
        match k {
            Button::Back => dispatch(w, BACK),
            Button::Copy => dispatch(w, COPY),
            Button::CopySelection => dispatch(w, PART),
            Button::Pin => dispatch(w, PIN),
            Button::Translate => dispatch(w, TRANSLATE),
            Button::Recognized => self.show_recognized(w, ""),
            Button::Favorite => dispatch(w, FAVORITE),
            Button::Todo => dispatch(w, TODO),
            Button::Merge => self.merge_lines(w),
            Button::Restore => {
                self.has_break = self.original.contains(['\r', '\n']);
                self.set_text(&self.original);
                self.merge = None;
                self.edited = false;
                self.feedback = "";
                SetFocus(self.input);
            }
            Button::Zoom(step) => self.zoom(step),
            Button::View(next) => self.switch_view(w, next),
            Button::Model => self.model_action(w),
            Button::License => {
                if !packages::license() {
                    self.error = "无法打开模型许可".into();
                }
            }
            Button::Service => self.toggle_service(w),
            Button::Direction => {
                if let Some(zh) = self.target {
                    self.translate(w, !zh);
                }
            }
            Button::Cancel => self.fail(w, "已取消识别"),
            Button::Retry => {
                if let Some(zh) = self.target {
                    self.translate(w, zh)
                } else {
                    self.begin(w)
                }
            }
        }
        InvalidateRect(w, null(), 0);
    }
    pub(in super::super) unsafe fn event(
        &mut self,
        w: HWND,
        msg: u32,
        wp: usize,
        lp: isize,
    ) -> Option<isize> {
        let at = Point {
            x: lp as i16 as i32,
            y: (lp >> 16) as i16 as i32,
        };
        let (x, y) = (at.x as f32 / self.scale, at.y as f32 / self.scale);
        if self.modal
            && matches!(
                msg,
                WM_CLOSE
                    | WM_RBUTTONUP
                    | WM_LBUTTONDOWN
                    | WM_LBUTTONUP
                    | WM_MOUSEWHEEL
                    | WM_MOUSEHWHEEL
                    | WM_KEYDOWN
            )
        {
            return Some(0);
        }
        match msg {
            MODEL_EVENT if self.token == wp => self.model_update(w),
            worker::RESULT => {
                if let Some(update) = self.service.poll(wp) {
                    self.accept(w, update)
                }
            }
            BUILD if self.token == wp => {
                if let Some(done) = self.building.as_ref().and_then(|v| v.rx.try_recv().ok()) {
                    self.complete(w, done);
                }
            }
            WM_TIMER if wp == PART_FEEDBACK => {
                KillTimer(w, PART_FEEDBACK);
                self.copied_selection = false;
                InvalidateRect(w, null(), 0);
            }
            WM_TIMER if wp == EDGE_TIMER => {
                if let Some((x, y)) = self.edge_pointer {
                    if !self.modal && GetCapture() == w && self.advance_selection(x, y) {
                        InvalidateRect(w, null(), 0);
                    } else {
                        self.end_edge(w);
                    }
                } else {
                    KillTimer(w, EDGE_TIMER);
                }
            }
            WM_TIMER if wp == worker::TIMEOUT => {
                // WM_TIMER can already be queued for the previous OCR pass.
                if let Some(deadline) = self.deadline.filter(|_| self.busy) {
                    let left = deadline.saturating_duration_since(std::time::Instant::now());
                    if left.is_zero()
                        || SetTimer(w, worker::TIMEOUT, left.as_millis().max(1) as u32, None) == 0
                    {
                        self.fail(w, "处理超时，请缩小选区或重试。");
                    }
                }
            }
            WM_RBUTTONUP if self.page == Page::Pairs && self.geo.frame.contains(x, y) => {
                let menu = CreatePopupMenu();
                if !menu.is_null() {
                    AppendMenuW(
                        menu,
                        MF_STRING
                            | if self.pairs.selected().is_empty() {
                                MF_GRAYED
                            } else {
                                0
                            },
                        1,
                        wide("复制").as_ptr(),
                    );
                    AppendMenuW(menu, MF_STRING, 2, wide("全选").as_ptr());
                    let mut p = POINT { x: at.x, y: at.y };
                    ClientToScreen(w, &mut p);
                    let command = TrackPopupMenu(
                        menu,
                        TPM_RETURNCMD | TPM_RIGHTBUTTON,
                        p.x,
                        p.y,
                        0,
                        w,
                        null(),
                    );
                    DestroyMenu(menu);
                    if command == 1 {
                        dispatch(w, PART);
                    } else if command == 2 {
                        self.pairs.all();
                        InvalidateRect(w, null(), 0);
                    }
                }
            }
            WM_CLOSE | WM_DISPLAYCHANGE | WM_RBUTTONUP => dispatch(w, BACK),
            WM_ERASEBKGND => return Some(1),
            WM_PAINT => self.paint(w),
            WM_CTLCOLOREDIT if lp as HWND == self.input => {
                let p = Colors::new(self.dark);
                let dc = wp as HDC;
                SetTextColor(dc, bgr(p.ink));
                SetBkColor(dc, bgr(p.paper));
                SetDCBrushColor(dc, bgr(p.paper));
                return Some(GetStockObject(DC_BRUSH) as isize);
            }
            WM_COMMAND if lp as HWND == self.input && (wp >> 16) == EN_CHANGE as usize => {
                let current = self.value();
                self.has_break = current.iter().any(|v| matches!(*v, 10 | 13));
                self.edited = String::from_utf16_lossy(&current).replace("\r\n", "\n")
                    != self.original.replace("\r\n", "\n");
                let resize = !self.feedback.is_empty() || !self.error.is_empty();
                self.merge = None;
                self.copied_selection = false;
                self.error.clear();
                self.feedback = "";
                if resize {
                    self.place(w);
                } else {
                    InvalidateRect(w, null(), 0);
                }
            }
            WM_SETCURSOR => {
                if self.hot.is_none() {
                    let mut point: POINT = zeroed();
                    GetCursorPos(&mut point);
                    ScreenToClient(w, &mut point);
                    let (x, y) = (point.x as f32 / self.scale, point.y as f32 / self.scale);
                    if self.rail_frame().contains(x, y) {
                        let cursor = if self.thumb_grab.is_some() || self.over_rail(x, y) {
                            IDC_ARROW
                        } else if self.page == Page::Pairs {
                            IDC_IBEAM
                        } else {
                            let b = self.image_bounds(self.source_view.zoom);
                            match (b.w > self.geo.source.w + 1., b.h > self.geo.source.h + 1.) {
                                (true, true) => IDC_SIZEALL,
                                (true, false) => IDC_SIZEWE,
                                (false, true) => IDC_SIZENS,
                                _ => IDC_ARROW,
                            }
                        };
                        SetCursor(LoadCursorW(null_mut(), cursor));
                        return Some(1);
                    }
                }
                if self.hot.is_some() {
                    SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                    return Some(1);
                }
                return None;
            }
            WM_MOUSELEAVE => {
                if self.hot.take().is_some() {
                    InvalidateRect(w, null(), 0);
                }
            }
            WM_MOUSEMOVE => {
                let button = self.hit(x, y);
                if button.is_some() && self.hot.is_none() {
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: w,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut track);
                }
                if self.thumb_grab.is_some() {
                    self.move_thumb(y);
                } else if self.page == Page::Pairs && self.pairs.dragging {
                    let b = self.geo.frame;
                    // Tie auto-scroll to elapsed frames instead of the
                    // mouse's report rate. Holding beyond an edge must work.
                    if (y < b.y && self.scroll > 0.)
                        || (y > b.y + b.h && self.scroll < self.max_scroll)
                    {
                        if self.edge_pointer.is_some() || SetTimer(w, EDGE_TIMER, 16, None) != 0 {
                            self.edge_pointer = Some((x, y));
                        }
                    } else {
                        self.end_edge(w);
                    }
                    self.pairs.pointer(b, self.scroll, x, y, false);
                } else if self.source_view.src.is_some() {
                    self.pan_image(at);
                } else if button == self.hot {
                    return Some(0);
                }
                self.hot = button;
                InvalidateRect(w, null(), 0);
            }
            WM_LBUTTONDOWN => {
                self.down = self.hit(x, y);
                if self.down != Some(Button::CopySelection) {
                    self.copied_selection = false;
                }
                let rail = self.down.is_none() && self.begin_rail(x, y);
                if rail && self.page == Page::Text {
                    SetFocus(w);
                }
                if !rail
                    && self.page == Page::Pairs
                    && self.geo.frame.contains(x, y)
                    && self.down.is_none()
                {
                    self.pairs.pointer(self.geo.frame, self.scroll, x, y, true);
                } else if !rail
                    && self.down.is_none()
                    && self.geo.source.contains(x, y)
                    && self.page != Page::Pairs
                {
                    if self.page == Page::Text {
                        SetFocus(w);
                    }
                    let v = &mut self.source_view;
                    v.src = Some((at, v.x, v.y));
                }
                SetCapture(w);
                InvalidateRect(w, null(), 0);
            }
            WM_LBUTTONUP => {
                self.end_edge(w);
                if self.thumb_grab.is_some() {
                    self.move_thumb(y);
                    self.thumb_grab = None;
                    InvalidateRect(w, null(), 0);
                }
                if self.pairs.dragging {
                    self.pairs.pointer(self.geo.frame, self.scroll, x, y, false);
                    self.pairs.dragging = false;
                    InvalidateRect(w, null(), 0);
                }
                if self.source_view.src.is_some() {
                    self.pan_image(at);
                    self.source_view.src = None;
                    InvalidateRect(w, null(), 0);
                }
                let down = self.down.take();
                ReleaseCapture();
                if let Some(k) = down.filter(|v| Some(*v) == self.hit(x, y)) {
                    self.execute(w, k);
                }
            }
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                self.end_edge(w);
                self.thumb_grab = None;
                self.pairs.dragging = false;
                self.source_view.src = None;
                self.down = None;
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let steps = (wp >> 16) as i16 as f32 / 120.;
                if steps == 0. || self.thumb_grab.is_some() || self.source_view.src.is_some() {
                    return Some(0);
                }
                let mut client = POINT { x: at.x, y: at.y };
                if ScreenToClient(w, &mut client) == 0 {
                    return Some(0);
                }
                let anchor = (client.x as f32 / self.scale, client.y as f32 / self.scale);
                let before = (
                    self.scroll,
                    self.source_view.x,
                    self.source_view.y,
                    self.source_view.zoom,
                );
                if self.page == Page::Pairs {
                    if msg == WM_MOUSEHWHEEL || !self.geo.frame.contains(anchor.0, anchor.1) {
                        return Some(0);
                    }
                    self.scroll = (self.scroll - steps * 68.).clamp(0., self.max_scroll);
                } else {
                    let frame = self.geo.source;
                    if !frame.contains(anchor.0, anchor.1) {
                        return Some(0);
                    }
                    if msg == WM_MOUSEHWHEEL || wp & 4 != 0 {
                        let bounds = self.image_bounds(self.source_view.zoom);
                        let shift = if msg == WM_MOUSEHWHEEL { steps } else { -steps };
                        self.source_view.x = (self.source_view.x + shift * 84.)
                            .clamp(0., (bounds.w - frame.w).max(0.));
                    } else if wp & 8 != 0
                        || self.page == Page::Text
                            && !self.tall_source()
                            && !self.over_rail(anchor.0, anchor.1)
                    {
                        self.zoom_steps(steps, anchor);
                    } else {
                        let bounds = self.image_bounds(self.source_view.zoom);
                        self.source_view.y = (self.source_view.y - steps * 84.)
                            .clamp(0., (bounds.h - frame.h).max(0.));
                    }
                }
                if before
                    != (
                        self.scroll,
                        self.source_view.x,
                        self.source_view.y,
                        self.source_view.zoom,
                    )
                {
                    InvalidateRect(w, null(), 0);
                }
            }
            WM_KEYDOWN => {
                match wp as u16 {
                    VK_A if self.page == Page::Pairs && GetKeyState(VK_CONTROL as i32) < 0 => {
                        self.pairs.all()
                    }
                    VK_C if self.page == Page::Pairs && GetKeyState(VK_CONTROL as i32) < 0 => {
                        dispatch(w, PART)
                    }
                    VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT if self.page == Page::Pairs => {
                        let step = if matches!(wp as u16, VK_PRIOR | VK_NEXT) {
                            (self.geo.frame.h - 40.).max(20.)
                        } else {
                            48.
                        };
                        let delta = if matches!(wp as u16, VK_UP | VK_PRIOR) {
                            -step
                        } else {
                            step
                        };
                        self.scroll = (self.scroll + delta).clamp(0., self.max_scroll);
                    }
                    VK_ESCAPE => dispatch(w, BACK),
                    VK_RETURN if GetKeyState(VK_CONTROL as i32) < 0 => dispatch(w, COPY),
                    VK_HOME if self.page == Page::Pairs => self.scroll = 0.,
                    VK_END if self.page == Page::Pairs => self.scroll = self.max_scroll,
                    _ if self.page == Page::Pairs => return None,
                    VK_ADD | VK_OEM_PLUS => self.zoom(1),
                    VK_SUBTRACT | VK_OEM_MINUS => self.zoom(-1),
                    VK_0 => self.zoom(0),
                    VK_HOME => self.source_view.y = 0.,
                    VK_END => self.source_view.y = self.scroll_range().1,
                    VK_PRIOR | VK_NEXT => {
                        let delta = (self.geo.source.h - 32.).max(18.);
                        let step = if wp as u16 == VK_PRIOR { -delta } else { delta };
                        self.source_view.y =
                            (self.source_view.y + step).clamp(0., self.scroll_range().1);
                    }
                    VK_UP => self.source_view.y -= 48.,
                    VK_DOWN => self.source_view.y += 48.,
                    VK_LEFT => self.source_view.x -= 48.,
                    VK_RIGHT => self.source_view.x += 48.,
                    _ => return None,
                }
                InvalidateRect(w, null(), 0);
            }
            _ => return None,
        }
        Some(0)
    }
}
#[test]
fn merging_recognized_text_keeps_paragraphs_and_hyphenated_words() {
    assert_eq!(
        merge("Please send the docu-\r\nment today.\r\n\r\n请在\r\n今天发送"),
        "Please send the document today.\r\n\r\n请在今天发送"
    );
}
