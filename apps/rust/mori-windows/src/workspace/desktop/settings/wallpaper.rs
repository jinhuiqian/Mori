//! Original MBG v2 panel format. File reads, decoding and atomic replacement
//! run on the profile worker. No link to the source file is persisted.
use super::*;
use mori_island::panel::BackgroundSetting;
use std::result::Result::Ok;
use std::{path::Path, ptr::null_mut};
use windows::{core::Interface, Win32::System::Com::IStream};
use windows_sys::Win32::Graphics::GdiPlus::*;

mod brightness;
mod view;
pub(super) use brightness::slider;
pub(in super::super) use brightness::Adjustment;

use crate::todo::picture::Pixels;
use std::{fs, path::PathBuf, sync::mpsc};
use windows::Win32::Graphics::Direct2D::{ID2D1Bitmap, ID2D1RenderTarget};

const INVALID: &str = "图片无法读取，已保留原背景。";
const WRITE: &str = "背景未保存，请检查可用空间或文件权限。";
const REMOVE: &str = "无法移除这张背景，请重试。";
const MAX_PICTURES: usize = 32;
const FOLDER: &str = "island-backgrounds";

// The shelf contains decoded MBG payloads, never source names, paths or EXIF.
// Keep the active file compatible with installations that only know MBG.
fn key(frames: &[u8]) -> u128 {
    let hash = ring::digest::digest(&ring::digest::SHA256, frames);
    u128::from_be_bytes(hash.as_ref()[..16].try_into().unwrap())
}
fn saved(base: &Path, id: u128) -> PathBuf {
    base.join(FOLDER).join(format!("{id:032x}.frames"))
}
// Brightness is separate from the immutable frames. In particular adjusting a
// GIF must not rewrite the MBG, alter its content key or reset its playhead.
pub(super) fn light(base: &Path, known: Option<u128>) -> Option<(u128, u8)> {
    let id = known.or_else(|| BackgroundSetting::custom_frames(base).map(|f| key(&f)))?;
    let path = saved(base, id).with_extension("light");
    let value = store::bounded(&path, 1)
        .ok()
        .and_then(|b| b.first().copied())
        .filter(|v| *v <= 100)
        .unwrap_or(50);
    Some((id, value))
}
pub(super) fn save_light(base: &Path, id: u128, value: u8) -> Result<(), &'static str> {
    const ERROR: &str = "亮度未保存，已恢复原来的亮度。";
    documents::safe_dir(&base.join(FOLDER)).map_err(|_| ERROR)?;
    let path = saved(base, id).with_extension("light");
    store::atomic(&path, &[value.min(100)]).map_err(|_| ERROR)
}
fn entries(base: &Path) -> Vec<u128> {
    use std::os::windows::fs::MetadataExt;
    let folder = base.join(FOLDER);
    if !fs::symlink_metadata(&folder).is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x400 == 0)
    {
        return Vec::new();
    }
    let mut all: Vec<_> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name();
            let stem = name.to_str()?.strip_suffix(".frames")?;
            if stem.len() != 32 || !stem.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            let id = u128::from_str_radix(stem, 16).ok()?;
            let m = e.metadata().ok()?;
            (m.is_file() && m.file_attributes() & 0x400 == 0 && m.len() <= 12 << 20)
                .then_some((m.created().ok(), id))
        })
        .take(MAX_PICTURES)
        .collect();
    all.sort_unstable();
    all.into_iter().map(|(_, id)| id).collect()
}
fn read_saved(base: &Path, id: u128) -> Option<Vec<u8>> {
    let path = saved(base, id);
    if !documents::regular(&path) {
        return None;
    }
    let frames = store::bounded(&path, 12 << 20).ok()?;
    (BackgroundSetting::valid_custom(&frames) && key(&frames) == id).then_some(frames)
}
fn archive(base: &Path, id: u128, frames: &[u8]) -> Result<bool, &'static str> {
    documents::safe_dir(&base.join(FOLDER)).map_err(|_| WRITE)?;
    let path = saved(base, id);
    if documents::regular(&path) && read_saved(base, id).is_some() {
        return Ok(false);
    }
    if !path.exists() && entries(base).len() >= MAX_PICTURES {
        return Err("已保存 32 张背景，请先移除一张。");
    }
    store::atomic(&path, frames).map_err(|_| WRITE)?;
    Ok(true)
}
fn keep_previous(base: &Path) -> Result<(), &'static str> {
    if BackgroundSetting::read(base).kind == 3 {
        // An older installation can lack a shelf entirely. Do not overwrite
        // its only image on a transient read failure.
        let frames = BackgroundSetting::custom_frames(base).ok_or(WRITE)?;
        archive(base, key(&frames), &frames)?;
    }
    Ok(())
}
pub(in super::super) fn save(
    base: &Path,
    kind: u8,
    path: Option<&Path>,
) -> Result<Option<Update>, &'static str> {
    let frames = match (kind, path) {
        (0..=2, None) => Vec::new(),
        (3, Some(file)) => {
            let data = store::bounded(file, 16 << 20)
                .map_err(|_| "请选择可读取且不超过 16 MB 的图片。")?;
            decode(&data)?
        }
        _ => return Err(INVALID),
    };
    keep_previous(base)?;
    if kind != 3 {
        return BackgroundSetting::save(base, kind, &[])
            .then_some(None)
            .ok_or(WRITE);
    }
    let id = key(&frames);
    let created = archive(base, id, &frames)?;
    if !BackgroundSetting::save(base, 3, &frames) {
        if created {
            let _ = fs::remove_file(saved(base, id));
        }
        return Err(WRITE);
    }
    Ok(Some(Update::Added(Preview::new(id, &frames))))
}
pub(super) fn select(base: &Path, id: u128) -> Result<Update, &'static str> {
    documents::safe_dir(&base.join(FOLDER)).map_err(|_| WRITE)?;
    let frames = read_saved(base, id).ok_or(INVALID)?;
    keep_previous(base)?;
    BackgroundSetting::save(base, 3, &frames)
        .then_some(Update::Selected(id))
        .ok_or(WRITE)
}
pub(super) fn remove(base: &Path, id: u128) -> Result<Update, &'static str> {
    let active = BackgroundSetting::read(base).kind == 3
        && key(&BackgroundSetting::custom_frames(base).ok_or(REMOVE)?) == id;
    let path = saved(base, id);
    // Retire the saved copy first. If switching to classic fails the original
    // active MBG still exists and will be picked up on the next open.
    if path.try_exists().map_err(|_| REMOVE)? {
        documents::safe_dir(&base.join(FOLDER)).map_err(|_| REMOVE)?;
        if !documents::regular(&path) {
            return Err(REMOVE);
        }
        fs::remove_file(path).map_err(|_| REMOVE)?;
    }
    if active && !BackgroundSetting::save(base, 0, &[]) {
        return Err(REMOVE);
    }
    let light = saved(base, id).with_extension("light");
    if documents::regular(&light) && documents::safe_dir(&base.join(FOLDER)).is_ok() {
        let _ = fs::remove_file(light);
    }
    Ok(Update::Removed(id))
}

