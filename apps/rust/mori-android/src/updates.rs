//! Android update cache. The caller checks the actual archive with Android's
//! package manager and the installed signers before committing and installing.
use crate::journal::string;
use jni_sys::{jint, jlong, jobject, jstring, JNIEnv};
use mori_workspace::update::{valid, MAX_MANIFEST};
use serde_json::Value;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::Path,
};

fn parse(text: &str) -> Option<Value> {
    if text.len() > MAX_MANIFEST as usize {
        return None;
    }
    let v: Value = serde_json::from_str(text).ok()?;
    valid(
        v["packageName"].as_str()?,
        v["versionCode"].as_i64()?,
        v["versionName"].as_str()?,
        v["sha256"].as_str()?,
        v["sizeBytes"].as_i64()?,
    )
    .then_some(v)
}

fn length(file: &Path) -> Option<Option<u64>> {
    match fs::symlink_metadata(file) {
        Ok(m) if m.is_file() => Some(Some(m.len())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Some(None),
        _ => None,
    }
}
fn sync(_dir: &Path) {
    #[cfg(unix)]
    if let Ok(f) = File::open(_dir) {
        let _ = f.sync_all();
    }
}
fn remove(path: &Path) -> Option<()> {
    if length(path)?.is_some() {
        fs::remove_file(path).ok()?;
    }
    Some(())
}

// latest.json.new is the commit marker. If still present at recovery,
// latest.json still describes the previous version, so restore its APK.
fn recover(dir: &Path) -> Option<()> {
    let marker = dir.join("latest.json.new");
    let old = dir.join("previous.apk");
    let target = dir.join("latest.apk");
    if length(&marker)?.is_some() {
        length(&target)?;
        if length(&old)?.is_some() {
            fs::rename(&old, &target).ok()?;
        }
        sync(dir);
        fs::remove_file(marker).ok()?;
    } else {
        remove(&old)?;
    }
    Some(())
}
fn cache(base: &Path, op: i32, metadata: &str, installed: i64) -> Option<String> {
    if !base.is_absolute() {
        return None;
    }
    let dir = base.join("updates");
    if op == 1 && !dir.exists() {
        fs::create_dir(&dir).ok()?;
    }
    if !fs::symlink_metadata(&dir).ok()?.is_dir() {
        return None;
    }
    recover(&dir)?;
    let manifest = dir.join("latest.json");
    let apk = dir.join("latest.apk");
    let partial = dir.join("latest.apk.part");
    let ok = || Some("ok".to_owned());
    match op {
        0 | 3 => {
            if length(&manifest)?? > MAX_MANIFEST {
                return None;
            }
            let mut raw = String::new();
            File::open(&manifest)
                .ok()?
                .take(MAX_MANIFEST + 1)
                .read_to_string(&mut raw)
                .ok()?;
            let info = parse(&raw)?;
            if op == 3 {
                if info["versionCode"].as_i64()? <= installed {
                    remove(&apk)?;
                    remove(&manifest)?;
                }
                return ok();
            }
            if length(&apk)?? != info["sizeBytes"].as_u64()? {
                return None;
            }
            Some(raw)
        }
        1 => {
            remove(&partial)?;
            ok()
        }
        2 => {
            let info = parse(metadata)?;
            if info["versionCode"].as_i64()? <= installed
                || length(&partial)?? != info["sizeBytes"].as_u64()?
            {
                return None;
            }
            length(&manifest)?;
            let backup = length(&apk)?.is_some();
            let marker = dir.join("latest.json.new");
            let old = dir.join("previous.apk");
            let result = (|| {
                let mut f = OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&marker)
                    .ok()?;
                f.write_all(metadata.as_bytes()).ok()?;
                f.sync_all().ok()?;
                drop(f);
                sync(&dir);
                if backup {
                    fs::rename(&apk, &old).ok()?;
                    sync(&dir);
                }
                fs::rename(&partial, &apk).ok()?;
                sync(&dir);
                fs::rename(&marker, &manifest).ok()?;
                sync(&dir);
                let _ = remove(&old);
                ok()
            })();
            if result.is_none() {
                let _ = recover(&dir);
            }
            result
        }
        _ => None,
    }
}

#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriUpdates_cache(
    env: *mut JNIEnv,
    _: jobject,
    base: jstring,
    op: jint,
    text: jstring,
    installed: jlong,
) -> jstring {
    let result = (|| {
        let metadata = if text.is_null() {
            String::new()
        } else {
            unsafe { string(env, text, MAX_MANIFEST as usize) }?
        };
        let response = if op == 4 {
            parse(&metadata)?;
            "ok".to_owned()
        } else {
            let root = unsafe { string(env, base, 4096) }?;
            cache(Path::new(&root), op, &metadata, installed)?
        };
        let units = response.encode_utf16().collect::<Vec<_>>();
        Some(unsafe { (**env).NewString?(env, units.as_ptr(), units.len().try_into().ok()?) })
    })();
    result.unwrap_or(std::ptr::null_mut())
}

/// Resolve the official release permalink without trusting arbitrary redirects.
#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriUpdates_publicLatest(
    env: *mut JNIEnv, _: jobject, location: jstring, version: jstring,
) -> jstring {
    let result = (|| {
        let location = unsafe { string(env, location, 256) }?;
        let version = unsafe { string(env, version, 40) }?;
        let value = match crate::release_feed::latest(&location, &version).ok()? {
            None => serde_json::json!({"status":"已是最新版"}),
            Some(offer) => serde_json::json!({
                "status":offer.caption(), "page":offer.page, "version":offer.version
            }),
        };
        let units: Vec<_> = value.to_string().encode_utf16().collect();
        Some(unsafe { (**env).NewString?(env, units.as_ptr(), units.len().try_into().ok()?) })
    })();
    result.unwrap_or(std::ptr::null_mut())
}

/// A public release is only a link. It cannot populate the paired APK cache.
#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriUpdates_publicOffer(
    env: *mut JNIEnv,
    _: jobject,
    json: jstring,
    version: jstring,
) -> jstring {
    let result = (|| {
        let data = unsafe { string(env, json, crate::release_feed::LIMIT) }?;
        let version = unsafe { string(env, version, 40) }?;
        let value = match crate::release_feed::check(
            data.as_bytes(),
            "-android.apk",
            &version,
        ) {
            Err(reason) => serde_json::json!({"status":reason}),
            Ok(None) => serde_json::json!({"status":"已是最新版"}),
            Ok(Some(offer)) => serde_json::json!({
                "status":offer.caption(),
                "page":offer.page
            }),
        };
        let units: Vec<_> = value.to_string().encode_utf16().collect();
        Some(unsafe { (**env).NewString?(env, units.as_ptr(), units.len().try_into().ok()?) })
    })();
    result.unwrap_or(std::ptr::null_mut())
}

// 0 ignore, 1 no offer, 2 installed, 3 new offer, 4 repeat.
#[no_mangle]
pub extern "system" fn Java_dev_mori_MoriUpdates_offer(
    _: *mut JNIEnv,
    _: jobject,
    installed: jlong,
    local: jlong,
    remote: jlong,
    bits: jint,
) -> jint {
    if installed < 0 || local < 0 || remote < 0 || bits & !7 != 0 || bits & 1 != 0 {
        return 0;
    }
    if remote == 0 {
        return if local > installed { 0 } else { 1 };
    }
    if local > remote && local > installed {
        return 0;
    }
    if remote <= installed {
        return 2;
    }
    if bits & 2 != 0 && local == remote {
        return 4;
    }
    if bits & 4 != 0 && local == remote {
        return 0;
    }
    3
}
