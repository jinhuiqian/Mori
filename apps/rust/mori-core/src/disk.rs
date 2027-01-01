//! Bounded ranking and read-only decoding of the metadata worker's frames.
//! No paths are retained and no filesystem operations are performed here.
use std::cmp::{Ordering, Reverse};

const MAX_PAGE: usize = 256;
const WIDTH: usize = 14;
const INVALID: i32 = -1;
const TRUNCATED: i32 = -2;
const MARKER: u8 = 0xd1;

struct Reader<'a> {
    input: &'a [u8],
    at: usize,
}
impl Reader<'_> {
    fn byte(&mut self) -> Result<u8, i32> {
        let n = *self.input.get(self.at).ok_or(TRUNCATED)?;
        self.at += 1;
        Ok(n)
    }
    fn varint(&mut self, bits: u32) -> Result<u64, i32> {
        let mut n = 0u64;
        for shift in (0..bits).step_by(7) {
            let b = self.byte()?;
            if bits - shift < 7 && b >= (1u8 << (bits - shift)) {
                return Err(INVALID);
            }
            n |= u64::from(b & 127) << shift;
            if b < 128 {
                return Ok(n);
            }
        }
        Err(INVALID)
    }
    fn string(&mut self) -> Result<(usize, usize, usize), i32> {
        let len = self.varint(32)? as usize;
        if len > i32::MAX as usize {
            return Err(INVALID);
        }
        let start = self.at;
        let data = self.input.get(start..start + len).ok_or(TRUNCATED)?;
        let utf16 = if data.is_ascii() {
            len
        } else {
            let s = std::str::from_utf8(data).map_err(|_| INVALID)?;
            s.encode_utf16().count()
        };
        self.at += len;
        Ok((start, len, utf16))
    }
}
fn unpack(bytes: &[u8], result: &mut [i64]) -> Result<i32, i32> {
    let mut r = Reader {
        input: bytes,
        at: 0,
    };
    if r.byte()? != MARKER {
        return Err(INVALID);
    }
    let n = u16::from_le_bytes([r.byte()?, r.byte()?]) as usize;
    if !(1..=MAX_PAGE).contains(&n) || result.len() < n * WIDTH {
        return Err(INVALID);
    }
    let mut previous = 0;
    for row in result.chunks_exact_mut(WIDTH).take(n) {
        let kind = r.byte()?;
        let prefix = r.varint(32)? as usize;
        if kind >= 6 || prefix > previous {
            return Err(INVALID);
        }
        let (start, len, units) = r.string()?;
        previous = units + prefix;
        if previous > 32767 {
            return Err(INVALID);
        }
        row[..5].copy_from_slice(&[
            i64::from(kind),
            prefix as i64,
            start as i64,
            len as i64,
            units as i64,
        ]);
        for (index, value) in row[5..12].iter_mut().enumerate() {
            *value = r.varint(if index == 3 { 32 } else { 64 })? as i64;
        }
        let (issue, issue_bytes, _) = r.string()?;
        row[12] = issue as i64;
        row[13] = issue_bytes as i64;
    }
    if r.at != bytes.len() {
        return Err(INVALID);
    }
    Ok(n as i32)
}
/// # Safety
/// The host pins a readable frame of length bytes and an exclusive integer
/// array with capacity words. Discard output whenever the return is negative.
#[no_mangle]
pub unsafe extern "C" fn mori_disk_frame(
    input: *const u8,
    length: i32,
    words: *mut i64,
    capacity: i32,
) -> i32 {
    if input.is_null()
        || words.is_null()
        || !words.is_aligned()
        || !(1..=2_097_152).contains(&length)
        || !(1..=(MAX_PAGE * WIDTH) as i32).contains(&capacity)
    {
        return INVALID;
    }
    std::panic::catch_unwind(|| {
        let raw = unsafe { std::slice::from_raw_parts(input, length as usize) };
        let dest = unsafe { std::slice::from_raw_parts_mut(words, capacity as usize) };
        unpack(raw, dest).unwrap_or_else(|error| error)
    })
    .unwrap_or(INVALID)
}

fn priority(a: &[i64; 2], b: &[i64; 2]) -> Ordering {
    (Reverse(a[0]), a[1]).cmp(&(Reverse(b[0]), b[1]))
}
fn select(rows: &mut [[i64; 2]], limit: usize, sort: i32) -> i32 {
    let n = rows.len().min(limit);
    if n < rows.len() {
        rows.select_nth_unstable_by(n, priority);
    }
    let kept = &mut rows[..n];
    match sort {
        0 => {} // Partial batch. Refill unused slots instead of sorting on every append.
        1 => kept.sort_unstable_by(priority),
        2 => kept.sort_unstable_by_key(|r| r[1]),
        _ => return INVALID,
    }
    n as i32
}
/// # Safety
/// The host owns 2 * count mutable words holding (allocated bytes, row ID).
#[no_mangle]
pub unsafe extern "C" fn mori_disk_top(
    rows: *mut [i64; 2],
    count: i32,
    limit: i32,
    sort: i32,
) -> i32 {
    if rows.is_null()
        || !rows.is_aligned()
        || !(0..=16384).contains(&count)
        || !(0..=8192).contains(&limit)
        || !(0..=2).contains(&sort)
    {
        return INVALID;
    }
    std::panic::catch_unwind(|| {
        select(
            unsafe { std::slice::from_raw_parts_mut(rows, count as usize) },
            limit as usize,
            sort,
        )
    })
    .unwrap_or(INVALID)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ties_across_multiple_batches() {
        let source = (0..25_000).map(|i| [(i * 991) % 41, i]).collect::<Vec<_>>();
        let mut expected = source.clone();
        expected.sort_unstable_by(priority);
        expected.truncate(1000);
        let mut keep = Vec::new();
        for chunk in source.chunks(4096) {
            keep.extend_from_slice(chunk);
            let n = select(&mut keep, 1000, 0);
            keep.truncate(n as usize);
        }
        select(&mut keep, 1000, 1);
        assert_eq!(keep, expected);
        expected.sort_by_key(|row| row[1]);
        select(&mut keep, 1000, 2);
        assert_eq!(keep, expected);
    }
    #[test]
    fn rejects_truncated_and_oversized_varints() {
        for input in [&[0x80u8][..], &[0xff, 0xff, 0xff, 0xff, 0x10][..]] {
            assert!(Reader { input, at: 0 }.varint(32).is_err());
        }
        let mut data = vec![MARKER, 1, 0, 0, 0, 1, b'C'];
        data.extend([0; 8]);
        let mut output = [0; WIDTH];
        assert_eq!(unpack(&data, &mut output), Ok(1));
        for end in 0..data.len() {
            assert!(unpack(&data[..end], &mut output).is_err());
        }
        data.push(1);
        assert_eq!(unpack(&data, &mut output), Err(INVALID));
    }
}
