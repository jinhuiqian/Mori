use super::*;
use crate::workspace::desktop::library::Manage;

impl App {
    pub(super) fn category_picker(&mut self) {
        let mut p = Panel::new("选择分类");
        p.add("所有分类", |a, _| a.record_action(Button::Shelf(0)));
        if self.records.has_uncategorized() {
            p.add("未分类", |a, _| a.record_action(Button::Shelf(3)));
        }
        for cat in self.records.view.categories.clone() {
            p.add(cat.name, move |a, _| {
                if let Some(i) = a
                    .records
                    .view
                    .categories
                    .iter()
                    .position(|v| v.id == cat.id)
                {
                    a.record_action(Button::Category(i))
                }
            });
        }
        self.panel = Some(p);
    }
    pub(super) fn full_record(&mut self, text: String, target: Option<ClipTarget>) {
        let mut p = Panel::new("查看全文");
        p.sensitive = true;
        p.clip_target = target;
        p.text = Some(text);
        p.add("复制全文", |a, s| {
            a.intent = Some(Intent::Copy(s, false))
        });
        self.panel = Some(p)
    }
    fn manage(&mut self, cmd: Manage) {
        self.request_library(Op::Manage(cmd))
    }
    pub(super) fn new_category(&mut self) {
        self.category_editor(None)
    }
    pub(super) fn categories(&mut self) {
        let mut p = Panel::new("收藏分类");
        p.add("新建分类", |a, _| a.new_category());
        for cat in self.records.view.categories.clone() {
            let key = cat.id.clone();
            let name = cat.name.clone();
            p.add(name.clone(), move |a, _| {
                let mut p = Panel::new(name);
                p.add("查看分类", move |a, _| {
                    a.records.section = 0;
                    a.records.category = Some(key);
                    a.records.filter = 0;
                    a.records.scroll = 0.;
                    a.records.refresh()
                });
                let editing = cat.clone();
                p.add("重命名", move |a, _| a.category_editor(Some(editing)));
                p.add("删除分类", move |a, _| a.remove_category(cat));
                a.panel = Some(p);
            });
        }
        self.panel = Some(p)
    }
    pub(super) fn hidden_options(&mut self, i: usize) {
        let Some((id, title, stamp)) = self.records.view.hidden.get(i).cloned() else {
            return;
        };
        let fav = self.route.page == Page::Favorites;
        let a = self;
        let mut menu = Panel::new(title);
        let guard = ClipTarget::read(&a.records.view, i, true);
        menu.clip_target = guard.clone();
        if fav {
            let key = id.clone();
            menu.add("编辑", move |a, _| {
                a.request_library(Op::EditPrivate(key, stamp))
            });
        }
        let key = id.clone();
        menu.add(
            if a.records.index_revealed(i) {
                "隐藏内容"
            } else {
                "显示内容"
            },
            move |a, _| a.request_library(Op::Reveal(key, stamp)),
        );
        if fav {
            let key = id.clone();
            menu.add("取消敏感保护", move |a, _| {
                a.panel = Some(Panel::confirm(
                    "正文将以普通文本保存并可被搜索。",
                    "取消保护",
                    move |a| a.manage(Manage::Protect(key, stamp, false)),
                ))
            });
        }
        menu.add("删除", move |a, _| {
            let mut panel = Panel::confirm("删除这条敏感内容？", "删除", move |a| {
                if fav {
                    a.manage(Manage::RemovePrivate(id, stamp))
                } else {
                    a.defer_clips(vec![id])
                }
            });
            panel.clip_target = guard;
            a.panel = Some(panel);
        });
        a.panel = Some(menu);
    }
    pub(super) fn confirm_favorite_batch(&mut self) {
        let state = &self.records;
        if !state.batch || state.selected.is_empty() || state.saving || self.switching {
            return;
        }
        let mut copies = 0;
        let mut files = 0;
        let chosen = state
            .view
            .rows
            .iter()
            .filter(|v| state.selection_order.contains_key(&v.id))
            .map(|v| {
                if let Some(file) = &v.file {
                    files += 1;
                    copies += usize::from(file.managed);
                }
                (v.id.clone(), v.time)
            })
            .collect::<Vec<_>>();
        let count = chosen.len();
        if count != state.selected.len() {
            self.error = Some("收藏已更新，请重新选择。");
            return;
        }
        let owner = self.book.current.clone();
        let token = state.token;
        let references = files == count && copies == 0;
        let mut panel = Panel::confirm(
            format!(
                "{}选中的 {count} 项收藏？",
                if references { "移除" } else { "删除" }
            ),
            if references {
                "仅移除记录"
            } else {
                "删除"
            },
            move |a| {
                if a.book.current != owner
                    || a.route.page != Page::Favorites
                    || a.switching
                    || a.records.token != token
                    || !a.records.batch
                    || a.records.saving
                    || a.records.selected.len() != count
                    || !chosen
                        .iter()
                        .all(|(id, _)| a.records.selection_order.contains_key(id))
                {
                    a.error = Some("收藏已更新，请重新选择。");
                    return;
                }
                a.manage(Manage::Remove(chosen));
                a.records.batch_removing = a.records.writing;
            },
        );
        if copies > 0 {
            panel.description = Some(format!(
                "将同时删除收藏夹中的 {copies} 份文件副本，原文件保留。"
            ));
        } else if files > 0 {
            panel.description = Some("文件只会从收藏夹移除，原文件保留。".into());
        }
        self.panel = Some(panel);
    }

