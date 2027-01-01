//! Native fixed-task manager. Actions carry a rule revision and a calendar
//! day. Reopening an edited day must not mutate historical occurrences.
use super::*;
use std::rc::Rc;
const DAYS: [&str; 7] = ["一", "二", "三", "四", "五", "六", "日"];

struct RevisionRow {
    title: String,
    summary: String,
    action: usize,
}
pub(super) struct RoutineRow {
    main: RevisionRow,
    badge: &'static str,
    future: Vec<RevisionRow>,
    expand: Option<usize>,
    fold: Fold,
}

#[derive(Default)]
pub(super) struct Fold {
    open: bool,
    start: Option<(Instant, f32)>,
    amount: f32,
}
impl Fold {
    fn flip(&mut self, motion: bool) {
        self.open = !self.open;
        self.start = motion.then(|| (Instant::now(), self.amount));
    }
    fn advance(&mut self, now: Instant, motion: bool) {
        let target = if self.open { 1. } else { 0. };
        if let Some((start, from)) = self.start.filter(|_| motion) {
            let t = now.saturating_duration_since(start).as_secs_f32() / 0.20;
            if t < 1. {
                self.amount = target + (from - target) * (1. - t).powi(3);
                return;
            }
        }
        self.amount = target;
        self.start = None;
    }
}
pub(super) enum Layout {
    Manager(Vec<RoutineRow>),
    Editor {
        mask: u8,
        date: String,
        minute: i32,
        existing: bool,
        enabled: bool,
        checks: usize,
        impact: String,
        affected: Vec<String>,
        fold: Fold,
    },
    Calendar {
        month: Day,
        selected: Day,
    },
}
impl Layout {
    pub(super) fn toggle(&mut self, i: usize, motion: bool) -> bool {
        let fold = match self {
            Self::Manager(rows) => rows
                .iter_mut()
                .find(|r| r.expand == Some(i))
                .map(|r| &mut r.fold),
            Self::Editor { fold, affected, .. } if i == 17 && !affected.is_empty() => Some(fold),
            _ => None,
        };
        if let Some(f) = fold {
            f.flip(motion);
            true
        } else {
            false
        }
    }
}
impl Panel {
    // Evaluate every fold against the same frame time. A second read of
    // the clock between sizing the dialog and painting its rows used to
    // expose a partially clipped label on the last frame.
    pub(in super::super) fn advance_rule(&mut self, now: Instant, motion: bool) {
        match &mut self.fixed {
            Some(Layout::Manager(rows)) => {
                for row in rows {
                    row.fold.advance(now, motion);
                }
            }
            Some(Layout::Editor { fold, .. }) => fold.advance(now, motion),
            _ => {}
        }
    }
    pub(in super::super) fn rule_animating(&self) -> bool {
        match &self.fixed {
            Some(Layout::Manager(rows)) => rows.iter().any(|r| r.fold.start.is_some()),
            Some(Layout::Editor { fold, .. }) => fold.start.is_some(),
            _ => false,
        }
    }
    pub(in super::super) fn editing_rule(&self) -> bool {
        matches!(&self.fixed, Some(Layout::Editor { .. }))
    }
}
fn summary(rule: &Rule) -> String {
    if !rule.enabled {
        return "已停用".into();
    }
    let mut s = schedule(rule.days);
    if rule.minute >= 0 {
        s.push_str(&format!(" · {} 提醒", draft::minute(rule.minute)));
    }
    s
}
fn entry(panel: &mut Panel, rule: &Rule, day: Day, summary: String) -> RevisionRow {
    let action = panel.entries.len();
    let id = rule.id.clone();
    let version = rule.version.clone();
    let title = rule.content.lines().next().unwrap_or_default().to_owned();
    panel.add(format!("{title} · {summary}"), move |a, _| {
        let Some(mut current) = a
            .plan
            .rule(&id, day)
            .filter(|r| r.version == version)
            .cloned()
        else {
            a.error = Some("固定待办已变化，请重新打开。");
            return;
        };
        current.effective = day.iso();
        a.rule_editor(current)
    });
    RevisionRow {
        title,
        summary,
        action,
    }
}
fn schedule(mask: u8) -> String {
    match mask {
        0 => "请选择日期".into(),
        127 => "每天".into(),
        31 => "工作日".into(),
        96 => "周末".into(),
        other => format!(
            "每周{}",
            DAYS.iter()
                .enumerate()
                .filter_map(|(i, &name)| (other & (1 << i) != 0).then_some(name))
                .collect::<Vec<_>>()
                .join("、")
        ),
    }
}
impl App {
    pub(in super::super) fn start_rule(&mut self, from_draft: bool) {
        let mut day = self.today;
        let mut title = String::new();
        let mut minute = -1;
        if let Some(d) = self.draft.as_ref().filter(|_| from_draft) {
            day = Day::parse(&d.day).unwrap_or(self.selected);
            title = d.title.clone();
            minute = d.minute;
        }
        match Rule::new(day, title, minute) {
            Ok(mut rule) => {
                rule.days = 1 << (day.weekday() - 1);
                self.rule_editor(rule)
            }
            Err(e) => self.error = Some(e),
        }
    }
    pub(super) fn plan_menu(&mut self) {
        let mut panel = Panel::new("固定待办");
        panel.add("新建固定待办", |a, _| a.start_rule(false));
        let mut rows = Vec::new();
        let day = self.today;
        let today = day.iso();
        for id in self.plan.rules.keys() {
            let timeline = self.plan.timeline(id);
            let current = self.plan.rule(id, day);
            let Some(rule) = current.or_else(|| timeline.first().copied()) else {
                continue;
            };
            let due = current.is_some_and(|r| r.occurs(day));
            let skipped = due
                && self
                    .plan
                    .record(id, day)
                    .is_some_and(|r| r.action == "skip");
            let done = due && !skipped && self.plan.routine_done(rule, day);
            let badge = if !rule.enabled {
                "已停用"
            } else if done {
                "今日完成"
            } else if skipped {
                "今日跳过"
            } else if current.is_none() {
                "待生效"
            } else {
                "生效中"
            };
            let mut info = vec![];
            if current.is_none() {
                info.push(format!("{} 生效", rule.effective));
            }
            info.push(summary(rule));
            if skipped {
                info.push("今天已跳过".into());
            }
            if done {
                info.push("今天已完成".into());
            }
            if let Some(next) = self.plan.next_pending(&timeline, day) {
                if next == day {
                    info.push("今天待办".into());
                } else if current.is_some() || next.iso() != rule.effective {
                    info.push(format!("下次 {}", next.iso()));
                }
            }
            let begin = if current.is_some() {
                day
            } else {
                Day::parse(&rule.effective).unwrap_or(day)
            };
            let main = entry(&mut panel, rule, begin, info.join(" · "));
            let future = timeline
                .iter()
                .copied()
                .filter(|r| r.effective > today && r.effective > rule.effective)
                .filter_map(|r| {
                    Some(entry(
                        &mut panel,
                        r,
                        Day::parse(&r.effective)?,
                        format!("{} 生效 · {}", r.effective, summary(r)),
                    ))
                })
                .collect::<Vec<_>>();
            let expand = (!future.is_empty()).then(|| {
                let index = panel.entries.len();
                panel.add(format!("后续调整（{}）", future.len()), |_, _| {});
                index
            });
            rows.push(RoutineRow {
                main,
                badge,
                future,
                expand,
                fold: Default::default(),
            });
        }
        panel.fixed = Some(Layout::Manager(rows));
        self.panel = Some(panel)
    }
    pub(in super::super) fn rule_editor(&mut self, rule: Rule) {
        let edit = self.plan.edit_rule(rule);
        self.edit_rule(edit)
    }
    pub(in super::super) fn edit_rule(&mut self, mut edit: RuleEdit) {
        let existing = edit.existing();
        let rule = &mut edit.rule;
        let date = &rule.effective;
        let action = if rule.enabled { "更新" } else { "停用" };
        let period = if *date < self.today.iso() {
            "历史及后续安排"
        } else {
            "安排"
        };
        let impact = if existing {
            format!("从 {date} 起{action}{period}，更早记录保留。")
        } else {
            format!("从 {date} 起安排，每个日期独立处理。")
        };
        let affected = self
            .plan
            .timeline(&rule.id)
            .into_iter()
            .filter(|r| r.effective > *date)
            .map(|r| {
                format!(
                    "{} 起 · {}\n{}",
                    r.effective,
                    summary(r),
                    r.content.lines().next().unwrap_or_default()
                )
            })
            .collect::<Vec<_>>();
        let mut p = Panel::new(if existing {
            "编辑固定待办"
        } else {
            "新建固定待办"
        });
        p.text = Some(
            std::mem::take(&mut rule.content)
                .replace("\r\n", "\n")
                .replace('\n', "\r\n"),
        );
        p.fixed = Some(Layout::Editor {
            mask: rule.days,
            date: rule.effective.clone(),
            minute: rule.minute,
            existing,
            enabled: rule.enabled,
            checks: rule.checks.len(),
            impact,
            affected,
            fold: Default::default(),
        });
        let rule = Rc::new(edit);
        for (n, name) in [
            "保存",
            "工作日",
            "周末",
            "每天",
            "周一",
            "周二",
            "周三",
            "周四",
            "周五",
            "周六",
            "周日",
            "生效日期",
            "定时提醒",
            "检查清单",
            "暂停或恢复重复",
            "删除固定待办",
            "关闭提醒",
            "查看将被覆盖的调整",
        ]
        .into_iter()
        .enumerate()
        {
            let draft = Rc::clone(&rule);
            p.add(name, move |a, text| {
                let mut current = (*draft).clone();
                current.rule.content = text.replace("\r\n", "\n");
                a.rule_change(current, n)
            });
        }
        self.panel = Some(p)
    }
    fn rule_change(&mut self, mut edit: RuleEdit, n: usize) {
        let existing = edit.existing();
        let rule = &mut edit.rule;
        match n {
            0 => {
                rule.content = rule.content.trim().to_owned();
                if rule.content.is_empty() || rule.content.encode_utf16().count() > 8448 {
                    self.error = Some("请填写内容，最多 8448 个字符。")
                } else if rule.days == 0 {
                    self.error = Some("请至少选择一个星期。")
                } else if !self.busy {
                    self.request(Command::Plan(Change::Rule(edit.clone())));
                    if self.busy {
                        self.submitted_rule = Some(edit);
                        return;
                    }
                }
            }
            1 => rule.days = 31,
            2 => rule.days = 96,
            3 => rule.days = 127,
            4..=10 => rule.days ^= 1 << (n - 4),
            11 => {
                let month = Day::parse(&rule.effective).unwrap_or(self.today);
                self.rule_calendar(edit, month);
                return;
            }
            12 => {
                self.rule_time(edit);
                return;
            }
            13 => {
                let value = rule
                    .checks
                    .iter()
                    .map(|v| v.1.as_str())
                    .collect::<Vec<_>>()
                    .join("\r\n");
                let back = edit.clone();
                let mut editor =
                    Panel::input("检查清单 · 每行一项", value, move |a, v| {
                        let rule = &mut edit.rule;
                        let mut old = rule.checks.clone();
                        let mut checks = Vec::new();
                        for line in v.lines().map(str::trim).filter(|v| !v.is_empty()) {
                            if checks.len() >= 50 || line.encode_utf16().count() > 240 {
                                a.error = Some("最多 50 项，每项最多 240 字。");
                                a.edit_rule(edit);
                                return;
                            }
                            let key = if let Some(i) = old.iter().position(|v| v.1 == line) {
                                old.remove(i).0
                            } else if let Some(id) = draft::id() {
                                id[..16].into()
                            } else {
                                a.error = Some("保存失败，请重试。");
                                a.edit_rule(edit);
                                return;
                            };
                            checks.push((key, line.to_owned()))
                        }
                        rule.checks = checks;
                        a.edit_rule(edit)
                    });
                editor.back_rule = Some(back);
                self.panel = Some(editor);
                return;
            }
            14 if existing => rule.enabled = !rule.enabled,
            15 if existing => {
                let remove = edit.clone();
                let mut p = Panel::confirm(
                    "删除固定待办和全部每日记录？",
                    "删除",
                    move |a| a.request(Command::Plan(Change::Delete(remove))),
                );
                p.description = Some("此操作会一并删除这条固定待办的历史记录和后续安排。".into());
                let back = edit.clone();
                p.entries[1].1 = Box::new(move |a, _| a.edit_rule(back));
                p.back_rule = Some(edit);
                self.panel = Some(p);
                return;
            }
            16 => rule.minute = -1,
            _ => {}
        }
        self.edit_rule(edit)
    }
    fn rule_calendar(&mut self, edit: RuleEdit, month: Day) {
        let rule = &edit.rule;
        let mut calendar = Panel::new("选择生效日期");
        let selected = Day::parse(&rule.effective).unwrap_or(month);
        calendar.fixed = Some(Layout::Calendar { selected, month });
        calendar.back_rule = Some(edit.clone());
        let rule = Rc::new(edit);
        for (name, delta) in [("上个月", -1), ("下个月", 1)] {
            let r = Rc::clone(&rule);
            calendar.add(name, move |a, _| {
                a.rule_calendar((*r).clone(), move_month(month, delta))
            });
        }
        for i in 1..=Day::days(month.year, month.month) {
            let r = Rc::clone(&rule);
            let date = Day { day: i, ..month };
            calendar.add(date.iso(), move |a, _| {
                let mut next = (*r).clone();
                if !next.current(&a.plan) {
                    a.error = Some("固定待办已变化，请重新打开。");
                    a.edit_rule(next);
                    return;
                }
                if next.existing() {
                    let r = &mut next.rule;
                    let prior = a.plan.rule(&r.id, date);
                    let first = || a.plan.timeline(&r.id).first().copied();
                    // Selecting a different revision must not copy today's
                    // checklist over its own saved list.
                    let old = a.plan.rule(&r.id, selected).or_else(first);
                    if old.is_some_and(|v| v.checks == r.checks) {
                        if let Some(v) = prior.or_else(first) {
                            r.checks.clone_from(&v.checks);
                        }
                    }
                    r.version = prior.map(|v| v.version.clone()).unwrap_or_default();
                }
                next.rule.effective = date.iso();
                a.edit_rule(next)
            })
        }
        self.panel = Some(calendar)
    }
}
fn toggle(ui: &mut Ui, b: R, on: bool) {
    let track = if on {
        ui.p.accent
    } else if ui.p.dark {
        0x373741
    } else {
        0xd2dce9
    };
    let radius = b.h / 2.;
    ui.c.round(b, radius, track);
    ui.c.rim(b, radius, crate::graphics::blend(track, ui.p.ink, 0.06), 1.);
    let size = b.h - 8.;
    ui.c.round(
        r(
            b.x + if on { b.w - size - 4. } else { 4. },
            b.y + 4.,
            size,
            size,
        ),
        size / 2.,
        0xffffff,
    );
}
fn surface(ui: &mut Ui, b: R, width: f32, height: f32) -> R {
    let (w, h) = (width.min(b.w - 32.), height.min(b.h - 12.));
    let c = r(
        b.mid().0 - w / 2.,
        (b.mid().1 - h / 2. - 16.).max(b.y + 4.),
        w,
        h,
    );
    ui.c.shadow(c, 16., 0, 0.13, 32, 11.);
    ui.c.round(c, 16., ui.p.paper);
    ui.c.rim(c, 16., ui.p.line, 0.8);
    ui.inputs.areas.push((Action::PanelBody, c));
    c
}
fn bounded(ui: &mut Ui, action: Action, rect: R, view: R, radius: f32) {
    let start = rect.y.max(view.y);
    let h = (rect.y + rect.h).min(view.y + view.h) - start;
    if h > 5. {
        ui.hit(action, r(rect.x, start, rect.w, h), radius);
    }
}
fn scroll_bar(ui: &Ui, area: R, max: f32, scroll: f32) {
    if max <= 0. {
        return;
    }
    let h = (area.h * area.h / (area.h + max)).max(14.).min(area.h);
    ui.c.round_a(
        r(
            area.x + area.w + 5.,
            area.y + scroll / max * (area.h - h),
            3.,
            h,
        ),
        1.5,
        ui.p.muted,
        0.28,
    );
}
fn title_icon(ui: &mut Ui, rect: R) {
    ui.c.round_a(rect, rect.w * 0.27, ui.p.accent, 0.12);
    ui.c.material(
        "event_repeat_rounded",
        rect.mid().0,
        rect.mid().1,
        rect.w / 2. + 1.,
        ui.p.action,
    );
}
fn manager(ui: &mut Ui, b: R, title: &str, scroll: &mut f32, rows: &[RoutineRow]) {
    let p = ui.p;
    let head = if rows.is_empty() { 61. } else { 68. };
    let height = |row: &RoutineRow| {
        76. + if row.expand.is_some() {
            37. + 56. * row.future.len() as f32 * row.fold.amount
        } else {
            0.
        }
    };
    let content = rows.iter().map(height).sum::<f32>();
    let c = surface(
        ui,
        b,
        540.,
        if rows.is_empty() {
            248.
        } else {
            (head + 22. + content).min(540.)
        },
    );
    let right = c.x + c.w;
    let cy = c.y + head * 0.5 + 0.5;
    title_icon(ui, r(c.x + 18., cy - 16., 32., 32.));
    let full = !rows.is_empty();
    ui.c.text(
        r(
            c.x + 60.,
            cy - if full { 20. } else { 13. },
            (c.w - 196.).max(40.),
            26.,
        ),
        title,
        20.,
        600,
        p.ink,
    );
    if full {
        let active = rows.iter().filter(|r| r.badge != "已停用").count();
        ui.c.text(
            r(c.x + 60., cy + 4., c.w - 192., 17.),
            &format!("{active} 项生效 · 共 {} 项", rows.len()),
            12.,
            400,
            p.muted,
        );
    }
    let create = r(right - 127., cy - 17., 77., 34.);
    ui.c.round(create, 9., p.accent);
    ui.hit(Action::Choice(0), create, 9.);
    ui.c.material("add_rounded", create.x + 20.5, cy, 17., 0xffffff);
    ui.c.text(
        r(create.x + 37., create.y, 39., 34.),
        "新建",
        14.,
        600,
        0xffffff,
    );
    ui.mark(
        r(right - 46., cy - 17., 34., 34.),
        Action::ClosePanel,
        "close",
        19.,
        p.ink,
    );
    ui.separator(r(c.x, c.y + head - 1., c.w, 1.));
    let list = r(c.x + 16., c.y + head + 12., c.w - 32., c.h - head - 22.);
    if rows.is_empty() {
        let x = c.mid().0;
        let y = c.y + head + ((c.h - head) - 96.) * 0.5;
        let badge = r(x - 22., y, 44., 44.);
        ui.c.round(badge, 22., p.canvas);
        ui.c.rim(badge, 22., p.line, 0.9);
        ui.c.material("event_repeat_rounded", x, y + 22., 20., p.muted);
        ui.c.center(
            r(list.x, y + 54., list.w, 20.),
            "暂无固定待办",
            14.,
            600,
            p.ink,
        );
        ui.c.label(
            r(list.x, y + 77., list.w, 36.),
            "添加每周重复的例行事项，到期会自动出现在当天待办中",
            13.,
            400,
            p.supporting(),
            true,
            2,
        );
        return;
    }
    let max = (content - list.h).max(0.);
    *scroll = scroll.clamp(0., max);
    ui.inputs.max_scroll = max;
    ui.c.clip(list);
    let mut top = list.y - *scroll;
    for row in rows {
        let h = height(row);
        if top >= list.y + list.h {
            break;
        }
        if top + h <= list.y {
            top += h;
            continue;
        }
        let x = list.x;
        let right = x + list.w;
        let disabled = row.badge == "已停用";
        let tint = match row.badge {
            "已停用" => p.muted,
            "今日完成" => {
                if p.dark {
                    0x22c55e
                } else {
                    0x1b743d
                }
            }
            "待生效" => p.supporting(),
            _ => p.action,
        };
        let card = r(x, top, list.w, h - 8.);
        ui.c.round(card, 12., p.canvas);
        ui.c.rim(card, 12., p.line, if disabled { 0.55 } else { 0.85 });
        bounded(
            ui,
            Action::Choice(row.main.action),
            r(x, top, list.w, 68.),
            list,
            12.,
        );
        ui.c.round_a(r(x + 12., top + 18., 32., 32.), 9., tint, 0.11);
        let icon = match row.badge {
            "已停用" => "pause_circle_outline_rounded",
            "今日完成" => "check_circle_outline_rounded",
            _ => "event_repeat_rounded",
        };
        ui.c.material(icon, x + 28., top + 34., 17., tint);
        ui.c.text(
            r(x + 55., top + 12., list.w - 172., 21.),
            &row.main.title,
            15.,
            600,
            if disabled { p.muted } else { p.ink },
        );
        let pill = r(right - 100., top + 12., 62., 20.);
        ui.c.round_a(pill, 10., tint, 0.10);
        ui.c.center(pill, row.badge, 12., 500, tint);
        ui.c.text(
            r(x + 55., top + 36., list.w - 90., 20.),
            &row.main.summary,
            13.,
            400,
            p.supporting(),
        );
        ui.c.material(
            "chevron_right_rounded",
            right - 20.,
            top + 34.,
            19.,
            p.muted,
        );
        if let Some(op) = row.expand {
            ui.separator(r(x + 12., top + 68., list.w - 24., 1.));
            let button = r(x + 1., top + 69., list.w - 2., 36.);
            bounded(ui, Action::Choice(op), button, list, 8.);
            ui.chevron(
                r(x + 11., button.y, 21., button.h),
                row.fold.open,
                p.supporting(),
            );
            ui.c.text(
                r(x + 38., button.y, list.w - 50., button.h),
                &format!("后续调整（{}）", row.future.len()),
                13.,
                500,
                p.supporting(),
            );
            let visible = r(x + 1., top + 105., list.w - 2., (card.h - 105.).max(0.));
            if visible.h > 0. {
                ui.c.clip(visible);
                for (i, change) in row.future.iter().enumerate() {
                    let y = visible.y + 56. * i as f32;
                    if y >= visible.y + visible.h || y >= list.y + list.h {
                        break;
                    }
                    if y + 56. <= list.y {
                        continue;
                    }
                    let strip = r(x + 1., y, list.w - 2., 56.);
                    ui.c.rect(strip, p.paper);
                    if row.fold.open && y + 56. <= visible.y + visible.h + 0.5 {
                        bounded(ui, Action::Choice(change.action), strip, list, 6.);
                    }
                    ui.c.text(
                        r(x + 32., y + 7., list.w - 68., 20.),
                        &change.title,
                        15.,
                        400,
                        p.ink,
                    );
                    ui.c.text(
                        r(x + 32., y + 29., list.w - 68., 19.),
                        &change.summary,
                        13.,
                        400,
                        p.muted,
                    );
                    ui.c.material("edit_outlined", right - 20., y + 28., 16., p.muted);
                }
                ui.c.pop();
            }
        }
        top += h;
    }
    ui.c.pop();
    scroll_bar(ui, list, max, *scroll);
}

