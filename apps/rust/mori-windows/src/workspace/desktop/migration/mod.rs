//! One-way, explicit import. Only the native release preparation step may
//! call prepare; normal startup never scans old data or opens old secrets.
mod content;
mod registry;
pub(super) mod snapshot;
#[cfg(test)]
mod tests;
mod transfer;

use super::{devices, documents, files, history, library, link, quick, settings, store};
use crate::todo::draft;
use serde_json::{json, Value};
use snapshot::{create, plain, sealed, write, Snapshot};
use std::{
    fs,
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;
pub(super) const LEGACY: &str = "00000000000000000000000000000000";
const MARKER: &str = "import-v1.bin";
const READ: &str = "无法读取完整的旧版资料，请在原版退出后重试。";
const PATH: &str = "迁移路径无效或包含链接，已停止导入。";
const WRITE: &str = "新工作区写入失败，未切换。";
const INVALID: &str = "旧版数据校验未通过，原文件已保留。";
const PRIVATE: &str = "旧版加密数据无法读取，请使用原 Windows 账户。";
const CHANGED: &str = "复制期间旧版数据发生变化，未切换工作区。";
const OCCUPIED: &str = "迁移目录已存在且无法核验，没有覆盖现有资料。";
type Result<T> = std::result::Result<T, &'static str>;

fn source_id(source: &Path) -> Result<String> {
    let key = source
        .to_str()
        .ok_or(PATH)?
        .trim_start_matches(r"\\?\")
        .to_lowercase();
    store::digest(key.as_bytes()).map_err(|_| READ)
}

pub(super) fn profile(home: &Path, prepare: bool) -> Result<PathBuf> {
    let exe = std::env::current_exe().map_err(|_| PATH)?;
    let base = exe.parent().and_then(Path::parent).ok_or(PATH)?;
    select(home, base, prepare)
}
fn select(home: &Path, base: &Path, prepare: bool) -> Result<PathBuf> {
    let key = source_id(base)?;
    let dest = home.join(format!("Mori.Native.Imported-{}", &key[..16]));
    if committed(&dest, &key)? {
        return Ok(dest);
    }
    if prepare {
        let path = base.join("MoriData");
        let source = if plain(&path)? {
            path
        } else {
            home.join("MoriLegacy")
        };
        if plain(&source)? {
            for name in [
                "identity.bin",
                "devices.bin",
                "pairing.bin",
                "preferences.json",
                "local",
                "devices",
                "todo",
                "clipboard-history.bin",
                "收藏夹",
                "Favorites",
                "file-inbox",
                "file-outbox",
                "clipboard-pins.bin",
                "mirror-window.bin",
                "disk-cleanup-ignore.json",
                "screenshots",
                "drop-shelf.json",
                "launcher.json",
                "work-environments.bin",
                "island-background.bin",
                "island-lyrics.bin",
                "island-lyrics-position.bin",
            ] {
                if plain(&source.join(name))? {
                    prepare_into(&source, &dest, &key)?;
                    return Ok(dest);
                }
            }
        }
    }
    let native = home.join("Mori.Native");
    if !plain(&native)? && plain(home)? {
        if let Some(profile) = relocated_import(home)? {
            return Ok(profile);
        }
    }
    Ok(native)
}

// A portable update may move the program to a different directory. Only
// reconnect a single verified import, never merge or guess between identities.
fn relocated_import(home: &Path) -> Result<Option<PathBuf>> {
    const AMBIGUOUS: &str = "发现多份旧工作区，请将 Mori 放回原安装位置后打开。";
    let mut found = None;
    for item in fs::read_dir(home).map_err(|_| PATH)? {
        let item = item.map_err(|_| PATH)?;
        let name = item.file_name();
        let Some(id) = name.to_str().and_then(|s| s.strip_prefix("Mori.Native.Imported-"))
            .filter(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        else { continue };
        if found.is_some() { return Err(AMBIGUOUS); }
        let dir = item.path();
        let key = import_key(&dir)?;
        if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) || !key.starts_with(id) { return Err(OCCUPIED); }
        found = Some(dir);
    }
    Ok(found)
}

fn committed(dest: &Path, key: &str) -> Result<bool> {
    if !plain(dest)? {
        return Ok(false);
    }
    if import_key(dest)? != key { return Err(OCCUPIED); }
    Ok(true)
}
fn import_key(dest: &Path) -> Result<String> {
    let marker = dest.join(MARKER);
    if !plain(&marker)? {
        return Err(OCCUPIED);
    }
    let mut bytes = store::bounded(&marker, 65536).map_err(|_| OCCUPIED)?;
    let value: Value =
        serde_json::from_slice(&store::protect(&mut bytes, false).map_err(|_| OCCUPIED)?)
            .map_err(|_| OCCUPIED)?;
    if value["schema"] != 1 { return Err(OCCUPIED); }
    value["install"].as_str()
        .map(str::to_owned).ok_or(OCCUPIED)
}

// The previous application had a single shelf, independent of the
// selected phone. Keep new, non-imported profiles on their existing layout.
pub(super) fn shelf_base(workspace: &Path) -> &Path {
    if let Some(phones) = workspace
        .parent()
        .filter(|p| p.file_name().is_some_and(|v| v == "phones"))
    {
        if let Some(base) = phones.parent().filter(|p| p.join(MARKER).is_file()) {
            return base;
        }
    }
    workspace
}

struct Pending(PathBuf);
impl Drop for Pending {
    fn drop(&mut self) {
        // This guard owns only the new, randomly named staging directory.
        if self
            .0
            .file_name()
            .is_some_and(|v| v.to_string_lossy().starts_with(".mori-import-"))
            && plain(&self.0) == Ok(true)
        {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

fn prepare_into(source: &Path, dest: &Path, key: &str) -> Result<()> {
    if !plain(source)? || !source.is_dir() || source.starts_with(dest) || dest.starts_with(source) {
        return Err(PATH);
    }
    if committed(dest, key)? {
        return Ok(());
    }
    let parent = dest.parent().ok_or(PATH)?;
    create(parent)?;
    let staging = parent.join(format!(".mori-import-{}", draft::id().ok_or(WRITE)?));
    fs::create_dir(&staging).map_err(|_| WRITE)?;
    let mut pending = Pending(staging);
    let base = &pending.0;
    let mut snapshot = Snapshot::new(source);
    snapshot.watch(source)?;
    let plan = registry::plan(&mut snapshot)?;
    let has_peers = plan.scopes.iter().any(|item| item.token.is_some());
    let pairing = if has_peers {
        let bytes = snapshot
            .read(Path::new("identity.bin"), 1 << 20)?
            .ok_or(PRIVATE)?;
        Some(link::legacy::Pairing::read(&bytes)?)
    } else {
        None
    };
    content::shared(&mut snapshot, base, dest)?;
    // Earlier installations kept favorites in LocalAppData/MoriFavoritesLegacy.
    // Never merge this copy into an existing Mori catalog.
    let mut separate = Snapshot::new(&parent.join("MoriFavoritesLegacy"));
    if !base.join("Favorites/favorites.json").is_file()
        && plain(&separate.root.join("Favorites/favorites.json"))?
    {
        content::favorites(&mut separate, base, dest)?;
    }
    for scope in &plan.scopes {
        let dir = base.join(&scope.to);
        create(&dir)?;
        if let (Some(identity), Some(token)) = (&pairing, &scope.token) {
            identity.install(&dir, token)?;
        }
        content::workspace(&mut snapshot, &scope.from, &dir)?;
        transfer::import(&mut snapshot, &scope.from, &dir)?;
    }
    plan.book.save(base)?;
    let verified = devices::Book::read(base)?;
    if verified.current != plan.book.current || verified.devices.len() != plan.book.devices.len() {
        return Err(INVALID);
    }
    separate.unchanged()?;
    snapshot.unchanged()?;
    snapshot.bytes += separate.bytes;
    snapshot.files += separate.files;
    sealed(
        &base.join(MARKER),
        &json!({"schema":1,"install":key,"files":snapshot.files,
        "bytes":snapshot.bytes,"devices":verified.devices.len()}),
    )?;
    if !committed(base, key)? || plain(dest)? {
        return Err(OCCUPIED);
    }
    // Same volume, no replacement. Another instance winning the race keeps
    // its whole directory; this instance simply drops its staging copy.
    use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_WRITE_THROUGH};
    let wide = store::move_path;
    if unsafe {
        MoveFileExW(
            wide(base).as_ptr(),
            wide(dest).as_ptr(),
            MOVEFILE_WRITE_THROUGH,
        )
    } == 0
    {
        return Err(WRITE);
    }
    pending.0.clear();
    Ok(())
}
