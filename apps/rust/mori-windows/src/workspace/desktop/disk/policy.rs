//! Analysis and actions share one protection policy. No automatic removal.
//! Only individually verified files and complete, rechecked directories may be recycled.
use super::{scan::*, store, Result, Row, Work};
use ring::digest::{Context, SHA256};
use std::{
    collections::{BTreeMap, HashSet},
    io::Read,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::null_mut,
};
use windows_sys::Win32::{System::Com::CoTaskMemFree, UI::Shell::*};

pub fn folder(i: usize) -> Option<PathBuf> {
    let key = match i {
        1 => FOLDERID_Desktop,
        2 => FOLDERID_Downloads,
        3 => FOLDERID_Documents,
        4 => FOLDERID_Pictures,
        5 => FOLDERID_Videos,
        _ => return None,
    };
    known(key)
}
pub(in super::super) fn known(key: windows_sys::core::GUID) -> Option<PathBuf> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    unsafe {
        let mut raw = null_mut();
        if SHGetKnownFolderPath(&key, KF_FLAG_DONT_VERIFY as u32, null_mut(), &mut raw) < 0
            || raw.is_null()
        {
            return None;
        }
        let len = (0..32768).find(|i| *raw.add(*i) == 0);
        let path =
            len.map(|n| PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(raw, n))));
        CoTaskMemFree(raw.cast());
        path
    }
}
fn lower(path: &Path) -> String {
    path.to_string_lossy()
        .trim_start_matches(r"\\?\")
        .trim_end_matches('\\')
        .to_lowercase()
}
pub(super) fn inside(path: &str, folder: &str) -> bool {
    !folder.is_empty()
        && path
            .strip_prefix(folder)
            .is_some_and(|s| s.is_empty() || s.starts_with('\\'))
}
pub(super) fn sensitive(part: &str) -> bool {
    matches!(
        part,
        ".git"
            | ".hg"
            | ".svn"
            | ".ssh"
            | ".gnupg"
            | ".env"
            | "$recycle.bin"
            | "system volume information"
            | "moridata"
            | "mori.native"
            | "windowsapps"
            | "recovery"
            | "config"
            | "settings"
            | "preferences"
            | "saves"
            | "saved games"
            | "worlds"
            | "mods"
            | "screenshots"
            | "recordings"
            | "attachments"
            | "exports"
            | "local storage"
            | "indexeddb"
            | "cachestorage"
            | "service worker"
            | "session storage"
            | "sessions"
            | "cookies"
            | "login data"
            | "bookmarks"
            | "history"
    ) || part.starts_with(".env.")
        || part.contains("backup")
        || part.contains("autosave")
}
#[derive(Clone)]
pub struct Policy {
    protected: Vec<String>,
    pub(super) downloads: String,
    pub(super) local: String,
    pub(super) roaming: String,
    pub ignored: HashSet<String>,
}
fn env(key: &str) -> String {
    std::env::var_os(key)
        .map(|v| lower(Path::new(&v)))
        .unwrap_or_default()
}
impl Policy {
    pub fn load(profile: &Path) -> Result<Self> {
        let mut protected = vec![lower(profile)];
        for key in [
            "SystemRoot",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramW6432",
            "ProgramData",
        ] {
            protected.push(env(key));
        }
        if let Ok(p) = std::env::current_exe() {
            if let Some(folder) = p.parent() {
                protected.push(lower(folder))
            }
        }
        let saved = profile.join("disk-ignore.bin");
        let invalid = "忽略清单无法读取，原文件已保留。";
        let ignored = match store::bounded(&saved, 2 << 20) {
            Ok(mut bytes) => {
                serde_json::from_slice(&store::protect(&mut bytes, false).map_err(|_| invalid)?)
                    .map_err(|_| invalid)?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => HashSet::new(),
            _ => return Err(invalid),
        };
        Ok(Self {
            protected,
            downloads: folder(2).as_deref().map(lower).unwrap_or_default(),
            local: env("LOCALAPPDATA"),
            roaming: env("APPDATA"),
            ignored,
        })
    }
    pub fn blocked(&self, path: &Path) -> bool {
        let path = lower(path);
        self.protected.iter().any(|dir| inside(&path, dir))
            || path.split('\\').any(|part| {
                sensitive(part)
                    || matches!(
                        part,
                        "windows"
                            | "program files"
                            | "program files (x86)"
                            | "boot"
                            | "efi"
                            | "pagefile.sys"
                            | "swapfile.sys"
                            | "hiberfil.sys"
                            | "ntuser.dat"
                    )
            })
    }
    pub(super) fn directory_allowed(&self, path: &Path) -> bool {
        let full = lower(path);
        let leaf = full.rsplit('\\').next().unwrap_or_default();
        if path.parent().is_none()
            || self.blocked(path)
            || self.excluded(path)
            || matches!(
                leaf,
                "users"
                    | "appdata"
                    | "local"
                    | "locallow"
                    | "roaming"
                    | "public"
                    | "documents"
                    | "downloads"
                    | "pictures"
                    | "videos"
                    | "desktop"
                    | "music"
                    | "programs"
                    | "temp"
                    | "user data"
                    | "profiles"
                    | "programdata"
                    | "xwechat_files"
                    | "wechat files"
                    | "tencent files"
                    | "wxwork"
                    | ".gradle"
                    | ".m2"
                    | ".cargo"
                    | ".nuget"
                    | ".npm"
                    | ".yarn"
                    | ".modelscope"
                    | ".pnpm-store"
            )
        {
            return false;
        }
        !self
            .protected
            .iter()
            .chain(self.ignored.iter())
            .any(|v| inside(v, &full))
            && [&self.local, &self.roaming, &self.downloads]
                .iter()
                .all(|s| !inside(s, &full))
    }
    pub fn excluded(&self, path: &Path) -> bool {
        let path = lower(path);
        self.ignored.iter().any(|v| inside(&path, v))
    }
}
pub fn duplicates(index: &Index, policy: &Policy, work: &Work, min: u64) -> Result<Vec<Row>> {
    let mut sizes = BTreeMap::<u64, Vec<usize>>::new();
    for (i, n) in index.nodes.iter().enumerate() {
        if !n.dir() && n.size >= min && n.used > 0 && !n.protected() {
            sizes.entry(n.size).or_default().push(i)
        }
    }
    let mut sizes = sizes
        .into_iter()
        .filter(|(_, ids)| ids.len() > 1)
        .collect::<Vec<_>>();
    sizes.sort_unstable_by_key(|(n, ids)| {
        std::cmp::Reverse((n.saturating_mul(ids.len() as u64 - 1), *n))
    });
    let total = sizes.len().min(120) as u64;
    if total > 0 {
        work.progress(0, total);
    }
    let mut groups = Vec::new();
    for (step, (_size, ids)) in sizes.into_iter().take(120).enumerate() {
        if groups.len() >= 40 {
            break;
        }
        let mut samples: BTreeMap<[u8; 32], Vec<usize>> = BTreeMap::new();
        for i in ids {
            if !work.checkpoint() {
                return Err("比对已停止。");
            }
            let file = index.file(i);
            if policy.blocked(&file.path) || policy.excluded(&file.path) {
                continue;
            }
            if let Ok(key) = sample(&file) {
                samples.entry(key).or_default().push(i);
            }
        }
        for ids in samples.into_values().filter(|v| v.len() > 1) {
            let mut matches: BTreeMap<[u8; 32], Vec<usize>> = BTreeMap::new();
            for i in ids {
                if !work.checkpoint() {
                    return Err("比对已停止。");
                }
                if let Ok(key) = digest(&index.file(i), work) {
                    matches.entry(key).or_default().push(i);
                }
            }
            for mut ids in matches.into_values().filter(|v| v.len() > 1) {
                // Keep the most direct path, then the oldest known original.
                ids.sort_by_cached_key(|&i| {
                    let modified = index.nodes[i].time();
                    (
                        index.path(i).as_os_str().encode_wide().count(),
                        if modified > 0 { modified } else { i64::MAX },
                        i,
                    )
                });
                let extra = ids
                    .iter()
                    .skip(1)
                    .map(|&i| index.nodes[i].used)
                    .sum::<u64>();
                groups.push((extra, ids));
            }
        }
        work.progress(step as u64 + 1, total);
    }
    groups.sort_by_key(|(w, _)| std::cmp::Reverse(*w));
    let mut rows = vec![];
    for (_, ids) in groups.into_iter().take(40) {
        let first = ids[0];
        for id in ids {
            rows.push(Row {
                node: id,
                other: Some(first),
            });
        }
    }
    Ok(rows)
}
// Read at most 192 KiB to reject unequal files of the same length.
// Only the full content comparison above can ever create a match.
fn sample(file: &FileRef) -> Result<[u8; 32]> {
    use std::io::{Seek, SeekFrom};
    const PART: u64 = 64 * 1024;
    let mut handle = file.read_current()?;
    let size = file.stamp.size;
    let mut buffer = vec![0u8; size.min(PART) as usize];
    let mut value = Context::new(&SHA256);
    let mut feed = |offset| -> Result<()> {
        handle
            .seek(SeekFrom::Start(offset))
            .map_err(|_| "无法定位文件。")?;
        handle.read_exact(&mut buffer).map_err(|_| "文件已变化。")?;
        value.update(&buffer);
        Ok(())
    };
    feed(0)?;
    if size > PART * 2 {
        feed((size - PART) / 2)?;
    }
    if size > PART {
        feed(size - PART)?;
    }
    Ok(value.finish().as_ref().try_into().unwrap())
}
fn digest(file: &FileRef, work: &Work) -> Result<[u8; 32]> {
    file.check()?;
    let mut handle = file.read_current()?;
    let mut context = Context::new(&SHA256);
    let mut buffer = vec![0; 256 * 1024];
    loop {
        if !work.checkpoint() {
            return Err("已停止。");
        }
        let n = handle.read(&mut buffer).map_err(|_| "无法读取文件。")?;
        if n == 0 {
            break;
        }
        context.update(&buffer[..n]);
    }
    file.check()?;
    Ok(context.finish().as_ref().try_into().unwrap())
}
#[derive(Clone)]
pub struct Target {
    pub node: usize,
    pub allocated: u64,
    pub file: FileRef,
    pub keep: Option<FileRef>,
}
impl Target {
    pub fn new(tree: &Index, node: usize, keep: Option<FileRef>) -> Self {
        Self { node, allocated: tree.nodes[node].used, file: tree.file(node), keep }
    }
}
pub(super) struct Receipt {
    pub removed: Vec<usize>,
    pub skipped: usize,
    pub volume: Option<Volume>,
}
pub fn verify(t: &Target, policy: &Policy, work: &Work) -> Result<()> {
    if policy.blocked(&t.file.path) || policy.excluded(&t.file.path) {
        return Err(LOCKED_REASON);
    }
    t.file.check()?;
    if let Some(k) = &t.keep {
        if (k.serial == t.file.serial && k.stamp.number == t.file.stamp.number)
            || k.stamp.size != t.file.stamp.size
            || digest(k, work)? != digest(&t.file, work)?
        {
            return Err("重复文件已变化，未移除。");
        }
    }
    Ok(())
}
const LOCKED_REASON: &str = "此位置已被保护或忽略。";
pub fn recycle(
    files: Vec<Target>,
    policy: &Policy,
    work: &Work,
    tree: &Index,
) -> Receipt {
    let _com = super::link::gallery::Apartment::new();
    let mut removed = Vec::new();
    let count = files.len();
    let keepers = files
        .iter()
        .filter_map(|t| t.keep.as_ref().map(|f| &f.path))
        .collect::<HashSet<_>>();
    for item in &files {
        if !work.checkpoint() {
            break;
        }
        // A directory may contain the retained copy of a duplicate. A
        // second view of the same scan cannot override that protection.
        if keepers.iter().any(|p| p.starts_with(&item.file.path)) {
            continue;
        }
        // A path may have been replaced since the basket was populated.
        // Only reconcile a removal with its original node in this scan.
        let id = item.node;
        if id == 0 || tree.nodes.get(id).is_none_or(|n| n.removed() || !n.complete())
            || tree.stopped || tree.limited || tree.volume.serial != item.file.serial
            || tree.stamp(id) != item.file.stamp || tree.path(id) != item.file.path
        {
            continue;
        }
        if item.file.dir {
            if !policy.directory_allowed(&item.file.path)
                || verify_tree(tree, id, policy, work).is_err()
            {
                continue;
            }
        } else if verify(item, policy, work).is_err() {
            continue;
        }
        if !work.checkpoint() {
            continue;
        }
        if super::super::files::recycle_verified(&item.file.path).is_ok()
            && !item.file.path.try_exists().unwrap_or(true)
        {
            removed.push(id);
        }
    }
    // A move to the recycle bin does not imply an increase in free space.
    let volume = Volume::read(tree.volume.path.clone())
        .filter(|v| v.serial != 0 && v.serial == tree.volume.serial);
    Receipt { skipped: count - removed.len(), removed, volume }
}

// Verify the exact scanned subtree immediately before a manual recycle.
pub(super) fn verify_tree(
    index: &Index,
    root: usize,
    policy: &Policy,
    work: &Work,
) -> Result<PathBuf> {
    use std::{collections::HashMap, os::windows::ffi::OsStringExt};
    const CHANGED: &str = "文件夹内容已变化，请重新扫描。";
    if root == 0 || root >= index.nodes.len() || index.stopped || index.limited {
        return Err(CHANGED);
    }
    let mut stack = vec![root];
    let mut files = 0;
    while let Some(id) = stack.pop() {
        if !work.checkpoint() {
            return Err("已取消");
        }
        let f = index.file(id);
        if f.blocked
            || policy.blocked(&f.path)
            || policy.excluded(&f.path)
            || !index.nodes[id].complete()
        {
            return Err(CHANGED);
        }
        if f.dir {
            if !f.current() {
                return Err(CHANGED);
            }
            let mut children = index
                .children(id)
                .map(|child| (std::ffi::OsString::from_wide(index.name(child)), child))
                .collect::<HashMap<_, _>>();
            for v in std::fs::read_dir(&f.path).map_err(|_| CHANGED)? {
                let dirent = v.map_err(|_| CHANGED)?;
                let n = children.remove(&dirent.file_name()).ok_or(CHANGED)?;
                stack.push(n);
            }
            if !children.is_empty() {
                return Err(CHANGED);
            }
        } else {
            f.check()?;
            files += 1;
        }
    }
    if files == 0 || !index.file(root).current() {
        return Err(CHANGED);
    }
    Ok(index.path(root))
}
