//! Native Win32 translation window. Delegate calls are made only after
//! releasing window state. No OS clipboard or network service is opened here.
use super::super::{badge::monitor, mori_selection_position, Area as WorkArea, Position};
use super::{
    layout::{Fonts, Layout, Section},
    model::*,
    paint::{Animation, Scene},
};
use std::{
    cell::RefCell,
    collections::HashMap,
    panic::{catch_unwind, AssertUnwindSafe},
    ptr::{null, null_mut},
    rc::Rc,
    slice,
    sync::OnceLock,
    time::Instant,
};
use windows_sys::{
    w,
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{Controls::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

const CLASS: *const u16 = w!("MoriTranslationCard");
const FRAME: usize = 1;
const EDGE: usize = 2;
const CONFIRM_BLUR: usize = 3;
const BLUR: u32 = WM_APP + 0x317;
type Listener = extern "C" fn(isize, u32, i32, i32, i32);

thread_local! {
    static WINDOWS:RefCell<HashMap<isize,Rc<RefCell<Window>>>>=RefCell::new(HashMap::new());
}

struct Signal {
    hwnd: isize,
    ticket: u32,
    listen: Listener,
    event: i32,
    from: i32,
    to: i32,
}
impl Signal {
    fn send(self) {
        (self.listen)(self.hwnd, self.ticket, self.event, self.from, self.to);
    }
}

struct Tooltips {
    hwnd: HWND,
    labels: Vec<Vec<u16>>,
}

impl Tooltips {
    fn new(parent: HWND, layout: &Layout, dpi: f64, snapshot: &Snapshot) -> Option<Self> {
        if !layout
            .buttons
            .iter()
            .any(|(id, _)| !snapshot.value(field::HINT, *id).is_empty())
        {
            return None;
        }
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                TOOLTIPS_CLASSW,
                null(),
                WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                parent,
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            )
        };
        if hwnd.is_null() {
            return None;
        }
        let mut result = Self {
            hwnd,
            labels: Vec::new(),
        };
        for &(id, rect) in &layout.buttons {
            let hint = snapshot.value(field::HINT, id);
            if hint.is_empty() {
                continue;
            }
            let mut chars = hint.to_vec();
            chars.push(0);
            let device = |v: f32| (v as f64 * dpi).round() as i32;
            unsafe {
                let info = TTTOOLINFOW {
                    cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
                    hwnd: parent,
                    uFlags: TTF_SUBCLASS,
                    uId: id as usize,
                    rect: RECT {
                        left: device(rect.x),
                        top: device(rect.y),
                        right: device(rect.x + rect.w),
                        bottom: device(rect.y + rect.h),
                    },
                    lpszText: chars.as_mut_ptr(),
                    ..std::mem::zeroed()
                };
                SendMessageW(hwnd, TTM_ADDTOOLW, 0, &info as *const _ as isize);
            }
            result.labels.push(chars);
        }
        Some(result)
    }
}
impl Drop for Tooltips {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(self.hwnd) != 0 {
                DestroyWindow(self.hwnd);
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Drag {
    Text(usize),
    Thumb(Area, f32),
}

struct Current {
    data: Snapshot,
    layout: Layout,
    scene: Scene,
    fonts: Fonts,
    view: View,
    pos: Position,
    work: WorkArea,
    opened: Instant,
    // Above a selection, grow upward. A manual move or pin releases it.
    bottom: Option<f64>,
    pending_height: Option<f32>,
    painted: std::cell::Cell<Option<Animation>>,
    busy: Instant,
    result: Option<Instant>,
    smile: Option<Instant>,
    drag: Option<Drag>,
    edge: Option<(f32, f32)>,
    moving: bool,
    tracking: bool,
    hints: Option<Tooltips>,
}

fn same_command(old: &Snapshot, new: &Snapshot, id: i32) -> bool {
    if id <= 0 || old.ticket != new.ticket || old.mode != new.mode {
        return false;
    }
    if id == action::HIDE {
        return true;
    }
    if id == action::PIN {
        return old.has(PINNED) == new.has(PINNED);
    }
    if old.get(field::SOURCE) != new.get(field::SOURCE) {
        return false;
    }
    if (action::LANGUAGE..action::LANGUAGE + 4).contains(&id) {
        // Never convert a held language press into its new neighbour
        // during a service change that reflows the available choices.
        return old.target == new.target
            && !new.has(unavailable_target(id - action::LANGUAGE))
            && (0..4).all(|i| old.has(unavailable_target(i)) == new.has(unavailable_target(i)));
    }
    if id == action::SOURCE {
        return true;
    }
    if old.target != new.target {
        return false;
    }
    match id {
        action::COPY => {
            old.get(field::RESULT) == new.get(field::RESULT)
                && old.has(HAS_PAIRS) == new.has(HAS_PAIRS)
                && !new.has(DISABLED)
        }
        action::ORIGINAL => true,
        action::SERVICE => old.has(MENU) == new.has(MENU) && !new.has(DISABLED),
        action::RETRY => {
            old.get(field::ERROR) == new.get(field::ERROR) && !new.has(BUSY | GUIDANCE)
        }
        action::INSTALL | action::LICENSE | action::MODEL => {
            !new.has(DISABLED)
                && old.value(field::OPTION, id) == new.value(field::OPTION, id)
                && !new.value(field::OPTION, id).is_empty()
        }
        action::PROVIDER..=31 => {
            // The missing-model card also offers Google directly. Progress
            // notifications must not cancel a click between press and release.
            old.has(MENU) == new.has(MENU)
                && !new.has(DISABLED)
                && !new.value(field::OPTION, id).is_empty()
                && old.value(field::OPTION, id) == new.value(field::OPTION, id)
        }
        _ => false,
    }
}
fn advance_caret(data: &Snapshot, paired: bool, caret: usize, len: usize, right: bool) -> usize {
    let mut pos = if right {
        caret.saturating_add(1).min(len)
    } else {
        caret.saturating_sub(1)
    };
    let unit = if paired {
        data.pairs()
            .find_map(|f| f.text.get(pos.checked_sub(f.id as usize)?))
    } else {
        data.get(field::RESULT).get(pos)
    };
    if pos > 0 && pos < len && unit.is_some_and(|c| matches!(*c, 0xdc00..=0xdfff)) {
        if right {
            pos += 1
        } else {
            pos -= 1
        }
    }
    pos
}
impl Current {
    fn edge_stop(&mut self, hwnd: HWND) {
        if self.edge.take().is_some() {
            unsafe {
                KillTimer(hwnd, EDGE);
            }
        }
    }
    fn edge_tick(&mut self) -> bool {
        let (Some(Drag::Text(anchor)), Some((x, y)), Some(section)) =
            (self.drag, self.edge, self.layout.section(Area::Output))
        else {
            return false;
        };
        let before = self.view.result_scroll;
        let overflow = y - y.clamp(section.rect.y, section.rect.y + section.rect.h);
        self.view.set_scroll(
            Area::Output,
            before + (overflow * 0.4).clamp(-19., 19.),
            section.limit(),
        );
        if before == self.view.result_scroll {
            return false;
        }
        self.view.selection = Some((anchor, section.hit_position(x, y, self.view.result_scroll)));
        true
    }
    fn create(hwnd: HWND, data: Snapshot, mut anchor: POINT) -> Option<Self> {
        if !data.has(ANCHORED) {
            // This is the existing explicit OCR popup placement, which
            // follows the monitor containing the cursor, not pointer tracking.
            if unsafe { GetCursorPos(&mut anchor) } == 0 {
                return None;
            }
        }
        let (dpi, work) = monitor(anchor)?;
        let mut fonts = Fonts::new()?;
        let view = View::default();
        let layout = Layout::build(&data, &view, &mut fonts)?;
        let pos = mori_selection_position(
            if data.has(ANCHORED) { 1 } else { 2 },
            work,
            anchor.x as f64 / dpi,
            anchor.y as f64 / dpi,
            layout.width as f64,
            layout.height as f64,
        );
        let scene = Scene::new(&layout, dpi)?;
        let hints = Tooltips::new(hwnd, &layout, dpi, &data);
        let opened = Instant::now();
        let bottom = pos.y + layout.height as f64;
        let bottom = (data.has(ANCHORED) && !data.has(PINNED) && bottom <= anchor.y as f64 / dpi)
            .then_some(bottom);
        let result = data.has(REVEAL_RESULT).then_some(opened);
        let smile = (data.translation() && data.has(CAN_COPY)).then_some(opened);
        Some(Self {
            data,
            view,
            layout,
            scene,
            fonts,
            pos,
            work,
            opened,
            bottom,
            pending_height: None,
            painted: Default::default(),
            busy: opened,
            result,
            smile,
            drag: None,
            edge: None,
            moving: false,
            tracking: false,
            hints,
        })
    }

