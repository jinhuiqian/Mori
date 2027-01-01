use super::tools::{job_id, tool_label};
use super::*;

impl Shelf {
    pub(super) fn show_menu(&mut self, cid: &str, iid: Option<&str>, origin: (f32, f32)) {
        if self.state.dialog()
            || self.tools.is_some()
            || self.editor.is_some()
            || !self.state.visible
        {
            return;
        }
        if let Some(old) = self.menu.as_ref() {
            if old.confirm {
                return;
            }
            if old.col.id == cid && old.item.as_ref().map(|v| v.id.as_str()) == iid {
                self.act(Action::Dismiss);
                return;
            }
        }
        let Some(idx) = self.state.columns.iter().position(|c| c.id == cid) else {
            return;
        };
        let col = &self.state.columns[idx];
        let other = if idx > 0 {
            self.state.columns.get(idx - 1)
        } else {
            self.state.columns.get(idx + 1)
        };
        let mut choices = Vec::new();
        let mut add = |command, icon: &'static str, caption: &str, divider: bool| {
            choices.push(Choice {
                icon,
                caption: caption.into(),
                command,
                danger: matches!(command, Cmd::Clear | Cmd::Remove),
                divider,
            });
        };
        let receiver = self.state.recipient();
        let ready = self.loading.is_none();
        let item = if let Some(key) = iid {
            let Some(item) = col.items.iter().find(|i| i.id == key && i.exists).cloned() else {
                return;
            };
            if item.regular() && ready {
                add(Cmd::Process, "tune_rounded", tool_label(&item), false);
            }
            if item.content().is_some() {
                add(Cmd::CopyAsFile, "file_copy_outlined", "复制为文件", false)
            }
            if receiver.ready() && item.regular() {
                add(
                    Cmd::Send,
                    "smartphone_rounded",
                    &format!("发送到「{}」", receiver.name),
                    false,
                )
            }
            add(Cmd::Reveal, "folder_open_rounded", "打开所在位置", false);
            add(
                Cmd::Remove,
                "delete_outline_rounded",
                if item.managed {
                    "移到回收站"
                } else {
                    "移出列表"
                },
                true,
            );
            Some(item)
        } else {
            let count = col.items.iter().filter(|f| f.regular()).count();
            if count > 1 && ready {
                add(Cmd::Process, "tune_rounded", "批量处理…", false);
            }
            if ready {
                add(Cmd::Paste, "content_paste_rounded", "粘贴", false);
            }
            if col.can_drag_all() {
                add(Cmd::CopyAll, "copy_all_rounded", "复制本栏全部", true);
            }
            if receiver.ready() && (2..=50).contains(&count) {
                add(
                    Cmd::Send,
                    "smartphone_rounded",
                    &format!("发送 {count} 个文件到「{}」", receiver.name),
                    !col.can_drag_all(),
                );
            }
            if col.all_present() && ready {
                if let Some(neighbor) = other {
                    let label = if col.items.is_empty() {
                        "删除空分栏".into()
                    } else {
                        format!("并入「{}」", neighbor.name)
                    };
                    add(
                        Cmd::Merge,
                        if col.items.is_empty() {
                            "delete_outline_rounded"
                        } else {
                            "drive_file_move_outline"
                        },
                        &label,
                        true,
                    );
                }
                // Managed items can be the only copy of a moved file. Only
                // references can be removed as one operation by the store.
                if col.items.len() > 1 && col.items.iter().all(|f| !f.managed) {
                    add(
                        Cmd::Clear,
                        "cleaning_services_outlined",
                        "清空此栏…",
                        other.is_none(),
                    );
                }
            }
            None
        };
        if choices.is_empty() {
            return;
        }
        let snapshot = if item.is_some() {
            Column {
                id: col.id.clone(),
                name: col.name.clone(),
                icon: col.icon.clone(),
                items: vec![],
            }
        } else {
            col.clone()
        };
        self.menu = Some(Menu {
            behind: Vec::new(),
            origin,
            col: snapshot,
            item,
            receiver,
            choices,
            neighbor: other.map(|c| c.id.clone()),
            confirm: false,
            scroll: 0.,
            max_scroll: 0.,
            opened: Instant::now(),
        });
        self.tip = None;
        self.hover = Action::None;
        self.focus = None;
        self.modal();
    }
    fn command(&mut self, cmd: Cmd, confirm: bool) {
        let Some(mut menu) = self.menu.take() else {
            return;
        };
        if !self.state.visible || cmd == Cmd::Send && self.recipient != menu.receiver {
            self.modal();
            return;
        }
        if cmd == Cmd::Clear && !confirm {
            menu.confirm = true;
            self.menu = Some(menu);
            return;
        }
        self.modal();
        let col = menu.col;
        let Some(current) = self.state.column(&col.id) else {
            self.note("分栏已变化，请重新选择", true);
            return;
        };
        if let Some(item) = &menu.item {
            if !current.items.iter().any(|i| i.id == item.id && i == item) {
                self.note("文件已变化，请重新选择", true);
                return;
            }
        } else if current.items != col.items {
            self.note("内容已变化，请重新确认", true);
            return;
        }
        let item = menu.item;
        let selected = || {
            item.as_ref()
                .map(|it| vec![it.clone()])
                .unwrap_or_else(|| col.items.iter().filter(|f| f.regular()).cloned().collect())
        };
        match cmd {
            Cmd::Process => {
                let Some(t) = Tools::new(&col, selected(), menu.receiver) else {
                    return;
                };
                self.epoch += 1;
                let tool = t.tool;
                self.tools = Some(t);
                self.edit_off();
                self.modal();
                self.measure();
                self.want_focus = tool.initial_field();
                self.send(
                    "activateInput",
                    Value::Null,
                    self.want_focus
                        .map(|_| Reply::Focus(self.epoch, Some(tool))),
                );
                if self.tools.as_ref().is_some_and(Tools::inspect) {
                    if let (Some(job), Some(file)) = (job_id(), item.as_ref()) {
                        self.send("processFiles",json!({"tool":"inspect","job":job,"columnId":col.id,"itemIds":[file.id]}),Some(Reply::Inspect(self.epoch)));
                    }
                }
            }
            Cmd::CopyAll => self.copy_files(&col.id, col.ids()),
            Cmd::CopyAsFile => {
                if let Some(it) = item {
                    self.copy_files(&col.id, vec![&it.id])
                }
            }
            Cmd::Send => {
                let ids: Vec<_> = selected()
                    .into_iter()
                    .filter(|f| f.regular())
                    .map(|f| f.id)
                    .collect();
                if ids.is_empty() {
                    return;
                }
                if ids.len() > 50 {
                    self.note("每次最多发送 50 个文件", true);
                    return;
                }
                self.phone(
                    "sendToPhone",
                    json!({"columnId":col.id,"itemIds":ids}),
                    menu.receiver,
                )
            }
            Cmd::Reveal => {
                if let Some(it) = item {
                    self.send(
                        "revealItem",
                        json!({"columnId":col.id,"itemId":it.id}),
                        Some(Reply::Reveal),
                    )
                }
            }
            Cmd::Remove => {
                if let Some(it) = item {
                    self.remove(&col.id, &it)
                }
            }
            Cmd::Paste => self.import(&col.id, false),
            Cmd::Merge => {
                if let Some(neighbor) = menu.neighbor {
                    self.send(
                        "deleteColumn",
                        json!({"itemIds":col.ids(),"columnId":col.id,"neighborId":neighbor}),
                        Some(Reply::Merge(col.name)),
                    );
                }
            }
            Cmd::Clear => {
                if confirm && menu.confirm {
                    self.send(
                        "clearColumn",
                        json!({"columnId":col.id,"itemIds":col.ids()}),
                        Some(Reply::Clear(col.name, col.items.len())),
                    );
                }
            }
        }
    }
    fn remove(&mut self, col: &str, item: &Item) {
        self.send(
            if item.exists {
                "removeItem"
            } else {
                "forgetMissing"
            },
            json!({"columnId":col,"itemId":item.id}),
            Some(Reply::Remove(item.exists && item.managed)),
        );
    }
    fn phone(&mut self, method: &str, mut args: Value, receiver: Recipient) {
        if !self.recipient.ready() || self.recipient != receiver {
            self.note("接收设备已变化，未发送", true);
            return;
        }
        receiver.add_to(&mut args);
        self.send(method, args, Some(Reply::Phone(receiver)));
    }
    fn copy_files(&mut self, cid: &str, ids: Vec<&str>) {
        self.send(
            "copyFiles",
            json!({"columnId":cid,"itemIds":ids}),
            Some(Reply::Copy(ids.len())),
        );
    }
    pub(super) fn import(&mut self, cid: &str, pick: bool) {
        if self.loading.is_some() || self.state.column(cid).is_none() {
            return;
        }
        self.send(
            if pick {
                "pickFiles"
            } else {
                "pasteClipboardFiles"
            },
            json!({"columnId":cid}),
            Some(Reply::Import(pick)),
        );
    }
    pub(super) fn edit(&mut self, col: Option<&Column>) {
        if self.editor.is_some() {
            return;
        }
        self.epoch += 1;
        self.editor = Some(Editor {
            original: col.map(|c| c.id.clone()),
            name: col.map(|c| c.name.clone()).unwrap_or_default(),
            icon: col.map_or_else(|| "folder".into(), |c| c.icon.clone()),
            saving: false,
        });
        self.want_focus = Some(0);
        self.measure();
        self.modal();
        self.send(
            "activateInput",
            Value::Null,
            Some(Reply::Focus(self.epoch, None)),
        );
    }
    pub(super) fn unchanged_editor(&self) -> bool {
        self.editor.as_ref().is_some_and(|edit| {
            !edit.saving
                && match &edit.original {
                    Some(id) => self
                        .state
                        .column(id)
                        .is_some_and(|c| c.name == edit.name.trim() && c.icon == edit.icon),
                    None => edit.name.trim().is_empty() && edit.icon == "folder",
                }
        })
    }
    fn edit_off(&mut self) {
        if self.editor.take().is_some() {
            self.epoch += 1;
            self.want_focus = None;
            self.measure();
            self.modal();
        }
    }
    fn save_editor(&mut self) {
        if self.unchanged_editor() && self.editor.as_ref().is_some_and(|e| e.original.is_some()) {
            self.edit_off();
            return;
        }
        let Some(edit) = &mut self.editor else { return };
        if edit.saving {
            return;
        }
        let name = edit.name.trim().to_owned();
        if name.is_empty() {
            self.note("请输入分栏名称", true);
            return;
        }
        if self.state.columns.iter().any(|c| {
            Some(&c.id) != edit.original.as_ref() && c.name.to_lowercase() == name.to_lowercase()
        }) {
            self.note("已存在同名分栏", true);
            return;
        }
        let mut args = json!({"name":name,"icon":edit.icon});
        let method = if let Some(id) = &edit.original {
            args["columnId"] = json!(id);
            "renameColumn"
        } else {
            "createColumn"
        };
        edit.saving = true;
        self.send(method, args, Some(Reply::Save(self.epoch)));
    }
    fn tools_off(&mut self) {
        self.epoch += 1;
        self.tools = None;
        self.want_focus = None;
        self.scroll.y.remove("$tools");
        self.scroll.y.remove("$files");
        self.measure();
        self.modal();
    }
    fn stop_job(&mut self, expected: Option<&str>) {
        let Some(t) = &mut self.tools else {
            return;
        };
        let Some(job) = t.job.as_deref() else {
            return;
        };
        if t.cancelling || expected.is_some_and(|k| k != job) {
            return;
        }
        t.cancelling = true;
        let args = json!({"job":job});
        self.fire("cancelFiles", args);
    }
    fn process(&mut self) {
        let Some(t) = &mut self.tools else { return };
        if t.busy() {
            return;
        }
        if let Some((field, message)) = t.invalid_field() {
            self.want_focus = Some(field);
            if t.tool != Tool::Extract || t.fields[3].is_empty() {
                t.error = message.into();
            }
            return;
        }
        let Some(job) = job_id() else {
            self.note("无法开始处理，请重试。", true);
            return;
        };
        match t.payload(&self.recipient, &job) {
            Ok(body) => {
                if t.included()
                    .iter()
                    .filter(|f| !t.meets_limit(f))
                    .any(|f| self.state.item(&t.col_id, &f.id) != Some(*f))
                {
                    t.error = "文件已变化，请返回重新选择".into();
                    return;
                }
                t.job = Some(job);
                t.cancelling = false;
                t.error.clear();
                self.send("processFiles", body, Some(Reply::Process(self.epoch)));
            }
            Err(reason) => t.error = reason.into(),
        }
    }
}

