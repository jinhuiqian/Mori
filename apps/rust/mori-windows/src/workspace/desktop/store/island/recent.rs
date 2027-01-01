//! Opaque, per-view recent entries. Resolve against the same physical file
//! metadata at selection time, never against a path supplied by the panel.
use super::super::super::{disk, history, library, link::gallery};
mod attachments;
mod places;
mod saved;
use super::*;
pub(crate) use attachments::Attachment;
pub(in super::super::super) use places::save_places;
pub(crate) use places::Places;
pub(crate) use saved::Saved;
use std::{os::windows::fs::MetadataExt, sync::OnceLock};
use windows_sys::Win32::Storage::FileSystem::*;
pub(crate) type Catalog = Arc<OnceLock<Result<Recent>>>;
#[derive(Default, Clone)]
pub(crate) struct Recent {
    items: Vec<Entry>,
    destinations: bool,
    pub(crate) inbox_pending: bool,
}
#[derive(Clone)]
struct Entry {
    path: PathBuf,
    key: String,
    source: &'static str,
    latest_file: Option<String>,
    folder: bool,
    at: i64,
    identity: (u64, u64, u64),
    shot: Option<history::RecentShot>,
}
fn folder_label(path: &Path) -> String {
    if let Some(leaf) = path.file_name() {
        return leaf.to_string_lossy().into_owned();
    }
    path.to_str()
        .and_then(|v| v.as_bytes().first())
        .filter(|v| v.is_ascii_alphabetic())
        .map(|drive| format!("{} 盘", *drive as char))
        .unwrap_or_default()
}
impl Entry {
    fn visual(&self) -> bool {
        !self.folder
            && (self.shot.is_some()
                || self
                    .path
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|ext| {
                        matches!(
                            ext.to_ascii_lowercase().as_str(),
                            "jpg"
                                | "jpeg"
                                | "png"
                                | "webp"
                                | "gif"
                                | "bmp"
                                | "heic"
                                | "avif"
                                | "tif"
                                | "tiff"
                        )
                    }))
    }
    // Include only the nearest distinguishing ancestor. Neither the absolute
    // path nor a usable file name from the UI authorizes a later selection.
    fn location(&self, others: &[&Entry]) -> (String, bool) {
        if let Some(shot) = &self.shot {
            return (shot.size.clone(), false);
        }
        let mut matches = others
            .iter()
            .copied()
            .filter(|other| !std::ptr::eq(*other, self))
            .collect::<Vec<_>>();
        let duplicate = !matches.is_empty();
        let Some(parent) = self.path.parent() else {
            return (String::new(), duplicate);
        };
        let leaf = folder_label(parent);
        for (depth, dir) in parent.ancestors().enumerate().take(12) {
            if matches.is_empty() {
                break;
            }
            let name = folder_label(dir);
            matches.retain(|other| {
                other
                    .path
                    .ancestors()
                    .nth(depth + 1)
                    .is_some_and(|candidate| folder_label(candidate).eq_ignore_ascii_case(&name))
            });
            if depth > 0 && matches.is_empty() {
                return (format!("{name} › {leaf}"), true);
            }
        }
        (leaf, duplicate)
    }
}
fn local(path: &Path) -> bool {
    let Some(name) = path.to_str() else {
        return false;
    };
    let b = name.as_bytes();
    if b.len() < 3 || !b[0].is_ascii_alphabetic() || &b[1..3] != b":\\" || name[2..].contains(':') {
        return false;
    }
    // DRIVE_REMOVABLE / DRIVE_FIXED. Never enumerate a mapped network drive.
    unsafe { matches!(GetDriveTypeW([b[0] as u16, 58, 92, 0].as_ptr()), 2 | 3) }
}
fn metadata(path: &Path, folder: bool) -> Option<(u64, u64, u64)> {
    identity(fs::symlink_metadata(path).ok()?, folder)
}
fn identity(m: fs::Metadata, folder: bool) -> Option<(u64, u64, u64)> {
    if m.file_attributes()
        & (FILE_ATTRIBUTE_HIDDEN
            | FILE_ATTRIBUTE_SYSTEM
            | FILE_ATTRIBUTE_REPARSE_POINT
            | FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_TEMPORARY)
        != 0
        || m.is_dir() != folder
        || !folder && (!m.is_file() || m.len() == 0)
    {
        return None;
    }
    Some((
        m.creation_time(),
        if folder { 0 } else { m.last_write_time() },
        if folder { 0 } else { m.len() },
    ))
}
fn accepted(path: &Path, docs: bool) -> bool {
    let Some(name) = path.file_name().and_then(|p| p.to_str()) else {
        return false;
    };
    let ext = path
        .extension()
        .and_then(|p| p.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if name.starts_with(['.', '~']) || !documents::leaf(name) {
        return false;
    }
    if docs {
        return matches!(
            ext.as_str(),
            "pdf"
                | "doc"
                | "docx"
                | "xlsx"
                | "xls"
                | "ppt"
                | "pptx"
                | "rtf"
                | "csv"
                | "wps"
                | "et"
                | "dps"
                | "txt"
                | "md"
                | "odt"
                | "ods"
                | "png"
                | "jpg"
                | "jpeg"
                | "webp"
                | "heic"
                | "gif"
                | "zip"
                | "7z"
                | "rar"
                | "mp4"
                | "mov"
        );
    }
    !matches!(
        ext.as_str(),
        "tmp"
            | "part"
            | "partial"
            | "crdownload"
            | "download"
            | "opdownload"
            | "td"
            | "aria2"
            | "!ut"
            | "bc!"
            | "temp"
            | "bin"
            | "sys"
            | "ini"
            | "db"
            | "dat"
            | "manifest"
            | "lock"
            | "torrent"
            | "luma-part"
            | "exe"
            | "com"
            | "msi"
            | "bat"
            | "cmd"
            | "vbs"
            | "js"
            | "lnk"
            | "url"
            | "pif"
            | "scr"
            | "reg"
            | "ps1"
            | "dll"
            | "hta"
    )
}
pub(crate) fn explorer(max: i32) -> Vec<(usize, PathBuf)> {
    use windows::{
        core::{Interface, PCWSTR, PWSTR, VARIANT},
        Win32::{
            System::Com::{CoCreateInstance, CLSCTX_LOCAL_SERVER},
            UI::Shell::*,
        },
    };
    let _apartment = gallery::Apartment::new();
    unsafe {
        let Ok(list): windows::core::Result<IShellWindows> =
            CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)
        else {
            return vec![];
        };
        (0..list.Count().unwrap_or(0).min(max))
            .filter_map(|i| {
                let browser: IWebBrowser2 = list.Item(&VARIANT::from(i)).ok()?.cast().ok()?;
                let url = browser.LocationURL().ok()?;
                if !url.to_string().starts_with("file:///") {
                    return None;
                }
                let mut buf = [0u16; 2048];
                let mut len = buf.len() as u32;
                PathCreateFromUrlW(PCWSTR(url.as_ptr()), PWSTR(buf.as_mut_ptr()), &mut len, 0)
                    .ok()?;
                Some((
                    browser.HWND().ok()?.0 as usize,
                    PathBuf::from(String::from_utf16(&buf[..len as usize]).ok()?),
                ))
            })
            .collect()
    }
}
impl Recent {
    fn recent_documents(&mut self, request: &Call) {
        use windows::{
            core::{Interface, PCWSTR},
            Win32::{System::Com::*, UI::Shell::*},
        };
        let _apartment = gallery::Apartment::new();
        let folder = unsafe {
            let Ok(s) = SHGetKnownFolderPath(&FOLDERID_Recent, KF_FLAG_DONT_VERIFY, None) else {
                return;
            };
            let path = s.to_string();
            CoTaskMemFree(Some(s.as_ptr().cast()));
            let Ok(path) = path else { return };
            PathBuf::from(path)
        };
        if !local(&folder) || !shelf::valid(&folder) {
            return;
        }
        let Ok(entries) = fs::read_dir(folder) else {
            return;
        };
        let cutoff = planner::now() - 7 * 86400000;
        let mut links = vec![];
        for e in entries.take(2048).flatten() {
            if !request.live() {
                return;
            }
            let path = e.path();
            if !path
                .extension()
                .is_some_and(|v| v.eq_ignore_ascii_case("lnk"))
                || !path
                    .file_stem()
                    .is_some_and(|v| accepted(Path::new(v), true))
            {
                continue;
            }
            if let Some((_, at, _)) = e.metadata().ok().and_then(|m| identity(m, false)) {
                if (at / 10000) as i64 - 11644473600000 >= cutoff {
                    links.push((at, path))
                }
            }
        }
        links.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        let begin = std::time::Instant::now();
        for (opened, lnk) in links.into_iter().take(28) {
            if !request.live() || begin.elapsed().as_millis() > 200 {
                break;
            }
            let resolve = || unsafe {
                // Inspect raw local targets only. Do not resolve or execute shortcuts.
                let shortcut: IShellLinkW =
                    CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
                let file: IPersistFile = shortcut.cast().ok()?;
                let path = crate::data::wide(lnk.to_str()?);
                file.Load(PCWSTR(path.as_ptr()), STGM_READ).ok()?;
                let mut buf = [0; 2048];
                shortcut
                    .GetPath(&mut buf, null_mut(), SLGP_RAWPATH.0 as u32)
                    .ok()?;
                Some(PathBuf::from(
                    String::from_utf16(&buf[..buf.iter().position(|b| *b == 0)?]).ok()?,
                ))
            };
            if let Some(p) = resolve().filter(|p| local(p) && accepted(p, true) && shelf::valid(p))
            {
                // A report opened today is recent even if last edited months ago.
                let at = (opened / 10_000) as i64 - 11_644_473_600_000;
                self.add(p, "最近打开", false, Some(at));
            }
        }
    }
    fn add(&mut self, path: PathBuf, source: &'static str, folder: bool, received: Option<i64>) {
        let Some(identity) = metadata(&path, folder) else {
            return;
        };
        let at = received.unwrap_or((identity.0.max(identity.1) / 10000) as i64 - 11644473600000);
        self.add_known(
            path,
            source,
            folder,
            at,
            identity,
            planner::now() - 7 * 86_400_000,
        )
    }
    fn add_known(
        &mut self,
        path: PathBuf,
        source: &'static str,
        folder: bool,
        at: i64,
        identity: (u64, u64, u64),
        cutoff: i64,
    ) {
        if !folder && at < cutoff {
            return;
        }
        // In Save As the target is the folder. Keep its newest document as
        // a hint, so a batch of downloads never crowds out the other locations.
        let directory = self.destinations && !folder;
        let target = if directory {
            let Some(parent) = path.parent() else { return };
            parent
        } else {
            &path
        };
        if let Some(existing) = self
            .items
            .iter_mut()
            .find(|v| v.path.as_os_str().eq_ignore_ascii_case(target.as_os_str()))
        {
            if directory && existing.at < at {
                existing.at = at;
                existing.latest_file = Some(folder_label(&path));
                if matches!(source, "桌面" | "下载" | "文档") {
                    existing.source = source;
                }
            } else if !directory
                && matches!(source, "手机接收" | "Mori 另存")
                && existing.identity != identity
                && at >= existing.at
            {
                existing.key.clear();
                existing.identity = identity;
                existing.source = source;
                existing.at = at;
            } else if !directory && existing.identity == identity {
                existing.at = existing.at.max(at);
            }
            return;
        }
        let latest_file = directory.then(|| folder_label(&path));
        let path = if directory { target.to_owned() } else { path };
        if self.items.len() >= 128 {
            self.limit_candidates(40);
        }
        self.items.push(Entry {
            path,
            key: String::new(),
            source,
            latest_file,
            folder: folder || directory,
            at,
            identity,
            shot: None,
        })
    }
    fn limit_candidates(&mut self, count: usize) {
        self.items.sort_by_key(|v| std::cmp::Reverse(v.at));
        if self.destinations || self.items.len() <= count {
            self.items.truncate(count);
            return;
        }
        // An upload can change its accepted types while the dialog is open.
        // Keep the newest results and a bounded reserve of underrepresented
        // extensions from the SAME enumeration. Never probe another folder.
        let mut have = std::collections::HashMap::<String, usize>::new();
        let mut kept = 0;
        self.items.retain(|e| {
            let front = kept < count;
            if kept >= count + 24 {
                return false;
            }
            let ext = if e.shot.is_some() {
                "png"
            } else {
                e.path.extension().and_then(|v| v.to_str()).unwrap_or("")
            };
            if ext.is_empty() || ext.len() > 16 {
                kept += usize::from(front);
                return front;
            }
            let n = have.entry(ext.to_ascii_lowercase()).or_default();
            if !front && *n >= 2 {
                return false;
            }
            *n += 1;
            kept += 1;
            true
        });
    }
    fn prepare(&mut self) -> Result<()> {
        self.limit_candidates(crate::shelf::RECENT_LIMIT);
        if self.destinations {
            // Changes to the file itself must not break navigation. Only the
            // selected directory is bound and checked in destination mode.
            self.items.retain_mut(|entry| {
                let Some(created) = places::live_dir(&entry.path) else {
                    return false;
                };
                if entry.identity.0 != created {
                    entry.key.clear();
                }
                entry.identity = (created, 0, 0);
                true
            });
        }
        for e in self.items.iter_mut().filter(|r| r.key.is_empty()) {
            e.key = draft::id().ok_or(STALE)?
        }
        Ok(())
    }
    pub(super) fn view(&self, places: Option<&Places>) -> Result<Value> {
        let now = planner::now();
        let today = history::date(now, true);
        // Group once instead of walking every parent for every unrelated row.
        let mut names = std::collections::HashMap::new();
        let keys = self
            .items
            .iter()
            .map(|entry| {
                let key = entry
                    .shot
                    .is_none()
                    .then(|| entry.path.file_name())
                    .flatten()
                    .map(|name| (entry.folder, name.to_ascii_lowercase()));
                if let Some(key) = key.as_ref() {
                    names
                        .entry(key.clone())
                        .or_insert_with(Vec::new)
                        .push(entry);
                }
                key
            })
            .collect::<Vec<_>>();
        Ok(Value::Array(
            self.items
                .iter()
                .zip(keys)
                .map(|(e,key)| {
                    let same=key.as_ref().and_then(|key|names.get(key)).map_or(&[][..],Vec::as_slice);
                    let (mut parent, distinguish) = e.location(same);
                    let name = if e.latest_file.is_some(){
                        let mut label=match e.source{
                            "桌面"|"下载"|"文档"=>e.source.into(),
                            _=>folder_label(&e.path)
                        };
                        if distinguish && !parent.is_empty(){label=format!("{parent} › {label}");}
                        parent.clear();
                        label
                    } else if e.shot.is_some() {
                        let stamp = history::date(e.at, true);
                        parent = format!("{} · {parent}", &stamp[..10]);
                        format!("截图 {}", &stamp[11..19])
                    } else {
                        folder_label(&e.path)
                    };
                    let icon = if e.visual() {
                        format!("recent:{}", e.key)
                    } else {
                        String::new()
                    };
                    let used =
                        if e.shot.is_none() && e.at > 0 && e.at <= now + 86_400_000 {
                            let local = history::date(e.at, true);
                            if local[..10] == today[..10] {
                                local[11..16].to_owned()
                            } else {
                                local[5..16].replace('T', " ")
                            }
                        } else {
                            String::new()
                        };
                    let group=places.and_then(|book|{
                        if e.shot.is_some(){None}
                        else if e.folder{Some(book.tag(&e.path))}
                        else{e.path.parent().map(|p|book.tag(p))}
                    });
                    let source=e.latest_file.as_deref().unwrap_or(e.source);
                    json!({"id":e.key,"folder":e.folder,"time":e.at,"used":used,"source":source,"group":group,
                "name":name,"parent":parent,"distinguish":distinguish,"iconKey":icon})
                })
                .collect(),
        ))
    }
    pub(crate) fn can_preview(&self, token: &str) -> bool {
        token.strip_prefix("recent:").is_some_and(|id| {
            !id.is_empty() && self.items.iter().any(|e| e.key == id && e.visual())
        })
    }
    pub(crate) fn preview(&self, token: &str, base: &Path) -> Option<String> {
        if !self.can_preview(token) {
            return None;
        }
        let key = token.strip_prefix("recent:")?;
        let bytes = if let Some(screenshot) = self.shot(key) {
            screenshot.load(base).ok()?
        } else {
            let path = self.resolve(key, true).ok()?;
            let bytes = super::super::bounded(&path, 24 << 20).ok()?;
            self.resolve(key, true).ok()?;
            bytes
        };
        let crate::todo::picture::Pixels(w, h, data) =
            gallery::decode_fit(&bytes, 32768, 64_000_000, 112)?;
        super::super::super::quick::icons::encode(w as i32, h as i32, data)
    }
    pub(super) fn shot(&self, key: &str) -> Option<&history::RecentShot> {
        self.items
            .iter()
            .find(|r| !key.is_empty() && r.key == key)?
            .shot
            .as_ref()
    }
    pub(super) fn directory(&self, key: &str) -> Result<PathBuf> {
        let path = self.resolve(key, true)?;
        if self.destinations {
            return Ok(path);
        }
        let parent = path.parent().ok_or(STALE)?;
        places::live_dir(parent).ok_or(STALE)?;
        Ok(parent.to_owned())
    }
    pub(super) fn resolve(&self, key: &str, dialog: bool) -> Result<PathBuf> {
        let row = self
            .items
            .iter()
            .find(|r| r.key == key && !key.is_empty())
            .ok_or(STALE)?;
        if row.folder && self.destinations {
            return (dialog && places::live_dir(&row.path) == Some(row.identity.0))
                .then(|| row.path.clone())
                .ok_or(STALE);
        }
        if (!dialog && row.folder)
            || !local(&row.path)
            || !shelf::valid(&row.path)
            || metadata(&row.path, row.folder) != Some(row.identity)
        {
            return Err(STALE);
        }
        Ok(row.path.clone())
    }
}
impl Call {
    pub(super) fn recent(&self) -> Result<&Recent> {
        self.catalog.get().ok_or(STALE)?.as_ref().map_err(|s| *s)
    }
    pub(in super::super) fn gather(
        &self,
        base: &Path,
        inbox: Vec<(String, PathBuf, i64)>,
    ) -> Result<Recent> {
        let mode = text(&self.args, "dialogMode");
        let destinations = matches!(mode, "folder" | "save");
        let previous = self
            .prior_catalog
            .as_ref()
            .and_then(|v| v.get())
            .and_then(|v| v.as_ref().ok())
            .filter(|v| v.destinations == destinations);
        let mut rows = previous.cloned().unwrap_or_else(|| Recent {
            destinations,
            ..Default::default()
        });
        let cutoff = planner::now() - 7 * 86_400_000;
        rows.items.retain(|v| v.at >= cutoff);
        if matches!(mode, "folder" | "save" | "open") {
            if let Some(saved) = &self.saved {
                saved.include(&mut rows, self);
            }
        }

        // Locations are loaded separately. Do not enumerate Explorer or
        // deserialize the favorites library on every Open / Save As dialog.
        for (_, p, at) in inbox {
            if !self.live() {
                return Err(STALE);
            }
            if at >= cutoff && local(&p) && accepted(&p, false) {
                rows.add(p, "手机接收", false, Some(at))
            }
        }
        if previous.is_some() {
            if !self.live() {
                return Err(STALE);
            }
            rows.prepare()?;
            return Ok(rows);
        }
        for (i, source) in [(1, "桌面"), (2, "下载"), (3, "文档")] {
            if !self.live() {
                return Err(STALE);
            }
            // Integration fixtures enumerate only their isolated profile.
            let location = if cfg!(test) {
                (i == 1).then(|| base.to_owned())
            } else {
                disk::known_folder(i)
            };
            let Some(dir) =
                location.filter(|p| local(p) && shelf::valid(p) && metadata(p, true).is_some())
            else {
                continue;
            };
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.take(2048).flatten() {
                    if !self.live() {
                        return Err(STALE);
                    }
                    // Directory enumeration on Windows already carries the file
                    // attributes. Only re-open the chosen path at use time.
                    let Some(stamp) = entry.metadata().ok().and_then(|m| identity(m, false)) else {
                        continue;
                    };
                    let at = (stamp.0.max(stamp.1) / 10_000) as i64 - 11_644_473_600_000;
                    if at < cutoff {
                        continue;
                    }
                    let p = entry.path();
                    if accepted(&p, i != 2) {
                        rows.add_known(p, source, false, at, stamp, cutoff);
                    }
                }
            }
        }
        if self.live() && !cfg!(test) {
            rows.recent_documents(self);
        }
        if !rows.destinations && self.live() {
            for shot in history::recent(base).unwrap_or_default() {
                rows.items.push(Entry {
                    path: PathBuf::from(&shot.name),
                    key: String::new(),
                    source: "截图",
                    latest_file: None,
                    folder: false,
                    at: shot.at,
                    identity: (0, 0, 0),
                    shot: Some(shot),
                });
            }
        }
        if !self.live() {
            return Err(STALE);
        }
        rows.prepare()?;
        Ok(rows)
    }
}
#[test]
fn picker_only_exports_enough_context_for_duplicate_names() {
    let entry = |path: &str, key: &str| Entry {
        path: path.into(),
        key: key.into(),
        source: "文档",
        latest_file: None,
        folder: false,
        at: 0,
        identity: (0, 0, 0),
        shot: None,
    };
    let items = Recent {
        items: vec![
            entry(r"C:\内部资料\华东\合同\终稿.pdf", "a"),
            entry(r"C:\内部资料\华南\合同\终稿.pdf", "b"),
            entry(r"C:\内部资料\截图\预览.png", "c"),
        ],
        ..Default::default()
    };
    let data = items.view(None).unwrap();
    assert_eq!(data[0]["parent"], "华东 › 合同");
    assert_eq!(data[1]["parent"], "华南 › 合同");
    assert_eq!(data[2]["parent"], "截图");
    assert!(!data.to_string().contains("内部资料"));
    assert!(!items.can_preview("recent:a") && !items.can_preview("recent:missing"));
    assert!(items.can_preview("recent:c"));
}

