use super::*;

pub(super) struct Labels {
    managing: bool,
    names: Vec<String>,
    selected: Vec<String>,
    target: Option<planner::DetailsChange>,
    person_active: bool,
    query: String,
}
impl App {
    pub(in super::super) fn edit_details(&mut self, key: char) {
        if self.editing.is_some() || self.busy {
            return;
        }
        if key == '@' {
            let person = self
                .draft
                .as_ref()
                .map_or(&self.draft_person, |d| &d.person)
                .clone();
            self.panel = Some(Panel::input(
                "关联人",
                person.clone(),
                move |a, value| {
                    let next = value.trim().trim_start_matches('@').trim();
                    if next.encode_utf16().count() > 80 || next.chars().any(char::is_control) {
                        a.error = Some("关联人最多 80 个字符。");
                        return;
                    }
                    if person != next {
                        if !person.is_empty() {
                            a.remove_draft_tokens(&[format!("@{person}")]);
                        }
                        a.draft_person = next.into();
                        a.parse()
                    }
                },
            ));
        } else {
            let names = self.plan.labels.clone();
            let selected = self
                .draft
                .as_ref()
                .map_or(&self.draft_labels, |d| &d.labels)
                .clone();
            self.pick_labels(names, selected, None);
        }
    }
    fn remove_draft_tokens(&mut self, tokens: &[String]) {
        let end = self.input.find(['\r', '\n']).unwrap_or(self.input.len());
        let mut first = String::new();
        for part in self.input[..end].split_inclusive([' ', '\t']) {
            if !tokens.iter().any(|v| part.trim_end() == v) {
                first.push_str(part)
            }
        }
        if self.input[..end] != first {
            self.input.replace_range(..end, first.trim_end());
        }
    }

    pub(in super::super) fn row_details(&mut self, index: usize) {
        if self.busy || self.editing.is_some() {
            return;
        }
        let Some(item) = self.items.get(index) else {
            return;
        };
        let prior = item.metadata.as_deref().cloned().unwrap_or_default();
        self.pick_labels(
            self.plan.labels.clone(),
            prior.labels.clone(),
            Some(planner::DetailsChange {
                id: item.id.clone(),
                routine: item.routine,
                value: prior.clone(),
                prior,
            }),
        );
    }

    pub(in super::super) fn manage_labels(&mut self) {
        if self.busy || self.editing.is_some() {
            return;
        }
        self.pick_labels(self.plan.labels.clone(), vec![], None);
        if let Some(panel) = self.panel.as_mut() {
            panel.title = "管理标签".into();
            panel.entries[0].0 = "完成".into();
            if let Some(editor) = panel.labels.as_mut() {
                editor.managing = true;
            }
        }
    }
    fn pick_labels(
        &mut self,
        mut names: Vec<String>,
        selected: Vec<String>,
        target: Option<planner::DetailsChange>,
    ) {
        for name in &selected {
            if !names.contains(name) {
                names.push(name.clone())
            }
        }
        names.sort();
        let mut panel = Panel::new(if target.is_some() {
            "标签与关联人"
        } else {
            "选择标签"
        });
        panel.text = Some(String::new());
        panel.add(if target.is_some() { "保存" } else { "应用" }, |_, _| {});
        for name in &names {
            panel.add(name.clone(), |_, _| {});
        }
        panel.labels = Some(Labels {
            managing: false,
            names,
            selected,
            target,
            person_active: false,
            query: String::new(),
        });
        self.panel = Some(panel)
    }

