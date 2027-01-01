//! A transient taskbar child. Shell discovery never runs on the input
//! thread. The child only posts a ticket, never a title or profile ID.
use super::*;
use crate::mori_island::reminder::{self, Hit};
use std::{sync::mpsc, time::Duration};

pub(super) const ADVANCE: u32 = WM_APP + 0x623;
pub(super) const CLICK: u32 = WM_APP + 0x620;
pub(super) const TICK: usize = 0x621;
const CLASS_NAME: &str = "Mori.Native.Due";
#[derive(Clone, Copy)]
pub(super) enum Space {
    // A standalone reminder can still operate without the media source.
    Independent,
    Shared(Option<Slot>),
    InUse,
}
#[derive(Clone, Copy)]
pub(super) struct Slot {
    pub(super) bar: usize,
    pub(super) left: i32,
    pub(super) top: i32,
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) dpi: u32,
}
unsafe fn shell_edge(bar: HWND, tray: i32, bounds: RECT) -> Option<i32> {
    use windows::{
        core::VARIANT,
        Win32::{
            System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
            UI::Accessibility::*,
        },
    };
    let api: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
    let taskbar = api
        .ElementFromHandle(windows::Win32::Foundation::HWND(bar))
        .ok()?;
    let cond = api
        .CreatePropertyCondition(
            UIA_ClassNamePropertyId,
            &VARIANT::from("Taskbar.TaskbarFrameAutomationPeer"),
        )
        .ok()?;
    let root = taskbar.FindFirst(TreeScope_Descendants, &cond).ok()?;
    let cache = api.CreateCacheRequest().ok()?;
    cache.AddProperty(UIA_BoundingRectanglePropertyId).ok()?;
    cache.AddProperty(UIA_IsOffscreenPropertyId).ok()?;
    let list = root
        .FindAllBuildCache(TreeScope_Children, &api.CreateTrueCondition().ok()?, &cache)
        .ok()?;
    let count = list.Length().ok()?;
    if !(1..=256).contains(&count) {
        return None;
    }
    let mut edge = None;
    for i in 0..count {
        let child = list.GetElement(i).ok()?;
        let b = child.CachedBoundingRectangle().ok()?;
        if !child.CachedIsOffscreen().ok()?.as_bool()
            && b.left < tray
            && b.right > b.left
            && b.top < bounds.bottom
            && b.bottom > bounds.top
        {
            edge = Some(edge.unwrap_or(bounds.left).max(b.right))
        }
    }
    edge
}
pub(super) unsafe fn locate() -> Option<Slot> {
    let bar = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
    if bar.is_null() || IsWindowVisible(bar) == 0 {
        return None;
    }
    let (mut shell, mut pid) = (0, 0);
    GetWindowThreadProcessId(GetShellWindow(), &mut shell);
    GetWindowThreadProcessId(bar, &mut pid);
    if shell == 0 || pid != shell {
        return None;
    }
    let child = |class: &str| FindWindowExW(bar, null_mut(), wide(class).as_ptr(), null());
    if IsWindowVisible(child("Mori.TaskbarIsland.DockedFace")) != 0 {
        return None;
    }
    measure(bar)
}
// Read-only geometry. The real attach path above must first verify the
// shell process and yield when the installed island already occupies it.
pub(super) unsafe fn measure(bar: HWND) -> Option<Slot> {
    use windows_sys::Win32::UI::Shell::{SHAppBarMessage, ABM_GETSTATE, ABS_AUTOHIDE, APPBARDATA};
    let child = |class: &str| FindWindowExW(bar, null_mut(), wide(class).as_ptr(), null());
    let tray = child("TrayNotifyWnd");
    let mut a: APPBARDATA = zeroed();
    a.cbSize = size_of::<APPBARDATA>() as u32;
    let (mut b, mut t): (RECT, RECT) = (zeroed(), zeroed());
    if IsWindowVisible(tray) == 0
        || GetWindowRect(tray, &mut t) == 0
        || GetWindowRect(bar, &mut b) == 0
        || SHAppBarMessage(ABM_GETSTATE, &mut a) & ABS_AUTOHIDE as usize != 0
        || b.right - b.left < 3 * (b.bottom - b.top)
    {
        return None;
    }
    let dpi = GetDpiForWindow(bar).max(96);
    let px = |n: i32| (n * dpi as i32 + 48) / 96;
    let edge = if IsWindowVisible(child("Windows.UI.Composition.DesktopWindowContentBridge")) != 0 {
        shell_edge(bar, t.left, b)?
    } else {
        let mut r = zeroed();
        if GetWindowRect(child("ReBarWindow32"), &mut r) == 0 {
            return None;
        }
        r.right
    };
    let h = px(36).min(b.bottom - b.top - px(6));
    let width = (t.left - edge - 2 * px(8)).min(px(460));
    if h < px(28) || width < px(226) || edge < b.left || t.left > b.right {
        return None;
    }
    Some(Slot {
        bar: bar as usize,
        left: t.left - px(8) - width,
        top: (b.top + b.bottom - h) / 2,
        width,
        height: h,
        dpi,
    })
}
struct Input {
    owner: HWND,
    ticket: usize,
    scale: f32,
    w: i32,
    h: i32,
    checks: bool,
    private: bool,
    enabled: Cell<bool>,
    pressed: Cell<Hit>,
}
unsafe extern "system" fn events(w: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    let ptr = GetWindowLongPtrW(w, GWLP_USERDATA) as *const Input;
    if !ptr.is_null() {
        let ctx = &*ptr;
        let hit = || {
            if ctx.private {
                let (width, height) = (ctx.w as f32 / ctx.scale, ctx.h as f32 / ctx.scale);
                let (x, y) = (
                    lp as i16 as f32 / ctx.scale,
                    (lp >> 16) as i16 as f32 / ctx.scale,
                );
                if reminder::code_hit(width, height, x, y) {
                    return Hit::Complete;
                }
                return if (width - height..width).contains(&x) && (0.0..height).contains(&y) {
                    Hit::Open
                } else {
                    Hit::None
                };
            }
            reminder::hit(
                ctx.w as f32 / ctx.scale,
                ctx.h as f32 / ctx.scale,
                lp as i16 as f32 / ctx.scale,
                (lp >> 16) as i16 as f32 / ctx.scale,
                ctx.checks,
            )
        };
        match msg {
            WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
            WM_LBUTTONDOWN if ctx.enabled.get() => {
                let target = hit();
                ctx.pressed.set(target);
                if target != Hit::None {
                    SetCapture(w);
                }
                return 0;
            }
            WM_LBUTTONUP => {
                let target = hit();
                if ctx.pressed.replace(Hit::None) == target
                    && target != Hit::None
                    && ctx.enabled.replace(false)
                {
                    PostMessageW(ctx.owner, CLICK, ctx.ticket, target as isize);
                }
                if GetCapture() == w {
                    ReleaseCapture();
                }
                return 0;
            }
            WM_CAPTURECHANGED | WM_CANCELMODE => ctx.pressed.set(Hit::None),
            WM_SETCURSOR => {
                SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                return 1;
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(w, GWLP_USERDATA, 0);
            }
            _ => {}
        }
    }
    DefWindowProcW(w, msg, wp, lp)
}
struct Face {
    hwnd: HWND,
    ctx: Box<Input>,
    view: reminder::View,
    slot: Slot,
    started: Instant,
    exit: Option<Instant>,
    last_cursor: (i32, i32),
    active_until: Instant,
}
impl Drop for Face {
    fn drop(&mut self) {
        unsafe {
            if GetWindowLongPtrW(self.hwnd, GWLP_USERDATA) == (&*self.ctx as *const Input as isize)
            {
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                DestroyWindow(self.hwnd);
            }
        }
    }
}
impl Face {
    unsafe fn make(
        owner: HWND,
        slot: Slot,
        ticket: usize,
        v: Option<&alarms::Alarm>,
    ) -> Option<Self> {
        let cls = wide(CLASS_NAME);
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(events),
            hInstance: GetModuleHandleW(null()),
            lpszClassName: cls.as_ptr(),
            ..zeroed()
        };
        if RegisterClassExW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return None;
        }
        let checks = v.is_some_and(|v| v.checks);
        let view = reminder::View::new(v.map_or("", |v| v.title.as_str()), checks)?;
        let ctx = Box::new(Input {
            owner,
            ticket,
            checks,
            private: v.is_none(),
            w: slot.width,
            h: slot.height,
            scale: slot.dpi as f32 / 96.,
            enabled: Cell::new(false),
            pressed: Cell::new(Hit::None),
        });
        let hwnd = reminder::mori_island_dock_window(cls.as_ptr(), slot.bar as HWND, null());
        if hwnd.is_null() {
            return None;
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, &*ctx as *const Input as isize);
        let now = Instant::now();
        Some(Self {
            hwnd,
            ctx,
            view,
            slot,
            started: now,
            exit: None,
            last_cursor: (0, 0),
            active_until: now + Duration::from_millis(500),
        })
    }
    unsafe fn draw(
        &mut self,
        motion: bool,
        pending: bool,
        private: Option<&mut Receipt>,
    ) -> Option<u32> {
        let slot = self.slot;
        let now = Instant::now();
        let exiting = self.exit.is_some();
        let elapsed = now
            .duration_since(self.exit.unwrap_or(self.started))
            .as_secs_f32()
            * 1000.;
        if GetParent(self.hwnd) != slot.bar as HWND || exiting && (!motion || elapsed >= 240.) {
            return None;
        }
        let mut cursor = zeroed();
        GetCursorPos(&mut cursor);
        let hover = private.is_some() && WindowFromPoint(cursor) == self.hwnd;
        let hover_changed = private.as_ref().is_some_and(|p| p.hovered != hover);
        let changed = hover_changed || (cursor.x, cursor.y) != self.last_cursor;
        let private = private.map(|p| {
            p.hovered = hover;
            reminder::Private {
                hovered: hover,
                digits: p.item.text(),
                failed: p.failed,
                copied: p.copied.is_some(),
            }
        });
        if changed {
            self.active_until = now + Duration::from_millis(360);
            self.last_cursor = (cursor.x, cursor.y)
        }
        let animate = exiting
            || motion
                && (now < self.active_until
                    || elapsed < 480.
                    || self
                        .view
                        .awake(windows_sys::Win32::System::SystemInformation::GetTickCount64()));
        if !changed && !animate && elapsed > 480. && self.ctx.enabled.get() == !pending {
            return Some(130);
        }
        self.ctx
            .enabled
            .set(!pending && !exiting && (!motion || elapsed > 125.));
        let scale = self.ctx.scale;
        let pos = (
            (cursor.x - slot.left) as f32 / scale,
            (cursor.y - slot.top) as f32 / scale,
        );
        let (dc, alpha) = self.view.render(
            slot.width,
            slot.height,
            scale,
            pos,
            if motion { elapsed } else { 400. },
            exiting,
            motion,
            windows_sys::Win32::System::SystemInformation::GetTickCount64(),
            pending,
            private,
        )?;
        let mut at = POINT {
            x: slot.left,
            y: slot.top,
        };
        if ScreenToClient(slot.bar as HWND, &mut at) == 0 {
            return None;
        }
        let size = SIZE {
            cx: slot.width,
            cy: slot.height,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        if UpdateLayeredWindow(
            self.hwnd,
            null_mut(),
            &at,
            &size,
            dc,
            &POINT { x: 0, y: 0 },
            0,
            &blend,
            ULW_ALPHA,
        ) == 0
        {
            return None;
        }
        if IsWindowVisible(self.hwnd) == 0 {
            SetWindowPos(
                self.hwnd,
                HWND_TOP,
                0,
                0,
                0,
                0,
                SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        Some(if animate {
            16
        } else if motion {
            95
        } else {
            240
        })
    }
}
struct Receipt {
    item: link::Transient,
    left: Duration,
    last: Option<Instant>,
    copied: Option<Instant>,
    hovered: bool,
    failed: bool,
}
impl Receipt {
    fn expired(&mut self, now: Instant, visible: bool) -> bool {
        if !self.item.live() {
            return true;
        }
        if let Some(at) = self.copied {
            return now.duration_since(at) >= Duration::from_millis(650);
        }
        if let Some(last) = self.last.filter(|_| visible && !self.hovered) {
            self.left = self.left.saturating_sub(now.duration_since(last))
        }
        self.last = visible.then_some(now);
        self.left.is_zero()
    }
}
#[derive(Default)]
pub(super) struct Dock {
    private: Option<Receipt>,
    pub enabled: bool,
    pub requested: Option<Hit>,
    ack: Option<Instant>,
    ticket: usize,
    alarm: Option<alarms::Alarm>,
    viewed: bool,
    deferred: bool,
    shown: Option<Instant>,
    face: Option<Face>,
    measurement: Option<mpsc::Receiver<Option<Slot>>>,
    stop: Option<mpsc::Sender<()>>,
}
impl Dock {
    pub fn occupied(&self) -> bool {
        self.face.is_some()
    }
    pub fn reset(&mut self, w: HWND) {
        unsafe {
            KillTimer(w, TICK);
        }
        self.ack = None;
        self.private = None;
        self.requested = None;
        self.ticket = self.ticket.wrapping_add(1);
        self.viewed = false;
        self.deferred = false;
        self.alarm = None;
        self.face = None;
        self.measurement = None;
        self.stop = None;
        self.shown = None;
    }
    pub fn receive(&mut self, w: HWND, server: &link::Server, sound: bool) {
        if !self.enabled || self.private.is_some() || self.ack.is_some() || self.requested.is_some()
        {
            return;
        }
        let Some(item) = server.next_notice() else {
            return;
        };
        self.reset(w);
        self.private = Some(Receipt {
            item,
            left: Duration::from_secs(10),
            last: None,
            copied: None,
            hovered: false,
            failed: false,
        });
        self.shown = Some(Instant::now());
        unsafe {
            if sound && !cfg!(test) {
                #[link(name = "user32")]
                extern "system" {
                    fn MessageBeep(kind: u32) -> i32;
                }
                MessageBeep(MB_ICONASTERISK);
            }
            SetTimer(w, TICK, 15, None);
        }
    }
    pub unsafe fn private_action(&mut self, w: HWND, ticket: usize, code: isize) -> bool {
        let Some(current) = &mut self.private else {
            return false;
        };
        if self.ticket != ticket || !current.item.live() || current.copied.is_some() {
            return true;
        }
        let Some(face) = self.face.as_mut().filter(|f| f.exit.is_none()) else {
            return true;
        };
        if code == Hit::Open as isize {
            current.left = Duration::ZERO;
        } else if code == Hit::Complete as isize {
            #[cfg(not(test))]
            let ok = clip::publish(w, current.item.text(), true, || current.item.live());
            #[cfg(test)]
            let ok = true;
            current.failed = !ok;
            if ok {
                current.copied = Some(Instant::now())
            } else {
                current.left = current.left.max(Duration::from_secs(5))
            }
        }
        face.last_cursor = (i32::MIN, i32::MIN);
        SetTimer(w, TICK, 15, None);
        true
    }
    pub fn update(&mut self, w: HWND, a: Option<&alarms::Alarm>) {
        if self.private.is_some() || self.ack.is_some() {
            return;
        }
        if !self.enabled {
            return;
        }
        let due = a.filter(|v| v.at <= planner::now());
        if let Some(v) = due {
            if self.alarm.as_ref() == Some(v) {
                return;
            }
            self.reset(w);
            self.alarm = Some(v.clone());
            self.shown = Some(Instant::now());
            unsafe {
                SetTimer(w, TICK, 15, None);
            }
        } else if self.face.is_some() {
            self.alarm = None;
            self.face
                .as_mut()
                .unwrap()
                .exit
                .get_or_insert_with(Instant::now);
            unsafe {
                SetTimer(w, TICK, 15, None);
            }
        } else {
            self.reset(w)
        }
    }
    pub fn resolved(&mut self, w: HWND, failed: bool) {
        let Some(intent) = self.requested.take() else {
            return;
        };
        if let Some(face) = &mut self.face {
            let label = if failed {
                ""
            } else if intent == Hit::Snooze {
                "将在 10 分钟后提醒"
            } else {
                "已完成"
            };
            face.view.outcome(label, failed);
            face.active_until = Instant::now() + Duration::from_millis(200);
            if !failed {
                self.ack = Some(Instant::now() + Duration::from_millis(850));
            }
            unsafe {
                SetTimer(w, TICK, 16, None);
            }
        }
    }
    pub fn viewed(&mut self, w: HWND, ticket: usize) {
        if self.ticket != ticket || self.alarm.is_none() || self.private.is_some() {
            return;
        }
        self.viewed = true;
        if let Some(face) = self.face.as_mut() {
            face.ctx.enabled.set(false);
            face.exit.get_or_insert_with(Instant::now);
            unsafe {
                SetTimer(w, TICK, 1, None);
            }
        }
    }

    fn place(&mut self, w: HWND, slot: Option<Slot>) {
        let Some(mut slot) = slot else {
            self.face = None;
            return;
        };
        if self.private.is_some() {
            let width = slot
                .width
                .min(slot.height + (134 * slot.dpi as i32 + 48) / 96);
            slot.left += slot.width - width;
            slot.width = width;
        }
        if self.face.as_ref().is_none_or(|f| {
            f.slot.bar != slot.bar
                || f.slot.width != slot.width
                || f.slot.height != slot.height
                || f.slot.dpi != slot.dpi
        }) {
            // A cached slot can outlive Explorer. Never attach to a recycled handle.
            self.face = unsafe {
                let bar = slot.bar as HWND;
                let (mut process, mut shell) = (0, 0);
                GetWindowThreadProcessId(bar, &mut process);
                GetWindowThreadProcessId(GetShellWindow(), &mut shell);
                if process == 0
                    || process != shell
                    || bar != FindWindowW(windows_sys::core::w!("Shell_TrayWnd"), null())
                    || IsWindowVisible(bar) == 0
                {
                    None
                } else {
                    Face::make(w, slot, self.ticket, self.alarm.as_ref())
                }
            };
        }
        if let Some(face) = &mut self.face {
            if face.slot.left != slot.left || face.slot.top != slot.top {
                face.last_cursor = (i32::MIN, i32::MIN)
            }
            face.slot = slot
        }
    }

    pub fn waiting(&self) -> bool {
        self.deferred
    }
    pub fn resume(&mut self, w: HWND) {
        if std::mem::take(&mut self.deferred) {
            // Only a pending task alarm gets a fresh presentation window.
            // A code keeps its original expiry and is revalidated on tick.
            if self.alarm.is_some() {
                self.shown = Some(Instant::now());
            }
            unsafe {
                SetTimer(w, TICK, 1, None);
            }
        }
    }
    pub fn tick(&mut self, w: HWND, motion: bool, pending: bool, space: Space) {
        if self.ack.is_some_and(|t| Instant::now() >= t) {
            self.ack = None;
            self.alarm = None;
            unsafe {
                PostMessageW(w, ADVANCE, 0, 0);
            }
        }
        let pending = self
            .private
            .as_ref()
            .map_or(pending || self.ack.is_some(), |v| v.copied.is_some());
        unsafe {
            KillTimer(w, TICK);
        }
        let now = Instant::now();
        if std::mem::take(&mut self.deferred) && self.alarm.is_some() {
            self.shown = Some(now);
        }
        let expired = if let Some(code) = &mut self.private {
            code.expired(now, self.face.is_some())
        } else {
            self.viewed || self.shown.is_some_and(|v| v.elapsed().as_secs() >= 120)
        };
        if expired {
            if let Some(face) = &mut self.face {
                face.exit.get_or_insert(now);
            }
        }
        if expired || (self.alarm.is_none() && self.private.is_none()) {
            self.stop = None;
            self.measurement = None
        } else if !matches!(space, Space::Independent) {
            // The running island already measures the shell on its worker.
            // A notification must not create a second UI Automation poller.
            self.stop = None;
            self.measurement = None;
            match space {
                Space::InUse if self.face.is_none() => {
                    // The island wakes us on release. Keep just a slow fallback
                    // for Explorer restarts and notices expiring during a drag.
                    self.deferred = true;
                    unsafe {
                        SetTimer(w, TICK, 1000, None);
                    }
                    return;
                }
                Space::Shared(slot) => self.place(w, slot),
                _ => {}
            }
        } else if self.measurement.is_none() {
            let (tx, rx) = mpsc::sync_channel(1);
            let (stop, quit) = mpsc::channel();
            if std::thread::Builder::new()
                .name("mori-taskbar-bounds".into())
                .spawn(move || unsafe {
                    let init = CoInitializeEx(null(), COINIT_MULTITHREADED as u32) >= 0;
                    loop {
                        if tx.send(locate()).is_err()
                            || !matches!(
                                quit.recv_timeout(Duration::from_secs(3)),
                                Err(mpsc::RecvTimeoutError::Timeout)
                            )
                        {
                            break;
                        }
                    }
                    if init {
                        CoUninitialize()
                    }
                })
                .is_ok()
            {
                self.measurement = Some(rx);
                self.stop = Some(stop)
            }
        }
        if let Some(rx) = &self.measurement {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {}
                reply => {
                    if reply.is_err() {
                        self.measurement = None;
                        self.stop = None;
                    }
                    self.place(w, reply.ok().flatten());
                }
            }
        }
        let mut wait = if self.shown.is_some_and(|v| v.elapsed().as_millis() < 500) {
            40
        } else {
            600
        };
        if let Some(face) = &mut self.face {
            if let Some(ms) = unsafe { face.draw(motion, pending, self.private.as_mut()) } {
                wait = ms
            } else {
                self.face = None
            }
        }
        if expired && self.private.is_some() && self.face.is_none() {
            self.reset(w);
            unsafe {
                PostMessageW(w, ADVANCE, 0, 0);
            }
            return;
        }
        if self.face.is_some() || (!expired && (self.alarm.is_some() || self.private.is_some())) {
            unsafe {
                SetTimer(w, TICK, wait, None);
            }
        }
    }
    pub fn action(
        &self,
        ticket: usize,
        code: isize,
        active: Option<&alarms::Alarm>,
    ) -> Option<Hit> {
        let alarm = self.alarm.as_ref()?;
        if self.ack.is_some()
            || self.viewed
            || self.ticket != ticket
            || self.face.is_none()
            || active != Some(alarm)
        {
            return None;
        }
        [Hit::Open, Hit::Complete, Hit::Snooze]
            .into_iter()
            .find(|v| *v as isize == code && (!alarm.checks || *v != Hit::Complete))
    }
}
#[test]
fn viewed_alarm_releases_the_shared_slot_without_resolving_the_occurrence() {
    let mut notice = Dock::default();
    let alarm = alarms::Alarm {
        at: 1,
        due: 1,
        checks: false,
        title: "核对清单".into(),
        target: planner::Target {
            id: "same".into(),
            day: Day::new(2026, 12, 26).unwrap(),
            version: "1-1".into(),
        },
    };
    notice.alarm = Some(alarm.clone());
    notice.enabled = true;
    notice.ticket = 72;
    notice.viewed(null_mut(), 71);
    assert!(!notice.viewed);
    notice.viewed(null_mut(), 72);
    assert!(notice.viewed);
    // No face exists in this test. Identical store refreshes must not
    // relaunch the banner, discard the pending occurrence or spawn a worker.
    notice.update(null_mut(), Some(&alarm));
    assert_eq!(notice.ticket, 72);
    assert!(notice.viewed);
    assert_eq!(notice.alarm.as_ref(), Some(&alarm));
    assert!(notice.measurement.is_none());
}
#[test]
fn task_strip_uses_the_same_areas_and_paint() {
    assert!(reminder::code_hit(170., 36., 55., 12.));
    assert!(!reminder::code_hit(170., 36., 155., 12.));
    let mut code = reminder::View::new("", false).unwrap();
    for (ms, x) in [
        (500, 42.),
        (850, 42.),
        (890, 50.),
        (1180, 50.),
        (1190, 145.),
    ] {
        let (dc, _) = code
            .render(
                170,
                36,
                1.,
                (x, 14.),
                500.,
                false,
                true,
                ms,
                false,
                Some(reminder::Private {
                    hovered: true,
                    digits: "123456",
                    copied: false,
                    failed: false,
                }),
            )
            .unwrap();
        assert_ne!(unsafe { GetPixel(dc, 45, 14) }, CLR_INVALID);
    }
    for checks in [false, true] {
        let mut view = reminder::View::new("任务提醒", checks).unwrap();
        let (dc, alpha) = view
            .frame(360, 36, 1., (281., 14.), 450., false, true, 450, false)
            .unwrap();
        assert_eq!(alpha, 255);
        assert_ne!(unsafe { GetPixel(dc, 171, 10) }, CLR_INVALID);
        assert_eq!(reminder::hit(360., 36., 285., 18., checks), Hit::Snooze);
        assert_eq!(
            reminder::hit(360., 36., 220., 18., checks),
            if checks { Hit::Open } else { Hit::Complete }
        );
        assert_eq!(reminder::hit(360., 36., 45., 18., checks), Hit::Open);
    }
}
