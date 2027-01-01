//! One invitation, one authenticated companion epoch, one capture. Input
//! always refers to the frame actually displayed, not just the last header.
use super::{playback, transport};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
pub fn wall() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
fn ticks() -> u64 {
    unsafe { windows_sys::Win32::System::SystemInformation::GetTickCount64() }
}
pub fn id() -> String {
    crate::todo::draft::id().unwrap_or_default()
}

#[test]
fn mirror_notification_ids_are_ephemeral_and_do_not_grant_capture() {
    let mut s = Invitations::default();
    s.reset();
    s.press();
    let offer = s.poll().0.unwrap();
    let notice = offer["notice"].as_str().unwrap();
    assert_eq!(notice.len(), 32);
    assert_ne!(s.lease().1, notice);
    assert!(s.claim((s.lease().0, notice.to_owned())).is_none());
    let original = s.lease();
    s.press();
    let cancelled = s.poll().0.unwrap();
    assert_eq!(cancelled["kind"], "mirror_cancelled");
    assert_eq!(cancelled["notice"], notice);
    assert!(s.claim(original).is_none());
    s.press();
    let next = s.poll().0.unwrap();
    let decline = |v: &Value| json!({"kind":"mirror_cancel","request":"","notice":v["notice"]});
    assert!(!s.incoming(&decline(&offer)));
    assert!(s.incoming(&decline(&next)));
    assert_eq!(s.button(), "邀请投屏");
    s.press();
    let timeout = s.poll().0.unwrap();
    s.deadline = ticks().max(1);
    let (frame, expired) = s.poll();
    let frame = frame.unwrap();
    assert!(expired);
    assert_eq!(frame["reason"], "expired");
    assert_eq!(frame["notice"], timeout["notice"]);
    assert!(s.poll().0.is_none());
}
#[derive(Default)]
pub struct Invitations {
    epoch: i64,
    deadline: u64,
    offer: String,
    // Public notification ID. Never send the local capture lease.
    notice: String,
    phone: String,
    send: Option<Value>,
    screen: Option<Arc<Session>>,
    pub error: bool,
}
impl Invitations {
    pub fn reset(&mut self) {
        if let Some(v) = self.screen.take() {
            v.end()
        }
        *self = Self {
            epoch: self.epoch.saturating_add(1),
            ..Self::default()
        }
    }
    pub fn button(&self) -> &'static str {
        if self.screen.as_ref().is_some_and(|v| v.alive()) {
            "结束投屏"
        } else if self.deadline > ticks() {
            if self.offer.is_empty() {
                "接受投屏"
            } else {
                "取消邀请"
            }
        } else if self.error {
            "重试投屏"
        } else {
            "邀请投屏"
        }
    }
    pub fn incoming_ticket(&self) -> Option<String> {
        (self.deadline > ticks() && self.offer.is_empty() && !self.phone.is_empty())
            .then(|| self.phone.clone())
    }
    pub fn respond(&mut self, ticket: &str, yes: bool) {
        if self.incoming_ticket().as_deref() == Some(ticket) {
            if yes {
                self.press()
            } else {
                self.withdraw("declined");
            }
        }
    }
    fn withdraw(&mut self, reason: &str) {
        let notice = std::mem::take(&mut self.notice);
        let request = std::mem::take(&mut self.phone);
        self.reset();
        if !notice.is_empty() || !request.is_empty() {
            self.send = Some(
                json!({"kind":"mirror_cancelled","request":request,"notice":notice,"reason":reason}),
            );
        }
    }
    pub fn press(&mut self) {
        if self.screen.as_ref().is_some_and(|v| v.alive()) {
            self.reset();
            return;
        }
        if !self.offer.is_empty() && self.deadline > ticks() {
            self.withdraw("cancelled");
            return;
        }
        if self.deadline <= ticks() {
            self.phone.clear()
        }
        let ticket = id();
        let until = unsafe {
            playback::mori_mirror_invite(ticket.as_ptr(), ticket.len(), 1, self.epoch, ticks())
        };
        if until == 0 {
            return;
        }
        self.screen = None;
        self.error = false;
        self.offer = ticket;
        self.deadline = until;
        self.notice = if self.phone.is_empty() {
            id()
        } else {
            String::new()
        };
        self.send =
            Some(json!({"kind":"mirror_request","request":self.phone,"notice":self.notice}));
    }
    pub fn incoming(&mut self, v: &Value) -> bool {
        if v["kind"] == "mirror_cancel"
            && !self.notice.is_empty()
            && self.screen.is_none()
            && v["notice"].as_str() == Some(&self.notice)
            && v["request"].as_str() == Some("")
        {
            self.reset();
            return true;
        }
        let Some(ticket) = v["request"].as_str().filter(|v| {
            v.len() == 32
                && v.bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        }) else {
            return false;
        };
        if v["kind"] == "mirror_cancel" {
            if self.phone == ticket {
                self.reset();
                return true;
            }
        } else if v["kind"] == "mirror_start"
            && self.screen.is_none()
            && self.deadline <= ticks()
            && v["at"]
                .as_i64()
                .is_some_and(|at| at.abs_diff(wall()) < 15000)
        {
            self.phone = ticket.into();
            self.notice.clear();
            self.offer.clear();
            self.deadline = ticks() + 12000;
            return true;
        }
        false
    }
    pub fn poll(&mut self) -> (Option<Value>, bool) {
        let expired = self.deadline != 0 && self.deadline <= ticks() && self.screen.is_none();
        if expired {
            self.withdraw("expired");
        }
        (self.send.take(), expired)
    }
    pub fn lease(&self) -> (i64, String) {
        (self.epoch, self.offer.clone())
    }
    pub fn claim(&mut self, lease: (i64, String)) -> Option<Arc<Session>> {
        if self.offer.len() != 32
            || self.send.is_some()
            || playback::mori_mirror_claim(
                self.screen.is_some() as i32,
                (self.offer == lease.1) as i32,
                1,
                lease.0,
                self.epoch,
                ticks(),
                self.deadline,
            ) == 0
        {
            return None;
        }
        let screen = Arc::new(Session::new());
        if screen.audio_id.len() != 32 {
            return None;
        }
        self.deadline = 0;
        self.offer.clear();
        self.notice.clear();
        self.screen = Some(screen.clone());
        Some(screen)
    }
    pub fn finish(&mut self, screen: &Arc<Session>, failed: bool) {
        if self.screen.as_ref().is_some_and(|v| Arc::ptr_eq(v, screen)) {
            self.reset();
            self.error = failed;
        }
    }
    pub fn audio(&self, key: &str) -> Option<Arc<Session>> {
        self.screen
            .as_ref()
            .filter(|v| {
                v.audio_id == key
                    && v.alive()
                    && v.audio_claimed
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                        .is_ok()
            })
            .cloned()
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Format {
    pub w: u32,
    pub h: u32,
    pub rate: u32,
    pub generation: i32,
    pub clock: i64,
    pub keyboard: bool,
    pub pointer: bool,
    pub audio: bool,
    pub mode: u8,
    pub resume: i64,
    pub fresh: bool,
}
pub const MODES: [&str; 4] = ["auto", "detail", "smooth", "compat"];
impl Format {
    pub fn read(v: &Value) -> Option<Self> {
        let number = |k: &str| u32::try_from(v[k].as_u64()?).ok();
        let (w, h, rate) = (number("width")?, number("height")?, number("fps")?);
        if !(48..=4096).contains(&w)
            || !(48..=4096).contains(&h)
            || w * h > 9437184
            || !(1..=120).contains(&rate)
        {
            return None;
        }
        Some(Self {
            w,
            h,
            rate,
            generation: i32::try_from(number("generation")?).ok()?,
            clock: v["clockBase"].as_i64().unwrap_or(0),
            keyboard: v["keyboard"] == true,
            pointer: v["pointer"] == true,
            audio: v["audio"] == true,
            mode: MODES.iter().position(|&s| v["mode"] == s).unwrap_or(0) as u8,
            resume: v["resume"]
                .as_i64()
                .unwrap_or(0)
                .clamp(0, 9_000_000_000_000_000),
            fresh: v["freshResume"] == true,
        })
    }
}
pub enum Video {
    Format(Format),
    Config(Vec<u8>),
    Frame(bool, i64, Vec<u8>),
    Blank,
}
#[derive(Default)]
pub struct State {
    stream: transport::Stream,
    pub format: Format,
    pub epoch: i64,
    pub focus: i64,
    pub focused: bool,
    pub displayed: i32,
    pub allowed: bool,
    pub paused: bool,
    pub suspended: u8,
    pub audio: bool,
    pub sound_status: String,
    pub sound_signal: bool,
    pub volume: u8,
    pub ready: bool,
    pub reason: String,
    pub waiting: i64,
    probe: i64,
    editor_revision: i64,
    token: String,
    request: Option<(String, Instant)>,
    edits: VecDeque<(Value, Instant)>,
    next_pointer: u64,
    pointer: Option<(u64, u64, f64, f64)>,
    controls: VecDeque<(Value, Instant)>,
    frames: VecDeque<Video>,
    queued: usize,
    need_key: bool,
}
impl State {
    pub fn editor_lease(&self) -> Option<(i64, i64, i64)> {
        (self.can_input() && self.ready).then_some((self.epoch, self.focus, self.editor_revision))
    }
    pub fn paste_target(&self) -> Result<(i64, i64, i64), &'static str> {
        self.editor_lease().ok_or(match self.reason.as_str() {
            "protected_editor" => "受保护的输入框不支持粘贴",
            "unsupported_editor" => "此输入框不支持远程粘贴",
            _ if !self.can_input() || !self.format.keyboard => "当前无法使用手机键盘输入",
            _ => "请先点击手机上的输入框",
        })
    }
    pub fn commit_to(&mut self, lease: (i64, i64, i64), value: &str) -> Result<(), &'static str> {
        if self.editor_lease() != Some(lease) || self.pointer.is_some() {
            return Err("输入框已变化，未粘贴");
        }
        if self.edits.len() >= 32 {
            return Err("手机正在处理输入，请稍后再试");
        }
        self.edit("commit", value, "", false, false);
        Ok(())
    }
    fn clear_editor(&mut self) {
        self.probe += 1;
        self.editor_revision = self.editor_revision.wrapping_add(1);
        self.ready = false;
        self.token.clear();
        self.request = None;
        self.edits.clear();
        self.reason.clear();
    }
    fn invalidate(&mut self) {
        self.pointer = None;
        self.epoch += 1;
        self.clear_editor();
        self.controls.retain(|(v, _)| {
            matches!(
                v["kind"].as_str(),
                Some("pause" | "quality" | "audio" | "ping")
            )
        });
    }
    fn blank(&mut self) {
        self.invalidate();
        self.displayed = 0;
        self.allowed = false;
        self.sound_signal = false;
        self.queued = 0;
        self.frames.clear();
        self.frames.push_back(Video::Blank);
        self.need_key = true;
    }
    pub fn can_input(&self) -> bool {
        playback::mori_mirror_may_input(
            self.focused as i32,
            1,
            self.paused as i32,
            0,
            (self.suspended == 0 && self.waiting == 0) as i32,
            self.allowed as i32,
            self.displayed,
            self.format.generation as i64,
            self.epoch,
            self.epoch,
            self.focus,
            self.focus,
            self.format.generation as i64,
        ) != 0
    }
    fn send(&mut self, v: Value) {
        if v["phase"] == "move"
            && self
                .controls
                .back()
                .is_some_and(|(v, _)| v["phase"] == "move")
        {
            self.controls.pop_back();
        }
        if self.controls.len() >= 64 {
            self.controls.clear();
            self.pointer = None;
            self.clear_editor();
            self.allowed = false;
            return;
        }
        self.controls.push_back((v, Instant::now()))
    }
    fn probe(&mut self) {
        self.clear_editor();
        if self.can_input() && self.format.keyboard {
            self.send(json!({"kind":"input_probe","generation":self.displayed,"probe":self.probe}));
        }
    }
    pub fn focus(&mut self, focused: bool) {
        if self.focused == focused {
            return;
        }
        let held = self.pointer;
        self.focus += 1;
        self.focused = focused;
        self.invalidate();
        if let Some((id, n, x, y)) = held {
            self.send(json!({"kind":"pointer","phase":"cancel","generation":self.displayed,"pointerId":id,"sequence":n+1,"x":x,"y":y}));
        }
        if focused {
            self.probe()
        }
    }
    pub fn pause(&mut self, on: bool) {
        if self.paused == on {
            return;
        }
        self.paused = on;
        self.sound_signal = false;
        self.invalidate();
        self.displayed = 0;
        self.queued = 0;
        self.frames.clear();
        self.need_key = true;
        if !on {
            self.waiting = (self.format.resume + 1).max(self.waiting + 1)
        }
        self.send(json!({"kind":"pause","paused":on,"resume":self.waiting}));
        if !on {
            self.send(json!({"kind":"keyframe"}))
        }
    }
    pub fn presented(&mut self, generation: i32) {
        if self.suspended != 0
            || self.paused
            || self.waiting != 0
            || generation != self.format.generation
        {
            return;
        }
        if self.displayed == 0 {
            self.displayed = generation;
            self.probe()
        }
    }
    pub fn pointer(&mut self, phase: &str, x: f64, y: f64) {
        if !self.can_input()
            || !self.format.pointer
            || !(0.0..=1.).contains(&x)
            || !(0.0..=1.).contains(&y)
        {
            return;
        }
        let (id, n) = match (phase, self.pointer) {
            ("down", None) => {
                self.clear_editor();
                self.next_pointer += 1;
                (self.next_pointer, 0)
            }
            ("move" | "up" | "cancel", Some((id, seq, _, _))) => (id, seq + 1),
            _ => return,
        };
        self.pointer = matches!(phase, "move" | "down").then_some((id, n, x, y));
        self.send(json!({"kind":"pointer","phase":phase,"pointerId":id,"sequence":n,"generation":self.displayed,"x":x,"y":y}));
        if phase == "up" {
            self.probe()
        }
    }
    pub fn hold_pointer(&mut self, epoch: i64) -> bool {
        if epoch != self.epoch || !self.can_input() {
            return false;
        }
        let Some((_, _, x, y)) = self.pointer else {
            return false;
        };
        self.pointer("move", x, y);
        true
    }
    pub fn cancel_pointer(&mut self) {
        if let Some((_, _, x, y)) = self.pointer {
            self.pointer("cancel", x, y)
        }
    }
    pub fn swipe(&mut self, x: f64, y: f64, end_x: f64, end_y: f64, ms: u64) {
        if !self.can_input()
            || self.pointer.is_some()
            || ![x, y, end_x, end_y].iter().all(|v| (0.0..=1.0).contains(v))
        {
            return;
        }
        self.send(json!({"kind":"gesture","generation":self.displayed,"x":x,"y":y,"endX":end_x,"endY":end_y,"duration":ms.clamp(60,1200)}));
        self.probe()
    }
    pub fn navigate(&mut self, action: &str) {
        if self.can_input()
            && self.pointer.is_none()
            && matches!(action, "home" | "back" | "recent")
        {
            self.clear_editor();
            self.send(json!({"kind":"action","generation":self.displayed,"action":action}));
            self.probe()
        }
    }
    pub fn edit(&mut self, op: &str, text: &str, key: &str, shift: bool, ctrl: bool) {
        if !self.can_input() || !self.ready || self.pointer.is_some() || self.token.is_empty() {
            return;
        }
        match op {
            "key"
                if matches!(
                    key,
                    "backspace"
                        | "delete"
                        | "left"
                        | "right"
                        | "home"
                        | "end"
                        | "tab"
                        | "up"
                        | "down"
                ) => {}
            "commit"
                if !text.is_empty()
                    && text.encode_utf16().count() <= 4096
                    && !text.contains('\0') => {}
            "enter" | "select_all" => {}
            _ => return,
        }
        // Coalesce text already waiting behind a phone acknowledgement.
        // Never delay the first character or extend the original expiry.
        if op == "commit" {
            if let Some((pending, queued)) = self.edits.back_mut() {
                if queued.elapsed() < Duration::from_millis(115)
                    && pending["op"] == "commit"
                    && pending["inputToken"] == self.token
                {
                    if let Value::String(previous) = &mut pending["text"] {
                        if previous.len() + text.len() <= 4096 {
                            previous.push_str(text);
                            return;
                        }
                    }
                }
            }
        }
        if self.edits.len() >= 32 {
            return;
        }
        self.edits.push_back((
            json!({"kind":"input_edit","op":op,"text":text,"key":key,"shift":shift,"ctrl":ctrl,
            "generation":self.displayed,"inputToken":self.token}),
            Instant::now(),
        ));
    }
    pub fn sound(&mut self, on: bool) {
        self.audio = on && self.format.audio;
        if !self.audio {
            self.sound_signal = false;
        }
        self.send(json!({"kind":"audio","enabled":self.audio}));
    }
    pub fn quality(&mut self, mode: u8) {
        if let Some(name) = MODES.get(mode as usize) {
            self.send(json!({"kind":"quality","mode":name}))
        }
    }
    pub fn heartbeat(&mut self) {
        self.send(json!({"kind":"ping"}));
    }
    pub fn feedback(&mut self, latency: i64, fps: f64) {
        if self.format.mode == 0 && self.displayed > 0 {
            self.send(json!({"kind":"video_feedback","latencyMs":latency.clamp(0,10000),"fps":fps.clamp(0.,120.)}));
        }
    }
    pub fn output(&mut self) -> Option<Value> {
        while let Some((v, t)) = self.controls.pop_front() {
            if matches!(
                v["kind"].as_str(),
                Some("pause" | "audio" | "quality" | "ping" | "keyframe" | "video_feedback")
            ) || v["phase"] == "cancel"
            {
                return Some(v);
            }
            if t.elapsed() > Duration::from_millis(600) {
                self.cancel_pointer();
                continue;
            }
            if self.can_input() && v["generation"] == self.displayed {
                return Some(v);
            }
        }
        if self
            .request
            .as_ref()
            .is_some_and(|v| v.1.elapsed() > Duration::from_millis(2500))
        {
            self.probe();
            return None;
        }
        if self.request.is_none() && self.can_input() && self.ready {
            if let Some((mut v, t)) = self.edits.pop_front() {
                if t.elapsed() > Duration::from_millis(600) || v["inputToken"] != self.token {
                    self.probe();
                    return None;
                }
                let request = id();
                if request.is_empty() {
                    return None;
                }
                v["sentAt"] = json!(wall());
                v["request"] = json!(request);
                self.request = Some((request, Instant::now()));
                return Some(v);
            }
        }
        None
    }
    fn keyboard(&mut self, v: &Value) {
        if !self.can_input() || !self.format.keyboard {
            return;
        }
        if v["type"] == "input_result" {
            if self.request.as_ref().is_some_and(|p| v["request"] == p.0) {
                self.request = None;
                if !matches!(
                    v["reason"].as_str(),
                    Some("applied" | "ok" | "success" | "submitted")
                ) {
                    self.probe()
                }
            }
        } else if v["type"] == "input_state"
            && v["generation"] == self.displayed
            && v["probe"] == self.probe
        {
            let token = v["token"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 128 && !s.contains('\0'))
                .unwrap_or_default();
            let permitted = v["ready"] == true && !token.is_empty();
            if token != self.token || !permitted {
                self.request = None;
                self.edits.clear();
                // A keyboard probe after a scroll can expire text input, not
                // the touch stream, chrome press or volume slider.
                self.editor_revision = self.editor_revision.wrapping_add(1);
            }
            self.ready = permitted;
            self.token = if permitted {
                token.into()
            } else {
                String::new()
            };
            self.reason = v["reason"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(48)
                .collect()
        }
    }
    fn packet(&mut self, kind: u32, pts: i64, data: Vec<u8>) -> Result<bool, ()> {
        let parsed = || serde_json::from_slice::<Value>(&data).map_err(|_| ());
        if kind == 0 || kind == 7 {
            return Ok(false);
        }
        if kind == 5 || kind == 6 {
            if self.suspended != 0 || self.paused {
                return Ok(false);
            }
            let v = parsed()?;
            if kind == 5 {
                let allowed = v["control"] == true && self.format.generation > 0;
                if self.allowed != allowed {
                    self.invalidate();
                    self.allowed = allowed;
                    if allowed {
                        self.probe()
                    }
                }
            } else {
                self.keyboard(&v);
                // Receipts change only the pending keyboard queue, not the frame.
                return Ok(false);
            }
            return Ok(true);
        }
        let meta = if kind == 1 { Some(parsed()?) } else { None };
        let f = if let Some(value) = &meta {
            Format::read(value).ok_or(())?
        } else {
            self.format
        };
        if kind == 1 && f.generation < self.format.generation {
            return Ok(false);
        }
        let reason = if kind == 8 {
            *data.first().ok_or(())?
        } else {
            0
        };
        let step = transport::mori_mirror_step(
            &mut self.stream,
            kind,
            f.generation,
            f.clock,
            reason as u32,
        );
        match step {
            0 => return Ok(false),
            1 => {
                self.blank();
                self.suspended = reason;
            }
            2 | 3 => {
                if self.paused || self.waiting > 0 && f.fresh && f.resume < self.waiting {
                    return Ok(false);
                }
                self.blank();
                self.suspended = 0;
                self.waiting = 0;
                self.format = f;
                self.allowed = f.generation > 0 && meta.is_some_and(|v| v["control"] == true);
                self.frames.push_back(Video::Format(f))
            }
            4 if !self.paused && self.waiting == 0 => {
                self.frames.retain(|v| !matches!(v, Video::Config(_)));
                self.frames.push_back(Video::Config(data))
            }
            5 if !self.paused && self.waiting == 0 => {
                if self.queued + data.len() > 12 << 20
                    || self
                        .frames
                        .iter()
                        .filter(|p| matches!(p, Video::Frame(..)))
                        .count()
                        >= 8
                {
                    self.frames.retain(|v| !matches!(v, Video::Frame(..)));
                    self.queued = 0;
                    self.need_key = true;
                    if kind != 4 {
                        self.send(json!({"kind":"keyframe"}))
                    }
                }
                if self.need_key && kind != 4 {
                    return Ok(false);
                }
                self.need_key = false;
                self.queued += data.len();
                self.frames.push_back(Video::Frame(kind == 4, pts, data))
            }
            4 | 5 => return Ok(false),
            _ => return Err(()),
        }
        Ok(true)
    }
    pub fn take(&mut self) -> VecDeque<Video> {
        self.queued = 0;
        std::mem::take(&mut self.frames)
    }
}

