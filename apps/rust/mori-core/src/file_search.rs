//! Everything IPC2 filename queries. The UI supplies structured filters, never
//! raw Everything syntax. Replies are borrowed only for this call. The host
//! obtains checked offsets and materializes each path exactly once.
const PAGE: usize = 50;
const FLAGS: u32 = 0x54;
const MAX_REPLY: usize = 4 * 1024 * 1024;
const INVALID: i32 = -1;
const TOO_SMALL: i32 = -2;
const ABSENT: i64 = i64::MIN;

#[repr(C)]
pub struct Query {
    roots: *const u16,
    roots_len: i32,
    scope: *const u16,
    scope_len: i32,
    extensions: *const u16,
    ext_len: i32,
    term: *const u16,
    term_len: i32,
    minimum: i64,
    modified: i32,
    folder: i32,
}
unsafe fn text(src: *const u16, count: i32, max: usize) -> Option<String> {
    let n = usize::try_from(count).ok()?;
    if n == 0 {
        return Some(String::new());
    }
    if n > max || src.is_null() || !src.is_aligned() {
        return None;
    }
    Some(String::from_utf16_lossy(unsafe {
        std::slice::from_raw_parts(src, n)
    }))
}

pub fn expression(
    roots: &str,
    scope: &str,
    extensions: &str,
    term: &str,
    minimum: i64,
    modified: i32,
    folder: bool,
) -> Option<String> {
    if roots.is_empty()
        || !roots.bytes().all(|b| b.is_ascii_uppercase())
        || term.chars().any(char::is_control)
    {
        return None;
    }
    let mut result =
        String::with_capacity(roots.len() * 5 + scope.len() + extensions.len() + term.len() + 60);
    result.push('<');
    for (i, letter) in roots.chars().enumerate() {
        if i > 0 {
            result.push('|')
        }
        result.push('"');
        result.push(letter);
        result.push_str(":\\\"");
    }
    result.push('>');
    if !scope.is_empty() {
        let bytes = scope.as_bytes();
        if bytes.len() < 3
            || !bytes[0].is_ascii_alphabetic()
            || bytes[1] != b':'
            || !matches!(bytes[2], b'\\' | b'/')
            || scope.contains('"')
            || scope.chars().any(char::is_control)
        {
            return None;
        }
        result.push_str(" \"");
        result.push_str(scope.trim_end_matches('\\'));
        result.push_str("\\\"");
    }
    if folder {
        if !extensions.is_empty() || minimum != 0 {
            return None;
        }
        result.push_str(" folder:");
    }
    if !extensions.is_empty() {
        if !extensions.split(';').all(|s| {
            !s.is_empty()
                && s.len() <= 20
                && s.as_bytes()[0].is_ascii_alphanumeric()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_+-".contains(&b))
        }) {
            return None;
        }
        result.push_str(" file: ext:");
        result.push_str(extensions);
    }
    if !(0..=100 * 1024 * 1024 * 1024).contains(&minimum) {
        return None;
    }
    if minimum > 0 {
        result.push_str(" file: size:>=");
        result.push_str(&minimum.to_string());
    }
    result.push_str(match modified {
        0 => "",
        1 => " dm:today",
        7 => " dm:last7days",
        30 => " dm:last30days",
        365 => " dm:last365days",
        _ => return None,
    });
    for word in term.split_whitespace() {
        result.push_str(" nopath:regex:\"");
        for ch in word.chars() {
            // Match Regex.Escape for a single non-whitespace .NET literal.
            if ch == '"' {
                result.push_str("\\x22");
                continue;
            }
            if "\\^$.*+?|{[()#".contains(ch) {
                result.push('\\')
            }
            result.push(ch);
        }
        result.push('"');
    }
    Some(result)
}

unsafe fn write_query(q: &Query, out: *mut u16, capacity: i32) -> Option<i32> {
    let roots = unsafe { text(q.roots, q.roots_len, 26) }?;
    let scope = unsafe { text(q.scope, q.scope_len, 32767) }?;
    let ext = unsafe { text(q.extensions, q.ext_len, 1024) }?;
    let term = unsafe { text(q.term, q.term_len, 512) }?;
    if out.is_null() || !out.is_aligned() || !(1..=65536).contains(&capacity) {
        return None;
    }
    let rendered = expression(
        &roots,
        &scope,
        &ext,
        &term,
        q.minimum,
        q.modified,
        q.folder != 0,
    )?;
    let output = unsafe { std::slice::from_raw_parts_mut(out, capacity as usize) };
    let mut count = 0;
    for c in rendered.encode_utf16() {
        let Some(dest) = output.get_mut(count) else {
            return Some(TOO_SMALL);
        };
        *dest = c;
        count += 1;
    }
    Some(count as i32)
}
/// # Safety
/// Each pointer is pinned and remains valid for its declared length. The
/// output is exclusive and does not overlap the input or any of its fields.
#[no_mangle]
pub unsafe extern "C" fn mori_file_query(query: *const Query, out: *mut u16, count: i32) -> i32 {
    if query.is_null() || !query.is_aligned() {
        return INVALID;
    }
    std::panic::catch_unwind(|| unsafe { write_query(&*query, out, count) })
        .ok()
        .flatten()
        .unwrap_or(INVALID)
}

