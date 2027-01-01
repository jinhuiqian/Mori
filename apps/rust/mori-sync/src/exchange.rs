//! Cursor for a bidirectional companion snapshot. Each direction can be
//! active independently. Hosts own IDs, payload validation and durable commit.
//! A length plus one distinguishes an empty offer from an inactive transfer.
use crate::{MAX_CLIPBOARD_ROWS, MAX_TODO_ROWS};

pub const EXCHANGE_WORDS: usize = 6;
pub const MAX_WIRE_BYTES: i64 = 24 << 20;
pub const MAX_HISTORY_COST: i64 = 20 << 20;

#[derive(Default, Clone, Copy)]
pub struct ExchangeCursor([i64; EXCHANGE_WORDS]);

impl ExchangeCursor {
    pub fn restore(words: [i64; EXCHANGE_WORDS], history: bool) -> Option<Self> {
        let [offered, sent, ended, expected, received, bytes] = words;
        let limit = Self::capacity(history) + 1;
        if !(0..=limit).contains(&offered)
            || !(0..=limit).contains(&expected)
            || !(0..=offered.saturating_sub(1).max(0)).contains(&sent)
            || !(0..=expected.saturating_sub(1).max(0)).contains(&received)
            || !(0..=1).contains(&ended)
            || (ended == 1 && offered != sent + 1)
            || !(0..=MAX_WIRE_BYTES).contains(&bytes)
            || (received == 0 && bytes != 0)
        {
            return None;
        }
        Some(Self(words))
    }
    pub fn words(&self) -> &[i64; EXCHANGE_WORDS] {
        &self.0
    }
    fn capacity(history: bool) -> i64 {
        if history {
            MAX_CLIPBOARD_ROWS as i64
        } else {
            MAX_TODO_ROWS as i64
        }
    }
    pub fn offer(&mut self, history: bool, count: i64) -> Option<()> {
        if self.0[0] != 0 || !(0..=Self::capacity(history)).contains(&count) {
            return None;
        }
        self.0[0] = count + 1;
        Some(())
    }
    /// Returns true only for the single final request that emits *_end.
    pub fn next_row(&mut self, index: i64) -> Option<bool> {
        let [offered, sent, ended, ..] = self.0;
        if offered == 0 || index != sent || ended != 0 {
            return None;
        }
        if sent + 1 == offered {
            self.0[2] = 1;
            Some(true)
        } else {
            self.0[1] += 1;
            Some(false)
        }
    }
    pub fn acknowledge(&mut self) -> Option<()> {
        if self.0[2] != 1 {
            return None;
        }
        self.0[..3].fill(0);
        Some(())
    }
    pub fn begin(&mut self, history: bool, count: i64, version: i64) -> Option<()> {
        if self.0[3] != 0
            || !(0..=Self::capacity(history)).contains(&count)
            || !(1..=if history { 1 } else { 3 }).contains(&version)
        {
            return None;
        }
        self.0[3] = count + 1;
        Some(())
    }
    /// Android charges history by estimated storage cost. Other paths
    /// account for serialized bytes on the wire.
    pub fn receive(&mut self, index: i64, charge: i64, limit: i64) -> Option<()> {
        let [_, _, _, expected, received, bytes] = self.0;
        if index != received
            || received + 1 >= expected
            || charge <= 0
            || charge > limit.min(MAX_WIRE_BYTES).checked_sub(bytes)?
        {
            return None;
        }
        self.0[5] += charge;
        self.0[4] += 1;
        Some(())
    }
    pub fn finish(&mut self) -> Option<()> {
        if self.0[3] != self.0[4] + 1 {
            return None;
        }
        self.0[3..].fill(0);
        Some(())
    }
}
