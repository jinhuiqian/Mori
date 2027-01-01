//! Evaluate only on a schedule change, local day rollover or next due time.
//! Use Windows time-zone keys stored in the document, not the current UTC offset.
use super::{planner::Target, *};
use std::{collections::HashMap, mem::zeroed};
use windows_sys::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    System::Time::{
        EnumDynamicTimeZoneInformation, FileTimeToSystemTime, GetDynamicTimeZoneInformation,
        SystemTimeToFileTime, SystemTimeToTzSpecificLocalTimeEx, TzSpecificLocalTimeToSystemTimeEx,
        DYNAMIC_TIME_ZONE_INFORMATION,
    },
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Alarm {
    pub title: String,
    pub target: Target,
    pub at: i64,
    pub due: i64,
    pub checks: bool,
}
#[cfg(test)]
mod rollover;
fn zone_id(v: &DYNAMIC_TIME_ZONE_INFORMATION) -> String {
    let k = &v.TimeZoneKeyName;
    String::from_utf16_lossy(&k[..k.iter().position(|v| *v == 0).unwrap_or(k.len())])
}
// Windows exposes IDs such as China Standard Time. Android requires the
// corresponding IANA ID. Use Windows' ICU data, including DST transitions.
pub(super) fn zone_name(key: &str, to_windows: bool) -> Option<String> {
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    static ICU: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    if key == "UTC" || key == "Etc/UTC" {
        return Some("UTC".into());
    }
    let name = key.encode_utf16().collect::<Vec<_>>();
    if name.len() > 128 || name.is_empty() {
        return None;
    }
    let mut out = [0u16; 128];
    let mut status = 0;
    let count = unsafe {
        let lib = *ICU.get_or_init(|| {
            LoadLibraryExW(
                crate::data::wide("icu.dll").as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            ) as usize
        }) as *mut std::ffi::c_void;
        if lib.is_null() {
            return None;
        }
        if to_windows {
            let f: unsafe extern "C" fn(*const u16, i32, *mut u16, i32, *mut i32) -> i32 =
                std::mem::transmute(GetProcAddress(
                    lib,
                    c"ucal_getWindowsTimeZoneID".as_ptr().cast(),
                )?);
            f(
                name.as_ptr(),
                name.len() as i32,
                out.as_mut_ptr(),
                128,
                &mut status,
            )
        } else {
            let f: unsafe extern "C" fn(
                *const u16,
                i32,
                *const u8,
                *mut u16,
                i32,
                *mut i32,
            ) -> i32 = std::mem::transmute(GetProcAddress(
                lib,
                c"ucal_getTimeZoneIDForWindowsID".as_ptr().cast(),
            )?);
            f(
                name.as_ptr(),
                name.len() as i32,
                std::ptr::null(),
                out.as_mut_ptr(),
                128,
                &mut status,
            )
        }
    };
    if status > 0 || !(1..=80).contains(&count) {
        return None;
    }
    String::from_utf16(&out[..count as usize]).ok()
}
fn zone(key: &str) -> Option<DYNAMIC_TIME_ZONE_INFORMATION> {
    let mapped = zone_name(key, true);
    let key = mapped.as_deref().unwrap_or(key);
    unsafe {
        let mut z = zeroed();
        if GetDynamicTimeZoneInformation(&mut z) != u32::MAX
            && (key.is_empty() || key == zone_id(&z))
        {
            return Some(z);
        }
        for index in 0..1024 {
            if EnumDynamicTimeZoneInformation(index, &mut z) != 0 {
                break;
            }
            if zone_id(&z) == key {
                return Some(z);
            }
        }
    }
    None
}
fn millis(t: &SYSTEMTIME) -> Option<i64> {
    let mut f: FILETIME = unsafe { zeroed() };
    if unsafe { SystemTimeToFileTime(t, &mut f) } == 0 {
        return None;
    }
    Some(((f.dwHighDateTime as i64) << 32 | f.dwLowDateTime as i64) / 10000 - 11644473600000)
}
fn system(ms: i64) -> Option<SYSTEMTIME> {
    let t = ms.checked_add(11644473600000)?.checked_mul(10000)?;
    let f = FILETIME {
        dwLowDateTime: t as u32,
        dwHighDateTime: (t >> 32) as u32,
    };
    let mut value = unsafe { zeroed() };
    (unsafe { FileTimeToSystemTime(&f, &mut value) } != 0).then_some(value)
}
fn due(zone: &DYNAMIC_TIME_ZONE_INFORMATION, day: Day, minute: i32) -> Option<i64> {
    if !(0..1440).contains(&minute) {
        return None;
    }
    let t = SYSTEMTIME {
        wYear: day.year as u16,
        wMonth: day.month as u16,
        wDay: day.day as u16,
        wHour: (minute / 60) as u16,
        wMinute: (minute % 60) as u16,
        ..unsafe { zeroed() }
    };
    let start = millis(&t)?;
    for delta in 0..=180 {
        let local = system(start + delta * 60000)?;
        let mut utc = unsafe { zeroed() };
        if unsafe { TzSpecificLocalTimeToSystemTimeEx(zone, &local, &mut utc) } == 0 {
            continue;
        }
        let candidate = millis(&utc)?;
        for at in [
            candidate - 7200000,
            candidate - 3600000,
            candidate - 1800000,
            candidate,
        ] {
            let mut back = unsafe { zeroed() };
            if unsafe { SystemTimeToTzSpecificLocalTimeEx(zone, &system(at)?, &mut back) } != 0
                && millis(&back) == Some(start + delta * 60000)
            {
                return Some(at);
            }
        }
    }
    None
}
fn local_day(z: &DYNAMIC_TIME_ZONE_INFORMATION, ms: i64) -> Option<Day> {
    let mut local = unsafe { zeroed() };
    if unsafe { SystemTimeToTzSpecificLocalTimeEx(z, &system(ms)?, &mut local) } == 0 {
        return None;
    }
    Day::new(local.wYear.into(), local.wMonth.into(), local.wDay.into())
}
// Index resolved repeat days once on the profile worker. Both calendar
// marks and backlog paging borrow this index, never query Windows per cell.
impl Plan {
    pub(super) fn index_repeats(&mut self) {
        self.completed_days.clear();
        if self.legacy.is_empty() || self.dates.is_empty() {
            return;
        }
        let mut completed: HashMap<&str, Vec<i64>> = HashMap::new();
        for (key, status) in &self.dates {
            if status.action != "complete" || status.due <= 0 {
                continue;
            }
            let Some((owner, stamp)) = key.rsplit_once('_') else {
                continue;
            };
            if stamp == status.due.to_string() {
                completed.entry(owner).or_default().push(status.due)
            }
        }
        if completed.is_empty() {
            return;
        }
        let mut zones = HashMap::new();
        for (base, mask) in &self.legacy {
            let Some(stamps) = completed.remove(format!("{}_{}", base.id, base.version).as_str())
            else {
                continue;
            };
            let Some(z) = zones
                .entry(base.timezone.as_str())
                .or_insert_with(|| zone(&base.timezone))
                .as_ref()
            else {
                continue;
            };
            let mut days = stamps
                .into_iter()
                .filter_map(|stamp| {
                    let day = local_day(z, stamp)?;
                    (day >= base.day
                        && day.year <= 2099
                        && mask & (1 << (day.weekday() - 1)) != 0
                        && due(z, day, base.minute) == Some(stamp))
                    .then_some(day)
                })
                .collect::<Vec<_>>();
            days.sort_unstable();
            days.dedup();
            if !days.is_empty() {
                self.completed_days.insert(base.id.clone(), days);
            }
        }
    }
}
pub(super) fn scheduled_at(name: &str, day: Day, minute: i32) -> Option<i64> {
    if minute < 0 {
        return None;
    }
    due(&zone(name)?, day, minute)
}
pub fn timestamp(row: &Item) -> Option<i64> {
    scheduled_at(&row.timezone, row.day, row.minute)
}
pub fn midnight(today: Day) -> Option<i64> {
    due(&zone("")?, today.add(1), 0)
}

