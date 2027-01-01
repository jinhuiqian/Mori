//! Screen-only DTOs. Request payloads refer to stable backend identities.
//! Paths, image bytes and account history never enter this model.
use super::draft::{self, Day, Draft, Parser};
use crate::graphics::R;
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

fn field<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or_default()
}
fn flag(v: &Value, key: &str) -> bool {
    v[key].as_bool().unwrap_or(false)
}
fn count(v: &Value, key: &str) -> usize {
    v[key].as_u64().unwrap_or(0).min(i32::MAX as u64) as usize
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Picture {
    pub row: String,
    pub id: String,
    pub sha: String,
    pub added: u64,
}
pub(crate) fn automatic_picture_title(text: &str) -> bool {
    matches!(
        text.trim(),
        "" | "截图待办" | "图片" | "截图.png" | "粘贴图片.png" | "图片.png" | "待办照片.jpg"
    )
}
impl Picture {
    pub fn title(&self, text: &str) -> String {
        let text = text.trim();
        if !automatic_picture_title(text) {
            return text.to_owned();
        }
        let label = if matches!(text, "图片" | "图片.png" | "粘贴图片.png" | "待办照片.jpg")
        {
            "图片"
        } else {
            "截图"
        };
        (self.added > 0)
            .then(|| draft::local_time(self.added))
            .flatten()
            .map(|t| format!("{label} · {:02}:{:02}:{:02}", t.wHour, t.wMinute, t.wSecond))
            .unwrap_or_else(|| label.to_owned())
    }
}
#[derive(Clone, PartialEq, Eq)]
pub struct Row {
    revision: u64,
    pub key: String,
    pub id: String,
    pub item: String,
    pub kind: String,
    pub day: String,
    pub text: String,
    pub done: bool,
    pub skipped: bool,
    pub child: bool,
    pub toggle: bool,
    pub checks: usize,
    pub completed: usize,
    pub rule: String,
    pub schedule: String,
    pub minute: i32,
    pub overdue: bool,
    pub labels: Vec<String>,
    pub person: String,
    pub repeat: &'static str,
    pub pictures: Vec<Picture>,
}
impl Row {
    fn read(v: &Value, day: &str) -> Option<Self> {
        let id = field(v, "id");
        if id.is_empty() {
            return None;
        }
        let item = field(v, "item");
        let key = v["key"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("{id}/{item}"));
        let kind = v["kind"].as_str().unwrap_or("item");
        let pictures = v["images"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| {
                let id = field(p, "id");
                let sha = field(p, "sha");
                if id.is_empty() || sha.is_empty() || v["key"].as_str().is_none() {
                    return None;
                }
                Some(Picture {
                    row: key.clone(),
                    id: id.into(),
                    sha: sha.into(),
                    added: p["addedAt"].as_u64().unwrap_or(0),
                })
            })
            .collect();
        let labels = v["labels"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(str::to_owned)
            .collect();
        let repeat = match field(v, "repeat") {
            "daily" => "每天",
            "weekdays" => "工作日",
            "weekly" => "每周",
            "routine" => "固定",
            _ => "",
        };
        let skipped = flag(v, "skipped");
        Some(Self {
            revision: v["rowRevision"].as_u64().unwrap_or(0),
            key,
            id: id.into(),
            item: item.into(),
            kind: kind.into(),
            day: v["day"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(day)
                .into(),
            text: field(v, "text").into(),
            done: flag(v, "done"),
            skipped,
            child: kind == "check" || count(v, "depth") == 1,
            toggle: flag(v, "canToggle") && !skipped,
            checks: count(v, "checksTotal"),
            completed: count(v, "checksDone"),
            rule: field(v, "ruleKey").into(),
            schedule: field(v, "scheduleKey").into(),
            minute: v["minute"]
                .as_i64()
                .filter(|n| (0..1440).contains(n))
                .unwrap_or(-1) as i32,
            overdue: field(v, "group") == "overdue",
            labels,
            person: field(v, "relatedPerson").trim().into(),
            repeat,
            pictures,
        })
    }
    pub fn picture_only(&self) -> bool {
        !self.pictures.is_empty() && automatic_picture_title(&self.text)
    }
    pub fn title(&self) -> String {
        if self.picture_only() {
            self.pictures[0].title(&self.text)
        } else {
            self.text.clone()
        }
    }
    pub fn facts(&self, day: &str) -> String {
        let clock = draft::minute(self.minute);
        if self.overdue {
            if let Some((row, today)) = Day::parse(&self.day).zip(Day::parse(day)) {
                let date = row.relative(today);
                return if clock.is_empty() {
                    date
                } else {
                    format!("{date} {clock}")
                };
            }
        }
        clock
    }
    pub fn toggle_action(&self, island: bool) -> Value {
        json!({"action":"toggle","id":self.id,"item":self.item,"kind":self.kind,"day":self.day,
            "done":island||!self.done,"scheduleKey":self.schedule,"ruleKey":self.rule})
    }
}

#[derive(Default)]
pub struct Card {
    pub revision: i64,
    pub context: Value,
    pub visible: bool,
    pub island: bool,
    pub quick: bool,
    pub loading: bool,
    pub locked: bool,
    pub unpaired: bool,
    pub error: String,
    pub day: String,
    pub rows: Vec<Row>,
    pub total: usize,
    pub completed: usize,
    pub overdue: usize,
    pub today: usize,
    pub done_today: usize,
    pub more: bool,
}
impl Card {
    pub fn read(mut raw: Value) -> Option<Self> {
        let rev = raw["revision"].as_i64()?;
        let data = &raw["data"];
        let locked = flag(data, "locked");
        let unpaired = data["paired"].as_bool() == Some(false);
        let visible = flag(&raw, "visible");
        let island = flag(&raw, "island");
        let quick = visible && island && flag(&raw, "quickInput");
        let loading = data.as_object().is_none_or(|v| v.is_empty()) || flag(data, "loading");
        let day = field(data, "day").to_owned();
        let mut card = Self {
            revision: rev,
            visible,
            island,
            quick,
            loading,
            locked,
            unpaired,
            ..Default::default()
        };
        if !visible {
            return Some(card);
        }
        if !locked && !unpaired {
            card.total = count(data, "total");
            card.completed = count(data, "completed");
            card.overdue = count(data, "overdue");
            card.today = count(data, "dueToday");
            card.done_today = count(data, "doneToday");
            card.more = flag(data, "more");
            card.error = raw["error"]
                .as_str()
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| field(data, "error"))
                .to_owned();
            card.rows = data["entries"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| Row::read(v, &day))
                .collect();
        }
        card.day = day;
        card.context = raw["context"].take();
        Some(card)
    }
    pub fn editor(&self) -> bool {
        self.visible && self.island && !self.locked && !self.unpaired && !self.loading
    }
    pub fn summary(&self) -> String {
        let total = self.overdue + self.today;
        if self.loading || total == 0 {
            String::new()
        } else if self.more {
            format!(
                "已显示 {} / {total} 项",
                self.rows.iter().filter(|r| !r.child).count()
            )
        } else if self.today == 0 {
            format!("逾期 {} 项", self.overdue)
        } else if self.overdue > 0 {
            format!("{total} 项")
        } else {
            format!("今天还剩 {} 项", self.today)
        }
    }
    pub fn find_picture(&self, which: &Picture) -> Option<(usize, usize)> {
        self.rows.iter().enumerate().find_map(|(i, r)| {
            if r.key != which.row {
                return None;
            }
            r.pictures.iter().position(|p| p == which).map(|k| (i, k))
        })
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Act {
    #[default]
    None,
    Move,
    Close,
    All,
    Refresh,
    More,
    Submit,
    Dismiss,
    Input,
    OpenAll,
    Open(usize),
    Toggle(usize),
    Photo(usize, usize),
    Back,
    Previous,
    Next,
    RetryPicture,
    Picture,
    Scroll,
    Summary,
}
impl Act {
    pub fn focusable(self) -> bool {
        !matches!(
            self,
            Self::None | Self::Move | Self::Scroll | Self::Picture | Self::Summary
        )
    }
    pub fn tip(self, island: bool) -> &'static str {
        match self {
            Self::Close if island => "收起待办",
            Self::Close => "移除桌面卡片",
            Self::All => "在主页查看",
            Self::Dismiss => "取消识别，保留原文",
            Self::Submit => "添加待办",
            Self::Back => "返回待办",
            Self::Previous => "上一张",
            Self::Next => "下一张",
            Self::Photo(..) => "查看图片",
            Self::RetryPicture => "重新读取原图",
            _ => "",
        }
    }
}
#[derive(Clone, Copy)]
pub struct Hit {
    pub bounds: R,
    pub action: Act,
}
pub struct Viewer {
    pub image: Picture,
    pub height: f32,
    pub zoom: f32,
    pub x: f32,
    pub y: f32,
    pub bounds: R,
    pub image_width: f32,
    pub image_height: f32,
    pub tall: bool,
}
impl Viewer {
    fn new(image: Picture, height: f32) -> Self {
        Self {
            image,
            height: height.max(344.),
            zoom: 1.,
            x: 0.,
            y: 0.,
            bounds: Default::default(),
            image_width: 0.,
            image_height: 0.,
            tall: false,
        }
    }
    pub fn can_pan_x(&self) -> bool {
        self.image_width * self.zoom > self.bounds.w + 0.5
    }
    pub fn can_pan_y(&self) -> bool {
        self.image_height * self.zoom > self.bounds.h + 0.5
    }
    pub fn fit(&mut self, area: R, width: f32, height: f32, tall: bool) {
        // A late full-resolution image can have a slightly different aspect
        // ratio from the preview. Preserve the reading edge or relative place.
        let old = (self.image_height * self.zoom - self.bounds.h).max(0.);
        if old > 0. && (self.bounds.h != area.h || self.image_height != height || self.tall != tall)
        {
            let ratio = (if self.tall { 0. } else { 0.5 }) - self.y / old;
            self.y =
                ((if tall { 0. } else { 0.5 }) - ratio) * (height * self.zoom - area.h).max(0.);
        }
        let across = self.image_width * self.zoom - self.bounds.w;
        if across > 0. && (self.bounds.w != area.w || self.image_width != width) {
            self.x = self.x / across * (width * self.zoom - area.w).max(0.);
        }
        self.bounds = area;
        self.image_width = width;
        self.image_height = height;
        self.tall = tall;
        self.constrain();
    }
    pub fn reading_position(&self) -> Option<(f32, f32)> {
        let total = self.image_height * self.zoom;
        let rail = self.bounds.h - 8.;
        if !self.can_pan_y() || rail < 24. {
            return None;
        }
        let thumb = (rail * self.bounds.h / total).clamp(20., rail);
        let t =
            ((if self.tall { 0. } else { 0.5 }) - self.y / (total - self.bounds.h)).clamp(0., 1.);
        Some((self.bounds.y + 4. + (rail - thumb) * t, thumb))
    }
    pub fn constrain(&mut self) {
        let horizontal = (self.image_width * self.zoom - self.bounds.w).max(0.) / 2.;
        let vertical = (self.image_height * self.zoom - self.bounds.h).max(0.);
        self.x = self.x.clamp(-horizontal, horizontal);
        self.y = if self.tall {
            self.y.clamp(-vertical, 0.)
        } else {
            self.y.clamp(-vertical / 2., vertical / 2.)
        };
    }
    pub fn wheel(&mut self, x: f32, y: f32, lines: f32, zoom: bool) {
        if self.tall && !zoom {
            self.y -= lines * 76.
        } else if self.image_width > 0. {
            let old = self.zoom;
            self.zoom = (self.zoom * 1.28_f32.powf(-lines)).clamp(1., 6.);
            let ratio = self.zoom / old;
            let (cx, cy) = self.bounds.mid();
            let cy = if self.tall { self.bounds.y } else { cy };
            self.x = ratio * self.x + (x - cx) * (1. - ratio);
            self.y = ratio * self.y + (y - cy) * (1. - ratio);
        }
        self.constrain()
    }
}

#[derive(Default)]
pub struct Panel {
    pub card: Card,
    pub draft: Option<Draft>,
    pub text: String,
    pub focus: bool,
    pub composing: bool,
    pub draft_id: Option<String>,
    pub parser: Parser,
    pub creating: bool,
    pub changing: bool,
    pub pending: HashSet<String>,
    pub feedback: String,
    pub warning: bool,
    pub feedback_until: Option<Instant>,
    pub failed: bool,
    pub viewer: Option<Viewer>,
    swipe: Option<(Instant, i32, bool)>,
    pub y: f32,
    pub max_y: f32,
    pub summary_x: f32,
    pub max_summary_x: f32,
    pub scrollbar: R,
    pub scrolling: bool,
    pub list: R,
    pub preferred: i32,
    pub hits: Vec<Hit>,
    pub hot: Act,
    pub key: Act,
    pub hint: Option<(Act, f32, f32)>,
}
impl Panel {
    pub fn accept(&mut self, next: Card) -> bool {
        if next.revision < self.card.revision {
            return false;
        }
        let old = &self.card;
        let reset = !next.visible
            || !old.visible
            || next.context != old.context
            || next.day != old.day
            || next.locked
            || next.unpaired
            || old.island != next.island;
        if reset {
            *self = Self::default()
        } else if self
            .viewer
            .as_ref()
            .is_some_and(|v| next.find_picture(&v.image).is_none())
        {
            self.viewer = None;
        }
        self.hint = None;
        self.failed = false;
        self.hot = Act::None;
        self.hits.clear();
        if let Act::Photo(i, index) = self.key {
            self.key = self
                .card
                .rows
                .get(i)
                .and_then(|r| r.pictures.get(index))
                .and_then(|p| next.find_picture(p))
                .filter(|(_, pos)| *pos < 2)
                .map_or(Act::None, |(j, pos)| Act::Photo(j, pos));
        } else if let a @ (Act::Toggle(i) | Act::Open(i)) = self.key {
            self.key = self
                .card
                .rows
                .get(i)
                .and_then(|old| next.rows.iter().position(|n| n.key == old.key))
                .map(|j| match a {
                    Act::Toggle(_) => Act::Toggle(j),
                    _ => Act::Open(j),
                })
                .unwrap_or_default();
        }
        self.card = next;
        reset
    }
    // Windows precision touchpads deliver a burst of fractional steps.
    // One continuous lateral gesture advances one image. A zoomed image
    // keeps the entire gesture for horizontal panning.
    pub fn album_step(&mut self, delta: i32, now: Instant) -> Option<Act> {
        let viewer = self.viewer.as_ref()?;
        let (at, index) = self.card.find_picture(&viewer.image)?;
        let total = self.card.rows.get(at)?.pictures.len();
        if total < 2 || delta == 0 || viewer.can_pan_x() {
            return None;
        }
        let (stamp, units, consumed) = self.swipe.get_or_insert((now, 0, false));
        if now.saturating_duration_since(*stamp) >= Duration::from_millis(210) {
            *units = 0;
            *consumed = false;
        }
        *stamp = now;
        if *consumed {
            return None;
        }
        *units = units.saturating_add(delta);
        if units.unsigned_abs() < 120 {
            return None;
        }
        *consumed = true;
        if *units > 0 && index + 1 < total {
            Some(Act::Next)
        } else if *units < 0 && index > 0 {
            Some(Act::Previous)
        } else {
            None
        }
    }
    pub fn picture(&mut self, row: usize, index: usize) {
        if self.viewer.is_none() {
            self.swipe = None;
        }
        let Some(image) = self
            .card
            .rows
            .get(row)
            .and_then(|row| row.pictures.get(index))
        else {
            return;
        };
        let height = self
            .viewer
            .as_ref()
            .map_or(self.preferred as f32, |v| v.height);
        self.viewer = Some(Viewer::new(image.clone(), height));
        if self.key != Act::None {
            self.key = Act::Back;
        }
        self.hint = None;
        self.hot = Act::None;
    }
    pub fn rail_grip(&self, y: f32) -> f32 {
        let at = (y - self.scrollbar.y) / self.scrollbar.h.max(1.);
        if (0.0..=1.0).contains(&at) {
            at
        } else {
            0.5
        }
    }
    pub fn scroll_to(&mut self, y: f32, grip: f32) -> bool {
        let thumb = self.scrollbar.h;
        if thumb <= 0. {
            return false;
        }
        let ratio = |area: R, pad: f32| {
            ((y - area.y - pad - thumb * grip) / (area.h - 2. * pad - thumb).max(0.01))
                .clamp(0., 1.)
        };
        if let Some(v) = &mut self.viewer {
            let max = (v.image_height * v.zoom - v.bounds.h).max(0.);
            let next = ((if v.tall { 0. } else { 0.5 }) - ratio(v.bounds, 4.)) * max;
            if (next - v.y).abs() < 0.01 {
                return false;
            }
            v.y = next;
        } else {
            let next = ratio(self.list, 5.) * self.max_y;
            if (next - self.y).abs() < 0.01 {
                return false;
            }
            self.y = next;
        }
        self.hits.clear();
        true
    }
    pub fn hit(&self, x: f32, y: f32) -> Act {
        self.hits
            .iter()
            .rev()
            .find(|h| h.bounds.contains(x, y))
            .map(|h| h.action)
            .unwrap_or_default()
    }
    pub fn update_text(&mut self, text: String) {
        self.text = text;
        let Some((day, t)) = draft::clock(&self.card.day) else {
            return;
        };
        self.draft = self.parser.parse(&self.text, day, t);
        self.summary_x = 0.;
        if self.draft.is_none() {
            self.draft_id = None;
        } else {
            self.feedback.clear();
            self.warning = false;
            self.feedback_until = None;
        }
    }
    pub fn warn(&mut self, message: &str) {
        self.feedback(message.into());
        self.warning = true;
    }
    pub fn feedback(&mut self, s: String) {
        self.warning = false;
        self.feedback = s;
        self.feedback_until = Some(Instant::now() + Duration::from_millis(2800));
    }
    pub fn error(&self) -> &str {
        if self.failed && !self.card.island {
            "未能更新，请重试。"
        } else {
            &self.card.error
        }
    }
    pub fn create(&mut self) -> Option<(Draft, Value)> {
        if self.composing || self.creating || !self.card.editor() {
            return None;
        }
        let d = self.draft.as_ref()?;
        if self.draft_id.is_none() {
            self.draft_id = draft::id();
        }
        let mut v = json!({"action":"create","id":self.draft_id.as_ref()?,"day":d.day,"minute":d.minute,"content":d.title});
        if !d.labels.is_empty() {
            v["labels"] = json!(d.labels)
        }
        if !d.person.is_empty() {
            v["relatedPerson"] = json!(d.person)
        }
        self.creating = true;
        Some((d.clone(), v))
    }
    pub fn request(&self, mut v: Value) -> Value {
        v["context"] = self.card.context.clone();
        v["revision"] = json!(self.card.revision);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inbound_camera_and_screenshot_titles_open_the_image_and_support_reading_long_pages() {
        let mut p = Panel::default();
        let raw = json!({"visible":true,"island":true,"revision":3,"data":{"day":"2026-12-20","entries":[
            {"key":"a","id":"a","text":"图片","images":[{"id":"a1","sha":"a"}]},
            {"key":"b","id":"b","text":"待办照片.jpg","images":[{"id":"b1","sha":"b"}]},
            {"key":"c","id":"c","text":"核对附件","images":[{"id":"c1","sha":"c"}]}]}});
        p.accept(Card::read(raw).unwrap());
        assert!(p.card.rows[0].picture_only() && p.card.rows[1].picture_only());
        assert!(!p.card.rows[2].picture_only());
        p.picture(0, 0);
        let v = p.viewer.as_mut().unwrap();
        v.tall = true;
        v.bounds = crate::graphics::r(20., 50., 320., 200.);
        v.image_width = 320.;
        v.image_height = 2400.;
        let (start, size) = v.reading_position().unwrap();
        assert!(size >= 20. && start >= v.bounds.y);
        v.wheel(180., 110., 1., false);
        assert_eq!(v.y, -76.);
        assert!(v.reading_position().unwrap().0 > start);
        assert!(!v.can_pan_x());
        v.wheel(180., 110., -1., true);
        assert!((v.zoom - 1.28).abs() < 0.001);
        assert!(v.can_pan_x());
        assert!(((60. - v.y) / v.zoom - 136.).abs() < 0.01);
        v.wheel(180., 110., 1., true);
        assert!((v.y + 76.).abs() < 0.01);
        v.y = -1100.;
        v.fit(crate::graphics::r(20., 50., 360., 300.), 360., 2700., true);
        assert_eq!(v.y, -1200.);
        let (start, size) = v.reading_position().unwrap();
        p.scrollbar = crate::graphics::r(384., start, 3., size);
        let grip = p.rail_grip(start + size * 0.8);
        assert!((grip - 0.8).abs() < 0.01);
        assert!(!p.scroll_to(start + size * 0.8, grip));
        assert!(p.scroll_to(350., grip));
        assert_eq!(p.viewer.as_ref().unwrap().y, -2400.);
        assert_eq!(p.y, 0.);
    }
    #[test]
    fn horizontal_swipe_advances_at_most_one_photo_and_respects_zoom() {
        let mut p = Panel::default();
        let raw = json!({"visible":true,"island":true,"revision":1,"data":{"day":"2026-12-20",
            "entries":[{"key":"x","id":"x","text":"截图待办","images":[
             {"id":"x1","sha":"a"},{"id":"x2","sha":"b"},{"id":"x3","sha":"c"}]}]}});
        p.accept(Card::read(raw).unwrap());
        p.picture(0, 0);
        let now = Instant::now();
        assert_eq!(p.album_step(60, now), None);
        assert_eq!(p.album_step(60, now), Some(Act::Next));
        p.picture(0, 1);
        assert_eq!(p.album_step(120, now + Duration::from_millis(31)), None);
        let v = p.viewer.as_mut().unwrap();
        v.bounds = crate::graphics::r(0., 0., 300., 200.);
        v.image_width = 300.;
        v.zoom = 2.;
        assert_eq!(p.album_step(-120, now + Duration::from_millis(350)), None);
        p.viewer.as_mut().unwrap().zoom = 1.;
        assert_eq!(
            p.album_step(-120, now + Duration::from_millis(660)),
            Some(Act::Previous)
        );
    }

    #[test]
    fn photo_focus_tracks_the_attachment_instead_of_its_column() {
        let make = |rev, pictures: Value| {
            Card::read(json!({
                "visible":true,"island":true,"revision":rev,"data":{"day":"2026-12-20",
                 "entries":[{"key":"t","id":"t","text":"截图待办","images":pictures}]}
            }))
            .unwrap()
        };
        let a = json!({"id":"one","sha":"a"});
        let b = json!({"id":"two","sha":"b"});
        let mut panel = Panel::default();
        panel.accept(make(1, json!([a, b])));
        panel.key = Act::Photo(0, 1);
        panel.accept(make(2, json!([b, a])));
        assert_eq!(panel.key, Act::Photo(0, 0));
        panel.accept(make(3, json!([a])));
        assert_eq!(panel.key, Act::None);
    }

    #[test]
    fn stale_day_or_lock_forgets_drafts_rows_and_pictures() {
        let mut p = Panel::default();
        let raw = json!({"visible":true,"island":true,"context":{"deviceId":"one","generation":12},"revision":14,"data":{"day":"2026-12-15","overdue":1,"entries":[{"id":"id","key":"row","kind":"item","canToggle":true,"day":"2026-12-14","text":"截图待办","scheduleKey":"day-1","images":[{"id":"a","sha":"b"}]}]}});
        let card = Card::read(raw.clone()).unwrap();
        assert!(p.accept(card));
        assert!(p.card.rows[0].picture_only());
        let v = p.request(p.card.rows[0].toggle_action(true));
        assert_eq!(v["scheduleKey"], "day-1");
        assert_eq!(v["day"], "2026-12-14");
        p.picture(0, 0);
        assert!(p.viewer.is_some());
        p.update_text("明天 09:15 看材料 #工作".into());
        let mut stale = raw.clone();
        stale["revision"] = json!(13);
        stale["visible"] = json!(false);
        p.accept(Card::read(stale).unwrap());
        assert!(p.viewer.is_some());
        let mut locked = raw;
        locked["revision"] = json!(15);
        locked["data"]["locked"] = json!(true);
        assert!(p.accept(Card::read(locked).unwrap()));
        assert!(
            p.card.rows.is_empty() && p.viewer.is_none() && p.text.is_empty() && !p.card.editor()
        );
    }
}
