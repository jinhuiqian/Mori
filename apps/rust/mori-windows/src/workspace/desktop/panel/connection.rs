//! One device dialog for the workspace list, consent, discovery and comparison.
//! Actions refer to the original request or the stable device id.
use super::*;

#[derive(Default)]
pub(super) struct Connection {
    lines: Vec<Line>,
    add: Option<usize>,
    pub(super) more: Option<usize>,
    pub(super) targets: Vec<(usize, String)>,
    pub discovery: Option<Instant>,
    reveal_current: std::cell::Cell<bool>,
    // A details panel can be open before an adapter has an address.
    endpoint: Option<Option<std::net::SocketAddr>>,
}
enum Line {
    Computer {
        slot: usize,
        sub: String,
        local: bool,
        selected: bool,
        connected: bool,
        resume: Option<usize>,
        more: Option<usize>,
    },
    Title(String),
    Note(String),
    Address(String),
    Code(String, Instant),
    Actions(Vec<(usize, bool)>),
}
impl Panel {
    pub(in super::super) fn devices() -> Self {
        let mut p = Self::new("连接设备");
        p.connection = Some(Connection::default());
        p
    }
    fn line(&mut self, line: Line) {
        if let Some(panel) = &mut self.connection {
            panel.lines.push(line)
        }
    }
    pub(in super::super) fn profile(
        &mut self,
        name: String,
        sub: &str,
        local: bool,
        selected: bool,
        connected: bool,
        action: Option<&'static str>,
        manage: Option<String>,
        click: impl FnOnce(&mut App) + 'static,
    ) {
        let slot = self.entries.len();
        self.add(name, move |app, _| click(app));
        if selected {
            self.connection.as_ref().unwrap().reveal_current.set(true);
        }
        let resume = action.map(|name| {
            let i = self.entries.len();
            self.add(name, |a, _| a.activate(Action::Connect));
            i
        });
        let more = manage.map(|id| {
            let i = self.entries.len();
            let label = if selected {
                "设备选项".to_string()
            } else {
                format!("管理{}", self.entries[slot].0)
            };
            self.add(label, |_, _| {});
            self.connection.as_mut().unwrap().targets.push((i, id));
            i
        });
        self.line(Line::Computer {
            slot,
            sub: sub.to_string(),
            local,
            selected,
            connected,
            resume,
            more,
        })
    }
    pub(in super::super) fn add_phone_action(&mut self) {
        let i = self.entries.len();
        self.add("添加手机", |a, _| a.add_phone_dialog());
        self.connection.as_mut().unwrap().add = Some(i);
    }
    pub(in super::super) fn refresh_device_status(&mut self, status: &str, online: bool) {
        if let Some(parent) = &mut self.device_parent {
            parent.refresh_device_status(status, online);
        }
        if let Some(view) = &mut self.connection {
            for line in &mut view.lines {
                if let Line::Computer {
                    selected: true,
                    local,
                    sub,
                    connected,
                    ..
                } = line
                {
                    if !*local {
                        if sub != status {
                            *sub = status.into();
                        }
                        *connected = online;
                    }
                }
            }
        }
    }
    pub(in super::super) fn device_action(
        &mut self,
        name: impl Into<String>,
        filled: bool,
        click: impl FnOnce(&mut App) + 'static,
    ) {
        let slot = self.entries.len();
        self.add(name, move |app, _| click(app));
        if let Some(Line::Actions(buttons)) =
            self.connection.as_mut().and_then(|v| v.lines.last_mut())
        {
            buttons.push((slot, filled))
        } else {
            self.line(Line::Actions(vec![(slot, filled)]))
        }
    }
    pub(in super::super) fn device_title(&mut self, name: impl Into<String>) {
        self.line(Line::Title(name.into()))
    }
    pub(in super::super) fn device_note(&mut self, note: impl Into<String>) {
        self.line(Line::Note(note.into()))
    }
    pub(in super::super) fn device_address(&mut self, addr: String) {
        self.line(Line::Address(addr))
    }
    pub(in super::super) fn discovering(name: String, addr: Option<String>, until: Instant) -> Self {
        let mut p = Self::devices();
        p.title = "等待手机连接".into();
        p.follow_discovery(until);
        p.device_title(name);
        if let Some(addr) = addr {
            p.device_note("在手机点「手动连接」，输入下方地址。");
            p.line(Line::Address(addr));
        } else {
            p.device_note("在手机点「连接电脑」，选择上面的电脑名称。");
            p.device_action("查看连接地址", false, |a| a.connection_details(true));
        }
        p
    }
    pub(in super::super) fn comparing(
        id: String,
        phone: String,
        code: String,
        until: Instant,
        approved: bool,
    ) -> Self {
        let mut panel = Self::devices();
        panel.pairing = Some(id.clone());
        panel.device_title(phone);
        panel.device_note(if approved {
            "等待手机确认，请在手机端核对安全码。"
        } else {
            "请核对两端显示的安全码。"
        });
        panel.line(Line::Code(code, until));
        if !approved {
            let accept = id.clone();
            panel.device_action("一致，连接", true, move |a| {
                if let Some(peer) = &a.peer {
                    if Instant::now() < until {
                        peer.agree(&accept, true);
                        // Keep the code available if the computer was confirmed
                        // before the phone. The response may have closed meanwhile.
                        a.nearby_request();
                        return;
                    }
                    peer.agree(&accept, false);
                }
                a.error = Some("连接请求已过期，请重新连接。")
            });
        }
        panel.device_action(
            if approved { "取消连接" } else { "拒绝" },
            false,
            move |a| {
                if let Some(peer) = &a.peer {
                    if peer.nearby().is_some_and(|prompt| prompt.id == id) {
                        a.cancel_new_pairing();
                    }
                }
            },
        );
        panel
    }
    pub(in super::super) fn follow_discovery(&mut self, until: Instant) {
        if let Some(c) = &mut self.connection {
            c.discovery = Some(until);
        }
    }
    pub(in super::super) fn follow_endpoint(&mut self, addr: Option<std::net::SocketAddr>) {
        if let Some(c) = &mut self.connection {
            c.endpoint = Some(addr);
        }
    }
    pub(in super::super) fn followed_endpoint(&self) -> Option<Option<std::net::SocketAddr>> {
        self.connection.as_ref()?.endpoint
    }
    pub(in super::super) fn discovery(&self) -> Option<Instant> {
        self.connection.as_ref()?.discovery
    }
    pub(in super::super) fn waiting_for_phone(&self) -> bool {
        self.discovery().is_some() || self.pairing.is_some()
    }
}
impl Connection {
    pub(super) fn draw(&self, ui: &mut Ui, b: R, title: &str, entries: &[(String, Click)], scroll: &mut f32) {
        let p = ui.p;
        let width = (b.w - 40.).min(460.).max(160.);
        let available = width - 40.;
        let scale = ui.c.text_scale().max(1.);
        let note_line = (21. * scale).ceil();
        let mut heights = Vec::with_capacity(self.lines.len());
        let mut actions = Vec::new();
        for line in &self.lines {
            let h = match line {
                Line::Computer { .. } => 78. + (ui.c.text_scale() - 1.).max(0.) * 26.,
                Line::Title(_) => (26. * scale + 6.).ceil(),
                Line::Note(t) => {
                    let lines = ui.c.wrapped_lines(t, available, 13., 400)
                        .unwrap_or(2).clamp(1, 8);
                    note_line * lines as f32 + 7.
                }
                Line::Address(_) => 35.,
                Line::Code(..) => 111.,
                Line::Actions(ids) => {
                    let (mut x, mut y) = (0., 0.);
                    for &(i, main) in ids {
                        let w = (ui.c.measure(&entries[i].0, 14., 500).ceil()
                            + if main { 38. } else { 29. })
                        .clamp(64., available);
                        if x > 0. && x + w > available {
                            x = 0.;
                            y += 46.;
                        }
                        actions.push((i, r(x, y + 3., w, 40.), main));
                        x += w + 8.;
                    }
                    y + 46.
                }
            };
            heights.push(h);
        }
        let total = heights.iter().sum::<f32>();
        let height = (total + if self.add.is_some() { 89. } else { 101. }).min(b.h - 16.);
        let card = r(
            ((b.w - width) / 2.).floor(),
            ((b.y + b.h - height) / 2.).floor(),
            width,
            height,
        );
        ui.layer(4, card, 18., p.ink);
        ui.inputs.areas.push((Action::PanelBody, card));
        let x = card.x + 20.;
        let top = card.y + 17.;
        let badge = r(x, top, 32., 32.);
        ui.c.round(badge, 9., p.selected);
        ui.c.rim(badge, 9., p.accent, 0.16);
        ui.c.material("smartphone_rounded", x + 16., top + 16., 17., p.action);
        ui.c.text(
            r(
                x + 42.,
                top,
                (width - if self.add.is_some() { 216. } else { 118. }).max(50.),
                32.,
            ),
            title,
            17.5,
            600,
            p.ink,
        );
        if let Some(index) = self.add {
            let target = r(card.x + width - 151., card.y + 14., 90., 36.);
            let action = Action::Choice(index);
            ui.hit(action, target, 9.);
            ui.c.round(target, 9., p.selected);
            ui.c.icon("add", target.x + 15., target.mid().1, 15., Some(p.action));
            ui.c.center(
                r(target.x + 24., target.y, 60., target.h),
                "添加手机",
                13.,
                600,
                p.action,
            );
        }
        ui.mark(
            r(card.x + width - 55., card.y + 12., 40., 40.),
            Action::ClosePanel,
            "close",
            17.,
            p.ink,
        );
        ui.separator(r(x, card.y + 62., available, 1.));
        let area = r(
            x,
            card.y + 75.,
            available,
            (height - if self.add.is_some() { 89. } else { 93. }).max(1.),
        );
        let max = (total - area.h).max(0.);
        if self.reveal_current.replace(false) && max > 0. {
            // Reveal the active device and its controls on the first frame only.
            // A manual scroll or closing the nested menu must keep its position.
            let mut edge = 0.;
            for (line, h) in self.lines.iter().zip(&heights) {
                edge += *h;
                if matches!(line, Line::Computer { selected: true, .. }) {
                    *scroll = (edge - area.h).max(0.);
                    break;
                }
            }
        }
        *scroll = scroll.clamp(0., max);
        ui.inputs.max_scroll = max;
        let mut y = area.y - *scroll;
        let first = ui.inputs.areas.len();
        let mut actions = actions.into_iter();
        ui.c.clip(area);
        for (line, h) in self.lines.iter().zip(heights) {
            let row = r(x, y, available, h);
            match line {
                Line::Title(t) => ui.c.text(row, t, 18., 600, p.ink),
                Line::Note(t) => ui.c.label(
                    row,
                    t,
                    13.,
                    400,
                    p.muted,
                    false,
                    ((h - 7.) / note_line).round() as u8,
                ),
                Line::Address(addr) => {
                    ui.c.icon("system:network", x + 10., y + 16., 17., None);
                    ui.c.text(r(x + 28., y, 66., 32.), "电脑 IP", 13., 400, p.muted);
                    ui.c.text(r(x + 94., y, available - 96., 32.), addr, 14., 600, p.ink);
                }
                Line::Code(code, until) => {
                    let chars = code.chars().count().max(1) as f32;
                    let pitch = ((available - 36.) / chars).min(17.5);
                    let size = (pitch * 1.47).min(26.);
                    let width = pitch * chars + 36.;
                    let field = r(x, y + 5., width, 61.);
                    ui.c.round(field, 13., p.selected);
                    ui.c.rim(field, 13., p.accent, 0.32);
                    // The comparison is short ASCII. Equal-width cells keep the
                    // groups legible at narrow widths without clipping a digit.
                    for (i, ch) in code
                        .chars()
                        .enumerate()
                        .filter(|(_, ch)| !ch.is_whitespace())
                    {
                        let x = field.x + 18. + (i as f32 + 0.5) * pitch;
                        ui.c.center(
                            r(x - size, field.y, size * 2., field.h),
                            &ch.to_string(),
                            size,
                            600,
                            p.action,
                        );
                    }
                    let seconds = until
                        .saturating_duration_since(Instant::now())
                        .as_millis()
                        .div_ceil(1000);
                    ui.c.text(
                        r(x, y + 75., available, 24.),
                        &format!("{seconds} 秒内确认"),
                        13.,
                        400,
                        p.muted,
                    );
                }
                Line::Actions(ids) => {
                    for (i, btn, primary) in actions.by_ref().take(ids.len()) {
                        let a = Action::Choice(i);
                        let btn = btn.offset(x, y);
                        let name = &entries[i].0;
                        if primary {
                            ui.primary(btn, a, name, "", true)
                        } else {
                            let destructive = matches!(name.as_str(), "移除手机" | "解除配对");
                            ui.hit(a, btn, 10.);
                            if matches!(
                                name.as_str(),
                                "添加手机" | "连接手机" | "配对并同步" | "允许同步"
                            ) {
                                ui.c.rim(btn, 10., p.line, 1.);
                            }
                            ui.c.center(
                                btn,
                                name,
                                14.,
                                500,
                                if destructive {
                                    p.danger
                                } else if self.discovery.is_some() {
                                    p.muted
                                } else {
                                    p.action
                                },
                            );
                        }
                    }
                }
                Line::Computer {
                    slot,
                    sub,
                    local,
                    selected,
                    connected,
                    resume,
                    more,
                } => {
                    let b = r(x, y, available, h - 8.);
                    let middle = b.mid().1;
                    let a = Action::Choice(*slot);
                    ui.c.round(b, 12., if *selected { p.selected } else { p.paper });
                    ui.c.rim(
                        b,
                        12.,
                        if *selected { p.accent } else { p.line },
                        if *selected { 0.3 } else { 0.68 },
                    );
                    if !*selected {
                        let mut select = b;
                        if more.is_some() {
                            select.w -= 48.;
                        }
                        ui.hit(a, select, 12.);
                    }
                    ui.c.round(
                        r(x + 12., middle - 18., 36., 36.),
                        9.,
                        if *selected { p.paper } else { p.soft },
                    );
                    ui.c.icon(
                        if *local {
                            "system:display"
                        } else {
                            "material:smartphone_rounded"
                        },
                        x + 30.,
                        middle,
                        19.,
                        if *local { None } else { Some(p.action) },
                    );
                    let mut end = b.x + b.w - 12.;
                    if let Some(more) = *more {
                        let area = r(end - 34., middle - 18., 38., 36.);
                        let action = Action::Choice(more);
                        ui.hit(action, area, 9.);
                        if ui.inputs.hot == Some(action) {
                            ui.c.round_a(area, 9., p.ink, 0.065);
                        }
                        ui.c.material("more_horiz_rounded", area.mid().0, middle, 19., p.action);
                        end -= 40.;
                    }
                    if *selected {
                        if let Some(i) = *resume {
                            let area = r(end - 76., middle - 17., 76., 34.);
                            ui.primary(area, Action::Choice(i), &entries[i].0, "", true);
                            end -= 82.;
                        } else {
                            ui.c.round(r(end - 18., middle - 9., 18., 18.), 9., p.action);
                            ui.c.icon("check", end - 9., middle, 14., Some(0xffffff));
                            end -= 24.;
                        }
                    }
                    let left = x + 60.;
                    let width = (end - left).max(1.);
                    let line_h = (20. * ui.c.text_scale()).min((b.h - 6.) / 2.);
                    ui.c.text(
                        r(left, middle - line_h - 2., width, line_h),
                        &entries[*slot].0,
                        14.,
                        600,
                        p.ink,
                    );
                    let dot = if *local { 0. } else { 12. };
                    if !*local {
                        ui.c.round(
                            r(left, middle + line_h * 0.5 - 1., 6., 6.),
                            3.,
                            if *connected { 0x269655 } else { p.muted },
                        );
                    }
                    ui.c.text(
                        r(left + dot, middle + 2., (width - dot).max(1.), line_h),
                        sub,
                        12.5,
                        400,
                        p.supporting(),
                    );
                }
            }
            y += h;
        }
        ui.c.pop();
        for (_, a) in &mut ui.inputs.areas[first..] {
            let end = (a.y + a.h).min(area.y + area.h);
            a.y = a.y.max(area.y);
            a.h = (end - a.y).max(0.);
        }
        ui.inputs.areas.retain(|v| v.1.h > 0.);
        if max > 0. {
            let h = (area.h * area.h / total).max(17.);
            ui.c.round_a(
                r(
                    area.x + available + 7.,
                    area.y + (area.h - h) * (*scroll) / max,
                    3.,
                    h,
                ),
                1.5,
                p.muted,
                0.5,
            );
        }
    }
}