    fn rebuild(&mut self, hwnd: HWND, dpi: f64) -> Option<()> {
        let layout =
            Layout::build_with_space(&self.data, &self.view, &mut self.fonts, self.pending_height)?;
        if !self.scene.fits(&layout, dpi) {
            self.scene = Scene::new(&layout, dpi)?;
        }
        self.pos = mori_selection_position(
            3,
            self.work,
            self.pos.x,
            self.bottom
                .map_or(self.pos.y, |edge| edge - layout.height as f64),
            layout.width as f64,
            layout.height as f64,
        );
        for area in [Area::Source, Area::Output] {
            let limit = layout.section(area).map_or(0.0, Section::limit);
            self.view.set_scroll(area, self.view.scroll(area), limit);
        }
        self.hints = None;
        self.hints = Tooltips::new(hwnd, &layout, dpi, &self.data);
        self.layout = layout;
        Some(())
    }

    fn update(&mut self, hwnd: HWND, data: Snapshot) -> Option<()> {
        let now = Instant::now();
        if data.has(BUSY) && !self.data.has(BUSY) {
            self.busy = now;
        }
        // A cold translation replaces the placeholder once. A warm hit
        // should be immediately legible, and extending a partial result
        // should not fade the lines the user is already reading.
        let first_result = self.data.has(BUSY)
            && self.data.get(field::RESULT).is_empty()
            && data.has(CAN_COPY)
            && !data.get(field::RESULT).is_empty()
            && now.saturating_duration_since(self.busy).as_millis() >= 120;
        if data.has(REVEAL_RESULT) || first_result {
            self.result = Some(now);
        }
        if data.translation() && data.has(CAN_COPY) && !self.data.has(CAN_COPY) {
            self.smile = Some(now);
        }
        if data.has(BUSY) || !data.get(field::ERROR).is_empty() {
            self.smile = None;
            self.result = None;
        }
        let same_source = self.data.ticket == data.ticket
            && self.data.mode == data.mode
            && self.data.get(field::SOURCE) == data.get(field::SOURCE);
        if !same_source {
            self.view.expanded = false;
            self.view.reading_source = false;
            self.view.source_scroll = 0.;
        }
        // A completed translation may include aligned bilingual segments.
        // Preserve the current reading and selection offsets when possible.
        let pairs = self.view.expanded
            && self.layout.expandable
            && data.has(HAS_PAIRS)
            && !self.view.reading_source;
        if !same_source
            || self.data.target != data.target
            || !data
                .get(field::RESULT)
                .starts_with(self.data.get(field::RESULT))
            || self.layout.pairs != pairs
            || pairs
                && !self
                    .data
                    .pairs()
                    .map(|v| (v.tag, v.id, &v.text))
                    .eq(data.pairs().map(|v| (v.tag, v.id, &v.text)))
        {
            self.view.selection = None;
            self.view.result_scroll = 0.0;
            self.edge_stop(hwnd);
            self.drag = None;
        }
        let pressed = self.view.pressed;
        let preserve = same_command(&self.data, &data, pressed);
        self.pending_height = if same_source && data.has(BUSY) && data.get(field::RESULT).is_empty()
        {
            self.layout
                .section(Area::Output)
                .map(|s| s.rect.h)
                .or(self.pending_height)
        } else {
            None
        };
        if data.has(PINNED) {
            self.bottom = None;
        }
        self.data = data;
        self.rebuild(hwnd, self.scene.dpi)?;
        if !preserve || !self.layout.buttons.iter().any(|v| v.0 == pressed) {
            self.view.pressed = 0;
        }
        Some(())
    }

