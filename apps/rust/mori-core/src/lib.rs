//! C ABI for the Windows service. Callers own the buffers and keep them
//! pinned for each synchronous call. Sync uses metadata only. File search
//! and object recognition receive short-lived local buffers from their owners.
#![deny(unsafe_op_in_unsafe_fn)]
mod disk;
pub mod file_search;
mod inference;
pub use inference::{mori_marian_rank, mori_ocr_ctc, mori_ocr_mask, mori_ocr_pixels, Candidate};
mod inbox;
pub mod selection;
pub mod treemap;

use mori_sync::{self as sync, INVALID};

/// # Safety
/// The host supplies a pinned UTF-16 string for one unprotected history row.
#[no_mangle]
pub unsafe extern "C" fn mori_history_text_v1(text: *const u16, length: i32) -> i32 {
    if text.is_null() || !text.is_aligned() || length <= 0 {
        return 0;
    }
    let units = unsafe { std::slice::from_raw_parts(text, length as usize) };
    mori_workspace::history::summary(units, false)
}

#[no_mangle]
pub extern "C" fn mori_core_abi() -> i32 {
    1
}

unsafe fn dispatch(
    words: *mut i64,
    count: i32,
    max: usize,
    apply: impl FnOnce(&mut [i64]) -> i32,
) -> i32 {
    let Ok(size) = usize::try_from(count) else {
        return INVALID;
    };
    if size > max || words.is_null() || !words.is_aligned() {
        return INVALID;
    }
    let slice = unsafe { std::slice::from_raw_parts_mut(words, size) };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| apply(slice))).unwrap_or(INVALID)
}

/// # Safety
/// The caller grants exclusive access to the first count aligned words.
#[no_mangle]
pub unsafe extern "C" fn mori_sync_clipboard_merge(
    words: *mut i64,
    count: i32,
    now_ms: i64,
) -> i32 {
    unsafe {
        dispatch(words, count, sync::MAX_CLIPBOARD_WORDS, |r| {
            sync::clipboard_merge(r, now_ms)
        })
    }
}

/// # Safety
/// The caller grants exclusive access to the first count aligned words.
#[no_mangle]
pub unsafe extern "C" fn mori_sync_clipboard_prune(
    words: *mut i64,
    count: i32,
    now_ms: i64,
) -> i32 {
    if count == 0 {
        return 0;
    }
    unsafe {
        dispatch(words, count, sync::MAX_PRUNE_WORDS, |r| {
            sync::clipboard_prune(r, now_ms)
        })
    }
}

/// # Safety
/// The caller grants exclusive access to the first count aligned words.
#[no_mangle]
pub unsafe extern "C" fn mori_sync_todo_merge(words: *mut i64, count: i32) -> i32 {
    unsafe { dispatch(words, count, sync::MAX_TODO_WORDS, sync::todo_merge) }
}

/// # Safety
/// The caller holds the clipboard session lock and pins its nine words.
#[no_mangle]
pub unsafe extern "C" fn mori_sync_delivery(
    words: *mut i64,
    count: i32,
    event: i32,
    arg: i64,
    flags: i32,
) -> i32 {
    unsafe {
        dispatch(words, count, sync::DELIVERY_WORDS, |state| {
            sync::clipboard_delivery(state, event, arg, flags)
        })
    }
}

/// # Safety
/// The caller holds the send queue lock and pins all metadata slots.
#[no_mangle]
pub unsafe extern "C" fn mori_sync_outbox(
    words: *mut i64,
    count: i32,
    event: i32,
    kind: i32,
    bytes: i32,
    mask: i64,
) -> i32 {
    unsafe {
        dispatch(words, count, sync::OUTBOX_WORDS, |state| {
            sync::companion_outbox(state, event, kind, bytes, mask)
        })
    }
}

/// # Safety
/// The caller pins the interval metadata and capacity for a 60-item page.
#[no_mangle]
pub unsafe extern "C" fn mori_pending_page(words: *mut i64, count: i32) -> i32 {
    unsafe { dispatch(words, count, sync::MAX_PENDING_WORDS, sync::pending_page) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_out_of_range_before_building_slices() {
        let mut word = 9_i64;
        unsafe {
            assert_eq!(mori_sync_todo_merge(&mut word, -1), INVALID);
            assert_eq!(
                mori_sync_clipboard_prune(std::ptr::null_mut(), 2, 0),
                INVALID
            );
            assert_eq!(mori_sync_clipboard_merge(&mut word, i32::MAX, 0), INVALID);
            assert_eq!(mori_sync_clipboard_prune(std::ptr::null_mut(), 0, 100), 0);
        }
    }
}