pub(in super::super) struct Preview {
    id: u128,
    pixels: Pixels,
}
impl Preview {
    // On page entry, read only the first frame of a saved animation. The
    // entire file and its identity are verified before applying it.
    fn from_file(base: &Path, id: u128) -> Option<Self> {
        use std::io::Read;
        let mut file = fs::File::open(saved(base, id)).ok()?;
        let mut header = [0; 12];
        file.read_exact(&mut header).ok()?;
        let w = u32::from_le_bytes(header[..4].try_into().unwrap());
        let h = u32::from_le_bytes(header[4..8].try_into().unwrap());
        if !(1..=1024).contains(&w) || !(1..=1024).contains(&h) {
            return None;
        }
        let mut frame = Vec::with_capacity(12 + (w * h * 4) as usize);
        frame.extend_from_slice(&header);
        frame.resize(12 + (w * h * 4) as usize, 0);
        file.read_exact(&mut frame[12..]).ok()?;
        BackgroundSetting::valid_custom(&frame).then(|| Self::new(id, &frame))
    }
    fn new(id: u128, frames: &[u8]) -> Self {
        let w = u32::from_le_bytes(frames[..4].try_into().unwrap());
        let h = u32::from_le_bytes(frames[4..8].try_into().unwrap());
        // The first GIF frame is enough. Scale before converting RGBA to BGRA.
        let mut pixels = photos::area_thumbnail(w, h, &frames[12..12 + (w * h * 4) as usize], 128);
        for px in pixels.2.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        Self { id, pixels }
    }
}
pub(in super::super) enum Update {
    Added(Preview),
    Selected(u128),
    Removed(u128),
}
impl Update {
    pub(super) fn selected(&self) -> Option<u128> {
        match self {
            Self::Added(pic) => Some(pic.id),
            Self::Selected(id) => Some(*id),
            Self::Removed(_) => None,
        }
    }
}
#[derive(Default)]
pub(in super::super) struct Shelf {
    items: Vec<Preview>,
    current: Option<u128>,
}
impl Shelf {
    pub(in super::super) fn read(base: &Path) -> Self {
        let mut result = Self::default();
        let mut ids = entries(base);
        let mut active = BackgroundSetting::custom_frames(base).map(|data| {
            let id = key(&data);
            result.current = Some(id);
            if !ids.contains(&id) {
                ids.push(id);
            }
            Preview::new(id, &data)
        });
        for id in ids {
            if Some(id) == result.current {
                result.items.extend(active.take());
            } else if let Some(pic) = Preview::from_file(base, id) {
                result.items.push(pic);
            }
        }
        result
    }
}
#[derive(Default)]
pub(in super::super) struct Gallery {
    shelf: Option<Shelf>,
    pending: Option<mpsc::Receiver<Shelf>>,
    textures: std::collections::HashMap<u128, (ID2D1RenderTarget, ID2D1Bitmap)>,
}
impl Gallery {
    // Only Settings requests thumbnails. Leaving the page drops the D2D
    // textures and the receiver, including any late read from an old profile.
    pub(super) fn poll(&mut self, worker: &Worker) -> bool {
        if self.shelf.is_some() {
            return false;
        }
        if self.pending.is_none() {
            let (tx, rx) = mpsc::channel();
            if !worker.send(Command::PanelPictures(tx)) {
                return false;
            }
            self.pending = Some(rx);
        }
        match self.pending.as_ref().unwrap().try_recv() {
            Err(mpsc::TryRecvError::Empty) => return true,
            Err(mpsc::TryRecvError::Disconnected) => self.shelf = Some(Shelf::default()),
            Ok(s) => self.shelf = Some(s),
        }
        self.pending = None;
        false
    }
    pub(in super::super) fn apply(&mut self, update: Update) {
        let Some(shelf) = &mut self.shelf else {
            self.pending = None;
            return;
        };
        match update {
            Update::Added(pic) => {
                shelf.current = Some(pic.id);
                if !shelf.items.iter().any(|p| p.id == pic.id) {
                    shelf.items.push(pic)
                }
            }
            Update::Selected(id) => shelf.current = Some(id),
            Update::Removed(id) => {
                shelf.items.retain(|p| p.id != id);
                self.textures.remove(&id);
                if shelf.current == Some(id) {
                    shelf.current = None;
                }
            }
        }
    }
    pub(in super::super) fn index(&self, id: u128) -> Option<usize> {
        self.shelf.as_ref()?.items.iter().position(|p| p.id == id)
    }
    pub(in super::super) fn selected(&self, id: u128, kind: u8) -> bool {
        kind == 3 && self.shelf.as_ref().is_some_and(|s| s.current == Some(id))
    }
}
struct Runtime(usize);
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe { GdiplusShutdown(self.0) }
    }
}
struct Image(*mut GpImage);
impl Drop for Image {
    fn drop(&mut self) {
        unsafe {
            GdipDisposeImage(self.0);
        }
    }
}
struct Graphics(*mut GpGraphics);
impl Drop for Graphics {
    fn drop(&mut self) {
        unsafe {
            GdipDeleteGraphics(self.0);
        }
    }
}

