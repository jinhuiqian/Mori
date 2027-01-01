//! Desktop-led task exchange. The phone names the last complete desktop
//! snapshot it accepted. Clock order alone is not evidence that a deletion
//! observed a newer edit, especially with two phones sharing actor zero.
use super::*;

#[cfg(test)]
mod tests;

const LIMIT_CLOCK: u64 = 9_000_000_000_000_000;
const TEXT: [&str; 3] = ["title", "body", "content"];

fn stamp(field: &Value) -> u64 {
    field["clock"].as_u64().unwrap_or(0)
}

fn revision(row: &Value) -> u64 {
    fields(row)
        .map(|(_, _, v)| stamp(v))
        .max()
        .unwrap_or(0)
        .max(row["desktopEdit"].as_u64().unwrap_or(0))
}

fn text_keys(row: &Value) -> &'static [&'static str] {
    match row["kind"].as_str() {
        Some("item") => &TEXT,
        Some("routineDay") => &["note", "noteChange"],
        Some("routineRule") => &["definition"],
        Some("mark") => &["title"],
        _ => &[],
    }
}

// PC edits always advance a register beyond the last desktop receipt.
// A phone may edit again before receiving that receipt. Only the same
// pairing can build on that unacknowledged edit without a conflict.
fn unseen(row: &Value, base: u64, owner: &str, text_only: bool) -> bool {
    let (stamp_key, owner_key, latest) = if text_only {
        (
            "desktopText",
            "textBy",
            text_keys(row)
                .iter()
                .map(|key| stamp(&row["fields"][*key]))
                .max()
                .unwrap_or_default(),
        )
    } else {
        ("desktopEdit", "editBy", revision(row))
    };
    let accepted = row[stamp_key].as_u64().unwrap_or_default();
    latest.max(accepted) > base && (latest > accepted || row[owner_key] != owner)
}

fn edited(reg: &Value, since: u64) -> bool {
    reg["actor"] == 0 && stamp(reg) > since
}

fn text(row: &Value) -> Result<String> {
    match row["kind"].as_str() {
        Some("item") => Ok(item(row)?.text),
        Some("mark") => Ok(field(row, "title").as_str().unwrap_or("").to_owned()),
        Some("routineDay") => Ok(field(row, "note").as_str().unwrap_or("").to_owned()),
        Some("routineRule") => Ok(field(row, "definition")["content"]
            .as_str()
            .unwrap_or("")
            .to_owned()),
        _ => Ok(String::new()),
    }
}

fn copy_of(row: &Value, peer: &str, body: &str, time: u64, tick: u64) -> Result<Value> {
    let original = row["id"].as_str().ok_or(INVALID)?;
    let fingerprint =
        digest(format!("{}|{}|{}|{}", peer, original, revision(row), body).as_bytes())?;
    let (title, body) = content(body)?;
    let reg = |v: Value| json!({"value":v, "actor":1, "clock":tick});
    let day = draft::clock("").ok_or(INVALID)?.0.iso();
    Ok(json!({
        "id":format!("copy_{}", &fingerprint[..32]),
        "kind":"item", "deleted":false, "conflictOf":original,
        "fields":{
            "title":reg(json!(title)), "body":reg(json!("")), "content":reg(json!(body)),
            "type":reg(json!("task")), "created":reg(json!(time)), "done":reg(json!(false)),
            "schedule":reg(json!({"day":day, "minute":-1, "repeat":"once", "zone":zone()?}))
        },
        "details":{"labels":reg(json!(["冲突副本"]))}
    }))
}

// Never expose another peer's progress or Windows-only recovery links.
pub(super) fn for_phone(state: &Value) -> Value {
    let mut snapshot = state.clone();
    if let Some(o) = snapshot.as_object_mut() {
        o.remove("phoneEdits");
    }
    for row in snapshot["rows"].as_array_mut().into_iter().flatten() {
        if let Some(o) = row.as_object_mut() {
            o.remove("desktopEdit");
            o.remove("desktopText");
            o.remove("editBy");
            o.remove("textBy");
            o.remove("conflictOf");
        }
    }
    snapshot
}

