//! Off-thread imports. The caller's journal transaction owns every staged
//! file until the device, destination column and shelf revision check out.
use super::*;
use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
use windows_sys::Win32::{
    Foundation::GENERIC_READ,
    Storage::FileSystem::{
        FileRenameInfo, GetFileInformationByHandle, SetFileInformationByHandle,
        BY_HANDLE_FILE_INFORMATION, DELETE, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_RENAME_INFO, FILE_SHARE_READ,
    },
};
#[derive(Default)]
pub(in super::super) struct Moves(Vec<(File, PathBuf)>);
impl Moves {
    pub(in super::super) fn commit(&mut self) {
        self.0.clear();
    }
}
impl Drop for Moves {
    fn drop(&mut self) {
        for (file, original) in self.0.drain(..).rev() {
            // No replacement even if the source name was recreated during
            // a cancelled import. In that case keep the file in the shelf.
            let _ = rename(&file, &original);
        }
    }
}
/// Only the empty directories created by our own failed copy are removed.
/// Output drops its file transactions before this list.
#[derive(Default)]
pub(super) struct Directories(Vec<PathBuf>);
impl Directories {
    pub(super) fn commit(&mut self) {
        self.0.clear();
    }
}
impl Drop for Directories {
    fn drop(&mut self) {
        for dir in self.0.drain(..).rev() {
            let _ = fs::remove_dir(dir);
        }
    }
}
fn directory_key(file: &File) -> Result<String> {
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(INVALID_FILE);
    }
    let created = info.ftCreationTime;
    Ok(format!(
        "{:08x}-{:08x}{:08x}-{:08x}{:08x}",
        info.dwVolumeSerialNumber,
        info.nFileIndexHigh,
        info.nFileIndexLow,
        created.dwHighDateTime,
        created.dwLowDateTime
    ))
}
fn folder_handle(dir: &Path) -> Result<File> {
    fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(dir)
        .map_err(|_| INVALID_FILE)
}
pub(in super::super) fn current(file: &Path, row: &Value, active: &AtomicBool) -> bool {
    if !valid(file) {
        return false;
    }
    if file.is_dir() {
        folder_handle(file)
            .and_then(|f| directory_key(&f))
            .is_ok_and(|value| row["folderKey"] == value)
    } else {
        documents::regular(file)
            && File::open(file)
                .ok()
                .and_then(|mut f| file_sha(&mut f, active).ok())
                .is_some_and(|hash| row["sha"] == hash)
    }
}
fn copy_folder(src: &Path, dst: &Path, call: &Call, out: &mut Output) -> Result<String> {
    let mut todo = vec![(src.to_owned(), dst.to_owned())];
    while let Some((from, to)) = todo.pop() {
        call.check_job()?;
        if !valid(&from) {
            return Err(INVALID_FILE);
        }
        fs::create_dir(&to).map_err(|_| WRITE)?;
        out.directories
            .get_mut()
            .map_err(|_| WRITE)?
            .0
            .push(to.clone());
        if !valid(&to) {
            return Err(INVALID_FILE);
        }
        for entry in fs::read_dir(&from).map_err(|_| INVALID_FILE)? {
            call.check_job()?;
            let entry = entry.map_err(|_| INVALID_FILE)?;
            let child = entry.path();
            if !valid(&child) {
                return Err(INVALID_FILE);
            }
            let target = to.join(entry.file_name());
            if entry.file_type().map_err(|_| INVALID_FILE)?.is_dir() {
                todo.push((child, target));
            } else {
                documents::copy(
                    &child,
                    &target,
                    u64::MAX,
                    out.files.get_mut().map_err(|_| WRITE)?,
                )?;
            }
        }
    }
    let file = folder_handle(dst)?;
    let key = directory_key(&file)?;
    out.handles.push(file);
    Ok(key)
}
fn movable(path: &Path) -> Option<File> {
    fs::OpenOptions::new()
        .access_mode(GENERIC_READ | DELETE)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()
}
fn origin<'a>(root: &Path, row: &'a Value) -> Result<(&'a Path, &'a Path, &'a str)> {
    let source = Path::new(text(row, "path"));
    let dir = Path::new(text(row, "originDir"));
    let original = text(row, "originName");
    if source.parent() != Some(root)
        || row["managed"] != true
        || row["movedIn"] != true
        || !valid(dir)
        || !dir.is_dir()
        || !valid(source)
        || protected(dir, root)
        || !documents::leaf(original)
    {
        return Err(STALE);
    }
    Ok((source, dir, original))
}

