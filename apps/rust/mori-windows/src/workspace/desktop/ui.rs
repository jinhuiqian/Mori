//! Shared Direct2D controls. Keep the source rectangles in DIPs for input,
//! including while a new page is entering.
use super::{
    super::{layout, shell},
    store::Theme,
};
use crate::graphics::{blend, color, r, Canvas, R};
use mori_workspace::{motion::mori_workspace_ease_v1, Page};
use std::time::Instant;
mod scrollbar;
pub(super) use scrollbar::{ScrollPane, ThumbEvent};
use windows::Win32::Graphics::Direct2D::Common::D2D_POINT_2F;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Action {
    Page(Page),
    Shots(super::history::Button),
    Files(super::files::Button),
    Preview(super::inspector::Button),
    Disk(super::disk::Button),
    Format(bool),
    Attach,
    ManageDevices,
    Switch(usize),
    Cast,
    Connect,
    TryLauncher,
    Disconnect,
    Live,
    Revoke,
    Tools,
    SetRoutine,
    Calendar,
    ManageLabels,
    NewLabel,
    CreateLabel,
    UseLabel(usize),
    ForgetLabel(usize),
    TaskFile(usize, usize),
    Labels(super::panel::LabelAction),
    TaskDetails(usize),
    TaskTime(usize),
    Checklist(usize),
    CheckItem(usize, usize),
    Clock(super::panel::TimeButton),
    TaskCopy(usize),
    TaskContext(usize),
    Options(usize),
    Choice(usize),
    PanelBody,
    ClosePanel,
    Alarm,
    Record(super::records::Button),
    Theme(Theme),
    Setting(super::settings::Button),
    Month(i32),
    Today,
    Day(i32),
    Edit,
    Composer,
    Save,
    Filter,
    Pending,
    PendingGroup(u8),
    MorePending,
    PendingDay(usize),
    Postpone(Option<usize>),
    Toggle(usize),
    Dismiss,
    RemoveStaged(u64, usize),
    StagedFiles,
    TaskFileMenu(usize, usize),
    TaskReader(super::attachments::Tool),
    ClosePhoto,
    ClearTime,
    Insert(char),
    Revise(usize),
    Cancel,
    Remove,
}
#[test]
fn segmented_motion_keeps_one_position_during_reversal() {
    let mut state = SegmentMotion::default();
    let start = Instant::now();
    let mut point = |ms, selected, key, enabled| {
        state.begin(start + std::time::Duration::from_millis(ms), enabled);
        let (x, _) = state.resolve(key, selected, 4, 180.);
        (x, state.moving)
    };
    let filter = Action::Page(Page::Favorites);
    assert_eq!(point(0, 0, filter, true), (0., false));
    assert_eq!(point(1, 3, filter, true), (0., true));
    let mid = point(51, 3, filter, true);
    assert!(mid.0 > 0. && mid.0 < 3.);
    assert_eq!(point(51, 1, filter, true), mid);
    assert_eq!(point(231, 1, filter, true), (1., false));
    assert_eq!(point(236, 2, filter, false), (2., false));
    assert_eq!(point(237, 0, Action::Page(Page::Files), true), (0., false));
}

