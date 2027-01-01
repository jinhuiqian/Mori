use super::*;
use crate::workspace::desktop::editing::Original;

struct Case {
    dir: PathBuf,
    db: Profile,
    task: Item,
}
impl Case {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("mori-todo-conflict-{}", draft::id().unwrap()));
        let mut db = Profile::open(dir.clone()).unwrap().0;
        let Reply::Saved(task) = db.apply(Command::Add(draft_text("原文"), None)).unwrap() else {
            panic!()
        };
        Self { dir, db, task }
    }
    fn update(&mut self, body: &str) {
        self.db
            .apply(Command::Update(
                self.task.id.clone(),
                draft_text(body),
                Arc::new(Original::read(&self.task)),
            ))
            .unwrap();
    }
    fn add_file(&mut self) {
        let file = self.dir.join("cover.txt");
        fs::write(&file, b"asset").unwrap();
        self.db
            .apply(Command::Plan(Change::Files(
                self.task.id.clone(),
                vec![file],
            )))
            .unwrap();
    }
}
fn with_case(f: impl FnOnce(&mut Case)) {
    let mut c = Case::new();
    let dir = c.dir.clone();
    f(&mut c);
    drop(c);
    fs::remove_dir_all(dir).unwrap();
}
fn draft_text(v: &str) -> Draft {
    Draft {
        title: v.into(),
        day: draft::clock("").unwrap().0.iso(),
        minute: -1,
        ..Default::default()
    }
}
fn mobile_edit(local: &Value, content: &str) -> Value {
    let mut state = for_phone(local);
    let base = state["clock"].as_u64().unwrap();
    state["base"] = json!(base);
    state["clock"] = json!(base + 1);
    for key in ["title", "content"] {
        state["rows"][0]["fields"][key] = json!({"clock":base+1,"actor":0,"value":content});
    }
    state
}
fn remove(data: &Value) -> Value {
    let base = data["clock"].as_u64().unwrap();
    let rows = data["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            json!({
                "id":row["id"], "kind":row["kind"],"deleted":true,"removedAt":base+1, "fields":{}
            })
        })
        .collect::<Vec<_>>();
    json!({"base":base,"clock":base+1,"rows":rows})
}

#[test]
fn stale_mobile_delete_does_not_erase_pc_edits_or_old_and_new_attachments() {
    with_case(|c| {
        c.add_file();
        let removal = remove(&c.db.state);
        c.update("电脑新内容");
        c.add_file();
        let next = reconcile(&c.db.state, removal, "A").unwrap();
        let (items, plan) = Profile::project(&next).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].text, "电脑新内容");
        assert_eq!(plan.files[&c.task.id].len(), 2);
        let confirmed = remove(&next);
        let final_state = reconcile(&next, confirmed, "A").unwrap();
        assert!(Profile::project(&final_state).unwrap().0.is_empty());
    })
}

#[test]
fn mobile_edit_after_offline_desktop_delete_remains_visible() {
    with_case(|c| {
        let phone = mobile_edit(&c.db.state, "手机保留的文本");
        c.db.apply(Command::Delete(c.task.id.clone(), c.task.revision, vec![]))
            .unwrap();
        let next = reconcile(&c.db.state, phone.clone(), "A").unwrap();
        let (items, _) = Profile::project(&next).unwrap();
        assert_eq!(items[0].text, "手机保留的文本");
        c.db.state = next;
        c.db.apply(Command::Delete(
            c.task.id.clone(),
            items[0].revision,
            vec![],
        ))
        .unwrap();
        let replay = reconcile(&c.db.state, phone, "A").unwrap();
        assert!(Profile::project(&replay).unwrap().0.is_empty());
    })
}

#[test]
fn same_field_conflict_is_a_single_recoverable_copy_and_swap_keeps_the_files() {
    with_case(|c| {
        let mobile = mobile_edit(&c.db.state, "手机修改");
        c.update("电脑修改");
        c.add_file();
        let next = reconcile(&c.db.state, mobile.clone(), "A").unwrap();
        let replay = reconcile(&next, mobile, "A").unwrap();
        assert_eq!(next, replay);
        let (items, plan) = Profile::project(&next).unwrap();
        assert_eq!(items.len(), 2);
        let orig = items.iter().find(|t| t.id == c.task.id).unwrap();
        let copy = items.iter().find(|t| t.id != c.task.id).unwrap();
        assert_eq!(orig.text, "电脑修改");
        assert_eq!(copy.text, "手机修改");
        assert_eq!(plan.conflicts[&copy.id], orig.id);
        assert_eq!(copy.minute, -1);
        assert!(plan.labels.iter().any(|s| s == "冲突副本"));
        let payload = for_phone(&next).to_string();
        assert!(
            !payload.contains("phoneEdits")
                && !payload.contains("conflictOf")
                && !payload.contains("desktopEdit")
                && !payload.contains("editBy")
                && !payload.contains("textBy")
        );
        c.db.state = next;
        let swap = || Command::RestoreTaskText {
            original: orig.id.clone(),
            original_revision: orig.revision,
            copy: copy.id.clone(),
            copy_revision: copy.revision,
        };
        let Reply::Planned(rows, plan) = c.db.apply(swap()).unwrap() else {
            panic!()
        };
        assert_eq!(
            rows.iter().find(|r| r.id == orig.id).unwrap().text,
            "手机修改"
        );
        assert_eq!(
            rows.iter().find(|r| r.id == copy.id).unwrap().text,
            "电脑修改"
        );
        assert_eq!(plan.files[&orig.id].len(), 1);
        assert!(c.db.apply(swap()).is_err());
    })
}

