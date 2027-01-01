//! Decode only visible images. A queue belongs to
//! one view of one profile. Navigating away drops it, including bitmaps.
use super::*;
use crate::todo::picture::Pixels;
use std::collections::{HashMap, HashSet, VecDeque};

use windows::Win32::Graphics::Direct2D::{ID2D1Bitmap, ID2D1RenderTarget};
struct Batch<J> {
    requested: HashSet<u128>,
    visible: HashMap<u128, std::result::Result<Option<Arc<Pixels>>, ()>>,
    queue: VecDeque<(u128, J)>,
    active: Option<u128>,
    running: bool,
}
pub(in super::super) struct Cache<J> {
    state: Arc<Mutex<Batch<J>>>,
    target: Option<ID2D1RenderTarget>,
    prepared: HashMap<u128, ID2D1Bitmap>,
}
impl<J> Default for Cache<J> {
    fn default() -> Self {
        let state = Batch {
            requested: Default::default(),
            visible: Default::default(),
            queue: Default::default(),
            active: None,
            running: false,
        };
        Self {
            state: Arc::new(Mutex::new(state)),
            target: None,
            prepared: Default::default(),
        }
    }
}
impl Cache<Job> {
    pub(super) fn update(&mut self, hub: &Arc<Hub>, wanted: &[(u128, &Job)]) {
        let current = hub.clone();
        let owner = hub.clone();
        self.visible(
            wanted,
            move |j| {
                if current.retired.load(Ordering::Acquire) {
                    None
                } else {
                    read(&current, j)
                }
            },
            move || owner.redraw(),
        )
    }
}
impl<J: Clone + Send + 'static> Cache<J> {
    pub(in super::super) fn image(&self, id: u128) -> Option<Arc<Pixels>> {
        self.state
            .lock()
            .ok()?
            .visible
            .get(&id)?
            .as_ref()
            .ok()?
            .clone()
    }
    pub(in super::super) fn draw(&mut self, id: u128, c: &Canvas, area: R) -> Option<bool> {
        self.draw_rounded(id, c, area, 0., false)
    }
    pub(in super::super) fn draw_rounded(
        &mut self,
        id: u128,
        c: &Canvas,
        area: R,
        radius: f32,
        cover: bool,
    ) -> Option<bool> {
        if self.target.as_ref() != Some(&c.target) {
            self.prepared.clear();
            self.target = Some(c.target.clone());
        }
        if !self.prepared.contains_key(&id) {
            // No receipt yet is a normal loading frame, not a broken file.
            let pixels = self
                .state
                .lock()
                .ok()?
                .visible
                .get(&id)?
                .as_ref()
                .ok()
                .cloned()
                .flatten();
            let Some(p) = pixels else {
                return Some(false);
            };
            let bitmap = c.bitmap(p.0, p.1, &p.2)?;
            self.prepared.insert(id, bitmap);
        }
        let image = self.prepared.get(&id)?;
        if radius > 0. {
            c.rounded_image(image, area, radius, cover)
        } else {
            c.fitted(image, area);
        }
        Some(true)
    }
    pub(in super::super) fn visible(
        &mut self,
        wanted: &[(u128, &J)],
        decode: impl Fn(&J) -> Option<Pixels> + Send + 'static,
        redraw: impl Fn() + Send + 'static,
    ) {
        self.visible_checked(wanted, move |job| Ok(decode(job)), redraw)
    }
    pub(in super::super) fn missing(&self, id: u128) -> bool {
        self.state
            .lock()
            .is_ok_and(|s| matches!(s.visible.get(&id), Some(Err(()))))
    }
    // Retain only availability flags for a multi-selection that can
    // outlive a viewport. Never keep the off-screen bitmaps themselves.
    pub(in super::super) fn update_missing(&self, known: &mut HashSet<u128>) {
        if let Ok(cache) = self.state.lock() {
            for (&id, status) in &cache.visible {
                if status.is_err() {
                    known.insert(id);
                } else {
                    known.remove(&id);
                }
            }
        }
    }
    /// Distinguish an unavailable file from a valid file without a thumbnail.
    /// This status has exactly the same lifetime as the visible image.
    pub(in super::super) fn visible_checked(
        &mut self,
        wanted: &[(u128, &J)],
        decode: impl Fn(&J) -> std::result::Result<Option<Pixels>, ()> + Send + 'static,
        redraw: impl Fn() + Send + 'static,
    ) {
        self.schedule(wanted, &[], move |j, _| decode(j), redraw)
    }
    // Only history may keep decoded neighbours. No prefetch, file handles,
    // jobs or graphics resources for an offscreen item.
    pub(in super::super) fn history(
        &mut self,
        wanted: &[(u128, &J)],
        near: &[u128],
        decode: impl Fn(&J, &dyn Fn() -> bool) -> Option<Pixels> + Send + 'static,
        redraw: impl Fn() + Send + 'static,
    ) {
        self.schedule(wanted, near, move |j, live| Ok(decode(j, live)), redraw)
    }
    fn schedule(
        &mut self,
        wanted: &[(u128, &J)],
        near: &[u128],
        decode: impl Fn(&J, &dyn Fn() -> bool) -> std::result::Result<Option<Pixels>, ()>
            + Send
            + 'static,
        redraw: impl Fn() + Send + 'static,
    ) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        state.requested.clear();
        state.requested.extend(wanted.iter().take(48).map(|v| v.0));
        let Batch {
            requested,
            visible,
            queue,
            active,
            ..
        } = &mut *state;
        self.prepared.retain(|id, _| requested.contains(id));
        if self.prepared.is_empty() {
            self.target = None;
        }
        let mut bytes = 1024 * 1024;
        let mut warm = [0; 3];
        let mut count = 0;
        for key in near {
            if count == warm.len() {
                break;
            }
            if let Some(Ok(Some(p))) = visible.get(key) {
                if p.2.len() <= bytes {
                    bytes -= p.2.len();
                    warm[count] = *key;
                    count += 1;
                }
            }
        }
        visible.retain(|id, _| requested.contains(id) || warm[..count].contains(id));
        queue.retain(|(id, _)| requested.contains(id));
        for &(id, job) in wanted.iter().take(48) {
            if !visible.contains_key(&id)
                && *active != Some(id)
                && !queue.iter().any(|(key, _)| *key == id)
            {
                queue.push_back((id, job.clone()));
            }
        }
        if state.running || state.queue.is_empty() {
            return;
        }
        state.running = true;
        let weak = Arc::downgrade(&self.state);
        if std::thread::Builder::new()
            .name("mori-file-preview".into())
            .spawn(move || {
                use windows_sys::Win32::System::Com::{
                    CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED,
                };
                let com =
                    unsafe { CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32) >= 0 };
                while let Some(active) = weak.upgrade() {
                    let (id, j) = {
                        let Ok(mut batch) = active.lock() else { break };
                        let Some(job) = batch.queue.pop_front() else {
                            batch.running = false;
                            break;
                        };
                        batch.active = Some(job.0);
                        job
                    };
                    drop(active);
                    let cancelled = std::cell::Cell::new(false);
                    let live = || {
                        let current = weak
                            .upgrade()
                            .is_some_and(|s| s.lock().is_ok_and(|b| b.requested.contains(&id)));
                        cancelled.set(!current);
                        current
                    };
                    let img = decode(&j, &live).map(|p| p.map(Arc::new));
                    let Some(active) = weak.upgrade() else { break };
                    {
                        let Ok(mut batch) = active.lock() else { break };
                        batch.active = None;
                        if !batch.requested.contains(&id) {
                            continue;
                        }
                        if cancelled.get() {
                            // A scroll reversal between cancellation and this
                            // lock is not a failed thumbnail. Resume once.
                            batch.queue.push_front((id, j));
                            continue;
                        }
                        batch.visible.insert(id, img);
                    }
                    drop(active);
                    redraw();
                }
                if com {
                    unsafe { CoUninitialize() }
                }
            })
            .is_err()
        {
            state.running = false;
        }
    }
}
fn read(hub: &Hub, j: &Job) -> Option<Pixels> {
    if !j.available() {
        return None;
    }
    j.verify_folder().ok()?;
    let path = hub.path(j);
    if !documents::regular(&path) {
        return None;
    }
    // WIC decoding is bounded. Use the existing local Shell thumbnail
    // path for video and PDF so the UI thread never reads full files.
    if documents::video(&j.name)
        || j.name
            .rsplit_once('.')
            .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("pdf"))
    {
        return quick::icons::video_thumbnail(&path);
    }
    if j.size > 32 << 20 {
        return None;
    }
    let data = store::bounded(&path, 32 << 20).ok()?;
    link::gallery::decode_fit(&data, 16384, 64_000_000, 256)
}

