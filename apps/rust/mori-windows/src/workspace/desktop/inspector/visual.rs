//! A visual file opens in the workspace, separate from the text/PDF side
//! inspector. The current collection grants navigation, never the file name.
use super::*;
use link::gallery::Pick;
use movie::{Control, Player};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
const INK: u32 = 0xf4f4f6;
const MUTED: u32 = 0x9e9ea8;
const BAR: u32 = 0x13141a;
const BACK: u32 = 0x0b0c10;
const BLUE: u32 = 0x4b8bff;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaButton {
    Next(bool),
    CopyOriginal,
    Zoom(bool),
    Fit,
    Rotate,
    Play,
    Seek(bool),
    Mute,
    Timeline,
    Volume,
    Retry,
}
impl MediaButton {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Next(true) => "下一个",
            Self::Next(false) => "上一个",
            Self::CopyOriginal => "复制原件",
            Self::Zoom(true) => "放大",
            Self::Zoom(false) => "缩小",
            Self::Fit => "适应窗口",
            Self::Rotate => "顺时针旋转 90°",
            Self::Play => "播放或暂停",
            Self::Seek(true) => "快进 5 秒",
            Self::Seek(false) => "快退 5 秒",
            Self::Mute => "静音或恢复声音",
            Self::Timeline => "播放进度",
            Self::Volume => "播放音量",
            Self::Retry => "重试",
        }
    }
    fn action(self) -> Action {
        Action::Preview(Button::Visual(self))
    }
}
pub(super) struct Visual {
    video: bool,
    player: Option<Player>,
    volume: f64,
    last_volume: f64,
    turns: u8,
    at: usize,
    count: usize,
    more: bool,
    previous: bool,
    timeline: R,
    volume_bar: R,
    drag: Option<MediaButton>,
    seek: Option<f64>,
    last_tap: Option<(Instant, f32, f32)>,
    progress: Option<String>,
    copy_sequence: Option<clip::Write>,
    thumbnail: Option<Arc<crate::todo::picture::Pixels>>,
    saving: bool,
}
impl Visual {
    fn new(video: bool, at: usize, count: usize) -> Box<Self> {
        Box::new(Self {
            video,
            player: None,
            volume: 1.,
            last_volume: 1.,
            turns: 0,
            at,
            count,
            more: false,
            previous: false,
            timeline: R::default(),
            volume_bar: R::default(),
            drag: None,
            seek: None,
            last_tap: None,
            progress: None,
            copy_sequence: None,
            thumbnail: None,
            saving: false,
        })
    }
    pub(super) fn has_thumbnail(&self) -> bool {
        self.thumbnail.is_some()
    }
    fn can_step(&self, forward: bool) -> bool {
        if forward {
            self.at + 1 < self.count || self.more
        } else {
            self.at > 0 || self.previous
        }
    }
    fn volume(&mut self, v: f64) {
        self.volume = v.clamp(0., 1.);
        if self.volume > 0. {
            self.last_volume = self.volume;
        }
        if let Some(player) = &mut self.player {
            player.command(Control::Volume(self.volume));
        }
    }
    fn play(&mut self) {
        if let Some(player) = &mut self.player {
            player.command(Control::Play(!player.status.playing));
        }
    }
    fn seek_by(&mut self, delta: f64) {
        if let Some(p) = &mut self.player {
            if p.status.duration > 0. {
                p.command(Control::Seek(
                    (p.status.position + delta).clamp(0., p.status.duration),
                ));
            }
        }
    }
}

