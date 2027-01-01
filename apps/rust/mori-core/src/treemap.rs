//! Exact treemap geometry shared with the existing desktop painter. Only IDs,
//! byte counts, expansion flags and dimensions enter this function. The UI
//! retains all text, graphics, application actions and accessibility labels.
use std::cmp::Reverse;
use std::collections::BTreeMap;
const CAP: usize = 262_144;
const STRIDE: usize = 13;
const UNKNOWN: i64 = 1;
const EXPANDED: i64 = 2;
const REST: i64 = 4;

#[derive(Clone, Copy, Default)]
struct Rect {
    l: f64,
    t: f64,
    r: f64,
    b: f64,
}
impl Rect {
    fn new(l: f64, t: f64, w: f64, h: f64) -> Self {
        Self {
            l,
            t,
            r: l + w,
            b: t + h,
        }
    }
    fn width(self) -> f64 {
        self.r - self.l
    }
    fn height(self) -> f64 {
        self.b - self.t
    }
    fn header(self, s: f64) -> f64 {
        if self.width() < 156. * s {
            38f64.max(36. * s)
        } else {
            30f64.max(28. * s)
        }
    }
    fn fits(self, s: f64) -> bool {
        self.width() >= 84. * s + 12. && self.height() >= self.header(s) + 36. * s + 8.
    }
    fn split(self, ratio: f64, scale: f64) -> (Self, Self) {
        let (w, h) = (self.width(), self.height());
        if w >= h {
            let raw = w * (1. - ratio);
            let dock = if w >= 360. * scale {
                raw.max((w * 0.28).min(132. * scale))
            } else {
                raw
            };
            let large = (w - dock).max(0.);
            (
                Self::new(self.l, self.t, large, h),
                Self::new(self.l + large, self.t, dock, h),
            )
        } else {
            let raw = h * (1. - ratio);
            let dock = if h >= 280. * scale {
                raw.max((h * 0.28).min(96. * scale))
            } else {
                raw
            };
            let large = (h - dock).max(0.);
            (
                Self::new(self.l, self.t, w, large),
                Self::new(self.l, self.t + large, w, dock),
            )
        }
    }
}
#[derive(Clone, Copy)]
struct Item {
    id: i64,
    slot: i64,
    bytes: i64,
    flag: i64,
    folded: i64,
    focus: bool,
}
#[derive(Default)]
struct Branch {
    items: Vec<Item>,
    count: i64,
    bytes: i64,
    total: i64,
}
#[derive(Clone, Copy)]
struct Context {
    parent: i64,
    total: i64,
    depth: i64,
    group: i64,
}
struct Layout<'a> {
    scale: f64,
    buffer: &'a mut [i64],
    written: usize,
}

