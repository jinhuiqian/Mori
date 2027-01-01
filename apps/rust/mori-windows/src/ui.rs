use crate::{
    data::{environment_entry, Environment, Placement},
    graphics::{blend, r, Canvas, Palette, R},
    model::{Model, Scope},
};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

mod environment;
#[cfg(test)]
mod parity;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Act {
    #[default]
    None,
    Focus,
    Clear,
    Complete(usize),
    Home,
    Back,
    Edit,
    Hidden,
    RevealAll,
    ClearRecent,
    Retry,
    Open(usize),
    Pin(usize),
    Hide(usize),
    Unhide(usize),
    Page(usize, i32),
    Send(usize),
    Copy(usize),
    Paste(usize),
    Reveal(usize),
    SaveFavorite(usize),
    Locate(usize),
    Refresh,
    More,
    Envs,
    Expand(usize),
    Tab(usize, usize),
    PickTabs(usize, bool),
    Extra(usize),
    EnvEdit(usize),
    EnvMore(usize),
    EnvReplace(usize),
    EnvShortcut(usize),
    EnvConfirm(usize),
    EnvCancel,
    EnvDelete(usize),
    EnvRun(usize),
    EnvToggle(usize),
    EnvSave,
    Record,
    Lang(usize),
    Translate,
    CloseOverlay,
    MenuItem(usize),
}
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Main,
    Translate,
    Environments,
    Editing,
}
#[derive(Clone, Debug)]
pub struct Hit {
    pub b: R,
    pub a: Act,
    pub tip: String,
}
pub struct Menu {
    pub x: f32,
    pub y: f32,
    pub target: Option<usize>,
    pub item: Option<usize>,
    pub rows: Vec<(&'static str, String, Act)>,
    pub start: Instant,
    pub hot: Option<usize>,
}
#[derive(Clone, Copy)]
struct TileMotion {
    index: usize,
    start: Instant,
    from: f32,
    to: f32,
}
impl TileMotion {
    fn progress(self, now: Instant) -> f32 {
        now.saturating_duration_since(self.start).as_secs_f32() / 0.14
    }
    fn value(self, now: Instant) -> f32 {
        self.from + (self.to - self.from) * bezier(self.progress(now), true)
    }
}

#[derive(Default)]
pub struct Tween {
    icons: Vec<TileMotion>,
    pub previous: Option<usize>,
    pub target: Option<usize>,
    pub since: Option<Instant>,
    pub initial_column: f32,
}
pub fn bezier(t: f32, spring: bool) -> f32 {
    if t <= 0. {
        return 0.;
    }
    if t >= 1. {
        return 1.;
    }
    let (a, b, c, d) = if spring {
        (0.34, 1.28, 0.64, 1.)
    } else {
        (0.22, 1., 0.36, 1.)
    };
    let eval = |x: f32, y: f32, v: f32| {
        3. * x * v * (1. - v) * (1. - v) + 3. * y * v * v * (1. - v) + v * v * v
    };
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..13 {
        let mid = (lo + hi) / 2.;
        if eval(a, c, mid) < t {
            lo = mid
        } else {
            hi = mid
        }
    }
    eval(b, d, (lo + hi) / 2.)
}
const LANGS: [&str; 5] = ["自动", "英文", "中文", "日文", "韩文"];
pub(crate) const LANGUAGE_CODES: [&str; 5] = ["auto", "en", "zh-CN", "ja", "ko"];
pub(crate) const TRANSLATE_LIMIT: usize = 5000;
/// Clip the active track to the same viewport as its content. Keep the
/// fractional grab point when async results change the list height.
#[derive(Clone, Copy)]
struct Track {
    area: R,
    thumb: R,
    hidden: bool,
}
#[derive(Default)]
pub struct Scrollbar {
    track: Option<Track>,
    grip: Option<(Page, bool, f32)>,
    hover: bool,
}
impl Scrollbar {
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    pub fn held(&self) -> bool {
        self.grip.is_some()
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.track
            .is_some_and(|t| t.thumb.inset(-3.).contains(x, y))
    }
    pub fn hover(&mut self, x: f32, y: f32) -> bool {
        let was = self.hover;
        self.hover = self.contains(x, y);
        was != self.hover
    }
    pub fn leave(&mut self) {
        self.hover = false;
    }
    pub fn release(&mut self) {
        self.grip = None;
    }
}

pub struct View {
    pub model: Model,
    pub palette: Palette,
    pub w: f32,
    pub h: f32,
    pub text_scale: f32,
    pub page: Page,
    pub input: R,
    pub hits: Vec<Hit>,
    pub hovered: Act,
    pub menu: Option<Menu>,
    pub hidden: bool,
    pub hidden_since: Option<Instant>,
    pub scroll: f32,
    pub hidden_scroll: f32,
    pub max_scroll: f32,
    pub env_return_offset: f32,
    pub bar: Scrollbar,
    pub offset_max: f32,
    pub drag: Option<(usize, f32, f32)>,
    pub tween: Tween,
    // The grid alone interpolates into editing. The native input and the
    // window rectangle stay fixed, including during a quick reversal.
    edit_motion: Option<(Instant, f32, bool)>,
    pub reduce_motion: bool,
    pub status: String,
    pub retry: bool,
    pub until: Option<Instant>,
    pub tip: Option<(String, f32, f32)>,
    pub can_paste: String,
    pub language: usize,
    pub translation: String,
    pub edit_name: String,
    pub environments: Vec<Environment>,
    pub confirm: Option<usize>,
    pub env_apps: Vec<(Placement, bool)>,
    pub workspace: crate::data::Workspace,
    pub loading: bool,
    pub file_status: String,
    pub url_boxes: HashMap<usize, R>,
    pub url_index: Option<usize>,
    pub pending_files: bool,
    pub searching_after: Option<Instant>,
    pub composing: bool,
    pub extra: HashMap<usize, String>,
    modified: HashMap<usize, String>,
    matches: crate::graphics::matches::Marks,
    marked: Option<(u64, Scope)>,
    result_focus: Option<usize>,
    result_since: Option<Instant>,
}
impl View {
    pub fn new(model: Model, envs: Vec<Environment>, dark: bool) -> Self {
        Self {
            model,
            palette: Palette::new(dark),
            w: 840.,
            h: 446.,
            text_scale: 1.,
            page: Page::Main,
            input: R::default(),
            hits: vec![],
            hovered: Act::None,
            menu: None,
            hidden: false,
            hidden_since: None,
            scroll: 0.,
            hidden_scroll: 0.,
            max_scroll: 0.,
            env_return_offset: 0.,
            bar: Default::default(),
            offset_max: 0.,
            drag: None,
            tween: Tween::default(),
            edit_motion: None,
            reduce_motion: false,
            status: String::new(),
            retry: false,
            until: None,
            tip: None,
            can_paste: String::new(),
            language: 0,
            translation: String::new(),
            edit_name: String::new(),
            environments: envs,
            confirm: None,
            env_apps: vec![],
            workspace: Default::default(),
            loading: false,
            file_status: String::new(),
            url_boxes: HashMap::new(),
            url_index: None,
            pending_files: false,
            searching_after: None,
            composing: false,
            extra: HashMap::new(),
            modified: HashMap::new(),
            matches: Default::default(),
            marked: None,
            result_focus: None,
            result_since: None,
        }
    }
    pub fn size(&mut self, w: f32, h: f32) {
        self.w = w;
        self.h = h;
        self.model.resize(
            ((w - 24.) / (self.text_scale * 70. + 11.).max(76.))
                .floor()
                .clamp(1., 9.) as usize,
        );
    }
    pub fn tile(&self) -> f32 {
        ((self.w - 24.) / self.model.columns as f32 - 8.)
            .min(((self.h - 64.) / 3. - 34.).clamp(74., 94.))
            .max(1.)
    }
    pub fn row_height(&self) -> f32 {
        54f32.max(14. + self.text_scale * 31.)
    }
    pub fn cell(&self) -> f32 {
        (self.w - 24.) / self.model.columns as f32 - 8.
    }
    pub fn reset(&mut self) {
        self.page = Page::Main;
        self.bar.reset();
        self.env_return_offset = 0.;
        self.hidden = false;
        self.hidden_since = None;
        self.menu = None;
        self.confirm = None;
        self.env_apps.clear();
        self.edit_name.clear();
        self.language = 0;
        self.tip = None;
        self.status.clear();
        self.until = None;
        self.tween = Tween::default();
        self.edit_motion = None;
        self.scroll = 0.;
        self.drag = None;
        self.hovered = Act::None;
        self.composing = false;
        self.loading = false;
        self.pending_files = false;
        self.searching_after = None;
        self.file_status.clear();
        self.url_boxes.clear();
        self.url_index = None;
        self.translation.clear();
        self.extra.clear();
        self.modified.clear();
        self.marked = None;
        self.matches.reset(&[]);
        self.model.reset();
    }
    pub fn notice(&mut self, s: impl Into<String>) {
        self.status = s.into();
        self.until = Some(Instant::now() + Duration::from_millis(2200));
    }
    pub fn hit(&self, x: f32, y: f32) -> Act {
        if self.menu.is_none() && self.bar.contains(x, y) {
            return Act::None;
        }
        let hit = self
            .hits
            .iter()
            .rev()
            .find(|h| h.b.contains(x, y))
            .map(|h| h.a)
            .unwrap_or_default();
        if let Some(menu) = &self.menu {
            // A reply can invalidate the hit map before WM_PAINT. Until
            // then never dispatch a click into the page below the popup.
            if !matches!(hit, Act::CloseOverlay | Act::None | Act::MenuItem(_)) {
                return Act::None;
            }
            if hit == Act::CloseOverlay && self.page == Page::Environments {
                if let Act::EnvMore(i) = self.below_popup(x, y) {
                    if menu
                        .rows
                        .iter()
                        .any(|v| matches!(v.2,Act::EnvShortcut(old) if i!=old))
                    {
                        return Act::EnvMore(i);
                    }
                }
            }
        }
        hit
    }
    // Only used for retargeting an already-open menu. All ordinary actions
    // still stop at the full-size modal zone.
    pub fn below_popup(&self, x: f32, y: f32) -> Act {
        let Some(cut) = self.hits.iter().rposition(|z| z.a == Act::CloseOverlay) else {
            return Act::None;
        };
        self.hits[..cut]
            .iter()
            .rev()
            .find(|z| z.b.contains(x, y))
            .map(|z| z.a)
            .unwrap_or_default()
    }
    fn zone(&mut self, b: R, a: Act, tip: impl Into<String>) {
        self.hits.push(Hit {
            b,
            a,
            tip: tip.into(),
        })
    }
    // Dynamic rows add a trailing button only when selected. A rendered
    // offset is therefore not a safe identity for keyboard activation.
    pub fn tab_target(&self, current: Option<Act>, back: bool) -> Option<Act> {
        let mut order = Vec::with_capacity(self.hits.len());
        for h in &self.hits {
            if self.menu.is_some() && !matches!(h.a, Act::MenuItem(_)) {
                continue;
            }
            if !matches!(h.a, Act::None | Act::CloseOverlay) && order.last() != Some(&h.a) {
                order.push(h.a);
            }
        }
        if order.is_empty() {
            return None;
        }
        let old = current.and_then(|a| order.iter().position(|x| *x == a));
        let n = order.len();
        let next = if back {
            (old.unwrap_or(0) + n - 1) % n
        } else {
            old.map_or(0, |i| (i + 1) % n)
        };
        Some(order[next])
    }
    pub fn tip_at(&self, x: f32, y: f32) -> Option<&str> {
        self.hits
            .iter()
            .rev()
            .find(|h| h.b.contains(x, y))
            .and_then(|v| (!v.tip.is_empty()).then_some(v.tip.as_str()))
    }
    fn tile_target(&self, i: usize) -> f32 {
        if self.model.editing && self.model.cell(i).is_some_and(|(g, _)| g != 0) {
            0.92
        } else if self.model.active == Some(i) {
            1.07
        } else {
            1.
        }
    }
    fn tile_scale(&self, i: usize, now: Instant) -> f32 {
        if !self.reduce_motion {
            if let Some(m) = self.tween.icons.iter().find(|m| m.index == i) {
                return m.value(now);
            }
        }
        self.tile_target(i)
    }
    // Keep an independent spring on each moving icon. On a fast diagonal
    // sweep, the third tile must not finish the first tile's animation.
    fn retarget(&mut self, i: usize, to: f32, now: Instant) {
        if self.reduce_motion || (self.tile_target(i) - to).abs() < 0.0001 {
            return;
        }
        let from = self.tile_scale(i, now);
        self.tween
            .icons
            .retain(|m| m.index != i && m.progress(now) < 1.);
        if (from - to).abs() > 0.0001 {
            self.tween.icons.push(TileMotion {
                index: i,
                start: now,
                from,
                to,
            });
        }
    }
    pub fn choose(&mut self, index: usize, now: Instant) {
        let old = self.model.active;
        if old == Some(index) {
            self.model.target(index);
            return;
        }
        let from = old.and_then(|n| self.model.cell(n));
        let to = self.model.cell(index);
        let mut col = from.map_or(0., |a| a.1 as f32);
        if let Some(start) = self.tween.since {
            if let (Some((g, _)), Some((g0, _))) =
                (from, self.tween.previous.and_then(|n| self.model.cell(n)))
            {
                if g == g0 {
                    let q = bezier(
                        now.saturating_duration_since(start).as_secs_f32() / 0.14,
                        false,
                    );
                    col = self.tween.initial_column + (col - self.tween.initial_column) * q;
                }
            }
        }
        let grid = !self.model.searching() && !self.reduce_motion && to.is_some();
        if grid {
            if let (Some(i), Some((g, _))) = (old, from) {
                if !self.model.editing || g == 0 {
                    self.retarget(i, 1., now);
                }
            }
            if !self.model.editing || to.is_some_and(|(g, _)| g == 0) {
                self.retarget(index, 1.07, now);
            }
        }
        self.tween = Tween {
            icons: std::mem::take(&mut self.tween.icons),
            previous: old,
            target: Some(index),
            initial_column: col,
            since: grid.then_some(now),
        };
        self.model.target(index);
    }
    pub fn hovering(&mut self, a: Act, now: Instant) {
        self.hovered = a;
        self.tip = None;
        match a {
            Act::Open(i) | Act::Copy(i) | Act::Paste(i) if !self.hidden && self.menu.is_none() => {
                self.choose(i, now)
            }
            Act::MenuItem(n) => {
                if let Some(m) = self.menu.as_mut() {
                    m.hot = Some(n)
                }
            }
            _ => {
                if let Some(m) = self.menu.as_mut() {
                    m.hot = None
                }
            }
        }
    }
    fn edit_progress(&self, now: Instant) -> f32 {
        let end = if self.model.editing { 1. } else { 0. };
        if self.reduce_motion {
            return end;
        }
        let Some((start, from, on)) = self
            .edit_motion
            .filter(|(_, _, target)| *target == self.model.editing)
        else {
            return end;
        };
        let progress = bezier(
            now.saturating_duration_since(start).as_secs_f32() / 0.13,
            false,
        );
        from + ((on as u8 as f32) - from) * progress
    }
    pub fn toggle_editing(&mut self, now: Instant) {
        let old = self.edit_progress(now);
        for group in 1..=2 {
            for col in 0..self.model.visible(group).len() {
                let i = self.model.visible(group)[col];
                let scale = if !self.model.editing {
                    0.92
                } else if self.model.active == Some(i) {
                    1.07
                } else {
                    1.
                };
                self.retarget(i, scale, now);
            }
        }
        self.model.editing = !self.model.editing;
        self.edit_motion = (!self.reduce_motion).then_some((now, old, self.model.editing));
        self.tween.since = None;
    }
    pub fn animating(&self, t: Instant) -> bool {
        !self.reduce_motion
            && (self.result_since.is_some_and(|start| {
                t.saturating_duration_since(start) < Duration::from_millis(100)
            }) || self.environment_receipt_moving(t)
                || self
                    .tween
                    .since
                    .is_some_and(|s| t.saturating_duration_since(s).as_millis() < 140)
                || self.hidden
                    && self.hidden_since.is_some_and(|v| {
                        t.saturating_duration_since(v) < Duration::from_millis(130)
                    })
                || self.tween.icons.iter().any(|m| m.progress(t) < 1.)
                || self.edit_motion.is_some_and(|(start, _, on)| {
                    on == self.model.editing
                        && t.saturating_duration_since(start) < Duration::from_millis(140)
                })
                || self
                    .menu
                    .as_ref()
                    .is_some_and(|m| t.saturating_duration_since(m.start).as_millis() < 130))
    }
    pub fn edit_box(&self) -> R {
        match self.page {
            Page::Translate => r(38., 86., self.w - 76., (self.h - 180.).max(22.)),
            Page::Editing => self.environment_name_box(),
            Page::Environments => R::default(),
            Page::Main => {
                let x = if self.model.scope == Scope::Global {
                    55.
                } else {
                    (78. + 111. * self.text_scale).min(self.w * 0.28 + 78.)
                };
                let right = self.w
                    - 77.
                    - if self.model.searching() { 28. } else { 48. }
                    - if self.model.scope == Scope::Global && !self.model.prefs.hidden.is_empty() {
                        48.
                    } else {
                        0.
                    };
                r(
                    x,
                    27.5 - 14. * self.text_scale,
                    (right - x).max(20.),
                    28. * self.text_scale,
                )
            }
        }
    }
    pub fn text(&self) -> &str {
        match self.page {
            Page::Main => &self.model.query,
            Page::Translate => &self.translation,
            Page::Editing => &self.edit_name,
            _ => "",
        }
    }
    pub fn label(&self) -> &str {
        match self.page {
            Page::Main => match self.model.scope {
                Scope::Global => "搜索应用、文件、收藏和命令",
                Scope::Todo => "搜索待办",
                Scope::Clipboard => "搜索剪贴板",
            },
            Page::Translate => "输入或粘贴要翻译的文字…",
            Page::Editing => "环境名称，例如「办公」",
            _ => "",
        }
    }
    pub fn request_menu(&mut self, index: Option<usize>, x: f32, y: f32) {
        self.tip = None;
        self.menu = None;
        let mut rows = vec![];
        let mut header = None;
        if let Some(i) = index {
            let Some(it) = self.model.items.get(i) else {
                return;
            };
            if it.file() {
                if it.managed {
                    if !it.reveal_only {
                        rows.push(("star", "在收藏夹中显示".into(), Act::Locate(i)))
                    }
                }
                if !it.reveal_only && !it.managed {
                    rows.push(("folder", "在文件夹中显示".to_string(), Act::Reveal(i)))
                }
                if !it.is_directory && self.workspace.online {
                    rows.push((
                        "phone",
                        format!("发送到「{}」", self.workspace.name),
                        Act::Send(i),
                    ));
                }
            } else if it.kind == "todo" {
                rows.push(("copy", "复制标题".into(), Act::Copy(i)))
            } else if it.kind == "clipboard" {
                rows.push(("star", "添加到收藏".into(), Act::SaveFavorite(i)))
            } else if it.text_record() {
                rows.push(("text", "在收藏夹中显示".into(), Act::Locate(i)))
            } else {
                header = Some(i);
                let pinned = self.model.prefs.pinned.contains(&it.id);
                let label = match (!it.action.is_empty(), pinned) {
                    (true, true) => "移出 Mori 功能",
                    (true, false) => "加入 Mori 功能",
                    (false, true) => "取消固定",
                    _ => "固定到启动框",
                };
                if self.model.writable {
                    rows.push((
                        if pinned { "unpin" } else { "pin" },
                        label.into(),
                        Act::Pin(i),
                    ));
                    rows.push(("eye", "隐藏此项".into(), Act::Hide(i)));
                }
            }
        } else if self.page == Page::Main
            && self.model.scope == Scope::Global
            && !self.model.searching()
            && !self.retry
        {
            rows.push(("refresh", "刷新应用索引".into(), Act::Refresh))
        }
        if !rows.is_empty() {
            self.menu = Some(Menu {
                x,
                y,
                target: index,
                item: header,
                rows,
                start: Instant::now(),
                hot: None,
            })
        }
    }
    pub fn menu_move(&mut self, d: i32) {
        if let Some(m) = &mut self.menu {
            let n = m.rows.len() as i32;
            m.hot = Some(
                (m.hot
                    .map(|i| i as i32)
                    .unwrap_or(if d > 0 { -1 } else { 0 })
                    + d)
                    .rem_euclid(n) as usize,
            );
        }
    }
    pub fn panel_menu(&mut self, x: f32, y: f32, rows: Vec<(&'static str, String, Act)>) {
        self.menu = Some(Menu {
            x,
            y,
            target: None,
            item: None,
            rows,
            start: Instant::now(),
            hot: None,
        })
    }
    fn scroll_track(&mut self, c: &Canvas, area: R, hidden: bool) {
        if self.menu.is_some() || self.hidden != hidden || area.h <= 24. {
            return;
        }
        let (offset, max) = if hidden {
            (self.hidden_scroll, self.offset_max)
        } else {
            (self.scroll, self.max_scroll)
        };
        if max <= 0. {
            return;
        }
        let h = (area.h * area.h / (area.h + max)).max(20.);
        if h >= area.h {
            return;
        }
        let y = area.y + (area.h - h) * (offset / max).clamp(0., 1.);
        let thumb = r(area.x, y, area.w, h);
        self.bar.track = Some(Track {
            area,
            thumb,
            hidden,
        });
        let alpha = if self.bar.held() {
            0.75
        } else if self.bar.hover {
            0.55
        } else {
            0.33
        };
        c.round_a(thumb, area.w * 0.5, self.palette.sub, alpha);
    }
    pub fn grab_bar(&mut self, x: f32, y: f32) -> bool {
        let Some(t) = self.bar.track.filter(|t| {
            t.hidden == self.hidden && self.menu.is_none() && t.thumb.inset(-3.).contains(x, y)
        }) else {
            return false;
        };
        self.bar.grip = Some((
            self.page,
            self.hidden,
            ((y - t.thumb.y) / t.thumb.h).clamp(0., 1.),
        ));
        self.hovered = Act::None;
        self.tip = None;
        true
    }
    pub fn move_bar(&mut self, y: f32) {
        let Some((page, hidden, grip)) = self.bar.grip else {
            return;
        };
        let Some(t) = self.bar.track.filter(|t| t.hidden == hidden) else {
            return;
        };
        if self.page != page || self.hidden != hidden || self.menu.is_some() {
            return;
        }
        let fraction = ((y - t.area.y - t.thumb.h * grip) / (t.area.h - t.thumb.h)).clamp(0., 1.);
        let delta = if hidden {
            self.offset_max * fraction - self.hidden_scroll
        } else {
            self.max_scroll * fraction - self.scroll
        };
        self.scroll_by(delta);
    }
    fn results_bottom(&self) -> f32 {
        self.h
            - if self.model.more_files || !self.file_status.is_empty() {
                40.
            } else {
                0.
            }
    }
    pub fn scroll_by(&mut self, amount: f32) {
        let prior = self.scroll;
        if self.hidden {
            self.hidden_scroll = (self.hidden_scroll + amount).clamp(0., self.offset_max)
        } else {
            self.scroll = (self.scroll + amount).clamp(0., self.max_scroll)
        }
        if self.page == Page::Main && !self.hidden && self.model.searching() && prior != self.scroll
        {
            self.model.locked = true;
            // Wheel and click may arrive in the same Windows message burst,
            // before the next paint has installed the new hit rectangles.
            self.hits
                .retain(|h| !matches!(h.a, Act::Open(_) | Act::Copy(_) | Act::Paste(_)));
            // Keep a deliberate choice while it is visible. Once it has
            // scrolled away, Return must not launch a row the user can't see.
            let step = self.row_height();
            let low = ((self.scroll - 6.) / step).ceil().max(0.) as usize;
            let high = (((self.results_bottom() - 62. + self.scroll) / step)
                .floor()
                .max(1.) as usize)
                .saturating_sub(1)
                .min(self.model.rows.len().saturating_sub(1));
            if let Some(pos) = self
                .model
                .active
                .and_then(|i| self.model.rows.iter().position(|v| *v == i))
            {
                let next = pos.clamp(low.min(high), high);
                if let Some(&row) = self.model.rows.get(next) {
                    self.model.target(row);
                }
            }
        }
    }
    pub fn reveal_selection(&mut self) {
        if let Some((g, _)) = self.model.active.and_then(|a| self.model.cell(a)) {
            let y = (0..g).filter(|&i| !self.model.groups[i].is_empty()).count() as f32
                * (self.tile() + 34.);
            let bottom = y + 34. + self.tile();
            self.scroll = self.scroll.min(y).max(bottom - (self.h - 60.)).max(0.);
        }
    }
    pub fn change_query(&mut self, s: String) {
        self.result_focus = None;
        self.result_since = None;
        self.searching_after = None;
        self.hovered = Act::None;
        self.tween = Tween::default();
        self.edit_motion = None;
        self.scroll = 0.;
        self.status.clear();
        self.tip = None;
        self.menu = None;
        self.file_status.clear();
        self.model.change_input(s);
        if !self.model.searching() {
            self.matches.reset(&[]);
            self.marked = None;
        }
        self.update_paths();
    }
    pub fn update_paths(&mut self) {
        self.modified.clear();
        for &i in &self.model.rows {
            let item = &self.model.items[i];
            if matches!(item.source, crate::model::Source::File { .. }) && item.last_used_at > 0 {
                self.modified.insert(i, format_date(item.last_used_at));
            }
        }
        self.extra = distinct_folders(self.model.rows.iter().filter_map(|&i| {
            let item = &self.model.items[i];
            (item.file() && !item.managed).then_some((i, item.lower.as_str(), item.detail.as_str()))
        }));
    }
    fn icon_button(&mut self, c: &mut Canvas, b: R, key: &str, size: f32, a: Act, tip: &str) {
        let (x, y) = b.mid();
        let p = self.palette;
        if a == self.hovered && self.menu.is_none() {
            c.round(b.inset(4.), 9., p.soft)
        }
        self.zone(b, a, tip);
        c.icon(
            key,
            x,
            y,
            size,
            if key == "brand" { None } else { Some(p.sub) },
        );
    }
    fn button(&mut self, c: &mut Canvas, b: R, label: &str, a: Act, primary: bool) {
        let p = self.palette;
        self.zone(b, a, "");
        if primary {
            c.round(
                b,
                7.,
                if self.hovered == a {
                    blend(p.accent, 0, 0.09)
                } else {
                    p.accent
                },
            )
        } else if self.hovered == a {
            c.round(b, 7., p.soft)
        }
        c.center(
            b,
            label,
            12.5 * self.text_scale,
            500,
            if primary { 0xffffff } else { p.blue },
        );
    }
    fn filled(
        &mut self,
        c: &mut Canvas,
        b: R,
        glyph: &str,
        label: &str,
        action: Act,
        enabled: bool,
    ) {
        let p = self.palette;
        if enabled {
            self.zone(b, action, "");
        }
        let bg = if !enabled {
            p.soft
        } else if self.hovered == action {
            blend(p.accent, 0, 0.08)
        } else {
            p.accent
        };
        let fg = if enabled {
            0xffffff
        } else {
            blend(p.bg, p.ink, 0.38)
        };
        c.round(b, 12., bg);
        if glyph.is_empty() {
            c.center(b, label, 13., 500, fg);
            return;
        }
        let width = c.measure(label, 13., 500);
        let (x, y) = b.mid();
        c.icon(glyph, x - width / 2. - 4., y, 17., Some(fg));
        c.text(
            r(x - width / 2. + 12., b.y, width + 2., b.h),
            label,
            13.,
            500,
            fg,
        );
    }
    fn head(&mut self, c: &mut Canvas) {
        let p = self.palette;
        let w = self.w;
        let s = self.text_scale;
        let query = self.model.searching();
        c.separator(r(0., 55., w, 1.), blend(p.bg, p.line, 0.72), 1.);
        if self.model.scope != Scope::Global {
            let label = format!(
                "{} · {}",
                self.model.scope.name(),
                if self.workspace.name.is_empty() {
                    "当前工作区"
                } else {
                    &self.workspace.name
                }
            );
            let old_end = self.input.x + self.input.w;
            self.input.x = (68. + 24. + c.measure(&label, 13. * s, 600).min(w * 0.28))
                .min(old_end - 28.)
                .max(68.);
            self.input.w = (old_end - self.input.x).max(12.);
            self.icon_button(
                c,
                r(18., 3., 48., 48.),
                "back",
                20.,
                Act::Back,
                "返回全局搜索",
            );
            c.text(
                r(68., 0., self.input.x - 84., 55.),
                &label,
                13. * s,
                600,
                p.blue,
            );
            c.rect(r(self.input.x - 13., 19., 1., 18.), p.line);
        } else {
            c.icon(
                "search",
                31.,
                27.5,
                22.,
                Some(if query { p.blue } else { p.muted }),
            );
        }
        self.icon_button(
            c,
            r(w - 68., 3.5, 48., 48.),
            "brand",
            27.,
            Act::Home,
            "打开 Mori",
        );
        let mut right = w - 78.;
        if !self.model.query.is_empty() {
            right -= 28.;
            self.icon_button(
                c,
                r(right, 13.5, 28., 28.),
                "close",
                16.,
                Act::Clear,
                "清空搜索",
            )
        }
        if self.model.scope == Scope::Global && !self.model.prefs.hidden.is_empty() {
            right -= 48.;
            self.icon_button(
                c,
                r(right, 3.5, 48., 48.),
                "eye",
                17.,
                Act::Hidden,
                "已隐藏的项目",
            );
        }
        if !query {
            self.icon_button(
                c,
                r(right - 48., 3.5, 48., 48.),
                "work",
                20.,
                Act::Envs,
                "工作环境",
            );
        }
        if let Some(i) = self
            .model
            .active
            .filter(|_| !self.composing && self.model.ghost().is_some())
        {
            let width = (c.measure("Tab 补全", 11. * s, 600) + 18.).ceil().max(64.);
            if right - width - self.input.x < 48. {
                return;
            }
            let height = (16. * s + 7.).min(38.);
            let b = r(right - width - 6., (55. - height) / 2., width, height);
            let action = Act::Complete(i);
            self.zone(r(b.x, 6., b.w, 43.), action, "");
            let hover = self.hovered == action;
            c.round(
                b,
                5.,
                if hover {
                    blend(p.soft, p.blue, 0.12)
                } else {
                    p.soft
                },
            );
            c.rim(b, 5., p.line, 1.);
            c.center(
                b,
                "Tab 补全",
                11. * s,
                600,
                if hover { p.blue } else { p.sub },
            );
            self.input.w = (b.x - self.input.x - 4.).max(10.);
        }
    }
    fn input_drawing(&self, c: &mut Canvas) {
        let p = self.palette;
        let b = self.input;
        let fs = match self.page {
            Page::Translate => 16.,
            Page::Editing => 16.,
            _ => 17.,
        } * self.text_scale;
        if b.w < 1. {
            return;
        }
        let dest = if self.page == Page::Translate {
            r(b.x, b.y, b.w, 25.)
        } else {
            b
        };
        if self.text().is_empty() {
            c.text(dest, self.label(), fs, 400, p.muted)
        } else if self.page == Page::Main {
            if let Some(complete) = self.model.ghost() {
                c.text(dest, &complete, fs, 400, blend(p.bg, p.muted, 0.59));
            }
            c.text(dest, &self.model.query, fs, 400, p.ink)
        } else {
            c.text(
                dest,
                self.text(),
                fs,
                if self.page == Page::Editing { 600 } else { 400 },
                p.ink,
            )
        }
    }
    fn grid(&mut self, c: &mut Canvas, now: Instant) {
        let p = self.palette;
        let w = self.w;
        let s = self.text_scale;
        let sz = self.tile();
        let cell = self.cell();
        let groups = (0..3).filter(|&g| !self.model.groups[g].is_empty()).count() as f32;
        self.max_scroll = (groups * (sz + 34.) + 64. - self.h).max(0.);
        self.scroll = self.scroll.min(self.max_scroll);
        if groups == 0. && self.loading {
            c.center(
                r(0., 56., w, self.h - 56.),
                "正在读取应用…",
                13. * s,
                400,
                p.sub,
            );
            return;
        }
        if groups == 0. {
            c.center(
                r(0., 56., w, self.h - 56.),
                "暂无最近启动或固定项",
                13. * s,
                400,
                p.muted,
            );
            return;
        }
        let t = self
            .tween
            .since
            .map_or(1., |time| {
                now.saturating_duration_since(time).as_secs_f32() / 0.14
            })
            .clamp(0., 1.);
        let motion = bezier(t, false);
        self.tween
            .icons
            .retain(|m| !self.reduce_motion && m.progress(now) < 1.);
        let mut y = 60. - self.scroll;
        for g in 0..3 {
            if self.model.groups[g].is_empty() {
                continue;
            }
            let head = ["最近启动", "固定", "Mori 功能"][g];
            let label = r(16., y, 190., 28.);
            c.text(label, head, 13. * s, 500, p.sub);
            if g == 0 && self.model.writable {
                let b = r(w - 53., y, 41., 28.);
                self.zone(b, Act::ClearRecent, "");
                if self.hovered == Act::ClearRecent {
                    c.round(b, 6., p.soft)
                }
                c.center(b, "清空", 12. * s, 400, p.sub);
            } else if g != 0 {
                let mut right = w - 16.;
                let max = self.model.max_page(g);
                let page = self.model.pages[g];
                if max > 0 {
                    for d in [1, -1] {
                        right -= 28.;
                        let b = r(right, y, 28., 28.);
                        let ok = if d > 0 { page < max } else { page > 0 };
                        if ok {
                            self.zone(
                                b,
                                Act::Page(g, d),
                                format!("{}页{}", if d > 0 { "下一" } else { "上一" }, head),
                            );
                        }
                        if ok && self.hovered == Act::Page(g, d) {
                            c.round(b, 8., p.soft);
                        }
                        c.icon(
                            if d > 0 { "right" } else { "left" },
                            right + 14.,
                            y + 14.,
                            17.,
                            Some(if ok { p.ink } else { blend(p.bg, p.muted, 0.5) }),
                        );
                    }
                    let pages = format!("{} / {}", page + 1, max + 1);
                    let m = c.measure(&pages, 12. * s, 400);
                    right -= m;
                    c.text(r(right, y, m + 2., 28.), &pages, 12. * s, 400, p.sub);
                    right -= 4.;
                }
                if self.model.writable
                    && g == if self.model.groups[1].is_empty() {
                        2
                    } else {
                        1
                    }
                    && (self.model.editing
                        || self.model.groups[1].len() + self.model.groups[2].len() > 1)
                {
                    let width = 36. + 24. * s;
                    let b = r(right - width, y + 2., width, 24.);
                    self.zone(b, Act::Edit, "");
                    let edit = self.model.editing;
                    if edit || self.hovered == Act::Edit {
                        c.round(b, 6., if edit { p.accent } else { p.soft })
                    }
                    let color = if edit { 0xffffff } else { p.sub };
                    c.icon(
                        if edit { "check" } else { "edit" },
                        b.x + 13.,
                        y + 14.,
                        13.,
                        Some(color),
                    );
                    c.text(
                        r(b.x + 28., y, b.w - 28., 28.),
                        if edit { "完成" } else { "编辑" },
                        12. * s,
                        if edit { 600 } else { 500 },
                        color,
                    );
                }
            }
            y += 28.;
            let editing = g != 0 && self.model.editing;
            let edit_fill = if g != 0 { self.edit_progress(now) } else { 0. };
            if !editing && self.drag.is_none() {
                if let Some((group, col)) = self.model.active.and_then(|i| self.model.cell(i)) {
                    if group == g {
                        let mut x = col as f32;
                        if t < 1.
                            && self.tween.target == self.model.active
                            && self
                                .tween
                                .previous
                                .and_then(|i| self.model.cell(i))
                                .is_some_and(|v| v.0 == g)
                        {
                            x = self.tween.initial_column
                                + (col as f32 - self.tween.initial_column) * motion;
                        }
                        let b = r(16. + x * (cell + 8.), y, cell, sz);
                        c.shadow(
                            b,
                            10.,
                            if p.dark { 0 } else { p.accent },
                            if p.dark { 0.28 } else { 0.08 },
                            8,
                            2.,
                        );
                        c.round(b, 10., if p.dark { 0x1b2232 } else { p.selected });
                        c.rim(b, 10., p.accent, if p.dark { 0.38 } else { 0.24 });
                    }
                }
            }
            let count = self.model.visible(g).len();
            for col in 0..count {
                let i = self.model.visible(g)[col];
                let selected = Some(i) == self.model.active;
                let b = r(16. + col as f32 * (cell + 8.), y, cell, sz);
                let (x, _) = b.mid();
                let it = &self.model.items[i];
                let height = 14. * s * 1.16;
                let lines = if sz >= 2. * height + 39. { 2 } else { 1 };
                let top = (sz - height * (lines as f32) - 38.).clamp(4., 14.);
                let factor = self.tile_scale(i, now);
                let drag = self.drag.is_some_and(|d| d.0 == i);
                if edit_fill > 0. {
                    c.round_a(
                        b,
                        10.,
                        p.accent,
                        edit_fill * if p.dark { 0.11 } else { 0.055 },
                    );
                    c.rim(
                        b,
                        10.,
                        p.accent,
                        edit_fill * if selected { 0.55 } else { 0.28 },
                    );
                }
                c.entry(it, x, y + top + 15. + edit_fill, 30. * factor, p);
                let weight = if selected { 600 } else { 400 };
                let width = cell - 3. - 2. * edit_fill;
                let font = 14. * s;
                let measured = c.measure(&it.name, font, weight);
                let (fs, label_width) = if lines == 2 && measured > width {
                    fit_tile(c, &it.name, measured, width, font, weight)
                } else {
                    (font, width)
                };
                // Decide after fitting. A long word can force a third line
                // even if the sum of its advances fits in two tile widths.
                let clipped = measured > width
                    && (lines == 1
                        || c.wrapped_lines(&it.name, label_width, fs, weight)
                            .is_none_or(|n| n > lines));
                let tip = if clipped {
                    it.name.clone()
                } else {
                    String::new()
                };
                let name = if clipped {
                    c.fit_name(&it.name, label_width, fs, weight, lines)
                } else {
                    std::borrow::Cow::Borrowed(&it.name[..])
                };
                c.label(
                    r(
                        x - label_width * 0.5,
                        y + top + 36. + edit_fill,
                        label_width,
                        height * lines as f32,
                    ),
                    &name,
                    fs,
                    weight,
                    if selected { p.blue } else { p.ink },
                    true,
                    lines,
                );
                if drag {
                    c.round_a(b, 10., p.bg, 0.75);
                } else if let Some((source, mx, my)) = self.drag {
                    if g != 0 && b.contains(mx, my) {
                        if let Some(src) = self.model.groups[g].iter().position(|i| *i == source) {
                            let after = src < self.model.pages[g] * self.model.columns + col;
                            c.round(
                                r(
                                    if after { b.x + b.w + 2. } else { b.x - 5. },
                                    b.y + 8.,
                                    3.,
                                    b.h - 16.,
                                ),
                                2.,
                                p.blue,
                            );
                        }
                    }
                }
                self.zone(b, Act::Open(i), tip);
                if editing {
                    let btn = r(b.x + b.w - 21.5, y + 0.5, 21., 21.);
                    self.zone(
                        btn,
                        Act::Pin(i),
                        format!("取消固定 {}", self.model.items[i].name),
                    );
                    let b = btn.inset(1.5);
                    c.shadow(b, 9., 0, if p.dark { 0.35 } else { 0.10 }, 3, 1.);
                    c.round(b, 9., if p.dark { 0x2c2c35 } else { p.bg });
                    c.rim(b, 9., if p.dark { 0x4d4d55 } else { p.line }, 1.);
                    let (cx, cy) = b.mid();
                    c.icon("close", cx, cy, 11.5, Some(p.sub));
                }
            }
            y += sz + 6.;
        }
    }
    fn result_line(&self, c: &mut Canvas, area: R, label: &str, em: f32, weight: i32, color: u32) {
        if !self.matches.active() {
            c.text(area, label, em, weight, color);
            return;
        }
        let hits = self.matches.for_label(label);
        if hits.is_empty() {
            c.text(area, label, em, weight, color);
        } else {
            c.matched_line(
                area,
                label,
                em,
                weight,
                color,
                None,
                &hits,
                self.palette.accent,
            );
        }
    }
    fn results(&mut self, c: &mut Canvas, now: Instant) {
        let key = (self.model.generation, self.model.scope);
        if self.marked != Some(key) || self.reduce_motion {
            self.result_focus = self.model.active;
            self.result_since = None;
        } else if self.result_focus != self.model.active {
            self.result_since =
                (self.result_focus.is_some() && self.model.active.is_some()).then_some(now);
            self.result_focus = self.model.active;
        }
        // Keep the result and its hit box in place. Only acknowledge a
        // selection change within this query, never delay the first result.
        let selection = self.result_since.map_or(1., |start| {
            let t = now.saturating_duration_since(start).as_secs_f32() / 0.10;
            0.58 + 0.42 * bezier(t.min(1.), false)
        });
        if self.marked != Some(key) {
            self.matches.reset(
                &self
                    .model
                    .query
                    .to_lowercase()
                    .split_whitespace()
                    .collect::<Vec<_>>(),
            );
            self.marked = Some(key);
        }
        let p = self.palette;
        let w = self.w;
        let s = self.text_scale;
        let height = self.row_height();
        let count = self.model.rows.len();
        let bottom = self.results_bottom();
        self.max_scroll = (count as f32 * height + 68. - bottom).max(0.);
        self.scroll = self.scroll.min(self.max_scroll);
        if count == 0 && self.searching_after.is_some_and(|deadline| now >= deadline) {
            c.center(
                r(0., 56., w, bottom - 56.),
                "正在搜索…",
                13. * s,
                400,
                p.muted,
            );
        } else if count == 0
            && self.searching_after.is_none()
            && !self.loading
            && !self.pending_files
            && !self.composing
            && self.status.is_empty()
        {
            let msg = if self.model.scope != Scope::Global && self.model.query.is_empty() {
                format!("暂无{}记录", self.model.scope.name())
            } else if !self.file_status.is_empty() {
                "未找到其他匹配项".into()
            } else {
                "未找到匹配项".into()
            };
            c.center(r(0., 56., w, bottom - 56.), &msg, 13. * s, 400, p.sub);
        }
        c.clip(r(0., 56., w, bottom - 56.));
        let first = (self.scroll / height).floor() as usize;
        for n in first..count {
            let i = self.model.rows[n];
            let y = 62. + n as f32 * height - self.scroll;
            if y > bottom {
                break;
            }
            let b = r(10., y + 1., w - 20., height - 2.);
            let current = self.model.active == Some(i);
            if current {
                c.round_a(b, 9., p.selected, selection)
            }
            let mid = y + height / 2.;
            let it = &self.model.items[i];
            let paste = it.text_record() && !self.can_paste.is_empty();
            let can_copy_file = it.file() && !it.is_directory;
            let label = if it.reveal_only {
                if it.managed {
                    "查看收藏"
                } else {
                    "显示位置"
                }
            } else {
                it.category()
            };
            let rw = c.measure(label, 12. * s, 400);
            // A late file result cannot move the category or truncate
            // another row that never exposes an inline action.
            let end = w - if can_copy_file || paste { 60. } else { 26. };
            let width = end - rw - 74.;
            c.entry(it, 37., mid, 26., p);
            c.text(
                r(end - rw, mid - 14., rw + 1., 28.),
                label,
                12. * s,
                400,
                p.sub,
            );
            let fragment = self
                .model
                .body_hits
                .get(&i)
                .map(|&(first, last)| crate::model::excerpt_window(&it.content, first, last));
            let subtitle = fragment.as_deref().unwrap_or_else(|| it.preview());
            let title_y = mid - if subtitle.is_empty() { 0. } else { 8.5 * s };
            let long = c.measure(&it.name, 14.5 * s, 500) > width;
            let title = if long && it.file() {
                std::borrow::Cow::Owned(short_name(c, &it.name, width, 14.5 * s))
            } else if long && self.matches.active() {
                match self
                    .matches
                    .compact(&it.name, |v| c.measure(v, 14.5 * s, 500) <= width)
                {
                    Some(s) => std::borrow::Cow::Owned(s.to_string()),
                    None => std::borrow::Cow::Borrowed(it.name.as_str()),
                }
            } else {
                std::borrow::Cow::Borrowed(it.name.as_str())
            };
            self.result_line(
                c,
                r(64., title_y - 11. * s, width, 22. * s),
                &title,
                14.5 * s,
                500,
                p.ink,
            );
            let tip = if long && !matches!(it.kind.as_str(), "todo" | "clipboard") {
                if it.file() && !it.managed && !it.target.is_empty() {
                    it.target.clone()
                } else {
                    it.name.clone()
                }
            } else {
                String::new()
            };
            let mut path_tip = false;
            if !subtitle.is_empty() {
                let date = self
                    .modified
                    .get(&i)
                    .map(String::as_str)
                    .unwrap_or_default();
                let mut sub = if date.is_empty() {
                    std::borrow::Cow::Borrowed(subtitle)
                } else {
                    std::borrow::Cow::Owned(format!("{subtitle}{date}"))
                };
                if it.managed && c.measure(&sub, 12.8 * s, 400) > width {
                    sub = short_name(c, subtitle, width, 12.8 * s).into();
                } else if it.file() && c.measure(&sub, 12.8 * s, 400) > width {
                    sub = short_path(c, subtitle, date, self.extra.get(&i), width, 12.8 * s).into();
                    path_tip = sub.as_ref() != subtitle;
                }
                if !it.file() && self.matches.active() && c.measure(&sub, 12.8 * s, 400) > width {
                    if let Some(short) = self
                        .matches
                        .compact(&sub, |v| c.measure(v, 12.8 * s, 400) <= width)
                    {
                        sub = std::borrow::Cow::Owned(short.to_string());
                    }
                }
                self.result_line(
                    c,
                    r(64., mid + 1. * s, width, 18. * s),
                    &sub,
                    12.8 * s,
                    400,
                    p.sub,
                );
            }
            self.zone(b, Act::Open(i), "");
            if !tip.is_empty() {
                self.zone(r(64., title_y - 10. * s, width, 20. * s), Act::Open(i), tip);
            }
            if path_tip {
                self.zone(
                    r(64., mid + 2. * s, width, 16. * s),
                    Act::Open(i),
                    self.model.items[i].target.clone(),
                );
            }
            // Keep the action and its hit box present before the pointer
            // arrives. Hover never turns a normal row press into paste.
            if can_copy_file || paste {
                let a = if paste { Act::Paste(i) } else { Act::Copy(i) };
                let tip = if paste {
                    format!("粘贴到 {}", self.can_paste)
                } else {
                    "复制文件".into()
                };
                let button = r(w - 56., y + 1., 46., height - 2.);
                if self.hovered == a {
                    c.round_a(r(w - 49., mid - 16., 32., 32.), 8., p.accent, 0.08)
                }
                c.icon(
                    if paste { "paste" } else { "copy" },
                    w - 33.,
                    mid,
                    17.,
                    Some(if current {
                        p.blue
                    } else {
                        blend(p.bg, p.sub, 0.74)
                    }),
                );
                self.zone(button, a, tip);
            }
        }
        c.pop();
        self.scroll_track(c, r(w - 6., 58., 3., bottom - 62.), false);
        if self.model.more_files || !self.file_status.is_empty() {
            self.zone(r(0., bottom, w, self.h - bottom), Act::None, "");
            let title = if self.pending_files {
                "正在读取文件…"
            } else if self.file_status.is_empty() {
                "加载更多文件"
            } else {
                &self.file_status
            }.to_owned();
            self.button(
                c,
                r((w - 236.) / 2., bottom, 236., 38.),
                &title,
                Act::More,
                false,
            );
        }
    }
    fn hidden_list(&mut self, c: &mut Canvas, now: Instant) {
        let p = self.palette;
        let n = self.model.hidden_order.len();
        let width = 440f32.min(self.w - 28.);
        let height = (self.h * 0.84).min(if n == 0 { 208. } else { 67. + 42. * n as f32 });
        let x = (self.w - width) * 0.5;
        let y = (self.h - height) * 0.5;
        let b = r(x, y, width, height);
        let t = if self.reduce_motion {
            1.
        } else {
            self.hidden_since.map_or(1., |start| {
                bezier(
                    now.saturating_duration_since(start).as_secs_f32() / 0.13,
                    false,
                )
            })
        };
        self.hits.clear();
        let window = r(0., 0., self.w, self.h);
        self.zone(window, Act::CloseOverlay, "");
        self.zone(b, Act::None, "");
        c.round_a(window, 0., 0, t * if p.dark { 0.42 } else { 0.18 });
        let layer = c.begin_popup(b, 0.72 + 0.28 * t, b.mid());
        c.shadow(b, 14., 0, if p.dark { 0.56 } else { 0.16 }, 28, 10.);
        c.round(b, 14., if p.dark { 0x16161c } else { p.bg });
        c.rim(b, 14., p.line, 1.);
        c.round_a(r(x + 16., y + 13., 28., 28.), 8., p.accent, 0.12);
        c.icon("eye", x + 30., y + 27., 15., Some(p.blue));
        let title_width = if n > 0 {
            (width - 192.).clamp(22., 91.)
        } else {
            width - 110.
        };
        c.text(
            r(x + 54., y + 7., title_width, 40.),
            "已隐藏的项目",
            15.,
            600,
            p.ink,
        );
        if n > 0 {
            let count = n.to_string();
            if width > 294. {
                let chip = r(x + 151., y + 17.5, c.measure(&count, 11.5, 600) + 13., 19.);
                c.round(chip, 9.5, p.soft);
                c.center(chip, &count, 11.5, 600, p.sub);
            }
            if self.model.writable {
                self.button(
                    c,
                    r(x + width - 118., y + 12., 78., 30.),
                    "全部恢复",
                    Act::RevealAll,
                    false,
                );
            }
        }
        self.icon_button(
            c,
            r(x + width - 40., y + 12., 30., 30.),
            "close",
            17.,
            Act::CloseOverlay,
            "关闭已隐藏项目",
        );
        c.separator(r(x, y + 52., width, 1.), p.line, 1.);
        let top = y + 53.;
        let bottom = y + height - 5.;
        let h = (bottom - top).max(1.);
        self.offset_max = if n > 0 {
            (n as f32 * 42. + 9. - h).max(0.)
        } else {
            0.
        };
        self.hidden_scroll = self.hidden_scroll.clamp(0., self.offset_max);
        c.clip(r(x, top, width, h));
        if n == 0 {
            let cx = b.mid().0;
            let cy = (top + bottom) * 0.5;
            if h >= 106. {
                let badge = r(cx - 20., cy - 47., 40., 40.);
                c.round(badge, 11., p.soft);
                c.rim(badge, 11., p.line, 0.8);
                c.material("visibility_outlined", cx, cy - 27., 20., p.muted);
            }
            c.center(
                r(x + 8., cy + 1., width - 16., 20.),
                "暂无隐藏项目",
                14.,
                600,
                p.ink,
            );
            c.center(
                r(x + 8., cy + 24., width - 16., 20.),
                "右键任意应用或功能即可将其隐藏",
                13.,
                400,
                p.muted,
            );
        }
        // Hidden records may outlive an installation. Resolve only visible
        // rows, never sort or rasterize all 10,000 items on a wheel event.
        let first = (self.hidden_scroll / 42.).floor() as usize;
        for k in first..n {
            let line = top + 8. + k as f32 * 42. - self.hidden_scroll;
            if line >= bottom {
                break;
            }
            let Some(&i) = self.model.map.get(&self.model.hidden_order[k]) else {
                continue;
            };
            let item = &self.model.items[i];
            let row = r(x + 8., line, width - 16., 40.);
            if self.hovered == Act::Unhide(i) {
                c.round(row, 8., p.soft);
            }
            let icon = r(x + 18., line + 6., 28., 28.);
            c.round(icon, 7., p.soft);
            if item.source == crate::model::Source::Unavailable {
                c.material("apps_rounded", x + 32., line + 20., 16., p.muted);
            } else {
                c.entry(item, x + 32., line + 20., 18., p);
            }
            c.text(
                r(x + 56., line, width - 137., 40.),
                &item.name,
                13.5,
                500,
                p.ink,
            );
            let restore = r(x + width - 65., line + 6., 47., 28.);
            c.rim(restore, 8., p.line, 1.);
            c.center(
                restore,
                "恢复",
                13.,
                500,
                if self.model.writable { p.blue } else { p.muted },
            );
            let start = restore.y.max(top);
            let end = (restore.y + restore.h).min(bottom);
            if self.model.writable && end - start >= 6. {
                self.zone(
                    r(restore.x, start, restore.w, end - start),
                    Act::Unhide(i),
                    "",
                );
            }
        }
        c.pop();
        self.scroll_track(c, r(x + width - 6., top, 3., h), true);
        if layer {
            c.end_popup();
        }
    }
    fn extra_page(&mut self, c: &mut Canvas) {
        let p = self.palette;
        let w = self.w;
        self.icon_button(
            c,
            if self.page == Page::Translate {
                r(12., 3., 48., 48.)
            } else {
                r(6., 7., 40., 40.)
            },
            "back",
            20.,
            Act::Back,
            match self.page {
                Page::Editing => "放弃修改",
                Page::Translate => "返回搜索",
                _ => "返回启动器",
            },
        );
        c.separator(r(0., 55., w, 1.), p.line, 1.);
        if self.page == Page::Translate {
            c.icon("command:translate", 81., 27., 26., None);
            c.text(r(104., 0., 200., 55.), "翻译文本", 15., 600, p.ink);
            self.icon_button(
                c,
                r(w - 60., 3., 48., 48.),
                "brand",
                27.,
                Act::Home,
                "打开 Mori",
            );
            let units = self.translation.encode_utf16().count();
            let over = units > TRANSLATE_LIMIT;
            let area = r(20., 72., w - 40., (self.h - 152.).max(50.));
            c.round(area, 12., if p.dark { 0x1e1e24 } else { 0xf2f5fa });
            c.rim(
                area,
                12.,
                if over {
                    p.red
                } else {
                    blend(p.blue, p.line, 0.42)
                },
                1.,
            );
            let size = self.text_scale.min(1.5);
            if units != 0 {
                let count = if over && w > 470. {
                    format!("请分段翻译  ·  {units} / {TRANSLATE_LIMIT}")
                } else {
                    format!("{units} / {TRANSLATE_LIMIT}")
                };
                let width = c.measure(&count, 12. * size, 400).min((w - 244.).max(1.));
                c.text(
                    r(w - 76. - width, 0., width + 2., 55.),
                    &count,
                    12. * size,
                    400,
                    if over { p.red } else { p.muted },
                );
            }
            let y = self.h - 62.;
            let narrow = w < 422.;
            let send = if narrow { 66. } else { 106. };
            let action = r(w - 20. - send, y, send, 42.);
            let lead = if w > 520. { 20. + 41. * size } else { 20. };
            if lead > 20. {
                c.text(r(20., y, lead - 22., 42.), "译为", 13. * size, 500, p.sub);
            }
            let each = ((action.x - lead - 12.) / 5.).min(60. * size);
            let group = r(lead, y, each * 5., 42.);
            c.round(group, 11., blend(p.bg, p.soft, 0.30));
            c.rim(group, 11., p.line, 1.);
            for (index, i) in [0usize, 2, 1, 3, 4].into_iter().enumerate() {
                let slot = r(lead + index as f32 * each, y, each, 42.);
                let act = Act::Lang(i);
                let on = i == self.language;
                if on {
                    c.round(slot.inset(3.), 8., p.bg);
                    c.rim(slot.inset(3.), 8., blend(p.line, p.blue, 0.12), 0.85);
                } else if self.hovered == act {
                    c.round_a(slot.inset(3.), 8., p.blue, 0.08);
                }
                let compact = each < 36. * size;
                let label = if compact {
                    ["自动", "英", "中", "日", "韩"][i]
                } else {
                    LANGS[i]
                };
                c.center(
                    slot,
                    label,
                    if compact && i == 0 {
                        (13. * size).min((each - 6.) / 2.)
                    } else {
                        13. * size
                    },
                    if on { 600 } else { 500 },
                    if on { p.blue } else { p.sub },
                );
                self.zone(
                    slot,
                    act,
                    if i == 0 {
                        "自动选择目标语言"
                    } else if compact {
                        LANGS[i]
                    } else {
                        ""
                    },
                );
            }
            self.filled(
                c,
                action,
                if narrow { "" } else { "translate" },
                "翻译",
                Act::Translate,
                !self.composing && !over && !self.translation.trim().is_empty(),
            );
            return;
        }
        if self.page == Page::Editing {
            self.environment_editor(c)
        } else {
            self.environment_list(c)
        }
    }
    fn menu_layer(&mut self, c: &mut Canvas, now: Instant) {
        let p = self.palette;
        let Some(m) = self.menu.take() else { return };
        let s = self.text_scale.min(1.75);
        let face = 13.5 * s;
        let mut width = 172f32;
        for (glyph, caption, _) in &m.rows {
            width = width.max(
                c.measure(caption, face, 500).ceil() + if glyph.is_empty() { 34. } else { 60. },
            );
        }
        let header = if let Some(i) = m.item {
            let Some(item) = self.model.items.get(i) else {
                return;
            };
            width = width.max((c.measure(&item.name, 12.5 * s, 600) + 56.).min(292. * s));
            (18. * s + 16.).ceil()
        } else {
            0.
        };
        let workspace = self.page == Page::Environments;
        let w = width.min(354. * s).min(self.w - 24.);
        let step = (20. * s + 15.)
            .ceil()
            .min((self.h - 27. - header) / m.rows.len().max(1) as f32);
        let h = m.rows.len() as f32 * step + header + 11.;
        let t = if self.reduce_motion {
            1.
        } else {
            bezier(
                now.saturating_duration_since(m.start).as_secs_f32() / 0.13,
                false,
            )
        };
        let x =
            (if workspace { self.w - w - 24. } else { m.x }).clamp(8., (self.w - w - 8.).max(8.));
        let max_y = (self.h - h - 8.).max(8.);
        let y = if m.y + 4. <= max_y {
            m.y + 4.
        } else {
            m.y - h - 4.
        }
        .clamp(8., max_y);
        let b = r(x, y, w, h);
        let icon = m.item;
        let hot = m.hot;
        let rows = &m.rows;
        self.zone(r(0., 0., self.w, self.h), Act::CloseOverlay, "");
        self.zone(b, Act::None, "");
        c.round_a(
            r(0., 0., self.w, self.h),
            0.,
            0,
            if p.dark { 0.28 * t } else { 0.08 * t },
        );
        let pivot = (m.x.clamp(x, x + w), m.y.clamp(y, y + h));
        let layer = c.begin_popup(b, 0.68 + 0.32 * t, pivot);
        c.shadow(b, 12., 0, if p.dark { 0.56 } else { 0.14 }, 24, 8.);
        c.shadow(b, 12., 0, if p.dark { 0.28 } else { 0.06 }, 4, 1.);
        c.round(b, 12., if p.dark { 0x18181f } else { p.bg });
        c.rim(b, 12., if p.dark { 0x34343b } else { p.line }, 1.);
        let mut yy = y + 5.;
        if let Some(i) = icon {
            let cy = yy + (header - 4.) * 0.5;
            c.entry(&self.model.items[i], x + 22., cy, 17., p);
            c.text(
                r(x + 38., yy, w - 51., header - 4.),
                &self.model.items[i].name,
                12.5 * s,
                600,
                p.sub,
            );
            c.separator(r(x + 10., yy + header - 4., w - 20., 1.), p.line, 1.);
            yy += header;
        }
        for (n, (glyph, text, op)) in rows.iter().enumerate() {
            let row = r(x + 6., yy, w - 12., step);
            self.zone(
                row,
                Act::MenuItem(n),
                if matches!(op, Act::Hide(_)) {
                    "从搜索、最近和固定中隐藏，可随时恢复"
                } else {
                    ""
                },
            );
            if hot == Some(n) {
                if matches!(op, Act::Hide(_) | Act::EnvConfirm(_)) {
                    c.round_a(row, 7., p.red, if p.dark { 0.14 } else { 0.08 });
                } else {
                    c.round(row, 7., p.soft);
                }
            }
            let col = if matches!(op, Act::EnvConfirm(_))
                || matches!(op, Act::Hide(_)) && hot == Some(n)
            {
                p.red
            } else {
                p.sub
            };
            let inset = if glyph.is_empty() { 16. } else { 39. };
            if !glyph.is_empty() {
                c.icon(glyph, x + 22., row.mid().1, 16., Some(col));
            }
            c.text(
                r(x + inset, yy, w - inset - 14., step),
                text,
                face,
                500,
                if col == p.red { p.red } else { p.ink },
            );
            yy += step;
        }
        if layer {
            c.end_popup()
        }
        self.menu = Some(m);
    }
    pub fn draw(&mut self, c: &mut Canvas, now: Instant) {
        let p = self.palette;
        self.hits.clear();
        self.bar.track = None;
        self.url_boxes.clear();
        self.input = self.edit_box();
        c.start(p.bg);
        if self.page == Page::Main {
            self.head(c);
            c.clip(r(0., 56., self.w, self.h - 56.));
            if self.model.searching() {
                self.results(c, now)
            } else {
                self.grid(c, now);
                self.scroll_track(c, r(self.w - 6., 58., 3., self.h - 62.), false);
            }
            c.pop();
        } else {
            self.extra_page(c)
        }
        // The input bar stays fixed when the body is scrolled.
        for hit in &mut self.hits {
            if matches!(
                hit.a,
                Act::Open(_)
                    | Act::Copy(_)
                    | Act::Paste(_)
                    | Act::Page(_, _)
                    | Act::ClearRecent
                    | Act::Edit
                    | Act::Pin(_)
                    | Act::EnvRun(_)
                    | Act::EnvEdit(_)
                    | Act::EnvDelete(_)
                    | Act::EnvMore(_)
                    | Act::EnvCancel
                    | Act::EnvToggle(_)
            ) {
                let end = (hit.b.y + hit.b.h).min(
                    if self.page == Page::Main
                        && self.model.searching()
                        && (self.model.more_files || !self.file_status.is_empty())
                    {
                        self.h - 40.
                    } else {
                        self.h
                    },
                );
                hit.b.y = hit.b.y.max(56.);
                hit.b.h = end - hit.b.y;
            }
        }
        self.hits.retain(|z| z.b.h > 0.);
        self.input_drawing(c);
        if self.input.w > 0. && self.page != Page::Editing {
            self.zone(self.input, Act::Focus, "")
        }
        if let Some((i, x, y)) = self.drag {
            let b = r(x - 24., y - 24., 48., 48.);
            c.shadow(b, 12., 0x0b1934, 0.15, 12, 4.);
            c.round(b, 12., p.bg);
            c.entry(&self.model.items[i], x, y, 32., p);
        }
        if self.hidden {
            self.hidden_list(c, now);
        }
        if self.menu.is_some() {
            self.menu_layer(c, now);
        }
        if self.retry
            && !self.status.is_empty()
            && !self.hidden
            && self.menu.is_none()
            && self.page == Page::Main
        {
            let y = self.h - 42.;
            c.rect(r(0., y, self.w, 42.), p.bg);
            c.separator(r(0., y, self.w, 1.), p.line, 1.);
            self.zone(r(0., y, self.w, 42.), Act::None, "");
            c.text(r(16., y, self.w - 125., 42.), &self.status, 13., 400, p.ink);
            self.button(
                c,
                r(self.w - 98., y + 3., 92., 36.),
                "刷新列表",
                Act::Retry,
                false,
            );
        } else if self.until.is_some_and(|u| u > now) && !self.status.is_empty() {
            if self.page == Page::Editing {
                // Do not cover the native URL editor with a disappearing toast.
                let h = (16. * self.text_scale).round() + 14.;
                let b = r(0., self.h - h, self.w, h);
                c.rect(b, p.bg);
                c.text(
                    r(20., b.y, self.w - 40., h),
                    &self.status,
                    13. * self.text_scale,
                    500,
                    p.red,
                );
            } else if self.page == Page::Environments
                && matches!(
                    self.status.as_str(),
                    "工作环境已保存" | "已创建桌面快捷方式" | "工作环境已删除"
                )
            {
                self.environment_receipt(c, now);
            } else {
                let width = (c.measure(&self.status, 13., 500) + 34.).min(self.w - 24.);
                let b = r((self.w - width) / 2., self.h - 51., width, 34.);
                c.shadow(b, 10., 0, 0.13, 9, 2.);
                c.round(b, 10., if p.dark { 0x343744 } else { p.ink });
                c.center(b.inset(4.), &self.status, 13., 500, 0xffffff);
            }
        } else if let Some((s, x, y)) = &self.tip {
            let width = (c.measure(s, 12., 400) + 18.).min(self.w - 16.);
            let b = r(
                (x - width * 0.5).clamp(4., self.w - width - 4.),
                if *y + 54. > self.h { y - 31. } else { y + 19. },
                width,
                26.,
            );
            c.round(b, 7., if p.dark { 0x363743 } else { p.ink });
            c.center(b.inset(2.), s, 12., 400, 0xffffff);
        }
        let _ = c.finish();
    }
}
fn environment_check(c: &Canvas, x: f32, y: f32, checked: bool, enabled: bool, p: Palette) {
    let b = r(x - 9., y - 9., 18., 18.);
    if checked {
        c.round_a(b, 6., p.accent, if enabled { 1. } else { 0.42 });
        c.stroke((x - 5., y), (x - 1.5, y + 3.5), 1.9, 0xffffff);
        c.stroke((x - 1.5, y + 3.5), (x + 5., y - 3.5), 1.9, 0xffffff);
    } else {
        let ink = if enabled { p.muted } else { p.line };
        c.rim(b, 6., ink, 1.);
        c.rim(b.inset(0.8), 5.2, ink, 0.55);
    }
}

// Approximate the Gaussian falloff on both sides of the rounded edge. A
// constant number of draws also keeps the large popup shadow inexpensive.
pub fn clipboard_date(time: u64) -> String {
    if time == 0 {
        return "剪贴板".into();
    }
    date_string(time, true)
}
fn format_date(time: u64) -> String {
    date_string(time, false)
}
fn date_string(timestamp: u64, short: bool) -> String {
    use windows_sys::Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        Storage::FileSystem::FileTimeToLocalFileTime,
        System::Time::FileTimeToSystemTime,
    };
    let raw = timestamp
        .saturating_add(11644473600000)
        .saturating_mul(10000);
    let ft = FILETIME {
        dwLowDateTime: raw as u32,
        dwHighDateTime: (raw >> 32) as u32,
    };
    unsafe {
        let mut out: FILETIME = std::mem::zeroed();
        let mut tm: SYSTEMTIME = std::mem::zeroed();
        if FileTimeToLocalFileTime(&ft, &mut out) != 0 && FileTimeToSystemTime(&out, &mut tm) != 0 {
            if short {
                return format!(
                    "{}/{} {:02}:{:02}",
                    tm.wMonth, tm.wDay, tm.wHour, tm.wMinute
                );
            }
            return format!(
                "  ·  {}/{}/{} {:02}:{:02}",
                tm.wYear, tm.wMonth, tm.wDay, tm.wHour, tm.wMinute
            );
        }
    }
    String::new()
}
// Match the launcher's two-line policy. Avoid a single orphan ideograph
// when a shorter first line lets the final word stay together.
fn fit_tile(
    c: &mut Canvas,
    name: &str,
    measured: f32,
    width: f32,
    font: f32,
    weight: i32,
) -> (f32, f32) {
    // Flutter's TextPainter rounds intrinsic measurements up to whole
    // logical pixels. A name just over the tile width scales as one line.
    if measured <= (width * 1.075).ceil() {
        return (font * (width - 0.1).max(1.) / measured, width);
    }
    // Retain natural word breaks. Balance only a very short last line,
    // and only if the constrained column can still display the whole name.
    let narrower = width * 0.80;
    if measured < width * 1.45
        && c.short_last_line(name, width, font, weight)
        && c.wrapped_lines(name, narrower, font, weight) == Some(2)
    {
        return (font, narrower);
    }
    (font, width)
}
fn short_name(c: &mut Canvas, name: &str, width: f32, size: f32) -> String {
    c.fit_name(name, width, size, 500, 1).into_owned()
}
// Same-named files often end in the same few directories (e.g. "合同\\定稿").
// Preserve the nearest distinguishing component when the full path is too long.
pub(crate) fn distinct_folders<'a>(
    items: impl Iterator<Item = (usize, &'a str, &'a str)>,
) -> HashMap<usize, String> {
    let mut groups: HashMap<&str, Vec<(usize, &str)>> = HashMap::new();
    for (i, name, folder) in items {
        groups.entry(name).or_default().push((i, folder));
    }
    let mut result = HashMap::new();
    for group in groups.values().filter(|g| g.len() > 1) {
        for &(i, parent) in group {
            let parts = parent
                .trim_end_matches('\\')
                .rsplit('\\')
                .collect::<Vec<_>>();
            let depth = group
                .iter()
                .filter(|(j, _)| i != *j)
                .map(|(_, other)| {
                    other
                        .trim_end_matches('\\')
                        .rsplit('\\')
                        .zip(&parts)
                        .take_while(|(a, b)| a.eq_ignore_ascii_case(b))
                        .count()
                })
                .max()
                .unwrap_or_default();
            if let Some(part) = parts.get(depth) {
                result.insert(i, part.to_string());
            }
        }
    }
    result
}
pub(crate) fn short_path(
    c: &mut Canvas,
    path: &str,
    date: &str,
    key: Option<&String>,
    width: f32,
    size: f32,
) -> String {
    if !date.is_empty() && c.measure(path, size, 400) <= width {
        return path.into();
    }
    let folders: Vec<_> = path.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
    let Some(&last) = folders.last() else {
        return path.into();
    };
    let prefix = folders[0];
    let important = key.map(String::as_str).unwrap_or(last);
    for detail in [date, ""].into_iter().skip(usize::from(date.is_empty())) {
        for n in (1..=folders.len().saturating_sub(1).min(12)).rev() {
            if n == folders.len() - 1 {
                continue;
            }
            let sub = &folders[folders.len() - n..];
            if important != prefix && !sub.contains(&important) {
                continue;
            }
            let value = format!("{}\\…\\{}{detail}", prefix, sub.join("\\"));
            if c.measure(&value, size, 400) < width {
                return value;
            }
        }
        if important != last && important != prefix {
            let value = format!("{prefix}\\…\\{important}\\…\\{last}{detail}");
            if c.measure(&value, size, 400) < width {
                return value;
            }
        }
    }
    c.fit_name(important, width, size, 400, 1).into_owned()
}
