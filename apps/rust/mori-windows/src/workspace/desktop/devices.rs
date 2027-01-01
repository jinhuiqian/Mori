//! One desktop owns tasks, attachments, drafts and clipboard history. A phone
//! selects a transport, its grants and file queue, never another document.
mod view;
use super::*;
use serde::{Deserialize, Serialize};
use std::{
    io,
    path::{Path, PathBuf},
};
type Result<T> = std::result::Result<T, &'static str>;
const INVALID: &str = "设备清单不可用，原数据已保留。";
const SAVE: &str = "无法保存设备清单。";
#[derive(Clone, Serialize, Deserialize)]
pub struct Book {
    pub current: String,
    pub devices: Vec<Device>,
    // Older installations kept the active desktop's files under phones/<id>.
    // Pin that location once; never move, merge or empty it when switching.
    #[serde(default)]
    desktop: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    consent_required: Vec<String>,
    // An interrupted invitation must never evict the previous selection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    return_to: Option<(String, bool)>,
    // The original phone shares the empty key with an unpaired desktop.
    // Keep the two states distinct when the user removes a different phone.
    #[serde(default)]
    pub idle: bool,
    #[serde(skip)]
    pub home_paired: bool,
    #[serde(skip)]
    pub other_phones: bool,
}
impl Default for Book {
    fn default() -> Self {
        Self {
            current: String::new(),
            devices: Vec::new(),
            desktop: Some(String::new()),
            consent_required: Vec::new(),
            return_to: None,
            idle: false,
            home_paired: false,
            other_phones: false,
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub archived: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phone_identity: Option<String>,
}
pub enum Edit {
    Add(String),
    Invite(String),
    CancelInvite,
    Rename(String, String),
    Forget(String),
    Switch(String),
    Archive,
}
impl Book {
    pub(super) fn imported() -> Self {
        Self {
            desktop: None,
            ..Self::default()
        }
    }
    pub fn read(base: &Path) -> Result<Self> {
        let home_paired = base.join("companion.bin").is_file();
        let mut raw = match store::bounded(&base.join("devices.bin"), 65536) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok(Self {
                    home_paired,
                    ..Self::default()
                })
            }
            Ok(raw) => raw,
            _ => return Err(INVALID),
        };
        let mut book: Self =
            serde_json::from_slice(&store::protect(&mut raw, false).map_err(|_| INVALID)?)
                .map_err(|_| INVALID)?;
        let mut keys = std::collections::HashSet::new();
        for d in &book.devices {
            if d.id.len() != 32
                || !d.id.bytes().all(|b| b.is_ascii_hexdigit())
                || !keys.insert(d.id.to_ascii_lowercase())
                || d.name.trim().is_empty()
                || d.name.trim() == "本机"
                || d.name.encode_utf16().count() > 40
                || d.name.chars().any(char::is_control)
                || d.phone_identity
                    .as_ref()
                    .is_some_and(|v| v.len() != 64 || !v.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return Err(INVALID);
            }
        }
        if !book.active(&book.current) || book.count() > 8 || book.idle && !book.current.is_empty()
        {
            return Err(INVALID);
        }
        book.home_paired = home_paired;
        if let Some((id, idle)) = &book.return_to {
            if !book.active(id)
                || id == &book.current
                || book.current.is_empty()
                || (*idle && !id.is_empty())
                || book.desktop.as_ref() == Some(&book.current)
            {
                return Err(INVALID);
            }
            if base
                .join("phones")
                .join(&book.current)
                .join("companion.bin")
                .try_exists()
                .map_err(|_| INVALID)?
            {
                book.return_to = None;
            } else {
                book = book.change(Edit::CancelInvite)?;
            }
        }
        if !home_paired {
            book.idle = false;
        }
        if book.desktop.is_none() {
            // A prior grant only covered its own folder. Other devices must
            // explicitly opt in before they can receive the desktop dataset.
            let selected = book.current.clone();
            let mut owner = String::new();
            if !selected.is_empty() {
                let old = base.join("phones").join(&selected);
                for name in [
                    "todo/state.bin",
                    "clipboard-history.bin",
                    "clipboard-pins.bin",
                ] {
                    if old.join(name).try_exists().map_err(|_| INVALID)? {
                        owner = selected.clone();
                        break;
                    }
                }
            }
            book.consent_required = book
                .devices
                .iter()
                .filter(|d| !d.archived && d.id != owner)
                .map(|d| d.id.clone())
                .collect();
            if home_paired && !owner.is_empty() {
                book.consent_required.push(String::new());
            }
            book.desktop = Some(owner);
        }
        if book
            .desktop
            .as_ref()
            .is_some_and(|id| !id.is_empty() && !book.devices.iter().any(|d| d.id == *id))
            || book.consent_required.iter().any(|id| !book.active(id))
        {
            return Err(INVALID);
        }
        book.refresh_connections(base);
        Ok(book)
    }
    pub fn refresh_connections(&mut self, base: &Path) {
        self.home_paired = base.join("companion.bin").is_file();
        self.other_phones = (self.home_paired
            && (self.idle || !self.current.is_empty())
            && !self.consent_required.iter().any(String::is_empty))
            || self.devices.iter().any(|d| {
                !d.archived
                    && d.id != self.current
                    && !self.consent_required.contains(&d.id)
                    && base
                        .join("phones")
                        .join(&d.id)
                        .join("companion.bin")
                        .is_file()
            });
    }
    pub fn requires_consent(&self) -> bool {
        self.consent_required.contains(&self.current)
    }
    pub fn standby_ids(&self) -> impl Iterator<Item = String> + '_ {
        std::iter::once(String::new())
            .chain(
                self.devices
                    .iter()
                    .filter(|d| !d.archived)
                    .map(|d| d.id.clone()),
            )
            .filter(|id| {
                (self.idle || id != &self.current)
                    && !self.consent_required.contains(id)
                    && (!id.is_empty() || self.home_paired)
            })
    }
    pub fn pending_invite(&self) -> bool {
        self.return_to.is_some()
    }
    pub(super) fn require_consent(&mut self) {
        if !self.requires_consent() {
            self.consent_required.push(self.current.clone());
        }
    }
    pub fn grant(&mut self) {
        self.consent_required.retain(|id| *id != self.current);
    }
    pub fn count(&self) -> usize {
        self.devices
            .iter()
            .filter(|d| !d.archived && d.id != super::migration::LEGACY)
            .count()
    }
    pub fn active(&self, id: &str) -> bool {
        id.is_empty() || self.devices.iter().any(|d| !d.archived && d.id == id)
    }
    pub fn root(&self, base: &Path) -> Result<PathBuf> {
        match self.desktop.as_deref() {
            Some("") => Ok(base.to_owned()),
            Some(id) if self.devices.iter().any(|d| d.id == id) => {
                let path = base.join("phones").join(id);
                // Never manufacture an empty replacement for an absent data folder.
                if !path.is_dir() {
                    return Err(INVALID);
                }
                documents::safe_dir(&base.join("phones"))?;
                documents::safe_dir(&path)?;
                Ok(path)
            }
            _ => Err(INVALID),
        }
    }
    pub fn connection_root(&self, base: &Path) -> Result<PathBuf> {
        if self.current.is_empty() {
            return Ok(base.to_owned());
        }
        if !self.active(&self.current) {
            return Err(INVALID);
        }
        let dir = base.join("phones");
        documents::safe_dir(&dir)?;
        let root = dir.join(&self.current);
        documents::safe_dir(&root)?;
        Ok(root)
    }
    pub fn label(&self) -> &str {
        self.devices
            .iter()
            .find(|d| d.id == self.current)
            .map_or("本机", |d| d.name.as_str())
    }
    pub fn save(&self, base: &Path) -> Result<()> {
        let mut bytes = serde_json::to_vec(self).map_err(|_| SAVE)?;
        let sealed = store::protect(&mut bytes, true).map_err(|_| SAVE)?;
        if sealed.len() > 65536 {
            return Err("设备清单已满。");
        }
        store::atomic(&base.join("devices.bin"), &sealed).map_err(|_| SAVE)
    }
    // Do not reuse the primary phone's fallback label for a second device.
    fn available_name(&self, original: &str) -> String {
        let free = |s: &str| {
            !(self.home_paired && s == "我的手机")
                && !self
                    .devices
                    .iter()
                    .any(|d| !d.archived && d.name.eq_ignore_ascii_case(s))
        };
        if free(original) {
            return original.into();
        }
        for n in 2..=11 {
            let suffix = format!(" ({n})");
            let mut name = original.to_owned();
            while name.encode_utf16().count() + suffix.len() > 32 {
                name.pop();
            }
            let candidate = format!("{}{}", name.trim_end(), suffix);
            if free(&candidate) {
                return candidate;
            }
        }
        unreachable!("at most eight active phones")
    }
    fn phone_label(&self, id: &str) -> Option<&str> {
        if id.is_empty() {
            return self.home_paired.then_some("我的手机");
        }
        self.devices
            .iter()
            .find(|d| !d.archived && d.id == id)
            .map(|d| d.name.as_str())
    }
    fn validate_label(&self, name: &str, except: Option<&str>) -> Result<()> {
        if !valid_name(name) {
            return Err("设备名称需为 1 至 32 个字符。");
        }
        if self.home_paired && name == "我的手机"
            || self.devices.iter().any(|d| {
                !d.archived && Some(d.id.as_str()) != except && d.name.eq_ignore_ascii_case(name)
            })
        {
            return Err("已有同名设备。");
        }
        Ok(())
    }
    pub fn change(&self, edit: Edit) -> Result<Self> {
        let add = matches!(edit, Edit::Add(_) | Edit::Invite(_));
        let inviting = matches!(edit, Edit::Invite(_));
        let mut b = self.clone();
        b.return_to = None;
        match edit {
            Edit::Add(name) | Edit::Invite(name) => {
                let name = name.trim();
                self.validate_label(name, None)?;
                if inviting {
                    b.return_to = Some((self.current.clone(), self.idle));
                }
                b.idle = false;
                b.current = draft::id().ok_or(SAVE)?;
                b.devices.push(Device {
                    id: b.current.clone(),
                    name: name.into(),
                    archived: false,
                    phone_identity: None,
                })
            }
            Edit::Rename(id, name) => {
                self.validate_label(name.trim(), Some(&id))?;
                b.devices
                    .iter_mut()
                    .find(|d| !d.archived && d.id == id)
                    .ok_or(INVALID)?
                    .name = name.trim().into();
            }
            Edit::Forget(id) => {
                if self.phone_label(&id).is_none() || (!self.idle && self.current == id) {
                    return Err(INVALID);
                }
                b.consent_required.retain(|v| *v != id);
                if id.is_empty() {
                    b.idle = false;
                    b.home_paired = false;
                } else {
                    b.devices
                        .iter_mut()
                        .find(|d| d.id == id)
                        .ok_or(INVALID)?
                        .archived = true;
                }
            }
            Edit::Switch(id) if self.active(&id) => {
                b.current = id;
                b.idle = false;
            }
            Edit::CancelInvite => {
                let (id, idle) = self.return_to.clone().ok_or(INVALID)?;
                if self.current.is_empty()
                    || !self.active(&id)
                    || id == self.current
                    || self.desktop.as_ref() == Some(&self.current)
                {
                    return Err(INVALID);
                }
                b.devices.retain(|d| d.id != self.current);
                b.grant();
                b.current = id;
                b.idle = idle;
            }
            Edit::Archive => {
                b.grant();
                b.devices
                    .iter_mut()
                    .find(|v| v.id == b.current)
                    .ok_or(INVALID)?
                    .archived = true;
                b.current.clear();
                b.idle = b.home_paired;
            }
            _ => return Err(INVALID),
        }
        if b.count() > 8 || add && b.home_paired && b.count() >= 8 {
            return Err("最多记住 8 台手机。");
        }
        Ok(b)
    }
}
fn valid_name(s: &str) -> bool {
    !s.trim().is_empty()
        && s != "本机"
        && s.encode_utf16().count() <= 32
        && !s.chars().any(char::is_control)
}

