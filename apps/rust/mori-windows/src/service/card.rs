//! Native owner of the taskbar todo card. Only the UI thread mutates this
//! state. The transport reader decodes images without blocking window input.
mod items;
#[cfg(test)]
mod tests;

use super::{Event, Service, Shared, WriteRequest, MAX_COMMAND, PANEL_REPLY};
use crate::codec;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Weak},
    time::{Duration, Instant},
};
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

const UPDATE: u32 = 9;
const RESPONSE: u32 = 10;
const IMAGE: u32 = 11;
const PREFIX: &str = "rust-card-";

#[derive(Debug)]
enum Pending {
    Summary(String),
    Page {
        generation: u64,
        group: String,
        append: bool,
    },
    Photo {
        generation: u64,
        row: String,
        id: String,
        sha: String,
    },
    Mutation {
        generation: u64,
    },
}

struct Request {
    callback: u32,
    at: Instant,
    kind: Pending,
}
pub(super) struct Core {
    owner: Weak<Shared>,
    todo: items::Todo,
    context: Value,
    day: String,
    next: u32,
    waiting: HashMap<u32, Request>,
    updates: VecDeque<Event>,
}

fn today() -> String {
    let mut time = unsafe { std::mem::zeroed() };
    unsafe {
        GetLocalTime(&mut time);
    }
    format!("{:04}-{:02}-{:02}", time.wYear, time.wMonth, time.wDay)
}
fn field<'a>(o: &'a Value, key: &str) -> &'a str {
    o.get(key).and_then(Value::as_str).unwrap_or("")
}
fn number(o: &Value, key: &str) -> i64 {
    o.get(key).and_then(Value::as_i64).unwrap_or(0)
}
fn flag(o: &Value, key: &str) -> bool {
    o.get(key).and_then(Value::as_bool).unwrap_or(false)
}
fn list<'a>(o: &'a Value, key: &str) -> &'a [Value] {
    o.get(key)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

