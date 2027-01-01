//! The hook publishes Ctrl timing, gestures and outside dismissal. No
//! keystrokes, document contents or clipboard data pass through this path.
use super::*;
use crate::input::{mori_ctrl_tap, Tap};
use settings::{Bindings, Shortcut};
pub const KEY_ID: i32 = 0x483;
pub const GESTURE: u32 = WM_APP + 0x746;
#[derive(Default)]
struct Pointer {
    down: Option<(POINT, u32)>,
    last: Option<(POINT, u32)>,
    beam: bool,
    gesture: Option<(POINT, POINT, bool)>,
}
impl Pointer {
    fn up(&mut self, p: POINT, t: u32, threshold: u32) -> bool {
        let Some((down, start)) = self.down.take() else {
            return false;
        };
        let distance = |a: POINT| {
            let x = (a.x as i64) - (p.x as i64);
            let y = (a.y as i64) - (p.y as i64);
            x * x + y * y
        };
        let d = distance(down);
        // Short words and touchpads often produce a 6–9 pixel drag.
        // Keep the double-click slop separate from that threshold.
        let drag = d > 36 && (24..=12000).contains(&t.wrapping_sub(start));
        let double = d <= 36
            && self.last.is_some_and(|(a, at)| {
                distance(a) <= 64 && (30..=threshold.max(250)).contains(&t.wrapping_sub(at))
            });
        self.last = (!drag && !double && d <= 36).then_some((p, t));
        self.gesture = (drag || double).then_some((down, p, self.beam));
        drag || double
    }
}
thread_local! {
    static OWNER:Cell<HWND>=const{Cell::new(null_mut())};
    static POPUP:Cell<HWND>=const{Cell::new(null_mut())};
    static ISLAND:Cell<Option<IslandTarget>>=const{Cell::new(None)};
    static HAS_GESTURES:Cell<bool>=const{Cell::new(false)};
    static OUTSIDE_ONLY:Cell<HHOOK>=const{Cell::new(null_mut())};
    static TAP:RefCell<Tap>=Default::default();
    static PRESS_EPOCH:Cell<usize>=const{Cell::new(0)};
    static POINTER:RefCell<Pointer>=Default::default();
    static SELECTION:Cell<Option<(u32,HWND)>>=const{Cell::new(None)};
}
pub(super) fn press_epoch() -> usize {
    PRESS_EPOCH.get()
}
pub(super) fn watch_selection(value: Option<(u32, HWND)>) {
    SELECTION.set(value);
}
// Only invalidate a pending read or badge, never an open translation.
// Ticket checks reject an event queued for the previous gesture.
unsafe fn cancel_selection() {
    if let Some((ticket, _)) = SELECTION.take() {
        let owner = OWNER.get();
        if !owner.is_null() {
            PostMessageW(
                owner,
                selection::SIGNAL,
                ticket as usize,
                selection::DROP as isize,
            );
        }
    }
}
unsafe extern "system" fn key(code: i32, wp: usize, lp: isize) -> isize {
    if code == HC_ACTION as i32 {
        let e = &*(lp as *const KBDLLHOOKSTRUCT);
        let ctrl = matches!(e.vkCode as u16, VK_LCONTROL | VK_RCONTROL | VK_CONTROL);
        let down = matches!(wp as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
        if down && e.flags & LLKHF_INJECTED == 0 && !ctrl && SELECTION.get().is_some() {
            cancel_selection();
        }
        let discard = e.flags & LLKHF_INJECTED != 0
            || ctrl
                && ([
                    VK_MENU,
                    VK_SHIFT,
                    VK_LWIN,
                    VK_RWIN,
                    VK_LBUTTON,
                    VK_RBUTTON,
                    VK_MBUTTON,
                    VK_XBUTTON1,
                    VK_XBUTTON2,
                ]
                .iter()
                .any(|&k| GetAsyncKeyState(k as i32) < 0)
                    || match e.vkCode as u16 {
                        VK_LCONTROL => GetAsyncKeyState(VK_RCONTROL as i32) < 0,
                        VK_RCONTROL => GetAsyncKeyState(VK_LCONTROL as i32) < 0,
                        _ => false,
                    });
        let trigger = TAP.with_borrow_mut(|tap| {
            mori_ctrl_tap(tap, ctrl as i32, down as i32, e.time as u64, discard as i32)
        });
        if trigger != 0 {
            // Bind this shortcut to the foreground it came from. A letter
            // typed immediately afterwards does not cancel a pending open.
            PostMessageW(OWNER.get(), launch::TOGGLE,
                GetForegroundWindow() as usize, press_epoch() as isize);
        }
    }
    CallNextHookEx(null_mut(), code, wp, lp)
}
pub(super) fn gesture(end: (i32, i32)) -> Option<((i32, i32), bool)> {
    POINTER.with_borrow_mut(|p| {
        let (origin, last, beam) = p.gesture.take()?;
        (end == (last.x, last.y)).then_some(((origin.x, origin.y), beam))
    })
}
pub(super) unsafe fn text_cursor() -> bool {
    let mut info: CURSORINFO = zeroed();
    info.cbSize = size_of::<CURSORINFO>() as u32;
    GetCursorInfo(&mut info) != 0
        && info.flags & CURSOR_SHOWING != 0
        && info.hCursor == LoadCursorW(null_mut(), IDC_IBEAM)
}
// The launcher and island share a press-only observer when selection is
// disabled. The last transient surface to disappear releases it. No pointer
// coordinates leave the callback and no mouse input is swallowed.
#[derive(Clone, Copy)]
struct IslandTarget {
    owner: HWND,
    popup: HWND,
    panel: isize,
    strip: [i32; 4],
    content: [i32; 4],
}
impl IslandTarget {
    fn outside(self, p: POINT) -> bool {
        let contains = |[l, t, r, b]: [i32; 4]| p.x >= l && p.x < r && p.y >= t && p.y < b;
        !contains(self.strip) && !contains(self.content)
    }
}
unsafe fn sync_outside_watch() {
    if cfg!(test) {
        return;
    }
    let need = !HAS_GESTURES.get() && (!POPUP.get().is_null() || ISLAND.get().is_some());
    let hook = OUTSIDE_ONLY.get();
    if need && hook.is_null() {
        OUTSIDE_ONLY.set(SetWindowsHookExW(
            WH_MOUSE_LL,
            Some(outside_only),
            GetModuleHandleW(null()),
            0,
        ));
    } else if !need && !hook.is_null() {
        OUTSIDE_ONLY.set(null_mut());
        UnhookWindowsHookEx(hook);
    }
}
pub(super) unsafe fn island_presented(
    owner: HWND,
    popup: HWND,
    panel: isize,
    strip: [i32; 4],
    content: [i32; 4],
) {
    if ISLAND
        .replace(Some(IslandTarget {
            owner,
            popup,
            panel,
            strip,
            content,
        }))
        .is_none()
    {
        sync_outside_watch();
    }
}
pub(super) unsafe fn island_hidden(popup: HWND) {
    if ISLAND.get().is_some_and(|v| v.popup == popup) {
        ISLAND.set(None);
        sync_outside_watch();
    }
}
pub(super) struct OutsideWatch(HWND);
impl OutsideWatch {
    pub(super) unsafe fn start(w: HWND) -> Self {
        POPUP.set(w);
        sync_outside_watch();
        Self(w)
    }
}
impl Drop for OutsideWatch {
    fn drop(&mut self) {
        if POPUP.get() == self.0 {
            POPUP.set(null_mut());
            unsafe {
                sync_outside_watch();
            }
        }
    }
}
#[test]
fn island_press_observer_ignores_the_strip_and_visible_panel_only() {
    let area = IslandTarget {
        owner: null_mut(),
        popup: null_mut(),
        panel: 1,
        strip: [-220, 700, -70, 740],
        content: [-510, 426, -15, 680],
    };
    for (x, y, external) in [
        (-210, 701, false),
        (-510, 426, false),
        (-16, 679, false),
        (-15, 675, true),
        (-144, 684, true),
        (-71, 740, true),
        (20, 470, true),
    ] {
        assert_eq!(area.outside(POINT { x, y }), external);
    }
}
pub(super) unsafe fn outside_press(p: POINT) {
    if let Some(target) = ISLAND.get().filter(|t| t.outside(p)) {
        PostMessageW(
            target.owner,
            island::OUTSIDE,
            target.popup as usize,
            target.panel,
        );
    }
    let popup = POPUP.get();
    if popup.is_null() {
        return;
    }
    let mut r: RECT = zeroed();
    if GetWindowRect(popup, &mut r) != 0
        && (p.x < r.left || p.y < r.top || p.x >= r.right || p.y >= r.bottom)
    {
        // Never intercept the user's click or destroy a window in a hook.
        let owner = GetWindowLongPtrW(popup, GWLP_USERDATA) as HWND;
        if !owner.is_null() {
            PostMessageW(owner, launch::LOST, popup as usize, launch::OUTSIDE);
        }
    }
}
unsafe fn watch_press(code: i32, wp: usize, lp: isize) {
    if code != HC_ACTION as i32 {
        return;
    }
    let button = matches!(
        wp as u32,
        WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
    );
    if !button && !matches!(wp as u32, WM_MOUSEWHEEL | WM_MOUSEHWHEEL) {
        return;
    }
    let e = &*(lp as *const MSLLHOOKSTRUCT);
    if e.flags & LLMHF_INJECTED != 0 {
        return;
    }
    PRESS_EPOCH.set(press_epoch().wrapping_add(1));
    if let Some((_, badge)) = SELECTION.get() {
        let mut bounds: RECT = zeroed();
        if wp as u32 != WM_LBUTTONDOWN
            || badge.is_null()
            || GetWindowRect(badge, &mut bounds) == 0
            || e.pt.x < bounds.left
            || e.pt.x >= bounds.right
            || e.pt.y < bounds.top
            || e.pt.y >= bounds.bottom
        {
            cancel_selection();
        }
    }
    // A wheel zoom or selection click between Ctrl presses breaks the pair.
    // Reuse the existing listener, without tracking movement or installing another hook.
    TAP.with_borrow_mut(|tap| {
        mori_ctrl_tap(tap, 0, 1, 0, 0);
    });
    if wp as u32 != WM_LBUTTONDOWN {
        POINTER.set(Default::default());
    }
    if button && (!POPUP.get().is_null() || ISLAND.get().is_some()) {
        outside_press(e.pt)
    }
}
unsafe extern "system" fn outside_only(code: i32, wp: usize, lp: isize) -> isize {
    watch_press(code, wp, lp);
    CallNextHookEx(null_mut(), code, wp, lp)
}
unsafe extern "system" fn mouse(code: i32, wp: usize, lp: isize) -> isize {
    watch_press(code, wp, lp);
    if code == HC_ACTION as i32 && matches!(wp as u32, WM_LBUTTONDOWN | WM_LBUTTONUP) {
        let e = &*(lp as *const MSLLHOOKSTRUCT);
        if e.flags & LLMHF_INJECTED == 0 {
            if wp as u32 == WM_LBUTTONDOWN {
                if [VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN]
                    .iter()
                    .any(|&k| GetAsyncKeyState(k as i32) < 0)
                {
                    POINTER.set(Default::default());
                    return CallNextHookEx(null_mut(), code, wp, lp);
                }
                POINTER.with_borrow_mut(|s| {
                    s.down = Some((e.pt, e.time));
                    s.beam = text_cursor();
                    s.gesture = None;
                });
            } else if POINTER.with_borrow_mut(|s| s.up(e.pt, e.time, GetDoubleClickTime())) {
                PostMessageW(
                    OWNER.get(),
                    GESTURE,
                    GetForegroundWindow() as usize,
                    ((e.pt.y as u32 as u64) << 32 | e.pt.x as u32 as u64) as isize,
                );
            }
        }
    }
    CallNextHookEx(null_mut(), code, wp, lp)
}
// A missing hotkey must not silently turn off selection, or vice versa.
// On an explicit change only the *other*, already unavailable input can
// degrade. A failed choice must never replace a working registration.
fn resolve_input(
    wanted: Bindings,
    previous: Option<(Bindings, Bindings)>,
    mut install: impl FnMut(Bindings) -> bool,
) -> Option<Bindings> {
    if install(wanted) {
        return Some(wanted);
    }
    let (allow_no_key, allow_no_gestures) = previous.map_or((true, true), |(saved, active)| {
        (
            active.shortcut == Shortcut::None
                && saved.shortcut == wanted.shortcut
                && saved.selection != wanted.selection,
            !active.selection && saved.selection == wanted.selection,
        )
    });
    let gestures = Bindings {
        shortcut: Shortcut::None,
        ..wanted
    };
    if allow_no_key && gestures != wanted && install(gestures) {
        return Some(gestures);
    }
    let keys = Bindings {
        selection: false,
        ..wanted
    };
    if allow_no_gestures && keys != wanted && install(keys) {
        return Some(keys);
    }
    let off = Bindings {
        selection: false,
        shortcut: Shortcut::None,
    };
    (allow_no_key
        && allow_no_gestures
        && wanted.selection
        && wanted.shortcut != Shortcut::None
        && install(off))
    .then_some(off)
}

pub struct Input {
    pub active: Cell<Option<Bindings>>,
    attempted: Cell<Option<Bindings>>,
    #[cfg(test)]
    pub(super) occupied: Cell<Option<Shortcut>>,
    keyboard: Cell<HHOOK>,
    pointer: Cell<HHOOK>,
    registration: Cell<i32>,
}
impl Default for Input {
    fn default() -> Self {
        Self {
            active: Cell::new(None),
            attempted: Cell::new(None),
            #[cfg(test)]
            occupied: Cell::new(None),
            keyboard: Cell::default(),
            pointer: Cell::default(),
            registration: Cell::new(0),
        }
    }
}
impl Input {
    pub unsafe fn install(&self, w: HWND, b: Bindings) -> bool {
        if self.active.get() == Some(b) {
            return true;
        }
        // Unit and hidden-window tests never register system hooks or shortcuts.
        #[cfg(test)]
        if self.occupied.get() == Some(b.shortcut) {
            return false;
        }
        if cfg!(test) {
            self.active.set(Some(b));
            return true;
        }
        let module = GetModuleHandleW(null());
        let old = self.active.get();
        let mut ptr = self.pointer.get();
        if b.selection && ptr.is_null() {
            ptr = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), module, 0);
            if ptr.is_null() {
                return false;
            }
        }
        if old.map(|a| a.shortcut) != Some(b.shortcut) {
            let mut hot = 0;
            let mut keyboard = null_mut();
            let bound = match b.shortcut {
                Shortcut::DoubleCtrl => {
                    keyboard = SetWindowsHookExW(WH_KEYBOARD_LL, Some(key), module, 0);
                    !keyboard.is_null()
                }
                Shortcut::AltSpace | Shortcut::CtrlSpace => {
                    hot = if self.registration.get() == KEY_ID {
                        KEY_ID + 1
                    } else {
                        KEY_ID
                    };
                    let m = if b.shortcut == Shortcut::AltSpace {
                        MOD_ALT
                    } else {
                        MOD_CONTROL
                    };
                    RegisterHotKey(w, hot, MOD_NOREPEAT | m, VK_SPACE as u32) != 0
                }
                Shortcut::None => true,
            };
            if !bound {
                if !ptr.is_null() && ptr != self.pointer.get() {
                    UnhookWindowsHookEx(ptr);
                }
                return false;
            }
            let k = self.keyboard.replace(keyboard);
            if !k.is_null() {
                UnhookWindowsHookEx(k);
            }
            let id = self.registration.replace(hot);
            if id != 0 {
                UnregisterHotKey(w, id);
            }
            TAP.set(Default::default());
        }
        if !b.selection && !ptr.is_null() {
            UnhookWindowsHookEx(ptr);
            ptr = null_mut()
        }
        self.pointer.set(ptr);
        HAS_GESTURES.set(!ptr.is_null());
        sync_outside_watch();
        POINTER.set(Default::default());
        OWNER.set(w);
        self.active.set(Some(b));
        true
    }
    pub fn matches(&self, id: usize) -> bool {
        id != 0 && self.registration.get() as usize == id
    }
    pub unsafe fn stop(&self, w: HWND) {
        self.install(
            w,
            Bindings {
                selection: false,
                shortcut: Shortcut::None,
            },
        );
        SELECTION.set(None);
        self.active.set(None);
        self.attempted.set(None);
        OWNER.set(null_mut());
    }
}
impl Host {
    pub(super) unsafe fn retry_selection(&self) {
        let app = self.app.borrow();
        if self.locked.get()
            || !app.loaded
            || app.busy
            || app.switching
            || !app.preferences.run.input.selection
        {
            return;
        }
        let Some(active) = self.bindings.active.get() else {
            return;
        };
        if active.selection {
            return;
        }
        drop(app);
        // Retry just the missing hook. An occupied launcher shortcut must
        // neither block the retry nor be written back as disabled.
        let next = Bindings {
            selection: true,
            ..active
        };
        let installed = self.bindings.install(self.hwnd, next);
        let mut app = self.app.borrow_mut();
        app.preferences.active_input = self.bindings.active.get();
        app.error = (!installed).then_some("划词翻译暂时无法启用，请稍后重试。");
    }
    pub(super) unsafe fn change_input(&self, next: Bindings) {
        let app = self.app.borrow();
        if self.locked.get() || !app.loaded || app.busy {
            return;
        }
        let saved = app.preferences.run.input;
        let previous = self.bindings.active.get().unwrap_or(saved);
        drop(app);
        let Some(active) = resolve_input(next, Some((saved, previous)), |b| {
            self.bindings.install(self.hwnd, b)
        }) else {
            self.app.borrow_mut().error = Some(if saved.selection != next.selection {
                "划词翻译暂时无法启用，已保留原设置。"
            } else {
                "快捷键暂不可用，请选择其他快捷键。"
            });
            return;
        };
        self.bindings.attempted.set(Some(next));
        if !active.selection {
            self.selection.dismiss()
        }
        let mut app = self.app.borrow_mut();
        app.preferences.active_input = Some(active);
        if saved == next {
            app.error = None;
            return;
        }
        app.request(Command::Preference(settings::Change::Input(next)));
        drop(app);
        self.sync_bindings();
    }
    pub(super) unsafe fn sync_bindings(&self) {
        self.sync_screen_keys();
        let app = self.app.borrow();
        if self.locked.get() || !app.loaded || app.busy {
            return;
        }
        let wanted = app.preferences.run.input;
        drop(app);
        // Avoid retrying global registrations on every unrelated worker
        // receipt. Choosing the same key or unlocking retries immediately.
        if self.bindings.attempted.get() != Some(wanted) {
            if let Some(active) =
                resolve_input(wanted, None, |b| self.bindings.install(self.hwnd, b))
            {
                self.bindings.attempted.set(Some(wanted));
                if !active.selection {
                    self.selection.dismiss()
                }
            }
        }
        self.app.borrow_mut().preferences.active_input = self.bindings.active.get();
    }
}

