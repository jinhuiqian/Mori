//! Stateful adapter for the original desktop placement rules.
use super::*;
use crate::desktop::Place;
fn rect([left, top, right, bottom]: [i32; 4]) -> Rect {
    Rect {
        left,
        top,
        right,
        bottom,
    }
}
#[derive(Default)]
pub struct Position {
    history: History,
    desk: Workspace,
    reading: Reading,
    places: WindowPlaces,
    motion: Motion,
    focus: Focus,
    avoidance: Avoidance,
    clear_after: u64,
    visited: bool,
}
impl Position {
    pub fn monitor(&mut self, candidate: usize, pinned: bool, now: u64, boundary: bool) -> usize {
        if pinned && self.focus.current != candidate {
            self.focus = Focus::default();
        }
        mori_lyrics_display(&mut self.focus, candidate, pinned, now, boundary);
        self.focus.current
    }
    pub fn held(&mut self, window: usize, now: u64) -> bool {
        if self.motion.held && self.motion.dragging && self.motion.previous == window {
            self.motion.until = now.saturating_add(95);
            true
        } else {
            false
        }
    }
    pub fn moving(
        &mut self,
        window: usize,
        frame: [i32; 4],
        button: bool,
        system: bool,
        now: u64,
    ) -> bool {
        mori_lyrics_window(&mut self.motion, window, rect(frame), button, system, now)
    }
    pub fn setup(
        &mut self,
        now: u64,
        window: usize,
        pid: u32,
        work: [i32; 4],
        foreground: [i32; 4],
        caret: [i32; 4],
        panel: [i32; 4],
        neighbors: [[i32; 4]; 8],
        mouse: (i32, i32),
        scale: f32,
        passage: f32,
    ) {
        self.desk = Workspace {
            work: rect(work),
            foreground: rect(foreground),
            caret: rect(caret),
            panel: rect(panel),
            neighbors: neighbors.map(rect),
            mouse: Point {
                x: mouse.0,
                y: mouse.1,
            },
            has_mouse: true,
            scale,
            passage_em: passage,
            margins: self.history.accepted,
        };
        self.visited = mori_lyrics_enter(
            &mut self.places,
            &self.desk,
            window,
            pid,
            now,
            &mut self.reading.suggestion,
        );
        if self.visited {
            self.history = History::default();
            self.desk.margins = Default::default();
        }
    }
    pub fn margin(&self, side: i32) -> (i32, i32, i32) {
        let a = self.desk.page_margin(side);
        if a.bounds().coverage(self.desk.foreground) < 0.985 || self.desk.typing(a.bounds()) {
            return (0, 0, 0);
        }
        (a.center.x, a.center.y, a.width)
    }
    pub fn update(&mut self, blank: u32, bright: u32, edge: bool) {
        let sample = Sample {
            blank,
            bright,
            edge,
            valid: true,
        };
        mori_lyrics_margin_update(&mut self.history, &sample);
        self.desk.margins = self.history.accepted;
    }
    pub fn resolve(
        &mut self,
        now: u64,
        boundary: bool,
        drawn: [i32; 3],
        pin: Option<(i32, i32)>,
        button: bool,
        menu: bool,
    ) -> Place {
        let [w, h, offset] = drawn;
        let size = Size { w, h };
        let moved = self.reading.update(
            &self.desk,
            size,
            now,
            pin.map(|(x, y)| Point { x, y }),
            boundary,
            offset,
        );
        let a = self.reading.anchor;
        if pin.is_none()
            && (moved || boundary || self.visited)
            && self.reading.suggestion.width == 0
        {
            mori_lyrics_remember(&mut self.places, &self.desk, &a, now);
        }
        let actual = if w > 0 {
            a.frame(size, offset)
        } else {
            a.bounds()
        };
        let drag = button && actual.contains(self.desk.mouse);
        if mori_lyrics_avoid(&mut self.avoidance, actual, &self.desk, now, drag) {
            self.clear_after = now.saturating_add(100);
        }
        let r = self.desk.work;
        let levels = if a.in_page && self.desk.margins.known {
            [if self.desk.margins.bright & a.bit() != 0 {
                255
            } else {
                0
            }; 5]
        } else {
            [-1; 5]
        };
        Place {
            x: a.center.x,
            y: a.center.y,
            width: a.width,
            em: a.em,
            side: a.side,
            area: [r.left, r.top, r.right, r.bottom],
            levels,
            avoid: menu || now < self.clear_after,
        }
    }
}
#[test]
fn changing_workspaces_waits_for_a_phrase_and_a_real_window_move() {
    let mut p = Position::default();
    assert_eq!(p.monitor(1, false, 100, true), 1);
    assert_eq!(p.monitor(2, false, 250, false), 1);
    assert_eq!(p.monitor(2, false, 2010, false), 1);
    assert_eq!(p.monitor(2, false, 2020, true), 2);
    let r = [270, 45, 1190, 910];
    assert!(!p.moving(33, r, false, false, 1000));
    assert!(!p.moving(33, r, true, false, 1020));
    assert!(p.moving(33, [273, 47, 1193, 912], true, false, 1025));
    assert!(p.held(33, 1040));
    assert!(p.moving(33, r, false, false, 1080));
    assert!(!p.moving(33, r, false, false, 1170));
    let work = [0, 0, 2560, 1392];
    let install = |p: &mut Position, n| {
        p.setup(
            n,
            9,
            7,
            work,
            work,
            [0; 4],
            [0; 4],
            [[0; 4]; 8],
            (810, 211),
            1.,
            8.,
        )
    };
    install(&mut p, 3000);
    let a = p.resolve(3000, true, [0; 3], None, false, false);
    p.update(3, 3, true);
    let b = p.resolve(3100, false, [300, 70, 0], None, false, false);
    assert_eq!((a.x, a.y), (b.x, b.y));
    p.update(3, 3, true);
    let c = p.resolve(3700, false, [300, 70, 0], None, false, false);
    assert_eq!((a.x, a.y), (c.x, c.y));
    let d = p.resolve(4800, true, [300, 70, 0], None, false, false);
    assert_ne!(d.side, 0);
    install(&mut p, 5000);
    assert!(
        p.resolve(5000, false, [300, 70, 0], None, false, true)
            .avoid
    );
}
