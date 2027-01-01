//! Pending tasks open their calendar day. Editing stays in this list and
//! retains the original scroll position and all previously loaded pages.
use super::*;
fn clipped(frame: R, list: R) -> Option<R> {
    let top = frame.y.max(list.y);
    let bottom = (frame.y + frame.h).min(list.y + list.h);
    (bottom > top).then(|| r(frame.x, top, frame.w, bottom - top))
}
fn date_height(scale: f32) -> f32 {
    (16. * scale + 4.).round()
}
fn group_height(scale: f32) -> f32 {
    (20. * scale + 14.).round()
}
fn postpone_width(scale: f32) -> f32 {
    (29. + 50. * scale).round()
}
fn files_for<'a>(plan: &'a Plan, item: &Item) -> &'a [planner::Attachment] {
    let group;
    let id = if item.routine {
        group = planner::attachment_key(&item.id, item.day);
        &group
    } else {
        &item.id
    };
    plan.files.get(id).map_or(&[], Vec::as_slice)
}
fn text_width(width: f32, postpone: bool, scale: f32) -> f32 {
    let left = 44.;
    let right = if postpone {
        45. + postpone_width(scale)
    } else {
        32.
    };
    (width - left - right).max(1.)
}
impl App {
    fn pending_measure(&mut self, c: &mut Canvas, w: f32) {
        let scale = c.text_scale();
        let key = (self.deck_revision, w.to_bits(), scale.to_bits());
        if self.backlog.layout == Some(key) {
            return;
        }
        self.backlog.layout = Some(key);
        self.backlog.lines.clear();
        self.backlog.dates.clear();
        self.backlog.movable = 0;
        self.backlog.attachments = Default::default();
        let mut y = 0.;
        for (n, &index) in self.visible.iter().enumerate() {
            let item = &self.items[index];
            let movable = self.can_postpone(item);
            self.backlog.movable += usize::from(movable);
            let text_w = text_width(w, movable, scale);
            let files = files_for(&self.plan, item);
            let featured = self.picture_task(index).is_some();
            let extra = self
                .backlog
                .attachments
                .pending(index, c, files, text_w, featured);
            let lines = if featured {
                0
            } else if item.text.contains('\n') || item.text.len() as f32 * 16. * scale > text_w {
                c.wrapped_lines(&item.text, text_w, 15., 400)
                    .unwrap_or(32)
                    .clamp(1, 32)
            } else {
                1
            };
            self.backlog.lines.push(lines);
            let mut details = String::new();
            if !item.undated {
                let day = item.day;
                if day == self.today.add(1) {
                    details.push_str("明天");
                } else if day != self.today {
                    if day.year != self.today.year {
                        details.push_str(&format!("{}年", day.year));
                    }
                    details.push_str(&format!("{}月{}日", day.month, day.day));
                }
                if item.minute >= 0 {
                    if !details.is_empty() {
                        details.push(' ');
                    }
                    details.push_str(&draft::minute(item.minute));
                }
                if let Some(rule) = item
                    .routine
                    .then(|| self.plan.rule(&item.id, day))
                    .flatten()
                    .filter(|r| !r.checks.is_empty())
                {
                    let target = rule.target(day);
                    let done = rule
                        .checks
                        .iter()
                        .filter(|(key, _)| self.plan.checked(&target, key))
                        .count();
                    if !details.is_empty() {
                        details.push_str(" · ");
                    }
                    details.push_str(&format!("{done}/{} 已勾选", rule.checks.len()));
                }
            }
            if self.pending_section(n).is_some() {
                y += group_height(scale);
            }
            let tag_h = if details.is_empty() {
                0.
            } else {
                date_height(scale) + 4.
            };
            self.backlog.dates.push(details);
            y += (16. + lines as f32 * (22. * scale).round() + extra + tag_h).max(46.);
            self.task_offsets[n + 1] = y;
        }
    }

