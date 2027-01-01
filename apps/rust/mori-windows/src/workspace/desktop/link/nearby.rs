//! Passive LAN discovery. Only a new credential can be enrolled via the
//! short-lived comparison flow. Existing credentials answer signed rediscovery.
use super::*;
use ring::{
    hmac,
    rand::{SecureRandom, SystemRandom},
};
use std::{collections::VecDeque, net::UdpSocket};
fn hex(s: &str) -> bool {
    s.len() == 64
        && s.as_bytes()
            .iter()
            .all(|x| x.is_ascii_hexdigit() && !x.is_ascii_lowercase())
}
fn code(bytes: &[u8]) -> String {
    bytes.iter().map(|x| format!("{x:02X}")).collect()
}
fn random() -> Option<String> {
    let mut b = [0; 32];
    SystemRandom::new().fill(&mut b).ok()?;
    Some(code(&b))
}
fn clean(name: &str) -> String {
    name.chars().filter(|s|!s.is_control()&&!matches!(*s,'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2060}'..='\u{206f}')).take(40).collect::<String>().trim().into()
}
struct Pending {
    from: IpAddr,
    id: String,
    server: String,
    name: String,
    code: String,
    nonce: String,
    computer: bool,
    phone: bool,
}
pub struct Prompt {
    pub id: String,
    pub phone: String,
    pub code: String,
    pub until: Instant,
    pub approved: bool,
}
pub struct Pairing {
    pub(super) enrollment: Option<(PathBuf, Vec<u8>)>,
    pin: String,
    pub port: u16,
    name: String,
    until: Instant,
    may_discover: bool,
    pending: Option<Pending>,
    attempts: VecDeque<Instant>,
}
fn fail(s: &str) -> Value {
    json!({"ok":false,"reason":s})
}
impl Pairing {
    pub fn new(pin: String, port: u16, fresh: bool) -> Self {
        Self {
            enrollment: None,
            pin,
            port,
            name: clean(&std::env::var("COMPUTERNAME").unwrap_or_else(|_| "Mori".into())),
            until: Instant::now() + Duration::from_secs(if fresh { 120 } else { 0 }),
            may_discover: fresh,
            pending: None,
            attempts: VecDeque::new(),
        }
    }
    // Persist immediately before returning the credential. A canceled or
    // expired comparison never leaves behind an unreachable paired phone.
    pub(super) fn issue(&mut self) -> bool {
        if let Some((dest, bytes)) = &self.enrollment {
            if !self.may_discover
                || self.until <= Instant::now()
                || !matches!(dest.try_exists(), Ok(false))
                || atomic(dest, bytes).is_err()
            {
                return false;
            }
            self.enrollment = None;
        }
        self.may_discover = false;
        true
    }
    // Decide while holding the same mutex as response(). Once a credential
    // was issued (including through QR), closing a panel must never revoke it.
    pub(super) fn abandon_unissued(&mut self) -> bool {
        if !self.may_discover {
            return false;
        }
        self.close();
        true
    }
    pub fn close(&mut self) {
        self.may_discover = false;
        self.visible(false);
    }
    /// A dismissed invitation can be retried only while this is still
    /// a new, unissued identity. Signed rediscovery remains independent.
    pub fn visible(&mut self, on: bool) -> Option<(String, Instant)> {
        if !on {
            self.pending = None;
            self.until = Instant::now();
            return None;
        }
        if !self.may_discover {
            return None;
        }
        let now = Instant::now();
        if now >= self.until {
            self.pending = None;
            self.until = now + Duration::from_secs(120);
        }
        Some((self.name.clone(), self.until))
    }
    pub fn prompt(&self) -> Option<Prompt> {
        let p = self
            .pending
            .as_ref()
            .filter(|p| !(p.computer && p.phone) && Instant::now() < self.until)?;
        Some(Prompt {
            id: p.id.clone(),
            phone: p.name.clone(),
            code: p.code.clone(),
            until: self.until,
            approved: p.computer,
        })
    }
    pub fn decide(&mut self, id: &str, allow: bool) {
        if let Some(p) = self
            .pending
            .as_mut()
            .filter(|p| p.id == id && Instant::now() < self.until)
        {
            if allow {
                p.computer = true
            } else {
                self.visible(false);
            }
        }
    }
    pub fn response(&mut self, from: IpAddr, req: &Value, token: &str) -> Value {
        let now = Instant::now();
        if now >= self.until {
            return fail("pair_closed");
        }
        let kind = req["kind"].as_str().unwrap_or("");
        if kind == "nearby_begin" {
            if !self.may_discover {
                return fail("pair_closed");
            }
            let nonce = req["nonce"].as_str().unwrap_or("");
            let name = clean(req["name"].as_str().unwrap_or(""));
            if !hex(nonce) || name.is_empty() {
                return fail("pair_invalid");
            }
            if let Some(p) = self.pending.as_ref() {
                if p.from != from || p.nonce != nonce {
                    return fail("pair_busy");
                }
            } else {
                self.attempts
                    .retain(|t| t.elapsed() < Duration::from_secs(60));
                if self.attempts.len() >= 4 {
                    return fail("pair_rate");
                }
                self.attempts.push_back(now);
                let (Some(server), Some(id)) = (random(), random()) else {
                    return fail("pair_invalid");
                };
                let Ok(sum) = digest(format!("FNP1|{}|{nonce}|{server}|{id}", self.pin).as_bytes())
                else {
                    return fail("pair_invalid");
                };
                let code = (0..4)
                    .map(|i| sum[i * 4..i * 4 + 4].to_ascii_uppercase())
                    .collect::<Vec<_>>()
                    .join(" ");
                self.pending = Some(Pending {
                    from,
                    id,
                    server,
                    code,
                    name,
                    nonce: nonce.into(),
                    computer: false,
                    phone: false,
                });
            }
        }
        let Some(p) = self.pending.as_mut() else {
            return fail("pair_expired");
        };
        if from != p.from || kind != "nearby_begin" && req["sessionId"] != p.id {
            return fail("pair_expired");
        }
        match kind {
            "nearby_confirm" => p.phone = true,
            "nearby_cancel" => {
                self.pending = None;
                return json!({"ok":true,"reason":"pair_cancelled"});
            }
            "nearby_complete" => {
                if !(p.computer
                    && p.phone
                    && bool::from(
                        token
                            .as_bytes()
                            .ct_eq(req["token"].as_str().unwrap_or("").as_bytes()),
                    ))
                {
                    return fail("pair_not_ready");
                }
                self.close();
                return json!({"ok":true,"reason":"pair_complete"});
            }
            "nearby_status" | "nearby_begin" => {}
            _ => return fail("pair_invalid"),
        }
        let ready = p.phone && p.computer && kind != "nearby_begin";
        let mut result = json!({"ok":true,"reason":if ready{"pair_ready"}else{"pair_waiting"},"sessionId":p.id,"computerName":self.name,
            "serverNonce":p.server,"expiresInSeconds":self.until.duration_since(now).as_secs().max(1),"computerApproved":p.computer,"phoneApproved":p.phone,"pairingMode":"compare"});
        if ready {
            if !self.issue() {
                return fail("pair_save_failed");
            }
            result["token"] = json!(token);
            result["port"] = json!(self.port);
            result["pin"] = json!(self.pin);
        }
        result
    }
    pub(super) fn invitation(&self, q: &str) -> Option<String> {
        let mut parts = q.split('|');
        let mode = parts.next()?;
        if parts.next()? != "Q" {
            return None;
        }
        let nonce = parts.next()?;
        if !hex(nonce) {
            return None;
        }
        if mode == "FND1"
            && self.may_discover
            && self.until > Instant::now()
            && parts.next().is_none()
        {
            return Some(format!(
                "FND1|A|{nonce}|{}|{}",
                self.port,
                STANDARD.encode(&self.name)
            ));
        }
        None
    }
}

