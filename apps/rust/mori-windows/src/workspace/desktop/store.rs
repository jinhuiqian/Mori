//! Serialized owner of the local profile. Only the worker ever owns a
//! writable document. A failed read never falls back to an empty document.
pub(super) mod island;
mod replica;
mod upgrade;
#[cfg(test)]
pub(super) mod upgrade_fixture;
use super::{
    devices::{Book, Edit},
    link,
};
use super::{
    documents,
    photos::{self, Paste, Photo},
    planner::{self, Attachment, Change, Plan},
};
use crate::todo::draft::{self, Day, Draft};
use serde_json::{json, Value};
use std::sync::{atomic::Ordering, Arc};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    sync::mpsc,
    thread,
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::*,
    Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH},
    System::Time::GetDynamicTimeZoneInformation,
    UI::WindowsAndMessaging::PostMessageW,
};

const RETIRED: &str = "手机已移除，旧配对已停用。凭据文件暂时无法清理。";
fn remove_credential(root: &Path) -> Result<()> {
    match fs::remove_file(root.join("companion.bin")) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("未能移除配对，请检查文件权限后重试。"),
    }
}

const LIMIT: usize = 24 * 1024 * 1024;
const INVALID: &str = "待办资料暂时无法读取，原文件已保留。";
const WRITE: &str = "保存未完成，请重试。";
type Result<T> = std::result::Result<T, &'static str>;

