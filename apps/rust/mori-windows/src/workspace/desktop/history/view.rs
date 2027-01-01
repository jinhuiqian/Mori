use super::*;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Button {
    Switch,
    Keep(bool),
    Page(bool),
    View(usize),
    Menu(usize),
    More(usize),
    Copy(usize),
    Delete(usize),
    Clear,
    HidePins,
    ShowPins,
    Retention,
    CopyPreview,
    ReadPreview,
    RetryPreview,
    FitPreview,
    Search,
}
#[derive(Default, Clone, Copy)]
struct Place {
    page: usize,
    scroll: f32,
    top: Option<(u128, f32)>,
}
#[derive(Default)]
pub struct Gallery {
    pins: bool,
    pub visible: bool,
    pub query: String,
    pub scroll: f32,
    pub hidden: bool,
    rows: Vec<Row>,
    thumbs: files::ThumbnailCache<Row>,
    page: usize,
    total: usize,
    kept: bool,
    has_kept: bool,
    hover: std::collections::HashMap<u128, ui::Transition>,
    retention: bool,
    generation: u64,
    session: u64,
    places: [Place; 2],
    layout: Option<(usize, f32)>,
    restore_top: Option<(u128, f32)>,
    pub copied: Option<String>,
    drag: u64,
    fetching: bool,
    changing: bool,
    refresh: bool,
    restore: Vec<String>,
    // Only identifiers and the last on-screen poses survive a user close.
    // Read at most one encrypted image at a time, even during a burst of F4.
    closed: Vec<(String, Pose)>,
    reopening: Option<(String, Pose)>,
    requested: usize,
    pub viewport: R,
    pub search: bool,
}
impl Gallery {
    fn position(&self) -> Option<(u128, f32)> {
        if self.scroll <= 0. || self.changing {
            return None;
        }
        let (cols, step) = self.layout?;
        let row = self.scroll / step;
        Some((self.rows.get(row.floor() as usize * cols)?.key, row.fract()))
    }
    fn remember(&mut self) {
        self.places[self.kept as usize] = Place {
            page: self.page,
            scroll: self.scroll,
            top: self.restore_top.or_else(|| self.position()),
        };
    }
    fn restore_place(&mut self) {
        let place = std::mem::take(&mut self.places[self.kept as usize]);
        self.page = place.page;
        self.scroll = place.scroll;
        self.restore_top = place.top;
        self.layout = None;
    }
    fn changing(&mut self) {
        self.copied = None;
        self.changing = true;
        self.cancel_drag();
    }
    fn list_failed(&mut self) {
        self.fetching = false;
        self.refresh = false;
        if std::mem::take(&mut self.changing) {
            self.rows.clear();
            self.total = 0;
            self.release_images();
        }
    }
    fn rebind(&self, action: Option<Action>, next: &[Row]) -> Option<Action> {
        use Button::*;
        let at = |i| {
            let previous: &Row = self.rows.get(i)?;
            if self.changing {
                return None;
            }
            next.iter().position(|row| {
                row.key == previous.key
                    && row.entry.hash == previous.entry.hash
                    && row.entry.pinned == previous.entry.pinned
                    && row.entry.keep == previous.entry.keep
            })
        };
        let current = action?;
        Some(match current {
            Action::Shots(b) => Action::Shots(match b {
                View(i) => View(at(i)?),
                Menu(i) => Menu(at(i)?),
                More(i) => More(at(i)?),
                Copy(i) => Copy(at(i)?),
                Delete(i) => Delete(at(i)?),
                b => b,
            }),
            other => other,
        })
    }
    pub fn cancel_drag(&mut self) {
        self.drag = self.drag.wrapping_add(1)
    }
    pub fn release_images(&mut self) {
        self.thumbs = Default::default();
        self.hover.clear();
    }
    #[cfg(test)]
    pub fn thumbnails_ready(&self) -> bool {
        !self.rows.is_empty() && self.rows.iter().all(|r| self.thumbs.image(r.key).is_some())
    }
    fn pause(&mut self) {
        if self.visible {
            self.remember();
        }
        self.release_images();
        self.cancel_drag();
        self.visible = false;
        self.search = false;
        self.retention = false;
        self.copied = None;
        self.total = 0;
        self.rows.clear();
        self.restore_top = None;
        self.layout = None;
        self.scroll = 0.;
        self.page = 0;
        // View receipts are even, desktop pin/session receipts are odd.
        self.generation = self.generation.wrapping_add(2);
        self.changing = false;
        self.fetching = false;
        self.refresh = false;
    }
    pub fn leave(&mut self) {
        self.pause();
        self.kept = false;
        self.has_kept = false;
        self.query.clear();
        self.places = Default::default();
    }
    fn session_ticket(&self) -> u64 {
        (self.session << 1) | 1
    }
    pub fn lock(&mut self) {
        self.leave();
        self.restore.clear();
        self.closed.clear();
        self.reopening = None;
        self.requested = 0;
        self.session = self.session.wrapping_add(1);
        self.hidden = false;
    }
}
impl App {
    pub fn remember_pin(&mut self, hash: String, pose: Pose) {
        let stack = &mut self.shots.closed;
        stack.retain(|(key, _)| *key != hash);
        if stack.len() >= 64 {
            stack.remove(0);
        }
        stack.push((hash, pose));
    }
    pub fn forget_closed_pin(&mut self, hash: &str) {
        self.shots.closed.retain(|(key, _)| key != hash);
    }
    pub fn request_pin(&mut self) -> bool {
        if self.shots.closed.len() <= self.shots.requested {
            return self.shots.reopening.is_some();
        }
        self.shots.requested += 1;
        self.next_closed_pin();
        true
    }
    fn next_closed_pin(&mut self) {
        if self.shots.requested == 0 || self.shots.reopening.is_some() {
            return;
        }
        let Some((hash, pose)) = self.shots.closed.pop() else {
            self.shots.requested = 0;
            return;
        };
        let req = Request(
            self.shots.session_ticket(),
            Op::Read(hash.clone(), Use::Reopen),
        );
        if self.worker.send(Command::Shot(req)) {
            self.shots.reopening = Some((hash, pose));
            self.shots.requested -= 1;
        } else {
            self.shots.closed.push((hash, pose));
            self.shots.requested = 0;
            self.error = Some("贴图暂时无法找回，请重试。");
        }
    }
    pub fn image_recipient(&self) -> Option<(u64, String)> {
        if self.switching || !self.loaded || self.transfers.is_none() {
            return None;
        }
        let peer = self.peer.as_ref()?;
        let connection = peer.connection()?;
        let name = if self.book.current.is_empty() {
            let name = peer.phone().model;
            if name.is_empty() {
                "手机".into()
            } else {
                name
            }
        } else {
            self.book.label().to_owned()
        };
        Some((connection, name))
    }
    pub fn enqueue_image(
        &self,
        connection: u64,
        png: std::sync::Arc<Vec<u8>>,
    ) -> Result<()> {
        if self.image_recipient().map(|v| v.0) != Some(connection) {
            return Err("手机连接已变化，请重新选择。");
        }
        self.transfers
            .as_ref()
            .ok_or("手机暂不可用。")?
            .enqueue_png(png)
    }
    pub fn send_image(&mut self, connection: u64, png: std::sync::Arc<Vec<u8>>) {
        self.error = self.enqueue_image(connection, png).err();
    }
    pub fn images(&self) -> bool {
        self.route.page == Page::Clipboard && self.shots.visible
    }
    pub fn save_capture(&self, export: Export) -> bool {
        self.worker.send(Command::Shot(Request(
            self.shots.session_ticket(),
            Op::Export(Box::new(export)),
        )))
    }
    pub fn shot(&mut self, op: Op) {
        let ticket = if matches!(op, Op::Restore | Op::Read(_, Use::Restore) | Op::Editor(_)) {
            self.shots.session_ticket()
        } else {
            self.shots.generation
        };
        let list = matches!(op, Op::List(..));
        let preview = matches!(op, Op::Read(_, Use::Preview));
        if !self.worker.send(Command::Shot(Request(ticket, op))) {
            self.error = Some("图片操作繁忙，请重试。");
            if list {
                self.shots.list_failed();
            }
            if preview {
                if let Some(viewer) = self.photos.viewer.as_mut() {
                    viewer.failed = true;
                }
            }
        }
    }
    pub fn search_shots(&mut self, query: String) {
        if self.shots.query == query {
            return;
        }
        self.shots.query = query;
        self.shots.places = Default::default();
        self.shots.restore_place();
        self.change_shots();
    }
    fn change_shots(&mut self) {
        self.shots.changing();
        self.controls.down = None;
        self.refresh_shots();
    }
    pub fn drag_shot(&mut self, index: usize) {
        self.shots.cancel_drag();
        if !self.images() || self.shots.changing || self.switching {
            return;
        }
        if let Some(r) = self.shots.rows.get(index) {
            self.shot(Op::Drag(r.entry.hash.clone(), self.shots.drag));
        }
    }
    pub fn refresh_shots(&mut self) {
        if !self.images() {
            return;
        }
        if self.shots.fetching {
            self.shots.refresh = true;
            return;
        }
        self.shots.fetching = true;
        self.shot(Op::List(
            self.shots.query.clone(),
            self.shots.kept,
            self.shots.page,
        ))
    }
    pub fn restore_next(&mut self) {
        if let Some(id) = self.shots.restore.pop() {
            self.shot(Op::Read(id, Use::Restore))
        }
    }
    pub fn shot_response(&mut self, notice: Response) -> bool {
        let Response(ticket, result) = notice;
        match result {
            Ok(Reply::Drag(token, name, png))
                if self.images()
                    && ticket == self.shots.generation
                    && token == self.shots.drag
                    && self.panel.is_none()
                    && !self.switching =>
            {
                self.shots.cancel_drag();
                match png {
                    Ok(bytes) => self.intent = Some(Intent::DragPicture(name, bytes)),
                    Err(e) => self.error = Some(e),
                }
            }
            Ok(Reply::Export(id, result)) if ticket == self.shots.session_ticket() => {
                let error = match result {
                    Ok(Some(bytes)) => {
                        self.shot(Op::Add(bytes, None));
                        None
                    }
                    Ok(None) => None,
                    Err(e) => Some(e),
                };
                self.intent = Some(Intent::CaptureSaved(id, error));
            }
            Ok(Reply::Editor(saved))
                if ticket == self.shots.session_ticket() && !self.switching =>
            {
                match saved {
                    Ok(styles) => self.preferences.run.editor = styles,
                    Err(error) => self.error = Some(error),
                }
            }
            Ok(Reply::Changed) => self.refresh_shots(),
            Ok(Reply::Indexed) if !self.shots.query.is_empty() => self.refresh_shots(),
            Ok(Reply::ListFailed(e)) if self.images() && ticket == self.shots.generation => {
                self.shots.fetching = false;
                if std::mem::take(&mut self.shots.refresh) {
                    self.refresh_shots();
                } else {
                    self.shots.list_failed();
                    self.error = Some(e);
                }
            }
            Ok(Reply::Rows(rows, total, page, overview))
                if self.images() && ticket == self.shots.generation =>
            {
                self.shots.fetching = false;
                if std::mem::take(&mut self.shots.refresh) {
                    self.refresh_shots();
                    return false;
                }
                self.shots.pins = overview.pins;
                self.shots.has_kept = overview.kept;
                self.shots
                    .hover
                    .retain(|key, _| rows.iter().any(|r| r.key == *key));
                if !overview.pins {
                    self.shots.hidden = false
                }
                if self.photos.viewer.is_none() && self.panel.is_none() {
                    let c = &mut self.controls;
                    c.hot = self.shots.rebind(c.hot, &rows);
                    c.focus = self.shots.rebind(c.focus, &rows);
                    c.down = self.shots.rebind(c.down, &rows);
                    c.areas.clear();
                }
                if !self.shots.changing {
                    self.shots.restore_top =
                        self.shots.restore_top.or_else(|| self.shots.position());
                }
                self.shots.changing = false;
                self.shots.rows = rows;
                self.shots.total = total;
                self.shots.page = page;
            }
            Ok(Reply::Pins(ids)) if ticket == self.shots.session_ticket() => {
                self.shots.restore = ids;
                self.restore_next()
            }
            Ok(Reply::MissingPin(hash))
                if ticket == self.shots.session_ticket()
                    && self.shots.reopening.as_ref().is_some_and(|v| v.0 == hash) =>
            {
                self.shots.reopening = None;
                self.shots.requested += 1;
                self.next_closed_pin();
            }
            Ok(Reply::Open(mut data))
                if data.action == Use::Reopen
                    && ticket == self.shots.session_ticket()
                    && self
                        .shots
                        .reopening
                        .as_ref()
                        .is_some_and(|v| v.0 == data.hash) =>
            {
                if let Some((_, pose)) = self.shots.reopening.take() {
                    data.pose = pose;
                    self.intent = Some(Intent::Picture(data));
                }
                self.next_closed_pin();
            }
            Ok(Reply::RecallFailed(hash, error))
                if ticket == self.shots.session_ticket()
                    && self.shots.reopening.as_ref().is_some_and(|v| v.0 == hash) =>
            {
                if let Some(entry) = self.shots.reopening.take() {
                    self.shots.closed.insert(0, entry);
                }
                self.error = Some(error);
                self.next_closed_pin();
            }
            Ok(Reply::Open(data))
                if data.action == Use::Restore && ticket == self.shots.session_ticket() =>
            {
                self.intent = Some(Intent::Picture(data));
                self.restore_next();
            }
            Ok(Reply::Open(data))
                if !matches!(data.action, Use::Restore | Use::Reopen)
                    && self.images()
                    && ticket == self.shots.generation =>
            {
                self.intent = Some(Intent::Picture(data))
            }
            Ok(Reply::Preview(id, pixels)) if self.images() && ticket == self.shots.generation => {
                if let Some(viewer) = self
                    .photos
                    .viewer
                    .as_mut()
                    .filter(|v| v.photo.is_none() && v.id == id)
                {
                    viewer.loaded(pixels);
                    return true;
                }
            }
            Err(e) if ticket == self.shots.session_ticket() || ticket == self.shots.generation => {
                self.error = Some(e);
                if ticket == self.shots.session_ticket() {
                    self.restore_next()
                }
            }
            _ => {}
        }
        false
    }
    fn save_shot_as(&mut self, id: String, name: String) {
        let owner = self.book.current.clone();
        let generation = self.shots.generation;
        // Don't load the encrypted image until a destination has been chosen.
        self.save_copy(name, move |a, dest| {
            if a.images()
                && !a.switching
                && a.book.current == owner
                && a.shots.generation == generation
                && a.shots.rows.iter().any(|row| row.entry.hash == id)
            {
                a.shot(Op::Save(id, dest));
            } else {
                a.error = Some("图片状态已变化，请重新选择。");
            }
        });
    }
    fn confirm_shot_removal(&mut self, id: String) {
        let generation = self.shots.generation;
        let owner = self.book.current.clone();
        self.panel = Some(Panel::confirm(
            "删除本机图片和已提取的文字？另存文件与待办附件会保留。",
            "删除图片",
            move |app| {
                if app.images()
                    && !app.switching
                    && app.book.current == owner
                    && app.shots.generation == generation
                    && app
                        .shots
                        .rows
                        .iter()
                        .any(|r| r.entry.hash == id && !r.entry.pinned)
                {
                    app.shot(Op::Remove(id));
                } else {
                    app.error = Some("图片状态已变化，请重新选择。");
                }
            },
        ));
    }
    pub fn shot_action(&mut self, button: Button) {
        if let Some(viewer) = &mut self.photos.viewer {
            match button {
                Button::FitPreview => viewer.view.reset(viewer.tall()),
                Button::RetryPreview if viewer.failed => {
                    viewer.failed = false;
                    self.error = None;
                    if let Some(photo) = &viewer.photo {
                        if !self
                            .worker
                            .send(Command::Photo(photos::Job::Load(photo.clone(), true)))
                        {
                            viewer.failed = true;
                        }
                    } else {
                        let hash = viewer.id.clone();
                        self.shot(Op::Read(hash, Use::Preview));
                    }
                }
                Button::CopyPreview if viewer.photo.is_none() => {
                    let guard = clip::Write::begin();
                    viewer.pending_copy = Some(guard);
                    let id = viewer.id.clone();
                    self.shot(Op::Read(id, Use::Copy(guard)));
                }
                Button::ReadPreview if viewer.photo.is_none() && viewer.image.is_some() => {
                    let id = viewer.id.clone();
                    let decoded = viewer.take_original();
                    self.photos.viewer = None;
                    self.controls = Default::default();
                    if decoded.is_some() {
                        self.intent = Some(Intent::Picture(Open {
                            action: Use::Ocr,
                            hash: id,
                            png: vec![],
                            decoded,
                            pose: Pose::at(0, 0),
                        }));
                    } else {
                        // Full resolution is required for small text in downsampled previews.
                        self.shot(Op::Read(id, Use::Ocr));
                    }
                }
                _ => {}
            }
            return;
        }
        if self.route.page != Page::Clipboard {
            return;
        }
        self.error = None;
        if button == Button::Switch {
            let visible = !self.shots.visible;
            if visible {
                self.records.pause_text();
                self.shots.restore_place();
                self.shots.visible = true;
                self.shots.changing();
            } else {
                self.shots.pause();
            }
            self.photos.viewer = None;
            self.controls = Controls::default();
            self.refresh_shots();
            return;
        }
        if !self.images() {
            return;
        }
        if (self.shots.changing || self.switching)
            && matches!(
                button,
                Button::View(_)
                    | Button::Menu(_)
                    | Button::More(_)
                    | Button::Copy(_)
                    | Button::Delete(_)
                    | Button::Page(_)
            )
        {
            return;
        }
        match button {
            Button::Copy(i) | Button::Delete(i) => {
                let Some(row) = self.shots.rows.get(i) else {
                    return;
                };
                let id = row.entry.hash.clone();
                if button == Button::Copy(i) {
                    self.shot(Op::Read(id, Use::Copy(clip::Write::begin())));
                } else if !row.entry.pinned {
                    self.confirm_shot_removal(id);
                }
            }
            Button::View(i) => {
                if let Some(r) = self.shots.rows.get(i) {
                    let id = r.entry.hash.clone();
                    self.photos.viewer = Some(photos::Viewer::history(
                        id.clone(),
                        r.entry.width,
                        r.entry.height,
                        self.shots.thumbs.image(r.key),
                    ));
                    self.controls = Controls::default();
                    self.shot(Op::Read(id, Use::Preview))
                }
            }
            Button::Menu(i) | Button::More(i) => {
                let Some(row) = self.shots.rows.get(i) else {
                    return;
                };
                let e = &row.entry;
                let id = e.hash.clone();
                let keep = e.keep;
                let pinned = e.pinned;
                let mut panel = Panel::new(format!("{}   {} × {}", row.label, e.width, e.height));
                let context = button == Button::Menu(i);
                if context {
                    let hash = id.clone();
                    panel.add("复制图片", move |a, _| {
                        a.shot(Op::Read(hash, Use::Copy(clip::Write::begin())))
                    });
                }
                for (label, action) in [
                    ("贴图到桌面", Use::Pin),
                    ("标注编辑", Use::Edit),
                    ("提取文字", Use::Ocr),
                    ("翻译图片", Use::Translate),
                    ("转为待办", Use::Todo),
                ] {
                    if action == Use::Pin && pinned {
                        continue;
                    }
                    let id = id.clone();
                    panel.add(label, move |a, _| a.shot(Op::Read(id, action)));
                }
                let save_id = id.clone();
                let name = export_name(shot_time(&e.created_at).unwrap_or_else(planner::now));
                panel.add("另存为…", move |a, _| a.save_shot_as(save_id, name));
                if let Some((connection, label)) = self.image_recipient() {
                    let key = id.clone();
                    panel.add(format!("发送到「{label}」"), move |a, _| {
                        if a.image_recipient().map(|v| v.0) == Some(connection) {
                            a.shot(Op::Read(key, Use::Send(connection)))
                        } else {
                            a.error = Some("手机连接已变化，请重新选择。")
                        }
                    });
                }
                let key = id.clone();
                panel.add(
                    if keep { "取消保留" } else { "保留图片" },
                    move |a, _| a.shot(Op::Keep(key, !keep)),
                );
                if context && !pinned {
                    panel.add("删除图片", move |a, _| a.confirm_shot_removal(id))
                }
                self.panel = Some(panel);
            }
            Button::Retention => self.shots.retention = !self.shots.retention,
            Button::Search => {
                self.shots.search = !self.shots.search;
                if !self.shots.search && !self.shots.query.is_empty() {
                    self.search_shots(String::new());
                }
            }
            Button::HidePins | Button::ShowPins => {
                self.shots.hidden = button == Button::HidePins;
                self.intent = Some(Intent::Pins(self.shots.hidden));
            }
            Button::Switch => {}
            _ => {
                match button {
                    Button::Keep(v) => {
                        if self.shots.kept == v {
                            return;
                        }
                        self.shots.remember();
                        self.shots.kept = v;
                        self.shots.restore_place();
                    }
                    Button::Page(next) => {
                        self.shots.scroll = 0.;
                        self.shots.restore_top = None;
                        if next {
                            self.shots.page += 1
                        } else {
                            self.shots.page = self.shots.page.saturating_sub(1)
                        }
                    }
                    Button::Clear => return self.search_shots(String::new()),
                    _ => return,
                }
                self.change_shots()
            }
        }
    }
    pub fn images_draw(&mut self, ui: &mut Ui, area: R, now: Instant) -> bool {
        let mut moving = false;
        let (rail, b) = ui.history_canvas(area);
        let p = ui.p;
        let a = Action::Shots;
        let state = &mut self.shots;
        let pins = if state.hidden {
            Button::ShowPins
        } else {
            Button::HidePins
        };
        let filters = state.has_kept || state.kept;
        let wide = rail.is_some();
        let scale = ui.c.text_scale();
        let short = !wide && area.h / scale < 390.;
        if !short {
            state.search = false
        } else if !state.query.is_empty() {
            state.search = true
        }
        let top = rail.map_or(b.y - 6., |side| side.y);
        let center = top + 16.;
        let mut right = b.x + b.w;
        if short && !state.search {
            right -= 33.;
            ui.mark(
                r(right, top, 32., 32.),
                a(Button::Search),
                "search",
                17.,
                p.ink,
            );
        }
        let mut y = b.y + 34.;
        let after_switch = if let Some(side) = rail {
            ui.history_switch(r(side.x, side.y, side.w, 32.), true);
            side.x + side.w + 20.
        } else {
            let tools = 1 + usize::from(state.pins) + usize::from(filters);
            let switch = ui.history_switch_width(right - b.x - tools as f32 * 33. - 4.);
            ui.history_switch(r(b.x, top, switch, 32.), true);
            b.x + switch + 2.
        };
        right -= 33.;
        let info = r(right, top, 32., 32.);
        ui.hit(a(Button::Retention), info, 7.);
        ui.c.material(
            "info_outline_rounded",
            info.mid().0,
            info.mid().1,
            20.,
            if state.retention { p.action } else { p.muted },
        );
        let label = if state.changing {
            "仅此电脑".to_owned()
        } else {
            format!("{} 张 · 仅此电脑", state.total)
        };
        let field_min = if wide { (230. * scale).min(318.) } else { 0. };
        let filter_w = if wide {
            (45. + 60. * scale).ceil()
        } else {
            33.
        };
        let count_width = ui.c.measure(&label, 13., 400).ceil() + 4.;
        // Reserve enough space for the total so typing a search does not
        // repeatedly resize the native text input as counts change.
        let space = right
            - after_switch
            - field_min
            - if filters { filter_w + 6. } else { 0. }
            - if state.pins { 35. } else { 0. };
        let full = if wide {
            (132. * scale).max(count_width)
        } else {
            count_width
        };
        if space >= full {
            ui.c.text(
                r(right - count_width, top, count_width, 32.),
                &label,
                13.,
                400,
                p.muted,
            );
            right -= full + 4.;
        }
        if state.pins {
            right -= 34.;
            ui.mark(
                r(right, top, 32., 32.),
                a(pins),
                if state.hidden { "eye" } else { "hidden" },
                17.,
                if state.hidden { p.action } else { p.muted },
            );
        }
        if filters {
            let action = a(Button::Keep(!state.kept));
            let icon = if state.kept {
                "material:bookmark_rounded"
            } else {
                "material:bookmark_outline_rounded"
            };
            if wide && right - after_switch > field_min + filter_w {
                right -= filter_w;
                ui.choice(
                    r(right, center - 17., filter_w, 34.),
                    action,
                    "只看保留",
                    icon,
                    state.kept,
                );
            } else {
                right -= 33.;
                ui.mark(
                    r(right, top, 32., 32.),
                    action,
                    icon,
                    19.,
                    if state.kept { p.action } else { p.muted },
                );
            }
        }
        if !short || state.search || !state.query.is_empty() {
            let h = ((20. * scale).round() + 14.).max(38.);
            let field = if wide {
                r(
                    after_switch,
                    center - h / 2.,
                    (right - after_switch - 12.).max(1.),
                    h,
                )
            } else {
                r(b.x, y, b.w, h)
            };
            ui.search(
                field,
                "搜索日期、尺寸或已提取的文字",
                self.edit_focused,
                if !state.query.is_empty() {
                    Some(a(Button::Clear))
                } else if short {
                    Some(a(Button::Search))
                } else {
                    None
                },
                None,
            );
            y = field.y + field.h + if wide { 18. } else { 12. };
        } else {
            y += 6.;
        }
        if state.retention {
            let h = if b.w < 565. { 54. } else { 38. };
            ui.c.label(r(b.x+2.,y,b.w-4.,h),"超过 30 天或总量超过 500 MB 自动清理，贴图和保留项除外。已提取的文字仅供本机搜索，随图片删除。",12.5,400,p.muted,false,3);
            y += h + 4.;
        }
        let bottom = b.y + b.h;
        let footer = if state.total > PAGE { 38. } else { 0. };
        let height = (bottom - y - footer).max(1.);
        let tiles = ((b.w + 12.) / (260. * scale.min(1.28)))
            .floor()
            .clamp(1., 5.) as usize;
        let tile_step = (((b.w + 12.) / tiles as f32 - 12.) * 0.58).clamp(150., 236.) + 56.;
        let compact = b.w < 470. || height < tile_step - 12.;
        let cols = if compact {
            ((b.w + 12.) / (354. * scale)).floor().clamp(1., 4.) as usize
        } else {
            tiles
        };
        let gap = if compact { 8. } else { 12. };
        let width = (b.w + gap) / cols as f32;
        let step = if compact {
            (46. + 32. * scale).min(height.max(64.)).round() + gap
        } else {
            tile_step
        };
        ui.inputs.max_scroll =
            (state.rows.len().div_ceil(cols) as f32 * step - gap - height).max(0.);
        if !state.changing {
            let layout = (cols, step);
            let anchor = state.restore_top.take().or_else(|| {
                if state.layout != Some(layout) {
                    state.position()
                } else {
                    None
                }
            });
            if let Some((key, part)) = anchor {
                if let Some(i) = state.rows.iter().position(|row| row.key == key) {
                    state.scroll = ((i / cols) as f32 + part) * step;
                }
            }
            state.layout = Some(layout);
            state.scroll = state.scroll.clamp(0., ui.inputs.max_scroll);
        }
        state.viewport = r(b.x, y, b.w, height);
        ui.c.clip(state.viewport);
        if state.rows.is_empty() {
            let mid = y + height * 0.5;
            let key = self.preferences.run.screen.name(0);
            let (title, hint) = if state.fetching {
                ("正在读取图片…", String::new())
            } else if !state.query.is_empty() {
                ("没有匹配的图片", String::new())
            } else if state.kept {
                ("暂无保留的图片", "从图片菜单中选择“保留图片”。".into())
            } else {
                ("完成的截图会出现在这里", format!("按 {key} 截图。"))
            };
            if height > 118. && !state.fetching {
                ui.c.icon("command:screenshot", b.mid().0, mid - 37., 34., None);
            }
            ui.c.center(r(b.x, mid - 12., b.w, 28.), title, 15., 500, p.ink);
            if height >= 76. {
                ui.c.center(r(b.x, mid + 15., b.w, 22.), &hint, 13., 400, p.muted);
            }
        }
        let mut wanted = Vec::new();
        let mut near = [0u128; 10];
        let mut neighbors = 0;
        for (i, row) in state.rows.iter().enumerate() {
            let rect = r(
                b.x + (i % cols) as f32 * width,
                y + (i / cols) as f32 * step - state.scroll,
                width - gap,
                step - gap,
            );
            let top = y.max(rect.y);
            let end = (y + height).min(rect.y + rect.h);
            if end <= top {
                // Only the immediately adjacent rows of this exact result
                // page are eligible for reuse. No hidden image is requested.
                if neighbors < near.len()
                    && rect.y + rect.h > y - step
                    && rect.y < y + height + step
                {
                    near[neighbors] = row.key;
                    neighbors += 1;
                }
                continue;
            }
            let preview = if compact {
                r(rect.x, rect.y, (rect.w * 0.30).min(125.).round(), rect.h)
            } else {
                r(rect.x, rect.y, rect.w, rect.h - 44.)
            };
            ui.c.shadow(rect, 12., 0, 0.047, 6, 2.);
            ui.c.round(rect, 12., p.paper);
            ui.c.round(preview, 12., p.canvas);
            let hot = !state.changing && [ui.inputs.hot, ui.inputs.down, ui.inputs.focus]
                .into_iter().flatten().any(|v| matches!(v, Action::Shots(Button::View(n) | Button::Menu(n) | Button::More(n) | Button::Copy(n) | Button::Delete(n)) if n==i));
            let (progress, anim) = state.hover.entry(row.key).or_default().frame(
                u8::from(hot) as f32,
                now,
                self.motion,
                180.,
            );
            moving |= anim;
            let image = preview.inset(if compact { 5. } else { 9. });
            wanted.push((row.key, row));
            ui.c.with_scale(image.mid(), 1. + progress * 0.018, |c| {
                if state.thumbs.draw(row.key, c, image) == Some(false) {
                    c.center(image, "图片不可用", 13., 400, p.muted);
                }
            });
            if !state.changing {
                ui.hit(a(Button::View(i)), r(rect.x, top, rect.w, end - top), 10.);
            }
            if !compact {
                ui.separator(r(rect.x + 1., rect.y + preview.h - 1., rect.w - 2., 1.));
            }
            ui.c.rim(rect, 12., p.line, 0.75);
            if row.entry.pinned || row.entry.keep {
                let tone = if row.entry.pinned {
                    p.action
                } else if p.dark {
                    0x22c55e
                } else {
                    0x1b743d
                };
                let badge_w = (42. * scale + 10.).ceil();
                let badge = r(
                    rect.x + rect.w - badge_w - 8.,
                    rect.y + if compact { 7. } else { 9. },
                    badge_w,
                    24.,
                );
                ui.c.shadow(badge, 12., 0, 0.10, 6, 1.5);
                ui.c.round_a(badge, 12., p.paper, 0.92);
                ui.c.rim(
                    badge,
                    12.,
                    crate::graphics::blend(p.paper, tone, 0.28),
                    0.95,
                );
                ui.c.center(
                    badge,
                    if row.entry.pinned {
                        "贴图中"
                    } else {
                        "已保留"
                    },
                    12.,
                    600,
                    tone,
                );
            }
            let copied = state.copied.as_ref() == Some(&row.entry.hash);
            let right = rect.x + rect.w - 4.;
            let cy = rect.y + rect.h - if compact { 20. } else { 22. };
            let x = if compact {
                preview.x + preview.w + 12.
            } else {
                rect.x + 12.
            };
            let button = if compact { 34. } else { 36. };
            // Keep metadata in place for the whole fade, including the resting frame.
            let actions = if row.entry.pinned { 2. } else { 3. };
            let label_width = (right - actions * button - x - 4.).max(1.);
            let stamp = row.label[5..].replace('-', "/");
            let size = format!("{} × {}", row.entry.width, row.entry.height);
            if compact {
                let w = right
                    - x
                    - if row.entry.pinned || row.entry.keep {
                        48. * scale + 10.
                    } else {
                        0.
                    };
                ui.c.text(r(x, rect.y + 3., w, rect.h - 37.), &stamp, 14., 500, p.ink);
            }
            let label = if copied {
                "已复制图片".to_owned()
            } else if compact {
                size
            } else {
                let full = format!("{stamp} · {size}");
                if ui.c.measure(&full, 13., 400) <= label_width {
                    full
                } else {
                    stamp
                }
            };
            ui.c.text(
                r(x, cy - 17., label_width, 34.),
                &label,
                13.,
                400,
                if copied { p.action } else { p.supporting() },
            );
            let mut edge = right;
            for (action, icon) in [
                (Button::More(i), "more_horiz_rounded"),
                (Button::Delete(i), "delete_outline_rounded"),
                (
                    Button::Copy(i),
                    if copied {
                        "check_rounded"
                    } else {
                        "copy_outlined"
                    },
                ),
            ] {
                let more = action == Button::More(i);
                let remove = action == Button::Delete(i);
                if (remove && row.entry.pinned) || (!more && !hot && progress <= 0.) {
                    continue;
                }
                edge -= button;
                let hit = r(edge, cy - button * 0.5, button, button);
                if hit.y < top || hit.y + hit.h > end {
                    continue;
                }
                if !state.changing && (more || hot) {
                    ui.hit(a(action), hit, 8.);
                }
                let hover = ui.inputs.hot == Some(a(action));
                let ink = if hover && remove {
                    p.danger
                } else if hover || (copied && !more && !remove) {
                    p.action
                } else {
                    p.supporting()
                };
                ui.c.material(
                    icon,
                    hit.mid().0,
                    cy,
                    if more { 19. } else { 17. },
                    if more {
                        ink
                    } else {
                        crate::graphics::blend(p.paper, ink, progress)
                    },
                );
            }
        }
        if state.changing && !state.rows.is_empty() {
            ui.c.round_a(state.viewport, 0., p.paper, 0.42);
        }
        ui.c.pop();
        ui.scrollbar(
            ScrollPane::Images,
            state.viewport,
            state.scroll,
            ui.inputs.max_scroll,
            14.,
            if p.dark { 0.28 } else { 0.15 },
        );
        let owner = self.disk.hwnd;
        state
            .thumbs
            .history(&wanted, &near[..neighbors], Row::thumbnail, move || {
                if owner != 0 {
                    unsafe {
                        windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(
                            owner as _,
                            THUMB_READY,
                            0,
                            0,
                        );
                    }
                }
            });
        if footer > 0. && !state.changing {
            ui.c.text(
                r(b.x, bottom - 30., b.w - 80., 30.),
                &format!("第 {} / {} 页", state.page + 1, state.total.div_ceil(PAGE)),
                13.,
                400,
                p.muted,
            );
            for (i, (next, enabled, icon)) in [
                (false, state.page > 0, "chevron_left_rounded"),
                (
                    true,
                    (state.page + 1) * PAGE < state.total,
                    "chevron_right_rounded",
                ),
            ]
            .into_iter()
            .enumerate()
            {
                let key = r(b.x + b.w - 66. + i as f32 * 36., bottom - 30., 30., 30.);
                ui.c.rim(key, 8., p.line, 0.75);
                if enabled {
                    ui.hit(a(Button::Page(next)), key, 8.);
                }
                ui.c.material(
                    icon,
                    key.mid().0,
                    key.mid().1,
                    17.,
                    if enabled {
                        p.supporting()
                    } else {
                        crate::graphics::blend(p.paper, p.muted, 0.38)
                    },
                );
            }
        }
        moving
    }
}
