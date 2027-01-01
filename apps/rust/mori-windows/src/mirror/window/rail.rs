//! The frame and input use the same physical slots. Separators, padding
//! and the drag handle never expand into the adjacent phone buttons.
use super::*;
use crate::graphics::{blend, R};
use std::time::Duration;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(super) struct State {
    pub live: bool,
    pub controls: bool,
    pub audio: bool,
    pub muted: bool,
    pub permission: bool,
    pub paused: bool,
    pub suspended: u8,
    pub full: bool,
    pub pinned: bool,
}
impl State {
    pub fn read(s: &session::State, ready: bool, full: bool, pinned: bool) -> Self {
        let live = ready
            && !s.paused
            && s.waiting == 0
            && s.suspended == 0
            && s.displayed > 0
            && s.displayed == s.format.generation;
        Self {
            live,
            controls: live && s.allowed,
            audio: live && s.format.audio,
            muted: !s.audio || s.volume == 0,
            permission: s.sound_status == "permission",
            paused: s.paused,
            suspended: s.suspended,
            full,
            pinned,
        }
    }
    pub fn status(self) -> &'static str {
        if self.suspended == 2 {
            "共享授权已结束"
        } else if self.suspended != 0 {
            "手机已息屏或锁定"
        } else if self.paused {
            "画面和声音已暂停"
        } else if !self.live {
            "正在准备手机画面"
        } else if self.controls {
            "键鼠控制已开启"
        } else {
            "仅共享画面"
        }
    }
    pub fn help(self) -> &'static str {
        if self.suspended == 2 {
            "请在手机投屏通知中重新确认"
        } else if self.suspended != 0 {
            "解锁手机后自动恢复画面"
        } else if self.paused {
            "点击画面中央继续投屏。"
        } else if !self.live {
            "请保持手机连接。"
        } else if self.controls {
            "点击手机输入框即可打字。鼠标右键返回，中键回到主屏幕。"
        } else {
            "如需使用电脑键鼠，在手机上开启「允许电脑控制」和 Mori 无障碍服务。"
        }
    }
    pub fn marked(self, t: Tool) -> bool {
        match t {
            Tool::Full => self.full,
            Tool::Audio => self.audio && !self.muted && !self.permission,
            Tool::Pin => self.pinned,
            _ => false,
        }
    }
    pub fn glyph(self, t: Tool) -> &'static str {
        use Tool::*;
        match t {
            Stop => "close",
            Move => "material:drag_handle_rounded",
            Status if self.controls => "material:mouse_outlined",
            Status => "material:visibility_outlined",
            Back => "material:arrow_back_rounded",
            Home => "material:home_outlined",
            Recent => "material:crop_square_rounded",
            Audio if self.muted || self.permission => "material:volume_off_outlined",
            Audio => "material:volume_up_rounded",
            Volume => "material:tune_rounded",
            Quality => "material:high_quality_outlined",
            Full if self.full => "material:fullscreen_exit",
            Full => "material:fullscreen",
            Pin if self.pinned => "material:push_pin_rounded",
            Pin => "material:push_pin_outlined",
            Minimize => "material:remove_rounded",
            More => "material:more_horiz_rounded",
            Pause if self.paused => "material:play_arrow_rounded",
            Pause => "material:pause_rounded",
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Slot {
    tool: Option<Tool>,
    top: f32,
    height: f32,
}
#[derive(Clone, Copy, Default)]
pub(super) struct Rail {
    items: [Slot; 14],
    count: usize,
    pub height: f32,
    pub offset: f32,
    pub overflow: f32,
}
impl Rail {
    pub fn new(space: f32, s: State, scroll: f32) -> Self {
        use Tool::*;
        let compact = space < 564.;
        let mut rail = Self::default();
        let mut next = 6.;
        let mut add = |tool, height| {
            rail.items[rail.count] = Slot {
                tool,
                top: next,
                height,
            };
            rail.count += 1;
            next += height;
        };
        add(Some(Stop), 44.);
        if !s.full {
            add(Some(Move), if compact { 16. } else { 28. })
        }
        if !compact && s.live {
            add(Some(Status), 44.)
        }
        if s.controls {
            if !compact {
                add(None, 11.)
            }
            add(Some(Back), 44.);
            add(Some(Home), 44.);
            if space >= 432. {
                add(Some(Recent), 44.)
            }
        }
        if !compact {
            add(None, 11.)
        }
        if s.audio && (!s.controls || space >= 388.) {
            add(Some(Audio), 44.);
            if !s.permission {
                add(Some(Volume), 44.)
            }
        }
        if s.live {
            add(Some(Quality), 44.)
        }
        add(Some(Full), 44.);
        if compact {
            add(Some(More), 44.)
        } else {
            add(Some(Pin), 44.);
            add(Some(Minimize), 44.)
        }
        rail.height = (next + 6.).min(space).min(580.);
        rail.overflow = (next + 6. - rail.height).max(0.);
        rail.offset = scroll.clamp(0., rail.overflow);
        rail
    }
    #[cfg(test)]
    pub(super) fn slots(&self) -> impl Iterator<Item = (Tool, f32, f32)> + '_ {
        self.items[..self.count]
            .iter()
            .filter_map(move |slot| slot.tool.map(|t| (t, slot.top - self.offset, slot.height)))
    }
    pub fn contains(&self, t: Tool) -> bool {
        self.items[..self.count].iter().any(|v| v.tool == Some(t))
    }
    pub fn hit(&self, x: f32, y: f32) -> Option<Tool> {
        if !(4.0..48.0).contains(&x) || !(0.0..self.height).contains(&y) {
            return None;
        }
        self.items[..self.count]
            .iter()
            .find(|v| (v.top..v.top + v.height).contains(&(y + self.offset)))
            .and_then(|v| v.tool)
    }
    pub fn draw(
        &self,
        c: &mut Canvas,
        b: R,
        s: State,
        pointer: &mut Feedback,
        now: Instant,
    ) -> bool {
        c.gradient_round(b, 14., 0x171820, 0x14151c, 0x111218, 0.5);
        c.rim(b, 14., 0xffffff, 0.10);
        c.clip(b.inset(1.));
        let mut moving = false;
        let dpi = c.target_scale();
        // The HWND region uses whole pixels. Artwork within it follows the
        // original logical ten-DIP gap and subpixel glyph origin.
        let center_shift = (10. * dpi - (10. * dpi).round() + 0.18) / dpi;
        for v in &self.items[..self.count] {
            let x = b.x + b.w * 0.5;
            let y = b.y + v.top + v.height * 0.5 - self.offset;
            let Some(t) = v.tool else {
                c.round_a(r(x - 11., y - 0.5, 22., 1.), 0.5, 0xffffff, 0.10);
                continue;
            };
            if t == Tool::Move {
                c.mirror_mark(
                    s.glyph(t),
                    x + center_shift,
                    y,
                    if v.height < 20. { 16. } else { 20. },
                    1.,
                    0x97979b,
                );
                continue;
            }
            let active = s.marked(t);
            let (over, press, ticking) = pointer.levels(t, now);
            moving |= ticking;
            let scale = 1. - 0.09 * press;
            let edge = 36. * scale;
            let area = r(x - edge * 0.5, y - edge * 0.5, edge, edge);
            let danger = t == Tool::Stop;
            let bg = if danger {
                0xffb4ab
            } else if active {
                0x4b8bff
            } else {
                0xffffff
            };
            let alpha = if danger {
                0.20 * over + 0.10 * press
            } else if active {
                0.20
            } else {
                0.09 * over + 0.05 * press
            };
            if alpha > 0. {
                c.round_a(area, 10. * scale, bg, alpha)
            }
            if active {
                c.rim(area, 10. * scale, 0x4b8bff, 0.42)
            }
            let ink = if danger {
                blend(0xe6e7ee, 0xffb4ab, over)
            } else if t == Tool::Status {
                if s.controls {
                    0x60dfb3
                } else {
                    0x9fbcdf
                }
            } else if active {
                0x6aa0ff
            } else {
                0xe6e7ee
            };
            c.mirror_mark(s.glyph(t), x + center_shift, y, 18.5, scale, ink);
        }
        c.pop();
        moving
    }
}

