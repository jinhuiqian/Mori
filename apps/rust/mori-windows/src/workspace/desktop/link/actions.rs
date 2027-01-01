//! Bind prepared links and pending notifications to one authenticated session.
use super::*;
use std::{sync::OnceLock, time::Instant};
type Status = Result<(), &'static str>;
const GONE: &str = "手机已切换或离线，请重新选择。";
const WAIT: &str = "未收到手机确认，请检查手机通知。";
#[derive(Default)]
pub(super) struct Queue(Mutex<Option<Pending>>);
struct Pending {
    id: String,
    packet: Option<Value>,
    active: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
    expires: Instant,
    tx: mpsc::Sender<Status>,
}
impl Pending {
    fn valid(&self) -> bool {
        self.active.load(Ordering::Acquire)
            && self.running.load(Ordering::Acquire)
            && Instant::now() < self.expires
    }
}
impl Queue {
    pub(super) fn take(&self) -> Option<Value> {
        let mut pending = self.0.lock().ok()?;
        if !pending.as_ref()?.valid() {
            pending.take();
            return None;
        }
        pending.as_mut()?.packet.take()
    }
    pub(super) fn ack(&self, frame: &Value) {
        let Ok(mut pending) = self.0.lock() else {
            return;
        };
        if !pending
            .as_ref()
            .is_some_and(|v| v.packet.is_none() && frame["id"] == v.id && v.valid())
        {
            return;
        }
        let status = match frame["status"].as_str() {
            Some("shown") => Ok(()),
            Some("disabled") => Err("请允许手机端 Mori 显示通知。"),
            _ => Err("手机未接收，请检查两端时间和所选内容。"),
        };
        if let Some(v) = pending.take() {
            let _ = v.tx.send(status);
        }
    }
}
#[derive(Clone)]
pub(crate) struct Target {
    queue: Weak<Queue>,
    preview: Arc<OnceLock<String>>,
}
impl Server {
    pub(crate) fn action_target(&self) -> Option<Target> {
        if !self.connected() || !self.gate.live() {
            return None;
        }
        Some(Target {
            queue: Arc::downgrade(self.gate.actions.lock().ok()?.as_ref()?),
            preview: Default::default(),
        })
    }
}
pub(crate) fn web(input: &str) -> Option<&str> {
    use windows_sys::Win32::Networking::WinHttp::*;
    let s = input.trim();
    let (scheme, rest) = s.split_once("://")?;
    if !(scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        || s.encode_utf16().count() > 4096
        || s.chars().any(|c| c.is_control() || c.is_whitespace())
        || s.contains(['\\', '"', '<', '>', '\u{60}'])
    {
        return None;
    }
    let host = rest.split(['/', '?', '#']).next()?;
    if host.is_empty() || host.contains('@') || host.contains('%') {
        return None;
    }
    if s.match_indices('%').any(|(n, _)| {
        !s.as_bytes()
            .get(n + 1..n + 3)
            .is_some_and(|v| v.iter().all(u8::is_ascii_hexdigit))
    }) {
        return None;
    }
    let url = crate::data::wide(s);
    unsafe {
        let mut parts: URL_COMPONENTS = std::mem::zeroed();
        parts.dwStructSize = std::mem::size_of_val(&parts) as u32;
        parts.dwHostNameLength = u32::MAX;
        (WinHttpCrackUrl(url.as_ptr(), 0, 0, &mut parts) != 0 && parts.dwHostNameLength > 0)
            .then_some(s)
    }
}
impl Target {
    pub(crate) fn inspect(&self, text: &str) -> bool {
        if self.queue.strong_count() == 0 || web(text).is_none() {
            return false;
        }
        digest(text.as_bytes()).is_ok_and(|hash| self.preview.set(hash).is_ok())
    }
    pub(crate) fn notify(
        &self,
        text: &str,
        active: Arc<AtomicBool>,
        running: Arc<AtomicBool>,
    ) -> Status {
        let url = web(text).ok_or("请选择只含一个网页链接的文字。")?;
        if self.preview.get() != Some(&digest(text.as_bytes())?) {
            return Err("文字已变化，请重新选择。");
        }
        let id = crate::todo::draft::id().ok_or(GONE)?;
        let (tx, rx) = mpsc::channel();
        let expires = Instant::now() + Duration::from_secs(5);
        {
            let q = self.queue.upgrade().ok_or(GONE)?;
            let mut slot = q.0.lock().map_err(|_| GONE)?;
            if slot.as_ref().is_some_and(Pending::valid) {
                return Err("正在等待手机确认。");
            }
            let packet = json!({"kind":"content_action","id":id,"action":"web","value":url,"at":super::super::planner::now()});
            *slot = Some(Pending {
                id: id.clone(),
                packet: Some(packet),
                active: active.clone(),
                running: running.clone(),
                expires,
                tx,
            });
        }
        let result = loop {
            if !active.load(Ordering::Acquire) || !running.load(Ordering::Acquire) {
                break Err("处理已取消。");
            }
            if Instant::now() >= expires {
                break Err(WAIT);
            }
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(v) => break v,
                Err(mpsc::RecvTimeoutError::Disconnected) => break Err(GONE),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        };
        if let Some(q) = self.queue.upgrade() {
            if let Ok(mut slot) = q.0.lock() {
                if slot.as_ref().is_some_and(|v| v.id == id) {
                    slot.take();
                }
            }
        }
        result
    }
}
