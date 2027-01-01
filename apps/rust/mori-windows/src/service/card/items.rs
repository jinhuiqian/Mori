use super::*;

#[derive(Default)]
pub(super) struct Todo {
    pub(super) data: Value,
    enabled: bool,
    visible: bool,
    generation: u64,
    group: String,
    memory: String,
    revision: i64,
    summary_revision: Option<i64>,
    summary_day: String,
    count: i64,
    overdue: i64,
    done: i64,
    deadline: Option<Instant>,
    refresh_after_page: bool,
    pub(super) committed: Vec<(u64, u32)>,
}

impl Core {
    pub(super) fn observe_card(&mut self, memory: &str, revision: i64) {
        let changed = !self.todo.enabled || self.todo.memory != memory;
        let revision_changed = self.todo.revision != revision;
        self.todo.enabled = true;
        self.todo.revision = revision;
        if changed {
            self.todo.memory = memory.into();
            self.publish("");
        }
        if self.todo.visible && (changed || revision_changed) {
            self.page(false, 0);
        } else {
            self.summary();
        }
    }
    fn publish(&mut self, error: &str) {
        let t = &self.todo;
        let current = t.summary_day == self.day;
        let mut config = json!({
            "enabled":t.enabled,"privacy":!self.available(),"context":self.context,"memoryPath":t.memory,
            "island":true,"count":if current{t.count}else{0},"overdue":if current{t.overdue}else{0},
            "doneToday":if current{t.done}else{0}
        });
        if self.available() && t.visible && field(&t.data, "day") == self.day {
            config["data"] = t.data.clone();
        }
        if !error.is_empty() {
            config["error"] = error.into();
        }
        self.update(config);
    }
    fn summary(&mut self) {
        if !self.todo.enabled
            || !self.available()
            || self.todo.summary_day == self.day
                && self.todo.summary_revision == Some(self.todo.revision)
            || self
                .waiting
                .values()
                .any(|r| matches!(r.kind, Pending::Page { .. } | Pending::Summary(_)))
        {
            return;
        }
        self.send(
            Pending::Summary(self.day.clone()),
            0,
            "todo.pending.query",
            json!({"scope":"summary"}),
        );
    }
    fn page(&mut self, append: bool, tag: u32) {
        let generation = self.todo.generation;
        let group = self.todo.group.clone();
        if !self.available() || !self.todo.enabled || !self.todo.visible {
            self.complete(tag, false.into());
            return;
        }
        let reading = self.waiting.values().any(|r| {
            matches!(
                &r.kind, Pending::Page{generation:g,group:k,..} if *g==generation && k==&group
            )
        });
        if reading {
            if !append {
                self.todo.refresh_after_page = true;
            }
            self.complete(tag, false.into());
            return;
        }
        self.todo.refresh_after_page = false;
        let args = json!({"scope":"island","group":group,
            "offset":if append{list(&self.todo.data,"entries").len()}else{0}});
        if !self.send(
            Pending::Page {
                generation,
                group,
                append,
            },
            tag,
            "todo.pending.query",
            args,
        ) {
            self.publish("暂时无法读取待办，请重试。");
            self.complete(tag, Value::Bool(false));
            self.finish_committed(generation);
        }
    }
    fn finish_committed(&mut self, generation: u64) {
        let mut completed = Vec::new();
        self.todo.committed.retain(|&(id, tag)| {
            if id == generation {
                completed.push(tag);
                false
            } else {
                true
            }
        });
        for tag in completed {
            self.complete(tag, true.into());
        }
    }
    pub(super) fn same_card(&self, generation: u64) -> bool {
        self.available()
            && self.todo.visible
            && self.todo.enabled
            && self.todo.generation == generation
    }
    pub(super) fn tick_card(&mut self) {
        if !self.todo.enabled {
            return;
        }
        let now = Instant::now();
        if self.todo.deadline.is_some_and(|t| now < t) {
            return;
        }
        self.todo.deadline =
            Some(now + Duration::from_secs(if self.todo.visible { 4 } else { 15 }));
        let day = today();
        if day != self.day {
            self.day = day;
            self.todo.data = Value::Null;
            self.todo.generation = self.todo.generation.wrapping_add(1);
            self.publish("");
        }
        if self
            .waiting
            .values()
            .any(|r| matches!(r.kind, Pending::Page { .. }))
        {
            return;
        }
        if self.todo.visible
            && (field(&self.todo.data, "day") != self.day
                || number(&self.todo.data, "revision") != self.todo.revision)
        {
            self.page(false, 0);
        } else {
            self.summary()
        }
    }
    fn summary_data(&mut self, data: &Value) -> bool {
        let rev = number(data, "revision");
        if field(data, "day") != self.day
            || self.todo.summary_day == self.day
                && self.todo.summary_revision.is_some_and(|seen| seen > rev)
        {
            return false;
        }
        self.todo.summary_revision = Some(rev);
        self.todo.summary_day = self.day.clone();
        self.todo.overdue = number(data, "overdue");
        self.todo.done = number(data, "doneToday");
        self.todo.count = self.todo.overdue.saturating_add(number(data, "dueToday"));
        true
    }
    pub(super) fn image_allowed(&self, key: &str, id: &str, sha: &str) -> bool {
        field(&self.todo.data, "day") == self.day
            && list(&self.todo.data, "entries").iter().any(|entry| {
                field(entry, "key") == key
                    && list(entry, "images")
                        .iter()
                        .any(|image| field(image, "id") == id && field(image, "sha") == sha)
            })
    }
    pub(super) fn photo(&mut self, args: Value, tag: u32) -> bool {
        let (key, id, sha) = (
            field(&args, "key"),
            field(&args, "image"),
            field(&args, "sha"),
        );
        let generation = self.todo.generation;
        if !self.same_card(generation)
            || !self.matches(&args["context"])
            || key.is_empty()
            || id.is_empty()
            || sha.is_empty()
            || !self.image_allowed(key, id, sha)
            || !self.send(
                Pending::Photo {
                    generation,
                    row: key.into(),
                    id: id.into(),
                    sha: sha.into(),
                },
                tag,
                "todo.attach.preview",
                json!({"id":id,"sha":sha,"island":true,"full":flag(&args,"full")}),
            )
        {
            self.complete(tag, Value::Null);
        }
        true
    }
    pub(super) fn card_action(&mut self, args: Value, tag: u32) -> bool {
        let verb = field(&args, "action");
        if verb == "visibility" {
            let show = flag(&args, "visible");
            if show && (!self.matches(&args["context"]) || !self.todo.enabled) {
                self.complete(tag, false.into());
                return true;
            }
            self.todo.generation = self.todo.generation.wrapping_add(1);
            self.todo.visible = show;
            self.todo.refresh_after_page = false;
            self.todo.deadline = None;
            self.todo.data = Value::Null;
            self.todo.group.clear();
            self.complete(tag, true.into());
            if show {
                self.page(false, 0)
            } else {
                self.summary()
            }
            return true;
        }
        if !self.matches(&args["context"]) || !self.todo.visible || !self.todo.enabled {
            self.complete(tag, false.into());
            return true;
        }
        let generation = self.todo.generation;
        match verb {
            "open" | "all" => {
                let group = field(&self.todo.data, "group");
                let target = if verb == "all" {
                    json!({"pending":true,"group":if matches!(group,"overdue"|"today"){group}else{"all"}})
                } else {
                    json!({"original":true,"day":field(&args,"day"),"id":field(&args,"id")})
                };
                self.complete(tag, json!({"context":self.context,"target":target}));
            }
            "refresh" => self.page(false, tag),
            "group" if matches!(field(&args, "group"), "due" | "overdue" | "today") => {
                self.todo.group = field(&args, "group").into();
                self.todo.generation = self.todo.generation.wrapping_add(1);
                self.page(false, tag)
            }
            "more" if flag(&self.todo.data, "more") => self.page(true, tag),
            "create" => {
                let (id, content, day) = (
                    field(&args, "id").trim(),
                    field(&args, "content").trim(),
                    field(&args, "day").trim(),
                );
                if id.is_empty() || content.is_empty() || day.is_empty() {
                    self.complete(tag, false.into());
                    return true;
                }
                let mut op = json!({"id":id,"content":content,"day":day,"minute":args["minute"].as_i64().unwrap_or(-1)});
                let labels = list(&args, "labels")
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>();
                let person = field(&args, "relatedPerson").trim();
                if !labels.is_empty() {
                    op["details"]["labels"] = json!(labels);
                }
                if !person.is_empty() {
                    op["details"]["relatedPerson"] = person.into();
                }
                if !self.send(
                    Pending::Mutation { generation },
                    tag,
                    "todo.quickCreate",
                    op,
                ) {
                    self.complete(tag, false.into());
                }
            }
            "undo" | "toggle" if verb == "undo" || flag(&args, "done") => {
                let op = json!({"action":"toggle","id":args["id"],"day":args["day"],
                    "kind":args["kind"].as_str().unwrap_or("item"),"item":field(&args,"item"),
                    "done":verb=="toggle","ruleKey":field(&args,"ruleKey"),"scheduleKey":field(&args,"scheduleKey"),
                    "issuedAt":args["issuedAt"]});
                if !self.send(
                    Pending::Mutation { generation },
                    tag,
                    "todo.pending.complete",
                    op,
                ) {
                    self.complete(tag, false.into());
                }
            }
            _ => self.complete(tag, false.into()),
        }
        true
    }

