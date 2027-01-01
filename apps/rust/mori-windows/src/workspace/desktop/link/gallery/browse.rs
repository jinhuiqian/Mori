//! The UI owns device-dependent brushes. The session thread only retains a
//! small, replaceable span of decoded images and the current page tokens.
use super::*;
use windows::{
    Foundation::Numerics::Matrix3x2,
    Win32::Graphics::Direct2D::{ID2D1BitmapBrush, ID2D1RenderTarget, D2D1_ROUNDED_RECT},
};
// A thumbnail is capped at a 400px render in the decoder. Allow
// extra pixels for the ordinary cover crop and for high DPI downsampling.
pub(super) fn thumbnail_edge(edge: f32, scale: f32) -> u32 {
    let physical = edge * scale;
    if physical <= 200. {
        320
    } else if physical <= 270. {
        400
    } else if physical <= 360. {
        512
    } else {
        640
    }
}
#[derive(Default)]
pub(in super::super::super) struct Artwork {
    target: Option<ID2D1RenderTarget>,
    epoch: u64,
    span: std::ops::Range<usize>,
    cells: HashMap<usize, ID2D1BitmapBrush>,
}
impl Artwork {
    pub(super) fn retain(&mut self, c: &Canvas, epoch: u64, visible: std::ops::Range<usize>) {
        if self.target.as_ref() != Some(&c.target) || self.epoch != epoch {
            self.cells.clear();
            self.target = Some(c.target.clone());
            self.epoch = epoch;
        } else if self.span == visible {
            return;
        }
        self.cells.retain(|i, _| visible.contains(i));
        self.span = visible;
    }
    fn show(&mut self, c: &Canvas, i: usize, rect: R, photo: &Pixels) {
        unsafe {
            if let std::collections::hash_map::Entry::Vacant(entry) = self.cells.entry(i) {
                let Some(bitmap) = c.bitmap(photo.0, photo.1, &photo.2) else {
                    return;
                };
                let Ok(brush) = c.target.CreateBitmapBrush(&bitmap, None, None) else {
                    c.cover(&bitmap, rect);
                    return;
                };
                entry.insert(brush);
            }
            let brush = &self.cells[&i];
            let (visible, place) = rect.thumbnail(photo.0, photo.1);
            let scale = place.w / photo.0 as f32;
            brush.SetTransform(&Matrix3x2 {
                M11: scale,
                M22: scale,
                M12: 0.,
                M21: 0.,
                M31: place.x,
                M32: place.y,
            });
            c.target.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: visible.d2d(),
                    radiusX: 8.,
                    radiusY: 8.,
                },
                brush,
            );
        }
    }
}

