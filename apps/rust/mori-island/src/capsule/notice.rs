//! Private notices. A masked one-time code never reaches this renderer.
//! Only a deliberate hover passes the grouped digits for that frame.
pub mod reminder;
use super::hit::Target;
use crate::panel_draw::*;

pub(super) const EYE_GAP: i32 = 9;
pub(super) const INSET: i32 = 15;

pub(super) struct TaskActions {
    title_end: f32,
    primary: Option<f32>,
    snooze: f32,
    end: f32,
}
impl TaskActions {
    const PRIMARY_WIDTH: f32 = 42.;
    const SNOOZE_WIDTH: f32 = 68.;
    pub(super) fn new(end: f32, checklist: bool) -> Self {
        let snooze = end - Self::SNOOZE_WIDTH;
        let primary = (!checklist).then_some(snooze - 5. - Self::PRIMARY_WIDTH);
        Self {
            title_end: primary.unwrap_or(snooze) - 9.,
            primary,
            snooze,
            end,
        }
    }
    pub(super) fn hit(&self, x: f32) -> Target {
        if x >= self.snooze && x < self.end {
            return Target::NoticeTodoSnooze;
        }
        if self
            .primary
            .is_some_and(|start| x >= start && x < start + Self::PRIMARY_WIDTH)
        {
            return Target::NoticeTodoPrimary;
        }
        if x >= 5. && x < self.title_end {
            return Target::NoticeTodoOpen;
        }
        Target::None
    }
}

#[repr(C)]
#[derive(Default)]
pub(super) struct Notice {
    sender: Text,
    body: Text,
    receipt: Text,
    sender_width: f32,
    content_width: f32,
    digits: u32,
    code: bool,
    todo: bool,
    revealed: bool,
    copy_failed: bool,
    copying: bool,
    copied: bool,
    content_hot: bool,
    pending: bool,
    checklist: bool,
    open_hot: bool,
    complete_hot: bool,
    snooze_hot: bool,
    failed: bool,
}
const _: () =
    assert!(std::mem::size_of::<Notice>() == 80 && std::mem::offset_of!(Notice, code) == 60);

