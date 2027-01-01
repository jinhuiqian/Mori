//! A one-generation checkpoint for local state. The platform holds the profile
//! lock (or the single Android application startup gate) for the entire call.
//! No working files are modified until an independently readable backup exists.
//! Only existing encrypted todo replicas may be replaced by schema 1.
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufReader, Read, Write};
use std::path::{Component, Path, PathBuf};

const FORMAT: &str = "mori-workspace-v1";
const MAX_DEPTH: usize = 12;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid upgrade checkpoint")
}

fn metadata(path: &Path) -> io::Result<Option<fs::Metadata>> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(invalid());
        }
    }
    if meta.is_symlink() || !(meta.is_dir() || meta.is_file()) {
        return Err(invalid());
    }
    Ok(Some(meta))
}

fn dir(path: &Path) -> io::Result<()> {
    match metadata(path)? {
        None => fs::create_dir(path),
        Some(info) if info.is_dir() => Ok(()),
        _ => Err(invalid()),
    }
}

fn require_file(path: &Path) -> io::Result<File> {
    if !metadata(path)?.is_some_and(|m| m.is_file()) {
        return Err(invalid());
    }
    File::open(path)
}

fn sync_dir(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    File::open(path)?.sync_all()?;
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn publish(from: &Path, to: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        // std also uses MoveFileExW on Windows. Request write-through for
        // publication of the journal and live state.
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "kernel32")]
        extern "system" {
            fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
        }
        let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        if unsafe { MoveFileExW(wide(from).as_ptr(), wide(to).as_ptr(), 1 | 8) } == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    #[cfg(not(windows))]
    fs::rename(from, to)?;
    sync_dir(to.parent().ok_or_else(invalid)?)?;
    sync_dir(from.parent().ok_or_else(invalid)?)
}

fn put(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut out = OpenOptions::new().write(true).create_new(true).open(path)?;
    out.write_all(bytes)?;
    out.sync_all()
}

// Compare bytes directly in bounded buffers, including the final length.
fn same(a: &Path, b: &Path) -> io::Result<bool> {
    let mut input = require_file(a)?;
    let mut other = BufReader::new(require_file(b)?);
    if input.metadata()?.len() != other.get_ref().metadata()?.len() {
        return Ok(false);
    }
    let mut x = vec![0; 32768];
    let mut y = vec![0; x.len()];
    loop {
        let n = input.read(&mut x)?;
        if n == 0 {
            return Ok(other.read(&mut y)? == 0);
        }
        other.read_exact(&mut y[..n])?;
        if x[..n] != y[..n] {
            return Ok(false);
        }
    }
}

fn copy_checked(from: &Path, to: &Path) -> io::Result<()> {
    let mut src = require_file(from)?;
    let mut dst = OpenOptions::new().create_new(true).write(true).open(to)?;
    io::copy(&mut src, &mut dst)?;
    dst.sync_all()?;
    drop(dst);
    if !same(from, to)? {
        return Err(invalid());
    }
    Ok(())
}

// All deletion is confined to these private, explicitly owned directories.
// Never descend into a link, junction or an unsolicited directory.
fn discard(path: &Path) -> io::Result<()> {
    if let Some(info) = metadata(path)? {
        if !info.is_dir() || !marker(path)? {
            return Err(invalid());
        }
        fs::remove_dir_all(path)?;
    }
    Ok(())
}

// A full disk or forced exit can interrupt the first format-marker write.
// Only reclaim the empty, unpublished shell, never an unknown directory.
fn clear_stage(stage: &Path) -> io::Result<()> {
    if !metadata(stage)?.is_some_and(|info| info.is_dir()) {
        return discard(stage);
    }
    if marker(stage).unwrap_or(false) {
        return discard(stage);
    }
    let file = stage.join("format");
    for entry in fs::read_dir(stage)? {
        if entry?.path() != file {
            return Err(invalid());
        }
    }
    if metadata(&file)?.is_some() {
        let mut prefix = Vec::new();
        require_file(&file)?.take(64).read_to_end(&mut prefix)?;
        if !FORMAT.as_bytes().starts_with(&prefix) {
            return Err(invalid());
        }
        fs::remove_file(file)?;
    }
    fs::remove_dir(stage)
}

