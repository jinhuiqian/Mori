//! Stateful client of the existing scoped launcher protocol. The production
//! UI never executes untrusted search text, reads browser files or synthesizes
//! global shortcuts. Actions are resolved by the same authorities as before.
use crate::{
    codec,
    data::{self, text, truth, Placement, Workspace},
    model::{Entry, Scope, Source},
    ui::{Act, Page, LANGUAGE_CODES, TRANSLATE_LIMIT},
    window::{Host, REQUESTS, TIMER_SEARCH},
};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, VecDeque},
    time::Instant,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{KillTimer, PostMessageW, SetTimer};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Env {
    List,
    Capture,
    Edit,
    Save,
    Delete,
    Shortcut,
}
impl Env {
    fn method(self) -> &'static str {
        match self {
            Self::List => "launcher.environmentList",
            Self::Capture => "launcher.environmentCapture",
            Self::Edit => "launcher.environmentEdit",
            Self::Save => "launcher.environmentSave",
            Self::Delete => "launcher.environmentDelete",
            Self::Shortcut => "launcher.environmentShortcut",
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum End {
    Hide,
    Restore,
    Paste,
    Drag,
    Translate,
}
pub enum Pending {
    Icons,
    Index { write: bool },
    Favorites,
    FavoriteBodies(u64, u64),
    Context(u64),
    Records(u64),
    FileOpen(String),
    Files(u64),
    Action(u64, End, bool),
    Environment(Env, u64),
}
#[repr(u32)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Request = 0,
    Perform = 1,
    RestoreThenPerform = 2,
    Cleanup = 3,
    Hide = 4,
    Restore = 5,
    Paste = 6,
}
pub struct Packet {
    pub bytes: Vec<u8>,
    pub serial: u64,
    pub op: Op,
    pub presentation: u64,
}

#[derive(Default)]
pub struct Session {
    pub standalone: bool,
    icons: std::collections::HashSet<String>,
    pub presentation: u64,
    pub visible: bool,
    pub active: bool,
    pub serial: u64,
    pub busy: Option<u64>,
    pub out: VecDeque<Packet>,
    pub file_view: String,
    file_offset: usize,
    pub files_available: bool,
    pub index_revision: String,
    pub draft: String,
    pub pending: HashMap<u64, Pending>,
    pub index_ticket: u64,
    pub favorite_ticket: u64,
    pub long_favorites: bool,
    pub long_query: Option<(u64, u64)>,
    // While one scoped read is in flight, remember only the most recent
    // committed generation, never a second copy of the user's query.
    record_wait: Option<u64>,
    // Only the public query used to enter a private scope. Never restore
    // the scope's own text, or carry anything across presentations.
    pub(crate) global_query: String,
    pub env_generation: u64,
    pub last_input: Option<(u64, u64, Option<usize>, bool)>,
    pub targets_changed: u64,
    pub ticket: u64,
    pub enabled: bool,
    pub file_failure: bool,
    pub deferred_env: Option<(u64, Value)>,
    pub retry: bool,
}
impl Session {
    fn defer_records(&mut self, generation: u64) -> bool {
        self.record_wait = None;
        let Some((id, active)) = self.pending.iter().find_map(|(&id, op)| match op {
            Pending::Context(g) | Pending::Records(g) => Some((id, *g)),
            _ => None,
        }) else {
            return false;
        };
        if active == generation {
            return true;
        }
        if let Some(i) = self
            .out
            .iter()
            .position(|p| p.op == Op::Request && p.serial == id)
        {
            self.out.remove(i);
            self.pending.remove(&id);
            return false;
        }
        self.record_wait = Some(generation);
        true
    }
    pub fn waiting_for_favorites(&self, generation: u64) -> bool {
        matches!(
            self.pending.get(&self.favorite_ticket),
            Some(Pending::Favorites)
        ) || self.long_favorites
            && (self.long_query != Some((self.favorite_ticket, generation))
                || self
                    .pending
                    .values()
                    .any(|p| matches!(p, Pending::FavoriteBodies(..))))
    }
    pub(crate) fn abandon_action(&mut self) {
        let Some(id) = self.busy else { return };
        if id != 0 && !matches!(self.pending.get(&id), Some(Pending::Action(..))) {
            return;
        }
        self.busy = None;
        if id != 0 {
            self.pending.remove(&id);
        }
        self.out.retain(|p| match p.op {
            Op::Paste => false,
            Op::Request | Op::Perform | Op::RestoreThenPerform => p.serial != id,
            _ => true,
        });
    }
    pub fn input(&self) -> u64 {
        (self.ticket << 1) | self.enabled as u64
    }
    // A presentation change revokes unsent work. Clearing the native queue
    // alone would leave a permanent "busy" flag or a never-issued file view.
    pub fn advance(&mut self, token: u64) -> bool {
        if token == self.presentation {
            return false;
        }
        self.presentation = token;
        self.record_wait = None;
        // Replies from an older presentation are dropped by the host.
        // They must not hold up reads in the next visible session.
        self.pending
            .retain(|_, p| !matches!(p, Pending::Context(_) | Pending::Records(_)));
        let mut cancelled = false;
        let queue = std::mem::take(&mut self.out);
        for p in queue {
            if p.op == Op::Cleanup || p.presentation == token {
                self.out.push_back(p);
                continue;
            }
            cancelled = true;
            if matches!(p.op, Op::Request | Op::Perform | Op::RestoreThenPerform) {
                if matches!(self.pending.remove(&p.serial),Some(Pending::FileOpen(ref view)) if view==&self.file_view)
                {
                    self.file_view.clear();
                }
                if self.busy == Some(p.serial) {
                    self.busy = None;
                }
            }
        }
        if self.busy == Some(0) {
            self.busy = None
        }
        cancelled
    }
}
impl Host {
    pub fn arm(&mut self) {
        let s = &mut self.session;
        let v = &self.view;
        let m = &v.model;
        let enabled = s.active
            && s.visible
            && s.busy.is_none()
            && v.drag.is_none()
            && v.page == Page::Main
            && !v.hidden
            && v.menu.is_none()
            && !v.composing
            && m.active.is_some()
            && self.focus_order.is_none();
        // Match the original submission identity. Refining a query without
        // changing the selected object must not discard a valid Return.
        let key = (s.presentation, s.targets_changed, m.active, enabled);
        if s.last_input != Some(key) {
            s.last_input = Some(key);
            s.ticket = (s.ticket.wrapping_add(1) & 0x7fff_ffff_ffff_ffff).max(1);
            s.enabled = enabled;
        }
    }
    fn queue(&mut self, op: Op, serial: u64, bytes: Vec<u8>) {
        let s = &mut self.session;
        s.out.push_back(Packet {
            op,
            serial,
            bytes,
            presentation: s.presentation,
        });
        if s.out.len() == 1 {
            unsafe {
                PostMessageW(self.hwnd, REQUESTS, 0, 0);
            }
        }
    }
    pub fn dismiss(&mut self, restore: bool) {
        self.session.active = false;
        self.queue(if restore { Op::Restore } else { Op::Hide }, 0, Vec::new());
    }
    fn message_bytes(method: &str, args: Value) -> Vec<u8> {
        codec::encode(&json!({"method":method,"arguments":args}))
    }
    fn cleanup(&mut self, method: &str, args: Value) {
        self.queue(Op::Cleanup, 0, Self::message_bytes(method, args));
    }
    fn request(&mut self, method: &str, args: Value, what: Pending) -> u64 {
        let s = &mut self.session;
        s.serial = s.serial.wrapping_add(1).max(1);
        let n = s.serial;
        s.pending.insert(n, what);
        self.queue(Op::Request, n, Self::message_bytes(method, args));
        n
    }
    fn perform(&mut self, method: &str, args: Value, restore: bool) {
        if self.session.busy.is_some() || !self.session.active {
            return;
        }
        // Give a native launch its own ticket so a failed/stale request
        // cannot block the next click or launch over a newer query.
        let ticket = if self.session.standalone {
            self.session.serial = self.session.serial.wrapping_add(1).max(1);
            let id = self.session.serial;
            self.session.pending.insert(
                id,
                Pending::Action(self.view.model.generation, End::Hide, false),
            );
            id
        } else {
            0
        };
        self.session.busy = Some(ticket);
        self.queue(
            if restore {
                Op::RestoreThenPerform
            } else {
                Op::Perform
            },
            ticket,
            Self::message_bytes(method, args),
        );
    }
    pub fn visible_icons(&mut self) {
        if self
            .session
            .pending
            .values()
            .any(|v| matches!(v, Pending::Icons))
        {
            return;
        }
        let mut ids = vec![];
        for hit in &self.view.hits {
            if let Act::Open(i) = hit.a {
                if let Some(e) = self.view.model.items.get(i) {
                    if e.id.starts_with("app:")
                        && e.icon.is_empty()
                        && !self.session.icons.contains(&e.id)
                    {
                        self.session.icons.insert(e.id.clone());
                        ids.push(e.id.clone());
                        if ids.len() >= 24 {
                            break;
                        }
                    }
                }
            }
        }
        if !ids.is_empty() {
            self.request("launcher.visibleIcons", json!({"ids":ids}), Pending::Icons);
        }
    }
    pub fn load_index(&mut self, refresh: bool) {
        if !refresh
            && self
                .session
                .pending
                .contains_key(&self.session.index_ticket)
        {
            return;
        }
        self.catalog_request(
            if refresh {
                "launcher.refresh"
            } else {
                "launcher.snapshot"
            },
            json!({}),
            false,
        );
    }
    fn catalog_request(&mut self, method: &str, mut args: Value, write: bool) {
        if write && (!self.view.model.writable || self.session.busy.is_some()) {
            return;
        }
        if !self.session.index_revision.is_empty() {
            args["catalogRevision"] = json!(self.session.index_revision);
        }
        if self.view.model.items.is_empty() {
            self.view.loading = true
        }
        let ticket = self.request(method, args, Pending::Index { write });
        self.session.index_ticket = ticket;
        if write {
            self.session.busy = Some(ticket)
        }
    }
    fn change_entry(&mut self, method: &str, i: usize, mut args: Value) {
        let Some(it) = self.view.model.items.get(i) else {
            return;
        };
        if !matches!(it.source, Source::Catalog | Source::Unavailable) {
            return;
        }
        args["id"] = json!(it.id);
        self.catalog_request(method, args, true);
    }
    pub fn move_pin(&mut self, i: usize, to: usize) {
        let m = &self.view.model;
        if i == to || !(1..=2).any(|g| m.groups[g].contains(&i) && m.groups[g].contains(&to)) {
            return;
        }
        let target = m.items[to].id.clone();
        self.change_entry("launcher.move", i, json!({"targetId":target}));
    }
    fn close_files(&mut self) {
        let view = std::mem::take(&mut self.session.file_view);
        if !view.is_empty() {
            self.cleanup("fileSearch.close", json!({"view":view}));
        }
        self.view.pending_files = false;
        self.view.file_status.clear();
        self.view.model.more_files = false;
        self.session.file_offset = 0;
    }
    fn discard(&mut self) {
        self.session.env_generation += 1;
        let draft = std::mem::take(&mut self.session.draft);
        if !draft.is_empty() {
            self.cleanup("launcher.environmentDiscard", json!({"draft":draft}));
        }
        self.view.env_apps.clear();
        self.view.edit_name.clear();
        self.view.url_index = None;
    }
    pub fn clear_session(&mut self) {
        self.session.global_query.clear();
        self.session.active = false;
        self.session.visible = false;
        self.session.long_favorites = false;
        self.session.long_query = None;
        self.session.record_wait = None;
        self.cancel_interaction();
        self.session.out.retain(|p| p.op == Op::Cleanup);
        self.session.busy = None;
        self.session
            .pending
            .retain(|_, r| matches!(r, Pending::Environment(Env::Capture | Env::Edit, _)));
        if let Some((id, mut response)) = self.session.deferred_env.take() {
            self.accept_reply(id, response.take());
        }
        self.session.retry = false;
        self.session.file_failure = false;
        self.view.retry = false;
        self.close_files();
        self.discard();
        self.view.workspace = Workspace::default();
        self.view.can_paste.clear();
        self.view.environments.clear();
        self.view.reset();
        self.view.model.replace(
            |src| !matches!(src, Source::Catalog | Source::Unavailable),
            vec![],
        );
        self.view.hits.clear();
        self.clear_controls();
        self.gfx.erase(self.view.palette.bg);
    }
    pub(crate) fn scope(&mut self, scope: Scope) {
        let text = if scope == Scope::Global {
            std::mem::take(&mut self.session.global_query)
        } else {
            if self.view.model.scope == Scope::Global {
                self.session.global_query.clone_from(&self.view.model.query);
            }
            String::new()
        };
        self.view.page = Page::Main;
        self.view.model.scope = scope;
        self.set_text(&text);
        self.query(text, true);
        self.repaint();
        self.focus()
    }
    pub(crate) fn complete_query(&mut self, index: usize) -> bool {
        if self.view.composing
            || self.view.page != Page::Main
            || self.view.model.active != Some(index)
        {
            return false;
        }
        let Some(text) = self.view.model.ghost() else {
            return false;
        };
        let id = self.view.model.items[index].id.clone();
        self.set_text(&text);
        self.changed();
        let target = self.view.model.map.get(&id).copied();
        self.view.model.completed = target;
        self.view.model.rebuild();
        if let Some(i) = target {
            self.view.model.target(i);
        }
        self.focus();
        self.invalidate();
        true
    }
    pub fn query(&mut self, value: String, immediate: bool) {
        if self.session.standalone {
            self.session.abandon_action();
        }
        self.cancel_interaction();
        self.session.retry = false;
        self.session.file_failure = false;
        self.view.retry = false;
        self.view.hits.retain(|h| h.a == Act::Home);
        self.view.drag = None;
        self.view.tip = None;
        self.session.record_wait = None;
        self.session.file_offset = 0;
        self.view.change_query(value);
        self.schedule_search(immediate);
        self.invalidate()
    }
    pub fn schedule_after_capture(&mut self) {
        if let Some((id, result)) = self.session.deferred_env.take() {
            self.reply(id, result);
            return;
        }
        if self.view.page == Page::Environments && !self.view.loading && self.session.busy.is_none()
        {
            self.environment(Env::List, None);
        }
        if self.view.page != Page::Main {
            return;
        }
        self.load_index(false);
        if self.view.model.scope == Scope::Global
            && self.view.model.searching()
            && self.view.pending_files
        {
            self.schedule_search(false);
        }
    }
    pub(crate) fn resume_query(&mut self) {
        if !self.session.active || self.view.page != Page::Main || !self.view.model.searching() {
            return;
        }
        let current = self.view.model.generation;
        let pending = self.session.pending.values().any(|p| match p {
            Pending::Context(g) | Pending::Records(g) | Pending::Files(g) => *g == current,
            Pending::FileOpen(view) => view == &self.session.file_view,
            _ => false,
        });
        if self.view.pending_files && !pending {
            self.schedule_search(false)
        } else {
            self.search_long_favorites()
        }
    }
    fn schedule_search(&mut self, immediate: bool) {
        unsafe {
            KillTimer(self.hwnd, TIMER_SEARCH);
        }
        if !self.session.active || self.view.page != Page::Main {
            return;
        }
        let private = self.view.model.scope != Scope::Global;
        if private
            || !self.session.files_available
            || self.view.composing
            || !self.view.model.searching()
        {
            self.close_files();
        }
        if !private && !self.session.files_available && self.view.model.searching()
            && !self.view.composing && self.view.model.rows.is_empty()
        {
            self.view.file_status = "启用文件搜索".into();
        }
        if self.view.composing {
            self.view.model.active = None;
            self.view.model.rows.clear();
            return;
        }
        if !self.view.model.searching()
            || (!private && !self.session.files_available && !self.session.long_favorites)
        {
            return;
        }
        self.view.pending_files = private || self.session.files_available;
        if immediate {
            self.search_now();
        } else {
            unsafe {
                SetTimer(self.hwnd, TIMER_SEARCH, if private { 70 } else { 60 }, None);
            }
        }
    }
    pub fn search_now(&mut self) {
        let gen = self.view.model.generation;
        if !self.session.active
            || self.view.composing
            || self.view.page != Page::Main
            || !self.view.model.searching()
        {
            return;
        }
        if self.view.model.scope != Scope::Global {
            if self.session.defer_records(gen) {
                return;
            }
            if !self.view.workspace.valid() {
                self.request(
                    "launcher.workspaceContext",
                    json!({}),
                    Pending::Context(gen),
                );
            } else {
                self.request("launcher.workspace",json!({"target":self.view.workspace,"scope":self.view.model.scope.key(),"action":"query","query":self.view.model.query.trim()}),Pending::Records(gen));
            }
            return;
        }
        self.search_long_favorites();
        if !self.session.files_available {
            return;
        }
        if self.session.file_view.is_empty() {
            let view = format!(
                "launcher-search-{}-{}-{}",
                std::process::id(),
                self.session.presentation,
                self.session.serial + 1
            );
            self.request(
                "fileSearch.open",
                json!({"view":view}),
                Pending::FileOpen(view.clone()),
            );
            self.session.file_view = view;
        } else if !self
            .session
            .pending
            .values()
            .any(|what| matches!(what,Pending::FileOpen(view) if *view==self.session.file_view))
        {
            self.file_query(gen);
        }
    }
    fn search_long_favorites(&mut self) {
        let m = &self.view.model;
        let key = (self.session.favorite_ticket, m.generation);
        if !self.session.active
            || self.view.composing
            || self.view.page != Page::Main
            || !self.session.long_favorites
            || m.scope != Scope::Global
            || !m.searching()
            || self.session.long_query == Some(key)
        {
            return;
        }
        self.session.long_query = Some(key);
        // Keep at most one disk scan in flight. A burst of typing only
        // queues the last generation when the previous lookup finishes.
        if !self
            .session
            .pending
            .values()
            .any(|p| matches!(p, Pending::FavoriteBodies(..)))
        {
            self.request(
                "favorites.quickMatches",
                json!({"query":m.query.trim()}),
                Pending::FavoriteBodies(key.0, key.1),
            );
        }
    }
    fn file_query(&mut self, generation: u64) {
        self.file_page(generation, 0);
    }
    fn file_page(&mut self, generation: u64, offset: usize) {
        if self.session.file_view.is_empty()
            || self.view.model.scope != Scope::Global
            || self
                .session
                .pending
                .values()
                .any(|p| matches!(p,Pending::Files(v) if *v==generation))
        {
            return;
        }
        self.request(
            "fileSearch.query",
            json!({"view":self.session.file_view,"text":self.view.model.query.trim(),"offset":offset}),
            Pending::Files(generation),
        );
    }
    pub fn retry(&mut self) {
        self.view.status.clear();
        self.session.retry = false;
        if self.view.model.scope != Scope::Global {
            self.view.model.generation += 1;
            self.search_now();
        } else if self.session.file_failure {
            self.close_files();
            self.session.file_failure = false;
            self.view.model.generation += 1;
            self.schedule_search(true);
        } else {
            self.load_index(true)
        }
        self.focus()
    }
    fn change_page(&mut self, page: Page) {
        self.session.env_generation += 1;
        self.cancel_interaction();
        self.session.retry = false;
        let previous = self.view.page;
        if previous == Page::Environments && page == Page::Editing {
            self.view.env_return_offset = self.view.scroll;
        }
        self.view.page = page;
        self.view.confirm = None;
        self.view.menu = None;
        self.view.scroll = if previous == Page::Editing && page == Page::Environments {
            std::mem::take(&mut self.view.env_return_offset)
        } else {
            0.
        };
        self.view.hovered = Act::None;
        self.view.status.clear();
        self.view.tween = Default::default();
        self.view.loading = false;
        self.view.url_index = None;
        self.sync_page();
        if page == Page::Main && self.view.pending_files {
            self.schedule_search(false);
        }
    }
    pub fn back(&mut self) {
        if self.view.menu.take().is_some() || std::mem::take(&mut self.view.hidden) {
            self.repaint();
            self.focus();
            return;
        }
        if self.view.confirm.take().is_some() {
            self.invalidate();
            return;
        }
        if self.session.busy.is_some() && matches!(self.view.page, Page::Translate | Page::Editing)
        {
            return;
        }
        match self.view.page {
            Page::Editing => {
                self.discard();
                self.change_page(Page::Environments);
            }
            Page::Environments => {
                // Returning to search must not wait for a background capture. Keep the
                // pending record so a late draft can still be discarded by its own ID.
                if self.session.busy.is_some_and(|id| {
                    matches!(
                        self.session.pending.get(&id),
                        Some(Pending::Environment(..))
                    )
                }) {
                    self.session.busy = None;
                }
                self.change_page(Page::Main);
                self.load_index(false);
            }
            Page::Translate => {
                self.view.translation.clear();
                self.change_page(Page::Main);
            }
            Page::Main if self.view.model.scope != Scope::Global => self.scope(Scope::Global),
            _ => self.dismiss(true),
        }
    }
    fn environment(&mut self, op: Env, index: Option<usize>) {
        if self.session.busy.is_some() {
            return;
        }
        let mut args = json!({});
        if let Some(i) = index {
            let Some(row) = self.view.environments.get(i) else {
                return;
            };
            args["id"] = json!(row.id);
        }
        if op == Env::Save {
            if self.view.edit_name.trim().is_empty() || self.session.draft.is_empty() {
                return;
            }
            if let Some((index, range)) = self
                .view
                .env_apps
                .iter()
                .enumerate()
                .filter(|(_, (pos, enabled))| *enabled && pos.browser)
                .find_map(|(index, (pos, _))| {
                    let range = crate::workspace::desktop::invalid_environment_address(
                        pos.extra.as_deref()?,
                    )?;
                    Some((index, range))
                })
            {
                self.focus_address(index, range);
                self.prompt("请使用不含登录凭据的 http 或 https 网址");
                return;
            }
            let selected = self
                .view
                .env_apps
                .iter()
                .filter(|(_, checked)| *checked)
                .map(|(p, _)| p.selection())
                .collect::<Vec<_>>();
            if selected.is_empty() {
                return;
            }
            args = json!({"draft":self.session.draft,"name":self.view.edit_name.trim(),"selection":selected});
        }
        self.view.loading = true;
        self.view.confirm = None;
        let ticket = self.request(
            op.method(),
            args,
            Pending::Environment(op, self.session.env_generation),
        );
        self.session.busy = Some(ticket);
    }
}

impl Host {
    fn open(&mut self, i: usize) {
        if self.view.composing || self.view.drag.is_some() {
            return;
        }
        let Some(e) = self.view.model.items.get(i) else {
            return;
        };
        if e.source != Source::Catalog {
            self.use_result(i, "");
            return;
        }
        match e.action.as_str() {
            "clipboard" => self.scope(Scope::Clipboard),
            "todo" => self.scope(Scope::Todo),
            "translate" => {
                self.view.translation.clear();
                self.view.language = 0;
                self.change_page(Page::Translate);
            }
            _ if e.kind == "environment" => {
                self.perform("launcher.environmentRun", json!({"id":e.id}), false)
            }
            _ => {
                let mut args = json!({"id":e.id});
                let q = self.view.model.query.trim();
                if !q.is_empty() {
                    args["query"] = json!(q)
                }
                self.perform(
                    "perform",
                    args,
                    matches!(e.action.as_str(), "screenshot" | "ocr" | "record"),
                );
            }
        }
    }
    pub fn drag_file(&mut self, i: usize) {
        self.use_result(i, "drag")
    }
    fn use_result(&mut self, i: usize, op: &str) {
        let m = &self.view.model;
        if !self.session.active
            || self.session.busy.is_some()
            || self.view.composing
            || !m.rows.contains(&i)
        {
            return;
        }
        let Some(e) = m.items.get(i) else { return };
        let Some((method, args, end)) = action_for(
            e,
            op,
            &self.view.workspace,
            self.session.presentation,
            !self.view.can_paste.is_empty(),
        ) else {
            return;
        };
        let ticket = self.request(method, args, Pending::Action(m.generation, end, e.file()));
        self.session.busy = Some(ticket);
    }
    pub fn submit(&mut self) {
        if self.session.enabled
            && !self.view.composing
            && self.session.active
            && self.session.busy.is_none()
            && self.ime_until.is_none_or(|until| Instant::now() >= until)
        {
            if let Some(i) = self.view.model.active {
                self.open(i)
            }
        }
    }
    pub fn execute(&mut self, action: Act) {
        if !self.session.active
            || self.view.composing
                && self.view.page == Page::Main
                && !matches!(action, Act::Focus | Act::Home)
        {
            return;
        }
        if action == Act::Back || action == Act::CloseOverlay {
            self.back();
            return;
        }
        if self.session.busy.is_some() {
            return;
        }
        let action = if let Act::MenuItem(n) = action {
            let Some(menu) = self.view.menu.take() else {
                return;
            };
            let Some((_, _, chosen)) = menu.rows.get(n) else {
                return;
            };
            self.repaint();
            self.focus();
            *chosen
        } else {
            action
        };
        self.view.tip = None;
        self.focus_order = None;
        match action {
            Act::Focus if self.view.url_index.is_some() => self.end_url(),
            Act::None | Act::Focus => self.focus(),
            Act::Retry => self.retry(),
            Act::CloseOverlay | Act::Back => self.back(),
            Act::Home => self.perform("home", json!({}), false),
            Act::Complete(i) => {
                self.complete_query(i);
            }
            Act::Clear => {
                self.set_text("");
                self.changed();
                self.focus()
            }
            Act::ClearRecent => self.catalog_request("launcher.clearRecent", json!({}), true),
            Act::Edit => {
                self.view.toggle_editing(std::time::Instant::now());
                self.focus()
            }
            Act::Page(g, d) => {
                self.view.model.turn(g, d);
                self.view.tween = Default::default();
                self.view.reveal_selection();
                self.focus()
            }
            Act::Hidden => {
                self.view.hidden = true;
                self.view.hidden_since = Some(Instant::now());
                self.view.hidden_scroll = 0.;
                self.repaint();
                self.focus()
            }
            Act::RevealAll => self.catalog_request("launcher.restoreHidden", json!({}), true),
            Act::Open(i) => {
                if self.view.model.editing
                    && self
                        .view
                        .model
                        .items
                        .get(i)
                        .is_some_and(|e| self.view.model.prefs.pinned.contains(&e.id))
                {
                    self.view
                        .request_menu(Some(i), self.view.w - 268., self.view.h - 42.);
                } else {
                    self.open(i)
                }
            }
            Act::Pin(i) => {
                let Some(entry) = self.view.model.items.get(i) else {
                    return;
                };
                let pinned = !self.view.model.prefs.pinned.contains(&entry.id);
                self.change_entry("launcher.pin", i, json!({"pinned":pinned}));
            }
            Act::Hide(i) | Act::Unhide(i) => self.change_entry(
                "launcher.hide",
                i,
                json!({"hidden":matches!(action,Act::Hide(_))}),
            ),
            Act::Refresh => {
                self.load_index(true);
                self.focus()
            }
            Act::Copy(i) => self.use_result(i, "copy"),
            Act::Paste(i) => self.use_result(i, "paste"),
            Act::Reveal(i) => self.use_result(i, "reveal"),
            Act::SaveFavorite(i) => self.use_result(i, "favorite"),
            Act::Locate(i) => self.use_result(i, "locate"),
            Act::Send(i) => self.use_result(i, "send"),
            Act::More => {
                let m = &self.view.model;
                if self.view.page == Page::Main
                    && !self.view.composing
                    && m.scope == Scope::Global
                    && m.searching()
                    && (m.more_files || !self.view.file_status.is_empty())
                {
                    if self.view.pending_files {
                        return;
                    }
                    let generation = m.generation;
                    self.view.pending_files = true;
                    if self.session.file_view.is_empty() {
                        let view = format!("launcher-search-{}-{}-{}", std::process::id(),
                            self.session.presentation, self.session.serial + 1);
                        self.request(
                            "fileSearch.open",
                            json!({"view":view, "enable":true}),
                            Pending::FileOpen(view.clone()),
                        );
                        self.session.file_view = view;
                    } else {
                        self.file_page(generation, self.session.file_offset);
                    }
                    self.invalidate();
                }
            }
            Act::Envs => {
                self.change_page(Page::Environments);
                self.environment(Env::List, None);
            }
            Act::Record => self.environment(Env::Capture, None),
            Act::EnvEdit(i) => self.environment(Env::Edit, Some(i)),
            Act::EnvMore(i) => {
                let y = self
                    .view
                    .hits
                    .iter()
                    .find(|h| h.a == action)
                    .map_or(64., |hit| hit.b.y + 20.);
                self.view.panel_menu(
                    self.view.w - 275.,
                    y,
                    vec![
                        ("", "创建桌面快捷方式".into(), Act::EnvShortcut(i)),
                        ("", "用当前窗口更新…".into(), Act::EnvReplace(i)),
                        ("", "删除环境…".into(), Act::EnvConfirm(i)),
                    ],
                );
            }
            Act::EnvConfirm(i) => self.view.confirm = Some(i),
            Act::EnvCancel => self.view.confirm = None,
            Act::EnvReplace(i) => self.environment(Env::Capture, Some(i)),
            Act::EnvShortcut(i) => self.environment(Env::Shortcut, Some(i)),
            Act::EnvToggle(i) => {
                if let Some(row) = self.view.env_apps.get_mut(i) {
                    row.1 = !row.1
                }
                if self.view.url_index == Some(i) {
                    self.end_url();
                }
            }
            Act::Expand(i) => {
                self.view.expand_browser(i);
                if self.view.url_index == Some(i) {
                    self.end_url();
                }
            }
            Act::Tab(i, j) => {
                if let Some((p, true)) = self.view.env_apps.get_mut(i) {
                    if let Some(tab) = p.pages.get_mut(j) {
                        tab.omitted = !tab.omitted
                    }
                }
            }
            Act::PickTabs(i, all) => {
                if let Some((p, true)) = self.view.env_apps.get_mut(i) {
                    p.choose_tabs(all)
                }
            }
            Act::Extra(i) => self.start_url(i),
            Act::EnvSave => {
                self.end_url();
                self.changed();
                self.environment(Env::Save, None);
            }
            Act::EnvRun(i) => {
                if let Some(item) = self.view.environments.get(i) {
                    self.perform("launcher.environmentRun", json!({"id":item.id}), false);
                }
            }
            Act::EnvDelete(i) => {
                if self.view.confirm == Some(i) {
                    self.environment(Env::Delete, Some(i))
                }
            }
            Act::Lang(i) => {
                if i < LANGUAGE_CODES.len() {
                    self.view.language = i;
                }
                self.focus()
            }
            Act::Translate => {
                self.changed();
                let input = &self.view.translation;
                if !input.trim().is_empty()
                    && !self.view.composing
                    && input.encode_utf16().count() <= TRANSLATE_LIMIT
                {
                    let target = LANGUAGE_CODES[self.view.language];
                    let ticket = self.request(
                        "launcher.translate",
                        json!({"text":input,"target":target}),
                        Pending::Action(self.view.model.generation, End::Translate, false),
                    );
                    self.session.busy = Some(ticket);
                    self.repaint();
                }
            }
            Act::MenuItem(_) => {}
        }
        self.invalidate()
    }
}

fn action_for(
    e: &Entry,
    action: &str,
    workspace: &Workspace,
    presentation: u64,
    paste_target: bool,
) -> Option<(&'static str, Value, End)> {
    if e.sensitive || e.server_id.is_empty() {
        return None;
    }
    let paste = action == "paste";
    if paste && (!paste_target || !e.text_record()) {
        return None;
    }
    let operation = match action {
        "paste" => "copy",
        "" if e.kind == "todo" => "locate",
        "" if e.reveal_only && e.managed => "locate",
        "" if e.reveal_only => "reveal",
        "reveal" if e.managed => return None,
        "" if e.file() => "open",
        "" => "copy",
        "copy" if e.kind == "todo" => "copyTitle",
        other => other,
    };
    let end = match operation {
        "drag" if e.file() && !e.is_directory && !e.reveal_only => End::Drag,
        "copy" if paste => End::Paste,
        "copy" | "copyTitle" | "favorite" => End::Restore,
        "send" if e.file() && !e.is_directory && workspace.valid() && workspace.online => {
            End::Restore
        }
        "locate" | "reveal" | "open" => End::Hide,
        _ => return None,
    };
    let mut args = json!({"id":e.server_id,"action":operation});
    let method = match &e.source {
        Source::Workspace { revision } if workspace.valid() => {
            args["scope"] = json!(e.kind);
            args["target"] = json!(workspace);
            if e.kind == "todo" && revision.is_none() {
                return None;
            }
            if let Some(v) = revision {
                args["revision"] = json!(v);
                if e.kind == "todo" && !e.badge.is_empty() {
                    args["day"] = json!(&e.badge);
                }
            }
            "launcher.workspace"
        }
        Source::File { view } => {
            args["view"] = json!(view);
            if operation == "copy" {
                args["action"] = json!("copyFile");
            }
            "fileSearch.action"
        }
        Source::Favorite { updated, .. } => {
            args["launcher"] = Value::Bool(true);
            args["updatedAt"] = json!(updated);
            if operation == "locate" {
                "favorites.locate"
            } else {
                "favorites.use"
            }
        }
        _ => return None,
    };
    if operation == "drag" {
        args["presentation"] = json!(presentation)
    }
    if operation == "send" {
        args["target"] = json!(workspace)
    }
    Some((method, args, end))
}

impl Host {
    fn failure(&mut self, reason: &str) {
        self.session.retry = self.view.page == Page::Main;
        self.view.retry = self.session.retry;
        self.prompt(if reason.trim().is_empty() {
            "操作未完成，请重试。"
        } else {
            reason
        });
    }
    fn update_workspace(&mut self, workspace: Workspace) {
        if self.view.model.scope != Scope::Global
            && self.view.workspace.valid()
            && !self.view.workspace.matches(&workspace)
        {
            self.session.global_query.clear();
            self.scope(Scope::Global);
        }
        if self.view.workspace != workspace {
            self.view.menu = None;
        }
        self.view.workspace = workspace;
    }
    // Invalidates stale numeric hit targets before installing a changed result set.
    fn update_rows(&mut self, kind: impl Fn(&Source) -> bool, rows: Vec<Entry>) {
        self.replace_rows(|m| m.replace(kind, rows));
        self.view.update_paths();
    }
    fn index_result(&mut self, mut data: Value, write: bool) {
        if let Some(w) = data.get_mut("workspace") {
            self.update_workspace(serde_json::from_value(w.take()).unwrap_or_default());
        }
        if let Some(revision) = data["catalogRevision"].as_str() {
            self.session.index_revision = revision.into();
        }
        let files = data["fileSearchAvailable"]
            .as_bool()
            .unwrap_or(self.session.files_available);
        if self.replace_rows(|model| model.catalog(data)) {
            self.session.icons.clear();
            self.gfx.invalidate_icons();
        }
        self.view.update_paths();
        if files != self.session.files_available {
            self.session.files_available = files;
            self.close_files();
            self.update_rows(|r| matches!(r, Source::File { .. }), vec![]);
            self.schedule_search(false);
        }
        if self.session.active && !write {
            self.session.favorite_ticket =
                self.request("favorites.quickList", json!({}), Pending::Favorites);
        }
        if write && self.session.active {
            self.repaint();
            self.focus();
        }
    }
    fn environment_result(&mut self, operation: Env, mut result: Value) {
        match operation {
            Env::Capture | Env::Edit => {
                let draft = text(&result, "draft").to_owned();
                if draft.is_empty() {
                    self.failure("记录已过期，请重新选择窗口。");
                    return;
                }
                self.session.draft = draft;
                let Ok(list) = serde_json::from_value::<Vec<Placement>>(result["windows"].take())
                else {
                    self.discard();
                    self.failure("窗口记录无法读取，请重试。");
                    return;
                };
                self.view.env_apps = list.into_iter().map(|p| (p, true)).collect();
                self.view.edit_name = text(&result, "name").to_owned();
                self.change_page(Page::Editing);
            }
            Env::Shortcut => self.prompt("已创建桌面快捷方式"),
            _ => {
                // A row index can identify a different environment after a refresh.
                self.cancel_interaction();
                self.view.hits.clear();
                self.view.environments =
                    serde_json::from_value(result["items"].take()).unwrap_or_default();
                if operation == Env::Save {
                    self.session.draft.clear();
                    self.discard();
                    // A save promotes the edited item to the top.
                    self.view.env_return_offset = 0.;
                    self.change_page(Page::Environments);
                    self.prompt("工作环境已保存");
                } else if operation == Env::Delete {
                    self.prompt("工作环境已删除");
                }
            }
        }
    }
    pub fn reply(&mut self, id: u64, response: Value) {
        // During a screenshot the desktop owns focus, including while a draft
        // is being prepared. Resume that response only in the same visible view.
        if !self.session.active
            && self.session.visible
            && matches!(
                self.session.pending.get(&id),
                Some(Pending::Environment(..))
            )
        {
            self.session.deferred_env = Some((id, response));
            return;
        }
        let identity = |m: &crate::model::Model| {
            m.active
                .and_then(|i| m.items.get(i))
                .map(|e| (e.id.clone(), e.server_id.clone(), e.source.clone()))
        };
        let old = identity(&self.view.model);
        self.accept_reply(id, response);
        if identity(&self.view.model) != old {
            self.session.targets_changed = self.session.targets_changed.wrapping_add(1);
        }
    }
    fn accept_reply(&mut self, id: u64, mut response: Value) {
        let Some(task) = self.session.pending.remove(&id) else {
            return;
        };
        if self.session.busy == Some(id) {
            self.session.busy = None;
            self.invalidate();
        }
        let ok = truth(&response, "ok");
        let data = response["result"].take();
        let reason = text(&response, "message");
        let active = self.session.active && self.view.page == Page::Main;
        let current = self.view.model.generation;
        match task {
            Pending::Icons if ok && active => {
                if let Some(values) = data.as_object() {
                    let model = &mut self.view.model;
                    for (id, v) in values {
                        if let Some(&i) = model.map.get(id) {
                            if let Some(icon) = v.as_str() {
                                model.items[i].icon = icon.into()
                            }
                        }
                    }
                }
            }
            Pending::Index { write } if self.session.index_ticket == id => {
                self.view.loading = false;
                if ok {
                    if !write && truth(&data, "unchanged") {
                        return;
                    }
                    // Keep the request alive only for the matching snapshot.
                    // A new request or a closed presentation supersedes both replies.
                    if !write && truth(&data, "refreshing") {
                        self.session
                            .pending
                            .insert(id, Pending::Index { write: false });
                    }
                    self.index_result(data, write)
                } else if active {
                    self.failure(reason)
                }
            }
            Pending::Favorites if self.session.favorite_ticket == id && self.session.visible => {
                let items = if ok { data::favorites(&data) } else { vec![] };
                self.session.long_favorites = ok && truth(&data, "deferred");
                self.update_rows(|s| matches!(s, Source::Favorite { .. }), items);
                self.search_long_favorites();
            }
            Pending::FavoriteBodies(ticket, g)
                if active && self.view.model.scope == Scope::Global =>
            {
                if ticket == self.session.favorite_ticket && g == current && ok {
                    self.replace_rows(|m| m.match_bodies(g, &data));
                    self.view.update_paths();
                } else if (ticket, g) != (self.session.favorite_ticket, current)
                    && self.session.long_query == Some((self.session.favorite_ticket, current))
                {
                    self.session.long_query = None;
                    self.search_long_favorites();
                }
            }
            Pending::Context(g)
                if active && g == current && self.view.model.scope != Scope::Global =>
            {
                let target: Workspace = serde_json::from_value(data).unwrap_or_default();
                if ok && target.valid() {
                    self.update_workspace(target);
                    self.search_now();
                } else {
                    self.view.pending_files = false;
                    self.failure(if ok {
                        "请先选择工作区。"
                    } else {
                        reason
                    })
                }
            }
            Pending::Records(g)
                if active && g == current && self.view.model.scope != Scope::Global =>
            {
                self.view.pending_files = false;
                if ok {
                    self.update_rows(
                        |s| matches!(s, Source::Workspace { .. }),
                        data::records(&data, self.view.model.scope),
                    );
                } else {
                    self.failure(reason)
                }
            }
            Pending::Context(_) | Pending::Records(_) => {
                if self.session.record_wait.take() == Some(current)
                    && active
                    && !self.view.composing
                    && self.view.model.scope != Scope::Global
                {
                    self.search_now()
                }
            }
            Pending::FileOpen(view) if self.session.file_view == view => {
                let status = text(&data, "status");
                if active
                    && ok
                    && status == "ready"
                    && self.view.model.scope == Scope::Global
                    && self.view.model.searching()
                {
                    self.session.files_available = true;
                    self.view.file_status.clear();
                    // A new query may have arrived during fileSearch.open. Only the
                    // latest input can be issued, once its debounce has expired.
                    unsafe {
                        KillTimer(self.hwnd, TIMER_SEARCH);
                    }
                    if !self.view.composing {
                        self.search_long_favorites();
                        self.file_query(current);
                    }
                } else {
                    self.close_files();
                    if active {
                        self.view.file_status = match status {
                            "indexing" | "enabling" => "文件索引正在准备",
                            "setup" | "missing" | "stopped" => "启用文件搜索",
                            _ => "重试文件搜索",
                        }
                        .into();
                    }
                }
            }
            Pending::Files(g)
                if g == current
                    && active
                    && self.view.model.scope == Scope::Global
                    && !self.session.file_view.is_empty() =>
            {
                self.view.pending_files = false;
                if ok {
                    let files = data::files(&data, &self.session.file_view);
                    let append = data::number(&data, "offset") > 0;
                    self.session.file_offset = data::number(&data, "next") as usize;
                    self.view.model.more_files = data::number(&data, "total") > self.session.file_offset as u64;
                    self.view.file_status.clear();
                    self.update_rows(|s| !append && matches!(s, Source::File { .. }), files);
                } else {
                    self.view.file_status = "重试文件搜索".into();
                }
            }
            Pending::Action(g, end, is_file) if self.session.active && g == current => {
                if ok {
                    match end {
                        End::Drag if truth(&data, "dropped") => self.dismiss(false),
                        End::Drag => self.focus(),
                        End::Paste => {
                            let n = data::number(&data, "sequence");
                            if n == 0 || n > u32::MAX.into() {
                                self.reject_paste();
                            } else {
                                self.session.busy = Some(0);
                                self.queue(Op::Paste, n, vec![]);
                            }
                        }
                        End::Restore => self.dismiss(true),
                        End::Hide | End::Translate => self.dismiss(false),
                    }
                } else {
                    self.session.file_failure = is_file;
                    if is_file {
                        self.view.model.locked = true;
                    }
                    self.failure(reason)
                }
            }
            Pending::Environment(op, token) => {
                if token != self.session.env_generation || !self.session.active {
                    if matches!(op, Env::Edit | Env::Capture)
                        && ok
                        && !text(&data, "draft").is_empty()
                    {
                        self.cleanup(
                            "launcher.environmentDiscard",
                            json!({"draft":text(&data,"draft")}),
                        );
                    }
                    return;
                }
                self.view.loading = false;
                if ok {
                    self.environment_result(op, data)
                } else {
                    self.failure(reason)
                }
            }
            _ => {}
        }
        self.invalidate();
    }
    pub fn reject_paste(&mut self) {
        self.session.busy = None;
        self.view.can_paste.clear();
        // Reloading the application index cannot repair a changed edit control.
        self.view.retry = false;
        self.session.retry = false;
        self.prompt("原输入框或剪贴板已变化，未自动粘贴。");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Model;
    #[test]
    fn capture_revokes_unsent_work_but_keeps_cleanup_and_in_flight_drafts() {
        let mut s = Session {
            presentation: 7,
            busy: Some(2),
            file_view: "old".into(),
            ..Default::default()
        };
        s.pending.insert(1, Pending::Index { write: false });
        s.pending.insert(2, Pending::FileOpen("old".into()));
        s.pending.insert(3, Pending::Environment(Env::Capture, 4));
        for (op, serial) in [(Op::Request, 1), (Op::Request, 2), (Op::Cleanup, 0)] {
            s.out.push_back(Packet {
                op,
                serial,
                presentation: 7,
                bytes: vec![],
            });
        }
        assert!(s.advance(8));
        assert!(s.busy.is_none() && s.file_view.is_empty());
        assert_eq!(s.pending.len(), 1);
        assert!(s.pending.contains_key(&3));
        assert_eq!(s.out.len(), 1);
        assert!(s.out.front().unwrap().op == Op::Cleanup);
        s.busy = Some(0);
        s.out.push_back(Packet {
            op: Op::Paste,
            serial: 3,
            presentation: 8,
            bytes: vec![],
        });
        s.advance(9);
        assert!(s.pending.contains_key(&3) && s.busy.is_none());
    }
    #[test]
    fn abandoned_activation_releases_busy_and_keeps_unrelated_work() {
        let mut s = Session {
            busy: Some(71),
            ..Default::default()
        };
        s.pending.insert(71, Pending::Action(8, End::Paste, false));
        s.pending.insert(72, Pending::Index { write: true });
        for (serial, op) in [(71, Op::Perform), (72, Op::Request), (0, Op::Cleanup)] {
            s.out.push_back(Packet {
                serial,
                op,
                bytes: vec![],
                presentation: 5,
            });
        }
        s.abandon_action();
        assert!(s.busy.is_none() && !s.pending.contains_key(&71));
        assert_eq!(s.out.len(), 2);
        assert!(s.pending.contains_key(&72));
        s.busy = Some(72);
        s.abandon_action();
        assert_eq!(s.busy, Some(72));
    }
    #[test]
    fn scoped_results_never_surface_globally_or_lose_revision() {
        let mut m = Model::new();
        m.phone = true;
        let data = json!({"rows":[{"id":"17","title":"计划","detail":"图表.xlsx","revision":9223372036854775806i64},{"id":"2","secret":true,"title":"计划"},{"id":"3","sensitive":true,"title":"计划"}]});
        for record in data::records(&data, Scope::Todo) {
            m.add(record);
        }
        assert_eq!(m.items.len(), 1);
        m.change("计划".into());
        assert!(m.rows.is_empty());
        m.scope = Scope::Todo;
        m.change("图表".into());
        assert_eq!(m.rows.len(), 1);
        let e = &m.items[0];
        let mut workspace = Workspace::default();
        assert!(action_for(e, "", &workspace, 1, false).is_none());
        workspace.device_id = Some("local".into());
        workspace.generation = Some(19);
        let (method, body, _) = action_for(e, "copy", &workspace, 1, false).unwrap();
        assert_eq!(method, "launcher.workspace");
        assert_eq!(body["action"], "copyTitle");
        assert_eq!(body["revision"], 9223372036854775806i64);
        assert_eq!(body["target"]["generation"], 19);
    }
    #[test]
    fn actions_are_id_bound_and_no_unsafe_drag_or_paste_is_offered() {
        let view = "v-3";
        let files = data::files(
            &json!({"rows":[
               {"id":"token-1","name":"图纸.dwg","path":"D:\\demo\\图纸.dwg"},
               {"id":"token-2","name":"脚本.cmd","path":"D:\\demo\\脚本.cmd","revealOnly":true}
            ]}),
            view,
        );
        let workspace = Workspace::default();
        let (_, args, _) = action_for(&files[0], "drag", &workspace, 7, false).unwrap();
        assert_eq!(
            args,
            json!({"id":"token-1","view":"v-3","action":"drag","presentation":7})
        );
        assert!(action_for(&files[1], "drag", &workspace, 7, false).is_none());
        assert!(action_for(&files[0], "send", &workspace, 7, false).is_none());
        assert!(action_for(&files[0], "paste", &workspace, 7, true).is_none());
        assert_eq!(
            action_for(&files[1], "", &workspace, 7, false).unwrap().1["action"],
            "reveal"
        );
    }
    #[test]
    fn managed_favorites_do_not_offer_internal_paths() {
        let data = data::favorites(
            &json!({"items":[{"kind":"file","id":"managed","title":"备份","managed":true,"revealOnly":true,"fileName":"备份.bin","updatedAt":2}]}),
        );
        let item = &data[0];
        for op in ["copyPath", "reveal"] {
            assert!(action_for(item, op, &Workspace::default(), 1, false).is_none());
        }
        let (route, _, _) = action_for(item, "", &Workspace::default(), 1, false).unwrap();
        assert_eq!(route, "favorites.locate");
        assert!(action_for(item, "copy", &Workspace::default(), 1, false).is_some());
    }

    #[test]
    fn committed_input_removes_only_previous_results_and_reindexes_following_rows() {
        let mut m = Model::new();
        m.catalog(json!({"entries":[{"id":"app:a","name":"项目清单"}],"pinned":["app:a"]}));
        m.change("项目".into());
        m.replace(
            |_| false,
            data::files(
                &json!({"rows":[{"id":"doc","name":"项目.docx","path":"D:\\项目.docx"}]}),
                "v",
            ),
        );
        m.add(Entry {
            id: "old-clipboard".into(),
            kind: "clipboard".into(),
            name: "项目".into(),
            source: Source::Workspace { revision: Some(5) },
            ..Entry::default()
        });
        m.add(Entry {
            id: "app:b".into(),
            name: "资料".into(),
            keywords: "zl ziliao".into(),
            ..Entry::default()
        });
        let before = m.generation;
        m.change_input("zl".into());
        assert_eq!(m.generation, before + 1);
        assert_eq!(m.map.len(), 2);
        assert_eq!(m.items[m.map["app:b"]].name, "资料");
        assert_eq!(m.active, Some(m.map["app:b"]));
        m.change_input(String::new());
        assert_eq!(m.active, Some(m.map["app:a"]));
        assert!(m.body_hits.is_empty());
    }
    #[test]
    fn incremental_catalog_and_late_files_keep_the_explicit_target() {
        let mut m = Model::new();
        m.catalog(json!({"entries":[{"id":"app:a","name":"项目清单"},{"id":"app:b","name":"项目记录"}],"pinned":["app:b"]}));
        m.change("项目".into());
        let target = m.map["app:b"];
        m.target(target);
        let order = m.rows.clone();
        let files = data::files(
            &json!({"rows":[{"id":"doc","name":"项目.docx","path":"D:\\项目.docx"}]}),
            "v",
        );
        m.replace(|r| matches!(r, Source::File { .. }), files);
        assert_eq!(m.active, Some(target));
        assert!(m.rows.starts_with(&order));
        let next = data::files(
            &json!({"rows":[{"id":"doc2","name":"项目附件.pdf","path":"D:\\项目附件.pdf"}]}),
            "v",
        );
        m.replace(|_| false, next);
        assert_eq!(m.active, Some(target));
        assert!(m.rows.starts_with(&order));
        for token in ["doc", "doc2"] {
            assert!(m.rows.iter().any(|&i| m.items[i].server_id == token));
        }
        m.catalog(json!({"entries":null,"pinned":["app:b"]}));
        assert_eq!(m.active, Some(target));
        m.change("项目".into());
        assert_eq!(m.items[m.active.unwrap()].server_id, "doc");
    }
    #[test]
    fn favorite_file_wins_over_duplicate_and_never_exports_path() {
        let mut m = Model::new();
        for entry in data::files(
            &json!({"rows":[{"id":"token","name":"合同.docx","path":"D:\\文件\\合同.docx"}]}),
            "view",
        ) {
            m.add(entry);
        }
        let entries = data::favorites(&json!({"items":[
          {"id":"favorite","title":"合同","fileName":"合同.docx","filePath":"d:\\文件\\合同.docx","updatedAt":54328871208i64,"kind":"file"},
          {"id":"sensitive","title":"合同","sensitive":true}
        ]}));
        for entry in entries {
            m.add(entry);
        }
        m.change("合同".into());
        assert_eq!(m.rows.len(), 1);
        let row = &m.items[m.active.unwrap()];
        let (method, body, _) = action_for(row, "", &Workspace::default(), 1, false).unwrap();
        assert_eq!(method, "favorites.use");
        assert_eq!(
            body,
            json!({"id":"favorite","action":"open","launcher":true,"updatedAt":54328871208i64})
        );
    }
}
