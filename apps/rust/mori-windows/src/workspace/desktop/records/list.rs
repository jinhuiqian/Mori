//! Lists retain an index and display metadata only. A protected record never
//! enters the searchable row set, batch transform, drag or copy paths.
use super::*;

#[derive(Default)]
pub(super) struct Overview {
    pinned: usize,
    recent: usize,
    sizes: u64,
    counts: Vec<usize>,
    uncategorized: usize,
}
impl Overview {
    pub(super) fn has_uncategorized(&self) -> bool {
        self.uncategorized > 0
    }
    pub(super) fn new(view: &View) -> Self {
        let mut data = Self {
            counts: vec![0; view.categories.len()],
            ..Default::default()
        };
        let cats: std::collections::HashMap<_, _> = view
            .categories
            .iter()
            .enumerate()
            .map(|(i, c)| (&c.id, i))
            .collect();
        for meta in view.private_info.values() {
            data.pinned += meta.pinned as usize;
            data.recent += (meta.uses > 0 || meta.last_used > 0) as usize;
            if let Some(i) = cats.get(&meta.category) {
                data.counts[*i] += 1;
            } else {
                data.uncategorized += 1;
            }
        }
        for row in &view.rows {
            data.pinned += row.pinned as usize;
            data.recent += (row.uses > 0 || row.last_used > 0) as usize;
            if let Some(i) = cats.get(&row.category) {
                data.counts[*i] += 1;
            } else {
                data.uncategorized += 1;
            }
            if let Some(file) = row.file.as_ref().filter(|f| f.managed) {
                data.sizes = data.sizes.saturating_add(file.size);
            }
        }
        data
    }
}

#[derive(Clone, Copy)]
enum Entry {
    Public(usize),
    Protected(usize),
}
pub(super) struct Slot {
    entry: Entry,
    stamp: i64,
    pinned: bool,
    day: Option<Day>,
    clock: [u8; 5],
    offset: f32,
    height: f32,
    measured: bool,
    group: usize,
}

const GROUP: f32 = 36.;
const LINE: f32 = 43.;
const TYPES: &[(u8, &str, &str)] = &[
    (0, "全部", "command:clipboard"),
    (2, "纯文本", "feature:clipboardText"),
    (5, "链接", "feature:clipboardLink"),
    (6, "代码", "feature:clipboardCode"),
    (3, "颜色", "system:colors"),
    (4, "路径", "feature:folder"),
];
const SAVED: [(u8, &str); 4] = [(0, "全部"), (2, "文字"), (6, "脚本"), (7, "文件")];

impl Slot {
    fn new(entry: Entry, stamp: i64, pinned: bool) -> Self {
        Self {
            entry,
            stamp,
            pinned,
            day: None,
            clock: *b"--:--",
            offset: 0.,
            height: LINE,
            measured: false,
            group: 0,
        }
    }
    fn date(&mut self) {
        if let Some(d) = draft::local_time(self.stamp.max(0) as u64) {
            self.day = Day::new(d.wYear.into(), d.wMonth.into(), d.wDay.into());
            let (h, m) = (d.wHour as u8, d.wMinute as u8);
            self.clock = [48 + h / 10, 48 + h % 10, b':', 48 + m / 10, 48 + m % 10];
        }
    }
}
impl Records {
    pub(in super::super) fn locate(&mut self, id: Arc<str>) {
        self.before_search = None;
        self.restore = None;
        self.scroll = 0.;
        self.filter = 0;
        self.section = 0;
        self.category = None;
        self.batch = false;
        self.batch_viewport = None;
        self.selected.clear();
        self.index_selection();
        self.expanded = None;
        self.query = self
            .view
            .rows
            .iter()
            .find(|r| r.id == id)
            .map(|r| r.title.chars().take(240).collect())
            .unwrap_or_default();
        self.pending_location = Some(id);
        self.refresh()
    }
    pub(super) fn merge_text(&self, space: bool) -> Option<String> {
        if self.selected.is_empty() {
            return None;
        }
        let rows = self
            .view
            .rows
            .iter()
            .filter(|r| r.file.is_none())
            .map(|row| (&row.id, &row.body))
            .collect::<std::collections::HashMap<_, _>>();
        let mut text = String::new();
        for (n, id) in self.selected.iter().enumerate() {
            let row = rows.get(id)?;
            if text.len() + row.len() + 2 >= 4 << 20 {
                return None;
            }
            if n != 0 {
                text.push_str(if space { " " } else { "\r\n" })
            }
            text.push_str(row);
        }
        Some(text)
    }
    pub(super) fn has_private(&self, id: &Arc<str>, stamp: i64) -> bool {
        !self.batch && self.edit.is_none() && self.slots.iter().any(|slot| {
            matches!(slot.entry,Entry::Protected(i) if self.view.hidden.get(i).is_some_and(|v| v.0==*id && v.2==stamp))
        })
    }
    pub(super) fn apply_usage(&mut self, usage: library::Usage) {
        let v = &mut self.view;
        let (uses, at) = if let Some(r) = v
            .rows
            .iter_mut()
            .find(|r| r.id == usage.id && r.time == usage.stamp)
        {
            (&mut r.uses, &mut r.last_used)
        } else if v
            .hidden
            .iter()
            .any(|(id, _, stamp)| id == &usage.id && *stamp == usage.stamp)
        {
            let Some(r) = v.private_info.get_mut(&usage.id) else {
                return;
            };
            (&mut r.uses, &mut r.last_used)
        } else {
            return;
        };
        if *uses == 0 && *at <= 0 {
            self.overview.recent += 1;
        }
        *uses = usage.uses;
        *at = usage.time;
        // Keep the current reading order under the pointer. Recent is
        // re-sorted next time the user enters or filters that shelf.
    }
    pub(super) fn build_slots(&mut self) {
        self.slots.clear();
        self.layout_width = None;
        self.slots.extend(self.visible.iter().map(|&i| {
            let row = &self.view.rows[i];
            Slot::new(Entry::Public(i), row.time, row.pinned)
        }));
        let mut protected = false;
        let query = self.query.trim().to_lowercase();
        for (i, (id, title, stamp)) in self.view.hidden.iter().enumerate() {
            // History stays excluded from filters and search. Within the
            // Favorites page the title, category and tags can be searched;
            // the protected body never participates.
            let meta = self.view.private_info.get(id);
            if self.favorite {
                let matches = match self.filter {
                    0 => true,
                    2 => !meta.is_some_and(|v| v.script),
                    6 => meta.is_some_and(|v| v.script),
                    _ => false,
                };
                if !matches
                    || self.section == 1 && !meta.is_some_and(|v| v.pinned)
                    || self.section == 2 && !meta.is_some_and(|v| v.last_used > 0 || v.uses > 0)
                    || self.section == 3
                        && meta.is_some_and(|v| {
                            self.view.categories.iter().any(|c| c.id == v.category)
                        })
                    || self
                        .category
                        .as_ref()
                        .is_some_and(|c| !meta.is_some_and(|v| &v.category == c))
                {
                    continue;
                }
                if !query.is_empty() {
                    let labels = meta.map_or_else(
                        || title.to_lowercase(),
                        |v| {
                            let category = self
                                .view
                                .categories
                                .iter()
                                .find(|c| c.id == v.category)
                                .map_or("", |c| c.name.as_str());
                            format!("{title} {} {} {category}", v.language, v.tags).to_lowercase()
                        },
                    );
                    if !query.split_whitespace().all(|term| labels.contains(term)) {
                        continue;
                    }
                }
            } else if !query.is_empty() || self.filter != 0 || self.pending_delete.contains_key(id)
            {
                continue;
            }
            protected = true;
            self.slots.push(Slot::new(
                Entry::Protected(i),
                *stamp,
                meta.is_some_and(|v| v.pinned),
            ));
        }
        if protected && self.section == 2 {
            self.slots.sort_by_key(|s| {
                std::cmp::Reverse(match s.entry {
                    Entry::Public(i) => {
                        let r = &self.view.rows[i];
                        (r.last_used, r.uses)
                    }
                    Entry::Protected(i) => self
                        .view
                        .private_info
                        .get(&self.view.hidden[i].0)
                        .map_or((0, 0), |v| (v.last_used, v.uses)),
                })
            });
        } else if protected && self.pending_location.is_none() {
            self.slots
                .sort_by_key(|s| (!s.pinned, std::cmp::Reverse(s.stamp)));
        }
        if self
            .revealed
            .as_ref()
            .is_some_and(|s| !self.has_private(&s.id, s.stamp))
        {
            self.conceal();
        }
        if self.favorite {
            return;
        }
        let mut current = 0;
        let mut y = 0.;
        for i in 0..self.slots.len() {
            self.slots[i].date();
            self.slots[i].offset = y;
            if i == 0
                || self.slots[i].pinned != self.slots[current].pinned
                || (!self.slots[i].pinned && self.slots[i].day != self.slots[current].day)
            {
                current = i;
                y += GROUP;
            }
            self.slots[current].group += 1;
            y += LINE;
        }
    }
    fn total(&self) -> usize {
        self.view.rows.len() + self.view.hidden.len()
    }
    fn shelves(&mut self, ui: &mut Ui, pane: R) {
        let p = ui.p;
        let a = Action::Record;
        ui.c.text(
            r(pane.x + 7., pane.y, pane.w - 10., 30.),
            "我的收藏",
            16.,
            600,
            p.ink,
        );
        let sections = [
            ("全部收藏", "command:favorites", self.total()),
            ("置顶常用", "pin", self.overview.pinned),
            ("最近使用", "material:history_rounded", self.overview.recent),
        ];
        let mut y = pane.y + ui.rail_title_h();
        for (i, (name, key, count)) in sections.iter().enumerate() {
            let b = r(pane.x, y, pane.w, 40.);
            let selected = self.section == i as u8 && self.category.is_none();
            ui.choice(b, a(Button::Shelf(i as u8)), name, key, selected);
            ui.c.center(
                r(b.x + b.w - 31., y, 29., b.h),
                &count.to_string(),
                12.,
                500,
                if selected { p.action } else { p.muted },
            );
            y += 43.;
        }
        ui.separator(r(pane.x + 6., y + 7., pane.w - 12., 1.));
        y += 13.5;
        if y + 46. <= pane.y + pane.h {
            ui.c.text(
                r(pane.x + 9., y, pane.w - 42., 33.),
                "分类",
                15.,
                600,
                p.ink,
            );
            ui.mark(
                r(pane.x + pane.w - 28., y + 3.5, 26., 26.),
                a(Button::AddCategory),
                "add",
                17.,
                p.muted,
            );
        }
        y += 34.25;
        let footer = pane.y + pane.h - if self.overview.sizes > 0 { 22. } else { 0. };
        let viewport = r(pane.x, y, pane.w, (footer - y).max(1.));
        let height = self.view.categories.len() as f32 * 49.5
            + if self.has_uncategorized() { 43. } else { 0. };
        let max = (height - viewport.h).max(0.);
        self.category_scroll = self.category_scroll.clamp(0., max);
        ui.inputs.rail_view = Some((viewport, max));
        let start = ui.inputs.areas.len();
        ui.c.clip(viewport);
        let skip = (self.category_scroll / 49.5).floor() as usize;
        y += skip as f32 * 49.5 - self.category_scroll;
        for (i, cat) in self.view.categories.iter().enumerate().skip(skip) {
            if y >= footer {
                break;
            }
            let b = r(pane.x + 0.75, y, pane.w - 1.5, 46.);
            let selected = Some(&cat.id) == self.category.as_ref();
            if selected {
                ui.c.round(b, 8., p.selected)
            }
            let hot=[ui.inputs.hot,ui.inputs.focus,ui.inputs.down].into_iter().any(|act|matches!(act,
                Some(Action::Record(Button::Category(n)|Button::CategoryEdit(n)|Button::CategoryRemove(n)))if n==i));
            ui.hit(a(Button::Category(i)), b, 8.);
            ui.c.round(r(b.x + 9., b.mid().1 - 4., 8., 8.), 4., cat.color);
            ui.c.text(
                r(b.x + 26., b.y, b.w - if hot { 90. } else { 62. }, b.h),
                &cat.name,
                13.5,
                if selected { 600 } else { 500 },
                if selected { p.action } else { p.ink },
            );
            if hot && !self.saving {
                ui.mark(
                    r(b.x + b.w - 62., b.mid().1 - 15., 30., 30.),
                    a(Button::CategoryEdit(i)),
                    "material:edit_outlined",
                    15.,
                    p.muted,
                );
                ui.mark(
                    r(b.x + b.w - 31., b.mid().1 - 15., 30., 30.),
                    a(Button::CategoryRemove(i)),
                    "material:delete_outline_rounded",
                    15.,
                    p.muted,
                );
            } else if let Some(n) = self.overview.counts.get(i) {
                ui.c.center(
                    r(b.x + b.w - 31., y, 29., b.h),
                    &n.to_string(),
                    12.,
                    400,
                    p.muted,
                )
            }
            y += 49.5;
        }
        if self.has_uncategorized() && y < footer {
            let b = r(pane.x, y, pane.w, 40.);
            ui.choice(
                b,
                a(Button::Shelf(3)),
                "未分类",
                "material:folder_open_outlined",
                self.section == 3,
            );
            ui.c.center(
                r(b.x + b.w - 31., y, 29., b.h),
                &self.overview.uncategorized.to_string(),
                12.,
                500,
                p.muted,
            );
        }
        ui.c.pop();
        for (_, rect) in &mut ui.inputs.areas[start..] {
            let end = (rect.y + rect.h).min(footer);
            rect.y = rect.y.max(viewport.y);
            rect.h = (end - rect.y).max(0.);
        }
        ui.inputs.areas.retain(|(_, rect)| rect.h > 1.);
        ui.scrollbar(
            ScrollPane::Categories,
            r(viewport.x, viewport.y, viewport.w + 10., viewport.h),
            self.category_scroll,
            max,
            14.,
            if p.dark { 0.28 } else { 0.15 },
        );
        if self.overview.sizes > 0 {
            ui.c.material(
                "inventory_2_outlined",
                pane.x + 14.,
                footer + 11.,
                14.,
                p.muted,
            );
            ui.c.text(
                r(pane.x + 26., footer, pane.w - 26., 22.),
                &format!("文件副本 · {}", size(self.overview.sizes)),
                12.,
                400,
                p.muted,
            );
        }
    }
    fn types(&self, ui: &mut Ui, pane: R, wide: bool) {
        let a = Action::Record;
        let scale = ui.c.text_scale();
        let row = (20. * scale).round();
        if wide {
            ui.history_switch(r(pane.x, pane.y, pane.w, 32.), false);
            ui.c.text(
                r(
                    pane.x + 7.,
                    pane.y + 49.,
                    pane.w - 10.,
                    ui.rail_title_h() - 2.,
                ),
                "记录类型",
                16.,
                600,
                ui.p.ink,
            );
        }
        let pin = self.overview.pinned > 0 || self.filter == 1;
        let count = if pin { 7. } else { 6. };
        let natural = if pin {
            382.2 + 208. * (scale - 1.)
        } else {
            313.6 + 169. * (scale - 1.)
        };
        let fit = pane.w >= natural;
        let mut left = pane.x;
        let mut y = pane.y + 51. + ui.rail_title_h();
        for &(n, label, key) in TYPES.iter().chain(pin.then_some(&(1, "已固定", "pin"))) {
            if wide {
                ui.choice(
                    r(pane.x, y, pane.w, row + 14.),
                    a(Button::Type(n)),
                    label,
                    key,
                    self.filter == n,
                );
                y += row + 17.
            } else {
                // Match the compact workspace chips' intrinsic width.
                // Only abbreviate when a small window cannot fit one row.
                let width = if fit {
                    ui.c.measure(label, 13., 500) + 21.6
                } else {
                    (pane.w - (count - 1.) * 3.) / count
                };
                let b = r(
                    left,
                    pane.y,
                    width,
                    28.4f32.max((18. * scale).round() + 5.4),
                );
                left += width + 3.;
                let selected = self.filter == n;
                if selected {
                    ui.c.round_a(b, 14.2, ui.p.selected, 0.78);
                    ui.c.rim(
                        b,
                        14.2,
                        crate::graphics::blend(ui.p.selected, ui.p.accent, 0.26),
                        0.8,
                    )
                }
                ui.hit(a(Button::Type(n)), b, 14.2);
                ui.c.center(
                    b,
                    if !fit && label == "已固定" {
                        "固定"
                    } else if !fit && label == "纯文本" {
                        "文本"
                    } else {
                        label
                    },
                    13.,
                    if selected { 600 } else { 500 },
                    if selected {
                        ui.p.action
                    } else {
                        ui.p.supporting()
                    },
                );
            }
        }
    }
}
fn size(bytes: u64) -> String {
    let mut n = bytes as f64;
    for name in ["B", "KB", "MB", "GB", "TB"] {
        if n < 1024. || name == "TB" {
            return if name == "B" {
                format!("{bytes} B")
            } else {
                format!("{n:.1} {name}")
            };
        }
        n /= 1024.;
    }
    String::new()
}