impl Shelf {
    pub(super) fn place_request(&mut self, op: &'static str, key: &str, target: &str) {
        if self.places.busy || !self.state.visible || !self.state.dialog() {
            return;
        }
        if op == "visit" {
            if self.recent_busy {
                return;
            }
            self.recent_busy = true;
            self.copied = Some(key.to_owned());
        }
        self.places.busy = true;
        self.feedback = None;
        self.send(
            if op == "add" {
                "pickPlace"
            } else {
                "pickerPlaces"
            },
            json!({"op":op,"key":key,"target":target}),
            Some(Reply::Places(self.epoch, op)),
        );
    }
    fn choose_file(&mut self, column: Option<String>, key: &str) {
        if self.recent_busy || !self.state.visible || !self.state.dialog() {
            return;
        }
        let stored = column.is_some();
        let (method, args) = if let Some(col) = column {
            let Some(item) = self
                .state
                .item(&col, key)
                .filter(|v| v.exists && v.kind != "app")
            else {
                return;
            };
            (
                "chooseStored",
                json!({"columnId":col,"itemId":key,"folder":item.kind=="folder"}),
            )
        } else {
            if !self.recents.contains(key) {
                return;
            }
            ("recentChoose", json!({"key":key}))
        };
        self.recent_busy = true;
        self.copied = Some(key.into());
        self.send(method, args, Some(Reply::Use { stored }));
    }
    pub(super) fn move_column(&mut self, source: &str, target: &str) {
        if source == target || self.editor.is_some() || self.state.dialog() || !self.state.visible {
            return;
        }
        let mut order = self
            .state
            .columns
            .iter()
            .map(|c| c.id.clone())
            .collect::<Vec<_>>();
        let (Some(i), Some(j)) = (
            order.iter().position(|id| id == source),
            order.iter().position(|id| id == target),
        ) else {
            return;
        };
        let from = order.remove(i);
        order.insert(j, from);
        self.fire("reorderColumns", json!({"columnIds":order}));
    }
    pub(super) fn drag_out(&mut self, act: Action, target: Option<String>) {
        if self.menu.is_some() || !self.state.visible {
            return;
        }
        let (id, items) = match act {
            Action::Open(col, key) if self.state.item(&col, &key).is_some_and(|f| f.exists) => {
                (col, vec![key])
            }
            Action::DragAll(col) => {
                let Some(c) = self.state.column(&col).filter(|c| c.can_drag_all()) else {
                    return;
                };
                (
                    col,
                    c.items.iter().map(|i| i.id.clone()).collect::<Vec<_>>(),
                )
            }
            _ => return,
        };
        if let Some(target) = target {
            if target != id && self.state.column(&target).is_some() {
                self.send(
                    "moveItems",
                    json!({"columnId":id,"itemIds":items,"targetId":target}),
                    Some(Reply::Refile {
                        item: items[0].clone(),
                        column: target,
                    }),
                );
            }
            return;
        }
        self.send(
            "startDrag",
            json!({"columnId":id,"itemIds":items}),
            Some(Reply::Move(items.len())),
        );
    }
    pub(super) fn context(&mut self, x: f32, y: f32) {
        if self.state.dialog() || self.tools.is_some() {
            return;
        }
        let target = if let Some(menu) = &self.menu {
            if menu.confirm
                || !matches!(
                    self.hit(x, y),
                    Action::Dismiss | Action::ItemMenu(..) | Action::ColMenu(_)
                )
            {
                self.act(Action::Dismiss);
                return;
            }
            let behind = menu
                .behind
                .iter()
                .rev()
                .find(|v| v.rect.contains(x, y))
                .map(|v| v.action.clone());
            match behind {
                Some(
                    v @ (Action::Open(..)
                    | Action::ItemMenu(..)
                    | Action::Copy(..)
                    | Action::ColMenu(_)),
                ) => v,
                _ => {
                    self.act(Action::Dismiss);
                    return;
                }
            }
        } else {
            self.hit(x, y)
        };
        match target {
            Action::ColMenu(col) => self.show_menu(&col, None, (x, y)),
            Action::Forget(..) => {}
            Action::ItemMenu(col, key) | Action::Copy(col, key) | Action::Open(col, key) => {
                self.show_menu(&col, Some(&key), (x, y))
            }
            _ => {
                if let Some(col) = self.column_at(x, y) {
                    self.show_menu(&col, None, (x, y))
                }
            }
        }
    }
    pub(super) fn act(&mut self, a: Action) {
        if !self.state.visible {
            return;
        }
        self.focus = None;
        self.tip = None;
        self.tip_due = None;
        let origin = self.xy.unwrap_or((self.width / 2., self.height / 2.));
        match a {
            Action::None | Action::Block | Action::DragAll(_) | Action::Order(_) => {}
            Action::Menu(i) => {
                if let Some(cmd) = self
                    .menu
                    .as_ref()
                    .and_then(|m| m.choices.get(i))
                    .map(|c| c.command)
                {
                    self.command(cmd, false)
                }
            }
            Action::Dismiss => {
                self.menu = None;
                self.modal();
            }
            Action::ConfirmClear => self.command(Cmd::Clear, true),
            Action::Close => self.fire("close", Value::Null),
            Action::Cancel | Action::Back => {
                if self.menu.is_some() {
                    self.menu = None;
                    self.modal()
                } else if self.tools.as_ref().is_some_and(Tools::busy) {
                    self.stop_job(None)
                } else if self.tools.is_some() {
                    self.tools_off()
                } else if self.editor.is_some() {
                    self.edit_off()
                } else {
                    self.fire("close", Value::Null)
                }
            }
            Action::OpenRoot => self.fire("openFolder", json!({})),
            Action::New => self.edit(None),
            Action::Name(id) => {
                if let Some(col) = self.state.column(&id).cloned() {
                    self.edit(Some(&col));
                }
            }
            Action::Phone => self.phone("pickForPhone", json!({}), self.recipient.clone()),
            Action::Pin => self.fire("setPinned", json!({"pinned":!self.state.pinned})),
            Action::Tab(n) => {
                if !self.recent_busy && n < 2 && self.tab != n {
                    self.copied = None;
                    self.tab = n;
                    self.scroll.repoint = true;
                    self.hover = Action::None;
                }
            }
            Action::Retry => self.get_recents(),
            Action::CancelEdit => self.edit_off(),
            Action::Submit => self.save_editor(),
            Action::SetIcon(n) => {
                if let (Some(edit), Some(preset)) = (&mut self.editor, PRESETS.get(n)) {
                    edit.icon = preset.0.into();
                }
            }
            Action::Preset(n) => {
                if let (Some(edit), Some(preset)) = (&mut self.editor, QUICK.get(n)) {
                    edit.icon = preset.1.into();
                    edit.name = preset.0.into();
                    self.want_focus = Some(0);
                }
            }
            Action::Undo(token) => {
                if self.loading.is_some()
                    || !self.feedback.as_ref().is_some_and(|f| {
                        f.moved.as_ref() == Some(&token) && f.until > Instant::now()
                    })
                {
                    return;
                }
                // Only echo the displayed receipt; the host retains the
                // column and exact moved IDs, including for mixed drops.
                self.note("正在撤销移入…", false);
                self.send("restoreItem", json!({"itemId":token}), Some(Reply::Restore));
            }
            Action::ColMenu(col) => self.show_menu(&col, None, origin),
            Action::ItemMenu(col, key) => self.show_menu(&col, Some(&key), origin),
            Action::Add(col) => self.import(&col, true),
            Action::Paste(col) => self.import(&col, false),
            Action::Open(col, key) => {
                if let Some(it) = self.state.item(&col, &key).filter(|it| it.exists) {
                    self.send(
                        "openItem",
                        json!({"columnId":col,"itemId":key}),
                        Some(Reply::Open(it.name.clone())),
                    );
                } else {
                    self.note("文件已移动或删除", true)
                }
            }
            Action::Forget(col, key) => {
                if let Some(item) = self.state.item(&col, &key).filter(|it| !it.exists).cloned() {
                    self.remove(&col, &item)
                }
            }
            Action::Copy(col, key) => {
                if let Some(item) = self.state.item(&col, &key).cloned() {
                    if !item.exists {
                        self.note("文件已移动或删除", true);
                    } else if let Some(label) = item.content() {
                        self.send(
                            "copyContent",
                            json!({"columnId":col,"itemId":key}),
                            Some(Reply::Content(label.into())),
                        );
                    } else {
                        self.copy_files(&col, vec![&key]);
                    }
                }
            }
            Action::RecentItem(col, key) => self.choose_file(col, &key),
            Action::Place(op, key) => self.place_request(op, &key, ""),
            Action::Field(i) => self.want_focus = Some(i),
            Action::Select(choice) => {
                if let Some(t) = &mut self.tools {
                    if !t.busy()
                        && t.tool != choice
                        && t.choices(self.recipient == t.recipient).contains(&choice)
                    {
                        let scope = t.tool.inputs();
                        let y = self.scroll.y.get("$files").copied().unwrap_or(0.);
                        t.offsets.insert(scope, y);
                        t.select(choice);
                        self.want_focus = choice.initial_field();
                        self.scroll.y.insert(
                            "$files".into(),
                            t.offsets.get(&choice.inputs()).copied().unwrap_or(0.),
                        );
                    }
                }
            }
            Action::Size(kb) => {
                if let Some(t) = &mut self.tools {
                    if !t.busy() {
                        t.kb = kb;
                        t.error.clear();
                    }
                }
            }
            Action::Toggle(key) => {
                if let Some(t) = &mut self.tools {
                    t.toggle(key)
                }
            }
            Action::SetAll(scope, all) => {
                if let Some(t) = self.tools.as_mut().filter(|t| t.tool == scope) {
                    t.set_all(all);
                }
            }
            Action::CancelJob(id) => self.stop_job(Some(&id)),
            Action::Process => self.process(),
        }
    }
    pub(super) fn reply(&mut self, c: &mut Canvas, seq: u64, ok: bool, mut data: Value) {
        let Some(task) = self.pending.remove(&seq) else {
            return;
        };
        if !self.state.visible {
            return;
        }
        let worked = ok && data.as_bool() == Some(true);
        let error = if matches!(&task, Reply::Icon(_)) {
            String::new()
        } else {
            data.as_str().unwrap_or("操作未完成，请重试。").to_owned()
        };
        let count = data.as_i64().unwrap_or(0);
        match task {
            Reply::Focus(epoch, tool) => {
                // Activation is asynchronous. A delayed reply cannot reselect
                // written text, enter another page or revive a closed form.
                if worked
                    && epoch == self.epoch
                    && self.active_edit.is_none()
                    && self.focus.is_none()
                {
                    match tool {
                        None if self.editor.is_some() => self.want_focus = Some(0),
                        Some(which)
                            if self
                                .tools
                                .as_ref()
                                .is_some_and(|t| t.tool == which && !t.busy()) =>
                        {
                            self.want_focus = which.initial_field()
                        }
                        _ => {}
                    }
                }
            }
            Reply::Places(epoch, op) if self.state.dialog() && epoch == self.epoch => {
                self.places.busy = false;
                if op == "visit" {
                    self.recent_busy = false;
                    self.copied = None;
                }
                if !ok {
                    self.places.failure = matches!(op, "load" | "recover");
                    if op == "undoUnpin" {
                        self.places.undo_until = None;
                    }
                    if op == "forward" {
                        self.places.forward = false;
                    }
                    if matches!(op, "enter" | "visit" | "more" | "up" | "forward") {
                        self.place_request("recover", "", "");
                    }
                    self.note(error, true);
                } else if data.is_object() {
                    if let Ok(mut next) = serde_json::from_value::<PlaceView>(data.take()) {
                        if matches!(op, "add" | "pinRecent" | "enter" | "load") {
                            self.scroll.y.remove(&format!("$places:{}", next.depth));
                        }
                        if op == "unpin" && !next.undo.is_empty() {
                            next.undo_until = Some(Instant::now() + Duration::from_secs(6));
                        }
                        let positions = std::mem::take(&mut next.positions);
                        self.places = next;
                        if op == "load" && !positions.is_empty() {
                            let row = self.layout_picker()[3];
                            for (depth, pos) in positions.into_iter().enumerate().take(81) {
                                if pos > 0. && pos.is_finite() {
                                    self.scroll.y.insert(format!("$places:{depth}"), pos * row);
                                }
                            }
                        }
                        self.hover = Action::None;
                        self.focus = None;
                        self.tip = None;
                        self.scroll.repoint = true;
                    } else {
                        self.note("无法显示文件夹", true);
                    }
                }
            }
            Reply::Recent(gen) if gen == self.recent_epoch => {
                self.reading = false;
                self.recent_failure = !ok || !data.is_array();
                if ok && data.is_array() {
                    self.present_recents(data);
                }
            }
            Reply::Use { stored } => {
                self.recent_busy = false;
                self.copied = None;
                if !ok {
                    self.note(error, true);
                    if stored {
                        self.fire("refresh", Value::Null);
                    } else {
                        self.get_recents();
                    }
                } else if !worked {
                    self.note("未能选入，请重新选择", true);
                }
            }
            Reply::Save(epoch) if self.epoch == epoch => {
                if let Some(edit) = &mut self.editor {
                    edit.saving = false
                }
                if worked || ok && data.as_str().is_some_and(|v| !v.is_empty()) {
                    self.edit_off();
                } else {
                    self.note("未能保存分栏，请重试", true);
                }
            }
            Reply::Open(name) => {
                if worked {
                    if !self.state.pinned {
                        self.fire("close", Value::Null)
                    }
                } else {
                    self.note(format!("无法打开「{name}」"), true)
                }
            }
            Reply::Reveal => {
                if !worked {
                    self.note("未能定位文件", true)
                }
            }
            Reply::Import(pick) => {
                if count > 0 {
                    if !pick {
                        self.note(format!("已存入 {count} 项"), false)
                    }
                } else if !pick || count < 0 {
                    self.note(
                        match count {
                            -1 => "受保护的内容未收纳",
                            -2 => "剪贴板内容已更改",
                            -3 => "暂时无法保存，请重试",
                            -4 => "部分文件未能收纳",
                            _ => "未找到可添加的文件、文字或图片",
                        },
                        true,
                    )
                }
            }
            Reply::Remove(_) if !ok && data.is_string() => self.note(error, true),
            Reply::Remove(managed) => self.note(
                if !worked {
                    "文件已变化或正在使用，未移除"
                } else if managed {
                    "已移到回收站"
                } else {
                    "已移出列表"
                },
                !worked,
            ),
            Reply::Restore => {
                let label = text(&data, "targetLabel");
                if ok && truth(&data, "ok") {
                    let n = data["count"].as_u64().unwrap_or(1);
                    let renamed = data["renamed"].as_u64().unwrap_or(0);
                    let response = if renamed > 0 {
                        format!("已放回 {n} 项，同名文件已保留")
                    } else if n > 1 {
                        format!("已放回 {n} 项")
                    } else if label.is_empty() {
                        "已放回原位置".into()
                    } else {
                        format!("已放回「{label}」")
                    };
                    self.note(response, false)
                } else {
                    self.note(
                        if data.is_string() {
                            error
                        } else {
                            "移入未撤销，请检查文件是否被占用".into()
                        },
                        true,
                    )
                }
            }
            Reply::Copy(n) => self.note(
                if !ok {
                    error
                } else if !worked {
                    "复制失败，请检查文件是否可用".into()
                } else if n == 1 {
                    "已复制".into()
                } else {
                    format!("已复制 {n} 项")
                },
                !worked,
            ),
            Reply::Content(label) => self.note(
                if !ok {
                    error
                } else if count == 1 {
                    format!("已复制{label}")
                } else if count == -2 {
                    "已保留新复制的内容".into()
                } else {
                    format!("无法复制{label}")
                },
                !ok || count != 1,
            ),
            Reply::Phone(who) if self.recipient == who && !data.is_null() => self.note(
                if worked {
                    "已加入发送队列"
                } else {
                    "未能加入队列，请检查连接"
                },
                !worked,
            ),
            Reply::Refile { item, column } => {
                if worked {
                    self.highlight = Some((item, Instant::now() + Duration::from_millis(2400)));
                    self.reveal_arrival = Some(column);
                } else {
                    self.note(error, true)
                }
            }
            Reply::Move(n) => match data.as_str() {
                Some("moved") => self.note(
                    if n == 1 {
                        "已移出到目标位置".into()
                    } else {
                        format!("已移出 {n} 项")
                    },
                    false,
                ),
                Some("dropped") => self.note(
                    if n == 1 {
                        "已拖出".into()
                    } else {
                        format!("已拖出 {n} 项")
                    },
                    false,
                ),
                Some("failed") => self.note("文件拖出失败", true),
                _ => {}
            },
            Reply::Merge(name) => {
                if ok && truth(&data, "ok") {
                    let to = text(&data, "movedTo");
                    self.note(
                        if to.is_empty() {
                            format!("已删除「{name}」")
                        } else {
                            format!("已并入「{to}」")
                        },
                        false,
                    )
                } else {
                    self.note("分栏已保留，请检查剩余文件", true)
                }
            }
            Reply::Clear(name, n) => {
                if !ok || data.as_u64().is_none() {
                    self.note("内容已变化，请重新确认", true)
                } else if (count as usize) < n {
                    self.note(format!("有 {} 项未能移除", n - count as usize), true)
                } else {
                    self.note(format!("已清空「{name}」"), false)
                }
            }
            Reply::Inspect(g) if g == self.epoch => {
                if let Some(t) = &mut self.tools {
                    t.can_open = ok && t.recipient == self.recipient && truth(&data, "link");
                }
            }
            Reply::Process(g) if g == self.epoch => {
                let names = data["names"].as_array();
                let feedback = if !ok {
                    None
                } else {
                    data["message"].as_str().map(String::from).or_else(|| {
                        names.filter(|a| !a.is_empty()).map(|a| {
                            if a.len() == 1 {
                                format!("已生成 {}", a[0].as_str().unwrap_or(""))
                            } else {
                                format!("已生成 {} 个文件", a.len())
                            }
                        })
                    })
                };
                if let Some(message) = feedback {
                    if let Some(id) = data["highlightItemId"].as_str().filter(|v| !v.is_empty()) {
                        if let Some(t) = self.tools.as_ref() {
                            self.scroll.y.remove(&t.col_id);
                            self.scroll.glide = None;
                            self.scroll.repoint = true;
                        }
                        self.reveal_arrival = Some(String::new());
                        self.highlight =
                            Some((id.to_owned(), Instant::now() + Duration::from_secs(4)));
                    }
                    self.tools_off();
                    self.note(message, false);
                } else if let Some(t) = &mut self.tools {
                    t.error = if t.cancelling {
                        String::new()
                    } else if !ok {
                        error
                    } else {
                        "未收到处理结果。".into()
                    };
                    t.job = None;
                    t.cancelling = false;
                }
            }
            Reply::Icon(key) => {
                if self.textures.contains_key(&key) && ok {
                    let media = key.starts_with("recent:")
                        || !key.starts_with("type:")
                            && self
                                .state
                                .columns
                                .iter()
                                .flat_map(|col| &col.items)
                                .any(|i| i.icon_key == key && i.media());
                    if let Some(image) = data.as_str().and_then(|s| c.panel_image(s, media)) {
                        self.textures.insert(key, Some(image));
                    }
                }
            }
            _ => {}
        }
    }
}
