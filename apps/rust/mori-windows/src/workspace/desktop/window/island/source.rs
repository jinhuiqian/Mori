//! All media API calls and shell probes are off the UI thread. Neither
//! a keyboard shortcut nor activating the player is a transport fallback.
mod commands;
mod cover;
mod netease;
use super::*;
use commands::{Commands, Preview};
use mori_island::desktop::Artwork;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, SyncSender},
    Arc,
};
use windows::Media::MediaPlaybackAutoRepeatMode as Repeat;
use windows::Win32::System::WinRT::*;
use windows::{
    core::Interface,
    Foundation::{AsyncStatus, IAsyncOperation, TypedEventHandler},
    Media::Control::*,
    Storage::Streams::DataReader,
};
type Manager = GlobalSystemMediaTransportControlsSessionManager;
type Session = GlobalSystemMediaTransportControlsSession;
type Status = GlobalSystemMediaTransportControlsSessionPlaybackStatus;
type Token = windows::Foundation::EventRegistrationToken;

struct Watch {
    session: Session,
    metadata: Option<Token>,
    playback: Option<Token>,
}
impl Watch {
    fn new(session: Session, sender: &Commands) -> Self {
        let tx = sender.clone();
        let metadata = session
            .MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
                let _ = tx.try_send(Command::Metadata);
                Ok(())
            }))
            .ok();
        let tx = sender.clone();
        let playback = session
            .PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
                let _ = tx.try_send(Command::Refresh);
                Ok(())
            }))
            .ok();
        Self {
            session,
            metadata,
            playback,
        }
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        if let Some(t) = self.metadata.take() {
            let _ = self.session.RemoveMediaPropertiesChanged(t);
        }
        if let Some(t) = self.playback.take() {
            let _ = self.session.RemovePlaybackInfoChanged(t);
        }
    }
}