    fn frame(&self, now: Instant) -> (Animation, u8, u32) {
        let ms = |when: Instant| now.saturating_duration_since(when).as_secs_f32() * 1000.0;
        let ease = |t: f32| {
            let p = 1.0 - t.clamp(0.0, 1.0);
            1.0 - p * p * p
        };
        if !self.data.has(MOTION) {
            return (
                Animation {
                    skeleton: 1.0,
                    output: 1.0,
                    eyes: 0,
                },
                255,
                0,
            );
        }
        let entry = ms(self.opened);
        let out = self.result.map_or(111., ms);
        let mut wake = if entry < 115.0 || out < 110.0 { 16 } else { 0 };
        let mut eyes = 0;
        let mut skeleton = 1.0;
        if self.data.has(BUSY) {
            let age = ms(self.busy);
            if self.data.translation() {
                let phase = (age / 360.0) as i32;
                eyes = if phase == 0 {
                    0
                } else if phase % 2 == 1 {
                    2
                } else {
                    1
                };
                if wake == 0 {
                    wake = (360.0 - age % 360.0).ceil() as u32;
                }
            }
            if self.data.translation() && self.data.get(field::RESULT).is_empty() {
                skeleton = 0.28 + 0.44 * (1.0 - (age % 1160.0 / 580.0 - 1.0).abs());
                // Past the entrance, only the very low contrast placeholders
                // change. Do not repaint the entire layered window at 60 Hz
                // while an online service is still waiting for a reply.
                if wake == 0 || wake > 40 {
                    wake = 40;
                }
            }
        } else if let Some(at) = self.smile {
            let remaining = 680.0 - ms(at);
            if remaining > 0.0 {
                eyes = 3;
                if wake == 0 {
                    wake = remaining.ceil() as u32;
                }
            }
        }
        (
            Animation {
                skeleton,
                output: 0.80 + 0.20 * ease(out / 110.0),
                eyes,
            },
            (194.0 + 61.0 * ease(entry / 115.0)).round() as u8,
            wake,
        )
    }

    fn paint(&self, hwnd: HWND) -> bool {
        self.present_frame(hwnd, false)
    }
    fn present_frame(&self, hwnd: HWND, timer: bool) -> bool {
        if self.moving {
            return true;
        }
        let (animation, alpha, wake) = self.frame(Instant::now());
        if !timer || self.painted.get() != Some(animation) {
            if !self.scene.render(&self.layout, &self.view, &animation) {
                return false;
            }
            self.painted.set(Some(animation));
        }
        let dpi = self.scene.dpi;
        if !self.scene.board.image.present(
            hwnd,
            (self.pos.x * dpi).round() as i32,
            (self.pos.y * dpi).round() as i32,
            alpha,
        ) {
            return false;
        }
        unsafe {
            if wake == 0 {
                KillTimer(hwnd, FRAME);
            } else {
                SetTimer(hwnd, FRAME, wake, None);
            }
        }
        true
    }

    fn point(&self, lp: LPARAM, screen: bool) -> (f32, f32) {
        let dx = (lp as i16) as f64;
        let dy = ((lp >> 16) as i16) as f64;
        let dpi = self.scene.dpi;
        if screen {
            (
                (dx / dpi - self.pos.x) as f32,
                (dy / dpi - self.pos.y) as f32,
            )
        } else {
            ((dx / dpi) as f32, (dy / dpi) as f32)
        }
    }
}

struct Window {
    hwnd: HWND,
    listener: Listener,
    current: Option<Current>,
    pending: Option<Snapshot>,
    ticket: u32,
}

impl Window {
    fn signal(&self, event: i32, from: i32, to: i32) -> Signal {
        Signal {
            hwnd: self.hwnd as isize,
            ticket: self.ticket,
            listen: self.listener,
            event,
            from,
            to,
        }
    }

