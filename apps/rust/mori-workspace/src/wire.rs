//! Synchronous in-process buffers for the UI that still supplies the row
//! labels. There is no resident index and no reference survives the call.
use crate::files::{self, File};
use std::{ptr, slice};

const MAX_WORDS: usize = 1 << 20;
const MAX_ROWS: usize = 50_000;
const HEADER: usize = 5;

#[no_mangle]
pub extern "C" fn mori_workspace_alloc_v1(words: usize) -> *mut i64 {
    if !(1..=MAX_WORDS).contains(&words) {
        return ptr::null_mut();
    }
    let mut buf = Vec::new();
    if buf.try_reserve_exact(words).is_err() {
        return ptr::null_mut();
    }
    buf.resize(words, 0i64);
    Box::into_raw(buf.into_boxed_slice()).cast()
}

/// # Safety
/// Release exactly once with the original length after the last UI access.
#[no_mangle]
pub unsafe extern "C" fn mori_workspace_free_v1(p: *mut i64, words: usize) {
    if !p.is_null() && p.is_aligned() && (1..=MAX_WORDS).contains(&words) {
        drop(unsafe { Box::from_raw(ptr::slice_from_raw_parts_mut(p, words)) });
    }
}

// [count, kind, order, query units, text units], then [units, bytes] per
// row, followed by a packed UTF-16 query and case-folded labels.
fn select(data: &mut [i64]) -> Option<usize> {
    let count = usize::try_from(*data.first()?).ok()?;
    if count > MAX_ROWS {
        return None;
    }
    let (meta, text) = data.split_at_checked(HEADER + 2 * count)?;
    let total = usize::try_from(meta[4]).ok()?;
    if total > text.len() * 4 {
        return None;
    }
    // The buffer is i64-aligned, initialized, and immutably borrowed until
    // the final result indices are written back below.
    let units = unsafe { slice::from_raw_parts(text.as_ptr().cast::<u16>(), total) };
    let (query, mut labels) = units.split_at_checked(usize::try_from(meta[3]).ok()?)?;
    let mut rows = Vec::with_capacity(count);
    for pair in meta[HEADER..].chunks_exact(2) {
        let (label, rest) = labels.split_at_checked(usize::try_from(pair[0]).ok()?)?;
        labels = rest;
        rows.push(File {
            label,
            bytes: pair[1],
        });
    }
    if !labels.is_empty() {
        return None;
    }
    let order = files::visible(&rows, query, meta[1], meta[2])?;
    let len = order.len();
    for (out, index) in data.iter_mut().zip(order) {
        *out = index as i64;
    }
    Some(len)
}

/// # Safety
/// The calling UI lends the complete allocation exclusively for this call.
/// A negative result discards the whole plan before any UI state is changed.
#[no_mangle]
pub unsafe extern "C" fn mori_workspace_files_v1(op: u32, p: *mut i64, words: usize) -> i32 {
    if p.is_null() || !p.is_aligned() || !(1..=MAX_WORDS).contains(&words) {
        return -1;
    }
    let data = unsafe { slice::from_raw_parts_mut(p, words) };
    match op {
        1 => select(data),
        2 if words <= MAX_ROWS + files::COUNTERS => files::queue(data),
        3 => crate::transfers::project(data),
        _ => None,
    }
    .map_or(-1, |n| n as i32)
}
