//! Parse the 48-byte wire header before any payload allocation. The C++ decoder
//! receives only validated metadata and borrows the existing packet buffer.
use std::{
    ffi::{c_char, CStr},
    ptr::null,
};

#[derive(Debug, Default)]
#[repr(C)]
pub struct Header {
    kind: u32,
    bytes: u32,
    limit: u32,
    width: u32,
    height: u32,
    fps: u32,
    generation: i32,
    reserved: u32,
    time: i64,
    clock_base: i64,
}

fn parse(p: &[u8; 48]) -> Result<Header, &'static CStr> {
    let word = |at: usize| u32::from_le_bytes([p[at], p[at + 1], p[at + 2], p[at + 3]]);
    let long = |at: usize| ((word(at) as u64) | ((word(at + 4) as u64) << 32)) as i64;
    if word(0) != 0x314d4e46 || word(28) != 0 {
        return Err(c"mirror_header");
    }
    let (kind, bytes) = (word(4), word(8));
    let limit = match kind {
        0 | 1 => 0,
        2 => 65_536,
        3 | 4 => 8 * 1024 * 1024,
        8 => 1,
        _ => return Err(c"mirror_packet"),
    };
    if bytes > limit || (kind >= 2 && bytes == 0) {
        return Err(c"mirror_packet");
    }
    let time = long(32);
    if !(0..=10_000_000_000_000_000).contains(&time) {
        return Err(c"mirror_timestamp");
    }
    let (width, height, fps, generation, clock_base) =
        (word(12), word(16), word(20), word(24) as i32, long(40));
    if kind == 1 {
        if !(48..=4096).contains(&width)
            || !(48..=4096).contains(&height)
            || width * height > 9_437_184
            || !(1..=120).contains(&fps)
        {
            return Err(c"mirror_format");
        }
    } else if (width, height, fps, generation, clock_base) != (0, 0, 0, 0, 0) {
        return Err(c"mirror_metadata");
    }
    Ok(Header {
        kind,
        bytes,
        limit,
        width,
        height,
        fps,
        generation,
        reserved: 0,
        time,
        clock_base,
    })
}

#[no_mangle]
pub extern "C" fn mori_mirror_header(p: &[u8; 48], out: &mut Header) -> *const c_char {
    match parse(p) {
        Ok(h) => {
            *out = h;
            null()
        }
        Err(e) => e.as_ptr(),
    }
}

#[repr(C)]
#[derive(Default)]
pub struct Stream {
    clock_base: i64,
    serial: u64,
    generation: i32,
    phase: u32,
}
const NEW: u32 = 0;
const CONFIGURED: u32 = 1;
const SUSPENDED: u32 = 2;

// Stop decoding immediately on a screen lock or revoked capture. A stale
// format packet must never bring pre-lock phone pixels back onto the desktop.
#[no_mangle]
pub extern "C" fn mori_mirror_step(
    s: &mut Stream,
    kind: u32,
    generation: i32,
    clock: i64,
    reason: u32,
) -> i32 {
    match kind {
        0 => 0,
        8 => {
            if !(1..=2).contains(&reason) {
                return -1;
            }
            s.phase = SUSPENDED;
            s.serial = 0;
            1
        }
        1 => {
            let restoring = s.phase == SUSPENDED;
            if restoring && generation <= s.generation {
                return 0;
            }
            s.phase = CONFIGURED;
            s.generation = generation;
            s.clock_base = clock;
            s.serial = 0;
            if restoring {
                3
            } else {
                2
            }
        }
        _ if s.phase == NEW => -2,
        2..=4 if s.phase == SUSPENDED => 0,
        2 => 4,
        3 | 4 => 5,
        _ => -3,
    }
}

#[no_mangle]
pub extern "C" fn mori_mirror_frame(s: &mut Stream, serial: u64, pts: i64, utc: &mut f64) -> i32 {
    if serial == s.serial {
        return 0;
    }
    if serial < s.serial {
        return -1;
    }
    if pts >= 0 {
        *utc = s.clock_base as f64 + pts as f64 / 1000.0
    }
    s.serial = serial;
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn packet_size_boundaries() {
        let mut header = [0u8; 48];
        header[..4].copy_from_slice(&0x314d4e46u32.to_le_bytes());
        for (kind, limit) in [(2u8, 65536u32), (3, 8_388_608), (4, 8_388_608), (8, 1)] {
            header[4] = kind;
            header[8..12].copy_from_slice(&limit.to_le_bytes());
            assert_eq!(parse(&header).unwrap().bytes, limit);
            header[8..12].copy_from_slice(&(limit + 1).to_le_bytes());
            assert!(parse(&header).is_err());
        }
    }
    #[test]
    fn no_frame_before_fresh_format() {
        let mut s = Stream::default();
        assert_eq!(mori_mirror_step(&mut s, 4, 0, 0, 0), -2);
        assert_eq!(mori_mirror_step(&mut s, 1, 7, 950, 0), 2);
        assert_eq!(mori_mirror_step(&mut s, 8, 0, 0, 2), 1);
        assert_eq!(mori_mirror_step(&mut s, 1, 7, 970, 0), 0);
        assert_eq!(mori_mirror_step(&mut s, 4, 0, 0, 0), 0);
        assert_eq!(mori_mirror_step(&mut s, 1, 8, 1010, 0), 3);
        let mut utc = 0.;
        assert_eq!(mori_mirror_frame(&mut s, 1, 32_012, &mut utc), 1);
        assert_eq!(utc, 1042.012);
        assert_eq!(mori_mirror_frame(&mut s, 1, 32_012, &mut utc), 0);
    }
}
