//! Desktop shortcuts and launcher press ownership. Inputs are normalized to
//! Ctrl, Return or "other" by the host. This module has no access to key text.
//! No system call or host callback is made under the mailbox lock.
use std::sync::{Mutex, MutexGuard};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    UI::WindowsAndMessaging::{IsWindow, KillTimer, SetTimer},
};

#[repr(C)]
#[derive(Default)]
pub struct Tap {
    start: u64,
    last: u64,
    down: u32,
    valid: u32,
}

impl Tap {
    fn key(&mut self, ctrl: bool, pressed: bool, now: u64, discard: bool) -> bool {
        if discard {
            *self = Self::default();
            return false;
        }
        if !ctrl {
            if pressed {
                self.valid = 0;
                self.last = 0;
            }
            return false;
        }
        if pressed {
            if self.down == 0 {
                self.down = 1;
                self.valid = 1;
                self.start = now;
            }
            return false;
        }
        if self.down == 0 {
            return false;
        }
        self.down = 0;
        if self.valid == 0 || now.wrapping_sub(self.start) > 250 {
            self.last = 0;
            return false;
        }
        self.valid = 0;
        let toggle = self.last != 0 && now.wrapping_sub(self.last) <= 350;
        self.last = if toggle { 0 } else { now };
        toggle
    }
}

#[no_mangle]
pub extern "C" fn mori_ctrl_tap(
    state: &mut Tap,
    ctrl: i32,
    down: i32,
    now: u64,
    discard: i32,
) -> i32 {
    state.key(ctrl != 0, down != 0, now, discard != 0) as i32
}

const PASS: i32 = 0;
const CONSUME: i32 = 1;
const SUBMIT: i32 = 2;
const TOGGLE: i32 = 4;
const DEFERRED: i32 = 8;

fn press(held: &mut i32, down: bool, allowed: bool) -> i32 {
    if *held != 0 {
        if !down {
            *held = 0
        }
        CONSUME
    } else if down && allowed {
        *held = 1;
        SUBMIT
    } else {
        PASS
    }
}

#[no_mangle]
pub extern "C" fn mori_enter_press(state: &mut i32, down: i32, allowed: i32) -> i32 {
    press(state, down != 0, allowed != 0)
}

#[repr(C)]
#[derive(Default)]
pub struct View {
    held: i32,
    composing: i32,
    ended: i32,
    ended_at: u32,
    pressed_at: u32,
}

#[no_mangle]
pub extern "C" fn mori_enter_view(
    state: &mut View,
    down: i32,
    repeat: i32,
    allowed: i32,
    composing: i32,
    time: u32,
) -> i32 {
    let first = down != 0 && repeat == 0;
    // The key-up of a handled Return may have gone to the global input
    // thread after hiding. Only a different, non-repeated press starts over.
    if first && time != state.pressed_at {
        state.held = 0;
    }
    let confirm =
        state.composing != 0 || composing != 0 || (state.ended != 0 && time == state.ended_at);
    if down != 0 && repeat != 0 && allowed != 0 && !confirm && state.held == 0 {
        return CONSUME;
    }
    let action = press(
        &mut state.held,
        down != 0,
        first && allowed != 0 && !confirm,
    );
    if action == SUBMIT {
        state.pressed_at = time;
    }
    action
}

#[no_mangle]
pub extern "C" fn mori_launcher_outside(
    visible: i32,
    bounds: RECT,
    x: i32,
    y: i32,
    ime: i32,
) -> i32 {
    (visible != 0
        && ime == 0
        && bounds.left < bounds.right
        && bounds.top < bounds.bottom
        && (x < bounds.left || x >= bounds.right || y < bounds.top || y >= bounds.bottom))
        as i32
}

#[repr(C)]
pub struct Recovery {
    ticket: u64,
    foreground: usize,
    armed: i32,
}

