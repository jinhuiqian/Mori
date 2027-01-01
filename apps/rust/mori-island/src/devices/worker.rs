//! The Bluetooth and sound worker parks when the panel is closed.
//! Discovery starts only in response to an explicit search.
use super::{
    discovery::{PairSource, Scan},
    job::{self, Job},
    mori_island_link_progress,
    mouse::Receiver,
    profiles,
    snapshot::{SearchEnd, Sink, Status, Target},
    winrt::ticks,
    Device, Link, Text,
};
use std::{
    collections::BTreeMap,
    mem::take,
    ptr::null_mut,
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
use windows_sys::Win32::{
    System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL},
    UI::WindowsAndMessaging::PostMessageW,
};

#[derive(Default)]
struct State {
    recipient: usize,
    message: u32,
    generation: usize,
    stopping: bool,
    pending: bool,
    discover: bool,
    source: Option<PairSource>,
    changed: bool,
    selection: [Option<Vec<u16>>; 2],
    selection_ids: [u64; 2],
    current: Arc<Status>,
    link: Option<Arc<Job>>,
    pairing: Option<Arc<Job>>,
}
impl State {
    fn open(&mut self, recipient: usize, message: u32) {
        if self.stopping || recipient == 0 || self.recipient != 0 {
            return;
        }
        self.recipient = recipient;
        self.message = message;
        self.discover = false;
        self.generation = self.generation.wrapping_add(1);
        self.current = Arc::default();
        self.pending = false;
    }
    fn hide(&mut self) {
        if self.recipient == 0 {
            return;
        }
        self.recipient = 0;
        self.discover = false;
        self.source = None;
        self.generation = self.generation.wrapping_add(1);
        self.current = Arc::default();
        self.pending = false;
    }
    fn accept(&mut self, epoch: usize) -> Option<Arc<Status>> {
        if epoch != self.generation || self.recipient == 0 || !take(&mut self.pending) {
            return None;
        }
        Some(Arc::clone(&self.current))
    }
    fn select(&mut self, input: bool, id: &[u16]) -> bool {
        if self.stopping || self.recipient == 0 || !self.current.has_endpoint(input, id) {
            return false;
        }
        let slot = input as usize;
        self.selection_ids[slot] = self.selection_ids[slot].wrapping_add(1).max(1);
        self.selection[slot] = Some(id.to_vec());
        true
    }
    fn busy(&self) -> bool {
        self.stopping
            || self.link.is_some()
            || self.pairing.is_some()
            || self.current.bluetooth != 1
    }
    fn scan(&mut self, enabled: bool) -> bool {
        if self.recipient == 0 || self.discover == enabled || (enabled && self.busy()) {
            return false;
        }
        self.discover = enabled;
        if !enabled {
            self.source = None;
        }
        self.changed = true;
        true
    }
    fn submit(&mut self, target: &Target, action: u32) -> bool {
        if self.recipient == 0 || self.busy() {
            return false;
        }
        let Some(row) = self.current.target(target, action) else {
            return false;
        };
        let command = if action == job::PAIR {
            let Some(source) = self.source.clone().filter(|_| self.discover) else {
                return false;
            };
            Job::start_pair(row, source)
        } else {
            Job::start(row, false, action)
        };
        Arc::make_mut(&mut self.current).pending_device(&command.device, action);
        if action >= job::PAIR {
            self.pairing = Some(command);
            // Keep the user's explicit search and its live watcher while
            // Windows resolves the chosen endpoint or asks for confirmation.
            if action == job::REMOVE {
                self.discover = false;
                self.source = None;
            }
        } else {
            self.link = Some(command);
        }
        self.changed = true;
        true
    }
    fn finish_change(&mut self, action: u32, result: i32) -> Option<SearchEnd> {
        self.pairing = None;
        // Rejection, cancellation and timeouts are retryable on the same
        // search. Never start a search on completion or after a panel close.
        if action == job::PAIR && matches!(result, job::SUCCESS | job::PAIRED_ONLY) {
            self.discover = false;
            self.source = None;
            Some(SearchEnd::Paired)
        } else {
            None
        }
    }
    fn cancel(&mut self) {
        self.stopping = true;
        self.hide();
        if let Some(op) = self.pairing.take() {
            op.cancel();
        }
        if let Some(op) = self.link.take() {
            op.cancel();
        }
    }
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}
impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn cancelled(&self, epoch: usize) -> bool {
        let s = self.state();
        s.stopping || s.generation != epoch
    }
    fn publish(&self, value: &Status, epoch: usize) {
        let mut s = self.state();
        if s.recipient == 0 || s.generation != epoch {
            return;
        }
        // An audio refresh or a device scan started before the click can
        // arrive while its action is still running. Keep the same affordance
        // until the matching job has been reconciled by the worker.
        let mut pending;
        let value = if let Some(op) = s.link.as_ref().or(s.pairing.as_ref()) {
            pending = value.clone();
            if op.change == job::PAIR && s.discover {
                // Freeze the visible rows, not the device watcher. Windows may
                // withdraw the candidate as soon as the pairing UI opens.
                pending.devices.retain(|d| !d.nearby);
                pending.devices.extend(s.current.devices.iter().filter(|d| d.nearby).cloned());
            }
            pending.pending_device(&op.device, op.change);
            if op.connecting_after_pair() {
                pending.connecting_after_pair(&op.device);
            } else if let Some((text, token)) = op.prompt() {
                pending.note = text;
                pending.verify_pin = token;
            }
            &pending
        } else {
            value
        };
        if s.current.as_ref() == value {
            return;
        }
        Arc::make_mut(&mut s.current).clone_from(value);
        if !s.pending {
            s.pending = unsafe { PostMessageW(s.recipient as _, s.message, s.generation, 0) } != 0;
        }
    }
    fn wait(&self, epoch: usize, next: Instant) -> bool {
        let interval = next.saturating_duration_since(Instant::now());
        let ready = |s: &State| {
            s.stopping
                || s.generation != epoch
                || s.changed
                || s.selection.iter().any(Option::is_some)
        };
        let (state, _) = self
            .wake
            .wait_timeout_while(self.state(), interval, |s| !ready(s))
            .unwrap_or_else(|e| e.into_inner());
        ready(&state)
    }
    fn run(&self) {
        let initialized = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
        unsafe {
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
        }
        let mut accessories = Accessories::default();
        loop {
            let epoch = {
                let state = self
                    .wake
                    .wait_while(self.state(), |s| {
                        !s.stopping && s.recipient == 0 && s.selection.iter().all(Option::is_none)
                    })
                    .unwrap_or_else(|e| e.into_inner());
                if state.stopping {
                    break;
                }
                state.generation
            };
            self.sample(epoch, &mut accessories);
            accessories.hide();
        }
        if initialized {
            unsafe {
                RoUninitialize();
            }
        }
    }
    fn sample(&self, epoch: usize, accessories: &mut Accessories) {
        let mut value = Status::default();
        let now = Instant::now();
        let mut devices_due = now;
        let mut audio_due = now;
        let mut message_until = now;
        let mut feedback = "";
        let mut nearby = None;
        let mut known = Vec::new();
        loop {
            let (selection, selection_ids, closed, link, change, mut discover) = {
                let mut s = self.state();
                if take(&mut s.changed) {
                    devices_due = Instant::now();
                }
                (
                    take(&mut s.selection),
                    s.selection_ids,
                    epoch != s.generation || s.recipient == 0,
                    s.link.clone(),
                    s.pairing.clone(),
                    s.discover,
                )
            };
            // A user may close the panel immediately after choosing an endpoint.
            // Finish that explicit selection before parking.
            if selection.iter().any(Option::is_some) || (!closed && Instant::now() >= audio_due) {
                value.audio(&selection, selection_ids);
                audio_due = Instant::now() + Duration::from_secs(2);
                self.publish(&value, epoch);
            }
            if closed || self.cancelled(epoch) {
                break;
            }
            value.pairing_busy = false;
            if let Some(op) = &change {
                let code = op.result();
                if code == job::PENDING && ticks() <= op.deadline {
                    value.pairing_busy = true;
                } else {
                    op.cancel();
                    let result = if code == job::PENDING && op.connecting_after_pair() {
                        job::PAIRED_ONLY
                    } else {
                        code
                    };
                    feedback = result_text(op.change == job::REMOVE, result);
                    message_until = Instant::now() + Duration::from_secs(5);
                    devices_due = Instant::now();
                    audio_due = devices_due;
                    let mut s = self.state();
                    if s.pairing
                        .as_ref()
                        .is_some_and(|other| Arc::ptr_eq(other, op))
                    {
                        value.search_end = s.finish_change(op.change, result);
                        discover = s.discover;
                    }
                }
            }
            if Instant::now() >= devices_due {
                (value.bluetooth, value.devices) = profiles::cached();
                value.radio_ready = true;
                if self.cancelled(epoch) {
                    break;
                }
                let done = accessories.update(&mut value, link.as_deref());
                if done {
                    audio_due = Instant::now();
                    let mut s = self.state();
                    if let (Some(a), Some(b)) = (&s.link, &link) {
                        if Arc::ptr_eq(a, b) {
                            s.link = None;
                        }
                    }
                }
                stable_order(&mut value.devices, &known);
                known = take(&mut value.devices);
                let fast = (link.is_some() && !done)
                    || accessories.reading.is_some()
                    || Instant::now() < message_until;
                devices_due = Instant::now() + Duration::from_millis(if fast { 750 } else { 5000 });
            }
            if self.cancelled(epoch) {
                break;
            }
            value.devices.clone_from(&known);
            let battery_pending = accessories.mouse.poll(&mut value.devices);
            let scan = discover && value.bluetooth == 1;
            // If Windows stopped the watcher while pairing, retry discovery
            // once when the request finishes. No retry loop or idle polling.
            if scan && !value.pairing_busy && link.is_none()
                && !nearby.as_ref().is_some_and(Scan::running)
            {
                if value.search_end.is_some() {
                    message_until = Instant::now();
                    value.search_end = None;
                }
                let watcher = Scan::start();
                let mut s = self.state();
                if epoch == s.generation && s.discover {
                    s.source = Some(watcher.source());
                    nearby = Some(watcher);
                }
            }
            if !scan {
                nearby = None;
            }
            value.scanning = scan && nearby.as_ref().is_some_and(Scan::running);
            if discover && link.is_none() && !value.pairing_busy && !value.scanning {
                value.search_end = Some(SearchEnd::Interrupted);
                nearby = None;
                let mut s = self.state();
                if epoch == s.generation {
                    s.discover = false;
                    s.source = None;
                }
            }
            if let Some(watcher) = nearby
                .as_ref()
                .filter(|_| value.scanning && !value.pairing_busy)
            {
                watcher.merge(&mut value.devices);
            }
            value.note.clear();
            if !value.pairing_busy && Instant::now() < message_until {
                value.note.extend(feedback.encode_utf16());
            }
            self.publish(&value, epoch);
            // Only device deadlines wake an idle panel. The watcher and
            // pairing APIs are polled faster while the user is waiting.
            let mut due = devices_due.min(audio_due);
            if battery_pending {
                due = due.min(Instant::now() + Duration::from_millis(120));
            }
            if value.scanning || value.pairing_busy {
                due = due.min(Instant::now() + Duration::from_millis(350));
            }
            if !value.note.is_empty() && !value.pairing_busy {
                due = due.min(message_until);
            }
            if self.wait(epoch, due) && self.cancelled(epoch) {
                break;
            }
        }
    }
}

