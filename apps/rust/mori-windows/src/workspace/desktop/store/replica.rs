//! Commit a remote snapshot on the same thread which serializes local edits.
//! Native merge only sees field clocks. The values never leave the profile.
use super::super::{
    library::Library,
    link::{Call, Operation},
};
use super::*;
use std::collections::HashMap;
mod desktop;

pub(super) fn validate(state: &Value) -> Result<()> {
    let clock = state["clock"]
        .as_u64()
        .filter(|c| *c <= 9_000_000_000_000_000)
        .ok_or(INVALID)?;
    if state["rows"].as_array().is_none_or(|r| r.len() > 20000) {
        return Err(INVALID);
    }
    let mut ids = HashSet::new();
    let mut used = 0u64;
    for row in state["rows"].as_array().unwrap() {
        let id = row["id"].as_str().ok_or(INVALID)?;
        let deleted = row["deleted"].as_bool().ok_or(INVALID)?;
        if id.is_empty()
            || id.len() > 100
            || !id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
            || !ids.insert(id)
        {
            return Err(INVALID);
        }
        let kind = row["kind"].as_str().ok_or(INVALID)?;
        if !matches!(
            kind,
            "item"
                | "attachment"
                | "routine"
                | "routineDay"
                | "routineRule"
                | "routineCheck"
                | "order"
                | "occurrence"
                | "mark"
        ) {
            return Err(INVALID);
        }
        for group in ["fields", "details"] {
            if group == "details" && row[group].is_null() {
                continue;
            }
            let values = row[group].as_object().ok_or(INVALID)?;
            if values.len() > if group == "fields" { 12 } else { 2 }
                || deleted && !values.is_empty()
            {
                return Err(INVALID);
            }
            for (name, reg) in values {
                if !matches!(
                    name.as_str(),
                    "title"
                        | "body"
                        | "type"
                        | "content"
                        | "sequence"
                        | "color"
                        | "day"
                        | "parent"
                        | "name"
                        | "sha"
                        | "size"
                        | "created"
                        | "due"
                        | "done"
                        | "schedule"
                        | "note"
                        | "noteChange"
                        | "item"
                        | "definition"
                        | "reminderKey"
                        | "resolution"
                        | "labels"
                        | "relatedPerson"
                ) {
                    return Err(INVALID);
                }
                if matches!(name.as_str(), "labels" | "relatedPerson") != (group == "details") {
                    return Err(INVALID);
                }
                if !reg["clock"].as_u64().is_some_and(|n| n > 0 && n <= clock)
                    || reg["actor"].as_u64().is_none_or(|n| n > 1)
                {
                    return Err(INVALID);
                }
                if let Some(s) = reg["value"].as_str() {
                    if s.contains('\0') || s.encode_utf16().count() > 8448 {
                        return Err(INVALID);
                    }
                }
            }
        }
        if deleted {
            continue;
        }
        if kind == "attachment" {
            let size = field(row, "size")
                .as_u64()
                .filter(|s| *s <= 1 << 30)
                .ok_or(INVALID)?;
            used += size;
            if used > 5u64 << 30 {
                return Err(INVALID);
            }
        }
        if kind == "item" {
            item(row)?;
        }
    }
    Plan::read(state)?;
    Ok(())
}
fn tag(reg: &Value) -> i64 {
    reg["clock"].as_i64().unwrap_or_default() * 2 + reg["actor"].as_i64().unwrap_or_default()
}
fn fields(row: &Value) -> impl Iterator<Item = (&'static str, &String, &Value)> {
    ["fields", "details"].into_iter().flat_map(move |g| {
        row[g]
            .as_object()
            .into_iter()
            .flatten()
            .map(move |(k, v)| (g, k, v))
    })
}
#[cfg(test)]
fn merge(local: &Value, mut incoming: Value) -> Result<Value> {
    incoming["version"] = json!(1);
    incoming["labelCatalog"] = json!([]);
    validate(&incoming)?;
    merge_fields(local, incoming)
}
// Wire rows are validated before reconciliation. Existing rows now
// contain only independently mergeable registers, new rows are complete.
fn merge_fields(local: &Value, incoming: Value) -> Result<Value> {
    let mut next = local.clone();
    let source = incoming["rows"].as_array().ok_or(INVALID)?;
    let target = next["rows"].as_array_mut().ok_or(INVALID)?;
    let lookup: HashMap<String, usize> = target
        .iter()
        .enumerate()
        .map(|(i, r)| (r["id"].as_str().unwrap().into(), i))
        .collect();
    let mut raw = vec![source.len() as i64];
    for row in source {
        let old = lookup
            .get(row["id"].as_str().ok_or(INVALID)?)
            .map(|i| &target[*i]);
        let mut flags = if row["deleted"] == true { 8 } else { 0 };
        if let Some(old) = old {
            flags |= 1;
            if old["kind"] != row["kind"] {
                flags |= 2
            }
            if old["deleted"] == true {
                flags |= 4
            }
        }
        raw.extend([flags, fields(row).count() as i64]);
        for (g, k, v) in fields(row) {
            raw.extend([old.map_or(0, |r| tag(&r[g][k])), tag(v)])
        }
    }
    if mori_sync::todo_merge(&mut raw) != source.len() as i32 {
        return Err(INVALID);
    }
    let mut clock = local["clock"]
        .as_u64()
        .ok_or(INVALID)?
        .max(incoming["clock"].as_u64().ok_or(INVALID)?);
    for (row, &decision) in source.iter().zip(&raw) {
        if decision == mori_sync::TODO_INSERT {
            target.push(row.clone());
            continue;
        }
        let old = &mut target[lookup[row["id"].as_str().ok_or(INVALID)?]];
        if decision == mori_sync::TODO_DELETE {
            *old = json!({"id":old["id"],"kind":old["kind"],"deleted":true,"fields":{}});
            continue;
        }
        for (i, (g, k, v)) in fields(row).enumerate() {
            if decision & (1 << i) != 0 {
                old[g][k] = v.clone()
            } else if tag(&old[g][k]) == tag(v)
                && v["actor"] == 0
                && old[g][k]["value"] != v["value"]
            {
                // Two phones can independently issue the same phone clock.
                // Restamp the already accepted desktop value so both converge.
                if clock >= 9_000_000_000_000_000 {
                    return Err(INVALID);
                }
                clock += 1;
                old[g][k]["clock"] = json!(clock);
                old[g][k]["actor"] = json!(1);
            }
        }
    }
    if target.len() > 20000 {
        return Err(INVALID);
    }
    let labels: Vec<_> = target
        .iter()
        .flat_map(|r| {
            r["details"]["labels"]["value"]
                .as_array()
                .into_iter()
                .flatten()
        })
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    let catalog = next["labelCatalog"].as_array_mut().ok_or(INVALID)?;
    for s in labels {
        if !catalog.iter().any(|v| v == &s) {
            catalog.push(json!(s));
        }
    }
    next["clock"] = json!(clock);
    Ok(next)
}

