use super::*;
mod detail;
mod lens;
mod rail;
mod toolbar;
use crate::graphics::blend;
pub(super) fn relative_age(stamp_ms: i64, now_ms: i64) -> Option<String> {
    if stamp_ms <= 0 || now_ms <= 0 {
        return None;
    }
    let days = (now_ms - stamp_ms).max(0) / scan::DAY;
    Some(if days == 0 {
        "今天".into()
    } else if days < 30 {
        format!("{days} 天前")
    } else if days < 365 {
        format!("{} 个月前", days / 30)
    } else {
        format!("{} 年前", days / 365)
    })
}
pub(super) fn bytes(n: u64) -> String {
    let mut value = n as f64;
    let mut unit = "B";
    for next in ["KB", "MB", "GB", "TB", "PB"] {
        if value < 1024. {
            break;
        }
        value /= 1024.;
        unit = next
    }
    if n < 1024 || value >= 100. {
        format!("{value:.0} {unit}")
    } else {
        format!("{value:.1} {unit}")
    }
}
fn map_filter(ui: &mut Ui, b: R, focus: bool, text: &str, placeholder: &'static str) {
    ui.search_icon(
        b,
        placeholder,
        focus,
        (!text.is_empty()).then_some(Action::Disk(Button::Clear)),
        None,
        placeholder == "筛选图块",
    );
    // Paint the filter text when its native editor loses focus.
    if !focus && !text.is_empty() {
        if let Some(field) = ui.inputs.edit {
            ui.c.text(field, text, 14., 400, ui.p.ink);
        }
    }
}
impl Disk {
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        area: R,
        focus: bool,
        motion: bool,
        now: Instant,
    ) {
        self.animating = false;
        let (rail, mut b) = ui.sheet(area, 540.);
        let p = ui.p;
        let task = self.task();
        if task == Some(Task::Open) {
            ui.c.center(b, "正在读取磁盘…", 14., 500, p.muted);
            return;
        }
        let side = rail.map(|pane| self.drive_rail(ui, pane, motion, now));
        if self.lens_open() && side.is_none() {
            self.lens_list(ui, b, focus, false);
            return;
        }
        let head = r(b.x, b.y, b.w, 42.);
        let scan = self.running.as_ref().filter(|job| job.task == Task::Scan);
        let count = scan.map(|job| {
            let n = job.work.progress.load(Ordering::Acquire);
            let missed = job.work.detail.load(Ordering::Relaxed);
            if job.work.awaiting.load(Ordering::Acquire) {
                "等待管理员授权".to_owned()
            } else if missed > 0 {
                format!("已读取 {n} 项 · 跳过 {missed} 项")
            } else {
                format!("已读取 {n} 项")
            }
        });
        let title = if side.is_some() && (self.sampling_map() || self.tree.is_some()) {
            r(head.x, head.y, head.w - (head.w * 0.33).clamp(172., 286.) - 14., head.h)
        } else {
            head
        };
        ui.heading(title, "磁盘占用", count.filter(|_| self.sampling_map() && b.w >= 480.));
        let end = b.y + b.h;
        b.y += 50.;
        b.h -= 50.;
        let mut y = b.y;
        if self.tree.is_none() && task.is_none() {
            if side.is_some() {
                self.overview(ui, b);
            } else {
                self.empty_map(ui, b);
            }
            return;
        }
        if self.tree.is_some() || task == Some(Task::Scan) {
            if side.is_some() {
                y += self.browse_bar(ui, head, b, focus);
            } else {
                y += self.map_bar(ui, b, focus);
            }
        }
        if self.lens_open() {
            if let Some(area) = side {
                self.map_side(ui, area, motion, now);
            }
            self.lens_list(ui, r(b.x, y, b.w, (end - y).max(1.)), focus, true);
            return;
        }
        if task == Some(Task::Scan) {
            if let (Some((preview, tiles)), Some(policy)) =
                (self.preview_map.as_mut(), self.policy.as_deref())
            {
                let grid = r(b.x, y, b.w, (end - y).max(1.));
                let first = ui.inputs.areas.len();
                self.animating |= tiles.paint(ui, preview, grid, policy, motion, now);
                // The preview is not a valid source for file operations.
                ui.inputs.areas.truncate(first);
                if let Some(side) = side {
                    let area = r(side.x - 6., side.y, side.w + 12., side.h);
                    let mut zero = 0.;
                    Self::ranking(ui, preview, tiles, Some(policy), area, false, &mut zero);
                }
                return;
            }
        }
        if let Some(task) = task {
            let h = (end - y).max(1.);
            let full = r(b.x, y, b.w, h);
            let text = match task {
                Task::Scan => {
                    let job = self.running.as_ref().unwrap();
                    let n = job.work.progress.load(Ordering::Acquire);
                    let skipped = job.work.detail.load(Ordering::Relaxed);
                    if job.work.awaiting.load(Ordering::Acquire) {
                        "等待管理员授权".into()
                    } else {
                        format!("已读取 {n} 项  ·  跳过 {skipped} 项")
                    }
                }
                Task::Hash => "正在核对文件内容…".into(),
                Task::Open => "正在读取磁盘…".into(),
                Task::Analyze => "正在分析磁盘占用…".into(),
                Task::Recycle => "正在移入回收站…".into(),
            };
            if h > 108. {
                ui.c.icon(
                    "system:storage",
                    full.mid().0,
                    full.mid().1 - 20.,
                    32.,
                    None,
                )
            }
            ui.c.center(
                full.offset(0., if h > 108. { 18. } else { 0. }),
                &text,
                14.,
                500,
                p.muted,
            );
            return;
        }
        if !self.message.is_empty() {
            ui.c.text(
                r(b.x + 2., y, b.w - 4., 27.),
                &self.message,
                13.,
                500,
                p.muted,
            );
            y += 30.
        }
        if let Some(tree) = self.tree.as_ref() {
            if tree.stopped || tree.limited || tree.missed > 0 {
                let s = if tree.stopped {
                    "扫描已停止，以下为部分结果。".into()
                } else if tree.limited {
                    "索引空间不足，扫描未完成。请缩小扫描范围后重试。".into()
                } else {
                    format!("跳过 {} 个不可访问或链接项目", tree.missed)
                };
                ui.c.text(r(b.x, y, b.w, 23.), &s, 13., 500, p.muted);
                y += 24.;
            }
            self.paint_map(ui, r(b.x, y, b.w, (end - y).max(1.)), side, motion, now);
        }
    }
    fn paint_map(&mut self, ui: &mut Ui, b: R, panel: Option<R>, motion: bool, now: Instant) {
        let (Some(index), Some(policy)) = (&self.tree, &self.policy) else {
            return;
        };
        let small_detail = panel.is_none() && self.tiles.selected.is_some() && b.h > 90.;
        let bottom = if small_detail { 48. } else { 0. };
        let grid = r(
            b.x,
            b.y,
            b.w,
            (b.h - bottom).max(1.),
        );
        self.animating |= self
            .tiles
            .paint(ui, index, grid, policy, motion, now);
        if small_detail {
            self.compact_detail(ui, index, r(grid.x, grid.y + grid.h + 4., grid.w, 43.));
        }
        if let Some(side) = panel {
            self.map_side(ui, side, motion, now);
        }
    }
    pub(super) fn ranking(
        ui: &mut Ui,
        index: &Index,
        tiles: &tiles::Map,
        policy: Option<&Policy>,
        side: R,
        active: bool,
        scroll: &mut f32,
    ) {
        let p = ui.p;
        let scope = tiles.ranking_scope();
        let scoped = scope != tiles.root && scope < index.nodes.len();
        let total = if scoped { tiles.scope_total } else { tiles.total };
        let label = if scoped {
            index.label(scope)
        } else if tiles.filter.trim().is_empty() {
            "占用排行".to_owned()
        } else {
            "筛选结果".to_owned()
        };
        let margin = 7.;
        let head_y = side.y + 9.;
        let x = side.x + margin;
        let width = side.w - 2. * margin;
        ui.separator(r(side.x, side.y, side.w, 1.));
        if active && scoped {
            let back_w = 54.;
            ui.c.file_name(r(x, head_y, (width - back_w - 6.).max(20.), 28.), &label, 14., 600, p.ink);
            let reset = r(x + width - back_w, head_y + 2., back_w, 24.);
            ui.hit(Action::Disk(Button::CollapseScope), reset, 6.);
            ui.c.center(reset, "返回全盘", 12., 500, p.action);
        } else {
            let amount = bytes(total);
            let sw = ui.c.measure(&amount, 13., 600).ceil() + 2.;
            ui.c.text(r(x, head_y, width - sw - 8., 28.), &label, 14., 600, p.ink);
            ui.c.text(r(x + width - sw, head_y, sw, 28.), &amount, 13., 600, p.muted);
        }
        let list_y = head_y + 34.;
        let list_h = (side.y + side.h - list_y).max(0.);
        if list_h < 20. {
            return;
        }
        let row_h = 44.;
        let content_h = tiles.ranking.len() as f32 * row_h;
        let max = (content_h - list_h).max(0.);
        *scroll = scroll.clamp(0., max);
        if active {
            ui.inputs.max_scroll = max;
        }
        let list = r(side.x, list_y, side.w, list_h);
        let first = (*scroll / row_h).floor().max(0.) as usize;
        ui.c.clip(list);
        for (idx, &i) in tiles.ranking.iter().enumerate().skip(first) {
            let y = list_y + idx as f32 * row_h - *scroll;
            if y >= list_y + list_h {
                break;
            }
            let row = r(side.x + 1., y, side.w - 8., row_h - 2.);
            let hit = r(
                row.x,
                row.y.max(list_y),
                row.w,
                (row.y + row.h).min(list_y + list_h) - row.y.max(list_y),
            );
            let size = bytes(index.nodes[i].used);
            let amount = index.nodes[i].used as f32 / total.max(1) as f32;
            let action = Action::Disk(Button::Rank(tiles.revision, i));
            let protected = index.nodes[i].protected()
                || policy.is_some_and(|pol| pol.blocked(&index.path(i)));
            if active && hit.h > 0. {
                if tiles.hovered(ui.inputs.hot) == Some(i) {
                    ui.c.round(row, 8., p.selected);
                }
                ui.hit(action, hit, 8.);
            }
            let w = ui.c.measure(&size, 12., 600).ceil() + 2.;
            let inner_w = width - 4.;
            let title_ink = if protected { p.muted } else { p.ink };
            ui.c.file_name(
                r(x + 2., y + 4., (inner_w - w - 12.).max(16.), 18.),
                &index.label(i),
                13.,
                if protected { 400 } else { 500 },
                title_ink,
            );
            ui.c.text(
                r(x + inner_w - w - 2., y + 11., w, 20.),
                &size,
                12.,
                if protected { 500 } else { 600 },
                title_ink,
            );
            let pct = if amount > 0. && amount < 0.001 {
                "< 0.1%".into()
            } else {
                format!("{:.1}%", amount * 100.)
            };
            ui.c.text(
                r(x + 2., y + 22., (inner_w - w - 12.).max(16.), 16.),
                &pct,
                11.5,
                400,
                p.muted,
            );
        }
        ui.c.pop();
        if active && max > 0. {
            ui.scrollbar(ScrollPane::Disk(View::Map), list, *scroll, max, 10., 0.45);
        }
    }
}

