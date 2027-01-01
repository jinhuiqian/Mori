//! The data object and the journal never share a lifetime. Validate the
//! live shelf/phone destination after the producer has delivered the data.
use super::*;
use drop_target::Intent as Offer;
use drop_target::{DropData, Event, Kind, Registration, Zone};
pub(super) const IMPORT: u64 = u64::MAX - 9;

#[derive(Default)]
pub(in super::super) struct DragState {
    pin: Option<PinMove>,
    hover: Option<(HWND, Offer, Zone)>,
    pending: Option<(Zone, DropData)>,
    until: u64,
}
impl DragState {
    pub(in super::super) fn hint(&self) -> u32 {
        self.hover.as_ref().map_or(0, |(_, offer, zone)| {
            if matches!(zone, Zone::Phone(..)) {
                3
            } else {
                offer.hint()
            }
        })
    }
    pub(super) fn over_shortcut(&self, session: u64) -> bool {
        self.hover
            .as_ref()
            .is_some_and(|(_, _, zone)| *zone == Zone::Shortcut(session))
    }
    pub(in super::super) fn holds(&self, now: u64) -> bool {
        self.engaged() || self.until > now
    }
    pub(in super::super) fn engaged(&self) -> bool {
        self.hover.is_some() || self.pending.is_some()
    }
    pub(super) fn finish(&mut self) {
        self.until = millis() + 900
    }
    pub(in super::super) fn end_grace(&mut self) {
        self.until = 0;
    }
    pub(super) unsafe fn deliver(&mut self, b: &mut Board, app: &App) {
        if b.stamp.is_empty()
            || b.column.is_empty()
            || b.importing.is_some()
            || b.task
            || b.dialog.is_some()
        {
            return;
        }
        let Some((Zone::Column(device, column, _), payload)) = self.pending.take() else {
            return;
        };
        if app.switching || device != app.book.current || b.device != device {
            return;
        }
        b.start_import(app, IMPORT, &column, payload);
        self.finish();
    }
}
#[derive(Default)]
pub(super) struct Geometry {
    header: f64,
    phone: Option<(u64, [f64; 5])>,
    connection: Option<u64>,
}
impl Geometry {
    pub(super) fn measure(&mut self, v: &Value) {
        self.header = v["headerBottom"]
            .as_f64()
            .filter(|x| (34.0..=72.).contains(x))
            .unwrap_or(53.);
        self.phone = (|| {
            let ticket = v["phoneTicket"].as_u64()?;
            let rect = &v["phoneArea"];
            let [l, t, r, b, w] = [
                rect[0].as_f64()?,
                rect[1].as_f64()?,
                rect[2].as_f64()?,
                rect[3].as_f64()?,
                rect[4].as_f64()?,
            ];
            (ticket > 0
                && l >= 64.
                && t >= 0.
                && r <= w
                && b <= self.header
                && r - l >= 48.
                && b - t >= 20.)
                .then_some((ticket, [l, t, r, b, w]))
        })()
    }
    fn target(&self, ticket: u64, x: f64, y: f64, width: f64) -> bool {
        self.phone.is_some_and(|(id, [l, t, r, b, w])| {
            ticket == id && (w - width).abs() < 1.1 && (l..r).contains(&x) && (t..b).contains(&y)
        })
    }
}
/// Last completed drag in this workspace. No paths, image bytes or user
/// content survive a fold. Only the host owns the list of moved identifiers.
pub(in super::super) struct MovedItems {
    device: String,
    stamp: String,
    column: String,
    ids: Vec<String>,
    copied: u64,
    until: u64,
}
impl MovedItems {
    pub(super) fn from_drop(device: &str, stamp: &str, value: &Value, now: u64) -> Option<Self> {
        let keys = value["movedIds"].as_array()?;
        if keys.is_empty() || keys.len() > 128 || stamp.is_empty() {
            return None;
        }
        let ids = keys
            .iter()
            .map(|k| k.as_str().filter(|s| !s.is_empty()).map(String::from))
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            device: device.into(),
            stamp: stamp.into(),
            column: text(value, "columnId").into(),
            ids,
            copied: value["copied"].as_u64().unwrap_or_default(),
            until: now.saturating_add(8000),
        })
    }
    pub(in super::super) fn expired(&self, now: u64) -> bool {
        now >= self.until
    }
    pub(super) fn current(&self, device: &str, stamp: &str, now: u64) -> bool {
        !self.expired(now) && self.device == device && self.stamp == stamp
    }
    pub(super) fn matches(&self, token: &str) -> bool {
        self.ids.first().is_some_and(|s| s == token)
    }
    pub(super) fn request(&self) -> Value {
        json!({"columnId":self.column,"itemIds":self.ids})
    }
    pub(super) fn feedback(&self, now: u64) -> Value {
        let count = self.ids.len();
        let message = if self.copied == 0 {
            format!("已移入 {count} 项")
        } else {
            format!("移入 {count} 项，复制 {} 项", self.copied)
        };
        json!({"message":message,"highlightItemId":self.ids[0],"moved":true,"remaining":self.until.saturating_sub(now)})
    }
}
#[test]
fn moved_receipt_survives_fold_only_for_the_original_drop() {
    let value = json!({"columnId":"temp","movedIds":["first","second"],"copied":1});
    let receipt = MovedItems::from_drop("", "rev1", &value, 500).unwrap();
    assert!(receipt.current("", "rev1", 4_000));
    assert!(!receipt.current("mobile", "rev1", 4_000));
    assert!(!receipt.current("", "rev2", 4_000));
    assert!(!receipt.current("", "rev1", 8_500));
    assert!(receipt.matches("first") && !receipt.matches("second"));
    assert_eq!(receipt.feedback(4_000)["remaining"], 4500);
    assert_eq!(receipt.request()["itemIds"], value["movedIds"]);
    assert!(MovedItems::from_drop("", "rev1", &json!({"movedIds":[],"copied":2}), 1).is_none());
}
impl Board {
    pub(super) unsafe fn start_import(
        &mut self,
        app: &App,
        serial: u64,
        column: &str,
        payload: DropData,
    ) {
        let mut req = Call::new(self.device.clone(), self.session, self.alive.clone(), false);
        let id = if column.is_empty() {
            &self.column
        } else {
            column
        };
        req.serial = serial;
        req.drop_data = Some(Arc::new(payload));
        req.method = "importItem".into();
        req.args = json!({"columnId":id});
        req.stamp = self.stamp.clone();
        req.revision = self.revision;
        if let Some((ticket, name)) = app.image_recipient() {
            req.phone = name;
            req.connection = ticket;
        }
        if self.importing.is_none()
            && self.restoring.is_none()
            && !app.switching
            && self.device == app.book.current
            && !id.is_empty()
            && app.worker.send(Command::Deck(Box::new(req)))
        {
            self.importing = Some(serial);
            self.notify_drag(
                c"importProgress",
                json!({"importCompleted":0,"importTotal":1}),
            );
        } else if serial == IMPORT {
            self.feedback("操作繁忙，请重试。", true);
        } else {
            self.reply(serial, true, &json!(-3));
        }
    }
    pub(super) unsafe fn notify_drag(&self, name: &std::ffi::CStr, data: Value) {
        if self.task {
            return;
        }
        let raw = codec::encode(&data);
        shelf::mori_shelf_notify(self.child, name.as_ptr(), raw.as_ptr(), raw.len());
    }
    unsafe fn feedback(&self, message: &str, error: bool) {
        self.notify_drag(c"feedback", json!({"message":message,"error":error}))
    }
    pub(super) unsafe fn import_result(&self, result: &Result<Value, &'static str>) {
        self.notify_drag(c"importProgress", Value::Null);
        match result {
            Err(e) => self.feedback(e, true),
            Ok(v) => {
                // The move receipt is sent only after its matching frame
                // is visible, so no stale row can receive the Undo action.
                if v["moved"] == true {
                    return;
                }
                let copied = v["copied"].as_u64().unwrap_or_default();
                let message = if copied > 0 {
                    format!("已复制 {copied} 项，保留原件")
                } else {
                    "已收纳".into()
                };
                self.notify_drag(
                    c"feedback",
                    json!({"message":message,"highlightItemId":v["highlightItemId"]}),
                );
            }
        }
    }
    unsafe fn over(&mut self, app: &App, offer: Offer) -> Zone {
        if self.task
            || self.dialog.is_some()
            || self.device != app.book.current
            || self.modal
            || self.importing.is_some()
            || self.receiving
            || self.stamp.is_empty()
        {
            return Zone::Blocked;
        }
        let mut p = POINT {
            x: offer.x,
            y: offer.y,
        };
        let mut rc: RECT = zeroed();
        if ScreenToClient(self.child, &mut p) == 0
            || GetClientRect(self.child, &mut rc) == 0
            || p.x < 0
            || p.y < 0
            || p.x >= rc.right
            || p.y >= rc.bottom
        {
            return Zone::Blocked;
        }
        let scale = 96. / GetDpiForWindow(self.child).max(96) as f64;
        let (x, y, w) = (
            p.x as f64 * scale,
            p.y as f64 * scale,
            rc.right as f64 * scale,
        );
        let header = y < if self.geometry.header > 0. {
            self.geometry.header
        } else {
            53.
        };
        let can_send = matches!(offer.kind, Kind::Files | Kind::Shot) && offer.can_copy;
        let current = app.peer.as_ref().and_then(|p| p.connection());
        if self.geometry.connection.is_none() {
            self.geometry.connection = current;
        }
        let ticket = if can_send
            && current.is_some()
            && self.recipient == current
            && self.geometry.connection == current
        {
            self.session
        } else {
            0
        };
        let phone = header && ticket > 0 && self.geometry.target(ticket, x, y, w);
        let col = self
            .centers
            .iter()
            .min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs()))
            .map_or(&self.column, |v| &v.0);
        let kind = match offer.kind {
            Kind::Files => "files",
            Kind::Text => "text",
            Kind::Image => "image",
            Kind::Shot => "screenshot",
        };
        self.notify_drag(
            c"dragHover",
            json!({"dragging":true,"dragKind":kind,"copyKey":offer.copy,
            "dragColumnId":col,"phoneTicket":ticket,"overPhone":phone,"overHeader":header,
            "edge":if x<22.{-1}else if x>w-22.{1}else{0}}),
        );
        if phone {
            Zone::Phone(self.device.clone(), current.unwrap())
        } else if header || col.is_empty() {
            Zone::Blocked
        } else {
            Zone::Column(self.device.clone(), col.clone(), offer.copy)
        }
    }
}
impl Island {
    #[cfg(test)]
    pub(in super::super) unsafe fn fixture_shortcut(
        &mut self,
        app: &App,
        child: HWND,
        folder: PathBuf,
    ) {
        let offer = Offer {
            kind: Kind::Files,
            copy: false,
            can_copy: true,
            x: 0,
            y: 0,
        };
        let zone = self.destination(child, app, offer);
        assert!(matches!(zone, Zone::Shortcut(_)));
        assert!(self.consume(zone, DropData::Files(vec![folder], true), app));
        self.dragging.hover = None;
        self.board
            .as_ref()
            .unwrap()
            .notify_drag(c"placeHover", Value::Bool(false));
    }
    fn source_registration(&self, w: HWND) -> Option<&Registration> {
        self.face
            .as_ref()
            .and_then(|v| v.drops.as_ref())
            .filter(|d| d.matches(w))
            .or_else(|| self.board.as_ref()?.drops.as_ref().filter(|d| d.matches(w)))
    }
    unsafe fn destination(&mut self, w: HWND, app: &App, offer: Offer) -> Zone {
        if let Some(b) = self.board.as_ref().filter(|v| v.dialog.is_some()) {
            let zone = if w == b.child
                && !app.switching
                && app.loaded
                && b.device == app.book.current
                && !b.receiving
                && b.placing.is_none()
                && b.pending.is_none()
                && offer.kind == Kind::Files
                && offer.can_copy
            {
                Zone::Shortcut(b.session)
            } else {
                Zone::Blocked
            };
            if self
                .dragging
                .hover
                .as_ref()
                .is_none_or(|(_, _, z)| *z != zone)
            {
                b.notify_drag(c"placeHover", json!(zone != Zone::Blocked));
            }
            self.dragging.hover = Some((w, offer, zone.clone()));
            return zone;
        }
        if app.switching
            || !app.loaded
            || self.recording.is_some()
            || self.dragging.pending.is_some()
            || self
                .board
                .as_ref()
                .is_some_and(|b| b.modal || b.receiving || b.importing.is_some())
        {
            return Zone::Blocked;
        }
        let zone = if self.face.as_ref().is_some_and(|v| v.w == w)
            && inside(
                self.anchor,
                POINT {
                    x: offer.x,
                    y: offer.y,
                },
            ) {
            Zone::Column(app.book.current.clone(), String::new(), offer.copy)
        } else if let Some(b) = self.board.as_mut().filter(|b| b.child == w) {
            b.over(app, offer)
        } else {
            return Zone::Blocked;
        };
        if self
            .dragging
            .hover
            .as_ref()
            .is_none_or(|(from, old, prior)| {
                *from != w || old.hint() != offer.hint() || prior != &zone
            })
        {
            self.dirty = true;
            self.animation.folded = false;
            self.animation.to(Panel::Shelf, millis());
        }
        self.dragging.hover = Some((w, offer, zone.clone()));
        zone
    }
    unsafe fn consume(&mut self, zone: Zone, data: DropData, app: &App) -> bool {
        if self.dragging.pending.is_some() || app.switching {
            return false;
        }
        match zone {
            Zone::Blocked => false,
            Zone::Shortcut(session) => {
                let Some(b) = self.board.as_mut().filter(|b| {
                    b.session == session
                        && b.dialog.is_some()
                        && b.placing.is_none()
                        && b.device == app.book.current
                }) else {
                    return false;
                };
                let DropData::Files(paths, true) = data else {
                    return false;
                };
                b.pin_drop(app, paths)
            }
            Zone::Column(..) => {
                self.dragging.pending = Some((zone, data));
                if let Some(b) = self.board.as_mut() {
                    self.dragging.deliver(b, app);
                }
                true
            }
            Zone::Phone(ref id, connection) => {
                if *id != app.book.current
                    || app.peer.as_ref().and_then(|p| p.connection()) != Some(connection)
                {
                    return false;
                }
                let Some(h) = app.transfers.as_ref() else {
                    return false;
                };
                let result = match data {
                    DropData::Files(paths, true) => h.enqueue(paths),
                    DropData::Png(png) => h.enqueue_png(png),
                    _ => return false,
                };
                if let Err(message) = result {
                    if let Some(b) = &self.board {
                        b.feedback(message, true);
                    }
                    false
                } else {
                    self.dragging.finish();
                    true
                }
            }
        }
    }
}

