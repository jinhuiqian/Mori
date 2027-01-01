//! A later edit overrides the part of the schedule starting at its
//! effective date. The owners rank by descending (clock, actor, row ID).
pub fn changes<T>(newest: impl IntoIterator<Item = T>, earlier: impl Fn(&T, &T) -> bool) -> Vec<T> {
    let mut result = Vec::new();
    for item in newest {
        if result.last().is_none_or(|last| earlier(&item, last)) {
            result.push(item);
        }
    }
    result.reverse();
    result
}

/// The input is the winning sequence in date order. Disabled intervals
/// are skipped whole. Day numbers are UTC calendar dates (no DST arithmetic).
pub fn next_pending<T>(
    from: i64,
    changes: impl Iterator<Item = (T, i64, u8)>,
    handled: impl Fn(&T, i64) -> bool,
) -> Option<i64> {
    let mut changes = changes.peekable();
    while let Some((rule, start, mask)) = changes.next() {
        if mask & 0x7f == 0 {
            continue;
        }
        let end = changes.peek().map_or(47482, |next| next.1.min(47482));
        for day in start.max(from).max(10957)..end {
            if occurs(mask, day) && !handled(&rule, day) {
                return Some(day);
            }
        }
    }
    None
}

pub fn occurs(weekdays: u8, day: i64) -> bool {
    // 1970-01-01 was Thursday; bit zero is Monday.
    weekdays & (1 << ((day.rem_euclid(7) + 3) % 7)) != 0
}

#[test]
fn implicit_cutoff_and_resolved_days_agree_across_platforms() {
    let revisions = changes(
        [
            (4, 20097, 1),
            (3, 20095, 0),
            (2, 20097, 127),
            (1, 20094, 127),
        ],
        |x, y| x.1 < y.1,
    );
    assert_eq!(revisions, [(1, 20094, 127), (3, 20095, 0), (4, 20097, 1)]);
    assert_eq!(
        next_pending(20094, revisions.into_iter(), |_, n| matches!(
            n,
            20094 | 20101
        )),
        Some(20108)
    );
    assert_eq!(
        next_pending(47481, [(0, 47481, 127)].into_iter(), |_, _| true),
        None
    );
}
