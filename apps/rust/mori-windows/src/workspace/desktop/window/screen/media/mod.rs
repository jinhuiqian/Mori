use super::*;
use mori_island::desktop::Hit;
mod controls;
mod encode;
mod preview;
mod scroll;
use crate::{capture::record::*, graphics::Buffer};
use std::{
    sync::{
        atomic::{AtomicI32, AtomicU32, Ordering},
        mpsc, Arc,
    },
    time::Duration,
};
pub const FINISHED: u32 = WM_APP + 0x762;
const UPDATED: u32 = WM_APP + 0x79e;
const FAILED: &str = "无法捕获选区，请重新框选。";
const PAUSE: u32 = 1;
const STOP: u32 = 2;
const CANCEL: u32 = 3;
#[derive(Default)]
struct Shared {
    state: AtomicU32,
    // Shared across a live switch between taskbar and floating controls.
    // 1 resumes after cancelling discard, 2 leaves a paused session paused.
    discard: AtomicU32,
    seconds: AtomicI32,
    preview: std::sync::Mutex<preview::Thumbnail>,
    sequence: AtomicU32,
    recorder: std::sync::OnceLock<std::thread::Thread>,
}
impl Shared {
    fn state(&self) -> u32 {
        self.state.load(Ordering::Acquire)
    }
    fn end(&self) -> bool {
        self.state() >= STOP
    }
    fn wake(&self) {
        if let Some(worker) = self.recorder.get() {
            worker.unpark();
        }
    }
    unsafe fn progress(&self, w: HWND, value: i32) {
        if self.seconds.swap(value, Ordering::AcqRel) != value && !w.is_null() {
            PostMessageW(w, UPDATED, 0, 0);
        }
    }
    fn control(&self, hit: Hit) {
        let phase = self.state();
        if phase >= STOP {
            return;
        }
        let confirming = self.discard.load(Ordering::Acquire) != 0;
        let started = self.seconds.load(Ordering::Acquire) >= 0;
        match hit {
            Hit::Cancel if !started => {
                self.state.store(CANCEL, Ordering::Release);
            }
            Hit::Cancel if !confirming => {
                if self
                    .state
                    .compare_exchange(phase, PAUSE, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    self.discard
                        .store(if phase == PAUSE { 2 } else { 1 }, Ordering::Release);
                }
            }
            Hit::Back if confirming => {
                if self.discard.swap(0, Ordering::AcqRel) == 1 {
                    let _ =
                        self.state
                            .compare_exchange(PAUSE, 0, Ordering::AcqRel, Ordering::Acquire);
                }
            }
            Hit::Discard if confirming => {
                let _ =
                    self.state
                        .compare_exchange(PAUSE, CANCEL, Ordering::AcqRel, Ordering::Acquire);
            }
            Hit::Stop if started && !confirming => self.stop(),
            Hit::Pause if started && !confirming => {
                let _ = self.state.compare_exchange(
                    phase,
                    phase ^ 1,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                );
            }
            _ => return,
        }
        self.wake();
    }
    fn wait(&self, ms: u64) {
        let until = Instant::now() + Duration::from_millis(ms);
        while !self.end() && Instant::now() < until {
            std::thread::sleep(
                until
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(30)),
            )
        }
    }
    fn stop(&self) {
        if self.end() {
            return;
        }
        self.sequence
            .store(unsafe { GetClipboardSequenceNumber() }, Ordering::Release);
        self.state.fetch_max(STOP, Ordering::AcqRel);
        self.wake();
    }
}
pub(super) struct Bar {
    shared: Arc<Shared>,
    canvas: Canvas,
    controls: controls::Controls,
    mode: usize,
    preview: preview::State,
    scale: f32,
}
const WIDTH: f32 = 310.;
impl Bar {
    pub(super) fn size(&self) -> Size {
        let (w, h) = self.canvas.size();
        Size { w, h }
    }
}
struct Grab {
    dc: HDC,
    buffer: Buffer,
    at: Point,
    size: Size,
    previous: [bool; 2],
    marks: Vec<Ripple>,
    start: Instant,
}
impl Drop for Grab {
    fn drop(&mut self) {
        unsafe {
            ReleaseDC(null_mut(), self.dc);
        }
    }
}
impl Grab {
    unsafe fn new(at: Point, size: Size) -> Result<Self, &'static str> {
        if cfg!(test) {
            return Err(FAILED);
        }
        let buffer = Buffer::alloc(size.w, size.h).map_err(|_| FAILED)?;
        let dc = GetDC(null_mut());
        if dc.is_null() {
            return Err(FAILED);
        }
        Ok(Self {
            dc,
            buffer,
            at,
            size,
            previous: [false; 2],
            marks: vec![],
            start: Instant::now(),
        })
    }
    unsafe fn read(&mut self, cursor: bool, ripples: bool) -> Option<&mut [u8]> {
        let Size { w, h } = self.size;
        if BitBlt(
            self.buffer.dc,
            0,
            0,
            w,
            h,
            self.dc,
            self.at.x,
            self.at.y,
            SRCCOPY | CAPTUREBLT,
        ) == 0
        {
            return None;
        }
        if ripples {
            let now = self.start.elapsed().as_millis() as u64;
            let mut p = zeroed();
            if GetCursorPos(&mut p) != 0 {
                let (x, y) = (p.x - self.at.x, p.y - self.at.y);
                for (i, key) in [VK_LBUTTON, VK_RBUTTON].iter().enumerate() {
                    let down = GetAsyncKeyState(*key as i32) < 0;
                    if down && !self.previous[i] && (0..w).contains(&x) && (0..h).contains(&y) {
                        self.marks.push(Ripple {
                            x,
                            y,
                            start_ms: now,
                            right: i == 1,
                        });
                    }
                    self.previous[i] = down
                }
            }
            self.marks.retain(|m| now - m.start_ms <= 340);
            if !self.marks.is_empty() {
                let b = self.buffer.pixels();
                mori_record_ripples(
                    b.as_mut_ptr(),
                    b.len(),
                    w,
                    h,
                    self.marks.as_ptr(),
                    self.marks.len(),
                    now,
                )
            }
        }
        if cursor {
            let mut ci: CURSORINFO = zeroed();
            ci.cbSize = size_of::<CURSORINFO>() as u32;
            if GetCursorInfo(&mut ci) != 0 && ci.flags & CURSOR_SHOWING != 0 {
                let mut info: ICONINFO = zeroed();
                if GetIconInfo(ci.hCursor, &mut info) != 0 {
                    DrawIconEx(
                        self.buffer.dc,
                        ci.ptScreenPos.x - self.at.x - info.xHotspot as i32,
                        ci.ptScreenPos.y - self.at.y - info.yHotspot as i32,
                        ci.hCursor,
                        0,
                        0,
                        0,
                        null_mut(),
                        DI_NORMAL,
                    );
                    for item in [info.hbmMask, info.hbmColor] {
                        if !item.is_null() {
                            DeleteObject(item);
                        }
                    }
                }
            }
        }
        // The long-capture path normalizes alpha only on appended rows.
        Some(self.buffer.pixels())
    }
}
struct Scaler(*mut Scale);
impl Drop for Scaler {
    fn drop(&mut self) {
        unsafe { mori_screen_scale_release(self.0) }
    }
}
struct FrameScale {
    plan: Scaler,
    output: Vec<u8>,
}
impl FrameScale {
    fn for_frame(source: Size, dest: Size) -> Result<Option<Self>, &'static str> {
        if source == dest {
            return Ok(None);
        }
        let plan = Scaler(mori_screen_scaler(source, dest));
        if plan.0.is_null() {
            return Err(FAILED);
        }
        Ok(Some(Self {
            plan,
            output: vec![0; (dest.w * dest.h * 4) as usize],
        }))
    }
    fn apply(&mut self, src: &[u8]) -> Result<&[u8], &'static str> {
        if !unsafe {
            mori_screen_scale(
                self.plan.0,
                src.as_ptr(),
                src.len(),
                self.output.as_mut_ptr(),
                self.output.len(),
            )
        } {
            return Err(FAILED);
        }
        Ok(&self.output)
    }
}
enum Completed {
    Long(Image, Option<&'static str>),
    File(PathBuf),
    Cancelled,
}
unsafe fn record(
    folder: PathBuf,
    at: Point,
    size: Size,
    gif: bool,
    countdown: bool,
    ripples: bool,
    control: &Shared,
    handle: HWND,
) -> Result<Completed, &'static str> {
    documents::safe_dir(&folder)?;
    let plan = mori_record_plan(size, gif);
    let mut sink = encode::Output::open(&folder, plan, gif)?;
    let mut scaler = FrameScale::for_frame(size, plan.frame)?;
    let _ = control.recorder.set(std::thread::current());
    let mut capture = Grab::new(at, size)?;
    for i in (1..=if countdown { 3 } else { 0 }).rev() {
        control.progress(handle, -i);
        control.wait(1000);
        if control.end() {
            return Ok(Completed::Cancelled);
        }
    }
    let delay = Duration::from_micros(plan.interval_us as u64);
    let mut last = Instant::now();
    let mut elapsed = 0;
    let deadline = if gif { 60 } else { 300 };
    loop {
        match control.state() {
            CANCEL => return Ok(Completed::Cancelled),
            STOP => break,
            PAUSE => {
                // Wake immediately for resume, finish or discard. No frame work while paused.
                std::thread::park_timeout(Duration::from_secs(1));
                last = Instant::now();
                continue;
            }
            _ => {}
        }
        let start = Instant::now();
        let tick = mori_record_tick(
            elapsed,
            start.duration_since(last).as_micros() as i64,
            plan.interval_us,
        );
        let src = capture.read(true, ripples).ok_or(FAILED)?;
        if control.state() == CANCEL {
            return Ok(Completed::Cancelled);
        }
        let pixels = if let Some(s) = scaler.as_mut() {
            s.apply(src)?
        } else {
            src
        };
        sink.push(pixels, &tick)?;
        last = start;
        elapsed += tick.delta_us;
        control.progress(handle, tick.seconds);
        if tick.seconds >= deadline {
            control.stop();
            break;
        }
        std::thread::sleep(delay.saturating_sub(start.elapsed()));
    }
    if control.state() == CANCEL || elapsed == 0 {
        return Ok(Completed::Cancelled);
    }
    sink.finish().map(Completed::File)
}
// A hollow three-pixel frame lies completely outside the captured area.
struct Border(HWND);
impl Drop for Border {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_null() {
                DestroyWindow(self.0);
            }
        }
    }
}
impl Border {
    unsafe fn show(at: Point, size: Size) -> Self {
        let name = wide("Mori.Native.CaptureBorder");
        let module = GetModuleHandleW(null());
        if GetClassInfoExW(
            module,
            name.as_ptr(),
            &mut WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                ..zeroed()
            },
        ) == 0
        {
            let brush = CreateSolidBrush(bgr(0x3479ed));
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                hbrBackground: brush,
                hInstance: module,
                lpszClassName: name.as_ptr(),
                lpfnWndProc: Some(DefWindowProcW),
                ..zeroed()
            };
            if RegisterClassExW(&class) == 0 {
                DeleteObject(brush);
                return Self(null_mut());
            }
        }
        let (w, h) = (size.w + 6, size.h + 6);
        let border = Self(CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            name.as_ptr(),
            null(),
            WS_POPUP,
            at.x - 3,
            at.y - 3,
            w,
            h,
            null_mut(),
            null_mut(),
            module,
            null(),
        ));
        if !border.0.is_null() {
            let outer = CreateRectRgn(0, 0, w, h);
            let inner = CreateRectRgn(3, 3, w - 3, h - 3);
            let ok = CombineRgn(outer, outer, inner, RGN_DIFF) > 1;
            DeleteObject(inner);
            if ok && SetWindowRgn(border.0, outer, 0) != 0 {
                ShowWindow(border.0, SW_SHOWNOACTIVATE);
            } else {
                DeleteObject(outer);
            }
        }
        border
    }
}
pub(super) struct Job {
    mode: usize,
    docked: bool,
    _border: Border,
    hwnd: HWND,
    shared: Arc<Shared>,
    rx: mpsc::Receiver<Result<Completed, &'static str>>,
    waiting: Option<Completed>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.shared.state.store(CANCEL, Ordering::Release);
        self.shared.wake();
        unsafe {
            if IsWindow(self.hwnd) != 0 {
                DestroyWindow(self.hwnd);
            }
        }
    }
}
fn selection_issue(id: usize, size: Size) -> Option<&'static str> {
    if id == 30 {
        if size.w < 96 || size.h < 120 {
            return Some("长截图选区至少需要 96 × 120 像素");
        }
        if size.w > 32768
            || size.h > 16000
            || !crate::capture::geometry::mori_capture_allowed(size.w, size.h, true)
        {
            return Some("选区过大，请缩小长截图范围");
        }
    } else {
        if size.w < 24 || size.h < 24 {
            return Some("录屏选区至少需要 24 × 24 像素");
        }
        let frame = mori_record_plan(size, id == 32).frame;
        if frame.w > 4096 || frame.h > 4096 {
            return Some("选区过高，请缩小录制范围");
        }
    }
    None
}
impl Host {
    pub(super) unsafe fn start_media(&self, w: HWND, id: usize) {
        if self.screen.job.borrow().is_some() {
            return;
        }
        let Some((at, size, countdown, ripples)) = VIEWS.with_borrow(|v| match v.get(&w) {
            Some(Surface::Pick(p)) => p.record_area(),
            _ => None,
        }) else {
            return;
        };
        if let Some(reason) = selection_issue(id, size) {
            self.capture_problem(w, reason);
            return;
        }
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        let screen = MonitorFromPoint(
            POINT {
                x: at.x + size.w / 2,
                y: at.y + size.h / 2,
            },
            MONITOR_DEFAULTTONEAREST,
        );
        if GetMonitorInfoW(screen, &mut info) == 0 {
            self.capture_problem(w, "显示器已变化，请重新框选");
            return;
        }
        let bounds = info.rcWork;
        let mut x_dpi = GetDpiForWindow(w).max(96);
        let mut y_dpi = x_dpi;
        GetDpiForMonitor(screen, MDT_EFFECTIVE_DPI, &mut x_dpi, &mut y_dpi);
        let scale = (x_dpi.max(96) as f32 / 96.)
            .min((bounds.right - bounds.left) as f32 / WIDTH)
            .max(0.1);
        let (origin, bw, bh, scale) = if id == 30 {
            let Some((origin, extent, scale)) = preview::position(at, size, bounds, scale) else {
                self.capture_problem(w, "没有足够空间显示预览，请缩小选区");
                return;
            };
            (origin, extent.w, extent.h, scale)
        } else {
            let (bw, bh) = ((WIDTH * scale).round() as i32, (44. * scale).round() as i32);
            let x = (at.x + size.w - bw).clamp(bounds.left, (bounds.right - bw).max(bounds.left));
            let y = if at.y + size.h + bh + 10 < bounds.bottom {
                at.y + size.h + 8
            } else if at.y - bh - 10 >= bounds.top {
                at.y - bh - 8
            } else {
                bounds.bottom - bh - 8
            };
            (Point { x, y }, bw, bh, scale)
        };
        let Ok(canvas) = Canvas::new(bw, bh, scale, &font_root()) else {
            self.capture_problem(w, "暂时无法显示录制控件，请重试");
            return;
        };
        let shared = Arc::new(Shared::default());
        shared
            .seconds
            .store(if countdown { -3 } else { 0 }, Ordering::Release);
        let bar = Bar {
            controls: Default::default(),
            shared: shared.clone(),
            canvas,
            mode: id,
            preview: Default::default(),
            scale,
        };
        self.screen.finish_picker(w);
        let Some(handle) = open(self.hwnd, Surface::Bar(bar), origin) else {
            self.screen_error(FAILED);
            return;
        };
        let border = Border::show(at, size);
        let (tx, rx) = mpsc::sync_channel(1);
        let owner = self.hwnd as usize;
        let target = handle as usize;
        let folder = self.screen.root.join("Recordings");
        let control = shared.clone();
        let started = std::thread::Builder::new()
            .name("mori-area-capture".into())
            .spawn(move || {
                windows_sys::Win32::Graphics::Dwm::DwmFlush();
                let result = if control.end() {
                    Ok(Completed::Cancelled)
                } else if id == 30 {
                    scroll::run(at, size, &control, target as HWND)
                } else {
                    record(
                        folder,
                        at,
                        size,
                        id == 32,
                        countdown,
                        ripples,
                        &control,
                        target as HWND,
                    )
                };
                if tx.send(result).is_ok() {
                    PostMessageW(owner as _, FINISHED, target, 0);
                }
            });
        if started.is_err() {
            DestroyWindow(handle);
            self.screen_error(FAILED);
            return;
        }
        self.screen.job.replace(Some(Job {
            mode: id,
            docked: false,
            hwnd: handle,
            rx,
            waiting: None,
            shared,
            _border: border,
        }));
    }
    pub(in super::super) unsafe fn end_media(&self, handle: HWND) {
        let mut slot = self.screen.job.borrow_mut();
        let Some(job) = slot.as_mut().filter(|j| j.hwnd == handle) else {
            return;
        };
        let state = job.shared.state();
        let result = if let Some(image) = job.waiting.take() {
            Ok(image)
        } else {
            let Ok(result) = job.rx.try_recv() else {
                return;
            };
            result
        };
        if state < STOP && !self.locked.get() {
            if let Ok(Completed::Long(_, note)) = &result {
                if let Ok(mut thumbnail) = job.shared.preview.lock() {
                    if thumbnail.h > 0 {
                        thumbnail.complete = true;
                        thumbnail.note = *note;
                        job.waiting = result.ok();
                        InvalidateRect(handle, null(), 0);
                        return;
                    }
                }
            }
        }
        let sequence = job.shared.sequence.load(Ordering::Acquire);
        slot.take();
        drop(slot);
        if state == CANCEL || self.locked.get() {
            return;
        }
        match result {
            Ok(Completed::Cancelled) => {}
            Err(e) => self.screen_error(e),
            Ok(Completed::File(path)) => {
                if sequence == 0
                    || sequence != GetClipboardSequenceNumber()
                    || !clip::copy_file_if(self.hwnd, &path, Some(sequence))
                {
                    launch(self.hwnd, &path.to_string_lossy(), true);
                }
            }
            Ok(Completed::Long(image, note)) => {
                if let Some(pick) = crop::Picker::from_long(image, note) {
                    if let Some(w) = open(
                        self.hwnd,
                        Surface::Pick(self.styled(pick)),
                        Point::default(),
                    ) {
                        self.screen.picker.set(w);
                        return;
                    }
                }
                self.screen_error("无法显示长截图。")
            }
        }
    }
}
impl Screen {
    pub(in super::super) fn recording(&self) -> Option<mori_island::desktop::Recording> {
        let slot = self.job.borrow();
        let j = slot.as_ref().filter(|j| j.mode == 31 || j.mode == 32)?;
        let phase = j.shared.state();
        Some(mori_island::desktop::Recording {
            id: j.hwnd as usize,
            gif: j.mode == 32,
            seconds: j.shared.seconds.load(Ordering::Acquire),
            paused: phase == PAUSE,
            finishing: phase >= STOP,
            confirm: j.shared.discard.load(Ordering::Acquire) != 0,
            resume: j.shared.discard.load(Ordering::Acquire) == 1,
        })
    }
    // Keep the independent controls until the native strip really presented.
    pub(in super::super) unsafe fn dock_recording(&self, show: bool) {
        let Some(mut slot) = self.job.try_borrow_mut().ok() else {
            return;
        };
        let Some(job) = slot.as_mut().filter(|j| j.mode != 30 && j.docked != show) else {
            return;
        };
        job.docked = show;
        ShowWindow(job.hwnd, if show { SW_HIDE } else { SW_SHOWNOACTIVATE });
        if !show {
            InvalidateRect(job.hwnd, null(), 0);
        }
    }
    pub(in super::super) fn control_recording(
        &self,
        recording: mori_island::desktop::Recording,
        hit: mori_island::desktop::Hit,
    ) {
        let Some(current) = self.recording() else {
            return;
        };
        if current.id != recording.id
            || current.confirm != recording.confirm
            || current.paused != recording.paused
            || (current.seconds < 0) != (recording.seconds < 0)
            || current.finishing
        {
            return;
        }
        if let Some(j) = self.job.borrow().as_ref().filter(|j| j.docked) {
            j.shared.control(hit);
        }
    }
    pub(super) fn finish_running(&self) -> bool {
        if let Some(j) = self.job.borrow().as_ref() {
            j.shared.stop();
            if j.mode == 30 {
                unsafe {
                    preview::notify_finished(j.hwnd);
                }
            }
            true
        } else {
            false
        }
    }
}
#[test]
fn invalid_media_selection_keeps_the_crop_for_adjustment() {
    for (id, w, h, ok) in [
        (30, 95, 121, false),
        (30, 96, 120, true),
        (30, 5000, 3600, false),
        (31, 24, 24, true),
        (32, 23, 25, false),
        (32, 150, 4600, false),
    ] {
        assert_eq!(selection_issue(id, Size { w, h }).is_none(), ok);
    }
}
#[test]
fn original_size_recording_does_not_allocate_a_spare_frame() {
    let s = Size { w: 1920, h: 1080 };
    assert!(FrameScale::for_frame(s, mori_record_plan(s, false).frame)
        .unwrap()
        .is_none());
    let mut scale = FrameScale::for_frame(Size { w: 100, h: 120 }, Size { w: 50, h: 60 })
        .unwrap()
        .unwrap();
    let bytes = scale.apply(&vec![255u8; 100 * 120 * 4]).unwrap();
    assert_eq!(bytes.len(), 50 * 60 * 4);
    assert!(bytes.iter().all(|v| *v == 255));
    let shared = Shared::default();
    shared.seconds.store(-2, Ordering::Release);
    shared.control(Hit::Stop);
    assert!(!shared.end());
    shared.control(Hit::Cancel);
    assert_eq!(shared.state(), CANCEL);
}
#[test]
fn island_discard_requires_current_confirmation() {
    use mori_island::desktop::Hit;
    let screen = Screen::default();
    let shared = Arc::new(Shared::default());
    let (_, rx) = mpsc::channel();
    screen.job.replace(Some(Job {
        mode: 31,
        docked: true,
        hwnd: null_mut(),
        shared: shared.clone(),
        rx,
        waiting: None,
        _border: Border(null_mut()),
    }));
    let initial = screen.recording().unwrap();
    shared.seconds.store(1, Ordering::Release);
    screen.control_recording(initial, Hit::Cancel);
    assert_eq!(shared.state(), PAUSE);
    let confirmation = screen.recording().unwrap();
    assert!(confirmation.confirm);
    screen.control_recording(initial, Hit::Discard);
    assert_eq!(shared.state(), PAUSE);
    screen.control_recording(confirmation, Hit::Back);
    assert_eq!(shared.state(), 0);
    screen.control_recording(initial, Hit::Cancel);
    screen.control_recording(screen.recording().unwrap(), Hit::Discard);
    assert_eq!(shared.state(), CANCEL);
    let floating = Shared::default();
    floating.control(Hit::Pause);
    floating.control(Hit::Cancel);
    floating.control(Hit::Back);
    assert_eq!(floating.state(), PAUSE, "a paused recording stays paused");
    floating.control(Hit::Discard);
    assert_eq!(floating.state(), PAUSE, "stale release cannot discard");
}
