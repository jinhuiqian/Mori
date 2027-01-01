//! One short-lived thumbnail read at a time. A player may update the
//! title, the timeline and the image in three separate SMTC events.
use super::{
    artwork, mpsc, Arc, Artwork, AtomicBool, Command, Commands, Duration,
    GlobalSystemMediaTransportControlsSessionMediaProperties as Properties, Instant, Ordering,
    RoInitialize, RoUninitialize, Track, RO_INIT_MULTITHREADED,
};
use std::hash::{DefaultHasher, Hash, Hasher};

fn fingerprint(value: impl Hash) -> u64 {
    let mut state = DefaultHasher::new();
    value.hash(&mut state);
    state.finish()
}

struct Image {
    pixels: Arc<Artwork>,
    hash: u64,
    album: Option<u64>,
}
struct Flight {
    live: Arc<AtomicBool>,
    result: mpsc::Receiver<Option<Image>>,
}
impl Drop for Flight {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
    }
}

impl Flight {
    fn start(props: Properties, sender: Commands) -> Option<Self> {
        let live = Arc::new(AtomicBool::new(true));
        let running = live.clone();
        let (tx, result) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("mori-thumbnail".into())
            .spawn(move || {
                let image = if unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok() {
                    let image = artwork(&props, &running).map(|pixels| {
                        let album = props
                            .AlbumTitle()
                            .ok()
                            .filter(|v| !v.is_empty())
                            .map(|v| fingerprint(v.as_wide()));
                        Image {
                            hash: fingerprint(&pixels.bytes),
                            pixels,
                            album,
                        }
                    });
                    drop(props);
                    unsafe { RoUninitialize() };
                    image
                } else {
                    None
                };
                if running.load(Ordering::Acquire) && tx.send(image).is_ok() {
                    let _ = sender.try_send(Command::CoverReady);
                }
            })
            .ok()?;
        Some(Self { live, result })
    }
}

#[derive(Default)]
pub(super) struct Covers {
    id: u64,
    song: u64,
    current: Option<Image>,
    // Retain only the old fingerprint, never its backing pixels.
    previous: Option<(u64, u64, Option<u64>)>,
    pending: Option<Flight>,
    next: Option<Instant>,
    retries: usize,
}
impl Covers {
    pub(super) fn deadline(&self) -> Option<Instant> {
        self.next.filter(|_| self.pending.is_none())
    }
    pub(super) fn due(&self, now: Instant) -> bool {
        self.deadline().is_some_and(|t| now >= t)
    }
    pub(super) fn changed(&mut self, now: Instant) {
        // If another notification races a read, request fresh properties
        // after it finishes. Don't reuse the old thumbnail reference.
        self.next = Some(now);
        self.retries = 0;
    }
    fn select(&mut self, track: &Track, now: Instant) {
        if self.id == track.id {
            return;
        }
        if let Some(old) = self.current.take() {
            self.previous = Some((self.song, old.hash, old.album));
        }
        // Dropping the receiver also invalidates already queued replies.
        self.pending = None;
        self.id = track.id;
        self.song = fingerprint((&track.player, &track.title, &track.artist, track.netease_id));
        self.changed(now);
    }
    fn loaded(&mut self, image: Option<Image>, now: Instant) {
        if let Some(img) = image {
            let old = self.previous.is_some_and(|(song, hash, album)| {
                hash == img.hash && song != self.song && (album.is_none() || album != img.album)
            });
            if !old {
                if self.current.as_ref().is_none_or(|c| c.hash != img.hash) {
                    self.current = Some(img);
                }
                self.retries = 0;
                return;
            }
        }
        if self.next.is_none() {
            // Retry only missing or stale artwork. A later metadata event
            // still wakes the reader after the short settling window.
            if let Some(&delay) = [160, 380, 850, 1800, 3600].get(self.retries) {
                self.retries += 1;
                self.next = Some(now + Duration::from_millis(delay));
            }
        }
    }
    pub(super) fn completed(&mut self) -> Option<(u64, Arc<Artwork>)> {
        let reply = self.pending.as_ref()?.result.try_recv();
        if matches!(reply, Err(mpsc::TryRecvError::Empty)) {
            return None;
        }
        self.pending = None;
        let previous = self.current.as_ref().map(|image| image.hash);
        self.loaded(reply.ok().flatten(), Instant::now());
        let image = self.current.as_ref()?;
        (previous != Some(image.hash)).then(|| (self.id, image.pixels.clone()))
    }

