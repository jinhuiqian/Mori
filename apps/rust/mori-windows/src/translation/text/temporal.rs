//! Recognize explicit calendar dates and 12-hour times only. No local time
//! zone conversion, guessing a missing year or interpreting numeric 3/4.
use crate::todo::draft::Day;
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

#[derive(Debug, Eq, PartialEq)]
struct Calendar {
    year: Option<i32>,
    month: i32,
    day: i32,
}
impl Calendar {
    fn new(year: Option<i32>, month: i32, day: i32) -> Option<Self> {
        Day::new(year.unwrap_or(2000), month, day)?;
        Some(Self { year, month, day })
    }
    fn chinese(&self) -> String {
        let Self { year, month, day } = self;
        year.map_or_else(
            || format!("{month}月{day}日"),
            |y| format!("{y}年{month}月{day}日"),
        )
    }
}

fn digits(s: &str) -> (&str, &str) {
    s.split_at(s.bytes().take_while(u8::is_ascii_digit).count())
}

fn english(s: &str) -> Option<(usize, Calendar)> {
    if !s.as_bytes().first()?.is_ascii_alphabetic() {
        return None;
    }
    let len = s.bytes().take(11).position(|c| c == b' ')?;
    let head = &s[..len];
    let name = head.strip_suffix('.').unwrap_or(head);
    let month = MONTHS.iter().position(|m| {
        m.eq_ignore_ascii_case(name)
            || m[..3].eq_ignore_ascii_case(name)
            || *m == "September" && name.eq_ignore_ascii_case("Sept")
    })? + 1;
    let (day, tail) = digits(&s[head.len() + 1..]);
    if !(1..=2).contains(&day.len()) || tail.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let mut len = head.len() + 1 + day.len();
    let mut year = None;
    if let Some(after) = tail.strip_prefix(", ").or_else(|| tail.strip_prefix(' ')) {
        let (v, end) = digits(after);
        if v.len() == 4 && !end.starts_with(|c: char| c.is_ascii_alphabetic()) {
            year = Some(v.parse().ok()?);
            len = s.len() - end.len();
        } else if tail.starts_with(", 20") {
            return None;
        }
    }
    if year.is_none() && !head.as_bytes()[0].is_ascii_uppercase() {
        return None;
    }
    Some((len, Calendar::new(year, month as i32, day.parse().ok()?)?))
}

