//! The undocked fallback shows the same decisions as the taskbar strip.
use super::*;

#[derive(Default)]
pub(super) struct Controls {
    hot: Option<Hit>,
    down: Option<(Hit, Phase)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Countdown,
    Live,
    Paused,
    Confirm(bool),
    Finishing,
    Cancelled,
}
impl Phase {
    fn read(shared: &Shared, seconds: i32) -> Self {
        let state = shared.state();
        if state == CANCEL {
            return Self::Cancelled;
        }
        if state >= STOP {
            return Self::Finishing;
        }
        if seconds < 0 {
            return Self::Countdown;
        }
        let discarded = shared.discard.load(Ordering::Acquire);
        if discarded != 0 {
            Self::Confirm(discarded == 1)
        } else if state == PAUSE {
            Self::Paused
        } else {
            Self::Live
        }
    }
    fn actions(self) -> &'static [(Hit, f32, f32)] {
        match self {
            Self::Countdown => &[(Hit::Cancel, 238., 64.)],
            Self::Confirm(_) => &[(Hit::Discard, 166., 66.), (Hit::Back, 238., 64.)],
            Self::Paused | Self::Live => &[
                (Hit::Pause, 132., 62.),
                (Hit::Stop, 200., 65.),
                (Hit::Cancel, 270., 34.),
            ],
            _ => &[],
        }
    }
    fn hit(self, x: f32, y: f32) -> Option<Hit> {
        if !(4.0..40.0).contains(&y) {
            return None;
        }
        self.actions()
            .iter()
            .find_map(|&(hit, left, w)| (x >= left && x < left + w).then_some(hit))
    }
}
impl Controls {
    fn paint(&self, c: &mut Canvas, phase: Phase, gif: bool, seconds: i32) {
        c.start(0x17191f);
        let main = 0xf3f6fc;
        let paused = matches!(phase, Phase::Paused | Phase::Confirm(_));
        let left = (if gif { 60 } else { 300 }) - seconds;
        let near = phase == Phase::Live && left <= 10;
        let marker = if paused {
            0xb4becf
        } else if near || phase == Phase::Countdown {
            0xffc65f
        } else if gif {
            0x38dda2
        } else {
            0xf56169
        };
        c.round_a(r(10., 15., 14., 14.), 7., marker, 0.14);
        c.round(r(13.5, 18.5, 7., 7.), 3.5, marker);
        let format = if gif { "GIF" } else { "MP4" };
        let label = match phase {
            Phase::Countdown => format!("{} 秒后开始录制 {format}", -seconds),
            Phase::Finishing => "正在保存…".into(),
            Phase::Cancelled => "已取消录制".into(),
            Phase::Confirm(_) => "放弃本次录制？".into(),
            _ => String::new(),
        };
        if label.is_empty() {
            let badge = r(31., 12., 34., 20.);
            c.round(badge, 6., if gif { 0x1d3732 } else { 0x233148 });
            c.center(
                badge,
                format,
                10.5,
                600,
                if gif { 0x7aefd0 } else { 0x9cc9ff },
            );
            let time = if near {
                format!("剩 {left}s")
            } else {
                format!("{:02}:{:02}", seconds / 60, seconds % 60)
            };
            c.center(
                r(68., 5., 57., 34.),
                &time,
                13.,
                600,
                if near { marker } else { main },
            );
        } else {
            c.text(
                r(
                    30.,
                    5.,
                    if matches!(phase, Phase::Confirm(_)) {
                        132.
                    } else {
                        198.
                    },
                    34.,
                ),
                &label,
                13.5,
                600,
                main,
            );
        }
        for &(action, x, w) in phase.actions() {
            let b = r(x, 6., w, 32.);
            let hot = self.hot == Some(action);
            let down = hot && self.down == Some((action, phase));
            let primary = matches!(action, Hit::Stop | Hit::Back);
            let danger = action == Hit::Discard;
            let tint = if danger { 0xffa3a3 } else { main };
            if primary {
                c.round(
                    b,
                    9.,
                    if down {
                        0x2254b5
                    } else if hot {
                        0x4279ec
                    } else {
                        0x3067d5
                    },
                );
            } else if hot || danger || action != Hit::Cancel || phase == Phase::Countdown {
                c.round_a(
                    b,
                    9.,
                    if danger { 0xf04a55 } else { 0xffffff },
                    if down {
                        0.20
                    } else if hot {
                        0.13
                    } else if danger {
                        0.10
                    } else {
                        0.055
                    },
                );
            }
            let title = match action {
                Hit::Stop => "完成",
                Hit::Pause if paused => "继续",
                Hit::Pause => "暂停",
                Hit::Discard => "放弃",
                Hit::Back if phase == Phase::Confirm(true) => "继续",
                Hit::Back => "返回",
                Hit::Cancel if phase == Phase::Countdown => "取消",
                Hit::Cancel => {
                    c.icon("close", b.mid().0, 22., 15., Some(0xd5dbea));
                    continue;
                }
                _ => continue,
            };
            c.center(b, title, 13., if primary { 600 } else { 500 }, tint);
        }
    }
}