// Keep one exact transport identity. Never redirect a button to a different
// player just because Windows changed its global current session.
fn rank(
    status: Status,
    (pinned, audible, muted): (bool, bool, bool),
    prior: bool,
    current: bool,
) -> Option<(bool, u8, bool, bool, bool)> {
    let priority = match status {
        Status::Playing if !muted => 4,
        Status::Playing => 3,
        Status::Changing if prior => 2,
        Status::Paused | Status::Changing => 1,
        _ => return None,
    };
    Some((pinned, priority, audible, prior, current))
}
fn available(manager: &Manager, chosen: &Session) -> bool {
    if manager.GetCurrentSession().ok().as_ref() == Some(chosen) {
        return true;
    }
    let Ok(rows) = manager.GetSessions() else {
        return false;
    };
    (0..rows.Size().unwrap_or(0).min(64)).any(|i| rows.GetAt(i).ok().as_ref() == Some(chosen))
}
fn candidates(
    manager: &Manager,
    watch: &Option<Watch>,
    engine: &mori_island::AudioEngine,
) -> Vec<Session> {
    let current = manager.GetCurrentSession().ok();
    let mut all = Vec::with_capacity(4);
    if let Some(s) = current.as_ref() {
        all.push(s.clone());
    }
    if let Ok(rows) = manager.GetSessions() {
        for i in 0..rows.Size().unwrap_or(0).min(64) {
            if let Ok(s) = rows.GetAt(i) {
                if current.as_ref() != Some(&s) {
                    all.push(s)
                }
            }
        }
    }
    if all.len() < 2 {
        return all;
    }
    let mut ranked: Vec<_> = all
        .into_iter()
        .filter_map(|s| {
            let status = s.GetPlaybackInfo().ok()?.PlaybackStatus().ok()?;
            let key = rank(
                status,
                engine.affinity(&name(&s)),
                watch.as_ref().is_some_and(|v| v.session == s),
                current.as_ref() == Some(&s),
            )?;
            Some((key, s))
        })
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0));
    ranked.into_iter().map(|(_, s)| s).collect()
}
#[derive(Clone, Copy)]
pub enum Command {
    Refresh,
    Metadata,
    CoverReady,
    Locate,
    Panel(bool),
    Control(u64, Hit, f32),
    Sleep,
}
pub enum Update {
    Slot(Option<dock::Slot>),
    // Timestamp the player sample before the audio-session scan or any
    // queueing on the workspace thread, using its monotonic uptime clock.
    Track(Track, bool, u64, u64),
    Cover(u64, Arc<Artwork>),
    Denied(u64, Hit, u64, &'static str),
    Answered(u64, Hit, u64),
}
pub struct Source {
    pub rx: Receiver<Update>,
    tx: Commands,
    preview: Preview,
    live: Arc<AtomicBool>,
    solo: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Drop for Source {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
        let _ = self.tx.try_send(Command::Sleep);
        if self.solo.load(Ordering::Acquire) {
            self.rx = mpsc::channel().1;
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }
}
impl Source {
    #[cfg(test)]
    pub(super) fn fixture() -> Self {
        Self {
            rx: mpsc::channel().1,
            tx: Commands::new().0,
            preview: Preview::default(),
            live: Default::default(),
            solo: Default::default(),
            thread: None,
        }
    }
    pub fn spawn() -> Option<Self> {
        if cfg!(test) {
            return None;
        }
        let (tx, commands) = Commands::new();
        let (out, rx) = mpsc::sync_channel(8);
        let live = Arc::new(AtomicBool::new(true));
        let sender = tx.clone();
        let running = live.clone();
        let solo = Arc::new(AtomicBool::new(false));
        let held = solo.clone();
        let thread = std::thread::Builder::new()
            .name("mori-island-source".into())
            .spawn(move || {
                if unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_err() {
                    return;
                }
                run(commands, sender, out, &running, &held);
                unsafe { RoUninitialize() }
            })
            .ok()?;
        Some(Self {
            rx,
            tx,
            preview: Preview::default(),
            live,
            solo,
            thread: Some(thread),
        })
    }
    pub(super) fn gain(&mut self, track: u64, id: u64, value: f32) -> bool {
        self.preview.send(&self.tx, track, id, value)
    }
    pub(super) fn reconcile(&mut self, track: &mut Track, stamp: u64) {
        self.preview.reconcile(track, stamp);
    }
    pub(super) fn issue(&self, c: Command) -> Option<u64> {
        self.tx.try_send(c).ok()
    }
    pub fn send(&self, c: Command) -> bool {
        self.issue(c).is_some()
    }
}
fn wait<T: windows::core::RuntimeType + 'static>(
    op: IAsyncOperation<T>,
    live: &AtomicBool,
) -> Option<T> {
    wait_for(op, live, 1450)
}
fn wait_for<T: windows::core::RuntimeType + 'static>(
    op: IAsyncOperation<T>,
    live: &AtomicBool,
    timeout_ms: u64,
) -> Option<T> {
    let begin = Instant::now();
    while op.Status().ok()? == AsyncStatus::Started {
        if !live.load(Ordering::Acquire) || begin.elapsed() > Duration::from_millis(timeout_ms) {
            let _ = op.Cancel();
            return None;
        }
        std::thread::sleep(Duration::from_millis(8))
    }
    op.GetResults().ok()
}
fn artwork(
    p: &GlobalSystemMediaTransportControlsSessionMediaProperties,
    live: &AtomicBool,
) -> Option<Arc<Artwork>> {
    let stream = wait(p.Thumbnail().ok()?.OpenReadAsync().ok()?, live)?;
    let n = stream.Size().ok()?;
    if n == 0 || n > 4 * 1024 * 1024 {
        return None;
    }
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0).ok()?).ok()?;
    if wait::<u32>(reader.LoadAsync(n as u32).ok()?.cast().ok()?, live)? != n as u32 {
        return None;
    }
    let mut bytes = vec![0; n as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    decode_artwork(&bytes)
}
fn decode_artwork(encoded: &[u8]) -> Option<Arc<Artwork>> {
    // The input safety limit and the output thumbnail size are independent.
    // QQ Music commonly supplies a 300px JPEG. Scale it inside WIC.
    let crate::todo::picture::Pixels(w, h, bytes) =
        link::gallery::decode_fit(encoded, 4096, 12_000_000, 160)?;
    Some(Arc::new(Artwork { w, h, bytes }))
}
fn name(s: &Session) -> String {
    s.SourceAppUserModelId()
        .map(|s| s.to_string_lossy())
        .unwrap_or_default()
}
fn stamp(t: windows::Foundation::TimeSpan) -> i32 {
    (t.Duration / 10000).clamp(0, 86_400_000) as i32
}
fn mode(info: &GlobalSystemMediaTransportControlsSessionPlaybackInfo) -> u8 {
    if info
        .IsShuffleActive()
        .and_then(|v| v.Value())
        .unwrap_or(false)
    {
        return 3;
    }
    match info.AutoRepeatMode().and_then(|v| v.Value()) {
        Ok(Repeat::List) => 1,
        Ok(Repeat::Track) => 2,
        Ok(Repeat::None) => 4,
        _ => 0,
    }
}
fn next_mode(mode: u8, shuffle: bool) -> u8 {
    match mode {
        1 => 2,
        2 if shuffle => 3,
        2 | 3 => 4,
        _ => 1,
    }
}
#[derive(Default)]
struct Playing {
    identity: (String, String, String, i32),
    properties: Option<GlobalSystemMediaTransportControlsSessionMediaProperties>,
    item: Track,
    serial: u64,
    clock: i64,
    base: i32,
    seen: Option<Instant>,
    native: mori_island::NetEaseClock,
    reason: Option<&'static str>,
}
impl Playing {
    fn clear(&mut self) {
        self.identity = Default::default();
        self.properties = None;
        self.item = Track::default();
        self.clock = 0;
        self.seen = None
    }
    fn sample(&mut self, s: &Session, live: &AtomicBool, metadata: bool) -> Option<()> {
        let info = s.GetPlaybackInfo().ok()?;
        let state = info.PlaybackStatus().ok()?;
        if !matches!(state, Status::Playing | Status::Paused | Status::Changing) {
            return None;
        }
        let source = name(s);
        let changed = source != self.identity.0;
        let qq = Track::qq_source(&source);
        let follow = (!changed && !self.item.queue.is_empty()).then_some(self.item.id);
        let timeline = s.GetTimelineProperties().ok();
        let length = timeline
            .as_ref()
            .and_then(|t| {
                t.EndTime().ok().filter(|end| end.Duration > 0).or_else(|| {
                    // Some music players expose only the seekable range.
                    if !qq && !source.to_ascii_lowercase().contains("cloudmusic") {
                        return None;
                    }
                    t.MaxSeekTime()
                        .ok()
                        .filter(|v| (10_000_000..864_000_000_000).contains(&v.Duration))
                })
            })
            .map_or(0, stamp);
        let mut reset = false;
        if metadata || changed || length != self.identity.3 {
            let props = wait_for(s.TryGetMediaPropertiesAsync().ok()?, live, 350)?;
            let title = props.Title().ok()?.to_string_lossy().trim().to_owned();
            if title.is_empty() {
                return None;
            }
            let mut artist = props.Artist().map(|s| s.to_string_lossy()).unwrap_or_default();
            if qq && artist.trim().is_empty() {
                artist = props.AlbumArtist().map(|s| s.to_string_lossy()).unwrap_or_default();
            }
            let video = qq && props.PlaybackType().and_then(|t| t.Value()).is_ok_and(|kind|
                kind == windows::Media::MediaPlaybackType::Video);
            let key = (source, title, artist, length);
            if key != self.identity || self.item.video != video {
                self.serial = self.serial.wrapping_add(1).max(1);
                self.identity = key;
                reset = true;
                self.item = Track {
                    id: self.serial,
                    video,
                    player: if self.identity.0.to_ascii_lowercase().contains("cloudmusic") {
                        "cloudmusic.exe".into()
                    } else {
                        self.identity.0.as_str().into()
                    },
                    title: self.identity.1.clone(),
                    artist: self.identity.2.clone(),
                    length,
                    ..Track::default()
                };
            }
            self.properties = Some(props);
        }
        let c = info.Controls().ok()?;
        let playing = state == Status::Playing;
        let view = &mut self.item;
        // Keep the raw SMTC timeline separate from any local fallback. A
        // missing EndTime must not make each sample look like a track change.
        view.length = length;
        view.elapsed = 0;
        let previous = view.netease_id.take();
        let system = mode(&info);
        view.has_queue = self.identity.0.to_ascii_lowercase().contains("cloudmusic");
        if system != 0 {
            view.mode = system
        }
        view.can_cycle = view.has_queue || system != 0 && c.IsRepeatEnabled().unwrap_or(false);
        view.previous = c.IsPreviousEnabled().unwrap_or(false);
        view.next = c.IsNextEnabled().unwrap_or(false);
        view.toggle = c.IsPlayPauseToggleEnabled().unwrap_or(false)
            || if playing {
                c.IsPauseEnabled()
            } else {
                c.IsPlayEnabled()
            }
            .unwrap_or(false);
        view.seek = length > 0 && c.IsPlaybackPositionEnabled().unwrap_or(false);
        let rate = info
            .PlaybackRate()
            .and_then(|r| r.Value())
            .unwrap_or(1.)
            .clamp(0.1, 5.);
        if let Some(t) = timeline {
            let pos = stamp(t.Position().ok()?);
            let clock = t
                .LastUpdatedTime()
                .map(|v| v.UniversalTime)
                .unwrap_or_default();
            if reset
                || clock != self.clock
                || pos != self.base
                || playing != view.playing
                || rate != view.rate
            {
                self.base = pos;
                self.clock = clock;
                let now = (planner::now() + 11_644_473_600_000) * 10_000;
                let age = if playing && clock > 0 {
                    (now - clock).clamp(0, 20_000_000) / 10_000
                } else {
                    0
                };
                self.seen = Instant::now().checked_sub(Duration::from_millis(age as u64));
            }
            let dt = if playing {
                self.seen
                    .map_or(0., |t| t.elapsed().as_secs_f64() * 1000. * rate)
            } else {
                0.
            };
            view.elapsed = self.base.saturating_add(dt as i32).clamp(0, length.max(0));
        }
        view.playing = playing;
        view.rate = rate;
        if view.has_queue && self.native.refresh(netease::player_pid(), view) {
            if previous.is_some() && previous != view.netease_id {
                self.serial = self.serial.wrapping_add(1).max(1);
                view.id = self.serial;
                view.queue = Default::default();
            }
        }
        // An automatic next track changes the media id. Read the local
        // queue once for that transition only while it is already open.
        if follow.is_some_and(|id| self.item.has_queue && self.item.id != id) {
            let rows = self.nearby();
            self.replace_queue(rows);
        }
        Some(())
    }
    fn replace_queue(&mut self, rows: Vec<mori_island::desktop::Song>) -> bool {
        if rows.len() < 2 || !rows.iter().any(|r| r.current) {
            self.item.queue = Default::default();
            return false;
        }
        self.item.queue = Arc::new(rows);
        true
    }

