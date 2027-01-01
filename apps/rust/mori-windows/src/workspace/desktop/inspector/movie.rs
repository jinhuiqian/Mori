//! One short-lived thread per open video. The mailbox replaces an
//! unpresented frame rather than queueing playback behind the UI.
mod engine;
mod phone;
use super::{Request, Result, CHANGED};
use crate::graphics::{Canvas, R};
use crate::todo::picture::Pixels;
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc, Arc, Mutex,
    },
    time::{Duration, Instant},
};
use windows::Win32::Graphics::Direct2D::{ID2D1Bitmap, ID2D1RenderTarget};
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;
const ERROR: &str = "视频暂时无法播放，请重试或另存后查看。";
#[derive(Clone, Copy, Default, Debug)]
pub(super) struct Status {
    pub duration: f64,
    pub position: f64,
    pub playing: bool,
    pub ended: bool,
    pub waiting: bool,
    pub error: Option<&'static str>,
}
#[derive(Clone, Copy)]
pub(super) enum Control {
    Play(bool),
    Seek(f64),
    Volume(f64),
}
#[derive(Default)]
struct Slot {
    frame: Option<Pixels>,
    reusable: Option<Vec<u8>>,
    status: Status,
    posted: bool,
}
struct Shared {
    owner: usize,
    alive: AtomicBool,
    edge: AtomicU32,
    slot: Mutex<Slot>,
}
impl Shared {
    fn publish(&self, status: Status, frame: Option<Pixels>) -> Vec<u8> {
        let Ok(mut state) = self.slot.lock() else {
            return Vec::new();
        };
        state.status = status;
        let out = if let Some(img) = frame {
            state
                .frame
                .replace(img)
                .map(|f| f.2)
                .or_else(|| state.reusable.take())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        if !state.posted && self.owner != 0 && self.alive.load(Ordering::Acquire) {
            state.posted = unsafe { PostMessageW(self.owner as _, super::MOVIE_FRAME, 0, 0) } != 0;
        }
        out
    }
}
pub(super) struct Player {
    shared: Arc<Shared>,
    tx: mpsc::Sender<Control>,
    pub status: Status,
    frame: Option<Pixels>,
    prepared: Option<(ID2D1RenderTarget, ID2D1Bitmap)>,
    needs_upload: bool,
}
impl Player {
    pub fn open(owner: usize, request: Request, volume: f64) -> Result<Self> {
        let shared = Arc::new(Shared {
            owner,
            alive: AtomicBool::new(true),
            edge: AtomicU32::new(1280),
            slot: Default::default(),
        });
        let (tx, rx) = mpsc::channel();
        let pipe = shared.clone();
        std::thread::Builder::new()
            .name("mori-video".into())
            .spawn(move || {
                if let Err(e) = play(&pipe, request, volume, rx) {
                    if pipe.alive.load(Ordering::Acquire) {
                        pipe.publish(
                            Status {
                                error: Some(e),
                                ..Default::default()
                            },
                            None,
                        );
                    }
                }
            })
            .map_err(|_| ERROR)?;
        Ok(Self {
            shared,
            tx,
            status: Status {
                playing: true,
                waiting: true,
                ..Default::default()
            },
            frame: None,
            prepared: None,
            needs_upload: false,
        })
    }
    pub fn command(&mut self, command: Control) {
        match command {
            Control::Play(on) => {
                self.status.playing = on;
                if on {
                    self.status.ended = false;
                }
            }
            Control::Seek(t) => self.status.position = t.clamp(0., self.status.duration),
            Control::Volume(_) => {}
        }
        if self.tx.send(command).is_err() {
            self.status.error = Some(ERROR);
        }
    }
    #[cfg(test)]
    pub(super) fn has_frame(&self) -> bool {
        self.frame.is_some() && self.status.duration > 0.
    }
    pub fn receive(&mut self) {
        if let Ok(mut state) = self.shared.slot.lock() {
            if !state.posted
                && state.frame.is_none()
                && state.status.error.is_none()
                && self.shared.owner != 0
            {
                return;
            }
            state.posted = false;
            self.status = state.status;
            if let Some(frame) = state.frame.take() {
                state.reusable = self.frame.replace(frame).map(|v| v.2);
                self.needs_upload = true;
            }
        }
    }
    pub fn draw(&mut self, c: &Canvas, area: R) -> bool {
        self.shared.edge.store(
            ((area.w.max(area.h) * 1.25 / 128.).ceil() as u32 * 128).clamp(480, 1920),
            Ordering::Relaxed,
        );
        let Some(f) = self.frame.as_ref() else {
            return false;
        };
        if self.prepared.as_ref().is_some_and(|(target, bitmap)| {
            let dims = unsafe { bitmap.GetPixelSize() };
            *target != c.target || dims.width != f.0 || dims.height != f.1
        }) {
            self.prepared = None;
        }
        if self.needs_upload {
            if let Some((_, bitmap)) = &self.prepared {
                if unsafe { bitmap.CopyFromMemory(None, f.2.as_ptr().cast(), f.0 * 4) }.is_err() {
                    self.prepared = None;
                }
            }
            self.needs_upload = false;
        }
        if self.prepared.is_none() {
            self.prepared = c.bitmap(f.0, f.1, &f.2).map(|b| (c.target.clone(), b));
        }
        if let Some((_, bmp)) = &self.prepared {
            c.fitted(bmp, area);
            true
        } else {
            false
        }
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        self.shared.alive.store(false, Ordering::Release);
        let _ = self.tx.send(Control::Play(false));
    }
}
fn failed(e: windows::core::Error) -> &'static str {
    #[cfg(test)]
    eprintln!("media init or playback failed: {:?}", e.code());
    let _ = e;
    ERROR
}
fn play(pipe: &Shared, request: Request, volume: f64, rx: mpsc::Receiver<Control>) -> Result<()> {
    let remote = match &request.origin {
        super::Origin::Phone {
            stream: Some(stream),
            ..
        } if stream.live() => Some(stream.clone()),
        super::Origin::Phone { .. } => return Err(CHANGED),
        _ => None,
    };
    let file = if remote.is_none() {
        Some(request.open_media()?)
    } else {
        None
    };
    if !pipe.alive.load(Ordering::Acquire) {
        return Ok(());
    }
    if let Some(hash) = request.hash.as_deref().filter(|s| !s.is_empty()) {
        use std::io::Read;
        let mut reader = file.as_ref().ok_or(CHANGED)?;
        let mut h = ring::digest::Context::new(&ring::digest::SHA256);
        let mut bytes = vec![0; 256 * 1024];
        loop {
            if !pipe.alive.load(Ordering::Acquire) {
                return Ok(());
            }
            let len = reader.read(&mut bytes).map_err(|_| CHANGED)?;
            if len == 0 {
                break;
            }
            h.update(&bytes[..len]);
        }
        let digest = h.finish();
        let actual = digest
            .as_ref()
            .iter()
            .map(|n| format!("{n:02x}"))
            .collect::<String>();
        if !actual.eq_ignore_ascii_case(hash) {
            return Err(CHANGED);
        }
    }
    let _platform = engine::Platform::start().map_err(failed)?;
    let mut engine = if let Some(data) = remote {
        let source = phone::open(data).map_err(failed)?;
        engine::Engine::from_stream(source, std::path::Path::new(&request.name), volume)
    } else {
        engine::Engine::open(&request.path, volume)
    }
    .map_err(failed)?;
    if !pipe.alive.load(Ordering::Acquire) {
        return Ok(());
    }
    engine.command(Control::Play(true)).map_err(failed)?;
    let begin = Instant::now();
    let mut last = begin;
    let mut buf = Vec::new();
    let mut first = true;
    let mut requested = true;
    let mut changed = true;
    let mut seeking = None;
    while pipe.alive.load(Ordering::Acquire) {
        let mut status = engine.status().map_err(failed)?;
        let frame = engine
            .frame(&mut buf, pipe.edge.load(Ordering::Relaxed))
            .map_err(failed)?;
        if frame.is_some() {
            first = false;
            seeking = None;
        }
        if first && begin.elapsed() > Duration::from_secs(20) {
            return Err(ERROR);
        }
        if seeking.is_some_and(|t: Instant| t.elapsed() > Duration::from_millis(1600)) {
            seeking = None;
        }
        status.waiting |= first;
        let idle = !first && (!requested || status.ended) && seeking.is_none() && !status.waiting;
        if frame.is_some() || changed || idle || last.elapsed() >= Duration::from_millis(150) {
            let has_frame = frame.is_some();
            let retired = pipe.publish(status, frame);
            if has_frame {
                buf = retired;
            }
            changed = false;
            last = Instant::now();
        }
        let control = if idle {
            match rx.recv() {
                Ok(v) => v,
                Err(_) => break,
            }
        } else {
            match rx.recv_timeout(Duration::from_millis(if status.waiting { 20 } else { 12 })) {
                Ok(v) => v,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => break,
            }
        };
        // A thumb drag can enqueue several targets within a frame. Use
        // the newest target and keep play/pause in the user's order.
        let mut seek = None;
        let mut level = None;
        for control in std::iter::once(control).chain(rx.try_iter()) {
            match control {
                Control::Seek(_) => seek = Some(control),
                Control::Volume(_) => level = Some(control),
                Control::Play(play) => {
                    requested = play;
                    engine.command(control).map_err(failed)?;
                }
            }
        }
        if !pipe.alive.load(Ordering::Acquire) {
            break;
        }
        if let Some(v) = seek {
            engine.command(v).map_err(failed)?;
            seeking = Some(Instant::now());
        }
        if let Some(v) = level {
            engine.command(v).map_err(failed)?;
        }
        changed = true;
    }
    Ok(())
}
#[cfg(test)]
#[test]
#[ignore = "requires Mori's synthetic silent MP4 and a Windows Media Foundation desktop"]
fn synthetic_silent_video_opens_and_returns_a_frame() {
    use super::Origin;
    let path = std::path::PathBuf::from(std::env::var_os("MORI_SILENT_FIXTURE").unwrap());
    let request = Request {
        name: "演示.mp4".into(),
        len: std::fs::metadata(&path).unwrap().len(),
        path,
        origin: Origin::Transfer(1),
        hash: None,
    };
    let mut player = Player::open(0, request, 0.).unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    while Instant::now() < until {
        player.receive();
        assert_eq!(player.status.error, None);
        if player.frame.is_some() && player.status.duration > 0. {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let frame = player.frame.as_ref().expect("no frame arrived");
    assert_eq!((frame.0, frame.1), (320, 180));
    assert!(frame.2.chunks_exact(4).any(|p| p[0] != p[2] && p[3] > 0));
    player.command(Control::Play(false));
    player.command(Control::Seek(player.status.duration / 2.));
    player.command(Control::Volume(0.));
    while Instant::now() < until {
        std::thread::sleep(Duration::from_millis(8));
        player.receive();
        assert_eq!(player.status.error, None);
        if !player.status.playing
            && (player.status.duration * 0.5 - player.status.position).abs() < 0.09
        {
            return;
        }
    }
    panic!("paused seek did not settle: {:?}", player.status)
}
