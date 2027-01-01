//! Parent for the native shelf/todo child windows. Only the controller
//! receives file paths. Client requests use the current model's opaque IDs.
mod incoming;
mod previews;
#[cfg(test)]
mod task_preview;
pub(in super::super) mod virtual_file;
use super::*;
use crate::{codec, data::text, shelf::native as shelf, todo};
pub(super) use incoming::{DragState, MovedItems};
use serde_json::{json, Value};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc,
};
use store::island::{Answer, Call, Effect};
const REQUESTS: u32 = WM_APP + 0x548;
const ADD_PLACES: u64 = u64::MAX - 169;
const INBOX_DELTA: u64 = u64::MAX - 170;
type Sources = (usize, usize);
fn source_versions(a: &App) -> Sources {
    (
        a.transfers.as_ref().map_or(0, |hub| hub.inbox_generation()),
        a.recent_saves.generation(),
    )
}
#[derive(Default)]
struct ArrivalWatch {
    shown: Sources,
    requested: Sources,
    after: u64,
    misses: u8,
}
impl ArrivalWatch {
    fn begin(&mut self, current: Sources, now: u64, initial: bool) {
        if initial || self.requested != current {
            self.misses = 0;
        }
        self.requested = current;
        // Initial rows aren't eligible for a delta until the backing
        // catalog has finished loading. Later work commits on presentation.
        if initial {
            self.shown = current
        }
        self.after = now.saturating_add(750)
    }
    fn due(&self, current: Sources, now: u64, partial: bool) -> bool {
        now >= self.after
            && (partial || current != self.shown)
            && (self.misses < 3 || current != self.requested)
    }
    fn complete(&mut self, now: u64, success: bool) {
        if success {
            self.shown = self.requested;
            self.misses = 0;
        } else {
            self.misses = self.misses.saturating_add(1);
            self.after = now.saturating_add(750 * self.misses as u64);
        }
    }
}
pub const PUMP: u32 = WM_APP + 0x789;
pub const DROP: u32 = WM_APP + 0x78a;
static NEXT: AtomicU64 = AtomicU64::new(1);
unsafe extern "system" fn events(w: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    let owner = GetWindowLongPtrW(w, GWLP_USERDATA) as HWND;
    if !owner.is_null() {
        match msg {
            WM_MOUSEACTIVATE if GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE != 0 => {
                return MA_NOACTIVATE as isize
            }
            REQUESTS | WM_CLOSE => {
                PostMessageW(owner, PUMP, w as usize, (msg == WM_CLOSE) as isize);
                return 0;
            }
            WM_DPICHANGED => {
                // Position is owned by the island. Rebuild only the dependent
                // texture/clip once the native controls see their new DPI.
                PostMessageW(owner, PUMP, w as usize, 3);
            }
            WM_ACTIVATE if wp as u16 == WA_INACTIVE as u16 => {
                // Never call into the child during a focus transfer.
                PostMessageW(owner, PUMP, w as usize, 2);
            }
            WM_DROPFILES => return SendMessageW(owner, DROP, wp, w as isize),
            WM_ERASEBKGND => return 1,
            WM_NCDESTROY => {
                SetWindowLongPtrW(w, GWLP_USERDATA, 0);
            }
            _ => {}
        }
    }
    DefWindowProcW(w, msg, wp, lp)
}
pub(super) struct Board {
    w: HWND,
    child: HWND,
    task: bool,
    session: u64,
    alive: Arc<AtomicBool>,
    device: String,
    revision: i64,
    observed: u64,
    recipient: Option<u64>,
    refresh: bool,
    stamp: String,
    limit: usize,
    modal: bool,
    pinned: bool,
    receiving: bool,
    last: [i32; 4],
    prepared: (i32, i32),
    // The compositor already holds the full image under this child.
    // Keep only its geometry here, never another copy of its pixels.
    backing: Option<([i32; 4], [i32; 4], u32)>,
    clip_key: Option<(i32, i32, i32, u32, bool)>,
    needs_paint: bool,
    background_size: Option<(u32, u32)>,
    pub(super) preferred: (i32, i32),
    column: String,
    centers: Vec<(String, f64)>,
    drops: Option<drop_target::Registration>,
    geometry: incoming::Geometry,
    importing: Option<u64>,
    restoring: Option<u64>,
    copying: Option<(u64, clip::Write)>,
    previews: previews::Previews,
    pub(super) dialog: Option<dialog::Dialog>,
    pending: Option<dialog::Pending>,
    choice: Option<dialog::Choice>,
    catalog: store::island::recent::Catalog,
    arrivals: ArrivalWatch,
    file_type: dialog::FileType,
    folder_drag: Option<(usize, u64)>,
    next_catalog: Option<store::island::recent::Catalog>,
    incoming_rows: Option<Value>,
    places: Option<store::island::recent::Places>,
    placing: Option<u64>,
    job: Option<(String, Arc<AtomicBool>)>,
    target: Option<link::Target>,
}
impl Drop for Board {
    fn drop(&mut self) {
        unsafe {
            self.alive.store(false, Ordering::Release);
            self.drops.take();
            if self.task {
                todo::mori_todo_destroy(self.child)
            } else {
                shelf::mori_shelf_destroy(self.child)
            }
            SetWindowLongPtrW(self.w, GWLP_USERDATA, 0);
            DestroyWindow(self.w);
        }
    }
}
impl Board {
    pub(super) fn panel(&self) -> Panel {
        if self.task {
            Panel::Todo
        } else {
            Panel::Shelf
        }
    }
    pub(super) unsafe fn contains(&self, target: HWND) -> bool {
        self.pinned
            || self.modal
            || self.receiving
            || GetAncestor(target, GA_ROOT) == self.w
            || GetForegroundWindow() == self.w && !self.task && shelf::navigating(self.child)
    }
    pub(super) unsafe fn reading(&self, target: HWND) -> bool {
        self.dialog.is_none() && !target.is_null() && GetAncestor(target, GA_ROOT) == self.w
    }
    pub(super) unsafe fn can_dismiss_outside(&mut self) -> bool {
        if self.dialog.is_none()
            && !self.task
            && self.modal
            && !self.receiving
            && !self.capturing()
            && shelf::close_passive_menu(self.child)
        {
            self.modal = false;
        }
        self.dialog.is_none()
            && !self.pinned
            && !self.holds_input()
            && !(self.task && todo::engaged(self.child, false))
            && !self.capturing()
    }
    unsafe fn capturing(&self) -> bool {
        let capture = GetCapture();
        !capture.is_null() && (capture == self.w || IsChild(self.w, capture) != 0)
    }
    pub(super) unsafe fn hold_panel(&self) -> bool {
        self.holds_input()
            || self.pinned
            || self.capturing()
            || self.task && todo::engaged(self.child, GetForegroundWindow() == self.w)
    }
    unsafe fn create(owner: HWND, task: bool, device: String, b: [i32; 4]) -> Option<Self> {
        let class = wide("Mori.Island.Workspace");
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            hInstance: instance,
            lpfnWndProc: Some(events),
            lpszClassName: class.as_ptr(),
            ..zeroed()
        };
        if RegisterClassExW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return None;
        }
        let w = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            class.as_ptr(),
            wide(if task { "待办" } else { "收纳盒" }).as_ptr(),
            WS_POPUP | WS_CLIPCHILDREN,
            b[0],
            b[1],
            b[2] - b[0],
            b[3] - b[1],
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        if w.is_null() {
            return None;
        }
        SetWindowLongPtrW(w, GWLP_USERDATA, owner as isize);
        let child = if task {
            todo::mori_todo_create(w)
        } else {
            shelf::mori_shelf_create(w)
        };
        if child.is_null() {
            DestroyWindow(w);
            return None;
        }
        let drops = if task {
            None
        } else {
            drop_target::Registration::new(child, owner)
        };
        if !task && drops.is_none() {
            windows_sys::Win32::UI::Shell::DragAcceptFiles(w, 1);
        }
        Some(Self {
            w,
            child,
            task,
            device,
            session: NEXT.fetch_add(1, Ordering::Relaxed),
            alive: Arc::new(AtomicBool::new(true)),
            revision: 0,
            observed: 0,
            recipient: None,
            refresh: false,
            stamp: String::new(),
            limit: if task { 60 } else { 30 },
            modal: false,
            pinned: false,
            receiving: false,
            last: [0; 4],
            prepared: (0, 0),
            backing: None,
            clip_key: None,
            needs_paint: true,
            background_size: None,
            preferred: if task {
                (456, 434)
            } else {
                (574, Panel::Shelf.height())
            },
            column: String::new(),
            centers: vec![],
            geometry: Default::default(),
            importing: None,
            restoring: None,
            copying: None,
            previews: Default::default(),
            drops,
            dialog: None,
            pending: None,
            choice: None,
            job: None,
            target: None,
            catalog: Default::default(),
            arrivals: Default::default(),
            file_type: Default::default(),
            folder_drag: None,
            next_catalog: None,
            incoming_rows: None,
            places: None,
            placing: None,
        })
    }
    fn measure(&mut self, args: &Value) {
        if args["revision"]
            .as_i64()
            .is_some_and(|v| v != self.revision)
        {
            return;
        }
        let height = args["height"]
            .as_i64()
            .unwrap_or(self.preferred.1 as i64)
            .clamp(132, 610) as i32;
        let width = args["width"]
            .as_i64()
            .unwrap_or(self.preferred.0 as i64)
            .clamp(320, 952) as i32;
        self.preferred = (width, height)
    }
    fn columns(&mut self, args: &Value) {
        if args["revision"] != self.revision {
            return;
        }
        self.geometry.measure(args);
        self.centers = args["centers"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| Some((k.clone(), v.as_f64()?)))
            .collect()
    }
    pub(super) fn holds_input(&self) -> bool {
        self.modal || self.receiving || self.importing.is_some() || self.restoring.is_some()
    }
    pub(super) unsafe fn background(
        &mut self,
        image: Option<&mori_island::panel::Image<'_>>,
        changed: bool,
    ) {
        let size = image.map(|i| (i.width, i.height));
        if self.background_size == size && (!changed || size.is_none()) {
            return;
        }
        let raw = image.map(|i| i.borrowed_frame());
        let frame = raw.as_ref().map_or(std::ptr::null(), |v| v as *const _);
        let ok = if self.task {
            todo::mori_todo_background(self.child, frame)
        } else {
            shelf::mori_shelf_background(self.child, frame)
        };
        self.background_size = if ok { size } else { None };
        self.needs_paint = true;
    }
    // Size the hidden child as soon as its preferred bounds arrive. Resizing
    // replaces its render target, so it must precede any background upload.
    pub(super) unsafe fn resize(&mut self, w: i32, h: i32) {
        if self.prepared != (w, h) {
            SetWindowPos(self.child, HWND_TOP, 0, 0, w, h, SWP_NOACTIVATE);
            self.prepared = (w, h);
            self.background_size = None;
            self.needs_paint = true;
            self.needs_paint = true;
        }
    }
    unsafe fn prepare(&mut self, w: i32, h: i32) {
        self.resize(w, h);
        if self.needs_paint {
            SendMessageW(self.child, WM_PAINT, 0, 0);
            self.needs_paint = false;
        }
    }
    fn measure_task(&mut self) {
        if self.task {
            if let Some(h) = todo::preferred_height(self.child, self.revision) {
                self.preferred.1 = h.clamp(132, 610);
            }
        }
    }
    pub(super) fn visible_height(&self) -> Option<f32> {
        if !self.ready() {
            return None;
        }
        let now = std::time::Instant::now();
        if self.task {
            todo::visible_height(self.child, self.revision, now)
        } else {
            shelf::visible_height(self.child, self.revision, now)
        }
    }
    pub(super) fn backed(&self, anchor: [i32; 4], area: [i32; 4], dpi: u32) -> bool {
        self.backing == Some((anchor, area, dpi))
    }
    // Win32 regions clip in whole pixels. Expose only the fully opaque
    // rows of the same contour used by the animation. The layered backing
    // stays visible at the fractional edge after the child becomes interactive.
    pub(super) unsafe fn presented(
        &mut self,
        anchor: [i32; 4],
        area: [i32; 4],
        dpi: u32,
        view: &View,
        frame: [i32; 4],
    ) {
        let key = (
            area[2] - area[0],
            area[3] - area[1],
            anchor[3] - anchor[1],
            dpi,
            area[3] <= anchor[1],
        );
        if self.clip_key != Some(key) {
            let bands = view.board_bands(frame);
            if !bands.is_empty() {
                let mask = CreateRectRgn(0, 0, 0, 0);
                if !mask.is_null() {
                    let valid = bands.iter().all(|&[left, top, right, bottom]| {
                        let part = CreateRectRgn(left, top, right, bottom);
                        if part.is_null() {
                            return false;
                        }
                        let ok = CombineRgn(mask, mask, part, RGN_OR) != 0;
                        DeleteObject(part);
                        ok
                    });
                    if valid && SetWindowRgn(self.w, mask, 0) != 0 {
                        self.clip_key = Some(key);
                    } else {
                        DeleteObject(mask);
                    }
                }
            }
            if self.clip_key != Some(key) {
                self.clip_key = None;
                crate::chrome::popup_corners(self.w, key.0, key.1, (32 * dpi / 96) as i32);
            }
        }
        self.backing = Some((anchor, area, dpi));
    }
    pub(super) fn ready(&self) -> bool {
        self.revision > 0 && self.dialog.is_none()
    }
    pub(super) unsafe fn covers(&self, area: [i32; 4]) -> bool {
        self.last == area && IsWindowVisible(self.w) != 0
    }
    pub(super) unsafe fn preview(&mut self, area: [i32; 4], dc: HDC) -> bool {
        if self.revision == 0 || self.dialog.is_some() {
            return false;
        }
        self.prepare(area[2] - area[0], area[3] - area[1]);
        SendMessageW(self.child, WM_PRINTCLIENT, dc as usize, PRF_CLIENT as isize) != 0
    }
    unsafe fn hide(&mut self) {
        self.backing = None;
        if self.last != [0; 4] {
            ShowWindow(self.w, SW_HIDE);
            self.last = [0; 4];
        }
    }
    unsafe fn place(&mut self, b: [i32; 4]) {
        if self.receiving && self.dialog.is_some() {
            return;
        }
        if self.revision == 0 || self.covers(b) {
            return;
        }
        let (w, h) = (b[2] - b[0], b[3] - b[1]);
        if self.dialog.is_some() {
            crate::chrome::popup_corners(self.w, w, h, (GetDpiForWindow(self.w) * 32 / 96) as i32);
        }
        self.prepare(w, h);
        if SetWindowPos(
            self.w,
            HWND_TOPMOST,
            b[0],
            b[1],
            w,
            h,
            SWP_SHOWWINDOW | SWP_NOACTIVATE,
        ) != 0
        {
            // The layered backing still carries the same pixels. Finish the
            // child's first invalid region synchronously before retiring it.
            UpdateWindow(self.child);
            self.last = b;
        }
    }
    unsafe fn next(&self) -> Option<(u64, Value)> {
        let (id, bytes, len) = if self.task {
            let mut p = zeroed();
            if !todo::mori_todo_poll(self.child, &mut p) {
                return None;
            }
            (p.serial, p.bytes, p.size)
        } else {
            let mut p = zeroed();
            if !shelf::mori_shelf_poll(self.child, &mut p) {
                return None;
            }
            (p.serial, p.bytes, p.size)
        };
        if bytes.is_null() || len > 8 << 20 {
            return None;
        }
        Some((id, codec::decode(std::slice::from_raw_parts(bytes, len))?))
    }
    unsafe fn reply(&self, id: u64, ok: bool, v: &Value) {
        if id == 0 {
            return;
        }
        let bytes = codec::encode(v);
        if self.task {
            todo::mori_todo_reply(self.child, id, ok, bytes.as_ptr(), bytes.len())
        } else {
            shelf::mori_shelf_reply(self.child, id, ok, bytes.as_ptr(), bytes.len())
        }
    }
    unsafe fn frame(&mut self, mut v: Value) {
        self.needs_paint = true;
        if !self.task {
            self.recipient = text(&v, "phoneId").parse::<u64>().ok().filter(|v| *v != 0);
            v["pinned"] = json!(self.pinned);
            v["standalone"] = json!(true);
            if let Some(dialog) = self.dialog {
                v["dialogMode"] = json!(dialog.mode)
            }
            self.column = text(&v, "activeColumnId").to_string();
            if self.column.is_empty() {
                self.column = text(&v["columns"][0], "id").into()
            }
        }
        let bytes = codec::encode(&v);
        if self.task {
            todo::mori_todo_notify(self.child, c"state".as_ptr(), bytes.as_ptr(), bytes.len())
        } else {
            shelf::mori_shelf_notify(self.child, c"state".as_ptr(), bytes.as_ptr(), bytes.len());
            if let Some(size) = shelf::preferred_size(self.child, self.revision) {
                self.preferred = size;
            }
        }
    }
    fn revision_of(&self, a: &App) -> u64 {
        if self.task {
            a.deck_revision
        } else if self.dialog.is_some() {
            0
        } else {
            a.peer
                .as_ref()
                .and_then(|p| p.connection())
                .unwrap_or_default()
        }
    }
    unsafe fn update_if_needed(&mut self, a: &App) {
        if self.revision == 0
            || self.importing.is_some()
            || self.restoring.is_some()
            || self.receiving
            || self.pending.is_some()
        {
            return;
        }
        // Reuse the existing dialog update. Never move a file under a
        // mouse-down, drag, modal picker or outstanding selection request.
        if self.dialog.is_some()
            && self.placing.is_none()
            && self.choice.is_none()
            && !self.capturing()
        {
            if let Some(types) = self.dialog.and_then(|d| self.file_type.update(d)) {
                self.notify_drag(c"fileTypes", json!(types));
            }
            if let (Some(value), Some(catalog)) =
                (self.incoming_rows.take(), self.next_catalog.as_ref())
            {
                self.arrivals.complete(
                    millis(),
                    catalog
                        .get()
                        .is_some_and(|v| v.as_ref().is_ok_and(|r| !r.inbox_pending)),
                );
                self.catalog = catalog.clone();
                self.next_catalog = None;
                self.notify_drag(c"recentArrival", value);
            }
            if self.next_catalog.is_none()
                && self.catalog.get().is_some_and(|v| {
                    v.as_ref().is_ok_and(|r| {
                        self.arrivals
                            .due(source_versions(a), millis(), r.inbox_pending)
                    })
                })
            {
                self.submit(a, INBOX_DELTA, "recentList", Value::Null, vec![]);
            }
        }
        if self.refresh || self.observed != self.revision_of(a) {
            self.submit(a, 0, "refresh", Value::Null, vec![]);
        }
    }
    unsafe fn pin_drop(&mut self, a: &App, paths: Vec<PathBuf>) -> bool {
        if self.placing.is_none()
            && self.dialog.is_some()
            && !paths.is_empty()
            && !a.switching
            && a.book.current == self.device
        {
            self.submit(a, ADD_PLACES, "pickerPlaces", json!({"op":"add"}), paths);
            return self.placing == Some(ADD_PLACES);
        }
        false
    }
    unsafe fn submit(
        &mut self,
        a: &App,
        serial: u64,
        method: &str,
        args: Value,
        imported: Vec<PathBuf>,
    ) {
        if a.switching || a.book.current != self.device {
            return;
        }
        if method == "action" && args["action"] == "more" {
            self.limit = (self.limit + if self.task { 60 } else { 30 }).min(500)
        }
        let (connection, phone) = if !self.task && self.dialog.is_none() {
            a.image_recipient().unwrap_or_default()
        } else {
            Default::default()
        };
        if matches!(method, "refresh" | "bootstrap") {
            self.observed = self.revision_of(a);
            self.refresh = false;
        }
        if method == "cancelFiles" {
            if let Some((_, running)) = self.job.as_ref().filter(|(id, _)| id == text(&args, "job"))
            {
                running.store(false, Ordering::Release);
            }
            return;
        }
        let running = if method == "processFiles" {
            let token = Arc::new(AtomicBool::new(true));
            if let Some((_, old)) = self
                .job
                .replace((text(&args, "job").to_owned(), token.clone()))
            {
                old.store(false, Ordering::Release);
            }
            Some(token)
        } else {
            None
        };
        let mut args = args;
        let mut prior_catalog = None;
        let catalog = if method == "recentList" {
            self.arrivals
                .begin(source_versions(a), millis(), serial != INBOX_DELTA);
            args = json!({"dialogMode":self.dialog.map_or("",|d|d.mode)});
            let next = store::island::recent::Catalog::default();
            if serial == INBOX_DELTA {
                prior_catalog = Some(self.catalog.clone());
                self.next_catalog = Some(next.clone());
            } else {
                self.incoming_rows = None;
                self.next_catalog = None;
                self.catalog = next.clone();
            }
            next
        } else {
            self.catalog.clone()
        };
        if method == "recentChoose" {
            args["parent"] = json!(self.dialog.is_some_and(|d| d.mode != "open"));
        }
        if method == "pickerPlaces" && self.placing.is_some() {
            self.reply(serial, false, &json!("正在更新文件夹"));
            return;
        }
        if method == "pickerPlaces" && self.dialog.is_none() {
            self.reply(serial, false, &json!("请在文件选择窗口中操作"));
            return;
        }
        if matches!(method, "chooseStored" | "recentChoose")
            || method == "pickerPlaces" && args["op"] == "visit"
        {
            let folder =
                method == "pickerPlaces" || args["folder"] == true || args["parent"] == true;
            let intent = self
                .dialog
                .filter(|_| self.choice.is_none() && self.pending.is_none())
                .and_then(|d| d.capture(serial, folder));
            if intent.is_none() {
                self.reply(serial, false, &json!("请在原窗口重新选择"));
                return;
            }
            self.choice = intent;
        }
        if method == "processFiles" && args["tool"] == "inspect" {
            self.target = a.peer.as_ref().and_then(|p| p.action_target());
        }
        // An explicit copy can finish after the cursor leaves the shelf.
        // Its source still has to match the same workspace and journal stamp.
        let copy = matches!(method, "copyFiles" | "copyContent");
        let alive = if copy {
            self.copying = Some((serial, clip::Write::begin()));
            Arc::new(AtomicBool::new(true))
        } else {
            self.alive.clone()
        };
        let call = Call {
            target: self.target.clone(),
            catalog,
            prior_catalog,
            saved: (method == "recentList" && self.dialog.is_some())
                .then(|| a.recent_saves.clone()),
            places: (method == "pickerPlaces" || method == "recentList" && self.dialog.is_some())
                .then(|| self.places.get_or_insert_with(Default::default).clone()),
            running,
            serial,
            revision: self.revision,
            limit: self.limit,
            method: method.into(),
            args,
            stamp: self.stamp.clone(),
            imported,
            phone,
            connection,
            ..Call::new(self.device.clone(), self.session, alive, self.task)
        };
        if !a.worker.send(Command::Deck(Box::new(call))) {
            if self.choice.as_ref().is_some_and(|c| c.serial == serial) {
                self.choice = None;
            }
            if copy {
                self.copying = None;
            }
            if serial == INBOX_DELTA {
                self.arrivals.complete(millis(), false);
                self.next_catalog = None;
                return;
            }
            if serial == ADD_PLACES {
                self.notify_drag(
                    c"feedback",
                    json!({"message":"请重新拖入文件夹","error":true}),
                );
            } else {
                self.reply(serial, false, &json!("操作繁忙，请重试。"))
            }
        } else if method == "pickerPlaces" {
            self.placing = Some(serial);
        } else if method == "restoreItem" {
            self.restoring = Some(serial);
        }
    }
}
impl Island {
    pub(super) fn retire_board(&mut self) {
        if let Some(board) = self.board.take() {
            if board.task && board.ready() {
                self.task_input
                    .suspend(board.child, board.session, &board.device);
            } else if let Some((serial, guard)) = board.copying.filter(|(_, g)| g.latest()) {
                self.folded_copy = Some((board.session, serial, guard));
            }
        }
    }
    fn folded_copy_for(&mut self, session: u64, serial: u64) -> Option<clip::Write> {
        let (s, id, guard) = self.folded_copy?;
        if (s, id) != (session, serial) {
            return None;
        }
        self.folded_copy = None;
        guard.latest().then_some(guard)
    }
    pub(in super::super) fn detach_phone(&mut self) {
        if self.board.as_ref().is_some_and(|b| b.task) {
            self.retire_board();
        }
        let input = std::mem::take(&mut self.task_input);
        self.close_board();
        self.task_input = input;
    }
    pub(in super::super) fn close_board(&mut self) {
        self.picker.clear_navigation();
        self.folded_copy = None;
        self.shelf_undo = None;
        self.task_input = Default::default();
        self.upload_hint = None;
        self.dragging = Default::default();
        if let Some(d) = self.board.as_ref().and_then(|b| b.dialog) {
            self.picker.dismiss(d)
        }
        self.board = None;
        // A device switch must retire every old pixel, including any
        // intermediate image used in the current panel transition.
        self.animation = Travel::default();
        self.popup = None;
        if let Some(view) = &mut self.view {
            view.clear_panel();
        }
        self.dirty = true
    }
    fn dismiss_board(&mut self) {
        if let Some(dialog) = self.board.as_ref().and_then(|b| b.dialog) {
            self.picker.dismiss(dialog);
            self.board = None;
        }
        self.animation.dismiss(millis());
        self.dirty = true;
    }
    unsafe fn sync_board(&mut self, owner: HWND, app: &App) {
        if app.switching || !app.loaded {
            self.picker.clear_navigation();
        }
        // Our nested system directory picker runs its own message loop.
        if self.board.as_ref().is_some_and(|b| {
            b.dialog.is_some() && b.receiving && !app.switching && b.device == app.book.current
        }) {
            return;
        }
        if app.loaded && !app.switching {
            if let Some(b) = self.board.as_mut().filter(|b| b.device == app.book.current) {
                if let Some(d) = b.dialog {
                    if d.hold_for_folder_drag(
                        &mut b.folder_drag,
                        millis(),
                        self.dragging.over_shortcut(b.session),
                    ) {
                        return;
                    }
                    // An accepted drop may finish after the user releases
                    // over an inactive picker. Retire the view, not its write.
                    if b.placing == Some(ADD_PLACES) && d.area().is_none() {
                        b.hide();
                        return;
                    }
                }
            }
            if app
                .transfers
                .as_ref()
                .is_some_and(|h| h.take_shelf_change())
            {
                self.shelf_items = true;
                self.dirty = true;
                if let Some(b) = self
                    .board
                    .as_mut()
                    .filter(|b| !b.task && b.device == app.book.current)
                {
                    b.refresh = true;
                }
            }
            let request_picker = self.hot == Hit::Shelf
                && self.animation.target == Panel::Shelf
                && !self.dragging.holds(millis());
            if let Some((dialog, area)) = self
                .picker
                .scan(request_picker)
                .and_then(|d| Some((d, d.area()?)))
            {
                if !self
                    .board
                    .as_ref()
                    .is_some_and(|b| b.dialog == Some(dialog) && b.device == app.book.current)
                {
                    self.retire_board();
                    let Some(mut b) = Board::create(owner, false, app.book.current.clone(), area)
                    else {
                        return;
                    };
                    SetWindowLongW(
                        b.w,
                        GWL_EXSTYLE,
                        GetWindowLongW(b.w, GWL_EXSTYLE) | WS_EX_NOACTIVATE as i32,
                    );
                    b.dialog = Some(dialog);
                    b.places = self.picker.resume(dialog, &b.device, millis());
                    b.submit(app, 0, "bootstrap", Value::Null, vec![]);
                    self.board = Some(b);
                }
                if let Some(b) = &mut self.board {
                    if b.pending.as_ref().is_some_and(|p| p.due <= millis()) {
                        let p = b.pending.take().unwrap();
                        match dialog.settle(&p) {
                            Ok(()) => b.reply(p.serial, true, &json!(true)),
                            Err(problem) => b.reply(p.serial, false, &json!(problem)),
                        }
                    }
                    b.update_if_needed(app);
                    b.place(area)
                }
                return;
            }
        }
        if let Some(b) = self.board.take_if(|b| b.dialog.is_some()) {
            if app.loaded && !app.switching && b.device == app.book.current && b.placing.is_none() {
                if let (Some(dialog), Some(places)) = (b.dialog, b.places.as_ref()) {
                    if let Some(nav) = places.trail(shelf::folder_positions(b.child)) {
                        self.picker
                            .keep_navigation(dialog, &b.device, nav, millis());
                    }
                }
            }
        }
        let p = self.animation.panel;
        let ready = matches!(p, Panel::Shelf | Panel::Todo)
            && (self.animation.target == p || self.board.is_some())
            && self.popup.is_some()
            && app.loaded
            && !app.switching;
        if !ready
            || self
                .board
                .as_ref()
                .is_some_and(|v| v.panel() != p || v.device != app.book.current)
        {
            if app.loaded
                && !app.switching
                && self
                    .board
                    .as_ref()
                    .is_none_or(|b| b.device == app.book.current)
            {
                self.retire_board();
            } else {
                if self.board.as_ref().is_some_and(|b| b.task) {
                    self.retire_board();
                } else {
                    self.board = None;
                }
                if !app.loaded {
                    self.task_input = Default::default();
                }
            }
        }
        if !ready {
            return;
        }
        if self.board.is_none() {
            let task = p == Panel::Todo;
            let Some(mut board) = Board::create(owner, task, app.book.current.clone(), self.area)
            else {
                self.close_board();
                return;
            };
            if !task {
                board.submit(app, 0, "bootstrap", Value::Null, vec![])
            }
            self.board = Some(board);
        }
        let presented = self
            .popup
            .as_ref()
            .is_some_and(|s| IsWindowVisible(s.w) != 0);
        if let Some(b) = &mut self.board {
            b.update_if_needed(app);
            if !b.task {
                self.dragging.deliver(b, app);
            }
            if presented
                && (b.backing.is_some_and(|(_, area, _)| area == self.area) || b.covers(self.area))
                && (self.animation.interactive(p)
                    || (self.animation.amount >= 1. && b.last != [0; 4]))
            {
                b.place(self.area)
            } else {
                b.hide()
            }
        }
    }
}
unsafe fn publish_shelf_copy(owner: HWND, guard: clip::Write, effect: Effect) -> bool {
    if !guard.current() {
        return false;
    }
    match effect {
        Effect::Picture(bytes, decoded) => {
            let bitmap = decoded.as_ref().and_then(clip::Bitmap::from_pixels);
            clip::publish_picture(owner, Some(&bytes), bitmap, Some(guard)).is_ok()
        }
        Effect::Text(s) => clip::publish(owner, &s, false, || guard.current()),
        Effect::Copy(paths) => clip::copy_paths(owner, &paths, Some(guard.sequence)),
        _ => false,
    }
}
impl Host {
    pub(in super::super) unsafe fn boards(&self) {
        if self.locked.get() {
            return;
        }
        let Ok(mut state) = self.island.try_borrow_mut() else {
            return;
        };
        state.sync_board(self.hwnd, &self.app.borrow());
    }
    pub(in super::super) unsafe fn board_drop(&self, w: HWND, handle: usize) {
        let mut point = zeroed();
        windows_sys::Win32::UI::Shell::DragQueryPoint(handle as _, &mut point);
        let paths = paths_from_drop(handle as _);
        windows_sys::Win32::UI::Shell::DragFinish(handle as _);
        if paths.is_empty() || self.locked.get() {
            return;
        }
        let mut state = self.island.borrow_mut();
        let Some(b) = state.board.as_mut().filter(|v| v.w == w && !v.task) else {
            return;
        };
        if b.dialog.is_some() {
            b.pin_drop(&self.app.borrow(), paths);
            return;
        }
        let x = point.x as f64 * 96. / GetDpiForWindow(w).max(96) as f64;
        let id = b
            .centers
            .iter()
            .min_by(|a, b| (a.1 - x).abs().total_cmp(&(b.1 - x).abs()))
            .map_or(&b.column, |v| &v.0);
        b.submit(&self.app.borrow(), 0, "drop", json!({"columnId":id}), paths)
    }
    pub(in super::super) fn board_picture_ready(&self, id: &str) {
        if self.locked.get() {
            return;
        }
        if let Ok(state) = self.island.try_borrow() {
            if let Some(b) = state
                .board
                .as_ref()
                .filter(|b| b.task && b.device == self.app.borrow().book.current)
            {
                todo::picture_available(b.child, id);
            }
        }
    }
    pub(in super::super) unsafe fn board_scale_changed(&self, w: HWND) {
        if let Ok(mut state) = self.island.try_borrow_mut() {
            if let Some(board) = state.board.as_mut().filter(|b| b.w == w) {
                board.background_size = None;
                board.needs_paint = true;
                board.backing = None;
                board.clip_key = None;
                state.dirty = true;
                SetTimer(self.hwnd, STEP, 1, None);
            }
        }
    }
    pub(in super::super) unsafe fn board_deactivated(&self, w: HWND) {
        if w == GetForegroundWindow() {
            return;
        }
        if let Ok(state) = self.island.try_borrow() {
            if let Some(board) = state
                .board
                .as_ref()
                .filter(|b| b.w == w && !b.task && b.dialog.is_none())
            {
                shelf::dismiss_menu(board.child);
            }
        }
    }
    pub(in super::super) unsafe fn pump_board(&self, w: HWND, close: bool) {
        if self.locked.get() {
            return;
        }
        for _ in 0..80 {
            let Ok(mut state) = self.island.try_borrow_mut() else {
                return;
            };
            let Island {
                board, shelf_undo, ..
            } = &mut *state;
            let Some(b) = board.as_mut().filter(|v| v.w == w) else {
                return;
            };
            if close {
                state.dismiss_board();
                SetTimer(self.hwnd, STEP, 1, None);
                return;
            }
            b.ready_icons();
            let Some((id, packet)) = b.next() else { return };
            let method = text(&packet, "method");
            let args = packet["arguments"].clone();
            if b.dialog.is_some()
                && !matches!(
                    method,
                    "ready"
                        | "rendered"
                        | "close"
                        | "preferredSize"
                        | "preferredHeight"
                        | "dropColumns"
                        | "bootstrap"
                        | "refresh"
                        | "icon"
                        | "recentList"
                        | "pickerPlaces"
                        | "pickPlace"
                        | "chooseStored"
                        | "recentChoose"
                )
            {
                b.reply(id, false, &json!("当前窗口只支持选择文件。"));
                continue;
            }
            match method {
                "ready" | "rendered" | "move" => {}
                "close" => {
                    state.dismiss_board();
                    SetTimer(self.hwnd, STEP, 1, None);
                    return;
                }
                "setModalActive" => b.modal = args["active"] == true,
                "preferredHeight" | "preferredSize" => {
                    let prior = b.preferred;
                    b.measure(&args);
                    if prior != b.preferred {
                        state.dirty = true;
                        SetTimer(self.hwnd, STEP, 1, None);
                    }
                }
                "restoreItem" if !b.task => {
                    let token = text(&args, "itemId");
                    if b.restoring.is_some()
                        || b.importing.is_some()
                        || !shelf_undo.as_ref().is_some_and(|u| {
                            u.matches(token) && u.current(&b.device, &b.stamp, millis())
                        })
                    {
                        b.reply(id, false, &json!("本次移入已变化或撤销已过期。"));
                        continue;
                    }
                    if let Some(batch) = shelf_undo.take() {
                        b.submit(&self.app.borrow(), id, method, batch.request(), vec![]);
                    }
                }
                "dropColumns" => b.columns(&args),
                "icon" if !b.task => b.request_icon(id, text(&args, "key"), &self.profile_base),
                "activateInput" => {
                    SetForegroundWindow(w);
                    b.reply(id, true, &json!(true))
                }
                "setPinned" => {
                    b.pinned = args["pinned"] == true;
                    b.submit(&self.app.borrow(), 0, "refresh", Value::Null, vec![])
                }
                "pickPlace" if b.dialog.is_some() => {
                    let current = b.dialog.and_then(|d| d.folder_hint()).into_iter().collect();
                    b.submit(
                        &self.app.borrow(),
                        id,
                        "pickerPlaces",
                        json!({"op":"suggest"}),
                        current,
                    );
                }
                "pickFiles" | "pickForPhone" => {
                    let expected = b.recipient;
                    if method == "pickForPhone"
                        && (expected.is_none()
                            || expected
                                != self.app.borrow().peer.as_ref().and_then(|p| p.connection())
                            || text(&args, "phoneId") != expected.unwrap_or_default().to_string()
                            || args["phoneGeneration"] != b.session)
                    {
                        b.reply(id, true, &json!(false));
                        continue;
                    }
                    b.receiving = true;
                    let session = b.session;
                    drop(state);
                    let paths = save_copy::open(w, &self.profile_base, true, false);
                    let mut state = self.island.borrow_mut();
                    let Some(b) = state.board.as_mut().filter(|v| v.session == session) else {
                        return;
                    };
                    b.receiving = false;
                    let paths = match paths {
                        Ok(v) => v,
                        Err(msg) => {
                            b.reply(id, false, &json!(msg));
                            continue;
                        }
                    };
                    if method == "pickForPhone" {
                        let app = self.app.borrow();
                        let ok = !paths.is_empty()
                            && app.book.current == b.device
                            && !app.switching
                            && !self.locked.get()
                            && b.recipient == expected
                            && app.peer.as_ref().and_then(|s| s.connection()) == expected
                            && app
                                .transfers
                                .as_ref()
                                .is_some_and(|hub| hub.enqueue(paths).is_ok());
                        b.reply(id, true, &json!(ok))
                    } else if paths.is_empty() {
                        b.reply(id, true, &json!(0))
                    } else {
                        b.start_import(
                            &self.app.borrow(),
                            id,
                            text(&args, "columnId"),
                            drop_target::DropData::Files(paths, true),
                        )
                    }
                }
                "pasteClipboardFiles" => {
                    use drop_target::DropData;
                    let seq = GetClipboardSequenceNumber();
                    if seq == 0 || !clip::shelf_allowed() {
                        b.reply(id, true, &json!(-1));
                        continue;
                    }
                    let paths = pasted_paths();
                    let payload = if !paths.is_empty() {
                        Some(DropData::Files(paths, true))
                    } else if let Some(image) = clip::paste_image() {
                        image.ok().map(|v| match v {
                            photos::Raw::Dib(d) => DropData::Dib(d),
                            photos::Raw::Png(p) => DropData::Png(Arc::new(p)),
                        })
                    } else {
                        clip::capture(seq, false).map(|(value, _)| DropData::Text(value))
                    };
                    if seq != GetClipboardSequenceNumber() {
                        b.reply(id, true, &json!(-2))
                    } else if let Some(content) = payload {
                        b.start_import(&self.app.borrow(), id, text(&args, "columnId"), content)
                    } else {
                        b.reply(id, true, &json!(0))
                    }
                }
                _ => b.submit(&self.app.borrow(), id, method, args, vec![]),
            }
        }
        PostMessageW(self.hwnd, PUMP, w as usize, 0);
    }
    pub(in super::super) unsafe fn board_reply(&self, answer: Answer) {
        if self.locked.get() {
            return;
        }
        let Answer {
            arrival,
            device,
            session,
            task,
            result,
            frame,
            images,
            stamp,
            serial,
            revision,
            effect,
            displayed_revision,
            ..
        } = answer;
        let mut state = self.island.borrow_mut();
        if task {
            state.task_input.receipt(
                session,
                serial,
                displayed_revision.is_some()
                    || result.as_ref().is_ok_and(|v| v.as_bool() == Some(true)),
            );
        }
        if !task {
            if let Some(guard) = state.folded_copy_for(session, serial) {
                drop(state);
                let same_device = {
                    let app = self.app.borrow();
                    !app.switching && app.book.current == device
                };
                if result.is_ok() && same_device {
                    publish_shelf_copy(self.hwnd, guard, effect);
                }
                return;
            }
        }
        let Island {
            board,
            task_input,
            shelf_undo,
            upload_hint,
            ..
        } = &mut *state;
        let Some(b) = board
            .as_mut()
            .filter(|v| v.session == session && v.device == device && v.task == task)
        else {
            return;
        };
        let choice = if b.choice.as_ref().is_some_and(|v| v.serial == serial) {
            b.choice.take()
        } else {
            None
        };
        if b.placing == Some(serial) {
            b.placing = None;
        }
        if serial == INBOX_DELTA {
            // A manual refresh can supersede a pending delta. A row and
            // its token must always come from the same catalog instance.
            if b.dialog.is_some()
                && b.next_catalog
                    .as_ref()
                    .zip(arrival.as_ref())
                    .is_some_and(|(wanted, reply)| Arc::ptr_eq(wanted, reply))
            {
                if let Ok(rows @ Value::Array(_)) = result {
                    b.incoming_rows = Some(rows);
                } else {
                    b.arrivals.complete(millis(), false);
                    b.next_catalog = None;
                }
            }
            return;
        }
        if serial == ADD_PLACES && b.dialog.is_some() {
            match result {
                Ok(value) => b.notify_drag(c"placesDropped", value),
                Err(e) => b.notify_drag(c"feedback", json!({"message":e,"error":true})),
            }
            return;
        }
        if result.is_err() && b.copying.is_some_and(|(id, _)| id == serial) {
            b.copying = None;
        }
        if b.restoring == Some(serial) {
            b.restoring = None;
        }
        let first_shelf = !task && b.dialog.is_none() && b.revision == 0;
        let imported = b.importing == Some(serial);
        if imported {
            b.importing = None;
            b.import_result(&result);
        }
        let mut result = result;
        match effect {
            Effect::PickFolder(suggested, initial) => {
                let Some(dialog) = b
                    .dialog
                    .filter(|d| !b.receiving && b.pending.is_none() && d.area().is_some())
                else {
                    b.reply(serial, false, &json!("请在原窗口中重新选择"));
                    return;
                };
                let w = b.w;
                b.receiving = true;
                b.hide();
                drop(state);
                let paths = choose_folder(
                    w,
                    initial.as_deref(),
                    Some("添加常用文件夹"),
                    || suggested,
                    true,
                );
                let mut state = self.island.borrow_mut();
                let Some(b) = state
                    .board
                    .as_mut()
                    .filter(|v| v.session == session && v.dialog == Some(dialog))
                else {
                    return;
                };
                b.receiving = false;
                if self.locked.get() {
                    return;
                }
                dialog.resume_after_pick(w);
                if let Some(folders) = paths {
                    b.submit(
                        &self.app.borrow(),
                        serial,
                        "pickerPlaces",
                        json!({"op":"add"}),
                        folders,
                    );
                } else {
                    b.reply(serial, true, &Value::Null);
                }
                SetTimer(self.hwnd, STEP, 1, None);
                return;
            }
            destination @ (Effect::OpenPending | Effect::OpenTask(_, _)) => {
                let arrival = match destination {
                    Effect::OpenTask(id, when) => {
                        Day::parse(&when).map(|day| quick::Arrival::Todo(id, day))
                    }
                    _ => Some(quick::Arrival::Pending),
                };
                let current = {
                    let app = self.app.borrow();
                    !app.switching && app.book.current == device
                };
                let Some(arrival) = arrival.filter(|_| current) else {
                    b.reply(serial, false, &json!(false));
                    return;
                };
                b.reply(serial, true, &json!(true));
                state.dismiss_board();
                SetTimer(self.hwnd, STEP, 1, None);
                drop(state);
                self.visit_workspace(Page::Todo, Some(arrival));
                return;
            }
            Effect::TodoPreview(pixels) => {
                if task && todo::accept_picture(b.child, serial, pixels) {
                    b.needs_paint = true;
                    state.dirty = true;
                    SetTimer(self.hwnd, STEP, 1, None);
                }
                return;
            }
            action @ (Effect::Picture(..) | Effect::Text(_) | Effect::Copy(_)) => {
                let Some((_, guard)) = b.copying.filter(|(s, _)| *s == serial) else {
                    b.reply(serial, false, &json!("已切换到新的复制操作。"));
                    return;
                };
                b.copying = None;
                let files = matches!(action, Effect::Copy(_));
                let copied = publish_shelf_copy(self.hwnd, guard, action);
                result = if copied {
                    Ok(if files { json!(true) } else { json!(1) })
                } else if !guard.current() {
                    Err("剪贴板已更新，本次未复制。")
                } else {
                    Err("剪贴板正忙，请重试。")
                };
            }
            Effect::Queue(paths, connection) => {
                let a = self.app.borrow();
                result = Ok(json!(
                    b.recipient == Some(connection)
                        && !a.switching
                        && a.peer.as_ref().and_then(|v| v.connection()) == Some(connection)
                        && a.transfers
                            .as_ref()
                            .is_some_and(|hub| hub.enqueue(paths).is_ok())
                ))
            }
            Effect::Open(path, reveal) => {
                let folder = !reveal && path.is_dir();
                let locate = reveal
                    || !folder
                        && !path
                            .file_name()
                            .and_then(|s| s.to_str())
                            .is_some_and(documents::viewable);
                b.receiving = true;
                drop(state);
                // A shell activation can pump messages. Only tell the original
                // shelf to dismiss once the application really accepted the file.
                let opened = open_workspace_item(self.hwnd, &path, folder, locate);
                if let Some(b) = self
                    .island
                    .borrow_mut()
                    .board
                    .as_mut()
                    .filter(|b| b.session == session)
                {
                    b.receiving = false;
                    b.reply(serial, true, &json!(opened));
                }
                return;
            }
            chosen @ (Effect::Choose(_) | Effect::Attachment(_)) => {
                let (path, lease) = match chosen {
                    Effect::Choose(path) => (path, None),
                    Effect::Attachment(attachment) => (attachment.path.clone(), Some(attachment)),
                    _ => unreachable!(),
                };
                let (Some(dialog), Some(choice)) =
                    (b.dialog.filter(|_| b.pending.is_none()), choice)
                else {
                    b.reply(serial, false, &json!("请重新选择。"));
                    return;
                };
                let applied = dialog.apply(&path, choice);
                if applied.is_ok() {
                    if let Some(item) = lease {
                        item.handoff()
                    }
                }
                match applied {
                    Ok(Some(pending)) => {
                        b.pending = Some(pending);
                        return;
                    }
                    Ok(None) => result = Ok(json!(true)),
                    Err(err) => result = Err(err),
                }
            }
            Effect::Drag(paths, managed) => {
                b.receiving = true;
                let owner = b.w;
                drop(state);
                let mut moved = vec![];
                let result = drag_with_effect(owner, &paths, managed);
                let status =
                    if managed && result & windows_sys::Win32::System::Ole::DROPEFFECT_MOVE != 0 {
                        moved = paths;
                        "moved"
                    } else if result != 0 {
                        "dropped"
                    } else {
                        "cancelled"
                    };
                if let Some(v) = self
                    .island
                    .borrow_mut()
                    .board
                    .as_mut()
                    .filter(|v| v.session == session)
                {
                    v.receiving = false;
                    v.reply(serial, true, &json!(status));
                    if !moved.is_empty() {
                        v.submit(&self.app.borrow(), 0, "reconcileDrag", json!({}), moved)
                    }
                }
                return;
            }
            Effect::None => {}
        }
        match result {
            Ok(value) => {
                if frame.is_some() && revision < b.revision {
                    b.reply(serial, false, &json!("内容已变化，请重新选择。"));
                    return;
                }
                if revision >= b.revision {
                    b.stamp = stamp;
                    b.revision = revision;
                }
                if serial != incoming::IMPORT {
                    if imported {
                        b.reply(serial, true, &value["imported"])
                    } else {
                        b.reply(serial, true, &value)
                    }
                }
                let mut filled = None;
                if let Some(mut snapshot) = frame {
                    if !task {
                        b.previews.paths = images;
                        filled = Some(snapshot["columns"].as_array().is_some_and(|cols| {
                            cols.iter().any(|c| {
                                c["items"].as_array().is_some_and(|items| !items.is_empty())
                            })
                        }));
                    }
                    if task {
                        // The action already carries the matching task frame. Only
                        // refresh for a later change from the workspace or phone.
                        if let Some(applied) = displayed_revision {
                            b.observed = applied;
                        }
                    }
                    // One short-lived hint, only for a fresh Open dialog in
                    // the originating workspace. Never fill or submit a name.
                    if b.dialog.is_some_and(|d| d.mode == "open") && serial == 0 {
                        if let Some((device, id, _)) =
                            upload_hint.take().filter(|(_, _, end)| millis() < *end)
                        {
                            if device == b.device {
                                snapshot["firstUpload"] = json!(id);
                                if let Some(types) = b.dialog.and_then(|d| b.file_type.update(d)) {
                                    snapshot["uploadTypes"] = json!(types);
                                }
                            }
                        }
                    }
                    b.frame(snapshot)
                }
                if !task && b.ready() {
                    let now = millis();
                    if imported {
                        if value["imported"].as_u64() == Some(1) {
                            *upload_hint = value["highlightItemId"]
                                .as_str()
                                .filter(|id| !id.is_empty())
                                .map(|id| (b.device.clone(), id.to_owned(), now + 90_000));
                        } else {
                            *upload_hint = None
                        }
                        *shelf_undo = MovedItems::from_drop(&b.device, &b.stamp, &value, now);
                    } else if shelf_undo
                        .as_ref()
                        .is_some_and(|u| !u.current(&b.device, &b.stamp, now))
                    {
                        *shelf_undo = None;
                        b.notify_drag(c"undoExpired", Value::Null);
                    }
                    if first_shelf || imported {
                        if let Some(undo) = shelf_undo.as_ref() {
                            b.notify_drag(c"feedback", undo.feedback(now));
                        }
                    }
                }
                if task && serial != 0 && b.ready() {
                    task_input.resume(b.child, &b.device);
                }
                // Bootstrap replies carry the state directly, subsequent
                // updates use frame(). Both have now painted that revision.
                b.measure_task();
                if let Some(dialog) = b.dialog {
                    if let Some(bounds) = dialog.area() {
                        b.place(bounds);
                    }
                } else {
                    b.backing = None;
                    b.needs_paint = true;
                    state.dirty = true;
                    SetTimer(self.hwnd, STEP, 1, None);
                }
                if let Some(filled) = filled {
                    state.shelf_items = filled;
                }
                if serial == incoming::IMPORT {
                    state.dragging.finish();
                }
            }
            Err(e) => {
                if serial != incoming::IMPORT {
                    if imported {
                        b.reply(serial, true, &json!(-3))
                    } else {
                        b.reply(serial, false, &json!(e))
                    }
                }
                if b.revision == 0 {
                    state.close_board();
                    self.app.borrow_mut().error = Some(e)
                } else if e == "内容已变化，请重新选择。" {
                    b.submit(&self.app.borrow(), 0, "refresh", Value::Null, vec![])
                }
            }
        }
    }
}
#[test]
fn island_draft_survives_tab_and_phone_switches_without_double_submit() {
    use windows_sys::Win32::UI::Controls::{EM_GETSEL, EM_SETSEL};
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let new_board = |device: &str| {
                let mut b =
                    Board::create(null_mut(), true, device.into(), [0, 0, 456, 244]).unwrap();
                let (serial, req) = b.next().unwrap();
                assert_eq!(req["method"], "bootstrap");
                b.reply(serial,true,&json!({"visible":true,"island":true,"revision":1,"context":{"deviceId":device,"generation":b.session},"data":{"paired":true,"day":"2026-12-22","entries":[]}}));
                b.revision = 1;
                b
            };
            let edit = |b: &Board| {
                let hwnd = GetDlgItem(b.child, 1);
                assert!(!hwnd.is_null());
                hwnd
            };
            let mut s = Island::default();
            let text = "明天 09:30 核对周报 📎 #设计";
            let b = new_board("one");
            SetWindowTextW(edit(&b), wide(text).as_ptr());
            SendMessageW(edit(&b), EM_SETSEL, 9, 13);
            assert!(!todo::engaged(b.child, false));
            s.board = Some(b);
            s.retire_board();
            let b = new_board("one");
            assert!(s.task_input.resume(b.child, &b.device));
            assert_eq!(
                GetWindowTextLengthW(edit(&b)) as usize,
                text.encode_utf16().count()
            );
            assert_eq!(SendMessageW(edit(&b), EM_GETSEL, 0, 0), 9 | (13 << 16));
            SendMessageW(edit(&b), WM_CHAR, 13, 0);
            let request = std::iter::from_fn(|| b.next())
                .find(|(_, m)| m["method"] == "action")
                .unwrap();
            assert_eq!(request.1["arguments"]["action"], "create");
            assert_eq!(request.1["arguments"]["minute"], 570);
            assert_eq!(request.1["arguments"]["day"], "2026-12-23");
            let session = b.session;
            s.board = Some(b);
            s.retire_board();
            let b = new_board("one");
            s.task_input.receipt(session + 1, request.0, false);
            assert!(!s.task_input.resume(b.child, &b.device));
            s.task_input.receipt(session, request.0, false);
            assert!(s.task_input.resume(b.child, &b.device));
            SendMessageW(edit(&b), WM_CHAR, 13, 0);
            let (serial, _) = std::iter::from_fn(|| b.next())
                .find(|(_, m)| m["method"] == "action")
                .unwrap();
            let session = b.session;
            s.board = Some(b);
            s.retire_board();
            s.task_input.receipt(session, serial, true);
            let b = new_board("one");
            assert!(!s.task_input.resume(b.child, &b.device));
            SetWindowTextW(edit(&b), wide(text).as_ptr());
            s.board = Some(b);
            s.detach_phone();
            s.task_input.retain("two", draft::Day::parse("2026-12-22").unwrap());
            let b = new_board("two");
            assert!(s.task_input.resume(b.child, &b.device));
            assert_eq!(GetWindowTextLengthW(edit(&b)) as usize, text.encode_utf16().count());
            SetWindowTextW(edit(&b), wide(text).as_ptr());
            s.board = Some(b);
            s.retire_board();
            s.close_board();
            let b = new_board("two");
            assert!(!s.task_input.resume(b.child, &b.device));
        }
        CoUninitialize();
    }
}

