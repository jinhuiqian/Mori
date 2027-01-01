//! Inspect only the application's managed send slots. Neither a preview
//! filename nor an original file path can be supplied by an external URI.
use crate::originals::slot;
use std::{
    fs, io,
    path::{Path, PathBuf},
};

fn folder(base: &Path) -> Option<Option<PathBuf>> {
    let path = base.join("sent-previews");
    match fs::symlink_metadata(&path) {
        Ok(info) if info.is_dir() => Some(Some(path)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Some(None),
        _ => None,
    }
}

fn original(base: &Path, id: &str, name: &str, expected: u64) -> Option<(u64, bool)> {
    let path = slot(base, id, name)?;
    let length = fs::symlink_metadata(&path).ok()?.len();
    let rebuildable = length > 0 && length == expected && fs::File::open(path).is_ok();
    Some((length, rebuildable))
}

fn preview(dir: &Path, id: &str) -> Option<(PathBuf, u64)> {
    // id is validated by slot() before this function is called.
    let path = dir.join(format!("{id}.jpg"));
    match fs::symlink_metadata(&path) {
        Ok(m) if m.is_file() => Some((path, m.len())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Some((path, 0)),
        _ => None,
    }
}

pub(super) fn access(base: &Path, op: i32, data: &str) -> Option<String> {
    let dir = folder(base)?;
    match op {
        3 => {
            let mut copies = 0u64;
            let mut rebuildable = 0u64;
            let mut fields = data.split('\0');
            while let Some(id) = fields.next() {
                let name = fields.next()?;
                let expected = fields.next()?.parse().ok()?;
                let indexed = fields.next()? == "1";
                if let Some((bytes, usable)) = original(base, id, name, expected) {
                    copies = copies.checked_add(bytes)?;
                    if indexed && usable {
                        if let Some((_, size)) = dir.as_ref().and_then(|d| preview(d, id)) {
                            rebuildable = rebuildable.checked_add(size)?;
                        }
                    }
                }
            }
            Some(format!("{copies}\0{rebuildable}"))
        }
        4 => {
            let parts = data.split('\0').collect::<Vec<_>>();
            let [id, name, expected] = parts.as_slice() else {
                return None;
            };
            if !original(base, id, name, expected.parse().ok()?).is_some_and(|(_, ok)| ok) {
                return Some("keep".into());
            }
            if let Some(dir) = dir {
                let Some((path, _)) = preview(&dir, id) else {
                    return Some("keep".into());
                };
                match fs::remove_file(path) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(_) => return None,
                }
            }
            Some("cleared".into())
        }
        5 => {
            let mut total = 0u64;
            if let Some(dir) = dir {
                for entry in fs::read_dir(dir).ok()? {
                    let info = fs::symlink_metadata(entry.ok()?.path()).ok()?;
                    if info.is_file() {
                        total = total.checked_add(info.len())?;
                    }
                }
            }
            Some(total.to_string())
        }
        _ => None,
    }
}
