//! A migrated desktop has one TLS endpoint and distinct per-phone tokens.
//! Each route belongs to one enabled workspace, even across address changes.
use super::*;
use std::collections::HashMap;
use zeroize::Zeroizing;
#[derive(Default)]
pub(in super::super) struct Listeners {
    endpoints: HashMap<u16, Weak<Listener>>,
    discovery: Arc<Directory>,
}

// One UDP receiver for all of this desktop's TLS listeners. A paired but
// inactive phone can find its own route after a network change. Only the
// active, short-lived invitation may answer a new device's discovery.
#[derive(Default)]
struct Directory {
    owner: AtomicUsize,
    routes: Mutex<HashMap<u16, Weak<State>>>,
}
impl Directory {
    fn reply(&self, query: &str, ip: Ipv4Addr) -> Option<String> {
        let signed = query.starts_with("IBD1|Q|");
        if !signed && !query.starts_with("FND1|Q|") {
            return None;
        }
        let entries = self.routes.lock().ok()?;
        for (port, weak) in entries.iter() {
            let Some(state) = weak.upgrade() else {
                continue;
            };
            if state.stopped.load(Ordering::Acquire) || !state.ips.lock().ok()?.contains(&ip) {
                continue;
            }
            for route in state.routes.lock().ok()?.iter() {
                if route.control.stopped.load(Ordering::Acquire) {
                    continue;
                }
                let answer = if signed {
                    nearby::signed_reply(query, &route.discovery, *port)
                } else {
                    route
                        .control
                        .current()
                        .and_then(|g| g.pairing.lock().ok()?.invitation(query))
                };
                if answer.is_some() {
                    return answer;
                }
            }
        }
        None
    }
    fn claim(&self, port: u16) -> bool {
        let current = self.owner.load(Ordering::Acquire);
        current == port as usize
            || (current == 0
                && self
                    .owner
                    .compare_exchange(0, port as usize, Ordering::AcqRel, Ordering::Relaxed)
                    .is_ok())
    }
    fn release(&self, port: u16) {
        let _ = self
            .owner
            .compare_exchange(port as usize, 0, Ordering::AcqRel, Ordering::Relaxed);
    }
}
#[test]
fn one_discovery_owner_routes_only_the_matching_authorized_phone() {
    use ring::hmac;
    let directory = Directory::default();
    let ip = Ipv4Addr::LOCALHOST;
    let query = format!("IBD1|Q|{}", "F".repeat(64));
    let route = |port, token: &str| {
        let state = Arc::new(State::default());
        state.ips.lock().unwrap().push(ip);
        let key = nearby::discovery_key(token).unwrap();
        let tag: String = hmac::sign(&key, query.as_bytes())
            .as_ref()
            .iter()
            .map(|v| format!("{v:02X}"))
            .collect();
        let control = Arc::new(control::Control::default());
        state.routes.lock().unwrap().push(Arc::new(Route {
            token: Zeroizing::new(token.to_owned()),
            discovery: key,
            control: control.clone(),
        }));
        directory
            .routes
            .lock()
            .unwrap()
            .insert(port, Arc::downgrade(&state));
        (state, control, format!("{query}|{tag}"))
    };
    let (_a, first, qa) = route(101, &"A".repeat(64));
    let (b, _, qb) = route(102, &"B".repeat(64));
    assert!(directory.claim(101));
    assert!(!directory.claim(102));
    assert!(directory.reply(&qa, ip).unwrap().contains("|101|"));
    assert!(directory.reply(&qb, ip).unwrap().contains("|102|"));
    assert_eq!(
        directory.reply(&format!("FND1|Q|{}", "F".repeat(64)), ip),
        None
    );
    first.pause(true);
    assert_eq!(directory.reply(&qa, ip), None);
    directory.release(101);
    assert!(directory.claim(102));
    b.ips.lock().unwrap().clear();
    assert_eq!(directory.reply(&qb, ip), None);
}

