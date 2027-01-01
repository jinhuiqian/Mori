//! Card layout, drawing and hit testing share one coordinate system.
use super::{
    draft::Day,
    draw::*,
    model::{Act, Card, Hit, Panel, Row},
    picture::{ImageKey, Paint, Pictures},
    reflow::Reflow,
};
use crate::graphics::{blend, r, Canvas, Palette, R};
use std::{collections::HashMap, time::Instant};

#[derive(Clone, Copy)]
pub struct Screen {
    pub w: f32,
    pub h: f32,
    pub scale: f32,
    pub motion: bool,
}

#[derive(Default)]
pub struct View {
    pub input: R,
    pub input_bg: u32,
    pub wanted: Vec<ImageKey>,
    pub anim: Animation,
    layout: Option<Layout>,
    follow: Option<(usize, f32)>,
    completed: HashMap<String, Tween>,
    reflow: Option<Reflow>,
    pub(super) confirmed: Option<String>,
    last_width: f32,
    last_scale: f32,
}
impl View {
    pub(super) fn begin_reflow(&mut self, p: &Panel, next: &Card, screen: Screen, now: Instant) {
        let old = self.layout.take();
        let prior = self.reflow.take();
        let confirmed = self.confirmed.take();
        if let Some(layout) = old {
            self.reflow = Reflow::begin(p, next, screen, layout, prior, confirmed.as_deref(), now);
        }
        // Hover indices refer to the old order. Do not light up a replacement row.
        self.anim.hot = Act::None;
        self.anim.prior = Act::None;
    }
    pub(super) fn visible_height(&self, target: f32, now: Instant) -> Option<f32> {
        self.reflow
            .as_ref()
            .filter(|v| !v.finished(now))
            .map(|v| v.height(target, now))
    }
    pub(super) fn has_departures(&self) -> bool {
        self.reflow.as_ref().is_some_and(|v| !v.leaving.is_empty())
    }
    pub(super) fn resizing(&self) -> bool {
        self.reflow.is_some()
    }
    pub fn hold_row(&mut self, p: &Panel, next: &Card) {
        self.follow = None;
        if !next.island || !p.card.island || p.y <= 0. {
            return;
        }
        let Some(layout) = self.layout.as_ref() else {
            return;
        };
        let at = layout.rows.partition_point(|r| r.y + r.height <= p.y);
        for (i, block) in layout.rows.iter().enumerate().skip(at).take(3) {
            let Some(row) = p.card.rows.get(i) else {
                break;
            };
            if let Some(j) = next.rows.iter().position(|v| v.key == row.key) {
                self.follow = Some((j, block.y - p.y));
                break;
            }
        }
    }
    pub fn changed(&mut self, card: &Card) {
        self.layout = None;
        if !card.island {
            self.completed
                .retain(|k, _| card.rows.iter().any(|r| &r.key == k));
            for row in &card.rows {
                self.completed
                    .entry(row.key.clone())
                    .or_insert_with(|| Tween::at(if row.done || row.skipped { 1. } else { 0. }));
            }
        }
    }
    pub fn paint(&mut self, c: &mut Canvas, p: &mut Panel, pics: &Pictures, screen: Screen) {
        self.paint_at(c, p, pics, screen, Instant::now())
    }
    pub(super) fn paint_at(
        &mut self,
        c: &mut Canvas,
        p: &mut Panel,
        pics: &Pictures,
        screen: Screen,
        now: Instant,
    ) {
        let Screen {
            w,
            h,
            scale: s,
            motion,
        } = screen;
        self.anim.begin(p.hot, now, motion);
        self.input = R::default();
        if p.viewer.is_some() {
            self.wanted
                .retain(|key| !key.1 && p.card.find_picture(&key.0).is_some());
        } else {
            self.wanted.clear();
        }
        p.hits.clear();
        p.scrollbar = R::default();
        if self.last_width != w || self.last_scale != s {
            self.reflow = None;
            self.layout = None;
            self.last_width = w;
            self.last_scale = s;
        }
        let layout = self
            .layout
            .get_or_insert_with(|| Layout::measure(c, &p.card, w, s));
        if let Some((index, offset)) = self.follow.take() {
            if let Some(row) = layout.rows.get(index) {
                p.y = (row.y - offset).max(0.);
            }
        }
        if let Some(change) = self.reflow.as_mut() {
            if !motion || change.finished(now) || !p.card.editor() || p.viewer.is_some() {
                self.reflow = None;
            } else {
                self.anim.playing = true;
            }
        }
        let mut d = PaintFrame {
            c,
            now,
            w,
            h,
            s,
            motion,
            pal: Palette::new(false),
            anim: &mut self.anim,
            hits: Vec::new(),
            pics,
            wanted: &mut self.wanted,
            done: &mut self.completed,
        };
        if p.card.island {
            d.c.start(SURFACE);
            background(d.c, r(0., 0., w, h));
            if p.viewer.is_some() {
                d.viewer(p);
            } else {
                (self.input, self.input_bg) = d.island(p, layout, self.reflow.as_mut());
            }
        } else {
            d.c.start(d.pal.bg);
            d.desktop(p, layout);
        }
        p.hits = std::mem::take(&mut d.hits);
        if p.key != Act::None && p.key != Act::Input {
            if let Some(hit) = p.hits.iter().find(|v| v.action == p.key) {
                let color = if p.card.island { MINT } else { d.pal.accent };
                d.c.rim(hit.bounds.inset(1.), 5., color, 0.9);
            }
        }
        if let Some((act, x, y)) = p.hint {
            let tip = act.tip(p.card.island);
            if !tip.is_empty() && p.hot == act && w > 48. && h > 30. {
                let width = (d.c.measure(tip, 12. * s, 400) + 20.).min(w - 12.);
                let b = r(
                    (x - width / 2.).clamp(4., w - width - 4.),
                    if y + 49. > h {
                        (y - 36.).max(2.)
                    } else {
                        y + 17.
                    },
                    width,
                    26. * s,
                );
                d.c.round(b, 7., if p.card.island { 0x35353d } else { d.pal.ink });
                d.c.center(b.inset(3.), tip, 12. * s, 400, 0xffffff);
            }
        }
        let _ = d.c.finish();
    }
}

