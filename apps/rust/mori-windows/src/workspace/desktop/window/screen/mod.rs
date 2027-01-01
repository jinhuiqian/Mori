//! The interactive capture owns one immutable desktop image, released when
//! the user finishes or cancels. Pins own only the chosen crop.
mod crop;
mod drawing;
mod loupe;
pub(super) mod media;
mod qr;
mod review;
mod translated;
pub(super) use translated::Scan;
mod pin;
use super::*;
use crate::capture::{Point, Rect, Size};
use settings::ScreenKeys;
use std::collections::HashMap;
pub const COMMAND: u32 = WM_APP + 0x759;
pub(super) const RETIRED: u32 = WM_APP + 0x75e;
pub(super) const PIN_MOVE: u32 = WM_APP + 0x75d;
pub(super) const PIN_NOTICE: usize = 0x28c;
enum Surface {
    Pick(crop::Picker),
    Read(Box<review::Review>),
    Bar(media::Bar),
    Pin(pin::Pinned),
}
thread_local! {static VIEWS:RefCell<HashMap<HWND,Surface>>=RefCell::new(HashMap::new());}
struct Image {
    size: Size,
    at: Point,
    bits: Vec<u8>,
}
impl Image {
    fn png(self) -> Option<Vec<u8>> {
        history::encode(crate::todo::picture::Pixels(
            self.size.w as u32,
            self.size.h as u32,
            self.bits,
        ))
        .ok()
    }
}
pub(super) unsafe fn capture_dialog(w: HWND, show: bool) {
    if w.is_null() {
        return;
    }
    VIEWS.with_borrow_mut(|v| {
        match v.get_mut(&w) {
            Some(Surface::Pick(p)) => p.modal = show,
            Some(Surface::Read(q)) => q.modal = show,
            _ => return,
        }
        InvalidateRect(w, null(), 0);
    });
}
unsafe fn dispatch(w: HWND, id: usize) {
    let owner = GetWindowLongPtrW(w, GWLP_USERDATA) as HWND;
    if !owner.is_null() {
        PostMessageW(owner, COMMAND, id, w as isize);
    }
}
unsafe extern "system" fn events(w: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    if msg == WM_NOTIFY && drawing::rich::resize_notice(lp) {
        return 0;
    }
    // Stay in the standard caption move loop. No global mouse hook, polling
    // or exported image while the user is just positioning a pin.
    if matches!(
        msg,
        WM_ENTERSIZEMOVE | WM_MOVING | WM_EXITSIZEMOVE | WM_CANCELMODE | WM_NCDESTROY
    ) && VIEWS.with(|views| {
        views
            .try_borrow()
            .is_ok_and(|v| matches!(v.get(&w), Some(Surface::Pin(_))))
    }) {
        let owner = GetWindowLongPtrW(w, GWLP_USERDATA) as HWND;
        if !owner.is_null() {
            SendMessageW(owner, PIN_MOVE, w as usize, msg as isize);
        }
    }
    if msg == WM_NCDESTROY {
        let owner = GetWindowLongPtrW(w, GWLP_USERDATA) as HWND;
        SetWindowLongPtrW(w, GWLP_USERDATA, 0);
        // Destruction can be re-entrant (e.g. loss of an owner during
        // OCR). Drop the view outside the map borrow. Repair host state
        // on the next dispatch, after any nested view handler returns.
        let view = VIEWS.with(|views| views.try_borrow_mut().ok().and_then(|mut v| v.remove(&w)));
        if !owner.is_null() && !matches!(view, Some(Surface::Pin(_) | Surface::Bar(_))) {
            PostMessageW(owner, RETIRED, w as usize, 0);
        }
        drop(view);
        return DefWindowProcW(w, msg, wp, lp);
    }
    let answer = VIEWS.with(|views| {
        let mut views = views.try_borrow_mut().ok()?;
        match views.get_mut(&w)? {
            Surface::Pick(p) => p.event(w, msg, wp, lp),
            Surface::Read(q) => q.event(w, msg, wp, lp),
            Surface::Bar(p) => p.event(w, msg, wp, lp),
            Surface::Pin(p) => p.event(w, msg, wp, lp),
        }
    });
    // Release capture only after the view borrow ends. Windows may send
    // WM_CAPTURECHANGED synchronously back to the same surface.
    if msg == WM_CANCELMODE {
        return DefWindowProcW(w, msg, wp, lp);
    }
    answer.unwrap_or_else(|| DefWindowProcW(w, msg, wp, lp))
}
unsafe fn open(owner: HWND, mut view: Surface, origin: Point) -> Option<HWND> {
    let module = GetModuleHandleW(null());
    let class = wide("Mori.Native.Capture");
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        style: CS_DBLCLKS,
        lpfnWndProc: Some(events),
        hInstance: module,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        lpszClassName: class.as_ptr(),
        ..zeroed()
    };
    if RegisterClassExW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
        return None;
    }
    let (at, sz, style) = match &view {
        Surface::Pick(p) => {
            let (at, sz) = p.bounds();
            (at, sz, 0)
        }
        Surface::Read(q) => {
            let (at, size) = q.bounds();
            (at, size, 0)
        }
        Surface::Bar(p) => (origin, p.size(), WS_EX_NOACTIVATE),
        Surface::Pin(p) => (p.visible_origin(origin), Size { w: 1, h: 1 }, WS_EX_LAYERED),
    };
    let w = CreateWindowExW(
        WS_EX_TOPMOST | WS_EX_TOOLWINDOW | style,
        class.as_ptr(),
        wide("Mori").as_ptr(),
        WS_POPUP
            | if matches!(&view, Surface::Read(_)) {
                WS_CLIPCHILDREN
            } else {
                0
            },
        at.x,
        at.y,
        sz.w,
        sz.h,
        if let Surface::Read(q) = &view {
            q.picker
        } else {
            null_mut()
        },
        null_mut(),
        module,
        null(),
    );
    if w.is_null() {
        return None;
    }
    SetWindowLongPtrW(w, GWLP_USERDATA, owner as isize);
    if let Surface::Read(q) = &mut view {
        if !q.attach(w) {
            DestroyWindow(w);
            return None;
        }
    }
    if let Surface::Pin(p) = &mut view {
        if !p.first_frame(
            w,
            Point {
                x: at.x - 12,
                y: at.y - 12,
            },
            crate::window::motion(),
        ) {
            DestroyWindow(w);
            return None;
        }
    }
    let bar = matches!(&view, Surface::Bar(_));
    if bar {
        if SetWindowDisplayAffinity(w, 0x11) == 0 {
            DestroyWindow(w);
            return None;
        }
        crate::chrome::popup_corners(w, sz.w, sz.h, (20 * GetDpiForWindow(w) / 96) as i32);
    }
    if let Surface::Pin(p) = &view {
        let old = VIEWS.with_borrow(|v| {
            v.iter().find_map(|(&id, s)| match s {
                Surface::Pin(other) if p.hash == other.hash => Some(id),
                _ => None,
            })
        });
        if let Some(old) = old {
            DestroyWindow(old);
        }
    }
    let pin = matches!(&view, Surface::Pin(_));
    VIEWS.with_borrow_mut(|v| v.insert(w, view));
    ShowWindow(
        w,
        if bar || pin {
            SW_SHOWNOACTIVATE
        } else {
            SW_SHOW
        },
    );
    if !bar && !pin {
        SetForegroundWindow(w);
    }
    UpdateWindow(w);
    if pin {
        dispatch(w, 22)
    }
    Some(w)
}
type AssignedKeys = [Option<(i32, (u16, u16))>; 3];

