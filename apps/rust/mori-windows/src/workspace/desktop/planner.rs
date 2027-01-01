//! Local projection of the v1 per-field document. A rule is immutable;
//! changing the schedule adds an effective-dated rule, never rewrites days.
use super::{
    draft::{self, Day},
    store::{field, zone, Item},
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};
type Result<T> = std::result::Result<T, &'static str>;
const INVALID: &str = "待办资料暂时无法读取，原文件已保留。";
const STALE: &str = "待办已变化，请重新打开。";
pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}
fn strv<'a>(r: &'a Value, k: &str) -> &'a str {
    field(r, k).as_str().unwrap_or("")
}
fn valid(s: &str, n: usize) -> bool {
    !s.trim().is_empty() && s.encode_utf16().count() <= n && !s.contains('\0')
}
fn key(row: &Value, name: &str) -> String {
    let f = &row["fields"][name];
    format!("{}-{}", f["clock"], f["actor"])
}
pub fn date(s: &str) -> Result<Day> {
    Day::parse(s)
        .filter(|d| (2000..=2099).contains(&d.year) && d.iso() == s)
        .ok_or("日期无效。")
}
fn stamp(v: &Value) -> (u64, u64) {
    (
        v["clock"].as_u64().unwrap_or(0),
        v["actor"].as_u64().unwrap_or(0),
    )
}
fn day_id(id: &str, day: &str) -> String {
    format!("{id}_day_{}", day.replace('-', ""))
}
fn check_id(id: &str, day: &str, item: &str) -> String {
    format!("{id}_c_{}_{item}", day.replace('-', ""))
}
pub fn attachment_key(id: &str, day: Day) -> String {
    day_id(id, &day.iso())
}

