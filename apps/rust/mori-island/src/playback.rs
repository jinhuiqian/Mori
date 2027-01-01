//! One playback sample drives the progress strip, mixer seek bar and lyric
//! cue revision. Time comes from the host's existing media worker.
mod identity;
mod log;
pub use log::NetEaseClock;
pub(crate) mod mixer;
mod queue;
pub use queue::{around, around_id};
pub fn adjacent(
    songs: &[crate::desktop::Song],
    id: u64,
    mode: u8,
    playing: bool,
    prev: bool,
    next: bool,
) -> i32 {
    let Some(now) = songs.iter().find(|v| v.current) else {
        return 4;
    };
    let rows = songs
        .iter()
        .map(|r| QueueItem {
            id: r.id,
            index: r.index,
            current: r.current,
        })
        .collect::<Vec<_>>();
    unsafe {
        mori_island_queue_transport(
            rows.as_ptr(),
            rows.len(),
            now.id,
            id,
            mode as u32,
            playing,
            prev,
            next,
        ) as i32
    }
}
/// Return a NetEase ID only for a unique metadata and duration match.
pub fn resolve_track(title: &str, artist: &str, ms: i32) -> Option<u64> {
    if title.trim().is_empty() || artist.trim().is_empty() || ms <= 0 {
        return None;
    }
    let t = title.encode_utf16().collect::<Vec<_>>();
    let a = artist.encode_utf16().collect::<Vec<_>>();
    let current = identity::Track {
        title: Text::borrow(&t),
        artist: Text::borrow(&a),
        duration: ms,
    };
    queue::unique(&current)
}
mod solo;
mod sources;

#[repr(C)]
#[derive(Default)]
pub struct Clock {
    session: u64,
    revision: u64,
    discontinuity: u64,
    now_ns: i64,
    position: i32,
    progress: i32,
    show: bool,
    has_progress: bool,
}
#[repr(C)]
#[derive(Default)]
pub struct Sample {
    session: u64,
    id: u64,
    discontinuity: u64,
    now_ns: i64,
    offset_ms: i64,
    rate: f64,
    duration: i32,
    position: i32,
    native_position: i32,
    native: bool,
    matched: bool,
    netease: bool,
    transition: bool,
    waiting: bool,
    playing: bool,
    transport: bool,
    timeline: bool,
    seekable: bool,
}
#[repr(C)]
#[derive(Default)]
pub struct Display {
    id: u64,
    revision: u64,
    rate: f64,
    position: i32,
    duration_s: i32,
    elapsed_s: i32,
    progress: i32,
    has_progress: bool,
    seekable: bool,
}
const _: () = {
    assert!(std::mem::size_of::<Clock>() == 48);
    assert!(std::mem::size_of::<Sample>() == 72 && std::mem::offset_of!(Sample, native) == 60);
    assert!(
        std::mem::size_of::<Display>() == 48 && std::mem::offset_of!(Display, has_progress) == 40
    );
};

impl Clock {
    fn step(&mut self, s: &Sample) -> Display {
        let native = s.native || s.matched;
        let available = native || s.timeline;
        // The native log is accurate at normal speed. Only a matching system
        // session can supply a valid rate for variable speed playback.
        let log =
            native && !(s.matched && s.timeline && s.rate > 0. && (s.rate - 1.).abs() > 0.001);
        let rate = if log { 1. } else { s.rate };
        let projected = s.position as f64 + s.rate * s.offset_ms as f64;
        let position = if log {
            s.native_position
        } else {
            projected.min(s.duration as f64) as i32
        };
        let mut out = Display {
            position,
            rate,
            ..Display::default()
        };
        if s.transport && !s.transition && available && s.duration >= 1000 {
            out.seekable = !s.waiting && s.timeline && s.seekable;
            out.duration_s = s.duration / 1000;
            out.elapsed_s = (position / 1000).clamp(0, out.duration_s);
        }
        let show = s.playing && s.transport && !s.waiting && !s.transition;
        let elapsed = s.now_ns.saturating_sub(self.now_ns) / 1_000_000;
        let error = position as f64 - self.position as f64 - rate * elapsed as f64;
        let jumped = s.session != self.session
            || self.show != show
            || (native && self.discontinuity != s.discontinuity)
            || (self.show && error.abs() > 350.);
        if jumped {
            self.revision = self.revision.wrapping_add(1);
        }
        if show && available && s.duration > 0 {
            let units = (position as i64 * 1000 / s.duration as i64) as i32;
            out.progress = if jumped {
                units
            } else {
                units.max(if self.has_progress { self.progress } else { 0 })
            };
            out.has_progress = true;
        }
        self.session = s.session;
        self.discontinuity = s.discontinuity;
        self.now_ns = s.now_ns;
        self.show = show;
        self.position = position;
        self.progress = out.progress;
        self.has_progress = out.has_progress;
        out.revision = self.revision;
        // An unmatched title is never enough to request a third-party score.
        if show && s.netease && native && s.duration > 0 {
            out.id = s.id;
        }
        out
    }
}
#[no_mangle]
pub extern "C" fn mori_island_playback_sample(
    clock: &mut Clock,
    sample: &Sample,
    out: &mut Display,
) {
    *out = clock.step(sample);
}