unsafe fn durations(img: *mut GpImage, count: usize) -> Vec<u32> {
    let mut delays = vec![100; count];
    let mut len = 0;
    if count > 1
        && GdipGetPropertyItemSize(img, PropertyTagFrameDelay, &mut len) == 0
        && (std::mem::size_of::<PropertyItem>()..=4096).contains(&(len as usize))
    {
        let mut buf = vec![0usize; (len as usize).div_ceil(std::mem::size_of::<usize>())];
        let item = buf.as_mut_ptr().cast::<PropertyItem>();
        if GdipGetPropertyItem(img, PropertyTagFrameDelay, len, item) == 0 {
            let prop = &*item;
            let from = prop.value as usize;
            if prop.r#type == 4
                && prop.length as usize >= 4 * count
                && from >= item as usize
                && from.saturating_add(4 * count) <= item as usize + len as usize
            {
                for (i, delay) in delays.iter_mut().enumerate() {
                    let units = std::ptr::read_unaligned(prop.value.cast::<u32>().add(i));
                    if units != 0 {
                        *delay = units.saturating_mul(10).clamp(20, 60000);
                    }
                }
            }
        }
    }
    delays
}
fn decode(bytes: &[u8]) -> Result<Vec<u8>, &'static str> {
    let gif = bytes.starts_with(b"GIF89a") || bytes.starts_with(b"GIF87a");
    if bytes.len() > 16 << 20
        || !(gif || bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.starts_with(b"\xff\xd8\xff"))
    {
        return Err("请选择 GIF、PNG 或 JPEG 图片。");
    }
    unsafe {
        let mut token = 0;
        let init = GdiplusStartupInput {
            GdiplusVersion: 1,
            SuppressExternalCodecs: 1,
            ..std::mem::zeroed()
        };
        if GdiplusStartup(&mut token, &init, null_mut()) != 0 {
            return Err(INVALID);
        }
        let _rt = Runtime(token);
        let stream =
            windows_sys::Win32::UI::Shell::SHCreateMemStream(bytes.as_ptr(), bytes.len() as u32);
        if stream.is_null() {
            return Err(INVALID);
        }
        let _stream = IStream::from_raw(stream);
        let mut src = null_mut();
        if GdipLoadImageFromStream(stream, &mut src) != 0 || src.is_null() {
            return Err(INVALID);
        }
        let _src = Image(src);
        let (mut w, mut h, mut n) = (0, 0, 1);
        if GdipGetImageWidth(src, &mut w) != 0
            || GdipGetImageHeight(src, &mut h) != 0
            || !(1..=8192).contains(&w)
            || !(1..=8192).contains(&h)
            || w * h > 24_000_000
        {
            return Err("图片尺寸过大，请缩小后再试。");
        }
        if gif && GdipImageGetFrameCount(src, &FrameDimensionTime, &mut n) != 0 {
            return Err(INVALID);
        }
        if !(1..=300).contains(&n) || u64::from(w * h) * u64::from(n) > 120_000_000 {
            return Err("动图过大，请缩短或降低分辨率。");
        }
        let slots = n.min(60) as usize;
        let budget = (((12 << 20) - 8) / slots - 4) / 4;
        let ratio = 1f64
            .min(1024. / w.max(h) as f64)
            .min((budget as f64 / (w * h) as f64).sqrt());
        let x = ((w as f64 * ratio) as i32).max(1);
        let y = ((h as f64 * ratio) as i32).max(1);
        let stride = (4 * x * y) as usize + 4;
        let mut packed = vec![0u8; 8 + slots * stride];
        packed[..4].copy_from_slice(&x.to_le_bytes());
        packed[4..8].copy_from_slice(&y.to_le_bytes());
        let mut pixels = vec![0u8; stride - 4];
        let mut bmp = null_mut();
        if GdipCreateBitmapFromScan0(x, y, x * 4, 0xe200b, pixels.as_mut_ptr(), &mut bmp) != 0 {
            return Err(INVALID);
        }
        let _bitmap = Image(bmp.cast());
        let mut g = null_mut();
        if GdipGetImageGraphicsContext(bmp.cast(), &mut g) != 0 {
            return Err(INVALID);
        }
        let _graphics = Graphics(g);
        GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
        GdipSetCompositingMode(g, CompositingModeSourceCopy);
        let mut last = None;
        for (i, delay) in durations(src, n as usize).into_iter().enumerate() {
            let slot = i * slots / n as usize;
            let frame = &mut packed[8 + slot * stride..][..stride];
            let total = u32::from_le_bytes(frame[..4].try_into().unwrap()) + delay;
            frame[..4].copy_from_slice(&total.min(60000).to_le_bytes());
            if last == Some(slot) {
                continue;
            }
            last = Some(slot);
            if n > 1 && GdipImageSelectActiveFrame(src, &FrameDimensionTime, i as u32) != 0 {
                return Err(INVALID);
            }
            if GdipDrawImageRectI(g, src, 0, 0, x, y) != 0 || GdipFlush(g, FlushIntentionSync) != 0
            {
                return Err(INVALID);
            }
            for (to, p) in frame[4..].chunks_exact_mut(4).zip(pixels.chunks_exact(4)) {
                to.copy_from_slice(&[p[2], p[1], p[0], p[3]]);
            }
        }
        Result::Ok(packed)
    }
}

