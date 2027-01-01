//! Fetch only while the active player has its own opt-in. NetEase uses a
//! recording ID. QQ Music uses the public title and artist from Windows.
mod qq;
use super::*;
mod light;
mod location;
pub(super) use location::{enabled, set_enabled, Pin};

unsafe fn buttons() -> bool {
    (GetAsyncKeyState(VK_LBUTTON as i32) | GetAsyncKeyState(VK_RBUTTON as i32)) < 0
}
// Only bounding boxes of visible, substantial windows are collected. Do not
// query a caption, edit control, browser document or a window's contents.
unsafe fn neighbors(focus: HWND, work: RECT) -> [[i32; 4]; 8] {
    struct Survey {
        focus: HWND,
        work: RECT,
        visited: usize,
        count: usize,
        rects: [[i32; 4]; 8],
    }
    unsafe extern "system" fn collect(w: HWND, data: LPARAM) -> i32 {
        let s = &mut *(data as *mut Survey);
        s.visited += 1;
        if s.visited > 144 || s.count == s.rects.len() {
            return 0;
        }
        if w == s.focus || w == GetShellWindow() || IsWindowVisible(w) == 0 || IsIconic(w) != 0 {
            return 1;
        }
        let style = GetWindowLongW(w, GWL_EXSTYLE) as u32;
        if style & WS_EX_TRANSPARENT != 0
            || style & WS_EX_TOOLWINDOW != 0 && style & WS_EX_NOACTIVATE != 0
        {
            return 1;
        }
        let mut r: RECT = zeroed();
        if GetWindowRect(w, &mut r) == 0 {
            return 1;
        }
        let r = [
            r.left.max(s.work.left),
            r.top.max(s.work.top),
            r.right.min(s.work.right),
            r.bottom.min(s.work.bottom),
        ];
        if r[2] - r[0] >= 150 && r[3] - r[1] >= 86 {
            let mut cloaked = 0u32;
            use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
            DwmGetWindowAttribute(
                w,
                DWMWA_CLOAKED as u32,
                (&mut cloaked as *mut u32).cast(),
                4,
            );
            if cloaked == 0 {
                s.rects[s.count] = r;
                s.count += 1;
            }
        }
        1
    }
    let mut survey = Survey {
        focus,
        work,
        visited: 0,
        count: 0,
        rects: [[0; 4]; 8],
    };
    EnumWindows(Some(collect), (&mut survey as *mut Survey) as isize);
    survey.rects
}
use mori_island::{
    desktop::{Place, Position},
    Lyrics, Score,
};
use serde_json::Value;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
};
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
// The SMTC track serial can stay unchanged while the player publishes
// a more precise NetEase recording ID. Bind every reply to its lookup.
type Lookup = (Option<u64>, Reply);
enum Reply {
    Lines(Score),
    Finished(Result<Option<Score>, &'static str>),
}
const NO_SCORE: &str = "暂无可用歌词";
const UNMATCHED: &str = "未能确认网易云曲目";
const OFFLINE: &str = "暂时无法获取歌词";
fn load(
    id: u64,
    track: &Track,
    live: &AtomicBool,
    tx: &mpsc::Sender<Lookup>,
) -> Result<Option<Score>, &'static str> {
    use crate::translation::song_document;
    let mut score = Score::default();
    let mut answered = false;
    for legacy in [false, true] {
        if !live.load(Ordering::Acquire) {
            return Err(NO_SCORE);
        }
        let Some(doc) = song_document(id, false, legacy) else {
            continue;
        };
        if doc["code"] != 200 {
            continue;
        }
        answered = true;
        let field = |name: &str| doc[name]["lyric"].as_str().unwrap_or("");
        let yrc = if !field("yrc").is_empty() {
            field("yrc")
        } else {
            field("klyric")
        };
        score = Score::parse(field("lrc"), yrc);
        if !score.empty() {
            break;
        }
    }
    if !score.lacks_words() {
        return Ok(Some(score));
    }
    // Display a usable line immediately, even if the optional word timing
    // service is slow or unreachable.
    let preview = !score.empty();
    if live.load(Ordering::Acquire) {
        if preview && tx.send((Some(id), Reply::Lines(score.clone()))).is_err() {
            return Ok(None);
        }
        if let Some(doc) = song_document(id, true, false) {
            let info = &doc["data"];
            if info["format"] == "ttml" && confirmed(info, id) {
                if let Some(xml) = info["lyrics"].as_str() {
                    let live_version =
                        track.title.to_lowercase().contains("live") || track.title.contains("现场");
                    if score.supplement(xml, track.length, live_version) {
                        return Ok(Some(score));
                    }
                }
            }
        }
    }
    if preview {
        Ok(None)
    } else if score.empty() {
        Err(if answered { NO_SCORE } else { OFFLINE })
    } else {
        Ok(Some(score))
    }
}
fn confirmed(doc: &Value, id: u64) -> bool {
    id != 0
        && doc["ncmMusicIds"].as_array().is_some_and(|ids| {
            ids.iter()
                .any(|n| n.as_u64().or_else(|| n.as_str()?.parse().ok()) == Some(id))
        })
}
struct Fetch {
    live: Arc<AtomicBool>,
    rx: mpsc::Receiver<Lookup>,
}
impl Drop for Fetch {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Provider {
    NetEase,
    QqMusic,
}
// A Windows session serial changes on reconnect and can be reused by
// another player. Only a verified QQ recording may resume without a lookup.
struct QqRecording {
    title: String,
    artist: String,
    length: i32,
}
impl QqRecording {
    fn matches(&self, track: &Track) -> bool {
        track.qq_music() && self.length == track.length
            && self.title == track.title && self.artist == track.artist
    }
}
struct SavedQq {
    song: QqRecording,
    score: Score,
    expires: u64,
}
#[derive(Default)]
pub struct Display {
    track: u64,
    provider: Option<Provider>,
    unavailable: Option<&'static str>,
    recording: Option<u64>,
    retries: usize,
    retry_at: Option<u64>,
    waiting_since: Option<u64>,
    fetch: Option<Fetch>,
    layer: Option<Lyrics>,
    qq_song: Option<QqRecording>,
    saved_qq: Option<SavedQq>,
    paused: bool,
    place: Place,
    position: Position,
    foreground: usize,
    frame: [i32; 4],
    steady: u64,
    probe: u64,
    next: u64,
    paint_after: u64,
    moving_since: Option<u64>,
    space: f32,
    scale: f32,
    dpi_check: u64,
    power_check: u64,
    saver: bool,
    pin_check: u64,
    pinned_monitor: usize,
    windows: [[i32; 4]; 8],
    survey: u64,
    sung: u64,
    idle_gap: bool,
    gap_wait: u32,
    light: Option<light::Probe>,
    pub(super) dragging: bool,
    #[cfg(test)]
    fixed_place: bool,
}
impl Display {
    fn park_qq(&mut self, now: u64) {
        if let Some(song) = self.qq_song.take() {
            if let Some(layer) = self.layer.take() {
                self.saved_qq = Some(SavedQq {
                    song, score: layer.into_score(), expires: now + 300_000,
                });
            }
        }
    }
    fn expire_qq(&mut self, now: u64) {
        if self.saved_qq.as_ref().is_some_and(|saved| now >= saved.expires) {
            self.saved_qq = None;
        }
    }
    pub(super) fn inactive(&mut self, keep_qq: bool, now: u64) {
        if !keep_qq {
            self.reset();
            return;
        }
        self.expire_qq(now);
        if self.provider.is_some() {
            self.park_qq(now);
            let saved_qq = self.saved_qq.take();
            *self = Self { saved_qq, ..Default::default() };
        }
    }
    pub(super) fn qq_status(&self, track: &Track) -> Option<&'static str> {
        if self.provider != Some(Provider::QqMusic) || self.track != track.id {
            return None;
        }
        self.unavailable.or_else(|| {
            (!track.playing && self.layer.is_none()).then_some("继续播放后显示歌词")
        })
    }
    pub fn reset(&mut self) {
        *self = Default::default()
    }
    pub fn seek(&mut self) {
        self.idle_gap = false;
        self.paint_after = 0;
        self.next = 0;
        if let Some(layer) = &mut self.layer {
            layer.seek();
        }
    }
    pub(super) fn hide_for_capture(&mut self) -> bool {
        if !self.layer.as_ref().is_some_and(Lyrics::layer_visible) {
            return false;
        }
        self.hide();
        true
    }
    pub fn hide(&mut self) {
        self.moving_since = None;
        self.light = None;
        self.dragging = false;
        self.next = 0;
        if let Some(layer) = &mut self.layer {
            layer.hide()
        }
    }
    fn start(&mut self, track: &Track) -> &'static str {
        let (tx, rx) = mpsc::channel();
        let live = Arc::new(AtomicBool::new(true));
        let guard = live.clone();
        let mut track = track.clone();
        track.cover = None;
        track.queue = Default::default();
        track.mix = Default::default();
        if std::thread::Builder::new()
            .name("mori-lyrics".into())
            .spawn(move || {
                if cfg!(test) {
                    return;
                }
                let ok = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
                let (recording, result) = if track.qq_music() {
                    (None, qq::load(&track, &guard, &tx))
                } else {
                    let recording = track.netease_id.or_else(|| {
                        mori_island::resolve_track(&track.title, &track.artist, track.length)
                    });
                    let result = recording.ok_or(UNMATCHED)
                        .and_then(|id| load(id, &track, &guard, &tx));
                    (recording, result)
                };
                if ok {
                    unsafe { RoUninitialize() }
                }
                if guard.load(Ordering::Acquire) {
                    let _ = tx.send((recording, Reply::Finished(result)));
                }
            })
            .is_err()
        {
            return NO_SCORE;
        }
        self.fetch = Some(Fetch { live, rx });
        "正在读取歌词…"
    }
    fn prepare(
        &mut self,
        track: &Track,
        netease: bool,
        now: u64,
        fresh: bool,
    ) -> Option<&'static str> {
        self.expire_qq(now);
        let provider = if track.qq_music() {
            Some(Provider::QqMusic)
        } else if netease {
            Some(Provider::NetEase)
        } else {
            None
        };
        // Keep the live layer and any pending word upgrade across a new
        // SMTC handle for the very same song. Re-anchor only the clock.
        if self.track != track.id && self.qq_song.as_ref().is_some_and(|song| song.matches(track)) {
            self.track = track.id;
            self.seek();
        }
        if self.track != track.id
            || self.provider != provider
            || self.qq_song.as_ref().is_some_and(|song| !song.matches(track))
            || matches!((self.recording, track.netease_id), (Some(a), Some(b)) if a != b)
        {
            // Discard the previous song and its worker. The same monitor,
            // manual pin and stable reading area survive a track change.
            self.park_qq(now);
            self.cancel_probe();
            self.fetch = None;
            self.layer = None;
            self.next = 0;
            self.idle_gap = false;
            self.paint_after = 0;
            self.retry_at = None;
            self.waiting_since = None;
            self.retries = 0;
            self.dragging = false;
            self.moving_since = None;
            self.sung = 0;
            self.track = track.id;
            self.provider = provider;
            self.paused = !track.playing;
            self.unavailable = None;
            self.recording = track.netease_id;
            if provider.is_none() {
                return None;
            }
            self.retry_at = Some(now);
        }
        if provider.is_none() {
            return None;
        }
        if self.recording.is_none() && track.netease_id.is_some() {
            self.recording = track.netease_id;
            if self.layer.is_none() && self.fetch.is_none() {
                self.retry_at = Some(now);
            }
        }
        if track.length == 0 {
            if self.layer.is_some() {
                self.hide();
            }
            if fresh && track.playing {
                let start = self.waiting_since.get_or_insert(now);
                if now.saturating_sub(*start) >= 3000 {
                    *start = u64::MAX;
                    return Some("等待播放器提供进度");
                }
            }
            return None;
        }
        self.waiting_since = None;
        if provider == Some(Provider::QqMusic) {
            let resumed = self.paused && track.playing;
            self.paused = !track.playing;
            if self.layer.is_none() && self.fetch.is_none() {
                if let Some(saved) = self.saved_qq.take().filter(|s| s.song.matches(track)) {
                    self.retry_at = None;
                    self.install(track, saved.score);
                    return Some("");
                }
                if resumed && self.unavailable == Some(OFFLINE) {
                    self.retry_at = Some(now);
                    self.unavailable = None;
                    self.retries = 0;
                }
            }
        }
        if self.retry_at.is_some_and(|due| now >= due) && fresh && track.playing {
            self.retry_at = None;
            return Some(self.start(track));
        }
        let (recording, reply) = match self.fetch.as_ref()?.rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                (self.recording, Reply::Finished(Err(OFFLINE)))
            }
            Ok(value) => value,
        };
        if self.recording.is_some() && self.recording != recording {
            // The player identified a different recording before the
            // optional word data arrived. Neither preview nor full result
            // is allowed to replace the visible score.
            self.fetch = None;
            self.retries = 0;
            self.retry_at = Some(now);
            return None;
        }
        if self.recording.is_none() {
            self.recording = recording
        }
        let score = match reply {
            Reply::Lines(score) => score,
            Reply::Finished(result) => {
                self.fetch = None;
                match result {
                    Ok(Some(score)) => score,
                    Ok(None) => return None,
                    Err(_) if self.layer.is_some() => return None,
                    Err(error) => {
                        if matches!(error, UNMATCHED | OFFLINE) {
                            let delays: &[u64] = if provider == Some(Provider::QqMusic) {
                                &[800, 3500, 15000]
                            } else { &[1200, 5000] };
                            if let Some(delay) = delays.get(self.retries) {
                                self.retries += 1;
                                self.retry_at = Some(now + delay);
                                return None;
                            }
                        }
                        self.unavailable = Some(error);
                        return Some(error);
                    }
                }
            }
        };
        self.install(track, score);
        Some("")
    }
    fn install(&mut self, track: &Track, score: Score) {
        self.unavailable = None;
        self.retries = 0;
        if let Some(layer) = &mut self.layer {
            layer.upgrade(score);
        } else {
            self.qq_song = track.qq_music().then(|| QqRecording {
                title: track.title.clone(), artist: track.artist.clone(), length: track.length,
            });
            let art = track
                .cover
                .as_ref()
                .filter(|v| v.w == 160 && v.h == 160)
                .map_or(&[][..], |v| v.bytes.as_slice());
            self.layer = Some(Lyrics::new(score, art));
        }
        self.next = 0;
        self.idle_gap = false;
    }
    pub unsafe fn update(
        &mut self,
        track: &Track,
        netease: bool,
        time: i32,
        now: u64,
        motion: bool,
        fresh: bool,
        panel: [i32; 4],
        pin: Option<Pin>,
    ) -> Option<&'static str> {
        let notice = self.prepare(track, netease, now, fresh);
        if self.layer.is_none() || track.length == 0 {
            return notice;
        }
        if !track.playing || self.provider.is_none() || !fresh {
            self.hide();
            return notice;
        }
        if notice.is_some_and(|message| !message.is_empty()) {
            return notice;
        }
        if self.dragging {
            return None;
        }
        if now >= self.power_check {
            self.power_check = now + 4000;
            let mut power = zeroed();
            self.saver = windows_sys::Win32::System::Power::GetSystemPowerStatus(&mut power) != 0
                && power.SystemStatusFlag != 0;
        }
        let motion = motion && !self.saver;
        if now < self.paint_after {
            return None;
        }
        self.paint_after = now + if motion { 13 } else { 32 };
        let button = buttons();
        let focus = GetForegroundWindow();
        // Do no shaping, display queries or luminance reads while a window
        // is being dragged. A selection without a moved window stays visible.
        if button && self.position.held(focus as usize, now) {
            self.yield_drag(now);
            return None;
        }
        let (time, changed) = self.layer.as_mut()?.follow(time, now, track);
        if changed {
            self.next = 0;
        }
        #[cfg(test)]
        let inspect = !self.fixed_place;
        #[cfg(not(test))]
        let inspect = true;
        if inspect && (now >= self.next || button || self.moving_since.is_some()) {
            let mut rect: RECT = zeroed();
            GetWindowRect(focus, &mut rect);
            let frame = [rect.left, rect.top, rect.right, rect.bottom];
            let mut gui: GUITHREADINFO = zeroed();
            gui.cbSize = size_of::<GUITHREADINFO>() as u32;
            GetGUIThreadInfo(0, &mut gui);
            if self.position.moving(
                focus as usize,
                frame,
                button,
                gui.flags & GUI_INMOVESIZE != 0,
                now,
            ) {
                self.yield_drag(now);
                return None;
            }
            if self.moving_since.take().is_some() {
                self.next = 0;
            }
            if now >= self.next {
                self.next = now + 95;
                let cue = self.layer.as_mut()?.measure(time);
                let Some((boundary, passage, drawn)) = cue else {
                    self.idle_gap = true;
                    self.gap_wait = self.layer.as_ref()?.next_cue_poll(time, track.rate);
                    self.next = now + u64::from(self.gap_wait);
                    self.cancel_probe();
                    self.layer
                        .as_mut()?
                        .suspend(now.saturating_sub(self.sung) > 600);
                    return None;
                };
                self.idle_gap = false;
                if !self.position(
                    now, focus, frame, gui, button, boundary, passage, drawn, panel, pin, motion,
                ) {
                    self.layer.as_mut()?.suspend(true);
                    self.place.width = 0;
                    self.cancel_probe();
                    return None;
                }
            }
        }
        if self.place.width > 0 && !self.idle_gap {
            self.sung = now;
            if !self
                .layer
                .as_mut()?
                .frame(time, now, track, motion, &self.place, self.space)
            {
                self.next = now + 350;
                self.place.width = 0;
            }
        }
        notice
    }
    pub(super) fn glance(&self, x: i32, y: i32, now: u64) -> (i32, i32) {
        self.layer.as_ref().map_or((0, 0), |v| v.glance(x, y, now))
    }
    pub fn yielding(&self) -> bool {
        self.moving_since.is_some()
    }
    pub fn interval(&self) -> u32 {
        if self.fetch.is_some() && self.layer.is_none() {
            60
        } else if self.layer.is_none() {
            95
        } else if self.moving_since.is_some() || self.dragging {
            32
        } else if self.idle_gap {
            self.gap_wait.clamp(if self.saver { 32 } else { 16 }, 95)
        } else if self.place.width == 0 {
            95
        } else if self.saver {
            32
        } else {
            16
        }
    }
    fn yield_drag(&mut self, now: u64) {
        let since = *self.moving_since.get_or_insert(now);
        self.steady = now;
        self.cancel_probe();
        if let Some(layer) = self.layer.as_mut() {
            layer.suspend(now.saturating_sub(since) > 600);
        }
    }
    fn cancel_probe(&self) {
        if let Some(check) = self.light.as_ref() {
            check.cancel();
        }
    }
    pub fn relocate(&mut self) {
        self.next = 0;
        self.probe = 0;
        self.pin_check = 0;
        self.pinned_monitor = 0;
        self.position = Default::default();
        self.place = Default::default();
        self.dragging = false;
        self.cancel_probe();
    }
    pub fn preview(&mut self, origin: POINT, point: POINT, dpi: u32) -> bool {
        let distance = dpi.max(96) * 6 / 96;
        if !self.dragging
            && point.x.abs_diff(origin.x) < distance
            && point.y.abs_diff(origin.y) < distance
        {
            return false;
        }
        if self
            .layer
            .as_mut()
            .is_some_and(|l| l.preview(point.x, point.y))
        {
            self.dragging = true;
            self.cancel_probe();
        }
        self.dragging
    }
    unsafe fn position(
        &mut self,
        now: u64,
        focus: HWND,
        frame: [i32; 4],
        gui: GUITHREADINFO,
        button: bool,
        boundary: bool,
        passage: f32,
        drawn: [i32; 3],
        panel: [i32; 4],
        pin: Option<Pin>,
        motion: bool,
    ) -> bool {
        let mut cursor = zeroed();
        GetCursorPos(&mut cursor);
        let menu = gui.flags & (GUI_INMENUMODE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE) != 0;
        let shell = focus.is_null()
            || focus == GetShellWindow()
            || focus == GetDesktopWindow()
            || IsIconic(focus) != 0;
        let mut pid = 0;
        GetWindowThreadProcessId(focus, &mut pid);
        if let Some(pin) = pin.filter(|_| now >= self.pin_check) {
            self.pinned_monitor = pin.find(self.pinned_monitor as HMONITOR) as usize;
            self.pin_check = now + 1500;
        }
        let pinned = pin.is_some() && self.pinned_monitor != 0;
        let active = if pinned {
            self.pinned_monitor
        } else if shell {
            if self.place.width == 0 {
                MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST) as usize
            } else {
                0
            }
        } else {
            MonitorFromWindow(focus, MONITOR_DEFAULTTONEAREST) as usize
        };
        let monitor =
            self.position
                .monitor(active, pinned, now, boundary && !menu && !button) as HMONITOR;
        let Some(info) = location::screen(monitor) else {
            self.relocate();
            return false;
        };
        let m = info.monitorInfo.rcMonitor;
        let a = info.monitorInfo.rcWork;
        let work = [a.left, a.top, a.right, a.bottom];
        if !shell
            && frame[0] <= m.left
            && frame[1] <= m.top
            && frame[2] >= m.right
            && frame[3] >= m.bottom
        {
            let mut explorer = 0;
            GetWindowThreadProcessId(GetShellWindow(), &mut explorer);
            if pid != explorer {
                return false;
            }
        }
        let moved =
            self.foreground != focus as usize || self.frame != frame || self.place.area != work;
        if moved {
            self.cancel_probe();
            self.steady = now;
            self.frame = frame;
            self.foreground = focus as usize;
        }
        if moved || now >= self.dpi_check {
            let (mut dx, mut dy) = (96, 96);
            GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
            self.scale = (dx as f32 / 96.).clamp(1., 4.);
            self.dpi_check = now + 1500;
        }
        let pin = pin
            .filter(|v| pinned && v.matches(info.szDevice))
            .map(|v| v.center(a));
        if moved || now >= self.survey {
            self.windows = neighbors(focus, a);
            self.survey = now + 4000;
        }
        let mut last: LASTINPUTINFO = zeroed();
        last.cbSize = size_of::<LASTINPUTINFO>() as u32;
        if GetLastInputInfo(&mut last) != 0 {
            let idle = (windows_sys::Win32::System::SystemInformation::GetTickCount64() as u32)
                .wrapping_sub(last.dwTime);
            let t = ((idle as f32 - 1900.) / 3900.).clamp(0., 1.);
            let target = t * t * (3. - 2. * t);
            self.space += (target - self.space) * if target < self.space { 0.48 } else { 0.28 };
        }
        let mut caret = [0; 4];
        if !gui.hwndCaret.is_null() {
            let mut point = POINT {
                x: gui.rcCaret.left,
                y: gui.rcCaret.top,
            };
            if ClientToScreen(gui.hwndCaret, &mut point) != 0 {
                let pad = (54. * self.scale) as i32;
                caret = [
                    point.x - pad,
                    point.y - pad,
                    point.x + pad + 3,
                    point.y + pad + (gui.rcCaret.bottom - gui.rcCaret.top).max(16),
                ];
            }
        }
        self.position.setup(
            now,
            focus as usize,
            pid,
            work,
            if shell { [0; 4] } else { frame },
            caret,
            panel,
            self.windows,
            (cursor.x, cursor.y),
            self.scale,
            if motion && pin.is_none() { passage } else { 0. },
        );
        let stable = !button && !menu && !focus.is_null() && now.saturating_sub(self.steady) > 450;
        if !stable {
            self.cancel_probe();
        }
        let previous = self.place;
        let mut contrast = None;
        if let Some(result) = self
            .light
            .as_mut()
            .and_then(light::Probe::poll)
            .filter(|r| {
                stable
                    && r.area.focus == focus as usize
                    && r.area.work == work
                    && r.area.frame == frame
            })
        {
            if let Some((blank, bright, edge)) = result.margins {
                if pin.is_none() && motion {
                    self.position.update(blank, bright, edge)
                }
            }
            contrast = Some((result.area.center, result.levels));
        }
        let mut at = self
            .position
            .resolve(now, boundary, drawn, pin, button, menu);
        let center = [at.x, at.y, at.width];
        if center == [previous.x, previous.y, previous.width] && previous.area == work {
            at.levels = previous.levels;
        }
        if let Some((_, levels)) = contrast.filter(|(point, _)| *point == center) {
            at.levels = levels;
        }
        if stable && now >= self.probe && at.width > 0 {
            self.probe = now + if self.saver { 2400 } else { 1600 };
            let check_margins =
                motion && pin.is_none() && frame[0] <= a.left + 12 && frame[2] >= a.right - 12;
            let margins = if check_margins {
                [self.position.margin(-1), self.position.margin(1)]
            } else {
                [(0, 0, 0); 2]
            };
            let [w, h, offset] = drawn;
            let exclude = if self.layer.as_ref().is_some_and(Lyrics::layer_visible) {
                [
                    previous.x - w / 2 - 3,
                    previous.y - h / 2 + offset - 3,
                    previous.x + w / 2 + 3,
                    previous.y + h / 2 + offset + 3,
                ]
            } else {
                [0; 4]
            };
            if self.light.is_none() {
                self.light = light::Probe::start();
            }
            if let Some(probe) = &mut self.light {
                probe.request(light::Area {
                    focus: focus as usize,
                    frame,
                    work,
                    exclude,
                    center,
                    margins,
                    scale: self.scale,
                });
            }
        }
        self.place = at;
        self.place.width > 0
    }
}
#[cfg(test)]
fn fixture_worker(display: &mut Display) -> mpsc::Sender<Lookup> {
    let (tx, rx) = mpsc::channel();
    display.fetch = Some(Fetch {
        live: Arc::new(AtomicBool::new(true)),
        rx,
    });
    tx
}