#[test]
fn history_grid_reuses_only_adjacent_loaded_pixels_and_cancels_displaced_rows() {
    let mut cache = Cache::<()>::default();
    {
        let mut batch = cache.state.lock().unwrap();
        for id in 1..=5 {
            batch.visible.insert(
                id,
                Ok(Some(Arc::new(Pixels(400, 250, vec![0; 400 * 250 * 4])))),
            );
        }
    }
    cache.history(
        &[(3, &())],
        &[1, 2, 4, 5],
        |_, _| panic!("no prefetch"),
        || {},
    );
    assert!(cache.image(3).is_some() && cache.image(1).is_some());
    assert!(cache.image(4).is_none());
    cache.history(&[(1, &())], &[], |_, _| panic!("must reuse"), || {});
    let batch = cache.state.lock().unwrap();
    assert_eq!(batch.visible.len(), 1);
    assert!(!batch.running && batch.queue.is_empty());

    let mut data = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut data, 640, 80);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&[10, 50, 130, 255].repeat(640 * 80))
            .unwrap();
    }
    use crate::todo::picture::history_thumbnail;
    let checks = std::cell::Cell::new(0);
    assert!(history_thumbnail(&data, &|| {
        checks.set(checks.get() + 1);
        checks.get() <= 1
    })
    .is_none());
    assert_eq!(checks.get(), 2);
    let p = history_thumbnail(&data, &|| true).unwrap();
    assert_eq!((p.0, p.1), (400, 50));
    assert_eq!(&p.2[..4], &[130, 50, 10, 255]);
}
