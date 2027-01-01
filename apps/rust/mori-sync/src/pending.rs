//! Date-only pending-task projection. Hosts resolve each rule/timestamp in
//! their own time zone and expose no IDs, labels, text or attachment metadata.
//! A deep overdue offset is located by rank, never by materializing old pages.
use crate::{INVALID, MAX_TODO_ROWS};
use std::cmp::Reverse;
use std::collections::BinaryHeap;

pub const MAX_PENDING_WORDS: usize = 5 + MAX_TODO_ROWS * 8;
pub const MIN_PENDING_WORDS: usize = 183;
const PAGE: usize = 60;
const FIRST: i64 = 10957; // 2000-01-01 in UTC epoch days
const LAST: i64 = 47481; // 2099-12-31
const ALL: i64 = 0;
const TODAY: i64 = 1;
const OVERDUE: i64 = 2;
const FUTURE: i64 = 3;
const UNDATED: i64 = 4;
const DUE: i64 = 5;
const SUMMARY: i64 = 6;

fn weekday(day: i64) -> u8 {
    // Epoch day zero was a Thursday. The shared mask starts at Monday.
    1u8 << ((day + 3).rem_euclid(7) as u32)
}
struct Span<'a> {
    owner: i64,
    start: i64,
    end: i64,
    mask: u8,
    rank: i64,
    created: i64,
    handled: &'a [i64],
}
impl Span<'_> {
    fn occurs(&self, day: i64) -> bool {
        day >= self.start && day <= self.end && self.mask & weekday(day) != 0
    }
    fn open(&self, day: i64) -> bool {
        self.occurs(day) && self.handled.binary_search(&day).is_err()
    }
    fn count_through(&self, last: i64) -> usize {
        if last < self.start {
            return 0;
        }
        let n = self.end.min(last) - self.start + 1;
        let weeks = (n / 7) as usize * self.mask.count_ones() as usize;
        let extra = (0..n % 7)
            .filter(|i| self.mask & weekday(self.start + i) != 0)
            .count();
        weeks + extra - self.handled.partition_point(|&d| d <= last)
    }
    fn next(&self, from: i64, forward: bool) -> Option<i64> {
        let step = if forward { 1 } else { -1 };
        let mut day = if forward {
            self.start.max(from)
        } else {
            self.end.min(from)
        };
        // At most seven days to the next weekday, plus explicit handled days.
        while day >= self.start && day <= self.end {
            if self.open(day) {
                return Some(day);
            }
            day += step;
        }
        None
    }
}
fn spans(input: &[i64], count: usize) -> Option<Vec<Span<'_>>> {
    let mut cursor = 5;
    let mut rows = Vec::with_capacity(count);
    let mut prior = -1;
    let mut handled_count = 0;
    for _ in 0..count {
        let row = input.get(cursor..cursor + 7)?;
        let [owner, start, end, mask, rank, created, n] = <[i64; 7]>::try_from(row).ok()?;
        if owner < prior
            || owner < 0
            || start < FIRST
            || end > LAST
            || start > end
            || !(1..=127).contains(&mask)
            || !(0..=MAX_TODO_ROWS as i64).contains(&n)
        {
            return None;
        }
        prior = owner;
        cursor += 7;
        handled_count += n as usize;
        if handled_count > MAX_TODO_ROWS {
            return None;
        }
        let handled = input.get(cursor..cursor + n as usize)?;
        cursor += n as usize;
        let span = Span {
            owner,
            start,
            end,
            mask: mask as u8,
            rank,
            created,
            handled,
        };
        if handled.windows(2).any(|pair| pair[0] >= pair[1])
            || handled.iter().any(|&day| !span.occurs(day))
        {
            return None;
        }
        rows.push(span);
    }
    if input.len() != cursor.max(MIN_PENDING_WORDS) {
        return None;
    }
    Some(rows)
}

