//! A save dialog is the only place that may authorize replacement. A plain
//! path always means create new, including commands from other modules.
use super::super::store::island::recent::Saved;
use super::super::{disk::scan::FileRef, store::move_path};
use super::*;
use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, ReplaceFileW, MOVEFILE_WRITE_THROUGH};

const STALE: &str = "目标文件已变化，请重新选择保存位置。";
const BUSY: &str = "未能保存，请检查文件是否被占用或换个位置。";

pub struct SaveTarget {
    path: PathBuf,
    overwrite: Option<FileRef>,
    session: std::sync::Weak<Saved>,
}
impl From<PathBuf> for SaveTarget {
    fn from(path: PathBuf) -> Self {
        Self {
            path,
            overwrite: None,
            session: Default::default(),
        }
    }
}
impl SaveTarget {
    pub(in super::super) fn from_dialog(path: PathBuf, confirmed: Option<FileRef>) -> Self {
        let overwrite = confirmed.filter(|prior| {
            prior
                .path
                .as_os_str()
                .eq_ignore_ascii_case(path.as_os_str())
        });
        Self {
            path,
            overwrite,
            session: Default::default(),
        }
    }
    pub(in super::super) fn offer_to(mut self, session: &std::sync::Arc<Saved>) -> Self {
        self.session = std::sync::Arc::downgrade(session);
        self
    }
    pub(in super::super) fn private(mut self) -> Self {
        self.session = std::sync::Weak::new();
        self
    }
    pub(in super::super) fn copy_from(
        &self,
        source: &Path,
        limit: u64,
        verify: impl FnOnce(u64, &str) -> Result<()>,
    ) -> Result<()> {
        self.stage(Some(source), |temp, tx| {
            let (n, hash) = copy(source, temp, limit, tx)?;
            verify(n, &hash)
        })
    }
    pub(in super::super) fn path(&self) -> &Path {
        &self.path
    }
    pub(in super::super) fn write(
        &self,
        data: &[u8],
        current: impl FnOnce() -> bool,
    ) -> Result<()> {
        self.stage(None, |temp, tx| {
            let mut out = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(temp)
                .map_err(|_| BUSY)?;
            tx.created.push(temp.to_owned());
            out.write_all(data)
                .and_then(|_| out.sync_all())
                .map_err(|_| BUSY)?;
            if !current() {
                return Err("保存已中止。");
            }
            Ok(())
        })
    }
    fn stage(
        &self,
        source: Option<&Path>,
        write: impl FnOnce(&Path, &mut Transaction) -> Result<()>,
    ) -> Result<()> {
        if !self.path.is_absolute()
            || !self
                .path
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| leaf(s) && !reserved(s))
        {
            return Err("请选择有效的文件名。");
        }
        if let Some(old) = self.overwrite.as_ref() {
            old.check().map_err(|_| STALE)?;
            if let Some(source) = source {
                let original = FileRef::from_path(source.to_owned(), false).ok_or(IO)?;
                if old.serial == original.serial && old.stamp.number == original.stamp.number {
                    return Err("这是原文件，请换个名称或位置。");
                }
            }
        } else if self.path.try_exists().map_err(|_| BUSY)? {
            return Err("目标文件已存在，请重新选择。");
        }
        // Stage on the destination volume. A failed read, late hash error,
        // or cancellation must never truncate the user's previous copy.
        let staged = self
            .path
            .with_file_name(format!("~mori-{}.tmp", draft::id().ok_or(IO)?));
        let mut tx = Transaction::default();
        write(&staged, &mut tx)?;
        let src = move_path(&staged);
        let dest = move_path(&self.path);
        let ok = if let Some(old) = self.overwrite.as_ref() {
            // Recheck the exact volume, file number, size, write time and
            // link count after a potentially long transfer.
            let _current = old.check().map_err(|_| STALE)?;
            unsafe {
                ReplaceFileW(
                    dest.as_ptr(),
                    src.as_ptr(),
                    null(),
                    0,
                    null_mut(),
                    null_mut(),
                )
            }
        } else {
            unsafe { MoveFileExW(src.as_ptr(), dest.as_ptr(), MOVEFILE_WRITE_THROUGH) }
        };
        if ok == 0 {
            return Err(BUSY);
        }
        tx.commit();
        Saved::report(&self.session, &self.path);
        Ok(())
    }
}

#[test]
fn save_as_preserves_the_previous_copy_until_verified() {
    let root = std::env::temp_dir().join(format!("mori-output-{}", draft::id().unwrap()));
    fs::create_dir(&root).unwrap();
    let original = root.join("原件.txt");
    let dest = root.join("报告（副本）.txt");
    fs::write(&original, b"copy").unwrap();
    fs::write(&dest, b"previous").unwrap();
    let ordinary = SaveTarget::from(dest.clone());
    assert!(ordinary.copy_from(&original, 400, |_, _| Ok(())).is_err());
    let approve = || {
        SaveTarget::from_dialog(
            dest.clone(),
            Some(FileRef::from_path(dest.clone(), false).unwrap()),
        )
    };
    assert!(approve()
        .copy_from(&original, 400, |_, _| Err("校验失败"))
        .is_err());
    assert_eq!(fs::read(&dest).unwrap(), b"previous");
    assert!(approve()
        .copy_from(&original, 400, |_, _| {
            fs::write(&dest, b"newer").unwrap();
            Ok(())
        })
        .is_err());
    assert_eq!(fs::read(&dest).unwrap(), b"newer");
    let other = SaveTarget::from_dialog(original.clone(), FileRef::from_path(dest.clone(), false));
    assert!(other.copy_from(&dest, 400, |_, _| Ok(())).is_err());
    assert!(approve().copy_from(&dest, 400, |_, _| Ok(())).is_err());
    approve()
        .copy_from(&original, 400, |n, _| {
            assert_eq!(n, 4);
            Ok(())
        })
        .unwrap();
    assert_eq!(fs::read(&dest).unwrap(), b"copy");
    assert_eq!(fs::read(&original).unwrap(), b"copy");
    assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
    fs::remove_dir_all(root).unwrap()
}