    // A selection is a request for the exact queue that the user saw.
    // Replace stale rows without forwarding an outdated position to the player.
    fn check_queue(&mut self, rows: Vec<mori_island::desktop::Song>) -> bool {
        if self.item.queue.as_slice() == rows.as_slice() {
            return true;
        }
        self.reason = Some(if self.replace_queue(rows) {
            "队列已更新，请重新选择"
        } else {
            "暂时读不到播放队列"
        });
        false
    }
    fn nearby(&self) -> Vec<mori_island::desktop::Song> {
        if let Some(id) = self.item.netease_id {
            mori_island::around_id(id)
        } else {
            mori_island::around(&self.item.title, &self.item.artist, self.item.length)
        }
    }
    fn control(
        &mut self,
        manager: &Manager,
        selected: &Session,
        id: u64,
        hit: Hit,
        pos: f32,
        live: &AtomicBool,
    ) -> Option<bool> {
        if id == 0
            || id != self.item.id
            || !live.load(Ordering::Acquire)
            || !available(manager, selected)
        {
            return None;
        }
        if hit == Hit::Queue && !self.item.queue.is_empty() {
            self.item.queue = Default::default();
            return Some(true);
        }
        let s = selected.clone();
        self.sample(&s, live, true)?;
        if id == 0 || id != self.item.id || !live.load(Ordering::Acquire) || !available(manager, &s)
        {
            return None;
        }
        let c = s.GetPlaybackInfo().ok()?.Controls().ok()?;
        let valid = || live.load(Ordering::Acquire) && available(manager, &s);
        if hit == Hit::Queue && self.item.has_queue {
            let items = self.nearby();
            if !valid() {
                return None;
            }
            let only = items.len() == 1 && items[0].current && items[0].queue_count == 1;
            if !self.replace_queue(items) {
                self.reason = Some(if only {
                    "队列中只有当前歌曲"
                } else {
                    "暂时读不到播放队列"
                });
                return None;
            }
            return Some(true);
        }
        if hit == Hit::Mode && self.item.can_cycle {
            let old = mode(&s.GetPlaybackInfo().ok()?);
            if !c.IsRepeatEnabled().unwrap_or(false) || old == 0 {
                if !self.item.has_queue {
                    return None;
                }
                self.item.mode = netease::command(None, valid)?;
                return Some(true);
            }
            let shuffle = c.IsShuffleEnabled().unwrap_or(false);
            let wanted = next_mode(old, shuffle);
            if wanted == 3 {
                if !wait(s.TryChangeShuffleActiveAsync(true).ok()?, live)? {
                    return None;
                }
            } else {
                if old == 3
                    && (!shuffle || !wait(s.TryChangeShuffleActiveAsync(false).ok()?, live)?)
                {
                    return None;
                }
                let repeat = match wanted {
                    1 => Repeat::List,
                    2 => Repeat::Track,
                    _ => Repeat::None,
                };
                if !valid() || !wait(s.TryChangeAutoRepeatModeAsync(repeat).ok()?, live)? {
                    return None;
                }
            }
            for _ in 0..8 {
                if !valid() {
                    return None;
                }
                if mode(&s.GetPlaybackInfo().ok()?) == wanted {
                    return Some(true);
                }
                std::thread::sleep(Duration::from_millis(40))
            }
            return None;
        }
        if let Hit::SelectSong(song) = hit {
            if !self.item.has_queue {
                return None;
            }
            let rows = self.nearby();
            if !valid() || !self.check_queue(rows) {
                return None;
            }
            let rows = self.item.queue.as_slice();
            let picked = rows.iter().find(|v| v.id == song && !v.current)?;
            let sent = match mori_island::adjacent(
                rows,
                song,
                self.item.mode,
                self.item.playing,
                self.item.previous,
                self.item.next,
            ) {
                0 => wait(s.TrySkipPreviousAsync().ok()?, live)?,
                2 => wait(s.TrySkipNextAsync().ok()?, live)?,
                _ => netease::command(Some(picked), valid).is_some(),
            };
            if !sent {
                return None;
            }
            for _ in 0..12 {
                if !valid() {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(130));
                self.sample(&s, live, true)?;
                if self.item.id != id {
                    if self.item.queue.iter().any(|v| v.id == song && v.current) {
                        return Some(true);
                    }
                    let next = self.nearby();
                    if next.iter().any(|v| v.id == song && v.current) {
                        self.item.queue = Arc::new(next);
                        return Some(true);
                    }
                }
            }
            return None;
        }
        let op = match hit {
            Hit::Previous if self.item.previous => s.TrySkipPreviousAsync(),
            Hit::Next if self.item.next => s.TrySkipNextAsync(),
            Hit::Play if self.item.toggle => {
                if c.IsPlayPauseToggleEnabled().unwrap_or(false) {
                    s.TryTogglePlayPauseAsync()
                } else if self.item.playing {
                    s.TryPauseAsync()
                } else {
                    s.TryPlayAsync()
                }
            }
            Hit::Seek if self.item.seek && pos.is_finite() => s.TryChangePlaybackPositionAsync(
                (pos.clamp(0., 1.) as f64 * self.item.length as f64 * 10000.) as i64,
            ),
            _ => return None,
        }
        .ok()?;
        wait(op, live)
    }
}
#[cfg(test)]
#[test]
fn changed_queue_requires_another_deliberate_choice() {
    use mori_island::desktop::Song;
    let mut playing = Playing::default();
    let queue = |next: u64| {
        vec![
            Song {
                id: 13,
                index: 4,
                queue_count: 10,
                current: true,
                ..Default::default()
            },
            Song {
                id: next,
                index: 5,
                queue_count: 10,
                ..Default::default()
            },
        ]
    };
    assert!(playing.replace_queue(queue(14)));
    assert!(playing.check_queue(queue(14)));
    assert!(!playing.check_queue(queue(15)));
    assert_eq!(playing.item.queue[1].id, 15);
    assert_eq!(playing.reason, Some("队列已更新，请重新选择"));
    assert!(playing.check_queue(queue(15)));
    assert!(!playing.check_queue(vec![]));
    assert!(playing.item.queue.is_empty());
}

