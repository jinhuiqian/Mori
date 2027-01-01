//! Use the same date-only paging engine as Android. Materialize only the
//! pages requested by the user. Rebuild a consistent prefix after a change.
use super::*;
use std::collections::{HashMap, HashSet};
mod view;
const PAGE: usize = 60;
const INVALID: &str = "无法读取未完成清单，请刷新后重试。";
#[derive(Default)]
pub(super) struct Pending {
    pub group: u8,
    pub extra: usize,
    pub layout: Option<(u64, u32, u32)>,
    pub return_scroll: f32,
    // Return once to the filtered list that led to the day view. Keep
    // identity and geometry only, never the old row indices or text.
    pub resume: Option<(f32, Option<TaskPosition>)>,
    pub lines: Vec<u8>,
    pub(crate) dates: Vec<String>,
    pub(super) attachments: attachments::FileRows,
    pub(super) movable: usize,
    pub more: bool,
    pub today: usize,
    pub overdue: usize,
    pub groups: Vec<u8>,
}
#[test]
fn pending_reschedule_validates_the_entire_selection_before_updating() {
    use planner::{apply, register, Change};
    use serde_json::json;
    let mut state = json!({"rows":[],"labelCatalog":[]});
    let day = Day::parse("2026-12-23").unwrap();
    for (id, repeat) in [("a", "once"), ("b", "once"), ("rule", "weekly")] {
        register(
            &mut state,
            id,
            "item",
            json!({"done":false,"content":"报告",
            "schedule":{"day":"2026-12-21","minute":520,"zone":"Asia/Shanghai","repeat":repeat}}),
            5,
        )
        .unwrap();
    }
    let old = state.clone();
    let item = |id: &str| (id.to_string(), "5-1".to_string());
    for bad in [item("missing"), item("rule"), ("b".into(), "4-1".into())] {
        assert!(apply(&mut state, Change::Postpone(vec![item("a"), bad], day), 6).is_err());
        assert_eq!(state, old);
    }
    apply(
        &mut state,
        Change::Postpone(vec![item("a"), item("b")], day),
        6,
    )
    .unwrap();
    let saved = &state["rows"];
    for n in [0, 1] {
        let schedule = &saved[n]["fields"]["schedule"]["value"];
        assert_eq!(schedule["day"], "2026-12-23");
        assert_eq!(schedule["minute"], 520);
        assert_eq!(schedule["zone"], "Asia/Shanghai");
        assert_eq!(
            saved[n]["fields"]["content"],
            old["rows"][n]["fields"]["content"]
        );
    }
    assert_eq!(saved[2], old["rows"][2]);
}
#[test]
fn backlog_projects_recurrences_once_per_day_with_history_and_paging() {
    let today = Day::parse("2026-12-23").unwrap();
    let mut plan = Plan::default();
    let id = "work";
    let rule = |begin: Day, enabled| planner::Rule {
        id: id.into(),
        effective: begin.iso(),
        version: begin.iso(),
        content: "核对材料".into(),
        days: 127,
        minute: -1,
        zone: "UTC".into(),
        enabled,
        checks: vec![],
    };
    plan.rules.insert(
        id.into(),
        vec![
            rule(today.add(3), true),
            rule(today.add(1), false),
            rule(today.add(-90), true),
        ],
    );
    for (n, value) in [(1, "skip"), (2, "complete"), (3, "dismiss")] {
        plan.dates.insert(
            planner::attachment_key(id, today.add(-n)),
            planner::DayRecord {
                action: value.into(),
                ..Default::default()
            },
        );
    }
    let mut page = Pending::default();
    let mut visible = vec![];
    let mut rows = plan.project(today);
    page.refresh(&mut rows, &plan, today, &mut visible).unwrap();
    assert_eq!((page.today, page.overdue, page.more), (1, 87, true));
    assert_eq!(visible.len(), 60);
    assert_eq!(rows[visible[0]].day, today);
    assert_eq!(rows[visible[1]].day, today.add(-4));
    page.append();
    let mut rows = plan.project(today);
    page.refresh(&mut rows, &plan, today, &mut visible).unwrap();
    assert_eq!(visible.len(), 89);
    assert_eq!(rows[visible[0]].day, today);
    assert_eq!(rows[visible[1]].day, today.add(-4));
    assert_eq!(rows[*visible.last().unwrap()].day, today.add(3));
    assert!(!page.more);
    page.group = 3;
    page.extra = 0;
    page.refresh(&mut plan.project(today), &plan, today, &mut visible)
        .unwrap();
    assert_eq!(visible.len(), 1);
}
enum Source<'a> {
    Once(usize),
    Fixed(&'a planner::Rule),
    Repeat(&'a Item),
}
struct Span<'a> {
    id: &'a str,
    source: Source<'a>,
    begin: Day,
    end: Day,
    mask: u8,
    created: i64,
    handled: std::borrow::Cow<'a, [Day]>,
}
fn date(s: &str) -> Option<Day> {
    if s.len() != 8 || !s.bytes().all(|v| v.is_ascii_digit()) {
        return None;
    }
    Day::new(
        s[..4].parse().ok()?,
        s[4..6].parse().ok()?,
        s[6..].parse().ok()?,
    )
}
fn touched(plan: &Plan) -> HashMap<&str, HashSet<Day>> {
    let mut result: HashMap<&str, HashSet<Day>> = HashMap::new();
    for (key, record) in &plan.dates {
        if !matches!(record.action.as_str(), "skip" | "dismiss" | "complete") {
            continue;
        }
        if let Some((id, s)) = key.rsplit_once("_day_") {
            if let Some(day) = date(s) {
                result.entry(id).or_default().insert(day);
            }
        }
    }
    for key in &plan.checked {
        for (i, _) in key.match_indices("_c_") {
            let id = &key[..i];
            if !plan.rules.contains_key(id) {
                continue;
            }
            if let Some(day) = key.get(i + 3..i + 11).and_then(date) {
                result.entry(id).or_default().insert(day);
            }
        }
    }
    result
}
fn spans<'a>(items: &'a [Item], plan: &'a Plan) -> (Vec<Span<'a>>, Vec<usize>) {
    let until = Day::new(2099, 12, 31).unwrap();
    let mut input = Vec::with_capacity(items.len() + plan.rules.len() + plan.legacy.len());
    let mut undated = Vec::new();
    for (i, r) in items
        .iter()
        .enumerate()
        .filter(|(_, r)| !r.done && !r.routine && !r.repeated)
    {
        if r.undated {
            undated.push(i);
            continue;
        }
        input.push(Span {
            id: &r.id,
            source: Source::Once(i),
            begin: r.day,
            end: r.day,
            mask: 127,
            created: r.created,
            handled: Default::default(),
        });
    }
    undated.sort_by_key(|i| &items[*i].id);
    let dates = touched(plan);
    for (id, rules) in &plan.rules {
        // Rule versions are newest-first. Each earlier version can govern
        // only the days before every newer change.
        let mut end = until;
        let mut changed: Vec<Day> = dates
            .get(id.as_str())
            .into_iter()
            .flatten()
            .copied()
            .collect();
        changed.sort_unstable();
        for rule in rules {
            let Some(begin) = Day::parse(&rule.effective) else {
                continue;
            };
            if begin > end {
                continue;
            }
            if rule.enabled && rule.days != 0 {
                let first = changed.partition_point(|d| *d < begin);
                let last = changed.partition_point(|d| *d <= end);
                let handled = changed[first..last]
                    .iter()
                    .copied()
                    .filter(|&day| {
                        if !rule.occurs(day) {
                            return false;
                        }
                        if plan
                            .record(id, day)
                            .is_some_and(|v| matches!(v.action.as_str(), "skip" | "dismiss"))
                        {
                            return true;
                        }
                        if rule.checks.is_empty() {
                            plan.record(id, day).is_some_and(|v| v.action == "complete")
                        } else {
                            let t = rule.target(day);
                            rule.checks.iter().all(|(key, _)| plan.checked(&t, key))
                        }
                    })
                    .collect();
                input.push(Span {
                    id,
                    source: Source::Fixed(rule),
                    begin,
                    end,
                    mask: rule.days,
                    created: plan.routine_created.get(id).copied().unwrap_or_default(),
                    handled,
                });
            }
            end = begin.add(-1);
        }
    }
    for (base, mask) in &plan.legacy {
        input.push(Span {
            id: &base.id,
            source: Source::Repeat(base),
            begin: base.day,
            end: until,
            mask: *mask,
            created: base.created,
            handled: std::borrow::Cow::Borrowed(plan.completed(&base.id)),
        })
    }
    input.sort_unstable_by(|a, b| (a.id, a.begin).cmp(&(b.id, b.begin)));
    (input, undated)
}
impl Pending {
    pub fn append(&mut self) {
        if self.more {
            self.extra = self.extra.saturating_add(PAGE);
        }
    }
    pub fn refresh(
        &mut self,
        items: &mut Vec<Item>,
        plan: &Plan,
        today: Day,
        visible: &mut Vec<usize>,
    ) -> Result<(), &'static str> {
        self.project(items, plan, today, visible, PAGE.saturating_add(self.extra))
    }
    pub fn project(
        &mut self,
        items: &mut Vec<Item>,
        plan: &Plan,
        today: Day,
        visible: &mut Vec<usize>,
        limit: usize,
    ) -> Result<(), &'static str> {
        let (spans, undated) = spans(items, plan);
        let ranks = plan
            .order
            .get(&today.iso())
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(i, id)| (id.as_str(), i as i64))
            .collect::<HashMap<_, _>>();
        let mut words = Vec::with_capacity((spans.len() * 7 + 5).max(mori_sync::MIN_PENDING_WORDS));
        words.extend([
            today.epoch(),
            self.group as i64,
            0,
            spans.len() as i64,
            undated.len() as i64,
        ]);
        let mut previous = None;
        let mut owner = 0;
        for span in &spans {
            if previous.is_some() && previous != Some(span.id) {
                owner += 1
            }
            previous = Some(span.id);
            let rank = ranks.get(span.id).copied().unwrap_or(i32::MAX as i64);
            words.extend([
                owner,
                span.begin.epoch(),
                span.end.epoch(),
                span.mask as i64,
                rank,
                span.created,
                span.handled.len() as i64,
            ]);
            words.extend(span.handled.iter().map(|d| d.epoch()))
        }
        words.resize(words.len().max(mori_sync::MIN_PENDING_WORDS), 0);
        // The shared API writes at most 183 words in place. Restore just
        // that prefix when the island asks for another chunk of this list.
        let mut header = [0i64; mori_sync::MIN_PENDING_WORDS];
        header.copy_from_slice(&words[..mori_sync::MIN_PENDING_WORDS]);
        let mut result = Vec::with_capacity(limit.min(PAGE));
        loop {
            words[..header.len()].copy_from_slice(&header);
            words[2] = result.len() as i64;
            let count =
                usize::try_from(mori_sync::pending_page(&mut words)).map_err(|_| INVALID)?;
            self.overdue = words[0] as usize;
            self.today = words[1] as usize;
            let take = count.min(limit - result.len());
            self.more = words[2] != 0 || take < count;
            for row in words[3..].chunks_exact(3).take(take) {
                result.push([row[0], row[1], row[2]]);
            }
            if count == 0 || !self.more || result.len() >= limit {
                break;
            }
        }
        self.groups.clear();
        visible.clear();
        if result.is_empty() {
            return Ok(());
        }
        let mut appended = Vec::new();
        let daily = items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.day == today && (item.routine || item.repeated))
            .map(|(i, r)| (r.id.as_str(), i))
            .collect::<HashMap<_, _>>();
        for entry in result {
            let (group, index) = (entry[0] as u8, entry[1] as usize);
            self.groups.push(group);
            if group == 4 {
                visible.push(*undated.get(index).ok_or(INVALID)?);
                continue;
            }
            let day = Day::from_epoch(entry[2]).ok_or(INVALID)?;
            let span = spans.get(index).ok_or(INVALID)?;
            if let Source::Once(i) = span.source {
                visible.push(i);
                continue;
            }
            if day == today {
                if let Some(&i) = daily.get(span.id) {
                    visible.push(i);
                    continue;
                }
            }
            let item = match span.source {
                Source::Fixed(rule) => plan.routine_item(rule, day),
                Source::Repeat(base) => Item {
                    day,
                    done: false,
                    ..base.clone()
                },
                Source::Once(_) => unreachable!(),
            };
            visible.push(items.len() + appended.len());
            appended.push(item);
        }
        items.extend(appended);
        Ok(())
    }
}
