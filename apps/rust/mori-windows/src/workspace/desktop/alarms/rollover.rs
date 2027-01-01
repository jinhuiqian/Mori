use super::*;
use planner::{DayRecord, Rule};

fn fixed(days: u8) -> Plan {
    let mut plan = Plan::default();
    let rule = Rule {
        id: "r".into(),
        effective: "2026-11-01".into(),
        content: "项目检查".into(),
        days,
        minute: 600,
        zone: "Asia/Shanghai".into(),
        enabled: true,
        checks: vec![],
        version: "7-1".into(),
    };
    plan.rules.insert("r".into(), vec![rule]);
    plan
}
fn collect(plan: &Plan, now: i64) -> (Vec<Alarm>, i64) {
    let mut rows = vec![];
    let next = plan.visit_reminders(&[], now, |v, due, at| rows.push(v.alarm(due, at)));
    rows.sort_by_key(|r| r.due);
    (rows, next)
}
fn monday() -> Day {
    Day::new(2026, 12, 28).unwrap()
}
fn utc(day: Day, hour: i64) -> i64 {
    day.epoch() * 86_400_000 + hour * 3_600_000
}
#[test]
fn overnight_repeat_uses_the_schedule_zone_and_only_last_due_day() {
    let mut plan = fixed(127);
    let day = monday();
    // Tuesday 01:00 in Shanghai, still Monday in UTC.
    let (rows, wake) = collect(&plan, utc(day, 17));
    assert_eq!(wake, utc(day.add(1), 16));
    assert_eq!(rows.len(), 2);
    assert_eq!((rows[0].target.day, rows[0].due), (day, utc(day, 2)));
    assert_eq!(rows[1].target.day, day.add(1));
    plan.dates.insert(
        "r_day_20261228".into(),
        DayRecord {
            action: "dismiss".into(),
            ..Default::default()
        },
    );
    let (rows, _) = collect(&plan, utc(day, 17));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].target.day, day.add(1));
    let (rows, _) = collect(&plan, utc(day.add(1), 2));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].due, utc(day.add(1), 2));
}
#[test]
fn after_weekend_never_revives_completed_skipped_or_disabled_reminders() {
    let day = monday();
    let mut plan = fixed(31);
    let now = utc(day, 1);
    let (rows, _) = collect(&plan, now);
    assert_eq!(
        rows.iter().map(|v| v.target.day).collect::<Vec<_>>(),
        [day.add(-3), day]
    );
    for action in ["skip", "complete", "dismiss"] {
        plan.dates.insert(
            "r_day_20261225".into(),
            DayRecord {
                action: action.into(),
                ..Default::default()
            },
        );
        assert_eq!(collect(&plan, now).0.len(), 1);
    }
    plan.dates.clear();
    let mut version = plan.rules["r"][0].clone();
    version.effective = day.iso();
    version.enabled = false;
    version.version = "9-0".into();
    plan.rules.get_mut("r").unwrap().insert(0, version);
    assert!(collect(&plan, now).0.is_empty());
}
#[test]
fn one_weekly_snooze_survives_a_new_occurrence_without_duplicates() {
    let day = monday();
    let mut plan = fixed(1);
    let due = utc(day, 2);
    plan.dates.insert(
        "r_day_20261228".into(),
        DayRecord {
            action: "snooze".into(),
            reminder_key: "7-1".into(),
            at: due + 600_000,
            due,
            ..Default::default()
        },
    );
    let (rows, _) = collect(&plan, due + 60_000);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].at, due + 600_000);
    let (rows, _) = collect(&plan, utc(day.add(7), 2));
    assert_eq!(rows.len(), 2);
    plan.rules.get_mut("r").unwrap()[0].version = "9-1".into();
    let (rows, _) = collect(&plan, utc(day.add(7), 2));
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].target.day, day.add(7));
}
