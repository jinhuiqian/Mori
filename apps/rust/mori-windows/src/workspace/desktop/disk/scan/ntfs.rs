//! Windows QUERY_FILE_LAYOUT metadata, never file contents. The elevated
//! process only forwards pages. Parsing, classification, pausing, painting,
//! and every later operation run with the normal desktop token.
use super::*;
use std::{collections::VecDeque, io::Read, sync::atomic::Ordering, time::Duration};
mod reader;
pub(crate) use reader::{worker, ARG};
#[cfg(test)]
mod tests;

const PAGE: usize = 4 << 20;
const BAD: &str = "磁盘快扫数据不完整，请重新扫描。";
const LOST: &str = "磁盘快扫已中断，请重试。";
const CANCEL: &str = "扫描已停止。";
const UNAVAILABLE: &str = "此磁盘暂时无法快扫。";
const FILE_HEADER: usize = 40;
const NAME_HEADER: usize = 24;
const STREAM_HEADER: usize = 48;
const EMPTY: u32 = u32::MAX;

pub(super) fn drive_letter(root: &Path) -> Option<u8> {
    let s = root.to_str()?.as_bytes();
    (s.len() == 3 && s[0].is_ascii_alphabetic() && &s[1..] == b":\\")
        .then(|| s[0].to_ascii_uppercase())
}
fn u32_at(buf: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        buf.get(at..at + 4)
            .ok_or(BAD)?
            .try_into()
            .map_err(|_| BAD)?,
    ))
}
fn u64_at(buf: &[u8], at: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(
        buf.get(at..at + 8)
            .ok_or(BAD)?
            .try_into()
            .map_err(|_| BAD)?,
    ))
}
fn next(buf: &[u8], at: usize, min: usize, need: usize) -> Result<usize> {
    let off = u32_at(buf, at)? as usize;
    if off != 0 && (off < min || off.saturating_add(need) > buf.len()) {
        return Err(BAD);
    }
    Ok(off)
}
fn string(buf: &[u8], at: usize, start: usize) -> Result<&[u8]> {
    let len = u32_at(buf, at)? as usize;
    if len % 2 != 0 {
        return Err(BAD);
    }
    buf.get(start..start + len).ok_or(BAD)
}
fn utf16(s: &[u8]) -> impl Iterator<Item = u16> + '_ {
    s.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]]))
}
fn safe_leaf(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && bytes.len() <= 510
        && !matches!(utf16(bytes).last(), Some(32 | 46))
        && !utf16(bytes)
            .any(|ch| matches!(ch, 0..=31 | 34 | 42 | 47 | 58 | 60 | 62 | 63 | 92 | 124))
}
#[derive(Default)]
struct Allocation {
    bytes: u64,
    used: u64,
    primary: bool,
}
fn streams(record: &[u8]) -> Result<Allocation> {
    let mut result = Allocation::default();
    let mut offset = next(record, 28, FILE_HEADER, STREAM_HEADER)?;
    while offset != 0 {
        let tail = &record[offset..];
        let delta = next(tail, 4, STREAM_HEADER, STREAM_HEADER)?;
        let stream = if delta == 0 { tail } else { &tail[..delta] };
        if u32_at(stream, 36)? == 0x80 {
            if !matches!(u32_at(stream, 0)?, 1 | 2) {
                return Err(BAD);
            }
            let name = string(stream, 44, STREAM_HEADER)?;
            let used = u64_at(stream, 16)?;
            let bytes = u64_at(stream, 24)?;
            if (used | bytes) > i64::MAX as u64 {
                return Err(BAD);
            }
            result.used = result
                .used
                .checked_add(used)
                .filter(|n| *n <= i64::MAX as u64)
                .ok_or(BAD)?;
            if name.is_empty() || utf16(name).eq("::$DATA".encode_utf16()) {
                if result.primary {
                    return Err(BAD);
                }
                result.primary = true;
                result.bytes = bytes;
            }
        }
        if delta == 0 {
            break;
        }
        offset += delta;
    }
    Ok(result)
}

