//! Taskbar capsule material, reflection and live eyes. The clip and pivot
//! use the same right-aligned coordinates as the pointer hit zones.
use crate::{
    eyes::Pose,
    motion::{smooth, Lifecycle},
    panel_draw::*,
};

#[repr(C)]
#[derive(Default)]
pub struct Face {
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) right: f32,
    pub(crate) scale: f32,
    pub(crate) gaze: f32,
    pub(crate) lift: f32,
    pub(crate) outline: f32,
    pub(crate) open: f32,
    pub(crate) glance_x: i32,
    pub(crate) glance_y: i32,
    pub(crate) joined: bool,
    pub(crate) drop: bool,
    pub(crate) hot: bool,
    pub(crate) recording: bool,
    pub(crate) gif: bool,
    pub(crate) exiting: bool,
    pub(crate) media: bool,
    pub(crate) todo: bool,
    pub(crate) focused: bool,
    pub(crate) copied: bool,
    pub(crate) hide_eyes: bool,
}
const _: () =
    assert!(std::mem::size_of::<Face>() == 52 && std::mem::offset_of!(Face, joined) == 40);

struct Ink {
    eye: u32,
    bloom: u32,
    strength: f32,
    sleep: f32,
}

impl Ink {
    fn new(active: bool, glow: f32, emerald: f32, sleep: f32) -> Self {
        let mix = |a: f32, b: f32| (a + (b - a) * emerald).round() as u8;
        let base = |light: f32, fade: f32| if active { 255. } else { light - fade * sleep };
        let eye = argb(
            mix(255. - 38. * sleep, 255.),
            mix(base(244., 36.), 62.),
            mix(base(246., 34.), 224.),
            mix(base(250., 26.), 162.),
        );
        let strength = (emerald * 0.88).max(if glow > 0.05 {
            glow
        } else if active {
            0.42
        } else {
            0.14
        });
        let bloom = argb(
            ((42. + 18. * emerald) * strength).round() as u8,
            mix(255., 52.),
            mix(255., 211.),
            mix(255., 153.),
        );
        Self {
            eye,
            bloom,
            strength,
            sleep,
        }
    }
    fn paint(
        &self,
        g: &Graphics,
        cx: f32,
        cy: f32,
        w: f32,
        h: f32,
        smile: f32,
        droop: f32,
    ) -> Option<()> {
        let smiling = smile > 0.005;
        if smiling || self.sleep > 0.005 {
            let phase = smooth(if smiling { smile } else { self.sleep });
            let closed = smooth((phase / 0.44).min(1.));
            let bend = smooth(((phase - 0.44) / 0.56).max(0.));
            let start = h * (1. - droop);
            let mid = cy + 0.5 * h * droop * (1. - closed);
            if bend < 0.001 {
                let w = w + (7.7 - w) * closed;
                let h = start + (2.35 - start) * closed;
                g.round(
                    &Brush::solid(self.eye)?,
                    r(cx - 0.5 * w, mid - 0.5 * h, w, h),
                    0.5 * w.min(h),
                )?;
            } else {
                let span = 0.5 * (7.7f32 - 2.35) + (if smiling { 0.16 } else { 0.46 }) * bend;
                let ends = mid + (if smiling { 1.55 } else { -0.55 }) * bend;
                let arc = mid + (if smiling { -2.9 } else { 2.75 }) * bend;
                let trace = |color, width| -> Option<()> {
                    g.bezier(
                        &Stroke::pen(color, width)?.caps(),
                        [
                            (cx - span, ends),
                            (cx - span * 0.56, arc),
                            (cx + span * 0.56, arc),
                            (cx + span, ends),
                        ],
                    );
                    Some(())
                };
                if self.strength > 0.05 {
                    trace(self.bloom, 4.)?;
                }
                trace(self.eye, 2.35 - bend * if smiling { 0.05 } else { 0.22 })?;
            }
            return Some(());
        }
        let show = |g: &Graphics| {
            if self.strength > 0.05 {
                let bw = w + 2.2;
                let bh = (h + 2.2).max(2.6);
                g.round(
                    &Brush::solid(self.bloom)?,
                    r(cx - bw / 2., cy - bh / 2., bw, bh),
                    0.5 * bw.min(bh),
                )?;
            }
            g.round(
                &Brush::solid(self.eye)?,
                r(cx - w / 2., cy - h / 2., w, h),
                0.5 * w.min(h),
            )
        };
        if droop > 0.02 {
            g.clipped(r(cx - w, cy - h * 0.5 + h * droop, w * 2., h + 2.), show)
        } else {
            show(g)
        }
    }
}

