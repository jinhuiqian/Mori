use super::*;

/// Kept apart from the task composer. A plan receipt may arrive after
/// focus moved or after a second label has already been typed.
#[derive(Default)]
pub(super) struct TaskRail {
    pub text: String,
    pub submitted: Option<String>,
    pub warning: Option<&'static str>,
    pub offset: f32,
    pub follow_input: bool,
    extent: f32,
    pub editing: bool,
}
impl TaskRail {
    pub fn acknowledge(&mut self, labels: &[String]) {
        let Some(name) = self.submitted.take() else {
            return;
        };
        if self.text.trim() == name && labels.contains(&name) {
            self.text.clear();
            self.warning = None;
            self.follow_input = true;
        }
    }
}
impl App {
    pub(super) fn submit_rail_label(&mut self) {
        if self.route.page != Page::Todo
            || self.panel.is_some()
            || self.switching
            || self.busy
            || !self.loaded
            || self.controls.label_edit.is_none()
        {
            return;
        }
        let name = self.task_rail.text.trim().to_owned();
        if name.is_empty() {
            return;
        }
        let lower = name.to_lowercase();
        self.task_rail.warning = if !planner::Details::valid_label(&name) {
            Some("标签需为 1 至 24 个字符。")
        } else if self
            .plan
            .labels
            .iter()
            .any(|label| label.to_lowercase() == lower)
        {
            Some("已有同名标签")
        } else {
            None
        };
        self.task_rail.follow_input = true;
        if self.task_rail.warning.is_none() {
            self.request(Command::Plan(planner::Change::Label(name.clone(), true)));
            if self.busy {
                self.task_rail.submitted = Some(name);
            }
        }
    }
}

#[derive(Default, Clone, Copy)]
pub(super) struct DayMarks {
    pub count: usize,
    pub incomplete: bool,
}
impl DayMarks {
    pub(super) fn add(&mut self, done: bool) {
        self.count += 1;
        self.incomplete |= !done;
    }
}

#[derive(Default)]
pub(super) struct TodoMotion {
    pub active: bool,
    day: Option<Day>,
    changed: Option<Instant>,
    calendar: [ui::Transition; 32],
    pressed: [ui::Transition; 32],
    progress: ui::Transition,
    amount: f32,
    scale: [f32; 32],
    fill: [f32; 32],
}
impl TodoMotion {
    fn update(&mut self, date: Day, ratio: f32, down: Option<Action>, now: Instant, motion: bool) {
        let previous = self.day.replace(date);
        let same_month = previous.is_some_and(|d| (d.month, d.year) == (date.month, date.year));
        if !motion {
            self.changed = None;
        } else if previous.is_some_and(|d| d != date) {
            self.changed = Some(now);
        }
        self.active = false;
        for i in 1..=31 {
            let target = u8::from(i == date.day as usize) as f32;
            let (fill, moving) = self.calendar[i].frame(target, now, motion && same_month, 180.);
            let held = motion && down == Some(Action::Day(i as i32));
            let (press, pressing) = self.pressed[i].frame(
                if held { 0.93 } else { 1. },
                now,
                motion && same_month,
                100.,
            );
            self.scale[i] = press;
            self.fill[i] = fill;
            self.active |= moving || pressing;
        }
        let (value, moving) =
            self.progress
                .frame(ratio, now, motion && previous == Some(date), 180.);
        self.amount = value;
        self.active |= moving;
    }
    fn opacity(&mut self, now: Instant) -> f32 {
        let Some(start) = self.changed else { return 1. };
        let t = now.saturating_duration_since(start).as_secs_f64() / 0.13;
        if t >= 1. {
            self.changed = None;
            return 1.;
        }
        self.active = true;
        0.52 + 0.48 * mori_workspace_ease_v1(0, t) as f32
    }
}
pub(super) fn action_space(width: f32) -> f32 {
    if width >= 355. {
        68.
    } else {
        54.
    }
}
impl ui::Colors {
    pub(super) fn task_ink(self, item: &Item) -> crate::graphics::TaskInk {
        crate::graphics::TaskInk {
            body: if item.done { self.muted } else { self.ink },
            muted: self.muted,
            accent: if item.done { self.muted } else { self.action },
            done: item.done,
        }
    }
}

const TEXT_INSET: f32 = 39.;
pub(super) fn task_width(list_width: f32) -> f32 {
    list_width - 44. - action_space(list_width)
}

