use super::*;

impl App {
    pub fn disk_action(&mut self, action: Button) {
        use Button::*;
        if self.route.page != Page::Disk || self.disk.writing() {
            return;
        }
        self.error = None;
        let d = &mut self.disk;
        match action {
            Tab(v) => d.switch(v),
            Lens if d.tree.is_some() => {
                let mut p = Panel::new("占用视图");
                for (view, name) in [
                    (View::Map, "占用图"),
                    (View::Large, "大文件"),
                    (View::Duplicates, "重复文件"),
                ] {
                    p.add(
                        if d.view == view {
                            format!("✓ {name}")
                        } else {
                            name.into()
                        },
                        move |app, _| app.disk.switch(view),
                    )
                }
                self.panel = Some(p)
            }
            Clear if d.view == View::Large => {
                d.tiles.filter.clear();
                d.tiles.apply();
                d.refresh();
            }
            Clear if d.at_map() || d.sampling_map() => {
                d.tiles.filter.clear();
                d.submit()
            }
            Kind(k) if d.view == View::Large && k < lenses::LARGE_KINDS.len() => {
                if d.large_kind != k {
                    d.large_kind = k;
                    d.refresh();
                }
            }
            OldOnly if d.view == View::Large => {
                d.large_old_only = !d.large_old_only;
                d.refresh();
            }
            Drive(i) => {
                if let Some(volume) = d.drives.get(i).cloned() {
                    if d.revisit(&volume) {
                        if d.view != View::Map {
                            d.switch(View::Map);
                        }
                    } else {
                        d.select(volume);
                    }
                }
            }
            PickFolder => self.intent = Some(Intent::DiskFolder),
            Root => {
                let mut p = Panel::new("选择扫描位置");
                for volume in d.drives.iter().cloned() {
                    let active = d.volume.as_ref().is_some_and(|v| v.path == volume.path);
                    p.add(
                        format!(
                            "{}{}   可用 {}",
                            if active { "✓  " } else { "" },
                            volume.title(),
                            view::bytes(volume.free)
                        ),
                        move |a, _| {
                            if a.disk.revisit(&volume) {
                                if a.disk.view != View::Map {
                                    a.disk.switch(View::Map);
                                }
                                return;
                            }
                            a.disk.select(volume);
                        },
                    );
                }
                p.add("选择文件夹…", |a, _| {
                    a.intent = Some(Intent::DiskFolder)
                });
                self.panel = Some(p);
            }
            Scan if d.volume.is_none() => d.enter(),
            Scan => d.scan_requested(),
            Pause => {
                if let Some(job) = d
                    .running
                    .as_ref()
                    .filter(|j| matches!(j.task, Task::Scan | Task::Hash))
                {
                    let mut paused = job.work.paused.lock().unwrap();
                    *paused = !*paused;
                    if !*paused {
                        job.work.resume.notify_all()
                    }
                }
            }
            Stop => {
                if let Some(job) = &d.running {
                    job.work.keep_partial.store(true, Ordering::Release);
                    job.work.stop()
                }
            }
            Tile(g, id) | Rank(g, id) if d.at_map() && g == d.tiles.revision => {
                if let Some(tree) = &d.tree {
                    let tile_click = matches!(action, Tile(..));
                    d.tiles.select(tree, id, tile_click);
                    if tile_click
                        && d.tiles.expanded.last() == Some(&id)
                        && !d.removable(id)
                    {
                        // Expanding a non-removable top-level shell folder immediately
                        // links the left ranking to its children.
                        d.tiles.selected = None;
                        d.scroll = 0.;
                    }
                    d.message.clear();
                }
            }
            CollapseScope if d.at_map() => {
                d.tiles.collapse_scope();
                d.scroll = 0.;
                d.message.clear();
            }
            RecycleBin => self.intent = Some(Intent::System("shell:RecycleBinFolder")),
            TileOptions(g, id) if g == d.tiles.revision && d.at_map() => {
                if let Some(tree) = &d.tree {
                    if id < tree.nodes.len() {
                        let file = tree.file(id);
                        let target = d.removable(id).then(|| Target::new(tree, id, None));
                        self.disk_file(file, Some(id), target);
                    }
                }
            }
            Unknown => {
                d.message = "含系统元数据或未完整读取区域。".into()
            }
            BackToRank => {
                d.tiles.selected = None;
                d.message.clear();
            }
            Node(g, i, op) if g == d.tiles.revision && d.at_map() => {
                let Some(tree) = &d.tree else {
                    return;
                };
                if i >= tree.nodes.len() {
                    return;
                }
                let file = tree.file(i);
                match op {
                    NodeOp::Recycle if d.removable(i) => {
                        let target = Target::new(tree, i, None);
                        self.confirm_recycle(vec![target]);
                    }
                    NodeOp::Reveal => self.intent = Some(Intent::File(file.path, true)),
                    _ => {}
                }
            }
            ShowRow(g, i) if g == d.generation && d.lens_open() => {
                if let Some(id) = d.rows.get(i).and_then(|r| d.grid_node(r)) {
                    let tree = d.tree.as_ref().unwrap();
                    self.intent = Some(Intent::File(tree.path(id), true));
                }
            }
            PreviewRow(g, i) if g == d.generation && d.lens_open() => {
                if let Some(id) = d.rows.get(i).and_then(|r| d.grid_node(r)) {
                    let tree = d.tree.as_ref().unwrap();
                    let file = tree.file(id);
                    let name = file.label();
                    if !file.dir && (documents::previewable(&name) || documents::video(&name)) {
                        self.inspect(
                            inspector::Origin::Disk(g, id),
                            file.path,
                            name,
                            file.stamp.size,
                            None,
                        );
                    } else if !file.dir && documents::viewable(&name) {
                        self.intent = Some(Intent::File(file.path, false));
                    }
                }
            }
            RowRecycle(g, i) if g == d.generation && d.lens_open() => {
                if let Some(target) = d.rows.get(i).and_then(|r| d.candidate(r)) {
                    self.confirm_recycle(vec![target]);
                }
            }
            Recheck if d.lens_open() => d.refresh(),
            Row(g, i) if g == d.generation => {
                if let Some(row) = d.rows.get(i) {
                    if let Some(file) = d.file(row) {
                        let id = d.grid_node(row);
                        let target = d.candidate(row);
                        self.disk_file(file, id, target)
                    }
                }
            }
            _ => {}
        }
        self.controls.areas.clear();
        self.controls.hot = None;
        self.controls.down = None;
    }
    pub fn select_folder(&mut self, path: PathBuf) {
        if self.route.page != Page::Disk || self.disk.writing() {
            return;
        }
        if !scan::plain_path(&path) || !path.is_dir() || !path.is_absolute() {
            self.error = Some("请选择本地文件夹。");
            return;
        }
        if let Some(volume) = Volume::read(path) {
            if self.disk.revisit(&volume) {
                return;
            }
            self.disk.select(volume);
            self.disk.scan()
        } else {
            self.error = Some("无法读取文件夹所在磁盘。")
        }
    }
    fn disk_file(&mut self, file: FileRef, node: Option<usize>, target: Option<Target>) {
        let mut p = Panel::new(file.label());
        let path = file.path.clone();
        let name = file.label();
        if file.dir {
            let dir = path.clone();
            p.add("打开文件夹", move |a, _| {
                a.intent = Some(Intent::Folder(dir))
            });
        } else {
            if let Some(id) = node.filter(|_| documents::previewable(&name) || documents::video(&name)) {
                let g = self.disk.generation;
                let preview_path = path.clone();
                let preview_name = name.clone();
                let size = file.stamp.size;
                p.add("快速预览", move |a, _| {
                    a.inspect(inspector::Origin::Disk(g, id), preview_path, preview_name, size, None);
                });
            }
            if documents::viewable(&name) {
                let f = path.clone();
                p.add("打开文件", move |a, _| {
                    a.intent = Some(Intent::File(f, false))
                })
            }
        }
        let reveal = path.clone();
        p.add("在文件夹中显示", move |a, _| {
            a.intent = Some(Intent::File(reveal, true))
        });
        if let Some(t) = target {
            p.add("移入回收站", move |a, _| a.confirm_recycle(vec![t]));
        }
        self.panel = Some(p);
    }
    pub(super) fn confirm_recycle(&mut self, targets: Vec<Target>) {
        if targets.is_empty() {
            return;
        }
        let (Some(policy), Some(tree)) = (self.disk.policy.clone(), self.disk.tree.as_ref()) else {
            return;
        };
        let generation = self.disk.generation;
        let allocated = targets.iter().fold(0u64, |n, t| n.saturating_add(t.allocated));
        let title = if targets.len() == 1 {
            format!("移入回收站 · 释放 {}", view::bytes(allocated))
        } else {
            format!("将 {} 项移入回收站 · 释放 {}", targets.len(), view::bytes(allocated))
        };
        let (banner, caution, footer, entries, reveal) = if targets.len() == 1 {
            let report = safety::assess(tree, &targets[0], planner::now());
            (
                report.banner,
                report.caution,
                report.footer,
                report.details,
                Some(targets[0].file.path.clone()),
            )
        } else {
            let entries = targets
                .iter()
                .map(|t| {
                    (
                        format!("{} · {}", t.file.label(), view::bytes(t.allocated)),
                        t.file.path.to_string_lossy().into_owned(),
                    )
                })
                .collect();
            (
                "✓ 清理前会重新核对文件状态，内容有变化时自动跳过".to_owned(),
                false,
                format!("将移入 Windows 回收站（随时可还原）· 释放 {}", view::bytes(allocated)),
                entries,
                None,
            )
        };
        self.panel = Some(Panel::recycle(
            title,
            banner,
            caution,
            footer,
            entries,
            reveal,
            move |a| {
                if a.route.page != Page::Disk || a.disk.generation != generation {
                    return;
                }
                let Some(tree) = a.disk.tree.clone() else { return };
                a.disk.start(Task::Recycle, move |work| {
                    Ok(Output::Recycled(policy::recycle(targets, &policy, work, &tree)))
                });
            },
        ))
    }
}
