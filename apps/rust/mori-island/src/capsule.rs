//! Draw the compact taskbar strip. The animation, hit-test and
//! presentation branches use one common segmentation sample for each frame.
use crate::{
    eyes::Pose,
    face::Face,
    layout::{Segments, Transfer},
    motion::{smooth, Lifecycle},
    panel_draw::*,
};
use std::ffi::c_void;
pub mod desktop;
mod hit;
mod media;
mod notice;
pub use notice::reminder;
mod recording;
mod transfer;

// The native player can retain one still layer. The C interface and
// transitional layouts always draw the complete strip in one pass.
#[derive(Clone, Copy, PartialEq)]
enum Layer {
    All,
    Still,
    Motion,
}

#[repr(C)]
pub struct Capsule<'a> {
    parts: Segments,
    drop: u32,
    count: i32,
    done: i32,
    overdue: bool,
    todo_hot: bool,
    todo_open: bool,
    shelf_hot: bool,
    shelf_open: bool,
    choosing: bool,
    has_items: bool,
    transfer_hot: bool,
    transfer: Option<&'a Transfer>,
    recording: Option<&'a recording::Recording>,
    notice: Option<&'a notice::Notice>,
    media: Option<&'a media::Media>,
}
const _: () =
    assert!(std::mem::size_of::<Capsule>() == 72 && std::mem::offset_of!(Capsule, transfer) == 40);

