//! Win32 screenshot, pin and screen-recording primitives.
//! All host handles are borrowed for the duration of a single call.
pub(crate) mod editor;
mod gdi;
pub(crate) mod geometry;
pub(crate) mod overlay;
pub(crate) mod pin;
pub(crate) mod stitch;
use std::{ffi::c_void, ptr::null_mut};

type Raw = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
    pub w: i32,
    pub h: i32,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

fn checked_len(w: i32, h: i32, cap: usize) -> Option<usize> {
    let pixels = usize::try_from(w)
        .ok()?
        .checked_mul(usize::try_from(h).ok()?)?;
    if pixels == 0 || pixels > cap {
        return None;
    }
    pixels.checked_mul(4)
}
fn protect<T: Default>(f: impl FnOnce() -> T) -> T {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or_default()
}
#[inline]
fn limit(v: i32, min: i32, max: i32) -> i32 {
    v.max(min).min(max.max(min))
}

pub(crate) mod gif;
pub(crate) mod record;
