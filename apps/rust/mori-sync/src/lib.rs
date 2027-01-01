//! Platform-independent conflict resolution for the two Mori replicas.
//!
//! These functions receive local opaque row numbers and integer metadata.
//! They never see a row ID, text, credentials, file path or transferred blob.
//! Both hosts retain validation, deep copying, persistence and authorization.
//! Input is unchanged on error. Merge and prune return output counts.

#![forbid(unsafe_code)]

mod clipboard;
mod delivery;
mod exchange;
mod outbox;
mod pending;
mod todo;

pub use clipboard::{clipboard_merge, clipboard_prune};
pub use delivery::{clipboard_delivery, DELIVERY_WORDS};
pub use exchange::{ExchangeCursor, EXCHANGE_WORDS, MAX_HISTORY_COST, MAX_WIRE_BYTES};
pub use outbox::{companion_outbox, MAX_PACKET, OUTBOX_WORDS};
pub use pending::{pending_page, MAX_PENDING_WORDS, MIN_PENDING_WORDS};
pub use todo::todo_merge;

pub const INVALID: i32 = -1;
pub const TODO_KIND: i32 = -2;

pub const MAX_CLIPBOARD_ROWS: usize = 1000;
pub const MAX_CLIPBOARD_WORDS: usize = 20 + 2 * MAX_CLIPBOARD_ROWS * 12;
pub const MAX_PRUNE_WORDS: usize = 2 * MAX_CLIPBOARD_ROWS * 2;
pub const MAX_TODO_ROWS: usize = 20_000;
pub const MAX_TODO_FIELDS: usize = 14;
pub const MAX_TODO_WORDS: usize = 1 + MAX_TODO_ROWS * (2 + MAX_TODO_FIELDS * 2);
pub const TODO_INSERT: i64 = 0x8000;
pub const TODO_DELETE: i64 = 0x4000;

#[cfg(test)]
mod tests;