fn stable_order(items: &mut [Device], old: &[Device]) {
    if !old.is_empty() {
        items.sort_by_key(|row| old.iter().position(|d| d.id == row.id).unwrap_or(old.len()));
    }
}
fn result_text(remove: bool, result: i32) -> &'static str {
    match result {
        job::SUCCESS => {
            if remove {
                "已解除 Windows 配对"
            } else {
                "已配对并连接"
            }
        }
        job::DENIED => "Windows 未允许此操作",
        job::CANCELLED => "已取消配对",
        job::REJECTED => "设备拒绝了配对",
        job::OTHER_ASSOCIATION => "请先断开设备的其他连接",
        job::PAIRED_ONLY => "已配对，尚未连接",
        job::NOT_READY => "请让设备重新进入配对模式",
        job::BUSY => "设备正忙，请稍后重试",
        job::UNSUPPORTED => "请在 Windows 蓝牙设置中配对",
        job::STALE => "设备状态已变，请重选",
        job::INVALID_PIN => "验证失败，请重新配对",
        job::TIMEOUT | job::PENDING => "操作超时，请重试",
        _ if remove => "移除失败，请重试",
        _ => "请确认设备处于配对模式",
    }
}

#[derive(Default)]
struct Accessories {
    levels: BTreeMap<Vec<u16>, (i32, u64)>,
    reading: Option<Arc<Job>>,
    mouse: Receiver,
}
impl Accessories {
    fn hide(&mut self) {
        if let Some(read) = self.reading.take() {
            read.cancel();
        }
    }
    fn update(&mut self, value: &mut Status, link: Option<&Job>) -> bool {
        let now = ticks();
        let done = link.is_some_and(|op| {
            let target = value.devices.iter_mut().find(|d| {
                d.id == op.device.id && d.classic == op.device.classic && d.le == op.device.le
            });
            if let Some(row) = target.filter(|_| value.bluetooth == 1) {
                let result = op.result();
                let mut state = Link {
                    now,
                    deadline: op.deadline,
                    action: row.action,
                    disconnect: op.change == job::DISCONNECT,
                    pending: result == job::PENDING,
                    unavailable: result == job::UNAVAILABLE,
                    input: row.kind == 2,
                    classic: row.classic != 0,
                    ready: row.input_ready,
                    connected: row.connected,
                };
                let done = mori_island_link_progress(&mut state);
                row.connected = state.connected;
                row.action = state.action;
                if !done {
                    return false;
                }
            }
            op.cancel();
            true
        });
        let present = |id: &[u16]| value.devices.iter().any(|d| d.connected && d.id == id);
        self.levels.retain(|id, _| present(id));
        if let Some(read) = &self.reading {
            if link.is_some_and(|op| op.device.id == read.device.id) {
                self.hide();
            }
        }
        if let Some(read) = &self.reading {
            let result = read.result();
            let visible = present(&read.device.id);
            if !visible || now > read.deadline.saturating_add(1000) || result != job::PENDING {
                if visible {
                    self.levels.insert(
                        read.device.id.clone(),
                        (result.max(-1), now.saturating_add(45_000)),
                    );
                }
                self.hide();
            }
        }
        for row in &mut value.devices {
            if !row.connected {
                row.battery = -1;
                continue;
            }
            if row.le == 0 || !row.paired || row.battery >= 0 {
                continue;
            }
            if let Some(&(charge, _)) = self.levels.get(&row.id).filter(|(_, next)| now < *next) {
                row.battery = charge;
            } else if self.reading.is_none() && link.is_none() {
                self.reading = Some(Job::start(row, true, 0));
            }
        }
        self.mouse.append(&mut value.devices);
        done
    }
}

