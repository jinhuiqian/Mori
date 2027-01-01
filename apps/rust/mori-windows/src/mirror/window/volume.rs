//! A no-activate control owned by one mirror window. Dragging is a local
//! preview, and only a matching release can commit to the same audio stream.
use super::*;

pub(super) const PERMISSION: &str =
    "在手机 Mori 的「设置」中点「投屏声音」，允许麦克风权限。只传应用播放的声音。";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Source {
    pub epoch: i64,
    pub focus: i64,
    pub generation: i32,
    pub volume: u8,
    pub audio: bool,
}
impl Source {
    pub fn read(state: &session::State) -> Option<Self> {
        (state.focused
            && state.format.audio
            && state.sound_status != "permission"
            && state.suspended == 0
            && !state.paused)
            .then_some(Self {
                epoch: state.epoch,
                focus: state.focus,
                generation: state.format.generation,
                volume: state.volume,
                audio: state.audio,
            })
    }
    pub fn apply(self, state: &mut session::State, value: u8) -> bool {
        if Self::read(state) != Some(self) || value > 100 {
            return false;
        }
        state.volume = value;
        if value == 0 && state.audio {
            state.sound(false)
        }
        true
    }
    pub fn wheel(
        self,
        state: &mut session::State,
        delta: i16,
        remainder: &Cell<i32>,
        last: &Cell<u8>,
    ) -> bool {
        if Self::read(state) != Some(self) {
            remainder.set(0);
            return false;
        }
        let combined = remainder.get() + i32::from(delta);
        remainder.set(combined % 120);
        let value = (i32::from(self.volume) + combined / 120 * 5).clamp(0, 100) as u8;
        if value == self.volume || !self.apply(state, value) {
            return false;
        }
        last.set(if value > 0 { value } else { self.volume });
        true
    }
}
pub(super) fn track(width: f32) -> (f32, f32) {
    let left = if width < 216. { 35. } else { 45. };
    (left, (width - 54.).max(left + 12.))
}
pub(super) fn from_x(x: f32, width: f32) -> u8 {
    let (a, b) = track(width);
    (((x - a) / (b - a)).clamp(0., 1.) * 100.).round() as u8
}
pub(super) fn message(s: &session::State) -> &'static str {
    if s.paused || s.suspended != 0 {
        return if s.format.fresh {
            "画面和声音已暂停"
        } else {
            "投屏声音已暂停"
        };
    }
    if s.sound_status == "permission" {
        return PERMISSION;
    }
    if !s.audio || s.volume == 0 {
        return "已静音，调节音量不会开启声音";
    }
    match s.sound_status.as_str() {
        "unavailable" => "手机暂无法捕获应用声音。",
        "capturing" if s.sound_signal => "正在同步应用声音",
        "capturing" => "暂无声音 · 部分应用不允许捕获",
        "disconnected" => "声音连接中断，正在重连。",
        _ => "正在连接应用声音…",
    }
}

pub(super) fn draw(c: &mut Canvas, b: crate::graphics::R, value: u8, active: bool, dragging: bool) {
    let (left, right) = track(b.w);
    let y = b.mid().1;
    let x = b.x + left + (right - left) * value as f32 / 100.;
    let mark = if active && value > 0 {
        "material:volume_up_rounded"
    } else {
        "material:volume_off_rounded"
    };
    c.icon(mark, b.x + 22.5, y, 17., Some(0x9e9ea8));
    c.round(r(b.x + left, y - 2., right - left, 4.), 2., 0x242429);
    if value > 0 {
        c.round(r(b.x + left, y - 2., x - b.x - left, 4.), 2., 0x2d68df)
    }
    if dragging {
        c.round_a(r(x - 14., y - 14., 28., 28.), 14., 0x2d68df, 0.16)
    }
    c.round(r(x - 7., y - 7., 14., 14.), 7., 0x2d68df);
    c.center(
        r(b.x + b.w - 46., y - 16., 34., 32.),
        &format!("{value}%"),
        13.,
        600,
        0xf4f4f6,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn volume_panel_draws_muted_preview_offscreen() {
        let mut canvas = Canvas::new(320, 148, 1., &crate::data::fonts()).unwrap();
        canvas.start(0x171821);
        draw(&mut canvas, r(0., 52., 320., 48.), 60, false, true);
        assert!(canvas.finish());
        let buffer = canvas.snapshot().unwrap();
        assert!(buffer[(76 * 320 + 154) * 4] > 200);
        for w in [156., 210., 320.] {
            let (lo, hi) = track(w);
            assert_eq!(from_x(-1., w), 0);
            assert_eq!(from_x((lo + hi) / 2., w), 50);
            assert_eq!(from_x(w, w), 100);
        }
    }
    #[test]
    fn fine_volume_steps_are_scoped_to_one_audio_source() {
        let mut s = session::State::default();
        s.focused = true;
        s.format.audio = true;
        s.audio = false;
        s.volume = 10;
        let last = Cell::new(10);
        let carry = Cell::new(0);
        let original = Source::read(&s).unwrap();
        assert!(!original.wheel(&mut s, -60, &carry, &last));
        assert!(original.wheel(&mut s, -60, &carry, &last));
        assert_eq!((s.volume, last.get(), s.audio), (5, 5, false));
        assert!(!original.wheel(&mut s, 120, &carry, &last));
        s.audio = true;
        let current = Source::read(&s).unwrap();
        assert!(current.wheel(&mut s, -120, &carry, &last));
        assert_eq!((s.volume, last.get(), s.audio), (0, 5, false));
        s.sound_status = "permission".into();
        assert!(Source::read(&s).is_none());
    }
    #[test]
    fn volume_changes_are_local_and_never_reenable_muted_sound() {
        let session = Session::new();
        let mut s = session.state.lock().unwrap();
        s.focused = true;
        s.format.audio = true;
        s.audio = false;
        let source = Source::read(&s).unwrap();
        assert!(source.apply(&mut s, 43));
        assert!(!s.audio);
        assert!(!source.apply(&mut s, 61));
        s.audio = true;
        let source = Source::read(&s).unwrap();
        s.focus += 1;
        assert!(!source.apply(&mut s, 22));
        s.focus -= 1;
        s.epoch += 1;
        assert!(!source.apply(&mut s, 22));
        let source = Source::read(&s).unwrap();
        assert!(source.apply(&mut s, 0));
        assert!(!s.audio);
        assert_eq!(s.volume, 0);
    }
}
