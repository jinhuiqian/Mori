//! Day-specific routine checklists, rendered and hit-tested within the
//! actual task list. No separate menu or persistent per-child control.
use super::*;
use planner::{Change, Plan, Rule};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Checklists {
    rows: HashMap<usize, Checklist>,
    pub animating: bool,
    pending: Option<(String, Day, bool)>,
    pulse: Option<(usize, Instant)>,
}
#[derive(Default)]
pub(super) struct Checklist {
    identity: String,
    skipped: bool,
    done: bool,
    open: bool,
    completed: u64,
    progress: ui::Transition,
    angle: ui::Transition,
    cells: Vec<(R, u8)>,
    pub height: f32,
}
#[test]
fn completion_only_animates_a_successful_visible_task() {
    let mut state = Checklists::default();
    let day = Day::new(2026, 12, 24).unwrap();
    let request = Command::Toggle("item".into(), true);
    let mut record = Item {
        id: "item".into(),
        text: "检查".into(),
        details: String::new(),
        metadata: None,
        day,
        minute: -1,
        done: false,
        image: None,
        routine: false,
        version: String::new(),
        timezone: "UTC".into(),
        repeated: false,
        frequency: planner::Repeat::Once,
        created: 0,
        undated: false,
        revision: 1,
    };
    state.submitting(&request, day, true);
    state.completed(std::slice::from_ref(&record), &[0]);
    assert!(state.pulse.is_none());
    record.done = true;
    state.submitting(&request, day, true);
    state.completed(std::slice::from_ref(&record), &[0]);
    assert_eq!(state.pulse.unwrap().0, 0);
    state.submitting(&request, day, false);
    state.completed(std::slice::from_ref(&record), &[0]);
    assert!(state.pulse.is_none());
    state.submitting(&request, day, true);
    state.completed(&[record], &[]);
    assert!(state.pulse.is_none());
}
impl Checklist {
    pub fn expanded(&self) -> bool {
        self.open
    }
}
impl Checklists {
    pub fn submitting(&mut self, command: &Command, day: Day, motion: bool) {
        self.pending = if motion {
            match command {
                Command::Toggle(id, done) => Some((id.clone(), day, *done)),
                Command::Plan(Change::Check(t, _, false) | Change::Resolve(t, "pending", ..)) => {
                    Some((t.id.clone(), t.day, false))
                }
                Command::Plan(Change::Check(t, _, true) | Change::Resolve(t, "complete", ..)) => {
                    Some((t.id.clone(), t.day, true))
                }
                _ => None,
            }
        } else {
            None
        };
    }
    pub fn completed(&mut self, items: &[Item], visible: &[usize]) {
        self.pulse = self.pending.take().and_then(|(id, day, done)| {
            visible
                .iter()
                .find(|&&i| {
                    let row = &items[i];
                    row.id == id && row.day == day && row.done == done
                })
                .map(|&i| (i, Instant::now()))
        });
    }
    pub fn abort(&mut self) {
        self.pending = None;
        self.pulse = None;
    }
    pub fn body_progress(&mut self, index: usize, done: bool, now: Instant, motion: bool) -> f32 {
        let end = u8::from(done) as f32;
        let Some((_, start)) = self.pulse.filter(|(i, _)| *i == index && motion) else {
            return end;
        };
        let rate = now.saturating_duration_since(start).as_secs_f64() / 0.18;
        if rate >= 1. {
            if !done {
                self.pulse = None;
            }
            return end;
        }
        self.animating = true;
        let t = mori_workspace_ease_v1(0, rate) as f32;
        if done {
            t
        } else {
            1. - t
        }
    }
    pub fn draw_completion(
        &mut self,
        ui: &mut Ui,
        index: usize,
        b: R,
        now: Instant,
        motion: bool,
    ) -> f32 {
        // Draw the confirmation around the original hit area only.
        let Some((which, start)) = self.pulse else {
            return 1.;
        };
        if which != index {
            return 1.;
        }
        let rate = now.saturating_duration_since(start).as_secs_f64() / 0.22;
        if !motion || rate >= 1. {
            self.pulse = None;
            return 1.;
        }
        self.animating = true;
        let t = mori_workspace_ease_v1(0, rate) as f32;
        let (x, y) = b.mid();
        let radius = 11. * (0.72 + 0.72 * t);
        if (0.01..0.99).contains(&t) {
            ui.c.stroke_round(
                r(x - radius, y - radius, 2. * radius, 2. * radius),
                radius,
                crate::graphics::blend(ui.p.paper, ui.p.accent, 0.45 * (1. - t)),
                1.5,
            )
        }
        1. + 0.64 * t * (1. - t)
    }
    pub fn rebind(&mut self, items: &[Item], visible: &[usize], plan: &Plan) {
        self.animating = false;
        self.pulse = None;
        if plan.rules.is_empty() {
            self.rows.clear();
            return;
        }
        let mut cache = std::mem::take(&mut self.rows)
            .into_values()
            .map(|mut row| (std::mem::take(&mut row.identity), row))
            .collect::<HashMap<_, _>>();
        for &i in visible {
            let item = &items[i];
            if !item.routine {
                continue;
            }
            let Some(rule) = plan
                .rule(&item.id, item.day)
                .filter(|r| !r.checks.is_empty())
            else {
                continue;
            };
            let target = rule.target(item.day);
            let identity = format!("{}:{}:{}", item.id, item.day.iso(), rule.version);
            let skipped = plan
                .record(&item.id, item.day)
                .is_some_and(|s| s.action == "skip");
            let mut row = cache.remove(&identity).unwrap_or_else(|| Checklist {
                open: !item.done && !skipped,
                ..Default::default()
            });
            if row.skipped != skipped || row.done != item.done {
                row.open = !skipped && !item.done;
            }
            row.identity = identity;
            row.skipped = skipped;
            row.done = item.done;
            row.completed = rule
                .checks
                .iter()
                .enumerate()
                .fold(0u64, |bits, (i, (key, _))| {
                    bits | ((plan.checked(&target, key) as u64) << i)
                });
            self.rows.insert(i, row);
        }
    }
    pub fn get(&self, i: usize) -> Option<&Checklist> {
        self.rows.get(&i)
    }
    pub fn measure(
        &mut self,
        c: &mut Canvas,
        width: f32,
        index: usize,
        item: &Item,
        plan: &Plan,
    ) -> f32 {
        let Some(row) = self.rows.get_mut(&index) else {
            return 0.;
        };
        let Some(rule) = plan.rule(&item.id, item.day) else {
            return 0.;
        };
        let cols = if rule.checks.len() > 1 && width - 38. >= 610. {
            2
        } else {
            1
        };
        let column = (width - 38. - 10. * (cols - 1) as f32) / cols as f32;
        let mut y = 28.;
        row.cells.clear();
        if row.open {
            for checks in rule.checks.chunks(cols) {
                let mut height = 32f32;
                let start = row.cells.len();
                for (k, (_, text)) in checks.iter().enumerate() {
                    let width = (column - 47.).max(2.);
                    let lines = if text.len() as f32 * 15. < width {
                        1
                    } else {
                        c.wrapped_lines(text, width, 14., 400)
                            .unwrap_or(1)
                            .clamp(1, 20)
                    };
                    height = height.max(lines as f32 * 21. + 10.);
                    row.cells
                        .push((r(28. + k as f32 * (column + 10.), y, column, 0.), lines));
                }
                for (cell, _) in &mut row.cells[start..] {
                    cell.h = height
                }
                y += height;
            }
        }
        row.height = y;
        y
    }
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        list: R,
        index: usize,
        base: f32,
        rule: &Rule,
        enabled: bool,
        motion: bool,
    ) {
        let Some(row) = self.rows.get_mut(&index) else {
            return;
        };
        let now = Instant::now();
        let completed = row.completed.count_ones() as usize;
        let total = rule.checks.len();
        let p = ui.p;
        let color = if row.done && !row.skipped {
            if p.dark {
                0x79d3a1
            } else {
                0x21743e
            }
        } else {
            p.action
        };
        let x = list.x + 38.;
        let name = if row.skipped {
            "已跳过 · "
        } else if row.done {
            "已完成 "
        } else {
            "检查进度 "
        };
        let label = format!("{name}{completed}/{total}");
        let width = ui.c.measure(&label, 14., 500) + 33.;
        let top = base.max(list.y);
        let bottom = (base + 28.).min(list.y + list.h);
        if bottom > top {
            ui.hit(
                Action::Checklist(index),
                r(x - 8., top, width, bottom - top),
                8.,
            );
            ui.c.text(r(x, base, width - 22., 28.), &label, 14., 500, color);
            let reach = x + width - 21.;
            let (turn, moving) = row
                .angle
                .frame(if row.open { 1. } else { 0. }, now, motion, 180.);
            self.animating |= moving;
            let angle = turn * std::f32::consts::PI;
            let point = |dx: f32, dy: f32| {
                (
                    reach + dx * angle.cos() - dy * angle.sin(),
                    base + 14. + dx * angle.sin() + dy * angle.cos(),
                )
            };
            ui.c.stroke(point(-4., -2.), point(0., 2.), 1.6, color);
            ui.c.stroke(point(0., 2.), point(4., -2.), 1.6, color);
            if !row.skipped {
                let (amount, moving) =
                    row.progress
                        .frame(completed as f32 / total as f32, now, motion, 220.);
                self.animating |= moving;
                ui.c.round(r(x + width + 4., base + 12., 44., 4.), 2., p.line);
                if amount > 0. {
                    ui.c.round(
                        r(x + width + 4., base + 12., 44. * amount, 4.),
                        2.,
                        if row.done { color } else { p.accent },
                    )
                }
            }
        }
        for (j, (cell, lines)) in row.cells.iter().enumerate() {
            let b = cell.offset(list.x, base);
            let top = b.y.max(list.y);
            let bottom = (b.y + b.h).min(list.y + list.h);
            if bottom <= top {
                continue;
            }
            if enabled && !row.skipped {
                ui.hit(
                    Action::CheckItem(index, j),
                    r(b.x, top, b.w, bottom - top),
                    8.,
                )
            }
            let checked = row.completed & (1 << j) != 0;
            let check = r(b.x + 12., b.mid().1 - 9., 18., 18.);
            if checked {
                ui.c.round(check, 5., p.accent);
                ui.c.icon("check", check.mid().0, check.mid().1, 15., Some(0xffffff));
            } else {
                ui.c.stroke_round(check, 5., p.muted, 1.3)
            }
            let text = &rule.checks[j].1;
            let ink = if checked || row.skipped {
                p.muted
            } else {
                p.ink
            };
            let body = r(
                b.x + 41.,
                b.y + (b.h - 21. * *lines as f32) / 2.,
                b.w - 47.,
                21. * *lines as f32,
            );
            ui.c.label(body, text, 14., 400, ink, false, *lines);
            if checked {
                let mut width = ui.c.measure(text, 14., 400);
                for n in 0..*lines {
                    let w = width.min(body.w);
                    if w > 0. {
                        ui.c.rect(r(body.x, body.y + 10.5 + n as f32 * 21., w, 1.), ink);
                    }
                    width -= w;
                }
            }
        }
    }
}
impl App {
    pub fn checklist_action(&mut self, index: usize, child: Option<usize>) {
        if self.busy || self.switching || self.route.page != Page::Todo || self.panel.is_some() {
            return;
        }
        let Some(view) = self.checklists.rows.get_mut(&index) else {
            return;
        };
        if let Some(n) = child {
            if !view.open || view.skipped {
                return;
            }
            let Some(item) = self.items.get(index) else {
                return;
            };
            let Some(rule) = self
                .plan
                .rule(&item.id, item.day)
                .filter(|r| r.version == item.version)
            else {
                return;
            };
            let Some((key, _)) = rule.checks.get(n) else {
                return;
            };
            let checked = view.completed & (1 << n) != 0;
            self.request(Command::Plan(Change::Check(
                rule.target(item.day),
                key.clone(),
                !checked,
            )));
        } else {
            view.open = !view.open;
            self.file_rows.invalidate();
            self.controls.down = None;
            self.controls.hot = None;
        }
    }
}
