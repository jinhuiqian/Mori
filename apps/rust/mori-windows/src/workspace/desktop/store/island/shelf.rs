use super::*;
const BAD: &str = "收纳盒记录无法读取，已保留原文件。";
pub(super) fn valid(path: &Path) -> bool {
    path.is_absolute()
        && path
            .components()
            .all(|v| !matches!(v, std::path::Component::ParentDir))
        && path.to_str().is_some()
        && super::super::super::disk::scan::plain_path(path)
}
fn item_kind(folder: bool, ext: &str) -> &'static str {
    if folder {
        return "folder";
    }
    match ext {
        "exe" | "lnk" | "appref-ms" | "url" | "bat" | "cmd" | "msi" => "app",
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "ico" | "svg" | "heic" | "tiff"
        | "tif" | "avif" => "image",
        "mp4" | "mov" | "avi" | "webm" | "mkv" | "m4v" | "wmv" => "video",
        "mp3" | "wav" | "ogg" | "flac" | "m4a" | "aac" => "audio",
        "zip" | "7z" | "rar" | "tar" | "gz" => "archive",
        "dart" | "cpp" | "c" | "h" | "cs" | "py" | "js" | "ts" | "tsx" | "json" | "yaml"
        | "yml" | "xml" | "html" | "css" | "ps1" | "sh" | "sql" | "md" => "code",
        "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "txt" | "csv" => "doc",
        _ => "file",
    }
}
// A pasted item's name is useful outside Mori as well (drag, upload or
// send). Do not incorporate its contents into filenames or hover metadata.
pub(super) fn clip_stamp(kind: &str, at: i64) -> (String, String) {
    let when = super::super::super::history::date(at, true);
    let title = if kind == "text" {
        "文字片段"
    } else {
        "剪贴图片"
    };
    let stem = format!(
        "{}-{}-{}",
        title,
        when[..10].replace('-', ""),
        when[11..19].replace(':', "")
    );
    let stamp = format!("{} {}", when[5..10].replace('-', "/"), &when[11..19]);
    (stem, stamp)
}
fn item(v: &Value) -> Result<Value> {
    let path = Path::new(text(v, "path"));
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let meta = if valid(path) {
        path.metadata().ok()
    } else {
        None
    };
    let folder = meta.as_ref().is_some_and(|v| v.is_dir());
    let ext = if folder { "" } else { &ext[..] };
    let kind = item_kind(folder, ext);
    let name = if matches!(ext, "lnk" | "url" | "appref-ms") {
        path.file_stem()
    } else {
        path.file_name()
    }
    .unwrap_or_else(|| path.as_os_str())
    .to_string_lossy();
    // Use a type key for documents. The shell only needs a synthetic
    // extension, and every visible document of that type shares one icon.
    let icon_key = if meta.is_some() && !matches!(kind, "image" | "video" | "app" | "folder") {
        if ext.is_empty() {
            "type:".to_owned()
        } else {
            format!("type:.{ext}")
        }
    } else if let Some(m) = &meta {
        let changed = m
            .modified()
            .ok()
            .and_then(|v| v.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |v| v.as_nanos());
        format!("{}@{}-{changed}", text(v, "id"), m.len())
    } else {
        String::new()
    };
    let origin = Path::new(text(v, "originDir"))
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let mut row = json!({"originLabel":origin,"id":v["id"],"name":name,"kind":kind,
        "ext":if ext.is_empty(){String::new()}else{format!(".{ext}")},"iconKey":icon_key,"size":meta.as_ref().map_or(0,|m|m.len()),"exists":meta.is_some(),"managed":v["managed"]==true,"contentType":text(v,"contentType")});
    let content = text(v, "contentType");
    if v["managed"] == true && matches!(content, "text" | "image") {
        if let Some(at) = v["addedAt"]
            .as_i64()
            .filter(|&v| (1..=253402300799999).contains(&v))
        {
            let (stem, stamp) = clip_stamp(content, at);
            let actual = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            let legacy = actual.strip_prefix("Mori-").is_some_and(|id| {
                id == text(v, "id") || (id.len() == 13 && id.bytes().all(|b| b.is_ascii_digit()))
            });
            if legacy || actual.starts_with(&stem) {
                if legacy {
                    row["name"] = json!(format!("{stem}.{ext}"))
                }
                row["clipWhen"] = json!(stamp);
                if content == "text" {
                    row["iconKey"] = json!("");
                    row["characters"] = json!(v["characters"].as_u64().unwrap_or_default());
                }
            }
        }
    }
    Ok(row)
}
#[test]
fn pasted_items_have_private_readable_names_without_renaming_an_old_file() {
    let at = 1797080322123i64;
    let row=item(&json!({"id":"sample","managed":true,"addedAt":at,"contentType":"text","path":format!("Mori-{at}.txt")})).unwrap();
    assert!(row["name"].as_str().unwrap().starts_with("文字片段-"));
    assert!(!row["clipWhen"].as_str().unwrap().is_empty());
    let named=item(&json!({"id":"sample","managed":true,"addedAt":at,"contentType":"text","path":"Mori-用户命名.txt"})).unwrap();
    assert_eq!(named["name"], "Mori-用户命名.txt");
}
#[test]
fn shelf_preserves_file_types_and_keeps_apps_out_of_dialog_picks() {
    for (ext, expected) in [
        ("docx", "doc"),
        ("pdf", "doc"),
        ("ts", "code"),
        ("gz", "archive"),
        ("appref-ms", "app"),
        ("url", "app"),
        ("cmd", "app"),
        ("wmv", "video"),
    ] {
        assert_eq!(item_kind(false, ext), expected);
        assert_eq!(item_kind(true, ext), "folder");
    }
    let folder = std::env::temp_dir().join(format!("mori-{}.zip", draft::id().unwrap()));
    std::fs::create_dir(&folder).unwrap();
    let read = |name: &str| {
        let path = folder.join(name);
        std::fs::write(&path, []).unwrap();
        let result = item(&json!({"path":path,"id":name})).unwrap();
        std::fs::remove_file(path).unwrap();
        result
    };
    let first = read("a.DOCX");
    assert_eq!(first["iconKey"], "type:.docx");
    assert_eq!(first["iconKey"], read("b.docx")["iconKey"]);
    assert_eq!(read("Mori.url")["name"], "Mori");
    let directory = item(&json!({"path":folder,"id":"dir"})).unwrap();
    assert_eq!(directory["ext"], "");
    assert_eq!(directory["kind"], "folder");
    std::fs::remove_dir(folder).unwrap();
}
fn checked(data: &Value) -> Result<()> {
    let columns = data["columns"].as_array().ok_or(BAD)?;
    if data["version"] != 2 || columns.is_empty() || columns.len() > 128 {
        return Err(BAD);
    }
    let mut keys = HashSet::new();
    for c in columns {
        if text(c, "name").is_empty() || text(c, "id").is_empty() || !keys.insert(text(c, "id")) {
            return Err(BAD);
        }
        for row in c["items"].as_array().ok_or(BAD)? {
            if text(row, "id").is_empty()
                || !keys.insert(text(row, "id"))
                || text(row, "path").is_empty()
            {
                return Err(BAD);
            }
        }
    }
    Ok(())
}
pub(super) fn ids(v: &Value) -> Result<Vec<&str>> {
    v.as_array()
        .ok_or(STALE)?
        .iter()
        .map(|v| v.as_str().ok_or(STALE))
        .collect()
}
pub(super) fn index(c: &[Value], id: &str) -> Result<usize> {
    c.iter().position(|v| v["id"] == id).ok_or(STALE)
}
pub(super) fn read_shelf(path: &Path) -> Result<Value> {
    let data: Value = match bounded(path, 8 << 20) {
        Ok(raw) => serde_json::from_slice(&raw).map_err(|_| BAD)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            json!({"version":2,"activeColumnId":"temp","columns":[
                {"id":"files","name":"常用文件","icon":"folder","items":[]},{"id":"temp","name":"临时中转","icon":"tray","items":[]}
            ]})
        }
        _ => return Err(BAD),
    };
    checked(&data)?;
    Ok(data)
}
// Read the shared shelf once per cleanup, before any files are retired.
// Collection rechecks journal membership while holding the same guard, so a
// late request cannot publish a link to a transfer that has already gone.
pub(in super::super::super) fn linked_paths(base: &Path) -> Result<HashSet<String>> {
    let _guard = files::GUARD.lock().map_err(|_| BAD)?;
    let data = read_shelf(&base.join("drop-shelf.json"))?;
    let mut paths = HashSet::new();
    for column in data["columns"].as_array().ok_or(BAD)? {
        for row in column["items"].as_array().ok_or(BAD)? {
            paths.insert(text(row, "path").replace('/', "\\").to_lowercase());
        }
    }
    Ok(paths)
}
pub(in super::super::super) fn retain_sent_file(
    base: &Path,
    source: &Path,
    file: &std::fs::File,
    hash: &str,
    alive: impl Fn() -> bool,
) -> Result<bool> {
    let _guard = files::GUARD.lock().map_err(|_| BAD)?;
    let manifest = base.join("drop-shelf.json");
    let mut data = read_shelf(&manifest)?;
    let wanted = source
        .to_str()
        .ok_or(STALE)?
        .replace('/', "\\")
        .to_lowercase();
    let mut rows = data["columns"]
        .as_array_mut()
        .ok_or(BAD)?
        .iter_mut()
        .flat_map(|c| c["items"].as_array_mut().into_iter().flatten())
        .filter(|item| text(item, "path").replace('/', "\\").to_lowercase() == wanted);
    let Some(row) = rows.next() else {
        return Ok(false);
    };
    if rows.next().is_some() || row["managed"] == true || !alive() {
        return Err(STALE);
    }
    let (mut transaction, target) =
        batch::incoming::adopt_verified(&base.join("shelf-files"), source, file)?;
    row["path"] = json!(target);
    row["managed"] = json!(true);
    row["sha"] = json!(hash);
    row["movedIn"] = json!(false);
    row["originDir"] = json!("");
    row["originName"] = json!("");
    checked(&data)?;
    let bytes = serde_json::to_vec(&data).map_err(|_| WRITE)?;
    if bytes.len() > 8 << 20 || !alive() {
        return Err(WRITE);
    }
    atomic(&manifest, &bytes).map_err(|_| WRITE)?;
    transaction.commit();
    Ok(true)
}
impl Call {
    pub(super) fn shelf(&self, p: &mut Profile, out: &mut Answer) -> Result<Value> {
        // The transient recent catalog is scoped to this live board. It
        // neither reads nor writes shelf data. A concurrent shelf import
        // must not block a dialog pick or invalidate its file token.
        if self.method == "recentList" {
            return self.recent()?.view(self.places.as_ref());
        }
        if self.method == "recentChoose" {
            let recent = self.recent()?;
            let key = text(&self.args, "key");
            out.effect = if self.args["parent"] == true {
                Effect::Choose(recent.directory(key)?)
            } else if let Some(shot) = recent.shot(key) {
                let png = shot.load(&p.base)?;
                if !self.live() {
                    return Err(STALE);
                }
                Effect::Attachment(recent::Attachment::create(png, &self.active)?)
            } else {
                Effect::Choose(recent.resolve(key, false)?)
            };
            return Ok(json!(true));
        }
        let _guard = files::GUARD.lock().map_err(|_| BAD)?;
        let path = p.transfers.shelf_base.join("drop-shelf.json");
        let mut data = read_shelf(&path)?;
        let version = |v: &Value| digest(&serde_json::to_vec(v).map_err(|_| BAD)?);
        let method = self.method.as_str();
        let a = &self.args;
        if !matches!(method, "bootstrap" | "refresh") && self.stamp != version(&data)? {
            return Err(STALE);
        }
        let root = p.transfers.shelf_base.join("shelf-files");
        let mut value = json!(true);
        let mut changed = false;
        let mut cleanup = None;
        let mut restored = None;
        let mut created = None;
        let cols = data["columns"].as_array_mut().ok_or(BAD)?;
        let cid = text(a, "columnId");
        match method {
            "bootstrap" | "refresh" => {}
            "openFolder" => {
                documents::safe_dir(&root)?;
                out.effect = Effect::Open(root, false);
                return Ok(value);
            }
            "createColumn" | "renameColumn" => {
                let title = text(a, "name").trim();
                if title.is_empty()
                    || title.chars().count() > 48
                    || title.chars().any(char::is_control)
                {
                    return Err(STALE);
                }
                let icon = text(a, "icon");
                if method == "createColumn" {
                    let id = draft::id().ok_or(WRITE)?;
                    cols.push(json!({"id":id,"name":title,"icon":icon,"items":[]}));
                    data["activeColumnId"] = json!(id);
                    value = json!(id)
                } else {
                    let pos = index(cols, cid)?;
                    cols[pos]["name"] = json!(title);
                    cols[pos]["icon"] = json!(icon);
                }
                changed = true;
            }
            "reorderColumns" => {
                let order = ids(&a["columnIds"])?;
                if order.len() != cols.len()
                    || order.iter().collect::<HashSet<_>>().len() != cols.len()
                {
                    return Err(STALE);
                }
                *cols = order
                    .iter()
                    .map(|k| index(cols, k).map(|i| cols[i].clone()))
                    .collect::<Result<_>>()?;
                changed = true;
            }
            "clearColumn" | "deleteColumn" => {
                let i = index(cols, cid)?;
                let old = cols[i]["items"].as_array().ok_or(BAD)?;
                if !old.iter().map(|r| text(r, "id")).eq(ids(&a["itemIds"])?) {
                    return Err(STALE);
                }
                if method == "deleteColumn" {
                    let other = text(a, "neighborId");
                    let j = index(cols, other)?;
                    if i == j {
                        return Err(STALE);
                    }
                    let items = std::mem::take(cols[i]["items"].as_array_mut().ok_or(BAD)?);
                    cols[j]["items"].as_array_mut().ok_or(BAD)?.extend(items);
                    value = json!({"ok":true,"movedTo":cols[j]["name"]});
                    cols.remove(i);
                    if data["activeColumnId"] == cid {
                        data["activeColumnId"] = json!(other)
                    }
                } else {
                    if old.iter().any(|r| r["managed"] == true) {
                        return Err("此栏有收纳盒副本，请单独移除。");
                    }
                    value = json!(old.len());
                    cols[i]["items"] = json!([]);
                }
                changed = true
            }
            "pickFiles" | "pasteClipboardFiles" | "drop" => {
                let i = index(cols, cid)?;
                let mut add = vec![];
                for file in self.imported.iter().take(128) {
                    if !valid(file) {
                        continue;
                    }
                    let full = file.to_str().ok_or(STALE)?;
                    if cols
                        .iter()
                        .flat_map(|c| c["items"].as_array().unwrap())
                        .chain(add.iter())
                        .any(|r| text(r, "path").eq_ignore_ascii_case(full))
                    {
                        continue;
                    }
                    add.push(json!({"id":draft::id().ok_or(WRITE)?,"path":full,"addedAt":planner::now(),"managed":false,"contentType":"","originDir":""}));
                }
                if method == "pasteClipboardFiles" && add.is_empty() && self.imported.is_empty() {
                    let (kind, ext, bytes) = if let Some(v) =
                        a["localText"].as_str().filter(|v| v.len() <= 1 << 20)
                    {
                        ("text", "txt", v.as_bytes().to_vec())
                    } else if let Some(v) = a["localPng"].as_str() {
                        use base64::{engine::general_purpose::STANDARD, Engine};
                        let bytes = STANDARD.decode(v).map_err(|_| BAD)?;
                        if bytes.len() > photos::MAX || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                            return Err(BAD);
                        }
                        ("image", "png", bytes)
                    } else {
                        return Ok(json!(0));
                    };
                    let id = draft::id().ok_or(WRITE)?;
                    documents::safe_dir(&root)?;
                    let at = planner::now();
                    let stem = clip_stamp(kind, at).0;
                    let dst = (0..1000)
                        .map(|n| {
                            root.join(if n == 0 {
                                format!("{stem}.{ext}")
                            } else {
                                format!("{stem} ({n}).{ext}")
                            })
                        })
                        .find(|p| matches!(p.try_exists(), Ok(false)))
                        .ok_or(WRITE)?;
                    if !self.active.load(Ordering::Acquire) {
                        return Err(STALE);
                    }
                    let hash = digest(&bytes)?;
                    let count = a["localText"]
                        .as_str()
                        .map(|s| s.chars().count())
                        .unwrap_or_default();
                    documents::SaveTarget::from(dst.clone()).write(&bytes, || self.live())?;
                    add.push(json!({"id":id,"path":dst,"addedAt":at,"managed":true,"contentType":kind,"characters":count,"originDir":"","sha":hash}));
                    created = Some(dst)
                }
                changed = !add.is_empty();
                value = json!(add.len());
                cols[i]["items"]
                    .as_array_mut()
                    .ok_or(BAD)?
                    .splice(0..0, add);
                data["activeColumnId"] = json!(cid)
            }
            "processFiles" | "importItem" => {
                let output = self
                    .prepared
                    .as_ref()
                    .ok_or(BAD)?
                    .as_ref()
                    .map_err(|s| *s)?;
                if output.rows.is_empty() {
                    return Ok(output.reply.clone());
                }
                let i = index(cols, cid)?;
                cols[i]["items"]
                    .as_array_mut()
                    .ok_or(BAD)?
                    .splice(0..0, output.rows.iter().cloned());
                data["activeColumnId"] = json!(cid);
                value = output.reply.clone();
                if self.method == "processFiles" {
                    value["highlightItemId"] = output.rows[0]["id"].clone();
                }
                changed = true
            }
            "moveItems" => {
                let from = index(cols, cid)?;
                let to = index(cols, text(a, "targetId"))?;
                let keys = ids(&a["itemIds"])?;
                let selected: HashSet<_> = keys.iter().copied().collect();
                if to == from || keys.is_empty() || keys.len() > 128 || selected.len() != keys.len()
                {
                    return Err(STALE);
                }
                let src = cols[from]["items"].as_array_mut().ok_or(BAD)?;
                let (mut moved, keep): (Vec<_>, Vec<_>) = std::mem::take(src)
                    .into_iter()
                    .partition(|v| selected.contains(text(v, "id")));
                if moved.len() != keys.len() {
                    return Err(STALE);
                }
                *src = keep;
                let dest = cols[to]["items"].as_array_mut().ok_or(BAD)?;
                moved.append(dest);
                *dest = moved;
                data["activeColumnId"] = json!(text(a, "targetId"));
                changed = true;
            }
            "restoreItem" => {
                let i = index(cols, cid)?;
                let rows = cols[i]["items"].as_array_mut().ok_or(BAD)?;
                let verified = self
                    .prepared
                    .as_ref()
                    .ok_or(STALE)?
                    .as_ref()
                    .map_err(|e| *e)?;
                let (guard, receipt) =
                    batch::incoming::restore(&root, rows, verified, &self.active)?;
                restored = Some(guard);
                value = receipt;
                changed = true;
            }
            "reconcileDrag" => {
                // A native shell target can finish a move itself. Remove
                // only missing owned paths from this drag and this snapshot.
                for column in cols.iter_mut() {
                    let rows = column["items"].as_array_mut().ok_or(BAD)?;
                    let before = rows.len();
                    rows.retain(|r|{
                        let path=Path::new(text(r,"path"));
                        !(r["managed"]==true && path.parent()==Some(root.as_path()) && self.imported.iter().any(|p|p==path)
                            && matches!(path.symlink_metadata(),Err(e) if e.kind()==io::ErrorKind::NotFound))
                    });
                    changed |= rows.len() != before;
                }
            }
            "forgetMissing" => {
                // Dismissing a broken entry never requests a recycle. The
                // file can come back between painting the row and clicking X.
                let i = index(cols, cid)?;
                let rows = cols[i]["items"].as_array_mut().ok_or(BAD)?;
                let pos = index(rows, text(a, "itemId"))?;
                let file = Path::new(text(&rows[pos], "path"));
                if !matches!(file.symlink_metadata(),Err(e) if e.kind()==io::ErrorKind::NotFound) {
                    return Err(STALE);
                }
                rows.remove(pos);
                changed = true;
            }
            "removeItem" => {
                let i = index(cols, cid)?;
                let rows = cols[i]["items"].as_array_mut().ok_or(BAD)?;
                let slot = index(rows, text(a, "itemId"))?;
                let row = rows.remove(slot);
                if row["managed"] == true {
                    let file = PathBuf::from(text(&row, "path"));
                    if file.try_exists().map_err(|_| STALE)? {
                        if file.parent() != Some(&root)
                            || !batch::incoming::current(&file, &row, &self.active)
                        {
                            return Err(STALE);
                        }
                        cleanup = Some((file, i, slot, row));
                    }
                }
                changed = true
            }
            "chooseStored" | "openItem" | "revealItem" | "copyFiles" | "copyContent"
            | "startDrag" | "sendToPhone" => {
                let rows = cols[index(cols, cid)?]["items"].as_array().ok_or(BAD)?;
                let keys = if a["itemIds"].is_array() {
                    ids(&a["itemIds"])?
                } else {
                    vec![text(a, "itemId")]
                };
                if keys.is_empty() || keys.len() > 128 {
                    return Err(STALE);
                }
                let mut files = vec![];
                let mut owned = true;
                for key in keys {
                    let row = &rows[index(rows, key)?];
                    let file = PathBuf::from(text(row, "path"));
                    if !valid(&file) {
                        return Err(STALE);
                    }
                    if method == "copyContent" {
                        if row["managed"] != true || file.parent() != Some(&root) {
                            return Err(STALE);
                        }
                        let bytes = bounded(&file, photos::MAX).map_err(|_| STALE)?;
                        if digest(&bytes)? != text(row, "sha") {
                            return Err(STALE);
                        }
                        out.effect = match text(row, "contentType") {
                            "text" => Effect::Text(String::from_utf8(bytes).map_err(|_| BAD)?),
                            "image" => {
                                let pixels =
                                    super::super::super::clip::compatibility_pixels(&bytes);
                                Effect::Picture(bytes, pixels)
                            }
                            _ => return Err(STALE),
                        };
                        return Ok(json!(1));
                    }
                    owned &= row["managed"] == true && file.parent() == Some(root.as_path());
                    files.push(file)
                }
                out.effect = match method {
                    "sendToPhone" if self.recipient(a) => Effect::Queue(files, self.connection),
                    "sendToPhone" => return Err(STALE),
                    "chooseStored" => Effect::Choose(files.remove(0)),
                    "startDrag" => Effect::Drag(files, owned),
                    "copyFiles" => Effect::Copy(files),
                    _ => Effect::Open(files.remove(0), method == "revealItem"),
                };
                return Ok(value);
            }
            _ => return Err("此操作尚未接入。"),
        }
        if changed {
            let save = || -> Result<()> {
                if !self.active.load(Ordering::Acquire) {
                    return Err(STALE);
                }
                checked(&data)?;
                let bytes = serde_json::to_vec(&data).map_err(|_| WRITE)?;
                if bytes.len() > 8 << 20 {
                    return Err(WRITE);
                }
                if !self.live() {
                    return Err(STALE);
                }
                atomic(&path, &bytes).map_err(|_| WRITE)
            };
            if let Err(e) = save() {
                if let Some(file) = created {
                    let _ = fs::remove_file(file);
                }
                return Err(e);
            }
            if let Some(mut transaction) = restored {
                transaction.commit();
            }
            if let Some(Ok(output)) = &self.prepared {
                output.commit()
            }
            if let Some((file, column, slot, entry)) = cleanup {
                let _com = super::super::super::link::gallery::Apartment::new();
                // Shell operations can return success while a locked item
                // remains. Restore the exact row before reporting failure.
                let _ = files::recycle_verified(&file);
                if file.try_exists().unwrap_or(true) {
                    data["columns"][column]["items"]
                        .as_array_mut()
                        .ok_or(BAD)?
                        .insert(slot, entry);
                    let original = serde_json::to_vec(&data).map_err(|_| WRITE)?;
                    atomic(&path, &original)
                        .map_err(|_| "文件仍在收纳盒目录，请重新打开收纳盒。")?;
                    return Err("未能回收文件，已保留原记录。");
                }
            }
        }
        out.stamp = version(&data)?;
        out.revision += 1;
        for c in data["columns"].as_array_mut().ok_or(BAD)? {
            for entry in c["items"].as_array_mut().ok_or(BAD)? {
                let projected = item(entry)?;
                let icon = text(&projected, "iconKey");
                if !icon.is_empty() {
                    out.images
                        .insert(icon.into(), PathBuf::from(text(entry, "path")));
                }
                *entry = projected;
            }
        }
        data["revision"] = json!(out.revision);
        data["visible"] = json!(true);
        if self.connection != 0 && !self.phone.is_empty() {
            data["phoneName"] = json!(self.phone);
            data["phoneId"] = json!(self.connection.to_string());
            data["phoneGeneration"] = json!(self.session)
        }
        out.frame = Some(data);
        Ok(value)
    }
}
