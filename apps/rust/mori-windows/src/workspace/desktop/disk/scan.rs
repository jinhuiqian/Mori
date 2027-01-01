//! A scan owns a packed name arena and a breadth-first table. A directory
//! needs one open handle, not a handle per file. There is no persistent index.
use super::{Result, Work};
use std::{
    collections::HashMap,
    ffi::OsString,
    fs::{File, OpenOptions},
    mem::{offset_of, size_of, zeroed},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::{GetLastError, ERROR_NO_MORE_FILES, FILETIME},
    Storage::FileSystem::*,
};

pub(super) mod live;
pub(crate) mod ntfs;
pub const MIB: u64 = 1024 * 1024;
pub const DAY: i64 = 86400000;
const OFFLINE: u32 = FILE_ATTRIBUTE_REPARSE_POINT
    | FILE_ATTRIBUTE_OFFLINE
    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
    | FILE_ATTRIBUTE_RECALL_ON_OPEN;
const CHANGED: &str = "文件已变化或不可访问，请重新扫描。";
const LOCKED: &str = "此项目受保护，不能移入回收站。";
// Reserve for the next batch, not the size of an entire drive. Limit
// slack on large scans and avoid Vec::push doubling a multi-million entry
// table. The on-disk names and IDs are never written to a temporary file.
fn reserve<T>(items: &mut Vec<T>, extra: usize) -> bool {
    let Some(end) = items.len().checked_add(extra) else { return false };
    if end >= u32::MAX as usize {
        return false;
    }
    if end <= items.capacity() {
        return true;
    }
    let batch = (items.len() / 4).clamp(256, (32 << 20) / size_of::<T>());
    items.try_reserve_exact(extra.max(batch)).is_ok()
        || items.try_reserve_exact(extra).is_ok()
}
fn time_ms(t: i64) -> i64 {
    (t / 10000).saturating_sub(11_644_473_600_000)
}
fn ticks(t: FILETIME) -> i64 {
    ((t.dwHighDateTime as i64) << 32) | t.dwLowDateTime as i64
}
fn path16(path: &Path) -> Vec<u16> {
    path.as_os_str().encode_wide().chain([0]).collect()
}
fn joined(a: u32, b: u32) -> u64 {
    (a as u64) << 32 | b as u64
}
#[derive(Clone, Debug)]
pub struct Volume {
    pub path: PathBuf,
    pub display: String,
    pub capacity: u64,
    pub free: u64,
    pub serial: u32,
    pub fast: bool,
}
impl Volume {
    pub fn read(path: PathBuf) -> Option<Self> {
        let name = path16(&path);
        let (mut capacity, mut free, mut serial) = (0, 0, 0);
        let mut filesystem = [0u16; 32];
        let mut display = [0u16; 261];
        let mut display_len = 0;
        let fast;
        unsafe {
            if GetDiskFreeSpaceExW(
                name.as_ptr(),
                std::ptr::null_mut(),
                &mut capacity,
                &mut free,
            ) == 0
            {
                return None;
            }
            let root = path.ancestors().last().unwrap_or(&path);
            let ok = GetVolumeInformationW(
                path16(root).as_ptr(),
                display.as_mut_ptr(),
                display.len() as u32,
                &mut serial,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                filesystem.as_mut_ptr(),
                filesystem.len() as u32,
            );
            if ok != 0 && path == root {
                display_len = display.iter().position(|c| *c == 0).unwrap_or(0);
            }
            fast = ok != 0
                && serial != 0
                && ntfs::drive_letter(&path).is_some()
                && GetDriveTypeW(name.as_ptr()) == 3
                && &filesystem[..5] == [78, 84, 70, 83, 0];
        }
        Some(Self {
            path,
            display: String::from_utf16_lossy(&display[..display_len])
                .trim()
                .to_owned(),
            capacity,
            free,
            serial,
            fast,
        })
    }
    pub fn label(&self) -> String {
        self.path
            .file_name()
            .unwrap_or(self.path.as_os_str())
            .to_string_lossy()
            .into_owned()
    }
    pub fn title(&self) -> String {
        if self.display.is_empty() {
            self.label()
        } else {
            format!("{} {}", self.display, self.label())
        }
    }
}
#[cfg(not(test))]
pub(in super::super) fn fixed_drives() -> impl Iterator<Item = PathBuf> {
    let flags = unsafe { GetLogicalDrives() };
    (0..26)
        .filter(move |&i| flags & (1 << i) != 0)
        .filter_map(move |i| {
            let path = PathBuf::from(format!("{}:\\", (b'A' + i) as char));
            if unsafe { GetDriveTypeW(path16(&path).as_ptr()) } != 3 {
                return None;
            }
            Some(path)
        })
}

