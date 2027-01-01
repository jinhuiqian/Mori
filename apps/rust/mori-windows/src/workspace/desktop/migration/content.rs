use super::*;
use std::collections::HashSet;

pub(super) fn workspace(s: &mut Snapshot, src: &Path, dst: &Path) -> Result<()> {
    create(&dst.join("todo"))?;
    let state = src.join("todo/state.bin");
    if s.copy(&state, &dst.join("todo/state.bin"), 64 << 20)? {
        let mut copied = store::bounded(&dst.join("todo/state.bin"), 64 << 20).map_err(|_| READ)?;
        let clear = Zeroizing::new(store::protect(&mut copied, false).map_err(|_| PRIVATE)?);
        let mut data: Value = serde_json::from_slice(&clear).map_err(|_| INVALID)?;
        if data.get("labelCatalog").is_none() {
            data["labelCatalog"] = json!([]);
            store::atomic(
                &dst.join("todo/state.bin"),
                &store::protect(&mut serde_json::to_vec(&data).map_err(|_| INVALID)?, true)
                    .map_err(|_| WRITE)?,
            )
            .map_err(|_| WRITE)?;
        }
        store::Profile::validate_import(&data)?;
        for row in data["rows"].as_array().ok_or(INVALID)? {
            if row["deleted"] != false || row["kind"] != "attachment" {
                continue;
            }
            let id = row["id"].as_str().ok_or(INVALID)?;
            let size = store::field(row, "size").as_u64().ok_or(INVALID)?;
            let hash = store::field(row, "sha").as_str().ok_or(INVALID)?;
            let name = format!("todo/files/{id}.blob");
            let path = s.root.join(src).join(&name);
            // Remote attachments not yet downloaded have metadata only.
            s.copy_exact(&path, &dst.join(&name), 1 << 30, Some((size, hash)))?;
            let part = format!("{name}.part");
            if !dst.join(&name).exists() {
                s.copy(&src.join(&part), &dst.join(&part), size)?;
            }
        }
    }
    for (file, limit) in [
        ("clipboard-history.bin", 24 << 20),
        ("clipboard-pins.bin", 6 << 20),
    ] {
        s.copy(&src.join(file), &dst.join(file), limit)?;
    }
    library::Library::new(dst.to_owned()).open(dst)?;
    s.copy(
        &src.join("mirror-window.bin"),
        &dst.join("mirror-window.bin"),
        65536,
    )?;
    Ok(())
}

fn prefs(s: &mut Snapshot, base: &Path) -> Result<()> {
    let preferences = s
        .json(Path::new("preferences.json"), 1 << 20)?
        .unwrap_or_else(|| json!({}));
    let launcher = s.json(Path::new("launcher.json"), 2 << 20)?;
    if !preferences.is_object() || launcher.as_ref().is_some_and(|v| !v.is_object()) {
        return Err(INVALID);
    }
    let flag = |k: &str, default: bool| match preferences.get(k) {
        None => Ok(default),
        Some(v) => v.as_bool().ok_or(INVALID),
    };
    let theme = preferences["ThemeMode"].as_str().unwrap_or("light");
    let theme = match theme {
        "dark" | "light" => theme,
        _ => "system",
    };
    write(&base.join("themeMode"), theme.as_bytes())?;
    write(
        &base.join("closeToTray"),
        if flag("CloseToTray", true)? {
            b"true"
        } else {
            b"false"
        },
    )?;
    write(
        &base.join("preferences.json"),
        &serde_json::to_vec(&preferences).map_err(|_| INVALID)?,
    )?;
    let shortcut = launcher
        .as_ref()
        .and_then(|v| v.get("Shortcut"))
        .cloned()
        .unwrap_or_else(|| json!("doubleCtrl"));
    let bindings = settings::Bindings {
        shortcut: serde_json::from_value(shortcut).map_err(|_| INVALID)?,
        selection: flag("SelectionTranslateEnabled", true)?,
    };
    write(
        &base.join("input.json"),
        &serde_json::to_vec(&bindings).map_err(|_| INVALID)?,
    )?;
    let mut keys = settings::ScreenKeys::default();
    for (i, k) in ["CaptureHotkey", "PinHotkey"].iter().enumerate() {
        if let Some(v) = preferences.get(*k).filter(|v| !v.is_null()) {
            let key = u16::try_from(v["Key"].as_u64().ok_or(INVALID)?).map_err(|_| INVALID)?;
            let mods = u16::try_from(v["Modifiers"].as_u64().unwrap_or(0)).map_err(|_| INVALID)?;
            keys.0[i] = (key, mods);
        }
    }
    let keys = settings::ScreenKeys::legacy([keys.0[0], keys.0[1]]);
    if !keys.valid() {
        return Err(INVALID);
    }
    write(
        &base.join("captureKeys.json"),
        &serde_json::to_vec(&keys).map_err(|_| INVALID)?,
    )?;
    if let Some(layout) = launcher {
        quick::migrate_layout(base, layout)?;
    }
    if let Some(ignore) = s.json(Path::new("disk-cleanup-ignore.json"), 2 << 20)? {
        if ignore
            .as_array()
            .is_none_or(|a| a.iter().any(|v| !v.is_string()))
        {
            return Err(INVALID);
        }
        sealed(&base.join("disk-ignore.bin"), &ignore)?;
    }
    Ok(())
}

