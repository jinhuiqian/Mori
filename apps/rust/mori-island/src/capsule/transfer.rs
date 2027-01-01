//! In-progress file transfer and its expanded task panel.
use crate::{
    layout::{Phase, Transfer},
    motion::smooth,
    panel_draw::*,
};
use std::ffi::c_void;

impl Transfer {
    fn success(&self) -> bool {
        matches!(self.phase, Phase::Sent | Phase::Received)
    }
    fn live(&self) -> bool {
        matches!(self.phase, Phase::Sending | Phase::Receiving)
    }
    pub(super) fn draw(&self, g: &Graphics, area: R, label: bool, hot: bool) -> Option<()> {
        let fade = smooth((area.w - 22.) / 12.);
        let warning = self.phase == Phase::Attention;
        let accent = reveal(
            if warning {
                0xffffb766
            } else if self.success() {
                0xff4de2ad
            } else if self.incoming {
                0xff6ad5f2
            } else {
                0xff83b1ff
            },
            fade,
        );
        if hot {
            g.pill(
                &Brush::solid(reveal(0x19ffffff, fade))?,
                r(area.x + 3., 3., area.w - 6., area.h - 6.),
            )?;
        }
        let x = area.x + 18f32.min(area.w * 0.5);
        let y = area.h * 0.5;
        let ring = r(x - 9., y - 9., 18., 18.);
        let rail = Stroke::pen(reveal(0x3acfdaeb, fade), 1.7)?;
        let line = Stroke::pen(accent, 1.85)?.soft_caps().joins();
        g.ellipse(&rail, ring);
        let pct = self.percent as f32 * 3.6;
        let text = if self.success() {
            g.ellipse(&line, ring);
            g.lines(
                &line,
                [(x - 3.8, y), (x - 1.1, y + 2.6), (x + 3.7, y - 2.8)],
            );
            if self.incoming {
                "已接收"
            } else {
                "已送达"
            }
        } else if warning {
            g.ellipse(&line, ring);
            g.line(&line, x, y - 3.5, x, y + 0.4);
            g.disk(&Brush::solid(accent)?, r(x - 1.1, y + 2.5, 2.2, 2.2));
            "待处理"
        } else if self.live() {
            g.arc(&line, ring, -90., pct.max(4.));
            let d = if self.incoming { 1. } else { -1. };
            g.line(&line, x, y - 3.7 * d, x, y + 3.2 * d);
            g.lines(
                &line,
                [
                    (x - 3.1, y + 0.2 * d),
                    (x, y + 3.4 * d),
                    (x + 3.1, y + 0.2 * d),
                ],
            );
            if self.incoming {
                "接收"
            } else {
                "发送"
            }
        } else {
            let span = if self.count != 0 {
                pct.clamp(4., 355.)
            } else if self.percent == 100 {
                355.
            } else {
                115.
            };
            g.arc(&line, ring, -90., span);
            g.line(&line, x, y - 4.2, x, y);
            g.line(&line, x, y, x + 3.2, y + 1.8);
            match self.phase {
                Phase::Paused => "待续传",
                Phase::Confirm => "确认中",
                Phase::Saving => "保存中",
                Phase::Queued => "等待手机",
                _ => "准备中",
            }
        };
        let threshold = if self.live() {
            92.
        } else if text.chars().count() <= 3 {
            75.
        } else {
            86.
        };
        if area.w > threshold && (label || !self.live()) {
            let ink = if warning || self.success() {
                accent
            } else {
                0xfff2f6fd
            };
            let tint = alpha(
                ink,
                (255. * smooth((area.w - threshold) / 9.)).round() as u8,
            );
            if self.count != 0 && self.live() {
                g.strong(text, 12.5, r(x + 14., 0., 28., area.h), tint, NEAR);
                g.digits(
                    format!("{}/{}", self.index, self.count),
                    12.,
                    r(x + 42., 0., 39., area.h),
                    tint,
                    NEAR,
                );
            } else {
                let bounds = r(x + 15., 0., 62., area.h);
                if self.live() {
                    g.strong(
                        format!("{text} {}%", self.percent),
                        12.5,
                        bounds,
                        tint,
                        NEAR,
                    );
                } else {
                    g.strong(text, 12.5, bounds, tint, NEAR);
                }
            }
        }
        super::divider(g, area.end(), area.h, (38. * fade).round() as u8)
    }
}
/// Resolved only while the expanded panel owns the current ticket.
#[derive(Clone, Default, PartialEq)]
pub struct TransferDetails {
    pub state: Transfer,
    pub phone: Vec<u16>,
    pub filename: Vec<u16>,
    pub size: Vec<u16>,
    pub cancel: bool,
    pub retry: bool,
    pub preview: bool,
    pub status: u32,
}
impl TransferDetails {
    pub fn hit(&self, x: f32, y: f32, width: f32) -> super::desktop::Hit {
        use super::desktop::Hit;
        if (width - 43.0..width - 7.).contains(&x) && (5.0..41.).contains(&y) {
            return Hit::Close;
        }
        if self.preview {
            if (12.0..width - 12.).contains(&x) {
                if (47.0..89.).contains(&y) {
                    return Hit::PreviewFile(self.state.ticket);
                }
                if (91.0..125.).contains(&y) {
                    return Hit::FileRecords(self.state.ticket);
                }
            }
            return Hit::None;
        }
        if (self.cancel || self.retry)
            && self.status != 1
            && (width - 102.0..width - 14.).contains(&x)
            && (91.0..125.).contains(&y)
        {
            return if self.retry {
                Hit::RetryFile(self.state.ticket)
            } else {
                Hit::CancelFile(self.state.ticket)
            };
        }
        if (12.0..width - 12.).contains(&x)
            && (45.0..124.).contains(&y)
            && (!(self.cancel || self.retry) || x < width - 106. || y < 89.)
        {
            return Hit::FileRecords(self.state.ticket);
        }
        Hit::None
    }
    pub(super) fn draw(&self, g: &Graphics, w: f32, hot: super::desktop::Hit) -> Option<()> {
        use super::desktop::{label, Hit};
        let label_text = if self.retry {
            if self.status == 1 {
                "正在重试"
            } else {
                "重新发送"
            }
        } else if !self.cancel {
            ""
        } else if self.status == 1 {
            "正在取消"
        } else if self.state.count > 1 {
            "取消此项"
        } else if self.state.incoming {
            "取消接收"
        } else {
            "取消发送"
        }
        .encode_utf16()
        .collect::<Vec<_>>();
        TransferPanel {
            state: self.state,
            phone: label(&self.phone),
            item: label(&self.filename),
            size: label(&self.size),
            cancel_label: label(&label_text),
            cancel: self.cancel || self.retry,
            status: self.status,
            hot: [
                hot == Hit::FileRecords(self.state.ticket),
                hot == Hit::Close,
                hot == Hit::CancelFile(self.state.ticket)
                    || hot == Hit::RetryFile(self.state.ticket)
                    || hot == Hit::PreviewFile(self.state.ticket),
            ],
        }
        .draw(g, w, 1., self.preview, self.retry)
    }
}
#[repr(C)]
pub struct TransferPanel {
    state: Transfer,
    phone: Text,
    item: Text,
    size: Text,
    cancel_label: Text,
    status: u32,
    cancel: bool,
    hot: [bool; 3],
}
const _: () = assert!(std::mem::size_of::<TransferPanel>() == 104);

