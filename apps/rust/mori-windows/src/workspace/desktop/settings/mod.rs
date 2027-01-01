//! Settings share one scroll surface. The rail and the visible rows use the
//! same offsets, including while the window is being resized.
mod editor;
mod running;
mod release;
mod storage;
pub(super) mod wallpaper;
use super::*;
pub(super) use editor::save as save_editor;
pub use editor::{EditorStyles, ToolStyle};
pub use running::{Bindings, Change, Run, ScreenKeys, Shortcut};
pub fn section_name(index: usize) -> &'static str {
    GROUPS.get(index).map_or("设置", |g| g.0)
}
const GROUPS: [(&str, &str); 5] = [
    ("外观", "system:personalization"),
    ("运行", "system:taskbar"),
    ("同步", "system:network"),
    ("快捷键", "command:screenshot"),
    ("文件", "feature:folder"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Jump(usize),
    Release,
    Login,
    Codex,
    Sound,
    Request,
    Privacy,
    Selection,
    RetrySelection,
    LinkSetup,
    SearchKey,
    CaptureKey(usize),
    ResetKeys,
    Background,
    Wallpaper(u8),
    Brightness,
    Picture(u128),
    RemovePicture(u128),
    Pick,
    Reset,
    Open,
    Measure,
    StorageBack,
    ClearCopies,
    RefreshStorage,
}
#[derive(Default)]
pub struct PageState {
    pub run: Run,
    pub pictures: wallpaper::Gallery,
    pub light: wallpaper::Adjustment,
    release: release::Check,
    pub active_input: Option<Bindings>,
    pub recording: Option<usize>,
    pub record_hint: Option<&'static str>,
    pub record_mods: u16,
    pub unavailable: [bool; 3],
    storage: Option<storage::Storage>,
    file_room: bool,
    offset: f32,
    travel: Option<(Instant, f32, usize)>,
    chosen: Option<usize>,
    // A jump may align the last section above the natural scroll end.
    // Preserve that reach while the user grabs the thumb or reverses.
    reach: f32,
    switches: [SwitchMotion; 6],
}
impl PageState {
    pub fn effective_input(&self) -> Bindings {
        self.active_input.unwrap_or(self.run.input)
    }
    pub fn reset(&mut self) {
        *self = Self {
            run: self.run,
            unavailable: self.unavailable,
            active_input: self.active_input,
            ..Default::default()
        }
    }
    pub fn leave(&mut self) {
        // Do not carry a shortcut capture, storage job or moving rail across
        // pages. Keep only the reading position on this device.
        self.recording = None;
        self.storage = None;
        self.pictures = Default::default();
        self.light = Default::default();
        self.travel = None;
        self.release.clear_result();
    }
    pub fn manual_scroll(&mut self) -> &mut f32 {
        if let Some(page) = self.storage.as_mut().filter(|_| !self.file_room) {
            return &mut page.scroll;
        }
        self.travel = None;
        self.recording = None;
        self.chosen = None;
        &mut self.offset
    }
    fn position(
        &mut self,
        anchors: &[f32],
        goals: &[f32],
        max: f32,
        motion: bool,
        now: Instant,
    ) -> usize {
        if let Some((start, from, i)) = self.travel {
            let t = if motion {
                (now.saturating_duration_since(start).as_secs_f64() / 0.22).min(1.)
            } else {
                1.
            };
            let goal = goals[i];
            self.offset = from + (goal - from) * mori_workspace_ease_v1(0, t) as f32;
            if t >= 1. || from == goal {
                self.travel = None;
                self.offset = goal;
            }
        }
        if self.travel.is_none() {
            if let Some(i) = self.chosen {
                self.offset = goals[i]
            }
        }
        self.offset = self.offset.clamp(0., max.max(self.reach));
        self.chosen.unwrap_or_else(|| {
            if max > 0. && self.reach <= max && self.offset >= max - 0.5 {
                anchors.len() - 1
            } else {
                anchors
                    .iter()
                    .rposition(|top| *top <= self.offset + 18.)
                    .unwrap_or(0)
            }
        })
    }
}
fn bytes(amount: u64) -> String {
    files::size(amount)
}
fn folder_label(c: &mut Canvas, width: f32, path: &std::path::Path) -> String {
    let full = path.to_string_lossy();
    if c.measure(&full, 13., 400) <= width {
        return full.into_owned();
    }
    let compact = crate::ui::short_path(c, &full, "", None, width, 13.);
    let Some((drive, _)) = full.split_once('\\') else {
        return compact;
    };
    if compact.starts_with(drive) {
        return compact;
    }
    let prefix = format!("{drive}\\…\\");
    let room = width - c.measure(&prefix, 13., 400) - 2.;
    if room < 45. {
        return compact;
    }
    let Some(name) = path.file_name() else {
        return compact;
    };
    format!(
        "{prefix}{}",
        c.fit_name(&name.to_string_lossy(), room, 13., 400, 1)
    )
}

#[test]
fn long_receiving_path_keeps_the_drive_and_the_final_directory() {
    let mut c = Canvas::new(480, 140, 1., &crate::data::fonts()).unwrap();
    let label = folder_label(
        &mut c,
        186.,
        std::path::Path::new(r"D:\项目资料\2026\十二月交付成果\客户乙\手机收件"),
    );
    assert!(label.starts_with("D:") && label.ends_with("手机收件"));
    assert!(c.measure(&label, 13., 400) <= 186.);
    let short = r"E:\手机收件";
    assert_eq!(
        folder_label(&mut c, 260., std::path::Path::new(short)),
        short
    );
}

fn label(ui: &mut Ui, b: R, name: &str, note: &str) {
    let p = ui.p;
    let y = b.mid().1;
    let left = b.x + 4.;
    let scale = ui.c.text_scale();
    let text_h = (20. * scale).round();
    let note_h = (18. * scale).round();
    let lines = if note.is_empty() {
        0
    } else {
        (((b.h - text_h - 15.) / note_h).floor() as usize).clamp(1, 3)
    };
    let first = y
        - (text_h
            + if note.is_empty() {
                0.
            } else {
                note_h * lines as f32 + 3.
            })
            * 0.5;
    ui.c.text(r(left, first, b.w - 10., text_h), name, 15., 500, p.ink);
    if !note.is_empty() {
        let field = r(left, first + text_h + 3., b.w - 10., note_h * lines as f32);
        if lines > 1 {
            ui.c.label(field, note, 13., 400, p.muted, false, lines as u8);
        } else {
            ui.c.text(field, note, 13., 400, p.muted)
        }
    }
}
#[derive(Default)]
pub(super) struct SwitchMotion {
    track: ui::Transition,
    thumb: ui::Transition,
}
impl SwitchMotion {
    pub(super) fn frame(&mut self, on: bool, now: Instant, motion: bool) -> ((f32, f32), bool) {
        let target = u8::from(on) as f32;
        let (track, painting) = self.track.frame(target, now, motion, 180.);
        let (thumb, sliding) = self.thumb.animate(target, now, motion, 180., true);
        ((track, thumb), painting || sliding)
    }
}
pub(super) fn switch(
    ui: &mut Ui,
    b: R,
    action: Action,
    name: &str,
    note: &str,
    (fill, position): (f32, f32),
    available: bool,
    supported: bool,
) {
    if available && supported {
        ui.hit(action, b, 9.)
    }
    label(ui, r(b.x + 5., b.y, b.w - 62., b.h), name, note);
    track(
        ui,
        r(b.x + b.w - 50., b.mid().1 - 11., 40., 22.),
        action,
        (fill, position),
        supported,
    );
}
pub(super) fn track(
    ui: &mut Ui,
    track: R,
    action: Action,
    (fill, position): (f32, f32),
    enabled: bool,
) {
    let p = ui.p;
    let hot = if enabled {
        ui.inputs.hover_level(action)
    } else {
        0.
    };
    let off = crate::graphics::blend(
        if p.dark { 0x2c2c34 } else { 0xd2dce9 },
        if p.dark { 0x3a3a45 } else { 0xc2cde0 },
        hot,
    );
    let accent = crate::graphics::blend(p.accent, if p.dark { 0x306be3 } else { 0x265fce }, hot);
    if ui.inputs.focus == Some(action) && enabled {
        ui.c.rim(track.inset(-3.), 14., p.action, 0.95);
    }
    let bg = if enabled {
        ui.c.shadow(
            track,
            11.,
            p.accent,
            fill * if p.dark { 0.28 } else { 0.22 },
            6,
            1.5,
        );
        crate::graphics::blend(off, accent, fill)
    } else {
        crate::graphics::blend(
            p.paper,
            crate::graphics::blend(p.soft, accent, fill),
            0.85 - 0.43 * fill,
        )
    };
    ui.c.round(track, 11., bg);
    let border = if p.dark || fill > 0.5 {
        0xffffff
    } else {
        p.ink
    };
    ui.c.rim(track, 11., border, if enabled { 0.07 } else { 0.03 });
    let radius = if enabled { 8. + 0.32 * hot } else { 7.2 };
    let thumb = r(
        track.x + 11. + position * 18. - radius,
        track.mid().1 - radius,
        2. * radius,
        2. * radius,
    );
    if enabled {
        ui.c.shadow(thumb, radius, 0, if p.dark { 0.38 } else { 0.20 }, 4, 1.2);
        ui.c.shadow(thumb, radius, 0, 0.08, 1, 0.5);
    }
    ui.c.round_a(
        thumb,
        radius,
        if enabled { 0xffffff } else { p.paper },
        if enabled { 1. } else { 0.85 },
    );
}
fn category_rail(ui: &mut Ui, side: R, active: usize) {
    ui.c.text(
        r(side.x + 7., side.y, side.w - 10., ui.rail_title_h() - 6.),
        "偏好设置",
        16.,
        600,
        ui.p.ink,
    );
    for (i, (name, key)) in GROUPS.iter().enumerate() {
        ui.choice(
            r(
                side.x,
                side.y + ui.rail_title_h() + i as f32 * 43.,
                side.w,
                40.,
            ),
            Action::Setting(Button::Jump(i)),
            name,
            key,
            active == i,
        );
    }
}
impl App {
    pub(super) fn codex_connected(&self) -> bool {
        self.loaded && !self.switching && self.paired && self.link_allowed
            && self.peer.as_ref().is_some_and(|p| p.connected())
    }
    pub(super) fn codex_ready(&self) -> bool {
        self.codex_connected() && self.notifications.installed()
    }

    pub(super) fn setting(&mut self, button: Button) {
        use Button::*;
        if self.route.page != Page::Settings {
            return;
        }
        let recording = self.preferences.recording.take();
        if button == StorageBack {
            self.leave_storage();
            return;
        }
        if let Jump(i) = button {
            if i < GROUPS.len() {
                if i != 4 {
                    self.leave_storage();
                } else if self.preferences.file_room
                    && self.loaded
                    && !self.busy
                    && self.preferences.storage.is_none()
                {
                    self.storage_open();
                }
                self.preferences.travel = Some((Instant::now(), self.preferences.offset, i));
                self.preferences.chosen = Some(i);
            }
            return;
        }
        if !self.loaded || self.busy {
            return;
        }
        let run = self.preferences.run;
        match button {
            Release => self.intent = self.preferences.release.action(),
            CaptureKey(i) if i < 3 => {
                self.preferences.recording = (recording != Some(i)).then_some(i);
                self.preferences.record_hint = None;
                self.preferences.record_mods = 0;
                self.error = None;
            }
            CaptureKey(_) => {}
            ResetKeys => self.intent = Some(Intent::DefaultScreenKeys),
            SearchKey => {
                let mut menu = Panel::new("全局搜索快捷键");
                for key in Shortcut::ALL {
                    menu.add(
                        if key == run.input.shortcut
                            && key != self.preferences.effective_input().shortcut
                        {
                            format!("{} · 重试", key.name())
                        } else if key == run.input.shortcut {
                            format!("✓  {}", key.name())
                        } else {
                            key.name().to_owned()
                        },
                        move |app, _| {
                            if app.preferences.run.input.shortcut != key
                                || app.preferences.effective_input().shortcut != key
                            {
                                app.intent = Some(Intent::Bindings(Bindings {
                                    shortcut: key,
                                    ..app.preferences.run.input
                                }))
                            }
                        },
                    )
                }
                self.panel = Some(menu)
            }
            RetrySelection => {
                if run.input.selection && !self.preferences.effective_input().selection {
                    self.intent = Some(Intent::RetrySelection);
                }
            }
            LinkSetup => {
                if self.switching || self.peer.as_ref().is_some_and(|p| p.connected()) {
                    return;
                }
                if !self.paired && self.book.count() == 0 && !self.book.home_paired {
                    self.authorize_connection()
                } else if self.paired && self.link_allowed && self.peer.is_some() {
                    self.view_connection()
                } else {
                    // A paused phone must still require a deliberate Resume.
                    self.device_menu()
                }
            }
            Selection => {
                self.intent = Some(Intent::Bindings(Bindings {
                    selection: !run.input.selection,
                    ..run.input
                }))
            }
            Codex => {
                // A queued click may outlive a phone disconnect or page refresh.
                if !run.codex && !self.codex_ready() {
                    return;
                }
                self.request(Command::Preference(Change::Codex(!run.codex)));
                if self.busy {
                    self.notification_change = Some(!run.codex);
                    if run.codex {
                        self.notifications.stop()
                    }
                }
            }
            Request if run.codex && self.codex_ready() => self.intent = Some(Intent::NotificationAccess),
            Privacy if run.codex && self.codex_ready() => {
                self.intent = Some(Intent::System("ms-settings:privacy-notifications"))
            }
            Request | Privacy => {}
            Sound => self.request(Command::Preference(Change::Sound(!run.otp_sound))),
            Login => {
                if let Some(on) = run.launch {
                    self.request(Command::Preference(Change::Login(!on)))
                }
            }
            Background => self.request(Command::Preference(Change::Background(!run.tray))),
            Wallpaper(3) => self.intent = Some(Intent::PanelPicture),
            Brightness => self.preferences.light.preview(self.preferences.run.panel_light),
            Picture(id) | RemovePicture(id) => {
                let pictures = &self.preferences.pictures;
                if self.switching || pictures.index(id).is_none() {
                    return;
                }
                if matches!(button, RemovePicture(_)) {
                    self.request(Command::Preference(Change::RemovePicture(id)));
                } else if !pictures.selected(id, run.wallpaper.kind) {
                    self.request(Command::Preference(Change::SelectPicture(id)));
                }
            }
            Wallpaper(i) => {
                if i < 3 && i != run.wallpaper.kind {
                    self.request(Command::Preference(Change::Wallpaper(i, None)))
                }
            }
            Pick => self.intent = Some(Intent::InboxFolder(self.book.current.clone())),
            Reset => self.request(Command::Preference(Change::Inbox(None))),
            Open => self.request(Command::FileAction(files::Operation::Inbox)),
            Measure => {
                self.preferences.chosen = Some(4);
                self.preferences.travel = Some((Instant::now(), self.preferences.offset, 4));
                self.storage_open()
            }
            RefreshStorage => self.read_storage(false),
            ClearCopies => self.confirm_cleanup(),
            Jump(_) | StorageBack => {}
        }
    }
    pub(super) fn settings(&mut self, ui: &mut Ui, area: R, now: Instant) -> bool {
        let p = ui.p;
        let (rail, mut b) = ui.sheet(area, 540.);
        let wide = rail.is_some();
        let scale = ui.c.text_scale();
        self.preferences.file_room = wide && b.h >= 370. * scale;
        if !self.preferences.file_room {
            if let Some(page) = self.preferences.storage.as_mut() {
                page.draw(ui, rail, b);
                return false;
            }
        }
        let short = area.h / scale < 390.;
        let header = ui.title_h(b.w);
        let heading = if short || wide { -2. } else { header - 14. };
        if !short && !wide {
            ui.heading(r(b.x, b.y, b.w, header - 28.), "偏好设置", None);
        }
        b.y += heading;
        b.h += 14. - heading;
        use notifications::Access;
        let state = self.notifications.view();
        let enabled = self.preferences.run.codex;
        let connected = self.codex_connected();
        let ready = connected && self.notifications.installed();
        let problem = enabled && ready && matches!(state.access, Access::Error | Access::Permission);
        let request_text = if state.access == Access::Permission {
            "允许通知访问"
        } else {
            "重试连接"
        };
        let privacy_text = "打开 Windows 通知设置";
        let request_width = if problem {
            (ui.c.measure(request_text, 13., 500) + 24.).ceil().min(b.w)
        } else {
            0.
        };
        let privacy_width = if problem {
            (ui.c.measure(privacy_text, 13., 500) + 24.).ceil().min(b.w)
        } else {
            0.
        };
        let stack_permission = request_width + privacy_width + 12. > b.w;
        let permission_h = 34f32.max((20. * scale + 12.).round());
        let buttons = if !problem {
            0.
        } else if stack_permission {
            2. * permission_h + 12.
        } else {
            permission_h + 8.
        };
        let notice = if !connected {
            if enabled { "手机已离线，连接后恢复提醒" } else { "需连接手机并安装 Codex 桌面版" }
        } else if !ready {
            "未检测到 Codex 桌面版，请先安装"
        } else if enabled {
            match state.access {
                Access::Checking => "正在检查通知权限…",
                Access::Permission => "等待 Windows 授权",
                Access::Error => "Windows 通知暂不可用",
                Access::Watching if !state.delivery.is_empty() => state.delivery,
                Access::Watching => "已开启，新的 Codex 通知会发到手机",
            }
        } else {
            "允许读取 Windows 通知后，仅转发 Codex 提醒"
        };
        let loading = self.loaded && self.preferences.pictures.poll(&self.worker);
        let grid = self.preferences.pictures.layout(b.w - 28., scale);
        let light_height = if self.preferences.run.panel_light.is_some() {
            (22. * scale + 14.).max(42.)
        } else {
            0.
        };
        let extra = grid.height + light_height;
        let icon_pad = ((22. * scale).round() - 22.).max(if wide { 0. } else { 1. });
        let plain = 46f32.max((20. * scale).round() + 20.);
        let noted = (20. * scale).round() + (18. * scale).round() + 23.;
        let segment = (18. * scale).round() + 12.;
        let segment = segment.max(32.);
        let band = segment - 32.;
        let reset_height = if self.preferences.run.screen != ScreenKeys::default() {
            42.
        } else {
            0.
        };
        // Header, subtitle and switch metrics also drive tab stops and
        // scroll anchoring. Font scaling must not shift just the paint.
        let login_h = if self.preferences.run.launch.is_none() {
            noted
        } else {
            plain
        };
        let tray_h = if self.preferences.run.tray {
            plain
        } else {
            noted
        };
        let codex_h = if notice.is_empty() {
            plain
        } else {
            let lines =
                ui.c.wrapped_lines(notice, (b.w - 80.).max(1.), 13., 400)
                    .unwrap_or(2)
                    .clamp(1, 3);
            noted + (lines - 1) as f32 * (18. * scale).round()
        };
        let key_h = 56f32.max(plain);
        let effective = self.preferences.effective_input();
        let key_blocked = effective.shortcut != self.preferences.run.input.shortcut;
        let search_h = if key_blocked { noted } else { key_h };
        let capture_h = if self.preferences.unavailable[0] {
            noted
        } else {
            key_h
        };
        let paste_h = if self.preferences.unavailable[1] || b.w > 480. {
            noted
        } else {
            key_h
        };
        let run_top = 122. + extra + band + icon_pad;
        let second = 31. + noted;
        let background_y = second + 1. + login_h;
        let release_y = background_y + tray_h + 1.;
        let release_h = noted + if b.w < 345. * scale { plain } else { 0. };
        let sync_top = run_top + release_y + release_h + 15. + icon_pad;
        let sound_y = second + 1. + codex_h + buttons;
        let keys = sync_top + sound_y + plain + 15. + icon_pad;
        let capture_y = 31. + search_h;
        let paste_y = capture_y + 1. + capture_h;
        let recall_y = paste_y + paste_h + 1.;
        let recall_h = if self.preferences.unavailable[2] || b.w > 480. {
            noted
        } else {
            key_h
        };
        let reset_y = recall_y + recall_h + 1.;
        let files = keys + reset_y + reset_height + 15. + icon_pad;
        let custom = self.transfers.as_ref().is_some_and(|h| h.custom_inbox());
        let change_w = 64f32.max(28. * scale + 20.);
        let reset_w = if custom {
            73f32.max(56. * scale + 14.)
        } else {
            0.
        };
        let action_h = 34f32.max(20. * scale + 8.);
        let action_w = change_w + reset_w + if custom { 26. } else { 16. };
        let stack_actions = b.w - action_w < 175. * scale;
        let file_second = second + if stack_actions { action_h + 8. } else { 0. };
        let storage_h = self
            .preferences
            .storage
            .as_ref()
            .map_or(0., |v| v.inline_height(ui, b.w - 8.));
        let file_h = file_second + plain + icon_pad + storage_h;
        let anchors = [0., run_top, sync_top, keys, files];
        let goals = anchors.map(|a| (a - 4.).max(0.));
        let natural = (files + file_h + 22. - b.h).max(0.);
        // The wheel stops at real content. An explicit rail click can
        // always put its heading first, even on a tall monitor.
        let page = &mut self.preferences;
        if let Some(i) = page.chosen {
            page.reach = goals[i].max(page.travel.map_or(0., |(_, from, _)| from));
        } else if page.offset <= natural + 0.5 && !ui.inputs.scrollbar.held() {
            page.reach = 0.;
        }
        let active = page.position(&anchors, &goals, natural, self.motion, now);
        if let Some(i) = page.chosen.filter(|_| page.travel.is_none()) {
            page.reach = goals[i];
        }
        let max = natural.max(page.reach);
        if let Some(side) = rail {
            category_rail(ui, side, active);
        }
        // The short layout's top inset scrolls with the first group.
        let inset = if short { 12. } else { 0. };
        let viewport = r(b.x, b.y - inset, b.w, b.h + inset);
        ui.scrollbar(
            ScrollPane::Settings,
            viewport,
            self.preferences.offset,
            max,
            22.,
            if self.preferences.travel.is_some() {
                0.36
            } else if p.dark {
                0.28
            } else {
                0.15
            },
        );
        let first = ui.inputs.areas.len();
        ui.c.clip(viewport);
        let top = b.y - self.preferences.offset;
        let end = b.x + b.w - 14.;
        let mut animating = loading;
        for (i, (name, key)) in GROUPS.iter().enumerate() {
            let y = top + anchors[i];
            let x = if wide {
                b.x + 4.
            } else {
                ui.c.icon(key, b.x + 16.5, y + 14. + icon_pad * 0.5, 23., None);
                b.x + 37.
            };
            ui.c.text(
                r(x, y + 3., b.x + b.w - x - 5., 22. + icon_pad),
                name,
                if wide { 17. } else { 16. },
                600,
                if wide && i == active { p.action } else { p.ink },
            );
        }
        let y = top + 40. + icon_pad;
        let tabs_w = (b.w - 60. * scale - 42.).clamp(170., 240. + 162. * (scale - 1.));
        ui.c.text(
            r(b.x + 14., y, b.w - tabs_w - 32., 38. + band),
            "外观主题",
            15.,
            500,
            p.ink,
        );
        let tabs = r(end - tabs_w, y, tabs_w, 38. + band);
        ui.segmented(
            tabs,
            3.,
            [
                (Action::Theme(Theme::Light), "浅色"),
                (Action::Theme(Theme::Dark), "深色"),
                (Action::Theme(Theme::System), "跟随系统"),
            ],
            match self.theme {
                Theme::Light => 0,
                Theme::Dark => 1,
                Theme::System => 2,
            },
            self.loaded && !self.busy,
        );
        let run = self.preferences.run;
        let available = self.loaded && !self.busy && !self.switching;
        ui.separator(r(b.x + 14., top + 88. + band + icon_pad, b.w - 28., 1.));
        self.preferences.pictures.row(
            ui,
            r(b.x + 14., top + 98. + band + icon_pad, b.w - 28., grid.height),
            grid,
            run.wallpaper.kind,
            available,
        );
        if let Some((_, value)) = self.preferences.light.value(run.panel_light) {
            wallpaper::slider(
                ui,
                r(
                    b.x + 14.,
                    top + 98. + band + icon_pad + extra - light_height,
                    b.w - 28.,
                    light_height,
                ),
                value,
                self.preferences.light.dragging(),
                available || self.preferences.light.saving(),
            );
        }
        let connection_status = self.link_status();
        let row = |i: usize, dy: f32, height: f32| {
            r(b.x + 4., top + anchors[i] + dy + icon_pad, b.w - 8., height)
        };
        let mut toggle = |ui: &mut Ui, b, action, name: &str, note: &str, on: bool, enabled| {
            let index = match action {
                Action::Setting(Button::Login) => 0,
                Action::Setting(Button::Background) => 1,
                Action::Live => 2,
                Action::Setting(Button::Selection) => 3,
                Action::Setting(Button::Codex) => 4,
                _ => 5,
            };
            let (t, moving) = self.preferences.switches[index].frame(on, now, self.motion);
            animating |= moving;
            // A short settings write blocks clicks, not the appearance of
            // every unrelated switch on the page.
            switch(
                ui,
                b,
                action,
                name,
                note,
                t,
                available,
                enabled && self.loaded,
            )
        };
        let run_dividers = [second - 1., background_y - 1., release_y - 1.];
        let sync_dividers = [second - 1., sound_y - 1.];
        let key_dividers = [capture_y - 1., paste_y - 1., recall_y - 1.];
        let file_dividers = [file_second - 1.];
        for group in [1, 2, 3, 4] {
            for y in match group {
                1 => &run_dividers[..],
                2 => &sync_dividers[..],
                3 => &key_dividers[..],
                _ => &file_dividers[..],
            } {
                ui.separator(r(
                    b.x + 14.,
                    top + anchors[group] + y + icon_pad,
                    b.w - 28.,
                    1.,
                ))
            }
        }
        toggle(
            ui,
            row(1, second, login_h),
            Action::Setting(Button::Login),
            "开机启动",
            if run.launch.is_none() {
                "启动项不可用"
            } else {
                ""
            },
            run.launch == Some(true),
            run.launch.is_some(),
        );
        toggle(
            ui,
            row(1, background_y, tray_h),
            Action::Setting(Button::Background),
            "关闭窗口后在后台运行",
            if run.tray {
                ""
            } else {
                "关闭主窗口时退出 Mori"
            },
            run.tray,
            true,
        );
        self.preferences.release.row(ui, row(1, release_y, release_h), available, noted);
        let live = self
            .peer
            .as_ref()
            .filter(|v| v.connected() && v.permits_live());
        let link = row(2, 30., noted);
        if let Some(live) = live {
            toggle(
                ui,
                link,
                Action::Live,
                "跨设备粘贴",
                if live.update_required() {
                    "请更新手机以恢复历史同步"
                } else {
                    "历史记录单独同步"
                },
                live.instant(),
                true,
            );
        } else if self.peer.as_ref().is_some_and(|p| p.connected()) {
            label(
                ui,
                r(link.x + 5., link.y, link.w - 10., link.h),
                "跨设备粘贴",
                "请先在手机的设置中开启跨设备粘贴",
            );
        } else {
            let (hint, caption) =
                if !self.paired && self.book.count() == 0 && !self.book.home_paired {
                    ("连接手机后可用", "连接手机")
                } else if self.paired && !self.link_allowed {
                    (connection_status, "管理设备")
                } else if self.paired && self.peer.is_some() {
                    (connection_status, "连接详情")
                } else if !self.paired && self.book.current.is_empty() {
                    ("未选择手机", "选择手机")
                } else {
                    ("手机尚未连接", "管理设备")
                };
            let width = (ui.c.measure(caption, 13., 500) + 30.)
                .ceil()
                .min((link.w - 112.).max(60.));
            let btn = r(end - width, link.mid().1 - action_h / 2., width, action_h);
            label(
                ui,
                r(link.x + 5., link.y, btn.x - link.x - 10., link.h),
                "跨设备粘贴",
                hint,
            );
            if available {
                ui.hit(Action::Setting(Button::LinkSetup), link, 8.)
            }
            ui.c.rim(btn, 8., p.line, 1.);
            ui.c.center(
                btn,
                caption,
                13.,
                500,
                if available { p.action } else { p.muted },
            );
        }
        let translation = row(1, 30., noted);
        let selection = Action::Setting(Button::Selection);
        if run.input.selection && !effective.selection {
            let retry_width = (ui.c.measure("重试", 13., 500) + 22.).max(58.);
            let retry = r(
                end - 48. - retry_width,
                translation.mid().1 - action_h / 2.,
                retry_width,
                action_h,
            );
            label(
                ui,
                r(
                    translation.x + 5.,
                    translation.y,
                    retry.x - translation.x - 10.,
                    translation.h,
                ),
                "划词翻译",
                "未生效",
            );
            if available {
                ui.hit(Action::Setting(Button::RetrySelection), retry, 8.);
                ui.hit(
                    selection,
                    r(end - 44., translation.y, 52., translation.h),
                    9.,
                );
            }
            ui.c.rim(retry, 8., p.line, 1.);
            ui.c.center(
                retry,
                "重试",
                13.,
                500,
                if available { p.action } else { p.muted },
            );
            track(
                ui,
                r(end - 40., translation.mid().1 - 11., 40., 22.),
                selection,
                (1., 1.),
                true,
            );
        } else {
            toggle(
                ui,
                translation,
                selection,
                "划词翻译",
                "点双眼翻译，必要时在本机识别选区",
                run.input.selection,
                true,
            );
        }
        let codex = row(2, second, codex_h);
        toggle(
            ui,
            codex,
            Action::Setting(Button::Codex),
            "同步 Codex 通知",
            notice,
            enabled,
            enabled || ready,
        );
        if problem {
            let y = codex.y + codex.h;
            for (i, (action, title, width)) in [
                (Button::Request, request_text, request_width),
                (Button::Privacy, privacy_text, privacy_width),
            ]
            .into_iter()
            .enumerate()
            {
                let (dx, dy) = if i == 0 {
                    (0., 0.)
                } else if stack_permission {
                    (0., permission_h + 4.)
                } else {
                    (request_width + 8., 0.)
                };
                let btn = r(b.x + dx, y + dy, width, permission_h);
                if available {
                    ui.hit(Action::Setting(action), btn, 8.);
                }
                ui.c.center(btn, title, 13., 500, p.action);
            }
        }
        toggle(
            ui,
            row(2, sound_y, plain),
            Action::Setting(Button::Sound),
            "验证码提示音",
            "",
            run.otp_sound,
            true,
        );
        let key = row(3, 30., search_h);
        let max_key = (key.w - 98. * scale).max(110.);
        let search = run.input.shortcut.name();
        let label_w = ui.c.measure(search, 13.5, 500);
        let key_width = (label_w + 46.).ceil().clamp(96., max_key);
        let box_h = 36f32.max((21. * scale + 9.).ceil());
        let pick = r(end - key_width, key.mid().1 - box_h / 2., key_width, box_h);
        label(
            ui,
            r(key.x, key.y, pick.x - key.x - 8., key.h),
            "全局搜索",
            if key_blocked {
                "未生效，点击更换或重试"
            } else {
                ""
            },
        );
        ui.c.rim(pick, 9., p.line, 1.);
        if available {
            ui.hit(Action::Setting(Button::SearchKey), key, 9.)
        }
        ui.c.center(
            r(pick.x, pick.y, pick.w - 20., pick.h),
            search,
            13.5 * ((key_width - 34.) / label_w.max(1.)).min(1.),
            500,
            p.ink,
        );
        ui.chevron(r(end - 28., pick.y, 24., pick.h), false, p.muted);
        for (i, (name, y, h)) in [
            ("截图", capture_y, capture_h),
            ("贴图", paste_y, paste_h),
            ("找回贴图", recall_y, recall_h),
        ]
        .into_iter()
        .enumerate()
        {
            let area = row(3, y, h);
            let listening = self.preferences.recording == Some(i);
            let available_width = (area.w - 34. - if i == 2 { 64. } else { 32. } * scale).max(64.);
            let feedback = self.preferences.record_hint.filter(|_| listening);
            let mut caption = if !listening {
                run.screen.name(i)
            } else if self.preferences.record_mods != 0 {
                ScreenKeys::modifiers(self.preferences.record_mods) + "…"
            } else if let Some(hint) = feedback {
                hint.to_string()
            } else {
                "请按快捷键…".to_string()
            };
            if ui.c.measure(&caption, 14., 500) + 24. > available_width {
                caption = caption.replace(" + ", "+");
            }
            let measured = ui.c.measure(&caption, 14., 500);
            let width = (measured + 24.).ceil().clamp(48., available_width);
            let field = r(end - width, area.mid().1 - box_h / 2., width, box_h);
            let left = (field.x - area.x - 8.).max(1.);
            let note = if listening {
                ""
            } else if run.screen.0[i].0 == 0 {
                "F4 已用于其他操作"
            } else if self.preferences.unavailable[i] {
                if left < 108. * scale {
                    "已占用"
                } else {
                    "快捷键已被占用"
                }
            } else if i == 2 && b.w > 480. && left >= 200. * scale {
                "从最近关闭的一张开始找回"
            } else if i == 1 && b.w > 480. && left >= 230. * scale {
                "贴出截图选区或剪贴板图片"
            } else {
                ""
            };
            label(ui, r(area.x, area.y, left, area.h), name, note);
            let action = Action::Setting(Button::CaptureKey(i));
            if available {
                ui.hit(action, area, 9.);
            }
            let alert = feedback.is_some() && self.preferences.record_mods == 0
                || !listening && self.preferences.unavailable[i] && run.screen.0[i].0 != 0;
            let tint = if alert { p.danger } else { p.action };
            if listening || ui.inputs.hot == Some(action) {
                ui.c.round_a(field, 9., tint, 0.055);
            }
            ui.c.rim(
                field,
                9.,
                if alert {
                    p.danger
                } else if listening {
                    p.accent
                } else {
                    p.line
                },
                1.,
            );
            ui.c.center(
                field,
                &caption,
                14. * ((width - 12.) / measured.max(1.)).min(1.),
                500,
                if listening { tint } else { p.ink },
            );
        }
        if reset_height > 0. {
            let reset = r(end - 188., row(3, reset_y, 42.).y + 2., 188., 36.);
            if available {
                ui.hit(Action::Setting(Button::ResetKeys), reset, 9.);
            }
            ui.c.center(
                reset,
                "恢复默认 F1 / F3 / F4",
                14.,
                500,
                if available { p.action } else { p.muted },
            );
        }
        let file = row(4, 30., noted);
        let dir = self.transfers.as_ref().and_then(|h| h.inbox_path().ok());
        let width = if stack_actions {
            file.w
        } else {
            file.w - action_w
        };
        let area = r(file.x, file.y, width, file.h);
        let button_y = if stack_actions {
            file.y + file.h
        } else {
            file.mid().1 - action_h / 2.
        };
        let detail_w = (area.w - if dir.is_some() { 35. } else { 0. }).max(12.);
        let short = match dir.as_deref() {
            Some(d) => folder_label(ui.c, detail_w - 10., d),
            None => "请选择接收文件夹".into(),
        };
        let title = format!("接收文件夹 · {}", self.book.label());
        if dir.is_some() {
            let open = Action::Setting(Button::Open);
            if available {
                ui.hit(open, area, 8.)
            }
            let hot = available && ui.inputs.hot == Some(open);
            let icon = r(area.x + area.w - 34., area.mid().1 - 16., 32., 32.);
            if hot {
                ui.c.round_a(icon, 9., p.action, 0.08);
            }
            ui.c.material(
                "folder_open_outlined",
                icon.mid().0,
                icon.mid().1,
                18.,
                if hot { p.action } else { p.muted },
            );
        }
        label(ui, r(area.x, area.y, detail_w, area.h), &title, &short);
        if custom {
            let reset = r(end - change_w - 13. - reset_w, button_y, reset_w, action_h);
            if available {
                ui.hit(Action::Setting(Button::Reset), reset, 8.)
            }
            ui.c.center(reset, "恢复默认", 14., 500, p.action);
        }
        let change = r(end - change_w - 4., button_y, change_w, action_h);
        ui.c.rim(change, 8., p.line, 1.);
        if available {
            ui.hit(Action::Setting(Button::Pick), change, 8.)
        }
        ui.c.center(change, "更改", 14., 500, p.ink);
        let space = row(4, file_second, plain);
        if let Some(storage) = self.preferences.storage.as_mut() {
            storage.inline(ui, space, storage_h, available);
        } else {
            if available {
                ui.hit(Action::Setting(Button::Measure), space, 8.)
            }
            label(
                ui,
                r(space.x, space.y, space.w - 29., space.h),
                "存储空间",
                "",
            );
            ui.c.material(
                "chevron_right_rounded",
                end - 9.,
                space.mid().1,
                18.,
                p.muted,
            );
        }
        ui.c.pop();
        let bottom = b.y + b.h;
        for (_, a) in &mut ui.inputs.areas[first..] {
            let edge = (a.y + a.h).min(bottom);
            a.y = a.y.max(viewport.y);
            a.h = (edge - a.y).max(0.);
        }
        ui.inputs.areas.retain(|(_, a)| a.h > 1.);
        ui.inputs.max_scroll = max;
        self.preferences.travel.is_some() || animating
    }
}