pub(super) fn reconcile(local: &Value, mut remote: Value, peer: &str) -> Result<Value> {
    let clock = local["clock"].as_u64().ok_or(INVALID)?;
    let from = remote["clock"].as_u64().ok_or(INVALID)?;
    let base = remote["base"].as_i64().ok_or(INVALID)?;
    if base < -1 || base > clock as i64 || base > from as i64 {
        return Err(INVALID);
    }
    let baseline = base.max(0) as u64;
    remote["version"] = json!(1);
    remote["labelCatalog"] = json!([]);
    validate(&remote)?;

    let owner = &digest(peer.as_bytes())?[..32];
    let observed = local["phoneEdits"][peer].as_u64().unwrap_or(0);
    let since = baseline.max(observed);
    let index: HashMap<&str, &Value> = local["rows"]
        .as_array()
        .ok_or(INVALID)?
        .iter()
        .map(|row| (row["id"].as_str().unwrap(), row))
        .collect();
    let incoming = remote["rows"].as_array_mut().ok_or(INVALID)?;
    for row in incoming.iter_mut() {
        row.as_object_mut().ok_or(INVALID)?.retain(|k, _| {
            matches!(
                k.as_str(),
                "id" | "kind" | "deleted" | "fields" | "details" | "removedAt"
            )
        });
        let id = row["id"].as_str().ok_or(INVALID)?;
        if let Some(&old) = index.get(id) {
            if old["kind"] != row["kind"] {
                return Err(INVALID);
            }
            // An attachment id names one immutable file. Never point an
            // existing on-disk blob at different bytes, even for a stale peer.
            if row["kind"] == "attachment"
                && row["deleted"] == false
                && old["deleted"] == false
                && (["parent", "size"]
                    .iter()
                    .any(|k| field(old, k) != field(row, k))
                    || !field(old, "sha")
                        .as_str()
                        .ok_or(INVALID)?
                        .eq_ignore_ascii_case(field(row, "sha").as_str().ok_or(INVALID)?))
            {
                return Err(INVALID);
            }
        }
        if row["removedAt"].as_u64().unwrap_or_default() > from {
            return Err(INVALID);
        }
    }

    // Each task has at most two descendant levels (routine, day, file).
    // Propagate changes in either direction without rescanning for each id.
    let mut protect = HashSet::new();
    let mut recover = HashSet::new();
    let mut deleting = HashSet::new();
    for (&id, &row) in &index {
        if row["deleted"] == false && unseen(row, baseline, owner, false) {
            protect.insert(id.to_owned());
        }
    }
    for row in incoming.iter() {
        let id = row["id"].as_str().ok_or(INVALID)?;
        if row["deleted"] == true {
            deleting.insert(id.to_owned());
            if row["removedAt"].as_u64().unwrap_or(0) <= since {
                protect.insert(id.to_owned());
            }
        } else if fields(row).any(|(_, _, reg)| edited(reg, since)) {
            recover.insert(id.to_owned());
        }
    }
    for _ in 0..2 {
        for (&id, &row) in &index {
            if let Some(parent) = field(row, "parent")
                .as_str()
                .filter(|_| protect.contains(id))
            {
                protect.insert(parent.to_owned());
            }
        }
        for row in incoming.iter() {
            let id = row["id"].as_str().ok_or(INVALID)?;
            if let Some(parent) = field(row, "parent")
                .as_str()
                .filter(|_| recover.contains(id))
            {
                recover.insert(parent.to_owned());
            }
        }
    }
    protect.retain(|id| deleting.contains(id));
    let mut revive: HashSet<_> = incoming
        .iter()
        .filter(|r| {
            r["deleted"] == false && matches!(r["kind"].as_str(), Some("item" | "routine" | "mark"))
        })
        .filter_map(|r| r["id"].as_str())
        .filter(|id| recover.contains(*id) && index.get(*id).is_some_and(|r| r["deleted"] == true))
        .map(str::to_owned)
        .collect();
    for _ in 0..2 {
        for (&id, &row) in &index {
            if field(row, "parent")
                .as_str()
                .is_some_and(|p| protect.contains(p))
            {
                protect.insert(id.to_owned());
            }
        }
        for row in incoming.iter() {
            if row["deleted"] == false
                && field(row, "parent")
                    .as_str()
                    .is_some_and(|p| revive.contains(p))
            {
                revive.insert(row["id"].as_str().ok_or(INVALID)?.to_owned());
            }
        }
    }
    let tick = clock
        .max(from)
        .checked_add(1)
        .filter(|t| *t <= LIMIT_CLOCK)
        .ok_or(INVALID)?;
    let mut copies = Vec::new();
    let mut prepared = Vec::with_capacity(incoming.len());
    for mut row in std::mem::take(incoming) {
        let id = row["id"].as_str().ok_or(INVALID)?.to_owned();
        row.as_object_mut().unwrap().remove("removedAt");
        let Some(&old) = index.get(id.as_str()) else {
            prepared.push(row);
            continue;
        };
        if row["deleted"] == true {
            if protect.contains(&id) {
                continue;
            }
        } else if old["deleted"] == true {
            if !revive.contains(&id) {
                continue;
            }
        } else {
            let keys = text_keys(&row);
            let changed = keys.iter().any(|key| edited(&row["fields"][*key], since));
            let mut accept_text = changed;
            if changed && unseen(old, baseline, owner, true) {
                let body = text(&row)?;
                let different = body != text(old)?;
                if different && !body.trim().is_empty() {
                    let copy = copy_of(&row, peer, &body, planner::now() as u64, tick)?;
                    if !index.contains_key(copy["id"].as_str().unwrap()) {
                        copies.push(copy);
                    }
                }
                accept_text = row["kind"] == "routineRule" && !different;
            }
            // Only new mobile edits can overwrite existing fields. Returning
            // an unchanged register is not a new edit, even on another phone.
            for group in ["fields", "details"] {
                if let Some(fields) = row.get_mut(group).and_then(Value::as_object_mut) {
                    fields.retain(|k, reg| {
                        edited(reg, since) && (accept_text || !keys.contains(&k.as_str()))
                    });
                }
            }
            if fields(&row).next().is_none() {
                continue;
            }
        }
        prepared.push(row);
    }
    let mut source = std::borrow::Cow::Borrowed(local);
    if !revive.is_empty() {
        source.to_mut()["rows"]
            .as_array_mut()
            .ok_or(INVALID)?
            .retain(|r| !revive.contains(r["id"].as_str().unwrap_or("")));
    }
    let has_copies = !copies.is_empty();
    prepared.extend(copies);
    *incoming = prepared;
    if has_copies {
        remote["clock"] = json!(tick);
    }
    // The full wire snapshot was validated before selecting its deltas.
    let mut next = merge_fields(&source, remote)?;
    let mut changed = false;
    for row in next["rows"].as_array_mut().ok_or(INVALID)? {
        let prev = index.get(row["id"].as_str().ok_or(INVALID)?);
        if prev.is_some_and(|old| **old == *row) {
            continue;
        }
        changed = true;
        if row["deleted"] == false {
            let own = prev
                .is_none_or(|old| old["deleted"] == true || !unseen(old, baseline, owner, false));
            row["desktopEdit"] = json!(tick);
            if own {
                row["editBy"] = json!(owner);
            } else {
                row.as_object_mut().ok_or(INVALID)?.remove("editBy");
            }
            if !text_keys(row).is_empty()
                && match prev {
                    Some(old) if old["deleted"] == false => text(old)? != text(row)?,
                    _ => true,
                }
            {
                row["desktopText"] = json!(tick);
                row["textBy"] = json!(owner);
            }
        }
    }
    if changed {
        next["clock"] = json!(tick.max(next["clock"].as_u64().ok_or(INVALID)?));
    }
    if from > since {
        if next.get("phoneEdits").is_none() {
            next["phoneEdits"] = json!({});
        }
        let cursors = next["phoneEdits"].as_object_mut().ok_or(INVALID)?;
        if !cursors.contains_key(peer) && cursors.len() >= 64 {
            let key = cursors.keys().next().ok_or(INVALID)?.clone();
            cursors.remove(&key);
        }
        cursors.insert(peer.to_owned(), json!(from));
    }
    Ok(next)
}
