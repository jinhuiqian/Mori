mod drag;
use super::*;
pub(super) use drag::{row_index, TaskDrag};
use std::path::PathBuf;
/// A click outside an in-place edit is replayed only for the same task
/// revision after saving. Sorting, sync and profile changes can move rows.
pub(super) struct AfterSave {
    action: Action,
    pub(super) arrival: Option<quick::Arrival>,
    owner: String,
    row: Option<(String, Day, u64)>,
}
// Only the fields that this editor can change take part in a conflict.
// A device can complete the task or update its labels while the user types.
pub(super) struct Original {
    pub text: String,
    pub day: Day,
    pub minute: i32,
    pub schedule: String,
    pub done: bool,
}
impl Original {
    pub fn read(row: &Item) -> Self {
        Self {
            text: row.text.replace("\r\n", "\n").replace('\n', "\r\n"),
            day: row.day,
            minute: row.minute,
            schedule: row.version.clone(),
            done: row.done,
        }
    }
}

/// Made from the latest row in the write transaction, not the UI's
/// potentially older projection. Only conflicting fields leave the worker.
pub(super) struct Conflict {
    pub title: &'static str,
    pub local: String,
    pub synced: String,
}

fn difference_excerpt(local: &str, synced: &str) -> (String, String) {
    use unicode_segmentation::UnicodeSegmentation;
    let left = local.graphemes(true).collect::<Vec<_>>();
    let right = synced.graphemes(true).collect::<Vec<_>>();
    let shared = left.iter().zip(&right).take_while(|(l, r)| l == r).count();
    let start = shared.saturating_sub(6);
    let render = |s: &[&str]| {
        let end = (start + 24).min(s.len());
        let body = s[start..end]
            .concat()
            .replace('\n', " / ")
            .replace('\t', "  ");
        format!(
            "{}{}{}",
            if start > 0 { "…" } else { "" },
            body,
            if end < s.len() { "…" } else { "" }
        )
    };
    (render(&left), render(&right))
}

impl Conflict {
    pub fn between(draft: &Draft, row: &Item, body: bool, schedule: bool) -> Box<Self> {
        let mut local = Vec::new();
        let mut synced = Vec::new();
        if body {
            let (mine, theirs) = difference_excerpt(
                &draft.title.trim().replace("\r\n", "\n"),
                &row.text.trim().replace("\r\n", "\n"),
            );
            local.push(mine);
            synced.push(theirs);
        }
        if schedule {
            let different_day = draft.day != row.day.iso();
            let time = |day: &str, minute: i32| {
                let clock = if minute < 0 {
                    "无提醒".to_string()
                } else {
                    draft::minute(minute)
                };
                if different_day {
                    format!("{day}  {clock}")
                } else {
                    clock
                }
            };
            local.push(time(&draft.day, draft.minute));
            synced.push(time(&row.day.iso(), row.minute));
        }
        if row.repeated {
            if local.is_empty() {
                local.push("单次待办".into());
            }
            synced.push("已设为重复待办".into());
        } else if row.done && schedule {
            synced.push("已完成".into());
        }
        let title = match (body, schedule, row.repeated) {
            (_, _, true) => "待办已改为重复任务",
            (true, true, _) => "文字和时间都有改动",
            (true, _, _) => "待办文字有改动",
            _ => "待办时间有改动",
        };
        Box::new(Self {
            title,
            local: local.join("\n"),
            synced: synced.join("\n"),
        })
    }
}

#[cfg(test)]
#[test]
fn long_change_identifies_the_differing_word_without_cutting_emoji() {
    let common = "前面的项目说明完全相同".repeat(16);
    let (a, b) = difference_excerpt(&format!("{common}👩‍💻提交"), &format!("{common}👩‍🔬校对"));
    assert!(a.starts_with('…') && a.ends_with("👩‍💻提交"));
    assert!(b.starts_with('…') && b.ends_with("👩‍🔬校对"));
    let (a, b) = difference_excerpt("审批", "审批完成");
    assert_eq!((a.as_str(), b.as_str()), ("审批", "审批完成"));
}