#[test]
fn late_player_clock_and_temporary_failures_do_not_latch_lyrics_off() {
    let mut display = Display::default();
    let mut track = Track {
        id: 7,
        playing: true,
        ..Default::default()
    };
    assert!(display.prepare(&track, true, 0, true).is_none());
    assert!(display.fetch.is_none());
    track.length = 20000;
    assert!(display.prepare(&track, true, 1, true).is_some());
    for (now, expected) in [(10, Some(1210)), (1220, Some(6220)), (6230, None)] {
        let tx = fixture_worker(&mut display);
        tx.send((None, Reply::Finished(Err(UNMATCHED))))
            .ok()
            .unwrap();
        let note = display.prepare(&track, true, now, true);
        assert_eq!(display.retry_at, expected);
        if let Some(due) = expected {
            assert!(note.is_none());
            assert!(display.prepare(&track, true, due - 1, true).is_none());
            assert!(display.prepare(&track, true, due, false).is_none());
            assert!(display.prepare(&track, true, due, true).is_some());
        } else {
            assert_eq!(note, Some(UNMATCHED));
        }
    }
    track.netease_id = Some(42);
    assert!(display.prepare(&track, true, 6500, true).is_some());
    let old = fixture_worker(&mut display);
    track.id += 1;
    track.playing = false;
    display.prepare(&track, true, 6600, true);
    assert!(old.send((None, Reply::Finished(Err(OFFLINE)))).is_err());
    assert!(display.layer.is_none() && display.fetch.is_none());
}

