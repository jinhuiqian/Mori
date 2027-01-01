//! Only the selected workspace may use the notification reader. The listener,
//! queue and access request all expire together on lock, disable or switch.
use super::{link, planner, store};
use serde_json::{json, Value};
use std::{
    collections::{HashSet, VecDeque},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, Weak,
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
mod reader;
pub(super) const CHANGED: u32 = WM_APP + 0x417;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Access {
    #[default]
    Checking,
    Watching,
    Permission,
    Error,
}
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct View {
    pub access: Access,
    pub delivery: &'static str,
}
struct Notice {
    key: (u32, i64),
    title: &'static str,
    body: String,
}
struct Pending {
    id: String,
    title: &'static str,
    body: String,
    at: i64,
    sent: Option<Instant>,
}
struct Queue {
    view: View,
    started: i64,
    seen: HashSet<(u32, i64)>,
    pending: VecDeque<Pending>,
    latest: String,
    verified: Option<Instant>,
    epoch: u64,
}
impl Queue {
    fn new(now: i64) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            started: now,
            view: View::default(),
            seen: Default::default(),
            pending: Default::default(),
            latest: String::new(),
            verified: None,
            epoch: NEXT.fetch_add(1, Ordering::Relaxed),
        }
    }
    fn expire(&mut self, now: i64) {
        self.pending.retain(|p| {
            let live = now - p.at <= 300_000 && p.at <= now + 5000;
            if !live && p.id == self.latest {
                self.view.delivery = "提醒已过期，未送达手机"
            }
            live
        })
    }
    fn update(&mut self, now: i64, result: Result<Vec<Notice>, Access>) {
        let Ok(mut entries) = result else {
            let access = result.err().unwrap_or(Access::Error);
            if self.view.access != access {
                *self = Self::new(now);
                self.view.access = access
            }
            return;
        };
        let first = self.verified.is_none();
        self.verified = Some(Instant::now());
        self.view.access = Access::Watching;
        self.expire(now);
        entries.sort_by_key(|v| v.key.1);
        let mut current = HashSet::new();
        for notice in entries {
            let (id, at) = notice.key;
            current.insert(notice.key);
            if !self.seen.insert(notice.key)
                || first
                || at < self.started
                || at > now + 5000
                || now - at > 300_000
            {
                continue;
            }
            let Ok(key) = store::digest(format!("windows-codex:{id}:{at}").as_bytes()) else {
                continue;
            };
            let key = key.to_ascii_uppercase();
            if self.pending.len() >= 32 {
                self.pending.pop_front();
            }
            self.latest = key.clone();
            self.view.delivery = "已收到 Codex 通知，等待手机连接";
            self.pending.push_back(Pending {
                id: key,
                title: notice.title,
                body: notice.body,
                at: now,
                sent: None,
            });
        }
        if self.seen.len() > 2048 {
            self.seen = current
        }
    }
    fn outgoing(&mut self, now: i64) -> Vec<Value> {
        self.expire(now);
        if self.view.access != Access::Watching
            || self
                .verified
                .is_none_or(|t| t.elapsed() > Duration::from_millis(2400))
        {
            return vec![];
        }
        let mut messages = vec![];
        for item in self.pending.iter_mut().take(2) {
            if item
                .sent
                .is_some_and(|t| t.elapsed() < Duration::from_millis(1500))
            {
                continue;
            }
            if item.sent.is_none() && item.id == self.latest {
                self.view.delivery = "已发送，等待手机确认"
            }
            item.sent = Some(Instant::now());
            messages.push(
                json!({"kind":"codex_notice","id":item.id,"type":"windows","at":item.at,
                "title":item.title,"body":item.body,"notificationEpoch":self.epoch}),
            );
        }
        messages
    }
    fn ack(&mut self, v: &Value) {
        let Some(index) = self
            .pending
            .iter()
            .position(|p| p.sent.is_some() && v["id"] == p.id)
        else {
            return;
        };
        let status = v["status"].as_str().unwrap_or("");
        if self.latest == self.pending[index].id {
            self.view.delivery = match status {
                "shown" | "duplicate" => "手机已显示 Codex 通知",
                "blocked" => "请允许手机端 Mori 发送通知",
                "channel_blocked" => "请在手机系统设置中开启 Codex 通知渠道",
                "disabled" => "手机已关闭 Codex 提醒",
                "ignored" => "手机未显示通知，请检查两端时间和版本",
                _ => "手机已处理，未提供显示回执",
            }
        }
        if !matches!(status, "blocked" | "channel_blocked") {
            self.pending.remove(index);
        }
    }
}
pub(super) struct Scope {
    hwnd: usize,
    live: AtomicBool,
    state: Mutex<Queue>,
}
impl Scope {
    fn new(hwnd: usize) -> Self {
        Self {
            hwnd,
            live: AtomicBool::new(true),
            state: Mutex::new(Queue::new(planner::now())),
        }
    }
    fn active(&self) -> bool {
        self.live.load(Ordering::Acquire)
    }
    fn change<T: Default>(&self, f: impl FnOnce(&mut Queue) -> T) -> T {
        let Ok(mut q) = self.state.lock() else {
            return T::default();
        };
        if !self.active() {
            return T::default();
        }
        let before = q.view;
        let value = f(&mut q);
        if before != q.view && self.hwnd != 0 {
            unsafe {
                PostMessageW(self.hwnd as _, CHANGED, 0, 0);
            }
        }
        value
    }
    pub(super) fn outgoing(&self) -> Vec<Value> {
        self.change(|q| q.outgoing(planner::now()))
    }
    pub(super) fn valid(&self, packet: &Value) -> bool {
        self.change(|q| {
            packet["notificationEpoch"] == q.epoch
                && q.view.access == Access::Watching
                && q.pending.iter().any(|p| packet["id"] == p.id)
        })
    }
    pub(super) fn ack(&self, v: &Value) {
        self.change(|q| q.ack(v))
    }
    fn close(&self) {
        self.live.store(false, Ordering::Release);
        if let Ok(mut q) = self.state.lock() {
            *q = Queue::new(planner::now())
        }
    }
}
pub(super) struct Permission(reader::Permission);
pub(super) fn request_permission() -> Permission {
    Permission(if cfg!(test) { Ok(None) } else { reader::request() })
}

