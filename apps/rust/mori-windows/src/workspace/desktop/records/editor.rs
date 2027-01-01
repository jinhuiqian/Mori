//! Share the IME-aware Win32 text control between the fields in one modal.
//! The native edit contains the active value only. Switching controls first
//! snapshots the text, including unfinished input in a new task or favorite.
use super::*;
use library::Form;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(in super::super) enum Field {
    Title,
    #[default]
    Content,
    Tags,
}
impl Field {
    pub fn name(self) -> &'static str {
        match self {
            Self::Title => "收藏标题",
            Self::Content => "收藏内容",
            Self::Tags => "标签，逗号分隔",
        }
    }
}
pub(super) struct Edit {
    pub form: Form,
    field: Field,
    file: bool,
    baseline: Option<(std::hash::RandomState, u64)>,
    switches: [settings::SwitchMotion; 2],
}
impl Drop for Edit {
    fn drop(&mut self) {
        self.form.erase()
    }
}
impl Edit {
    fn signature(form: &Form, key: &std::hash::RandomState) -> u64 {
        use std::hash::BuildHasher;
        // Compare only when dismissing. Do not retain a second copy of the
        // body or hash it on every keystroke, including for protected notes.
        key.hash_one((
            &form.title,
            &form.text,
            &form.tags,
            &form.category,
            form.pinned,
            form.private,
            form.script,
            form.script.then_some(&form.language),
        ))
    }
    pub(super) fn changed(&self) -> bool {
        if let Some((key, signature)) = &self.baseline {
            return Self::signature(&self.form, key) != *signature;
        }
        [&self.form.title, &self.form.text, &self.form.tags]
            .into_iter()
            .any(|v| !v.trim().is_empty())
    }
    pub fn new(form: Form) -> Self {
        let baseline = form.id.as_ref().map(|_| {
            let key = std::hash::RandomState::new();
            let signature = Self::signature(&form, &key);
            (key, signature)
        });
        Self {
            form,
            baseline,
            field: Field::Content,
            file: false,
            switches: Default::default(),
        }
    }
    fn field_text(&self, f: Field) -> &str {
        match f {
            Field::Title => &self.form.title,
            Field::Content => &self.form.text,
            Field::Tags => &self.form.tags,
        }
    }
    pub fn value(&self) -> &str {
        self.field_text(self.field)
    }
    pub fn limit(&self) -> usize {
        match self.field {
            Field::Content => 524288,
            Field::Title => 120,
            Field::Tags => 512,
        }
    }
    pub fn set(&mut self, value: String) {
        match self.field {
            Field::Title => self.form.title = value.replace(['\n', '\r'], " "),
            Field::Content => {
                self.form.erase();
                self.form.text = value
            }
            Field::Tags => self.form.tags = value.replace(['\n', '\r'], ","),
        }
    }
}
impl Records {
    pub fn editing_code(&self) -> bool {
        self.edit
            .as_ref()
            .is_some_and(|e| e.field == Field::Content && !e.file && e.form.script)
    }
    pub fn field(&self) -> Field {
        self.edit.as_ref().map(|v| v.field).unwrap_or_default()
    }
    pub fn close_private(&mut self) {
        self.conceal();
        if self
            .edit
            .as_ref()
            .is_some_and(|v| v.form.private || v.form.was_private)
        {
            self.edit = None
        }
    }
}
impl App {
    pub(super) fn favorite_action(&mut self, action: Button) {
        use Button::*;
        let state = &mut self.records;
        match action {
            New => {
                let form = Form {
                    category: state.category.clone().unwrap_or_default(),
                    pinned: state.section == 1,
                    script: state.filter == 6,
                    language: "bash".into(),
                    ..Default::default()
                };
                let mut edit = self::Edit::new(form);
                if state.filter == 7 {
                    edit.file = true;
                    edit.field = super::Field::Title;
                }
                state.edit = Some(edit);
            }
            Edit(i) => {
                let Some(row) = state.view.rows.get(i) else {
                    return;
                };
                let mut edit = self::Edit::new(Form::from_row(row));
                if row.file.is_some() {
                    edit.file = true;
                    edit.field = super::Field::Title;
                }
                state.edit = Some(edit);
            }
            PrivateEdit(i) | PrivateDelete(i) => {
                let Some((id, _, stamp)) = state.view.hidden.get(i).cloned() else {
                    return;
                };
                if matches!(action, PrivateEdit(_)) {
                    self.request_library(Op::EditPrivate(id, stamp))
                } else {
                    self.panel = Some(Panel::confirm(
                        "删除这条敏感收藏？",
                        "删除",
                        move |app| {
                            app.request_library(Op::Manage(library::Manage::RemovePrivate(
                                id, stamp,
                            )))
                        },
                    ))
                }
            }
            _ => {
                let Some(edit) = state.edit.as_mut() else {
                    return;
                };
                match action {
                    Field(f) if !edit.file || f != super::Field::Content => edit.field = f,
                    Plain | Script if edit.form.file_name.is_none() => {
                        edit.form.script = action == Script;
                        edit.file = false;
                    }
                    File if edit.form.id.is_none() => {
                        edit.file = true;
                        edit.field = super::Field::Title;
                    }
                    MarkPinned if !edit.file => edit.form.pinned = !edit.form.pinned,
                    MarkPrivate if !edit.file => {
                        if edit.form.private && edit.form.was_private {
                            self.panel = Some(Panel::confirm(
                                "保存后正文会以普通文本存储，并可被搜索。",
                                "取消敏感保护",
                                |app| {
                                    if let Some(edit) = app.records.edit.as_mut() {
                                        edit.form.private = false
                                    }
                                },
                            ))
                        } else {
                            edit.form.private = !edit.form.private
                        }
                    }
                    Language => {
                        let mut p = Panel::new("脚本语言");
                        for name in [
                            "bash",
                            "powershell",
                            "cmd",
                            "python",
                            "sql",
                            "json",
                            "yaml",
                            "javascript",
                            "text",
                        ] {
                            p.add(name.to_ascii_uppercase(), move |app, _| {
                                if let Some(edit) = app.records.edit.as_mut() {
                                    edit.form.language = name.into()
                                }
                            });
                        }
                        self.panel = Some(p);
                    }
                    FormCategory => {
                        let mut p = Panel::new("选择分类");
                        p.add("不分类", |app, _| {
                            if let Some(edit) = app.records.edit.as_mut() {
                                edit.form.category.clear()
                            }
                        });
                        for cat in state.view.categories.clone() {
                            p.add(cat.name, move |app, _| {
                                if let Some(edit) = app.records.edit.as_mut() {
                                    edit.form.category = cat.id
                                }
                            });
                        }
                        self.panel = Some(p);
                    }
                    Save if edit.form.file_name.is_some() => {
                        if edit.changed() {
                            let form = Box::new(edit.form.clone());
                            self.request_library(Op::Commit(form, None));
                        } else {
                            state.edit = None;
                        }
                    }
                    Save if edit.file => {
                        let token = state.token;
                        self.pick(false, move |app, paths| {
                            if app.route.page != Page::Favorites || app.records.token != token {
                                return;
                            }
                            let Some(edit) = app.records.edit.as_ref().filter(|v| v.file) else {
                                return;
                            };
                            if let Some(path) = paths.into_iter().next() {
                                let form = Form {
                                    pinned: edit.form.pinned,
                                    category: edit.form.category.clone(),
                                    title: edit.form.title.clone(),
                                    tags: edit.form.tags.clone(),
                                    ..Default::default()
                                };
                                let submit = move |a: &mut App| {
                                    a.request_library(Op::Commit(Box::new(form), Some(path)))
                                };
                                if edit.form.text.trim().is_empty() {
                                    submit(app);
                                } else {
                                    let mut p =
                                        Panel::confirm("只收藏所选文件？", "只保存文件", submit);
                                    p.description = Some("刚才输入的正文不会保存。".into());
                                    app.panel = Some(p);
                                }
                            }
                        })
                    }
                    Save if !edit.form.text.trim().is_empty() => {
                        let form = Box::new(edit.form.clone());
                        self.request_library(Op::Commit(form, None))
                    }
                    Save => self.error = Some("请输入收藏内容"),
                    _ => {}
                }
            }
        }
    }
    pub(in super::super) fn favorite_editor(
        &mut self,
        ui: &mut Ui,
        screen: R,
        now: Instant,
    ) -> bool {
        let Some(edit) = self.records.edit.as_mut() else {
            return false;
        };
        let pinned = edit.switches[0].frame(edit.form.pinned, now, self.motion);
        let sensitive = edit.switches[1].frame(edit.form.private, now, self.motion);
        let edit = &*edit;
        let p = ui.p;
        let form = &edit.form;
        let small = screen.h < 660.;
        let compact = screen.h < 456.;
        let script = !edit.file && form.script;
        let editing_file = form.file_name.is_some();
        let full = if editing_file {
            if small {
                280.
            } else {
                338.
            }
        } else if edit.file {
            392.
        } else if script {
            675.5
        } else {
            592.
        };
        let h = (screen.h - if compact { 14. } else { 36. }).min(full);
        let w = (screen.w - if compact { 22. } else { 46. }).min(532.);
        let b = r(
            screen.mid().0 - w / 2.,
            (screen.mid().1 - h / 2. - 16.).max(screen.y + 4.),
            w,
            h,
        );
        ui.inputs.areas.clear();
        ui.inputs.edit = None;
        ui.inputs.edit_tint = None;
        ui.inputs.edit_hint = None;
        ui.inputs.max_scroll = 0.;
        ui.inputs.areas.push((Action::PanelBody, screen));
        ui.c.shadow(b, 16., 0, 0.13, 32, 11.);
        ui.c.round(b, 16., p.paper);
        ui.c.rim(b, 16., p.line, 0.7);
        let inset = if small { 12. } else { 20. };
        let x = b.x + inset;
        let width = b.w - 2. * inset;
        let right = x + width;
        let mut y = b.y
            + if compact {
                5.
            } else if small {
                13.
            } else {
                18.
            };
        let row_h = if compact {
            28.
        } else if small {
            34.
        } else {
            50.
        };
        let hint_h = if compact {
            0.
        } else if small {
            18.
        } else {
            23.5
        };
        let gap = if compact {
            5.
        } else if small {
            8.
        } else {
            12.
        };
        let action = Action::Record;
        let enabled = !self.records.saving;
        let cy = if compact {
            27.
        } else if small {
            32.
        } else {
            23.
        };
        ui.c.text(
            r(x, y, width, cy),
            if form.id.is_some() {
                "编辑收藏"
            } else {
                "新建收藏"
            },
            17.,
            600,
            p.ink,
        );
        y += cy
            + if compact {
                3.
            } else if small {
                8.
            } else {
                18.5
            };
        let field_label = |ui: &mut Ui, left: f32, y: f32, w: f32, title: &str, hint: &str| {
            if hint_h <= 0. {
                return;
            }
            ui.c.text(
                r(left, y - if small { 0. } else { 2. }, w, hint_h),
                title,
                13.,
                600,
                p.supporting(),
            );
            if !hint.is_empty() {
                let mw = (ui.c.measure(hint, 12., 400).ceil() + 3.).min(w - 70.);
                ui.c.text(r(left + w - mw, y, mw, hint_h), hint, 12., 400, p.muted);
            }
        };
        if !editing_file {
            field_label(ui, x, y, width, "类型", "");
        }
        let seg = r(
            x,
            y + if editing_file { 0. } else { hint_h },
            if small && script { width - 101. } else { width },
            if small { row_h } else { 36.5 },
        );
        let surface = if p.dark {
            0x141418
        } else {
            crate::graphics::blend(p.paper, p.canvas, 0.64)
        };
        if let Some(name) = &form.file_name {
            ui.c.file_mark(name, seg.x + 13., seg.mid().1, 24.);
            ui.c.file_name(
                r(seg.x + 34., seg.y, seg.w - 34., seg.h),
                name,
                13.5,
                500,
                p.muted,
            );
        } else {
            ui.c.round(
                seg,
                10.,
                if p.dark {
                    0x141418
                } else {
                    crate::graphics::blend(p.paper, p.soft, 0.8)
                },
            );
            ui.c.rim(seg, 10., p.line, 0.75);
            let count = if form.id.is_some() { 2 } else { 3 };
            let sw = (seg.w - 7.5) / count as f32;
            for (i, (kind, name, art, chosen)) in [
                (Button::Script, "脚本", "terminal", script),
                (
                    Button::Plain,
                    "文字",
                    "material:notes_rounded",
                    !script && !edit.file,
                ),
                (
                    Button::File,
                    "文件",
                    "material:attach_file_rounded",
                    edit.file,
                ),
            ]
            .into_iter()
            .take(count)
            .enumerate()
            {
                let v = r(seg.x + 3.75 + i as f32 * sw, seg.y + 3.75, sw, seg.h - 7.5);
                if chosen {
                    ui.c.shadow(v, 6., 0, 0.07, 3, 1.);
                    ui.c.round(v, 6., p.paper)
                }
                if enabled && !chosen {
                    ui.hit(action(kind), v, 6.)
                }
                let tint = if chosen { p.ink } else { p.muted };
                if sw >= 57. {
                    ui.c.icon(
                        art,
                        v.mid().0 - 16.,
                        v.mid().1,
                        15.,
                        Some(if chosen { p.action } else { tint }),
                    )
                }
                ui.c.center(
                    v.offset(if sw >= 57. { 10. } else { 0. }, 0.),
                    name,
                    13.,
                    if chosen { 600 } else { 500 },
                    tint,
                )
            }
        }
        let select = |ui: &mut Ui, rect: R, a, key, text: &str| {
            ui.c.round(rect, 12., surface);
            ui.c.rim(rect, 12., p.line, 0.85);
            if enabled {
                ui.hit(action(a), rect, 8.)
            }
            ui.c.icon(
                key,
                rect.x + if small { 16. } else { 23. },
                rect.mid().1,
                17.,
                Some(p.muted),
            );
            ui.c.text(
                r(
                    rect.x + if small { 29. } else { 39. },
                    rect.y,
                    rect.w - if small { 51. } else { 78. },
                    rect.h,
                ),
                text,
                13.5,
                500,
                p.ink,
            );
            ui.chevron(
                r(
                    rect.x + rect.w - if small { 24. } else { 33. },
                    rect.y,
                    18.,
                    rect.h,
                ),
                false,
                p.muted,
            )
        };
        y = seg.y + seg.h + gap;
        if script {
            if !small {
                field_label(ui, x, y, width, "语言", "")
            }
            let rect = if small {
                r(right - 94., seg.y, 94., seg.h)
            } else {
                r(x, y + hint_h, width, 48.)
            };
            select(
                ui,
                rect,
                Button::Language,
                "code",
                &form.language.to_ascii_uppercase(),
            );
            if !small {
                y = rect.y + rect.h + gap
            }
        }
        let input = |ui: &mut Ui, rect: R, f: Field, hint: &str| {
            let current = edit.field == f;
            let focus = current && self.edit_focused && self.panel.is_none();
            ui.c.round(rect, 12., if focus { p.paper } else { surface });
            ui.c.stroke_round(
                rect,
                12.,
                if focus { p.accent } else { p.line },
                if focus { 1.5 } else { 0.9 },
            );
            let area = if f == Field::Content {
                if small {
                    rect.inset(if compact { 5. } else { 9. })
                } else {
                    r(
                        rect.x + 18.,
                        rect.y + 13.,
                        rect.w - 36.,
                        (rect.h - 26.).max(22.),
                    )
                }
            } else {
                let inset = if small { 9. } else { 18. };
                let h = (22. * ui.c.text_scale()).min((rect.h - 6.).max(22.));
                r(
                    rect.x + inset,
                    rect.mid().1 - h / 2.,
                    rect.w - 2. * inset,
                    h,
                )
            };
            let value = edit.field_text(f);
            if current {
                ui.inputs.edit = Some(area);
                ui.inputs.edit_tint = Some(if focus { p.paper } else { surface });
                if enabled {
                    ui.inputs.areas.push((Action::Edit, rect))
                }
            } else {
                if enabled {
                    ui.hit(action(Button::Field(f)), rect, 8.)
                }
                if !value.is_empty() {
                    let value: String = if f == Field::Content && (form.private || form.was_private)
                    {
                        "••••  ••••  ••••".into()
                    } else {
                        value.chars().take(700).collect()
                    };
                    let mono = f == Field::Content && script;
                    let em = if mono { 13.2 } else { 15. };
                    let scale = ui.c.text_scale().min((area.h / (em * 1.24)).max(1.));
                    let lines = if f == Field::Content {
                        (area.h / (em * 1.4 * scale)).clamp(1., 12.) as u8
                    } else {
                        1
                    };
                    ui.c.clip(area);
                    ui.c.field_preview(
                        area,
                        &value,
                        em * scale / ui.c.text_scale(),
                        p.ink,
                        mono,
                        lines,
                    );
                    ui.c.pop();
                }
            }
            if !focus && value.is_empty() && compact {
                ui.c.text(r(area.x, area.y, area.w, 22.), hint, 13., 400, p.muted)
            }
        };
        field_label(
            ui,
            x,
            y,
            width,
            "标题",
            if edit.file {
                "可选，默认使用文件名"
            } else if form.private {
                "可选，标题会公开显示"
            } else {
                "可选，默认取首行"
            },
        );
        input(
            ui,
            r(x, y + hint_h, width, row_h),
            Field::Title,
            if form.private {
                "可选标题（公开显示）"
            } else {
                "标题（可选）"
            },
        );
        y += hint_h + row_h + gap;
        let foot = b.y + h
            - if compact {
                38.
            } else if small {
                55.
            } else {
                66.
            };
        let toggle_h = if compact {
            30.
        } else if small {
            45.
        } else {
            60.
        };
        let meta_y = foot - gap - hint_h - row_h - if edit.file { 0. } else { toggle_h + gap };
        if editing_file {
            // The file identity above the fields remains read-only.
        } else if edit.file {
            ui.c.label(
                r(x, y + 3., width, meta_y - y - 3.),
                "保留原文件，另存一份到收藏夹。单个文件最多 200 MB。",
                13.,
                400,
                p.muted,
                false,
                2,
            )
        } else {
            let caption = if script {
                "命令或脚本内容"
            } else {
                "文字内容"
            };
            field_label(ui, x, y, width, caption, "");
            y += hint_h;
            input(
                ui,
                r(x, y, width, (meta_y - y - gap).max(31.)),
                Field::Content,
                caption,
            );
        }
        let half = (width - 12.) / 2.;
        field_label(ui, x, meta_y, half, "分类", "");
        field_label(ui, x + half + 12., meta_y, half, "标签", "逗号分隔");
        let category = self
            .records
            .view
            .categories
            .iter()
            .find(|v| v.id == form.category)
            .map(|v| v.name.as_str())
            .unwrap_or("不分类");
        select(
            ui,
            r(x, meta_y + hint_h, half, if small { row_h } else { 48. }),
            Button::FormCategory,
            "material:folder_outlined",
            category,
        );
        input(
            ui,
            r(x + half + 12., meta_y + hint_h, half, row_h),
            Field::Tags,
            "标签，逗号分隔",
        );
        if !edit.file {
            let tile_w = (width - 10.) * 0.5;
            for (i, (a, label, note, tween)) in [
                (Button::MarkPinned, "置顶显示", "固定在列表最上方", pinned),
                (
                    Button::MarkPrivate,
                    "敏感内容",
                    "正文加密，排除全局搜索",
                    sensitive,
                ),
            ]
            .into_iter()
            .enumerate()
            {
                let rect = r(
                    x + i as f32 * (tile_w + 10.),
                    foot - gap - toggle_h,
                    tile_w,
                    toggle_h,
                );
                ui.c.round(rect, 10., surface);
                ui.c.rim(rect, 9., p.line, 0.7);
                if enabled {
                    ui.hit(action(a), rect, 9.)
                }
                ui.c.text(
                    r(
                        rect.x + 9.,
                        rect.mid().1 - if compact { 11. } else { 20. },
                        half - 58.,
                        22.,
                    ),
                    label,
                    13.5,
                    600,
                    p.ink,
                );
                if !compact {
                    ui.c.text(
                        r(rect.x + 9., rect.mid().1 + 2., half - 57., 18.),
                        note,
                        11.5,
                        400,
                        p.muted,
                    )
                }
                settings::track(
                    ui,
                    r(rect.x + tile_w - 53., rect.mid().1 - 11., 40., 22.),
                    action(a),
                    tween.0,
                    enabled,
                );
            }
        }
        let save = r(
            right - if edit.file { 98. } else { 63. },
            foot + if compact {
                1.
            } else if small {
                5.
            } else {
                11.
            },
            if edit.file { 94. } else { 59. },
            if compact { 30. } else { 34. },
        );
        let cancel = r(save.x - 68., save.y, 68., save.h);
        if enabled {
            ui.hit(action(Button::Cancel), cancel, 8.);
        }
        ui.c.center(cancel, "取消", 14., 500, p.action);
        ui.c.round(save, 8., if enabled { p.accent } else { p.soft });
        if enabled {
            ui.hit(action(Button::Save), save, 8.);
        }
        ui.c.center(
            save,
            if edit.file && !editing_file {
                "选择并收藏"
            } else {
                "保存"
            },
            13.5,
            600,
            if enabled { 0xffffff } else { p.muted },
        );
        !edit.file && (pinned.1 || sensitive.1)
    }
}
