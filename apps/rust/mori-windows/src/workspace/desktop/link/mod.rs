//! Standalone companion endpoint. Resume only a trusted, enabled profile. There is
//! one identity per native profile, one active companion and no public bind.
mod actions;
mod cast;
mod control;
pub(crate) use actions::{web, Target};
pub use control::Request;
pub mod gallery;
mod lan;
pub(super) mod legacy;
mod listeners;
pub(super) use lan::changed as network_changed;
mod live;
pub(super) use listeners::Listeners;
mod nearby;
mod notices;
mod updates;
pub(crate) use notices::Transient;
#[cfg(test)]
mod tests;
mod wire;
use super::{
    store::{atomic, bounded, digest, protect},
    *,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use rustls::{
    pki_types::{CertificateDer, PrivatePkcs8KeyDer},
    ServerConfig, ServerConnection, StreamOwned,
};
use serde_json::{json, Value};
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc, Arc, Mutex, Weak,
    },
    thread,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use windows_sys::Win32::{
    Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG},
    UI::WindowsAndMessaging::PostMessageW,
};

pub const CHANGED: u32 = WM_APP + 0x414;
// v2 exchanges only ordinary history and reconciles pending phone edits
// against the desktop snapshot that the phone actually applied.
const SYNC_VERSION: u64 = 2;
fn sync_compatible(hello: &Value) -> bool {
    hello["todoVersion"] == SYNC_VERSION && hello["historyVersion"] == SYNC_VERSION
}
pub(super) const LISTENER_UNAVAILABLE: &str = "无法监听当前网络地址。";
pub const SELECT_DEVICE: u32 = WM_APP + 0x419;
pub enum Operation {
    Pull(bool),
    Push(bool, Value),
    Blob(String, String, Option<PathBuf>, u64),
}
pub struct Call {
    pub gate: Arc<Gate>,
    pub operation: Operation,
    pub return_to: mpsc::SyncSender<Result<Value, &'static str>>,
}
type Port = Weak<mpsc::SyncSender<Command>>;
pub type Revs = Arc<[AtomicU64; 2]>;
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub(super) struct Phone {
    pub model: String,
    pub battery: Option<u8>,
    pub charging: bool,
}
impl Phone {
    fn sample(sample: &Value) -> Self {
        let model = sample["model"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .filter(|c| !c.is_control())
            .take(56)
            .collect::<String>();
        let battery = sample["batteryPercent"]
            .as_u64()
            .filter(|n| *n <= 100)
            .map(|n| n as u8);
        Self {
            model: model.trim().to_owned(),
            battery,
            charging: battery.is_some() && sample["charging"] == true,
        }
    }
}
pub struct Gate {
    pairing: Mutex<nearby::Pairing>,
    pub(super) replica_id: String,
    cast: Mutex<crate::mirror::session::Invitations>,
    memory: PathBuf,
    gallery: Mutex<gallery::Gallery>,
    actions: Mutex<Option<Arc<actions::Queue>>>,
    notifications: Mutex<Weak<notifications::Scope>>,
    phone: Mutex<Phone>,
    inbox: Mutex<notices::Inbox>,
    pub(super) updates: updates::Catalog,
    blob_writer: Mutex<()>,
    // These are positive receipts for a particular peer session and file
    // version. Never infer a receipt from presence or from a metadata sync.
    attachment_receipts: Mutex<std::collections::HashMap<String, String>>,
    paste: live::PasteAccess,
    sequence: AtomicU64,
    stopped: AtomicBool,
    // A snapshot failure pauses only its own stream, never file transfer,
    // the other snapshot stream or the authenticated device connection.
    sync_paused: [AtomicBool; 2],
    update_required: AtomicBool,
    selection_deferred: AtomicBool,
    synced: AtomicBool,
    pub connected: AtomicBool,
    connection: AtomicU64,
    hwnd: usize,
    port: Port,
    revs: Revs,
    files: Arc<files::Hub>,
}
impl Gate {
    pub(super) fn owns(&self, endpoint: &std::path::Path) -> bool {
        self.live() && self.memory.parent() == Some(endpoint)
    }
    pub fn live(&self) -> bool {
        !self.stopped.load(Ordering::Acquire)
    }
    pub(super) fn accepts_attachment(&self, session: u64) -> bool {
        session != 0
            && self.live()
            && self.connection.load(Ordering::Acquire) == session
            && self.connected.load(Ordering::Acquire)
            && !self.update_required.load(Ordering::Acquire)
            && !self.sync_paused[0].load(Ordering::Acquire)
    }
    fn attachment_receipt(&self, id: &str, sha: &str, saved: bool, session: u64) {
        let Ok(mut map) = self.attachment_receipts.lock() else {
            return;
        };
        if !self.accepts_attachment(session) {
            return;
        }
        if saved {
            if map.get(id).is_some_and(|s| s.eq_ignore_ascii_case(sha)) {
                return;
            }
            // Bound the in-memory index independently of years of old tasks.
            if map.len() >= 512 && !map.contains_key(id) {
                if let Some(key) = map.keys().next().cloned() {
                    map.remove(&key);
                }
            }
            map.insert(id.to_owned(), sha.to_owned());
        } else if map.remove(id).is_none() {
            return;
        }
        drop(map);
        self.changed();
    }
    fn presence(&self, sample: &Value) {
        let value = Phone::sample(sample);
        if let Ok(mut phone) = self.phone.lock() {
            if *phone != value {
                *phone = value;
                self.changed()
            }
        }
    }
    fn changed(&self) {
        if self.hwnd != 0 {
            unsafe {
                PostMessageW(self.hwnd as _, CHANGED, 0, 0);
            }
        }
    }
    fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        if let Ok(mut q) = self.actions.lock() {
            q.take();
        }
        if let Ok(mut s) = self.cast.lock() {
            s.reset()
        }
        self.files.wake();
    }
    fn call(self: &Arc<Self>, operation: Operation) -> io::Result<Value> {
        if !self.live() {
            return Err(closed());
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let sender = self.port.upgrade().ok_or_else(closed)?;
        sender
            .try_send(Command::Wire(Box::new(Call {
                gate: self.clone(),
                operation,
                return_to: tx,
            })))
            .map_err(|_| closed())?;
        drop(sender);
        let reply = rx
            .recv_timeout(Duration::from_secs(12))
            .map_err(|_| closed())?
            .map_err(|_| bad())?;
        if !self.live() {
            return Err(closed());
        }
        Ok(reply)
    }
}
fn bad() -> io::Error {
    io::ErrorKind::InvalidData.into()
}
fn closed() -> io::Error {
    io::ErrorKind::ConnectionAborted.into()
}

struct Identity {
    pfx: bool,
    cert: Vec<u8>,
    key: Vec<u8>,
    token: String,
    port: u16,
}
impl Drop for Identity {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.key.zeroize();
        self.token.zeroize();
    }
}
impl Identity {
    fn tls(&self) -> Result<ServerConfig, &'static str> {
        let config =
            ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .map_err(|_| "加密连接初始化失败。")?
                .with_no_client_auth();
        if self.pfx {
            return Ok(config.with_cert_resolver(legacy::resolver(&self.cert, &self.key)?));
        }
        config
            .with_single_cert(
                vec![CertificateDer::from(self.cert.clone())],
                PrivatePkcs8KeyDer::from(self.key.clone()).into(),
            )
            .map_err(|_| "配对证书无效。")
    }
    fn generate() -> Result<Self, &'static str> {
        let pem = rcgen::generate_simple_self_signed(vec!["mori.local".to_owned()])
            .map_err(|_| "无法创建配对证书。")?;
        let mut random = [0u8; 32];
        if unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                random.as_mut_ptr(),
                32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        } < 0
        {
            return Err("无法生成配对凭据。");
        }
        Ok(Self {
            pfx: false,
            cert: pem.cert.der().to_vec(),
            key: pem.key_pair.serialize_der(),
            token: digest(&random)?.to_ascii_uppercase(),
            port: 0,
        })
    }
    fn load(root: &Path) -> Result<Self, &'static str> {
        const ERR: &str = "无法读取配对资料，请重新配对。";
        let path = root.join("companion.bin");
        if !path.try_exists().map_err(|_| ERR)? {
            return Self::generate();
        }
        let mut bytes = bounded(&path, 65536).map_err(|_| ERR)?;
        let v: Value = serde_json::from_slice(&protect(&mut bytes, false).map_err(|_| ERR)?)
            .map_err(|_| ERR)?;
        let get = |k: &str| STANDARD.decode(v[k].as_str().ok_or(ERR)?).map_err(|_| ERR);
        let token = v["token"]
            .as_str()
            .filter(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
            .ok_or(ERR)?;
        Ok(Self {
            pfx: v["protectedPfx"] == true,
            cert: get("cert")?,
            key: get("key")?,
            token: token.into(),
            port: v["port"]
                .as_u64()
                .filter(|n| (1024..=65535).contains(n))
                .ok_or(ERR)? as u16,
        })
    }
    fn sealed(&self) -> Result<Vec<u8>, &'static str> {
        let mut raw = zeroize::Zeroizing::new(
            format!(
                r#"{{"protectedPfx":{},"cert":"{}","key":"{}","token":"{}","port":{}}}"#,
                self.pfx,
                STANDARD.encode(&self.cert),
                zeroize::Zeroizing::new(STANDARD.encode(&self.key)).as_str(),
                self.token,
                self.port
            )
            .into_bytes(),
        );
        protect(&mut raw, true).map_err(|_| "配对资料保存失败。")
    }
    fn save(&self, root: &Path) -> Result<(), &'static str> {
        atomic(&root.join("companion.bin"), &self.sealed()?).map_err(|_| "配对资料保存失败。")
    }
}
pub(super) fn validate_existing_identity(root: &Path) -> Result<(), &'static str> {
    if root.join("companion.bin").try_exists().map_err(|_| "无法检查配对资料。")? {
        Identity::load(root)?;
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn seed_upgrade_fixture(root: &Path) {
    let mut fixture = Identity::generate().unwrap();
    fixture.port = 42691;
    fixture.save(root).unwrap();
    verify_upgrade_fixture(root);
}
#[cfg(test)]
pub(super) fn verify_upgrade_fixture(root: &Path) {
    assert!(!Identity::load(root).unwrap().cert.is_empty());
}
pub struct Server {
    standby: Standby,
    gate: Arc<Gate>,
}
impl std::ops::Deref for Server {
    type Target = Standby;
    fn deref(&self) -> &Standby {
        &self.standby
    }
}

pub struct Standby {
    // Listing a pending invitation must not make it survive a restart.
    enrollment: Option<(PathBuf, Vec<u8>)>,
    control: Arc<control::Control>,
    pin: String,
    memory: PathBuf,
    paste_pause: PathBuf,
    port: Port,
    revs: Revs,
    hwnd: usize,
    listener: Arc<listeners::Listener>,
    pub qr: crate::todo::picture::Pixels,
    pub addr: SocketAddr,
    #[cfg(test)]
    cert: Vec<u8>,
    #[cfg(test)]
    token: String,
}
impl Drop for Standby {
    fn drop(&mut self) {
        self.control.pause(true);
        self.listener.unregister(&self.control);
    }
}
impl Standby {
    pub fn take_request(&self) -> Option<Request> {
        self.control.take_request()
    }
    pub fn resume(self, files: Arc<files::Hub>, select: bool) -> Server {
        self.activate(files, false, select)
    }
    fn activate(mut self, files: Arc<files::Hub>, fresh: bool, select: bool) -> Server {
        let mut pairing = nearby::Pairing::new(self.pin.clone(), self.addr.port(), fresh);
        pairing.enrollment = self.enrollment.take();
        let gate = Arc::new(Gate {
            replica_id: self.pin.clone(),
            pairing: Mutex::new(pairing),
            cast: Default::default(),
            memory: self.memory.clone(),
            gallery: Default::default(),
            actions: Default::default(),
            notifications: Default::default(),
            phone: Default::default(),
            inbox: Default::default(),
            updates: updates::Catalog::new(&self.memory),
            blob_writer: Mutex::new(()),
            attachment_receipts: Default::default(),
            paste: live::PasteAccess::load(&self.paste_pause),
            sequence: AtomicU64::new(0),
            stopped: AtomicBool::new(false),
            sync_paused: Default::default(),
            update_required: AtomicBool::new(false),
            selection_deferred: AtomicBool::new(false),
            synced: AtomicBool::new(false),
            connected: AtomicBool::new(false),
            connection: AtomicU64::new(0),
            hwnd: self.hwnd,
            files,
            port: self.port.clone(),
            revs: self.revs.clone(),
        });
        self.control.attach(&gate, select);
        self.listener.wake();
        Server {
            standby: self,
            gate,
        }
    }
}
// The pause marker is scoped to the encrypted profile and survives app
// updates. A missing marker is the pre-policy format, not a fresh pairing.
pub(super) fn enabled(root: &Path) -> bool {
    root.join("companion.bin").is_file()
        && matches!(root.join("sync.paused").try_exists(), Ok(false))
}
pub(super) fn set_enabled(root: &Path, enable: bool) -> Result<(), &'static str> {
    persist_enabled(&root.join("sync.paused"), enable)
}
fn persist_enabled(path: &Path, enable: bool) -> Result<(), &'static str> {
    const ERR: &str = "未能保存同步设置，请重试。";
    if enable {
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            _ => Err(ERR),
        }
    } else {
        atomic(path, b"paused").map_err(|_| ERR)
    }
}

