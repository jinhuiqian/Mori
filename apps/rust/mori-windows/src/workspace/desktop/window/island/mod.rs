//! Standalone taskbar controller. The child never takes focus. The popup
//! shares its physical anchor and always yields to reminders and recording.
mod access;
pub(super) mod cards;
pub(super) use access::{FOCUS, INVOKE, KEY, LOST, OBJECT};
mod dialog;
mod drop_target;
mod lyrics;
mod source;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) use tests::{finish_reader_panel, reader_panel};
mod transfer;
mod transport;
mod wallpaper;
use super::*;
use mori_island::desktop::{self as ui, Hit, Layout, Model, Panel, Recording, Track, View};
use mori_island::ControlHit;
use std::time::Duration;
pub const STEP: usize = 0x77a;
pub const DOWN: u32 = WM_APP + 0x77b;
pub const UP: u32 = WM_APP + 0x77c;
pub const STATUS: u32 = WM_APP + 0x78b;
pub const WHEEL: u32 = WM_APP + 0x78c;
pub const ANIMATE: u32 = WM_APP + 0x78d;
pub const POINTER: u32 = WM_APP + 0x78e;
// First four LONGs are the popup's interactive rectangle.
pub const CAPTURE_END: u32 = WM_APP + 0x78f;
pub const DRAG: u32 = WM_APP + 0x790;
pub const GREET_DOWN: u32 = WM_APP + 0x791;
pub const GREET_UP: u32 = WM_APP + 0x792;
pub const OUTSIDE: u32 = WM_APP + 0x798;
pub const SURFACE_LOST: u32 = WM_APP + 0x799;
const TRACKING: i32 = 16;
const ACTIONABLE: i32 = TRACKING + 4;
const POINTER_AT: i32 = ACTIONABLE + 4;
const PRESS_BUTTON: i32 = POINTER_AT + 4;
const SHOULDER: i32 = 16;
fn media_action(hit: Hit) -> bool {
    matches!(
        hit,
        Hit::Music
            | Hit::Play
            | Hit::Previous
            | Hit::Next
            | Hit::Seek
            | Hit::ScrollAudio
            | Hit::Lyrics
            | Hit::Queue
            | Hit::Mode
            | Hit::SelectSong(_)
            | Hit::Gain(_)
            | Hit::Mute(_)
            | Hit::Focus(_)
            | Hit::Solo(_)
    )
}
fn same_recording_controls(a: Option<Recording>, b: Option<Recording>) -> bool {
    let controls = |r: Recording| {
        (
            r.id,
            r.gif,
            r.seconds < 0,
            r.paused,
            r.finishing,
            r.confirm,
            r.resume,
        )
    };
    a.map(controls) == b.map(controls)
}
fn crossing(anchor: [i32; 4], panel: [i32; 4], p: POINT) -> bool {
    // Crossing the short shoulder keeps a panel alive without expanding
    // its hit rectangle, so the transparent corners never swallow clicks.
    let (top, bottom) = if panel[3] <= anchor[1] {
        (panel[3], anchor[1])
    } else {
        (anchor[3], panel[1])
    };
    // Follow the sloping shoulders when aiming for an outer column.
    // This is hover retention only. It never creates a clickable surface.
    if p.y < top || p.y >= bottom {
        return false;
    }
    let span = i64::from(bottom - top);
    let step = if panel[3] <= anchor[1] {
        bottom - p.y
    } else {
        p.y - top + 1
    };
    let edge =
        |i: usize| anchor[i] + (i64::from(panel[i] - anchor[i]) * i64::from(step) / span) as i32;
    p.x >= edge(0).min(anchor[0]) && p.x < edge(2).max(anchor[2])
}
const CLASS: &str = "Mori.Native.Taskbar";
const POP: &str = "Mori.Native.TaskbarPanel";
// A layered window can change bounds while the owner's posted message
// is queued. Record the physical point before the next animation frame.
fn packed_point(p: POINT) -> isize {
    ((p.x as u32 as u64) | ((p.y as u32 as u64) << 32)) as isize
}
fn event_point(lp: isize) -> POINT {
    POINT {
        x: lp as i32,
        y: (lp >> 32) as i32,
    }
}
unsafe fn post_button(owner: HWND, w: HWND, kind: u32, lp: isize) {
    let mut p = POINT {
        x: lp as i16 as i32,
        y: (lp >> 16) as i16 as i32,
    };
    if ClientToScreen(w, &mut p) != 0 {
        PostMessageW(owner, kind, w as usize, packed_point(p));
    } else {
        PostMessageW(owner, CAPTURE_END, w as usize, 0);
    }
}
unsafe extern "system" fn events(w: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    let host = GetWindowLongPtrW(w, GWLP_USERDATA) as HWND;
    if !host.is_null() {
        match msg {
            WM_GETOBJECT if automation::root_request(lp) => {
                let result = SendMessageW(host, OBJECT, w as usize, wp as isize);
                if result != 0 {
                    return result;
                }
            }
            automation::PERFORM => {
                PostMessageW(
                    host,
                    if lp != 0 { INVOKE } else { FOCUS },
                    w as usize,
                    wp as isize,
                );
                return 0;
            }
            WM_GETDLGCODE => return (DLGC_WANTARROWS | DLGC_WANTTAB | DLGC_WANTALLKEYS) as isize,
            WM_KILLFOCUS => {
                PostMessageW(host, LOST, w as usize, 0);
            }
            WM_KEYDOWN if access::handled(wp as u16) => {
                let shift = (GetKeyState(VK_SHIFT as i32) < 0) as isize;
                if lp & (1 << 30) == 0 || !matches!(wp as u16, VK_RETURN | VK_SPACE) {
                    PostMessageW(host, KEY, w as usize, wp as isize | (shift << 16));
                }
                return 0;
            }
            FRAME | WM_TIMER if msg == FRAME || wp == TIMER_FRAME => {
                if msg == WM_TIMER {
                    KillTimer(w, TIMER_FRAME);
                }
                PostMessageW(host, ANIMATE, w as usize, 0);
                return 0;
            }
            WM_MOUSEMOVE if GetWindowLongW(w, TRACKING) == 0 => {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: w,
                    dwHoverTime: 0,
                };
                if TrackMouseEvent(&mut track) != 0 {
                    SetWindowLongW(w, TRACKING, 1);
                    SetWindowLongW(w, POINTER_AT, GetMessageTime());
                    PostMessageW(host, POINTER, w as usize, 0);
                }
            }
            WM_MOUSEMOVE => {
                // A stationary panel can be on an 88 ms idle timer. Wake on
                // movement between controls, coalescing high-rate mice.
                let stamp = GetMessageTime();
                if (stamp as u32).wrapping_sub(GetWindowLongW(w, POINTER_AT) as u32) >= 16 {
                    SetWindowLongW(w, POINTER_AT, stamp);
                    PostMessageW(host, POINTER, w as usize, 0);
                }
            }
            WM_MOUSELEAVE => {
                SetWindowLongW(w, TRACKING, 0);
                SetWindowLongW(w, ACTIONABLE, 0);
                PostMessageW(host, POINTER, w as usize, 0);
            }
            WM_MOUSEWHEEL => {
                // Preserve the coordinates at wheel time. The pointer can
                // already have crossed another source by the time we draw.
                let event = lp as u32 as i64 | ((wp >> 16) as i16 as i64) << 32;
                PostMessageW(host, WHEEL, w as usize, event as isize);
                return 0;
            }
            WM_CANCELMODE | WM_CAPTURECHANGED => {
                SetWindowLongW(w, PRESS_BUTTON, 0);
                PostMessageW(host, CAPTURE_END, w as usize, 0);
            }
            WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
            WM_SETCURSOR => {
                let cursor = if GetWindowLongW(w, ACTIONABLE) != 0 {
                    IDC_HAND
                } else {
                    IDC_ARROW
                };
                SetCursor(LoadCursorW(null_mut(), cursor));
                return 1;
            }
            WM_RBUTTONDOWN | WM_RBUTTONUP | WM_LBUTTONDOWN | WM_LBUTTONUP => {
                let right = matches!(msg, WM_RBUTTONDOWN | WM_RBUTTONUP);
                if right && GetParent(w).is_null() {
                    return 0;
                }
                let button = if right { 2 } else { 1 };
                let down = matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN);
                let held = GetWindowLongW(w, PRESS_BUTTON);
                // A second button during a drag must not end the first
                // gesture, commit a seek or leave a pressed eye behind.
                if down {
                    if held != 0 && GetCapture() == w {
                        return 0;
                    }
                    SetCapture(w);
                    SetWindowLongW(w, PRESS_BUTTON, button);
                } else if held != button {
                    return 0;
                }
                let code = match (right, down) {
                    (true, true) => GREET_DOWN,
                    (true, false) => GREET_UP,
                    (false, true) => DOWN,
                    (false, false) => UP,
                };
                post_button(host, w, code, lp);
                if !down {
                    SetWindowLongW(w, PRESS_BUTTON, 0);
                    if GetCapture() == w {
                        ReleaseCapture();
                    }
                }
                return 0;
            }
            WM_NCHITTEST => {
                let point = POINT {
                    x: lp as i16 as i32,
                    y: (lp >> 16) as i16 as i32,
                };
                if GetParent(w).is_null() {
                    let reveal = std::array::from_fn(|i| GetWindowLongW(w, (i * 4) as i32));
                    if !inside(reveal, point) {
                        return HTTRANSPARENT as isize;
                    }
                }
                return HTCLIENT as isize;
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(w, GWLP_USERDATA, 0);
                // A normal Surface::drop already detached the owner. When
                // Explorer destroys the child first, its animation clock
                // may be the only pending wake for the whole island.
                PostMessageW(host, SURFACE_LOST, w as usize, 0);
            }
            _ => {}
        }
    }
    DefWindowProcW(w, msg, wp, lp)
}
struct Surface {
    w: HWND,
    owner: HWND,
    clock: Option<FrameClock>,
    drops: Option<drop_target::Registration>,
    reader: RefCell<Option<automation::Tree>>,
    focused: Cell<Hit>,
}
impl Surface {
    unsafe fn create(owner: HWND, parent: HWND) -> Option<Self> {
        let class = wide(if parent.is_null() { POP } else { CLASS });
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            hInstance: instance,
            lpfnWndProc: Some(events),
            cbWndExtra: PRESS_BUTTON + size_of::<i32>() as i32,
            lpszClassName: class.as_ptr(),
            ..zeroed()
        };
        if RegisterClassExW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return None;
        }
        let w = if parent.is_null() {
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                class.as_ptr(),
                wide("Mori").as_ptr(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                instance,
                null(),
            )
        } else {
            mori_island::reminder::mori_island_dock_window(class.as_ptr(), parent, null())
        };
        if w.is_null() {
            return None;
        }
        SetWindowLongPtrW(w, GWLP_USERDATA, owner as isize);
        Some(Self {
            w,
            owner,
            clock: None,
            reader: Default::default(),
            focused: Cell::new(Hit::None),
            drops: if !parent.is_null() {
                drop_target::Registration::new(w, owner)
            } else {
                None
            },
        })
    }
    unsafe fn present(&self, dc: HDC, parent: HWND, bounds: [i32; 4]) -> bool {
        let [x, y, cx, cy] = bounds;
        let mut pt = POINT { x, y };
        if GetWindowLongPtrW(self.w, GWLP_USERDATA) != self.owner as isize
            || GetParent(self.w) != parent
        {
            return false;
        }
        if !parent.is_null() && ScreenToClient(parent, &mut pt) == 0 {
            return false;
        }
        let alpha = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        if UpdateLayeredWindow(
            self.w,
            null_mut(),
            &pt,
            &SIZE { cx, cy },
            dc,
            &zeroed(),
            0,
            &alpha,
            ULW_ALPHA,
        ) == 0
        {
            return false;
        }
        if IsWindowVisible(self.w) == 0 {
            SetWindowPos(
                self.w,
                if parent.is_null() {
                    HWND_TOPMOST
                } else {
                    HWND_TOP
                },
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
        }
        IsWindowVisible(self.w) != 0
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            // Retire the wait before the face HWND can be recycled.
            bindings::island_hidden(self.w);
            self.clock.take();
            self.drops.take();
            self.reader.get_mut().take();
            if GetWindowLongPtrW(self.w, GWLP_USERDATA) == self.owner as isize {
                SetWindowLongPtrW(self.w, GWLP_USERDATA, 0);
                DestroyWindow(self.w);
            }
        }
    }
}
#[derive(Default)]
struct Travel {
    panel: Panel,
    target: Panel,
    at: u64,
    start: f32,
    amount: f32,
    hover: Panel,
    since: u64,
    folded: bool,
    opened_by_click: bool,
    reading: bool,
    dwell_until: Option<u64>,
    aim: Option<(Panel, i32, i32)>,
    height: i32,
    handoff: Option<f32>,
    change: Option<ui::PanelChange>,
    // Live content moves independently of panel travel and stays clickable.
    reflowing: bool,
    base_width: Option<i32>,
}
impl Travel {
    fn moving(&self) -> bool {
        if self.target == Panel::Closed {
            self.amount > 0.
        } else {
            // Content can still be arriving while the previous panel was
            // fully open. The transfer ends only once fit resolves its size.
            self.reflowing || self.handoff.is_some() || self.change.is_some() || self.amount < 1.
        }
    }
    fn interactive(&self, panel: Panel) -> bool {
        self.handoff.is_none()
            && self.change.is_none()
            && panel != Panel::Closed
            && self.panel == panel
            && self.target == panel
            && self.amount >= 1.
    }
    // The old and new panel have different heights. Preserve actual visible
    // pixels, including a pending board measurement, not the old percentage.
    fn fit(&mut self, height: i32, now: u64, animate: bool) {
        let visible = self.handoff.take().or_else(|| {
            (self.height > 0 && self.height != height && self.amount > 0. && self.amount < 1.)
                .then_some(self.height as f32 * self.amount)
        });
        self.height = height;
        if let Some(px) = visible.filter(|_| animate && self.target != Panel::Closed) {
            // A fully exposed shorter panel must not collapse and grow
            // again just to replay the end of the opening animation.
            self.start = (px / height.max(1) as f32).clamp(0., 1.);
            self.amount = self.start;
            self.at = now;
        }
    }
    fn prepare_change(
        &mut self,
        view: &mut View,
        anchor: [i32; 4],
        area: [i32; 4],
        dpi: u32,
        now: u64,
        animate: bool,
    ) {
        let h = area[3] - area[1];
        let expanded = self.target != Panel::Closed && self.amount >= 1.;
        let height_change = matches!(self.panel, Panel::Player | Panel::Computer)
            && self.height > 0
            && self.height != h;
        if !animate {
            self.change = None;
        } else if expanded && (self.handoff.is_some() || height_change) {
            self.change = view.begin_change(self.change.take(), anchor, area, dpi, now);
            if self.change.is_some() {
                self.handoff = None;
            }
        } else if self
            .change
            .as_ref()
            .is_some_and(|c| c.finished(now, anchor, area, dpi, expanded))
        {
            self.change = None;
        }
        self.fit(h, now, animate);
    }
    /// Keep a popup steady when a song title or transfer changes width.
    /// The right edge is fixed to the taskbar. Move only as far as needed
    /// to keep both shoulders inside the popup, even on a narrow screen.
    fn left(&mut self, anchor: [i32; 4], width: i32, pad: i32) -> i32 {
        let span = anchor[2] - anchor[0];
        let base = self.base_width.get_or_insert(span);
        if width < span + 2 * pad {
            *base = span;
            return anchor[2] - (width + span) / 2;
        }
        let ideal = anchor[2] - (width + *base) / 2;
        let left = ideal.clamp(anchor[2] + pad - width, anchor[0] - pad);
        if left != ideal {
            *base = 2 * (anchor[2] - left) - width;
        }
        left
    }
    fn wake_delay(&self, now: u64, idle: u32) -> u32 {
        // One deadline for the pending tab. A manually folded tab has no
        // deadline, so a parked pointer never keeps a short poll alive.
        self.dwell_until.map_or(idle, |until| {
            idle.min(until.saturating_sub(now).clamp(1, u32::MAX as u64) as u32)
        })
    }
    fn protecting_content(&self) -> bool {
        self.target != Panel::Closed && (self.opened_by_click || self.reading)
    }
    fn dismiss(&mut self, now: u64) {
        self.hover = self.panel;
        self.folded = true;
        self.to(Panel::Closed, now);
    }
    fn press_panel(&mut self, dest: Panel, now: u64) {
        // A click just after hovering confirms an opening. After entering
        // and using the panel, the same button is a one-click close. The
        // compact player still reserves its first click for the full view.
        let read = self.reading && dest != Panel::Player && self.interactive(dest);
        if (self.opened_by_click || read) && self.target == dest {
            self.dismiss(now);
        } else {
            self.folded = false;
            self.hover = dest;
            self.since = now;
            self.to(dest, now);
            self.opened_by_click = true;
        }
    }
    fn to(&mut self, dest: Panel, now: u64) {
        self.dwell_until = None;
        if self.target == dest {
            return;
        }
        self.reflowing = false;
        if dest != Panel::Closed {
            if self.panel != Panel::Closed && dest != self.panel && self.height > 0 {
                self.handoff.get_or_insert(self.height as f32 * self.amount);
            }
            if self.panel != dest {
                self.base_width = None;
            }
            self.panel = dest
        } else {
            self.handoff = None;
        }
        self.opened_by_click = false;
        self.reading = false;
        self.start = self.amount;
        self.target = dest;
        self.at = now;
    }
    fn delay(&self, dest: Panel, grace: u64) -> u64 {
        match dest {
            Panel::Closed => grace,
            Panel::Player if self.panel == Panel::Closed => 170,
            _ if self.panel != Panel::Closed => 85,
            Panel::Computer => 160,
            _ => 130,
        }
    }
    fn aim_at(&mut self, dest: Panel, cursor: POINT, dpi: u32, now: u64) {
        if dest == Panel::Closed || dest == self.target || self.folded {
            self.aim = None;
            return;
        }
        // A diagonal path from the capsule to a column crosses other tabs.
        // Keep the normal dwell for a direct approach, but require a brief
        // pause after travelling more than one small icon radius.
        if let Some((tab, x, y)) = self.aim.filter(|v| v.0 == dest) {
            let distance = (x.abs_diff(cursor.x)).max(y.abs_diff(cursor.y));
            if distance < ((dpi.max(96) * 7 + 48) / 96) {
                return;
            }
            if self.hover == tab {
                self.since = self
                    .since
                    .max(now.saturating_sub(self.delay(dest, 0).saturating_sub(54)));
            }
        }
        self.aim = Some((dest, cursor.x, cursor.y));
    }
    fn exit_delay(&self, cursor: POINT, anchor: [i32; 4], area: [i32; 4], dpi: u32) -> u64 {
        let margin = ((dpi.max(96) * 76 + 48) / 96) as i32;
        let away = cursor.x < area[0].min(anchor[0]) - margin
            || cursor.x > area[2].max(anchor[2]) + margin
            || cursor.y < area[1].min(anchor[1]) - margin
            || cursor.y > area[3].max(anchor[3]) + margin;
        if away {
            95
        } else if self.protecting_content() {
            260
        } else {
            210
        }
    }
    #[cfg(test)]
    fn visit(&mut self, dest: Panel, now: u64, animate: bool) {
        self.visit_for(dest, now, animate, 210);
    }
    fn visit_for(&mut self, dest: Panel, now: u64, animate: bool, grace: u64) {
        if dest != self.hover {
            self.hover = dest;
            self.since = now;
            // Suppress reopening only on the just-dismissed tab. Moving
            // directly to a neighbour must not require leaving the island.
            if dest == Panel::Closed || (self.target == Panel::Closed && dest != self.panel) {
                self.folded = false;
            }
        }
        let reverse = dest != Panel::Closed && self.panel == dest && self.target == Panel::Closed;
        self.dwell_until = None;
        if !self.folded && self.target != dest {
            let delay = self.delay(dest, grace);
            let until = self.since.saturating_add(delay);
            if reverse || now >= until {
                self.to(dest, now);
            } else {
                self.dwell_until = Some(until);
            }
        }
        let close = self.target == Panel::Closed;
        let t = if animate {
            ((now - self.at) as f32 / ui::duration(self.start, close)).min(1.)
        } else {
            1.
        };
        let target = if close { 0. } else { 1. };
        self.amount = if t == 1. {
            target
        } else {
            // At 244/245 the single-precision polynomial rounds slightly
            // above one. Do not publish an extra idle frame to correct it.
            (self.start + (target - self.start) * ui::ease(t, close)).clamp(0., 1.)
        };
        if (target - self.amount).abs() * (self.height.max(500) as f32) < 0.5 {
            self.amount = target;
        }
        if self.amount <= 0. && close {
            self.change = None;
            self.panel = Panel::Closed
        }
    }
}
#[derive(Default)]
struct EyePress {
    down: Option<(u64, bool)>,
    held: bool,
}
impl EyePress {
    fn step(&mut self, now: u64, motion: bool) {
        if motion
            && self
                .down
                .is_some_and(|(at, right)| !right && now.saturating_sub(at) >= 300)
        {
            self.held = true;
        }
    }
    fn finish(&mut self, now: u64, motion: bool, right: bool, over: bool) -> Option<ui::Reaction> {
        self.step(now, motion);
        let prior = std::mem::take(self);
        let (_, other) = prior.down?;
        if other != right {
            return None;
        }
        if prior.held {
            return Some(ui::Reaction::Release);
        }
        if !over {
            return None;
        }
        if right {
            motion.then_some(ui::Reaction::Greet)
        } else {
            Some(ui::Reaction::Tap)
        }
    }
}
#[derive(Default)]
pub(super) struct Island {
    source: Option<source::Source>,
    board: Option<cards::Board>,
    folded_copy: Option<(u64, u64, clip::Write)>,
    task_input: crate::todo::SuspendedInput,
    shelf_undo: Option<cards::MovedItems>,
    upload_hint: Option<(String, String, u64)>,
    dragging: cards::DragState,
    shelf_items: bool,
    picker: dialog::Probe,
    slot: Option<dock::Slot>,
    face: Option<Surface>,
    popup: Option<Surface>,
    view: Option<View>,
    track: Track,
    netease: bool,
    sampled: u64,
    devices_active: bool,
    mixing: bool,
    devices: mori_island::ControlCenter,
    pub(super) transfer: transfer::Ribbon,
    animation: Travel,
    area: [i32; 4],
    presented: Option<(Panel, [i32; 4], u64)>,
    revealed: [i32; 4],
    anchor: [i32; 4],
    layout: Layout,
    hot: Hit,
    press: Option<(HWND, Hit, u64, Option<Recording>)>,
    eye: EyePress,
    pointer: ui::Pointer,
    motion: bool,
    dirty: bool,
    moved: u64,
    pointer_at: Option<(i32, i32)>,
    outside_drag: Option<(i32, i32)>,
    born: u64,
    painted: u64,
    head: u64,
    hud_until: u64,
    suppress_peek: bool,
    waiting_for: Option<transport::Request>,
    pending_seek: Option<transport::Seek>,
    recording: Option<Recording>,
    tasks: (i32, i32, bool),
    notice: &'static str,
    until: u64,
    lyrics: bool,
    qq_lyrics: bool,
    display: lyrics::Display,
    lyric_pin: Option<lyrics::Pin>,
    lyric_down: Option<POINT>,
    wallpaper: wallpaper::Wallpaper,
    light_preview: bool,
}
// Keep the system uptime epoch for media, sleep and input. A tick-count
// step can span several refreshes on high refresh rate displays.
fn millis() -> u64 {
    let mut ticks = 0;
    unsafe {
        windows_sys::Win32::System::WindowsProgramming::QueryInterruptTimePrecise(&mut ticks)
    };
    ticks / 10_000
}
fn inside([x, y, r, b]: [i32; 4], p: POINT) -> bool {
    p.x >= x && p.x < r && p.y >= y && p.y < b
}
impl Island {
    fn lyrics_active(&self) -> bool {
        self.track.supports_lyrics() && if self.track.qq_music() {
            self.qq_lyrics
        } else {
            self.netease && self.lyrics
        }
    }
    fn send(&self, c: source::Command) {
        if let Some(s) = &self.source {
            s.send(c);
        }
    }
    fn set_mixing(&mut self, visible: bool) {
        if self.mixing != visible
            && self
                .source
                .as_ref()
                .is_some_and(|s| s.send(source::Command::Panel(visible)))
        {
            self.mixing = visible;
        }
    }
    // A clock/verification code uses the same taskbar pixels as the island.
    // Do not replace an active native editor, a drag target or a pressed button.
    fn needs_slot(&self, now: u64) -> bool {
        self.light_preview
            || self.recording.is_some()
            || self.animation.protecting_content()
            || self.press.is_some()
            || self.dragging.holds(now)
            || self.display.dragging
            || self.animation.moving()
            || self.animation.dwell_until.is_some()
            || self
                .board
                .as_ref()
                .is_some_and(|b| b.dialog.is_none() && unsafe { b.hold_panel() })
            || (self.animation.target != Panel::Closed
                && (now.saturating_sub(self.moved) < 1700
                    || self.waiting_for.is_some_and(|request| request.until > now)))
    }
    pub(super) fn notice_space(&self) -> dock::Space {
        if self.source.is_none() {
            dock::Space::Independent
        } else if self.needs_slot(millis()) {
            dock::Space::InUse
        } else {
            dock::Space::Shared(self.slot)
        }
    }
    fn clear(&mut self) {
        self.set_mixing(false);
        self.dragging = Default::default();
        if self.board.as_ref().is_some_and(|b| b.dialog.is_none()) {
            self.retire_board();
        }
        self.popup = None;
        self.presented = None;
        self.face = None;
        self.view = None;
        self.press = None;
        self.eye = Default::default();
        self.pointer = Default::default();
        self.pointer_at = None;
        self.outside_drag = None;
        self.lyric_down = None;
        if self.display.dragging {
            self.display.relocate();
        }
        self.track.view = Default::default();
        self.hud_until = 0;
        self.suppress_peek = false;
        self.waiting_for = None;
        self.pending_seek = None;
        self.animation = Travel::default();
        self.wallpaper = Default::default();
        self.light_preview = false;
        if self.devices_active {
            self.devices.hide();
            self.devices_active = false
        }
    }
    fn drain(&mut self, now: u64) {
        if self
            .upload_hint
            .as_ref()
            .is_some_and(|(_, _, until)| now >= *until)
        {
            self.upload_hint = None;
        }
        if self.shelf_undo.as_ref().is_some_and(|u| u.expired(now)) {
            self.shelf_undo = None;
        }
        while let Some(reply) = self.source.as_ref().and_then(|s| s.rx.try_recv().ok()) {
            match reply {
                source::Update::Slot(next) => {
                    let geometry = |slot: dock::Slot| {
                        (
                            slot.bar,
                            slot.left,
                            slot.top,
                            slot.width,
                            slot.height,
                            slot.dpi,
                        )
                    };
                    if next.is_some() && self.slot.map(geometry) == next.map(geometry) {
                        // The shell poll is also a liveness check. draw()
                        // still validates the HWND before deciding to idle.
                        continue;
                    }
                    if self.slot.map(|s| (s.bar, s.dpi)) != next.map(|s| (s.bar, s.dpi)) {
                        self.clear()
                    }
                    if next.is_none() {
                        self.track = Track::default();
                        self.display.inactive(self.qq_lyrics, now)
                    }
                    self.slot = next;
                }
                source::Update::Track(mut track, netease, observed, applied) => {
                    if let Some(source) = self.source.as_mut() {
                        source.reconcile(&mut track, applied);
                    }
                    track.present_list(&self.track);
                    // An empty snapshot is a heartbeat, not a visual change.
                    // Keep its timestamp and audio state, but don't wake the
                    // compositor when there is no player to paint.
                    let idle = self.track.id == 0
                        && track.id == 0
                        && !self.track.app_only
                        && !track.app_only
                        && !self.track.playing
                        && !track.playing
                        && !self.netease
                        && !netease
                        && self.animation.panel == Panel::Closed
                        && self.waiting_for.is_none()
                        && self.pending_seek.is_none()
                        && self.hud_until == 0;
                    if let Some(view) = self.view.as_mut().filter(|_| {
                        self.netease == netease
                            && self.track.id != 0
                            && track.id != 0
                            && self.notice.is_empty()
                            && self.recording.is_none()
                    }) {
                        if self.track.title != track.title && track.playing {
                            view.react(ui::Reaction::Track, now);
                        } else if self.track.playing && !track.playing && !track.app_only {
                            view.react(ui::Reaction::Paused, now);
                        }
                    }
                    if self.track.id != track.id
                        || self.netease != netease
                        || self.track.supports_lyrics() != track.supports_lyrics()
                    {
                        self.lyric_down = None;
                        self.display.dragging = false;
                        track.view.scrub = None;
                        track.view.requested_song = None;
                        self.waiting_for = None;
                        self.pending_seek = None;
                        self.hud_until = 0;
                        self.suppress_peek = false;
                        if self
                            .press
                            .is_some_and(|(_, target, _, _)| media_action(target))
                        {
                            self.press = None;
                        }
                        self.notice = "";
                        self.until = 0
                    }
                    self.observe_seek(&track, observed, applied);
                    self.track = track;
                    self.sampled = observed.min(now);
                    self.netease = netease;
                    if idle {
                        continue;
                    }
                }
                source::Update::Cover(id, image) => {
                    if id != self.track.id || self.track.app_only {
                        continue;
                    }
                    self.track.cover = Some(image);
                }
                source::Update::Answered(id, hit, serial) => {
                    self.answer_transport(id, hit, serial, None, now)
                }
                source::Update::Denied(id, action, serial, reason) => {
                    self.answer_transport(id, action, serial, Some(reason), now)
                }
            }
            self.dirty = true;
        }
        self.expire_seek(now);
        if self.waiting_for.is_some_and(|request| now >= request.until) {
            self.waiting_for = None;
            if self.animation.target == Panel::Player {
                self.notice = "等待播放器超时";
                self.until = now + 1800;
            }
            self.dirty = true;
        }
        if self.hud_until != 0 && now >= self.hud_until {
            self.hud_until = 0;
            self.dirty = true;
        }
        if self.until != 0 && now >= self.until {
            self.until = 0;
            self.notice = "";
            self.dirty = true
        }
    }
    fn position(&self, now: u64) -> i32 {
        let step = if self.track.playing {
            (now.saturating_sub(self.sampled).min(2500) as f64 * self.track.rate) as i32
        } else {
            0
        };
        self.track
            .elapsed
            .saturating_add(step)
            .clamp(0, self.track.length.max(0))
    }
    fn send_gain(&mut self, track: u64, id: u64, next: f32) {
        if self.track.id == track
            && self
                .source
                .as_mut()
                .is_some_and(|s| s.gain(track, id, next))
        {
            self.track.set_gain(id, next);
            self.dirty = true;
        }
    }
    fn pointer_motion(&mut self, p: POINT, now: u64) -> (bool, bool) {
        let current = (p.x, p.y);
        let old = self.pointer_at.replace(current);
        let moved = old.is_some_and(|v| v != current);
        if moved {
            self.moved = now;
        }
        (moved, old.is_some_and(|v| v.0 != p.x))
    }
    // A title-bar drag or text selection ending on the taskbar is not
    // hover intent. Let real drop targets and our own presses through.
    fn blocks_preview(
        &mut self,
        over: bool,
        cursor: POINT,
        dpi: u32,
        button_down: bool,
        drop_target: bool,
    ) -> bool {
        if !over || drop_target || self.press.is_some() || self.eye.down.is_some() {
            self.outside_drag = None;
            return false;
        }
        if button_down {
            self.outside_drag = Some((cursor.x, cursor.y));
            return true;
        }
        if let Some((x, y)) = self.outside_drag {
            if x.abs_diff(cursor.x).max(y.abs_diff(cursor.y)) < (dpi.max(96) * 4 + 48) / 96 {
                return true;
            }
            self.outside_drag = None;
        }
        false
    }
    fn strip_panel(&self, arrived: bool) -> Panel {
        // A transfer badge or player can slide under a stationary pointer.
        // Its new neighbour is not a request to open a different panel.
        if !arrived || self.press.is_some() {
            return self.animation.target;
        }
        match self.hot {
            Hit::Eyes => Panel::Computer,
            Hit::Tasks => Panel::Todo,
            Hit::Shelf => Panel::Shelf,
            Hit::Transfer(_) => Panel::Transfer,
            Hit::Music if !self.suppress_peek => Panel::Player,
            Hit::Play | Hit::Gain(_) | Hit::Mute(_) if self.animation.panel == Panel::Player => {
                Panel::Player
            }
            _ => Panel::Closed,
        }
    }
    fn audio_point(&self, p: POINT) -> (f32, f32, f32) {
        let px = 96. / self.layout.dpi.max(96) as f32;
        (
            (p.x - self.area[0]) as f32 * px,
            (p.y - self.area[1]) as f32 * px,
            (self.area[2] - self.area[0]) as f32 * px,
        )
    }
    fn gain_at(&self, w: HWND, id: u64, p: POINT) -> f32 {
        if self.face.as_ref().is_some_and(|s| s.w == w) {
            self.layout.strip_gain(p.x - self.anchor[0])
        } else {
            let (x, _, width) = self.audio_point(p);
            self.track.gain(id, x, width)
        }
    }
    fn preview_audio(&mut self, hit: Hit, p: POINT) {
        let (x, y, width) = self.audio_point(p);
        match hit {
            Hit::Seek => self.track.view.scrub = Some(self.track.seek_position(x, width)),
            Hit::ScrollAudio => self.track.move_thumb(y),
            _ => return,
        }
        self.dirty = true;
    }
    fn panel_hit(&self, p: POINT) -> Hit {
        if !inside(self.area, p) {
            return Hit::None;
        }
        let animation = &self.animation;
        let panel = animation.panel;
        let settled = animation.interactive(panel);
        // STATUS and wheel messages can update a list just before a click
        // arrives, while the user still sees the previous rows. Only a
        // successfully presented arrangement can accept device actions.
        let revision = if panel == Panel::Computer {
            self.devices.control_revision()
        } else {
            self.track.id
        };
        let shown = self.presented == Some((panel, self.area, revision));
        if panel == Panel::Computer && !shown {
            return Hit::None;
        }
        if !settled
            && (animation.amount < 0.84
                || animation.target != panel
                || animation.change.is_some()
                || animation.handoff.is_some()
                || !shown
                || !matches!(panel, Panel::Computer | Panel::Player))
        {
            return Hit::None;
        }
        let (x, y, w) = self.audio_point(p);
        let hit = match panel {
            Panel::Transfer => self.transfer_hit(p),
            Panel::Computer => self.devices.hit(x, y, w),
            _ => panel.hit(x, y, w, &self.track),
        };
        if settled || hit == Hit::None {
            return hit;
        }
        // At this point only the contour is changing. The actual item must
        // be completely inside the last *presented* reveal, not a later target.
        let bounds = if panel == Panel::Computer {
            self.devices.opening_button(w, hit)
        } else {
            self.track.opening_button(w, hit)
        };
        let Some([left, top, width, height]) = bounds else {
            return Hit::None;
        };
        let px = self.layout.dpi.max(96) as f32 / 96.;
        let [l, t, r, b] = self.revealed;
        if (left * px).floor() as i32 >= l - self.area[0]
            && (top * px).floor() as i32 >= t - self.area[1]
            && ((left + width) * px).ceil() as i32 <= r - self.area[0]
            && ((top + height) * px).ceil() as i32 <= b - self.area[1]
        {
            hit
        } else {
            Hit::None
        }
    }
    unsafe fn draw(
        &mut self,
        w: HWND,
        now: u64,
        animate: bool,
        record: Option<Recording>,
        base: &std::path::Path,
    ) -> Option<u32> {
        let slot = self.slot?;
        self.motion = animate;
        let parent = slot.bar as HWND;
        if IsWindowVisible(parent) == 0
            || IsWindowVisible(FindWindowExW(
                parent,
                null_mut(),
                windows_sys::core::w!("Mori.TaskbarIsland.DockedFace"),
                null(),
            )) != 0
        {
            return None;
        }
        if self.face.is_none() {
            self.face = Some(Surface::create(w, parent)?);
            let mut view = View::new()?;
            view.react(ui::Reaction::Appear, now);
            self.view = Some(view);
            self.dirty = true;
            self.born = now;
        }
        if self.recording != record {
            self.dirty = true;
            if self.recording.map(|r| r.id) != record.map(|r| r.id) {
                self.press = None;
                self.eye = Default::default();
            }
            self.recording = record;
        }
        let hold =
            self.animation.panel == Panel::Player || matches!(self.hot, Hit::Music | Hit::Play);
        let view = self.view.as_mut()?;
        let moving = view.media_moving();
        let mut layout = view.layout(
            slot.width,
            slot.height,
            slot.dpi as i32,
            &self.track,
            record,
            &self.transfer.animation,
            now,
            hold,
            animate && self.dragging.hint() == 0,
        );
        if moving || view.media_moving() || layout.w != self.layout.w {
            self.dirty = true;
        }
        layout.shelf_status(self.dragging.hint(), self.shelf_items, slot.width);
        let x = slot.left + slot.width - layout.w;
        let y = slot.top;
        self.layout = layout;
        self.anchor = [x, y, x + layout.w, y + layout.h];
        let mut cursor: POINT = zeroed();
        GetCursorPos(&mut cursor);
        let local = (cursor.x - x, cursor.y - y);
        let previous = self.hot;
        let target = WindowFromPoint(cursor);
        let on_strip =
            self.face.as_ref().is_some_and(|s| s.w == target) && inside(self.anchor, cursor);
        let on_panel =
            self.popup.as_ref().is_some_and(|s| s.w == target) && inside(self.area, cursor);
        let external_press = on_strip
            && (GetAsyncKeyState(VK_LBUTTON as i32) < 0 || GetAsyncKeyState(VK_RBUTTON as i32) < 0);
        let blocked = self.blocks_preview(
            on_strip,
            cursor,
            slot.dpi,
            external_press,
            self.dragging.holds(now),
        );
        self.hot = if on_strip && !blocked {
            layout.hit(local.0, local.1, &self.track)
        } else if on_panel {
            self.panel_hit(cursor)
        } else {
            Hit::None
        };
        if self.hot != previous {
            self.dirty = true
        }
        if (on_strip || on_panel) && self.press.is_none() && self.dragging.hint() == 0 {
            let action = i32::from(self.hot != Hit::None);
            if GetWindowLongW(target, ACTIONABLE) != action {
                SetWindowLongW(target, ACTIONABLE, action);
                SetCursor(LoadCursorW(
                    null_mut(),
                    if action != 0 { IDC_HAND } else { IDC_ARROW },
                ));
            }
        }
        if self.eye.down.is_some() {
            if self.hot == Hit::Eyes {
                self.eye.step(now, animate);
            } else {
                if self.eye.held {
                    self.view.as_mut()?.react(ui::Reaction::Release, now);
                }
                self.eye = Default::default();
                self.press = None;
            }
        }
        let zone = match self.hot {
            Hit::Eyes => 1,
            Hit::Tasks => 2,
            Hit::Shelf => 3,
            Hit::Transfer(_) => 4,
            Hit::Music => 5,
            _ => 0,
        };
        let arrived = ui::observe(&mut self.pointer, zone, cursor.x, cursor.y);
        let (moved_on_screen, moved_x) = self.pointer_motion(cursor, now);
        let drag = self.press.filter(|(w, hit, id, _)| {
            (matches!(hit, Hit::Gain(_) | Hit::Seek | Hit::ScrollAudio)
                || *hit == Hit::Lyrics && self.lyric_down.is_some())
                && *id == self.track.id
                && GetCapture() == *w
        });
        if moved_on_screen
            && self.press.is_some_and(|(surface, hit, _, _)| {
                matches!(hit, Hit::Control(_, ControlHit::Scroll)) && GetCapture() == surface
            })
        {
            let (_, y, _) = self.audio_point(cursor);
            if self.devices.drag_scroll(y) {
                self.dirty = true;
            }
        }
        if let Some((surface, hit, track, _)) = drag {
            if moved_on_screen {
                if hit == Hit::Lyrics {
                    if let Some(start) = self.lyric_down {
                        if self.display.preview(start, cursor, slot.dpi) {
                            SetCursor(LoadCursorW(null_mut(), IDC_SIZEALL));
                        }
                    }
                } else if let Hit::Gain(id) = hit {
                    if moved_x {
                        self.send_gain(track, id, self.gain_at(surface, id, cursor));
                    }
                } else {
                    self.preview_audio(hit, cursor);
                }
            }
        }
        if !matches!(self.hot, Hit::Music | Hit::Play) {
            self.suppress_peek = false;
        }
        // Parking over a strip icon is a preview. Entering the panel,
        // focusing a control or opening it deliberately is a reading session.
        let focused = self
            .popup
            .as_ref()
            .is_some_and(|p| p.focused.get() != Hit::None && GetFocus() == p.w);
        let pairing = self.animation.target == Panel::Computer
            && self.animation.panel == Panel::Computer
            && self.devices.pairing_feedback();
        let reading = on_panel || focused || self.board.as_ref().is_some_and(|b| b.reading(target));
        if reading && self.animation.target != Panel::Closed {
            self.animation.reading = true;
        }
        // A slider press in Settings is deliberate preview intent, not a
        // click outside the island. Don't displace a pinned / editing board.
        let preview = self.light_preview
            && !reading
            && !pairing
            && !self.board.as_ref().is_some_and(|b| b.hold_panel())
            && !self.dragging.holds(now)
            && self.press.is_none()
            && self.eye.down.is_none();
        let desired = if preview {
            if self.track.id != 0 {
                Panel::Player
            } else {
                Panel::Computer
            }
        } else if self.dragging.holds(now) {
            Panel::Shelf
        } else if self.press.is_some() || self.eye.down.is_some() {
            self.animation.target
        } else if reading
            || pairing && !on_strip
            || self.popup.is_some()
                && self.animation.target != Panel::Closed
                && now.saturating_sub(self.moved) < 220
                && crossing(self.anchor, self.area, cursor)
            || self
                .board
                .as_ref()
                .is_some_and(|b| b.hold_panel() || (b.contains(target) && !on_strip))
        {
            self.animation.panel
        } else if on_strip && !blocked {
            self.strip_panel(arrived)
        } else {
            Panel::Closed
        };
        self.animation.aim_at(
            if on_strip { desired } else { Panel::Closed },
            cursor,
            slot.dpi,
            now,
        );
        let old = (self.animation.panel, self.animation.amount);
        if self.board.as_ref().is_some_and(|b| b.dialog.is_some())
            || record.is_some()
            || !preview && self.animation.panel == Panel::Player && self.track.id == 0
        {
            self.animation = Travel::default()
        } else {
            if preview {
                self.animation.folded = false;
                self.animation.to(desired, now);
            }
            // A press in another app is an explicit departure. Do not wait
            // through the hover grace interval, or redirect that press.
            if desired == Panel::Closed
                && !on_strip
                && !pairing
                && self.animation.target != Panel::Closed
                && self.press.is_none()
                && (GetAsyncKeyState(VK_LBUTTON as i32) < 0
                    || GetAsyncKeyState(VK_RBUTTON as i32) < 0)
            {
                self.animation.dismiss(now);
            }
            let grace = self
                .animation
                .exit_delay(cursor, self.anchor, self.area, slot.dpi);
            self.animation.visit_for(desired, now, animate, grace);
        }
        let panel = self.animation.panel;
        let moving = old != (panel, self.animation.amount) || self.animation.moving();
        if moving {
            self.dirty = true
        }
        if panel != Panel::Player {
            self.track.view = Default::default();
        } else {
            if preview {
                self.track.view.peek = false;
            } else if old.0 != Panel::Player {
                self.track.view.peek = true;
            }
            self.track.view.lyrics_on = self.lyrics_active();
            self.track.view.requested_song = match self.waiting_for {
                Some(transport::Request {
                    track,
                    action: Hit::SelectSong(song),
                    ..
                }) if self.track.id == track => Some(song),
                _ => None,
            };
            self.track.view.strip_volume = !self.track.view.peek
                && !self.track.app_only
                && self.track.mix.current.is_some()
                && layout.can_show_strip_volume();
        }
        self.set_mixing(panel == Panel::Player);
        if self.devices_active != (panel == Panel::Computer) {
            self.devices_active = panel == Panel::Computer;
            if self.devices_active && !cfg!(test) {
                self.devices.show(w as usize, STATUS)
            } else {
                self.devices.hide()
            }
        }
        if panel == Panel::Closed && self.popup.is_some() {
            self.popup = None;
            self.view.as_mut()?.clear_panel()
        }
        let mut last: LASTINPUTINFO = zeroed();
        last.cbSize = size_of::<LASTINPUTINFO>() as u32;
        let idle = if GetLastInputInfo(&mut last) != 0 {
            // LASTINPUTINFO is expressed in the coarser GetTickCount timebase.
            (windows_sys::Win32::System::SystemInformation::GetTickCount64() as u32)
                .wrapping_sub(last.dwTime) as u64
        } else {
            0
        };
        let art_changed = self.wallpaper.tick(
            base,
            now,
            panel != Panel::Closed,
            animate
                && self.animation.interactive(panel)
                && idle < 30_000
                && self.notice.is_empty()
                && !self.board.as_ref().is_some_and(|b| b.holds_input()),
        );
        let elapsed = now.saturating_sub(self.born);
        let pulsing = record.map_or(self.track.playing, |r| !r.paused && !r.finishing);
        let interacting = self.eye.down.is_some()
            || self.view.as_ref()?.responding()
            || self.view.as_ref()?.media_moving();
        let live = animate
            && (pulsing
                || interacting
                || elapsed < 520
                || now - self.moved < 340
                || self.view.as_ref()?.awake(now, idle, self.track.playing));
        if self
            .face
            .as_ref()
            .is_none_or(|s| GetParent(s.w) != parent || elapsed > 160 && IsWindowVisible(s.w) == 0)
        {
            return None;
        }
        // The overlay yields while the foreground window moves. Also
        // release the taskbar's decorative frames, but never skip a control,
        // a pending transfer, recording, or a size change under the pointer.
        if self.display.yielding()
            && panel == Panel::Closed
            && self.hot == Hit::None
            && self.press.is_none()
            && self.notice.is_empty()
            && record.is_none()
            && !self.transfer.moving()
            && !self.view.as_ref()?.media_moving()
            && !self.dragging.holds(now)
            && elapsed > 520
        {
            return Some(32);
        }
        if !self.dirty && !live && !art_changed {
            return Some(88);
        }
        let sleeping = idle >= 110_000
            && panel == Panel::Closed
            && !pulsing
            && !interacting
            && self.hot == Hit::None
            && self.press.is_none()
            && self.notice.is_empty()
            && !moving;
        let interval = if interacting {
            12
        } else if sleeping {
            60
        } else {
            30
        };
        let paint_face = self.dirty || live && now.saturating_sub(self.painted) >= interval;
        if !paint_face && !art_changed {
            return Some(16);
        }
        let dpi = slot.dpi;
        let px = |dip: i32| (dip * dpi as i32 + 48) / 96;
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if panel != Panel::Closed
            && GetMonitorInfoW(MonitorFromWindow(parent, MONITOR_DEFAULTTONEAREST), &mut mi) == 0
        {
            return None;
        }
        let work = mi.rcMonitor;
        let gap = px(SHOULDER);
        let opens_up = y - work.top >= work.bottom - y - layout.h;
        let room_px = ((y - work.top).max(work.bottom - y - layout.h) - gap - px(6)).max(100);
        if panel == Panel::Player {
            self.track.view.room = (room_px * 96 / dpi.max(96) as i32).max(1);
        } else if panel == Panel::Computer {
            let to_dip = |n: i32| n * 96 / dpi.max(96) as i32;
            self.devices.fit(
                to_dip(px(456).min(work.right - work.left - 2 * px(6))),
                to_dip(room_px),
            );
        }
        self.track.view.volume_hud =
            panel == Panel::Closed && now < self.hud_until && self.track.mix.current.is_some();
        self.track.view.position = Some(self.timeline_position(now));
        let model = Model {
            track: &self.track,
            recording: record,
            count: self.tasks.0,
            done: self.tasks.1,
            overdue: self.tasks.2,
            hot: self.focused_hit().unwrap_or(self.hot),
            pressed: self.press.map_or(Hit::None, |v| v.1),
            motion: animate,
            panel,
            lyrics: self.lyrics_active(),
            notice: match self.waiting_for {
                Some(transport::Request {
                    track: id,
                    action: hit,
                    until,
                    ..
                }) if id == self.track.id
                    && self.notice.is_empty()
                    && panel == Panel::Player
                    && until.saturating_sub(now) <= 4280 =>
                {
                    match hit {
                        Hit::Queue if self.track.queue.is_empty() => "正在读取播放队列…",
                        Hit::Mode => "正在切换播放模式…",
                        _ => "",
                    }
                }
                _ if self.notice.is_empty() && panel == Panel::Player && self.qq_lyrics && self.track.qq_music() => {
                    self.display.qq_status(&self.track).unwrap_or("")
                }
                _ => self.notice,
            },
            devices: Some(&self.devices),
            transfer: self.transfer.details.as_ref(),
        };
        let view = self.view.as_mut()?;
        if paint_face {
            self.painted = now;
            let glance = self
                .display
                .glance(x + layout.w - layout.h / 2, y + layout.h / 2, now);
            view.attention(
                self.eye.held,
                self.animation.amount,
                glance,
                self.dragging.holds(now),
            );
            let dc = view.compact(layout, &model, now, idle, local, elapsed as f32)?;
            if !self
                .face
                .as_ref()?
                .present(dc, parent, [x, y, layout.w, layout.h])
            {
                return None;
            }
        }
        // The opaque child covers the entire open board. A wallpaper-only
        // tick needs one bitmap upload, not a second layered-window present.
        if art_changed && !self.dirty && self.animation.interactive(panel) {
            if let Some(b) = self
                .board
                .as_mut()
                .filter(|b| b.panel() == panel && b.dialog.is_none())
            {
                let [l, t, r, bottom] = self.area;
                let texture = self.wallpaper.frame(r - l, bottom - t);
                b.background(texture.as_ref(), true);
                return Some(if live { 32 } else { 78 });
            }
        }
        if panel != Panel::Closed
            && (self.dirty
                || art_changed
                || self.track.playing
                    && panel == Panel::Player
                    && now.saturating_sub(self.head) >= 500)
        {
            self.head = now;
            let pref = self
                .board
                .as_ref()
                .filter(|b| b.dialog.is_none() && b.panel() == panel)
                .map(|v| v.preferred)
                .unwrap_or((
                    if panel == Panel::Shelf { 574 } else { 456 },
                    panel.height(),
                ));
            let pref = match panel {
                Panel::Computer => (456, self.devices.height()),
                Panel::Player => (488, self.track.player_height()),
                _ => pref,
            };
            let requested = if panel == Panel::Todo {
                px(456).max(layout.w + px(60))
            } else {
                px(pref.0)
            };
            let inset = px(6);
            let width = requested.min(work.right - work.left - 2 * inset);
            let current = if animate
                && matches!(panel, Panel::Todo | Panel::Shelf)
                && self.animation.interactive(panel)
            {
                self.board
                    .as_ref()
                    .filter(|b| b.panel() == panel)
                    .and_then(|b| b.visible_height())
            } else {
                None
            };
            let target_height = px(pref.1).min(room_px);
            let closing_board = self.animation.target == Panel::Closed
                && matches!(panel, Panel::Todo | Panel::Shelf)
                && self.animation.height > 0;
            let height = if closing_board {
                // Closing mid-reflow must fold exactly the height last shown.
                self.animation.height.min(room_px)
            } else {
                current.map_or(target_height, |value| {
                    ((value.clamp(132., 610.) * slot.dpi as f32 / 96.).round() as i32).min(room_px)
                })
            };
            self.animation.reflowing = current.is_some() && height != target_height;

            let left = self
                .animation
                .left(self.anchor, width, px(22))
                .clamp(work.left + inset, work.right - width - inset);
            let top = if opens_up {
                y - gap - height
            } else {
                y + layout.h + gap
            };
            // A new shelf column changes width as well as height. Use the
            // existing contour handoff only when no live drag/editor owns it.
            if panel == Panel::Shelf
                && animate
                && self.animation.interactive(panel)
                && self.area[2] - self.area[0] != width
                && !self.dragging.holds(now)
                && self.board.as_ref().is_some_and(|b| {
                    b.panel() == Panel::Shelf
                        && b.ready()
                        && !b.holds_input()
                        && b.covers(self.area)
                })
            {
                self.animation.handoff = Some(self.animation.height as f32);
            }
            if self.animation.handoff.is_some() && self.animation.change.is_none() && animate {
                if let Some(outgoing) = self
                    .board
                    .as_mut()
                    .filter(|b| b.panel() != panel && b.covers(self.area))
                {
                    let previous = self.area;
                    view.refresh_board(previous, |dc| outgoing.preview(previous, dc));
                }
            }
            self.area = [left, top, left + width, top + height];
            if self.popup.is_none() {
                self.popup = Some(Surface::create(w, null_mut())?)
            }
            let area = self.area;
            let mut board = self.board.as_mut().filter(|b| b.panel() == panel);
            // sync_board needs the popup handle to bootstrap data. Do not
            // publish its empty default size while the worker is reading.
            let card = matches!(panel, Panel::Todo | Panel::Shelf);
            if card && !board.as_ref().is_some_and(|b| b.ready()) {
                if self.animation.target == Panel::Closed {
                    // A second click can cancel before the first model arrives.
                    // Never briefly present an empty surface on the way out.
                    self.animation.panel = Panel::Closed;
                    self.animation.amount = 0.;
                    self.animation.change = None;
                    self.popup = None;
                    view.clear_panel();
                    self.dirty = true;
                } else {
                    self.animation.at = now;
                    self.dirty = false;
                }
                return Some(16);
            }
            self.animation
                .prepare_change(view, self.anchor, area, dpi, now, animate);
            let handoff =
                self.animation.amount >= 1. && board.as_ref().is_some_and(|b| !b.covers(area));
            let mut copied = false;
            let wallpaper = self.wallpaper.frame(width, height);
            if let Some(b) = board.as_mut() {
                b.resize(width, height);
                b.background(wallpaper.as_ref(), art_changed);
            }
            // A fully open board owns hover, input and wallpaper repaints.
            // Replacing its backing with an empty contour here would expose
            // a blank frame when switching directly to another board.
            if !handoff
                && self.animation.interactive(panel)
                && board
                    .as_ref()
                    .is_some_and(|b| b.backed(self.anchor, area, dpi))
            {
                if self.dirty {
                    self.sync_access();
                }
                self.dirty = false;
                return Some(if live { 32 } else { 78 });
            }
            // Render the destination at its final resolution once. Only the
            // short-lived contour changes until the controls can take input.
            let staged = self
                .animation
                .change
                .as_ref()
                .is_some_and(ui::PanelChange::staged);
            let ready = if staged {
                None
            } else {
                if self.animation.reflowing {
                    view.reserve_board_rows(target_height - height);
                }
                Some(view.panel_with_board(
                    &model,
                    self.anchor,
                    area,
                    dpi,
                    self.animation.amount,
                    wallpaper.as_ref(),
                    |dc| {
                        copied = board.as_mut().is_some_and(|b| b.preview(area, dc));
                        copied
                    },
                )?)
            };
            // Never commit a bare contour over the last useful frame if a
            // window has just been resized and its backing isn't ready yet.
            if card
                && self.animation.amount > 0.28
                && !copied
                && !staged
                && board.as_ref().is_some_and(|b| b.ready())
            {
                self.dirty = true;
                return Some(16);
            }
            let (dc, bounds, reveal) = if let Some(change) = &mut self.animation.change {
                change.draw(view, now, self.animation.amount)?
            } else {
                ready?
            };
            #[cfg(test)]
            if handoff
                && self.animation.change.is_none()
                && std::env::var_os("MORI_TEST_HANDOFF").is_some()
            {
                let mut ink = 0;
                for dy in (8..44).step_by(2) {
                    for dx in (14..146).step_by(2) {
                        let rgb = GetPixel(dc, area[0] - bounds[0] + dx, area[1] - bounds[1] + dy);
                        if rgb != 0xffffffff && rgb & 255 > 110 && (rgb >> 8) & 255 > 110 {
                            ink += 1;
                        }
                    }
                }
                assert!(ink > 0, "empty content layer before child visibility");
                println!("handoff {panel:?}: title samples {ink}");
            }
            let popup = self.popup.as_ref()?;
            for (i, v) in reveal.into_iter().enumerate() {
                SetWindowLongW(popup.w, (i * 4) as i32, v);
            }
            if !popup.present(dc, null_mut(), bounds) {
                return None;
            }
            let revision = if panel == Panel::Computer {
                self.devices.control_revision()
            } else {
                self.track.id
            };
            self.presented = Some((panel, area, revision));
            self.revealed = reveal;
            bindings::island_presented(w, popup.w, panel as isize, self.anchor, reveal);
            if copied && self.animation.interactive(panel) {
                if let Some(board) = board {
                    board.presented(self.anchor, area, dpi, view, bounds);
                }
            }
        }
        if self.dirty {
            self.sync_access();
        }
        self.dirty = false;
        Some(if !live {
            78
        } else if sleeping {
            64
        } else {
            32
        })
    }
    unsafe fn click(
        &mut self,
        w: HWND,
        down: bool,
        right: bool,
        lp: isize,
        base: &std::path::Path,
    ) -> Hit {
        let p = event_point(lp);
        let hit = if self.face.as_ref().is_some_and(|s| s.w == w) {
            self.outside_drag = None;
            self.layout
                .hit(p.x - self.anchor[0], p.y - self.anchor[1], &self.track)
        } else if self.popup.as_ref().is_some_and(|s| s.w == w) {
            self.panel_hit(p)
        } else {
            return Hit::None;
        };
        self.dirty = true;
        if down {
            self.forget_focus();
            self.eye = Default::default();
            if hit == Hit::Eyes {
                self.eye.down = Some((millis(), right));
            } else if right {
                return Hit::None;
            }
            if let Hit::Control(serial, ControlHit::Scroll) = hit {
                let (_, y, _) = self.audio_point(p);
                if !self.devices.start_scroll(serial, y) {
                    return Hit::None;
                }
            }
            self.lyric_down = (self.lyrics_active() && hit == Hit::Lyrics).then_some(p);
            self.preview_audio(hit, p);
            self.press = Some((w, hit, self.track.id, self.recording));
            return Hit::None;
        }
        let Some((from, action, track, record)) = self.press.take() else {
            return Hit::None;
        };
        if matches!(action, Hit::Control(_, ControlHit::Scroll)) {
            if w == from && self.devices_active && !right {
                let (_, y, _) = self.audio_point(p);
                self.devices.drag_scroll(y);
            }
            self.devices.end_scroll();
            return Hit::None;
        }
        if action == Hit::Eyes {
            let now = millis();
            let valid =
                w == from && hit == action && record.map(|r| r.id) == self.recording.map(|r| r.id);
            let Some(event) =
                self.eye
                    .finish(now, self.motion && self.notice.is_empty(), right, valid)
            else {
                return Hit::None;
            };
            if let Some(view) = self.view.as_mut() {
                view.react(event, now);
            }
            self.moved = now;
            if event == ui::Reaction::Tap && self.recording.is_none() {
                self.animation.dismiss(now);
                // A short tap can launch before the hover delay. Keep the
                // eyes folded until departure, even if a different panel
                // happened to be open when the press began.
                self.animation.hover = Panel::Computer;
                return Hit::Eyes;
            }
            return Hit::None;
        }
        if right {
            return Hit::None;
        }
        if let Some(origin) = self.lyric_down.take() {
            if action == Hit::Lyrics && from == w && self.lyrics_active() && track == self.track.id {
                let dpi = self.slot.map_or(96, |s| s.dpi);
                if self.display.preview(origin, p, dpi) {
                    let mut bar: RECT = zeroed();
                    let on_bar = self.slot.is_some_and(|s| {
                        GetWindowRect(s.bar as HWND, &mut bar) != 0
                            && inside([bar.left, bar.top, bar.right, bar.bottom], p)
                    });
                    let location = if on_bar {
                        Some(None)
                    } else if inside(self.area, p) {
                        None
                    } else {
                        lyrics::Pin::from_point(p).map(Some)
                    };
                    if let Some(pin) = location {
                        if pin.unwrap_or_default().save(base) {
                            self.lyric_pin = pin;
                        } else {
                            self.notice = "歌词位置未保存";
                            self.until = millis() + 2000;
                        }
                    }
                    self.display.relocate();
                    return Hit::None;
                }
            }
            if self.display.dragging {
                self.display.relocate();
                return Hit::None;
            }
        }
        self.track.view.scrub = None;
        if action == Hit::ScrollAudio && w == from && track == self.track.id {
            self.preview_audio(action, p);
        }
        self.track.view.thumb = None;
        let hit = if matches!(action, Hit::Gain(_) | Hit::Seek | Hit::ScrollAudio) {
            action
        } else {
            hit
        };
        if w != from
            || hit != action
            || (media_action(action) && track != self.track.id)
            || !same_recording_controls(record, self.recording)
        {
            return Hit::None;
        }
        self.activate(w, hit, p, base)
    }
    unsafe fn activate(&mut self, w: HWND, hit: Hit, p: POINT, base: &std::path::Path) -> Hit {
        let track = self.track.id;
        match hit {
            Hit::Control(serial, action) => self.devices.apply(serial, action),
            Hit::Close => self.animation.dismiss(millis()),
            Hit::Home => {
                self.animation.dismiss(millis());
                return Hit::Home;
            }
            Hit::Gain(id) => self.send_gain(track, id, self.gain_at(w, id, p)),
            Hit::Mute(id) | Hit::Focus(id) => {
                self.send(source::Command::Control(track, hit, self.gain_at(w, id, p)));
            }
            Hit::ScrollAudio => {}
            Hit::Solo(_) => self.send(source::Command::Control(track, hit, 0.)),
            Hit::Music => {
                if self.animation.target == Panel::Player && !self.track.view.peek {
                    self.animation.dismiss(millis());
                } else {
                    self.track.view.peek = false;
                    self.suppress_peek = false;
                    self.hud_until = 0;
                    self.animation.press_panel(Panel::Player, millis());
                }
            }
            Hit::Transfer(ticket) if self.transfer.current.ticket() == ticket => {
                self.animation.press_panel(Panel::Transfer, millis());
            }
            Hit::Shelf => self.animation.press_panel(Panel::Shelf, millis()),
            Hit::Tasks => self.animation.press_panel(Panel::Todo, millis()),
            Hit::Play
            | Hit::Previous
            | Hit::Next
            | Hit::Seek
            | Hit::Queue
            | Hit::Mode
            | Hit::SelectSong(_) => {
                if hit == Hit::Queue && self.waiting_for.is_none() {
                    self.track.view.peek = false;
                }
                let (x, _, width) = self.audio_point(p);
                let ratio = if hit == Hit::Seek {
                    self.track.seek_position(x, width)
                } else {
                    0.
                };
                self.issue_transport(hit, ratio);
            }
            Hit::Lyrics => {
                let qq = self.track.qq_music();
                if !self.track.supports_lyrics() || !(qq || self.netease) {
                    return Hit::None;
                }
                let enabled = if qq { &mut self.qq_lyrics } else { &mut self.lyrics };
                *enabled = !*enabled;
                self.notice = "";
                if !lyrics::set_enabled(base, qq, *enabled) {
                    self.notice = "歌词开关未保存";
                    self.until = millis() + 2000;
                }
                if !*enabled {
                    self.display.reset()
                }
            }
            _ => return hit,
        }
        Hit::None
    }
}
impl Host {
    // Settle passive previews before BitBlt. Never dismiss a pinned board,
    // a drag, an editor, or an in-progress system pairing prompt for a shot.
    pub(super) unsafe fn prepare_island_capture(&self) -> bool {
        let Ok(mut state) = self.island.try_borrow_mut() else {
            return false;
        };
        let lyrics = state.display.hide_for_capture();
        if state.popup.is_none()
            || state.press.is_some()
            || state.dragging.engaged()
            || state.animation.panel == Panel::Computer && state.devices.pairing_in_progress()
            || state
                .board
                .as_mut()
                .is_some_and(|b| !b.can_dismiss_outside())
        {
            return lyrics;
        }
        state.forget_focus();
        state.dragging.end_grace();
        let now = millis();
        let panel = state.animation.panel;
        state.animation.dismiss(now);
        state.animation.visit_for(panel, now, false, 0);
        state.retire_board();
        state.popup = None;
        state.presented = None;
        if let Some(view) = state.view.as_mut() {
            view.clear_panel();
        }
        state.dirty = true;
        if state.source.is_some() {
            SetTimer(self.hwnd, STEP, 16, None);
        }
        true
    }
    pub(super) unsafe fn yield_island(&self) {
        let Some((w, panel)) = self
            .island
            .try_borrow()
            .ok()
            .and_then(|s| s.popup.as_ref().map(|p| (p.w, s.animation.target as isize)))
        else {
            return;
        };
        self.island_outside(w, panel);
    }
    pub(super) unsafe fn island_outside(&self, from: HWND, panel: isize) {
        if self.locked.get() {
            return;
        }
        let Ok(mut state) = self.island.try_borrow_mut() else {
            return;
        };
        let now = millis();
        if state.animation.target == Panel::Closed
            || state.animation.target as isize != panel
            || state.popup.as_ref().is_none_or(|s| s.w != from)
            // Confirming Windows' own pairing prompt is an outside click.
            // After the attempt resolves a click may dismiss the result.
            || state.animation.target==Panel::Computer && state.devices.pairing_in_progress()
            || state.press.is_some()
            || state.dragging.engaged()
            || state
                .board
                .as_mut()
                .is_some_and(|b| !b.can_dismiss_outside())
        {
            return;
        }
        state.forget_focus();
        state.dragging.end_grace();
        state.animation.dismiss(now);
        state.dirty = true;
        drop(state);
        self.island_tick();
    }

