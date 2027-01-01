//! Revisions are stored in descending (clock, actor, id) order. A rule
//! dominates every older rule whose effective date is the same or later.
use super::*;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub struct RuleEdit {
    pub rule: Rule,
    // Only the active schedule is compared, not day notes or check marks.
    schedule: Arc<[(String, String)]>,
}
impl RuleEdit {
    pub fn existing(&self) -> bool {
        !self.schedule.is_empty()
    }
    pub fn current(&self, plan: &Plan) -> bool {
        plan.timeline(&self.rule.id)
            .into_iter()
            .map(|r| (&r.effective, &r.version))
            .eq(self.schedule.iter().map(|(d, v)| (d, v)))
    }
}
impl Plan {
    pub fn edit_rule(&self, rule: Rule) -> RuleEdit {
        let schedule = self
            .timeline(&rule.id)
            .into_iter()
            .map(|r| (r.effective.clone(), r.version.clone()))
            .collect();
        RuleEdit { rule, schedule }
    }
    pub fn timeline(&self, id: &str) -> Vec<&Rule> {
        mori_workspace::routines::changes(self.rules.get(id).into_iter().flatten(), |a, b| {
            a.effective < b.effective
        })
    }
    pub fn next_pending(&self, timeline: &[&Rule], from: Day) -> Option<Day> {
        let entries = timeline.iter().copied().filter_map(|r| {
            Some((
                r,
                date(&r.effective).ok()?.epoch(),
                if r.enabled { r.days } else { 0 },
            ))
        });
        mori_workspace::routines::next_pending(from.epoch(), entries, |r, n| {
            Day::from_epoch(n).is_some_and(|day| self.routine_done(r, day))
        })
        .and_then(Day::from_epoch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn schedule_keeps_winners_only_and_rejects_stale_future_edits() {
        let mut data = json!({"rows":[],"labelCatalog":[]});
        let today = Day::new(2026, 12, 22).unwrap();
        let mut base = Rule::new(today, "核对清单".into(), -1).unwrap();
        let id = base.id.clone();
        base.days = 127;
        apply(&mut data, Change::Rule(Plan::default().edit_rule(base)), 1).unwrap();
        let change = |data: &mut Value, day: Day, text: &str, enabled, stamp| {
            let plan = Plan::read(data).unwrap();
            let mut r = plan.rule(&id, day).unwrap().clone();
            r.effective = day.iso();
            r.content = text.into();
            r.enabled = enabled;
            apply(data, Change::Rule(plan.edit_rule(r)), stamp).unwrap();
        };
        change(&mut data, today.add(10), "旧调整", true, 2);
        change(&mut data, today.add(1), "暂停", false, 3);
        let p = Plan::read(&data).unwrap();
        let stale = p.edit_rule(p.rule(&id, today).unwrap().clone());
        change(&mut data, today.add(4), "修改前", true, 4);
        change(&mut data, today.add(4), "修改后", true, 5);
        let mut p = Plan::read(&data).unwrap();
        p.dates.insert(
            day_id(&id, &today.iso()),
            DayRecord {
                action: "complete".into(),
                ..Default::default()
            },
        );
        p.dates.insert(
            day_id(&id, &today.add(4).iso()),
            DayRecord {
                action: "skip".into(),
                ..Default::default()
            },
        );
        let ordered = p.timeline(&id);
        assert_eq!(
            ordered
                .iter()
                .map(|r| r.content.as_str())
                .collect::<Vec<_>>(),
            ["核对清单", "暂停", "修改后"]
        );
        assert_eq!(p.next_pending(&ordered, today), Some(today.add(5)));
        let saved = data.clone();
        assert_eq!(apply(&mut data, Change::Rule(stale.clone()), 6), Err(STALE));
        assert_eq!(apply(&mut data, Change::Delete(stale), 6), Err(STALE));
        assert_eq!(data, saved);
    }
}
