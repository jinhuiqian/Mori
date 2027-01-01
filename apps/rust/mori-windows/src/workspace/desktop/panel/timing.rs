//! Native task reminder picker. The projection identity stays fixed for
//! the lifetime of the dialog, even if the calendar or the peer changes.
use super::*;
use planner::Repeat;
mod view;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum TimeButton {
    Clear,
    Repeat(Repeat),
    Field(bool),
    Value(i32, bool),
    Apply,
}
impl TimeButton {
    pub fn label(self) -> String {
        match self {
            Self::Clear => "移除提醒",
            Self::Repeat(value) => value.title(),
            Self::Field(false) => "小时",
            Self::Field(true) => "分钟",
            Self::Apply => "确定",
            Self::Value(n, minutes) => {
                return format!("{n:02}{}", if minutes { "分" } else { "时" })
            }
        }
        .into()
    }
}
#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Clock,
    Input,
}

#[derive(Clone)]
pub(super) struct Schedule {
    target: Target,
    routine: bool,
    current: i32,
    frequency: Repeat,
    draft: Option<RuleEdit>,
}
impl Schedule {
    pub(super) fn from_item(row: &Item) -> Self {
        Self {
            target: Target {
                id: row.id.clone(),
                day: row.day,
                version: row.version.clone(),
            },
            routine: row.routine,
            current: row.minute,
            frequency: row.frequency,
            draft: None,
        }
    }
    fn changed(&self, app: &App, minute: i32, frequency: Repeat) -> Option<Change> {
        if self.routine {
            let mut edit = self.draft.clone()?;
            if !edit.current(&app.plan)
                || edit.rule.version != self.target.version
                || !edit.rule.occurs(self.target.day)
            {
                return None;
            }
            edit.rule.effective = self.target.day.iso();
            edit.rule.minute = minute;
            Some(Change::Rule(edit))
        } else {
            Some(Change::Time(self.target.clone(), minute, frequency))
        }
    }
}

pub(super) struct Timing {
    schedule: Schedule,
    stage: Stage,
    frequency: Repeat,
    minute: i32,
    minutes: bool,
    dial: dial::Dial,
    tracking: Option<i32>,
    transition: Option<(Instant, (f32, f32))>,
    animating: bool,
}
impl Timing {
    fn new(schedule: Schedule, stage: Stage, minute: i32) -> Self {
        Self {
            frequency: schedule.frequency,
            schedule,
            stage,
            minute,
            minutes: false,
            dial: Default::default(),
            tracking: None,
            transition: None,
            animating: false,
        }
    }
    fn value(&self) -> i32 {
        if self.minutes {
            self.minute % 60
        } else {
            self.minute / 60
        }
    }
    fn select(&mut self, value: i32) {
        self.minute = if self.minutes {
            self.minute / 60 * 60 + value
        } else {
            value * 60 + self.minute % 60
        };
    }
    fn mode(&mut self, minutes: bool, motion: bool) {
        if minutes != self.minutes {
            self.transition = (motion && self.dial.radius > 0.)
                .then(|| (Instant::now(), self.dial.point(self.value(), self.minutes)));
            self.minutes = minutes;
        }
    }
    fn parsed(&self, text: &str) -> Option<i32> {
        let raw = text.trim();
        if raw.is_empty() || raw.len() > 16 {
            return None;
        }
        let normalized;
        let value = if raw.is_ascii() {
            raw
        } else {
            normalized = raw
                .chars()
                .map(|ch| match ch {
                    '０'..='９' => (b'0' + (ch as u32 - '０' as u32) as u8) as char,
                    '：' => ':',
                    _ => ch,
                })
                .collect::<String>();
            &normalized
        };
        if value.contains(':') {
            let (h, m) = value.split_once(':')?;
            if !(1..=2).contains(&h.len())
                || !(1..=2).contains(&m.len())
                || !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit())
            {
                return None;
            }
            return time(value).filter(|n| *n >= 0);
        }
        if !value.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let n = value.parse::<i32>().ok()?;
        if (3..=4).contains(&value.len()) {
            return (n / 100 < 24 && n % 100 < 60).then_some(n / 100 * 60 + n % 100);
        }
        if value.len() > 2 {
            return None;
        }
        if self.minutes {
            (n < 60).then_some(self.minute / 60 * 60 + n)
        } else {
            (n < 24).then_some(n * 60 + self.minute % 60)
        }
    }
}

