//! A row belongs to the new card for input as soon as its revision arrives.
//! Keep only the outgoing visual rows until their ink has faded.
#[cfg(test)]
mod tests;
use super::{
    draw::{Layout, RowLayout},
    model::{Card, Panel, Row},
    view::Screen,
};
use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};

fn smooth(v: f32) -> f32 {
    let v = v.clamp(0., 1.);
    v * v * (3. - 2. * v)
}
fn elapsed(start: Instant, now: Instant) -> f32 {
    now.saturating_duration_since(start).as_secs_f32() * 1000.
}

#[derive(Clone, Copy)]
pub(super) struct Position {
    pub top: f32,
    pub opacity: f32,
}

pub(super) struct Outgoing {
    pub row: Row,
    pub layout: RowLayout,
    pub start: Position,
    pub checked: bool,
    since: Instant,
}

impl Outgoing {
    pub fn ink(&self, now: Instant) -> (f32, f32) {
        let ms = elapsed(self.since, now);
        let check = if self.checked { smooth(ms / 87.) } else { 0. };
        let dim = smooth((ms - if self.checked { 75. } else { 0. }) / 96.);
        (check, self.start.opacity * (1. - dim))
    }
}

pub(super) struct Reflow {
    since: Instant,
    old_height: f32,
    old_y: f32,
    anchored: bool,
    delay: f32,
    from: HashMap<String, Position>,
    pub leaving: Vec<Outgoing>,
}

impl Reflow {
    pub fn begin(
        p: &Panel,
        next: &Card,
        screen: Screen,
        old: Layout,
        prior: Option<Self>,
        confirmed: Option<&str>,
        now: Instant,
    ) -> Option<Self> {
        let current = &p.card;
        if !screen.motion
            || !current.island
            || !current.editor()
            || !next.editor()
            || p.viewer.is_some()
            || !p.error().is_empty()
            || !next.error.is_empty()
            || current.context != next.context
            || current.day != next.day
            || current.rows.len() != old.rows.len()
            || p.list.h <= 0.
        {
            return None;
        }
        let previous = prior.filter(|v| !v.finished(now));
        let remaining: HashSet<&str> = next.rows.iter().map(|v| v.key.as_str()).collect();
        let mut from = HashMap::new();
        let mut leaving = Vec::new();
        for (row, block) in current.rows.iter().zip(old.rows) {
            let start = previous.as_ref().map_or(
                Position {
                    top: block.y - p.y,
                    opacity: 1.,
                },
                |v| v.position(&row.key, block.y, p.y, now),
            );
            if start.top + block.height < -8. || start.top > p.list.h + 8. {
                continue;
            }
            if remaining.contains(row.key.as_str()) {
                from.insert(row.key.clone(), start);
            } else {
                leaving.push(Outgoing {
                    row: row.clone(),
                    layout: block,
                    start,
                    checked: confirmed == Some(row.key.as_str()),
                    since: now,
                });
            }
        }
        let delay = if leaving.iter().any(|v| v.checked) {
            108.
        } else if leaving.is_empty() {
            0.
        } else {
            46.
        };
        if let Some(previous) = previous {
            leaving.extend(
                previous
                    .leaving
                    .into_iter()
                    .filter(|v| !remaining.contains(v.row.key.as_str()) && v.ink(now).1 > 0.),
            );
        }
        Some(Self {
            since: now,
            old_height: screen.h,
            old_y: p.y,
            anchored: false,
            delay,
            from,
            leaving,
        })
    }
    fn fraction(&self, now: Instant) -> f32 {
        smooth((elapsed(self.since, now) - self.delay) / 180.)
    }
    pub fn finished(&self, now: Instant) -> bool {
        elapsed(self.since, now) >= self.delay + 180.
    }
    pub fn height(&self, target: f32, now: Instant) -> f32 {
        self.old_height + (target - self.old_height) * self.fraction(now)
    }
    pub fn entry(&self, now: Instant) -> f32 {
        smooth((elapsed(self.since, now) - self.delay - 28.) / 130.)
    }
    pub fn position(&self, key: &str, y: f32, scroll: f32, now: Instant) -> Position {
        let f = self.fraction(now);
        let end = y - scroll;
        if let Some(start) = self.from.get(key) {
            let top = start.top + self.old_y - scroll;
            Position {
                top: top + (end - top) * f,
                opacity: start.opacity + (1. - start.opacity) * f,
            }
        } else {
            Position {
                top: end + (1. - f) * 5.,
                opacity: self.entry(now),
            }
        }
    }
    pub fn anchor_scroll(&mut self, y: f32) {
        if !self.anchored {
            self.old_y = y;
            self.anchored = true;
        }
    }
}
