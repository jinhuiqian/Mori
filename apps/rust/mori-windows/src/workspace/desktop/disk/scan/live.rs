//! A transient, non-elevated directory subscription. The reader owns its
//! OVERLAPPED request through cancellation. Only a bounded set of confirmed
//! metadata changes reaches the UI; no file content is read or saved.
use super::super::{Policy, LIVE};
use super::*;
use std::{
    collections::HashSet,
    os::windows::io::{FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
    sync::{mpsc, Arc},
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::{Threading::*, IO::*},
    UI::WindowsAndMessaging::PostMessageW,
};

const MAX_CHANGES: usize = 2048;
const STALLED: &str = "磁盘内容有较多变化，可重新扫描更新全部结果。";
fn event() -> Option<OwnedHandle> {
    let h = unsafe { CreateEventW(null(), 1, 0, null()) };
    if h.is_null() {
        return None;
    }
    Some(unsafe { OwnedHandle::from_raw_handle(h) })
}
#[derive(Default)]
struct Pending {
    paths: HashSet<PathBuf>,
    renamed: Vec<(PathBuf, PathBuf)>,
    old: Option<PathBuf>,
    overflow: bool,
}
impl Pending {
    fn empty(&self) -> bool {
        self.paths.is_empty() && self.renamed.is_empty() && self.old.is_none() && !self.overflow
    }
    fn parse(&mut self, root: &Path, profile: &Path, page: &[u8]) -> Option<()> {
        let mut left = page;
        while !left.is_empty() {
            if self.paths.len() + self.renamed.len() >= MAX_CHANGES {
                return None;
            }
            let read = |at: usize| Some(u32::from_le_bytes(left.get(at..at + 4)?.try_into().ok()?));
            let next = read(0)? as usize;
            let action = read(4)?;
            let len = read(8)? as usize;
            if len == 0 || len % 2 != 0 || next != 0 && (next < 12 + len || next % 4 != 0) {
                return None;
            }
            let units = left
                .get(12..12 + len)?
                .chunks_exact(2)
                .map(|s| u16::from_le_bytes([s[0], s[1]]))
                .collect::<Vec<_>>();
            if units.iter().any(|v| matches!(v, 0 | 58)) {
                return None;
            }
            let path = PathBuf::from(OsString::from_wide(&units));
            if path.is_absolute()
                || path
                    .components()
                    .any(|s| !matches!(s, std::path::Component::Normal(_)))
            {
                return None;
            }
            let path = root.join(path);
            let noisy = path.starts_with(profile)
                || path.components().any(|s| {
                    let label = s.as_os_str();
                    label.eq_ignore_ascii_case("$Recycle.Bin")
                        || label.eq_ignore_ascii_case("System Volume Information")
                });
            if action == FILE_ACTION_RENAMED_NEW_NAME {
                if let Some(old) = self.old.take() {
                    if !noisy && old.parent() == path.parent() {
                        self.renamed.push((old, path.clone()));
                    } else {
                        self.paths.insert(old);
                    }
                }
            } else if let Some(old) = self.old.take() {
                self.paths.insert(old);
            }
            if !noisy {
                if action == FILE_ACTION_RENAMED_OLD_NAME {
                    self.old = Some(path);
                } else {
                    self.paths.insert(path);
                }
            }
            if next == 0 {
                return Some(());
            }
            left = left.get(next..)?;
        }
        None
    }
}

struct Meta {
    path: PathBuf,
    identity: Stamp,
    allocated: u64,
    directory: bool,
    protected: bool,
}
enum Change {
    Gone(PathBuf),
    Write(Meta),
    Rename(PathBuf, Meta),
}
fn inspect(path: &Path, serial: u32) -> Option<Change> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Some(Change::Gone(path.to_owned()))
        }
        Ok(data) if data.file_attributes() & OFFLINE == 0 => {}
        _ => return None,
    }
    if !plain_path(path) {
        return None;
    }
    let file = handle(path, false).ok()?;
    let entry = information(&file).ok()?;
    let attr = entry.dwFileAttributes;
    if serial == 0 || entry.dwVolumeSerialNumber != serial || attr & OFFLINE != 0 {
        return None;
    }
    let dir = attr & FILE_ATTRIBUTE_DIRECTORY != 0;
    let mut sizes: FILE_STANDARD_INFO = unsafe { zeroed() };
    if !dir
        && unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileStandardInfo,
                (&mut sizes as *mut FILE_STANDARD_INFO).cast(),
                size_of::<FILE_STANDARD_INFO>() as u32,
            )
        } == 0
    {
        return None;
    }
    let id = stamp(&entry);
    if id.number == 0
        || !dir
            && (entry.nNumberOfLinks != 1
                || sizes.AllocationSize < 0
                || sizes.EndOfFile != id.size as i64)
    {
        return None;
    }
    Some(Change::Write(Meta {
        path: path.to_owned(),
        identity: id,
        allocated: sizes.AllocationSize as u64,
        directory: dir,
        protected: attr & FILE_ATTRIBUTE_SYSTEM != 0 || !dir && attr & FILE_ATTRIBUTE_READONLY != 0,
    }))
}
pub(in super::super) struct Update {
    volume: Volume,
    changes: Vec<Change>,
    overflow: bool,
}
impl Pending {
    fn finish(mut self, volume: &Volume, policy: &Policy) -> Option<Update> {
        if let Some(old) = self.old.take() {
            self.paths.insert(old);
        }
        let current = Volume::read(volume.path.clone())?;
        if current.serial != volume.serial {
            return None;
        }
        let mut changes = Vec::new();
        for (old, new) in self.renamed.into_iter().take(256) {
            if self.paths.remove(&new) {
                if let Some(Change::Write(item)) = inspect(&new, volume.serial) {
                    changes.push(Change::Rename(old, item));
                } else if let Some(Change::Gone(path)) = inspect(&old, volume.serial) {
                    changes.push(Change::Gone(path));
                }
            }
        }
        let mut visited = 0usize;
        for path in self.paths {
            if policy.blocked(&path) {
                continue;
            }
            if visited >= 96 {
                self.overflow = true;
                break;
            }
            visited += 1;
            if let Some(change) = inspect(&path, volume.serial) {
                changes.push(change);
            }
        }
        (!changes.is_empty() || self.overflow).then_some(Update {
            volume: current,
            changes,
            overflow: self.overflow,
        })
    }
}
pub(in super::super) struct Watch {
    cancel: Arc<OwnedHandle>,
    rx: mpsc::Receiver<Update>,
    #[cfg(test)]
    ready: mpsc::Receiver<()>,
}
impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            SetEvent(self.cancel.as_raw_handle());
        }
    }
}
impl Watch {
    pub(in super::super) fn next(&self) -> Option<Update> {
        self.rx.try_recv().ok()
    }
    pub(in super::super) fn start(
        volume: Volume,
        profile: PathBuf,
        policy: Arc<Policy>,
        owner: usize,
    ) -> Option<Self> {
        if volume.serial == 0 || owner == 0 && !cfg!(test) {
            return None;
        }
        let cancel = Arc::new(event()?);
        let stop = cancel.clone();
        let (tx, rx) = mpsc::sync_channel(4);
        #[cfg(test)]
        let (armed, ready) = mpsc::channel();
        std::thread::Builder::new()
            .name("mori-disk-changes".into())
            .spawn(move || {
                let _ = listen(
                    volume,
                    profile,
                    policy,
                    owner,
                    stop,
                    tx,
                    #[cfg(test)]
                    armed,
                );
            })
            .ok()?;
        Some(Self {
            cancel,
            rx,
            #[cfg(test)]
            ready,
        })
    }
}
// Both the backing memory and OVERLAPPED must outlive cancellation,
// including an early return while publishing a previous update.
struct Request {
    dir: File,
    buffer: Vec<u32>,
    op: Box<OVERLAPPED>,
    busy: bool,
}
impl Drop for Request {
    fn drop(&mut self) {
        if self.busy {
            let mut count = 0;
            unsafe {
                let h = self.dir.as_raw_handle();
                CancelIoEx(h, &*self.op);
                GetOverlappedResult(h, &*self.op, &mut count, 1);
            }
        }
    }
}
fn listen(
    volume: Volume,
    profile: PathBuf,
    policy: Arc<Policy>,
    owner: usize,
    stop: Arc<OwnedHandle>,
    tx: mpsc::SyncSender<Update>,
    #[cfg(test)] armed: mpsc::Sender<()>,
) -> Option<()> {
    if !plain_path(&volume.path) {
        return None;
    }
    let dir = OpenOptions::new()
        .access_mode(FILE_LIST_DIRECTORY)
        .custom_flags(
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OVERLAPPED,
        )
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .open(&volume.path)
        .ok()?;
    let meta = information(&dir).ok()?;
    if meta.dwFileAttributes & OFFLINE != 0 || meta.dwVolumeSerialNumber != volume.serial {
        return None;
    }
    let changed = event()?;
    let events = [stop.as_raw_handle(), changed.as_raw_handle()];
    let mut request = Request {
        dir,
        buffer: vec![0; 16_384],
        op: Box::new(unsafe { zeroed() }),
        busy: false,
    };
    request.op.hEvent = events[1];
    #[cfg(test)]
    let mut armed = Some(armed);
    let mut batch = Pending::default();
    let mut since = Instant::now();
    let mut recent = since;
    let mut overflow = false;
    loop {
        if !request.busy {
            unsafe {
                ResetEvent(events[1]);
                if ReadDirectoryChangesW(
                    request.dir.as_raw_handle(),
                    request.buffer.as_mut_ptr().cast(),
                    65536,
                    1,
                    FILE_NOTIFY_CHANGE_FILE_NAME
                        | FILE_NOTIFY_CHANGE_DIR_NAME
                        | FILE_NOTIFY_CHANGE_SIZE,
                    null_mut(),
                    &mut *request.op,
                    None,
                ) == 0
                {
                    return None;
                }
            }
            request.busy = true;
            #[cfg(test)]
            if let Some(signal) = armed.take() {
                let _ = signal.send(());
            }
        }
        // A busy tree cannot postpone all updates indefinitely.
        let delay = if batch.empty() {
            INFINITE
        } else {
            let due = (recent + Duration::from_millis(280)).min(since + Duration::from_secs(2));
            due.saturating_duration_since(Instant::now())
                .as_millis()
                .min(2000) as u32
        };
        let result = unsafe { WaitForMultipleObjects(2, events.as_ptr(), 0, delay) };
        if result == WAIT_TIMEOUT {
            if let Some(mut update) = std::mem::take(&mut batch).finish(&volume, &policy) {
                update.overflow |= overflow;
                overflow = tx.try_send(update).is_err();
                if owner != 0 && unsafe { WaitForSingleObject(events[0], 0) } != WAIT_OBJECT_0 {
                    unsafe {
                        PostMessageW(owner as _, LIVE, 0, 0);
                    }
                }
            }
            continue;
        }
        let mut count = 0;
        if result != WAIT_OBJECT_0 + 1 {
            return Some(());
        }
        if unsafe { GetOverlappedResult(request.dir.as_raw_handle(), &*request.op, &mut count, 1) }
            == 0
        {
            return None;
        }
        request.busy = false;
        if batch.empty() {
            since = Instant::now();
        }
        if count == 0
            || count > 65_536
            || batch
                .parse(&volume.path, &profile, unsafe {
                    std::slice::from_raw_parts(request.buffer.as_ptr().cast(), count as usize)
                })
                .is_none()
        {
            batch.overflow = true;
        }
        recent = Instant::now();
    }
}

