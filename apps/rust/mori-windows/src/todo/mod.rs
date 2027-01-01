//! Native renderer for the desktop card and the taskbar's pending panel.
//! The Win32 owner retains window eligibility, cross-device authorization and
//! reversible island motion. Each child owns a separate transient UI session.
pub(crate) mod draft;
mod draw;
mod input;
mod model;
pub(crate) use model::automatic_picture_title;
pub(crate) mod picture;
mod reflow;
mod surface;
mod view;

use crate::codec;
use model::{Act, Card};
use picture::{ImageKey, Pictures};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::{HashMap, VecDeque},
    ffi::{c_char, CStr},
    ptr::null_mut,
    rc::Rc,
    time::Instant,
};
use surface::Host;
use windows_sys::Win32::{Foundation::*, UI::WindowsAndMessaging::*};

const PUMP: u32 = WM_APP + 0x548;
#[repr(C)]
pub struct Packet {
    pub(crate) bytes: *const u8,
    pub(crate) size: usize,
    pub(crate) serial: u64,
}
struct Request {
    serial: u64,
    bytes: Vec<u8>,
}
enum Await {
    Bootstrap,
    Action,
    Toggle(String),
    More,
    Create(draft::Draft),
    Image(ImageKey),
}
impl Await {
    fn changes_list(&self) -> bool {
        matches!(self, Self::Toggle(_) | Self::Create(_) | Self::More)
    }
}
struct QueuedChange {
    payload: Value,
    receipt: Await,
    row: Option<Box<model::Row>>,
}
#[derive(Default)]
struct Bridge {
    next: u64,
    outgoing: VecDeque<Request>,
    retained: Option<Request>,
    waiting: HashMap<u64, Await>,
    changes: VecDeque<QueuedChange>,
    issued_at: Option<i64>,
}
impl Bridge {
    fn clean(&mut self) {
        self.outgoing.clear();
        self.waiting.clear();
        self.changes.clear();
        self.issued_at = None;
        // The packet returned by poll stays valid until the next poll.
    }
    fn poll(&mut self) -> Option<Packet> {
        self.retained = self.outgoing.pop_front();
        let req = self.retained.as_ref()?;
        Some(Packet {
            bytes: req.bytes.as_ptr(),
            size: req.bytes.len(),
            serial: req.serial,
        })
    }
}
impl Host {
    fn send(&mut self, method: &str, arguments: Value, reply: Option<Await>) -> u64 {
        let q = &mut self.bridge;
        let serial = if let Some(reply) = reply {
            q.next = q.next.wrapping_add(1).max(1);
            q.waiting.insert(q.next, reply);
            q.next
        } else {
            0
        };
        let bytes = codec::encode(&json!({"method":method,"arguments":arguments}));
        q.outgoing.push_back(Request { serial, bytes });
        if q.outgoing.len() == 1 {
            unsafe {
                PostMessageW(self.parent, PUMP, 0, 0);
            }
        }
        serial
    }
    fn action(&mut self, payload: Value, reply: Await) {
        let args = self.panel.request(payload);
        self.send("action", args, Some(reply));
    }
    // The profile accepts a mutation only against the displayed snapshot.
    // Serialize user changes, never previews or paints. Keep the full original
    // row only for a click that actually has to wait for another receipt.
    fn change(&mut self, payload: Value, receipt: Await, row: Option<usize>) {
        if !self.panel.card.island {
            self.action(payload, receipt);
        } else if self.bridge.issued_at.is_none() {
            self.bridge.issued_at = Some(self.panel.card.revision);
            self.action(payload, receipt);
        } else {
            let row = row
                .and_then(|i| self.panel.card.rows.get(i))
                .cloned()
                .map(Box::new);
            self.bridge.changes.push_back(QueuedChange {
                payload,
                receipt,
                row,
            });
        }
    }
    fn continue_changes(&mut self) {
        let Some(revision) = self.bridge.issued_at else {
            return;
        };
        if self.panel.card.revision <= revision
            || self.bridge.waiting.values().any(Await::changes_list)
        {
            return;
        }
        self.bridge.issued_at = None;
        while let Some(QueuedChange {
            payload,
            receipt,
            row,
        }) = self.bridge.changes.pop_front()
        {
            if let Await::Toggle(key) = &receipt {
                if !row.is_some_and(|original| {
                    self.panel
                        .card
                        .rows
                        .iter()
                        .any(|r| r == original.as_ref() && r.toggle && !r.done)
                }) {
                    self.panel.pending.remove(key);
                    self.panel.warn("待办已变化，请重新确认");
                    self.feedback_timer();
                    continue;
                }
            }
            self.bridge.issued_at = Some(self.panel.card.revision);
            self.action(payload, receipt);
            break;
        }
    }
    fn receive(&mut self, value: Value) {
        let Some(card) = Card::read(value) else {
            return;
        };
        if card.revision < self.panel.card.revision {
            return;
        }
        let quick = card.quick;
        let prior = self.panel.card.quick;
        let keep = self
            .pressed
            .as_mut()
            .is_some_and(|p| p.rebase(&self.panel, &card));
        let old = &self.panel.card;
        let relayout = old.island != card.island
            || old.day != card.day
            || old.overdue != card.overdue
            || old.today != card.today
            || old.more != card.more
            || old.rows != card.rows;
        if relayout {
            self.view.hold_row(&self.panel, &card);
            self.view
                .begin_reflow(&self.panel, &card, self.screen, Instant::now());
        }
        let reset = self.panel.accept(card);
        if reset || !keep {
            self.cancel_press();
        }
        if reset {
            self.bridge.clean();
            self.pictures = Pictures::default();
            self.view = view::View::default();
            self.clear_input();
            self.stop();
            self.canvas.erase(if self.panel.card.island {
                draw::SURFACE
            } else {
                0xffffff
            });
        }
        if quick && (!prior || reset) {
            self.want_focus = true;
        }
        if relayout && !reset && !self.view.has_departures() {
            self.pictures.prune(&self.panel.card);
        }
        if reset || relayout {
            self.view.changed(&self.panel.card);
        }
        let revision = self.panel.card.revision;
        if self.panel.card.editor() {
            self.continue_changes();
        }
        if self.panel.card.visible {
            self.repaint();
            self.try_focus()
        }
        // Queued only after the backing store for this revision is complete.
        // The parent also checks eligibility and revision before revealing.
        self.send("rendered", json!({"revision":revision}), None);
    }
    fn complete(&mut self, id: u64, ok: bool, raw: &[u8]) {
        let Some(wait) = self.bridge.waiting.remove(&id) else {
            return;
        };
        if let Await::Image(key) = wait {
            if self.panel.card.visible {
                self.pictures
                    .received(self.window, key, id, if ok { raw } else { &[] });
                self.invalidate();
            }
            return;
        }
        let reply = codec::decode(raw).unwrap_or(Value::Null);
        if matches!(wait, Await::Bootstrap) {
            if ok {
                self.receive(reply);
            }
            self.send("ready", Value::Null, None);
            return;
        }
        if !self.panel.card.visible {
            return;
        }
        let success = ok && reply.as_bool() == Some(true);
        let failed_draft = !success && self.panel.creating && wait.changes_list();
        if self.panel.card.island && !success {
            let deferred = self.bridge.changes.len();
            let saving = self.panel.creating;
            if wait.changes_list() {
                self.bridge.changes.clear();
                self.bridge.issued_at = None;
                self.panel.pending.clear();
                self.panel.creating = false;
                self.panel.changing = false;
            }
            self.panel.warn(if saving && wait.changes_list() {
                "未能保存，草稿已保留"
            } else if deferred > 0 && wait.changes_list() {
                "本次更新未完成，请重新选择"
            } else if matches!(wait, Await::More) {
                "未能加载，请重试"
            } else if reply.as_str() == Some("内容已变化，请重新选择。") {
                "待办已变化，请重新确认"
            } else {
                "未能更新，请重试"
            });
            self.feedback_timer();
        }
        match wait {
            Await::Toggle(key) => {
                self.panel.pending.remove(&key);
                if self.panel.card.island {
                    self.view.confirmed = success.then_some(key);
                }
            }
            Await::Create(draft) => {
                self.panel.creating = false;
                if success {
                    self.clear_text();
                    if !draft.badge.is_empty() && draft.day != self.panel.card.day {
                        self.panel.feedback(format!("已添加到 {}", draft.badge));
                        self.feedback_timer();
                    }
                }
                self.want_focus = true;
            }
            Await::More => self.panel.changing = false,
            _ => {}
        }
        self.panel.failed = if self.panel.card.island {
            failed_draft
        } else {
            !success
        };
        if success {
            self.continue_changes();
        }
        self.repaint();
        self.try_focus();
    }
    fn request_pictures(&mut self) {
        let images = std::mem::take(&mut self.view.wanted);
        self.pictures.keep(&images);
        self.bridge
            .waiting
            .retain(|_, item| !matches!(item,Await::Image(key) if !images.contains(key)));
        for key in &images {
            if !self.pictures.needed(key) {
                continue;
            }
            let args = self
                .panel
                .request(json!({"key":key.0.row,"image":key.0.id,"sha":key.0.sha,"full":key.1}));
            let ticket = self.send("picture", args, Some(Await::Image(key.clone())));
            self.pictures.loading(key.clone(), ticket);
        }
        self.view.wanted = images;
    }
    fn execute(&mut self, a: Act) {
        if !self.panel.card.visible {
            return;
        }
        self.panel.hint = None;
        match a {
            Act::None | Act::Picture | Act::Scroll | Act::Summary => return,
            Act::Move => {
                self.send("move", Value::Null, None);
                return;
            }
            Act::Close if self.panel.card.island => {
                self.send("close", Value::Null, None);
                return;
            }
            Act::Close => self.action(json!({"action":"remove"}), Await::Action),
            Act::Refresh => self.action(json!({"action":"refresh"}), Await::Action),
            Act::All => self.action(json!({"action":"all"}), Await::Action),
            Act::OpenAll => self.action(
                json!({"action":"open","kind":"item","day":self.panel.card.day,"id":""}),
                Await::Action,
            ),
            Act::Open(i) => {
                let Some(row) = self.panel.card.rows.get(i) else {
                    return;
                };
                let day = if self.panel.card.island {
                    &row.day
                } else {
                    &self.panel.card.day
                };
                self.action(
                    json!({"action":"open","id":row.id,"kind":row.kind,"day":day}),
                    Await::Action,
                );
            }
            Act::More => {
                if self.panel.changing || !self.panel.card.more {
                    return;
                }
                self.panel.changing = true;
                self.change(json!({"action":"more"}), Await::More, None);
            }
            Act::Toggle(i) => {
                let Some(row) = self.panel.card.rows.get(i) else {
                    return;
                };
                if !row.toggle || self.panel.changing || !self.panel.pending.insert(row.key.clone())
                {
                    return;
                }
                self.change(
                    row.toggle_action(self.panel.card.island),
                    Await::Toggle(row.key.clone()),
                    Some(i),
                );
            }
            Act::Input => {
                self.want_focus = true;
                self.try_focus();
            }
            Act::Dismiss => {
                self.panel.parser.dismiss();
                self.panel.update_text(self.panel.text.clone());
                self.want_focus = true;
            }
            Act::Submit => {
                if let Some((draft, call)) = self.panel.create() {
                    self.change(call, Await::Create(draft), None);
                }
            }
            Act::Photo(i, index) => {
                self.panel.picture(i, index);
                self.focus_view();
            }
            Act::Back => {
                self.panel.viewer = None;
                self.panel.key = Act::None;
            }
            Act::Next | Act::Previous | Act::RetryPicture => {
                let Some(viewer) = &self.panel.viewer else {
                    return;
                };
                let Some((i, index)) = self.panel.card.find_picture(&viewer.image) else {
                    return;
                };
                match a {
                    Act::RetryPicture => self.pictures.retry(&ImageKey(viewer.image.clone(), true)),
                    Act::Next => self.panel.picture(i, index + 1),
                    _ if index > 0 => self.panel.picture(i, index - 1),
                    _ => {}
                }
            }
        }
        self.repaint();
        self.try_focus()
    }
    fn expire(&mut self) {
        if self
            .panel
            .feedback_until
            .is_some_and(|at| Instant::now() >= at)
        {
            self.panel.feedback_until = None;
            self.panel.feedback.clear();
            self.invalidate();
        }
    }
}

