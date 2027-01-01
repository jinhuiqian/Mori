//! Resolve explicit vocal identities and merge intact source phrases.
//! Neither this step nor alignment shifts the supplied sung timestamps.
use super::{key, transcript, Line, Sheet, Text, Word, BACKING, DAY};
use std::collections::HashMap;

fn columns(text: &[u16]) -> usize {
    text.iter().map(|&c| if c < 0x2e80 { 1 } else { 2 }).sum()
}
fn handoffs(lines: Sheet) -> Sheet {
    let mut out = Vec::with_capacity(lines.len());
    let mut source = lines.into_iter();
    while let Some(mut a) = source.next() {
        if let Some(b) = source
            .as_slice()
            .first()
            .filter(|_| !a.text.is_empty() && !a.backing && !a.phrases)
        {
            let delta = b.start - a.start;
            if (1..=300).contains(&delta)
                && a.words.len() >= 4
                && a.words.len() == b.words.len()
                && a.end > a.start
                && a.end <= b.start + 35
                && a.end - a.start <= a.words.len() as i32 * 55
                && b.end - b.start >= delta * 3
                && key(&a.text) == key(&b.text)
            {
                continue;
            }
            let collide = a.timed()
                && b.timed()
                && a.words
                    .last()
                    .is_some_and(|w| w.start + 45 > b.start && w.start < b.end);
            let quick = a.words.is_empty()
                && b.words.is_empty()
                && a.end == 0
                && b.end == 0
                && (1..=375).contains(&delta);
            if (collide || quick)
                && !a.distinct(b)
                && !a.ensemble
                && !b.ensemble
                && !b.text.is_empty()
                && !b.backing
                && !b.phrases
                && a.text.len() + b.text.len() <= 30
            {
                let until = source.as_slice().get(1).map_or(b.start + 3200, |l| l.start);
                if quick && key(&a.text) == key(&b.text) {
                    a.backing = true;
                    a.parallel = true;
                    a.harmony_start = b.start;
                    a.harmony_end = until.min(b.start + 460);
                    source.next();
                } else if columns(&a.text) + columns(&b.text) <= 30 && until - a.start >= 440 {
                    let left = a.text.len() as u32;
                    a.text.extend_from_slice(&[32, 32]);
                    let offset = left + 2;
                    a.text.extend_from_slice(&b.text);
                    if collide {
                        a.words.extend(b.words.iter().map(|w| Word {
                            offset: w.offset + offset,
                            ..*w
                        }));
                        a.end = a.end.max(b.end);
                    } else {
                        a.phrases = true;
                        a.words = vec![
                            Word {
                                start: a.start,
                                end: b.start,
                                offset: 0,
                                length: left,
                            },
                            Word {
                                start: b.start,
                                end: until,
                                offset,
                                length: b.text.len() as u32,
                            },
                        ];
                    }
                    source.next();
                }
            }
        }
        out.push(a);
    }
    out
}

pub(super) fn mark(lines: Sheet) -> Sheet {
    let mut lines = handoffs(lines);
    let mut pairs = HashMap::new();
    let mut previous = Text::new();
    let mut last = None;
    for i in 0..lines.len() {
        lines[i].refrain = false;
        lines[i].ending = false;
        if lines[i].text.is_empty() {
            previous.clear();
            continue;
        }
        let current = key(&lines[i].text);
        if i > 0
            && !previous.is_empty()
            && current != previous
            && current.len() + previous.len() >= 6
            && lines[i].start - lines[i - 1].start <= 10000
        {
            previous.push(10);
            previous.extend_from_slice(&current);
            let j = *pairs.entry(previous).or_insert(i);
            if i > j + 1 && lines[i].start - lines[j].start >= 12000 {
                for n in [j - 1, j, i - 1, i] {
                    lines[n].refrain = true;
                }
            }
        }
        previous = current;
        last = Some(i);
    }
    if let Some(i) = last {
        lines[i].ending = true;
    }
    lines
}

fn affinity(line: &Line, value: &[u16], reference: &[Line]) -> i32 {
    let mut best = 0;
    if !value.is_empty() {
        let first = reference.partition_point(|r| r.start <= line.start - 1251);
        for row in reference[first..]
            .iter()
            .take_while(|r| r.start <= line.start + 1250)
        {
            if key(&row.text) == value {
                best = best.max(2200 - (row.start - line.start).abs());
            }
        }
    }
    best + if line.timed() { 100 } else { 0 }
}

