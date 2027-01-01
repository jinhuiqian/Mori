//! Decode the selected pixels on demand. Neither the desktop image nor
//! decoded content is persisted. No worker retains an HWND.
use super::*;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
};

const TIMER: usize = 0x716;
const COPY: usize = 16;
const OPEN: usize = 17;
const CLOSE: usize = 18;
const PREV: usize = 19;
const NEXT: usize = 20;
const W: f32 = 432.;
const H: f32 = 246.;

fn decode(img: Image, cancelled: &AtomicBool) -> Vec<String> {
    let (w, h) = (img.size.w, img.size.h);
    if w < 21 || h < 21 || w as i64 * h as i64 * 4 != img.bits.len() as i64 {
        return vec![];
    }
    let (w, h) = (w as usize, h as usize);
    let mut step = 1usize;
    while w / step * (h / step) > 3_000_000 {
        step += 1;
    }
    let (cols, rows) = (w / step, h / step);
    if cols < 21 || rows < 21 {
        return vec![];
    }
    let mut pixels = Vec::with_capacity(cols * rows);
    for y in 0..rows {
        if cancelled.load(Ordering::Relaxed) {
            return vec![];
        }
        for x in 0..cols {
            let offset = (y * w + x) * step * 4;
            let c = &img.bits[offset..offset + 3];
            pixels.push(((c[0] as u32 * 29 + c[1] as u32 * 150 + c[2] as u32 * 77) >> 8) as u8);
        }
    }
    drop(img);
    let mut decoder = quircs::Quirc::default();
    let mut result = Vec::new();
    for inverted in [false, true] {
        if cancelled.load(Ordering::Relaxed) {
            return vec![];
        }
        if inverted {
            for p in &mut pixels {
                *p = 255 - *p;
            }
        }
        for code in decoder.identify(cols, rows, &pixels).flatten() {
            if cancelled.load(Ordering::Relaxed) {
                return vec![];
            }
            let Ok(data) = code.decode() else { continue };
            let Ok(value) = String::from_utf8(data.payload) else {
                continue;
            };
            if value.trim().is_empty() || value.contains('\0') || result.contains(&value) {
                continue;
            }
            result.push(value);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture(invert: bool) -> Image {
        let (w, h) = (640usize, 300usize);
        let mut bits = vec![if invert { 0 } else { 255 }; w * h * 4];
        for (i, text) in ["https://example.org/mori", "测试内容"].iter().enumerate() {
            let qr = qrcode::QrCode::new(text.as_bytes()).unwrap();
            let n = qr.width();
            for y in 0..n * 7 {
                for x in 0..n * 7 {
                    let dark = qr[(x / 7, y / 7)] == qrcode::Color::Dark;
                    let at = ((y + 46) * w + x + 46 + i * 320) * 4;
                    bits[at..at + 3].fill(if dark != invert { 0 } else { 255 });
                }
            }
        }
        Image {
            size: Size {
                w: w as i32,
                h: h as i32,
            },
            at: Point::default(),
            bits,
        }
    }
    #[test]
    fn crop_reads_normal_and_inverted_codes_and_limits_actions() {
        for inverted in [false, true] {
            let result = decode(fixture(inverted), &AtomicBool::new(false));
            assert_eq!(result.len(), 2);
            assert!(result.iter().any(|v| v == "测试内容"));
            assert_eq!(
                result
                    .iter()
                    .filter_map(|v| link::web(v))
                    .collect::<Vec<_>>(),
                vec!["https://example.org/mori"]
            );
        }
        assert!(decode(fixture(false), &AtomicBool::new(true)).is_empty());
        assert!(link::web("file:///C:/readme").is_none());
        assert!(link::web("https://user@example.org").is_none());
        let mut editor = drawing::Editor::default();
        for (label, expected) in [("识别二维码", 15), ("复制完成 Enter", 1)] {
            let index = (0..48)
                .find(|&i| editor.tooltip(i).as_deref() == Some(label))
                .unwrap();
            let (x, y) = editor.element(index).unwrap().mid();
            let button = editor.hit(x, y).unwrap();
            assert_eq!(button, index);
            assert_eq!(editor.press(button), Some(expected));
        }
    }
}

pub(super) enum Event {
    Handled,
    Dismiss,
    Pass,
}
pub(super) struct Panel {
    at: Point,
    size: Size,
    scale: f32,
    canvas: Canvas,
    epoch: u64,
    cancel: Arc<AtomicBool>,
    rx: Option<mpsc::Receiver<Vec<String>>>,
    codes: Vec<String>,
    index: usize,
    lines: Vec<String>,
    scroll: usize,
    hint: &'static str,
    pressed: usize,
    hot: usize,
    pending: usize,
}
impl Drop for Panel {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
fn button(id: usize) -> R {
    match id {
        PREV => r(16., 192., 43., 38.),
        NEXT => r(65., 192., 43., 38.),
        OPEN => r(158., 192., 96., 38.),
        COPY => r(262., 192., 72., 38.),
        _ => r(342., 192., 74., 38.),
    }
}
impl Panel {
    pub(super) unsafe fn new(w: HWND, img: Image, epoch: u64, scale: f32) -> Option<Self> {
        let mut mouse: POINT = zeroed();
        GetCursorPos(&mut mouse);
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromPoint(mouse, MONITOR_DEFAULTTONEAREST), &mut mi) == 0 {
            return None;
        }
        let mut win: RECT = zeroed();
        GetWindowRect(w, &mut win);
        let left = win.left.max(mi.rcWork.left);
        let top = win.top.max(mi.rcWork.top);
        let width = win.right.min(mi.rcWork.right) - left;
        let height = win.bottom.min(mi.rcWork.bottom) - top;
        let scale = scale
            .max(1.)
            .min((width - 16) as f32 / W)
            .min((height - 16) as f32 / H);
        if scale < 0.5 {
            return None;
        }
        let size = Size {
            w: (W * scale).round() as i32,
            h: (H * scale).round() as i32,
        };
        let at = Point {
            x: left - win.left + (width - size.w) / 2,
            y: top - win.top + (height - size.h) / 2,
        };
        let canvas = Canvas::new(size.w, size.h, scale, &font_root()).ok()?;
        let (tx, rx) = mpsc::sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        std::thread::Builder::new()
            .name("mori-capture-qr".into())
            .spawn(move || {
                let _ = tx.send(decode(img, &stop));
            })
            .ok()?;
        if SetTimer(w, TIMER, 35, None) == 0 {
            cancel.store(true, Ordering::Release);
            return None;
        }
        Some(Self {
            at,
            size,
            scale,
            canvas,
            epoch,
            cancel,
            rx: Some(rx),
            codes: vec![],
            index: 0,
            lines: vec![],
            scroll: 0,
            hint: "",
            pressed: 0,
            hot: 0,
            pending: 0,
        })
    }
    fn allowed(&self, id: usize) -> bool {
        match id {
            CLOSE => true,
            COPY => !self.codes.is_empty(),
            OPEN => self
                .codes
                .get(self.index)
                .and_then(|s| link::web(s))
                .is_some(),
            PREV => self.index > 0,
            NEXT => self.index + 1 < self.codes.len(),
            _ => false,
        }
    }
    fn select(&mut self, index: usize) {
        self.index = index;
        self.scroll = 0;
        self.lines.clear();
        self.hint = "";
        let Some(text) = self.codes.get(index) else {
            return;
        };
        for line in text.lines() {
            let mut buf = String::new();
            for ch in line.chars() {
                buf.push(ch);
                if buf.len() >= 24 && self.canvas.measure(&buf, 14., 400) > W - 64. {
                    buf.pop();
                    self.lines.push(std::mem::take(&mut buf));
                    buf.push(ch);
                }
            }
            self.lines.push(buf);
        }
    }
    pub(super) fn claim(&mut self, id: usize, epoch: u64) -> Option<(u64, String)> {
        if self.epoch != epoch || self.pending != id || !self.allowed(id) {
            return None;
        }
        self.pending = 0;
        Some((epoch, self.codes.get(self.index)?.clone()))
    }
    pub(super) fn failed(&mut self, id: usize) {
        self.hint = if id == COPY {
            "无法复制，请重试。"
        } else {
            "无法打开链接，可复制后使用。"
        }
    }
    pub(super) unsafe fn event(&mut self, w: HWND, msg: u32, wp: usize, lp: isize) -> Event {
        let mut action = 0;
        let x = (lp as i16 as i32 - self.at.x) as f32 / self.scale;
        let y = ((lp >> 16) as i16 as i32 - self.at.y) as f32 / self.scale;
        let hit = (COPY..=NEXT)
            .find(|&id| button(id).contains(x, y) && self.allowed(id))
            .unwrap_or(0);
        match msg {
            WM_TIMER if wp == TIMER => {
                let Some(rx) = &self.rx else {
                    return Event::Handled;
                };
                self.codes = match rx.try_recv() {
                    Ok(codes) => codes,
                    Err(mpsc::TryRecvError::Empty) => return Event::Handled,
                    Err(_) => vec![],
                };
                KillTimer(w, TIMER);
                self.rx = None;
                self.select(0);
                if self.codes.len() == 1 && self.allowed(OPEN) && GetForegroundWindow() == w {
                    action = OPEN;
                }
            }
            WM_SETCURSOR => {
                SetCursor(LoadCursorW(
                    null_mut(),
                    if self.hot == 0 { IDC_ARROW } else { IDC_HAND },
                ));
                return Event::Handled;
            }
            WM_MOUSEMOVE => {
                if hit == self.hot {
                    return Event::Handled;
                }
                self.hot = hit;
            }
            WM_MOUSEWHEEL => {
                self.scroll = (self.scroll as i32 - 3 * ((wp >> 16) as i16 as i32).signum())
                    .clamp(0, self.lines.len().saturating_sub(5) as i32)
                    as usize
            }
            WM_RBUTTONUP => action = CLOSE,
            WM_LBUTTONDOWN => self.pressed = hit,
            WM_LBUTTONUP => {
                if hit == self.pressed {
                    action = hit;
                }
                self.pressed = 0;
            }
            WM_LBUTTONDBLCLK | WM_RBUTTONDOWN => return Event::Handled,
            WM_KEYDOWN => match wp as u16 {
                VK_ESCAPE => action = CLOSE,
                VK_LEFT => action = PREV,
                VK_RIGHT => action = NEXT,
                VK_UP => self.scroll = self.scroll.saturating_sub(1),
                VK_DOWN => self.scroll = (self.scroll + 1).min(self.lines.len().saturating_sub(5)),
                VK_C if GetKeyState(VK_CONTROL as i32) < 0 => action = COPY,
                _ => return Event::Handled,
            },
            _ => return Event::Pass,
        }
        if self.allowed(action) {
            match action {
                CLOSE => {
                    KillTimer(w, TIMER);
                    return Event::Dismiss;
                }
                PREV => self.select(self.index - 1),
                NEXT => self.select(self.index + 1),
                OPEN | COPY if self.pending == 0 => {
                    self.pending = action;
                    dispatch(w, action);
                }
                _ => {}
            }
        }
        InvalidateRect(w, null(), 0);
        Event::Handled
    }
    pub(super) unsafe fn paint(&mut self, dc: HDC) {
        let buttons = [
            (PREV, "‹"),
            (NEXT, "›"),
            (OPEN, "打开链接"),
            (COPY, "复制"),
            (CLOSE, "关闭"),
        ]
        .map(|(id, name)| (id, name, self.allowed(id)));
        let c = &mut self.canvas;
        c.start_transparent();
        c.round(r(0., 0., W, H), 12., 0x171a21);
        let title = if self.codes.len() > 1 {
            format!("二维码内容   {} / {}", self.index + 1, self.codes.len())
        } else {
            "二维码内容".into()
        };
        c.text(r(20., 10., W - 40., 34.), &title, 16., 600, 0xf1f3f9);
        c.round(r(16., 50., W - 32., 132.), 10., 0x222630);
        if self.codes.is_empty() {
            c.center(
                r(26., 60., W - 52., 110.),
                if self.rx.is_some() {
                    "正在识别二维码…"
                } else {
                    "未识别到二维码，请框选完整的二维码重试。"
                },
                14.,
                400,
                0xc6cedf,
            )
        }
        for (i, line) in self.lines.iter().skip(self.scroll).take(5).enumerate() {
            c.text(
                r(28., 59. + i as f32 * 23., W - 60., 23.),
                line,
                14.,
                400,
                0xeaf0fa,
            )
        }
        if self.lines.len() > 5 {
            let h = (112. * 5. / self.lines.len() as f32).max(10.);
            let y = (112. - h) * self.scroll as f32 / (self.lines.len() - 5) as f32;
            c.round(r(W - 24., 60. + y, 3., h), 1.5, 0x65718a);
        }
        if !self.hint.is_empty() {
            c.text(r(158., 10., W - 178., 34.), self.hint, 12., 400, 0xffaa99);
        }
        for (id, name, on) in buttons {
            if !on && (id == OPEN || self.codes.len() < 2) {
                continue;
            }
            let rect = button(id);
            let fill = match (id, self.hot == id) {
                (COPY, true) => 0x4079eb,
                (COPY, false) => 0x2965df,
                (_, true) => 0x414758,
                _ => 0x2b303c,
            };
            c.round(rect, 8., fill);
            c.center(
                rect,
                name,
                if id >= PREV { 22. } else { 14. },
                500,
                if on { 0xffffff } else { 0x737b8b },
            );
        }
        if c.finish() {
            c.composite(dc, self.at.x, self.at.y, self.size.w, self.size.h);
        }
    }
}
