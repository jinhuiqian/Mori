//! Windows persistence runs on the profile thread. Clipboard history follows
//! the existing two-replica schema. Local pins have their own lifetime.
mod replica;
mod saved;
use super::{
    clip, draft,
    store::{atomic, bounded, digest, protect},
    Page,
};
use mori_workspace::history::{classify, Kind};
pub(super) use saved::{Category, FileEntry, Form, Manage};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    fs, io,
    path::Path,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
const INVALID: &str = "记录无法读取，原文件已保留。";
const STALE: &str = "记录已变化，请重新选择。";
const SAVE: &str = "保存失败，请重试。";
const HISTORY: &str = "clipboard-history.bin";
const PINS: &str = "clipboard-pins.bin";
const SAVED: &str = "Favorites/favorites.json";
type Result<T> = std::result::Result<T, &'static str>;
type Text = Arc<str>;

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
fn valid(s: &str) -> bool {
    !s.is_empty() && !s.contains('\0') && s.encode_utf16().count() <= 16384
}
fn load<T: serde::de::DeserializeOwned>(
    root: &Path,
    name: &str,
    limit: usize,
    empty: T,
) -> Result<T> {
    let mut data = match bounded(&root.join(name), limit) {
        Ok(v) => v,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(empty),
        _ => return Err(INVALID),
    };
    if name != SAVED {
        data = protect(&mut data, false).map_err(|_| INVALID)?;
    }
    serde_json::from_slice(&data).map_err(|_| INVALID)
}
fn write<T: Serialize>(root: &Path, name: &str, v: &T) -> Result<()> {
    let mut bytes = serde_json::to_vec(v).map_err(|_| SAVE)?;
    if name != SAVED {
        bytes = protect(&mut bytes, true).map_err(|_| SAVE)?;
    }
    let limit = match name {
        PINS => 6,
        HISTORY => 24,
        _ => 64,
    } * 1024
        * 1024;
    if bytes.len() > limit {
        return Err("内容超过存储上限。");
    }
    let path = root.join(name);
    if name == SAVED {
        fs::create_dir_all(root.join("Favorites")).map_err(|_| SAVE)?
    }
    atomic(&path, &bytes).map_err(|_| SAVE)
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct History {
    // Only persisted in the encrypted desktop history. Never part of the wire format.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    phone_clocks: std::collections::BTreeMap<String, i64>,
    vector: [i64; 2],
    epoch: [i64; 2],
    policy: [i64; 2],
    sensitive_policy: [i64; 2],
    recording: bool,
    sensitive: bool,
    rows: Vec<Record>,
}
impl Default for History {
    fn default() -> Self {
        Self {
            phone_clocks: Default::default(),
            vector: [0; 2],
            epoch: [0; 2],
            policy: [0; 2],
            sensitive_policy: [0; 2],
            recording: true,
            sensitive: false,
            rows: vec![],
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
struct Record {
    id: Text,
    text: Text,
    dots: [i64; 2],
    at: i64,
    source: u8,
    secret: bool,
    // A phone's original dot is used only on the route back to that phone.
    // The desktop stamp remains the canonical, unique dot for all other peers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<(Text, i64)>,
    #[serde(skip)]
    cost: i64,
    #[serde(skip)]
    kind: Option<Kind>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Pin {
    id: Text,
    text: Text,
    at: i64,
    source: u8,
}
fn storage_cost(text: &str) -> i64 {
    let mut cost = 512;
    for c in text.encode_utf16() {
        cost += if (32..=126).contains(&c) && !matches!(c, 34 | 92 | 60 | 62 | 38 | 39 | 43 | 96) {
            1
        } else {
            6
        }
    }
    cost * 4 / 3 + 16
}
fn kind(text: &str) -> Kind {
    classify(&text.encode_utf16().collect::<Vec<_>>(), false)
}
impl History {
    fn open(root: &Path) -> Result<Self> {
        let mut data = Self::checked(load(root, HISTORY, 24 << 20, Self::default())?)?;
        // Old versions could switch a desktop into sensitive recording from
        // a phone. Only a positive, local opt-in carries over to this version.
        if data.sensitive_policy[0] == 0 || data.sensitive_policy[1] != 1 {
            data.sensitive = false;
        }
        Ok(data)
    }
    fn checked(mut history: Self) -> Result<Self> {
        let mut ids = HashSet::new();
        if history.phone_clocks.len() > 64
            || history.phone_clocks.iter().any(|(id, t)| id.len() > 100 || !(0..i64::MAX-100000).contains(t))
            || history.rows.len() > 1000
            || [
                history.vector,
                history.policy,
                history.epoch,
                history.sensitive_policy,
            ]
            .iter()
            .flatten()
            .any(|v| !(0..i64::MAX - 100000).contains(v))
            || [history.policy, history.epoch, history.sensitive_policy]
                .iter()
                .any(|p| p[1] > 1)
        {
            return Err(INVALID);
        }
        for row in &mut history.rows {
            if row.at <= 0
                || row.at > now() + 2592000000
                || row.source > 1
                || row.origin.as_ref().is_some_and(|(peer, stamp)| {
                    peer.len() > 100 || *stamp < 1 || *stamp >= i64::MAX - 100_000
                })
                || row.dots == [0, 0]
                || (0..2).any(|i| row.dots[i] < 0 || row.dots[i] > history.vector[i])
                || !valid(&row.text)
                || !ids.insert(row.id.clone())
                || row.id.as_ref() != digest(row.text.as_bytes())?
            {
                return Err(INVALID);
            }
            row.cost = storage_cost(&row.text);
            if !row.secret {
                row.kind = Some(kind(&row.text));
            }
        }
        Ok(history)
    }
    fn clock(&self) -> Result<i64> {
        let n = *self
            .vector
            .iter()
            .chain([&self.epoch[0], &self.policy[0], &self.sensitive_policy[0]])
            .max()
            .unwrap();
        if n >= i64::MAX - 100001 {
            return Err(INVALID);
        }
        Ok(n + 1)
    }
    fn prune(&mut self, time: i64) -> Result<bool> {
        self.rows.sort_by(|a, b| a.id.cmp(&b.id));
        let mut words = self
            .rows
            .iter()
            .flat_map(|r| [r.at, r.cost])
            .collect::<Vec<_>>();
        let n = mori_sync::clipboard_prune(&mut words, time);
        if n < 0 {
            return Err(INVALID);
        }
        let changed = self.rows.len() != n as usize;
        self.rows = words[..n as usize]
            .iter()
            .map(|&i| self.rows[i as usize].clone())
            .collect();
        Ok(changed)
    }
    #[cfg(test)]
    fn capture(&mut self, text: Text, time: i64) -> Result<bool> {
        self.capture_marked(text, time, false)
    }
    fn capture_marked(&mut self, text: Text, time: i64, secret: bool) -> Result<bool> {
        if !self.recording || (secret && !self.sensitive) || !valid(&text) {
            return Ok(false);
        }
        let id: Text = digest(text.as_bytes())?.into();
        let mut dots = [0; 2];
        if let Some(old) = self.rows.iter().position(|r| r.id == id) {
            if self.rows[old].secret {
                return Ok(false);
            }
            dots = self.rows.remove(old).dots;
        }
        self.vector[1] = self.clock()?;
        dots[1] = self.vector[1];
        self.rows.push(Record {
            origin: None,
            cost: storage_cost(&text),
            kind: if secret { None } else { Some(kind(&text)) },
            id,
            text,
            dots,
            source: 1,
            secret,
            at: time,
        });
        self.prune(time)?;
        Ok(true)
    }
}
#[derive(Clone)]
pub(super) struct Row {
    pub id: Text,
    pub body: Text,
    pub title: Text,
    pub pinned: bool,
    pub kind: Kind,
    pub time: i64,
    pub last_used: i64,
    pub uses: u64,
    pub file: Option<FileEntry>,
    pub category: String,
    pub tags: String,
    pub language: String,
}
/// Only the metadata the original collection exposed on a masked card.
/// Never put the body or a protected row into the public history projection.
#[derive(Default)]
pub(super) struct PrivateInfo {
    pub pinned: bool,
    pub last_used: i64,
    pub uses: u64,
    pub category: String,
    pub tags: String,
    pub language: String,
    pub script: bool,
}
impl PrivateInfo {
    fn from_row(v: &Value) -> Self {
        Self {
            pinned: v["pinned"] == true,
            last_used: v["lastUsedAt"].as_i64().unwrap_or(0),
            uses: v["useCount"].as_u64().unwrap_or(0),
            category: v["categoryId"].as_str().unwrap_or_default().into(),
            tags: v["tags"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" "),
            language: v["language"].as_str().unwrap_or_default().into(),
            script: v["kind"] == "script",
        }
    }
}
pub(super) struct PrivateCopy {
    pub id: Text,
    pub stamp: i64,
    pub sequence: u32,
    pub text: zeroize::Zeroizing<String>,
}
/// Completion of a recency write carries no bodies, previews or changed row
/// positions. A busy clipboard user can perform the next action immediately.
pub(super) struct Usage {
    pub id: Text,
    pub stamp: i64,
    pub uses: u64,
    pub time: i64,
}
pub(super) struct FileCopy {
    pub guard: clip::Write,
    pub files: Vec<(Text, i64, super::disk::scan::FileRef)>,
}
#[derive(Default)]
pub(super) struct View {
    pub file_copy: Option<FileCopy>,
    pub usage: Option<Usage>,
    pub rows: Vec<Row>,
    pub categories: Vec<Category>,
    pub hidden: Vec<(Text, String, i64)>,
    pub versions: std::collections::HashMap<Text, [i64; 2]>,
    pub history_stamp: [[i64; 2]; 2],
    pub history_bytes: u64,
    pub reveal: Option<zeroize::Zeroizing<String>>,
    pub private_info: std::collections::HashMap<Text, PrivateInfo>,
    pub private_copy: Option<PrivateCopy>,
    pub edit: Option<Form>,
    pub sensitive: bool,
    pub recording: bool,
}
pub(super) enum Op {
    Open,
    Record(bool),
    Sensitive(bool),
    Clear([[i64; 2]; 2]),
    RemoveExact(
        std::collections::HashMap<Text, [i64; 2]>,
        Arc<std::sync::atomic::AtomicU64>,
        u64,
    ),
    Reveal(Text, i64),
    CopyPrivate(Text, i64, u32),
    CopyFiles(Vec<(Text, i64)>, clip::Write),
    PinPrivate(Text, i64, bool),
    Manage(Manage),
    SaveFile(Text, i64, super::documents::SaveTarget),
    Capture(u32, Arc<std::sync::atomic::AtomicU64>, u64),
    Pin(Text, bool),
    Collect(Text),
    Save(Option<Text>, Text, bool),
    Commit(Box<Form>, Option<std::path::PathBuf>),
    EditPrivate(Text, i64),
    Used(Text, i64),
    #[cfg(test)]
    Fixture(Text),
}
pub(super) struct Request {
    pub page: Page,
    pub token: u64,
    pub op: Op,
}
pub(super) struct Notice {
    pub page: Page,
    pub token: u64,
    pub result: Result<Option<View>>,
    pub saved: bool,
    pub background: bool,
}
#[derive(Default)]
pub(super) struct Library {
    global: Option<std::path::PathBuf>,
    history: Option<History>,
    pins: Option<Vec<Pin>>,
}
impl Library {
    pub fn new(base: std::path::PathBuf) -> Self {
        Self {
            global: Some(base),
            ..Default::default()
        }
    }
    pub(super) fn open(&mut self, root: &Path) -> Result<()> {
        if self.history.is_none() {
            let h = History::open(root)?;
            let pins: Vec<Pin> = load(root, PINS, 6 << 20, vec![])?;
            let mut ids = HashSet::new();
            if pins.len() > 50 {
                return Err(INVALID);
            }
            for p in &pins {
                if p.at <= 0
                    || p.source > 1
                    || !ids.insert(p.id.clone())
                    || !valid(&p.text)
                    || p.id.as_ref() != digest(p.text.as_bytes())?
                {
                    return Err(INVALID);
                }
            }
            self.pins = Some(pins);
            self.history = Some(h);
        }
        Ok(())
    }
    fn history_view(&self) -> View {
        let h = self.history.as_ref().unwrap();
        let mut view = View {
            history_stamp: [h.vector, h.epoch],
            history_bytes: h.rows.iter().map(|r| r.cost.max(0) as u64).sum(),
            recording: h.recording,
            sensitive: h.sensitive,
            ..Default::default()
        };
        let mut seen = HashSet::new();
        for p in self.pins.as_ref().unwrap() {
            if h.rows.iter().any(|r| r.id == p.id && r.secret) {
                continue;
            }
            seen.insert(p.id.clone());
            view.rows.push(Row {
                id: p.id.clone(),
                body: p.text.clone(),
                title: "".into(),
                pinned: true,
                kind: kind(&p.text),
                time: p.at,
                last_used: 0,
                uses: 0,
                file: None,
                category: String::new(),
                tags: String::new(),
                language: String::new(),
            });
        }
        for r in &h.rows {
            if !seen.contains(&r.id) {
                view.versions.insert(r.id.clone(), r.dots);
            }
            if r.secret {
                view.hidden.push((r.id.clone(), "敏感记录".into(), r.at));
            }
            if !r.secret && !seen.contains(&r.id) {
                view.rows.push(Row {
                    id: r.id.clone(),
                    body: r.text.clone(),
                    title: "".into(),
                    pinned: false,
                    kind: r.kind.unwrap_or(Kind::Text),
                    time: r.at,
                    last_used: 0,
                    uses: 0,
                    file: None,
                    category: String::new(),
                    tags: String::new(),
                    language: String::new(),
                });
            }
        }
        view
    }
    fn apply(&mut self, root: &Path, page: Page, op: Op, active: bool) -> Result<Option<View>> {
        if page == Page::Favorites {
            return favorites(self.global.as_deref().unwrap_or(root), op).map(Some);
        }
        self.open(root)?;
        let h = self.history.as_ref().unwrap();
        let pins = self.pins.as_ref().unwrap();
        let mut next = h.clone();
        let time = now();
        let dirty = match op {
            Op::Open => next.prune(time)?,
            Op::Sensitive(enabled) => {
                next.sensitive_policy = [h.clock()?, 1];
                next.sensitive = enabled;
                true
            }
            Op::Clear(expected) => {
                if !active || [h.vector, h.epoch] != expected {
                    return Err("剪贴板历史已变化，请重新确认清空。");
                }

                next.epoch = [h.clock()?, 1];
                next.rows.clear();
                true
            }
            Op::RemoveExact(versions, privacy, epoch) => {
                let active = || privacy.load(std::sync::atomic::Ordering::Acquire) == epoch;
                if !active() {
                    return Ok(None);
                }
                if pins.iter().any(|p| versions.contains_key(&p.id)) {
                    return Err("固定项需先取消固定。");
                }
                if h.rows
                    .iter()
                    .filter(|r| versions.get(&r.id) == Some(&r.dots))
                    .count()
                    != versions.len()
                {
                    return Err("剪贴板记录已更新，未删除。");
                }
                next.rows.retain(|r| !versions.contains_key(&r.id));
                if !active() {
                    return Ok(None);
                }
                !versions.is_empty()
            }
            Op::CopyPrivate(id, stamp, sequence) => {
                let row = h
                    .rows
                    .iter()
                    .find(|r| r.secret && r.id == id && r.at == stamp)
                    .ok_or(STALE)?;
                let text = zeroize::Zeroizing::new(row.text.to_string());
                return Ok(Some(View {
                    private_copy: Some(PrivateCopy {
                        id,
                        stamp,
                        sequence,
                        text,
                    }),
                    ..View::default()
                }));
            }
            Op::Reveal(id, expected) => {
                let record = h
                    .rows
                    .iter()
                    .find(|r| r.id == id && r.at == expected && r.secret)
                    .ok_or(STALE)?;
                let mut view = self.history_view();
                view.reveal = Some(zeroize::Zeroizing::new(record.text.to_string()));
                return Ok(Some(view));
            }
            Op::Record(on) => {
                next.policy = [h.clock()?, 1];
                next.recording = on;
                true
            }
            Op::Capture(seq, privacy, epoch) => {
                let current = || privacy.load(std::sync::atomic::Ordering::SeqCst) == epoch;
                if !h.recording || !current() {
                    return Ok(None);
                }
                let Some((s, secret)) = clip::capture(seq, h.sensitive) else {
                    return Ok(None);
                };
                if !current() || !next.capture_marked(s.into(), time, secret)? || !current() {
                    return Ok(None);
                }
                true
            }
            #[cfg(test)]
            Op::Fixture(text) => next.capture(text, time)?,
            Op::Pin(id, yes) => {
                let mut list = pins.clone();
                list.retain(|p| p.id != id);
                if yes {
                    let row = h
                        .rows
                        .iter()
                        .find(|r| r.id == id && !r.secret)
                        .ok_or(STALE)?;
                    if list.len() >= 50 {
                        return Err("最多固定 50 条，取消一条后再试。");
                    }
                    list.insert(
                        0,
                        Pin {
                            id,
                            text: row.text.clone(),
                            at: row.at,
                            source: row.source,
                        },
                    );
                }
                write(root, PINS, &list)?;
                self.pins = Some(list);
                false
            }
            Op::Collect(id) => {
                let view = self.history_view();
                let r = view.rows.into_iter().find(|r| r.id == id).ok_or(STALE)?;
                favorites(
                    self.global.as_deref().unwrap_or(root),
                    Op::Save(None, r.body, r.kind == Kind::Code),
                )?;
                false
            }
            _ => return Err(STALE),
        };
        if dirty {
            self.remove_protected_pins(root, &next)?;
            write(root, HISTORY, &next)?;
            self.history = Some(next)
        }
        Ok(active.then(|| self.history_view()))
    }
    pub fn execute(&mut self, root: &Path, req: Request) -> Notice {
        let Request { op, page, token } = req;
        let saved = matches!(op, Op::Save(..) | Op::Commit(..));
        let background = matches!(op, Op::Capture(..) | Op::Used(..));
        Notice {
            page,
            token,
            background,
            saved,
            result: self.apply(root, page, op, token != 0),
        }
    }
}

pub(super) fn recent_folders(root: &Path) -> Vec<std::path::PathBuf> {
    let Ok(state) = load(root, SAVED, 64 << 20, Value::Null) else {
        return vec![];
    };
    if !matches!(state["version"].as_u64(), Some(1 | 2)) {
        return vec![];
    }
    let mut rows = state["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| {
            r["sensitive"] == false
                && r["protectedBody"].is_null()
                && r["kind"] == "file"
                && r["fileMode"] == "reference"
        })
        .collect::<Vec<_>>();
    rows.sort_by_key(|r| {
        std::cmp::Reverse((r["pinned"] == true, r["lastUsedAt"].as_i64().unwrap_or(0)))
    });
    let mut seen = std::collections::HashSet::new();
    rows.into_iter()
        .filter_map(|r| Some(Path::new(r["sourcePath"].as_str()?).parent()?.to_owned()))
        .filter(|p| p.is_absolute() && seen.insert(p.to_string_lossy().to_lowercase()))
        .take(8)
        .collect()
}
pub(super) fn secure_import(data: &mut Value) -> Result<()> {
    for item in data["items"].as_array_mut().ok_or(INVALID)? {
        if item["sensitive"] == true && item["kind"] != "file" {
            if item["protectedBody"].is_null() {
                if !item["content"].is_string() || item["id"].as_str().is_none_or(str::is_empty) {
                    return Err(INVALID);
                }
                saved::seal(item)?;
            } else if item["content"] != "" {
                return Err(INVALID);
            }
        }
    }
    Ok(())
}
pub(super) fn validate_import(root: &Path) -> Result<()> {
    let data: Value = load(root, SAVED, 64 << 20, Value::Null)?;
    for item in data["items"].as_array().into_iter().flatten() {
        if item["sensitive"] == true && item["kind"] != "file" {
            let mut clear = saved::unseal(item)?;
            zeroize::Zeroize::zeroize(&mut clear);
        }
    }
    favorites(root, Op::Open).map(|_| ())
}
#[cfg(test)]
pub(super) fn seed_upgrade_fixture(root: &Path) {
    let mut history = History::default();
    history.capture("跨版本剪贴板".into(), now()).unwrap();
    write(root, HISTORY, &history).unwrap();
    favorites(root, Op::Save(None, "升级前收藏".into(), false)).unwrap();
}
#[cfg(test)]
pub(super) fn verify_upgrade_fixture(root: &Path) {
    assert_eq!(History::open(root).unwrap().rows[0].text.as_ref(), "跨版本剪贴板");
    validate_import(root).unwrap();
    assert!(fs::read_to_string(root.join(SAVED)).unwrap().contains("升级前收藏"));
}
fn favorites(root: &Path, op: Op) -> Result<View> {
    let mut state: Value = load(
        root,
        SAVED,
        64 << 20,
        json!({"version":2,"categories":[],"items":[]}),
    )?;
    if !matches!(state["version"].as_u64(), Some(1 | 2)) || !state["categories"].is_array() {
        return Err(INVALID);
    }
    let mut tx = super::documents::Transaction::default();
    let mut revealed = None;
    let mut edit = None;
    let mut usage = None;
    let op = match op {
        Op::Commit(mut form, file) => {
            let result = saved::store_form(root, &mut state, &form, file, &mut tx);
            form.erase();
            result?;
            None
        }
        Op::CopyPrivate(id, stamp, sequence) => {
            // A copy is a one-shot response, never a searchable row or a reveal.
            let text = zeroize::Zeroizing::new(saved::reveal(&state, &id, stamp)?);
            return Ok(View {
                private_copy: Some(PrivateCopy {
                    id,
                    stamp,
                    sequence,
                    text,
                }),
                ..View::default()
            });
        }
        Op::EditPrivate(id, stamp) => {
            edit = Some(saved::edit_private(&state, id, stamp)?);
            Some(Op::Open)
        }
        Op::Manage(cmd) => {
            let export = matches!(cmd, Manage::Export(_));
            saved::manage(root, &mut state, cmd, &mut tx)?;
            export.then_some(Op::Open)
        }
        Op::Reveal(id, expected) => {
            revealed = Some(zeroize::Zeroizing::new(saved::reveal(
                &state, &id, expected,
            )?));
            Some(Op::Open)
        }
        other => Some(other),
    };
    let items = state["items"].as_array_mut().ok_or(INVALID)?;
    let mut ids = HashSet::new();
    for v in items.iter() {
        if v["id"]
            .as_str()
            .is_none_or(|s| s.is_empty() || !ids.insert(s.to_owned()))
            || !v["content"].is_string()
            || !v["title"].is_string()
            || !v["tags"].is_array()
            || !v["sensitive"].is_boolean()
            || !matches!(v["kind"].as_str(), Some("file" | "text" | "script"))
        {
            return Err(INVALID);
        }
    }
    let allowed = |v: &Value| v["sensitive"] == false && v["protectedBody"].is_null();
    let mut changed = true;
    let time = now();
    if let Some(op) = op {
        match op {
            Op::Open => changed = false,
            Op::CopyFiles(chosen, guard) => {
                if !(1..=128).contains(&chosen.len()) {
                    return Err("一次最多复制 128 个文件。");
                }
                let by_id = items
                    .iter()
                    .filter(|row| allowed(row))
                    .map(|row| (row["id"].as_str().unwrap_or_default(), row))
                    .collect::<std::collections::HashMap<_, _>>();
                let mut files = Vec::with_capacity(chosen.len());
                let mut unique = HashSet::new();
                for (id, stamp) in chosen {
                    let file = by_id
                        .get(id.as_ref())
                        .filter(|row| row["updatedAt"].as_i64() == Some(stamp))
                        .and_then(|row| saved::file(root, row))
                        .ok_or(STALE)?;
                    let item = super::disk::scan::FileRef::from_path(file.path, false)
                        .filter(|f| !f.dir && (!file.managed || file.size == f.stamp.size))
                        .ok_or("有文件已移动或不可用，请检查所选项。")?;
                    if !unique.insert(item.path.clone()) {
                        return Err("同一文件被选中多次，请保留一项。");
                    }
                    files.push((id, stamp, item));
                }
                return Ok(View {
                    file_copy: Some(FileCopy { files, guard }),
                    ..Default::default()
                });
            }
            Op::SaveFile(id, stamp, dest) => {
                let row = items
                    .iter()
                    .find(|v| {
                        allowed(v)
                            && v["id"] == id.as_ref()
                            && v["updatedAt"].as_i64() == Some(stamp)
                    })
                    .ok_or(STALE)?;
                let file = saved::file(root, row).ok_or(STALE)?;
                if !super::disk::scan::plain_path(&file.path)
                    || !super::documents::regular(&file.path)
                {
                    return Err(STALE);
                }
                dest.copy_from(&file.path, 1 << 30, |len, _| {
                    if file.managed && file.size != len {
                        Err(STALE)
                    } else {
                        Ok(())
                    }
                })?;
                changed = false;
            }
            Op::PinPrivate(id, expected, yes) => {
                let row = items
                    .iter_mut()
                    .find(|v| {
                        v["sensitive"] == true
                            && v["kind"] != "file"
                            && v["id"] == id.as_ref()
                            && v["updatedAt"].as_i64() == Some(expected)
                    })
                    .ok_or(STALE)?;
                row["pinned"] = json!(yes);
                row["updatedAt"] = json!(time.max(expected.saturating_add(1)));
            }
            Op::Pin(id, yes) => {
                let row = items
                    .iter_mut()
                    .find(|v| allowed(v) && v["id"] == id.as_ref())
                    .ok_or(STALE)?;
                row["pinned"] = json!(yes);
                row["updatedAt"] = json!(time);
            }
            Op::Used(id, stamp) => {
                let row = items
                    .iter_mut()
                    .find(|v| {
                        // Use counts are metadata only. Protected copies update
                        // recency after a successful private clipboard write.
                        v["id"] == id.as_ref() && v["updatedAt"].as_i64().unwrap_or(0) == stamp
                    })
                    .ok_or(STALE)?;
                let uses = row["useCount"].as_u64().unwrap_or(0).saturating_add(1);
                row["useCount"] = json!(uses);
                row["lastUsedAt"] = json!(time);
                usage = Some(Usage {
                    id,
                    stamp,
                    uses,
                    time,
                });
            }
            Op::Save(id, text, script) => {
                if text.trim().is_empty()
                    || text.contains('\0')
                    || text.encode_utf16().count() > 512 * 1024
                {
                    return Err("请填写有效的收藏内容。");
                }
                let title = |s: &str| {
                    s.trim()
                        .lines()
                        .next()
                        .unwrap_or("")
                        .chars()
                        .scan(0, |n, c| {
                            *n += c.len_utf16();
                            (*n <= 48).then_some(c)
                        })
                        .collect::<String>()
                };
                let row = if let Some(id) = id {
                    items
                        .iter_mut()
                        .find(|v| allowed(v) && v["kind"] != "file" && v["id"] == id.as_ref())
                        .ok_or(STALE)?
                } else {
                    if items.len() >= 2000 {
                        return Err("收藏夹已达到 2000 项上限。");
                    }
                    items.insert(0,json!({"id":draft::id().ok_or(SAVE)?,"title":"","content":"","kind":"text","pinned":false,"sensitive":false,"language":"","categoryId":"","tags":[],"fileName":"","fileSize":0,"fileMode":"","sourcePath":"","storedPath":"","useCount":0,"lastUsedAt":0,"createdAt":time}));
                    &mut items[0]
                };
                if row["title"] == "" || row["title"] == title(row["content"].as_str().unwrap()) {
                    row["title"] = json!(title(&text))
                }
                if !script {
                    row["language"] = json!("");
                } else if row["language"].as_str().is_none_or(str::is_empty) {
                    row["language"] = json!(mori_workspace::history::tools::script_language(&text));
                }
                row["kind"] = json!(if script { "script" } else { "text" });
                row["content"] = json!(text);
                row["updatedAt"] = json!(time);
            }
            _ => return Err(STALE),
        }
    }
    if changed {
        state["version"] = json!(2);
        write(root, SAVED, &state)?;
        tx.commit()
    }
    if usage.is_some() {
        return Ok(View {
            usage,
            ..Default::default()
        });
    }
    let mut rows = state["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| allowed(v))
        .map(|v| Row {
            id: v["id"].as_str().unwrap().into(),
            title: v["title"].as_str().unwrap().into(),
            body: v["content"].as_str().unwrap().into(),
            kind: if v["kind"] == "script" {
                Kind::Code
            } else {
                Kind::Text
            },
            pinned: v["pinned"] == true,
            time: v["updatedAt"].as_i64().unwrap_or(0),
            last_used: v["lastUsedAt"].as_i64().unwrap_or(0),
            uses: v["useCount"].as_u64().unwrap_or(0),
            tags: v["tags"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" "),
            language: v["language"].as_str().unwrap_or("").into(),
            category: v["categoryId"].as_str().unwrap_or("").into(),
            file: saved::file(root, v),
        })
        .collect::<Vec<_>>();
    rows.sort_by_key(|r| (!r.pinned, std::cmp::Reverse(r.time)));
    Ok(View {
        rows,
        usage: None,
        recording: false,
        sensitive: false,
        reveal: revealed,
        private_info: state["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| !allowed(v))
            .map(|v| {
                (
                    Text::from(v["id"].as_str().unwrap()),
                    PrivateInfo::from_row(v),
                )
            })
            .collect(),
        private_copy: None,
        file_copy: None,
        versions: Default::default(),
        history_stamp: Default::default(),
        history_bytes: 0,
        edit,
        hidden: state["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|v| !allowed(v))
            .map(|v| {
                (
                    v["id"].as_str().unwrap().into(),
                    v["title"].as_str().unwrap_or("敏感收藏").to_string(),
                    v["updatedAt"].as_i64().unwrap_or(0),
                )
            })
            .collect(),
        categories: saved::categories(&state),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recent_folders_only_include_public_references() {
        let root = std::env::temp_dir().join(format!("mori-fav-{}", draft::id().unwrap()));
        fs::create_dir(&root).unwrap();
        let row = |name: &str, pin: bool, secret: bool, mode: &str| {
            json!({"kind":"file","sensitive":secret,"pinned":pin,
            "sourcePath":root.join(name).join("doc.pdf"),"fileMode":mode})
        };
        write(
            &root,
            SAVED,
            &json!({"version":2,"items":[
                row("regular",false,false,"reference"),row("private",true,true,"reference"),
                row("copy",true,false,"managed"),row("pinned",true,false,"reference"),
                row("regular",true,false,"reference")
            ]}),
        )
        .unwrap();
        assert_eq!(
            recent_folders(&root),
            vec![root.join("pinned"), root.join("regular")]
        );
        fs::remove_file(root.join(SAVED)).unwrap();
        fs::remove_dir(root.join("Favorites")).unwrap();
        fs::remove_dir(root).unwrap();
    }
    #[test]
    fn clipboard_favorites_keep_their_language_without_guessing_shell_commands() {
        let root = std::env::temp_dir().join(format!("mori-clip-script-{}", draft::id().unwrap()));
        fs::create_dir(&root).unwrap();
        for (text, kind) in [
            ("const n=1;", "javascript"),
            ("select * from tasks", "sql"),
            ("def go():\n    pass", "python"),
            ("#!/usr/bin/env bash\necho OK", "bash"),
            ("{\n \"status\": true\n}", "json"),
            ("git status", "text"),
        ] {
            let view = favorites(
                &root,
                Op::Save(None, text.into(), super::kind(text) == Kind::Code),
            )
            .unwrap();
            let saved = view.rows.iter().find(|r| r.body.as_ref() == text).unwrap();
            assert_eq!(saved.language, kind);
        }
        assert_eq!(super::kind("[\"one\",\"two\"]"), Kind::Code);
        let item = favorites(&root, Op::Save(None, "# comment".into(), true))
            .unwrap()
            .rows[0]
            .clone();
        let mut form = Form::from_row(&item);
        form.language = "python".into();
        form.script = true;
        let manual = favorites(&root, Op::Commit(Box::new(form), None)).unwrap();
        assert!(manual
            .rows
            .iter()
            .any(|v| v.id == item.id && v.language == "python"));
        let updated =
            favorites(&root, Op::Save(Some(item.id.clone()), "pass".into(), true)).unwrap();
        assert!(updated
            .rows
            .iter()
            .any(|v| v.id == item.id && v.language == "python"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn favorite_form_is_atomic_preserves_protection_and_rejects_stale_edits() {
        let root = std::env::temp_dir().join(format!("mori-form-{}", draft::id().unwrap()));
        fs::create_dir(&root).unwrap();
        let v = favorites(
            &root,
            Op::Manage(Manage::Category(None, "项目".into(), 0x10b981)),
        )
        .unwrap();
        let cat = v.categories[0].id.clone();
        let submit = |f: Form| favorites(&root, Op::Commit(Box::new(f), None));
        let protected = submit(Form {
            private: true,
            title: "工作密码".into(),
            text: "qa-private-one".into(),
            category: cat.clone(),
            tags: "报表, 交接，交接".into(),
            ..Default::default()
        })
        .unwrap();
        assert!(
            protected.rows.is_empty() && protected.reveal.is_none() && protected.edit.is_none()
        );
        let (id, _, version) = protected.hidden[0].clone();
        let disk = fs::read(root.join(SAVED)).unwrap();
        assert!(!String::from_utf8_lossy(&disk).contains("qa-private-one"));
        let mut form = favorites(&root, Op::EditPrivate(id.clone(), version))
            .unwrap()
            .edit
            .unwrap();
        assert!(form.private && form.was_private);
        assert_eq!(
            (form.text.as_str(), form.tags.as_str()),
            ("qa-private-one", "报表, 交接")
        );
        form.text = "qa-private-two".into();
        let v = submit(form.clone()).unwrap();
        assert!(v.rows.is_empty() && v.hidden[0].2 > version);
        let file = fs::read(root.join(SAVED)).unwrap();
        assert!(!String::from_utf8_lossy(&file).contains("qa-private-two"));
        form.private = false;
        assert!(submit(form).is_err());
        assert!(submit(Form {
            text: "entry".into(),
            category: "missing".into(),
            ..Default::default()
        })
        .is_err());
        assert_eq!(fs::read(root.join(SAVED)).unwrap(), file);
        let normal = submit(Form {
            pinned: true,
            script: true,
            text: "print(1)\r\n".into(),
            language: "Python".into(),
            title: "周报".into(),
            category: cat.clone(),
            tags: "办公，日报".into(),
            ..Default::default()
        })
        .unwrap();
        let row = &normal.rows[0];
        assert!(
            row.pinned && row.language == "python" && row.kind == Kind::Code && row.category == cat
        );
        assert_eq!(row.body.as_ref(), "print(1)\n");
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn favorite_file_edit_is_atomic_and_preserves_original_and_copy() {
        let root = std::env::temp_dir().join(format!("mori-file-edit-{}", draft::id().unwrap()));
        fs::create_dir(&root).unwrap();
        let original = root.join("预算.xlsx");
        fs::write(&original, b"spreadsheet").unwrap();
        let category = favorites(
            &root,
            Op::Manage(Manage::Category(None, "项目".into(), 0x10b981)),
        )
        .unwrap()
        .categories[0]
            .id
            .clone();
        for managed in [true, false] {
            let view = favorites(
                &root,
                Op::Manage(Manage::Add(vec![original.clone()], managed, String::new())),
            )
            .unwrap();
            let row = view
                .rows
                .iter()
                .find(|r| r.file.as_ref().is_some_and(|f| f.managed == managed))
                .unwrap();
            let mut form = Form::from_row(row);
            form.title = "六月预算".into();
            form.tags = "财务，六月".into();
            form.category = category.clone();
            let save = |v: Form| favorites(&root, Op::Commit(Box::new(v), None));
            let result = save(form.clone()).unwrap();
            let updated = result.rows.iter().find(|v| v.id == row.id).unwrap();
            assert_eq!(updated.title.as_ref(), "六月预算");
            assert_eq!(updated.category, category);
            assert!(updated.tags.contains("财务") && updated.tags.contains("六月"));
            let path = &updated.file.as_ref().unwrap().path;
            assert_eq!(*path, row.file.as_ref().unwrap().path);
            assert_eq!(fs::read(path).unwrap(), b"spreadsheet");
            assert_eq!(fs::read(&original).unwrap(), b"spreadsheet");
            assert!(
                save(form).is_err(),
                "stale edit must not overwrite newer data"
            );
            favorites(
                &root,
                Op::Manage(Manage::Remove(vec![(updated.id.clone(), updated.time)])),
            )
            .unwrap();
            assert!(original.exists());
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn repair_only_the_missing_reference_and_keep_favorite_metadata() {
        let root = std::env::temp_dir().join(format!("mori-relink-{}", draft::id().unwrap()));
        fs::create_dir(&root).unwrap();
        let old = root.join("核对表.xlsx");
        let new = root.join("整理后.xlsx");
        let wrong = root.join("整理后.txt");
        fs::write(&old, b"old").unwrap();
        fs::write(&new, b"new report").unwrap();
        fs::write(&wrong, b"bad").unwrap();
        let category = favorites(
            &root,
            Op::Manage(Manage::Category(None, "财务".into(), 0x10b981)),
        )
        .unwrap()
        .categories[0]
            .id
            .clone();
        let view = favorites(
            &root,
            Op::Manage(Manage::Add(vec![old.clone()], false, category.clone())),
        )
        .unwrap();
        let mut form = Form::from_row(&view.rows[0]);
        form.title = "月报".into();
        form.tags = "交付".into();
        let id = view.rows[0].id.clone();
        favorites(&root, Op::Commit(Box::new(form), None)).unwrap();
        let stamp = favorites(&root, Op::Pin(id.clone(), true)).unwrap().rows[0].time;
        let relink = |expected, path: &Path| {
            favorites(
                &root,
                Op::Manage(Manage::Relink {
                    id: id.clone(),
                    expected,
                    original: old.clone(),
                    replacement: path.to_owned(),
                }),
            )
        };
        assert!(relink(stamp, &new).is_err());
        fs::remove_file(&old).unwrap();
        assert!(relink(stamp - 1, &new).is_err());
        assert!(relink(stamp, &wrong).is_err());
        let restored = relink(stamp, &new).unwrap();
        let row = &restored.rows[0];
        assert_eq!(row.id, id);
        assert_eq!(row.title.as_ref(), "月报");
        assert!(row.tags.contains("交付") && row.pinned);
        assert_eq!(row.category, category);
        assert_eq!(row.file.as_ref().unwrap().path, new);
        assert!(row.time > stamp && !old.exists());
        assert_eq!(fs::read(new).unwrap(), b"new report");
        fs::remove_dir_all(root).unwrap()
    }
    #[test]
    fn keeps_private_content_out_of_search_and_files_out_of_backup() {
        let root = std::env::temp_dir().join(format!("mori-native-{}", draft::id().unwrap()));
        fs::create_dir(&root).unwrap();
        let manage = |cmd| favorites(&root, Op::Manage(cmd)).unwrap();
        let saved = manage(Manage::Category(None, "项目".into(), 0x10b981));
        let cat = saved.categories[0].id.clone();
        let first = favorites(&root, Op::Save(None, "测试正文".into(), false)).unwrap();
        let id = first.rows[0].id.clone();
        let mut form = Form::from_row(&first.rows[0]);
        form.category = cat.clone();
        let tagged = favorites(&root, Op::Commit(Box::new(form), None)).unwrap();
        assert_eq!(tagged.rows[0].category, cat);
        let hidden = manage(Manage::Protect(id.clone(), tagged.rows[0].time, true));
        let stamp = hidden.hidden[0].2;
        assert!(hidden.rows.is_empty());
        assert!(favorites(&root, Op::CopyPrivate(id.clone(), stamp - 1, 12)).is_err());
        let copied = favorites(&root, Op::CopyPrivate(id.clone(), stamp, 12)).unwrap();
        assert!(copied.rows.is_empty() && copied.reveal.is_none());
        let copy = copied.private_copy.unwrap();
        assert_eq!((copy.text.as_str(), copy.sequence), ("测试正文", 12));
        assert!(favorites(&root, Op::Reveal(id.clone(), stamp - 1)).is_err());
        assert_eq!(
            favorites(&root, Op::Reveal(id.clone(), stamp))
                .unwrap()
                .reveal
                .as_ref()
                .map(|s| s.as_str()),
            Some("测试正文")
        );
        assert!(favorites(&root, Op::PinPrivate(id.clone(), stamp - 1, true)).is_err());
        let pinned = favorites(&root, Op::PinPrivate(id.clone(), stamp, true)).unwrap();
        assert!(pinned.rows.is_empty() && pinned.private_info[&id].pinned);
        assert_eq!(pinned.private_info[&id].category, cat);
        assert!(favorites(&root, Op::Reveal(id.clone(), stamp)).is_err());
        let stamp = pinned.hidden[0].2;
        let used = favorites(&root, Op::Used(id.clone(), stamp)).unwrap();
        assert!(used.rows.is_empty() && used.hidden.is_empty());
        assert!(used
            .usage
            .is_some_and(|v| v.id == id && v.stamp == stamp && v.uses > 0));
        assert!(favorites(&root, Op::Open).unwrap().private_info[&id].uses > 0);
        assert!(used.reveal.is_none());
        let src = root.join("sample.txt");
        fs::write(&src, "fixture").unwrap();
        let file = manage(Manage::Add(vec![src.clone()], true, cat.clone()));
        let path = file.rows[0].file.clone().unwrap().path;
        assert!(path.is_file());
        let dest = root.join("backup.json");
        manage(Manage::Export(dest.clone().into()));
        let bytes = fs::read_to_string(&dest).unwrap();
        assert!(!bytes.contains("测试正文") && !bytes.contains("sample.txt"));
        manage(Manage::RemovePrivate(id.clone(), stamp));
        manage(Manage::Remove(vec![(
            file.rows[0].id.clone(),
            file.rows[0].time,
        )]));
        assert!(src.is_file() && !path.exists());
        let restored = manage(Manage::Import(dest.clone()));
        assert_eq!(restored.hidden.len(), 1);
        let visible = manage(Manage::Protect(id, stamp, false));
        assert_eq!(visible.rows[0].body.as_ref(), "测试正文");
        let uncategorized = manage(Manage::RemoveCategory(cat));
        assert!(uncategorized.rows[0].category.is_empty());
        for p in [dest, src, root.join(SAVED)] {
            fs::remove_file(p).unwrap()
        }
        fs::remove_dir(path.parent().unwrap()).unwrap();
        for p in ["Favorites/files", "Favorites", ""] {
            fs::remove_dir(root.join(p)).unwrap()
        }
    }
    #[test]
    fn stale_or_cancelled_clipboard_removals_leave_recopied_rows_intact() {
        let root = std::env::temp_dir().join(format!("mori-undo-{}", draft::id().unwrap()));
        fs::create_dir(&root).unwrap();
        let mut db = Library::new(root.clone());
        let read = |db: &mut Library, op| db.apply(&root, Page::Clipboard, op, true);
        let record = || Op::Fixture("临时会议记录".into());
        let first = read(&mut db, record()).unwrap().unwrap();
        let second = read(&mut db, record()).unwrap().unwrap();
        assert_ne!(first.versions, second.versions);
        assert!(read(&mut db, Op::Clear(first.history_stamp)).is_err());
        let epoch = Arc::new(std::sync::atomic::AtomicU64::new(2));
        assert!(read(&mut db, Op::RemoveExact(first.versions, epoch.clone(), 2)).is_err());
        assert!(read(&mut db, Op::RemoveExact(second.versions, epoch, 1))
            .unwrap()
            .is_none());
        assert_eq!(read(&mut db, Op::Open).unwrap().unwrap().rows.len(), 1);
        assert!(read(&mut db, Op::Clear(second.history_stamp))
            .unwrap()
            .unwrap()
            .rows
            .is_empty());
        fs::remove_dir_all(root).unwrap()
    }
    #[test]
    fn privacy_and_retention_before_display() {
        let root = std::env::temp_dir().join(format!("mori-native-{}", draft::id().unwrap()));
        fs::create_dir(&root).unwrap();
        let mut history = History::default();
        let time = now();
        history
            .capture("expired".into(), time - 2592000001)
            .unwrap();
        assert!(history.prune(time).unwrap());
        history.capture("private fixture".into(), time).unwrap();
        let row = &mut history.rows[0];
        row.secret = true;
        let pin = Pin {
            id: row.id.clone(),
            text: row.text.clone(),
            at: row.at,
            source: 1,
        };
        write(&root, PINS, &vec![pin]).unwrap();
        write(&root, HISTORY, &history).unwrap();
        let mut lib = Library::default();
        let view = lib
            .apply(&root, Page::Clipboard, Op::Open, true)
            .unwrap()
            .unwrap();
        assert!(view.rows.is_empty());
        assert!(lib
            .apply(
                &root,
                Page::Clipboard,
                Op::Collect(history.rows[0].id.clone()),
                true
            )
            .is_err());
        let ticket = Arc::new(std::sync::atomic::AtomicU64::new(1));
        // Already invalidated by a lock. This must not access the OS clipboard.
        assert!(lib
            .apply(&root, Page::Clipboard, Op::Capture(0, ticket, 0), true)
            .unwrap()
            .is_none());
        let protected = json!({"version":2,"categories":[],"items":[{"id":"hidden","title":"hidden","content":"","protectedBody":"X","sensitive":true,"tags":[],"kind":"text"}]});
        write(&root, SAVED, &protected).unwrap();
        assert!(favorites(&root, Op::Open).unwrap().rows.is_empty());
        assert!(favorites(
            &root,
            Op::Manage(Manage::Remove(vec![("hidden".into(), 0)]))
        )
        .is_err());
        let data = fs::read(root.join(SAVED)).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&data).unwrap(), protected);
        for path in [SAVED, HISTORY, PINS] {
            fs::remove_file(root.join(path)).unwrap()
        }
        fs::remove_dir(root.join("Favorites")).unwrap();
        fs::remove_dir(root).unwrap();
    }
}