    fn hide(&mut self) {
        self.pending = None;
        self.current = None;
        unsafe {
            KillTimer(self.hwnd, FRAME);
            KillTimer(self.hwnd, EDGE);
            KillTimer(self.hwnd, CONFIRM_BLUR);
            if GetCapture() == self.hwnd {
                ReleaseCapture();
            }
            ShowWindow(self.hwnd, SW_HIDE);
        }
    }

    fn commit(&mut self, ticket: u32, anchor: POINT) -> Option<bool> {
        let data = self.pending.take()?;
        if data.ticket != ticket {
            return None;
        }
        let first = data.has(FIRST);
        if first {
            unsafe {
                KillTimer(self.hwnd, EDGE);
                KillTimer(self.hwnd, CONFIRM_BLUR);
            }
            self.current = None;
            self.ticket = ticket;
            self.current = Some(Current::create(self.hwnd, data, anchor)?);
        } else {
            if ticket != self.ticket {
                return None;
            }
            self.current.as_mut()?.update(self.hwnd, data)?;
        }
        if !self.current.as_ref()?.paint(self.hwnd) {
            return None;
        }
        Some(first)
    }

    fn redraw(&mut self) -> Option<Signal> {
        if self.current.as_ref().is_some_and(|v| !v.paint(self.hwnd)) {
            self.hide();
            return Some(self.signal(action::FALLBACK, 0, 0));
        }
        None
    }

    fn activate(&mut self, id: i32) -> Option<Signal> {
        let v = self.current.as_mut()?;
        if id == action::HIDE {
            self.hide();
        } else if id == action::COPY && v.view.selected().is_some() {
            return self.copy();
        } else if id == action::SOURCE {
            if !v.layout.expandable {
                return None;
            }
            v.view.expanded = !v.view.expanded;
            v.view.reading_source = v.view.expanded && !v.data.has(HAS_PAIRS);
            v.view.source_scroll = 0.0;
            v.view.result_scroll = 0.0;
            v.view.selection = None;
            if v.rebuild(self.hwnd, v.scene.dpi).is_none() {
                self.hide();
                return Some(self.signal(action::FALLBACK, 0, 0));
            }
            return self.redraw();
        }
        Some(self.signal(id, 0, 0))
    }

    fn copy(&self) -> Option<Signal> {
        let v = self.current.as_ref()?;
        if let Some((start, end)) = v.view.selected() {
            return Some(self.signal(
                if v.layout.pairs {
                    action::COPY_PAIR
                } else {
                    action::COPY
                },
                start as i32,
                end as i32,
            ));
        }
        v.data
            .has(CAN_COPY)
            .then(|| self.signal(action::COPY, 0, 0))
    }

