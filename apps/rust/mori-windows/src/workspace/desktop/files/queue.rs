//! Send-history actions use the displayed journal identity, never a later
//! search result. Progress may advance without invalidating unrelated rows.
use super::view::Button;
use super::*;
pub(super) const CHANGED: &str = "传输记录已变化，请重新确认。";

impl Job {
    pub(super) fn can_retry(&self) -> bool {
        !self.inbound && self.state == State::Failed && hash(&self.hash)
    }
    pub(super) fn finished(&self) -> bool {
        !self.inbound && matches!(self.state, State::Cancelled | State::Delivered)
    }
    fn in_queue(&self) -> bool {
        !self.finished() && self.state != State::Received && self.state != State::Cancelled
    }
    pub(super) fn color(&self, p: Colors) -> u32 {
        match self.state {
            State::Sending | State::Incoming => p.action,
            State::Waiting | State::Interrupted => {
                if p.dark {
                    0xffbe80
                } else {
                    0x925000
                }
            }
            State::Failed => p.danger,
            State::Delivered | State::Received => {
                if p.dark {
                    0x69dfb3
                } else {
                    0x16704b
                }
            }
            _ => p.muted,
        }
    }
    pub(super) fn active_network(&self) -> bool {
        matches!(
            self.state,
            State::Queued | State::Sending | State::Waiting | State::Incoming | State::Interrupted
        )
    }
    pub(super) fn visible_status(&self, online: bool, can_send: bool) -> String {
        if self.state == State::Failed {
            if let Some(reason) = self.failure {
                return match reason {
                    Failure::Space if self.inbound => "电脑空间不足",
                    Failure::Space => "手机空间不足",
                    Failure::Hash => "校验失败",
                    Failure::Source => "副本不可用",
                    Failure::Access => "无法保存",
                    Failure::TooLarge => "文件过大",
                }
                .into();
            }
        }
        if !online && self.active_network() {
            (if !can_send {
                "传输暂停"
            } else if self.state == State::Waiting {
                "等待手机确认"
            } else if self.state == State::Queued {
                "连接后发送"
            } else {
                "等待续传"
            })
            .into()
        } else {
            self.label()
        }
    }
    fn note(&self, online: bool, can_send: bool) -> &'static str {
        if !online && self.active_network() {
            if !can_send {
                "恢复同步后继续传输。"
            } else if self.state == State::Waiting {
                "文件已发出，重连后会自动核对手机是否已保存。"
            } else {
                "手机连接后自动继续传输。"
            }
        } else {
            self.explanation()
        }
    }
    fn explanation(&self) -> &'static str {
        match self.state {
            State::Preparing => "正在准备文件，完成后开始发送。",
            State::Queued => "前面的文件传完后自动发送。",
            State::Sending => "文件传完后，手机会确认保存结果。",
            State::Incoming if self.done.get() >= self.size => "文件已收齐，正在校验并保存。",
            State::Incoming => "文件收齐后会自动校验。",
            State::Waiting => "文件已传完，等待手机确认保存。",
            State::Delivered => "已收到对方的保存确认。",
            State::Received => "文件已保存到本机。",
            State::Cancelled => "传输已取消。对方已保存的文件不会被撤回。",
            State::Interrupted => "连接恢复后会自动续传。",
            State::Failed if self.failure.is_some() => match self.failure.unwrap() {
                Failure::Space if self.inbound => "请清理电脑空间，再从手机重试。",
                Failure::Space => "请清理手机空间，再重试发送。",
                Failure::Hash => "文件校验失败，请重新传输。",
                Failure::Source => "发送副本不可用，请重新选择原文件。",
                Failure::Access => "接收设备无法保存文件，请检查文件夹权限。",
                Failure::TooLarge => "文件超过接收设备的大小限制。",
            },
            State::Failed if self.can_retry() => "本机副本已保留，检查连接和可用空间后重试。",
            State::Failed if self.inbound => "接收未完成，请在手机上重新发送。",
            State::Failed => "请检查原文件后重新选择发送。",
        }
    }
}