pub(super) struct Stamp {
    text: String,
    width: f32,
}
impl Stamp {
    pub(super) fn space(&self) -> f32 {
        if self.width > 0. {
            self.width + 11.
        } else {
            0.
        }
    }
}
pub(super) fn task_stamp(
    c: &mut Canvas,
    item: &Item,
    rule: Option<&planner::Rule>,
    width: f32,
) -> Stamp {
    if rule.is_none() && item.minute < 0 {
        return Stamp {
            text: String::new(),
            width: 0.,
        };
    }
    let mut time = draft::minute(item.minute);
    if item.minute >= 0 && item.frequency != planner::Repeat::Once {
        time.push_str(" · ");
        time.push_str(item.frequency.title());
    }
    if let Some(rule) = rule {
        let mut text = match rule.days {
            127 => "每天".into(),
            31 => "每周一至周五".into(),
            mask => format!(
                "每周{}",
                ["一", "二", "三", "四", "五", "六", "日"]
                    .iter()
                    .enumerate()
                    .filter_map(|(i, s)| (mask & (1 << i) != 0).then_some(*s))
                    .collect::<Vec<_>>()
                    .join("、")
            ),
        };
        if item.minute >= 0 {
            text.push_str(" · ");
            text.push_str(&time);
        }
        let width = (c.measure(&text, 11.5, 500) + 32.).min((width - 80.).max(32.));
        Stamp { text, width }
    } else {
        let width = if item.minute < 0 {
            0.
        } else {
            (c.measure(&time, 11.5, 600) + 31.).min((width - 70.).max(26.))
        };
        Stamp { text: time, width }
    }
}
pub(super) fn body_width(region: f32, reserved: f32) -> f32 {
    (region - TEXT_INSET - 2. - reserved).max(1.)
}
fn pending_badge(ui: &mut Ui, right: f32, y: f32, total: i32, overdue: bool) -> f32 {
    let p = ui.p;
    let count = total.to_string();
    let w = ui.c.measure(&count, 12., 600).ceil() + 14.;
    let h = (16. * ui.c.text_scale()).round() + 4.4;
    let b = r(right - w, y - h * 0.5, w, h);
    let ink = if overdue { p.danger } else { p.muted };
    ui.c.round(
        b,
        10.,
        if overdue {
            crate::graphics::blend(p.paper, ink, 0.12)
        } else {
            p.paper
        },
    );
    ui.c.rim(
        b,
        10.,
        if overdue { ink } else { p.line },
        if overdue { 0.26 } else { 0.7 },
    );
    ui.c.center(b, &count, 12., 600, ink);
    w
}
fn task_metadata(ui: &mut Ui, metadata: &planner::Details, b: R) {
    let p = ui.p;
    let mut x = b.x;
    let end = b.x + b.w;
    for (i, label) in metadata.labels.iter().enumerate() {
        let color = planner::tag_color(label, p.dark);
        let room = end - x;
        let w = ui.c.measure(label, 11.5, 500) + 27.;
        if room < 46. || i > 0 && room < w {
            if room > 16. {
                ui.c.text(
                    r(x, b.y, room, b.h),
                    &format!("+{}", metadata.labels.len() - i),
                    12.,
                    500,
                    p.muted,
                );
            }
            break;
        }
        let w = w.min(room);
        let chip = r(x, b.mid().1 - 10., w, 20.);
        ui.c.round_a(chip, 7., color, 0.11);
        ui.c.round(r(x + 7., b.mid().1 - 3., 6., 6.), 3., color);
        ui.c.text(r(x + 18., b.y, w - 22., b.h), label, 11.5, 500, color);
        x += w + 6.;
    }
    if !metadata.person.is_empty() && end - x > 50. {
        ui.c.icon(
            "material:person_outline_rounded",
            x + 7.,
            b.mid().1,
            14.,
            Some(p.muted),
        );
        ui.c.text(
            r(x + 17., b.y, end - x - 17., b.h),
            &format!("关联人 · {}", metadata.person),
            12.5,
            500,
            p.muted,
        );
    }
}
impl App {
    fn scope_label(&self, short: bool) -> (String, &'static str) {
        use mori_workspace::deletion::Scope;
        match self.sync_scope() {
            Scope::Local => ("仅本机".to_owned(), "computer_outlined"),
            Scope::Shared => (
                if short {
                    "与手机同步".to_owned()
                } else {
                    format!("与{}同步", self.sync_device())
                },
                "sync_rounded",
            ),
            Scope::Paused => (
                if self.peer.as_ref().is_some_and(|p| p.update_required()) {
                    "请更新手机"
                } else {
                    "同步暂停"
                }
                .to_owned(),
                "sync_problem_rounded",
            ),
            Scope::Offline => (
                if short {
                    "离线待同步"
                } else {
                    "离线，重连后同步"
                }
                .to_owned(),
                "sync_disabled_rounded",
            ),
        }
    }
    pub(super) fn scope_status(&self, ui: &mut Ui, slot: R) {
        use mori_workspace::deletion::Scope;
        if slot.w < 14. {
            return;
        }
        let (text, icon) = self.scope_label(slot.w < 114.);
        let color = if matches!(self.sync_scope(), Scope::Paused | Scope::Offline) {
            if ui.p.dark {
                0xffbf76
            } else {
                0x925316
            }
        } else {
            ui.p.muted
        };
        let width = if slot.w < 66. {
            14.
        } else {
            (ui.c.measure(&text, 12., 400).ceil() + 19.).min(slot.w)
        };
        let x = slot.x + slot.w - width;
        ui.c.material(icon, x + 7., slot.mid().1, 14., color);
        if width > 19. {
            ui.c.text(
                r(x + 19., slot.y, width - 19., slot.h),
                &text,
                12.,
                400,
                color,
            );
        }
    }
    pub(super) fn task_file(&self, i: usize, j: usize) -> Option<&planner::Attachment> {
        self.task_files(i).get(j)
    }
    pub(super) fn calendar(&self, ui: &mut Ui, b: R, compact: bool) {
        let p = ui.p;
        let d = ui
            .inputs
            .drag
            .filter(|v| !compact && v.can_move)
            .map_or(self.selected, |v| v.month);
        let selected_month = (d.year, d.month) == (self.selected.year, self.selected.month);
        let w = b.w;
        let week = ["一", "二", "三", "四", "五", "六", "日"][(d.weekday() - 1) as usize];
        let other_month = (d.year, d.month) != (self.today.year, self.today.month);
        let mut label = if compact && self.pending && ui.inputs.drag.is_some() {
            "悬停改期".to_owned()
        } else if compact {
            format!("{}月{}日 周{week}", d.month, d.day)
        } else {
            format!("{}年{}月", d.year, d.month)
        };
        if compact {
            if ui.c.measure(&label, 15., 600) + 53. > b.w
                && !(self.pending && ui.inputs.drag.is_some())
            {
                label = format!("{}月{}日", d.month, d.day);
                if ui.c.measure(&label, 15., 600) + 53. > b.w {
                    label = format!("{}/{}", d.month, d.day);
                }
            }
            // In the tightest row the date takes priority over decoration.
            let icon = ui.c.measure(&label, 15., 600) + 53. <= b.w;
            let pad = if icon { 24. } else { 2. };
            let title = r(
                b.x,
                b.y,
                (ui.c.measure(&label, 15., 600) + 53.).min(b.w),
                36.,
            );
            ui.inputs.calendar_trigger = Some(title);
            ui.hit(Action::Calendar, title, 8.);
            if ui
                .inputs
                .drag
                .is_some_and(|v| v.can_move && title.contains(v.point.0, v.point.1))
            {
                ui.c.round(title, 8., p.selected)
            }
            if icon {
                ui.c.icon(
                    "material:calendar_today_outlined",
                    title.x + 8.,
                    title.mid().1,
                    16.,
                    Some(p.action),
                );
            }
            ui.c.text(
                r(b.x + pad, b.y, (title.w - pad - 28.5).max(1.), 36.),
                &label,
                15.,
                600,
                p.ink,
            );
            ui.chevron(
                r(title.x + title.w - 26., title.y, 18., 36.),
                ui.inputs.calendar_overlay.is_some(),
                p.muted,
            );
            return;
        }
        let scale = ui.c.text_scale();
        let month_h = (22. * scale).ceil().max(32.);
        let week_h = (12.5 * 16. / 12. * scale).round() + 10.;
        let next = b.x + w - 16.;
        let home =
            other_month || self.selected != self.today || ui.inputs.calendar_overlay.is_some();
        let more = if home { 44. } else { 0. };
        let step = w / 7.;
        let top = b.y + month_h;
        let first = Day::new(d.year, d.month, 1).unwrap().weekday() - 1;
        let rows = if ui.inputs.calendar_overlay.is_some() {
            ((first + Day::days(d.year, d.month)) as u32).div_ceil(7) as f32
        } else {
            6.
        };
        let line = ((b.h - month_h - week_h) / rows).clamp(
            if ui.inputs.calendar_overlay.is_some() {
                17.
            } else {
                22.
            },
            (18.9 * scale + 10.).ceil().max(30.) + 4.,
        );
        let cells = 1..=Day::days(d.year, d.month);
        let slot_box = |day| {
            let slot = first + day - 1;
            r(
                b.x + (slot % 7) as f32 * step,
                top + week_h + (slot / 7) as f32 * line,
                step,
                line,
            )
        };
        let preview = ui.inputs.drag.filter(|v| v.can_move).and_then(|v| {
            cells.clone().find(|&day| {
                slot_box(day).contains(v.point.0, v.point.1)
                    && (self.items[v.index].undated
                        || Some(self.items[v.index].day) != Day::new(d.year, d.month, day))
            })
        });
        let heading_w = w - 64. - more;
        let label = if let Some(day) = preview {
            let full = format!("{label}{day}日");
            if ui.c.measure(&full, 16., 600) <= heading_w {
                full
            } else {
                format!("{}/{}/{}", d.year, d.month, day)
            }
        } else {
            label
        };
        let font = if preview.is_some() {
            16. * (heading_w / ui.c.measure(&label, 16., 600).max(1.)).clamp(0.72, 1.)
        } else {
            16.
        };
        ui.c.text(
            r(b.x, b.y, heading_w, month_h),
            &label,
            font,
            600,
            if preview.is_some() { p.action } else { p.ink },
        );
        for (n, x, icon) in [
            (-1, next - 32. - more, "material:chevron_left_rounded"),
            (1, next, "material:chevron_right_rounded"),
        ] {
            ui.mark(
                r(x - 16., b.y + (month_h - 32.) * 0.5, 32., 32.),
                Action::Month(n),
                icon,
                20.,
                p.ink,
            )
        }
        if home {
            let btn = r(next - 69., b.y, 42., 32.);
            ui.hit(Action::Today, btn, 8.);
            if ui.inputs.drag.is_some_and(|v| {
                v.can_move
                    && btn.contains(v.point.0, v.point.1)
                    && (self.items[v.index].undated || self.items[v.index].day != self.today)
            }) {
                ui.c.round(btn, 8., p.selected);
            }
            ui.c.center(btn, "今天", 13., 500, p.action)
        }
        for (i, label) in ["一", "二", "三", "四", "五", "六", "日"]
            .iter()
            .enumerate()
        {
            ui.c.center(
                r(b.x + step * i as f32, top, step, week_h),
                label,
                12.5,
                500,
                if i >= 5 {
                    crate::graphics::blend(p.paper, p.muted, 0.70)
                } else {
                    p.muted
                },
            );
        }
        for day in cells {
            let slot_box = slot_box(day);
            let press = ui.inputs.todo_motion.scale[day as usize];
            let cell = slot_box.inset(2.).inset((1. - press) * line / 2.);
            let active = selected_month && day == self.selected.day;
            let target = preview == Some(day);
            let today = Day::new(d.year, d.month, day) == Some(self.today);
            let fill = if target {
                1.
            } else if selected_month && preview.is_none() {
                ui.inputs.todo_motion.fill[day as usize]
            } else {
                0.
            };
            if (today || active && preview.is_some()) && fill < 1. {
                ui.c.round(cell, 9., p.selected);
                ui.c.rim(cell, 9., p.accent, 0.26);
            }
            if fill > 0. {
                ui.c.shadow(cell, 9., p.accent, 0.24 * fill, 8, 2.);
                ui.c.round_a(cell, 9., p.accent, fill);
            }
            if ui.inputs.drag.is_some() {
                ui.inputs.areas.push((Action::Day(day), slot_box));
            } else if !self.busy {
                ui.hit(Action::Day(day), slot_box, 9.);
            }
            let marks = if selected_month {
                self.days[day as usize]
            } else {
                DayMarks::default()
            };
            let has_draft = self.calendar_drafts.has(Day {
                year: d.year,
                month: d.month,
                day,
            });
            let marked = marks.count > 0 || has_draft;
            let color =
                crate::graphics::blend(if today { p.action } else { p.ink }, 0xffffff, fill);
            let lift = if marked { 3.5 } else { 1.5 };
            ui.c.center(
                cell.offset(0., -lift),
                &day.to_string(),
                14. * press,
                if active || target || today { 600 } else { 400 },
                color,
            );
            if marked {
                let shown = marks.count.min(if has_draft { 2 } else { 4 });
                let count = shown as f32;
                let dot = if marks.incomplete {
                    p.accent
                } else if p.dark {
                    0x6ee2bb
                } else {
                    0x167446
                };
                let ink = crate::graphics::blend(dot, 0xffffff, fill);
                let alpha = if marks.incomplete {
                    0.76 + 0.12 * fill
                } else {
                    0.60 - 0.05 * fill
                };
                let y = cell.mid().1 + (cell.h * 0.32).min(9.);
                let start = cell.mid().0 - if has_draft && shown > 0 { 5. } else { 0. };
                for i in 0..shown {
                    let x = start + (i as f32 - (count - 1.) * 0.5) * 6.4;
                    ui.c.round_a(r(x - 2., y - 2., 4., 4.), 2., ink, alpha);
                }
                if has_draft {
                    let cx = cell.mid().0 + count * 3.2;
                    ui.c.round(
                        r(cx - 3.8, y - 1.6, 7.6, 3.2),
                        1.6,
                        crate::graphics::blend(
                            if p.dark { 0xf5b85e } else { 0xb85a0d },
                            0xffffff,
                            fill,
                        ),
                    );
                }
            }
        }
    }
    fn task_rail(&mut self, ui: &mut Ui, side: R) {
        let p = ui.p;
        let scale = ui.c.text_scale();
        let leading = (22. * scale).ceil().max(32.) + (12.5 * 16. / 12. * scale).round() + 10.;
        let step = (18.9 * scale + 10.).ceil().max(30.) + 4.;
        let calendar_h = (side.h - 99.).clamp(leading + 132., leading + 6. * step);
        let d = self.selected;
        let weeks =
            (Day::new(d.year, d.month, 1).unwrap().weekday() - 1 + Day::days(d.year, d.month) + 6)
                / 7;
        let calendar_bottom = leading + (calendar_h - leading) / 6. * weeks as f32 + 8.;
        let pending_h = 38f32.max((16. * scale).round() + 18.4);
        let routine_h = 34f32.max((18. * scale).round() + 12.);
        let header = (22. * scale).round() + 8.;
        let row_h = (20. * scale).round() + 16.;
        let field_h = (18. * scale).round() + 15.;
        let count = self.plan.labels.len();
        let field_y = calendar_bottom
            + 6.
            + pending_h
            + routine_h
            + 21.
            + header
            + if count > 0 {
                row_h * count as f32 + 10.
            } else {
                0.
            };
        let warning = if self.task_rail.warning.is_some() {
            (16. * scale).round() + 6.
        } else {
            0.
        };
        let max = (field_y + field_h + warning + 14. - side.h).max(0.);
        let viewport = side;
        let at_end =
            self.task_rail.extent > 0. && self.task_rail.offset >= self.task_rail.extent - 0.25;
        if std::mem::take(&mut self.task_rail.follow_input) || at_end {
            self.task_rail.offset = max;
        }
        self.task_rail.extent = max;
        self.task_rail.offset = self.task_rail.offset.clamp(0., max);
        ui.inputs.rail_view = Some((viewport, max));
        let start = ui.inputs.areas.len();
        ui.c.clip(viewport);
        let side = side.offset(0., -self.task_rail.offset);
        self.calendar(ui, r(side.x, side.y, side.w, calendar_h), false);
        let mut y = side.y + calendar_bottom;
        let end = viewport.y + viewport.h;
        ui.separator(r(side.x, y, side.w, 1.));
        y += 6.;
        for (a, name, icon) in [
            (Action::Pending, "未完成清单", "feature:clipboardText"),
            (Action::Tools, "管理固定待办", "system:date"),
        ] {
            let b = r(
                side.x,
                y,
                side.w,
                if a == Action::Pending {
                    pending_h
                } else {
                    routine_h
                },
            );
            let selected = a == Action::Pending && self.pending;
            if selected {
                ui.c.round(b, 8., p.selected);
            }
            ui.hit(a, b, 8.);
            let primary = a == Action::Pending;
            let size = if primary { 19. } else { 17. };
            ui.c.colored_icon(
                icon,
                b.x + 8. + size / 2.,
                b.mid().1,
                size,
                false,
                if self.busy || !self.loaded {
                    0.38
                } else if primary {
                    1.
                } else {
                    0.85
                },
            );
            let badge = if primary && self.today_counts.0 > 0 {
                pending_badge(
                    ui,
                    b.x + b.w - 27.,
                    b.mid().1,
                    self.today_counts.0,
                    self.has_overdue,
                )
            } else {
                0.
            };
            ui.c.text(
                r(b.x + 16. + size, b.y, b.w - 60. - badge, b.h),
                name,
                13.,
                if primary { 600 } else { 500 },
                if selected {
                    p.action
                } else if primary {
                    p.ink
                } else {
                    p.supporting()
                },
            );
            ui.c.material(
                "chevron_right_rounded",
                b.x + b.w - 16.,
                b.mid().1,
                16.,
                crate::graphics::blend(p.paper, p.muted, 0.7),
            );
            y += b.h;
        }
        y += 10.;
        ui.separator(r(side.x, y, side.w, 1.));
        y += 11.;
        ui.c.text(
            r(side.x + 3., y, side.w - 32., header),
            "标签",
            16.,
            600,
            p.ink,
        );
        let labels = self
            .draft
            .as_ref()
            .filter(|_| self.editing.is_none())
            .map_or(&self.draft_labels, |d| &d.labels);
        if count > 0 {
            ui.c.text(
                r(side.x + 8. + 32. * scale, y, 50. * scale, header),
                &count.to_string(),
                12.,
                600,
                p.muted,
            );
            if !labels.is_empty() {
                let selected = format!("已选 {}", labels.len());
                let width = ui.c.measure(&selected, 12., 600).ceil() + 1.;
                ui.c.text(
                    r(side.x + side.w - 3. - width, y, width, header),
                    &selected,
                    12.,
                    600,
                    p.action,
                );
            }
        }
        y += header + if count > 0 { 1. } else { 0. };
        let first = ((viewport.y - y) / row_h).floor().max(0.) as usize;
        for (i, label) in self.plan.labels.iter().enumerate().skip(first) {
            let top = y + i as f32 * row_h;
            if top >= end {
                break;
            }
            let b = r(side.x + 3., top, side.w - 34., row_h);
            let selected = labels.contains(label);
            if selected {
                ui.c.round(r(b.x, b.y, b.w + 28., row_h), 9., p.selected)
            }
            if self.editing.is_none() && !self.busy {
                ui.hit(Action::UseLabel(i), b, 7.)
            }
            let cy = b.mid().1;
            ui.c.round(
                r(b.x + 9., cy - 4., 8., 8.),
                4.,
                planner::tag_color(label, p.dark),
            );
            ui.c.text(
                r(b.x + 29., top, b.w - 60., row_h),
                label,
                14.,
                if selected { 600 } else { 500 },
                if selected { p.action } else { p.ink },
            );
            if selected {
                ui.c.icon("check", b.x + b.w - 12., cy, 16., Some(p.action));
            } else {
                let value = self.label_counts.get(label).copied().unwrap_or(0);
                ui.c.center(
                    r(b.x + b.w - 26., top, 26., row_h),
                    &value.to_string(),
                    13.,
                    400,
                    p.supporting(),
                );
            }
            let action = Action::ForgetLabel(i);
            let remove = r(b.x + b.w, cy - 14., 28., 28.);
            if !self.busy {
                ui.hit(action, remove, 7.);
            }
            let hovered = [Some(action), Some(Action::UseLabel(i))].contains(&ui.inputs.hot)
                || ui.inputs.focus == Some(action);
            ui.c.material(
                "close_rounded",
                remove.mid().0,
                cy,
                14.,
                if hovered {
                    p.supporting()
                } else {
                    crate::graphics::blend(p.paper, p.muted, 0.52)
                },
            );
        }
        let field = r(side.x + 3., side.y + field_y, side.w - 6., field_h);
        let cy = field.mid().1;
        let enabled = self.loaded && !self.busy && !self.switching;
        let focused = self.task_rail.editing;
        let has_text = !self.task_rail.text.trim().is_empty();
        if field.y < end && field.y + field.h > viewport.y {
            if enabled {
                ui.hit(Action::NewLabel, field, 8.);
            }
            if focused || self.task_rail.warning.is_some() {
                ui.c.round(field, 8., p.paper);
                ui.c.rim(
                    field,
                    8.,
                    if self.task_rail.warning.is_some() {
                        p.danger
                    } else {
                        p.accent
                    },
                    0.8,
                );
            }
            let faint = crate::graphics::blend(p.paper, p.muted, 0.73);
            ui.c.material("add_rounded", field.x + 12., cy, 14.5, faint);
            let line = (18. * scale).round() + 2.;
            let edit = r(
                field.x + 25.,
                cy - line * 0.5,
                field.w - if has_text { 54. } else { 33. },
                line,
            );
            if edit.y >= viewport.y && edit.y + edit.h <= end {
                ui.inputs.label_edit = Some(edit);
            }
            if !focused || ui.inputs.label_edit.is_none() {
                if self.task_rail.text.is_empty() {
                    ui.c.text(edit, "新标签", 13., 400, faint)
                } else {
                    ui.c.text(edit, &self.task_rail.text, 13., 400, p.ink)
                }
            }
            if has_text {
                let button = r(field.x + field.w - 27., cy - 13., 26., 26.);
                if enabled {
                    ui.hit(Action::CreateLabel, button, 7.);
                }
                let ink = if enabled { p.action } else { p.muted };
                let x = button.mid().0;
                ui.c.stroke((x + 5., cy - 5.), (x + 5., cy + 1.), 1.4, ink);
                ui.c.stroke((x + 5., cy + 1.), (x - 5., cy + 1.), 1.4, ink);
                for dy in [-3., 3.] {
                    ui.c.stroke((x - 2., cy + 1. + dy), (x - 5., cy + 1.), 1.4, ink);
                }
            }
        }
        if let Some(message) = self.task_rail.warning {
            ui.c.text(
                r(field.x, field.y + field.h, field.w, warning),
                message,
                12.,
                400,
                p.danger,
            );
        }
        ui.c.pop();
        for (_, area) in &mut ui.inputs.areas[start..] {
            let bottom = (area.y + area.h).min(end);
            area.y = area.y.max(viewport.y);
            area.h = (bottom - area.y).max(0.);
        }
        ui.inputs.areas.retain(|(_, v)| v.h > 1.);
        ui.scrollbar(
            ScrollPane::TaskRail,
            r(viewport.x, viewport.y, viewport.w + 11., viewport.h),
            self.task_rail.offset,
            max,
            14.,
            if p.dark { 0.28 } else { 0.15 },
        );
    }

