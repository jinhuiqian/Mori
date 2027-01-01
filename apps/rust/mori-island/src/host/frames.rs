//! One demand-driven compositor clock for the dock, overlays and lyrics.
//! A hidden strip parks the worker. Dragging an external app never waits
//! for DWM just to check pointer release.
use std::{
    ptr::{null, null_mut},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    Graphics::Dwm::DwmFlush,
    System::Threading::*,
    UI::WindowsAndMessaging::PostMessageW,
};

#[derive(Default)]
#[repr(C)]
pub struct Intent {
    entering: bool,
    exiting: bool,
    visible: bool,
    motion: bool,
    panel: bool,
    transfer: bool,
    recording: bool,
    blink: bool,
    opening: bool,
    closing: bool,
    reading: bool,
    equalizer: bool,
    background: bool,
    eyes: bool,
    sleep: bool,
    moving: bool,
    hot: bool,
    holding: bool,
}
const _: () = assert!(std::mem::size_of::<Intent>() == 18);
#[derive(Default, Clone, Copy, PartialEq)]
struct Mode {
    run: bool,
    steady: bool,
    sleep: bool,
    background: bool,
}
impl Intent {
    fn mode(&self) -> Mode {
        let transition = self.motion
            || self.panel
            || self.transfer
            || self.recording
            || self.entering
            || self.exiting
            || self.blink
            || self.opening
            || self.closing;
        let paced = self.reading || self.equalizer;
        let drawable = self.visible || self.entering || self.exiting;
        let pause = self.moving && !transition;
        let run = drawable && !pause && (transition || self.eyes || paced || self.background);
        let sleep = !transition && !paced && !self.background && self.eyes && self.sleep;
        let steady = run && !transition && (!self.hot || self.background) && !self.holding;
        Mode {
            run,
            steady,
            sleep,
            background: self.background,
        }
    }
}
impl Mode {
    fn wallpaper(self) -> bool {
        self.steady && self.background
    }
    fn interval(self, yielding: bool) -> Duration {
        Duration::from_millis(if yielding {
            32
        } else if self.sleep {
            60
        } else if self.steady {
            16
        } else {
            5
        })
    }
}

struct Timer(HANDLE);
impl Timer {
    fn new() -> Self {
        Self(unsafe {
            CreateWaitableTimerExW(
                null(),
                null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE,
            )
        })
    }
    fn wait(&self, duration: Duration) -> bool {
        if self.0.is_null() {
            return false;
        }
        let due = -((duration.as_nanos() / 100).max(1) as i64);
        if unsafe { SetWaitableTimer(self.0, &due, 0, None, null(), 0) } == 0 {
            return false;
        }
        unsafe {
            WaitForSingleObject(self.0, 20);
        }
        true
    }
}
impl Drop for Timer {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}
#[derive(Default)]
struct Timing {
    mode: Mode,
    shell_until: Option<Instant>,
    stop: bool,
}
impl Timing {
    fn shell(&self) -> bool {
        self.shell_until.is_some_and(|t| t > Instant::now())
    }
}
struct Pacer {
    hwnd: usize,
    paint: u32,
    stack: u32,
    timing: Mutex<Timing>,
    wake: Condvar,
    paint_pending: AtomicBool,
    stack_pending: AtomicBool,
    yielding: AtomicBool,
}
impl Pacer {
    fn post(&self, pending: &AtomicBool, message: u32) {
        if !pending.swap(true, Ordering::AcqRel)
            && unsafe { PostMessageW(self.hwnd as _, message, 0, 0) } == 0
        {
            pending.store(false, Ordering::Release);
        }
    }
    fn run(&self) {
        const PERIOD: Duration = Duration::from_micros(16667);
        let timer = Timer::new();
        let mut paint_due = Instant::now();
        let mut wallpaper_due = Instant::now();
        let mut state = self.timing.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            state = self
                .wake
                .wait_while(state, |s| !s.stop && !s.mode.run && !s.shell())
                .unwrap_or_else(|e| e.into_inner());
            if state.stop {
                break;
            }
            if !timer.0.is_null() && state.shell() {
                drop(state);
                if !timer.wait(Duration::from_millis(1)) {
                    thread::sleep(Duration::from_millis(2));
                }
                state = self.timing.lock().unwrap_or_else(|e| e.into_inner());
                if state.stop {
                    break;
                }
                self.post(&self.stack_pending, self.stack);
                let now = Instant::now();
                if state.mode.run && now >= paint_due {
                    paint_due = now + Duration::from_millis(10);
                    self.post(&self.paint_pending, self.paint);
                }
                continue;
            }
            let mode = state.mode;
            drop(state);
            let moving = mode.steady && !mode.wallpaper() && self.yielding.load(Ordering::Relaxed);
            let start = Instant::now();
            let deadline = if mode.wallpaper() {
                if wallpaper_due <= start || wallpaper_due > start + PERIOD {
                    wallpaper_due = start + PERIOD;
                }
                wallpaper_due
            } else {
                wallpaper_due = start;
                start + mode.interval(moving)
            };
            if !moving {
                unsafe {
                    DwmFlush();
                }
            }
            if mode.wallpaper() {
                let left = deadline.saturating_duration_since(Instant::now());
                if !left.is_zero() {
                    timer.wait(left);
                }
                wallpaper_due += PERIOD;
            }
            state = self.timing.lock().unwrap_or_else(|e| e.into_inner());
            let wait = deadline.saturating_duration_since(Instant::now());
            if !wait.is_zero() {
                (state, _) = self
                    .wake
                    .wait_timeout_while(state, wait, |s| {
                        !s.stop
                            && s.mode.run
                            && (!mode.steady || s.mode.steady)
                            && (!mode.sleep || s.mode.sleep)
                            && mode.wallpaper() == s.mode.wallpaper()
                            && !s.shell()
                    })
                    .unwrap_or_else(|e| e.into_inner());
            }
            if state.stop {
                break;
            }
            if state.mode.run || state.shell() {
                self.post(&self.paint_pending, self.paint);
            }
        }
    }
}

