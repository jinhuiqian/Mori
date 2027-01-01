//! App-owned send originals. A directory is a unique slot, created once.
//! Never follow a symlink supplied by a restored index or a staged file.
use crate::journal::{string, valid_key};
use crate::transfer::MAX_SIZE;
use jni_sys::{jint, jobject, jstring, JNIEnv};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && !matches!(name, "." | "..") && !name.contains(['/', '\\', '\0'])
}
fn directory(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}
pub(super) fn slot(base: &Path, id: &str, name: &str) -> Option<PathBuf> {
    if !base.is_absolute() || !valid_key(false, id) || !valid_name(name) {
        return None;
    }
    let root = base.join("sent-originals");
    let dir = root.join(id);
    if !directory(&root) || !directory(&dir) {
        return None;
    }
    let file = dir.join(name);
    fs::symlink_metadata(&file).ok()?.is_file().then_some(file)
}
fn retain(base: &Path, cache: &Path, source: &Path, id: &str, name: &str, size: i64) -> Option<()> {
    if !valid_key(false, id)
        || !valid_name(name)
        || !(0..=MAX_SIZE).contains(&size)
        || !base.is_absolute()
        || !cache.is_absolute()
        || !source.is_absolute()
    {
        return None;
    }
    let info = fs::symlink_metadata(source).ok()?;
    if !info.is_file() || info.len() != size as u64 {
        return None;
    }
    let source = source.canonicalize().ok()?;
    let cache = cache.canonicalize().ok()?;
    if !source.starts_with(&cache) || cache.parent().is_none() {
        return None;
    }
    let root = base.join("sent-originals");
    match fs::create_dir(&root) {
        Ok(()) => {}
        Err(_) if directory(&root) => {}
        Err(_) => return None,
    }
    let dir = root.join(id);
    fs::create_dir(&dir).ok()?;
    if fs::rename(source, dir.join(name)).is_err() {
        let _ = fs::remove_dir(&dir);
        return None;
    }
    #[cfg(unix)]
    for path in [&dir, &root] {
        if let Ok(fd) = fs::File::open(path) {
            let _ = fd.sync_all();
        }
    }
    Some(())
}

// Return only unindexed single-file slots. Never guess among multiple files
// and never enumerate children of a directory link.
fn recover(base: &Path, listed: &str) -> String {
    let mut out = String::from("ok");
    let root = base.join("sent-originals");
    if !directory(&root) {
        return out;
    }
    let Ok(entries) = fs::read_dir(&root) else {
        return out;
    };
    let known: HashSet<_> = listed.split('\0').collect();
    for entry in entries.flatten() {
        let Ok(id) = entry.file_name().into_string() else {
            continue;
        };
        if !valid_key(false, &id) || known.contains(id.as_str()) || !directory(&entry.path()) {
            continue;
        }
        let Ok(mut children) = fs::read_dir(entry.path()) else {
            continue;
        };
        let Some(Ok(child)) = children.next() else {
            continue;
        };
        if children.next().is_some() {
            continue;
        }
        let Ok(name) = child.file_name().into_string() else {
            continue;
        };
        let Ok(info) = fs::symlink_metadata(child.path()) else {
            continue;
        };
        if !valid_name(&name) || !info.is_file() {
            continue;
        }
        let at = info
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis());
        for field in [id, name, info.len().to_string(), at.to_string()] {
            out.push('\0');
            out.push_str(&field);
        }
    }
    out
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriOriginals_files(
    env: *mut JNIEnv,
    _: jobject,
    base: jstring,
    op: jint,
    payload: jstring,
) -> jstring {
    let result = (|| {
        let root = unsafe { string(env, base, 4096) }?;
        let base = Path::new(&root);
        if !base.is_absolute() {
            return None;
        }
        let data = unsafe {
            string(
                env,
                payload,
                match op {
                    0 => 16 * 1024 * 1024,
                    3 => 256 * 1024,
                    _ => 16384,
                },
            )
        }?;
        let response = if op == 0 {
            recover(base, &data)
        } else if matches!(op, 3..=5) {
            crate::previews::access(base, op, &data)?
        } else {
            let fields = data.split('\0').collect::<Vec<_>>();
            match (op, fields.as_slice()) {
                (1, [cache, source, id, name, size]) => {
                    retain(
                        base,
                        Path::new(cache),
                        Path::new(source),
                        id,
                        name,
                        size.parse().ok()?,
                    )?;
                }
                (2, [id, name]) => {
                    slot(base, id, name)?;
                }
                _ => return None,
            }
            "ok".to_owned()
        };
        let units = response.encode_utf16().collect::<Vec<_>>();
        Some(unsafe { (**env).NewString?(env, units.as_ptr(), units.len().try_into().ok()?) })
    })();
    result.unwrap_or(std::ptr::null_mut())
}