pub(super) fn decode(line: &[u8]) -> Option<Event> {
    let rest = line.strip_prefix(br#"{"id":"rust-card-"#)?;
    let end = rest.iter().position(|b| *b == b'"')?;
    let token = std::str::from_utf8(&rest[..end]).ok()?;
    let image = token.starts_with('p');
    let tag = token
        .strip_prefix('p')
        .unwrap_or(token)
        .parse::<u32>()
        .ok()?;
    let (kind, bytes) = if image {
        let bytes = serde_json::from_slice::<Value>(line)
            .ok()
            .and_then(|v| {
                let body = &v["result"];
                (flag(&v, "ok") && field(body, "format") == "image")
                    .then(|| STANDARD.decode(field(body, "data")).ok())
                    .flatten()
            })
            .unwrap_or_default();
        (IMAGE, bytes)
    } else {
        (RESPONSE, line.to_vec())
    };
    Some(Event { kind, tag, bytes })
}

impl Core {
    pub(super) fn new(owner: &Arc<Shared>) -> Self {
        Self {
            owner: Arc::downgrade(owner),
            todo: Default::default(),
            context: Value::Null,
            day: today(),
            next: 0,
            waiting: HashMap::new(),
            updates: VecDeque::new(),
        }
    }
    fn available(&self) -> bool {
        !self.context.is_null()
    }
    fn matches(&self, value: &Value) -> bool {
        self.available()
            && field(&self.context, "deviceId") == field(value, "deviceId")
            && number(&self.context, "generation") == number(value, "generation")
    }
    fn update(&mut self, config: Value) {
        self.updates.retain(|e| e.kind != UPDATE);
        self.updates.push_back(Event {
            kind: UPDATE,
            tag: 0,
            bytes: codec::encode(&config),
        });
    }
    fn complete(&mut self, tag: u32, value: Value) {
        if tag != 0 {
            self.updates.push_back(Event {
                kind: PANEL_REPLY,
                tag,
                bytes: codec::encode(&value),
            });
        }
    }
    fn clear(&mut self) {
        self.context = Value::Null;
        for (_, tag) in std::mem::take(&mut self.todo.committed) {
            self.complete(tag, Value::Null);
        }
        self.todo = Default::default();
        for e in &mut self.updates {
            if e.kind == PANEL_REPLY {
                e.bytes = vec![0];
            }
        }
        for (_, req) in self.waiting.drain() {
            if req.callback != 0 {
                self.updates.push_back(Event {
                    kind: PANEL_REPLY,
                    tag: req.callback,
                    bytes: vec![0],
                });
            }
        }
        self.update(json!({"island":true,"enabled":false,"privacy":true}));
    }
    fn configure(&mut self, meta: &Value) {
        let ctx = &meta["context"];
        if !flag(meta, "enabled")
            || field(ctx, "deviceId").is_empty()
            || number(ctx, "generation") <= 0
        {
            if self.available() {
                self.clear()
            }
            return;
        }
        if !self.matches(ctx) {
            if self.available() {
                self.clear()
            }
            self.context = json!({"deviceId":ctx["deviceId"],"generation":ctx["generation"]});
            self.day = today();
        }
        self.observe_card(field(meta, "memoryPath"), number(meta, "revision"));
    }

    fn send(&mut self, kind: Pending, tag: u32, method: &str, args: Value) -> bool {
        if self.waiting.len() >= 24 || !self.available() {
            return false;
        }
        let Some(owner) = self.owner.upgrade() else {
            return false;
        };
        self.next = self.next.wrapping_add(1).max(1);
        let id = self.next;
        let marker = if matches!(kind, Pending::Photo { .. }) {
            "p"
        } else {
            ""
        };
        let Ok(request) = serde_json::to_string(&json!({
            "version":1,"id":format!("{PREFIX}{marker}{id}"),"context":self.context,
            "method":method,"arguments":args
        })) else {
            return false;
        };
        if request.len() > MAX_COMMAND
            || request.len() > 65536 && request.encode_utf16().count() > 65536
        {
            return false;
        }
        let m = owner.lock();
        if !m.writer.as_ref().is_some_and(|tx| {
            tx.try_send(WriteRequest {
                data: request.into_bytes(),
                ack: false,
            })
            .is_ok()
        }) {
            return false;
        }
        self.waiting.insert(
            id,
            Request {
                callback: tag,
                at: Instant::now(),
                kind,
            },
        );
        true
    }
    pub(super) fn take(&mut self) -> Option<Event> {
        self.updates.pop_front()
    }
    pub(super) fn receive(&mut self, packet: Event) -> Option<Event> {
        if !matches!(packet.kind, RESPONSE | IMAGE) {
            return Some(packet);
        }
        let req = self.waiting.remove(&packet.tag)?;
        let tag = req.callback;
        if let Pending::Photo {
            generation,
            row,
            id,
            sha,
        } = req.kind
        {
            if packet.kind == IMAGE
                && !packet.bytes.is_empty()
                && self.same_card(generation)
                && self.image_allowed(&row, &id, &sha)
            {
                return Some(Event {
                    kind: PANEL_REPLY,
                    tag,
                    bytes: codec::byte_list(&packet.bytes),
                });
            }
            self.complete(tag, Value::Null);
            return None;
        }
        let mut raw = serde_json::from_slice::<Value>(&packet.bytes).unwrap_or_default();
        let valid = self.matches(&raw["context"]);
        let ok = valid && flag(&raw, "ok");
        let body = raw.get_mut("result").map(Value::take).unwrap_or_default();
        self.card_reply(
            tag,
            req.kind,
            ok,
            body,
            if valid {
                field(&raw["error"], "message")
            } else {
                "工作区已切换，请重试。"
            },
        );
        None
    }
    fn tick(&mut self) {
        if !self.available() {
            return;
        }
        if !self.waiting.is_empty() {
            let late: Vec<_> = self
                .waiting
                .iter()
                .filter(|(_, v)| v.at.elapsed() >= Duration::from_secs(120))
                .map(|(&k, _)| k)
                .collect();
            for id in late {
                if let Some(req) = self.waiting.remove(&id) {
                    self.card_reply(
                        req.callback,
                        req.kind,
                        false,
                        Value::Null,
                        "操作未完成，请检查后台状态。",
                    );
                }
            }
        }
        self.tick_card();
    }
}

// The Win32 host owns the handle and serializes these calls on its UI thread.
// Configuration and actions use the same typed codec as the card surface.
#[no_mangle]
pub unsafe extern "C" fn mori_service_card(
    service: &mut Service,
    op: u32,
    data: *const u8,
    len: usize,
    tag: u32,
) -> i32 {
    let state = &mut service.card;
    match op {
        0 => state.clear(),
        4 => state.tick(),
        1..=3 => {
            if data.is_null() || len == 0 || len > MAX_COMMAND {
                return 0;
            }
            let input = unsafe { std::slice::from_raw_parts(data, len) };
            let Some(value) = codec::decode(input).filter(Value::is_object) else {
                return 0;
            };
            match op {
                1 => state.configure(&value),
                2 => {
                    state.card_action(value, tag);
                }
                3 => {
                    state.photo(value, tag);
                }
                _ => unreachable!(),
            }
        }
        _ => return 0,
    }
    if !state.updates.is_empty() {
        service.shared.post();
    }
    1
}
