//! The authenticated transport and the visible file list share this per-phone
//! journal. A file can only be fetched by its opaque wire ID, never by a path.
pub(super) mod activity;
mod destination;
mod flight;
pub(super) mod handoff;
mod operations;
mod queue;
pub(super) mod storage;
pub(super) use operations::{recycle_verified, GUARD};
pub(super) mod protocol;
mod tiles;
pub(super) use tiles::Cache as ThumbnailCache;
mod view;
pub(super) fn copied_hash(path: &Path, len: u64) -> Result<String> {
    protocol::digest_file(path, len)
}
pub use operations::{Display, Operation};
pub(super) use view::size;
pub use view::{Browser, Button};
pub enum Edit {
    Retry(String, String),
    Forget(String, String),
    Cancel(String, String),
    CancelShown(i64),
    RetryShown(i64),
    RetryVisible(Vec<(String, String)>),
    ClearFinished(Vec<(String, String)>),
}
#[test]
fn new_pair_cannot_receive_old_files_or_late_staging_results() {
    let root = std::env::temp_dir().join(format!("mori-prior-phone-{}", draft::id().unwrap()));
    fs::create_dir(&root).unwrap();
    let file = root.join("keep.txt");
    fs::write(&file, b"private").unwrap();
    let hub = Hub::load(&root).unwrap();
    let epoch = hub.recipient_epoch.load(Ordering::Acquire);
    hub.prepare(&file).unwrap();
    hub.detach_recipient().unwrap();
    assert!(hub.prepare_in(&file, 1, epoch).is_err());
    let again = Hub::load(&root).unwrap();
    let data = again.snapshot().unwrap();
    assert_eq!(data.jobs.len(), 1);
    let item = &data.jobs[0];
    assert!(item.state == State::Cancelled && item.cancel_confirmed);
    assert_eq!(fs::read(&file).unwrap(), b"private");
    assert_eq!(fs::read(again.path(item)).unwrap(), b"private");
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn png_transfer_stages_original_bytes_in_one_phone_journal() {
    let base = std::env::temp_dir().join(format!("mori-shot-send-{}", draft::id().unwrap()));
    fs::create_dir(&base).unwrap();
    let hub = Hub::load(&base).unwrap();
    let mut data = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut data, 2, 1);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()
            .unwrap()
            .write_image_data(&[1, 2, 3, 255, 5, 6, 7, 255])
            .unwrap();
    }
    assert!(hub.prepare_png(b"wrong", 0).is_err());
    hub.prepare_png(&data, 0).unwrap();
    let journal = Hub::load(&base).unwrap();
    let job = journal.data.lock().unwrap().jobs[0].clone();
    assert!(job.state == State::Queued && job.name.ends_with(".png") && !job.inbound);
    assert_eq!(job.size, data.len() as u64);
    assert_eq!(fs::read(journal.path(&job)).unwrap(), data);
    assert_eq!(job.hash, store::digest(&data).unwrap().to_ascii_uppercase());
    journal.cancel(&job.id, &job.wire).unwrap();
    journal.forget(&job.id, &job.wire).unwrap();
    hub.retired.store(true, Ordering::Release);
    assert!(hub.enqueue_png(Arc::new(data)).is_err());
    fs::remove_file(base.join("transfers/index.bin")).unwrap();
    fs::remove_dir(base.join("transfers/Sent")).unwrap();
    fs::remove_dir(base.join("transfers")).unwrap();
    fs::remove_dir(base).unwrap();
}
use super::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Condvar, Mutex,
    },
    time::Duration,
};
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;
pub const CHANGED: u32 = WM_APP + 0x618;
const LIMIT: u64 = 1 << 30;
const IO: &str = "文件操作失败，原文件已保留。";
const INVALID: &str = "文件传输记录无法读取，已保留原文件。";
type Result<T> = std::result::Result<T, &'static str>;
#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq, Eq)]
enum State {
    Preparing,
    Queued,
    Sending,
    Waiting,
    Delivered,
    Incoming,
    Received,
    Interrupted,
    Cancelled,
    Failed,
}
#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq, Eq)]
enum Failure {
    Space,
    Hash,
    Source,
    Access,
    TooLarge,
}
impl Failure {
    fn reported(code: &str) -> Option<Self> {
        Some(match code {
            "file_space" | "storage_full" | "file_no_space" => Self::Space,
            "file_hash" | "file_prefix" => Self::Hash,
            "file_source" | "file_missing" => Self::Source,
            "file_permission" | "file_access" | "file_destination" => Self::Access,
            "file_size" | "file_large" | "file_too_large" => Self::TooLarge,
            _ => return None,
        })
    }
}