fn marker(path: &Path) -> io::Result<bool> {
    let mut value = String::new();
    require_file(&path.join("format"))?
        .take(64)
        .read_to_string(&mut value)?;
    Ok(value == FORMAT)
}

/// A directory can be visited without copying unrelated payloads. Files not
/// selected by this policy are never writable through the upgrade transaction.
pub(crate) type Include = fn(&Path, bool) -> bool;

fn snapshot(
    root: &Path,
    dest: &Path,
    relative: &Path,
    include: Include,
    depth: usize,
) -> io::Result<()> {
    if depth > MAX_DEPTH {
        return Err(invalid());
    }
    for entry in fs::read_dir(root.join(relative))? {
        let entry = entry?;
        let name = relative.join(entry.file_name());
        if !include(&name, true) && !include(&name, false) {
            continue;
        }
        let source = entry.path();
        let info = metadata(&source)?.ok_or_else(invalid)?;
        if !include(&name, info.is_dir()) {
            continue;
        }
        let target = dest.join(&name);
        if info.is_dir() {
            fs::create_dir(&target)?;
            snapshot(root, dest, &name, include, depth + 1)?;
        } else {
            copy_checked(&source, &target)?;
        }
    }
    sync_dir(&dest.join(relative))
}

pub(crate) struct Upgrade {
    root: PathBuf,
    vault: PathBuf,
    build: u64,
    writable: fn(&Path) -> bool,
}

impl Upgrade {
    fn pending(&self) -> PathBuf {
        self.vault.join("pending")
    }

    pub(crate) fn new(root: &Path, vault: &Path, build: u64, writable: fn(&Path) -> bool) -> Self {
        Self {
            root: root.into(),
            vault: vault.into(),
            build,
            writable,
        }
    }

    pub(crate) fn begin(&self, include: Include) -> io::Result<bool> {
        if self.build == 0 || !metadata(&self.root)?.is_some_and(|m| m.is_dir()) {
            return Err(invalid());
        }
        let parent = self.vault.parent().ok_or_else(invalid)?;
        if !metadata(parent)?.is_some_and(|m| m.is_dir()) {
            return Err(invalid());
        }
        dir(&self.vault)?;
        self.rollback()?;
        let mut latest = 0;
        for entry in fs::read_dir(&self.vault)? {
            let entry = entry?;
            let name = entry.file_name();
            if let Some(n) = name.to_str().and_then(|s| s.strip_prefix("saved-")) {
                let build = n.parse::<u64>().map_err(|_| invalid())?;
                latest = latest.max(build);
            }
        }
        if latest > self.build {
            return Err(io::Error::new(io::ErrorKind::Unsupported, "newer profile"));
        }
        if latest != 0 {
            let saved = self.vault.join(format!("saved-{latest}"));
            if !metadata(&saved)?.is_some_and(|m| m.is_dir()) || !marker(&saved)? {
                return Err(invalid());
            }
            let mut label = String::new();
            require_file(&saved.join("build"))?
                .take(32)
                .read_to_string(&mut label)?;
            if label != latest.to_string() {
                return Err(invalid());
            }
        }
        if latest == self.build {
            return Ok(false);
        }
        let stage = self.vault.join("preparing");
        clear_stage(&stage)?;
        fs::create_dir(&stage)?;
        put(&stage.join("format"), FORMAT.as_bytes())?;
        let backup = stage.join("before");
        fs::create_dir(&backup)?;
        if let Err(e) = snapshot(&self.root, &backup, Path::new(""), include, 0) {
            let _ = discard(&stage);
            return Err(e);
        }
        put(&stage.join("build"), self.build.to_string().as_bytes())?;
        sync_dir(&stage)?;
        publish(&stage, &self.pending())?;
        Ok(true)
    }

