//! LRC, enhanced LRC, YRC and TTML time values. All time math is bounded
//! to the input format, never extrapolated from the text.
use super::{equals, finish, space, Line, Sheet, Text, DAY, MAX_LINES};

pub(super) fn number(s: &[u16], limit: i32) -> Option<i32> {
    if s.is_empty() || s.len() > 9 {
        return None;
    }
    let mut n = 0;
    for &ch in s {
        if !(48..=57).contains(&ch) {
            return None;
        }
        n = 10 * n + i32::from(ch - 48);
        if n > limit {
            return None;
        }
    }
    Some(n)
}
fn split(s: &[u16], token: u16) -> Option<(&[u16], &[u16])> {
    let at = s.iter().position(|c| *c == token)?;
    Some((&s[..at], &s[at + 1..]))
}
fn fraction(s: &[u16]) -> Option<i32> {
    number(s, 999_999_999)?;
    let scale = match s.len() {
        1 => 100,
        2 => 10,
        _ => 1,
    };
    Some(number(&s[..s.len().min(3)], DAY)? * scale)
}

pub(super) fn milliseconds(mut s: &[u16]) -> Option<i32> {
    if s.is_empty() || s.len() > 24 {
        return None;
    }
    if s.len() > 2 && s.ends_with(&[109, 115]) {
        return number(&s[..s.len() - 2], DAY);
    }
    if s.last() == Some(&115) {
        s = &s[..s.len() - 1];
    }
    let ms = if let Some((before, after)) = split(s, 46) {
        s = before;
        fraction(after)?
    } else {
        0
    };
    let mut total = 0;
    for (i, part) in s.split(|c| *c == 58).enumerate() {
        if i > 2 || total > DAY / 60000 {
            return None;
        }
        let n = number(part, if i == 0 { DAY / 1000 } else { 59 })?;
        total = total * 60 + n;
    }
    let result = total * 1000 + ms;
    (result <= DAY).then_some(result)
}

pub(super) fn timestamp(stamp: &[u16]) -> Option<i32> {
    let (minutes, after) = split(stamp, 58)?;
    if minutes.len() > 3 {
        return None;
    }
    let min = number(minutes, 999)?;
    let (seconds, ms) = if let Some(sep) = after.iter().position(|c| matches!(c, 44 | 46 | 58)) {
        let fraction_digits = &after[sep + 1..];
        if fraction_digits.len() > 3 {
            return None;
        }
        (&after[..sep], fraction(fraction_digits)?)
    } else {
        (after, 0)
    };
    if seconds.len() > 3 {
        return None;
    }
    Some((min * 60 + number(seconds, 59)?) * 1000 + ms)
}

fn clean(s: &[u16]) -> Text {
    let mut result = Vec::with_capacity(s.len());
    for &ch in s {
        if space(ch) {
            if result.last().is_some_and(|c| *c != 32) {
                result.push(32)
            }
        } else if ch >= 32 {
            result.push(ch)
        }
    }
    if result.last() == Some(&32) {
        result.pop();
    }
    result
}

fn inline(s: &[u16], start: i32, origin: i32) -> Line {
    let mut line = Line {
        start,
        ..Line::default()
    };
    if !s.iter().any(|c| matches!(c, 60 | 91)) {
        line.text = clean(s);
        return line;
    }
    let mut from = start;
    let mut valid = true;
    let mut cursor = 0;
    let mut seek = 0;
    while let Some(at) = s[seek..].iter().position(|c| matches!(c, 60 | 91)) {
        let open = seek + at;
        let close = if s[open] == 60 { 62 } else { 93 };
        let Some(index) = s[open + 1..].iter().position(|c| *c == close) else {
            break;
        };
        let stop = open + 1 + index;
        let Some(tag) = timestamp(&s[open + 1..stop]) else {
            seek = open + 1;
            continue;
        };
        let to = start + tag - origin;
        if to < from || to - start > 120000 {
            valid = false;
        }
        line.append(&s[cursor..open], from, to);
        from = to;
        cursor = stop + 1;
        seek = cursor;
    }
    line.append(&s[cursor..], from, from + 1);
    if cursor == 0 || !valid || line.words.len() < 2 {
        line.words.clear()
    } else if from > start && line.words.last().is_some_and(|w| w.end == from) {
        line.end = from
    }
    line
}

