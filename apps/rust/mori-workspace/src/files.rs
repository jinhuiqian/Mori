//! File rows refer to their input position. Filesystem paths, version checks,
//! pending commands and UI selection remain with the platform.
use std::cmp::Reverse;

#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum Kind {
    Image = 1,
    Video,
    Document,
    Other,
}

// Local UI lists also classify an extension without a leading dot. A disk
// enumeration uses Path.GetExtension semantics: a dot is required.
pub fn classify(name: &[u16], bare: bool) -> Kind {
    let suffix = match name.iter().rposition(|c| *c == 46) {
        Some(i) => &name[i + 1..],
        None if bare => name,
        None => return Kind::Other,
    };
    if suffix.len() > 4 {
        return Kind::Other;
    }
    let mut ext = [0u8; 4];
    for (dst, &c) in ext.iter_mut().zip(suffix) {
        if c > 127 {
            return Kind::Other;
        }
        *dst = (c as u8).to_ascii_lowercase();
    }
    match &ext[..suffix.len()] {
        b"jpg" | b"jpeg" | b"png" | b"webp" | b"heic" | b"heif" | b"gif" | b"bmp" | b"avif" => {
            Kind::Image
        }
        b"mp4" | b"mov" | b"mkv" | b"webm" | b"avi" | b"m4v" | b"3gp" => Kind::Video,
        b"pdf" | b"txt" | b"doc" | b"docx" | b"xls" | b"xlsx" | b"ppt" | b"pptx" | b"md"
        | b"csv" | b"json" | b"rtf" | b"epub" | b"odt" | b"ods" | b"odp" | b"log" => Kind::Document,
        _ => Kind::Other,
    }
}

#[derive(Debug)]
pub struct File<'a> {
    pub label: &'a [u16],
    pub bytes: i64,
}

pub fn visible(rows: &[File], query: &[u16], kind: i64, order: i64) -> Option<Vec<usize>> {
    if !(0..=4).contains(&kind) || !(0..=3).contains(&order) {
        return None;
    }
    let words: Vec<_> = query
        .split(|c| *c == 32)
        .filter(|part| !part.is_empty())
        .collect();
    let mut kept: Vec<_> = rows
        .iter()
        .enumerate()
        .filter_map(|(index, row)| {
            if kind != 0 && classify(row.label, true) as i64 != kind {
                return None;
            }
            words
                .iter()
                .all(|word| row.label.windows(word.len()).any(|part| part == *word))
                .then_some(index)
        })
        .collect();
    match order {
        1 => kept.reverse(),
        2 => kept.sort_unstable_by_key(|&i| (rows[i].label, i)),
        3 => kept.sort_unstable_by_key(|&i| (Reverse(rows[i].bytes), i)),
        _ => {}
    }
    Some(kept)
}

pub const MAX_INBOX: usize = 50_000;
pub const PAGE: usize = 100;
pub fn page_size(total: usize, offset: usize) -> Option<usize> {
    (total <= MAX_INBOX).then(|| total.saturating_sub(offset).min(PAGE))
}

/// Replace the keys with a permutation. A complemented index continues the
/// previous equal-key run. The host applies its exact ordinal name comparer
/// and lazy version hash only within those runs.
pub fn inbox_order(keys: &mut [i64], ascending: bool) {
    let mut order: Vec<_> = (0..keys.len()).collect();
    order.sort_unstable_by(|&a, &b| {
        let cmp = keys[a].cmp(&keys[b]);
        if ascending {
            cmp
        } else {
            cmp.reverse()
        }
    });
    let mut last = None;
    for i in &mut order {
        let key = keys[*i];
        if last == Some(key) {
            *i = !*i;
        }
        last = Some(key);
    }
    for (key, i) in keys.iter_mut().zip(order) {
        *key = i as isize as i64;
    }
}

// Input is one TransferState ordinal per row, with bit 8 for retry. Leave
// the pending rows in their original order even when choosing a primary row.
pub const COUNTERS: usize = 11;
pub fn queue(data: &mut [i64]) -> Option<usize> {
    let (stats, entries) = data.split_at_mut_checked(COUNTERS)?;
    stats.fill(0);
    stats[9] = -1;
    stats[10] = -1;
    let mut best = 0;
    let mut pending = 0;
    for i in 0..entries.len() {
        let raw = entries[i];
        if raw & !0x1ff != 0 {
            return None;
        }
        let state = raw & 255;
        let priority = match state {
            0 => {
                stats[0] += 1;
                3
            }
            1 => {
                stats[1] += 1;
                2
            }
            2 => {
                stats[2] += 1;
                5
            }
            3 => {
                stats[3] += 1;
                4
            }
            4 | 5 => {
                stats[4] += 1;
                continue;
            }
            6 => {
                stats[5] += 1;
                1
            }
            7 | 8 => {
                if state == 7 {
                    stats[6] += 1;
                    if raw & 256 != 0 {
                        stats[7] += 1;
                    }
                } else {
                    stats[8] += 1;
                }
                if stats[10] < 0 {
                    stats[10] = i as i64;
                }
                0
            }
            _ => return None,
        };
        entries[pending] = i as i64;
        pending += 1;
        if priority > best {
            stats[9] = i as i64;
            best = priority;
        }
    }
    Some(pending)
}