pub(super) fn preferred(drives: &[Volume]) -> Option<&Volume> {
    let system = std::env::var_os("SystemDrive").map(PathBuf::from);
    system.and_then(|drive| drives.iter().find(|vol| {
        vol.path.components().next() == drive.components().next()
    })).or_else(|| drives.first())
}
#[cfg(not(test))]
pub fn volumes() -> Vec<Volume> {
    fixed_drives().filter_map(Volume::read).collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stamp {
    pub number: u64,
    pub size: u64,
    pub modified: i64,
    pub created: i64,
}
#[derive(Clone, Debug)]
pub struct FileRef {
    pub path: PathBuf,
    pub stamp: Stamp,
    pub serial: u32,
    pub dir: bool,
    pub blocked: bool,
}
impl FileRef {
    pub fn label(&self) -> String {
        self.path
            .file_name()
            .unwrap_or(self.path.as_os_str())
            .to_string_lossy()
            .into_owned()
    }
    pub fn current(&self) -> bool {
        self.serial != 0
            && self.stamp.number != 0
            && Self::from_path(self.path.clone(), false).is_some_and(|mut now| {
                // The index aggregates file sizes into directories.
                if self.dir && now.dir {
                    now.stamp.size = self.stamp.size;
                }
                self.serial == now.serial && self.stamp == now.stamp && self.dir == now.dir
            })
    }
    pub fn changed_at(&self) -> i64 {
        time_ms(self.stamp.modified)
    }
    // Read the very file represented by a search row. A different file
    // under the same name must never be previewed or queued for a phone.
    pub fn read_current(&self) -> Result<File> {
        if self.dir || self.serial == 0 || self.stamp.number == 0 || !plain_path(&self.path) {
            return Err(CHANGED);
        }
        let f = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&self.path)
            .map_err(|_| CHANGED)?;
        let info = information(&f)?;
        if info.dwFileAttributes & (OFFLINE | FILE_ATTRIBUTE_DIRECTORY) != 0
            || self.serial != info.dwVolumeSerialNumber
            || stamp(&info) != self.stamp
        {
            return Err(CHANGED);
        }
        Ok(f)
    }
    pub fn check(&self) -> Result<File> {
        if self.blocked
            || self.dir
            || self.stamp.number == 0
            || self.serial == 0
            || !plain_path(&self.path)
        {
            return Err(LOCKED);
        }
        let file = handle(&self.path, false).map_err(|_| CHANGED)?;
        let info = information(&file)?;
        let unsafe_attrs =
            OFFLINE | FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_READONLY | FILE_ATTRIBUTE_DIRECTORY;
        if info.dwFileAttributes & unsafe_attrs != 0 || info.nNumberOfLinks != 1 {
            return Err(LOCKED);
        }
        if self.serial != info.dwVolumeSerialNumber || stamp(&info) != self.stamp {
            return Err(CHANGED);
        }
        Ok(file)
    }
    pub fn from_path(path: PathBuf, blocked: bool) -> Option<Self> {
        if !plain_path(&path) {
            return None;
        }
        let info = information(&handle(&path, false).ok()?).ok()?;
        let dir = info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0;
        Some(Self {
            path,
            stamp: stamp(&info),
            serial: info.dwVolumeSerialNumber,
            dir,
            blocked: blocked
                || info.nNumberOfLinks != 1
                || info.dwFileAttributes
                    & (OFFLINE | FILE_ATTRIBUTE_SYSTEM | FILE_ATTRIBUTE_READONLY)
                    != 0,
        })
    }
}
fn stamp(info: &BY_HANDLE_FILE_INFORMATION) -> Stamp {
    Stamp {
        number: joined(info.nFileIndexHigh, info.nFileIndexLow),
        size: joined(info.nFileSizeHigh, info.nFileSizeLow),
        modified: ticks(info.ftLastWriteTime),
        created: ticks(info.ftCreationTime),
    }
}
fn handle(path: &Path, dir: bool) -> std::io::Result<File> {
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES | if dir { FILE_LIST_DIRECTORY } else { 0 })
        .share_mode(FILE_SHARE_DELETE | FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
}
fn information(f: &File) -> Result<BY_HANDLE_FILE_INFORMATION> {
    let mut info = unsafe { zeroed() };
    if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0 {
        return Err(CHANGED);
    }
    Ok(info)
}
pub fn plain_path(path: &Path) -> bool {
    use std::path::{Component, Prefix};
    let mut c = path.components();
    if !matches!(c.next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)|Prefix::VerbatimDisk(_)))
        || !matches!(c.next(), Some(Component::RootDir))
        || c.any(|v| !matches!(v,Component::Normal(n) if !n.encode_wide().any(|x|x==58)))
    {
        return false;
    }
    path.ancestors()
        .all(|p| std::fs::symlink_metadata(p).is_ok_and(|m| m.file_attributes() & OFFLINE == 0))
}
#[derive(Clone, Debug)]
pub struct Node {
    parent: u32,
    offset: u32,
    length: u16,
    flags: u16,
    first: u32,
    count: u32,
    // Occupies the padding before the 64-bit sizes. The parent chain
    // remains the authority for file operations and final totals.
    branch: u32,
    pub size: u64,
    pub used: u64,
    number: u64,
    modified: i64,
    created: i64,
}
const DIR: u16 = 1;
const PROTECTED: u16 = 2;
const SHARED: u16 = 4;
const INCOMPLETE: u16 = 8;
const REMOVED: u16 = 16;
impl Node {
    pub fn removed(&self) -> bool {
        self.flags & REMOVED != 0
    }
    pub fn complete(&self) -> bool {
        self.number != 0 && self.flags & INCOMPLETE == 0
    }
    pub fn dir(&self) -> bool {
        self.flags & DIR != 0
    }
    pub fn protected(&self) -> bool {
        self.flags & (PROTECTED | SHARED) != 0
    }
    pub fn time(&self) -> i64 {
        time_ms(self.modified)
    }
    pub fn children(&self) -> std::ops::Range<usize> {
        self.first as usize..self.first as usize + self.count as usize
    }
    pub fn parent(&self) -> usize {
        self.parent as usize
    }
}
pub struct Index {
    pub volume: Volume,
    pub nodes: Vec<Node>,
    names: Vec<u16>,
    additions: HashMap<usize, Vec<usize>>,
    pub missed: usize,
    pub stopped: bool,
    pub limited: bool,
}
impl Index {
    /// The original scan is contiguous. New entries are sparse, so a
    /// single file save never moves or renumbers millions of other nodes.
    fn reserve_record(&mut self, units: usize, new_node: bool) -> bool {
        units <= u16::MAX as usize
            && reserve(&mut self.names, units)
            && (!new_node || reserve(&mut self.nodes, 1))
    }
    pub fn children(&self, id: usize) -> impl Iterator<Item = usize> + '_ {
        self.nodes[id]
            .children()
            .chain(self.additions.get(&id).into_iter().flatten().copied())
            .filter(|i| !self.nodes[*i].removed())
    }
    pub fn name(&self, id: usize) -> &[u16] {
        let n = &self.nodes[id];
        &self.names[n.offset as usize..n.offset as usize + n.length as usize]
    }
    pub fn label(&self, id: usize) -> String {
        String::from_utf16_lossy(self.name(id))
    }
    pub fn path(&self, mut id: usize) -> PathBuf {
        let mut parts = Vec::new();
        while id > 0 {
            parts.push(id);
            id = self.nodes[id].parent()
        }
        let mut path = self.volume.path.clone();
        for i in parts.into_iter().rev() {
            path.push(OsString::from_wide(self.name(i)))
        }
        path
    }
    pub fn resolve(&self, path: &Path) -> Option<usize> {
        let mut id = 0;
        for name in path.strip_prefix(&self.volume.path).ok()?.iter() {
            let mut children = self.children(id);
            id = children.find(|&n| name.encode_wide().eq(self.name(n).iter().copied()))?;
        }
        Some(id)
    }
    pub fn stamp(&self, id: usize) -> Stamp {
        let n = &self.nodes[id];
        Stamp {
            number: n.number,
            size: n.size,
            modified: n.modified,
            created: n.created,
        }
    }
    pub fn file(&self, id: usize) -> FileRef {
        let n = &self.nodes[id];
        FileRef {
            path: self.path(id),
            stamp: self.stamp(id),
            serial: self.volume.serial,
            dir: n.dir(),
            blocked: id == 0 || n.protected(),
        }
    }
    fn append_raw(
        &mut self,
        id: usize,
        raw: &RawEntry,
        seen: &mut HashMap<u64, u32>,
    ) {
        let dir = raw.attr & FILE_ATTRIBUTE_DIRECTORY != 0;
        let mut used = raw.used;
        let mut flags = if dir { DIR } else { 0 };
        if self.nodes[id].protected()
            || raw.attr & FILE_ATTRIBUTE_SYSTEM != 0
            || (!dir && raw.attr & FILE_ATTRIBUTE_READONLY != 0)
        {
            flags |= PROTECTED;
        }
        if !dir && raw.number != 0 {
            let first = *seen.entry(raw.number).or_insert(self.nodes.len() as u32) as usize;
            if first < self.nodes.len() {
                self.nodes[first].flags |= SHARED;
                flags |= SHARED;
                used = 0
            }
        }
        if dir {
            used = 0
        }
        let branch = if id == 0 {
            self.nodes.len() as u32
        } else {
            self.nodes[id].branch
        };
        self.nodes.push(Node {
            parent: id as u32,
            branch,
            offset: self.names.len() as u32,
            length: raw.name.len() as u16,
            flags,
            first: 0,
            count: 0,
            size: if dir { 0 } else { raw.size },
            used,
            number: raw.number,
            modified: raw.modified,
            created: raw.created,
        });
        self.nodes[id].count += 1;
        self.names.extend_from_slice(&raw.name);
    }
    fn commit_dir(&mut self, id: usize, batch: DirBatch, seen: &mut HashMap<u64, u32>) {
        self.nodes[id].modified = batch.modified;
        self.nodes[id].created = batch.created;
        self.nodes[id].first = self.nodes.len() as u32;
        if batch.missed > 0 {
            self.missed += batch.missed;
            self.nodes[id].flags |= INCOMPLETE;
        }
        if batch.stopped {
            self.stopped = true;
        }
        for raw in batch.entries {
            if !self.reserve_record(raw.name.len(), true) || seen.try_reserve(1).is_err() {
                self.nodes[id].flags |= INCOMPLETE;
                self.limited = true;
                return;
            }
            self.append_raw(id, &raw, seen);
        }
    }
}

