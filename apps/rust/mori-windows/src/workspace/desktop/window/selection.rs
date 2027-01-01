//! Only an explicit click starts translation. Accessibility reads are
//! isolated from the UI thread, and clipboard fallback requires a live source.
mod bilingual;
mod fallback;
mod offline;
mod source;
mod text;
mod visual;
use super::*;
use crate::translation::worker::{self, Service, Update};
use mori_core::selection::{self as native, action, field, mode};
use std::sync::{
    atomic::{AtomicBool, AtomicU32, Ordering},
    mpsc, Arc,
};
use std::time::Duration;
pub const READY_TEXT: u32 = WM_APP + 0x747;
pub const READ_AVAILABLE: u32 = WM_APP + 0x75a;
pub const SIGNAL: u32 = WM_APP + 0x748;
pub const PACK_READY: u32 = WM_APP + 0x749;
pub const COPY_DONE: u32 = WM_APP + 0x74e;
pub const COPY_TIMER: usize = 0x74f;
pub const FEEDBACK_TIMER: usize = 0x74c;
const TRANSLATE: i32 = 100;
const CONFIRM_CLIPBOARD: i32 = 102;
const MAX_UNITS: usize = 5000;
const READ_LIMIT: Duration = Duration::from_millis(1200);
const TOO_LONG: &str = "翻译最多支持 5000 个字符，请缩小选区。";
pub(super) const DROP: i32 = 101;
thread_local! {static OWNER:Cell<HWND>=const{Cell::new(null_mut())};}
fn badge(ticket: u32, event: native::BadgeEvent) {
    let w = OWNER.get();
    if w.is_null() {
        return;
    }
    let code = match event {
        native::BadgeEvent::Translate => TRANSLATE,
        native::BadgeEvent::ConfirmClipboard => CONFIRM_CLIPBOARD,
        native::BadgeEvent::Dismiss => DROP,
    };
    unsafe {
        PostMessageW(w, SIGNAL, ticket as usize, code as isize);
    }
}
// Popup snapshots are capped at two million UTF-16 units. Keep both
// endpoints and the command in the same posted message as its ticket.
fn packed(kind: i32, from: i32, to: i32) -> Option<isize> {
    if !(0..=2_000_000).contains(&from) || !(0..=2_000_000).contains(&to) {
        return None;
    }
    Some(((to as u64) << 40 | (from as u64) << 16 | kind as u64) as isize)
}
extern "C" fn popup(_: isize, ticket: u32, kind: i32, from: i32, to: i32) {
    let w = OWNER.get();
    if let Some(args) = packed(kind, from, to).filter(|_| !w.is_null()) {
        unsafe {
            PostMessageW(w, SIGNAL, ticket as usize, args);
        }
    }
}
fn same(w: usize, pid: u32) -> bool {
    matches_source(w, pid, unsafe { GetForegroundWindow() })
}
fn matches_source(w: usize, pid: u32, active: HWND) -> bool {
    let mut p = 0;
    !active.is_null()
        && active == w as HWND
        && unsafe { GetWindowThreadProcessId(active, &mut p) } != 0
        && pid == p
}
enum Captured {
    Text(String),
    TooLong,
    NeedCopy(source::Origin),
    Confirm(source::Origin, u32),
}
const SERVICES: [&str; 2] = ["本地翻译", "Google 在线"];
#[derive(Default)]
struct Card {
    title: String,
    source: String,
    body: String,
    note: String,
    pronunciation: String,
    kind: i32,
    lang: i32,
    pin: bool,
    copied: bool,
    feedback: &'static str,
    error_feedback: bool,
    pending: bool,
    guidance: bool,
    language: Option<crate::translation::Language>,
    hidden_language: u32,
    provider: u8,
    // The provider for a previously completed result is independent of
    // the in-flight request and the target of an explicit retry.
    retained: Option<u8>,
    unfinished: bool,
    menu: bool,
    pairs: bilingual::Pairs,
}
impl Card {
    fn needs_pack(&self) -> bool {
        self.kind == mode::TRANSLATE
            && self.provider == 0
            && !self.pending
            && crate::translation::packages::needs_model(&self.note)
    }
    // A recoverable error gets one direct alternative. Do not suggest
    // translating a text into its own language or sending it automatically.
    fn alternative(&self) -> Option<u8> {
        if self.kind != mode::TRANSLATE
            || !self.problem()
            || self.needs_pack()
            || self.retained.is_some()
        {
            return None;
        }
        let source = self.language?;
        let to = crate::translation::Language::target(self.lang)?;
        if source == to && !source.can_translate_to(&self.source, to) {
            return None;
        }
        match self.provider {
            0 => Some(1),
            1 if source.local() => Some(0),
            _ => None,
        }
    }
    fn switch(&mut self, lang: i32, provider: u8) {
        let same_target = lang == self.lang;
        if same_target && !self.pending && self.retained == Some(provider) {
            // The visible answer already came from this provider. Returning
            // to it must not send the selection a second time.
            self.provider = provider;
            self.retained = None;
            self.note = SERVICES[provider as usize].into();
            self.unfinished = false;
            self.guidance = false;
            self.menu = false;
            self.feedback = "";
            self.copied = false;
            return;
        }
        // Stay with the provider explicitly chosen for this selection only.
        // Sending to Google does not require a dictionary read.
        let source = std::mem::take(&mut self.source);
        let mut next = if provider == 1 {
            Self {
                source,
                lang,
                provider,
                kind: mode::TRANSLATE,
                title: self.title.clone(),
                language: self.language,
                pending: true,
                note: "Google 翻译中…".into(),
                ..Default::default()
            }
        } else {
            Self::translated(source, lang)
        };
        next.pin = self.pin;
        if same_target && next.pending && !self.pending && !self.unfinished && !self.body.is_empty()
        {
            next.body = std::mem::take(&mut self.body);
            next.pairs = std::mem::take(&mut self.pairs);
            next.pronunciation = std::mem::take(&mut self.pronunciation);
            next.retained = Some(self.retained.unwrap_or(self.provider));
        }
        *self = next;
    }
    fn timeout_ms(&self) -> u32 {
        if self.provider == 0 {
            15000
        } else {
            22000
        }
    }
    fn problem(&self) -> bool {
        !self.pending && (self.body.is_empty() || self.retained.is_some() || self.unfinished)
    }
    fn receive(&mut self, result: Update) {
        self.pending = matches!(result, Update::Partial(_));
        match result {
            Update::Partial(s) => {
                if self.retained.is_none() {
                    self.unfinished = true;
                    self.body = s;
                }
            }
            Update::Ready(value, stops) => {
                self.retained = None;
                self.pronunciation.clear();
                self.unfinished = false;
                self.pairs = bilingual::Pairs::build(&self.source, &value, &stops);
                self.note = SERVICES[self.provider as usize].into();
                self.body = value;
            }
            Update::Failure(message) => self.note = message,
            Update::Scan { .. } => {}
        }
    }
    fn translated(source: String, lang: i32) -> Self {
        if source.encode_utf16().take(MAX_UNITS + 1).count() > MAX_UNITS {
            return Self {
                title: "划词翻译".into(),
                kind: mode::ISSUE,
                note: TOO_LONG.into(),
                ..Default::default()
            };
        }
        let language = crate::translation::Language::detect(&source);
        let from_zh = language == crate::translation::Language::Chinese;
        let lang = if lang < 0 { i32::from(from_zh) } else { lang };
        let title = language.name().to_owned();
        if let Some(body) = text::currency_name(&source, lang) {
            return Self {
                kind: mode::TRANSLATE,
                title,
                language: Some(language),
                lang,
                body,
                source,
                note: "本地翻译".into(),
                ..Default::default()
            };
        }
        let entry = if language.local() {
            text::lookup(&source, lang)
        } else {
            None
        };
        let mixed = language.can_translate_to(&source, language);
        let local = language.local()
            && crate::translation::Language::target(lang).is_some_and(|to| to != language || mixed);
        let hidden_language = if mixed
            || !language.local()
            || lang > 1 && text::currency_name(&source, 0).is_some()
        {
            0
        } else {
            (0..4)
                .find(|&v| crate::translation::Language::target(v) == Some(language) && v != lang)
                .map_or(0, native::unavailable_target)
        };
        let dictionary = entry.is_some();
        let (mut answer, pronunciation) = entry.map_or_else(
            || (None, String::new()),
            |e| (Some(e.body), e.pronunciation),
        );
        if local
            && !dictionary
            && matches!((from_zh, lang), (true, 1) | (false, 0))
            && matches!(
                language,
                crate::translation::Language::Chinese | crate::translation::Language::English
            )
        {
            answer = crate::translation::local_literal(&source, lang == 0);
        }
        let pending = answer.is_none() && local;
        let note = if dictionary {
            "本地词典"
        } else if answer.is_some() {
            "本地识别"
        } else if pending {
            "本地翻译中…"
        } else if !language.local() || !matches!(lang, 0..=3) {
            "本地无法识别原文语言。"
        } else {
            "原文与目标语言相同，请切换目标语言。"
        };
        Self {
            kind: mode::TRANSLATE,
            title,
            lang,
            note: note.into(),
            source,
            hidden_language,
            pending,
            guidance: !pending && answer.is_none(),
            language: Some(language),
            body: answer.unwrap_or_default(),
            pronunciation,
            ..Default::default()
        }
    }
}
// Keep a single waiting gesture, never a backlog of selected text. The
// original 70 ms settling period starts on mouse-up, not on worker release.
#[derive(Clone, Copy)]
struct Gesture {
    source: usize,
    pid: u32,
    surface: u32,
    origin: (i32, i32),
    point: (i32, i32),
    beam: bool,
    ticket: u32,
    at: Instant,
}
#[derive(Default)]
struct Reads {
    busy: Arc<AtomicBool>,
    current: Arc<AtomicU32>,
    waiting: Cell<Option<Gesture>>,
}
impl Reads {
    fn take(&self, ticket: u32, now: Instant) -> Option<Gesture> {
        let next = self.waiting.get()?;
        if next.ticket != ticket || now.saturating_duration_since(next.at) >= READ_LIMIT {
            self.waiting.take();
            return None;
        }
        if self.busy.swap(true, Ordering::AcqRel) {
            return None;
        }
        self.waiting.take()
    }
}
#[derive(Default)]
pub struct Selection {
    serial: Cell<u32>,
    captured: RefCell<Option<Captured>>,
    copy_job: RefCell<Option<fallback::Task>>,
    scan: RefCell<Option<fallback::Reading>>,
    window: Cell<(usize, u32)>,
    position: Cell<(i32, i32)>,
    rx: RefCell<Option<mpsc::Receiver<Captured>>>,
    reading: Reads,
    badge: Cell<isize>,
    popup: Cell<isize>,
    card: RefCell<Card>,
    motion: Cell<bool>,
    service: RefCell<Service>,
    deadline: Cell<Option<Instant>>,
    offline: RefCell<Option<offline::Menu>>,
}
impl Selection {
    pub fn shutdown(&self) {
        self.service.borrow_mut().shutdown();
        self.dismiss()
    }
    pub(super) fn take_service(&self) -> Service {
        self.dismiss();
        self.service.take()
    }
    // Opening a sibling tool ends the selection gesture, not a translation
    // explicitly kept on screen. Lock, profile changes and shutdown still
    // destroy both the window and its source text through dismiss().
    pub(super) fn dismiss_transient(&self, owner: HWND) -> bool {
        if self.popup.get() == 0 || !self.card.borrow().pin {
            let changed = self.popup.get() != 0 || self.badge.get() != 0;
            self.dismiss();
            return changed;
        }
        let menu = std::mem::take(&mut self.card.borrow_mut().menu);
        if menu {
            self.render(owner, false);
        }
        menu
    }
    pub fn dismiss(&self) {
        self.reading.waiting.take();
        self.captured.take();
        self.copy_job.take();
        self.scan.take();
        self.deadline.take();
        bindings::watch_selection(None);
        self.offline.take();
        if !OWNER.get().is_null() {
            unsafe {
                KillTimer(OWNER.get(), FEEDBACK_TIMER);
                KillTimer(OWNER.get(), COPY_TIMER);
                KillTimer(OWNER.get(), worker::TIMEOUT);
            }
        }
        self.service.borrow_mut().cancel();
        self.serial.set(self.serial.get().wrapping_add(1).max(1));
        self.reading
            .current
            .store(self.serial.get(), Ordering::Release);
        self.rx.borrow_mut().take();
        self.card.take();
        let b = self.badge.replace(0);
        if b != 0 {
            native::dismiss_badge(b);
        }
        let p = self.popup.replace(0);
        if p != 0 {
            native::mori_translation_dismiss_v1(p, 1)
        }
    }
    unsafe fn read(&self, host: &Host, w: usize, lp: isize) {
        if !host.bindings.active.get().is_some_and(|v| v.selection)
            || w == 0
            || !host.launcher.current().is_null()
        {
            return;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(w as HWND, &mut pid);
        if pid == 0
            || pid == windows_sys::Win32::System::Threading::GetCurrentProcessId()
            || !same(w, pid)
        {
            return;
        }
        let point = (lp as i32, (lp >> 32) as i32);
        let Some((origin, beam)) = bindings::gesture(point) else {
            return;
        };
        let Some(surface) = source::surface_pid(w, origin, point) else {
            return;
        };
        let class = source::class(w as HWND);
        if class.is_empty() || source::excluded(&class) {
            return;
        }
        let beam = beam || bindings::text_cursor();
        if self.card.borrow().pin || host.quick_task.open() {
            return;
        }
        self.dismiss();
        bindings::watch_selection(Some((self.serial.get(), null_mut())));
        self.reading.waiting.set(Some(Gesture {
            source: w,
            pid,
            surface,
            origin,
            point,
            beam,
            ticket: self.serial.get(),
            at: Instant::now(),
        }));
        self.begin_read(host);
    }
    unsafe fn begin_read(&self, host: &Host) {
        let Some(g) = self.reading.take(self.serial.get(), Instant::now()) else {
            if self.reading.waiting.get().is_none()
                && self.badge.get() == 0
                && self.copy_job.borrow().is_none()
                && self.scan.borrow().is_none()
                && self.rx.borrow().is_none()
            {
                bindings::watch_selection(None);
            }
            return;
        };
        let Gesture {
            source: w,
            pid,
            surface,
            origin,
            point,
            beam,
            ticket: id,
            at: start,
        } = g;
        if !host.bindings.active.get().is_some_and(|b| b.selection)
            || !host.launcher.current().is_null()
            || self.card.borrow().pin
            || host.quick_task.open()
            || !same(w, pid)
        {
            self.reading.busy.store(false, Ordering::Release);
            bindings::watch_selection(None);
            return;
        }
        self.motion.set(host.app.borrow().motion);
        self.window.set((w, pid));
        self.position.set(point);
        let busy = self.reading.busy.clone();
        let current = self.reading.current.clone();
        let owner = host.hwnd as usize;
        let (tx, rx) = mpsc::channel();
        self.rx.replace(Some(rx));
        if std::thread::Builder::new()
            .name("mori-selection".into())
            .spawn(move || {
                let release = || {
                    busy.store(false, Ordering::Release);
                    PostMessageW(owner as HWND, READ_AVAILABLE, 0, 0);
                };
                std::thread::sleep(Duration::from_millis(70).saturating_sub(start.elapsed()));
                if current.load(Ordering::Acquire) != id || start.elapsed() >= READ_LIMIT {
                    PostMessageW(owner as HWND, READY_TEXT, id as usize, 0);
                    release();
                    return;
                }
                let _apartment = link::gallery::Apartment::new();
                let selection = source::selected(w, pid, surface, origin, point, beam, None);
                if current.load(Ordering::Acquire) == id {
                    if let Some(value) = selection.filter(|_| start.elapsed() < READ_LIMIT) {
                        let _ = tx.send(value);
                    }
                    PostMessageW(owner as HWND, READY_TEXT, id as usize, 0);
                }
                release();
            })
            .is_err()
        {
            self.reading.busy.store(false, Ordering::Release);
            bindings::watch_selection(None);
        }
    }
    unsafe fn ready(&self, host: &Host) {
        let w = host.hwnd;
        bindings::watch_selection(None);
        let Some(captured) = self.rx.borrow_mut().take().and_then(|r| r.try_recv().ok()) else {
            return;
        };
        let (source, pid) = self.window.get();
        if !same(source, pid) {
            return;
        }
        let (x, y) = self.position.get();
        let mut pt: POINT = zeroed();
        GetCursorPos(&mut pt);
        let reach = 128 * GetDpiForWindow(source as HWND).clamp(96, 288) / 96;
        if pt.x.abs_diff(x) > reach || pt.y.abs_diff(y) > reach {
            return;
        }
        self.show_badge(w, captured);
    }
    fn show_badge(&self, w: HWND, captured: Captured) {
        OWNER.set(w);
        let handle = native::create_badge(badge);
        if handle == 0 {
            self.dismiss();
            return;
        }
        let confirm = matches!(captured, Captured::Confirm(..));
        self.captured.replace(Some(captured));
        self.badge.set(handle);
        bindings::watch_selection(Some((self.serial.get(), handle as HWND)));
        let (x, y) = self.position.get();
        if !native::show_badge(handle, self.serial.get(), x, y, self.motion.get(), confirm) {
            self.dismiss();
        }
    }
    fn render(&self, w: HWND, first: bool) -> bool {
        OWNER.set(w);
        if self.popup.get() == 0 {
            self.popup
                .set(native::mori_translation_create_v1(Some(popup)))
        }
        let hwnd = self.popup.get();
        let c = self.card.borrow();
        let ticket = self.serial.get();
        let mut flags = native::ANCHORED | c.hidden_language;
        if first {
            flags |= native::FIRST
        }
        if self.motion.get() {
            flags |= native::MOTION
        }
        if c.pin {
            flags |= native::PINNED
        }
        if c.pairs.available() {
            flags |= native::HAS_PAIRS
        }
        if !c.feedback.is_empty() {
            flags |= if c.error_feedback {
                native::ERROR_NOTE
            } else {
                native::GOOD_NOTE
            };
        }
        if c.copied {
            flags |= native::COPIED
        }
        if c.menu {
            flags |= native::MENU
        }
        if c.guidance || (c.needs_pack() && c.menu) {
            flags |= native::GUIDANCE;
        }
        if c.pending {
            flags |= native::BUSY | native::DISABLED
        }
        if !c.pending && !c.unfinished && !c.body.is_empty() {
            flags |= native::CAN_COPY
        }
        if hwnd == 0 || native::mori_translation_begin_v1(hwnd, ticket, flags, c.kind, c.lang) == 0
        {
            return false;
        }
        let put = |k, i, s: &str| {
            if s.is_empty() {
                return true;
            }
            let t = s.encode_utf16().collect::<Vec<_>>();
            unsafe {
                native::mori_translation_text_v1(hwnd, ticket, k, i, t.as_ptr(), t.len() as i32)
                    != 0
            }
        };
        if !c.feedback.is_empty() && !put(field::NOTE, 0, c.feedback) {
            return false;
        }
        if !c.pairs.write(&put) {
            return false;
        }
        let labels = SERVICES; // A response never changes the provider for a new selection.
        if c.kind == mode::TRANSLATE {
            if c.needs_pack() {
                let menu = self.offline.borrow();
                let label = menu.as_ref().map_or("下载并翻译", |m| m.label(true));
                let have_online = c.retained == Some(1);
                if !put(field::OPTION, action::INSTALL, label)
                    || !put(field::OPTION, action::LICENSE, "模型许可")
                    || !put(
                        field::OPTION,
                        action::PROVIDER + 1,
                        if have_online {
                            "沿用在线译文"
                        } else {
                            "Google 在线"
                        },
                    )
                    || !put(
                        field::HINT,
                        action::PROVIDER + 1,
                        if have_online {
                            "保留已有译文，不重复发送"
                        } else {
                            "将本次原文发送至 Google 翻译"
                        },
                    )
                {
                    return false;
                }
            }
            if let Some(alt) = c.alternative() {
                let id = action::PROVIDER + i32::from(alt);
                if !put(field::OPTION, id, labels[alt as usize])
                    || !put(
                        field::HINT,
                        id,
                        ["在本机翻译", "将本次原文发送至 Google 翻译"][alt as usize],
                    )
                {
                    return false;
                }
            }
            let p = c.retained.unwrap_or(c.provider) as usize;
            let status = if c.guidance {
                "选择翻译服务"
            } else if c.problem() {
                labels[p]
            } else {
                &c.note
            };
            if !put(field::STATUS, 0, status)
                || !put(field::HINT, action::SERVICE, "切换翻译服务或管理离线模型")
            {
                return false;
            }
            if c.needs_pack() || c.alternative().is_some() {
                // Direct download and provider actions are already visible.
            } else if let Some(packs) = self.offline.borrow().as_ref() {
                if !packs.write(&put) {
                    return false;
                }
            } else if c.menu {
                if !put(field::OPTION, offline::PACKS, "离线模型") {
                    return false;
                }
                for (i, label) in labels.iter().enumerate() {
                    if i == p {
                        continue;
                    }
                    let id = action::PROVIDER + i as i32;
                    if !put(field::OPTION, id, label)
                        || !put(
                            field::HINT,
                            id,
                            ["在本机翻译", "将本次原文发送至 Google"][i],
                        )
                    {
                        return false;
                    }
                }
            }
        }
        let detail = if c.needs_pack() {
            Some(self.offline.borrow().as_ref().map_or_else(
                || offline::Menu::new(true).prompt(&c.note),
                |m| m.prompt(&c.note),
            ))
        } else if c.problem() && c.retained.is_some() {
            Some(format!(
                "{}未完成，保留上次译文。{}",
                SERVICES[c.provider as usize], c.note
            ))
        } else if c.problem() && c.unfinished {
            Some(format!("仅显示部分译文。{}", c.note))
        } else {
            None
        };
        for (k, s) in [
            (field::TITLE, &c.title),
            (field::PHONETIC, &c.pronunciation),
            (field::SOURCE, &c.source),
            (field::RESULT, &c.body),
            (
                if c.problem() {
                    field::ERROR
                } else {
                    field::NOTE
                },
                detail.as_ref().unwrap_or(&c.note),
            ),
        ] {
            if k == field::NOTE && (c.kind == mode::TRANSLATE || !c.feedback.is_empty()) {
                continue;
            }
            if !put(k, 0, s) {
                return false;
            }
        }
        let (x, y) = self.position.get();
        native::mori_translation_commit_v1(hwnd, ticket, x, y) != 0
    }
    unsafe fn arm_timeout(&self, w: HWND, ms: u32) -> bool {
        if SetTimer(w, worker::TIMEOUT, ms, None) == 0 {
            return false;
        }
        self.deadline
            .set(Some(Instant::now() + Duration::from_millis(ms as u64)));
        true
    }
    fn start(&self, w: HWND) {
        let mut service = self.service.borrow_mut();
        self.deadline.take();
        service.cancel();
        unsafe {
            KillTimer(w, worker::TIMEOUT);
        }
        let mut card = self.card.borrow_mut();
        if !card.pending || card.kind != mode::TRANSLATE {
            return;
        }
        if card.provider == 0 && !crate::translation::packages::installed() {
            let watching = offline::Menu::watch(w, self.serial.get());
            if watching.is_some() || !crate::translation::packages::installed() {
                self.offline.replace(watching);
                card.pending = false;
                card.note = crate::translation::MISSING.into();
                return;
            }
        }
        if let Err(e) = service.start(w as usize, card.lang, card.provider, card.source.clone()) {
            card.note = e.into();
            card.pending = false;
            return;
        }
        unsafe {
            if !self.arm_timeout(w, card.timeout_ms()) {
                service.shutdown();
                card.pending = false;
                card.note = "翻译未启动，请重试。".into();
            }
        }
    }
    pub(super) fn translated(&self, w: HWND, ticket: Option<usize>) {
        let mut service = self.service.borrow_mut();
        // KillTimer cannot remove an already queued WM_TIMER. Never let the
        // short capture watchdog time out the following translation.
        let result = if let Some(t) = ticket {
            let Some(result) = service.poll(t) else {
                return;
            };
            result
        } else {
            if let Some(deadline) = self.deadline.get() {
                let remaining = deadline.saturating_duration_since(Instant::now());
                if !remaining.is_zero()
                    && unsafe {
                        SetTimer(
                            w,
                            worker::TIMEOUT,
                            remaining.as_millis().max(1) as u32,
                            None,
                        )
                    } != 0
                {
                    return;
                }
            }
            unsafe {
                KillTimer(w, worker::TIMEOUT);
            }
            if !service.pending() {
                return;
            }
            service.shutdown();
            Update::Failure("翻译超时，请重试或切换服务。".into())
        };
        if !matches!(result, Update::Partial(_)) {
            self.deadline.take();
        }
        if let Some(scan) = self.scan.take() {
            drop(service);
            unsafe {
                KillTimer(w, worker::TIMEOUT);
                self.finish_ocr(w, scan, result);
            }
            return;
        }
        let mut c = self.card.borrow_mut();
        if !c.pending {
            return;
        }
        if matches!(result, Update::Scan { .. }) {
            return;
        }
        c.receive(result);
        if c.pending {
            // Progress resets the inactivity deadline, not a fixed limit on long text.
            self.deadline.set(Some(
                Instant::now() + Duration::from_millis(c.timeout_ms() as u64),
            ));
        } else {
            unsafe {
                KillTimer(w, worker::TIMEOUT);
            }
        }
        drop(c);
        drop(service);
        self.render(w, false);
    }
    fn show(&self, w: HWND, c: Card) {
        self.dismiss();
        self.card.replace(c);
        self.start(w);
        if !self.render(w, true) {
            self.dismiss()
        }
    }
    pub unsafe fn translate(&self, w: HWND, s: String, lang: &str) {
        let mut pt: POINT = zeroed();
        GetCursorPos(&mut pt);
        self.position.set((pt.x, pt.y));
        let lang = match lang {
            "en" => 1,
            "zh-CN" => 0,
            "ja" => 2,
            "ko" => 3,
            _ => -1,
        };
        self.show(w, Card::translated(s, lang))
    }
    pub(super) unsafe fn timer(&self, w: HWND, id: usize) {
        if id == COPY_TIMER {
            self.expire_copy(w);
            return;
        }
        KillTimer(w, FEEDBACK_TIMER);
        let mut c = self.card.borrow_mut();
        if c.feedback.is_empty() || self.popup.get() == 0 {
            return;
        }
        c.feedback = "";
        c.error_feedback = false;
        c.copied = false;
        drop(c);
        self.render(w, false);
    }
}
/// An isolated window on a private desktop supplies the selection. No
/// system input, clipboard access, desktop switch or network is involved.
#[cfg(test)]
#[test]
fn native_eye_click_opens_translation_only_for_the_current_gesture() {
    if super::tests::fresh_desktop_process() {
        return;
    }
    use windows_sys::Win32::{
        System::StationsAndDesktops::*,
        System::Threading::{GetCurrentProcessId, GetCurrentThreadId},
    };
    let name = format!("Mori-Translate-{}", draft::id().unwrap());
    let root = std::env::temp_dir().join(&name);
    unsafe {
        let previous = GetThreadDesktop(GetCurrentThreadId());
        let desktop = CreateDesktopW(wide(&name).as_ptr(), null(), null(), 0, GENERIC_ALL, null());
        assert!(!desktop.is_null() && SetThreadDesktop(desktop) != 0);
        assert!(FindWindowW(windows_sys::core::w!("Shell_TrayWnd"), null()).is_null());
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            super::tests::receipt(host);
            assert!(host.bindings.active.get().is_some_and(|v| v.selection));
            let source = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("hello").as_ptr(),
                WS_POPUP | WS_VISIBLE,
                10,
                10,
                360,
                90,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            assert!(!source.is_null());
            // A non-input desktop owns an active window but cannot take
            // foreground away from the user's desktop.
            SetActiveWindow(source);
            assert_eq!(GetActiveWindow(), source);
            let s = &host.selection;
            s.window.set((source as usize, GetCurrentProcessId()));
            s.position.set((95, 80));
            let prepare = |sample: &str| {
                s.dismiss();
                s.show_badge(host.hwnd, Captured::Text(sample.into()));
                let badge = s.badge.get() as HWND;
                assert_ne!(IsWindowVisible(badge), 0);
                let mut rect: RECT = zeroed();
                GetClientRect(badge, &mut rect);
                assert_eq!(rect.right, rect.bottom);
                let xy = ((rect.bottom / 2) as isize) << 16 | (rect.right / 2) as isize;
                SendMessageW(badge, WM_MOUSEMOVE, 0, xy);
                SendMessageW(badge, WM_LBUTTONDOWN, 1, xy);
                SendMessageW(badge, WM_LBUTTONUP, 0, xy);
                let mut event = zeroed();
                assert_ne!(
                    PeekMessageW(&mut event, host.hwnd, SIGNAL, SIGNAL, PM_REMOVE),
                    0
                );
                assert_eq!(event.lParam, TRANSLATE as isize);
                event
            };
            let old = prepare("obsolete");
            let latest = prepare("hello");
            DispatchMessageW(&old);
            assert_eq!(s.popup.get(), 0);
            assert!(s.captured.borrow().is_some());
            assert_eq!(GetActiveWindow(), source);
            assert!(!matches_source(
                source as usize,
                GetCurrentProcessId(),
                host.hwnd
            ));
            assert_eq!(latest.wParam, s.serial.get() as usize);
            host.translate_selection(
                latest.lParam == CONFIRM_CLIPBOARD as isize,
                GetActiveWindow(),
            );
            assert_eq!(s.badge.get(), 0);
            assert_ne!(IsWindowVisible(s.popup.get() as HWND), 0);
            assert_eq!(s.card.borrow().source, "hello");
            assert!(!s.card.borrow().body.is_empty());
            s.dismiss();
            s.show_recognizing(host.hwnd);
            let waiting = s.popup.get() as HWND;
            assert!(!waiting.is_null() && IsWindowVisible(waiting) != 0);
            let mut compact: RECT = zeroed();
            GetWindowRect(waiting, &mut compact);
            assert!((compact.bottom - compact.top) * 96 <= 96 * GetDpiForWindow(waiting) as i32);
            s.recognized(host.hwnd, "hello".into());
            assert_eq!(s.popup.get() as HWND, waiting);
            assert_eq!(s.card.borrow().source, "hello");
            assert!(!s.card.borrow().body.is_empty() && !s.card.borrow().pending);
            s.card.borrow_mut().pin = true;
            s.card.borrow_mut().menu = true;
            SetWindowPos(
                waiting,
                null_mut(),
                -30000,
                -30000,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOSIZE | SWP_NOZORDER,
            );
            SendMessageW(waiting, WM_DISPLAYCHANGE, 0, 0);
            let mut restored = zeroed();
            GetWindowRect(waiting, &mut restored);
            let area = nearest_work(&restored).unwrap();
            assert!(restored.left >= area.left && restored.top >= area.top);
            assert_eq!(s.card.borrow().source, "hello");
            host.message(super::launch::TOGGLE, 0, 0);
            assert_eq!(s.popup.get() as HWND, waiting);
            assert!(s.card.borrow().pin && !s.card.borrow().menu);
            assert_eq!(s.card.borrow().source, "hello");
            let launcher = host.launcher.current();
            assert!(!launcher.is_null() && crate::window::fixture_translation(launcher));
            host.pump_launcher(launcher);
            assert!(host.launcher.current().is_null());
            assert_eq!(s.card.borrow().body, "14,500 日元");
            assert!(!s.card.borrow().pending);
            s.dismiss();
            DestroyWindow(source);
        }
        CoUninitialize();
        SetThreadDesktop(previous);
        CloseDesktop(desktop);
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn selection_only_translates_including_numbers_links_and_structured_text() {
    for input in [
        "JP¥14,500",
        r#"{"hello":"world"}"#,
        "https://example.com",
        "1+1",
        "周五开会",
        "重复\n重复",
        "13800001234",
        r"C:\Reports\报价.pdf",
    ] {
        let card = Card::translated(input.into(), -1);
        assert_eq!(card.kind, mode::TRANSLATE);
        assert_eq!(card.source, input);
        assert_eq!(card.provider, 0);
    }
    let yen = Card::translated("JP¥14,500".into(), -1);
    assert_eq!(yen.body, "14,500 日元");
    assert!(!yen.pending);
    assert_eq!(yen.hidden_language, 0);
    let large = Card::translated("文".repeat(MAX_UNITS + 1), -1);
    assert_eq!(large.kind, mode::ISSUE);
    assert!(large.source.is_empty() && !large.pending);
}
#[test]
fn failed_switch_keeps_the_right_language_and_retries_only_the_explicit_provider() {
    let mut c = Card::translated("Review subscription options".into(), -1);
    assert!(!c.pending && c.body == "查看订阅选项");
    c.switch(0, 1);
    c.receive(Update::Partial("半句".into()));
    c.receive(Update::Failure("中断".into()));
    assert!(c.problem() && !c.unfinished && c.body == "查看订阅选项" && c.retained == Some(0));
    c.switch(c.lang, c.provider);
    assert_eq!(c.provider, 1);
    c.receive(Update::Ready("完成".into(), vec![]));
    assert!(c.retained.is_none() && !c.problem() && c.body == "完成");
    // A failed local switch may leave a complete online result on-screen.
    let mut online = Card::translated(
        "This selection is waiting for the translated text.".into(),
        0,
    );
    online.switch(0, 1);
    online.receive(Update::Ready("已有结果".into(), vec![]));
    online.switch(0, 0);
    online.receive(Update::Failure("模型不可用".into()));
    assert_eq!(online.retained, Some(1));
    online.switch(0, 1);
    assert!(!online.pending && !online.problem() && online.body == "已有结果");
    c.switch(2, 1);
    assert!(c.body.is_empty() && c.retained.is_none());
    c.receive(Update::Partial("前半".into()));
    c.receive(Update::Failure("中断".into()));
    assert!(c.problem() && c.unfinished);
    assert!(bilingual::fragment(&c, action::COPY, 0, 0).is_none());
    assert_eq!(
        bilingual::fragment(&c, action::ORIGINAL, 0, 0).as_deref(),
        Some("Review subscription options")
    );
}

#[test]
fn inline_recovery_does_not_request_a_service_or_change_future_selections() {
    let mut card = Card::translated("Спасибо за письмо".into(), -1);
    assert!(card.guidance && !card.pending && card.provider == 0);
    assert_eq!(card.alternative(), Some(1));
    card.switch(0, 1);
    card.receive(Update::Failure("网络超时".into()));
    assert_eq!(card.alternative(), None);
    let mut other = Card::translated("I will send the quote tomorrow.".into(), -1);
    assert_eq!(other.provider, 0);
    other.switch(0, 1);
    other.receive(Update::Failure("网络超时".into()));
    assert_eq!(other.alternative(), Some(0));
    let same = Card::translated("请阅读文档".into(), 0);
    assert!(same.guidance && same.alternative().is_none());
    let mut mixed = Card::translated(
        "请先核对客户清单中的名称和收件地址。\nPlease confirm the details.".into(),
        0,
    );
    assert!(mixed.pending && !mixed.guidance);
    assert_eq!(mixed.hidden_language, 0);
    let direct = Card::translated("Please review the proposed changes.".into(), 0);
    assert_eq!(direct.hidden_language, native::unavailable_target(1));
    mixed.receive(Update::Failure("中断".into()));
    assert_eq!(mixed.alternative(), Some(1));
}

#[test]
fn local_japanese_and_korean_never_request_google_implicitly() {
    for (input, title) in [
        ("明日の会議を確認してください", "日文"),
        ("내일 회의를 확인해주세요", "韩文"),
    ] {
        let card = Card::translated(input.into(), -1);
        assert_eq!(card.title, title);
        assert_eq!(card.lang, 0);
        assert!(!card.guidance && card.pending && card.provider == 0 && card.body.is_empty());
        assert_eq!(card.source, input);
    }
    let auto_title = Card::translated("请查看 C:\\projects\\test\\file-list.txt".into(), 1);
    assert_eq!(auto_title.title, "中文");
}
#[test]
fn rapid_selections_keep_only_the_latest_valid_gesture() {
    let lane = Reads::default();
    let now = Instant::now();
    let request = |ticket| Gesture {
        source: 10,
        pid: 12,
        surface: 12,
        origin: (7, 9),
        point: (91, 9),
        beam: true,
        ticket,
        at: now,
    };
    lane.waiting.set(Some(request(1)));
    assert_eq!(lane.take(1, now).unwrap().ticket, 1);
    lane.waiting.set(Some(request(2)));
    assert!(lane.take(2, now).is_none());
    lane.waiting.set(Some(request(3)));
    lane.busy.store(false, Ordering::Release);
    assert_eq!(
        lane.take(3, now + Duration::from_millis(104))
            .unwrap()
            .ticket,
        3
    );
    assert!(lane.take(3, now).is_none());
    lane.busy.store(false, Ordering::Release);
    lane.waiting.set(Some(request(4)));
    assert!(lane.take(5, now).is_none());
    lane.waiting.set(Some(request(6)));
    assert!(lane.take(6, now + READ_LIMIT).is_none());
    assert!(lane.waiting.get().is_none() && !lane.busy.load(Ordering::Acquire));
}
impl Host {
    unsafe fn translate_selection(&self, confirm: bool, foreground: HWND) {
        let s = &self.selection;
        let (win, pid) = s.window.get();
        if !matches_source(win, pid, foreground)
            || !self.bindings.active.get().is_some_and(|b| b.selection)
            || !self.launcher.current().is_null()
        {
            s.dismiss();
            return;
        }
        match (s.captured.take(), confirm) {
            (Some(Captured::Text(text)), false) => s.show(self.hwnd, Card::translated(text, -1)),
            (Some(Captured::TooLong), false) => s.issue(self.hwnd, TOO_LONG),
            (Some(Captured::NeedCopy(target)), false) => {
                s.copy_after_click(self.hwnd, target, None)
            }
            (Some(Captured::Confirm(target, seq)), true) if seq != 0 => {
                s.copy_after_click(self.hwnd, target, Some(seq))
            }
            _ => s.dismiss(),
        }
    }
    pub(super) unsafe fn selection_message(&self, msg: u32, wp: usize, lp: isize) {
        let s = &self.selection;
        if self.locked.get() || self.app.borrow().switching {
            return;
        }
        if msg == READ_AVAILABLE {
            s.begin_read(self);
            return;
        }
        if msg == bindings::GESTURE {
            s.read(self, wp, lp);
            return;
        }
        if wp as u32 != s.serial.get() {
            return;
        }
        if msg == COPY_DONE {
            self.finish_copy();
            return;
        }
        if msg == PACK_READY {
            let Some(done) = s.offline.borrow_mut().as_mut().map(|m| m.receive()) else {
                return;
            };
            if done && s.card.borrow().needs_pack() {
                s.offline.take();
                let mut c = s.card.borrow_mut();
                c.menu = false;
                c.pending = true;
                c.note = "本地翻译中…".into();
                drop(c);
                s.start(self.hwnd);
            }
            s.render(self.hwnd, false);
            return;
        }
        if msg == READY_TEXT {
            s.ready(self);
            return;
        }
        let code = (lp & 0xffff) as i32;
        if matches!(code, TRANSLATE | CONFIRM_CLIPBOARD) {
            if s.badge.get() != 0 {
                self.translate_selection(code == CONFIRM_CLIPBOARD, GetForegroundWindow());
            }
            return;
        }
        if matches!(code, DROP | action::HIDE | action::FALLBACK) {
            s.dismiss();
            return;
        }
        let mut card = s.card.borrow_mut();
        if s.offline.borrow().is_some()
            && !card.needs_pack()
            && !matches!(
                code,
                action::SERVICE | action::PIN | action::MODEL | action::LICENSE
            )
        {
            return;
        }
        match code {
            action::LICENSE if card.needs_pack() || s.offline.borrow().is_some() => {
                drop(card);
                if !crate::translation::packages::license() {
                    s.card.borrow_mut().feedback = "无法打开模型许可";
                    s.render(self.hwnd, false);
                }
                return;
            }
            action::INSTALL if card.needs_pack() => {
                drop(card);
                s.packages(self.hwnd, true, true);
                return;
            }
            action::COPY | action::COPY_PAIR | action::ORIGINAL => {
                let from = ((lp >> 16) & 0xffffff) as i32;
                let to = ((lp >> 40) & 0xffffff) as i32;
                let Some(text) = bilingual::fragment(&card, code, from, to) else {
                    return;
                };
                drop(card);
                let copied = clip::copy(self.hwnd, &text);
                if wp as u32 != s.serial.get() {
                    return;
                }
                card = s.card.borrow_mut();
                card.copied = copied && code != action::ORIGINAL;
                card.error_feedback = !copied;
                card.feedback = if !copied {
                    "复制未完成，请重试"
                } else if code == action::ORIGINAL {
                    "已复制原文"
                } else {
                    "已复制"
                };
                SetTimer(self.hwnd, FEEDBACK_TIMER, 1450, None);
            }
            action::PIN => card.pin = !card.pin,

            action::SERVICE
                if card.kind == mode::TRANSLATE
                    && !card.pending
                    && !card.needs_pack()
                    && card.alternative().is_none() =>
            {
                s.offline.take();
                card.menu = !card.menu
            }
            offline::PACKS | action::MODEL
                if card.menu && !card.pending && card.kind == mode::TRANSLATE =>
            {
                drop(card);
                s.packages(self.hwnd, code == action::MODEL, false);
                return;
            }
            action::PROVIDER..=31
                if !card.pending
                    && (card.menu
                        || (code == action::PROVIDER + 1 && card.needs_pack())
                        || card
                            .alternative()
                            .is_some_and(|p| code == action::PROVIDER + i32::from(p))) =>
            {
                s.offline.take();
                let provider = (code - action::PROVIDER) as u8;
                let lang = card.lang;
                if provider > 1 {
                    return;
                }
                card.switch(lang, provider);
                drop(card);
                s.start(self.hwnd);
                s.render(self.hwnd, false);
                return;
            }
            action::RETRY if card.guidance || card.needs_pack() => return,
            action::RETRY | action::LANGUAGE..=23 if card.kind == mode::TRANSLATE => {
                let key = if code == action::RETRY {
                    card.lang + action::LANGUAGE
                } else {
                    code
                };
                if card.hidden_language & native::unavailable_target(key - action::LANGUAGE) != 0 {
                    return;
                }
                let provider = if code == action::RETRY {
                    card.provider
                } else {
                    card.retained.unwrap_or(card.provider)
                };
                s.offline.take();
                card.switch(key - action::LANGUAGE, provider);
                drop(card);
                s.start(self.hwnd);
                s.render(self.hwnd, false);
                return;
            }
            _ => return,
        }
        drop(card);
        s.render(self.hwnd, false);
    }
}