#[test]
fn folded_copy_is_one_use_and_never_survives_a_later_copy_or_workspace() {
    let mut state = Island::default();
    let first = clip::Write::at(4);
    state.folded_copy = Some((7, 9, first));
    assert_eq!(state.folded_copy_for(8, 9), None);
    assert_eq!(state.folded_copy_for(7, 9), Some(first));
    assert_eq!(state.folded_copy_for(7, 9), None);
    state.folded_copy = Some((7, 10, clip::Write::at(4)));
    let latest = clip::Write::at(4);
    assert!(state.folded_copy_for(7, 10).is_none());
    state.folded_copy = Some((8, 1, latest));
    state.close_board();
    assert!(state.folded_copy_for(8, 1).is_none());
}

#[test]
fn shelf_undo_after_fold_returns_the_actual_batch_from_the_native_button() {
    use super::super::tests::receipt;
    let root = std::env::temp_dir().join(format!("mori-shelf-click-{}", draft::id().unwrap()));
    std::fs::create_dir_all(&root).unwrap();
    let files = [root.join("合同.txt"), root.join("报价.txt")];
    for (i, path) in files.iter().enumerate() {
        std::fs::write(path, format!("item{i}")).unwrap();
    }
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let window = create(root.join("profile")).unwrap();
            let host = &*window.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            let open = || {
                let device = host.app.borrow().book.current.clone();
                let mut b = Board::create(host.hwnd, false, device, [0, 0, 574, 202]).unwrap();
                b.submit(&host.app.borrow(), 0, "bootstrap", Value::Null, vec![]);
                host.island.borrow_mut().board = Some(b);
                receipt(host);
            };
            open();
            host.island
                .borrow_mut()
                .board
                .as_mut()
                .unwrap()
                .start_import(
                    &host.app.borrow(),
                    incoming::IMPORT,
                    "temp",
                    drop_target::DropData::Files(files.to_vec(), false),
                );
            receipt(host);
            assert!(files.iter().all(|p| !p.exists()));
            host.island.borrow_mut().retire_board();
            open();
            let (w, child) = {
                let mut state = host.island.borrow_mut();
                assert!(state.shelf_undo.is_some());
                let b = state.board.as_mut().unwrap();
                assert_eq!(IsWindowVisible(b.w), 0);
                b.prepare(b.preferred.0, b.preferred.1);
                (b.w, b.child)
            };
            let (x, y) = shelf::undo_point(child).expect("undo was not restored");
            let point = (x | (y << 16)) as isize;
            SendMessageW(child, WM_LBUTTONDOWN, 1, point);
            SendMessageW(child, WM_LBUTTONUP, 0, point);
            host.pump_board(w, false);
            assert!(host
                .island
                .borrow()
                .board
                .as_ref()
                .unwrap()
                .restoring
                .is_some());
            receipt(host);
            for (i, path) in files.iter().enumerate() {
                assert_eq!(std::fs::read_to_string(path).unwrap(), format!("item{i}"));
            }
            let state = host.island.borrow();
            assert!(state.shelf_undo.is_none());
            assert!(state.board.as_ref().unwrap().restoring.is_none());
        }
        CoUninitialize();
    }
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn hidden_board_clients_render_and_keep_state_local() {
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        for task in [true, false] {
            let (width, mut height) = if task { (456, 434) } else { (574, 272) };
            let mut b =
                Board::create(null_mut(), task, "fixture".into(), [0, 0, width, height]).unwrap();
            let value = if task {
                json!({"island":true,"visible":true,"revision":1,"context":{"deviceId":"local","generation":1},"data":{"paired":true,"day":"2026-12-22","dueToday":2,"entries":[
                    {"day":"2026-12-22","id":"a","key":"a","text":"确认项目交付时间","minute":930,"labels":["设计"],"canToggle":true},
                    {"day":"2026-12-22","id":"b","key":"b","text":"整理评审材料","canToggle":true}]}})
            } else {
                json!({"visible":true,"revision":1,"activeColumnId":"a","columns":[
                    {"id":"a","icon":"folder","name":"工作资料","items":[{"name":"项目合同.docx","id":"f1","kind":"file","ext":"docx"}]},
                    {"id":"b","icon":"tray","name":"临时中转","items":[{"name":"第四季度销售报表_复核版_03.xlsx","id":"f2","kind":"file","ext":"xlsx"}]}]})
            };
            if task {
                let (ticket, req) = b.next().unwrap();
                assert_eq!(req["method"], "bootstrap");
                b.reply(ticket, true, &value)
            } else {
                b.frame(value)
            }
            b.revision = 1;
            if task {
                assert!(todo::preferred_height(b.child, 2).is_none());
                b.measure_task();
                assert!(
                    b.preferred.1 < 300,
                    "first frame must have the measured height before polling"
                );
            }
            while let Some((_, packet)) = b.next() {
                match text(&packet, "method") {
                    "preferredHeight" | "preferredSize" => b.measure(&packet["arguments"]),
                    "dropColumns" => b.columns(&packet["arguments"]),
                    "recentList" => panic!("opening the shelf must not read recent files"),
                    _ => {}
                }
            }
            if task {
                assert!(
                    b.preferred.1 < 300,
                    "expected fitted height, got {:?}",
                    b.preferred
                );
                height = b.preferred.1;
            } else {
                assert_eq!(b.centers.len(), 2);
                assert_eq!(b.preferred.1, 202);
                height = b.preferred.1;
            }
            SetWindowPos(
                b.child,
                null_mut(),
                0,
                0,
                width,
                height,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            SendMessageW(b.child, WM_PAINT, 0, 0);
            let mut buffer = crate::graphics::Buffer::alloc(width, height).unwrap();
            assert!(b.preview([0, 0, width, height], buffer.dc));
            let original = buffer.pixels().to_vec();
            let dir = std::env::temp_dir().join(format!("mori-board-art-{}", draft::id().unwrap()));
            assert!(mori_island::panel::BackgroundSetting::save(
                &dir,
                if task { 1 } else { 2 },
                &[]
            ));
            let source = mori_island::panel::Background::load(&dir).unwrap();
            std::fs::remove_dir_all(dir).unwrap();
            let mut art = Vec::new();
            let image = source.sample(width, height, 1000, &mut art).unwrap();
            b.background(Some(&image), true);
            assert!(b.preview([0, 0, width, height], buffer.dc));
            let bits = buffer.pixels();
            assert!(
                bits.chunks_exact(4)
                    .zip(original.chunks_exact(4))
                    .filter(|(x, y)| x[..3] != y[..3])
                    .count()
                    > original.len() / 16
            );
            assert!(bits.chunks_exact(4).any(|p| p[0] > 140));
            assert_eq!(IsWindowVisible(b.w), 0);
            if let Some(dir) = std::env::var_os("MORI_DESKTOP_TEST_FRAMES") {
                for p in bits.chunks_exact_mut(4) {
                    p.swap(0, 2);
                    p[3] = 255
                }
                let file = std::fs::File::create(PathBuf::from(dir).join(if task {
                    "island-tasks.png"
                } else {
                    "island-shelf.png"
                }))
                .unwrap();
                let mut encoder = png::Encoder::new(file, width as u32, height as u32);
                encoder.set_color(png::ColorType::Rgba);
                encoder
                    .write_header()
                    .unwrap()
                    .write_image_data(bits)
                    .unwrap();
            }
            // Exercise the actual layered-to-child handoff, including the
            // opaque region, without showing a window or reading the desktop.
            let mut view = View::new().unwrap();
            let track = Track::default();
            let model = Model {
                track: &track,
                recording: None,
                count: 2,
                done: 0,
                overdue: false,
                hot: Hit::None,
                pressed: Hit::None,
                motion: false,
                panel: b.panel(),
                lyrics: false,
                notice: "",
                devices: None,
                transfer: None,
            };
            let layout = Layout::new(460, 36, 96, &track, None);
            let dc = view
                .compact(layout, &model, 5000, 30, (0, 0), 500.)
                .unwrap();
            let x = (652 - layout.w) / 2;
            let anchor = [x, 246, x + layout.w, 282];
            let x = (652 - width) / 2;
            let area = [x, 246 - SHOULDER - height, x + width, 246 - SHOULDER];
            let (card, frame, _) = view
                .panel_with_board(&model, anchor, area, 96, 1., None, |dc| b.preview(area, dc))
                .unwrap();
            b.presented(anchor, area, 96, &view, frame);
            assert!(b.clip_key.is_some());
            // Check actual subpixel coverage, not just the region bounds.
            let mut image: BITMAP = zeroed();
            GdiFlush();
            assert_ne!(
                GetObjectW(
                    GetCurrentObject(card, OBJ_BITMAP as u32),
                    size_of::<BITMAP>() as i32,
                    (&mut image as *mut BITMAP).cast()
                ),
                0
            );
            assert!(!image.bmBits.is_null() && image.bmBitsPixel == 32);
            let bits = std::slice::from_raw_parts(
                image.bmBits.cast::<u8>(),
                (image.bmWidthBytes * image.bmHeight) as usize,
            );
            let partial = (0..24)
                .filter(|y| {
                    let i = ((area[1] - frame[1] + y) * image.bmWidthBytes
                        + (area[0] - frame[0]) * 4) as usize;
                    bits[i..i + 24 * 4]
                        .chunks_exact(4)
                        .any(|p| (65..245).contains(&p[3]))
                })
                .count();
            assert!(partial >= 12, "jagged outer corner: {partial} rows");
            let mask = CreateRectRgn(0, 0, 1, 1);
            assert_ne!(GetWindowRgn(b.w, mask), 0);
            assert_eq!(PtInRegion(mask, 0, 0), 0);
            assert_ne!(PtInRegion(mask, width / 2, height / 2), 0);
            for [l, t, r, bottom] in view.board_bands(frame) {
                assert!(l < r && t < bottom);
                assert_ne!(PtInRegion(mask, l, t), 0);
                assert_ne!(PtInRegion(mask, r - 1, bottom - 1), 0);
                assert_eq!(PtInRegion(mask, l - 1, t), 0);
                assert_eq!(PtInRegion(mask, r, t), 0);
            }
            DeleteObject(mask);
            super::tests::save(
                if task {
                    "board-tasks.png"
                } else {
                    "board-shelf.png"
                },
                layout,
                dc,
                Some((card, frame)),
            );
            b.background(None, true);
            assert!(b.preview([0, 0, width, height], buffer.dc));
            assert_eq!(b.background_size, None);
            if !task {
                // Exercise native hit testing without moving the system cursor or starting OLE.
                let dpi = GetDpiForWindow(b.child).max(96) as i32;
                let point = |x: i32, y: i32| ((x * dpi / 96) | ((y * dpi / 96) << 16)) as isize;
                SendMessageW(b.child, WM_LBUTTONDOWN, 1, point(100, 116));
                SendMessageW(b.child, WM_MOUSEMOVE, 1, point(380, 116));
                SendMessageW(b.child, WM_PAINT, 0, 0);
                SendMessageW(b.child, WM_LBUTTONUP, 0, point(380, 116));
                let mut moved = false;
                while let Some((_, msg)) = b.next() {
                    assert_ne!(msg["method"], "startDrag");
                    if msg["method"] == "moveItems" {
                        assert_eq!(
                            msg["arguments"],
                            json!({"columnId":"a","itemIds":["f1"],"targetId":"b"})
                        );
                        moved = true;
                    }
                }
                assert!(moved);
                SendMessageW(b.child, WM_LBUTTONDOWN, 1, point(90, 77));
                SendMessageW(b.child, WM_MOUSEMOVE, 1, point(365, 77));
                SendMessageW(b.child, WM_LBUTTONUP, 0, point(365, 77));
                let mut reordered = false;
                while let Some((_, msg)) = b.next() {
                    assert_ne!(msg["method"], "moveItems");
                    if msg["method"] == "reorderColumns" {
                        assert_eq!(msg["arguments"]["columnIds"], json!(["b", "a"]));
                        reordered = true;
                    }
                }
                assert!(reordered);
                SetWindowPos(
                    b.child,
                    null_mut(),
                    0,
                    0,
                    356,
                    380,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                b.frame(json!({"visible":true,"revision":2,"dialogMode":"open","columns":[{"id":"a","name":"资料","items":[]}]}));
                while let Some((ticket, msg)) = b.next() {
                    if msg["method"] == "pickerPlaces" {
                        b.reply(
                            ticket,
                            true,
                            &json!({"rows":[{"id":"pin","name":"周报","pinned":true}]}),
                        );
                    }
                    if msg["method"] == "recentList" {
                        b.reply(
                            ticket,
                            true,
                            &json!([{"name":"资料.pdf","id":"token","source":"下载"}]),
                        );
                    }
                }
                SendMessageW(b.child, WM_PAINT, 0, 0);
                // The recent section starts immediately below the actual pins.
                let (x, y) = shelf::recent_point(b.child, "token").expect("visible recent file");
                let pos = (x as u16 as isize) | ((y as u16 as isize) << 16);
                SendMessageW(b.child, WM_LBUTTONDOWN, 1, pos);
                SendMessageW(b.child, WM_LBUTTONUP, 0, pos);
                let mut selected = false;
                while let Some((_, msg)) = b.next() {
                    if msg["method"] == "recentChoose" {
                        assert_eq!(msg["arguments"], json!({"key":"token"}));
                        selected = true;
                    }
                }
                assert!(selected);
            }
            let alive = b.alive.clone();
            drop(b);
            assert!(!alive.load(Ordering::Acquire))
        }
        CoUninitialize()
    }
}

#[test]
fn arrival_only_advances_when_the_corresponding_list_is_shown() {
    let mut w = ArrivalWatch::default();
    w.begin((3, 0), 0, true);
    assert!(!w.due((3, 0), 800, false));
    assert!(w.due((3, 0), 800, true));
    for i in 1..=3 {
        let now = i * 4000;
        assert!(w.due((4, 0), now, false));
        w.begin((4, 0), now, false);
        w.complete(now + 1, false);
        assert_eq!(w.shown, (3, 0));
        assert!(!w.due((4, 0), now + 10, false));
    }
    assert!(!w.due((4, 0), 100_000, false));
    assert!(w.due((4, 1), 20_000, false));
    w.begin((4, 1), 20_000, false);
    w.complete(20_400, true);
    assert!(!w.due((4, 1), 23_000, false));
    assert!(w.due((5, 1), 23_000, false));
}
