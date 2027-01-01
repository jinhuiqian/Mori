//! Only the selected, authenticated companion can request the fixed APK.
//! Cached offers contain metadata only. A download always rechecks the exact
//! open handle it streams, even if the release was swapped after the offer.
use super::super::files::protocol::Digest;
use super::*;
use mori_workspace::update::{self, MAX_MANIFEST};
use std::{
    fs::{File, OpenOptions},
    io::{Seek, SeekFrom},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_DELETE, FILE_SHARE_READ,
};

#[derive(PartialEq, Eq)]
struct Stamp {
    length: u64,
    created: u64,
    modified: u64,
}
fn open(path: &Path) -> Option<(File, Stamp)> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    let m = file.metadata().ok()?;
    if !m.is_file() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return None;
    }
    Some((
        file,
        Stamp {
            length: m.len(),
            created: m.creation_time(),
            modified: m.last_write_time(),
        },
    ))
}
struct Offer {
    stamp: Stamp,
    manifest: Value,
}
pub struct Catalog {
    root: Option<PathBuf>,
    cache: Mutex<Option<Offer>>,
}

impl Catalog {
    pub(super) fn new(_profile_file: &Path) -> Self {
        #[cfg(test)]
        let root = _profile_file.parent().map(|p| p.join("update-fixture"));
        #[cfg(not(test))]
        let root = std::env::current_exe()
            .ok()
            .and_then(|p| Some(p.parent()?.parent()?.to_owned()));
        Self {
            root,
            cache: Mutex::new(None),
        }
    }

    fn candidate(&self) -> Option<(Value, File, Stamp)> {
        let root = self.root.as_ref()?;
        let (metadata, meta) = open(&root.join("release.json"))?;
        if !(1..=MAX_MANIFEST).contains(&meta.length) {
            return None;
        }
        let mut buf = Vec::with_capacity(meta.length as usize);
        metadata.take(MAX_MANIFEST + 1).read_to_end(&mut buf).ok()?;
        if buf.len() as u64 != meta.length {
            return None;
        }
        let data: Value =
            serde_json::from_slice(buf.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&buf)).ok()?;
        let fields = data.as_object()?;
        let field = |key: &str| {
            fields
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| v)
        };
        let package = field("packageName")?.as_str()?;
        let code = field("versionCode")?.as_i64()?;
        let name = field("versionName")?.as_str()?;
        let hash = field("sha256")?.as_str()?;
        let size = field("sizeBytes")?.as_i64()?;
        if !update::valid(package, code, name, hash, size) {
            return None;
        }
        let (file, stamp) = open(&root.join("Mori.apk"))?;
        if stamp.length != size as u64 {
            return None;
        }
        let mut manifest = json!({"packageName":package,"versionCode":code,"versionName":name,
            "sha256":hash.to_ascii_uppercase(),"sizeBytes":size});
        // Do not downgrade a malformed signer to a legacy offer.
        if let Some(value) = field("signerSha256") {
            let signer = value.as_str()?;
            if signer.len() != 64 || !signer.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            manifest["signerSha256"] = Value::String(signer.to_ascii_uppercase());
        }
        Some((manifest, file, stamp))
    }

    pub fn manifest(&self, gate: &Gate) -> Option<Value> {
        let mut cache = self.cache.lock().ok()?;
        let (manifest, mut file, stamp) = self.candidate()?;
        if cache
            .as_ref()
            .is_some_and(|last| last.stamp == stamp && last.manifest == manifest)
        {
            return Some(manifest);
        }
        *cache = None;
        let digest = hash(&mut file, gate, Instant::now())?;
        if manifest["sha256"] != digest {
            return None;
        }
        *cache = Some(Offer {
            stamp,
            manifest: manifest.clone(),
        });
        Some(manifest)
    }
}
fn hash(file: &mut File, gate: &Gate, start: Instant) -> Option<String> {
    let mut hash = Digest::new().ok()?;
    let mut buf = vec![0; 65536];
    loop {
        if !gate.live() || start.elapsed() >= Duration::from_secs(120) {
            return None;
        }
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        hash.add(&buf[..n]).ok()?;
    }
    hash.finish().ok()
}

pub(super) fn download(gate: &Gate, c: &mut Channel, request: &Value) -> io::Result<()> {
    let start = Instant::now();
    let selected = (|| {
        let expected = request["updateHash"].as_str()?;
        let (manifest, mut file, stamp) = gate.updates.candidate()?;
        if !manifest["sha256"].as_str()?.eq_ignore_ascii_case(expected) {
            return None;
        }
        if !hash(&mut file, gate, start)?.eq_ignore_ascii_case(expected) {
            return None;
        }
        file.seek(SeekFrom::Start(0)).ok()?;
        Some((file, stamp.length))
    })();
    if !gate.live() {
        return Err(closed());
    }
    let Some((mut file, size)) = selected else {
        return send(c, &json!({"ok":false,"reason":"update_changed"}));
    };
    send(c, &json!({"ok":true,"reason":"download","sizeBytes":size}))?;
    let mut remaining = size;
    let mut buf = vec![0; 65536];
    while remaining > 0 {
        if !gate.live() || start.elapsed() >= Duration::from_secs(120) {
            return Err(closed());
        }
        let count = remaining.min(buf.len() as u64) as usize;
        file.read_exact(&mut buf[..count])?;
        c.get_mut().write_all(&buf[..count])?;
        remaining -= count as u64;
    }
    c.get_mut().flush()
}
