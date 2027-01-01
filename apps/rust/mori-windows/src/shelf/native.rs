//! In-process, non-activating Win32 shelf surface. No global hooks, disk
//! operations, clipboard reads, pairing data, or separate rendering engine.
use super::*;
use crate::data::wide;
use crate::window::{FrameClock, FRAME, TIMER_FRAME};
use std::{
    cell::RefCell,
    ffi::CStr,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::{
            EM_LIMITTEXT, EM_SETCUEBANNER, EM_SETMARGINS, EM_SETREADONLY, EM_SETSEL, WM_MOUSELEAVE,
        },
        HiDpi::GetDpiForWindow,
        Input::KeyboardAndMouse::*,
        Shell::{DefSubclassProc, SetWindowSubclass},
        WindowsAndMessaging::*,
    },
};
const TIMER: usize = 0x4d5303;
const CTRL: u32 = WM_APP + 0x54a;
const DRAIN: u32 = WM_APP + 0x54b;
const REPAINT: u32 = WM_APP + 0x54c;
fn protect<T: Default>(call: impl FnOnce() -> T) -> T {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(call)).unwrap_or_default()
}
fn bgr(c: u32) -> u32 {
    (c & 255) << 16 | (c & 0xff00) | (c >> 16 & 255)
}
struct Window {
    shelf: Shelf,
    gfx: Canvas,
    edits: [HWND; 2],
    fields: [Option<Field>; 2],
    captions: [String; 2],
    positions: [Option<[i32; 4]>; 2],
    font: HFONT,
    brush: HBRUSH,
    armed: bool,
    clock: FrameClock,
}
thread_local! {
 static WINDOWS:RefCell<HashMap<HWND,Window>>=RefCell::new(HashMap::new());
 static LAST:RefCell<Option<Send>>=const{RefCell::new(None)};
 static DEFERRED:RefCell<VecDeque<(HWND,String,Value)>>=const{RefCell::new(VecDeque::new())};
}
/// The host and the shelf are on the same UI thread. After accepting
/// a snapshot, use the measured extent for the very first composited
/// frame. A reentrant/deferred update still uses preferredSize later.
pub(crate) fn preferred_size(child: HWND, revision: i64) -> Option<(i32, i32)> {
    with(child, |window| {
        let s = &window.shelf;
        (s.state.visible && s.state.revision == revision && s.preferred.0 > 0 && s.preferred.1 > 0)
            .then_some(s.preferred)
    })
    .flatten()
}
pub(crate) fn visible_height(child: HWND, revision: i64, now: Instant) -> Option<f32> {
    with(child, |window| {
        let s = &mut window.shelf;
        let (at, from) = s.height_change?;
        let t = now.saturating_duration_since(at).as_secs_f32() / 0.18;
        if s.reduce || s.drop.active || s.state.dialog() || s.state.revision != revision || t >= 1.
        {
            s.height_change = None;
            return None;
        }
        let target = s.preferred.1 as f32;
        Some(from + (target - from) * crate::ui::bezier(t, false))
    })
    .flatten()
}
pub(crate) fn folder_positions(child: HWND) -> Vec<f32> {
    with(child, |w| {
        let s = &w.shelf;
        if !s.state.dialog() || s.places.busy {
            return Vec::new();
        }
        let mut pos = Vec::new();
        for (key, offset) in &s.scroll.y {
            if *offset <= 0. {
                continue;
            }
            let Some(depth) = key
                .strip_prefix("$places:")
                .and_then(|s| s.parse::<usize>().ok())
                .filter(|&v| v <= 80)
            else {
                continue;
            };
            if pos.len() <= depth {
                pos.resize(depth + 1, 0.)
            }
            pos[depth] = *offset / s.scroll.picker_lines[0].max(1.);
        }
        pos
    })
    .unwrap_or_default()
}
#[cfg(test)]
pub(crate) fn picker_directory(child: HWND, name: &str) -> Option<(i32, i32)> {
    with(child, |w| {
        let s = &w.shelf;
        if s.places.busy || s.places.depth > 0 {
            return None;
        }
        let entry = s.places.rows.iter().find(|v| v.name == name)?;
        let h = s
            .hits
            .iter()
            .find(|h| matches!(&h.action,Action::Place("enter",key) if *key==entry.id))?;
        let (x, y) = h.rect.mid();
        Some(((x * s.scale).round() as i32, (y * s.scale).round() as i32))
    })
    .flatten()
}
#[cfg(test)]
pub(crate) fn recent_point(child: HWND, id: &str) -> Option<(i32, i32)> {
    with(child, |w| {
        let s = &w.shelf;
        let row = s
            .hits
            .iter()
            .find(|hit| matches!(&hit.action, Action::RecentItem(None, key) if key == id))?;
        let (x, y) = row.rect.mid();
        Some(((x * s.scale).round() as i32, (y * s.scale).round() as i32))
    })
    .flatten()
}
#[cfg(test)]
pub(crate) fn picker_point(child: HWND, name: &str, pins: usize) -> Option<(i32, i32)> {
    with(child, |w| {
        let s = &w.shelf;
        if !s.state.dialog() || s.places.rows.len() != pins || s.places.busy || s.reading {
            return None;
        }
        if s.recents.files.len() < 2 || !s.recents.preferred.iter().any(|s| s == "txt") {
            return None;
        }
        let row =
            s.recents.files.first().filter(|v| {
                v.name == name && v.group.is_some_and(|g| s.places.roots.contains(&g))
            })?;
        let h = s
            .hits
            .iter()
            .find(|h| matches!(&h.action,Action::RecentItem(None,key) if *key==row.id))?;
        let (x, y) = h.rect.mid();
        Some(((x * s.scale).round() as i32, (y * s.scale).round() as i32))
    })
    .flatten()
}
#[cfg(test)]
pub(crate) fn undo_point(child: HWND) -> Option<(i32, i32)> {
    with(child, |w| {
        let s = &w.shelf;
        let (x, y) = s
            .hits
            .iter()
            .find(|h| matches!(h.action, Action::Undo(_)))?
            .rect
            .mid();
        Some(((x * s.scale).round() as i32, (y * s.scale).round() as i32))
    })
    .flatten()
}
pub(crate) fn navigating(child: HWND) -> bool {
    with(child, |window| window.shelf.focus.is_some()).unwrap_or(false)
}
pub(crate) fn close_passive_menu(child: HWND) -> bool {
    with(child, |window| {
        let s = &mut window.shelf;
        if s.menu.as_ref().is_some_and(|m| !m.confirm)
            && s.editor.is_none()
            && s.tools.is_none()
            && s.press.is_none()
        {
            s.act(Action::Dismiss);
            window.invalidate();
            true
        } else {
            false
        }
    })
    .unwrap_or(false)
}
pub(crate) fn dismiss_menu(child: HWND) {
    with(child, |window| {
        if window.shelf.menu.is_some() {
            window.shelf.act(Action::Dismiss);
            window.invalidate();
        } else if window.shelf.unchanged_editor() {
            window.shelf.act(Action::CancelEdit);
            window.invalidate();
        }
    });
}
fn with<T>(child: HWND, f: impl FnOnce(&mut Window) -> T) -> Option<T> {
    WINDOWS.with(|storage| {
        let mut windows = storage.try_borrow_mut().ok()?;
        Some(f(windows.get_mut(&child)?))
    })
}
unsafe extern "system" fn edit_proc(
    w: HWND,
    msg: u32,
    k: WPARAM,
    p: LPARAM,
    _id: usize,
    _ref: usize,
) -> LRESULT {
    if msg == WM_KEYDOWN && matches!(k as u16, VK_ESCAPE | VK_RETURN | VK_TAB) {
        let input = windows_sys::Win32::UI::Input::Ime::ImmGetContext(w);
        if !input.is_null() {
            use windows_sys::Win32::UI::Input::Ime::*;
            let composing = ImmGetCompositionStringW(input, GCS_COMPSTR, null_mut(), 0) > 0;
            ImmReleaseContext(w, input);
            if composing {
                return DefSubclassProc(w, msg, k, p);
            }
        }
        SendMessageW(GetParent(w), CTRL, k, p);
        return 0;
    }
    if msg == WM_CHAR && matches!(k, 9 | 13 | 27) {
        return 0;
    }
    if matches!(msg, WM_SETFOCUS | WM_KILLFOCUS) {
        PostMessageW(GetParent(w), REPAINT, 0, 0);
    }
    DefSubclassProc(w, msg, k, p)
}
unsafe extern "system" fn proc(w: HWND, msg: u32, k: WPARAM, p: LPARAM) -> LRESULT {
    protect(|| {
        if msg == WM_NCDESTROY {
            WINDOWS.with(|all| {
                if let Ok(mut map) = all.try_borrow_mut() {
                    map.remove(&w);
                }
            });
            return DefWindowProcW(w, msg, k, p);
        }
        if msg == WM_ERASEBKGND {
            return 1;
        }
        if let Some(Some(answer)) = with(w, |panel| panel.message(msg, k, p)) {
            return answer;
        }
        DefWindowProcW(w, msg, k, p)
    })
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            if !self.font.is_null() {
                DeleteObject(self.font);
            }
            if !self.brush.is_null() {
                DeleteObject(self.brush);
            }
        }
    }
}
impl Window {
    unsafe fn create(parent: HWND) -> Option<HWND> {
        let instance = GetModuleHandleW(null());
        let name = wide("Mori.Rust.Shelf");
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(proc),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            lpszClassName: name.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let mut area: RECT = std::mem::zeroed();
        GetClientRect(parent, &mut area);
        let (width, height) = (area.right.max(1), area.bottom.max(1));
        let scale = GetDpiForWindow(parent).max(96) as f32 / 96.;
        let gfx = Canvas::panel(width, height, scale, &data_fonts()).ok()?;
        let child = CreateWindowExW(
            0,
            name.as_ptr(),
            wide("收纳盒").as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN,
            0,
            0,
            width,
            height,
            parent,
            null_mut(),
            instance,
            null(),
        );
        if child.is_null() {
            return None;
        }
        let mut shelf = Shelf::new(parent, child, scale);
        shelf.width = width as f32 / scale;
        shelf.height = height as f32 / scale;
        let panel = Self {
            shelf,
            gfx,
            edits: [null_mut(); 2],
            fields: [None; 2],
            captions: Default::default(),
            positions: [None; 2],
            font: null_mut(),
            brush: null_mut(),
            armed: false,
            clock: FrameClock::new(child),
        };
        WINDOWS.with(|all| {
            all.borrow_mut().insert(child, panel);
        });
        Some(child)
    }
    fn wake(&mut self) {
        self.armed = false;
        let s = &mut self.shelf;
        let now = Instant::now();
        if !s.state.visible {
            return;
        }
        let mut dirty = false;
        if s.tip_due.is_some_and(|t| t <= now) {
            s.tip_due = None;
            if let Some((x, y)) = s.xy {
                let next = s.dwell_tip(x, y);
                dirty |= next != s.tip;
                s.tip = next;
            }
        }
        if s.highlight.as_ref().is_some_and(|f| f.1 <= now) {
            s.highlight = None;
            s.reveal_arrival = None;
            dirty = true;
        }
        if s.places.undo_until.is_some_and(|t| t <= now) {
            s.places.undo_until = None;
            s.places.undo.clear();
            dirty = true;
        }
        if s.feedback.as_ref().is_some_and(|f| f.until <= now) {
            s.feedback = None;
            s.copied = None;
            dirty = true;
        }
        dirty |= s.scroll.tick(now, s.drop.edge);
        if s.scroll.order_due.is_some_and(|v| now >= v.1) {
            dirty |= s.move_order(now);
        }
        if s.reduce {
            if let Some((_, _, end)) = s.scroll.glide.take() {
                s.scroll.x = end;
            }
        }
        if !s.reduce && s.menu.is_some() {
            dirty = true
        }
        if dirty {
            self.invalidate()
        } else {
            self.schedule()
        }
    }
    fn schedule(&mut self) {
        let s = &self.shelf;
        unsafe {
            if self.armed {
                KillTimer(s.child, TIMER);
                self.armed = false;
            }
            if !s.state.visible {
                return;
            }
            let now = Instant::now();
            let animated = !s.reduce
                && (s.placements.moving()
                    || s.scroll.glide.is_some()
                    || s.transition
                        .is_some_and(|v| now.saturating_duration_since(v).as_millis() < 130)
                    || s.menu.as_ref().is_some_and(|m| {
                        now.saturating_duration_since(m.opened).as_millis() < 130
                    }));
            if animated {
                self.clock.schedule(s.child, now);
            } else {
                self.clock.cancel(s.child);
            }
            let due = [
                s.tip_due,
                s.places.undo_until,
                s.highlight.as_ref().map(|h| h.1),
                s.feedback.as_ref().map(|f| f.until),
                s.scroll.edge_due,
                s.scroll.order_due.map(|v| v.1),
            ]
            .into_iter()
            .flatten()
            .min();
            let delay = if let Some(t) = due {
                t.saturating_duration_since(now).as_millis().clamp(1, 5900) as u32
            } else {
                return;
            };
            self.armed = SetTimer(s.child, TIMER, delay, None) != 0;
        }
    }
    fn invalidate(&self) {
        unsafe {
            InvalidateRect(self.shelf.child, null(), 0);
        }
    }
    fn resize(&mut self, w: i32, h: i32) {
        if !(1..=8192).contains(&w) || !(1..=5400).contains(&h) {
            return;
        }
        let scale = unsafe { GetDpiForWindow(self.shelf.child).max(96) as f32 / 96. };
        let (cw, ch) = self.gfx.size();
        let resizing = self.shelf.height_change.is_some();
        if cw == w && self.shelf.scale == scale && (ch == h || resizing && ch >= h) {
            if self.shelf.height != h as f32 / scale {
                self.shelf.height = h as f32 / scale;
                self.invalidate();
            }
            return;
        }
        let reserve = if resizing {
            h.max((self.shelf.preferred.1 as f32 * scale).ceil() as i32)
        } else {
            h
        };
        if let Ok(gfx) = Canvas::panel(w, reserve, scale, &data_fonts()) {
            self.shelf.replace_target();
            self.shelf.has_background = false;
            self.gfx = gfx;
            self.shelf.width = w as f32 / scale;
            self.shelf.height = h as f32 / scale;
            if self.shelf.scale != scale {
                self.reset_inputs();
            }
            self.shelf.scale = scale;
            self.invalidate();
        }
    }
    fn paint(&mut self) {
        let child = self.shelf.child;
        self.shelf.draw(&mut self.gfx);
        self.sync_edits();
        unsafe {
            let dc = GetDC(child);
            if !dc.is_null() {
                self.gfx.blit(dc);
                ReleaseDC(child, dc);
            }
        }
        self.after_paint();
    }
    fn after_paint(&mut self) {
        if std::mem::take(&mut self.shelf.scroll.repoint) && self.shelf.press.is_none() {
            if let Some((x, y)) = self.shelf.xy {
                self.move_to(x, y);
            }
        }
        if self.shelf.drop.kind == "column" {
            if let Some((x, y)) = self.shelf.xy {
                if self.shelf.update_column_drop(x, y) {
                    self.invalidate()
                }
            }
        }
        let revision = self.shelf.state.revision;
        if self.shelf.state.visible && self.shelf.painted != revision {
            self.shelf.painted = revision;
            self.shelf.fire("rendered", json!({"revision":revision}));
        }
        self.schedule();
    }
    fn update(&mut self, method: &str, data: Value) {
        self.shelf.notify(method, data);
        if !self.shelf.state.visible {
            self.clock.cancel(self.shelf.child);
            self.reset_inputs();
            self.gfx.clear_cache();
            self.gfx.erase(0x0c0e13);
            self.schedule();
        } else if method == "state" {
            self.paint();
        } else {
            self.invalidate();
        }
    }
    fn reset_inputs(&mut self) {
        unsafe {
            for w in self.edits {
                if !w.is_null() {
                    DestroyWindow(w);
                }
            }
            self.edits = [null_mut(); 2];
            self.fields = [None; 2];
            self.captions = Default::default();
            self.positions = [None; 2];
            self.shelf.active_edit = None;
            if !self.font.is_null() {
                DeleteObject(self.font);
                self.font = null_mut();
            }
            if !self.brush.is_null() {
                DeleteObject(self.brush);
                self.brush = null_mut();
            }
        }
    }
    fn sync_edits(&mut self) {
        unsafe {
            let s = &mut self.shelf;
            let scale = s.scale;
            let px = |x: f32| (x * scale).round() as i32;
            let mut want = s.want_focus.take();
            s.active_edit = None;
            for i in 0..2 {
                let target = s.inputs.get(i).copied().filter(|_| s.menu.is_none());
                let Some((input, b)) = target else {
                    if self.fields[i].is_some() && !self.edits[i].is_null() {
                        if GetFocus() == self.edits[i] {
                            SetFocus(s.child);
                        }
                        ShowWindow(self.edits[i], SW_HIDE);
                        SetWindowTextW(self.edits[i], wide("").as_ptr());
                    }
                    self.fields[i] = None;
                    self.positions[i] = None;
                    self.captions[i].clear();
                    continue;
                };
                if self.edits[i].is_null() {
                    let style = WS_CHILD | WS_TABSTOP | ES_AUTOHSCROLL as u32;
                    let edit = CreateWindowExW(
                        0,
                        wide("EDIT").as_ptr(),
                        null(),
                        style,
                        0,
                        0,
                        4,
                        4,
                        s.child,
                        (50 + i) as HMENU,
                        GetModuleHandleW(null()),
                        null(),
                    );
                    if edit.is_null() {
                        continue;
                    }
                    self.edits[i] = edit;
                    SetWindowSubclass(edit, Some(edit_proc), 5, 0);
                    if self.font.is_null() {
                        self.font = CreateFontW(
                            -px(13.),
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
                    }
                    SendMessageW(edit, WM_SETFONT, self.font as usize, 0);
                    SendMessageW(edit, EM_SETMARGINS, 3, 0);
                }
                let edit = self.edits[i];
                if self.fields[i] != Some(input) {
                    let style = GetWindowLongW(edit, GWL_STYLE);
                    SetWindowLongW(
                        edit,
                        GWL_STYLE,
                        if input.digits {
                            style | ES_NUMBER
                        } else {
                            style & !ES_NUMBER
                        },
                    );
                    SendMessageW(
                        edit,
                        EM_LIMITTEXT,
                        if s.editor.is_some() {
                            32
                        } else if input.digits {
                            6
                        } else {
                            256
                        },
                        0,
                    );
                    let hint = if s.editor.is_some() {
                        "分栏名称"
                    } else if input.key == 3 {
                        "例如 1,3-5"
                    } else if matches!(input.key, 1 | 2) {
                        "自动"
                    } else {
                        ""
                    };
                    SendMessageW(edit, EM_SETCUEBANNER, 1, wide(hint).as_ptr() as isize);
                    self.fields[i] = Some(input);
                }
                // Animation and thumbnail replies do not alter the native
                // editor. Avoid resetting selection or IME during a repaint.
                let value = s.field_value(input.key);
                if self.captions[i] != value && SetWindowTextW(edit, wide(value).as_ptr()) != 0 {
                    self.captions[i].clear();
                    self.captions[i].push_str(value);
                }
                let locked = s.editor.as_ref().is_some_and(|e| e.saving);
                if (GetWindowLongW(edit, GWL_STYLE) & ES_READONLY != 0) != locked {
                    SendMessageW(edit, EM_SETREADONLY, locked as usize, 0);
                }
                let height = px(19.);
                let at = [px(b.x), px(b.mid().1) - height / 2, px(b.w), height];
                if self.positions[i] != Some(at)
                    && SetWindowPos(
                        edit,
                        HWND_TOP,
                        at[0],
                        at[1],
                        at[2],
                        at[3],
                        SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    ) != 0
                {
                    self.positions[i] = Some(at);
                }
                if want == Some(input.key) && GetForegroundWindow() == s.parent {
                    want = None;
                    SetFocus(edit);
                    SendMessageW(edit, EM_SETSEL, 0, -1);
                }
                if GetFocus() == edit {
                    s.active_edit = Some(input.key);
                }
            }
        }
    }
    fn key(&mut self, key: u16, repeat: bool, from_field: bool) -> bool {
        if !self.shelf.state.visible {
            return false;
        }
        let s = &mut self.shelf;
        let ctrl = unsafe { GetKeyState(VK_CONTROL as i32) < 0 };
        if key == VK_ESCAPE {
            if !repeat && s.cancel_pointer() {
                unsafe {
                    if GetCapture() == s.child {
                        ReleaseCapture();
                    }
                }
            } else if !repeat {
                s.act(Action::Cancel);
            }
        } else if key == VK_V
            && ctrl
            && s.menu.is_none()
            && s.editor.is_none()
            && s.tools.is_none()
            && !s.state.dialog()
        {
            if !repeat {
                let col = s
                    .over
                    .clone()
                    .or_else(|| {
                        s.state
                            .column(&s.state.active_column_id)
                            .map(|c| c.id.clone())
                    })
                    .or_else(|| s.state.columns.first().map(|c| c.id.clone()));
                if let Some(id) = col {
                    s.import(&id, false);
                }
            }
        } else if matches!(key, VK_LEFT | VK_RIGHT) {
            let Some(Action::Name(id)) = s.focus.clone() else {
                return false;
            };
            if let Some(index) = s.state.columns.iter().position(|c| c.id == id) {
                let to = if key == VK_LEFT {
                    index.checked_sub(1)
                } else {
                    index.checked_add(1)
                };
                if let Some(target) = to
                    .and_then(|i| s.state.columns.get(i))
                    .map(|c| c.id.clone())
                {
                    if !repeat {
                        s.move_column(&id, &target);
                    }
                }
            }
        } else if matches!(key, VK_TAB | VK_UP | VK_DOWN) {
            let inputs: Vec<usize> = s
                .hits
                .iter()
                .enumerate()
                .filter(|(_, h)| {
                    !matches!(
                        h.action,
                        Action::None
                            | Action::Block
                            | Action::Dismiss
                            | Action::DragAll(_)
                            | Action::Order(_)
                    )
                })
                .map(|(i, _)| i)
                .collect();
            let n = inputs.len();
            if n > 0 {
                let old = s
                    .focus
                    .as_ref()
                    .and_then(|action| inputs.iter().position(|&n| s.hits[n].action == *action));
                let backwards =
                    key == VK_UP || key == VK_TAB && unsafe { GetKeyState(VK_SHIFT as i32) < 0 };
                let pos = inputs[if backwards {
                    (old.unwrap_or(0) + n - 1) % n
                } else {
                    old.map_or(0, |i| (i + 1) % n)
                }];
                s.hover = s.hits[pos].action.clone();
                s.focus = Some(s.hover.clone());
                if let Action::Field(index) = s.hover {
                    s.want_focus = Some(index)
                } else {
                    unsafe {
                        SetFocus(s.child);
                    }
                }
            }
        } else if key == VK_RETURN || key == VK_SPACE {
            if repeat {
                return true;
            }
            if from_field && key == VK_RETURN && s.menu.is_none() {
                if s.editor.is_some() {
                    s.act(Action::Submit)
                } else if s.tools.as_ref().is_some_and(|tools| !tools.busy()) {
                    s.act(Action::Process)
                }
            } else if let Some(action) = s.focus.take() {
                if s.hits.iter().any(|v| v.action == action) {
                    s.act(action)
                }
            } else if s.editor.is_some() {
                s.act(Action::Submit)
            } else if s.tools.is_some() {
                s.act(Action::Process)
            }
        } else {
            return false;
        }
        self.invalidate();
        true
    }
}

impl Shelf {
    pub(super) fn dwell_tip(&self, x: f32, y: f32) -> Option<String> {
        if self.press.is_some()
            || self.drop.active
            || self.menu.is_some()
            || self.scroll.repoint
            || self.over_rail(x, y)
        {
            return None;
        }
        let hit = self.hits.iter().rev().find(|h| h.rect.contains(x, y))?;
        if self.hover != hit.action {
            return None;
        }
        match &hit.action {
            Action::Open(col, id) if hit.file_tip => self
                .state
                .item(col, id)
                .filter(|v| v.exists)
                .map(|v| v.details()),
            _ if !hit.label.is_empty() => Some(hit.label.clone()),
            _ => None,
        }
    }
    fn draggable(&self, action: &Action) -> bool {
        match action {
            Action::Open(..) | Action::DragAll(_) | Action::Name(_) | Action::Order(_) => true,
            Action::Place("visit", _) => self.state.dialog() && self.places.depth == 0,
            Action::Toggle(_) => self
                .tools
                .as_ref()
                .is_some_and(|t| !t.busy() && t.tool.sortable() && t.order().nth(1).is_some()),
            _ => false,
        }
    }
    fn update_column_drop(&mut self, x: f32, y: f32) -> bool {
        let Some(Press {
            act: Action::Open(from, _) | Action::DragAll(from) | Action::Name(from),
            dragged: true,
            ..
        }) = &self.press
        else {
            return false;
        };
        let target = self.column_at(x, y).filter(|id| id != from);
        let edge =
            if self.scroll.max_x <= 0. || y < 0. || y >= self.height || x < 0. || x >= self.width {
                0
            } else if x < 26. && self.scroll.x > 0. {
                -1
            } else if x > self.width - 26. && self.scroll.x < self.scroll.max_x {
                1
            } else {
                0
            };
        if self.drop.edge == edge
            && self.drop.active == target.is_some()
            && target.as_ref().is_none_or(|id| *id == self.drop.col)
        {
            return false;
        }
        self.scroll.set_edge(self.drop.edge, edge);
        self.drop = HoverDrop {
            active: target.is_some(),
            col: target.unwrap_or_default(),
            edge,
            kind: "column".into(),
            ..Default::default()
        };
        true
    }
}
impl Window {
    fn move_to(&mut self, x: f32, y: f32) {
        let s = &mut self.shelf;
        if s.xy.is_none() {
            unsafe {
                let mut e: TRACKMOUSEEVENT = std::mem::zeroed();
                e.cbSize = std::mem::size_of_val(&e) as u32;
                e.hwndTrack = s.child;
                e.dwFlags = TME_LEAVE;
                TrackMouseEvent(&mut e);
            }
        }
        let old_bar = s.xy.is_some_and(|(a, b)| s.over_rail(a, b));
        s.xy = Some((x, y));
        if s.pull_rail(x, y) {
            self.invalidate();
            return;
        }
        s.focus = None;
        let on_bar = s.over_rail(x, y);
        let action = if on_bar && s.press.is_none() {
            Action::None
        } else {
            s.hit(x, y)
        };
        if let Some(mut down) = s.press.clone() {
            let threshold: f32 = if matches!(down.act, Action::Open(..)) {
                5.5
            } else {
                6.
            };
            if !down.dragged
                && (x - down.x).powi(2) + (y - down.y).powi(2) > threshold * threshold
                && s.draggable(&down.act)
            {
                down.dragged = true;
                if matches!(
                    down.act,
                    Action::Open(..) | Action::DragAll(_) | Action::Name(_)
                ) {
                    s.scroll.column_start = Some(s.scroll.x);
                }
                s.press = Some(down.clone());
                s.tip = None;
                s.tip_due = None;
                if let Action::Toggle(id) = &down.act {
                    down.act = Action::Order(id.clone());
                    s.press = Some(down.clone());
                }
                if let Action::Order(id) = &down.act {
                    if let Some(t) = &mut s.tools {
                        t.begin_order(id);
                    }
                }
            }
            if down.dragged {
                if matches!(down.act, Action::Name(_)) && s.update_column_drop(x, y) {
                    self.invalidate();
                    return;
                }
                if matches!(down.act, Action::Open(..) | Action::DragAll(_)) {
                    let inside = s.state.standalone
                        && !s.state.dialog()
                        && x >= 0.
                        && y >= 0.
                        && x < s.width
                        && y < s.height;
                    if !inside {
                        s.press = None;
                        s.scroll.column_start = None;
                        s.drag_state(&Value::Null);
                        unsafe {
                            if GetCapture() == s.child {
                                ReleaseCapture();
                            }
                        }
                        s.drag_out(down.act, None);
                        self.invalidate();
                        return;
                    }
                    if s.update_column_drop(x, y) {
                        self.invalidate();
                        return;
                    }
                }
                if matches!(down.act, Action::Place("visit", _)) && s.places.depth == 0 {
                    let prior = s.scroll.order_due;
                    let old = s.hover.clone();
                    s.hover = action.clone();
                    let changed = s.move_order(Instant::now());
                    if old != s.hover || changed || prior != s.scroll.order_due {
                        self.invalidate();
                    }
                    return;
                }
                if matches!(down.act, Action::Order(_)) {
                    let prior = s.scroll.order_due;
                    let changed = s.move_order(Instant::now());
                    if changed || prior != s.scroll.order_due || down.act != s.hover {
                        s.hover = down.act;
                        self.invalidate();
                    }
                    return;
                }
            }
        }
        let col = s.column_at(x, y);
        if s.hover != action || col != s.over || old_bar != on_bar {
            s.hover_to(action);
            s.over = col;
            s.tip = None;
            s.tip_due = None;
            if !on_bar
                && s.press.is_none()
                && !s.drop.active
                && s.menu.is_none()
                && s.hits
                    .iter()
                    .rev()
                    .find(|h| h.rect.contains(x, y))
                    .is_some_and(|h| h.file_tip || !h.label.is_empty())
            {
                s.tip_due = Some(Instant::now() + Duration::from_millis(600));
            }
            self.invalidate();
        }
    }
    fn wheel(&mut self, x: f32, y: f32, amount: f32, horizontal: bool) {
        let shift = unsafe { GetKeyState(VK_SHIFT as i32) < 0 };
        if self.shelf.roll(x, y, amount, horizontal || shift) {
            self.invalidate();
        }
    }
    fn message(&mut self, msg: u32, k: usize, p: isize) -> Option<isize> {
        unsafe {
            let pos = || ((p as i16) as i32, ((p >> 16) as i16) as i32);
            let px = self.shelf.scale;
            let (xx, yy) = pos();
            let (x, y) = (xx as f32 / px, yy as f32 / px);
            match msg {
                WM_SIZE => self.resize(p as u16 as i32, (p >> 16) as u16 as i32),
                WM_DPICHANGED_AFTERPARENT | WM_DISPLAYCHANGE => {
                    self.clock
                        .refresh_period(self.shelf.child, msg == WM_DISPLAYCHANGE);
                    let mut rect = std::mem::zeroed();
                    if GetClientRect(self.shelf.child, &mut rect) != 0 {
                        self.resize(rect.right, rect.bottom);
                    }
                }
                WM_SETTINGCHANGE => {
                    crate::window::refresh_wheel_lines();
                    self.shelf.reduce = !crate::window::motion();
                    self.shelf.text_scale = crate::window::text_scale();
                    self.shelf.measure();
                    self.invalidate();
                }
                WM_PAINT => {
                    let mut ps: PAINTSTRUCT = std::mem::zeroed();
                    let dc = BeginPaint(self.shelf.child, &mut ps);
                    if !dc.is_null() {
                        if self.shelf.state.visible {
                            self.shelf.draw(&mut self.gfx);
                            self.sync_edits();
                        }
                        self.gfx.blit(dc);
                    }
                    EndPaint(self.shelf.child, &ps);
                    self.after_paint();
                }
                WM_PRINTCLIENT if k != 0 => {
                    self.gfx.blit(k as HDC);
                    return Some(1);
                }
                WM_TIMER if k == TIMER => {
                    KillTimer(self.shelf.child, TIMER);
                    self.wake();
                }
                _ if msg == FRAME || (msg == WM_TIMER && k == TIMER_FRAME) => {
                    self.clock.consumed();
                    if msg == WM_TIMER {
                        KillTimer(self.shelf.child, TIMER_FRAME);
                    }
                    if self.shelf.state.visible {
                        self.shelf.scroll.tick(Instant::now(), self.shelf.drop.edge);
                        self.invalidate();
                    }
                }
                REPAINT => self.invalidate(),
                DRAIN => {
                    let batch = DEFERRED.with(|queue| {
                        let mut queue = queue.borrow_mut();
                        let mut batch = Vec::new();
                        let mut i = 0;
                        while i < queue.len() {
                            if queue[i].0 == self.shelf.child {
                                if let Some(row) = queue.remove(i) {
                                    batch.push(row);
                                }
                            } else {
                                i += 1
                            }
                        }
                        batch
                    });
                    for (_, method, data) in batch {
                        self.update(&method, data);
                    }
                }
                _ if !self.shelf.state.visible => return None,
                WM_MOUSEMOVE => self.move_to(x, y),
                WM_MOUSELEAVE => {
                    let s = &mut self.shelf;
                    s.xy = None;
                    s.hover_to(Action::None);
                    s.over = None;
                    s.tip = None;
                    s.tip_due = None;
                    self.invalidate();
                }
                WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                    let mut point = windows_sys::Win32::Foundation::POINT { x: xx, y: yy };
                    ScreenToClient(self.shelf.child, &mut point);
                    let horizontal = msg == WM_MOUSEHWHEEL;
                    self.wheel(
                        point.x as f32 / px,
                        point.y as f32 / px,
                        (k >> 16) as i16 as f32 / if horizontal { 120. } else { -120. },
                        horizontal,
                    );
                }
                // Rows activate on the first click. The second click must not
                // open the same file twice or act on a newly exposed removal.
                WM_LBUTTONDBLCLK => return Some(0),
                WM_LBUTTONDOWN => {
                    if self.shelf.scroll.repoint {
                        self.paint();
                    }
                    if self.shelf.grab_rail(x, y) {
                        SetCapture(self.shelf.child);
                        self.invalidate();
                        return Some(0);
                    }
                    self.move_to(x, y);
                    let s = &mut self.shelf;
                    s.tip = None;
                    s.tip_due = None;
                    let act = s.hit(x, y);
                    s.press = Some(Press {
                        act,
                        x,
                        y,
                        dragged: false,
                    });
                    SetCapture(s.child);
                    if !s.state.dialog() && s.editor.is_none() && s.tools.is_none() {
                        SetFocus(s.child);
                    }
                    self.invalidate();
                }
                WM_LBUTTONUP => {
                    if self.shelf.pull_rail(x, y) {
                        self.shelf.scroll.grab = None;
                        if GetCapture() == self.shelf.child {
                            ReleaseCapture();
                        }
                        self.shelf.scroll.repoint = true;
                        self.invalidate();
                        return Some(0);
                    }
                    let s = &mut self.shelf;
                    let press = s.press.take();
                    let now = s.hit(x, y);
                    let outside = s.tools.as_ref().is_some_and(|t| t.order_drag.is_some())
                        && !s
                            .scroll
                            .limits
                            .iter()
                            .any(|(k, b, _)| k == "$files" && b.inset(-10.).contains(x, y));
                    // Settle the order before ReleaseCapture can synchronously
                    // deliver WM_CAPTURECHANGED and cancel a valid drop.
                    let missed=press.as_ref().is_some_and(|p|p.dragged && match &p.act{
                        Action::Place("visit",_)=> !matches!(&now,Action::Place(_,to) if s.places.rows.iter().any(|v|v.id==*to)),
                        Action::Name(_) | Action::Open(..) | Action::DragAll(_)=>s.column_at(x,y).is_none(),
                        _=>false,
                    });
                    s.finish_order(outside || missed);
                    if GetCapture() == s.child {
                        ReleaseCapture();
                    }
                    if let Some(hit) = press {
                        if hit.dragged && s.state.dialog() && s.places.depth == 0 {
                            if let (Action::Place("visit", from), Action::Place(_, to)) =
                                (&hit.act, &now)
                            {
                                if from != to && s.places.rows.iter().any(|p| p.id == *to) {
                                    s.place_request("move", from, to);
                                }
                            }
                        } else if hit.dragged && matches!(hit.act, Action::Name(_)) {
                            s.drag_state(&Value::Null);
                            if let (Action::Name(source), Some(target)) =
                                (hit.act, s.column_at(x, y))
                            {
                                s.move_column(&source, &target);
                            }
                        } else if hit.dragged
                            && s.state.standalone
                            && !s.state.dialog()
                            && matches!(hit.act, Action::Open(..) | Action::DragAll(_))
                        {
                            s.drag_state(&Value::Null);
                            if let Some(id) = s.column_at(x, y) {
                                s.drag_out(hit.act, Some(id));
                            }
                        } else if !hit.dragged && hit.act == now {
                            s.act(now)
                        }
                    }
                    self.invalidate()
                }
                WM_CAPTURECHANGED | WM_CANCELMODE => {
                    self.shelf.cancel_pointer();
                    self.invalidate();
                    if msg == WM_CANCELMODE {
                        return None;
                    }
                }
                WM_XBUTTONUP if self.shelf.state.dialog() => {
                    let op = match (k >> 16) as u16 {
                        XBUTTON1 if self.shelf.places.depth > 0 => Some("up"),
                        XBUTTON2 if self.shelf.places.forward => Some("forward"),
                        _ => None,
                    };
                    if self.shelf.press.is_none()
                        && !self.shelf.recent_busy
                        && self.shelf.scroll.grab.is_none()
                    {
                        if let Some(op) = op {
                            self.shelf.place_request(op, "", "");
                            self.invalidate();
                        }
                    }
                    return Some(1);
                }
                WM_RBUTTONUP => {
                    if self.shelf.scroll.repoint {
                        self.paint();
                    }
                    if self.shelf.scroll.grab.is_some() || self.shelf.over_rail(x, y) {
                        return Some(0);
                    }
                    self.shelf.context(x, y);
                    self.invalidate()
                }
                WM_KEYDOWN | CTRL => {
                    if !self.key(k as u16, p & (1 << 30) != 0, msg == CTRL) {
                        return None;
                    }
                }
                WM_SETCURSOR if p as u16 == HTCLIENT as u16 => {
                    let hand = !matches!(self.shelf.hover, Action::None | Action::Block);
                    SetCursor(LoadCursorW(
                        null_mut(),
                        if hand { IDC_HAND } else { IDC_ARROW },
                    ));
                    return Some(1);
                }
                WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
                    if self.brush.is_null() {
                        self.brush = CreateSolidBrush(bgr(0x101219));
                    }
                    SetTextColor(k as HDC, bgr(0xf0f3fb));
                    SetBkColor(k as HDC, bgr(0x101219));
                    return Some(self.brush as isize);
                }
                WM_COMMAND if k >> 16 == EN_CHANGE as usize => {
                    if let Some(slot) = self.edits.iter().position(|w| *w == p as HWND) {
                        if let Some(field) = self.fields[slot] {
                            let text = caption(self.edits[slot]);
                            self.captions[slot].clone_from(&text);
                            self.shelf.set_field(field.key, text);
                            self.invalidate();
                        }
                    }
                }
                _ => return None,
            }
            Some(0)
        }
    }
}
#[test]
fn native_output_name_keeps_the_selection_during_thumbnail_updates() {
    use windows_sys::Win32::{System::Com::*, UI::Controls::EM_GETSEL};
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        let parent = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            wide("STATIC").as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            562,
            424,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!parent.is_null());
        let child = Window::create(parent).unwrap();
        let edit=with(child,|w|{
            let s=&mut w.shelf;
            s.state=serde_json::from_value(json!({"visible":true,"columns":[{"id":"a","name":"收件",
                "items":[{"id":"one","name":"签收.png","ext":".png","kind":"image","iconKey":"img1"},
                {"id":"two","name":"附件.png","ext":".png","kind":"image","iconKey":"img2"}]}]})).unwrap();
            s.tools=Tools::new(&s.state.columns[0],s.state.columns[0].items.clone(),s.recipient.clone());
            w.paint();w.edits[0]
        }).unwrap();
        assert!(!edit.is_null());
        assert_ne!(SetWindowTextW(edit, wide("星期五交付.pdf").as_ptr()), 0);
        SendMessageW(edit, EM_SETSEL, 2, 5);
        with(child, |w| {
            assert_eq!(w.shelf.field_value(0), "星期五交付.pdf");
            let seq = w
                .shelf
                .pending
                .iter()
                .find_map(|(id, r)| matches!(r, Reply::Icon(_)).then_some(*id))
                .unwrap();
            w.shelf.reply(&mut w.gfx, seq, true, Value::Null);
            w.paint();
            assert_eq!(SendMessageW(edit, EM_GETSEL, 0, 0), 2 | (5 << 16));
            w.shelf.act(Action::Select(Tool::Zip));
            w.paint();
            assert_eq!(caption(edit), "收件");
            w.shelf.act(Action::Select(Tool::ImagePdf));
            w.paint();
            assert_eq!(caption(edit), "星期五交付.pdf");
            w.shelf.act(Action::Select(Tool::Rename));
            assert_eq!(w.shelf.want_focus, Some(0));
            w.paint();
            w.shelf.focus = Some(Action::Field(0));
            assert!(w.key(VK_RETURN, false, true));
            assert!(w.shelf.tools.as_ref().unwrap().busy());
        })
        .unwrap();
        mori_shelf_destroy(child);
        DestroyWindow(parent);
        CoUninitialize();
    }
}

