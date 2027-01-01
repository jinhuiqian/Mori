//! Reuse the same bounded layout, tile palette and zoom curve as the
//! original desktop surface. Drawing and pointer areas share each frame.
use super::*;
use crate::workspace::{map::mori_workspace_spring_v1, shell::disk::mori_workspace_tiles_v1};
use std::cmp::Reverse;

#[derive(Default)]
pub(super) struct Map {
    pub root: usize,
    pub filter: String,
    applied: String,
    pub total: u64,
    pub scope_total: u64,
    pub selected: Option<usize>,
    pub ranking: Vec<usize>,
    pub expanded: Vec<usize>,
    pub top_children: Vec<usize>,

    reflow: Option<Instant>,
    cache: Option<(usize, R)>,
    rects: Vec<Tile>,
    pub revision: u64,
}
struct Tile {
    index: Option<usize>,
    name: String,
    value: String,
    bytes: String,
    area: R,
    visible: R,
    from: R,
    depth: usize,
    expanded: bool,
    overflow: bool,
    level: usize,
    folder: bool,
}
fn bounds(b: R, t: f32, start: R, goal: R) -> R {
    let sx = start.w / b.w;
    let sy = start.h / b.h;
    let blend = |x: f32, y: f32| x + (y - x) * t;
    r(
        blend(start.x + (goal.x - b.x) * sx, goal.x),
        blend(start.y + (goal.y - b.y) * sy, goal.y),
        blend(goal.w * sx, goal.w),
        blend(goal.h * sy, goal.h),
    )
}
fn rgb(v: &[f64]) -> u32 {
    let ch = |i: usize| (v[i] * 255.).round().clamp(0., 255.) as u32;
    ch(0) << 16 | ch(1) << 8 | ch(2)
}
fn header(p: Colors) -> [f64; 56] {
    let mut data = [0.; 56];
    data[0] = 1.;
    data[1] = p.dark as i32 as f64;
    data[2] = -1.;
    data[3] = planner::now() as f64;
    let colors = if p.dark {
        [0x5b9dff, 0x6ea7f8, 0x82b2f0, 0x747b8c, 0x8da4c7]
    } else {
        [0x2563eb, 0x3b76e8, 0x568ce2, 0x788496, 0x6f87ad]
    };
    for (slot, c) in data[4..].chunks_exact_mut(4).zip(
        [
            p.canvas, p.ink, p.line, p.soft, p.paper, p.accent, 0x1d2a42, p.muted,
        ]
        .into_iter()
        .chain(colors),
    ) {
        slot.copy_from_slice(&[
            ((c >> 16) & 255) as f64 / 255.,
            ((c >> 8) & 255) as f64 / 255.,
            (c & 255) as f64 / 255.,
            1.,
        ])
    }
    data
}
/// Monochrome visual weight: protected paths step back in muted gray,
/// while actionable entries scale softly by their share of space.
pub(super) fn tone(tree: &Index, id: usize, path: &Path, policy: &Policy, share: f64) -> usize {
    let n = &tree.nodes[id];
    if n.protected() || policy.blocked(path) {
        3
    } else if share >= 15. {
        0
    } else if share >= 5. {
        1
    } else if share >= 1. {
        2
    } else {
        4
    }
}
impl Map {
    pub fn select(&mut self, tree: &Index, id: usize, expand: bool) {
        let Some(node) = tree.nodes.get(id) else {
            return;
        };
        self.selected = Some(id);
        self.top_children.clear();
        for i in tree.children(id).filter(|&i| tree.nodes[i].used > 0) {
            let key = |&n: &usize| (Reverse(tree.nodes[n].used), n);
            let pos = self.top_children.partition_point(|p| key(p) < key(&i));
            if pos < 5 {
                self.top_children.insert(pos, i);
                self.top_children.truncate(5);
            }
        }
        if !expand || !node.dir() || tree.children(id).next().is_none() || id == self.root {
            return;
        }
        if let Some(n) = self.expanded.iter().position(|&v| v == id) {
            self.expanded.truncate(n);
        } else {
            let mut branch = Vec::new();
            let mut i = id;
            while i != self.root && i != 0 && branch.len() < 7 {
                branch.push(i);
                i = tree.nodes[i].parent();
            }
            if i != self.root || branch.len() > 6 {
                return;
            }
            branch.reverse();
            self.expanded = branch;
        }
        self.revision = self.revision.wrapping_add(1);
        self.reflow = Some(Instant::now());
        self.cache = None;
    }
    pub fn ranking_scope(&self) -> usize {
        self.expanded.last().copied().unwrap_or(self.root)
    }
    pub fn collapse_scope(&mut self) {
        if !self.expanded.is_empty() {
            self.expanded.clear();
            self.selected = None;
            self.revision = self.revision.wrapping_add(1);
            self.reflow = Some(Instant::now());
            self.cache = None;
        }
    }
    pub fn hovered(&self, hot: Option<Action>) -> Option<usize> {
        match hot {
            Some(Action::Disk(Button::Tile(g, id) | Button::Rank(g, id))) if g == self.revision => {
                Some(id)
            }
            _ => None,
        }
    }
    pub(super) fn changed(&mut self, tree: &Index) {
        let current = |i: usize| tree.nodes.get(i).is_some_and(|n| !n.removed());
        while !current(self.root) {
            self.root = tree.nodes.get(self.root).map_or(0, |n| n.parent());
        }
        self.expanded.retain(|i| current(*i));
        self.selected = self.selected.filter(|i| current(*i));
        if let Some(id) = self.selected {
            self.select(tree, id, false);
        } else {
            self.top_children.clear();
        }
        self.revision = self.revision.wrapping_add(1);
        self.next_sample();
    }
    pub(super) fn next_sample(&mut self) {
        self.cache = None;
        self.reflow = (!self.rects.is_empty()).then(Instant::now);
    }
    pub fn apply(&mut self) {
        let value = self.filter.trim().to_lowercase();
        if self.applied != value {
            self.applied = value;
            self.cache = None;
            self.revision = self.revision.wrapping_add(1);
            self.selected = None;
            self.expanded.clear();
            self.reflow = None;
        }
    }
    fn layout(&mut self, tree: &Index, b: R, policy: &Policy) {
        if self.cache == Some((self.root, b)) {
            return;
        }
        self.cache = Some((self.root, b));
        let before = if self.reflow.is_some() {
            self.rects
                .iter()
                .filter_map(|t| t.index.map(|id| (id, t.visible)))
                .collect::<std::collections::HashMap<_, _>>()
        } else {
            Default::default()
        };
        self.rects.clear();
        let node = &tree.nodes[self.root];
        let terms = filter::Query::new(&self.applied);
        let mut ids = tree
            .children(self.root)
            .filter(|i| {
                tree.nodes[*i].used > 0
                    && (self.applied.is_empty()
                        || terms.matches(&tree.label(*i), tree.nodes[*i].used))
            })
            .collect::<Vec<_>>();
        let key = |&i: &usize| (Reverse(tree.nodes[i].used), i);
        const MAX: usize = 1024;
        if ids.len() > MAX {
            ids.select_nth_unstable_by_key(MAX, key);
        }
        let (head, extra) = ids.split_at(ids.len().min(MAX));
        let tail = extra.iter().map(|i| tree.nodes[*i].used).sum::<u64>();
        let scope = self.ranking_scope();
        if scope == self.root {
            self.ranking = head.to_vec();
            self.ranking.sort_unstable_by_key(key);
            self.ranking.truncate(200);
            self.scope_total = ids.iter().map(|&i| tree.nodes[i].used).sum();
        } else {
            let mut scoped = tree
                .children(scope)
                .filter(|&i| tree.nodes[i].used > 0)
                .collect::<Vec<_>>();
            self.scope_total = scoped.iter().map(|&i| tree.nodes[i].used).sum();
            if scoped.len() > 200 {
                scoped.select_nth_unstable_by_key(200, key);
                scoped.truncate(200);
            }
            scoped.sort_unstable_by_key(key);
            self.ranking = scoped;
        }
        let input = 7 + head.len() * 3;
        self.total = ids.iter().map(|&i| tree.nodes[i].used).sum();
        let mut buffer = Vec::with_capacity(input + 13 * (head.len() + 2));
        let unknown = if self.applied.is_empty()
            && self.root == 0
            && tree.volume.path.parent().is_none()
            && !tree.limited
            && !tree.stopped
        {
            tree.volume
                .capacity
                .saturating_sub(tree.volume.free)
                .saturating_sub(node.used)
        } else {
            0
        };
        self.total = self.total.saturating_add(unknown);
        if scope == self.root {
            self.scope_total = self.total;
        }
        buffer.extend([
            self.root as i64,
            unknown as i64,
            1 + self.expanded.len() as i64,
            self.root as i64,
            extra.len() as i64,
            tail as i64,
            head.len() as i64,
        ]);
        for &i in head {
            buffer.extend([
                i as i64,
                tree.nodes[i].used as i64,
                i64::from(self.expanded.first() == Some(&i)),
            ]);
        }
        let mut capacity = head.len() + 2;
        for (depth, &parent) in self.expanded.iter().enumerate() {
            let mut children = tree
                .children(parent)
                .filter(|&i| tree.nodes[i].used > 0)
                .collect::<Vec<_>>();
            if children.len() > MAX {
                children.select_nth_unstable_by_key(MAX, key);
            }
            let (show, other) = children.split_at(children.len().min(MAX));
            let bytes = other.iter().map(|i| tree.nodes[*i].used).sum::<u64>();
            buffer.extend([
                parent as i64,
                other.len() as i64,
                bytes as i64,
                show.len() as i64,
            ]);
            for &child in show {
                buffer.extend([
                    child as i64,
                    tree.nodes[child].used as i64,
                    i64::from(self.expanded.get(depth + 1) == Some(&child)),
                ]);
            }
            capacity += show.len() + 2;
        }
        let input = buffer.len();
        buffer.resize(input + 13 * capacity, 0);
        let n = mori_core::treemap::layout(&mut buffer, input, b.w as f64, b.h as f64, 1.)
            .unwrap_or_default();
        for row in buffer[input..].chunks_exact(13).take(n) {
            let coord = |i: usize| f64::from_bits(row[i] as u64) as f32;
            let area = r(
                b.x + coord(9),
                b.y + coord(10),
                coord(11) - coord(9),
                coord(12) - coord(10),
            );
            let index = usize::try_from(row[4])
                .ok()
                .filter(|id| *id < tree.nodes.len());
            let name = index.map(|i| tree.label(i)).unwrap_or_else(|| {
                if row[4] == -1 {
                    "未能归类".into()
                } else {
                    format!("其他 {} 项", row[8])
                }
            });
            let folder = index.is_some_and(|i| tree.nodes[i].dir());
            let used = row[5].max(0) as u64;
            let fraction = used as f64 * 100. / row[6].max(1) as f64;
            let level = index.map_or(3, |i| tone(tree, i, &tree.path(i), policy, fraction));
            let bytes = view::bytes(used);
            let value = if fraction < 1. || index.is_none() {
                bytes.clone()
            } else if fraction >= 10. {
                format!("{bytes}  ·  {fraction:.0}%")
            } else {
                format!("{bytes}  ·  {fraction:.1}%")
            };
            self.rects.push(Tile {
                index,
                name,
                area,
                visible: area,
                from: index
                    .and_then(|id| before.get(&id).copied())
                    .or_else(|| {
                        before
                            .get(&(row[0] as usize))
                            .copied()
                            .map(|old| bounds(b, 0., old, area))
                    })
                    .unwrap_or(area),
                depth: row[2] as usize,
                expanded: row[7] & 2 != 0,
                overflow: row[7] & 4 != 0,
                level,
                folder,
                value,
                bytes,
            })
        }
    }
    pub fn paint(
        &mut self,
        ui: &mut Ui,
        tree: &Index,
        b: R,
        policy: &Policy,
        motion: bool,
        now: Instant,
    ) -> bool {
        if b.w < 20. || b.h < 20. {
            return false;
        }
        self.layout(tree, b, policy);
        let hovered = self.hovered(ui.inputs.hot);
        let mut hint = None;
        if !motion || self.rects.is_empty() {
            self.reflow = None;
        }
        if self.rects.is_empty() {
            ui.c.center(
                b,
                if self.applied.is_empty() {
                    "暂无可显示的占用"
                } else {
                    "没有符合筛选的占用"
                },
                14.,
                500,
                ui.p.muted,
            );
            return false;
        }
        let tween = self.reflow.map_or(1., |from| {
            mori_workspace_spring_v1(
                0,
                (now.saturating_duration_since(from).as_secs_f64() / 0.30).min(1.),
            ) as f32
        });
        if tween >= 1. {
            self.reflow = None;
        }
        let mut plan = [0.; 56 + 40 * 64];
        plan[..56].copy_from_slice(&header(ui.p));
        plan[1] += if self.expanded.is_empty() { 0. } else { 2. };
        plan[2] = -1.;
        let mut parents = [R::default(); 7];
        ui.c.clip(b);
        for group in self.rects.chunks_mut(64) {
            for (tile, row) in group.iter_mut().zip(plan[56..].chunks_exact_mut(40)) {
                row.fill(0.);
                let area = if tween < 1. {
                    let mix = |a: f32, b: f32| a + (b - a) * tween;
                    let a = tile.from;
                    let target = tile.area;
                    r(
                        mix(a.x, target.x),
                        mix(a.y, target.y),
                        mix(a.w, target.w),
                        mix(a.h, target.h),
                    )
                } else {
                    tile.area
                };
                tile.visible = area;
                if tile.depth > 0 {
                    let parent = parents[tile.depth - 1];
                    row[4..8].copy_from_slice(&[
                        parent.x as f64,
                        parent.y as f64,
                        (parent.x + parent.w) as f64,
                        (parent.y + parent.h) as f64,
                    ]);
                }
                if tile.expanded {
                    parents[tile.depth] = area;
                }
                row[9] = tile.depth as f64;
                let id = tile.index;
                let hot = id.is_some() && id == hovered;
                row[..4].copy_from_slice(&[
                    area.x as f64,
                    area.y as f64,
                    (area.x + area.w) as f64,
                    (area.y + area.h) as f64,
                ]);
                row[8] = (i32::from(id.is_none())
                    + 2 * i32::from(tile.folder)
                    + 4 * i32::from(tile.expanded)
                    + 8 * i32::from(id.is_some() && id == self.selected)
                    + 16 * i32::from(hot))
                    as f64;
                row[10] = tile.level as f64;
                row[11] = id.map_or(0., |i| tree.nodes[i].time() as f64);
            }
            if unsafe { mori_workspace_tiles_v1(plan.as_mut_ptr(), 56 + group.len() * 40) } != 1 {
                continue;
            }
            for (tile, row) in group.iter().zip(plan[56..].chunks_exact(40)) {
                let flags = row[0] as u32;
                if flags == 0 {
                    continue;
                }
                let area = r(
                    row[1] as f32,
                    row[2] as f32,
                    (row[3] - row[1]) as f32,
                    (row[4] - row[2]) as f32,
                );
                let rad = row[5] as f32;
                let fill = rgb(&row[12..]);
                let mut hit = tile.visible;
                if flags & 2 != 0 {
                    let clip = r(
                        row[7] as f32,
                        row[8] as f32,
                        (row[9] - row[7]) as f32,
                        (row[10] - row[8]) as f32,
                    );
                    let x = hit.x.max(clip.x);
                    let y = hit.y.max(clip.y);
                    hit = r(
                        x,
                        y,
                        (hit.x + hit.w).min(clip.x + clip.w) - x,
                        (hit.y + hit.h).min(clip.y + clip.h) - y,
                    );
                    if hit.w <= 0. || hit.h <= 0. {
                        continue;
                    }
                    ui.c.clip(clip);
                }
                if flags & 8 != 0 {
                    ui.c.gradient_round(area, rad, rgb(&row[16..]), fill, fill, 0.75)
                } else {
                    ui.c.round(area, rad, fill)
                }
                if flags & 32 != 0 {
                    let head = r(area.x, area.y, area.w, row[6] as f32);
                    ui.c.round(head, rad, rgb(&row[24..]));
                }
                if row[11] > 0. {
                    ui.c.rim(area, rad, rgb(&row[20..]), row[23] as f32)
                }
                if let Some(i) = tile.index {
                    let action = Action::Disk(Button::Tile(self.revision, i));
                    ui.inputs.areas.push((action, hit));
                    if ui.inputs.hot == Some(action) && ui.inputs.down.is_none()
                        && !tile.expanded && (hit.h < 43.
                            || ui.c.measure(&tile.name, 14., 500) + 34. > hit.w)
                        && (!motion || ui.inputs.hover_level(action) > 0.86)
                    {
                        hint = Some((hit, tile.name.as_str(), tile.value.as_str()));
                    }
                    if row[28] > 0. || ui.inputs.focus == Some(action) {
                        ui.c.rim(
                            area,
                            rad,
                            if flags & 64 != 0 {
                                rgb(&row[29..])
                            } else {
                                ui.p.accent
                            },
                            1.,
                        )
                    }
                }
                if tile.index.is_none() && !tile.overflow {
                    ui.inputs.areas.push((Action::Disk(Button::Unknown), hit));
                }
                let mark = if flags & 64 != 0 {
                    let badge = r(area.x + area.w - 21., area.y + 5., 16., 16.);
                    ui.c.round(badge, 8., rgb(&row[29..]));
                    ui.c.icon("check", badge.mid().0, badge.mid().1, 13., Some(0xffffff));
                    20.
                } else {
                    0.
                };
                if flags & 256 != 0 {
                    let x = area.x + row[33] as f32;
                    let lead = row[36] as f32;
                    let turn = row[37] as f32;
                    let width = area.w - 2. * row[33] as f32 - mark;
                    let available = width - lead - turn;
                    let color = rgb(&row[29..]);
                    let dim = flags & 128 != 0;
                    let hero = row[35] == 14.5;
                    let title_size = row[35] as f32;
                    let title_h = (title_size * 1.2).round();
                    let amount_size = if hero { 12.5 } else { 11.5 };
                    let amount_h = (amount_size * 1.2_f32).round();
                    let value = if tile.expanded || area.w < 140. {
                        &tile.bytes
                    } else {
                        &tile.value
                    };
                    let compact = !tile.expanded && !tile.overflow && area.h < 42.;
                    let top = if tile.expanded || compact || tile.overflow {
                        area.y
                            + ((if tile.expanded { row[6] as f32 } else { area.h }) - title_h) * 0.5
                    } else {
                        area.y + (row[34] as f32).min(((area.h - title_h) * 0.5).max(3.))
                    };
                    let center = top + title_h * 0.5;
                    let measure = ui.c.measure(value, amount_size, 500);
                    let inline =
                        !tile.overflow && (tile.expanded || compact) && measure + 42. <= available;
                    let value_color = if dim {
                        crate::graphics::blend(fill, ui.p.muted, 0.55)
                    } else if tile.index.is_none() {
                        ui.p.muted
                    } else {
                        crate::graphics::blend(ui.p.ink, ui.p.supporting(), 0.58)
                    };
                    if available >= 20. {
                        ui.c.clip(area);
                        if lead > 0. {
                            ui.c.round_a(
                                r(x, center - 3.5, 7., 7.),
                                3.5,
                                color,
                                if dim { 0.35 } else { 1. },
                            );
                        }
                        let overflow;
                        let title = if tile.overflow && area.w >= 156. {
                            overflow = format!("{}  ·  {}", tile.name, tile.bytes);
                            &overflow
                        } else {
                            &tile.name
                        };
                        let title_color = if tile.index.is_none() {
                            ui.p.supporting()
                        } else if dim {
                            crate::graphics::blend(fill, ui.p.muted, 0.62)
                        } else {
                            ui.p.ink
                        };
                        ui.c.text(
                            r(
                                x + lead,
                                top,
                                available - if inline { measure + 8. } else { 0. },
                                title_h,
                            ),
                            title,
                            title_size,
                            if tile.folder || hero { 600 } else { 500 },
                            title_color,
                        );
                        if inline {
                            ui.c.text(
                                r(
                                    x + width - turn - measure,
                                    center - amount_h * 0.5,
                                    measure + 1.,
                                    amount_h,
                                ),
                                value,
                                amount_size,
                                500,
                                value_color,
                            );
                        } else if !tile.expanded && !tile.overflow && area.h >= 42. {
                            let cursor = top + title_h + 3.;
                            if cursor + amount_h <= area.y + area.h - 2. {
                                ui.c.text(
                                    r(x, cursor, width, amount_h),
                                    value,
                                    amount_size,
                                    500,
                                    value_color,
                                );
                            }
                        }
                        if turn > 0. {
                            ui.chevron(
                                r(x + width - 10.5, center - 6., 15., 12.),
                                false,
                                ui.p.supporting(),
                            );
                        }
                        ui.c.pop();
                    }
                }
                if flags & 2 != 0 {
                    ui.c.pop();
                }
            }
        }
        ui.c.pop();
        let moving = self.reflow.is_some();
        if let Some((tile, title, size)) = hint.filter(|_| !moving && b.w > 156. && b.h > 105.) {
            let width = (ui.c.measure(title, 13., 600) + 26.)
                .max(ui.c.measure(size, 12., 500) + 26.)
                .clamp(128., b.w.min(364.));
            let lines = ui.c.wrapped_lines(title, width - 24., 13., 600).unwrap_or(1).clamp(1, 3);
            let name_h = (19. * ui.c.text_scale()).ceil() * lines as f32;
            let height = name_h + 39.;
            let x = (tile.mid().0 - width * 0.5).clamp(b.x, b.x + b.w - width);
            let above = tile.y - height - 7.;
            let below = tile.y + tile.h + 7.;
            // Leave the tile and pointer unobstructed. No extra hit target
            // or polling timer: reuse the existing hover animation.
            if above >= b.y || below + height <= b.y + b.h {
                let y = if above >= b.y { above } else { below };
                let panel = r(x, y, width, height);
                ui.c.shadow(panel, 9., 0, 0.13, 7, 2.);
                ui.c.round(panel, 9., ui.p.paper);
                ui.c.rim(panel, 9., ui.p.line, 0.85);
                ui.c.label(r(x + 12., y + 8., width - 24., name_h),
                    title, 13., 600, ui.p.ink, false, lines as u8);
                ui.c.text(r(x + 12., y + name_h + 10., width - 24., 20.),
                    size, 12., 500, ui.p.supporting());
            }
        }
        moving
    }
}