// The outer map permits simultaneous desktop and island cards. Clone just
// the handle slot before executing UI code so that nested WM_PAINT and EDIT
// notifications can safely reach another card.
thread_local! {
  static CARDS:RefCell<HashMap<usize,Rc<RefCell<Host>>>>=RefCell::new(HashMap::new());
}
fn protect<T: Default>(f: impl FnOnce() -> T) -> T {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_default()
}
fn access<T>(window: HWND, f: impl FnOnce(&mut Host) -> T) -> Option<T> {
    let cell = CARDS.with(|map| map.try_borrow().ok()?.get(&(window as usize)).cloned())?;
    let mut host = cell.try_borrow_mut().ok()?;
    Some(f(&mut host))
}
/// Called on the same UI thread after receive() has painted. Only expose
/// the measured size for this snapshot. Deferred layout still sends the
/// existing preferredHeight notification.
pub(crate) fn preferred_height(window: HWND, revision: i64) -> Option<i32> {
    access(window, |h| {
        let p = &h.panel;
        (p.card.island && p.card.visible && p.card.revision == revision && p.preferred > 0)
            .then_some(p.preferred)
    })
    .flatten()
}

/// Sample the same timeline as the rows. Never send a new layout request
/// for an intermediate frame, or resize an editor on a stale revision.
pub(crate) fn visible_height(window: HWND, revision: i64, now: Instant) -> Option<f32> {
    access(window, |h| {
        let p = &h.panel;
        if p.card.revision != revision || p.viewer.is_some() || !p.card.editor() {
            return None;
        }
        h.view.visible_height(p.preferred as f32, now)
    })
    .flatten()
}

