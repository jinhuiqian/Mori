//! Worker-side taskbar adapters. Re-read the authoritative record immediately
//! before acting. UI labels and drag destinations never authorize a file path.
use super::super::files;
use super::*;
use crate::data::text;
use std::sync::atomic::AtomicBool;
pub(crate) mod batch;
pub(crate) mod recent;
mod shelf;
pub(in super::super) use shelf::{linked_paths, retain_sent_file};
const STALE: &str = "内容已变化，请重新选择。";
#[derive(Clone)]
pub(crate) struct Call {
    pub device: String,
    pub session: u64,
    pub active: Arc<AtomicBool>,
    pub task: bool,
    pub serial: u64,
    pub revision: i64,
    pub limit: usize,
    pub method: String,
    pub args: Value,
    pub stamp: String,
    pub imported: Vec<PathBuf>,
    pub(crate) drop_data: Option<Arc<DropData>>,
    pub phone: String,
    pub connection: u64,
    pub(crate) target: Option<link::Target>,
    pub(crate) catalog: recent::Catalog,
    pub(crate) saved: Option<Arc<recent::Saved>>,
    pub(crate) prior_catalog: Option<recent::Catalog>,
    pub(crate) places: Option<recent::Places>,
    pub(crate) running: Option<Arc<AtomicBool>>,
    pub(crate) prepared: Option<Result<Arc<batch::Output>>>,
}
pub(crate) enum DropData {
    Files(Vec<PathBuf>, bool),
    Text(String),
    Png(Arc<Vec<u8>>),
    Dib(Vec<u8>),
}
pub(crate) enum Effect {
    OpenTask(String, String),
    OpenPending,
    Copy(Vec<PathBuf>),
    Drag(Vec<PathBuf>, bool),
    Choose(PathBuf),
    PickFolder(Vec<PathBuf>, Option<PathBuf>),
    Attachment(recent::Attachment),
    Open(PathBuf, bool),
    Queue(Vec<PathBuf>, u64),
    Picture(Vec<u8>, Option<crate::todo::picture::Pixels>),
    TodoPreview(crate::todo::picture::Pixels),
    Text(String),
    None,
}
pub(crate) struct Answer {
    pub arrival: Option<recent::Catalog>,
    pub session: u64,
    pub serial: u64,
    pub device: String,
    pub task: bool,
    pub result: Result<Value>,
    pub projection: Option<(Vec<Item>, Plan)>,
    pub displayed_revision: Option<u64>,
    pub frame: Option<Value>,
    pub images: std::collections::HashMap<String, PathBuf>,
    pub effect: Effect,
    pub stamp: String,
    pub revision: i64,
}
impl Call {
    pub fn new(device: String, session: u64, active: Arc<AtomicBool>, task: bool) -> Self {
        Self {
            device,
            session,
            active,
            task,
            serial: 0,
            revision: 0,
            limit: if task { 60 } else { 30 },
            method: String::new(),
            args: Value::Null,
            stamp: String::new(),
            imported: vec![],
            drop_data: None,
            phone: String::new(),
            connection: 0,
            target: None,
            catalog: Default::default(),
            prior_catalog: None,
            saved: None,
            places: None,
            running: None,
            prepared: None,
        }
    }
    // A board can outlive a reconnect to the same named device. Keep the
    // UI session and the live connection distinct, even in the local profile.
    fn recipient(&self, args: &Value) -> bool {
        !self.phone.is_empty()
            && self.connection != 0
            && text(args, "phoneId") == self.connection.to_string()
            && args["phoneGeneration"] == self.session
    }
    pub(super) fn live(&self) -> bool {
        self.active.load(Ordering::Acquire)
            && self
                .running
                .as_ref()
                .is_none_or(|r| r.load(Ordering::Acquire))
    }
    fn answer(&self) -> Answer {
        Answer {
            arrival: self.prior_catalog.as_ref().map(|_| self.catalog.clone()),
            session: self.session,
            serial: self.serial,
            device: self.device.clone(),
            task: self.task,
            result: Err(STALE),
            projection: None,
            displayed_revision: None,
            frame: None,
            images: Default::default(),
            effect: Effect::None,
            stamp: self.stamp.clone(),
            revision: self.revision,
        }
    }
    pub fn run(self, profile: &mut Profile) -> Answer {
        let mut out = self.answer();
        if self.device == profile.book.current && self.live() && self.method != "pickerPlaces" {
            out.result = if self.task {
                self.tasks(profile, &mut out)
            } else {
                self.shelf(profile, &mut out)
            };
        }
        out
    }
    fn tasks(&self, p: &mut Profile, out: &mut Answer) -> Result<Value> {
        let day = draft::clock("").ok_or(INVALID)?.0;
        let ctx = json!({"deviceId":self.device,"generation":self.session});
        let mut clock = p.state["clock"].as_u64().ok_or(INVALID)?;
        let a = &self.args;
        let stamp = |n| format!("{}-{n}", day.iso());
        if self.method != "bootstrap" && self.method != "refresh" {
            if a["context"] != ctx || a["revision"] != self.revision || self.stamp != stamp(clock) {
                return Err(STALE);
            }
            let (mut items, plan) = Profile::project(&p.state)?;
            items.extend(plan.project(day));
            let mut visible = Vec::new();
            if self.method == "picture" || matches!(text(a, "action"), "open" | "toggle") {
                let mut query = super::super::pending::Pending {
                    group: 5,
                    ..Default::default()
                };
                query.project(&mut items, &plan, day, &mut visible, self.limit)?;
            }
            let find = |id: &str| {
                let date = text(a, "day");
                visible
                    .iter()
                    .map(|&i| &items[i])
                    .find(|r| r.id == id && r.day.iso() == date && !r.done)
                    .ok_or(STALE)
            };
            if self.method == "picture" {
                let key = text(a, "key");
                let item = visible
                    .iter()
                    .map(|&i| &items[i])
                    .find(|r| row_key(r) == key)
                    .ok_or(STALE)?;
                let file = attachments(&plan, item)
                    .into_iter()
                    .find(|f| f.id == text(a, "image") && f.sha == text(a, "sha"))
                    .ok_or(STALE)?;
                let photo = Photo {
                    id: file.id.clone(),
                    size: file.size as usize,
                    sha: file.sha.clone(),
                };
                let pixels = photo.panel(&p.root, a["full"] == true)?;
                if !self.live() {
                    return Err(STALE);
                }
                out.effect = Effect::TodoPreview(pixels);
                return Ok(json!(true));
            }
            if self.method != "action" {
                return Err(STALE);
            }
            let id = text(a, "id");
            let cmd = match text(a, "action") {
                "all" => {
                    out.effect = Effect::OpenPending;
                    return Ok(json!(true));
                }
                "open" => {
                    let when = if id.is_empty() {
                        day.iso()
                    } else {
                        find(id)?.day.iso()
                    };
                    out.effect = Effect::OpenTask(id.into(), when);
                    return Ok(json!(true));
                }
                "create" => {
                    let title = text(a, "content");
                    if title.trim().is_empty() || title.len() > 32768 {
                        return Err(INVALID);
                    }
                    let labels = a["labels"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .take(32)
                        .map(str::to_owned)
                        .collect();
                    let minute = a["minute"]
                        .as_i64()
                        .filter(|m| (-1..1440).contains(m))
                        .ok_or(INVALID)?;
                    Some(Command::Add(
                        Draft {
                            title: title.into(),
                            labels,
                            person: text(a, "relatedPerson").into(),
                            day: text(a, "day").into(),
                            minute: minute as i32,
                            ..Default::default()
                        },
                        None,
                    ))
                }
                "toggle" => {
                    let item = find(id)?;
                    if a["done"] != true
                        || text(a, "day") != item.day.iso()
                        || text(a, "scheduleKey") != item.version
                    {
                        return Err(STALE);
                    }
                    Some(if item.repeated || item.routine {
                        let target = planner::Target {
                            id: id.into(),
                            day: item.day,
                            version: item.version.clone(),
                        };
                        let key = text(a, "item");
                        Command::Plan(if !key.is_empty() {
                            let rule = plan.rule(id, item.day).ok_or(STALE)?;
                            if !rule.checks.iter().any(|(k, _)| k == key)
                                || plan.checked(&target, key)
                            {
                                return Err(STALE);
                            }
                            Change::Check(target, key.into(), true)
                        } else {
                            let due = if item.repeated {
                                super::super::alarms::timestamp(item).ok_or(STALE)?
                            } else {
                                0
                            };
                            Change::Resolve(target, "complete", due, planner::now(), None)
                        })
                    } else {
                        Command::Toggle(id.into(), true)
                    })
                }
                "more" | "refresh" => None,
                _ => return Err(STALE),
            };
            if let Some(cmd) = cmd {
                if !self.active.load(Ordering::Acquire) {
                    return Err(STALE);
                }
                p.apply(cmd)?;
                clock = p.state["clock"].as_u64().ok_or(INVALID)?;
                out.projection = Some(Profile::project(&p.state)?)
            }
        }
        out.revision += 1;
        out.stamp = stamp(clock);
        let (mut items, plan) = Profile::project(&p.state)?;
        items.extend(plan.project(day));
        let done = items
            .iter()
            .filter(|v| v.day == day && plan.finished(v))
            .count();
        let mut page = super::super::pending::Pending {
            group: 5,
            ..Default::default()
        };
        let mut visible = Vec::new();
        page.project(&mut items, &plan, day, &mut visible, self.limit)?;
        // Read structured metadata from the same snapshot. Splitting display
        // text on spaces loses compound names and tags.
        let mut originals: std::collections::HashMap<&str, &Value> = visible
            .iter()
            .map(|&i| (items[i].id.as_str(), &Value::Null))
            .collect();
        for row in p.state["rows"].as_array().into_iter().flatten() {
            if let Some(slot) = originals.get_mut(text(row, "id")) {
                *slot = row;
            }
        }
        let mut rows = Vec::with_capacity(visible.len());
        for it in visible.iter().map(|&i| &items[i]) {
            let when = it.day.iso();
            let rule = plan.rule(&it.id, it.day);
            let target = planner::Target {
                id: it.id.clone(),
                day: it.day,
                version: it.version.clone(),
            };
            let checks = rule.map(|r| r.checks.as_slice()).unwrap_or(&[]);
            let original = originals[it.id.as_str()];
            let labels = original["details"]["labels"]["value"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>();
            let person = original["details"]["relatedPerson"]["value"]
                .as_str()
                .unwrap_or("");
            let images = attachments(&plan, it)
                .into_iter()
                .take(32)
                .map(|f| json!({"id":f.id,"sha":f.sha,"addedAt":f.created}))
                .collect::<Vec<_>>();
            let repeat = if it.routine {
                "routine"
            } else {
                field(original, "schedule")["repeat"]
                    .as_str()
                    .unwrap_or("once")
            };
            let row = json!({"id":it.id,"key":row_key(it),"day":when,"minute":it.minute,"text":it.text,
                "canToggle":checks.is_empty(),"rowRevision":it.revision,"scheduleKey":it.version,"ruleKey":it.version,"kind":if it.routine{"routine"}else{"item"},
                "checksTotal":checks.len(),"checksDone":checks.iter().filter(|(key,_)|plan.checked(&target,key)).count(),
                "images":images,"labels":labels,"relatedPerson":person,"repeat":repeat,
                "group":if it.day==day{"today"}else{"overdue"}});
            // A checklist takes one row on the island. Open its parent for
            // individual checks in the daily workspace.
            rows.push(row);
        }
        let state = json!({"revision":out.revision,"visible":true,"island":true,"context":ctx,"data":{"paired":true,"day":day.iso(),
            "total":page.today+page.overdue,"dueToday":page.today,"overdue":page.overdue,"doneToday":done,"more":page.more&&self.limit<500,"entries":rows}});
        if self.method == "bootstrap" {
            Ok(state)
        } else {
            out.frame = Some(state);
            Ok(json!(true))
        }
    }
}
#[test]
fn island_completes_only_the_displayed_weekly_occurrence() {
    let root = std::env::temp_dir().join(format!("mori-weekly-{}", draft::id().unwrap()));
    {
        let mut p = Profile::open(root.clone()).unwrap().0;
        let day = draft::clock("").unwrap().0;
        let anchor = day.add(-7);
        let Reply::Saved(row) = p
            .apply(Command::Add(
                Draft {
                    title: "周报".into(),
                    day: anchor.iso(),
                    minute: 600,
                    ..Default::default()
                },
                None,
            ))
            .unwrap()
        else {
            panic!()
        };
        p.apply(Command::Plan(Change::Time(
            planner::Target {
                id: row.id.clone(),
                day: anchor,
                version: row.version,
            },
            600,
            planner::Repeat::Weekly,
        )))
        .unwrap();
        let mut cmd = Call::new(
            p.book.current.clone(),
            237,
            Arc::new(AtomicBool::new(true)),
            true,
        );
        cmd.method = "bootstrap".into();
        let initial = cmd.clone().run(&mut p);
        let body = initial.result.unwrap();
        let today = &body["data"]["entries"][0];
        assert_eq!(today["day"], day.iso());
        cmd.method = "action".into();
        cmd.revision = initial.revision;
        cmd.stamp = initial.stamp;
        cmd.args = json!({"context":body["context"],"revision":cmd.revision,"action":"toggle","id":row.id,
            "day":day.iso(),"scheduleKey":today["scheduleKey"],"done":true});
        let frame = cmd.clone().run(&mut p).frame.unwrap();
        assert_eq!(frame["data"]["dueToday"], 0);
        assert_eq!(frame["data"]["overdue"], 1);
        assert!(cmd.run(&mut p).result.is_err());
        let (_, plan) = Profile::project(&p.state).unwrap();
        assert!(plan.project(day)[0].done);
        assert!(!plan.project(day.add(7))[0].done);
        let old = plan.project(anchor).remove(0);
        let wrong = planner::Target {
            id: old.id.clone(),
            day: anchor.add(1),
            version: old.version,
        };
        let snapshot = p.state.clone();
        assert!(p
            .apply(Command::Plan(Change::Resolve(
                wrong,
                "complete",
                1,
                planner::now(),
                None
            )))
            .is_err());
        assert_eq!(snapshot, p.state);
    }
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn island_distinguishes_repeated_days_and_opens_the_right_phone_picture() {
    use base64::Engine;
    let base = std::env::temp_dir().join(format!("mori-island-days-{}", draft::id().unwrap()));
    let mut profile = Profile::open(base.clone()).unwrap().0;
    let day = draft::clock("").unwrap().0;
    let old = day.add(-2);
    let rule = planner::Rule::new(old, "交接班".into(), -1).unwrap();
    let id = rule.id.clone();
    profile
        .apply(Command::Plan(Change::Rule(Plan::default().edit_rule(rule))))
        .unwrap();
    let plan = Plan::read(&profile.state).unwrap();
    let target = plan.rule(&id, old).unwrap().target(old);
    let jpeg = base.join("直达照片.jpg");
    fs::write(
        &jpeg,
        base64::engine::general_purpose::STANDARD
            .decode(link::gallery::SAMPLE)
            .unwrap(),
    )
    .unwrap();
    profile
        .apply(Command::Plan(Change::DayFiles(target, vec![jpeg.clone()])))
        .unwrap();
    let mut request = Call::new(
        profile.book.current.clone(),
        217,
        Arc::new(AtomicBool::new(true)),
        true,
    );
    request.method = "bootstrap".into();
    let first = request.clone().run(&mut profile);
    let body = first.result.unwrap();
    assert_eq!(body["data"]["dueToday"], 1);
    assert_eq!(body["data"]["overdue"], 2);
    let rows = &body["data"]["entries"];
    assert_eq!(rows[0]["day"], day.iso());
    assert_eq!(rows[2]["day"], old.iso());
    assert_ne!(rows[0]["key"], rows[2]["key"]);
    assert_eq!(rows[0]["images"], json!([]));
    assert_eq!(rows[2]["images"].as_array().unwrap().len(), 1);
    request.revision = first.revision;
    request.stamp = first.stamp;
    request.method = "picture".into();
    let file = &rows[2]["images"][0];
    request.args = json!({"context":body["context"],"revision":first.revision,"key":rows[0]["key"],"image":file["id"],"sha":file["sha"]});
    assert!(request.clone().run(&mut profile).result.is_err());
    request.args["key"] = rows[2]["key"].clone();
    let photo = request.clone().run(&mut profile);
    assert!(file["addedAt"].as_u64().is_some_and(|t| t > 0));
    assert!(
        matches!(photo.effect,Effect::TodoPreview(ref image) if image.0>0&&image.0.max(image.1)<=192)
    );
    request.method = "action".into();
    request.args = json!({"context":body["context"],"revision":first.revision,"action":"toggle","id":id,"day":old.iso(),"scheduleKey":rows[2]["scheduleKey"],"done":true});
    let next = request.clone().run(&mut profile).frame.unwrap();
    assert_eq!(next["data"]["dueToday"], 1);
    assert_eq!(next["data"]["overdue"], 1);
    assert!(jpeg.is_file());
    drop(profile);
    fs::remove_dir_all(base).unwrap()
}
#[test]
fn shelf_target_is_bound_to_the_displayed_connection_and_not_the_local_id() {
    let mut req = Call::new(String::new(), 4, Arc::new(AtomicBool::new(true)), false);
    req.phone = "工作手机".into();
    let seen = json!({"phoneId":"8","phoneGeneration":4});
    assert!(!req.recipient(&seen));
    req.connection = 8;
    assert!(req.recipient(&seen));
    req.connection = 9;
    assert!(!req.recipient(&seen));
    assert!(!req.recipient(&json!({"phoneId":"9","phoneGeneration":3})));
}
#[test]
fn panel_scope_and_snapshot_guard() {
    let base = std::env::temp_dir().join(format!("mori-boards-{}", draft::id().unwrap()));
    let (mut profile, _) = Profile::open(base.clone()).unwrap();
    let mut request = Call {
        serial: 1,
        limit: 30,
        method: "bootstrap".into(),
        ..Call::new(
            profile.book.current.clone(),
            12,
            Arc::new(AtomicBool::new(true)),
            true,
        )
    };
    let frame = request.clone().run(&mut profile);
    request.revision = frame.revision;
    request.stamp = frame.stamp;
    request.method = "action".into();
    let data = frame.result.unwrap();
    request.args = json!({"action":"create","context":data["context"],"revision":request.revision,"content":"检查交付文件","day":data["data"]["day"],"minute":-1});
    let result = request.clone().run(&mut profile);
    assert_eq!(result.result.unwrap(), true);
    let snapshot = result.frame.unwrap();
    assert_eq!(snapshot["data"]["entries"][0]["text"], "检查交付文件");
    assert!(request.clone().run(&mut profile).result.is_err());
    request.stamp = result.stamp;
    request.revision = result.revision;
    let row = &snapshot["data"]["entries"][0];
    request.args = json!({"action":"toggle","context":data["context"],"revision":request.revision,"id":row["id"],"day":row["day"],"scheduleKey":row["scheduleKey"],"done":true});
    let finished = request.clone().run(&mut profile);
    assert_eq!(finished.frame.unwrap()["data"]["doneToday"], 1);
    request.task = false;
    request.method = "bootstrap".into();
    let shelf = request.clone().run(&mut profile);
    request.stamp = shelf.stamp;
    let path = base.join("report.txt");
    fs::write(&path, "keep").unwrap();
    request.imported = vec![path.clone()];
    request.method = "drop".into();
    request.args = json!({"columnId":"files"});
    let added = request.clone().run(&mut profile);
    let snapshot = added.frame.unwrap();
    assert_eq!(snapshot["columns"][0]["items"][0]["name"], "report.txt");
    assert!(!snapshot.to_string().contains("mori-boards-"));
    request.method = "removeItem".into();
    request.args["itemId"] = snapshot["columns"][0]["items"][0]["id"].clone();
    assert!(request.clone().run(&mut profile).result.is_err());
    request.stamp = added.stamp;
    request.method = "chooseStored".into();
    assert!(matches!(request.clone().run(&mut profile).effect,Effect::Choose(v) if v==path));
    let id = request.args["itemId"].clone();
    request.method = "moveItems".into();
    request.args = json!({"columnId":"files","itemIds":[id,id],"targetId":"temp"});
    assert!(request.clone().run(&mut profile).result.is_err());
    request.args["itemIds"] = json!([id]);
    let moved = request.clone().run(&mut profile);
    let columns = &moved.frame.unwrap()["columns"];
    assert_eq!(columns[0]["items"], json!([]));
    assert_eq!(columns[1]["items"][0]["id"], id);
    request.stamp = moved.stamp;
    request.method = "forgetMissing".into();
    request.args = json!({"columnId":"temp","itemId":id});
    // Restoring a file while the panel shows it missing must not even
    // unlink the entry. Only the explicitly absent state may be forgotten.
    let parked = base.join("parked.txt");
    fs::rename(&path, &parked).unwrap();
    let refresh = Call {
        method: "refresh".into(),
        ..request.clone()
    }
    .run(&mut profile);
    assert_eq!(
        refresh.frame.unwrap()["columns"][1]["items"][0]["exists"],
        false
    );
    fs::rename(&parked, &path).unwrap();
    assert!(request.clone().run(&mut profile).result.is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "keep");
    fs::rename(&path, &parked).unwrap();
    let gone = request.clone().run(&mut profile);
    assert_eq!(gone.result.unwrap(), true);
    assert_eq!(gone.frame.unwrap()["columns"][1]["items"], json!([]));
    fs::rename(&parked, &path).unwrap();
    request.stamp = gone.stamp;
    request.method = "drop".into();
    request.args = json!({"columnId":"files"});
    let added = request.clone().run(&mut profile);
    request.stamp = added.stamp;
    request.method = "removeItem".into();
    request.args["itemId"] = added.frame.unwrap()["columns"][0]["items"][0]["id"].clone();
    let removed = request.clone().run(&mut profile);
    assert_eq!(removed.result.unwrap(), true);
    request.stamp = removed.stamp;
    let another = base.join("second.txt");
    fs::write(&another, b"keep").unwrap();
    request.imported.push(another.clone());
    request.method = "drop".into();
    let added = request.clone().run(&mut profile);
    let rows = added.frame.unwrap()["columns"][0]["items"]
        .as_array()
        .unwrap()
        .clone();
    request.stamp = added.stamp;
    request.method = "clearColumn".into();
    request.args = json!({"columnId":"files","itemIds":rows.iter().map(|v|v["id"].clone()).collect::<Vec<_>>()});
    let cleared = request.clone().run(&mut profile);
    assert_eq!(cleared.result.unwrap(), 2);
    assert_eq!(cleared.frame.unwrap()["columns"][0]["items"], json!([]));
    assert_eq!(fs::read(&another).unwrap(), b"keep");
    fs::remove_file(another).unwrap();
    request.active.store(false, Ordering::Release);
    assert!(request.run(&mut profile).result.is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "keep");
    drop(profile);
    for v in [
        "workspace.lock",
        "todo/state.bin",
        "drop-shelf.json",
        "report.txt",
    ] {
        fs::remove_file(base.join(v)).unwrap()
    }
    fs::remove_dir(base.join("todo")).unwrap();
    super::upgrade_fixture::remove_checkpoint(&base, None);
    fs::remove_dir(base).unwrap();
}
fn row_key(it: &Item) -> String {
    format!("{}:{}", it.id, it.day.iso())
}
fn attachments<'a>(plan: &'a Plan, it: &Item) -> Vec<&'a Attachment> {
    let daily = planner::attachment_key(&it.id, it.day);
    let owner = if it.routine { &daily } else { &it.id };
    let mut images: Vec<_> = plan
        .files
        .get(owner)
        .into_iter()
        .flatten()
        .filter(|f| photos::previewable(f))
        .collect();
    images.sort_unstable_by(|a, b| b.created.cmp(&a.created).then_with(|| a.id.cmp(&b.id)));
    images
}