struct RawEntry {
    name: Vec<u16>,
    attr: u32,
    size: u64,
    used: u64,
    number: u64,
    modified: i64,
    created: i64,
}
struct DirBatch {
    modified: i64,
    created: i64,
    missed: usize,
    stopped: bool,
    entries: Vec<RawEntry>,
}
fn read_dir_raw(
    path: &Path,
    serial: u32,
    expected_number: u64,
    buf: &mut [u64],
    work: &Work,
) -> Result<DirBatch> {
    let f = handle(path, true).map_err(|_| CHANGED)?;
    let info = information(&f)?;
    if info.dwFileAttributes & OFFLINE != 0
        || info.dwVolumeSerialNumber != serial
        || joined(info.nFileIndexHigh, info.nFileIndexLow) != expected_number
    {
        return Err(CHANGED);
    }
    let mut batch = DirBatch {
        modified: ticks(info.ftLastWriteTime),
        created: ticks(info.ftCreationTime),
        missed: 0,
        stopped: false,
        entries: Vec::new(),
    };
    let cap = std::mem::size_of_val(buf);
    let mut query = FileIdBothDirectoryRestartInfo;
    loop {
        if !work.checkpoint() {
            batch.stopped = true;
            break;
        }
        if unsafe {
            GetFileInformationByHandleEx(
                f.as_raw_handle(),
                query,
                buf.as_mut_ptr().cast(),
                cap as u32,
            )
        } == 0
        {
            if unsafe { GetLastError() } == ERROR_NO_MORE_FILES {
                break;
            }
            return Err(CHANGED);
        }
        query = FileIdBothDirectoryInfo;
        let mut at = 0usize;
        loop {
            if at + size_of::<FILE_ID_BOTH_DIR_INFO>() > cap || at % 8 != 0 {
                return Err(CHANGED);
            }
            let e = unsafe {
                &*buf
                    .as_ptr()
                    .cast::<u8>()
                    .add(at)
                    .cast::<FILE_ID_BOTH_DIR_INFO>()
            };
            let start = at + offset_of!(FILE_ID_BOTH_DIR_INFO, FileName);
            let len = e.FileNameLength as usize;
            let end = if e.NextEntryOffset == 0 {
                cap
            } else {
                at + e.NextEntryOffset as usize
            };
            if len % 2 != 0 || len == 0 || len > 65534 || start + len > end || end > cap {
                return Err(CHANGED);
            }
            let name = unsafe {
                std::slice::from_raw_parts(
                    buf.as_ptr().cast::<u8>().add(start).cast::<u16>(),
                    len / 2,
                )
            };
            if name != [46] && name != [46, 46] {
                if e.FileAttributes & OFFLINE != 0
                    || name.iter().any(|c| matches!(c, 0 | 47 | 58 | 92))
                {
                    batch.missed += 1;
                } else {
                    batch.entries.push(RawEntry {
                        name: name.to_vec(),
                        attr: e.FileAttributes,
                        size: e.EndOfFile.max(0) as u64,
                        used: e.AllocationSize.max(0) as u64,
                        number: e.FileId as u64,
                        modified: e.LastWriteTime,
                        created: e.CreationTime,
                    });
                }
            }
            if e.NextEntryOffset == 0 {
                break;
            }
            at = end;
        }
    }
    Ok(batch)
}

