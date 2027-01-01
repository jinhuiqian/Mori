//! Native, owner-bound mirror sheets. A sheet can handle local input only
//! while the displayed generation, focus lease and control epoch still match.
use super::*;
#[cfg(test)]
mod tests;
use crate::graphics::R;
use std::time::Duration;

const EDGE: f32 = 12.;
const HEADER: f32 = 52.;
const LINE: f32 = 36.;
const NOTICE: usize = 0x743e;
const INK: u32 = 0xf4f4f6;
const MUTED: u32 = 0x9e9ea8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Close,
    Tool(Tool),
    Mode(u8),
    Slide,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Lease {
    epoch: i64,
    focus: i64,
    generation: i32,
    mode: u8,
    paused: bool,
    suspended: u8,
    permission: bool,
    audio_capable: bool,
}
impl Lease {
    fn read(s: &session::State) -> Option<Self> {
        s.focused.then_some(Self {
            epoch: s.epoch,
            focus: s.focus,
            generation: s.format.generation,
            mode: s.format.mode,
            paused: s.paused,
            suspended: s.suspended,
            permission: s.sound_status == "permission",
            audio_capable: s.format.audio,
        })
    }
}

struct Row {
    caption: String,
    icon: Option<&'static str>,
    action: Action,
    selected: bool,
}
struct Content {
    title: &'static str,
    message: &'static str,
    rows: Vec<Row>,
    footer: String,
    audio: Option<volume::Source>,
    compact: bool,
}
impl Content {
    fn option(
        &mut self,
        caption: impl Into<String>,
        action: Action,
        icon: Option<&'static str>,
        selected: bool,
    ) {
        self.rows.push(Row {
            caption: caption.into(),
            action,
            icon,
            selected,
        })
    }
    fn build(tool: Tool, s: &session::State, look: rail::State, rail: &rail::Rail) -> Option<Self> {
        use Tool::*;
        let mut view = Self {
            title: "",
            message: "",
            rows: vec![],
            footer: String::new(),
            audio: None,
            compact: tool == More,
        };
        match tool {
            Volume if look.audio && !look.permission => {
                view.title = "投屏音量";
                view.audio = Some(volume::Source::read(s)?);
                view.message = volume::message(s);
            }
            Audio if look.permission => {
                view.title = "开启投屏声音";
                view.message = volume::PERMISSION;
            }
            Quality if look.live => {
                view.title = "投屏画质";
                for (i, text) in ["自动适应网络", "清晰优先", "流畅优先", "兼容模式"]
                    .into_iter()
                    .enumerate()
                {
                    view.option(text, Action::Mode(i as u8), None, s.format.mode == i as u8);
                }
                view.footer = format!("当前 {} × {}", s.format.w, s.format.h);
            }
            Status | More => {
                view.title = if tool == More {
                    "更多投屏操作"
                } else {
                    look.status()
                };
                view.message = if tool == More {
                    look.status()
                } else {
                    look.help()
                };
                if tool == More {
                    if look.audio && !rail.contains(Audio) {
                        let title = if look.muted || look.permission {
                            "开启投屏声音"
                        } else {
                            "静音投屏声音"
                        };
                        view.option(title, Action::Tool(Audio), Some(look.glyph(Audio)), false);
                        if !look.permission {
                            view.option(
                                format!("投屏音量 · {}%", s.volume),
                                Action::Tool(Volume),
                                Some(look.glyph(Volume)),
                                false,
                            );
                        }
                    }
                    if look.controls && !rail.contains(Recent) {
                        view.option(
                            "最近任务",
                            Action::Tool(Recent),
                            Some(look.glyph(Recent)),
                            false,
                        );
                    }
                    view.option(
                        if look.pinned {
                            "取消置顶"
                        } else {
                            "置顶窗口"
                        },
                        Action::Tool(Pin),
                        Some(look.glyph(Pin)),
                        look.pinned,
                    );
                    view.option(
                        "最小化",
                        Action::Tool(Minimize),
                        Some(look.glyph(Minimize)),
                        false,
                    );
                }
            }
            _ => return None,
        }
        Some(view)
    }
    fn description_height(&self, width: f32) -> f32 {
        if self.message.is_empty() {
            return 0.;
        }
        let size = if self.audio.is_some() || self.compact {
            13.
        } else {
            15.
        };
        let characters = (((width - 28.) / size).floor() as usize).max(1);
        let lines = self
            .message
            .chars()
            .count()
            .div_ceil(characters)
            .clamp(1, 6);
        lines as f32
            * if self.audio.is_some() || self.compact {
                18.
            } else {
                20.
            }
    }
}