#[test]
fn gif_timing_and_invalid_selection_preserve_the_panel() {
    let root = std::env::temp_dir().join(format!("mori-wall-{}", draft::id().unwrap()));
    std::fs::create_dir(&root).unwrap();
    let file = root.join("fixture.gif");
    // 1x1 red for 80 ms, blue for 190 ms.
    let mut gif = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\xff\x00\x00\x00\x00\xff".to_vec();
    for (delay, pixel) in [(8, 0x44), (19, 0x4c)] {
        gif.extend_from_slice(&[
            0x21, 0xf9, 4, 0, delay, 0, 0, 0, 0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, pixel, 1, 0,
        ]);
    }
    gif.push(0x3b);
    std::fs::write(&file, gif).unwrap();
    save(&root, 3, Some(&file)).unwrap();
    let data = std::fs::read(root.join("island-background.bin")).unwrap();
    assert_eq!(&data[..5], b"MBG\x02\x03");
    assert_eq!(data.len(), 29);
    assert_eq!(data[13], 80);
    assert_eq!(data[21], 190);
    assert!(data[17] > data[19] && data[25] < data[27]);
    std::fs::write(&file, b"GIF89a").unwrap();
    assert!(save(&root, 3, Some(&file)).is_err());
    assert_eq!(
        std::fs::read(root.join("island-background.bin")).unwrap(),
        data
    );
    let mut png = Vec::new();
    let mut enc = png::Encoder::new(&mut png, 4, 2);
    enc.set_color(png::ColorType::Rgb);
    enc.write_header()
        .unwrap()
        .write_image_data(&[88; 24])
        .unwrap();
    let packed = decode(&png).unwrap();
    assert_eq!(&packed[..8], &[4, 0, 0, 0, 2, 0, 0, 0]);
    std::fs::remove_dir_all(root).unwrap();
}
