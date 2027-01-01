//! Mori's Android core. The service owns permissions, OS codecs and byte arrays.
//! Rust owns the bounded queue, recovery, pacing and timing calculations.
#![deny(unsafe_op_in_unsafe_fn)]

mod camera;
mod connection;
mod connection_jni;
mod history_jni;
mod mirror_io;
mod mirror_jni;
mod mobile_shell;
mod mobile_home;
mod maintenance;
mod mobile_lists;
mod editor;
mod routines;
mod service;
mod computers;
#[path = "../../shared/release_feed.rs"]
mod release_feed;
mod updates;
#[path = "../../shared/profile_upgrade.rs"]
mod profile_upgrade;
mod upgrade;
mod background;
mod receipts;
mod stream;
mod stream_jni;
mod journal;
mod replica_file;
mod originals;
mod previews;
mod media;
mod frames;
pub use mori_workspace::motion::{mori_workspace_ease_v1, mori_workspace_entry_v1};
pub use mori_workspace::wire::{
    mori_workspace_alloc_v1, mori_workspace_files_v1, mori_workspace_free_v1,
};
mod pending_surface;
mod setup;
mod permissions;
mod folders;
mod sync_jni;
#[cfg(test)]
mod tests;
mod today;
mod transfer;
mod transfer_jni;
#[cfg(test)]
mod transfer_tests;
mod video_queue;
mod video_timing;
mod workspace;
mod workspace_jni;

/// No pointers or user content cross the workspace navigation boundary.
#[no_mangle]
pub extern "C" fn mori_workspace_route_v1(op: u32, flags: u32, location: u32, target: u32) -> u32 {
    mori_workspace::dispatch(op, flags, location, target)
}