#[test]
fn legacy_desktop_stays_pinned_after_removal_without_granting_other_phones() {
    let base = std::env::temp_dir().join(format!("mori-legacy-desktop-{}", draft::id().unwrap()));
    std::fs::create_dir(&base).unwrap();
    let a = Book::imported().change(Edit::Add("手机 A".into())).unwrap();
    let old = a.connection_root(&base).unwrap();
    let b = a.change(Edit::Add("手机 B".into())).unwrap();
    let other = b.connection_root(&base).unwrap();
    assert_ne!(old, other);
    std::fs::write(old.join("clipboard-history.bin"), b"desktop").unwrap();
    std::fs::write(other.join("clipboard-history.bin"), b"private").unwrap();
    std::fs::write(base.join("companion.bin"), b"already paired to local").unwrap();
    b.change(Edit::Switch(a.current.clone()))
        .unwrap()
        .save(&base)
        .unwrap();
    let book = Book::read(&base).unwrap();
    assert_eq!(book.root(&base).unwrap(), old);
    assert!(!book.requires_consent());
    let mut switched = book.change(Edit::Switch(b.current.clone())).unwrap();
    assert!(switched.requires_consent());
    assert_eq!(switched.root(&base).unwrap(), old);
    assert_eq!(switched.connection_root(&base).unwrap(), other);
    switched.grant();
    let removed = switched
        .change(Edit::Switch(a.current.clone()))
        .unwrap()
        .change(Edit::Archive)
        .unwrap();
    removed.save(&base).unwrap();
    let restarted = Book::read(&base).unwrap();
    assert!(restarted.requires_consent());
    assert_eq!(restarted.root(&base).unwrap(), old);
    let b = restarted.change(Edit::Switch(b.current)).unwrap();
    assert!(!b.requires_consent());
    assert_eq!(
        std::fs::read(b.root(&base).unwrap().join("clipboard-history.bin")).unwrap(),
        b"desktop"
    );
    assert_eq!(
        std::fs::read(other.join("clipboard-history.bin")).unwrap(),
        b"private"
    );
    std::fs::remove_dir_all(base).unwrap();
}

