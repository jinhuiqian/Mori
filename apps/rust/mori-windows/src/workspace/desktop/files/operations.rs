//! Local actions operate on a validated journal identity, never on a
//! remotely supplied path. A camera entry links to the inbox, not a copy.
use super::*;
pub(crate) static GUARD: Mutex<()> = Mutex::new(());
pub enum Display {
    Storage(storage::Report),
    Directory(PathBuf),
    Receipt(u128, &'static str),
}
pub enum Operation {
    Storage(storage::Request),
    Inbox,
    Save(String, documents::SaveTarget),
    Recycle(String),
}
fn current(path: &Path, j: &Job) -> Result<()> {
    if !j.available()
        || !documents::regular(path)
        || path.parent().is_none_or(Path::is_symlink)
        || fs::metadata(path).map_err(|_| IO)?.len() != j.size
        || protocol::digest_file(path, j.size)? != j.hash
    {
        return Err("文件已变化或移走，请重新选择。");
    }
    Ok(())
}
pub(crate) fn recycle_verified(path: &Path) -> windows::core::Result<()> {
    use windows::{
        core::HSTRING,
        Win32::{System::Com::*, UI::Shell::*},
    };
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
        op.SetOperationFlags(
            FOFX_RECYCLEONDELETE | FOF_ALLOWUNDO | FOF_SILENT | FOF_NOERRORUI | FOF_NOCONFIRMATION,
        )?;
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path.as_os_str()), None)?;
        op.DeleteItem(&item, None)?;
        op.PerformOperations()?;
        if op.GetAnyOperationsAborted()?.as_bool() {
            return Err(windows::core::Error::from_win32());
        }
    }
    Ok(())
}
#[test]
fn clearing_transfer_history_keeps_shelf_files_and_external_changes() {
    let base = std::env::temp_dir().join(format!("mori-shelf-outbox-{}", draft::id().unwrap()));
    fs::create_dir_all(&base).unwrap();
    let hub = Hub::load(&base).unwrap();
    let original = base.join("报价.txt");
    let store = base.join("shelf-files");
    fs::create_dir_all(&store).unwrap();
    fs::write(store.join("报价.txt"), "另一份文件").unwrap();
    for (i, bulk) in [false, true].into_iter().enumerate() {
        let expected = format!("版本{i}");
        fs::write(&original, &expected).unwrap();
        hub.prepare(&original).unwrap();
        let job = hub.snapshot().unwrap().jobs[0].clone();
        hub.cancel(&job.id, &job.wire).unwrap();
        assert!(hub.collect(&job).unwrap());
        assert!(!hub.collect(&job).unwrap());
        assert!(hub.take_shelf_change());
        let staged = hub.path(&job);
        assert!(staged.is_file());
        if bulk {
            hub.edit(Edit::ClearFinished(vec![(
                job.id.clone(),
                job.wire.clone(),
            )]))
            .unwrap();
        } else {
            hub.edit(Edit::Forget(job.id.clone(), job.wire.clone()))
                .unwrap();
        }
        assert!(!staged.exists());
        assert!(hub.take_shelf_change());
        assert!(hub.collect(&job).is_err());
        let data: Value =
            serde_json::from_slice(&fs::read(base.join("drop-shelf.json")).unwrap()).unwrap();
        let entries = data["columns"][1]["items"].as_array().unwrap();
        assert_eq!(entries.len(), i + 1);
        let row = &entries[0];
        assert_eq!(row["managed"], true);
        assert_eq!(row["movedIn"], false);
        assert_eq!(row["sha"], job.hash);
        let kept = PathBuf::from(row["path"].as_str().unwrap());
        assert_eq!(kept.parent().unwrap(), store);
        assert_eq!(fs::read_to_string(kept).unwrap(), expected);
        assert_eq!(fs::read_to_string(&original).unwrap(), expected);
        assert_eq!(
            fs::read_to_string(store.join("报价.txt")).unwrap(),
            "另一份文件"
        );
    }
    hub.prepare(&original).unwrap();
    let job = hub.snapshot().unwrap().jobs[0].clone();
    hub.cancel(&job.id, &job.wire).unwrap();
    let staged = hub.path(&job);
    fs::write(&staged, "版本Z").unwrap();
    hub.forget(&job.id, &job.wire).unwrap();
    assert_eq!(fs::read_to_string(staged).unwrap(), "版本Z");
    assert!(hub.alert.lock().unwrap().is_some());
    drop(hub);
    fs::remove_dir_all(base).unwrap();
}
impl Hub {
    pub(in super::super) fn preview_request(&self, id: &str) -> Result<inspector::Request> {
        let n = u128::from_str_radix(id, 16).map_err(|_| IO)?;
        let job = self
            .snapshot()?
            .jobs
            .iter()
            .find(|v| v.id == id && v.available())
            .cloned()
            .ok_or(IO)?;
        job.verify_folder()?;
        Ok(inspector::Request {
            origin: inspector::Origin::Transfer(n),
            path: self.path(&job),
            name: job.filename().into(),
            len: job.size,
            hash: Some(job.hash),
        })
    }
    pub fn operate(&self, op: Operation) -> Result<Option<Display>> {
        let _com = link::gallery::Apartment::new();
        if let Operation::Storage(request) = op {
            return Ok(Some(Display::Storage(self.storage(request))));
        }
        let key = match &op {
            Operation::Storage(_) => unreachable!(),
            Operation::Inbox => {
                let dir = self.open_inbox()?;
                return Ok(Some(Display::Directory(dir)));
            }
            Operation::Save(id, _) | Operation::Recycle(id) => id,
        };
        let job = self
            .snapshot()?
            .jobs
            .iter()
            .find(|v| v.id == *key && v.available())
            .cloned()
            .ok_or(IO)?;
        job.verify_folder()?;
        let path = self.path(&job);
        match op {
            Operation::Save(_, dest) => {
                dest.copy_from(&path, LIMIT, |size, sha| {
                    if self.retired.load(Ordering::Acquire) {
                        return Err(IO);
                    }
                    if size != job.size || !sha.eq_ignore_ascii_case(&job.hash) {
                        return Err("文件校验失败，未保存。");
                    }
                    Ok(())
                })?;
                return Ok(Some(Display::Receipt(
                    u128::from_str_radix(&job.id, 16).map_err(|_| IO)?,
                    "已另存",
                )));
            }
            Operation::Recycle(id) if job.inbound => {
                current(&path, &job)?;
                if self.retired.load(Ordering::Acquire) {
                    return Err(IO);
                }
                recycle_verified(&path).map_err(|_| "无法移到回收站，文件记录已保留。")?;
                if path.try_exists().unwrap_or(true) {
                    return Err(IO);
                }
                self.forget(&id, &job.wire)?;
            }
            _ => return Err(IO),
        }
        Ok(None)
    }
    pub(super) fn cleanup_sent(&self, jobs: &[Job]) {
        if jobs.is_empty() || self.retired.load(Ordering::Acquire) {
            return;
        }
        let Ok(links) = store::island::linked_paths(&self.shelf_base) else {
            self.warn("记录已移除，收纳盒暂时无法读取，已保留暂存文件。");
            return;
        };
        let live = || !self.retired.load(Ordering::Acquire);
        let mut kept = false;
        let mut shelf_changed = false;
        for job in jobs {
            if !live() {
                break;
            }
            if job.inbound || !self.path(job).try_exists().unwrap_or(true) {
                continue;
            }
            let result = handoff::retire_sent(&self.root, job, live, |path, file| {
                if links.is_empty() {
                    return Ok(false);
                }
                let key = path
                    .to_str()
                    .ok_or(io::ErrorKind::InvalidData)?
                    .replace('/', "\\")
                    .to_lowercase();
                if !links.contains(&key) {
                    return Ok(false);
                }
                let retained =
                    store::island::retain_sent_file(&self.shelf_base, path, file, &job.hash, live)
                        .map_err(|_| io::ErrorKind::InvalidData)?;
                shelf_changed |= retained;
                Ok(retained)
            });
            kept |= result.is_err();
        }
        if shelf_changed && !self.shelf_changed.swap(true, Ordering::AcqRel) {
            self.redraw();
        }
        if kept {
            self.warn("记录已移除。正在使用或已变化的文件已保留。");
        }
    }
    pub(super) fn collect(&self, j: &Job) -> Result<bool> {
        let _guard = GUARD.lock().map_err(|_| IO)?;
        if !j.inbound
            && !self.snapshot()?.jobs.iter().any(|row| {
                row.id == j.id && row.wire == j.wire && row.available() && row.hash == j.hash
            })
        {
            return Err(queue::CHANGED);
        }
        j.verify_folder()?;
        let path = self.path(j);
        if !documents::regular(&path) || self.retired.load(Ordering::Acquire) {
            return Err(IO);
        }
        let file = self.shelf_base.join("drop-shelf.json");
        let mut data: Value = match store::bounded(&file, 8 << 20) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| IO)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => json!({"version":2,"columns":[
                {"id":"files","name":"常用文件","icon":"folder","items":[]},
                {"id":"temp","name":"临时中转","icon":"tray","items":[]}
            ]}),
            _ => return Err(IO),
        };
        if data["version"] != 2 {
            return Err(IO);
        }
        let active = data["activeColumnId"].as_str().unwrap_or("temp").to_owned();
        let cols = data["columns"].as_array_mut().ok_or(IO)?;
        let path = path.to_str().ok_or(IO)?;
        if cols
            .iter()
            .flat_map(|c| c["items"].as_array().into_iter().flatten())
            .any(|e| {
                e["path"]
                    .as_str()
                    .is_some_and(|v| v.eq_ignore_ascii_case(path))
            })
        {
            return Ok(false);
        }
        let pos = cols
            .iter()
            .position(|c| c["id"] == "temp")
            .or_else(|| cols.iter().position(|c| c["id"] == active))
            .ok_or(IO)?;
        let column = &mut cols[pos];
        column["items"].as_array_mut().ok_or(IO)?.insert(
            0,
            json!({"id":draft::id().ok_or(IO)?,
            "path":path,"originDir":"","contentType":"","addedAt":planner::now(),"managed":false}),
        );
        let key = column["id"].clone();
        data["activeColumnId"] = key;
        if self.retired.load(Ordering::Acquire) {
            return Err(IO);
        }
        store::atomic(&file, &serde_json::to_vec(&data).map_err(|_| IO)?).map_err(|_| IO)?;
        // The earlier transfer notification precedes this commit. Refresh
        // the currently visible shelf only after its new link is readable.
        if !self.shelf_changed.swap(true, Ordering::AcqRel) {
            self.redraw();
        }
        Ok(true)
    }
}