pub(super) fn iso(s: &str) -> Option<(usize, String)> {
    let stamp = s.get(..10)?;
    if s[10..].starts_with(|c: char| c.is_ascii_alphanumeric()) {
        return None;
    }
    let (year, tail) = stamp.split_once('-')?;
    let (month, day) = tail.split_once('-')?;
    if year.len() != 4
        || month.len() != 2
        || day.len() != 2
        || ![year, month, day]
            .iter()
            .all(|v| v.bytes().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    Day::new(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?)?;
    Some((10, stamp.to_owned()))
}
pub(super) fn date(s: &str) -> Option<(usize, String)> {
    let (len, calendar) = english(s)?;
    let mut day = calendar.chinese();
    if let Some((n, stamp)) = s[len..].strip_prefix(" at ").and_then(clock) {
        day.push(' ');
        day.push_str(&stamp);
        return Some((len + 4 + n, day));
    }
    Some((len, day))
}

pub(super) fn clock(s: &str) -> Option<(usize, String)> {
    let (hours, mut rest) = digits(s);
    if !(1..=2).contains(&hours.len()) {
        return None;
    }
    let hour = hours.parse::<u8>().ok()?;
    if !(1..=12).contains(&hour) {
        return None;
    }
    let mut minute = "00";
    let mut second = None;
    let component = |v: &str| v.len() == 2 && v.parse::<u8>().is_ok_and(|v| v < 60);
    if let Some(tail) = rest.strip_prefix(':') {
        (minute, rest) = digits(tail);
        if !component(minute) {
            return None;
        }
        if let Some(tail) = rest.strip_prefix(':') {
            let (v, after) = digits(tail);
            if !component(v) {
                return None;
            }
            second = Some(v);
            rest = after;
        }
    }
    let rest = rest.strip_prefix(' ').unwrap_or(rest);
    let (meridiem, after) = rest.split_at_checked(2)?;
    if after.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    let hour = if meridiem.eq_ignore_ascii_case("am") {
        hour % 12
    } else if meridiem.eq_ignore_ascii_case("pm") {
        hour % 12 + 12
    } else {
        return None;
    };
    let mut text = format!("{hour:02}:{minute}");
    if let Some(sec) = second {
        text.push(':');
        text.push_str(sec);
    }
    let mut n = s.len() - after.len();
    if let Some(zone) = after.strip_prefix(' ') {
        let tag = zone.split(|c: char| !c.is_ascii_alphabetic()).next()?;
        if matches!(tag, "UTC" | "GMT") {
            text.push(' ');
            text.push_str(tag);
            n += 1 + tag.len();
        }
    }
    Some((n, text))
}

// Both English orders describe one instant. Keeping "5 PM on June 18"
// together prevents two independent placeholders from trading positions.
pub(super) fn moment(s: &str) -> Option<(usize, String)> {
    if let Some(day) = date(s) {
        return Some(day);
    }
    let (len, stamp) = clock(s)?;
    if let Some((n, day)) = s[len..].strip_prefix(" on ").and_then(english) {
        return Some((len + 4 + n, format!("{} {stamp}", day.chinese())));
    }
    Some((len, stamp))
}

fn chinese(s: &str) -> Option<(usize, Calendar)> {
    let (first, tail) = digits(s);
    let (year, month, tail) = if first.len() == 4 {
        let after = tail.trim_start().strip_prefix('年')?.trim_start();
        let (month, tail) = digits(after);
        (Some(first.parse().ok()?), month, tail)
    } else {
        (None, first, tail)
    };
    let (day, tail) = digits(tail.trim_start().strip_prefix('月')?.trim_start());
    if !(1..=2).contains(&day.len()) || !(1..=2).contains(&month.len()) {
        return None;
    }
    let tail = tail.trim_start().strip_prefix('日')?;
    Some((
        s.len() - tail.len(),
        Calendar::new(year, month.parse().ok()?, day.parse().ok()?)?,
    ))
}

// Dates such as 2027 年 3 月 1 日 become March 1, 2027. Compare the
// actual dates while continuing to check all unrelated numeric runs.
#[derive(Debug, Eq, PartialEq)]
enum Fact<'a> {
    Number(&'a str),
    Date(Calendar),
}
fn facts(mut s: &str, dates: bool, markers: bool) -> impl Iterator<Item = Fact<'_>> {
    std::iter::from_fn(move || {
        while !s.is_empty() {
            let c = s.as_bytes()[0];
            if markers && c == b'X' {
                let (_, rest) = digits(&s[1..]);
                s = rest;
                continue;
            }
            if dates {
                if let Some((n, date)) = if c.is_ascii_digit() {
                    chinese(s)
                } else {
                    english(s)
                } {
                    s = &s[n..];
                    return Some(Fact::Date(date));
                }
            }
            if c.is_ascii_digit() {
                let (number, rest) = digits(s);
                s = rest;
                return Some(Fact::Number(number));
            }
            s = &s[s.chars().next()?.len_utf8()..];
        }
        None
    })
}
pub(super) fn matching_numbers(source: &str, value: &str, markers: bool) -> bool {
    let dates = source.contains('月') && source.contains('日');
    facts(source, dates, markers).eq(facts(value, dates, markers))
}
// The number can be correct while its unit is wrong. Only intervene for
// recognisable duration pairs, not dates, prices, or arbitrary nouns.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Unit {
    Second,
    Minute,
    Hour,
    Day,
    Week,
    Month,
    Year,
}
fn duration(tail: &str, en: bool) -> Option<Unit> {
    use Unit::*;
    let tail = tail.trim_start();
    if en {
        let mut words = tail.split_ascii_whitespace();
        let mut unit = words.next()?;
        if ["consecutive", "business", "working", "full"]
            .iter()
            .any(|x| unit.eq_ignore_ascii_case(x))
        {
            unit = words.next()?;
        }
        let unit = unit.trim_end_matches(['.', ',', '!', '?', ':', ';']);
        return match unit.trim_end_matches('s') {
            "second" => Some(Second),
            "minute" => Some(Minute),
            "hour" => Some(Hour),
            "day" => Some(Day),
            "week" => Some(Week),
            "month" => Some(Month),
            "year" => Some(Year),
            _ => None,
        };
    }
    let unit = tail.strip_prefix('个').unwrap_or(tail).trim_start();
    [
        ("分钟", Minute),
        ("小时", Hour),
        ("工作日", Day),
        ("星期", Week),
        ("秒", Second),
        ("天", Day),
        ("周", Week),
        ("月", Month),
        ("年", Year),
    ]
    .into_iter()
    .find_map(|(name, kind)| unit.starts_with(name).then_some(kind))
}
pub(super) fn duration_conflict(spans: &[(&str, bool)], value: &str, zh: bool) -> bool {
    for pair in spans.windows(2) {
        let [(num, true), (text, false)] = pair else {
            continue;
        };
        if num.len() > 6
            || !num.as_bytes().first().is_some_and(u8::is_ascii_digit)
            || !num.bytes().all(|c| c.is_ascii_digit())
        {
            continue;
        }
        let Some(unit) = duration(text, zh) else {
            continue;
        };
        if !zh && matches!(unit, Unit::Year | Unit::Month) && !text.trim_start().starts_with('个')
        {
            continue;
        }
        let mut matches = value.match_indices(num).filter(|(i, _)| {
            !value[..*i].ends_with(|c: char| c.is_ascii_digit())
                && !value[*i + num.len()..].starts_with(|c: char| c.is_ascii_digit())
        });
        if let Some((at, _)) = matches.next() {
            if matches.next().is_none()
                && duration(&value[at + num.len()..], !zh).is_some_and(|out| out != unit)
            {
                return true;
            }
        }
    }
    false
}

