//! The Android pending list uses platform text measurement and scrolling.
//! Rust performs row placement and validates actions against the last frame.
//! The layout ABI never carries text, record identifiers or device identities.
use jni_sys::{jboolean, jint, jintArray, jlong, jobject, JNIEnv};

const WORDS: usize = 32;
const LOADING: i32 = 1;
const MUTATING: i32 = 2;
const MORE: i32 = 4;
const ERROR: i32 = 8;
const CAN_BULK_MOVE: i32 = 16;
const EDITABLE: i32 = 32;
const CHECK: i32 = 1;
const OVERDUE: i32 = 2;
const ITEM: i32 = 4;

fn allowed(
    action: i32,
    index: i32,
    frame: i64,
    shown: i64,
    flags: i32,
    row: i32,
    count: i32,
) -> bool {
    if frame <= 0 || frame != shown || count < 0 {
        return false;
    }
    let idle = flags & (LOADING | MUTATING) == 0;
    let valid = (0..count).contains(&index);
    match action {
        1 => true, // Back
        2 => flags & MUTATING == 0 && (0..4).contains(&index),
        3 => idle && flags & MORE != 0,
        4 => idle && flags & ERROR != 0,
        5 => valid,
        6 => valid && idle && flags & EDITABLE != 0,
        7 => valid && idle && row & CHECK != 0,
        8 => valid && idle && row & (OVERDUE | ITEM) == OVERDUE | ITEM,
        9 => idle && flags & CAN_BULK_MOVE != 0,
        _ => false,
    }
}

struct Layout {
    viewport: i32,
    density: f32,
}
impl Layout {
    fn px(&self, dp: f32) -> i32 {
        (self.density * dp).round() as i32
    }
    fn center(space: i32, content: i32) -> i32 {
        ((space - content).max(0) + 1) / 2
    }

    // The action wraps to a second line at the same measured width as Flutter.
    fn header(&self, v: &[i32; WORDS], out: &mut [i32; WORDS]) {
        let d = |x| self.px(x);
        let (height, back_w, back_h, title_h, tabs_w, tabs_h, move_w, move_h, error_h) =
            (v[2], v[3], v[4], v[5], v[6], v[7], v[8], v[9], v[10]);
        let w = self.viewport;
        let top = d(6.);
        let lead_h = back_h.max(title_h);
        out[0..4].copy_from_slice(&[d(8.), top + Self::center(lead_h, back_h), back_w, back_h]);
        let tx = d(8.) + back_w + d(6.);
        out[4..8].copy_from_slice(&[
            tx,
            top + Self::center(lead_h, title_h),
            (w - tx - d(14.)).max(0),
            title_h,
        ]);
        let y = top + lead_h + d(6.);
        let line = (w - d(28.)).max(0);
        let wrap = move_w > 0 && tabs_w + d(8.) + move_w > line;
        let first = if wrap { tabs_h } else { tabs_h.max(move_h) };
        out[8..12].copy_from_slice(&[
            d(14.),
            y + Self::center(first, tabs_h),
            tabs_w.min(line),
            tabs_h,
        ]);
        let (mx, my) = if wrap {
            (d(14.), y + first + d(6.))
        } else {
            (w - d(14.) - move_w, y + Self::center(first, move_h))
        };
        out[12..16].copy_from_slice(&[mx, my, move_w, move_h]);
        let after = if wrap { my + move_h } else { y + first };
        let error_y = after + d(10.);
        out[16..20].copy_from_slice(&[0, error_y, w, error_h]);
        let list_y = error_y + error_h;
        out[20..24].copy_from_slice(&[0, list_y, w, (height - list_y).max(0)]);
    }

