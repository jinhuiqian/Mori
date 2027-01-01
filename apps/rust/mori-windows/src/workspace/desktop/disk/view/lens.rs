//! Alternative views of the current scan. Paint only the rows in the viewport.
use super::*;

impl Disk {
    pub(super) fn lens_list(&mut self, ui: &mut Ui, b: R, focus: bool, split: bool) {
        let p = ui.p;
        let x = b.x;
        let end = b.x + b.w;
        let small = b.w < 520.;
        let bottom = b.y + b.h;
        let dup = self.view == View::Duplicates;
        let large = self.view == View::Large;
        let processing = self.filter_pending || self.task().is_some();
        let g = self.generation;
        let mut y = b.y;

        // Compact windows keep their own header and search box; split layout
        // already displays the unified top view tabs and search bar.
        if !split {
            ui.mark(
                r(x, y + 2., 34., 36.),
                Action::Disk(Button::Tab(View::Map)),
                "back",
                17.,
                p.ink,
            );
            let mut right = end;
            if dup && !processing {
                right -= 34.;
                ui.mark(
                    r(right, y + 2., 34., 36.),
                    Action::Disk(Button::Recheck),
                    "material:refresh_rounded",
                    17.,
                    p.ink,
                );
            }
            if large {
                let w = (b.w * 0.44).clamp(136., 280.);
                right -= w + 4.;
                map_filter(ui, r(right, y + 1., w, 37.), focus, self.text(), "筛选大文件");
            }
            let title = if dup && !small {
                "重复文件（≥ 50 MB）"
            } else {
                self.view.title()
            };
            let left = x + 40.;
            let width = (right - left - 4.).max(0.);
            ui.c.text(r(left, y, width, 38.), title, 15., 600, p.ink);
            y += 45.;
        }

        let summary = match self.view {
            View::Duplicates if self.lens.count > 0 => format!(
                "{} 组相同 · 可省 {}",
                self.lens.count,
                bytes(self.lens.amount)
            ),
            View::Duplicates => "≥ 50 MB · 按内容核对".into(),
            _ => format!("{} 项 · {}", self.rows.len(), bytes(self.lens.amount)),
        };

        if large {
            let mut cx = x;
            let sw = if !processing {
                ui.c.measure(&summary, 12., 400).ceil() + 8.
            } else {
                0.
            };
            let max_chips = end - sw;
            for (k, (label, _)) in lenses::LARGE_KINDS.iter().enumerate() {
                let w = ui.c.measure(label, 12.5, 500).ceil() + 20.;
                if cx + w > max_chips {
                    break;
                }
                let chip = r(cx, y, w, 28.);
                let active = self.large_kind == k;
                if active {
                    ui.c.round(chip, 8., p.selected);
                }
                ui.hit(Action::Disk(Button::Kind(k)), chip, 8.);
                ui.c.center(
                    chip,
                    label,
                    12.5,
                    if active { 600 } else { 500 },
                    if active { p.action } else { p.supporting() },
                );
                cx += w + 5.;
            }
            let old_label = "90天未改";
            let ow = ui.c.measure(old_label, 12.5, 500).ceil() + 20.;
            if cx + 10. + ow <= max_chips {
                ui.c.rect(r(cx + 2., y + 6., 1., 16.), p.line);
                cx += 9.;
                let chip = r(cx, y, ow, 28.);
                if self.large_old_only {
                    ui.c.round(chip, 8., p.selected);
                } else {
                    ui.c.rim(chip, 8., p.line, 0.75);
                }
                ui.hit(Action::Disk(Button::OldOnly), chip, 8.);
                ui.c.center(
                    chip,
                    old_label,
                    12.5,
                    if self.large_old_only { 600 } else { 500 },
                    if self.large_old_only { p.action } else { p.supporting() },
                );
            }
            if !processing && sw > 0. {
                ui.c.text(r(end - sw, y, sw, 28.), &summary, 12., 400, p.muted);
            }
            y += 35.;
        } else if !processing {
            ui.c.text(r(x + 2., y, b.w - 4., 24.), &summary, 12.5, 400, p.muted);
            y += 28.;
        }

        ui.separator(r(x, y, b.w, 1.));
        if !self.message.is_empty() && bottom - y > 80. {
            ui.c.text(
                r(x + 9., y, b.w - 18., 28.),
                &self.message,
                13.,
                500,
                p.muted,
            );
            y += 28.;
        }
        let list = r(x, y, b.w, (bottom - y).max(1.));
        if processing || self.rows.is_empty() {
            let status: String = match self.task() {
                None if self.filter_pending => "正在筛选…".into(),
                Some(Task::Hash) => {
                    let progress = self
                        .running
                        .as_ref()
                        .map(|j| {
                            (
                                j.work.progress.load(Ordering::Acquire),
                                j.work.detail.load(Ordering::Relaxed),
                            )
                        })
                        .unwrap_or((0, 0));
                    if progress.1 > 0 {
                        format!("正在核对重复文件（{} / {}）", progress.0, progress.1)
                    } else {
                        "正在核对重复文件…".into()
                    }
                }
                Some(Task::Recycle) => "正在移入回收站…".into(),
                Some(_) => "正在分析文件…".into(),
                _ if !self.message.is_empty() => String::new(),
                _ if dup => "没有发现 ≥ 50 MB 的重复文件".into(),
                _ => "没有匹配的文件".into(),
            };
            ui.c.center(list, &status, 14., 400, p.muted);
            return;
        }
        let Some(tree) = &self.tree else {
            return;
        };
        let now = planner::now();
        let max = (self.lens.height - list.h).max(0.);
        self.scroll = self.scroll.clamp(0., max);
        ui.inputs.max_scroll = max;
        let first = self
            .lens
            .lines
            .partition_point(|v| v.top <= self.scroll)
            .saturating_sub(1);
        ui.c.clip(list);
        for line in self.lens.lines.iter().skip(first) {
            let top = y + line.top - self.scroll;
            if top >= bottom {
                break;
            }
            if let Some(title) = &line.title {
                ui.c.round(r(x, top + 1., b.w - 6., 34.), 7., p.canvas);
                ui.c.text(r(x + 12., top, b.w - 28., 36.), title, 13., 600, p.ink);
                continue;
            }
            let i = line.row;
            let row = &self.rows[i];
            let id = row.node;
            let f = tree.file(id);
            let keep = row.other == Some(id);
            let can_delete = self.candidate(row).is_some();
            let height = 56.;
            let center = top + height / 2.;
            let rect = r(
                x,
                top.max(y),
                b.w - 8.,
                (top + height).min(bottom) - top.max(y),
            );
            let active_row = [ui.inputs.hot, ui.inputs.focus].into_iter().any(|item| {
                matches!(
                    item,
                    Some(Action::Disk(
                        Button::Row(hg, hi)
                            | Button::PreviewRow(hg, hi)
                            | Button::ShowRow(hg, hi)
                            | Button::RowRecycle(hg, hi)
                    )) if hg == g && hi == i
                )
            });
            if active_row {
                ui.c.round(rect, 8., p.selected);
            }
            ui.hit(Action::Disk(Button::Row(g, i)), rect, 8.);
            let mut left = x + 11.;
            if dup {
                let badge = r(left, center - 11., 65., 22.);
                ui.c.round(badge, 6., if keep { p.selected } else { p.soft });
                ui.c.center(
                    badge,
                    if keep { "建议保留" } else { "重复副本" },
                    12.,
                    500,
                    if keep { p.action } else { p.muted },
                );
                left += 74.;
            } else {
                if f.dir {
                    ui.c.icon("folder", left + 12., center, 24., Some(0xd79627));
                } else {
                    ui.c.file_mark(&f.label(), left + 12., center, 24.);
                }
                left += 34.;
            }
            let title = f.label();
            let can_preview = !f.dir && (documents::previewable(&title) || documents::video(&title));
            let mut edge = end - 12.;
            if active_row {
                if can_delete {
                    edge -= 32.;
                    let del = r(edge, center - 16., 32., 32.);
                    if del.y >= y && del.y + del.h <= bottom {
                        ui.mark(del, Action::Disk(Button::RowRecycle(g, i)), "delete", 16., p.danger);
                    }
                }
                edge -= 32.;
                let open = r(edge, center - 16., 32., 32.);
                if open.y >= y && open.y + open.h <= bottom {
                    ui.mark(
                        open,
                        Action::Disk(Button::ShowRow(g, i)),
                        "material:folder_open_rounded",
                        16.,
                        p.ink,
                    );
                }
                if can_preview {
                    edge -= 32.;
                    let view_btn = r(edge, center - 16., 32., 32.);
                    if view_btn.y >= y && view_btn.y + view_btn.h <= bottom {
                        ui.mark(
                            view_btn,
                            Action::Disk(Button::PreviewRow(g, i)),
                            "material:visibility_outlined",
                            16.,
                            p.action,
                        );
                    }
                }
                edge -= 4.;
            }
            let amount = bytes(tree.nodes[id].used);
            let sw = ui.c.measure(&amount, 13., 600).ceil() + 4.;
            ui.c.text(
                r(edge - sw, center - 12., sw, 24.),
                &amount,
                13.,
                600,
                p.ink,
            );
            let w = (edge - sw - left - 12.).max(20.);
            ui.c.file_name(r(left, top + 6., w, 22.), &title, 13.5, 600, p.ink);
            let parent = f.path.parent().unwrap_or(Path::new("")).to_string_lossy();
            let sub = if !dup {
                match relative_age(tree.nodes[id].time(), now) {
                    Some(age) => format!("{age} · {parent}"),
                    None => parent.into_owned(),
                }
            } else {
                parent.into_owned()
            };
            ui.c.text(
                r(left, top + height - 25., w, 19.),
                &sub,
                12.,
                400,
                p.muted,
            );
            ui.separator(r(left, top + height - 1., end - left - 10., 1.));
        }
        ui.c.pop();
        ui.scrollbar(
            ScrollPane::Disk(self.view),
            list,
            self.scroll,
            max,
            14.,
            0.5,
        );
    }
}