#[derive(Default)]
pub(super) struct SyncSession {
    pub suspended: bool,
    pair_after_add: bool,
    pub(super) starting: bool,
    pub(super) cancel_unissued: bool,
    watch_epoch: u64,
    epoch: u64,
    pending: usize,
    pub(super) failed: bool,
    retry: ListenerRetry,
}
// Once a listener exists its adapter watcher already handles Wi-Fi changes.
// Only a failed initial bind needs these finite, event-driven retries.
#[derive(Default)]
struct ListenerRetry {
    attempts: usize,
    due: Option<Instant>,
    armed: bool,
}
impl ListenerRetry {
    fn schedule(&mut self, now: Instant, problem: &str) -> bool {
        let Some(&s) = [2, 5, 15].get(self.attempts) else {
            return false;
        };
        if problem != link::LISTENER_UNAVAILABLE {
            return false;
        }
        self.due = Some(now + std::time::Duration::from_secs(s));
        self.attempts += 1;
        self.armed = false;
        true
    }
    fn arm(&mut self, now: Instant) -> Option<u32> {
        let due = self.due?;
        if self.armed {
            return None;
        }
        self.armed = true;
        Some(due.saturating_duration_since(now).as_millis().max(1) as u32)
    }
    fn wake(&mut self, now: Instant, resumed: bool) -> bool {
        self.armed = false;
        if !self.due.is_some_and(|at| resumed || now >= at) {
            return false;
        }
        self.due = None;
        true
    }
}
#[test]
fn bind_failure_retries_only_transient_errors_and_never_polls() {
    let now = Instant::now();
    let mut timer = ListenerRetry::default();
    assert!(!timer.schedule(now, "同步已停止或配对已解除。"));
    assert_eq!(timer.arm(now), None);
    for ms in [2000u32, 5000, 15000] {
        assert!(timer.schedule(now, link::LISTENER_UNAVAILABLE));
        assert_eq!(timer.arm(now), Some(ms));
        assert_eq!(timer.arm(now), None);
        assert!(!timer.wake(now, false));
        assert!(timer.wake(now, true));
        assert!(!timer.wake(now, true));
    }
    assert!(!timer.schedule(now, link::LISTENER_UNAVAILABLE));
    assert!(timer.arm(now).is_none());
}
impl App {
    pub(super) fn invalidate_link(&mut self) {
        self.sync_session.epoch = self.sync_session.epoch.wrapping_add(1);
        self.sync_session.failed = false;
        self.sync_session.retry = Default::default();
    }
    fn dispatch_link(&mut self, choice: Option<bool>) {
        if choice.is_some() {
            self.invalidate_link();
        } else {
            self.sync_session.epoch = self.sync_session.epoch.wrapping_add(1);
        }
        let epoch = self.sync_session.epoch;
        let sent = self.worker.send(Command::Link {
            device: self.book.current.clone(),
            epoch,
            choice,
        });
        self.sync_session.pending += usize::from(sent);
        if !sent {
            self.sync_session.failed = true;
            self.error = Some(if choice.is_some() {
                "未能保存同步设置，请重试。"
            } else {
                "无法启动连接，请重试。"
            });
        }
    }
    pub(super) fn set_link(&mut self, on: bool) {
        if !self.loaded || self.sync_session.suspended || self.switching || !self.paired {
            return;
        }
        if on && self.book.requires_consent() {
            let device = self.book.current.clone();
            let mut confirm =
                Panel::confirm("允许同步电脑资料？", "允许同步", move |a| {
                    if a.book.current == device
                        && a.paired
                        && !a.switching
                        && !a.sync_session.suspended
                    {
                        a.link_allowed = true;
                        a.dispatch_link(Some(true));
                    }
                });
            confirm.description = Some(format!(
                "{}\n将双向同步这台电脑的待办、附件和普通剪贴板历史。",
                self.sync_device()
            ));
            self.panel = Some(confirm);
            return;
        }
        if !on {
            self.close_gallery();
            self.file_view.files = true;
            self.reconnect.remove(&self.book.current);
            self.peer = None;
        } else if self.peer.is_some() {
            return;
        }
        self.link_allowed = on;
        self.dispatch_link(Some(on));
    }
    // This operation must never acquire the editing busy flag or use the
    // foreground reply slot of a task save or a device change.
    pub(super) fn restore_link(&mut self) {
        if self.loaded
            && self.paired
            && self.link_allowed
            && !self.switching
            && !self.sync_session.suspended
            && self.sync_session.pending == 0
            && !self.sync_session.failed
            && self.sync_session.retry.due.is_none()
            && self.peer.is_none()
        {
            self.dispatch_link(None);
        }
    }
    pub(super) fn arm_link_retry(&mut self) -> Option<u32> {
        self.sync_session.retry.arm(Instant::now())
    }
    pub(super) fn retry_listener(&mut self, resumed: bool) {
        if self.sync_session.retry.wake(Instant::now(), resumed) {
            self.restore_link()
        }
    }
    pub(super) fn retry_timer_failed(&mut self) {
        self.sync_session.retry = Default::default();
        self.sync_session.failed = true;
        self.error = Some(link::LISTENER_UNAVAILABLE);
    }
    pub(super) fn link_result(
        &mut self,
        device: String,
        epoch: u64,
        needs_consent: bool,
        result: Result<Option<link::Standby>>,
    ) {
        self.sync_session.pending = self.sync_session.pending.saturating_sub(1);
        if self.book.current != device || self.sync_session.epoch != epoch {
            return;
        }
        if self.sync_session.suspended || self.switching {
            return;
        }
        // A grant takes effect only after the profile writer has committed
        // it. A locked pause marker can instead require consent on next use.
        let requested_on = self.link_allowed;
        if needs_consent {
            self.book.require_consent();
            self.link_allowed = false;
        } else {
            self.book.grant();
        }
        match result {
            Ok(Some(listener)) if self.link_allowed && self.paired && self.peer.is_none() => {
                self.sync_session.retry = Default::default();
                if let Some(files) = self.transfers.clone() {
                    // Only the workspace selected by the user can serve data.
                    // Restarting the PC must not switch a phone away from another PC.
                    self.peer = Some(listener.resume(files, false));
                }
            }
            Err(message) => {
                if self.link_allowed
                    && self.paired
                    && self.peer.is_none()
                    && self.sync_session.retry.schedule(Instant::now(), message)
                {
                    return;
                }
                self.sync_session.failed = !requested_on || !needs_consent;
                self.error = Some(message);
            }
            _ => {}
        }
    }
    pub(super) fn resume_session(&mut self) {
        self.sync_session.suspended = false;
        self.restore_link();
        self.watch_phones();
        link::network_changed();
    }
    pub(super) fn watch_phones(&mut self) {
        if self.loaded && self.book.other_phones && !self.sync_session.suspended {
            let _ = self
                .worker
                .send(Command::WatchPhones(self.sync_session.watch_epoch));
        }
    }
    pub(super) fn remember_watches(&mut self, epoch: u64, listeners: Vec<(String, link::Standby)>) {
        if self.sync_session.suspended || epoch != self.sync_session.watch_epoch {
            return;
        }
        for (id, listener) in listeners {
            if self.book.standby_ids().any(|other| other == id) {
                self.reconnect.entry(id).or_insert(listener);
            }
        }
    }
    pub(super) fn link_status(&self) -> &'static str {
        if let Some(s) = &self.peer {
            if s.connected() {
                if s.update_required() {
                    "同步需更新手机"
                } else if s.sync_paused(false) || s.sync_paused(true) {
                    "部分同步暂停"
                } else if s.snapshots_confirmed() {
                    "已连接"
                } else {
                    "已连接 · 同步中"
                }
            } else if self.panel.as_ref().is_some_and(Panel::waiting_for_phone) {
                "正在配对"
            } else if s.selection_deferred() {
                "请先完成手机操作"
            } else if s.waiting() {
                "等待手机确认"
            } else if s.address().is_none() {
                "等待局域网"
            } else {
                "正在重连"
            }
        } else if !self.paired {
            "尚未配对"
        } else if self.sync_session.failed && !self.link_allowed {
            "暂停未保存"
        } else if self.sync_session.failed {
            "连接异常"
        } else if self.link_allowed {
            "正在重连"
        } else {
            "同步已暂停"
        }
    }
}

