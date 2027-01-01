use crate::{
    INVALID, MAX_TODO_FIELDS, MAX_TODO_ROWS, MAX_TODO_WORDS, TODO_DELETE, TODO_INSERT, TODO_KIND,
};

const LOCAL: i64 = 1;
const DIFFERENT_KIND: i64 = 2;
const LOCAL_DELETED: i64 = 4;
const SOURCE_DELETED: i64 = 8;
const MAX_TAG: i64 = 9_000_000_000_000_000 * 2 + 1;

/// The source row count is followed by variable-length records. Each record
/// contains [flags, field count] and pairs of (local tag, source tag). A tag is
/// clock*2 + actor. Zero denotes an absent local register. Hosts enumerate the
/// incoming fields first, then details. A record may omit all fields when the
/// whole row is to be inserted or deleted. Only the decision mask goes back.
pub fn todo_merge(words: &mut [i64]) -> i32 {
    if words.is_empty() || words.len() > MAX_TODO_WORDS {
        return INVALID;
    }
    let count = words[0];
    if !(0..=MAX_TODO_ROWS as i64).contains(&count) || words.len() < 1 + 2 * count as usize {
        return INVALID;
    }
    let mut cursor = 1;
    let mut result = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let Some(head) = words.get(cursor..cursor + 2) else {
            return INVALID;
        };
        let (flags, n) = (head[0], head[1]);
        if !(0..=15).contains(&flags) || !(0..=MAX_TODO_FIELDS as i64).contains(&n) {
            return INVALID;
        }
        if flags & DIFFERENT_KIND != 0 {
            return TODO_KIND;
        }
        if flags & LOCAL == 0 && flags & LOCAL_DELETED != 0 {
            return INVALID;
        }
        cursor += 2;
        let end = cursor + 2 * n as usize;
        let Some(tags) = words.get(cursor..end) else {
            return INVALID;
        };
        let mut mask = 0;
        for (i, pair) in tags.chunks_exact(2).enumerate() {
            let (old, new) = (pair[0], pair[1]);
            if (old != 0 && !(2..=MAX_TAG).contains(&old)) || !(2..=MAX_TAG).contains(&new) {
                return INVALID;
            }
            if new > old {
                mask |= 1 << i
            }
        }
        cursor = end;
        result.push(if flags & LOCAL == 0 {
            // Copy the full source, including an unseen tombstone.
            TODO_INSERT
        } else if (flags & (LOCAL_DELETED | SOURCE_DELETED)) != 0 {
            TODO_DELETE
        } else {
            mask
        });
    }
    if cursor != words.len() {
        return INVALID;
    }
    words[..result.len()].copy_from_slice(&result);
    count as i32
}