fn run(
    rx: Receiver<()>,
    sender: Commands,
    out: SyncSender<Update>,
    live: &AtomicBool,
    solo: &AtomicBool,
) {
    let mut engine = mori_island::AudioEngine::default();
    let mut applied = 0;
    let mut expanded = false;
    let mut shown = 0;
    let mut playing = Playing::default();
    let mut covers = cover::Covers::default();
    let (mut manager, mut watch) = (None::<Manager>, None);
    let (mut slot_at, mut retry_at, mut refresh_at, mut metadata_at) = (
        Instant::now(),
        Instant::now(),
        Instant::now(),
        Instant::now(),
    );
    let mut slot = false;
    let mut recovering = 0usize;
    let mut session_watch: Option<Watch> = None;
    let mut sessions_watch: Option<Token> = None;
    while live.load(Ordering::Acquire) {
        let now = Instant::now();
        if now >= slot_at {
            let next = unsafe { dock::locate() };
            // Explorer can announce its taskbar before the tray and the
            // accessibility layout exist. Only retry quickly after a change.
            if next.is_some() {
                recovering = 0;
            }
            let delay = [3000, 1200, 500, 180][recovering];
            recovering = recovering.saturating_sub(1);
            slot_at = now + Duration::from_millis(delay);
            if next.is_some() && !slot {
                refresh_at = now;
                metadata_at = now
            }
            slot = next.is_some();
            if out.send(Update::Slot(next)).is_err() {
                break;
            }
            if !slot {
                engine.clear();
                expanded = false;
                shown = 0;
                solo.store(false, Ordering::Release);
                playing.clear();
                covers = cover::Covers::default();
                session_watch = None;
                if let Some(m) = manager.take() {
                    if let Some(t) = watch.take() {
                        let _ = m.RemoveCurrentSessionChanged(t);
                    }
                    if let Some(t) = sessions_watch.take() {
                        let _ = m.RemoveSessionsChanged(t);
                    }
                }
            }
        }
        if slot && manager.is_none() && now >= retry_at {
            retry_at = now + Duration::from_secs(15);
            manager = Manager::RequestAsync().ok().and_then(|v| wait(v, live));
            if let Some(m) = &manager {
                let tx = sender.clone();
                let list_tx = sender.clone();
                sessions_watch = m
                    .SessionsChanged(&TypedEventHandler::new(move |_, _| {
                        let _ = list_tx.try_send(Command::Refresh);
                        Ok(())
                    }))
                    .ok();
                watch = m
                    .CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
                        let _ = tx.try_send(Command::Refresh);
                        Ok(())
                    }))
                    .ok();
            }
        }
        if slot && now >= refresh_at {
            if let Some(m) = &manager {
                let mut found = false;
                let due = now >= metadata_at || covers.due(now);
                for candidate in candidates(m, &session_watch, &engine).into_iter().take(4) {
                    if !live.load(Ordering::Acquire) {
                        break;
                    }
                    let switched = session_watch
                        .as_ref()
                        .is_none_or(|s| s.session != candidate);
                    let usable = if switched {
                        let mut next = Playing {
                            serial: playing.serial,
                            native: std::mem::take(&mut playing.native),
                            ..Default::default()
                        };
                        if next.sample(&candidate, live, true).is_some() {
                            playing = next;
                            session_watch = Some(Watch::new(candidate, &sender));
                            true
                        } else {
                            playing.native = next.native;
                            false
                        }
                    } else {
                        playing.sample(&candidate, live, due).is_some()
                    };
                    if usable {
                        if due || switched {
                            metadata_at = now + Duration::from_secs(8);
                        }
                        found = true;
                        break;
                    }
                }
                if !found {
                    session_watch = None;
                    playing.clear();
                }
            }
            let mut view = playing.item.clone();
            view.cover = covers.update(&view, playing.properties.take(), &sender);
            let standalone = if view.id == 0 {
                playing.native.refresh(netease::player_pid(), &mut view)
            } else if view.has_queue && !view.playing && view.netease_id.is_none() {
                if let Some(song) = playing.native.playing_without_session() {
                    view = song;
                    true
                } else {
                    false
                }
            } else {
                false
            };
            let observed = millis();
            engine.sample(
                &mut view,
                if standalone {
                    "cloudmusic.exe"
                } else {
                    &playing.identity.0
                },
                expanded,
                planner::now().saturating_mul(1_000_000),
            );
            shown = view.id;
            solo.store(view.mix.solo, Ordering::Release);
            let netease = !view.app_only && (standalone || view.has_queue);
            if standalone && netease {
                view.player = "cloudmusic.exe".into();
            }
            let active = view.playing;
            if out
                .send(Update::Track(view, netease, observed, applied))
                .is_err()
            {
                break;
            }
            refresh_at = Instant::now()
                + Duration::from_millis(if expanded {
                    220
                } else if active || engine.has_active_sessions() {
                    900
                } else {
                    2400
                });
            if let Some(deadline) = covers.deadline() {
                refresh_at = refresh_at.min(deadline);
            }
        }
        let mut due = slot_at;
        if slot {
            due = due.min(refresh_at);
        }
        match sender.receive(&rx, due, &mut applied) {
            Ok(Command::Locate) => {
                recovering = 3;
                slot_at = Instant::now();
            }
            Ok(Command::CoverReady) => {
                // Updating a bitmap must not resample every audio session or
                // reset the media timeline.
                if let Some((id, cover)) = covers.completed() {
                    let _ = out.try_send(Update::Cover(id, cover));
                }
                if let Some(deadline) = covers.deadline() {
                    refresh_at = refresh_at.min(deadline);
                }
            }
            Ok(Command::Metadata) => {
                refresh_at = Instant::now();
                metadata_at = refresh_at;
                covers.changed(refresh_at);
            }
            Ok(Command::Refresh) => {
                refresh_at = Instant::now();
                metadata_at = refresh_at
            }
            Ok(Command::Panel(visible)) => {
                expanded = visible;
                if !expanded {
                    playing.item.queue = Default::default();
                }
                refresh_at = Instant::now()
            }
            Ok(Command::Control(
                id,
                action @ (Hit::Gain(_) | Hit::Mute(_) | Hit::Focus(_) | Hit::Solo(_)),
                pos,
            )) => {
                if matches!(action, Hit::Solo(_)) {
                    solo.store(true, Ordering::Release)
                }
                if !live.load(Ordering::Acquire) || !slot || id != shown || !engine.act(action, pos)
                {
                    let _ = out.try_send(Update::Denied(
                        id,
                        action,
                        applied,
                        "音源已变化，请重新选择",
                    ));
                }
                // Do not rescan all sessions for every pixel of a drag.
                refresh_at = if matches!(action, Hit::Gain(_)) {
                    refresh_at.min(Instant::now() + Duration::from_millis(32))
                } else {
                    Instant::now()
                };
            }
            Ok(Command::Control(id, action, pos)) => {
                playing.reason = None;
                if !slot
                    || manager.as_ref().and_then(|m| {
                        playing.control(m, &session_watch.as_ref()?.session, id, action, pos, live)
                    }) != Some(true)
                {
                    let _ = out.try_send(Update::Denied(
                        id,
                        action,
                        applied,
                        playing.reason.unwrap_or(match action {
                            Hit::Mode => "暂时无法切换模式",
                            Hit::SelectSong(_) => "未切换歌曲，请重试",
                            Hit::Queue => "暂时读不到播放队列",
                            _ => "播放器暂未响应",
                        }),
                    ));
                } else if matches!(action, Hit::SelectSong(_) | Hit::Queue | Hit::Mode) {
                    let _ = out.try_send(Update::Answered(id, action, applied));
                }
                if matches!(action, Hit::Queue | Hit::Mode | Hit::SelectSong(_)) {
                    // The command has already sampled or verified the change.
                    refresh_at = Instant::now();
                } else {
                    refresh_at = Instant::now() + Duration::from_millis(80);
                    metadata_at = refresh_at;
                }
            }
            Ok(Command::Sleep) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    drop(session_watch);
    if let Some(m) = manager {
        if let Some(t) = watch {
            let _ = m.RemoveCurrentSessionChanged(t);
        }
        if let Some(t) = sessions_watch {
            let _ = m.RemoveSessionsChanged(t);
        }
    }
}