#[derive(Clone, Copy, Default)]
struct Tint {
    from: f32,
    to: f32,
    since: Option<Instant>,
}
impl Tint {
    fn sample(&mut self, target: bool, now: Instant, motion: bool) -> (f32, bool) {
        let goal = if target { 1. } else { 0. };
        if !motion {
            self.since = None;
            self.to = goal;
            return (goal, false);
        }
        let mut value = self.to;
        if let Some(t) = self.since {
            let elapsed = now.saturating_duration_since(t);
            if elapsed >= Duration::from_millis(140) {
                self.since = None
            } else {
                let p =
                    mori_workspace::motion::mori_workspace_ease_v1(0, elapsed.as_secs_f64() / 0.14)
                        as f32;
                value = self.from + (self.to - self.from) * p;
            }
        }
        if self.to != goal {
            self.from = value;
            self.to = goal;
            self.since = (value != goal).then_some(now)
        }
        (value, self.since.is_some())
    }
}
#[derive(Default)]
pub(super) struct Feedback {
    pub over: Option<Tool>,
    pub pressed: Option<Tool>,
    pub motion: bool,
    hover: [Tint; 14],
    down: [Tint; 14],
}
impl Feedback {
    pub fn new(motion: bool) -> Self {
        Self {
            motion,
            ..Default::default()
        }
    }
    fn levels(&mut self, t: Tool, now: Instant) -> (f32, f32, bool) {
        let hit = self.over == Some(t);
        let (over, a) = self.hover[t as usize].sample(hit, now, self.motion);
        let (press, b) =
            self.down[t as usize].sample(hit && self.pressed == Some(t), now, self.motion);
        (over, press, a || b)
    }
}