    pub(super) fn island_release_capture(&self, surface: HWND) {
        let mut state = self.island.borrow_mut();
        if state.press.is_some_and(|(w, ..)| w == surface) {
            state.press = None;
            state.devices.end_scroll();
            if state.eye.held {
                if let Some(view) = &mut state.view {
                    view.react(ui::Reaction::Release, millis());
                }
            }
            state.eye = Default::default();
            state.lyric_down = None;
            if state.display.dragging {
                state.display.relocate();
            }
            state.track.view.scrub = None;
            state.track.view.thumb = None;
            state.dirty = true;
        }
    }
    pub(super) fn device_event(&self, epoch: usize, wheel: Option<isize>) {
        if self.locked.get() {
            return;
        }
        let mut state = self.island.borrow_mut();
        let Some(value) = wheel else {
            if state.devices_active && state.devices.update(epoch) && !state.dirty {
                state.dirty = true;
                unsafe {
                    SetTimer(self.hwnd, STEP, 1, None);
                }
            }
            return;
        };
        if state.press.is_some() {
            return;
        }
        let p = POINT {
            x: value as i16 as i32,
            y: (value >> 16) as i16 as i32,
        };
        let delta = ((value as i64) >> 32) as i16 as i32;
        if delta == 0 {
            return;
        }
        let popup = state.popup.as_ref().is_some_and(|s| s.w as usize == epoch);
        let face = state.face.as_ref().is_some_and(|s| s.w as usize == epoch);
        let (hit, y) = if popup
            && inside(state.area, p)
            && state.animation.interactive(state.animation.panel)
        {
            if state.devices_active {
                let (_, y, _) = state.audio_point(p);
                if state.devices.wheel_at(delta, y) && !state.dirty {
                    state.dirty = true;
                    unsafe {
                        SetTimer(self.hwnd, STEP, 1, None);
                    }
                }
                return;
            }
            if !state.mixing {
                return;
            }
            (state.panel_hit(p), Some(state.audio_point(p).1))
        } else if face && inside(state.anchor, p) {
            let h = state
                .layout
                .hit(p.x - state.anchor[0], p.y - state.anchor[1], &state.track);
            if !matches!(h, Hit::Music | Hit::Play | Hit::Gain(_) | Hit::Mute(_))
                || state.track.mix.current.is_none()
            {
                return;
            }
            if state.animation.panel == Panel::Closed {
                state.suppress_peek = true;
                state.hud_until = millis() + 1350;
            }
            (h, None)
        } else {
            return;
        };
        let track = state.track.id;
        let scroll = state.track.view.scroll;
        if let Some((id, next)) = state.track.wheel_audio(hit, delta, y) {
            state.send_gain(track, id, next);
        }
        if y.is_none() || scroll != state.track.view.scroll {
            state.dirty = true;
        }
    }
    pub(super) unsafe fn relocate_island(&self, lost: HWND) {
        if self.locked.get() {
            return;
        }
        let Ok(mut state) = self.island.try_borrow_mut() else {
            SetTimer(self.hwnd, STEP, 32, None);
            return;
        };
        if !lost.is_null() {
            // Ignore notifications queued for an already retired surface.
            if ![&state.face, &state.popup]
                .into_iter()
                .flatten()
                .any(|s| s.w == lost)
                || GetWindowLongPtrW(lost, GWLP_USERDATA) == self.hwnd as isize
            {
                return;
            }
            state.clear();
            state.slot = None;
        }
        if state.source.is_some() {
            if let Some(face) = state.face.as_mut() {
                if let Some(clock) = face.clock.as_mut() {
                    clock.refresh_period(face.w, true);
                }
            }
            state.send(source::Command::Locate);
            state.dirty = true;
            SetTimer(self.hwnd, STEP, 32, None);
        }
    }
    pub(super) unsafe fn start_island(&self) {
        if cfg!(test) || self.locked.get() {
            return;
        }
        let Some(source) = source::Source::spawn() else {
            return;
        };
        self.island.replace(Island {
            source: Some(source),
            lyrics: lyrics::enabled(&self.profile_base, false),
            qq_lyrics: lyrics::enabled(&self.profile_base, true),
            lyric_pin: lyrics::Pin::read(&self.profile_base),
            ..Default::default()
        });
        SetTimer(self.hwnd, STEP, 80, None);
    }
    pub(super) unsafe fn stop_island(&self) {
        KillTimer(self.hwnd, STEP);
        self.island.take();
    }
    pub(super) unsafe fn island_wake(&self, from: HWND, frame: bool) {
        let Ok(mut state) = self.island.try_borrow_mut() else {
            return;
        };
        if frame {
            // A media-only resize and lyric frames use the same clock as
            // panel travel. Consume the outstanding deadline for any of them.
            let Some(clock) = state
                .face
                .as_mut()
                .filter(|s| s.w == from)
                .and_then(|s| s.clock.as_mut())
            else {
                return;
            };
            if !clock.take_pending() {
                return;
            }
        } else if state.animation.moving()
            || ![&state.face, &state.popup]
                .into_iter()
                .any(|s| s.as_ref().is_some_and(|s| s.w == from))
        {
            return;
        }
        drop(state);
        self.island_tick()
    }
    pub(super) unsafe fn island_tick(&self) {
        let w = self.hwnd;
        KillTimer(w, STEP);
        if self.locked.get() {
            return;
        }
        let Ok(mut state) = self.island.try_borrow_mut() else {
            SetTimer(w, STEP, 100, None);
            return;
        };
        if state.source.is_none() {
            return;
        }
        let start = Instant::now();
        let now = millis();
        state.drain(now);
        let rec = self.screen.recording();
        let (motion, style, level, preview, adjusting) = {
            let a = self.app.borrow();
            state.transfer_sample(&a, now, a.motion && rec.is_none());
            let prefs = &a.preferences;
            let light = prefs.light.value(prefs.run.panel_light);
            let preview = light.is_some_and(|(id, _)| prefs.light.showing(id))
                && a.route.page == Page::Settings
                && a.panel.is_none()
                && rec.is_none()
                && !self.screen.active()
                && !a.switching
                && !self.locked.get();
            (
                a.motion,
                prefs.run.wallpaper,
                light.map_or(50, |(_, v)| v),
                preview,
                prefs.light.dragging(),
            )
        };
        state.wallpaper.configure(style);
        state.wallpaper.adjust(level);
        state.light_preview = preview;
        let lyrics_active = state.lyrics_active();
        if lyrics_active && rec.is_none() && !self.screen.active() {
            let position = state.position(now);
            let island = &mut *state;
            if let Some(note) = island.display.update(
                &island.track,
                island.netease,
                position,
                now,
                motion,
                now.saturating_sub(island.sampled) <= 2500,
                if island.popup.is_some() {
                    island.area
                } else {
                    [0; 4]
                },
                island.lyric_pin,
            ) {
                island.notice = note;
                island.until = if note.is_empty() { 0 } else { now + 3300 };
                island.dirty = true;
            }
        } else if !lyrics_active {
            let keep_qq = state.qq_lyrics;
            state.display.inactive(keep_qq, now)
        } else {
            state.display.hide()
        }
        let result = if self.dock.borrow().occupied() {
            None
        } else {
            state.draw(w, now, motion, rec, &self.profile_base)
        };
        if result.is_none() {
            state.clear()
        }
        if self.dock.borrow().waiting() && !state.needs_slot(now) {
            self.dock.borrow_mut().resume(w);
        }
        self.screen
            .dock_recording(result.is_some() && rec.is_some());
        // Anchor transitions to the start of the frame instead of adding
        // a coarse timer delay to every paint. The taskbar child owns this
        // clock, so main-window animation can run or stop independently.
        let waiting_for_content = matches!(state.animation.target, Panel::Todo | Panel::Shelf)
            && !state
                .board
                .as_ref()
                .is_some_and(|b| b.panel() == state.animation.target && b.ready());
        let moving = motion
            && !waiting_for_content
            && (state.animation.moving()
                || state.transfer.moving()
                || state.view.as_ref().is_some_and(View::media_moving));
        let gif_wait = state.wallpaper.frame_wait(now);
        let animate_art = state.wallpaper.playing() && gif_wait.is_none();
        let active_score = lyrics_active
            && state.track.playing
            && motion
            && rec.is_none()
            && !self.screen.active();
        let animate_score = active_score
            && now.saturating_sub(state.sampled) <= 2500
            && state.display.interval() == 16;
        let responding = state.press.is_some_and(|(_, hit, _, _)| {
            matches!(
                hit,
                Hit::Gain(_)
                    | Hit::Seek
                    | Hit::ScrollAudio
                    | Hit::Control(_, ControlHit::Scroll)
                    | Hit::Lyrics
                    | Hit::Eyes
            )
        }) || motion && state.view.as_ref().is_some_and(View::responding);
        let wait = if responding || adjusting {
            16
        } else {
            result.unwrap_or(360)
        };
        let wait = state.animation.wake_delay(now, wait);
        let animate_input =
            motion && responding && !waiting_for_content && !state.display.yielding();
        let wait = if active_score {
            wait.min(state.display.interval())
        } else {
            wait
        };
        if let Some(face) = state.face.as_mut() {
            let hwnd = face.w;
            // Share the existing frame deadline while eyes respond or a
            // control is held. A coarse WM_TIMER otherwise adds draw time
            // to every frame. Yield this clock again at rest.
            if moving || animate_art || animate_score || animate_input || adjusting {
                face.clock
                    .get_or_insert_with(|| FrameClock::new(hwnd))
                    .schedule_at_least(
                        hwnd,
                        start,
                        if moving {
                            Duration::ZERO
                        } else {
                            Duration::from_micros(16667)
                        },
                    );
                drop(state);
                self.boards();
                return;
            }
            if let Some(delay) = gif_wait.filter(|&delay| delay <= wait) {
                face.clock
                    .get_or_insert_with(|| FrameClock::new(hwnd))
                    .schedule_once(hwnd, start + Duration::from_millis(delay.into()));
                drop(state);
                self.boards();
                return;
            }
            if let Some(clock) = &mut face.clock {
                clock.cancel(hwnd);
            }
        }
        SetTimer(w, STEP, wait, None);
        drop(state);
        self.boards();
    }
    pub(super) unsafe fn island_press(&self, from: HWND, down: bool, right: bool, lp: isize) {
        if self.locked.get() {
            return;
        }
        let (action, rec) = {
            let mut state = self.island.borrow_mut();
            (
                state.click(from, down, right, lp, &self.profile_base),
                state.recording,
            )
        };
        self.island_dispatch(action, rec)
    }
    unsafe fn island_dispatch(&self, action: Hit, rec: Option<Recording>) {
        match action {
            Hit::FileRecords(_) | Hit::PreviewFile(_) | Hit::CancelFile(_) | Hit::RetryFile(_) => {
                self.transfer_action(action)
            }
            Hit::Eyes => self.toggle_launcher(),
            Hit::Home | Hit::Tasks => {
                self.reveal(true);
                if action == Hit::Tasks {
                    self.select(Action::Page(Page::Todo));
                    self.select(Action::Today)
                }
            }
            Hit::Exit => {
                DestroyWindow(self.hwnd);
                return;
            }
            _ => {
                if let Some(v) = rec {
                    self.screen.control_recording(v, action)
                }
            }
        }
        self.island_tick();
    }
    pub(super) fn island_tasks(&self, a: &App) {
        let tally = (a.today_counts.0, a.today_counts.1, a.has_overdue);
        if let Ok(mut state) = self.island.try_borrow_mut() {
            state.task_input.retain(&a.book.current, a.today);
            if tally != state.tasks {
                if state.tasks.0 > 0
                    && tally.0 == 0
                    && a.loaded
                    && !a.switching
                    && state.recording.is_none()
                    && state.notice.is_empty()
                {
                    if let Some(view) = &mut state.view {
                        view.react(ui::Reaction::Cleared, millis());
                    }
                }
                state.tasks = tally;
                state.dirty = true
            }
        }
    }
}