impl App {
    pub fn change_device(&mut self, edit: Edit) {
        if matches!(&edit, Edit::Rename(id,name) if Some(name.trim()) == self.book.phone_label(id))
        {
            return;
        }
        if !self.loaded
            || self.switching
            || self.busy
            || self.records.writing
            || self.photos.preparing
        {
            return;
        }
        if let Edit::Add(name) | Edit::Invite(name) | Edit::Rename(_, name) = &edit {
            let target = if let Edit::Rename(id, _) = &edit {
                Some(id.clone())
            } else {
                None
            };
            if let Err(reason) = self.book.validate_label(name.trim(), target.as_deref()) {
                self.phone_name_dialog(target, name.clone());
                self.error = Some(reason);
                return;
            }
        }
        let switching = !matches!(edit, Edit::Rename(..) | Edit::Forget(_));
        let archive = matches!(edit, Edit::Archive | Edit::CancelInvite);
        if switching {
            self.preview = None;
            self.cancel_removals();
            self.notifications.stop();
            self.invalidate_link();
            if let Some(peer) = self.peer.take() {
                if !archive {
                    self.reconnect
                        .insert(self.book.current.clone(), peer.park());
                }
            }
            self.photos.viewer = None;
            self.panel = None;
            self.intent = None;
            self.controls = Controls::default();
        }
        self.request(Command::Device(edit));
        self.switching = switching && self.busy;
        if switching && !self.busy {
            self.finish_switch(false);
        }
    }

