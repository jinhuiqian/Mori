//! Android enters here before any activity, broadcast or background sync.
use crate::{journal::string, profile_upgrade::Upgrade};
use jni_sys::{jint, jlong, jobject, jstring, JNIEnv};
use std::{io, path::Path};

fn peer(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn include(path: &Path, dir: bool) -> bool {
    let Some(name) = path.to_str() else {
        return false;
    };
    let fields = name.split('/').collect::<Vec<_>>();
    match fields.as_slice() {
        ["shared_prefs" | "files" | "databases"] => dir,
        ["shared_prefs" | "databases", _] => !dir,
        ["files", "todo" | "clipboard-history" | "incoming-transfers" | "outgoing-transfers"] => {
            dir
        }
        ["files", "todo", id] => dir && peer(id),
        ["files", "todo", id, "files"] => dir && peer(id),
        ["files", "todo", id, "files", file] => !dir && peer(id) && file.ends_with(".blob"),
        ["files", "todo", id, state] => peer(id) && !dir && state.starts_with("state.bin"),
        ["files", "clipboard-history", file] => !dir && file.contains(".bin"),
        ["files", "incoming-transfers" | "outgoing-transfers", file] => {
            !dir && file.ends_with(".json")
        }
        _ => false,
    }
}

fn writable(path: &Path) -> bool {
    let Some(name) = path.to_str() else {
        return false;
    };
    let Some(id) = name
        .strip_prefix("files/todo/")
        .and_then(|s| s.strip_suffix("/state.bin"))
    else {
        return false;
    };
    peer(id)
}

/// 0 unchanged/success, 1 snapshot ready, -1 fail closed, -2 downgrade.
#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_ProfileUpgrade_transaction(
    env: *mut JNIEnv,
    _: jobject,
    base: jstring,
    build: jlong,
    operation: jint,
    id: jstring,
    sealed: jstring,
) -> jint {
    let Some(root) = (unsafe { string(env, base, 4096) }) else {
        return -1;
    };
    let root = Path::new(&root);
    if !root.is_absolute() || build <= 0 {
        return -1;
    }
    let vault = root.join("no_backup/mori-upgrade");
    let tx = Upgrade::new(root, &vault, build as u64, writable);
    let result = match operation {
        0 => tx.begin(include).map(i32::from),
        1 => {
            let Some(key) = (unsafe { string(env, id, 64) }) else {
                return -1;
            };
            if !peer(&key) {
                return -1;
            }
            let Some(bytes) = (unsafe { string(env, sealed, 48 << 20) }) else {
                return -1;
            };
            let path = root.join("files/todo").join(&key);
            if path.join("state.bin.bak").try_exists().unwrap_or(true) {
                return -1;
            }
            let relative = Path::new("files/todo").join(key).join("state.bin");
            tx.replace(&relative, bytes.as_bytes()).map(|_| 0)
        }
        2 => tx.commit().map(|_| 0),
        3 => tx.rollback().map(|_| 0),
        _ => return -1,
    };
    match result {
        Ok(status) => status,
        Err(e) if e.kind() == io::ErrorKind::Unsupported => -2,
        Err(_) => -1,
    }
}