#[test]
#[ignore = "read-only shell and media capability check, never attaches to Explorer"]
fn shell_and_media_read_only_sample() {
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED).unwrap();
        let old = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let bar = FindWindowW(windows_sys::core::w!("Shell_TrayWnd"), null());
        let occupied = !bar.is_null()
            && IsWindowVisible(FindWindowExW(
                bar,
                null_mut(),
                windows_sys::core::w!("Mori.TaskbarIsland.DockedFace"),
                null(),
            )) != 0;
        let slot = (!bar.is_null()).then(|| dock::measure(bar)).flatten();
        println!(
            "shell monitors={} explorer={} existing_island={} slot={:?}",
            GetSystemMetrics(SM_CMONITORS),
            !bar.is_null(),
            occupied,
            slot.map(|s| (s.width, s.height, s.dpi))
        );
        if occupied {
            assert!(dock::locate().is_none())
        }
        if let Some(s) = slot {
            assert!(s.width > 0 && s.height > 0);
            let l = Layout::new(s.width, s.height, s.dpi as i32, &Track::default(), None);
            assert_eq!(l.hit(l.w - l.h / 2, l.h / 2, &Track::default()), Hit::Eyes);
            assert!(l.w <= s.width && l.h <= s.height);
        }
        if !old.is_null() {
            SetThreadDpiAwarenessContext(old);
        }
        let live = AtomicBool::new(true);
        if let Some(manager) = Manager::RequestAsync().ok().and_then(|v| wait(v, &live)) {
            let sessions = candidates(&manager, &None, &mori_island::AudioEngine::default());
            let playing = sessions
                .iter()
                .filter(|s| {
                    s.GetPlaybackInfo()
                        .ok()
                        .and_then(|v| v.PlaybackStatus().ok())
                        == Some(Status::Playing)
                })
                .count();
            println!("media sessions={} playing={playing}", sessions.len());
            for session in sessions
                .iter()
                .filter(|s| Track::qq_source(&name(s)) || name(s).to_ascii_lowercase().contains("cloudmusic"))
            {
                let mut current = Playing::default();
                let ok = current.sample(session, &live, true).is_some();
                let t = &current.item;
                let (commands, wake) = Commands::new();
                let mut pictures = cover::Covers::default();
                pictures.update(t, current.properties.take(), &commands);
                let _ = wake.recv_timeout(Duration::from_secs(3));
                let cover = pictures.update(t, None, &commands);
                let player = if Track::qq_source(&name(session)) { "qq" } else { "netease" };
                println!("{player} cover={:?} lyrics_capable={}",cover.map(|v|(v.w,v.h)),t.supports_lyrics());
                if player == "qq" { continue }
                // Keep the actual metadata and recording identifier on the device.
                println!(
                    "netease sample={ok} playing={} title={} artist={} smtc_duration={} local={} duration={} position={} matched={}",
                    t.playing, !t.title.is_empty(), !t.artist.is_empty(), current.identity.3 > 0, t.netease_id.is_some(), t.length > 0, t.elapsed > 0,
                    mori_island::resolve_track(&t.title, &t.artist, t.length).is_some()
                );
            }
        } else {
            println!("media unavailable")
        }
        RoUninitialize();
    }
}

#[test]
fn active_transport_beats_a_paused_default_and_keeps_explicit_focus() {
    let idle = (false, false, false);
    let selected = rank(Status::Paused, idle, false, true);
    let playing = rank(Status::Playing, idle, true, false);
    assert!(playing > selected);
    assert!(playing > rank(Status::Playing, (false, false, true), false, true));
    assert!(playing > rank(Status::Playing, idle, false, true));
    assert!(rank(Status::Paused, (true, false, false), false, false) > playing);
    assert_eq!(rank(Status::Stopped, idle, true, true), None);
    assert_eq!(rank(Status::Closed, idle, true, true), None);
}
