//! Phone originals staged for a Windows drop or CF_HDROP copy. Readers
//! can outlive a successful drop. A preview that wasn't handed off still
//! expires with the last reader. No scan of the user's temporary directory.
use super::*;
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
};
use windows_sys::Win32::Storage::FileSystem::*;

const MARKER: &str = ".mori-copy.bin";
fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
struct Key(u32, u64);
fn identity(file: &File, folder: bool) -> io::Result<Key> {
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0
        || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0) != folder
        || !folder && info.nNumberOfLinks != 1
    {
        return Err(invalid());
    }
    let index = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
    if index == 0 {
        return Err(invalid());
    }
    Ok(Key(info.dwVolumeSerialNumber, index))
}

fn pin(path: &Path) -> io::Result<File> {
    let dir = OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    identity(&dir, true)?;
    Ok(dir)
}
fn inspect(path: &Path, delete: bool) -> io::Result<File> {
    let file = OpenOptions::new()
        .access_mode(FILE_GENERIC_READ | if delete { DELETE } else { 0 })
        .share_mode(if delete {
            0
        } else {
            FILE_SHARE_READ | FILE_SHARE_WRITE
        })
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    identity(&file, false)?;
    Ok(file)
}
fn retire(file: File) -> io::Result<()> {
    let flag = FILE_DISPOSITION_INFO { DeleteFile: 1 };
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            &flag as *const _ as _,
            std::mem::size_of_val(&flag) as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
pub(in super::super) struct CopyRecord {
    version: u8,
    id: String,
    name: String,
    folder: Key,
    file: Key,
    pub size: u64,
    written: u64,
    pub(super) expires: i64,
}
impl CopyRecord {
    fn check(&self, file: &File) -> io::Result<()> {
        let meta = file.metadata()?;
        if self.size != meta.len()
            || self.written != meta.last_write_time()
            || identity(file, false)? != self.file
        {
            return Err(invalid());
        }
        Ok(())
    }
    pub(super) fn folder_path(&self, root: &Path) -> PathBuf {
        root.join(&self.id)
    }
    fn verified(&self, dir: &Path) -> io::Result<()> {
        let mut found = 0;
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            if name != MARKER && name != self.name.as_str() || !documents::regular(&entry.path()) {
                return Err(invalid());
            }
            found += 1;
        }
        if found != 2 {
            return Err(invalid());
        }
        Ok(())
    }
    fn decode(file: &File) -> io::Result<Self> {
        let mut bytes = vec![];
        file.take(16385).read_to_end(&mut bytes)?;
        if bytes.len() > 16384 {
            return Err(invalid());
        }
        let ticket: Self =
            serde_json::from_slice(&store::protect(&mut bytes, false)?).map_err(|_| invalid())?;
        if ticket.version != 1
            || !documents::leaf(&ticket.name)
            || ticket.name.eq_ignore_ascii_case(MARKER)
            || !scoped(&ticket.id)
        {
            return Err(invalid());
        }
        Ok(ticket)
    }
    pub(super) fn remove(&self, root: &Path, allowed: &impl Fn() -> bool) -> io::Result<()> {
        let _root = pin(root)?;
        let dir = self.folder_path(root);
        let hold = pin(&dir)?;
        if identity(&hold, true)? != self.folder {
            return Err(invalid());
        }
        // The marker is held without delete-sharing by every active lease.
        // Both identities and the directory contents must still match the
        // exact snapshot shown before confirmation.
        let marker = inspect(&dir.join(MARKER), true)?;
        if &Self::decode(&marker)? != self {
            return Err(invalid());
        }
        let file = inspect(&dir.join(&self.name), true)?;
        self.check(&file)?;
        self.verified(&dir)?;
        if !allowed() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        retire(file)?;
        retire(marker)?;
        drop(hold);
        let _ = fs::remove_dir(dir);
        Ok(())
    }
}

/// Journal entries refer to private outgoing copies. A file changed outside
/// Mori, a hardlink, or a redirected directory must not be retired as one.
pub(super) fn retire_sent(
    root: &Path,
    job: &Job,
    allowed: impl Fn() -> bool,
    keep: impl FnOnce(&Path, &File) -> io::Result<bool>,
) -> io::Result<()> {
    if job.inbound || !super::id(&job.id) || !super::name(&job.name) || !super::hash(&job.hash) {
        return Err(invalid());
    }
    let sent = root.join("Sent");
    let dir = sent.join(&job.id);
    let _root = pin(root)?;
    let _sent = pin(&sent)?;
    let hold = pin(&dir)?;
    let path = dir.join(&job.name);
    let mut file = inspect(&path, true)?;
    if file.metadata()?.len() != job.size {
        return Err(invalid());
    }
    let mut hash = protocol::Digest::new().map_err(|_| invalid())?;
    let mut chunk = [0u8; 65536];
    loop {
        if !allowed() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let count = file.read(&mut chunk)?;
        if count == 0 {
            break;
        }
        hash.add(&chunk[..count]).map_err(|_| invalid())?;
    }
    if !hash
        .finish()
        .map_err(|_| invalid())?
        .eq_ignore_ascii_case(&job.hash)
        || !allowed()
    {
        return Err(invalid());
    }
    if keep(&path, &file)? {
        drop(file);
    } else {
        if !allowed() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        retire(file)?;
    }
    drop(hold);
    let _ = fs::remove_dir(dir);
    Ok(())
}

