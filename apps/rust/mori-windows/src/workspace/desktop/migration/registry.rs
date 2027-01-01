use super::super::devices::{Book, Device};
use super::*;
use serde::Deserialize;
use std::collections::HashSet;
use zeroize::Zeroize;

const BAD: &str = "旧版设备清单不完整或记录冲突，未切换工作区。";

#[derive(Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Registry {
    selected: String,
    phones: Vec<Phone>,
    #[serde(default)]
    local_only: bool,
    #[serde(default)]
    archived: Option<Vec<Removed>>,
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Phone {
    id: String,
    name: String,
    token: String,
    #[serde(default)]
    legacy: bool,
    phone_identity: Option<String>,
}
impl Drop for Phone {
    fn drop(&mut self) {
        self.token.zeroize()
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Removed {
    id: String,
    phone_identity: String,
}

pub(super) struct Scope {
    pub from: PathBuf,
    pub to: PathBuf,
    pub token: Option<Zeroizing<String>>,
}
pub(super) struct Plan {
    pub book: Book,
    pub scopes: Vec<Scope>,
}
fn hex(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}
fn map_id(raw: &str) -> Result<String> {
    if raw == "legacy" {
        return Ok(LEGACY.into());
    }
    if raw.len() != 32
        || raw == LEGACY
        || !raw
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err(BAD);
    }
    Ok(raw.into())
}
fn source(id: &str) -> PathBuf {
    if id == "legacy" {
        PathBuf::new()
    } else {
        PathBuf::from("devices").join(id)
    }
}
fn has_data(root: &Path) -> Result<bool> {
    for key in [
        "todo/state.bin",
        "clipboard-history.bin",
        "clipboard-pins.bin",
        "file-inbox",
        "file-outbox",
        "received-times.json",
    ] {
        if plain(&root.join(key))? {
            return Ok(true);
        }
    }
    Ok(false)
}
pub(super) fn plan(snapshot: &mut Snapshot) -> Result<Plan> {
    let mut book = Book::imported();
    let devices = snapshot.unseal(Path::new("devices.bin"), 1 << 20)?;
    let original = snapshot.unseal(Path::new("pairing.bin"), 65536)?;
    let token = original
        .as_deref()
        .map(|bytes| {
            std::str::from_utf8(bytes)
                .ok()
                .filter(|s| hex(s))
                .ok_or(BAD)
        })
        .transpose()?;
    let mut reg = if let Some(data) = devices {
        let r: Registry = serde_json::from_slice(&data).map_err(|_| BAD)?;
        if r.phones.len() > 9 || !r.phones.iter().any(|d| d.id == r.selected) {
            return Err(BAD);
        }
        r
    } else if let Some(token) = token {
        Registry {
            selected: "legacy".into(),
            phones: vec![Phone {
                id: "legacy".into(),
                legacy: true,
                name: "旧版手机".into(),
                token: token.into(),
                phone_identity: None,
            }],
            local_only: plain(&snapshot.root.join("local"))?,
            archived: None,
        }
    } else {
        Registry::default()
    };
    let mut ids = HashSet::new();
    let mut names = HashSet::from(["本机".to_owned()]);
    let mut identities = HashSet::new();
    let mut tokens = HashSet::new();
    let mut scopes = Vec::new();
    let mut add = |phone: &Phone, archived: bool| -> Result<()> {
        let id = map_id(&phone.id)?;
        if !ids.insert(id.clone())
            || phone
                .phone_identity
                .as_ref()
                .is_some_and(|v| !hex(v) || !identities.insert(v.to_ascii_lowercase()))
        {
            return Err(BAD);
        }
        let from = source(&phone.id);
        let unused = phone.name.trim().is_empty()
            && phone.legacy
            && (reg.local_only || reg.selected != phone.id);
        if unused && !archived && !has_data(&snapshot.root.join(&from))? {
            return Ok(());
        }
        let archived = archived || unused;
        let key = if archived {
            None
        } else {
            if !hex(&phone.token)
                || !tokens.insert(store::digest(phone.token.as_bytes()).map_err(|_| BAD)?)
            {
                return Err(BAD);
            }
            if phone.id == "legacy" && token.is_some_and(|k| k != phone.token) {
                return Err(BAD);
            }
            Some(Zeroizing::new(phone.token.clone()))
        };
        if !reg.local_only && phone.id == reg.selected && !archived {
            book.current = id.clone()
        }
        let base = phone.name.trim();
        if base.chars().any(char::is_control) || base.encode_utf16().count() > 40 {
            return Err(BAD);
        }
        let base = if !base.is_empty() {
            base
        } else if archived {
            "已移除的手机"
        } else {
            "旧版手机"
        };
        let mut name = base.to_owned();
        let mut suffix = 2;
        while !names.insert(name.to_lowercase()) {
            let mut prefix = base.to_owned();
            while prefix.encode_utf16().count() > 32 {
                prefix.pop();
            }
            name = format!("{prefix} ({suffix})");
            suffix += 1;
        }
        scopes.push(Scope {
            from,
            to: PathBuf::from("phones").join(&id),
            token: key,
        });
        book.devices.push(Device {
            id,
            name,
            archived,
            phone_identity: phone.phone_identity.clone(),
        });
        Ok(())
    };
    for phone in &reg.phones {
        add(phone, false)?;
    }
    for item in reg.archived.take().unwrap_or_default() {
        add(
            &Phone {
                id: item.id,
                name: String::new(),
                legacy: false,
                token: String::new(),
                phone_identity: Some(item.phone_identity),
            },
            true,
        )?;
    }
    drop(add);
    // A removed phone may have no stable identity, but its local history
    // still belongs to that phone. Never infer a credential for such a folder.
    if let Some(list) = snapshot.entries(Path::new("devices"))? {
        for path in list {
            let key = path.file_name().and_then(|v| v.to_str()).ok_or(BAD)?;
            let id = map_id(key)?;
            if key == "legacy" || !snapshot.root.join(&path).is_dir() {
                return Err(BAD);
            }
            if ids.insert(id.clone()) {
                scopes.push(Scope {
                    from: path,
                    to: PathBuf::from("phones").join(&id),
                    token: None,
                });
                book.devices.push(Device {
                    name: format!("已移除的手机 {}", &id[..8]),
                    id,
                    archived: true,
                    phone_identity: None,
                });
            }
        }
    }
    let local = plain(&snapshot.root.join("local"))?;
    let legacy_data = has_data(&snapshot.root)?;
    if !ids.contains(LEGACY) && legacy_data && (local || !reg.phones.is_empty()) {
        scopes.push(Scope {
            from: PathBuf::new(),
            to: PathBuf::from("phones").join(LEGACY),
            token: None,
        });
        book.devices.push(Device {
            id: LEGACY.into(),
            name: "已移除的旧版手机".into(),
            archived: true,
            phone_identity: None,
        });
    }
    if book.count() > 8 || !book.active(&book.current) {
        return Err(BAD);
    }
    let use_root = !local && reg.phones.is_empty() && legacy_data;
    scopes.push(Scope {
        from: if use_root {
            PathBuf::new()
        } else {
            "local".into()
        },
        to: PathBuf::new(),
        token: None,
    });
    Ok(Plan { book, scopes })
}