/// Only retain the committed draft for the same unlocked workspace and day.
/// A panel can be destroyed while a save is still in the worker queue.
#[derive(Default)]
pub(crate) struct SuspendedInput(Option<Box<InputState>>);
struct InputState {
    device: String,
    day: draft::Day,
    text: zeroize::Zeroizing<String>,
    selection: (u32, u32),
    parser: draft::Parser,
    attempt: Option<(u64, u64)>,
    failed: bool,
}
impl SuspendedInput {
    pub(crate) fn suspend(&mut self, window: HWND, session: u64, device: &str) {
        if let Some(Some(snapshot)) = access(window, |h| {
            let p = &mut h.panel;
            if !p.card.editor()
                || p.text.trim().is_empty()
                || p.card.context["deviceId"] != device
                || p.card.context["generation"] != session
            {
                return None;
            }
            let day = draft::Day::parse(&p.card.day)?;
            // Requests still in the child's outgoing queue will be dropped
            // with the HWND. Only requests already polled get a receipt.
            let attempt = h.bridge.waiting.iter().find_map(|(&serial, what)| {
                (matches!(what, Await::Create(_))
                    && !h.bridge.outgoing.iter().any(|r| r.serial == serial))
                .then_some((session, serial))
            });
            Some(Box::new(InputState {
                device: device.to_owned(),
                day,
                selection: h.editor.selection(),
                text: zeroize::Zeroizing::new(std::mem::take(&mut p.text)),
                parser: std::mem::take(&mut p.parser),
                attempt,
                failed: p.failed,
            }))
        }) {
            self.0 = Some(snapshot);
        }
    }
    pub(crate) fn receipt(&mut self, session: u64, serial: u64, ok: bool) {
        let Some(stored) = self
            .0
            .as_mut()
            .filter(|s| s.attempt == Some((session, serial)))
        else {
            return;
        };
        if ok {
            self.0 = None;
        } else {
            stored.attempt = None;
            stored.failed = true;
        }
    }
    pub(crate) fn retain(&mut self, device: &str, day: draft::Day) {
        if let Some(saved) = self.0.as_mut() {
            if saved.day != day {
                self.0 = None;
            } else if saved.device != device {
                // A different phone still edits the same desktop draft. Keep
                // its pending request id so a delayed save is never repeated.
                saved.device = device.to_owned();
            }
        }
    }
    pub(crate) fn resume(&mut self, window: HWND, device: &str) -> bool {
        let Some(saved) = self.0.as_mut() else {
            return false;
        };
        if saved.attempt.is_some() {
            return false;
        }
        let restored = access(window, |h| {
            let p = &mut h.panel;
            if !p.card.editor()
                || p.card.context["deviceId"] != device
                || saved.device != device
                || draft::Day::parse(&p.card.day) != Some(saved.day)
                || !p.text.is_empty()
                || p.composing
                || p.creating
            {
                return Some(false);
            }
            if !h.editor.restore(window, &saved.text, saved.selection) {
                return None;
            }
            p.parser = std::mem::take(&mut saved.parser);
            p.update_text(std::mem::take(&mut *saved.text));
            p.failed = saved.failed;
            if saved.failed {
                p.warn("未能保存，草稿已保留");
                h.feedback_timer();
            }
            h.repaint();
            Some(true)
        })
        .flatten();
        if restored.is_some() {
            self.0 = None;
        }
        restored == Some(true)
    }
}

