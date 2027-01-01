//! Rust shelf client. Shell, storage, consent, OLE and file-picker operations
//! stay on the host. The only values returned by a click are stable IDs from
//! the last trusted snapshot, never a path taken from a label.
pub(crate) const RECENT_LIMIT: usize = 36;
mod actions;
pub(crate) mod native;
pub(crate) mod page_range;
mod paint;
mod scroll;
mod state;
mod tools;
use crate::{
    codec,
    data::{text, truth},
    graphics::{Canvas, R},
};
use serde_json::{json, Value};
use state::*;
use std::{
    collections::{HashMap, VecDeque},
    time::{Duration, Instant},
};
use tools::{Tool, Tools};
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows_sys::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{PostMessageW, WM_APP},
};

const PUMP: u32 = WM_APP + 0x548;
enum Reply {
    Icon(String),
    Recent(u64),
    Places(u64, &'static str),
    Use { stored: bool },
    Save(u64),
    Open(String),
    Reveal,
    Import(bool),
    Remove(bool),
    Restore,
    Copy(usize),
    Content(String),
    Phone(Recipient),
    Move(usize),
    Refile { item: String, column: String },
    Merge(String),
    Clear(String, usize),
    Inspect(u64),
    Process(u64),
    Focus(u64, Option<Tool>),
}
struct Send {
    bytes: Vec<u8>,
    serial: u64,
    revision: i64,
}
#[derive(Clone)]
struct Press {
    act: Action,
    x: f32,
    y: f32,
    dragged: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct Field {
    key: usize,
    digits: bool,
}
struct Shelf {
    parent: HWND,
    child: HWND,
    state: ShelfState,
    drop: HoverDrop,
    recipient: Recipient,
    serial: u64,
    pending: HashMap<u64, Reply>,
    out: VecDeque<Send>,
    epoch: u64,
    measurement: Option<Value>,
    preferred: (i32, i32),
    height_change: Option<(Instant, f32)>,
    placements: crate::placement::Placement,
    editor: Option<Editor>,
    menu: Option<Menu>,
    tools: Option<Tools>,
    tab: usize,
    recents: PickerItems,
    places: PlaceView,
    place_hover: bool,
    recent_busy: bool,
    reading: bool,
    recent_failure: bool,
    recent_epoch: u64,
    loading: Option<(i64, i64)>,
    scroll: Scrolling,
    hover: Action,
    press: Option<Press>,
    over: Option<String>,
    previous: Action,
    transition: Option<Instant>,
    tip: Option<String>,
    tip_due: Option<Instant>,
    xy: Option<(f32, f32)>,
    // Native redraws may insert a recent item or swap a row action.
    // An ordinal must never activate the new occupant of that slot.
    focus: Option<Action>,
    highlight: Option<(String, Instant)>,
    // A receipt and its new shelf snapshot may arrive in either order.
    // An empty column key means an import with a newly generated item ID.
    reveal_arrival: Option<String>,
    feedback: Option<Feedback>,
    copied: Option<String>,
    textures: HashMap<String, Option<ID2D1Bitmap>>,
    texture_keep: Option<std::collections::HashSet<String>>,
    clip: Option<R>,
    hits: Vec<Hit>,
    inputs: Vec<(Field, R)>,
    want_focus: Option<usize>,
    active_edit: Option<usize>,
    width: f32,
    height: f32,
    scale: f32,
    text_scale: f32,
    reduce: bool,
    painted: i64,
    has_background: bool,
}
impl Shelf {
    fn new(parent: HWND, child: HWND, scale: f32) -> Self {
        Self {
            parent,
            child,
            state: Default::default(),
            drop: Default::default(),
            recipient: Default::default(),
            serial: 0,
            pending: Default::default(),
            out: Default::default(),
            epoch: 0,
            measurement: None,
            preferred: (0, 0),
            height_change: None,
            placements: Default::default(),
            editor: None,
            menu: None,
            tools: None,
            tab: 0,
            recents: Default::default(),
            places: Default::default(),
            place_hover: false,
            recent_busy: false,
            reading: false,
            recent_failure: false,
            recent_epoch: 0,
            loading: None,
            scroll: Default::default(),
            hover: Action::None,
            press: None,
            over: None,
            previous: Action::None,
            transition: None,
            tip: None,
            tip_due: None,
            xy: None,
            focus: None,
            highlight: None,
            reveal_arrival: None,
            feedback: None,
            copied: None,
            textures: Default::default(),
            texture_keep: None,
            clip: None,
            hits: vec![],
            inputs: vec![],
            want_focus: None,
            active_edit: None,
            width: 574.,
            height: 244.,
            scale,
            text_scale: crate::window::text_scale(),
            reduce: !crate::window::motion(),
            painted: -1,
            has_background: false,
        }
    }
    fn send(&mut self, method: &str, args: Value, callback: Option<Reply>) {
        let serial = if let Some(task) = callback {
            self.serial = self.serial.wrapping_add(1).max(1);
            self.pending.insert(self.serial, task);
            self.serial
        } else {
            0
        };
        let bytes = codec::encode(&json!({"method":method,"arguments":args}));
        self.out.push_back(Send {
            bytes,
            serial,
            revision: self.state.revision,
        });
        if self.out.len() == 1 {
            unsafe {
                PostMessageW(self.parent, PUMP, 0, 0);
            }
        }
    }
    fn fire(&mut self, method: &str, args: Value) {
        self.send(method, args, None)
    }
    fn hover_to(&mut self, act: Action) {
        if act != self.hover {
            self.previous = std::mem::replace(&mut self.hover, act);
            self.transition = (!self.reduce && !self.drop.active).then(Instant::now);
        }
    }
    fn heat(&self, hot: impl Fn(&Action) -> bool) -> f32 {
        let amount = self.transition.map_or(1., |at| {
            crate::ui::bezier(at.elapsed().as_secs_f32() / 0.13, false)
        });
        let start = if hot(&self.previous) { 1. } else { 0. };
        let end = if hot(&self.hover) { 1. } else { 0. };
        start + (end - start) * amount
    }
    fn modal(&mut self) {
        self.fire(
            "setModalActive",
            json!({"active":self.editor.is_some()||self.tools.is_some()||self.menu.is_some()}),
        )
    }
    fn measure(&mut self) {
        if !self.state.visible {
            return;
        }
        let next = self.state.preferred(
            self.tools.as_ref().map(Tools::batch),
            self.editor.is_some(),
            self.text_scale,
        );
        if self.preferred != next {
            self.height_change = (!self.reduce
                && !self.state.dialog()
                && !self.drop.active
                && self.editor.is_none()
                && self.tools.is_none()
                && self.preferred.0 == next.0
                && self.preferred.1 != next.1)
                .then(|| (Instant::now(), self.height));
            self.preferred = next;
            self.fire(
                "preferredSize",
                json!({"width":next.0,"height":next.1,"revision":self.state.revision}),
            );
        }
    }
    fn centers(&mut self, bottom: f32, values: Value, phone: Option<R>) {
        let mut data =
            json!({"centers":values,"revision":self.state.revision,"headerBottom":bottom});
        if let Some(p) = phone.filter(|_| self.drop.ticket > 0) {
            data["phoneTicket"] = json!(self.drop.ticket);
            data["phoneArea"] = json!([p.x, p.y, p.x + p.w, p.y + p.h, self.width]);
        }
        if self.measurement.as_ref() != Some(&data) {
            self.measurement = Some(data.clone());
            self.fire("dropColumns", data);
        }
    }
    fn note(&mut self, message: impl Into<String>, error: bool) {
        self.feedback = Some(Feedback {
            text: message.into(),
            error,
            until: Instant::now() + Duration::from_millis(if error { 3400 } else { 2100 }),
            moved: None,
        });
    }
    fn picker_metrics(&self) -> [f32; 6] {
        let short = self.height < 310.;
        // Even the smallest overlapped picker keeps one complete target
        // per section. Otherwise honour the system text size.
        let scale = self.text_scale.min(((self.height - 45.) / 106.).max(1.));
        let head = (if short { 36f32 } else { 44. }).max(20. * scale + 9.);
        let switch = (if short { 31f32 } else { 38. }).max(19. * scale + 9.);
        let row = (if short { 31. } else { 34. }) * scale;
        let body = (self.height - head - switch - 17.).max(row + 1.);
        let max = ((body - 41. * scale) / row).floor().clamp(1., 5.);
        let count = if self.places.rows.is_empty() && self.places.busy {
            3
        } else {
            self.places.rows.len().max(1)
        };
        let slots = ((body + 5.) * 0.41 / row)
            .round()
            .clamp(1., max)
            .min(count as f32);
        let folders = row * slots;
        let room = (body - folders).max(1.);
        let preferred = (if short { 43. } else { 48. }) * scale;
        let shown = (room / preferred)
            .round()
            .clamp(1., (room / (41. * scale)).floor().max(1.));
        [scale, head, switch, row, folders, room / shown]
    }
    fn layout_picker(&mut self) -> [f32; 6] {
        let layout = self.picker_metrics();
        let lines = [layout[3], layout[5]];
        let old = std::mem::replace(&mut self.scroll.picker_lines, lines);
        if old != lines && old[0] > 0. && old[1] > 0. {
            for (key, y) in &mut self.scroll.y {
                let i = if key.starts_with("$places:") {
                    0
                } else if matches!(key.as_str(), "$recent" | "$stored") {
                    1
                } else {
                    continue;
                };
                *y = (*y / old[i]) * lines[i];
            }
            self.scroll.repoint = true;
        }
        layout
    }
    fn present_recents(&mut self, mut data: Value) {
        let height = self.layout_picker()[5].max(1.);
        let offset = self.scroll.y.get("$recent").copied().unwrap_or_default();
        let first = (offset / height) as usize;
        let anchor = (offset > 0.)
            .then(|| self.recents.files.get(first).map(|r| r.id.clone()))
            .flatten();
        self.recents.clear_recent();
        for item in data
            .as_array_mut()
            .into_iter()
            .flatten()
            .take(160)
            .filter_map(|v| serde_json::from_value::<Recent>(v.take()).ok())
            .filter(|row| !row.id.is_empty() && !row.name.is_empty())
        {
            self.recents.insert(item, self.state.folders());
        }
        if !self.recents.preferred.is_empty() {
            self.recents.rank_by_type();
        }
        if let Some(at) = anchor.and_then(|id| self.recents.files.iter().position(|r| r.id == id)) {
            self.scroll
                .y
                .insert("$recent".into(), at as f32 * height + offset % height);
        }
        self.scroll.repoint = true;
        self.tip = None;
        self.tip_due = None;
    }
    fn get_recents(&mut self) {
        if !self.state.dialog() {
            return;
        }
        self.recents.clear_recent();
        self.textures.retain(|k, _| !k.starts_with("recent:"));
        self.pending
            .retain(|_, r| !matches!(r,Reply::Icon(k) if k.starts_with("recent:")));
        self.reading = true;
        self.recent_failure = false;
        self.recent_epoch += 1;
        self.send(
            "recentList",
            json!({}),
            Some(Reply::Recent(self.recent_epoch)),
        );
    }
    fn drag_state(&mut self, data: &Value) {
        let next = HoverDrop::read(data, self.recipient.ready());
        self.scroll.set_edge(self.drop.edge, next.edge);
        self.drop = next;
        if self.drop.active {
            self.tip = None;
            self.tip_due = None;
        }
    }
    fn progress(&mut self, data: &Value) {
        let done = data["importCompleted"]
            .as_i64()
            .or_else(|| data["completed"].as_i64())
            .unwrap_or(-1);
        let total = data["importTotal"]
            .as_i64()
            .or_else(|| data["total"].as_i64())
            .unwrap_or(0);
        self.loading = (total > 0 && done >= 0).then_some((done.min(total), total));
    }
    fn request_texture(&mut self, key: &str) {
        if key.is_empty() {
            return;
        }
        if let Some(active) = &mut self.texture_keep {
            active.insert(key.into());
        }
        if !self.textures.contains_key(key) && self.textures.len() < 512 {
            self.textures.insert(key.into(), None);
            self.send("icon", json!({"key":key}), Some(Reply::Icon(key.into())));
        }
    }
    fn replace_target(&mut self) {
        // A bitmap belongs to its old Direct2D target. Outstanding requests
        // only carry keys and can still populate the new target on delivery.
        self.textures.clear();
        for reply in self.pending.values() {
            if let Reply::Icon(key) = reply {
                self.textures.insert(key.clone(), None);
            }
        }
    }
    fn notify(&mut self, method: &str, data: Value) {
        match method {
            "state" => {
                let Ok(next) = serde_json::from_value::<ShelfState>(data.clone()) else {
                    return;
                };
                if next.revision < self.state.revision {
                    return;
                }
                if !next.visible {
                    self.clear();
                    self.state = next;
                    return;
                }
                let receiver = next.recipient();
                let changed = receiver != self.recipient;
                let dialog = self.state.dialog_mode != next.dialog_mode;
                let read = next.dialog() && (!self.state.visible || dialog);
                if !self.state.visible || dialog || changed {
                    self.copied = None;
                }
                if !self.state.visible || dialog {
                    self.scroll = Default::default();
                    self.tab = 0;
                    self.feedback = None;
                    self.highlight = None;
                    self.reveal_arrival = None;
                    self.press = None;
                    self.hover = Action::None;
                }
                if dialog {
                    self.menu = None;
                    self.press = None;
                    self.focus = None;
                    self.recent_busy = false;
                    self.tools = None;
                    self.editor = None;
                    self.epoch += 1;
                } else if changed {
                    // A companion reconnect must not swallow an unrelated
                    // copy, folder rename or menu command.
                    if self.press.as_ref().is_some_and(|v| v.act == Action::Phone) {
                        self.press = None;
                    }
                    if self.focus == Some(Action::Phone) {
                        self.focus = None;
                    }
                }
                self.recipient = receiver;
                self.state = next;
                if self.state.dialog() {
                    self.recents.stored = self.state.quick_items();
                    if !read && self.state.dialog_mode == "open" {
                        self.recents.rank_stored();
                    }
                }
                if dialog {
                    self.modal();
                }
                if !self.textures.is_empty() {
                    let live = self
                        .state
                        .columns
                        .iter()
                        .flat_map(|col| &col.items)
                        .filter(|item| item.exists && !item.icon_key.is_empty())
                        .map(|item| item.icon_key.as_str())
                        .chain(
                            self.recents
                                .files
                                .iter()
                                .map(|entry| entry.icon_key.as_str()),
                        )
                        .collect::<std::collections::HashSet<_>>();
                    self.textures.retain(|key, _| live.contains(key.as_str()));
                    self.pending.retain(
                        |_, reply| !matches!(reply,Reply::Icon(k) if !live.contains(k.as_str())),
                    );
                    // A phone reconnect can advance the snapshot before the
                    // icon request leaves this window. Forward only unchanged
                    // image keys. Never advance the revision of a user action.
                    for request in &mut self.out {
                        if matches!(self.pending.get(&request.serial), Some(Reply::Icon(_))) {
                            request.revision = self.state.revision;
                        }
                    }
                }
                if dialog && !self.state.dialog() {
                    self.recent_epoch += 1;
                    self.recents = Default::default();
                    self.reading = false;
                }
                self.drag_state(&data);
                self.progress(&data);
                self.measure();
                if dialog {
                    self.places = Default::default();
                    self.recents.preferred.clear();
                    self.place_hover = false;
                    if self.state.dialog() {
                        self.place_request("load", "", "");
                    }
                }
                if read {
                    if self.state.dialog_mode == "open" {
                        if let Some(types) = data["uploadTypes"].as_array() {
                            self.recents.preferred = types
                                .iter()
                                .filter_map(|v| v.as_str().map(str::to_owned))
                                .collect();
                        }
                        self.recents.rank_stored();
                        if self
                            .recents
                            .offer_upload(data["firstUpload"].as_str().unwrap_or(""))
                        {
                            self.tab = 1;
                        }
                    }
                    self.get_recents();
                }
            }
            "fileTypes" if self.state.dialog_mode == "open" && self.state.visible => {
                let Ok(types) = serde_json::from_value::<Vec<String>>(data) else {
                    return;
                };
                if self.recents.preferred != types {
                    self.recents.preferred = types;
                    self.recents.rank_by_type();
                    self.recents.stored = self.state.quick_items();
                    self.recents.rank_stored();
                    self.scroll.y.remove("$recent");
                    self.scroll.y.remove("$stored");
                    // An update can land between press and release.
                    if matches!(
                        self.press.as_ref().map(|p| &p.act),
                        Some(Action::RecentItem(..) | Action::Place("pinRecent", _))
                    ) {
                        self.press = None;
                    }
                    if matches!(
                        self.focus,
                        Some(Action::RecentItem(..) | Action::Place("pinRecent", _))
                    ) {
                        self.focus = None;
                    }
                    self.scroll.repoint = true;
                    self.tip = None;
                    self.tip_due = None;
                }
            }
            "recentArrival" if self.state.dialog() && self.state.visible && data.is_array() => {
                self.present_recents(data);
                self.recent_failure = false;
            }
            "placeHover" if self.state.dialog() => self.place_hover = data == true,
            "placesDropped" if self.state.dialog() => {
                self.place_hover = false;
                if let Ok(next) = serde_json::from_value::<PlaceView>(data) {
                    self.places = next;
                    self.press = None;
                    self.hover = Action::None;
                    self.tip = None;
                    self.feedback = None;
                    self.scroll.y.remove("$places:0");
                    self.scroll.repoint = true;
                }
            }
            "dragHover" if self.state.visible => self.drag_state(&data),
            "importProgress" if self.state.visible => self.progress(&data),
            "undoExpired" => {
                if self.feedback.as_ref().is_some_and(|f| f.moved.is_some()) {
                    self.feedback = None;
                }
            }
            "feedback" if self.state.visible => {
                let msg = text(&data, "message");
                let key = text(&data, "highlightItemId");
                if !key.is_empty() {
                    if !self.highlight.as_ref().is_some_and(|(id, _)| id == key) {
                        self.reveal_arrival = Some(String::new());
                    }
                    self.highlight =
                        Some((key.into(), Instant::now() + Duration::from_millis(5500)));
                    if self.feedback.as_ref().is_some_and(|f| f.moved.is_some()) {
                        self.feedback = None;
                    }
                }
                if !msg.is_empty() {
                    self.note(msg, truth(&data, "error"));
                    if let Some(f) = &mut self.feedback {
                        if !key.is_empty() {
                            f.until = Instant::now() + Duration::from_millis(4500);
                            if truth(&data, "moved") {
                                let ms = data["remaining"].as_u64().unwrap_or(4500).min(8000);
                                f.until = Instant::now() + Duration::from_millis(ms);
                                f.moved = Some(key.into());
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    fn clear(&mut self) {
        self.epoch += 1;
        self.recent_epoch += 1;
        self.pending.clear();
        self.out.clear();
        self.hits.clear();
        self.inputs.clear();
        self.textures.clear();
        self.preferred = (0, 0);
        self.height_change = None;
        self.placements = Default::default();
        self.measurement = None;
        self.recents = Default::default();
        self.places = Default::default();
        self.place_hover = false;
        self.reading = false;
        self.recent_busy = false;
        self.menu = None;
        self.editor = None;
        self.tools = None;
        self.feedback = None;
        self.highlight = None;
        self.reveal_arrival = None;
        self.copied = None;
        self.drop = Default::default();
        self.scroll = Default::default();
        self.recipient = Default::default();
        self.xy = None;
        self.press = None;
        self.hover = Action::None;
        self.previous = Action::None;
        self.transition = None;
        self.focus = None;
        self.over = None;
        self.tip = None;
        self.tip_due = None;
        self.want_focus = None;
        self.loading = None;
        self.painted = -1;
        self.has_background = false;
    }
    fn field_value(&self, index: usize) -> &str {
        if let Some(editor) = &self.editor {
            return &editor.name;
        }
        self.tools
            .as_ref()
            .and_then(|t| t.fields.get(index))
            .map_or("", String::as_str)
    }
    fn set_field(&mut self, index: usize, value: String) {
        if let Some(editor) = &mut self.editor {
            editor.name = value;
        } else if let Some(t) = &mut self.tools {
            t.input(index, value);
        }
    }
}
