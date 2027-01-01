//! Keep a paired phone's presence socket alive while its workspace is inactive.
//! Only the currently attached Gate may serve files, clipboard or other data.
use super::*;
use std::{collections::HashMap, sync::Condvar, time::Instant};

#[derive(Default, Clone, Copy, PartialEq)]
enum Role {
    #[default]
    Opening,
    Watch,
    Command,
    Data,
}

struct Socket {
    stream: TcpStream,
    role: Role,
}
struct Ticket {
    id: String,
    until: Instant,
    watchers: Vec<usize>,
}
impl Ticket {
    fn new(seconds: u64, watchers: Vec<usize>) -> Option<Self> {
        Some(Self {
            id: draft::id()?,
            until: Instant::now() + Duration::from_secs(seconds),
            watchers,
        })
    }
}
pub struct Request {
    answer: mpsc::SyncSender<bool>,
    expires: Instant,
}
impl Request {
    pub fn finish(self, ok: bool) {
        let _ = self.answer.try_send(ok);
    }
}

// Only one authenticated companion owns the clipboard, task and media
// channels. File transfers and device-presence sockets are independent.
#[derive(Clone, Copy)]
struct Companion {
    id: usize,
    last: Instant,
    retiring: bool,
}
const QUIET: Duration = Duration::from_millis(5_500);
const HANDOFF: Duration = Duration::from_millis(6_500);
#[derive(Default)]
struct State {
    companion: Option<Companion>,
    waiting: Option<usize>,
    gate: Weak<Gate>,
    sockets: HashMap<usize, Socket>,
    selection: Option<Ticket>,
    retry: Option<Ticket>,
    last_retry: Option<Instant>,
    request: Option<Request>,
    revision: u64,
    stopped: bool,
}

#[derive(Default)]
pub(super) struct Control {
    state: Mutex<State>,
    wake: Condvar,
    handoff: Condvar,
    next: AtomicUsize,
    pub(super) stopped: AtomicBool,
}

pub(super) struct Admission {
    owner: Weak<Gate>,
    lease: (i64, String),
}
impl Admission {
    pub fn active(&self) -> bool {
        self.owner.upgrade().is_some_and(|g| g.live())
    }
}
pub(super) struct Client {
    route: Arc<Control>,
    id: usize,
    // A connection accepted before a switch cannot attach to the new gate.
    owner: Weak<Gate>,
    pub(super) lease: (i64, String),
}

