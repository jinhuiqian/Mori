//! Position every attachment against its owning task. Geometry changes when
//! the projection or available width changes, never on hover or scroll.
use super::*;
use planner::Attachment;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tool {
    Open,
    Save,
    Delete,
}
impl Tool {
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "打开原文件",
            Self::Save => "另存为",
            Self::Delete => "删除附件",
        }
    }
    fn icon(self) -> &'static str {
        match self {
            Self::Open => "material:open_in_new_rounded",
            Self::Save => "material:save_alt",
            Self::Delete => "material:delete_outline_rounded",
        }
    }
}
/// Both the image reader and the selectable document reader share the same
/// caption, controls and content insets. Don't hide action labels at 780 DIPs.
pub(super) fn reader_header(
    ui: &mut Ui,
    file: &Attachment,
    slot: R,
    close: Action,
    hint: &str,
) -> R {
    let dark = ui.p.dark;
    let ink = if dark { 0xf4f4f6 } else { ui.p.ink };
    let muted = if dark { 0x9e9ea8 } else { ui.p.muted };
    let narrow = slot.w < 780. && slot.h > 226.;
    let labels = if narrow {
        slot.w >= 366.
    } else {
        slot.w >= 640.
    };
    let top = slot.y + if narrow { 102. } else { 59. };
    let bar = if dark { 0x13141a } else { ui.p.paper };
    let stage = if dark { 0x0b0c10 } else { ui.p.canvas };
    ui.c.rect(slot, stage);
    ui.c.rect(r(slot.x, slot.y, slot.w, top - slot.y), bar);
    ui.c.round_a(r(slot.x, top - 1., slot.w, 1.), 0., ink, 0.07);
    let back = r(
        slot.x + 14.,
        slot.y + 9.,
        if slot.w > 365. { 76. } else { 36. },
        35.,
    );
    ui.c.round_a(back, 10., ink, 0.09);
    ui.c.rim(back, 10., crate::graphics::blend(bar, ink, 0.12), 0.85);
    ui.hit(close, back, 10.);
    ui.c.icon("back", back.x + 18., back.mid().1, 17., Some(ink));
    if back.w > 40. {
        ui.c.text(r(back.x + 33., back.y, 40., back.h), "返回", 14., 500, ink)
    }
    let x = back.x + back.w + 12.;
    let mut end = slot.x + slot.w - 19.;
    let mut left = slot.x + 14.;
    for mut op in [Tool::Delete, Tool::Save, Tool::Open] {
        if narrow {
            op = match op {
                Tool::Delete => Tool::Open,
                Tool::Open => Tool::Delete,
                t => t,
            };
        }
        if op == Tool::Open && !documents::viewable(&file.name) {
            continue;
        }
        let width = if labels {
            ui.c.measure(op.label(), 14., 500) + 46.
        } else {
            36.
        };
        let b = if narrow {
            let b = r(left, slot.y + 55., width, 36.);
            left += width + 8.;
            b
        } else {
            end -= width + 8.;
            r(end, slot.y + 9., width, 36.)
        };
        let tint = match (op, dark) {
            (Tool::Delete, true) => 0xffb4ab,
            (Tool::Delete, false) => ui.p.danger,
            (_, true) => 0x9bc5ff,
            (_, false) => ui.p.action,
        };
        ui.hit(Action::TaskReader(op), b, 8.);
        ui.c.icon(op.icon(), b.x + 18., b.mid().1, 17., Some(tint));
        if labels {
            ui.c.text(
                r(b.x + 34., b.y, b.w - 35., b.h),
                op.label(),
                14.,
                500,
                tint,
            );
        }
    }
    let width = (end - x - 6.).max(1.);
    ui.c.file_name(r(x, slot.y + 5., width, 23.), &file.name, 15.5, 600, ink);
    let status = ui.inputs.task_file_status;
    let details;
    let note = if hint.is_empty() {
        status
    } else {
        details = format!("{hint} · {status}");
        &details
    };
    ui.c.text(r(x, slot.y + 28., width, 18.), note, 12.5, 400, muted);
    let body = r(
        slot.x + 16.,
        top + 12.,
        (slot.w - 32.).max(1.),
        (slot.y + slot.h - top - 24.).max(1.),
    );
    ui.c.rect(body, if dark { 0x101116 } else { ui.p.paper });
    body
}
impl App {
    fn reader_file(&self) -> Option<&Attachment> {
        self.photos
            .viewer
            .as_ref()
            .and_then(|v| v.file.as_ref())
            .or_else(|| {
                self.preview
                    .as_ref()
                    .and_then(inspector::Inspector::task_file)
            })
    }
    pub fn task_file_status(&self) -> &'static str {
        let file = if let Some((file, local)) =
            self.panel.as_ref().and_then(|p| p.task_attachment.as_ref())
        {
            if !local {
                return if self.paired {
                    "等待下载到本机"
                } else {
                    "本机缺少文件"
                };
            }
            file
        } else if let Some(file) = self.reader_file() {
            file
        } else {
            return "";
        };
        if !self.paired {
            return "仅本机";
        }
        if self
            .peer
            .as_ref()
            .is_some_and(|s| s.attachment_saved(&file.id, &file.sha))
        {
            "两端已保存"
        } else {
            "本机已保存 · 等待另一端确认"
        }
    }
    pub fn reset_stale_reader(&mut self) {
        if self
            .reader_file()
            .is_some_and(|file| !self.plan.current_file(file))
        {
            self.preview = None;
            self.photos.viewer = None;
            self.controls = Controls::default();
        }
    }
    pub fn task_reader_action(&mut self, op: Tool) {
        if self.route.page != Page::Todo || self.busy || self.panel.is_some() {
            return;
        }
        self.reset_stale_reader();
        if let Some(file) = self.reader_file().cloned() {
            self.attachment_action(file, op)
        }
    }
}

