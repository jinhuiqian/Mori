//! Explicit storage measurement and cleanup run on the existing profile
//! worker. Every cleanup uses the snapshot displayed before confirmation.
use super::*;
use handoff::CopyRecord;
use std::os::windows::fs::MetadataExt;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_REPARSE_POINT,
};
const ERROR: &str = "无法读取存储大小，请检查收件文件夹后重试。";
const STOPPED: &str = "操作已停止，请刷新存储信息。";
pub(in super::super) struct Snapshot {
    pub totals: [u64; 3],
    pub message: String,
    copies: Vec<CopyRecord>,
    inbox: PathBuf,
}
pub(in super::super) struct Request {
    pub active: Arc<AtomicBool>,
    pub clear: Option<Arc<Snapshot>>,
}
pub(in super::super) struct Report {
    pub active: Arc<AtomicBool>,
    pub result: Result<Snapshot>,
}

// A user-selected inbox can be a shared Downloads folder. Only account for
// this profile's published receipts there. Never enumerate unrelated files.
fn received_in_custom(
    path: &Path,
    folder: &destination::Folder,
    jobs: &[Job],
    valid: &impl Fn() -> bool,
) -> Result<u64> {
    let mut seen = std::collections::HashSet::new();
    let mut total = 0u64;
    for item in jobs.iter().filter(|j| j.inbound && j.available()) {
        if !valid() {
            return Err(STOPPED);
        }
        if !item
            .folder
            .as_ref()
            .is_some_and(|f| f.same_directory(folder))
            || !documents::leaf(&item.target)
        {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(path.join(&item.target)) else {
            continue;
        };
        if meta.is_file()
            && meta.len() == item.size
            && meta.file_attributes() & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_OFFLINE) == 0
            && seen.insert(item.target.to_lowercase())
        {
            total = total.saturating_add(meta.len());
        }
    }
    Ok(total)
}

#[test]
fn shared_custom_inbox_only_counts_matching_receipts() {
    let root = std::env::temp_dir().join(format!("mori-storage-share-{}", draft::id().unwrap()));
    let inbox = root.join("Downloads");
    fs::create_dir_all(&inbox).unwrap();
    let hub = Hub::load(&root).unwrap();
    hub.set_inbox(Some(inbox.clone())).unwrap();
    hub.seed_inbox();
    let folder = hub.destination().unwrap().unwrap();
    let rows = hub.snapshot().unwrap();
    let mut first = rows.jobs[0].clone();
    first.folder = Some(folder.clone());
    let file = inbox.join(&first.target);
    fs::write(&file, vec![7; first.size as usize]).unwrap();
    let foreign = inbox.join("原有的文件.txt");
    fs::write(&foreign, b"unrelated").unwrap();
    let other = inbox.join(&rows.jobs[1].target);
    fs::write(&other, vec![9; rows.jobs[1].size as usize]).unwrap();
    let data = [first.clone(), first.clone(), rows.jobs[1].clone()];
    assert_eq!(
        received_in_custom(&inbox, &folder, &data, &|| true).unwrap(),
        first.size
    );
    fs::write(&file, b"edited").unwrap();
    assert_eq!(
        received_in_custom(&inbox, &folder, &data, &|| true).unwrap(),
        0
    );
    assert!(received_in_custom(&inbox, &folder, &data, &|| false).is_err());
    assert_eq!(fs::read(&foreign).unwrap(), b"unrelated");
    drop(rows);
    drop(hub);
    for p in [file, foreign, other, root.join("transfers/destination.bin")] {
        fs::remove_file(p).unwrap();
    }
    fs::remove_dir(inbox).unwrap();
    // seed_inbox also creates a local spreadsheet for the file menu.
    let seeded = root.join("transfers/Received");
    fs::remove_file(seeded.join("季度报表.xlsx")).unwrap();
    fs::remove_dir(seeded).unwrap();
    fs::remove_dir(root.join("transfers")).unwrap();
    fs::remove_dir(root).unwrap();
}