#[test]
fn late_recording_identity_cannot_mix_scores_for_same_named_tracks() {
    let mut display = Display {
        track: 7,
        provider: Some(Provider::NetEase),
        ..Default::default()
    };
    let mut track = Track {
        id: 7,
        playing: true,
        length: 30000,
        netease_id: Some(456),
        ..Default::default()
    };
    let early = fixture_worker(&mut display);
    let line = || Score::parse("[00:00.01]首个样例\n[00:05.00]下一项", "");
    early.send((Some(123), Reply::Lines(line()))).ok().unwrap();
    assert!(display.prepare(&track, true, 100, true).is_none());
    assert!(display.layer.is_none() && display.fetch.is_none());
    assert_eq!(display.retry_at, Some(100));
    assert!(early
        .send((Some(123), Reply::Finished(Ok(Some(line())))))
        .is_err());
    assert!(display.prepare(&track, true, 101, true).is_some());
    let current = fixture_worker(&mut display);
    current
        .send((Some(456), Reply::Lines(line())))
        .ok()
        .unwrap();
    assert_eq!(display.prepare(&track, true, 102, true), Some(""));
    assert!(display.layer.is_some());
    track.netease_id = Some(789);
    track.playing = false;
    display.prepare(&track, true, 103, true);
    assert!(display.layer.is_none());
    assert!(current
        .send((Some(456), Reply::Finished(Ok(Some(line())))))
        .is_err());
}