pub(super) fn resume_target(body: R, s: State) -> Option<R> {
    if !s.paused || s.suspended != 0 || s.live || body.w < 92. || body.h < 50. {
        return None;
    }
    let (x, y) = body.mid();
    let w = (body.w - 16.).min(138.);
    let h = if body.h >= 145. { 42. } else { 36. };
    let offset = if body.h >= 105. { 19. } else { 0. };
    Some(r(x - w * 0.5, y + offset - h * 0.5, w, h))
}

pub(super) fn empty(c: &mut Canvas, body: R, s: State, hover: bool, down: bool) {
    let small = body.h < 160. || body.w < 175.;
    let (x, y) = body.mid();
    let edge = if small {
        34.
    } else if s.suspended > 0 {
        48.
    } else {
        56.
    };
    let gap = if small {
        6.
    } else if s.suspended > 0 {
        14.
    } else {
        16.
    };
    let top = y - (edge + gap + 54.) / 2.;
    c.gradient_round(
        body,
        22.,
        0x0c0d11,
        if s.suspended == 0 { 0x1a1c26 } else { 0x14151c },
        0x08090c,
        0.42,
    );
    if let Some(button) = resume_target(body, s) {
        if body.h >= 105. {
            c.center(
                r(body.x, button.y - 37., body.w, 26.),
                if body.w < 164. {
                    "投屏已暂停"
                } else {
                    s.status()
                },
                if small { 13. } else { 15. },
                500,
                0xd3d8e4,
            );
        }
        let blue = if down && hover {
            0x285aca
        } else if hover {
            0x427cf2
        } else {
            0x326be0
        };
        c.round(button, 12., blue);
        c.rim(button, 12., 0xffffff, 0.16);
        if button.w >= 108. {
            c.icon(
                "material:play_arrow_rounded",
                x - 32.,
                button.mid().1,
                20.,
                Some(0xffffff),
            );
            c.center(
                r(x - 21., button.y, 66., button.h),
                "继续投屏",
                14.,
                600,
                0xffffff,
            );
        } else {
            c.center(button, "继续投屏", 13., 600, 0xffffff);
        }
        return;
    }
    let ring = r(x - edge / 2., top, edge, edge);
    let mark = match (s.suspended, s.paused) {
        (2, _) => "material:verified_user_outlined",
        (1, _) => "material:bedtime_outlined",
        (_, true) => "material:pause_rounded",
        _ => "material:cast_rounded",
    };
    let standby = s.suspended > 0 || s.paused;
    let accent = if standby { 0xffffff } else { 0x4b8bff };
    c.round_a(ring, edge / 2., accent, if standby { 0.06 } else { 0.14 });
    c.rim(ring, edge / 2., accent, if standby { 0.12 } else { 0.32 });
    c.icon(
        mark,
        x,
        top + edge / 2.,
        edge * 0.46,
        Some(if standby { 0xbdbdc3 } else { 0x6aa0ff }),
    );
    let text = top + edge + gap;
    c.center(
        r(body.x + 5., text, body.w - 10., 22.),
        s.status(),
        if small {
            13.
        } else if standby {
            14.5
        } else {
            15.5
        },
        600,
        0xededf2,
    );
    c.label(
        r(body.x + 8., text + 25., body.w - 16., 36.),
        s.help(),
        if small { 11. } else { 13. },
        400,
        0x9e9ea8,
        true,
        2,
    );
}