    // layout(1) gives the available title width before Android lays out the
    // glyphs. layout(2) uses the resulting multiline heights and chip width.
    fn row(&self, v: &[i32; WORDS], out: &mut [i32; WORDS]) {
        let d = |x| self.px(x);
        let w = self.viewport;
        let (flags, heading_h, title_h, chip_w, chip_h, move_w, move_h) =
            (v[2], v[3], v[4], v[5], v[6], v[7], v[8]);
        let overdue = flags & OVERDUE != 0;
        let cx = d(4.7) + if overdue { d(4.5) } else { 0 };
        let text_x = cx + d(44.);
        let max_x = w - d(29.7);
        let title_w = (max_x - text_x - if move_w == 0 { 0 } else { move_w + d(6.) }).max(0);
        let gap = if chip_h > 0 { d(3.) } else { 0 };
        let text_h = title_h + gap + chip_h;
        let h = text_h.max(d(40.)).max(move_h);
        let top = heading_h + d(8.2);
        let ty = top + Self::center(h, text_h);
        out[0..4].copy_from_slice(&[text_x, ty, title_w, title_h]);
        out[4..8].copy_from_slice(&[text_x, ty + title_h + gap, chip_w.min(title_w), chip_h]);
        out[8..12].copy_from_slice(&[cx, top + Self::center(h, d(40.)), d(40.), d(40.)]);
        out[12..16].copy_from_slice(&[
            max_x - move_w,
            top + Self::center(h, move_h),
            move_w,
            move_h,
        ]);
        out[16..20].copy_from_slice(&[0, 0, w, heading_h]);
        out[20..24].copy_from_slice(&[w - d(25.7), top + Self::center(h, d(15.)), d(15.), d(15.)]);
        out[24..28].copy_from_slice(&[
            d(4.7),
            top + Self::center(h, d(22.)),
            if overdue { d(2.5) } else { 0 },
            d(22.),
        ]);
        out[28] = top + h + d(8.2);
    }
}

fn layout(mode: i32, values: &mut [i32; WORDS]) -> bool {
    if !(1..=16384).contains(&values[0])
        || !(100..=12000).contains(&values[1])
        || values[2..=10].iter().any(|x| !(0..=1_000_000).contains(x))
    {
        return false;
    }
    let cfg = Layout {
        viewport: values[0],
        density: values[1] as f32 / 1000.,
    };
    let mut out = [0; WORDS];
    match mode {
        0 => cfg.header(values, &mut out),
        1 | 2 => cfg.row(values, &mut out),
        _ => return false,
    }
    *values = out;
    true
}

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriPending_allowed(
    _: *mut JNIEnv,
    _: jobject,
    action: jint,
    index: jint,
    frame: jlong,
    shown: jlong,
    flags: jint,
    row: jint,
    count: jint,
) -> jboolean {
    allowed(action, index, frame, shown, flags, row, count) as jboolean
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriPending_layout(
    env: *mut JNIEnv,
    _: jobject,
    mode: jint,
    values: jintArray,
) -> jboolean {
    let api = unsafe { &**env };
    let (Some(len), Some(read), Some(write)) = (
        api.GetArrayLength,
        api.GetIntArrayRegion,
        api.SetIntArrayRegion,
    ) else {
        return 0;
    };
    if values.is_null() || unsafe { len(env, values) } != WORDS as i32 {
        return 0;
    }
    // SAFETY: the private layout scratch array and stack storage both have
    // exactly WORDS entries. There is no native handle between frames.
    let mut data = [0i32; WORDS];
    unsafe { read(env, values, 0, WORDS as i32, data.as_mut_ptr()) }
    if !layout(mode, &mut data) {
        return 0;
    }
    unsafe { write(env, values, 0, WORDS as i32, data.as_ptr()) }
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn width_changes_the_wrap_not_the_actions() {
        for width in [355, 820] {
            let mut input = [0; WORDS];
            input[..11].copy_from_slice(&[width, 1000, 648, 92, 48, 20, 232, 36, 136, 30, 0]);
            assert!(layout(0, &mut input));
            assert_eq!(input[13] > input[9] + input[11], width < 400);
            assert_eq!(input[21] + input[23], 648);
        }
    }
    #[test]
    fn old_frames_and_non_toggleable_rows_never_submit() {
        assert!(!allowed(7, 0, 3, 4, 0, CHECK, 1));
        assert!(!allowed(7, 0, 4, 4, 0, 0, 1));
        assert!(!allowed(7, 0, 4, 4, MUTATING, CHECK, 1));
        assert!(!allowed(8, 0, 4, 4, 0, OVERDUE, 1));
        assert!(allowed(8, 0, 4, 4, 0, OVERDUE | ITEM, 1));
        assert!(!allowed(8, 1, 4, 4, 0, OVERDUE | ITEM, 1));
    }
}