impl App {
    pub(super) fn recover_edit(&mut self, comparison: Option<Box<Conflict>>) {
        let Some(edit) = self.editing.as_ref() else {
            return;
        };
        let owner = self.book.current.clone();
        let id = edit.id.clone();
        let prior_action = self.after_save.take();
        let title = comparison
            .as_ref()
            .map_or("这条待办已被删除", |diff| diff.title);
        let note = if comparison.is_none() {
            "可另存当前文字和时间，原附件不会恢复。"
        } else {
            "另存只保留本机文字和时间，原待办和附件不变。"
        };
        self.controls = Controls::default();
        self.panel = Some(Panel::save_copy(title, note, comparison, move |a| {
            if a.switching
                || a.busy
                || a.book.current != owner
                || a.editing.as_ref().is_none_or(|v| v.id != id)
            {
                return;
            }
            if let Some(d) = a.draft.clone() {
                a.request(Command::AddEditCopy(d));
                if a.busy {
                    a.after_save = prior_action;
                }
            }
        }));
    }
    pub(super) fn leaving_edit(&self, a: Action) -> bool {
        self.route.page == Page::Todo
            && self.editing.is_some()
            && self.panel.is_none()
            && matches!(
                a,
                Action::Composer
                    | Action::Page(_)
                    | Action::Revise(_)
                    | Action::Options(_)
                    | Action::TaskDetails(_)
                    | Action::TaskTime(_)
                    | Action::TaskContext(_)
                    | Action::TaskCopy(_)
                    | Action::Toggle(_)
                    | Action::Pending
                    | Action::PendingDay(_)
                    | Action::PendingGroup(_)
                    | Action::Tools
                    | Action::ManageLabels
                    | Action::NewLabel
                    | Action::Filter
            )
    }
    fn edit_changed(&self) -> bool {
        self.editing.as_ref().is_some_and(|edit| {
            edit.original.text != self.input
                || edit.original.day != edit.day
                || edit.original.minute != edit.minute
        })
    }
    pub(super) fn cancel_edit(&mut self) {
        if self.busy || self.switching {
            return;
        }
        if !self.edit_changed() {
            self.finish_edit();
            return;
        }
        let Some(edit) = self.editing.as_ref() else {
            return;
        };
        let original = edit.original.clone();
        let owner = self.book.current.clone();
        let mut panel = Panel::confirm("放弃这次修改？", "放弃修改", move |app| {
            if app.busy || app.switching || app.book.current != owner {
                return;
            }
            if let Some(edit) = app
                .editing
                .as_ref()
                .filter(|edit| std::sync::Arc::ptr_eq(&edit.original, &original))
            {
                // Cancelling a reschedule returns to the original calendar
                // and its composer draft, not an empty destination day.
                let back = edit.composer_day;
                if app.selected != back {
                    app.selected = back;
                    app.reindex();
                }
                app.finish_edit();
            }
        });
        panel.keep_inline_editor();
        self.panel = Some(panel);
    }
    pub(super) fn save_before_click(&mut self, a: Action) -> bool {
        if self.editing.is_none() {
            return false;
        }
        if self.busy {
            return true;
        }
        if !self.edit_changed() {
            self.finish_edit();
            return false;
        }
        if self.draft.is_none() || self.input.trim().is_empty() {
            self.error = Some("请填写待办内容，或取消编辑。");
            return true;
        }
        let row = match a {
            Action::Revise(i)
            | Action::Toggle(i)
            | Action::Options(i)
            | Action::TaskDetails(i)
            | Action::TaskTime(i)
            | Action::PendingDay(i)
            | Action::TaskCopy(i)
            | Action::TaskContext(i) => {
                let Some(row) = self.items.get(i) else {
                    return true;
                };
                Some((row.id.clone(), row.day, row.revision))
            }
            _ => None,
        };
        self.activate(Action::Save);
        if self.busy {
            self.after_save = Some(AfterSave {
                action: a,
                arrival: None,
                owner: self.book.current.clone(),
                row,
            })
        }
        true
    }
    pub(super) fn resume_click(&mut self) -> Option<(Action, Option<quick::Arrival>)> {
        if self.busy {
            return None;
        }
        let click = self.after_save.take()?;
        if self.switching
            || self.error.is_some()
            || self.editing.is_some()
            || self.route.page != Page::Todo
            || self.book.current != click.owner
            || self.panel.is_some()
        {
            return None;
        }
        if let Some((id, day, revision)) = click.row {
            let idx = self
                .items
                .iter()
                .position(|r| r.id == id && r.day == day && r.revision == revision)?;
            if !self.visible.contains(&idx) {
                return None;
            }
            let action = match click.action {
                Action::Revise(_) => Action::Revise(idx),
                Action::Options(_) => Action::Options(idx),
                Action::TaskCopy(_) => Action::TaskCopy(idx),
                Action::TaskDetails(_) => Action::TaskDetails(idx),
                Action::TaskTime(_) => Action::TaskTime(idx),
                Action::PendingDay(_) => Action::PendingDay(idx),
                Action::TaskContext(_) => Action::TaskContext(idx),
                Action::Toggle(_) => Action::Toggle(idx),
                _ => return None,
            };
            return Some((action, None));
        }
        Some((click.action, click.arrival))
    }
}

