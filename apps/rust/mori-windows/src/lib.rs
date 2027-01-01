//! Native Windows components. There is one Rust runtime per desktop host.
#![cfg(windows)]
pub use mori_island;
pub use mori_workspace::motion::{mori_workspace_ease_v1, mori_workspace_entry_v1};
pub use mori_workspace::wire::{
    mori_workspace_alloc_v1, mori_workspace_files_v1, mori_workspace_free_v1,
};
mod accessible;
mod capture;
mod chrome;
mod codec;
mod data;
mod graphics;
mod input;
mod launcher;
mod mirror;
mod model;
mod placement;
#[path = "../../shared/profile_upgrade.rs"]
mod profile_upgrade;
#[path = "../../shared/release_feed.rs"]
mod release_feed;
mod shelf;
mod todo;
mod translation;
mod ui;
mod window;
mod workspace;
pub use workspace::desktop::run_desktop;

/// No pointers or user content cross the workspace navigation boundary.
#[no_mangle]
pub extern "C" fn mori_workspace_route_v1(op: u32, flags: u32, location: u32, target: u32) -> u32 {
    mori_workspace::dispatch(op, flags, location, target)
}