impl Layout {
    pub(super) fn draw(&mut self, ui: &mut Ui, b: R, title: &str, scroll: &mut f32, text: &str) {
        let p = ui.p;
        let a = Action::Choice;
        ui.inputs.max_scroll = 0.;
        match self {
            Self::Manager(rows) => manager(ui, b, title, scroll, rows),
            Self::Calendar { selected, month } => {
                let c = surface(ui, b, 338., 372.);
                let x = c.x + 16.;
                let y = c.y + 10.;
                ui.c.text(r(x, y, c.w - 66., 28.), title, 16., 600, p.ink);
                ui.mark(
                    r(c.x + c.w - 43., y, 30., 29.),
                    Action::ClosePanel,
                    "close",
                    15.,
                    p.muted,
                );
                ui.c.center(
                    r(x, y + 34., c.w - 32., 32.),
                    &format!("{}年{}月", month.year, month.month),
                    16.,
                    600,
                    p.ink,
                );
                for (i, key) in ["left", "right"].into_iter().enumerate() {
                    ui.mark(
                        r(if i == 0 { x } else { c.x + c.w - 48. }, y + 34., 32., 32.),
                        a(i),
                        key,
                        15.,
                        p.muted,
                    )
                }
                let w = (c.w - 32.) / 7.;
                let h = (c.h - 91.) / 7.;
                for (i, day) in DAYS.iter().enumerate() {
                    ui.c.center(r(x + i as f32 * w, y + 69., w, h), day, 13., 500, p.muted)
                }
                let first = Day { day: 1, ..*month }.weekday() - 1;
                for day in 1..=Day::days(month.year, month.month) {
                    let n = day - 1 + first;
                    let rect = r(
                        x + (n % 7) as f32 * w,
                        y + 69. + (n / 7 + 1) as f32 * h,
                        w,
                        h,
                    );
                    let hit = rect.inset(2.);
                    let on = *selected == (Day { day, ..*month });
                    if on {
                        ui.c.round(hit, 8., p.accent)
                    }
                    ui.hit(a(day as usize + 1), hit, 8.);
                    ui.c.center(
                        rect,
                        &day.to_string(),
                        14.,
                        500,
                        if on { 0xffffff } else { p.ink },
                    )
                }
            }
            Self::Editor {
                mask,
                date,
                minute,
                existing,
                enabled,
                checks,
                impact,
                affected,
                fold,
            } => {
                let extra = affected.len() as f32 * 56. * fold.amount;
                let detail = if affected.is_empty() { 0. } else { 64. + extra };
                let height = 464. + if *existing { 54. } else { 0. } + detail;
                let c = surface(ui, b, 496., height);
                let compact = c.h < 430.;
                let tight = compact && c.h < 342.;
                let inset = if compact { 13. } else { 20. };
                let x = c.x + inset;
                let width = c.w - inset * 2.;
                let end = x + width;
                let mut y = c.y + if compact { 6. } else { 18. };
                title_icon(ui, r(x, y, 30., 30.));
                ui.c.text(r(x + 40., y, width - 40., 30.), title, 20., 600, p.ink);
                y += if compact { 37. } else { 44. };
                let field_h = if compact {
                    if c.h < 356. {
                        44.
                    } else {
                        62.
                    }
                } else {
                    74.
                };
                let field = r(x, y, width, field_h);
                ui.c.stroke_round(field, 10., p.accent, 1.6);
                let label = r(x + 14., y - 8., 49., 15.);
                ui.c.rect(label, p.paper);
                ui.c.center(label, "待办内容", 10.5, 400, p.action);
                let ix = if compact { 12. } else { 18. };
                let iy = if compact { 6. } else { 13. };
                ui.inputs.edit = Some(r(x + ix, y + iy, width - 2. * ix, field_h - 2. * iy));
                ui.inputs.edit_hint = Some("要固定做什么？");
                ui.inputs.areas.push((Action::Edit, field));
                y += field_h + if compact { 5. } else { 16. };
                let foot = c.y + c.h - if compact { 42. } else { 52. };
                let notice = if compact && affected.is_empty() {
                    0.
                } else if affected.is_empty() {
                    43.
                } else if compact {
                    31.
                } else {
                    61.
                };
                let tip_top = foot - notice;
                let content = r(
                    x,
                    y,
                    width,
                    (tip_top - y - if compact { 3. } else { 12. }).max(1.),
                );
                let select_h = if tight {
                    27.
                } else if compact {
                    29.
                } else {
                    36.
                };
                let days_h = if tight {
                    30.
                } else if compact {
                    34.
                } else {
                    50.
                };
                let cols = if tight {
                    [30., 31., 30.]
                } else if compact {
                    [34., 39., 34.]
                } else {
                    [49., 62., 54.]
                };
                let rows = if *existing { 3 } else { 2 };
                let group_h: f32 = cols[..rows].iter().sum();
                let height = select_h
                    + days_h
                    + group_h
                    + if affected.is_empty() { 0. } else { 46. + extra };
                let max = (height - content.h).max(0.);
                *scroll = scroll.clamp(0., max);
                ui.inputs.max_scroll = max;
                ui.c.clip(content);
                y -= *scroll;
                let lens = if width < 260. {
                    [48., 40., 40.]
                } else {
                    [56., 44., 44.]
                };
                let mut pos = end - lens.iter().sum::<f32>() - 8.;
                ui.c.text(
                    r(x, y, (pos - x - 5.).max(1.), 26.),
                    "每周重复",
                    if compact { 13. } else { 15. },
                    600,
                    p.ink,
                );
                for (i, (bits, name)) in [(31, "工作日"), (96, "周末"), (127, "每天")]
                    .iter()
                    .enumerate()
                {
                    let hit = r(pos, y, lens[i], 26.);
                    let chosen = bits == mask;
                    if chosen {
                        ui.c.round(hit, 13., p.selected);
                    }
                    ui.c.rim(hit, 13., if chosen { p.accent } else { p.line }, 0.75);
                    bounded(ui, a(1 + i), hit, content, 13.);
                    ui.c.center(
                        hit,
                        name,
                        12.,
                        500,
                        if chosen { p.action } else { p.supporting() },
                    );
                    pos += lens[i] + 4.;
                }
                y += select_h;
                let step = ((width + 6.) / 7.).min(48.);
                for (i, day) in DAYS.iter().enumerate() {
                    let hit = r(
                        x + i as f32 * step,
                        y,
                        step - 6.,
                        if compact { 28. } else { 36. },
                    );
                    let active = (*mask & (1 << i)) != 0;
                    ui.c.round(hit, 9., if active { p.accent } else { p.canvas });
                    if !active {
                        ui.c.rim(hit, 9., p.line, 0.8);
                    }
                    bounded(ui, a(4 + i), hit, content, 9.);
                    ui.c.center(hit, day, 14., 500, if active { 0xffffff } else { p.ink });
                }
                y += days_h;
                let group = r(x, y, width, group_h);
                ui.c.round(group, 12., p.canvas);
                ui.c.rim(group, 12., p.line, 0.85);
                for i in 0..rows {
                    let h = cols[i];
                    let row = r(x, y, width, h);
                    let cy = row.mid().1;
                    let on = if i == 1 { *minute >= 0 } else { *enabled };
                    let (label, icon, ink) = match i {
                        0 => ("生效日期", "calendar_today_outlined", p.supporting()),
                        1 => (
                            "定时提醒",
                            "notifications_none_rounded",
                            if on { p.action } else { p.supporting() },
                        ),
                        _ if on => (
                            "启用固定待办",
                            "check_circle_outline_rounded",
                            if p.dark { 0x22c55e } else { 0x1b743d },
                        ),
                        _ => ("启用固定待办", "pause_circle_outline_rounded", p.muted),
                    };
                    if i > 0 {
                        ui.separator(r(x + 15., y, width - 30., 1.));
                    }
                    let split = i == 1 && on;
                    let right = end - if compact { 10. } else { 19. };
                    let (sw, sh) = if compact { (42., 24.) } else { (52., 32.) };
                    let switch = r(right - sw, cy - sh * 0.5, sw, sh);
                    let clock = r(switch.x - 63., cy - 14., 57., 28.);
                    let target = if split { 16 } else { [11, 12, 14][i] };
                    bounded(ui, a(target), row, content, 9.);
                    ui.c.material(icon, x + 24., cy, 18., ink);
                    let two = i == 1 && !compact;
                    let title_w = (if split {
                        clock.x
                    } else if i == 0 {
                        end - 113.
                    } else {
                        switch.x
                    }) - x
                        - 44.;
                    ui.c.text(
                        r(
                            x + 43.,
                            cy - if two { 18. } else { 10. },
                            title_w.max(1.),
                            20.,
                        ),
                        label,
                        if compact { 13. } else { 15. },
                        500,
                        p.ink,
                    );
                    if i == 0 {
                        let tag = r(end - 109., cy - 13., 94., 26.);
                        ui.c.round(tag, 7., p.paper);
                        ui.c.rim(tag, 7., p.line, 0.6);
                        ui.c.center(tag, date, 13., 500, p.ink);
                    } else {
                        if two {
                            let text = if on {
                                format!("在所选日期的 {} 提醒", draft::minute(*minute))
                            } else {
                                "仅在当天列表显示".into()
                            };
                            ui.c.text(
                                r(x + 43., cy + 2., title_w.max(1.), 16.),
                                &text,
                                12.,
                                400,
                                p.muted,
                            );
                        }
                        if split {
                            ui.c.round(clock, 7., p.selected);
                            bounded(ui, a(12), clock, content, 7.);
                            ui.c.center(clock, &draft::minute(*minute), 13., 600, p.action);
                        }
                        toggle(ui, switch, on);
                    }
                    y += h;
                }
                if !affected.is_empty() {
                    y += 10.;
                    let head = r(x, y, width, 36.);
                    ui.c.round(head, 9., p.canvas);
                    ui.c.rim(head, 9., p.line, 0.8);
                    bounded(ui, a(17), head, content, 9.);
                    ui.c.text(
                        r(x + 12., y, width - 50., 36.),
                        &format!("查看将被覆盖的 {} 项调整", affected.len()),
                        13.,
                        500,
                        p.supporting(),
                    );
                    ui.chevron(r(end - 34., y, 24., 36.), fold.open, p.muted);
                    y += 36.;
                    if extra > 0. {
                        ui.c.clip(r(x, y, width, extra));
                        let first = ((content.y - y) / 56.).max(0.) as usize;
                        for (i, line) in affected.iter().enumerate().skip(first) {
                            let top = y + i as f32 * 56.;
                            if top >= content.y + content.h || top >= y + extra {
                                break;
                            }
                            let (rule, task) = line.split_once('\n').unwrap_or((line, ""));
                            ui.c.text(
                                r(x + 14., top + 6., width - 28., 20.),
                                rule,
                                13.,
                                500,
                                p.ink,
                            );
                            ui.c.text(
                                r(x + 14., top + 27., width - 28., 20.),
                                task,
                                12.,
                                400,
                                p.muted,
                            );
                        }
                        ui.c.pop();
                    }
                }
                ui.c.pop();
                scroll_bar(ui, content, max, *scroll);
                if notice > 0. {
                    let hint = r(x, tip_top, width, notice - if compact { 4. } else { 10. });
                    ui.c.round(hint, 8., p.canvas);
                    let warning = format!("将覆盖 {} 项已安排的后续调整。", affected.len());
                    let subtitle = if compact { &warning } else { impact };
                    ui.c.text(
                        r(
                            x + 10.,
                            hint.y + if compact { 3. } else { 7. },
                            width - 20.,
                            20.,
                        ),
                        subtitle,
                        13.,
                        400,
                        p.supporting(),
                    );
                    if !compact && !affected.is_empty() {
                        ui.c.text(
                            r(x + 10., hint.y + 25., width - 20., 19.),
                            &warning,
                            13.,
                            500,
                            p.ink,
                        );
                    }
                }
                let save = r(end - 76., foot, 76., 36.);
                ui.c.round(save, 9., p.accent);
                ui.hit(a(0), save, 9.);
                ui.c.center(save, "保存", 14., 600, 0xffffff);
                let cancel = r(save.x - 68., foot, 68., 36.);
                ui.hit(Action::ClosePanel, cancel, 8.);
                ui.c.center(cancel, "取消", 14., 500, p.action);
                let available = cancel.x - x;
                if *existing || !text.trim().is_empty() || *checks > 0 {
                    let del = if *existing { 48. } else { 0. };
                    let check = r(x, foot, (available - del - 2.).clamp(26., 110.), 36.);
                    ui.hit(a(13), check, 7.);
                    if check.w >= 60. {
                        let caption = if *checks > 0 {
                            format!("检查清单 {checks}")
                        } else {
                            "检查清单".into()
                        };
                        ui.c.text(check, &caption, 13., 500, p.muted);
                    } else {
                        ui.c.material(
                            "checklist_rounded",
                            check.mid().0,
                            check.mid().1,
                            17.,
                            p.muted,
                        );
                    }
                    if *existing {
                        let remove = r(check.x + check.w + 2., foot, del, 36.);
                        ui.hit(a(15), remove, 7.);
                        ui.c.center(remove, "删除", 13., 500, p.danger);
                    }
                }
            }
        }
    }
}