pub const FRAME: u32 = WM_APP + 0x642;
pub struct Session {
    pub state: Mutex<State>,
    pub audio_id: String,
    pub audio_claimed: AtomicBool,
    pub hwnd: AtomicUsize,
    pub stopped: AtomicBool,
    posted: AtomicBool,
}
impl Session {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(State {
                volume: 80,
                ..State::default()
            }),
            audio_id: id(),
            audio_claimed: AtomicBool::new(false),
            hwnd: AtomicUsize::new(0),
            stopped: AtomicBool::new(false),
            posted: AtomicBool::new(false),
        }
    }
    pub fn alive(&self) -> bool {
        !self.stopped.load(Ordering::Acquire)
    }
    pub fn wake(&self) {
        let w = self.hwnd.load(Ordering::Acquire);
        if w != 0 && !self.posted.swap(true, Ordering::AcqRel) {
            unsafe {
                PostMessageW(w as _, FRAME, 0, 0);
            }
        }
    }
    pub fn consume(&self) {
        self.posted.store(false, Ordering::Release);
    }
    pub fn receive(&self, kind: u32, pts: i64, bytes: Vec<u8>) -> Result<(), ()> {
        let update = self
            .state
            .lock()
            .map_err(|_| ())?
            .packet(kind, pts, bytes)?;
        if update {
            self.wake()
        }
        Ok(())
    }
    pub fn end(&self) {
        self.stopped.store(true, Ordering::Release);
        if let Ok(mut state) = self.state.lock() {
            state.blank();
            state.controls.clear();
            state.audio = false;
        }
        self.wake()
    }
}