pub(super) fn voices(lines: Sheet, reference: &[Line]) -> Sheet {
    if lines.len() < 2 {
        return lines;
    }
    let mut lane = Sheet::with_capacity(lines.len());
    for mut next in lines {
        if let Some(lead) = lane
            .last_mut()
            .filter(|r| !r.text.is_empty() && !next.text.is_empty())
        {
            let overlap = lead.end.min(next.end) - next.start;
            let shorter = (lead.end - lead.start).min(next.end - next.start);
            let gap = next.start - lead.start;
            let pair = overlap >= 130 && shorter > 0 && (overlap * 2 >= shorter || overlap >= 1350);
            if pair && (gap <= 700 || lead.distinct(&next)) {
                let a = key(&lead.text);
                let b = key(&next.text);
                let same = !a.is_empty() && a == b;
                let identified = lead.distinct(&next);
                if same && gap <= 700 || identified && (gap <= 340 || overlap >= 420) {
                    let first = affinity(lead, &a, reference);
                    let second = affinity(&next, &b, reference);
                    if lead.voice == BACKING
                        || gap <= 340
                            && !lead.backing
                            && next.voice != BACKING
                            && (second > first
                                || second == first && !same && next.words.len() > lead.words.len())
                    {
                        std::mem::swap(lead, &mut next);
                    }
                    if identified {
                        lead.attach(next)
                    } else {
                        lead.end = lead.end.max(next.end)
                    }
                    continue;
                }
            }
        }
        lane.push(next);
    }
    lane
}

fn offsets(base: &[Line], timed: &[Line], limit: i32) -> Vec<i32> {
    let mut seen = HashMap::new();
    for (index, rows) in [base, timed].into_iter().enumerate() {
        for row in rows.iter().filter(|r| r.text.len() >= 3) {
            let k = transcript(&row.text);
            if k.len() < 3 {
                continue;
            }
            let pair = seen.entry(k).or_insert([-1i32, -1i32]);
            pair[index] = if pair[index] == -1 { row.start } else { -2 };
        }
    }
    let mut values = seen
        .into_values()
        .filter_map(|[a, b]| (a >= 0 && b >= 0 && (a - b).abs() <= limit).then_some(b - a))
        .collect::<Vec<i32>>();
    values.sort_unstable();
    values
}

pub(super) fn offset(base: &[Line], timed: &[Line]) -> i32 {
    let values = offsets(base, timed, 4500);
    if values.len() < 3 {
        return 0;
    }
    let median = values[values.len() / 2];
    let stable = values
        .iter()
        .filter(|gap| gap.abs_diff(median) <= 420)
        .count();
    if stable >= 3 && stable * 3 >= values.len() * 2 {
        median
    } else {
        0
    }
}

pub(super) fn same(base: &[Line], candidate: &[Line], live: bool) -> bool {
    if candidate.is_empty() {
        return false;
    }
    if base.is_empty() {
        return true;
    }
    let values = offsets(base, candidate, DAY);
    if values.is_empty() {
        return !live || base.len() < 3;
    }
    let median = values[values.len() / 2];
    if median.abs() > if live { 1100 } else { 3700 } {
        return false;
    }
    let tolerance = if live { 520 } else { 920 };
    let stable = values
        .iter()
        .filter(|gap| gap.abs_diff(median) <= tolerance)
        .count();
    if values.len() < 3 {
        !live || stable == values.len()
    } else {
        stable * 5 >= values.len() * if live { 4 } else { 3 }
    }
}

fn inherit(target: &mut [Line], source: &[Line]) {
    if !source
        .iter()
        .any(|l| l.ensemble || l.voice != 0 || l.backing)
    {
        return;
    }
    for row in target {
        if row.text.is_empty() || row.backing {
            continue;
        }
        let k = transcript(&row.text);
        if k.is_empty() {
            continue;
        }
        let first = source.partition_point(|r| r.start <= row.start - 451);
        let mut matched = source[first..]
            .iter()
            .take_while(|r| r.start <= row.start + 450)
            .filter(|l| transcript(&l.text) == k);
        let Some(f) = matched.next() else { continue };
        if matched.next().is_some() {
            continue;
        }
        row.ensemble |= f.ensemble;
        if row.voice == 0 && f.voice != 0 {
            row.voice = f.voice;
            row.alternate = f.alternate;
        }
        if f.backing && !f.harmony.is_empty() {
            row.harmony.clone_from(&f.harmony);
            row.harmony_words.clone_from(&f.harmony_words);
            row.harmony_start = f.harmony_start;
            row.harmony_end = f.harmony_end;
            row.backing = true;
            row.parallel = f.parallel;
        }
    }
}