#[derive(Default)]
pub(super) struct FileRows {
    layout: Option<(u64, u32, bool, u32)>,
    rows: HashMap<usize, Row>,
    inline_labels: HashMap<usize, f32>,
}
struct Row {
    featured: bool,
    inline: bool,
    slots: Vec<R>,
    width: f32,
    height: f32,
}
fn image(file: &Attachment) -> bool {
    photos::previewable(file)
}
impl Row {
    fn layout(
        canvas: &mut Canvas,
        files: &[Attachment],
        available: f32,
        inline_limit: f32,
        wide: bool,
    ) -> Self {
        let count = if files.iter().all(image) {
            3
        } else if wide {
            2
        } else {
            1
        };
        let mut widths = files
            .iter()
            .map(|f| {
                if image(f) {
                    28.
                } else {
                    (canvas.measure(&f.name, 12.5, 500) + 33.)
                        .ceil()
                        .clamp(54., 340.)
                }
            })
            .collect::<Vec<_>>();
        let inline = files.len() <= count
            && widths.iter().map(|w| w.min(186.)).sum::<f32>() + 5. * (files.len() - 1) as f32
                <= inline_limit;
        let mut slots = Vec::with_capacity(files.len());
        let (mut x, mut y, mut width) = (0., 0., 0f32);
        let limit = if inline { 186. } else { available };
        for (file, w) in files.iter().zip(widths.drain(..)) {
            let w = w.min(limit);
            if !inline && x > 0. && x + w > available {
                x = 0.;
                y += 34.;
            }
            let height = if image(file) { 28. } else { 26. };
            slots.push(r(x, y + (28. - height) * 0.5, w, height));
            width = width.max(x + w);
            x += w + if inline { 5. } else { 6. };
        }
        Self {
            featured: false,
            inline,
            slots,
            width,
            height: if inline { 0. } else { y + 34. },
        }
    }
}
pub(super) fn show_detail(item: &Item) -> bool {
    !item.details.is_empty() && (item.routine || item.metadata.is_none())
}
pub(super) fn text_height(item: &Item, body: f32, last: bool) -> f32 {
    let details = u8::from(show_detail(item)) + u8::from(item.metadata.is_some());
    (body + 21. + 22. * details as f32).max(46.) + if last { 0. } else { 1. }
}

