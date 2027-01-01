//! Local, non-activating receipts for the pin that owns the operation.
use super::*;
use crate::graphics::{r, Canvas};
pub(super) const TIMER: usize = 3;

pub(in super::super) struct Feedback {
    popup: HWND,
    owner: HWND,
    timer: usize,
}
impl Drop for Feedback {
    fn drop(&mut self) {
        unsafe {
            KillTimer(self.owner, self.timer);
            if GetWindow(self.popup, GW_OWNER) == self.owner {
                DestroyWindow(self.popup);
            }
        }
    }
}
fn surface(message: &str, problem: bool, scale: f32) -> Option<Canvas> {
    let width = (42. + message.chars().count() as f32 * 13.5).ceil();
    let height = 34.;
    let mut c = Canvas::panel(
        (width * scale).round() as i32,
        (height * scale).round() as i32,
        scale,
        &font_root(),
    )
    .ok()?;
    c.start_transparent();
    let b = r(0.5, 0.5, width - 1., height - 1.);
    c.round_a(b, 10., 0x171920, 0.97);
    c.rim(b, 10., 0xffffff, 0.16);
    let (icon, tint) = if problem {
        ("info_outline_rounded", 0xffbd8d)
    } else {
        ("check_rounded", 0x72e9c7)
    };
    c.material(icon, 17., 17., 17., tint);
    c.text(r(30., 0., width - 36., height), message, 13., 500, 0xf2f4fa);
    c.finish().then_some(c)
}
impl Feedback {
    pub(super) unsafe fn show(owner: HWND, message: &str, problem: bool) -> Option<Self> {
        if IsWindowVisible(owner) == 0 || IsIconic(owner) != 0 {
            return None;
        }
        let mut area: MONITORINFO = zeroed();
        area.cbSize = size_of::<MONITORINFO>() as u32;
        let mut pin: RECT = zeroed();
        if GetWindowRect(owner, &mut pin) == 0
            || GetMonitorInfoW(
                MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST),
                &mut area,
            ) == 0
        {
            return None;
        }
        let c = surface(
            message,
            problem,
            GetDpiForWindow(owner).max(96) as f32 / 96.,
        )?;
        Self::present(owner, TIMER, problem, pin, area.rcWork, c)
    }
    pub(in super::super) unsafe fn at_cursor(
        owner: HWND,
        at: Point,
        message: &'static str,
    ) -> Option<Self> {
        if cfg!(test) {
            return None;
        }
        let monitor = MonitorFromPoint(POINT { x: at.x, y: at.y }, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return None;
        }
        let (mut dpi, mut dy) = (96, 96);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dy);
        let scale = dpi.max(96) as f32 / 96.;
        let c = surface(message, true, scale)?;
        let pin = RECT {
            left: at.x,
            top: at.y - (10. * scale) as i32,
            right: at.x + c.size().0 / 2,
            bottom: at.y + (18. * scale) as i32,
        };
        Self::present(owner, super::super::PIN_NOTICE, true, pin, info.rcWork, c)
    }
    unsafe fn present(
        owner: HWND,
        timer: usize,
        problem: bool,
        pin: RECT,
        work: RECT,
        c: Canvas,
    ) -> Option<Self> {
        let (w, h) = c.size();
        let rect = |d: RECT| Rect {
            left: d.left,
            top: d.top,
            right: d.right,
            bottom: d.bottom,
        };
        let pt = mori_pin_feedback_origin(rect(pin), rect(work), Size { w, h });
        let popup = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_TOPMOST,
            windows_sys::core::w!("STATIC"),
            null(),
            WS_POPUP,
            pt.x,
            pt.y,
            w,
            h,
            owner,
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        if popup.is_null() {
            return None;
        }
        let hint = Self {
            popup,
            owner,
            timer,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        if UpdateLayeredWindow(
            popup,
            null_mut(),
            &POINT { x: pt.x, y: pt.y },
            &SIZE { cx: w, cy: h },
            c.dc(),
            &zeroed(),
            0,
            &blend,
            ULW_ALPHA,
        ) == 0
            || SetTimer(owner, timer, if problem { 2400 } else { 1050 }, None) == 0
        {
            return None;
        }
        SetWindowDisplayAffinity(popup, 0x11);
        ShowWindow(popup, SW_SHOWNOACTIVATE);
        Some(hint)
    }
}

#[test]
fn pin_receipts_use_a_bounded_surface_at_display_scale() {
    unsafe {
        for (message, error, file) in [
            ("已复制", false, "pin-copied.png"),
            ("贴图未保存，请换个文件夹重试。", true, "pin-not-saved.png"),
        ] {
            let canvas = surface(message, error, 1.5).unwrap();
            let (w, h) = canvas.size();
            assert!(w > 110 && w < 450 && h == 51);
            let mut out = Buffer::alloc(w, h).unwrap();
            assert_ne!(BitBlt(out.dc, 0, 0, w, h, canvas.dc(), 0, 0, SRCCOPY), 0);
            GdiFlush();
            assert!(
                out.pixels()
                    .chunks_exact(4)
                    .filter(|p| p[2] > 155 && p[3] > 150)
                    .count()
                    > 50
            );
            out.fixture_frame(file);
        }
    }
}
