use super::*;
use mori_workspace::files::{visible, File};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Album(link::gallery::Pick),
    Page(bool),
    Pick,
    Scope(u8),
    Queue,
    CloseQueue,
    Details(u128),
    RetryVisible(u64),
    ClearFinished(u64),
    Options,
    Grid,
    Search,
    Menu(u128),
    Context(u128),
    Retry(u128, u128),
    Cancel(u128, u128),
    Forget(u128, u128),
    Inbox,
    Row(u128),
    Open(u128),
    Preview(u128),
    Clear,
    ClearType,
}
const FILE_TYPES: [&str; 5] = ["所有文件", "图片", "视频", "文档", "其他"];
// Keep the original file and fractional row when a resize changes the
// number of columns. A deliberate scroll starts a new position.
#[derive(Clone, Copy)]
struct FilePosition {
    first: usize,
    fraction: f32,
    columns: usize,
    pitch: f32,
    applied: f32,
}
impl FilePosition {
    fn reveal(self, index: usize, height: f32, max: f32, len: usize) -> Self {
        let row = (index / self.columns) as f32 * self.pitch;
        if row >= self.applied && row + self.pitch <= self.applied + height {
            return self;
        }
        // Leave a row of context on longer jumps. Adjacent rows only need
        // the few pixels necessary to bring their action buttons into view.
        let offset = if row + self.pitch <= self.applied || row >= self.applied + height {
            row - (height - self.pitch).clamp(0., self.pitch * 2.) * 0.5
        } else if row < self.applied || height < self.pitch {
            row
        } else {
            row + self.pitch - height
        };
        Self::layout(
            None,
            offset.clamp(0., max),
            self.columns,
            self.pitch,
            max,
            len,
        )
    }
    fn layout(
        prev: Option<Self>,
        offset: f32,
        cols: usize,
        pitch: f32,
        max: f32,
        len: usize,
    ) -> Self {
        if let Some(old) = prev.filter(|v| v.applied == offset && v.first < len) {
            let next = if old.columns != cols || old.pitch != pitch {
                ((old.first / cols) as f32 + old.fraction) * pitch
            } else {
                offset
            };
            return Self {
                columns: cols,
                pitch,
                applied: next.clamp(0., max),
                ..old
            };
        }
        let applied = offset.clamp(0., max);
        let row = applied / pitch;
        Self {
            first: row as usize * cols,
            fraction: row.fract(),
            columns: cols,
            pitch,
            applied,
        }
    }
}
#[test]
fn arrivals_keep_file_position_and_search_uses_the_saved_name() {
    let root = std::env::temp_dir().join(format!("mori-file-anchor-{}", draft::id().unwrap()));
    fs::create_dir_all(&root).unwrap();
    let h = Hub::load(&root).unwrap();
    h.seed_inbox();
    let mut view = Browser::default();
    view.refresh(&h.snapshot().unwrap());
    assert!(view.labels.is_empty());
    view.scroll = 2.25 * 64.;
    view.position = Some(FilePosition::layout(None, view.scroll, 1, 64., 400., 6));
    view.reading = Some(3);
    h.seed_collision();
    let state = h.snapshot().unwrap();
    view.refresh(&state);
    assert_eq!(view.scroll, 3.25 * 64.);
    assert_eq!(state.jobs[view.visible[3]].id, format!("{:032x}", 3));
    view.search_for("报表　(2)".into());
    view.refresh(&state);
    assert_eq!(view.visible.len(), 1);
    let saved = &state.jobs[view.visible[0]];
    assert_eq!(saved.name, "季度报表.xlsx");
    assert_eq!(saved.filename(), "季度报表 (2).xlsx");
    view.search_for(String::new());
    view.refresh(&state);
    assert_eq!(view.scroll, 3.25 * 64.);
    assert_eq!(view.reading, Some(3));
    view.dirty();
    view.order = 3;
    view.refresh(&state);
    assert_eq!(view.visible.len(), 7);
    assert!(view.labels.is_empty() && view.scroll == 0.);
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn file_receipt_keeps_the_selected_copy_across_later_arrivals_and_preserves_matching_filters() {
    let root = std::env::temp_dir().join(format!("mori-receipt-jump-{}", draft::id().unwrap()));
    fs::create_dir_all(&root).unwrap();
    let hub = Hub::load(&root).unwrap();
    hub.seed_inbox();
    let arrive = |index: usize| {
        hub.commit(|rows| {
            rows[index].observed = Some(State::Incoming);
            Ok(())
        })
        .unwrap();
        hub.activity(None).unwrap().unwrap().state.ticket()
    };
    let earlier = arrive(2);
    let target = hub.activity_target(earlier, true).unwrap();
    let latest = arrive(0);
    assert_ne!(earlier, latest);
    assert!(hub.activity_target(earlier, true).is_none());
    let original = target.resolve(&hub).unwrap();
    assert_eq!(original.filename(), "项目说明.pdf");
    let mut view = Browser {
        files: true,
        kind: 3,
        order: 2,
        query: "说明  PDF".into(),
        search: true,
        ..Default::default()
    };
    view.reveal(target.key, &original);
    let selected = view.selected;
    view.release_surfaces();
    assert_eq!(view.selected, selected);
    assert_eq!((&*view.query, view.kind, view.order), ("说明  PDF", 3, 2));
    view.kind = 1;
    view.reveal(target.key, &original);
    assert_eq!((&*view.query, view.kind), ("说明  PDF", 0));
    view.kind = 3;
    view.query = "其他项目".into();
    view.reveal(target.key, &original);
    assert!(view.query.is_empty() && !view.search && view.kind == 3 && view.locate == Some(3));
    let top = FilePosition::layout(None, 62., 1, 60., 500., 12);
    assert_eq!(top.reveal(2, 155., 500., 12).applied, 62.);
    assert_eq!(top.reveal(1, 155., 500., 12).applied, 60.);
    assert_eq!(top.reveal(3, 155., 500., 12).applied, 85.);
    assert!(target.resolve(&Hub::load(&root).unwrap()).is_none());
    hub.commit(|rows| {
        rows[2].wire = draft::id().unwrap();
        Ok(())
    })
    .unwrap();
    assert!(target.resolve(&hub).is_none());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn file_tabs_remember_filters_and_position_without_carrying_an_old_click() {
    let mut v = Browser {
        files: true,
        scope: 1,
        kind: 3,
        order: 2,
        query: "合同".into(),
        search: true,
        scroll: 203.,
        ..Default::default()
    };
    v.select_file(18);
    v.tap = Some((18, 0., 0., std::time::Instant::now()));
    v.switch_scope(2);
    assert!(!v.search && v.query.is_empty() && v.selected.is_none() && !v.waiting_for_tap());
    v.query = "设计".into();
    v.scroll = 94.;
    v.switch_scope(1);
    assert!(v.search && v.selected.is_none() && !v.waiting_for_tap());
    assert_eq!((&*v.query, v.kind, v.order, v.scroll), ("合同", 3, 2, 203.));
    v.switch_scope(2);
    assert_eq!((&*v.query, v.scroll), ("设计", 94.));
}
#[test]
fn transfer_grid_round_trip_retains_the_file_and_partial_row() {
    let list = FilePosition::layout(None, 10.25 * 64., 1, 64., 2000., 40);
    let grid = FilePosition::layout(Some(list), list.applied, 4, 180., 2000., 40);
    assert_eq!(grid.applied, 2.25 * 180.);
    let narrow = FilePosition::layout(Some(grid), grid.applied, 3, 190., 2000., 40);
    assert_eq!(narrow.applied, 3.25 * 190.);
    let back = FilePosition::layout(Some(narrow), narrow.applied, 1, 64., 2000., 40);
    assert_eq!(back.applied, list.applied);
    let moved = FilePosition::layout(Some(narrow), 4. * 190., 3, 190., 2000., 40);
    assert_eq!(
        FilePosition::layout(Some(moved), moved.applied, 1, 64., 2000., 40).applied,
        12. * 64.
    );
}
#[derive(Default)]
struct FileTab {
    before_search: Option<(u128, FilePosition)>,
    query: String,
    search: bool,
    kind: i64,
    order: i64,
    scroll: f32,
    position: Option<FilePosition>,
    reading: Option<u128>,
}
#[derive(Default)]
pub struct Browser {
    other: FileTab,
    before_search: Option<(u128, FilePosition)>,
    feedback: Option<(u128, &'static str, std::time::Instant)>,
    pub album: bool,
    pub(in super::super) artwork: link::gallery::Artwork,
    pub files: bool,
    pub query: String,
    pub scroll: f32,
    pub(super) queue: super::queue::Queue,
    scope: u8,
    grid: bool,
    pub search: bool,
    previews: super::tiles::Cache<Job>,
    kind: i64,
    order: i64,
    revision: u64,
    locate: Option<u128>,
    highlight: Option<(u128, std::time::Instant)>,
    visible: Vec<usize>,
    labels: Vec<Vec<u16>>,
    labels_for: std::sync::Weak<Journal>,
    position: Option<FilePosition>,
    reading: Option<u128>,
    painted: Vec<(u128, u128, bool)>,
    missing: std::collections::HashSet<u128>,
    before_album: f32,
    align_previews: bool,
    selected: Option<u128>,
    // A single Office click must wait for a possible native double click.
    // Keep this in the phone-specific view, never in a global timer slot.
    tap: Option<(u128, f32, f32, std::time::Instant)>,
}
impl Browser {
    pub fn queue_open(&self) -> bool {
        self.queue.expanded || self.queue.detail.is_some()
    }
    pub fn expanded_queue(&self) -> bool {
        self.files && !self.album && self.queue.expanded
    }
    pub fn scroll_value(&mut self) -> &mut f32 {
        if self.expanded_queue() {
            &mut self.queue.scroll
        } else {
            &mut self.scroll
        }
    }
    pub fn sent(&self) -> bool {
        self.scope == 2
    }
    pub fn clear_images(&mut self) {
        self.clear_selection();
        self.missing.clear();
        self.release_surfaces();
    }
    pub fn release_surfaces(&mut self) {
        self.artwork = Default::default();
        self.previews = Default::default()
    }
    pub fn cancel_tap(&mut self) -> bool {
        self.tap.take().is_some()
    }
    pub fn clear_selection(&mut self) {
        self.selected = None;
        self.tap = None;
    }
    pub fn select_file(&mut self, id: u128) {
        if self.selected != Some(id) {
            self.cancel_tap();
        }
        self.selected = Some(id);
    }
    pub fn waiting_for_tap(&self) -> bool {
        self.tap.is_some()
    }
    pub(in super::super) fn set_receipt(&mut self, id: u128, text: &'static str) {
        self.feedback = Some((id, text, std::time::Instant::now()));
    }
    fn switch_scope(&mut self, scope: u8) {
        self.files = true;
        if self.sent() == (scope == 2) {
            return;
        }
        // Keep search and reading position separate for inbox and outbox.
        // The journal, thumbnails and selection never follow the saved tab.
        let old = std::mem::replace(
            &mut self.other,
            FileTab {
                before_search: self.before_search.take(),
                query: std::mem::take(&mut self.query),
                search: self.search,
                kind: self.kind,
                order: self.order,
                scroll: self.scroll,
                position: self.position,
                reading: self.reading,
            },
        );
        self.dirty();
        self.scope = scope;
        self.query = old.query;
        self.before_search = old.before_search;
        self.search = old.search;
        self.kind = old.kind;
        self.order = old.order;
        self.scroll = old.scroll;
        self.position = old.position;
        self.reading = old.reading;
        self.labels_for = Default::default();
        self.feedback = None;
        self.highlight = None;
        self.locate = None;
    }
    pub(in super::super) fn refine(&mut self) {
        let expanded = self.queue.expanded;
        self.dirty();
        self.queue.expanded = expanded;
    }
    pub(in super::super) fn search_for(&mut self, query: String) {
        // Retain only the first visible ID and its fractional position.
        // Refresh resolves that ID again if a file arrived during search.
        let saved = if self.query.trim().is_empty() && !query.trim().is_empty() && self.scroll > 0.
        {
            self.reading.zip(self.position)
        } else {
            self.before_search.take()
        };
        self.query = query;
        self.refine();
        if self.query.trim().is_empty() {
            if let Some((id, position)) = saved {
                self.scroll = position.applied;
                self.reading = Some(id);
                self.position = Some(position);
                self.labels_for = Default::default();
            }
        } else {
            self.before_search = saved;
        }
    }
    pub fn highlight_since(&self) -> Option<Instant> {
        self.highlight.map(|(_, at)| at)
    }
    fn reveal(&mut self, id: u128, job: &Job) {
        self.clear_selection();
        self.queue.close();
        self.highlight = None;
        if self.kind != 0 || !self.query.is_empty() {
            let label: Vec<_> = job.filename().to_lowercase().encode_utf16().collect();
            let mut reset = false;
            if self.kind != 0 && mori_workspace::files::classify(&label, true) as i64 != self.kind {
                self.kind = 0;
                reset = true;
            }
            let query = Self::query_words(&self.query);
            if !query.is_empty()
                && visible(
                    &[File {
                        label: &label,
                        bytes: job.size as i64,
                    }],
                    &query,
                    0,
                    0,
                )
                .is_none_or(|v| v.is_empty())
            {
                self.query.clear();
                self.search = false;
                reset = true;
            }
            if reset {
                self.dirty();
            }
        }
        self.locate = Some(id);
    }
    fn query_words(query: &str) -> Vec<u16> {
        query
            .to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .encode_utf16()
            .collect()
    }
    pub fn dirty(&mut self) {
        self.before_search = None;
        self.locate = None;
        self.highlight = None;
        self.clear_selection();
        self.queue.close();
        self.revision = 0;
        self.position = None;
        self.reading = None;
        self.painted.clear();
        self.missing.clear();
        self.scroll = 0.
    }
    fn refresh(&mut self, state: &Arc<Journal>) {
        let same = std::ptr::eq(self.labels_for.as_ptr(), Arc::as_ptr(state));
        if same && self.revision == state.version {
            return;
        }
        let names = self.kind != 0 || self.order == 2 || !self.query.trim().is_empty();
        if !names {
            // The default chronological view should not lowercase thousands
            // of names on every file completion or keep a second index alive.
            self.labels = Vec::new();
        } else if !same || self.labels.len() != state.jobs.len() {
            self.labels = state
                .jobs
                .iter()
                .map(|j| j.filename().to_lowercase().encode_utf16().collect())
                .collect();
        }
        self.labels_for = Arc::downgrade(state);
        let received = !self.sent();
        self.align_previews = state.jobs.iter().any(|j| {
            j.inbound == received
                && (documents::photo(j.filename()) || documents::video(j.filename()))
        });
        if !names && matches!(self.order, 0 | 1) {
            self.visible.clear();
            self.visible.extend(
                state
                    .jobs
                    .iter()
                    .enumerate()
                    .filter(|(_, j)| j.inbound == received)
                    .map(|(i, _)| i),
            );
            if self.order == 1 {
                self.visible.reverse();
            }
        } else {
            let rows: Vec<_> = state
                .jobs
                .iter()
                .enumerate()
                .map(|(i, j)| File {
                    label: self.labels.get(i).map_or(&[][..], Vec::as_slice),
                    bytes: j.size as i64,
                })
                .collect();
            self.visible = visible(
                &rows,
                &Self::query_words(&self.query),
                self.kind,
                self.order,
            )
            .unwrap_or_default();
            self.visible.retain(|&i| state.jobs[i].inbound == received);
        }
        // At the top new arrivals should appear immediately. Further down,
        // retain the first file, including the partially scrolled row.
        if !same && self.scroll > 0. {
            if let (Some(anchor), Some(p)) = (
                self.reading,
                self.position.as_mut().filter(|p| p.applied == self.scroll),
            ) {
                let key = format!("{anchor:032x}");
                if let Some(next) = self.visible.iter().position(|&i| state.jobs[i].id == key) {
                    if p.first != next {
                        p.first = next;
                        p.applied = ((next / p.columns) as f32 + p.fraction) * p.pitch;
                        self.scroll = p.applied;
                    }
                }
            }
        }
        if let Some(selected) = self.selected {
            let key = format!("{selected:032x}");
            let present = self
                .visible
                .iter()
                .map(|&i| &state.jobs[i])
                .find(|j| j.id == key);
            if present.is_none_or(|j| {
                self.painted
                    .iter()
                    .find(|r| r.0 == selected)
                    .is_some_and(|r| r.1 != j.attempt() || r.2 != j.available())
            }) {
                self.clear_selection();
            }
        }
        self.queue.refresh(
            state,
            &self.visible,
            self.scope == 2,
            self.kind != 0 || !self.query.trim().is_empty(),
        );
        self.revision = state.version;
    }
}
pub(in super::super) fn size(n: u64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    let (unit, label) = if n < 1 << 20 {
        (1 << 10, "KB")
    } else if n < 1 << 30 {
        (1 << 20, "MB")
    } else if n < 1 << 40 {
        (1 << 30, "GB")
    } else {
        (1 << 40, "TB")
    };
    let tenths = n / unit * 10 + (n % unit * 10 + unit / 2) / unit;
    if tenths % 10 == 0 {
        format!("{} {label}", tenths / 10)
    } else {
        format!("{}.{} {label}", tenths / 10, tenths % 10)
    }
}
#[test]
fn files_show_only_meaningful_decimals() {
    for (n, expected) in [
        (924, "924 B"),
        (204800, "200 KB"),
        (1536, "1.5 KB"),
        (1 << 30, "1 GB"),
    ] {
        assert_eq!(size(n), expected);
    }
}
fn transfer_time(date: draft::Day, today: draft::Day, hour: u16, minute: u16) -> String {
    if date == today {
        format!("{hour:02}:{minute:02}")
    } else if date == today.add(-1) {
        format!("昨天 {hour:02}:{minute:02}")
    } else if date.year == today.year {
        format!("{}/{} {hour:02}:{minute:02}", date.month, date.day)
    } else {
        format!("{}/{}/{}", date.year, date.month, date.day)
    }
}
#[test]
fn transfer_times_distinguish_revisions_and_local_day_boundaries() {
    let today = draft::Day::new(2027, 1, 2).unwrap();
    assert_eq!(transfer_time(today, today, 8, 4), "08:04");
    assert_eq!(transfer_time(today.add(-1), today, 23, 58), "昨天 23:58");
    assert_eq!(transfer_time(today.add(-2), today, 23, 58), "2026/12/31");
    assert_eq!(transfer_time(today, today.add(7), 8, 4), "1/2 08:04");
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum FileTarget {
    Pending,
    Preview,
    Office,
    External,
    Choose,
}
fn office(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ext)| {
        ["docx", "xlsx", "pptx"]
            .iter()
            .any(|s| ext.eq_ignore_ascii_case(s))
    })
}
impl App {
    // Use the displayed journal entry and re-resolve by ID on activation,
    // including after a timer. Never keep a pathname across a session change.
    fn file_target_kind(&self, id: u128) -> Option<FileTarget> {
        if !self.file_mode() || self.switching || self.panel.is_some() || self.busy {
            return None;
        }
        let hub = self.transfers.as_ref()?;
        let data = hub.snapshot().ok()?;
        let view = &self.file_view;
        if view.revision == 0 || view.album {
            return None;
        }
        let key = format!("{id:032x}");
        let j = if std::ptr::eq(view.labels_for.as_ptr(), Arc::as_ptr(&data))
            && data.version == view.revision
        {
            view.visible
                .iter()
                .filter_map(|&i| data.jobs.get(i))
                .find(|j| j.id == key)?
        } else {
            // The journal can advance between mouse-down and release or
            // before the Office single-click timer. Validate this row only.
            let j = data
                .jobs
                .iter()
                .find(|j| j.id == key && j.inbound != view.sent())?;
            if !view.painted.contains(&(id, j.attempt(), j.available())) {
                return None;
            }
            j
        };
        Some(if !j.available() {
            FileTarget::Pending
        } else if office(j.filename()) {
            FileTarget::Office
        } else if documents::previewable(j.filename()) || documents::video(j.filename()) {
            FileTarget::Preview
        } else if documents::viewable(j.filename()) {
            FileTarget::External
        } else {
            FileTarget::Choose
        })
    }
    pub fn transfer_click(&mut self, id: u128, x: f32, y: f32, limit: Duration) -> Option<Button> {
        let previous = self.file_view.tap.take();
        let target = self.file_target_kind(id)?;
        if target == FileTarget::Pending {
            return Some(Button::Details(id));
        }
        if target == FileTarget::Preview {
            return Some(Button::Preview(id));
        }
        if matches!(target, FileTarget::External | FileTarget::Choose) {
            return Some(Button::Open(id));
        }
        self.file_view.select_file(id);
        if previous.is_some_and(|(old, px, py, when)| {
            old == id && (x - px).abs().max((y - py).abs()) <= 5. && when.elapsed() <= limit
        }) {
            return Some(Button::Open(id));
        }
        self.file_view.tap = Some((id, x, y, std::time::Instant::now()));
        if self.preview.as_ref().and_then(|v| v.transfer()) != Some(id) {
            self.preview = None;
        }
        None
    }
    pub fn finish_transfer_click(&mut self) -> Option<Button> {
        let (id, _, _, _) = self.file_view.tap.take()?;
        (self.file_view.selected == Some(id)
            && self.controls.down.is_none()
            && self.file_target_kind(id) == Some(FileTarget::Office)
            && self.preview.as_ref().and_then(|v| v.transfer()) != Some(id))
        .then_some(Button::Preview(id))
    }
    pub fn transfer_enter(&self, id: u128) -> Option<Button> {
        Some(match self.file_target_kind(id)? {
            FileTarget::Preview => Button::Preview(id),
            FileTarget::Office | FileTarget::External | FileTarget::Choose => Button::Open(id),
            FileTarget::Pending => Button::Details(id),
        })
    }
    pub fn file_mode(&self) -> bool {
        self.route.page == Page::Files && self.file_view.files
    }
    pub fn close_gallery(&mut self) {
        if self.file_view.album {
            if let Some(mut g) = self.peer.as_ref().and_then(|s| s.gallery()) {
                g.close()
            }
            self.file_view.artwork = Default::default();
            self.file_view.album = false;
            self.file_view.files = true;
            self.file_view.scroll = self.file_view.before_album;
        }
    }
    pub fn show_transfer(&mut self, target: activity::Destination) -> bool {
        if self.route.page != Page::Files || self.switching {
            return false;
        }
        let Some(job) = self.transfers.as_ref().and_then(|hub| target.resolve(hub)) else {
            return false;
        };
        self.preview = None;
        self.file_action(Button::Scope(if target.inbound { 1 } else { 2 }));
        self.file_view.reveal(target.key, &job);
        if target.preview {
            self.file_action(Button::Preview(target.key));
        }
        true
    }
    pub fn board_change(&mut self) {
        if let Some(board) = &self.transfers {
            if let Ok(mut alert) = board.alert.try_lock() {
                if let Some(e) = alert.take() {
                    self.error = Some(e)
                }
            }
        }
    }
    // Offline queuing is useful for the selected, authorized phone only.
    // Never let a drop implicitly choose a phone or resume paused sync.
    pub(in super::super) fn has_file_recipient(&self) -> bool {
        self.loaded && !self.switching && self.link_allowed && self.paired
    }
    fn choose_file_recipient(&mut self) {
        if self.book.current.is_empty()
            && !self.paired
            && (self.book.count() > 0 || self.book.home_paired)
        {
            self.device_menu();
        } else if !self.paired {
            self.authorize_connection();
        } else {
            self.error = Some("同步已暂停，恢复后再发送。");
        }
    }
    pub fn queue_files(&mut self, paths: Vec<PathBuf>) {
        if self.switching || !self.loaded || self.route.page != Page::Files {
            return;
        }
        if !self.has_file_recipient() {
            self.choose_file_recipient();
            return;
        }
        self.close_gallery();
        if let Some(h) = self.transfers.as_ref() {
            self.error = h.enqueue(paths).err();
            if self.error.is_none() {
                let view = &mut self.file_view;
                view.switch_scope(2);
                view.kind = 0;
                view.order = 0;
                view.query.clear();
                view.search = false;
                view.dirty();
            }
        }
    }
    pub(in super::super) fn transfer_sequence(&self, video: bool) -> Vec<u128> {
        let Some(hub) = self.transfers.as_ref() else {
            return vec![];
        };
        let Ok(data) = hub.snapshot() else {
            return vec![];
        };
        let items = if self.file_view.revision == data.version {
            self.file_view.visible.clone()
        } else {
            let mut current = Browser {
                scope: self.file_view.scope,
                order: self.file_view.order,
                kind: self.file_view.kind,
                query: self.file_view.query.clone(),
                ..Default::default()
            };
            current.refresh(&data);
            current.visible
        };
        items
            .into_iter()
            .filter_map(|i| {
                let j = data.jobs.get(i)?;
                let media = if video {
                    documents::video(j.filename())
                } else {
                    documents::photo(j.filename())
                };
                if media && j.available() {
                    u128::from_str_radix(&j.id, 16).ok()
                } else {
                    None
                }
            })
            .collect()
    }
    pub fn file_path(&self, key: u128) -> Option<PathBuf> {
        let hub = self.transfers.as_ref()?;
        let data = hub.snapshot().ok()?;
        let id = format!("{key:032x}");
        let row = data.jobs.iter().find(|j| j.id == id && j.available())?;
        let job = row.clone();
        drop(data);
        job.verify_folder().ok()?;
        Some(hub.path(&job))
    }
    // Check only on a user's action, never poll a removable inbox from
    // the paint loop. An unavailable volume is not evidence of a missing file.
    fn missing_inbox(&mut self, hub: &Hub, id: u128, job: &Job) -> bool {
        let missing = job.inbound
            && job.state == State::Received
            && job.verify_folder().is_ok()
            && fs::symlink_metadata(hub.path(job))
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            && job.inbox(&hub.root).is_dir();
        if missing {
            self.file_view.missing.insert(id);
            self.file_view.clear_selection();
        } else {
            self.file_view.missing.remove(&id);
        }
        missing
    }
    fn confirm_transfer_record(
        &mut self,
        id: String,
        wire: String,
        name: String,
        staged: bool,
        missing: bool,
    ) {
        let Some(hub) = self.transfers.as_ref().map(Arc::downgrade) else {
            return;
        };
        let mut confirm = Panel::confirm("删除传输记录？", "删除记录", move |a| {
            if a.switching
                || !a
                    .transfers
                    .as_ref()
                    .is_some_and(|h| Arc::as_ptr(h) == hub.as_ptr())
            {
                a.error = Some(queue::CHANGED);
                return;
            }
            a.request(Command::Transfer(Edit::Forget(id, wire)))
        });
        confirm.description = Some(if missing {
            format!("接收位置找不到「{name}」。只清理这条记录，不删除其他位置的文件。")
        } else if staged {
            format!("清理「{name}」的发送暂存副本，保留原件和收纳盒中的文件。")
        } else {
            format!("仅删除「{name}」的记录，保留原文件。")
        });
        self.panel = Some(confirm);
    }
    pub fn file_action(&mut self, action: Button) {
        let Some(hub) = self.transfers.clone() else {
            return;
        };
        self.error = None;
        if matches!(
            action,
            Button::Pick | Button::Retry(..) | Button::RetryVisible(_)
        ) && !self.has_file_recipient()
        {
            if self.loaded && !self.busy && !self.switching {
                self.choose_file_recipient();
            }
            return;
        }
        if self.file_view.files
            && !self.file_view.album
            && matches!(action,Button::Scope(n) if (n==2)==self.file_view.sent())
        {
            return;
        }
        if matches!(
            action,
            Button::Scope(_)
                | Button::Queue
                | Button::Details(_)
                | Button::ClearFinished(_)
                | Button::Clear
                | Button::ClearType
                | Button::Album(_)
                | Button::Page(_)
                | Button::Search
                | Button::Grid
                | Button::Options
                | Button::Pick
        ) {
            if !matches!(action, Button::Album(link::gallery::Pick::Step(_))) {
                self.preview = None;
            }
        }
        match action {
            Button::Queue => {
                let next = !self.file_view.queue.expanded;
                self.file_view.clear_selection();
                self.file_view.queue.close();
                self.file_view.queue.expanded = next;
            }
            Button::Details(id) => self.file_view.queue.toggle_detail(id),
            Button::CloseQueue => self.file_view.queue.close(),
            Button::RetryVisible(version) | Button::ClearFinished(version) => {
                if self.busy || self.switching || !self.file_view.sent() {
                    return;
                }
                let retry = matches!(action, Button::RetryVisible(_));
                let Ok(data) = hub.snapshot() else {
                    self.error = Some(queue::CHANGED);
                    return;
                };
                if data.version != version || self.file_view.revision != version {
                    self.error = Some(queue::CHANGED);
                    return;
                }
                let rows = self
                    .file_view
                    .visible
                    .iter()
                    .filter_map(|&i| data.jobs.get(i))
                    .filter(|j| if retry { j.can_retry() } else { j.finished() })
                    .map(|j| (j.id.clone(), j.wire.clone()))
                    .collect::<Vec<_>>();
                drop(data);
                if rows.is_empty() {
                    return;
                }
                if retry {
                    self.request(Command::Transfer(Edit::RetryVisible(rows)));
                } else {
                    let count = rows.len();
                    let owner = self.book.current.clone();
                    let mut panel = Panel::confirm(
                        if self.file_view.kind != 0 || !self.file_view.query.trim().is_empty() {
                            format!("清理筛选出的 {count} 条发送记录？")
                        } else {
                            format!("清理这 {count} 条发送记录？")
                        },
                        "清理记录",
                        move |app| {
                            if app.route.page == Page::Files
                                && app.book.current == owner
                                && !app.switching
                                && app.transfers.as_ref().is_some_and(|h| Arc::ptr_eq(&hub, h))
                            {
                                app.request(Command::Transfer(Edit::ClearFinished(rows)))
                            }
                        },
                    );
                    panel.description=Some("只清理已送达或已取消的记录和暂存副本。\n保留原文件、收纳盒中的文件和手机已保存的文件。".into());
                    self.panel = Some(panel)
                }
            }
            Button::Album(link::gallery::Pick::OpenOriginal) => {
                if let Some(path) = self
                    .peer
                    .as_ref()
                    .and_then(|s| s.gallery()?.original_path())
                {
                    self.intent = Some(Intent::File(path, false))
                }
            }
            Button::Album(link::gallery::Pick::Show)
                if !self.peer.as_ref().is_some_and(|v| v.connected()) =>
            {
                if self.peer.is_some() {
                    self.view_connection();
                } else {
                    self.activate(Action::Connect)
                }
            }
            Button::Album(pick) => {
                let Some(mut g) = self.peer.as_ref().and_then(|s| s.gallery()) else {
                    return;
                };
                if !self.file_view.album {
                    self.file_view.before_album = self.file_view.scroll;
                    self.file_view.scroll = 0.;
                    self.file_view.clear_images();
                }
                self.file_view.files = false;
                self.file_view.album = true;
                let epoch = g.epoch();
                g.select(pick);
                if epoch != g.epoch() {
                    self.file_view.scroll = 0.;
                }
                drop(g);
                self.sync_gallery_viewer();
            }
            Button::Grid => {
                self.file_view.grid = !self.file_view.grid;
            }
            Button::Search => {
                self.file_view.search = !self.file_view.search && self.file_view.query.is_empty();
                if !self.file_view.search && !self.file_view.query.is_empty() {
                    self.file_view.search_for(String::new());
                }
            }
            Button::Page(false) if self.peer.is_some() => self.view_connection(),
            Button::Page(files) => {
                self.close_gallery();
                self.file_view.files = files;
                if !files {
                    self.file_view.clear_images()
                }
            }
            Button::Clear => {
                // The query may have originated in the wide layout. Keep
                // the field editable after resizing to the compact layout.
                self.file_view.search = true;
                self.file_view.search_for(String::new());
            }
            Button::ClearType => {
                self.file_view.kind = 0;
                self.file_view.refine()
            }
            Button::Pick => {
                let recipient = hub.recipient();
                self.pick(true, move |a, paths| {
                    if recipient.matches(a) {
                        a.queue_files(paths);
                    } else {
                        a.error = Some("接收设备已变化，文件未发送。");
                    }
                })
            }
            Button::Scope(scope) => {
                if self.file_view.album && self.file_view.sent() == (scope == 2) {
                    self.close_gallery();
                    return;
                }
                self.close_gallery();
                self.file_view.switch_scope(scope);
            }
            Button::Inbox => self.request(Command::FileAction(Operation::Inbox)),
            Button::Options => {
                let mut p = Panel::new("筛选和排序");
                for (i, title) in FILE_TYPES.iter().enumerate() {
                    p.add(
                        format!(
                            "{}{}",
                            if self.file_view.kind == i as i64 {
                                "✓  "
                            } else {
                                ""
                            },
                            title
                        ),
                        move |a, _| {
                            if a.file_view.kind != i as i64 {
                                a.file_view.kind = i as i64;
                                a.file_view.refine();
                            }
                        },
                    )
                }
                for (i, title) in ["最近优先", "最早优先", "按名称", "占用从大到小"]
                    .iter()
                    .enumerate()
                {
                    p.add(
                        format!(
                            "{}{}",
                            if self.file_view.order == i as i64 {
                                "✓  "
                            } else {
                                ""
                            },
                            title
                        ),
                        move |a, _| {
                            if a.file_view.order != i as i64 {
                                a.file_view.order = i as i64;
                                a.file_view.refine();
                            }
                        },
                    )
                }
                self.panel = Some(p)
            }
            Button::Retry(n, w) => self.request(Command::Transfer(Edit::Retry(
                format!("{n:032x}"),
                format!("{w:032x}"),
            ))),
            Button::Cancel(n, w) => self.request(Command::Transfer(Edit::Cancel(
                format!("{n:032x}"),
                format!("{w:032x}"),
            ))),
            Button::Forget(n, attempt) => {
                let Ok(data) = hub.snapshot() else { return };
                let key = format!("{n:032x}");
                let Some(job) = data.jobs.iter().find(|j| {
                    j.id == key && j.attempt() == attempt && j.inbound != self.file_view.sent()
                }) else {
                    self.error = Some(queue::CHANGED);
                    return;
                };
                let missing = self.missing_inbox(&hub, n, job);
                if !missing
                    && (job.available() || !matches!(job.state, State::Cancelled | State::Failed))
                {
                    self.error = Some(queue::CHANGED);
                    return;
                }
                self.confirm_transfer_record(
                    key,
                    job.wire.clone(),
                    job.filename().into(),
                    false,
                    missing,
                );
            }
            Button::Open(n) => {
                if !matches!(
                    self.file_target_kind(n),
                    Some(FileTarget::Choose | FileTarget::External | FileTarget::Office)
                ) {
                    return;
                }
                let Ok(data) = hub.snapshot() else { return };
                let key = format!("{n:032x}");
                let Some(job) = data.jobs.iter().find(|j| j.id == key && j.available()) else {
                    return;
                };
                if self.missing_inbox(&hub, n, job) {
                    self.error = Some("在接收位置找不到此文件。");
                    return;
                }
                if job.verify_folder().is_ok() {
                    let path = hub.path(job);
                    let reveal = !path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .is_some_and(documents::viewable);
                    self.intent = Some(Intent::File(path, reveal));
                } else {
                    self.error = Some("文件已变化，请刷新后重试。");
                }
            }
            Button::Row(n) | Button::Preview(n) | Button::Menu(n) | Button::Context(n) => {
                let context = matches!(action, Button::Context(_));
                let id = format!("{n:032x}");
                let Some(job) = hub
                    .snapshot()
                    .ok()
                    .and_then(|v| v.jobs.iter().find(|v| v.id == id).cloned())
                else {
                    return;
                };
                if !job.available()
                    && (matches!(action, Button::Row(_) | Button::Preview(_))
                        || job.state == State::Incoming && !job.cancellable())
                {
                    self.file_action(Button::Details(n));
                    return;
                }
                if self.missing_inbox(&hub, n, &job) {
                    if matches!(action, Button::Context(_) | Button::Menu(_)) {
                        self.confirm_transfer_record(
                            id,
                            job.wire.clone(),
                            job.filename().into(),
                            false,
                            true,
                        );
                    } else {
                        self.error = Some("在接收位置找不到此文件。");
                    }
                    return;
                }
                let mut menu = Panel::new(job.filename());
                if !job.inbound && job.available() && self.file_view.grid {
                    menu.add("传输详情", move |a, _| {
                        a.file_action(Button::Details(n))
                    });
                }
                if job.available() {
                    if (documents::previewable(job.filename()) || documents::video(job.filename()))
                        && matches!(action, Button::Row(_) | Button::Preview(_))
                    {
                        match hub.preview_request(&id) {
                            Ok(request) => self.inspect_request(request),
                            Err(e) => self.error = Some(e),
                        }
                        return;
                    }
                    let key = id.clone();
                    let label = job.filename().to_owned();
                    let owner = Arc::downgrade(&hub);
                    menu.add("另存为", move |a, _| {
                        a.save_copy(label, move |a, dest| {
                            if a.switching
                                || !a
                                    .transfers
                                    .as_ref()
                                    .is_some_and(|h| Arc::as_ptr(h) == owner.as_ptr())
                            {
                                a.error = Some(queue::CHANGED);
                                return;
                            }
                            a.request(Command::FileAction(Operation::Save(key, dest)))
                        })
                    });
                }
                if self.has_file_recipient()
                    && !job.inbound
                    && (context || self.file_view.grid || job.state == State::Delivered)
                    && matches!(
                        job.state,
                        State::Cancelled | State::Failed | State::Delivered
                    )
                    && !job.hash.is_empty()
                {
                    let retry = Button::Retry(n, job.attempt());
                    menu.add(
                        if job.state == State::Delivered {
                            "再次发送"
                        } else {
                            "重新发送"
                        },
                        move |a, _| a.file_action(retry),
                    )
                }
                if matches!(
                    job.state,
                    State::Received | State::Delivered | State::Failed | State::Cancelled
                ) {
                    let wire = job.wire.clone();
                    let name = job.filename().to_owned();
                    if job.available() && job.inbound {
                        menu.add("删除", move |a, _| {
                            let mut confirm = Panel::confirm(
                                "删除电脑上的文件？",
                                "移到回收站",
                                move |a| a.request(Command::FileAction(Operation::Recycle(id))),
                            );
                            confirm.description = Some(format!(
                                "「{name}」将移到回收站，同时删除接收记录。手机上的文件保留。"
                            ));
                            a.panel = Some(confirm);
                        });
                    } else {
                        let staged = !job.inbound && job.available();
                        menu.add("删除记录", move |a, _| {
                            a.confirm_transfer_record(id, wire, name, staged, false)
                        });
                    }
                } else if job.state == State::Interrupted
                    || job.cancellable() && (context || self.file_view.grid || !job.available())
                {
                    let wire = job.wire.clone();
                    menu.add("取消传输", move |a, _| {
                        a.request(Command::Transfer(Edit::Cancel(id, wire)))
                    })
                }
                self.panel = Some(menu)
            }
        }
    }
    pub fn draw_files(&mut self, ui: &mut Ui, b: R, wide: bool) {
        let Some(hub) = &self.transfers else { return };
        let p = ui.p;
        let a = Action::Files;
        let can_send = self.has_file_recipient();
        let choose = !self.paired
            && self.book.current.is_empty()
            && (self.book.count() > 0 || self.book.home_paired);
        let connected = self.peer.as_ref().is_some_and(|s| s.connected());
        let view = &mut self.file_view;
        let Ok(data) = hub.snapshot() else {
            return;
        };
        view.refresh(&data);
        view.painted.clear();
        let right = b.x + b.w;
        let top = b.y;
        let short = b.h < 258.;
        let title_h: f32 = if short {
            32.
        } else if wide {
            42.
        } else {
            39.
        };
        let sent = view.sent();
        let narrow = b.w < 450.;
        let primary = if can_send {
            Some((a(Button::Pick), "发送文件", "material:file_upload_outlined"))
        } else if choose {
            // The identity control already says “选择手机”.
            None
        } else if self.paired {
            Some((Action::Connect, "恢复同步", "material:sync_rounded"))
        } else {
            Some((Action::Connect, "连接手机", "material:smartphone_rounded"))
        };
        let mut x = right;
        if let Some((action, caption, icon)) = primary {
            let compact = !wide && narrow && (can_send || b.w < 332.);
            let width = if compact {
                42.
            } else {
                (ui.c.measure(caption, 14., 600).ceil() + 49.)
                    .max(108.)
                    .min((b.w - 216.).max(108.))
            };
            x -= width;
            let send_h = title_h.min(36.);
            let send = r(x, top + (title_h - send_h) * 0.5, width, send_h);
            if compact {
                ui.c.round(send, 8., p.accent);
                ui.mark(send, action, icon, 18., 0xffffff);
            } else {
                ui.primary(send, action, caption, icon, !self.busy && self.loaded)
            }
        }
        if !sent {
            x -= 38.;
            ui.mark(
                r(x, top + (title_h - 34.) * 0.5, 34., 34.),
                a(Button::Inbox),
                "material:folder_open_outlined",
                18.,
                p.muted,
            );
        } else if !view.queue.expanded {
            for (show, button, icon, tint) in [
                (
                    view.queue.finished > 0,
                    Button::ClearFinished(data.version),
                    "material:delete_outline_rounded",
                    p.muted,
                ),
                (
                    can_send && view.queue.retryable > 1,
                    Button::RetryVisible(data.version),
                    "refresh",
                    p.danger,
                ),
            ] {
                if show && (wide || x - b.x >= 214.) && !self.busy {
                    x -= 36.;
                    ui.mark(r(x, top, 34., title_h), a(button), icon, 17., tint)
                }
            }
        }
        let mut y = top
            + title_h
            + if wide {
                14.
            } else if short {
                5.
            } else {
                11.
            };
        let field = wide || view.search || !view.query.is_empty() || view.kind != 0;
        if wide {
            ui.heading(
                r(b.x, top, (x - b.x - 8.).max(90.), title_h),
                "文件传输",
                (!view.queue.expanded).then(|| format!("{} 项", view.visible.len())),
            );
        } else {
            let w = (x - b.x - 67.).clamp(105., 218.);
            let tab = r(b.x, top, w, title_h);
            let names = if w < 184. {
                ["收到", "发出"]
            } else {
                ["收到的文件", "发送记录"]
            };
            ui.segmented(
                tab,
                3.,
                [
                    (a(Button::Scope(1)), names[0]),
                    (a(Button::Scope(2)), names[1]),
                ],
                usize::from(sent),
                true,
            );
            x -= 33.;
            if !field {
                ui.mark(
                    r(x, top, 32., title_h),
                    a(Button::Search),
                    "search",
                    16.,
                    p.muted,
                );
            }
        }
        let fh = if short { 33. } else { 38. };
        let square = if wide {
            r(right - 38., y, 38., fh)
        } else {
            r(x - 33., top, 32., title_h)
        };
        if !view.queue.expanded {
            grid_icon(ui, square, a(Button::Grid), view.grid);
        }
        if field {
            let tune = if wide {
                let edge = if view.queue.expanded { right } else { square.x };
                r(edge - 37., y, 37., fh)
            } else {
                r(x, top, 32., title_h)
            };
            ui.mark(
                tune,
                a(Button::Options),
                "material:tune_rounded",
                18.,
                if view.kind != 0 || view.order != 0 {
                    p.action
                } else {
                    p.muted
                },
            );
            let mut end = if wide { tune.x - 6. } else { right };
            // A narrowed list must say why files are missing. The chip
            // clears only the type and leaves the query and sorting intact.
            if let Some(&kind) = FILE_TYPES
                .get(view.kind as usize)
                .filter(|_| view.kind != 0)
            {
                let width =
                    (ui.c.measure(kind, 13., 500).ceil() + 39.).min((end - b.x - 115.).max(48.));
                let chip = r(end - width, y, width, fh);
                ui.c.round(chip, 10., p.selected);
                ui.hit(a(Button::ClearType), chip, 10.);
                ui.c.text(
                    r(chip.x + 10., y, width - 33., fh),
                    kind,
                    13.,
                    500,
                    p.action,
                );
                ui.c.icon("close", end - 14., chip.mid().1, 13., Some(p.action));
                end = chip.x - 7.;
            }
            let clear = if !view.query.is_empty() {
                Some(a(Button::Clear))
            } else if !wide && view.search && view.kind == 0 {
                Some(a(Button::Search))
            } else {
                None
            };
            ui.search(
                r(b.x, y, end - b.x, fh),
                "搜索文件名",
                self.edit_focused,
                clear,
                None,
            );
            y += fh + if short { 4. } else { 12. };
        }
        y += view.queue.draw(
            ui,
            r(b.x, y, b.w, b.y + b.h - y),
            &data,
            !self.busy,
            can_send,
            connected,
        );
        if view.queue.expanded {
            return;
        }
        let mut list = r(b.x, y, b.w, (b.y + b.h - y).max(1.));
        let selected = self.preview.as_ref().and_then(|v| v.transfer());
        if let Some(panel) = self.preview.as_mut().filter(|_| selected.is_some()) {
            if list.w >= 622. && list.h > 151. {
                let width = (list.w * 0.415).min(498.);
                panel.draw(ui, r(list.x + list.w - width, list.y, width, list.h));
                list.w -= width + 11.;
            } else {
                panel.draw(ui, list);
                view.clear_images();
                return;
            }
        }
        let scale = ui.c.text_scale();
        let narrow = list.w < 390. * scale.min(1.5);
        let preview_column = view.align_previews && list.w >= 450.;
        if view.visible.is_empty() {
            view.position = None;
            view.scroll = 0.;
            let empty = if hub.preparing.load(Ordering::Acquire) {
                "正在准备文件…"
            } else if !view.query.is_empty() || view.kind != 0 {
                "没有匹配的文件"
            } else if connected && sent {
                "拖入文件发送到手机"
            } else if connected {
                "从手机发送的文件会显示在这里"
            } else if can_send && sent {
                "拖入文件，手机连接后自动发送"
            } else if can_send {
                "暂无收到的文件"
            } else if self.paired {
                "同步已暂停"
            } else if sent {
                "暂无发送记录"
            } else {
                "连接手机后即可收发文件"
            };
            ui.c.center(list, empty, 14., 500, p.muted);
            view.clear_images();
            return;
        }
        let cols = if view.grid {
            ((list.w + 12.) / (166. * scale.sqrt()))
                .floor()
                .clamp(1., 8.) as usize
        } else {
            1
        };
        let pitch = if view.grid {
            (list.w + 12.) / cols as f32
        } else {
            list.w
        };
        let extra_text = (20. * scale).round() + (18. * scale).round() - 38.;
        let line = if view.grid {
            (pitch * 0.62).clamp(84., 142.) + 76. + extra_text
        } else {
            (if short { 53. } else { 63. }) + extra_text
        };
        let max = (view.visible.len().div_ceil(cols) as f32 * line - list.h).max(0.);
        let reveal = view.locate.take().and_then(|id| {
            let label = format!("{id:032x}");
            view.visible
                .iter()
                .position(|&i| data.jobs[i].id == label)
                .map(|n| {
                    view.highlight = Some((id, std::time::Instant::now()));
                    n
                })
        });
        if view
            .highlight
            .is_some_and(|(_, when)| when.elapsed() > Duration::from_secs(2))
        {
            view.highlight = None;
        }
        let position = FilePosition::layout(
            view.position,
            view.scroll,
            cols,
            line,
            max,
            view.visible.len(),
        );
        let position = if let Some(n) = reveal {
            position.reveal(n, list.h, max, view.visible.len())
        } else {
            position
        };
        view.scroll = position.applied;
        view.reading = view
            .visible
            .get(position.first)
            .and_then(|&i| u128::from_str_radix(&data.jobs[i].id, 16).ok());
        view.position = Some(position);
        ui.inputs.max_scroll = max;
        let mut images = Vec::new();
        let receipt = view
            .feedback
            .filter(|(_, _, at)| at.elapsed() < Duration::from_secs(2));
        ui.c.clip(list);
        for (n, &i) in view
            .visible
            .iter()
            .enumerate()
            .skip((view.scroll / line) as usize * cols)
        {
            let y = list.y + (n / cols) as f32 * line - view.scroll;
            if y >= list.y + list.h {
                break;
            }
            let j = &data.jobs[i];
            let Ok(id) = u128::from_str_radix(&j.id, 16) else {
                continue;
            };
            let y = if !view.grid {
                ui.inputs
                    .placements
                    .y(("transfer", id), view.visible.len(), view.scroll, y)
            } else {
                y
            };
            let x = list.x + (n % cols) as f32 * pitch;
            let w = if view.grid { pitch - 12. } else { list.w - 2. };
            let top = y.max(list.y);
            let h = (y + line - if view.grid { 9. } else { 0. }).min(list.y + list.h) - top;
            if h <= 0. {
                continue;
            }
            let picked = selected == Some(id)
                || view.selected == Some(id)
                || view.highlight.is_some_and(|(key, _)| key == id);
            let region = if view.grid {
                r(x, top, w, h)
            } else {
                r(x, y + 3., list.w, line - 7.)
            };
            let bounds = r(
                region.x,
                region.y.max(list.y),
                region.w,
                ((region.y + region.h).min(list.y + list.h) - region.y.max(list.y)).max(0.),
            );
            if picked {
                ui.c.round_a(region, 9., p.selected, if p.dark { 0.82 } else { 0.65 });
            }
            if bounds.h > 0. {
                view.painted.push((id, j.attempt(), j.available()));
                ui.hit(a(Button::Row(id)), bounds, 9.);
            }
            let missing = view.missing.contains(&id);
            let photo = documents::photo(j.filename()) || documents::video(j.filename());
            let pdf = j
                .filename()
                .rsplit_once('.')
                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("pdf"));
            let thumb = if preview_column && photo { 46. } else { 34. };
            let art = if view.grid {
                r(x + 4., y + 3., w - 8., line - 68. - extra_text)
            } else {
                r(
                    x + 14.5,
                    y + (line - 1. - thumb) * 0.5,
                    if preview_column { 72. } else { 34. },
                    thumb,
                )
            };
            if view.grid {
                ui.c.round_a(art, 10., p.soft, if picked { 0.55 } else { 0.76 });
            }
            if view.grid || list.w >= 260. {
                let rendered = if !missing && j.available() && (photo || pdf) {
                    images.push((id, j));
                    view.previews.draw_rounded(id, ui.c, art, 8., false) == Some(true)
                } else {
                    false
                };
                let video = !missing && j.available() && documents::video(j.filename());
                if !rendered && !video {
                    ui.c.file_mark(
                        j.filename(),
                        art.mid().0,
                        art.mid().1,
                        if view.grid { 58. } else { 34. },
                    );
                }
                if video {
                    let (cx, cy) = art.mid();
                    let radius = if view.grid { 14. } else { 8. };
                    ui.c.round_a(
                        r(cx - radius, cy - radius, radius * 2., radius * 2.),
                        radius,
                        0x0b0c10,
                        0.60,
                    );
                    ui.c.material("play_arrow_rounded", cx, cy, radius * 1.5, 0xffffff);
                }
            }
            let cy = if view.grid {
                y + line - 50. - extra_text * 0.5
            } else {
                y + (line - 1.) * 0.5
            };
            let text = if view.grid {
                x + 5.
            } else {
                if list.w < 260. {
                    x + 12.5
                } else {
                    art.x + art.w + 10.
                }
            };
            let edge = x + w - 4.;
            let stamp = draft::local_time(j.at.max(0) as u64)
                .and_then(|d| {
                    let day = draft::Day::new(d.wYear.into(), d.wMonth.into(), d.wDay.into())?;
                    Some(transfer_time(day, self.today, d.wHour, d.wMinute))
                })
                .unwrap_or_default();
            let dated = !missing
                && j.inbound
                && j.state == State::Received
                && !j.camera
                && !stamp.is_empty();
            let status = if missing {
                "文件未找到".into()
            } else if dated {
                stamp.clone()
            } else {
                j.visible_status(connected, can_send)
            };
            let color = if missing || dated || !connected && j.active_network() {
                p.muted
            } else {
                j.color(p)
            };
            let operation = if can_send
                && j.available()
                && !j.inbound
                && matches!(j.state, State::Failed | State::Cancelled)
            {
                Some((Button::Retry(id, j.attempt()), "refresh"))
            } else if j.cancellable() {
                Some((Button::Cancel(id, j.attempt()), "close"))
            } else {
                None
            };
            // Without a file the row itself shows progress or recovery.
            // Its single action needs no "more" menu or duplicate status link.
            let primary = if j.available() && !missing {
                Some((Button::Menu(id), "more"))
            } else if missing || matches!(j.state, State::Cancelled | State::Failed) {
                Some((
                    Button::Forget(id, j.attempt()),
                    "material:delete_outline_rounded",
                ))
            } else if j.cancellable() || j.state == State::Interrupted {
                Some((Button::Cancel(id, j.attempt()), "close"))
            } else {
                None
            };
            let operation = operation.filter(|_| !view.grid && j.available());
            let controls =
                34. * (usize::from(primary.is_some()) + usize::from(operation.is_some())) as f32;
            let details = sent && j.available();
            let sw = if view.grid || narrow {
                0.
            } else if sent {
                (ui.c.measure(&status, 12., 400).ceil() + 28.).min(118. * scale)
            } else {
                92. * scale
            };
            let width = (edge - text - controls - sw - 2.).max(1.);
            ui.c.file_name(
                r(
                    text,
                    cy - if view.grid { 9. } else { 20.5 } - extra_text * 0.5,
                    width,
                    (20. * scale).round(),
                ),
                j.filename(),
                15.,
                if picked { 600 } else { 500 },
                p.ink,
            );
            let info_width = if view.grid { edge - text } else { width };
            let info_size = if view.grid { 12. } else { 13. };
            let current = receipt
                .filter(|(row, _, _)| *row == id)
                .map(|(_, label, _)| label);
            let secondary = if let Some(label) = current {
                label.to_owned()
            } else {
                let size = size(j.size);
                let extra = if view.grid || narrow {
                    if dated || stamp.is_empty() {
                        format!("{status} · {size}")
                    } else {
                        format!("{status} · {stamp} · {size}")
                    }
                } else if !dated && !stamp.is_empty() {
                    format!("{size} · {stamp}")
                } else {
                    size.clone()
                };
                if ui.c.measure(&extra, info_size, 400) <= info_width {
                    extra
                } else if !view.grid && !narrow {
                    size
                } else if !dated && !stamp.is_empty() {
                    let timed = format!("{status} · {stamp}");
                    if ui.c.measure(&timed, info_size, 400) <= info_width {
                        timed
                    } else {
                        status.clone()
                    }
                } else {
                    status.clone()
                }
            };
            ui.c.text(
                r(
                    text,
                    cy + if view.grid { 15. } else { 1.5 },
                    info_width,
                    (if view.grid { 20. } else { 18. }) * scale,
                ),
                &secondary,
                info_size,
                400,
                if current.is_some() {
                    p.action
                } else if narrow || view.grid && !dated {
                    color
                } else {
                    p.supporting()
                },
            );
            if sw > 0. {
                if details {
                    let b = r(edge - controls - sw, cy - 14., sw, 28.);
                    let top = b.y.max(list.y);
                    let bottom = (b.y + b.h).min(list.y + list.h);
                    if bottom > top {
                        ui.hit(a(Button::Details(id)), r(b.x, top, sw, bottom - top), 7.)
                    }
                    ui.c.material(
                        "chevron_right_rounded",
                        edge - controls - 12.,
                        cy,
                        16.,
                        p.muted,
                    )
                }
                ui.c.text(
                    r(
                        edge - controls - sw - if sent { 0. } else { 2. },
                        cy - 12. * scale,
                        if details { (sw - 23.).max(1.) } else { sw },
                        24. * scale,
                    ),
                    &status,
                    if sent { 12. } else { 13. },
                    400,
                    color,
                )
            }
            let mark = |ui: &mut Ui, rect: R, action, key| {
                let y = rect.y.max(list.y);
                let h = (rect.y + rect.h).min(list.y + list.h) - y;
                if h > 10. {
                    ui.hit(a(action), r(rect.x, y, rect.w, h), 7.)
                }
                ui.c.icon(key, rect.mid().0, rect.mid().1, 17., Some(p.muted))
            };
            if let Some((action, key)) = primary {
                mark(ui, r(edge - 34., cy - 17., 34., 34.), action, key);
            }
            if !view.grid {
                if let Some((action, key)) = operation {
                    mark(ui, r(edge - 68., cy - 17., 34., 34.), action, key)
                }
                if n + 1 < view.visible.len() {
                    ui.separator(r(x + 5., y + line - 1., w - 10., 1.))
                }
            }
            if connected && j.cancellable() && j.size > 0 && j.done.get() > 0 {
                ui.c.round(
                    r(
                        x,
                        y + line - 3.,
                        w * (j.done.get() as f32 / j.size.max(1) as f32).min(1.),
                        2.,
                    ),
                    1.,
                    p.action,
                )
            }
        }
        ui.c.pop();
        ui.scrollbar(
            ScrollPane::Transfers(sent),
            list,
            view.scroll,
            max,
            12.,
            0.5,
        );
        view.previews.update(hub, &images);
    }
}
fn grid_icon(ui: &mut Ui, b: R, action: Action, grid: bool) {
    ui.hit(action, b, 8.);
    let (x, y) = b.mid();
    ui.c.material(
        if grid {
            "format_list_bulleted_rounded"
        } else {
            "grid_view_rounded"
        },
        x,
        y,
        18.,
        ui.p.muted,
    );
}