/// A click on a row gives the container focus, but it is not an edit.
/// Hold the panel for IME, pending saves or an active editor. A background
/// editor no longer pins the island just because it has text.
pub(crate) fn engaged(window: HWND, foreground: bool) -> bool {
    access(window, |h| {
        let p = &h.panel;
        p.composing
            || p.creating
            || !p.pending.is_empty()
            || (foreground && (p.focus || p.viewer.is_some() || p.key != Act::None))
    })
    .unwrap_or(true)
}
#[cfg(test)]
pub(crate) fn fixture_scroll(window: HWND) -> (f32, Option<f32>) {
    access(window, |h| {
        (h.panel.y, h.panel.viewer.as_ref().map(|v| v.y))
    })
    .unwrap()
}
#[cfg(test)]
pub(crate) fn fixture_screen(window: HWND, dpi: i32) {
    access(window, |h| h.fixture_screen(dpi)).unwrap()
}
/// A remote task can arrive before its picture. Invalidate only the
/// missing bytes, never the reader's position or the current edit.
pub(crate) fn picture_available(window: HWND, id: &str) -> bool {
    access(window, |h| {
        if !h.panel.card.visible || !h.pictures.available(id) {
            return false;
        }
        h.bridge
            .waiting
            .retain(|_, op| !matches!(op,Await::Image(key) if key.0.id==id));
        h.invalidate();
        true
    })
    .unwrap_or(false)
}
/// The standalone desktop and its card share the same process. The worker
/// hands over bounded, premultiplied pixels rather than a re-encoded PNG.
pub(crate) fn accept_picture(window: HWND, ticket: u64, pixels: picture::Pixels) -> bool {
    access(window, |h| {
        if !h.panel.card.visible || !matches!(h.bridge.waiting.get(&ticket), Some(Await::Image(_)))
        {
            return false;
        }
        let Some(Await::Image(key)) = h.bridge.waiting.remove(&ticket) else {
            return false;
        };
        if !h.pictures.accept(&h.canvas, key, ticket, Some(pixels)) {
            return false;
        }
        h.invalidate();
        true
    })
    .unwrap_or(false)
}
#[test]
fn island_rapid_checks_wait_for_a_new_frame_and_an_error_does_not_hide_rows() {
    use windows_sys::Win32::System::{Com::*, LibraryLoader::GetModuleHandleW};
    let row = |id: &str, revision: u64| {
        json!({"id":id,"key":id,"rowRevision":revision,
        "text":format!("核对交付清单 {id}"),"day":"2026-12-22","canToggle":true,"scheduleKey":"one","group":"today"})
    };
    let page = |n: i64, rows: Vec<Value>| {
        json!({"visible":true,"revision":n,"island":true,
        "context":{"deviceId":"local","generation":4},"data":{"day":"2026-12-22","paired":true,
        "entries":rows,"total":rows.len(),"dueToday":rows.len()}})
    };
    let sent = |host: &mut Host| {
        std::iter::from_fn(|| host.bridge.poll()).find_map(|v| {
            let call = codec::decode(unsafe { std::slice::from_raw_parts(v.bytes, v.size) })?;
            (call["method"] == "action").then_some((v.serial, call["arguments"].clone()))
        })
    };
    unsafe {
        assert!(CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        let parent = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            crate::data::wide("STATIC").as_ptr(),
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            456,
            234,
            null_mut(),
            null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        );
        assert!(!parent.is_null());
        let child = mori_todo_create(parent);
        access(child, |h| {
            h.fixture_screen(96);
            h.receive(page(1, vec![row("A", 1), row("B", 1), row("C", 1)]));
            for i in [0, 1, 1, 2] {
                h.execute(Act::Toggle(i));
            }
            let (a, first) = sent(h).unwrap();
            assert_eq!(first["id"], "A");
            assert_eq!(h.panel.pending.len(), 3);
            assert!(sent(h).is_none());
            h.complete(a, true, &codec::encode(&json!(true)));
            assert!(sent(h).is_none());
            h.receive(page(2, vec![row("B", 1), row("C", 1)]));
            let (b, next) = sent(h).unwrap();
            assert_eq!(next["id"], "B");
            assert_eq!(next["revision"], 2);
            h.complete(b, true, &codec::encode(&json!(true)));
            h.receive(page(3, vec![row("C", 2), row("D", 1)]));
            assert!(sent(h).is_none());
            assert!(h.panel.pending.is_empty() && h.panel.warning);
            assert!(h.panel.hits.iter().any(|v| v.action == Act::Toggle(0)));
            let height = h.panel.preferred;
            h.execute(Act::Toggle(0));
            let (id, _) = sent(h).unwrap();
            h.panel.update_text("明天整理文件".into());
            h.execute(Act::Submit);
            assert!(h.panel.creating && sent(h).is_none());
            h.complete(
                id,
                false,
                &codec::encode(&json!("内容已变化，请重新选择。")),
            );
            assert!(!h.panel.creating && h.panel.pending.is_empty());
            assert_eq!(h.panel.text, "明天整理文件");
            assert_eq!(h.panel.preferred, height);
            assert!(h.panel.error().is_empty() && h.panel.warning);
            assert!(h.panel.hits.iter().any(|v| v.action == Act::Toggle(1)));
            let mut frame = crate::graphics::Buffer::alloc(456, height).unwrap();
            h.canvas.blit(frame.dc);
            frame.fixture_frame("island-todo-saved-draft.png");
            h.execute(Act::Toggle(1));
            h.execute(Act::Toggle(0));
            let (id, _) = sent(h).unwrap();
            let mut unrelated = page(4, vec![row("C", 2)]);
            unrelated["context"]["generation"] = json!(5);
            h.receive(unrelated);
            h.complete(id, true, &codec::encode(&json!(true)));
            assert!(h.bridge.changes.is_empty() && sent(h).is_none());
        })
        .unwrap();
        mori_todo_destroy(child);
        DestroyWindow(parent);
        CoUninitialize();
    }
}