    pub fn finish_switch(&mut self, success: bool) {
        let pair_new = std::mem::take(&mut self.sync_session.pair_after_add);
        let remote = self.remote_switch.take();
        if !self.book.idle {
            if let (Some(listener), Some(files)) = (
                self.reconnect.remove(&self.book.current),
                self.transfers.clone(),
            ) {
                if self.paired && self.link_allowed && !self.sync_session.suspended {
                    self.peer = Some(listener.resume(files, success && remote.is_none()));
                    self.link_allowed = true;
                }
            }
        }
        if let Some(request) = remote {
            request.finish(success && self.peer.is_some());
        } else if pair_new
            && success
            && matches!(self.route.page, Page::Files | Page::Settings)
            && !self.book.current.is_empty()
            && self.panel.is_none()
            && !self.sync_session.suspended
            && !self.paired
        {
            self.start_connection(std::net::Ipv4Addr::UNSPECIFIED);
        } else if pair_new && success && self.book.pending_invite() && !self.paired {
            // The user left the pairing screen or locked Windows during the save.
            self.sync_session.cancel_unissued = true;
        }
    }

    pub fn requested_switch(&mut self) -> bool {
        let mut next = None;
        for (id, listener) in &self.reconnect {
            let Some(request) = listener.take_request() else {
                continue;
            };
            if next.is_none()
                && self.loaded
                && !self.busy
                && !self.switching
                && self.panel.is_none()
                && !self.records.writing
                && !self.photos.preparing
                && self.book.active(id)
                && (self.book.idle || id != &self.book.current)
            {
                next = Some((id.clone(), request));
            } else {
                request.finish(false);
            }
        }
        if let Some((id, request)) = next {
            self.remote_switch = Some(request);
            self.change_device(Edit::Switch(id));
            return self.switching;
        }
        false
    }
    pub fn close_connections(&mut self) {
        self.cancel_new_pairing();
        self.invalidate_link();
        self.sync_session.watch_epoch = self.sync_session.watch_epoch.wrapping_add(1);
        self.sync_session.suspended = true;
        self.remote_switch = None;
        self.reconnect.clear();
        self.peer = None;
    }
    pub fn adopt(&mut self, book: Book) {
        if self.book.current != book.current || self.book.idle != book.idle {
            self.sync_session.cancel_unissued = false;
            // Invalidate only phone-specific controls. The calendar, editors,
            // task previews, clipboard history, selection and drafts are local.
            self.controls = Default::default();
            self.panel = None;
        }
        self.book = book;
    }
    pub(super) fn add_phone_dialog(&mut self) {
        self.phone_name_dialog(None, self.book.available_name("我的手机"))
    }
    fn phone_name_dialog(&mut self, target: Option<String>, name: String) {
        let pair_new = target.is_none() && matches!(self.route.page, Page::Files | Page::Settings);
        let mut add = Panel::input("手机名称", name, move |a, name| {
            a.change_device(if pair_new {
                Edit::Invite(name)
            } else if let Some(id) = target {
                Edit::Rename(id, name)
            } else {
                Edit::Add(name)
            });
            if pair_new && a.switching {
                a.sync_session.pair_after_add = true;
            }
        });
        if pair_new {
            add.input_action("配对并同步");
            add.description =
                Some("与这台手机同步待办、附件和普通剪贴板历史。其他手机会暂停同步。".into());
        }
        self.panel = Some(add)
    }
    pub fn device_menu(&mut self) {
        let mut p = Panel::devices();
        let local = self.book.current.is_empty() && !self.book.idle;
        let detail = self.link_status();
        let connected = self.peer.as_ref().is_some_and(|v| v.connected());
        let button = if !self.paired {
            Some("连接手机")
        } else if self.peer.as_ref().is_some_and(|p| p.selection_deferred()) {
            Some("重新连接")
        } else if !self.link_allowed {
            Some(if self.book.requires_consent() {
                "允许同步"
            } else {
                "恢复同步"
            })
        } else if self.sync_session.failed {
            Some("重试")
        } else {
            None
        };
        if self.book.home_paired || local && self.book.count() == 0 {
            let paired = self.book.home_paired;
            p.profile(
                if paired { "我的手机" } else { "本机" }.to_string(),
                if local { detail } else { "已配对" },
                !paired,
                local,
                local && connected,
                if local && paired { button } else { None },
                paired.then(String::new),
                |a| a.activate(Action::Switch(usize::MAX)),
            );
        }
        for device in self.book.devices.iter().filter(|d| !d.archived) {
            let selected = device.id == self.book.current;
            let id = device.id.clone();
            p.profile(
                device.name.clone(),
                if selected { detail } else { "已记住" },
                false,
                selected,
                selected && connected,
                if selected { button } else { None },
                Some(id.clone()),
                move |a| {
                    if let Some(index) = a
                        .book
                        .devices
                        .iter()
                        .position(|d| !d.archived && d.id == id)
                    {
                        a.activate(Action::Switch(index));
                    } else {
                        a.error = Some("设备已变化，请重新选择。")
                    }
                },
            );
        }
        if self.book.count() + usize::from(self.book.home_paired) < 8 {
            p.add_phone_action();
        }
        self.panel = Some(p)
    }