pub(super) fn bounded(path: &Path, max: usize) -> io::Result<Vec<u8>> {
    let mut data = vec![];
    File::open(path)?
        .take(max as u64 + 1)
        .read_to_end(&mut data)?;
    if data.len() > max {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(data)
}
pub(super) fn digest(bytes: &[u8]) -> Result<String> {
    use std::fmt::Write;
    let mut out = [0u8; 32];
    if unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            null(),
            0,
            bytes.as_ptr(),
            bytes.len() as u32,
            out.as_mut_ptr(),
            32,
        )
    } < 0
    {
        return Err(WRITE);
    }
    let mut hex = String::with_capacity(64);
    for b in out {
        let _ = write!(hex, "{b:02x}");
    }
    Ok(hex)
}
pub(super) fn protect(input: &mut [u8], seal: bool) -> io::Result<Vec<u8>> {
    protect_key(input, seal, &[])
}
pub(super) fn protect_key(input: &mut [u8], seal: bool, key: &[u8]) -> io::Result<Vec<u8>> {
    let entropy = CRYPT_INTEGER_BLOB {
        cbData: key.len() as u32,
        pbData: key.as_ptr() as *mut u8,
    };
    let entropy = if key.is_empty() { null() } else { &entropy };
    let src = CRYPT_INTEGER_BLOB {
        cbData: input.len() as u32,
        pbData: input.as_mut_ptr(),
    };
    unsafe {
        let mut dst = std::mem::zeroed();
        let ok = if seal {
            CryptProtectData(
                &src,
                null(),
                entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut dst,
            )
        } else {
            CryptUnprotectData(
                &src,
                null_mut(),
                entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut dst,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        let bytes = if dst.cbData == 0 {
            vec![]
        } else {
            std::slice::from_raw_parts(dst.pbData, dst.cbData as usize).to_vec()
        };
        if !seal && dst.cbData != 0 {
            use zeroize::Zeroize;
            std::slice::from_raw_parts_mut(dst.pbData, dst.cbData as usize).zeroize();
        }
        LocalFree(dst.pbData.cast());
        Ok(bytes)
    }
}

pub(super) fn move_path(p: &Path) -> Vec<u16> {
    use std::path::{Component, Prefix};
    let mut name = std::ffi::OsString::new();
    if p.is_absolute()
        && matches!(p.components().next(),Some(Component::Prefix(k)) if matches!(k.kind(),Prefix::Disk(_)))
        && !p.components().any(|c| c == Component::ParentDir)
    {
        name.push(r"\\?\");
    }
    name.push(p.as_os_str());
    name.encode_wide()
        .map(|v| if v == 47 { 92 } else { v })
        .chain([0])
        .collect()
}
pub(super) fn atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", draft::id().ok_or(io::ErrorKind::Other)?));
    let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    let written = f.write_all(bytes).and_then(|_| f.sync_all());
    drop(f);
    let wide = move_path;
    let result = written.and_then(|_| {
        if unsafe {
            MoveFileExW(
                wide(&tmp).as_ptr(),
                wide(path).as_ptr(),
                MOVEFILE_WRITE_THROUGH | MOVEFILE_REPLACE_EXISTING,
            )
        } == 0
        {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    });
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}
pub(super) fn zone() -> Result<String> {
    let mut info = unsafe { std::mem::zeroed() };
    if unsafe { GetDynamicTimeZoneInformation(&mut info) } == u32::MAX {
        return Err(WRITE);
    }
    let chars = &info.TimeZoneKeyName;
    let n = chars.iter().position(|c| *c == 0).ok_or(WRITE)?;
    if !(1..=80).contains(&n) {
        return Err(WRITE);
    }
    let name = String::from_utf16(&chars[..n]).map_err(|_| WRITE)?;
    super::alarms::zone_name(&name, false).ok_or("系统时区无法转换，未保存。")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Theme {
    Light,
    Dark,
    #[default]
    System,
}
impl Theme {
    pub fn key(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::System => "system",
        }
    }
}
#[derive(Clone, Debug)]
pub(super) struct Item {
    pub id: String,
    pub text: String,
    pub day: Day,
    pub minute: i32,
    pub done: bool,
    pub details: String,
    pub metadata: Option<Arc<planner::Details>>,
    pub image: Option<Photo>,
    pub routine: bool,
    pub version: String,
    pub timezone: String,
    /// Expanded per day while active. A completed series remains on its original day.
    pub repeated: bool,
    pub frequency: planner::Repeat,
    pub created: i64,
    pub undated: bool,
    pub revision: u64,
}
pub(super) struct Snapshot {
    pub first_open: bool,
    pub items: Vec<Item>,
    pub book: Book,
    pub transfers: Arc<super::files::Hub>,
    pub plan: Plan,
    pub paired: bool,
    pub resume_link: bool,
    pub theme: Theme,
    pub run: super::settings::Run,
}
pub(super) enum Command {
    PanelPictures(mpsc::Sender<super::settings::wallpaper::Shelf>),
    Deck(Box<island::Call>),
    Quick(Box<super::quick::Call>),
    Applications(Option<Box<super::quick::Directory>>),
    Shot(super::history::Request),
    Preference(super::settings::Change),
    #[allow(dead_code)]
    Refresh,
    Transfer(super::files::Edit),
    FileAction(super::files::Operation),
    Device(Edit),
    RestoreTaskText {
        original: String,
        original_revision: u64,
        copy: String,
        copy_revision: u64,
    },
    Wire(Box<link::Call>),
    Start(std::net::Ipv4Addr),
    WatchPhones(u64),
    Link {
        device: String,
        epoch: u64,
        choice: Option<bool>,
    },
    Revoke,
    Plan(Change),
    SaveFile(Attachment, documents::SaveTarget),
    OpenFile(Attachment),
    Library(super::library::Request),
    AddFiles(Draft, Vec<photos::Staged>),
    Add(Draft, Option<Paste>),
    Photo(photos::Job),
    Toggle(String, bool),
    Theme(Theme),
    Update(String, Draft, Arc<super::editing::Original>),
    AddEditCopy(Draft),
    Delete(String, u64, Vec<Attachment>),
}
pub(super) enum Reply {
    Deck(Box<island::Answer>),
    Shot(super::history::Response),
    Preferences(
        super::settings::Run,
        Option<super::settings::wallpaper::Update>,
    ),
    Refreshed(Vec<Item>, Plan, super::settings::Run),
    Started(link::Server),
    Watching(u64, Vec<(String, link::Standby)>),
    Link {
        device: String,
        epoch: u64,
        needs_consent: bool,
        result: Result<Option<link::Standby>>,
    },
    Revoked,
    PeerTasks(Vec<Item>, Plan),
    PeerHistory(super::library::View),
    PeerBlob(String),
    Planned(Vec<Item>, Plan),
    FileSaved,
    Display(super::files::Display),
    OpenFile(PathBuf),
    Library(super::library::Notice),
    Loaded(Snapshot),
    DevicesEdited(Book, Option<&'static str>),
    DeviceChanged {
        book: Book,
        transfers: Arc<super::files::Hub>,
        paired: bool,
        resume: bool,
        warning: Option<&'static str>,
    },
    SavedFiles(Item, Plan),
    Saved(Item),
    Changed(String, bool, u64),
    Theme(Theme),
    Updated(Item),
    EditConflict(Option<Box<super::editing::Conflict>>),
    SavedEditCopy(Item),
    Photo(photos::Event),
    Deleted(String),
}
pub(super) struct Profile {
    // root is stable for the lifetime of this desktop. A phone change
    // only swaps connection_root and its own file-transfer queue.
    root: PathBuf,
    connection_root: PathBuf,
    _lock: Arc<File>,
    base: PathBuf,
    // Keep only the identity, not a second copy of the decoded animation.
    panel_picture: Option<(mori_island::panel::BackgroundSetting, u128)>,
    book: Book,
    transfers: Arc<super::files::Hub>,
    state: Value,
    previews: documents::Previews,
}
fn item(row: &Value) -> Result<Item> {
    let schedule = field(row, "schedule");
    let get = |key: &str| field(row, key).as_str().unwrap_or("");
    let text = if get("content").is_empty() {
        format!("{}\n{}", get("title"), get("body"))
            .trim_end()
            .to_owned()
    } else {
        get("content").to_owned()
    };
    let metadata = planner::Details::read(row);
    let details = metadata.as_ref().map_or_else(String::new, |v| v.summary());
    let (day, minute, timezone, frequency) = if schedule.is_null() {
        let day = field(row, "created")
            .as_u64()
            .and_then(draft::local_time)
            .and_then(|t| Day::new(t.wYear.into(), t.wMonth.into(), t.wDay.into()))
            .or_else(|| draft::clock("").map(|v| v.0))
            .ok_or(INVALID)?;
        (day, -1, "UTC".to_string(), planner::Repeat::Once)
    } else {
        let minute = schedule["minute"]
            .as_i64()
            .filter(|x| (-1..1440).contains(x))
            .ok_or(INVALID)?;
        let day = planner::date(schedule["day"].as_str().ok_or(INVALID)?)?;
        let name = schedule["zone"]
            .as_str()
            .filter(|v| !v.is_empty() && v.len() <= 80)
            .ok_or(INVALID)?;
        let frequency =
            planner::Repeat::parse(&schedule["repeat"], minute as i32).ok_or(INVALID)?;
        (day, minute as i32, name.to_string(), frequency)
    };
    if text.is_empty()
        || text.encode_utf16().count() > 8448
        || get("title").is_empty()
        || !matches!(field(row, "type").as_str(), Some("task" | "note"))
    {
        return Err(INVALID);
    }
    let revision = ["fields", "details"]
        .into_iter()
        .flat_map(|name| row[name].as_object().into_iter().flat_map(|o| o.values()))
        .map(|v| v["clock"].as_u64().unwrap_or(0) * 2 + v["actor"].as_u64().unwrap_or(0))
        .max()
        .unwrap_or_default()
        .max(row["desktopEdit"].as_u64().unwrap_or(0).saturating_mul(2));
    Ok(Item {
        id: row["id"].as_str().ok_or(INVALID)?.to_owned(),
        day,
        created: field(row, "created").as_i64().unwrap_or(0),
        undated: schedule.is_null(),
        minute,
        repeated: frequency != planner::Repeat::Once && field(row, "done") != true,
        frequency,
        revision,
        text,
        done: field(row, "done").as_bool().unwrap_or(false),
        details,
        metadata,
        image: None,
        routine: false,
        version: format!(
            "{}-{}",
            row["fields"]["schedule"]["clock"], row["fields"]["schedule"]["actor"]
        ),
        timezone,
    })
}

fn content(raw: &str) -> Result<(String, String)> {
    let text = raw.trim().replace("\r\n", "\n");
    if text.is_empty() || text.contains('\0') || text.encode_utf16().count() > 8448 {
        return Err("待办内容为空或过长。");
    }
    let title: String = text
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .scan(0, |n, c| {
            *n += c.len_utf16();
            (*n <= 240).then_some(c)
        })
        .collect();
    Ok((title, text))
}
fn live<'a>(state: &'a mut Value, id: &str) -> Result<&'a mut Value> {
    state["rows"]
        .as_array_mut()
        .ok_or(INVALID)?
        .iter_mut()
        .find(|r| r["id"] == id && r["deleted"] == false && r["kind"] == "item")
        .ok_or("待办已变化，请重新选择。")
}
impl Profile {
    pub(super) fn open(root: PathBuf) -> Result<(Self, Snapshot)> {
        Self::open_at(
            root,
            env!("MORI_BUILD_NUMBER").parse().map_err(|_| INVALID)?,
        )
    }
    fn open_at(root: PathBuf, build: u64) -> Result<(Self, Snapshot)> {
        // Reuse the existing profile lifetime marker. A visit or a
        // different device must not create another introduction.
        let first_open = matches!(root.join("workspace.lock").try_exists(), Ok(false))
            && matches!(root.join("todo/state.bin").try_exists(), Ok(false));
        super::migration::snapshot::plain(&root.join("workspace.lock"))?;
        fs::create_dir_all(&root).map_err(|_| INVALID)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(root.join("workspace.lock"))
            .map_err(|_| "当前工作区已在使用，无法再次打开。")?;
        let lock = Arc::new(lock);
        let (profile, mut snapshot) = upgrade::open(&root, build, |book| {
            Self::open_book(root.clone(), lock.clone(), book)
        })?;
        snapshot.first_open = first_open && snapshot.book.devices.is_empty() && !snapshot.paired;
        Ok((profile, snapshot))
    }
    fn open_book(base: PathBuf, lock: Arc<File>, book: Book) -> Result<(Self, Snapshot)> {
        let root = book.root(&base)?;
        let connection_root = book.connection_root(&base)?;
        documents::safe_dir(&root.join("todo"))?;
        let path = root.join("todo/state.bin");
        let state: Value = match File::open(path) {
            Ok(f) => {
                let mut sealed = vec![];
                f.take((LIMIT + 1048577) as u64)
                    .read_to_end(&mut sealed)
                    .map_err(|_| INVALID)?;
                if sealed.len() > LIMIT + 1048576 {
                    return Err(INVALID);
                }
                let bytes = protect(&mut sealed, false).map_err(|_| INVALID)?;
                if bytes.len() > LIMIT {
                    return Err(INVALID);
                }
                serde_json::from_slice(&bytes).map_err(|_| INVALID)?
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                json!({"version":1,"clock":0,"rows":[],"labelCatalog":[]})
            }
            _ => return Err(INVALID),
        };
        let (items, plan) = Self::project(&state)?;
        let theme = match fs::read_to_string(base.join("themeMode")).as_deref() {
            Ok("light") => Theme::Light,
            Ok("dark") => Theme::Dark,
            _ => Theme::System,
        };
        let transfers = super::files::Hub::for_workspace(&connection_root, &base)?;
        let run = super::settings::Run::load(&base);
        let paired = !book.idle && connection_root.join("companion.bin").is_file();
        let resume_link = paired && !book.requires_consent() && link::enabled(&connection_root);
        Ok((
            Self {
                root,
                connection_root,
                _lock: lock,
                base,
                panel_picture: run.picture_identity(),
                book: book.clone(),
                transfers: transfers.clone(),
                state,
                previews: Default::default(),
            },
            Snapshot {
                first_open: false,
                book,
                transfers,
                items,
                plan,
                theme,
                run,
                paired,
                resume_link,
            },
        ))
    }
    pub(super) fn validate_import(state: &Value) -> Result<()> {
        replica::validate(state)?;
        Self::project(state).map(|_| ())
    }
    fn project(state: &Value) -> Result<(Vec<Item>, Plan)> {
        let clock = state["clock"].as_u64().ok_or(INVALID)?;
        let rows = state["rows"].as_array().ok_or(INVALID)?;
        if state["version"] != 1
            || rows.len() > 20000
            || clock > 9_000_000_000_000_000
            || !state["labelCatalog"].is_array()
        {
            return Err(INVALID);
        }
        let mut ids = HashSet::new();
        let mut items = vec![];
        let mut plan = Plan::read(state)?;
        for row in rows {
            let id = row["id"].as_str().ok_or(INVALID)?;
            if id.is_empty()
                || id.len() > 100
                || !id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
                || !ids.insert(id)
            {
                return Err(INVALID);
            }
            for group in ["fields", "details"] {
                if group == "details" && row[group].is_null() {
                    continue;
                }
                for f in row[group].as_object().ok_or(INVALID)?.values() {
                    if !(1..=clock).contains(&f["clock"].as_u64().ok_or(INVALID)?)
                        || f["actor"].as_u64().ok_or(INVALID)? > 1
                    {
                        return Err(INVALID);
                    }
                }
            }
            if row["deleted"].as_bool().ok_or(INVALID)? {
                continue;
            }
            if row["kind"] == "item" {
                let mut task = item(row)?;
                task.image = plan
                    .files
                    .get(&task.id)
                    .and_then(|v| v.iter().find(|f| photos::previewable(f)))
                    .map(|f| Photo {
                        id: f.id.clone(),
                        sha: f.sha.clone(),
                        size: f.size as usize,
                    });
                if task.repeated && !task.done {
                    let mask = task.frequency.days(task.day);
                    plan.legacy.push((task, mask));
                } else {
                    items.push(task);
                }
            }
        }
        plan.index_repeats();
        Ok((items, plan))
    }
    fn device(&mut self, edit: Edit) -> Result<Reply> {
        if matches!(edit, Edit::CancelInvite)
            && self
                .connection_root
                .join("companion.bin")
                .try_exists()
                .map_err(|_| WRITE)?
        {
            return Err("手机已完成配对。");
        }
        let archive = matches!(edit, Edit::Archive);
        let forget = match &edit {
            Edit::Forget(id) => Some(id.clone()),
            _ => None,
        };
        let renaming = matches!(&edit, Edit::Rename(..));
        let mut next = self.book.change(edit)?;
        // Editing a remembered phone must not select it, open a data gate
        // or interrupt the active phone's transfer hub.
        if renaming || forget.is_some() {
            let mut warning = None;
            if let Some(id) = forget {
                let mut target = self.book.clone();
                target.current = id.clone();
                let root = target.connection_root(&self.base)?;
                if id.is_empty() {
                    // The primary slot exists only while its credential does.
                    // Never clear idle in the registry before removing it.
                    remove_credential(&root)?;
                    let _ = next.save(&self.base);
                } else {
                    next.save(&self.base)?;
                    warning = remove_credential(&root).err().map(|_| RETIRED);
                }
            } else {
                next.save(&self.base)?;
            }
            next.refresh_connections(&self.base);
            self.book = next.clone();
            return Ok(Reply::DevicesEdited(next, warning));
        }
        next.refresh_connections(&self.base);
        let endpoint = next.connection_root(&self.base)?;
        let switched = endpoint != self.connection_root;
        let transfers = if switched {
            super::files::Hub::for_workspace(&endpoint, &self.base)?
        } else {
            self.transfers.clone()
        };
        // Save the registry before touching the old credential. A failed
        // registry write must leave the selected phone fully usable. Once
        // archived, the route cannot be loaded even if a file is locked.
        next.save(&self.base)?;
        let mut warning = None;
        if archive {
            warning = remove_credential(&self.connection_root)
                .err()
                .map(|_| RETIRED);
            let _ = self.transfers.detach_recipient();
        }
        if switched {
            self.transfers.retire();
        }
        let paired = !next.idle && endpoint.join("companion.bin").is_file();
        let resume = paired && !next.requires_consent() && link::enabled(&endpoint);
        self.connection_root = endpoint;
        self.book = next.clone();
        self.transfers = transfers.clone();
        Ok(Reply::DeviceChanged {
            book: next,
            transfers,
            paired,
            resume,
            warning,
        })
    }
    fn apply(&mut self, cmd: Command) -> Result<Reply> {
        if matches!(&cmd, Command::Refresh) {
            let (items, plan) = Self::project(&self.state)?;
            let run = super::settings::Run::load(&self.base);
            self.panel_picture = run.picture_identity();
            return Ok(Reply::Refreshed(items, plan, run));
        }
        if let Command::Preference(change) = cmd {
            let (run, pictures) = super::settings::Run::change(
                &self.base,
                &self.transfers,
                change,
                self.panel_picture,
            )?;
            self.panel_picture = run.picture_identity();
            return Ok(Reply::Preferences(run, pictures));
        }
        if let Command::Theme(mode) = cmd {
            atomic(&self.base.join("themeMode"), mode.key().as_bytes()).map_err(|_| WRITE)?;
            return Ok(Reply::Theme(mode));
        }
        if let Command::Photo(job) = cmd {
            return Ok(Reply::Photo(photos::process(&self.root, job)));
        }
        if let Command::FileAction(op) = cmd {
            return Ok(self
                .transfers
                .operate(op)?
                .map_or(Reply::FileSaved, Reply::Display));
        }
        if let Command::Transfer(edit) = cmd {
            self.transfers.edit(edit)?;
            return Ok(Reply::FileSaved);
        }
        let edit_copy = matches!(&cmd, Command::AddEditCopy(_));
        let (cmd, mut attachments) = match cmd {
            Command::AddEditCopy(d) => (Command::Add(d, None), Vec::new()),
            Command::AddFiles(d, parts) => (Command::Add(d, None), parts),
            _ => (cmd, vec![]),
        };
        let mut files = documents::Transaction::default();
        if let Command::OpenFile(file) = cmd {
            let plan = Plan::read(&self.state)?;
            let file = plan
                .files
                .into_values()
                .flatten()
                .find(|v| v.matches(&file))
                .ok_or(INVALID)?;
            return self.previews.open(&self.root, &file).map(Reply::OpenFile);
        }
        if let Command::SaveFile(file, path) = cmd {
            let plan = Plan::read(&self.state)?;
            let original = plan
                .files
                .into_values()
                .flatten()
                .find(|v| v.matches(&file))
                .ok_or(INVALID)?;
            documents::save(&self.root, original, &path)?;
            return Ok(Reply::FileSaved);
        }
        let mut next = self.state.clone();
        let stamp = next["clock"].as_u64().ok_or(INVALID)? + 1;
        if stamp > 9_000_000_000_000_000 {
            return Err(WRITE);
        }
        next["clock"] = json!(stamp);
        let reg = |v: Value| json!({"clock":stamp,"actor":1,"value":v});
        let reply = match cmd {
            Command::FileAction(_)
            | Command::Transfer(_)
            | Command::AddFiles(..)
            | Command::AddEditCopy(_)
            | Command::Device(_)
            | Command::OpenFile(_)
            | Command::SaveFile(..) => unreachable!(),
            Command::Plan(op) => {
                let old = Plan::read(&self.state)?;
                match op {
                    Change::DayFiles(t, paths) => {
                        let parent = planner::attachment_key(&t.id, t.day);
                        if old
                            .rule(&t.id, t.day)
                            .is_none_or(|r| r.version != t.version || !r.occurs(t.day))
                        {
                            return Err(INVALID);
                        }
                        if old.record(&t.id, t.day).is_none() {
                            planner::register(
                                &mut next,
                                &parent,
                                "routineDay",
                                json!({"parent":t.id,"day":t.day.iso(),"resolution":{"action":"pending","at":0}}),
                                stamp,
                            )?;
                        }
                        documents::add(&self.root, &mut next, parent, paths, stamp, &mut files)?
                    }
                    Change::Files(parent, paths) => {
                        documents::add(&self.root, &mut next, parent, paths, stamp, &mut files)?
                    }
                    op => planner::apply(&mut next, op, stamp)?,
                };
                let (items, plan) = Self::project(&next)?;
                let ids: HashSet<_> = plan
                    .files
                    .values()
                    .flatten()
                    .map(|f| f.id.as_str())
                    .collect();
                for file in old
                    .files
                    .values()
                    .flatten()
                    .filter(|f| !ids.contains(f.id.as_str()))
                {
                    files
                        .retired
                        .extend(documents::attachment_paths(&self.root, &file.id));
                }
                Reply::Planned(items, plan)
            }
            Command::Toggle(id, done) => {
                let row = live(&mut next, &id)?;
                let task = item(row)?;
                if task.repeated {
                    return Err("重复安排已变化，请重新打开。");
                }
                row["fields"]["done"] = reg(json!(done));
                // A reminder completion can carry both the global flag and
                // an occurrence. Undo must restore the matching reminder too.
                let restore = if !done && task.done && task.minute >= 0 {
                    super::alarms::timestamp(&task).and_then(|due| {
                        let key = format!("{}_{}_{due}", task.id, task.version);
                        next["rows"]
                            .as_array()?
                            .iter()
                            .any(|r| {
                                r["id"] == key
                                    && r["kind"] == "occurrence"
                                    && r["deleted"] == false
                                    && field(r, "resolution")["action"] == "complete"
                            })
                            .then_some((key, due))
                    })
                } else {
                    None
                };
                if let Some((key, due)) = &restore {
                    planner::register(
                        &mut next,
                        key,
                        "occurrence",
                        json!({"parent":id,"due":due,
                        "resolution":{"action":"snooze","at":due}}),
                        stamp,
                    )?;
                }
                if restore.is_some() || !done && task.frequency != planner::Repeat::Once {
                    let (items, plan) = Self::project(&next)?;
                    Reply::Planned(items, plan)
                } else {
                    Reply::Changed(id, done, stamp * 2 + 1)
                }
            }
            Command::RestoreTaskText {
                original,
                original_revision,
                copy,
                copy_revision,
            } => {
                let copy_row = live(&mut next, &copy)?;
                if copy_row["conflictOf"] != original || original == copy {
                    return Err("这份副本已变化，请重新打开。");
                }
                let saved = item(copy_row)?;
                let current = item(live(&mut next, &original)?)?;
                if saved.revision != copy_revision || current.revision != original_revision {
                    return Err("待办已更新，请重新核对两个版本。");
                }
                // Swap text atomically. Attachments and reminders keep their
                // existing parents, and the previous desktop text is recoverable.
                for (id, body) in [(&original, &saved.text), (&copy, &current.text)] {
                    let row = live(&mut next, id)?;
                    let (title, text) = content(body)?;
                    row["fields"]["content"] = reg(json!(text));
                    row["fields"]["title"] = reg(json!(title));
                    row["fields"]["body"] = reg(json!(""));
                }
                let (items, plan) = Self::project(&next)?;
                Reply::Planned(items, plan)
            }
            Command::Update(id, d, base) => {
                let (title, text) = content(&d.title)?;
                let Ok(row) = live(&mut next, &id) else {
                    return Ok(Reply::EditConflict(None));
                };
                let current = item(row)?;
                let prior = base.text.trim().replace("\r\n", "\n");
                let latest = current.text.trim().replace("\r\n", "\n");
                let body_changed = text != prior && text != latest;
                let schedule_changed = (base.day.iso() != d.day || base.minute != d.minute)
                    && (current.day.iso() != d.day || current.minute != d.minute);
                // Compare values, not the maximum clock of unrelated fields.
                // A phone edit to the other field can be kept verbatim.
                let conflict_text = body_changed && prior != latest;
                let conflict_time = schedule_changed
                    && (current.version != base.schedule
                        || current.day != base.day
                        || current.minute != base.minute
                        || current.done != base.done);
                if current.repeated || conflict_text || conflict_time {
                    return Ok(Reply::EditConflict(Some(
                        super::editing::Conflict::between(
                            &d,
                            &current,
                            conflict_text,
                            conflict_time,
                        ),
                    )));
                }
                if !body_changed && !schedule_changed {
                    return Ok(Reply::Updated(current));
                }
                if body_changed {
                    row["fields"]["content"] = reg(json!(text));
                    row["fields"]["title"] = reg(json!(title));
                    row["fields"]["body"] = reg(json!(""));
                }
                if schedule_changed {
                    if !Day::parse(&d.day)
                        .is_some_and(|day| (2000..=2099).contains(&day.year) && day.iso() == d.day)
                    {
                        return Err("日期无效。");
                    }
                    row["fields"]["done"] = reg(json!(false));
                    row["fields"]["schedule"] =
                        reg(json!({"day":d.day,"minute":d.minute,"repeat":"once","zone":zone()?}));
                }
                Reply::Updated(item(row)?)
            }
            Command::Delete(id, revision, files_seen) => {
                let plan = Plan::read(&next)?;
                let attached = plan.files.get(&id).map(Vec::as_slice).unwrap_or_default();
                let row = live(&mut next, &id)?;
                if item(row)?.revision != revision
                    || attached.len() != files_seen.len()
                    || !attached.iter().zip(&files_seen).all(|(a, b)| a.matches(b))
                {
                    return Err("待办或附件已变化，请重新确认删除。");
                }
                *row = json!({"id":id,"kind":"item","deleted":true,"fields":{}});
                for file in next["rows"].as_array_mut().ok_or(INVALID)? {
                    if file["kind"] == "attachment"
                        && file["deleted"] == false
                        && field(file, "parent") == id.as_str()
                    {
                        let key = file["id"].as_str().ok_or(INVALID)?;
                        files
                            .retired
                            .extend(documents::attachment_paths(&self.root, key));
                        *file = json!({"id":key,"kind":"attachment","deleted":true,"fields":{}});
                    }
                }
                Reply::Deleted(id)
            }
            Command::Add(d, paste) => {
                if !Day::parse(&d.day)
                    .is_some_and(|day| (2000..=2099).contains(&day.year) && day.iso() == d.day)
                {
                    return Err("日期无效。");
                }
                let (title, text) = content(&d.title)?;
                let created = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_err(|_| WRITE)?
                    .as_millis() as u64;
                let schedule =
                    json!({"day":d.day,"minute":d.minute,"repeat":"once","zone":zone()?});
                let mut row = json!({"kind":"item","id":draft::id().ok_or(WRITE)?,"deleted":false,"fields":{
                    "title":reg(json!(title)),"body":reg(json!("")),"content":reg(json!(text)),
                    "created":reg(json!(created)),"type":reg(json!("task")),"done":reg(json!(false)),"schedule":reg(schedule)
                }});
                if !d.labels.is_empty() {
                    let labels = next["labelCatalog"].as_array_mut().ok_or(INVALID)?;
                    for label in &d.labels {
                        if !labels.iter().any(|l| l == label) {
                            labels.push(json!(label));
                        }
                    }
                    row["details"]["labels"] = reg(json!(d.labels));
                }
                if !d.person.is_empty() {
                    row["details"]["relatedPerson"] = reg(json!(d.person))
                }
                let mut saved = item(&row)?;
                let rows = next["rows"].as_array_mut().ok_or(INVALID)?;
                let composer = !attachments.is_empty();
                if let Some(image) = paste {
                    attachments.push(image.into());
                }
                if rows.len() + attachments.len() >= 20000 {
                    return Err("待办记录已达容量上限。");
                }
                if composer
                    && (attachments.len() > photos::DRAFT_ITEMS
                        || attachments
                            .iter()
                            .map(|part| part.bytes.len())
                            .sum::<usize>()
                            > photos::DRAFT_BYTES)
                {
                    return Err(photos::DRAFT_LIMIT);
                }
                rows.push(row);
                if !attachments.is_empty() {
                    let mut used = rows
                        .iter()
                        .filter(|r| r["kind"] == "attachment" && r["deleted"] == false)
                        .filter_map(|r| field(r, "size").as_u64())
                        .sum::<u64>();
                    for (index, part) in attachments.iter().enumerate() {
                        let file = &part.meta;
                        used = used.saturating_add(file.size as u64);
                        if used > 5u64 << 30 {
                            return Err("待办附件空间不足。");
                        }
                        if file.id.len() != 32
                            || !file.id.bytes().all(|b| b.is_ascii_hexdigit())
                            || file.size != part.bytes.len()
                            || !documents::leaf(&part.name)
                            || rows.iter().any(|r| r["id"] == file.id)
                        {
                            return Err(INVALID);
                        }
                        rows.push(
                            json!({"id":file.id,"kind":"attachment","deleted":false,"fields":{
                            "parent":reg(json!(saved.id)),"name":reg(json!(part.name)),
                            "size":reg(json!(file.size)),"sha":reg(json!(file.sha)),
                            "created":reg(json!(created+index as u64))}}),
                        );
                        if saved.image.is_none() && part.thumb.is_some() {
                            saved.image = Some(file.clone());
                        }
                    }
                }
                if edit_copy {
                    Reply::SavedEditCopy(saved)
                } else if composer {
                    Reply::SavedFiles(saved, Self::project(&next)?.1)
                } else {
                    Reply::Saved(saved)
                }
            }
            Command::Wire(_)
            | Command::Start(_)
            | Command::WatchPhones(_)
            | Command::Link { .. }
            | Command::Revoke
            | Command::Library(_)
            | Command::Photo(_)
            | Command::PanelPictures(_)
            | Command::Deck(_)
            | Command::Shot(_)
            | Command::Quick(_)
            | Command::Applications(_)
            | Command::Refresh
            | Command::Preference(_)
            | Command::Theme(_) => unreachable!(),
        };
        let mut bytes = serde_json::to_vec(&next).map_err(|_| WRITE)?;
        if bytes.len() > LIMIT {
            return Err("待办资料已达容量上限。");
        }
        let sealed = protect(&mut bytes, true).map_err(|_| WRITE)?;
        if !attachments.is_empty() {
            documents::safe_dir(&self.root.join("todo/files"))?;
            for part in attachments {
                let (_, digest) = documents::copy_stream(
                    part.bytes.as_slice(),
                    part.meta.size as u64,
                    &part.meta.path(&self.root),
                    photos::MAX as u64,
                    &mut files,
                )?;
                if !digest.eq_ignore_ascii_case(&part.meta.sha) {
                    return Err(WRITE);
                }
            }
        }
        // The same transaction removes only blobs created by this attempt
        // when any write or the final encrypted state replacement fails.
        atomic(&self.root.join("todo/state.bin"), &sealed).map_err(|_| WRITE)?;
        files.commit();
        self.state = next;
        Ok(reply)
    }
}

// One serialized profile writer. No idle wakeups or pointers posted to an HWND.
#[cfg(test)]
#[test]
fn pasted_images_survive_partial_save_and_only_the_new_blobs_roll_back() {
    let root = std::env::temp_dir().join(format!("mori-paste-tx-{}", draft::id().unwrap()));
    {
        let mut db = Profile::open(root.clone()).unwrap().0;
        let today = draft::clock("").unwrap().0;
        let task = draft::Draft {
            title: "核对两张截图".into(),
            day: today.iso(),
            minute: -1,
            ..Default::default()
        };
        let prepare = || {
            let mut dib = vec![0u8; 40 + 4 * 32 * 24];
            for (at, n) in [(0, 40u32), (4, 32), (8, 24), (12, 0x200001)] {
                dib[at..at + 4].copy_from_slice(&n.to_le_bytes())
            }
            for p in dib[40..].chunks_exact_mut(4) {
                p.copy_from_slice(&[212, 144, 57, 0])
            }
            let photos::Event::Prepared(Ok(mut files)) =
                photos::process(&root, photos::Job::Prepare(photos::Raw::Dib(dib)))
            else {
                panic!("fixture decode")
            };
            files.remove(0)
        };
        let Reply::Saved(existing) = db.apply(Command::Add(task.clone(), None)).unwrap() else {
            panic!()
        };
        let target = planner::Target {
            id: existing.id.clone(),
            day: today,
            version: existing.version,
        };
        db.apply(Command::Plan(Change::Time(
            target,
            840,
            planner::Repeat::Daily,
        )))
        .unwrap();
        let files = vec![prepare(), prepare()];
        let first = files[0].meta.path(&root);
        let collision = files[1].meta.path(&root);
        fs::create_dir_all(root.join("todo/files")).unwrap();
        fs::write(&collision, b"existing").unwrap();
        let cmd = || Command::AddFiles(task.clone(), files.clone());
        assert!(db.apply(cmd()).is_err());
        assert!(!first.exists());
        assert_eq!(fs::read(&collision).unwrap(), b"existing");
        assert_eq!(files[0].bytes.as_slice(), files[1].bytes.as_slice());
        fs::remove_file(collision).unwrap();
        let Reply::SavedFiles(row, plan) = db.apply(cmd()).unwrap() else {
            panic!("staged save")
        };
        assert_eq!(row.text, task.title);
        assert_eq!(plan.files[&row.id].len(), 2);
        assert_eq!(plan.project(today.add(1))[0].id, existing.id);
        for (file, expected) in plan.files[&row.id].iter().zip(&files) {
            assert_eq!(file.id, expected.meta.id);
            assert_eq!(
                fs::read(expected.meta.path(&root)).unwrap().as_slice(),
                expected.bytes.as_slice()
            );
        }
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn undoing_an_alarm_completion_restores_only_its_original_occurrence() {
    let root = std::env::temp_dir().join(format!("mori-reopen-{}", draft::id().unwrap()));
    {
        let mut db = Profile::open(root.clone()).unwrap().0;
        let day = draft::clock("").unwrap().0.add(-1);
        let Reply::Saved(row) = db
            .apply(Command::Add(
                Draft {
                    title: "提交申请".into(),
                    day: day.iso(),
                    minute: 720,
                    ..Default::default()
                },
                None,
            ))
            .unwrap()
        else {
            panic!()
        };
        let due = super::alarms::timestamp(&row).unwrap();
        let target = planner::Target {
            id: row.id.clone(),
            version: row.version.clone(),
            day,
        };
        db.apply(Command::Plan(Change::Resolve(
            target,
            "complete",
            due,
            planner::now(),
            Some(due),
        )))
        .unwrap();
        let Reply::Planned(rows, plan) = db.apply(Command::Toggle(row.id.clone(), false)).unwrap()
        else {
            panic!()
        };
        assert!(!rows[0].done);
        assert_eq!(
            plan.reminder_at(&row.id, &row.version, day, false, due),
            Some(due)
        );
        Profile::validate_import(&db.state).unwrap();
    }
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn simultaneous_task_changes_merge_only_untouched_fields() {
    use super::editing::Original;
    let root = std::env::temp_dir().join(format!("mori-simultaneous-{}", draft::id().unwrap()));
    {
        let mut db = Profile::open(root.clone()).unwrap().0;
        let date = draft::clock("").unwrap().0;
        let task = |title: &str, minute| Draft {
            title: title.to_owned(),
            day: date.iso(),
            minute,
            ..Default::default()
        };
        let Reply::Saved(first) = db.apply(Command::Add(task("项目材料", 540), None)).unwrap()
        else {
            panic!()
        };
        let base = Arc::new(Original::read(&first));
        let edit =
            |title, at, old: Arc<Original>| Command::Update(first.id.clone(), task(title, at), old);
        db.apply(edit("项目材料", 720, base.clone())).unwrap();
        let Reply::Updated(both) = db.apply(edit("项目材料 v2", 540, base.clone())).unwrap()
        else {
            panic!()
        };
        assert_eq!((both.text.as_str(), both.minute), ("项目材料 v2", 720));
        let before = db.state.clone();
        let Reply::EditConflict(Some(text)) =
            db.apply(edit("本机新内容", 540, base.clone())).unwrap()
        else {
            panic!()
        };
        assert_eq!(
            (text.local.as_str(), text.synced.as_str()),
            ("本机新内容", "项目材料 v2")
        );
        let Reply::EditConflict(Some(time)) = db.apply(edit("项目材料", 840, base)).unwrap()
        else {
            panic!()
        };
        assert_eq!(
            (time.local.as_str(), time.synced.as_str()),
            ("14:00", "12:00")
        );
        assert_eq!(db.state, before);
        let base = Arc::new(Original::read(&both));
        db.apply(Command::Toggle(first.id.clone(), true)).unwrap();
        let Reply::Updated(done) = db
            .apply(edit("改标题保留完成状态", 720, base.clone()))
            .unwrap()
        else {
            panic!()
        };
        assert!(done.done);
        db.apply(Command::Delete(done.id.clone(), done.revision, vec![]))
            .unwrap();
        assert!(matches!(
            db.apply(edit("离线新内容", 720, base)),
            Ok(Reply::EditConflict(None))
        ));
        let Reply::SavedEditCopy(copy) = db
            .apply(Command::AddEditCopy(task("离线新内容", 720)))
            .unwrap()
        else {
            panic!()
        };
        assert_ne!(copy.id, first.id);
        drop(db);
        let state = Profile::open(root.clone()).unwrap().1;
        assert_eq!(state.items.len(), 1);
        assert_eq!(state.items[0].text, "离线新内容");
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn changed_attachments_block_stale_task_delete() {
    let root = std::env::temp_dir().join(format!("mori-delete-{}", draft::id().unwrap()));
    {
        let (mut db, _) = Profile::open(root.clone()).unwrap();
        let draft = Draft {
            day: "2026-12-24".into(),
            minute: -1,
            title: "确认交接".into(),
            ..Default::default()
        };
        let Reply::Saved(row) = db.apply(Command::Add(draft, None)).unwrap() else {
            panic!()
        };
        let original = root.join("test.txt");
        fs::write(&original, b"new").unwrap();
        db.apply(Command::Plan(Change::Files(
            row.id.clone(),
            vec![original.clone()],
        )))
        .unwrap();
        let before = fs::read(root.join("todo/state.bin")).unwrap();
        assert!(db
            .apply(Command::Delete(row.id.clone(), row.revision, vec![]))
            .is_err());
        assert_eq!(before, fs::read(root.join("todo/state.bin")).unwrap());
        let files = Plan::read(&db.state)
            .unwrap()
            .files
            .remove(&row.id)
            .unwrap();
        let [blob, _] = documents::attachment_paths(&root, &files[0].id);
        assert_eq!(fs::read(&blob).unwrap(), b"new");
        db.apply(Command::Delete(row.id, row.revision, files))
            .unwrap();
        assert!(!blob.exists());
        assert_eq!(fs::read(&original).unwrap(), b"new");
    }
    fs::remove_dir_all(root).unwrap();
}

pub(super) struct Worker {
    tx: Option<Arc<mpsc::SyncSender<Command>>>,
    rx: mpsc::Receiver<Result<Reply>>,
    handle: Option<thread::JoinHandle<()>>,
}
impl Worker {
    pub fn start(hwnd: usize, root: PathBuf) -> io::Result<Self> {
        let (tx, requests) = mpsc::sync_channel(12);
        let tx = Arc::new(tx);
        let port = Arc::downgrade(&tx);
        let revs: link::Revs = Default::default();
        let (replies, rx) = mpsc::channel();
        let handle = thread::Builder::new()
            .name("mori-profile".into())
            .spawn(move || {
                let send = |v| {
                    if replies.send(v).is_ok() {
                        unsafe {
                            PostMessageW(hwnd as _, super::READY, 0, 0);
                        }
                    }
                };
                let mut quick = super::quick::Catalog::default();
                let mut profile = match Profile::open(root) {
                    Ok((profile, snapshot)) => {
                        let warm = snapshot.run.input.shortcut != super::settings::Shortcut::None;
                        send(Ok(Reply::Loaded(snapshot)));
                        if warm {
                            quick.scan(port.clone());
                        }
                        profile
                    }
                    Err(e) => {
                        send(Err(e));
                        return;
                    }
                };
                let mut catalog = super::library::Library::new(profile.base.clone());
                let mut listeners = link::Listeners::default();
                while let Ok(cmd) = requests.recv() {
                    if let Command::PanelPictures(tx) = cmd {
                        let _ = tx.send(super::settings::wallpaper::Shelf::read(&profile.base));
                        continue;
                    }
                    if let Command::Deck(mut req) = cmd {
                        // A slow removable volume must not block the workspace,
                        // the recent list, or the file dialog's input queue.
                        if req.method == "pickerPlaces"
                            && !req.task
                            && req.places.is_some()
                            && req.device == profile.book.current
                            && req.live()
                        {
                            let base = profile.base.clone();
                            let request = req.clone();
                            let out = replies.clone();
                            if thread::Builder::new()
                                .name("mori-picker".into())
                                .spawn(move || {
                                    let answer = request.run_places(&base);
                                    if out.send(Ok(Reply::Deck(Box::new(answer)))).is_ok() {
                                        unsafe {
                                            PostMessageW(hwnd as _, super::READY, 0, 0);
                                        }
                                    }
                                })
                                .is_ok()
                            {
                                continue;
                            }
                        }
                        if !req.task
                            && req.method == "recentList"
                            && req.catalog.get().is_none()
                            && req.device == profile.book.current
                            && req.live()
                        {
                            let work = req.clone();
                            let destination = port.clone();
                            let inbox = profile.transfers.clone();
                            let base = profile.base.clone();
                            if thread::Builder::new()
                                .name("mori-shelf-recent".into())
                                .spawn(move || {
                                    // A temporarily busy transfer index is not an
                                    // empty inbox. Display the other sources while
                                    // keeping the update eligible for a limited retry.
                                    let receipts = inbox.received();
                                    let partial = receipts.is_err();
                                    let result = work
                                        .gather(&base, receipts.unwrap_or_default())
                                        .map(|mut rows| {
                                            rows.inbox_pending = partial;
                                            rows
                                        });
                                    let _ = work.catalog.set(result);
                                    if let Some(tx) = destination.upgrade() {
                                        let _ = tx.send(Command::Deck(work));
                                    }
                                })
                                .is_ok()
                            {
                                continue;
                            }
                        }
                        if !req.task
                            && matches!(
                                req.method.as_str(),
                                "processFiles" | "importItem" | "restoreItem"
                            )
                            && req.prepared.is_none()
                            && req.device == profile.book.current
                            && req.live()
                        {
                            let mut work = req.clone();
                            let destination = port.clone();
                            let root = profile.transfers.shelf_base.clone();
                            if thread::Builder::new()
                                .name("mori-shelf-tools".into())
                                .spawn(move || {
                                    // Keep malformed imported documents from stranding a pending UI job.
                                    let prepared = std::panic::catch_unwind(
                                        std::panic::AssertUnwindSafe(|| work.prepare_files(&root)),
                                    )
                                    .unwrap_or(Err("文件无法处理，请检查格式是否正确。"));
                                    work.drop_data = None;
                                    work.prepared = Some(prepared.map(Arc::new));
                                    if let Some(tx) = destination.upgrade() {
                                        let _ = tx.send(Command::Deck(work));
                                    }
                                })
                                .is_ok()
                            {
                                continue;
                            }
                            req.prepared = Some(Err("无法开始文件处理，请重试。"));
                        }
                        let result = req.run(&mut profile);
                        if result.projection.is_some() {
                            revs[0].fetch_add(1, Ordering::Release);
                        }
                        send(Ok(Reply::Deck(Box::new(result))));
                        continue;
                    }
                    if let Command::Shot(req) = cmd {
                        send(Ok(Reply::Shot(super::history::request(&profile.base, req))));
                        continue;
                    }
                    if let Command::Applications(result) = cmd {
                        if let Some(call) = quick.complete(result) {
                            quick.handle(
                                call,
                                &profile.base,
                                &profile.root,
                                &profile.book.current,
                                &mut catalog,
                            );
                        }
                        continue;
                    }
                    if let Command::Quick(call) = cmd {
                        if quick.needs_index(&call, &profile.book.current) {
                            quick.refresh(
                                *call,
                                port.clone(),
                                &profile.base,
                                &profile.root,
                                &mut catalog,
                            );
                            continue;
                        }
                        let request = call.method();
                        if request == "launcher.workspace" && call.scope() == "todo" {
                            call.tasks(&profile.book.current, || {
                                Profile::project(&profile.state).map(|(items, plan)| {
                                    (
                                        items,
                                        plan,
                                        profile.state["clock"].as_u64().unwrap_or_default(),
                                    )
                                })
                            });
                        } else {
                            quick.handle(
                                *call,
                                &profile.base,
                                &profile.root,
                                &profile.book.current,
                                &mut catalog,
                            )
                        }
                        continue;
                    }
                    if let Command::Device(edit) = cmd {
                        let result = profile.device(edit);
                        if matches!(result, Ok(Reply::DeviceChanged { .. })) {
                            for rev in revs.iter() {
                                rev.fetch_add(1, Ordering::Release);
                            }
                        }
                        send(result);
                    } else if let Command::Wire(call) = cmd {
                        if let Some(reply) = profile.rpc(&mut catalog, *call) {
                            let index = usize::from(matches!(&reply, Reply::PeerHistory(_)));
                            if !matches!(&reply, Reply::PeerBlob(_)) {
                                revs[index].fetch_add(1, Ordering::Release);
                            }
                            send(Ok(reply));
                        }
                    } else if let Command::WatchPhones(epoch) = cmd {
                        // Presence and explicit selection requests only. Standby
                        // has no data gate. Never wake a paused or unapproved phone.
                        let mut idle = Vec::new();
                        for id in profile.book.standby_ids() {
                            let mut book = profile.book.clone();
                            book.current = id.clone();
                            let Ok(endpoint) = book.connection_root(&profile.base) else {
                                continue;
                            };
                            if link::enabled(&endpoint) {
                                if let Ok(watch) = link::Server::restore(
                                    &mut listeners,
                                    &endpoint,
                                    port.clone(),
                                    revs.clone(),
                                    hwnd,
                                ) {
                                    idle.push((id, watch));
                                }
                            }
                        }
                        send(Ok(Reply::Watching(epoch, idle)));
                    } else if let Command::Link {
                        device,
                        epoch,
                        choice,
                    } = cmd
                    {
                        let result = (|| {
                            if profile.book.current != device || profile.book.idle {
                                return Err("设备已切换。");
                            }
                            if let Some(on) = choice {
                                if on && profile.book.requires_consent() {
                                    let mut granted = profile.book.clone();
                                    granted.grant();
                                    granted.save(&profile.base)?;
                                    profile.book = granted;
                                }
                                if !on {
                                    if link::set_enabled(&profile.connection_root, false).is_err() {
                                        // Fail closed even after switching away and back. The
                                        // registry can still be writable when the marker is locked.
                                        profile.book.require_consent();
                                        profile.book.save(&profile.base).map_err(|_| {
                                            "暂停未能保存，重启后可能重连。请检查磁盘空间和权限。"
                                        })?;
                                    }
                                    return Ok(None);
                                }
                                link::set_enabled(&profile.connection_root, true)?;
                            }
                            if profile.book.requires_consent() {
                                return Ok(None);
                            }
                            link::Server::restore(
                                &mut listeners,
                                &profile.connection_root,
                                port.clone(),
                                revs.clone(),
                                hwnd,
                            )
                            .map(Some)
                        })();
                        send(Ok(Reply::Link {
                            device,
                            epoch,
                            needs_consent: profile.book.requires_consent(),
                            result,
                        }));
                    } else if let Command::Start(ip) = cmd {
                        if profile.book.idle {
                            send(Err("请先选择手机。"));
                            continue;
                        }
                        // Start is only initiated after a new pairing was explicitly
                        // approved. Never reuse a legacy credential for that flow.
                        if profile.book.requires_consent() {
                            if profile.connection_root.join("companion.bin").exists() {
                                send(Err("请先确认这台手机的同步权限。"));
                                continue;
                            }
                            let mut granted = profile.book.clone();
                            granted.grant();
                            if let Err(e) = granted.save(&profile.base) {
                                send(Err(e));
                                continue;
                            }
                            profile.book = granted;
                        }
                        match profile.connection_root.join("companion.bin").try_exists() {
                            Err(_) => {
                                send(Err(WRITE));
                                continue;
                            }
                            Ok(false) => {
                                if let Err(e) = profile.transfers.detach_recipient() {
                                    send(Err(e));
                                    continue;
                                }
                            }
                            Ok(true) => {}
                        }
                        let result = link::Server::start(
                            &mut listeners,
                            &profile.connection_root,
                            ip,
                            port.clone(),
                            revs.clone(),
                            hwnd,
                            profile.transfers.clone(),
                        )
                        .map(Reply::Started);
                        if result.is_ok() && profile.book.current.is_empty() {
                            profile.book.home_paired = true;
                        }
                        send(result);
                    } else if matches!(cmd, Command::Revoke) {
                        let file = profile.connection_root.join("companion.bin");
                        send(
                            if file
                                .try_exists()
                                .is_ok_and(|exists| !exists || fs::remove_file(&file).is_ok())
                            {
                                // Revoke first even if storage is full. Authorizing a future
                                // phone is blocked until the queue is durably detached.
                                let _ = profile.transfers.detach_recipient();
                                if profile.book.current.is_empty() {
                                    profile.book.home_paired = false;
                                }
                                Ok(Reply::Revoked)
                            } else {
                                Err(WRITE)
                            },
                        );
                    } else if let Command::Library(req) = cmd {
                        let dirty = req.page == super::Page::Clipboard
                            && !matches!(
                                req.op,
                                super::library::Op::Open
                                    | super::library::Op::Reveal(..)
                                    | super::library::Op::CopyPrivate(..)
                                    | super::library::Op::Pin(..)
                                    | super::library::Op::Collect(..)
                            );
                        let reply = catalog.execute(&profile.root, req);
                        if dirty && reply.result.is_ok() {
                            revs[1].fetch_add(1, Ordering::Release);
                        }
                        if reply.token != 0 {
                            send(Ok(Reply::Library(reply)));
                        }
                    } else {
                        let result = profile.apply(cmd);
                        if matches!(
                            result,
                            Ok(Reply::SavedFiles(..)
                                | Reply::Saved(_)
                                | Reply::SavedEditCopy(_)
                                | Reply::Updated(_)
                                | Reply::Changed(..)
                                | Reply::Deleted(_)
                                | Reply::Planned(..))
                        ) {
                            revs[0].fetch_add(1, Ordering::Release);
                        }
                        send(result);
                    }
                }
            })?;
        Ok(Self {
            tx: Some(tx),
            rx,
            handle: Some(handle),
        })
    }
    pub fn send(&self, c: Command) -> bool {
        self.tx.as_ref().is_some_and(|tx| tx.try_send(c).is_ok())
    }
    pub fn receive(&self) -> Option<Result<Reply>> {
        self.rx.try_recv().ok()
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(t) = self.handle.take() {
            let _ = t.join();
        }
    }
}
pub(super) fn field<'a>(row: &'a Value, key: &str) -> &'a Value {
    &row["fields"][key]["value"]
}