impl Index {
    fn adjust_ancestors(&mut self, mut parent: usize, before: (u64, u64), after: (u64, u64)) {
        loop {
            let p = &mut self.nodes[parent];
            p.size = p.size.saturating_sub(before.0).saturating_add(after.0);
            p.used = p.used.saturating_sub(before.1).saturating_add(after.1);
            // Filesystem changes invalidate any directory-wide deletion
            // decision from the scan. The files themselves are rechecked.
            p.flags |= INCOMPLETE;
            if parent == 0 {
                break;
            }
            parent = p.parent();
        }
    }
    pub(in super::super) fn forget(&mut self, id: usize) {
        let v = &self.nodes[id];
        if id == 0 || v.removed() {
            return;
        }
        self.adjust_ancestors(v.parent(), (v.size, v.used), (0, 0));
        let mut targets = vec![id];
        while let Some(i) = targets.pop() {
            targets.extend(self.children(i));
            let n = &mut self.nodes[i];
            n.flags |= REMOVED | PROTECTED | INCOMPLETE;
            n.size = 0;
            n.used = 0;
            n.number = 0;
        }
    }
    fn put_live(&mut self, meta: Meta, old: Option<&Path>) -> bool {
        let existing = self.resolve(&meta.path);
        if let Some(id) = old.and_then(|s| self.resolve(s)).filter(|&i| i != 0) {
            if self.nodes[id].number == meta.identity.number
                && self.nodes[id].dir() == meta.directory
                && existing.is_none()
            {
                let Some(name) = meta.path.file_name() else {
                    return false;
                };
                if !self.reserve_record(name.encode_wide().count(), false) {
                    self.limited = true;
                    return false;
                }
                let offset = self.names.len();
                self.names.extend(name.encode_wide());
                self.nodes[id].offset = offset as u32;
                self.nodes[id].length = (self.names.len() - offset) as u16;
                self.nodes[id].modified = meta.identity.modified;
                self.adjust_ancestors(self.nodes[id].parent(), (0, 0), (0, 0));
                if !meta.directory {
                    self.put_live(meta, None);
                }
                return true;
            }
            if Some(id) != existing {
                self.forget(id);
            }
        }
        if let Some(id) = existing {
            let node = &self.nodes[id];
            if id == 0 || meta.directory || node.dir() || node.flags & SHARED != 0 {
                return false;
            }
            if node.number == meta.identity.number
                && node.modified == meta.identity.modified
                && node.created == meta.identity.created
                && node.size == meta.identity.size
                && node.used == meta.allocated
            {
                return false;
            }
            self.adjust_ancestors(
                node.parent(),
                (node.size, node.used),
                (meta.identity.size, meta.allocated),
            );
            let n = &mut self.nodes[id];
            n.number = meta.identity.number;
            n.created = meta.identity.created;
            n.modified = meta.identity.modified;
            n.size = meta.identity.size;
            n.used = meta.allocated;
            if meta.protected {
                n.flags |= PROTECTED;
            }
            return true;
        }
        if meta.directory
            || meta.allocated < MIB
        {
            return false;
        }
        let Some(parent) = meta.path.parent().and_then(|dir| self.resolve(dir)) else {
            return false;
        };
        if !self.nodes[parent].dir() {
            return false;
        }
        let Some(name) = meta.path.file_name() else {
            return false;
        };
        if !self.reserve_record(name.encode_wide().count(), true) {
            self.limited = true;
            return false;
        }
        let offset = self.names.len();
        self.names.extend(name.encode_wide());
        let id = self.nodes.len();
        self.nodes.push(Node {
            parent: parent as u32,
            branch: if parent == 0 {
                id as u32
            } else {
                self.nodes[parent].branch
            },
            offset: offset as u32,
            length: (self.names.len() - offset) as u16,
            flags: if meta.protected || self.nodes[parent].protected() {
                PROTECTED
            } else {
                0
            },
            first: 0,
            count: 0,
            size: meta.identity.size,
            used: meta.allocated,
            number: meta.identity.number,
            created: meta.identity.created,
            modified: meta.identity.modified,
        });
        self.additions.entry(parent).or_default().push(id);
        self.adjust_ancestors(parent, (0, 0), (meta.identity.size, meta.allocated));
        true
    }
    pub(in super::super) fn apply_live(&mut self, update: Update) -> (bool, Option<&'static str>) {
        if self.volume.path != update.volume.path || self.volume.serial != update.volume.serial {
            return (false, None);
        }
        let mut changed = false;
        for event in update.changes {
            match event {
                Change::Gone(path) => {
                    if let Some(id) = self.resolve(&path).filter(|&id| id != 0) {
                        self.forget(id);
                        changed = true;
                    }
                }
                Change::Write(meta) => changed |= self.put_live(meta, None),
                Change::Rename(old, meta) => changed |= self.put_live(meta, Some(&old)),
            }
        }
        self.volume.free = update.volume.free;
        (changed, update.overflow.then_some(STALLED))
    }
}

