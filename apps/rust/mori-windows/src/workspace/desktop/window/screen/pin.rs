pub(super) mod feedback;
use super::*;
use crate::{capture::pin::*, graphics::Buffer};
use windows::{core::Interface, Win32::System::Com::IStream};
use windows_sys::Win32::Graphics::GdiPlus::{GdiplusShutdown, GdiplusStartup, GdiplusStartupInput};
struct Runtime(usize);
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe { GdiplusShutdown(self.0) }
    }
}
const WHEEL_FRAME: usize = 2;
const POSE_TIMER: usize = 1;
const ARRIVAL: usize = 0x79c;
const ARRIVAL_MS: f32 = 108.;
fn arrival_alpha(target: u8, ms: f32) -> u8 {
    let left = 1. - (ms / ARRIVAL_MS).clamp(0., 1.);
    (target as f32 * (1. - 0.26 * left * left * left)).round() as u8
}
struct OpacityFrame {
    size: Size,
    focused: bool,
    rotation: i32,
    flip: bool,
    buffer: Buffer,
}
pub(super) struct Pinned {
    arrival: Option<Instant>,
    opacity_frame: Option<OpacityFrame>,
    wheel: Option<(i32, isize, bool)>,
    last_frame: Option<Instant>,
    raw: *mut Pin,
    _stream: IStream,
    _rt: Runtime,
    pub png: std::sync::Arc<Vec<u8>>,
    pub hash: String,
    pub known: bool,
    pub(super) restored: Option<history::Pose>,
    pub saving: Option<u64>,
    feedback: Option<feedback::Feedback>,
}
impl Drop for Pinned {
    fn drop(&mut self) {
        unsafe { mori_pin_destroy(self.raw) }
    }
}
// The origin and visible extent exclude the 12-pixel transparent rim.
// Keep a large image's scale and an existing negative monitor origin.
fn fit(at: Point, size: Size, work: RECT) -> Point {
    let axis = |v: i32, n: i32, lo: i32, hi: i32| {
        let last = hi.saturating_sub(n);
        v.clamp(lo.min(last), lo.max(last))
    };
    Point {
        x: axis(at.x, size.w, work.left, work.right),
        y: axis(at.y, size.h, work.top, work.bottom),
    }
}
impl Pinned {
    pub unsafe fn visible_origin(&self, at: Point) -> Point {
        let size = mori_pin_size(self.raw);
        let bounds = RECT {
            left: at.x,
            top: at.y,
            right: at.x.saturating_add(size.w),
            bottom: at.y.saturating_add(size.h),
        };
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(
            MonitorFromRect(&bounds, MONITOR_DEFAULTTONEAREST),
            &mut info,
        ) == 0
        {
            return at;
        }
        // Leave deliberately spanning pins alone while both endpoints are on screen.
        let end = MonitorFromPoint(
            POINT {
                x: bounds.right.saturating_sub(1),
                y: bounds.bottom.saturating_sub(1),
            },
            MONITOR_DEFAULTTONULL,
        );
        let start = MonitorFromPoint(POINT { x: at.x, y: at.y }, MONITOR_DEFAULTTONULL);
        if !end.is_null() && !start.is_null() && start != end {
            return at;
        }
        fit(at, size, info.rcWork)
    }
    pub unsafe fn fit_to_monitor(&mut self, at: Point) -> Point {
        let monitor = MonitorFromPoint(POINT { x: at.x, y: at.y }, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) != 0 {
            let work = info.rcWork;
            (*self.raw).fit_first_view(Size {
                w: work.right - work.left,
                h: work.bottom - work.top,
            });
            fit(at, mori_pin_size(self.raw), work)
        } else {
            at
        }
    }
    pub(super) unsafe fn reset_label(&self) -> Option<&'static str> {
        (*self.raw).reset_label()
    }
    pub unsafe fn hint(&mut self, w: HWND, message: &str, error: bool) {
        self.feedback = None;
        self.feedback = feedback::Feedback::show(w, message, error);
    }
    pub unsafe fn make(png: Vec<u8>) -> Option<Self> {
        let hash = store::digest(&png).ok()?.to_ascii_uppercase();
        Self::placed(png, hash, None, false)
    }
    pub unsafe fn placed(
        png: Vec<u8>,
        hash: String,
        pose: Option<history::Pose>,
        restoring: bool,
    ) -> Option<Self> {
        if png.len() < 24 || png.len() > 128 << 20 || &png[..8] != b"\x89PNG\r\n\x1a\n" {
            return None;
        }
        let dim = |at| i32::from_be_bytes(png[at..at + 4].try_into().unwrap());
        if !crate::capture::geometry::mori_capture_allowed(dim(16), dim(20), false) {
            return None;
        }
        let mut token = 0;
        if GdiplusStartup(
            &mut token,
            &GdiplusStartupInput {
                GdiplusVersion: 1,
                SuppressExternalCodecs: 1,
                ..zeroed()
            },
            null_mut(),
        ) != 0
        {
            return None;
        }
        let runtime = Runtime(token);
        let ptr = windows_sys::Win32::UI::Shell::SHCreateMemStream(png.as_ptr(), png.len() as u32);
        if ptr.is_null() {
            return None;
        }
        let stream = IStream::from_raw(ptr);
        let v = pose.unwrap_or_else(|| history::Pose::at(0, 0));
        let raw = mori_pin_open(ptr, v.scale, v.opacity, v.rotation, v.flip);
        if raw.is_null() {
            return None;
        }
        Some(Self {
            raw,
            arrival: None,
            opacity_frame: None,
            _stream: stream,
            _rt: runtime,
            png: std::sync::Arc::new(png),
            hash,
            known: pose.is_some(),
            restored: if restoring { pose } else { None },
            saving: None,
            feedback: None,
            wheel: None,
            last_frame: None,
        })
    }
    pub(super) fn oriented_pixels(&mut self, at: Point) -> Option<Image> {
        let (size, bits) = unsafe { self.raw.as_mut()? }.export()?;
        Some(Image { size, at, bits })
    }
    pub(super) fn prepare_copy(
        &mut self,
    ) -> Option<(std::sync::Arc<Vec<u8>>, Option<clip::Bitmap>)> {
        let v = unsafe { mori_pin_view(self.raw) };
        let original = !v.flip && v.rotation == 0;
        let dim = |i| u32::from_be_bytes(self.png[i..i + 4].try_into().unwrap());
        if !clip::Bitmap::compatible(dim(16), dim(20)) {
            return Some((self.export_png()?, None));
        }
        let Some(pixels) = self.oriented_pixels(Point::default()) else {
            return original.then(|| (self.png.clone(), None));
        };
        let dib = clip::Bitmap::straight(pixels.size.w as u32, pixels.size.h as u32, &pixels.bits);
        let png = if original {
            self.png.clone()
        } else {
            std::sync::Arc::new(pixels.png()?)
        };
        Some((png, dib))
    }
    pub(super) fn prepare_save(&mut self) -> Option<history::ExportImage> {
        let view = unsafe { mori_pin_view(self.raw) };
        if !view.flip && view.rotation == 0 {
            return Some(history::ExportImage::Pin(self.png.clone()));
        }
        let image = self.oriented_pixels(Point::default())?;
        Some(history::ExportImage::Oriented(
            crate::todo::picture::Pixels(image.size.w as u32, image.size.h as u32, image.bits),
        ))
    }
    pub(super) fn export_png(&mut self) -> Option<std::sync::Arc<Vec<u8>>> {
        let v = unsafe { mori_pin_view(self.raw) };
        if !v.flip && v.rotation == 0 {
            return Some(self.png.clone());
        }
        self.oriented_pixels(Point::default())?
            .png()
            .map(std::sync::Arc::new)
    }
    pub unsafe fn pose(&self, w: HWND) -> history::Pose {
        let mut r: RECT = zeroed();
        GetWindowRect(w, &mut r);
        let v = mori_pin_view(self.raw);
        history::Pose {
            x: r.left + 12,
            y: r.top + 12,
            scale: v.scale,
            opacity: v.opacity,
            rotation: v.rotation,
            flip: v.flip,
        }
    }
    unsafe fn raster(&self, s: Size, focused: bool) -> Option<Buffer> {
        let mut buffer = Buffer::alloc(s.w + 24, s.h + 24).ok()?;
        let bits = buffer.pixels();
        mori_pin_draw(self.raw, bits.as_mut_ptr(), bits.len(), s.w, s.h, focused).then_some(buffer)
    }
    pub unsafe fn draw(&self, w: HWND, p: Point) -> bool {
        let s = mori_pin_size(self.raw);
        let Some(buffer) = self.raster(s, GetForegroundWindow() == w) else {
            return false;
        };
        self.present(w, p, s, &buffer, mori_pin_view(self.raw).opacity as u8)
    }

    // Paint a new pin at its final coordinates. Only the blend constant
    // changes. Restored pins and large captures present once at full alpha.
    pub(super) unsafe fn first_frame(&mut self, w: HWND, p: Point, animate: bool) -> bool {
        let size = mori_pin_size(self.raw);
        if !animate || self.known || i64::from(size.w + 24) * i64::from(size.h + 24) > 1_500_000 {
            return self.draw(w, p);
        }
        let focused = GetForegroundWindow() == w;
        let Some(buffer) = self.raster(size, focused) else {
            return false;
        };
        let view = mori_pin_view(self.raw);
        if SetTimer(w, ARRIVAL, 15, None) == 0 {
            return self.present(w, p, size, &buffer, view.opacity as u8);
        }
        if !self.present(w, p, size, &buffer, arrival_alpha(view.opacity as u8, 0.)) {
            KillTimer(w, ARRIVAL);
            return false;
        }
        self.opacity_frame = Some(OpacityFrame {
            size,
            focused,
            rotation: view.rotation,
            flip: view.flip,
            buffer,
        });
        self.arrival = Some(Instant::now());
        true
    }
    unsafe fn advance_arrival(&mut self, w: HWND, finish: bool) {
        let Some(start) = self.arrival else { return };
        let target = mori_pin_view(self.raw).opacity as u8;
        let alpha = if finish {
            target
        } else {
            arrival_alpha(target, start.elapsed().as_secs_f32() * 1000.)
        };
        let mut bounds = zeroed();
        let ok = GetWindowRect(w, &mut bounds) != 0
            && self.opacity_frame.as_ref().is_some_and(|f| {
                self.present(
                    w,
                    Point {
                        x: bounds.left,
                        y: bounds.top,
                    },
                    f.size,
                    &f.buffer,
                    alpha,
                )
            });
        if !ok || alpha == target {
            KillTimer(w, ARRIVAL);
            self.arrival = None;
            self.opacity_frame = None;
        }
    }

    unsafe fn draw_opacity(&mut self, w: HWND, p: Point) -> bool {
        let size = mori_pin_size(self.raw);
        let focused = GetForegroundWindow() == w;
        let view = mori_pin_view(self.raw);
        // Only the blend constant changes throughout a Ctrl-wheel gesture.
        // Retain at most one surface for this pin, and never an oversized
        // zoomed canvas. POSE_TIMER ends the gesture and drops the DIB.
        if self.opacity_frame.as_ref().is_some_and(|frame| {
            frame.size != size
                || frame.focused != focused
                || frame.rotation != view.rotation
                || frame.flip != view.flip
        }) {
            self.opacity_frame = None;
        }
        if i64::from(size.w + 24) * i64::from(size.h + 24) > 9_000_000 {
            return self.draw(w, p);
        }
        if self.opacity_frame.is_none() {
            let Some(buffer) = self.raster(size, focused) else {
                return false;
            };
            self.opacity_frame = Some(OpacityFrame {
                size,
                focused,
                rotation: view.rotation,
                flip: view.flip,
                buffer,
            });
        }
        self.opacity_frame
            .as_ref()
            .is_some_and(|frame| self.present(w, p, size, &frame.buffer, view.opacity as u8))
    }
    unsafe fn present(&self, w: HWND, p: Point, s: Size, buffer: &Buffer, alpha: u8) -> bool {
        let size = SIZE {
            cx: s.w + 24,
            cy: s.h + 24,
        };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        UpdateLayeredWindow(
            w,
            null_mut(),
            &POINT { x: p.x, y: p.y },
            &size,
            buffer.dc,
            &zeroed(),
            0,
            &blend,
            ULW_ALPHA,
        ) != 0
    }
    unsafe fn flush_wheel(&mut self, w: HWND) {
        if let Some(input) = self.wheel.take() {
            KillTimer(w, WHEEL_FRAME);
            if input.0 != 0 {
                self.last_frame = Some(Instant::now());
                self.change(w, 14, Some(input));
            }
        }
    }
    unsafe fn accumulate(&mut self, w: HWND, delta: i32, pt: isize, opacity: bool) {
        if delta == 0 {
            return;
        }
        // A reversal at a zoom/opacity limit is not a zero-sum gesture.
        // Do not apply an earlier wheel notch at a new pointer position.
        if self.wheel.is_some_and(|v| {
            v.2 != opacity
                || v.0.signum() != delta.signum()
                || !opacity && wheel_pivot_changed(v.1, pt)
        }) {
            self.flush_wheel(w);
        }
        let prior = self.wheel;
        self.wheel = Some(prior.map_or((delta, pt, opacity), |old| {
            (old.0.saturating_add(delta), old.1, opacity)
        }));
        let delay = self.last_frame.map_or(0, |t| {
            16u32.saturating_sub(t.elapsed().as_millis().min(16) as u32)
        });
        // First motion is immediate. Coalesce a burst, never restart its deadline.
        if delay == 0 || (prior.is_none() && SetTimer(w, WHEEL_FRAME, delay, None) == 0) {
            self.flush_wheel(w);
        }
    }
    pub unsafe fn change(&mut self, w: HWND, cmd: i32, wheel: Option<(i32, isize, bool)>) {
        self.advance_arrival(w, true);
        if wheel.is_none() {
            self.flush_wheel(w);
        }
        let before = mori_pin_view(self.raw);
        let old_size = mori_pin_size(self.raw);
        let mut bounds = zeroed();
        if GetWindowRect(w, &mut bounds) == 0 {
            return;
        }
        let (delta, lp, control) = wheel.unwrap_or_default();
        let pt = POINT {
            x: lp as i16 as i32,
            y: (lp >> 16) as i16 as i32,
        };
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if wheel.is_none() {
            GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut info);
        }
        let rect = |r: RECT| Rect {
            left: r.left,
            top: r.top,
            right: r.right,
            bottom: r.bottom,
        };
        let at = mori_pin_change(
            self.raw,
            cmd,
            rect(bounds),
            rect(info.rcWork),
            Point { x: pt.x, y: pt.y },
            delta,
            control,
        );
        let next = mori_pin_view(self.raw);
        if before == next {
            return;
        }
        let subpixel = wheel.is_some()
            && old_size == mori_pin_size(self.raw)
            && before.opacity == next.opacity;
        let alpha_only = control && wheel.is_some() && old_size == mori_pin_size(self.raw);
        if !alpha_only {
            self.opacity_frame = None;
        }
        if subpixel
            || if alpha_only {
                self.draw_opacity(w, at)
            } else {
                self.draw(w, at)
            }
        {
            if SetTimer(w, POSE_TIMER, 220, None) == 0 {
                self.opacity_frame = None;
                dispatch(w, 21);
            }
        } else if let Some(pin) = self.raw.as_mut() {
            self.opacity_frame = None;
            // Keep menu export, persistence and the next wheel step consistent
            // with the last frame Windows actually accepted.
            pin.restore_view(before);
        }
    }
    pub unsafe fn event(&mut self, w: HWND, msg: u32, wp: usize, lp: isize) -> Option<isize> {
        if msg == WM_TIMER && wp == ARRIVAL {
            self.advance_arrival(w, false);
            return Some(0);
        }
        if self.arrival.is_some()
            && (matches!(
                msg,
                WM_NCLBUTTONDOWN
                    | WM_LBUTTONDOWN
                    | WM_MOUSEWHEEL
                    | WM_NCRBUTTONUP
                    | WM_CONTEXTMENU
                    | WM_KEYDOWN
                    | WM_DISPLAYCHANGE
            ) || msg == WM_SHOWWINDOW && wp == 0)
        {
            self.advance_arrival(w, true);
        }
        if matches!(
            msg,
            WM_NCLBUTTONDOWN
                | WM_LBUTTONDOWN
                | WM_SHOWWINDOW
                | WM_MOVE
                | WM_MOUSEWHEEL
                | WM_DISPLAYCHANGE
        ) {
            self.feedback = None;
        }
        match msg {
            WM_TIMER if wp == feedback::TIMER => {
                self.feedback = None;
            }
            WM_NCHITTEST => return Some(HTCAPTION as isize),
            WM_SHOWWINDOW if wp == 0 => {
                self.flush_wheel(w);
                self.opacity_frame = None;
                return None;
            }
            WM_NCLBUTTONDOWN | WM_LBUTTONDOWN => {
                self.flush_wheel(w);
                self.opacity_frame = None;
                return None;
            }
            WM_EXITSIZEMOVE => {
                self.opacity_frame = None;
                KillTimer(w, POSE_TIMER);
                dispatch(w, 21)
            }
            WM_DISPLAYCHANGE | WM_SETTINGCHANGE
                if msg == WM_DISPLAYCHANGE || wp == SPI_SETWORKAREA as usize =>
            {
                let pos = self.pose(w);
                let next = self.visible_origin(Point { x: pos.x, y: pos.y });
                if (next.x, next.y) != (pos.x, pos.y) {
                    SetWindowPos(
                        w,
                        null_mut(),
                        next.x - 12,
                        next.y - 12,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                    );
                }
            }
            WM_TIMER if wp == WHEEL_FRAME => self.flush_wheel(w),
            WM_TIMER if wp == POSE_TIMER => {
                KillTimer(w, POSE_TIMER);
                self.opacity_frame = None;
                dispatch(w, 21)
            }
            WM_NCRBUTTONUP | WM_CONTEXTMENU => {
                self.flush_wheel(w);
                dispatch(w, 20)
            }
            // The image returns HTCAPTION so Windows handles native dragging.
            WM_NCLBUTTONDBLCLK | WM_LBUTTONDBLCLK | WM_CLOSE => {
                // F4 must restore the last notch even when the user closes
                // the pin before the coalesced wheel frame is presented.
                self.flush_wheel(w);
                dispatch(w, 10)
            }
            WM_MOUSEWHEEL => self.accumulate(w, (wp >> 16) as i16 as i32, lp, wp & 8 != 0),
            WM_KEYDOWN => {
                let id = mori_pin_key(
                    wp as u32,
                    GetKeyState(VK_CONTROL as i32) < 0,
                    GetKeyState(VK_MENU as i32) < 0,
                );
                if lp & (1 << 30) != 0 && matches!(id, 1 | 3 | 6 | 7 | 8 | 10) {
                    return Some(0);
                }
                if matches!(id, 1 | 3 | 6 | 7 | 8 | 10 | 12 | 13) {
                    if id == 10 {
                        self.flush_wheel(w);
                    }
                    dispatch(w, id as usize)
                } else {
                    return None;
                }
            }
            _ => return None,
        }
        Some(0)
    }
}
fn wheel_pivot_changed(old: isize, new: isize) -> bool {
    let [dx, dy] =
        [0, 16].map(|shift| ((old >> shift) as i16 as i32 - (new >> shift) as i16 as i32).abs());
    dx.max(dy) > 3
}
pub unsafe fn menu(w: HWND, device: &str, reset: Option<&'static str>) -> usize {
    let title = device.encode_utf16().collect::<Vec<_>>();
    let menu = pin_actions(title.as_ptr(), title.len(), reset) as HMENU;
    if menu.is_null() {
        return 0;
    }
    let mut pt = zeroed();
    GetCursorPos(&mut pt);
    SetForegroundWindow(w);
    let cmd = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON,
        pt.x,
        pt.y,
        0,
        w,
        null(),
    );
    DestroyMenu(menu);
    cmd as usize
}
#[test]
fn pin_entrance_and_wheel_input_are_independent_of_image_size() {
    for opacity in [40, 120, 255] {
        let values = [0., 32., 64., 108., 300.].map(|ms| arrival_alpha(opacity, ms));
        assert!(values[0] > 0 && values[0] < opacity);
        assert!(values.windows(2).all(|v| v[0] <= v[1]));
        assert_eq!(values[3], opacity);
        assert_eq!(values[4], opacity);
    }
    let xy = |x: i16, y: i16| (x as u16 as isize) | ((y as isize) << 16);
    assert!(!wheel_pivot_changed(xy(-1460, 22), xy(-1459, 24)));
    assert!(wheel_pivot_changed(xy(-1460, 22), xy(-1460, 90)));
}
#[test]
fn pin_opacity_reuses_pixels_until_idle_or_scale_change() {
    unsafe {
        let img = Image {
            size: Size { w: 180, h: 80 },
            at: Point::default(),
            bits: vec![231; 180 * 80 * 4],
        };
        let mut pin = Pinned::make(img.png().unwrap()).unwrap();
        let w = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW,
            wide("STATIC").as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            204,
            104,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!w.is_null());
        assert!(pin.first_frame(w, Point::default(), true));
        assert!(pin.arrival.is_some());
        pin.event(w, WM_LBUTTONDOWN, 0, 0);
        assert!(pin.arrival.is_none() && pin.opacity_frame.is_none());
        assert_eq!(pin.reset_label(), None);
        pin.change(w, 14, Some((-120, 0, true)));
        assert_eq!(pin.reset_label(), Some("恢复不透明\t0"));
        let dc = pin.opacity_frame.as_ref().unwrap().buffer.dc;
        pin.change(w, 14, Some((-120, 0, true)));
        assert_eq!(pin.opacity_frame.as_ref().unwrap().buffer.dc, dc);
        assert_eq!(mori_pin_view(pin.raw).opacity, 223);
        pin.event(w, WM_TIMER, POSE_TIMER, 0);
        assert!(pin.opacity_frame.is_none());
        pin.change(w, 14, Some((120, 0, true)));
        assert!(pin.opacity_frame.is_some());
        pin.change(w, 12, None);
        assert_eq!(pin.reset_label(), Some("重置大小和透明度\t0"));
        assert!(pin.opacity_frame.is_none());
        for msg in [WM_NCLBUTTONDBLCLK, WM_KEYDOWN, WM_CLOSE] {
            let before = pin.pose(w).opacity;
            pin.wheel = Some((-120, 0, true));
            pin.event(w, msg, VK_ESCAPE as usize, 0);
            assert_eq!(pin.pose(w).opacity, before - 16);
            assert!(pin.wheel.is_none());
        }
        assert_eq!(IsWindowVisible(w), 0);
        DestroyWindow(w);
    }
}

