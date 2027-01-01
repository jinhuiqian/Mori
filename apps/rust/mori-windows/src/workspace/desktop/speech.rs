//! Descriptions for the existing tab order. Resolve a label only when the
//! user changes keyboard focus. No shadow copy of the on-screen controls.
use super::*;
impl App {
    pub fn field_name(&self) -> &'static str {
        if let Some(p) = &self.panel {
            if p.editing_rule() {
                return "固定待办内容";
            }
            if let Some(minutes) = p.clock_typing() {
                return if minutes {
                    "提醒分钟"
                } else {
                    "提醒小时"
                };
            }
            return if p.sensitive {
                "受保护的内容"
            } else {
                "编辑内容"
            };
        }
        if self.images() {
            return "搜索截图";
        }
        if self.editing_fav() {
            return self.records.field().name();
        }
        if self.file_mode() {
            return "搜索传输文件";
        }
        match self.route.page {
            Page::Todo if self.editing.is_some() => "编辑待办",
            Page::Todo => "添加待办",
            Page::Clipboard => "搜索剪贴板",
            Page::Favorites => "搜索收藏夹",
            Page::Disk => self.disk.field_name(),
            _ => "输入内容",
        }
    }
    pub fn spoken(&self, a: Action) -> String {
        use files::Button as FileButton;
        use history::Button as ImageButton;
        use records::Button as RecordButton;
        use settings::Button as SettingButton;
        use Action::*;
        match a {
            Edit => self.field_name(),
            Composer => "添加待办",
            Page(p) => ui::title(p).0,
            Choice(i) => {
                return self
                    .panel
                    .as_ref()
                    .map(|p| p.choice_name(i))
                    .unwrap_or_default()
            }
            ClosePanel => "关闭菜单",
            PanelBody => "菜单",
            Day(day) => {
                return format!(
                    "{}年{}月{}日{}{}",
                    self.selected.year,
                    self.selected.month,
                    day,
                    self.days
                        .get(day as usize)
                        .filter(|marks| marks.count > 0)
                        .map(|marks| format!(
                            "，{} 条待办{}",
                            marks.count,
                            if marks.incomplete {
                                ""
                            } else {
                                "，已全部完成"
                            }
                        ))
                        .unwrap_or_default(),
                    if self.calendar_drafts.has(crate::workspace::desktop::Day {
                        year: self.selected.year,
                        month: self.selected.month,
                        day
                    }) {
                        "，有草稿"
                    } else {
                        ""
                    }
                )
            }
            Month(n) => {
                if n < 0 {
                    "上个月"
                } else {
                    "下个月"
                }
            }
            Today => "今天",
            Toggle(i) | Options(i) | Revise(i) => {
                let Some(row) = self.items.get(i) else {
                    return String::new();
                };
                let name =
                    mori_workspace::markup::parse(row.text.lines().next().unwrap_or_default())
                        .plain();
                let verb = match a {
                    Toggle(_) => {
                        if row.done {
                            "取消完成"
                        } else {
                            "标记完成"
                        }
                    }
                    Options(_) => "待办选项",
                    _ if row.routine || row.repeated => "查看待办",
                    _ => "编辑待办",
                };
                return format!("{verb}，{}", name.chars().take(72).collect::<String>());
            }
            Format(true) => "项目符号列表",
            Format(false) => "加粗",
            Attach => "添加附件",
            StagedFiles => "管理待添加的附件",
            RemoveStaged(version, i) => {
                if version != self.draft_files.version {
                    return String::new();
                }
                let Some(name) = self.staged.get(i).map(|part| &part.name) else {
                    return String::new();
                };
                return format!("移除附件，{name}");
            }
            Insert('#') => "插入标签",
            Insert(_) => "插入关联人",
            Save => {
                if self.editing.is_some() {
                    "保存修改"
                } else {
                    "添加待办"
                }
            }
            Filter => {
                if self.hide_done {
                    "显示已完成"
                } else {
                    "隐藏已完成"
                }
            }
            PendingGroup(i) => ["全部未完成", "今天未完成", "已逾期", "之后"]
                .get(i as usize)
                .copied()
                .unwrap_or("未完成"),
            MorePending => "加载更多未完成事项",
            Postpone(Some(_)) => "顺延到今天",
            Postpone(None) => "将已加载的逾期事项顺延到今天",
            PendingDay(i) => {
                return self
                    .items
                    .get(i)
                    .map(|r| format!("查看 {} 的待办", r.day.iso()))
                    .unwrap_or_default()
            }
            Pending => {
                if self.pending {
                    "返回日期列表"
                } else {
                    "未完成清单"
                }
            }
            ClosePhoto => "关闭图片",
            ClearTime => "取消提醒",
            Dismiss => "取消识别结果",
            Remove => "删除待办",
            Cancel => "取消",
            Tools if self.is_records() => {
                if self.route.page == mori_workspace::Page::Favorites {
                    "收藏夹选项"
                } else {
                    "剪贴板选项"
                }
            }
            Tools => "管理固定待办",
            SetRoutine => "将草稿设为固定待办",
            Calendar => "选择日期",
            ManageLabels => "管理标签",
            NewLabel => "新标签",
            CreateLabel => "添加标签",
            UseLabel(i) => {
                return format!(
                    "添加标签 {}",
                    self.plan.labels.get(i).map_or("", String::as_str)
                )
            }
            ForgetLabel(i) => {
                return format!(
                    "删除标签 {}",
                    self.plan.labels.get(i).map_or("", String::as_str)
                )
            }
            TaskContext(_) => "待办菜单",
            TaskDetails(_) => "标签与关联人",
            TaskTime(_) => "安排时间",
            Checklist(i) => {
                if self.checklists.get(i).is_some_and(|c| c.expanded()) {
                    "收起检查清单"
                } else {
                    "展开检查清单"
                }
            }
            CheckItem(i, n) => {
                let Some(row) = self.items.get(i) else {
                    return String::new();
                };
                let Some(rule) = self.plan.rule(&row.id, row.day) else {
                    return String::new();
                };
                let Some((key, text)) = rule.checks.get(n) else {
                    return String::new();
                };
                let action = if self.plan.checked(&rule.target(row.day), key) {
                    "取消勾选"
                } else {
                    "勾选"
                };
                return format!("{action}，{text}");
            }
            Clock(button) => return button.label(),
            TaskCopy(i) => {
                if self.items.get(i).is_some_and(|item| {
                    self.copied_task
                        .as_ref()
                        .is_some_and(|(id, d)| *id == item.id && *d == item.day)
                }) {
                    "已复制"
                } else if self.picture_task(i).is_some() {
                    "复制图片"
                } else {
                    "复制内容"
                }
            }
            Labels(op) => match op {
                panel::LabelAction::Field(true) => "关联人",
                panel::LabelAction::Field(false) => "搜索标签",
                panel::LabelAction::Clear => "清空",
                panel::LabelAction::Add
                    if self.panel.as_ref().is_some_and(Panel::managing_labels) =>
                {
                    "新建标签"
                }
                panel::LabelAction::Add => "新建并选用标签",
                panel::LabelAction::Save => "保存",
                panel::LabelAction::Toggle(_) => "选择标签",
                panel::LabelAction::Forget(i) => {
                    return format!(
                        "删除标签 {}",
                        self.panel
                            .as_ref()
                            .map_or_else(String::new, |p| p.choice_name(i + 1))
                    )
                }
            },
            TaskReader(op) => op.label(),
            TaskFile(i, n) | TaskFileMenu(i, n) => {
                return self
                    .task_file(i, n)
                    .map_or_else(|| "附件".to_owned(), |f| format!("附件 {}", f.name))
            }
            Alarm if self.alarm_count > 1 => return format!("{} 条待处理提醒", self.alarm_count),
            Alarm => "提醒",
            ManageDevices => "管理设备",
            Switch(usize::MAX) => "我的手机",
            Switch(i) => return format!("切换设备，第 {} 项", i + 1),
            Cast => "手机投屏",
            Connect => "连接手机",
            TryLauncher => "打开快速启动，搜索应用、文件和收藏",
            Disconnect => "断开连接",
            Revoke => "移除手机",
            Live => "剪贴板同步",
            Theme(mode) => match mode {
                self::Theme::Dark => "深色",
                self::Theme::Light => "浅色",
                _ => "跟随系统",
            },
            Record(b) => match b {
                RecordButton::BatchFiles => "按选择顺序复制文件",
                RecordButton::Merge(_) if self.records.batch_size() == 1 => "复制所选文字",
                RecordButton::BatchDelete if self.records.references_only() => {
                    "移除所选收藏，保留原文件"
                }
                RecordButton::BatchDelete if self.route.page == mori_workspace::Page::Favorites => {
                    "删除所选收藏"
                }
                RecordButton::BatchDelete => "删除所选记录",
                RecordButton::Undo => "撤销删除",
                RecordButton::All => "全选或取消全选",
                RecordButton::Merge(_) if self.route.page == mori_workspace::Page::Favorites => {
                    "按选择顺序合并复制"
                }
                RecordButton::Merge(space) => {
                    if space {
                        "空格拼接"
                    } else {
                        "换行合并复制"
                    }
                }
                RecordButton::Expand(_) => "展开或收起全文",
                RecordButton::Detail(_) => "查看全文",
                RecordButton::Open(_) => "打开链接或显示文件",
                RecordButton::PickCategory => "选择分类",
                RecordButton::Shelf(1) => "置顶常用",
                RecordButton::Shelf(2) => "最近使用",
                RecordButton::Shelf(3) => "未分类",
                RecordButton::Shelf(_) => "全部收藏",
                RecordButton::AddCategory => "新建分类",
                RecordButton::Batch if self.route.page == mori_workspace::Page::Favorites => {
                    "多选收藏"
                }
                RecordButton::Batch => {
                    if self.records.batch() {
                        "退出多选"
                    } else {
                        "多选合并复制"
                    }
                }
                RecordButton::Reveal(i) => {
                    if self.records.index_revealed(i) {
                        "隐藏内容"
                    } else {
                        "显示敏感内容"
                    }
                }
                RecordButton::PrivateCopy(_) => "复制敏感内容",
                RecordButton::PrivatePin(i) => {
                    if self.records.private_pinned(i) {
                        "取消置顶"
                    } else {
                        "置顶"
                    }
                }
                RecordButton::SecretMenu(_) => "敏感内容选项",
                RecordButton::Cancel if self.records.batch() => "退出多选",
                RecordButton::Cancel => "取消",
                RecordButton::New => "添加收藏",
                RecordButton::Plain => "文字",
                RecordButton::File => "文件",
                RecordButton::Field(field) => field.name(),
                RecordButton::Language => "选择脚本语言",
                RecordButton::FormCategory => "选择收藏分类",
                RecordButton::MarkPinned => "置顶显示",
                RecordButton::MarkPrivate => "敏感内容，正文加密，排除全局搜索",
                RecordButton::PrivateEdit(_) => "编辑敏感收藏",
                RecordButton::PrivateDelete(_) => "删除敏感收藏",
                RecordButton::Script => "脚本",
                RecordButton::Clear => "清除搜索",
                RecordButton::Save => "保存收藏",
                RecordButton::Recording => "记录剪贴板",
                RecordButton::CategoryEdit(_) => "重命名分类",
                RecordButton::CategoryRemove(_) => "删除分类",
                RecordButton::ClipSettings => "记录设置",
                RecordButton::Sensitive => "记录敏感内容",
                RecordButton::Type(n) => return format!("内容类型，第 {} 项", n as usize + 1),
                RecordButton::Category(i) => return format!("分类，第 {} 项", i + 1),
                RecordButton::Edit(i) => return format!("编辑第 {} 项", i + 1),
                RecordButton::Select(i) => return format!("选择第 {} 项", i + 1),
                RecordButton::Relink(i) => return format!("重新定位第 {} 个文件", i + 1),
                RecordButton::Preview(i) => return format!("预览第 {} 个文件", i + 1),
                RecordButton::Send(i, _) => {
                    return format!("将第 {} 个文件发送到{}", i + 1, self.book.label())
                }
                RecordButton::More(i) | RecordButton::Context(i) => {
                    return format!("第 {} 项的菜单", i + 1)
                }
                RecordButton::Copy(i) => return format!("复制第 {} 项", i + 1),
                RecordButton::Delete(i) => return format!("删除第 {} 项", i + 1),
                RecordButton::Collect(i) => return format!("收藏第 {} 项", i + 1),
                RecordButton::Pin(i) => return format!("固定或取消固定第 {} 项", i + 1),
                RecordButton::Locate(i) => return format!("定位第 {} 项", i + 1),
            },
            Shots(b) => match b {
                ImageButton::Search => "搜索图片",
                ImageButton::Retention => "保存与清理说明",
                ImageButton::CopyPreview => "复制图片",
                ImageButton::ReadPreview => "提取文字",
                ImageButton::RetryPreview => "重新读取原图",
                ImageButton::FitPreview => "适应窗口",
                ImageButton::Switch => "切换截图历史",
                ImageButton::Keep(_) => "筛选保留的截图",
                ImageButton::Page(next) => {
                    if next {
                        "下一页"
                    } else {
                        "上一页"
                    }
                }
                ImageButton::View(n) => return format!("查看第 {} 张截图", n + 1),
                ImageButton::Menu(n) | ImageButton::More(n) => {
                    return format!("第 {} 张截图的选项", n + 1)
                }
                ImageButton::Copy(n) => return format!("复制第 {} 张截图", n + 1),
                ImageButton::Delete(n) => return format!("删除第 {} 张截图", n + 1),
                ImageButton::Clear => "清除搜索",
                ImageButton::HidePins => "隐藏贴图",
                ImageButton::ShowPins => "显示贴图",
            },
            Disk(b) => return self.disk.spoken(b),
            Preview(b) => b.name(),
            Files(b) => match b {
                FileButton::Page(true) => "文件",
                FileButton::Page(false) => "连接",
                FileButton::Inbox => "接收文件夹",
                FileButton::Queue => "查看传输队列",
                FileButton::CloseQueue => "收起传输面板",
                FileButton::Details(_) => "查看传输详情",
                FileButton::ClearFinished(_) => "清理当前结果中已送达或取消的发送记录",
                FileButton::RetryVisible(_) => "重试当前结果中的发送失败项",
                FileButton::Pick => "选择发送文件",
                FileButton::Clear => "清除搜索",
                FileButton::ClearType => "取消文件类型筛选",
                FileButton::Options => "筛选和排序",
                FileButton::Row(_) => "查看文件",
                FileButton::Open(_) => "打开文件",
                FileButton::Preview(_) => "快速预览",
                FileButton::Menu(_) | FileButton::Context(_) => "文件选项",
                FileButton::Grid => "切换列表和网格",
                FileButton::Search => {
                    if self.file_view.search {
                        "收起文件搜索"
                    } else {
                        "搜索文件"
                    }
                }
                FileButton::Retry(..) => "重新发送",
                FileButton::Cancel(..) => "取消传输",
                FileButton::Forget(..) => "删除传输记录",
                FileButton::Scope(i) => {
                    if i == 2 {
                        "发送记录"
                    } else {
                        "收到的文件"
                    }
                }
                FileButton::Album(pick) => {
                    return self
                        .peer
                        .as_ref()
                        .and_then(|peer| peer.gallery().map(|g| g.spoken(pick)))
                        .unwrap_or_else(|| "手机相册".into())
                }
            },
            Setting(b) => match b {
                SettingButton::Jump(i) => return settings::section_name(i).to_owned(),
                SettingButton::Login => "开机启动",
                SettingButton::Release => return self.preferences.release_label(),
                SettingButton::Codex => "同步 Codex 通知",
                SettingButton::Sound => "验证码提示音",
                SettingButton::Request => "请求权限",
                SettingButton::Privacy => "打开 Windows 通知设置",
                SettingButton::Selection => "划词翻译",
                SettingButton::RetrySelection => "重新启用划词翻译",
                SettingButton::LinkSetup => "查看手机连接和跨设备粘贴设置",
                SettingButton::SearchKey => "快速启动快捷键",
                SettingButton::CaptureKey(0) => "截图快捷键",
                SettingButton::CaptureKey(1) => "贴图快捷键",
                SettingButton::CaptureKey(_) => "找回贴图快捷键",
                SettingButton::ResetKeys => "截图、贴图和找回贴图恢复默认 F1、F3 和 F4",
                SettingButton::Background => "关闭后留在托盘",
                SettingButton::Brightness => {
                    let prefs = &self.preferences;
                    let value = prefs.light.value(prefs.run.panel_light).map_or(50, |(_, v)| v);
                    return format!("背景亮度，{value}%，用左右方向键调整");
                }
                SettingButton::Wallpaper(i) => {
                    let name = match i {
                        0 => "原色",
                        1 => "极光",
                        2 => "晚霞",
                        _ => return "添加自定义背景图片或 GIF".into(),
                    };
                    return format!(
                        "展开面板背景，{name}{}",
                        if i == self.preferences.run.wallpaper.kind {
                            "，已选中"
                        } else {
                            ""
                        }
                    );
                }
                SettingButton::Picture(id) | SettingButton::RemovePicture(id) => {
                    let gallery = &self.preferences.pictures;
                    let n = gallery.index(id).unwrap_or(0) + 1;
                    if matches!(b, SettingButton::RemovePicture(_)) {
                        return format!("移除自定义背景 {n}，保留原图");
                    }
                    let selected = gallery.selected(id, self.preferences.run.wallpaper.kind);
                    return format!("自定义背景 {n}{}", if selected { "，已选中" } else { "" });
                }
                SettingButton::Pick => "选择接收文件夹",
                SettingButton::Reset => "恢复默认目录",
                SettingButton::Open => "打开文件夹",
                SettingButton::Measure => "存储空间",
                SettingButton::StorageBack => "返回文件设置",
                SettingButton::ClearCopies => "清理临时副本",
                SettingButton::RefreshStorage => "刷新存储大小",
            },
        }
        .to_owned()
    }
}