    pub(super) fn card_reply(
        &mut self,
        tag: u32,
        kind: Pending,
        ok: bool,
        mut body: Value,
        error: &str,
    ) {
        match kind {
            Pending::Summary(day) => {
                if ok && self.todo.enabled && day == self.day && self.summary_data(&body) {
                    self.publish("");
                }
            }
            Pending::Page {
                generation,
                group,
                append,
            } => {
                if !self.same_card(generation) || self.todo.group != group {
                    self.finish_committed(generation);
                    self.complete(tag, false.into());
                    return;
                }
                if self.todo.refresh_after_page {
                    self.page(false, tag);
                    return;
                }
                if !ok {
                    self.publish(if error.is_empty() {
                        "暂时无法读取待办，请重试。"
                    } else {
                        error
                    });
                    self.finish_committed(generation);
                    self.complete(tag, false.into());
                    return;
                }
                if append {
                    let prev = &self.todo.data;
                    if prev["day"] != body["day"]
                        || prev["group"] != body["group"]
                        || prev["revision"] != body["revision"]
                    {
                        self.page(false, tag);
                        return;
                    }
                    let mut rows = list(prev, "entries").to_vec();
                    rows.extend_from_slice(list(&body, "entries"));
                    body["entries"] = Value::Array(rows);
                }
                if self.summary_data(&body) {
                    self.todo.data = body;
                    self.publish("");
                }
                self.finish_committed(generation);
                self.complete(tag, true.into());
            }
            Pending::Photo { .. } => self.complete(tag, Value::Null),
            Pending::Mutation { generation } => {
                if self.same_card(generation) {
                    if !ok {
                        self.publish(if error.is_empty() {
                            "未能更新，请重试。"
                        } else {
                            error
                        });
                    } else if body["entries"].is_array() && self.summary_data(&body) {
                        self.todo.data = body;
                        self.publish("");
                    } else {
                        // Retire the submitted press after applying the replacement
                        // list. A failed refresh cannot undo a successful write.
                        self.todo.committed.push((generation, tag));
                        self.page(false, 0);
                        return;
                    }
                }
                self.complete(tag, ok.into());
            }
        }
    }
}
