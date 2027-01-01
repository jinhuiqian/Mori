//! Per-session STA-independent Win32 host. The player owns its swap chain
//! and never shares a frame pointer or an input queue with the main window.
mod gestures;
mod panel;
mod rail;
mod tools;
mod volume;
use super::{
    chrome,
    geometry::{self, Chrome, Memory},
    session::{self, Format, Session, Video},
    video::{Decoder, Media, Surface},
};
use crate::{
    data::wide,
    graphics::{r, Canvas},
};
use std::{
    cell::{Cell, RefCell},
    io,
    mem::{size_of, zeroed},
    path::PathBuf,
    ptr::{null, null_mut},
    sync::{atomic::Ordering, Arc},
    time::Instant,
};
use windows::Win32::Media::MediaFoundation::IMFSample;
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::{Com::*, LibraryLoader::GetModuleHandleW},
    UI::{
        HiDpi::*,
        Input::{Ime::*, KeyboardAndMouse::*},
        WindowsAndMessaging::*,
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tool {
    Stop,
    Move,
    Status,
    Back,
    Home,
    Recent,
    Pause,
    Audio,
    Volume,
    Quality,
    Full,
    Pin,
    Minimize,
    More,
}
#[derive(Default)]
struct Player {
    decoder: Option<Decoder>,
    last: Option<IMFSample>,
    surface: Option<Surface>,
    shown: bool,
    serial: u64,
    since: Option<Instant>,
    latency: i64,
}
struct Window {
    hint: tools::Hint,
    session: Arc<Session>,
    hwnd: HWND,
    view: HWND,
    canvas: RefCell<Option<Canvas>>,
    player: RefCell<Player>,
    memory: Cell<Memory>,
    file: PathBuf,
    size: Cell<(u32, u32)>,
    format: Cell<Format>,
    area: Cell<RECT>,
    region: Cell<Option<([i32; 8], u32, bool)>>,
    ime: Cell<Option<(i64, i64, i64)>>,
    restore_play: Cell<bool>,
    full: Cell<Option<RECT>>,
    wheel: RefCell<gestures::Wheel>,
    shortcut: Cell<Option<gestures::Shortcut>>,
    panel: RefCell<Option<panel::Panel>>,
    chrome_clock: RefCell<crate::window::FrameClock>,
    feedback: RefCell<rail::Feedback>,
    offset: Cell<f32>,
    press_lease: Cell<Option<(i64, i64, i32)>>,
    volume_remainder: Cell<i32>,
    last_volume: Cell<u8>,
    hover: Cell<Option<Tool>>,
    pressed: Cell<Option<Tool>>,
    start: Cell<Option<(f64, f64, Instant, i64)>>,
    lead: Cell<Option<(u16, (i64, i64, i64))>>,
    last_phone_press: Cell<bool>,
    ready: Cell<bool>,
    resizing: Cell<bool>,
}
pub fn spawn(session: Arc<Session>, file: PathBuf) -> io::Result<()> {
    std::thread::Builder::new()
        .name("mori-phone-window".into())
        .spawn(move || {
            unsafe {
                if CoInitializeEx(null(), COINIT_MULTITHREADED as u32) < 0 {
                    session.end();
                    return;
                }
                if let Ok(_media) = Media::init() {
                    run(session.clone(), file);
                }
                CoUninitialize();
            }
            session.end();
        })?;
    Ok(())
}
unsafe fn run(session: Arc<Session>, file: PathBuf) {
    if !session.alive() {
        return;
    }
    let class = wide("Mori.Native.Phone");
    let module = GetModuleHandleW(null());
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(dispatch),
        hInstance: module,
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        lpszClassName: class.as_ptr(),
        style: CS_DBLCLKS,
        ..zeroed()
    };
    if RegisterClassExW(&wc) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
        return;
    }
    let hwnd = CreateWindowExW(
        WS_EX_APPWINDOW,
        class.as_ptr(),
        wide("Mori · 手机投屏").as_ptr(),
        WS_POPUP | WS_CLIPCHILDREN | WS_SYSMENU | WS_MINIMIZEBOX,
        CW_USEDEFAULT,
        CW_USEDEFAULT,
        410,
        660,
        null_mut(),
        null_mut(),
        module,
        null(),
    );
    if hwnd.is_null() {
        return;
    }
    let view = CreateWindowExW(
        0,
        wide("STATIC").as_ptr(),
        null(),
        WS_CHILD | WS_DISABLED,
        0,
        0,
        1,
        1,
        hwnd,
        null_mut(),
        module,
        null(),
    );
    if view.is_null() {
        DestroyWindow(hwnd);
        return;
    }
    let memory = geometry::load(&file).unwrap_or_default();
    let win = Box::new(Window {
        hint: tools::Hint::new(hwnd),
        session: session.clone(),
        hwnd,
        view,
        memory: Cell::new(memory),
        file,
        canvas: Default::default(),
        player: Default::default(),
        area: Cell::new(zeroed()),
        region: Cell::new(None),
        format: Default::default(),
        size: Cell::new((1, 1)),
        wheel: Default::default(),
        shortcut: Cell::new(None),
        panel: Default::default(),
        chrome_clock: RefCell::new(crate::window::FrameClock::new(hwnd)),
        feedback: RefCell::new(rail::Feedback::new(crate::window::motion())),
        offset: Cell::new(0.),
        press_lease: Cell::new(None),
        volume_remainder: Cell::new(0),
        last_volume: Cell::new(80),
        hover: Cell::new(None),
        pressed: Cell::new(None),
        ime: Cell::new(None),
        restore_play: Cell::new(false),
        start: Cell::new(None),
        full: Cell::new(None),
        lead: Cell::new(None),
        last_phone_press: Cell::new(false),
        ready: Cell::new(false),
        resizing: Cell::new(false),
    });
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, (&*win as *const Window) as isize);
    if GetWindowLongPtrW(hwnd, GWLP_USERDATA) == 0 {
        DestroyWindow(hwnd);
        return;
    }
    session.hwnd.store(hwnd as usize, Ordering::Release);
    PostMessageW(hwnd, session::FRAME, 0, 0);
    let mut m = zeroed();
    while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
        // Do not enqueue a character to the phone for the space/enter
        // that accepted a local option and closed its sheet.
        if !matches!(m.message, WM_KEYDOWN | WM_SYSKEYDOWN) || !win.captures_keys() {
            TranslateMessage(&m);
        }
        DispatchMessageW(&m);
    }
    session.hwnd.store(0, Ordering::Release);
    if IsWindow(hwnd) != 0 {
        DestroyWindow(hwnd);
    }
}
unsafe extern "system" fn dispatch(w: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    let raw = GetWindowLongPtrW(w, GWLP_USERDATA) as *const Window;
    if !raw.is_null() {
        if let Some(v) = (*raw).message(msg, wp, lp) {
            return v;
        }
    }
    DefWindowProcW(w, msg, wp, lp)
}
fn point(rect: RECT, x: i32, y: i32, clamp: bool) -> Option<(f64, f64)> {
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return None;
    }
    if !clamp && (x < rect.left || y < rect.top || x >= rect.right || y >= rect.bottom) {
        return None;
    }
    Some((
        ((x - rect.left) as f64 / (rect.right - rect.left) as f64).clamp(0., 1.),
        ((y - rect.top) as f64 / (rect.bottom - rect.top) as f64).clamp(0., 1.),
    ))
}
impl Window {
    fn scale(&self) -> f64 {
        unsafe { GetDpiForWindow(self.hwnd).max(96) as f64 / 96. }
    }
    fn ratio(&self) -> f64 {
        let f = self.format.get();
        f.w.max(1) as f64 / f.h.max(1) as f64
    }
    fn client(&self) -> RECT {
        unsafe {
            let mut b = zeroed();
            GetClientRect(self.hwnd, &mut b);
            b
        }
    }
    fn monitor(&self) -> MONITORINFOEXW {
        unsafe {
            let mut info: MONITORINFOEXW = zeroed();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            GetMonitorInfoW(
                MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST),
                &mut info.monitorInfo,
            );
            info
        }
    }
    fn controls(&self) -> rail::State {
        let s = self.session.state.lock().unwrap();
        rail::State::read(
            &s,
            self.ready.get(),
            self.full.get().is_some(),
            self.memory.get().pinned != 0,
        )
    }
    fn layout(&self) -> Chrome {
        self.layout_for(self.controls()).0
    }
    fn layout_for(&self, state: rail::State) -> (Chrome, rail::Rail) {
        let b = self.client();
        let scale = self.scale();
        let mut c = geometry::mori_phone_chrome(b.right, b.bottom, scale, self.ratio(), 580);
        if self.full.get().is_some() {
            let right = (b.right - (64. * scale) as i32).max(1);
            let height = (right as f64 / self.ratio()).min(b.bottom as f64);
            let width = (height * self.ratio()).round() as i32;
            let height = height.round() as i32;
            let x = (right - width) / 2;
            let y = (b.bottom - height) / 2;
            c.body = RECT {
                left: x,
                top: y,
                right: x + width,
                bottom: y + height,
            };
            c.tools.left = right + (6. * scale) as i32;
            c.tools.right = b.right - (6. * scale) as i32;
        }
        let available = ((c.body.bottom - c.body.top) as f64 / scale) as f32;
        let rail = rail::Rail::new(available, state, self.offset.get());
        self.offset.set(rail.offset);
        let height = (rail.height as f64 * scale).round() as i32;
        if state.full {
            c.tools.top = (b.bottom - height) / 2;
        }
        c.tools.bottom = c.tools.top + height;
        (c, rail)
    }
    unsafe fn position(&self) {
        if IsIconic(self.hwnd) != 0 || self.resizing.replace(true) {
            return;
        }
        let c = self.layout();
        let full = self.full.get().is_some();
        let inset = if full {
            0
        } else {
            (6. * self.scale()).round() as i32
        };
        let b = RECT {
            left: c.body.left + inset,
            top: c.body.top + inset,
            right: c.body.right - inset,
            bottom: c.body.bottom - inset,
        };
        let (w, h) = ((b.right - b.left).max(1), (b.bottom - b.top).max(1));
        // Audio-level and editor notifications change chrome state, not the
        // video crop. Rebuilding both window regions on them causes flicker.
        let signature = (
            [
                b.left,
                b.top,
                b.right,
                b.bottom,
                c.tools.left,
                c.tools.top,
                c.tools.right,
                c.tools.bottom,
            ],
            GetDpiForWindow(self.hwnd),
            full,
        );
        if self.region.get() == Some(signature) {
            self.resizing.set(false);
            InvalidateRect(self.hwnd, null(), 0);
            return;
        }
        self.area.set(b);
        self.size.set((w as u32, h as u32));
        let positioned = SetWindowPos(
            self.view,
            null_mut(),
            b.left,
            b.top,
            w,
            h,
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
        let radius = (44. * self.scale()).round() as i32;
        let mask = if full {
            null_mut()
        } else {
            CreateRoundRectRgn(0, 0, w + 1, h + 1, radius, radius)
        };
        let shaped = (full || !mask.is_null()) && SetWindowRgn(self.view, mask, 1) != 0;
        if !shaped && !mask.is_null() {
            DeleteObject(mask);
        }
        chrome::mori_phone_region(self.hwnd, c, full as i32, 0);
        self.region
            .set((positioned != 0 && shaped).then_some(signature));
        self.resizing.set(false);
        InvalidateRect(self.hwnd, null(), 0);
    }
    unsafe fn bounds(&self, rect: RECT) {
        let order = if self.memory.get().pinned != 0 {
            HWND_TOPMOST
        } else {
            HWND_NOTOPMOST
        };
        SetWindowPos(
            self.hwnd,
            order,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_NOACTIVATE,
        );
        self.position()
    }
    unsafe fn remember(&self) {
        if self.format.get().w == 0 || self.full.get().is_some() || IsIconic(self.hwnd) != 0 {
            return;
        }
        let mut b = zeroed();
        GetWindowRect(self.hwnd, &mut b);
        let m = self.monitor();
        let saved = geometry::mori_mirror_capture_bounds(
            b,
            m.monitorInfo.rcWork,
            self.scale(),
            m.szDevice.as_ptr(),
        );
        let mut v = self.memory.get();
        if self.ratio() <= 1. {
            v.portrait = saved
        } else {
            v.landscape = saved
        }
        self.memory.set(v);
        let _ = geometry::save(&self.file, v);
    }
    unsafe fn resize_for(&self, f: Format) {
        let prior = self.format.get();
        let portrait = f.w <= f.h;
        let changed = prior.w == 0 || (prior.w <= prior.h) != portrait;
        if changed && prior.w > 0 {
            self.remember()
        }
        self.format.set(f);
        if changed && self.full.get().is_none() && IsIconic(self.hwnd) == 0 {
            let m = self.memory.get();
            let saved = if portrait { m.portrait } else { m.landscape };
            let b = geometry::mori_mirror_restore(
                self.monitor().monitorInfo.rcWork,
                self.scale(),
                self.ratio(),
                &saved,
            );
            self.bounds(b)
        } else {
            self.position()
        }
        if !cfg!(test) && IsWindowVisible(self.hwnd) == 0 {
            ShowWindow(self.hwnd, SW_SHOWNORMAL);
        }
    }
    unsafe fn full(&self) {
        if let Some(b) = self.full.take() {
            self.bounds(b)
        } else {
            self.remember();
            let mut b = zeroed();
            GetWindowRect(self.hwnd, &mut b);
            self.full.set(Some(b));
            self.bounds(self.monitor().monitorInfo.rcMonitor)
        }
    }
    fn hot(&self, x: i32, y: i32) -> Option<Tool> {
        let state = self.controls();
        let (chrome, rail) = self.layout_for(state);
        if !self.ready.get() && state.paused {
            let scale = chrome.scale as f32;
            let body = r(
                chrome.body.left as f32 / scale,
                chrome.body.top as f32 / scale,
                (chrome.body.right - chrome.body.left) as f32 / scale,
                (chrome.body.bottom - chrome.body.top) as f32 / scale,
            );
            if rail::resume_target(if state.full { body } else { body.inset(6.) }, state)
                .is_some_and(|b| b.contains(x as f32 / scale, y as f32 / scale))
            {
                return Some(Tool::Pause);
            }
        }
        rail.hit(
            (x - chrome.tools.left) as f32 / chrome.scale as f32,
            (y - chrome.tools.top) as f32 / chrome.scale as f32,
        )
    }
    unsafe fn hide_frame(&self) {
        if self.ready.get() {
            self.close_panel();
        }
        self.reset_gestures();
        self.press_lease.take();
        self.pressed.take();
        self.hover.take();
        self.hint(None);
        self.ready.set(false);
        ShowWindow(self.view, SW_HIDE);
        self.start.set(None);
        self.ime.take();
        self.lead.take();
        self.last_phone_press.set(false);
        let mut p = self.player.borrow_mut();
        p.last = None;
        p.shown = false;
    }
    unsafe fn frame(&self) -> windows::core::Result<()> {
        self.session.consume();
        let (packets, blanked) = {
            let mut s = self.session.state.lock().unwrap();
            (s.take(), s.paused || s.suspended != 0 || s.waiting > 0)
        };
        if blanked {
            self.hide_frame()
        }
        let mut changed = false;
        for packet in packets {
            match packet {
                Video::Blank => {
                    self.hide_frame();
                    self.player.borrow_mut().decoder = None;
                    changed = true
                }
                Video::Format(f) => {
                    self.resize_for(f);
                    let mut p = self.player.borrow_mut();
                    if p.surface.is_none() {
                        p.surface = Some(Surface::new(self.view)?)
                    }
                    let decoder = p.surface.as_mut().unwrap().configure(f.w, f.h, f.rate)?;
                    p.decoder = Some(decoder);
                    p.since = Some(Instant::now());
                    p.serial = 0;
                    changed = true
                }
                Video::Config(data) => {
                    if let Some(decoder) = &mut self.player.borrow_mut().decoder {
                        decoder.config = data
                    }
                }
                Video::Frame(key, pts, data) => {
                    let mut p = self.player.borrow_mut();
                    if let Some(d) = p.decoder.as_mut() {
                        if let Some(sample) = d.feed(key, pts, &data)? {
                            p.last = Some(sample);
                            changed = true;
                        }
                    }
                }
            }
        }
        if changed && !blanked {
            self.present()?
        }
        if !self.ready.get() || !changed {
            self.position()
        }
        Ok(())
    }
    unsafe fn present(&self) -> windows::core::Result<()> {
        let f = self.format.get();
        let show = {
            let mut p = self.player.borrow_mut();
            let Player {
                decoder,
                last,
                surface,
                serial,
                since,
                latency,
                shown,
            } = &mut *p;
            let (Some(d), Some(sample), Some(target)) =
                (decoder.as_ref(), last.as_ref(), surface.as_mut())
            else {
                return Ok(());
            };
            let can_show = |s: &session::State| {
                !s.paused
                    && s.suspended == 0
                    && s.waiting == 0
                    && s.format.generation == f.generation
                    && self.session.alive()
            };
            if !can_show(&self.session.state.lock().unwrap()) {
                return Ok(());
            }
            target.present(sample, d, (f.w, f.h), self.size.get())?;
            let mut s = self.session.state.lock().unwrap();
            if !can_show(&s) {
                return Ok(());
            }
            s.presented(f.generation);
            *latency = session::wall()
                .saturating_sub(
                    f.clock
                        .saturating_add(sample.GetSampleTime().unwrap_or(0) / 10000),
                )
                .clamp(0, 10000);
            *serial += 1;
            if let Some(t) = since.filter(|v| v.elapsed().as_secs_f64() >= 1.) {
                s.feedback(*latency, *serial as f64 / t.elapsed().as_secs_f64());
                *since = Some(Instant::now());
                *serial = 0;
            }
            let show = !*shown;
            *shown = true;
            show
        };
        if show {
            self.ready.set(true);
            ShowWindow(self.view, SW_SHOWNA);
            self.position();
        }
        Ok(())
    }
    unsafe fn paint(&self) {
        let b = self.client();
        if b.right <= 0 || b.bottom <= 0 {
            return;
        }
        let scale = self.scale() as f32;
        let mut store = self.canvas.borrow_mut();
        if !store
            .as_mut()
            .is_some_and(|c| c.resize_window(b.right as u32, b.bottom as u32, scale))
        {
            let fonts = crate::data::fonts();
            *store = Canvas::window(self.hwnd, b.right as u32, b.bottom as u32, scale, &fonts).ok()
        }
        let Some(c) = store.as_mut() else { return };
        let state = self.controls();
        let (layout, rail) = self.layout_for(state);
        let dip = |b: RECT| {
            r(
                b.left as f32 / scale,
                b.top as f32 / scale,
                (b.right - b.left) as f32 / scale,
                (b.bottom - b.top) as f32 / scale,
            )
        };
        let body = dip(layout.body);
        let tools = dip(layout.tools);
        c.start(0x0d0e12);
        c.gradient_round(body, 28., 0x1c1e26, 0x16171e, 0x101116, 0.5);
        c.rim(body, 28., 0xffffff, 0.14);
        if !self.ready.get() {
            rail::empty(
                c,
                if state.full { body } else { body.inset(6.) },
                state,
                self.hover.get() == Some(Tool::Pause),
                self.pressed.get() == Some(Tool::Pause),
            );
        }
        let now = Instant::now();
        let moving = {
            let mut feedback = self.feedback.borrow_mut();
            feedback.over = self.hover.get();
            feedback.pressed = self.pressed.get();
            rail.draw(c, tools, state, &mut feedback, now)
        };
        if moving {
            self.chrome_clock.borrow_mut().schedule(self.hwnd, now)
        }
        if !c.finish() {
            *store = None
        }
    }
    unsafe fn execute(&self, tool: Tool) {
        use Tool::*;
        match tool {
            Stop => {
                self.session.end();
                PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
            }
            Pin => {
                let mut mem = self.memory.get();
                mem.pinned ^= 1;
                self.memory.set(mem);
                SetWindowPos(
                    self.hwnd,
                    if mem.pinned != 0 {
                        HWND_TOPMOST
                    } else {
                        HWND_NOTOPMOST
                    },
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                self.remember();
                self.toast(if mem.pinned != 0 {
                    "已置顶投屏窗口"
                } else {
                    "已取消窗口置顶"
                });
            }
            Minimize => {
                ShowWindow(self.hwnd, SW_MINIMIZE);
            }
            Full => self.full(),
            Quality | Volume | Status | More => self.show_panel(tool),
            Move => {}
            _ => {
                let mut s = self.session.state.lock().unwrap();
                match tool {
                    Back => s.navigate("back"),
                    Home => s.navigate("home"),
                    Recent => s.navigate("recent"),
                    Pause => {
                        let on = !s.paused;
                        s.pause(on);
                        drop(s);
                        self.hide_frame();
                        self.position();
                    }
                    Audio => {
                        if s.sound_status == "permission" {
                            drop(s);
                            self.show_panel(Audio);
                            return;
                        }
                        let on = !s.audio || s.volume == 0;
                        if on && s.volume == 0 {
                            s.volume = self.last_volume.get().max(1);
                        }
                        s.sound(on);
                        drop(s);
                        self.toast(if on {
                            "已开启投屏声音"
                        } else {
                            "已静音投屏声音"
                        });
                    }

                    _ => {}
                }
            }
        }
        InvalidateRect(self.hwnd, null(), 0);
    }
    unsafe fn input(&self, msg: u32, lp: isize) -> bool {
        let x = lp as i16 as i32;
        let y = (lp >> 16) as i16 as i32;
        let tool = self.hot(x, y);
        let point = point(self.area.get(), x, y, self.start.get().is_some());
        match msg {
            WM_LBUTTONDOWN => {
                if self.shortcut.get().is_some() {
                    return true;
                }
                self.reset_gestures();
                self.hint(None);
                if tool == Some(Tool::Move) {
                    ReleaseCapture();
                    SendMessageW(self.hwnd, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
                    return true;
                }
                self.pressed.set(tool);
                self.press_lease.set(tool.map(|_| {
                    let s = self.session.state.lock().unwrap();
                    (s.epoch, s.focus, s.format.generation)
                }));
                if tool.is_some() {
                    self.hover.set(tool);
                    InvalidateRect(self.hwnd, null(), 0);
                }
                if let Some((x, y)) = point.filter(|_| tool.is_none()) {
                    let mut s = self.session.state.lock().unwrap();
                    if !s.can_input() {
                        return true;
                    }
                    self.last_phone_press.set(true);
                    self.start.set(Some((x, y, Instant::now(), s.epoch)));
                    s.pointer("down", x, y);
                    if s.format.pointer {
                        SetTimer(self.hwnd, gestures::HOLD, 100, None);
                    }
                }
                SetCapture(self.hwnd);
            }
            WM_MOUSEMOVE => {
                if self.hover.replace(tool) != tool {
                    if tool.is_some() {
                        KillTimer(self.hwnd, gestures::WHEEL);
                        self.wheel.take();
                    }
                    self.volume_remainder.set(0);
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.hwnd,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut track);
                    self.hint(None);
                    if !cfg!(test) && tool.is_some() && self.pressed.get().is_none() {
                        SetTimer(self.hwnd, tools::HINT_DELAY, 320, None);
                    }
                    InvalidateRect(self.hwnd, null(), 0);
                }
                if let (Some((x, y)), Some((_, _, _, epoch))) = (point, self.start.get()) {
                    let mut s = self.session.state.lock().unwrap();
                    if s.epoch == epoch {
                        s.pointer("move", x, y)
                    }
                }
            }
            WM_LBUTTONUP => {
                if self.shortcut.get().is_some() {
                    return true;
                }
                KillTimer(self.hwnd, gestures::HOLD);
                if let Some((x0, y0, t, epoch)) = self.start.take() {
                    let mut s = self.session.state.lock().unwrap();
                    if let Some((x, y)) = point.filter(|_| s.epoch == epoch) {
                        if s.format.pointer {
                            s.pointer("up", x, y)
                        } else {
                            s.swipe(x0, y0, x, y, t.elapsed().as_millis() as u64)
                        }
                    } else {
                        s.cancel_pointer()
                    }
                }
                let click = self.pressed.take();
                let lease = self.press_lease.take();
                if click.is_some() {
                    InvalidateRect(self.hwnd, null(), 0);
                }
                if GetCapture() == self.hwnd {
                    ReleaseCapture();
                }
                if let Some(t) = tool.filter(|v| Some(*v) == click) {
                    let current = {
                        let s = self.session.state.lock().unwrap();
                        (s.epoch, s.focus, s.format.generation)
                    };
                    if lease == Some(current) {
                        self.execute(t)
                    }
                }
            }
            _ => return false,
        };
        true
    }
    fn paste(&self) -> Result<(), &'static str> {
        let target = self.session.state.lock().unwrap().paste_target()?;
        let text = crate::workspace::desktop::paste_to_phone()?;
        self.session.state.lock().unwrap().commit_to(target, &text)
    }
    unsafe fn message(&self, msg: u32, wp: usize, lp: isize) -> Option<isize> {
        let w = self.hwnd;
        if matches!(
            msg,
            WM_MOUSEWHEEL
                | WM_MOUSEHWHEEL
                | WM_RBUTTONDOWN
                | WM_MBUTTONDOWN
                | WM_MBUTTONUP
                | WM_XBUTTONDOWN
                | WM_XBUTTONUP
                | WM_LBUTTONDBLCLK
                | WM_KEYDOWN
                | WM_SYSKEYDOWN
                | WM_CHAR
                | WM_IME_COMPOSITION
                | WM_LBUTTONDOWN
                | WM_LBUTTONUP
                | WM_RBUTTONUP
        ) && (!self.session.alive()
            || GetForegroundWindow() != w
            || GetFocus() != w
            || IsIconic(w) != 0)
        {
            return Some(0);
        }
        if msg == WM_LBUTTONDOWN {
            self.last_phone_press.set(false);
        }
        if self.panel_input(msg, wp, lp) {
            return Some(0);
        }
        match msg {
            crate::window::FRAME | WM_TIMER
                if msg == crate::window::FRAME || wp == crate::window::TIMER_FRAME =>
            {
                if self.chrome_clock.borrow_mut().take_pending() {
                    self.redraw_panel();
                    InvalidateRect(w, null(), 0);
                }
            }
            WM_TIMER if wp == tools::HINT_DELAY => {
                KillTimer(w, tools::HINT_DELAY);
                if self.pressed.get().is_none() && !self.captures_keys() {
                    self.hint(self.hover.get())
                }
            }
            WM_INITMENU => {
                self.update_system_menu(wp as HMENU);
                return None;
            }
            WM_SYSCOMMAND if wp & 0xfff0 == tools::PAUSE_COMMAND => {
                let s = self.controls();
                if self.session.alive()
                    && (s.paused || s.live)
                    && IsIconic(w) == 0
                    && GetForegroundWindow() == w
                {
                    self.close_panel();
                    self.execute(Tool::Pause)
                }
            }
            WM_RBUTTONUP
                if self.shortcut.get().is_none()
                    && self.start.get().is_none()
                    && self.hot(lp as i16 as i32, (lp >> 16) as i16 as i32) == Some(Tool::Move) =>
            {
                self.window_menu();
            }
            WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_POWERBROADCAST
                if msg == WM_DISPLAYCHANGE
                    || msg == WM_SETTINGCHANGE && wp == SPI_SETWORKAREA as usize
                    || msg == WM_POWERBROADCAST && matches!(wp, 7 | 18) =>
            {
                self.chrome_clock.borrow_mut().refresh_period(w, true);
                if let Some(saved) = self.full.get() {
                    if let Some(bounds) = crate::chrome::nearest_work(&saved)
                        .and_then(|work| crate::chrome::fit_work_area(saved, work))
                    {
                        self.full.set(Some(bounds));
                    }
                    let screen = self.monitor().monitorInfo.rcMonitor;
                    if screen.right > screen.left && screen.bottom > screen.top && IsIconic(w) == 0
                    {
                        self.bounds(screen);
                    }
                } else {
                    crate::chrome::recover_window(w);
                }
                return None;
            }
            WM_SETTINGCHANGE => {
                self.feedback.borrow_mut().motion = crate::window::motion();
                InvalidateRect(w, null(), 0);
                return None;
            }
            session::FRAME => {
                if !self.session.alive() {
                    DestroyWindow(w);
                } else if let Err(_error) = self.frame() {
                    #[cfg(test)]
                    eprintln!("present: {:?}", _error.code());
                    DestroyWindow(w);
                }
            }
            WM_ERASEBKGND => return Some(1),
            WM_PAINT => {
                let mut ps = zeroed();
                BeginPaint(w, &mut ps);
                self.paint();
                EndPaint(w, &ps);
            }
            WM_NCHITTEST => {
                let mut p = POINT {
                    x: lp as i16 as i32,
                    y: (lp >> 16) as i16 as i32,
                };
                ScreenToClient(w, &mut p);
                if self.full.get().is_none() {
                    let b = self.layout().body;
                    let gap = (6. * self.scale()).round() as i32;
                    let code = if p.x < b.left + gap {
                        if p.y < b.top + 24 {
                            HTTOPLEFT
                        } else if p.y > b.bottom - 24 {
                            HTBOTTOMLEFT
                        } else {
                            HTLEFT
                        }
                    } else if p.x > b.right - gap && p.x <= b.right {
                        if p.y < b.top + 24 {
                            HTTOPRIGHT
                        } else if p.y > b.bottom - 24 {
                            HTBOTTOMRIGHT
                        } else {
                            HTRIGHT
                        }
                    } else if p.x < b.right && p.y < b.top + gap {
                        HTTOP
                    } else if p.x < b.right && p.y > b.bottom - gap {
                        HTBOTTOM
                    } else {
                        HTCLIENT
                    };
                    return Some(code as isize);
                }
                return Some(HTCLIENT as isize);
            }
            WM_GETMINMAXINFO if lp != 0 => {
                let work = self.monitor().monitorInfo.rcWork;
                (*(lp as *mut MINMAXINFO)).ptMinTrackSize = POINT {
                    x: ((240. * self.scale()) as i32).min((work.right - work.left).max(1)),
                    y: ((295. * self.scale()) as i32).min((work.bottom - work.top).max(1)),
                }
            }
            WM_DPICHANGED if lp != 0 => {
                let proposed = *(lp as *const RECT);
                let mut monitor: MONITORINFO = zeroed();
                monitor.cbSize = size_of::<MONITORINFO>() as u32;
                if self.full.get().is_some()
                    && GetMonitorInfoW(
                        MonitorFromRect(&proposed, MONITOR_DEFAULTTONEAREST),
                        &mut monitor,
                    ) != 0
                {
                    self.bounds(monitor.rcMonitor);
                } else {
                    self.bounds(proposed);
                }
                self.chrome_clock.borrow_mut().refresh_period(w, false);
            }
            WM_EXITSIZEMOVE => {
                self.chrome_clock.borrow_mut().refresh_period(w, false);
                self.remember()
            }
            WM_SIZE => {
                if wp == SIZE_MINIMIZED as usize {
                    {
                        let mut state = self.session.state.lock().unwrap();
                        // Multiple minimize notifications must not erase the
                        // intent to resume. A manual pause always stays paused.
                        self.restore_play
                            .set(self.restore_play.get() || !state.paused);
                        state.pause(true);
                    }
                    self.hide_frame();
                    self.canvas.borrow_mut().take();
                } else {
                    if self.restore_play.take() {
                        self.session.state.lock().unwrap().pause(false)
                    }
                    self.position();
                    if self.ready.get() && !self.resizing.get() {
                        let _ = self.present();
                    }
                }
            }
            WM_ACTIVATE if wp & 0xffff == WA_INACTIVE as usize => {
                self.reset_gestures();
                self.session.state.lock().unwrap().focus(false);
                self.hint(None);
                self.pressed.take();
                self.press_lease.take();
                self.start.take();
                self.ime.take();
            }
            WM_SETFOCUS | WM_KILLFOCUS => {
                self.session.state.lock().unwrap().focus(msg == WM_SETFOCUS);
                if msg == WM_KILLFOCUS {
                    self.reset_gestures();
                    self.hint(None);
                    self.press_lease.take();
                    self.ime.take();
                    self.lead.take();
                    self.start.take();
                    self.pressed.take();
                }
                InvalidateRect(w, null(), 0);
            }
            windows_sys::Win32::UI::Controls::WM_MOUSELEAVE => {
                self.hover.take();
                KillTimer(self.hwnd, gestures::WHEEL);
                self.wheel.take();
                self.volume_remainder.set(0);
                self.hint(None);
                InvalidateRect(w, null(), 0);
            }
            WM_LBUTTONDBLCLK => {
                // A rapid second press after dismissing a panel or resuming
                // must not land in newly revealed phone content.
                if self.last_phone_press.take()
                    && self
                        .hot(lp as i16 as i32, (lp >> 16) as i16 as i32)
                        .is_none()
                {
                    self.input(WM_LBUTTONDOWN, lp);
                }
            }
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP => {
                self.input(msg, lp);
            }
            WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_XBUTTONDOWN
            | WM_XBUTTONUP => {
                self.shortcut_button(msg, wp, lp);
                if matches!(msg, WM_XBUTTONDOWN | WM_XBUTTONUP) {
                    return Some(1);
                }
            }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => self.scroll(msg, wp, lp),
            WM_TIMER if matches!(wp, gestures::WHEEL | gestures::HOLD) => {
                if !self.session.alive()
                    || GetForegroundWindow() != w
                    || GetFocus() != w
                    || IsIconic(w) != 0
                {
                    self.reset_gestures();
                } else if wp == gestures::WHEEL {
                    self.flush_scroll();
                } else if GetCapture() != w
                    || !self.start.get().is_some_and(|(_, _, _, epoch)| {
                        self.session.state.lock().unwrap().hold_pointer(epoch)
                    })
                {
                    KillTimer(w, gestures::HOLD);
                }
            }
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                self.reset_gestures();
                self.start.take();
                self.pressed.take();
                self.press_lease.take();
                self.session.state.lock().unwrap().cancel_pointer();
                InvalidateRect(self.hwnd, null(), 0);
                if msg == WM_CANCELMODE {
                    return None;
                }
            }
            WM_IME_STARTCOMPOSITION => {
                self.ime
                    .set(self.session.state.lock().unwrap().editor_lease());
                return None;
            }
            WM_IME_ENDCOMPOSITION => {
                self.ime.take();
                return None;
            }
            WM_SYSKEYDOWN if self.alt_key(wp as u16, lp) => {}
            WM_KEYDOWN => {
                if self.ime.get().is_some() {
                    return None;
                }
                let shift = GetKeyState(VK_SHIFT as i32) < 0;
                let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
                match wp as u16 {
                    VK_ESCAPE if self.full.get().is_some() => self.full(),
                    VK_F11 => self.full(),
                    VK_ESCAPE => self.execute(Tool::Back),
                    VK_V if ctrl => {
                        if lp & (1 << 30) == 0 {
                            if let Err(note) = self.paste() {
                                self.toast(note)
                            }
                        }
                    }
                    VK_A if ctrl => {
                        self.session
                            .state
                            .lock()
                            .unwrap()
                            .edit("select_all", "", "", false, false)
                    }
                    VK_RETURN => self
                        .session
                        .state
                        .lock()
                        .unwrap()
                        .edit("enter", "", "", shift, ctrl),
                    key => {
                        let name = match key {
                            VK_BACK => "backspace",
                            VK_DELETE => "delete",
                            VK_LEFT => "left",
                            VK_RIGHT => "right",
                            VK_UP => "up",
                            VK_DOWN => "down",
                            VK_HOME => "home",
                            VK_END => "end",
                            VK_TAB => "tab",
                            _ => return None,
                        };
                        self.session
                            .state
                            .lock()
                            .unwrap()
                            .edit("key", "", name, shift, ctrl)
                    }
                }
            }
            WM_CHAR if wp >= 32 && wp != 127 => {
                if self.ime.get().is_some() {
                    return Some(0);
                }
                let ch = wp as u16;
                let prior = self.lead.take();
                let mut state = self.session.state.lock().unwrap();
                let Some(target) = state.editor_lease() else {
                    return Some(0);
                };
                if (0xd800..=0xdbff).contains(&ch) {
                    self.lead.set(Some((ch, target)));
                } else if (0xdc00..=0xdfff).contains(&ch) {
                    if let Some((hi, owner)) = prior.filter(|v| v.1 == target) {
                        if let Ok(s) = String::from_utf16(&[hi, ch]) {
                            let _ = state.commit_to(owner, &s);
                        }
                    }
                } else if let Some(value) = char::from_u32(ch as u32) {
                    let mut buf = [0; 4];
                    let _ = state.commit_to(target, value.encode_utf8(&mut buf));
                }
            }
            WM_IME_COMPOSITION if lp as u32 & GCS_RESULTSTR != 0 => {
                let Some(target) = self.ime.get() else {
                    return Some(0);
                };
                let ime = ImmGetContext(w);
                if !ime.is_null() {
                    let n = ImmGetCompositionStringW(ime, GCS_RESULTSTR, null_mut(), 0);
                    if n > 0 && n <= 8192 && n % 2 == 0 {
                        let mut raw = vec![0u16; n as usize / 2];
                        if ImmGetCompositionStringW(
                            ime,
                            GCS_RESULTSTR,
                            raw.as_mut_ptr().cast(),
                            n as u32,
                        ) == n
                        {
                            if let Ok(s) = String::from_utf16(&raw) {
                                let _ = self.session.state.lock().unwrap().commit_to(target, &s);
                            }
                        }
                    }
                    ImmReleaseContext(w, ime);
                }
            }
            WM_CLOSE => {
                self.remember();
                DestroyWindow(w);
            }
            WM_DESTROY => {
                self.chrome_clock.borrow_mut().cancel(w);
                self.session.end();
                PostQuitMessage(0);
            }
            WM_NCDESTROY => {
                SetWindowLongPtrW(w, GWLP_USERDATA, 0);
                return None;
            }
            _ => return None,
        }
        Some(0)
    }
}