impl Bar {
    pub(in super::super) unsafe fn event(
        &mut self,
        w: HWND,
        msg: u32,
        wp: usize,
        lp: isize,
    ) -> Option<isize> {
        if self.mode == 30 {
            return self.preview_event(w, msg, wp, lp);
        }
        let seconds = self.shared.seconds.load(Ordering::Acquire);
        let phase = Phase::read(&self.shared, seconds);
        let action = || {
            phase.hit(
                lp as i16 as f32 / self.scale,
                (lp >> 16) as i16 as f32 / self.scale,
            )
        };
        let ui = &mut self.controls;
        match msg {
            WM_ERASEBKGND => return Some(1),
            WM_CLOSE => self.shared.stop(),
            WM_MOUSEACTIVATE => return Some(MA_NOACTIVATE as isize),
            WM_SETCURSOR if ui.hot.is_some() => {
                SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                return Some(1);
            }
            WM_MOUSEMOVE => {
                let hit = action();
                if ui.hot == hit {
                    return Some(0);
                }
                if hit.is_some() && ui.hot.is_none() {
                    let mut t = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: w,
                        dwHoverTime: 0,
                    };
                    TrackMouseEvent(&mut t);
                }
                ui.hot = hit;
            }
            WM_MOUSELEAVE => {
                ui.hot = None;
            }
            WM_LBUTTONDOWN => {
                ui.hot = action();
                ui.down = ui.hot.map(|op| (op, phase));
                if ui.down.is_some() {
                    SetCapture(w);
                }
            }
            WM_LBUTTONUP => {
                let pressed = ui.down.take();
                ui.hot = action();
                if GetCapture() == w {
                    ReleaseCapture();
                }
                if let Some(op) = ui.hot.filter(|op| pressed == Some((*op, phase))) {
                    self.shared.control(op);
                    ui.hot = None;
                }
            }
            WM_CAPTURECHANGED | WM_CANCELMODE | WM_SHOWWINDOW => {
                ui.down = None;
                ui.hot = None;
                if msg == WM_SHOWWINDOW && wp == 0 {
                    return None;
                }
            }
            UPDATED => {
                if IsWindowVisible(w) == 0 {
                    return Some(0);
                }
                if ui
                    .hot
                    .is_some_and(|h| !phase.actions().iter().any(|v| v.0 == h))
                {
                    ui.hot = None;
                }
            }
            WM_PAINT => {
                let mut paint = zeroed();
                let dc = BeginPaint(w, &mut paint);
                ui.paint(&mut self.canvas, phase, self.mode == 32, seconds);
                if self.canvas.finish() {
                    self.canvas.blit(dc);
                }
                EndPaint(w, &paint);
                return Some(0);
            }
            _ => return None,
        }
        InvalidateRect(w, null(), 0);
        Some(0)
    }
}

#[test]
fn recording_controls_expose_only_possible_actions() {
    let shared = Shared::default();
    let phase = Phase::read(&shared, -2);
    assert_eq!(phase.hit(217., 22.), None);
    assert_eq!(phase.hit(262., 22.), Some(Hit::Cancel));
    let mut c = Canvas::new(465, 66, 1.5, &font_root()).unwrap();
    let mut preview = unsafe { Buffer::alloc(465, 330).unwrap() };
    for (i, (state, seconds)) in [
        (phase, -2),
        (Phase::Live, 31),
        (Phase::Paused, 41),
        (Phase::Confirm(true), 41),
        (Phase::Live, 53),
    ]
    .into_iter()
    .enumerate()
    {
        let controls = Controls::default();
        for &(hit, x, width) in state.actions() {
            assert_eq!(state.hit(x + width / 2., 22.), Some(hit));
            assert_eq!(state.hit(x + width / 2., 43.), None);
        }
        controls.paint(&mut c, state, i == 4, seconds);
        assert!(c.finish());
        unsafe {
            BitBlt(preview.dc, 0, i as i32 * 66, 465, 66, c.dc(), 0, 0, SRCCOPY);
        }
    }
    assert_eq!(Phase::Confirm(false).hit(287., 22.), Some(Hit::Back));
    assert!(Phase::Finishing.actions().is_empty());
    preview.fixture_frame("recording-controls.png");
}