    fn mouse(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<Signal> {
        let v = self.current.as_mut()?;
        let (x, y) = v.point(lp, msg == WM_MOUSEWHEEL);
        let button = v.layout.hit(x, y);
        if msg == WM_MOUSELEAVE {
            v.tracking = false;
            if v.view.hover == 0 {
                return None;
            }
            v.view.hover = 0;
            return self.redraw();
        }
        if msg == WM_MOUSEWHEEL {
            let dy = ((wp >> 16) as i16) as f32 / 120.0;
            let area = if v
                .layout
                .section(Area::Source)
                .is_some_and(|s| s.rect.hit(x, y) && s.limit() > 0.0)
            {
                Area::Source
            } else {
                Area::Output
            };
            if let Some(section) = v.layout.section(area) {
                let before = v.view.scroll(area);
                let next = before - dy * 54.0;
                v.view.set_scroll(area, next, section.limit());
                if before == v.view.scroll(area) {
                    return None;
                }
                return self.redraw();
            }
            return None;
        }
        if msg == WM_MOUSEMOVE {
            if !v.tracking {
                let mut track = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: self.hwnd,
                    dwHoverTime: 0,
                };
                v.tracking = unsafe { TrackMouseEvent(&mut track) } != 0;
            }
            if let Some(drag) = v.drag {
                match drag {
                    Drag::Text(anchor) => {
                        if let Some(s) = v.layout.section(Area::Output) {
                            let out = y < s.rect.y && v.view.result_scroll > 0.
                                || y > s.rect.y + s.rect.h && v.view.result_scroll < s.limit();
                            if out {
                                if v.edge.is_some()
                                    || unsafe { SetTimer(self.hwnd, EDGE, 16, None) } != 0
                                {
                                    v.edge = Some((x, y));
                                }
                            } else if v.edge.take().is_some() {
                                unsafe {
                                    KillTimer(self.hwnd, EDGE);
                                }
                            }
                            let p = s.hit_position(x, y, v.view.result_scroll);
                            v.view.selection = Some((anchor, p));
                        }
                    }
                    Drag::Thumb(area, offset) => {
                        if let Some(s) = v.layout.section(area) {
                            if let Some(thumb) = s.thumb(&v.view) {
                                let track = s.track();
                                let next = (y - offset - track.y) / (track.h - thumb.h).max(1.0)
                                    * s.limit();
                                v.view.set_scroll(area, next, s.limit());
                            }
                        }
                    }
                }
                return self.redraw();
            }
            let text = v
                .layout
                .section(Area::Output)
                .is_some_and(|s| s.rect.hit(x, y));
            let cursor = if button > 0 {
                IDC_HAND
            } else if text {
                IDC_IBEAM
            } else {
                IDC_ARROW
            };
            unsafe {
                SetCursor(LoadCursorW(null_mut(), cursor));
            }
            if v.view.hover == button {
                return None;
            }
            v.view.hover = button;
            return self.redraw();
        }
        if msg == WM_LBUTTONDOWN || msg == WM_LBUTTONDBLCLK {
            v.view.keyboard = 0;
            v.view.pressed = 0;
            for area in [Area::Source, Area::Output] {
                if let Some(s) = v.layout.section(area) {
                    if let Some(thumb) = s.thumb(&v.view) {
                        let rail = s.track();
                        if x >= rail.x - 3.
                            && x < rail.x + rail.w + 5.
                            && (rail.y..rail.y + rail.h).contains(&y)
                        {
                            if (thumb.y..thumb.y + thumb.h).contains(&y) {
                                v.drag = Some(Drag::Thumb(area, y - thumb.y));
                                unsafe {
                                    SetCapture(self.hwnd);
                                }
                            } else {
                                let delta = if y < thumb.y { -s.rect.h } else { s.rect.h };
                                v.view
                                    .set_scroll(area, v.view.scroll(area) + delta, s.limit());
                            }
                            return self.redraw();
                        }
                    }
                }
            }
            if let Some(s) = v.layout.section(Area::Output).filter(|s| s.rect.hit(x, y)) {
                let p = s.hit_position(x, y, v.view.result_scroll);
                let anchor = if unsafe { GetKeyState(VK_SHIFT as i32) } < 0 {
                    v.view.selection.map_or(p, |s| s.0)
                } else {
                    p
                };
                if msg == WM_LBUTTONDBLCLK {
                    v.view.selection = Some(word(&v.data, v.layout.pairs, p));
                } else {
                    v.view.selection = Some((anchor, p));
                    v.drag = Some(Drag::Text(anchor));
                    unsafe {
                        SetCapture(self.hwnd);
                    }
                }
                return self.redraw();
            }
            if button > 0 {
                v.view.pressed = button;
                unsafe {
                    SetCapture(self.hwnd);
                }
                return self.redraw();
            }
        }
        if msg == WM_LBUTTONUP {
            let pressed = std::mem::take(&mut v.view.pressed);
            if let Some(Drag::Text(anchor)) = v.drag {
                if let Some(section) = v.layout.section(Area::Output) {
                    v.view.selection =
                        Some((anchor, section.hit_position(x, y, v.view.result_scroll)));
                }
            }
            v.edge_stop(self.hwnd);
            v.drag = None;
            unsafe {
                if GetCapture() == self.hwnd {
                    ReleaseCapture();
                }
            }
            if pressed > 0 && button == pressed {
                return self.activate(pressed);
            }
            return self.redraw();
        }
        None
    }

    fn key(&mut self, key: u16) -> Option<Signal> {
        let v = self.current.as_mut()?;
        let ctrl = unsafe { GetKeyState(VK_CONTROL as i32) < 0 };
        let shift = unsafe { GetKeyState(VK_SHIFT as i32) < 0 };
        match key {
            VK_ESCAPE => {
                let action = if v.data.has(MENU) {
                    action::SERVICE
                } else {
                    action::HIDE
                };
                return self.activate(action);
            }
            VK_C if ctrl => return self.copy(),
            VK_A if ctrl => {
                v.view.selection = Some((0, v.layout.text_len));
            }
            VK_TAB if !v.layout.buttons.is_empty() => {
                let n = v.layout.buttons.len();
                let from = v
                    .layout
                    .buttons
                    .iter()
                    .position(|(button, _)| *button == v.view.keyboard);
                let next = if shift {
                    from.map_or(n - 1, |i| (i + n - 1) % n)
                } else {
                    from.map_or(0, |i| (i + 1) % n)
                };
                v.view.keyboard = v.layout.buttons[next].0;
            }
            VK_RETURN | VK_SPACE if v.view.keyboard > 0 => {
                let id = v.view.keyboard;
                if v.layout.buttons.iter().any(|(button, _)| *button == id) {
                    return self.activate(id);
                }
                return None;
            }
            VK_LEFT | VK_RIGHT if v.layout.text_len > 0 => {
                let (fixed, caret) = v.view.selection.unwrap_or((0, 0));
                let next = advance_caret(
                    &v.data,
                    v.layout.pairs,
                    caret,
                    v.layout.text_len,
                    key == VK_RIGHT,
                );
                v.view.selection = Some((if shift { fixed } else { next }, next));
            }
            VK_HOME | VK_END | VK_PRIOR | VK_NEXT | VK_UP | VK_DOWN => {
                if let Some(s) = v.layout.section(Area::Output) {
                    let next = match key {
                        VK_HOME => 0.0,
                        VK_END => s.limit(),
                        VK_PRIOR => v.view.result_scroll - s.rect.h,
                        VK_NEXT => v.view.result_scroll + s.rect.h,
                        VK_UP => v.view.result_scroll - 22.5,
                        _ => v.view.result_scroll + 22.5,
                    };
                    v.view.set_scroll(Area::Output, next, s.limit());
                    if shift && (key == VK_HOME || key == VK_END) {
                        let anchor = v.view.selection.map_or(0, |p| p.0);
                        v.view.selection =
                            Some((anchor, if key == VK_END { v.layout.text_len } else { 0 }));
                    }
                }
            }
            _ => return None,
        }
        self.redraw()
    }
}

fn word(data: &Snapshot, paired: bool, point: usize) -> (usize, usize) {
    let (text, base) = if paired {
        let Some(part) = data
            .pairs()
            .find(|f| point >= f.id as usize && point <= f.id as usize + f.text.len())
        else {
            return (point, point);
        };
        (part.text.as_slice(), part.id as usize)
    } else {
        (data.get(field::RESULT), 0)
    };
    if text.is_empty() {
        return (point, point);
    }
    let mut start = point.saturating_sub(base).min(text.len() - 1);
    let mut end = start + 1;
    let letter = |c: u16| c <= 127 && ((c as u8).is_ascii_alphanumeric() || c == 95);
    if letter(text[start]) {
        while start > 0 && letter(text[start - 1]) {
            start -= 1;
        }
        while end < text.len() && letter(text[end]) {
            end += 1;
        }
    } else if start > 0 && matches!(text[start], 0xdc00..=0xdfff) {
        start -= 1;
    } else if end < text.len() && matches!(text[start], 0xd800..=0xdbff) {
        end += 1;
    }
    (start + base, end + base)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};