struct PaintFrame<'a> {
    c: &'a mut Canvas,
    now: Instant,
    w: f32,
    h: f32,
    s: f32,
    motion: bool,
    pal: Palette,
    anim: &'a mut Animation,
    hits: Vec<Hit>,
    pics: &'a Pictures,
    wanted: &'a mut Vec<ImageKey>,
    done: &'a mut HashMap<String, Tween>,
}
impl PaintFrame<'_> {
    fn zone(&mut self, b: R, action: Act) {
        if b.w > 1. && b.h > 1. {
            self.hits.push(Hit { bounds: b, action })
        }
    }
    fn button(&mut self, b: R, icon: &str, size: f32, a: Act, col: u32, disabled: bool) {
        let (x, y) = b.mid();
        if !disabled {
            self.zone(b, a);
            let active = self.anim.alpha(a);
            if active > 0. {
                self.c.round_a(b, 7., col, 0.10 * active);
            }
        }
        self.c.material(
            icon,
            x,
            y,
            size,
            if disabled {
                blend(SURFACE, col, 0.35)
            } else {
                col
            },
        );
    }
    fn wheel(&mut self, x: f32, y: f32, size: f32, col: u32) {
        self.anim.playing |= self.motion;
        spinner(self.c, x, y, size, self.anim.phase, col);
    }
    fn checkbox(
        &mut self,
        center: (f32, f32),
        action: Act,
        island: bool,
        disabled: bool,
        progress: f32,
    ) {
        let (x, y) = center;
        let hover = if disabled {
            0.
        } else {
            self.anim.alpha(action)
        };
        let accent = if island { 0x3ee0a2 } else { self.pal.accent };
        let size = 18.;
        let b = r(x - size / 2., y - size / 2., size, size);
        let radius = if island { 5. } else { 5.5 };
        let base = if island { 0xffffff } else { self.pal.muted };
        let line = if disabled {
            0.14
        } else if island {
            0.34
        } else {
            0.72
        };
        if hover > 0. {
            self.c
                .round_a(r(x - 15., y - 15., 30., 30.), 15., accent, 0.078 * hover);
            self.c.round_a(b, radius, accent, 0.12 * hover);
        }
        if progress < 1. {
            outline(
                self.c,
                b,
                1.42,
                radius,
                base,
                line * (1. - hover) * (1. - progress),
            );
            if hover > 0. {
                outline(self.c, b, 1.55, radius, accent, hover);
            }
        }
        if progress > 0. {
            self.c.round_a(
                b,
                radius,
                accent,
                progress * if disabled { 0.32 } else { 0.85 },
            );
            if progress > 0.2 {
                self.c.icon("check", x, y, 15. * progress, Some(0xffffff))
            }
        }
    }
    fn scroll_bar(&mut self, p: &mut Panel, extent: f32) {
        if p.max_y < 1. || p.list.h < 24. {
            return;
        }
        let track = p.list.h - 10.;
        let h = (track * p.list.h / extent).max(18.).min(track);
        let top = p.list.y + 5. + (track - h) * p.y / p.max_y;
        let hovered = self.anim.alpha(Act::Scroll);
        let width = 3. + 1.5 * hovered;
        let visible = r(self.w - 5.5 - width * 0.5, top, width, h);
        p.scrollbar = visible;
        let alpha = if p.card.island {
            self.anim.thumb.value(
                if p.scrolling { 1. } else { 0. },
                self.now,
                if p.scrolling { 100. } else { 260. },
                self.motion,
                &mut self.anim.playing,
            ) * 0.17
                + 0.18
                + hovered * 0.23
        } else {
            0.22 + 0.27 * hovered
        };
        self.c.round_a(
            visible,
            3.,
            if p.card.island {
                0xffffff
            } else {
                self.pal.muted
            },
            alpha,
        );
        self.zone(r(self.w - 10., p.list.y, 10., p.list.h), Act::Scroll);
    }
    fn desktop(&mut self, p: &mut Panel, layout: &Layout) {
        let (w, h, s) = (self.w, self.h, self.s);
        let card = &p.card;
        let pal = self.pal;
        let date = Day::parse(&card.day).map(Day::desktop).unwrap_or_default();
        let title_height = 24. * s + if date.is_empty() { 0. } else { 3. + 18. * s };
        let head = (title_height + 32.).max(56.).min((h - 22.).max(1.));
        let cy = head / 2.;
        let mut right = w - 52.;
        if !card.loading && !card.locked && !card.unpaired && p.error().is_empty() {
            let done = card.total > 0 && card.completed == card.total;
            let count = format!("{}/{}", card.completed, card.total);
            let bar = card.total > 0 && w > 200. * s + 64.;
            let item_width = self.c.measure(&count, 12. * s, 600);
            let width = (18. + item_width + if bar { 30. } else { 0. }).min((w - 100.).max(1.));
            let height = 16. * s + 10.;
            right -= width;
            let b = r(right, cy - height / 2., width, height);
            let col = if done { 0x1b743d } else { pal.muted };
            self.c.round(
                b,
                height / 2.,
                if done {
                    blend(pal.bg, col, 0.12)
                } else {
                    pal.soft
                },
            );
            self.c.rim(
                b,
                height / 2.,
                if done { col } else { pal.line },
                if done { 0.32 } else { 1. },
            );
            if bar {
                let target = (card.completed as f32 / card.total as f32).clamp(0., 1.);
                let fraction = self.anim.progress.value(
                    target,
                    self.now,
                    220.,
                    self.motion,
                    &mut self.anim.playing,
                );
                let b = r(right + 9., cy - 2., 24., 4.);
                self.c.round(b, 2., pal.line);
                self.c.round(
                    r(b.x, b.y, b.w * fraction, 4.),
                    2.,
                    if done { col } else { pal.accent },
                );
            }
            let x = right + 9. + if bar { 30. } else { 0. };
            self.c.text(
                r(x, b.y, (b.x + b.w - x - 6.).max(0.), height),
                &count,
                12. * s,
                600,
                col,
            );
        }
        let title = r(16., cy - title_height / 2., (right - 18.).max(0.), 24. * s);
        self.c.text(title, "今日待办", 18. * s, 600, pal.ink);
        if !date.is_empty() {
            self.c.text(
                r(title.x, title.y + title.h + 3., title.w, 18. * s),
                &date,
                13. * s,
                400,
                pal.muted,
            );
        }
        self.zone(r(8., 7., right - 9., head - 14.), Act::Move);
        self.button(
            r(w - 48., cy - 20., 40., 40.),
            "close_rounded",
            18.,
            Act::Close,
            pal.muted,
            false,
        );
        self.c.rect(r(0., head, w, 1.), pal.line);
        let list = r(0., head + 1., w, (h - head - 1.).max(1.));
        p.list = list;
        self.c.clip(list);
        if card.locked
            || card.unpaired
            || !p.error().is_empty()
            || card.loading
            || card.rows.is_empty()
        {
            self.empty_desktop(p, list);
        } else {
            p.max_y = (layout.content - list.h).max(0.);
            p.y = p.y.clamp(0., p.max_y);
            for (i, row) in card.rows.iter().enumerate() {
                let block = &layout.rows[i];
                let top = list.y + block.y - p.y;
                if top + block.height < list.y {
                    continue;
                }
                if top > list.y + list.h {
                    break;
                }
                let x = block.left;
                let selected = row.done || row.skipped;
                let progress = self
                    .done
                    .entry(row.key.clone())
                    .or_insert_with(|| Tween::at(if selected { 1. } else { 0. }))
                    .value(
                        if selected { 1. } else { 0. },
                        self.now,
                        140.,
                        self.motion,
                        &mut self.anim.playing,
                    );
                let center = (x - 26., top + 24.);
                if row.toggle {
                    let a = Act::Toggle(i);
                    let disabled = p.pending.contains(&row.key);
                    if !disabled {
                        self.zone(intersect(r(x - 48., top, 44., 48.), list), a);
                    }
                    self.checkbox(center, a, false, disabled, progress);
                } else {
                    self.c.material(
                        if row.checks > 0 {
                            "checklist_rounded"
                        } else {
                            "notes_rounded"
                        },
                        center.0,
                        center.1,
                        18.,
                        pal.muted,
                    );
                }
                let block_area = r(x - 4., top, (w - x - 8.).max(1.), block.height);
                let hover = self.anim.alpha(Act::Open(i));
                if hover > 0. {
                    self.c.round_a(block_area, 8., pal.soft, 0.72 * hover);
                }
                self.zone(intersect(block_area, list), Act::Open(i));
                block.title.draw(
                    self.c,
                    x,
                    top + 12.,
                    blend(pal.ink, pal.muted, progress),
                    1. - progress * 0.2,
                );
                if !block.badge.is_empty() {
                    let chip_width =
                        (self.c.measure(&block.badge, 12. * s, 500) + 12.).min(block_area.w);
                    let chip = r(x, top + 16. + block.title.height, chip_width, 16. * s + 4.);
                    self.c.round_a(chip, 6., pal.soft, 1. - progress * 0.20);
                    self.c.text(
                        r(x + 6., chip.y, chip.w - 10., chip.h),
                        &block.badge,
                        12. * s,
                        500,
                        pal.muted,
                    );
                }
            }
            self.scroll_bar(p, layout.content);
        }
        self.c.pop();
        self.c.rim(r(0., 0., w, h), 18., pal.line, 1.);
    }
    fn empty_desktop(&mut self, p: &mut Panel, list: R) {
        let card = &p.card;
        let (x, y) = list.mid();
        let s = self.s;
        let pal = self.pal;
        if !card.locked && !card.unpaired && p.error().is_empty() && card.loading {
            self.wheel(x, y, 22., pal.accent);
            return;
        }
        let (text, glyph, action) = if card.locked {
            ("解锁后查看今天待办", "lock_outline_rounded", Act::None)
        } else if card.unpaired {
            ("连接设备后显示今天待办", "task_alt_rounded", Act::OpenAll)
        } else if !p.error().is_empty() {
            (p.error(), "cloud_off_rounded", Act::Refresh)
        } else {
            ("今天没有安排", "task_alt_rounded", Act::OpenAll)
        };
        let label = Words::make(
            self.c,
            text,
            self.w - 40.,
            14.5 * s,
            19. * s,
            3,
            500,
            false,
            true,
        );
        let extra = if action != Act::None {
            12. + (18. * s + 14.).max(40.)
        } else {
            0.
        };
        let total = 48. + label.height + extra;
        p.max_y = (total + 40. - list.h).max(0.);
        p.y = p.y.clamp(0., p.max_y);
        let top = if p.max_y > 0. {
            list.y + 20. - p.y
        } else {
            y - total / 2.
        };
        let col = if matches!(action, Act::Refresh | Act::None) {
            pal.muted
        } else {
            0x1b743d
        };
        let size = r(x - 19., top, 38., 38.);
        self.c.round_a(size, 19., col, 0.10);
        self.c.rim(size, 19., col, 0.22);
        self.c.material(glyph, x, top + 19., 19., col);
        label.draw(self.c, 20., top + 48., pal.muted, 1.);
        if extra > 0. {
            let message = if action == Act::Refresh {
                "重试"
            } else {
                "打开待办"
            };
            let width = (self.c.measure(message, 14. * s, 500) + 30.).max(78.);
            let b = r(x - width / 2., top + 60. + label.height, width, extra - 12.);
            self.c.round(
                b,
                10.,
                blend(pal.soft, pal.selected, self.anim.alpha(action)),
            );
            self.c.rim(b, 10., pal.line, 1.);
            self.c.center(b, message, 14. * s, 500, pal.ink);
            self.zone(intersect(b, list), action);
        }
    }
}

