//! Native host adapter. All display and pointer data is derived from one
//! immutable layout. The same GDI+ art and physical hit zones serve both hosts.
mod access;
mod transition;
pub use super::transfer::TransferDetails;
use super::*;
pub use crate::layout::{Activity, Phase, Transfer as TransferState};
pub use crate::motion::{
    mori_island_entry_amount as entry_amount, mori_island_panel_ease as ease,
    mori_island_panel_time as duration,
};
use crate::{
    audio::{mori_island_equalizer, mori_island_wave_init, Wave},
    canvas::{mori_island_canvas_resolve, Canvas},
    contour::{mori_island_paint_contour, Contour},
    eyes::{self, Life},
    interaction::{self, Strip},
    layout::{px, Rect},
    motion::mori_island_lifecycle,
};
pub use access::AccessibleButton;
use std::ptr::null_mut;
pub use transition::PanelChange;
use windows_sys::Win32::Graphics::{
    Gdi::{GdiAlphaBlend, GdiFlush, AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, HDC},
    GdiPlus::*,
};
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Hit {
    Gain(u64),
    Mute(u64),
    Focus(u64),
    Solo(u64),
    Control(u64, crate::ControlHit),
    #[default]
    None,
    Eyes,
    Tasks,
    Shelf,
    Music,
    Play,
    Previous,
    Next,
    Seek,
    ScrollAudio,
    Transfer(i64),
    FileRecords(i64),
    PreviewFile(i64),
    CancelFile(i64),
    RetryFile(i64),
    Lyrics,
    Queue,
    SelectSong(u64),
    Mode,
    Close,
    Home,
    Exit,
    Pause,
    Stop,
    Cancel,
    Discard,
    Back,
}
impl Hit {
    fn record(self) -> u32 {
        match self {
            Self::Pause => 1,
            Self::Stop => 2,
            Self::Cancel => 3,
            Self::Discard => 4,
            Self::Back => 5,
            _ => 0,
        }
    }
}
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub enum Panel {
    #[default]
    Closed,
    Computer,
    Player,
    Transfer,
    Todo,
    Shelf,
}
impl Panel {
    pub fn height(self) -> i32 {
        match self {
            Self::Closed => 0,
            Self::Computer => crate::status::MIN_HEIGHT,
            Self::Player => 145,
            Self::Transfer => 132,
            Self::Todo => 426,
            Self::Shelf => 244,
        }
    }
    pub fn hit(self, x: f32, y: f32, w: f32, track: &Track) -> Hit {
        let h = if self == Panel::Player {
            track.player_height()
        } else {
            self.height()
        };
        if x < 0. || y < 0. || x > w || y > h as f32 {
            return Hit::None;
        }
        match self {
            Self::Computer => crate::ControlCenter::default().hit(x, y, w),
            Self::Player => crate::player::desktop::hit(x, y, w, track),
            _ => Hit::None,
        }
    }
}
#[derive(Clone, Copy, Default)]
pub struct Place {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub em: f32,
    pub side: i32,
    pub area: [i32; 4],
    pub levels: [i32; 5],
    pub avoid: bool,
}
pub use crate::interaction::{mori_island_observe as observe, Pointer};
pub use crate::placement::Position;
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recording {
    pub id: usize,
    pub seconds: i32,
    pub gif: bool,
    pub paused: bool,
    pub finishing: bool,
    pub confirm: bool,
    pub resume: bool,
}
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Song {
    pub id: u64,
    pub index: i32,
    pub queue_count: i32,
    pub current: bool,
    pub title: Vec<u16>,
    pub artist: Vec<u16>,
    pub length: i32,
}
/// UI-only playback state. A transport sample may refresh the audio
/// snapshot while the user is dragging a different presentation control.
#[derive(Clone, Copy, Default)]
pub struct PlayerView {
    pub peek: bool,
    pub strip_volume: bool,
    pub volume_hud: bool,
    /// Interpolated presentation time. Never feed it back to the player.
    pub position: Option<i32>,
    pub lyrics_on: bool,
    pub requested_song: Option<u64>,
    pub room: i32,
    pub scroll: i32,
    pub wheel_remainder: i32,
    pub scrub: Option<f32>,
    pub thumb: Option<f32>,
}
#[derive(Default, Clone)]
pub struct Track {
    pub view: PlayerView,
    pub mix: crate::Mix,
    pub app_only: bool,
    pub video: bool,
    pub queue: std::sync::Arc<Vec<Song>>,
    pub mode: u8,
    pub can_cycle: bool,
    pub has_queue: bool,
    /// Confirmed player recording, independent of the transient SMTC serial.
    pub netease_id: Option<u64>,
    /// Local player identity stays stable as a title or recording changes.
    pub player: std::sync::Arc<str>,
    pub id: u64,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub toggle: bool,
    pub previous: bool,
    pub next: bool,
    pub seek: bool,
    pub elapsed: i32,
    pub length: i32,
    pub rate: f64,
    pub cover: Option<std::sync::Arc<Artwork>>,
}

