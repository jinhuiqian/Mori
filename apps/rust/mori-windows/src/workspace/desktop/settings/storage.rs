use super::*;
use files::storage::{Report, Request, Snapshot};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

#[derive(Default)]
pub(super) struct Storage {
    active: Option<Arc<AtomicBool>>,
    result: Option<Arc<Snapshot>>,
    problem: Option<&'static str>,
    pub scroll: f32,
    folder: Option<std::path::PathBuf>,
}
impl Drop for Storage {
    fn drop(&mut self) {
        self.cancel()
    }
}
impl Storage {
    fn cancel(&mut self) {
        if let Some(flag) = self.active.take() {
            flag.store(false, Ordering::Release);
        }
    }
    fn start(&mut self, clear: bool) -> Request {
        self.cancel();
        self.problem = None;
        let active = Arc::new(AtomicBool::new(true));
        self.active = Some(active.clone());
        Request {
            active,
            clear: if clear { self.result.clone() } else { None },
        }
    }
    fn can_clear(&self) -> bool {
        self.active.is_none()
            && self.problem.is_none()
            && self.result.as_ref().is_some_and(|s| s.totals[2] > 0)
    }
    pub fn draw(&mut self, ui: &mut Ui, rail: Option<R>, b: R) {
        let p = ui.p;
        if let Some(side) = rail {
            category_rail(ui, side, 4);
        }
        let scale = ui.c.text_scale();
        let busy = self.active.is_some();
        let head = (26. * scale + 12.).max(40.);
        let title = r(b.x, b.y, b.w, head);
        let back = r(title.x - 4., title.mid().1 - 18., 36., 36.);
        ui.mark(
            back,
            Action::Setting(Button::StorageBack),
            "back",
            17.,
            p.ink,
        );
        ui.c.text(
            r(back.x + back.w + 6., b.y, b.w - 85., head),
            "存储空间",
            19.,
            600,
            p.ink,
        );
        if !busy {
            ui.mark(
                r(b.x + b.w - 36., title.mid().1 - 18., 36., 36.),
                Action::Setting(Button::RefreshStorage),
                "material:refresh_rounded",
                18.,
                p.action,
            );
        }
        let area = r(b.x, b.y + head + 10., b.w, (b.h - head + 2.).max(1.));
        self.content(ui, area, false);
    }
    fn measures(&self, ui: &mut Ui, width: f32, short: bool) -> (f32, f32, f32, f32) {
        let scale = ui.c.text_scale();
        let busy = self.active.is_some();
        let message = self
            .problem
            .unwrap_or_else(|| self.result.as_ref().map_or("", |s| s.message.as_str()));
        let status = if message.is_empty() {
            0.
        } else {
            ui.c.wrapped_lines(message, width, 13., 400)
                .unwrap_or(2)
                .clamp(1, 6) as f32
                * (19. * scale).ceil()
                + 10.
        };
        let line = if short {
            (35. * scale + 9.).max(44.)
        } else {
            (35. * scale + 21.).max(56.)
        };
        let clear = self.can_clear();
        let action_h = (21. * scale + 12.).max(36.);
        let total = if self.result.is_some() {
            3. * line + if clear { action_h + 10. } else { 0. }
        } else if busy {
            line
        } else {
            0.
        };

        (line, action_h, status, total + status + 7.)
    }
    pub(super) fn inline_height(&self, ui: &mut Ui, width: f32) -> f32 {
        self.measures(ui, (width - 16.).max(1.), false).3
    }
    pub(super) fn inline(&mut self, ui: &mut Ui, title: R, height: f32, available: bool) {
        let p = ui.p;
        ui.c.text(
            r(title.x + 4., title.y, title.w - 52., title.h),
            "存储空间",
            15.,
            600,
            p.ink,
        );
        if self.active.is_none() && available {
            ui.mark(
                r(title.x + title.w - 40., title.mid().1 - 18., 36., 36.),
                Action::Setting(Button::RefreshStorage),
                "material:refresh_rounded",
                18.,
                p.action,
            );
        }
        self.content(ui, r(title.x, title.y + title.h, title.w, height), true);
    }
    fn content(&mut self, ui: &mut Ui, area: R, inline: bool) {
        let p = ui.p;
        let x = area.x + 8.;
        let width = area.w - 16.;
        let first = ui.inputs.areas.len();
        let busy = self.active.is_some();
        let clear = self.can_clear();
        let message = self
            .problem
            .unwrap_or_else(|| self.result.as_ref().map_or("", |s| s.message.as_str()));
        let (line, action_h, status, total) = self.measures(ui, width, !inline && area.h < 230.);
        let limit = (total - area.h).max(0.);
        if !inline {
            ui.inputs.max_scroll = limit;
        }
        self.scroll = self.scroll.clamp(0., limit);
        let mut y = area.y - self.scroll;
        ui.c.clip(area);
        if busy {
            ui.c.round(r(x, y, width, 3.), 1.5, p.selected);
        }
        if let Some(snapshot) = self.result.as_ref() {
            for (index, (caption, amount, icon)) in [
                ("接收文件夹", snapshot.totals[0], "feature:inbox"),
                ("发送副本", snapshot.totals[1], "command:send"),
                ("临时副本", snapshot.totals[2], "feature:cleanup"),
            ]
            .into_iter()
            .enumerate()
            {
                if index != 0 {
                    ui.separator(r(x, y, width, 1.));
                }
                let size = bytes(amount);
                let size_w = (ui.c.measure(&size, 14., 500) + 6.).ceil();
                let cy = y + line * 0.5;
                let name_width = (width - size_w - 46.).max(1.);
                let device = if index != 2 {
                    "当前设备"
                } else {
                    "所有设备"
                };
                ui.c.icon(icon, x + 12., cy, 22., None);
                ui.c.text(
                    r(x + 36., y, name_width, line * 0.66),
                    caption,
                    15.,
                    500,
                    p.ink,
                );
                {
                    ui.c.text(
                        r(x + 36., cy + 1., name_width, line * 0.42),
                        device,
                        12.,
                        400,
                        p.muted,
                    );
                }
                ui.c.text(
                    r(x + width - size_w, y, size_w, line),
                    &size,
                    14.,
                    500,
                    p.ink,
                );
                y += line;
            }
            if clear {
                let w = (ui.c.measure("清理临时副本", 14., 500) + 34.)
                    .ceil()
                    .min(width);
                let action = r(x + width - w, y + 6., w, action_h);
                ui.hit(Action::Setting(Button::ClearCopies), action, 9.);
                ui.c.rim(action, 9., p.line, 1.);
                ui.c.center(action, "清理临时副本", 14., 500, p.action);
                y += action_h + 10.;
            }
        } else if busy {
            ui.c.text(r(x, y, width, line), "正在读取存储大小…", 14., 400, p.muted);
            y += line;
        }
        if !message.is_empty() {
            ui.c.label(
                r(x, y + 8., width, status),
                message,
                13.,
                400,
                if self.problem.is_some() {
                    p.danger
                } else {
                    p.muted
                },
                false,
                6,
            );
        }
        ui.c.pop();
        for (_, hit) in &mut ui.inputs.areas[first..] {
            let end = (hit.y + hit.h).min(area.y + area.h);
            hit.y = hit.y.max(area.y);
            hit.h = (end - hit.y).max(0.);
        }
        ui.inputs.areas.retain(|(_, hit)| hit.h > 0.);
        if !inline {
            ui.scrollbar(ScrollPane::Storage, area, self.scroll, limit, 18., 0.56);
        }
    }
}