#[test]
fn recovery_menu_survives_reopen_and_keeps_both_texts_after_second_save() {
    use crate::workspace::desktop::{Action, App};
    use std::time::{Duration, Instant};
    fn receive(app: &mut App) {
        let end = Instant::now() + Duration::from_secs(5);
        while !app.loaded || app.busy {
            assert!(Instant::now() < end);
            app.receive();
            assert_eq!(app.error, None);
            thread::sleep(Duration::from_millis(3));
        }
    }
    let mut c = Case::new();
    let id = c.task.id.clone();
    let mobile = mobile_edit(&c.db.state, "保留手机修改");
    c.update("当前电脑文字");
    let next = reconcile(&c.db.state, mobile, "A").unwrap();
    let mut bytes = serde_json::to_vec(&next).unwrap();
    let root = c.dir.clone();
    atomic(
        &root.join("todo/state.bin"),
        &protect(&mut bytes, true).unwrap(),
    )
    .unwrap();
    drop(c);
    let mut app = App::new(Worker::start(0, root.clone()).unwrap()).unwrap();
    receive(&mut app);
    let idx = app.items.iter().position(|r| r.id != id).unwrap();
    app.task_menu(idx);
    for label in ["恢复这份文字", "恢复文字"] {
        let choice = app.panel.as_ref().unwrap().entry_index(label);
        app.activate(Action::Choice(choice));
    }
    receive(&mut app);
    drop(app);
    let (db, snapshot) = Profile::open(root.clone()).unwrap();
    assert_eq!(
        snapshot.items.iter().find(|r| r.id == id).unwrap().text,
        "保留手机修改"
    );
    assert_eq!(
        snapshot.items.iter().find(|r| r.id != id).unwrap().text,
        "当前电脑文字"
    );
    drop((db, snapshot));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn rapid_follow_up_before_the_first_reply_does_not_duplicate_or_resurrect_the_task() {
    with_case(|c| {
        let mut first = mobile_edit(&c.db.state, "第一稿");
        let base = first["base"].clone();
        let desktop = reconcile(&c.db.state, first.clone(), "A").unwrap();
        first = mobile_edit(&first, "第二稿");
        first["base"] = base.clone();
        let applied = reconcile(&desktop, first.clone(), "A").unwrap();
        let (rows, plan) = Profile::project(&applied).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].text, "第二稿");
        assert!(plan.conflicts.is_empty());
        let mut deletion = remove(&first);
        deletion["base"] = base;
        let state = reconcile(&applied, deletion, "A").unwrap();
        assert!(Profile::project(&state).unwrap().0.is_empty());
    })
}

#[test]
fn later_pc_edit_breaks_a_series_of_unacknowledged_phone_edits() {
    with_case(|c| {
        let first = mobile_edit(&c.db.state, "手机第一稿");
        let mut second = mobile_edit(&first, "手机第二稿");
        second["base"] = first["base"].clone();
        c.db.state = reconcile(&c.db.state, first, "A").unwrap();
        c.task = Profile::project(&c.db.state).unwrap().0.remove(0);
        c.update("电脑最新稿");
        c.add_file();
        let next = reconcile(&c.db.state, second.clone(), "A").unwrap();
        let (rows, plan) = Profile::project(&next).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(
            rows.iter().find(|t| t.id == c.task.id).unwrap().text,
            "电脑最新稿"
        );
        assert!(rows.iter().any(|t| t.text == "手机第二稿"));
        assert_eq!(plan.files[&c.task.id].len(), 1);
        assert_eq!(reconcile(&next, second, "A").unwrap(), next);
    })
}

#[test]
fn unrelated_phone_completion_combines_with_a_newer_pc_edit() {
    with_case(|c| {
        let mut mobile = for_phone(&c.db.state);
        let base = mobile["clock"].as_u64().unwrap();
        mobile["base"] = json!(base);
        mobile["clock"] = json!(base + 1);
        mobile["rows"][0]["fields"]["done"] = json!({"clock":base+1,"actor":0,"value":true});
        c.add_file();
        c.update("电脑重新命名");
        let next = reconcile(&c.db.state, mobile, "A").unwrap();
        let (rows, plan) = Profile::project(&next).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].text, "电脑重新命名");
        assert!(rows[0].done && plan.conflicts.is_empty());
        assert_eq!(plan.files[&c.task.id].len(), 1);
        let mut del = remove(&next);
        del["base"] = json!(base);
        let preserved = reconcile(&next, del, "A").unwrap();
        assert_eq!(Profile::project(&preserved).unwrap().0.len(), 1);
    })
}

#[test]
fn distinct_phones_do_not_conflate_equal_local_counters() {
    with_case(|c| {
        let a = mobile_edit(&c.db.state, "A");
        let b = mobile_edit(&c.db.state, "B");
        let first = reconcile(&c.db.state, a, "A").unwrap();
        let second = reconcile(&first, b, "B").unwrap();
        let (rows, plan) = Profile::project(&second).unwrap();
        assert_eq!(plan.conflicts.len(), 1);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows.iter().find(|r| r.id == c.task.id).unwrap().text, "A");
        assert!(rows.iter().any(|r| r.text == "B"));
    })
}
