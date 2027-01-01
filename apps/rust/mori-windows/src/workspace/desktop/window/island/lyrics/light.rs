//! One outstanding luminance check while lyrics are enabled. No windows,
//! bitmaps, text or per-pixel history are retained by the worker.
use super::*;
#[derive(Clone, Copy)]
pub(super) struct Area {
    pub focus: usize,
    pub frame: [i32; 4],
    pub work: [i32; 4],
    pub exclude: [i32; 4],
    pub center: [i32; 3],
    pub margins: [(i32, i32, i32); 2],
    pub scale: f32,
}
pub(super) struct Reading {
    pub area: Area,
    pub levels: [i32; 5],
    pub margins: Option<(u32, u32, bool)>,
}
pub(super) struct Probe {
    send: mpsc::SyncSender<Area>,
    receive: mpsc::Receiver<Option<Reading>>,
    active: Arc<AtomicBool>,
    pending: bool,
}
impl Drop for Probe {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Release);
    }
}
impl Probe {
    pub fn start() -> Option<Self> {
        let (send, jobs) = mpsc::sync_channel(1);
        let (reply, receive) = mpsc::sync_channel(1);
        let active = Arc::new(AtomicBool::new(false));
        let check = active.clone();
        std::thread::Builder::new()
            .name("Mori lyric contrast".into())
            .stack_size(256 * 1024)
            .spawn(move || {
                while let Ok(area) = jobs.recv() {
                    let result = if cfg!(test) {
                        None
                    } else {
                        unsafe { measure(area, &check) }
                    };
                    if reply.send(result).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        Some(Self {
            send,
            receive,
            active,
            pending: false,
        })
    }
    pub fn cancel(&self) {
        self.active.store(false, Ordering::Release);
    }
    pub fn poll(&mut self) -> Option<Reading> {
        if !self.pending {
            return None;
        }
        let result = self.receive.try_recv().ok()?;
        self.pending = false;
        if self.active.load(Ordering::Acquire) {
            result
        } else {
            None
        }
    }
    pub fn request(&mut self, area: Area) {
        if !self.pending {
            self.active.store(true, Ordering::Release);
            self.pending = self.send.try_send(area).is_ok();
        }
    }
}
unsafe fn still(a: Area, live: &AtomicBool) -> bool {
    if !live.load(Ordering::Acquire) || GetForegroundWindow() as usize != a.focus || buttons() {
        return false;
    }
    let mut gui: GUITHREADINFO = zeroed();
    gui.cbSize = size_of::<GUITHREADINFO>() as u32;
    if GetGUIThreadInfo(0, &mut gui) != 0
        && gui.flags & (GUI_INMOVESIZE | GUI_INMENUMODE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE)
            != 0
    {
        return false;
    }
    let mut r: RECT = zeroed();
    GetWindowRect(a.focus as HWND, &mut r) != 0 && [r.left, r.top, r.right, r.bottom] == a.frame
}
unsafe fn measure(a: Area, live: &AtomicBool) -> Option<Reading> {
    if !still(a, live) {
        return None;
    }
    let dc = GetDC(null_mut());
    if dc.is_null() {
        return None;
    }
    let read = |x: i32, y: i32| {
        if !live.load(Ordering::Acquire)
            || buttons()
            || !inside(a.work, POINT { x, y })
            || inside(a.exclude, POINT { x, y })
        {
            return -1;
        }
        let v = GetPixel(dc, x, y);
        if v == u32::MAX {
            -1
        } else {
            ((299 * (v & 255) + 587 * ((v >> 8) & 255) + 114 * ((v >> 16) & 255)) / 1000) as i32
        }
    };
    let result = classify(a, read);
    ReleaseDC(null_mut(), dc);
    still(a, live).then_some(result)
}
fn classify(a: Area, read: impl Fn(i32, i32) -> i32) -> Reading {
    let mut valid = false;
    let (mut blank, mut bright, mut edge) = (0, 0, false);
    for ((x, y, w), side) in a.margins.into_iter().zip([-1, 1]) {
        if w <= 0 {
            continue;
        }
        let bit = if side < 0 { 1 } else { 2 };
        // Sample away from our own text, at most five margin points and
        // one inner comparison on each side.
        let step = (a.scale * 46.).round() as i32;
        let samples = [
            read(x - w / 3, y - 2 * step),
            read(x + w / 3, y + 2 * step),
            read(x, y - step),
            read(x - w / 4, y + step),
            read(x + w / 4, y - 2 * step),
        ];
        if samples.contains(&-1) {
            continue;
        }
        valid = true;
        if samples.iter().max().unwrap() - samples.iter().min().unwrap() <= 12 {
            blank |= bit;
        }
        if samples[2] >= 145 {
            bright |= bit;
        }
        let inner = read(x - side * (w * 3 / 4), y);
        edge |= inner >= 0 && (inner - samples[2]).abs() > 18;
    }
    let [x, y, w] = a.center;
    let levels = std::array::from_fn(|i| {
        let px = x + (i as i32 - 2) * w / 6;
        let mut py = y - 9;
        if inside(a.exclude, POINT { x: px, y: py }) {
            py = if a.exclude[1] > a.work[1] + 6 {
                a.exclude[1] - 5
            } else {
                a.exclude[3] + 5
            };
        }
        read(px, py)
    });
    Reading {
        area: a,
        levels,
        margins: valid.then_some((blank, bright, edge)),
    }
}
#[test]
fn known_margin_checks_exclude_own_ink_and_never_need_a_screen_capture() {
    let area = Area {
        focus: 1,
        frame: [0, 0, 2560, 1392],
        work: [0, 0, 2560, 1392],
        exclude: [1060, 850, 1500, 975],
        center: [1280, 920, 420],
        margins: [(233, 651, 369), (2260, 651, 369)],
        scale: 1.,
    };
    let count = std::cell::Cell::new(0);
    let out = classify(area, |x, y| {
        assert!(!inside(area.exclude, POINT { x, y }));
        count.set(count.get() + 1);
        if x < 500 || x > 2048 {
            247
        } else {
            168
        }
    });
    assert_eq!(out.levels, [168; 5]);
    assert_eq!(out.margins, Some((3, 3, true)));
    assert_eq!(count.get(), 17);
    let unavailable = classify(area, |_, _| -1);
    assert!(unavailable.margins.is_none());
}
