//! One geometry for the painted and draggable main-pane thumb. Coordinates
//! are logical DIPs throughout, including while the pointer is captured.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum ScrollPane {
    Tasks,
    TaskRail,
    Categories,
    Clipboard,
    Favorites,
    Images,
    Transfers(bool),
    TransferQueue,
    Album,
    Settings,
    Storage,
    Disk(super::super::disk::View),
}

#[derive(Clone, Copy)]
struct Track {
    owner: ScrollPane,
    bar: R,
    thumb: R,
    max: f32,
}

#[derive(Default)]
pub(in super::super) struct Scrollbar {
    current: Option<Track>,
    grab: Option<(ScrollPane, f32)>,
    pub(in super::super) hover: bool,
}

pub(in super::super) enum ThumbEvent {
    Pass,
    Taken,
    Move(f32),
}
impl Scrollbar {
    pub(in super::super) fn viewport(&self) -> f32 {
        self.current.map_or(0., |t| t.bar.h)
    }
    pub(in super::super) fn over_thumb(&self, x: f32, y: f32) -> bool {
        self.current
            .is_some_and(|t| t.thumb.inset(-2.).contains(x, y))
    }
    #[cfg(test)]
    pub(in super::super) fn bounds(&self) -> Option<R> {
        self.current.map(|t| t.thumb)
    }
    pub(in super::super) fn start_frame(&mut self) {
        self.current = None;
    }
    pub(in super::super) fn cancel(&mut self) {
        self.grab = None;
        self.hover = false;
    }
    pub(in super::super) fn held(&self) -> bool {
        self.grab.is_some()
    }
    pub(in super::super) fn pointer(
        &mut self,
        owner: Option<ScrollPane>,
        x: f32,
        y: f32,
        down: bool,
        up: bool,
    ) -> ThumbEvent {
        let track = self.current.filter(|t| Some(t.owner) == owner);
        self.hover = track.is_some_and(|t| t.thumb.inset(-2.).contains(x, y));
        if down {
            self.grab = None;
            if let Some(t) = track.filter(|_| self.hover) {
                self.grab = Some((t.owner, ((y - t.thumb.y) / t.thumb.h).clamp(0., 1.)));
                return ThumbEvent::Taken;
            }
        }
        if let Some((source, anchor)) = self.grab {
            if up {
                self.grab = None;
            }
            if let Some(t) = track.filter(|t| t.owner == source) {
                // Preserve the grab fraction when a file arrives, a wrapped
                // row changes height, or the window changes size.
                let span = t.bar.h - t.thumb.h;
                let t_y = y - t.bar.y - anchor * t.thumb.h;
                return ThumbEvent::Move((t_y / span).clamp(0., 1.) * t.max);
            }
            // The original list was replaced during capture. Consume release
            // without touching the next page, even over one of its buttons.
            return ThumbEvent::Taken;
        }
        ThumbEvent::Pass
    }
}

impl Ui<'_> {
    pub(in super::super) fn scrollbar(
        &mut self,
        owner: ScrollPane,
        view: R,
        offset: f32,
        max: f32,
        minimum: f32,
        alpha: f32,
    ) {
        if max <= 0. || view.h <= minimum || view.w <= 8. {
            return;
        }
        let inset = match owner {
            ScrollPane::Favorites | ScrollPane::Clipboard | ScrollPane::Settings => 5.,
            ScrollPane::Storage => 7.,
            ScrollPane::Album => 3.,
            _ => 4.,
        };
        let height = (view.h * view.h / (view.h + max)).max(minimum).min(view.h);
        if height >= view.h {
            return;
        }
        let bar = r(view.x + view.w - inset, view.y, 3., view.h);
        let thumb = r(
            bar.x,
            bar.y + (bar.h - height) * (offset / max).clamp(0., 1.),
            bar.w,
            height,
        );
        let state = if matches!(owner, ScrollPane::TaskRail | ScrollPane::Categories) {
            &mut self.inputs.rail_bar
        } else {
            &mut self.inputs.scrollbar
        };
        state.current = Some(Track {
            owner,
            bar,
            thumb,
            max,
        });
        let opacity = if state.grab.is_some_and(|(key, _)| key == owner) {
            0.76
        } else if state.hover {
            alpha.max(0.50)
        } else {
            alpha
        };
        self.c.round_a(thumb, 1.5, self.p.muted, opacity);
    }
}

#[cfg(test)]
#[test]
fn thumb_drag_tracks_the_visible_span_and_keeps_its_owner() {
    let pane = ScrollPane::Favorites;
    let track = Track {
        owner: pane,
        bar: r(300., 60., 3., 240.),
        thumb: r(300., 100., 3., 60.),
        max: 720.,
    };
    let mut state = Scrollbar {
        current: Some(track),
        ..Default::default()
    };
    assert!(matches!(
        state.pointer(Some(pane), 290., 110., true, false),
        ThumbEvent::Pass
    ));
    assert!(matches!(
        state.pointer(Some(pane), 301., 115., true, false),
        ThumbEvent::Taken
    ));
    assert!(
        matches!(state.pointer(Some(pane),12.,115.,false,false),ThumbEvent::Move(v) if v==160.)
    );
    assert!(matches!(
        state.pointer(Some(pane), 12., -30., false, false),
        ThumbEvent::Move(0.)
    ));
    state.current = Some(Track {
        thumb: r(300., 60., 3., 40.),
        max: 1200.,
        ..track
    });
    assert!(
        matches!(state.pointer(Some(pane),-45.,170.,false,false),ThumbEvent::Move(v) if v==600.)
    );
    assert!(
        matches!(state.pointer(Some(pane),-45.,420.,false,false),ThumbEvent::Move(v) if v==1200.)
    );
    assert!(matches!(
        state.pointer(Some(ScrollPane::Settings), 301., 120., false, true),
        ThumbEvent::Taken
    ));
    assert!(!state.held());
}