// Progress updates do not replace the journal or invalidate a UI selection.
// A transaction gets an independent counter so a failed change cannot leak
// its reset into the last committed view.
#[derive(Default, Debug)]
struct Progress(std::sync::atomic::AtomicU64);
impl Progress {
    fn get(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }
    fn set(&self, value: u64) {
        self.0.store(value, Ordering::Relaxed)
    }
}
impl Clone for Progress {
    fn clone(&self) -> Self {
        Self(self.get().into())
    }
}
impl From<u64> for Progress {
    fn from(value: u64) -> Self {
        Self(value.into())
    }
}
#[derive(Clone, Serialize, Deserialize, Debug)]
struct Job {
    id: String,
    wire: String,
    // Only an explicit retry of a failed transfer can inherit its partial file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    retry_of: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    cancel_confirmed: bool,
    name: String,
    hash: String,
    size: u64,
    at: i64,
    inbound: bool,
    state: State,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    failure: Option<Failure>,
    #[serde(default)]
    camera: bool,
    #[serde(default)]
    target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folder: Option<destination::Folder>,
    #[serde(skip)]
    done: Progress,
    // The active grouping and change detector belong to this process.
    // Never alter the encrypted journal or re-announce old receipts.
    #[serde(skip)]
    batch: u64,
    #[serde(skip)]
    observed: Option<State>,
}
fn id(s: &str) -> bool {
    s.len() == 32
        && s.bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}