pub struct Artwork {
    pub bytes: Vec<u8>,
    pub w: u32,
    pub h: u32,
}
#[derive(Default, Clone, Copy)]
pub struct Layout {
    pub w: i32,
    pub h: i32,
    pub dpi: i32,
    parts: Segments,
    media_active: bool,
    media_alpha: f32,
    transfer: TransferState,
    interactive: bool,
    shelf_counted: bool,
    drop_kind: u32,
    strip: Strip,
}
const SEPARATE_TRANSPORT: i32 = 146;
impl Layout {
    pub fn new(space: i32, h: i32, dpi: i32, track: &Track, rec: Option<Recording>) -> Self {
        Self::with_activity(space, h, dpi, track, rec, &Activity::default())
    }
    pub fn with_activity(
        space: i32,
        h: i32,
        dpi: i32,
        track: &Track,
        rec: Option<Recording>,
        activity: &Activity,
    ) -> Self {
        let span = if track.title.is_empty() {
            0
        } else {
            strip::MediaStrip::default().span(track, dpi)
        };
        Self::sized(space, h, dpi, rec, activity, span)
    }
    fn sized(
        space: i32,
        h: i32,
        dpi: i32,
        rec: Option<Recording>,
        activity: &Activity,
        desired: i32,
    ) -> Self {
        let mut v = Self {
            h,
            dpi,
            media_active: desired > 0,
            media_alpha: 1.,
            ..Self::default()
        };
        if let Some(rec) = rec {
            interaction::mori_island_record_strip(
                &mut v.strip,
                space,
                h,
                dpi,
                rec.seconds < 0,
                rec.finishing,
                rec.confirm,
            );
            v.w = v.strip.width;
        } else {
            crate::layout::mori_island_segments(
                &mut v.parts,
                space - h,
                dpi,
                true,
                true,
                desired > 0,
                desired,
                activity.amount(),
            );
            v.interactive = activity.interactive();
            v.transfer = activity.current();
            v.w = h + v.parts.todo + v.parts.shelf + v.parts.media + v.parts.transfer;
        }
        v
    }
    pub fn shelf_status(&mut self, kind: u32, items: bool, room: i32) {
        self.shelf_counted = items;
        if self.strip.width == 0 && kind > 0 {
            self.drop_kind = kind;
            self.w = self.w.max(self.h + px(116, self.dpi)).min(room);
        }
    }
    pub fn can_show_strip_volume(self) -> bool {
        self.media_active && self.parts.media >= px(132, self.dpi)
    }
    pub fn strip_gain(self, x: i32) -> f32 {
        ((x - px(38, self.dpi)) as f32 / (self.parts.media - px(87, self.dpi)).max(1) as f32)
            .clamp(0., 1.)
    }
    pub fn hit(self, x: i32, y: i32, track: &Track) -> Hit {
        if x < 0 || x >= self.w || y < 0 || y >= self.h {
            return Hit::None;
        }
        if self.drop_kind > 0 {
            return Hit::None;
        }
        if self.strip.width > 0 {
            let end = self.w - if self.strip.face { self.h } else { 0 };
            if x >= end {
                return Hit::Eyes;
            }
            let code = interaction::mori_island_record_target(
                &self.strip,
                (end - x) as f32 * 96. / self.dpi as f32,
                self.strip.zone_dip as f32,
            );
            return match code {
                1 => Hit::Pause,
                2 => Hit::Stop,
                3 => Hit::Cancel,
                4 => Hit::Discard,
                5 => Hit::Back,
                _ => Hit::None,
            };
        }
        if x >= self.w - self.h {
            return Hit::Eyes;
        }
        if x >= self.parts.media + self.parts.transfer + self.parts.shelf {
            return Hit::Tasks;
        }
        if x >= self.parts.media + self.parts.transfer {
            return Hit::Shelf;
        }
        if x >= self.parts.media {
            return if self.interactive {
                Hit::Transfer(self.transfer.ticket())
            } else {
                Hit::None
            };
        }
        if !self.media_active {
            return Hit::None;
        }
        if let Some(source) = track
            .mix
            .current
            .as_ref()
            .filter(|_| track.view.strip_volume && self.can_show_strip_volume())
        {
            return if x < px(34, self.dpi) {
                Hit::Mute(source.id)
            } else {
                Hit::Gain(source.id)
            };
        }
        let wide = self.parts.media >= px(SEPARATE_TRANSPORT, self.dpi);
        if track.toggle
            && (wide && x >= self.parts.media - px(36, self.dpi) || !wide && x < px(34, self.dpi))
        {
            Hit::Play
        } else {
            Hit::Music
        }
    }
}
pub struct Model<'a> {
    pub track: &'a Track,
    pub recording: Option<Recording>,
    pub count: i32,
    pub done: i32,
    pub overdue: bool,
    pub hot: Hit,
    pub pressed: Hit,
    pub motion: bool,
    pub panel: Panel,
    pub lyrics: bool,
    pub notice: &'a str,
    pub devices: Option<&'a crate::ControlCenter>,
    pub transfer: Option<&'a TransferDetails>,
}
struct Gdi(usize);
impl Drop for Gdi {
    fn drop(&mut self) {
        unsafe {
            GdiplusShutdown(self.0);
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Reaction {
    Appear = 0,
    Welcome = 1,
    Tap = 3,
    Greet = 4,
    Release = 5,
    Track = 6,
    Paused = 7,
    Cleared = 9,
    Transferred = 10,
}
#[derive(Default)]
struct Attention {
    held: bool,
    lift: f32,
    glance: (i32, i32),
    live: bool,
    dropping: bool,
}
struct ToolFrame {
    size: (i32, i32, u32),
    panel: Panel,
    hot: Hit,
    devices: Option<(u64, u64)>,
    transfer: Option<TransferDetails>,
}
impl ToolFrame {
    fn matches(&self, model: &Model, size: (i32, i32, u32)) -> bool {
        self.size == size
            && self.panel == model.panel
            && self.hot == model.hot
            && match self.panel {
                Panel::Computer => {
                    self.devices == model.devices.map(crate::ControlCenter::paint_key)
                }
                Panel::Transfer => self.transfer.as_ref() == model.transfer,
                _ => false,
            }
    }
}
#[derive(Default)]
struct CountMotion {
    last: Option<(i32, i32)>,
    from: f32,
    target: f32,
    since: Option<u64>,
}
#[test]
fn badge_motion_retargets_from_the_visible_fraction_and_settles() {
    let mut m = CountMotion::default();
    assert_eq!(m.sample(3, 0, 0, true).ratio, 0.);
    assert_eq!(m.sample(2, 1, 10, true).ratio, 0.);
    let mid = m.sample(2, 1, 90, true).ratio;
    assert!(mid > 0. && mid < 1. / 3.);
    assert_eq!(m.sample(1, 2, 90, true).ratio, mid);
    assert_eq!(m.sample(1, 2, 330, true).ratio, 2. / 3.);
    assert!(m.since.is_none());
    assert_eq!(m.sample(0, 3, 340, false).ratio, 1.);
    assert!(m.since.is_none());
}
impl CountMotion {
    fn sample(&mut self, count: i32, done: i32, now: u64, enabled: bool) -> Badge {
        let next = Badge::ratio(count, done);
        let mut t = self
            .since
            .map_or(1., |at| smooth(now.saturating_sub(at) as f32 / 214.));
        let mut ratio = self.from + (self.target - self.from) * t;
        let before = self.last.replace((count, done));
        if !enabled || before.is_none() {
            self.since = None;
            self.target = next;
            self.from = next;
            return Badge {
                ratio: next,
                ink: 1.,
            };
        }
        if before != self.last {
            self.from = ratio;
            self.target = next;
            self.since = Some(now);
            t = 0.;
        } else if t >= 1. {
            self.since = None;
            ratio = self.target;
        }
        Badge {
            ratio,
            ink: 0.62 + 0.38 * (t * 2.).min(1.),
        }
    }
}

struct PlaybackPlate {
    size: (i32, i32, i32),
    segments: (i32, i32, bool, bool),
    tasks: (i32, i32, bool),
    controls: (bool, bool, bool),
    title: Vec<u16>,
    cover: Option<std::sync::Weak<Artwork>>,
    pixels: Vec<u8>,
}

impl PlaybackPlate {
    const LIMIT: usize = 384 * 1024;
    fn matches(&self, l: Layout, m: &Model, media: &media::Media, title: &[u16]) -> bool {
        self.size == (l.w, l.h, l.dpi)
            && self.segments
                == (
                    l.parts.todo,
                    l.parts.shelf,
                    l.parts.todo_label,
                    l.shelf_counted,
                )
            && self.tasks == (m.count, m.done, m.overdue)
            && self.controls == (media.toggle, media.muted, media.has_progress)
            && self.title == title
            && self.cover.as_ref().map(|w| w.as_ptr())
                == m.track.cover.as_ref().map(std::sync::Arc::as_ptr)
    }
}

pub struct View {
    count_motion: CountMotion,
    board_extra: Option<i32>,
    attention: Attention,
    media: strip::MediaStrip,
    large: Canvas,
    playing_plate: Option<PlaybackPlate>,
    strip: Canvas,
    back: Canvas,
    content: Canvas,
    panel_samples: Canvas,
    tool_frame: Option<ToolFrame>,
    // The last fully open deck already lives in 'content'. Reuse it during
    // closing without another BGRA allocation. Restore clipped edge pixels
    // before the next frame so reversal cannot leave a clipped cover glow.
    player_frame: Option<crate::player::desktop::Frame>,
    edges: Vec<(usize, usize)>,
    saved_edge: Vec<u8>,
    background: Vec<u8>,
    cached: Option<([i32; 4], [i32; 4], u32)>,
    eyes: Life,
    levels: [f32; 3],
    wave: Wave,
    phase: f32,
    prev: u64,
    _gdi: Gdi,
    badge: CoverCache,
    album: CoverCache,
}
mod artwork;
mod strip;
pub(crate) use artwork::{CoverCache, Icon};
unsafe extern "C" fn cover(ctx: *mut c_void, b: *const R, _: f32) -> bool {
    unsafe { (&mut *ctx.cast::<Icon>()).draw(*b, false, false) }
}
unsafe extern "C" fn speaker_cover(ctx: *mut c_void, b: *const R, _: f32) -> bool {
    unsafe { (&mut *ctx.cast::<Icon>()).draw(*b, false, true) }
}
fn paint(
    canvas: &mut Canvas,
    w: i32,
    h: i32,
    scale: f32,
    origin: (i32, i32),
    f: impl FnOnce(*mut GpGraphics) -> Option<()>,
) -> Option<()> {
    unsafe {
        let mut image = null_mut();
        if GdipCreateBitmapFromScan0(w, h, w * 4, 0xe200b, canvas.pixels, &mut image) != 0 {
            return None;
        }
        let mut g = null_mut();
        if GdipGetImageGraphicsContext(image.cast(), &mut g) != 0 {
            GdipDisposeImage(image.cast());
            return None;
        }
        GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        GdipSetTextRenderingHint(g, TextRenderingHintAntiAliasGridFit);
        GdipTranslateWorldTransform(g, origin.0 as f32, origin.1 as f32, MatrixOrderPrepend);
        GdipScaleWorldTransform(g, scale, scale, MatrixOrderPrepend);
        let value = f(g);
        GdipDeleteGraphics(g);
        GdipDisposeImage(image.cast());
        value
    }
}
pub(crate) fn label(s: &[u16]) -> Text {
    Text {
        ptr: s.as_ptr(),
        len: s.len(),
    }
}
// Reveal the silhouette first. A glyph at either side of a wide panel
// should not pop into view halfway through the opening motion.
#[inline]
fn panel_ink(amount: f32) -> f32 {
    smooth((amount - 0.50) / 0.50)
}

// Preserve the contour's coverage. Its shadow is at most 28% opaque.
// Blend premultiplied colour up to the edge, without tinting that shadow.
#[inline]
fn tint_panel_pixel(out: &mut [u8], src: &[u8], mix: u32) {
    let coverage = out[3] as u32;
    if coverage <= 72 {
        return;
    }
    if coverage == 255 {
        if mix == 256 {
            out[..3].copy_from_slice(&src[..3]);
        } else {
            for i in 0..3 {
                out[i] = ((out[i] as u32 * (256 - mix) + src[i] as u32 * mix + 128) >> 8) as u8;
            }
        }
        return;
    }
    let blend = (coverage - 72) * mix / 183;
    for i in 0..3 {
        let tone = (src[i] as u32 * coverage + 127) / 255;
        out[i] = ((out[i] as u32 * (256 - blend) + tone * blend + 128) >> 8) as u8;
    }
}
impl View {
    pub fn new() -> Option<Self> {
        let mut token = 0;
        let setup = GdiplusStartupInput {
            GdiplusVersion: 1,
            ..unsafe { std::mem::zeroed() }
        };
        if unsafe { GdiplusStartup(&mut token, &setup, null_mut()) } != 0 {
            return None;
        }
        let mut wave = Wave::default();
        mori_island_wave_init(&mut wave);
        Some(Self {
            count_motion: CountMotion::default(),
            board_extra: None,
            badge: Default::default(),
            album: Default::default(),
            large: Default::default(),
            playing_plate: None,
            strip: Default::default(),
            back: Default::default(),
            content: Default::default(),
            panel_samples: Default::default(),
            tool_frame: None,
            player_frame: None,
            edges: vec![],
            saved_edge: vec![],
            background: vec![],
            cached: None,
            eyes: Life::new(),
            attention: Default::default(),
            media: Default::default(),
            levels: [0.; 3],
            wave,
            phase: 0.,
            prev: 0,
            _gdi: Gdi(token),
        })
    }
    pub fn react(&mut self, event: Reaction, now: u64) {
        eyes::mori_island_life_event(&mut self.eyes, event as u32, now);
        self.attention.live = true;
    }
    pub fn attention(&mut self, held: bool, lift: f32, glance: (i32, i32), dropping: bool) {
        self.attention.held = held;
        self.attention.lift = lift.clamp(0., 1.);
        self.attention.glance = glance;
        self.attention.dropping = dropping;
    }
    pub fn responding(&self) -> bool {
        self.attention.live
    }
    pub fn awake(&self, now: u64, idle: u64, playing: bool) -> bool {
        eyes::mori_island_life_wake(&self.eyes, now, idle, playing, false, true)
    }
    pub fn compact(
        &mut self,
        l: Layout,
        model: &Model,
        now: u64,
        idle: u64,
        cursor: (i32, i32),
        elapsed: f32,
    ) -> Option<HDC> {
        if l.w < l.h || l.h < 16 || l.w > 3072 || l.h > 288 || !(72..=576).contains(&l.dpi) {
            return None;
        }
        if !self.large.prepare(l.w * 2, l.h * 2, false) || !self.strip.prepare(l.w, l.h, false) {
            return None;
        }
        let scale = l.dpi as f32 / 96.;
        let w = l.w as f32 / scale;
        let h = l.h as f32 / scale;
        let playing = model.track.playing && l.media_active && model.recording.is_none();
        let step = now.saturating_sub(self.prev) as f32 * 0.001;
        self.prev = now;
        mori_island_equalizer(
            &mut self.wave,
            &mut self.phase,
            &mut self.levels,
            step,
            playing,
            model.track.mix.current.as_ref().map_or(0.4, |r| r.peak),
        );
        let functional = !model.notice.is_empty();
        let over = model.hot == Hit::Eyes && !functional;
        let panel_open = model.panel != Panel::Closed || self.attention.lift > 0.05;
        let glance = if playing && !over && !functional && model.motion {
            self.attention.glance
        } else {
            (0, 0)
        };
        let pose = eyes::mori_island_life_step(
            &mut self.eyes,
            &eyes::Input {
                now,
                idle: if playing || panel_open || functional {
                    0
                } else {
                    idle
                },
                x: cursor.0 as f32 / scale - w + h / 2.,
                y: cursor.1 as f32 / scale - h / 2.,
                valid: true,
                over_face: over,
                pressing: model.pressed == Hit::Eyes && !functional,
                holding: self.attention.held && !functional,
                override_face: functional,
                lift: self.attention.lift,
                music: playing && !functional && !panel_open,
                animate: model.motion,
            },
        );
        self.attention.live = model.motion && pose.active && pose.sleep < 0.95;
        let lifecycle = mori_island_lifecycle(if model.motion { elapsed } else { 500. }, false);
        let face = Face {
            width: w,
            height: h,
            right: w,
            scale: scale * 2.,
            open: lifecycle.eye_open,
            glance_x: glance.0,
            glance_y: glance.1,
            lift: self.attention.lift,
            outline: self.attention.lift,
            drop: self.attention.dropping,
            media: l.parts.media > 0 && l.media_alpha > 0.,
            todo: l.parts.todo > 0,
            recording: model.recording.is_some(),
            gif: model.recording.is_some_and(|v| v.gif),
            hot: over,
            focused: over,
            joined: model.panel != Panel::Closed,
            ..Default::default()
        };
        let moving = self.media_moving();
        let rec = model.recording.map(|v| recording::Recording {
            strip: l.strip,
            hot: model.hot.record(),
            pressed: model.pressed.record(),
            countdown: (-v.seconds).max(0),
            seconds: v.seconds,
            remaining: (if v.gif { 60 } else { 300 }) - v.seconds,
            delivery: 0,
            elapsed: now as f32 / 1000.,
            animated: model.motion,
            gif: v.gif,
            finishing: v.finishing,
            paused: v.paused,
            resume: v.resume,
            result_hot: false,
            result_pressed: false,
        });
        let title = self.media.title(model.track);
        let media = (l.parts.media > 0 && l.media_alpha > 0.).then_some(media::Media {
            title: label(title),
            heights: self.wave.heights,
            levels: self.levels,
            volume: model.track.mix.current.as_ref().map_or(0., |r| r.volume),
            progress: ((model.track.view.position.unwrap_or(model.track.elapsed) as i64 * 1000)
                / model.track.length.max(1) as i64) as i32,
            wide: px(SEPARATE_TRANSPORT, l.dpi) * 2,
            hot: model.hot == Hit::Music,
            toggle_hot: model.hot == Hit::Play,
            volume_slider: model.track.view.strip_volume && l.can_show_strip_volume(),
            muted: model.track.mix.current.as_ref().is_some_and(|r| r.muted),
            playing,
            toggle: model.track.toggle,
            transport: !model.track.app_only,
            cover: true,
            hud: model.track.view.volume_hud,
            has_progress: model.track.length > 0,
            context: null_mut(),
            icon: Some(if model.track.app_only {
                speaker_cover
            } else {
                cover
            }),
        });
        let mut parts = l.parts;
        parts.todo *= 2;
        parts.shelf *= 2;
        parts.media *= 2;
        parts.transfer *= 2;
        let badge = self.count_motion.sample(
            model.count,
            model.done,
            now,
            model.motion && model.recording.is_none() && model.notice.is_empty(),
        );
        // The plate already costs one supersampled frame. Keep exactly
        // one, now including the stable artwork, glyphs and badges as well.
        // Scrubbing, hover, transfers, narrow layouts and morphs retain
        // the normal full draw. Never keep decoded art alive for this.
        let bytes = (l.w * l.h) as usize * 16;
        let stable = playing
            && lifecycle.done
            && !face.joined
            && !face.drop
            && !functional
            && model.hot == Hit::None
            && model.pressed == Hit::None
            && !moving
            && self.count_motion.since.is_none()
            && l.parts.transfer == 0
            && l.drop_kind == 0
            && l.media_alpha == 1.
            && l.parts.media as f32 > 110. * scale
            && bytes <= PlaybackPlate::LIMIT;
        let cached_media = media
            .as_ref()
            .filter(|m| stable && m.transport && !m.hud && !m.volume_slider);
        if !playing || bytes > PlaybackPlate::LIMIT || functional {
            self.playing_plate = None;
        }
        let hit = cached_media.is_some_and(|m| {
            self.playing_plate
                .as_ref()
                .is_some_and(|p| p.matches(l, model, m, title))
        });
        if let Some(plate) = self.playing_plate.as_ref().filter(|_| hit) {
            unsafe {
                std::ptr::copy_nonoverlapping(plate.pixels.as_ptr(), self.large.pixels, bytes);
            }
        } else {
            unsafe {
                self.large.pixels.write_bytes(0, bytes);
            }
        }
        let mut draw = |surface: &mut Canvas, layer: Layer| {
            paint(surface, l.w * 2, l.h * 2, scale * 2., (0, 0), |dc| {
                let mut art = Icon {
                    dc,
                    art: model.track.cover.as_ref(),
                    cache: &mut self.badge,
                    scale: scale * 2.,
                };
                let mut media = media;
                if let Some(m) = &mut media {
                    m.context = (&mut art as *mut Icon).cast()
                }
                let item = Capsule {
                    parts,
                    drop: l.drop_kind,
                    count: model.count,
                    done: model.done,
                    overdue: model.overdue,
                    todo_hot: model.hot == Hit::Tasks,
                    todo_open: model.panel == Panel::Todo,
                    shelf_hot: model.hot == Hit::Shelf,
                    shelf_open: model.panel == Panel::Shelf,
                    choosing: l.drop_kind > 0,
                    has_items: l.shelf_counted,
                    transfer_hot: matches!(model.hot, Hit::Transfer(_))
                        || model.panel == Panel::Transfer,
                    transfer: (l.parts.transfer > 0).then_some(&l.transfer),
                    recording: rec.as_ref(),
                    media: media.as_ref(),
                    notice: None,
                };
                unsafe {
                    paint_frame(
                        dc.cast(),
                        &lifecycle,
                        layer,
                        &pose,
                        &face,
                        l.media_alpha,
                        &item,
                        badge,
                    )
                }
                .then_some(())
            })
        };
        if let Some(m) = cached_media {
            if !hit {
                draw(&mut self.large, Layer::Still)?;
                let mut pixels = self
                    .playing_plate
                    .take()
                    .map(|p| p.pixels)
                    .unwrap_or_default();
                pixels.clear();
                // Growing across monitors must not double a near-limit buffer.
                pixels.reserve_exact(bytes);
                pixels.extend_from_slice(self.large.pixels_for(l.w * 2, l.h * 2)?);
                self.playing_plate = Some(PlaybackPlate {
                    size: (l.w, l.h, l.dpi),
                    segments: (
                        l.parts.todo,
                        l.parts.shelf,
                        l.parts.todo_label,
                        l.shelf_counted,
                    ),
                    tasks: (model.count, model.done, model.overdue),
                    controls: (m.toggle, m.muted, m.has_progress),
                    title: title.to_vec(),
                    cover: model.track.cover.as_ref().map(std::sync::Arc::downgrade),
                    pixels,
                });
            }
            draw(&mut self.large, Layer::Motion)?;
        } else {
            draw(&mut self.large, Layer::All)?;
        }
        unsafe { mori_island_canvas_resolve(&mut self.strip, &self.large) }.then_some(self.strip.dc)
    }
    pub fn reserve_board_rows(&mut self, extra: i32) {
        self.board_extra = Some(extra.max(0));
    }
    pub fn clear_panel(&mut self) {
        self.board_extra = None;
        self.back = Canvas::default();
        self.album = CoverCache::default();
        self.content = Canvas::default();
        self.panel_samples = Canvas::default();
        self.tool_frame = None;
        self.player_frame = None;
        self.edges = vec![];
        self.saved_edge = vec![];
        self.background = vec![];
        self.cached = None;
    }
    /// Only the opaque pixels can be handed off to an interactive HWND.
    /// Its hard region must not cover the compositor's antialiased shoulder
    /// or the outer arc. Runs are merged so the body costs a single rect.
    pub fn board_bands(&self, frame: [i32; 4]) -> Vec<[i32; 4]> {
        let mut spans: Vec<[i32; 4]> = Vec::new();
        let Some((_, area, _)) = self.cached else {
            return spans;
        };
        let [x, y, w, h] = frame;
        let [l, t, r, b] = area;
        if !(1..=4096).contains(&w)
            || !(1..=4096).contains(&h)
            || self.background.len() != (w * h * 4) as usize
            || l < x
            || t < y
            || r > x.saturating_add(w)
            || b > y.saturating_add(h)
            || r <= l
            || b <= t
        {
            return spans;
        }
        for row in 0..b - t {
            let at = (((row + t - y) * w + l - x) * 4) as usize;
            let line = &self.background[at..at + ((r - l) * 4) as usize];
            let mut first = 0;
            let mut end = (r - l) as usize;
            while first < end && line[first * 4 + 3] != 255 {
                first += 1;
            }
            while end > first && line[end * 4 - 1] != 255 {
                end -= 1;
            }
            if end <= first {
                continue;
            }
            if let Some(last) = spans
                .last_mut()
                .filter(|v| v[0] == first as i32 && v[2] == end as i32 && v[3] == row)
            {
                last[3] = row + 1;
            } else {
                spans.push([first as i32, row, end as i32, row + 1]);
            }
        }
        spans
    }
    pub fn panel(
        &mut self,
        model: &Model,
        anchor: [i32; 4],
        bounds: [i32; 4],
        dpi: u32,
        amount: f32,
    ) -> Option<(HDC, [i32; 4])> {
        self.panel_with_board(model, anchor, bounds, dpi, amount, None, |_| false)
            .map(|(dc, window, _)| (dc, window))
    }
    /// The native child supplies its own pixels during the reveal. It stays
    /// hidden and cannot take input until the contour reaches the final size.
    pub fn panel_with_board(
        &mut self,
        model: &Model,
        anchor: [i32; 4],
        bounds: [i32; 4],
        dpi: u32,
        amount: f32,
        wallpaper: Option<&crate::panel::Image<'_>>,
        board: impl FnOnce(HDC) -> bool,
    ) -> Option<(HDC, [i32; 4], [i32; 4])> {
        let rect = |v: [i32; 4]| Rect {
            left: v[0],
            top: v[1],
            right: v[2],
            bottom: v[3],
        };
        let shape = Contour::new(rect(anchor), rect(bounds), dpi, amount);
        let b = shape.bounds;
        let (w, h) = (b.right - b.left, b.bottom - b.top);
        if !(1..=4096).contains(&w) || !(1..=4096).contains(&h) {
            return None;
        }
        let key = (anchor, bounds, dpi);
        let length = (w * h * 4) as usize;
        let reuse = amount >= 1. && self.cached == Some(key) && self.background.len() == length;
        let extra = self
            .board_extra
            .take()
            .filter(|_| matches!(model.panel, Panel::Todo | Panel::Shelf))
            .unwrap_or(-1);
        if !self.back.prepare_board(w, h, extra, !reuse) {
            return None;
        }
        if reuse {
            unsafe {
                std::ptr::copy_nonoverlapping(self.background.as_ptr(), self.back.pixels, length)
            }
        } else {
            if !unsafe { mori_island_paint_contour(&shape, self.back.pixels.cast()) } {
                return None;
            }
            if amount >= 1. {
                self.background.clear();
                self.background.extend_from_slice(unsafe {
                    std::slice::from_raw_parts(self.back.pixels, length)
                });
                self.cached = Some(key);
            }
        }
        let scale = dpi as f32 / 96.;
        let width = (bounds[2] - bounds[0]) as f32 / scale;
        let tool = matches!(model.panel, Panel::Computer | Panel::Transfer);
        if model.panel != Panel::Player {
            self.player_frame = None;
        }
        if !tool {
            self.tool_frame = None;
        }
        if !tool && model.panel != Panel::Player {
            self.panel_samples = Canvas::default();
        }
        if matches!(model.panel, Panel::Todo | Panel::Shelf) {
            let (cw, ch) = (bounds[2] - bounds[0], bounds[3] - bounds[1]);
            // At 100% the interactive HWND may still be hidden. The host
            // decides whether a preview is needed until that handoff ends.
            if amount > 0.28
                && self.content.prepare_board(cw, ch, extra, false)
                && board(self.content.dc)
            {
                // WM_PRINTCLIENT is opaque BGRX. Preserve the antialiased rim
                // and shadows by blending only into the fully opaque interior.
                unsafe {
                    GdiFlush();
                    let dst = std::slice::from_raw_parts_mut(self.back.pixels, length);
                    let src =
                        std::slice::from_raw_parts(self.content.pixels, (cw * ch * 4) as usize);
                    let alpha = (panel_ink(amount) * 256.) as u32;
                    let r = shape.reveal;
                    let left = r.left.max(bounds[0]).max(b.left);
                    let right = r.right.min(bounds[2]).min(b.right);
                    if left < right {
                        let size = ((right - left) * 4) as usize;
                        for y in
                            r.top.max(bounds[1]).max(b.top)..r.bottom.min(bounds[3]).min(b.bottom)
                        {
                            let to = (((y - b.top) * w + left - b.left) * 4) as usize;
                            let from = (((y - bounds[1]) * cw + left - bounds[0]) * 4) as usize;
                            for (out, pixel) in dst[to..to + size]
                                .chunks_exact_mut(4)
                                .zip(src[from..from + size].chunks_exact(4))
                            {
                                tint_panel_pixel(out, pixel, alpha);
                            }
                        }
                    }
                }
            }
        } else if amount > 0.28 {
            // Panel captions reset the world matrix to snap to physical
            // pixels. Paint at the origin, then composite into the reveal.
            let (cw, ch) = (bounds[2] - bounds[0], bounds[3] - bounds[1]);
            let size = (cw, ch, dpi);
            let reuse = self
                .player_frame
                .as_ref()
                .is_some_and(|frame| frame.matches(model, size))
                || self
                    .tool_frame
                    .as_ref()
                    .is_some_and(|frame| frame.matches(model, size));
            if !reuse {
                self.player_frame = None;
                self.tool_frame = None;
                if !(1..=4096).contains(&cw)
                    || !(1..=4096).contains(&ch)
                    || !self.content.prepare(cw, ch, true)
                {
                    return None;
                }
            }
            // Copy only into the opaque interior. Extending an opaque
            // rectangular texture into the shadow produces square corners.
            if let Some(image) = wallpaper {
                let (iw, ih) = (image.width as usize, image.height as usize);
                if !(1..=1536).contains(&iw)
                    || !(1..=1536).contains(&ih)
                    || image.pixels.len() != iw * ih * 4
                {
                    return None;
                }
                let dst = unsafe { std::slice::from_raw_parts_mut(self.back.pixels, length) };
                let a = (smooth((amount - 0.28) / 0.72) * 256.) as u32;
                let r = shape.reveal;
                let left = r.left.max(bounds[0]).max(b.left);
                let right = r.right.min(bounds[2]).min(b.right);
                if left < right {
                    for y in r.top.max(bounds[1]).max(b.top)..r.bottom.min(bounds[3]).min(b.bottom)
                    {
                        let src_y = (y - bounds[1]) as usize * ih / ch as usize;
                        let src = &image.pixels[src_y * iw * 4..][..iw * 4];
                        let offset = (((y - b.top) * w + left - b.left) * 4) as usize;
                        let row = &mut dst[offset..][..(right - left) as usize * 4];
                        let start = (left - bounds[0]) as usize;
                        if iw == cw as usize {
                            // Native-size backgrounds do not need a divide
                            // for every pixel. Preserve premultiplied edges.
                            for (out, pixel) in row
                                .chunks_exact_mut(4)
                                .zip(src[start * 4..].chunks_exact(4))
                            {
                                tint_panel_pixel(out, pixel, a);
                            }
                        } else {
                            for (x, out) in row.chunks_exact_mut(4).enumerate() {
                                let j = (x + start) * iw / cw as usize * 4;
                                tint_panel_pixel(out, &src[j..j + 4], a);
                            }
                        }
                    }
                }
            }
            if !reuse {
                // Supersample small controls in the same scratch DIB as the
                // other panels. Do not enlarge an already high-DPI deck.
                let player = model.panel == Panel::Player;
                let sample = (tool && cw * ch <= 1024 * 1024
                    || player && dpi < 192 && cw * ch <= 512 * 1024)
                    && self.panel_samples.prepare(cw * 2, ch * 2, true);
                if !sample {
                    self.panel_samples = Canvas::default();
                }
                let mut frame = None;
                let (surface, k) = if sample {
                    (&mut self.panel_samples, 2)
                } else {
                    (&mut self.content, 1)
                };
                let density = scale * k as f32;
                paint(surface, cw * k, ch * k, density, (0, 0), |dc| {
                    let g = unsafe { Graphics::borrowed(dc.cast(), density) }?;
                    match model.panel {
                        Panel::Transfer => model
                            .transfer
                            .map_or(Some(()), |t| t.draw(&g, width, model.hot)),
                        Panel::Computer => match model.devices {
                            Some(devices) => devices.paint(&g, width, model.hot),
                            None => crate::ControlCenter::default().paint(&g, width, model.hot),
                        },
                        Panel::Player => {
                            frame = Some(crate::player::desktop::draw(
                                g,
                                dc,
                                size,
                                density,
                                model,
                                &mut self.album,
                            )?);
                            Some(())
                        }
                        _ => Some(()),
                    }
                })?;
                if sample
                    && !unsafe {
                        mori_island_canvas_resolve(&mut self.content, &self.panel_samples)
                    }
                {
                    return None;
                }
                self.player_frame = frame;
                if tool {
                    self.tool_frame = Some(ToolFrame {
                        size,
                        panel: model.panel,
                        hot: model.hot,
                        devices: model.devices.map(crate::ControlCenter::paint_key),
                        transfer: if model.panel == Panel::Transfer {
                            model.transfer.cloned()
                        } else {
                            None
                        },
                    });
                }
            }
            let alpha = panel_ink(amount);
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: (255. * alpha) as u8,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let visible = shape.reveal;
            let (rw, rh) = (visible.right - visible.left, visible.bottom - visible.top);
            if rw > 0 && rh > 0 {
                let offset = if bounds[3] <= anchor[1] { ch - rh } else { 0 };
                self.edges.clear();
                self.saved_edge.clear();
                if tool || model.panel == Panel::Player {
                    // The cover glow spans most of the deck. A rectangular
                    // source-over would paint it into the round corners and
                    // shadow. Trim only the non-opaque ends of each scanline.
                    let dx = visible.left - b.left;
                    let dy = visible.top - b.top;
                    let sx = visible.left - bounds[0];
                    if dx < 0
                        || dy < 0
                        || sx < 0
                        || offset < 0
                        || dx + rw > w
                        || dy + rh > h
                        || sx + rw > cw
                        || offset + rh > ch
                    {
                        return None;
                    }
                    let dst = unsafe { std::slice::from_raw_parts(self.back.pixels, length) };
                    let src = unsafe {
                        std::slice::from_raw_parts_mut(self.content.pixels, (cw * ch * 4) as usize)
                    };
                    for row in 0..rh {
                        let a = (((dy + row) * w + dx) * 4) as usize;
                        let s = (((offset + row) * cw + sx) * 4) as usize;
                        let mut left = 0;
                        let mut right = rw as usize * 4;
                        while left < right && dst[a + left + 3] != 255 {
                            left += 4;
                        }
                        while right > left && dst[a + right - 1] != 255 {
                            right -= 4;
                        }
                        for range in [s..s + left, s + right..s + rw as usize * 4] {
                            if !range.is_empty() {
                                if self.player_frame.is_some() || self.tool_frame.is_some() {
                                    self.edges.push((range.start, range.len()));
                                    self.saved_edge.extend_from_slice(&src[range.clone()]);
                                }
                                src[range].fill(0);
                            }
                        }
                    }
                }
                unsafe {
                    let ok = GdiAlphaBlend(
                        self.back.dc,
                        visible.left - b.left,
                        visible.top - b.top,
                        rw,
                        rh,
                        self.content.dc,
                        visible.left - bounds[0],
                        offset,
                        rw,
                        rh,
                        blend,
                    );
                    GdiFlush();
                    let mut at = 0;
                    for &(offset, len) in &self.edges {
                        std::ptr::copy_nonoverlapping(
                            self.saved_edge.as_ptr().add(at),
                            self.content.pixels.add(offset),
                            len,
                        );
                        at += len;
                    }
                    if ok == 0 {
                        self.player_frame = None;
                        return None;
                    }
                }
                // Bars animate over the composited image. Never paint them
                // into the retained cover, captions or transparent corners.
                if let Some(frame) = self.player_frame.as_ref().filter(|f| f.animated()) {
                    let origin = (bounds[0] - b.left, visible.top - b.top - offset);
                    let clip = r(
                        (visible.left - bounds[0]) as f32 / scale,
                        offset as f32 / scale,
                        rw as f32 / scale,
                        rh as f32 / scale,
                    );
                    paint(&mut self.back, w, h, scale, origin, |dc| {
                        let g = unsafe { Graphics::borrowed(dc.cast(), scale) }?;
                        g.clipped(clip, |g| frame.overlay(g, model, self.levels, alpha))
                    })?;
                }
            }
        }
        let vis = shape.reveal;
        Some((
            self.back.dc,
            [b.left, b.top, w, h],
            [vis.left, vis.top, vis.right, vis.bottom],
        ))
    }
}
