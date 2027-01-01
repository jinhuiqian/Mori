//! A small in-window menu or editor. Actions capture stable identities,
//! not row indices that may change while a worker reply is in flight.
use super::{
    planner::{Attachment, Change, Rule, RuleEdit, Target},
    *,
};
use std::path::PathBuf;
mod category;
mod connection;
mod labels;
pub(super) use labels::LabelAction;
mod menu;
mod reminders;
mod routines;
mod timing;
pub(super) use timing::TimeButton;

type Click = Box<dyn FnOnce(&mut App, String)>;
pub type Pick = Box<dyn FnOnce(&mut App, Vec<PathBuf>)>;
type SaveCopy = Box<dyn FnOnce(&mut App, documents::SaveTarget)>;
pub enum Intent {
    CheckRelease,
    TryLauncher,
    Deck(Box<store::island::Answer>),
    DiskFolder,
    Picture(history::Open),
    OcrSaved(u64, bool),
    DragPicture(String, Vec<u8>),
    Pins(bool),
    Bindings(settings::Bindings),
    RetrySelection,
    DefaultScreenKeys,
    NotificationAccess,
    InboxFolder(String),
    PanelPicture,
    RemovalTimer,
    TransferReceipt(u128, &'static str),
    CopyRecord(usize),
    CopyBatch(String),
    CopyFavoriteFiles(library::FileCopy),
    CopyPrivate(library::PrivateCopy),
    System(&'static str),
    SaveCopy(String, SaveCopy),
    Pick {
        multi: bool,
        title: Option<String>,
        then: Pick,
    },
    Copy(String, bool),
    CaptureSaved(u64, Option<&'static str>),
    CopyTask(String, Day, String),
    CopyTaskImage(Box<photos::CopyImage>, photos::Copied),
    RefreshTaskPicture(String),
    PhoneFile(clip::Write, std::sync::Arc<link::gallery::TempFile>),
    PhoneFiles(u64, link::gallery::Prepared),
    Open(String, bool),
    File(PathBuf, bool),
    Folder(PathBuf),
}
pub struct Panel {
    session: u64,
    pub title: String,
    pub task_attachment: Option<(Attachment, bool)>,
    pub(super) clip_target: Option<records::ClipTarget>,
    pub anchor: Option<R>,
    pub(super) return_focus: Option<Action>,
    pub(super) opening: f32,
    confirm: bool,
    pub(super) resume_inline: bool,
    save_copy: bool,
    comparison: Option<Box<editing::Conflict>>,
    pub description: Option<String>,
    review: Vec<(String, String)>,
    review_space: Option<String>,
    review_banner: Option<String>,
    review_caution: bool,
    pub text: Option<String>,
    pub scroll: f32,
    pub sensitive: bool,
    fixed: Option<routines::Layout>,
    timing: Option<timing::Timing>,
    labels: Option<labels::Labels>,
    pub saving_details: bool,
    category: Option<category::CategoryEdit>,
    return_labels: Option<(Box<Panel>, String)>,
    back_rule: Option<RuleEdit>,
    pub cast: Option<(u64, String)>,
    pub pairing: Option<String>,
    reminders: Option<reminders::Sheet>,
    connection: Option<connection::Connection>,
    device_parent: Option<Box<Panel>>,
    entries: Vec<(String, Click)>,
}
impl Panel {
    pub fn choice_name(&self, i: usize) -> String {
        if self.sensitive {
            return format!("第 {} 项", i + 1);
        }
        self.entries
            .get(i)
            .map_or_else(String::new, |(name, _)| name.chars().take(80).collect())
    }
    #[cfg(test)]
    pub fn entry_index(&self, label: &str) -> usize {
        self.entries
            .iter()
            .position(|v| v.0.starts_with(label))
            .unwrap_or_else(|| panic!("missing {label}"))
    }
    pub(super) fn input_session(&self) -> Option<u64> {
        self.text.as_ref().map(|_| self.session)
    }
    pub(super) fn person_input(&self) -> bool {
        self.text.is_some() && self.title == "关联人"
    }
    // Row menus may contain obsolete indices. Editors use a stable task ID
    // and perform conflict checks on save. Pairing belongs to the device.
    pub(super) fn independent_of_rows(&self) -> bool {
        self.text.is_some()
            || self.resume_inline
            || self.save_copy
            || self.cast.is_some()
            || self.connection.is_some()
            || self.device_parent.is_some()
            || self.timing.is_some()
            || self.is_reminder_list()
            || self.return_labels.is_some()
    }
    pub fn new(title: impl Into<String>) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            session: NEXT.fetch_add(1, Ordering::Relaxed),
            title: title.into(),
            task_attachment: None,
            clip_target: None,
            anchor: None,
            return_focus: None,
            opening: 1.,
            confirm: false,
            resume_inline: false,
            save_copy: false,
            comparison: None,
            description: None,
            review: vec![],
            review_space: None,
            review_banner: None,
            review_caution: false,
            text: None,
            entries: vec![],
            scroll: 0.,
            sensitive: false,
            fixed: None,
            timing: None,
            labels: None,
            saving_details: false,
            category: None,
            return_labels: None,
            back_rule: None,
            cast: None,
            pairing: None,
            reminders: None,
            connection: None,
            device_parent: None,
        }
    }
    pub fn add(
        &mut self,
        title: impl Into<String>,
        click: impl FnOnce(&mut App, String) + 'static,
    ) {
        self.entries.push((title.into(), Box::new(click)))
    }
    pub fn input(
        title: impl Into<String>,
        text: String,
        save: impl FnOnce(&mut App, String) + 'static,
    ) -> Self {
        let mut panel = Self::new(title);
        panel.text = Some(text);
        panel.add("保存", save);
        panel
    }
    pub(super) fn input_action(&mut self, label: &str) {
        self.entries[0].0 = label.to_owned();
    }
    pub fn confirm(
        title: impl Into<String>,
        label: &str,
        run: impl FnOnce(&mut App) + 'static,
    ) -> Self {
        let mut panel = Self::new(title);
        panel.confirm = true;
        panel.add(label, move |a, _| run(a));
        panel.add("取消", |_, _| {});
        panel
    }
    pub(super) fn keep_inline_editor(&mut self) {
        self.resume_inline = true;
        self.entries[1].0 = "继续编辑".into();
    }
    pub(super) fn save_copy(
        title: &str,
        description: &str,
        comparison: Option<Box<editing::Conflict>>,
        accept: impl FnOnce(&mut App) + 'static,
    ) -> Self {
        let mut panel = Self::confirm(title, "另存为新待办", accept);
        panel.description = Some(description.into());
        panel.save_copy = true;
        panel.comparison = comparison;
        panel.entries[1].0 = "继续编辑".into();
        panel
    }
    pub fn recycle(
        title: String,
        banner: String,
        caution: bool,
        footer: String,
        entries: Vec<(String, String)>,
        reveal: Option<PathBuf>,
        run: impl FnOnce(&mut App) + 'static,
    ) -> Self {
        let mut p = Self::confirm(title, "移入回收站", run);
        p.review_banner = Some(banner);
        p.review_caution = caution;
        p.review_space = Some(footer);
        p.review = entries;
        if let Some(path) = reveal {
            p.add("打开位置", move |a, _| {
                a.intent = Some(Intent::File(path, true));
            });
        }
        p
    }
    pub(super) fn floating_menu(&self) -> bool {
        self.anchor.is_some() && self.device_parent.is_none()
    }
    pub(super) fn menu_session(&self) -> Option<u64> {
        self.anchor.map(|_| self.session)
    }
    pub fn draw(&mut self, ui: &mut Ui, b: R) {
        if let Some(parent) = self.device_parent.as_mut() {
            let hot = ui.inputs.hot.take();
            let focus = ui.inputs.focus.take();
            parent.draw(ui, b);
            if let Some(more) = parent.connection.as_ref().and_then(|c| c.more) {
                if let Some((_, rect)) = ui
                    .inputs
                    .areas
                    .iter()
                    .find(|(a, _)| *a == Action::Choice(more))
                {
                    self.anchor = Some(*rect);
                }
            }
            ui.inputs.hot = hot;
            ui.inputs.focus = focus;
        }
        let p = ui.p;
        ui.inputs.areas.clear();
        ui.inputs.edit = None;
        ui.inputs.excerpt = None;
        ui.inputs.edit_tint = None;
        ui.inputs.edit_hint = None;
        ui.inputs.areas.push((Action::ClosePanel, b));
        if let Some(anchor) = self.anchor {
            self.popup(ui, b, anchor);
            return;
        }
        if self.confirm && matches!(self.entries.len(), 2 | 3) {
            self.confirmation(ui, b);
            return;
        }
        if let Some(reminders) = &self.reminders {
            reminders.draw(ui, b, &mut self.scroll);
            return;
        }
        if let Some(panel) = &self.connection {
            panel.draw(ui, b, &self.title, &self.entries, &mut self.scroll);
            return;
        }
        if let Some(edit) = self.category.as_ref() {
            edit.draw(
                ui,
                b,
                self.text.as_deref().unwrap_or_default(),
                self.saving_details,
            );
            return;
        }
        if let Some(clock) = self.timing.as_mut() {
            clock.draw(ui, b, self.text.as_deref().unwrap_or_default());
            return;
        }
        if self.labels.is_some() {
            self.draw_labels(ui, b);
            return;
        }
        if let Some(layout) = self.fixed.as_mut() {
            layout.draw(
                ui,
                b,
                &self.title,
                &mut self.scroll,
                self.text.as_deref().unwrap_or_default(),
            );
            return;
        }
        let phone = self.text.is_some() && self.title == "手机名称";
        let brief = self.person_input() || phone;
        let width = (b.w - 48.).min(if brief {
            400.
        } else if self.text.is_some() {
            520.
        } else {
            376.
        });
        let note = self.description.as_deref().filter(|_| phone);
        let scale = ui.c.text_scale();
        let note_h = note
            .map_or(0., |s| {
                let n =
                    ui.c.wrapped_lines(s, width - 36., 13., 400)
                        .unwrap_or(2)
                        .clamp(1, 3);
                (19. * scale).ceil() * n as f32 + 8.
            })
            .min((b.h - 179. - (46. * scale)).max(0.));
        let content = if brief {
            (46. * ui.c.text_scale()).ceil().max(46.) + 12.
        } else if self.text.is_some() {
            136.
        } else {
            0.
        };
        let extent = if brief {
            40.
        } else {
            self.entries.len() as f32 * 40.
        };
        let height = (extent + content + note_h + 69.).min(b.h - 20.);
        let top = b.mid().1 - height / 2.;
        let left = b.mid().0 - width / 2.;
        let card = r(left, top, width, height);
        ui.layer(4, card, 16., p.ink);
        ui.inputs.areas.push((Action::PanelBody, card));
        ui.c.text(
            r(left + 18., top + 10., width - 68., 34.),
            &self.title,
            16.,
            600,
            p.ink,
        );
        let close = r(left + width - 44., top + 8., 34., 34.);
        ui.hit(Action::ClosePanel, close, 9.);
        ui.c.icon("close", close.mid().0, close.mid().1, 16., Some(p.muted));
        let mut y = top + 53.;
        if let Some(t) = note.filter(|_| note_h > 8.) {
            ui.c.label(
                r(left + 18., y, width - 36., note_h - 5.),
                t,
                13.,
                400,
                p.muted,
                false,
                3,
            );
            y += note_h;
        }
        if self.text.is_some() {
            let field = r(
                left + 16.,
                y,
                width - 32.,
                (height - 113. - note_h).min(content - 12.).max(22.),
            );
            ui.c.rim(
                field,
                10.,
                if self.sensitive { p.danger } else { p.action },
                1.,
            );
            ui.inputs.edit = Some(field.inset(10.));
            ui.inputs.areas.push((Action::Edit, field));
            y += field.h + 12.;
            if brief {
                let label = self.entries[0].0.as_str();
                let save_w = (ui.c.measure(label, 14., 600) + 24.).max(80.).min(width - 32.);
                let save = r(left + width - 16. - save_w, y, save_w, 36.);
                if phone {
                    if let Some((name, _)) = self.entries.get(1) {
                        let restore = r(left + 16., y, (width - save_w - 44.).max(1.), 36.);
                        ui.hit(Action::Choice(1), restore, 8.);
                        ui.c.text(restore, name, 13., 500, p.action);
                    }
                }
                ui.c.round(save, 9., p.accent);
                ui.hit(Action::Choice(0), save, 9.);
                ui.c.center(save, label, 14., 600, 0xffffff);
                return;
            }
        }
        let list = r(left + 10., y, width - 20., top + height - y - 12.);
        let max = (extent - list.h).max(0.);
        self.scroll = self.scroll.clamp(0., max);
        ui.inputs.max_scroll = max;
        ui.c.clip(list);
        for (i, (label, _)) in self.entries.iter().enumerate() {
            let start = y + i as f32 * 40. - self.scroll;
            let bottom = (start + 38.).min(y + list.h);
            if bottom <= y || start >= y + list.h {
                continue;
            }
            let rect = r(list.x, start, list.w, 38.);
            if self.text.is_some() && i == 0 {
                ui.c.round(rect, 9., p.selected)
            }
            ui.hit(
                Action::Choice(i),
                r(list.x, start.max(y), list.w, bottom - start.max(y)),
                9.,
            );
            let color = if label.starts_with("删除") || label.starts_with("清空") {
                p.danger
            } else if label.starts_with('✓') || self.text.is_some() && i == 0 {
                p.action
            } else {
                p.ink
            };
            ui.c.text(
                r(rect.x + 11., rect.y, rect.w - 22., rect.h),
                label,
                14.,
                500,
                color,
            );
        }
        if max > 0. {
            let h = (list.h * list.h / extent).max(14.);
            ui.c.round_a(
                r(
                    list.x + list.w - 3.,
                    list.y + (list.h - h) * self.scroll / max,
                    3.,
                    h,
                ),
                1.5,
                p.muted,
                0.6,
            )
        }
        ui.c.pop();
    }
}
pub fn time(raw: &str) -> Option<i32> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Some(-1);
    }
    let (h, m) = raw.split_once([':', '：'])?;
    let h = h.parse::<u32>().ok()?;
    let m = m.parse::<u32>().ok()?;
    if h >= 24 || m >= 60 {
        return None;
    }
    Some((h * 60 + m) as i32)
}

