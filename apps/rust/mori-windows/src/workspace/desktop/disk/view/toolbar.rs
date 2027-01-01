//! Physical hit regions and drawing for the scanning, paused and ready map.
use super::*;
impl Disk {
    pub(super) fn empty_map(&self, ui: &mut Ui, b: R) {
        let p = ui.p;
        let v = self.volume.as_ref();
        let small = b.h < 290.;
        let w = (b.w - 32.).clamp(140., 336.);
        let (x, y) = b.mid();
        let mut top = (y - if small { 85. } else { 122. }).max(b.y);
        if !small {
            ui.c.icon("system:storage", x, top + 25., 50., None);
            top += 64.;
        }
        if let Some(vol) = v {
            let area = r(x - w * 0.5, top, w, 38.);
            ui.c.round(area, 9., p.canvas);
            ui.c.rim(area, 9., p.line, 0.8);
            ui.hit(Action::Disk(Button::Root), area, 9.);
            ui.c.text(
                r(area.x + 12., top, w - 43., 38.),
                format!("{}  {}", vol.label(), vol.display).trim_end(),
                14.,
                500,
                p.ink,
            );
            ui.chevron(r(area.x + w - 30., top, 22., 38.), false, p.muted);
            top += 52.;
            if b.h > 180. {
                // The empty map uses the compact eight-pixel indicator.
                // Its colour thresholds differ from the rail's usage gauge.
                let ratio = 1. - (vol.free as f32 / vol.capacity.max(1) as f32).min(1.);
                let color = if ratio >= 0.88 {
                    p.danger
                } else if ratio >= 0.72 {
                    p.accent
                } else if p.dark {
                    0x6ee2bb
                } else {
                    0x158454
                };
                let bar = r(x - w * 0.5, top, w, 8.);
                ui.c.round(bar, 4., p.soft);
                if ratio > 0. {
                    ui.c.clip(r(bar.x, bar.y, w * ratio, 8.));
                    ui.c.round(bar, 4., color);
                    ui.c.pop();
                }
                top += 16.;
                ui.c.center(
                    r(b.x, top, b.w, 18.),
                    &format!("{} 中有 {} 可用", bytes(vol.capacity), bytes(vol.free)),
                    13.,
                    500,
                    p.supporting(),
                );
                top += 18.;
            }
        } else {
            ui.c.center(r(b.x, top, b.w, 28.), "暂无支持快扫的磁盘", 17., 600, p.ink);
            top += 28.;
        }
        top += if small { 12. } else { 22. };
        let fast = v.is_some_and(|v| v.fast);
        let btn = r(x - 68., top, 136., 36.);
        ui.primary(
            btn,
            Action::Disk(Button::Scan),
            if v.is_some() {
                if fast {
                    "快速扫描"
                } else {
                    "开始扫描"
                }
            } else {
                "重新读取磁盘"
            },
            if v.is_some() {
                "material:bolt_rounded"
            } else {
                "refresh"
            },
            true,
        );
        if top + 64. <= b.y + b.h && !self.message.is_empty() {
            ui.c.center(r(b.x, top + 45., b.w, 19.), &self.message, 13., 400, p.danger);
        }
    }

