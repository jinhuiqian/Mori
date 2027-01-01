//! Private content never becomes a public row, a normal text-layout cache
//! entry, or the value of a child EDIT. Keep one time-limited lease per view.
use super::*;
use crate::graphics::{DocumentText, PrivateView};
use std::time::Duration;

pub(super) struct Revealed {
    pub(super) id: Arc<str>,
    pub(super) stamp: i64,
    until: Instant,
    text: zeroize::Zeroizing<String>,
    layout: Option<((u32, u32, PrivateView), DocumentText)>,
}
impl Revealed {
    pub(super) fn new(id: Arc<str>, stamp: i64, text: zeroize::Zeroizing<String>) -> Self {
        Self {
            id,
            stamp,
            until: Instant::now() + Duration::from_secs(15),
            text,
            layout: None,
        }
    }
    pub(super) fn layout(
        &mut self,
        c: &mut Canvas,
        width: f32,
        kind: PrivateView,
    ) -> Option<&DocumentText> {
        if width < 1. || self.until <= Instant::now() {
            return None;
        }
        let key = (width.to_bits(), c.text_scale().to_bits(), kind);
        if self.layout.as_ref().is_none_or(|(prior, _)| *prior != key) {
            self.layout = c
                .private_text(&self.text, width, kind)
                .map(|layout| (key, layout));
        }
        self.layout.as_ref().map(|(_, layout)| layout)
    }
}
impl Records {
    pub fn private_pinned(&self, i: usize) -> bool {
        self.view
            .hidden
            .get(i)
            .and_then(|v| self.view.private_info.get(&v.0))
            .is_some_and(|v| v.pinned)
    }
    pub fn index_revealed(&self, i: usize) -> bool {
        self.view
            .hidden
            .get(i)
            .is_some_and(|v| self.is_revealed(&v.0, v.2))
    }
    pub(super) fn is_revealed(&self, id: &Arc<str>, stamp: i64) -> bool {
        self.revealed
            .as_ref()
            .is_some_and(|s| s.id == *id && s.stamp == stamp && s.until > Instant::now())
    }
    pub fn conceal(&mut self) -> bool {
        self.reveal_pending = None;
        self.revealed.take().is_some()
    }
    pub fn disclosure_delay(&self, now: Instant) -> Option<u32> {
        self.revealed.as_ref().map(|s| {
            s.until
                .saturating_duration_since(now)
                .as_millis()
                .clamp(1, 15000) as u32
        })
    }
    pub fn expire_disclosure(&mut self, now: Instant) -> bool {
        if self.revealed.as_ref().is_some_and(|s| now >= s.until) {
            self.revealed = None;
            true
        } else {
            false
        }
    }
}