struct Body {
    content: Content,
    width: f32,
    height: f32,
    offset: f32,
    limit: f32,
    hot: Option<Action>,
    pressed: Option<Action>,
    value: u8,
}
impl Body {
    fn new(content: Content, w: f32, h: f32) -> Self {
        let width = (w - EDGE * 2.).min(320.);
        let first = content.description_height(width);
        let amount = content.rows.len() as f32 * if content.compact { LINE } else { LINE + 2. };
        let footer = if content.footer.is_empty() { 0. } else { 18. };
        let audio = if content.audio.is_some() { 34. } else { 0. };
        let total = HEADER
            + first
            + if first > 0. && amount > 0. { 6. } else { 0. }
            + amount
            + footer
            + audio
            + 14.;
        let height = (h - EDGE * 2.).min(total);
        let value = content.audio.map_or(0, |source| source.volume);
        Self {
            content,
            width,
            height,
            offset: 0.,
            limit: (total - height).max(0.),
            hot: None,
            pressed: None,
            value,
        }
    }
    fn rect(&self) -> R {
        r(EDGE, EDGE, self.width, self.height)
    }
    fn first(&self) -> f32 {
        let h = self.content.description_height(self.width);
        EDGE + HEADER + h + if h > 0. { 6. } else { 0. } - self.offset
    }
    fn row(&self, i: usize) -> R {
        r(
            EDGE + 14.,
            self.first()
                + i as f32
                    * if self.content.compact {
                        LINE
                    } else {
                        LINE + 2.
                    },
            self.width - 28.,
            LINE,
        )
    }
    fn close(&self) -> R {
        r(EDGE + self.width - 44., EDGE + 12., 30., 30.)
    }
    fn slider(&self) -> R {
        r(EDGE, EDGE + HEADER - self.offset, self.width, 28.)
    }
    fn body(&self) -> R {
        r(EDGE, EDGE + HEADER, self.width, self.height - HEADER - 10.)
    }
    fn hit(&self, x: f32, y: f32) -> Option<Action> {
        if self.close().contains(x, y) {
            return Some(Action::Close);
        }
        if !self.body().contains(x, y) {
            return None;
        }
        if self.content.audio.is_some() && self.slider().contains(x, y) {
            let (a, b) = volume::track(self.width);
            return ((a - 10.)..(b + 10.))
                .contains(&(x - EDGE))
                .then_some(Action::Slide);
        }
        self.content
            .rows
            .iter()
            .enumerate()
            .find(|(i, _)| self.row(*i).contains(x, y))
            .map(|(_, r)| r.action)
    }
    fn scroll(&mut self, delta: f32) {
        self.offset = (self.offset + delta).clamp(0., self.limit)
    }
    fn focus(&mut self, step: i32) {
        let n = self.content.rows.len();
        if n == 0 {
            return;
        }
        let current = self
            .content
            .rows
            .iter()
            .position(|v| Some(v.action) == self.hot);
        let next = match current {
            Some(i) => (i as i32 + step).rem_euclid(n as i32) as usize,
            None if step < 0 => n - 1,
            None => 0,
        };
        self.hot = Some(self.content.rows[next].action);
        let r = self.row(next);
        let b = self.body();
        if r.y < b.y {
            self.scroll(r.y - b.y)
        } else if r.y + r.h > b.y + b.h {
            self.scroll(r.y + r.h - b.y - b.h)
        }
    }
    fn paint(&self, c: &mut Canvas, progress: f32) {
        let b = self.rect();
        let layered = c.begin_popup(b, progress, (b.x + b.w, b.y + b.h / 2.));
        c.shadow(b, 14., 0x000000, 0.52, 24, 10.);
        c.shadow(b, 14., 0x000000, 0.26, 4, 1.);
        c.round(b, 14., 0x171821);
        c.rim(b, 14., 0xffffff, 0.13);
        let close = self.close();
        if self.hot == Some(Action::Close) {
            c.round_a(close, 8., 0xffffff, 0.07)
        }
        let (x, y) = close.mid();
        c.icon("close", x, y, 16., Some(MUTED));
        let right = close.x;
        c.text(
            r(b.x + 14., b.y + 12., right - b.x - 14., 30.),
            self.content.title,
            14.5,
            600,
            INK,
        );
        c.clip(self.body());
        let mut top = EDGE + HEADER - self.offset;
        if let Some(mixer) = self.content.audio {
            volume::draw(
                c,
                self.slider(),
                self.value,
                mixer.audio,
                self.pressed == Some(Action::Slide),
            );
            top += 34.;
        }
        if !self.content.message.is_empty() {
            let h = self.content.description_height(b.w);
            c.label(
                r(b.x + 14., top, b.w - 28., h + 1.),
                self.content.message,
                if self.content.audio.is_some() || self.content.compact {
                    13.
                } else {
                    15.
                },
                400,
                MUTED,
                false,
                6,
            );
        }
        for (i, item) in self.content.rows.iter().enumerate() {
            let row = self.row(i);
            if item.selected {
                c.round_a(row, 9., 0x2d68df, 0.16);
                c.rim(row, 9., 0x2d68df, 0.32)
            } else if self.hot == Some(item.action) {
                c.round_a(
                    row,
                    9.,
                    0xffffff,
                    if self.pressed == self.hot { 0.14 } else { 0.07 },
                )
            }
            let mut left = row.x + 11.;
            let y = row.mid().1;
            if let Some(mark) = item.icon {
                c.icon(
                    mark,
                    left + 8.5,
                    y,
                    17.,
                    Some(if item.selected { 0x6da3ff } else { MUTED }),
                );
                left += 26.;
            }
            let right = row.x + row.w - if item.selected { 35. } else { 11. };
            c.text(
                r(left, row.y, right - left, LINE),
                &item.caption,
                13.,
                if item.selected { 600 } else { 500 },
                INK,
            );
            if item.selected {
                c.icon("check", row.x + row.w - 18., y, 16., Some(0x6da3ff))
            }
        }
        if !self.content.footer.is_empty() {
            c.text(
                r(
                    b.x + 14.,
                    self.row(self.content.rows.len()).y,
                    b.w - 28.,
                    20.,
                ),
                &self.content.footer,
                13.,
                400,
                MUTED,
            )
        }
        c.pop();
        if layered {
            c.end_popup()
        }
    }
}
pub(super) struct Panel {
    hwnd: HWND,
    source: Lease,
    tool: Tool,
    position: POINT,
    scale: f32,
    frame: Canvas,
    body: Body,
    opening: Option<Instant>,
    notice: Option<&'static str>,
}