impl App {
    pub(in super::super) fn draw_records(&mut self, ui: &mut Ui, area: R) {
        let fav = self.route.page == Page::Favorites;

        let p = ui.p;
        let floating = self.records.batch && area.h >= 456.;
        let (rail, b) = ui.sheet(
            r(
                area.x,
                area.y,
                area.w,
                area.h
                    - if floating {
                        if fav {
                            58.
                        } else {
                            65.5
                        }
                    } else {
                        0.
                    },
            ),
            540.,
        );
        let button = Action::Record;
        let wide = rail.is_some();
        let right = b.x + b.w;
        if let Some(pane) = rail {
            if fav {
                self.records.shelves(ui, pane)
            } else {
                self.records.types(ui, pane, true)
            }
        }
        if self.records.batch && self.records.selected_files > 0 {
            if let Some(cache) = &self.records.previews {
                cache.update_missing(&mut self.records.unavailable_files);
            }
        }
        let state = &self.records;
        let active = state.loaded && !state.saving;
        let scale = ui.c.text_scale();
        let short = area.h / scale < 390.;
        let block = ui.title_h(b.w);
        let head = if wide || fav && !short {
            block - 28.
        } else if short && fav {
            (14. * scale + 22.).clamp(34., 60.)
        } else {
            36.
        };
        let y = if wide || fav && !short {
            b.y
        } else if short {
            b.y - 8. - if fav { 0. } else { 1. }
        } else {
            b.y - 9.
        };
        let top = r(b.x, y, b.w, head);
        let menu_w = if fav { 32. } else { 36. };
        let menu = r(right - menu_w, top.mid().1 - menu_w / 2., menu_w, menu_w);
        let feedback = state.feedback.filter(|_| !state.saving);
        if !state.batch {
            if active {
                ui.mark(menu, Action::Tools, "more", 17., p.ink)
            } else {
                ui.c.icon("more", menu.mid().0, menu.mid().1, 17., Some(p.muted))
            }
        }
        let mut cursor = if fav {
            let gap = 8. - 4. * (scale * 13. / 14. - 1.).clamp(0., 1.);
            let add_width = if b.w < 345. {
                57.
            } else {
                40. + gap + if wide { 52. * scale } else { 26. * scale }
            };
            let add_h = if short {
                ((18. * scale).round() + 10.).max(30.)
            } else {
                36f32.max((18. * scale).round() + 10.)
            };
            let multi = !state.batch && active && !state.visible.is_empty();
            let edge = if state.batch {
                right
            } else {
                menu.x - if multi { 38. } else { 3. }
            };
            let new = r(
                edge - if state.batch { 0. } else { add_width },
                top.mid().1 - add_h * 0.5,
                add_width,
                add_h,
            );
            if !state.batch {
                ui.primary(
                    new,
                    button(Button::New),
                    if wide { "新建收藏" } else { "新建" },
                    if add_width < 65. { "" } else { "add" },
                    active,
                );
            }
            if multi {
                ui.mark(
                    r(menu.x - 34., menu.y, 34., menu.h),
                    button(Button::Batch),
                    "material:checklist_rtl_rounded",
                    19.,
                    p.ink,
                );
            }
            if !short {
                ui.heading(r(b.x, y, (new.x - b.x - 8.).max(24.), head), "收藏夹", None);
            }
            let stack = short || b.w / scale < 407.;
            let track = if stack { 7. } else { 7.5 } + 4. * (26. * scale + 24.).ceil();
            let search = if short {
                r(b.x, y, (new.x - b.x - 8.).max(64.), head)
            } else {
                r(
                    b.x,
                    b.y + block - 14.,
                    if stack { b.w } else { b.w - track - 9.5 },
                    42.,
                )
            };
            ui.search(
                search,
                "搜索收藏",
                self.edit_focused,
                (!state.query.is_empty()).then_some(button(Button::Clear)),
                feedback,
            );
            let filters = if !stack {
                r(right - track + 0.25, search.mid().1 - 18.25, track, 36.5)
            } else {
                r(
                    b.x,
                    search.y + search.h + 7.,
                    b.w.min(track),
                    if b.h < 315. { 29. } else { 36. },
                )
            };
            ui.segmented(
                filters,
                if stack { 3.5 } else { 3.75 },
                SAVED.map(|(kind, name)| (button(Button::Type(kind)), name)),
                SAVED.iter().position(|v| v.0 == state.filter).unwrap_or(0),
                true,
            );
            let mut next =
                (filters.y + filters.h).max(search.y + search.h) + if b.h < 315. { 5. } else { 8. };
            if !wide {
                let chosen = state.category.as_ref().and_then(|cat| {
                    state
                        .view
                        .categories
                        .iter()
                        .enumerate()
                        .find(|(_, v)| &v.id == cat)
                });
                let edit_width = if chosen.is_some() { 68. } else { 0. };
                let quick_w = 71. + 28. * (scale - 1.) - 4. * (scale - 1.).min(1.);
                let compact = b.w - edit_width < 223. + 2. * quick_w;
                let fixed = if compact { 108. } else { 48. + 2. * quick_w };
                let field = r(
                    b.x,
                    next,
                    (b.w - fixed - edit_width).max(32.),
                    if b.h < 315. {
                        29.
                    } else {
                        36f32.max((18. * scale).round() + 14.)
                    },
                );
                ui.c.round(field, 8., p.canvas);
                ui.c.rim(field, 8., p.line, 0.7);
                ui.hit(button(Button::PickCategory), field, 8.);
                ui.c.material(
                    "folder_open_outlined",
                    field.x + 18.,
                    field.mid().1,
                    16.,
                    p.muted,
                );
                let label = chosen
                    .map(|(_, v)| v.name.as_str())
                    .unwrap_or(if state.section == 3 {
                        "未分类"
                    } else {
                        "所有分类"
                    });
                ui.c.text(
                    r(field.x + 33.5, next, field.w - 62., field.h),
                    label,
                    13.5,
                    500,
                    p.ink,
                );
                ui.chevron(
                    r(field.x + field.w - 30., next, 22., field.h),
                    false,
                    p.muted,
                );
                if let Some((index, _)) = chosen {
                    for (i, (action, icon)) in [
                        (Button::CategoryEdit(index), "material:edit_outlined"),
                        (
                            Button::CategoryRemove(index),
                            "material:delete_outline_rounded",
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        ui.mark(
                            r(field.x + field.w + i as f32 * 34., next, 34., field.h),
                            button(action),
                            icon,
                            17.,
                            p.supporting(),
                        );
                    }
                }
                let x = field.x + field.w + edit_width + if compact { 0. } else { 8. };
                let w = if compact { 36. } else { quick_w };
                for (i, (label, icon)) in [
                    ("置顶", "material:push_pin_outlined"),
                    ("最近", "material:history_rounded"),
                ]
                .into_iter()
                .enumerate()
                {
                    let b = r(
                        x + i as f32 * (w + if compact { 0. } else { 4. }),
                        next,
                        w,
                        field.h,
                    );
                    let selected = state.section == i as u8 + 1;
                    let action = button(Button::Shelf(if selected { 0 } else { i as u8 + 1 }));
                    let ink = if selected { p.action } else { p.supporting() };
                    if selected {
                        ui.c.round(b, 8., p.selected);
                    }
                    ui.hit(action, b, 8.);
                    ui.c.icon(icon, b.x + 17.5, b.mid().1, 15., Some(ink));
                    if !compact {
                        ui.c.text(r(b.x + 33., b.y, b.w - 36., b.h), label, 14., 500, ink);
                    }
                }
                ui.mark(
                    r(
                        right - 36.,
                        field.mid().1 - field.h.min(36.) * 0.5,
                        36.,
                        field.h.min(36.),
                    ),
                    button(Button::AddCategory),
                    "material:create_new_folder_outlined",
                    17.,
                    p.ink,
                );
                next += field.h + if b.h < 315. { 2. } else { 8. };
            }
            next + if b.h < 315. { 0. } else { 7. }
        } else {
            let toggle = r(menu.x - 36., menu.y, 36., menu.h);
            if wide {
                ui.heading(
                    r(b.x, b.y, b.w - 200., head),
                    "历史记录",
                    state.loaded.then(|| format!("{} 条", state.slots.len())),
                );
            } else {
                ui.history_switch(
                    r(
                        b.x,
                        top.mid().1 - 16.,
                        ui.history_switch_width(b.w - 80.),
                        32.,
                    ),
                    false,
                );
            }
            let x = b.x + if wide { 155. } else { 163. };
            let info = r(x, y, (toggle.x - x).max(0.), head);
            if state.loaded && !state.view.recording {
                if info.w > 68. {
                    ui.c.text(
                        r(toggle.x - 76., y, 75., head),
                        "记录已暂停",
                        12.,
                        500,
                        p.muted,
                    )
                }
            } else {
                self.scope_status(ui, info)
            }
            if active
                && !state.batch
                && !state.visible.is_empty()
                && state.pending_delete.is_empty()
            {
                ui.mark(
                    toggle,
                    button(Button::Batch),
                    "material:checklist_rtl_rounded",
                    19.,
                    p.ink,
                )
            }
            let search_h = 38f32.max((20. * scale).round() + 14.);
            let search = if wide {
                r(b.x, b.y + block - 14., b.w, search_h)
            } else {
                let y = y + head + 4.6;
                let chip = 28.4f32.max((18. * scale).round() + 5.4);
                state.types(ui, r(b.x, y, b.w, chip), false);
                r(b.x, y + chip + 7.6, b.w, search_h)
            };
            ui.search(
                search,
                "搜索剪贴板",
                self.edit_focused,
                (!state.query.is_empty()).then_some(button(Button::Clear)),
                feedback,
            );
            search.y + search.h + 7.
        };
        let mut bottom = b.y + b.h;
        if state.batch {
            let n = state.selected.len();
            let w = b.w.min(if fav { 398. } else { 478.5 });
            let h = if fav { 42. } else { 45.5 };
            let bar = if floating {
                r(area.mid().0 - w / 2., area.y + area.h - h - 14., w, h)
            } else {
                r(b.mid().0 - w / 2., bottom - h, w, h)
            };
            let paper = if p.dark { 0x1b1c22 } else { p.paper };
            let line = if p.dark {
                crate::graphics::blend(paper, 0xffffff, 0.12)
            } else {
                p.line
            };
            ui.c.shadow(
                bar.inset(3.),
                10.,
                0,
                if p.dark { 0.42 } else { 0.13 },
                22,
                8.,
            );
            ui.c.shadow(bar, 13., 0, if p.dark { 0.24 } else { 0.05 }, 6, 2.);
            ui.c.round(bar, 13., paper);
            ui.c.rim(bar, 13., line, 0.75);
            let compact = w < if fav { 389. } else { 476. };
            let small = compact && w < 330.;
            let padding = if compact { 6. } else { 12.75 };
            let y = bar.mid().1 - 15.;
            let end = bar.x + bar.w - padding;
            let left = bar.x + padding;
            let count = if small {
                36.
            } else if compact {
                50.
            } else {
                71.
            };
            let mut label = if compact {
                format!("{n} 项")
            } else {
                format!("已选 {n} 条")
            };
            if ui.c.measure(&label, 12.5, 600) > count - 7. {
                label = format!("{n} 项")
            }
            if ui.c.measure(&label, 12.5, 600) > count - 4. {
                label = n.to_string()
            }
            let label_width = ui.c.measure(&label, 12.5, 600).max(1.);
            let font = 12.5 * ((count - 4.) / label_width).min(1.);
            let chip = r(left, y + 2.25, count, 25.5);
            ui.c.round(chip, 12.75, p.selected);
            ui.c.rim(
                chip,
                12.75,
                crate::graphics::blend(p.selected, p.accent, 0.22),
                0.75,
            );
            ui.c.center(chip, &label, font, 600, p.action);
            let all = n > 0 && n == state.visible.len();
            let select = if small {
                37.
            } else if compact {
                51.
            } else {
                66.
            };
            let btn = r(left + count + 6., y, select, 30.);
            if active && !state.visible.is_empty() {
                ui.hit(button(Button::All), btn, 8.);
            }
            let label = match (all, compact) {
                (true, true) => "取消",
                (true, false) => "取消全选",
                (false, true) => "全选",
                _ => "全选结果",
            };
            ui.c.center(btn, label, 12.5, 500, p.supporting());
            {
                let x = btn.x + btn.w + 6.;
                let del_w = if compact { 30. } else { 68. };
                let del = r(end - 34. - del_w, y, del_w, 30.);
                let files = n > 0 && n == state.selected_files;
                let mixed = state.selected_files > 0 && !files;
                let dual = !fav && n >= 2;
                let space_w = if !dual {
                    0.
                } else if small {
                    38.
                } else if compact {
                    62.
                } else {
                    70.
                };
                let space = r(
                    del.x - space_w - if dual { 6. } else { 0. },
                    y,
                    space_w,
                    30.,
                );
                let lines = r(x, y, (space.x - x - 6.).max(1.), 30.);
                let missing = files && state.unavailable_selection();
                if mixed || missing || files && n > 128 {
                    let title = if missing {
                        if n == 1 {
                            "文件不可用"
                        } else {
                            "有文件不可用"
                        }
                    } else if mixed {
                        if lines.w < 94. {
                            "混合选择"
                        } else {
                            "文字和文件分开复制"
                        }
                    } else {
                        "最多 128 项"
                    };
                    let width = ui.c.measure(title, 12., 400).max(1.);
                    ui.c.center(lines, title, 12. * (lines.w / width).min(1.), 400, p.muted);
                } else {
                    let ready = active && n > 0;
                    let tint = if ready { 0xffffff } else { p.muted };
                    ui.c.round(lines, 8., if ready { p.accent } else { p.soft });
                    if ready {
                        ui.hit(
                            button(if files {
                                Button::BatchFiles
                            } else {
                                Button::Merge(false)
                            }),
                            lines,
                            8.,
                        );
                    }
                    if !dual {
                        let name = if state.saving && files {
                            "准备中…"
                        } else if lines.w < 58. {
                            "复制"
                        } else if files {
                            "复制文件"
                        } else if n > 1 {
                            "合并复制"
                        } else {
                            "复制"
                        };
                        ui.c.center(lines, name, 12.5, 600, tint);
                    } else {
                        ui.c.round_a(space, 8., p.soft, 0.72);
                        ui.c.rim(space, 8., line, 0.75);
                        if ready {
                            ui.hit(button(Button::Merge(true)), space, 8.)
                        }
                        if lines.w >= 110. {
                            ui.c.material(
                                "merge_type_rounded",
                                lines.x + 18.5,
                                lines.mid().1,
                                15.,
                                tint,
                            );
                            ui.c.text(
                                r(lines.x + 34., y, lines.w - 36., 30.),
                                "换行合并复制",
                                12.5,
                                600,
                                tint,
                            );
                        } else {
                            ui.c.center(
                                lines,
                                if lines.w >= 58. {
                                    "换行复制"
                                } else {
                                    "换行"
                                },
                                12.5,
                                600,
                                tint,
                            );
                        }
                        ui.c.center(
                            space,
                            if small { "空格" } else { "空格拼接" },
                            12.5,
                            500,
                            if ready { p.ink } else { p.muted },
                        );
                    }
                }
                let remove = active
                    && n > 0
                    && (fav
                        || state
                            .selected
                            .iter()
                            .all(|id| state.view.versions.contains_key(id)));
                if remove {
                    ui.c.round_a(del, 8., p.danger, 0.08);
                    ui.hit(button(Button::BatchDelete), del, 8.);
                }
                ui.c.rim(
                    del,
                    8.,
                    crate::graphics::blend(
                        paper,
                        if remove { p.danger } else { line },
                        if remove { 0.24 } else { 0.45 },
                    ),
                    0.75,
                );
                let ink = if remove {
                    p.danger
                } else {
                    crate::graphics::blend(paper, p.muted, 0.45)
                };
                ui.c.material(
                    "delete_outline_rounded",
                    del.x + if compact { 15. } else { 17.5 },
                    del.mid().1,
                    15.,
                    ink,
                );
                if !compact {
                    let verb = if state.references_only() {
                        "移除"
                    } else {
                        "删除"
                    };
                    ui.c.text(r(del.x + 32., y, 33., 30.), verb, 12.5, 500, ink);
                }
            }
            ui.mark(
                r(end - 28., y + 1., 28., 28.),
                button(Button::Cancel),
                "close",
                15.,
                p.muted,
            );
            if !floating {
                bottom -= h + 10.;
            }
        } else if !fav && !state.pending_delete.is_empty() {
            let y = bottom - 37.;
            let count = state.pending_delete.len();
            use mori_workspace::deletion::Scope;
            let device = self.sync_device();
            let hidden = state
                .view
                .hidden
                .iter()
                .filter(|(id, _, _)| state.pending_delete.contains_key(id))
                .count();
            let caption = if hidden == count {
                format!("仅从本机删除 {count} 条")
            } else if hidden != 0 && self.sync_scope() != Scope::Local {
                format!("将删除 {count} 条 · 仅同步普通记录的删除")
            } else if self.book.other_phones {
                format!("将删除 {count} 条 · 同步至已授权手机")
            } else {
                match self.sync_scope() {
                    Scope::Local => format!("将从本机删除 {count} 条"),
                    Scope::Shared => format!("将删除 {count} 条 · 同步到「{device}」"),
                    Scope::Offline => format!("将删除 {count} 条 · 重连后同步到「{device}」"),
                    Scope::Paused => format!("将删除 {count} 条 · 恢复同步后更新「{device}」"),
                }
            };
            let seconds = state.delete_at.map_or(0, |end| {
                end.saturating_duration_since(Instant::now())
                    .as_millis()
                    .div_ceil(1000)
            });
            let label = if seconds > 0 {
                format!("撤销 {seconds}s")
            } else {
                "撤销".to_owned()
            };
            ui.separator(r(b.x, y - 5., b.w, 1.));
            ui.c.text(r(b.x + 5., y, b.w - 115., 36.), &caption, 13., 400, p.muted);
            let undo = r(right - 92., y, 89., 35.);
            ui.hit(button(Button::Undo), undo, 7.);
            ui.c.icon("restore", undo.x + 17., undo.mid().1, 15., Some(p.action));
            ui.c.text(r(undo.x + 30., y, 56., 35.), &label, 13.5, 600, p.action);
            bottom -= 49.;
        }
        if !fav && self.records.show_settings && !self.records.batch {
            let note = "应用标记为敏感的内容只保存在这台电脑，不参与同步。";
            let need = if b.w < 446. { 248. } else { 226. };
            if bottom - cursor < need + 52. {
                // Short windows use the same controls in the content area.
                // Don't leave the covered search field or row hit targets live.
                ui.inputs.edit = None;
                ui.inputs
                    .areas
                    .retain(|(_, hit)| hit.x < b.x || hit.y + hit.h <= b.y - 5.);
                self.records.draw_policy(ui, b, self.motion, active, note);
                return;
            }
            self.records.draw_policy(
                ui,
                r(b.x, cursor + 6., b.w, need),
                self.motion,
                active,
                note,
            );
            cursor += need + 13.;
        }
        let list = r(
            b.x,
            cursor,
            b.w,
            bottom - cursor + if fav && !self.records.batch { 14. } else { 0. },
        );
        if list.h > 8. {
            let connection = self
                .peer
                .as_ref()
                .filter(|_| !self.switching)
                .and_then(|v| v.connection());
            self.records.draw_list(
                ui,
                list,
                if fav { area.w >= 690. } else { wide },
                self.today,
                connection,
                self.disk.hwnd,
            )
        }
    }
}

impl Records {
    fn draw_policy(&mut self, ui: &mut Ui, b: R, motion: bool, enabled: bool, note: &str) {
        let p = ui.p;
        let tight = b.h < 208.;
        let bottom = b.y + b.h;
        let left = b.x + 13.;
        let x = left + 4.;
        let w = b.w - 26.;
        let now = Instant::now();
        ui.c.round(b, 12., p.paper);
        ui.c.rim(b, 12., p.line, 0.8);
        let head = if tight { 33. } else { 46. };
        ui.c.icon(
            "material:tune_rounded",
            x + 7.,
            b.y + head / 2.,
            16.,
            Some(p.muted),
        );
        ui.c.text(r(x + 24., b.y, w - 72., head), "记录设置", 14., 600, p.ink);
        ui.mark(
            r(b.x + b.w - 40., b.y + (head - 32.) / 2., 32., 32.),
            Action::Record(Button::ClipSettings),
            "close",
            16.,
            p.muted,
        );
        let mut top = b.y + head;
        let row = if tight {
            ((b.h - 100.) / 2.).clamp(29., 50.)
        } else {
            56.
        };
        for (i, (button, label, detail, on)) in [
            (
                Button::Recording,
                "记录剪贴板",
                if row > 43. {
                    "只控制这台电脑的记录，已有内容保留。"
                } else {
                    ""
                },
                self.view.recording,
            ),
            (Button::Sensitive, "记录敏感内容", "", self.view.sensitive),
        ]
        .into_iter()
        .enumerate()
        {
            ui.separator(r(left, top, w, 1.));
            let (t, changing) = self.switches[i].frame(on, now, motion);
            self.settings_moving |= changing;
            settings::switch(
                ui,
                r(left - 4., top, w + 9., row),
                Action::Record(button),
                label,
                detail,
                t,
                enabled,
                self.loaded,
            );
            top += row;
        }
        let footer = r(left, bottom - 42., w, 30.);
        let note_h = footer.y - top - 3.;
        if note_h > 13. {
            ui.c.label(r(left, top, w, note_h), note, 12., 400, p.muted, false, 2);
        }
        ui.c.round(footer, 8., p.canvas);
        let kb = (self.view.history_bytes + 512) / 1024;
        let usage = if w < 300. {
            format!("{kb} KB · 30 天 · 1000 条 / 20 MB")
        } else {
            format!("占用 {kb} KB · 保留 30 天 · 上限 1000 条 / 20 MB")
        };
        ui.c.text(
            r(left + 10., footer.y, w - 19., 30.),
            &usage,
            12.,
            400,
            p.muted,
        );
    }
}

pub(in super::super) fn hover_row(a: Action) -> Option<Action> {
    match a {
        Action::Record(
            Button::Copy(i)
            | Button::Preview(i)
            | Button::Relink(i)
            | Button::Send(i, _)
            | Button::Pin(i)
            | Button::Collect(i)
            | Button::Delete(i)
            | Button::Open(i)
            | Button::Detail(i)
            | Button::Expand(i)
            | Button::Edit(i)
            | Button::Locate(i)
            | Button::More(i),
        ) => Some(Action::Record(Button::Copy(i))),
        Action::Record(
            Button::PrivateCopy(i)
            | Button::PrivatePin(i)
            | Button::PrivateDelete(i)
            | Button::PrivateEdit(i)
            | Button::Reveal(i)
            | Button::SecretMenu(i),
        ) => Some(Action::Record(Button::PrivateCopy(i))),
        _ => None,
    }
}
fn filename(f: &library::FileEntry) -> &str {
    f.path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
}
pub(super) fn visual(f: &library::FileEntry) -> bool {
    let name = filename(f);
    documents::video(name)
        || matches!(
            name.rsplit_once('.')
                .map(|(_, v)| v.to_ascii_lowercase())
                .as_deref(),
            Some("png" | "jpeg" | "jpg" | "bmp" | "webp" | "gif" | "avif" | "heic")
        )
}
fn thumbnail(
    file: &library::FileEntry,
) -> std::result::Result<Option<crate::todo::picture::Pixels>, ()> {
    let path = file.path.as_path();
    if !documents::regular(path) {
        return Err(());
    }
    if !visual(file) || !disk::scan::plain_path(path) {
        return Ok(None);
    }
    if documents::video(filename(file)) {
        return Ok(quick::icons::video_thumbnail(path));
    }
    Ok(store::bounded(path, 32 << 20)
        .ok()
        .and_then(|d| link::gallery::decode_fit(&d, 16384, 48_000_000, 224)))
}
fn note_detail(row: &Row) -> &str {
    let detail = row.body.trim();
    if detail == row.title.as_ref() {
        ""
    } else {
        detail
    }
}
fn intersection(v: R, clip: R) -> R {
    let y = v.y.max(clip.y);
    let end = (v.y + v.h).min(clip.y + clip.h);
    r(v.x, y, v.w, (end - y).max(0.))
}
fn tool(ui: &mut Ui, b: R, clip: R, action: Action, icon: &str, color: u32, enabled: bool) {
    let hit = intersection(b, clip);
    if hit.h >= 9. && enabled {
        ui.hit(action, hit, 7.)
    }
    ui.c.icon(
        icon,
        b.mid().0,
        b.mid().1,
        if b.w == 34. { 17. } else { 16. },
        Some(color),
    );
}
/// Match LumaRowActions. Fading an icon never changes keyboard order,
/// the reader's action identity or the position of adjacent buttons.
fn row_tool(
    ui: &mut Ui,
    b: R,
    clip: R,
    action: Action,
    icon: &str,
    tint: u32,
    active: bool,
    implicit: bool,
    hot: bool,
    heat: f32,
) {
    if implicit {
        let bounds = intersection(b, clip);
        if active && !hot && bounds.h >= 9. {
            ui.inputs.areas.push((action, bounds));
            ui.inputs.focus_only.push(action);
        }
        if heat <= 0. && !hot {
            return;
        }
        let color = crate::graphics::blend(ui.p.paper, tint, heat);
        tool(ui, b, clip, action, icon, color, active && hot);
    } else {
        tool(ui, b, clip, action, icon, tint, active);
    }
}
impl Records {
    fn identity(&self, slot: &Slot) -> &Arc<str> {
        match slot.entry {
            Entry::Public(i) => &self.view.rows[i].id,
            Entry::Protected(i) => &self.view.hidden[i].0,
        }
    }
    // A clipboard capture can insert a new date heading as well as a row.
    // Keep the visible entry still, including at non-default text scales.
    pub(super) fn history_position(&self) -> Option<(Arc<str>, i64, f32, f32)> {
        if self.scroll <= 0. {
            return None;
        }
        let scale = f32::from_bits(self.layout_width?.3);
        let group = (18. * scale).round() + 18.;
        let index = self
            .slots
            .partition_point(|s| s.offset <= self.scroll)
            .saturating_sub(1);
        let slot = self.slots.get(index)?;
        let top = slot.offset + if slot.group > 0 { group } else { 0. };
        Some((
            self.identity(slot).clone(),
            slot.stamp,
            top - self.scroll,
            scale,
        ))
    }
    pub(super) fn resume_history(&mut self, (id, stamp, y, scale): (Arc<str>, i64, f32, f32)) {
        let group = (18. * scale).round() + 18.;
        self.layout_history(scale, group);
        if let Some(slot) = self
            .slots
            .iter()
            .find(|s| s.stamp == stamp && self.identity(s) == &id)
        {
            let top = slot.offset + if slot.group > 0 { group } else { 0. };
            self.scroll = (top - y).max(0.);
        }
    }
    fn layout_history(&mut self, scale: f32, group: f32) {
        let key = (0, false, false, scale.to_bits());
        if self.layout_width == Some(key) {
            return;
        }
        self.layout_width = Some(key);
        let mut offset = 0.;
        for slot in &mut self.slots {
            slot.offset = offset;
            if slot.group > 0 {
                offset += group
            }
            let h = match slot.entry {
                Entry::Protected(_) => (18. * scale).round(),
                Entry::Public(i)
                    if matches!(
                        self.view.rows[i].kind,
                        Kind::Code | Kind::Color | Kind::Path
                    ) =>
                {
                    (14.5 * 1.42 * scale).round()
                }
                Entry::Public(_) => (20. * scale).round(),
            };
            slot.height = LINE.max(h + 19.);
            offset += slot.height;
        }
    }
    /// The window can contain 2,000 notes. Keep prefix offsets but only
    /// ask DirectWrite for line breaks on visible notes, once per width.
    fn layout_cards(&mut self, c: &mut Canvas, list: R, wide: bool, aligned: bool) {
        let line = (20. * c.text_scale()).round();
        let meta_h = (16. * c.text_scale()).round() + 4.;
        let key = (list.w.to_bits(), wide, aligned, c.text_scale().to_bits());
        if self.layout_width != Some(key) {
            self.layout_width = Some(key);
            let mut y = 0.;
            for s in &mut self.slots {
                s.offset = y;
                s.height = 29. + 2. * line + if wide { 0. } else { meta_h };
                s.measured = false;
                y += s.height;
            }
        }
        let lead = if aligned { 93. } else { 57. };
        let width = (list.w
            - lead
            - 10.
            - 28.
            - if self.batch {
                58.
            } else if wide {
                136.
            } else {
                68.
            })
        .max(1.);
        let top = self.scroll.min(
            self.slots
                .last()
                .map_or(0., |s| (s.offset + s.height - list.h).max(0.)),
        );
        let start = self
            .slots
            .partition_point(|s| s.offset < top)
            .saturating_sub(1);
        let mut y = self.slots[start].offset;
        let mut at = start;
        while at < self.slots.len() && y < top + list.h + 120. {
            let s = &mut self.slots[at];
            if !s.measured {
                let (leading, detail, meta) = match s.entry {
                    Entry::Protected(i) => {
                        let info = self.view.private_info.get(&self.view.hidden[i].0);
                        let meta = info.is_some_and(|m| {
                            !m.tags.is_empty()
                                || m.script && !m.language.is_empty()
                                || !m.category.is_empty()
                                    && self.category.as_deref() != Some(m.category.as_str())
                        });
                        (36., line, meta)
                    }
                    Entry::Public(i) => {
                        let row = &self.view.rows[i];
                        let script = row.kind == Kind::Code;
                        let (leading, detail, alias) = if let Some(f) = &row.file {
                            let alias = !row.title.is_empty()
                                && row.title.as_ref() != filename(f)
                                && !filename(f)
                                    .strip_prefix(row.title.as_ref())
                                    .is_some_and(|v| v.starts_with('.'));
                            (if wide && visual(f) { 48. } else { 36. }, line, alias)
                        } else {
                            let h = c
                                .record_text(
                                    self.snippets
                                        .get(&row.id)
                                        .map_or_else(|| note_detail(row), String::as_str),
                                    width,
                                    script,
                                )
                                .map_or(0., |v| v.height.round());
                            (36., h, false)
                        };
                        (
                            leading,
                            detail,
                            alias
                                || !row.tags.is_empty()
                                || script && !row.language.is_empty()
                                || !row.category.is_empty()
                                    && self.category.as_deref() != Some(row.category.as_str()),
                        )
                    }
                };
                let content = line
                    + if detail > 0. { 4. + detail } else { 0. }
                    + if meta && !wide { meta_h } else { 0. };
                s.height = 25. + content.max(leading);
                s.measured = true;
            }
            s.offset = y;
            y += s.height;
            at += 1;
        }
        if self.slots.get(at).is_some_and(|s| s.offset != y) {
            for s in &mut self.slots[at..] {
                s.offset = y;
                y += s.height;
            }
        }
    }
    fn draw_list(
        &mut self,
        ui: &mut Ui,
        list: R,
        wide: bool,
        today: Day,
        connection: Option<u64>,
        owner: usize,
    ) {
        let p = ui.p;
        let fav = self.favorite;
        let button = Action::Record;
        if self.slots.is_empty() {
            self.release_images();
            if self.loaded {
                self.scroll = 0.;
                self.restore = None;
                let title = if !self.query.is_empty()
                    || self.filter != 0
                    || self.section > 0
                    || self.category.is_some()
                {
                    "没有匹配的记录"
                } else if fav {
                    "收藏夹还是空的"
                } else if self.view.recording {
                    "还没有剪贴板记录"
                } else {
                    "已暂停记录"
                };
                ui.c.center(list, title, 14., 500, p.muted)
            }
            return;
        }
        let align = fav && wide && self.align_previews;
        let lead = if align { 93. } else { 57. };
        let scale = ui.c.text_scale();
        let group = (18. * scale).round() + 18.;
        let restore = self.restore.take();
        // Only retain a checked row if it was on screen before resizing.
        // Scrolling away or selecting all must not drag the list back.
        let keep = if self.batch {
            self.batch_viewport
                .replace((list.w, list.h, scale))
                .and_then(|old| {
                    if old == (list.w, list.h, scale)
                        || restore.is_some()
                        || ui.inputs.scrollbar.held()
                    {
                        return None;
                    }
                    let id = self.selected.last()?;
                    self.slots.iter().position(|s| {
                        let top = s.offset - self.scroll
                            + if s.group > 0 {
                                (18. * old.2).round() + 18.
                            } else {
                                0.
                            };
                        top < old.1 && top + s.height > 0. && self.identity(s) == id
                    })
                })
        } else {
            self.batch_viewport = None;
            None
        };
        if fav {
            self.layout_cards(ui.c, list, wide, align);
            if let Some((id, stamp, top, _)) = restore {
                if let Some(i) = self
                    .slots
                    .iter()
                    .position(|s| s.stamp == stamp && self.identity(s) == &id)
                {
                    self.scroll = (self.slots[i].offset - top).max(0.);
                    // The bookmark may have moved beyond the initially measured rows.
                    self.layout_cards(ui.c, list, wide, align);
                    self.scroll = (self.slots[i].offset - top).max(0.);
                }
            }
        } else if let Some((id, stamp, top, _)) = restore {
            self.resume_history((id, stamp, top, scale));
        } else {
            self.layout_history(scale, group)
        }
        if let Some(index) = keep {
            for pass in 0..2 {
                let slot = &self.slots[index];
                let top = slot.offset + if slot.group > 0 { group } else { 0. };
                let to = self.scroll.max(top + slot.height - list.h).min(top).max(0.);
                if (to - self.scroll).abs() < 0.01 {
                    break;
                }
                self.scroll = to;
                if !fav || pass > 0 {
                    break;
                }
                self.layout_cards(ui.c, list, wide, align);
            }
        }
        self.expire_disclosure(Instant::now());
        let compact = list.w < 530.;
        let clock_scale = scale.min(1.8);
        let badge_height = (18. * scale).min(26.);
        let badge_width = badge_height
            * match self.selected.len() {
                0..=99 => 1.,
                100..=999 => 1.35,
                _ => 1.7,
            };
        let clock_col = if compact {
            61. + 38. * (clock_scale - 1.)
        } else {
            18. + 72. * clock_scale
        };
        let private_width = if fav {
            list.w - lead - if wide { 174. } else { 140. }
        } else {
            list.w - clock_col - 46.
        };
        let disclosure = self
            .revealed
            .as_mut()
            .and_then(|v| {
                use crate::graphics::PrivateView;
                let kind = if !fav {
                    PrivateView::Clipboard
                } else if self
                    .view
                    .private_info
                    .get(&v.id)
                    .is_some_and(|info| info.script)
                {
                    PrivateView::Script
                } else {
                    PrivateView::Note
                };
                v.layout(ui.c, private_width, kind)
            })
            .cloned();
        let expanded = if self.expanded.is_none() && disclosure.is_none() {
            None
        } else {
            self.slots.iter().position(|slot| match slot.entry {
                Entry::Public(i) => self.expanded.as_ref() == Some(&self.view.rows[i].id),
                Entry::Protected(i) => disclosure.is_some() && self.index_revealed(i),
            })
        };
        let extra = expanded.map_or(0., |slot| {
            let Entry::Public(i) = self.slots[slot].entry else {
                let h = disclosure.as_ref().map_or(0., |v| v.height);
                return if fav {
                    (h.round() - (20. * scale).round()).max(0.)
                } else {
                    h + 10.
                };
            };
            let body = &self.view.rows[i].body;
            let width = (list.w - if compact { 92. } else { 278. }).max(74.);
            let mut lines = 0usize;
            for text in body.lines().take(10) {
                if text.len() > 1200 {
                    lines = 10;
                    break;
                }
                lines += (ui.c.measure(text, 14., 400) / width).ceil().max(1.) as usize;
                if lines >= 10 {
                    break;
                }
            }
            let h =
                lines.clamp(2, 10) as f32 * (21. * scale).round() + if compact { 76. } else { 42. };
            h.min((list.h - 56.).max(84.))
        });
        let offset = |n: usize| self.slots[n].offset;
        let end = self.slots.len() - 1;
        let total = offset(end)
            + self.slots[end].height
            + if self.slots[end].group > 0 { group } else { 0. }
            + extra
            + if fav { 5. } else { 0. };
        let max = (total - list.h).max(0.);
        if std::mem::take(&mut self.expanding) {
            if let Some(i) = expanded {
                let top = offset(i) + if self.slots[i].group != 0 { group } else { 0. };
                self.scroll = self
                    .scroll
                    .max(top + self.slots[i].height + extra - list.h)
                    .min(top);
            }
        }
        self.scroll = self.scroll.clamp(0., max);
        ui.inputs.max_scroll = max;
        let start = self
            .slots
            .partition_point(|s| s.offset < self.scroll - extra)
            .saturating_sub(1);
        let mut wanted = Vec::new();
        ui.c.clip(list);
        for (n, slot) in self.slots.iter().enumerate().skip(start) {
            let mut y = list.y + offset(n) - self.scroll;
            if expanded.is_some_and(|e| e < n) {
                y += extra
            }
            if y >= list.y + list.h {
                break;
            }
            if let Entry::Public(i) = slot.entry {
                if expanded.is_none() && self.query.is_empty() {
                    y = ui.inputs.placements.y(
                        ("record", fav, &self.view.rows[i].id),
                        self.slots.len(),
                        self.scroll,
                        y,
                    );
                }
            }
            if slot.group != 0 {
                let name = if slot.pinned {
                    "已固定".to_string()
                } else {
                    match slot.day {
                        Some(d) if d == today => "今天".into(),
                        Some(d) if d == today.add(-1) => "昨天".into(),
                        Some(d) => format!("{}年{}月{}日", d.year, d.month, d.day),
                        None => "历史记录".into(),
                    }
                };
                let w = ui.c.measure(&name, 13., 600).ceil() + 2.;
                ui.c.round(
                    r(list.x + 6., y + group * 0.5 - 3., 5., 5.),
                    2.5,
                    if p.dark { 0x6ee2bb } else { 0x087844 },
                );
                ui.c.text(r(list.x + 17.5, y + 4., w, group), &name, 13., 600, p.ink);
                ui.c.text(
                    r(list.x + 22. + w, y + 4., 65., group),
                    &slot.group.to_string(),
                    12.5,
                    400,
                    p.muted,
                );
                y += group
            }
            let opened = expanded == Some(n);
            let line = slot.height;
            let region = r(list.x, y, list.w, line + if opened { extra } else { 0. });
            let surface = if fav {
                r(region.x, region.y, region.w, region.h - 1.)
            } else {
                region
            };
            let hit = intersection(surface, list);
            if hit.h < 1. {
                continue;
            }
            let right = region.x + region.w;
            let active = self.loaded && !self.saving;
            let leading = if self.batch && !fav {
                badge_width + 8.
            } else {
                0.
            };
            let text_x = list.x + leading + if fav { lead } else { clock_col };
            if !fav {
                let time = std::str::from_utf8(&slot.clock).unwrap_or("");
                ui.c.text(
                    r(
                        list.x
                            + 10.
                            + if matches!(slot.entry, Entry::Protected(_)) {
                                0.
                            } else if self.batch {
                                leading
                            } else {
                                0.
                            },
                        y,
                        clock_col - 17.,
                        line,
                    ),
                    time,
                    13.,
                    400,
                    p.muted,
                );
            }
            if n < end && self.slots[n + 1].group == 0 {
                let x = if fav {
                    list.x + 38.
                } else {
                    text_x - leading - 6.
                };
                ui.separator(r(
                    x,
                    y + region.h - 1.,
                    right - x - if fav { 8. } else { 12. },
                    1.,
                ))
            }
            let i = match slot.entry {
                Entry::Protected(idx) => {
                    self.private_row(
                        ui,
                        idx,
                        region,
                        list,
                        text_x,
                        wide,
                        active,
                        if opened { disclosure.as_ref() } else { None },
                    );
                    continue;
                }
                Entry::Public(i) => i,
            };
            let row = &self.view.rows[i];
            let key = button(Button::Copy(i));
            let hot = [ui.inputs.hot, ui.inputs.down, ui.inputs.focus]
                .into_iter()
                .flatten()
                .any(|a| hover_row(a) == Some(key));
            let heat = ui.inputs.record_hover(key);
            if active && !self.batch {
                ui.inputs.record_rows.push((key, hit));
            }
            let file_id = row
                .file
                .as_ref()
                .and_then(|_| u128::from_str_radix(&row.id, 16).ok());
            let missing = self.file_missing(i);
            let connection = connection.filter(|_| !missing);
            let cy = y + (line - 1.) * 0.5;
            let pin = if row.pinned {
                "material:push_pin_rounded"
            } else {
                "material:push_pin_outlined"
            };
            let pin_color = if row.pinned { p.action } else { p.muted };
            let mut actions = [(Action::PanelBody, "", 0u32); 4];
            let mut slots = 0;
            let mut push = |item| {
                actions[slots] = item;
                slots += 1;
            };
            let lean = !fav && (compact || region.w / scale < 462.);
            if !self.batch {
                if fav {
                    let copied =
                        self.feedback == Some("已复制") && self.copied_id.as_ref() == Some(&row.id);
                    let copy = if copied {
                        "check"
                    } else {
                        "material:copy_outlined"
                    };
                    let copy_color = if copied {
                        if p.dark {
                            0x6ee2bb
                        } else {
                            0x167446
                        }
                    } else {
                        p.muted
                    };
                    if row.file.is_some() {
                        if !missing {
                            push((button(Button::Copy(i)), copy, copy_color));
                        }
                        if let Some(link) = connection {
                            push((
                                button(Button::Send(i, link)),
                                "material:send_to_mobile_rounded",
                                p.muted,
                            ));
                        }
                        push((button(Button::Pin(i)), pin, pin_color));
                        push((button(Button::More(i)), "more", p.muted))
                    } else {
                        if heat > 0. || copied {
                            let color = if copied {
                                copy_color
                            } else {
                                crate::graphics::blend(p.paper, p.action, heat)
                            };
                            ui.c.icon(
                                copy,
                                right - if wide { 160. } else { 92. },
                                cy,
                                17.,
                                Some(color),
                            );
                        }
                        push((button(Button::Pin(i)), pin, pin_color));
                        if wide {
                            push((button(Button::Edit(i)), "material:edit_outlined", p.muted));
                            push((
                                button(Button::Delete(i)),
                                "material:delete_outline_rounded",
                                p.muted,
                            ));
                        } else if !wide {
                            push((button(Button::More(i)), "more", p.muted))
                        }
                    }
                } else {
                    // On narrow rows keep the bookmark within reach and leave room
                    // for the match. Pin and delete move into this row's menu.
                    if !lean {
                        push((button(Button::Pin(i)), pin, pin_color));
                    }
                    push((
                        button(Button::Collect(i)),
                        "material:bookmark_add_outlined",
                        p.muted,
                    ));
                    if !lean && !row.pinned {
                        push((
                            button(Button::Delete(i)),
                            "material:delete_outline_rounded",
                            p.muted,
                        ))
                    }
                    push((button(Button::More(i)), "more", p.muted));
                }
            }
            let actions = &actions[..slots];
            let action_width = if fav { 34. } else { 32. };
            let tools = if self.batch {
                36.
            } else {
                actions.len() as f32 * action_width
            };
            let reserved = if fav && self.batch {
                58.
            } else if fav && wide {
                136.
            } else if !fav && !self.batch && !lean {
                128.
            } else {
                tools
            };
            if self.batch {
                let action = button(Button::Select(i));
                if active {
                    ui.hit(action, hit, 8.);
                }
                let selected = self.selection_order.get(&row.id).copied();
                let w = if selected.is_some() {
                    badge_width
                } else {
                    badge_height
                };
                let check = r(
                    if fav { right - w - 9. } else { list.x + 12. },
                    cy - badge_height / 2.,
                    w,
                    badge_height,
                );
                if let Some(n) = selected {
                    ui.c.round_a(hit, 8., p.accent, if p.dark { 0.115 } else { 0.064 });
                    ui.c.round(check, 5., p.accent);
                    ui.c.center(
                        check,
                        &(n + 1).to_string(),
                        11. * scale.min(1.4) / scale,
                        600,
                        0xffffff,
                    );
                } else {
                    ui.c.stroke_round(
                        check,
                        5.5,
                        crate::graphics::blend(p.paper, p.muted, 0.75),
                        1.5,
                    )
                }
            } else if active && (!missing || row.file.as_ref().is_some_and(|f| !f.managed)) {
                if self.pending_location.as_ref() == Some(&row.id) {
                    ui.c.round(hit, 8., p.selected)
                }
                let action = button(if missing {
                    Button::Relink(i)
                } else if row.file.is_some() {
                    Button::Preview(i)
                } else {
                    Button::Copy(i)
                });
                if heat > 0. || ui.inputs.down == Some(action) {
                    ui.c.round_a(
                        hit,
                        8.,
                        p.ink,
                        if ui.inputs.down == Some(action) {
                            0.10
                        } else {
                            0.045 * heat
                        },
                    );
                }
                if ui.inputs.focus == Some(action) {
                    ui.c.rim(hit, 8., p.action, 1.)
                }
                ui.inputs.areas.push((
                    action,
                    r(
                        hit.x,
                        hit.y,
                        (hit.w - if fav { reserved } else { tools }).max(1.),
                        hit.h,
                    ),
                ));
            }
            for (j, &(action, key, tint)) in actions.iter().enumerate() {
                let x = if fav && wide {
                    // Leave inactive slots in place so hovering a file never
                    // moves the copy/send buttons underneath the pointer.
                    right
                        - action_width
                            * match action {
                                Action::Record(Button::Copy(_)) => {
                                    if connection.is_some() {
                                        4.
                                    } else {
                                        3.
                                    }
                                }
                                Action::Record(Button::Send(..)) => 3.,
                                Action::Record(Button::Pin(_)) => {
                                    if row.file.is_some() {
                                        2.
                                    } else {
                                        3.
                                    }
                                }
                                Action::Record(Button::Edit(_)) => 2.,
                                _ => 1.,
                            }
                } else {
                    right - tools + j as f32 * action_width
                };
                let implicit = !fav && !lean
                    || wide
                        && matches!(
                            action,
                            Action::Record(Button::Pin(_) | Button::Edit(_) | Button::Delete(_))
                        )
                        && !(matches!(action, Action::Record(Button::Pin(_))) && row.pinned);
                row_tool(
                    ui,
                    r(x, cy - action_width / 2., action_width, action_width),
                    list,
                    action,
                    key,
                    tint,
                    active,
                    implicit,
                    hot,
                    heat,
                );
            }
            if fav {
                let art = if let (Some(id), Some(f)) = (file_id, row.file.as_ref()) {
                    wanted.push((id, f));
                    if visual(f) && !missing {
                        let (w, h) = if wide { (72., 48.) } else { (36., 36.) };
                        let tile = r(region.x + 9., cy - h * 0.5, w, h);
                        ui.c.round(tile, 10., p.soft);
                        self.previews
                            .as_mut()
                            .and_then(|c| c.draw_rounded(id, ui.c, tile, 10., !wide))
                            == Some(true)
                    } else {
                        false
                    }
                } else {
                    false
                };
                self.favorite_line(
                    ui,
                    row,
                    r(region.x, y, region.w - reserved - 10., line - 1.),
                    wide,
                    lead,
                    art,
                    missing,
                );
            } else {
                let b = r(text_x, y, right - reserved - text_x - 10., region.h);
                self.clip_line(ui, row, i, b, list, opened, active && !self.batch)
            }
        }
        if fav && !wanted.is_empty() {
            self.previews
                .get_or_insert_with(Default::default)
                .visible_checked(&wanted, thumbnail, move || {
                    if owner != 0 {
                        unsafe {
                            windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                                owner as _,
                                history::THUMB_READY,
                                0,
                                0,
                            );
                        }
                    }
                });
        } else {
            self.previews = None;
        }
        let inset = if fav { 5. } else { 0. };
        ui.scrollbar(
            if fav {
                ScrollPane::Favorites
            } else {
                ScrollPane::Clipboard
            },
            r(list.x, list.y - inset, list.w, list.h + inset),
            self.scroll,
            max,
            14.,
            if p.dark { 0.28 } else { 0.15 },
        );
        ui.c.pop()
    }

