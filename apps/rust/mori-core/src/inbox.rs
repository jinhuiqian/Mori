//! Windows inbox queries share the file categories and page limits used by
//! the application. The service owns enumeration and all actionable file IDs.
use mori_workspace::files;

/// # Safety
/// The host lends a pinned UTF-16 name for the call. Never retain this slice.
#[no_mangle]
pub unsafe extern "C" fn mori_inbox_kind_v1(name: *const u16, len: i32) -> i32 {
    if name.is_null() || !name.is_aligned() || !(0..=32767).contains(&len) {
        return -1;
    }
    let units = unsafe { std::slice::from_raw_parts(name, len as usize) };
    files::classify(units, false) as i32
}

/// # Safety
/// The host pins exactly count sortable keys, filled with timestamps or byte
/// counts. The same buffer receives the ordered indices and tie markers.
#[no_mangle]
pub unsafe extern "C" fn mori_inbox_order_v1(keys: *mut i64, count: i32, order: i32) -> i32 {
    if keys.is_null()
        || !keys.is_aligned()
        || count < 1
        || count as usize > files::MAX_INBOX
        || !matches!(order, 0 | 1 | 3)
    {
        return 0;
    }
    let data = unsafe { std::slice::from_raw_parts_mut(keys, count as usize) };
    files::inbox_order(data, order == 1);
    1
}

#[no_mangle]
pub extern "C" fn mori_inbox_page_v1(total: i32, offset: i32) -> i32 {
    if total < 0 || offset < 0 {
        return -1;
    }
    files::page_size(total as usize, offset as usize).map_or(-1, |v| v as i32)
}