pub fn format_text(
    text: &str,
    start: usize,
    end: usize,
    bullet: bool,
) -> Option<(usize, usize, String, usize, usize)> {
    // EDIT positions index UTF-16 units, including both halves of CRLF.
    let units = text.encode_utf16().collect::<Vec<_>>();
    if end > units.len() || start > end {
        return None;
    }
    if bullet {
        let left = units[..start]
            .iter()
            .rposition(|v| *v == 10)
            .map_or(0, |i| i + 1);
        let last = if end > start && units[end - 1] == 10 {
            end.saturating_sub(2).max(left)
        } else {
            end
        };
        let right = units[last..]
            .iter()
            .position(|v| *v == 13 || *v == 10)
            .map_or(units.len(), |i| last + i);
        let selected = String::from_utf16(&units[left..right]).ok()?;
        let remove = selected.split("\r\n").all(|s| s.starts_with("- "));
        let replacement = selected
            .split("\r\n")
            .map(|s| {
                if remove {
                    s.strip_prefix("- ").unwrap_or(s).into()
                } else if s.starts_with("- ") {
                    s.to_owned()
                } else {
                    format!("- {s}")
                }
            })
            .collect::<Vec<String>>()
            .join("\r\n");
        if start == end {
            let cursor = if remove {
                start.saturating_sub(2).max(left)
            } else {
                start + 2
            };
            return Some((left, right, replacement, cursor, cursor));
        }
        let next = left + replacement.encode_utf16().count();
        Some((
            left,
            right,
            replacement,
            if left == right { next } else { left },
            next,
        ))
    } else {
        let stars = [42, 42];
        let selected = String::from_utf16(&units[start..end]).ok()?;
        if selected.contains(['\n', '\r']) {
            return None;
        }
        if start >= 2 && units[start - 2..start] == stars && units.get(end..end + 2) == Some(&stars)
        {
            Some((start - 2, end + 2, selected, start - 2, end - 2))
        } else if selected.len() >= 4 && selected.starts_with("**") && selected.ends_with("**") {
            Some((
                start,
                end,
                selected[2..selected.len() - 2].into(),
                start,
                end - 4,
            ))
        } else {
            Some((start, end, format!("**{selected}**"), start + 2, end + 2))
        }
    }
}
impl App {
    /// Only line endings change when the raw body enters the Win32 editor.
    pub fn task_hit(&self, index: usize, x: f32, y: f32) -> Option<(usize, Option<String>)> {
        if self.route.page != Page::Todo
            || self.switching
            || self.busy
            || self.panel.is_some()
            || self.editing.is_some()
        {
            return None;
        }
        let item = self.items.get(index)?;
        let (pos, url) = self
            .controls
            .task_lines
            .iter()
            .find_map(|(i, body)| (*i == index).then(|| body.hit(x, y)).flatten())?;
        let link = url.and_then(|r| {
            if r.len() > 2048 {
                return None;
            }
            let units = item.text.encode_utf16().collect::<Vec<_>>();
            let value = String::from_utf16(units.get(r)?).ok()?;
            link::web(&value).map(str::to_owned)
        });
        // DWrite's source index is UTF-16 in the persisted body. Only bare
        // LF characters gain one code unit in the Win32 multiline editor.
        let mut previous = None;
        let mut caret = 0;
        for unit in item.text.encode_utf16().take(pos) {
            caret += 1 + usize::from(unit == 10 && previous != Some(13));
            previous = Some(unit);
        }
        Some((caret, link))
    }
    pub fn stage_files(&mut self, paths: Vec<PathBuf>) {
        if self.editing.is_some() || self.busy || self.switching {
            return;
        }
        if paths.is_empty() {
            return;
        }
        if self.photos.preparing {
            self.error = Some("正在添加附件，请稍后重试。");
            return;
        }
        if self.staged.len() + paths.len() > photos::DRAFT_ITEMS {
            self.error = Some(photos::DRAFT_LIMIT);
            return;
        }
        let used = self.calendar_drafts.retained_bytes()
            + self.staged.iter().map(|p| p.bytes.len()).sum::<usize>();
        self.error = None;
        self.photos.preparing = self
            .worker
            .send(Command::Photo(photos::Job::Files(paths, used)));
        if !self.photos.preparing {
            self.error = Some("暂时无法读取附件，请重试。");
        }
    }
    pub fn attachments(&mut self) {
        if self.route.page == Page::Todo && !self.busy && !self.switching && self.editing.is_none()
        {
            self.pick(true, |a, paths| a.stage_files(paths));
        }
    }
    pub fn unstage(&mut self, version: u64, index: usize) {
        if self.route.page != Page::Todo
            || self.busy
            || self.switching
            || self.editing.is_some()
            || self.draft_files.version != version
            || index >= self.staged.len()
        {
            return;
        }
        self.staged.remove(index);
        self.draft_files.reset();
        self.controls.down = None;
        self.controls.areas.clear();
        self.parse();
    }
    pub fn staged_menu(&mut self) {
        let revision = self.draft_files.version;
        if self.staged.is_empty() || self.busy || self.editing.is_some() {
            return;
        }
        let mut panel = Panel::new("待添加的文件");
        for (i, path) in self.staged.iter().enumerate() {
            let name = &path.name;
            panel.add(format!("移除  {name}"), move |app, _| {
                app.unstage(revision, i)
            });
        }
        self.panel = Some(panel)
    }
}
#[test]
fn edit_selection_preserves_surrogates_and_complete_lines() {
    assert_eq!(
        format_text("😀正文", 2, 2, true).unwrap(),
        (0, 4, "- 😀正文".into(), 4, 4)
    );
    assert_eq!(
        format_text("- 一\r\n二", 0, 6, true).unwrap().2,
        "- 一\r\n- 二"
    );
    assert_eq!(format_text("- 已有", 1, 1, true).unwrap().3, 0);
    let (a, b, text, x, y) = format_text("😀正文", 2, 4, false).unwrap();
    assert_eq!((a, b, text.as_str(), x, y), (2, 4, "**正文**", 4, 6));
    assert_eq!(format_text("😀**正文**", 4, 6, false).unwrap().2, "正文");
    assert_eq!(
        format_text("一\r\n二\r\n三", 0, 6, true).unwrap().2,
        "- 一\r\n- 二"
    );
}
