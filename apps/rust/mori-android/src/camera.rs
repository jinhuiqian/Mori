//! Photo handoff presentation state. CameraX, Android permission prompts and
//! actual transfer jobs stay on Android. Rust only receives small typed events;
//! no image bytes, names, workspace identifiers or permission tokens cross JNI.

use jni_sys::{jboolean, jint, jintArray, jobject, jstring, JNIEnv};

const WORKING: u32 = 1 << 16;
const DENIED: u32 = 1 << 17;
const ISSUE: u32 = 0xff;
const RECEIPT: u32 = 0xff00;

const UNPAIRED: u32 = 1;
const NEEDS_PERMISSION: u32 = 2;
const PEER_CHANGED: u32 = 3;
const NO_CAMERA: u32 = 4;

const STORAGE: u32 = 1;
const SHOOTING: u32 = 2;
const QUEUED: u32 = 3;
const SAVED: u32 = 4;
const RETRY: u32 = 5;
const SWITCHED: u32 = 6;
const SAVE_FAILED: u32 = 7;
const CAPTURE_FAILED: u32 = 8;
const NOT_READY: u32 = 9;
const DELIVERED: u32 = 10;
const PAUSED: u32 = 11;
const FAILED: u32 = 12;
const CANCELLED: u32 = 13;
const SENDING: u32 = 14;
const REMOVED: u32 = 15;
const UNKNOWN: u32 = 16;
const ORIGINAL_GONE: u32 = 17;

const OPEN_MORI: i32 = 1;
const OPEN_SETTINGS: i32 = 2;
const RETRY_CAMERA: i32 = 3;

fn issue(state: u32, value: u32) -> u32 {
    (state & !ISSUE) | value
}
fn receipt(state: u32, value: u32) -> u32 {
    (state & !RECEIPT) | (value << 8)
}
fn finish(state: u32, value: u32) -> u32 {
    receipt(state & !WORKING, value)
}

pub fn advance(state: u32, event: i32) -> u32 {
    match event {
        1 => issue(state, UNPAIRED),
        2 => issue(state | DENIED, NEEDS_PERMISSION),
        3 => state & !DENIED,
        4 => issue(state, PEER_CHANGED),
        5 => issue(state, 0),
        6 => issue(state, NO_CAMERA),
        7 => receipt(state, STORAGE),
        8 => receipt(state | WORKING, SHOOTING),
        9 => finish(state, QUEUED),
        10 => finish(state, SAVED),
        11 => finish(state, RETRY),
        12 => finish(state, SWITCHED),
        13 => finish(state, SAVE_FAILED),
        14 => finish(state, CAPTURE_FAILED),
        15 => finish(state, NOT_READY),
        16 => receipt(state, DELIVERED),
        17 => receipt(state, PAUSED),
        18 => receipt(state, FAILED),
        19 => receipt(state, CANCELLED),
        20 => receipt(state, SENDING),
        21 => receipt(state, QUEUED),
        22 => receipt(state, REMOVED),
        23 => receipt(state, UNKNOWN),
        24 => receipt(state, ORIGINAL_GONE),
        _ => state,
    }
}

fn recovery(state: u32, current: bool) -> i32 {
    if !current {
        OPEN_MORI
    } else if state & DENIED != 0 {
        OPEN_SETTINGS
    } else {
        RETRY_CAMERA
    }
}

fn label(state: u32, role: i32) -> &'static str {
    match role {
        0 => match state & ISSUE {
            UNPAIRED => "请先在 Mori 中连接电脑",
            NEEDS_PERMISSION => "需要相机权限才能拍照",
            PEER_CHANGED => "电脑已切换，请重新打开拍照",
            NO_CAMERA => "无法打开相机，请检查权限或其他相机应用",
            _ => "",
        },
        1 => match (state & RECEIPT) >> 8 {
            STORAGE => "手机空间不足，未拍摄",
            SHOOTING => "正在拍照…",
            QUEUED => "已加入发送队列",
            SAVED => "照片已保留，打开 Mori 继续发送",
            RETRY => "照片已保留，请到发送记录重试",
            SWITCHED => "电脑已切换，照片未发送",
            SAVE_FAILED => "未能保存照片，请检查手机空间",
            CAPTURE_FAILED => "拍摄未完成，请重试",
            NOT_READY => "相机尚未就绪，请重试",
            DELIVERED => "已送达 ",
            PAUSED => "等待电脑连接 · 将自动续传",
            FAILED => "未送达，请到发送记录重试",
            CANCELLED => "发送已取消",
            SENDING => "正在发送…",
            REMOVED => "发送记录已移除",
            UNKNOWN => "请在发送记录中确认结果",
            ORIGINAL_GONE => "照片已变更或移除，请重新拍摄",
            _ => "拍下即发送",
        },
        _ => match role - 2 {
            OPEN_MORI => "打开 Mori",
            OPEN_SETTINGS => "打开权限设置",
            _ => "重试",
        },
    }
}

