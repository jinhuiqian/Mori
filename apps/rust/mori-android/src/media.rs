//! Preview size and JPEG retry policy. Only dimensions cross JNI, never bitmaps.
use jni_sys::{jboolean, jint, jlong, jobject, JNIEnv};

fn preview(width: i32, height: i32, edge: i32, attempt: i32, compatible: bool) -> Option<i64> {
    if !(1..=0xFFFFFF).contains(&width) || !(1..=0xFFFFFF).contains(&height) || attempt < 0 {
        return None;
    }
    let longest = width.max(height);
    let (edge, quality) = if compatible {
        // Full preview keeps its original pixel grid for older clients.
        (longest, *[88, 72, 52, 32].get(attempt as usize)?)
    } else {
        let target = match attempt {
            0 => edge.clamp(160, 640).min(longest),
            n if n % 3 != 0 => longest,
            _ if longest > 160 => (longest * 4 / 5).max(160),
            _ => return None,
        };
        (target, [88, 80, 72][attempt as usize % 3])
    };
    let scaled = |n: i32| {
        ((i64::from(n) * i64::from(edge) + i64::from(longest) / 2) / i64::from(longest)).max(1)
    };
    Some((i64::from(quality) << 48) | (scaled(width) << 24) | scaled(height))
}

#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriMedia_plan(
    _: *mut JNIEnv,
    _: jobject,
    width: jint,
    height: jint,
    edge: jint,
    attempt: jint,
    compatible: jboolean,
) -> jlong {
    preview(width, height, edge, attempt, compatible != 0).unwrap_or(0)
}