/// Before ordering, a node's 'branch' links the next sibling, not a
/// separate heap allocation. A directory can arrive after any of its files.
#[derive(Default)]
struct Children {
    first: u32,
    last: u32,
    directory: u32,
    parent: u64,
    direct: u64,
}
struct Layout {
    index: Index,
    root: u64,
    groups: HashMap<u64, Children>,
}
impl Layout {
    fn new(index: Index) -> Self {
        let root = index.nodes[0].number;
        Self {
            index,
            root,
            groups: HashMap::new(),
        }
    }
    fn page(&mut self, buf: &[u8], job: &Work) -> Result<()> {
        let n = u32_at(buf, 0)? as usize;
        if n == 0 || n > buf.len() / FILE_HEADER {
            return Err(BAD);
        }
        let mut offset = next(buf, 4, 16, FILE_HEADER)?;
        if offset == 0 {
            return Err(BAD);
        }
        for i in 0..n {
            if i % 256 == 0 && !job.checkpoint() {
                return Err(CANCEL);
            }
            let tail = &buf[offset..];
            let delta = next(tail, 4, FILE_HEADER, FILE_HEADER)?;
            if (delta == 0) != (i + 1 == n) {
                return Err(BAD);
            }
            self.record(if delta == 0 { tail } else { &tail[..delta] })?;
            if self.index.limited {
                break;
            }
            offset += delta;
        }
        Ok(())
    }
    fn record(&mut self, record: &[u8]) -> Result<()> {
        if u32_at(record, 0)? != 1 {
            return Err(BAD);
        }
        let number = u64_at(record, 16)?;
        if number == self.root || (number & 0x0000_ffff_ffff_ffff) < 16 {
            return Ok(());
        }
        let attr = u32_at(record, 12)?;
        let folder = attr & FILE_ATTRIBUTE_DIRECTORY != 0;
        let mut name = next(record, 24, FILE_HEADER, NAME_HEADER)?;
        if name == 0 {
            return Ok(());
        }
        let extra = next(record, 32, FILE_HEADER, 24)?;
        let (created, modified) = if extra > 0 {
            (
                u64_at(record, extra)? as i64,
                u64_at(record, extra + 16)? as i64,
            )
        } else {
            (0, 0)
        };
        let allocation = if folder {
            Allocation::default()
        } else {
            streams(record)?
        };
        let mut initial = None;
        while name != 0 {
            let tail = &record[name..];
            let delta = next(tail, 0, NAME_HEADER, NAME_HEADER)?;
            let entry = if delta == 0 { tail } else { &tail[..delta] };
            let flags = u32_at(entry, 4)?;
            // Skip 8.3 aliases, not primary names that happen to fit 8.3.
            if flags & 2 == 0 || flags & 1 != 0 {
                let value = string(entry, 16, NAME_HEADER)?;
                let parent = u64_at(entry, 8)?;
                if !safe_leaf(value) || parent == 0 || parent == number {
                    return Err(BAD);
                }
                // A directory may create both its own and its parent's group.
                if !self.index.reserve_record(value.len() / 2, true)
                    || self.groups.try_reserve(1 + usize::from(folder)).is_err()
                {
                    self.index.limited = true;
                    return Ok(());
                }
                let id = self.index.nodes.len() as u32;
                let mut protected = if folder { DIR } else { 0 };
                // Do not load offline files or follow reparse points. Keep
                // unverifiable allocations out of the cleanup candidates.
                if attr & (FILE_ATTRIBUTE_SYSTEM | OFFLINE) != 0
                    || extra == 0
                    || !folder
                        && (!allocation.primary
                            || attr
                                & (FILE_ATTRIBUTE_READONLY
                                    | FILE_ATTRIBUTE_ENCRYPTED
                                    | FILE_ATTRIBUTE_SPARSE_FILE
                                    | FILE_ATTRIBUTE_COMPRESSED)
                                != 0)
                {
                    protected |= PROTECTED;
                }
                if attr & OFFLINE != 0 || extra == 0 || !folder && !allocation.primary {
                    self.index.missed += 1;
                    protected |= INCOMPLETE;
                }
                if folder {
                    let group = self.groups.entry(number).or_default();
                    if group.directory != 0 {
                        return Err(BAD);
                    }
                    group.directory = id;
                    group.parent = parent;
                }
                let mut used = allocation.used;
                if let Some(first) = initial {
                    self.index.nodes[first as usize].flags |= SHARED;
                    protected |= SHARED;
                    used = 0;
                } else {
                    initial = Some(id);
                }
                let children = self.groups.entry(parent).or_default();
                if children.first == 0 {
                    children.first = id;
                } else {
                    self.index.nodes[children.last as usize].branch = id;
                }
                children.last = id;
                children.direct = children.direct.saturating_add(used);
                self.index.nodes.push(Node {
                    parent: EMPTY,
                    offset: self.index.names.len() as u32,
                    length: (value.len() / 2) as u16,
                    flags: protected,
                    first: 0,
                    count: 0,
                    branch: 0,
                    size: allocation.bytes,
                    used,
                    number,
                    created,
                    modified,
                });
                self.index.names.extend(utf16(value));
            }
            if delta == 0 {
                break;
            }
            name += delta;
        }
        Ok(())
    }