fn tray(g: &Graphics, x: f32, y: f32, color: u32, dropping: bool) -> Option<()> {
    g.translated(x, y, 1., |g| {
        let line = Stroke::pen(color, if dropping { 1.55 } else { 1.4 })?
            .caps()
            .joins();
        g.outline(&line, r(-6.8, -4.6, 13.6, 10.2), 2.8)?;
        g.lines(
            &line,
            [
                (-6.6, 0.8),
                (-3., 0.8),
                (-1.8, 2.7),
                (1.8, 2.7),
                (3., 0.8),
                (6.6, 0.8),
            ],
        );
        if dropping {
            g.line(&line, 0., -8.2, 0., -2.2);
            g.lines(&line, [(-2.4, -4.4), (0., -2.), (2.4, -4.4)]);
        }
        Some(())
    })
}
fn hover(g: &Graphics, area: R, fill: u8, rim: u8, weight: f32) -> Option<()> {
    g.pill(&Brush::solid(alpha(0xffffff, fill))?, area)?;
    let line = Stroke::pen(alpha(0xffffff, rim), weight)?;
    g.pill_rim(
        &line,
        r(area.x + 0.35, area.y + 0.35, area.w - 0.7, area.h - 0.7),
    )
}
fn divider(g: &Graphics, end: f32, h: f32, a: u8) -> Option<()> {
    let line = Stroke::pen(alpha(0xffffff, a), 0.9)?;
    g.line(
        &line,
        end - 1.5,
        (h - 14.) * 0.5,
        end - 1.5,
        (h + 14.) * 0.5,
    );
    Some(())
}
impl Capsule<'_> {
    fn hint(&self, g: &Graphics, face: &Face) -> Option<()> {
        let w = face.width - face.height;
        if w < 22. {
            return Some(());
        }
        let (full, short) = match self.drop {
            1 => ("保存为文字", "文字"),
            2 => ("保存为图片", "图片"),
            3 => ("复制到收纳盒", "复制"),
            _ => ("移入收纳盒", "移入"),
        };
        let width = if w >= 110. {
            76.
        } else if w >= 61. {
            28.
        } else {
            0.
        };
        let x = face.right - face.width + (w - width) * 0.5 - if width > 0. { 2.5 } else { 0. };
        tray(g, x, face.height * 0.5 + 1., 0xff54e6b1, true)?;
        if width > 0. {
            g.strong(
                if w >= 110. { full } else { short },
                12.,
                r(x + 12., 0., width, face.height),
                0xffedfaf6,
                NEAR,
            );
        }
        Some(())
    }
    fn shelf(&self, g: &Graphics, end: f32, width: f32, h: f32) -> Option<()> {
        let left = end - width;
        let w = (end - left).max(0.);
        let active = self.shelf_hot || self.shelf_open;
        if active && w > 8. {
            let (fill, rim) = if self.shelf_open { (28, 48) } else { (20, 30) };
            hover(g, r(left + 3., 3., w - 5.5, h - 6.), fill, rim, 0.75)?;
        }
        let x = left + w * 0.5 + 0.5;
        let y = h * 0.5;
        let ink = if self.choosing {
            0xff6fefbf
        } else if active {
            0xffffffff
        } else {
            0xffdee4f0
        };
        tray(g, x, y, ink, self.choosing)?;
        if self.has_items {
            g.round(
                &Brush::solid(0xffffc768)?,
                r(x - 3.7, y - 3.2, 7.4, 1.5),
                0.7,
            )?;
        }
        divider(g, end, h, if self.shelf_hot { 48 } else { 28 })
    }
    fn todos(
        &self,
        g: &Graphics,
        end: f32,
        width: f32,
        h: f32,
        label: bool,
        badge: Badge,
    ) -> Option<()> {
        let left = end - width;
        let w = (end - left).max(0.);
        if (self.todo_hot || self.todo_open) && w > 8. {
            hover(g, r(left + 3., 3., w - 5.5, h - 6.), 20, 28, 0.7)?;
        }
        let x = if label { left + 22. } else { left + w * 0.5 };
        let y = h * 0.5;
        if label {
            let ink = if self.todo_hot {
                0xffffffff
            } else {
                0xffe5e9f0
            };
            g.strong(
                "待办",
                13.,
                r(left + 37., 0., 32., h),
                reveal(ink, smooth((w - 70.) / 10.)),
                CENTER,
            );
        }
        let cleared = self.count == 0 && self.done > 0;
        let radius = 11f32.min((h - 6.) * 0.5);
        let mint = 0xff4ee2ad;
        let track = r(x - radius, y - radius, radius * 2., radius * 2.);
        let bg = if cleared {
            0x283fe0a2
        } else {
            alpha(0xffffff, if self.todo_hot { 38 } else { 22 })
        };
        g.disk(&Brush::solid(bg)?, track);
        g.ellipse(
            &Stroke::pen(
                argb(if self.todo_hot { 90 } else { 56 }, 210, 221, 239),
                1.35,
            )?,
            track,
        );
        if badge.ratio > 0. {
            let arc = Stroke::pen(mint, 1.7)?.soft_caps();
            if badge.ratio >= 1. {
                g.ellipse(&arc, track);
            } else {
                g.arc(&arc, track, -90., 360. * badge.ratio);
            }
        }
        if self.count > 0 {
            let size = if self.count > 99 {
                9.
            } else if self.count > 9 {
                11.5
            } else {
                13.
            };
            let text = if self.count > 99 {
                "99+".to_string()
            } else {
                self.count.to_string()
            };
            g.digits(
                text,
                size,
                r(x - 11.5, y - 10.5, 23., 21.),
                reveal(0xfff6f8fd, badge.ink),
                CENTER,
            );
        } else {
            let mark = Stroke::pen(
                reveal(if cleared { mint } else { 0xeed0dae9 }, badge.ink),
                1.65,
            )?
            .soft_caps()
            .joins();
            if cleared {
                g.lines(&mark, [(x - 4., y), (x - 1.2, y + 2.8), (x + 4., y - 3.1)]);
            } else {
                g.line(&mark, x - 3.8, y, x + 3.8, y);
                g.line(&mark, x, y - 3.8, x, y + 3.8);
            }
        }
        if self.overdue {
            g.disk(&Brush::solid(0xff0a0a0c)?, r(x + 4.5, y - 12., 8., 8.));
            g.disk(&Brush::solid(0xffffb15d)?, r(x + 6., y - 10.5, 5., 5.));
        }
        divider(g, end, h, if self.todo_hot { 46 } else { 28 })
    }
    fn paint(
        &self,
        g: &Graphics,
        f: &Face,
        opacity: f32,
        badge: Badge,
        layer: Layer,
    ) -> Option<()> {
        let h = f.height;
        let right = f.right;
        let left = right - f.width;
        if let Some(rec) = self.recording {
            return rec.draw(g, right, h, f.width);
        }
        if let Some(notice) = self.notice {
            return notice.draw(g, r(left, 0., f.width, h), opacity);
        }
        let todo = self.parts.todo as f32 / f.scale;
        let shelf = self.parts.shelf as f32 / f.scale;
        let transfer = self.parts.transfer as f32 / f.scale;
        if layer != Layer::Motion && todo >= 29. && f.width >= h + 29. {
            self.todos(
                g,
                right - h,
                todo,
                h,
                self.parts.todo_label && f.width >= h + 72.,
                badge,
            )?;
        }
        if layer != Layer::Motion && shelf >= 24. && f.width >= h + todo + 24. {
            self.shelf(g, right - h - todo, shelf, h)?;
        }
        let end = right - h - todo - shelf;
        if let Some(t) = self.transfer {
            let span = transfer.min(end - left);
            if span >= 22. {
                let area = r(end - span, 0., span, h);
                g.clipped(area, |g| {
                    t.draw(g, area, self.parts.transfer_label, self.transfer_hot)
                })?;
            }
        }
        if let Some(media) = self.media {
            let width = (end - transfer - left).max(0.);
            if opacity > 0. && width >= 31. {
                let area = r(left, 0., width, h);
                g.clipped(area, |g| {
                    media.draw(g, area, f.scale, opacity, transfer > 0., layer)
                })?;
            }
        }
        Some(())
    }
}

