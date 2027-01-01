//! Transient notifications from the authenticated companion. No persistence,
//! logging, or automatic clipboard writes.
use super::*;
use std::{
    collections::{hash_map::RandomState, VecDeque},
    hash::BuildHasher,
    time::Instant,
};
#[derive(Default)]
pub(super) struct Inbox {
    pending: VecDeque<Item>,
    seen: VecDeque<(Instant, u64, u64)>,
    salt: RandomState,
}
pub(crate) struct Item {
    digits: Vec<u8>,
    until: Instant,
}
impl Drop for Item {
    fn drop(&mut self) {
        self.digits.fill(0)
    }
}
pub(crate) struct Transient {
    item: Item,
    owner: Weak<Gate>,
}
impl Transient {
    pub fn live(&self) -> bool {
        Instant::now() < self.item.until && self.owner.upgrade().is_some_and(|g| g.live())
    }
    pub fn text(&self) -> &str {
        std::str::from_utf8(&self.item.digits).unwrap_or("")
    }
}
impl Inbox {
    fn discard_old(&mut self, now: Instant) {
        self.pending.retain(|item| item.until > now);
        self.seen
            .retain(|(at, _, _)| now.duration_since(*at) < Duration::from_secs(120));
    }
    pub(super) fn receive(&mut self, v: &Value, now: i64) -> &'static str {
        let Some(id) = v["id"]
            .as_str()
            .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 80)
        else {
            return "invalid_message";
        };
        let Some(sent) = v["sentAt"]
            .as_i64()
            .filter(|t| (now - 120000..=now + 30000).contains(t))
        else {
            return "stale";
        };
        let end = match v.get("expiresAt") {
            None | Some(Value::Null) => sent + 120000,
            Some(t) => match t.as_i64() {
                Some(x) if x > sent && x - sent <= 60000 => x,
                _ => return "stale",
            },
        };
        if end <= now {
            return "stale";
        }
        let Some(digits) = v["code"]
            .as_str()
            .filter(|s| (4..=8).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit()))
        else {
            return "invalid_content";
        };
        let Some(source)=v["source"].as_str().filter(|s|s.encode_utf16().count()<=40&&!s.chars().any(|c|c.is_control()||matches!(c,'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')))else{return "invalid_content"};
        let tick = Instant::now();
        self.discard_old(tick);
        let (identity, pair) = (self.salt.hash_one(id), self.salt.hash_one((source, digits)));
        if self
            .seen
            .iter()
            .any(|(_, a, b)| *a == identity || *b == pair)
        {
            return "duplicate";
        }
        if self.pending.len() >= 10 || self.seen.len() >= 500 {
            return "busy";
        }
        self.seen.push_back((tick, identity, pair));
        self.pending.push_back(Item {
            digits: digits.as_bytes().to_vec(),
            until: tick + Duration::from_millis((end - now).min(120000) as u64),
        });
        "accepted"
    }
}
impl Server {
    pub(crate) fn next_notice(&self) -> Option<Transient> {
        if !self.gate.live() {
            return None;
        }
        let mut queue = self.gate.inbox.lock().ok()?;
        queue.discard_old(Instant::now());
        Some(Transient {
            item: queue.pending.pop_front()?,
            owner: Arc::downgrade(&self.gate),
        })
    }
}
#[test]
fn invalid_expired_and_replayed_notices_stay_out_of_queue() {
    let mut q = Inbox::default();
    let mut v =
        json!({"id":"sample","sentAt":1000,"expiresAt":3000,"source":"模拟","code":"123456"});
    assert_eq!(q.receive(&v, 3000), "stale");
    assert_eq!(q.receive(&v, 1500), "accepted");
    assert_eq!(q.receive(&v, 1500), "duplicate");
    v["id"] = json!("another");
    assert_eq!(q.receive(&v, 1500), "duplicate");
    v["code"] = json!("invalid");
    assert_eq!(q.receive(&v, 1500), "invalid_content");
    assert_eq!(q.pending.len(), 1);
    q.discard_old(Instant::now() + Duration::from_secs(2));
    assert!(q.pending.is_empty());
}