#[cfg(test)]
#[test]
fn unavailable_input_does_not_erase_or_disable_the_other_preference() {
    let wanted = Bindings {
        shortcut: Shortcut::AltSpace,
        selection: true,
    };
    let no_key = Bindings {
        shortcut: Shortcut::None,
        ..wanted
    };
    let no_gesture = Bindings {
        selection: false,
        ..wanted
    };
    let off = Bindings {
        selection: false,
        ..no_key
    };
    assert_eq!(
        resolve_input(wanted, None, |b| !b.selection),
        Some(no_gesture)
    );
    assert_eq!(
        resolve_input(wanted, None, |b| b.shortcut == Shortcut::None),
        Some(no_key)
    );
    assert_eq!(resolve_input(wanted, None, |b| b == off), Some(off));
    // Toggling selection still works while Alt+Space is occupied.
    let blocked = Some((wanted, no_key));
    assert_eq!(
        resolve_input(no_gesture, blocked, |b| b.shortcut == Shortcut::None),
        Some(off)
    );
    assert_eq!(
        resolve_input(wanted, Some((no_gesture, off)), |b| b.shortcut
            == Shortcut::None),
        Some(no_key)
    );
    // Selecting a new key never silently switches to "off".
    let other = Bindings {
        shortcut: Shortcut::CtrlSpace,
        ..wanted
    };
    assert_eq!(
        resolve_input(other, blocked, |b| b.shortcut == Shortcut::None),
        None
    );
    assert_eq!(
        resolve_input(other, Some((wanted, no_gesture)), |b| !b.selection),
        Some(Bindings {
            selection: false,
            ..other
        })
    );
    assert_eq!(resolve_input(wanted, blocked, |_| true), Some(wanted));
    assert_eq!(
        resolve_input(wanted, blocked, |b| b.shortcut == Shortcut::None),
        None
    );
}

