//! Rust desktop entry. No Flutter engine, message codec or managed host.
mod alarms;
mod attachments;
mod checklist;
mod clip;
mod composer;
mod devices;
mod dial;
mod disk;
mod documents;
pub(crate) use documents::valid_shelf_name;
mod editing;
mod files;
mod history;
mod inspector;
mod library;
mod link;
mod migration;
mod pages;
mod panel;
mod pending;
mod planner;
use panel::{Intent, Panel};
use planner::Plan;
mod notifications;
mod photos;
mod quick;
pub(crate) use quick::environment::invalid_environment_address;
mod records;
mod settings;
mod speech;
mod store;
mod ui;
mod window;
use crate::{
    graphics::{r, Canvas, R},
    todo::draft::{self, Day, Draft, Parser},
};
use mori_workspace::{
    motion::{mori_workspace_ease_v1, Entry},
    Access, Location, Page,
};
use std::time::Instant;
use store::{Command, Item, Reply, Theme, Worker};
use ui::{Action, Colors, Controls, Indicator, ScrollPane, Ui};
use windows_sys::Win32::UI::WindowsAndMessaging::WM_APP;
const READY: u32 = WM_APP + 1;
const ACCESS: Access = Access(
    (1 << 16)
        | (1 << Page::Todo as u8)
        | (1 << Page::Clipboard as u8)
        | (1 << Page::Favorites as u8)
        | (1 << Page::Disk as u8),
);

pub(crate) fn paste_to_phone() -> Result<String, &'static str> {
    let sequence =
        unsafe { windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber() };
    let (text, secret) = clip::capture(sequence, false).ok_or("没有可粘贴的文字")?;
    if secret {
        return Err("受保护的剪贴板内容不会发送到手机");
    }
    if text.encode_utf16().count() > 4096 {
        return Err("文字过长，请分段粘贴");
    }
    if text.is_empty() || text.contains('\0') {
        return Err("没有可粘贴的文字");
    }
    Ok(text)
}
pub fn run_desktop() -> Result<(), String> {
    let result = start_desktop();
    if let Err(reason) = &result {
        if let Some(message) = startup_problem(std::env::args_os().len() == 1, reason) {
            use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
            let wide: Vec<u16> = message.encode_utf16().chain([0]).collect();
            unsafe {
                MessageBoxW(
                    std::ptr::null_mut(),
                    wide.as_ptr(),
                    windows_sys::core::w!("Mori"),
                    MB_OK | MB_ICONERROR,
                );
            }
        }
    }
    result
}

fn startup_problem(interactive: bool, reason: &str) -> Option<&str> {
    // The same executable serves translation, background startup and
    // installation helpers. Their callers already own error reporting.
    if !interactive {
        return None;
    }
    Some(match reason {
        "LOCALAPPDATA" => "无法找到 Windows 用户资料目录。请重新登录当前 Windows 账户后再试。",
        "local time" => "无法读取本机日期。请检查 Windows 的日期和时间设置。",
        "主窗口暂时无法响应。" => "Mori 已在运行。请稍后重试，或从系统托盘打开主窗口。",
        "messages" => "窗口已停止响应。请重新打开 Mori。",
        "COM" | "register" | "create" | "edit" | "edit subclass" | "window state" => {
            "无法创建主窗口。请关闭其他 Mori 进程后重试。"
        }
        // Migration failures contain specific local recovery instructions.
        text if text.ends_with('。') => text,
        _ => "Mori 启动失败。请将完整压缩包解压到可写目录，再打开 Mori.exe。",
    })
}
#[test]
fn manual_startup_explains_failures_without_blocking_helpers() {
    assert!(startup_problem(false, "COM").is_none());
    assert!(startup_problem(true, "主窗口暂时无法响应。")
        .unwrap()
        .contains("托盘"));
    assert!(!startup_problem(true, "unexpected worker path")
        .unwrap()
        .contains("worker"));
}
fn start_desktop() -> Result<(), String> {
    // An elevated volume reader never opens a workspace or connects services.
    if std::env::args_os()
        .nth(1)
        .is_some_and(|s| s == disk::scan::ntfs::ARG)
    {
        return disk::scan::ntfs::worker().map_err(str::to_owned);
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|v| v == quick::SETUP)
    {
        if std::env::args_os().len() != 2 {
            return Err("搜索组件参数无效。".into());
        }
        return quick::setup().map_err(str::to_owned);
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|s| s == crate::translation::worker::ARG)
    {
        return crate::translation::worker::child().map_err(str::to_owned);
    }
    let root = std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA")?;
    let home = std::path::PathBuf::from(root);
    let prepare = std::env::args_os()
        .nth(1)
        .is_some_and(|s| s == "--prepare-data");
    if prepare && std::env::args_os().len() != 2 {
        return Err("迁移参数无效。".into());
    }
    let root = migration::profile(&home, prepare).map_err(str::to_owned)?;
    if prepare {
        return Ok(());
    }
    let mut args = std::env::args_os().skip(1);
    if args.next().is_some_and(|v| v == "--open-environment") {
        let id = args
            .next()
            .and_then(|v| v.into_string().ok())
            .ok_or("未指定工作环境")?;
        return quick::environment::run(root, id).map_err(str::to_owned);
    }
    window::run(root)
}