    // Only root children, stripped of file identities. Incomplete ancestry
    // is left out until the next page arrives. Never duplicate the file list.
    fn preview(&self) -> Option<Index> {
        let mut at = self.groups.get(&self.root)?.first;
        let mut result = Index {
            volume: self.index.volume.clone(),
            nodes: vec![self.index.nodes[0].clone()],
            names: self.index.name(0).to_vec(),
            additions: Default::default(),
            missed: self.index.missed,
            limited: true,
            stopped: false,
        };
        let mut branches = HashMap::new();
        let mut acc = Totals::default();
        while at != 0 {
            let src = &self.index.nodes[at as usize];
            result.nodes[0].count += 1;
            if result.nodes.len() <= PREVIEW_ENTRIES {
                let mut row = src.clone();
                row.offset = result.names.len() as u32;
                row.parent = 0;
                row.branch = result.nodes.len() as u32;
                result.names.extend_from_slice(self.index.name(at as usize));
                if src.dir() {
                    branches.insert(src.number, result.nodes.len());
                }
                acc.bytes[result.nodes.len()] = src.used;
                result.nodes.push(row);
            } else {
                acc.bytes[0] = acc.bytes[0].saturating_add(src.used);
            }
            at = src.branch;
        }
        result.nodes[0].first = 1;
        for (&key, g) in &self.groups {
            if key == self.root || g.direct == 0 {
                continue;
            }
            let mut current = key;
            for _ in 0..96 {
                let Some(folder) = self.groups.get(&current) else {
                    break;
                };
                if folder.parent == self.root {
                    let i = branches.get(&current).copied().unwrap_or(0);
                    acc.bytes[i] = acc.bytes[i].saturating_add(g.direct);
                    break;
                }
                if folder.parent == 0 {
                    break;
                }
                current = folder.parent;
            }
        }
        acc.total = acc.bytes.iter().copied().fold(0u64, u64::saturating_add);
        acc.snapshot(&result)
    }
    fn finish(mut self, work: &Work) -> Result<Index> {
        if !self.groups.contains_key(&self.root) {
            return Err(BAD);
        }
        let rows = &mut self.index.nodes;
        let mut queue = VecDeque::from([(0u32, 0u32)]);
        let mut output = 1u32;
        while let Some((id, position)) = queue.pop_front() {
            if !work.checkpoint() {
                return Err(CANCEL);
            }
            let dir = &mut rows[id as usize];
            let Some(group) = self.groups.remove(&dir.number) else {
                continue;
            };
            if dir.flags & INCOMPLETE != 0 {
                continue;
            }
            let locked = dir.protected();
            dir.first = output;
            let mut at = group.first;
            while at != 0 {
                let child = &mut rows[at as usize];
                if child.parent != EMPTY {
                    return Err(BAD);
                }
                let next = child.branch;
                if locked {
                    child.flags |= PROTECTED;
                }
                child.parent = position;
                child.branch = output;
                if child.dir() {
                    queue.push_back((at, output));
                }
                output += 1;
                at = next;
            }
            rows[id as usize].count = output - rows[id as usize].first;
        }
        drop(self.groups);
        let lost = rows.len() - output as usize;
        if lost > 0 {
            self.index.missed += lost;
            rows[0].flags |= INCOMPLETE;
        }
        // Reorder in place. A second array of all NTFS records would be
        // larger than the renderer on a machine with a large working tree.
        for i in 1..rows.len() {
            if i % 4096 == 0 && !work.checkpoint() {
                return Err(CANCEL);
            }
            while rows[i].parent != EMPTY && rows[i].branch != i as u32 {
                let to = rows[i].branch as usize;
                if to == 0
                    || to >= output as usize
                    || rows[to].branch as usize == to && rows[to].parent != EMPTY
                {
                    return Err(BAD);
                }
                rows.swap(i, to);
            }
        }
        rows.truncate(output as usize);
        for i in 1..rows.len() {
            let parent = rows[i].parent();
            if parent >= i {
                return Err(BAD);
            }
            rows[i].branch = if parent == 0 {
                i as u32
            } else {
                rows[parent].branch
            };
        }
        aggregate(&mut self.index);
        Ok(self.index)
    }
}