// Untrusted clipboard formats and copied files never qualify for Undo.
// Verify the entire set on the file worker and hold the exact file handles
// through the short, revision-checked journal transaction.
pub(in super::super) fn verify_moves(
    root: &Path,
    rows: &[Value],
    args: &Value,
    active: &AtomicBool,
) -> Result<Output> {
    let keys = if args.get("itemIds").is_some() {
        ids(&args["itemIds"])?
    } else {
        vec![text(args, "itemId")]
    };
    if keys.is_empty()
        || keys.len() > 128
        || keys.iter().collect::<HashSet<_>>().len() != keys.len()
    {
        return Err(STALE);
    }
    let mut out = Output::new();
    for id in keys {
        if !active.load(Ordering::Acquire) {
            return Err(STALE);
        }
        let row = &rows[index(rows, id)?];
        let (source, _, _) = origin(root, row)?;
        let mut file = movable(source).ok_or(WRITE)?;
        let matched = if source.is_dir() {
            row["folderKey"] == directory_key(&file)?
        } else {
            row["sha"] == file_sha(&mut file, active)?
        };
        if !matched {
            return Err(STALE);
        }
        out.handles.push(file);
        out.rows.push(row.clone());
    }
    Ok(out)
}

pub(in super::super) fn restore(
    root: &Path,
    rows: &mut Vec<Value>,
    verified: &Output,
    active: &AtomicBool,
) -> Result<(Moves, Value)> {
    if verified.rows.is_empty() || verified.rows.len() != verified.handles.len() {
        return Err(STALE);
    }
    let mut moves = Moves::default();
    let mut positions = Vec::with_capacity(verified.rows.len());
    let mut renamed = 0;
    let mut label = String::new();
    for (file, row) in verified.handles.iter().zip(&verified.rows) {
        let i = index(rows, text(row, "id"))?;
        if rows[i] != *row || !active.load(Ordering::Acquire) {
            return Err(STALE);
        }
        let (source, dir, original) = origin(root, row)?;
        // Resolve collisions at move time. The OS also refuses replacement
        // if the name becomes occupied between this check and the rename.
        let target = destination(dir, Path::new(original))?;
        let locked = file.try_clone().map_err(|_| WRITE)?;
        if !rename(&locked, &target) {
            return Err(WRITE);
        }
        moves.0.push((locked, source.to_owned()));
        positions.push(i);
        if target.file_name() != Some(std::ffi::OsStr::new(original)) {
            renamed += 1;
        }
        if verified.rows.len() == 1 {
            label = dir
                .file_name()
                .unwrap_or(dir.as_os_str())
                .to_string_lossy()
                .into_owned();
        }
    }
    positions.sort_unstable();
    for i in positions.into_iter().rev() {
        rows.remove(i);
    }
    Ok((
        moves,
        json!({"ok":true,"count":verified.rows.len(),"renamed":renamed,"targetLabel":label}),
    ))
}

// A file kept in the shelf can outlive its transfer history. Use the
// already verified handle. If saving the new reference fails, Moves puts
// that same file back, without ever replacing a newly occupied name.
pub(in super::super) fn adopt_verified(
    root: &Path,
    source: &Path,
    file: &File,
) -> Result<(Moves, PathBuf)> {
    documents::safe_dir(root)?;
    if !valid(root) {
        return Err(STALE);
    }
    let target = destination(root, source)?;
    let hold = file.try_clone().map_err(|_| WRITE)?;
    if !rename(&hold, &target) {
        return Err(WRITE);
    }
    Ok((Moves(vec![(hold, source.to_owned())]), target))
}