#[cfg(test)]
#[test]
fn scoped_updates_keep_ids_and_release_the_directory_on_close() {
    use std::fs;
    let temp =
        std::env::temp_dir().join(format!("mori-live-{}", crate::todo::draft::id().unwrap()));
    let root = temp.join("目录");
    let profile = temp.join("profile");
    fs::create_dir_all(&root).unwrap();
    let before = root.join("报价清单.txt");
    let after = root.join("报价清单二.txt");
    let saved = root.join("成稿.pdf");
    fs::write(&before, b"price").unwrap();
    let volume = Volume::read(root.clone()).unwrap();
    let mut tree = scan(volume.clone(), &Work::new(0)).unwrap();
    let id = tree.resolve(&before).unwrap();
    let policy = Arc::new(Policy::load(&profile).unwrap());
    let watch = Watch::start(volume, profile, policy, 0).unwrap();
    watch
        .ready
        .recv_timeout(Duration::from_secs(3))
        .expect("watch ready");
    fs::rename(&before, &after).unwrap();
    fs::write(&after, b"updated contents").unwrap();
    fs::write(&saved, vec![42; 1_200_000]).unwrap();
    let receive = |tree: &mut Index| {
        let u = watch.rx.recv_timeout(Duration::from_secs(4)).unwrap();
        assert!(tree.apply_live(u).0);
    };
    receive(&mut tree);
    assert_eq!(tree.resolve(&before), None);
    assert_eq!(tree.resolve(&after), Some(id));
    assert_eq!(tree.nodes[id].size, 16);
    let added = tree
        .resolve(&saved)
        .expect("new large file in the existing folder");
    assert_eq!(tree.nodes[0].size, 1_200_016);
    assert!(!tree.nodes[0].complete());
    assert_eq!(tree.children(0).count(), 2);
    fs::remove_file(saved).unwrap();
    receive(&mut tree);
    assert!(tree.nodes[added].removed() && tree.file(added).blocked);
    assert_eq!(tree.nodes[0].size, 16);
    assert_eq!(tree.resolve(&after), Some(id));
    assert_eq!(tree.children(0).count(), 1);
    drop(watch);
    fs::remove_dir_all(temp).unwrap();
}
