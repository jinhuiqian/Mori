//! Each task can show several image attachments. The profile worker decodes
//! full images only on demand. Task thumbnails share a bounded pixel budget.
mod viewer;
use super::{
    r,
    store::{self, Command, Worker},
    ui::{Action, Ui},
    R,
};
use crate::todo::{
    draft,
    picture::{decode_bounded, Pixels},
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
};
pub(super) use viewer::{Viewer, Viewport};
pub(super) const MAX: usize = 32 * 1024 * 1024;
const ERROR: &str = "图片不可用或尺寸过大。";
const MAX_ATTACHMENT: usize = 64 << 20;
pub(super) fn previewable(file: &super::planner::Attachment) -> bool {
    file.size > 0
        && file.size <= MAX_ATTACHMENT as u64
        && file.name.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "bmp" | "webp" | "gif" | "avif" | "heif" | "heic"
            )
        })
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Photo {
    pub id: String,
    pub sha: String,
    pub size: usize,
}
impl From<&super::planner::Attachment> for Photo {
    fn from(file: &super::planner::Attachment) -> Self {
        Self {
            id: file.id.clone(),
            sha: file.sha.clone(),
            size: file.size as usize,
        }
    }
}
impl Photo {
    pub fn matches(&self, file: &super::planner::Attachment) -> bool {
        self.id == file.id
            && self.size as u64 == file.size
            && self.sha.eq_ignore_ascii_case(&file.sha)
    }
    pub fn path(&self, root: &Path) -> PathBuf {
        root.join("todo/files").join(format!("{}.blob", self.id))
    }
    fn bytes(&self, root: &Path) -> Result<Vec<u8>, &'static str> {
        let bytes = store::bounded(&self.path(root), MAX_ATTACHMENT).map_err(|_| ERROR)?;
        if bytes.len() != self.size || !store::digest(&bytes)?.eq_ignore_ascii_case(&self.sha) {
            return Err(ERROR);
        }
        Ok(bytes)
    }
    pub fn panel(&self, root: &Path, full: bool) -> Result<Pixels, &'static str> {
        let bytes = self.bytes(root)?;
        let _com = super::link::gallery::Apartment::new();
        let (edge, budget) = if full {
            (8192, 3_000_000)
        } else {
            (192, 192 * 192)
        };
        super::link::gallery::decode_preview(&bytes, 32768, 64_000_000, edge, budget)
            .or_else(|| decode_bounded(&bytes, edge, budget))
            .ok_or(ERROR)
    }
    pub fn load(&self, root: &Path, full: bool) -> Result<Pixels, &'static str> {
        let bytes = self.bytes(root)?;
        // Decode only the dimensions the surface needs. A document can be long
        // without requiring a full-resolution allocation in the list.
        let _com = super::link::gallery::Apartment::new();
        let (edge, budget) = if full {
            (8192, 12_000_000)
        } else {
            (320, 64_000)
        };
        if let Some(p) =
            super::link::gallery::decode_preview(&bytes, 32768, 64_000_000, edge, budget)
        {
            return Ok(p);
        }
        decode(&bytes).map(|p| if full { p } else { thumbnail(p) })
    }
}
#[derive(Clone)]
pub(super) struct Paste {
    pub meta: Photo,
    pub png: Arc<Vec<u8>>,
    pub thumb: Arc<Pixels>,
}
pub(super) const DRAFT_ITEMS: usize = 8;
pub(super) const DRAFT_BYTES: usize = 64 << 20;
const SINGLE: usize = 16 << 20;
pub(super) const DRAFT_LIMIT: &str = "草稿最多 8 个附件，合计 64 MiB。";
const FILE_LIMIT: &str = "单个附件最多 16 MiB，文件名最多 240 个字符。";

