//! The live controls and the delivery receipt share the same physical strip.
//! Its layout is also the pointer target map for narrow and partially exposed windows.
use super::{divider, tray};
use crate::{
    interaction::{Button, Strip, BACK, CANCEL, DISCARD, PAUSE, SAVE},
    panel_draw::*,
};

#[repr(C)]
pub(super) struct Recording {
    pub(crate) strip: Strip,
    pub(crate) hot: u32,
    pub(crate) pressed: u32,
    pub(crate) countdown: i32,
    pub(crate) seconds: i32,
    pub(crate) remaining: i32,
    pub(crate) delivery: u32,
    pub(crate) elapsed: f32,
    pub(crate) animated: bool,
    pub(crate) gif: bool,
    pub(crate) finishing: bool,
    pub(crate) paused: bool,
    pub(crate) resume: bool,
    pub(crate) result_hot: bool,
    pub(crate) result_pressed: bool,
}
const _: () = assert!(
    std::mem::size_of::<Recording>() == 84 && std::mem::offset_of!(Recording, elapsed) == 72
);

const COPIED: u32 = 1;
const STORED: u32 = 2;
const PARTIAL: u32 = 3;
const FOLDER: u32 = 4;
const FAILED: u32 = 5;
const LIGHT: u32 = 0xfff4f7fc;
const DIM: u32 = 0xffb7becc;

