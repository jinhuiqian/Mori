//! Local folder shortcuts for the Windows file dialog. The shelf client only
//! receives display names and per-view keys. Paths enter via trusted host
//! picks or validated references, never directly from a rendering message.
use super::*;
use std::sync::Mutex;
const BAD: &str = "常用文件夹暂时无法读取";
const GONE: &str = "文件夹已移动或暂时不可用";
const FULL: &str = "最多固定 64 个文件夹";
const LIMIT_PINS: usize = 64;
const PAGE: usize = 128;
const PREFS: &str = "picker-folders.bin";
static SAVE: Mutex<()> = Mutex::new(());
pub(crate) type Places = Arc<PlaceBook>;
#[derive(Default)]
pub(crate) struct PlaceBook {
    navigator: Mutex<Navigator>,
    tags: std::collections::hash_map::RandomState,
}
impl PlaceBook {
    // A brief focus switch keeps only the directory trail and row offsets.
    // Never carry a row, selection token, recent item or thumbnail across it.
    pub(crate) fn trail(&self, positions: Vec<f32>) -> Option<Places> {
        let nav = self.navigator.try_lock().ok()?;
        if nav.path.is_empty() && nav.forward.is_empty() && positions.iter().all(|&v| v <= 0.) {
            return None;
        }
        Some(Arc::new(Self {
            navigator: Mutex::new(Navigator {
                path: nav.path.clone(),
                forward: nav.forward.clone(),
                positions,
                ..Default::default()
            }),
            ..Default::default()
        }))
    }
    // A per-dialog presentation hint only. Selection always requires a
    // separate row token and a fresh identity check by the owner.
    pub(super) fn tag(&self, p: &Path) -> u64 {
        use std::hash::BuildHasher;
        // The native UI codec carries signed integer values. Constrain the
        // display hint so even a high-bit value never becomes a float.
        self.tags.hash_one(p.as_os_str().to_ascii_lowercase()) & i64::MAX as u64
    }
}
#[derive(Default)]
pub(crate) struct Navigator {
    view: Vec<Place>,
    current: Option<Place>,
    path: Vec<Level>,
    forward: Vec<Level>,
    positions: Vec<f32>,
    removed: Option<Removed>,
    known: Vec<(PathBuf, &'static str)>,
}
struct Removed {
    ticket: String,
    index: usize,
    folder: PathBuf,
    until: std::time::Instant,
}

#[derive(Clone)]
struct Level {
    folder: PathBuf,
    created: u64,
    limit: usize,
}
impl Level {
    fn current(&self) -> bool {
        live_dir(&self.folder) == Some(self.created)
    }
}
struct Place {
    id: String,
    path: PathBuf,
    created: Option<u64>,
}
fn same(a: &Path, b: &Path) -> bool {
    a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}
pub(super) fn live_dir(p: &Path) -> Option<u64> {
    if !local(p) || !shelf::valid(p) || p.to_str()?.encode_utf16().count() >= 1999 {
        return None;
    }
    if p.parent().is_none() {
        let meta = fs::symlink_metadata(p).ok()?;
        return (meta.is_dir() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0)
            .then(|| meta.creation_time());
    }
    metadata(p, true).map(|v| v.0)
}
fn pins(file: &Path) -> Result<Vec<PathBuf>> {
    let mut f = match File::open(file) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Ok([1, 2, 3]
                .into_iter()
                .filter_map(disk::known_folder)
                .filter(|p| live_dir(p).is_some())
                .collect());
        }
        Err(_) => return Err(BAD),
    };
    if !shelf::valid(file) || f.metadata().map_err(|_| BAD)?.len() > 1024 * 1024 {
        return Err(BAD);
    }
    let mut sealed = Vec::new();
    (&mut f)
        .take(1024 * 1024)
        .read_to_end(&mut sealed)
        .map_err(|_| BAD)?;
    let raw = protect(&mut sealed, false).map_err(|_| BAD)?;
    let list: Vec<PathBuf> = serde_json::from_slice(&raw).map_err(|_| BAD)?;
    if list.len() > LIMIT_PINS || list.iter().any(|p| !p.is_absolute()) {
        return Err(BAD);
    }
    Ok(list)
}
// Mori's own save dialog is intentionally excluded from the floating
// companion. Supply the same user pins as native Explorer places instead.
type NativePlace = (usize, PathBuf);
fn ready_places(
    rx: std::sync::mpsc::Receiver<NativePlace>,
    until: std::time::Instant,
) -> Vec<PathBuf> {
    let mut ordered = Vec::new();
    while let Ok(next) = rx.recv_timeout(until.saturating_duration_since(std::time::Instant::now()))
    {
        ordered.push(next);
    }
    ordered.sort_unstable_by_key(|v| v.0);
    ordered
        .into_iter()
        .take(8)
        .map(|(_, folder)| folder)
        .collect()
}
fn verify_places(
    candidates: Vec<NativePlace>,
    dest: std::sync::mpsc::Sender<NativePlace>,
    live: std::sync::Weak<()>,
) {
    let mut remaining = 8;
    for (rank, folder) in candidates {
        if live.strong_count() == 0 {
            break;
        }
        if live_dir(&folder).is_some() {
            if dest.send((rank, folder)).is_err() {
                break;
            }
            remaining -= 1;
            if remaining == 0 {
                break;
            }
        }
    }
}