#[test]
fn oversized_clipboard_pin_fits_without_changing_the_export_or_tiny_images() {
    unsafe {
        let img = Image {
            size: Size { w: 1080, h: 2400 },
            at: Point::default(),
            bits: vec![255; 1080 * 2400 * 4],
        };
        let mut pin = Pinned::make(img.png().unwrap()).unwrap();
        let small = Size { w: 1680, h: 1000 };
        (*pin.raw).fit_first_view(small);
        let size = mori_pin_size(pin.raw);
        assert_eq!((size.w, size.h), (396, 880));
        let history::ExportImage::Pin(bytes) = pin.prepare_save().unwrap() else {
            panic!()
        };
        assert!(std::sync::Arc::ptr_eq(&bytes, &pin.png));
        assert_eq!(u32::from_be_bytes(bytes[20..24].try_into().unwrap()), 2400);
        (*pin.raw).fit_first_view(small);
        assert_eq!(mori_pin_size(pin.raw), size);
        mori_pin_change(
            pin.raw,
            6,
            Rect::default(),
            Rect::default(),
            Point::default(),
            0,
            false,
        );
        assert_eq!(mori_pin_size(pin.raw).w, 1080);
    }
}
#[test]
fn high_resolution_pin_wheels_do_not_drift_or_discard_opacity() {
    unsafe {
        let img = Image {
            size: Size { w: 321, h: 139 },
            at: Point::default(),
            bits: vec![0xff; 321 * 139 * 4],
        };
        let pin = Pinned::make(img.png().unwrap()).unwrap();
        let start = Point { x: -490, y: 200 };
        let pointer = Point { x: -242, y: 261 };
        let step = |at: Point, delta, opacity| {
            mori_pin_change(
                pin.raw,
                14,
                Rect {
                    left: at.x,
                    top: at.y,
                    right: at.x + 345,
                    bottom: at.y + 163,
                },
                Rect::default(),
                pointer,
                delta,
                opacity,
            )
        };
        let mut position = start;
        for _ in 0..120 {
            position = step(position, 1, false);
        }
        let after = position;
        for _ in 0..120 {
            position = step(position, -1, false);
        }
        assert_eq!(position, start);
        assert_eq!(mori_pin_size(pin.raw), Size { w: 321, h: 139 });
        assert_eq!(after, step(start, 120, false));
        for _ in 0..120 {
            step(after, -1, true);
        }
        assert_eq!(mori_pin_view(pin.raw).opacity, 239);
        for _ in 0..4 {
            step(after, 30, true);
        }
        assert_eq!(mori_pin_view(pin.raw).opacity, 255);
        let offset = Point {
            x: after.x + 47,
            y: after.y - 11,
        };
        let expected = mori_pin_zoom_origin(
            Point {
                x: offset.x + 12,
                y: offset.y + 12,
            },
            mori_pin_size(pin.raw),
            Size { w: 321, h: 139 },
            pointer,
        );
        assert_eq!(
            step(offset, -120, false),
            Point {
                x: expected.x - 12,
                y: expected.y - 12
            }
        );
    }
}
#[test]
fn export_uses_the_visible_orientation_at_original_resolution() {
    let (w, h) = (64, 48);
    let mut bits = vec![255u8; w * h * 4];
    for (n, p) in bits.chunks_exact_mut(4).enumerate() {
        let corner = (n % w >= w / 2) as u8 + 2 * (n / w >= h / 2) as u8;
        p[0] = 40 + 40 * corner;
        p[1] = 20;
        p[2] = 80;
    }
    let png = Image {
        size: Size {
            w: w as i32,
            h: h as i32,
        },
        at: Point::default(),
        bits,
    }
    .png()
    .unwrap();
    unsafe {
        let mut pin = Pinned::make(png).unwrap();
        let initial = pin.png.clone();
        let raw = pin.raw;
        let change = |action| {
            mori_pin_change(
                raw,
                action,
                Rect::default(),
                Rect::default(),
                Point::default(),
                -240,
                true,
            )
        };
        change(12); // display zoom
        change(14); // display opacity
        assert!(std::sync::Arc::ptr_eq(&initial, &pin.export_png().unwrap()));
        for (action, w, h, expected) in [
            (7, 48u32, 64u32, [120, 40, 160, 80]),
            (8, 48, 64, [40, 120, 80, 160]),
            (7, 64, 48, [80, 40, 160, 120]),
        ] {
            change(action);
            let (exported, fallback) = pin.prepare_copy().unwrap();
            assert!(fallback.is_some());
            let crate::todo::picture::Pixels(width, height, pixels) =
                crate::todo::picture::decode_bounded(&exported, 100, 8000).unwrap();
            assert_eq!((width, height), (w, h));
            let corners = [0, w - 1, w * (h - 1), w * h - 1];
            assert_eq!(corners.map(|i| pixels[i as usize * 4]), expected);
            assert!(pixels.chunks_exact(4).all(|px| px[3] == 255));
            assert_eq!(pin.oriented_pixels(Point::default()).unwrap().bits, pixels);
        }
        assert!(std::sync::Arc::ptr_eq(&initial, &pin.png));
    }
}
#[test]
fn pins_recover_after_removing_a_display_and_keep_their_scale() {
    let left = RECT {
        left: -2560,
        top: -1440,
        right: 0,
        bottom: -60,
    };
    let size = Size { w: 600, h: 400 };
    let kept = fit(Point { x: -1100, y: -800 }, size, left);
    assert_eq!((kept.x, kept.y), (-1100, -800));
    let moved = fit(Point { x: 1918, y: 1080 }, size, left);
    assert_eq!((moved.x, moved.y), (-600, -460));
    let main = RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1040,
    };
    let restored = fit(kept, size, main);
    assert_eq!((restored.x, restored.y), (0, 0));
    let big = fit(Point { x: -4200, y: 700 }, Size { w: 2400, h: 1900 }, main);
    assert_eq!((big.x, big.y), (-480, 0));
}
#[cfg(test)]
#[test]
fn synthetic_pin_renders_with_rotation() {
    unsafe {
        let img = Image {
            size: Size { w: 70, h: 40 },
            bits: vec![245; 70 * 40 * 4],
            at: Point::default(),
        };
        let mut pin = Pinned::make(img.png().unwrap()).unwrap();
        let test = CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!test.is_null());
        SetWindowLongPtrW(test, GWLP_USERDATA, test as isize);
        assert_eq!(
            pin.event(test, WM_NCHITTEST, 0, 0),
            Some(HTCAPTION as isize)
        );
        assert_eq!(
            pin.event(test, WM_NCLBUTTONDBLCLK, HTCAPTION as usize, 0),
            Some(0)
        );
        let mut message = zeroed();
        assert_ne!(
            PeekMessageW(&mut message, test, COMMAND, COMMAND, PM_REMOVE),
            0
        );
        assert_eq!((message.wParam, message.lParam), (10, test as isize));
        for key in [VK_R, VK_F, VK_ESCAPE] {
            pin.event(test, WM_KEYDOWN, key as usize, 1 << 30);
        }
        assert_eq!(
            PeekMessageW(&mut message, test, COMMAND, COMMAND, PM_REMOVE),
            0
        );
        DestroyWindow(test);
        mori_pin_change(
            pin.raw,
            7,
            Rect::default(),
            Rect::default(),
            Point::default(),
            0,
            false,
        );
        let size = mori_pin_size(pin.raw);
        assert_eq!((size.w, size.h), (40, 70));
        let mut rgba = vec![0; 64 * 94 * 4];
        assert!(mori_pin_draw(
            pin.raw,
            rgba.as_mut_ptr(),
            rgba.len(),
            40,
            70,
            false
        ));
        assert!(rgba.chunks_exact(4).any(|p| p[3] > 200))
    }
}