fn controls(state: u32, camera: bool, current: bool) -> i32 {
    let working = state & WORKING != 0;
    let ready = current && camera && !working && state & (ISSUE | DENIED) == 0;
    let delivered = (state & RECEIPT) >> 8 == DELIVERED;
    let denied = state & DENIED != 0;
    i32::from(working)
        | (i32::from(ready) << 1)
        | (i32::from(delivered) << 2)
        | (i32::from(denied) << 3)
        | (recovery(state, current) << 8)
}

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriCamera_advance(
    _: *mut JNIEnv,
    _: jobject,
    state: jint,
    event: jint,
) -> jint {
    advance(state as u32, event) as jint
}
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriCamera_controls(
    _: *mut JNIEnv,
    _: jobject,
    state: jint,
    camera: jboolean,
    current: jboolean,
) -> jint {
    controls(state as u32, camera != 0, current != 0)
}
#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriCamera_label(
    env: *mut JNIEnv,
    _: jobject,
    state: jint,
    role: jint,
) -> jstring {
    let s = label(state as u32, role);
    let mut chars = [0u16; 64];
    let mut len = 0;
    for (i, ch) in s.encode_utf16().take(chars.len()).enumerate() {
        chars[i] = ch;
        len += 1
    }
    // SAFETY: NewString copies exactly len UTF-16 code units before returning.
    unsafe {
        (**env)
            .NewString
            .map_or(std::ptr::null_mut(), |new| new(env, chars.as_ptr(), len))
    }
}

// The OS measures each text or accessibility target with its own fonts and
// insets. Calculate the flexible preview and the exact row origins in pixels.
// The preview gets only the space remaining after the fixed-height controls.
pub fn layout(
    width: i32,
    height: i32,
    top: i32,
    caption_width: i32,
    caption_height: i32,
    shutter_width: i32,
    shutter_height: i32,
    footer: i32,
) -> [i32; 6] {
    let space = |remaining: i32, part: i32| remaining.saturating_sub(part).max(0);
    let center = |child| {
        let delta = space(width, child);
        delta / 2 + delta % 2
    };
    let button_y = space(space(height, footer), shutter_height);
    let caption_y = space(button_y, caption_height);
    [
        top,
        space(caption_y, top),
        center(caption_width),
        caption_y,
        center(shutter_width),
        button_y,
    ]
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriCamera_layout(
    env: *mut JNIEnv,
    _: jobject,
    out: jintArray,
    width: jint,
    height: jint,
    top: jint,
    caption_width: jint,
    caption_height: jint,
    shutter_width: jint,
    shutter_height: jint,
    footer: jint,
) -> jboolean {
    let api = unsafe { &**env };
    let (Some(len), Some(write)) = (api.GetArrayLength, api.SetIntArrayRegion) else {
        return 0;
    };
    if out.is_null() || unsafe { len(env, out) } != 6 {
        return 0;
    }
    let coordinates = layout(
        width,
        height,
        top,
        caption_width,
        caption_height,
        shutter_width,
        shutter_height,
        footer,
    );
    // SAFETY: the supplied array has exactly six elements verified above.
    unsafe { write(env, out, 0, 6, coordinates.as_ptr()) };
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remaining_height_belongs_only_to_the_preview() {
        assert_eq!(
            layout(1080, 2200, 147, 240, 101, 205, 205, 53),
            [147, 1694, 420, 1841, 438, 1942]
        );
        assert_eq!(
            layout(870, 210, 147, 202, 63, 0, 0, 0),
            [147, 0, 334, 147, 435, 210]
        );
    }

    #[test]
    fn permission_failure_and_workspace_change_never_enable_shutter() {
        let mut state = advance(0, 2);
        assert_eq!(recovery(state, true), OPEN_SETTINGS);
        assert_eq!(controls(state, true, true) & 2, 0);
        state = advance(advance(state, 3), 5);
        assert_eq!(controls(state, true, true) & 2, 2);
        assert_eq!(controls(state,true,false) & 2,0);
        let changed = advance(state, 4);
        assert_eq!(controls(changed, true, false) & 2, 0);
        assert_eq!(recovery(changed, false), OPEN_MORI);
    }
    #[test]
    fn return_from_capture_is_not_a_delivery_confirmation() {
        let busy = advance(0, 8);
        assert_eq!(controls(busy, true, true) & 3, 1);
        for event in 9..=15 {
            let complete = advance(busy, event);
            assert_eq!(controls(complete, true, true) & 7, 2);
        }
        let queued = advance(busy, 9);
        assert_eq!(label(queued, 1), "已加入发送队列");
        assert_eq!(controls(advance(queued, 16), true, true) & 4, 4);
    }
}