impl Hub {
    pub(super) fn edit_visible(&self, keys: Vec<(String, String)>, retry: bool) -> Result<()> {
        if keys.is_empty() {
            return Err(CHANGED);
        }
        let keys = keys
            .into_iter()
            .collect::<std::collections::HashMap<_, _>>();
        let eligible = |job: &Job| {
            keys.get(&job.id) == Some(&job.wire)
                && if retry {
                    job.can_retry()
                } else {
                    job.finished()
                }
        };
        let selected = {
            let data = self.snapshot()?;
            data.jobs
                .iter()
                .filter(|j| eligible(j))
                .cloned()
                .collect::<Vec<_>>()
        };
        if selected.len() != keys.len() {
            return Err(CHANGED);
        }
        if retry {
            // Never hash a large file while holding the lock used by paint.
            for j in &selected {
                if self.retired.load(Ordering::Acquire) {
                    return Err(CHANGED);
                }
                let path = self.path(j);
                if !documents::regular(&path)
                    || path.parent().is_none_or(Path::is_symlink)
                    || fs::metadata(&path).map_or(true, |m| m.len() != j.size)
                    || !protocol::digest_file(&path, j.size)?.eq_ignore_ascii_case(&j.hash)
                {
                    return Err("副本已变化，请检查失败的文件后重试。");
                }
            }
        }
        self.commit(|jobs| {
            if jobs.iter().filter(|j| eligible(j)).count() != keys.len() {
                return Err(CHANGED);
            }
            if retry {
                let batch = activity::batch_id();
                for j in jobs.iter_mut().filter(|j| eligible(j)) {
                    j.requeue(batch)?;
                }
            } else {
                jobs.retain(|j| !eligible(j))
            }
            Ok(())
        })?;
        if !retry {
            self.cleanup_sent(&selected);
        }
        Ok(())
    }
}