struct Page {
    skip: usize,
    entries: Vec<[i64; 3]>,
}
impl Page {
    fn full(&self) -> bool {
        self.entries.len() > PAGE
    }
    fn skip_group(&mut self, n: usize) -> bool {
        if self.skip < n {
            return false;
        }
        self.skip -= n;
        true
    }
    fn push(&mut self, group: i64, index: usize, day: i64) {
        if self.skip > 0 {
            self.skip -= 1
        } else if !self.full() {
            self.entries.push([group, index as i64, day])
        }
    }
    fn today(&mut self, rows: &[Span<'_>], today: i64, count: usize) {
        if self.skip_group(count) {
            return;
        }
        let mut indices = Vec::with_capacity(count);
        for (i, row) in rows.iter().enumerate() {
            if row.open(today) {
                indices.push(i)
            }
        }
        indices.sort_unstable_by_key(|&i| (rows[i].rank, rows[i].created, i));
        for i in indices {
            self.push(TODAY, i, today);
            if self.full() {
                break;
            }
        }
    }
    fn past(&mut self, rows: &[Span<'_>], yesterday: i64, total: usize) {
        if self.full() || self.skip_group(total) {
            return;
        }
        let mut before = yesterday.min(LAST);
        if self.skip > 0 {
            // Count completed weeks arithmetically. Binary search the first
            // day contributing to this page in newest-first order.
            let newer =
                |day: i64| total - rows.iter().map(|s| s.count_through(day - 1)).sum::<usize>();
            let (mut low, mut high) = (FIRST, before + 1);
            while low + 1 < high {
                let mid = low + (high - low) / 2;
                if newer(mid) > self.skip {
                    low = mid
                } else {
                    high = mid
                }
            }
            self.skip -= newer(low + 1);
            for (i, span) in rows.iter().enumerate() {
                if span.open(low) {
                    self.push(OVERDUE, i, low);
                    if self.full() {
                        return;
                    }
                }
            }
            before = low - 1;
        }
        let mut next: BinaryHeap<_> = rows
            .iter()
            .enumerate()
            .filter_map(|(i, span)| span.next(before, false).map(|day| (day, Reverse(i))))
            .collect();
        while let Some((day, Reverse(i))) = next.pop() {
            self.push(OVERDUE, i, day);
            if self.full() {
                return;
            }
            if let Some(prior) = rows[i].next(day - 1, false) {
                next.push((prior, Reverse(i)))
            }
        }
    }
    fn future(&mut self, rows: &[Span<'_>], tomorrow: i64) {
        if self.full() {
            return;
        }
        // All segments of the same parent are contiguous in the caller's
        // ordinal ID order. Include just its nearest unresolved occurrence.
        let mut dates = Vec::new();
        let mut from = 0;
        while from < rows.len() {
            let mut index = from;
            let mut best = None;
            while index < rows.len() && rows[index].owner == rows[from].owner {
                if let Some(day) = rows[index].next(tomorrow, true) {
                    if best.is_none_or(|key| (day, index) < key) {
                        best = Some((day, index))
                    }
                }
                index += 1;
            }
            if let Some(when) = best {
                dates.push(when)
            }
            from = index;
        }
        if self.skip_group(dates.len()) {
            return;
        }
        dates.sort_unstable();
        for (day, index) in dates {
            self.push(FUTURE, index, day);
            if self.full() {
                return;
            }
        }
    }
    fn undated(&mut self, n: usize) {
        if self.full() || self.skip_group(n) {
            return;
        }
        let start = self.skip;
        self.skip = 0;
        for i in start..n {
            self.push(UNDATED, i, 0);
            if self.full() {
                break;
            }
        }
    }
}

/// Read [today, scope, offset, span count, undated count] and dated segments
/// [ordinal parent, start, end, weekdays, day rank, created, count, ...dates].
/// Return row count. The output starts with [overdue, dueToday, more] followed
/// by [category, host span/undated index, epoch day] for the visible rows.
pub fn pending_page(words: &mut [i64]) -> i32 {
    if !(MIN_PENDING_WORDS..=MAX_PENDING_WORDS).contains(&words.len()) {
        return INVALID;
    }
    let (today, group, offset, n, undated) = (words[0], words[1], words[2], words[3], words[4]);
    if i32::try_from(today).is_err()
        || !(ALL..=SUMMARY).contains(&group)
        || i32::try_from(offset).is_err()
        || !(0..=MAX_TODO_ROWS as i64).contains(&n)
        || !(0..=MAX_TODO_ROWS as i64).contains(&undated)
    {
        return INVALID;
    }
    let Some(rows) = spans(words, n as usize) else {
        return INVALID;
    };
    let yesterday = today - 1;
    let past = rows
        .iter()
        .map(|s| s.count_through(yesterday))
        .sum::<usize>();
    let current = rows.iter().filter(|s| s.open(today)).count();
    let mut page = Page {
        skip: offset.max(0) as usize,
        entries: Vec::with_capacity(PAGE + 1),
    };
    if matches!(group, ALL | DUE | TODAY) {
        page.today(&rows, today, current)
    }
    if matches!(group, ALL | DUE | OVERDUE) {
        page.past(&rows, yesterday, past)
    }
    if matches!(group, ALL | FUTURE) {
        page.future(&rows, today + 1)
    }
    if matches!(group, ALL | UNDATED) {
        page.undated(undated as usize)
    }
    let count = page.entries.len().min(PAGE);
    words[..3].copy_from_slice(&[past as i64, current as i64, i64::from(page.full())]);
    for (out, entry) in words[3..]
        .chunks_exact_mut(3)
        .zip(page.entries.iter().take(count))
    {
        out.copy_from_slice(entry)
    }
    count as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn deep_offset_at_the_end_of_a_century_is_a_single_row() {
        let days = LAST - FIRST + 1;
        let n = MAX_TODO_ROWS as i64;
        let mut page = vec![LAST + 1, OVERDUE, n * days - 1, n, 0];
        for owner in 0..n {
            page.extend([owner, FIRST, LAST, 127, i64::from(i32::MAX), owner, 0]);
        }
        assert_eq!(pending_page(&mut page), 1);
        assert_eq!(&page[..6], &[days * n, 0, 0, OVERDUE, n - 1, FIRST]);
    }

    #[test]
    fn every_scope_and_page_boundary_agrees_with_a_materialized_calendar() {
        let today = FIRST + 25;
        let mut input = vec![today, 0, 0, 15, 65];
        let mut today_rows = Vec::new();
        let mut past = Vec::new();
        let mut future = Vec::new();
        let mut last_owner = -1;
        for i in 0i64..15 {
            let owner = i / 3;
            let start = FIRST + 18 * (i % 3);
            let end = start + 17;
            let mask = match i % 5 {
                0 => 127,
                1 => 31,
                2 => 96,
                3 => 21,
                _ => 2,
            };
            let rank = (17 - owner) % 4;
            let created = owner * 7;
            let mut handled = Vec::new();
            for day in start..=end {
                if (mask as u8) & weekday(day) == 0 {
                    continue;
                }
                if (day + i) % 5 == 0 {
                    handled.push(day);
                    continue;
                }
                if day == today {
                    today_rows.push((rank, created, i))
                } else if day < today {
                    past.push((Reverse(day), i))
                } else if owner != last_owner {
                    future.push((day, i));
                    last_owner = owner
                }
            }
            input.extend([owner, start, end, mask, rank, created, handled.len() as i64]);
            input.extend(handled);
        }
        input.resize(input.len().max(MIN_PENDING_WORDS), 0);
        today_rows.sort();
        past.sort();
        future.sort();
        for group in ALL..=SUMMARY {
            let mut calendar = Vec::new();
            if matches!(group, ALL | DUE | TODAY) {
                calendar.extend(today_rows.iter().map(|&(_, _, i)| [TODAY, i, today]));
            }
            if matches!(group, ALL | DUE | OVERDUE) {
                calendar.extend(past.iter().map(|&(Reverse(day), i)| [OVERDUE, i, day]));
            }
            if matches!(group, ALL | FUTURE) {
                calendar.extend(future.iter().map(|&(day, i)| [FUTURE, i, day]));
            }
            if matches!(group, ALL | UNDATED) {
                calendar.extend((0..65).map(|i| [UNDATED, i, 0]));
            }
            for offset in 0..=calendar.len() + 1 {
                let mut page = input.clone();
                page[1] = group;
                page[2] = offset as i64;
                let expected = calendar.iter().skip(offset).take(60).collect::<Vec<_>>();
                let count = pending_page(&mut page);
                assert_eq!(
                    count,
                    expected.len() as i32,
                    "group {group} offset {offset}"
                );
                assert_eq!(page[0], past.len() as i64);
                assert_eq!(page[1], today_rows.len() as i64);
                assert_eq!(page[2], i64::from(calendar.len() > offset + 60));
                for (i, row) in expected.into_iter().enumerate() {
                    assert_eq!(
                        &page[3 + 3 * i..6 + 3 * i],
                        row,
                        "group {group} offset {offset}"
                    );
                }
            }
        }
    }
    #[test]
    fn reject_invalid_ranges_and_handle_duplicates_before_mutating() {
        let mut invalid = vec![
            FIRST, 0, 0, 1, 0, 0, FIRST, LAST, 127, 0, 0, 2, FIRST, FIRST,
        ];
        invalid.resize(MIN_PENDING_WORDS, 0);
        let before = invalid.clone();
        assert_eq!(pending_page(&mut invalid), INVALID);
        assert_eq!(invalid, before);
        invalid[11] = 1;
        invalid[12] = FIRST - 1;
        assert_eq!(pending_page(&mut invalid), INVALID);
        invalid[11] = 0;
        invalid[7] = LAST + 1;
        assert_eq!(pending_page(&mut invalid), INVALID);
    }
}