impl PaintFrame<'_> {
    #[allow(clippy::too_many_arguments)]
    fn island_row(
        &mut self,
        p: &Panel,
        row: &Row,
        block: &RowLayout,
        i: usize,
        y: f32,
        list: R,
        progress: f32,
        opacity: f32,
    ) {
        let (w, s) = (self.w, self.s);
        let faded = self
            .c
            .begin_fade(r(0., y - 1., w, block.height + 2.), opacity);
        let b = r(13., y + 1., w - 26., block.height - 2.);
        let center = y + block.height / 2.;
        let hovered = self
            .anim
            .alpha(Act::Open(i))
            .max(self.anim.alpha(Act::Toggle(i)))
            .max(self.anim.alpha(Act::Photo(i, 0)))
            .max(self.anim.alpha(Act::Photo(i, 1)));
        if hovered > 0. {
            self.c.round_a(b, 9., 0xffffff, hovered * 0.058);
            outline(self.c, b, 0.7, 9., 0xffffff, hovered * 0.085);
        }
        if block.paired {
            let split = 51.7 + block.picture + 3.5;
            self.zone(
                intersect(r(b.x, b.y, split - b.x, b.h), list),
                Act::Photo(i, 0),
            );
            self.zone(
                intersect(r(split, b.y, b.x + b.w - split, b.h), list),
                Act::Photo(i, 1),
            );
        } else {
            self.zone(
                intersect(b, list),
                if row.picture_only() {
                    Act::Photo(i, 0)
                } else {
                    Act::Open(i)
                },
            );
        }
        if row.toggle {
            let disabled = i != usize::MAX && (p.changing || p.pending.contains(&row.key));
            self.checkbox((32.7, center), Act::Toggle(i), true, disabled, progress);
            let hit_height = b.h.min(38.);
            self.zone(
                intersect(r(16.7, center - hit_height / 2., 32., hit_height), list),
                if disabled { Act::None } else { Act::Toggle(i) },
            );
        } else {
            self.c
                .material("checklist_rounded", 32.7, center, 16., MUTED)
        }
        let previews = if block.paired { 2 } else { 1 };
        for (photo_index, photo) in row.pictures.iter().take(previews).enumerate() {
            let key = ImageKey(photo.clone(), false);
            let image = r(
                51.7 + photo_index as f32 * (block.picture + 7.),
                center - block.image_height / 2.,
                block.picture,
                block.image_height,
            );
            let result = self.pics.paint(self.c, &key, image, None);
            self.wanted.push(key);
            if result != Paint::Shown {
                self.c.round(image, 6., 0x111218);
                let (x, y) = image.mid();
                self.c.material("image_outlined", x, y, 17., 0xa0a0a7);
                if result == Paint::Failed {
                    self.c
                        .material("close_rounded", x + 8., y + 7., 10., 0xdddddd)
                }
            }
            if photo_index + 1 == previews && row.pictures.len() > previews {
                let count = if block.paired {
                    format!("+{}", row.pictures.len() - previews)
                } else {
                    row.pictures.len().to_string()
                };
                let size = self.c.measure(&count, 11. * s, 400) + 8.;
                let badge = r(
                    image.x + image.w - size - 2.,
                    image.y + image.h - 4. - 14.3 * s,
                    size,
                    14.3 * s + 2.,
                );
                self.c.round_a(badge, 4., 0, 0.74);
                self.c.center(badge, &count, 11. * s, 400, 0xffffff);
            }
            if !row.picture_only() {
                self.zone(intersect(image, list), Act::Photo(i, photo_index));
            }
        }
        let body = block.title.height
            + if block.notes.height > 0. {
                5. + block.notes.height
            } else {
                0.
            };
        let top = center - body / 2.;
        block.title.draw(self.c, block.left, top, INK, 1.);
        block
            .notes
            .paint(self.c, block.left, top + block.title.height + 5., s);
        block.facts.paint(
            self.c,
            w - 21.7 - block.facts.width,
            center - block.facts.height / 2.,
            s,
        );
        if faded {
            self.c.end_popup();
        }
    }
    fn island(
        &mut self,
        p: &mut Panel,
        layout: &Layout,
        mut flow: Option<&mut Reflow>,
    ) -> (R, u32) {
        let (w, h, s) = (self.w, self.h, self.s);
        let card = &p.card;
        let blank = card.rows.is_empty() || !p.error().is_empty() || card.unpaired || card.locked;
        let content = if !blank {
            layout.content.min(335.)
        } else if !p.error().is_empty() {
            12. + (32. * s).max(32.)
        } else {
            32. + (16.25 * s).max(18.)
        };
        let editor = if card.editor() {
            25. + (17.55 * s + 8.).max(28.)
        } else {
            0.
        };
        let header = (25. * s + 12.).ceil().clamp(44., 64.);
        let height = header + content + editor;
        p.preferred = if card.loading && p.error().is_empty() {
            0
        } else {
            height.ceil() as i32
        };
        self.heading(p, header);
        self.c
            .round_a(r(16., header - 1., w - 32., 1.), 0.5, 0xffffff, 0.075);
        let actual = (h - header - editor).max(1.);
        let list = r(
            0.,
            header,
            w,
            if flow.is_some() {
                actual
            } else {
                content.min(actual)
            },
        );
        p.list = list;
        self.c.clip(list);
        p.max_y = if blank {
            0.
        } else {
            (layout.content - list.h).max(0.)
        };
        p.y = p.y.clamp(0., p.max_y);
        if let Some(change) = flow.as_mut() {
            change.anchor_scroll(p.y);
            for ghost in &change.leaving {
                let (progress, alpha) = ghost.ink(self.now);
                if alpha <= 0. {
                    continue;
                }
                let y = list.y + ghost.start.top;
                let old_hits = self.hits.len();
                let old_wanted = self.wanted.len();
                self.island_row(
                    p,
                    &ghost.row,
                    &ghost.layout,
                    usize::MAX,
                    y,
                    list,
                    progress,
                    alpha,
                );
                self.hits.truncate(old_hits);
                self.wanted.truncate(old_wanted);
            }
        }
        if blank {
            let opacity = flow.as_ref().map_or(1., |v| v.entry(self.now));
            let faded = self.c.begin_fade(list, opacity);
            self.status(p, list);
            if faded {
                self.c.end_popup();
            }
        } else {
            for (i, block) in layout.rows.iter().enumerate() {
                let row = &p.card.rows[i];
                let offset = flow
                    .as_ref()
                    .map(|v| v.position(&row.key, block.y, p.y, self.now));
                let y = list.y + offset.map_or(block.y - p.y, |v| v.top);
                if y + block.height <= list.y {
                    continue;
                }
                // Don't expose a heading or a live checkbox sliver when
                // there isn't room for even the first readable line.
                let reveal = (block.height * 0.5 + 9. * s).min(30. * s).min(list.h * 0.5);
                if y + reveal > list.y + list.h {
                    break;
                }
                if let Some((label_top, text)) = &block.section {
                    let label_y = y + label_top - block.y;
                    if label_y > list.y + list.h {
                        break;
                    }
                    self.c.text(
                        r(22., label_y + 9., w - 44., (11.5 * s * 1.3).round()),
                        text,
                        11.5 * s,
                        600,
                        if row.overdue { AMBER } else { MINT },
                    );
                }
                let alpha = offset.map_or(1., |v| v.opacity);
                if alpha <= 0. {
                    continue;
                }
                let progress = if p.pending.contains(&row.key) {
                    0.18
                } else {
                    0.
                };
                let old_hits = self.hits.len();
                self.island_row(p, row, block, i, y, list, progress, alpha);
                if alpha < 0.55 {
                    self.hits.truncate(old_hits);
                }
            }
            if p.card.more {
                let button = r(w / 2. - 51., list.y + layout.more_at - p.y, 102., 32.);
                self.c.center(
                    button,
                    "加载更多",
                    13. * s,
                    500,
                    if p.changing { MUTED } else { 0xd4d4d8 },
                );
                if !p.changing {
                    self.c
                        .round_a(button, 7., 0xffffff, self.anim.alpha(Act::More) * 0.07);
                    self.zone(intersect(button, list), Act::More);
                }
            }
            self.scroll_bar(p, layout.content);
        }
        self.c.pop();
        if editor <= 0. {
            return (R::default(), 0);
        }
        let entry = r(16., list.y + list.h + 6., w - 32., editor - 12.);
        let focus = self.anim.focus.value(
            if p.focus { 1. } else { 0. },
            self.now,
            140.,
            self.motion,
            &mut self.anim.playing,
        );
        let fill = blend(0x1c1d23, 0x182321, focus);
        self.c.round(entry, 10., fill);
        self.c.rim(
            entry,
            10.,
            blend(0x34353d, blend(SURFACE, MINT, 0.58), focus),
            1.,
        );
        let mid = entry.y + entry.h / 2.;
        self.c.material(
            "add_rounded",
            entry.x + 19.5,
            mid,
            17.,
            blend(MUTED, MINT, focus),
        );
        self.zone(entry, Act::Input);
        let input = r(
            entry.x + 35.,
            entry.y + 6.,
            (entry.w - 74.).max(4.),
            entry.h - 12.,
        );
        if p.text.is_empty() && !p.composing {
            self.c.text(input, "添加待办", 13.5 * s, 400, MUTED);
        }
        let submit = r(entry.x + entry.w - 34., mid - 14., 28., 28.);
        let (sx, sy) = submit.mid();
        if p.creating {
            self.wheel(sx, sy, 15., MINT)
        } else if p.draft.is_some() && !p.composing {
            self.c.round(
                submit,
                14.,
                blend(MINT, 0xffffff, self.anim.alpha(Act::Submit) * 0.22),
            );
            self.c
                .material("arrow_upward_rounded", sx, sy, 17., 0x0a1411);
            self.zone(submit, Act::Submit);
        }
        (input, fill)
    }
    fn heading(&mut self, p: &mut Panel, header: f32) {
        let mid = header * 0.5 + 1.;
        let (w, s) = (self.w, self.s);
        self.button(
            r(w - 74., mid - 16., 32., 32.),
            "arrow_outward_rounded",
            17.,
            Act::All,
            MUTED,
            false,
        );
        self.button(
            r(w - 40., mid - 16., 32., 32.),
            "close_rounded",
            16.,
            Act::Close,
            MUTED,
            false,
        );
        let area = r(16., 4., (w - 98.).max(1.), header - 6.);
        p.max_summary_x = 0.;
        if !p.feedback.is_empty() {
            self.c.text(
                area,
                &p.feedback,
                12. * s,
                500,
                if p.warning { AMBER } else { MINT },
            );
            return;
        }
        if let Some(d) = p.draft.as_ref().filter(|d| d.meta()) {
            self.c.clip(area);
            self.zone(area, Act::Summary);
            let mut x = area.x - p.summary_x;
            if !d.badge.is_empty() {
                let width = self.c.measure(&d.badge, 12. * s, 500);
                let b = r(x, area.y, width + 17., area.h);
                self.c.text(
                    r(x, area.y, width + 1., area.h),
                    &d.badge,
                    12. * s,
                    500,
                    MINT,
                );
                self.c
                    .material("close_rounded", x + width + 10.5, mid, 13., MINT);
                self.c
                    .round_a(b, 5., MINT, self.anim.alpha(Act::Dismiss) * 0.08);
                self.zone(intersect(b, area), Act::Dismiss);
                x += width + 25.;
            }
            for tag in &d.labels {
                let name = format!("#{tag}");
                let width = self.c.measure(&name, 12. * s, 400);
                self.c
                    .text(r(x, area.y, width + 1., area.h), &name, 12. * s, 400, SUB);
                x += width + 8.;
            }
            if !d.person.is_empty() {
                self.c
                    .material("person_outline_rounded", x + 6.5, mid, 13., MUTED);
                x += 21.;
                let width = self.c.measure(&d.person, 12. * s, 400);
                self.c.text(
                    r(x, area.y, width + 1., area.h),
                    &d.person,
                    12. * s,
                    400,
                    SUB,
                );
                x += width;
            }
            p.max_summary_x = (x + p.summary_x - area.x - area.w).max(0.);
            self.c.pop();
        } else {
            self.c.icon("command:todo", 26., mid, 20., None);
            let width = self.c.measure("待办", 15. * s, 600);
            self.c.text(
                r(43., area.y, width + 1., area.h),
                "待办",
                15. * s,
                600,
                INK,
            );
            let x = 51. + width;
            self.c.text(
                r(x, area.y, w - 79. - x, area.h),
                &p.card.summary(),
                12.5 * s,
                400,
                MUTED,
            );
        }
    }
    fn status(&mut self, p: &Panel, b: R) {
        let (x, y) = b.mid();
        let s = self.s;
        if !p.error().is_empty() {
            let error = Words::make(
                self.c,
                p.error(),
                self.w - 102.,
                12. * s,
                16. * s,
                2,
                400,
                false,
                false,
            );
            error.draw(self.c, 15., y - error.height / 2., AMBER, 1.);
            let button = r(self.w - 82., y - 16., 72., 32.);
            self.c
                .round_a(button, 7., 0xffffff, self.anim.alpha(Act::Refresh) * 0.08);
            self.c.center(button, "重试", 13. * s, 500, 0xd4d4d8);
            self.zone(intersect(button, b), Act::Refresh);
            return;
        }
        let total = p.card.done_today;
        let (text, icon) = if p.card.locked {
            ("解锁后查看今天待办".to_owned(), "lock_outline_rounded")
        } else if p.card.unpaired {
            ("连接设备后显示今天待办".into(), "event_available_outlined")
        } else if p.card.loading {
            ("正在读取待办…".into(), "")
        } else if total > 0 {
            (
                format!("今天已完成 {total} 项"),
                "check_circle_outline_rounded",
            )
        } else {
            ("今天没有待办".into(), "event_available_outlined")
        };
        let width = self
            .c
            .measure(&text, 12.5 * s, 400)
            .min((b.w - 38.).max(0.));
        let left = x - (width + 26.) / 2.;
        if icon.is_empty() {
            self.wheel(left + 9., y, 14., MINT)
        } else {
            self.c.material(icon, left + 9., y, 18., MINT);
        }
        self.c.text(
            r(left + 26., b.y, width + 2., b.h),
            &text,
            12.5 * s,
            400,
            SUB,
        );
    }
    fn viewer(&mut self, p: &mut Panel) {
        let (w, h, s) = (self.w, self.h, self.s);
        let Some(v) = &mut p.viewer else { return };
        let Some((row, k)) = p.card.find_picture(&v.image) else {
            return;
        };
        let entry = &p.card.rows[row];
        let n = entry.pictures.len();
        p.preferred = v.height.ceil() as i32;
        let area = r(10., 38., w - 20., (h - 50.).max(1.));
        self.c.round(area, 10., 0x0b0c0f);
        let key = ImageKey(v.image.clone(), true);
        self.wanted.push(key.clone());
        let quality = self.pics.paint(self.c, &key, area, Some(v));
        let (x, y) = area.mid();
        self.button(
            r(10., 6., 28., 28.),
            "arrow_back_rounded",
            18.,
            Act::Back,
            MUTED,
            false,
        );
        self.button(
            r(w - 38., 6., 28., 28.),
            "arrow_outward_rounded",
            17.,
            Act::Open(row),
            MUTED,
            false,
        );
        let mut right = w - 42.;
        if n > 1 {
            let count = format!("{}/{n}", k + 1);
            let width = self.c.measure(&count, 12. * s, 400) + 4.;
            self.button(
                r(right - 28., 6., 28., 28.),
                "chevron_right_rounded",
                22.,
                Act::Next,
                MUTED,
                k + 1 >= n,
            );
            right -= 28. + width;
            self.c
                .center(r(right, 6., width, 28.), &count, 12. * s, 400, MUTED);
            right -= 28.;
            let prev = r(right, 6., 28., 28.);
            self.c.icon(
                "left",
                right + 14.,
                20.,
                22.,
                Some(if k == 0 { 0x51545d } else { MUTED }),
            );
            if k > 0 {
                self.zone(prev, Act::Previous);
                self.c
                    .round_a(prev, 7., 0xffffff, self.anim.alpha(Act::Previous) * 0.08);
            }
        }
        if let Paint::Preview { retry } = &quality {
            let title = if *retry {
                "重试原图"
            } else {
                "正在加载原图"
            };
            let face = (12. * s).min(15.);
            let width = self.c.measure(title, face, 500).ceil() + 16.;
            right -= width;
            let badge = r(right, 5., width, 30.);
            if *retry {
                self.c.round_a(
                    badge,
                    8.,
                    MINT,
                    0.09 + self.anim.alpha(Act::RetryPicture) * 0.08,
                );
                self.zone(badge, Act::RetryPicture);
            }
            self.c
                .center(badge, title, face, 500, if *retry { MINT } else { MUTED });
            right -= 3.;
        }
        self.c.text(
            r(40., 6., (right - 43.).max(1.), 28.),
            &v.image.title(&entry.text),
            14. * s,
            600,
            INK,
        );
        match quality {
            Paint::Pending => self.wheel(x, y, 18., MINT),
            Paint::Shown | Paint::Preview { .. } => {
                self.zone(area, Act::Picture);
                // The hit target stays in the gutter, outside the picture pan area.
                if let Some((top, height)) = v.reading_position() {
                    let hot = self.anim.alpha(Act::Scroll);
                    let width = 3. + hot * 1.5;
                    let thumb = r(w - 5. - width / 2., top, width, height);
                    p.scrollbar = thumb;
                    self.c
                        .round_a(thumb, width / 2., 0xffffff, 0.32 + hot * 0.34);
                    self.zone(r(w - 10., area.y, 10., area.h), Act::Scroll);
                }
            }
            Paint::Failed => {
                self.c.center(
                    r(16., y - 32., w - 32., 26.),
                    "图片暂不可用",
                    13. * s,
                    400,
                    SUB,
                );
                let button = r(x - 42., y - 3., 84., 32.);
                self.c.round_a(
                    button,
                    7.,
                    0xffffff,
                    self.anim.alpha(Act::RetryPicture) * 0.08,
                );
                self.c.center(button, "重试", 13. * s, 500, INK);
                self.zone(button, Act::RetryPicture);
            }
        }
    }
}
