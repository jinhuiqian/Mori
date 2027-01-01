//! The drive and scan controls stay put while the map changes underneath.
use super::*;

impl Disk {
    pub(super) fn drive_rail(&mut self, ui: &mut Ui, side: R, motion: bool, now: Instant) -> R {
        let p = ui.p;
        let x = side.x;
        let y = side.y;
        let w = side.w;
        let task = self.task();
        let scan = self.running.as_ref().filter(|job| job.task == Task::Scan);
        let drive = self.volume.as_ref();

        // Before scanning, list local drives directly on the left so switching
        // takes one click instead of a dropdown, and avoid duplicating the
        // primary scan button shown under the overview ring.
        if self.tree.is_none() && scan.is_none() {
            ui.c.text(r(x + 4., y, w - 8., 28.), "选择位置", 14., 600, p.ink);
            let mut cy = y + 36.;
            let limit = side.y + side.h - 46.;
            for (i, vol) in self.drives.iter().enumerate() {
                if cy + 56. > limit {
                    break;
                }
                let active = drive.is_some_and(|v| v.path == vol.path);
                let card = r(x - 4., cy, w + 8., 54.);
                if active {
                    ui.c.round(card, 9., p.selected);
                }
                ui.hit(Action::Disk(Button::Drive(i)), card, 9.);
                let title = if vol.display.is_empty() {
                    format!("本地磁盘 {}", vol.label())
                } else {
                    vol.title()
                };
                ui.c.file_name(
                    r(x + 4., cy + 5., w - 8., 20.),
                    &title,
                    13.5,
                    if active { 600 } else { 500 },
                    if active { p.action } else { p.ink },
                );
                let ratio = if vol.capacity > 0 {
                    1. - (vol.free as f32 / vol.capacity as f32).min(1.)
                } else {
                    0.
                };
                let bar = r(x + 4., cy + 28., w - 8., 4.);
                ui.c.round(bar, 2., p.soft);
                if ratio > 0. {
                    let tone = if ratio >= 0.90 {
                        p.danger
                    } else if ratio >= 0.78 {
                        if p.dark { 0xf5ac52 } else { 0xd97706 }
                    } else {
                        p.accent
                    };
                    ui.c.round(r(bar.x, bar.y, (bar.w * ratio).max(3.), 4.), 2., tone);
                }
                ui.c.text(
                    r(x + 4., cy + 34., w - 8., 17.),
                    &format!("可用 {} / {}", bytes(vol.free), bytes(vol.capacity)),
                    11.5,
                    400,
                    p.muted,
                );
                cy += 60.;
            }
            if cy + 38. <= side.y + side.h {
                ui.separator(r(x, cy + 2., w, 1.));
                let pick = r(x - 4., cy + 10., w + 8., 36.);
                ui.choice(
                    pick,
                    Action::Disk(Button::PickFolder),
                    "选择文件夹…",
                    "material:folder_open_rounded",
                    false,
                );
            }
            return r(x, side.y + side.h, w, 0.);
        }

        let pending = scan.is_some_and(|job| job.work.awaiting.load(Ordering::Acquire));
        let paused = scan.is_some_and(|job| job.work.paused.lock().is_ok_and(|v| *v));
        let head = r(x - 5., y - 3., w + 10., 48.);
        let unlocked = !self.writing() && scan.is_none();
        if unlocked {
            ui.hit(Action::Disk(Button::Root), head, 9.);
        }
        let folder = drive.is_some_and(|v| v.path.parent().is_some());
        ui.c.icon(if folder { "feature:folder" } else { "system:storage" },
            x + 19., head.mid().1, 36., None);
        let name = drive.map_or_else(|| "选择位置".to_owned(), |v| {
            if !folder && v.display.is_empty() {
                format!("本地磁盘 {}", v.label())
            } else {
                v.title()
            }
        });
        let size = 15.;
        let label = r(x + 49., y, w - 72., 42.);
        ui.c.file_name(label, &name, size, 600, p.ink);
        if unlocked {
            let end = (label.x + ui.c.measure(&name, size, 600) + 4.).min(x + w - 19.);
            ui.chevron(r(end, y + 10., 19., 22.), false, p.muted);
        }
        if let Some(vol) = drive {
            self.animating |= self.gauge.draw(ui, r(x + 1., y + 53., w - 2., 6.), vol, motion, now);
        }
        let action = if scan.is_some() { Button::Pause } else { Button::Scan };
        let (caption, glyph) = if pending {
            ("等待授权", "material:admin_panel_settings_outlined")
        } else if paused {
            ("继续扫描", "start")
        } else if scan.is_some() {
            ("暂停扫描", "material:pause_rounded")
        } else {
            ("重新扫描", "refresh")
        };
        let button_y = y + if self.freed_bytes > 0 { 118. } else { 97. };
        if self.freed_bytes > 0 {
            let tone = if p.dark { 0x6ee2bb } else { 0x158454 };
            let pill = r(x - 2., y + 84., w + 4., 26.);
            ui.c.round_a(pill, 7., tone, if p.dark { 0.12 } else { 0.09 });
            ui.hit(Action::Disk(Button::RecycleBin), pill, 7.);
            let link = "回收站";
            let lw = ui.c.measure(link, 12., 500).ceil() + 4.;
            ui.c.text(
                r(pill.x + 8., pill.y, pill.w - lw - 18., pill.h),
                &format!("本次已释放 {}", bytes(self.freed_bytes)),
                12.,
                500,
                tone,
            );
            ui.c.text(
                r(pill.x + pill.w - lw - 6., pill.y, lw, pill.h),
                link,
                12.,
                500,
                p.muted,
            );
        }
        let width = w - if scan.is_some() { 46. } else { 0. };
        let enabled = !pending && (task.is_none() || scan.is_some());
        if scan.is_some() {
            ui.primary(r(x, button_y, width, 37.), Action::Disk(action), caption, glyph, enabled);
            ui.mark(r(x + w - 37., button_y, 37., 37.), Action::Disk(Button::Stop),
                "material:stop_rounded", 18., p.ink);
        } else {
            // Once scanned, keep rescan as a quiet secondary button so the
            // treemap and cleanup actions hold visual focus.
            let btn = r(x, button_y, width, 35.);
            ui.c.rim(btn, 8., p.line, 0.85);
            if enabled {
                ui.hit(Action::Disk(action), btn, 8.);
            }
            let fg = if enabled { p.ink } else { p.muted };
            let tw = ui.c.measure(caption, 13., 500);
            let start_x = btn.mid().0 - (tw + 22.) * 0.5;
            ui.c.icon(glyph, start_x + 8., btn.mid().1, 15., Some(fg));
            ui.c.text(r(start_x + 22., btn.y, tw + 4., btn.h), caption, 13., 500, fg);
        }
        let bottom = side.y + side.h;
        let top = button_y + 50.;
        r(x, top, w, (bottom - top).max(0.))
    }