    pub(super) fn device_options(&self, id: String) -> Panel {
        let Some(label) = self.book.phone_label(&id) else {
            return Panel::new("设备已变化");
        };
        let mut menu = Panel::new(label);
        if !id.is_empty() {
            let key = id.clone();
            menu.add("重命名", move |a, _| {
                if let Some(name) = a.book.phone_label(&key).map(str::to_owned) {
                    a.phone_name_dialog(Some(key), name);
                }
            });
        }
        let active = !self.book.idle && self.book.current == id;
        if active && self.paired && self.link_allowed {
            if self
                .peer
                .as_ref()
                .is_some_and(|s| !s.connected() && !s.selection_deferred())
            {
                menu.add("查看连接", |a, _| a.view_connection());
            }
            menu.add("暂停同步", |a, _| a.activate(Action::Disconnect));
        }
        menu.add("移除手机", move |a, _| {
            if active != (!a.book.idle && a.book.current == id) {
                a.error = Some("设备已变化，请重新选择。");
            } else if active {
                a.activate(Action::Revoke);
            } else {
                a.confirm_phone_removal(id);
            }
        });
        menu
    }
    pub(super) fn confirm_removal(&mut self) {
        if !self.book.idle {
            self.confirm_phone_removal(self.book.current.clone());
        }
    }
    fn confirm_phone_removal(&mut self, id: String) {
        let Some(label) = self.book.phone_label(&id).map(str::to_owned) else {
            return;
        };
        let active = !self.book.idle && self.book.current == id;
        let mut confirm = Panel::confirm("移除手机？", "移除手机", move |a| {
            if active != (!a.book.idle && a.book.current == id) {
                a.error = Some("设备已变化，请重新选择。");
            } else if !active {
                a.change_device(Edit::Forget(id));
            } else if id.is_empty() {
                a.revoke_phone();
            } else {
                a.change_device(Edit::Archive);
            }
        });
        confirm.description = Some(format!(
            "{label}\n解除这台手机的配对并停止传输。电脑上的待办、附件和剪贴板全部保留。"
        ));
        self.panel = Some(confirm);
    }