pub(in super::super::super::super) fn save_places(base: &Path) -> impl FnOnce() -> Vec<PathBuf> {
    prepare_places(base, std::time::Duration::from_millis(45))
}
fn prepare_places(base: &Path, budget: std::time::Duration) -> impl FnOnce() -> Vec<PathBuf> {
    let file = base.join(PREFS);
    let (tx, rx) = std::sync::mpsc::channel();
    let scope = Arc::new(());
    let live = Arc::downgrade(&scope);
    // Run concurrently with creation/configuration of the system picker.
    // A sleeping USB volume must not hide the profile drive's fast entries
    // or make the modal window wait for the OS I/O timeout.
    let until = std::time::Instant::now() + budget;
    if file.is_file() {
        let _ = std::thread::Builder::new()
            .name("mori-dialog-places".into())
            .spawn(move || {
                let Ok(paths) = pins(&file) else { return };
                let drive = file.components().next();
                let (local, other): (Vec<_>, Vec<_>) = paths
                    .into_iter()
                    .enumerate()
                    .partition(|(_, p)| p.components().next() == drive);
                if !other.is_empty() {
                    let dest = tx.clone();
                    let open = live.clone();
                    let _ = std::thread::Builder::new()
                        .name("mori-dialog-volumes".into())
                        .spawn(move || {
                            // Reopening a picker cannot accumulate blocked probes.
                            static PROBE: Mutex<()> = Mutex::new(());
                            let Ok(_guard) = PROBE.try_lock() else { return };
                            verify_places(other, dest, open);
                        });
                }
                verify_places(local, tx, live);
            });
    } else {
        drop(tx)
    }
    move || {
        let list = ready_places(rx, until);
        drop(scope);
        list
    }
}