pub(super) fn signed_reply(q: &str, key: &hmac::Key, port: u16) -> Option<String> {
    let mut parts = q.strip_prefix("IBD1|Q|")?.split('|');
    let nonce = parts.next()?;
    if !hex(nonce) {
        return None;
    }
    let tag = parts.next()?;
    if !hex(tag) || parts.next().is_some() {
        return None;
    }
    let expected = code(hmac::sign(key, format!("IBD1|Q|{nonce}").as_bytes()).as_ref());
    if !bool::from(expected.as_bytes().ct_eq(tag.as_bytes())) {
        return None;
    }
    let msg = format!("IBD1|A|{nonce}|{port}");
    Some(format!(
        "{msg}|{}",
        code(hmac::sign(key, msg.as_bytes()).as_ref())
    ))
}
pub struct Discovery {
    socket: UdpSocket,
    start: Instant,
    served: u32,
}
pub(super) fn discovery_key(token: &str) -> Option<hmac::Key> {
    if !hex(token) {
        return None;
    }
    let bytes = (0..32)
        .map(|i| u8::from_str_radix(&token[2 * i..2 * i + 2], 16))
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    Some(hmac::Key::new(hmac::HMAC_SHA256, &bytes))
}
// A connected UDP socket resolves the local route without sending a datagram.
fn return_address(peer: SocketAddr) -> Option<Ipv4Addr> {
    let route = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    route.connect(peer).ok()?;
    match route.local_addr().ok()?.ip() {
        IpAddr::V4(ip) => Some(ip),
        _ => None,
    }
}
impl Discovery {
    // A subnet broadcast does not target the unicast address of any one
    // adapter. Only the discovery socket receives broadcasts. Before sending
    // any reply, require the return route to own a live private TLS listener.
    pub fn bind() -> Option<Self> {
        if cfg!(test) {
            return None;
        }
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 32642)).ok()?;
        socket.set_nonblocking(true).ok()?;
        Some(Self {
            socket,
            start: Instant::now(),
            served: 0,
        })
    }
    pub fn poll(&mut self, reply: impl Fn(&str, Ipv4Addr) -> Option<String>) {
        if self.start.elapsed() >= Duration::from_secs(1) {
            self.start = Instant::now();
            self.served = 0;
        }
        let mut data = [0; 181];
        for _ in 0..8 {
            let Ok((n, peer)) = self.socket.recv_from(&mut data) else {
                break;
            };
            if self.served >= 10 || n > 180 || !matches!(peer.ip(),IpAddr::V4(v) if v.is_private())
            {
                continue;
            }
            let Ok(q) = std::str::from_utf8(&data[..n]) else {
                continue;
            };
            if !((n == 71 && q.starts_with("FND1|Q|")) || (n == 136 && q.starts_with("IBD1|Q|"))) {
                continue;
            }
            if let Some(answer) = return_address(peer).and_then(|ip| reply(q, ip)) {
                self.served += 1;
                let _ = self.socket.send_to(answer.as_bytes(), peer);
            }
        }
    }
}
#[test]
fn only_mutual_consent_in_the_current_session_returns_a_credential() {
    let token = "B".repeat(64);
    let mut pairing = Pairing::new("A".repeat(64), 32643, true);
    let from = IpAddr::V4(Ipv4Addr::LOCALHOST);
    assert!(pairing.visible(true).is_some());
    pairing.visible(false);
    assert_eq!(
        pairing.response(from, &json!({"kind":"nearby_begin"}), &token)["reason"],
        "pair_closed"
    );
    assert!(pairing.visible(true).is_some());
    let first = pairing.response(
        from,
        &json!({"kind":"nearby_begin","name":"Phone","nonce":"1".repeat(64)}),
        &token,
    );
    let mut other = Pairing::new("C".repeat(64), 32644, true);
    let begin = other.response(
        from,
        &json!({"kind":"nearby_begin","name":"Desk","nonce":"2".repeat(64)}),
        &token,
    );
    let id = begin["sessionId"].as_str().unwrap();
    other.decide(id, true);
    assert!(other.prompt().is_some_and(|p| p.approved));
    other.decide(id, false);
    assert!(other.prompt().is_none());
    assert_eq!(
        other.response(
            from,
            &json!({"kind":"nearby_confirm","sessionId":id}),
            &token
        )["reason"],
        "pair_closed"
    );
    let follow = json!({"kind":"nearby_confirm","sessionId":first["sessionId"]});
    assert!(pairing.response(from, &follow, &token)["token"].is_null());
    pairing.decide(first["sessionId"].as_str().unwrap(), true);
    assert_eq!(
        pairing.response(from, &follow, &token)["reason"],
        "pair_ready"
    );
    assert!(
        pairing.response(IpAddr::V4(Ipv4Addr::UNSPECIFIED), &follow, &token)["token"].is_null()
    );
    assert!(pairing.visible(true).is_none());
    assert!(Pairing::new("C".repeat(64), 32643, false)
        .visible(true)
        .is_none());
    pairing.close();
    assert!(pairing.response(from, &follow, &token)["token"].is_null());
}

#[test]
fn cancel_only_discards_a_never_issued_invitation() {
    let new = |fresh| Pairing::new("A".repeat(64), 32641, fresh);
    let mut canceled = new(true);
    assert!(canceled.abandon_unissued());
    assert!(canceled.visible(true).is_none());
    assert!(!new(false).abandon_unissued());
    let mut issued = new(true);
    let from = IpAddr::V4(Ipv4Addr::LOCALHOST);
    let hello = json!({"kind":"nearby_begin","name":"Test","nonce":"B".repeat(64)});
    let start = issued.response(from, &hello, "fixture");
    let id = start["sessionId"].as_str().unwrap();
    issued.decide(id, true);
    let confirm = json!({"kind":"nearby_confirm","sessionId":id});
    assert_eq!(issued.response(from, &confirm, "fixture")["reason"], "pair_ready");
    assert!(!issued.abandon_unissued());
}