fn forget(window: HWND) {
    let old = CARDS.with(|map| map.borrow_mut().remove(&(window as usize)));
    drop(old)
}
#[no_mangle]
pub extern "C" fn mori_todo_create(parent: HWND) -> HWND {
    protect(|| {
        let Some(mut host) = Host::attach(parent) else {
            return null_mut();
        };
        let hwnd = host.window;
        host.send("bootstrap", Value::Null, Some(Await::Bootstrap));
        CARDS.with(|map| {
            map.borrow_mut()
                .insert(hwnd as usize, Rc::new(RefCell::new(host)))
        });
        hwnd
    })
}
#[no_mangle]
pub extern "C" fn mori_todo_destroy(window: HWND) {
    protect(|| {
        let owned = access(window, |_| ()).is_some();
        forget(window);
        if owned && unsafe { IsWindow(window) } != 0 {
            unsafe {
                DestroyWindow(window);
            }
        }
    })
}
unsafe fn bytes<'a>(data: *const u8, len: usize) -> Option<&'a [u8]> {
    if len == 0 {
        return Some(&[]);
    }
    if data.is_null() || len > 32 * 1024 * 1024 + 16 {
        return None;
    }
    Some(std::slice::from_raw_parts(data, len))
}
#[no_mangle]
pub unsafe extern "C" fn mori_todo_notify(
    window: HWND,
    method: *const c_char,
    data: *const u8,
    len: usize,
) {
    protect(|| {
        if method.is_null() || CStr::from_ptr(method).to_bytes() != b"state" {
            return;
        }
        let Some(value) = bytes(data, len).and_then(codec::decode) else {
            return;
        };
        access(window, |h| h.receive(value));
    })
}
#[no_mangle]
pub unsafe extern "C" fn mori_todo_poll(window: HWND, out: *mut Packet) -> bool {
    protect(|| {
        if out.is_null() {
            return false;
        }
        if let Some(packet) = access(window, |h| h.bridge.poll()).flatten() {
            *out = packet;
            return true;
        }
        false
    })
}
#[no_mangle]
pub unsafe extern "C" fn mori_todo_reply(
    window: HWND,
    id: u64,
    ok: bool,
    data: *const u8,
    len: usize,
) {
    protect(|| {
        access(window, |h| {
            h.complete(id, ok, bytes(data, len).unwrap_or_default())
        });
    })
}
#[no_mangle]
pub unsafe extern "C" fn mori_todo_background(
    window: HWND,
    raw: *const mori_island::panel::Frame,
) -> bool {
    protect(|| {
        access(window, |h| {
            let ok = h.canvas.background(raw);
            if h.panel.card.visible {
                h.invalidate()
            }
            ok
        })
        .unwrap_or(false)
    })
}