impl Face {
    pub(crate) fn notice(right: f32, height: f32, scale: f32, open: f32, hot: bool) -> Self {
        Self {
            width: right,
            height,
            right,
            scale,
            open,
            todo: true,
            hot,
            focused: hot,
            ..Self::default()
        }
    }
    pub(crate) fn plate(&self, g: &Graphics, outline: &Silhouette, life: &Lifecycle) -> Option<()> {
        let h = self.height;
        let w = self.width;
        let right = self.right;
        if !life.done {
            let bleed = if life.scale_x > 1. {
                (life.scale_x - 1.) * w * 0.5 + 1.
            } else {
                0.
            };
            let x = right - w * 0.5 - bleed;
            let y = h * 0.5;
            let drop = life.offset_y.min(((1. - life.scale_y) * h * 0.45).max(0.));
            g.transform(
                (x, y + drop),
                (life.scale_x, life.scale_y),
                (-(right - w * 0.5), -y),
            );
        }
        let left = right - w;
        if self.joined {
            g.fill_shape(outline, &Brush::solid(0xff0c0e13)?);
        } else {
            g.fill_shape(
                outline,
                &Brush::gradient((left, 0.), (left, h), 0xff1f2128, 0xff090a0e)?,
            );
        }
        if !self.joined || self.drop || self.recording {
            let (top, bottom) = if self.drop {
                (0xb93ee0a2, 0x5a3ee0a2)
            } else if self.recording && self.gif {
                (0xa53ee0a2, 0x463ee0a2)
            } else if self.recording {
                (0xaff84f62, 0x4bf84f62)
            } else if self.hot {
                (0x4effffff, 0x1effffff)
            } else {
                (0x3cffffff, 0x16ffffff)
            };
            let rim = Brush::gradient((left, 0.), (left, h), top, bottom)?;
            let edge = if self.recording || self.drop {
                1.15
            } else {
                0.9
            };
            g.line_gradient(&rim, r(left + 0.5, 0.5, w - 1., h - 1.), edge)?;
        }
        Some(())
    }
    pub(crate) fn eyes(&self, g: &Graphics, pose: &Pose) -> Option<()> {
        if self.hide_eyes {
            return Some(());
        }
        let h = self.height;
        let horizontal = if self.exiting {
            0.
        } else {
            pose.look_x + self.glance_x as f32 * 0.1
        };
        let vertical = if self.exiting {
            0.
        } else {
            pose.look_y + pose.bounce + self.glance_y as f32 * 0.1
        };
        let contact = if self.exiting { 0. } else { pose.attention };
        let shift = self.gaze * if self.media || self.todo { 1.6 } else { 4.4 };
        let limit = (h * 0.5 - 9.6).max(0.);
        let travel = (horizontal - shift * (1. - contact)).clamp(-limit, limit);
        let center = self.right - h / 2. + travel;
        let y = h * 0.5 - 0.15
            + (vertical - self.lift.max(self.outline) * (3.6 - 2.8 * contact)).clamp(-limit, limit);
        let active = self.focused || self.lift > 0.05 || self.gaze > 0.05 || pose.glow > 0.08;
        let emerald = if self.copied || self.drop {
            1.
        } else if self.exiting {
            0.
        } else {
            pose.emerald.clamp(0., 1.)
        };
        let sleep = if self.copied || self.drop || self.exiting {
            0.
        } else {
            pose.sleep.clamp(0., 1.)
        };
        let ink = Ink::new(active, pose.glow, emerald, sleep);
        if !self.exiting && sleep < 0.95 {
            let shine = (0.42 + 0.34 * contact + 0.24 * emerald) * (1. - sleep);
            let cx = self.right - h * 0.5 + travel * 0.4;
            g.glow(
                r(cx - h * 0.47, h * 0.73, h * 0.94, h * 0.57),
                argb((108. * shine) as u8, 110, 255, 210),
                0x006effd2,
            )?;
        }
        let eyes = [
            (
                -5.22,
                10.7,
                pose.left_offset,
                pose.left_sx,
                pose.left_sy,
                pose.smile_l,
            ),
            (
                5.22,
                11.35,
                pose.right_offset,
                pose.right_sx,
                pose.right_sy,
                pose.smile_r,
            ),
        ];
        for (dx, height, offset, sx, sy, smile) in eyes {
            let size_x = if self.exiting { 1. } else { sx };
            let size_y = if self.exiting { 1. } else { sy };
            let offset = if self.exiting { 0. } else { offset };
            let (smile, droop) = if self.exiting || self.copied {
                (0., 0.)
            } else {
                (smile, pose.droop)
            };
            ink.paint(
                g,
                center + dx,
                y + offset,
                5.25 * size_x,
                (height * self.open * size_y).max(1.55),
                smile,
                droop,
            )?;
        }
        if !self.exiting && !self.copied && pose.sleep_z >= 0. {
            let phase = pose.sleep_z;
            let fade = if phase < 0.25 {
                phase / 0.25
            } else if phase > 0.72 {
                (1. - (phase - 0.72) / 0.28).max(0.)
            } else {
                1.
            };
            let alpha = (fade * 185. * sleep).round() as u8;
            if alpha > 4 {
                let x = self.right - h * 0.5 + 6.2 + phase * 1.4;
                let y = 11.2 - phase * 3.6;
                let s = 2.5 + phase * 0.85;
                let stroke = Stroke::pen(argb(alpha, 200, 210, 232), 1.2)?.caps().joins();
                g.lines(
                    &stroke,
                    [(x, y), (x + s, y), (x, y + s * 1.15), (x + s, y + s * 1.15)],
                );
            }
        }
        Some(())
    }
}