pub(super) fn favorites(s: &mut Snapshot, base: &Path, dest: &Path) -> Result<()> {
    let path = if plain(&s.root.join("收藏夹/favorites.json"))? {
        "收藏夹"
    } else {
        "Favorites"
    };
    let folder = Path::new(path);
    let Some(mut data) = s.json(&folder.join("favorites.json"), 64 << 20)? else {
        return Ok(());
    };
    let out = base.join("Favorites");
    library::secure_import(&mut data)?;
    for item in data["items"].as_array_mut().ok_or(INVALID)? {
        if item["kind"] != "file" || item["fileMode"] != "managed" {
            continue;
        }
        let id = item["id"].as_str().ok_or(INVALID)?;
        let name = item["fileName"].as_str().ok_or(INVALID)?;
        if !documents::leaf(name) || id.len() != 32 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(INVALID);
        }
        let rel = PathBuf::from("files").join(id).join(name);
        if !s.copy(&folder.join(&rel), &out.join(&rel), 200 << 20)? {
            return Err(READ);
        }
        item["storedPath"] = json!(dest.join("Favorites").join(&rel));
    }
    write(
        &out.join("favorites.json"),
        &serde_json::to_vec(&data).map_err(|_| INVALID)?,
    )?;
    library::validate_import(base)
}

fn copy_folder(s: &mut Snapshot, rel: &Path, out: &Path, depth: u8) -> Result<()> {
    if depth >= 32 {
        return Err(PATH);
    }
    create(out)?;
    for child in s.entries(rel)?.ok_or(READ)? {
        let dest = out.join(child.file_name().ok_or(PATH)?);
        if s.root.join(&child).is_dir() {
            copy_folder(s, &child, &dest, depth + 1)?
        } else if !s.copy(&child, &dest, u64::MAX)? {
            return Err(READ);
        }
    }
    Ok(())
}
fn shelf(s: &mut Snapshot, base: &Path, dest: &Path) -> Result<()> {
    let Some(mut data) = s.json(Path::new("drop-shelf.json"), 16 << 20)? else {
        return Ok(());
    };
    let mut names = HashSet::new();
    let mut ids = HashSet::new();
    if data["version"] != 2
        || data["columns"]
            .as_array()
            .is_none_or(|v| v.is_empty() || v.len() > 128)
    {
        return Err(INVALID);
    }
    for col in data["columns"].as_array_mut().ok_or(INVALID)? {
        if col["name"].as_str().is_none_or(str::is_empty)
            || !ids.insert(
                col["id"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .ok_or(INVALID)?
                    .to_owned(),
            )
        {
            return Err(INVALID);
        }
        for item in col["items"].as_array_mut().ok_or(INVALID)? {
            if !ids.insert(
                item["id"]
                    .as_str()
                    .filter(|id| !id.is_empty())
                    .ok_or(INVALID)?
                    .to_owned(),
            ) {
                return Err(INVALID);
            }
            let p = Path::new(item["path"].as_str().ok_or(INVALID)?);
            if item["managed"] != true && !p.starts_with(s.root.join("Stash")) {
                continue;
            }
            let rel = p.strip_prefix(&s.root).map_err(|_| PATH)?;
            if !rel.starts_with("Stash") {
                return Err(PATH);
            }
            let original = p.file_name().and_then(|n| n.to_str()).ok_or(PATH)?;
            let mut name = original.to_string();
            if !names.insert(name.to_lowercase()) {
                name = format!("{}-{original}", draft::id().ok_or(WRITE)?);
            }
            let file = PathBuf::from("shelf-files").join(&name);
            if !documents::leaf(&name) {
                return Err(PATH);
            }
            if p.is_dir() {
                copy_folder(s, rel, &base.join(&file), 0)?;
                item["path"] = json!(dest.join(file));
                continue;
            }
            if !s.copy(rel, &base.join(&file), u64::MAX)? {
                return Err(READ);
            }
            let len = fs::metadata(base.join(&file)).map_err(|_| READ)?.len();
            let hash = files::copied_hash(&base.join(&file), len)?.to_ascii_lowercase();
            if item["sha"]
                .as_str()
                .is_some_and(|h| !h.is_empty() && !hash.eq_ignore_ascii_case(h))
            {
                return Err(INVALID);
            }
            item["sha"] = json!(hash);
            item["path"] = json!(dest.join(file));
        }
    }
    write(
        &base.join("drop-shelf.json"),
        &serde_json::to_vec(&data).map_err(|_| INVALID)?,
    )
}

pub(super) fn shared(s: &mut Snapshot, base: &Path, dest: &Path) -> Result<()> {
    prefs(s, base)?;
    s.copy(
        Path::new("island-background.bin"),
        &base.join("island-background.bin"),
        (12 << 20) + 5,
    )?;
    // The last Flutter runner used a single opt-in byte and a normalized
    // monitor position. Unknown layouts are not interpreted as permission.
    for (name, len) in [("island-lyrics.bin", 1), ("island-lyrics-position.bin", 72)] {
        if let Some(raw) = s.read(Path::new(name), 4096)? {
            if raw.len() == len && (len != 1 || raw[0] <= 1) {
                write(&base.join(name), &raw)?;
            }
        }
    }
    favorites(s, base, dest)?;
    shelf(s, base, dest)?;
    if s.copy(
        Path::new("work-environments.bin"),
        &base.join("work-environments.bin"),
        16 << 20,
    )? {
        quick::environment::validate_import(base)?;
    }
    if s.copy(
        Path::new("screenshots/index.bin"),
        &base.join("screenshots/index.bin"),
        32 << 20,
    )? {
        let dir = base.join("screenshots");
        for name in history::import_blobs(&dir)? {
            if !s.copy(
                &Path::new("screenshots").join(&name),
                &dir.join(&name),
                110 << 20,
            )? {
                return Err(READ);
            }
        }
        history::validate_import(&dir)?;
    }
    Ok(())
}
