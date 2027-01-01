//! Bounded Android notification receipts. Text, titles and notification
//! actions stay with Android. Persist only the original ID and an opaque
//! per-source receipt key, never the computer identity itself.
use crate::journal::string;
use jni_sys::{jboolean, jlong, jobject, jstring, JNIEnv};
use sha2::{Digest, Sha256};
const MAX: usize = 128;

fn identifier(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|v| v.is_ascii_hexdigit())
}

fn plan(
    id: &str,
    kind: &str,
    at: i64,
    now: i64,
    peer: &str,
    enabled: bool,
    tap: bool,
    prior: &str,
) -> Option<String> {
    if !identifier(id)
        || !matches!(kind, "question" | "complete" | "windows")
        || at <= 0
        || now <= 0
        || (!peer.is_empty() && !identifier(peer))
    {
        return None;
    }
    if tap {
        return (enabled && !peer.is_empty() && at <= now.saturating_add(15_000))
            .then(|| "restore".into());
    }
    if now.abs_diff(at) > 300_000 {
        return None;
    }
    if !enabled {
        return Some("disabled".into());
    }
    let scoped = if peer.is_empty() {
        id.to_owned()
    } else {
        let key = Sha256::new()
            .chain_update(peer.as_bytes())
            .chain_update(id.as_bytes())
            .finalize();
        format!("{id}:{key:x}")
    };
    let mut records = Vec::with_capacity(MAX);
    for record in prior.lines().rev() {
        let valid = match record.split_once(':') {
            Some((old, key)) => identifier(old) && identifier(key),
            None => identifier(record),
        };
        if !valid {
            continue;
        }
        // An old ID-only receipt has no reliable owner. Preserve the old
        // suppression rule until this entry ages out of the bounded list.
        if record == id || record == scoped {
            return Some("duplicate".into());
        }
        records.push(record);
        if records.len() == MAX {
            break;
        }
    }
    records.truncate(MAX - 1);
    records.reverse();
    records.push(&scoped);
    Some(records.join("\n"))
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriNotices_plan(
    env: *mut JNIEnv,
    _: jobject,
    id: jstring,
    kind: jstring,
    at: jlong,
    now: jlong,
    peer: jstring,
    enabled: jboolean,
    tap: jboolean,
    prior: jstring,
) -> jstring {
    let result = (|| {
        let id = unsafe { string(env, id, 64) }?;
        let kind = unsafe { string(env, kind, 12) }?;
        let peer = if peer.is_null() {
            String::new()
        } else {
            unsafe { string(env, peer, 64) }?
        };
        let records = if prior.is_null() {
            String::new()
        } else {
            unsafe { string(env, prior, MAX * 130) }?
        };
        let answer = plan(&id, &kind, at, now, &peer, enabled != 0, tap != 0, &records)?;
        let chars = answer.encode_utf16().collect::<Vec<_>>();
        Some(unsafe { (**env).NewString?(env, chars.as_ptr(), chars.len() as i32) })
    })();
    result.unwrap_or(std::ptr::null_mut())
}
