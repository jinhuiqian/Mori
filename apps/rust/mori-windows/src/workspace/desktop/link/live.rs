//! Live copy requires phone consent and the per-profile Windows preference. A new OS sequence
//! takes precedence over remote retries even before its text can be read.
use super::super::clip;
use super::*;
// A single atomic value binds both choices and the generation seen on the
// wire. A phone can revoke permission, but cannot turn on Windows paste.
pub(super) struct PasteAccess(AtomicU64);
impl PasteAccess {
    const PHONE: u64 = 1;
    const DESKTOP: u64 = 2;
    pub fn load(pause: &Path) -> Self {
        // No preference in pre-policy profiles. Never infer phone consent
        // from disk, and fail closed on an unreadable profile.
        let desktop = if matches!(pause.try_exists(), Ok(false)) {
            Self::DESKTOP
        } else {
            0
        };
        Self(AtomicU64::new(desktop))
    }
    pub fn desktop(&self) -> bool {
        self.version() & Self::DESKTOP != 0
    }
    pub fn version(&self) -> u64 {
        self.0.load(Ordering::Acquire)
    }
    pub fn permitted(&self) -> bool {
        self.version() & Self::PHONE != 0
    }
    pub fn active(&self) -> bool {
        Self::enabled_at(self.version())
    }
    pub fn enabled_at(v: u64) -> bool {
        v & 3 == (Self::PHONE | Self::DESKTOP)
    }
    fn next(v: u64) -> u64 {
        (v & !3).wrapping_add(4) & i64::MAX as u64
    }
    pub fn phone(&self, allow: bool) {
        let _ = self
            .0
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |v| {
                Some(Self::next(v) | (v & Self::DESKTOP) | u64::from(allow))
            });
    }
    pub fn set_desktop(&self, enable: bool) {
        let desktop = if enable { Self::DESKTOP } else { 0 };
        let _ = self.0.fetch_update(Ordering::AcqRel, Ordering::Acquire, |v| {
            Some(Self::next(v) | (v & Self::PHONE) | desktop)
        });
    }
}
pub(super) struct Delivery {
    state: [i64; mori_sync::DELIVERY_WORDS],
    id: String,
    pending: Option<Value>,
    origin: Instant,
    last: String,
    local: u32,
    enabled: bool,
}
impl Delivery {
    pub fn new() -> Self {
        let mut state = [0; 9];
        state[0] = 1;
        Self {
            state,
            id: String::new(),
            pending: None,
            origin: Instant::now(),
            last: String::new(),
            local: 0,
            enabled: false,
        }
    }
    fn step(&mut self, op: i32, value: i64, flags: i32) -> i32 {
        mori_sync::clipboard_delivery(&mut self.state, op, value, flags)
    }
    fn tick(&self) -> i64 {
        self.origin.elapsed().as_millis() as i64
    }
    fn begin(&mut self, text: String) {
        if text == self.last {
            return;
        }
        let Some(id) = draft::id() else { return };
        self.step(1, self.tick(), 0);
        self.id = id;
        self.pending = Some(
            json!({"kind":"clipboard","id":self.id,"text":text,"seq":self.state[1],"at":planner::now()}),
        );
        self.last = text
    }
    pub fn poll(&mut self, gate: &Arc<Gate>, version: Option<u64>) -> Option<&Value> {
        let allowed = || {
            gate.live() && gate.paste.active() && version.is_none_or(|v| v == gate.paste.version())
        };
        let enabled = allowed();
        if !enabled {
            if self.enabled {
                self.step(8, 0, 0);
                self.pending = None;
                self.last.clear();
                self.enabled = false;
            }
            return None;
        }
        if !self.enabled {
            self.local = 0;
            self.enabled = true;
        }
        let seq = gate.sequence.load(Ordering::Acquire) as u32;
        if seq != 0 && self.local != seq {
            self.local = seq;
            self.step(2, 0, 0);
            self.pending = None;
            if let Some((s, false)) = clip::capture(seq, false) {
                if allowed() && seq == gate.sequence.load(Ordering::Acquire) as u32 {
                    self.begin(s);
                    if let (Some(token), Some(packet)) = (version, &mut self.pending) {
                        packet["pasteEpoch"] = json!(token);
                    }
                }
            } else {
                self.last.clear()
            }
        }
        if self.pending.is_some() {
            match self.step(6, self.tick(), 0) {
                1 if allowed() => return self.pending.as_ref(),
                2 => {
                    self.pending = None;
                    self.last.clear()
                }
                _ => {}
            }
        }
        None
    }
    pub fn ack(&mut self, v: &Value) {
        let flags = i32::from(v["id"] == self.id)
            | if v["status"] == "busy" {
                2
            } else if v["status"] == "applied" {
                4
            } else {
                0
            };
        self.step(7, 0, flags);
        if self.state[5] == 0 {
            self.pending = None
        }
    }
    pub fn accept(&mut self, gate: &Arc<Gate>, v: &Value, version: Option<u64>) -> &'static str {
        let active = || {
            gate.live()
                && gate.paste.active()
                && version.is_none_or(|token| {
                    token == gate.paste.version() && v["pasteEpoch"].as_u64() == Some(token)
                })
        };
        if !active() {
            return "disabled";
        }
        let id = v["id"].as_str().unwrap_or_default();
        let seq = v["seq"].as_i64().unwrap_or_default();
        let s = v["text"].as_str().unwrap_or_default();
        if id.is_empty()
            || id.len() > 64
            || s.is_empty()
            || s.contains('\0')
            || s.encode_utf16().count() > 16384
            || v["at"]
                .as_i64()
                .is_none_or(|t| t.abs_diff(planner::now()) >= 15000)
        {
            return "expired";
        }
        match self.step(3, seq, i32::from(id == self.id)) {
            2 => return "applied",
            3 => {}
            _ => return "superseded",
        }
        self.id = id.into();
        self.pending = None;
        #[cfg(not(test))]
        let written = unsafe {
            use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;
            let before = GetClipboardSequenceNumber();
            if gate.sequence.load(Ordering::Acquire) as u32 != self.local {
                return "superseded";
            }
            clip::publish(gate.hwnd as _, s, false, || {
                active() && GetClipboardSequenceNumber() == before
            })
        };
        #[cfg(test)]
        let written = unsafe { clip::copy_guarded(std::ptr::null_mut(), s, false) };
        if !written {
            return "busy";
        }
        self.step(5, seq, 1);
        self.last = s.to_string();
        "applied"
    }
}