struct Route {
    token: Zeroizing<String>,
    discovery: ring::hmac::Key,
    control: Arc<control::Control>,
}
#[derive(Default)]
struct State {
    stopped: AtomicBool,
    address: std::sync::atomic::AtomicU32,
    ips: Mutex<Vec<Ipv4Addr>>,
    routes: Mutex<Vec<Arc<Route>>>,
    pending: AtomicUsize,
}
pub(super) struct Listener {
    pub addr: SocketAddr,
    pin: String,
    state: Arc<State>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Drop for Listener {
    fn drop(&mut self) {
        self.state.stopped.store(true, Ordering::Release);
        if let Some(task) = self.worker.take() {
            task.thread().unpark();
            let _ = task.join();
        }
    }
}
impl Listener {
    pub fn address(&self) -> Option<SocketAddr> {
        let ip = Ipv4Addr::from(self.state.address.load(Ordering::Acquire));
        (!ip.is_unspecified()).then(|| SocketAddr::from((ip, self.addr.port())))
    }
    pub fn invitation(
        &self,
        owner: &Arc<control::Control>,
        addr: SocketAddr,
    ) -> Option<crate::todo::picture::Pixels> {
        let routes = self.state.routes.lock().ok()?;
        let route = routes.iter().find(|v| Arc::ptr_eq(owner, &v.control))?;
        make_qr(addr, &self.pin, &route.token).ok()
    }
    pub fn wake(&self) {
        if let Some(t) = &self.worker {
            t.thread().unpark()
        }
    }
    pub fn unregister(&self, control: &Arc<control::Control>) {
        if let Ok(mut list) = self.state.routes.lock() {
            list.retain(|r| !Arc::ptr_eq(&r.control, control))
        }
        self.wake()
    }
    pub fn register(
        &self,
        control: Arc<control::Control>,
        token: &str,
    ) -> Result<(), &'static str> {
        const ERR: &str = "无法登记手机连接。";
        let mut list = self.state.routes.lock().map_err(|_| ERR)?;
        if list.iter().any(|r| r.token.as_str() == token) || list.len() >= 10 {
            return Err(ERR);
        }
        let discovery = nearby::discovery_key(token).ok_or(ERR)?;
        list.push(Arc::new(Route {
            token: Zeroizing::new(token.into()),
            discovery,
            control,
        }));
        Ok(())
    }
}
struct Bound {
    ip: Ipv4Addr,
    tcp: TcpListener,
}
impl Bound {
    fn bind(ip: Ipv4Addr, port: u16) -> io::Result<Self> {
        if !ip.is_private() && !(cfg!(test) && ip.is_loopback()) {
            return Err(bad());
        }
        let tcp = TcpListener::bind((ip, port))?;
        tcp.set_nonblocking(true)?;
        Ok(Self { ip, tcp })
    }
    fn accept(
        &self,
        shared: &Arc<State>,
        routes: &[Arc<Route>],
        cfg: &Arc<ServerConfig>,
        hwnd: usize,
    ) -> bool {
        match self.tcp.accept() {
            Ok((stream, peer)) => {
                if !matches!(peer.ip(),IpAddr::V4(v) if v.is_private()||cfg!(test)&&v.is_loopback())
                {
                    return true;
                }
                if shared
                    .pending
                    .fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                        (n < 8).then_some(n + 1)
                    })
                    .is_err()
                {
                    return true;
                }
                let pending = Opening {
                    state: shared.clone(),
                    choices: routes
                        .iter()
                        .filter_map(|route| {
                            let admission = route.control.admission()?;
                            Some((route.clone(), admission))
                        })
                        .collect(),
                };
                let config = cfg.clone();
                let _ = thread::Builder::new()
                    .name("mori-device".into())
                    .spawn(move || {
                        let _ = serve(stream, config, pending, hwnd);
                    });
                true
            }
            Err(e) => matches!(
                e.kind(),
                io::ErrorKind::WouldBlock
                    | io::ErrorKind::Interrupted
                    | io::ErrorKind::ConnectionAborted
                    | io::ErrorKind::ConnectionReset
            ),
        }
    }
}