pub struct Clock {
    pacer: Arc<Pacer>,
    worker: Option<JoinHandle<()>>,
}
impl Drop for Clock {
    fn drop(&mut self) {
        self.pacer
            .timing
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .stop = true;
        self.pacer.wake.notify_one();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
#[no_mangle]
pub extern "C" fn mori_island_pacer_new(hwnd: usize, paint: u32, stack: u32) -> *mut Clock {
    if hwnd == 0 {
        return null_mut();
    }
    let pacer = Arc::new(Pacer {
        hwnd,
        paint,
        stack,
        timing: Mutex::default(),
        wake: Condvar::new(),
        paint_pending: false.into(),
        stack_pending: false.into(),
        yielding: false.into(),
    });
    let thread = Arc::clone(&pacer);
    let Ok(worker) = thread::Builder::new()
        .name("Mori island frames".into())
        .stack_size(512 * 1024)
        .spawn(move || thread.run())
    else {
        return null_mut();
    };
    Box::into_raw(Box::new(Clock {
        pacer,
        worker: Some(worker),
    }))
}
/// # Safety
/// Use only a live clock on the owning UI thread or null in an offscreen fixture.
#[no_mangle]
pub unsafe extern "C" fn mori_island_pacer_update(clock: *const Clock, intent: &Intent) -> bool {
    let next = intent.mode();
    if let Some(clock) = unsafe { clock.as_ref() } {
        let p = &clock.pacer;
        let mut state = p.timing.lock().unwrap_or_else(|e| e.into_inner());
        if state.mode != next {
            state.mode = next;
            p.wake.notify_one();
        }
    }
    next.run
}
#[no_mangle]
pub extern "C" fn mori_island_pacer_yield(clock: &Clock, enabled: bool) {
    clock.pacer.yielding.store(enabled, Ordering::Relaxed)
}
#[no_mangle]
pub extern "C" fn mori_island_pacer_transition(clock: &Clock) {
    let p = &clock.pacer;
    p.timing
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .shell_until = Some(Instant::now() + Duration::from_millis(450));
    p.wake.notify_one()
}
#[no_mangle]
pub extern "C" fn mori_island_pacer_ack(clock: &Clock, stack: bool) {
    let p = &clock.pacer;
    let flag = if stack {
        &p.stack_pending
    } else {
        &p.paint_pending
    };
    flag.store(false, Ordering::Release);
}
/// # Safety
/// Stop and consume exactly one clock before destroying its HWND.
#[no_mangle]
pub unsafe extern "C" fn mori_island_pacer_close(clock: *mut Clock) {
    if !clock.is_null() {
        drop(unsafe { Box::from_raw(clock) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn steady_playback_parks_while_dragging_but_a_real_transition_stays_live() {
        let mut state = Intent {
            visible: true,
            reading: true,
            equalizer: true,
            ..Default::default()
        };
        assert!(state.mode().run && state.mode().steady);
        state.moving = true;
        assert!(!state.mode().run);
        state.closing = true;
        assert!(state.mode().run && !state.mode().steady);
        state.visible = false;
        assert!(!state.mode().run);
    }
    #[test]
    fn sleep_and_reduced_rate_surfaces_do_not_keep_full_animation_speed() {
        let mut input = Intent {
            visible: true,
            eyes: true,
            sleep: true,
            ..Default::default()
        };
        assert_eq!(input.mode().interval(false), Duration::from_millis(60));
        input.reading = true;
        assert_eq!(input.mode().interval(false), Duration::from_millis(16));
        input.hot = true;
        assert_eq!(input.mode().interval(false), Duration::from_millis(5));
    }
}