struct Watch {
    device: String,
    scope: Arc<Scope>,
    thread: Option<thread::Thread>,
}
impl Drop for Watch {
    fn drop(&mut self) {
        self.scope.close();
        if let Some(t) = &self.thread {
            t.unpark()
        }
    }
}
#[derive(Default)]
pub(super) struct Monitor {
    watch: Option<Watch>,
    installed: std::cell::Cell<Option<(Instant, bool)>>,
}
impl Monitor {
    #[cfg(test)]
    pub fn fixture(&self) {
        let now = planner::now();
        self.watch.as_ref().unwrap().scope.change(|queue| {
            queue.update(now, Ok(vec![]));
            queue.update(
                now,
                Ok(vec![Notice {
                    key: (7, now),
                    title: "Codex 任务完成",
                    body: "fixture".into(),
                }]),
            )
        });
    }
    pub fn installed(&self) -> bool {
        if let Some((checked, result)) = self.installed.get() {
            if checked.elapsed() < Duration::from_secs(10) {
                return result;
            }
        }
        let result = reader::installed();
        self.installed.set(Some((Instant::now(), result)));
        result
    }
    pub fn watching(&self, device: &str) -> bool {
        self.watch.as_ref().is_some_and(|w| w.device == device)
    }
    pub fn stop(&mut self) {
        self.watch = None
    }
    pub fn view(&self) -> View {
        self.watch
            .as_ref()
            .map_or_else(View::default, |w| w.scope.change(|q| q.view))
    }
    pub fn sync(&mut self, hwnd: usize, device: &str, peer: Option<&link::Server>, request: Option<Permission>) {
        let Some(server) = peer else {
            self.stop();
            return;
        };
        if request.is_some() || self.watch.as_ref().is_none_or(|v| v.device != device) {
            self.stop();
            let scope = Arc::new(Scope::new(hwnd));
            let worker = scope.clone();
            let thread = if cfg!(test) {
                None
            } else {
                let access = request.map_or(Ok(None), |p| p.0);
                thread::Builder::new()
                    .name("mori-notifications".into())
                    .spawn(move || reader::run(worker, access))
                    .ok()
                    .map(|t| t.thread().clone())
            };
            if thread.is_none() {
                scope.change(|q| q.view.access = Access::Error)
            }
            self.watch = Some(Watch {
                device: device.into(),
                scope,
                thread,
            })
        }
        server.bind_notifications(self.weak())
    }
    fn weak(&self) -> Weak<Scope> {
        self.watch
            .as_ref()
            .map_or_else(Weak::new, |v| Arc::downgrade(&v.scope))
    }
}
#[test]
fn notifications_skip_history_revoke_and_expire() {
    let row = |id, at| Notice {
        key: (id, at),
        title: "Codex 需要确认",
        body: "fixture".into(),
    };
    let mut q = Queue::new(100);
    q.update(110, Ok(vec![row(1, 110)]));
    assert!(q.outgoing(110).is_empty());
    q.update(
        150,
        Ok(vec![row(1, 110), row(2, 130), row(3, 99), row(4, 6000)]),
    );
    let sent = q.outgoing(150);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["body"], "fixture");
    q.ack(&json!({"id":"other","status":"shown"}));
    assert_eq!(q.pending.len(), 1);
    q.ack(&json!({"id":sent[0]["id"],"status":"blocked"}));
    assert_eq!(q.pending.len(), 1);
    q.ack(&json!({"id":sent[0]["id"],"status":"duplicate"}));
    assert!(q.pending.is_empty());
    q.update(200, Ok(vec![row(5, 199)]));
    q.update(201, Err(Access::Permission));
    assert!(q.pending.is_empty() && q.view.delivery.is_empty());
    q.update(202, Ok(vec![row(5, 199)]));
    q.update(210, Ok(vec![row(6, 205)]));
    assert!(q.outgoing(300211).is_empty());
    let scope = Scope::new(0);
    let now = planner::now();
    scope.change(|q| {
        q.update(now, Ok(vec![]));
        q.update(now, Ok(vec![row(9, now)]))
    });
    let packet = scope.outgoing().remove(0);
    assert!(scope.valid(&packet));
    scope.close();
    assert!(!scope.valid(&packet));
}
