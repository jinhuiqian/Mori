//! Every read is shared and every destination uses CREATE_NEW. Never follow
//! junctions, symlinks, streams or paths supplied by an unchecked manifest.
use super::*;
use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
    },
    path::{Component, Prefix},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
};

pub(in crate::workspace::desktop) fn plain(path: &Path) -> Result<bool> {
    let mut parts = path.components();
    if !matches!(parts.next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)|Prefix::VerbatimDisk(_)))
        || parts.next() != Some(Component::RootDir)
        || parts.any(|v| !matches!(v,Component::Normal(n) if !n.encode_wide().any(|u|u==58)))
    {
        return Err(PATH);
    }
    for parent in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        match fs::symlink_metadata(parent) {
            Ok(meta) if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            _ => return Err(PATH),
        }
    }
    Ok(true)
}
fn relative(path: &Path) -> bool {
    path.components()
        .all(|c| matches!(c,Component::Normal(n) if n.to_str().is_some_and(documents::leaf)))
}
pub(super) fn create(dir: &Path) -> Result<()> {
    if !plain(dir)? {
        fs::create_dir_all(dir).map_err(|_| WRITE)?;
    }
    if !plain(dir)? || !dir.is_dir() {
        return Err(PATH);
    }
    Ok(())
}
fn writer(path: &Path) -> Result<File> {
    create(path.parent().ok_or(PATH)?)?;
    OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(|_| WRITE)
}
pub(super) fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut f = writer(path)?;
    f.write_all(bytes)
        .and_then(|_| f.sync_all())
        .map_err(|_| WRITE)
}
pub(super) fn sealed(path: &Path, value: &Value) -> Result<()> {
    let mut bytes = Zeroizing::new(serde_json::to_vec(value).map_err(|_| WRITE)?);
    write(path, &store::protect(&mut bytes, true).map_err(|_| WRITE)?)
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp(u64, u64, u64, u32);
fn stamp(path: &Path) -> Result<Option<Stamp>> {
    if !plain(path)? {
        return Ok(None);
    }
    let m = fs::symlink_metadata(path).map_err(|_| READ)?;
    Ok(Some(Stamp(
        m.len(),
        m.creation_time(),
        m.last_write_time(),
        m.file_attributes(),
    )))
}
pub(super) struct Snapshot {
    pub root: PathBuf,
    seen: BTreeMap<PathBuf, Option<Stamp>>,
    pub files: usize,
    pub bytes: u64,
}
impl Snapshot {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_owned(),
            seen: BTreeMap::new(),
            files: 0,
            bytes: 0,
        }
    }
    fn path(&self, rel: &Path) -> Result<PathBuf> {
        if !relative(rel) {
            return Err(PATH);
        }
        Ok(self.root.join(rel))
    }
    pub fn watch(&mut self, path: &Path) -> Result<bool> {
        let state = stamp(path)?;
        if self.seen.len() > 100000 {
            return Err(READ);
        }
        if self
            .seen
            .insert(path.to_owned(), state)
            .is_some_and(|old| old != state)
        {
            return Err(CHANGED);
        }
        Ok(state.is_some())
    }
    pub fn unchanged(&self) -> Result<()> {
        for (file, old) in &self.seen {
            if stamp(file)? != *old {
                return Err(CHANGED);
            }
        }
        Ok(())
    }
    pub fn entries(&mut self, dir: &Path) -> Result<Option<Vec<PathBuf>>> {
        let path = self.path(dir)?;
        if !self.watch(&path)? {
            return Ok(None);
        }
        let mut out = Vec::new();
        for entry in fs::read_dir(path).map_err(|_| READ)? {
            let e = entry.map_err(|_| READ)?;
            let rel = dir.join(e.file_name());
            if !relative(&rel) || !plain(&e.path())? || out.len() >= 30000 {
                return Err(PATH);
            }
            out.push(rel);
        }
        out.sort();
        Ok(Some(out))
    }
    fn open(&mut self, path: &Path, limit: u64) -> Result<Option<File>> {
        if !self.watch(path)? {
            return Ok(None);
        }
        let f = OpenOptions::new()
            .read(true)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .map_err(|_| READ)?;
        let m = f.metadata().map_err(|_| READ)?;
        if !m.is_file()
            || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || m.len() > limit
        {
            return Err(READ);
        }
        Ok(Some(f))
    }
    pub fn read(&mut self, rel: &Path, limit: usize) -> Result<Option<Vec<u8>>> {
        let Some(f) = self.open(&self.path(rel)?, limit as u64)? else {
            return Ok(None);
        };
        let mut data = Vec::new();
        f.take(limit as u64 + 1)
            .read_to_end(&mut data)
            .map_err(|_| READ)?;
        if data.len() > limit {
            return Err(READ);
        }
        Ok(Some(data))
    }
    pub fn unseal(&mut self, rel: &Path, limit: usize) -> Result<Option<Zeroizing<Vec<u8>>>> {
        self.read(rel, limit)?
            .map(|mut buf| {
                store::protect(&mut buf, false)
                    .map(Zeroizing::new)
                    .map_err(|_| PRIVATE)
            })
            .transpose()
    }
    pub fn json(&mut self, rel: &Path, limit: usize) -> Result<Option<Value>> {
        self.read(rel, limit)?
            .map(|buf| {
                serde_json::from_slice(buf.strip_prefix(&[239, 187, 191]).unwrap_or(&buf))
                    .map_err(|_| INVALID)
            })
            .transpose()
    }
    pub fn copy(&mut self, rel: &Path, to: &Path, limit: u64) -> Result<bool> {
        self.copy_exact(&self.path(rel)?, to, limit, None)
    }
    pub fn copy_exact(
        &mut self,
        path: &Path,
        to: &Path,
        limit: u64,
        expected: Option<(u64, &str)>,
    ) -> Result<bool> {
        let Some(mut input) = self.open(path, limit)? else {
            return Ok(false);
        };
        let mut out = writer(to)?;
        let mut buf = vec![0u8; 128 << 10];
        let mut count = 0;
        let mut sha = ring::digest::Context::new(&ring::digest::SHA256);
        loop {
            let n = input.read(&mut buf).map_err(|_| READ)?;
            if n == 0 {
                break;
            }
            count += n as u64;
            if count > limit {
                return Err(CHANGED);
            }
            sha.update(&buf[..n]);
            out.write_all(&buf[..n]).map_err(|_| WRITE)?;
        }
        out.sync_all().map_err(|_| WRITE)?;
        if count != input.metadata().map_err(|_| READ)?.len() {
            return Err(CHANGED);
        }
        if let Some((size, hash)) = expected {
            let actual = sha
                .finish()
                .as_ref()
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect::<String>();
            if size != count || !hash.eq_ignore_ascii_case(&actual) {
                return Err(INVALID);
            }
        }
        self.files += 1;
        self.bytes += count;
        Ok(true)
    }
}