// In-progress frames contain only bounded top-level names and accounted
// bytes. No preview node has a usable identity, a file handle, or children.
const PREVIEW_ENTRIES: usize = 256;
struct Totals {
    bytes: [u64; PREVIEW_ENTRIES + 1],
    total: u64,
}
impl Default for Totals {
    fn default() -> Self {
        Self {
            bytes: [0; PREVIEW_ENTRIES + 1],
            total: 0,
        }
    }
}
impl Totals {
    fn extend(&mut self, rows: &[Node]) {
        for n in rows.iter().filter(|v| v.used != 0) {
            self.total = self.total.saturating_add(n.used);
            let index = if n.branch as usize > PREVIEW_ENTRIES {
                0
            } else {
                n.branch as usize
            };
            self.bytes[index] = self.bytes[index].saturating_add(n.used);
        }
    }
    fn snapshot(&self, scan: &Index) -> Option<Index> {
        if self.total == 0 {
            return None;
        }
        let mut root = scan.nodes.first()?.clone();
        root.first = 1;
        root.used = self.total;
        root.number = 0;
        root.flags |= INCOMPLETE;
        root.count = 0;
        let mut names = scan.name(0).to_vec();
        let mut nodes = Vec::with_capacity(PREVIEW_ENTRIES + 2);
        nodes.push(root);
        for index in scan.nodes[0].children().take(PREVIEW_ENTRIES) {
            let mut n = scan.nodes[index].clone();
            let label = scan.name(index);
            n.offset = names.len() as u32;
            n.length = label.len().min(256) as u16;
            names.extend_from_slice(&label[..n.length as usize]);
            n.number = 0;
            n.flags |= INCOMPLETE;
            n.first = 0;
            n.count = 0;
            n.used = self.bytes[index];
            nodes.push(n);
        }
        if self.bytes[0] > 0 {
            let mut other = nodes[0].clone();
            other.first = 0;
            other.used = self.bytes[0];
            let title = format!("其他 {} 项", scan.nodes[0].count as usize - PREVIEW_ENTRIES);
            other.offset = names.len() as u32;
            names.extend(title.encode_utf16());
            other.length = (names.len() - other.offset as usize) as u16;
            nodes.push(other);
        }
        nodes[0].count = nodes.len() as u32 - 1;
        Some(Index {
            volume: scan.volume.clone(),
            nodes,
            names,
            additions: Default::default(),
            missed: scan.missed,
            stopped: false,
            limited: true,
        })
    }
}