impl TransferPanel {
    fn draw(&self, g: &Graphics, w: f32, opacity: f32, preview: bool, retry: bool) -> Option<()> {
        let data = &self.state;
        let a = (opacity * 255.) as u8;
        let ink = argb(a, 242, 246, 252);
        let low = argb(a, 175, 186, 205);
        let caption = match data.phase {
            Phase::Preparing => "正在准备",
            Phase::Queued => "等待传输",
            Phase::Saving => "正在保存",
            Phase::Confirm => "等待手机保存",
            Phase::Paused => "等待续传",
            Phase::Attention if data.incoming => "接收失败",
            Phase::Attention => "发送失败",
            Phase::Received => "已接收",
            Phase::Sent => "已送达",
            _ if data.incoming => "正在接收",
            _ => "正在发送",
        };
        let color = if data.phase == Phase::Attention {
            argb(a, 240, 163, 74)
        } else if data.success() {
            argb(a, 32, 187, 143)
        } else {
            argb(a, 72, 156, 250)
        };
        let accent = Brush::solid(color)?;
        g.round(&accent, r(16., 13., 20., 20.), 6.)?;
        let line = Stroke::pen(ink, 1.55)?.caps().joins();
        if data.success() {
            g.lines(&line, [(21., 23.), (25., 27.), (31., 19.)]);
        } else if data.phase == Phase::Paused {
            g.line(&line, 23.7, 19., 23.7, 27.);
            g.line(&line, 28.3, 19., 28.3, 27.);
        } else if data.phase == Phase::Attention {
            g.line(&line, 26., 18., 26., 24.);
            g.disk(&Brush::solid(ink)?, r(24.9, 26.5, 2.2, 2.2));
        } else {
            let d = if data.incoming { 1. } else { -1. };
            g.line(&line, 26., 23. - 5. * d, 26., 23. + 5. * d);
            g.lines(&line, [(22., 23.), (26., 23. + 5. * d), (30., 23.)]);
        }
        // GDI+ adds overhang padding to a regular panel string. The
        // typographic layout used by the device panel keeps the caption
        // intact at 125% and 150%, including the longer confirmation state.
        let label_w = caption.chars().count() as f32 * 15.;
        g.strong(caption, 15., r(43., 5., label_w + 16., 36.), ink, NEAR);
        let phone_x = 43. + label_w + 12.;
        g.panel_label(
            self.phone,
            12.,
            r(phone_x, 5., (w - phone_x - 53.).max(1.), 36.),
            low,
            NEAR,
            false,
        );
        let cx = w - 25.;
        if self.hot[1] {
            g.round(&Brush::solid(0x24ffffff)?, r(cx - 15., 8., 30., 30.), 9.)?;
        }
        g.line(&line, cx - 4., 19., cx + 4., 27.);
        g.line(&line, cx - 4., 27., cx + 4., 19.);
        g.line(&Stroke::pen(0x18ffffff, 1.)?, 16., 44., w - 16., 44.);
        let end = w - 18.;
        let detail = w - if self.cancel { 106. } else { 12. };
        if preview {
            let area = r(12., 47., w - 24., 42.);
            let tint = argb(if self.hot[2] { 39 } else { 18 }, 65, 227, 175);
            g.round(&Brush::solid(tint)?, area, 9.)?;
            g.panel_filename(self.item, 14.5, r(19., 47., w - 98., 42.), ink);
            let highlight = argb(a, 121, 234, 196);
            g.panel_label("预览", 13., r(w - 74., 47., 41., 42.), highlight, FAR, true);
            g.lines(
                &Stroke::pen(highlight, 1.45)?.caps().joins(),
                [(w - 27., 64.5), (w - 23.5, 68.), (w - 27., 71.5)],
            );
        } else if self.hot[0] {
            g.round(&Brush::solid(0x14ffffff)?, r(10., 47., w - 20., 40.), 10.)?;
        }
        if self.cancel {
            let pending = self.status == 1;
            let level = if pending {
                14
            } else if self.hot[2] {
                60
            } else {
                28
            };
            let bg = if retry {
                argb(level, 65, 227, 175)
            } else {
                argb(level, 255, 148, 150)
            };
            let area = r(w - 102., 91., 88., 34.);
            g.round(&Brush::solid(bg)?, area, 9.)?;
            g.panel_label(
                self.cancel_label,
                12.,
                area,
                if pending {
                    low
                } else if retry {
                    argb(a, 121, 234, 196)
                } else {
                    argb(a, 255, 180, 178)
                },
                CENTER,
                true,
            );
        }
        if !preview && data.phase.readable() {
            g.panel_filename(self.item, 15., r(18., 48., end - 18., 38.), ink);
        } else if !preview {
            let percent = (data.percent as f32 / 100.).clamp(0., 1.);
            let batch = data.count > 1;
            let pct_width = if batch { 90. } else { 62. };
            g.panel_filename(
                self.item,
                14.,
                r(18., 50., (end - 26. - pct_width).max(1.), 24.),
                ink,
            );
            let progress = if batch {
                format!("整批 {}%", data.percent)
            } else {
                format!("{}%", data.percent)
            };
            g.panel_label(
                progress,
                13.,
                r(end - pct_width, 50., pct_width, 24.),
                ink,
                FAR,
                true,
            );
            g.pill(&Brush::solid(0x37ffffff)?, r(18., 80., end - 18., 4.))?;
            if percent > 0. {
                g.pill(&accent, r(18., 80., ((end - 18.) * percent).max(4.), 4.))?;
            }
        }
        let feedback = match self.status {
            2 => Some("正忙，请稍后重试"),
            3 if retry => Some("未能重新发送"),
            3 => Some("未能取消，请重试"),
            4 => Some("任务状态已变化"),
            _ => None,
        };
        let compact = detail < 245.;
        let link = if compact { 48. } else { 110. };
        if detail > link + 48. {
            let area = r(18., 94., (detail - 28. - link).max(1.), 28.);
            if let Some(label) = feedback {
                g.panel_label(label, 12., area, argb(a, 255, 195, 146), NEAR, false);
            } else {
                if data.count > 1 && area.w >= 100. {
                    g.digits(
                        format!("{}/{}", data.index, data.count),
                        12.,
                        r(area.x, area.y, 46., area.h),
                        ink,
                        NEAR,
                    );
                    g.panel_label(
                        self.size,
                        12.,
                        r(area.x + 48., area.y, area.w - 48., area.h),
                        low,
                        NEAR,
                        false,
                    );
                } else {
                    g.panel_label(
                        self.size,
                        12.,
                        area,
                        if data.phase == Phase::Attention {
                            argb(a, 255, 192, 132)
                        } else {
                            low
                        },
                        NEAR,
                        false,
                    );
                }
            }
        }
        g.panel_label(
            if compact {
                "记录 ›"
            } else {
                "传输记录  ›"
            },
            12.,
            r(detail - 8. - link, 94., link, 28.),
            if self.hot[0] { ink } else { low },
            FAR,
            false,
        );
        Some(())
    }
}
/// # Safety
/// The panel, its borrowed labels and GDI+ context must live until return.
#[no_mangle]
pub unsafe extern "C" fn mori_island_transfer_panel(
    graphics: *mut c_void,
    width: f32,
    opacity: f32,
    panel: &TransferPanel,
) -> bool {
    let Some(g) = (unsafe { Graphics::borrowed(graphics, 1.) }) else {
        return false;
    };
    panel.draw(&g, width, opacity, false, false).is_some()
}
