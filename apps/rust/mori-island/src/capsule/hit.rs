//! Pointer targets are measured against the revealed strip, not the desired
//! width. Keep one-pixel dead zones during closes, and never let an occluded
//! recording control, incomplete transfer or retracting notice receive a click.
use super::notice::{TaskActions, EYE_GAP, INSET};
use crate::{
    interaction::{mori_island_record_target, Strip, BACK, CANCEL, DISCARD, PAUSE, SAVE},
    layout::{px, Segments},
};

#[repr(u32)]
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Target {
    None,
    Face,
    StripMute,
    StripVolume,
    Copy,
    Message,
    NoticeTodoOpen,
    NoticeTodoPrimary,
    NoticeTodoSnooze,
    Music,
    MusicToggle,
    Todo,
    Shelf,
    Transfer,
    RecPause,
    RecStop,
    RecCancel,
    RecDiscard,
    RecReturn,
    RecResult,
}

#[repr(C)]
#[derive(Default)]
pub struct HitView {
    parts: Segments,
    strip: Strip,
    width: i32,
    height: i32,
    dpi: i32,
    content: i32,
    wide: i32,
    visual_width: f32,
    drop: bool,
    recording: bool,
    receipt: bool,
    transfer: bool,
    arrival: bool,
    open: bool,
    notice: bool,
    code: bool,
    todo: bool,
    ready: bool,
    copying: bool,
    pending: bool,
    checklist: bool,
    volume: bool,
    transport: bool,
    toggle: bool,
}
const _: () =
    assert!(std::mem::size_of::<HitView>() == 108 && std::mem::offset_of!(HitView, drop) == 92);

impl HitView {
    fn px(&self, dip: i32) -> i32 {
        px(dip, self.dpi)
    }
    fn scale(&self) -> f32 {
        self.dpi as f32 / 96.
    }
    fn record(&self, x: i32) -> Target {
        let inset = if self.strip.face { self.height } else { 0 };
        let end = self.width - inset;
        if x >= end {
            return Target::Face;
        }
        if self.receipt {
            return if x < end - self.px(self.strip.zone_dip) {
                Target::None
            } else {
                Target::RecResult
            };
        }
        let exposed = (self.visual_width - inset as f32) / self.scale();
        match mori_island_record_target(&self.strip, (end - x) as f32 / self.scale(), exposed) {
            PAUSE => Target::RecPause,
            SAVE => Target::RecStop,
            CANCEL => Target::RecCancel,
            DISCARD => Target::RecDiscard,
            BACK => Target::RecReturn,
            _ => Target::None,
        }
    }
    fn audio(&self, x: i32, end: i32) -> Target {
        if x >= end || end < self.px(44) {
            return Target::None;
        }
        let left = x < self.px(34);
        if self.volume {
            return if left {
                Target::StripMute
            } else {
                Target::StripVolume
            };
        }
        let wide = end >= self.wide && self.transport && self.toggle;
        let toggle = if wide {
            x >= end - self.px(36)
        } else {
            left && self.toggle
        };
        if toggle {
            Target::MusicToggle
        } else {
            Target::Music
        }
    }
    fn message(&self, x: i32, end: i32) -> Target {
        if self.todo {
            if !self.ready || self.pending {
                return Target::None;
            }
            let actions =
                TaskActions::new(end as f32 / self.scale() - EYE_GAP as f32, self.checklist);
            return actions.hit(x as f32 / self.scale());
        }
        if !self.code {
            return Target::Message;
        }
        if !self.copying && self.ready {
            Target::Copy
        } else {
            Target::None
        }
    }
    fn hit(&self, x: i32, y: i32) -> Target {
        if self.dpi <= 0 || x < 0 || y < 0 || x >= self.width || y >= self.height {
            return Target::None;
        }
        if self.drop {
            return Target::Shelf;
        }
        if self.recording || self.receipt {
            return self.record(x);
        }
        let edge = self.width - self.height;
        if x >= edge {
            return Target::Face;
        }
        let parts = self.parts;
        let todo = edge - parts.todo;
        if parts.todo > 0 && x >= todo {
            return if parts.todo.min(edge) >= self.px(29) {
                Target::Todo
            } else {
                Target::None
            };
        }
        let shelf = todo - parts.shelf;
        if parts.shelf > 0 && x >= shelf {
            return if parts.shelf.min(todo) >= self.px(24) {
                Target::Shelf
            } else {
                Target::None
            };
        }
        let end = shelf - parts.transfer;
        if parts.transfer != 0 && x >= end {
            return if self.transfer && shelf >= parts.transfer - 1 {
                Target::Transfer
            } else {
                Target::None
            };
        }
        // Copying can be requested before revealing a code. The incoming field
        // must have enough space and may not overlap the retiring music strip.
        if self.arrival && self.code && self.notice {
            let available = edge - self.px(EYE_GAP + INSET);
            let left = edge - self.px(self.content.saturating_add(EYE_GAP));
            return if available >= self.px(66)
                && x >= self.px(4).max(left)
                && self.ready
                && !self.copying
            {
                Target::Copy
            } else {
                Target::None
            };
        }
        if !self.open || x < self.px(4) {
            return Target::None;
        }
        if parts.media > 0 {
            return self.audio(x, end);
        }
        if self.notice {
            return self.message(x, edge);
        }
        Target::None
    }
}

#[no_mangle]
pub extern "C" fn mori_island_capsule_target(view: &HitView, x: i32, y: i32) -> Target {
    view.hit(x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrival_has_no_clickable_trailing_content() {
        let mut v = HitView {
            width: 225,
            height: 36,
            dpi: 96,
            content: 110,
            notice: true,
            code: true,
            ready: true,
            arrival: true,
            ..Default::default()
        };
        assert_eq!(v.hit(69, 9), Target::None);
        assert_eq!(v.hit(70, 9), Target::Copy);
        v.copying = true;
        assert_eq!(v.hit(70, 9), Target::None);
        v.copying = false;
        v.width = 125;
        assert_eq!(v.hit(70, 9), Target::None);
        v.width = 126;
        assert_eq!(v.hit(70, 9), Target::Copy);
    }
    #[test]
    fn checklist_never_inherits_a_hidden_complete_button() {
        let mut v = HitView {
            width: 254,
            height: 36,
            dpi: 96,
            notice: true,
            todo: true,
            ready: true,
            open: true,
            ..Default::default()
        };
        assert_eq!(v.hit(115, 5), Target::NoticeTodoPrimary);
        assert_eq!(v.hit(136, 5), Target::None);
        assert_eq!(v.hit(141, 5), Target::NoticeTodoSnooze);
        v.checklist = true;
        assert_eq!(v.hit(115, 5), Target::NoticeTodoOpen);
        v.pending = true;
        assert_eq!(v.hit(141, 5), Target::None);
    }
}