fn make_qr(
    addr: SocketAddr,
    pin: &str,
    token: &str,
) -> Result<crate::todo::picture::Pixels, &'static str> {
    let uri = zeroize::Zeroizing::new(format!(
        "mori://pair?host={}&port={}&pin={pin}&token={token}",
        addr.ip(),
        addr.port()
    ));
    qr(&uri)
}
fn qr(text: &str) -> Result<crate::todo::picture::Pixels, &'static str> {
    let code = qrcode::QrCode::new(text.as_bytes()).map_err(|_| "配对码生成失败。")?;
    let n = code.width() + 8;
    let mut pixels = vec![255; 4 * n * n];
    for y in 0..code.width() {
        for x in 0..code.width() {
            if code[(x, y)] == qrcode::Color::Dark {
                let i = 4 * ((y + 4) * n + x + 4);
                pixels[i..i + 3].fill(0);
            }
        }
    }
    Ok(crate::todo::picture::Pixels(n as u32, n as u32, pixels))
}
impl Server {
    #[cfg(test)]
    pub fn confirm_fixture(&self) {
        // These fixtures pass the invitation to the test client directly.
        // Real clients enroll only after the two confirmations or a QR reveal.
        self.discover(true);
        assert!(self.reveal_qr());
    }
    #[cfg(test)]
    pub fn sample_device(&self) {
        self.confirm_fixture();
        self.gate.connected.store(true, Ordering::Release);
        self.gate.connection.store(234, Ordering::Release);
        self.gate
            .presence(&json!({"model":"工作手机","batteryPercent":74,"charging":true}));
    }
    #[cfg(test)]
    pub fn sample_gallery(&self, bytes: &[u8]) {
        self.sample_device();
        self.gallery().unwrap().sample_gallery(bytes);
    }
    pub fn park(self) -> Standby {
        self.control.pause(false);
        self.listener.wake();
        self.standby
    }
    pub fn selection_deferred(&self) -> bool {
        !self.connected() && self.gate.selection_deferred.load(Ordering::Acquire)
    }
    pub fn waiting(&self) -> bool {
        self.control.waiting()
    }
    pub fn retry(&self) {
        self.control.retry()
    }
    pub(super) fn phone(&self) -> Phone {
        self.gate
            .phone
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }
    pub fn gallery(&self) -> Option<std::sync::MutexGuard<'_, gallery::Gallery>> {
        self.gate.gallery.lock().ok()
    }
    pub fn discover(&self, visible: bool) -> Option<(String, Instant)> {
        self.gate.pairing.lock().ok()?.visible(visible)
    }
    pub(super) fn abandon_unissued(&self) -> bool {
        self.gate
            .pairing
            .lock()
            .is_ok_and(|mut pair| pair.abandon_unissued())
    }
    pub(super) fn reveal_qr(&self) -> bool {
        if let Ok(mut pair) = self.gate.pairing.lock() {
            if pair.enrollment.is_some() && !pair.issue() {
                return false;
            }
            pair.close();
            return true;
        }
        false
    }
    pub fn nearby(&self) -> Option<nearby::Prompt> {
        self.gate.pairing.lock().ok()?.prompt()
    }
    pub fn agree(&self, id: &str, allow: bool) {
        if let Ok(mut pair) = self.gate.pairing.lock() {
            pair.decide(id, allow)
        }
        self.gate.changed();
    }
    pub fn mirror_prompt(&self) -> Option<(u64, String)> {
        let s = self.gate.cast.lock().ok()?;
        Some((self.connection()?, s.incoming_ticket()?))
    }
    pub fn respond_mirror(&self, connection: u64, ticket: &str, accept: bool) {
        if let Ok(mut s) = self.gate.cast.lock() {
            if self.connection() == Some(connection)
                && s.incoming_ticket().as_deref() == Some(ticket)
            {
                s.respond(ticket, accept);
                self.gate.changed();
            }
        }
    }
    pub fn mirror_label(&self) -> &'static str {
        self.gate.cast.lock().map_or("投屏不可用", |s| s.button())
    }
    pub fn mirror_action(&self) {
        if let Ok(mut s) = self.gate.cast.lock() {
            if self.connected() && self.gate.live() {
                s.press();
                self.gate.changed()
            }
        }
    }
    pub fn permits_live(&self) -> bool {
        self.gate.paste.permitted()
    }
    pub fn instant(&self) -> bool {
        self.gate.paste.active()
    }
    pub fn toggle(&self) -> Result<(), &'static str> {
        if !self.connected() || !self.permits_live() {
            return Ok(());
        }
        let enable = !self.gate.paste.desktop();
        let path = &self.standby.paste_pause;
        // Disable immediately. Enable only after persistence succeeds.
        if enable {
            persist_enabled(path, true)?;
        }
        self.gate.sequence.store(0, Ordering::Release);
        self.gate.paste.set_desktop(enable);
        self.gate.changed();
        if !enable {
            persist_enabled(path, false)
                .map_err(|_| "本次已暂停粘贴，但未能保存设置。重新连接后请检查开关。")?;
        }
        Ok(())
    }
    pub fn copied(&self, seq: u32) {
        if self.instant() {
            self.gate.sequence.store(seq as u64, Ordering::Release);
        }
    }
    pub fn failed(&self) -> bool {
        !self.gate.live()
    }
    pub fn sync_paused(&self, history: bool) -> bool {
        self.gate.sync_paused[history as usize].load(Ordering::Acquire)
    }
    pub fn update_required(&self) -> bool {
        self.connected() && self.gate.update_required.load(Ordering::Acquire)
    }
    pub fn snapshots_confirmed(&self) -> bool {
        self.connected() && self.gate.synced.load(Ordering::Acquire)
    }
    pub(super) fn bind_notifications(&self, scope: Weak<notifications::Scope>) {
        if let Ok(mut current) = self.gate.notifications.lock() {
            *current = scope
        }
    }
    pub fn connection(&self) -> Option<u64> {
        let id = self.gate.connection.load(Ordering::Acquire);
        (id != 0 && self.gate.live() && self.connected()).then_some(id)
    }
    pub fn attachment_saved(&self, id: &str, sha: &str) -> bool {
        self.gate.live()
            && self.gate.attachment_receipts.lock().is_ok_and(|map| {
                map.get(id)
                    .is_some_and(|value| value.eq_ignore_ascii_case(sha))
            })
    }
    pub fn connected(&self) -> bool {
        self.gate.connected.load(Ordering::Acquire)
    }
    pub fn address(&self) -> Option<SocketAddr> {
        self.listener.address()
    }
    pub fn refresh_address(&mut self) {
        if let Some(addr) = self.address().filter(|a| *a != self.addr) {
            if let Some(code) = self.listener.invitation(&self.control, addr) {
                self.standby.qr = code;
                self.standby.addr = addr;
            }
        }
    }
    pub fn start(
        listeners: &mut Listeners,
        root: &Path,
        ip: Ipv4Addr,
        port: Port,
        revs: Revs,
        hwnd: usize,
        files: Arc<files::Hub>,
    ) -> Result<Self, &'static str> {
        let (listener, fresh) = Self::prepare(listeners, root, ip, port, revs, hwnd, true)?;
        set_enabled(root, true)?;
        Ok(listener.activate(files, fresh, false))
    }
    pub(in super::super) fn restore(
        listeners: &mut Listeners,
        root: &Path,
        port: Port,
        revs: Revs,
        hwnd: usize,
    ) -> Result<Standby, &'static str> {
        if !enabled(root) {
            return Err("同步已停止或配对已解除。");
        }
        Self::prepare(
            listeners,
            root,
            Ipv4Addr::UNSPECIFIED,
            port,
            revs,
            hwnd,
            false,
        )
        .map(|p| p.0)
    }
    fn prepare(
        listeners: &mut Listeners,
        root: &Path,
        ip: Ipv4Addr,
        port: Port,
        revs: Revs,
        hwnd: usize,
        create: bool,
    ) -> Result<(Standby, bool), &'static str> {
        #[cfg(test)]
        let ip = if ip.is_unspecified() {
            Ipv4Addr::LOCALHOST
        } else {
            ip
        };
        if !ip.is_unspecified() && !ip.is_private() && !(cfg!(test) && ip.is_loopback()) {
            return Err("请先连接本地网络。");
        }
        let mut id = Identity::load(root)?;
        if !create && id.port == 0 {
            return Err("配对已失效，请重新配对。");
        }
        let pin = digest(&id.cert)?.to_ascii_uppercase();
        let shared = listeners.bind(ip, id.port, &pin, id.tls()?, hwnd)?;
        let addr = shared.address().unwrap_or(shared.addr);
        let fresh = id.port == 0;
        let enrollment = if fresh {
            id.port = addr.port();
            Some((root.join("companion.bin"), id.sealed()?))
        } else {
            None
        };
        let qr = make_qr(addr, &pin, &id.token)?;
        let route = Arc::new(control::Control::default());
        shared.register(route.clone(), &id.token)?;
        let listener = Standby {
            enrollment,
            control: route,
            pin,
            memory: root.join("mirror-window.bin"),
            paste_pause: root.join("paste.paused"),
            port,
            revs,
            hwnd,
            listener: shared,
            addr,
            qr,
            #[cfg(test)]
            cert: id.cert.clone(),
            #[cfg(test)]
            token: id.token.clone(),
        };
        Ok((listener, fresh))
    }
}
pub(super) type Channel = BufReader<StreamOwned<ServerConnection, TcpStream>>;
pub(super) fn send(c: &mut Channel, message: &Value) -> io::Result<()> {
    let mut bytes = serde_json::to_vec(message).map_err(|_| bad())?;
    if bytes.len() > 131070 {
        return Err(bad());
    }
    bytes.push(b'\n');
    let output = c.get_mut();
    output.write_all(&bytes)?;
    output.flush()
}
fn read(c: &mut Channel, limit: usize) -> io::Result<Value> {
    let mut buf = vec![];
    let n = c.take(limit as u64).read_until(b'\n', &mut buf)?;
    if n == 0 || buf.last() != Some(&b'\n') {
        return Err(bad());
    }
    serde_json::from_slice(&buf).map_err(|_| bad())
}
#[test]
fn phone_presence_never_treats_name_as_charge_and_clears_missing_data() {
    let sample =
        Phone::sample(&json!({"model":"专业版 · 100%","batteryPercent":0,"charging":true}));
    assert_eq!(sample.model, "专业版 · 100%");
    assert_eq!((sample.battery, sample.charging), (Some(0), true));
    assert_eq!(Phone::sample(&Value::Null), Phone::default());
    assert_eq!(
        Phone::sample(&json!({"batteryPercent":101,"charging":true})),
        Phone::default()
    );
    assert_eq!(Phone::sample(&json!({"model":"工作手机"})).battery, None);
}
struct Online(Arc<Gate>);
impl Drop for Online {
    fn drop(&mut self) {
        if let Ok(mut gallery) = self.0.gallery.lock() {
            gallery.connect(false)
        }
        if let Ok(mut s) = self.0.cast.lock() {
            s.reset()
        }
        if let Ok(mut q) = self.0.actions.lock() {
            q.take();
        }
        self.0.paste.phone(false);
        self.0.sequence.store(0, Ordering::Release);
        self.0.connection.store(0, Ordering::Release);
        if let Ok(mut receipts) = self.0.attachment_receipts.lock() {
            receipts.clear()
        }
        if let Ok(mut phone) = self.0.phone.lock() {
            *phone = Phone::default();
        }
        self.0.connected.store(false, Ordering::Release);
        self.0.changed();
    }
}
fn serve(
    socket: TcpStream,
    cfg: Arc<ServerConfig>,
    opening: listeners::Opening,
    hwnd: usize,
) -> io::Result<()> {
    // On Windows accepted sockets inherit non-blocking mode from the listener.
    socket.set_nonblocking(false)?;
    socket.set_nodelay(true)?;
    socket.set_read_timeout(Some(Duration::from_secs(7)))?;
    socket.set_write_timeout(Some(Duration::from_secs(10)))?;
    let conn = ServerConnection::new(cfg).map_err(|_| bad())?;
    let mut c = BufReader::new(StreamOwned::new(conn, socket));
    let request = read(&mut c, 4096)?;
    let Some((client, token)) = opening.route(&c.get_ref().sock, &request) else {
        return send(&mut c, &json!({"ok":false,"reason":"unauthorized"}));
    };
    if request["version"] == 1
        && request["kind"]
            .as_str()
            .is_some_and(|s| s.starts_with("nearby_"))
    {
        let gate = client.data().ok_or_else(closed)?;
        let peer = c.get_ref().sock.peer_addr()?.ip();
        let response = gate
            .pairing
            .lock()
            .map_err(|_| bad())?
            .response(peer, &request, &token);
        gate.changed();
        return send(&mut c, &response);
    }
    match request["kind"].as_str() {
        Some("device_select" | "device_watch" | "device_ack") => {
            return client.command(&mut c, &request, hwnd)
        }
        Some("ping") => return send(&mut c, &json!({"ok":true,"reason":"pong"})),
        _ => {}
    }
    let Some(active) = client.data() else {
        return send(&mut c, &json!({"ok":false,"reason":"device_inactive"}));
    };
    let gate = &active;
    match request["kind"].as_str() {
        Some("otp") => {
            let reason = gate
                .inbox
                .lock()
                .map_err(|_| bad())?
                .receive(&request, planner::now());
            if reason == "accepted" {
                gate.changed()
            }
            send(
                &mut c,
                &json!({"ok":matches!(reason,"accepted"|"duplicate"),"reason":reason}),
            )
        }
        Some(
            "update_watch" | "update_check" | "file_send" | "file_fetch" | "file_retry"
            | "file_result" | "file_cancel",
        ) => {
            c.get_mut()
                .sock
                .set_read_timeout(Some(Duration::from_secs(30)))?;
            c.get_mut()
                .sock
                .set_write_timeout(Some(Duration::from_secs(30)))?;
            gate.files.handle(gate, &mut c, &request)
        }
        Some("update_download") => updates::download(gate, &mut c, &request),
        Some("library_media") => gallery::receive(gate, &mut c, &request),
        Some("screen_stream_v2") => cast::video(gate, &mut c, client.lease.clone()),
        Some("audio_stream_v1") => cast::audio(gate, &mut c),
        Some("todo_blob") => wire::blob(&mut c, gate),
        Some("companion_watch") => {
            let hello = read(&mut c, 131072)?;
            if hello["kind"] != "hello" {
                return Err(bad());
            }
            client.claim_companion(gate)?;
            let _online = Online(gate.clone());
            gate.sequence.store(0, Ordering::Release);
            gate.paste
                .phone(hello["clipboard"] == true && hello["clipboardVersion"] == 2);
            let incompatible = !sync_compatible(&hello);
            gate.selection_deferred.store(false, Ordering::Release);
            gate.update_required.store(incompatible, Ordering::Release);
            gate.synced.store(false, Ordering::Release);
            for channel in &gate.sync_paused {
                channel.store(incompatible, Ordering::Release);
            }
            if let Ok(mut p) = gate.pairing.lock() {
                p.close()
            }
            if let Ok(mut gallery) = gate.gallery.lock() {
                gallery.connect(hello["library"] == true);
            }
            gate.presence(&hello["phone"]);
            if let Ok(mut s) = gate.cast.lock() {
                s.reset()
            }
            if hello["contentActions"] == true && gate.live() {
                *gate.actions.lock().map_err(|_| bad())? =
                    Some(Arc::new(actions::Queue::default()));
            }
            static NEXT_CONNECTION: AtomicU64 = AtomicU64::new(1);
            gate.connection.store(
                NEXT_CONNECTION.fetch_add(1, Ordering::Relaxed),
                Ordering::Release,
            );
            gate.changed();
            wire::companion(&mut c, gate, &hello, &client)
        }
        _ => Err(bad()),
    }
}
