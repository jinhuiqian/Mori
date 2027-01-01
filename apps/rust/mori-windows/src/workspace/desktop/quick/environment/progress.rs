//! Short-lived, non-activating restore feedback, also used by desktop links.
use super::*;
use crate::data::wide;
use std::{
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    sync::atomic::AtomicBool,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{LibraryLoader::GetModuleHandleW, RemoteDesktop::*, Threading::CreateMutexW},
    UI::{Controls::WM_MOUSELEAVE, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
const UPDATE: u32 = WM_APP + 0x51;
struct State {
    title: String,
    detail: String,
    done: bool,
    pressed: bool,
    hot: bool,
    step: usize,
    total: usize,
    scale: f32,
    canvas: Canvas,
    rx: mpsc::Receiver<(usize, String, bool)>,
    stop: Arc<AtomicBool>,
}
pub(super) fn draw(
    canvas: &mut Canvas,
    title: &str,
    detail: &str,
    button: &str,
    progress: Option<(usize, usize)>,
    hot: bool,
    pressed: bool,
) {
    canvas.start(0x17181e);
    canvas.gradient(r(0., 0., 344., 72.), 0x22242c, 0x191b21, 0x14151a, 0.56);
    canvas.icon("brand", 31., 34., 33., None);
    let mut width = 204.;
    if let Some((step, total)) = progress.filter(|&(_, n)| n > 0) {
        let label = format!("{step} / {total}");
        let used = canvas.measure(&label, 12., 500).ceil() + 2.;
        width -= used + 8.;
        canvas.text(r(262. - used, 9., used, 23.), &label, 12., 500, 0xa6b5ce);
        canvas.round(r(57., 60., 204., 2.5), 1.25, 0x353942);
        if step > 0 {
            canvas.round(
                r(
                    57.,
                    60.,
                    (204. * step.min(total) as f32 / total as f32).max(3.),
                    2.5,
                ),
                1.25,
                0x60e2bc,
            );
        }
    }
    canvas.text(
        r(57., if progress.is_some() { 9. } else { 12. }, width, 23.),
        title,
        14.,
        600,
        0xf5f7fc,
    );
    let failure = progress.is_none() && !detail.starts_with("已恢复");
    canvas.text(
        r(57., if progress.is_some() { 32. } else { 36. }, 208., 21.),
        detail,
        12.5,
        400,
        if failure { 0xffc197 } else { 0xb9c3d3 },
    );
    let b = r(273., 18., 59., 35.);
    canvas.round(
        b,
        10.,
        if pressed && hot {
            0x464e5c
        } else if hot {
            0x394350
        } else {
            0x2b303a
        },
    );
    canvas.rim(b, 10., 0xffffff, 0.07);
    canvas.center(
        b,
        button,
        13.,
        500,
        if button == "停止中" {
            0xacb4c1
        } else {
            0xf1f4fa
        },
    );
    canvas.finish();
}
unsafe extern "system" fn events(w: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    let ptr = GetWindowLongPtrW(w, GWLP_USERDATA) as *mut State;
    if ptr.is_null() {
        return DefWindowProcW(w, msg, wp, lp);
    }
    let s = &mut *ptr;
    let inside = || {
        let x = lp as i16 as f32 / s.scale;
        let y = (lp >> 16) as i16 as f32 / s.scale;
        (269.0..337.).contains(&x) && (12.0..60.).contains(&y)
    };
    match msg {
        WM_MOUSEACTIVATE => return MA_NOACTIVATE as isize,
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            let mut ps = zeroed();
            let dc = BeginPaint(w, &mut ps);
            let button = if s.done {
                "关闭"
            } else if s.stop.load(Ordering::Acquire) {
                "停止中"
            } else {
                "停止"
            };
            draw(
                &mut s.canvas,
                &s.title,
                &s.detail,
                button,
                (!s.done).then_some((s.step, s.total)),
                s.hot,
                s.pressed,
            );
            s.canvas.blit(dc);
            EndPaint(w, &ps);
        }
        UPDATE => {
            while let Ok((step, message, done)) = s.rx.try_recv() {
                if s.done != done {
                    s.pressed = false;
                }
                s.step = step;
                s.detail = message;
                s.done = done;
            }
            if s.done {
                SetTimer(
                    w,
                    1,
                    if s.detail.starts_with("已恢复") {
                        2200
                    } else {
                        4800
                    },
                    None,
                );
            }
            InvalidateRect(w, null(), 0);
        }
        WM_MOUSEMOVE => {
            let hot = inside() && (s.done || !s.stop.load(Ordering::Acquire));
            if hot != s.hot {
                s.hot = hot;
                if hot {
                    let mut t = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: w,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut t);
                    SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                }
                InvalidateRect(w, null(), 0);
            }
        }
        WM_SETCURSOR if s.hot => {
            SetCursor(LoadCursorW(null_mut(), IDC_HAND));
            return 1;
        }
        WM_MOUSELEAVE => {
            s.hot = false;
            InvalidateRect(w, null(), 0);
        }
        WM_LBUTTONDOWN if inside() && (s.done || !s.stop.load(Ordering::Acquire)) => {
            s.pressed = true;
            SetCapture(w);
            InvalidateRect(w, null(), 0);
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            s.pressed = false;
            InvalidateRect(w, null(), 0);
        }
        WM_LBUTTONUP => {
            let click = s.pressed && inside();
            s.pressed = false;
            if click {
                if s.done {
                    PostMessageW(w, WM_CLOSE, 0, 0);
                } else {
                    s.stop.store(true, Ordering::Release);
                    InvalidateRect(w, null(), 0);
                }
            }
            if GetCapture() == w {
                ReleaseCapture();
            }
        }
        WM_WTSSESSION_CHANGE if matches!(wp, 2 | 4 | 6 | 7) => {
            s.stop.store(true, Ordering::Release);
            PostMessageW(w, WM_CLOSE, 0, 0);
        }
        WM_TIMER | WM_CLOSE => {
            s.stop.store(true, Ordering::Release);
            DestroyWindow(w);
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(w, GWLP_USERDATA, 0);
            PostQuitMessage(0);
            return DefWindowProcW(w, msg, wp, lp);
        }
        _ => return DefWindowProcW(w, msg, wp, lp),
    }
    0
}
struct Gate(HANDLE);
impl Drop for Gate {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
pub(super) fn run(work: Work) -> Fallible<()> {
    const FAILED: &str = "无法启动工作环境。";
    unsafe {
        let gate = CreateMutexW(null(), 0, wide(r"Local\Mori.OpenEnvironment").as_ptr());
        let exists = GetLastError() == ERROR_ALREADY_EXISTS;
        if gate.is_null() {
            return Err(FAILED);
        }
        let _gate = Gate(gate);
        if exists {
            return Err("已有工作环境正在恢复。");
        }
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _com = link::gallery::Apartment::new();
        let mut pt: POINT = zeroed();
        let monitor = if GetCursorPos(&mut pt) != 0 {
            MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
        } else {
            MonitorFromWindow(null_mut(), MONITOR_DEFAULTTOPRIMARY)
        };
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut mi) == 0 {
            return Err(FAILED);
        }
        let area = mi.rcWork;
        let mut dpi = GetDpiForSystem().max(96);
        let mut dy = dpi;
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dy);
        let scale = (dpi.max(96) as f32 / 96.)
            .min((area.right - area.left) as f32 / 344.)
            .max(0.2);
        let px = |v: f32| (v * scale).round() as i32;
        let (width, height) = (px(344.), px(72.));
        let canvas =
            Canvas::panel(width, height, scale, &window::font_root()).map_err(|_| FAILED)?;
        let class = wide("Mori.Native.EnvironmentProgress");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            hInstance: GetModuleHandleW(null()),
            lpszClassName: class.as_ptr(),
            lpfnWndProc: Some(events),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            ..zeroed()
        };
        if RegisterClassExW(&wc) == 0 {
            return Err(FAILED);
        }
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let mut state = Box::new(State {
            title: work.name.clone(),
            detail: "正在准备…".into(),
            done: false,
            pressed: false,
            hot: false,
            step: 0,
            total: work.items.len(),
            scale,
            canvas,
            rx,
            stop: stop.clone(),
        });
        let w = CreateWindowExW(
            WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            class.as_ptr(),
            wide("Mori · 工作环境").as_ptr(),
            WS_POPUP,
            (area.right - px(360.)).max(area.left),
            (area.bottom - px(100.)).max(area.top),
            width,
            height,
            null_mut(),
            null_mut(),
            wc.hInstance,
            null(),
        );
        if w.is_null() {
            return Err(FAILED);
        }
        SetWindowLongPtrW(w, GWLP_USERDATA, &mut *state as *mut State as isize);
        crate::chrome::popup_corners(w, width, height, px(28.));
        if WTSRegisterSessionNotification(w, NOTIFY_FOR_THIS_SESSION) == 0 {
            DestroyWindow(w);
            return Err(FAILED);
        }
        ShowWindow(w, SW_SHOWNOACTIVATE);
        let hwnd = w as usize;
        if std::thread::Builder::new()
            .name("mori-restore".into())
            .spawn(move || {
                let _com = link::gallery::Apartment::new();
                let status = |step, detail, done| {
                    if tx.send((step, detail, done)).is_ok() {
                        PostMessageW(hwnd as _, UPDATE, 0, 0);
                    }
                };
                let result =
                    restore::run(&work, &stop, &|step, detail| status(step, detail, false))
                        .unwrap_or_else(String::from);
                status(work.items.len(), result, true)
            })
            .is_err()
        {
            DestroyWindow(w);
            return Err(FAILED);
        }
        let mut msg = zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        state.stop.store(true, Ordering::Release);
        if IsWindow(w) != 0 {
            DestroyWindow(w);
        }
    }
    Ok(())
}