#[test]
fn save_shows_each_target_once_and_keeps_its_latest_file_as_context() {
    let base = std::env::temp_dir().join(format!("mori-places-{}", draft::id().unwrap()));
    let a = base.join("东区").join("合同");
    let b = base.join("西区").join("合同");
    for dir in [&a, &b] {
        fs::create_dir_all(dir).unwrap();
    }
    let mut destinations = Recent {
        destinations: true,
        ..Default::default()
    };
    for (dir, file, t) in [
        (&a, "旧表.pdf", 1),
        (&b, "登录表.png", 2),
        (&a, "最新.xlsx", 3),
    ] {
        destinations.add_known(dir.join(file), "最近打开", false, t, (1, 2, 3), 0);
    }
    destinations.prepare().unwrap();
    let book = Places::default();
    let data = destinations.view(Some(&book)).unwrap();
    assert_eq!(data.as_array().unwrap().len(), 2);
    assert_eq!(data[0]["source"], "最新.xlsx");
    assert_eq!(data[0]["name"], "东区 › 合同");
    assert_eq!(data[1]["name"], "西区 › 合同");
    assert!(!data.to_string().contains("mori-places-"));
    assert_eq!(data[0]["group"], book.tag(&a));
    let key = text(&data[0], "id");
    assert!(!destinations.can_preview(&format!("recent:{key}")));
    assert_eq!(destinations.directory(key).unwrap(), a);
    assert!(destinations.resolve(key, false).is_err());
    fs::remove_dir(&a).unwrap();
    assert!(destinations.directory(key).is_err());
    fs::remove_dir_all(&base).unwrap();
}
#[test]
fn an_open_picker_can_add_a_camera_receipt_without_renumbering_a_previous_selection() {
    let base = std::env::temp_dir().join(format!("mori-picker-arrival-{}", draft::id().unwrap()));
    fs::create_dir(&base).unwrap();
    let previous = base.join("file.pdf");
    let next = base.join("photo.jpg");
    fs::write(&previous, b"contract").unwrap();
    fs::write(&next, b"image").unwrap();
    let mut book = Recent::default();
    let now = planner::now();
    book.add(previous.clone(), "文档", false, Some(now - 2000));
    book.prepare().unwrap();
    let key = book.items[0].key.clone();
    let mut query = Call::new(String::new(), 23, Arc::new(AtomicBool::new(true)), false);
    query.args = json!({"dialogMode":"open"});
    let catalog = Catalog::default();
    assert!(catalog.set(Ok(book)).is_ok());
    query.prior_catalog = Some(catalog);
    let list = query
        .gather(&base, vec![("camera".into(), next.clone(), now)])
        .unwrap();
    assert_eq!(list.items.len(), 2);
    assert_eq!(list.resolve(&key, true).unwrap(), previous);
    assert_eq!(list.resolve(&list.items[0].key, true).unwrap(), next);
    assert_eq!(list.items[0].source, "手机接收");
    query.active.store(false, Ordering::Release);
    assert!(query.gather(&base, vec![]).is_err());
    fs::remove_dir_all(base).unwrap();
}
#[test]
fn opening_an_old_document_promotes_one_row_without_changing_the_file_stamp() {
    let mut list = Recent::default();
    let p = PathBuf::from(r"C:\Documents\contract.docx");
    let stamp = (1, 2, 42);
    list.add_known(p.clone(), "文档", false, 1, stamp, 900);
    assert!(list.items.is_empty());
    list.add_known(p.clone(), "最近打开", false, 1000, stamp, 900);
    list.add_known(p.clone(), "最近打开", false, 1050, stamp, 900);
    list.add_known(p, "最近打开", false, 1100, (4, 5, 42), 900);
    assert_eq!(list.items.len(), 1);
    assert_eq!(list.items[0].at, 1050);
    assert_eq!(list.items[0].identity, stamp);
}

#[test]
fn recent_does_not_export_paths_or_follow_replacements() {
    let file = std::env::temp_dir().join(format!("mori-recent-{}.txt", draft::id().unwrap()));
    fs::write(&file, "first").unwrap();
    let mut list = Recent::default();
    list.add(file.clone(), "文档", false, None);
    list.items[0].key = "token".into();
    assert_eq!(list.resolve("token", true).unwrap(), file);
    assert!(list.view(None).unwrap()[0].get("path").is_none());
    fs::write(&file, "changed").unwrap();
    assert!(list.resolve("token", true).is_err());
    assert!(list.resolve("wrong", false).is_err());
    fs::remove_file(file).unwrap()
}
