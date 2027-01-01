use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Repeat {
    Once,
    Daily,
    Weekdays,
    Weekly,
}
impl Repeat {
    pub const ALL: [Self; 4] = [Self::Once, Self::Daily, Self::Weekdays, Self::Weekly];
    pub fn parse(value: &Value, minute: i32) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|r| value == r.key() && (minute >= 0 || *r == Self::Once))
    }
    pub fn days(self, day: Day) -> u8 {
        match self {
            Self::Daily => 127,
            Self::Weekdays => 31,
            Self::Weekly => 1 << (day.weekday() - 1),
            Self::Once => 0,
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Self::Once => "不重复",
            Self::Daily => "每天",
            Self::Weekdays => "工作日",
            Self::Weekly => "每周",
        }
    }
    fn key(self) -> &'static str {
        match self {
            Self::Once => "once",
            Self::Daily => "daily",
            Self::Weekdays => "weekdays",
            Self::Weekly => "weekly",
        }
    }
}

/// A projected repeat may be viewed on a later date. Editing the clock must
/// preserve its original anchor and timezone. Clearing time ends the repeat.
pub(super) fn write(
    state: &mut Value,
    target: Target,
    minute: i32,
    frequency: Repeat,
    stamp: u64,
) -> Result<()> {
    if !(-1..1440).contains(&minute) {
        return Err("时间无效。");
    }
    let row = state["rows"]
        .as_array()
        .and_then(|rows| {
            rows.iter()
                .find(|r| r["id"] == target.id && r["kind"] == "item" && r["deleted"] == false)
        })
        .ok_or(STALE)?;
    if key(row, "schedule") != target.version {
        return Err(STALE);
    }
    let stored = field(row, "schedule");
    let mut schedule = if stored.is_null() {
        json!({"day":target.day.iso(),"zone":zone()?})
    } else {
        stored.clone()
    };
    schedule["minute"] = json!(minute);
    schedule["repeat"] = json!(if minute < 0 { "once" } else { frequency.key() });
    if stored == &schedule {
        return Ok(());
    }
    register(
        state,
        &target.id,
        "item",
        json!({"schedule":schedule}),
        stamp,
    )
}