fn rename(file: &File, path: &Path) -> bool {
    let name = path.as_os_str().encode_wide().collect::<Vec<_>>();
    if !path.is_absolute() || name.len() > 32767 {
        return false;
    }
    let size = std::mem::size_of::<FILE_RENAME_INFO>() + name.len() * 2;
    let mut storage = vec![0usize; size.div_ceil(std::mem::size_of::<usize>())];
    // FILE_RENAME_INFO includes a trailing UTF-16 array and is pointer
    // aligned. The zeroed header keeps ReplaceIfExists false.
    unsafe {
        let info = storage.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        (*info).FileNameLength = (name.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(
            name.as_ptr(),
            std::ptr::addr_of_mut!((*info).FileName).cast::<u16>(),
            name.len(),
        );
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileRenameInfo,
            info.cast(),
            size as u32,
        ) != 0
    }
}
fn protected(src: &Path, profile: &Path) -> bool {
    let value = src.to_string_lossy().to_lowercase();
    let value = value.trim_start_matches(r"\\?\");
    let under = |dir: &Path| {
        value.starts_with(&format!(
            "{}\\",
            dir.to_string_lossy()
                .to_lowercase()
                .trim_start_matches(r"\\?\")
                .trim_end_matches('\\')
        ))
    };
    under(profile)
        || ["WinDir", "ProgramFiles", "ProgramFiles(x86)", "ProgramData"]
            .into_iter()
            .filter_map(std::env::var_os)
            .any(|dir| under(Path::new(&dir)))
}
fn destination(root: &Path, source: &Path) -> Result<PathBuf> {
    let name = source
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|v| documents::leaf(v))
        .ok_or(NAME)?;
    let stem = source
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|v| !reserved(v))
        .ok_or(NAME)?;
    let suffix = &name[stem.len()..];
    for n in 1..=999 {
        let leaf = if n == 1 {
            name.to_owned()
        } else {
            format!("{stem} ({n}){suffix}")
        };
        if !documents::leaf(&leaf) {
            return Err(NAME);
        }
        let candidate = root.join(leaf);
        if matches!(candidate.symlink_metadata(),Err(e) if e.kind()==io::ErrorKind::NotFound) {
            return Ok(candidate);
        }
    }
    Err(WRITE)
}
pub(super) fn prepare(call: &Call, profile: &Path, input: &DropData) -> Result<Output> {
    let root = profile.join("shelf-files");
    documents::safe_dir(&root)?;
    if !valid(&root) {
        return Err(WRITE);
    }
    let mut out = Output::new();
    let mut moved_ids = Vec::new();
    match input {
        DropData::Files(paths, copy_only) => {
            if paths.is_empty() || paths.len() > 128 {
                return Err(INVALID_FILE);
            }
            let mut seen = HashSet::new();
            for src in paths {
                call.check_job()?;
                if !seen.insert(src.to_string_lossy().to_lowercase()) {
                    continue;
                }
                if !valid(src) {
                    return Err(INVALID_FILE);
                }
                let id = draft::id().ok_or(WRITE)?;
                let folder = src.is_dir();
                if folder {
                    // A drag of Desktop, a drive root or an ancestor of
                    // Mori's own data must never recurse into the staging tree.
                    let full = src.canonicalize().map_err(|_| INVALID_FILE)?;
                    let here = root.canonicalize().map_err(|_| WRITE)?;
                    if src.parent().is_none() || full == here || protected(&here, &full) {
                        return Err(INVALID_FILE);
                    }
                } else if !documents::regular(src) {
                    return Err(INVALID_FILE);
                }
                let path = destination(&root, src)?;
                let moved = if !copy_only && !protected(src, profile) {
                    movable(src)
                } else {
                    None
                };
                let mut moved_in = false;
                let mut folder_key = String::new();
                let sha = if let Some(file) = moved.filter(|file| rename(file, &path)) {
                    // Keep the same file handle until commit. A failed hash
                    // or a discarded worker result rolls the rename back.
                    let token = out.moved.get_mut().map_err(|_| WRITE)?;
                    token.0.push((file, src.clone()));
                    moved_in = true;
                    moved_ids.push(id.clone());
                    let guard = &mut token.0.last_mut().unwrap().0;
                    if folder {
                        folder_key = directory_key(guard)?;
                        String::new()
                    } else {
                        file_sha(guard, &call.active)?
                    }
                } else if folder {
                    folder_key = copy_folder(src, &path, call, &mut out)?;
                    String::new()
                } else {
                    let source = fs::OpenOptions::new()
                        .read(true)
                        .share_mode(FILE_SHARE_READ)
                        .open(src)
                        .map_err(|_| INVALID_FILE)?;
                    let len = source.metadata().map_err(|_| INVALID_FILE)?.len();
                    let (_, sha) = documents::copy_stream(
                        source,
                        len,
                        &path,
                        u64::MAX,
                        out.files.get_mut().map_err(|_| WRITE)?,
                    )?;
                    out.handles.push(
                        fs::OpenOptions::new()
                            .read(true)
                            .share_mode(FILE_SHARE_READ)
                            .open(&path)
                            .map_err(|_| WRITE)?,
                    );
                    sha
                };
                out.rows.push(json!({"id":id,"path":path,"managed":true,"sha":sha,"contentType":"","originDir":src.parent(),"originName":src.file_name().and_then(|n|n.to_str()),"movedIn":moved_in,"folderKey":folder_key,"addedAt":planner::now()}));
            }
        }
        _ => {
            let converted;
            let (ext, kind, bytes) = match input {
                DropData::Text(t)
                    if !t.trim().is_empty() && !t.contains('\0') && t.len() <= 1 << 20 =>
                {
                    ("txt", "text", t.as_bytes())
                }
                DropData::Png(v)
                    if v.len() <= photos::MAX && v.starts_with(b"\x89PNG\r\n\x1a\n") =>
                {
                    if crate::todo::picture::decode_bounded(v, 8192, 12_000_000).is_none() {
                        return Err(IMAGE);
                    }
                    ("png", "image", v.as_slice())
                }
                DropData::Dib(data) => {
                    converted = photos::dib(data).ok_or(IMAGE)?;
                    ("png", "image", converted.as_slice())
                }
                _ => return Err(INVALID_FILE),
            };
            let at = planner::now();
            out.add(
                &root,
                &super::super::shelf::clip_stamp(kind, at).0,
                ext,
                bytes,
            )?;
            out.rows[0]["addedAt"] = json!(at);
            if let DropData::Text(value) = input {
                out.rows[0]["characters"] = json!(value.chars().count());
            }
            out.rows[0]["contentType"] = json!(kind);
        }
    }
    call.check_job()?;
    let is_files = matches!(input, DropData::Files(..));
    let copied = if is_files {
        out.rows.len() - moved_ids.len()
    } else {
        0
    };
    out.reply = json!({"imported":out.rows.len(),"copied":copied,"moved":!moved_ids.is_empty(),
        "highlightItemId":moved_ids.first().map(String::as_str).or_else(||out.rows.first().map(|item|text(item,"id"))),
        "movedIds":moved_ids,"columnId":text(&call.args,"columnId")});
    Ok(out)
}