struct PinMove {
    window: HWND,
    start: (i32, i32),
    device: String,
    target: Option<Zone>,
}
impl PinMove {
    fn accepts(&self, current: &Zone, at: (i32, i32)) -> bool {
        // Escape in a Windows move loop puts the window back at its
        // starting point, even when the cursor remains over a column.
        at != self.start
            && self.target.as_ref() == Some(current)
            && matches!(current,Zone::Column(device,_,true) if device==&self.device)
    }
}
impl Island {
    unsafe fn clear_hover(&mut self) {
        if self.dragging.hover.take().is_none() {
            return;
        }
        self.dirty = true;
        if let Some(b) = &mut self.board {
            b.geometry.connection = None;
            b.geometry.phone = None;
            if b.dialog.is_some() {
                b.notify_drag(c"placeHover", Value::Bool(false));
            } else {
                b.notify_drag(c"dragHover", Value::Null);
            }
        }
    }
    unsafe fn pin_destination(&mut self, app: &App, p: POINT) -> Zone {
        if self.press.is_some()
            || self
                .board
                .as_ref()
                .is_some_and(|b| b.dialog.is_some() || b.task && b.hold_panel())
        {
            return Zone::Blocked;
        }
        let strip = inside(self.anchor, p)
            && self
                .layout
                .hit(p.x - self.anchor[0], p.y - self.anchor[1], &self.track)
                == Hit::Shelf;
        let target = if strip {
            self.face.as_ref().map(|v| v.w)
        } else {
            self.board
                .as_ref()
                .filter(|b| !b.task && inside(self.revealed, p))
                .map(|b| b.child)
        };
        let Some(w) = target.filter(|&w| IsWindowVisible(w) != 0) else {
            return Zone::Blocked;
        };
        // Only a local shelf column may receive a moved pin. In particular
        // crossing the phone button never sends anything.
        self.destination(
            w,
            app,
            Offer {
                kind: Kind::Image,
                copy: true,
                can_copy: false,
                x: p.x,
                y: p.y,
            },
        )
    }
}
impl Host {
    pub(in super::super::super) unsafe fn move_pin_to_shelf(&self, w: HWND, msg: u32) {
        let mut p: POINT = zeroed();
        let active = matches!(msg, WM_ENTERSIZEMOVE | WM_MOVING | WM_EXITSIZEMOVE)
            && GetForegroundWindow() == w
            && GetKeyState(VK_ESCAPE as i32) >= 0
            && (msg != WM_ENTERSIZEMOVE || GetKeyState(VK_LBUTTON as i32) < 0)
            && GetCursorPos(&mut p) != 0;
        self.pin_move_at(w, msg, active.then_some(p));
    }
    unsafe fn pin_move_at(&self, w: HWND, msg: u32, point: Option<POINT>) {
        let Ok(mut island) = self.island.try_borrow_mut() else {
            return;
        };
        if msg == WM_ENTERSIZEMOVE {
            let Ok(app) = self.app.try_borrow() else {
                return;
            };
            let mut rc: RECT = zeroed();
            if !self.locked.get()
                && app.loaded
                && !app.switching
                && !self.screen.active()
                && point.is_some()
                && island.dragging.hover.is_none()
                && GetWindowRect(w, &mut rc) != 0
            {
                island.dragging.pin = Some(PinMove {
                    window: w,
                    start: (rc.left, rc.top),
                    device: app.book.current.clone(),
                    target: None,
                });
            }
            return;
        }
        if !island.dragging.pin.as_ref().is_some_and(|v| v.window == w) {
            return;
        }
        let mut drag = island.dragging.pin.take().unwrap();
        let app = self.app.try_borrow().ok();
        let current = app.as_ref().filter(|app| {
            point.is_some()
                && !self.locked.get()
                && !self.screen.active()
                && !app.switching
                && app.loaded
                && app.book.current == drag.device
        });
        let zone = current
            .zip(point)
            .map_or(Zone::Blocked, |(app, p)| island.pin_destination(app, p));
        let changed = drag.target.as_ref() != Some(&zone) || msg != WM_MOVING;
        let was_over = drag.target.as_ref().is_some_and(|v| *v != Zone::Blocked);
        let mut restore = None;
        let mut failed = false;
        if msg == WM_EXITSIZEMOVE {
            let mut rc: RECT = zeroed();
            if let Some(a) = current.filter(|_| {
                GetWindowRect(w, &mut rc) != 0 && drag.accepts(&zone, (rc.left, rc.top))
            }) {
                if self
                    .pin_for_shelf(w)
                    .is_some_and(|png| island.consume(zone.clone(), DropData::Png(png), a))
                {
                    restore = Some(drag.start);
                } else {
                    failed = true;
                }
            }
        }
        if msg != WM_MOVING || zone == Zone::Blocked {
            island.clear_hover();
        }
        if msg == WM_MOVING && current.is_some() {
            drag.target = Some(zone);
            island.dragging.pin = Some(drag);
        }
        if changed && island.dirty && (island.dragging.hover.is_some() || was_over) {
            SetTimer(self.hwnd, STEP, 1, None);
        }
        drop(island);
        drop(app);
        if let Some((x, y)) = restore {
            SetWindowPos(
                w,
                null_mut(),
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        } else if failed {
            self.pin_hint(w, "贴图未收纳，请重试。", true);
        }
    }
    pub(in super::super::super) unsafe fn island_drag(&self, w: HWND) {
        let Ok(mut state) = self.island.try_borrow_mut() else {
            return;
        };
        let Some(event) = state.source_registration(w).and_then(Registration::receive) else {
            return;
        };
        let Ok(app) = self.app.try_borrow() else {
            return;
        };
        if self.locked.get() {
            return;
        }
        let response = match event {
            Event::Leave => {
                if state
                    .dragging
                    .hover
                    .as_ref()
                    .is_some_and(|(from, ..)| *from == w)
                {
                    state.clear_hover();
                }
                Zone::Blocked
            }
            Event::Over(offer) => state.destination(w, &app, offer),
            Event::Commit(offer, prior, data) => {
                let current = state.destination(w, &app, offer);
                if prior == current && state.consume(prior, data, &app) {
                    current
                } else {
                    Zone::Blocked
                }
            }
        };
        if let Some(port) = state.source_registration(w) {
            port.accept(response);
        }
        if state.dirty {
            SetTimer(self.hwnd, STEP, 1, None);
        }
    }
}
#[test]
#[ignore = "uses a temporary private desktop, an isolated shelf and synthetic pixels"]
fn native_pin_to_shelf_keeps_focus_and_returns_the_pin_to_its_origin() {
    use crate::workspace::desktop::window::tests::receipt;
    use windows_sys::Win32::System::{StationsAndDesktops::*, Threading::GetCurrentThreadId};
    let name = format!("Mori-PinDrop-{}", draft::id().unwrap());
    let base = std::env::temp_dir().join(&name);
    unsafe {
        let old = GetThreadDesktop(GetCurrentThreadId());
        let desktop = CreateDesktopW(wide(&name).as_ptr(), null(), null(), 0, GENERIC_ALL, null());
        assert!(!desktop.is_null() && SetThreadDesktop(desktop) != 0);
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(base.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            let device = host.app.borrow().book.current.clone();
            let area = [100, 100, 674, 360];
            let mut board = Board::create(host.hwnd, false, device.clone(), area).unwrap();
            board.submit(&host.app.borrow(), 0, "bootstrap", Value::Null, vec![]);
            host.island.borrow_mut().board = Some(board);
            receipt(host);
            {
                let mut island = host.island.borrow_mut();
                island.revealed = area;
                island.board.as_mut().unwrap().place(area);
            }
            let before = GetActiveWindow();
            let bytes =
                history::encode(crate::todo::picture::Pixels(24, 24, vec![255; 24 * 24 * 4]))
                    .unwrap();
            let w = host.fixture_pin(bytes);
            let png = host.pin_for_shelf(w).unwrap();
            assert_eq!(GetActiveWindow(), before);
            assert!(Arc::ptr_eq(&host.pin_for_shelf(w).unwrap(), &png));
            let mut rc: RECT = zeroed();
            assert_ne!(GetWindowRect(w, &mut rc), 0);
            let pt = Some(POINT { x: 210, y: 245 });
            host.pin_move_at(w, WM_ENTERSIZEMOVE, pt);
            SetWindowPos(
                w,
                null_mut(),
                200,
                230,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
            );
            host.pin_move_at(w, WM_MOVING, pt);
            assert!(host.island.borrow().dragging.engaged());
            host.pin_move_at(w, WM_EXITSIZEMOVE, pt);
            receipt(host);
            let mut after: RECT = zeroed();
            assert_ne!(GetWindowRect(w, &mut after), 0);
            assert_eq!((after.left, after.top), (rc.left, rc.top));
            let state = host.island.borrow();
            assert!(!state.dragging.engaged());
            assert!(state
                .upload_hint
                .as_ref()
                .is_some_and(|(owner, id, _)| *owner == device && !id.is_empty()));
            drop(state);
            DestroyWindow(w);
        }
        CoUninitialize();
        SetThreadDesktop(old);
        CloseDesktop(desktop);
    }
    std::fs::remove_dir_all(base).unwrap();
}
#[test]
fn pin_drop_requires_the_same_shelf_and_a_completed_move() {
    let target = Zone::Column("local".into(), "合同".into(), true);
    let drag = PinMove {
        window: null_mut(),
        start: (-44, 55),
        device: "local".into(),
        target: Some(target.clone()),
    };
    assert!(drag.accepts(&target, (420, 350)));
    assert!(!drag.accepts(&target, drag.start));
    for wrong in [
        Zone::Blocked,
        Zone::Phone("local".into(), 1),
        Zone::Shortcut(1),
        Zone::Column("other".into(), "合同".into(), true),
        Zone::Column("local".into(), "照片".into(), true),
    ] {
        assert!(!drag.accepts(&wrong, (420, 350)));
    }
}
#[test]
fn phone_header_is_not_a_file_column_and_tracks_live_geometry() {
    let mut g = Geometry::default();
    g.measure(&json!({"headerBottom":53,"phoneTicket":37,"phoneArea":[368,8,457,40,500]}));
    assert!(g.target(37, 412., 19., 500.));
    assert!(!g.target(38, 412., 19., 500.) && !g.target(37, 412., 19., 440.));
    g.measure(&json!({"headerBottom":53,"phoneTicket":37,"phoneArea":[368,8,457,70,500]}));
    assert!(!g.target(37, 412., 19., 500.));
}