    pub(super) fn map_bar(&self, ui: &mut Ui, b: R, focus: bool) -> f32 {
        let p = ui.p;
        let volume = self.volume.as_ref();
        let scope = volume.map_or_else(|| "选择位置".to_string(), Volume::label);
        let scan = self.running.as_ref().filter(|op| op.task == Task::Scan);
        let awaiting = scan.is_some_and(|op| op.work.awaiting.load(Ordering::Acquire));
        let paused = scan.is_some_and(|op| op.work.paused.lock().is_ok_and(|v| *v));
        let ready = self.at_map();
        let scale = ui.c.text_scale();
        let compact = b.w < 604. * scale.min(1.32);
        let right = b.x + b.w;
        let y = b.y;
        let incomplete = self.tree.as_ref().is_some_and(|v| v.stopped || v.limited);
        // A completed map already shows its result. Leave this space for
        // the search field and show a status only when there is an exception.
        let status_w = if scan.is_some() || incomplete {
            (60. * scale + 36.).min(b.w * 0.34)
        } else {
            0.
        };
        let gap = if status_w > 0. { 10. } else { 0. };
        let filter_w = if compact {
            b.w - status_w - gap
        } else {
            (b.w * 0.29).clamp(162., 284.)
        };
        let filter = r(
            right - status_w - gap - filter_w,
            if compact { y + 44. } else { y + 1. },
            filter_w,
            36.,
        );
        let tag = r(right - status_w, filter.y, status_w, filter.h);
        let max_x = if compact { right } else { filter.x - 10. };
        let room = max_x - b.x;
        let wide_button = ui.c.measure("重新扫描", 14., 500).ceil() + 48.;
        let roomy = room >= wide_button + 240.;
        let scan_width = if roomy { wide_button } else { 36. };
        let reserved = scan_width + 36. + 20.;
        let box_w = (ui.c.measure(&scope, 14., 500).ceil() + 43.)
            .clamp(92., 226.)
            .min((room - reserved).max(76.));
        let root = r(b.x, y, box_w, 38.);
        ui.c.round(root, 9., p.canvas);
        ui.c.rim(root, 9., p.line, 0.75);
        if ready {
            ui.hit(Action::Disk(Button::Root), root, 9.);
        }
        ui.c.text(
            r(b.x + 8., y, box_w - 34., 38.),
            &scope,
            14.,
            500,
            if ready {
                p.ink
            } else {
                blend(p.muted, p.paper, 0.4)
            },
        );
        ui.chevron(r(b.x + box_w - 25., y, 18., 38.), false, p.supporting());
        let mut x = b.x + box_w + 6.;
        let glyph = if awaiting {
            "material:admin_panel_settings_outlined"
        } else if paused {
            "start"
        } else if scan.is_some() {
            "material:pause_rounded"
        } else {
            "material:bolt_rounded"
        };
        let action = Action::Disk(if scan.is_some() {
            Button::Pause
        } else {
            Button::Scan
        });
        let label = if awaiting {
            "等待授权"
        } else if paused {
            "继续扫描"
        } else if scan.is_some() {
            "暂停扫描"
        } else if volume.is_some_and(|v| v.fast) {
            "重新快扫"
        } else {
            "重新扫描"
        };
        let enabled = !awaiting && (scan.is_some() || ready);
        if roomy {
            ui.primary(r(x, y, scan_width, 38.), action, label, glyph, enabled);
            x += scan_width;
        } else {
            let cell = r(x, y + 1., 36., 36.);
            ui.c.round(cell, 9., if enabled { p.accent } else { p.soft });
            if enabled {
                ui.mark(cell, action, glyph, 18., 0xffffff);
            } else {
                ui.c.icon(glyph, x + 18., y + 19., 18., Some(p.muted));
            }
            x += 36.;
        }
        if scan.is_some() {
            ui.mark(
                r(x, y + 1., 36., 36.),
                Action::Disk(Button::Stop),
                "material:stop_rounded",
                18.,
                p.ink,
            );
        } else if ready {
            ui.mark(
                r(x, y + 1., 36., 36.),
                Action::Disk(Button::Lens),
                "more",
                18.,
                p.ink,
            );
        }
        if ready || self.sampling_map() {
            map_filter(ui, filter, focus, &self.tiles.filter, "筛选图块");
        } else {
            ui.c.round(filter, 10., p.canvas);
            ui.c.rim(filter, 10., p.line, 0.75);
            ui.c.material(
                "filter_alt_outlined",
                filter.x + 16.,
                filter.mid().1,
                16.,
                p.muted,
            );
            ui.c.text(
                r(filter.x + 36., filter.y, filter.w - 42., filter.h),
                "筛选图块",
                13.,
                400,
                p.muted,
            );
        }
        if status_w > 0. {
            let (text, icon, color) = if awaiting {
                ("待授权", "material:admin_panel_settings_outlined", p.muted)
            } else if paused {
                ("已暂停", "material:pause_rounded", p.muted)
            } else if scan.is_some() {
                ("扫描中", "material:sync_rounded", p.action)
            } else {
                ("未完成", "material:stop_rounded", p.muted)
            };
            ui.c.round_a(tag, 9., color, 0.075);
            ui.c.rim(tag, 9., blend(p.paper, color, 0.21), 0.9);
            ui.c.icon(
                icon,
                tag.x + if compact { 14. } else { 18. },
                tag.mid().1,
                16.,
                Some(color),
            );
            let gap = if compact { 26. } else { 32. };
            ui.c.text(
                r(tag.x + gap, tag.y, tag.w - gap - 3., tag.h),
                text,
                13.,
                500,
                p.ink,
            );
        }
        if compact {
            87.
        } else {
            47.
        }
    }
}

impl Disk {
    pub(super) fn browse_bar(&self, ui: &mut Ui, head: R, body: R, focus: bool) -> f32 {
        let p = ui.p;
        let ready = self.tree.is_some() && !matches!(self.task(), Some(Task::Scan | Task::Open));
        let right = head.x + head.w;
        if (ready && self.view != View::Duplicates) || self.sampling_map() {
            let width = (head.w * 0.33).clamp(172., 286.);
            let filter = r(right - width, head.y + 3., width, 36.);
            let placeholder = if self.view == View::Large {
                "筛选大文件"
            } else {
                "筛选图块"
            };
            map_filter(ui, filter, focus, &self.tiles.filter, placeholder);
        } else if ready && self.view == View::Duplicates && self.task().is_none() {
            ui.mark(
                r(right - 34., head.y + 3., 34., 36.),
                Action::Disk(Button::Recheck),
                "material:refresh_rounded",
                17.,
                p.ink,
            );
        }
        if !ready {
            return 0.;
        }
        let mut x = body.x;
        for (mode, label) in [
            (View::Map, "占用图"),
            (View::Large, "大文件"),
            (View::Duplicates, "重复文件"),
        ] {
            let w = ui.c.measure(label, 13., 500).ceil() + 24.;
            if x + w > body.x + body.w {
                break;
            }
            let chip = r(x, body.y, w, 32.);
            let active = self.view == mode;
            if active {
                ui.c.round(chip, 8., p.selected);
            }
            ui.hit(Action::Disk(Button::Tab(mode)), chip, 8.);
            ui.c.center(
                chip,
                label,
                13.,
                if active { 600 } else { 500 },
                if active { p.action } else { p.supporting() },
            );
            x += w + 6.;
        }
        42.
    }
}
