//! Compact media strip: playback, progress, peak meter and the volume HUD.
use super::Layer;
use crate::{
    motion::smooth,
    panel_draw::*,
    player::{meter, transport},
};
use std::ffi::c_void;

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Media {
    pub(crate) title: Text,
    pub(crate) heights: [f32; 8],
    pub(crate) levels: [f32; 3],
    pub(crate) volume: f32,
    pub(crate) progress: i32,
    pub(crate) wide: i32,
    pub(crate) hot: bool,
    pub(crate) toggle_hot: bool,
    pub(crate) volume_slider: bool,
    pub(crate) muted: bool,
    pub(crate) playing: bool,
    pub(crate) toggle: bool,
    pub(crate) transport: bool,
    pub(crate) cover: bool,
    pub(crate) hud: bool,
    pub(crate) has_progress: bool,
    pub(crate) context: *mut c_void,
    pub(crate) icon: Option<unsafe extern "C" fn(*mut c_void, *const R, f32) -> bool>,
}
const _: () =
    assert!(std::mem::size_of::<Media>() == 104 && std::mem::offset_of!(Media, context) == 88);
impl Media {
    pub(super) fn draw(
        &self,
        g: &Graphics,
        area: R,
        scale: f32,
        opacity: f32,
        transfer: bool,
        layer: Layer,
    ) -> Option<()> {
        let opacity = opacity * smooth((area.w - 30.) / 18.);
        let a = (opacity * 255.).round() as u8;
        if self.hot {
            let fill = (opacity * 18.).round() as u8;
            let rim = (opacity * 28.).round() as u8;
            super::hover(
                g,
                r(area.x + 3., 3., area.w - 6., area.h - 6.),
                fill,
                rim,
                0.7,
            )?;
        }
        if layer != Layer::Motion {
            let edge = opacity * if self.hot { 48. } else { 30. };
            super::divider(g, area.end(), area.h, edge.round() as u8)?;
        }
        if self.volume_slider {
            return self.slider(g, area, a);
        }
        let separate =
            (area.w * scale).round() as i32 >= self.wide && self.transport && self.toggle;
        if layer != Layer::Motion {
            self.artwork(g, area, a, separate, opacity)?;
        }
        let h = area.h;
        let compact = area.w < 110.;
        let start = area.x + if compact { 33.5 } else { 38. };
        let mut end = area.end() - if separate { 40. } else { 8.5 };
        if !compact && !self.hud {
            if self.transport && !transfer {
                if layer != Layer::Still {
                    let x = ((end - 30.) * scale).round() / scale;
                    let active = self.playing && !self.muted;
                    let ink = Brush::solid(if active {
                        argb(a, 131, 239, 208)
                    } else {
                        argb(a, 172, 177, 192)
                    })?;
                    let bar = (2. * scale).round().max(1.) / scale;
                    g.bars(
                        &ink,
                        self.heights.iter().copied().enumerate().map(|(i, v)| {
                            let height = if active { v.max(bar) } else { 3. };
                            let left = ((x + 4. * i as f32) * scale).round() / scale;
                            r(left, (h - height) * 0.5, bar, height)
                        }),
                    )?;
                }
                end -= 39.;
            } else if self.playing && !self.muted && !transfer {
                meter(
                    g,
                    end - 10.,
                    h * 0.5,
                    self.levels,
                    argb(a, 131, 239, 208),
                    13.,
                )?;
                end -= 17.;
            } else if self.muted {
                g.speaker(
                    end - 6.,
                    h * 0.5,
                    true,
                    0.,
                    argb((a as f32 * 0.72).round() as u8, 184, 190, 202),
                    0.72,
                )?;
                end -= 16.;
            }
        }
        let width = end - start;
        if self.hud && width >= 30. {
            self.hud(g, start, end, h, a)
        } else if compact && width >= 28. {
            self.compact(g, start, end, h, a)
        } else if width >= 22. {
            self.track(g, start, width, h, a, layer)
        } else {
            Some(())
        }
    }
    fn artwork(&self, g: &Graphics, area: R, a: u8, separate: bool, opacity: f32) -> Option<()> {
        let white = argb(a, 255, 255, 255);
        let y = area.h * 0.5;
        if separate {
            let x = area.end() - 20.;
            let bg = alpha(
                white,
                (a as f32 * if self.toggle_hot { 0.24 } else { 0.085 }) as u8,
            );
            g.disk(&Brush::solid(bg)?, r(x - 13., y - 13., 26., 26.));
            g.translated(x, y, 0.78, |g| transport(g, 1, self.playing, 0., 0., white))?;
        }
        let x = area.x + 19.;
        if !separate && self.toggle_hot && self.toggle {
            g.disk(
                &Brush::solid(alpha(white, (opacity * 54.).round() as u8))?,
                r(x - 11.5, y - 11.5, 23., 23.),
            );
            if self.transport {
                transport(g, 1, self.playing, x, y, white)?;
            } else {
                g.speaker(x, y, self.muted, self.volume, white, 0.8)?;
            }
        } else {
            let tint = opacity
                * if self.muted {
                    0.52
                } else if self.playing {
                    1.
                } else {
                    0.78
                };
            let side = if self.cover { 26. } else { 19. };
            let bounds = r(x - side * 0.5, y - side * 0.5, side, side);
            // The host keeps the decoded cover in its existing GDI+ cache.
            let draw = self.icon?;
            if !unsafe { draw(self.context, &bounds, tint) } {
                return None;
            }
        }
        Some(())
    }
    fn slider(&self, g: &Graphics, area: R, a: u8) -> Option<()> {
        let y = area.h * 0.5;
        let start = area.x + 38.;
        let span = (area.w - 87.).max(12.);
        g.speaker(
            area.x + 19.,
            y,
            self.muted,
            self.volume,
            argb(a, 230, 235, 245),
            0.9,
        )?;
        let level = self.volume.clamp(0., 1.);
        let rail = Brush::solid(alpha(0xffffff, (a as f32 * 0.21) as u8))?;
        g.pill(&rail, r(start, y - 1.9, span, 3.8))?;
        if level > 0. {
            g.pill(
                &Brush::solid(argb(a, 207, 226, 250))?,
                r(start, y - 1.9, (level * span).max(3.8), 3.8),
            )?;
        }
        g.disk(
            &Brush::solid(argb(a, 255, 255, 255))?,
            r(start + level * span - 5.7, y - 5.7, 11.4, 11.4),
        );
        g.digits(
            format!("{}%", (level * 100.).round() as i32),
            11.5,
            r(area.end() - 44., 0., 35., area.h),
            argb(a, 194, 201, 213),
            FAR,
        );
        Some(())
    }
    fn hud(&self, g: &Graphics, start: f32, end: f32, h: f32, a: u8) -> Option<()> {
        let speaker = end - start >= 52.;
        if speaker {
            g.speaker(
                start + 6.,
                h * 0.5,
                self.muted,
                self.volume,
                argb(a, 244, 246, 250),
                0.78,
            )?;
        }
        let x = start + if speaker { 17. } else { 0. };
        let w = end - x - 38.;
        if w >= 18. {
            let y = (h - 3.6) * 0.5;
            let rail = Brush::solid(alpha(0xffffff, (a as f32 * 0.22).round() as u8))?;
            g.pill(&rail, r(x, y, w, 3.6))?;
            let volume = self.volume.clamp(0., 1.);
            if volume > 0.005 {
                let fill = Brush::solid(if self.muted {
                    argb(a, 172, 178, 188)
                } else {
                    argb(a, 62, 224, 162)
                })?;
                g.pill(&fill, r(x, y, (w * volume).max(3.6), 3.6))?;
            }
        }
        let pct = (self.volume * 100.).round() as i32;
        let left = if w >= 18. { end - 34. } else { x };
        let ink = if self.muted {
            argb(a, 184, 190, 202)
        } else {
            argb(a, 246, 248, 252)
        };
        g.digits(
            format!("{pct}%"),
            11.,
            r(left, 0., end - left, h),
            ink,
            if speaker { FAR } else { CENTER },
        );
        Some(())
    }
    fn compact(&self, g: &Graphics, start: f32, end: f32, h: f32, a: u8) -> Option<()> {
        if self.muted || !self.playing {
            g.text(
                if self.muted { "静音" } else { "暂停" },
                11.,
                r(start, 0., end - start, h),
                argb(a, 198, 202, 212),
                CENTER,
            );
            return Some(());
        }
        let step = ((end - start - 6.) / 5.).clamp(4.2, 6.);
        let x = (start + end) * 0.5 - 2. * step;
        let [bass, mid, treble] = self.levels;
        let levels = [treble * 0.56, bass, mid * 1.18, treble, bass * 0.64];
        let ink = Brush::solid(argb(a, 121, 232, 192))?;
        for (i, v) in levels.into_iter().enumerate() {
            let b = (3. + v * 15.).clamp(3., 17.);
            g.round(
                &ink,
                r(x + i as f32 * step - 1.2, (h - b) * 0.5, 2.4, b),
                1.2,
            )?;
        }
        Some(())
    }
    fn track(
        &self,
        g: &Graphics,
        start: f32,
        width: f32,
        h: f32,
        a: u8,
        layer: Layer,
    ) -> Option<()> {
        let progress = self.has_progress && self.playing;
        if layer != Layer::Motion {
            let line = r(start, 0., width, if progress { h - 3. } else { h });
            let tint = if self.playing && !self.muted {
                a
            } else {
                (a as f32 * 0.74).round() as u8
            };
            g.text(
                self.title,
                14.,
                line,
                if self.hot {
                    argb(tint, 255, 255, 255)
                } else {
                    argb(tint, 240, 242, 246)
                },
                NEAR,
            );
        }
        if progress && layer != Layer::Still {
            let y = h - 3.5 - 1.8;
            let rail = Brush::solid(alpha(0xffffff, (a as f32 * 0.18).round() as u8))?;
            g.pill(&rail, r(start, y, width, 1.8))?;
            if self.progress > 0 {
                let length = (width * self.progress.clamp(0, 1000) as f32 / 1000.).max(1.8);
                let alpha = (a as f32 * 0.92).round() as u8;
                let fill = Brush::gradient(
                    (start, y),
                    (start + length, y),
                    argb(alpha, 62, 224, 162),
                    argb(alpha, 240, 252, 248),
                )?;
                g.pill(&fill, r(start, y, length, 1.8))?;
            }
        }
        Some(())
    }
}