pub(super) fn lrc(s: &[u16]) -> Sheet {
    let mut lines = Sheet::new();
    let mut offset = 0;
    for raw in s.split(|c| *c == 10) {
        let mut row = raw.strip_prefix(&[0xfeff]).unwrap_or(raw);
        if row.len() >= 8 && equals(&row[..8], "[offset:") {
            row = &row[8..];
            let negative = row.first() == Some(&45);
            if negative || row.first() == Some(&43) {
                row = &row[1..];
            }
            let value = split(row, 93).map_or(row, |pair| pair.0);
            if let Some(delta) = number(value, 60000) {
                offset = if negative { -delta } else { delta }
            }
            continue;
        }
        let mut times = [0; 32];
        let mut n = 0;
        while row.first() == Some(&91) {
            let Some((tag, rest)) = split(&row[1..], 93) else {
                break;
            };
            let Some(t) = timestamp(tag) else { break };
            if n == times.len() {
                return Sheet::new();
            }
            times[n] = t;
            n += 1;
            row = rest;
        }
        if n == 0 || row.len() > 8192 {
            continue;
        }
        if lines.len() + n > MAX_LINES {
            return Sheet::new();
        }
        for &time in &times[..n] {
            let line = inline(row, time, times[0]);
            if line.text.len() <= 512 {
                lines.push(line);
            }
        }
    }
    let shift = |t: i32| (t - offset).max(0);
    for l in &mut lines {
        l.start = shift(l.start);
        if l.end != 0 {
            l.end = shift(l.end);
        }
        for w in &mut l.words {
            w.start = shift(w.start);
            w.end = shift(w.end);
        }
    }
    finish(lines)
}

fn karaoke_tag(s: &[u16]) -> Option<(usize, i32, i32)> {
    if s.len() < 5 || s[0] != 40 {
        return None;
    }
    let close = s[..s.len().min(40)].iter().position(|c| *c == 41)?;
    let (a, rest) = split(&s[1..close], 44)?;
    let b = if let Some((span, option)) = split(rest, 44) {
        number(option, DAY)?;
        span
    } else {
        rest
    };
    Some((close + 1, number(a, DAY)?, number(b, 120000)?))
}
pub(super) fn yrc(s: &[u16]) -> Sheet {
    let mut lines = Sheet::new();
    for raw in s.split(|c| *c == 10) {
        let row = raw.strip_prefix(&[0xfeff]).unwrap_or(raw);
        if row.len() > 16384 || row.first() != Some(&91) {
            continue;
        }
        let Some((tag, mut row)) = split(&row[1..], 93) else {
            continue;
        };
        let Some((at, span)) = split(tag, 44) else {
            continue;
        };
        let (Some(start), Some(duration)) = (number(at, DAY), number(span, 120000)) else {
            continue;
        };
        if duration <= 0 || start + duration > DAY {
            continue;
        }
        let mut line = Line {
            start,
            end: start + duration,
            ..Line::default()
        };
        let mut relative = None;
        while let Some((cut, at, length)) = karaoke_tag(row) {
            let relative = *relative
                .get_or_insert(start > 0 && (at == 0 || at < start - 500) && at < duration);
            let from = if relative { start + at } else { at };
            if from < start - 500
                || from > line.end + 500
                || from + length > DAY
                || line.words.last().is_some_and(|w| from < w.start)
            {
                break;
            }
            row = &row[cut..];
            let stop = row
                .iter()
                .enumerate()
                .find_map(|(i, c)| (*c == 40 && karaoke_tag(&row[i..]).is_some()).then_some(i))
                .unwrap_or(row.len());
            line.append(&row[..stop], from, from + length);
            row = &row[stop..];
        }
        if row.is_empty() && !line.words.is_empty() {
            lines.push(line);
        }
        if lines.len() > MAX_LINES {
            return Vec::new();
        }
    }
    finish(lines)
}