fn proportional(items: &[Item], area: Rect) -> Vec<Rect> {
    let mut weights = Vec::with_capacity(items.len() + 1);
    weights.push(0.);
    let mut sum = 0.;
    for item in items {
        sum += item.bytes as f64;
        weights.push(sum);
    }
    let mut rectangles = vec![Rect::default(); items.len()];
    let mut stack = vec![(0usize, items.len(), area)];
    while let Some((start, end, rc)) = stack.pop() {
        if start == end {
            continue;
        }
        if end - start == 1 {
            rectangles[start] = rc;
            continue;
        }
        let mass = weights[end] - weights[start];
        let mut split = (start + end) / 2;
        if mass > 0. {
            let half = weights[start] + mass / 2.;
            let (mut low, mut high) = (start + 1, end - 1);
            while low < high {
                let m = (low + high) / 2;
                if weights[m] < half {
                    low = m + 1
                } else {
                    high = m
                }
            }
            split = if low > start + 1 && half - weights[low - 1] < weights[low] - half {
                low - 1
            } else {
                low
            };
        }
        let ratio = if mass == 0. {
            0.5
        } else {
            (weights[split] - weights[start]) / mass
        };
        if rc.width() >= rc.height() {
            let x = rc.l + rc.width() * ratio;
            stack.push((split, end, Rect { l: x, ..rc }));
            stack.push((start, split, Rect { r: x, ..rc }));
        } else {
            let y = rc.t + rc.height() * ratio;
            stack.push((split, end, Rect { t: y, ..rc }));
            stack.push((start, split, Rect { b: y, ..rc }));
        }
    }
    rectangles
}
impl Layout<'_> {
    fn emit(&mut self, item: Item, b: Rect, ctx: Context) -> Option<()> {
        let p = self.written * STRIDE;
        let group = if ctx.depth == 0 { item.id } else { ctx.group };
        self.buffer.get_mut(p..p + STRIDE)?.copy_from_slice(&[
            ctx.parent,
            item.slot,
            ctx.depth,
            group,
            item.id,
            item.bytes,
            ctx.total,
            item.flag,
            item.folded,
            b.l.to_bits() as i64,
            b.t.to_bits() as i64,
            b.r.to_bits() as i64,
            b.b.to_bits() as i64,
        ]);
        self.written += 1;
        Some(())
    }
    fn emit_all(&mut self, items: &[Item], bounds: &[Rect], ctx: Context) -> Option<()> {
        for (e, b) in items.iter().zip(bounds) {
            self.emit(*e, *b, ctx)?
        }
        Some(())
    }
    fn grid(&mut self, items: &[Item], b: Rect, cols: usize, ctx: Context) -> Option<()> {
        if items.is_empty() || b.width() < 2. || b.height() < 2. {
            return Some(());
        }
        let rows = items.len().div_ceil(cols.max(1));
        let height = b.height() / rows as f64;
        for row in 0..rows {
            let from = row * items.len() / rows;
            let to = (row + 1) * items.len() / rows;
            let width = b.width() / (to - from).max(1) as f64;
            for (i, e) in items[from..to].iter().enumerate() {
                self.emit(
                    *e,
                    Rect::new(
                        b.l + i as f64 * width,
                        b.t + row as f64 * height,
                        width,
                        height,
                    ),
                    ctx,
                )?;
            }
        }
        Some(())
    }
    fn collapse(items: &[Item], visible: usize, branch: &Branch, id: i64) -> Option<Vec<Item>> {
        let has = branch.count > 0 && branch.bytes > 0;
        if !has && items.len() <= visible {
            return Some(items.to_vec());
        }
        let keep = visible.saturating_sub(1).min(items.len());
        let mut count = if has { branch.count } else { 0 };
        let mut bytes = if has { branch.bytes } else { 0 };
        for e in &items[keep..] {
            count = count.checked_add(1)?;
            bytes = bytes.checked_add(e.bytes)?;
        }
        let mut set = items[..keep].to_vec();
        if count > 0 && bytes > 0 {
            set.push(Item {
                id: -id - 2,
                slot: -1,
                bytes,
                flag: REST,
                folded: count,
                focus: false,
            });
        }
        Some(set)
    }
    fn flat(&mut self, entries: &[Item], area: Rect, branch: &Branch, ctx: Context) -> Option<()> {
        let (w, h) = (area.width(), area.height());
        if w < 4. || h < 4. {
            return Some(());
        }
        if entries.is_empty() {
            if branch.count > 0 && branch.bytes > 0 {
                let other = Item {
                    id: -ctx.parent - 2,
                    slot: -1,
                    bytes: branch.bytes,
                    flag: REST,
                    folded: branch.count,
                    focus: false,
                };
                self.emit(other, area, ctx)?;
                // In an overflow-only branch the old painter uses the inherited group.
                self.buffer[(self.written - 1) * STRIDE + 3] = ctx.group;
            }
            return Some(());
        }
        let rects = proportional(entries, area);
        let (mut large, mut small) = (Vec::new(), Vec::new());
        for (&e, b) in entries.iter().zip(&rects) {
            if b.width() >= 72. * self.scale && b.height() >= 38. * self.scale {
                large.push(e)
            } else {
                small.push(e)
            }
        }
        if small.is_empty() && !(branch.count > 0 && branch.bytes > 0) {
            return self.emit_all(entries, &rects, ctx);
        }
        let strip_w = 92. * self.scale;
        let strip_h = 32. * self.scale;
        let cols = ((w / strip_w).floor() as usize).max(1);
        if !large.is_empty() && h >= strip_h * 2.5 && w >= strip_w * 0.9 {
            let rows = (((h * 0.36) / strip_h).floor() as usize).clamp(1, 5);
            let strip = Self::collapse(&small, cols.saturating_mul(rows), branch, ctx.parent)?;
            if strip.is_empty() {
                return self.emit_all(&large, &proportional(&large, area), ctx);
            }
            let strip_h = (h * 0.38).min(strip.len().div_ceil(cols) as f64 * strip_h);
            let top = h - strip_h;
            self.emit_all(
                &large,
                &proportional(&large, Rect::new(area.l, area.t, w, top)),
                ctx,
            )?;
            return self.grid(
                &strip,
                Rect::new(area.l, area.t + top, w, strip_h),
                cols,
                ctx,
            );
        }
        let rows = ((h / strip_h).floor() as usize).max(1);
        let set = Self::collapse(
            entries,
            cols.saturating_mul(rows).max(2),
            branch,
            ctx.parent,
        )?;
        let compact = proportional(&set, area);
        if compact
            .iter()
            .all(|r| r.width() >= 52. * self.scale && r.height() >= 26. * self.scale)
        {
            self.emit_all(&set, &compact, ctx)
        } else {
            self.grid(&set, area, cols, ctx)
        }
    }
    fn branch(
        &mut self,
        graph: &BTreeMap<i64, Branch>,
        parent: i64,
        area: Rect,
        depth: i64,
        group: i64,
    ) -> Option<()> {
        if depth > 8 || area.width() < 4. || area.height() < 4. {
            return Some(());
        }
        let Some(b) = graph.get(&parent) else {
            return Some(());
        };
        let ctx = Context {
            parent,
            depth,
            group,
            total: b.total,
        };
        if let Some(idx) = b.items.iter().position(|e| {
            e.focus
                && graph
                    .get(&e.id)
                    .is_some_and(|child| !child.items.is_empty())
        }) {
            let mut e = b.items[idx];
            let has_dock = b.items.len() > 1 || b.count > 0;
            let (focus, dock) = if !has_dock {
                (area, Rect::default())
            } else {
                let natural = e.bytes as f64 / b.total as f64;
                let ratio = if b.items.len() == 2 && b.count == 0 {
                    natural.clamp(0.74, 0.86)
                } else {
                    natural.clamp(0.72, 0.82)
                };
                area.split(ratio, self.scale)
            };
            if focus.fits(self.scale) {
                e.flag |= EXPANDED;
                self.emit(e, focus, ctx)?;
                let content = Rect {
                    l: focus.l + 4.,
                    t: focus.t + focus.header(self.scale),
                    r: focus.r - 4.,
                    b: focus.b - 4.,
                };
                self.branch(
                    graph,
                    e.id,
                    content,
                    depth + 1,
                    if depth == 0 { e.id } else { group },
                )?;
                if has_dock {
                    let mut siblings = b.items.clone();
                    siblings.remove(idx);
                    self.flat(&siblings, dock, b, ctx)?;
                }
                return Some(());
            }
        }
        self.flat(&b.items, area, b, ctx)
    }
}

