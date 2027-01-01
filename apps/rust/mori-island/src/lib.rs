//! Native Windows taskbar island. Windows, composition, frame pacing and
//! device sampling share the existing desktop host's message loop.
#![deny(unsafe_op_in_unsafe_fn)]

mod audio;
mod background;
mod bands;
mod canvas;
pub use canvas::resolve_2x;
mod capsule;
pub use capsule::{desktop, reminder};
mod contour;
mod devices;
pub use devices::desktop::{ControlCenter, ControlHit};
mod eyes;
mod face;
mod host;
mod interaction;
mod layout;
mod motion;
pub mod panel;
mod panel_draw;
mod performance;
mod pixels;
mod placement;
mod playback;
pub use playback::mixer::desktop::{AudioEngine, AudioRow, Mix};
pub use playback::mixer::{file_description, original_filename};
mod player;
mod score;
pub use playback::{adjacent, around, around_id, resolve_track, NetEaseClock};
pub use score::{Lyrics, Score};
mod status;
mod timeline;

// The C++ host and native fixtures consume a static archive outside Cargo.
// Preserve the same Windows imports for these builds as for Rust binaries.
#[cfg(target_env = "msvc")]
#[used]
#[link_section = ".drectve"]
static DEVICE_IMPORTS:[u8;b" /DEFAULTLIB:onecore.lib /DEFAULTLIB:bthprops.lib /DEFAULTLIB:cfgmgr32.lib /DEFAULTLIB:hid.lib /DEFAULTLIB:version.lib /DEFAULTLIB:comctl32.lib ".len()]=*b" /DEFAULTLIB:onecore.lib /DEFAULTLIB:bthprops.lib /DEFAULTLIB:cfgmgr32.lib /DEFAULTLIB:hid.lib /DEFAULTLIB:version.lib /DEFAULTLIB:comctl32.lib ";
