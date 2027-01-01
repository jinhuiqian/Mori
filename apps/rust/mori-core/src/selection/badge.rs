//! Nonactivating selection badge. Hover only changes the eyes.
mod paint;
use super::{mori_selection_position, Area, Position};
use paint::Scene;
use std::{
    cell::RefCell,
    collections::HashMap,
    panic::{catch_unwind, AssertUnwindSafe},
    ptr::{null, null_mut},
    rc::Rc,
    sync::OnceLock,
    time::Instant,
};
use windows_sys::{
    w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Controls::WM_MOUSELEAVE,
            HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
            Input::KeyboardAndMouse::*,
            WindowsAndMessaging::*,
        },
    },
};

const FRAME: usize = 1;

const CLASS: *const u16 = w!("MoriSelectionBadge");
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadgeEvent {
    Translate,
    ConfirmClipboard,
    Dismiss,
}
type Callback = fn(u32, BadgeEvent);
thread_local! {
    // A window only exists on the dispatch thread that owns its hook.
    static WINDOWS:RefCell<HashMap<isize,Rc<RefCell<Window>>>>=RefCell::new(HashMap::new());
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Target {
    #[default]
    None,
    Eyes,
    Confirm,
    Cancel,
}
#[derive(Default)]
struct Pointer {
    hover: Target,
    pressed: Target,
}
impl Pointer {
    fn update(&mut self, msg: u32, hit: Target) -> Option<BadgeEvent> {
        if self.hover != hit {
            self.pressed = Target::None;
            self.hover = hit;
        }
        if msg == WM_LBUTTONDOWN {
            self.pressed = hit;
        }
        if msg == WM_LBUTTONUP && std::mem::take(&mut self.pressed) == hit {
            return match hit {
                Target::Eyes => Some(BadgeEvent::Translate),
                Target::Confirm => Some(BadgeEvent::ConfirmClipboard),
                Target::Cancel => Some(BadgeEvent::Dismiss),
                Target::None => None,
            };
        }
        None
    }
}
#[derive(Clone, Copy)]
enum Ease {
    Linear,
    Cubic,
    Spring,
}
struct Tween {
    from: f32,
    to: f32,
    start: Instant,
    ms: f32,
    ease: Ease,
}

impl Tween {
    fn new(from: f32, to: f32, ms: i32, ease: Ease, now: Instant) -> Self {
        Self {
            from,
            to,
            start: now,
            ms: ms as f32,
            ease,
        }
    }
    fn sample(&self, now: Instant) -> (f32, bool) {
        let elapsed = now.saturating_duration_since(self.start).as_secs_f32() * 1000.0;
        if elapsed >= self.ms {
            return (self.to, false);
        }
        let p = elapsed / self.ms;
        let r = 1.0 - p;
        let t = match self.ease {
            Ease::Linear => p,
            Ease::Cubic => 1.0 - r * r * r,
            Ease::Spring => 1.0 - r * r * r + 0.34 * r * (r * std::f32::consts::PI).sin(),
        };
        (self.from + (self.to - self.from) * t, true)
    }
}

struct Presentation {
    scene: Scene,
    origin: Position,
    parked: Option<(i32, i32)>,
    pointer: Pointer,
    tracking: bool,
    motion: bool,
    scale: Tween,
    opacity: Tween,
    fade: Option<Tween>,
}
struct Window {
    hwnd: HWND,
    callback: Callback,
    ticket: u32,
    visible: Option<Presentation>,
    idle_id: usize,
    waiting: bool,
}
impl Window {
    fn idle(&mut self, away: bool) {
        unsafe {
            if self.waiting {
                KillTimer(self.hwnd, self.idle_id);
            }
            self.waiting = false;
            if away {
                self.idle_id = self.idle_id.wrapping_add(1).max(FRAME + 1);
                self.waiting = SetTimer(self.hwnd, self.idle_id, 6000, None) != 0;
            }
        }
    }
    fn hide(&mut self) {
        self.idle(false);
        unsafe {
            KillTimer(self.hwnd, FRAME);
            ShowWindow(self.hwnd, SW_HIDE);
        }
        self.visible = None;
    }
    fn show(&mut self, ticket: u32, cursor: POINT, motion: bool, confirm: bool) -> Option<()> {
        self.hide();
        let (dpi, area) = monitor(cursor)?;
        let scene = Scene::new(dpi, confirm)?;
        let (w, h) = scene.size();
        let origin =
            mori_selection_position(0, area, cursor.x as f64 / dpi, cursor.y as f64 / dpi, w, h);
        let now = Instant::now();
        self.ticket = ticket;
        self.visible = Some(Presentation {
            scene,
            origin,
            parked: unsafe {
                let mut p: POINT = std::mem::zeroed();
                (GetCursorPos(&mut p) != 0).then_some((p.x, p.y))
            },
            pointer: Pointer::default(),
            tracking: false,
            motion: motion && !confirm,
            scale: Tween::new(
                0.72,
                1.,
                if motion && !confirm { 140 } else { 0 },
                Ease::Spring,
                now,
            ),
            opacity: Tween::new(
                0.,
                1.,
                if motion && !confirm { 105 } else { 0 },
                Ease::Linear,
                now,
            ),
            fade: None,
        });
        if !self.paint(now)
            || unsafe {
                SetWindowPos(
                    self.hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOMOVE | SWP_SHOWWINDOW,
                )
            } == 0
        {
            self.hide();
            return None;
        }
        self.idle(true);
        Some(())
    }
    fn paint(&mut self, now: Instant) -> bool {
        let Some(v) = self.visible.as_mut() else {
            return false;
        };
        let (zoom, scale) = v.scale.sample(now);
        let (alpha, opening) = v.opacity.sample(now);
        let (visibility, fading) = v.fade.as_ref().map_or((1., false), |fade| fade.sample(now));
        if !v.scene.render(v.pointer.hover, zoom, alpha)
            || !v.scene.present(
                self.hwnd,
                v.origin.x,
                v.origin.y,
                (visibility * 255.).round() as u8,
            )
        {
            return false;
        }
        unsafe {
            if scale || opening || fading {
                SetTimer(self.hwnd, FRAME, 10, None);
            } else {
                KillTimer(self.hwnd, FRAME);
            }
        }
        true
    }
    fn dismiss(&mut self) -> Option<BadgeEvent> {
        self.hide();
        Some(BadgeEvent::Dismiss)
    }
    fn disappear(&mut self) -> Option<BadgeEvent> {
        self.idle(false);
        let v = self.visible.as_mut()?;
        if !v.motion {
            return self.dismiss();
        }
        let now = Instant::now();
        v.fade = Some(Tween::new(1., 0., 150, Ease::Cubic, now));
        v.scale = Tween::new(v.scale.sample(now).0, 0.86, 150, Ease::Cubic, now);
        self.tick()
    }
    fn tick(&mut self) -> Option<BadgeEvent> {
        let now = Instant::now();
        if self
            .visible
            .as_ref()?
            .fade
            .as_ref()
            .is_some_and(|f| !f.sample(now).1)
            || !self.paint(now)
        {
            return self.dismiss();
        }
        None
    }
    fn mouse(&mut self, msg: u32, lp: LPARAM) -> Option<BadgeEvent> {
        let v = self.visible.as_mut()?;
        if v.fade.is_some() {
            return None;
        }
        let now = Instant::now();
        let px = lp as i16 as i32;
        let py = (lp >> 16) as i16 as i32;
        // Ignore a synthetic mouse move generated by showing the badge
        // under a stationary pointer. It must still time out normally.
        if let Some((x, y)) = v.parked {
            let sx = (v.origin.x * v.scene.dpi).round() as i32 + px;
            let sy = (v.origin.y * v.scene.dpi).round() as i32 + py;
            if msg == WM_MOUSEMOVE && sx.abs_diff(x) < 2 && sy.abs_diff(y) < 2 {
                return None;
            }
            v.parked = None;
        }
        let dpi = v.scene.dpi as f32;
        let hit = if msg == WM_MOUSELEAVE {
            v.tracking = false;
            Target::None
        } else {
            if !v.tracking {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: self.hwnd,
                    dwHoverTime: 0,
                };
                v.tracking = unsafe { TrackMouseEvent(&mut track) } != 0;
                if !v.tracking {
                    return self.dismiss();
                }
            }
            v.scene
                .hit(px as f32 / dpi, py as f32 / dpi, v.scale.sample(now).0)
        };
        if msg == WM_MOUSEMOVE {
            unsafe {
                SetCursor(LoadCursorW(
                    null_mut(),
                    if hit == Target::None {
                        IDC_ARROW
                    } else {
                        IDC_HAND
                    },
                ));
            }
        }
        let changed = v.pointer.hover != hit;
        let event = v.pointer.update(msg, hit);
        if changed {
            if v.motion {
                let (target, ms) = if hit == Target::Eyes {
                    (1.09, 105)
                } else {
                    (1., 115)
                };
                v.scale = Tween::new(v.scale.sample(now).0, target, ms, Ease::Cubic, now);
            }
            self.idle(hit == Target::None);
            if !self.paint(now) {
                return self.dismiss();
            }
        }
        event
    }
}
pub(super) fn monitor(cursor: POINT) -> Option<(f64, Area)> {
    unsafe {
        let monitor = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..std::mem::zeroed()
        };
        if monitor.is_null() || GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
        let (mut dx, mut dy) = (0, 0);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy) != 0
            || dx != dy
            || !(48..=768).contains(&dx)
        {
            return None;
        }
        let dpi = dx as f64 / 96.0;
        let work = info.rcWork;
        Some((
            dpi,
            Area {
                left: work.left as f64 / dpi,
                top: work.top as f64 / dpi,
                right: work.right as f64 / dpi,
                bottom: work.bottom as f64 / dpi,
            },
        ))
    }
}