#[test]
fn shelf_batch_undo_protects_copies_collisions_and_rolls_back_missing_folders() {
    let base = std::env::temp_dir().join(format!("mori-undo-{}", draft::id().unwrap()));
    let root = base.join("profile");
    let (mut profile, _) = Profile::open(root.clone()).unwrap();
    let second = base.join("from");
    fs::create_dir_all(&second).unwrap();
    let a = base.join("report.txt");
    let b = second.join("spec.txt");
    let retained = base.join("copy.txt");
    fs::write(&a, "first").unwrap();
    fs::write(&b, "second").unwrap();
    fs::write(&retained, "retained").unwrap();
    let mut call = Call::new(
        profile.book.current.clone(),
        1,
        Arc::new(AtomicBool::new(true)),
        false,
    );
    call.method = "bootstrap".into();
    call.stamp = call.clone().run(&mut profile).stamp;
    call.method = "importItem".into();
    call.args = json!({"columnId":"temp"});
    // The open reader permits copying but prevents renaming this item.
    let holder = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&retained)
        .unwrap();
    call.drop_data = Some(Arc::new(DropData::Files(
        vec![retained.clone(), a.clone(), b.clone()],
        false,
    )));
    let stage = |v: &Call| {
        let mut task = v.clone();
        task.prepared = Some(Ok(Arc::new(v.prepare_files(&root).unwrap())));
        task
    };
    let imported = stage(&call).run(&mut profile);
    drop(holder);
    let receipt = imported.result.unwrap();
    assert_eq!(receipt["copied"], 1);
    let keys = receipt["movedIds"].as_array().unwrap();
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0], receipt["highlightItemId"]);
    assert!(retained.exists() && !a.exists() && !b.exists());
    let shelf = root.join("shelf-files");
    call.method = "restoreItem".into();
    call.drop_data = None;
    call.stamp = imported.stamp;
    call.args["itemIds"] = json!([keys[0], keys[0]]);
    assert!(call.prepare_files(&root).is_err());
    call.args["itemIds"] = json!(keys);
    let mut stale = stage(&call);
    stale.stamp.clear();
    assert!(stale.run(&mut profile).result.is_err());
    let pending = stage(&call);
    fs::remove_dir(&second).unwrap();
    assert!(pending.run(&mut profile).result.is_err());
    assert!(!a.exists());
    assert_eq!(
        fs::read_to_string(shelf.join("report.txt")).unwrap(),
        "first"
    );
    assert_eq!(
        fs::read_to_string(shelf.join("spec.txt")).unwrap(),
        "second"
    );
    fs::create_dir(&second).unwrap();
    fs::write(&a, "newer").unwrap();
    let undo = stage(&call).run(&mut profile);
    let receipt = undo.result.unwrap();
    assert_eq!(
        (receipt["count"].as_u64(), receipt["renamed"].as_u64()),
        (Some(2), Some(1))
    );
    assert_eq!(fs::read_to_string(&a).unwrap(), "newer");
    assert_eq!(
        fs::read_to_string(base.join("report (2).txt")).unwrap(),
        "first"
    );
    assert_eq!(fs::read_to_string(&b).unwrap(), "second");
    assert_eq!(fs::read_to_string(&retained).unwrap(), "retained");
    assert_eq!(
        fs::read_to_string(shelf.join("copy.txt")).unwrap(),
        "retained"
    );
    assert_eq!(
        undo.frame.unwrap()["columns"][1]["items"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(call.prepare_files(&root).is_err());
    drop(profile);
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn shelf_import_preserves_duplicate_sources_and_reverts_stale_moves() {
    let base = std::env::temp_dir().join(format!("mori-import-{}", draft::id().unwrap()));
    let root = base.join("profile");
    let (mut profile, _) = Profile::open(root.clone()).unwrap();
    let file = base.join("季度报表.txt");
    fs::write(&file, "测试用文件").unwrap();
    let mut job = Call::new(
        profile.book.current.clone(),
        1,
        Arc::new(AtomicBool::new(true)),
        false,
    );
    job.method = "bootstrap".into();
    job.stamp = job.clone().run(&mut profile).stamp;
    job.method = "importItem".into();
    job.args = json!({"columnId":"temp"});
    job.drop_data = Some(Arc::new(DropData::Files(vec![file.clone()], true)));
    let submit = |call: &Call, profile: &mut Profile, stale: bool| {
        let mut req = call.clone();
        let output = call.prepare_files(&root).unwrap();
        if stale {
            req.stamp.clear();
        }
        req.prepared = Some(Ok(Arc::new(output)));
        req.run(profile)
    };
    let saved = submit(&job, &mut profile, false);
    assert!(saved.result.is_ok() && file.is_file());
    let dir = root.join("shelf-files");
    assert_eq!(
        fs::read_to_string(dir.join("季度报表.txt")).unwrap(),
        "测试用文件"
    );
    job.stamp = saved.stamp;
    job.drop_data = Some(Arc::new(DropData::Files(vec![file.clone()], false)));
    assert!(submit(&job, &mut profile, true).result.is_err());
    assert!(file.is_file() && !dir.join("季度报表 (2).txt").exists());
    let moved = submit(&job, &mut profile, false);
    assert!(moved.result.is_ok() && !file.exists());
    assert_eq!(
        fs::read_to_string(dir.join("季度报表 (2).txt")).unwrap(),
        "测试用文件"
    );
    job.stamp = moved.stamp;
    let mut restore = job.clone();
    restore.drop_data = None;
    restore.method = "restoreItem".into();
    restore.args["itemId"] = moved.result.unwrap()["highlightItemId"].clone();
    let undone = submit(&restore, &mut profile, false);
    assert_eq!(undone.result.unwrap()["ok"], true);
    assert!(file.exists() && !dir.join("季度报表 (2).txt").exists());
    job.stamp = undone.stamp;
    let folder = base.join("待发材料");
    fs::create_dir_all(folder.join("子目录")).unwrap();
    fs::write(folder.join("子目录/原件.txt"), "原件").unwrap();
    job.drop_data = Some(Arc::new(DropData::Files(vec![folder.clone()], false)));
    let folder_move = submit(&job, &mut profile, false);
    assert_eq!(folder_move.result.as_ref().unwrap()["moved"], true);
    assert!(!folder.exists() && dir.join("待发材料/子目录/原件.txt").exists());
    let row = folder_move.result.unwrap()["highlightItemId"].clone();
    let action = |method: &str| {
        let mut v = job.clone();
        v.drop_data = None;
        v.method = method.into();
        v.stamp = folder_move.stamp.clone();
        v.args["itemId"] = row.clone();
        v
    };
    assert!(matches!(
        action("startDrag").run(&mut profile).effect,
        Effect::Drag(_, true)
    ));
    let restored = submit(&action("restoreItem"), &mut profile, false);
    assert_eq!(restored.result.unwrap()["ok"], true);
    assert_eq!(
        fs::read_to_string(folder.join("子目录/原件.txt")).unwrap(),
        "原件"
    );
    job.stamp = restored.stamp;
    job.drop_data = Some(Arc::new(DropData::Files(vec![folder.clone()], true)));
    assert!(submit(&job, &mut profile, true).result.is_err());
    assert!(folder.is_dir() && !dir.join("待发材料").exists());
    let copy = submit(&job, &mut profile, false);
    assert_eq!(copy.result.unwrap()["moved"], false);
    assert!(folder.is_dir() && dir.join("待发材料/子目录/原件.txt").is_file());
    job.stamp = copy.stamp;
    job.drop_data = Some(Arc::new(DropData::Text("会议文字".into())));
    let text = submit(&job, &mut profile, false);
    let frame = text.frame.unwrap();
    let pasted = &frame["columns"][1]["items"][0];
    assert_eq!(pasted["contentType"], "text");
    assert_eq!(pasted["characters"], 4);
    assert!(!pasted.to_string().contains("会议文字"));
    let name = pasted["name"].as_str().unwrap();
    assert!(name.starts_with("文字片段-") && name.ends_with(".txt"));
    assert_eq!(fs::read_to_string(dir.join(name)).unwrap(), "会议文字");
    job.stamp = text.stamp;
    let pixels = crate::todo::picture::Pixels(2, 1, vec![0, 0, 255, 255, 255, 0, 0, 255]);
    let png = Arc::new(crate::workspace::desktop::history::encode(pixels).unwrap());
    job.drop_data = Some(Arc::new(DropData::Png(png.clone())));
    let picture = submit(&job, &mut profile, false);
    let saved = picture.result.unwrap();
    let mut choose = job.clone();
    choose.method = "chooseStored".into();
    choose.drop_data = None;
    choose.stamp = picture.stamp.clone();
    choose.args = json!({"columnId":"temp","itemId":saved["highlightItemId"]});
    let super::super::Effect::Choose(path) = choose.run(&mut profile).effect else {
        panic!("stored picture unavailable")
    };
    assert_eq!(fs::read(&path).unwrap(), *png);
    job.stamp = picture.stamp;
    job.drop_data = Some(Arc::new(DropData::Png(Arc::new(b"not an image".to_vec()))));
    assert!(job.prepare_files(&root).is_err());
    drop(profile);
    fs::remove_dir_all(base).unwrap();
}