    pub(super) fn map_side(&mut self, ui: &mut Ui, side: R, motion: bool, now: Instant) {
        let Some(tree) = self.tree.as_deref() else { return };
        let selected = if self.view == View::Map {
            self.tiles.selected.filter(|&id| id < tree.nodes.len())
        } else {
            None
        };
        let (t, moving) = self.side_motion.frame(
            if selected.is_some() { 1. } else { 0. }, now, motion, 142.,
        );
        self.animating |= moving;
        // Switch labels and their hit areas together. The previous controls
        // must never remain clickable as the detail pane arrives.
        let area = r(side.x - 6., side.y, side.w + 12., side.h);
        let progress = if selected.is_some() { t } else { 1. - t };
        let fade = moving && ui.c.begin_fade(area, 0.62 + 0.38 * progress);
        if let Some(id) = selected {
            self.selected_detail(ui, tree, area, id);
        } else {
            let mut scroll = self.scroll;
            Self::ranking(
                ui,
                tree,
                &self.tiles,
                self.policy.as_deref(),
                area,
                self.view == View::Map,
                &mut scroll,
            );
            if self.view == View::Map {
                self.scroll = scroll;
            }
        }
        if fade { ui.c.end_popup(); }
    }

    // Before a scan we only know the actual filesystem capacity. Avoid
    // inventing categories, issuing an elevation prompt or starting a scan.
    pub(super) fn overview(&self, ui: &mut Ui, body: R) {
        let p = ui.p;
        let Some(vol) = self.volume.as_ref().filter(|v| v.capacity > 0) else {
            let text = if self.message.is_empty() { "选择磁盘或文件夹" } else { &self.message };
            ui.c.center(body, text, 15., 500, p.muted);
            return;
        };
        let (cx, mid) = body.mid();
        let radius = (body.h * 0.20).clamp(44., 96.);
        let cy = mid - 52.;
        let ink = if p.dark { 0x79aaff } else { p.accent };
        let used = vol.capacity.saturating_sub(vol.free);
        let fraction = (used as f64 / vol.capacity as f64).min(1.) as f32;
        let stroke = radius * 0.125;
        ui.c.outline(r(cx - radius, cy - radius, radius * 2., radius * 2.), true, stroke, p.soft);
        ui.c.ring_arc(cx, cy, radius, stroke, fraction, ink);
        ui.c.center(r(cx - radius, cy - 31., radius * 2., 42.),
            &format!("{:.0}%", fraction * 100.), (radius * 0.37).min(32.), 600, p.ink);
        ui.c.center(r(cx - radius, cy + 7., radius * 2., 24.), "使用率", 13., 500, p.muted);
        let y = cy + radius + 22.;
        ui.c.center(r(body.x, y, body.w, 26.),
            &format!("已用 {}  /  共 {}", bytes(used), bytes(vol.capacity)), 15.5, 600, p.ink);
        let btn = r(cx - 72., y + 38., 144., 38.);
        ui.primary(
            btn,
            Action::Disk(Button::Scan),
            if vol.fast { "快速扫描" } else { "开始扫描" },
            "material:bolt_rounded",
            true,
        );
        if !self.message.is_empty() {
            ui.c.center(r(body.x, y + 86., body.w, 22.), &self.message, 13., 400, p.danger);
        }
    }
}