fn received(path: &Path, valid: &impl Fn() -> bool) -> Result<u64> {
    if !path.try_exists().map_err(|_| ERROR)? {
        return Ok(0);
    }
    let is_plain = |p: &Path| {
        fs::symlink_metadata(p)
            .is_ok_and(|m| m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
    };
    if !is_plain(path) {
        return Err(ERROR);
    }
    let mut total = 0u64;
    for entry in fs::read_dir(path).map_err(|_| ERROR)? {
        if !valid() {
            return Err(STOPPED);
        }
        let entry = entry.map_err(|_| ERROR)?;
        let file = entry.file_name();
        let name = file.to_string_lossy();
        if name.starts_with(".mori-") {
            continue;
        }
        match fs::symlink_metadata(entry.path()) {
            Ok(meta)
                if meta.is_file()
                    && meta.file_attributes()
                        & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_OFFLINE)
                        == 0 =>
            {
                total = total.saturating_add(meta.len())
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(_) => return Err(ERROR),
        }
    }
    if !is_plain(path) {
        return Err(ERROR);
    }
    Ok(total)
}
/// File-drop clipboard references include the exposed folder itself.
/// If a name cannot be interpreted unambiguously, keep the file.
fn references(folder: &Path, path: &Path) -> bool {
    let (Some(folder), Some(path)) = (folder.to_str(), path.to_str()) else {
        return true;
    };
    let normalized = path.replace('/', "\\");
    let normalized = normalized.strip_prefix(r"\\?\").unwrap_or(&normalized);
    let reference = Path::new(normalized);
    if !reference.is_absolute()
        || normalized.starts_with(r"\\.\")
        || normalized.contains('~')
        || reference.components().any(|p| {
            matches!(
                p,
                std::path::Component::ParentDir | std::path::Component::CurDir
            )
        })
    {
        return true;
    }
    let folder = folder.to_lowercase();
    let path = normalized.to_lowercase();
    Path::new(&path).starts_with(&folder) || Path::new(&folder).starts_with(&path)
}

#[cfg(not(test))]
fn with_clipboard(consume: impl FnOnce(Option<&[PathBuf]>)) {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::{System::DataExchange::*, UI::Shell::DragQueryFileW};
    // Inspect only CF_HDROP paths for the duration of the deletion, never
    // copy text, notify clipboard history, or release the lock in between.
    struct Clipboard;
    impl Drop for Clipboard {
        fn drop(&mut self) {
            unsafe {
                CloseClipboard();
            }
        }
    }
    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return consume(None);
        }
        let _hold = Clipboard;
        if IsClipboardFormatAvailable(15) == 0 {
            return consume(Some(&[]));
        }
        let handle = GetClipboardData(15);
        if handle.is_null() {
            return consume(None);
        }
        let count = DragQueryFileW(handle, u32::MAX, std::ptr::null_mut(), 0);
        if count == 0 || count > 4096 {
            return consume(None);
        }
        let mut files = Vec::with_capacity(count as usize);
        let mut remaining = 1_048_576;
        for i in 0..count {
            let len = DragQueryFileW(handle, i, std::ptr::null_mut(), 0);
            if len == 0 || len > 32767 || len > remaining {
                return consume(None);
            }
            remaining -= len;
            let mut text = vec![0u16; len as usize + 1];
            if DragQueryFileW(handle, i, text.as_mut_ptr(), len + 1) != len {
                return consume(None);
            }
            files.push(PathBuf::from(std::ffi::OsString::from_wide(
                &text[..len as usize],
            )));
        }
        consume(Some(&files));
    }
}
#[cfg(test)]
fn with_clipboard(consume: impl FnOnce(Option<&[PathBuf]>)) {
    test_clipboard::FILES.with(|files| consume(files.borrow().as_deref()))
}
#[cfg(test)]
pub(in super::super) mod test_clipboard {
    use super::PathBuf;
    thread_local! {pub static FILES:std::cell::RefCell<Option<Vec<PathBuf>>>=std::cell::RefCell::new(Some(vec![]));}
}

#[derive(Default)]
struct Outcome {
    removed: u64,
    blocked: bool,
    retained: bool,
}
fn clear(root: &Path, records: &[CopyRecord], allowed: &impl Fn() -> bool) -> Result<Outcome> {
    let mut outcome = Outcome::default();
    for copy in records {
        if !allowed() {
            return Err(STOPPED);
        }
        with_clipboard(|paths| {
            let Some(paths) = paths else {
                outcome.blocked = true;
                return;
            };
            let folder = copy.folder_path(root);
            if paths.iter().any(|p| references(&folder, p)) || copy.remove(root, allowed).is_err() {
                outcome.retained = true;
            } else {
                outcome.removed = outcome.removed.saturating_add(copy.size)
            }
        });
        if outcome.blocked {
            break;
        }
    }
    Ok(outcome)
}
impl Hub {
    // Reuse the completed media request's worker. The gallery lock has been
    // released and the UI notified. No startup scan or periodic timer.
    pub(in super::super) fn prune_expired(&self, now: i64, live: impl Fn() -> bool) {
        let previous = self.last_prune.load(Ordering::Acquire);
        if now.saturating_sub(previous) < 600_000
            || self
                .last_prune
                .compare_exchange(previous, now, Ordering::AcqRel, Ordering::Relaxed)
                .is_err()
        {
            return;
        }
        let allowed = || live() && !self.retired.load(Ordering::Acquire);
        if let Ok(mut copies) = handoff::snapshot(&self.cache_root, &allowed) {
            copies.retain(|copy| copy.expires <= now);
            let _ = clear(&self.cache_root, &copies, &allowed);
        }
    }
    pub(super) fn storage(&self, request: Request) -> Report {
        let active = request.active;
        let allowed = || active.load(Ordering::Acquire) && !self.retired.load(Ordering::Acquire);
        let job = || -> Result<Snapshot> {
            if !allowed() {
                return Err(STOPPED);
            }
            let inbox = self.inbox_path()?;
            let destination = self.destination()?;
            if let Some(folder) = destination.as_ref() {
                folder.check()?;
            }
            let current = || allowed() && self.inbox_path().as_ref().is_ok_and(|p| p == &inbox);
            let mut message = String::new();
            if let Some(snapshot) = request.clear {
                if snapshot.inbox != inbox {
                    return Err(STOPPED);
                }
                let outcome = clear(&self.cache_root, &snapshot.copies, &current)?;
                message = format!("已清理 {} 临时副本。", size(outcome.removed));
                if outcome.blocked {
                    message.push_str("剪贴板暂时无法读取，剩余副本已保留。")
                } else if outcome.retained {
                    message.push_str("已保留正在使用、被剪贴板引用或发生变化的副本。")
                }
            }
            let journals = self.snapshot().map_err(|_| ERROR)?;
            let received = if let Some(dir) = &destination {
                received_in_custom(&inbox, dir, &journals.jobs, &current)?
            } else {
                received(&inbox, &current)?
            };
            let sent = {
                journals
                    .jobs
                    .iter()
                    .filter(|file| !file.inbound && file.available())
                    .map(|job| (self.path(job), job.size))
                    .collect::<Vec<_>>()
            };
            drop(journals);
            let mut delivered = 0u64;
            for (path, expected) in sent {
                if !current() {
                    return Err(STOPPED);
                }
                if documents::regular(&path) && !path.parent().is_some_and(Path::is_symlink) {
                    let size = fs::metadata(path).map_err(|_| ERROR)?.len();
                    if size == expected {
                        delivered = delivered.saturating_add(size)
                    }
                }
            }
            let copies = handoff::snapshot(&self.cache_root, &current).map_err(|_| ERROR)?;
            let temporary = copies
                .iter()
                .fold(0u64, |n, file| n.saturating_add(file.size));
            if let Some(folder) = destination.as_ref() {
                folder.check()?;
            }
            if !current() {
                return Err(STOPPED);
            }
            Ok(Snapshot {
                totals: [received, delivered, temporary],
                message,
                copies,
                inbox,
            })
        };
        let result = job();
        Report { active, result }
    }
}
