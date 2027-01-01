//! In-process reader for a versioned, user-selected document. Input paths
//! are resolved by the owning collection, never from a label or cell.
use super::*;
use documents::Content;
mod movie;
mod visual;
pub(super) use visual::MediaButton;
pub const MOVIE_FRAME: u32 = WM_APP + 0x675;
mod sheet;
use std::{
    path::PathBuf,
    sync::{
        mpsc::{self, Receiver, TryRecvError},
        Arc, Mutex,
    },
};
pub const READY: u32 = WM_APP + 0x672;
pub const READ_HINT: usize = 0x28d;
type Result<T> = std::result::Result<T, &'static str>;
const CHANGED: &str = "文件已变化或移走，请重新选择。";
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Button {
    Close,
    Expand,
    Open,
    Locate,
    Save,
    Copy,
    Page(bool),
    Visual(MediaButton),
    Content,
}
impl Button {
    pub fn name(self) -> &'static str {
        match self {
            Self::Close => "关闭预览",
            Self::Expand => "展开预览",
            Self::Open => "系统打开",
            Self::Locate => "所在文件夹",
            Self::Save => "另存为",
            Self::Copy => "复制预览内容",
            Self::Page(true) => "下一页",
            Self::Page(false) => "上一页",
            Self::Visual(op) => op.name(),
            Self::Content => "文件预览",
        }
    }
}
#[derive(Clone)]
pub(super) enum Origin {
    Transfer(u128),
    Phone {
        session: u64,
        epoch: u64,
        index: usize,
        hold: Option<Arc<link::gallery::TempFile>>,
        stream: Option<Arc<link::gallery::Stream>>,
    },
    Favorite(Arc<str>, i64, bool),
    Task(planner::Attachment),
    Disk(u64, usize),
}
#[derive(Clone)]
pub(super) struct Request {
    pub name: String,
    pub path: PathBuf,
    pub origin: Origin,
    pub len: u64,
    pub hash: Option<String>,
}
impl Origin {
    // Only linked originals have a useful public
    // folder. Do not send someone to a cache or editable managed copy.
    fn offer_folder(&self) -> bool {
        matches!(self, Self::Favorite(_, _, false) | Self::Disk(..))
    }
}
impl Request {
    fn open_media(&self) -> Result<std::fs::File> {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        if !self.path.is_absolute()
            || !disk::scan::plain_path(&self.path)
            || !documents::regular(&self.path)
            || self
                .path
                .file_name()
                .is_none_or(|v| !documents::video(&v.to_string_lossy()))
        {
            return Err(CHANGED);
        }
        let file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&self.path)
            .map_err(|_| CHANGED)?;
        let meta = file.metadata().map_err(|_| CHANGED)?;
        if !meta.is_file()
            || meta.file_attributes() & (0x400 | 0x1000) != 0
            || meta.len() == 0
            || self.len != 0 && meta.len() != self.len
        {
            return Err(CHANGED);
        }
        Ok(file)
    }
    pub(super) fn read(&self, page: u32) -> Result<Content> {
        let path = &self.path;
        let stat = || {
            use std::os::windows::fs::MetadataExt;
            let meta = std::fs::symlink_metadata(path).map_err(|_| CHANGED)?;
            if !meta.is_file()
                || meta.file_attributes() & (0x400 | 0x1000) != 0
                || path.parent().is_none_or(|v| v.is_symlink())
            {
                return Err(CHANGED);
            }
            Ok((meta.len(), meta.last_write_time(), meta.creation_time()))
        };
        let initial = stat()?;
        if self.len != 0 && self.len != initial.0 {
            return Err(CHANGED);
        }
        if initial.0 > 32 << 20 {
            return Err("文件较大，请用默认应用打开。");
        }
        let bytes = store::bounded(path, 32 << 20).map_err(|_| CHANGED)?;
        if bytes.len() as u64 != initial.0 {
            return Err(CHANGED);
        }
        if let Some(hash) = &self.hash {
            if !hash.is_empty() && !store::digest(&bytes)?.eq_ignore_ascii_case(hash) {
                return Err(CHANGED);
            }
        }
        let result = documents::inspect(&self.name, &bytes, page)?;
        if initial != stat()? {
            return Err(CHANGED);
        }
        Ok(result)
    }
}
pub(super) struct Inspector {
    request: Request,
    receiver: Option<Receiver<Result<Content>>>,
    waiting: bool,
    hint_after: Option<Instant>,
    pdf_goal: Option<u32>,
    wheel_units: i32,
    last_wheel: Option<std::time::Instant>,
    content: Option<Content>,
    error: Option<&'static str>,
    pub full: bool,
    pub area: R,
    scroll: f32,
    max: f32,
    x: f32,
    limit: f32,
    sheet: sheet::Sheet,
    pub picture: photos::Viewport,
    visual: Option<Box<visual::Visual>>,
}
#[cfg(test)]
pub(super) fn test_phone_movie(stream: Arc<link::gallery::Stream>) -> impl FnMut() -> bool {
    let mut player = movie::Player::open(
        0,
        Request {
            name: "手机测试.mp4".into(),
            path: PathBuf::new(),
            hash: None,
            len: stream.size,
            origin: Origin::Phone {
                session: 1,
                epoch: 1,
                index: 0,
                stream: Some(stream),
                hold: None,
            },
        },
        0.,
    )
    .unwrap();
    move || {
        player.receive();
        assert_eq!(player.status.error, None);
        player.has_frame()
    }
}
// Only store wake-up destinations. The current inspector owns the pending
// request, so replacing it never queues a stale path or holds a decoded page.
#[derive(Default)]
struct Readers {
    running: usize,
    waiting: Vec<usize>,
}
impl Readers {
    fn reserve(&mut self, owner: usize) -> bool {
        if self.running < 2 {
            self.running += 1;
            true
        } else {
            if !self.waiting.contains(&owner) {
                self.waiting.push(owner)
            }
            false
        }
    }
    fn release(&mut self) -> Vec<usize> {
        self.running -= 1;
        std::mem::take(&mut self.waiting)
    }
}
static READING: Mutex<Readers> = Mutex::new(Readers {
    running: 0,
    waiting: Vec::new(),
});
struct Permit;
impl Permit {
    fn acquire(owner: usize) -> Option<Self> {
        let ok = READING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .reserve(owner);
        if ok {
            Some(Self)
        } else {
            None
        }
    }
}
#[cfg(test)]
pub(super) fn hold_readers() -> impl Sized {
    [Permit::acquire(0), Permit::acquire(0)]
}
fn wake_reader(owner: usize) {
    if owner != 0 {
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW(owner as _, READY, 0, 0);
        }
    }
}
impl Drop for Permit {
    fn drop(&mut self) {
        let waiting = READING.lock().unwrap_or_else(|e| e.into_inner()).release();
        for owner in waiting {
            wake_reader(owner);
        }
    }
}
#[test]
fn preview_burst_keeps_two_readers_and_only_one_wakeup_per_window() {
    let mut readers = Readers::default();
    assert!(readers.reserve(1));
    assert!(readers.reserve(1));
    for _ in 0..20 {
        assert!(!readers.reserve(1))
    }
    assert!(!readers.reserve(2));
    assert_eq!(readers.release(), vec![1, 2]);
    assert!(readers.reserve(2));
    assert!(!readers.reserve(1));
    assert_eq!(readers.release(), vec![1]);
    assert!(readers.release().is_empty());
    assert_eq!(readers.running, 0);
}
impl Inspector {
    pub fn pending_hint(&self) -> bool {
        self.hint_after.is_some() && (self.waiting || self.receiver.is_some())
    }
    pub fn hint_due(&mut self) -> bool {
        if self.hint_after.is_some_and(|due| Instant::now() < due) {
            return false;
        }
        self.hint_after = None;
        true
    }
    fn start(&mut self, owner: usize, page: u32) {
        if self.receiver.is_some() {
            return;
        }
        self.error = None;
        if !self.waiting && self.content.is_none() && owner != 0 {
            let due = Instant::now() + std::time::Duration::from_millis(160);
            let timer = unsafe {
                windows_sys::Win32::UI::WindowsAndMessaging::SetTimer(
                    owner as _, READ_HINT, 160, None,
                )
            };
            self.hint_after = (timer != 0).then_some(due);
        }
        let Some(permit) = Permit::acquire(owner) else {
            self.waiting = true;
            return;
        };
        self.waiting = false;
        let (tx, rx) = mpsc::sync_channel(1);
        let source = self.request.clone();
        let work = std::thread::Builder::new()
            .name("mori-document".into())
            .spawn(move || {
                let answer = source.read(page);
                drop(permit);
                if tx.send(answer).is_ok() {
                    wake_reader(owner);
                }
            });
        if work.is_ok() {
            self.receiver = Some(rx)
        } else {
            self.error = Some("暂时无法读取预览。")
        }
    }
    pub fn task_file(&self) -> Option<&planner::Attachment> {
        if let Origin::Task(file) = &self.request.origin {
            Some(file)
        } else {
            None
        }
    }
    pub fn transfer(&self) -> Option<u128> {
        if let Origin::Transfer(id) = &self.request.origin {
            Some(*id)
        } else {
            None
        }
    }
    fn active(&self, app: &App) -> bool {
        if app.switching {
            return false;
        }
        match &self.request.origin {
            Origin::Phone {
                session,
                epoch,
                index,
                ..
            } => {
                app.route.page == Page::Files
                    && app.file_view.album
                    && app.peer.as_ref().is_some_and(|peer| {
                        peer.connection() == Some(*session)
                            && peer.gallery().and_then(|g| g.viewer_key()) == Some((*epoch, *index))
                    })
            }
            Origin::Transfer(id) => {
                app.file_mode() && app.file_path(*id).as_ref() == Some(&self.request.path)
            }
            Origin::Favorite(id, stamp, _) => {
                app.route.page == Page::Favorites
                    && app.records.current_file(id, *stamp, &self.request.path)
            }
            Origin::Task(file) => app.route.page == Page::Todo && app.plan.current_file(file),
            Origin::Disk(g, id) => {
                app.route.page == Page::Disk && app.disk.has_node(*g, *id)
            }
        }
    }
    pub fn excerpt(&self, app: &App) -> Option<(Arc<str>, bool, f32)> {
        if !self.active(app) || app.panel.is_some() || app.photos.viewer.is_some() {
            return None;
        }
        let Content::Text {
            value, table: None, ..
        } = self.content.as_ref()?
        else {
            return None;
        };
        let ext = self.request.name.rsplit('.').next()?.to_ascii_lowercase();
        let code = !matches!(ext.as_str(), "txt" | "md" | "markdown" | "docx" | "pptx");
        let em = match (self.full, code) {
            (true, true) => 13.5,
            (true, false) => 15.,
            (false, true) => 12.,
            (false, false) => 12.5,
        };
        Some((value.clone(), code, em))
    }
    pub fn dark_stage(&self) -> bool {
        self.visual()
            || self.task_file().is_some_and(|f| {
                f.name.to_ascii_lowercase().ends_with(".pdf") || documents::photo(&f.name)
            })
    }
    pub fn media(&self) -> bool {
        self.full
            && (matches!(
                self.content,
                Some(Content::Picture(_) | Content::Pdf { .. })
            ) || self.visual.as_ref().is_some_and(|v| v.has_thumbnail()))
    }
    pub fn zoom_at(&mut self, x: f32, y: f32, steps: f32, control: bool) -> bool {
        if self.media()
            && (control
                || !self.picture.tall
                    && (matches!(self.content, Some(Content::Picture(_))) || self.visual.is_some()))
            && self.picture.area.contains(x, y)
        {
            self.picture
                .zoom(x, y, steps, if self.visual.is_some() { 8. } else { 6. });
            return true;
        }
        false
    }
    fn target_pdf(&self) -> Option<(u32, u32)> {
        match self.content.as_ref()? {
            Content::Pdf { page, pages, .. } if *pages > 1 => {
                Some((self.pdf_goal.unwrap_or(*page), *pages))
            }
            _ => None,
        }
    }
    fn page_by(&mut self, owner: usize, step: i32) {
        let Some((current, pages)) = self.target_pdf() else {
            return;
        };
        let next = current.saturating_add_signed(step).min(pages - 1);
        if next == current {
            return;
        }
        self.pdf_goal = Some(next);
        if self.receiver.is_none() && !self.waiting {
            self.start(owner, next);
            if self.receiver.is_none() && !self.waiting {
                self.pdf_goal = None;
            }
        }
    }
    pub fn page_key(&mut self, owner: usize, next: bool) -> bool {
        if self.target_pdf().is_none() || self.picture.scale > 1.001 || self.picture.dragging() {
            return false;
        }
        self.wheel_units = 0;
        self.page_by(owner, if next { 1 } else { -1 });
        true
    }
    pub fn page_wheel(&mut self, owner: usize, delta: i16) -> bool {
        if self.target_pdf().is_none() || self.picture.scale > 1.001 || self.picture.dragging() {
            self.wheel_units = 0;
            return false;
        }
        // A short touchpad movement can arrive in many sub-notch messages.
        // Reversing direction or starting a new gesture cancels any remainder.
        let now = std::time::Instant::now();
        let step = -i32::from(delta);
        if self.wheel_units.signum() != step.signum()
            || self
                .last_wheel
                .is_none_or(|t| now.duration_since(t).as_millis() > 360)
        {
            self.wheel_units = 0;
        }
        self.last_wheel = Some(now);
        self.wheel_units += step;
        let pages = self.wheel_units / 120;
        self.wheel_units %= 120;
        if pages != 0 {
            self.page_by(owner, pages);
        }
        true
    }
    #[cfg(test)]
    pub fn visible_page(&self) -> Option<u32> {
        match &self.content {
            Some(Content::Pdf { page, .. }) => Some(*page),
            _ => None,
        }
    }
    pub fn scroll(&mut self, horizontal: bool, dy: f32) {
        if self.media() {
            if horizontal {
                self.picture.pan(-dy, 0.)
            } else {
                self.picture.pan(0., -dy)
            }
            return;
        }
        if horizontal || self.max == 0. && self.limit > 0. {
            self.x = (self.x + dy).clamp(0., self.limit)
        } else {
            self.scroll = (self.scroll + dy).clamp(0., self.max)
        }
    }
    #[cfg(test)]
    pub fn loaded(&self) -> bool {
        self.content.is_some() && self.receiver.is_none() && !self.waiting
    }
}
impl App {
    pub fn inspect(
        &mut self,
        origin: Origin,
        path: PathBuf,
        name: String,
        len: u64,
        hash: Option<String>,
    ) {
        self.inspect_request(Request {
            name,
            path,
            origin,
            len,
            hash,
        })
    }
    pub fn inspect_request(&mut self, request: Request) {
        let visual = self.visual_for(&request);
        if visual.is_none()
            && !documents::previewable(&request.name)
        {
            self.error = Some("暂不支持预览此格式。");
            return;
        }
        let mut state = Inspector {
            request,
            full: visual.is_some() || !matches!(self.route.page, Page::Files | Page::Disk),
            visual,
            content: None,
            receiver: None,
            waiting: false,
            hint_after: None,
            pdf_goal: None,
            wheel_units: 0,
            last_wheel: None,
            error: None,
            area: r(0., 0., 0., 0.),
            scroll: 0.,
            max: 0.,
            x: 0.,
            limit: 0.,
            sheet: Default::default(),
            picture: Default::default(),
        };
        if !state.active(self) {
            self.error = Some(CHANGED);
            return;
        }
        if !matches!(state.request.origin, Origin::Phone { .. }) {
            if state.is_video() {
                state.open_video(self.disk.hwnd);
            } else {
                state.start(self.disk.hwnd, 0);
            }
        }
        self.preview = Some(state);
        self.controls = Controls::default()
    }
    pub fn document_ready(&mut self) {
        let Some(state) = self.preview.as_ref() else {
            return;
        };
        if state.waiting {
            if !state.active(self) {
                self.preview = None;
                self.error = Some(CHANGED);
                return;
            }
            let state = self.preview.as_mut().unwrap();
            let goal = state.pdf_goal.unwrap_or(0);
            if matches!(&state.content,Some(Content::Pdf{page,..}) if *page==goal) {
                state.waiting = false;
                state.pdf_goal = None;
                return;
            }
            state.start(self.disk.hwnd, goal);
            if !state.waiting && state.receiver.is_none() {
                state.pdf_goal = None
            }
            return;
        }
        let Some(rx) = state.receiver.as_ref() else {
            return;
        };
        let reply = match rx.try_recv() {
            Ok(data) => data,
            Err(TryRecvError::Empty) => return,
            Err(_) => Err("预览已中止。"),
        };
        if !state.active(self) {
            self.preview = None;
            self.error = Some(CHANGED);
            return;
        }
        let state = self.preview.as_mut().unwrap();
        state.receiver = None;
        state.hint_after = None;
        if let Some(goal) = state.pdf_goal {
            if let Ok(Content::Pdf { page, pages, .. }) = &reply {
                // Render at most one page at once. Skip intermediate replies if
                // the user moved the wheel again before decoding completed.
                if *page != goal && goal < *pages {
                    if matches!(&state.content,Some(Content::Pdf{page:shown,..}) if *shown==goal) {
                        state.pdf_goal = None;
                    } else {
                        state.start(self.disk.hwnd, goal);
                        if state.receiver.is_none() && !state.waiting {
                            state.pdf_goal = None;
                        }
                    }
                    return;
                }
            }
            state.pdf_goal = None;
        }
        match reply {
            Ok(value) => {
                state.content = Some(value);
                state.sheet = Default::default();
                state.scroll = 0.;
                state.x = 0.;
                state.picture = Default::default();
            }
            Err(err) if err != CHANGED && matches!(state.content, Some(Content::Pdf { .. })) => {
                self.error = Some(err);
            }
            Err(err) => {
                state.content = None;
                state.picture = Default::default();
                state.error = Some(err);
            }
        }
    }
    pub fn preview_action(&mut self, b: Button) {
        let Some(preview) = self.preview.as_ref() else {
            return;
        };
        if b == Button::Save {
            if preview.active(self) {
                self.save_preview_copy()
            } else {
                self.error = Some(CHANGED)
            }
            return;
        }
        if b == Button::Locate && !preview.request.origin.offer_folder() {
            return;
        }
        if preview.visual.is_some() {
            self.visual_action(b);
            return;
        }
        if b == Button::Close {
            if preview.full && preview.transfer().is_some() {
                let p = self.preview.as_mut().unwrap();
                p.full = false;
                p.picture.reset(false);
            } else {
                self.preview = None
            }
        } else {
            if !preview.active(self) {
                self.preview = None;
                self.error = Some(CHANGED);
                return;
            }
            let view = self.preview.as_mut().unwrap();
            match b {
                Button::Open | Button::Locate => match &view.request.origin {
                    Origin::Task(f) => {
                        let file = f.clone();
                        self.request(Command::OpenFile(file))
                    }
                    _ if b == Button::Locate || documents::viewable(&view.request.name) => {
                        self.intent =
                            Some(Intent::File(view.request.path.clone(), b == Button::Locate))
                    }
                    _ => {}
                },
                Button::Expand => {
                    view.full = true;
                    view.picture.reset(false);
                }
                Button::Copy => {
                    if let Some(Content::Text { value, .. }) = &view.content {
                        if !value.is_empty() {
                            self.intent = Some(Intent::Copy(value.to_string(), false))
                        }
                    }
                }
                Button::Page(next) => {
                    view.wheel_units = 0;
                    view.page_by(self.disk.hwnd, if next { 1 } else { -1 });
                }
                Button::Content => {
                    if !view.full {
                        view.full = true
                    } else if matches!(
                        view.content,
                        Some(Content::Picture(_) | Content::Pdf { .. })
                    ) {
                        if view.picture.scale > 1. {
                            view.picture.reset(false);
                        } else {
                            let (x, y) = view.picture.area.mid();
                            view.picture.zoom(x, y, 2f32.log(1.25), 6.);
                        }
                        view.x = 0.;
                        view.scroll = 0.;
                    }
                }
                Button::Close | Button::Save | Button::Visual(_) => {}
            }
        }
        self.controls = Controls::default()
    }
}
impl Inspector {
    pub fn draw(&mut self, ui: &mut Ui, slot: R) {
        let p = ui.p;
        let a = Action::Preview;
        self.area = slot;
        if self.visual.is_some() {
            self.draw_visual(ui, slot);
            return;
        }
        ui.inputs.areas.push((a(Button::Content), slot));
        if let Some(file) = self.task_file() {
            let hint = match &self.content {
                Some(Content::Text { excerpt: true, .. }) => "部分预览",
                _ => "",
            };
            let body = attachments::reader_header(ui, file, slot, a(Button::Close), hint);
            let text = matches!(&self.content, Some(Content::Text { .. }));
            self.draw_body(ui, if text { body.inset(16.) } else { body });
            return;
        }
        let mut right = slot.x + slot.w - 8.;
        let y = slot.y + 8.;
        let mut x = slot.x + 12.;
        let wide = slot.w >= 650.;
        let text = matches!(&self.content,Some(Content::Text{value,..}) if !value.is_empty());
        let excerpt = matches!(&self.content, Some(Content::Text { excerpt: true, .. }));
        let ext = self
            .request
            .name
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let label = match ext.as_str() {
            "docx" => "正文节选",
            "xlsx" => "工作表节选",
            "pptx" => "幻灯片节选",
            _ => "文件预览",
        };
        let mut detail = files::size(self.request.len);
        if excerpt {
            detail.push_str(" · ");
            detail.push_str(if label == "文件预览" {
                "部分预览"
            } else {
                label
            });
        }
        if self.full {
            if wide {
                ui.choice(r(x, y, 78., 36.), a(Button::Close), "返回", "back", false);
                x += 89.
            } else {
                ui.mark(r(x, y, 32., 34.), a(Button::Close), "back", 17., p.muted);
                x += 38.
            }
            if documents::viewable(&self.request.name) {
                let w = if wide { 112. } else { 34. };
                right -= w;
                if wide {
                    ui.primary(
                        r(right, y, w, 35.),
                        a(Button::Open),
                        "系统打开",
                        "open",
                        true,
                    )
                } else {
                    ui.mark(r(right, y, w, 34.), a(Button::Open), "open", 17., p.action)
                }
                right -= 6.
            }
            {
                let (action, label, glyph, extent) = if self.request.origin.offer_folder() {
                    (
                        Button::Locate,
                        "所在文件夹",
                        "material:folder_open_rounded",
                        124.,
                    )
                } else {
                    (Button::Save, "另存为", "material:save_alt", 99.)
                };
                let w = if wide { extent } else { 34. };
                right -= w;
                if wide {
                    ui.choice(r(right, y, w, 35.), a(action), label, glyph, false)
                } else {
                    ui.mark(r(right, y, w, 34.), a(action), glyph, 17., p.muted)
                }
                right -= 6.;
            }
        } else {
            for (act, key) in [
                (Button::Close, "close"),
                (Button::Expand, "material:arrow_outward_rounded"),
            ] {
                right -= 32.;
                ui.mark(r(right, y, 31., 31.), a(act), key, 16., p.muted)
            }
        }
        if text {
            let expanded = self.full && wide;
            let w = if expanded {
                if excerpt {
                    125.
                } else {
                    104.
                }
            } else {
                33.
            };
            right -= w;
            if expanded {
                ui.choice(
                    r(right, y, w, 35.),
                    a(Button::Copy),
                    if excerpt {
                        "复制预览部分"
                    } else {
                        "复制文本"
                    },
                    "copy",
                    false,
                )
            } else {
                ui.mark(r(right, y, w, 31.), a(Button::Copy), "copy", 16., p.muted)
            }
        }
        if self.full {
            ui.c.file_name(
                r(x, y - 3., right - x - 5., 23.),
                &self.request.name,
                14.5,
                600,
                p.ink,
            );
            ui.c.text(
                r(x, y + 20., right - x - 5., 18.),
                &detail,
                12.,
                400,
                p.muted,
            )
        } else {
            ui.c.text(
                r(x, y, right - x - 4., 30.),
                if slot.h < 115. {
                    &self.request.name
                } else {
                    label
                },
                15.,
                600,
                p.ink,
            );
            if slot.h >= 115. {
                ui.c.file_name(
                    r(x, y + 28., slot.w - 24., 21.),
                    &self.request.name,
                    12.5,
                    400,
                    p.muted,
                );
            }
        }
        let pad = if self.full {
            if matches!(self.content, Some(Content::Text { .. })) {
                ((slot.w - 920.) * 0.5).max(14.)
            } else {
                12.
            }
        } else {
            10.
        };
        let top = slot.y
            + if self.full {
                69.
            } else if slot.h < 115. {
                44.
            } else {
                65.
            };
        let mut body = r(
            slot.x + pad,
            top,
            slot.w - 2. * pad,
            slot.y + slot.h - top - 10.,
        );
        if body.h < 23. {
            return;
        }
        if self.full {
            if matches!(self.content, Some(Content::Text { .. })) {
                ui.c.round(body, 14., if p.dark { 0x14151b } else { p.paper });
                body = body.inset(20.)
            }
        } else {
            ui.c.round(body, 10., crate::graphics::blend(p.paper, p.canvas, 0.57));
        }
        self.draw_body(ui, body);
    }
    fn draw_body(&mut self, ui: &mut Ui, mut body: R) {
        let p = ui.p;
        let a = Action::Preview;
        if body.h < 8. {
            return;
        }
        if let Some(e) = self.error {
            ui.c.center(body, e, 13., 500, p.muted);
            return;
        }
        let Some(content) = &self.content else {
            if self.hint_after.is_none() {
                ui.c.center(body, "正在读取…", 13., 500, p.muted);
            }
            return;
        };
        if let Content::Pdf { page, pages, .. } = content {
            if *pages > 1 {
                if body.h < 60. {
                    return;
                }
                body.h -= 38.;
                let target = self.pdf_goal.unwrap_or(*page);
                let pending = self.pdf_goal.is_some();
                ui.c.center(
                    r(body.x, body.y + body.h + 6., body.w, 30.),
                    &format!("{} / {pages}", target + 1),
                    12.5,
                    500,
                    if pending { p.action } else { p.muted },
                );
                if pending {
                    ui.c.round(
                        r(body.mid().0 - 9., body.y + body.h + 34., 18., 2.),
                        1.,
                        p.action,
                    );
                }
                for (next, enabled) in [(false, target > 0), (true, target + 1 < *pages)] {
                    if enabled {
                        let hit = r(
                            body.mid().0 + if next { 46. } else { -80. },
                            body.y + body.h + 5.,
                            34.,
                            30.,
                        );
                        ui.mark(
                            hit,
                            a(Button::Page(next)),
                            if next { "right" } else { "left" },
                            14.,
                            p.ink,
                        )
                    }
                }
            }
        }
        ui.c.clip(body);
        match content {
            Content::Text {
                table: Some(rows), ..
            } => {
                self.sheet.paint(
                    ui,
                    rows,
                    body,
                    self.full,
                    &mut self.x,
                    &mut self.scroll,
                    &mut self.limit,
                    &mut self.max,
                );
            }
            Content::Text { value, .. } => {
                self.limit = 0.;
                self.max = 0.;
                let field = if self.full { body } else { body.inset(11.) };
                if value.is_empty() {
                    ui.c.text(
                        r(field.x, field.y, field.w, 23.),
                        "（空文件）",
                        if self.full { 15. } else { 12.5 },
                        400,
                        p.ink,
                    );
                } else if field.w > 5. && field.h > 5. {
                    ui.inputs.excerpt = Some((ui::ExcerptSource::Document, field, body));
                }
            }
            Content::Picture(pix) | Content::Pdf { image: pix, .. } => {
                let ratio = (body.w / pix.0 as f32).min(body.h / pix.1 as f32);
                self.picture
                    .layout(body, pix.0 as f32 * ratio, pix.1 as f32 * ratio, false);
                self.limit = 0.;
                self.max = 0.;
                if !self.picture.show(ui, pix) {
                    ui.c.center(body, "图片暂时无法显示。", 14., 400, p.muted);
                }
            }
        }
        ui.c.pop();
    }
}