impl App {
    pub fn sync_device(&self) -> &str {
        let name = self.book.label();
        if self.book.current.is_empty() || name.trim().is_empty() {
            "手机"
        } else {
            name
        }
    }
    pub fn sync_scope(&self) -> mori_workspace::deletion::Scope {
        self.stream_scope(self.route.page == Page::Clipboard)
    }
    fn stream_scope(&self, history: bool) -> mori_workspace::deletion::Scope {
        use mori_workspace::deletion::Scope;
        if (!self.paired || self.book.requires_consent()) && !self.book.other_phones {
            Scope::Local
        } else if let Some(server) = self.peer.as_ref() {
            if server.failed() {
                Scope::Paused
            } else if !server.connected() {
                Scope::Offline
            } else if server.sync_paused(history) {
                Scope::Paused
            } else {
                Scope::Shared
            }
        } else if self.paired
            && self.link_allowed
            && !self.sync_session.suspended
            && !self.sync_session.failed
        {
            Scope::Offline
        } else {
            Scope::Paused
        }
    }
    pub fn deletion_scope(&self, subject: mori_workspace::deletion::Subject) -> String {
        use mori_workspace::deletion::Subject;
        let scope = self.stream_scope(matches!(subject, Subject::Clips | Subject::AllClips));
        if self.book.other_phones {
            return scope.describe_phones(subject);
        }
        scope.describe(self.sync_device(), subject, true)
    }
    pub(super) fn confirm_task_delete(&mut self, id: String, revision: u64) {
        use mori_workspace::deletion::Subject;
        if self.busy || self.switching {
            return;
        }
        let snapshot = self.plan.files.get(&id).cloned().unwrap_or_default();
        let mut description = self.deletion_scope(if snapshot.is_empty() {
            Subject::Task
        } else {
            Subject::TaskWithFiles
        });
        if let Some(row) = self
            .items
            .iter()
            .find(|row| row.id == id && row.revision == revision)
        {
            let mut chars = row
                .text
                .trim()
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c });
            let mut label = chars.by_ref().take(24).collect::<String>();
            if chars.next().is_some() {
                label.push('…')
            }
            if !label.is_empty() {
                description = format!("「{label}」\n{description}");
            }
        }
        let device = self.book.current.clone();
        let editing = self.editing.as_ref().is_some_and(|edit| edit.id == id);
        let mut p = Panel::confirm("删除待办？", "删除", move |a| {
            if a.route.page == Page::Todo
                && device == a.book.current
                && a.items.iter().any(|row| {
                    row.id == id && row.revision == revision && !row.routine && !row.repeated
                })
            {
                a.request(Command::Delete(id, revision, snapshot))
            } else {
                a.error = Some("待办已变化，请重新打开。")
            }
        });
        if editing {
            p.resume_inline = true;
        }
        p.description = Some(description);
        self.panel = Some(p)
    }
    pub fn panel_action(&mut self, a: Action) {
        self.error = None;
        match a {
            Action::ClosePanel => {
                if let Some(p) = self.panel.take() {
                    if let Some(parent) = p.device_parent {
                        self.panel = Some(*parent);
                    } else if let Some(rule) = p.back_rule {
                        self.edit_rule(rule)
                    } else if let Some((back, _)) = p.return_labels {
                        self.panel = Some(*back)
                    }
                }
            }
            Action::Labels(op) => self.label_action(op),
            Action::Clock(button) => self.time_button(button),
            Action::Choice(i)
                if self
                    .panel
                    .as_mut()
                    .and_then(|p| p.fixed.as_mut())
                    .is_some_and(|layout| layout.toggle(i, self.motion)) => {}
            Action::Choice(i) if self.panel.as_ref().is_some_and(|p| p.category.is_some()) => {
                self.category_choice(i)
            }
            Action::Choice(i) if self.panel.as_ref().is_some_and(|p| p.labels.is_some()) => {
                self.label_action(if i == 0 {
                    LabelAction::Save
                } else {
                    LabelAction::Toggle(i - 1)
                });
            }
            Action::Choice(i)
                if self.panel.as_ref().is_some_and(|p| {
                    p.connection
                        .as_ref()
                        .is_some_and(|v| v.targets.iter().any(|(slot, _)| *slot == i))
                }) =>
            {
                let Some(view) = self.panel.as_mut().and_then(|p| p.connection.as_mut()) else {
                    return;
                };
                view.more = Some(i);
                let Some((_, id)) = view.targets.iter().find(|(slot, _)| *slot == i).cloned()
                else {
                    return;
                };
                let mut menu = self.device_options(id);
                if let Some((_, anchor)) = self.controls.areas.iter().find(|v| v.0 == a) {
                    menu.place_at(*anchor);
                }
                menu.device_parent = self.panel.take().map(Box::new);
                self.panel = Some(menu);
            }
            Action::Choice(_)
                if self.busy && self.panel.as_ref().is_some_and(Panel::is_reminder_list) => {}
            Action::Choice(i) => {
                if let Some(panel) = self.panel.take() {
                    let from_list = panel.is_reminder_list() && self.alarm_count > 1;
                    if let Some((_, run)) = panel.entries.into_iter().nth(i) {
                        run(self, panel.text.unwrap_or_default());
                        if from_list && self.busy && self.panel.is_none() {
                            self.show_reminders(panel.scroll);
                        }
                        if let Some((mut back, name)) = panel.return_labels {
                            if i == 0 && self.busy {
                                back.forget_in_dialog(&name)
                            }
                            self.panel = Some(*back);
                        }
                    }
                }
            }
            Action::Tools if self.is_records() => self.record_menu(None),
            Action::Tools => self.plan_menu(),
            Action::Options(i) => self.task_menu(i),
            _ => {}
        }
        self.controls.down = None;
        self.controls.hot = None;
        self.controls.areas.clear();
        self.controls.focus = None;
    }
    pub fn save_copy(
        &mut self,
        name: String,
        then: impl FnOnce(&mut App, documents::SaveTarget) + 'static,
    ) {
        self.intent = Some(Intent::SaveCopy(name, Box::new(then)))
    }
    pub fn pick(&mut self, multi: bool, then: impl FnOnce(&mut App, Vec<PathBuf>) + 'static) {
        self.intent = Some(Intent::Pick {
            multi,
            title: None,
            then: Box::new(then),
        })
    }
    pub(super) fn new_label(&mut self) {
        self.panel = Some(Panel::input("新建标签", String::new(), |a, s| {
            let name = s.trim();
            if a.plan.labels.iter().any(|label| label == name) {
                a.error = Some("已有同名标签");
            } else {
                a.request(Command::Plan(Change::Label(name.to_owned(), true)))
            }
        }))
    }
    pub(super) fn forget_label(&mut self, name: String) {
        self.panel = Some(Panel::confirm(
            format!("从全部待办移除「{name}」？"),
            "删除标签",
            move |a| a.request(Command::Plan(Change::Label(name, false))),
        ))
    }
    pub(super) fn copy_task(&mut self, i: usize) {
        if self.busy || self.route.page != Page::Todo {
            return;
        }
        if let Some(row) = self.items.get(i) {
            if let Some(file) = self.picture_task(i) {
                if !self.local_attachment(file) {
                    self.error = Some(if self.paired {
                        "图片还在同步。"
                    } else {
                        "本机缺少图片。"
                    });
                    return;
                }
                let request = photos::CopyImage {
                    device: self.book.current.clone(),
                    row: row.id.clone(),
                    day: row.day,
                    photo: photos::Photo::from(file),
                    guard: clip::Write::begin(),
                };
                if !self
                    .worker
                    .send(Command::Photo(photos::Job::Copy(Box::new(request))))
                {
                    self.error = Some("图片暂时无法复制。");
                }
                return;
            }
            let text = mori_workspace::markup::parse(&row.text).plain();
            if !text.is_empty() {
                self.intent = Some(Intent::CopyTask(row.id.clone(), row.day, text))
            }
        }
    }
    pub(super) fn row_context(&mut self, i: usize) {
        self.row_menu(i, true)
    }
    pub fn task_menu(&mut self, i: usize) {
        self.row_menu(i, false)
    }
    fn row_menu(&mut self, i: usize, context: bool) {
        let Some(row) = self.items.get(i) else { return };
        let mut p = Panel::new(row.text.lines().next().unwrap_or("待办"));
        let id = row.id.clone();
        let day = row.day;
        if let Some(original) = self.plan.conflicts.get(&id).and_then(|key| {
            self.items
                .iter()
                .find(|item| &item.id == key && !item.routine)
        }) {
            let command = Command::RestoreTaskText {
                original: original.id.clone(),
                original_revision: original.revision,
                copy: id.clone(),
                copy_revision: row.revision,
            };
            p.add("恢复这份文字", move |app, _| {
                let mut confirm =
                    Panel::confirm("恢复到原待办？", "恢复文字", move |app| {
                        app.request(command);
                    });
                confirm.description =
                    Some("原待办当前的文字会留在这份副本里，日期、提醒和附件不变。".into());
                app.panel = Some(confirm);
            });
        }
        if context {
            let key = id.clone();
            p.add("标签与关联人", move |a, _| {
                if let Some(n) = a.items.iter().position(|v| v.id == key && v.day == day) {
                    a.row_details(n)
                }
            });
            let key = id.clone();
            p.add(
                if self.picture_task(i).is_some() {
                    "复制图片"
                } else {
                    "复制"
                },
                move |a, _| {
                    if let Some(n) = a.items.iter().position(|v| v.id == key && v.day == day) {
                        a.copy_task(n)
                    }
                },
            );
        }
        if row.routine {
            let Some(rule) = self.plan.rule(&id, day) else {
                return;
            };
            let t = rule.target(day);
            let d = self.plan.record(&id, day);
            let skipped = d.is_some_and(|x| x.action == "skip");
            let old = d.map_or(String::new(), |s| s.note.clone());
            let note = t.clone();
            p.add(
                if old.is_empty() {
                    "添加当天备注"
                } else {
                    "修改当天备注"
                },
                move |a, _| {
                    a.panel = Some(Panel::input("当天备注", old, move |a, s| {
                        a.request(Command::Plan(Change::Note(note, s)))
                    }))
                },
            );
            p.add(
                if skipped {
                    "恢复当天"
                } else {
                    "跳过当天"
                },
                move |a, _| a.resolve(t, if skipped { "pending" } else { "skip" }, 0),
            );
            let mut r = rule.clone();
            r.effective = day.iso();
            p.add("编辑固定待办", move |a, _| a.rule_editor(r));
        }
        let parent = if row.routine {
            planner::attachment_key(&id, day)
        } else {
            id.clone()
        };
        let routine = row.routine;
        let target = Target {
            id: id.clone(),
            day,
            version: row.version.clone(),
        };
        p.add("添加附件", move |a, _| {
            a.pick(true, move |a, paths| {
                a.request(Command::Plan(if routine {
                    Change::DayFiles(target, paths)
                } else {
                    Change::Files(parent, paths)
                }))
            })
        });
        // A visible time chip is the direct editor. Keep the menu path on
        // untimed or compact rows where the chip does not fit.
        if !self
            .controls
            .areas
            .iter()
            .any(|(a, _)| *a == Action::TaskTime(i))
        {
            let schedule = timing::Schedule::from_item(row);
            p.add("安排时间", move |a, _| a.open_schedule(schedule));
        }
        if !row.routine && !row.repeated {
            let version = row.revision;
            p.add("删除", move |a, _| a.confirm_task_delete(id, version));
        }
        self.panel = Some(p)
    }
    fn local_attachment(&self, file: &Attachment) -> bool {
        self.book.root(&self.disk.profile).is_ok_and(|root| {
            let [path, _] = documents::attachment_paths(&root, &file.id);
            documents::regular(&path) && std::fs::metadata(path).is_ok_and(|m| m.len() == file.size)
        })
    }
    pub(super) fn inspect_attachment(&mut self, file: Attachment) {
        if self.busy || !self.plan.current_file(&file) {
            return;
        }
        if !self.local_attachment(&file) {
            self.error = Some(if self.paired {
                "等待下载到本机"
            } else {
                "本机缺少文件"
            });
            return;
        }
        if photos::previewable(&file) {
            let photo = photos::Photo::from(&file);
            if self
                .worker
                .send(Command::Photo(photos::Job::Load(photo.clone(), true)))
            {
                self.photos.open(photo, file);
                self.controls = Controls::default();
            } else {
                self.error = Some("图片暂时无法读取。")
            }
            return;
        }
        if !documents::previewable(&file.name) {
            if documents::viewable(&file.name) {
                self.attachment_action(file, attachments::Tool::Open);
                return;
            }
            self.attachment(file);
            return;
        }
        match self.book.root(&self.disk.profile) {
            Ok(root) => {
                let [path, _] = documents::attachment_paths(&root, &file.id);
                self.inspect(
                    inspector::Origin::Task(file.clone()),
                    path,
                    file.name,
                    file.size,
                    Some(file.sha),
                );
            }
            Err(e) => self.error = Some(e),
        }
    }
    pub(super) fn attachment(&mut self, file: Attachment) {
        use attachments::Tool;
        if self.busy || !self.plan.current_file(&file) {
            return;
        }
        let mut p = Panel::new(file.name.clone());
        let local = self.local_attachment(&file);
        p.task_attachment = Some((file.clone(), local));
        // Tapping the attachment already previews or opens the file.
        for tool in [Tool::Save, Tool::Delete] {
            if !local && tool == Tool::Save {
                continue;
            }
            let file = file.clone();
            p.add(tool.label(), move |a, _| a.attachment_action(file, tool))
        }
        self.panel = Some(p);
    }
    pub(super) fn attachment_action(&mut self, file: Attachment, op: attachments::Tool) {
        use attachments::Tool;
        if self.busy || !self.plan.current_file(&file) {
            return;
        }
        match op {
            Tool::Open => self.request(Command::OpenFile(file)),
            Tool::Save => self.save_copy(file.name.clone(), move |a, path| {
                if a.route.page == Page::Todo && a.plan.current_file(&file) {
                    a.request(Command::SaveFile(file, path))
                }
            }),
            Tool::Delete => {
                let description =
                    self.deletion_scope(mori_workspace::deletion::Subject::Attachment);
                let device = self.book.current.clone();
                let name = file.name.clone();
                let mut p = Panel::confirm("删除附件？", "删除附件", move |a| {
                    if a.route.page == Page::Todo
                        && a.book.current == device
                        && a.plan.current_file(&file)
                    {
                        a.request(Command::Plan(Change::RemoveFile(file)))
                    } else {
                        a.error = Some("附件已变化，请重新打开。")
                    }
                });
                p.description = Some(format!("{description}\n{name}"));
                self.panel = Some(p);
            }
        }
    }
    pub fn resolve(&mut self, t: Target, status: &'static str, due: i64) {
        let at = planner::now() + if status == "snooze" { 600000 } else { 0 };
        self.request(Command::Plan(Change::Resolve(t, status, due, at, None)))
    }
}