fn bind_addresses(ports: &mut Vec<Bound>, ips: &[Ipv4Addr], port: u16) {
    ports.retain(|p| ips.contains(&p.ip));
    for ip in ips {
        if !ports.iter().any(|p| p.ip == *ip) {
            if let Ok(bound) = Bound::bind(*ip, port) {
                ports.push(bound)
            }
        }
    }
    ports.sort_by_key(|p| ips.iter().position(|ip| ip == &p.ip));
}
#[test]
fn rebind_after_port_conflict_and_network_loss() {
    let ip = Ipv4Addr::LOCALHOST;
    let held = TcpListener::bind((ip, 0)).unwrap();
    let port = held.local_addr().unwrap().port();
    let mut active = Vec::new();
    bind_addresses(&mut active, &[ip], port);
    assert!(active.is_empty());
    drop(held);
    bind_addresses(&mut active, &[ip], port);
    let client = TcpStream::connect((ip, port)).unwrap();
    bind_addresses(&mut active, &[ip], port);
    // An unchanged IP retains its existing accept queue.
    let (_, peer) = active[0].tcp.accept().unwrap();
    assert_eq!(peer, client.local_addr().unwrap());
    bind_addresses(&mut active, &[], port);
    assert!(active.is_empty());
    drop(client);
    bind_addresses(&mut active, &[ip], port);
    assert_eq!(active[0].tcp.local_addr().unwrap().port(), port);
    assert!(Bound::bind(Ipv4Addr::UNSPECIFIED, 0).is_err());
    assert!(Bound::bind(Ipv4Addr::new(203, 0, 113, 1), 0).is_err());
}
impl Listeners {
    pub(super) fn bind(
        &mut self,
        ip: Ipv4Addr,
        port: u16,
        pin: &str,
        config: ServerConfig,
        hwnd: usize,
    ) -> Result<Arc<Listener>, &'static str> {
        const ERR: &str = LISTENER_UNAVAILABLE;
        self.endpoints.retain(|_, entry| entry.strong_count() != 0);
        if let Some(listener) = self.endpoints.get(&port).and_then(Weak::upgrade) {
            if listener.pin != pin || listener.state.stopped.load(Ordering::Acquire) {
                return Err(ERR);
            }
            return Ok(listener);
        }
        // UNSPECIFIED is an internal request to choose interfaces. TCP is
        // always bound to specific LAN addresses, never to a wildcard.
        let automatic = ip.is_unspecified();
        let ips = if automatic {
            lan::addresses()
        } else {
            vec![ip]
        };
        let mut ports = Vec::new();
        let mut port = port;
        if port == 0 {
            let primary =
                ips.iter()
                    .find_map(|&v| Bound::bind(v, 0).ok())
                    .ok_or(if ips.is_empty() {
                        "请连接局域网后重试。"
                    } else {
                        ERR
                    })?;
            port = primary.tcp.local_addr().map_err(|_| ERR)?.port();
            ports.push(primary);
        }
        bind_addresses(&mut ports, &ips, port);
        if ports.is_empty() && !automatic {
            return Err(ERR);
        }
        let selected = ports.first().map_or(Ipv4Addr::UNSPECIFIED, |v| v.ip);
        let addr = SocketAddr::from((selected, port));
        let state = Arc::new(State::default());
        state.address.store(selected.into(), Ordering::Release);
        *state.ips.lock().map_err(|_| ERR)? = ports.iter().map(|p| p.ip).collect();
        let directory = self.discovery.clone();
        {
            let mut entries = directory.routes.lock().map_err(|_| ERR)?;
            entries.retain(|_, weak| weak.strong_count() > 0);
            entries.insert(port, Arc::downgrade(&state));
        }
        let shared = state.clone();
        let worker = thread::Builder::new()
            .name("mori-companion".into())
            .spawn(move || {
                let cfg = Arc::new(config);
                let mut watch = automatic.then(lan::Watch::start);
                let mut check = Instant::now();
                let mut discovery = None;
                let mut retry = check;
                while !shared.stopped.load(Ordering::Acquire) {
                    let Ok(routes) = shared.routes.lock().map(|v| v.clone()) else {
                        break;
                    };
                    let active = routes.iter().find_map(|r| r.control.current());
                    let now = Instant::now();
                    let mut rebound = false;
                    if let Some(watch) = &mut watch {
                        if watch.dirty() || now >= check {
                            let ips = lan::addresses();
                            bind_addresses(&mut ports, &ips, port);
                            rebound = true;
                            for route in &routes {
                                route.control.retain_networks(&ips);
                            }
                            check = now
                                + Duration::from_secs(
                                    if ports.is_empty() || ports.len() != ips.len() {
                                        3
                                    } else if watch.fallback() {
                                        12
                                    } else {
                                        90
                                    },
                                );
                        }
                    }
                    let before = ports.len();
                    ports.retain(|p| p.accept(&shared, &routes, &cfg, hwnd));
                    if rebound || ports.len() != before {
                        if let Ok(mut addresses) = shared.ips.lock() {
                            *addresses = ports.iter().map(|p| p.ip).collect();
                        }
                    }
                    if !ports.is_empty() && directory.claim(port) {
                        if discovery.is_none() && now >= retry {
                            discovery = nearby::Discovery::bind();
                            retry = now + Duration::from_secs(2);
                        }
                        if let Some(d) = &mut discovery {
                            d.poll(|query, ip| directory.reply(query, ip));
                        }
                    } else {
                        discovery = None;
                        if ports.is_empty() {
                            directory.release(port);
                        }
                        retry = now;
                    }
                    if ports.len() != before {
                        check = now + Duration::from_secs(1);
                    }
                    let next = ports.first().map_or(0, |p| u32::from(p.ip));
                    if shared.address.swap(next, Ordering::AcqRel) != next && hwnd != 0 {
                        unsafe {
                            PostMessageW(hwnd as _, CHANGED, 0, 0);
                        }
                    }
                    let connected = active
                        .as_ref()
                        .is_some_and(|g| g.connected.load(Ordering::Relaxed));
                    thread::park_timeout(Duration::from_millis(
                        if connected || active.is_none() || ports.is_empty() {
                            450
                        } else {
                            100
                        },
                    ));
                }
                drop(discovery);
                directory.release(port);
            })
            .map_err(|_| ERR)?;
        let listener = Arc::new(Listener {
            addr,
            pin: pin.into(),
            state,
            worker: Some(worker),
        });
        self.endpoints.insert(port, Arc::downgrade(&listener));
        Ok(listener)
    }
}
pub(super) struct Opening {
    state: Arc<State>,
    choices: Vec<(Arc<Route>, control::Admission)>,
}
impl Drop for Opening {
    fn drop(&mut self) {
        self.state.pending.fetch_sub(1, Ordering::AcqRel);
    }
}
impl Opening {
    pub fn route(
        mut self,
        socket: &TcpStream,
        request: &Value,
    ) -> Option<(control::Client, Zeroizing<String>)> {
        if request["version"] != 1 || self.state.stopped.load(Ordering::Acquire) {
            return None;
        }
        let nearby = request["kind"]
            .as_str()
            .is_some_and(|v| v.starts_with("nearby_"));
        let supplied = request["token"].as_str().unwrap_or("");
        let index = self.choices.iter().position(|(route, admission)| {
            if nearby {
                admission.active()
            } else {
                bool::from(route.token.as_bytes().ct_eq(supplied.as_bytes()))
            }
        })?;
        let (route, snapshot) = self.choices.swap_remove(index);
        let client = route.control.accept(socket, snapshot)?;
        Some((client, route.token.clone()))
    }
}