impl Recording {
    pub(super) fn draw(&self, g: &Graphics, right: f32, h: f32, width: f32) -> Option<()> {
        let face = if self.strip.face { h } else { 0. };
        let end = right - face;
        let left = end - self.strip.zone_dip as f32;
        if self.delivery != 0 {
            return self.receipt(g, left, end, h);
        }
        let preparing = self.countdown > 0;
        let near = !preparing && !self.finishing && !self.paused && self.remaining <= 10;
        let marker = if self.paused {
            0xeba5b0c4
        } else if near {
            0xffffb959
        } else if self.gif {
            0xff3ee0a2
        } else {
            0xfff84f62
        };
        if self.strip.face {
            divider(g, end, h, 36)?;
        }
        if self.finishing {
            g.strong(
                if self.strip.zone_dip < 66 {
                    "…"
                } else {
                    "保存中"
                },
                12.,
                r(left, 0., end - left, h),
                LIGHT,
                CENTER,
            );
        } else if preparing && self.strip.zone_dip >= 66 {
            let hint = if self.strip.zone_dip >= 96 {
                "准备 "
            } else {
                ""
            };
            g.strong(
                format!("{hint}{}s", self.countdown),
                12.,
                r(left + 2., 0., end - left - 35., h),
                LIGHT,
                CENTER,
            );
        } else if self.strip.zone_dip >= 150 {
            self.timer(g, left, end, h, near, marker)?;
        }
        for button in &self.strip.buttons {
            if button.action == 0
                || (button.from_right + button.half_width) as f32 > width - face + 0.5
            {
                continue;
            }
            self.button(g, button, end, h * 0.5)?;
        }
        Some(())
    }
    fn timer(
        &self,
        g: &Graphics,
        left: f32,
        end: f32,
        h: f32,
        near: bool,
        marker: u32,
    ) -> Option<()> {
        let full = self.strip.zone_dip == 188;
        let x = left + if full { 14. } else { 11. };
        let y = h * 0.5;
        if !self.paused && !self.strip.confirm {
            let wave = if self.animated {
                0.5 + 0.5 * (self.elapsed * 5.4).sin()
            } else {
                0.4
            };
            let radius = 4.5 + wave * 2.1;
            let glow = Brush::solid(alpha(marker, (85. - 42. * wave) as u8))?;
            g.disk(&glow, r(x - radius, y - radius, radius * 2., radius * 2.));
        }
        g.disk(&Brush::solid(marker)?, r(x - 3.2, y - 3.2, 6.4, 6.4));
        let label = match self.hot {
            _ if self.strip.confirm => Some("已暂停"),
            PAUSE => Some(if self.paused {
                "继续录制"
            } else {
                "暂停录制"
            }),
            SAVE => Some("结束并保存"),
            CANCEL => Some("放弃录制"),
            _ => None,
        };
        let start = left + if full { 23. } else { 18. };
        if let Some(text) = label.filter(|_| full || self.strip.confirm) {
            let tint = if self.hot == CANCEL {
                0xffff979c
            } else {
                LIGHT
            };
            g.strong(text, 11.5, r(start, 0., end - start - 92., h), tint, CENTER);
            return Some(());
        }
        if full {
            let badge = r(left + 22., y - 8.5, 29., 17.);
            let (caption, bg, tint) = if self.gif {
                ("GIF", 0x283ee0a2, 0xff74f3c1)
            } else {
                ("MP4", 0x2860a5fa, 0xff9dcaff)
            };
            g.pill(&Brush::solid(bg)?, badge)?;
            g.digits(caption, 9., badge, tint, CENTER);
        }
        let x = if full { left + 52. } else { start };
        let bounds = r(x, 0., end - x - 91., h);
        if near {
            g.strong(
                format!("剩 {}s", self.remaining),
                11.,
                bounds,
                marker,
                CENTER,
            );
        } else {
            let seconds = self.seconds.max(0);
            g.digits(
                format!("{:02}:{:02}", seconds / 60, seconds % 60),
                12.,
                bounds,
                if self.paused { DIM } else { LIGHT },
                CENTER,
            );
        }
        Some(())
    }
    fn button(&self, g: &Graphics, b: &Button, end: f32, y: f32) -> Option<()> {
        let x = end - b.from_right as f32;
        let hot = b.action == self.hot;
        if matches!(b.action, BACK | DISCARD) {
            let discard = b.action == DISCARD;
            let bg = if discard {
                argb(if hot { 96 } else { 54 }, 250, 76, 91)
            } else {
                alpha(0xffffff, if hot { 58 } else { 28 })
            };
            let width = if b.half_width < 20 { 28. } else { 41. };
            let area = r(x - width * 0.5, y - 11., width, 22.);
            g.pill(&Brush::solid(bg)?, area)?;
            let text = if discard {
                "放弃"
            } else if self.resume {
                "继续"
            } else {
                "返回"
            };
            g.strong(
                text,
                if width < 34. { 10.5 } else { 11.5 },
                area,
                if discard { 0xffffa0a3 } else { LIGHT },
                CENTER,
            );
            return Some(());
        }
        let radius = if self.pressed == b.action { 10.5 } else { 11.5 };
        let bg = match b.action {
            SAVE if self.gif => {
                if hot {
                    0xff66f3bf
                } else {
                    0xff36da9b
                }
            }
            SAVE => {
                if hot {
                    0xffff6774
                } else {
                    0xffe33b4d
                }
            }
            CANCEL if hot => 0x46f8616f,
            _ => alpha(0xffffff, if hot { 54 } else { 24 }),
        };
        g.disk(
            &Brush::solid(bg)?,
            r(x - radius, y - radius, radius * 2., radius * 2.),
        );
        match b.action {
            SAVE => g.round(
                &Brush::solid(if self.gif { 0xff043027 } else { 0xffffffff })?,
                r(x - 3.7, y - 3.7, 7.4, 7.4),
                1.6,
            )?,
            CANCEL => {
                let pen = Stroke::pen(if hot { 0xffffc8c9 } else { DIM }, 1.55)?.caps();
                g.line(&pen, x - 3.1, y - 3.1, x + 3.1, y + 3.1);
                g.line(&pen, x + 3.1, y - 3.1, x - 3.1, y + 3.1);
            }
            _ => {
                let ink = Brush::solid(LIGHT)?;
                if self.paused {
                    g.polygon(&ink, [(x - 2.6, y - 4.), (x + 4.2, y), (x - 2.6, y + 4.)]);
                } else {
                    g.fill(&ink, r(x - 3.4, y - 4., 2.3, 8.));
                    g.fill(&ink, r(x + 1.1, y - 4., 2.3, 8.));
                }
            }
        }
        Some(())
    }
    fn receipt(&self, g: &Graphics, left: f32, end: f32, h: f32) -> Option<()> {
        let hot = self.result_hot;
        let success = matches!(self.delivery, COPIED | STORED);
        let accent = if success {
            0xff53e4b2
        } else if self.delivery == FAILED {
            0xffff7e89
        } else {
            0xffffc065
        };
        let x = left + 18.;
        let y = h * 0.5;
        if hot {
            let bg = alpha(accent, if self.result_pressed { 48 } else { 30 });
            g.pill(
                &Brush::solid(bg)?,
                r(left + 3., 3., end - left - 6., h - 6.),
            )?;
        }
        g.disk(
            &Brush::solid(alpha(accent, 34))?,
            r(x - 10., y - 10., 20., 20.),
        );
        let pen = Stroke::pen(accent, 1.75)?.caps().joins();
        if success {
            g.lines(&pen, [(x - 4.2, y), (x - 1.1, y + 3.), (x + 4.3, y - 3.)]);
        } else {
            g.line(&pen, x, y - 4.5, x, y + 0.5);
            g.disk(&Brush::solid(accent)?, r(x - 1.1, y + 2.6, 2.2, 2.2));
        }
        if self.strip.zone_dip > 36 {
            let label = match self.delivery {
                FAILED => {
                    if hot {
                        "重新录制"
                    } else {
                        "录制失败"
                    }
                }
                FOLDER => {
                    if hot {
                        "打开文件夹"
                    } else {
                        "已存入文件夹"
                    }
                }
                _ if hot => "打开收纳盒",
                PARTIAL => "仅保存片段",
                STORED => {
                    if self.gif {
                        "已收纳 GIF"
                    } else {
                        "已收纳 MP4"
                    }
                }
                _ => {
                    if self.gif {
                        "已复制 GIF"
                    } else {
                        "已复制 MP4"
                    }
                }
            };
            g.strong(
                label,
                12.,
                r(left + 32., 0., 78., h),
                if hot { accent } else { 0xfff1f5fb },
                NEAR,
            );
            if matches!(self.delivery, FAILED | FOLDER) {
                g.lines(
                    &pen,
                    [(end - 21., y - 4.), (end - 17., y), (end - 21., y + 4.)],
                );
            } else {
                tray(
                    g,
                    end - 18.,
                    y,
                    if hot { accent } else { 0xf5ced7e1 },
                    false,
                )?;
            }
        }
        if self.strip.face {
            divider(g, end, h, 40)?;
        }
        Some(())
    }
}
