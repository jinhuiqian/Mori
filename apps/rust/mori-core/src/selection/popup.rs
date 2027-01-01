//! Translation results, language selection and offline model management.
mod layout;
mod model;
mod paint;
#[cfg(test)]
mod proof;
mod window;
pub use model::{
    action, field, mode, unavailable_target, ANCHORED, BUSY, CAN_COPY, COPIED, DISABLED,
    ERROR_NOTE, FIRST, GOOD_NOTE, GUIDANCE, HAS_PAIRS, MENU, MOTION, PINNED,
};
pub use window::{
    mori_translation_begin_v1, mori_translation_commit_v1, mori_translation_create_v1,
    mori_translation_dismiss_v1, mori_translation_text_v1,
};