impl Control {
    pub(super) fn attach(&self, gate: &Arc<Gate>, select: bool) {
        let mut state = self.state.lock().unwrap();
        if state.stopped {
            gate.stop();
            return;
        }
        state.gate = Arc::downgrade(gate);
        state.companion = None;
        state.waiting = None;
        self.handoff.notify_all();
        if let Some(request) = state.request.take() {
            request.finish(true);
        }
        state.selection = if select {
            Self::selection(&state)
        } else {
            None
        };
        state.retry = if select {
            Ticket::new(15, vec![])
        } else {
            None
        };
        state.revision += 1;
        self.wake.notify_all();
    }
    #[cfg(test)]
    pub(super) fn simulate_missed_heartbeat(&self) {
        let mut s = self.state.lock().unwrap();
        s.companion.as_mut().unwrap().last = Instant::now() - QUIET;
    }
    #[cfg(test)]
    pub(super) fn waiting_for_companion(&self) -> bool {
        let state = self.state.lock().unwrap();
        self.handoff
            .wait_timeout_while(state, Duration::from_secs(3), |s| s.waiting.is_none())
            .unwrap()
            .0
            .waiting
            .is_some()
    }
    pub(super) fn current(&self) -> Option<Arc<Gate>> {
        self.state.lock().ok()?.gate.upgrade().filter(|g| g.live())
    }
    // Retire half-open sockets on a removed address, including after
    // sleep. Other adapters and live transfers retain their connections.
    pub(super) fn retain_networks(&self, ips: &[Ipv4Addr]) {
        if let Ok(state) = self.state.lock() {
            for socket in state.sockets.values() {
                if let Ok(SocketAddr::V4(addr)) = socket.stream.local_addr() {
                    if !ips.contains(addr.ip()) {
                        let _ = socket.stream.shutdown(Shutdown::Both);
                    }
                }
            }
        }
    }
    pub(super) fn pause(&self, stop: bool) {
        if stop {
            self.stopped.store(true, Ordering::Release);
        }
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        state.stopped |= stop;
        if let Some(gate) = state.gate.upgrade() {
            gate.stop();
        }
        state.gate = Weak::new();
        state.companion = None;
        state.waiting = None;
        self.handoff.notify_all();
        state.selection = None;
        state.retry = None;
        state.last_retry = None;
        state.request = None;
        state.revision += 1;
        for socket in state.sockets.values() {
            if stop || matches!(socket.role, Role::Data | Role::Opening) {
                let _ = socket.stream.shutdown(Shutdown::Both);
            }
        }
        if !stop {
            state
                .sockets
                .retain(|_, socket| !matches!(socket.role, Role::Opening | Role::Data));
        }
        self.wake.notify_all();
    }
    pub(super) fn take_request(&self) -> Option<Request> {
        self.state
            .lock()
            .ok()?
            .request
            .take()
            .filter(|r| r.expires > Instant::now())
    }
    fn selection(state: &State) -> Option<Ticket> {
        let watchers: Vec<_> = state
            .sockets
            .iter()
            .filter_map(|(&id, s)| (s.role == Role::Watch).then_some(id))
            .collect();
        if watchers.is_empty() {
            None
        } else {
            Ticket::new(60, watchers)
        }
    }
    pub(super) fn waiting(&self) -> bool {
        self.state.lock().is_ok_and(|s| {
            s.selection.as_ref().is_some_and(|ticket| {
                ticket.until > Instant::now()
                    && ticket.watchers.iter().any(|id| s.sockets.contains_key(id))
            })
        })
    }
    pub(super) fn retry(&self) {
        if let Ok(mut state) = self.state.lock() {
            let Some(gate) = state.gate.upgrade() else {
                return;
            };
            if !gate.live()
                || gate.connected.load(Ordering::Acquire)
                || state
                    .last_retry
                    .is_some_and(|last| last.elapsed() < Duration::from_secs(3))
            {
                return;
            }
            gate.selection_deferred.store(false, Ordering::Release);
            state.last_retry = Some(Instant::now());
            state.retry = Ticket::new(15, vec![]);
            state.selection = Self::selection(&state);
            state.revision += 1;
            self.wake.notify_all();
            gate.changed();
        }
    }
    pub(super) fn admission(&self) -> Option<Admission> {
        let state = self.state.lock().ok()?;
        if state.stopped || state.sockets.len() >= 8 {
            return None;
        }
        let owner = state.gate.clone();
        let lease = owner
            .upgrade()
            .and_then(|g| g.cast.lock().ok().map(|x| x.lease()))
            .unwrap_or_default();
        Some(Admission { owner, lease })
    }
    pub(super) fn accept(
        self: &Arc<Self>,
        stream: &TcpStream,
        snapshot: Admission,
    ) -> Option<Client> {
        let Admission { owner, lease } = snapshot;
        let mut state = self.state.lock().ok()?;
        if state.stopped || state.sockets.len() >= 8 || !owner.ptr_eq(&state.gate) {
            return None;
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        state.sockets.insert(
            id,
            Socket {
                stream: stream.try_clone().ok()?,
                role: Role::Opening,
            },
        );
        Some(Client {
            route: self.clone(),
            id,
            owner,
            lease,
        })
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if let Ok(mut s) = self.route.state.lock() {
            if s.waiting == Some(self.id) {
                s.waiting = None;
            }
            if s.companion.is_some_and(|owner| owner.id == self.id) {
                s.companion = None;
                self.route.handoff.notify_all();
            }
            // A phone may close its watch while changing workspaces, then
            // acknowledge over a separate authenticated connection. Keep the
            // ticket until expiry, never advertise it to a replacement watch.
            if s.sockets
                .remove(&self.id)
                .is_some_and(|sock| sock.role == Role::Watch)
            {
                if let Some(gate) = s.gate.upgrade() {
                    gate.changed();
                }
            }
        }
    }
}

impl Client {
    pub(super) fn data(&self) -> Option<Arc<Gate>> {
        let mut s = self.route.state.lock().ok()?;
        if s.stopped || !s.gate.ptr_eq(&self.owner) {
            return None;
        }
        let gate = self.owner.upgrade().filter(|g| g.live())?;
        s.sockets.get_mut(&self.id)?.role = Role::Data;
        Some(gate)
    }
    // Called only after the existing route, credential and hello checks.
    // Normal reconnections proceed immediately. In a network handover the
    // previous connection may still be pending a TCP timeout. Give it more
    // than one phone heartbeat, and never evict a session that answers.
    pub(super) fn claim_companion(&self, gate: &Arc<Gate>) -> io::Result<()> {
        let began = Instant::now();
        let deadline = began + HANDOFF;
        let mut s = self.route.state.lock().map_err(|_| closed())?;
        loop {
            let now = Instant::now();
            if s.stopped
                || !gate.live()
                || !s.gate.ptr_eq(&self.owner)
                || s.sockets.get(&self.id).is_none_or(|v| v.role != Role::Data)
                || now >= deadline
            {
                return Err(closed());
            }
            if s.waiting.is_some_and(|waiting| waiting != self.id) {
                return Err(closed());
            }
            let Some(old) = s.companion else {
                s.waiting = None;
                if gate
                    .connected
                    .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                    .is_err()
                {
                    return Err(closed());
                }
                s.companion = Some(Companion {
                    id: self.id,
                    last: now,
                    retiring: false,
                });
                return Ok(());
            };
            if old.id >= self.id || old.last > began {
                return Err(closed());
            }
            if s.waiting.is_none() {
                s.waiting = Some(self.id);
                #[cfg(test)]
                self.route.handoff.notify_all();
            }
            let until = if old.retiring {
                deadline
            } else if now < old.last + QUIET {
                (old.last + QUIET).min(deadline)
            } else {
                let previous = s
                    .sockets
                    .get(&old.id)
                    .filter(|v| v.role == Role::Data)
                    .ok_or_else(closed)?;
                let _ = previous.stream.shutdown(Shutdown::Both);
                s.companion = Some(Companion {
                    retiring: true,
                    ..old
                });
                // Online::drop clears the old session's commands, receipts
                // and invitations before Client::drop wakes this waiter.
                deadline
            };
            s = self
                .route
                .handoff
                .wait_timeout(s, until.saturating_duration_since(now))
                .map_err(|_| closed())?
                .0;
        }
    }
    pub(super) fn companion_message(&self) -> io::Result<()> {
        let mut s = self.route.state.lock().map_err(|_| closed())?;
        let lease = s
            .companion
            .as_mut()
            .filter(|v| v.id == self.id && !v.retiring)
            .ok_or_else(closed)?;
        lease.last = Instant::now();
        if s.waiting.is_some() {
            self.route.handoff.notify_all();
        }
        Ok(())
    }
    pub(super) fn command(&self, c: &mut Channel, req: &Value, hwnd: usize) -> io::Result<()> {
        let kind = req["kind"].as_str().ok_or_else(bad)?;
        let mut s = self.route.state.lock().map_err(|_| closed())?;
        if s.stopped {
            return Err(closed());
        }
        s.sockets.get_mut(&self.id).ok_or_else(closed)?.role = if kind == "device_watch" {
            Role::Watch
        } else {
            Role::Command
        };
        match kind {
            "device_watch" => {
                drop(s);
                self.watch(c)
            }
            "device_ack" => {
                let ok = s.selection.as_ref().is_some_and(|t| {
                    t.until > Instant::now()
                        && req["selectionTicket"].as_str() == Some(t.id.as_str())
                });
                if ok {
                    s.selection = None;
                    let deferred = req["deferred"] == true;
                    if deferred {
                        s.retry = None;
                        s.last_retry = None;
                    }
                    if let Some(gate) = s.gate.upgrade() {
                        gate.selection_deferred.store(
                            deferred && !gate.connected.load(Ordering::Acquire),
                            Ordering::Release,
                        );
                        gate.changed();
                    }
                    s.revision += 1;
                    self.route.wake.notify_all();
                }
                drop(s);
                send(
                    c,
                    &json!({"ok":ok,"reason":if ok{"device_ack"}else{"selection_expired"}}),
                )
            }
            "device_select" => {
                let selected = s.gate.upgrade().is_some_and(|g| g.live());
                let pending = if selected {
                    if s.selection.take().is_some() {
                        s.revision += 1;
                        self.route.wake.notify_all();
                        if let Some(gate) = s.gate.upgrade() {
                            gate.changed();
                        }
                    }
                    None
                } else if s
                    .request
                    .as_ref()
                    .is_some_and(|r| r.expires > Instant::now())
                {
                    None
                } else {
                    let (answer, rx) = mpsc::sync_channel(1);
                    s.request = Some(Request {
                        answer,
                        expires: Instant::now() + Duration::from_secs(4),
                    });
                    Some(rx)
                };
                drop(s);
                let ok = selected
                    || pending.is_some_and(|rx| {
                        if hwnd != 0 {
                            unsafe {
                                PostMessageW(hwnd as _, SELECT_DEVICE, 0, 0);
                            }
                        }
                        rx.recv_timeout(Duration::from_secs(4)).unwrap_or(false)
                    });
                send(
                    c,
                    &json!({"ok":ok,"reason":if ok{"device_selected"}else{"device_busy"}}),
                )
            }
            _ => Err(bad()),
        }
    }
    fn watch(&self, c: &mut Channel) -> io::Result<()> {
        let name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Mori".into());
        loop {
            let (rev, reply) = {
                let s = self.route.state.lock().map_err(|_| closed())?;
                if s.stopped {
                    return Err(closed());
                }
                let selected = s.gate.upgrade().is_some_and(|g| g.live());
                let now = Instant::now();
                let select = s
                    .selection
                    .as_ref()
                    .filter(|t| selected && t.until > now && t.watchers.contains(&self.id));
                let retry = s.retry.as_ref().filter(|t| selected && t.until > now);
                (
                    s.revision,
                    json!({"ok":true,"reason":"device_presence","selected":selected,
                    "selectRequest":select.map_or("",|t|t.id.as_str()),
                    "retryRequest":retry.map_or("",|t|t.id.as_str()),"computerName":name}),
                )
            };
            send(c, &reply)?;
            let state = self.route.state.lock().map_err(|_| closed())?;
            let _wait = self
                .route
                .wake
                .wait_timeout_while(state, Duration::from_secs(5), |s| {
                    !s.stopped && s.revision == rev
                })
                .map_err(|_| closed())?;
        }
    }
}