impl App {
    pub(super) fn visual_for(&self, req: &Request) -> Option<Box<Visual>> {
        let video = documents::video(&req.name);
        if !video && !documents::photo(&req.name) {
            return None;
        }
        let (at, count) = match &req.origin {
            Origin::Transfer(id) => {
                let rows = self.transfer_sequence(video);
                (
                    rows.iter().position(|v| v == id).unwrap_or(0),
                    rows.len().max(1),
                )
            }
            Origin::Favorite(id, stamp, _) => {
                let rows = self.favorite_sequence(video);
                (
                    rows.iter()
                        .position(|(_, k, t)| k == id && t == stamp)
                        .unwrap_or(0),
                    rows.len().max(1),
                )
            }
            Origin::Phone { .. } | Origin::Disk(..) => (0, 1),
            _ => return None,
        };
        let mut state = Visual::new(video, at, count);
        if let Some(v) = self
            .preview
            .as_ref()
            .and_then(|s| s.visual.as_ref())
            .filter(|s| s.video && video)
        {
            state.volume = v.volume;
            state.last_volume = v.last_volume;
        }
        Some(state)
    }
    pub fn sync_gallery_viewer(&mut self) {
        let remote = self.preview.as_ref().is_some_and(Inspector::remote);
        if self.switching || self.route.page != Page::Files || !self.file_view.album {
            if remote {
                self.preview = None;
            }
            return;
        }
        let selected = self.peer.as_ref().and_then(|peer| {
            let connection = peer.connection()?;
            if let Some(files) = peer.gallery()?.take_export() {
                self.intent = Some(Intent::PhoneFiles(connection, files));
            }
            Some((connection, peer.gallery()?.visual()?))
        });
        let Some((session, data)) = selected else {
            if remote {
                self.preview = None;
                self.controls = Default::default();
            }
            return;
        };
        let current=self.preview.as_ref().is_some_and(|v|matches!(v.request.origin,Origin::Phone{session:s,epoch,index,..} if s==session&&epoch==data.epoch&&index==data.i));
        if !current {
            self.inspect_request(Request {
                name: data.name,
                path: PathBuf::new(),
                hash: None,
                len: data.size,
                origin: Origin::Phone {
                    session,
                    epoch: data.epoch,
                    index: data.i,
                    hold: None,
                    stream: data.stream.clone(),
                },
            });
        }
        let Some(view) = self.preview.as_mut().filter(|v| v.remote()) else {
            return;
        };
        let Some(vis) = view.visual.as_mut() else {
            return;
        };
        vis.at = data.position;
        vis.count = data.count;
        vis.more = data.more;
        vis.previous = data.available_previous;
        vis.progress = data.progress;
        vis.saving = data.saving;
        if let Some(seq) = vis.copy_sequence {
            if !seq.latest() {
                vis.copy_sequence = None;
            } else if let Some(file) = data.file.as_ref() {
                vis.copy_sequence = None;
                self.intent = Some(Intent::PhoneFile(seq, file.clone()));
            } else if let Some(error) = data.failure {
                vis.copy_sequence = None;
                vis.progress = Some(error.into());
            } else {
                vis.progress = Some("正在读取原件…".into());
            }
        }
        if let Some(img) = data.pixels {
            // The initial frame can come from the grid thumbnail. Keep its
            // viewing transform, retiring only the device-dependent bitmap.
            view.picture.replace_pixels();
            vis.thumbnail = None;
            view.content = Some(Content::Picture(img));
            view.error = None;
        } else if view.content.is_none() && vis.player.is_none() {
            vis.thumbnail = data.thumbnail;
            view.error = data.failure;
        }
        if !current && data.stream.is_some() {
            view.open_video(self.disk.hwnd);
            return;
        }
        if let Some(file) = data.file {
            let Origin::Phone { hold, .. } = &mut view.request.origin else {
                return;
            };
            if hold.is_none() {
                view.request.path = file.path.clone();
                *hold = Some(file);
            }
        }
    }
    fn move_media(&mut self, forward: bool) {
        let Some(view) = self.preview.as_ref() else {
            return;
        };
        let Some(vis) = view.visual.as_ref() else {
            return;
        };
        if !vis.can_step(forward) {
            return;
        }
        let dir = if forward { 1 } else { -1 };
        match &view.request.origin {
            Origin::Transfer(id) => {
                let rows = self.transfer_sequence(vis.video);
                if let Some(n) = rows
                    .iter()
                    .position(|x| x == id)
                    .and_then(|i| i.checked_add_signed(dir))
                    .and_then(|i| rows.get(i))
                {
                    self.file_action(files::Button::Row(*n));
                }
            }
            Origin::Favorite(id, stamp, _) => {
                let rows = self.favorite_sequence(vis.video);
                if let Some((i, _, _)) = rows
                    .iter()
                    .position(|(_, k, t)| k == id && t == stamp)
                    .and_then(|i| i.checked_add_signed(dir))
                    .and_then(|i| rows.get(i))
                {
                    self.activate(Action::Record(records::Button::Preview(*i)));
                }
            }
            Origin::Phone { .. } => self.file_action(files::Button::Album(Pick::Step(dir as i8))),
            _ => {}
        }
    }
    pub(super) fn save_preview_copy(&mut self) {
        let Some(view) = self.preview.as_ref() else {
            return;
        };
        let name = view.request.name.clone();
        match &view.request.origin {
            Origin::Phone { .. } => {
                if let Some(mut gallery) = self.peer.as_ref().and_then(|s| s.gallery()) {
                    gallery.select(Pick::Save);
                }
                self.sync_gallery_viewer();
            }
            Origin::Transfer(key) => {
                let key = *key;
                self.save_copy(name, move |app, dest| {
                    if app
                        .preview
                        .as_ref()
                        .is_some_and(|v| v.transfer() == Some(key) && v.active(app))
                    {
                        app.request(Command::FileAction(files::Operation::Save(
                            format!("{key:032x}"),
                            dest,
                        )));
                    }
                });
            }
            Origin::Favorite(id, stamp, _) => {
                let (id, stamp) = (id.clone(), *stamp);
                self.save_copy(name, move |app, dest| {
                    if app.preview.as_ref().is_some_and(|v| {
                        matches!(&v.request.origin,Origin::Favorite(k,t,_) if k==&id&&t==&stamp)
                            && v.active(app)
                    }) {
                        app.request_library(library::Op::SaveFile(id, stamp, dest));
                    }
                });
            }
            _ => {}
        }
    }
    pub fn dismiss_viewer(&mut self) {
        if self.preview.as_ref().is_some_and(Inspector::remote) {
            if let Some(mut gallery) = self.peer.as_ref().and_then(|s| s.gallery()) {
                gallery.select(Pick::Back);
            }
        }
        self.preview = None;
        self.controls = Controls::default();
    }
    pub(super) fn visual_action(&mut self, b: Button) {
        if b == Button::Close {
            self.dismiss_viewer();
            return;
        }
        if !self.preview.as_ref().is_some_and(|v| v.active(self)) {
            self.dismiss_viewer();
            self.error = Some(CHANGED);
            return;
        }
        let view = self.preview.as_mut().unwrap();
        let remote = view.remote();
        let vis = view.visual.as_mut().unwrap();
        use MediaButton::*;
        match b {
            Button::Visual(Next(next)) => self.move_media(next),
            Button::Visual(CopyOriginal) => self.copy_phone_photo(),
            Button::Visual(Retry) if remote => {
                if let Origin::Phone { epoch, index, .. } = view.request.origin {
                    self.file_action(files::Button::Album(Pick::Item(epoch, index)));
                }
            }
            Button::Visual(Retry) if vis.video => view.open_video(self.disk.hwnd),
            Button::Visual(Retry) => view.start(self.disk.hwnd, 0),
            Button::Visual(Play) | Button::Content if vis.video => vis.play(),
            Button::Visual(Mute) => vis.volume(if vis.volume > 0. { 0. } else { vis.last_volume }),
            Button::Visual(Seek(forward)) => vis.seek_by(if forward { 5. } else { -5. }),
            Button::Visual(Rotate) => {
                vis.turns = (vis.turns + 1) % 4;
                view.picture.reset(false);
            }
            Button::Visual(Fit) => view.picture.reset(view.picture.tall),
            Button::Visual(Zoom(inc)) => {
                let (x, y) = view.picture.area.mid();
                view.picture.zoom(x, y, if inc { 1. } else { -1. }, 8.);
            }
            Button::Open | Button::Locate if !remote => {
                self.intent = Some(Intent::File(view.request.path.clone(), b == Button::Locate))
            }
            _ => {}
        }
    }
}