    fn card(result: &str) -> Snapshot {
        let mut data = Snapshot::new(18, CAN_COPY | ANCHORED, mode::TRANSLATE, 0);
        for (kind, text) in [
            (field::TITLE, "英文"),
            (field::SOURCE, "Work notes"),
            (field::RESULT, result),
        ] {
            assert!(data.put(kind, 0, &text.encode_utf16().collect::<Vec<_>>()));
        }
        data
    }
    #[test]
    fn download_progress_keeps_google_press_for_the_same_source_only() {
        let id = action::PROVIDER + 1;
        let snapshot = |ticket, progress: &str| {
            let mut s = card("");
            s.ticket = ticket;
            assert!(s.put(
                field::OPTION,
                id,
                &"Google 在线".encode_utf16().collect::<Vec<_>>()
            ));
            assert!(s.put(
                field::ERROR,
                0,
                &progress.encode_utf16().collect::<Vec<_>>()
            ));
            s
        };
        let old = snapshot(18, "下载 10%");
        assert!(same_command(&old, &snapshot(18, "下载 11%"), id));
        assert!(!same_command(&old, &snapshot(19, "下载 11%"), id));
        assert!(!same_command(&old, &card("就绪"), id));
    }
    #[test]
    fn translation_refresh_keeps_safe_presses_and_held_drag_keeps_scrolling() {
        let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
        {
            let result = "明日安排 📌\r\n".repeat(48);
            let data = card(&result);
            let mut fonts = Fonts::new().unwrap();
            let view = View::default();
            let layout = Layout::build(&data, &view, &mut fonts).unwrap();
            let scene = Scene::new(&layout, 1.).unwrap();
            let now = Instant::now();
            let mut c = Current {
                data,
                layout,
                scene,
                fonts,
                view,
                pos: Position { x: 0., y: 0. },
                work: WorkArea {
                    left: 0.,
                    top: 0.,
                    right: 900.,
                    bottom: 700.,
                },
                opened: now,
                bottom: None,
                pending_height: None,
                painted: Default::default(),
                busy: now,
                result: None,
                smile: None,
                drag: None,
                edge: None,
                moving: false,
                tracking: false,
                hints: None,
            };
            c.view.pressed = action::COPY;
            let mut changed = card(&result);
            changed.flags |= COPIED;
            c.update(null_mut(), changed).unwrap();
            assert_eq!(c.view.pressed, action::COPY);
            let rect = c.layout.section(Area::Output).unwrap().rect;
            c.drag = Some(Drag::Text(0));
            c.edge = Some((rect.x + 2., rect.y + rect.h + 20.));
            for _ in 0..6 {
                assert!(c.edge_tick());
            }
            assert_eq!(c.view.result_scroll, 48.);
            assert!(c.view.selected().is_some());
            c.edge = None;
            let mark = c.view.selection;
            let mut complete = card(&format!("{result}结束"));
            complete.flags |= HAS_PAIRS;
            c.update(null_mut(), complete).unwrap();
            assert_eq!(c.view.selection, mark);
            assert_eq!(c.view.result_scroll, 48.);
            assert!(c.drag.is_some() && !c.layout.pairs);
            c.update(null_mut(), card("新的译文")).unwrap();
            assert_eq!(c.view.pressed, 0);
            assert!(c.drag.is_none() && c.view.selection.is_none());
            c.view.pressed = action::HIDE;
            c.update(null_mut(), card("再次更新")).unwrap();
            assert_eq!(c.view.pressed, action::HIDE);
            let long = |flags: u32| {
                let mut s = Snapshot::new(24, flags, mode::TRANSLATE, 0);
                for (tag, t) in [
                    (field::TITLE, "英文".to_owned()),
                    (field::SOURCE, "Office notes\n".repeat(35)),
                    (field::RESULT, result.clone()),
                ] {
                    assert!(s.put(tag, 0, &t.encode_utf16().collect::<Vec<_>>()));
                }
                s
            };
            c.update(null_mut(), long(BUSY)).unwrap();
            c.view.expanded = true;
            c.view.reading_source = true;
            c.rebuild(null_mut(), 1.).unwrap();
            c.view.source_scroll = 32.;
            c.view.result_scroll = 54.;
            c.update(null_mut(), long(HAS_PAIRS | CAN_COPY)).unwrap();
            assert!(!c.layout.pairs);
            assert_eq!((c.view.source_scroll, c.view.result_scroll), (32., 54.));

            // Switching target must not collapse a long answer into a
            // three-line placeholder and then push the buttons back down.
            c.update(null_mut(), card(&result)).unwrap();
            let output = c.layout.section(Area::Output).unwrap().rect.h;
            c.bottom = Some(625.);
            let mut pending = card("");
            pending.flags = BUSY | ANCHORED | MOTION;
            c.update(null_mut(), pending).unwrap();
            assert_eq!(c.pending_height, Some(output));
            assert!((c.pos.y + c.layout.height as f64 - 625.).abs() < 0.01);
            assert!(c.layout.section(Area::Output).is_none());
            let (_, alpha, _) = c.frame(c.opened);
            assert!(alpha >= 190 && alpha < 255);
            c.update(null_mut(), card("译文")).unwrap();
            assert_eq!(c.pending_height, None);
            assert!((c.pos.y + c.layout.height as f64 - 625.).abs() < 0.01);
            let (_, alpha, wake) = c.frame(c.opened);
            assert_eq!((alpha, wake), (255, 0));
        }
        if initialized {
            unsafe { CoUninitialize() }
        }
    }
    #[test]
    fn bilingual_caret_keeps_both_surrogate_units() {
        let mut d = card("📌文");
        assert!(d.put(field::RIGHT, 5, &"📌文".encode_utf16().collect::<Vec<_>>()));
        for (pairs, i) in [(false, 0), (true, 5)] {
            assert_eq!(advance_caret(&d, pairs, i, i + 3, true), i + 2);
            assert_eq!(advance_caret(&d, pairs, i + 2, i + 3, false), i);
        }
    }
}
fn with<T>(hwnd: HWND, run: impl FnOnce(&mut Window) -> T) -> Option<T> {
    let owned =
        WINDOWS.with(|windows| windows.try_borrow().ok()?.get(&(hwnd as isize)).cloned())?;
    let mut window = owned.try_borrow_mut().ok()?;
    Some(run(&mut window))
}

fn process(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    match msg {
        WM_ERASEBKGND => return Some(1),
        WM_PAINT => {
            unsafe {
                ValidateRect(hwnd, null());
            }
            return Some(0);
        }
        WM_NCHITTEST => {
            return with(hwnd, |window| {
                let Some(v) = window.current.as_ref() else {
                    return HTTRANSPARENT as isize;
                };
                let (x, y) = v.point(lp, true);
                if x < 18.0 || y < 18.0 || x >= v.layout.width - 18.0 || y >= v.layout.height - 18.0
                {
                    return HTTRANSPARENT as isize;
                }
                if y < 64.0 && v.layout.hit(x, y) == 0 {
                    HTCAPTION as isize
                } else {
                    HTCLIENT as isize
                }
            });
        }
        WM_NCDESTROY => {
            WINDOWS.with(|map| {
                if let Ok(mut m) = map.try_borrow_mut() {
                    m.remove(&(hwnd as isize));
                }
            });
            return None;
        }
        WM_ACTIVATE if wp & 0xffff != 0 => {
            unsafe {
                KillTimer(hwnd, CONFIRM_BLUR);
            }
            return None;
        }
        WM_ACTIVATE if wp & 0xffff == 0 => {
            if let Some(ticket) = with(hwnd, |w| w.ticket) {
                unsafe {
                    PostMessageW(hwnd, BLUR, ticket as usize, 0);
                }
            }
            return None;
        }
        WM_CLOSE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_MOUSEMOVE
        | WM_MOUSELEAVE | WM_MOUSEWHEEL | WM_KEYDOWN | WM_CAPTURECHANGED | WM_CANCELMODE
        | WM_TIMER | WM_DPICHANGED | WM_ENTERSIZEMOVE | WM_EXITSIZEMOVE | WM_DISPLAYCHANGE
        | BLUR => {}
        WM_SETTINGCHANGE if wp == SPI_SETWORKAREA as usize => {}
        _ => return None,
    }
    let event = with(hwnd, |state| {
        let v = state.current.as_mut()?;
        match msg {
            WM_CLOSE => state.activate(action::HIDE),
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                v.edge_stop(hwnd);
                v.drag = None;
                v.view.pressed = 0;
                state.redraw()
            }
            WM_TIMER if wp == EDGE => {
                if unsafe { GetCapture() } == hwnd && v.edge_tick() {
                    state.redraw()
                } else {
                    v.edge_stop(hwnd);
                    None
                }
            }
            WM_TIMER if wp == CONFIRM_BLUR => {
                unsafe {
                    KillTimer(hwnd, CONFIRM_BLUR);
                }
                if !v.data.has(PINNED) && unsafe { GetForegroundWindow() } != hwnd {
                    return state.activate(action::HIDE);
                }
                None
            }
            WM_TIMER if wp == FRAME => {
                if !v.present_frame(hwnd, true) {
                    state.hide();
                    return Some(state.signal(action::FALLBACK, 0, 0));
                }
                None
            }
            WM_TIMER => None,
            WM_KEYDOWN => state.key(wp as u16),
            WM_ENTERSIZEMOVE => {
                v.moving = true;
                v.bottom = None;
                unsafe {
                    KillTimer(hwnd, FRAME);
                }
                None
            }
            WM_EXITSIZEMOVE | WM_DPICHANGED | WM_DISPLAYCHANGE | WM_SETTINGCHANGE => {
                v.bottom = None;
                let mut r: RECT = unsafe { std::mem::zeroed() };
                if msg == WM_DPICHANGED && lp != 0 {
                    r = unsafe { *(lp as *const RECT) };
                } else if unsafe { GetWindowRect(hwnd, &mut r) } == 0 {
                    return None;
                }
                v.moving = false;
                if let Some((dpi, work)) = monitor(POINT {
                    x: (r.left + r.right) / 2,
                    y: (r.top + r.bottom) / 2,
                }) {
                    v.pos = Position {
                        x: r.left as f64 / dpi,
                        y: r.top as f64 / dpi,
                    };
                    v.work = work;
                    if v.rebuild(hwnd, dpi).is_none() {
                        return state.activate(action::FALLBACK);
                    }
                }
                state.redraw()
            }
            BLUR => {
                if wp != state.ticket as usize {
                    return None;
                }
                if unsafe { GetForegroundWindow() } == hwnd {
                    return None;
                }
                if !v.data.has(PINNED) {
                    let remaining = 140u128.saturating_sub(v.opened.elapsed().as_millis());
                    if remaining == 0
                        || unsafe { SetTimer(hwnd, CONFIRM_BLUR, remaining as u32, None) } == 0
                    {
                        return state.activate(action::HIDE);
                    }
                }
                None
            }
            _ => state.mouse(msg, wp, lp),
        }
    })
    .flatten();
    if let Some(event) = event {
        event.send();
    }
    (msg != WM_CANCELMODE).then_some(0)
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    catch_unwind(AssertUnwindSafe(|| process(hwnd, msg, wp, lp)))
        .ok()
        .flatten()
        .unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, wp, lp) })
}

