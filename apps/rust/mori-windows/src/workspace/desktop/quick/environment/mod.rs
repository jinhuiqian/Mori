//! Saved environments are local to this Windows account. Only a preview
//! and opaque indices cross the launcher protocol.
use super::*;
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, sync::Mutex, time::Duration};
mod browser;
mod desktop;
mod progress;
mod restore;
#[cfg(test)]
mod tests;
const PURPOSE: &[u8] = b"Mori.WorkEnvironments.1";
const MAX: usize = 8 << 20;
const BAD: &str = "无法读取工作环境，原记录已保留。请确认使用保存时的 Windows 账户。";
const WRITE: &str = "工作环境未能保存，原记录已保留。";
const GONE: &str = "记录已过期，请重新选择窗口。";
const URL: &str = "只能添加普通 http 或 https 网页，请移除含登录凭据的地址。";
type Fallible<T> = std::result::Result<T, &'static str>;
#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "PascalCase")]
struct Bounds {
    display: String,
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    work_width: i32,
    work_height: i32,
    state: i32,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Tab {
    url: String,
    title: String,
}
#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "PascalCase")]
struct Window {
    name: String,
    exe: String,
    app_id: String,
    folder: String,
    bounds: Bounds,
    profile: String,
    pages: Vec<Tab>,
    active: usize,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Work {
    id: String,
    name: String,
    items: Vec<Window>,
}
fn valid_id(id: &str) -> bool {
    id.strip_prefix("env:")
        .is_some_and(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}
fn path(base: &Path) -> PathBuf {
    base.join("work-environments.bin")
}
pub(in super::super) fn validate_import(base: &Path) -> Fallible<()> {
    read(base).map(|_| ())
}
fn read(base: &Path) -> Fallible<Vec<Work>> {
    let mut sealed = match store::bounded(&path(base), MAX) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        _ => return Err(BAD),
    };
    let mut data = store::protect_key(&mut sealed, false, PURPOSE).map_err(|_| BAD)?;
    let parsed = serde_json::from_slice::<Vec<Work>>(&data);
    data.fill(0);
    let rows = parsed.map_err(|_| BAD)?;
    let mut ids = HashSet::new();
    if rows.len() > 40
        || rows.iter().any(|e| {
            !valid_id(&e.id)
                || !ids.insert(&e.id)
                || e.name.trim().is_empty()
                || !(1..=128).contains(&e.items.len())
                || e.items.iter().map(|i| i.pages.len()).sum::<usize>() > 200
        })
    {
        return Err(BAD);
    }
    Ok(rows)
}
fn write(base: &Path, items: &[Work], call: &Call) -> Fallible<()> {
    if items.len() > 40 {
        return Err("工作环境已达 40 个，请先移除不用的环境。");
    }
    let mut data = serde_json::to_vec(items).map_err(|_| WRITE)?;
    let sealed = store::protect_key(&mut data, true, PURPOSE);
    data.fill(0);
    let sealed = sealed.map_err(|_| WRITE)?;
    if sealed.len() > MAX {
        return Err("工作环境数据过大，请减少网页数量。");
    }
    if !call.live() {
        return Err(GONE);
    }
    store::atomic(&path(base), &sealed).map_err(|_| WRITE)
}
#[derive(Default)]
pub(crate) struct Session {
    draft: Mutex<Option<Draft>>,
    revision: AtomicU64,
}
struct Draft {
    key: String,
    id: String,
    items: Vec<Window>,
    prior: Option<String>,
}
fn signature(item: &Work) -> Fallible<String> {
    let mut bytes = serde_json::to_vec(item).map_err(|_| BAD)?;
    let hash = store::digest(&bytes);
    bytes.fill(0);
    hash
}
impl Session {
    pub(crate) fn discard(&self, key: &str) {
        if let Ok(mut d) = self.draft.lock() {
            if d.as_ref().is_some_and(|v| v.key == key) {
                d.take();
                self.revision.fetch_add(1, Ordering::AcqRel);
            }
        }
    }
    fn start(&self) -> u64 {
        let next = self.revision.fetch_add(1, Ordering::AcqRel) + 1;
        if let Ok(mut slot) = self.draft.lock() {
            slot.take();
        }
        next
    }
    fn preview(
        &self,
        request: &Call,
        revision: u64,
        prior: Option<&Work>,
        items: Vec<Window>,
    ) -> Output {
        if items.is_empty() {
            return Err("当前没有可记录的窗口。");
        }
        let key = draft::id().ok_or(GONE)?;
        let windows=items.iter().enumerate().map(|(i,w)|{
            let b=&w.bounds;
            let pages=w.pages.iter().enumerate().map(|(n,p)|json!({"index":n,"title":p.title,
                "address":p.url.split(['?','#']).next().unwrap_or(""),"active":n==w.active})).collect::<Vec<_>>();
            json!({"index":i,"name":w.name,"folder":w.folder,"browser":browser::root(&w.exe).is_some(),
                "display":b.display.rsplit('\\').next(),"state":b.state,"x":b.left,"y":b.top,"width":b.width,"height":b.height,
                "workWidth":b.work_width,"workHeight":b.work_height,"pages":pages})
        }).collect::<Vec<_>>();
        let view =
            json!({"draft":key,"name":prior.map_or("",|p|p.name.as_str()),"windows":windows});
        let data = Draft {
            key,
            id: prior.map(|w| w.id.clone()).unwrap_or_default(),
            items,
            prior: prior.map(signature).transpose()?,
        };
        let mut slot = self.draft.lock().map_err(|_| GONE)?;
        if !request.live() || revision != self.revision.load(Ordering::Acquire) {
            return Err(GONE);
        }
        *slot = Some(data);
        ok(view)
    }
}
/// Identify the failing token in the native EDIT control's UTF-16 offsets.
/// Save still checks each selected URL independently on the worker.
pub(crate) fn invalid_environment_address(input: &str) -> Option<(usize, usize)> {
    let mut tail = input.trim_start();
    while let Some(url) = tail.split_whitespace().next() {
        if browser::host(url).is_none() {
            let first = input[..input.len() - tail.len()].encode_utf16().count();
            return Some((first, first + url.encode_utf16().count()));
        }
        tail = tail[url.len()..].trim_start();
    }
    None
}
fn select(items: &[Window], selection: &Value) -> Fallible<Vec<Window>> {
    let mut chosen = HashSet::new();
    let mut count = 0;
    let mut result = vec![];
    for row in selection.as_array().ok_or(GONE)? {
        let i = row["index"].as_u64().ok_or(GONE)? as usize;
        if !chosen.insert(i) {
            return Err(GONE);
        }
        let mut item = items.get(i).ok_or(GONE)?.clone();
        let mut pages = vec![];
        let mut active = 0;
        let mut nearest = None;
        let mut used = HashSet::new();
        if let Some(selected) = row.get("pages") {
            for page in selected.as_array().ok_or(GONE)? {
                let n = page.as_u64().ok_or(GONE)? as usize;
                if !used.insert(n) {
                    return Err(GONE);
                }
                let distance = crate::data::tab_distance(item.active, n);
                if nearest.is_none_or(|best| distance < best) {
                    nearest = Some(distance);
                    active = pages.len();
                }
                pages.push(item.pages.get(n).ok_or(GONE)?.clone());
            }
        }
        if let Some(extra) = row.get("extra") {
            if browser::root(&item.exe).is_none() {
                return Err(GONE);
            }
            for v in extra.as_array().ok_or(GONE)? {
                let url = v.as_str().ok_or(URL)?.trim();
                let title = browser::host(url).ok_or(URL)?;
                if !pages.iter().any(|p| p.url == url) {
                    pages.push(Tab {
                        url: url.into(),
                        title: title.into(),
                    })
                }
                if pages.len() > 200 {
                    return Err("请将超过 200 页的环境拆开保存。");
                }
            }
        }
        count += pages.len();
        if count > 200 {
            return Err("请将超过 200 页的环境拆开保存。");
        }
        item.pages = pages;
        item.active = active;
        result.push(item);
    }
    if result.is_empty() {
        return Err("请至少保留一个窗口。");
    }
    Ok(result)
}
pub(super) fn capture(c: Call, base: &Path) {
    let revision = c.env.start();
    let base = base.to_path_buf();
    let task = c.clone();
    if std::thread::Builder::new()
        .name("mori-environment-capture".into())
        .spawn(move || {
            let result = (|| {
                let id = text(&task.request["arguments"], "id");
                let all = read(&base)?;
                let prior = if id.is_empty() {
                    None
                } else {
                    Some(all.iter().find(|w| w.id == id).ok_or(GONE)?)
                };
                let start = Instant::now();
                let live = || {
                    task.live()
                        && task.env.revision.load(Ordering::Acquire) == revision
                        && start.elapsed() < Duration::from_secs(12)
                };
                let items = desktop::capture(&live);
                if !live() {
                    return Err("记录已取消或超时。");
                }
                task.env.preview(&task, revision, prior, items)
            })();
            task.finish(result)
        })
        .is_err()
    {
        c.finish(Err("无法开始记录窗口。"))
    }
}
#[derive(Default)]
pub(super) struct Index {
    stamp: Option<(std::time::SystemTime, u64)>,
    summaries: Vec<Value>,
}
impl Index {
    fn update(&mut self, base: &Path, rows: &[Work]) {
        self.stamp = stamp(base);
        self.summaries = rows
            .iter()
            .map(|w| {
                json!({"id":w.id,"name":w.name,"count":w.items.len(),
            "pages":w.items.iter().map(|v|v.pages.len()).sum::<usize>()})
            })
            .collect();
    }
    pub fn contains(&self, id: &str) -> bool {
        self.summaries.iter().any(|s| s["id"] == id)
    }
    pub fn entries(&mut self, base: &Path) -> Vec<Value> {
        if self.stamp != stamp(base) {
            self.update(base, &read(base).unwrap_or_default())
        }
        self.summaries.iter().map(|w|json!({"id":w["id"],"name":w["name"],"kind":"environment","keywords":"工作环境 环境 environment workspace"})).collect()
    }
    pub fn command(&mut self, c: &Call, base: &Path) -> Output {
        let a = &c.request["arguments"];
        let id = text(a, "id");
        let mut rows = read(base)?;
        let prior = || {
            rows.iter()
                .find(|w| w.id == id)
                .ok_or("工作环境已移除，请重新选择。")
        };
        match c.method() {
            "launcher.environmentList" => {}
            "launcher.environmentEdit" => {
                let w = prior()?;
                return c.env.preview(c, c.env.start(), Some(w), w.items.clone());
            }
            "launcher.environmentSave" => {
                let name = text(a, "name").trim();
                if name.is_empty()
                    || name.encode_utf16().count() > 32
                    || name.chars().any(char::is_control)
                {
                    return Err("请填写 1 至 32 个字符的环境名称。");
                }
                let mut draft = c.env.draft.lock().map_err(|_| GONE)?;
                let d = draft
                    .as_ref()
                    .filter(|d| d.key == text(a, "draft"))
                    .ok_or(GONE)?;
                if rows
                    .iter()
                    .find(|w| w.id == d.id)
                    .map(signature)
                    .transpose()?
                    != d.prior
                {
                    return Err(GONE);
                }
                if rows
                    .iter()
                    .any(|w| w.id != d.id && w.name.to_lowercase() == name.to_lowercase())
                {
                    return Err("已有同名环境，请换个名称。");
                }
                let new = d.id.is_empty();
                let id = if new {
                    format!("env:{}", crate::todo::draft::id().ok_or(WRITE)?)
                } else {
                    d.id.clone()
                };
                let items = select(&d.items, &a["selection"])?;
                rows.retain(|w| w.id != id);
                rows.insert(
                    0,
                    Work {
                        id: id.clone(),
                        name: name.into(),
                        items,
                    },
                );
                write(base, &rows, c)?;
                draft.take();
                if new {
                    pin(base, &id, true)
                }
            }
            "launcher.environmentDelete" => {
                prior()?;
                rows.retain(|w| w.id != id);
                write(base, &rows, c)?;
                pin(base, id, false)
            }
            "launcher.environmentRun" => return do_it(Effect::Environment(prior()?.id.clone())),
            "launcher.environmentShortcut" => {
                if !c.live() {
                    return Err(GONE);
                }
                desktop::shortcut(prior()?)?;
                return ok(json!({}));
            }
            _ => return Err(UNKNOWN),
        }
        self.update(base, &rows);
        ok(json!({"items":self.summaries}))
    }
}
fn stamp(base: &Path) -> Option<(std::time::SystemTime, u64)> {
    let m = path(base).metadata().ok()?;
    Some((m.modified().ok()?, m.len()))
}
fn pin(base: &Path, id: &str, add: bool) {
    if let Ok(mut layout) = Layout::load(base) {
        layout.pinned.retain(|v| v != id);
        if add {
            layout.pinned.push(id.into())
        } else {
            layout.recent.retain(|v| v != id);
            layout.hidden.retain(|v| v != id);
            layout.usage.remove(id);
        }
        let _ = layout.save(base);
    }
}
pub(crate) fn launch(id: &str) -> Fallible<()> {
    if cfg!(test) || !valid_id(id) {
        return Err(GONE);
    }
    use std::os::windows::process::CommandExt;
    std::process::Command::new(std::env::current_exe().map_err(|_| GONE)?)
        .args(["--open-environment", id])
        .creation_flags(0x08000000)
        .spawn()
        .map(|_| ())
        .map_err(|_| "无法开始恢复。")
}
pub(crate) fn run(base: PathBuf, id: String) -> Fallible<()> {
    if !valid_id(&id) || cfg!(test) {
        return Err(GONE);
    }
    let work = read(&base)?.into_iter().find(|w| w.id == id).ok_or(GONE)?;
    progress::run(work)
}
