//! Private transfer journals. Preserve the Android JSON format, but never
//! trust a record whose name, owner or identifier disagrees with its key.
use crate::transfer::MAX_SIZE;
use jni_sys::{jboolean, jint, jobject, jstring, JNIEnv};
use serde_json::{json, Value};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const MAX_RECORD: usize = 64 * 1024;
const RX_FIELDS: [&str; 8] = [
    "id",
    "peer",
    "name",
    "size",
    "hash",
    "uri",
    "published",
    "at",
];
const TX_FIELDS: [&str; 10] = [
    "id", "wire", "peer", "name", "size", "hash", "phase", "error", "updated", "camera",
];
fn schema(rx: bool) -> &'static [&'static str] {
    if rx {
        &RX_FIELDS
    } else {
        &TX_FIELDS
    }
}
fn hex(text: &str, n: usize, upper: bool) -> bool {
    text.len() == n
        && text.bytes().all(|b| {
            b.is_ascii_hexdigit()
                && if upper {
                    !b.is_ascii_lowercase()
                } else {
                    !b.is_ascii_uppercase()
                }
        })
}
pub(super) fn valid_key(rx: bool, key: &str) -> bool {
    if rx {
        key.split_once('-')
            .is_some_and(|(peer, id)| hex(peer, 64, true) && hex(id, 32, false))
    } else {
        key.len() == 36
            && key
                .bytes()
                .all(|b| b == b'-' || b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    }
}
fn record_key(row: &Value, rx: bool) -> Option<String> {
    let value = |key: &str| row.get(key)?.as_str();
    let peer = value("peer")?;
    let id = value("id")?;
    let name = value("name")?;
    if !hex(peer, 64, true)
        || !hex(value("hash")?, 64, true)
        || !(0..=MAX_SIZE).contains(&row["size"].as_i64()?)
        || name.trim().is_empty()
        || name.contains(['\0', '/', '\\'])
        || name == "."
        || name == ".."
    {
        return None;
    }
    let key = if rx {
        let uri = value("uri")?;
        if !uri.starts_with("content://media/")
            || uri.len() > 4096
            || uri.chars().any(char::is_control)
            || name.encode_utf16().count() > 180
            || name.chars().any(|v| v < ' ')
        {
            return None;
        }
        format!("{peer}-{id}")
    } else {
        if !hex(value("wire")?, 32, false)
            || !matches!(
                value("phase")?,
                "queued" | "sending" | "paused" | "cancelled" | "sent" | "failed" | "removed"
            )
        {
            return None;
        }
        id.into()
    };
    valid_key(rx, &key).then_some(key)
}
fn parse_fields(rx: bool, data: &str) -> Option<Value> {
    let mut fields = data.split('\0');
    let mut v = json!({});
    for key in schema(rx) {
        let text = fields.next()?;
        v[*key] = match *key {
            "size" | "at" | "updated" => Value::from(text.parse::<i64>().ok()?),
            "published" | "camera" => Value::from(text.parse::<bool>().ok()?),
            _ => Value::from(text),
        }
    }
    fields.next().is_none().then_some(v)
}
fn fields(rx: bool, row: &Value) -> Option<String> {
    let mut out = String::new();
    for key in schema(rx) {
        if !out.is_empty() {
            out.push('\0')
        }
        match *key {
            "size" => out.push_str(&row[*key].as_i64()?.to_string()),
            "at" | "updated" => {
                out.push_str(&row.get(key).map_or(Some(0), Value::as_i64)?.to_string())
            }
            "published" | "camera" => {
                out.push_str(if row.get(key).map_or(Some(false), Value::as_bool)? {
                    "true"
                } else {
                    "false"
                })
            }
            _ => {
                let s = if *key == "error" && row.get(key).is_none() {
                    ""
                } else {
                    row[*key].as_str()?
                };
                if s.contains('\0') {
                    return None;
                }
                out.push_str(s)
            }
        }
    }
    Some(out)
}
fn file(root: &Path, rx: bool, key: &str) -> Option<PathBuf> {
    if !root.is_absolute() || !valid_key(rx, key) {
        return None;
    }
    let dir = root.join(if rx {
        "incoming-transfers"
    } else {
        "outgoing-transfers"
    });
    match fs::symlink_metadata(&dir) {
        Ok(m) if m.is_dir() => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        _ => return None,
    }
    Some(dir.join(format!("{key}.json")))
}
fn load(path: &Path, rx: bool, key: &str) -> io::Result<Option<Value>> {
    let bad = || io::Error::from(io::ErrorKind::InvalidData);
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Ok(m) if m.is_file() && m.len() <= MAX_RECORD as u64 => {}
        _ => return Err(bad()),
    }
    let mut buf = Vec::new();
    File::open(path)?
        .take((MAX_RECORD + 1) as u64)
        .read_to_end(&mut buf)?;
    if buf.len() > MAX_RECORD {
        return Err(bad());
    }
    let row: Value = serde_json::from_slice(&buf).map_err(|_| bad())?;
    if record_key(&row, rx).as_deref() != Some(key) || fields(rx, &row).is_none() {
        return Err(bad());
    }
    Ok(Some(row))
}
fn store(path: &Path, row: &Value) -> Option<()> {
    static SERIAL: AtomicU64 = AtomicU64::new(1);
    let parent = path.parent()?;
    fs::create_dir_all(parent).ok()?;
    let bytes = serde_json::to_vec(row).ok()?;
    if bytes.len() > MAX_RECORD {
        return None;
    }
    let tmp = path.with_extension(format!(
        "{}.{}.tmp",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let mut output = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .ok()?;
    let result = output.write_all(&bytes).and_then(|_| output.sync_all());
    drop(output);
    if result.and_then(|_| fs::rename(&tmp, path)).is_err() {
        let _ = fs::remove_file(tmp);
        return None;
    }
    #[cfg(unix)]
    if let Ok(directory) = File::open(parent) {
        let _ = directory.sync_all();
    }
    Some(())
}
// 0 = read by key, 1 = commit, 2 = retire only the exact incoming row.
fn journal(root: &Path, rx: bool, op: i32, data: &str) -> Option<String> {
    if op == 0 {
        let path = file(root, rx, data)?;
        return fields(rx, &load(&path, rx, data).ok()??);
    }
    let mut next = parse_fields(rx, data)?;
    let key = record_key(&next, rx)?;
    let path = file(root, rx, &key)?;
    let old = load(&path, rx, &key).ok()?;
    if op == 2 && rx {
        if fields(true, &old?)? != data {
            return None;
        }
        fs::remove_file(path).ok()?;
    } else if op == 1 {
        if let Some(prior) = old {
            if rx
                && (["name", "size", "hash", "uri"]
                    .iter()
                    .any(|k| prior[*k] != next[*k])
                    || prior["published"] == true && next["published"] != true)
            {
                return None;
            }
            // Preserve fields from a newer compatible writer.
            for (k, v) in prior.as_object()? {
                if next.get(k).is_none() {
                    next[k] = v.clone()
                }
            }
        } else if rx && next["published"] == true {
            return None;
        }
        store(&path, &next)?;
    } else {
        return None;
    }
    Some("ok".into())
}
pub(super) unsafe fn string(env: *mut JNIEnv, value: jstring, max: usize) -> Option<String> {
    if value.is_null() {
        return None;
    }
    let api = unsafe { &**env };
    let len = unsafe { api.GetStringLength?(env, value) };
    if len <= 0 || len as usize > max {
        return None;
    }
    let mut buf = vec![0; len as usize];
    unsafe { api.GetStringRegion?(env, value, 0, len, buf.as_mut_ptr()) }
    if unsafe { api.ExceptionCheck?(env) } != 0 {
        return None;
    }
    String::from_utf16(&buf).ok()
}
#[no_mangle]
pub unsafe extern "system" fn Java_dev_mori_MoriJournal_exchange(
    env: *mut JNIEnv,
    _: jobject,
    base: jstring,
    incoming: jboolean,
    op: jint,
    payload: jstring,
) -> jstring {
    let result = (|| {
        let root = unsafe { string(env, base, 4096) }?;
        let data = unsafe { string(env, payload, MAX_RECORD) }?;
        let response = journal(Path::new(&root), incoming != 0, op, &data)?;
        let chars = response.encode_utf16().collect::<Vec<_>>();
        Some(unsafe { (**env).NewString?(env, chars.as_ptr(), chars.len() as i32) })
    })();
    result.unwrap_or(std::ptr::null_mut())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keys_cannot_traverse_or_replace_another_transfer() {
        let root = std::env::temp_dir().join(format!(
            "mori-record-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let peer = "A".repeat(64);
        let id = "a".repeat(32);
        let key = format!("{peer}-{id}");
        let path = file(&root, true, &key).unwrap();
        let parts = [
            id.as_str(),
            peer.as_str(),
            "资料-📷.jpg",
            "7",
            &"C".repeat(64),
            "content://media/external/downloads/123",
            "false",
            "22",
        ];
        let record = parts.join("\0");
        assert!(file(&root, false, "../outside").is_none());
        assert!(file(&root, true, &format!("{peer}-../outside")).is_none());
        assert!(journal(&root, true, 1, &record).is_some());
        assert_eq!(
            journal(&root, true, 0, &key).as_deref(),
            Some(record.as_str())
        );
        assert!(journal(&root, true, 1, &record.replace("123", "124")).is_none());
        let published = record.replace("false", "true");
        assert!(journal(&root, true, 1, &published).is_some());
        assert!(journal(&root, true, 1, &record).is_none());
        assert!(journal(&root, true, 2, &record).is_none());
        assert!(journal(&root, true, 2, &published).is_some());
        fs::write(&path, b"{bad").unwrap();
        assert!(journal(&root, true, 1, &record).is_none());
        assert_eq!(fs::read(&path).unwrap(), b"{bad");
        fs::remove_file(&path).unwrap();
        fs::remove_dir(path.parent().unwrap()).unwrap();
        fs::remove_dir(root).unwrap()
    }
}