fn root_index(mut volume: Volume) -> Result<Index> {
    if !plain_path(&volume.path) {
        return Err("请选择可访问的本地磁盘或文件夹。");
    }
    let info = information(&handle(&volume.path, true).map_err(|_| CHANGED)?)?;
    if info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY == 0 {
        return Err(CHANGED);
    }
    if volume.serial != 0 && volume.serial != info.dwVolumeSerialNumber {
        return Err("磁盘已更换，请重新选择。");
    }
    volume.serial = info.dwVolumeSerialNumber;
    let names = volume.label().encode_utf16().collect::<Vec<_>>();
    let root = Node {
        parent: 0,
        branch: 0,
        offset: 0,
        length: names.len() as u16,
        flags: DIR,
        first: 0,
        count: 0,
        size: 0,
        used: 0,
        number: joined(info.nFileIndexHigh, info.nFileIndexLow),
        modified: 0,
        created: 0,
    };
    Ok(Index {
        volume,
        names,
        nodes: vec![root],
        additions: Default::default(),
        missed: 0,
        stopped: false,
        limited: false,
    })
}
pub(super) fn scan(volume: Volume, work: &Work) -> Result<Index> {
    let mut result = root_index(volume)?;
    let serial = result.volume.serial;
    let mut seen = HashMap::new();
    let mut buf = vec![0u64; 8192];
    let mut at = 0;
    let mut tick = Instant::now();
    let mut frame = None::<Instant>;
    let mut totals = Totals::default();
    const WORKERS: usize = 4;
    const WAVE: usize = 64;
    while at < result.nodes.len() && !result.stopped && !result.limited {
        let mut wave = Vec::with_capacity(WAVE);
        while at < result.nodes.len() && wave.len() < WAVE {
            if result.nodes[at].dir() {
                wave.push((at, result.path(at), result.nodes[at].number));
            }
            at += 1;
        }
        if wave.is_empty() {
            break;
        }
        let results: Vec<(usize, Result<DirBatch>)> = if wave.len() == 1 {
            let (id, path, number) = &wave[0];
            vec![(*id, read_dir_raw(path, serial, *number, &mut buf, work))]
        } else {
            let count = WORKERS.min(wave.len());
            let chunk = wave.len().div_ceil(count);
            std::thread::scope(|scope| {
                let mut handles = Vec::with_capacity(count);
                for slice in wave.chunks(chunk) {
                    handles.push(scope.spawn(move || {
                        let mut local_buf = vec![0u64; 8192];
                        slice
                            .iter()
                            .map(|(id, path, number)| {
                                (
                                    *id,
                                    read_dir_raw(path, serial, *number, &mut local_buf, work),
                                )
                            })
                            .collect::<Vec<_>>()
                    }));
                }
                let mut out = Vec::with_capacity(wave.len());
                for h in handles {
                    out.extend(h.join().unwrap_or_default());
                }
                out
            })
        };
        for (id, outcome) in results {
            if result.stopped || result.limited {
                break;
            }
            let before = result.nodes.len();
            match outcome {
                Ok(batch) => result.commit_dir(id, batch, &mut seen),
                Err(_) => {
                    if id == 0 {
                        return Err("无法读取目录，请选择其他位置。");
                    }
                    result.missed += 1;
                    result.nodes[id].flags |= PROTECTED | INCOMPLETE;
                }
            }
            totals.extend(&result.nodes[before..]);
        }
        if tick.elapsed().as_millis() > 130 {
            if work.show_map.load(std::sync::atomic::Ordering::Relaxed)
                && frame.is_none_or(|t| t.elapsed().as_millis() >= 320)
                && !result.stopped
            {
                if let Some(view) = totals.snapshot(&result) {
                    if let Ok(mut slot) = work.overview.try_lock() {
                        *slot = Some(view);
                    }
                    frame = Some(Instant::now());
                }
            }
            work.progress(result.nodes.len() as u64, result.missed as u64);
            tick = Instant::now()
        }
    }
    drop(seen);
    aggregate(&mut result);
    Ok(result)
}
fn aggregate(result: &mut Index) {
    for i in (1..result.nodes.len()).rev() {
        let parent = result.nodes[i].parent();
        if !result.nodes[i].complete() || result.nodes[i].protected() {
            result.nodes[parent].flags |= INCOMPLETE;
        }
        result.nodes[parent].size = result.nodes[parent]
            .size
            .saturating_add(result.nodes[i].size);
        result.nodes[parent].used = result.nodes[parent]
            .used
            .saturating_add(result.nodes[i].used)
    }
}