    pub(in super::super) fn pending_view(
        &mut self,
        ui: &mut Ui,
        b: R,
        editing: Option<usize>,
        drag_calendar: bool,
    ) {
        let p = ui.p;
        let scale = ui.c.text_scale();
        let group_h = group_height(scale);
        self.photos.begin_frame();
        let list_width = (b.w - 8.).max(1.);
        self.pending_measure(ui.c, list_width);
        let back = r(b.x - 4., b.y, 34., (21. * scale + 13.).round());
        let count = self.backlog.movable;
        let movable = count > 1 && !drag_calendar && editing.is_none();
        let label = if b.w >= 394. * scale {
            format!("将 {count} 项逾期待办移到今天")
        } else {
            format!("逾期 {count} 项移到今天")
        };
        let postpone_w = if movable {
            (ui.c.measure(&label, 12.5, 500) + 40.)
                .ceil()
                .min(b.w * 0.58)
        } else {
            0.
        };
        if drag_calendar {
            // Reuse the header so the row under the pointer never shifts.
            self.calendar(ui, r(b.x, back.mid().1 - 18., b.w, 36.), true);
        } else {
            ui.mark(back, Action::Pending, "back", 17., p.action);
            let title_x = back.x + back.w + 5.;
            ui.c.text(
                r(title_x, back.y, (b.w - 41. - postpone_w).max(1.), back.h),
                "未完成清单",
                19.,
                600,
                p.ink,
            );
        }
        let available = (b.w - 4.).max(40.);
        let mut labels = [
            "全部".into(),
            if self.backlog.today > 0 {
                format!("今天 {}", self.backlog.today)
            } else {
                "今天".into()
            },
            if self.backlog.overdue > 0 {
                format!("逾期 {}", self.backlog.overdue)
            } else {
                "逾期".into()
            },
            "之后".into(),
        ];
        if labels
            .iter()
            .map(|s| ui.c.measure(s, 13., 500) + 10.)
            .sum::<f32>()
            > available - 6.
        {
            labels[1] = "今天".into();
            labels[2] = "逾期".into();
        }
        let sizes = labels
            .each_ref()
            .map(|name| ui.c.measure(name, 13., 500) + 17.);
        let total = sizes.iter().sum::<f32>();
        let width = available.min((total + 6.).max(220.));
        let bar = r(
            b.x,
            back.y + back.h + 10.,
            width,
            (18. * scale + 18.).round(),
        );
        ui.c.round(bar, 10., p.canvas);
        ui.c.rim(bar, 10., p.line, 0.8);
        let mut x = bar.x + 3.;
        for (i, label) in labels.iter().enumerate() {
            let w = (width - 6.) * sizes[i] / total;
            let cell = r(x, bar.y + 3., w, bar.h - 6.);
            let selected = self.backlog.group == i as u8;
            if selected {
                ui.c.round(cell, 7., p.paper);
                ui.c.rim(cell, 7., p.line, 0.6)
            }
            if !self.busy && !selected {
                ui.hit(Action::PendingGroup(i as u8), cell, 7.)
            }
            let ink = if i == 2 && self.backlog.overdue > 0 {
                p.danger
            } else if selected {
                p.ink
            } else {
                p.muted
            };
            ui.c.center(cell, label, 13., if selected { 600 } else { 500 }, ink);
            x += w;
        }
        if movable {
            let button = r(b.x + b.w - postpone_w, back.y + 1., postpone_w, back.h - 2.);
            ui.c.round_a(button, 8., p.selected, 0.72);
            if !self.busy {
                ui.hit(Action::Postpone(None), button, 8.);
            }
            ui.c.material(
                "event_available_outlined",
                button.x + 16.,
                button.mid().1,
                15.,
                p.action,
            );
            ui.c.text(
                r(button.x + 29., button.y, button.w - 32., button.h),
                &label,
                12.5,
                500,
                p.action,
            );
        }
        let top = bar.y + bar.h + 16.;
        ui.separator(r(b.x, top - 7., b.w, 1.));
        let list = r(b.x, top, list_width, (b.y + b.h - top).max(1.));
        ui.inputs.task_list = Some(list);
        if self.visible.is_empty() {
            self.scroll = 0.;
            let message = match self.backlog.group {
                1 => "今天的待办已清空",
                2 => "没有逾期的待办",
                3 => "暂无后续待办",
                _ => "暂无未完成的待办",
            };
            ui.c.center(list, message, 14., 500, p.muted);
            return;
        }
        self.restore_task_position(list.h);
        let extra = editing.map_or(0., |n| {
            let header = if self.pending_section(n).is_some() {
                group_h
            } else {
                0.
            };
            let base = self.task_offsets[n + 1] - self.task_offsets[n] - header;
            self.inline_height(ui.c, list.w - 4., base, list.h - header, 4.) - base
        });
        let height = self.task_offsets.last().copied().unwrap_or_default() + extra;
        let total = height + if self.backlog.more { 44. } else { 0. };
        let max = (total - list.h).max(0.);
        if let Some(i) = editing {
            self.scroll = self
                .scroll
                .min(self.task_offsets[i])
                .max(self.task_offsets[i + 1] + extra - list.h)
        }
        self.scroll = self.scroll.clamp(0., max);
        ui.inputs.max_scroll = max;
        let first = self
            .task_offsets
            .partition_point(|v| *v <= self.scroll - extra.max(0.))
            .saturating_sub(1);
        ui.c.clip(list);
        for (n, &i) in self.visible.iter().enumerate().skip(first) {
            let mut y = list.y + self.task_offsets[n] - self.scroll
                + if editing.is_some_and(|e| e < n) {
                    extra
                } else {
                    0.
                };
            if y >= list.y + list.h {
                break;
            }
            let mut h = self.task_offsets[n + 1] - self.task_offsets[n]
                + if editing == Some(n) { extra } else { 0. };
            let item = &self.items[i];
            let overdue = self.backlog.groups[n] == 2;
            if editing.is_none() {
                y = ui.inputs.placements.y(
                    ("pending", &item.id, self.backlog.group),
                    self.visible.len(),
                    self.scroll,
                    y,
                );
            }
            if let Some(section) = self.pending_section(n) {
                let color = if overdue { p.danger } else { p.action };
                ui.c.round(r(list.x + 8., y + group_h * 0.5 - 1., 6., 6.), 3., color);
                ui.c.text(
                    r(list.x + 20., y + 5., list.w - 34., group_h - 8.),
                    section,
                    14.,
                    600,
                    color,
                );
                h -= group_h;
                y += group_h;
            }
            let frame = r(list.x, y, list.w, h);
            let Some(hit) = clipped(frame, list) else {
                continue;
            };
            if editing == Some(n) {
                self.inline_edit(ui, frame.inset(2.));
                continue;
            }
            let hovered=[ui.inputs.hot,ui.inputs.focus].into_iter().any(|a|
                matches!(a,Some(Action::PendingDay(j)|Action::Toggle(j)|Action::Postpone(Some(j)))if i==j));
            if !self.busy {
                ui.hit(Action::PendingDay(i), hit, 10.);
            }
            if hovered {
                ui.c.round_a(frame, 9., p.ink, 0.035);
            }
            let check = r(frame.x + 11., frame.mid().1 - 9., 18., 18.);
            let checks = if item.routine {
                self.plan
                    .rule(&item.id, item.day)
                    .filter(|r| !r.checks.is_empty())
            } else {
                None
            };
            if checks.is_some() {
                ui.c.material(
                    "checklist_rounded",
                    check.mid().0,
                    check.mid().1,
                    18.,
                    p.action,
                )
            } else {
                ui.c.stroke_round(
                    check,
                    5.5,
                    if overdue {
                        crate::graphics::blend(p.paper, p.danger, 0.55)
                    } else {
                        p.muted
                    },
                    1.25,
                );
                if !self.busy {
                    if let Some(target) = clipped(check.inset(-10.), list) {
                        ui.hit(Action::Toggle(i), target, 7.);
                    }
                }
            }
            let x = check.x + 33.;
            let lines = self.backlog.lines[n];
            let w = text_width(frame.w, self.can_postpone(item), scale);
            let details = &self.backlog.dates[n];
            let body_h = lines as f32 * (22. * scale).round();
            let files = files_for(&self.plan, item);
            let text_y = if details.is_empty() && files.is_empty() {
                frame.mid().1 - body_h * 0.5
            } else {
                frame.y + 8.
            };
            if lines > 0 {
                ui.c.label(
                    r(x, text_y, w, body_h),
                    &item.text,
                    15.,
                    400,
                    p.ink,
                    false,
                    lines,
                );
            }
            let tag_h = if details.is_empty() {
                0.
            } else {
                date_height(scale) + 4.
            };
            if !files.is_empty() {
                let available = r(x - 39., frame.y, w + 39., frame.h - tag_h - 2.);
                self.backlog.attachments.draw(
                    ui,
                    &self.worker,
                    &mut self.photos,
                    files,
                    attachments::Line {
                        index: i,
                        region: available,
                        list,
                        center: available.mid().1,
                        trailing: 0.,
                        enabled: !self.busy,
                    },
                );
            }
            if !details.is_empty() {
                let timed = item.minute >= 0;
                let extra = if timed { 22. } else { 0. };
                let tag = r(
                    x,
                    frame.y + frame.h - tag_h - 4.,
                    (ui.c.measure(details, 12., 500) + extra + 10.).min(w),
                    date_height(scale),
                );
                let ink = if overdue {
                    p.danger
                } else if timed {
                    p.action
                } else {
                    p.muted
                };
                if timed {
                    ui.c.round_a(tag, 6., ink, 0.08);
                    if !self.busy {
                        if let Some(hit) = clipped(tag, list).filter(|v| v.h > 9.) {
                            ui.hit(Action::TaskTime(i), hit, 6.);
                        }
                    }
                    ui.c.material("schedule_rounded", tag.x + 11., tag.mid().1, 12., ink);
                }
                ui.c.text(
                    r(tag.x + extra, tag.y, (tag.w - extra).max(1.), tag.h),
                    details,
                    12.,
                    500,
                    ink,
                );
            }
            if self.can_postpone(item) {
                let aw = postpone_width(scale);
                let ah = (16. * scale + 10.).round();
                let action = r(
                    frame.x + frame.w - 31. - aw,
                    frame.mid().1 - ah * 0.5,
                    aw,
                    ah,
                );
                let color = if hovered { p.action } else { p.muted };
                ui.c.round(action, 7., if hovered { p.selected } else { p.soft });
                if !self.busy {
                    if let Some(target) = clipped(action, list) {
                        ui.hit(Action::Postpone(Some(i)), target, 7.);
                    }
                }
                ui.c.material(
                    "event_available_outlined",
                    action.x + 14.,
                    action.mid().1,
                    13.,
                    color,
                );
                ui.c.text(
                    r(action.x + 25., action.y, aw - 26., ah),
                    "移到今天",
                    12.,
                    600,
                    color,
                );
            }
            if hovered {
                ui.c.icon(
                    "right",
                    frame.x + frame.w - 16.,
                    frame.mid().1,
                    15.,
                    Some(p.muted),
                )
            }
        }
        if self.backlog.more {
            let button = r(list.x, list.y + height - self.scroll, list.w, 40.);
            if let Some(hit) = clipped(button, list) {
                if !self.busy {
                    ui.hit(Action::MorePending, hit, 9.)
                }
                ui.c.center(button, "加载更多", 14., 500, p.action)
            }
        }
        ui.scrollbar(ScrollPane::Tasks, list, self.scroll, max, 14., 0.5);
        ui.c.pop();
    }
}
