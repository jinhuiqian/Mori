//! Disk usage scans, space maps and explicit recycle review.
mod actions;
mod filter;
mod lenses;
mod policy;
mod safety;
pub(super) use policy::{folder as known_folder, known as system_folder};
pub(super) mod scan;
#[cfg(test)]
mod tests;
mod tiles;
mod view;
use super::*;
use policy::{Policy, Target};
use scan::{FileRef, Index, Volume, MIB};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Condvar, Mutex,
    },
};
use windows_sys::Win32::UI::WindowsAndMessaging::{KillTimer, PostMessageW, SetTimer};

type Result<T> = std::result::Result<T, &'static str>;
pub const READY_DISK: u32 = WM_APP + 0x709;
pub const TYPING: usize = 0x70a;
pub const LIVE: u32 = WM_APP + 0x70d;
#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    #[default]
    Map,
    Large,
    Duplicates,
}
impl View {
    fn title(self) -> &'static str {
        match self {
            Self::Map => "磁盘占用",
            Self::Large => "大文件",
            Self::Duplicates => "重复文件",
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Button {
    Tab(View),
    Root,
    Drive(usize),
    PickFolder,
    Scan,
    Pause,
    Stop,
    Clear,
    Kind(usize),
    OldOnly,
    Row(u64, usize),
    PreviewRow(u64, usize),
    RowRecycle(u64, usize),
    Tile(u64, usize),
    Rank(u64, usize),
    TileOptions(u64, usize),
    Unknown,
    BackToRank,
    CollapseScope,
    RecycleBin,
    Recheck,
    ShowRow(u64, usize),
    Node(u64, usize, NodeOp),
    Lens,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeOp {
    Recycle,
    Reveal,
}
#[derive(Clone)]
struct Row {
    node: usize,
    other: Option<usize>,
}
impl Row {
    fn plain(node: usize) -> Self {
        Self { node, other: None }
    }
}

struct Work {
    hwnd: usize,
    id: usize,
    cancel: AtomicBool,
    keep_partial: AtomicBool,
    paused: Mutex<bool>,
    resume: Condvar,
    progress: AtomicU64,
    detail: AtomicU64,
    show_map: AtomicBool,
    awaiting: AtomicBool,
    overview: Mutex<Option<Index>>,
}
impl Work {
    fn new(hwnd: usize) -> Arc<Self> {
        static SERIAL: AtomicU64 = AtomicU64::new(1);
        Arc::new(Self {
            hwnd,
            id: SERIAL.fetch_add(1, Ordering::Relaxed) as usize,
            cancel: AtomicBool::new(false),
            keep_partial: AtomicBool::new(false),
            paused: Mutex::new(false),
            resume: Condvar::new(),
            progress: AtomicU64::new(0),
            detail: AtomicU64::new(0),
            show_map: AtomicBool::new(false),
            awaiting: AtomicBool::new(false),
            overview: Mutex::new(None),
        })
    }
    fn wake(&self) {
        if self.hwnd != 0 {
            unsafe {
                PostMessageW(self.hwnd as _, READY_DISK, self.id, 0);
            }
        }
    }
    fn progress(&self, n: u64, detail: u64) {
        self.detail.store(detail, Ordering::Relaxed);
        self.progress.store(n, Ordering::Release);
        self.wake()
    }
    fn stop(&self) {
        let mut paused = self.paused.lock().unwrap();
        self.cancel.store(true, Ordering::Release);
        *paused = false;
        self.resume.notify_all()
    }
    fn checkpoint(&self) -> bool {
        let mut pause = self.paused.lock().unwrap();
        while *pause {
            pause = self.resume.wait(pause).unwrap()
        }
        !self.cancel.load(Ordering::Acquire)
    }
}
#[derive(PartialEq, Clone, Copy)]
enum Task {
    Open,
    Scan,
    Analyze,
    Hash,
    Recycle,
}
impl Task {
    fn writing(self) -> bool {
        self == Self::Recycle
    }
}
enum Output {
    Open(Vec<Volume>, Policy),
    Tree(Index),
    Rows(Vec<Row>),
    Recycled(policy::Receipt),
}
struct Running {
    task: Task,
    work: Arc<Work>,
    rx: mpsc::Receiver<Result<Output>>,
}
impl Drop for Running {
    fn drop(&mut self) {
        self.work.stop()
    }
}
#[cfg(test)]
#[test]
fn confirmed_recycle_outlives_tab_without_reusing_an_old_result() {
    let mut d = Disk::default();
    let (ready, release) = mpsc::channel();
    d.start(Task::Recycle, move |_| {
        ready.send(()).unwrap();
        Ok(Output::Recycled(policy::Receipt { removed: vec![1, 2], skipped: 1, volume: None }))
    });
    let id = d.running.as_ref().unwrap().work.id;
    d.leave_page();
    assert!(d.writing());
    d.finish_away(id.wrapping_add(1));
    assert!(d.writing());
    release
        .recv_timeout(std::time::Duration::from_secs(3))
        .unwrap();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while d.writing() {
        d.finish_away(id);
        assert!(std::time::Instant::now() < end);
        if d.writing() {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
    d.enter();
    assert!(!d.running());
    assert!(d.message.contains("回收站 2 项") && d.message.contains("跳过 1 项"));
    d.leave();
    assert!(d.message.is_empty());
}

#[derive(Default)]
pub struct Disk {
    pub hwnd: usize,
    pub profile: PathBuf,
    pending_recycle_receipt: bool,
    drives: Vec<Volume>,
    volume: Option<Volume>,
    gauge: view::Capacity,
    side_motion: ui::Transition,
    policy: Option<Arc<Policy>>,
    view: View,
    tree: Option<Arc<Index>>,
    cached: HashMap<PathBuf, Arc<Index>>,
    watcher: Option<scan::live::Watch>,
    hidden: bool,
    // Separate from the actionable index, including when a scan is paused.
    preview_map: Option<(Index, tiles::Map)>,
    running: Option<Running>,
    generation: u64,
    rows: Vec<Row>,
    total: usize,
    large_kind: usize,
    large_old_only: bool,
    freed_bytes: u64,
    filter_pending: bool,
    pub scroll: f32,
    message: String,
    tiles: tiles::Map,
    lens: lenses::Lens,
    pub animating: bool,
}
impl Disk {
    pub(super) fn active_view(&self) -> View {
        self.view
    }
    pub fn bind(&mut self, hwnd: usize, profile: PathBuf) {
        self.hwnd = hwnd;
        self.profile = profile
    }
    #[cfg(test)]
    pub fn running(&self) -> bool {
        self.running.is_some()
    }
    pub fn enter(&mut self) {
        if self.task() == Some(Task::Recycle) || std::mem::take(&mut self.pending_recycle_receipt) {
            return;
        }
        let root = self.profile.clone();
        self.start(Task::Open, move |_| {
            #[cfg(test)]
            let drives = vec![];
            #[cfg(not(test))]
            let drives = scan::volumes();
            Ok(Output::Open(drives, Policy::load(&root)?))
        })
    }
    pub fn visibility(&mut self, visible: bool) {
        self.hidden = !visible;
        if !visible {
            self.watcher = None;
        } else {
            self.watch_map();
        }
    }
    fn watch_map(&mut self) {
        if cfg!(test) || self.hidden || self.view != View::Map || self.watcher.is_some() {
            return;
        }
        let (Some(tree), Some(policy)) = (&self.tree, &self.policy) else {
            return;
        };
        if !tree.limited && !tree.stopped && tree.volume.serial != 0 {
            self.watcher = scan::live::Watch::start(
                tree.volume.clone(),
                self.profile.clone(),
                policy.clone(),
                self.hwnd,
            );
        }
    }
    pub fn live(&mut self) -> bool {
        if !self.at_map() {
            return false;
        }
        let Some(watcher) = &self.watcher else {
            return false;
        };
        let Some(tree) = self.tree.as_mut().and_then(Arc::get_mut) else {
            return false;
        };
        let mut dirty = false;
        while let Some(update) = watcher.next() {
            let (changed, overflow) = tree.apply_live(update);
            dirty |= changed;
            if tree.limited {
                self.watcher = None;
                dirty = true;
                break;
            }
            if let Some(message) = overflow {
                self.message = message.into();
                dirty = true;
            }
        }
        if dirty {
            self.volume = Some(tree.volume.clone());
            self.generation = self.generation.wrapping_add(1);
            self.tiles.changed(tree);
        }
        dirty
    }
    pub(super) fn leave_page(&mut self) {
        if self.task() != Some(Task::Recycle) {
            self.leave();
            return;
        }
        // A user-confirmed recycle is independent of the visible tab.
        // Drop the scan UI and its textures, retaining only the running
        // operation and the drive picker needed by the returning page.
        let job = self.running.take();
        let drives = std::mem::take(&mut self.drives);
        let volume = self.volume.take();
        let policy = self.policy.take();
        self.leave();
        self.running = job;
        self.drives = drives;
        self.volume = volume;
        self.policy = policy;
    }
    pub(super) fn finish_away(&mut self, id: usize) {
        if self.task() == Some(Task::Recycle) && self.receive(id) {
            self.pending_recycle_receipt = true;
        }
    }
    pub fn leave(&mut self) {
        if self.hwnd != 0 {
            unsafe {
                KillTimer(self.hwnd as _, TYPING);
            }
        }
        let fresh = Self {
            hwnd: self.hwnd,
            profile: self.profile.clone(),
            generation: self.generation.wrapping_add(1),
            ..Self::default()
        };
        *self = fresh;
    }
    fn task(&self) -> Option<Task> {
        self.running.as_ref().map(|r| r.task)
    }
    pub fn writing(&self) -> bool {
        self.task().is_some_and(Task::writing)
    }
    fn start(&mut self, task: Task, run: impl FnOnce(&Work) -> Result<Output> + Send + 'static) {
        if self.writing() {
            return;
        }
        self.running = None;
        self.message.clear();
        let (tx, rx) = mpsc::sync_channel(1);
        self.preview_map = None;
        let work = Work::new(self.hwnd);
        work.show_map.store(
            task == Task::Scan && self.view == View::Map,
            Ordering::Relaxed,
        );
        let send = work.clone();
        if std::thread::Builder::new()
            .name("mori-disk".into())
            .spawn(move || {
                let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&send)))
                    .unwrap_or(Err("磁盘任务中断。"));
                if tx.send(out).is_ok() {
                    send.wake()
                }
            })
            .is_err()
        {
            self.message = "无法启动磁盘任务。".into();
            return;
        }
        self.running = Some(Running { work, task, rx })
    }
    fn clear_rows(&mut self) {
        self.filter_pending = false;
        self.generation = self.generation.wrapping_add(1);
        self.scroll = 0.;
        self.total = 0;
        self.rows.clear();
        self.lens = Default::default();
        if self.tree.is_none() {
            self.watcher = None;
            let revision = self.tiles.revision.wrapping_add(1);
            self.tiles = tiles::Map::default();
            self.tiles.revision = revision;
        }
    }
    fn revisit(&mut self, volume: &Volume) -> bool {
        if self.tree.is_none()
            || self.running.is_some()
            || self.volume.as_ref().is_none_or(|old| {
                old.serial != volume.serial
                    || !old
                        .path
                        .as_os_str()
                        .eq_ignore_ascii_case(volume.path.as_os_str())
            })
        {
            return false;
        }
        true
    }
    fn cache_key(path: &Path) -> PathBuf {
        PathBuf::from(path.to_string_lossy().to_lowercase())
    }
    fn remember_current(&mut self) {
        if let Some(tree) = self.tree.clone().filter(|t| !t.stopped && !t.limited) {
            if self.cached.len() >= 4 {
                if let Some(old) = self.cached.keys().next().cloned() {
                    self.cached.remove(&old);
                }
            }
            self.cached.insert(Self::cache_key(&tree.volume.path), tree);
        }
    }
    fn select(&mut self, volume: Volume) {
        self.remember_current();
        self.view = View::Map;
        self.running = None;
        self.watcher = None;
        self.message.clear();
        let hit = self
            .cached
            .get(&Self::cache_key(&volume.path))
            .filter(|t| t.volume.serial != 0 && t.volume.serial == volume.serial)
            .cloned();
        if let Some(tree) = hit {
            self.tree = Some(tree);
            self.volume = Some(volume);
            let revision = self.tiles.revision.wrapping_add(1);
            self.tiles = tiles::Map::default();
            self.tiles.revision = revision;
            self.clear_rows();
            self.watch_map();
            self.live();
        } else {
            self.tree = None;
            self.clear_rows();
            self.volume = Some(volume);
        }
    }
    fn scan(&mut self) {
        self.begin_scan(false)
    }
    fn scan_requested(&mut self) {
        self.begin_scan(true)
    }
    fn begin_scan(&mut self, explicit: bool) {
        if self.writing() || matches!(self.task(), Some(Task::Scan)) {
            return;
        }
        let Some(volume) = self.volume.clone() else {
            return;
        };
        self.cached.remove(&Self::cache_key(&volume.path));
        self.view = View::Map;
        self.tree = None;
        self.clear_rows();
        self.start(Task::Scan, move |work| {
            let fresh = Volume::read(volume.path.clone()).ok_or("磁盘不可用。")?;
            if volume.serial != 0 && fresh.serial != volume.serial {
                return Err("磁盘已更换，请重新选择。");
            }
            // A folder selection and an automatic refresh must never raise UAC.
            // Only an explicit scan of a known local NTFS drive may do so.
            let tree = if explicit && volume.fast && fresh.fast && !cfg!(test) {
                scan::ntfs::scan(fresh, work)?
            } else {
                scan::scan(fresh, work)?
            };
            Ok(Output::Tree(tree))
        })
    }
    pub(super) fn refresh(&mut self) {
        if matches!(self.task(), Some(Task::Scan | Task::Open)) || self.writing() {
            return;
        }
        self.running = None;
        self.message.clear();
        if self.filter_pending && self.hwnd != 0 {
            unsafe {
                KillTimer(self.hwnd as _, TYPING);
            }
        }
        self.clear_rows();
        let Some(policy) = self.policy.clone() else {
            return;
        };
        let mode = self.view;
        if let Some(tree) = self.tree.clone() {
            if mode == View::Map {
                return;
            }
            if mode == View::Duplicates {
                self.start(Task::Hash, move |w| {
                    policy::duplicates(&tree, &policy, w, 50 * MIB).map(Output::Rows)
                });
            } else {
                let term = self.tiles.filter.clone();
                let kind = self.large_kind;
                let old_only = self.large_old_only;
                self.start(Task::Analyze, move |w| {
                    lenses::analyze(&tree, &term, kind, old_only, w).map(Output::Rows)
                });
            }
        }
    }
    pub fn receive(&mut self, id: usize) -> bool {
        let Some(job) = self.running.as_ref().filter(|r| r.work.id == id) else {
            return false;
        };
        let Ok(out) = job.rx.try_recv() else {
            if job.task == Task::Scan && self.view == View::Map {
                if let Some(preview) = job.work.overview.try_lock().ok().and_then(|mut v| v.take())
                {
                    let mut map = self
                        .preview_map
                        .take()
                        .map_or_else(tiles::Map::default, |(_, m)| m);
                    map.filter.clone_from(&self.tiles.filter);
                    map.apply();
                    map.next_sample();
                    self.preview_map = Some((preview, map));
                }
            }
            return false;
        };
        self.preview_map = None;
        self.running = None;
        match out {
            Err(e) => {
                self.message = e.into()
            }
            Ok(Output::Open(drives, policy)) => {
                self.policy = Some(Arc::new(policy));
                self.volume = scan::preferred(&drives).cloned();
                self.drives = drives;
                if self.volume.is_none() {
                    self.message = "没有可用的本机磁盘。".into()
                }
            }
            Ok(Output::Tree(tree)) => {
                self.volume = Some(tree.volume.clone());
                let arc = Arc::new(tree);
                if !arc.stopped && !arc.limited {
                    self.cached
                        .insert(Self::cache_key(&arc.volume.path), arc.clone());
                }
                self.tree = Some(arc);
                self.watch_map();
                self.refresh()
            }
            Ok(Output::Rows(rows)) => {
                self.total = rows.len();
                self.rows = rows;
                self.lens = lenses::Lens::new(&self.rows, self.tree.as_deref());
            }
            Ok(Output::Recycled(receipt)) => self.reconcile(receipt),
        }
        true
    }

    fn reconcile(&mut self, receipt: policy::Receipt) {
        let policy::Receipt { removed, skipped, volume } = receipt;
        let done = removed.len();
        if let Some(drive) = &volume {
            self.cached.remove(&Self::cache_key(&drive.path));
        }
        // The worker has released its reference by the time the receipt
        // arrives. Never clone a large index or attach it to another page.
        let current = self.tree.as_mut().and_then(Arc::get_mut).zip(volume)
            .filter(|(tree, drive)| {
                tree.volume.path == drive.path && tree.volume.serial == drive.serial
                    && drive.serial != 0 && removed.iter().all(|&id| id != 0 && id < tree.nodes.len())
            });
        if let Some((tree, drive)) = current {
            let gained: u64 = removed
                .iter()
                .filter(|&&id| !tree.nodes[id].removed())
                .map(|&id| tree.nodes[id].used)
                .sum();
            self.freed_bytes = self.freed_bytes.saturating_add(gained);
            tree.volume = drive.clone();
            self.volume = Some(drive.clone());
            if let Some(old) = self.drives.iter_mut().find(|v| v.path == drive.path) {
                *old = drive;
            }
            for &id in &removed {
                // Idempotent when the directory watcher reports the same move.
                tree.forget(id);
            }
            self.tiles.changed(tree);
            self.generation = self.generation.wrapping_add(1);
            if self.view != View::Map {
                self.rows.retain(|r| !tree.nodes[r.node].removed()
                    && r.other.is_none_or(|n| !tree.nodes[n].removed()));
                if self.view == View::Duplicates {
                    let groups = self.rows.iter().filter_map(|r| r.other.filter(|&id| id != r.node))
                        .collect::<std::collections::HashSet<_>>();
                    self.rows.retain(|r| r.other.is_some_and(|id| groups.contains(&id)));
                }
                self.total = self.rows.len();
                self.lens = lenses::Lens::new(&self.rows, Some(tree));
            }
            self.live();
        } else {
            self.tree = None;
            self.view = View::Map;
            self.clear_rows();
        }
        if let Some(tree) = self.tree.clone().filter(|t| !t.stopped && !t.limited) {
            self.cached.insert(Self::cache_key(&tree.volume.path), tree);
        }
        self.message = match (done, skipped) {
            (0, _) => format!("未移入任何项目，已跳过 {skipped} 项，请重新扫描。"),
            (_, 0) => format!("已将 {done} 项移入回收站。"),
            _ => format!("已移入回收站 {done} 项，跳过 {skipped} 项。"),
        };
    }
    fn switch(&mut self, view: View) {
        if self.writing() || view == self.view {
            return;
        }
        self.scroll = 0.;
        self.filter_pending = false;
        self.view = view;
        if view == View::Map {
            self.watch_map();
        }
        if let Some(running) = self.running.as_ref().filter(|job| job.task == Task::Scan) {
            running
                .work
                .show_map
                .store(view == View::Map, Ordering::Relaxed);
            if view != View::Map {
                self.preview_map = None;
            }
        }
        if self.hwnd != 0 {
            unsafe {
                KillTimer(self.hwnd as _, TYPING);
            }
        }
        if !matches!(self.task(), Some(Task::Scan | Task::Open)) {
            self.refresh();
            if view == View::Map {
                self.live();
            }
        } else {
            self.clear_rows()
        }
    }
    pub fn field_name(&self) -> &'static str {
        match self.view {
            View::Large => "筛选大文件",
            _ => "筛选图块",
        }
    }
    pub fn spoken(&self, b: Button) -> String {
        match b {
            Button::Tab(v) => v.title(),
            Button::Root => "选择磁盘或文件夹",
            Button::Drive(i) => {
                return self
                    .drives
                    .get(i)
                    .map_or_else(String::new, Volume::title);
            }
            Button::PickFolder => "选择文件夹",
            Button::Scan if self.volume.as_ref().is_some_and(|v| v.fast) && self.tree.is_some() => {
                "重新快扫"
            }
            Button::Scan if self.tree.is_some() => "重新扫描",
            Button::Scan if self.volume.as_ref().is_some_and(|v| !v.fast) => "开始扫描",
            Button::Scan => "快速扫描",
            Button::Pause => "暂停或继续扫描",
            Button::Stop => "停止扫描，保留部分结果",
            Button::Clear => "清除筛选",
            Button::Kind(k) => lenses::LARGE_KINDS.get(k).map_or("全部", |v| v.0),
            Button::OldOnly => "仅看 90 天未修改",
            Button::Lens => "切换占用视图",
            Button::Tile(_, i)
            | Button::Rank(_, i)
            | Button::TileOptions(_, i)
            | Button::Node(_, i, _) => {
                let op = match b {
                    Button::TileOptions(..) => "操作",
                    Button::Node(_, _, NodeOp::Recycle) => "移入回收站",
                    Button::Node(_, _, NodeOp::Reveal) => "打开位置",
                    _ => "磁盘占用",
                };
                return self
                    .tree
                    .as_ref()
                    .filter(|t| i < t.nodes.len())
                    .map_or_else(String::new, |t| {
                        format!("{op}，{}，{}", t.label(i), view::bytes(t.nodes[i].used))
                    });
            }
            Button::Unknown => "未能归类",
            Button::BackToRank => "返回占用排行",
            Button::CollapseScope => "返回全盘排行",
            Button::RecycleBin => "打开系统回收站",
            Button::Recheck => "重新分析",
            Button::ShowRow(_, _) => "在资源管理器中显示",
            Button::PreviewRow(g, i) => {
                let Some(row) = self.rows.get(i).filter(|_| self.generation == g) else {
                    return String::new();
                };
                let name = self
                    .file(row)
                    .and_then(|f| f.path.file_name().map(|s| s.to_string_lossy().into_owned()))
                    .unwrap_or_default();
                return format!("预览，{name}");
            }
            Button::RowRecycle(g, i) => {
                let Some(row) = self.rows.get(i).filter(|_| self.generation == g) else {
                    return String::new();
                };
                let name = self
                    .file(row)
                    .and_then(|f| f.path.file_name().map(|s| s.to_string_lossy().into_owned()))
                    .unwrap_or_default();
                return format!("移入回收站，{name}");
            }
            Button::Row(g, i) => {
                let Some(row) = self.rows.get(i).filter(|_| self.generation == g) else {
                    return String::new();
                };
                return self
                    .file(row)
                    .and_then(|f| f.path.file_name().map(|s| s.to_string_lossy().into_owned()))
                    .unwrap_or_default();
            }
        }
        .to_owned()
    }
    pub fn text(&self) -> &str {
        match self.view {
            View::Map | View::Large => &self.tiles.filter,
            _ => "",
        }
    }
    pub fn map_selection(&self) -> bool {
        self.at_map() && self.tiles.selected.is_some()
    }
    pub(super) fn has_node(&self, g: u64, id: usize) -> bool {
        self.generation == g
            && self
                .tree
                .as_ref()
                .and_then(|t| t.nodes.get(id))
                .is_some_and(|n| !n.removed() && !n.dir())
    }
    fn grid_node(&self, row: &Row) -> Option<usize> {
        let id = row.node;
        (id > 0 && id < self.tree.as_ref()?.nodes.len()).then_some(id)
    }
    pub fn lens_open(&self) -> bool {
        self.view != View::Map
    }
    pub fn pointer_tile(&mut self, g: u64, id: usize, _x: f32, _y: f32) -> Button {
        Button::Tile(g, id)
    }
    pub fn sampling_map(&self) -> bool {
        self.view == View::Map && self.preview_map.is_some() && self.task() == Some(Task::Scan)
    }
    pub fn at_map(&self) -> bool {
        self.view == View::Map && self.tree.is_some() && self.task().is_none()
    }
    fn defer_filter(&mut self) {
        self.running = None;
        self.clear_rows();
        self.message.clear();
        if self.hwnd != 0 {
        let delay = 170;
            self.filter_pending = unsafe { SetTimer(self.hwnd as _, TYPING, delay, None) != 0 };
            if !self.filter_pending {
                self.refresh();
            }
        }
    }
    pub fn typing(&mut self, value: String) {
        if self.at_map() || self.sampling_map() {
            if self.tiles.filter != value {
                self.tiles.filter = value.replace(['\r', '\n'], " ");
                if self.hwnd != 0 {
                    unsafe {
                        SetTimer(self.hwnd as _, TYPING, 120, None);
                    }
                }
            }
            return;
        }
        if self.view == View::Large && !self.writing() && self.text() != value {
            self.tiles.filter = value.replace(['\r', '\n'], " ");
            self.tiles.apply();
            self.defer_filter();
        }
    }
    pub fn submit(&mut self) {
        self.filter_pending = false;
        if self.hwnd != 0 {
            unsafe {
                KillTimer(self.hwnd as _, TYPING);
            }
        }
        if self.at_map() || self.sampling_map() {
            self.tiles.apply();
            if let Some((_, map)) = &mut self.preview_map {
                map.filter.clone_from(&self.tiles.filter);
                map.apply()
            }
        } else if self.view == View::Large {
            self.refresh()
        }
    }
    fn file(&self, row: &Row) -> Option<FileRef> {
        Some(self.tree.as_ref()?.file(row.node))
    }
    fn removable(&self, id: usize) -> bool {
        let Some(tree) = &self.tree else {
            return false;
        };
        let Some(node) = tree.nodes.get(id) else {
            return false;
        };
        if id == 0
            || node.protected()
            || !node.complete()
            || tree.stopped
            || tree.limited
            || node.used == 0
            || tree.volume.serial == 0
        {
            return false;
        }
        let path = tree.path(id);
        self.policy.as_ref().is_some_and(|p| {
            if node.dir() {
                p.directory_allowed(&path)
            } else {
                !p.blocked(&path) && !p.excluded(&path)
            }
        })
    }
    fn candidate(&self, row: &Row) -> Option<Target> {
        let tree = self.tree.as_ref()?;
        if !self.removable(row.node) {
            return None;
        }
        let keep = if let Some(id) = row.other {
            if row.node == id {
                return None;
            }
            Some(self.tree.as_ref()?.file(id))
        } else {
            None
        };
        Some(Target::new(tree, row.node, keep))
    }
    pub fn drag(&self, generation: u64, index: usize) -> Option<Vec<PathBuf>> {
        if generation != self.generation || self.running.is_some() {
            return None;
        }
        let file = self.file(self.rows.get(index)?)?;
        let policy = self.policy.as_ref()?;
        (!file.dir && file.current() && !policy.blocked(&file.path)).then(|| vec![file.path])
    }
}
