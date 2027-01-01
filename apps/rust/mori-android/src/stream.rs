//! Bounded streaming for Android content providers, local files and TLS.
//! One buffer belongs to the platform for the duration of a single call.
//! Copy-only jobs never copy their payload across the JNI boundary.
use crate::transfer::{Flow, MAX_SIZE, NO_PROGRESS};
use sha2::{Digest, Sha256};
use std::time::Instant;

pub const CHUNK: usize = 64 * 1024;
pub const INVALID: i64 = -1;
pub const EARLY_EOF: i64 = -2;
pub const TOO_LARGE: i64 = -3;
pub const STALLED: i64 = -4;
pub const CALLBACK: i64 = -5;

pub trait Ports {
    fn skip(&mut self, limit: i64) -> Result<i64, i64>;
    fn read(&mut self, limit: usize) -> Result<i64, i64>;
    fn bytes(&mut self, out: &mut [u8]) -> Result<(), i64>;
    fn write(&mut self, count: usize) -> Result<(), i64>;
    fn progress(&mut self, value: i32) -> Result<(), i64>;
}

#[derive(Clone, Copy)]
pub enum Operation {
    Copy,
    Hash,
    Prepare,
    Download,
}
impl Operation {
    pub fn parse(n: i32) -> Option<Self> {
        match n {
            0 => Some(Self::Copy),
            1 => Some(Self::Hash),
            2 => Some(Self::Prepare),
            3 => Some(Self::Download),
            _ => None,
        }
    }
    pub fn hashing(self) -> bool {
        matches!(self, Self::Hash | Self::Prepare)
    }
}

pub fn drive(
    io: &mut impl Ports,
    op: Operation,
    mut offset: i64,
    limit: i64,
    mut flow: Option<&mut Flow>,
) -> Result<(i64, Option<[u8; 32]>), i64> {
    if !(0..=MAX_SIZE).contains(&limit) || offset < 0 || offset > MAX_SIZE - limit {
        return Err(INVALID);
    }
    let download = matches!(op, Operation::Download);
    if download
        && (flow.is_some() || offset != 0 || limit == 0 || limit > mori_workspace::update::MAX_APK)
    {
        return Err(INVALID);
    }
    if let Some(state) = flow.as_ref() {
        if offset != 0 || op.hashing() || state.payload_left() != Some(limit) {
            return Err(INVALID);
        }
    }
    let mut zeroes = 0;
    let mut next = |io: &mut _, maximum: usize| -> Result<i64, i64> {
        loop {
            let n = Ports::read(io, maximum)?;
            if n < -1 || n > maximum as i64 {
                return Err(INVALID);
            }
            if n != 0 {
                zeroes = 0;
                return Ok(n);
            }
            zeroes += 1;
            if zeroes >= 3 {
                return Err(STALLED);
            }
        }
    };
    while offset > 0 {
        let skipped = io.skip(offset)?;
        if skipped < 0 || skipped > offset {
            return Err(INVALID);
        }
        if skipped == 0 {
            let read = next(io, offset.min(CHUNK as i64) as usize)?;
            if read < 0 {
                return Err(EARLY_EOF);
            }
            offset -= read;
        } else {
            offset -= skipped
        }
    }
    let bounded = matches!(op, Operation::Prepare);
    let mut digest = op
        .hashing()
        .then(|| (Sha256::new(), vec![0u8; CHUNK.min(limit as usize)]));
    let mut total = 0i64;
    let mut last_percent = 0;
    let start = Instant::now();
    // The flow only compares differences. Force a first UI sample even when
    // this stream starts immediately after the helper was loaded.
    let base = flow
        .as_ref()
        .map_or(0, |state| state.words()[4].saturating_add(201));
    while bounded || total < limit {
        let remaining = limit - total;
        let n = next(io, remaining.clamp(1, CHUNK as i64) as usize)?;
        if n < 0 {
            if bounded {
                break;
            }
            return Err(EARLY_EOF);
        }
        if n > remaining {
            return Err(TOO_LARGE);
        }
        if let Some((hasher, buffer)) = &mut digest {
            let data = &mut buffer[..n as usize];
            io.bytes(data)?;
            hasher.update(data);
        }
        if !matches!(op, Operation::Hash) {
            io.write(n as usize)?
        }
        total += n;
        if download {
            // Verification and durable publication, not EOF, complete the update.
            let percent = ((total * 100 / limit) as i32).min(99);
            if percent > last_percent {
                io.progress(percent)?;
                last_percent = percent;
            }
        }
        if let Some(state) = flow.as_deref_mut() {
            match state.add(
                n as i32,
                base.saturating_add(start.elapsed().as_millis() as i64),
            ) {
                NO_PROGRESS => {}
                value @ 0..=100 => io.progress(value)?,
                _ => return Err(INVALID),
            }
        }
    }
    Ok((total, digest.map(|(h, _)| h.finalize().into())))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Probe {
        input: Vec<u8>,
        pos: usize,
        output: Vec<u8>,
        reports: Vec<i32>,
        stall: bool,
    }
    impl Ports for Probe {
        fn skip(&mut self, _: i64) -> Result<i64, i64> {
            Ok(0)
        }
        fn read(&mut self, limit: usize) -> Result<i64, i64> {
            if self.stall {
                return Ok(0);
            }
            let n = (self.input.len() - self.pos).min(limit).min(4093);
            self.pos += n;
            Ok(if n == 0 { -1 } else { n as i64 })
        }
        fn bytes(&mut self, out: &mut [u8]) -> Result<(), i64> {
            out.copy_from_slice(&self.input[self.pos - out.len()..self.pos]);
            Ok(())
        }
        fn write(&mut self, n: usize) -> Result<(), i64> {
            self.output
                .extend_from_slice(&self.input[self.pos - n..self.pos]);
            Ok(())
        }
        fn progress(&mut self, n: i32) -> Result<(), i64> {
            self.reports.push(n);
            Ok(())
        }
    }
    #[test]
    fn exact_copies_leave_the_receipt_unread_and_require_flush() {
        let mut io = Probe {
            input: vec![7; CHUNK + 200],
            ..Default::default()
        };
        let mut flow = Flow::from_words([CHUNK as i64, 0, 0, 0, 0, 0]).unwrap();
        flow.upload_ready(false, 0);
        let n = drive(&mut io, Operation::Copy, 0, CHUNK as i64, Some(&mut flow))
            .unwrap()
            .0;
        assert_eq!(n, CHUNK as i64);
        assert_eq!(io.pos, CHUNK);
        assert_eq!(io.output.len(), CHUNK);
        assert!(!io.reports.is_empty());
        assert_eq!(flow.payload_left(), Some(0));
        assert_eq!(flow.flushed(), 0);
        assert_eq!(flow.receipt(true, true, n), 0);
    }
    #[test]
    fn range_copy_and_upper_bound_are_distinct() {
        let mut io = Probe {
            input: b"0123456789".to_vec(),
            ..Default::default()
        };
        drive(&mut io, Operation::Copy, 3, 4, None).unwrap();
        assert_eq!(io.output, b"3456");
        assert_eq!(
            drive(&mut io, Operation::Prepare, 0, 2, None),
            Err(TOO_LARGE)
        );
        assert_eq!(io.output, b"345678");
        assert_eq!(drive(&mut io, Operation::Hash, 0, 1, None), Err(EARLY_EOF));
        io.stall = true;
        assert_eq!(drive(&mut io, Operation::Copy, 0, 1, None), Err(STALLED));
        assert_eq!(
            drive(&mut io, Operation::Copy, i64::MAX, 1, None),
            Err(INVALID)
        );
    }
}