/// A draft owns immutable bytes rather than a path to be reopened on save.
/// The UI and writer share these buffers only while a commit is outstanding.
#[derive(Clone)]
pub(super) struct Staged {
    pub meta: Photo,
    pub name: String,
    pub bytes: Arc<Vec<u8>>,
    pub thumb: Option<Arc<Pixels>>,
}
impl From<Paste> for Staged {
    fn from(p: Paste) -> Self {
        Self {
            meta: p.meta,
            name: "截图.png".into(),
            bytes: p.png,
            thumb: Some(p.thumb),
        }
    }
}
fn capture(paths: Vec<PathBuf>, mut used: usize) -> Result<Vec<Staged>, &'static str> {
    use super::{disk, documents};
    use std::io::Read;
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ};
    if paths.is_empty() || paths.len() > DRAFT_ITEMS {
        return Err(DRAFT_LIMIT);
    }
    let _com = super::link::gallery::Apartment::new();
    let mut result = Vec::with_capacity(paths.len());
    for path in paths {
        let name = path
            .file_name()
            .and_then(|v| v.to_str())
            .filter(|s| documents::leaf(s))
            .ok_or(FILE_LIMIT)?;
        let io = "附件不可用或正在被修改，请重新添加。";
        if !disk::scan::plain_path(&path) || !documents::regular(&path) {
            return Err(io);
        }
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&path)
            .map_err(|_| io)?;
        let info = file.metadata().map_err(|_| io)?;
        if !info.is_file() || info.file_type().is_symlink() {
            return Err(io);
        }
        if info.len() > SINGLE as u64 {
            return Err(FILE_LIMIT);
        }
        let size = info.len() as usize;
        used = used.saturating_add(size);
        if used > DRAFT_BYTES {
            return Err(DRAFT_LIMIT);
        }
        let mut bytes = vec![0; size];
        file.read_exact(&mut bytes).map_err(|_| io)?;
        drop(file);
        let meta = Photo {
            id: draft::id().ok_or(io)?,
            size,
            sha: store::digest(&bytes)?,
        };
        let thumb = if documents::photo(name) {
            super::link::gallery::decode_fit(&bytes, 32768, 64_000_000, 224).map(Arc::new)
        } else {
            None
        };
        result.push(Staged {
            meta,
            name: name.to_owned(),
            bytes: Arc::new(bytes),
            thumb,
        });
    }
    Ok(result)
}
pub(super) enum Raw {
    Png(Vec<u8>),
    Dib(Vec<u8>),
}
fn decode(data: &[u8]) -> Result<Pixels, &'static str> {
    if data.len() > MAX {
        return Err(ERROR);
    }
    decode_bounded(data, 8192, 12_000_000).ok_or(ERROR)
}
struct Dib<'a> {
    src: &'a [u8],
    w: u32,
    h: u32,
    bytes: usize,
    stride: usize,
    top_down: bool,
    alpha: bool,
}
pub(super) fn dib_supported(data: &[u8]) -> bool {
    dib_layout(data).is_some()
}
fn dib_layout(data: &[u8]) -> Option<Dib<'_>> {
    let dword = |at: usize| Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?));
    let header = dword(0)? as usize;
    if !matches!(header, 40 | 108 | 124) || data.len() < header || dword(32)? != 0 {
        return None;
    }
    let w = dword(4)?;
    let sign = dword(8)? as i32;
    let h = sign.unsigned_abs();
    if w == 0 || w > 8192 || h == 0 || h > 8192 || w * h > 12_000_000 {
        return None;
    }
    let bytes = match dword(12)? {
        0x180001 => 3,
        0x200001 => 4,
        _ => return None,
    };
    let compression = dword(16)?;
    let extra = match compression {
        0 => 0,
        3 | 6
            if bytes == 4
                && dword(40)? == 0xff0000
                && dword(44)? == 0xff00
                && dword(48)? == 255 =>
        {
            if header == 40 {
                if compression == 6 {
                    16
                } else {
                    12
                }
            } else {
                0
            }
        }
        _ => return None,
    };
    let stride = (w as usize * bytes + 3) & !3;
    let src = data.get(header + extra..)?.get(..stride * h as usize)?;
    let alpha = bytes == 4
        && (compression == 6 || compression == 3 && header >= 108)
        && dword(52)? == 0xff00_0000;
    if compression == 6 && !alpha {
        return None;
    }
    Some(Dib {
        src,
        w,
        h,
        bytes,
        stride,
        top_down: sign < 0,
        alpha,
    })
}
pub(super) fn dib(data: &[u8]) -> Option<Vec<u8>> {
    use std::io::Write;
    let Dib {
        src,
        w,
        h,
        bytes,
        stride,
        top_down,
        alpha,
    } = dib_layout(data)?;
    let mut png = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut png, w, h);
        enc.set_color(if alpha {
            png::ColorType::Rgba
        } else {
            png::ColorType::Rgb
        });
        enc.set_compression(png::Compression::Fast);
        let mut writer = enc.write_header().ok()?;
        let mut stream = writer.stream_writer_with_size(64 * 1024).ok()?;
        let mut line = Vec::with_capacity(w as usize * if alpha { 4 } else { 3 });
        for row in 0..h {
            let y = if top_down { row } else { h - row - 1 } as usize;
            line.clear();
            for p in src[y * stride..y * stride + w as usize * bytes].chunks_exact(bytes) {
                line.extend_from_slice(&[p[2], p[1], p[0]]);
                // BI_RGB's fourth byte is reserved. Only an explicit mask
                // authorizes interpreting this channel as transparency.
                if alpha {
                    line.push(p[3]);
                }
            }
            stream.write_all(&line).ok()?;
        }
        stream.finish().ok()?;
        writer.finish().ok()?;
    }
    Some(png)
}
pub(super) fn thumbnail(p: Pixels) -> Pixels {
    if p.0.max(p.1) <= 256 {
        return p;
    }
    task_tile(&p, 256)
}
pub(super) struct CopyImage {
    pub device: String,
    pub row: String,
    pub day: super::Day,
    pub photo: Photo,
    pub guard: super::clip::Write,
}
pub(super) struct Copied {
    pub png: Option<Vec<u8>>,
    pub bitmap: Option<Pixels>,
}
impl CopyImage {
    pub fn current(&self, app: &super::App) -> bool {
        !app.switching
            && app.route.page == super::Page::Todo
            && self.device == app.book.current
            && self.guard.latest()
            && app.items.iter().enumerate().any(|(i, row)| {
                row.id == self.row
                    && row.day == self.day
                    && app.picture_task(i).is_some_and(|f| self.photo.matches(f))
            })
    }
    fn read(&self, root: &Path) -> Result<Copied, &'static str> {
        let data = self.photo.bytes(root)?;
        if data.starts_with(b"\x89PNG\r\n\x1a\n") {
            let bitmap = super::clip::compatibility_pixels(&data);
            return Ok(Copied {
                png: Some(data),
                bitmap,
            });
        }
        let _com = super::link::gallery::Apartment::new();
        let bitmap = super::link::gallery::decode_file(&data, 16384)
            .map(super::clip::white_matte)
            .ok_or("图片过大或格式不支持，请另存原件。")?;
        Ok(Copied {
            png: None,
            bitmap: Some(bitmap),
        })
    }
}
pub(super) enum Job {
    Copy(Box<CopyImage>),
    Prepare(Raw),
    Files(Vec<PathBuf>, usize),
    Load(Photo, bool),
}
pub(super) enum Event {
    Copy(Box<CopyImage>, Result<Copied, &'static str>),
    Prepared(Result<Vec<Staged>, &'static str>),
    Loaded(Photo, bool, Result<Pixels, &'static str>),
}
pub(super) fn process(root: &Path, job: Job) -> Event {
    match job {
        Job::Copy(request) => {
            let data = request.read(root);
            Event::Copy(request, data)
        }
        Job::Files(paths, used) => Event::Prepared(capture(paths, used)),
        Job::Prepare(raw) => Event::Prepared((|| {
            let bytes = match raw {
                Raw::Png(p) => p,
                Raw::Dib(v) => dib(&v).ok_or(ERROR)?,
            };
            if bytes.len() > SINGLE {
                return Err(FILE_LIMIT);
            }
            let thumb = Arc::new(thumbnail(decode(&bytes)?));
            let meta = Photo {
                id: draft::id().ok_or(ERROR)?,
                size: bytes.len(),
                sha: store::digest(&bytes)?,
            };
            Ok(vec![Staged {
                meta,
                name: "粘贴图片.png".into(),
                bytes: Arc::new(bytes),
                thumb: Some(thumb),
            }])
        })()),
        Job::Load(meta, full) => {
            let result = meta.load(root, full);
            Event::Loaded(meta, full, result)
        }
    }
}
#[test]
fn task_thumbs_dense_view_and_delayed_results_share_a_bounded_cache() {
    let image = Pixels(172, 192, vec![255; 172 * 192 * 4]);
    let mut list = Photos::default();
    list.begin_frame();
    list.peak_visible = 456;
    for i in 0..456 {
        let p = Photo {
            id: format!("task-{i}"),
            sha: "aa".repeat(32),
            size: 700,
        };
        list.remember(p, Some(&image));
    }
    assert_eq!(list.cache.len(), 456);
    assert!(list.cache_bytes <= THUMB_BUDGET);
    let tile = list.cache["task-0"].pixels.as_ref().unwrap();
    assert!(tile.0 < tile.1 && tile.1 <= 59);
    assert_eq!(tile.2[3], 255);
    assert_eq!(tile.2[tile.0 as usize * 2 + 3], 255);
    let stale = Photo {
        id: "replacement".into(),
        sha: "ff".repeat(32),
        size: 700,
    };
    let wanted = Photo {
        sha: "ee".repeat(32),
        ..stale.clone()
    };
    list.pending.push(wanted.clone());
    list.receive(Event::Loaded(stale, false, Ok(image)))
        .unwrap();
    assert_eq!(list.pending, vec![wanted.clone()]);
    assert!(!list.cache.contains_key("replacement"));
    list.leave_page();
    assert!(list.cache.len() <= 8 && list.cache_bytes <= 1024 * 1024);
    list.receive(Event::Loaded(wanted, false, Ok(Pixels(1, 1, vec![255; 4]))))
        .unwrap();
    assert!(!list.cache.contains_key("replacement"));
    list.release_hidden_tiles();
    assert!(list.cache.is_empty() && list.cache_bytes == 0);
    list.reset_cache();
    assert_eq!(list.cache_bytes, 0);
}
const THUMB_BUDGET: usize = 6 * 1024 * 1024;
struct Tile {
    sha: String,
    length: usize,
    pixels: Option<Arc<Pixels>>,
    texture: Option<(
        windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
        windows::Win32::Graphics::Direct2D::ID2D1Bitmap,
    )>,
    used: u64,
}
impl Tile {
    fn bytes(&self) -> usize {
        self.pixels.as_ref().map_or(0, |p| p.2.len())
    }
}
// Preserve the aspect ratio for reading, including while the original is
// loading. Average premultiplied pixels so narrow text strokes don't vanish.
fn task_tile(p: &Pixels, limit: usize) -> Pixels {
    area_thumbnail(p.0, p.1, &p.2, limit)
}
pub(super) fn area_thumbnail(width: u32, height: u32, bytes: &[u8], limit: usize) -> Pixels {
    let (w, h) = (width as usize, height as usize);
    let long = w.max(h);
    if long <= limit {
        return Pixels(width, height, bytes.to_vec());
    }
    let (tw, th) = ((w * limit / long).max(1), (h * limit / long).max(1));
    let mut out = Vec::with_capacity(tw * th * 4);
    for y in 0..th {
        let (top, end) = (y * h / th, (y + 1) * h / th);
        for x in 0..tw {
            let (start, right) = (x * w / tw, (x + 1) * w / tw);
            let n = ((end - top) * (right - start)) as u32;
            let mut sums = [n / 2; 4];
            for v in top..end {
                let line = &bytes[(v * w + start) * 4..(v * w + right) * 4];
                for px in line.chunks_exact(4) {
                    for k in 0..4 {
                        sums[k] += px[k] as u32;
                    }
                }
            }
            out.extend(sums.map(|nominator| (nominator / n) as u8));
        }
    }
    Pixels(tw as u32, th as u32, out)
}
#[derive(Default)]
pub(super) struct Photos {
    pub preparing: bool,
    pub viewer: Option<Viewer>,
    cache: HashMap<String, Tile>,
    cache_bytes: usize,
    frame: u64,
    visible: usize,
    peak_visible: usize,
    pending: Vec<Photo>,
}
impl super::App {
    pub fn picture_viewport(&mut self) -> Option<&mut Viewport> {
        if self.panel.is_some() {
            return None;
        }
        if let Some(viewer) = &mut self.photos.viewer {
            return Some(&mut viewer.view);
        }
        self.preview
            .as_mut()
            .filter(|inspector| inspector.media())
            .map(|inspector| &mut inspector.picture)
    }
}
impl Photos {
    pub fn reset_cache(&mut self) {
        self.release_hidden_tiles();
        self.viewer = None;
    }
    /// The viewer owns its original and fallback separately. Minimize can
    /// discard grid thumbnails without changing the open image or its zoom.
    pub fn release_hidden_tiles(&mut self) {
        if let Some(viewer) = self.viewer.as_mut() {
            viewer.view.replace_pixels();
        }
        self.cache.clear();
        self.cache_bytes = 0;
        self.peak_visible = 0;
        self.visible = 0;
        self.pending.clear();
    }
    /// Keep valid previews and their zoom/pan state across unrelated updates.
    /// A reused ID with a new digest must never show the old image, even if
    /// an outstanding thumbnail load completes after the replacement.
    pub(super) fn reconcile(&mut self, plan: &super::planner::Plan) {
        let viewer = self.viewer.as_ref().and_then(|v| v.photo.as_ref());
        if viewer.is_none() && self.cache.is_empty() && self.pending.is_empty() {
            return;
        }
        let mut wanted = HashMap::with_capacity(self.cache.len() + self.pending.len() + 1);
        for file in plan.files.values().flatten() {
            if self.cache.contains_key(&file.id)
                || viewer.is_some_and(|v| v.id == file.id)
                || self.pending.iter().any(|p| p.id == file.id)
            {
                wanted.insert(file.id.as_str(), file);
            }
        }
        let live = |p: &Photo| wanted.get(p.id.as_str()).is_some_and(|v| p.matches(v));
        if viewer.is_some_and(|v| !live(v)) {
            self.viewer = None;
        }
        self.pending.retain(live);
        self.cache.retain(|id, tile| {
            wanted.get(id.as_str()).is_some_and(|f| {
                f.size == tile.length as u64 && f.sha.eq_ignore_ascii_case(&tile.sha)
            })
        });
        self.cache_bytes = self.cache.values().map(Tile::bytes).sum();
    }
    pub fn leave_page(&mut self) {
        // One small warm set for switching right back to the current day.
        // Late worker receipts can't refill a grid that has left the screen.
        self.viewer = None;
        self.pending.clear();
        let mut bytes = 0;
        let mut count = 0;
        self.cache.retain(|_, tile| {
            let size = tile.bytes();
            if tile.used != self.frame || size == 0 || count >= 8 || bytes + size > 1024 * 1024 {
                return false;
            }
            tile.texture = None;
            bytes += size;
            count += 1;
            true
        });
        self.cache_bytes = bytes;
        self.peak_visible = 0;
        self.visible = 0;
    }
    pub fn arrived(&mut self, id: &str, worker: &Worker) {
        if self.cache.get(id).is_some_and(|t| t.pixels.is_none()) {
            self.cache.remove(id);
        }
        if let Some(view) = self.viewer.as_mut().filter(|v| v.id == id && v.failed) {
            if let Some(photo) = view.photo.clone() {
                if worker.send(Command::Photo(Job::Load(photo, true))) {
                    view.failed = false;
                }
            }
        }
    }
    pub fn begin_frame(&mut self) {
        for tile in self.cache.values_mut() {
            if tile.used != self.frame {
                tile.texture = None;
            }
        }
        self.frame = self.frame.wrapping_add(1);
        self.visible = 0;
    }
    pub fn draw_file(
        &mut self,
        worker: &Worker,
        ui: &mut Ui,
        file: &super::planner::Attachment,
        b: R,
    ) {
        ui.c.round(b, 6., ui.p.soft);
        self.visible += 1;
        self.peak_visible = self.peak_visible.max(self.visible);
        if let Some(tile) = self
            .cache
            .get_mut(&file.id)
            .filter(|t| t.length as u64 == file.size && t.sha.eq_ignore_ascii_case(&file.sha))
        {
            tile.used = self.frame;
            if let Some(pixel) = &tile.pixels {
                if tile.texture.as_ref().is_none_or(|(t, _)| *t != ui.c.target) {
                    tile.texture =
                        ui.c.bitmap(pixel.0, pixel.1, &pixel.2)
                            .map(|bitmap| (ui.c.target.clone(), bitmap));
                }
                if let Some((_, bitmap)) = &tile.texture {
                    if b.h > 36. {
                        let (visible, placement) = b.inset(1.).thumbnail(pixel.0, pixel.1);
                        ui.c.rounded_view(bitmap, visible, placement, 6., false);
                    } else {
                        ui.c.rounded_image(bitmap, b.inset(1.), 5., true);
                    }
                }
            } else if b.h > 36. {
                ui.c.center(b, "图片暂不可用", 13., 400, ui.p.muted);
            } else {
                ui.c.icon(
                    "material:save_alt",
                    b.mid().0,
                    b.mid().1,
                    15.,
                    Some(ui.p.muted),
                );
            }
        } else if self.pending.len() < 2 && !self.pending.iter().any(|p| p.matches(file)) {
            let photo = Photo::from(file);
            if worker.send(Command::Photo(Job::Load(photo.clone(), false))) {
                self.pending.push(photo);
            }
        }
        ui.c.rim(b, 6., ui.p.line, 0.8);
    }
    pub fn open(&mut self, photo: Photo, file: super::planner::Attachment) {
        let thumb = self
            .cache
            .get(&file.id)
            .filter(|t| t.length as u64 == file.size && file.sha.eq_ignore_ascii_case(&t.sha))
            .and_then(|t| t.pixels.clone());
        let mut viewer = Viewer::task(photo, file);
        if let Some(thumb) = thumb {
            viewer.fallback_image(thumb);
        }
        self.viewer = Some(viewer);
    }
    pub fn forget(&mut self, id: &str) {
        if let Some(tile) = self.cache.remove(id) {
            self.cache_bytes -= tile.bytes()
        }
        self.pending.retain(|k| k.id != id);
        if self
            .viewer
            .as_ref()
            .is_some_and(|v| v.photo.is_some() && v.id == id)
        {
            self.viewer = None;
        }
    }
    pub fn add(&mut self, p: &Paste) {
        self.remember(p.meta.clone(), Some(&p.thumb));
    }
    pub fn add_staged(&mut self, p: &Staged) {
        if let Some(thumb) = &p.thumb {
            self.remember(p.meta.clone(), Some(thumb));
        }
    }
    fn remember(&mut self, photo: Photo, picture: Option<&Pixels>) {
        // Count visible images instead of assuming one image per row. An
        // unusually dense viewport must not cycle through the worker forever.
        let limit = self.peak_visible.max(192);
        let edge = ((THUMB_BUDGET / 4 / self.peak_visible.max(24)) as f64).sqrt() as usize;
        let tile = Tile {
            sha: photo.sha,
            length: photo.size,
            pixels: picture.map(|p| Arc::new(task_tile(p, edge.max(1)))),
            texture: None,
            used: self.frame,
        };
        self.cache_bytes += tile.bytes();
        if let Some(old) = self.cache.insert(photo.id.clone(), tile) {
            self.cache_bytes -= old.bytes()
        }
        while self.cache_bytes > THUMB_BUDGET || self.cache.len() > limit {
            let Some(key) = self
                .cache
                .iter()
                .filter(|(k, _)| **k != photo.id)
                .min_by_key(|(_, entry)| (entry.used, std::cmp::Reverse(entry.bytes())))
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some(old) = self.cache.remove(&key) {
                self.cache_bytes -= old.bytes()
            }
        }
    }
    pub fn receive(&mut self, e: Event) -> Result<(), &'static str> {
        match e {
            Event::Copy(..) | Event::Prepared(_) => return Err("附件草稿已变化，请重新添加。"),
            Event::Loaded(id, false, v) => {
                if !self.pending.contains(&id) {
                    return Ok(());
                }
                self.pending.retain(|i| *i != id);
                self.remember(id.clone(), v.as_ref().ok());
                if let Some(viewer) = self
                    .viewer
                    .as_mut()
                    .filter(|v| v.photo.as_ref() == Some(&id) && v.image.is_none())
                {
                    if let Some(thumb) = self.cache.get(&id.id).and_then(|t| t.pixels.clone()) {
                        viewer.fallback_image(thumb);
                    }
                }
            }
            Event::Loaded(id, true, v) => {
                if let Some(viewer) = self
                    .viewer
                    .as_mut()
                    .filter(|view| view.photo.as_ref() == Some(&id))
                {
                    viewer.loaded(v);
                }
            }
        }
        Ok(())
    }
    pub fn overlay(&mut self, ui: &mut Ui, b: R) {
        if let Some(viewer) = self.viewer.as_mut() {
            viewer.draw(ui, b);
        }
    }
}