fn modify(
    file: &Path,
    update: impl FnOnce(&mut Vec<PathBuf>) -> Result<()>,
) -> Result<Vec<PathBuf>> {
    let _lock = SAVE.lock().map_err(|_| BAD)?;
    let mut list = pins(file)?;
    update(&mut list)?;
    let mut raw = serde_json::to_vec(&list).map_err(|_| WRITE)?;
    let bytes = protect(&mut raw, true).map_err(|_| WRITE)?;
    atomic(file, &bytes).map_err(|_| WRITE)?;
    Ok(list)
}
fn with_new(list: &mut Vec<PathBuf>, input: &[PathBuf]) -> Result<()> {
    if input.len() > LIMIT_PINS {
        return Err(FULL);
    }
    if input.is_empty() {
        return Err("请选择本机文件夹");
    }
    let mut new = Vec::new();
    for p in input {
        if live_dir(p).is_none() {
            return Err("请选择可用的本机文件夹");
        }
        if !list.iter().chain(&new).any(|v| same(v, p)) {
            new.push(p.clone());
        }
    }
    if new.is_empty() {
        return Err("已在常用文件夹中");
    }
    if new.len() + list.len() > LIMIT_PINS {
        return Err(FULL);
    }
    list.splice(0..0, new);
    Ok(())
}
impl Navigator {
    fn item(&self, id: &str, check: bool) -> Result<PathBuf> {
        let row = self
            .view
            .iter()
            .chain(self.current.as_ref())
            .find(|v| v.id == id)
            .ok_or(STALE)?;
        if check && (row.created.is_none() || live_dir(&row.path) != row.created) {
            return Err(GONE);
        }
        Ok(row.path.clone())
    }
    fn listing(&mut self, call: &Call, home: &Path, effect: &mut Effect) -> Result<Value> {
        let file = home.join(PREFS);
        let id = text(&call.args, "key");
        let mut path = self.path.clone();
        let mut forward = self.forward.clone();
        let op = text(&call.args, "op");
        let mut saved = None;
        let mut removed = None;
        if self.known.is_empty() {
            self.known = [(1, "桌面"), (2, "下载"), (3, "文档")]
                .into_iter()
                .filter_map(|(i, name)| disk::known_folder(i).map(|p| (p, name)))
                .collect();
        }
        match op {
            "load" | "recover" => {}
            "retry" => {
                // A previously missing pin must receive a fresh row token
                // before it can be chosen. Never submit on a refresh.
                let folder = self.item(id, false)?;
                live_dir(&folder).ok_or(GONE)?;
            }
            "suggest" => {
                // Only an explicit Add opens Explorer's folder picker. Its
                // sidebar may offer the user's current, non-private locations.
                let mut suggestions: Vec<PathBuf> = Vec::new();
                for p in explorer(8)
                    .into_iter()
                    .map(|v| v.1)
                    .chain(library::recent_folders(home))
                {
                    if !call.live() {
                        return Err(STALE);
                    }
                    if live_dir(&p).is_some() && !suggestions.iter().any(|old| same(old, &p)) {
                        suggestions.push(p);
                        if suggestions.len() >= 8 {
                            break;
                        }
                    }
                }
                let initial = call
                    .imported
                    .first()
                    .filter(|p| live_dir(p).is_some())
                    .cloned();
                *effect = Effect::PickFolder(suggestions, initial);
                return Ok(Value::Null);
            }
            "home" => {
                path.clear();
                forward.clear();
            }
            "up" => forward.push(path.pop().ok_or(STALE)?),
            "forward" => path.push(forward.pop().ok_or(STALE)?),
            "more" => {
                let level = path.last_mut().ok_or(STALE)?;
                level.limit = (level.limit + PAGE).min(4096);
            }
            "visit" => {
                let folder = self.item(id, true)?;
                *effect = Effect::Choose(folder);
                return Ok(json!(true));
            }
            "enter" => {
                if path.len() >= 80 {
                    return Err("请在系统窗口中继续浏览");
                }
                let item = self.view.iter().find(|v| v.id == id).ok_or(STALE)?;
                path.push(Level {
                    folder: item.path.clone(),
                    created: item.created.ok_or(GONE)?,
                    limit: PAGE,
                });
                forward.clear();
            }
            "move" if path.is_empty() => {
                let old = self.item(id, false)?;
                let other = self.item(text(&call.args, "target"), false)?;
                saved = Some(modify(&file, |pins| {
                    let from = pins.iter().position(|p| same(p, &old)).ok_or(STALE)?;
                    let to = pins.iter().position(|p| same(p, &other)).ok_or(STALE)?;
                    let item = pins.remove(from);
                    pins.insert(to, item);
                    Ok(())
                })?);
            }
            "undoUnpin" if path.is_empty() => {
                let prior = self
                    .removed
                    .as_ref()
                    .filter(|v| v.ticket == id && v.until > std::time::Instant::now())
                    .ok_or(STALE)?;
                saved = Some(modify(&file, |pins| {
                    if self.view.len() != pins.len()
                        || pins.len() >= LIMIT_PINS
                        || !self
                            .view
                            .iter()
                            .zip(pins.iter())
                            .all(|(row, path)| same(&row.path, path))
                        || prior.index > pins.len()
                        || !call.live()
                    {
                        return Err(STALE);
                    }
                    pins.insert(prior.index, prior.folder.clone());
                    Ok(())
                })?);
            }
            "pin" | "unpin" => {
                let folder = self.item(id, op == "pin")?;
                saved = Some(modify(&file, |items| {
                    if op == "pin" {
                        with_new(items, &[folder])
                    } else {
                        let index = items.iter().position(|p| same(p, &folder)).ok_or(STALE)?;
                        let folder = items.remove(index);
                        if path.is_empty() {
                            removed = Some((index, folder));
                        }
                        Ok(())
                    }
                })?);
            }
            "add" => {
                if !call.live() {
                    return Err(STALE);
                }
                saved = Some(modify(&file, |list| with_new(list, &call.imported))?);
                path.clear();
            }
            "pinRecent" => {
                let parent = call.recent()?.directory(id)?;
                saved = Some(modify(&file, |list| with_new(list, &[parent]))?);
                path.clear();
            }
            _ => return Err(STALE),
        }
        if matches!(op, "add" | "pinRecent" | "unpin") {
            forward.clear();
        }
        // A removable parent may have disappeared while we were looking
        // at its children. Back still reaches the nearest verified level.
        if op == "recover" && forward.last().is_some_and(|level| !level.current()) {
            forward.clear();
        }
        if matches!(op, "up" | "recover" | "load") {
            while path.last().is_some_and(|level| !level.current()) {
                path.pop();
                forward.clear();
            }
        }
        let pinned = match saved {
            Some(v) => v,
            None => pins(&file)?,
        };
        if op == "load" {
            let root = path.first().or_else(|| forward.last());
            if root.is_some_and(|r| !pinned.iter().any(|p| same(p, &r.folder)) || !r.current()) {
                path.clear();
                forward.clear();
            }
        }
        let mut more = false;
        let mut view = Vec::new();
        let mut here = None;
        if let Some(level) = path.last() {
            if !level.current() {
                return Err(GONE);
            }
            let current = &level.folder;
            let created = level.created;
            let max = level.limit;
            here = Some(Place {
                id: draft::id().ok_or(STALE)?,
                path: current.clone(),
                created: Some(created),
            });
            // Only enumerate the requested directory. Never follow junctions,
            // read file contents or recurse through a folder hierarchy.
            let mut found = Vec::new();
            for entry in fs::read_dir(current)
                .map_err(|_| GONE)?
                .take(32768)
                .flatten()
            {
                if !call.live() {
                    return Err(STALE);
                }
                if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                    continue;
                }
                let p = entry.path();
                let Some((stamp, _, _)) = entry.metadata().ok().and_then(|m| identity(m, true))
                else {
                    continue;
                };
                let Some(label) = entry.file_name().to_str().map(crate::data::wide) else {
                    continue;
                };
                found.push((label, p, stamp));
                if found.len() >= 4096 {
                    break;
                }
            }
            found.sort_unstable_by(|a, b| unsafe {
                windows_sys::Win32::UI::Shell::StrCmpLogicalW(a.0.as_ptr(), b.0.as_ptr()).cmp(&0)
            });
            more = found.len() > max;
            for (_, p, stamp) in found.into_iter().take(max) {
                view.push(Place {
                    id: draft::id().ok_or(STALE)?,
                    path: p,
                    created: Some(stamp),
                });
            }
        } else {
            for p in &pinned {
                view.push(Place {
                    id: draft::id().ok_or(STALE)?,
                    path: p.clone(),
                    created: live_dir(p),
                });
            }
        }
        if !call.live() {
            return Err(STALE);
        }
        let name = |p: &Path| {
            self.known
                .iter()
                .find(|(known, _)| same(known, p))
                .map_or_else(|| folder_label(p), |(_, label)| label.to_string())
        };
        let labels = view.iter().map(|p| name(&p.path)).collect::<Vec<_>>();
        let rows=view.iter().enumerate().map(|(i,row)|{
            let label=&labels[i];
            let mut parent=String::new();
            if path.is_empty(){
                // Distinguish equally named folders even when their immediate
                // parents have the same name, without disclosing full paths.
                let mut conflicts=view.iter().enumerate().filter(|(j,_)|*j!=i&&labels[*j].eq_ignore_ascii_case(label)).map(|(_,p)|p).collect::<Vec<_>>();
                for (depth,dir) in row.path.ancestors().skip(1).take(16).enumerate(){
                    if conflicts.is_empty(){break;}
                    let ancestor=name(dir);
                    conflicts.retain(|other|other.path.ancestors().nth(depth+1).is_some_and(|p|name(p).eq_ignore_ascii_case(&ancestor)));
                    if depth==0 || conflicts.is_empty(){parent=ancestor;}
                }
            }
            json!({"id":row.id,"name":label,"parent":parent,"missing":row.created.is_none(),"pinned":pinned.iter().any(|p|same(p,&row.path))})
        }).collect::<Vec<_>>();
        let title = path.last().map(|p| name(&p.folder)).unwrap_or_default();
        let here_id = here.as_ref().map_or("", |v| v.id.as_str()).to_owned();
        let pinned_here = here
            .as_ref()
            .is_some_and(|v| pinned.iter().any(|p| same(p, &v.path)));
        let roots = call
            .places
            .as_ref()
            .map(|b| pinned.iter().map(|p| b.tag(p)).collect::<Vec<_>>())
            .unwrap_or_default();
        self.current = here;
        self.view = view;
        self.path = path;
        self.forward = forward;
        // A receipt can never undo a later action or operate in a new window.
        self.removed = removed.map(|(index, folder)| Removed {
            ticket: id.to_owned(),
            index,
            folder,
            until: std::time::Instant::now() + std::time::Duration::from_secs(7),
        });
        let undo = self.removed.as_ref().map_or("", |r| r.ticket.as_str());
        let positions = std::mem::take(&mut self.positions);
        Ok(
            json!({"rows":rows,"title":title,"depth":self.path.len(),"forward":!self.forward.is_empty(),"more":more,"current":here_id,"pinned":pinned_here,"roots":roots,"positions":positions,"undo":undo}),
        )
    }
}