#[test]
#[ignore = "creates an isolated offscreen layered window with synthetic timing"]
fn native_lyrics_present_before_optional_timing_and_hide_on_pause() {
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED).unwrap();
        {
            let mut display = Display {
                track: 7,
                provider: Some(Provider::NetEase),
                ..Default::default()
            };
            let mut track = Track {
                id: 7,
                playing: true,
                length: 15000,
                rate: 1.,
                ..Default::default()
            };
            let tx = fixture_worker(&mut display);
            let lines = "[00:01.00]显示测试\n[00:05.00]第二行测试";
            tx.send((Some(42), Reply::Lines(Score::parse(lines, ""))))
                .ok()
                .unwrap();
            assert_eq!(display.prepare(&track, true, 10, true), Some(""));
            let layer = display.layer.as_mut().unwrap();
            let first = (0..=1000).find(|at| layer.measure(*at).is_some()).unwrap();
            assert!(first >= 150);
            assert_eq!(layer.next_cue_poll(first - 165, 1.), 95);
            assert_eq!(layer.next_cue_poll(first - 70, 1.), 70);
            assert_eq!(layer.next_cue_poll(first - 70, 2.), 35);
            let left = GetSystemMetrics(SM_XVIRTUALSCREEN) - 1600;
            display.place = Place {
                x: left + 600,
                y: 300,
                width: 550,
                em: 32.,
                area: [left, 0, left + 1200, 900],
                side: 0,
                levels: [90; 5],
                avoid: false,
            };
            display.fixed_place = true;
            let tick = |d: &mut Display, track: &Track, now| {
                d.update(track, true, 1800, now, true, true, [0; 4], None)
            };
            tick(&mut display, &track, 120);
            tick(&mut display, &track, 460);
            assert!(display.layer.as_ref().unwrap().layer_visible());
            tx.send((Some(42), Reply::Finished(Ok(None)))).ok().unwrap();
            tick(&mut display, &track, 490);
            assert!(display.fetch.is_none() && display.layer.as_ref().unwrap().layer_visible());
            track.playing = false;
            tick(&mut display, &track, 550);
            assert!(!display.layer.as_ref().unwrap().layer_visible());
            assert!(display.layer.as_mut().unwrap().measure(2200).is_some());
        }
        RoUninitialize();
    }
}
#[test]
fn community_reply_must_match_requested_song() {
    let doc = serde_json::json!({"ncmMusicIds":[123,"456"]});
    assert!(confirmed(&doc, 123) && confirmed(&doc, 456));
    assert!(!confirmed(&doc, 124) && !confirmed(&doc, 0))
}