    pub(super) fn can_postpone(&self, row: &Item) -> bool {
        self.pending
            && !row.routine
            && !row.repeated
            && !row.undated
            && !row.done
            && row.day < self.today
    }
    pub(super) fn pending_section(&self, index: usize) -> Option<&'static str> {
        if !self.pending || self.backlog.group != 0 {
            return None;
        }
        let group = *self.backlog.groups.get(index)?;
        if index != 0 && self.backlog.groups[index - 1] == group {
            return None;
        }
        match group {
            1 => Some("今天"),
            2 => Some("逾期"),
            3 => Some("之后"),
            4 => Some("未安排日期"),
            _ => None,
        }
    }
    fn first_launcher(&self, ui: &mut Ui, list: R) -> bool {
        if !self.first_open
            || self.pending
            || self.selected != self.today
            || !self.input.is_empty()
            || self.editing.is_some()
            || !self.staged.is_empty()
            || self.busy
            || self.switching
        {
            return false;
        }
        let p = ui.p;
        let s = ui.c.text_scale();
        let key = self.preferences.effective_input().shortcut;
        let keys = key != settings::Shortcut::None;
        let cap = if keys {
            ui.c.measure(key.name(), 12.5, 600).ceil() + 22.
        } else {
            24.
        };
        let caption = "搜索应用、文件和收藏";
        let text =
            ui.c.measure(caption, 13., 400)
                .ceil()
                .max(ui.c.measure("快速启动", 16., 600));
        let width = (text + cap + 112.).max(316.).min(list.w - 12.);
        let two = width >= text + cap + 89. && list.h >= (46. * s + 28.).ceil() + 12.;
        let height = if two {
            (46. * s + 28.).ceil()
        } else {
            (24. * s + 24.).ceil()
        };
        if list.h < height + 12. || width < cap + 76. + ui.c.measure("快速启动", 16., 600) {
            return false;
        }
        let (mx, cy) = list.mid();
        let card = r(
            (mx - width * 0.5).round(),
            (cy - height * 0.5).round(),
            width,
            height,
        );
        let hot = ui.inputs.hot == Some(Action::TryLauncher)
            || ui.inputs.focus == Some(Action::TryLauncher);
        ui.c.round(card, 16., if hot { p.selected } else { p.soft });
        ui.c.rim(card, 16., if hot { p.action } else { p.line }, 0.8);
        ui.c.icon("brand", card.x + 33., cy, 34., None);
        let x = card.x + 60.;
        let label_h = (23. * s).ceil();
        ui.c.text(
            r(
                x,
                cy - if two { label_h + 1. } else { label_h * 0.5 },
                width - 78. - cap,
                label_h,
            ),
            "快速启动",
            16.,
            600,
            p.ink,
        );
        if two {
            ui.c.text(
                r(x, cy + 2., width - 78. - cap, 20. * s),
                caption,
                13.,
                400,
                p.supporting(),
            );
        }
        let h = (18. * s).ceil() + 9.;
        let badge = r(card.x + width - cap - 16., cy - h * 0.5, cap, h);
        if keys {
            ui.c.round(badge, 8., p.paper);
            ui.c.rim(badge, 8., p.line, 0.75);
            ui.c.center(badge, key.name(), 12.5, 600, p.action);
        } else {
            ui.c.icon("right", badge.mid().0, cy, 16., Some(p.action));
        }
        ui.hit(Action::TryLauncher, card, 16.);
        true
    }
    pub(super) fn tasks(&mut self, ui: &mut Ui, area: R, now: Instant) {
        let p = ui.p;
        let scale = ui.c.text_scale();
        let (rail, b) = ui.sheet(area, 500.);
        let total = self.visible.len()
            + if self.hide_done && !self.pending {
                self.done
            } else {
                0
            };
        let ratio = self.done as f32 / total.max(1) as f32;
        ui.inputs
            .todo_motion
            .update(self.selected, ratio, ui.inputs.down, now, self.motion);
        let mut y = b.y;
        if let Some(side) = rail {
            self.calendar_open = false;
            self.task_rail(ui, side)
        } else if !self.pending {
            y -= if area.h / scale < 390. { 11. } else { 6. };
            let edge = b.x + b.w;
            let small = area.w / scale < 460.;
            let tools = if small {
                36.
            } else {
                43. + 78. * scale - 4. * (scale - 1.).min(1.)
            };
            let left = edge - tools - 36.;
            let badge = self.today_counts.0;
            let extra = if badge > 0 {
                ui.c.measure(&badge.to_string(), 12., 600) + 16.
            } else {
                0.
            };
            let pending_w = (108. + extra + 65. * (scale - 1.)
                - 4. * (13. * scale / 14. - 1.).clamp(0., 1.))
            .min((left - b.x - 100.).max(54.));
            let pending_h = 32f32.max((18. * scale).round() + 8.);
            let control_y = y + (pending_h - 32.) * 0.5;
            self.calendar(
                ui,
                r(
                    b.x,
                    control_y,
                    (left - pending_w - b.x - 3.).clamp(48., 162. * scale),
                    36.,
                ),
                true,
            );
            let btn = r(left - pending_w, y + 2., pending_w, pending_h);
            if !self.pending && !self.busy {
                ui.hit(Action::Pending, btn, 16.);
            }
            ui.c.rim(
                btn,
                16.,
                if self.has_overdue { p.danger } else { p.line },
                if self.has_overdue { 0.35 } else { 0.65 },
            );
            let summary = if badge > 0 && btn.w >= 114. {
                let w = extra - 5.;
                let h = (16. * scale).round() + 2.;
                let bubble = r(left - 10. - w, btn.mid().1 - h * 0.5, w, h);
                let ink = if self.has_overdue { p.danger } else { p.muted };
                ui.c.round(
                    bubble,
                    9.,
                    if self.has_overdue {
                        crate::graphics::blend(p.paper, p.danger, 0.13)
                    } else {
                        p.soft
                    },
                );
                ui.c.center(bubble, &badge.to_string(), 12., 600, ink);
                w
            } else {
                0.
            };
            if btn.w >= 102. {
                ui.c.material(
                    "pending_actions_outlined",
                    btn.x + 17.,
                    btn.mid().1,
                    15.,
                    if self.has_overdue { p.danger } else { p.muted },
                );
                ui.c.text(
                    r(btn.x + 32., btn.y, btn.w - 36. - summary, btn.h),
                    "未完成清单",
                    13.,
                    500,
                    p.ink,
                );
            } else {
                ui.c.center(
                    btn,
                    if btn.w >= 77. {
                        "未完成清单"
                    } else {
                        "未完成"
                    },
                    13.,
                    500,
                    p.ink,
                );
            }
            let tag = r(left, control_y, 36., 36.);
            let manage = r(edge - tools, control_y, tools, 36.);
            if !self.busy {
                ui.hit(Action::ManageLabels, tag, 8.);
                ui.hit(Action::Tools, manage, 8.);
            }
            ui.c.material("sell_outlined", tag.mid().0, tag.mid().1, 17.5, p.muted);
            ui.c.colored_icon(
                "system:date",
                if small {
                    manage.mid().0
                } else {
                    manage.x + 17.5
                },
                manage.mid().1,
                if small { 19. } else { 17. },
                false,
                if self.busy || !self.loaded {
                    0.38
                } else {
                    0.88
                },
            );
            if !small {
                ui.c.text(
                    r(manage.x + 34., control_y, tools - 34., 36.),
                    "管理固定待办",
                    13.,
                    500,
                    p.muted,
                );
            }
            y += pending_h + 8.;
        }
        let editing_row = self.editing.as_ref().and_then(|edit| {
            self.visible
                .iter()
                .position(|&i| self.items[i].id == edit.id)
        });
        if self.pending && (self.editing.is_none() || editing_row.is_some()) {
            let panel = r(b.x, y, b.w, (b.y + b.h - y).max(1.));
            let drag_calendar = rail.is_none() && ui.inputs.drag.is_some_and(|v| v.can_move);
            self.pending_view(ui, panel, editing_row, drag_calendar);
            self.task_overlays(ui, b, area, drag_calendar);
            return;
        }
        {
            let short = b.h < 255.;
            if !short {
                let wide = rail.is_some();
                let tight = b.w / scale < 560.;
                let ring_h = (18. * scale).round() + 8.;
                let block = if wide {
                    ui.title_h(b.w)
                } else {
                    42f32.max(16. + ring_h)
                };
                let height = if wide { block - 28. } else { block };
                let header = r(b.x, y, b.w, height);
                let day = self.selected;
                let title = if self.pending {
                    "未完成清单".to_owned()
                } else if day == self.today {
                    "今天".to_owned()
                } else if wide {
                    format!("{}月{}日", day.month, day.day)
                } else {
                    "待办".to_owned()
                };
                let font = if !wide {
                    14.5
                } else if tight {
                    20.
                } else {
                    23.
                };
                let title_w = ui.c.heading(r(b.x, y, b.w, height), &title, font, p.ink);
                let mut x = b.x + title_w + if wide { 9. } else { 8. };
                let cy = header.mid().1;
                if total > 0 && self.loaded {
                    let count = if self.pending {
                        format!("{total} 项")
                    } else {
                        format!("{}/{}", self.done, total)
                    };
                    let w = ui.c.measure(&count, 13., 600) + 36.;
                    let ring = r(x, cy - ring_h * 0.5, w, ring_h);
                    let complete = !self.pending && total == self.done;
                    let green = if p.dark { 0x6ee2bb } else { 0x167446 };
                    let ink = if complete { green } else { p.muted };
                    ui.c.round(
                        ring,
                        13.,
                        if complete {
                            crate::graphics::blend(p.paper, green, 0.12)
                        } else {
                            p.soft
                        },
                    );
                    ui.c.rim(
                        ring,
                        13.,
                        if complete { green } else { p.line },
                        if complete { 0.32 } else { 1. },
                    );
                    if complete {
                        ui.c.material("check_circle_rounded", x + 15.5, cy, 15., green);
                    } else {
                        ui.c.outline(r(x + 9.2, cy - 6.3, 12.6, 12.6), true, 2.2, p.line);
                        if !self.pending {
                            ui.c.progress_arc(x + 15.5, cy, ui.inputs.todo_motion.amount, p.accent);
                        }
                    }
                    ui.c.text(r(x + 28., y, w - 32., height), &count, 13., 600, ink);
                    x += w + 12.;
                }
                if !self.pending && wide && !tight {
                    let weekday =
                        ["一", "二", "三", "四", "五", "六", "日"][(day.weekday() - 1) as usize];
                    let date = if day == self.today {
                        format!("{}月{}日 周{weekday}", day.month, day.day)
                    } else {
                        format!("周{weekday}")
                    };
                    let w = ui.c.measure(&date, 14., 400).ceil() + 4.;
                    ui.c.text(r(x, y, w, height), &date, 14., 400, p.muted);
                    x += w + 6.;
                }
                let right = b.x + b.w;
                if self.done > 0 && !self.pending {
                    let text = if self.hide_done {
                        format!("显示已完成 ({})", self.done)
                    } else {
                        "收起已完成".to_owned()
                    };
                    let scope = (ui.c.measure(&self.scope_label(false).0, 12., 400) + 28.)
                        .min((right - x - 108.).max(0.));
                    let w = (ui.c.measure(&text, 12., 600) + 31.)
                        .ceil()
                        .min((right - x - scope).max(0.));
                    let btn = r(right - scope - w, cy - 14., w, 28.);
                    if w > 24. {
                        ui.hit(Action::Filter, btn, 8.);
                        let ink = if self.hide_done { p.action } else { p.muted };
                        ui.c.material(
                            if self.hide_done {
                                "check_circle_outline_rounded"
                            } else {
                                "visibility_off_outlined"
                            },
                            btn.x + 11.,
                            cy,
                            13.5,
                            ink,
                        );
                        ui.c.text(
                            r(btn.x + 23., btn.y, w - 24., btn.h),
                            &text,
                            12.,
                            if self.hide_done { 600 } else { 500 },
                            ink,
                        );
                        x = btn.x + w + 6.;
                    }
                }
                self.scope_status(ui, r(x, y, right - x, height));
                y += if wide { block - 14. } else { block };
            }
            let available = b.y + b.h - y;
            let compact = available < 225. && editing_row.is_none();
            y += self.composing_line(ui, r(b.x, y, b.w, available), editing_row.is_some())
                + if compact { 6. } else { 13. };
            if short && self.done > 0 && !self.pending {
                ui.button(
                    r(b.x, y, 108., 25.),
                    Action::Filter,
                    if self.hide_done {
                        "显示已完成"
                    } else {
                        "收起已完成"
                    },
                    false,
                );
                y += 26.;
            }
        }
        let list = r(b.x, y, b.w, (b.y + b.h - y).max(1.));
        let alpha = ui.inputs.todo_motion.opacity(now);
        let faded = self.entry.is_none() && alpha < 1. && ui.c.begin_fade(list, alpha);
        if self.visible.is_empty() {
            self.scroll = 0.;
            if self.loaded && !self.first_launcher(ui, list) {
                let s = if self.pending {
                    "没有未完成的待办"
                } else if self.done > 0 {
                    "当天事项已全部完成"
                } else {
                    "当天还没有待办记录"
                };
                if list.h >= 90. {
                    ui.c.icon(
                        "material:event_available_outlined",
                        list.mid().0,
                        list.mid().1 - 21.,
                        24.,
                        Some(p.muted),
                    )
                }
                ui.c.center(
                    if list.h >= 90. {
                        list.offset(0., 13.)
                    } else {
                        list
                    },
                    s,
                    14.,
                    500,
                    p.muted,
                );
            }
        }
        self.layout_files(ui.c, list.w, area.w >= 900., p);
        self.photos.begin_frame();
        let height = self.task_offsets.last().copied().unwrap_or_default();
        self.restore_task_position(list.h);
        let extra = editing_row.map_or(0., |n| {
            let base = self.task_offsets[n + 1] - self.task_offsets[n];
            self.inline_height(ui.c, list.w - 8., base, list.h, 2.) - base
        });
        if let Some(n) = editing_row {
            let top = self.task_offsets[n];
            let bottom = self.task_offsets[n + 1] + extra;
            self.scroll = self.scroll.min(top).max(bottom - list.h);
        }
        let max = (height + extra - list.h).max(0.);
        self.scroll = self.scroll.clamp(0., max);
        ui.inputs.max_scroll = max;
        ui.inputs.task_list = Some(list);
        let drag = ui.inputs.drag;
        let from = drag.and_then(|d| self.visible.iter().position(|i| *i == d.index));
        let destination = drag.and_then(|d| self.task_drop_position(list, d.point, d.popup));
        ui.c.clip(list);
        let first = self
            .task_offsets
            .partition_point(|v| *v <= self.scroll - extra.max(0.))
            .saturating_sub(1);
        for (n, &index) in self.visible.iter().enumerate().skip(first) {
            let item = &self.items[index];
            let offset = self.task_offsets[n];
            let line = self.task_offsets[n + 1] - offset;
            let mut y = list.y + offset - self.scroll
                + if editing_row.is_some_and(|v| v < n) {
                    extra
                } else {
                    0.
                };
            let mut line = line + if editing_row == Some(n) { extra } else { 0. };
            if editing_row.is_none() && y < list.y + list.h {
                y = ui.inputs.placements.y(
                    (
                        "today",
                        &item.id,
                        self.selected.year,
                        self.selected.month,
                        self.selected.day,
                    ),
                    self.visible.len(),
                    self.scroll,
                    y,
                );
            }
            if y + line <= list.y {
                continue;
            }
            if let Some(title) = self.pending_section(n) {
                let ink = if title == "逾期" { p.danger } else { p.ink };
                ui.c.text(r(list.x + 5., y, list.w - 10., 32.), title, 14., 600, ink);
                y += 32.;
                line -= 32.;
                if y + line <= list.y {
                    continue;
                }
            }
            if y >= list.y + list.h {
                break;
            }
            if editing_row == Some(n) {
                self.inline_edit(ui, r(list.x + 1., y + 1., list.w - 8., line - 2.));
                continue;
            }
            if self.located_task.as_ref() == Some(&item.id) {
                ui.c.round(r(list.x, y + 1., list.w - 6., line - 2.), 8., p.selected);
                ui.c.round(r(list.x, y + 6., 2., line - 12.), 1., p.accent)
            }
            let actions = action_space(list.w);
            let routine = if item.routine {
                self.plan.rule(&item.id, item.day)
            } else {
                None
            };
            let check_height = self.checklists.get(index).map_or(0., |view| view.height);
            let region = r(list.x, y, task_width(list.w), line - check_height);
            let hover = ui.inputs.task_hover(index);
            let copied = self
                .copied_task
                .as_ref()
                .is_some_and(|(id, d)| *id == item.id && *d == item.day);
            if hover > 0. && !self.busy {
                ui.c.round_a(
                    r(list.x, y + 1., list.w - 6., line - 2.),
                    8.,
                    p.ink,
                    0.036 * hover,
                );
            }
            let featured = self.file_rows.featured(index);
            let center = if featured { region.mid().1 } else { y + 23. };
            {
                let top = (center - 17.).max(list.y);
                let bottom = (center + 17.).min(list.y + list.h);
                if !self.busy && bottom > top {
                    ui.hit(
                        Action::Options(index),
                        r(region.x + region.w + actions, top, 32., bottom - top),
                        7.,
                    );
                }
                ui.c.icon(
                    "material:more_horiz_rounded",
                    region.x + region.w + actions + 16.,
                    center,
                    18.,
                    Some(p.muted),
                )
            }
            let check = r(region.x + 11., center - 9., 18., 18.);
            if !self.busy {
                let top = list.y.max(y);
                let bottom = (list.y + list.h).min(y + region.h);
                let toggle_end = bottom.min(center + 17.);
                let toggle_start = top.max(center - 17.);
                if check_height == 0. && toggle_end > toggle_start {
                    ui.hit(
                        Action::Toggle(index),
                        r(list.x + 3., toggle_start, 34., toggle_end - toggle_start),
                        7.,
                    );
                }
                if bottom > top && (self.editing.is_none() || editing_row.is_some()) {
                    ui.hit(
                        Action::Revise(index),
                        r(list.x + 37., top, region.w + actions - 37., bottom - top),
                        7.,
                    )
                }
            }
            if !self.busy && self.panel.is_none() && (hover > 0. || copied) {
                let top = (center - 16.).max(list.y);
                let bottom = (center + 16.).min(list.y + list.h);
                if bottom > top {
                    for (j, (action, key, tint)) in [
                        (
                            Action::TaskDetails(index),
                            "material:sell_outlined",
                            if item.metadata.is_some() {
                                p.action
                            } else {
                                p.muted
                            },
                        ),
                        (
                            Action::TaskCopy(index),
                            if copied { "check" } else { "copy" },
                            if copied { p.action } else { p.muted },
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        let width = actions / 2.;
                        let x = region.x + region.w + width * j as f32;
                        let alpha = if j == 1 && copied { 1. } else { hover };
                        if alpha == 0. {
                            continue;
                        }
                        ui.hit(action, r(x, top, width, bottom - top), 7.);
                        ui.c.icon(
                            key,
                            x + width * 0.5,
                            center,
                            16.,
                            Some(crate::graphics::blend(p.paper, tint, alpha)),
                        );
                    }
                }
            }
            let scale = if item.done {
                self.checklists
                    .draw_completion(ui, index, check, now, self.motion)
            } else {
                1.
            };
            let check = check.inset((1. - scale) * 9.);
            if check_height > 0. {
                ui.c.material(
                    if item.done {
                        "task_alt_rounded"
                    } else {
                        "checklist_rounded"
                    },
                    check.mid().0,
                    center,
                    19. * scale,
                    if item.done { p.muted } else { p.action },
                );
            } else if item.done {
                ui.c.round(check, 5.5, p.accent);
                ui.c.icon(
                    "check",
                    check.mid().0,
                    check.mid().1,
                    15. * scale,
                    Some(0xffffff),
                );
            } else {
                let action = Action::Toggle(index);
                let tint = if self.busy {
                    crate::graphics::blend(p.paper, p.muted, 0.28)
                } else {
                    crate::graphics::blend(
                        crate::graphics::blend(p.paper, p.muted, 0.75),
                        crate::graphics::blend(p.paper, p.accent, 0.78),
                        ui.inputs.hover_level(action),
                    )
                };
                ui.c.stroke_round(check, 5.5, tint, 1.5)
            }
            let parent;
            let key = if item.routine {
                parent = planner::attachment_key(&item.id, item.day);
                &parent
            } else {
                &item.id
            };
            let files = self.plan.files.get(key).map_or(&[][..], |v| v.as_slice());
            let stamp = task_stamp(ui.c, item, routine, region.w);
            let end = region.x + region.w;
            let width = stamp.width;
            if routine.is_some() {
                let tag = r(end - width - 4., center - 11., width, 22.);
                ui.c.round(tag, 11., p.canvas);
                ui.c.rim(tag, 11., p.line, 0.8);
                ui.c.material("event_repeat_rounded", tag.x + 12., center, 12., p.muted);
                ui.c.text(
                    r(tag.x + 22., tag.y, width - 27., tag.h),
                    &stamp.text,
                    11.5,
                    500,
                    p.muted,
                );
            } else if width > 0. {
                let tag = r(end - width - 4., center - 11., width, 22.);
                ui.c.round(tag, 11., p.selected);
                ui.c.rim(
                    tag,
                    11.,
                    crate::graphics::blend(p.selected, p.accent, 0.24),
                    0.85,
                );
                let top = tag.y.max(list.y);
                let h = (tag.y + tag.h).min(list.y + list.h) - top;
                if !self.busy && h > 8. {
                    ui.hit(Action::TaskTime(index), r(tag.x, top, width, h), 11.);
                }
                ui.c.material("schedule_rounded", tag.x + 13., center, 12., p.action);
                if width > 28. {
                    ui.c.text(
                        r(tag.x + 23., tag.y, width - 26., tag.h),
                        &stamp.text,
                        11.5,
                        600,
                        p.action,
                    );
                }
            }
            let trailing = stamp.space();
            let file_space = self.file_rows.draw(
                ui,
                &self.worker,
                &mut self.photos,
                files,
                attachments::Line {
                    index,
                    region,
                    list,
                    center,
                    trailing,
                    enabled: !self.busy,
                },
            );
            let x = region.x + TEXT_INSET;
            let labels = self.file_rows.label_width(index);
            let width = body_width(region.w, trailing + file_space + labels);
            let mut below = y + 11.;
            let muted = self
                .checklists
                .body_progress(index, item.done, now, self.motion);
            let mut ink = p.task_ink(item);
            ink.body = crate::graphics::blend(p.ink, p.muted, muted);
            if !featured {
                if let Some(body) = ui.c.task_paragraph(&item.text, x, below, width, ink) {
                    below += body.height();
                    ui.inputs.task_lines.push((index, body));
                } else {
                    below += 22.;
                }
            }
            let detail_width = body_width(region.w, 0.);
            if attachments::show_detail(item) {
                ui.c.text(
                    r(x, below, detail_width, 22.),
                    &item.details,
                    13.,
                    400,
                    p.muted,
                );
                below += 22.;
            }
            if let Some(metadata) = &item.metadata {
                let area = if labels > 0. {
                    r(x + width + 8., center - 11., labels - 8., 22.)
                } else {
                    r(x, below, detail_width, 22.)
                };
                task_metadata(ui, metadata, area);
            }
            if let Some(rule) = routine.filter(|_| check_height > 0.) {
                self.checklists.draw(
                    ui,
                    list,
                    index,
                    y + region.h - 8.,
                    rule,
                    !self.busy && self.editing.is_none(),
                    self.motion,
                );
            }
            if n + 1 < self.visible.len() {
                ui.separator(r(
                    region.x + 39.,
                    y + line - 1.,
                    region.w + actions - 15.,
                    1.,
                ));
            }
            if let Some(src) = from {
                if src == n {
                    ui.c.round_a(r(list.x, y, list.w, line), 0., p.paper, 0.72);
                } else if destination == Some(n) {
                    let at = if src < n { y + line - 2. } else { y };
                    ui.c.round(r(list.x + 6., at, list.w - 12., 2.), 1., p.accent);
                    ui.c.round(r(list.x + 4., at - 2., 6., 6.), 3., p.accent);
                }
            }
        }
        ui.scrollbar(ScrollPane::Tasks, list, self.scroll, max, 14., 0.5);
        ui.c.pop();
        if faded {
            ui.c.end_popup();
        }
        self.task_overlays(ui, b, area, rail.is_none());
    }

    fn task_overlays(&self, ui: &mut Ui, b: R, area: R, compact_calendar: bool) {
        let drag = ui.inputs.drag;
        let p = ui.p;
        if compact_calendar && (self.calendar_open || drag.is_some_and(|v| v.popup && v.can_move)) {
            let popup = r(b.x, b.y + 3., b.w.min(286.), b.h.min(286.));
            ui.inputs.calendar_overlay = Some(popup);
            ui.inputs.edit = None;
            if drag.is_none() {
                ui.inputs.areas.clear();
                ui.inputs
                    .areas
                    .push((Action::Calendar, r(0., 32., area.w, area.y + area.h - 32.)));
            }
            ui.c.shadow(popup, 12., 0, 0.13, 13, 4.);
            ui.c.round(popup, 12., p.paper);
            ui.c.rim(popup, 12., p.line, 1.);
            self.calendar(ui, popup.inset(8.), false);
        }
        if let Some(d) = drag {
            d.feedback(ui, &self.items[d.index], area);
        }
    }
}
