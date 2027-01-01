//! Upgrade under workspace.lock, before the first writable snapshot is sent.
use super::super::{library, migration::snapshot::plain};
use super::*;
use crate::profile_upgrade::Upgrade;

const BACKUP: &str = "升级备份未完成，请检查可用空间和文件权限，原资料已保留。";
const RECOVERY: &str = "升级恢复未完成，已停止写入。请保留工作区和 .mori-upgrade 目录。";
const NEWER: &str = "工作区已由更新版本升级，请使用更新的 Mori 打开。";

fn include(relative: &Path, directory: bool) -> bool {
    let Some(name) = relative.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if directory {
        return !matches!(
            name,
            ".mori-upgrade" | "handoff-cache-v2" | "file-inbox" | "file-outbox"
        ) && !name.starts_with(".mori-import-");
    }
    name != "workspace.lock" && !name.ends_with(".tmp") && !name.ends_with(".part")
}

fn writable(relative: &Path) -> bool {
    let mut parts = relative.iter();
    if relative.starts_with("phones") {
        parts.next();
        let Some(key) = parts.next().and_then(|s| s.to_str()) else {
            return false;
        };
        if key.len() != 32 || !key.bytes().all(|c| c.is_ascii_hexdigit()) {
            return false;
        }
    }
    parts.as_path() == Path::new("todo/state.bin")
}

fn migrate_tasks(root: &Path, scope: &Path, upgrade: &Upgrade) -> Result<()> {
    let file = scope.join("todo/state.bin");
    if !plain(&file)? {
        return Ok(());
    }
    let mut sealed = bounded(&file, LIMIT + 1048576).map_err(|_| INVALID)?;
    let data = zeroize::Zeroizing::new(protect(&mut sealed, false).map_err(|_| INVALID)?);
    if data.len() > LIMIT {
        return Err(INVALID);
    }
    let mut value: Value = serde_json::from_slice(&data).map_err(|_| INVALID)?;
    // Pre-catalog rows already have per-field clocks. Never rebuild or
    // renumber them, discard tombstones, or replace an unknown schema.
    let legacy = value["version"] == 1 && value.get("labelCatalog").is_none();
    if legacy {
        value["labelCatalog"] = json!([]);
    }
    Profile::project(&value)?;
    if legacy {
        let mut bytes = zeroize::Zeroizing::new(serde_json::to_vec(&value).map_err(|_| INVALID)?);
        if bytes.len() > LIMIT {
            return Err(INVALID);
        }
        let next = protect(&mut bytes, true).map_err(|_| WRITE)?;
        upgrade
            .replace(file.strip_prefix(root).map_err(|_| INVALID)?, &next)
            .map_err(|_| WRITE)?;
        let mut readback = bounded(&file, LIMIT + 1048576).map_err(|_| INVALID)?;
        let result = zeroize::Zeroizing::new(protect(&mut readback, false).map_err(|_| INVALID)?);
        if *result != *bytes {
            return Err(INVALID);
        }
    }
    Ok(())
}

fn validate(root: &Path, scope: &Path, upgrade: &Upgrade) -> Result<()> {
    migrate_tasks(root, scope, upgrade)?;
    link::validate_existing_identity(scope)?;
    library::Library::new(root.to_owned()).open(scope)?;
    if plain(&scope.join("Favorites/favorites.json"))? {
        library::validate_import(scope)?;
    }
    Ok(())
}