    pub(super) fn cancel_new_pairing(&mut self) {
        if let Some(peer) = &self.peer {
            if !peer.connected() && peer.abandon_unissued() {
                self.sync_session.cancel_unissued = true;
                self.link_allowed = false;
                self.peer = None;
            } else {
                peer.discover(false);
            }
        }
        self.finish_abandoned_invitation();
    }
    // A receipt already in flight (e.g. saving an attachment) owns the
    // foreground reply slot. Finish the rollback when the slot is available.
    pub(super) fn finish_abandoned_invitation(&mut self) {
        if !self.sync_session.cancel_unissued
            || self.busy
            || self.switching
            || self.records.writing
            || self.photos.preparing
        {
            return;
        }
        self.sync_session.cancel_unissued = false;
        if self.book.pending_invite() {
            self.change_device(Edit::CancelInvite);
        } else if self.paired {
            self.revoke_phone();
        }
    }

    fn revoke_phone(&mut self) {
        if !self.loaded || self.busy || self.switching || !self.paired {
            self.error = Some("设备正在更新，请稍后再试。");
            return;
        }
        self.invalidate_link();
        self.peer = None;
        self.link_allowed = false;
        self.reconnect.remove(&self.book.current);
        self.request(Command::Revoke)
    }

    pub(super) fn authorize_connection(&mut self) {
        if self.book.idle {
            self.device_menu();
            return;
        }
        if self.paired && self.peer.is_none() {
            if !self.link_allowed || self.sync_session.pending == 0 {
                self.set_link(true);
            }
            return;
        }
        if let Some(peer) = &self.peer {
            if peer.selection_deferred() {
                peer.retry();
            } else {
                self.view_connection();
            }
            return;
        }
        let mut p = Panel::devices();
        p.device_title("与手机同步电脑资料？");
        p.device_note(
            "双向同步待办、附件和普通剪贴板历史。敏感记录只留在本机。移除手机后电脑资料仍保留。",
        );
        p.device_action("配对并同步", true, |a| {
            a.start_connection(std::net::Ipv4Addr::UNSPECIFIED)
        });
        p.device_action("取消", false, |_| {});
        self.panel = Some(p);
    }
    fn start_connection(&mut self, ip: std::net::Ipv4Addr) {
        if self.peer.is_some() || self.busy || self.switching {
            return;
        }
        self.link_allowed = true;
        self.close_gallery();
        self.file_view.files = true;
        self.request(Command::Start(ip));
        self.sync_session.starting = self.busy;
    }
    pub(super) fn refresh_connection(&mut self) {
        let Some(peer) = &mut self.peer else { return };
        peer.refresh_address();
        let Some(previous) = self.panel.as_ref().and_then(Panel::followed_endpoint) else {
            return;
        };
        if peer.connected() {
            // A returning phone must not raise an otherwise hidden window.
            self.panel = None;
            self.controls = Controls::default();
        } else if previous != peer.address()
            && self
                .panel
                .as_ref()
                .and_then(Panel::discovery)
                .is_none_or(|until| Instant::now() < until)
        {
            self.view_connection();
            self.controls = Controls::default();
        }
    }
    pub fn view_connection(&mut self) {
        self.connection_details(false)
    }
    pub(super) fn connection_details(&mut self, show_address: bool) {
        let Some(peer) = self.peer.as_ref() else {
            return;
        };
        if peer.connected() {
            self.device_menu();
            return;
        }
        let endpoint = peer.address();
        let invitation = peer.discover(true);
        let allow_qr = show_address && invitation.is_some();
        let mut panel = match (endpoint, invitation) {
            (Some(addr), Some((name, until))) => {
                Panel::discovering(name, show_address.then(|| addr.ip().to_string()), until)
            }
            (Some(addr), None) => {
                let mut p = Panel::devices();
                p.device_title("等待手机连接");
                p.device_note(if peer.selection_deferred() {
                    "手机有操作尚未完成，请先在手机上处理后重试。"
                } else {
                    "保持两端在同一局域网，已配对手机会自动重连。"
                });
                p.device_address(addr.ip().to_string());
                p.device_action("立即重试", false, |a| {
                    if let Some(peer) = &a.peer {
                        peer.retry();
                        link::network_changed();
                    }
                });
                p
            }
            (None, invitation) => {
                let mut p = Panel::devices();
                p.device_title("等待局域网");
                p.device_note("网络恢复后会自动重连。");
                if let Some((_, until)) = invitation {
                    p.follow_discovery(until);
                }
                p
            }
        };
        panel.follow_endpoint(endpoint);
        if endpoint.is_some() && allow_qr {
            panel.device_action("显示配对二维码", false, |a| {
                if let Some(s) = a.peer.as_ref().filter(|v| !v.connected()) {
                    if !s.reveal_qr() {
                        a.error = Some("配对未保存，请重新连接。");
                        return;
                    }
                    a.close_gallery();
                    a.file_view.files = false;
                }
            });
        }
        self.panel = Some(panel);
    }
}