    fn private_row(
        &self,
        ui: &mut Ui,
        idx: usize,
        region: R,
        list: R,
        x: f32,
        wide: bool,
        active: bool,
        disclosure: Option<&crate::graphics::DocumentText>,
    ) {
        let p = ui.p;
        let button = Action::Record;
        let (_, title, _) = &self.view.hidden[idx];
        let right = region.x + region.w;
        let cy = region.y + (region.h - 1.) / 2.;
        let opened = disclosure.is_some();
        if self.batch {
            let tint = crate::graphics::blend(p.muted, p.paper, 0.48);
            ui.c.material("visibility_outlined", x + 12., cy, 16., tint);
            ui.c.text(
                r(x + 28., region.y, right - x - 36., region.h),
                if self.favorite {
                    title
                } else {
                    "显示敏感内容"
                },
                13.,
                400,
                tint,
            );
            return;
        }
        let eye = if opened {
            "material:visibility_off_outlined"
        } else {
            "material:visibility_outlined"
        };
        if !self.favorite {
            let key = button(Button::PrivateCopy(idx));
            if active {
                ui.inputs
                    .record_rows
                    .push((key, intersection(region, list)));
            }
            let emphasized = [ui.inputs.hot, ui.inputs.down, ui.inputs.focus]
                .into_iter()
                .flatten()
                .any(|a| hover_row(a) == Some(key));
            let heat = ui.inputs.record_hover(key);
            if heat > 0. {
                ui.c.round_a(intersection(region, list), 8., p.accent, 0.055 * heat);
            }
            // Never put the clear value into search, a clipboard history
            // excerpt, a tooltip, accessibility text, or a bulk action.
            if let Some(doc) = disclosure {
                ui.c.draw_document_text(doc, x + 4., region.y + 8., p.ink, 0..0, 0);
            }
            let y = region.y + region.h - LINE;
            let caption = if opened {
                "隐藏内容"
            } else {
                "显示敏感内容"
            };
            let reveal = intersection(
                r(
                    x,
                    y + 3.,
                    (ui.c.measure(caption, 13., 400).ceil() + 32.).min(right - 36. - x),
                    36.,
                ),
                list,
            );
            if active && reveal.h >= 9. {
                ui.hit(button(Button::Reveal(idx)), reveal, 7.);
            }
            ui.c.icon(eye, x + 12., y + 21., 16., Some(p.muted));
            ui.c.text(
                r(x + 28., y, (right - x - 65.).max(1.), 42.),
                caption,
                13.,
                400,
                p.muted,
            );
            if emphasized || heat > 0. {
                let tint = crate::graphics::blend(p.paper, p.muted, heat);
                tool(
                    ui,
                    r(right - 90., y + 1., 40., 40.),
                    list,
                    key,
                    "copy",
                    tint,
                    active && emphasized,
                );
                tool(
                    ui,
                    r(right - 50., y + 1., 40., 40.),
                    list,
                    button(Button::SecretMenu(idx)),
                    "more",
                    tint,
                    active && emphasized,
                );
            }
            return;
        }
        let info = self.view.private_info.get(&self.view.hidden[idx].0);
        let reserved = if wide { 136. } else { 102. };
        let actions = right - reserved;
        let width = (actions - x - 38.).max(1.);
        let metadata = info
            .map(|m| self.favorite_metadata(&m.language, &m.tags, &m.category, vec![]))
            .unwrap_or_default();
        let meta_w = if wide && !metadata.is_empty() {
            ui.c.measure(&metadata, 12., 400)
                .min((width - 12.).max(0.) * 0.4)
        } else {
            0.
        };
        if active {
            ui.inputs
                .record_rows
                .push((button(Button::PrivateCopy(idx)), intersection(region, list)));
            ui.hit(
                button(Button::PrivateCopy(idx)),
                intersection(
                    r(
                        region.x,
                        region.y,
                        (region.w - reserved).max(1.),
                        (region.h - 1.).max(1.),
                    ),
                    list,
                ),
                8.,
            );
        }
        let key = button(Button::PrivateCopy(idx));
        let hot = [ui.inputs.hot, ui.inputs.down, ui.inputs.focus]
            .into_iter()
            .flatten()
            .any(|action| hover_row(action) == Some(key));
        let heat = ui.inputs.record_hover(key);
        let copied = self.feedback == Some("已复制")
            && self.copied_id.as_ref() == Some(&self.view.hidden[idx].0);
        let target = intersection(
            r(region.x, region.y, region.w - reserved, region.h - 1.),
            list,
        );
        if heat > 0. || ui.inputs.down == Some(key) {
            ui.c.round_a(
                target,
                8.,
                p.ink,
                if ui.inputs.down == Some(key) {
                    0.10
                } else {
                    0.045 * heat
                },
            );
        }
        if ui.inputs.focus == Some(key) {
            ui.c.rim(target, 8., p.action, 1.);
        }
        if heat > 0. || copied {
            let tint = if copied {
                if p.dark {
                    0x6ee2bb
                } else {
                    0x167446
                }
            } else {
                crate::graphics::blend(p.paper, p.action, heat)
            };
            ui.c.icon(
                if copied {
                    "check"
                } else {
                    "material:copy_outlined"
                },
                actions - 24.,
                cy,
                17.,
                Some(tint),
            );
        }
        let scale = ui.c.text_scale();
        let line = (20. * scale).round();
        let meta_h = (16. * scale).round();
        let low = !wide && !metadata.is_empty();
        let detail_h = disclosure.map_or(line, |d| d.height.round().max(line));
        let top = cy - (line + 4. + detail_h + if low { meta_h + 4. } else { 0. }) * 0.5;
        let icon_center = (x + region.x - 3.) * 0.5;
        if opened {
            let icon = if info.is_some_and(|m| m.script) {
                "feature:clipboardCode"
            } else {
                "feature:clipboardText"
            };
            ui.c.icon(icon, icon_center, cy, 30., None);
        } else {
            ui.c.round_a(
                r(icon_center - 18., cy - 18., 36., 36.),
                10.,
                p.supporting(),
                if p.dark { 0.16 } else { 0.08 },
            );
            ui.c.material("lock_outline_rounded", icon_center, cy, 19., p.supporting());
        }
        let available = (width - if meta_w > 0. { meta_w + 12. } else { 0. }).max(1.);
        ui.c.text(r(x, top, available, line), title, 14., 600, p.ink);
        if meta_w > 0. {
            ui.c.text(
                r(
                    x + width - meta_w,
                    top + (line - meta_h) * 0.5,
                    meta_w + 0.5,
                    meta_h,
                ),
                &metadata,
                12.,
                400,
                p.supporting(),
            );
        } else if low {
            ui.c.text(
                r(x, top + line + detail_h + 8., width, meta_h),
                &metadata,
                12.,
                400,
                p.muted,
            );
        }
        let y = top + line + 4.;
        if let Some(doc) = disclosure {
            ui.c.clip(r(x, y, width, detail_h));
            ui.c.draw_document_text(doc, x, y, p.supporting(), 0..0, 0);
            ui.c.pop();
        } else {
            ui.c.text(
                r(x, y, width, line),
                "••••  ••••  ••••",
                15.,
                400,
                p.supporting(),
            );
        }
        let op = |n: usize| r(actions + n as f32 * 34., cy - 17., 34., 34.);
        tool(
            ui,
            op(0),
            list,
            button(Button::Reveal(idx)),
            eye,
            p.muted,
            active,
        );
        let pinned = self.private_pinned(idx);
        row_tool(
            ui,
            op(1),
            list,
            button(Button::PrivatePin(idx)),
            if pinned {
                "material:push_pin_rounded"
            } else {
                "material:push_pin_outlined"
            },
            if pinned { p.action } else { p.muted },
            active,
            wide && !pinned,
            hot,
            heat,
        );
        if wide {
            tool(
                ui,
                op(2),
                list,
                button(Button::PrivateEdit(idx)),
                "material:edit_outlined",
                p.muted,
                active,
            );
            row_tool(
                ui,
                op(3),
                list,
                button(Button::PrivateDelete(idx)),
                "material:delete_outline_rounded",
                p.muted,
                active,
                true,
                hot,
                heat,
            );
        } else {
            tool(
                ui,
                op(2),
                list,
                button(Button::SecretMenu(idx)),
                "more",
                p.muted,
                active,
            );
        }
    }
    fn favorite_metadata(
        &self,
        language: &str,
        tags: &str,
        category: &str,
        mut items: Vec<String>,
    ) -> String {
        if !language.is_empty() {
            items.push(language.to_uppercase());
        }
        if let Some(cat) = self
            .view
            .categories
            .iter()
            .find(|c| c.id == category && self.category.as_ref() != Some(&c.id))
        {
            items.push(cat.name.clone());
        }
        for tag in tags.split_whitespace() {
            items.push(format!("#{}", tag.trim_start_matches('#')));
        }
        items.join("   ")
    }
    fn favorite_line(
        &self,
        ui: &mut Ui,
        row: &Row,
        b: R,
        wide: bool,
        lead: f32,
        art: bool,
        missing: bool,
    ) {
        let p = ui.p;
        let cy = b.mid().1;
        let file = row.file.as_ref();
        let name = file.map_or("", filename);
        let mut title = row.title.as_ref();
        if file.is_some()
            && (title.is_empty() || name.strip_prefix(title).is_some_and(|v| v.starts_with('.')))
        {
            title = name;
        }
        if !art {
            let center = b.x + (lead - 3.) * 0.5;
            if file.is_some() {
                ui.c.file_mark(name, center, cy, 32.);
            } else {
                ui.c.icon(
                    if row.kind == Kind::Code {
                        "feature:clipboardCode"
                    } else {
                        "feature:clipboardText"
                    },
                    center,
                    cy,
                    30.,
                    None,
                );
            }
        }
        let alias = file.is_some() && title != name && !missing;
        let mut meta = vec![];
        let info;
        let detail = if missing {
            if file.is_some_and(|f| !f.managed) {
                "找不到原文件 · 重新定位"
            } else {
                "文件副本不可用"
            }
        } else if let Some(f) = file {
            info = format!(
                "{}{}",
                size(f.size),
                if f.managed { "" } else { " · 引用原文件" }
            );
            if alias {
                meta.push(info);
                name
            } else {
                info.as_str()
            }
        } else {
            self.snippets
                .get(&row.id)
                .map_or_else(|| note_detail(row), String::as_str)
        };
        let metadata = self.favorite_metadata(
            if row.kind == Kind::Code {
                &row.language
            } else {
                ""
            },
            &row.tags,
            &row.category,
            meta,
        );
        let x = b.x + lead;
        let width = (b.w - lead - if wide || file.is_none() { 28. } else { 0. }).max(1.);
        let measured = if !metadata.is_empty() {
            ui.c.measure(&metadata, 12., 400)
        } else {
            0.
        };
        let meta_w = if wide {
            measured.min((width - 12.).max(0.) * 0.4)
        } else {
            0.
        };
        let preview = if file.is_none() {
            ui.c.record_text(detail, width, row.kind == Kind::Code)
        } else {
            None
        };
        let line = (20. * ui.c.text_scale()).round();
        let meta_h = (16. * ui.c.text_scale()).round();
        let detail_h = if detail.is_empty() {
            0.
        } else {
            4. + preview.as_ref().map_or(line, |d| d.height.round())
        };
        let low = !wide && !metadata.is_empty();
        let top = cy - (line + detail_h + if low { meta_h + 4. } else { 0. }) * 0.5;
        let title_rect = r(
            x,
            top,
            (width - if meta_w > 0. { meta_w + 12. } else { 0. }).max(1.),
            line,
        );
        if self.marks.active() {
            let displayed = if file.is_some() && title == name {
                ui.c.fit_name(title, title_rect.w, 14., 600, 1)
            } else {
                std::borrow::Cow::Borrowed(title)
            };
            ui.c.matched_line(
                title_rect,
                &displayed,
                14.,
                600,
                p.ink,
                None,
                &self.marks.for_label(&displayed),
                p.action,
            );
        } else if file.is_some() && title == name {
            ui.c.file_name(title_rect, title, 14., 600, p.ink);
        } else {
            ui.c.text(title_rect, title, 14., 600, p.ink);
        }
        if let Some(doc) = preview {
            if self.marks.active() {
                ui.c.mark_document(
                    &doc,
                    r(x, top + line + 4., width, doc.height),
                    &self.marks.for_label(detail),
                    p.action,
                );
            }
            ui.c.draw_document_text(&doc, x, top + line + 4., p.supporting(), 0..0, 0);
        } else if !detail.is_empty() {
            let body = r(x, top + line + 4., width, line);
            if alias && self.marks.active() {
                let displayed = ui.c.fit_name(detail, body.w, 15., 400, 1);
                ui.c.matched_line(
                    body,
                    &displayed,
                    15.,
                    400,
                    p.supporting(),
                    None,
                    &self.marks.for_label(&displayed),
                    p.action,
                );
            } else if alias {
                ui.c.file_name(body, detail, 15., 400, p.supporting());
            } else {
                ui.c.text(
                    body,
                    detail,
                    15.,
                    400,
                    if missing && file.is_some_and(|f| !f.managed) {
                        p.action
                    } else if missing {
                        p.danger
                    } else {
                        p.supporting()
                    },
                );
            }
        }
        if meta_w > 0. {
            ui.c.text(
                r(
                    x + width - meta_w,
                    top + (line - meta_h) * 0.5,
                    meta_w + 0.5,
                    meta_h,
                ),
                &metadata,
                12.,
                400,
                p.supporting(),
            )
        } else if low {
            ui.c.text(
                r(x, top + line + 4. + detail_h, width, meta_h),
                &metadata,
                12.,
                400,
                p.supporting(),
            )
        }
    }
    fn clip_line(
        &self,
        ui: &mut Ui,
        row: &Row,
        i: usize,
        b: R,
        list: R,
        opened: bool,
        active: bool,
    ) {
        let p = ui.p;
        let line = if opened { LINE } else { b.h };
        let cy = b.y + (line - 1.) * 0.5;
        let first = row
            .body
            .trim_start()
            .split(['\r', '\n'])
            .next()
            .unwrap_or_default();
        let preview = first
            .char_indices()
            .nth(240)
            .map_or(first, |(end, _)| &first[..end]);
        let mut x = b.x;
        let mut color = p.ink;
        let mono = matches!(row.kind, Kind::Code | Kind::Path | Kind::Color);
        let text_size = if mono { 14.5 } else { 15. };
        // Measure the same leading icon that is actually drawn. A short URL
        // should not need unfolding just because it is a URL.
        let more = row.body.as_ref() != preview;
        let leading = if b.w <= 86. {
            0.
        } else {
            match row.kind {
                Kind::Link | Kind::Path | Kind::Code => 33.5,
                Kind::Color => 23.,
                _ => 0.,
            }
        };
        let available = b.w - leading;
        let expandable = !self.batch
            && (opened || more || !ui.c.preview_fits(preview, available, text_size, mono));
        let arrow = if expandable { 28. } else { 0. };
        let gap = b.w - arrow;
        if gap > 86. && !opened {
            match row.kind {
                Kind::Link => {
                    // Keep the complete URL visible once. The leading icon
                    // opens it, clicking the address retains normal row copy.
                    let open = Action::Record(Button::Open(i));
                    let area = r(x, cy - 13., 26., 26.);
                    let hot =
                        active && (ui.inputs.hot == Some(open) || ui.inputs.focus == Some(open));
                    if active {
                        let hit = intersection(area, list);
                        if hit.h > 8. {
                            ui.hit(open, hit, 7.);
                        }
                    }
                    if hot {
                        ui.c.material("arrow_outward_rounded", x + 13., cy, 17., p.action);
                    } else {
                        ui.c.icon("feature:clipboardLink", x + 13., cy, 17., None);
                    }
                    x += 33.5;
                    color = p.action;
                }
                Kind::Path | Kind::Code => {
                    let code = row.kind == Kind::Code;
                    let chip = r(x, cy - 9.75, 25.5, 19.5);
                    ui.c.round_a(chip, 6., p.canvas, 0.85);
                    ui.c.rim(
                        chip,
                        6.,
                        crate::graphics::blend(p.canvas, p.line, 0.65),
                        0.75,
                    );
                    if !code && active {
                        let hit = intersection(r(x, cy - 13., 26., 26.), list);
                        if hit.h > 8. {
                            ui.hit(Action::Record(Button::Open(i)), hit, 5.)
                        }
                    }
                    ui.c.icon(
                        if code {
                            "feature:clipboardCode"
                        } else {
                            "feature:folder"
                        },
                        x + 12.75,
                        cy,
                        13.,
                        None,
                    );
                    x += 33.5
                }
                Kind::Color => {
                    if let Some(color) = mori_workspace::history::tools::argb(
                        &preview.encode_utf16().collect::<Vec<_>>(),
                    ) {
                        let block = r(x, cy - 7.5, 15., 15.);
                        ui.c.round_a(block, 4.5, color & 0xffffff, (color >> 24) as f32 / 255.);
                        ui.c.rim(block, 4.5, p.ink, 0.20);
                        x += 23.;
                    }
                }
                _ => {}
            }
        }
        let width = b.x + b.w - arrow - x - if arrow > 0. { 4. } else { 0. };
        let mut has_collapse = false;
        if opened {
            let compact = list.w < 530.;
            let mut area = if compact {
                r(list.x + 11., b.y + 37., list.w - 28., b.h - 79.)
            } else {
                r(b.x, b.y + 12., b.w - arrow - 4., b.h - 58.)
            };
            if row.kind == Kind::Code {
                ui.c.round(area, 8., if p.dark { 0x101116 } else { p.canvas });
                ui.c.rim(area, 8., p.line, 0.75);
                area = area.inset(12.);
            }
            if active && area.w > 16. && area.h > 12. && intersection(area, list).h > 1. {
                ui.inputs.excerpt = Some((ui::ExcerptSource::History(i), area, list));
            }
            let mut left = if compact { list.x + 11. } else { b.x };
            let right = if compact {
                list.x + list.w - 9.
            } else {
                b.x + b.w
            };
            let bottom = b.y + b.h - 36.;
            let (lines, len) = self.expanded_stats;
            let mut items = Vec::with_capacity(4);
            if len > 32768 {
                items.push((Button::Detail(i), "查看全文", ""));
            }
            if row.kind == Kind::Link {
                items.push((
                    Button::Open(i),
                    "打开链接",
                    "material:arrow_outward_rounded",
                ));
            } else if row.kind == Kind::Path {
                items.push((Button::Open(i), "打开位置", "material:folder_open_rounded"));
            }
            items.push((Button::Expand(i), "收起", ""));
            let caption = format!("{lines} 行 · {len} 字符");
            let label_width = ui.c.measure(&caption, 12., 400).ceil() + 10.;
            let needed = items
                .iter()
                .map(|(_action, label, icon)| {
                    if !icon.is_empty() {
                        94.
                    } else if *label == "收起" {
                        60.
                    } else {
                        78.
                    }
                })
                .sum::<f32>();
            if right - left >= label_width + needed {
                ui.c.text(
                    r(left, bottom, label_width, 27.),
                    &caption,
                    12.,
                    400,
                    p.muted,
                );
                left += label_width;
            }
            for (button, label, icon) in items {
                let collapse = button == Button::Expand(i);
                let width = if collapse {
                    52.
                } else if icon.is_empty() {
                    70.
                } else {
                    86.
                };
                if left + width > right {
                    continue;
                }
                let area = r(left, bottom, width, 27.);
                let hit = intersection(area, list);
                if !collapse {
                    ui.c.round(
                        area,
                        13.5,
                        if row.kind == Kind::Link && button == Button::Open(i) {
                            p.selected
                        } else {
                            p.canvas
                        },
                    );
                    ui.c.rim(area, 13.5, p.line, 0.78);
                }
                if active && hit.h >= 10. {
                    ui.hit(Action::Record(button), hit, 12.);
                }
                if collapse {
                    has_collapse = hit.h >= 10.;
                    ui.chevron(r(left + 1., bottom, 18., 27.), true, p.muted);
                    ui.c.text(r(left + 22., bottom, 30., 27.), label, 12., 500, p.muted);
                } else if icon.is_empty() {
                    ui.c.center(area, label, 12., 500, p.ink);
                } else {
                    ui.c.icon(icon, left + 15., bottom + 13.5, 14., Some(p.ink));
                    ui.c.text(
                        r(left + 26., bottom, width - 27., 27.),
                        label,
                        12.,
                        500,
                        p.ink,
                    );
                }
                left += width + 8.;
            }
        } else {
            let excerpt;
            let display = if let Some(snippet) = self.snippets.get(&row.id) {
                snippet.as_str()
            } else if more {
                excerpt = format!("{preview}…");
                excerpt.as_str()
            } else {
                preview
            };
            let rect = r(x, b.y, width, line);
            if self.marks.active() {
                let compact = self
                    .marks
                    .fit_preview(&row.id, ui.c, display, width, text_size, mono);
                let display = compact.as_deref().unwrap_or(display);
                ui.c.matched_line(
                    rect,
                    display,
                    text_size,
                    400,
                    color,
                    Some(mono),
                    &self.marks.for_label(display),
                    p.action,
                );
            } else {
                ui.c.preview_line(rect, display, text_size, color, mono);
            }
        }
        if expandable && !has_collapse {
            let v = r(b.x + b.w - arrow, cy - 14., arrow, 28.);
            let hit = intersection(v, list);
            if active && hit.h > 8. {
                ui.hit(Action::Record(Button::Expand(i)), hit, 7.)
            }
            ui.chevron(v, opened, p.muted);
        }
    }
}