impl Call {
    pub(in super::super::super) fn run_places(self, base: &Path) -> Answer {
        let mut answer = self.answer();
        if self.live() {
            if let Some(book) = &self.places {
                answer.result = book
                    .navigator
                    .lock()
                    .map_err(|_| BAD)
                    .and_then(|mut nav| nav.listing(&self, base, &mut answer.effect));
            }
        }
        answer
    }
}

#[test]
fn picker_shortcuts_roundtrip_and_bound_actions_to_their_own_view() {
    let base = std::env::temp_dir().join(format!("mori-pins-{}", draft::id().unwrap()));
    let one = base.join("项目文档");
    let two = base.join("归档");
    for p in [one.join("第10期"), one.join("第2期"), two.clone()] {
        fs::create_dir_all(p).unwrap();
    }
    let file = one.join("上周.xlsx");
    fs::write(&file, b"keep").unwrap();
    let prefs = base.join(PREFS);
    modify(&prefs, |list| {
        list.clear();
        Ok(())
    })
    .unwrap();
    let mut call = Call::new(String::new(), 1, Arc::new(AtomicBool::new(true)), false);
    call.places = Some(Places::default());
    let mut nav = Navigator::default();
    let mut effect = Effect::None;
    let run = |n: &mut Navigator, call: &mut Call, args: Value, e: &mut Effect| {
        call.args = args;
        n.listing(call, &base, e)
    };
    call.imported = vec![one.clone(), two.clone(), one.clone()];
    let result = run(&mut nav, &mut call, json!({"op":"add"}), &mut effect).unwrap();
    assert_eq!(result["rows"].as_array().unwrap().len(), 2);
    assert!(!result.to_string().contains("mori-pins-"));
    let roundtrip = crate::codec::decode(&crate::codec::encode(&result)).unwrap();
    assert_eq!(roundtrip, result);
    assert_eq!(
        roundtrip["roots"][0],
        call.places.as_ref().unwrap().tag(&one)
    );
    assert!(!String::from_utf8_lossy(&fs::read(&prefs).unwrap()).contains("项目文档"));
    let folder = result["rows"][0]["id"].clone();
    let target = result["rows"][1]["id"].clone();
    run(
        &mut nav,
        &mut call,
        json!({"op":"move","key":folder,"target":target}),
        &mut effect,
    )
    .unwrap();
    assert_eq!(pins(&prefs).unwrap(), [two.clone(), one.clone()]);
    assert!(run(
        &mut nav,
        &mut call,
        json!({"op":"visit","key":folder}),
        &mut effect
    )
    .is_err());
    let places = run(&mut nav, &mut call, json!({"op":"load"}), &mut effect).unwrap();
    let children = run(
        &mut nav,
        &mut call,
        json!({"op":"enter","key":places["rows"][1]["id"]}),
        &mut effect,
    )
    .unwrap();
    assert_eq!(children["rows"][0]["name"], "第2期");
    run(
        &mut nav,
        &mut call,
        json!({"op":"visit","key":children["current"]}),
        &mut effect,
    )
    .unwrap();
    assert!(matches!(&effect,Effect::Choose(p) if *p==one));
    assert_eq!(children["rows"][1]["name"], "第10期");
    assert_eq!(children["rows"].as_array().unwrap().len(), 2);
    run(
        &mut nav,
        &mut call,
        json!({"op":"visit","key":children["rows"][0]["id"]}),
        &mut effect,
    )
    .unwrap();
    assert!(matches!(&effect,Effect::Choose(p) if *p==one.join("第2期")));
    for i in 0..PAGE {
        fs::create_dir(one.join(format!("阶段 {i}"))).unwrap();
    }
    let all = run(&mut nav, &mut call, json!({"op":"more"}), &mut effect).unwrap();
    let key = &all["rows"][PAGE]["id"];
    let selected = run(
        &mut nav,
        &mut call,
        json!({"op":"enter","key":key}),
        &mut effect,
    )
    .unwrap();
    let back = run(&mut nav, &mut call, json!({"op":"up"}), &mut effect).unwrap();
    assert_eq!(back["rows"].as_array().unwrap().len(), PAGE + 2);
    assert_eq!(back["forward"], true);
    let again = run(&mut nav, &mut call, json!({"op":"forward"}), &mut effect).unwrap();
    assert_eq!(again["title"], selected["title"]);
    let temp = base.join("暂时移走");
    fs::rename(&one, &temp).unwrap();
    let missing = run(&mut nav, &mut call, json!({"op":"up"}), &mut effect).unwrap();
    assert_eq!(missing["depth"], 0);
    assert_eq!(missing["forward"], false);
    assert_eq!(missing["rows"][1]["missing"], true);
    let old = &missing["rows"][1]["id"];
    fs::rename(&temp, &one).unwrap();
    effect = Effect::None;
    let places = run(
        &mut nav,
        &mut call,
        json!({"op":"retry","key":old}),
        &mut effect,
    )
    .unwrap();
    assert_eq!(places["rows"][1]["missing"], false);
    assert!(matches!(effect, Effect::None));
    assert!(run(
        &mut nav,
        &mut call,
        json!({"op":"visit","key":old}),
        &mut effect
    )
    .is_err());
    run(
        &mut nav,
        &mut call,
        json!({"op":"unpin","key":places["rows"][1]["id"]}),
        &mut effect,
    )
    .unwrap();
    assert_eq!(pins(&prefs).unwrap(), [two.clone()]);
    let receipt = nav.removed.as_ref().unwrap().ticket.clone();
    assert!(run(
        &mut nav,
        &mut call,
        json!({"op":"undoUnpin","key":"stale"}),
        &mut effect
    )
    .is_err());
    let restored = run(
        &mut nav,
        &mut call,
        json!({"op":"undoUnpin","key":receipt}),
        &mut effect,
    )
    .unwrap();
    assert_eq!(pins(&prefs).unwrap(), [two.clone(), one.clone()]);
    assert!(run(
        &mut nav,
        &mut call,
        json!({"op":"undoUnpin","key":receipt}),
        &mut effect
    )
    .is_err());
    let next = run(
        &mut nav,
        &mut call,
        json!({"op":"unpin","key":restored["rows"][1]["id"]}),
        &mut effect,
    )
    .unwrap();
    assert_ne!(next["undo"], receipt);
    assert!(run(
        &mut nav,
        &mut call,
        json!({"op":"undoUnpin","key":receipt}),
        &mut effect
    )
    .is_err());
    let mut recent = Recent::default();
    recent.add(file.clone(), "文档", false, None);
    recent.items[0].key = "recent".into();
    assert!(call.catalog.set(Ok(recent)).is_ok());
    run(
        &mut nav,
        &mut call,
        json!({"op":"pinRecent","key":"recent"}),
        &mut effect,
    )
    .unwrap();
    assert_eq!(pins(&prefs).unwrap(), [one.clone(), two]);
    call.imported = vec![file.clone()];
    assert!(run(&mut nav, &mut call, json!({"op":"add"}), &mut effect).is_err());
    assert_eq!(fs::read(&file).unwrap(), b"keep");
    fs::remove_dir_all(base).unwrap();
}