impl App {
    pub(in super::super) fn task_time(&mut self, index: usize) {
        if let Some(row) = self.items.get(index) {
            self.open_schedule(Schedule::from_item(row))
        }
    }
    pub(super) fn rule_time(&mut self, edit: RuleEdit) {
        let day = Day::parse(&edit.rule.effective).unwrap_or(self.today);
        let minute = edit.rule.minute;
        let mut p = Panel::new("定时提醒");
        let schedule = Schedule {
            target: edit.rule.target(day),
            routine: true,
            current: minute,
            frequency: Repeat::Once,
            draft: None,
        };
        p.timing = Some(Timing::new(
            schedule,
            Stage::Clock,
            if minute < 0 { 540 } else { minute },
        ));
        p.back_rule = Some(edit);
        self.panel = Some(p);
    }
    pub(super) fn open_schedule(&mut self, mut schedule: Schedule) {
        if self.busy || self.switching || self.editing.is_some() {
            return;
        }
        if schedule.routine {
            schedule.draft = self
                .plan
                .rule(&schedule.target.id, schedule.target.day)
                .cloned()
                .map(|r| self.plan.edit_rule(r));
        }
        let mut p = Panel::new("安排时间");
        let minute = if schedule.current < 0 {
            draft::clock("").map_or(540, |v| v.1)
        } else {
            schedule.current
        };
        p.timing = Some(Timing::new(schedule, Stage::Clock, minute));
        self.panel = Some(p)
    }
    pub(super) fn time_button(&mut self, button: TimeButton) {
        use TimeButton::*;
        if self.busy || self.switching {
            return;
        }
        let Some(panel) = self.panel.as_mut() else {
            return;
        };
        let Some(clock) = panel.timing.as_mut() else {
            return;
        };
        if clock.stage == Stage::Input && !matches!(button, Clear | Value(..)) {
            let Some(value) = clock.parsed(panel.text.as_deref().unwrap_or_default()) else {
                return;
            };
            clock.minute = value;
        }
        let save = match button {
            Repeat(f) if !clock.schedule.routine => {
                clock.frequency = f;
                clock.stage = Stage::Clock;
                None
            }
            Clear if clock.schedule.current >= 0 => Some((-1, planner::Repeat::Once)),
            Field(minutes) => {
                clock.mode(minutes, self.motion);
                clock.stage = Stage::Input;
                None
            }
            Value(value, minutes)
                if clock.minutes == minutes
                    && (0..if minutes { 60 } else { 24 }).contains(&value) =>
            {
                clock.stage = Stage::Clock;
                clock.select(value);
                clock.mode(true, self.motion);
                None
            }
            Apply => Some((clock.minute, clock.frequency)),
            _ => return,
        };
        panel.text = (clock.stage == Stage::Input).then(|| format!("{:02}", clock.value()));
        if let Some((minute, frequency)) = save {
            let schedule = clock.schedule.clone();
            if let Some(mut edit) = panel.back_rule.take() {
                edit.rule.minute = minute;
                self.edit_rule(edit);
                return;
            }
            self.panel = None;
            if schedule.current == minute && schedule.frequency == frequency {
                return;
            }
            if let Some(change) = schedule.changed(self, minute, frequency) {
                self.request(Command::Plan(change))
            } else {
                self.error = Some("待办已更新，请重新安排时间。")
            }
        }
    }
}

impl Panel {
    pub fn clock_typing(&self) -> Option<bool> {
        self.timing
            .as_ref()
            .filter(|t| t.stage == Stage::Input)
            .map(|t| t.minutes)
    }
    pub fn clock_animating(&self) -> bool {
        self.timing.as_ref().is_some_and(|t| t.animating)
    }
    pub fn stop_clock_drag(&mut self) {
        if let Some(clock) = self.timing.as_mut() {
            if let Some(original) = clock.tracking.take() {
                clock.minute = original;
            }
        }
    }
    pub fn clock_pointer(&mut self, pt: (f32, f32), down: bool, up: bool, motion: bool) -> bool {
        let Some(clock) = self.timing.as_mut() else {
            return false;
        };
        if !down && clock.tracking.is_none() {
            return false;
        }
        let value = clock
            .dial
            .select(pt, clock.minutes, clock.tracking.is_some());
        if down {
            if value.is_none() {
                return false;
            }
            if clock.stage == Stage::Input {
                if let Some(value) = clock.parsed(self.text.as_deref().unwrap_or_default()) {
                    clock.minute = value;
                }
                clock.stage = Stage::Clock;
                self.text = None;
            }
            clock.tracking = Some(clock.minute);
            clock.transition = None;
        }
        if let Some(n) = value {
            clock.select(n)
        }
        if up {
            clock.tracking = None;
            clock.mode(true, motion);
        }
        true
    }
}