    pub(super) fn update(
        &mut self,
        track: &Track,
        props: Option<Properties>,
        sender: &Commands,
    ) -> Option<Arc<Artwork>> {
        let now = Instant::now();
        self.select(track, now);
        if track.id == 0 {
            self.next = None;
            return None;
        }
        // Also consume a completed result on the normal poll if the command
        // queue was full at the moment the image became available.
        let _ = self.completed();
        if self.due(now) {
            if let Some(props) = props {
                self.next = None;
                self.pending = Flight::start(props, sender.clone());
                if self.pending.is_none() {
                    self.loaded(None, now);
                }
            } else {
                // A new local recording ID can arrive between metadata samples.
                self.next = Some(now + Duration::from_millis(100));
            }
        }
        self.current.as_ref().map(|v| v.pixels.clone())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn track(id: u64, title: &str) -> Track {
        Track {
            id,
            player: "cloudmusic.exe".into(),
            title: title.into(),
            artist: "演示歌手".into(),
            ..Default::default()
        }
    }
    fn photo(hash: u64, album: Option<u64>) -> Image {
        Image {
            hash,
            album,
            pixels: Arc::new(Artwork {
                w: 1,
                h: 1,
                bytes: vec![hash as u8, 12, 13, 255],
            }),
        }
    }

    #[test]
    fn next_track_discards_late_cover_and_retries_stale_or_missing_images() {
        let mut covers = Covers::default();
        let now = Instant::now();
        let (sender, _rx) = Commands::new();
        covers.select(&track(1, "A"), now);
        covers.next = None;
        covers.loaded(Some(photo(10, None)), now);
        let live = Arc::new(AtomicBool::new(true));
        let (tx, result) = mpsc::sync_channel(1);
        tx.send(Some(photo(12, None))).unwrap();
        covers.pending = Some(Flight {
            live: live.clone(),
            result,
        });
        let b = track(2, "B");
        assert!(covers.update(&b, None, &sender).is_none());
        assert!(!live.load(Ordering::Acquire));
        covers.next = None;
        covers.loaded(Some(photo(10, None)), now);
        assert!(covers.current.is_none() && !covers.due(now));
        assert!(covers.due(now + Duration::from_millis(160)));
        covers.next = None;
        covers.loaded(None, now);
        assert!(covers.current.is_none() && covers.deadline().is_some());
        covers.next = None;
        covers.loaded(Some(photo(20, None)), now);
        let accepted = covers.update(&b, None, &sender).unwrap();
        assert_eq!(accepted.bytes[0], 20);
        assert!(covers.deadline().is_none());
        covers.loaded(Some(photo(10, None)), now);
        assert!(Arc::ptr_eq(
            &accepted,
            &covers.current.as_ref().unwrap().pixels
        ));
        covers.loaded(Some(photo(20, None)), now);
        assert!(Arc::ptr_eq(
            &accepted,
            &covers.current.as_ref().unwrap().pixels
        ));
    }

    #[test]
    fn artwork_reuses_a_confirmed_album_and_quiets_after_retries() {
        let mut covers = Covers::default();
        let now = Instant::now();
        for id in 1..=2 {
            covers.select(&track(id, &id.to_string()), now);
            covers.next = None;
            covers.loaded(Some(photo(10, Some(98))), now);
            assert!(covers.current.is_some());
        }
        covers.select(&track(3, "C"), now);
        for _ in 0..7 {
            covers.next = None;
            covers.loaded(Some(photo(10, Some(99))), now);
        }
        assert!(covers.current.is_none() && covers.deadline().is_none());
        covers.changed(now);
        assert!(covers.due(now));
    }

    #[test]
    fn artwork_accepts_qq_sized_inputs_and_only_retains_thumbnail_pixels() {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED).unwrap() };
        for (size, expected) in [(108u32, 108u32), (300, 160), (1024, 160)] {
            let mut bytes = Vec::new();
            {
                let mut enc = png::Encoder::new(&mut bytes, size, size);
                enc.set_color(png::ColorType::Rgb);
                enc.write_header()
                    .unwrap()
                    .write_image_data(&vec![32; (size * size * 3) as usize])
                    .unwrap();
            }
            let image = super::super::decode_artwork(&bytes).unwrap();
            assert_eq!((image.w, image.h), (expected, expected));
            assert_eq!(image.bytes.len(), (expected * expected * 4) as usize);
        }
        assert!(super::super::decode_artwork(b"invalid").is_none());
        unsafe { RoUninitialize() };
    }
}