// Reuse registrations by key, including an F3/F1 swap. Never give up a
// working shortcut just to discover that the second default is occupied.
fn assign_keys(
    old: AssignedKeys,
    wanted: ScreenKeys,
    required: [bool; 3],
    mut register: impl FnMut(i32, (u16, u16)) -> bool,
    mut release: impl FnMut(i32),
) -> Option<AssignedKeys> {
    if !wanted.valid() {
        return None;
    }
    let mut next = [None; 3];
    let mut free = (0x48a..=0x48f).filter(|id| old.iter().flatten().all(|v| v.0 != *id));
    for (i, binding) in wanted.0.into_iter().enumerate() {
        if binding == (0, 0) {
            continue;
        }
        if let Some(slot) = old.iter().flatten().find(|(_, b)| *b == binding) {
            next[i] = Some(*slot);
            continue;
        }
        let id = free.next()?;
        if register(id, binding) {
            next[i] = Some((id, binding));
        } else if required[i] {
            for &(id, b) in next.iter().flatten() {
                if !old.contains(&Some((id, b))) {
                    release(id);
                }
            }
            return None;
        }
    }
    for &slot in old.iter().flatten() {
        if !next.contains(&Some(slot)) {
            release(slot.0)
        }
    }
    Some(next)
}
#[cfg(test)]
#[test]
fn resetting_screen_hotkeys_handles_swaps_and_rolls_back_a_conflict() {
    let defaults = ScreenKeys::default();
    let swapped = [
        Some((0x48a, defaults.0[1])),
        Some((0x48c, defaults.0[0])),
        Some((0x48e, defaults.0[2])),
    ];
    let result = assign_keys(
        swapped,
        defaults,
        [true; 3],
        |_, _| panic!("key already registered"),
        |_| panic!("key still used"),
    );
    assert_eq!(result, Some([swapped[1], swapped[0], swapped[2]]));
    let mut released = Vec::new();
    let changed = [Some((0x48a, (113, 0))), Some((0x48c, (115, 0))), None];
    assert!(assign_keys(
        changed,
        defaults,
        [true; 3],
        |_, key| key == defaults.0[0],
        |id| released.push(id)
    )
    .is_none());
    assert_eq!(released, [0x48b]);
    // If both defaults conflict, either key can be repaired independently.
    let one = assign_keys(
        [None; 3],
        defaults,
        [true, false, false],
        |_, key| key == defaults.0[0],
        |_| panic!(),
    )
    .unwrap();
    assert!(one[0].is_some() && one[1].is_none());
    let two = assign_keys(
        one,
        defaults,
        [false, true, false],
        |_, key| key == defaults.0[1],
        |_| panic!(),
    )
    .unwrap();
    assert_eq!(two[0], one[0]);
    assert!(two[1].is_some());
    let three = assign_keys(
        two,
        defaults,
        [false, false, true],
        |_, key| key == (115, 0),
        |_| panic!(),
    )
    .unwrap();
    assert_eq!(&three[..2], &two[..2]);
    assert_eq!(three[2].unwrap().1, (VK_F4, 0));
}

