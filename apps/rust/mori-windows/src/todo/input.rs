//! System editing and IME composition stay inside a native text field.
//! Return submits on a committed WM_CHAR, after earlier queued characters.
use super::{
    model::{Act, Panel},
    protect,
    surface::{Host, COMPOSE, FOCUS, INPUT, TIMER_TIP},
    view::View,
};
use crate::{data::wide, graphics::Canvas};
use std::{
    cell::RefCell,
    collections::HashMap,
    ptr::{null, null_mut},
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::{
            EM_GETRECT, EM_GETSEL, EM_LIMITTEXT, EM_SCROLLCARET, EM_SETMARGINS, EM_SETREADONLY,
            EM_SETSEL, WM_MOUSELEAVE,
        },
        Input::{Ime::*, KeyboardAndMouse::*},
        Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};
const SUBCLASS: usize = 0x4d545601;
#[derive(Default, Clone, Copy)]
struct Overlay {
    dc: HDC,
    brush: HBRUSH,
    bg: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    placeholder: bool,
}
thread_local! {static LAYERS:RefCell<HashMap<usize,Overlay>>=RefCell::new(HashMap::new());}
fn layer(edit: HWND) -> Option<Overlay> {
    LAYERS.with(|layers| layers.try_borrow().ok()?.get(&(edit as usize)).copied())
}
fn bgr(c: u32) -> u32 {
    (c & 255) << 16 | (c & 0xff00) | (c >> 16 & 255)
}
pub fn edit_color(edit: HWND, dc: HDC) -> Option<isize> {
    let layer = layer(edit)?;
    if layer.brush.is_null() {
        return None;
    }
    unsafe {
        SetTextColor(dc, bgr(super::draw::INK));
        SetBkColor(dc, bgr(layer.bg));
    }
    Some(layer.brush as isize)
}
unsafe extern "system" fn edit_proc(
    edit: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    id: usize,
    _data: usize,
) -> isize {
    let intercepted: Option<isize> = protect(|| {
        let host = GetParent(edit);
        match msg {
            WM_NCDESTROY => {
                RemoveWindowSubclass(edit, Some(edit_proc), id);
            }
            WM_SETFOCUS | WM_KILLFOCUS => {
                PostMessageW(host, FOCUS, 0, 0);
            }
            WM_KEYDOWN if wp == VK_TAB as usize || wp == VK_ESCAPE as usize => {
                if SendMessageW(host, INPUT, wp, lp) != 0 {
                    return Some(0);
                }
            }
            WM_KEYDOWN if wp == VK_A as usize && GetKeyState(VK_CONTROL as i32) < 0 => {
                SendMessageW(edit, EM_SETSEL, 0, -1);
                return Some(0);
            }
            WM_IME_STARTCOMPOSITION => {
                // The edit can repaint synchronously before the panel's next frame.
                LAYERS.with(|layers| {
                    if let Some(layer) = layers.borrow_mut().get_mut(&(edit as usize)) {
                        layer.placeholder = false;
                    }
                });
                SendMessageW(host, COMPOSE, 1, 0);
            }
            WM_IME_ENDCOMPOSITION => {
                let result = DefSubclassProc(edit, msg, wp, lp);
                SendMessageW(host, COMPOSE, 0, 0);
                return Some(result);
            }
            WM_CHAR if matches!(wp, 9 | 13 | 27) => {
                if wp == 13
                    && lp & (1 << 30) == 0
                    && GetKeyState(VK_CONTROL as i32) >= 0
                    && GetKeyState(VK_MENU as i32) >= 0
                {
                    let context = ImmGetContext(edit);
                    let composing = !context.is_null()
                        && ImmGetCompositionStringW(context, GCS_COMPSTR, null_mut(), 0) > 0;
                    if !context.is_null() {
                        ImmReleaseContext(edit, context);
                    }
                    if !composing {
                        SendMessageW(host, INPUT, wp, lp);
                    }
                }
                return Some(0);
            }
            WM_MOUSEWHEEL => return Some(SendMessageW(host, msg, wp, lp)),
            WM_PAINT => {
                // Only the empty hint belongs to the panel. Let EDIT own all
                // glyphs, selection, IME underlines, scrolling and caret metrics.
                if let Some(layer) = layer(edit)
                    .filter(|s| s.placeholder && !s.dc.is_null() && GetWindowTextLengthW(edit) == 0)
                {
                    let mut ps = std::mem::zeroed();
                    let dc = BeginPaint(edit, &mut ps);
                    if !dc.is_null() {
                        BitBlt(
                            dc, 0, 0, layer.w, layer.h, layer.dc, layer.x, layer.y, SRCCOPY,
                        );
                    }
                    EndPaint(edit, &ps);
                    return Some(0);
                }
            }
            _ => {}
        }
        None
    });
    intercepted.unwrap_or_else(|| DefSubclassProc(edit, msg, wp, lp))
}