fn consume(mut source: impl Read, index: Index, work: &Work) -> Result<Index> {
    let mut layout = Layout::new(index);
    let mut size = [0; 4];
    let mut buf = Vec::new();
    let mut tick = Instant::now();
    let mut preview = tick;
    loop {
        if !work.checkpoint() {
            if !work.keep_partial.load(Ordering::Acquire) {
                return Err(CANCEL);
            }
            layout.index.stopped = true;
            break;
        }
        source.read_exact(&mut size).map_err(|_| LOST)?;
        let n = u32::from_le_bytes(size) as usize;
        if n == 0 {
            break;
        }
        if n == u32::MAX as usize {
            return Err(UNAVAILABLE);
        }
        if !(16..=PAGE).contains(&n) {
            return Err(BAD);
        }
        buf.resize(n, 0);
        source.read_exact(&mut buf).map_err(|_| LOST)?;
        if let Err(reason) = layout.page(&buf, work) {
            if reason == CANCEL && work.keep_partial.load(Ordering::Acquire) {
                layout.index.stopped = true;
                break;
            }
            return Err(reason);
        }
        if layout.index.limited {
            break;
        }
        if tick.elapsed() >= Duration::from_millis(130) {
            if work.show_map.load(Ordering::Acquire)
                && preview.elapsed() >= Duration::from_millis(450)
            {
                if let Some(snapshot) = layout.preview() {
                    if let Ok(mut last) = work.overview.try_lock() {
                        *last = Some(snapshot);
                    }
                }
                preview = Instant::now();
            }
            work.progress(layout.index.nodes.len() as u64, layout.index.missed as u64);
            tick = Instant::now();
        }
    }
    drop(source);
    drop(buf);
    if layout.index.stopped {
        if !layout.groups.contains_key(&layout.root) {
            return Err(CANCEL);
        }
        // This receiver is still attached for an explicit Stop. Stale jobs
        // instead return immediately, without materialising abandoned rows.
        layout.finish(&Work::new(0))
    } else {
        layout.finish(work)
    }
}
pub(in super::super) fn scan(volume: Volume, work: &Work) -> Result<Index> {
    let drive = drive_letter(&volume.path).ok_or(UNAVAILABLE)?;
    let index = root_index(volume)?;
    let id = index.nodes[0].number;
    if !index.volume.fast || id == 0 || !work.checkpoint() {
        return Err(UNAVAILABLE);
    }
    work.awaiting.store(true, Ordering::Release);
    work.wake();
    let reader = reader::open(drive, index.volume.serial, id, work);
    work.awaiting.store(false, Ordering::Release);
    work.wake();
    let result = consume(reader?, index, work)?;
    let current = information(&handle(&result.volume.path, true).map_err(|_| CHANGED)?)?;
    if current.dwVolumeSerialNumber != result.volume.serial || stamp(&current).number != id {
        return Err(CHANGED);
    }
    Ok(result)
}