#[test]
#[ignore = "uses a private desktop and synthetic pins"]
fn f4_reopens_in_close_order_with_the_exact_pose() {
    use super::tests::receipt;
    use windows_sys::Win32::System::{StationsAndDesktops::*, Threading::GetCurrentThreadId};
    let name = format!("Mori-Recall-{}", draft::id().unwrap());
    let base = std::env::temp_dir().join(&name);
    unsafe {
        let old = GetThreadDesktop(GetCurrentThreadId());
        let desk = CreateDesktopW(wide(&name).as_ptr(), null(), null(), 0, GENERIC_ALL, null());
        assert!(!desk.is_null() && SetThreadDesktop(desk) != 0);
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(base.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            host.sync_screen_keys();
            let (shortcut, binding) = host.screen.keys.get()[2].unwrap();
            assert_eq!(binding, (VK_F4, 0));
            let recall = || {
                host.message(WM_HOTKEY, shortcut as usize, (VK_F4 as isize) << 16);
            };
            let dispatch_one = || {
                let mut msg: MSG = zeroed();
                assert_ne!(
                    PeekMessageW(&mut msg, host.hwnd, COMMAND, COMMAND, PM_REMOVE),
                    0
                );
                DispatchMessageW(&msg);
            };
            let shown = || {
                VIEWS.with_borrow(|v| {
                    v.iter()
                        .filter_map(|(&w, view)| match view {
                            Surface::Pin(p) => Some((p.hash.clone(), p.pose(w))),
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                })
            };
            let before = GetActiveWindow();
            let mut closed = vec![];
            for i in 0..3 {
                let png = history::encode(crate::todo::picture::Pixels(
                    88,
                    56,
                    vec![64 + i as u8 * 50, 45, 230, 255].repeat(88 * 56),
                ))
                .unwrap();
                let pin = host.fixture_pin(png);
                dispatch_one();
                receipt(host);
                SetWindowPos(
                    pin,
                    null_mut(),
                    64 + i * 122,
                    40 + i * 83,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                );
                VIEWS.with_borrow_mut(|v| {
                    let Some(Surface::Pin(p)) = v.get_mut(&pin) else {
                        panic!("no pin")
                    };
                    p.change(pin, 7, None);
                    p.change(pin, 8, None);
                    p.change(pin, 14, Some((120, 0, false)));
                    p.change(pin, 14, Some((-120, 0, true)));
                });
                closed.push(shown().pop().unwrap());
                assert_ne!(closed.last().unwrap().1.scale, 1.);
                assert_ne!(closed.last().unwrap().1.opacity, 255);
                SendMessageW(pin, WM_NCLBUTTONDBLCLK, HTCAPTION as usize, 0);
                while IsWindow(pin) != 0 {
                    dispatch_one();
                }
                receipt(host);
                assert!(shown().is_empty());
            }
            // Two physical shortcut messages can precede the first disk reply.
            recall();
            recall();
            receipt(host);
            assert_eq!(shown(), vec![closed[2].clone()]);
            receipt(host);
            assert_eq!(shown().len(), 2);
            assert!(shown().contains(&closed[1]));
            recall();
            receipt(host);
            assert!(closed.iter().all(|v| shown().contains(v)));
            assert_eq!(GetActiveWindow(), before);
            assert!(!host.app.borrow_mut().request_pin());
            host.screen.stop(host.hwnd);
        }
        CoUninitialize();
        SetThreadDesktop(old);
        CloseDesktop(desk);
    }
    std::fs::remove_dir_all(base).unwrap();
}
#[derive(Default)]
pub struct Screen {
    keys: Cell<AssignedKeys>,
    picker: Cell<HWND>,
    review: Cell<HWND>,
    root: PathBuf,
    previous: Cell<(HWND, u32)>,
    job: RefCell<Option<media::Job>>,
    pin_notice: RefCell<Option<pin::feedback::Feedback>>,
}
#[test]
fn capture_clears_previews_and_releases_a_lost_picker_without_stealing_the_next_session() {
    if super::tests::fresh_desktop_process() {
        return;
    }
    use windows_sys::Win32::System::StationsAndDesktops::*;
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    let name = format!("Mori-Surface-Recovery-{}", draft::id().unwrap());
    let root = std::env::temp_dir().join(&name);
    unsafe {
        let prior = GetThreadDesktop(GetCurrentThreadId());
        let desk = CreateDesktopW(wide(&name).as_ptr(), null(), null(), 0, GENERIC_ALL, null());
        assert!(!desk.is_null() && SetThreadDesktop(desk) != 0);
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let h = &*win.0;
            super::tests::receipt(h);
            let player = island::reader_panel(h);
            assert!(h.prepare_island_capture());
            assert_eq!(IsWindow(player), 0);
            assert!(!h.prepare_island_capture());
            let picture = || Image {
                size: Size { w: 80, h: 60 },
                at: Point::default(),
                bits: vec![215; 80 * 60 * 4],
            };
            h.edit_image(picture());
            let w = h.screen.picker.get();
            assert_ne!(IsWindow(w), 0);
            h.toggle_launcher();
            assert!(h.launcher.current().is_null());
            assert_ne!(DestroyWindow(w), 0);
            let mut msg: MSG = zeroed();
            assert_ne!(
                PeekMessageW(&mut msg, h.hwnd, RETIRED, RETIRED, PM_REMOVE),
                0
            );
            DispatchMessageW(&msg);
            assert!(!h.screen.active());
            h.toggle_launcher();
            let old = h.launcher.current();
            assert_ne!(IsWindow(old), 0);
            assert_ne!(DestroyWindow(old), 0);
            // A new shortcut may arrive ahead of the posted destruction.
            h.toggle_launcher();
            let new = h.launcher.current();
            assert!(!new.is_null() && new != old);
            h.message(launch::LOST, old as usize, launch::CLOSE);
            assert_eq!(h.launcher.current(), new);
            h.launcher.close(false);
            h.edit_image(picture());
            let next = h.screen.picker.get();
            assert_ne!(IsWindow(next), 0);
            h.screen.retired(w);
            assert_eq!(h.screen.picker.get(), next);
            h.screen.finish_picker(next);
        }
        CoUninitialize();
        SetThreadDesktop(prior);
        CloseDesktop(desk);
    }
    std::fs::remove_dir_all(root).unwrap();
}
impl Screen {
    pub(super) unsafe fn retired(&self, w: HWND) {
        if w.is_null() || IsWindow(w) != 0 {
            return;
        }
        let removed =
            VIEWS.with(|views| views.try_borrow_mut().ok().and_then(|mut v| v.remove(&w)));
        drop(removed);
        if self.picker.get() == w {
            self.picker.set(null_mut());
            self.previous.take();
        }
        if self.review.get() == w {
            self.review.set(null_mut());
            let picker = self.picker.get();
            if !picker.is_null() && IsWindow(picker) != 0 {
                capture_dialog(picker, false);
            }
        }
    }
    // A later Alt+Tab wins, even if a save or an OCR request finishes late.
    // Never reactivate a recycled handle or unminimize an old source.
    unsafe fn finish_picker(&self, w: HWND) {
        if self.picker.get() != w || w.is_null() {
            return;
        }
        self.picker.set(null_mut());
        let (old, pid) = self.previous.take();
        if pid != 0
            && old != w
            && GetForegroundWindow() == w
            && launch::target(old).1 == pid
            && IsWindowVisible(old) != 0
            && IsWindowEnabled(old) != 0
            && IsIconic(old) == 0
        {
            SetForegroundWindow(old);
        }
        DestroyWindow(w);
    }
    pub(super) fn new(root: PathBuf) -> Self {
        Self {
            root,
            ..Default::default()
        }
    }
    pub fn slot(&self, id: usize) -> Option<usize> {
        self.keys
            .get()
            .iter()
            .position(|entry| entry.is_some_and(|(i, _)| i as usize == id))
    }
    unsafe fn install(&self, w: HWND, keys: ScreenKeys, required: [bool; 3]) -> bool {
        let Some(next) = assign_keys(
            self.keys.get(),
            keys,
            required,
            |id, (key, mods)| {
                cfg!(test) || RegisterHotKey(w, id, MOD_NOREPEAT | mods as u32, key as u32) != 0
            },
            |id| {
                if !cfg!(test) {
                    UnregisterHotKey(w, id);
                }
            },
        ) else {
            return false;
        };
        self.keys.set(next);
        true
    }
    pub(super) fn clear_pin_notice(&self) {
        self.pin_notice.borrow_mut().take();
    }
    pub unsafe fn stop(&self, w: HWND) {
        self.clear_pin_notice();
        self.job.borrow_mut().take();
        self.close_review();
        for (id, _) in self.keys.replace([None; 3]).into_iter().flatten() {
            if !cfg!(test) {
                UnregisterHotKey(w, id);
            }
        }
        self.picker.set(null_mut());
        self.previous.take();
        let list = VIEWS.with_borrow(|v| v.keys().copied().collect::<Vec<_>>());
        for view in list {
            DestroyWindow(view);
        }
    }
    pub(super) unsafe fn close_review(&self) {
        let w = self.review.replace(null_mut());
        if !w.is_null() {
            DestroyWindow(w);
            capture_dialog(self.picker.get(), false);
        }
    }
    pub fn active(&self) -> bool {
        !self.picker.get().is_null() || !self.review.get().is_null()
    }
}
impl Host {
    #[cfg(test)]
    pub(super) unsafe fn fixture_pin(&self, png: Vec<u8>) -> HWND {
        open(
            self.hwnd,
            Surface::Pin(pin::Pinned::make(png).unwrap()),
            Point { x: 52, y: 60 },
        )
        .unwrap()
    }
    pub(super) fn pin_for_shelf(&self, w: HWND) -> Option<std::sync::Arc<Vec<u8>>> {
        VIEWS.with(|v| match v.try_borrow_mut().ok()?.get_mut(&w)? {
            Surface::Pin(pin) => pin.export_png(),
            _ => None,
        })
    }
    fn pin_id(&self, w: HWND) -> Option<String> {
        VIEWS.with_borrow(|v| match v.get(&w) {
            Some(Surface::Pin(p)) => Some(p.hash.clone()),
            _ => None,
        })
    }
    pub(super) unsafe fn pins_visible(&self, visible: bool) {
        let list = VIEWS.with_borrow(|v| {
            v.iter()
                .filter_map(|(&h, s)| matches!(s, Surface::Pin(_)).then_some(h))
                .collect::<Vec<_>>()
        });
        for h in list {
            ShowWindow(h, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
    }
    fn styled(&self, mut picker: crop::Picker) -> crop::Picker {
        let a = self.app.borrow();
        picker.editor.restore_styles(a.preferences.run.editor);
        picker.motion(a.motion);
        if !picker.editor.record_only && a.loaded && !a.switching {
            picker.editor.device = a.book.current.clone();
            picker.editor.todo = !self.quick_task.open();
            if let Some(hub) = a.transfers.as_ref().filter(|_| a.has_file_recipient()) {
                picker.recipient = Some(hub.recipient());
                let label = if a.book.current.is_empty() {
                    "手机"
                } else {
                    a.book.label()
                };
                picker.editor.send = Some(if a.peer.as_ref().is_some_and(|s| s.connected()) {
                    label.to_owned()
                } else {
                    format!("{label}（离线）")
                });
            }
        }
        picker
    }
    unsafe fn edit_image(&self, image: Image) {
        if self.screen.active() || self.screen.job.borrow().is_some() {
            return;
        }
        if let Some(w) = crop::Picker::from_long(image, None)
            .and_then(|p| open(self.hwnd, Surface::Pick(self.styled(p)), Point::default()))
        {
            self.screen.picker.set(w)
        } else {
            self.screen_error("这张图片暂时无法标注。")
        }
    }
    pub(super) unsafe fn history_picture(&self, image: history::Open) {
        if self.locked.get() {
            return;
        }
        use history::Use::*;
        let history::Open {
            action,
            png,
            decoded,
            hash,
            pose,
        } = image;
        match action {
            Pin | Restore | Reopen => {
                if action == Reopen {
                    if self.screen.active() || self.app.borrow().switching {
                        self.app.borrow_mut().remember_pin(hash, pose);
                        return;
                    }
                    if VIEWS.with_borrow(|views| {
                        views
                            .values()
                            .any(|v| matches!(v,Surface::Pin(existing) if existing.hash==hash))
                    }) {
                        return;
                    }
                }
                let at = Point {
                    x: pose.x,
                    y: pose.y,
                };
                // history::image verified these bytes off the UI thread.
                if pin::Pinned::placed(png, hash.clone(), Some(pose), action == Restore)
                    .and_then(|mut p| {
                        let at = if action == Pin {
                            p.fit_to_monitor(at)
                        } else {
                            at
                        };
                        open(self.hwnd, Surface::Pin(p), at)
                    })
                    .is_none()
                {
                    if action == Reopen {
                        self.app.borrow_mut().remember_pin(hash, pose);
                    }
                    self.app.borrow_mut().error = Some("未能恢复贴图。")
                }
            }
            Send(connection) => self
                .app
                .borrow_mut()
                .send_image(connection, std::sync::Arc::new(png)),
            Copy(guard) => {
                if !guard.latest() {
                    return;
                }
                let bitmap = if guard.current() {
                    decoded.as_ref().and_then(clip::Bitmap::from_pixels)
                } else {
                    None
                };
                if let Err(reason) = clip::publish_picture(self.hwnd, Some(&png), bitmap, Some(guard)) {
                    self.app.borrow_mut().error = Some(reason);
                } else {
                    let mut app = self.app.borrow_mut();
                    if app.images() && SetTimer(self.hwnd, FEEDBACK, 1400, None) != 0 {
                        app.shots.copied = Some(hash.clone());
                    }
                    if app
                        .photos
                        .viewer
                        .as_ref()
                        .is_some_and(|v| v.id == hash && v.pending_copy == Some(guard))
                    {
                        app.photos.viewer = None;
                        app.controls = Default::default();
                    }
                }
            }
            Edit | Ocr | Translate => {
                if let Some(crate::todo::picture::Pixels(w, h, bits)) = decoded {
                    let mut pt = zeroed();
                    GetCursorPos(&mut pt);
                    let img = Image {
                        bits,
                        size: Size {
                            w: w as i32,
                            h: h as i32,
                        },
                        at: Point { x: pt.x, y: pt.y },
                    };
                    if action == Edit {
                        self.edit_image(img)
                    } else {
                        self.open_review(img, action == Translate, null_mut(), Some(hash))
                    }
                } else {
                    self.app.borrow_mut().error = Some("图片无法读取。")
                }
            }
            Todo => {
                self.show_quick_todo(null_mut(), String::new(), Some(png));
            }
            Preview => {}
        }
    }
    pub(super) unsafe fn sync_screen_keys(&self) {
        let mut a = self.app.borrow_mut();
        if self.locked.get() || !a.loaded || a.busy {
            return;
        }
        if self
            .screen
            .install(self.hwnd, a.preferences.run.screen, [false; 3])
        {
            a.preferences.unavailable = self.screen.keys.get().map(|v| v.is_none());
        }
    }
    pub(super) unsafe fn restore_screen_keys(&self) {
        let mut a = self.app.borrow_mut();
        if self.locked.get() || !a.loaded || a.busy {
            return;
        }
        let keys = ScreenKeys::default();
        if self.screen.install(self.hwnd, keys, [true; 3]) {
            a.preferences.unavailable = [false; 3];
            a.request(Command::Preference(settings::Change::Screen(keys)));
        } else {
            a.error = Some("F1、F3 或 F4 已被占用，原快捷键已保留。");
        }
        drop(a);
        self.sync_screen_keys();
    }
    pub(super) unsafe fn record_key(&self, key: u16, mods: u16) -> bool {
        let mut app = self.app.borrow_mut();
        let Some(i) = app.preferences.recording else {
            return false;
        };
        if matches!(key, VK_CONTROL | VK_MENU | VK_SHIFT | VK_LWIN | VK_RWIN) {
            let preview = if mods & 8 == 0 { mods & 7 } else { 0 };
            if app.preferences.record_mods != preview {
                app.preferences.record_mods = preview;
                InvalidateRect(self.hwnd, null(), 0);
            }
            return true;
        }
        let mut keys = app.preferences.run.screen;
        keys.0[i] = (key, mods);
        app.preferences.record_mods = 0;
        let hint = if key == VK_ESCAPE
            || keys == app.preferences.run.screen && !app.preferences.unavailable[i]
        {
            None
        } else if mods & 8 != 0 {
            Some("不支持 Win 键，请重按")
        } else if let Some((other, _)) = keys
            .0
            .iter()
            .enumerate()
            .find(|(slot, v)| *slot != i && **v == (key, mods))
        {
            Some(
                [
                    "已用于截图，请重按",
                    "已用于贴图，请重按",
                    "已用于找回贴图，请重按",
                ][other],
            )
        } else if !keys.valid() {
            Some("请用 F1–F11、PrtSc 或 Ctrl / Alt 组合")
        } else if !self
            .screen
            .install(self.hwnd, keys, [i == 0, i == 1, i == 2])
        {
            Some("已被占用，请重按")
        } else {
            app.preferences.unavailable = self.screen.keys.get().map(|v| v.is_none());
            app.request(Command::Preference(settings::Change::Screen(keys)));
            None
        };
        app.preferences.record_hint = hint;
        if hint.is_none() {
            app.preferences.recording = None;
        }
        drop(app);
        InvalidateRect(self.hwnd, null(), 0);
        true
    }
    unsafe fn screen_error(&self, s: &'static str) {
        self.app.borrow_mut().error = Some(s);
        self.reveal(true);
        InvalidateRect(self.hwnd, null(), 0);
    }
    pub(super) unsafe fn recall_pin(&self) {
        if self.locked.get() || self.screen.active() || self.screen.job.borrow().is_some() {
            return;
        }
        let mut app = self.app.borrow_mut();
        if !app.loaded || app.switching {
            return;
        }
        let queued = app.request_pin();
        drop(app);
        self.screen.clear_pin_notice();
        if !queued {
            let mut pt = zeroed();
            GetCursorPos(&mut pt);
            self.screen
                .pin_notice
                .replace(pin::feedback::Feedback::at_cursor(
                    self.hwnd,
                    Point { x: pt.x, y: pt.y },
                    "没有可找回的贴图",
                ));
        }
    }
    pub(super) unsafe fn screen_action(&self, slot: usize) {
        self.screen.clear_pin_notice();
        if self.locked.get() || self.app.borrow().switching {
            return;
        }
        if !self.screen.review.get().is_null() {
            return;
        }
        if self.screen.finish_running() {
            return;
        }
        if self.screen.active() {
            if slot == 1 {
                self.surface_command(self.screen.picker.get(), 4)
            }
            return;
        }
        let mut changed = self.selection.dismiss_transient(self.hwnd);
        if !self.launcher.current().is_null() {
            self.launcher.close(true);
            changed = true;
        }
        if matches!(slot, 0 | 2 | 3) {
            changed |= self.prepare_island_capture();
            if changed {
                windows_sys::Win32::Graphics::Dwm::DwmFlush();
            }
            let origin = launch::target(GetForegroundWindow());
            if let Some(w) = crop::Picker::capture()
                .map(|p| p.for_action(slot))
                .and_then(|p| open(self.hwnd, Surface::Pick(self.styled(p)), Point::default()))
            {
                self.screen.previous.set(origin);
                self.screen.picker.set(w)
            } else {
                self.screen_error("无法截取当前桌面。")
            }
        } else {
            let mut pt = zeroed();
            GetCursorPos(&mut pt);
            let at = Point { x: pt.x, y: pt.y };
            let result = clip::pin_image().and_then(|data| {
                let bytes = match data {
                    photos::Raw::Png(bytes) => bytes,
                    photos::Raw::Dib(bytes) => photos::dib(&bytes).ok_or("无法读取剪贴板图片")?,
                };
                let mut p = pin::Pinned::make(bytes).ok_or("图片格式不支持或尺寸过大")?;
                let pos = p.fit_to_monitor(at);
                open(self.hwnd, Surface::Pin(p), pos).ok_or("贴图暂时不可用，请重试")
            });
            if let Err(text) = result {
                self.screen
                    .pin_notice
                    .replace(pin::feedback::Feedback::at_cursor(self.hwnd, at, text));
            }
        }
    }
    unsafe fn quick_capture(&self, w: HWND, send: bool) {
        let picked = VIEWS.with_borrow_mut(|views| {
            let Surface::Pick(p) = views.get_mut(&w)? else {
                return None;
            };
            if send && p.editor.send.is_none() || !send && !p.editor.todo || p.modal {
                return None;
            }
            let image = p.pixels()?;
            Some((p.editor.device.clone(), p.recipient.clone(), image))
        });
        let Some((device, recipient, image)) = picked else {
            return;
        };
        let mut app = self.app.borrow_mut();
        if app.switching || !app.loaded || app.book.current != device || self.locked.get() {
            drop(app);
            self.capture_problem(w, "工作区已切换，请重新截图。");
            return;
        }
        if send && !recipient.as_ref().is_some_and(|r| r.matches(&app)) {
            drop(app);
            self.capture_problem(w, "手机连接已变化，截图未发送。");
            return;
        }
        let Some(png) = image.png().filter(|v| v.len() <= photos::MAX) else {
            drop(app);
            self.capture_problem(w, "图片过大，请缩小选区。");
            return;
        };
        if send {
            let value = std::sync::Arc::new(png);
            let result = app
                .transfers
                .as_ref()
                .ok_or("手机连接已变化，请重新选择。")
                .and_then(|h| h.enqueue_png(value.clone()));
            match result {
                Ok(()) => {
                    app.shot(history::Op::Add(value, None));
                    drop(app);
                    self.screen.finish_picker(w);
                }
                Err(reason) => {
                    drop(app);
                    self.capture_problem(w, reason);
                }
            }
        } else {
            drop(app);
            self.show_quick_todo(w, String::new(), Some(png));
        }
    }
    pub(super) unsafe fn capture_problem(&self, w: HWND, reason: &'static str) {
        if w.is_null() || self.screen.picker.get() != w {
            self.app.borrow_mut().error = Some(reason);
            return;
        }
        VIEWS.with_borrow_mut(|views| {
            if let Some(Surface::Pick(p)) = views.get_mut(&w) {
                p.problem(w, reason)
            }
        });
        InvalidateRect(w, null(), 0);
    }
    pub(super) unsafe fn finish_quick_capture(&self, w: HWND, saved: bool) {
        if !w.is_null() && self.screen.review.get() == w {
            capture_dialog(w, false);
            if saved {
                VIEWS.with_borrow_mut(|views| {
                    if let Some(Surface::Read(r)) = views.get_mut(&w) {
                        r.todo_saved(w);
                    }
                });
            }
            if !self.locked.get() {
                SetForegroundWindow(w);
            }
            return;
        }
        if w.is_null() || self.screen.picker.get() != w {
            return;
        }
        if saved {
            self.screen.finish_picker(w);
        } else {
            capture_dialog(w, false);
            if !self.locked.get() {
                SetForegroundWindow(w);
            }
        }
    }
    pub(super) unsafe fn pin_hint(&self, w: HWND, text: &'static str, error: bool) {
        if self.locked.get() {
            return;
        }
        VIEWS.with_borrow_mut(|views| {
            if let Some(Surface::Pin(pin)) = views.get_mut(&w) {
                pin.hint(w, text, error)
            }
        })
    }
    unsafe fn save_surface(&self, w: HWND, picking: bool) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let epoch = self.privacy.load(Ordering::Acquire);
        let pin = if picking { None } else { self.pin_id(w) };
        if !picking
            && VIEWS
                .with_borrow(|v| matches!(v.get(&w),Some(Surface::Pin(p)) if p.saving.is_some()))
        {
            self.pin_hint(w, "正在保存…", false);
            return;
        }
        if picking {
            capture_dialog(w, true);
        }
        let session = self.app.borrow().recent_saves.clone();
        let target =
            save_copy::choose(w, &self.profile_base, &history::export_name(planner::now()));
        if self.locked.get() || IsWindow(w) == 0 {
            return;
        }
        if picking {
            if self.screen.picker.get() != w {
                return;
            }
            capture_dialog(w, false);
        } else if pin.is_none() || self.pin_id(w) != pin {
            return;
        }
        if self.privacy.load(Ordering::Acquire) != epoch {
            return;
        }
        let path = match target {
            Ok(Some(value)) => value.offer_to(&session),
            Ok(None) => return,
            Err(msg) => {
                if picking {
                    self.capture_problem(w, msg)
                } else {
                    self.pin_hint(w, msg, true)
                }
                return;
            }
        };
        if !path
            .path()
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        {
            if picking {
                self.capture_problem(w, "请选择 PNG 格式。");
            } else {
                self.pin_hint(w, "请选择 PNG 格式。", true);
            }
            return;
        }
        let cookie = NEXT.fetch_add(1, Ordering::Relaxed);
        let Some(image) = VIEWS.with_borrow_mut(|v| match v.get_mut(&w)? {
            Surface::Pick(p) if picking => {
                let image = p.pixels()?;
                p.saving = Some(cookie);
                Some(history::ExportImage::Capture(crate::todo::picture::Pixels(
                    image.size.w as u32,
                    image.size.h as u32,
                    image.bits,
                )))
            }
            Surface::Pin(p) if !picking && p.saving.is_none() => {
                let data = p.prepare_save()?;
                p.saving = Some(cookie);
                Some(data)
            }
            _ => None,
        }) else {
            if picking {
                self.capture_problem(w, "请重新选择截图范围。")
            } else {
                self.pin_hint(w, "无法准备贴图，请重试。", true)
            }
            return;
        };
        let queued = self.app.borrow().save_capture(history::Export {
            id: cookie,
            path,
            image,
            guard: self.privacy.clone(),
            epoch,
        });
        if !queued {
            self.finish_capture_save(cookie, Some("暂时无法保存，请重试。"));
        }
    }
    pub(super) unsafe fn finish_capture_save(&self, id: u64, error: Option<&'static str>) {
        if self.locked.get() {
            return;
        }
        let pin = VIEWS.with_borrow_mut(|views| {
            views.iter_mut().find_map(|(&window, view)| match view {
                Surface::Pin(p) if p.saving == Some(id) => {
                    p.saving = None;
                    Some(window)
                }
                _ => None,
            })
        });
        if let Some(window) = pin {
            self.pin_hint(window, error.unwrap_or("已保存"), error.is_some());
            return;
        }
        let w = self.screen.picker.get();
        if w.is_null() {
            return;
        }
        let current = VIEWS.with_borrow_mut(|v| {
            let Some(Surface::Pick(p)) = v.get_mut(&w) else {
                return false;
            };
            if p.saving != Some(id) {
                return false;
            }
            p.saving = None;
            true
        });
        if current {
            if let Some(e) = error {
                self.capture_problem(w, e);
            } else {
                self.screen.finish_picker(w);
            }
        }
    }
    pub(super) unsafe fn surface_command(&self, w: HWND, mut id: usize) {
        if self.locked.get() || w.is_null() || !VIEWS.with_borrow(|v| v.contains_key(&w)) {
            return;
        }
        if self.screen.review.get() == w {
            self.review_command(w, id);
            return;
        }
        let picking = self.screen.picker.get() == w;
        if picking && (!self.screen.review.get().is_null() ||
            id!=10 && VIEWS.with_borrow(|v|matches!(v.get(&w), Some(Surface::Pick(p)) if p.modal||p.saving.is_some()))) {
            return;
        }
        if picking && matches!(id,1..=5|10|11|15|23|24|30..=32) {
            let styles = VIEWS.with_borrow(|views| match views.get(&w) {
                Some(Surface::Pick(p)) if !p.editor.record_only => Some(p.editor.styles),
                _ => None,
            });
            if let Some(next) = styles {
                let mut app = self.app.borrow_mut();
                let before = app.preferences.run.editor;
                if before != next && !app.switching {
                    app.shot(history::Op::Editor(Box::new((before, next))));
                }
            }
        }
        if picking && matches!(id, 23 | 24) {
            self.quick_capture(w, id == 23);
            return;
        }
        if picking && id == 18 {
            let text = VIEWS.with_borrow_mut(|v| match v.get_mut(&w) {
                Some(Surface::Pick(p)) => p.loupe.take(),
                _ => None,
            });
            if let Some(text) = text {
                let note = if clip::copy(self.hwnd, &text) {
                    format!("已复制 {text}")
                } else {
                    "复制失败，请按 C 重试".to_owned()
                };
                VIEWS.with_borrow_mut(|v| {
                    if let Some(Surface::Pick(p)) = v.get_mut(&w) {
                        p.loupe.copied(w, Some(note));
                    }
                });
            }
            return;
        }
        if picking && (15..=17).contains(&id) {
            let result = VIEWS.with_borrow_mut(|views| match views.get_mut(&w) {
                Some(Surface::Pick(p)) => p.qr_action(w, id, &self.privacy),
                _ => None,
            });
            if let Some((epoch, text)) = result {
                if self.locked.get()
                    || self.privacy.load(std::sync::atomic::Ordering::Acquire) != epoch
                {
                    return;
                }
                let ok = if id == 16 {
                    clip::copy_guarded(self.hwnd, &text, true)
                } else {
                    link::web(&text).is_some_and(|url| launch(w, url, false))
                };
                if self.screen.picker.get() != w || self.locked.get() {
                    return;
                }
                if ok {
                    self.screen.finish_picker(w);
                } else {
                    VIEWS.with_borrow_mut(|views| {
                        if let Some(Surface::Pick(p)) = views.get_mut(&w) {
                            p.qr_failed(w, id);
                        }
                    });
                }
            }
            return;
        }
        if picking && (30..=32).contains(&id) {
            self.start_media(w, id);
            return;
        }
        if id == 20 && !picking {
            // TrackPopupMenu runs a nested message loop: both the phone
            // connection and the image can change while it is open.
            let Some(hash) = self.pin_id(w) else { return };
            let recipient = self.app.borrow().image_recipient();
            let epoch = self.privacy.load(std::sync::atomic::Ordering::Acquire);
            let reset = VIEWS.with_borrow(|views| match views.get(&w) {
                Some(Surface::Pin(p)) => p.reset_label(),
                _ => None,
            });
            id = pin::menu(w, recipient.as_ref().map_or("", |v| v.1.as_str()), reset);
            if id == 0
                || self.locked.get()
                || IsWindow(w) == 0
                || epoch != self.privacy.load(std::sync::atomic::Ordering::Acquire)
                || self.pin_id(w).as_ref() != Some(&hash)
            {
                return;
            }
            if id == 4 {
                let Some((connection, _)) = recipient else {
                    return;
                };
                let png = VIEWS.with_borrow_mut(|views| match views.get_mut(&w) {
                    Some(Surface::Pin(p)) => p.export_png(),
                    _ => None,
                });
                if let Some(png) = png {
                    let result = self.app.borrow().enqueue_image(connection, png);
                    match result {
                        Ok(()) => self.pin_hint(w, "已加入发送队列", false),
                        Err(reason) => self.pin_hint(w, reason, true),
                    }
                } else {
                    self.pin_hint(w, "无法准备贴图，请重试。", true);
                }
                return;
            }
        }
        if id == 3 {
            self.save_surface(w, picking);
            return;
        }
        if matches!(id, 6..=8 | 12 | 13) {
            VIEWS.with_borrow_mut(|v| {
                if let Some(Surface::Pin(p)) = v.get_mut(&w) {
                    p.change(w, id as i32, None)
                }
            });
            return;
        }
        if matches!(id, 21 | 22) && !picking {
            if id == 22 {
                if let Some(hash) = self.pin_id(w) {
                    self.app.borrow_mut().forget_closed_pin(&hash);
                }
            }
            if id == 22 && self.app.borrow().shots.hidden {
                self.app.borrow_mut().shots.hidden = false;
                self.pins_visible(true)
            }
            let op = VIEWS.with_borrow_mut(|v| match v.get_mut(&w) {
                Some(Surface::Pin(pin)) => {
                    let pose = pin.pose(w);
                    // Do not read/decrypt the entire index again on a normal restore.
                    if id == 22 && pin.restored.take() == Some(pose) {
                        None
                    } else if !pin.known {
                        pin.known = true;
                        Some(history::Op::Add(pin.png.clone(), Some(pose)))
                    } else {
                        Some(history::Op::Position(pin.hash.clone(), Some(pose)))
                    }
                }
                _ => None,
            });
            if let Some(op) = op {
                self.app.borrow_mut().shot(op)
            }
            return;
        }
        if id == 10 {
            if !picking {
                let closed = VIEWS.with_borrow(|v| match v.get(&w)? {
                    Surface::Pin(pin) => Some((
                        pin.hash.clone(),
                        pin.pose(w),
                        (!pin.known).then(|| pin.png.clone()),
                    )),
                    _ => None,
                });
                if let Some((hash, pose, png)) = closed {
                    let mut app = self.app.borrow_mut();
                    app.remember_pin(hash.clone(), pose);
                    app.shot(if let Some(png) = png {
                        history::Op::Add(png, None)
                    } else {
                        history::Op::Position(hash, None)
                    });
                }
            }
            if picking {
                self.screen.finish_picker(w)
            } else {
                DestroyWindow(w);
            }
            return;
        }
        if id == 5 || picking && matches!(id, 2 | 11) {
            if !picking && (self.screen.active() || self.screen.job.borrow().is_some()) {
                self.pin_hint(w, "请先结束当前截图或录制", true);
                return;
            }
            let selected = VIEWS.with_borrow_mut(|v| match v.get_mut(&w) {
                Some(Surface::Pick(p)) => p.pixels(),
                Some(Surface::Pin(p)) => {
                    let mut bounds = zeroed();
                    GetWindowRect(w, &mut bounds);
                    p.oriented_pixels(Point {
                        x: bounds.left + 12,
                        y: bounds.top + 12,
                    })
                }
                _ => None,
            });
            let Some(img) = selected else {
                if !picking {
                    self.pin_hint(w, "暂时无法标注这张贴图", true);
                }
                return;
            };
            if id == 5 {
                if picking {
                    self.screen.picker.set(null_mut());
                    DestroyWindow(w);
                }
                self.edit_image(img)
            } else {
                self.open_review(
                    img,
                    id == 11,
                    if picking { w } else { null_mut() },
                    self.pin_id(w),
                );
            }
            return;
        }
        if id == 1 && !picking {
            let guard = clip::Write::begin();
            let prepared = VIEWS.with_borrow_mut(|v| match v.get_mut(&w) {
                Some(Surface::Pin(p)) => p.prepare_copy(),
                _ => None,
            });
            let result = prepared.ok_or("暂时无法复制贴图。").and_then(|(bytes, dib)| {
                clip::publish_picture(self.hwnd, Some(&bytes), dib, Some(guard))
            });
            match result {
                Ok(()) => self.pin_hint(w, "已复制", false),
                Err(reason) => self.pin_hint(w, reason, true),
            }
            return;
        }
        if !picking || !matches!(id, 1 | 4) {
            return;
        }
        let guard = (id == 1).then(clip::Write::begin);
        let Some(img) = VIEWS.with_borrow_mut(|v| match v.get_mut(&w) {
            Some(Surface::Pick(p)) => p.pixels(),
            _ => None,
        }) else {
            return;
        };
        let at = img.at;
        let result = if id == 1 {
            let dib = clip::Bitmap::new(img.size.w as u32, img.size.h as u32, &img.bits);
            let copied = clip::publish_picture(self.hwnd, None, dib, guard);
            if copied.is_ok() {
                self.app.borrow_mut().shot(history::Op::Pixels(
                    img.size.w as u32,
                    img.size.h as u32,
                    img.bits,
                ));
            }
            copied
        } else {
            img.png()
                .and_then(|b| pin::Pinned::make(b))
                .and_then(|p| open(self.hwnd, Surface::Pin(p), at))
                .map(|_| ())
                .ok_or("无法贴图，请缩小选区。")
        };
        match result {
            Ok(()) => self.screen.finish_picker(w),
            Err(reason) if !self.locked.get() => self.capture_problem(w, reason),
            Err(_) => {}
        }
    }
}