#[test]
fn equal_mobile_edits_converge_and_empty_phone_never_deletes_a_desktop_task() {
    let dir = std::env::temp_dir().join(format!("mori-sync-tie-{}", draft::id().unwrap()));
    {
        let mut db = Profile::open(dir.clone()).unwrap().0;
        let task = Draft {
            title: "桌面待办".into(),
            day: draft::clock("").unwrap().0.iso(),
            minute: -1,
            ..Default::default()
        };
        db.apply(Command::Add(task, None)).unwrap();
        let empty = json!({"clock":0,"rows":[]});
        assert_eq!(merge(&db.state, empty).unwrap(), db.state);
        let mut first = db.state.clone();
        first["clock"] = json!(123);
        first["rows"][0]["fields"]["content"] =
            json!({"clock":123,"actor":0,"value":"先抵达电脑的修改"});
        let mut second = first.clone();
        second["rows"][0]["fields"]["content"]["value"] = json!("另一台手机的修改");
        let merged = merge(&first, second.clone()).unwrap();
        assert_eq!(
            merged["rows"][0]["fields"]["content"]["value"],
            "先抵达电脑的修改"
        );
        assert_eq!(merged["clock"], 124);
        assert_eq!(merge(&second, merged.clone()).unwrap(), merged);
        assert_eq!(merge(&merged, second).unwrap(), merged);
    }
    fs::remove_dir_all(dir).unwrap();
}
impl Profile {
    pub(super) fn rpc(&mut self, catalog: &mut Library, call: Call) -> Option<Reply> {
        let mut notify = None;
        let active = || call.gate.owns(&self.connection_root);
        let peer = || format!("{}:{}", self.book.current, call.gate.replica_id);
        let answer = (|| -> Result<Value> {
            if !active() {
                return Err(INVALID);
            }
            match call.operation {
                Operation::Pull(true) => catalog.snapshot(&self.root, &peer()),
                Operation::Pull(false) => Ok(desktop::for_phone(&self.state)),
                Operation::Push(true, v) => {
                    if let Some(view) = catalog.merge_history(&self.root, &peer(), v, &active)? {
                        notify = Some(Reply::PeerHistory(view));
                    }
                    Ok(Value::Null)
                }
                Operation::Push(false, v) => {
                    let next = desktop::reconcile(&self.state, v, &peer())?;
                    if next != self.state {
                        let (items, plan) = Self::project(&next)?;
                        let mut bytes = serde_json::to_vec(&next).map_err(|_| WRITE)?;
                        if bytes.len() > LIMIT {
                            return Err(INVALID);
                        }
                        let encrypted = protect(&mut bytes, true).map_err(|_| WRITE)?;
                        if !active() {
                            return Err(INVALID);
                        }
                        atomic(&self.root.join("todo/state.bin"), &encrypted).map_err(|_| WRITE)?;
                        let old = std::mem::replace(&mut self.state, next);
                        let ids: HashSet<_> = plan
                            .files
                            .values()
                            .flatten()
                            .map(|f| f.id.as_str())
                            .collect();
                        for row in old["rows"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(|r| r["kind"] == "attachment" && r["deleted"] == false)
                        {
                            if let Some(id) = row["id"].as_str().filter(|id| !ids.contains(id)) {
                                for path in documents::attachment_paths(&self.root, id) {
                                    if documents::regular(&path) {
                                        let _ = fs::remove_file(path);
                                    }
                                }
                            }
                        }
                        notify = Some(Reply::PeerTasks(items, plan));
                    }
                    Ok(Value::Null)
                }
                Operation::Blob(id, sha, commit, session) => {
                    if !call.gate.accepts_attachment(session) {
                        return Err(INVALID);
                    }
                    let plan = Plan::read(&self.state)?;
                    let f = plan
                        .files
                        .into_values()
                        .flatten()
                        .find(|f| f.id == id && f.sha == sha)
                        .ok_or(INVALID)?;
                    let [path, part] = documents::attachment_paths(&self.root, &id);
                    let have = documents::regular(&path)
                        && fs::metadata(&path).is_ok_and(|m| m.len() == f.size);
                    if let Some(tmp) = commit {
                        if !active()
                            || !call.gate.accepts_attachment(session)
                            || have
                            || tmp != part
                            || !documents::regular(&tmp)
                            || !fs::metadata(&tmp).is_ok_and(|m| m.len() == f.size)
                        {
                            return Err(INVALID);
                        }
                        fs::rename(tmp, &path).map_err(|_| WRITE)?;
                        notify = Some(Reply::PeerBlob(id.clone()));
                    }
                    Ok(json!({"path":path,"have":have,"size":f.size}))
                }
            }
        })();
        let _ = call.return_to.send(answer);
        notify
    }
}
