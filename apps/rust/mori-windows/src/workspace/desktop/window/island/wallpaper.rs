use mori_island::panel::{Background, BackgroundSetting, Image};
use std::{
    path::Path,
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
};
use windows_sys::Win32::System::Power::GetSystemPowerStatus;

#[test]
fn animated_wallpaper_sleeps_between_frames_and_resumes_the_same_hold() {
    let dir = std::env::temp_dir().join(format!(
        "mori-wall-clock-{}",
        crate::todo::draft::id().unwrap()
    ));
    let frames = [
        1, 0, 0, 0, 1, 0, 0, 0, 80, 0, 0, 0, 255, 0, 0, 255, 190, 0, 0, 0, 0, 0, 255, 255,
    ];
    assert!(BackgroundSetting::save(&dir, 3, &frames));
    let mut p = Wallpaper::default();
    p.configure(BackgroundSetting::read(&dir));
    p.source = Some(Background::load(&dir).unwrap());
    assert!(p.tick(&dir, 10_000, true, true));
    assert_eq!(p.frame_wait(10_000), Some(80));
    let old = p.frame(120, 60).unwrap().pixels.to_vec();
    p.adjust(85);
    assert!(p.tick(&dir, 10_030, true, true));
    assert_ne!(p.frame(120, 60).unwrap().pixels, old);
    assert_eq!(p.frame_wait(10_030), Some(50));
    p.adjust(50);
    assert!(p.tick(&dir, 10_040, true, true));
    assert_eq!(p.frame(120, 60).unwrap().pixels, old);
    assert!(!p.tick(&dir, 10_079, true, true));
    assert_eq!(p.frame_wait(10_079), Some(1));
    assert!(p.tick(&dir, 10_080, true, true));
    assert_ne!(p.frame(120, 60).unwrap().pixels, old);
    assert_eq!(p.frame_wait(10_080), Some(190));
    assert!(!p.tick(&dir, 10_100, true, true));
    p.tick(&dir, 10_100, true, false);
    assert_eq!(p.frame_wait(10_100), None);
    assert!(!p.tick(&dir, 30_500, true, true));
    assert_eq!(p.frame_wait(30_500), Some(170));
    p.tick(&dir, 30_660, false, false);
    assert!(!p.playing() && p.pixels.is_empty());
    p.tick(&dir, 36_200, false, false);
    assert!(p.source.is_none());
    std::fs::remove_dir_all(dir).unwrap();
}
#[derive(Default)]
pub(super) struct Wallpaper {
    style: BackgroundSetting,
    brightness: Option<u8>,
    pending: Option<Receiver<Option<Background>>>,
    source: Option<Background>,
    failed: bool,
    clock: u64,
    last: Option<u64>,
    last_open: u64,
    check_power: u64,
    saver: bool,
    pixels: Vec<u8>,
    size: (i32, i32),
    rendered: (u32, u32),
    changed: bool,
}
impl Wallpaper {
    pub fn configure(&mut self, style: BackgroundSetting) {
        if style != self.style {
            *self = Self {
                style,
                changed: true,
                ..Self::default()
            }
        }
    }
    pub fn adjust(&mut self, level: u8) {
        if self.style.kind == 3 && self.brightness != Some(level) {
            self.brightness = Some(level);
            self.changed = true;
            self.size = (0, 0);
        }
    }
    #[cfg(test)]
    pub fn loaded(&self) -> bool {
        self.source.is_some() && !self.pixels.is_empty()
    }
    pub fn playing(&self) -> bool {
        self.last.is_some()
    }
    pub fn frame_wait(&self, now: u64) -> Option<u32> {
        self.source
            .as_ref()?
            .frame_wait(now.saturating_sub(self.last?))
    }
    // The large panorama and decoded GIF stay off the idle path. Switching
    // styles drops the old receiver, including any late file read.
    pub fn tick(&mut self, base: &Path, now: u64, open: bool, play: bool) -> bool {
        if !open {
            self.last = None;
            if self.last_open != 0 {
                if !self.pixels.is_empty() {
                    self.pixels = Vec::new();
                    self.size = (0, 0);
                }
                if now.saturating_sub(self.last_open) > 5000 {
                    self.source = None;
                    self.pending = None;
                    self.failed = false;
                    self.last_open = 0;
                }
            }
            return false;
        }
        if self.style.kind == 0 {
            return std::mem::take(&mut self.changed);
        }
        self.last_open = now;
        if self.source.is_none() && !self.failed && self.pending.is_none() {
            let (tx, rx) = mpsc::channel();
            let root = base.to_owned();
            self.pending = Some(rx);
            let _ = thread::Builder::new()
                .name("mori-panel-art".into())
                .spawn(move || {
                    let _ = tx.send(Background::load(&root));
                });
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => return std::mem::take(&mut self.changed),
                result => {
                    self.pending = None;
                    self.source = result.ok().flatten();
                    self.failed = self.source.is_none();
                    self.changed = true;
                }
            }
        }
        let mut dirty = std::mem::take(&mut self.changed);
        if !cfg!(test) && play && now >= self.check_power {
            self.check_power = now + 3000;
            unsafe {
                let mut status = std::mem::zeroed();
                self.saver = GetSystemPowerStatus(&mut status) != 0 && status.SystemStatusFlag != 0;
            }
        }
        if let Some(source) = self.source.as_ref().filter(|_| play && !self.saver) {
            let origin = *self.last.get_or_insert(now.saturating_sub(self.clock));
            dirty |= source.advance(&mut self.clock, now.saturating_sub(origin));
        } else {
            self.last = None
        }
        if dirty {
            self.size = (0, 0);
        }
        dirty
    }
    pub fn frame(&mut self, w: i32, h: i32) -> Option<Image<'_>> {
        let source = self.source.as_mut()?;
        if self.size == (w, h) {
            return Some(Image {
                pixels: &self.pixels,
                width: self.rendered.0,
                height: self.rendered.1,
            });
        }
        source.set_brightness(self.brightness.unwrap_or(50));
        let frame = source.sample(w, h, self.clock, &mut self.pixels)?;
        self.size = (w, h);
        self.rendered = (frame.width, frame.height);
        Some(frame)
    }
}