pub fn decode(input: &[u8], out: &mut [i64]) -> Option<i32> {
    let u32_at = |pos: usize| -> Option<u32> {
        Some(u32::from_le_bytes(
            input.get(pos..pos + 4)?.try_into().ok()?,
        ))
    };
    let i64_at = |pos: usize| -> Option<i64> {
        Some(i64::from_le_bytes(
            input.get(pos..pos + 8)?.try_into().ok()?,
        ))
    };
    let total = u32_at(0)?;
    let n = u32_at(4)? as usize;
    let offset = u32_at(8)?;
    let flags = u32_at(12)?;
    let sort = u32_at(16)?;
    if n > PAGE
        || n > total as usize
        || flags != FLAGS
        || (n > 0 && u64::from(offset) + n as u64 > u64::from(total))
        || out.len() < 3 + n * 5
    {
        return None;
    }
    let end_of_header = 20 + n * 8;
    if input.len() < end_of_header {
        return None;
    }
    out[0] = i64::from(total);
    out[1] = i64::from(offset);
    out[2] = i64::from(sort);
    for i in 0..n {
        let item = u32_at(20 + 8 * i)?;
        let block = u32_at(24 + 8 * i)? as usize;
        if block < end_of_header || block > input.len() {
            return None;
        }
        let chars = u32_at(block)? as usize;
        if !(3..=32767).contains(&chars) {
            return None;
        }
        let start = block + 4;
        let end = start + 2 * chars;
        let raw = input.get(start..end)?;
        if input.get(end..end + 2)? != [0, 0]
            || !raw[0].is_ascii_alphabetic()
            || raw[1] != 0
            || raw[2..6] != [b':', 0, b'\\', 0]
            || raw.chunks_exact(2).any(|u| u == [0, 0])
        {
            return None;
        }
        let directory = item & 3 != 0;
        let bytes = i64_at(end + 2)?;
        let ft = i64_at(end + 10)?;
        let modified = if (1..=2_650_467_743_999_999_999).contains(&ft) {
            ft / 10000 - 11_644_473_600_000
        } else {
            ABSENT
        };
        let slot = 3 + 5 * i;
        out[slot..slot + 5].copy_from_slice(&[
            start as i64,
            (chars * 2) as i64,
            directory as i64,
            if directory || bytes < 0 {
                ABSENT
            } else {
                bytes
            },
            modified,
        ]);
    }
    Some(n as i32)
}
/// # Safety
/// The host pins the input buffer and a separate exclusive long array for
/// the duration of the call. Ignore the entire output if this returns -1.
#[no_mangle]
pub unsafe extern "C" fn mori_file_decode(
    input: *const u8,
    length: i32,
    rows: *mut i64,
    count: i32,
) -> i32 {
    if input.is_null()
        || rows.is_null()
        || !rows.is_aligned()
        || !(20..=MAX_REPLY as i32).contains(&length)
        || !(3..=253).contains(&count)
    {
        return INVALID;
    }
    std::panic::catch_unwind(|| {
        let data = unsafe { std::slice::from_raw_parts(input, length as usize) };
        let out = unsafe { std::slice::from_raw_parts_mut(rows, count as usize) };
        decode(data, out)
    })
    .ok()
    .flatten()
    .unwrap_or(INVALID)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn literal_scope_and_filename_tokens() {
        let s = expression(
            "CD",
            "C:\\资料\\",
            "doc;docx",
            "合同 \"*.docx\" #1",
            0,
            7,
            false,
        )
        .unwrap();
        assert_eq!(
            s,
            r#"<"C:\"|"D:\"> "C:\资料\" file: ext:doc;docx dm:last7days nopath:regex:"合同" nopath:regex:"\x22\*\.docx\x22" nopath:regex:"\#1""#
        );
        assert!(expression("C", "", "txt|exe", "plain", 0, 0, false).is_none());
        assert!(expression("C", "\\\\server\\folder", "", "plain", 0, 0, false).is_none());
    }
    #[test]
    fn no_partial_reply() {
        let mut page = Vec::new();
        let path = r"C:\合同.txt";
        for v in [
            1u32,
            1,
            0,
            FLAGS,
            1,
            0,
            28,
            path.encode_utf16().count() as u32,
        ] {
            page.extend(v.to_le_bytes())
        }
        for unit in path.encode_utf16().chain([0]) {
            page.extend(unit.to_le_bytes());
        }
        page.extend(1099511627776_i64.to_le_bytes());
        page.extend(116444736000000000_i64.to_le_bytes());
        let mut out = [0; 8];
        assert_eq!(decode(&page, &mut out), Some(1));
        assert_eq!(out[6], 1099511627776);
        assert_eq!(out[7], 0);
        for i in 0..page.len() {
            assert_eq!(decode(&page[..i], &mut out), None)
        }
        page[34] = 0;
        assert_eq!(decode(&page, &mut out), None)
    }
}