fn move_month(day: Day, by: i32) -> Day {
    let month = day.month - 1 + by;
    let (y, m) = (day.year + month.div_euclid(12), month.rem_euclid(12) + 1);
    if !(2000..=2099).contains(&y) {
        return day;
    }
    Day::new(y, m, day.day.min(Day::days(y, m))).unwrap_or(day)
}
struct Editing {
    original: std::sync::Arc<editing::Original>,
    revision: u64,
    minute: i32,
    day: Day,
    id: String,
    previous: String,
    composer_day: Day,
    parser: Parser,
}
fn workspace_entry(from: Location, to: Location, motion: bool) -> Entry {
    // The file workspace owns the Devices tab. ABI discriminants do not
    // represent visual order (e.g. Settings precedes Disk in the ABI).
    let nav = from.desktop(ACCESS);
    let index = |page| {
        nav.order
            .iter()
            .position(|p| *p == Some(page))
            .map_or(-1, |i| i as i32)
    };
    Entry::for_change(
        true,
        !motion,
        index(nav.selected),
        index(to.desktop(ACCESS).selected),
    )
}
// Applied once, after wrapping and attachment measurement. With no fixed
// offset we only move enough to bring a newly saved row into view.
struct TaskPosition {
    id: String,
    day: Day,
    top: Option<f32>,
}
struct App {
    first_open: bool,
    route: Location,
    theme: Theme,
    preferences: settings::PageState,
    notifications: notifications::Monitor,
    notification_change: Option<bool>,
    system_dark: bool,
    text_scale: f32,
    motion: bool,
    entry: Option<(Instant, Entry)>,
    indicator: Indicator,
    palette: ui::Transition,
    modal_motion: ui::Appearance,
    menu_motion: ui::Appearance,
    backdrop: ui::Transition,
    today: Day,
    selected: Day,
    items: Vec<Item>,
    plan: Plan,
    panel: Option<Panel>,
    intent: Option<Intent>,
    checklists: checklist::Checklists,
    submitted_rule: Option<planner::RuleEdit>,
    next_alarm: i64,
    alarm: Option<alarms::Alarm>,
    alarm_count: usize,
    visible: Vec<usize>,
    task_offsets: Vec<f32>,
    file_rows: attachments::FileRows,
    draft_labels: Vec<String>,
    draft_person: String,
    label_counts: std::collections::HashMap<String, usize>,
    done: usize,
    today_counts: (i32, i32),
    has_overdue: bool,
    deck_revision: u64,
    located_task: Option<String>,
    saved_task_position: Option<TaskPosition>,
    copied_task: Option<(String, Day)>,
    days: [pages::DayMarks; 32],
    pending: bool,
    backlog: pending::Pending,
    calendar_open: bool,
    task_rail: pages::TaskRail,
    hide_done: bool,
    scroll: f32,
    controls: Controls,
    input: String,
    parser: Parser,
    draft: Option<Draft>,
    edit_focused: bool,
    submitted: Option<(String, Day)>,
    editing: Option<Editing>,
    after_save: Option<editing::AfterSave>,
    photos: photos::Photos,
    records: records::Records,
    shots: history::Gallery,
    disk: disk::Disk,
    file_view: files::Browser,
    preview: Option<inspector::Inspector>,
    transfers: Option<std::sync::Arc<files::Hub>>,
    recent_saves: std::sync::Arc<store::island::recent::Saved>,
    staged: Vec<photos::Staged>,
    draft_files: composer::DraftFiles,
    calendar_drafts: composer::CalendarDrafts,
    peer: Option<link::Server>,
    reconnect: std::collections::HashMap<String, link::Standby>,
    remote_switch: Option<link::Request>,
    link_allowed: bool,
    sync_session: devices::SyncSession,
    deferred_prompt: bool,
    paired: bool,
    book: devices::Book,
    switching: bool,
    worker: Worker,
    loaded: bool,
    busy: bool,
    error: Option<&'static str>,
}
impl App {
    fn new(worker: Worker) -> Result<Self, String> {
        let today = draft::clock("").ok_or("local time")?.0;
        Ok(Self {
            route: Location {
                page: Page::Todo,
                content: Page::Todo,
                before_messages: None,
                device: Page::Files,
            },
            theme: Theme::System,
            first_open: false,
            preferences: Default::default(),
            notifications: Default::default(),
            notification_change: None,
            system_dark: false,
            text_scale: 1.,
            motion: true,
            entry: None,
            indicator: Indicator::default(),
            palette: Default::default(),
            modal_motion: Default::default(),
            menu_motion: Default::default(),
            backdrop: Default::default(),
            today,
            selected: today,
            items: vec![],
            plan: Plan::default(),
            panel: None,
            intent: None,
            checklists: Default::default(),
            submitted_rule: None,
            next_alarm: i64::MAX,
            alarm: None,
            alarm_count: 0,
            visible: vec![],
            task_offsets: vec![0.],
            file_rows: Default::default(),
            draft_labels: Vec::new(),
            draft_person: String::new(),
            label_counts: Default::default(),
            done: 0,
            today_counts: (0, 0),
            has_overdue: false,
            deck_revision: 0,
            located_task: None,
            saved_task_position: None,
            copied_task: None,
            days: [Default::default(); 32],
            pending: false,
            backlog: Default::default(),
            calendar_open: false,
            task_rail: Default::default(),
            hide_done: false,
            scroll: 0.,
            controls: Controls::default(),
            input: String::new(),
            parser: Parser::default(),
            draft: None,
            edit_focused: false,
            submitted: None,
            disk: Default::default(),
            file_view: Default::default(),
            preview: None,
            transfers: None,
            recent_saves: Default::default(),
            staged: Vec::new(),
            draft_files: Default::default(),
            peer: None,
            reconnect: Default::default(),
            remote_switch: None,
            link_allowed: false,
            sync_session: Default::default(),
            deferred_prompt: false,
            paired: false,
            book: Default::default(),
            switching: false,
            calendar_drafts: Default::default(),
            worker,
            loaded: false,
            busy: true,
            error: None,
            editing: None,
            after_save: None,
            photos: Default::default(),
            records: Default::default(),
            shots: Default::default(),
        })
    }
    fn monospace_input(&self) -> bool {
        self.panel.is_none() && self.editing_fav() && self.records.editing_code()
    }
    fn editor_size(&self) -> f32 {
        let em: f32 = if self.panel.as_ref().is_some_and(Panel::editing_rule) {
            16.
        } else if self.monospace_input() {
            13.2
        } else if self.panel.is_some() || self.editing_fav() {
            15.
        } else if self.route.page == Page::Todo {
            16.
        } else if self.is_records() || self.file_mode() || self.route.page == Page::Disk {
            14.
        } else {
            15.
        };
        let fit = self
            .controls
            .edit
            .map_or(self.text_scale, |b| (b.h / (em * 1.24)).max(1.));
        em * self.text_scale.min(fit)
    }
    fn dark(&self) -> bool {
        self.theme == Theme::Dark || self.theme == Theme::System && self.system_dark
    }
    fn reindex(&mut self) {
        if self.first_open
            && (!self.items.is_empty()
                || self.paired
                || !self.book.devices.is_empty()
                || !self.plan.rules.is_empty()
                || !self.plan.legacy.is_empty())
        {
            self.first_open = false;
        }
        self.saved_task_position = None;
        self.deck_revision = self.deck_revision.wrapping_add(1);
        self.reset_stale_reader();
        // Item positions are valid for just one projection, even during capture.
        self.controls.cancel_task_drag();
        self.controls.task_lines.clear();
        self.items.retain(|r| !r.routine && !r.repeated);
        self.items.extend(self.plan.project(if self.pending {
            self.today
        } else {
            self.selected
        }));
        self.refresh_alarm();
        self.done = 0;
        // The dock reads the projection on every alarm wake and worker receipt.
        // Compute it only when the task index changes, not on clipboard events.
        self.today_counts = (0, 0);
        self.has_overdue = false;
        if !self.pending && self.selected != self.today {
            self.today_counts.1 = self
                .plan
                .project(self.today)
                .iter()
                .filter(|it| self.plan.finished(it))
                .count() as i32;
        }
        let count = self.draft_labels.len();
        self.draft_labels
            .retain(|label| self.plan.labels.contains(label));
        if self.draft_labels.len() != count {
            self.parse()
        }
        self.label_counts.clear();
        self.days.fill(Default::default());
        self.plan.calendar_marks(self.selected, &mut self.days);
        self.visible.clear();
        for (i, item) in self.items.iter().enumerate() {
            if !item.undated && item.day == self.today && self.plan.finished(item) {
                self.today_counts.1 += 1
            }
            if !item.routine
                && !item.repeated
                && !item.undated
                && (item.day.year, item.day.month) == (self.selected.year, self.selected.month)
            {
                self.days[item.day.day as usize].add(item.done);
            }
            if item.day == self.selected && item.done {
                self.done += 1;
            }
            if if self.pending {
                !item.done
            } else {
                item.day == self.selected
            } {
                self.visible.push(i);
            }
        }
        let order = self.plan.order.get(&self.selected.iso());
        if self.pending {
            self.visible.clear();
            if self
                .backlog
                .refresh(&mut self.items, &self.plan, self.today, &mut self.visible)
                .is_err()
            {
                self.error = Some("无法读取未完成清单，请刷新后重试。");
                self.visible.clear();
            }
        } else {
            Self::order_rows(&self.items, order, &mut self.visible);
        }
        let (due, late) = if self.pending {
            (self.backlog.today, self.backlog.overdue)
        } else if self.plan.rules.is_empty() && self.plan.legacy.is_empty() {
            let mut counts = (0usize, 0usize);
            for row in self.items.iter().filter(|v| !v.done && !v.undated) {
                if row.day == self.today {
                    counts.0 += 1
                } else if row.day < self.today {
                    counts.1 += 1
                }
            }
            counts
        } else {
            let mut pending = pending::Pending {
                group: 6,
                ..Default::default()
            };
            let _ = pending.project(&mut self.items, &self.plan, self.today, &mut Vec::new(), 0);
            (pending.today, pending.overdue)
        };
        self.today_counts.0 = due.saturating_add(late).min(i32::MAX as usize) as i32;
        self.has_overdue = late > 0;
        if self.hide_done && !self.pending {
            self.visible.retain(|&i| !self.items[i].done);
        }
        for &i in &self.visible {
            if let Some(details) = &self.items[i].metadata {
                for name in &details.labels {
                    *self.label_counts.entry(name.clone()).or_default() += 1;
                }
            }
        }
        self.checklists
            .rebind(&self.items, &self.visible, &self.plan);
        if !self.busy {
            self.checklists.completed(&self.items, &self.visible);
        }
        // Measure rows once per data/filter change. The normal and compact
        // projections use the same index order when scrolling or dragging.
        self.task_offsets.clear();
        self.task_offsets.push(0.);
        let mut y = 0.;
        for (pos, &i) in self.visible.iter().enumerate() {
            if self.pending_section(pos).is_some() {
                y += 32.;
            }
            let row = &self.items[i];
            let estimate = row.text.lines().count().max(1) as f32 * 22.;
            y += attachments::text_height(row, estimate, pos + 1 == self.visible.len());
            self.task_offsets.push(y);
        }
    }
    fn order_rows(items: &[Item], order: Option<&Vec<String>>, rows: &mut [usize]) {
        let ranks = order.map(|ids| {
            ids.iter()
                .enumerate()
                .map(|(i, id)| (id.as_str(), i))
                .collect::<std::collections::HashMap<_, _>>()
        });
        rows.sort_by_key(|&i| {
            let row = &items[i];
            (
                row.day.year,
                row.day.month,
                row.day.day,
                ranks
                    .as_ref()
                    .and_then(|ids| ids.get(row.id.as_str()).copied())
                    .unwrap_or(usize::MAX),
                row.done,
                if row.minute < 0 { 1440 } else { row.minute },
            )
        });
    }
    fn parse(&mut self) {
        // Inline edits are literal. Only the new-task composer recognises
        // schedule phrases and #label / @person tokens.
        if let Some(edit) = &self.editing {
            let text = self.input.trim();
            self.draft = (!text.is_empty()).then(|| Draft {
                title: text.into(),
                day: edit.day.iso(),
                minute: edit.minute,
                ..Default::default()
            });
            return;
        }
        self.draft = draft::clock("").and_then(|(today, now)| {
            let mut d = self
                .parser
                .parse_on(&self.input, today, now, self.selected)
                .or_else(|| {
                    (self.editing.is_none()
                        && !self.staged.is_empty()
                        && self.input.trim().is_empty())
                    .then(|| Draft {
                        title: if self.staged.iter().all(|f| f.thumb.is_some()) {
                            "图片".into()
                        } else if self.staged.len() == 1 {
                            self.staged[0].name.clone()
                        } else {
                            format!("{} 个附件", self.staged.len())
                        },
                        minute: -1,
                        ..Default::default()
                    })
                })?;
            if d.badge.is_empty() {
                if let Some(edit) = &self.editing {
                    d.day = edit.day.iso();
                    d.minute = edit.minute
                } else {
                    d.day = self.selected.iso()
                }
            }
            if self.editing.is_none() {
                if !self.draft_person.is_empty() {
                    d.person = self.draft_person.clone()
                }
                for name in &self.draft_labels {
                    if !d.labels.contains(name) {
                        d.labels.push(name.clone());
                    }
                }
            }
            Some(d)
        });
    }
    fn clear_task_preview(&mut self) {
        if self.preview.is_some() || self.photos.viewer.is_some() {
            self.preview = None;
            self.photos.viewer = None;
            self.controls = Controls::default();
        }
    }
    fn locate_task(&mut self, id: &str, day: Day) {
        if self.editing.is_some() || self.panel.is_some() || self.route.page != Page::Todo {
            return;
        }
        if let Some(message) = self.task_draft_block(day) {
            self.error = Some(message);
            return;
        }
        self.clear_task_preview();
        self.pick_day(day);
        if !id.is_empty() {
            if self.hide_done
                && self
                    .items
                    .iter()
                    .any(|r| r.day == day && r.id == id && r.done)
            {
                self.hide_done = false;
                self.reindex();
            }
            if let Some(n) = self.visible.iter().position(|i| self.items[*i].id == id) {
                self.scroll = (self.task_offsets[n] - 50.).max(0.);
                let index = self.visible[n];
                if self
                    .checklists
                    .get(index)
                    .is_some_and(|row| !row.expanded())
                    && !self.items[index].done
                {
                    self.checklist_action(index, None);
                }
                self.mark_task(id, day, Some(50.));
            } else {
                self.error = Some("这条待办已变化。")
            }
        }
    }
    fn mark_task(&mut self, id: &str, day: Day, top: Option<f32>) {
        self.located_task = Some(id.into());
        self.saved_task_position = Some(TaskPosition {
            id: id.into(),
            day,
            top,
        });
    }
    fn task_anchor(&self, exclude_completed: bool) -> Option<TaskPosition> {
        if self.scroll <= 0. || self.controls.scrollbar.held() {
            return None;
        }
        let n = self
            .task_offsets
            .partition_point(|y| *y <= self.scroll)
            .saturating_sub(1);
        let mut row = self.items.get(*self.visible.get(n)?)?;
        let mut top = *self.task_offsets.get(n)? - self.scroll;
        if exclude_completed && row.done {
            let &id = self.visible[n + 1..]
                .iter()
                .chain(self.visible[..n].iter().rev())
                .find(|&&i| !self.items[i].done)?;
            row = &self.items[id];
            top = 0.;
        }
        Some(TaskPosition {
            id: row.id.clone(),
            day: row.day,
            top: Some(top),
        })
    }
    fn restore_task_position(&mut self, viewport: f32) {
        let Some(position) = self.saved_task_position.take() else {
            return;
        };
        if let Some(n) = self
            .visible
            .iter()
            .position(|&i| self.items[i].id == position.id && self.items[i].day == position.day)
        {
            let start = self.task_offsets[n];
            self.scroll = if let Some(top) = position.top {
                start - top
            } else {
                let end = self.task_offsets[n + 1];
                self.scroll.max(end - viewport).min(start)
            }
            .max(0.);
        }
    }
    fn pick_day(&mut self, day: Day) {
        if let Some(message) = self.task_draft_block(day) {
            self.error = Some(message);
            return;
        }
        if self.editing.is_none() {
            self.switch_composer(self.selected, day);
        }
        self.located_task = None;
        self.calendar_open = false;
        self.pending = false;
        self.backlog.resume = None;
        self.selected = day;
        if let Some(edit) = &mut self.editing {
            edit.day = day;
            self.parser.dismiss();
        }
        self.scroll = 0.;
        self.reindex();
        self.parse();
    }
    fn finish_edit(&mut self) {
        if let Some(edit) = self.editing.take() {
            self.input = edit.previous;
            self.parser = edit.parser;
            self.switch_composer(edit.composer_day, self.selected);
            self.parse();
        }
    }
    fn request(&mut self, c: Command) {
        if self.loaded && !self.busy {
            self.error = None;
            self.checklists.submitting(&c, self.selected, self.motion);
            self.busy = self.worker.send(c);
            if !self.busy {
                self.checklists.abort();
                self.error = Some("保存未完成，请重试。")
            }
        }
    }
    fn background_panel(&mut self) -> bool {
        let discard = self
            .panel
            .as_ref()
            .is_some_and(|p| !p.independent_of_rows());
        if discard {
            self.panel = None;
        }
        discard
    }
    fn background_tasks(&mut self, items: Vec<Item>, plan: Plan) -> bool {
        let visible = self.route.page == Page::Todo;
        let anchor = self.saved_task_position.take().or_else(|| {
            if visible {
                self.task_anchor(false)
            } else {
                None
            }
        });
        self.photos.reconcile(&plan);
        self.items = items;
        self.plan = plan;
        self.reindex();
        if !visible {
            return false;
        }
        self.saved_task_position = anchor;
        let closed = self.background_panel();
        if self.panel.is_none() {
            // Do not let a press begun on the old projection apply to a
            // replacement row. A foreground form retains its focus and input.
            self.controls = Controls::default();
        }
        closed
    }
    // A delayed receipt may update data but never clear a newer draft.
    fn receive(&mut self) -> bool {
        let Some(result) = self.worker.receive() else {
            return false;
        };
        self.apply_worker_reply(result)
    }
    fn apply_worker_reply(&mut self, result: Result<Reply, &'static str>) -> bool {
        let before = self.panel.as_ref().and_then(Panel::input_session);
        let reset = self.accept_worker_reply(result);
        self.finish_abandoned_invitation();
        match (before, self.panel.as_ref().and_then(Panel::input_session)) {
            (None, None) => reset,
            (old, current) => old != current,
        }
    }
    fn accept_worker_reply(&mut self, result: Result<Reply, &'static str>) -> bool {
        match result {
            Ok(Reply::Watching(epoch, listeners)) => {
                self.remember_watches(epoch, listeners);
                return false;
            }
            Ok(Reply::Link {
                device,
                epoch,
                needs_consent,
                result,
            }) => {
                self.link_result(device, epoch, needs_consent, result);
                return false;
            }
            Ok(Reply::Deck(mut response)) => {
                let mut reset = false;
                if response.device == self.book.current && !self.switching {
                    if let Some((items, plan)) = response.projection.take() {
                        reset = self.background_tasks(items, plan);
                        response.displayed_revision = Some(self.deck_revision);
                    }
                    self.intent = Some(Intent::Deck(response));
                }
                return reset;
            }
            Ok(Reply::Shot(response)) => return self.shot_response(response),
            Ok(Reply::PeerTasks(items, plan)) => return self.background_tasks(items, plan),
            Ok(Reply::PeerHistory(view)) => {
                if self.route.page == Page::Clipboard {
                    return self.library_reply(library::Notice {
                        page: Page::Clipboard,
                        token: self.records.token,
                        result: Ok(Some(view)),
                        saved: false,
                        background: true,
                    });
                }
                return false;
            }
            Ok(Reply::PeerBlob(id)) => {
                self.photos.arrived(&id, &self.worker);
                let waiting = self.panel.as_ref().and_then(|p| {
                    let (file, local) = p.task_attachment.as_ref()?;
                    (!local && file.id == id).then(|| (file.clone(), p.anchor))
                });
                if let Some((file, anchor)) = waiting {
                    self.attachment(file);
                    if let Some(menu) = self.panel.as_mut() {
                        menu.anchor = anchor;
                    }
                    self.controls = Controls::default();
                }
                if !self.switching && self.intent.is_none() {
                    self.intent = Some(Intent::RefreshTaskPicture(id));
                }
                return false;
            }
            _ => {}
        }
        if let Ok(Reply::Library(notice)) = result {
            if notice.token >> 56 == 0xD3 {
                self.intent = Some(Intent::OcrSaved(notice.token, notice.result.is_ok()));
                return false;
            }
            return self.library_reply(notice);
        }
        if let Ok(Reply::Photo(event)) = result {
            if let photos::Event::Copy(request, data) = event {
                if request.current(self) {
                    match data {
                        Ok(image) => self.intent = Some(Intent::CopyTaskImage(request, image)),
                        Err(reason) => self.error = Some(reason),
                    }
                }
            } else if let photos::Event::Prepared(result) = event {
                self.photos.preparing = false;
                match result {
                    Ok(parts)
                        if self.staged.len() + parts.len() <= photos::DRAFT_ITEMS
                            && self.calendar_drafts.retained_bytes()
                                + self
                                    .staged
                                    .iter()
                                    .chain(&parts)
                                    .map(|p| p.bytes.len())
                                    .sum::<usize>()
                                <= photos::DRAFT_BYTES =>
                    {
                        self.staged.extend(parts);
                        self.draft_files.reset();
                        self.controls.down = None;
                        self.controls.areas.clear();
                        self.parse();
                    }
                    Ok(_) if self.calendar_drafts.retained_bytes() > 0 => {
                        self.error = Some("草稿附件已达上限，请先保存或移除其他日期的附件。")
                    }
                    Ok(_) => self.error = Some(photos::DRAFT_LIMIT),
                    Err(e) => self.error = Some(e),
                }
            } else if let Err(error) = self.photos.receive(event) {
                self.error = Some(error)
            }
            return false;
        }
        self.busy = false;
        let notification_change = self.notification_change.take();
        let switching = std::mem::take(&mut self.switching);
        let submitted = self.submitted.take();
        let result = match result {
            Ok(Reply::SavedFiles(item, plan)) => {
                for part in self.staged.drain(..) {
                    self.photos.add_staged(&part);
                }
                self.draft_files.reset();
                // A user can clear or replace the text while the writer owns
                // the attachments. The next draft must not reuse their name.
                if submitted
                    .as_ref()
                    .is_some_and(|(text, _)| *text != self.input)
                {
                    self.parse();
                }
                self.plan = plan;
                Ok(Reply::Saved(item))
            }
            other => other,
        };
        match result {
            Ok(Reply::Link { .. } | Reply::Watching(..))
            | Ok(Reply::Deck(_))
            | Ok(Reply::Shot(_))
            | Ok(Reply::Photo(_))
            | Ok(Reply::Library(_)) => unreachable!(),
            Ok(Reply::DevicesEdited(book, warning)) => {
                self.reconnect
                    .retain(|id, _| book.standby_ids().any(|v| &v == id));
                self.adopt(book);
                self.controls = Default::default();
                if let Some(message) = warning {
                    self.error = Some(message);
                }
            }
            Ok(Reply::DeviceChanged {
                book,
                transfers,
                paired,
                resume,
                warning,
            }) => {
                if let Some(message) = warning {
                    self.error = Some(message);
                }
                self.transfers = Some(transfers);
                self.adopt(book);
                self.paired = paired;
                self.link_allowed = resume;
                if switching {
                    self.file_view = Default::default();
                    self.file_view.files = paired || self.book.count() > 0
                        || self.transfers.as_ref().is_some_and(|h| h.has_jobs());
                    self.finish_switch(true);
                    self.restore_link();
                }
                return true;
            }
            Ok(Reply::Loaded(v)) => {
                if !self.loaded {
                    self.first_open = v.first_open;
                    self.palette = Default::default();
                }
                self.loaded = true;
                if self.book.current != v.book.current {
                    self.task_rail = Default::default();
                    self.preferences.reset();
                    self.file_view = Default::default();
                }
                self.transfers = Some(v.transfers);
                self.adopt(v.book);
                self.items = v.items;
                self.plan = v.plan;
                self.preview = None;
                self.paired = v.paired;
                self.link_allowed = v.resume_link;
                if !self.file_view.album
                    && (self.paired
                        || self.book.count() > 0
                        || self.transfers.as_ref().is_some_and(|hub| hub.has_jobs()))
                {
                    self.file_view.files = true;
                }
                self.theme = v.theme;
                self.preferences.run = v.run;
                if self.is_records() {
                    self.request_library(library::Op::Open)
                }
                self.reindex();
                if switching {
                    self.finish_switch(true);
                }
                self.restore_link();
                self.watch_phones();
                return true;
            }
            Ok(Reply::FileSaved) => {}
            Ok(Reply::Display(v)) => {
                let from_settings = self.route.page == Page::Settings;
                if !self.file_mode() && !from_settings {
                    return false;
                }
                match v {
                    files::Display::Storage(report) => {
                        if from_settings {
                            self.preferences.storage_report(report)
                        }
                    }
                    files::Display::Directory(path) => self.intent = Some(Intent::Folder(path)),
                    files::Display::Receipt(id, label) if self.file_mode() && !self.switching => {
                        self.intent = Some(Intent::TransferReceipt(id, label));
                    }
                    files::Display::Receipt(..) => {}
                }
            }
            Ok(Reply::OpenFile(path)) => {
                if self.route.page == Page::Todo {
                    self.intent = Some(Intent::File(path, false))
                }
            }
            Ok(Reply::Revoked) => {
                if self.book.current.is_empty() { self.book.home_paired = false; }
                self.paired = false;
                self.link_allowed = false;
                self.invalidate_link();
                self.close_gallery();
                if self.book.count() == 0 && !self.transfers.as_ref().is_some_and(|h| h.has_jobs())
                {
                    self.file_view = Default::default()
                }
            }
            Ok(Reply::Started(peer)) => {
                let invited = std::mem::take(&mut self.sync_session.starting);
                self.book.grant();
                if self.book.current.is_empty() {
                    self.book.home_paired = true;
                }
                self.paired = true;
                let visible =
                    matches!(self.route.page, Page::Files | Page::Settings) && self.panel.is_none();
                if self.sync_session.suspended || !self.link_allowed || (invited && !visible) {
                    if peer.abandon_unissued() {
                        self.link_allowed = false;
                        self.sync_session.cancel_unissued = true;
                    }
                } else {
                    self.peer = Some(peer);
                    if visible {
                        self.view_connection();
                    } else if let Some(server) = &self.peer {
                        server.discover(false);
                    }
                }
            }
            Ok(Reply::PeerTasks(..) | Reply::PeerHistory(_) | Reply::PeerBlob(_)) => unreachable!(),
            Ok(Reply::Planned(items, plan)) => {
                self.task_rail.acknowledge(&plan.labels);
                if self
                    .panel
                    .as_ref()
                    .is_some_and(|panel| panel.saving_details)
                {
                    self.panel = None;
                }
                self.submitted_rule = None;
                self.items = items;
                self.plan = plan;
                self.controls = Controls::default();
                self.reindex();
                return true;
            }
            Ok(Reply::SavedFiles(..)) => unreachable!(),
            Ok(Reply::Saved(item)) => {
                if let Some(p) = item
                    .image
                    .as_ref()
                    .filter(|_| !self.plan.files.contains_key(&item.id))
                {
                    self.plan
                        .files
                        .entry(item.id.clone())
                        .or_default()
                        .push(planner::Attachment {
                            created: item.created.max(0) as u64,
                            id: p.id.clone(),
                            name: "截图.png".into(),
                            size: p.size as u64,
                            sha: p.sha.clone(),
                        });
                }
                if let Some(details) = &item.metadata {
                    for name in &details.labels {
                        if let Err(i) = self.plan.labels.binary_search(name) {
                            self.plan.labels.insert(i, name.clone());
                        }
                    }
                }
                let matches = submitted
                    .as_ref()
                    .is_some_and(|(text, _)| *text == self.input);
                let day = item.day;
                let added = item.id.clone();
                self.items.push(item);
                if matches {
                    self.input.clear();
                    self.calendar_drafts.cursor = None;
                    self.draft_labels.clear();
                    self.draft_person.clear();
                    self.draft = None;
                    self.parser = Parser::default();
                    if submitted.is_some_and(|(_, prior)| prior == self.selected) && !self.pending {
                        if day == self.selected {
                            self.reindex()
                        } else {
                            self.pick_day(day)
                        }
                        if self.route.page == Page::Todo
                            && self.selected == day
                            && self.panel.is_none()
                        {
                            self.mark_task(&added, day, None);
                        }
                    } else {
                        self.reindex()
                    }
                    return true;
                }
                self.reindex();
            }
            Ok(Reply::Changed(id, done, rev)) => {
                if let Some(item) = self.items.iter_mut().find(|r| r.id == id) {
                    item.done = done;
                    item.revision = rev;
                }
                self.reindex();
            }
            Ok(Reply::Refreshed(items, plan, run)) => {
                self.preferences.run = run;
                return self.background_tasks(items, plan);
            }
            Ok(Reply::Preferences(run, update)) => {
                self.preferences.run = run;
                self.preferences.light.settled(true);
                if let Some(change) = update {
                    self.preferences.pictures.apply(change);
                }
                self.refresh_storage_path();
                if notification_change == Some(true) && run.codex {
                    self.intent = Some(Intent::NotificationAccess)
                }
            }
            Ok(Reply::Theme(mode)) => self.theme = mode,
            Ok(Reply::EditConflict(comparison)) => {
                self.recover_edit(comparison);
            }
            Ok(Reply::SavedEditCopy(row)) => {
                // The composer under an inline edit can own other attachments.
                // Keep that draft separate from this text-only recovery.
                self.items.push(row);
                self.finish_edit();
                self.reindex();
                return true;
            }
            Ok(Reply::Updated(mut update)) => {
                let day = update.day;
                let position = self
                    .editing
                    .as_ref()
                    .filter(|e| e.id == update.id && (self.pending || self.selected == day))
                    .and_then(|e| self.visible.iter().position(|&i| self.items[i].id == e.id))
                    .and_then(|n| self.task_offsets.get(n))
                    .map(|top| TaskPosition {
                        id: update.id.clone(),
                        day,
                        top: Some((top - self.scroll).max(0.)),
                    });
                if let Some(row) = self.items.iter_mut().find(|i| i.id == update.id) {
                    update.image = row.image.take();
                    *row = update;
                }
                self.finish_edit();
                if self.pending || self.selected == day {
                    self.reindex();
                    self.saved_task_position = position;
                } else {
                    self.pick_day(day)
                }
                return true;
            }
            Ok(Reply::Deleted(id)) => {
                if let Some(p) = self
                    .items
                    .iter()
                    .find(|i| i.id == id)
                    .and_then(|i| i.image.as_ref())
                {
                    self.photos.forget(&p.id);
                }
                self.items.retain(|i| i.id != id);
                self.plan.files.remove(&id);
                self.controls.down = None;
                self.controls.hot = None;
                self.controls.focus = None;
                self.controls.areas.clear();
                self.reindex();
                self.finish_edit();
                return true;
            }
            Err(message) => {
                let failed_invitation =
                    std::mem::take(&mut self.sync_session.starting) && self.book.pending_invite();
                self.preferences.light.settled(false);
                self.task_rail.submitted = None;
                self.checklists.abort();
                if let Some(panel) = self.panel.as_mut() {
                    panel.saving_details = false;
                }
                if switching {
                    self.finish_switch(false);
                }
                if failed_invitation {
                    self.change_device(devices::Edit::CancelInvite);
                }
                self.error = Some(message);
                if let Some(rule) = self.submitted_rule.take() {
                    self.edit_rule(rule);
                    return true;
                }
            }
        }
        false
    }
    fn nearby_request(&mut self) -> bool {
        let request = self.peer.as_ref().and_then(|v| v.nearby());
        let current = self.panel.as_ref().and_then(|p| p.pairing.as_deref());
        let open = self.panel.as_ref().and_then(Panel::discovery);
        if let Some(until) = open {
            if self.peer.as_ref().is_none_or(|s| s.connected()) || Instant::now() >= until {
                self.panel = None;
                self.controls = Controls::default();
                if self.peer.as_ref().is_some_and(|p| !p.connected()) {
                    self.cancel_new_pairing();
                    self.error = Some("连接请求已过期，请重新连接。");
                }
                return true;
            }
        }
        if current == request.as_ref().map(|v| v.id.as_str()) {
            return false;
        }
        if current.is_some() {
            self.panel = None;
        }
        let Some(request) = request else {
            // A phone can dismiss its comparison while the PC is still open.
            self.cancel_new_pairing();
            self.controls = Controls::default();
            return true;
        };
        if self.panel.is_some() && open.is_none() || self.switching || self.editing_fav() {
            self.deferred_prompt = true;
            return false;
        }
        self.controls = Controls::default();
        self.panel = Some(Panel::comparing(
            request.id,
            request.phone,
            request.code,
            request.until,
            request.approved,
        ));
        true
    }
    // Re-read from the live companion when a form closes, never queue a
    // captured invitation. A withdrawal or device change cancels it in place.
    fn ready_for_prompt(&self) -> bool {
        !self.switching && self.panel.is_none() && !self.editing_fav()
    }
    fn phone_prompts(&mut self) -> bool {
        self.deferred_prompt = false;
        let pairing = self.nearby_request();
        let ticket = self.peer.as_ref().and_then(|peer| peer.mirror_prompt());
        self.cast_prompt(ticket) || pairing
    }
    fn cast_prompt(&mut self, ticket: Option<(u64, String)>) -> bool {
        let shown = self.panel.as_ref().and_then(|p| p.cast.as_ref());
        if shown == ticket.as_ref() {
            return false;
        }
        if shown.is_some() {
            self.panel = None;
            self.controls = Controls::default();
        }
        let Some((connection, key)) = ticket else {
            return true;
        };
        if !self.ready_for_prompt() {
            self.deferred_prompt = true;
            return false;
        }
        let mut p = Panel::new("手机请求投屏");
        p.cast = Some((connection, key.clone()));
        let accept = key.clone();
        p.add(
            format!("接受来自「{}」的投屏", self.book.label()),
            move |a, _| {
                if let Some(peer) = &a.peer {
                    peer.respond_mirror(connection, &accept, true)
                }
            },
        );
        p.add("拒绝", move |a, _| {
            if let Some(peer) = &a.peer {
                peer.respond_mirror(connection, &key, false)
            }
        });
        self.panel = Some(p);
        self.controls = Controls::default();
        true
    }
    fn activate(&mut self, a: Action) {
        self.located_task = None;
        let popup = matches!(
            a,
            Action::Options(_)
                | Action::TaskFile(..)
                | Action::TaskFileMenu(..)
                | Action::Tools
                | Action::Files(files::Button::Menu(_) | files::Button::Options)
                | Action::Shots(history::Button::Menu(_) | history::Button::More(_))
                | Action::Setting(settings::Button::SearchKey)
                | Action::Record(
                    records::Button::PickCategory
                        | records::Button::FormCategory
                        | records::Button::Language
                        | records::Button::More(_)
                        | records::Button::SecretMenu(_)
                )
                | Action::Disk(disk::Button::Root | disk::Button::Lens)
        );
        let anchor = popup
            .then(|| {
                self.controls
                    .areas
                    .iter()
                    .rev()
                    .find(|(v, _)| *v == a)
                    .map(|(_, b)| {
                        if a == Action::Setting(settings::Button::SearchKey) {
                            // The full row accepts a click, but the options follow its trailing field.
                            r(b.x + b.w - 12., b.mid().1 - 18., 2., 36.)
                        } else {
                            *b
                        }
                    })
            })
            .flatten();
        if self.switching {
            return;
        }
        if a == Action::ClosePanel && self.panel.as_ref().is_some_and(Panel::waiting_for_phone) {
            self.cancel_new_pairing();
        }
        if a == Action::ClosePanel {
            if let (Some((connection, key)), Some(peer)) = (
                self.panel.as_ref().and_then(|p| p.cast.as_ref()),
                &self.peer,
            ) {
                peer.respond_mirror(*connection, key, false);
            }
        }
        if !matches!(a, Action::Month(_) | Action::Calendar) {
            self.calendar_open = false;
        }
        match a {
            Action::Setting(button) => self.setting(button),
            Action::Preview(button) => self.preview_action(button),
            Action::Disk(button) => self.disk_action(button),
            Action::Files(button) => self.file_action(button),
            Action::Format(_) => {}
            Action::Attach => self.attachments(),
            Action::RemoveStaged(version, index) => self.unstage(version, index),
            Action::StagedFiles => self.staged_menu(),
            Action::ManageDevices => self.device_menu(),
            Action::Switch(i) => {
                let id = self
                    .book
                    .devices
                    .get(i)
                    .map(|d| d.id.clone())
                    .unwrap_or_default();
                if id != self.book.current || self.book.idle {
                    self.change_device(devices::Edit::Switch(id));
                } else if let Some(peer) = self.peer.as_ref() {
                    peer.retry()
                }
            }
            Action::TaskDetails(i) => self.row_details(i),
            Action::TaskTime(i) => self.task_time(i),
            Action::Checklist(i) => self.checklist_action(i, None),
            Action::CheckItem(i, n) => self.checklist_action(i, Some(n)),
            Action::TaskCopy(i) => self.copy_task(i),
            Action::TaskContext(i) => self.row_context(i),
            Action::Labels(_)
            | Action::Clock(_)
            | Action::Tools
            | Action::Options(_)
            | Action::Choice(_)
            | Action::PanelBody
            | Action::ClosePanel => self.panel_action(a),
            Action::Alarm => self.alarm_menu(),
            Action::Connect => self.authorize_connection(),
            Action::TryLauncher if self.first_open && self.panel.is_none() && !self.switching => {
                self.intent = Some(Intent::TryLauncher)
            }
            Action::TryLauncher => {}
            Action::Cast => {
                if let Some(peer) = self.peer.as_ref().filter(|v| v.connected()) {
                    peer.mirror_action()
                }
            }
            Action::Live => {
                if let Some(s) = &self.peer {
                    if let Err(message) = s.toggle() {
                        self.error = Some(message);
                    }
                }
            }
            Action::Disconnect => self.set_link(false),
            Action::Revoke => self.confirm_removal(),
            Action::Page(page) => {
                let Some(to) = self.route.select(page, ACCESS) else {
                    return;
                };
                if to.page == self.route.page {
                    if to.page == Page::Settings {
                        self.leave_storage()
                    }
                    return;
                }
                if self.records.writing {
                    return;
                }
                let mut entry = workspace_entry(self.route, to, self.motion);
                let now = Instant::now();
                if let Some((start, old)) = &self.entry {
                    let t = now.saturating_duration_since(*start).as_secs_f64() * 1000.
                        / f64::from(old.milliseconds.max(1));
                    if t < 1. && self.motion {
                        // Don't reset the content to its dimmest frame on a
                        // second tap. The tab indicator already shows direction.
                        let left = 1. - mori_workspace_ease_v1(0, t);
                        entry.opacity_percent = (100. - left * f64::from(100 - old.opacity_percent))
                            .round()
                            .clamp(88., 100.) as u8;
                        entry.shift = 0;
                        entry.milliseconds = 100;
                    }
                }
                self.entry = (entry.milliseconds > 0
                    && (entry.shift != 0 || entry.opacity_percent < 100))
                    .then_some((now, entry));
                self.close_gallery();
                self.preview = None;
                self.file_view.clear_images();
                self.draft_files.reset();
                if self.route.page == Page::Disk {
                    self.disk.leave_page()
                }
                if self.route.page == Page::Settings {
                    self.preferences.leave();
                }
                self.records.change_page(self.route.page, to.page);
                self.route = to;
                if self.route.page == Page::Disk {
                    self.disk.enter()
                }
                self.shots.leave();
                self.photos.leave_page();
                if self.loaded {
                    self.error = None;
                }
                if self.is_records() {
                    self.request_library(library::Op::Open);
                }
                self.controls.down = None;
                self.controls.areas.clear();
                self.controls.hot = None;
            }
            Action::Shots(a) => self.shot_action(a),
            Action::Record(a) => self.record_action(a),
            Action::Theme(mode) => {
                if mode != self.theme {
                    self.request(Command::Theme(mode))
                }
            }
            Action::Calendar => self.calendar_open = !self.calendar_open,
            Action::Month(n) => {
                let open = self.calendar_open;
                self.pick_day(move_month(self.selected, n));
                self.calendar_open = open;
            }
            Action::TaskReader(op) => self.task_reader_action(op),
            Action::TaskFileMenu(i, j) => {
                if let Some(file) = self.task_file(i, j).cloned() {
                    self.attachment(file)
                }
            }
            Action::TaskFile(i, j) => {
                if let Some(file) = self.task_file(i, j).cloned() {
                    self.inspect_attachment(file)
                }
            }
            Action::ManageLabels => self.manage_labels(),
            Action::NewLabel => self.new_label(),
            Action::CreateLabel => self.submit_rail_label(),
            Action::SetRoutine => self.start_rule(true),
            Action::UseLabel(i) => {
                if !self.busy && self.editing.is_none() {
                    if let Some(name) = self.plan.labels.get(i) {
                        if let Some(pos) = self.draft_labels.iter().position(|s| s == name) {
                            self.draft_labels.remove(pos);
                        } else if self.draft.as_ref().is_some_and(|v| v.labels.contains(name)) {
                            let end = self.input.find(['\r', '\n']).unwrap_or(self.input.len());
                            let key = format!("#{name}");
                            let mut start = 0;
                            let mut first = String::new();
                            for part in self.input[..end].split_inclusive([' ', '\t']) {
                                if part.trim_end() == key {
                                    start += part.len();
                                    continue;
                                }
                                first.push_str(part);
                                start += part.len();
                            }
                            self.input.replace_range(..start, first.trim_end());
                        } else if self
                            .draft
                            .as_ref()
                            .map_or(self.draft_labels.len(), |v| v.labels.len())
                            < 6
                        {
                            self.draft_labels.push(name.clone());
                        } else {
                            self.error = Some("每条待办最多添加 6 个标签。");
                            return;
                        }
                        self.parse()
                    }
                }
            }
            Action::ForgetLabel(i) => {
                if let Some(name) = self.plan.labels.get(i).cloned() {
                    self.forget_label(name)
                }
            }
            Action::Today => self.pick_day(self.today),
            Action::Day(day) => {
                if let Some(d) = Day::new(self.selected.year, self.selected.month, day) {
                    self.pick_day(d)
                }
            }
            Action::ClosePhoto => {
                self.photos.viewer = None;
                self.controls = Controls::default();
            }
            Action::ClearTime => {
                if let Some(edit) = &mut self.editing {
                    edit.minute = -1;
                    self.parser.dismiss();
                    self.parse()
                }
            }
            Action::Edit | Action::Composer => {}
            Action::Insert(kind) => self.edit_details(kind),
            Action::Save if self.draft.as_ref().is_some_and(|v| v.labels.len() > 6) => {
                self.error = Some("每条待办最多添加 6 个标签。")
            }
            Action::Save => {
                if self.loaded && !self.busy && !self.photos.preparing {
                    if let Some(edit) = &self.editing {
                        if !self.input.trim().is_empty() {
                            if let Some(d) = self.draft.clone() {
                                self.request(Command::Update(
                                    edit.id.clone(),
                                    d,
                                    edit.original.clone(),
                                ))
                            }
                        }
                    } else if let Some(d) = self.draft.clone() {
                        self.request(Command::AddFiles(d, self.staged.clone()));
                        if self.busy {
                            self.submitted = Some((self.input.clone(), self.selected));
                        }
                    }
                }
            }
            Action::Revise(i) => {
                if self.items.get(i).is_some_and(|r| r.routine || r.repeated) {
                    self.task_menu(i);
                    return;
                }
                if !self.busy && self.editing.is_none() {
                    if let Some(item) = self.items.get(i) {
                        let original = std::sync::Arc::new(editing::Original::read(item));
                        let input = original.text.clone();
                        self.editing = Some(Editing {
                            original,
                            revision: item.revision,
                            minute: item.minute,
                            day: item.day,
                            id: item.id.clone(),
                            previous: std::mem::replace(&mut self.input, input),
                            composer_day: self.selected,
                            parser: std::mem::take(&mut self.parser),
                        });
                        self.parse();
                    }
                }
            }
            Action::Cancel => self.cancel_edit(),
            Action::Remove => {
                if let Some(edit) = &self.editing {
                    self.confirm_task_delete(edit.id.clone(), edit.revision)
                }
            }
            Action::Toggle(i) => {
                if let Some(row) = self.items.get(i) {
                    if row.repeated {
                        if let Some(due) = alarms::timestamp(row) {
                            let target = planner::Target {
                                id: row.id.clone(),
                                day: row.day,
                                version: row.version.clone(),
                            };
                            self.resolve(target, if row.done { "pending" } else { "complete" }, due)
                        } else {
                            self.error = Some("无法核对提醒时间，请检查时区。")
                        }
                        return;
                    }
                    if row.routine {
                        let Some(r) = self.plan.rule(&row.id, row.day) else {
                            return;
                        };
                        let skipped = self
                            .plan
                            .record(&row.id, row.day)
                            .is_some_and(|v| v.action == "skip");
                        if !r.checks.is_empty() && !skipped {
                            self.checklist_action(i, None);
                            return;
                        }
                        self.resolve(
                            r.target(row.day),
                            if row.done { "pending" } else { "complete" },
                            0,
                        )
                    } else {
                        self.request(Command::Toggle(row.id.clone(), !row.done))
                    }
                }
            }
            Action::Filter => {
                let anchor = self.task_anchor(!self.hide_done);
                self.hide_done = !self.hide_done;
                self.reindex();
                self.saved_task_position = anchor;
            }
            Action::Postpone(one) => {
                if !self.pending || self.busy {
                    return;
                }
                let keys = self
                    .visible
                    .iter()
                    .copied()
                    .filter(|i| one.is_none_or(|id| *i == id))
                    .map(|i| &self.items[i])
                    .filter(|t| self.can_postpone(t))
                    .map(|t| (t.id.clone(), t.version.clone()))
                    .collect::<Vec<_>>();
                if !keys.is_empty() {
                    self.request(Command::Plan(planner::Change::Postpone(keys, self.today)))
                }
            }
            Action::PendingGroup(group) => {
                self.backlog.group = group;
                self.backlog.extra = 0;
                self.scroll = 0.;
                self.reindex()
            }
            Action::MorePending => {
                if self.pending && self.backlog.more {
                    self.backlog.append();
                    self.reindex();
                }
            }
            Action::PendingDay(i) => {
                if let Some(item) = self.items.get(i) {
                    let (id, day) = (item.id.clone(), item.day);
                    let place = self.pending.then(|| (self.scroll, self.task_anchor(false)));
                    self.locate_task(&id, day);
                    if !self.pending && self.located_task.as_deref() == Some(id.as_str()) {
                        self.backlog.resume = place;
                    }
                }
            }
            Action::Pending => {
                let (return_to, anchor) = if self.pending {
                    let offset = self.backlog.return_scroll;
                    self.backlog = Default::default();
                    (offset, None)
                } else if let Some(place) = self.backlog.resume.take() {
                    self.backlog.return_scroll = self.scroll;
                    place
                } else {
                    self.backlog = pending::Pending {
                        return_scroll: self.scroll,
                        ..Default::default()
                    };
                    (0., None)
                };
                self.pending = !self.pending;
                self.scroll = return_to;
                self.reindex();
                self.saved_task_position = anchor;
            }
            Action::Dismiss => {
                self.parser.dismiss();
                self.parse()
            }
        }
        if let (Some(p), Some(rect)) = (self.panel.as_mut(), anchor) {
            p.place_at(rect)
        }
    }
    fn draw(
        &mut self,
        c: &mut Canvas,
        w: f32,
        h: f32,
        caption: (bool, i32, bool),
        now: Instant,
    ) -> bool {
        c.set_text_scale(self.text_scale);
        let (p, theme_motion) = self.palette.palette(self.dark(), now, self.motion);
        let mut inputs = std::mem::take(&mut self.controls);
        let hover_motion = inputs.animate_hover(now, self.motion);
        inputs
            .placements
            .begin(now, self.motion && inputs.drag.is_none() && !self.switching);
        inputs.areas.clear();
        inputs.focus_only.clear();
        inputs.record_rows.clear();
        inputs.edit = None;
        inputs.edit_tint = None;
        inputs.edit_hint = None;
        inputs.excerpt = None;
        inputs.max_scroll = 0.;
        inputs.scrollbar.start_frame();
        inputs.rail_bar.start_frame();
        inputs.rail_view = None;
        inputs.label_edit = None;
        inputs.task_list = None;
        inputs.task_file_status = self.task_file_status();
        inputs.task_lines.clear();
        inputs.calendar_trigger = None;
        inputs.calendar_overlay = None;
        if self.route.page != Page::Todo
            || self.busy
            || self.panel.is_some()
            || self.photos.viewer.is_some()
            || self.switching
        {
            inputs.cancel_task_drag();
        }
        let mut ui = Ui {
            c,
            p,
            inputs: &mut inputs,
        };
        let task_photo = self
            .photos
            .viewer
            .as_ref()
            .is_some_and(|view| view.photo.is_some());
        if self.panel.is_none()
            && (task_photo
                || self
                    .preview
                    .as_ref()
                    .is_some_and(inspector::Inspector::dark_stage))
        {
            ui.p = Colors::new(true);
            ui.c.rect(r(0., 0., w, 32.), 0x13141a);
        } else {
            // Canvas::start already cleared the frame to the plateau colour.
            // Preserve the full brush geometry and clip only the flat tail.
            // During theme motion the interpolated canvas is not the clear.
            let area = r(0., 0., w, h);
            if !theme_motion {
                ui.c.clip(r(
                    0.,
                    0.,
                    w,
                    (h * super::shell::CANVAS_STOP as f32).ceil() + 1.,
                ));
            }
            ui.layer(1, area, 0., p.ink);
            if !theme_motion {
                ui.c.pop();
            }
        }
        ui.caption(w, caption);
        // A task photo is opaque. Do not redraw the list or request thumbnails underneath.
        if task_photo && self.panel.is_none() {
            self.photos.overlay(&mut ui, r(0., 32., w, h - 32.));
            self.controls = inputs;
            return theme_motion || hover_motion;
        }
        if let Some(preview) = self
            .preview
            .as_mut()
            .filter(|v| v.full && self.panel.is_none())
        {
            preview.draw(&mut ui, r(0., 32., w, h - 32.));
            self.controls = inputs;
            return theme_motion || hover_motion;
        }
        let nav = self.route.desktop(ACCESS);
        // Only bind pages with an installed native controller.
        let mut pages = [Page::Todo; 6];
        let mut n = 0;
        for page in nav.order.into_iter().flatten().filter(|v| {
            matches!(
                v,
                Page::Todo
                    | Page::Clipboard
                    | Page::Favorites
                    | Page::Devices
                    | Page::Disk
                    | Page::Settings
            )
        }) {
            pages[n] = page;
            n += 1;
        }
        let (y, mut animating) = ui.header(
            w,
            &pages[..n],
            nav.selected,
            &mut self.indicator,
            self.motion,
            now,
        );
        let mut area = r(0., y, w, h - y);
        let mut faded = false;
        if let Some((start, entry)) = &self.entry {
            let t = now.saturating_duration_since(*start).as_secs_f64() * 1000.
                / f64::from(entry.milliseconds);
            if t < 1. && self.motion {
                let left = 1. - mori_workspace_ease_v1(0, t) as f32;
                let opacity = 1. - left * (1. - entry.opacity_percent as f32 / 100.);
                area.x += entry.shift as f32 * left;
                faded = ui.c.begin_fade(area, opacity);
                animating = true;
            } else {
                self.entry = None;
            }
        }
        if self.error.is_some() {
            area.h -= 26.;
        }
        if let Some(alarm) = self.alarm.as_ref().filter(|v| v.at <= planner::now()) {
            let bar = r(24., y, w - 48., 36.);
            ui.c.round(bar, 10., p.selected);
            ui.hit(Action::Alarm, bar, 10.);
            ui.c.text(
                r(bar.x + 12., bar.y, bar.w - 44., 36.),
                &if self.alarm_count > 1 {
                    format!("{} 条待办提醒    {}", self.alarm_count, alarm.title)
                } else {
                    format!("待办提醒    {}", alarm.title)
                },
                14.,
                600,
                p.action,
            );
            ui.c.icon(
                "arrow",
                bar.x + bar.w - 19.,
                bar.y + 18.,
                16.,
                Some(p.action),
            );
            area.y += 40.;
            area.h -= 40.;
        }
        if self.route.page == Page::Files {
            self.devices(&mut ui, area)
        } else if self.route.page == Page::Disk {
            self.disk.draw(
                &mut ui,
                area,
                self.edit_focused,
                self.motion,
                now,
            );
            animating |= self.disk.animating;
        } else if self.route.page == Page::Settings {
            animating |= self.settings(&mut ui, area, now)
        } else if self.images() {
            animating |= self.images_draw(&mut ui, area, now);
        } else if self.is_records() {
            self.records.settings_moving = false;
            self.draw_records(&mut ui, area);
            animating |= self.records.settings_moving;
        } else {
            self.checklists.animating = false;
            self.tasks(&mut ui, area, now);
            animating |= self.checklists.animating || ui.inputs.todo_motion.active;
        }
        if faded {
            ui.c.end_popup()
        }
        if self.route.page == Page::Todo || self.file_mode() || self.images() {
            let bounds = r(0., 32., w, h - 32.);
            self.photos.overlay(&mut ui, bounds);
        }
        let form = self.editing_fav() || self.panel.as_ref().is_some_and(|p| !p.floating_menu());
        let menu = self.panel.as_ref().and_then(Panel::menu_session);
        // Closing a dialog releases its controls and text immediately. Only
        // the neutral dimmer persists, so a reversal can't replay old data.
        let (shade, shading) =
            self.backdrop
                .frame(if form { 1. } else { 0. }, now, self.motion, 132.);
        if shade > 0. {
            let alpha = shade * if p.dark { 0.52 } else { 0.39 };
            ui.c.round_a(r(0., 0., w, h), 0., 0, alpha);
            // Native children sit above Direct2D. Match the fading scrim
            // rather than revealing a bright rectangle in the first frame.
            if !form {
                if let Some(tint) = &mut ui.inputs.edit_tint {
                    *tint = crate::graphics::blend(*tint, 0, alpha);
                }
            }
        }
        let modal_alpha = self.modal_motion.open(form, self.motion, now, 0.145);
        let menu_alpha = self.menu_motion.menu(menu, self.motion, now);
        // A native EDIT must not fade out of step with the paper beneath it.
        let input_open =
            self.editing_fav() || self.panel.as_ref().is_some_and(|p| p.text.is_some());
        let raised = !input_open
            && menu.is_none()
            && modal_alpha.is_some_and(|t| ui.c.begin_fade(r(0., 0., w, h), 0.78 + 0.22 * t));
        if self.editing_fav() {
            animating |= self.favorite_editor(
                &mut ui,
                r(
                    0.,
                    32.,
                    w,
                    h - 32. - if self.error.is_some() { 31. } else { 0. },
                ),
                now,
            );
        }
        let status = self.link_status();
        let connected = self.peer.as_ref().is_some_and(|s| s.connected());
        if let Some(panel) = &mut self.panel {
            panel.refresh_device_status(status, connected);
            panel.advance_rule(now, self.motion);
            panel.opening = menu_alpha.map_or(1., |t| 0.72 + 0.28 * t);
            panel.draw(
                &mut ui,
                r(
                    0.,
                    32.,
                    w,
                    h - 32. - if self.error.is_some() { 31. } else { 0. },
                ),
            );
        }
        if raised {
            ui.c.end_popup()
        }
        animating |= shading
            || (!input_open && modal_alpha.is_some())
            || menu_alpha.is_some()
            || hover_motion
            || self
                .panel
                .as_ref()
                .is_some_and(|p| p.clock_animating() || p.rule_animating());
        if let Some(e) = self.error {
            ui.c.center(r(10., h - 34., w - 20., 26.), e, 14., 500, p.danger)
        }
        if inputs
            .focus
            .is_some_and(|a| !inputs.areas.iter().any(|x| x.0 == a))
        {
            inputs.focus = None;
        }
        animating |= inputs.segment_moving();
        animating |= inputs.placements.end();
        animating |= inputs.resolve_wheel_hover(self.panel.is_none() && self.is_records());
        self.controls = inputs;
        animating || theme_motion
    }
}