#[derive(Default)]
pub struct Editor {
    hwnd: HWND,
    brush: HBRUSH,
    bg: u32,
    font: HFONT,
    size: i32,
    readonly: bool,
}
impl Editor {
    fn ensure(&mut self, window: HWND) -> bool {
        unsafe {
            if !self.hwnd.is_null() {
                return true;
            }
            let edit = CreateWindowExW(
                0,
                wide("EDIT").as_ptr(),
                null(),
                WS_CHILD | WS_TABSTOP | ES_AUTOHSCROLL as u32,
                0,
                0,
                10,
                10,
                window,
                1usize as HMENU,
                GetModuleHandleW(null()),
                null(),
            );
            if edit.is_null() {
                return false;
            }
            if SetWindowSubclass(edit, Some(edit_proc), SUBCLASS, 0) == 0 {
                DestroyWindow(edit);
                return false;
            }
            SendMessageW(edit, EM_SETMARGINS, 3, 0);
            SendMessageW(edit, EM_LIMITTEXT, 32767, 0);
            self.hwnd = edit;
            true
        }
    }
    fn hide(&mut self) {
        self.clear_overlay();
        if !self.hwnd.is_null() {
            unsafe {
                ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }
    pub fn destroy(&mut self) {
        unsafe {
            self.clear_overlay();
            if !self.hwnd.is_null() && IsWindow(self.hwnd) != 0 {
                RemoveWindowSubclass(self.hwnd, Some(edit_proc), SUBCLASS);
                DestroyWindow(self.hwnd);
            }
            if !self.font.is_null() {
                DeleteObject(self.font);
            }
            if !self.brush.is_null() {
                DeleteObject(self.brush);
            }
            *self = Self::default();
        }
    }
    pub fn clear_overlay(&mut self) {
        LAYERS.with(|q| q.borrow_mut().remove(&(self.hwnd as usize)));
    }
    pub(super) fn selection(&self) -> (u32, u32) {
        if self.hwnd.is_null() {
            return (0, 0);
        }
        let (mut start, mut end) = (0u32, 0u32);
        unsafe {
            SendMessageW(
                self.hwnd,
                EM_GETSEL,
                (&mut start as *mut u32) as usize,
                (&mut end as *mut u32) as isize,
            );
        }
        (start, end)
    }
    pub(super) fn restore(&mut self, owner: HWND, text: &str, selection: (u32, u32)) -> bool {
        if !self.ensure(owner) {
            return false;
        }
        let value = zeroize::Zeroizing::new(wide(text));
        unsafe {
            if SetWindowTextW(self.hwnd, value.as_ptr()) == 0 {
                return false;
            }
            SendMessageW(
                self.hwnd,
                EM_SETSEL,
                selection.0 as usize,
                selection.1 as isize,
            );
            SendMessageW(
                self.hwnd,
                windows_sys::Win32::UI::Controls::EM_EMPTYUNDOBUFFER,
                0,
                0,
            );
        }
        true
    }
    fn set_readonly(&mut self, readonly: bool) {
        if self.readonly != readonly {
            unsafe { SendMessageW(self.hwnd, EM_SETREADONLY, readonly as usize, 0) };
            self.readonly = readonly;
        }
    }
    fn clear(&mut self) {
        if !self.hwnd.is_null() {
            // A successful save arrives while EDIT is still read-only.
            // Unlock before clearing so the next entry starts at the left edge.
            self.set_readonly(false);
            unsafe {
                if SetWindowTextW(self.hwnd, wide("").as_ptr()) == 0 {
                    return;
                }
                SendMessageW(self.hwnd, EM_SETSEL, 0, 0);
                SendMessageW(self.hwnd, EM_SCROLLCARET, 0, 0);
                if GetFocus() == self.hwnd {
                    let mut rect: RECT = std::mem::zeroed();
                    SendMessageW(self.hwnd, EM_GETRECT, 0, (&mut rect as *mut RECT) as isize);
                    SetCaretPos(rect.left, rect.top);
                }
                SendMessageW(
                    self.hwnd,
                    windows_sys::Win32::UI::Controls::EM_EMPTYUNDOBUFFER,
                    0,
                    0,
                );
            }
        }
    }
    fn text(&self) -> String {
        unsafe {
            let size = GetWindowTextLengthW(self.hwnd).clamp(0, 32767);
            let mut value = vec![0u16; size as usize + 1];
            let count = GetWindowTextW(self.hwnd, value.as_mut_ptr(), size + 1);
            String::from_utf16_lossy(&value[..count.max(0) as usize])
        }
    }
    pub fn sync(&mut self, w: HWND, p: &Panel, view: &View, c: &Canvas, scale: f32, zoom: f32) {
        unsafe {
            let pos = view.input;
            if pos.w <= 0. || pos.h <= 0. || !p.card.editor() || p.viewer.is_some() {
                self.hide();
                return;
            }
            if !self.ensure(w) {
                return;
            }
            self.set_readonly(p.creating);
            let size = (13.5 * zoom * scale).round() as i32;
            if size != self.size {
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
                    CLEARTYPE_QUALITY as u32,
                    0,
                    wide("Microsoft YaHei UI").as_ptr(),
                );
                if !font.is_null() {
                    SendMessageW(self.hwnd, WM_SETFONT, font as usize, 0);
                    SendMessageW(self.hwnd, EM_SETMARGINS, 3, 0);
                    if !self.font.is_null() {
                        DeleteObject(self.font);
                    }
                    self.font = font;
                    self.size = size;
                }
            }
            let color = view.input_bg;
            if color != self.bg || self.brush.is_null() {
                let brush = CreateSolidBrush(bgr(color));
                if !self.brush.is_null() {
                    DeleteObject(self.brush);
                }
                self.brush = brush;
                self.bg = color;
            }
            let px = |v: f32| (v * scale).round() as i32;
            let h = (size as f32 * 1.37).ceil() as i32;
            let overlay = Overlay {
                dc: c.dc(),
                brush: self.brush,
                bg: color,
                x: px(pos.x),
                y: px(pos.y + pos.h / 2.) - h / 2,
                w: px(pos.w),
                h,
                placeholder: !p.composing && p.text.is_empty(),
            };
            let old = LAYERS.with(|q| q.borrow_mut().insert(self.hwnd as usize, overlay));
            if old.is_none_or(|v| (v.x, v.y, v.w, v.h) != (overlay.x, overlay.y, overlay.w, h))
                || GetWindowLongW(self.hwnd, GWL_STYLE) as u32 & WS_VISIBLE == 0
            {
                SetWindowPos(
                    self.hwnd,
                    HWND_TOP,
                    overlay.x,
                    overlay.y,
                    overlay.w,
                    overlay.h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
        }
    }
    // The island animates a snapshot of the parent, without its child HWNDs.
    // Include the native line with its actual horizontal scroll position.
    pub fn print_line(&self, dc: HDC) {
        let Some(bounds) = layer(self.hwnd).filter(|v| !v.placeholder) else {
            return;
        };
        unsafe {
            let saved = SaveDC(dc);
            if saved == 0 {
                return;
            }
            OffsetViewportOrgEx(dc, bounds.x, bounds.y, null_mut());
            IntersectClipRect(dc, 0, 0, bounds.w, bounds.h);
            SendMessageW(self.hwnd, WM_PRINTCLIENT, dc as usize, PRF_CLIENT as isize);
            RestoreDC(dc, saved);
        }
    }
    pub fn refresh(&self) {
        if !self.hwnd.is_null() && unsafe { IsWindowVisible(self.hwnd) } != 0 {
            unsafe {
                InvalidateRect(self.hwnd, null(), 0);
                UpdateWindow(self.hwnd);
            }
        }
    }
}

#[derive(Clone, Copy)]
pub struct Press {
    target: Act,
    x: f32,
    y: f32,
    dragging: bool,
    revision: i64,
    thumb_grip: f32,
    pan_x: f32,
    pan_y: f32,
}
impl Press {
    /// The pointer-up handler still checks the rendered target. A refresh
    /// may change unrelated rows, but not the identity under a held press.
    pub(super) fn rebase(&mut self, panel: &Panel, next: &super::model::Card) -> bool {
        let old = &panel.card;
        if self.revision != old.revision
            || !old.island
            || !next.island
            || !old.editor()
            || !next.editor()
            || next.context != old.context
            || next.day != old.day
        {
            return false;
        }
        let stable = match self.target {
            Act::Open(i) | Act::Toggle(i) | Act::Photo(i, _) => {
                let Some(row) = old.rows.get(i) else {
                    return false;
                };
                let Some(j) = next.rows.iter().position(|v| v == row) else {
                    return false;
                };
                self.target = match self.target {
                    Act::Open(_) => Act::Open(j),
                    Act::Photo(_, photo) => Act::Photo(j, photo),
                    _ => Act::Toggle(j),
                };
                true
            }
            Act::Close
            | Act::OpenAll
            | Act::All
            | Act::Back
            | Act::Input
            | Act::Dismiss
            | Act::Submit => true,
            Act::Scroll if panel.viewer.is_none() => old.rows == next.rows && old.more == next.more,
            Act::Scroll | Act::Picture | Act::Next | Act::Previous | Act::RetryPicture => {
                panel.viewer.as_ref().is_some_and(|v| {
                    let Some((old_i, _)) = old.find_picture(&v.image) else {
                        return false;
                    };
                    let Some((next_i, _)) = next.find_picture(&v.image) else {
                        return false;
                    };
                    !matches!(self.target, Act::Next | Act::Previous)
                        || old.rows[old_i].pictures == next.rows[next_i].pictures
                })
            }
            _ => false,
        };
        if stable {
            self.revision = next.revision;
        }
        stable
    }
}
#[test]
fn concurrent_refresh_preserves_a_press_only_on_the_original_task() {
    use super::model::Card;
    use serde_json::json;
    let card = |rev: u32, id: &str, version: &str| {
        Card::read(json!({
        "visible":true,"island":true,"revision":rev,"context":{"deviceId":"one","generation":9},
        "data":{"day":"2026-12-22","entries":[{"id":id,"key":id,"canToggle":true,"scheduleKey":version,"text":"买茶"},{"id":"other","text":format!("变化 {rev}")}]}
    })).unwrap()
    };
    let mut p = Panel::default();
    p.accept(card(1, "a", "v1"));
    let down = Press {
        target: Act::Toggle(0),
        x: 24.,
        y: 40.,
        revision: 1,
        dragging: false,
        thumb_grip: 0.,
        pan_x: 0.,
        pan_y: 0.,
    };
    assert!(down.clone().rebase(&p, &card(2, "a", "v1")));
    let mut shifted = card(2, "a", "v1");
    shifted.rows.swap(0, 1);
    let mut press = down.clone();
    assert!(press.rebase(&p, &shifted));
    assert_eq!(press.target, Act::Toggle(1));
    assert!(!down.clone().rebase(&p, &card(2, "b", "v1")));
    assert!(!down.clone().rebase(&p, &card(2, "a", "v2")));
}
fn point(lp: isize, scale: f32) -> (f32, f32) {
    (lp as i16 as f32 / scale, (lp >> 16) as i16 as f32 / scale)
}

impl Host {
    pub fn clear_text(&mut self) {
        self.editor.clear();
        self.panel.update_text(String::new());
    }
    pub fn clear_input(&mut self) {
        self.editor.clear();
        self.editor.hide();
    }
    pub fn try_focus(&mut self) {
        unsafe {
            if !self.want_focus || !self.panel.card.editor() || self.panel.viewer.is_some() {
                return;
            }
            let edit = self.editor.hwnd;
            if !edit.is_null()
                && IsWindowVisible(edit) != 0
                && (GetForegroundWindow() == self.parent || GetActiveWindow() == self.parent)
            {
                SetFocus(edit);
                self.focus_changed();
                if self.panel.focus {
                    self.want_focus = false;
                }
            }
        }
    }
    pub fn focus_view(&mut self) {
        self.want_focus = false;
        unsafe {
            SetFocus(self.window);
        }
        self.focus_changed();
    }
    fn focus_changed(&mut self) {
        let focused = !self.editor.hwnd.is_null() && unsafe { GetFocus() } == self.editor.hwnd;
        if self.panel.focus != focused {
            self.panel.focus = focused;
            if focused {
                self.panel.key = Act::Input;
            } else if self.panel.key == Act::Input {
                self.panel.key = Act::None;
            }
            self.invalidate();
        }
    }
    fn step(&mut self, backward: bool) {
        let actions: Vec<Act> = self
            .panel
            .hits
            .iter()
            .map(|z| z.action)
            .filter(|a| a.focusable())
            .collect();
        if actions.is_empty() {
            return;
        }
        let index = actions.iter().position(|a| *a == self.panel.key);
        let n = actions.len();
        let i = if backward {
            (index.unwrap_or(0) + n - 1) % n
        } else {
            index.map_or(0, |v| (v + 1) % n)
        };
        self.panel.key = actions[i];
        if self.panel.key == Act::Input {
            self.want_focus = true;
            self.try_focus()
        } else {
            self.focus_view();
        }
        self.invalidate();
    }
    fn read_editor(&mut self) {
        if self.panel.composing || !self.panel.card.editor() {
            return;
        }
        let text = self.editor.text();
        if self.panel.text != text {
            self.panel.update_text(text);
            if self.panel.failed {
                self.panel.failed = false;
            }
            self.invalidate();
        }
    }
    fn key(&mut self, key: u16, from_edit: bool, repeat: bool) -> bool {
        if self.panel.composing {
            return false;
        }
        let shift = unsafe { GetKeyState(VK_SHIFT as i32) } < 0;
        match key {
            VK_TAB => self.step(shift),
            VK_ESCAPE if self.panel.card.island => {
                if self.panel.viewer.is_some() {
                    self.execute(Act::Back)
                } else {
                    self.execute(Act::Close)
                }
            }
            VK_RETURN if from_edit => {
                if !repeat
                    && self
                        .ime_end
                        .is_none_or(|end| end.elapsed().as_millis() >= 48)
                {
                    self.read_editor();
                    self.execute(Act::Submit)
                }
            }
            VK_SPACE | VK_RETURN if !from_edit => {
                if !repeat && self.panel.key.focusable() {
                    self.execute(self.panel.key)
                }
            }
            VK_LEFT | VK_RIGHT if !from_edit && self.panel.viewer.is_some() => {
                if let Some(v) = self.panel.viewer.as_mut().filter(|v| v.can_pan_x()) {
                    v.x += if key == VK_LEFT { 48. } else { -48. };
                    v.constrain();
                    self.invalidate();
                } else if !repeat {
                    self.execute(if key == VK_LEFT {
                        Act::Previous
                    } else {
                        Act::Next
                    });
                }
            }
            VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT | VK_HOME | VK_END if !from_edit => {
                if let Some(v) = self.panel.viewer.as_mut() {
                    let page = (v.bounds.h - 32.).max(32.);
                    v.y = match key {
                        VK_HOME => v.image_height * v.zoom,
                        VK_END => -v.image_height * v.zoom,
                        VK_UP => v.y + 46.,
                        VK_DOWN => v.y - 46.,
                        VK_PRIOR => v.y + page,
                        _ => v.y - page,
                    };
                    v.constrain();
                    self.invalidate();
                    return true;
                }
                let y = self.panel.y;
                let length = self.panel.list.h;
                self.panel.y = match key {
                    VK_HOME => 0.,
                    VK_END => self.panel.max_y,
                    VK_UP => y - 46.,
                    VK_DOWN => y + 46.,
                    VK_PRIOR => y - length,
                    _ => y + length,
                }
                .clamp(0., self.panel.max_y);
                self.reveal_thumb();
                self.invalidate()
            }
            _ => return false,
        }
        true
    }
    pub fn cancel_press(&mut self) {
        self.pressed = None;
        unsafe {
            if GetCapture() == self.window {
                ReleaseCapture();
            }
        }
    }
    pub(super) fn hover(&mut self, x: f32, y: f32) {
        let action = self.panel.hit(x, y);
        if self.panel.hot != action {
            self.panel.hot = action;
            self.panel.hint = None;
            unsafe {
                KillTimer(self.window, TIMER_TIP);
            }
            if !action.tip(self.panel.card.island).is_empty() {
                unsafe {
                    SetTimer(self.window, TIMER_TIP, 570, None);
                }
            }
            self.invalidate();
        }
        self.last_mouse = Some((x, y));
    }
    fn moved(&mut self, x: f32, y: f32) {
        if self.last_mouse.is_none() {
            let mut m = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.window,
                dwHoverTime: 0,
            };
            unsafe {
                TrackMouseEvent(&mut m);
            }
        }
        if let Some(press) = self.pressed.filter(|p| p.target == Act::Scroll) {
            self.last_mouse = Some((x, y));
            self.panel.hot = Act::Scroll;
            self.move_rail(y, press.thumb_grip);
            return;
        }
        self.hover(x, y);
        let Some(mut press) = self.pressed else {
            return;
        };
        let (dx, dy) = (x - press.x, y - press.y);
        if !press.dragging && dx * dx + dy * dy > 16. {
            press.dragging = true;
            self.pressed = Some(press);
        }
        if !press.dragging {
            return;
        }
        match press.target {
            Act::Move => {
                self.cancel_press();
                self.execute(Act::Move);
            }
            Act::Picture => {
                if let Some(v) = &mut self.panel.viewer {
                    v.x = press.pan_x + dx;
                    v.y = press.pan_y + dy;
                    v.constrain();
                    self.invalidate()
                }
            }
            _ => {}
        }
    }
    fn move_rail(&mut self, y: f32, grip: f32) {
        if self.panel.scroll_to(y, grip) {
            if self.panel.viewer.is_none() {
                self.reveal_thumb()
            }
            self.invalidate();
        }
    }
    fn down(&mut self, x: f32, y: f32) {
        if self.panel.hits.is_empty() {
            self.repaint();
        }
        self.hover(x, y);
        let (pan_x, pan_y) = self.panel.viewer.as_ref().map_or((0., 0.), |v| (v.x, v.y));
        self.panel.key = Act::None;
        self.panel.hint = None;
        let thumb_grip = if self.panel.hot == Act::Scroll {
            let fraction = self.panel.rail_grip(y);
            self.move_rail(y, fraction);
            fraction
        } else {
            0.
        };
        self.pressed = Some(Press {
            target: self.panel.hot,
            x,
            y,
            dragging: false,
            revision: self.panel.card.revision,
            thumb_grip,
            pan_x,
            pan_y,
        });
        unsafe {
            KillTimer(self.window, TIMER_TIP);
            SetCapture(self.window);
        }
        self.invalidate()
    }
    fn up(&mut self, x: f32, y: f32) {
        let press = self.pressed.take();
        unsafe {
            if GetCapture() == self.window {
                ReleaseCapture();
            }
        }
        if let Some(down) = press {
            if down.target == Act::Scroll {
                self.move_rail(y, down.thumb_grip);
                self.panel.hot = Act::None;
                self.invalidate();
                return;
            }
            let hit = self.panel.hit(x, y);
            if !down.dragging
                && down.revision == self.panel.card.revision
                && down.target == hit
                && !matches!(
                    hit,
                    Act::None | Act::Move | Act::Scroll | Act::Picture | Act::Summary
                )
            {
                self.execute(hit);
                return;
            }
        }
        self.invalidate()
    }
    fn wheel(&mut self, wp: usize, lp: isize, horizontal: bool) {
        let mut point = POINT {
            x: lp as i16 as i32,
            y: (lp >> 16) as i16 as i32,
        };
        unsafe {
            ScreenToClient(self.window, &mut point);
        }
        let (x, y) = (point.x as f32 / self.scale, point.y as f32 / self.scale);
        let steps = -((wp >> 16) as i16 as f32) / 120.;
        if steps == 0. || self.pressed.is_some() {
            return;
        }
        let on_rail = self.panel.hit(x, y) == Act::Scroll;
        if let Some(v) = &mut self.panel.viewer {
            if !v.bounds.contains(x, y) && !on_rail {
                return;
            }
            if on_rail && horizontal {
                return;
            }
            if horizontal && !v.can_pan_x() {
                if let Some(direction) = self
                    .panel
                    .album_step((wp >> 16) as i16 as i32, Instant::now())
                {
                    self.execute(direction);
                }
                return;
            }
            let prior = (v.zoom, v.x, v.y);
            if on_rail {
                v.y -= steps * 76.;
                v.constrain()
            } else if horizontal {
                v.x += steps * 64.;
                v.constrain();
            } else {
                v.wheel(x, y, steps, wp & 8 != 0);
            }
            if prior == (v.zoom, v.x, v.y) {
                return;
            }
        } else if self.panel.card.island && self.panel.max_summary_x > 0. && (horizontal || y < 46.)
        {
            let delta = if horizontal { -steps } else { steps };
            let offset = (self.panel.summary_x + delta * 42.).clamp(0., self.panel.max_summary_x);
            if offset == self.panel.summary_x {
                return;
            }
            self.panel.summary_x = offset;
        } else {
            if horizontal {
                return;
            }
            let next = (self.panel.y + crate::window::list_wheel(steps, 62., self.panel.list.h))
                .clamp(0., self.panel.max_y);
            if next == self.panel.y {
                return;
            }
            self.panel.y = next;
            self.panel.hits.clear();
            self.rehover = true;
            if self.last_mouse.is_some() {
                self.last_mouse = Some((x, y));
            }
            self.reveal_thumb();
        }
        self.panel.hint = None;
        self.panel.hot = Act::None;
        unsafe {
            KillTimer(self.window, TIMER_TIP);
        }
        self.invalidate();
    }
    pub fn interact(&mut self, msg: u32, wp: usize, lp: isize) -> Option<isize> {
        unsafe {
            match msg {
                WM_SETFOCUS => self.try_focus(),
                WM_COMMAND if lp == self.editor.hwnd as isize && wp >> 16 == EN_CHANGE as usize => {
                    self.read_editor()
                }
                FOCUS => self.focus_changed(),
                COMPOSE => {
                    self.panel.composing = wp == 1;
                    if !self.panel.composing {
                        self.ime_end = Some(Instant::now());
                        self.read_editor();
                    }
                    self.invalidate();
                }
                INPUT => return Some(self.key(wp as u16, true, lp & (1 << 30) != 0) as isize),
                WM_KEYDOWN => {
                    if !self.key(wp as u16, false, lp & (1 << 30) != 0) {
                        return None;
                    }
                }
                WM_MOUSEMOVE => {
                    let (x, y) = point(lp, self.scale);
                    self.moved(x, y);
                }
                WM_MOUSELEAVE => {
                    self.rehover = false;
                    self.panel.hot = Act::None;
                    self.panel.hint = None;
                    self.last_mouse = None;
                    KillTimer(self.window, TIMER_TIP);
                    self.invalidate();
                }
                WM_LBUTTONDOWN => {
                    let (x, y) = point(lp, self.scale);
                    self.down(x, y);
                }
                WM_LBUTTONUP => {
                    let (x, y) = point(lp, self.scale);
                    self.up(x, y);
                }
                WM_CAPTURECHANGED | WM_CANCELMODE => {
                    self.pressed = None;
                    self.invalidate();
                    if msg == WM_CANCELMODE {
                        return None;
                    }
                }
                WM_MOUSEWHEEL | WM_MOUSEHWHEEL => self.wheel(wp, lp, msg == WM_MOUSEHWHEEL),
                WM_TIMER if wp == TIMER_TIP => {
                    KillTimer(self.window, TIMER_TIP);
                    if let Some((x, y)) = self.last_mouse {
                        if self.rehover
                            || self.pressed.is_some()
                            || self.panel.hot != self.panel.hit(x, y)
                            || self.panel.hot.tip(self.panel.card.island).is_empty()
                        {
                            return Some(0);
                        }
                        self.panel.hint = Some((self.panel.hot, x, y));
                        self.invalidate()
                    }
                }
                WM_SETCURSOR if lp as u16 == HTCLIENT as u16 => {
                    let cursor = match self.panel.hot {
                        Act::Move => IDC_SIZEALL,
                        Act::Picture => match self
                            .panel
                            .viewer
                            .as_ref()
                            .map(|v| (v.can_pan_x(), v.can_pan_y()))
                        {
                            Some((true, true)) => IDC_SIZEALL,
                            Some((true, false)) => IDC_SIZEWE,
                            Some((false, true)) => IDC_SIZENS,
                            _ => IDC_ARROW,
                        },
                        Act::Input => IDC_IBEAM,
                        Act::None | Act::Scroll | Act::Summary => IDC_ARROW,
                        _ => IDC_HAND,
                    };
                    SetCursor(LoadCursorW(null_mut(), cursor));
                    return Some(1);
                }
                _ => return None,
            }
            Some(0)
        }
    }
}