#[derive(Default)]
pub(super) struct Capacity {
    from: f32,
    to: f32,
    since: Option<Instant>,
}
impl Capacity {
    fn step(&mut self, next: f32, motion: bool, now: Instant) -> (f32, bool) {
        let Some(since) = self.since.filter(|_| motion) else {
            self.to = next;
            self.from = next;
            self.since = Some(now);
            return (next, false);
        };
        let t = now.saturating_duration_since(since).as_secs_f64() / 0.380;
        let value = if t >= 1. || self.from == self.to {
            self.to
        } else {
            let eased = crate::workspace::map::mori_workspace_spring_v1(1, t) as f32;
            self.from + (self.to - self.from) * eased
        };
        if next != self.to {
            self.from = value;
            self.to = next;
            self.since = Some(now);
        }
        (value, value != next)
    }
    fn draw(
        &mut self,
        ui: &mut Ui,
        area: R,
        volume: &Volume,
        motion: bool,
        now: Instant,
    ) -> bool {
        if volume.capacity == 0 {
            return false;
        }
        let p = ui.p;
        let (fraction, running) = self.step(
            1. - (volume.free as f32 / volume.capacity as f32).min(1.),
            motion,
            now,
        );
        let tone = if fraction >= 0.90 {
            p.danger
        } else if fraction >= 0.78 {
            if p.dark { 0xf5ac52 } else { 0xd97706 }
        } else {
            p.accent
        };
        ui.c.round(area, 3., p.soft);
        if fraction > 0. {
            ui.c.clip(r(area.x, area.y, area.w * fraction.min(1.), area.h));
            ui.c.round(area, 3., tone);
            ui.c.pop();
        }
        let line = r(area.x, area.y + area.h + 6., area.w, 20.);
        let label = if volume.path.parent().is_some() {
            let root = volume.path.ancestors().last().unwrap_or(&volume.path);
            format!("{} 可用 {} / {}", root.display(), bytes(volume.free), bytes(volume.capacity))
        } else {
            format!("可用 {} / {}", bytes(volume.free), bytes(volume.capacity))
        };
        ui.c.text(line, &label, 13., 400, p.supporting());
        running
    }
}

#[test]
fn drive_capacity_retargets_without_a_jump_and_respects_reduced_motion() {
    use std::time::Duration;
    let mut curve = Capacity::default();
    let start = Instant::now();
    assert_eq!(curve.step(0.70, true, start), (0.70, false));
    assert_eq!(curve.step(0.94, true, start), (0.70, true));
    let mid = start + Duration::from_millis(133);
    let (value, active) = curve.step(0.94, true, mid);
    assert!(active && value > 0.70 && value < 0.94);
    assert_eq!(curve.step(0.32, true, mid), (value, true));
    assert_eq!(
        curve.step(0.32, true, mid + Duration::from_millis(380)),
        (0.32, false)
    );
    assert_eq!(curve.step(0.80, false, mid), (0.80, false));
}