    pub(super) fn confirm_clip_batch(&mut self) {
        use mori_workspace::deletion::Subject;
        let selected = self.records.selected.clone();
        if self.route.page != Page::Clipboard
            || !self.records.batch
            || self.switching
            || selected.is_empty()
        {
            return;
        }
        let Some(versions) = selected
            .iter()
            .map(|id| self.records.view.versions.get(id).copied())
            .collect::<Option<Vec<_>>>()
        else {
            self.error = Some("记录已变化或已固定，请重新选择。");
            return;
        };
        let owner = self.book.current.clone();
        let scope = self.deletion_scope(Subject::Clips);
        let expected = scope.clone();
        let mut confirm = Panel::confirm(
            format!("删除选中的 {} 条记录？", selected.len()),
            "删除",
            move |a| {
                if a.route.page != Page::Clipboard
                    || a.switching
                    || !a.records.batch
                    || a.book.current != owner
                    || expected != a.deletion_scope(Subject::Clips)
                    || a.records.selected != selected
                    || a.records.saving
                    || selected.iter().zip(versions).any(|(id, version)| {
                        a.records.view.versions.get(id).copied() != Some(version)
                    })
                {
                    a.error = Some("剪贴板记录已更新，请重新选择。");
                    return;
                }
                a.defer_clips(selected)
            },
        );
        confirm.description = Some(scope);
        self.panel = Some(confirm)
    }
    pub(super) fn record_context(&mut self, i: usize) {
        self.build_menu(Some(i), true)
    }
    pub fn record_menu(&mut self, index: Option<usize>) {
        self.build_menu(index, false)
    }
    fn build_menu(&mut self, index: Option<usize>, full: bool) {
        let fav = self.route.page == Page::Favorites;
        let state = &self.records;
        if let Some(i) = index {
            let Some(row) = state.view.rows.get(i).cloned() else {
                return;
            };
            let id = row.id.clone();
            // The ellipsis and right-click share a file menu. Copy, send,
            // pin and preview already live on the row.
            let full = full && !(fav && row.file.is_some());
            let inline = |button| {
                self.controls
                    .areas
                    .iter()
                    .any(|(a, rect)| *a == Action::Record(button) && rect.h >= 9.)
            };
            let expanded = !fav && state.expanded.as_ref() == Some(&id);
            let plain_clip = !fav && row.file.is_none();
            let mut menu = Panel::new(if fav {
                row.title.as_ref()
            } else {
                "剪贴板记录"
            });
            let available = !state.file_missing(i);
            menu.clip_target = ClipTarget::read(&state.view, i, false);
            if available && (full && !plain_clip || expanded) {
                let key = id.clone();
                let version = row.time;
                menu.add(
                    if row.file.is_some() {
                        "复制文件"
                    } else if expanded {
                        "复制全文"
                    } else {
                        "复制"
                    },
                    move |a, _| {
                        if let Some(i) = a
                            .records
                            .view
                            .rows
                            .iter()
                            .position(|r| r.id == key && r.time == version)
                        {
                            a.intent = Some(Intent::CopyRecord(i))
                        } else {
                            a.error = Some("内容已变化，请重新选择。")
                        }
                    },
                );
            }
            if let Some(f) = row.file.clone().filter(|_| available) {
                if full
                    && f.path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(documents::previewable)
                {
                    let key = id.clone();
                    let time = row.time;
                    menu.add("预览文件", move |a, _| {
                        if let Some(i) = a
                            .records
                            .view
                            .rows
                            .iter()
                            .position(|r| r.id == key && r.time == time)
                        {
                            a.record_action(Button::Preview(i))
                        }
                    });
                }
                if !fav
                    && f.path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .is_some_and(documents::viewable)
                {
                    let path = f.path.clone();
                    menu.add("打开文件", move |a, _| {
                        a.intent = Some(Intent::File(path, false))
                    });
                }
                let stamp = row.time;
                let name = f.path.file_name().and_then(|v| v.to_str()).unwrap_or("");
                // Unpreviewable files already save or reveal on the row.
                if !fav || documents::viewable(name) || documents::previewable(name) {
                    let key = id.clone();
                    if f.managed {
                        let path = f.path.clone();
                        menu.add("另存为", move |a, _| {
                            a.save_favorite_copy(key, stamp, path)
                        });
                    } else {
                        menu.add("在文件夹中定位", move |a, _| {
                            if let Some(i) = a
                                .records
                                .view
                                .rows
                                .iter()
                                .position(|v| v.id == key && v.time == stamp)
                            {
                                a.record_action(Button::Locate(i))
                            } else {
                                a.error = Some("文件已变化，请重新选择。")
                            }
                        });
                    }
                }
                if let Some((ticket, label)) = self.image_recipient().filter(|_| full) {
                    let key = id.clone();
                    menu.add(format!("发送到{label}"), move |a, _| {
                        if let Some(i) = a
                            .records
                            .view
                            .rows
                            .iter()
                            .position(|v| v.id == key && v.time == stamp)
                        {
                            a.record_action(Button::Send(i, ticket))
                        } else {
                            a.error = Some("文件已变化，请重新选择。")
                        }
                    });
                }
            } else if row.file.is_none() {
                if (fav && full) || (!fav && !expanded && !inline(Button::Expand(i))) {
                    let target = menu.clip_target.clone();
                    let text = row.body.clone();
                    menu.add("查看全文", move |a, _| {
                        a.full_record(text.to_string(), target)
                    });
                }
                if !fav {
                    use mori_workspace::history::tools;
                    let formats = tools::available(&row.body);
                    for (format, label) in [
                        (tools::LINKS, "只复制链接"),
                        (tools::JOIN, "合并段内换行并复制"),
                        (tools::MARKDOWN, "复制为 Markdown 表格"),
                    ] {
                        if formats & format == 0 {
                            continue;
                        }
                        let (identity, version) = (row.id.clone(), row.time);
                        menu.add(label, move |a, _| {
                            let value = a
                                .records
                                .view
                                .rows
                                .iter()
                                .find(|v| {
                                    v.id == identity
                                        && v.time == version
                                        && a.route.page == Page::Clipboard
                                })
                                .and_then(|v| tools::transform(&v.body, format));
                            if let Some(body) = value {
                                a.intent = Some(Intent::Copy(body, false))
                            } else {
                                a.error = Some("记录已变化，请重新选择。")
                            }
                        })
                    }
                    if row.kind == Kind::Link && !inline(Button::Open(i)) {
                        let url = row.body.to_string();
                        menu.add("打开链接", move |a, _| {
                            a.intent = Some(Intent::Open(url, false))
                        })
                    }
                    if row.kind == Kind::Path && !inline(Button::Open(i)) {
                        let path = row.body.to_string();
                        menu.add("在文件夹中显示", move |a, _| {
                            a.intent = Some(Intent::Open(path, true))
                        })
                    }
                }
            }
            if (full || plain_clip) && !inline(Button::Pin(i)) {
                let key = id.clone();
                let stamp = row.time;
                menu.add(
                    if row.pinned { "取消置顶" } else { "置顶" },
                    move |a, _| {
                        if let Some(i) = a
                            .records
                            .view
                            .rows
                            .iter()
                            .position(|r| r.id == key && r.time == stamp)
                        {
                            a.record_action(Button::Pin(i))
                        } else {
                            a.error = Some("内容已变化，请重新选择。")
                        }
                    },
                );
            }
            if fav {
                let key = id.clone();
                let version = row.time;
                menu.add(
                    if row.file.is_some() {
                        "编辑收藏"
                    } else {
                        "编辑"
                    },
                    move |a, _| {
                        if let Some(idx) = a
                            .records
                            .view
                            .rows
                            .iter()
                            .position(|r| r.id == key && r.time == version)
                        {
                            a.record_action(Button::Edit(idx))
                        } else {
                            a.error = Some("收藏已变化，请重新选择。")
                        }
                    },
                )
            }
            if fav || !row.pinned && (full || plain_clip) && !inline(Button::Delete(i)) {
                let key = id.clone();
                let remove = if fav && row.file.is_some() {
                    "移除收藏"
                } else {
                    "删除"
                };
                menu.add(remove, move |a, _| {
                    if let Some(idx) = a
                        .records
                        .view
                        .rows
                        .iter()
                        .position(|r| r.id == key && r.time == row.time)
                    {
                        a.record_action(Button::Delete(idx))
                    } else {
                        a.error = Some(if fav {
                            "收藏已变化，请重新选择。"
                        } else {
                            "记录已变化，请重新选择。"
                        })
                    }
                });
            }
            self.panel = Some(menu);
            return;
        }
        let mut p = Panel::new(if fav { "收藏夹" } else { "剪贴板" });
        if state.batch {
            return;
        }
        if fav {
            for (name, copy) in [("收藏文件副本", true), ("收藏文件位置", false)] {
                let cat = state.category.clone().unwrap_or_default();
                p.add(name, move |a, _| {
                    a.pick(true, move |a, paths| {
                        a.manage(Manage::Add(paths, copy, cat))
                    })
                });
            }
            p.add("管理分类", |a, _| a.categories());
            p.add("导入收藏备份", |a, _| {
                a.pick(false, |a, paths| a.manage(Manage::Import(paths[0].clone())))
            });
            p.add("导出文字与脚本备份", |a, _| {
                a.save_copy("Mori-收藏夹.json".into(), |a, target| {
                    a.manage(Manage::Export(target))
                })
            });
        } else {
            let label = if state.show_settings {
                "收起记录设置"
            } else {
                "记录设置"
            };
            p.add(label, |a, _| a.record_action(Button::ClipSettings));
            if state.pending_delete.is_empty() {
                p.add("清空历史", |a, _| {
                    let expected = a.records.view.history_stamp;
                    let device = a.book.current.clone();
                    let subject = mori_workspace::deletion::Subject::AllClips;
                    let scope = a.deletion_scope(subject);
                    let approved = scope.clone();
                    let mut p =
                        Panel::confirm("清空剪贴板历史？", "清空历史", move |a| {
                            if a.route.page == Page::Clipboard
                                && !a.switching
                                && a.book.current == device
                                && a.deletion_scope(subject) == approved
                            {
                                a.request_library(Op::Clear(expected))
                            } else {
                                a.error = Some("同步范围已变化，请重新确认清空。");
                            }
                        });
                    p.description = Some(scope);
                    a.panel = Some(p)
                });
            }
        }
        self.panel = Some(p)
    }
}
impl Records {
    pub(super) fn end_batch(&mut self) {
        self.batch = false;
        self.selected.clear();
        self.selection_order = Default::default();
        self.batch_viewport = None;
        self.selected_files = 0;
        self.unavailable_files = Default::default();
        self.selected_references = 0;
        self.build_slots();
    }
}