pub fn layout(words: &mut [i64], input: usize, w: f64, h: f64, scale: f64) -> Option<usize> {
    if !w.is_finite()
        || !h.is_finite()
        || !scale.is_finite()
        || !(0.05..=16.).contains(&scale)
        || w > 100000.
        || h > 100000.
    {
        return None;
    }
    if input < 3 || input > words.len() {
        return None;
    }
    let (data, out) = words.split_at_mut(input);
    let mut graph = BTreeMap::<i64, Branch>::new();
    let (root, unknown, count) = (data[0], data[1], data[2]);
    if !(0..=1024).contains(&count) || !(0..=i32::MAX as i64).contains(&root) {
        return None;
    }
    let mut cursor = 3;
    for _ in 0..count {
        let header = data.get(cursor..cursor + 4)?;
        cursor += 4;
        let id = header[0];
        let bytes = header[2].max(0);
        if !(0..=i32::MAX as i64).contains(&id) || !(0..=16384).contains(&header[3]) {
            return None;
        }
        let mut branch = Branch {
            bytes,
            count: if bytes > 0 { header[1].max(0) } else { 0 },
            ..Default::default()
        };
        for slot in 0..header[3] {
            let row = data.get(cursor..cursor + 3)?;
            cursor += 3;
            let len = row[1];
            if len <= 0 {
                continue;
            }
            branch.items.push(Item {
                id: row[0],
                slot,
                bytes: len,
                flag: 0,
                folded: 0,
                focus: row[2] == 1,
            });
        }
        graph.insert(id, branch);
    }
    if cursor != data.len() {
        return None;
    }
    if root == 0 && unknown > 0 {
        graph.entry(0).or_default().items.push(Item {
            id: -1,
            slot: -1,
            bytes: unknown,
            flag: UNKNOWN,
            folded: 0,
            focus: false,
        });
    }
    for b in graph.values_mut() {
        b.total = b
            .items
            .iter()
            .try_fold(b.bytes, |total, e| total.checked_add(e.bytes))?;
        b.items
            .sort_unstable_by_key(|item| (Reverse(item.bytes), item.id));
    }
    let mut output = Layout {
        scale,
        buffer: out,
        written: 0,
    };
    output.branch(&graph, root, Rect::new(0., 0., w, h), 0, 0)?;
    Some(output.written)
}

#[no_mangle]
pub extern "C" fn mori_map_alloc(words: i32) -> *mut i64 {
    if words < 3 || words as usize > CAP {
        return std::ptr::null_mut();
    }
    Box::into_raw(vec![0_i64; words as usize].into_boxed_slice()).cast()
}
/// # Safety
/// Release the original allocation exactly once, with its original size.
#[no_mangle]
pub unsafe extern "C" fn mori_map_free(words: *mut i64, count: i32) {
    if !words.is_null() && words.is_aligned() && (3..=CAP as i32).contains(&count) {
        let slice = std::ptr::slice_from_raw_parts_mut(words, count as usize);
        unsafe {
            drop(Box::from_raw(slice));
        }
    }
}
/// # Safety
/// Only call on a live, exclusively owned mori_map_alloc allocation.
#[no_mangle]
pub unsafe extern "C" fn mori_disk_layout(
    words: *mut i64,
    count: i32,
    input: i32,
    width: f64,
    height: f64,
    scale: f64,
) -> i32 {
    if words.is_null() || !words.is_aligned() || !(3..=CAP as i32).contains(&count) || input < 0 {
        return -1;
    }
    std::panic::catch_unwind(|| {
        let data = unsafe { std::slice::from_raw_parts_mut(words, count as usize) };
        layout(data, input as usize, width, height, scale).map_or(-1, |n| n as i32)
    })
    .unwrap_or(-1)
}