#[test]
fn civil_dates_and_compact_times_only_with_explicit_evidence() {
    for (input, expect) in [
        ("Mar 15, 2027 at 3:30 PM UTC", "2027年3月15日 15:30 UTC"),
        ("Sept. 30 2028 at 5pm", "2028年9月30日 17:00"),
        ("Feb. 29, 2028", "2028年2月29日"),
    ] {
        assert_eq!(date(input), Some((input.len(), expect.into())));
    }
    for invalid in ["Mar 32", "May 12th", "Feb 29, 2027", "may 5 people"] {
        assert!(date(invalid).is_none());
    }
    for (time, expected) in [("12am", "00:00"), ("12 PM", "12:00"), ("1:05pm", "13:05")] {
        assert_eq!(clock(time), Some((time.len(), expected.into())));
    }
    for invalid in ["5 AMP", "2pm_task", "20:80 PM", "00:25 am", "6:30", "5 am2"] {
        assert!(clock(invalid).is_none());
    }
    assert!(iso("2027-02-29").is_none() && iso("2027-04-10T10:00").is_none());
}
#[test]
fn compare_actual_dates_and_the_remaining_numbers() {
    let cn = "请将 2027 年 3 月 1 日的会议改到 3 月 5 日上午 10 点。";
    let en = "Move the meeting from March 1, 2027 to March 5 at 10 a.m.";
    assert!(matching_numbers(cn, en, false));
    for wrong in [
        en.replace("March 1", "March 2"),
        en.replace("March 5", "May 5"),
        en.replace("2027", "2028"),
        en.replace("10", "11"),
    ] {
        assert!(!matching_numbers(cn, &wrong, false));
    }
    assert!(!matching_numbers("X1 15 X2 30", "X2 X1 30 15", true));
}
