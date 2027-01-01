//! Standalone launcher adapter. Lookup and execution use the same profile
//! owner. UI messages carry opaque IDs, never an executable command line.
mod directory;
mod file_queries;
pub(super) use file_queries::{FileQueries, SETUP, setup};
pub(crate) mod environment;
pub(super) mod icons;
mod lookup;
mod words;
use super::*;
use crate::data::text;
pub(super) use directory::{executable as can_launch, Directory};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc,
    },
};
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;
pub const DONE: u32 = WM_APP + 0x741;
// An action on a result is bound to its destination. It may have to wait
// for an in-place task edit to be saved before the page can change.
pub enum Arrival {
    Files(&'static str, Option<u64>),
    Record(Arc<str>),
    Todo(String, Day),
    Pending,
    Transfer(files::activity::Destination),
}
pub enum Effect {
    Copy(String),
    Page(Page),
    Visit(Page, Arrival),
    Program(PathBuf),
    Environment(String),
    Capture(usize),
    File(PathBuf, String),
    Send {
        path: PathBuf,
        device: String,
        connection: u64,
    },
}
type Output = Result<(Value, Option<Effect>), &'static str>;
pub struct Answer {
    pub token: u64,
    pub serial: u64,
    pub data: Value,
    pub effect: Option<Effect>,
    pub used: Option<(Arc<str>, i64)>,
}
#[derive(Clone)]
pub struct Call {
    pub token: u64,
    pub serial: u64,
    pub owner: usize,
    pub device: String,
    pub request: Value,
    pub epoch: Arc<AtomicU64>,
    pub env: Arc<environment::Session>,
    pub recipient: Option<(String, u64)>,
    pub out: mpsc::Sender<Answer>,
}
const STALE: &str = "结果已变化，请重新搜索。";
const UNKNOWN: &str = "当前操作暂不可用。";
fn ok(data: Value) -> Output {
    Ok((data, None))
}
fn do_it(action: Effect) -> Output {
    Ok((json!({}), Some(action)))
}
impl Call {
    pub fn method(&self) -> &str {
        text(&self.request, "method")
    }
    pub fn scope(&self) -> &str {
        text(&self.request["arguments"], "scope")
    }
    pub fn live(&self) -> bool {
        self.epoch.load(Ordering::Acquire) == self.token
    }
    fn target(&self) -> Value {
        let (name, generation) = self
            .recipient
            .as_ref()
            .map_or(("", self.token), |(name, id)| (name.as_str(), *id));
        json!({"deviceId":self.device,"generation":generation,"online":self.recipient.is_some(),"name":name})
    }
    fn allowed(&self, current: &str) -> bool {
        let t = &self.request["arguments"]["target"];
        self.live()
            && self.device == current
            && (self.method() != "launcher.workspace"
                || text(t, "deviceId") == current && t["generation"] == self.target()["generation"])
    }
    fn favorite_use(&self, effect: &Option<Effect>) -> Option<(Arc<str>, i64)> {
        let a = &self.request["arguments"];
        if self.method() != "favorites.use"
            || !matches!(
                effect,
                Some(Effect::Copy(_) | Effect::Send { .. } | Effect::File(..))
            )
            || text(a, "action") == "drag"
        {
            return None;
        }
        Some((a["id"].as_str()?.into(), a["updatedAt"].as_i64()?))
    }
    pub fn finish(&self, r: Output) {
        if !self.live() {
            return;
        }
        let (data, effect) = match r {
            Ok((v, e)) => (json!({"ok":true,"result":v}), e),
            Err(message) => (json!({"ok":false,"message":message}), None),
        };
        if self
            .out
            .send(Answer {
                used: self.favorite_use(&effect),
                token: self.token,
                serial: self.serial,
                data,
                effect,
            })
            .is_ok()
        {
            unsafe {
                PostMessageW(self.owner as _, DONE, 0, 0);
            }
        }
    }
    pub fn tasks(
        &self,
        current: &str,
        items: impl FnOnce() -> Result<(Vec<Item>, Plan, u64), &'static str>,
    ) {
        if !self.allowed(current) || self.scope() != "todo" {
            self.finish(Err(STALE));
            return;
        }
        self.finish(items().and_then(|(list, plan, rev)| {
            let today = draft::clock("").ok_or(STALE)?.0;
            lookup::tasks(&self.request["arguments"], list, &plan, today, rev)
        }))
    }
}
#[test]
fn launcher_reorders_only_the_visible_slots_in_one_row() {
    let mut state = Layout {
        pinned: [
            "app:a",
            "command:todo",
            "app:hidden",
            "app:gone",
            "app:b",
            "command:ocr",
            "app:c",
        ]
        .map(String::from)
        .to_vec(),
        hidden: vec!["app:hidden".into()],
        ..Default::default()
    };
    let group = |id: &str| (id != "app:gone").then(|| id.starts_with("command:"));
    let original = state.pinned.clone();
    state.move_within_row("app:a", "app:c", group).unwrap();
    assert_eq!(
        state.pinned,
        [
            "app:b",
            "command:todo",
            "app:hidden",
            "app:gone",
            "app:c",
            "command:ocr",
            "app:a"
        ]
    );
    assert!(state
        .move_within_row("app:c", "command:todo", group)
        .is_err());
    assert!(state.move_within_row("app:c", "app:hidden", group).is_err());
    state.move_within_row("app:a", "app:b", group).unwrap();
    assert_eq!(state.pinned, original);
}
#[test]
fn launcher_uses_original_commands_and_preserves_explicit_native_record_pins() {
    let mut layout = Layout::default();
    assert_eq!(
        layout.commands().map(|v| v.0).collect::<Vec<_>>(),
        [
            "screenshot",
            "ocr",
            "send",
            "library",
            "clipboard",
            "todo",
            "devices",
            "mirror",
            "inbox",
            "settings",
            "translate",
            "favorites"
        ]
    );
    layout.pinned.push("command:record".into());
    assert_eq!(layout.commands().last().unwrap().0, "record");
    layout.hidden.push(layout.pinned.pop().unwrap());
    assert_eq!(layout.commands().last().unwrap().0, "record");
    layout.hidden.clear();
    assert!(!layout.retained_recorder());
}
#[test]
fn launcher_migrates_layout_and_keeps_query_history_local() {
    let root = std::env::temp_dir().join(format!("mori-layout-{}", draft::id().unwrap()));
    fs::create_dir(&root).unwrap();
    let path = root.join("launcher.json");
    let old=serde_json::to_vec(&json!({"Pinned":["command:messages","command:fileSearch","command:devices","command:ocr"],"Recent":["command:diskSpace","system:display"],"Hidden":["system:apps","command:fileSearch"],"Usage":{"command:fileSearch":{"Count":1},"system:display":{"Count":2,"LastUsedAt":123}},"QueryUsage":{"display":{"system:display":{"Count":1,"LastUsedAt":100}}}})).unwrap();
    fs::write(&path, &old).unwrap();
    let mut layout = Layout::load(&root).unwrap();
    Directory::default().align(&mut layout);
    assert_eq!(layout.pinned, ["command:devices", "command:ocr"]);
    layout.used("system:display", "  DisPlay  ");
    layout.used("app:1", "长期计划  甲乙");
    layout.save(&root).unwrap();
    let next = Layout::load(&root).unwrap();
    assert!(!next.usage.contains_key("command:fileSearch"));
    assert_eq!(next.usage["system:display"].count, 3);
    assert_eq!(next.query_usage["display"]["system:display"].count, 2);
    assert_eq!(next.recent, ["app:1", "system:display"]);
    assert_eq!(next.hidden, ["system:apps"]);
    assert_eq!(fs::read(&path).unwrap(), old);
    let file = root.join("launcher.bin");
    assert!(!String::from_utf8_lossy(&fs::read(&file).unwrap()).contains("长期计划"));
    fs::remove_file(file).unwrap();
    fs::write(&path, b"{").unwrap();
    assert!(Layout::load(&root).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"{");
    fs::remove_file(path).unwrap();
    fs::remove_dir(root).unwrap();
}
#[test]
fn quick_search_honors_private_rows_and_session() {
    let root = std::env::temp_dir().join(format!("mori-quick-{}", draft::id().unwrap()));
    let folder = root.join("Favorites");
    fs::create_dir_all(&folder).unwrap();
    let fixture = folder.join("favorites.json");
    fs::write(&fixture,json!({"version":2,"categories":[{"id":"office","name":"办公文件"}],"items":[
        {"id":"hidden","title":"private","content":"","protectedBody":"X","sensitive":true,"tags":[],"kind":"text"},
        {"id":"ordinary","title":"日常","categoryId":"office","content":format!("office {}深处的条目","a".repeat(4200)),"sensitive":false,"tags":["对账"],"kind":"text","useCount":19,"lastUsedAt":4567,"updatedAt":1},
        {"id":"0123456789abcdef0123456789abcdef","title":"文件","content":"","fileMode":"reference","fileName":"年报.xlsx","sourcePath":root.join("年报.xlsx"),"sensitive":false,"tags":[],"kind":"file","updatedAt":3}
    ]}).to_string()).unwrap();
    let (out, rx) = mpsc::channel();
    let mut c = Call {
        token: 1,
        serial: 11,
        owner: 0,
        device: "local".into(),
        request: json!({"method":"favorites.quickList","arguments":{}}),
        epoch: Arc::new(AtomicU64::new(1)),
        env: Default::default(),
        recipient: None,
        out,
    };
    let mut lib = library::Library::new(root.clone());
    let mut catalog = Catalog::default();
    let rows = catalog.resolve(&c, &root, &root, &mut lib).unwrap().0;
    assert_eq!(rows["items"].as_array().unwrap().len(), 2);
    assert_eq!(rows["items"][0]["id"], "ordinary");
    assert_eq!(rows["items"][0]["categoryName"], "办公文件");
    assert_eq!(rows["items"][0]["useCount"], 19);
    assert_eq!(rows["items"][0]["lastUsedAt"], 4567);
    assert_eq!(rows["items"][1]["fileName"], "年报.xlsx");
    assert_eq!(rows["deferred"], true);
    let mut model = crate::model::Model::new();
    model.replace(|_| true, crate::data::favorites(&rows));
    for k in [
        "办公文件",
        "bgwj",
        "rc",
        "对账",
        "年报.xlsx",
        "对账 日常",
        "office bgwj",
        "xlsx 文件",
    ] {
        model.change(k.into());
        assert_eq!(model.rows.len(), 1, "{k}");
    }
    model.change("深处的条目 对账".into());
    assert!(model.rows.is_empty());
    c.request = json!({"method":"favorites.quickMatches","arguments":{"query":model.query}});
    let found = catalog.resolve(&c, &root, &root, &mut lib).unwrap().0;
    let generation = model.generation;
    model.match_bodies(generation, &found);
    assert_eq!(model.rows.len(), 1);
    assert!(!found.to_string().contains("深处的条目"));
    model.change("private".into());
    model.match_bodies(generation, &found);
    assert!(model.rows.is_empty());
    c.request = json!({"method":"favorites.use","arguments":{"id":"ordinary","action":"copy","updatedAt":1}});
    let (_, effect) = catalog.resolve(&c, &root, &root, &mut lib).unwrap();
    let (id, stamp) = c.favorite_use(&effect).unwrap();
    assert!(matches!(effect,Some(Effect::Copy(ref body)) if body.ends_with("深处的条目")));
    let used = |clock| library::Request {
        page: Page::Favorites,
        token: 0,
        op: library::Op::Used(id.clone(), clock),
    };
    assert!(lib.execute(&root, used(stamp + 1)).result.is_err());
    let after = lib.execute(&root, used(stamp)).result.unwrap().unwrap();
    assert!(after
        .usage
        .is_some_and(|usage| usage.id == id && usage.uses == 20));
    assert!(after.rows.is_empty());
    c.request = json!({"method":"launcher.workspace","arguments":{"scope":"clipboard","target":{"deviceId":"local","generation":1}}});
    assert!(!c.allowed("phone"));
    assert!(c.allowed("local"));
    assert!(file(&c, fixture.clone(), "send").is_err());
    c.recipient = Some(("工作手机".into(), 45));
    c.request["arguments"]["target"] = c.target();
    assert!(matches!(
        file(&c, fixture.clone(), "send").unwrap().1,
        Some(Effect::Send { connection: 45, .. })
    ));
    c.recipient = Some(("工作手机".into(), 46));
    assert!(!c.allowed("local"));
    assert!(file(&c, fixture.clone(), "send").is_err());
    c.epoch.store(2, Ordering::Release);
    c.finish(do_it(Effect::Copy("stale".into())));
    assert!(rx.try_recv().is_err());
    fs::remove_file(fixture).unwrap();
    fs::remove_dir(folder).unwrap();
    fs::remove_dir(root).unwrap()
}
#[test]
fn quick_warmup_shares_inflight_scan_and_revalidates_expired_results() {
    let base = std::env::temp_dir().join(format!("mori-index-{}", draft::id().unwrap()));
    fs::create_dir(&base).unwrap();
    let (tx, events) = mpsc::sync_channel(3);
    let tx = Arc::new(tx);
    let port = Arc::downgrade(&tx);
    let (out, replies) = mpsc::channel();
    let mut catalog = Catalog::default();
    let mut library = library::Library::new(base.clone());
    let mut call = Call {
        token: 1,
        serial: 1,
        owner: 0,
        device: "local".into(),
        request: json!({"method":"launcher.snapshot","arguments":{}}),
        epoch: Arc::new(AtomicU64::new(1)),
        env: Default::default(),
        recipient: None,
        out,
    };
    let result = || {
        let Command::Applications(value) = events
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap()
        else {
            panic!("expected directory")
        };
        value
    };
    // Opening during startup joins the existing scan, including a rapid close/reopen.
    catalog.scan(port.clone());
    assert!(catalog.needs_index(&call, "local"));
    catalog.refresh(call.clone(), port.clone(), &base, &base, &mut library);
    call.epoch.store(2, Ordering::Release);
    call.token = 2;
    catalog.refresh(call.clone(), port.clone(), &base, &base, &mut library);
    assert_eq!(catalog.complete(result()).unwrap().token, 2);
    assert!(events.try_recv().is_err() && replies.try_recv().is_err());
    assert!(!catalog.needs_index(&call, "local"));
    // A background completion with no visible launcher must still fill the cache.
    catalog.built = None;
    catalog.scan(port.clone());
    assert!(catalog.complete(result()).is_none());
    assert!(!catalog.needs_index(&call, "local"));
    catalog.built = Some(Instant::now() - std::time::Duration::from_secs(301));
    assert!(catalog.needs_index(&call, "local"));
    catalog.refresh(call.clone(), port, &base, &base, &mut library);
    let cached = replies.try_recv().unwrap();
    assert_eq!(cached.data["result"]["refreshing"], true);
    assert!(cached.effect.is_none());
    assert!(catalog.complete(result()).is_none());
    let fresh = replies.try_recv().unwrap();
    assert_eq!(cached.serial, fresh.serial);
    assert_eq!(fresh.data["ok"], true);
    assert_eq!(fresh.data["result"]["unchanged"], true);
    assert!(!catalog.needs_index(&call, "local"));
    fs::remove_dir(&base).unwrap();
}
#[derive(Default)]
pub struct Catalog {
    apps: Directory,
    scanning: bool,
    pending: Option<(Call, bool)>,
    built: Option<Instant>,
    environments: environment::Index,
}
const COMMANDS: &[(&str, &str, &str)] = &[
    ("screenshot", "截图", "jt jietu screenshot capture"),
    ("ocr", "识别文字", "sbwz shibiewenzi ocr 截图文字识别"),
    ("send", "发送文件", "fswj fasongwenjian send transfer"),
    ("library", "手机相册", "sjxc shoujixiangce photos gallery"),
    ("clipboard", "剪贴板", "jtb jiantieban clipboard history"),
    ("todo", "待办", "db daiban todo task"),
    (
        "devices",
        "连接手机",
        "ljsj lianjieshouji pair devices 设备 配对",
    ),
    ("mirror", "手机投屏", "sjtp shoujitouping mirror screen"),
    (
        "inbox",
        "接收文件夹",
        "jswjj jieshouwenjianjia inbox downloads",
    ),
    ("settings", "Mori 设置", "mori sz shezhi settings"),
    (
        "translate",
        "翻译文本",
        "fy fywb fanyi fanyiwenben translate translation 英文 中文",
    ),
    (
        "favorites",
        "收藏夹",
        "scj shoucangjia favorites 收藏 备忘 脚本 常用",
    ),
];
// +200 starts recording from the capture toolbar. Honour a deliberate pin
// from a later native build without advertising a second default command.
const PINNED_RECORD: (&str, &str, &str) = ("record", "录屏", "record screen video mp4 gif luping");
#[derive(serde::Serialize, serde::Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Usage {
    #[serde(alias = "Count")]
    count: u32,
    #[serde(alias = "LastUsedAt")]
    last_used_at: i64,
}
type Stats = BTreeMap<String, Usage>;
#[derive(serde::Serialize, serde::Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct Layout {
    #[serde(alias = "Pinned")]
    pinned: Vec<String>,
    #[serde(alias = "Recent")]
    recent: Vec<String>,
    #[serde(alias = "Hidden")]
    hidden: Vec<String>,
    #[serde(alias = "Usage")]
    usage: Stats,
    #[serde(alias = "QueryUsage")]
    query_usage: BTreeMap<String, Stats>,
}
fn trim_stats<T>(map: &mut BTreeMap<String, T>, max: usize, when: impl Fn(&T) -> i64) {
    if map.len() <= max {
        return;
    }
    let mut by_time = map
        .iter()
        .map(|(k, v)| (when(v), k.clone()))
        .collect::<Vec<_>>();
    by_time.sort_unstable();
    for (_, k) in by_time.into_iter().take(map.len() - max) {
        map.remove(&k);
    }
}
pub(super) fn migrate_layout(base: &Path, value: Value) -> Result<(), &'static str> {
    let mut state: Layout = serde_json::from_value(value).map_err(|_| STALE)?;
    state.trim();
    state.save(base)?;
    Layout::load(base).map(|_| ())
}
impl Layout {
    fn retained_recorder(&self) -> bool {
        self.pinned
            .iter()
            .chain(&self.hidden)
            .any(|id| id == "command:record")
    }
    fn commands(
        &self,
    ) -> impl Iterator<Item = &'static (&'static str, &'static str, &'static str)> {
        COMMANDS
            .iter()
            .chain(self.retained_recorder().then_some(&PINNED_RECORD))
    }
    fn move_within_row(
        &mut self,
        source: &str,
        target: &str,
        group: impl Fn(&str) -> Option<bool>,
    ) -> Result<(), &'static str> {
        // Hidden and unavailable entries, and the other launcher row,
        // keep their slots even when a drag crosses a page boundary.
        let lane = group(source).ok_or(STALE)?;
        let hidden = self
            .hidden
            .iter()
            .map(String::as_str)
            .collect::<std::collections::HashSet<_>>();
        let slots = self
            .pinned
            .iter()
            .enumerate()
            .filter_map(|(i, k)| {
                (!hidden.contains(k.as_str()) && group(k) == Some(lane)).then_some(i)
            })
            .collect::<Vec<_>>();
        let position = |key: &str| {
            slots
                .iter()
                .position(|&i| self.pinned[i] == key)
                .ok_or(STALE)
        };
        let (from, to) = (position(source)?, position(target)?);
        if from < to {
            for i in from..to {
                self.pinned.swap(slots[i], slots[i + 1]);
            }
        } else {
            for i in (to..from).rev() {
                self.pinned.swap(slots[i], slots[i + 1]);
            }
        }
        Ok(())
    }
    fn trim(&mut self) {
        trim_stats(&mut self.usage, 500, |v| v.last_used_at);
        for map in self.query_usage.values_mut() {
            trim_stats(map, 10, |v| v.last_used_at);
        }
        trim_stats(&mut self.query_usage, 200, |map| {
            map.values().map(|v| v.last_used_at).max().unwrap_or(0)
        });
    }
    fn used(&mut self, id: &str, query: &str) {
        self.recent.retain(|k| k != id);
        self.recent.insert(0, id.into());
        self.recent.truncate(90);
        let now = planner::now();
        let record = |map: &mut Stats| {
            let usage = map.entry(id.to_owned()).or_default();
            usage.count = usage.count.saturating_add(1).min(1_000_000);
            usage.last_used_at = now;
        };
        record(&mut self.usage);
        let q = query
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        if !q.is_empty() && q.encode_utf16().count() <= 32 {
            record(self.query_usage.entry(q).or_default());
        }
        self.trim();
    }
    fn load(base: &Path) -> Result<Self, &'static str> {
        match store::bounded(&base.join("launcher.bin"), 2 << 20) {
            Ok(mut data) => {
                serde_json::from_slice(&store::protect(&mut data, false).map_err(|_| STALE)?)
                    .map_err(|_| STALE)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                match store::bounded(&base.join("launcher.json"), 2 << 20) {
                    Ok(bytes) => {
                        let mut value: Self = serde_json::from_slice(
                            bytes.strip_prefix(&[239, 187, 191]).unwrap_or(&bytes),
                        )
                        .map_err(|_| STALE)?;
                        value.trim();
                        Ok(value)
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self {
                        pinned: COMMANDS
                            .iter()
                            .take(9)
                            .map(|(key, _, _)| format!("command:{key}"))
                            .collect(),
                        ..Default::default()
                    }),
                    _ => Err(STALE),
                }
            }
            _ => Err(STALE),
        }
    }
    fn save(&self, base: &Path) -> Result<(), &'static str> {
        let mut bytes = serde_json::to_vec(self).map_err(|_| STALE)?;
        let sealed = store::protect(&mut bytes, true).map_err(|_| STALE)?;
        if sealed.len() > 2 << 20 {
            return Err("启动记录已满。");
        }
        store::atomic(&base.join("launcher.bin"), &sealed).map_err(|err| {
            if err.kind() == std::io::ErrorKind::PermissionDenied {
                "无法写入启动器设置，请检查目录权限。"
            } else if err.kind() == std::io::ErrorKind::NotFound {
                "启动器目录不存在。"
            } else {
                "无法保存启动器设置。"
            }
        })
    }
}
fn file(c: &Call, path: PathBuf, action: &str) -> Output {
    if !disk::scan::plain_path(&path) {
        return Err(STALE);
    }
    match action {
        "send" => {
            let Some((_, connection)) = c.recipient.as_ref() else {
                return Err("手机已断开，请重新选择。");
            };
            let t = &c.request["arguments"]["target"];
            if !c.live()
                || t["deviceId"] != c.device
                || t["generation"] != *connection
                || t["online"] != true
                || !documents::regular(&path)
            {
                return Err(STALE);
            }
            do_it(Effect::Send {
                path,
                device: c.device.clone(),
                connection: *connection,
            })
        }
        "open" | "reveal" | "copyFile" | "drag" => do_it(Effect::File(path, action.to_owned())),
        _ => Err(UNKNOWN),
    }
}
impl Catalog {
    pub fn needs_index(&self, c: &Call, device: &str) -> bool {
        c.allowed(device)
            && (c.method() == "launcher.refresh"
                || c.method() == "launcher.snapshot"
                    && self.built.is_none_or(|t| t.elapsed().as_secs() > 300))
    }
    // Only a snapshot can receive an interim result. A manual refresh must
    // still wait for the new directory, and a mutation must run exactly once.
    pub fn refresh(
        &mut self,
        c: Call,
        port: std::sync::Weak<mpsc::SyncSender<Command>>,
        base: &Path,
        root: &Path,
        library: &mut library::Library,
    ) {
        let mut served = false;
        if self.built.is_some() && c.method() == "launcher.snapshot" {
            if let Ok((mut snapshot, None)) = self.resolve(&c, base, root, library) {
                snapshot["refreshing"] = Value::Bool(true);
                c.finish(ok(snapshot));
                served = true;
            }
        }
        if let Some((old, _)) = self.pending.replace((c, served)) {
            old.finish(Err(STALE));
        }
        self.scan(port);
    }
    // One directory per process, independent of the active phone. Startup
    // and rapid reopen share a scan. Never retain a view while prefetching.
    pub fn scan(&mut self, port: std::sync::Weak<mpsc::SyncSender<Command>>) {
        if self.scanning {
            return;
        }
        self.scanning = true;
        if std::thread::Builder::new()
            .name("mori-apps".into())
            .spawn(move || {
                use windows_sys::Win32::System::Threading::{
                    GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL,
                };
                if port.strong_count() == 0 {
                    return;
                }
                unsafe {
                    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
                }
                let apps = std::panic::catch_unwind(directory::discover)
                    .ok()
                    .map(Box::new);
                if let Some(tx) = port.upgrade() {
                    let _ = tx.send(Command::Applications(apps));
                }
            })
            .is_err()
        {
            self.complete(None);
        }
    }
    pub fn complete(&mut self, list: Option<Box<Directory>>) -> Option<Call> {
        self.scanning = false;
        let pending = self.pending.take();
        let Some(apps) = list else {
            pending?.0.finish(Err("无法读取应用列表，请刷新。"));
            return None;
        };
        self.built = Some(Instant::now());
        // Avoid rebuilding models and reloading every visible icon under the
        // pointer when the timed refresh found the same set of applications.
        if let Some((call, true)) = &pending {
            if self.apps == *apps {
                call.finish(ok(json!({"unchanged":true})));
                return None;
            }
        }
        self.apps = *apps;
        pending.map(|(call, _)| call)
    }
    pub fn handle(
        &mut self,
        c: Call,
        base: &Path,
        root: &Path,
        current: &str,
        library: &mut library::Library,
    ) {
        if !c.allowed(current) {
            c.finish(Err(STALE));
            return;
        }
        if c.method() == "launcher.environmentCapture" {
            environment::capture(c, base);
            return;
        }
        if c.method() == "launcher.visibleIcons" {
            icons::request(c, &self.apps.entries);
            return;
        }
        let result = self.resolve(&c, base, root, library);
        c.finish(result)
    }
    fn resolve(
        &mut self,
        c: &Call,
        base: &Path,
        root: &Path,
        library: &mut library::Library,
    ) -> Output {
        let method = c.method();
        let a = &c.request["arguments"];
        let id = text(a, "id");
        let action = text(a, "action");
        if method.starts_with("launcher.environment") {
            return self.environments.command(c, base);
        }
        match method {
            "launcher.workspaceContext" => return ok(c.target()),
            "launcher.workspace"
            | "favorites.quickList"
            | "favorites.quickMatches"
            | "favorites.use"
            | "favorites.locate" => {
                let clips = method == "launcher.workspace";
                if clips && c.scope() != "clipboard" {
                    return Err(STALE);
                }
                let page = if clips {
                    Page::Clipboard
                } else {
                    Page::Favorites
                };
                let req = library::Request {
                    page,
                    token: c.token,
                    op: library::Op::Open,
                };
                let view = library.execute(root, req).result?.ok_or(STALE)?;
                // The library's standard view omits all protected rows.
                if method == "favorites.quickList" {
                    return ok(lookup::favorites(view));
                }
                if method == "favorites.quickMatches" {
                    return ok(lookup::matches(view, text(a, "query"), c));
                }
                if clips && action == "query" {
                    return lookup::clipboard(view, text(a, "query"));
                }
                let row = view
                    .rows
                    .into_iter()
                    .find(|r| &*r.id == id && (clips || Some(r.time) == a["updatedAt"].as_i64()))
                    .ok_or(STALE)?;
                if action == "locate" || method == "favorites.locate" {
                    return do_it(Effect::Visit(page, Arrival::Record(row.id)));
                }
                if let Some(f) = row.file {
                    return file(
                        c,
                        f.path,
                        if action == "copy" { "copyFile" } else { action },
                    );
                }
                return match action {
                    "copy" => do_it(Effect::Copy(row.body.to_string())),

                    "favorite" if clips => {
                        library
                            .execute(
                                root,
                                library::Request {
                                    page,
                                    token: c.token,
                                    op: library::Op::Collect(row.id),
                                },
                            )
                            .result?;
                        ok(json!({}))
                    }
                    _ => Err(UNKNOWN),
                };
            }
            _ => {}
        }
        let mut layout = Layout::load(base)?;
        self.apps.align(&mut layout);
        let id = self.apps.canonical(id);
        let command = id
            .strip_prefix("command:")
            .and_then(|v| layout.commands().find(|item| item.0 == v))
            .map(|i| i.0);
        let known = command.is_some()
            || self.apps.entries.contains_key(id)
            || self.environments.contains(id);
        let mut snapshot = false;
        match method {
            "launcher.snapshot" | "launcher.refresh" => {
                snapshot = true;
            }
            "perform" if !layout.hidden.iter().any(|k| k == id) => {
                if let Some(key) = command {
                    let effect = match key {
                        "screenshot" => Effect::Capture(0),
                        "ocr" => Effect::Capture(3),
                        "record" => Effect::Capture(2),
                        "favorites" => Effect::Page(Page::Favorites),
                        "settings" => Effect::Page(Page::Settings),
                        "clipboard" => Effect::Page(Page::Clipboard),
                        "todo" => Effect::Page(Page::Todo),
                        "devices" | "send" | "mirror" | "inbox" | "library" => Effect::Visit(
                            Page::Files,
                            Arrival::Files(key, c.recipient.as_ref().map(|v| v.1)),
                        ),
                        _ => return Err(UNKNOWN),
                    };
                    return do_it(effect);
                }
                let entry = self
                    .apps
                    .entries
                    .get(id)
                    .filter(|e| can_launch(&e.path))
                    .ok_or(STALE)?;
                let path = entry.path.clone();
                layout.used(id, text(a, "query"));
                let _ = layout.save(base);
                return do_it(Effect::Program(path));
            }
            "launcher.pin" if known => {
                layout.pinned.retain(|v| v != id);
                if a["pinned"] == true {
                    if layout.pinned.len() >= 180 {
                        return Err("最多固定 180 个项目。");
                    }
                    layout.pinned.push(id.into())
                }
            }
            "launcher.hide"
                if known || a["hidden"] == false && layout.hidden.iter().any(|key| key == id) =>
            {
                layout.hidden.retain(|v| v != id);
                if a["hidden"] == true {
                    if layout.hidden.len() >= 10000 {
                        return Err("隐藏项目已达上限。");
                    }
                    layout.hidden.push(id.into())
                }
            }
            "launcher.move" if known => {
                let recorder = layout.retained_recorder();
                let target = self.apps.canonical(text(a, "targetId"));
                layout.move_within_row(id, target, |key| {
                    if key.strip_prefix("command:").is_some_and(|k| {
                        COMMANDS.iter().any(|v| v.0 == k) || recorder && k == PINNED_RECORD.0
                    }) {
                        Some(true)
                    } else if self.apps.entries.contains_key(key) || self.environments.contains(key)
                    {
                        Some(false)
                    } else {
                        None
                    }
                })?;
            }
            "launcher.clearRecent" => layout.recent.clear(),
            "launcher.restoreHidden" => layout.hidden.clear(),
            _ => return Err(UNKNOWN),
        }
        if !snapshot {
            layout.save(base)?
        }
        let mut data = serde_json::to_value(&layout).map_err(|_| STALE)?;
        if snapshot {
            let mut rows=layout.commands().map(|(k,name,words)|json!({"id":format!("command:{k}"),"action":k,"name":name,"kind":"command","keywords":words})).collect::<Vec<_>>();
            rows.extend(self.apps.entries.iter().map(|(id,app)|json!({"id":id,"name":app.name,"kind":app.kind,"keywords":app.keywords})));
            rows.extend(self.environments.entries(base));
            data["entries"] = Value::Array(rows);
            data["workspace"] = c.target();
            data["fileSearchAvailable"] = json!(file_queries::has_file_index());
        }
        ok(data)
    }
}