impl Notice {
    pub(super) fn draw(&self, g: &Graphics, area: R, opacity: f32) -> Option<()> {
        if opacity <= 0. {
            return Some(());
        }
        let a = (opacity * 255.).round() as u8;
        let end = area.end() - area.h - EYE_GAP as f32;
        let inset = area.x + INSET as f32;
        let available = end - inset;
        if self.code && available > 0. {
            return g.clipped(r(inset, 0., available + 1., area.h), |g| {
                let field = self.content_width.min(available);
                self.code(g, r(end - field, 0., field, area.h), a)
            });
        }
        if self.todo && available > 0. {
            return self.task(g, r(inset, 0., available, area.h), a);
        }
        if !self.code && available > 18. {
            let from = self.sender_width.min((available - 67.).max(0.));
            let preview = inset + from + 18.;
            g.text(
                self.sender,
                13.,
                r(inset, 0., from, area.h),
                argb(a, 191, 201, 217),
                NEAR,
            );
            g.disk(
                &Brush::solid(argb(a, 127, 139, 159))?,
                r(preview - 10., area.h * 0.5 - 1., 2., 2.),
            );
            let color = if self.content_hot {
                argb(a, 216, 233, 255)
            } else {
                argb(a, 250, 251, 254)
            };
            g.text(
                self.body,
                16.,
                r(preview, 0., end - preview, area.h),
                color,
                NEAR,
            );
        }
        Some(())
    }
    fn code(&self, g: &Graphics, field: R, a: u8) -> Option<()> {
        let y = field.h * 0.5;
        if self.copied {
            let x = field.x + (field.w - 58.) * 0.5;
            let tint = argb(a, 62, 224, 162);
            let line = Stroke::pen(tint, 1.65)?.soft_caps().joins();
            g.lines(&line, [(x + 1., y), (x + 4.5, y + 3.4), (x + 10., y - 3.)]);
            g.text("已复制", 14., r(x + 16., 0., 44., field.h), tint, NEAR);
        } else if self.copying || self.copy_failed {
            let (label, color) = if self.copying {
                ("复制中", argb(a, 223, 231, 244))
            } else {
                ("点击重试", argb(a, 248, 113, 113))
            };
            g.text(label, 14., field, color, CENTER);
        } else if self.revealed && self.content_hot {
            let width = 0.6 * self.digits as f32 + if self.digits >= 6 { 0.34 } else { 0. };
            let size = ((field.w - 2.) / width).min(20.);
            if size > 0. {
                g.number(self.body, size, field, argb(a, 226, 239, 255), CENTER);
            }
        } else {
            let x = field.x + field.w * 0.5 - 31.;
            let line = Stroke::pen(argb(a, 126, 184, 255), 1.5)?.joins().caps();
            g.outline(&line, r(x + 4., y - 3.3, 9., 10.5), 1.8)?;
            g.lines(
                &line,
                [(x + 0.3, y + 3.3), (x + 0.3, y - 6.8), (x + 9., y - 6.8)],
            );
            let color = if self.content_hot {
                argb(a, 197, 225, 255)
            } else {
                argb(a, 239, 244, 251)
            };
            g.strong("验证码", 13.5, r(x + 20., 0., 44., field.h), color, CENTER);
        }
        Some(())
    }
    fn task(&self, g: &Graphics, field: R, a: u8) -> Option<()> {
        if self.receipt.len > 0 {
            g.text(self.receipt, 14., field, argb(a, 107, 228, 174), NEAR);
            return Some(());
        }
        let actions = TaskActions::new(field.end(), self.checklist);
        let title_end = actions.title_end;
        let width = (title_end - field.x).max(0.);
        let arrow = width >= 82. && !self.failed;
        let ink = if self.failed {
            argb(a, 248, 140, 140)
        } else if self.open_hot {
            argb(a, 152, 202, 255)
        } else {
            argb(a, 248, 250, 253)
        };
        let title = r(field.x, 0., width - if arrow { 15. } else { 0. }, field.h);
        if self.failed {
            g.text("操作未完成，请重试", 13., title, ink, NEAR);
        } else {
            g.text(self.body, 13., title, ink, NEAR);
        }
        if arrow {
            let x = title_end - 8.;
            let y = field.h * 0.5;
            let line = Stroke::pen(
                if self.open_hot {
                    ink
                } else {
                    argb(a, 154, 164, 179)
                },
                1.3,
            )?
            .joins()
            .caps();
            g.lines(
                &line,
                [(x - 3., y - 3.), (x + 3., y - 3.), (x + 3., y + 3.)],
            );
            g.line(&line, x - 3., y + 3., x + 3., y - 3.);
        }
        let button = |x: f32, w: f32, text: &str, hot: bool, complete: bool| -> Option<()> {
            let fill = alpha(
                if complete { 0x3ee0a2 } else { 0xffffff },
                (a as f32 * if hot { 0.25 } else { 0.13 }).round() as u8,
            );
            g.pill(&Brush::solid(fill)?, r(x, 5., w, field.h - 10.))?;
            let tint = if self.pending {
                argb(a, 166, 174, 187)
            } else if complete {
                argb(a, 116, 237, 191)
            } else {
                argb(a, 235, 242, 252)
            };
            g.text(text, 12., r(x, 0., w, field.h), tint, CENTER);
            Some(())
        };
        if let Some(x) = actions.primary {
            button(
                x,
                TaskActions::PRIMARY_WIDTH,
                "完成",
                self.complete_hot,
                true,
            )?;
        }
        button(
            actions.snooze,
            TaskActions::SNOOZE_WIDTH,
            "10 分钟后",
            self.snooze_hot,
            false,
        )
    }
}