#[no_mangle]
pub extern "C" fn mori_island_log_age(
    at: u64,
    uptime: u64,
    wall_age_ms: i64,
    historical: bool,
) -> i64 {
    let elapsed = if at <= u32::MAX as u64 {
        (uptime as u32).wrapping_sub(at as u32) as u64
    } else {
        uptime.wrapping_sub(at)
    };
    if at != 0
        && elapsed <= 86_400_000
        && (-32..=1032).contains(&wall_age_ms.saturating_sub(elapsed as i64))
    {
        elapsed as i64
    } else if historical {
        wall_age_ms.max(0)
    } else {
        0
    }
}

#[repr(C)]
#[derive(Default)]
pub struct Gate {
    played: bool,
    paused: bool,
    since: u64,
}
#[no_mangle]
pub extern "C" fn mori_island_audio_gate(
    g: &mut Gate,
    now: u64,
    changed: bool,
    playing: bool,
    hold: bool,
) -> bool {
    if changed {
        *g = Gate::default();
    }
    if playing {
        g.played = true;
        g.paused = false;
        return true;
    }
    if !g.played {
        return false;
    }
    if hold || !g.paused {
        g.paused = true;
        g.since = now;
        return true;
    }
    now >= g.since && now - g.since < 12_000
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn variable_speed_does_not_guess_a_native_match() {
        let mut clock = Clock::default();
        let mut s = Sample {
            session: 3,
            id: 401,
            matched: true,
            netease: true,
            playing: true,
            transport: true,
            timeline: true,
            seekable: true,
            duration: 180000,
            position: 1000,
            native_position: 5000,
            offset_ms: 100,
            rate: 1.,
            ..Sample::default()
        };
        let first = clock.step(&s);
        assert_eq!((first.position, first.id, first.revision), (5000, 401, 1));
        s.rate = 1.25;
        s.now_ns = 100_000_000;
        let second = clock.step(&s);
        assert_eq!(
            (second.position, second.id, second.revision),
            (1125, 401, 2)
        );
        s.matched = false;
        assert_eq!(clock.step(&s).id, 0);
        s.waiting = true;
        let paused = clock.step(&s);
        assert!(!paused.has_progress && !paused.seekable);
        s.transition = true;
        assert_eq!(clock.step(&s).duration_s, 0);
    }
    #[test]
    fn progress_only_rewinds_on_a_discontinuity_or_seek() {
        let mut clock = Clock::default();
        let mut s = Sample {
            session: 1,
            rate: 1.,
            timeline: true,
            playing: true,
            transport: true,
            duration: 100000,
            position: 5000,
            ..Sample::default()
        };
        assert_eq!(clock.step(&s).progress, 50);
        s.position = 4800;
        assert_eq!(clock.step(&s).progress, 50);
        s.position = 2500;
        assert_eq!(clock.step(&s).progress, 25);
    }
}

#[derive(Clone, Copy)]
#[repr(C)]
pub struct Text {
    ptr: *const u16,
    len: usize,
}
impl Text {
    fn units(&self) -> &[u16] {
        if self.ptr.is_null() || self.len == 0 || self.len > i32::MAX as usize {
            return &[];
        }
        // SAFETY: all media entry points synchronously borrow the C++ strings.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
}
#[repr(C)]
pub struct QueueItem {
    id: u64,
    index: i32,
    current: bool,
}
const _: () = assert!(std::mem::size_of::<QueueItem>() == 16);
/// # Safety
/// queue is a borrowed list of n items for the duration of this decision.
#[no_mangle]
pub unsafe extern "C" fn mori_island_queue_transport(
    queue: *const QueueItem,
    n: usize,
    current: u64,
    wanted: u64,
    mode: u32,
    playing: bool,
    previous: bool,
    next: bool,
) -> u32 {
    const PREVIOUS: u32 = 0;
    const NEXT: u32 = 2;
    const DIRECT: u32 = 4;
    // Jump directly for shuffle and repeat modes. A previous/next action is
    // exact only for an adjacent queue item on a sequential, playing source.
    if current == 0 || wanted == 0 || !playing || !matches!(mode, 1 | 4) || queue.is_null() {
        return DIRECT;
    }
    let mut from = -1;
    let mut to = -1;
    for item in unsafe { std::slice::from_raw_parts(queue, n) } {
        if item.id == current && item.current {
            from = item.index;
        }
        if item.id == wanted && !item.current {
            to = item.index;
        }
    }
    if from >= 0 && to >= 0 {
        if next && to - from == 1 {
            return NEXT;
        }
        if previous && from - to == 1 {
            return PREVIOUS;
        }
    }
    DIRECT
}