#[cfg(test)]
impl Index {
    pub(super) fn fixture_scanning_drive() -> Index {
        let gib = 1024u64 * MIB;
        let root = Node {
            parent: 0,
            branch: 0,
            offset: 0,
            length: 3,
            flags: DIR | INCOMPLETE,
            first: 1,
            count: 4,
            size: 0,
            used: 610 * gib,
            number: 0,
            modified: 0,
            created: 0,
        };
        let volume = Volume {
            path: r"C:\".into(),
            display: "本地磁盘".into(),
            capacity: 1000 * gib,
            free: 300 * gib,
            serial: 0,
            fast: true,
        };
        let mut tree = Index {
            names: volume.label().encode_utf16().collect(),
            volume,
            nodes: vec![root.clone()],
            limited: true,
            stopped: false,
            additions: Default::default(),
            missed: 0,
        };
        for (title, g) in [
            ("Users", 420),
            ("Games", 120),
            ("Windows", 50),
            ("Program Files", 20),
        ] {
            let offset = tree.names.len();
            tree.names.extend(title.encode_utf16());
            tree.nodes.push(Node {
                offset: offset as u32,
                length: (tree.names.len() - offset) as u16,
                used: g * gib,
                first: 0,
                count: 0,
                branch: tree.nodes.len() as u32,
                ..root.clone()
            });
        }
        tree
    }
    pub(super) fn fixture_overview(&self) -> Index {
        let mut counters = Totals::default();
        for row in self.nodes.iter().filter(|n| !n.dir()) {
            counters.extend(std::slice::from_ref(row));
        }
        counters.snapshot(self).unwrap()
    }
}