#[test]
fn qq_lyrics_switch_player_discards_old_fetch_even_for_the_same_serial() {
    let mut display = Display {
        track: 42, recording: Some(11), provider: Some(Provider::NetEase), ..Default::default()
    };
    let old = fixture_worker(&mut display);
    let mut t = Track {
        id: 42, playing: true, player: "Tencent.QQMusic".into(), length: 12_000,
        title: "纸船".into(), artist: "测试甲".into(), ..Default::default()
    };
    assert_eq!(display.prepare(&t, false, 100, true), Some("正在读取歌词…"));
    assert!(display.recording.is_none());
    assert!(old.send((Some(11), Reply::Finished(Ok(None)))).is_err());
    let current = fixture_worker(&mut display);
    let score = Score::parse("[00:02.00]测试文本\n[00:06.00]测试结束", "");
    current.send((None, Reply::Finished(Ok(Some(score))))).ok().unwrap();
    assert_eq!(display.prepare(&t, false, 101, true), Some(""));
    assert!(display.layer.is_some());
    t.id += 1;
    t.title = "另一条测试".into();
    t.playing = false;
    display.prepare(&t, false, 150, true);
    assert!(display.layer.is_none());
    assert_eq!(display.qq_status(&t), Some("继续播放后显示歌词"));
    t.playing = true;
    assert_eq!(display.prepare(&t, false, 210, true), Some("正在读取歌词…"));
    let worker = fixture_worker(&mut display);
    worker.send((None, Reply::Finished(Err(NO_SCORE)))).ok().unwrap();
    assert_eq!(display.prepare(&t, false, 220, true), Some(NO_SCORE));
    assert_eq!(display.qq_status(&t), Some(NO_SCORE));
    t.id += 1;
    assert_eq!(display.qq_status(&t), None);
    display.prepare(&t, false, 300, true);
    assert_eq!(display.qq_status(&t), None);
}