#[cfg(test)]
#[test]
fn transition_retargets_without_flashing_or_an_idle_timer() {
    let mut state = Transition::default();
    let start = Instant::now();
    let at = |ms| start + std::time::Duration::from_millis(ms);
    assert_eq!(state.frame(0., start, true, 220.), (0., false));
    assert_eq!(state.frame(1., at(2), true, 220.), (0., true));
    let mid = state.frame(1., at(40), true, 220.);
    assert!(mid.0 > 0. && mid.0 < 1.);
    assert_eq!(state.frame(0., at(40), true, 220.), mid);
    assert_eq!(state.frame(0., at(260), true, 220.), (0., false));
    assert_eq!(state.frame(1., at(270), false, 220.), (1., false));

    let mut hover = Hover::default();
    let target = Action::Pending;
    hover.update(Some(target), start, true);
    hover.update(Some(target), at(18), true);
    let reached = hover.amount(target);
    assert!(reached > 0. && reached < 1.);
    hover.update(None, at(19), true);
    assert_eq!(hover.amount(target), reached);
    hover.update(None, at(42), true);
    let retreat = hover.amount(target);
    assert!(retreat < reached);
    hover.update(Some(target), at(43), true);
    assert_eq!(hover.amount(target), retreat);
    assert!(!hover.update(Some(target), at(200), true));
    let mut menu = Appearance::default();
    assert_eq!(menu.open(true, true, start, 0.13), Some(0.));
    assert!(menu
        .open(true, true, at(55), 0.13)
        .is_some_and(|v| v > 0. && v < 1.));
    assert_eq!(menu.open(true, true, at(130), 0.13), None);
    assert_eq!(menu.open(true, true, at(300), 0.13), None);
    menu.open(false, true, at(310), 0.13);
    assert_eq!(menu.open(true, false, at(320), 0.13), None);
    // Re-enabling system animation cannot restart an already open panel.
    assert_eq!(menu.open(true, true, at(335), 0.13), None);
    assert_eq!(menu.menu(Some(1), true, at(360)), Some(0.));
    assert!(menu.menu(Some(1), true, at(400)).is_some_and(|x| x > 0.));
    assert_eq!(menu.menu(Some(2), true, at(402)), Some(0.));
    assert_eq!(menu.menu(None, true, at(403)), None);
    let mut controls = Controls::default();
    let rect = r(0., 0., 120., 72.);
    controls.areas = vec![
        (Action::ClosePanel, rect),
        (Action::PanelBody, rect),
        (Action::Choice(0), rect),
        (Action::Choice(1), rect),
    ];
    assert_eq!(controls.tab(false), Some(Action::Choice(0)));
    assert_eq!(controls.tab(true), Some(Action::Choice(1)));
    controls.areas.truncate(2);
    assert_eq!(controls.tab(false), None);
}
#[test]
fn wheel_retargets_the_new_row_after_layout_without_new_mouse_input() {
    let mut controls = Controls::default();
    let rect = r(0., 0., 130., 40.);
    controls.hot = Some(Action::Choice(0));
    controls.after_wheel(20., 16.);
    assert_eq!(controls.hot, None);
    controls.areas = vec![(Action::Choice(1), rect)];
    assert!(controls.resolve_wheel_hover(true));
    assert_eq!(controls.hot, Some(Action::Choice(1)));
    assert!(!controls.resolve_wheel_hover(true));
    controls.after_wheel(12., 52.);
    assert!(!controls.resolve_wheel_hover(true));
    assert_eq!(controls.hot, None);
}
/// Only the two rows participating in a pointer transition need state.
#[derive(Default)]
pub(super) struct Hover {
    from: Option<Action>,
    to: Option<Action>,
    start: Option<Instant>,
    incoming: f32,
    outgoing: f32,
    progress: f32,
}
impl Hover {
    fn update(&mut self, hot: Option<Action>, now: Instant, motion: bool) -> bool {
        if hot != self.to {
            // Reversing before a 140 ms fade has finished must start at
            // the last painted alpha, even when the cursor crosses a gap.
            let incoming = hot.map_or(0., |a| self.amount(a));
            let old = [self.to, self.from]
                .into_iter()
                .flatten()
                .filter(|a| Some(*a) != hot)
                .map(|a| (a, self.amount(a)))
                .max_by(|a, b| a.1.total_cmp(&b.1));
            self.from = old.map(|v| v.0);
            self.outgoing = old.map_or(0., |v| v.1);
            self.incoming = incoming;
            self.to = hot;
            self.start = motion.then_some(now);
        }
        if let Some(start) = self.start.filter(|_| motion) {
            let elapsed = now.saturating_duration_since(start).as_secs_f64() / 0.14;
            if elapsed < 1. {
                self.progress = mori_workspace_ease_v1(0, elapsed) as f32;
                return true;
            }
        }
        self.progress = 1.;
        self.from = None;
        self.start = None;
        false
    }
    fn amount(&self, a: Action) -> f32 {
        if self.to == Some(a) {
            self.incoming + (1. - self.incoming) * self.progress
        } else if self.from == Some(a) {
            self.outgoing * (1. - self.progress)
        } else {
            0.
        }
    }
}
#[derive(Default)]
pub(super) struct Appearance {
    showing: bool,
    started: Option<Instant>,
    owner: Option<u64>,
}
impl Appearance {
    pub fn menu(&mut self, owner: Option<u64>, motion: bool, now: Instant) -> Option<f32> {
        if owner != self.owner {
            self.owner = owner;
            self.showing = false;
        }
        self.open(owner.is_some(), motion, now, 0.105)
    }
    pub fn open(&mut self, visible: bool, motion: bool, now: Instant, seconds: f64) -> Option<f32> {
        if !visible || !motion {
            self.showing = visible;
            self.started = None;
            return None;
        }
        if !self.showing {
            self.showing = true;
            self.started = Some(now)
        }
        let t = now.saturating_duration_since(self.started?).as_secs_f64() / seconds;
        if t >= 1. {
            self.started = None;
            return None;
        }
        Some(mori_workspace_ease_v1(0, t) as f32)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ExcerptSource {
    History(usize),
    Document,
}
#[derive(Default)]
pub(super) struct Controls {
    hover: Hover,
    row_hover: Hover,
    // There is only one pointer. A single short release tail is enough for
    // every button, even a grid of hundreds of files.
    pressed: Option<Action>,
    released: Option<Instant>,
    pressure: f32,
    segments: SegmentMotion,
    pub todo_motion: super::pages::TodoMotion,
    pub placements: crate::placement::Placement,
    pub wheel_pointer: Option<(f32, f32)>,
    pub areas: Vec<(Action, R)>,
    // Keep keyboard order and reader navigation while a row action fades
    // out. Hidden icons must never be live mouse targets.
    pub focus_only: Vec<Action>,
    // Hover-only bounds retain the reserved actions gutter without making
    // invisible buttons, gaps, or dividers act as copy/open targets.
    pub record_rows: Vec<(Action, R)>,
    pub hot: Option<Action>,
    pub down: Option<Action>,
    pub focus: Option<Action>,
    pub task_file_status: &'static str,
    pub edit: Option<R>,
    pub edit_tint: Option<u32>,
    pub edit_hint: Option<&'static str>,
    pub excerpt: Option<(ExcerptSource, R, R)>,
    pub max_scroll: f32,
    pub scrollbar: scrollbar::Scrollbar,
    pub rail_bar: scrollbar::Scrollbar,
    pub rail_view: Option<(R, f32)>,
    pub label_edit: Option<R>,
    pub drag: Option<super::editing::TaskDrag>,
    pub task_list: Option<R>,
    pub task_lines: Vec<(usize, crate::graphics::TaskLine)>,
    pub calendar_trigger: Option<R>,
    pub calendar_overlay: Option<R>,
}
impl Controls {
    pub fn segment_moving(&self) -> bool {
        self.segments.moving
    }
    pub fn animate_hover(&mut self, now: Instant, motion: bool) -> bool {
        self.segments.begin(now, motion);
        if let Some(action) = self.down {
            self.pressed = Some(action);
            self.released = None;
            self.pressure = 1.;
        } else if motion && self.pressed.is_some() && self.hot == self.pressed {
            let start = *self.released.get_or_insert(now);
            let t = (now.saturating_duration_since(start).as_secs_f32() / 0.105).min(1.);
            self.pressure = (1. - t) * (1. - t);
            if t >= 1. {
                self.pressed = None;
                self.released = None;
            }
        } else {
            self.pressed = None;
            self.released = None;
            self.pressure = 0.;
        }
        let row = if self.record_rows.is_empty() {
            super::editing::row_index(self.hot).map(Action::Revise)
        } else {
            self.hot.and_then(super::records::hover_row)
        };
        self.hover.update(self.hot, now, motion)
            | self.row_hover.update(row, now, motion)
            | self.released.is_some()
    }
    pub fn hover_level(&self, action: Action) -> f32 {
        self.hover.amount(action)
    }
    pub fn record_hover(&self, key: Action) -> f32 {
        if [self.focus, self.down]
            .into_iter()
            .flatten()
            .any(|a| super::records::hover_row(a) == Some(key))
        {
            return 1.;
        }
        self.row_hover.amount(key)
    }
    pub fn task_hover(&self, index: usize) -> f32 {
        let here = |a| super::editing::row_index(a) == Some(index);
        if here(self.focus) || here(self.down) {
            return 1.;
        }
        self.row_hover.amount(Action::Revise(index))
    }
    pub fn pick(&self, x: f32, y: f32) -> Option<Action> {
        self.areas
            .iter()
            .rev()
            .find(|(a, b)| b.contains(x, y) && !self.focus_only.contains(a))
            .map(|a| a.0)
    }
    pub fn after_wheel(&mut self, x: f32, y: f32) {
        self.pressed = None;
        self.released = None;
        self.hot = None;
        self.hover = Default::default();
        self.row_hover = Default::default();
        self.wheel_pointer = Some((x, y));
    }
    pub fn resolve_wheel_hover(&mut self, allow_rows: bool) -> bool {
        let Some((x, y)) = self.wheel_pointer.take() else {
            return false;
        };
        if self.down.is_some() || self.drag.is_some() {
            return false;
        }
        self.scrollbar.hover = self.scrollbar.over_thumb(x, y);
        self.rail_bar.hover = self.rail_bar.over_thumb(x, y);
        if self.scrollbar.hover || self.rail_bar.hover {
            return true;
        }
        self.hot = self.pick(x, y).or_else(|| {
            if !allow_rows {
                return None;
            }
            self.record_rows
                .iter()
                .find(|(_, b)| b.contains(x, y))
                .map(|v| v.0)
        });
        self.hot.is_some()
    }
    pub fn tab(&mut self, reverse: bool) -> Option<Action> {
        let n = self.areas.len();
        if n == 0 {
            return None;
        }
        // The backdrop is a mouse dismissal target. Tab reaches a real
        // command (including the visible close button), never the backdrop.
        let eligible = |idx: usize| {
            !matches!(self.areas[idx].0, Action::PanelBody)
                && !(idx == 0 && self.areas[idx].0 == Action::ClosePanel)
        };
        let mut i = (0..n)
            .find(|&j| eligible(j) && Some(self.areas[j].0) == self.focus)
            .unwrap_or(if reverse { 0 } else { n - 1 });
        self.focus = (0..n).find_map(|_| {
            i = if reverse {
                (i + n - 1) % n
            } else {
                (i + 1) % n
            };
            eligible(i).then_some(self.areas[i].0)
        });
        self.focus
    }
}

#[derive(Clone, Copy)]
pub(super) struct Colors {
    pub dark: bool,
    pub canvas: u32,
    pub paper: u32,
    pub ink: u32,
    pub muted: u32,
    pub line: u32,
    pub soft: u32,
    pub action: u32,
    pub selected: u32,
    pub accent: u32,
    pub danger: u32,
}
impl Colors {
    /// Supporting text on Windows has more contrast than inactive icons.
    pub fn supporting(self) -> u32 {
        blend(self.muted, self.ink, 0.18)
    }
    fn between(self, to: Self, t: f32) -> Self {
        if t >= 1. {
            return to;
        }
        if t <= 0. {
            return self;
        }
        Self {
            dark: if t > 0.5 { to.dark } else { self.dark },
            canvas: blend(self.canvas, to.canvas, t),
            paper: blend(self.paper, to.paper, t),
            ink: blend(self.ink, to.ink, t),
            muted: blend(self.muted, to.muted, t),
            line: blend(self.line, to.line, t),
            soft: blend(self.soft, to.soft, t),
            action: blend(self.action, to.action, t),
            selected: blend(self.selected, to.selected, t),
            accent: blend(self.accent, to.accent, t),
            danger: blend(self.danger, to.danger, t),
        }
    }
    pub fn new(dark: bool) -> Self {
        if dark {
            Self {
                dark,
                canvas: 0x0a0a0c,
                paper: 0x111114,
                ink: 0xf4f4f6,
                muted: 0x9e9ea8,
                line: 0x242429,
                soft: 0x18181d,
                action: 0x6da3ff,
                selected: 0x182338,
                accent: 0x2d68df,
                danger: 0xff9898,
            }
        } else {
            Self {
                dark,
                canvas: 0xf2f5fa,
                paper: 0xffffff,
                ink: 0x1d2a42,
                muted: 0x58657a,
                line: 0xdce3ee,
                soft: 0xe8eef6,
                action: 0x2459bd,
                selected: 0xe6efff,
                accent: 0x2d68df,
                danger: 0xb52433,
            }
        }
    }
}

/// Retarget a running curve at the last visible value on rapid toggles.
#[derive(Default)]
pub(super) struct Transition(Option<(f32, f32, Instant)>);
impl Transition {
    pub fn frame(&mut self, target: f32, now: Instant, motion: bool, millis: f64) -> (f32, bool) {
        self.animate(target, now, motion, millis, false)
    }
    pub(super) fn animate(
        &mut self,
        target: f32,
        now: Instant,
        motion: bool,
        millis: f64,
        spring: bool,
    ) -> (f32, bool) {
        if motion {
            if let Some((from, to, start)) = self.0 {
                if from == to && target == to {
                    return (to, false);
                }
                let t = now.saturating_duration_since(start).as_secs_f64() * 1000. / millis;
                let current = if t >= 1. {
                    to
                } else {
                    from + (to - from) * mori_workspace_ease_v1(spring as u32, t) as f32
                };
                if to != target {
                    self.0 = Some((current, target, now));
                    return (current, current != target);
                }
                if t < 1. {
                    return (current, true);
                }
            }
        }
        self.0 = Some((target, target, now));
        (target, false)
    }
    pub fn palette(&mut self, dark: bool, now: Instant, motion: bool) -> (Colors, bool) {
        let (t, animating) = self.frame(u8::from(dark) as f32, now, motion, 220.);
        let colors = if animating {
            Colors::new(false).between(Colors::new(true), t)
        } else {
            Colors::new(dark)
        };
        (colors, animating)
    }
}
/// A view contains at most one horizontal segmented picker. Discard its
/// position when the picker disappears or a different screen takes over.
#[derive(Default)]
struct SegmentMotion {
    owner: Option<Action>,
    position: Transition,
    captions: [Transition; 4],
    current: Option<Instant>,
    enabled: bool,
    shown: bool,
    moving: bool,
}
impl SegmentMotion {
    fn begin(&mut self, now: Instant, motion: bool) {
        if !self.shown {
            self.owner = None;
        }
        self.current = Some(now);
        self.enabled = motion;
        self.shown = false;
        self.moving = false;
    }
    fn resolve(
        &mut self,
        owner: Action,
        selected: usize,
        count: usize,
        duration: f64,
    ) -> (f32, [f32; 4]) {
        let now = self.current.unwrap_or_else(Instant::now);
        let animate = self.enabled && self.owner == Some(owner);
        self.shown = true;
        self.owner = Some(owner);
        let (value, active) = self.position.frame(selected as f32, now, animate, duration);
        self.moving = active;
        let mut labels = [0.; 4];
        for (i, label) in labels.iter_mut().take(count).enumerate() {
            let (level, moving) =
                self.captions[i].frame(if i == selected { 1. } else { 0. }, now, animate, 140.);
            *label = level;
            self.moving |= moving;
        }
        (value, labels)
    }
}

#[derive(Default)]
struct TabMotion {
    page: Option<Page>,
    icon: Transition,
    press: Transition,
    selected: Transition,
}

#[test]
fn pressure_settles_and_wrapped_navigation_never_crosses_other_rows() {
    let mut controls = Controls::default();
    let now = Instant::now();
    let page = Action::Page(Page::Devices);
    controls.hot = Some(page);
    controls.down = Some(page);
    controls.animate_hover(now, true);
    controls.down = None;
    let at = |ms| now + std::time::Duration::from_millis(ms);
    assert!(controls.animate_hover(at(10), true));
    controls.animate_hover(at(60), true);
    assert!(controls.pressure > 0. && controls.pressure < 1.);
    assert!(!controls.animate_hover(at(200), true));
    assert_eq!(controls.pressure, 0.);
    let mut nav = Indicator::default();
    let left = r(50., 40., 72., 38.);
    let other = r(290., 82., 84., 38.);
    nav.position(left, 420., true, now);
    let (start, moving) = nav.position(other, 420., true, at(1));
    assert!(moving && start.y == other.y && start.x >= other.x);
    assert_eq!(nav.position(other, 420., true, at(260)), (other, false));
    assert_eq!(nav.position(left, 420., false, at(300)), (left, false));
}
#[test]
fn navigation_icons_render_in_both_states_at_desktop_scales() {
    let order = [
        Page::Todo,
        Page::Clipboard,
        Page::Favorites,
        Page::Devices,
        Page::Disk,
        Page::Settings,
    ];
    for dpi in [100, 125, 150, 200] {
        let scale = dpi as f32 / 100.;
        let (w, h) = (640 * dpi / 100, 112 * dpi / 100);
        let mut canvas = Canvas::new(w, h, scale, &crate::data::fonts()).unwrap();
        let mut strip = Vec::new();
        let mut motion = Indicator::default();
        for (page, dark) in [
            (Page::Todo, false),
            (Page::Devices, false),
            (Page::Devices, true),
        ] {
            let colors = Colors::new(dark);
            canvas.start(colors.canvas);
            let mut controls = Controls::default();
            Ui {
                c: &mut canvas,
                p: colors,
                inputs: &mut controls,
            }
            .header(640., &order, page, &mut motion, false, Instant::now());
            assert!(canvas.finish());
            let raw = canvas.snapshot().unwrap();
            for tab in order {
                let b = controls
                    .areas
                    .iter()
                    .find(|(a, _)| *a == Action::Page(tab))
                    .unwrap()
                    .1;
                let (cx, cy) = (b.x + 20., b.mid().1);
                let start = ((cy - 10.) * scale) as usize;
                let left = ((cx - 11.) * scale) as usize;
                let extent = (20. * scale) as usize;
                let color_rows = (start..start + extent)
                    .filter(|y| {
                        let k = (y * w as usize + left) * 4;
                        raw[k..k + extent * 4].chunks_exact(4).any(|p| {
                            let v = &p[..3];
                            v.iter().max().unwrap() - v.iter().min().unwrap() > 32
                        })
                    })
                    .count();
                assert!(color_rows > extent / 2, "{tab:?} at {dpi}%");
            }
            if std::env::var_os("MORI_DESKTOP_TEST_FRAMES").is_some() {
                for px in raw.chunks_exact(4) {
                    strip.extend([px[2], px[1], px[0]]);
                }
            }
        }
        if let Some(dir) = std::env::var_os("MORI_DESKTOP_TEST_FRAMES") {
            let f = std::fs::File::create(
                std::path::PathBuf::from(dir).join(format!("navigation-{dpi}.png")),
            )
            .unwrap();
            let mut encoder = png::Encoder::new(f, w as u32, h as u32 * 3);
            encoder.set_color(png::ColorType::Rgb);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&strip)
                .unwrap();
        }
    }
}

#[derive(Default)]
pub(super) struct Indicator {
    tabs: [TabMotion; 6],
    last: Option<(R, R, Instant)>,
    width: f32,
}
fn tween(a: R, b: R, t: f32) -> R {
    r(
        a.x + (b.x - a.x) * t,
        a.y + (b.y - a.y) * t,
        a.w + (b.w - a.w) * t,
        a.h + (b.h - a.h) * t,
    )
}
impl Indicator {
    fn position(&mut self, target: R, width: f32, motion: bool, now: Instant) -> (R, bool) {
        if motion && self.width == width {
            if let Some((from, to, start)) = self.last {
                if from == to && to == target {
                    return (target, false);
                }
                // Never send the selection through unrelated rows after a
                // narrow-window wrap or a text-scale change.
                if (to.y - target.y).abs() > 0.5 || (to.h - target.h).abs() > 0.5 {
                    let origin = r(
                        target.x + target.w * 0.05,
                        target.y,
                        target.w * 0.9,
                        target.h,
                    );
                    self.last = Some((origin, target, now));
                    return (origin, true);
                }
                let t = now.saturating_duration_since(start).as_secs_f64() / 0.22;
                let current = tween(from, to, mori_workspace_ease_v1(0, t.min(1.)) as f32);
                if to != target {
                    self.last = Some((current, target, now));
                    return (current, true);
                }
                if t >= 1. {
                    self.last = Some((target, target, now));
                    return (target, false);
                }
                return (current, from != to);
            }
        }
        self.last = Some((target, target, now));
        self.width = width;
        (target, false)
    }
}

pub(super) struct Ui<'a> {
    pub c: &'a mut Canvas,
    pub p: Colors,
    pub inputs: &'a mut Controls,
}
fn rgb(v: &[f64]) -> u32 {
    let ch = |i: usize| (v[i] * 255.).round() as u32;
    ch(0) << 16 | ch(1) << 8 | ch(2)
}
impl Ui<'_> {
    fn line(&self, x: f32, y: f32, x2: f32, y2: f32, c: u32, a: f32, weight: f32) {
        unsafe {
            self.c.brush.SetColor(&color(c, a));
            self.c.target.DrawLine(
                D2D_POINT_2F { x, y },
                D2D_POINT_2F { x: x2, y: y2 },
                &self.c.brush,
                weight,
                None,
            )
        }
    }
    pub fn layer(&self, kind: u32, b: R, radius: f32, ink: u32) {
        let p = self.p;
        let mut data = [0.; shell::BUFFER];
        data[..3].copy_from_slice(&[b.w as f64, b.h as f64, radius as f64]);
        for (slot, c) in data[4..shell::INPUT]
            .chunks_exact_mut(4)
            .zip([p.canvas, ink, p.line, p.soft, p.paper, p.accent, 0x1d2a42])
        {
            for (j, v) in slot.iter_mut().enumerate() {
                *v = if j == 3 {
                    1.
                } else {
                    ((c >> (16 - 8 * j)) & 255) as f64 / 255.
                }
            }
        }
        let n = shell::draw(kind, p.dark as u32, &mut data).max(0) as usize;
        for op in data[shell::INPUT..].chunks_exact(shell::STEP).take(n) {
            let xy = |i: usize| (b.x + op[i] as f32, b.y + op[i + 1] as f32);
            let (x, y) = xy(1);
            let (x2, y2) = xy(3);
            let bounds = r(x, y, x2 - x, y2 - y);
            let rad = op[5] as f32;
            let weight = op[6] as f32;
            let a = rgb(&op[7..]);
            let alpha = op[10] as f32;
            match op[0] as u8 {
                1 if weight > 0. => self
                    .c
                    .shadow(bounds, rad, a, alpha, weight.round() as i32, 0.),
                1 if kind == 5 && bounds.w > radius => {
                    self.c.round_a(bounds, radius, a, alpha);
                    self.c
                        .round_a(r(x + radius, y, bounds.w - radius, bounds.h), 0., a, alpha);
                }
                1 => self.c.round_a(bounds, rad, a, alpha),
                2 => {
                    let bottom = rgb(&op[11..]);
                    if weight >= 1. {
                        self.c
                            .gradient_round(bounds, rad, a, blend(a, bottom, 0.5), bottom, 0.5)
                    } else {
                        self.c
                            .gradient_round(bounds, rad, a, bottom, bottom, weight)
                    }
                }
                3 => unsafe {
                    let d = weight / 2.;
                    self.c.brush.SetColor(&color(a, alpha));
                    self.c.target.DrawRoundedRectangle(
                        &windows::Win32::Graphics::Direct2D::D2D1_ROUNDED_RECT {
                            rect: bounds.inset(d).d2d(),
                            radiusX: rad - d,
                            radiusY: rad - d,
                        },
                        &self.c.brush,
                        weight,
                        None,
                    );
                },
                4 => self.line(x, y, x2, y2, a, alpha, weight),
                5 => unsafe {
                    self.c.brush.SetColor(&color(a, alpha));
                    self.c
                        .target
                        .DrawRectangle(&bounds.d2d(), &self.c.brush, weight, None)
                },
                6 => {
                    for i in (1..9).step_by(2) {
                        let (x, y) = xy(i);
                        let (x2, y2) = xy(i + 2);
                        self.line(x, y, x2, y2, rgb(&op[11..]), op[14] as f32, op[15] as f32);
                    }
                }
                _ => {}
            }
        }
    }
    pub fn hit(&mut self, a: Action, b: R, radius: f32) {
        let f = &mut self.inputs;
        f.areas.push((a, b));
        let hovered = f.hover.amount(a);
        let pressure = if f.down == Some(a) {
            1.
        } else if f.pressed == Some(a) {
            f.pressure
        } else {
            0.
        };
        let hover = if matches!(a, Action::Revise(_)) {
            0.
        } else {
            0.055 * hovered
        };
        if pressure > 0. || hover > 0. {
            self.c
                .round_a(b, radius, self.p.ink, hover + (0.11 - hover) * pressure)
        }
        if f.focus == Some(a) {
            self.c.rim(b, radius, self.p.action, 1.);
        }
    }
    pub fn button(&mut self, b: R, a: Action, s: &str, active: bool) {
        if active {
            self.c.round(b, 8., self.p.selected)
        }
        self.hit(a, b, 8.);
        self.c.center(
            b,
            s,
            14.,
            if active { 600 } else { 500 },
            if active { self.p.action } else { self.p.ink },
        )
    }
    /// Shared heading, side row and segmented controls used by the workspace.
    /// Keep hit rectangles in the same coordinate system as the painted text.
    pub fn rail_title_h(&self) -> f32 {
        (22. * self.c.text_scale()).round() + 14.
    }
    pub fn title_h(&self, width: f32) -> f32 {
        let scale = self.c.text_scale();
        if width / scale < 560. {
            56f32.max((25. * scale).round() + 20.)
        } else {
            70f32.max((30. * scale).round() + 20.)
        }
    }
    pub fn heading(&mut self, b: R, label: &str, count: Option<String>) -> f32 {
        let width = self
            .c
            .heading(b, label, if b.h < 42. { 20. } else { 23. }, self.p.ink);
        if let Some(count) = count {
            self.c.text(
                r(b.x + width + 12., b.y, (b.w - width - 12.).max(1.), b.h),
                &count,
                14.,
                400,
                self.p.supporting(),
            );
        }
        b.x + width
    }
    pub fn separator(&self, b: R) {
        let (ink, opacity) = if self.p.dark {
            (0xffffff, 0.065)
        } else {
            (self.p.line, 0.65)
        };
        self.c
            .separator(r(b.x, b.y + 0.125, b.w, 0.75), ink, opacity)
    }
    pub fn choice(&mut self, b: R, action: Action, text: &str, icon: &str, selected: bool) {
        let history = matches!(action, Action::Record(super::records::Button::Type(_)));
        let rail = !history && b.h >= 38. && b.w >= 145.;
        let radius = if rail || history { 9. } else { 8. };
        if selected {
            self.c.round(b, radius, self.p.selected)
        }
        self.hit(action, b, radius);
        let ink = if selected { self.p.action } else { self.p.ink };
        let compact = b.w < 145. && !icon.is_empty() && self.c.measure(text, 14., 500) + 48. > b.w;
        let pad = if icon.is_empty() {
            10.
        } else {
            let tint = (!icon.contains(':') || icon.starts_with("material:"))
                .then_some(if selected { ink } else { self.p.muted });
            self.c.icon(
                icon,
                b.x + if compact {
                    15.
                } else if rail {
                    21.5
                } else if history {
                    20.
                } else {
                    19.
                },
                b.mid().1,
                if tint.is_some() {
                    if rail {
                        18.
                    } else {
                        16.
                    }
                } else if rail && !matches!(action, Action::Record(_)) {
                    21.
                } else if rail || history {
                    20.
                } else {
                    19.
                },
                tint,
            );
            if compact {
                30.
            } else if rail {
                42.
            } else if history {
                41.
            } else {
                39.
            }
        };
        self.c.text(
            r(
                b.x + pad,
                b.y,
                b.w - pad - if compact { 3. } else { 8. },
                b.h,
            ),
            text,
            if compact { 13. } else { 14. },
            if selected {
                600
            } else if rail || history {
                500
            } else {
                400
            },
            ink,
        );
    }
    pub fn mark(&mut self, b: R, action: Action, icon: &str, size: f32, tint: u32) {
        self.hit(action, b, 7.);
        self.c.icon(icon, b.mid().0, b.mid().1, size, Some(tint))
    }
    pub fn chevron(&mut self, b: R, up: bool, ink: u32) {
        let (x, y) = b.mid();
        let lift = if up { -1.7 } else { 1.7 };
        self.c.stroke((x - 3.6, y - lift), (x, y + lift), 1.45, ink);
        self.c.stroke((x, y + lift), (x + 3.6, y - lift), 1.45, ink);
    }
    /// The native text control occupies only the editable part of the field.
    pub fn search(
        &mut self,
        b: R,
        hint: &'static str,
        focused: bool,
        clear: Option<Action>,
        feedback: Option<&str>,
    ) {
        self.search_icon(b, hint, focused, clear, feedback, false)
    }
    pub fn search_icon(
        &mut self,
        b: R,
        hint: &'static str,
        focused: bool,
        clear: Option<Action>,
        feedback: Option<&str>,
        filter: bool,
    ) {
        let p = self.p;
        let fill = if filter {
            blend(p.paper, p.canvas, 0.64)
        } else if focused {
            p.paper
        } else {
            blend(p.paper, p.soft, if p.dark { 0.65 } else { 0.71 })
        };
        let border = if focused {
            p.accent
        } else if p.dark {
            blend(fill, 0xffffff, 0.10)
        } else {
            blend(fill, p.line, 0.82)
        };
        self.c.round(b, 10., fill);
        self.c.rim(b, 10., border, 1.);
        let pad = if filter {
            self.c.material(
                "filter_alt_outlined",
                b.x + 16.,
                b.mid().1,
                16.,
                p.supporting(),
            );
            36.
        } else {
            self.c.material(
                "search_rounded",
                b.x + 20.,
                b.mid().1,
                19.,
                if focused || clear.is_some() {
                    p.action
                } else {
                    p.muted
                },
            );
            43.
        };
        let right = if clear.is_some() { 39. } else { 11. };
        let h = (20. * self.c.text_scale()).round().max(22.).min(b.h);
        let mut field = r(
            b.x + pad,
            b.mid().1 - h * 0.5,
            (b.w - pad - right).max(2.),
            h,
        );
        if let Some(msg) = feedback {
            let w = self.c.measure(msg, 12., 500).ceil() + 12.;
            if field.w > w + 60. {
                field.w -= w;
                self.c.text(
                    r(field.x + field.w + 8., b.y, w - 6., b.h),
                    msg,
                    12.,
                    500,
                    p.action,
                );
            }
        }
        self.inputs.edit = Some(field);
        self.inputs.edit_tint = Some(fill);
        self.inputs.edit_hint = Some(hint);
        self.inputs.areas.push((Action::Edit, b));
        // In compact layouts the trailing cross also collapses an empty
        // search. Its presence alone does not imply text in the native edit.
        let empty = matches!(
            clear,
            None | Some(
                Action::Files(super::files::Button::Search)
                    | Action::Shots(super::history::Button::Search)
            )
        );
        if !focused && empty {
            self.c.text(
                field.offset(0., if filter { 0. } else { -2. }),
                hint,
                14.,
                400,
                p.muted,
            )
        }
        if let Some(action) = clear {
            self.mark(
                r(b.x + b.w - 37., b.mid().1 - 18., 36., 36.),
                action,
                "close",
                17.,
                p.muted,
            )
        }
    }
    pub fn history_switch_width(&self, available: f32) -> f32 {
        let scale = self.c.text_scale();
        let label = 26. * scale;
        let gap = 8. - 4. * (scale * 13. / 14. - 1.).clamp(0., 1.);
        (2. * (label + gap + 14.5 + 24.))
            .max(153.)
            .min(available.max(1.))
    }
    pub fn history_switch(&mut self, b: R, images: bool) {
        let p = self.p;
        let width = b.w * 0.5;
        let base = if p.dark {
            0x131317
        } else {
            blend(p.soft, p.ink, 0.025)
        };
        let line = if p.dark {
            blend(base, 0xffffff, 0.10)
        } else {
            blend(p.paper, p.line, 0.68)
        };
        self.c.round(b, 9., base);
        for (i, (name, key)) in [("文字", "command:clipboard"), ("图片", "feature:library")]
            .iter()
            .enumerate()
        {
            let v = r(b.x + i as f32 * width, b.y, width, b.h);
            let selected = images == (i == 1);
            if selected {
                self.c.clip(v);
                self.c.round(b, 9., if p.dark { 0x25252e } else { p.paper });
                self.c.pop();
            } else {
                self.hit(Action::Shots(super::history::Button::Switch), v, 9.);
            }
            let scale = self.c.text_scale();
            let gap = 8. - 4. * (scale * 13. / 14. - 1.).clamp(0., 1.);
            let label = 26. * scale;
            let icon_x = v.mid().0 - label * 0.5 - gap + 2.;
            let show_icon = v.w >= label + gap + 17.;
            let start = if show_icon {
                self.c.icon(key, icon_x, v.mid().1, 14.5, None);
                icon_x + 7.25 + gap
            } else {
                v.mid().0 - label.min(v.w) * 0.5
            };
            self.c.text(
                r(start, v.y, (label + 2.).min(v.x + v.w - start), v.h),
                name,
                13.,
                if selected { 600 } else { 500 },
                if selected { p.ink } else { p.muted },
            );
        }
        self.c.rim(b, 9., line, 0.75);
        self.line(
            b.mid().0,
            b.y + 0.75,
            b.mid().0,
            b.y + b.h - 0.75,
            line,
            1.,
            0.75,
        );
    }
    /// Paint the track and exactly one moving plate behind every label.
    /// Pointer rectangles always belong to the final destinations.
    pub fn segmented<const N: usize>(
        &mut self,
        b: R,
        inset: f32,
        items: [(Action, &str); N],
        selected: usize,
        enabled: bool,
    ) {
        debug_assert!(N > 0 && N <= 4 && selected < N);
        let p = self.p;
        let filter = matches!(items[0].0, Action::Record(_));
        let duration = if filter { 180. } else { 220. };
        let (pos, levels) = self
            .inputs
            .segments
            .resolve(items[0].0, selected, N, duration);
        let base = if p.dark {
            0x131317
        } else if filter {
            0xedf1f7
        } else {
            blend(p.soft, p.ink, 0.028)
        };
        let edge = if p.dark {
            blend(base, 0xffffff, 0.08)
        } else {
            blend(base, p.line, if filter { 0.82 } else { 0.68 })
        };
        self.c.round(b, 10., base);
        self.c
            .stroke_round(b, 10., edge, if filter { 1. } else { 0.75 });
        let width = ((b.w - 2. * inset) / N as f32).max(1.);
        let slot = |index: f32| {
            r(
                b.x + inset + index * width,
                b.y + inset,
                width,
                (b.h - 2. * inset).max(1.),
            )
        };
        let mark = slot(pos);
        let fill = if p.dark { 0x25252e } else { p.paper };
        let shade = if p.dark { 0 } else { 0x101827 };
        self.c.shadow(
            mark,
            7.5,
            shade,
            if p.dark { 0.36 } else { 0.075 },
            if p.dark { 10 } else { 8 },
            2.,
        );
        self.c
            .shadow(mark, 7.5, shade, if p.dark { 0.22 } else { 0.05 }, 2, 1.);
        self.c.round(mark, 7.5, fill);
        let outline = if p.dark {
            blend(fill, 0xffffff, 0.10)
        } else if filter {
            blend(fill, p.line, 0.65)
        } else {
            blend(fill, p.ink, 0.05)
        };
        self.c.stroke_round(mark, 7.5, outline, 0.75);
        for (i, (action, label)) in items.iter().enumerate() {
            let rect = slot(i as f32);
            if enabled {
                if filter {
                    self.inputs.areas.push((*action, rect));
                    if self.inputs.focus == Some(*action) {
                        self.c.rim(rect, 7.5, p.action, 1.);
                    }
                } else {
                    self.hit(*action, rect, 7.5);
                }
            }
            let normal = if filter {
                blend(base, p.supporting(), 0.86)
            } else {
                p.muted
            };
            let idle = if filter && enabled {
                blend(
                    normal,
                    blend(base, p.ink, 0.85),
                    self.inputs.hover_level(*action),
                )
            } else {
                normal
            };
            self.c.center(
                rect,
                label,
                if filter { 13. } else { 13.5 },
                if levels[i] >= 0.5 { 600 } else { 500 },
                blend(idle, p.ink, levels[i]),
            );
        }
    }
    pub fn primary(&mut self, b: R, action: Action, label: &str, icon: &str, enabled: bool) {
        let p = self.p;
        self.c.round(b, 8., if enabled { p.accent } else { p.soft });
        if enabled {
            self.hit(action, b, 8.)
        }
        let ink = if enabled { 0xffffff } else { p.muted };
        let width = self.c.measure(label, 14., 600).ceil();
        let x = if width + 32. <= b.w && !icon.is_empty() {
            self.c
                .icon(icon, b.mid().0 - width / 2. - 4., b.mid().1, 17., Some(ink));
            10.
        } else {
            0.
        };
        self.c.center(
            r(b.x + 2. * x, b.y, b.w - 2. * x, b.h),
            label,
            14.,
            600,
            ink,
        );
    }
    pub fn caption(&mut self, w: f32, caption: (bool, i32, bool)) {
        for (i, kind) in [6, if caption.0 { 8 } else { 7 }, 9]
            .into_iter()
            .enumerate()
        {
            let bw = crate::chrome::BUTTON as f32;
            let b = r(
                w - bw * (3 - i) as f32,
                0.,
                bw,
                crate::chrome::HEIGHT as f32,
            );
            let hover = caption.1 == (i + 1) as i32;
            if hover {
                if i == 2 {
                    self.c
                        .round_a(b, 0., 0xc42b1c, if caption.2 { 0.85 } else { 1. })
                } else {
                    self.c
                        .round_a(b, 0., self.p.ink, if caption.2 { 0.13 } else { 0.075 })
                }
            }
            let (x, y) = b.mid();
            self.layer(
                kind,
                r(x - 6., y - 6., 12., 12.),
                0.,
                if hover && i == 2 {
                    0xffffff
                } else {
                    self.p.ink
                },
            )
        }
    }
    pub fn header(
        &mut self,
        w: f32,
        order: &[Page],
        selected: Page,
        indicator: &mut Indicator,
        motion: bool,
        now: Instant,
    ) -> (f32, bool) {
        let mut data = [0.; 24];
        let mut label_widths = [0.; 6];
        data[0] = w as f64;
        let scale = self.c.text_scale();
        for (i, page) in order.iter().enumerate() {
            let width = self.c.measure(title(*page).0, 14., 600);
            label_widths[i] = if scale == 1. { width.ceil() } else { width };
            data[6 + 3 * i] = label_widths[i] as f64;
            data[7 + 3 * i] = (20. * scale).round() as f64;
        }
        if !layout(&mut data[..6 + order.len() * 3], false, false) {
            return (32., false);
        }
        let width = data[0] as f32;
        let h = data[1] as f32;
        let nav = r(
            (w - width - 8.) / 2.,
            38.,
            width + 8.,
            (h + 4.) * data[2] as f32 + 4.,
        );
        self.layer(2, nav, 24., self.p.ink);
        let slot = |i: usize| {
            let d = &data[6 + 3 * i..];
            r(
                nav.x + 4. + d[0] as f32,
                nav.y + 4. + d[1] as f32,
                d[2] as f32,
                h,
            )
        };
        let index = order
            .iter()
            .position(|x| *x == selected)
            .unwrap_or_default();
        let (pill, mut animating) = indicator.position(slot(index), w, motion, now);
        self.layer(3, pill, 20., self.p.ink);
        for (i, page) in order.iter().enumerate() {
            let b = slot(i);
            let a = Action::Page(*page);
            let chosen = *page == selected;
            self.hit(a, b, 20.);
            let (label, icon) = title(*page);
            let state = &mut indicator.tabs[i];
            let moving = motion && state.page == Some(*page);
            state.page = Some(*page);
            let hovered = self.inputs.hot == Some(a);
            let held = motion && self.inputs.down == Some(a);
            let (scale, icon_animating) = state.icon.animate(
                if chosen {
                    1.02
                } else if hovered {
                    1.
                } else {
                    0.95
                },
                now,
                moving,
                180.,
                true,
            );
            let (press, pressing) =
                state
                    .press
                    .frame(if held { 0.97 } else { 1. }, now, moving, 100.);
            let (mix, selecting) = state
                .selected
                .frame(u8::from(chosen) as f32, now, moving, 140.);
            animating |= pressing || icon_animating || selecting;
            let active = blend(self.p.supporting(), self.p.ink, self.inputs.hover.amount(a));
            let ink = blend(active, self.p.action, mix);
            // Keep text on its original baseline and physical pixel grid.
            // Only the icon compresses on press, always around its own centre.
            let mut text = b;
            if data[3] != 2. {
                let width = label_widths[i];
                let x = b.x + (b.w - width - 27.) * 0.5;
                self.c.nav_icon(
                    icon,
                    x + 10.,
                    b.mid().1,
                    20. * scale * press,
                    !chosen && !hovered,
                    icon_animating || pressing,
                );
                text = r(x + 26.5, b.y, width + 1., b.h);
            }
            self.c
                .center(text, label, 14., if mix >= 0.5 { 600 } else { 500 }, ink);
        }
        (nav.y + nav.h + 15., animating)
    }

    pub fn sheet(&mut self, area: R, minimum: f32) -> (Option<R>, R) {
        self.sheet_body(area, minimum, true)
    }
    /// Match the text history switch, without reserving a mostly empty
    /// side column for the entire height of a photo grid.
    pub fn history_canvas(&mut self, area: R) -> (Option<R>, R) {
        self.sheet_body(area, 540., false)
    }
    fn sheet_body(&mut self, area: R, minimum: f32, sidebar: bool) -> (Option<R>, R) {
        let mut d = [0.; 16];
        d[0] = area.w as f64;
        d[1] = area.h as f64;
        d[2] = self.c.text_scale() as f64;
        shell::metrics(&mut d);
        let m = d.map(|v| v as f32);
        let paper = r(area.x + m[0], area.y + m[6], m[4], m[5]);
        self.layer(4, paper, m[12], self.p.ink);
        let inside = paper.inset(m[13]);
        let split = m[11] == 0. && m[9] >= minimum * m[10];
        let rail = if split {
            let pane = r(inside.x, inside.y, m[3], inside.h);
            if sidebar {
                self.layer(5, pane, m[12] - 1., self.p.ink);
            }
            Some(r(
                pane.x + m[2],
                pane.y + m[14],
                pane.w - 2. * m[2] - 0.8,
                pane.h - m[14] - m[15],
            ))
        } else {
            None
        };
        let x = if split && sidebar { m[3] } else { 0. };
        (
            rail,
            r(
                inside.x + x + m[1],
                inside.y + 14.,
                inside.w - x - m[1] * 2.,
                inside.h - 28.,
            ),
        )
    }
}
pub(super) fn title(page: Page) -> (&'static str, &'static str) {
    match page {
        Page::Todo => ("待办", "command:todo"),
        Page::Clipboard => ("剪贴板", "command:clipboard"),
        Page::Favorites => ("收藏夹", "command:favorites"),
        Page::Devices => ("设备", "command:mirror"),
        Page::Disk => ("磁盘", "system:storage"),
        Page::Settings => ("设置", "command:settings"),
        _ => unreachable!(),
    }
}