impl Gallery {
    pub(super) fn append(&mut self, offset: usize, v: &Value) {
        if offset != self.offset {
            return;
        }
        // A shared directory has its own short-lived grant. Unrelated changes
        // to the camera roll must not reset its pagination.
        let revision = if self.section < 2 {
            v["revision"].as_i64()
        } else {
            None
        };
        if offset == 0
            && revision
                .zip(self.media_hint)
                .is_some_and(|(r, hint)| r < hint)
        {
            // The result was already stale on arrival. Retry once for this hint.
            if self.rechecked_hint == self.media_hint {
                self.status = Some("手机内容正在变化，稍后再试");
                return;
            }
            self.rechecked_hint = self.media_hint;
            let pending = std::mem::take(&mut self.resume_marks);
            self.list();
            self.resume_marks = pending;
            return;
        }
        if self.revision.is_some() && self.revision != revision {
            self.clear();
            self.revision = None;
            self.folders.clear();
            self.status = Some("手机内容已变化，请刷新。");
            return;
        }
        let Some(entries) = v["entries"].as_array().filter(|rows| rows.len() <= PAGE) else {
            self.page_error = true;
            self.status = Some("相册内容不可用");
            self.resume_visual = None;
            return;
        };
        let next = v["next"]
            .as_u64()
            .map(|n| n as usize)
            .unwrap_or(offset + entries.len());
        if next != offset + entries.len()
            || next > LIMIT + PAGE
            || entries.is_empty() && v["more"] == true
        {
            self.page_error = true;
            self.status = Some("列表未能继续读取，请重试。");
            self.resume_visual = None;
            return;
        }
        self.grant_requested = None;
        self.revision = revision;
        self.offset = next;
        self.more = next < LIMIT && v["more"] == true;
        self.page_error = false;
        let old = self.rows.len();
        for data in entries {
            let Some(token) = data["id"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 2048)
            else {
                continue;
            };
            let Some(name) = data["name"].as_str() else {
                continue;
            };
            if self.ids.contains(token) {
                continue;
            }
            let token: Arc<str> = token.into();
            self.ids.insert(token.clone());
            let name = name
                .chars()
                .filter(|v| !v.is_control())
                .take(240)
                .collect::<String>();
            let dir = data["directory"] == true;
            self.selectable += usize::from(!dir);
            let mime = data["mime"].as_str().unwrap_or("");
            let media = !dir && (mime.starts_with("image/") || mime.starts_with("video/"));
            if media && (documents::video(&name) || documents::photo(&name)) {
                self.order[usize::from(documents::video(&name))].push(self.rows.len());
            }
            self.rows.push(Entry {
                token,
                name,
                dir,
                media,
                photo: None,
                failed: false,
                size: data["size"].as_u64().filter(|_| data["sizeKnown"] != false),
            });
        }
        if offset == 0 && !self.resume_marks.is_empty() {
            let tokens = std::mem::take(&mut self.resume_marks);
            let restored = self
                .rows
                .iter()
                .enumerate()
                .filter_map(|(i, e)| (!e.dir && tokens.contains(&e.token)).then_some(i))
                .collect::<std::collections::BTreeSet<_>>();
            if restored.len() == tokens.len() {
                self.marked = restored;
                self.multi = true;
                self.anchor = self.marked.last().copied();
            } else {
                self.status = Some("相册内容已变化，请重新选择");
            }
        }
        if self.rows.len() == old && self.more {
            self.page_error = true;
            self.status = Some("没有读到新的内容，请刷新。");
        }
        if let Some(step) = self.folder_return.take() {
            if let Some(index) = self.rows[old..]
                .iter()
                .position(|row| row.dir && row.token == step.token)
            {
                self.resume_scroll = Some(step.scroll);
                self.pending_focus = Some(old + index);
            } else if self.more && !self.page_error && self.offset < step.through {
                // Only revisit pages previously seen, with the same permission
                // and revision. A fresh scroll or another visit supersedes it.
                self.folder_return = Some(step);
                self.read_page();
            }
        }
        if let Some((_, video)) = self.resume_visual.take() {
            let candidates = &self.order[usize::from(video)];
            if let Some(&id) = candidates.get(candidates.partition_point(|&n| n < old)) {
                self.select(Pick::Item(self.epoch, id));
            } else {
                self.status = Some("这一页没有同类文件。");
            }
        }
    }
    pub(super) fn mark(&mut self, i: usize, range: bool) {
        if self.rows.get(i).is_none_or(|r| r.dir) {
            return;
        }
        self.multi = true;
        self.status = None;
        let anchor = if range { self.anchor.unwrap_or(i) } else { i };
        if !range || self.anchor.is_none() {
            self.anchor = Some(i);
        }
        if !range && self.marked.remove(&i) {
            return;
        }
        // Range selection fills from the anchor toward the pointer, even
        // when dragging backwards across the fifty-item limit.
        for distance in 0..=anchor.abs_diff(i) {
            let id = if i >= anchor {
                anchor + distance
            } else {
                anchor - distance
            };
            if self.rows[id].dir || self.marked.contains(&id) {
                continue;
            }
            if self.marked.len() >= 50 {
                self.status = Some("每次最多选择 50 项。");
                break;
            }
            self.marked.insert(id);
        }
    }
    pub(super) fn neighbour(&self, i: usize, dir: i8, video: bool) -> Option<usize> {
        let rows = &self.order[usize::from(video)];
        if let Ok(at) = rows.binary_search(&i) {
            rows.get(at.checked_add_signed(dir as isize)?).copied()
        } else {
            let mut at = i;
            while let Some(n) = at
                .checked_add_signed(dir as isize)
                .filter(|&v| v < self.rows.len())
            {
                if !self.rows[n].dir {
                    return Some(n);
                }
                at = n;
            }
            None
        }
    }
    fn viewport(&mut self, range: std::ops::Range<usize>) {
        if self.visible == range {
            return;
        }
        for i in self.visible.clone() {
            if !range.contains(&i) {
                if let Some(v) = self.rows.get_mut(i) {
                    v.photo = None;
                }
            }
        }
        self.cancel_readers(|job| matches!(job,Job::Thumb(i) if !range.contains(&i)));
        self.visible = range;
    }
    pub(in super::super::super) fn suspend_tiles(&mut self) {
        // Keep the album, selection, metadata and original-file transfers.
        // Don't request more thumbnails until a real viewport is drawn.
        self.viewport(0..0)
    }
    fn all_label(&self) -> &'static str {
        if self.selectable > 50 {
            "选满 50 项"
        } else if self.more {
            "全选已加载"
        } else {
            "全选"
        }
    }
    pub fn spoken(&self, pick: Pick) -> String {
        match pick {
            Pick::Section(i) => ["照片", "视频", "文件夹"]
                .get(i as usize)
                .copied()
                .unwrap_or("相册"),
            Pick::Albums => "选择相册",
            Pick::Album(g, i) if g == self.epoch => {
                return self
                    .albums
                    .as_ref()
                    .and_then(|v| v.get(i))
                    .map(|v| v.1.clone())
                    .unwrap_or_else(|| "全部相册".into())
            }
            Pick::Item(g, i) | Pick::Mark(g, i, _) if g == self.epoch => {
                return self.rows.get(i).map(|v| v.name.clone()).unwrap_or_default()
            }
            Pick::Multi if self.multi => "退出多选",
            Pick::Multi => "多选",
            Pick::Save | Pick::SaveOne(..) => "保存到电脑",
            Pick::Copy(..) => "复制原件",
            Pick::All => self.all_label(),
            Pick::ClearSelection => "清空选择",
            Pick::More => "继续读取",
            Pick::Back => "返回",
            Pick::Refresh => "刷新",
            Pick::RetryBatch => "重试失败项",
            Pick::Step(n) => {
                if n > 0 {
                    "下一项"
                } else {
                    "上一项"
                }
            }
            Pick::Original => "读取原件",
            Pick::OpenOriginal => "打开原件",
            Pick::Setup => "在手机上授权",
            _ => "手机相册",
        }
        .into()
    }

    pub(super) fn grid(
        &mut self,
        ui: &mut Ui,
        area: R,
        scroll: &mut f32,
        art: &mut Artwork,
        wide: bool,
    ) {
        let p = ui.p;
        let pick = |op| Action::Files(files::Button::Album(op));
        let right = area.x + area.w;
        let split = wide && area.h > 270.;
        let selecting = self.multi && !split && (area.w < 480. || area.h < 230.);
        let inline_all = self.multi && (selecting && area.w >= 328. || split && area.w >= 503.);
        let show_footer = split
            || !inline_all
            || self.status.is_some()
            || self.loading_page()
            || self.page_error
            || self.export.is_some();
        let footer = area.y + area.h - if show_footer { 31. } else { 0. };
        let mut y = area.y;
        let n = self.marked.len();
        let copying = self.export.is_some();
        let saving = self.saving();
        if split {
            ui.heading(
                r(area.x, y, (area.w - 305.).max(111.), 41.),
                "相册",
                (n > 0).then(|| format!("已选 {n} 项")),
            );
            y += 53.;
        }
        let multi_width = if self.multi {
            254.
        } else if self.selectable > 0 {
            63.
        } else {
            0.
        };
        let wrap = !selecting && !split && area.w < 222. + multi_width;
        let group_y = if split {
            area.y + 3.
        } else if wrap {
            y + 39.
        } else {
            y
        };
        if self.selectable > 0 {
            let x = right - multi_width;
            // Keep cancel under the same pointer before and after selection.
            let multi = r(right - 60., group_y, 60., 32.);
            ui.c.rim(multi, 8., p.line, 0.8);
            ui.button(
                multi,
                pick(Pick::Multi),
                if self.multi { "取消" } else { "多选" },
                self.multi,
            );
            if n > 0 {
                let copy = r(x, group_y, 78., 32.);
                ui.c.rim(copy, 8., p.line, 0.8);
                if !copying {
                    ui.hit(pick(Pick::Copy(self.epoch, None)), copy, 8.);
                    ui.c.icon("copy", copy.x + 17., copy.mid().1, 15., Some(p.ink));
                    ui.c.text(r(copy.x + 30., copy.y, 44., 32.), "复制", 13., 500, p.ink);
                } else {
                    ui.c.center(copy, "读取中", 13., 500, p.muted);
                }
                let save = r(x + 84., group_y, 103., 32.);
                if saving {
                    ui.c.round(save, 8., p.soft);
                    ui.c.center(save, "保存中", 13., 500, p.muted);
                } else {
                    ui.c.round(save, 8., p.accent);
                    ui.hit(pick(Pick::Save), save, 8.);
                    ui.c.center(save, &format!("保存 {n} 项"), 13., 600, 0xffffff);
                }
            }
        }
        let mut above = true;
        let mut retry_in_body = false;
        if selecting {
            y += 39.;
        } else {
            let mut x = area.x;
            for (i, title) in ["照片", "视频", "文件夹"].iter().enumerate() {
                let w = if i == 2 { 65. } else { 51. };
                let tab = r(x, y + 3., w, 29.);
                let current = self.section == i as u8;
                if current {
                    ui.c.round(tab, 14., p.selected);
                    ui.c.rim(
                        tab,
                        14.,
                        crate::graphics::blend(p.paper, p.action, 0.35),
                        0.8,
                    );
                }
                if !current {
                    ui.hit(pick(Pick::Section(i as u8)), tab, 14.);
                }
                ui.c.center(
                    tab,
                    title,
                    13.,
                    if current { 600 } else { 500 },
                    if current { p.action } else { p.muted },
                );
                x += w + 4.;
            }
            let space = right
                - x
                - if !split && !wrap && !self.rows.is_empty() {
                    multi_width + 5.
                } else {
                    0.
                };
            above = space >= 128.;
            if self.section < 2 && self.enabled && above {
                let w = (space - 41.).min(185.);
                let rect = r(x, y, w, 35.);
                ui.c.round(rect, 8., p.canvas);
                ui.c.rim(rect, 8., p.line, 0.8);
                ui.hit(pick(Pick::Albums), rect, 8.);
                ui.c.text(
                    r(x + 10., y, w - 34., 35.),
                    if self.album_name.is_empty() {
                        "全部相册"
                    } else {
                        &self.album_name
                    },
                    13.,
                    500,
                    p.muted,
                );
                ui.chevron(r(x + w - 25., y, 20., 35.), false, p.muted);
                x += w + 6.;
            }
            let toolbar_h = if wrap { 82. } else { 47. };
            let list_y = y + toolbar_h + if self.folders.is_empty() { 0. } else { 35. };
            retry_in_body = self.rows.is_empty()
                && self.enabled
                && self.status.is_some()
                && footer - list_y >= 70.;
            if self.enabled && !self.loading_page() && (!retry_in_body || self.needs_grant) {
                ui.mark(
                    r(x, y + 1., 31., 33.),
                    pick(Pick::Refresh),
                    "material:refresh_rounded",
                    17.,
                    p.ink,
                );
            }
            y += toolbar_h;
            if let Some(folder) = self.folders.last() {
                ui.mark(r(area.x, y, 31., 31.), pick(Pick::Back), "back", 16., p.ink);
                let title = if self.folders.len() > 1 {
                    format!(
                        "{}  ›  {}",
                        self.folders[self.folders.len() - 2].name,
                        folder.name
                    )
                } else {
                    folder.name.clone()
                };
                ui.c.text(
                    r(area.x + 37., y, area.w - 40., 31.),
                    &title,
                    13.,
                    500,
                    p.ink,
                );
                y += 35.;
            }
        }
        if self.rows.is_empty() {
            art.retain(ui.c, self.epoch, 0..0);
            let mid = (y + footer) * 0.5;
            let msg = self.status.unwrap_or(if self.loading_page() {
                "正在读取手机…"
            } else {
                "没有可显示的内容"
            });
            ui.c.center(r(area.x, mid - 22., area.w, 28.), msg, 14., 500, p.muted);
            if retry_in_body {
                let setup = self.needs_grant;
                ui.button(
                    r(area.mid().0 - 71., mid + 14., 142., 32.),
                    pick(if setup { Pick::Setup } else { Pick::Refresh }),
                    if setup {
                        "在手机上授权"
                    } else {
                        "刷新"
                    },
                    true,
                );
            }
            return;
        }
        let mut left = area.x;
        if self.multi {
            let filled = n == self.selectable.min(50);
            let (action, title) = if filled {
                (Pick::ClearSelection, "清空选择")
            } else {
                (Pick::All, self.all_label())
            };
            let w = (ui.c.measure(title, 13., 500).ceil() + 22.).max(72.);
            if inline_all {
                ui.button(
                    r(
                        if split { right - 260. - w } else { area.x },
                        group_y,
                        w.min(area.w - 258.),
                        32.,
                    ),
                    pick(action),
                    title,
                    false,
                );
            } else {
                ui.button(r(left, footer, w, 31.), pick(action), title, false);
                left += w + 6.;
            }
        } else if !above && self.section < 2 {
            ui.button(
                r(left, footer, 85., 31.),
                pick(Pick::Albums),
                "选择相册",
                self.album.is_some(),
            );
            left += 89.;
        }
        if show_footer {
            let mut text = format!("共 {} 项", self.rows.len());
            if self.more {
                text = format!("已加载 {} 项", self.rows.len());
            }
            if let Some(status) = self.status {
                text = status.into();
            }
            if self.loading_page() {
                text.push_str(" · 载入中");
            }
            if let Some(job) = &self.export {
                text = format!("正在读取原件 {}/{}", job.files.len() + 1, job.indices.len());
            }
            ui.c.text(
                r(
                    left,
                    footer,
                    right - left - if self.page_error { 90. } else { 0. },
                    30.,
                ),
                &text,
                12.5,
                400,
                p.muted,
            );
            if self.page_error && self.more {
                ui.button(
                    r(right - 83., footer, 83., 30.),
                    pick(Pick::More),
                    "重试",
                    false,
                );
            }
        }
        let list = r(area.x, y, area.w, (footer - y - 2.).max(1.));
        let compact = list.h < 225.;
        let gap = if compact { 7. } else { 12. };
        let cols = ((list.w + gap) / if compact { 160. } else { 204. })
            .round()
            .clamp(1., 100.) as usize;
        let pitch = (list.w + gap) / cols as f32;
        let width = pitch - gap;
        let metadata_h = if list.h < 144. { 37. } else { 59. };
        let picture_h = if compact {
            (list.h - metadata_h).clamp(52., (width - 24.).max(52.))
        } else {
            width - 24.
        };
        let height = picture_h + metadata_h + gap;
        if let Some((previous, step)) = self.grid_layout.replace((cols, height)) {
            if previous != cols || step != height {
                let row = *scroll / step;
                *scroll = ((row.floor() as usize * previous / cols) as f32 + row.fract()) * height;
            }
        }
        let max = (self.rows.len().div_ceil(cols) as f32 * height - gap - list.h).max(0.);
        if let Some(i) = self.pending_focus.take() {
            let pos = (i / cols) as f32 * height;
            *scroll = scroll.min(pos).max((pos + height - list.h).min(pos));
        }
        *scroll = scroll.clamp(0., max);
        if *scroll > 0. && self.grid_scroll != *scroll {
            self.folder_return = None;
        }
        self.grid_scroll = *scroll;
        ui.inputs.max_scroll = max;
        let first = (*scroll / height) as usize * cols;
        let stop = (((list.h + *scroll) / height).ceil() as usize * cols).min(self.rows.len());
        let range = first.saturating_sub(cols)..(stop + cols).min(self.rows.len());
        self.viewport(range);
        art.retain(ui.c, self.epoch, first..stop);
        if self.more && !self.page_error && !self.loading_page() && max - *scroll < 400. {
            self.read_page();
        }
        ui.c.clip(list);
        for i in first..stop {
            let x = list.x + (i % cols) as f32 * pitch;
            let top = list.y + (i / cols) as f32 * height - *scroll;
            let visible = top.max(list.y);
            let bottom = (top + height - gap).min(list.y + list.h);
            if bottom <= visible {
                continue;
            }
            let cell = r(x, visible, width, bottom - visible);
            let op = pick(Pick::Item(self.epoch, i));
            let hot=[ui.inputs.hot,ui.inputs.down,ui.inputs.focus].into_iter().flatten().any(|action|action==op||matches!(action,Action::Files(files::Button::Album(Pick::Copy(epoch,Some(id))|Pick::SaveOne(epoch,id))) if id==i&&epoch==self.epoch));
            let selected = self.marked.contains(&i);
            let rect = r(x + 10., top + 8., width - 20., picture_h);
            let item = &self.rows[i];
            if selected {
                ui.c.round(cell, 12., p.selected);
            }
            let blocked = item.dir && !self.marked.is_empty();
            if !blocked {
                ui.hit(op, cell, 12.);
            }
            ui.c.round(rect, 10., p.soft);
            if let Some(img) = &item.photo {
                art.show(ui.c, i, rect, img);
                ui.c.rim(rect, 10., p.line, 0.7);
            } else {
                if item.dir {
                    ui.c.icon("folder", rect.mid().0, rect.mid().1, 38., Some(0xe09e2d));
                } else {
                    ui.c.file_mark(&item.name, rect.mid().0, rect.mid().1, 38.);
                }
            }
            if documents::video(&item.name) && !item.dir {
                let (cx, cy) = rect.mid();
                ui.c.round_a(r(cx - 16., cy - 16., 32., 32.), 16., 0x10121e, 0.65);
                ui.c.icon("material:play_arrow_rounded", cx, cy, 19., Some(0xffffff));
            }
            let caption = rect.y + rect.h + 5.;
            ui.c.file_name(
                r(x + 9., caption, width - 18., 21.),
                &item.name,
                14.,
                500,
                p.ink,
            );
            if metadata_h > 40. {
                let size = if item.dir {
                    if blocked {
                        "多选中".into()
                    } else {
                        "文件夹".into()
                    }
                } else {
                    item.size.map(files::size).unwrap_or_default()
                };
                ui.c.text(
                    r(x + 9., caption + 21., width - 18., 19.),
                    &size,
                    12.,
                    400,
                    p.muted,
                );
            }
            if self.multi && !item.dir {
                let mark = r(rect.x + rect.w - 27., rect.y + 7., 20., 20.);
                ui.c.round(mark, 10., if selected { p.accent } else { p.paper });
                if selected {
                    ui.c.icon("check", mark.mid().0, mark.mid().1, 16., Some(0xffffff));
                } else {
                    ui.c.rim(mark, 10., p.muted, 0.8);
                }
            } else if hot && !item.dir && !(copying && saving) {
                let span = if copying || saving { 38. } else { 73. };
                let bar = r(
                    rect.x + rect.w - span - 6.,
                    (rect.y + 6.).max(list.y + 3.),
                    span,
                    36.,
                );
                if bar.y + bar.h <= (list.y + list.h).min(rect.y + rect.h) {
                    ui.c.round_a(bar, 9., 0x12141c, 0.78);
                    if !copying {
                        ui.mark(
                            r(bar.x + 3., bar.y + 2., 32., 32.),
                            pick(Pick::Copy(self.epoch, Some(i))),
                            "copy",
                            15.,
                            0xffffff,
                        );
                    }
                    if !saving {
                        ui.mark(
                            r(bar.x + bar.w - 35., bar.y + 2., 32., 32.),
                            pick(Pick::SaveOne(self.epoch, i)),
                            "material:download_rounded",
                            17.,
                            0xffffff,
                        );
                    }
                }
            }
            if item.media
                && !item.failed
                && item.photo.is_none()
                && self.jobs.len() < 4
                && !self.jobs.values().any(|v| v.1 == Job::Thumb(i))
            {
                let edge = thumbnail_edge(rect.w.max(rect.h), ui.c.target_scale());
                self.request(
                    Job::Thumb(i),
                    json!({"op":"thumbnail","item":item.token,"edge":edge}),
                );
            }
        }
        ui.scrollbar(
            crate::workspace::desktop::ui::ScrollPane::Album,
            list,
            *scroll,
            max,
            14.,
            0.56,
        );
        ui.c.pop();
    }
}