    pub(super) fn label_action(&mut self, op: LabelAction) {
        if self.busy {
            return;
        }
        let Some(mut panel) = self.panel.take() else {
            return;
        };
        let Some(mut editor) = panel.labels.take() else {
            self.panel = Some(panel);
            return;
        };
        editor.absorb(panel.text.take().unwrap_or_default());
        let mut close = false;
        let mut forget = None;
        match op {
            LabelAction::Field(person) => editor.person_active = person && editor.target.is_some(),
            LabelAction::Clear => {
                editor.query.clear();
                editor.person_active = false;
            }
            LabelAction::Forget(i) => forget = editor.names.get(i).cloned(),
            LabelAction::Toggle(_) if editor.managing => {}
            LabelAction::Save if editor.managing => close = true,
            LabelAction::Toggle(i) => {
                if let Some(name) = editor.names.get(i).cloned() {
                    if let Some(pos) = editor.selected.iter().position(|s| *s == name) {
                        editor.selected.remove(pos);
                    } else if editor.selected.len() >= 6 {
                        self.error = Some("每项最多 6 个标签。")
                    } else {
                        editor.selected.push(name)
                    }
                    editor.query.clear();
                    editor.person_active = false;
                }
            }
            LabelAction::Add | LabelAction::Save => {
                let submitted = editor.query.trim();
                let query = submitted.to_lowercase();
                let exact = editor
                    .names
                    .iter()
                    .find(|n| n.to_lowercase() == query)
                    .cloned();
                // Saving another field must not silently turn a partial
                // search term into a new catalog entry.
                if editor.managing && exact.is_some() {
                    self.error = Some("已有同名标签");
                } else if op == LabelAction::Add && !submitted.is_empty() {
                    let name = exact.unwrap_or_else(|| submitted.to_owned());
                    if !planner::Details::valid_label(&name)
                        || editor.selected.len() >= 6 && !editor.selected.contains(&name)
                    {
                        self.error = Some("每项最多 6 个标签，每个最多 24 个字符。");
                        editor.person_active = false;
                    } else {
                        if !editor.names.contains(&name) {
                            editor.names.push(name.clone());
                            panel.add(name.clone(), |_, _| {});
                        }
                        if !editor.managing && !editor.selected.contains(&name) {
                            editor.selected.push(name.clone())
                        }
                        if !self.plan.labels.contains(&name) {
                            self.request(Command::Plan(Change::Label(name, true)));
                        }
                        editor.query.clear();
                    }
                }
                if op == LabelAction::Save && self.error.is_none() {
                    if let Some(change) = editor.target.as_mut() {
                        change.value.labels = editor.selected.clone();
                        change.value.person = change.value.person.trim().to_owned();
                        if !planner::Details::valid_person(&change.value.person) {
                            self.error = Some("请输入 80 个字符以内的姓名。");
                            editor.person_active = true;
                        } else if change.prior == change.value {
                            close = true
                        } else {
                            self.request(Command::Plan(Change::Details(Box::new(change.clone()))));
                            panel.saving_details = self.busy;
                        }
                    } else {
                        if let Some(name) = editor
                            .selected
                            .iter()
                            .find(|label| !self.plan.labels.contains(label))
                        {
                            self.request(Command::Plan(Change::Label(name.clone(), true)));
                        }
                        if self.error.is_none() {
                            let prior = self
                                .draft
                                .as_ref()
                                .map_or(&self.draft_labels, |d| &d.labels);
                            let removed = prior
                                .iter()
                                .filter(|v| !editor.selected.contains(v))
                                .map(|v| format!("#{v}"))
                                .collect::<Vec<_>>();
                            self.remove_draft_tokens(&removed);
                            self.draft_labels = editor.selected.clone();
                            self.parse();
                            close = true;
                        }
                    }
                }
            }
        }
        if !close {
            panel.text = Some(editor.active().to_owned());
            panel.labels = Some(editor);
            panel.scroll = 0.;
            if let Some(name) = forget {
                let removed = name.clone();
                let mut confirm = Panel::confirm(
                    format!("从全部待办移除「{name}」？"),
                    "删除标签",
                    move |a| {
                        a.request(Command::Plan(Change::Label(name, false)));
                    },
                );
                confirm.return_labels = Some((Box::new(panel), removed));
                self.panel = Some(confirm);
            } else {
                self.panel = Some(panel)
            }
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) enum LabelAction {
    Field(bool),
    Clear,
    Add,
    Save,
    Toggle(usize),
    Forget(usize),
}

impl Labels {
    fn absorb(&mut self, text: String) {
        if self.person_active {
            if let Some(change) = self.target.as_mut() {
                change.value.person = text;
            }
        } else {
            self.query = text;
        }
    }
    fn active(&self) -> &str {
        if self.person_active {
            self.target
                .as_ref()
                .map_or("", |change| change.value.person.as_str())
        } else {
            &self.query
        }
    }
}

impl Panel {
    pub(in super::super) fn managing_labels(&self) -> bool {
        self.labels.as_ref().is_some_and(|v| v.managing)
    }
    pub fn enter_action(&self) -> Action {
        if self.clock_typing().is_some() {
            return Action::Clock(TimeButton::Apply);
        }
        if let Some(labels) = self.labels.as_ref() {
            if !labels.person_active && self.text.as_ref().is_some_and(|s| !s.trim().is_empty()) {
                let query = self.text.as_ref().unwrap().trim().to_lowercase();
                if labels.managing || labels.names.iter().any(|s| s.to_lowercase() == query) {
                    return Action::Labels(LabelAction::Add);
                }
                let mut found = labels.names.iter().enumerate().filter(|(_, v)| {
                    !labels.selected.contains(v) && v.to_lowercase().contains(&query)
                });
                if let Some((i, _)) = found.next() {
                    return if found.next().is_none() {
                        Action::Choice(i + 1)
                    } else {
                        Action::Labels(LabelAction::Field(false))
                    };
                }
                return Action::Labels(LabelAction::Add);
            }
        }
        Action::Choice(0)
    }
    pub fn accepts_enter(&self) -> bool {
        self.labels.is_some()
            || self.is_category()
            || self.clock_typing().is_some()
            || matches!(
                self.title.as_str(),
                "新建标签" | "关联人" | "分类名称" | "手机名称" | "定时提醒 · HH:mm"
            )
    }
    pub(super) fn forget_in_dialog(&mut self, name: &str) {
        if let Some(labels) = &mut self.labels {
            labels.selected.retain(|v| v != name);
            if let Some(index) = labels.names.iter().position(|v| v == name) {
                labels.names.remove(index);
                drop(self.entries.remove(index + 1));
            }
            if let Some(target) = &mut labels.target {
                target.prior.labels.retain(|v| v != name);
            }
        }
    }
}
mod layout;
