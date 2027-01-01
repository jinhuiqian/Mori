use crate::{INVALID, MAX_CLIPBOARD_ROWS, MAX_CLIPBOARD_WORDS, MAX_PRUNE_WORDS};
use std::cmp::Reverse;

const AGE: i64 = 30 * 24 * 60 * 60 * 1000;
const LIMIT: i64 = 20 * 1024 * 1024;
const USABLE: i64 = LIMIT - 4096;
const STAMP_LIMIT: i64 = i64::MAX - 100_000;
const HEADER: usize = 10;
const SIZE: usize = 6;

#[derive(Clone, Copy)]
struct Header {
    vector: [i64; 2],
    epoch: [i64; 2],
    policy: [i64; 2],
    sensitive_policy: [i64; 2],
    recording: i64,
    sensitive: i64,
}
impl Header {
    fn read(row: &[i64]) -> Option<Self> {
        if row.len() != HEADER
            || row.iter().any(|&n| !(0..STAMP_LIMIT).contains(&n))
            || [3, 5, 7, 8, 9].iter().any(|&i| row[i] > 1)
        {
            return None;
        }
        Some(Self {
            vector: [row[0], row[1]],
            epoch: [row[2], row[3]],
            policy: [row[4], row[5]],
            sensitive_policy: [row[6], row[7]],
            recording: row[8],
            sensitive: row[9],
        })
    }
    fn merged(self, other: Self) -> [i64; HEADER] {
        let vector = [
            self.vector[0].max(other.vector[0]),
            self.vector[1].max(other.vector[1]),
        ];
        let epoch = self.epoch.max(other.epoch);
        // A grant to exchange history is not permission to change recording
        // preferences on the receiving device.
        [
            vector[0],
            vector[1],
            epoch[0],
            epoch[1],
            self.policy[0],
            self.policy[1],
            self.sensitive_policy[0],
            self.sensitive_policy[1],
            self.recording,
            self.sensitive,
        ]
    }
}

#[derive(Clone, Copy, Default)]
struct Entry {
    dots: [i64; 2],
    at: i64,
    source: i64,
    secret: i64,
    cost: i64,
}
impl Entry {
    fn read(row: &[i64], header: Header) -> Option<Self> {
        if row.iter().all(|&x| x == 0) {
            return Some(Self::default());
        }
        if !(0..=header.vector[0]).contains(&row[0])
            || !(0..=header.vector[1]).contains(&row[1])
            || row[0] == 0 && row[1] == 0
            || row[2] <= 0
            || !matches!(row[3], 0 | 1)
            || !matches!(row[4], 0 | 1)
            || !(1..=LIMIT).contains(&row[5])
        {
            return None;
        }
        Some(Self {
            dots: [row[0], row[1]],
            at: row[2],
            source: row[3],
            secret: row[4],
            cost: row[5],
        })
    }
}

struct Choice {
    index: usize,
    side: i64,
    row: Entry,
}

fn retain(rows: &mut Vec<Choice>) {
    // IDs remain in the caller. Input order breaks equal-time ties by ordinal ID.
    rows.sort_unstable_by_key(|row| (Reverse(row.row.at), row.index));
    let mut bytes = 0;
    let mut keep = 0;
    for choice in rows.iter().take(MAX_CLIPBOARD_ROWS) {
        bytes += choice.row.cost;
        if bytes > USABLE {
            break;
        }
        keep += 1;
    }
    rows.truncate(keep);
}

/// Input [timestamp, estimated storage bytes] per row, ordered by ID within
/// equal timestamps. The first count words are the retained input indices.
pub fn clipboard_prune(words: &mut [i64], now_ms: i64) -> i32 {
    if words.len() > MAX_PRUNE_WORDS || words.len() % 2 != 0 {
        return INVALID;
    }
    let cutoff = now_ms.saturating_sub(AGE);
    let mut rows = Vec::with_capacity(words.len() / 2);
    for (index, pair) in words.chunks_exact(2).enumerate() {
        if !(1..=LIMIT).contains(&pair[1]) {
            return INVALID;
        }
        if pair[0] > cutoff {
            rows.push(Choice {
                index,
                side: 0,
                row: Entry {
                    at: pair[0],
                    cost: pair[1],
                    ..Default::default()
                },
            })
        }
    }
    retain(&mut rows);
    for (out, item) in words.iter_mut().zip(&rows) {
        *out = item.index as i64
    }
    rows.len() as i32
}

fn merge_dot(a: i64, b: i64, vector_a: i64, vector_b: i64) -> i64 {
    // A missing dot deletes only copies that replica has actually observed.
    // Clearing has the same causal boundary as deleting every visible row.
    if a == b || a > vector_b {
        a
    } else if b > vector_a {
        b
    } else {
        0
    }
}

/// Input 2x10 header words followed by 2x6 words per distinct ID. The caller
/// pairs rows in ordinal ID order, with six zeros for an absent side.
/// Output is a merged header and count x [index, side, dot0, dot1, secret].
pub fn clipboard_merge(words: &mut [i64], now_ms: i64) -> i32 {
    if words.len() < 2 * HEADER
        || words.len() > MAX_CLIPBOARD_WORDS
        || (words.len() - 2 * HEADER) % (2 * SIZE) != 0
    {
        return INVALID;
    }
    let Some(a) = Header::read(&words[..HEADER]) else {
        return INVALID;
    };
    let Some(b) = Header::read(&words[HEADER..2 * HEADER]) else {
        return INVALID;
    };
    let cutoff = now_ms.saturating_sub(AGE);
    let pairs = words[2 * HEADER..].chunks_exact(2 * SIZE);
    let mut kept = Vec::with_capacity(pairs.len());
    let mut counts = [0; 2];
    for (index, pair) in pairs.enumerate() {
        let Some(left) = Entry::read(&pair[..SIZE], a) else {
            return INVALID;
        };
        let Some(right) = Entry::read(&pair[SIZE..], b) else {
            return INVALID;
        };
        if left.at == 0 && right.at == 0 {
            return INVALID;
        }
        counts[0] += usize::from(left.at != 0);
        counts[1] += usize::from(right.at != 0);
        if counts[0] > MAX_CLIPBOARD_ROWS || counts[1] > MAX_CLIPBOARD_ROWS {
            return INVALID;
        }
        // Protected entries are local. A remote snapshot (including a
        // clear) cannot replace, unmask, or remove one. Never adopt a
        // protected incoming entry, even from an older implementation.
        if left.secret != 0 || right.secret != 0 {
            if left.at > cutoff && left.at != 0 {
                kept.push(Choice {
                    index,
                    side: 0,
                    row: left,
                });
            }
            continue;
        }
        let dots = std::array::from_fn(|i| {
            merge_dot(left.dots[i], right.dots[i], a.vector[i], b.vector[i])
        });
        if dots == [0, 0] {
            continue;
        }
        let (side, mut row) = if (left.at, left.source) > (right.at, right.source) {
            (0, left)
        } else {
            (1, right)
        };
        if row.at <= cutoff {
            continue;
        }
        row.dots = dots;
        kept.push(Choice { index, side, row });
    }
    retain(&mut kept);
    words[..HEADER].copy_from_slice(&a.merged(b));
    for (out, choice) in words[HEADER..].chunks_exact_mut(5).zip(&kept) {
        let row = choice.row;
        out.copy_from_slice(&[
            choice.index as i64,
            choice.side,
            row.dots[0],
            row.dots[1],
            row.secret,
        ]);
    }
    kept.len() as i32
}
