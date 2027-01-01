//! Preserve transfer IDs and verified payloads, never adopt the old inbox
//! as a writable destination. No network connection is opened during import.
use super::*;
use std::collections::HashSet;
const MAX: u64 = 1 << 30;
fn id(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}
fn field<'a>(v: &'a Value, name: &str) -> Result<&'a str> {
    v[name].as_str().ok_or(INVALID)
}
pub(super) fn import(s: &mut Snapshot, src: &Path, base: &Path) -> Result<()> {
    let dir = base.join("transfers");
    let prefs = s.json(Path::new("preferences.json"), 1 << 20)?;
    let custom = prefs
        .as_ref()
        .and_then(|v| v["ReceiveDirectory"].as_str())
        .map(Path::new);
    let default = std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Downloads/Mori"));
    let received = s.root.join("Received");
    let allowed = |p: &Path| {
        p.is_absolute() && (custom == Some(p) || default.as_deref() == Some(p) || p == received)
    };
    let mut rows = vec![];
    let mut ids = HashSet::new();
    let mut occupied = HashSet::new();
    for (inbound, sub) in [(true, "file-inbox"), (false, "file-outbox/saved-originals")] {
        let Some(entries) = s.entries(&src.join(sub))? else {
            continue;
        };
        for rel in entries {
            if rel
                .extension()
                .is_none_or(|ext| !ext.eq_ignore_ascii_case("json"))
            {
                continue;
            }
            let v = s.json(&rel, 65536)?.ok_or(READ)?;
            if !inbound && v["Hidden"] == true {
                continue;
            }
            let key = field(&v, "Id")?;
            let label = field(&v, "Name")?;
            let size = v["Size"].as_u64().filter(|n| *n <= MAX).ok_or(INVALID)?;
            let hash = field(&v, if inbound { "Sha256" } else { "Hash" })?;
            if !id(key)
                || rel.file_stem().and_then(|v| v.to_str()) != Some(key)
                || !ids.insert(key.to_owned())
                || !files::name(label)
                || hash.len() != 64
                || !hash.bytes().all(|c| c.is_ascii_hexdigit())
            {
                return Err(INVALID);
            }
            let at = history::timestamp(field(&v, if inbound { "Updated" } else { "Created" })?)
                .ok_or(INVALID)?;
            let mut wire = key;
            let mut target = String::new();
            let status = if inbound {
                let folder = Path::new(field(&v, "Directory")?);
                let original = field(&v, "Target")?;
                if !files::name(original) {
                    return Err(INVALID);
                }
                let trusted = allowed(folder);
                let phase = field(&v, "Phase")?;
                let file = folder.join(original);
                let have = trusted && matches!(phase, "saved" | "committing") && plain(&file)?;
                if have {
                    target = original.into();
                    if !occupied.insert(original.to_lowercase()) {
                        target = format!("{}-{}", &key[..8], original);
                        if !files::name(&target) || !occupied.insert(target.to_lowercase()) {
                            return Err(INVALID);
                        }
                    }
                    if !s.copy_exact(
                        &file,
                        &dir.join("Received").join(&target),
                        MAX,
                        Some((size, hash)),
                    )? {
                        return Err(CHANGED);
                    }
                    "Received"
                } else if matches!(phase, "receiving" | "committing" | "failed") {
                    if trusted {
                        for prefix in [".mori-"] {
                            let partial = folder.join(format!("{prefix}{key}.part"));
                            if s.copy_exact(&partial, &dir.join(format!("{key}.part")), size, None)?
                            {
                                break;
                            }
                        }
                    }
                    "Interrupted"
                } else if matches!(phase, "saved" | "cancelled") {
                    // A missing or moved receipt must not point to a different file.
                    "Cancelled"
                } else {
                    return Err(INVALID);
                }
            } else {
                let saved = src.join(sub).join(key).join(label);
                let staged = src.join(format!("file-outbox/{key}.snapshot"));
                let source = if plain(&s.root.join(&saved))? {
                    saved
                } else {
                    staged
                };
                let dest = dir.join("Sent").join(key).join(label);
                let path = s.root.join(source);
                if !s.copy_exact(&path, &dest, MAX, Some((size, hash)))? {
                    continue;
                }
                wire = v["WireId"].as_str().filter(|v| id(v)).unwrap_or(key);
                match v["Status"].as_str().unwrap_or("已送达") {
                    "已送达" => "Delivered",
                    "已取消" => "Cancelled",
                    "等待手机" | "发送中" | "等待保存" if v["ResumeVersion"] == 1 => {
                        "Queued"
                    }
                    _ => "Failed",
                }
            };
            rows.push(
                json!({"id":key,"wire":wire,"name":label,"hash":hash.to_ascii_uppercase(),
                "size":size,"at":at,"inbound":inbound,"state":status,"target":target}),
            );
        }
    }
    // Old clients also recorded successful deliveries without a resume
    // journal. Use only the named files in the configured inbox. Never
    // scan arbitrary directories or queue a received file for sending.
    if let Some(receipts) = s.json(&src.join("received-times.json"), 2 << 20)? {
        let receipts = receipts
            .as_object()
            .filter(|v| v.len() <= 500)
            .ok_or(INVALID)?;
        for (raw, stamp) in receipts {
            let file = Path::new(raw);
            let Some(label) = file.file_name().and_then(|v| v.to_str()) else {
                continue;
            };
            if !file.parent().is_some_and(allowed)
                || !files::name(label)
                || occupied.contains(&label.to_lowercase())
            {
                continue;
            }
            let Some(at) = stamp.as_i64().filter(|t| *t > 0) else {
                continue;
            };
            let target = dir.join("Received").join(label);
            if !s.copy_exact(file, &target, MAX, None)? {
                continue;
            }
            let size = fs::metadata(&target).map_err(|_| READ)?.len();
            let hash = files::copied_hash(&target, size)?;
            let key = draft::id().ok_or(WRITE)?;
            occupied.insert(label.to_lowercase());
            rows.push(
                json!({"id":key,"wire":key,"name":label,"hash":hash,"size":size,"at":at,
                "inbound":true,"state":"Received","target":label}),
            );
        }
    }
    if !rows.is_empty() {
        rows.sort_by_key(|r| std::cmp::Reverse(r["at"].as_i64()));
        sealed(&dir.join("index.bin"), &Value::Array(rows))?;
        files::Hub::load(base)?;
    }
    Ok(())
}