#[no_mangle]
pub extern "C" fn mori_translation_create_v1(listener: Option<Listener>) -> isize {
    let Some(listener) = listener else {
        return 0;
    };
    catch_unwind(AssertUnwindSafe(|| unsafe {
        static REGISTERED: OnceLock<bool> = OnceLock::new();
        let module = GetModuleHandleW(null());
        if module.is_null()
            || !*REGISTERED.get_or_init(|| {
                InitCommonControlsEx(&INITCOMMONCONTROLSEX {
                    dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                    dwICC: ICC_WIN95_CLASSES,
                });
                let class = WNDCLASSW {
                    style: CS_DBLCLKS,
                    hInstance: module,
                    lpszClassName: CLASS,
                    lpfnWndProc: Some(procedure),
                    hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                    ..std::mem::zeroed()
                };
                RegisterClassW(&class) != 0
            })
        {
            return 0;
        }
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TOPMOST,
            CLASS,
            w!("即时翻译 · Mori"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            module,
            null(),
        );
        if hwnd.is_null() {
            return 0;
        }
        let win = Window {
            hwnd,
            listener,
            current: None,
            pending: None,
            ticket: 0,
        };
        WINDOWS.with(|map| {
            map.borrow_mut()
                .insert(hwnd as isize, Rc::new(RefCell::new(win)))
        });
        hwnd as isize
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn mori_translation_begin_v1(
    handle: isize,
    ticket: u32,
    flags: u32,
    mode: i32,
    target: i32,
) -> i32 {
    if !matches!(mode, mode::TRANSLATE | mode::ISSUE) || !(0..=3).contains(&target) {
        return 0;
    }
    catch_unwind(AssertUnwindSafe(|| {
        with(handle as HWND, |state| {
            if flags & FIRST == 0 && (state.ticket != ticket || state.current.is_none()) {
                return 0;
            }
            state.pending = Some(Snapshot::new(ticket, flags, mode, target));
            1
        })
        .unwrap_or(0)
    }))
    .unwrap_or(0)
}

/// # Safety
/// The caller pins a complete UTF-16 field for this synchronous call. It
/// contains only text to present, no process, selection or clipboard handle.
#[no_mangle]
pub unsafe extern "C" fn mori_translation_text_v1(
    handle: isize,
    ticket: u32,
    field: i32,
    index: i32,
    text: *const u16,
    length: i32,
) -> i32 {
    if text.is_null()
        || !text.is_aligned()
        || !(1..=2_000_000).contains(&length)
        || !(0..=2_000_000).contains(&index)
    {
        return 0;
    }
    catch_unwind(AssertUnwindSafe(|| {
        with(handle as HWND, |state| {
            let Some(frame) = state.pending.as_mut().filter(|f| f.ticket == ticket) else {
                return 0;
            };
            let value = unsafe { slice::from_raw_parts(text, length as usize) };
            i32::from(frame.put(field, index, value))
        })
        .unwrap_or(0)
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn mori_translation_commit_v1(handle: isize, ticket: u32, x: i32, y: i32) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let hwnd = handle as HWND;
        let Some(first) = with(hwnd, |w| w.commit(ticket, POINT { x, y })).flatten() else {
            return 0;
        };
        if first {
            unsafe {
                if SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOMOVE | SWP_SHOWWINDOW,
                ) == 0
                {
                    return 0;
                }
                SetForegroundWindow(hwnd);
            }
        }
        1
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn mori_translation_dismiss_v1(handle: isize, release: i32) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let hwnd = handle as HWND;
        if with(hwnd, Window::hide).is_some() && release != 0 {
            unsafe {
                DestroyWindow(hwnd);
            }
        }
    }));
}