#[cfg(test)]
#[test]
fn double_ctrl_ignores_zoom_and_selection_clicks_but_keeps_normal_taps() {
    let ctrl = |down, at| TAP.with_borrow_mut(|tap| mori_ctrl_tap(tap, 1, down, at, 0));
    for mouse in [
        WM_LBUTTONDOWN,
        WM_MOUSEWHEEL,
        WM_MOUSEHWHEEL,
        WM_XBUTTONDOWN,
    ] {
        TAP.set(Default::default());
        assert_eq!(ctrl(1, 10), 0);
        let event: MSLLHOOKSTRUCT = unsafe { zeroed() };
        unsafe {
            watch_press(
                HC_ACTION as i32,
                mouse as usize,
                &event as *const _ as isize,
            )
        };
        assert_eq!(ctrl(0, 30), 0);
        assert_eq!(ctrl(1, 90), 0);
        assert_eq!(ctrl(0, 105), 0);
        unsafe {
            watch_press(
                HC_ACTION as i32,
                mouse as usize,
                &event as *const _ as isize,
            )
        };
        assert_eq!(ctrl(1, 150), 0);
        assert_eq!(ctrl(0, 210), 0);
        assert_eq!(ctrl(1, 240), 0);
        assert_eq!(ctrl(0, 320), 1);
    }
}

#[cfg(test)]
#[test]
fn click_drag_and_double_click_are_distinct() {
    let mut p = Pointer::default();
    let a = POINT { x: 120, y: 40 };
    let b = POINT { x: 200, y: 40 };
    for (start, end, at, ok) in [
        (a, a, 10, false),
        (a, a, 160, true),
        (a, b, 500, true),
        (a, POINT { x: 127, y: 40 }, 560, true),
        (a, a, 610, false),
    ] {
        p.down = Some((start, at));
        assert_eq!(p.up(end, at + 45, 500), ok);
        assert_eq!(p.gesture.is_some(), ok)
    }
}
