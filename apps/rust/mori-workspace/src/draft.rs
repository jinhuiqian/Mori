//! The first-line grammar mirrors TodoNaturalSchedule, TodoScheduleInput and
//! TodoDetails.inline. Parsing happens only after a text change, never on a
//! paint tick. A relative expression is anchored as soon as it is typed.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Day {
    pub year: i32,
    pub month: i32,
    pub day: i32,
}

const WEEK: &str = "一二三四五六日";
impl Day {
    pub fn days(y: i32, m: i32) -> i32 {
        match m {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) => 29,
            2 => 28,
            _ => 0,
        }
    }
    pub fn new(y: i32, m: i32, d: i32) -> Option<Self> {
        ((1..=9999).contains(&y) && (1..=Self::days(y, m)).contains(&d)).then_some(Self {
            year: y,
            month: m,
            day: d,
        })
    }
    pub fn parse(iso: &str) -> Option<Self> {
        let mut parts = iso.split('-');
        let d = Self::new(
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
            parts.next()?.parse().ok()?,
        );
        if parts.next().is_some() {
            None
        } else {
            d
        }
    }
    pub fn epoch(self) -> i64 {
        i64::from(self.serial()) - 719163
    }
    pub fn from_epoch(days: i64) -> Option<Self> {
        if !(10957..=47481).contains(&days) {
            return None;
        }
        let mut day = Self {
            year: 2000 + ((days - 10957) / 365) as i32,
            month: 1,
            day: 1,
        };
        day = day.add((days - day.epoch()) as i32);
        Some(day)
    }
    fn serial(self) -> i32 {
        let y = self.year - 1;
        365 * y + y / 4 - y / 100
            + y / 400
            + (1..self.month)
                .map(|m| Self::days(self.year, m))
                .sum::<i32>()
            + self.day
    }
    pub fn weekday(self) -> i32 {
        (self.serial() - 1).rem_euclid(7) + 1
    }
    fn weekday_label(self) -> char {
        WEEK.chars()
            .nth((self.weekday() - 1) as usize)
            .unwrap_or('日')
    }
    pub fn add(mut self, days: i32) -> Self {
        self.day += days;
        while self.day > Self::days(self.year, self.month) {
            self.day -= Self::days(self.year, self.month);
            self.month += 1;
            if self.month > 12 {
                self.month = 1;
                self.year += 1
            }
        }
        while self.day <= 0 {
            self.month -= 1;
            if self.month < 1 {
                self.month = 12;
                self.year -= 1;
            }
            self.day += Self::days(self.year, self.month);
        }
        self
    }
    pub fn iso(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
    pub fn desktop(self) -> String {
        format!(
            "{}月{}日 · 星期{}",
            self.month,
            self.day,
            self.weekday_label()
        )
    }
    pub fn relative(self, today: Self) -> String {
        match today.serial() - self.serial() {
            1 => "昨天".into(),
            2 => "前天".into(),
            _ if self.year != today.year => {
                format!("{}年{}月{}日", self.year, self.month, self.day)
            }
            _ => format!("{}月{}日", self.month, self.day),
        }
    }
    fn badge(self, today: Self) -> String {
        match self.serial() - today.serial() {
            0 => "今天".into(),
            1 => "明天".into(),
            2 => "后天".into(),
            3..=7 => format!("周{} ({}/{})", self.weekday_label(), self.month, self.day),
            _ => format!("{}月{}日", self.month, self.day),
        }
    }
}
pub fn minute(n: i32) -> String {
    if (0..1440).contains(&n) {
        format!("{:02}:{:02}", n / 60, n % 60)
    } else {
        String::new()
    }
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Draft {
    pub title: String,
    pub day: String,
    pub minute: i32,
    pub badge: String,
    pub labels: Vec<String>,
    pub person: String,
}

impl Draft {
    pub fn meta(&self) -> bool {
        !self.badge.is_empty() || !self.labels.is_empty() || !self.person.is_empty()
    }
}

pub type Target = (Day, i32, bool);
#[derive(Default)]
pub struct Parser {
    anchor: Option<(String, Day, i32)>,
    recognized: Option<Target>,
    ignored: Option<Target>,
}

impl Parser {
    /// A mobile owner keeps only the delay token and the ignored
    /// interpretation. No JNI reference, draft body or global parser.
    pub fn resume(anchor: Option<(String, Day, i32)>, ignored: Option<Target>) -> Self {
        Self {
            anchor,
            ignored,
            recognized: None,
        }
    }
    pub fn anchor(&self) -> Option<(&str, Day, i32)> {
        self.anchor.as_ref().map(|(s, d, m)| (s.as_str(), *d, *m))
    }
    pub fn ignored(&self) -> Option<Target> {
        self.ignored
    }
    pub fn parse_on(&mut self, raw: &str, today: Day, now: i32, selected: Day) -> Option<Draft> {
        self.parse_on_with_details(raw, today, now, selected, &[], "")
    }
    /// Combine explicitly chosen details before interpreting inline tags.
    /// A seventh label or a second assignee must remain in the source text.
    pub fn parse_on_with_details(
        &mut self,
        raw: &str,
        today: Day,
        now: i32,
        selected: Day,
        labels: &[String],
        person: &str,
    ) -> Option<Draft> {
        let mut d = self.parse_seeded(raw, today, now, labels, person)?;
        if self.ignored.is_some() || self.recognized.is_none_or(|(_, _, day)| !day) {
            d.day = selected.iso();
            if !d.badge.is_empty() && selected != today {
                d.badge = format!("{} · {}", selected.badge(today), minute(d.minute))
            }
        }
        Some(d)
    }
    pub fn dismiss(&mut self) {
        self.ignored = self.recognized
    }
    pub fn parse(&mut self, raw: &str, today: Day, now: i32) -> Option<Draft> {
        self.parse_seeded(raw, today, now, &[], "")
    }
    fn parse_seeded(
        &mut self,
        raw: &str,
        today: Day,
        now: i32,
        labels: &[String],
        person: &str,
    ) -> Option<Draft> {
        let raw = raw.trim();
        if raw.is_empty() {
            *self = Self::default();
            return None;
        }
        // Keep the original unmodified for dismissal and notes without a
        // schedule. Only a leading reminder phrase introduces a new boundary.
        let source = ["请提醒我", "提醒我"]
            .into_iter()
            .find_map(|p| raw.strip_prefix(p))
            .map(|s| s.trim_start_matches([' ', '　', '\t', '：', ':', '，', ',']))
            .unwrap_or(raw);
        let delay = duration(source);
        let (base, start) = if let Some((len, _)) = delay {
            let token = &source[..len];
            if self.anchor.as_ref().is_none_or(|(v, _, _)| v != token) {
                self.anchor = Some((token.into(), today, now))
            }
            let (_, day, n) = self.anchor.as_ref()?;
            (*day, *n)
        } else {
            self.anchor = None;
            (today, now)
        };
        let parsed = parse_schedule(source, base, start, delay);
        self.recognized = parsed.as_ref().map(|(t, _)| *t);
        if self.recognized != self.ignored {
            self.ignored = None
        }
        let mut d = Draft {
            day: today.iso(),
            minute: -1,
            labels: labels.to_vec(),
            person: person.to_owned(),
            ..Default::default()
        };
        let cleaned = if let Some(((day, n, _), s)) = parsed.filter(|_| self.ignored.is_none()) {
            d.day = day.iso();
            d.minute = n;
            d.badge = day.badge(base);
            if n >= 0 {
                d.badge.push_str(" · ");
                d.badge.push_str(&minute(n))
            }
            if s == source {
                raw.to_owned()
            } else {
                s
            }
        } else {
            raw.into()
        };
        d.title = extract_details(&cleaned, &mut d.labels, &mut d.person);
        (!d.title.is_empty()).then_some(d)
    }
}

fn decimal(c: char) -> Option<i32> {
    match c {
        '0'..='9' => Some(c as i32 - '0' as i32),
        '０'..='９' => Some(c as i32 - '０' as i32),
        _ => None,
    }
}
fn digits(s: &str, max: usize) -> Option<(i32, usize)> {
    // Return byte offsets into the actual text, even for full-width input.
    let (mut value, mut len) = (0, 0);
    for c in s.chars().take(max) {
        let Some(n) = decimal(c) else {
            break;
        };
        value = value * 10 + n;
        len += c.len_utf8();
    }
    (len != 0).then_some((value, len))
}
fn duration(s: &str) -> Option<(usize, i32)> {
    if s.starts_with("半小时后") {
        return Some(("半小时后".len(), 30));
    }
    let (n, k) = digits(s, 3)?;
    let tail = s[k..].trim_start();
    for (unit, mult) in [("分钟后", 1), ("小时后", 60), ("分后", 1)] {
        if tail.starts_with(unit) {
            return Some((s.len() - tail.len() + unit.len(), n * mult));
        }
    }
    None
}
fn boundary(s: &str, i: usize) -> bool {
    s[..i]
        .chars()
        .next_back()
        .is_none_or(|v| v.is_whitespace() || ",，、。;；:：([（【-—".contains(v))
}
fn embedded_suffix(s: &str) -> bool {
    s.starts_with(['/', '\\', '_', '?', '#', '@', '=', '%'])
        || s.strip_prefix('.')
            .is_some_and(|rest| rest.starts_with(|v: char| v.is_ascii_alphanumeric()))
        || s.strip_prefix('T')
            .is_some_and(|rest| rest.starts_with(|v: char| v.is_ascii_digit()))
}
fn day_suffix(s: &str) -> bool {
    s.starts_with('的') || embedded_suffix(s)
}
fn month_day(s: &str, separator: char) -> Option<(usize, i32, i32)> {
    let (month, mut n) = digits(s, 2)?;
    s[n..].strip_prefix(separator)?;
    n += separator.len_utf8();
    let (day, len) = digits(&s[n..], 2)?;
    n += len;
    if separator == '月' {
        let c = s[n..].chars().next()?;
        if !matches!(c, '日' | '号') {
            return None;
        }
        n += c.len_utf8();
    }
    Some((n, month, day))
}
fn full_date(s: &str) -> Option<(usize, i32, i32, i32)> {
    let (y, n) = digits(s, 4)?;
    if s[..n].chars().count() != 4 {
        return None;
    }
    let sep = s[n..].chars().next()?;
    if !matches!(sep, '年' | '-' | '－' | '/' | '／') {
        return None;
    }
    let start = n + sep.len_utf8();
    let (width, m, d) = month_day(&s[start..], if sep == '年' { '月' } else { sep })?;
    let len = start + width;
    if s[len..].chars().next().and_then(decimal).is_some() {
        return None;
    }
    Some((len, y, m, d))
}
fn day_token(
    first: &str,
    base: Day,
) -> Result<Option<(Day, (usize, usize), Option<&'static str>)>, ()> {
    // Full dates outrank relative dates, then weekdays, then month/day tokens.
    for (i, ch) in first.char_indices() {
        if decimal(ch).is_none() || !boundary(first, i) {
            continue;
        }
        if let Some((n, y, m, d)) = full_date(&first[i..]) {
            if day_suffix(&first[i + n..]) {
                continue;
            }
            if !(2000..=2099).contains(&y) {
                return Err(());
            }
            return Ok(Some((Day::new(y, m, d).ok_or(())?, (i, i + n), None)));
        }
    }
    for (i, _) in first.char_indices() {
        if !boundary(first, i) {
            continue;
        }
        for (token, n, period) in [
            ("大后天", 3, None),
            ("后天", 2, None),
            ("明天", 1, None),
            ("明日", 1, None),
            ("明早", 1, Some("早上")),
            ("明晚", 1, Some("晚上")),
            ("今天", 0, None),
            ("今日", 0, None),
            ("今早", 0, Some("早上")),
            ("今晚", 0, Some("晚上")),
        ] {
            if first[i..].starts_with(token) && !day_suffix(&first[i + token.len()..]) {
                return Ok(Some((base.add(n), (i, i + token.len()), period)));
            }
        }
    }
    for (i, _) in first.char_indices() {
        if !boundary(first, i) {
            continue;
        }
        let raw = &first[i..];
        let name = raw.chars().next().filter(|v| "下本这".contains(*v));
        let tail = &raw[name.map_or(0, char::len_utf8)..];
        let Some(remaining) = tail
            .strip_prefix('周')
            .or_else(|| tail.strip_prefix("星期"))
        else {
            continue;
        };
        let Some(w) = remaining.chars().next() else {
            continue;
        };
        let Some(k) = "一二三四五六日天".chars().position(|c| c == w) else {
            continue;
        };
        let day = k.min(6) as i32 + 1;
        let end = first.len() - remaining.len() + w.len_utf8();
        if day_suffix(&first[end..]) {
            continue;
        }
        let delta = day - base.weekday();
        let diff = match name {
            Some('下') => delta + 7,
            Some(_) => delta,
            _ if delta <= 0 => delta + 7,
            _ => delta,
        };
        return Ok(Some((base.add(diff), (i, end), None)));
    }
    for (i, c) in first.char_indices() {
        if decimal(c).is_none() || !boundary(first, i) {
            continue;
        }
        if let Some((n, m, d)) = month_day(&first[i..], '月') {
            if day_suffix(&first[i + n..]) {
                continue;
            }
            for y in base.year..=(base.year + 8).min(2099) {
                if let Some(day) = Day::new(y, m, d).filter(|v| v.serial() >= base.serial()) {
                    return Ok(Some((day, (i, i + n), None)));
                }
            }
            return Err(());
        }
    }
    Ok(None)
}
fn chinese_digit(s: &str) -> Option<i32> {
    if s == "两" {
        return Some(2);
    }
    if s.chars().count() != 1 {
        return None;
    }
    "零一二三四五六七八九"
        .chars()
        .position(|c| s.starts_with(c))
        .map(|n| n as i32)
}
fn chinese(s: &str) -> Option<i32> {
    if let Some((a, b)) = s.split_once('十') {
        let tens = if a.is_empty() { 1 } else { chinese_digit(a)? };
        let units = if b.is_empty() { 0 } else { chinese_digit(b)? };
        (tens > 0).then_some(tens * 10 + units)
    } else {
        chinese_digit(s)
    }
}
fn cn_len(s: &str) -> usize {
    s.chars()
        .take(3)
        .take_while(|c| "零一二两三四五六七八九十".contains(*c))
        .map(char::len_utf8)
        .sum()
}
fn match_clock(s: &str, implied: Option<&str>) -> Option<(usize, Option<i32>)> {
    let period = ["早上", "上午", "清晨", "中午", "下午", "傍晚", "晚上"]
        .into_iter()
        .find(|p| s.starts_with(p));
    let raw = if let Some(p) = period {
        s[p.len()..].trim_start()
    } else {
        s
    };
    let (hour, n) = if let Some((h, n)) = digits(raw, 2) {
        (Some(h), n)
    } else {
        let n = cn_len(raw);
        if n == 0 {
            return None;
        }
        (chinese(&raw[..n]), n)
    };
    // Chinese input methods may leave a space between a number and 点.
    // Require a time-of-day prefix before accepting this looser form.
    let rest = &raw[n..];
    let rest = if period.is_some() && rest.trim_start().starts_with('点') {
        rest.trim_start()
    } else {
        rest
    };
    let sep = rest.chars().next()?;
    let tail = &rest[sep.len_utf8()..];
    let (minutes, len) = match sep {
        ':' | '：' => {
            let (n, len) = digits(tail, 2)?;
            if tail[..len].chars().count() != 2 {
                return None;
            }
            (Some(n), len)
        }
        '点' => {
            if let Some((v, m)) = [("半", 30), ("整", 0), ("一刻", 15), ("三刻", 45)]
                .into_iter()
                .find(|(v, _)| tail.starts_with(v))
            {
                (Some(m), v.len())
            } else if let Some((n, len)) = digits(tail, 2) {
                (
                    Some(n),
                    len + if tail[len..].starts_with('分') {
                        '分'.len_utf8()
                    } else {
                        0
                    },
                )
            } else {
                let n = cn_len(tail);
                if n > 0 && tail[n..].starts_with('分') {
                    (chinese(&tail[..n]), n + '分'.len_utf8())
                } else {
                    (Some(0), 0)
                }
            }
        }
        _ => return None,
    };
    // A pasted meeting time can carry a 12-hour suffix. Do not turn
    // 3:30 PM into a 03:30 reminder or consume the start of a word.
    let mut consumed = s.len() - tail.len() + len;
    let mut hour = hour;
    if matches!(sep, ':' | '：') && period.is_none() {
        let rest = s[consumed..].trim_start();
        if let Some(tag) = rest
            .get(..2)
            .filter(|v| v.eq_ignore_ascii_case("am") || v.eq_ignore_ascii_case("pm"))
        {
            if !rest[2..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_') {
                consumed = s.len() - rest.len() + 2;
                hour = hour.filter(|h| (1..=12).contains(h)).map(|h| {
                    h % 12
                        + if tag.eq_ignore_ascii_case("pm") {
                            12
                        } else {
                            0
                        }
                });
            }
        }
    }
    let stamp = hour
        .zip(minutes)
        .filter(|(h, m)| *h < 24 && *m < 60)
        .map(|(mut h, m)| {
            match period.or(implied) {
                Some("下午" | "傍晚" | "晚上") if (1..=11).contains(&h) => h += 12,
                Some("中午") if (1..=5).contains(&h) => h += 12,
                Some("上午" | "早上" | "清晨") if h == 12 => h = 0,
                _ => {}
            }
            h * 60 + m
        });
    Some((consumed, stamp))
}
fn skip_time(first: &str, start: usize, tail: &str) -> bool {
    let before = first[..start].chars().next_back();
    before.is_some_and(|v| {
        v.is_ascii_alphanumeric() || decimal(v).is_some() || "_#@＃＠\\/.?&=:%：".contains(v)
    }) || tail.chars().next().and_then(decimal).is_some()
        || embedded_suffix(tail)
        || tail
            .strip_prefix([':', '：'])
            .is_some_and(|part| part.chars().next().and_then(decimal).is_some())
        || [
            "的",
            "建议",
            "说明",
            "要求",
            "意见",
            "原因",
            "问题",
            "注意事项",
            "要点",
        ]
        .iter()
        .any(|v| tail.starts_with(v))
}
fn parse_schedule(
    raw: &str,
    base: Day,
    start: i32,
    delay: Option<(usize, i32)>,
) -> Option<(Target, String)> {
    let first = raw.split('\n').next()?;
    let mut spans = Vec::new();
    let mut when = base;
    let mut stamp = -1;
    let mut has_day = false;
    if let Some((width, mins)) = delay {
        if mins == 0 {
            return None;
        }
        when = base.add((start + mins) / 1440);
        stamp = (start + mins) % 1440;
        has_day = true;
        spans.push((0, width));
    } else {
        let mut implied = None;
        if let Some((date, span, p)) = day_token(first, base).ok()? {
            when = date;
            has_day = true;
            spans.push(span);
            implied = p;
        }
        let mut skip_until = 0;
        for (i, _) in first.char_indices() {
            if i < skip_until {
                continue;
            }
            let Some((n, clock)) = match_clock(&first[i..], implied) else {
                continue;
            };
            skip_until = i + n;
            let tail = &first[i + n..];
            if skip_time(first, i, tail) {
                continue;
            }
            let Some(t) = clock else { continue };
            stamp = t;
            let range = tail
                .trim_start()
                .strip_prefix(['-', '—', '–', '~', '～', '至', '到'])
                .is_some_and(|gap| match_clock(gap.trim_start(), None).is_some());
            if !range {
                spans.push((i, i + n))
            }
            break;
        }
        if stamp < 0 && implied.is_some() {
            stamp = if implied == Some("早上") { 540 } else { 1200 }
        }
    }
    if !has_day && stamp < 0 {
        return None;
    }
    spans.sort_unstable();
    let mut clean = String::new();
    let mut cur = 0;
    for (from, to) in spans {
        if from > cur {
            clean.push_str(&first[cur..from]);
        }
        cur = cur.max(to);
    }
    clean.push_str(&first[cur..]);
    let clean = clean.trim_start_matches(|c: char| c.is_whitespace() || ",，、-:：".contains(c));
    let s = clean.split_whitespace().collect::<Vec<_>>().join(" ") + &raw[first.len()..];
    let s = s.trim();
    Some((
        (when, stamp, has_day),
        if s.is_empty() {
            raw.to_owned()
        } else {
            s.into()
        },
    ))
}

fn extract_details(raw: &str, labels: &mut Vec<String>, person: &mut String) -> String {
    let first = raw.split('\n').next().unwrap_or("");
    let mut out = String::new();
    let mut start = 0usize;
    let mut previous = 0usize;
    for word in first.split_inclusive(char::is_whitespace) {
        let token = word.trim_end();
        let end = start + token.len();
        if let Some(value) = token.strip_prefix(['#', '@', '＃', '＠']).filter(|v| {
            !v.is_empty()
                && !v.contains(['#', '@', '＃', '＠'])
                && !v.chars().any(|c| c.is_control() || c.is_whitespace())
        }) {
            let len = value.encode_utf16().count();
            let duplicate = labels.iter().any(|item| item == value);
            let matched =
                if token.starts_with(['#', '＃']) && len <= 24 && (labels.len() < 6 || duplicate) {
                    if !duplicate {
                        labels.push(value.into());
                    }
                    true
                } else if token.starts_with(['@', '＠']) && len <= 80 && person.is_empty() {
                    *person = value.to_owned();
                    true
                } else {
                    false
                };
            if matched {
                if start > previous {
                    out.push_str(first[previous..start].trim_end());
                }
                previous = end;
            }
        }
        start += word.len();
    }
    out.push_str(&first[previous..]);
    let text = out.trim().to_string() + &raw[first.len()..];
    if text.trim().is_empty() {
        raw.into()
    } else {
        text.trim().into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn typed_details_preserve_overflow_and_unconsumed_names() {
        let today = Day::parse("2026-12-26").unwrap();
        let labels = ["一", "二", "三", "四", "五"].map(String::from);
        let mut parser = Parser::default();
        let raw = "10分钟后 发出清单 #一 #六 #七 @小周\n其他 @原文";
        let d = parser
            .parse_on_with_details(raw, today, 639, today, &labels, "小杨")
            .unwrap();
        assert_eq!(d.title, "发出清单 #七 @小周\n其他 @原文");
        assert_eq!(d.person, "小杨");
        assert_eq!(d.labels, ["一", "二", "三", "四", "五", "六"]);
        assert_eq!(d.minute, 649);
        let back = parser.parse_on(raw, today, 642, today).unwrap();
        assert_eq!(back.person, "小周");
        assert_eq!(back.labels, ["一", "六", "七"]);
        assert_eq!(back.minute, 649);
    }
    fn parse(s: &str) -> Draft {
        Parser::default()
            .parse(s, Day::parse("2026-12-15").unwrap(), 600)
            .unwrap()
    }
    #[test]
    fn natural_language_and_inline_details() {
        let d = parse("明天 15:00 交周报 #工作 #复盘 @林工");
        assert_eq!(
            (
                d.day.as_str(),
                d.minute,
                d.title.as_str(),
                d.person.as_str()
            ),
            ("2026-12-16", 900, "交周报", "林工")
        );
        assert_eq!(d.labels, ["工作", "复盘"]);
        assert_eq!(d.badge, "明天 · 15:00");
        let d = parse("下周五下午三点半 跟进发票");
        assert_eq!(
            (d.day.as_str(), d.minute, d.title.as_str()),
            ("2026-12-25", 930, "跟进发票")
        );
        assert_eq!(parse("明早八点一刻 送样").minute, 495);
        assert_eq!(parse("明晚 送样").minute, 1200);
        assert_eq!(
            parse("明天 09:30–11:15 同步进度").title,
            "09:30–11:15 同步进度"
        );
        assert_eq!(parse("2028年2月29日 记录").day, "2028-02-29");
        assert_eq!(parse("2月29日 记录").day, "2028-02-29");
        assert_eq!(parse("回顾 #工作 #工作 @A @B").title, "回顾 @B");
        for expr in [
            "明天的安排",
            "讨论三点建议",
            "https://10.0.0.1:8080",
            "io@05:32",
            "2026-02-29 内容",
            "01:02:03",
            "周会\n明天 09:30",
        ] {
            let d = parse(expr);
            assert!(d.badge.is_empty(), "{expr}");
            assert_eq!(d.title, expr);
        }
    }
    #[test]
    fn pasted_names_and_full_width_schedules_preserve_the_source() {
        let sample = "提醒我明天下午３点半交付　＃项目　＠小姚\n明天 １０：３０ 是备注";
        let d = parse(sample);
        assert_eq!(d.day, "2026-12-16");
        assert_eq!(d.minute, 930);
        assert_eq!(d.title, "交付\n明天 １０：３０ 是备注");
        assert_eq!(d.labels, ["项目"]);
        assert_eq!(d.person, "小姚");
        assert_eq!(parse("请提醒我：１５分钟后交稿").minute, 615);
        assert_eq!(parse("２０２７／１／２ ０９：１５ 校对").day, "2027-01-02");
        assert_eq!(parse("２０２７／１／２ ０９：１５ 校对").minute, 555);
        assert_eq!(parse("明天 3:30 PM 确认会议").minute, 930);
        assert_eq!(parse("12:01am 收尾").minute, 1);
        assert_eq!(parse("12:25 PM 午餐").minute, 745);
        assert_eq!(parse("09:00 Android 调试").title, "Android 调试");
        assert_eq!(parse("09:00 Amazon 会议").title, "Amazon 会议");
        for raw in [
            "核对 2026-12-28.xlsx",
            "转发 明天.md",
            "请看 周六.png",
            "备份 2026-12-28T03:45:00Z",
            "本地 2026/12/21/资料",
            "邮件 dev@example.org",
            "更新 ２０２６－１２－２８_报表",
            "记录 ０１：０２：０３",
            "提醒我整理资料",
            "脚本 2026-12-28.zip",
        ] {
            let d = parse(raw);
            assert_eq!(d.title, raw, "{raw}");
            assert!(d.badge.is_empty(), "{raw}");
        }
        let mut p = Parser::default();
        let today = Day::parse("2026-12-15").unwrap();
        let raw = "提醒我明天下午三点交付";
        p.parse(raw, today, 0).unwrap();
        p.dismiss();
        assert_eq!(p.parse(raw, today, 1).unwrap().title, raw);
    }

    #[test]
    fn selected_day_applies_to_clocks_but_not_explicit_dates() {
        let today = Day::parse("2026-12-23").unwrap();
        let selected = today.add(5);
        let mut p = Parser::default();
        let at = |p: &mut Parser, s: &str| p.parse_on(s, today, 600, selected).unwrap();
        let d = at(&mut p, "下午 3 点 工程例会 #项目 @小林");
        assert_eq!(d.day, selected.iso());
        assert_eq!(d.minute, 900);
        assert_eq!(d.title, "工程例会");
        let d = at(&mut p, "明天下午3点 开会 #工作 @小林");
        assert_eq!(d.day, today.add(1).iso());
        assert_eq!(d.minute, 900);
        p.dismiss();
        let d = at(&mut p, "明天下午3点 开会 #工作 @小林");
        assert_eq!(d.day, selected.iso());
        assert_eq!(d.title, "明天下午3点 开会");
        assert_eq!(d.labels, ["工作"]);
        assert!(d.badge.is_empty());
    }
    #[test]
    fn relative_time_anchor_and_dismissal() {
        let mut p = Parser::default();
        let day = Day::parse("2026-12-31").unwrap();
        let d = p.parse("15分钟后 看导出", day, 1435).unwrap();
        assert_eq!(d.day, "2027-01-01");
        assert_eq!(d.minute, 10);
        assert_eq!(
            p.parse("15分钟后 看导出完成", day, 1438).unwrap().minute,
            10
        );
        p.dismiss();
        let d = p
            .parse("15分钟后 预算 #1 #2 #3 #4 #5 #6 #7 @小张", day, 1438)
            .unwrap();
        assert_eq!(d.title, "15分钟后 预算 #7");
        assert_eq!(d.labels.len(), 6);
        assert!(d.badge.is_empty());
        assert_eq!(p.parse("半小时后 看导出", day, 1438).unwrap().minute, 28);
    }
}