#[test]
fn qq_resume_keeps_only_the_verified_recording_and_never_reopens_a_disabled_layer() {
    let mut display = Display::default();
    let mut song = Track {
        id: 79, playing: true, player: "Tencent.QQMusic".into(), length: 240_500,
        title: "样本".into(), artist: "测试".into(), ..Default::default()
    };
    display.prepare(&song, false, 10, true);
    let worker = fixture_worker(&mut display);
    let score = Score::parse("[00:12.00]测试开始\n[00:51.00]第二行\n[02:02.00]第三行", "");
    worker.send((None, Reply::Lines(score))).ok().unwrap();
    assert_eq!(display.prepare(&song, false, 20, true), Some(""));
    song.playing = false;
    display.prepare(&song, false, 50, true);
    display.hide();
    song.playing = true;
    song.id += 1;
    assert_eq!(display.prepare(&song, false, 100, true), None);
    assert!(display.layer.is_some() && display.fetch.is_some());
    display.inactive(true, 120);
    assert!(display.layer.is_none() && display.fetch.is_none() && display.saved_qq.is_some());
    assert!(worker.send((None, Reply::Finished(Err(OFFLINE)))).is_err());
    display.inactive(true, 130);
    song.id += 1;
    assert_eq!(display.prepare(&song, false, 500, true), Some(""));
    assert!(display.fetch.is_none());
    assert!(display.layer.as_mut().unwrap().measure(52_403).is_some());
    display.inactive(true, 550);
    song.length = 60_055;
    assert_eq!(display.prepare(&song, false, 575, true), Some("正在读取歌词…"));
    assert!(display.layer.is_none() && display.saved_qq.is_none());
    display.install(&song, Score::parse("[00:02]新测试", ""));
    display.inactive(true, 580);
    display.inactive(true, 300_581);
    assert!(display.saved_qq.is_none());
    display.prepare(&song, false, 301_000, true);
    display.install(&song, Score::parse("[00:02]新测试", ""));
    display.inactive(false, 301_100);
    assert!(display.layer.is_none() && display.saved_qq.is_none() && display.fetch.is_none());
}

#[test]
fn qq_retries_failed_lookups_without_polling_forever_and_rearms_on_resume() {
    let mut display = Display::default();
    let mut song = Track {
        id: 23, playing: true, player: "Tencent.QQMusic".into(), length: 186_000,
        title: "样本".into(), artist: "测试".into(), ..Default::default()
    };
    let mut now = 20;
    for delay in [800, 3500, 15000, 0] {
        assert_eq!(display.prepare(&song, false, now, true), Some("正在读取歌词…"));
        let worker = fixture_worker(&mut display);
        worker.send((None, Reply::Finished(Err(OFFLINE)))).ok().unwrap();
        now += 100;
        let result = display.prepare(&song, false, now, true);
        if delay > 0 {
            assert!(result.is_none());
            assert!(display.prepare(&song, false, now+delay-1, true).is_none());
        } else {
            assert_eq!(result, Some(OFFLINE));
        }
        now += delay;
    }
    assert!(display.prepare(&song, false, now+60000, true).is_none());
    song.playing = false;
    display.prepare(&song, false, now+60100, true);
    song.playing = true;
    assert_eq!(display.prepare(&song, false, now+60400, true), Some("正在读取歌词…"));
}