pub struct Monitor {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}
impl Monitor {
    pub(super) fn verify_pin(&self, token: u64, yes: bool) {
        let job = self.shared.state().pairing.clone();
        if let Some(job) = job {
            job.answer(token, yes);
            self.shared.wake.notify_one();
        }
    }
    pub(super) fn search(&self, enabled: bool) -> bool {
        let accepted = self.shared.state().scan(enabled);
        if accepted {
            self.shared.wake.notify_one();
        }
        accepted
    }
    pub(super) fn select_endpoint(&self, input: bool, id: &[u16]) -> Option<u64> {
        let mut state = self.shared.state();
        if !state.select(input, id) {
            return None;
        }
        let ticket = state.selection_ids[input as usize];
        drop(state);
        self.shared.wake.notify_one();
        Some(ticket)
    }
    pub(super) fn native_read(&self, epoch: usize) -> Option<Arc<Status>> {
        self.shared.state().accept(epoch)
    }
}
impl Drop for Monitor {
    fn drop(&mut self) {
        self.shared.state().cancel();
        self.shared.wake.notify_one();
        if let Some(worker) = self.thread.take() {
            let _ = worker.join();
        }
    }
}
#[no_mangle]
pub extern "C" fn mori_island_monitor_new() -> *mut Monitor {
    let shared = Arc::new(Shared::default());
    let worker = Arc::clone(&shared);
    let Ok(thread) = thread::Builder::new()
        .name("Mori status".into())
        .stack_size(1024 * 1024)
        .spawn(move || worker.run())
    else {
        return null_mut();
    };
    Box::into_raw(Box::new(Monitor {
        shared,
        thread: Some(thread),
    }))
}
/// # Safety
/// Consume exactly one monitor created by mori_island_monitor_new.
#[no_mangle]
pub unsafe extern "C" fn mori_island_monitor_close(raw: *mut Monitor) {
    if !raw.is_null() {
        drop(unsafe { Box::from_raw(raw) })
    }
}
#[no_mangle]
pub extern "C" fn mori_island_monitor_show(m: &Monitor, window: usize, message: u32) {
    m.shared.state().open(window, message);
    m.shared.wake.notify_one();
}
#[no_mangle]
pub extern "C" fn mori_island_monitor_hide(m: &Monitor) {
    m.shared.state().hide();
    m.shared.wake.notify_one();
}
#[no_mangle]
pub extern "C" fn mori_island_monitor_search(m: &Monitor, enabled: bool) {
    m.search(enabled);
}
/// # Safety
/// Caller supplies the live endpoint ID from the current UI snapshot.
#[no_mangle]
pub unsafe extern "C" fn mori_island_monitor_select(m: &Monitor, input: bool, id: Text) {
    let _ = m.select_endpoint(input, id.units());
}
/// # Safety
/// The selected target's UTF-16 views are borrowed until this call returns.
#[no_mangle]
pub unsafe extern "C" fn mori_island_monitor_change(
    m: &Monitor,
    target: &Target,
    action: u32,
) -> bool {
    let submitted = m.shared.state().submit(target, action);
    if submitted {
        m.shared.wake.notify_one();
    }
    submitted
}
/// # Safety
/// The UI must copy all borrowed data synchronously. The snapshot is pinned
/// until the last callback completes, without holding the worker mutex.
#[no_mangle]
pub unsafe extern "C" fn mori_island_monitor_read(m: &Monitor, epoch: usize, sink: &Sink) -> bool {
    let sample = m.shared.state().accept(epoch);
    sample.is_some_and(|value| unsafe { value.emit(sink) })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn microphone_and_output_choices_are_independent_and_survive_dismissal() {
        use super::super::endpoints::Endpoint;
        let endpoint = |id| Endpoint {
            id: vec![id],
            name: vec![id],
            selected: false,
            secondary: false,
        };
        let mut s = State::default();
        s.open(4, 3);
        let data = Arc::make_mut(&mut s.current);
        data.speakers = vec![endpoint(1), endpoint(2)];
        data.microphones = vec![endpoint(3)];
        assert!(s.select(false, &[1]));
        assert!(s.select(true, &[3]));
        assert!(!s.select(true, &[2]));
        assert!(s.select(false, &[2]));
        assert_eq!(s.selection_ids, [2, 1]);
        s.hide();
        assert_eq!(take(&mut s.selection), [Some(vec![2]), Some(vec![3])]);
        assert!(!s.select(true, &[3]));
    }
    #[test]
    #[ignore = "read-only system capability check on a Windows desktop"]
    fn status_panel_read_only_sample() {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        unsafe {
            let window = CreateWindowExW(
                0,
                windows_sys::core::w!("STATIC"),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                null_mut(),
                std::ptr::null(),
            );
            assert!(!window.is_null());
            let raw = mori_island_monitor_new();
            assert!(!raw.is_null());
            let monitor = Box::from_raw(raw);
            let msg = WM_APP + 4;
            mori_island_monitor_show(&monitor, window as usize, msg);
            let start = Instant::now();
            let mut latest = None;
            let mut updates = 0;
            while start.elapsed() < Duration::from_secs(7) {
                let mut m = std::mem::zeroed();
                if PeekMessageW(&mut m, window, msg, msg, PM_REMOVE) != 0 {
                    if let Some(s) = monitor.native_read(m.wParam) {
                        assert!(!s.scanning && !s.pairing_busy);
                        updates += 1;
                        let ready = s.audio_ready
                            && s.devices.iter().any(|d| d.kind >= 3 && d.battery >= 0);
                        latest = Some((m.wParam, s));
                        if ready {
                            break;
                        }
                    }
                } else {
                    thread::sleep(Duration::from_millis(12))
                }
            }
            mori_island_monitor_hide(&monitor);
            let (generation, s) = latest.expect("no status snapshot");
            assert!(monitor.native_read(generation).is_none());
            drop(monitor);
            DestroyWindow(window);
            println!("status updates={updates} bluetooth={} paired_rows={} connected={} battery_rows={} outputs={} inputs={} audio_ready={}",
                s.bluetooth,s.devices.len(),
                s.devices.iter().filter(|d|d.connected).count(),s.devices.iter().filter(|d|(0..=100).contains(&d.battery)).count(),s.speakers.len(),s.microphones.len(),s.audio_ready);
            assert!(s.audio_ready);
            if std::env::var_os("MORI_DEVICE_PREVIEW").is_some() {
                super::super::desktop::parity::read_only_panel(s);
            }
        }
    }

    #[test]
    fn pair_click_keeps_the_scrolled_candidates_until_the_request_finishes() {
        let shared = Shared::default();
        let mut s = shared.state();
        s.open(1, 234);
        s.pending = true; // Do not post a window notification in the fixture.
        let epoch = s.generation;
        let rows = (1u16..=4).map(|n| Device {
            id: vec![n],
            name: vec![65 + n],
            classic: n as u64,
            nearby: true,
            ..Default::default()
        }).collect::<Vec<_>>();
        s.current = Arc::new(Status {
            bluetooth: 1,
            scanning: true,
            devices: rows.clone(),
            ..Default::default()
        });
        assert!(s.scan(true));
        // An empty source models a withdrawn advertisement. It cannot
        // resolve to a live Windows device or issue a system pairing call.
        s.source = Some(PairSource::default());
        let target = Target::from(&rows[2]);
        assert!(s.submit(&target, job::PAIR));
        assert!(!s.submit(&target, job::PAIR));
        assert!(s.discover && s.source.is_some());
        drop(s);
        shared.publish(&Status { bluetooth: 1, ..Default::default() }, epoch);
        let mut s = shared.state();
        assert!(s.current.pairing_busy);
        assert_eq!(s.current.devices.len(), rows.len());
        assert_eq!(s.current.devices[2].id, rows[2].id);
        assert_eq!(s.current.devices[2].action, 6);
        assert_eq!(s.finish_change(job::PAIR, job::STALE), None);
        assert!(s.discover && s.source.is_some());
        s.hide();
        assert!(!s.discover && s.source.is_none());
    }
    #[test]
    fn only_confirmed_pairing_completes_the_explicit_search() {
        let mut state = State::default();
        state.open(1, 234);
        Arc::make_mut(&mut state.current).bluetooth = 1;
        assert!(state.scan(true));
        for code in [job::REJECTED, job::STALE, job::CANCELLED, job::TIMEOUT, job::DENIED] {
            assert_eq!(state.finish_change(job::PAIR, code), None);
            assert!(state.discover);
        }
        for code in [job::PAIRED_ONLY, job::SUCCESS] {
            assert_eq!(state.finish_change(job::PAIR, code), Some(SearchEnd::Paired));
            assert!(!state.discover);
            assert!(state.scan(true));
        }
        state.hide();
        assert_eq!(state.finish_change(job::PAIR, job::REJECTED), None);
        assert!(!state.discover);
    }
    #[test]
    fn closing_invalidates_notifications_and_the_next_open_never_starts_search() {
        let mut state = State::default();
        state.open(1, 234);
        let epoch = state.generation;
        assert!(!state.scan(true));
        Arc::make_mut(&mut state.current).bluetooth = 1;
        assert!(state.scan(true));
        state.pending = true;
        state.hide();
        state.open(1, 234);
        state.pending = true;
        assert!(!state.discover);
        assert!(state.accept(epoch).is_none());
        assert!(state.accept(state.generation).is_some());
        assert!(state.accept(state.generation).is_none());
    }
    #[test]
    fn connected_target_keeps_its_place_while_a_new_device_appears() {
        let make = |id| Device {
            id: vec![id],
            ..Device::default()
        };
        let previous = [make(7), make(2), make(5)];
        let mut rows = [make(8), make(5), make(7), make(9)];
        stable_order(&mut rows, &previous);
        assert_eq!(rows.map(|row| row.id[0]), [7, 5, 8, 9]);
    }
}