impl App {
    fn copy_phone_photo(&mut self) {
        let Some(view) = self.preview.as_mut() else {
            return;
        };
        if !view.remote() {
            return;
        }
        let Some(vis) = view.visual.as_mut().filter(|v| !v.video) else {
            return;
        };
        let seq = clip::Write::begin();
        if seq.sequence == 0 {
            vis.progress = Some("剪贴板暂时不可用。".into());
            return;
        }
        let Some(mut album) = self.peer.as_ref().and_then(|s| s.gallery()) else {
            return;
        };
        if !album.can_get_original() {
            vis.progress = Some("请将原件保存到电脑后复制。".into());
            return;
        }
        album.select(Pick::Original);
        vis.copy_sequence = Some(seq);
        drop(album);
        self.sync_gallery_viewer();
    }
    pub fn publishable_phone_file(&self, file: &Arc<link::gallery::TempFile>) -> bool {
        self.preview.as_ref().is_some_and(|v|
            matches!(&v.request.origin,Origin::Phone{hold:Some(lease),..} if Arc::ptr_eq(lease,file))&&v.active(self))
    }
    pub fn visual_feedback(&mut self, message: &str) {
        if let Some(vis) = self.preview.as_mut().and_then(|v| v.visual.as_mut()) {
            vis.progress = Some(message.into());
        }
    }
}
impl Inspector {
    pub fn visual(&self) -> bool {
        self.visual.is_some()
    }
    #[cfg(test)]
    pub fn video_ready(&self) -> bool {
        assert_eq!(self.error, None);
        self.visual
            .as_ref()
            .and_then(|v| v.player.as_ref())
            .is_some_and(|p| p.has_frame())
    }
    pub fn is_video(&self) -> bool {
        self.visual.as_ref().is_some_and(|v| v.video)
    }
    fn remote(&self) -> bool {
        matches!(self.request.origin, Origin::Phone { .. })
    }
    pub(super) fn open_video(&mut self, hwnd: usize) {
        let Some(vis) = self.visual.as_mut() else {
            return;
        };
        vis.player = None;
        self.error = None;
        match Player::open(hwnd, self.request.clone(), vis.volume) {
            Ok(player) => vis.player = Some(player),
            Err(e) => self.error = Some(e),
        }
    }
    pub fn next_frame(&mut self) -> bool {
        if let Some(p) = self.visual.as_mut().and_then(|v| v.player.as_mut()) {
            p.receive();
            if let Some(e) = p.status.error {
                self.error = Some(e);
            }
            return true;
        }
        false
    }
    pub fn pause_video(&mut self) {
        if let Some(p) = self.visual.as_mut().and_then(|v| v.player.as_mut()) {
            if p.status.playing {
                p.command(Control::Play(false));
            }
        }
    }
    pub fn visual_key(&self, key: u16) -> Option<Action> {
        let state = self.visual.as_ref()?;
        use MediaButton::*;
        let op = match key {
            VK_LEFT | VK_RIGHT if state.can_step(key == VK_RIGHT) => Next(key == VK_RIGHT),
            VK_SPACE if state.video => Play,
            VK_M if state.video => Mute,
            VK_J | VK_L if state.video => Seek(key == VK_L),
            VK_OEM_PLUS | VK_ADD if !state.video => Zoom(true),
            VK_OEM_MINUS | VK_SUBTRACT if !state.video => Zoom(false),
            VK_0 if !state.video => Fit,
            VK_R if !state.video => Rotate,
            _ => return None,
        };
        Some(op.action())
    }
    pub fn tap_photo(&mut self, x: f32, y: f32) -> bool {
        let Some(state) = self.visual.as_mut().filter(|v| !v.video) else {
            return false;
        };
        if !self.picture.area.contains(x, y) {
            return false;
        }
        if state.last_tap.take().is_some_and(|(t, x0, y0)| {
            t.elapsed().as_millis() <= 400 && (x - x0).abs() < 16. && (y - y0).abs() < 16.
        }) {
            if self.picture.scale > 1.05 {
                self.picture.reset(self.picture.tall);
            } else {
                self.picture.zoom(x, y, 2.5f32.log(1.25), 8.);
            }
        } else {
            state.last_tap = Some((Instant::now(), x, y));
        }
        true
    }
    pub fn slider(&mut self, x: f32, y: f32, start: bool, finish: bool) -> bool {
        let Some(state) = self.visual.as_mut().filter(|v| v.video) else {
            return false;
        };
        if start {
            state.drag = if state.timeline.contains(x, y) {
                Some(MediaButton::Timeline)
            } else if state.volume_bar.contains(x, y) {
                Some(MediaButton::Volume)
            } else {
                None
            };
        }
        let Some(drag) = state.drag else {
            return false;
        };
        let rect = if drag == MediaButton::Timeline {
            state.timeline
        } else {
            state.volume_bar
        };
        let fraction = ((x - rect.x) / rect.w.max(1.)).clamp(0., 1.) as f64;
        if drag == MediaButton::Timeline {
            if let Some(p) = &mut state.player {
                let value = fraction * p.status.duration;
                if finish {
                    p.command(Control::Seek(value));
                    state.seek = None;
                } else {
                    state.seek = Some(value);
                }
            }
        } else {
            state.volume(fraction);
        }
        if finish {
            state.drag = None;
        }
        true
    }
    pub fn cancel_slider(&mut self) {
        if let Some(state) = &mut self.visual {
            state.drag = None;
            state.seek = None;
        }
    }
}