    fn safe_file(&self, base: &Path, relative: &Path) -> io::Result<PathBuf> {
        if !(self.writable)(relative) {
            return Err(invalid());
        }
        let mut path = base.to_path_buf();
        if !metadata(base)?.is_some_and(|m| m.is_dir()) {
            return Err(invalid());
        }
        for component in relative.components() {
            let Component::Normal(name) = component else {
                return Err(invalid());
            };
            path.push(name);
            metadata(&path)?.ok_or_else(invalid)?;
        }
        Ok(path)
    }

    pub(crate) fn replace(&self, relative: &Path, bytes: &[u8]) -> io::Result<()> {
        let pending = self.pending();
        if !metadata(&pending)?.is_some_and(|m| m.is_dir()) || !marker(&pending)? {
            return Err(invalid());
        }
        let old = self.safe_file(&pending.join("before"), relative)?;
        let live = self.safe_file(&self.root, relative)?;
        if !same(&old, &live)? {
            return Err(invalid());
        }

        // Prepare both directions before modifying a live file. Even a full
        // disk after this point cannot force us to allocate another data copy.
        let edit = pending.join("editing");
        fs::create_dir(&edit)?;
        put(
            &edit.join("path"),
            relative.to_str().ok_or_else(invalid)?.as_bytes(),
        )?;
        copy_checked(&old, &edit.join("undo"))?;
        put(&edit.join("after"), bytes)?;
        copy_checked(&edit.join("after"), &edit.join("install"))?;
        sync_dir(&edit)?;
        let id = fs::read_dir(&pending)?.count();
        let ready = pending.join(format!("change-{id}"));
        publish(&edit, &ready)?;
        publish(&ready.join("install"), &live)?;
        if !same(&live, &ready.join("after"))? {
            return Err(invalid());
        }
        Ok(())
    }

    pub(crate) fn rollback(&self) -> io::Result<()> {
        let pending = self.pending();
        if metadata(&pending)?.is_none() {
            return Ok(());
        }
        if !marker(&pending)? {
            return Err(invalid());
        }
        for entry in fs::read_dir(&pending)? {
            let entry = entry?;
            if !entry.file_name().to_string_lossy().starts_with("change-") {
                continue;
            }
            let edit = entry.path();
            if !metadata(&edit)?.is_some_and(|m| m.is_dir()) {
                return Err(invalid());
            }
            let mut name = String::new();
            require_file(&edit.join("path"))?
                .take(1024)
                .read_to_string(&mut name)?;
            let relative = Path::new(&name);
            let live = self.safe_file(&self.root, relative)?;
            let old = self.safe_file(&pending.join("before"), relative)?;
            if same(&live, &old)? {
                continue;
            }
            // A different writer's later version must never be overwritten.
            if !same(&live, &edit.join("after"))? || !same(&old, &edit.join("undo"))? {
                return Err(invalid());
            }
            publish(&edit.join("undo"), &live)?;
        }
        let abandoned = self.vault.join("aborted");
        discard(&abandoned)?;
        publish(&pending, &abandoned)?;
        let _ = discard(&abandoned);
        Ok(())
    }

    pub(crate) fn commit(&self) -> io::Result<()> {
        let pending = self.pending();
        if !metadata(&pending)?.is_some_and(|m| m.is_dir()) || !marker(&pending)? {
            return Err(invalid());
        }
        let mut label = String::new();
        require_file(&pending.join("build"))?
            .take(32)
            .read_to_string(&mut label)?;
        if label != self.build.to_string() {
            return Err(invalid());
        }
        let target = self.vault.join(format!("saved-{}", self.build));
        if metadata(&target)?.is_some() {
            return Err(invalid());
        }
        publish(&pending, &target)?;
        // Never delete a predecessor until publication has succeeded. Cleanup
        // failure is not a failed migration and must not trigger rollback.
        if let Ok(entries) = fs::read_dir(&self.vault) {
            for entry in entries.flatten() {
                let name = entry.file_name();
                let old = name
                    .to_str()
                    .and_then(|s| s.strip_prefix("saved-"))
                    .and_then(|n| n.parse::<u64>().ok());
                if old.is_some_and(|n| n < self.build) {
                    let _ = discard(&entry.path());
                }
            }
        }
        Ok(())
    }
}