fn scoped(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) fn snapshot(root: &Path, allowed: &impl Fn() -> bool) -> io::Result<Vec<CopyRecord>> {
    if !root.try_exists()? {
        return Ok(vec![]);
    }
    let _root = pin(root)?;
    let mut records = vec![];
    for entry in fs::read_dir(root)? {
        if !allowed() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let entry = entry?;
        let Some(id) = entry
            .file_name()
            .to_str()
            .filter(|s| scoped(s))
            .map(str::to_owned)
        else {
            continue;
        };
        let folder = entry.path();
        let read = || -> io::Result<CopyRecord> {
            let guard = pin(&folder)?;
            let ticket = CopyRecord::decode(&inspect(&folder.join(MARKER), false)?)?;
            if ticket.id != id || ticket.folder != identity(&guard, true)? {
                return Err(invalid());
            }
            ticket.check(&inspect(&folder.join(&ticket.name), false)?)?;
            Ok(ticket)
        };
        if let Ok(ticket) = read() {
            records.push(ticket)
        }
    }
    Ok(records)
}

pub(in super::super) struct TempFile {
    pub path: PathBuf,
    marker: Option<File>,
    key: Key,
    hint: Key,
    published: AtomicBool,
}
impl Hub {
    pub(in super::super) fn temporary(&self, name: &str) -> io::Result<(TempFile, File)> {
        if !super::name(name)
            || name.eq_ignore_ascii_case(MARKER)
            || self.retired.load(Ordering::Acquire)
        {
            return Err(invalid());
        }
        let root = &self.cache_root;
        documents::safe_dir(root).map_err(|_| invalid())?;
        let _root = pin(root)?;
        let dir = root.join(draft::id().ok_or_else(invalid)?);
        fs::create_dir(&dir)?;
        let _dir = pin(&dir)?;
        let path = dir.join(name);
        let marker = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(FILE_SHARE_READ)
            .open(dir.join(MARKER))?;
        let output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .open(&path)?;
        let lease = TempFile {
            path,
            key: identity(&output, false)?,
            hint: identity(&marker, false)?,
            marker: Some(marker),
            published: AtomicBool::new(false),
        };
        Ok((lease, output))
    }
}
impl TempFile {
    pub fn finish(&mut self, output: File, size: u64, drag: bool) -> io::Result<()> {
        if identity(&output, false)? != self.key || output.metadata()?.len() != size {
            return Err(invalid());
        }
        // NTFS finalises the last-write timestamp on closing the writer.
        drop(output);
        let folder = self.path.parent().ok_or_else(invalid)?;
        let _root = pin(folder.parent().ok_or_else(invalid)?)?;
        let dir = pin(folder)?;
        let file = inspect(&self.path, false)?;
        let ticket = CopyRecord {
            version: 1,
            id: folder
                .file_name()
                .and_then(|v| v.to_str())
                .ok_or_else(invalid)?
                .into(),
            name: self
                .path
                .file_name()
                .and_then(|v| v.to_str())
                .ok_or_else(invalid)?
                .into(),
            file: self.key.clone(),
            folder: identity(&dir, true)?,
            size,
            written: file.metadata()?.last_write_time(),
            expires: planner::now().saturating_add(if drag { 600_000 } else { 86_400_000 }),
        };
        ticket.check(&file)?;
        let mut data = serde_json::to_vec(&ticket).map_err(|_| invalid())?;
        let bytes = store::protect(&mut data, true)?;
        let marker = self.marker.as_mut().ok_or_else(invalid)?;
        marker.write_all(&bytes)?;
        marker.flush()
    }
    pub fn publish(&self) {
        self.published.store(true, Ordering::Release)
    }
}
impl Drop for TempFile {
    fn drop(&mut self) {
        self.marker.take();
        if self.published.load(Ordering::Acquire) {
            return;
        }
        let Some(folder) = self.path.parent() else {
            return;
        };
        let Some(root) = folder.parent() else { return };
        let (Ok(root_lease), Ok(dir_lease)) = (pin(root), pin(folder)) else {
            return;
        };
        for (path, key) in [(&self.path, &self.key), (&folder.join(MARKER), &self.hint)] {
            match inspect(path, true) {
                Ok(file) if identity(&file, false).as_ref().ok() == Some(key) => {
                    if retire(file).is_err() {
                        return;
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                _ => return,
            }
        }
        drop(dir_lease);
        let _ = fs::remove_dir(folder);
        drop(root_lease);
        let _ = fs::remove_dir(root);
    }
}