impl Panel {
    fn live(&self, state: &session::State) -> bool {
        Lease::read(state) == Some(self.source)
            && self
                .body
                .content
                .audio
                .is_none_or(|v| volume::Source::read(state) == Some(v))
    }
    unsafe fn draw(&mut self, now: Instant) -> bool {
        let progress = if let Some(start) = self.opening {
            let spent = now.saturating_duration_since(start);
            if spent >= Duration::from_millis(130) {
                self.opening = None;
                1.
            } else {
                mori_workspace::motion::mori_workspace_ease_v1(0, spent.as_secs_f64() / 0.13) as f32
            }
        } else {
            1.
        };
        let c = &mut self.frame;
        c.target.BeginDraw();
        c.target.Clear(None);
        if let Some(text) = self.notice {
            let b = self.body.rect();
            c.shadow(b, 18., 0x000000, 0.42, 14, 4.);
            c.round_a(b, 18., 0x14151c, 0.88);
            c.rim(b, 18., 0xffffff, 0.14);
            c.label(b.inset(6.), text, 13., 500, 0xf0f1f6, true, 2);
        } else {
            self.body.paint(c, progress.max(0.01))
        }
        if !c.finish() {
            return false;
        }
        let (cx, cy) = c.size();
        let mix = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        UpdateLayeredWindow(
            self.hwnd,
            null_mut(),
            &self.position,
            &SIZE { cx, cy },
            c.dc(),
            &zeroed(),
            0,
            &mix,
            ULW_ALPHA,
        ) != 0
    }
}
impl Window {
    pub(super) fn captures_keys(&self) -> bool {
        self.panel
            .borrow()
            .as_ref()
            .is_some_and(|p| p.notice.is_none())
    }
    pub(super) unsafe fn redraw_panel(&self) {
        let now = Instant::now();
        let mut data = self.panel.borrow_mut();
        let Some(p) = data.as_mut() else { return };
        let ok = p.draw(now);
        if ok && p.opening.is_some() {
            self.chrome_clock.borrow_mut().schedule(self.hwnd, now)
        }
        drop(data);
        if !ok {
            self.close_panel();
        }
    }
    pub(super) unsafe fn close_panel(&self) {
        let panel = self.panel.take();
        if let Some(p) = panel {
            KillTimer(self.hwnd, NOTICE);
            self.volume_remainder.set(0);
            self.hint(None);
            SetWindowLongPtrW(p.hwnd, GWLP_USERDATA, 0);
            if GetCapture() == p.hwnd {
                ReleaseCapture();
            }
            DestroyWindow(p.hwnd);
            InvalidateRect(self.hwnd, null(), 0);
        }
    }
    pub(super) unsafe fn toast(&self, text: &'static str) {
        self.install(Tool::Status, Some(text));
    }
    pub(super) unsafe fn show_panel(&self, tool: Tool) {
        self.install(tool, None);
    }
    unsafe fn install(&self, tool: Tool, notice: Option<&'static str>) {
        self.close_panel();
        if !self.session.alive() || GetForegroundWindow() != self.hwnd || GetFocus() != self.hwnd {
            return;
        }
        self.reset_gestures();
        self.hint(None);
        self.ime.take();
        self.lead.take();
        self.start.take();
        let look = self.controls();
        let (_, rail) = self.layout_for(look);
        let (lease, content) = {
            let mut state = self.session.state.lock().unwrap();
            state.cancel_pointer();
            let Some(lease) = Lease::read(&state) else {
                return;
            };
            let Some(data) = Content::build(tool, &state, look, &rail) else {
                return;
            };
            (lease, data)
        };
        let scale = self.scale() as f32;
        let bounds = self.area.get();
        let w = (bounds.right - bounds.left) as f32 / scale;
        let h = (bounds.bottom - bounds.top) as f32 / scale;
        if w < 135. || h < 131. {
            return;
        }
        let mut body = Body::new(content, w, h);
        let mut position = POINT {
            x: bounds.right - ((body.width + EDGE * 2.) * scale).round() as i32,
            y: bounds.top + ((h - body.height - EDGE * 2.) * scale / 2.).round() as i32,
        };
        if let Some(label) = notice {
            let desired = (label.chars().count() as f32 * 13. + 30.).min(320.);
            body.width = desired.min(w - 28.);
            body.height = if desired > body.width { 54. } else { 36. };
            position.x = bounds.left + ((w - body.width - EDGE * 2.) * scale / 2.).round() as i32;
            position.y = bounds.bottom - ((body.height + 16. + EDGE) * scale).round() as i32;
        }
        if ClientToScreen(self.hwnd, &mut position) == 0 {
            return;
        }
        let width = ((body.width + EDGE * 2.) * scale).round() as i32;
        let height = ((body.height + EDGE * 2.) * scale).round() as i32;
        let Ok(frame) = Canvas::new(width, height, scale, &crate::data::fonts()) else {
            return;
        };
        let class = wide("Mori.Native.MirrorPanel");
        let module = GetModuleHandleW(null());
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            hInstance: module,
            lpfnWndProc: Some(events),
            lpszClassName: class.as_ptr(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            ..zeroed()
        };
        if RegisterClassExW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return;
        }
        let flags = WS_EX_TOOLWINDOW
            | WS_EX_LAYERED
            | WS_EX_NOACTIVATE
            | if notice.is_some() {
                WS_EX_TRANSPARENT
            } else {
                0
            };
        let window = CreateWindowExW(
            flags,
            class.as_ptr(),
            wide(notice.unwrap_or(body.content.title)).as_ptr(),
            WS_POPUP,
            position.x,
            position.y,
            width,
            height,
            self.hwnd,
            null_mut(),
            module,
            null(),
        );
        if window.is_null() {
            return;
        }
        SetWindowLongPtrW(window, GWLP_USERDATA, self as *const Window as isize);
        if GetWindowLongPtrW(window, GWLP_USERDATA) == 0 {
            DestroyWindow(window);
            return;
        }
        let opening = (notice.is_none() && self.feedback.borrow().motion).then(Instant::now);
        self.panel.replace(Some(Panel {
            hwnd: window,
            source: lease,
            tool,
            position,
            scale,
            frame,
            body,
            opening,
            notice,
        }));
        self.redraw_panel();
        if !self
            .panel
            .borrow()
            .as_ref()
            .is_some_and(|p| p.hwnd == window)
        {
            return;
        }
        ShowWindow(window, SW_SHOWNOACTIVATE);
        if notice.is_some() && SetTimer(self.hwnd, NOTICE, 2600, None) == 0 {
            self.close_panel()
        }
    }
    unsafe fn choose_panel(&self, action: Action) {
        let Some((lease, audio, value)) = self
            .panel
            .borrow()
            .as_ref()
            .map(|p| (p.source, p.body.content.audio, p.body.value))
        else {
            return;
        };
        self.close_panel();
        if !self.session.alive() || GetForegroundWindow() != self.hwnd || GetFocus() != self.hwnd {
            return;
        }
        let mut state = self.session.state.lock().unwrap();
        if Lease::read(&state) != Some(lease) {
            return;
        }
        match action {
            Action::Close => {}
            Action::Mode(mode)
                if mode != state.format.mode
                    && state.suspended == 0
                    && !state.paused
                    && state.displayed > 0 =>
            {
                state.quality(mode)
            }
            Action::Mode(_) => {}
            Action::Slide => {
                if let Some(source) = audio {
                    if source.volume != value && source.apply(&mut state, value) {
                        self.last_volume
                            .set(if value > 0 { value } else { source.volume });
                    }
                }
            }
            Action::Tool(Tool::Recent) => state.navigate("recent"),
            Action::Tool(t) => {
                drop(state);
                self.execute(t);
            }
        }
    }
    pub(super) unsafe fn panel_input(&self, msg: u32, wp: usize, lp: isize) -> bool {
        let Some((tool, notification)) = self
            .panel
            .borrow()
            .as_ref()
            .map(|p| (p.tool, p.notice.is_some()))
        else {
            return false;
        };
        match msg {
            WM_TIMER if wp == NOTICE => {
                if notification {
                    self.close_panel()
                }
                return true;
            }
            WM_MOVE | WM_SIZE | WM_DPICHANGED | WM_KILLFOCUS | WM_CANCELMODE | WM_CLOSE
            | WM_DESTROY => {
                self.close_panel();
                return false;
            }
            WM_ACTIVATE if wp & 0xffff == WA_INACTIVE as usize => {
                self.close_panel();
                return false;
            }
            session::FRAME => {
                let mut redraw = false;
                let stale = {
                    let state = self.session.state.lock().unwrap();
                    let mut panel = self.panel.borrow_mut();
                    if let Some(p) = panel.as_mut() {
                        if tool == Tool::Volume && p.body.content.message != volume::message(&state)
                        {
                            p.body.content.message = volume::message(&state);
                            redraw = true;
                        }
                        !p.live(&state)
                    } else {
                        true
                    }
                };
                if stale {
                    self.close_panel()
                } else if redraw {
                    self.redraw_panel()
                }
                return false;
            }
            _ if notification => return false,
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
            | WM_LBUTTONDBLCLK => {
                let next = self.hot(lp as i16 as i32, (lp >> 16) as i16 as i32);
                self.close_panel();
                // A click outside dismisses the panel. Only a distinct tool
                // may also receive it. Never pass it into the phone image.
                return msg != WM_LBUTTONDOWN || next.is_none() || next == Some(tool);
            }
            WM_KEYDOWN => {
                let mut action = None;
                {
                    let mut data = self.panel.borrow_mut();
                    let Some(p) = data.as_mut() else { return true };
                    let key = wp as u16;
                    match key {
                        VK_ESCAPE => action = Some(Action::Close),
                        VK_RETURN | VK_SPACE => {
                            action = if tool == Tool::Volume {
                                Some(Action::Slide)
                            } else {
                                p.body.hot
                            }
                        }
                        VK_DOWN | VK_UP | VK_LEFT | VK_RIGHT | VK_TAB | VK_HOME | VK_END => {
                            if tool == Tool::Volume {
                                p.body.value = match key {
                                    VK_UP | VK_RIGHT => (p.body.value + 5).min(100),
                                    VK_LEFT | VK_DOWN => p.body.value.saturating_sub(5),
                                    VK_HOME => 0,
                                    VK_END => 100,
                                    _ => p.body.value,
                                }
                            } else {
                                let back = matches!(key, VK_UP | VK_LEFT)
                                    || key == VK_TAB && GetKeyState(VK_SHIFT as i32) < 0;
                                p.body.focus(if back { -1 } else { 1 })
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(a) = action {
                    self.choose_panel(a)
                } else {
                    self.redraw_panel()
                }
                return true;
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                self.scroll_panel(msg, wp, lp);
                return true;
            }
            WM_MOUSEMOVE
            | WM_LBUTTONUP
            | WM_RBUTTONUP
            | WM_MBUTTONUP
            | WM_XBUTTONUP
            | WM_CHAR
            | WM_IME_COMPOSITION
            | WM_IME_STARTCOMPOSITION => return true,
            WM_SYSKEYDOWN if wp as u16 != VK_F4 => return true,
            _ => {}
        }
        false
    }
    unsafe fn scroll_panel(&self, msg: u32, wp: usize, lp: isize) {
        if !self.session.alive() || GetForegroundWindow() != self.hwnd || GetFocus() != self.hwnd {
            return;
        }
        let delta = (wp >> 16) as i16;
        if delta == 0 {
            return;
        }
        {
            let mut slot = self.panel.borrow_mut();
            let Some(p) = slot
                .as_mut()
                .filter(|p| p.notice.is_none() && p.body.pressed.is_none())
            else {
                return;
            };
            if let Some(source) = p.body.content.audio {
                // Pointer messages can be routed through the focused owner.
                // Wheel input over the phone or another app must not alter sound.
                let x = ((lp as i16 as i32) - p.position.x) as f32 / p.scale;
                let y = (((lp >> 16) as i16 as i32) - p.position.y) as f32 / p.scale;
                if msg != WM_MOUSEWHEEL || !p.body.rect().contains(x, y) {
                    return;
                }
                let mut s = self.session.state.lock().unwrap();
                if !p.live(&s)
                    || !source.wheel(&mut s, delta, &self.volume_remainder, &self.last_volume)
                {
                    return;
                }
                p.body.value = s.volume;
                p.body.content.audio = volume::Source::read(&s);
                p.body.content.message = volume::message(&s);
                InvalidateRect(self.hwnd, null(), 0);
            } else {
                let old = p.body.offset;
                p.body.scroll(-f32::from(delta) * 38. / 120.);
                if old == p.body.offset {
                    return;
                }
                p.body.hot = None;
            }
        }
        self.redraw_panel()
    }
}

unsafe extern "system" fn events(w: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    let raw = GetWindowLongPtrW(w, GWLP_USERDATA) as *const Window;
    if raw.is_null() {
        return DefWindowProcW(w, msg, wp, lp);
    }
    let owner = &*raw;
    match msg {
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut ps = zeroed();
            BeginPaint(w, &mut ps);
            EndPaint(w, &ps);
        }
        WM_MOUSEWHEEL => owner.scroll_panel(msg, wp, lp),
        windows_sys::Win32::UI::Controls::WM_MOUSELEAVE => {
            owner.hint(None);
            if let Some(panel) = owner.panel.borrow_mut().as_mut() {
                panel.body.hot = None
            }
            owner.redraw_panel()
        }
        WM_LBUTTONDOWN | WM_MOUSEMOVE | WM_LBUTTONUP => {
            if !owner.session.alive()
                || GetForegroundWindow() != owner.hwnd
                || GetFocus() != owner.hwnd
            {
                owner.close_panel();
                return 0;
            }
            let (action, changed, down) = {
                let mut slot = owner.panel.borrow_mut();
                let Some(panel) = slot.as_mut().filter(|p| p.hwnd == w && p.notice.is_none())
                else {
                    return 0;
                };
                let x = lp as i16 as f32 / panel.scale;
                let y = (lp >> 16) as i16 as f32 / panel.scale;
                let body = &mut panel.body;
                let hit = body.hit(x, y);
                let mut changed = body.hot != hit || msg != WM_MOUSEMOVE;
                body.hot = hit;
                if msg == WM_LBUTTONDOWN {
                    body.pressed = hit
                }
                if body.pressed == Some(Action::Slide) {
                    let next = volume::from_x(x - EDGE, body.width);
                    changed |= next != body.value;
                    body.value = next;
                }
                let selected = if msg == WM_LBUTTONUP {
                    body.pressed
                        .take()
                        .filter(|v| *v == Action::Slide || Some(*v) == hit)
                } else {
                    None
                };
                (selected, changed, body.pressed.is_some())
            };
            if msg == WM_MOUSEMOVE && changed {
                let hint = owner
                    .panel
                    .borrow()
                    .as_ref()
                    .and_then(|p| match p.body.hot {
                        Some(Action::Close) => Some("关闭面板"),
                        _ => None,
                    });
                owner.hint.show(hint.unwrap_or_default().to_string());
            }
            if msg == WM_MOUSEMOVE {
                let mut t = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: w,
                    dwHoverTime: 0,
                };
                TrackMouseEvent(&mut t);
            }
            if msg == WM_LBUTTONDOWN && down {
                SetCapture(w);
            }
            if msg == WM_LBUTTONUP && GetCapture() == w {
                ReleaseCapture();
            }
            if let Some(choice) = action {
                owner.choose_panel(choice)
            } else if changed {
                owner.redraw_panel()
            }
        }
        WM_CAPTURECHANGED => {
            let cancelled = owner
                .panel
                .borrow()
                .as_ref()
                .is_some_and(|p| p.hwnd == w && p.body.pressed.is_some());
            if cancelled {
                owner.close_panel()
            }
        }
        WM_CANCELMODE | WM_CLOSE => owner.close_panel(),
        WM_NCDESTROY => {
            SetWindowLongPtrW(w, GWLP_USERDATA, 0);
            if owner.panel.borrow().as_ref().is_some_and(|p| p.hwnd == w) {
                owner.panel.take();
            }
            return DefWindowProcW(w, msg, wp, lp);
        }
        _ => return DefWindowProcW(w, msg, wp, lp),
    }
    0
}