fn complete_clock(
    base: &[Line],
    timed: &[Line],
    detailed: usize,
    total: usize,
    alignment: i32,
) -> bool {
    if total < 8 || detailed * 4 < total * 3 || detailed >= total {
        return false;
    }
    let mut original = base.iter().filter(|line| !line.text.is_empty());
    let mut identical = 0;
    let mut paired = 0;
    for line in timed.iter().filter(|l| !l.text.is_empty()) {
        let Some(row) = original.next() else {
            return false;
        };
        if (line.start - row.start - alignment).abs() > 1500 {
            return false;
        }
        if key(&line.text) == key(&row.text) {
            identical += 1;
        }
        paired += 1;
    }
    paired == total && identical * 2 >= total
}

pub(super) fn combine(mut base: Sheet, mut timed: Sheet) -> Sheet {
    if timed.is_empty() {
        return base;
    }
    inherit(&mut timed, &base);
    let mut timed = voices(timed, &base);
    inherit(&mut base, &timed);
    if base.is_empty() {
        return timed;
    }
    let detailed = timed.iter().filter(|line| line.timed()).count();
    if detailed == 0 {
        return base;
    }
    let total = base.iter().filter(|row| !row.text.is_empty()).count();
    let no_clock = !base.iter().any(Line::timed);
    if detailed >= total && no_clock {
        let Some(first) = base.iter().find(|l| !l.text.is_empty()) else {
            return timed;
        };
        if let (Some(end), Some(last)) =
            (timed.last(), base.iter().rev().find(|l| !l.text.is_empty()))
        {
            if timed[0].start <= first.start + 4500 && end.end.max(end.start) >= last.start - 4500 {
                return timed;
            }
        }
    }
    let alignment = offset(&base, &timed);
    if no_clock && complete_clock(&base, &timed, detailed, total, alignment) {
        return timed;
    }
    let keys: Vec<Text> = timed.iter().map(|l| transcript(&l.text)).collect();
    let mut merged = Sheet::with_capacity(base.len());
    let mut next = 0;
    let mut i = 0;
    while i < base.len() {
        let row = &base[i];
        if row.text.is_empty() || row.timed() {
            merged.push(std::mem::take(&mut base[i]));
            i += 1;
            continue;
        }
        let value = transcript(&row.text);
        let mut best = None;
        let mut distance = 1201;
        let expected = row.start + alignment;
        while next < timed.len() && timed[next].start < expected - 1200 {
            next += 1;
        }
        for j in next..timed.len() {
            let candidate = &timed[j];
            if candidate.start > expected + 1200 {
                break;
            }
            let delta = (candidate.start - expected).abs();
            if value.is_empty()
                || keys[j].is_empty()
                || !candidate.timed()
                || delta >= distance
                || merged.last().is_some_and(|l| candidate.start <= l.start)
            {
                continue;
            }
            let mut from = 1;
            let mut to = 1;
            if keys[j] != value {
                if keys[j].len() > value.len() {
                    let mut joined = value.clone();
                    while from < 3 && i + from < base.len() && joined.len() < keys[j].len() {
                        let part = &base[i + from];
                        if part.text.is_empty()
                            || part.timed()
                            || part.start - row.start >= 8500
                            || candidate.end <= part.start + alignment
                        {
                            break;
                        }
                        joined.extend(transcript(&part.text));
                        from += 1;
                    }
                    if joined != keys[j] {
                        continue;
                    }
                } else {
                    let mut joined = keys[j].clone();
                    while to < 3 && j + to < timed.len() && joined.len() < value.len() {
                        let part = &timed[j + to];
                        if !part.timed()
                            || keys[j + to].is_empty()
                            || part.start - candidate.start >= 8500
                        {
                            break;
                        }
                        joined.extend_from_slice(&keys[j + to]);
                        to += 1;
                    }
                    if joined != value {
                        continue;
                    }
                }
            }
            if i + from < base.len() && timed[j + to - 1].start >= base[i + from].start {
                continue;
            }
            best = Some((j, from, to));
            distance = delta;
        }
        if let Some((first, remove, add)) = best {
            for part in &mut timed[first..first + add] {
                merged.push(std::mem::take(part));
            }
            next = first + add;
            i += remove;
        } else {
            merged.push(std::mem::take(&mut base[i]));
            i += 1;
        }
    }
    merged
}
