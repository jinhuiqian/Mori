//! An incoming offer pins its locally chosen folder for the life of the job.
//! Never take a directory from the phone or retarget an existing receipt.
use super::*;
use std::os::windows::{
    ffi::OsStrExt,
    fs::{MetadataExt, OpenOptionsExt},
    io::AsRawHandle,
};
use windows_sys::Win32::Storage::FileSystem::*;
const BAD: &str = "收件文件夹不可用，请重新选择。";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Folder {
    path: PathBuf,
    serial: u32,
    index: u64,
}
impl Folder {
    fn identify(path: &Path) -> Result<Self> {
        if !matches!(path.components().next(),Some(std::path::Component::Prefix(v)) if matches!(v.kind(),std::path::Prefix::Disk(_)))
            || !path.is_absolute()
            || path.to_str().is_none()
            || path
                .components()
                .any(|v| matches!(v, std::path::Component::ParentDir))
        {
            return Err(BAD);
        }
        let root = path.ancestors().last().ok_or(BAD)?;
        let drive = root
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>();
        if unsafe { GetDriveTypeW(drive.as_ptr()) } != 3 {
            return Err("请选择本机固定磁盘上的文件夹。");
        }
        for p in path.ancestors() {
            if !fs::symlink_metadata(p).is_ok_and(|m| {
                m.is_dir() && m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
            }) {
                return Err(BAD);
            }
        }
        let dir = fs::OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .map_err(|_| BAD)?;
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        if unsafe { GetFileInformationByHandle(dir.as_raw_handle(), &mut info) } == 0
            || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        {
            return Err(BAD);
        }
        let index = (info.nFileIndexHigh as u64) << 32 | info.nFileIndexLow as u64;
        if index == 0 {
            return Err(BAD);
        }
        Ok(Self {
            path: path.to_owned(),
            serial: info.dwVolumeSerialNumber,
            index,
        })
    }
    pub(super) fn same_directory(&self, other: &Self) -> bool {
        self.serial == other.serial
            && self.index == other.index
            && self
                .path
                .as_os_str()
                .eq_ignore_ascii_case(other.path.as_os_str())
    }
    pub(super) fn check(&self) -> Result<()> {
        let f = Self::identify(&self.path)?;
        if (f.serial, f.index) != (self.serial, self.index) {
            return Err(BAD);
        }
        Ok(())
    }
    pub(super) fn read(root: &Path) -> Result<Option<Self>> {
        let mut buf = match store::bounded(&root.join("destination.bin"), 128 << 10) {
            Ok(b) => b,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            _ => return Err(BAD),
        };
        let plain = store::protect(&mut buf, false).map_err(|_| BAD)?;
        serde_json::from_slice(&plain).map_err(|_| BAD)
    }
}
impl Job {
    pub(super) fn inbox(&self, root: &Path) -> PathBuf {
        self.folder
            .as_ref()
            .map(|f| f.path.clone())
            .unwrap_or_else(|| root.join("Received"))
    }
    pub(super) fn verify_folder(&self) -> Result<()> {
        if let Some(f) = &self.folder {
            f.check()?
        }
        Ok(())
    }
}
impl Hub {
    pub(super) fn destination(&self) -> Result<Option<Folder>> {
        self.inbox.lock().map_err(|_| BAD)?.clone()
    }
    pub fn custom_inbox(&self) -> bool {
        !matches!(self.destination(), Ok(None))
    }
    pub fn inbox_path(&self) -> Result<PathBuf> {
        Ok(self
            .destination()?
            .map(|v| v.path)
            .unwrap_or_else(|| self.root.join("Received")))
    }
    pub(super) fn open_inbox(&self) -> Result<PathBuf> {
        if let Some(f) = self.destination()? {
            f.check()?;
            return Ok(f.path);
        }
        documents::safe_dir(&self.root)?;
        let dir = self.root.join("Received");
        documents::safe_dir(&dir)?;
        Ok(dir)
    }
    pub fn set_inbox(&self, path: Option<PathBuf>) -> Result<()> {
        let target = match path {
            Some(path) if path != self.root.join("Received") => {
                let dir = Folder::identify(&path)?;
                let key = path.to_string_lossy().to_lowercase();
                if path.parent().is_none()
                    || path
                        .components()
                        .any(|p| p.as_os_str().eq_ignore_ascii_case("Startup"))
                    || ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)"]
                        .iter()
                        .filter_map(std::env::var_os)
                        .chain([self.root.clone().into_os_string()])
                        .any(|p| Path::new(&key).starts_with(p.to_string_lossy().to_lowercase()))
                {
                    return Err("请另选普通收件文件夹。");
                }
                Some(dir)
            }
            _ => None,
        };
        documents::safe_dir(&self.root)?;
        let mut plain = serde_json::to_vec(&target).map_err(|_| BAD)?;
        let data = store::protect(&mut plain, true).map_err(|_| IO)?;
        store::atomic(&self.root.join("destination.bin"), &data).map_err(|_| IO)?;
        *self.inbox.lock().map_err(|_| BAD)? = Ok(target);
        Ok(())
    }
}
