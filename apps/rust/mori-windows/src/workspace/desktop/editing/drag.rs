//! Pointer capture belongs to the currently displayed projection. A peer
//! update, lock, page change or cancelled gesture discards the entire drag.
use super::super::{planner::Change, *};
use std::time::Duration;

pub(in super::super) fn row_index(action: Option<Action>) -> Option<usize> {
    match action? {
        Action::Revise(i)
        | Action::Options(i)
        | Action::Toggle(i)
        | Action::TaskFile(i, _)
        | Action::PendingDay(i)
        | Action::TaskDetails(i)
        | Action::TaskTime(i)
        | Action::TaskCopy(i) => Some(i),
        _ => None,
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Dwell {
    Open,
    Month(i32),
}
#[derive(Clone, Copy)]
pub(in super::super) struct TaskDrag {
    pub index: usize,
    pub point: (f32, f32),
    pub month: Day,
    pub can_move: bool,
    pub popup: bool,
    hover: Option<(Dwell, Instant)>,
    scroll_at: Instant,
}
impl Controls {
    pub fn cancel_task_drag(&mut self) {
        if self.drag.take().is_some() || row_index(self.down).is_some() {
            self.down = None;
            self.hot = None;
        }
    }
    pub fn drop_hit(&self, x: f32, y: f32) -> Option<Action> {
        let hit = self.pick(x, y);
        if let Some(calendar) = self.calendar_overlay {
            return hit.filter(|a| {
                calendar.contains(x, y)
                    && matches!(a, Action::Day(_) | Action::Month(_) | Action::Today)
            });
        }
        hit
    }
}
impl TaskDrag {
    pub fn target_day(&self, hit: Option<Action>, today: Day) -> Option<Day> {
        if !self.can_move {
            return None;
        }
        match hit? {
            Action::Day(n) => Day::new(self.month.year, self.month.month, n),
            Action::Today => Some(today),
            _ => None,
        }
    }
    fn speed(&self, controls: &Controls) -> f32 {
        let (x, y) = self.point;
        let Some(b) = controls.task_list.filter(|b| b.contains(x, y)) else {
            return 0.;
        };
        if self.popup || controls.calendar_overlay.is_some() {
            return 0.;
        }
        let edge = (b.h * 0.25).min(18.);
        if y < b.y + edge {
            (y - b.y - edge) * 14.
        } else if y > b.y + b.h - edge {
            (y - b.y - b.h + edge) * 14.
        } else {
            0.
        }
    }
    pub fn feedback(&self, ui: &mut Ui, item: &Item, b: R) {
        let (px, py) = self.point;
        if self.popup
            || matches!(
                ui.inputs.drop_hit(px, py),
                Some(Action::Day(_) | Action::Month(_) | Action::Today)
            )
        {
            return;
        }
        let width = 280f32.min(b.w - 8.);
        let name = item
            .text
            .lines()
            .next()
            .unwrap_or_default()
            .chars()
            .take(120)
            .collect::<String>()
            .replace("**", "");
        let text = if name.trim().is_empty() {
            "图片待办"
        } else {
            &name
        };
        let w = (ui.c.measure(text, 14., 500) + 49.).max(78.).min(width);
        let x = if px + 10. + w > b.x + b.w {
            px - w - 10.
        } else {
            px + 10.
        };
        let y = if py + 50. > b.y + b.h {
            py - 50.
        } else {
            py + 10.
        };
        let card = r(
            x.clamp(b.x + 4., (b.x + b.w - w - 4.).max(b.x + 4.)),
            y.max(b.y),
            w,
            38.,
        );
        ui.c.round_a(card.offset(0., 3.), 11., ui.p.ink, 0.09);
        ui.c.round(card, 11., ui.p.paper);
        ui.c.rim(
            card,
            11.,
            crate::graphics::blend(ui.p.paper, ui.p.action, 0.45),
            1.,
        );
        for i in 0..6 {
            ui.c.round(
                r(
                    card.x + 12. + (i % 2) as f32 * 4.,
                    card.y + 13. + (i / 2) as f32 * 5.,
                    2.3,
                    2.3,
                ),
                1.15,
                ui.p.action,
            );
        }
        ui.c.text(
            r(card.x + 29., card.y, w - 38., 38.),
            text,
            14.,
            500,
            ui.p.ink,
        );
    }
}
impl App {
    // Use the painted row boundaries for both the insertion bar and the
    // commit. Checklist children and attachments belong to the parent row.
    pub fn task_drop_position(&self, list: R, point: (f32, f32), popup: bool) -> Option<usize> {
        if self.pending || popup || !list.contains(point.0, point.1) || self.visible.is_empty() {
            return None;
        }
        let y = point.1 - list.y + self.scroll;
        let pos = self
            .task_offsets
            .partition_point(|&offset| offset <= y)
            .saturating_sub(1);
        // Dropping in the space following the last item appends to the list.
        Some(pos.min(self.visible.len() - 1))
    }
    pub fn begin_task_drag(&mut self, now: Instant) -> bool {
        if matches!(
            self.controls.down,
            Some(
                Action::TaskDetails(_)
                    | Action::TaskCopy(_)
                    | Action::TaskTime(_)
                    | Action::TaskFile(..)
            )
        ) {
            return false;
        }
        let Some(index) = row_index(self.controls.down) else {
            return false;
        };
        if self.route.page != Page::Todo
            || self.switching
            || self.editing.is_some()
            || self.panel.is_some()
            || self.busy
            || self.photos.viewer.is_some()
            || !self.visible.contains(&index)
        {
            return false;
        }
        let Some(item) = self.items.get(index) else {
            return false;
        };
        let can_move = !item.routine && !item.repeated;
        if self.pending && !can_move {
            return false;
        }
        self.controls.drag = Some(TaskDrag {
            index,
            can_move,
            point: (0., 0.),
            month: self.selected,
            popup: false,
            hover: None,
            scroll_at: now,
        });
        true
    }

    // Only request another wake while the pointer is at a scrolling edge
    // or waiting for the calendar. Stationary rows use no animation timer.
    pub fn move_task_drag(&mut self, point: (f32, f32), now: Instant) -> Option<u32> {
        let mut drag = self.controls.drag?;
        let (x, y) = point;
        drag.point = point;
        let hit = self.controls.drop_hit(x, y);
        self.controls.hot = hit;
        let hover = if !drag.can_move {
            None
        } else if let Some(Action::Month(n)) = hit {
            Some(Dwell::Month(n))
        } else if !drag.popup
            && self
                .controls
                .calendar_trigger
                .is_some_and(|b| b.contains(x, y))
        {
            Some(Dwell::Open)
        } else {
            None
        };
        let elapsed = now
            .saturating_duration_since(drag.scroll_at)
            .as_secs_f32()
            .min(0.05);
        drag.scroll_at = now;
        let mut delay = None;
        if let Some(target) = hover {
            let wait = Duration::from_millis(540);
            let start = drag.hover.filter(|h| h.0 == target).map_or(now, |h| h.1);
            let remaining = wait.saturating_sub(now.saturating_duration_since(start));
            if remaining.is_zero() {
                match target {
                    Dwell::Open => {
                        drag.popup = true;
                        drag.hover = None;
                    }
                    Dwell::Month(n) => {
                        let day = move_month(drag.month, n);
                        if day != drag.month {
                            drag.month = day;
                            drag.hover = Some((target, now));
                            delay = Some(540);
                        }
                    }
                }
            } else {
                drag.hover = Some((target, start));
                delay = Some(remaining.as_millis().max(1) as u32);
            }
        } else {
            drag.hover = None;
            let speed = drag.speed(&self.controls);
            let max = self.controls.max_scroll;
            if speed < 0. && self.scroll > 0. || speed > 0. && self.scroll < max {
                self.scroll = (self.scroll + speed * elapsed).clamp(0., max);
                delay = Some(16);
            }
        }
        self.controls.drag = Some(drag);
        delay
    }
    pub fn finish_task_drag(&mut self, x: f32, y: f32) {
        let Some(drag) = self.controls.drag.take() else {
            return;
        };
        if self.busy
            || self.switching
            || self.editing.is_some()
            || self.route.page != Page::Todo
            || self.panel.is_some()
        {
            return;
        }
        let hit = self.controls.drop_hit(x, y);
        let Some(item) = self.items.get(drag.index) else {
            return;
        };
        if let Some(day) = drag.target_day(hit, self.today) {
            if (item.undated || day != item.day) && !item.routine && !item.repeated {
                self.request(Command::Plan(Change::Move(
                    item.id.clone(),
                    item.version.clone(),
                    day,
                )));
            }
        } else if let Some(to) = self.controls.task_list.and_then(|list| {
            self.task_drop_position(
                list,
                (x, y),
                drag.popup || self.controls.calendar_overlay.is_some(),
            )
        }) {
            let Some(from) = self.visible.iter().position(|&v| v == drag.index) else {
                return;
            };
            if from == to {
                return;
            }
            let full = if self.hide_done && self.done > 0 {
                let mut full = self
                    .items
                    .iter()
                    .enumerate()
                    .filter_map(|(i, t)| (t.day == self.selected).then_some(i))
                    .collect::<Vec<_>>();
                Self::order_rows(
                    &self.items,
                    self.plan.order.get(&self.selected.iso()),
                    &mut full,
                );
                full
            } else {
                self.visible.clone()
            };
            let Some(order) = mori_workspace::task_order::moved(full.len(), from, to, |i| {
                !self.hide_done || !self.items[full[i]].done
            }) else {
                return;
            };
            let ids = order
                .into_iter()
                .map(|k| self.items[full[k]].id.clone())
                .collect();
            self.request(Command::Plan(Change::Order(self.selected, ids)));
        }
    }
}
