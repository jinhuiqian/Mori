//! Keyed placement for visible, single-column rows. Retain positions only,
//! never clipboard data, names, thumbnails or a snapshot of the previous page.
use std::{
    collections::{hash_map::DefaultHasher, HashMap},
    hash::{Hash, Hasher},
    time::Instant,
};

#[derive(Default)]
pub(crate) struct Placement {
    now: Option<Instant>,
    active: bool,
    rows: HashMap<u64, Row>,
}
struct Row {
    seen: bool,
    count: usize,
    scroll: f32,
    target: f32,
    start: Option<(Instant, f32)>,
}
impl Row {
    fn top(&mut self, now: Instant) -> f32 {
        let Some((at, from)) = self.start else {
            return self.target;
        };
        let t = now.saturating_duration_since(at).as_secs_f32() / 0.17;
        if t >= 1. {
            self.start = None;
            return self.target;
        }
        from + (self.target - from) * crate::ui::bezier(t, false)
    }
}
impl Placement {
    pub fn begin(&mut self, now: Instant, enabled: bool) {
        self.now = enabled.then_some(now);
        self.active = false;
        if !enabled {
            self.rows.clear();
        }
        for row in self.rows.values_mut() {
            row.seen = false;
        }
    }
    pub fn y(&mut self, key: impl Hash, count: usize, scroll: f32, top: f32) -> f32 {
        let Some(now) = self.now else { return top };
        let mut hash = DefaultHasher::new();
        key.hash(&mut hash);
        let row = self.rows.entry(hash.finish()).or_insert(Row {
            seen: false,
            count,
            scroll,
            target: top,
            start: None,
        });
        // Ordinary scrolling, filtering, a new scene and drag feedback must
        // never chase the pointer. Only close a nearby gap in a shorter list.
        if row.scroll != scroll || row.seen {
            row.start = None;
        } else if row.target != top {
            let current = row.top(now);
            row.start = (row.count > count && (0.5..=200.).contains(&(current - top)))
                .then_some((now, current));
        }
        row.seen = true;
        row.target = top;
        row.scroll = scroll;
        row.count = count;
        let y = row.top(now);
        self.active |= row.start.is_some();
        y
    }
    pub fn end(&mut self) -> bool {
        self.rows.retain(|_, r| r.seen);
        self.active
    }
    pub fn moving(&self) -> bool {
        self.active
    }
}

#[test]
fn placement_retargets_without_holding_on_to_removed_content() {
    use std::time::Duration;
    let mut list = Placement::default();
    let start = Instant::now();
    let mut sample = |t, count, scroll, y, on| {
        list.begin(start + Duration::from_millis(t), on);
        let shown = list.y("sample", count, scroll, y);
        (shown, list.end())
    };
    assert_eq!(sample(0, 4, 0., 140., true), (140., false));
    assert_eq!(sample(20, 3, 0., 100., true), (140., true));
    let mid = sample(86, 3, 0., 100., true).0;
    assert!(mid > 100. && mid < 140.);
    assert_eq!(sample(86, 2, 0., 60., true), (mid, true));
    assert_eq!(sample(300, 2, 0., 60., true), (60., false));
    assert_eq!(sample(310, 1, 15., 5., true), (5., false));
    assert_eq!(sample(320, 0, 15., 0., false), (0., false));
    assert!(list.rows.is_empty());
}