impl App {
    pub(super) fn task_files(&self, index: usize) -> &[Attachment] {
        let Some(item) = self.items.get(index) else {
            return &[];
        };
        let id;
        let key = if item.routine {
            id = planner::attachment_key(&item.id, item.day);
            id.as_str()
        } else {
            &item.id
        };
        self.plan
            .files
            .get(key)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    pub(super) fn picture_task(&self, index: usize) -> Option<&Attachment> {
        let item = self.items.get(index)?;
        let [file] = self.task_files(index) else {
            return None;
        };
        (image(file) && crate::todo::automatic_picture_title(&item.text)).then_some(file)
    }
    pub(super) fn layout_files(
        &mut self,
        c: &mut Canvas,
        list_width: f32,
        wide: bool,
        colors: ui::Colors,
    ) {
        let key = (
            self.deck_revision,
            list_width.to_bits(),
            wide,
            c.text_scale().to_bits(),
        );
        if self.file_rows.layout == Some(key) {
            return;
        }
        self.file_rows.layout = Some(key);
        self.file_rows.rows.clear();
        self.file_rows.inline_labels.clear();
        let region = super::pages::task_width(list_width);
        let available = super::pages::body_width(region, 4.).max(28.);
        let mut y = 0.;
        for (n, &index) in self.visible.iter().enumerate() {
            if self.pending_section(n).is_some() {
                y += 32.;
            }
            let item = &self.items[index];
            let routine = if item.routine {
                self.plan.rule(&item.id, item.day)
            } else {
                None
            };
            let stamp = super::pages::task_stamp(c, item, routine, region).space();
            let files = self.task_files(index);
            let single_file = files.len() <= 1;
            let mut reserved = stamp;
            if !files.is_empty() {
                let postpone = if self.can_postpone(item) {
                    if list_width - super::pages::action_space(list_width) < 526. {
                        40.
                    } else {
                        101.
                    }
                } else {
                    0.
                };
                let preview_width = (available - stamp - postpone).min(210.);
                if preview_width >= 90.
                    && !item.routine
                    && !show_detail(item)
                    && item.metadata.is_none()
                    && self.picture_task(index).is_some()
                {
                    let height = (preview_width * 0.48).clamp(68., 96.);
                    self.file_rows.rows.insert(
                        index,
                        Row {
                            featured: true,
                            inline: false,
                            width: preview_width,
                            height,
                            slots: vec![r(0., 0., preview_width, height)],
                        },
                    );
                    y += height + 16. + if n + 1 == self.visible.len() { 0. } else { 1. };
                    self.task_offsets[n + 1] = y;
                    continue;
                }
                let inline = if item.text.trim().is_empty() {
                    0.
                } else {
                    available - stamp - postpone - 138.
                };
                let row = Row::layout(c, files, available, inline, wide);
                if row.inline {
                    reserved += row.width + 14.;
                }
                y += row.height;
                self.file_rows.rows.insert(index, row);
            }
            let available = super::pages::body_width(region, reserved);
            // Keep short, labelled tasks on one line if both the actual
            // shaped text and the chips fit beside the time and attachments.
            let mut label_width = 0.;
            if !self.pending
                && single_file
                && !show_detail(item)
                && !item.text.contains(['\r', '\n'])
                && !item.text.trim().is_empty()
                && item.text.chars().take(29).count() <= 28
            {
                if let Some(meta) = item
                    .metadata
                    .as_ref()
                    .filter(|m| m.person.is_empty() && (1..=2).contains(&m.labels.len()))
                {
                    let needed = meta
                        .labels
                        .iter()
                        .map(|label| (c.measure(label, 11.5, 500) + 27.).max(46.) + 6.)
                        .sum::<f32>()
                        + 8.;
                    if available - needed >= 48.
                        && c.task_height(&item.text, available - needed, colors.task_ink(item))
                            <= (22. * c.text_scale()).round() + 0.1
                    {
                        label_width = needed;
                    }
                }
            }
            let body = c.task_height(&item.text, available - label_width, colors.task_ink(item));
            if label_width > 0. {
                self.file_rows.inline_labels.insert(index, label_width);
                y += (body + 21.).max(46.) + if n + 1 == self.visible.len() { 0. } else { 1. };
            } else {
                y += text_height(item, body, n + 1 == self.visible.len());
            }
            y += self
                .checklists
                .measure(c, list_width, index, item, &self.plan);
            self.task_offsets[n + 1] = y;
        }
    }
}

pub(super) struct Line {
    pub index: usize,
    pub region: R,
    pub list: R,
    pub center: f32,
    pub trailing: f32,
    pub enabled: bool,
}

impl FileRows {
    pub(super) fn pending(
        &mut self,
        index: usize,
        c: &mut Canvas,
        files: &[Attachment],
        width: f32,
        featured: bool,
    ) -> f32 {
        if files.is_empty() {
            return 0.;
        }
        let row = if featured {
            let width = width.min(210.);
            let height = (width * 0.48).clamp(64., 96.);
            Row {
                featured: true,
                inline: false,
                width,
                height,
                slots: vec![r(0., 0., width, height)],
            }
        } else {
            Row::layout(c, files, width, 0., false)
        };
        let h = row.height;
        self.rows.insert(index, row);
        h
    }
    pub fn featured(&self, index: usize) -> bool {
        self.rows.get(&index).is_some_and(|r| r.featured)
    }
    pub fn label_width(&self, index: usize) -> f32 {
        self.inline_labels.get(&index).copied().unwrap_or(0.)
    }
    pub fn invalidate(&mut self) {
        self.layout = None;
    }
    pub fn draw(
        &self,
        ui: &mut Ui,
        worker: &Worker,
        photos: &mut photos::Photos,
        files: &[Attachment],
        line: Line,
    ) -> f32 {
        let Line {
            index,
            region,
            list,
            center,
            trailing,
            enabled,
        } = line;
        let Some(row) = self.rows.get(&index) else {
            return 0.;
        };
        let (x, y) = if row.featured {
            (region.x + 39., center - row.height / 2.)
        } else if row.inline {
            (
                region.x + region.w - trailing - row.width - 6.,
                center - 14.,
            )
        } else {
            (region.x + 39., region.y + region.h - row.height - 3.)
        };
        for (j, (slot, file)) in row.slots.iter().zip(files).enumerate() {
            let rect = slot.offset(x, y);
            let top = rect.y.max(list.y);
            let bottom = (rect.y + rect.h).min(list.y + list.h);
            if bottom <= top {
                continue;
            }
            if image(file) {
                photos.draw_file(worker, ui, file, rect);
            } else {
                ui.c.round(rect, 7., ui.p.soft);
                ui.c.rim(rect, 7., ui.p.line, 0.82);
                ui.c.file_mark(&file.name, rect.x + 14., rect.mid().1, 14.);
                if rect.w > 36. {
                    ui.c.file_name(
                        r(rect.x + 26., rect.y, rect.w - 32., rect.h),
                        &file.name,
                        12.5,
                        500,
                        ui.p.ink,
                    );
                }
            }
            if enabled {
                ui.hit(
                    Action::TaskFile(index, j),
                    r(rect.x, top, rect.w, bottom - top),
                    7.,
                );
            }
        }
        if row.inline {
            row.width + 14.
        } else {
            0.
        }
    }
}