#[derive(Clone, Copy)]
struct Badge {
    ratio: f32,
    ink: f32,
}
impl Badge {
    fn ratio(count: i32, done: i32) -> f32 {
        done.max(0) as f32 / count.max(0).saturating_add(done.max(0)).max(1) as f32
    }
}

/// # Safety
/// All handles, view pointers and borrowed text live for this call only.
/// The optional cover callback is synchronous on the taskbar paint thread.
#[no_mangle]
pub unsafe extern "C" fn mori_island_capsule_paint(
    raw: *mut c_void,
    life: &Lifecycle,
    pose: &Pose,
    face: &Face,
    opacity: f32,
    view: &Capsule<'_>,
) -> bool {
    unsafe {
        paint_frame(
            raw,
            life,
            Layer::All,
            pose,
            face,
            opacity,
            view,
            Badge {
                ratio: Badge::ratio(view.count, view.done),
                ink: 1.,
            },
        )
    }
}

unsafe fn paint_frame(
    raw: *mut c_void,
    life: &Lifecycle,
    layer: Layer,
    pose: &Pose,
    face: &Face,
    opacity: f32,
    view: &Capsule<'_>,
    badge: Badge,
) -> bool {
    let Some(g) = (unsafe { Graphics::borrowed(raw, face.scale) }) else {
        return false;
    };
    let Some(path) = Silhouette::pill(r(face.right - face.width, 0., face.width, face.height))
    else {
        return false;
    };
    if layer != Layer::Motion {
        if face.plate(&g, &path, life).is_none() {
            return false;
        }
    }
    let result = g.inside(&path, |g| {
        if layer != Layer::Still {
            face.eyes(g, pose)?;
        }
        if view.drop == 0 {
            view.paint(g, face, opacity, badge, layer)?;
        }
        Some(())
    });
    if result.is_none() {
        return false;
    }
    // Arrival chevron can extend slightly above the tray silhouette.
    view.drop == 0 || view.hint(&g, face).is_some()
}