#[no_mangle]
pub extern "C" fn mori_launcher_recover(
    state: &mut Recovery,
    ticket: u64,
    current: u64,
    foreground: usize,
    visible: i32,
) -> i32 {
    if state.armed == 0
        || visible != 0
        || ticket != state.ticket
        || ticket != current
        || foreground != state.foreground
    {
        return 0;
    }
    state.armed = 0;
    1
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Context {
    enabled: u8,
    double_ctrl: u8,
    enter_ready: u8,
    composing: u8,
    launcher: usize,
    island: usize,
    lifetime: u64,
    presentation: u64,
    epoch: u64,
    enter_ticket: u64,
    fresh_at: u64,
}
impl Context {
    fn same_window(self, other: Self) -> bool {
        self.launcher == other.launcher
            && self.lifetime == other.lifetime
            && self.presentation == other.presentation
    }
    fn same_item(self, other: Self) -> bool {
        self.same_window(other)
            && self.epoch == other.epoch
            && self.enter_ticket == other.enter_ticket
    }
}

#[derive(Clone, Copy)]
struct Return {
    scope: Context,
    time: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Activity {
    scope: Context,
    pointer: i32,
    x: i32,
    y: i32,
}

#[derive(Default)]
struct State {
    context: Context,
    activity: Option<Activity>,
    pending: Option<Return>,
    policy: Policy,
}

#[derive(Default)]
struct Policy {
    tap: Tap,
    held: i32,
    last: Context,
    pristine: bool,
    initial: Option<Return>,
    ambiguous: bool,
    down: bool,
    deferred: Option<Return>,
}

impl Policy {
    fn key(
        &mut self,
        scope: Context,
        key: u32,
        down: bool,
        now: u64,
        cancel_tap: bool,
        allow_view: bool,
        time: u32,
    ) -> i32 {
        if !self.last.same_window(scope) {
            self.pristine = true;
        }
        if down && key != 2 {
            self.pristine = false;
        }
        let old = std::mem::replace(&mut self.last, scope);
        if (scope.enabled, scope.double_ctrl, scope.epoch)
            != (old.enabled, old.double_ctrl, old.epoch)
        {
            self.tap = Tap::default();
        }
        let active = scope.enabled != 0;
        if active && scope.double_ctrl != 0 && self.tap.key(key == 1, down, now, cancel_tap) {
            return TOGGLE;
        }
        if key != 2 {
            return PASS;
        }
        if down && !self.down {
            self.ambiguous = self.initial.is_some_and(|r| r.time == time);
            self.initial = Some(Return { scope, time });
        }
        self.down = down;
        let allowed = self.pristine
            && active
            && scope.enter_ready != 0
            && scope.launcher != 0
            && scope.composing == 0
            && allow_view;
        let action = press(&mut self.held, down, allowed);
        if !down && self.deferred.is_some() {
            action | DEFERRED
        } else {
            action
        }
    }

    fn claim(&mut self, current: Context, request: Return) -> bool {
        if current.enabled == 0 || !current.same_item(request.scope) {
            return false;
        }
        if let Some(start) = self.initial {
            let same_press = !self.ambiguous && start.time == request.time;
            if same_press && !start.scope.same_item(request.scope) {
                return false;
            }
            if self.down {
                if !same_press {
                    self.deferred = Some(request);
                    return false;
                }
                self.held = 1;
            }
        }
        true
    }
}

pub struct Input(Mutex<State>);
impl Input {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[no_mangle]
pub extern "C" fn mori_input_new() -> *mut Input {
    Box::into_raw(Box::new(Input(Mutex::new(State {
        context: Context {
            enabled: 1,
            double_ctrl: 1,
            ..Default::default()
        },
        ..Default::default()
    }))))
}

#[no_mangle]
pub unsafe extern "C" fn mori_input_drop(input: *mut Input) {
    drop(Box::from_raw(input));
}

#[no_mangle]
pub extern "C" fn mori_input_reset(input: &Input) {
    let mut s = input.state();
    s.policy = Policy::default();
    s.activity = None;
    s.pending = None;
}

#[no_mangle]
pub extern "C" fn mori_input_publish(input: &Input, ctx: &Context) {
    input.state().context = *ctx;
}

#[no_mangle]
pub extern "C" fn mori_input_snapshot(input: &Input, out: &mut Context) {
    *out = input.state().context;
}

#[no_mangle]
pub extern "C" fn mori_input_key(
    input: &Input,
    ctx: &Context,
    key: u32,
    down: i32,
    now: u64,
    discard: i32,
    allow_view: i32,
    clock: u64,
    time: u32,
) -> i32 {
    // Never query IMM from the worker. Ignore old UI snapshots even when a
    // desktop service call has blocked refresh of the visible launcher.
    let fresh = ctx.fresh_at != 0 && clock.wrapping_sub(ctx.fresh_at) <= 120;
    input.state().policy.key(
        *ctx,
        key,
        down != 0,
        now,
        discard != 0,
        allow_view != 0 && fresh,
        time,
    )
}

#[no_mangle]
pub extern "C" fn mori_input_reject(input: &Input) {
    input.state().policy.held = 0;
}

#[no_mangle]
pub extern "C" fn mori_input_pointer(input: &Input, ctx: &Context) {
    let mut s = input.state();
    s.policy.last = *ctx;
    s.policy.pristine = false;
    s.policy.tap = Tap::default();
}

#[no_mangle]
pub extern "C" fn mori_input_activity(
    input: &Input,
    ctx: &Context,
    has_point: i32,
    x: i32,
    y: i32,
) -> i32 {
    if ctx.enabled == 0 || ctx.launcher == 0 {
        return 0;
    }
    let mut s = input.state();
    let first = s.activity.is_none();
    let event = s.activity.get_or_insert_with(Activity::default);
    if !event.scope.same_window(*ctx) || event.scope.epoch != ctx.epoch || first {
        *event = Activity {
            scope: *ctx,
            ..Default::default()
        };
    }
    if has_point != 0 {
        event.pointer = 1;
        event.x = x;
        event.y = y;
    }
    first as i32
}

#[no_mangle]
pub extern "C" fn mori_input_take_activity(input: &Input, out: &mut Activity) -> i32 {
    if let Some(item) = input.state().activity.take() {
        *out = item;
        1
    } else {
        0
    }
}

#[no_mangle]
pub extern "C" fn mori_input_queue(input: &Input, ctx: &Context, time: u32) -> i32 {
    if ctx.enabled == 0 || ctx.launcher == 0 {
        return -1;
    }
    input
        .state()
        .pending
        .replace(Return { scope: *ctx, time })
        .is_none() as i32
}

#[no_mangle]
pub extern "C" fn mori_input_cancel(input: &Input) {
    input.state().pending = None;
}

#[no_mangle]
pub extern "C" fn mori_input_resolve(input: &Input, out: &mut Context) -> i32 {
    let mut s = input.state();
    let Some(item) = s.pending.take() else {
        return 0;
    };
    let current = s.context;
    if !s.policy.claim(current, item) {
        return 0;
    }
    *out = item.scope;
    1
}

#[no_mangle]
pub extern "C" fn mori_input_deferred(input: &Input, ctx: &mut Context, time: &mut u32) -> i32 {
    let Some(request) = input.state().policy.deferred.take() else {
        return 0;
    };
    *ctx = request.scope;
    *time = request.time;
    1
}

#[no_mangle]
pub unsafe extern "C" fn mori_desktop_tick(
    hwnd: HWND,
    timer: usize,
    current: u32,
    active: i32,
) -> u32 {
    let requested = if active < 0 || hwnd.is_null() || IsWindow(hwnd) == 0 {
        0
    } else if active > 0 {
        50
    } else {
        1000
    };
    if current == requested {
        return current;
    }
    if current != 0 {
        KillTimer(hwnd, timer);
    }
    if requested == 0 || SetTimer(hwnd, timer, requested, None) == 0 {
        0
    } else {
        requested
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snapshot_boundary_and_reissued_tickets() {
        let input = Input(Mutex::new(State::default()));
        let mut c = Context {
            enabled: 1,
            launcher: 10,
            lifetime: 7,
            presentation: 1,
            enter_ready: 1,
            enter_ticket: 1,
            fresh_at: 55,
            ..Default::default()
        };
        assert_eq!(mori_input_key(&input, &c, 2, 1, 100, 0, 1, 176, 100), PASS);
        assert_eq!(mori_input_key(&input, &c, 2, 0, 101, 0, 1, 176, 101), PASS);
        assert_eq!(
            mori_input_key(&input, &c, 2, 1, 102, 0, 1, 175, 102),
            SUBMIT
        );
        c.enter_ticket += 1;
        mori_input_publish(&input, &c);
        assert_eq!(mori_input_queue(&input, &c, 102), 1);
        assert_eq!(mori_input_resolve(&input, &mut Context::default()), 0);
    }
}