fn data_fonts() -> std::path::PathBuf {
    crate::data::fonts()
}
fn caption(input: HWND) -> String {
    unsafe {
        let len = GetWindowTextLengthW(input).clamp(0, 1024);
        let mut buf = vec![0u16; len as usize + 1];
        let n = GetWindowTextW(input, buf.as_mut_ptr(), len + 1);
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }
}
#[repr(C)]
pub struct Output {
    pub(crate) bytes: *const u8,
    pub(crate) size: usize,
    pub(crate) serial: u64,
}
unsafe fn read(bytes: *const u8, size: usize) -> Value {
    if bytes.is_null() || size == 0 || size > 32 * 1024 * 1024 {
        return Value::Null;
    }
    codec::decode(std::slice::from_raw_parts(bytes, size)).unwrap_or_default()
}
#[no_mangle]
pub unsafe extern "C" fn mori_shelf_create(parent: HWND) -> HWND {
    protect(|| Window::create(parent).unwrap_or(null_mut()))
}
#[no_mangle]
pub unsafe extern "C" fn mori_shelf_destroy(child: HWND) {
    protect(|| {
        if IsWindow(child) != 0 {
            DestroyWindow(child);
        }
        WINDOWS.with(|rows| {
            rows.borrow_mut().remove(&child);
        });
        DEFERRED.with(|q| q.borrow_mut().retain(|v| v.0 != child));
        LAST.with(|v| {
            v.take();
        });
    })
}
#[no_mangle]
pub unsafe extern "C" fn mori_shelf_notify(
    child: HWND,
    name: *const std::ffi::c_char,
    data: *const u8,
    size: usize,
) {
    protect(|| {
        if name.is_null() || IsWindow(child) == 0 {
            return;
        }
        let Ok(method) = CStr::from_ptr(name).to_str() else {
            return;
        };
        let mut value = read(data, size);
        if with(child, |w| w.update(method, value.take())).is_none() {
            DEFERRED.with(|q| {
                q.borrow_mut().push_back((child, method.to_owned(), value));
            });
            PostMessageW(child, DRAIN, 0, 0);
        }
    })
}
#[no_mangle]
pub unsafe extern "C" fn mori_shelf_poll(child: HWND, out: *mut Output) -> bool {
    protect(|| {
        if out.is_null() {
            return false;
        }
        with(child, |w| {
            LAST.with(|cell| {
                let mut packet = cell.borrow_mut();
                *packet = None;
                while let Some(next) = w.shelf.out.pop_front() {
                    if next.revision != w.shelf.state.revision {
                        w.shelf.pending.remove(&next.serial);
                        continue;
                    }
                    *out = Output {
                        bytes: next.bytes.as_ptr(),
                        size: next.bytes.len(),
                        serial: next.serial,
                    };
                    *packet = Some(next);
                    return true;
                }
                false
            })
        })
        .unwrap_or(false)
    })
}
#[no_mangle]
pub unsafe extern "C" fn mori_shelf_reply(
    child: HWND,
    id: u64,
    ok: bool,
    data: *const u8,
    size: usize,
) {
    protect(|| {
        with(child, |w| {
            if w.shelf.pending.contains_key(&id) {
                w.shelf.reply(&mut w.gfx, id, ok, read(data, size));
                w.invalidate();
            }
        });
    });
}
#[no_mangle]
pub unsafe extern "C" fn mori_shelf_background(
    child: HWND,
    frame: *const mori_island::panel::Frame,
) -> bool {
    protect(|| {
        with(child, |w| {
            let has = w.gfx.background(frame);
            w.shelf.has_background = has;
            w.invalidate();
            has
        })
        .unwrap_or(false)
    })
}