#[cfg(test)]
impl Hub {
    pub(in super::super) fn seed_inbox(&self) {
        // Keep one real path for the menu test, and one absent archive to
        // exercise recovery. All fixtures are isolated from user folders.
        assert!(self.root.starts_with(std::env::temp_dir()));
        let folder = self.root.join("Received");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("季度报表.xlsx"), b"fixture").unwrap();
        let mut data = self.data.lock().unwrap();
        let journal = Arc::make_mut(&mut *data);
        for (n, name) in [
            "海边的午后.png",
            "周末记录.mp4",
            "项目说明.pdf",
            "季度报表.xlsx",
            "会议纪要.docx",
            "交付素材.zip",
        ]
        .into_iter()
        .enumerate()
        {
            let id = format!("{:032x}", n + 1);
            let size = (n as u64 + 1) * 200 * 1024;
            journal.jobs.push(Job {
                id: id.clone(),
                wire: id,
                retry_of: None,
                cancel_confirmed: false,
                hash: "ab".repeat(32),
                name: name.into(),
                size,
                done: size.into(),
                at: 1797076800000 - n as i64 * 86400000,
                inbound: true,
                camera: false,
                state: State::Received,
                batch: 0,
                observed: None,
                failure: None,
                target: name.into(),
                folder: None,
            });
        }
        journal.version += 1;
    }
    pub(in super::super) fn incomplete_inbox(&self) {
        let mut data = self.data.lock().unwrap();
        let journal = Arc::make_mut(&mut *data);
        for (job, state) in
            journal
                .jobs
                .iter_mut()
                .take(3)
                .zip([State::Incoming, State::Cancelled, State::Failed])
        {
            job.state = state;
            job.done.set(0);
        }
        journal.version += 1;
    }
    pub(in super::super) fn seed_collision(&self) {
        let mut data = self.data.lock().unwrap();
        let journal = Arc::make_mut(&mut *data);
        let mut incoming = journal.jobs[3].clone();
        incoming.id = format!("{:032x}", 77);
        incoming.wire = incoming.id.clone();
        incoming.target = "季度报表 (2).xlsx".into();
        journal.jobs.insert(0, incoming);
        journal.version += 1;
    }
    pub(in super::super) fn seed_activity(&self) -> u64 {
        let mut data = self.data.lock().unwrap();
        let journal = Arc::make_mut(&mut *data);
        for (n, (name, state, progress)) in [
            ("旅行视频.mp4", State::Sending, 64),
            ("设计素材.zip", State::Waiting, 100),
            ("项目说明.pdf", State::Failed, 0),
            ("会议记录.txt", State::Delivered, 100),
            ("周末照片.jpg", State::Interrupted, 0),
        ]
        .into_iter()
        .enumerate()
        {
            let size = if n == 0 { 281018368 } else { 12582912 };
            let id = format!("{:032x}", n + 1);
            journal.jobs.push(Job {
                id: id.clone(),
                wire: id,
                retry_of: None,
                cancel_confirmed: false,
                hash: "ab".repeat(32),
                name: name.into(),
                size,
                done: (size * progress / 100u64).into(),
                at: planner::now() - n as i64 * 60000,
                inbound: false,
                camera: false,
                state,
                batch: 0,
                observed: None,
                failure: (state == State::Failed).then_some(Failure::Space),
                target: String::new(),
                folder: None,
            });
        }
        journal.version += 1;
        journal.version
    }
}
#[test]
fn journal_view_stays_readable_and_isolated_while_an_update_is_in_flight() {
    let root = std::env::temp_dir().join(format!("mori-journal-view-{}", draft::id().unwrap()));
    fs::create_dir_all(&root).unwrap();
    let hub = Hub::load(&root).unwrap();
    hub.seed_activity();
    let first = hub.snapshot().unwrap();
    let key = first.jobs[0].id.clone();
    hub.progress(&key, &first.jobs[0].wire, State::Sending, 143)
        .unwrap();
    assert_eq!(first.jobs[0].done.get(), 143);
    let aborted: Result<()> = hub.commit(|jobs| {
        jobs[0].done.set(0);
        jobs[0].state = State::Failed;
        let before = hub
            .data
            .try_lock()
            .expect("view lock must remain available");
        assert_eq!(before.jobs[0].state, State::Sending);
        assert_eq!(before.jobs[0].done.get(), 143);
        Err(INVALID)
    });
    assert!(aborted.is_err());
    assert!(Arc::ptr_eq(&first, &hub.snapshot().unwrap()));
    hub.commit(|jobs| {
        jobs[0].state = State::Delivered;
        Ok(())
    })
    .unwrap();
    let next = hub.snapshot().unwrap();
    assert_eq!(first.jobs[0].state, State::Sending);
    assert_eq!(next.jobs[0].state, State::Delivered);
    assert_ne!(first.version, next.version);
    assert!(hub
        .progress(&key, &first.jobs[0].wire, State::Sending, 200)
        .is_err());
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn transfer_batches_respect_filters_and_reject_a_new_attempt() {
    let root = std::env::temp_dir().join(format!("mori-files-batch-{}", draft::id().unwrap()));
    fs::create_dir_all(&root).unwrap();
    let hub = Hub::load(&root).unwrap();
    for name in ["a.txt", "b.txt", "c.txt", "d.txt", "e.txt"] {
        let path = root.join(name);
        fs::write(&path, name).unwrap();
        hub.prepare(&path).unwrap();
    }
    let tasks = hub
        .commit(|jobs| {
            for (j, state) in jobs.iter_mut().zip([
                State::Failed,
                State::Failed,
                State::Delivered,
                State::Cancelled,
                State::Sending,
            ]) {
                j.state = state
            }
            Ok(jobs.clone())
        })
        .unwrap();
    let ticket = |i: usize| (tasks[i].id.clone(), tasks[i].wire.clone());
    let read = || hub.data.lock().unwrap().jobs.clone();
    assert_eq!(Failure::reported("file_space"), Some(Failure::Space));
    let mut blocked = tasks[0].clone();
    blocked.failure = Some(Failure::Space);
    assert_eq!(blocked.visible_status(true, true), "手机空间不足");
    blocked.inbound = true;
    assert_eq!(blocked.visible_status(true, true), "电脑空间不足");
    assert_eq!(Failure::reported("remote free text"), None);
    let mut sample = tasks[4].clone();
    sample.size = 281018368;
    sample.done.set(sample.size * 64 / 100);
    assert_eq!(sample.label(), "发送中  64%");
    let mut queue = Queue::default();
    let mut waiting = tasks[4].clone();
    waiting.state = State::Waiting;
    assert_eq!(waiting.visible_status(false, true), "等待手机确认");
    assert_eq!(waiting.visible_status(false, false), "传输暂停");
    waiting.state = State::Incoming;
    waiting.inbound = true;
    waiting.done = waiting.size.into();
    assert_eq!(waiting.label(), "正在保存");
    let mut combined = (*hub.snapshot().unwrap()).clone();
    combined.jobs.push(waiting);
    queue.refresh(&combined, &[5], false, false);
    assert_eq!(queue.indices, vec![5]);
    queue.refresh(&hub.data.lock().unwrap(), &[0, 2], true, true);
    assert_eq!(
        (queue.retryable, queue.finished, queue.indices),
        (1, 1, vec![0])
    );
    hub.edit(Edit::RetryVisible(vec![ticket(0)])).unwrap();
    assert_eq!(read()[0].state, State::Queued);
    assert_eq!(read()[1].state, State::Failed);
    assert_ne!(read()[0].wire, tasks[0].wire);
    assert_eq!(read()[0].retry_of.as_ref(), Some(&tasks[0].wire));
    assert!(hub
        .edit(Edit::RetryVisible(vec![ticket(0), ticket(1)]))
        .is_err());
    assert_eq!(read()[1].state, State::Failed);
    assert!(hub
        .edit(Edit::ClearFinished(vec![ticket(2), ticket(4)]))
        .is_err());
    assert!(hub.path(&tasks[2]).exists());
    hub.edit(Edit::ClearFinished(vec![ticket(2)])).unwrap();
    assert!(!hub.path(&tasks[2]).exists());
    assert!(hub.path(&tasks[3]).exists());
    assert!(hub.path(&tasks[4]).exists());
    assert!(root.join(&tasks[2].name).exists());
    assert_eq!(read().len(), 4);
    let other = hub.path(&tasks[3]);
    fs::write(&other, b"other").unwrap();
    hub.edit(Edit::ClearFinished(vec![ticket(3)])).unwrap();
    assert_eq!(fs::read(other).unwrap(), b"other");
    drop(hub);
    fs::remove_dir_all(root).unwrap();
}

#[derive(Default)]
pub(super) struct Queue {
    pub expanded: bool,
    pub detail: Option<u128>,
    pub scroll: f32,
    reveal_detail: bool,
    indices: Vec<usize>,
    pub retryable: usize,
    pub finished: usize,
    summary: String,
    failed: usize,
}
impl Queue {
    pub fn refresh(&mut self, data: &Journal, visible: &[usize], sent: bool, filtered: bool) {
        self.retryable = 0;
        self.finished = 0;
        self.indices.clear();
        self.failed = 0;
        // Both history and queue have the same direction, search and sort.
        // Reuse the projected indices instead of allocating a second set.
        let mut totals = [0; 6];
        for &i in visible {
            let job = &data.jobs[i];
            if job.inbound == sent {
                continue;
            }
            if sent {
                self.retryable += usize::from(job.can_retry());
                self.finished += usize::from(job.finished());
            }
            if !job.in_queue() {
                continue;
            }
            self.indices.push(i);
            match job.state {
                State::Sending => totals[0] += 1,
                State::Incoming => totals[1] += 1,
                State::Waiting => totals[2] += 1,
                State::Preparing => totals[3] += 1,
                State::Queued => totals[4] += 1,
                State::Interrupted => totals[5] += 1,
                State::Failed => self.failed += 1,
                _ => {}
            }
        }
        self.summary = [
            "发送中",
            "接收中",
            "等待手机确认",
            "准备中",
            "排队",
            "待恢复",
        ]
        .into_iter()
        .zip(totals)
        .filter(|(_, n)| *n > 0)
        .map(|(label, n)| format!("{label} {n}"))
        .collect::<Vec<_>>()
        .join(" · ");
        if self.summary.is_empty() && self.failed > 0 {
            self.summary = "传输队列".into()
        }
        if self.expanded && self.indices.is_empty() && !filtered {
            self.close();
        }
        if self.detail.is_some_and(|id| {
            !visible.iter().any(|&i| {
                let j = &data.jobs[i];
                j.inbound != sent
                    && (!self.expanded || j.in_queue())
                    && u128::from_str_radix(&j.id, 16) == Ok(id)
            })
        }) {
            self.detail = None
        }
    }
    pub fn close(&mut self) {
        self.scroll = 0.;
        self.reveal_detail = false;
        self.expanded = false;
        self.detail = None;
    }
    pub fn toggle_detail(&mut self, id: u128) {
        self.detail = (self.detail != Some(id)).then_some(id);
        self.reveal_detail = self.detail.is_some();
    }

    /// The queue owns the list viewport while expanded. There is only one
    /// scroll position, one progress meter and one cancel target per file.
    fn draw_list(
        &mut self,
        ui: &mut Ui,
        area: R,
        data: &Journal,
        enabled: bool,
        can_send: bool,
        online: bool,
    ) {
        let p = ui.p;
        let scale = ui.c.text_scale().min(2.);
        let end = area.x + area.w;
        let header = (22. * scale + 15.).max(42.);
        let close = r(end - 36., area.y + (header - 36.) / 2., 36., 36.);
        ui.hit(
            Action::Files(Button::CloseQueue),
            r(area.x, area.y, area.w, header),
            8.,
        );
        ui.c.material(
            "expand_less_rounded",
            close.mid().0,
            close.mid().1,
            17.,
            p.muted,
        );
        let mut cap = close.x - 5.;
        if self.retryable > 1 && can_send && area.w > 280. {
            let w = ui.c.measure("全部重试", 13., 500) + 24.;
            let b = r(cap - w, area.y, w, header);
            if enabled {
                ui.hit(Action::Files(Button::RetryVisible(data.version)), b, 8.)
            }
            ui.c.center(b, "全部重试", 13., 500, p.action);
            cap -= w;
        }
        ui.c.text(
            r(area.x + 6., area.y, cap - area.x - 12., header),
            &format!("传输队列 · {} 项", self.indices.len()),
            14.,
            600,
            p.ink,
        );
        ui.separator(r(area.x, area.y + header - 1., area.w, 1.));
        let body = r(area.x, area.y + header, area.w, (area.h - header).max(1.));
        if self.indices.is_empty() {
            ui.inputs.max_scroll = 0.;
            self.scroll = 0.;
            ui.c.center(body, "没有匹配的传输任务", 14., 400, p.muted);
            return;
        }
        let line = (38. * scale).round() + 21.;
        let current = self.detail.and_then(|id| {
            self.indices
                .iter()
                .position(|&i| u128::from_str_radix(&data.jobs[i].id, 16) == Ok(id))
        });
        let extra = if let Some(index) = current {
            let note = data.jobs[self.indices[index]].note(online, can_send);
            let rows = if ui.c.measure(note, 12.5, 400) <= body.w - 60. {
                1.
            } else {
                2.
            };
            (18. * scale * rows).ceil() + 7.
        } else {
            0.
        };
        let max = (line * self.indices.len() as f32 + extra - body.h).max(0.);
        if let Some(n) = current.filter(|_| std::mem::take(&mut self.reveal_detail)) {
            let y = n as f32 * line;
            self.scroll = self.scroll.max(y + line + extra - body.h).min(y);
        }
        self.scroll = self.scroll.clamp(0., max);
        ui.inputs.max_scroll = max;
        ui.c.clip(body);
        let first = ((self.scroll - extra).max(0.) / line) as usize;
        for (n, &index) in self.indices.iter().enumerate().skip(first) {
            let y = body.y + n as f32 * line - self.scroll
                + if current.is_some_and(|i| i < n) {
                    extra
                } else {
                    0.
                };
            if y >= body.y + body.h {
                break;
            }
            let expanded = current == Some(n);
            let h = if expanded { line + extra } else { line };
            let lo = y.max(body.y);
            let hi = (y + h).min(body.y + body.h);
            if hi <= lo {
                continue;
            }
            let job = &data.jobs[index];
            let Ok(id) = u128::from_str_radix(&job.id, 16) else {
                continue;
            };
            let open = Action::Files(Button::Details(id));
            let row = r(body.x, lo, body.w - 8., hi - lo);
            if expanded {
                ui.c.round_a(
                    r(body.x, y + 2., body.w - 8., h - 4.),
                    9.,
                    p.action,
                    if p.dark { 0.13 } else { 0.055 },
                )
            }
            ui.hit(open, row, 9.);
            let action = if can_send && job.can_retry() {
                Some((Button::Retry(id, job.attempt()), "refresh"))
            } else if job.cancellable() {
                Some((Button::Cancel(id, job.attempt()), "close"))
            } else {
                None
            };
            let text = body.x + 37.;
            let right = end - if action.is_some() { 55. } else { 20. };
            let color = if !online && job.active_network() {
                p.muted
            } else {
                job.color(p)
            };
            ui.c.icon(
                if job.inbound {
                    "material:save_alt"
                } else {
                    "material:arrow_outward_rounded"
                },
                body.x + 17.,
                y + line / 2.,
                16.,
                Some(color),
            );
            ui.c.file_name(
                r(text, y + 7., right - text, 20. * scale),
                job.filename(),
                14.,
                500,
                p.ink,
            );
            let display = format!(
                "{} · {}",
                job.visible_status(online, can_send),
                super::size(job.size)
            );
            ui.c.text(
                r(text, y + 8. + 20. * scale, right - text, 18. * scale),
                &display,
                12.5,
                400,
                color,
            );
            if online && matches!(job.state, State::Sending | State::Incoming) {
                meter(ui, r(text, y + line - 6., right - text, 2.), job)
            }
            if expanded {
                ui.c.label(
                    r(text, y + line, end - text - 20., extra - 4.),
                    job.note(online, can_send),
                    12.5,
                    400,
                    p.muted,
                    false,
                    2,
                );
            }
            if let Some((button, icon)) = action.filter(|_| enabled) {
                let top = (y + line / 2. - 19.).max(lo);
                let bottom = (y + line / 2. + 19.).min(hi);
                if bottom - top >= 24. {
                    ui.hit(
                        Action::Files(button),
                        r(end - 49., top, 38., bottom - top),
                        8.,
                    );
                    ui.c.icon(icon, end - 30., y + line / 2., 16., Some(p.muted));
                }
            }
            if !expanded && n + 1 < self.indices.len() {
                ui.separator(r(text, y + h - 1., body.w - 52., 1.))
            }
        }
        ui.c.pop();
        ui.scrollbar(ScrollPane::TransferQueue, body, self.scroll, max, 16., 0.45);
    }
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        area: R,
        data: &Journal,
        enabled: bool,
        can_send: bool,
        online: bool,
    ) -> f32 {
        let p = ui.p;
        let end = area.x + area.w;
        if self.expanded {
            self.draw_list(ui, area, data, enabled, can_send, online);
            return area.h;
        }
        let scale = ui.c.text_scale();
        if let Some(job) = self.detail.and_then(|id| {
            data.jobs
                .iter()
                .find(|j| u128::from_str_radix(&j.id, 16) == Ok(id))
        }) {
            let h = ((54. * scale).ceil() + 17.).min(area.h - 30.);
            if h >= 44. {
                let b = r(area.x, area.y, area.w, h);
                ui.c.round(b, 10., p.soft);
                ui.c.file_name(
                    r(b.x + 12., b.y + 6., b.w - 61., 21. * scale),
                    job.filename(),
                    14.,
                    600,
                    p.ink,
                );
                ui.mark(
                    r(end - 38., b.y + 2., 36., 36.),
                    Action::Files(Button::CloseQueue),
                    "close",
                    16.,
                    p.muted,
                );
                ui.c.label(
                    r(
                        b.x + 12.,
                        b.y + 8. + 21. * scale,
                        b.w - 52.,
                        (h - 10. - 21. * scale).max(1.),
                    ),
                    job.note(online, can_send),
                    12.5,
                    400,
                    p.supporting(),
                    false,
                    2,
                );
                return h + 7.;
            }
        }
        if self.indices.is_empty() || area.h < 89. {
            return 0.;
        }
        let h = (21. * scale + 12.).max(35.);
        let bar = r(area.x, area.y, area.w, h);
        ui.c.round(bar, 10., p.soft);
        ui.hit(Action::Files(Button::Queue), bar, 10.);
        ui.c.icon(
            "material:sync_rounded",
            bar.x + 20.,
            bar.mid().1,
            15.,
            Some(p.action),
        );
        ui.c.material("expand_more_rounded", end - 18., bar.mid().1, 16., p.muted);
        let mut right = end - 36.;
        if self.failed > 0 {
            let label = format!("{} 项失败", self.failed);
            let width = (ui.c.measure(&label, 12., 500) + 16.).min((bar.w * 0.42).max(48.));
            let tag = r(right - width, bar.y + 6., width, h - 12.);
            ui.c.round_a(tag, tag.h / 2., p.danger, 0.09);
            ui.c.center(tag, &label, 12., 500, p.danger);
            right -= width + 7.;
        }
        let summary = if online {
            self.summary.clone()
        } else {
            format!("传输队列 · {} 项", self.indices.len())
        };
        ui.c.text(
            r(bar.x + 36., bar.y, right - bar.x - 36., h),
            &summary,
            13.,
            500,
            p.ink,
        );
        h + 7.
    }
}
fn meter(ui: &mut Ui, b: R, job: &Job) {
    ui.c.round(b, b.h / 2., ui.p.line);
    let fraction = (job.done.get() as f32 / job.size.max(1) as f32).min(1.);
    if fraction > 0. {
        ui.c.round(r(b.x, b.y, b.w * fraction, b.h), b.h / 2., ui.p.accent)
    }
}