impl PageState {
    #[cfg(test)]
    pub fn storage_totals(&self) -> Option<[u64; 3]> {
        self.storage.as_ref()?.result.as_ref().map(|s| s.totals)
    }
    pub fn showing_storage(&self) -> bool {
        self.storage.is_some() && !self.file_room
    }
    pub fn close_storage(&mut self) {
        self.storage = None;
    }
    pub fn storage_report(&mut self, report: Report) {
        let Some(page) = self.storage.as_mut() else {
            return;
        };
        if !page
            .active
            .as_ref()
            .is_some_and(|flag| Arc::ptr_eq(flag, &report.active) && flag.load(Ordering::Acquire))
        {
            return;
        }
        page.cancel();
        match report.result {
            Ok(summary) => {
                page.result = Some(Arc::new(summary));
                page.problem = None;
            }
            Err(reason) => {
                page.problem = Some(reason);
                page.result = None;
            }
        }
    }
}
impl App {
    pub(in super::super) fn leave_storage(&mut self) {
        if self.preferences.storage.is_some() {
            self.preferences.close_storage();
            self.panel = None;
            self.controls = Controls::default();
            self.error = None;
        }
    }
    pub(super) fn read_storage(&mut self, clear: bool) {
        if self.route.page != Page::Settings || self.switching || self.busy {
            return;
        }
        let Some(page) = self.preferences.storage.as_mut() else {
            return;
        };
        if clear && !page.can_clear() {
            return;
        }
        let request = page.start(clear);
        self.request(Command::FileAction(files::Operation::Storage(request)));
        if !self.busy {
            if let Some(page) = self.preferences.storage.as_mut() {
                page.cancel()
            }
        }
    }
    pub(in super::super) fn refresh_storage_path(&mut self) {
        if let Some(current) = self.preferences.storage.as_ref() {
            if current.folder != self.transfers.as_ref().and_then(|h| h.inbox_path().ok()) {
                self.storage_open();
            }
        }
    }
    pub(super) fn storage_open(&mut self) {
        let mut storage = Storage::default();
        storage.folder = self.transfers.as_ref().and_then(|h| h.inbox_path().ok());
        self.preferences.storage = Some(storage);
        self.controls = Controls::default();
        self.read_storage(false)
    }
    pub(super) fn confirm_cleanup(&mut self) {
        let Some(page) = self.preferences.storage.as_ref().filter(|p| p.can_clear()) else {
            return;
        };
        let snapshot = page.result.clone().unwrap();
        let owner = self.book.current.clone();
        let mut prompt = panel::Panel::confirm("清理临时副本？", "确认清理", move |a| {
            if a.book.current == owner
                && a.preferences
                    .storage
                    .as_ref()
                    .and_then(|p| p.result.as_ref())
                    .is_some_and(|current| Arc::ptr_eq(current, &snapshot))
            {
                a.read_storage(true)
            }
        });
        prompt.description=Some("仅清理未在使用的拖放、复制副本。收到的文件、发送副本和手机原件保留。网页或聊天中尚未提交的附件可能需要重新添加。".into());
        self.panel = Some(prompt);
    }
}