fn with_window<T>(hwnd: HWND, job: impl FnOnce(&mut Window) -> T) -> Option<T> {
    let owner = WINDOWS.with(|map| map.try_borrow().ok()?.get(&(hwnd as isize)).cloned())?;
    let mut window = owner.try_borrow_mut().ok()?;
    Some(job(&mut window))
}

fn dispatch(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    match msg {
        WM_MOUSEACTIVATE => Some(MA_NOACTIVATE as LRESULT),
        WM_NCHITTEST => Some(HTCLIENT as LRESULT),
        WM_ERASEBKGND => Some(1),
        WM_PAINT => {
            unsafe {
                ValidateRect(hwnd, null());
            }
            Some(0)
        }
        WM_PRINTCLIENT if wp != 0 => {
            with_window(hwnd, |s| {
                if let Some(v) = &s.visible {
                    let image = v.scene.image();
                    unsafe {
                        BitBlt(wp as HDC, 0, 0, image.w, image.h, image.dc, 0, 0, SRCCOPY);
                    }
                }
            });
            Some(0)
        }
        WM_NCDESTROY => {
            WINDOWS.with(|map| {
                if let Ok(mut map) = map.try_borrow_mut() {
                    map.remove(&(hwnd as isize));
                }
            });
            None
        }
        WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_TIMER | WM_CLOSE => {
            let signal = with_window(hwnd, |s| {
                let event = match msg {
                    WM_TIMER if wp == FRAME => s.tick(),
                    WM_TIMER if wp == s.idle_id && s.waiting => s.disappear(),
                    WM_TIMER => None,
                    WM_CLOSE => s.dismiss(),
                    _ => s.mouse(msg, lp),
                }?;
                Some((s.callback, s.ticket, event))
            })
            .flatten();
            if let Some((callback, ticket, event)) = signal {
                callback(ticket, event);
            }
            Some(0)
        }
        _ => None,
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    catch_unwind(AssertUnwindSafe(|| dispatch(hwnd, msg, wp, lp)))
        .ok()
        .flatten()
        .unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, wp, lp) })
}
pub fn create_badge(callback: Callback) -> isize {
    catch_unwind(AssertUnwindSafe(|| unsafe {
        static REGISTERED: OnceLock<bool> = OnceLock::new();
        let instance = GetModuleHandleW(null());
        if instance.is_null()
            || !*REGISTERED.get_or_init(|| {
                let wc = WNDCLASSW {
                    hInstance: instance,
                    lpszClassName: CLASS,
                    lpfnWndProc: Some(procedure),
                    hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                    ..std::mem::zeroed()
                };
                RegisterClassW(&wc) != 0
            })
        {
            return 0;
        }
        let hwnd = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            CLASS,
            w!("Mori"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if hwnd.is_null() {
            return 0;
        }
        let state = Window {
            hwnd,
            callback,
            ticket: 0,
            visible: None,
            idle_id: FRAME,
            waiting: false,
        };
        WINDOWS.with(|map| {
            map.borrow_mut()
                .insert(hwnd as isize, Rc::new(RefCell::new(state)))
        });
        hwnd as isize
    }))
    .unwrap_or(0)
}
pub fn show_badge(
    handle: isize,
    ticket: u32,
    x: i32,
    y: i32,
    motion: bool,
    confirm_clipboard: bool,
) -> bool {
    with_window(handle as HWND, |s| {
        s.show(ticket, POINT { x, y }, motion, confirm_clipboard)
    })
    .flatten()
    .is_some()
}
pub fn dismiss_badge(handle: isize) {
    let hwnd = handle as HWND;
    if with_window(hwnd, Window::hide).is_some() {
        unsafe {
            DestroyWindow(hwnd);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entrance_and_hover_continue_from_the_current_frame() {
        use std::time::Duration;
        let now = Instant::now();
        let entrance = Tween::new(0.72, 1.0, 140, Ease::Spring, now);
        let handoff = now + Duration::from_millis(43);
        let (value, moving) = entrance.sample(handoff);
        assert!(moving);
        let hover = Tween::new(value, 1.09, 105, Ease::Cubic, handoff);
        assert_eq!(hover.sample(handoff).0, value);
        assert_eq!(
            hover.sample(handoff + Duration::from_millis(106)),
            (1.09, false)
        );
    }

    #[test]
    fn hovering_cannot_add_actions_or_invoke_without_a_complete_click() {
        let mut pointer = Pointer::default();
        let mut scene = Scene::new(1.5, false).unwrap();
        assert_eq!(scene.hit(26., 26., 1.), Target::Eyes);
        assert_eq!(scene.hit(2., 26., 1.), Target::None);
        assert!(scene.render(Target::None, 1., 1.));
        scene.image().save_fixture("translate-idle");
        for _ in 0..16 {
            assert_eq!(pointer.update(WM_MOUSEMOVE, Target::Eyes), None);
        }
        assert!(scene.render(pointer.hover, 1.09, 1.));
        scene.image().save_fixture("translate-hover");
        assert_eq!((scene.image().w, scene.image().h), (78, 78));
        assert_eq!(pointer.update(WM_LBUTTONUP, Target::Eyes), None);
        pointer.update(WM_LBUTTONDOWN, Target::Eyes);
        pointer.update(WM_MOUSELEAVE, Target::None);
        assert_eq!(pointer.update(WM_LBUTTONUP, Target::Eyes), None);
        pointer.update(WM_LBUTTONDOWN, Target::Eyes);
        assert_eq!(
            pointer.update(WM_LBUTTONUP, Target::Eyes),
            Some(BadgeEvent::Translate)
        );
        assert_eq!(pointer.update(WM_LBUTTONUP, Target::Eyes), None);
    }
    #[test]
    fn clipboard_permission_is_separate_and_requires_explicit_confirmation() {
        use windows::Win32::System::Com::{
            CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
        };
        let ok = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
        {
            let mut scene = Scene::new(1.5, true).unwrap();
            assert!(scene.render(Target::None, 1., 1.));
            scene.image().save_fixture("translate-confirm");
            let cancel = scene.hit(59., 53., 1.);
            let allow = scene.hit(179., 53., 1.);
            assert_eq!(cancel, Target::Cancel);
            assert_eq!(allow, Target::Confirm);
            assert_eq!(scene.hit(26., 26., 1.), Target::None);
            let mut pointer = Pointer::default();
            pointer.update(WM_LBUTTONDOWN, cancel);
            assert_eq!(pointer.update(WM_LBUTTONUP, allow), None);
            pointer.update(WM_LBUTTONDOWN, allow);
            assert_eq!(
                pointer.update(WM_LBUTTONUP, allow),
                Some(BadgeEvent::ConfirmClipboard)
            );
        }
        if ok {
            unsafe { CoUninitialize() };
        }
    }
}