pub(super) fn open<T>(root: &Path, build: u64, load: impl FnOnce(Book) -> Result<T>) -> Result<T> {
    let tx = Upgrade::new(root, &root.join(".mori-upgrade"), build, writable);
    if !tx.begin(include).map_err(|e| {
        if e.kind() == io::ErrorKind::Unsupported {
            NEWER
        } else if root.join(".mori-upgrade/pending").exists() {
            RECOVERY
        } else {
            BACKUP
        }
    })? {
        return load(Book::read(root)?);
    }
    let result = (|| {
        let book = Book::read(root)?;
        validate(root, root, &tx)?;
        for device in &book.devices {
            let scope = root.join("phones").join(&device.id);
            if plain(&scope)? {
                validate(root, &scope, &tx)?;
            }
        }
        let loaded = load(book)?;
        tx.commit().map_err(|_| BACKUP)?;
        Ok(loaded)
    })();
    if result.is_err() {
        tx.rollback().map_err(|_| RECOVERY)?;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);
    impl Temp {
        fn seed() -> (Self, Vec<u8>) {
            let root = std::env::temp_dir().join(format!("mori-upgrade-{}", draft::id().unwrap()));
            fs::create_dir_all(root.join("todo")).unwrap();
            let old = json!({"version":1,"clock":7,"rows":[],"future":"preserve"});
            let bytes = protect(&mut serde_json::to_vec(&old).unwrap(), true).unwrap();
            fs::write(root.join("todo/state.bin"), &bytes).unwrap();
            (Self(root), bytes)
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn interrupted_migration_replays_only_owned_changes_then_commits_once() {
        let (root, old) = Temp::seed();
        let file = root.0.join("todo/state.bin");
        let vault = root.0.join(".mori-upgrade");
        let tx = Upgrade::new(&root.0, &vault, 2, writable);
        assert!(tx.begin(include).unwrap());
        // Simulate process termination after installation and before commit.
        tx.replace(Path::new("todo/state.bin"), b"partial upgrade")
            .unwrap();
        fs::write(root.0.join("themeMode"), "dark").unwrap();
        drop(tx);
        let (db, _) = Profile::open_at(root.0.clone(), 2).unwrap();
        assert_eq!(db.state["future"], "preserve");
        assert_eq!(db.state["clock"], 7);
        assert_eq!(db.state["labelCatalog"], json!([]));
        assert_eq!(
            fs::read(vault.join("saved-2/before/todo/state.bin")).unwrap(),
            old
        );
        assert_eq!(
            fs::read_to_string(root.0.join("themeMode")).unwrap(),
            "dark"
        );
        assert!(Profile::open_at(root.0.clone(), 3).is_err());
        drop(db);
        let current = fs::read(&file).unwrap();
        drop(Profile::open_at(root.0.clone(), 2).unwrap());
        assert_eq!(fs::read(&file).unwrap(), current);
        assert!(Profile::open_at(root.0.clone(), 1).is_err());
        drop(Profile::open_at(root.0.clone(), 3).unwrap());
        assert!(!vault.join("saved-2").exists());
        assert_eq!(
            fs::read(vault.join("saved-3/before/todo/state.bin")).unwrap(),
            current
        );
    }

    #[test]
    fn unreadable_pairing_after_conversion_undoes_only_the_task_write() {
        let (root, old) = Temp::seed();
        fs::write(root.0.join("companion.bin"), b"unreadable").unwrap();
        assert!(Profile::open_at(root.0.clone(), 2).is_err());
        assert_eq!(fs::read(root.0.join("todo/state.bin")).unwrap(), old);
        assert_eq!(
            fs::read(root.0.join("companion.bin")).unwrap(),
            b"unreadable"
        );
        assert!(!root.0.join(".mori-upgrade/saved-2").exists());
        assert!(!root.0.join(".mori-upgrade/pending").exists());
    }

    #[test]
    fn partial_staging_marker_does_not_block_recovery_or_allow_unknown_schemas() {
        let (root, old) = Temp::seed();
        let vault = root.0.join(".mori-upgrade");
        fs::create_dir_all(vault.join("preparing")).unwrap();
        fs::write(vault.join("preparing/format"), b"mori-").unwrap();
        drop(Profile::open_at(root.0.clone(), 2).unwrap());
        let previous = vault.join("saved-2/before/todo/state.bin");
        assert_eq!(fs::read(&previous).unwrap(), old);
        let file = root.0.join("todo/state.bin");
        let unsupported = protect(&mut br#"{"version":9,"rows":[]}"#.to_vec(), true).unwrap();
        fs::write(&file, &unsupported).unwrap();
        assert!(Profile::open_at(root.0.clone(), 3).is_err());
        assert_eq!(fs::read(file).unwrap(), unsupported);
        assert_eq!(fs::read(previous).unwrap(), old);
    }

    #[test]
    fn conflicts_and_incomplete_backups_never_overwrite_later_data() {
        let (root, old) = Temp::seed();
        let file = root.0.join("todo/state.bin");
        let vault = root.0.join(".mori-upgrade");
        fs::write(&vault, b"occupied").unwrap();
        assert!(Profile::open_at(root.0.clone(), 2).is_err());
        assert_eq!(fs::read(&file).unwrap(), old);
        fs::remove_file(&vault).unwrap();
        let tx = Upgrade::new(&root.0, &vault, 2, writable);
        assert!(tx.begin(include).unwrap());
        assert!(tx
            .replace(Path::new("../todo/state.bin"), b"forbidden")
            .is_err());
        tx.replace(Path::new("todo/state.bin"), b"converted")
            .unwrap();
        fs::write(&file, b"newer change").unwrap();
        assert!(tx.rollback().is_err());
        assert_eq!(fs::read(&file).unwrap(), b"newer change");
        assert_eq!(
            fs::read(vault.join("pending/before/todo/state.bin")).unwrap(),
            old
        );
    }
}