#[derive(Clone, Debug)]
pub struct Rule {
    pub id: String,
    pub effective: String,
    pub version: String,
    pub content: String,
    pub days: u8,
    pub minute: i32,
    pub enabled: bool,
    pub zone: String,
    pub checks: Vec<(String, String)>,
}
impl Rule {
    pub fn new(day: Day, text: String, minute: i32) -> Result<Self> {
        Ok(Self {
            id: draft::id().ok_or(STALE)?,
            effective: day.iso(),
            version: String::new(),
            content: text,
            days: 127,
            minute,
            enabled: true,
            zone: zone()?,
            checks: vec![],
        })
    }
    pub fn occurs(&self, day: Day) -> bool {
        self.enabled && self.days & (1 << (day.weekday() - 1)) != 0
    }
    pub fn target(&self, day: Day) -> Target {
        Target {
            id: self.id.clone(),
            day,
            version: self.version.clone(),
        }
    }
    fn parse(row: &Value) -> Result<Self> {
        let def = field(row, "definition");
        let effective = strv(row, "day").to_string();
        date(&effective)?;
        let mut mask = 0u8;
        for v in def["days"].as_array().ok_or(INVALID)? {
            let d = v.as_u64().filter(|d| (1..=7).contains(d)).ok_or(INVALID)?;
            if mask & (1 << (d - 1)) != 0 {
                return Err(INVALID);
            }
            mask |= 1 << (d - 1)
        }
        let text = def["content"].as_str().ok_or(INVALID)?;
        let zone = def["zone"].as_str().ok_or(INVALID)?;
        if mask == 0 || !valid(text, 8448) || !valid(zone, 80) {
            return Err(INVALID);
        }
        let mut checks = vec![];
        if let Some(list) = def.get("checks") {
            let mut seen = HashSet::new();
            for c in list.as_array().ok_or(INVALID)? {
                let id = c["id"].as_str().ok_or(INVALID)?;
                let s = c["content"].as_str().ok_or(INVALID)?;
                if checks.len() >= 50
                    || !valid(s, 240)
                    || id.len() != 16
                    || !id.bytes().all(|x| x.is_ascii_hexdigit())
                    || !seen.insert(id)
                {
                    return Err(INVALID);
                }
                checks.push((id.into(), s.into()))
            }
        }
        Ok(Self {
            id: strv(row, "parent").into(),
            effective,
            version: key(row, "definition"),
            content: text.into(),
            days: mask,
            minute: def["minute"]
                .as_i64()
                .filter(|x| (-1..1440).contains(x))
                .ok_or(INVALID)? as i32,
            enabled: def["enabled"].as_bool().ok_or(INVALID)?,
            zone: zone.into(),
            checks,
        })
    }
    fn definition(&self) -> Value {
        let days: Vec<_> = (1..=7)
            .filter(|d| self.days & (1 << (d - 1)) != 0)
            .collect();
        let mut def = json!({"days":days,"content":self.content,"minute":self.minute,"zone":self.zone,"enabled":self.enabled});
        if !self.checks.is_empty() {
            def["checks"] = Value::Array(
                self.checks
                    .iter()
                    .map(|(id, s)| json!({"id":id,"content":s}))
                    .collect(),
            );
        }
        def
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub id: String,
    pub day: Day,
    pub version: String,
}
#[derive(Default)]
pub struct DayRecord {
    pub action: String,
    pub note: String,
    pub at: i64,
    pub due: i64,
    pub reminder_key: String,
}
mod metadata;
mod timeline;
pub(super) use timeline::RuleEdit;
mod schedule;
pub use metadata::{tag_color, Details, DetailsChange};
pub use schedule::Repeat;
#[derive(Default)]
pub struct Plan {
    pub conflicts: HashMap<String, String>,
    routine_details: HashMap<String, std::sync::Arc<Details>>,
    pub rules: BTreeMap<String, Vec<Rule>>,
    pub routine_created: HashMap<String, i64>,
    pub dates: HashMap<String, DayRecord>,
    pub(super) checked: HashSet<String>,
    pub order: HashMap<String, Vec<String>>,
    pub labels: Vec<String>,
    pub files: HashMap<String, Vec<Attachment>>,
    pub legacy: Vec<(Item, u8)>,
    pub(super) completed_days: HashMap<String, Vec<Day>>,
}
#[derive(Clone, Debug)]
pub struct Attachment {
    pub created: u64,
    pub id: String,
    pub name: String,
    pub size: u64,
    pub sha: String,
}
impl Attachment {
    pub fn matches(&self, saved: &Self) -> bool {
        self.id == saved.id
            && self.size == saved.size
            && self.name == saved.name
            && self.sha.eq_ignore_ascii_case(&saved.sha)
    }
}
impl Plan {
    pub fn current_file(&self, file: &Attachment) -> bool {
        self.files.values().flatten().any(|f| f.matches(file))
    }
    pub fn read(state: &Value) -> Result<Self> {
        let rows = state["rows"].as_array().ok_or(INVALID)?;
        let mut plan = Self::default();
        let mut labels = state["labelCatalog"]
            .as_array()
            .ok_or(INVALID)?
            .iter()
            .map(|l| {
                l.as_str()
                    .filter(|s| valid(s, 24))
                    .map(str::to_owned)
                    .ok_or(INVALID)
            })
            .collect::<Result<std::collections::BTreeSet<_>>>()?;
        let live: HashMap<&str, &str> = rows
            .iter()
            .filter(|r| r["deleted"] == false)
            .filter_map(|r| Some((r["id"].as_str()?, r["kind"].as_str()?)))
            .collect();
        let mut rules = vec![];
        for r in rows.iter().filter(|r| r["deleted"] == false) {
            let id = r["id"].as_str().ok_or(INVALID)?;
            if r["kind"] == "item" {
                if let Some(original) = r["conflictOf"]
                    .as_str()
                    .filter(|v| *v != id && live.get(*v) == Some(&"item"))
                {
                    plan.conflicts.insert(id.to_owned(), original.to_owned());
                }
            }
            if let Some(values) = r["details"]["labels"]["value"].as_array() {
                for label in values
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|name| Details::valid_label(name))
                {
                    if !labels.contains(label) {
                        labels.insert(label.to_owned());
                    }
                }
            }
            let parent = strv(r, "parent");
            let day = strv(r, "day");
            match r["kind"].as_str().ok_or(INVALID)? {
                "item" | "mark" => {}
                "routine" => {
                    if let Some(details) = Details::read(r) {
                        plan.routine_details.insert(id.to_owned(), details);
                    }
                    plan.routine_created
                        .insert(id.into(), field(r, "created").as_i64().unwrap_or(0));
                }
                "attachment" => {
                    if !matches!(live.get(parent), Some(&"item" | &"routineDay")) {
                        continue;
                    }
                    let name = strv(r, "name");
                    let hash = strv(r, "sha");
                    if !valid(name, 240)
                        || name.contains(['/', '\\', ':'])
                        || id.len() > 100
                        || !id
                            .bytes()
                            .all(|x| x.is_ascii_alphanumeric() || x == b'_' || x == b'-')
                        || hash.len() != 64
                        || !hash.bytes().all(|v| v.is_ascii_hexdigit())
                    {
                        return Err(INVALID);
                    }
                    plan.files
                        .entry(parent.into())
                        .or_default()
                        .push(Attachment {
                            created: field(r, "created").as_u64().unwrap_or_default(),
                            id: id.into(),
                            name: name.into(),
                            sha: hash.into(),
                            size: field(r, "size")
                                .as_u64()
                                .filter(|n| *n <= 1 << 30)
                                .ok_or(INVALID)?,
                        });
                }
                "routineRule" if live.get(parent) == Some(&"routine") => {
                    rules.push((stamp(&r["fields"]["definition"]), id, Rule::parse(r)?));
                }
                "routineDay" | "occurrence" => {
                    let v = field(r, "resolution");
                    if r["kind"] == "routineDay" {
                        date(day)?;
                        if day_id(parent, day) != id {
                            return Err(INVALID);
                        }
                    }
                    let action = v["action"].as_str().unwrap_or("pending");
                    if !matches!(
                        action,
                        "pending" | "complete" | "skip" | "dismiss" | "snooze"
                    ) {
                        return Err(INVALID);
                    }
                    plan.dates.insert(
                        id.into(),
                        DayRecord {
                            action: action.into(),
                            note: strv(r, "note").into(),
                            at: v["at"].as_i64().unwrap_or_default(),
                            due: field(r, "due").as_i64().unwrap_or_default(),
                            reminder_key: strv(r, "reminderKey").into(),
                        },
                    );
                }
                "routineCheck" => {
                    date(day)?;
                    if check_id(parent, day, strv(r, "item")) != id {
                        return Err(INVALID);
                    }
                    if field(r, "done") == true {
                        plan.checked.insert(id.into());
                    }
                }
                "order" => {
                    date(day)?;
                    let seq = field(r, "sequence")
                        .as_array()
                        .filter(|v| v.len() <= 1000)
                        .ok_or(INVALID)?;
                    plan.order.insert(
                        day.into(),
                        seq.iter()
                            .filter_map(|s| s.as_str().map(str::to_string))
                            .collect(),
                    );
                }
                "routineRule" => {}
                _ => return Err(INVALID),
            }
        }
        plan.labels = labels.into_iter().collect();
        for files in plan.files.values_mut() {
            files.sort_by_key(|v| v.created);
        }
        rules.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
        for (_, _, rule) in rules {
            plan.rules.entry(rule.id.clone()).or_default().push(rule);
        }
        Ok(plan)
    }
    pub fn rule(&self, id: &str, day: Day) -> Option<&Rule> {
        let date = day.iso();
        self.rules.get(id)?.iter().find(|r| r.effective <= date)
    }
    pub fn record(&self, id: &str, day: Day) -> Option<&DayRecord> {
        self.dates.get(&day_id(id, &day.iso()))
    }
    pub(super) fn reminder_at(
        &self,
        id: &str,
        version: &str,
        day: Day,
        routine: bool,
        due: i64,
    ) -> Option<i64> {
        let outcome = if routine {
            self.record(id, day)
        } else {
            self.dates.get(&format!("{id}_{version}_{due}"))
        };
        match outcome {
            Some(rec) if matches!(rec.action.as_str(), "dismiss" | "skip" | "complete") => None,
            Some(rec)
                if rec.action == "snooze"
                    && (!routine || (rec.due == due && rec.reminder_key == version)) =>
            {
                Some(rec.at)
            }
            _ => Some(due),
        }
    }
    pub fn checked(&self, t: &Target, key: &str) -> bool {
        self.checked.contains(&check_id(&t.id, &t.day.iso(), key))
    }
    pub fn finished(&self, item: &Item) -> bool {
        item.done
            && !item.undated
            && (!item.routine
                || !self
                    .record(&item.id, item.day)
                    .is_some_and(|r| matches!(r.action.as_str(), "skip" | "dismiss")))
    }
    // Count occurrences without cloning their bodies, thumbnails and tags
    // for each cell of the month grid. Use the same completion lookup as
    // the actual daily list, including effective-dated checklist rules.
    pub(super) fn calendar_marks(&self, month: Day, days: &mut [super::pages::DayMarks; 32]) {
        if self.rules.is_empty() && self.legacy.is_empty() {
            return;
        }
        for n in 1..=Day::days(month.year, month.month) {
            let Some(day) = Day::new(month.year, month.month, n) else {
                continue;
            };
            let key = day.iso();
            let marks = &mut days[n as usize];
            for versions in self.rules.values() {
                if let Some(rule) = versions
                    .iter()
                    .find(|r| r.effective <= key)
                    .filter(|r| r.occurs(day))
                {
                    marks.add(self.routine_done(rule, day));
                }
            }
            for (base, mask) in &self.legacy {
                if day < base.day || mask & (1 << (day.weekday() - 1)) == 0 {
                    continue;
                }
                marks.add(self.legacy_done(&base.id, day));
            }
        }
    }
    pub(super) fn completed(&self, id: &str) -> &[Day] {
        self.completed_days
            .get(id)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
    pub(super) fn legacy_done(&self, id: &str, day: Day) -> bool {
        self.completed(id).binary_search(&day).is_ok()
    }
    pub(super) fn routine_done(&self, rule: &Rule, day: Day) -> bool {
        let action = self.record(&rule.id, day).map(|r| r.action.as_str());
        if action == Some("skip") {
            return true;
        }
        if rule.checks.is_empty() {
            return action == Some("complete");
        }
        let target = rule.target(day);
        rule.checks.iter().all(|(k, _)| self.checked(&target, k))
    }
    pub fn project(&self, day: Day) -> Vec<Item> {
        let mut list = vec![];
        for (base, days) in &self.legacy {
            if day < base.day || days & (1 << (day.weekday() - 1)) == 0 {
                continue;
            }
            let mut row = base.clone();
            row.day = day;
            row.done = self.legacy_done(&row.id, day);
            list.push(row);
        }
        for id in self.rules.keys() {
            let Some(rule) = self.rule(id, day).filter(|r| r.occurs(day)) else {
                continue;
            };
            list.push(self.routine_item(rule, day));
        }
        list
    }
    pub(super) fn routine_item(&self, rule: &Rule, day: Day) -> Item {
        let id = &rule.id;
        let status = self.record(id, day);
        let skipped = status.is_some_and(|r| r.action == "skip");
        let done = self.routine_done(rule, day);
        let details = if skipped {
            "已跳过".into()
        } else {
            status.map_or_else(String::new, |s| s.note.clone())
        };
        Item {
            created: self.routine_created.get(id).copied().unwrap_or_default(),
            undated: false,
            id: id.clone(),
            text: rule.content.clone(),
            metadata: self.routine_details.get(id).cloned(),
            details,
            day,
            minute: rule.minute,
            done,
            image: self
                .files
                .get(&attachment_key(id, day))
                .and_then(|v| v.iter().find(|f| super::photos::previewable(f)))
                .map(|file| super::photos::Photo {
                    id: file.id.clone(),
                    sha: file.sha.clone(),
                    size: file.size as usize,
                }),
            routine: true,
            repeated: false,
            frequency: Repeat::Once,
            revision: 0,
            version: rule.version.clone(),
            timezone: rule.zone.clone(),
        }
    }
}
#[derive(Clone, Debug)]
pub enum Change {
    Rule(RuleEdit),
    Check(Target, String, bool),
    Note(Target, String),
    // A clock action includes the exact occurrence that was presented.
    // Explicit edits from the task list do not need a delivery receipt.
    Resolve(Target, &'static str, i64, i64, Option<i64>),
    Order(Day, Vec<String>),
    Label(String, bool),
    Details(Box<DetailsChange>),
    Move(String, String, Day),
    Postpone(Vec<(String, String)>, Day),
    Time(Target, i32, Repeat),
    DayFiles(Target, Vec<PathBuf>),
    Files(String, Vec<PathBuf>),
    RemoveFile(Attachment),
    Delete(RuleEdit),
}
pub fn register(state: &mut Value, id: &str, kind: &str, patch: Value, stamp: u64) -> Result<()> {
    let rows = state["rows"].as_array_mut().ok_or(INVALID)?;
    let i = rows
        .iter()
        .position(|r| r["id"] == id)
        .unwrap_or(rows.len());
    if i == rows.len() {
        if rows.len() >= 20000 || id.is_empty() || id.len() > 100 {
            return Err("待办已达到容量上限。");
        }
        rows.push(json!({"id":id,"kind":kind,"deleted":false,"fields":{}}));
    }
    let row = &mut rows[i];
    if row["kind"] != kind || row["deleted"] != false {
        return Err(STALE);
    }
    for (k, v) in patch.as_object().ok_or(INVALID)? {
        row["fields"][k] = json!({"actor":1,"clock":stamp,"value":v});
    }
    Ok(())
}
fn guard<'a>(plan: &'a Plan, target: &Target) -> Result<&'a Rule> {
    plan.rule(&target.id, target.day)
        .filter(|r| r.occurs(target.day) && r.version == target.version)
        .ok_or(STALE)
}
pub fn apply(state: &mut Value, cmd: Change, stamp: u64) -> Result<()> {
    let plan = Plan::read(state)?;
    match cmd {
        Change::Rule(edit) => {
            if !edit.current(&plan) {
                return Err(STALE);
            }
            let rule = edit.rule;
            let day = date(&rule.effective)?;
            if plan
                .rule(&rule.id, day)
                .map(|s| s.version.as_str())
                .unwrap_or("")
                != rule.version
            {
                return Err(STALE);
            }
            if rule.days == 0 || !valid(&rule.content, 8448) || rule.id.len() > 60 {
                return Err("请填写内容并选择重复日期。");
            }
            if let Some(existing) = plan.rules.get(&rule.id).and_then(|v| v.first()) {
                if existing.zone != rule.zone {
                    return Err(STALE);
                }
            } else {
                if plan.routine_created.contains_key(&rule.id) {
                    return Err(STALE);
                }
                register(state, &rule.id, "routine", json!({"created":now()}), stamp)?;
            }
            let rid = format!("{}_r_{}", rule.id, draft::id().ok_or(STALE)?);
            register(
                state,
                &rid,
                "routineRule",
                json!({"parent":rule.id,"day":rule.effective,"definition":rule.definition()}),
                stamp,
            )?;
        }
        Change::Check(t, k, done) => {
            let rule = guard(&plan, &t)?;
            if !rule.checks.iter().any(|(id, _)| id == &k)
                || plan
                    .record(&t.id, t.day)
                    .is_some_and(|d| d.action == "skip")
            {
                return Err(STALE);
            }
            let day = t.day.iso();
            register(
                state,
                &check_id(&t.id, &day, &k),
                "routineCheck",
                json!({"parent":t.id,"day":day,"item":k,"done":done}),
                stamp,
            )?;
        }
        Change::Note(t, note) => {
            guard(&plan, &t)?;
            if note.encode_utf16().count() > 8448 || note.contains('\0') {
                return Err("备注过长。");
            }
            let day = t.day.iso();
            register(
                state,
                &day_id(&t.id, &day),
                "routineDay",
                json!({"parent":t.id,"day":day,"note":note,"noteChange":draft::id().ok_or(STALE)?}),
                stamp,
            )?;
        }
        Change::Resolve(t, action, due, at, expected) => {
            if let Some(shown) = expected {
                let routine = plan.rules.contains_key(&t.id);
                if plan.reminder_at(&t.id, &t.version, t.day, routine, due) != Some(shown)
                    || routine && plan.routine_done(guard(&plan, &t)?, t.day)
                {
                    return Err("这条提醒已处理或时间已更改。");
                }
            }
            let day = t.day.iso();
            if !matches!(
                action,
                "complete" | "pending" | "skip" | "snooze" | "dismiss"
            ) {
                return Err(STALE);
            }
            if plan.rules.contains_key(&t.id) {
                let rule = guard(&plan, &t)?;
                if action == "complete" && !rule.checks.is_empty() {
                    return Err("请逐项完成检查清单。");
                }
                register(
                    state,
                    &day_id(&t.id, &day),
                    "routineDay",
                    json!({"parent":t.id,"day":day,"reminderKey":t.version,"due":due,"resolution":{"action":action,"at":at}}),
                    stamp,
                )?;
            } else {
                let row = state["rows"]
                    .as_array()
                    .and_then(|rows| {
                        rows.iter().find(|r| {
                            r["id"] == t.id && r["deleted"] == false && r["kind"] == "item"
                        })
                    })
                    .ok_or(STALE)?;
                let once = field(row, "schedule")["repeat"] == "once";
                if key(row, "schedule") != t.version
                    || field(row, "done") == true
                    || once && field(row, "schedule")["day"] != day
                    || due <= 0
                {
                    return Err(STALE);
                }
                // Plan::read loads metadata only. Validate the occurrence on
                // the persisted schedule rather than an empty UI projection.
                let schedule = field(row, "schedule");
                let first = date(schedule["day"].as_str().ok_or(STALE)?)?;
                let minute = schedule["minute"]
                    .as_i64()
                    .filter(|m| (0..1440).contains(m))
                    .ok_or(STALE)? as i32;
                let repeat = Repeat::parse(&schedule["repeat"], minute).ok_or(STALE)?;
                let zone = schedule["zone"].as_str().ok_or(STALE)?;
                if t.day < first
                    || !once && repeat.days(first) & (1 << (t.day.weekday() - 1)) == 0
                    || super::alarms::scheduled_at(zone, t.day, minute) != Some(due)
                {
                    return Err(STALE);
                }
                let occurrence = format!("{}_{}_{due}", t.id, t.version);
                let (action, at) = match action {
                    // Match Android's v1 format. A snooze at the original
                    // instant reopens just this occurrence, not the series.
                    "pending"
                        if !once
                            && expected.is_none()
                            && plan
                                .dates
                                .get(&occurrence)
                                .is_some_and(|s| s.action == "complete") =>
                    {
                        ("snooze", due)
                    }
                    "complete" | "snooze" | "dismiss" => (action, at),
                    _ => return Err(STALE),
                };
                register(
                    state,
                    &occurrence,
                    "occurrence",
                    json!({"parent":t.id,"due":due,"resolution":{"action":action,"at":at}}),
                    stamp,
                )?;
                if action == "complete" && once {
                    register(state, &t.id, "item", json!({"done":true}), stamp)?;
                }
            }
        }
        Change::Order(day, seq) => {
            let d = day.iso();
            if seq.is_empty()
                || seq.len() > 1000
                || seq.iter().collect::<HashSet<_>>().len() != seq.len()
            {
                return Err(STALE);
            }
            register(
                state,
                &format!("order_{}", d.replace('-', "")),
                "order",
                json!({"day":d,"sequence":seq}),
                stamp,
            )?
        }
        Change::Details(change) => change.write(state, stamp)?,
        Change::Label(name, add) => {
            if !Details::valid_label(&name) {
                return Err("标签需为 1 至 24 个字符。");
            }
            let labels = state["labelCatalog"].as_array_mut().ok_or(INVALID)?;
            labels.retain(|s| s != &name);
            if add {
                labels.push(json!(name))
            } else {
                for r in state["rows"].as_array_mut().ok_or(INVALID)? {
                    if let Some(a) = r["details"]["labels"]["value"].as_array() {
                        let new: Vec<_> = a.iter().filter(|x| *x != &name).cloned().collect();
                        if new.len() != a.len() {
                            r["details"]["labels"] = json!({"clock":stamp,"actor":1,"value":new});
                        }
                    }
                }
            }
        }
        Change::RemoveFile(expected) => {
            if !plan.current_file(&expected) {
                return Err(STALE);
            }
            let row = state["rows"]
                .as_array_mut()
                .ok_or(INVALID)?
                .iter_mut()
                .find(|row| {
                    row["id"] == expected.id
                        && row["kind"] == "attachment"
                        && row["deleted"] == false
                })
                .ok_or(STALE)?;
            *row = json!({"id":expected.id,"kind":"attachment","deleted":true,"fields":{}});
        }
        Change::Delete(edit) => {
            if !edit.existing() || !edit.current(&plan) {
                return Err(STALE);
            }
            let id = edit.rule.id;
            let rows = state["rows"].as_array_mut().ok_or(INVALID)?;
            if !rows.iter().any(|r| {
                r["id"] == id
                    && r["deleted"] == false
                    && matches!(r["kind"].as_str(), Some("routine" | "item"))
            }) {
                return Err(STALE);
            }
            let mut keys = HashSet::from([id]);
            for _ in 0..2 {
                for row in rows.iter() {
                    if keys.contains(strv(row, "parent")) {
                        keys.insert(row["id"].as_str().ok_or(INVALID)?.to_string());
                    }
                }
            }
            for row in rows {
                if row["id"].as_str().is_some_and(|id| keys.contains(id)) {
                    *row = json!({"id":row["id"],"kind":row["kind"],"deleted":true,"fields":{}});
                }
            }
        }
        Change::Postpone(keys, day) => {
            if keys.is_empty() || keys.len() > state["rows"].as_array().ok_or(INVALID)?.len() {
                return Err(STALE);
            }
            let mut targets = keys.into_iter().collect::<HashMap<_, _>>();
            let mut changes = Vec::new();
            for item in state["rows"].as_array().ok_or(INVALID)? {
                let Some(id) = item["id"].as_str() else {
                    continue;
                };
                let Some(version) = targets.remove(id) else {
                    continue;
                };
                let mut schedule = field(item, "schedule").clone();
                if item["kind"] != "item"
                    || item["deleted"] != false
                    || field(item, "done") != false
                    || key(item, "schedule") != version
                    || schedule["repeat"] != "once"
                    || date(schedule["day"].as_str().ok_or(STALE)?)? >= day
                {
                    return Err(STALE);
                }
                schedule["day"] = json!(day.iso());
                changes.push((id.to_string(), schedule));
            }
            if !targets.is_empty() {
                return Err(STALE);
            }
            for (id, schedule) in changes {
                register(state, &id, "item", json!({"schedule":schedule}), stamp)?
            }
        }
        Change::Move(id, expected, day) => {
            let row = state["rows"]
                .as_array()
                .and_then(|rows| {
                    rows.iter().find(|row| {
                        row["id"] == id && row["kind"] == "item" && row["deleted"] == false
                    })
                })
                .ok_or(STALE)?;
            if key(row, "schedule") != expected {
                return Err(STALE);
            }
            let mut schedule = field(row, "schedule").clone();
            if schedule.is_null() {
                schedule = json!({"minute":-1,"repeat":"once","zone":zone()?})
            }
            if schedule["repeat"] != "once" {
                return Err(STALE);
            }
            schedule["day"] = json!(day.iso());
            register(state, &id, "item", json!({"schedule":schedule}), stamp)?;
        }
        Change::Time(target, minute, repeat) => {
            schedule::write(state, target, minute, repeat, stamp)?
        }
        Change::DayFiles(..) | Change::Files(..) => return Err(STALE),
    }
    Ok(())
}
