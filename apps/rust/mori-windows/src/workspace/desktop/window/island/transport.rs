//! An in-flight seek only affects the visible timeline. Vocal timing keeps
//! following actual player samples, including rejected and superseded seeks.
use super::{millis, source, Hit, Island, Track};

#[derive(Clone, Copy)]
pub(super) struct Request {
    pub track: u64,
    pub action: Hit,
    pub serial: u64,
    pub until: u64,
}
#[derive(Clone, Copy)]
pub(super) struct Seek {
    pub track: u64,
    pub serial: u64,
    pub start: u64,
    pub position: i32,
}
impl Seek {
    fn predicted(self, sample: &Track, now: u64) -> i32 {
        let extra = if sample.playing {
            (now.saturating_sub(self.start).min(1400) as f64 * sample.rate) as i32
        } else {
            0
        };
        self.position
            .saturating_add(extra)
            .clamp(0, sample.length.max(0))
    }
}
impl Island {
    pub(super) fn issue_transport(&mut self, hit: Hit, ratio: f32) {
        let queued = matches!(hit, Hit::Queue | Hit::Mode | Hit::SelectSong(_));
        if queued && self.waiting_for.is_some() {
            return;
        }
        let now = millis();
        let track = self.track.id;
        let command = source::Command::Control(track, hit, ratio);
        let Some(serial) = self.source.as_ref().and_then(|s| s.issue(command)) else {
            self.notice = "播放器暂未响应";
            self.until = now + 1800;
            return;
        };
        if queued || hit == Hit::Seek {
            self.notice = "";
            self.until = 0;
        }
        if queued {
            self.waiting_for = Some(Request {
                track,
                action: hit,
                serial,
                until: now + 4500,
            })
        }
        if hit == Hit::Seek {
            self.pending_seek = Some(Seek {
                track,
                serial,
                start: now,
                position: (self.track.length as f64 * ratio.clamp(0., 1.) as f64).round() as i32,
            });
        } else if matches!(hit, Hit::Next | Hit::Previous | Hit::SelectSong(_)) {
            self.pending_seek = None;
        }
    }
    pub(super) fn timeline_position(&self, now: u64) -> i32 {
        self.pending_seek
            .filter(|seek| seek.track == self.track.id)
            .map_or_else(
                || self.position(now),
                |seek| seek.predicted(&self.track, now),
            )
    }
    pub(super) fn observe_seek(&mut self, track: &Track, observed: u64, applied: u64) {
        let Some(seek) = self.pending_seek else {
            return;
        };
        if seek.track != track.id || !track.seek || track.length < 1000 {
            self.pending_seek = None;
        } else if applied >= seek.serial
            && observed >= seek.start
            && (track.elapsed.abs_diff(seek.position) <= 750
                || track.elapsed.abs_diff(seek.predicted(track, observed)) <= 750)
        {
            self.pending_seek = None;
            self.display.seek();
        }
    }
    pub(super) fn answer_transport(
        &mut self,
        id: u64,
        action: Hit,
        serial: u64,
        problem: Option<&'static str>,
        now: u64,
    ) {
        if id != self.track.id {
            return;
        }
        if matches!(action, Hit::Queue | Hit::Mode | Hit::SelectSong(_)) {
            if !self
                .waiting_for
                .is_some_and(|r| r.track == id && r.action == action && r.serial == serial)
            {
                return;
            }
            self.waiting_for = None;
        } else if action == Hit::Seek {
            if !self
                .pending_seek
                .is_some_and(|r| r.track == id && r.serial == serial)
            {
                return;
            }
            if problem.is_some() {
                self.pending_seek = None
            }
        }
        if let Some(reason) = problem {
            self.notice = reason;
            self.until = now + 1800
        }
    }
    pub(super) fn expire_seek(&mut self, now: u64) {
        if self
            .pending_seek
            .is_some_and(|s| now.saturating_sub(s.start) >= 1400)
        {
            self.pending_seek = None;
            self.dirty = true;
        }
    }
}