fn hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
// Match Android's filename limits without changing the source or cutting a
// surrogate pair, emoji sequence, version suffix or compound extension.
fn transfer_name(label: &str, collision: usize, phone: bool) -> Option<String> {
    use unicode_segmentation::UnicodeSegmentation;
    let mut split = label.rfind('.').unwrap_or(label.len());
    if split > 4
        && label
            .get(split - 4..split)
            .is_some_and(|v| v.eq_ignore_ascii_case(".tar"))
    {
        split -= 4
    }
    if split == 0 || label[split..].encode_utf16().count() > 24 {
        split = label.len()
    }
    let (stem, ext) = label.split_at(split);
    let end = if collision == 0 {
        ext.to_owned()
    } else {
        format!(" ({collision}){ext}")
    };
    let max_bytes = if phone { 255 } else { usize::MAX };
    let fits = |value: &str| value.len() <= max_bytes && value.encode_utf16().count() <= 180;
    let original = format!("{stem}{end}");
    if fits(&original) {
        return name(&original).then_some(original);
    }
    let mut tail = stem.len();
    for (i, _) in stem.grapheme_indices(true).rev().take(12) {
        if i == 0
            || stem.len() - i > (max_bytes - end.len() - 3) / 3
            || stem[i..].encode_utf16().count() > (179 - end.encode_utf16().count()) / 3
        {
            break;
        }
        tail = i;
    }
    let suffix = format!("…{}{end}", &stem[tail..]);
    let mut bytes = suffix.len();
    let mut units = suffix.encode_utf16().count();
    let mut prefix = 0;
    for g in stem[..tail].graphemes(true) {
        bytes += g.len();
        units += g.encode_utf16().count();
        if bytes > max_bytes || units > 180 {
            break;
        }
        prefix += g.len();
    }
    let result = format!("{}{suffix}", &stem[..prefix]);
    (fits(&result) && name(&result)).then_some(result)
}
pub(super) fn name(s: &str) -> bool {
    if !documents::leaf(s)||s.encode_utf16().count()>180||s.chars().any(|v|matches!(v,'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}')){return false}
    let stem = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$" | "CONIN$" | "CONOUT$"
    ) && !["COM", "LPT"].iter().any(|p| {
        stem.strip_prefix(p)
            .is_some_and(|n| n.chars().count() == 1 && "0123456789¹²³".contains(n))
    })
}
impl Job {
    fn requeue(&mut self, batch: u64) -> Result<()> {
        let next = draft::id().ok_or(IO)?;
        self.retry_of = (self.state == State::Failed).then(|| self.wire.clone());
        self.wire = next;
        self.cancel_confirmed = false;
        self.batch = batch;
        self.failure = None;
        self.done.set(0);
        self.state = State::Queued;
        Ok(())
    }
    fn filename(&self) -> &str {
        // A completed receive may have resolved a collision. The original
        // name still belongs to the wire protocol, not to the saved file.
        if self.inbound && self.state == State::Received && !self.target.is_empty() {
            &self.target
        } else {
            &self.name
        }
    }
    fn attempt(&self) -> u128 {
        u128::from_str_radix(&self.wire, 16).unwrap_or_default()
    }
    fn available(&self) -> bool {
        if self.inbound {
            self.state == State::Received
        } else {
            !self.hash.is_empty() && !matches!(self.state, State::Preparing)
        }
    }
    fn label(&self) -> String {
        match self.state {
            State::Preparing => "正在准备".into(),
            State::Queued => "等待发送".into(),
            State::Incoming if self.done.get() >= self.size => "正在保存".into(),
            State::Sending | State::Incoming => format!(
                "{}  {}%",
                if self.inbound {
                    "接收中"
                } else {
                    "发送中"
                },
                ((self
                    .done
                    .get()
                    .saturating_mul(100)
                    .saturating_add(self.size / 2))
                    / self.size.max(1))
                .min(99)
            ),
            State::Waiting => "等待手机确认".into(),
            State::Delivered => "手机已保存".into(),
            State::Received => if self.camera {
                "拍照直达"
            } else {
                "已接收"
            }
            .into(),
            State::Interrupted => "等待续传".into(),
            State::Cancelled => "已取消".into(),
            State::Failed => if self.inbound {
                "接收失败"
            } else {
                "发送失败"
            }
            .into(),
        }
    }
}
#[derive(Default, Clone)]
struct Journal {
    indicator: activity::Tracker,
    jobs: Vec<Job>,
    version: u64,
}
/// A dialog or crop may outlive the phone to which it was addressed.
#[derive(Clone)]
pub(super) struct Recipient(std::sync::Weak<Hub>, usize);
impl Recipient {
    pub fn matches(&self, app: &App) -> bool {
        app.has_file_recipient()
            && app.transfers.as_ref().is_some_and(|h| {
                self.0.as_ptr() == Arc::as_ptr(h)
                    && h.recipient_epoch.load(Ordering::Acquire) == self.1
            })
    }
}
pub struct Hub {
    root: PathBuf,
    pub(super) shelf_base: PathBuf,
    cache_root: PathBuf,
    last_prune: std::sync::atomic::AtomicI64,
    inbox: Mutex<Result<Option<destination::Folder>>>,
    // Serialize commits without holding the presentation lock over file
    // validation, serialization, DPAPI, or an atomic rename.
    transaction: Mutex<()>,
    flights: Mutex<Vec<Arc<flight::Flight>>>,
    data: Mutex<Arc<Journal>>,
    changed: Condvar,
    hwnd: AtomicUsize,
    preparing: AtomicBool,
    recipient_epoch: AtomicUsize,
    shelf_changed: AtomicBool,
    inbox_generation: AtomicUsize,
    alert: Mutex<Option<&'static str>>,
    pub retired: AtomicBool,
}
impl Hub {
    fn snapshot(&self) -> Result<Arc<Journal>> {
        self.data
            .lock()
            .map(|data| Arc::clone(&data))
            .map_err(|_| INVALID)
    }
    pub(super) fn recipient(self: &Arc<Self>) -> Recipient {
        Recipient(
            Arc::downgrade(self),
            self.recipient_epoch.load(Ordering::Acquire),
        )
    }
    pub fn has_jobs(&self) -> bool {
        self.snapshot().is_ok_and(|v| !v.jobs.is_empty())
    }
    pub fn load(profile: &Path) -> Result<Arc<Self>> {
        Self::for_workspace(profile, profile)
    }
    pub fn for_workspace(profile: &Path, base: &Path) -> Result<Arc<Self>> {
        let root = profile.join("transfers");
        if root.exists() {
            documents::safe_dir(&root)?;
        }
        let mut jobs: Vec<Job> = match store::bounded(&root.join("index.bin"), 16 << 20) {
            Ok(mut data) => {
                serde_json::from_slice(&store::protect(&mut data, false).map_err(|_| INVALID)?)
                    .map_err(|_| INVALID)?
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => vec![],
            _ => return Err(INVALID),
        };
        let mut seen = std::collections::HashSet::new();
        for j in &mut jobs {
            if !id(&j.id)
                || !id(&j.wire)
                || j.retry_of
                    .as_deref()
                    .is_some_and(|key| !id(key) || key == j.wire || j.inbound)
                || !seen.insert(&j.id)
                || !name(&j.name)
                || (!j.target.is_empty() && !name(&j.target))
                || j.size > LIMIT
                || (!j.hash.is_empty() && !hash(&j.hash))
            {
                return Err(INVALID);
            }
            j.state = match j.state {
                State::Sending | State::Waiting => State::Queued,
                State::Incoming => State::Interrupted,
                State::Preparing => State::Failed,
                s => s,
            };
            if j.inbound && j.state == State::Interrupted && !j.target.is_empty() {
                let p = j.inbox(&root).join(&j.target);
                if j.verify_folder().is_ok()
                    && documents::regular(&p)
                    && !root.join(format!("{}.part", j.id)).exists()
                    && protocol::digest_file(&p, j.size).ok().as_ref() == Some(&j.hash)
                {
                    j.state = State::Received
                }
            }
            j.observed = Some(j.state);
        }
        Ok(Arc::new(Self {
            shelf_base: migration::shelf_base(profile).to_path_buf(),
            cache_root: base.join("handoff-cache-v2"),
            last_prune: std::sync::atomic::AtomicI64::new(0),
            inbox: Mutex::new(destination::Folder::read(&root)),
            root,
            transaction: Mutex::new(()),
            flights: Mutex::default(),
            data: Mutex::new(Arc::new(Journal {
                jobs,
                version: 1,
                indicator: Default::default(),
            })),
            changed: Condvar::new(),
            hwnd: AtomicUsize::new(0),
            preparing: AtomicBool::new(false),
            recipient_epoch: AtomicUsize::new(0),
            shelf_changed: AtomicBool::new(false),
            inbox_generation: AtomicUsize::new(0),
            alert: Mutex::new(None),
            retired: AtomicBool::new(false),
        }))
    }
    fn path(&self, j: &Job) -> PathBuf {
        if j.inbound {
            j.inbox(&self.root).join(&j.target)
        } else {
            self.root.join("Sent").join(&j.id).join(&j.name)
        }
    }
    fn part(&self, key: &str) -> PathBuf {
        self.root.join(format!("{key}.part"))
    }
    pub fn attach(&self, hwnd: usize) {
        self.hwnd.store(hwnd, Ordering::Release);
    }
    pub fn take_shelf_change(&self) -> bool {
        self.shelf_changed.swap(false, Ordering::AcqRel)
    }
    pub fn wake(&self) {
        self.changed.notify_all()
    }
    fn redraw(&self) {
        let owner = self.hwnd.load(Ordering::Acquire);
        if owner != 0 && !self.retired.load(Ordering::Acquire) {
            unsafe {
                PostMessageW(owner as _, CHANGED, 0, 0);
            }
        }
    }
    fn warn(&self, s: &'static str) {
        if let Ok(mut e) = self.alert.lock() {
            *e = Some(s)
        }
        self.redraw()
    }
    fn commit<T>(&self, op: impl FnOnce(&mut Vec<Job>) -> Result<T>) -> Result<T> {
        self.commit_checked(None, |jobs, _| op(jobs))
    }
    fn commit_checked<T>(
        &self,
        ticket: Option<i64>,
        op: impl FnOnce(&mut Vec<Job>, Option<usize>) -> Result<T>,
    ) -> Result<T> {
        self.commit_if(ticket, |jobs, active| op(jobs, active).map(|v| (v, true)))
    }
    // An acknowledged duplicate must not rewrite the journal or wake every
    // connected watcher. Check for that race inside the same writer lock.
    fn commit_if<T>(
        &self,
        ticket: Option<i64>,
        op: impl FnOnce(&mut Vec<Job>, Option<usize>) -> Result<(T, bool)>,
    ) -> Result<T> {
        if self.retired.load(Ordering::Acquire) {
            return Err(IO);
        }
        let _writer = self.transaction.lock().map_err(|_| INVALID)?;
        if self.retired.load(Ordering::Acquire) {
            return Err(IO);
        }
        let current = self.snapshot()?;
        let active = ticket.map(|t| current.indicator.slot(t)).transpose()?;
        let mut jobs = current.jobs.clone();
        let (answer, changed) = op(&mut jobs, active)?;
        if !changed {
            return Ok(answer);
        }
        if jobs.len() > 20000 {
            return Err("传输记录已满。");
        }
        documents::safe_dir(&self.root)?;
        let mut bytes = serde_json::to_vec(&jobs).map_err(|_| IO)?;
        let cipher = store::protect(&mut bytes, true).map_err(|_| IO)?;
        if self.retired.load(Ordering::Acquire) {
            return Err(IO);
        }
        store::atomic(&self.root.join("index.bin"), &cipher).map_err(|_| IO)?;
        let mut indicator = current.indicator.clone();
        indicator.refresh(&mut jobs);
        let next = Arc::new(Journal {
            indicator,
            jobs,
            version: current.version.wrapping_add(1).max(1),
        });
        *self.data.lock().map_err(|_| INVALID)? = next.clone();
        self.interrupt_stale(&next.jobs);
        drop(_writer);
        self.wake();
        self.redraw();
        Ok(answer)
    }
    fn change<T>(&self, key: &str, f: impl FnOnce(&mut Job) -> Result<T>) -> Result<T> {
        self.commit(|jobs| f(jobs.iter_mut().find(|j| j.id == key).ok_or(IO)?))
    }
    fn progress(&self, key: &str, wire: &str, phase: State, done: u64) -> Result<()> {
        let _writer = self.transaction.lock().map_err(|_| IO)?;
        let data = self.snapshot()?;
        let row = data
            .jobs
            .iter()
            .find(|j| j.id == key && j.wire == wire && j.state == phase)
            .ok_or(IO)?;
        row.done.set(done);
        drop(_writer);
        self.redraw();
        Ok(())
    }
    // Revoking trust is different from pausing a link. Keep the journal and
    // local copies, but never present an old queue to a newly paired phone.
    pub(super) fn detach_recipient(&self) -> Result<()> {
        self.recipient_epoch.fetch_add(1, Ordering::AcqRel);
        self.commit_if(None, |jobs, _| {
            let mut changed = false;
            for job in jobs.iter_mut().filter(|j| !j.inbound) {
                if matches!(
                    job.state,
                    State::Preparing | State::Queued | State::Sending | State::Waiting
                ) {
                    job.state = State::Cancelled;
                    job.failure = None;
                    changed = true;
                }
                if job.state == State::Cancelled && !job.cancel_confirmed {
                    job.cancel_confirmed = true;
                    changed = true;
                }
            }
            Ok(((), changed))
        })
    }
    #[cfg(test)]
    pub(super) fn prepare(&self, path: &Path) -> Result<()> {
        self.prepare_in(path, 0, self.recipient_epoch.load(Ordering::Acquire))
    }
    fn prepare_in(&self, path: &Path, batch: u64, epoch: usize) -> Result<()> {
        if !documents::regular(path) {
            return Err(IO);
        }
        let label = path
            .file_name()
            .and_then(|s| s.to_str())
            .and_then(|n| transfer_name(n, 0, true))
            .ok_or("文件名不受支持。")?;
        let file = fs::File::open(path).map_err(|_| IO)?;
        let size = file.metadata().map_err(|_| IO)?.len();
        self.stage(&label, size, batch, epoch, file)
    }
    fn prepare_png(&self, png: &[u8], epoch: usize) -> Result<()> {
        if png.len() < 24 || png.len() > 128 << 20 || !png.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Err("图片无法读取。");
        }
        let size = png.len() as u64;
        let label = format!("Mori-{}.png", planner::now());
        self.stage(&label, size, 0, epoch, png)
    }
    fn stage(
        &self,
        label: &str,
        size: u64,
        batch: u64,
        epoch: usize,
        input: impl io::Read,
    ) -> Result<()> {
        if size > LIMIT {
            return Err("单个文件不能超过 1 GiB。");
        }
        let key = draft::id().ok_or(IO)?;
        let job = Job {
            id: key.clone(),
            wire: key.clone(),
            retry_of: None,
            cancel_confirmed: false,
            name: label.into(),
            hash: String::new(),
            size,
            at: planner::now(),
            inbound: false,
            state: State::Preparing,
            batch,
            observed: None,
            failure: None,
            camera: false,
            target: String::new(),
            folder: None,
            done: Progress::default(),
        };
        let dst = self.path(&job);
        self.commit(|v| {
            if self.recipient_epoch.load(Ordering::Acquire) != epoch {
                return Err("接收设备已变化。");
            }
            v.insert(0, job);
            Ok(())
        })?;
        let result = (|| {
            documents::safe_dir(&self.root.join("Sent"))?;
            documents::safe_dir(dst.parent().ok_or(IO)?)?;
            let mut tx = documents::Transaction::default();
            let attempt = self.watch(&key, &key, State::Preparing, None)?;
            let live = || attempt.live() && self.recipient_epoch.load(Ordering::Acquire) == epoch;
            let (size, hash) =
                documents::copy_stream(flight::Checked(input, live), size, &dst, LIMIT, &mut tx)?;
            self.change(&key, |j| {
                if j.state != State::Preparing || !live() {
                    return Err(IO);
                }
                j.hash = hash.to_ascii_uppercase();
                j.size = size;
                j.state = State::Queued;
                Ok(())
            })?;
            tx.commit();
            Ok(())
        })();
        if result.is_err() {
            // A user cancellation must not surface a spurious disk error.
            let cancelled = self.commit_if(None, |rows, _| {
                let Some(j) = rows.iter_mut().find(|j| j.id == key) else {
                    return Ok((true, false));
                };
                if j.state != State::Preparing {
                    return Ok((j.state == State::Cancelled, false));
                }
                j.failure = Some(Failure::Source);
                j.state = State::Failed;
                Ok((false, true))
            });
            if cancelled == Ok(true) {
                if let Some(dir) = dst.parent() {
                    let _ = fs::remove_dir(dir);
                }
                return Ok(());
            }
        }
        result
    }
    pub(in super::super) fn inbox_generation(&self) -> usize {
        self.inbox_generation.load(Ordering::Acquire)
    }
    pub(super) fn received(&self) -> Result<Vec<(String, PathBuf, i64)>> {
        let rows = self
            .snapshot()?
            .jobs
            .iter()
            .filter(|j| j.inbound && j.available())
            .take(80)
            .cloned()
            .collect::<Vec<_>>();
        Ok(rows
            .into_iter()
            .filter_map(|row| {
                let file = self.path(&row);
                (row.verify_folder().is_ok()
                    && documents::regular(&file)
                    && fs::metadata(&file).is_ok_and(|m| m.len() == row.size))
                .then_some((row.id, file, row.at))
            })
            .collect())
    }
    pub fn enqueue(self: &Arc<Self>, paths: Vec<PathBuf>) -> Result<()> {
        if paths.is_empty() || paths.len() > 30 {
            return Err("每次最多发送 30 个文件。");
        }
        let batch = if paths.len() > 1 {
            activity::batch_id()
        } else {
            0
        };
        self.queue(move |hub, epoch| {
            for p in paths {
                if hub.retired.load(Ordering::Acquire)
                    || hub.recipient_epoch.load(Ordering::Acquire) != epoch
                {
                    break;
                }
                if let Err(e) = hub.prepare_in(&p, batch, epoch) {
                    hub.warn(e)
                }
            }
        })
    }
    pub fn enqueue_png(self: &Arc<Self>, png: Arc<Vec<u8>>) -> Result<()> {
        self.queue(move |hub, epoch| {
            if let Err(e) = hub.prepare_png(&png, epoch) {
                hub.warn(e)
            }
        })
    }
    fn queue(self: &Arc<Self>, prepare: impl FnOnce(&Hub, usize) + Send + 'static) -> Result<()> {
        let epoch = self.recipient_epoch.load(Ordering::Acquire);
        if self.retired.load(Ordering::Acquire) {
            return Err(IO);
        }
        if self.preparing.swap(true, Ordering::AcqRel) {
            return Err("上一批文件还在准备。");
        }
        let hub = self.clone();
        if std::thread::Builder::new()
            .name("mori-outgoing-files".into())
            .spawn(move || {
                prepare(&hub, epoch);
                hub.preparing.store(false, Ordering::Release);
                hub.redraw();
            })
            .is_err()
        {
            self.preparing.store(false, Ordering::Release);
            return Err(IO);
        }
        Ok(())
    }
    pub fn edit(&self, op: Edit) -> Result<()> {
        match op {
            Edit::RetryVisible(rows) => self.edit_visible(rows, true),
            Edit::ClearFinished(rows) => self.edit_visible(rows, false),
            Edit::Cancel(k, wire) => self.cancel(&k, &wire),
            Edit::CancelShown(ticket) => self.cancel_shown(ticket),
            Edit::RetryShown(ticket) => self.retry_shown(ticket),
            Edit::Retry(k, wire) => self.retry(&k, &wire),
            Edit::Forget(k, wire) => self.forget(&k, &wire),
        }
    }
    fn cancel(&self, key: &str, expected: &str) -> Result<()> {
        let partial = self.change(key, |j| {
            if j.wire != expected {
                return Err(queue::CHANGED);
            }
            if matches!(j.state, State::Received | State::Delivered)
                || j.state == State::Incoming && !j.cancellable()
            {
                return Err("文件已经保存。");
            }
            if !j.cancellable() && j.state != State::Interrupted {
                return Err(queue::CHANGED);
            }
            let delete = j.inbound && j.state != State::Incoming;
            j.state = State::Cancelled;
            Ok(delete)
        })?;
        if partial {
            let _ = fs::remove_file(self.part(key));
        }
        Ok(())
    }
    fn retry(&self, key: &str, expected: &str) -> Result<()> {
        self.change(key, |j| {
            if j.wire != expected {
                return Err(queue::CHANGED);
            }
            if !matches!(j.state, State::Failed | State::Cancelled | State::Delivered)
                || j.inbound
                || !hash(&j.hash)
                || !documents::regular(&self.path(j))
            {
                return Err(IO);
            }
            j.requeue(0)
        })
    }
    fn forget(&self, key: &str, expected: &str) -> Result<()> {
        let row = self.commit(|jobs| {
            let i = jobs
                .iter()
                .position(|v| {
                    v.id == key
                        && matches!(
                            v.state,
                            State::Received | State::Delivered | State::Cancelled | State::Failed
                        )
                })
                .ok_or(IO)?;
            if jobs[i].wire != expected {
                return Err(queue::CHANGED);
            }
            Ok(jobs.remove(i))
        })?;
        if !row.inbound {
            self.cleanup_sent(std::slice::from_ref(&row));
        }
        Ok(())
    }
}