// Borrow only the fields needed for a reminder. A catch-up pass should
// never clone the tasks' attachments, notes or full recurring projections.
#[derive(Clone, Copy)]
struct Occurrence<'a> {
    id: &'a str,
    version: &'a str,
    title: &'a str,
    day: Day,
    rule: Option<&'a planner::Rule>,
}
impl<'a> Occurrence<'a> {
    fn item(row: &'a Item, day: Day) -> Self {
        Self {
            id: &row.id,
            version: &row.version,
            title: &row.text,
            day,
            rule: None,
        }
    }
    fn routine(rule: &'a planner::Rule, day: Day) -> Self {
        Self {
            id: &rule.id,
            version: &rule.version,
            title: &rule.content,
            day,
            rule: Some(rule),
        }
    }
    fn alarm(self, due: i64, at: i64) -> Alarm {
        Alarm {
            at,
            due,
            title: self
                .title
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(120)
                .collect(),
            checks: self.rule.is_some_and(|r| !r.checks.is_empty()),
            target: Target {
                id: self.id.into(),
                version: self.version.into(),
                day: self.day,
            },
        }
    }
}

// Inspect the current date and the preceding weekly cycle, in the schedule's
// own time zone. Once the latest due occurrence is found we must stop even
// if the user handled it. Older ignored days must not come back one by one.
fn weekly<'a>(
    today: Day,
    now: i64,
    mut candidate: impl FnMut(Day) -> Option<(Occurrence<'a>, i64)>,
    visit: &mut impl FnMut(Occurrence<'a>, i64),
) {
    for ago in 0..=7 {
        let Some((row, stamp)) = candidate(today.add(-ago)) else {
            continue;
        };
        visit(row, stamp);
        if stamp <= now {
            break;
        }
    }
}
struct CalendarZone {
    zone: DYNAMIC_TIME_ZONE_INFORMATION,
    today: Day,
    midnight: Option<i64>,
}
fn calendar_zone<'a, 'b>(
    zones: &'b mut HashMap<&'a str, Option<CalendarZone>>,
    key: &'a str,
    now: i64,
) -> Option<&'b CalendarZone> {
    zones
        .entry(key)
        .or_insert_with(|| {
            let zone = zone(key)?;
            let today = local_day(&zone, now)?;
            let midnight = due(&zone, today.add(1), 0).filter(|&at| at > now);
            Some(CalendarZone {
                zone,
                today,
                midnight,
            })
        })
        .as_ref()
}
impl Plan {
    fn visit_reminders<'a>(
        &'a self,
        items: &'a [Item],
        now: i64,
        mut visitor: impl FnMut(Occurrence<'a>, i64, i64),
    ) -> i64 {
        let mut zones = HashMap::new();
        let mut deferred = std::collections::HashSet::new();
        let mut visit = |row: Occurrence<'a>, stamp: i64| {
            let Some(at) =
                self.reminder_at(row.id, row.version, row.day, row.rule.is_some(), stamp)
            else {
                return;
            };
            if row.rule.is_some_and(|r| self.routine_done(r, row.day)) {
                return;
            }
            if at > stamp && !deferred.insert((row.id, stamp)) {
                return;
            }
            visitor(row, stamp, at);
        };
        for row in items
            .iter()
            .filter(|row| !row.routine && !row.repeated && !row.done && row.minute >= 0)
        {
            let Some(z) = calendar_zone(&mut zones, &row.timezone, now) else {
                continue;
            };
            if let Some(stamp) = due(&z.zone, row.day, row.minute) {
                visit(Occurrence::item(row, row.day), stamp)
            }
        }
        for (root, versions) in &self.rules {
            let Some(base) = versions.first() else {
                continue;
            };
            if !versions.iter().any(|r| r.enabled && r.minute >= 0) {
                continue;
            }
            let Some(z) = calendar_zone(&mut zones, &base.zone, now) else {
                continue;
            };
            if !self
                .rule(root, z.today)
                .is_some_and(|r| r.enabled && r.minute >= 0)
            {
                continue;
            }
            weekly(
                z.today,
                now,
                |day| {
                    let rule = self
                        .rule(root, day)
                        .filter(|r| r.occurs(day) && r.minute >= 0)?;
                    Some((
                        Occurrence::routine(rule, day),
                        due(&z.zone, day, rule.minute)?,
                    ))
                },
                &mut visit,
            );
        }
        for (base, days) in self
            .legacy
            .iter()
            .filter(|(row, _)| !row.done && row.minute >= 0)
        {
            let Some(z) = calendar_zone(&mut zones, &base.timezone, now) else {
                continue;
            };
            weekly(
                z.today,
                now,
                |day| {
                    if day < base.day || days & (1 << (day.weekday() - 1)) == 0 {
                        return None;
                    }
                    Some((Occurrence::item(base, day), due(&z.zone, day, base.minute)?))
                },
                &mut visit,
            );
        }
        // A snoozed occurrence may outlive the next regular one. Revalidate
        // its schedule key, instant and current enabled state before delivery.
        for (id, rec) in self
            .dates
            .iter()
            .filter(|(_, r)| r.action == "snooze" && r.at > r.due)
        {
            if let Some((root, suffix)) = id
                .rsplit_once("_day_")
                .filter(|(_, s)| s.len() == 8 && s.bytes().all(|b| b.is_ascii_digit()))
            {
                let Some(day) = Day::parse(&format!(
                    "{}-{}-{}",
                    &suffix[..4],
                    &suffix[4..6],
                    &suffix[6..]
                )) else {
                    continue;
                };
                let Some(rule) = self
                    .rule(root, day)
                    .filter(|r| r.occurs(day) && r.version == rec.reminder_key)
                else {
                    continue;
                };
                let Some(z) = calendar_zone(&mut zones, &rule.zone, now) else {
                    continue;
                };
                if self.rule(root, z.today).is_some_and(|r| r.enabled)
                    && due(&z.zone, day, rule.minute) == Some(rec.due)
                {
                    visit(Occurrence::routine(rule, day), rec.due)
                }
                continue;
            }
            if self.legacy.is_empty() {
                continue;
            }
            let Some((prefix, stamp)) = id.rsplit_once('_') else {
                continue;
            };
            let Some((root, version)) = prefix.rsplit_once('_') else {
                continue;
            };
            if stamp.parse::<i64>().ok() != Some(rec.due) {
                continue;
            }
            let Some((base, days)) = self
                .legacy
                .iter()
                .find(|(v, _)| v.id == root && v.version == version && !v.done)
            else {
                continue;
            };
            let Some(z) = calendar_zone(&mut zones, &base.timezone, now) else {
                continue;
            };
            if let Some(day) = local_day(&z.zone, rec.due)
                .filter(|d| *d >= base.day && days & (1 << (d.weekday() - 1)) != 0)
            {
                if due(&z.zone, day, base.minute) == Some(rec.due) {
                    visit(Occurrence::item(base, day), rec.due)
                }
            }
        }
        // The computer and a paired phone may reach midnight at different
        // instants. Wake on the next boundary without adding a polling timer.
        zones
            .values()
            .flatten()
            .filter_map(|z| z.midnight)
            .min()
            .unwrap_or(i64::MAX)
    }
}
impl App {
    pub fn refresh_alarm(&mut self) {
        let mut best: Option<Alarm> = None;
        let mut count = 0;
        let now = planner::now();
        let mut next = i64::MAX;
        let rollover = self.plan.visit_reminders(&self.items, now, |row, due, at| {
            if at > now {
                next = next.min(at);
            } else {
                count += 1;
            }
            if best
                .as_ref()
                .is_some_and(|v| match (v.at <= now, at <= now) {
                    (true, true) => v.at >= at,
                    (false, false) => v.at <= at,
                    (current, _) => current,
                })
            {
                return;
            }
            best = Some(row.alarm(due, at));
        });
        self.next_alarm = next.min(rollover);
        self.alarm = best;
        self.alarm_count = count;
        if let Some(scroll) = self
            .panel
            .as_ref()
            .filter(|p| p.is_reminder_list())
            .map(|p| p.scroll)
        {
            self.panel = None;
            self.show_reminders(scroll);
            // If another device removed a row while the mouse was held, do
            // not let the release fall through to the next reminder.
            self.controls = Default::default();
        }
    }
    fn includes_alarm(&self, shown: &Alarm) -> bool {
        if self.alarm.as_ref() == Some(shown) {
            return true;
        }
        if self.alarm_count <= 1 {
            return false;
        }
        let mut matches = false;
        self.plan
            .visit_reminders(&self.items, planner::now(), |row, due, at| {
                if due == shown.due
                    && at == shown.at
                    && row.id == shown.target.id
                    && row.day == shown.target.day
                {
                    matches |= row.alarm(due, at) == *shown;
                }
            });
        matches
    }
    fn current_alarm(&mut self, shown: &Alarm) -> bool {
        if self.busy || self.switching {
            return false;
        }
        if shown.at > planner::now() || !self.includes_alarm(shown) {
            self.error = Some("这条提醒已处理或时间已更改。");
            return false;
        }
        true
    }
    pub(super) fn open_alarm(&mut self, shown: &Alarm) -> bool {
        if !self.current_alarm(shown) {
            return false;
        }
        let day = shown.target.day;
        if let Some(message) = self.task_draft_block(day) {
            self.error = Some(message);
            return false;
        }
        if self.panel.is_some()
            || self.editing.is_some()
            || self.editing_fav()
            || self.records.writing
            || self.disk.writing()
        {
            self.error = Some("请先完成当前编辑，再查看提醒。");
            return false;
        }
        self.activate(Action::Page(Page::Todo));
        self.locate_task(&shown.target.id, day);
        true
    }
    pub(super) fn answer_alarm(&mut self, shown: Alarm, op: &'static str) {
        if op == "complete" && shown.checks || !self.current_alarm(&shown) {
            return;
        }
        let at = planner::now() + if op == "snooze" { 600000 } else { 0 };
        self.request(Command::Plan(planner::Change::Resolve(
            shown.target,
            op,
            shown.due,
            at,
            Some(shown.at),
        )));
    }
    pub fn alarm_menu(&mut self) {
        self.show_reminders(0.);
    }
    pub(super) fn show_reminders(&mut self, scroll: f32) {
        let now = planner::now();
        let Some(current) = self.alarm.as_ref().filter(|alarm| alarm.at <= now) else {
            return;
        };
        let mut rows = vec![current.clone()];
        if self.alarm_count > 1 {
            self.plan.visit_reminders(&self.items, now, |row, due, at| {
                if at <= now {
                    let next = row.alarm(due, at);
                    if next != *current {
                        rows.push(next);
                    }
                }
            });
            rows.sort_by_key(|r| std::cmp::Reverse(r.at));
        }
        let mut view = Panel::reminder_list(rows, self.today, &self.book.current);
        view.scroll = scroll;
        self.panel = Some(view);
    }
}