fn clock(seconds: f64) -> String {
    let s = seconds.max(0.) as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}
fn slider(ui: &mut Ui, b: R, action: MediaButton, ratio: f64, on: bool) {
    let x = b.x + b.w * ratio.clamp(0., 1.) as f32;
    let y = b.mid().1;
    ui.c.round(r(b.x, y - 1.8, b.w, 3.6), 1.8, 0x383941);
    if x > b.x {
        ui.c.round(
            r(b.x, y - 1.8, x - b.x, 3.6),
            1.8,
            if action == MediaButton::Timeline {
                BLUE
            } else {
                0xe8e8ee
            },
        );
    }
    if on {
        ui.inputs.areas.push((action.action(), b));
        if [ui.inputs.focus, ui.inputs.hot].contains(&Some(action.action())) {
            ui.c.round_a(r(x - 12., y - 12., 24., 24.), 12., BLUE, 0.23);
        }
    }
    let radius = if action == MediaButton::Timeline {
        6.
    } else {
        5.
    };
    ui.c.round(
        r(x - radius, y - radius, 2. * radius, 2. * radius),
        radius,
        if on { 0xffffff } else { 0x777880 },
    );
}
fn dock_button(ui: &mut Ui, x: f32, y: f32, action: MediaButton, key: &str, on: bool) {
    let b = r(x, y, 34., 34.);
    if on {
        ui.mark(b, action.action(), key, 18., INK);
    } else {
        ui.c.icon(key, x + 17., y + 17., 18., Some(0x646571));
    }
}
fn photo_dock(ui: &mut Ui, area: R, scale: f32) {
    use MediaButton::*;
    let (cx, cy) = area.mid();
    let b = r(cx - 89., cy - 21., 178., 42.);
    ui.c.shadow(b, 12., 0, 0.4, 17, 5.);
    ui.c.round(b, 12., 0x181920);
    ui.c.rim(b, 12., 0x34353b, 1.);
    dock_button(
        ui,
        b.x + 5.,
        b.y + 4.,
        Zoom(false),
        "material:remove_rounded",
        scale > 1.01,
    );
    let label = if scale > 1.01 {
        format!("{scale:.1}×")
    } else {
        "适应".into()
    };
    let size = r(b.x + 40., b.y + 4., 54., 34.);
    if scale > 1.01 {
        ui.hit(Fit.action(), size, 8.);
    }
    ui.c.center(
        size,
        &label,
        12.5,
        600,
        if scale > 1.01 { INK } else { MUTED },
    );
    dock_button(
        ui,
        b.x + 94.,
        b.y + 4.,
        Zoom(true),
        "material:add_rounded",
        scale < 7.99,
    );
    ui.c.rect(r(b.x + 132., cy - 8., 1., 16.), 0x37383e);
    dock_button(
        ui,
        b.x + 139.,
        b.y + 4.,
        Rotate,
        "material:rotate_right_rounded",
        true,
    );
}
fn video_dock(ui: &mut Ui, area: R, visual: &mut Visual) {
    use MediaButton::*;
    let p = visual.player.as_ref().map(|p| p.status).unwrap_or_default();
    let w = area.w.min(760.);
    let b = r(area.mid().0 - w * 0.5, area.y, w, 74.);
    let x = b.x + 14.;
    let end = b.x + b.w - 14.;
    let y = b.y + 32.;
    ui.c.shadow(b, 14., 0, 0.4, 20, 6.);
    ui.c.round(b, 14., 0x181920);
    ui.c.rim(b, 14., 0x34353b, 0.9);
    let pos = visual.seek.unwrap_or(p.position);
    let active = visual.player.is_some() && p.error.is_none();
    let seekable = active && p.duration > 0.;
    let line = r(x + 9., b.y + 6., end - x - 18., 24.);
    visual.timeline = if seekable { line } else { R::default() };
    slider(
        ui,
        line,
        Timeline,
        if seekable { pos / p.duration } else { 0. },
        seekable,
    );
    let time = clock(pos);
    let duration = format!(" / {}", clock(p.duration));
    let elapsed_w = ui.c.measure(&time, 12.5, 600).ceil() + 1.;
    let total_w = ui.c.measure(&duration, 12.5, 500).ceil() + 2.;
    let text_width = elapsed_w + total_w;
    let width = (end - x).max(0.);
    let show_pct = width >= 294. + text_width;
    let vol_width = if show_pct {
        74.
    } else {
        (width - text_width - 194.).clamp(0., 68.)
    };
    let group_w = 174. + text_width + vol_width + if show_pct { 53. } else { 0. };
    let x = x + ((width - group_w) / 2.).max(0.);
    ui.c.round(r(x, y, 34., 34.), 9., 0x303138);
    let play_key = if p.ended {
        "material:replay_rounded"
    } else if p.playing {
        "material:pause_rounded"
    } else {
        "material:play_arrow_rounded"
    };
    dock_button(ui, x, y, Play, play_key, active);
    dock_button(
        ui,
        x + 38.,
        y,
        Seek(false),
        "material:replay_5_rounded",
        seekable,
    );
    dock_button(
        ui,
        x + 72.,
        y,
        Seek(true),
        "material:forward_5_rounded",
        seekable,
    );
    let sound = (x + 126. + text_width).min(end - 36.);
    let tx = x + 114.;
    ui.c.text(r(tx, y, elapsed_w, 34.), &time, 12.5, 600, INK);
    if tx + text_width + 2. <= sound {
        ui.c.text(
            r(tx + elapsed_w, y, total_w, 34.),
            &duration,
            12.5,
            500,
            MUTED,
        );
    }
    let icon = if visual.volume <= 0. {
        "material:volume_off_rounded"
    } else if visual.volume < 0.5 {
        "material:volume_down_rounded"
    } else {
        "material:volume_up_rounded"
    };
    dock_button(ui, sound, y, Mute, icon, active);
    visual.volume_bar = R::default();
    if vol_width > 0. {
        let bar = r(sound + 45., y + 3., vol_width, 28.);
        if show_pct {
            ui.c.center(
                r(bar.x + bar.w + 13., y, 37., 34.),
                &format!("{}%", (visual.volume * 100.).round() as i32),
                11.5,
                500,
                MUTED,
            );
        }
        slider(ui, bar, Volume, visual.volume, active);
        if active {
            visual.volume_bar = bar;
        }
    }
}
impl Inspector {
    pub(super) fn draw_visual(&mut self, ui: &mut Ui, slot: R) {
        let remote = self.remote();
        let state = self.visual.as_mut().unwrap();
        let b = slot;
        let narrow = b.w < 780.;
        let top = if narrow { 96. } else { 56. };
        let name = &self.request.name;
        let p = ui.p;
        ui.p = ui::Colors::new(true);
        ui.c.rect(b, BACK);
        ui.c.rect(r(b.x, b.y, b.w, top), BAR);
        ui.c.rect(r(b.x, b.y + top - 1., b.w, 1.), 0x23242b);
        let back = r(b.x + 14., b.y + 10., 75., 35.);
        ui.c.round(back, 9., 0x27282e);
        ui.c.rim(back, 9., 0x42434b, 0.9);
        ui.choice(back, Action::Preview(Button::Close), "返回", "back", false);
        let mut actions = Vec::new();
        if remote {
            if !state.video {
                actions.push(("复制", "copy", MediaButton::CopyOriginal.action(), 81.));
            }
            actions.push((
                "保存原件到电脑",
                "material:download_rounded",
                Action::Preview(Button::Save),
                139.,
            ));
        } else {
            if !state.video {
                if self.request.origin.offer_folder() {
                    actions.push((
                        "所在文件夹",
                        "material:folder_open_rounded",
                        Action::Preview(Button::Locate),
                        117.,
                    ));
                }
                actions.push((
                    "系统打开",
                    "material:open_in_new_rounded",
                    Action::Preview(Button::Open),
                    108.,
                ));
            }
            actions.push((
                "另存为",
                "material:download_rounded",
                Action::Preview(Button::Save),
                94.,
            ));
        }
        let width = actions.iter().map(|a| a.3 + 8.).sum::<f32>() - 8.;
        let ratio = ((b.w - 28.) / width).min(1.);
        let x = b.x + 104.;
        let mut ax = if narrow {
            b.x + 14.
        } else {
            b.x + b.w - 20. - width
        };
        let title_width = if narrow {
            b.x + b.w - x - 15.
        } else {
            ax - x - 12.
        };
        ui.c.file_name(r(x, b.y + 4., title_width, 27.), name, 15.5, 600, INK);
        let subtitle = if state.video {
            if remote {
                "手机视频"
            } else {
                "本机视频"
            }
        } else if remote {
            if state.thumbnail.is_some() {
                "正在载入预览"
            } else {
                "手机预览"
            }
        } else {
            "原件预览"
        };
        let size = if self.request.len > 0 {
            format!("{} · ", files::size(self.request.len))
        } else {
            String::new()
        };
        let note = format!(
            "{} / {}{} · {}{}",
            state.at + 1,
            state.count,
            if state.more { "+" } else { "" },
            size,
            subtitle
        );
        let status = state.progress.as_deref().filter(|s| !s.is_empty());
        ui.c.text(
            r(x, b.y + 29., title_width, 21.),
            status.unwrap_or(&note),
            12.,
            400,
            if status.is_some() { 0x4ad8aa } else { MUTED },
        );
        let ay = if narrow { b.y + 55. } else { b.y + 11. };
        for (title, key, action, w) in actions {
            let w = w * ratio;
            let btn = r(ax, ay, w, 34.);
            ui.c.round(btn, 9., 0x212229);
            ui.c.rim(btn, 9., 0x383a43, 0.85);
            let pending = if remote && action == Action::Preview(Button::Save) && state.saving {
                Some("保存中")
            } else if action == MediaButton::CopyOriginal.action() && state.copy_sequence.is_some()
            {
                Some("读取中")
            } else {
                None
            };
            if let Some(label) = pending {
                ui.c.center(btn, label, 13., 500, MUTED);
                ax += w + 8. * ratio;
                continue;
            }
            ui.hit(action, btn, 9.);
            let left = btn.mid().0 - (ui.c.measure(title, 13., 500) + 21.) * 0.5;
            ui.c.icon(key, left + 7., btn.mid().1, 15., Some(INK));
            ui.c.text(
                r(left + 21., btn.y, btn.x + btn.w - left - 22., btn.h),
                title,
                13.,
                500,
                INK,
            );
            ax += w + 8. * ratio;
        }
        // Status lives in the header. A receipt must never shift an image,
        // a seek target or an active pan by one line.
        let start = b.y + top;
        let dock = if state.video { 92. } else { 60. };
        let stage = r(b.x, start, b.w, (b.y + b.h - start - dock).max(1.));
        let gap = if b.w < 450. { 46. } else { 64. };
        let area = r(
            b.x + gap,
            start + 12.,
            b.w - gap * 2.,
            (stage.h - 24.).max(1.),
        );
        let bottom = r(b.x + 16., b.y + b.h - dock + 4., b.w - 32., dock - 18.);
        for forward in [false, true] {
            let margin = if b.w < 450. { 2. } else { 14. };
            let hit = r(
                if forward {
                    b.x + b.w - margin - 42.
                } else {
                    b.x + margin
                },
                stage.mid().1 - 21.,
                42.,
                42.,
            );
            let icon = if forward {
                "material:chevron_right_rounded"
            } else {
                "material:chevron_left_rounded"
            };
            let enabled = state.can_step(forward);
            ui.c.round(hit, 21., if enabled { 0x232429 } else { 0x121317 });
            ui.c.rim(hit, 21., if enabled { 0x434449 } else { 0x1e1f23 }, 0.8);
            if enabled {
                ui.mark(hit, MediaButton::Next(forward).action(), icon, 26., INK);
            } else {
                ui.c.icon(icon, hit.mid().0, hit.mid().1, 26., Some(0x404146));
            }
        }
        if let Some(error) = self.error {
            ui.c.center(
                r(area.x, area.mid().1 - 38., area.w, 28.),
                error,
                13.,
                500,
                MUTED,
            );
            let btn = r(area.mid().0 - 46., area.mid().1 + 4., 92., 33.);
            ui.choice(
                btn,
                MediaButton::Retry.action(),
                "重试",
                "material:refresh_rounded",
                false,
            );
        } else if state.video {
            if let Some(player) = state.player.as_mut() {
                let rendered = player.draw(ui.c, area);
                ui.inputs
                    .areas
                    .push((Action::Preview(Button::Content), area));
                if rendered && (!player.status.playing || player.status.ended) {
                    let (cx, cy) = area.mid();
                    let disk = r(cx - 31., cy - 31., 62., 62.);
                    ui.c.round_a(disk, 31., 0x14151b, 0.83);
                    ui.c.rim(disk, 31., 0x5a5a60, 0.9);
                    ui.c.icon(
                        if player.status.ended {
                            "material:replay_rounded"
                        } else {
                            "material:play_arrow_rounded"
                        },
                        cx,
                        cy,
                        32.,
                        Some(0xffffff),
                    );
                } else if !rendered || player.status.waiting {
                    ui.c.center(area, "正在载入视频…", 13., 400, MUTED);
                }
            } else {
                ui.c.center(area, "正在读取原件…", 13., 400, MUTED);
            }
            video_dock(ui, bottom, state);
        } else if let Some(photo) = match &self.content {
            Some(Content::Picture(p)) => Some(p),
            _ => state.thumbnail.as_deref(),
        } {
            let (w, h) = if state.turns % 2 == 0 {
                (photo.0, photo.1)
            } else {
                (photo.1, photo.0)
            };
            let tall = h as f32 > w as f32 * 2.4;
            let fit = if tall {
                area.w.min(680.) / w as f32
            } else {
                (area.w / w as f32).min(area.h / h as f32)
            };
            self.picture
                .layout(area, w as f32 * fit, h as f32 * fit, tall);
            if !self.picture.rotated(ui, photo, state.turns) {
                self.error = Some("原件预览读取失败。");
            }
            ui.inputs
                .areas
                .push((Action::Preview(Button::Content), area));
            photo_dock(ui, bottom, self.picture.scale);
        } else if self.hint_after.is_none() {
            ui.c.center(area, "正在读取图片…", 13., 500, MUTED);
        }
        ui.p = p;
    }
}
