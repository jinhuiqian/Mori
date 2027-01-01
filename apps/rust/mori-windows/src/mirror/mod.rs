//! Receiver and desktop host for the existing authenticated mirror protocol.
//! The renderer retains ownership of GPU textures and the decoder interface.
mod chrome;
mod geometry;
mod pipe;
mod playback;
pub(crate) mod session;
pub(crate) mod sound;
#[cfg(test)]
mod tests;
mod transport;
mod video;
pub(crate) mod window;