#[test]
fn native_places_preserve_user_order_and_never_wait_for_a_slow_drive_after_the_budget() {
    let (send, rx) = std::sync::mpsc::channel();
    for index in [6, 4, 3, 8, 1, 2, 7, 9, 5] {
        send.send((index, PathBuf::from(index.to_string())))
            .unwrap();
    }
    // The sender is still live, like a busy removable volume.
    let ready = ready_places(rx, std::time::Instant::now());
    assert_eq!(
        ready,
        (1..=8)
            .map(|i| PathBuf::from(i.to_string()))
            .collect::<Vec<_>>()
    );
    assert!(send.send((0, PathBuf::from("late"))).is_err());
    let root = std::env::temp_dir().join(format!("mori-native-places-{}", draft::id().unwrap()));
    let folder = root.join("项目库");
    fs::create_dir_all(&folder).unwrap();
    let mut raw = serde_json::to_vec(&[root.join("已移走"), folder.clone()]).unwrap();
    fs::write(root.join(PREFS), protect(&mut raw, true).unwrap()).unwrap();
    let collect = prepare_places(&root, std::time::Duration::from_secs(3));
    assert_eq!(collect(), vec![folder.clone()]);
    fs::remove_dir(&folder).unwrap();
    fs::remove_file(root.join(PREFS)).unwrap();
    fs::remove_dir(&root).unwrap();
}
