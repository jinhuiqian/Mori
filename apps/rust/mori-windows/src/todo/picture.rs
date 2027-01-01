//! Keep visible pictures and up to two recently displaced thumbnails for
//! backtracking in the same open list. Full images and queued work are scoped
//! to the viewport. Hiding or changing accounts drops the entire session.
use super::model::{Picture, Viewer};
use crate::graphics::{r, Canvas, R};
use std::{
    collections::{HashMap, VecDeque},
    io::Cursor,
    sync::mpsc::{self, Receiver, TryRecvError},
};
use windows::{Foundation::Numerics::Matrix3x2, Win32::Graphics::Direct2D::*};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{PostMessageW, WM_APP},
};

pub const DECODED: u32 = WM_APP + 0x54b;
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ImageKey(pub Picture, pub bool);
pub struct Image {
    width: f32,
    height: f32,
    bitmap: ID2D1Bitmap,
    thumbnail: Option<Pixels>,
}
enum Slot {
    Loading(u64),
    Ready(Image),
    Failed,
}
pub(crate) struct Pixels(pub u32, pub u32, pub Vec<u8>);
struct Job {
    key: ImageKey,
    ticket: u64,
    bytes: Vec<u8>,
}
struct Work {
    key: ImageKey,
    ticket: u64,
    receive: Receiver<Option<Pixels>>,
}

#[derive(Default)]
pub struct Pictures {
    slots: HashMap<ImageKey, Slot>,
    nearby: Vec<ImageKey>,
    queue: VecDeque<Job>,
    work: Option<Work>,
}
#[derive(PartialEq, Eq)]
pub enum Paint {
    Shown,
    Preview { retry: bool },
    Pending,
    Failed,
}

/// A native ByteList under StandardMessageCodec. Decode it directly, avoiding
/// a second base64 copy on the compositor thread.
fn byte_list(raw: &[u8]) -> Option<&[u8]> {
    if raw.first() != Some(&8) {
        return None;
    }
    let (start, count) = match *raw.get(1)? {
        254 => (
            4,
            u16::from_le_bytes(raw.get(2..4)?.try_into().ok()?) as usize,
        ),
        255 => (
            6,
            u32::from_le_bytes(raw.get(2..6)?.try_into().ok()?) as usize,
        ),
        b => (2, b as usize),
    };
    if start + count != raw.len() || count == 0 {
        return None;
    }
    raw.get(start..)
}

fn decode(bytes: &[u8], full: bool) -> Option<Pixels> {
    let (edge, area) = if full {
        (8192, 3_000_000)
    } else {
        (208, 43_264)
    };
    decode_bounded(bytes, edge, area)
}
/// Scale history previews while reading the PNG. In particular a full desktop
/// capture should not allocate its entire decoded surface for a grid tile.
pub(crate) fn history_thumbnail(bytes: &[u8], live: &dyn Fn() -> bool) -> Option<Pixels> {
    const LONG: u32 = 400;
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let (w, h) = (reader.info().width, reader.info().height);
    let long = w.max(h);
    if w == 0 || h == 0 || long > 32768 || w.checked_mul(h)? > 64_000_000 {
        return None;
    }
    if long <= LONG {
        return decode_bounded(bytes, 32768, 64_000_000);
    }
    if reader.info().interlaced {
        // Interlaced passes do not arrive in scanline order.
        let Pixels(_, _, src) = decode_bounded(bytes, 32768, 64_000_000)?;
        let step = long.div_ceil(LONG);
        let mut dst = Vec::new();
        for line in src.chunks_exact(w as usize * 4).step_by(step as usize) {
            for pixel in line.chunks_exact(4).step_by(step as usize) {
                dst.extend_from_slice(pixel)
            }
        }
        return Some(Pixels(w.div_ceil(step), h.div_ceil(step), dst));
    }
    let (tw, th) = ((w * LONG / long).max(1), (h * LONG / long).max(1));
    let (kind, depth) = reader.output_color_type();
    if depth != png::BitDepth::Eight {
        return None;
    }
    let stride = kind.samples();
    let spans = (0..tw)
        .map(|x| ((x * w / tw) as usize, ((x + 1) * w / tw) as usize))
        .collect::<Vec<_>>();
    let mut sums = vec![[0u32; 4]; tw as usize];
    let mut out = Vec::with_capacity((tw * th * 4) as usize);
    for y in 0..th {
        if y % 16 == 0 && !live() {
            return None;
        }
        let lines = (y + 1) * h / th - y * h / th;
        sums.fill([0; 4]);
        for _ in 0..lines {
            let row = reader.next_row().ok()??;
            if row.data().len() != stride * w as usize {
                return None;
            }
            for (&(a, b), sum) in spans.iter().zip(&mut sums) {
                for pixel in row.data()[a * stride..b * stride].chunks_exact(stride) {
                    let (r, g, b, alpha) = match *pixel {
                        [r, g, b, a] => (r, g, b, a),
                        [r, g, b] => (r, g, b, 255),
                        [v, a] => (v, v, v, a),
                        [v] => (v, v, v, 255),
                        _ => return None,
                    };
                    if alpha == 255 {
                        sum[0] += b as u32;
                        sum[1] += g as u32;
                        sum[2] += r as u32;
                        sum[3] += 255;
                        continue;
                    }
                    let premul = |c: u8| (c as u32 * alpha as u32 + 127) / 255;
                    sum[0] += premul(b);
                    sum[1] += premul(g);
                    sum[2] += premul(r);
                    sum[3] += alpha as u32;
                }
            }
        }
        for (&(a, b), sum) in spans.iter().zip(&sums) {
            let count = (b - a) as u32 * lines;
            out.extend(sum.map(|v| ((v + count / 2) / count) as u8))
        }
    }
    Some(Pixels(tw, th, out))
}
pub(crate) fn decode_bounded(bytes: &[u8], edge: u32, area: u32) -> Option<Pixels> {
    // Same bounds as GalleryPreview.DecodePhoto in FlutterTodos.cs.
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let (w, h) = (reader.info().width, reader.info().height);
    if w == 0 || h == 0 || w > edge || h > edge || w.checked_mul(h)? > area {
        return None;
    }
    let mut source = vec![0; reader.output_buffer_size()];
    let meta = reader.next_frame(&mut source).ok()?;
    if meta.width != w || meta.height != h {
        return None;
    }
    let premul = |a: u8, v: u8| ((u32::from(v) * u32::from(a) + 127) / 255) as u8;
    let bytes = match meta.color_type {
        png::ColorType::Rgba => {
            for p in source.chunks_exact_mut(4) {
                p.swap(0, 2);
                let alpha = p[3];
                for c in &mut p[..3] {
                    *c = premul(alpha, *c);
                }
            }
            source
        }
        png::ColorType::Rgb => source
            .chunks_exact(3)
            .flat_map(|p| [p[2], p[1], p[0], 255])
            .collect(),
        png::ColorType::Grayscale => source.into_iter().flat_map(|p| [p, p, p, 255]).collect(),
        png::ColorType::GrayscaleAlpha => source
            .chunks_exact(2)
            .flat_map(|p| {
                let v = premul(p[1], p[0]);
                [v, v, v, p[1]]
            })
            .collect(),
        _ => return None,
    };
    Some(Pixels(w, h, bytes))
}

impl Pictures {
    pub fn prune(&mut self, card: &super::model::Card) {
        self.slots
            .retain(|key, _| card.find_picture(&key.0).is_some());
        self.nearby.retain(|key| self.slots.contains_key(key));
    }
    pub fn keep(&mut self, keys: &[ImageKey]) {
        // One pair of small previews lets a fast return paint immediately.
        // Never preload neighbours, hold a full image, or accept a late reply.
        const SPARES: usize = 2;
        self.nearby
            .retain(|key| !keys.contains(key) && self.slots.contains_key(key));
        let mut displaced = Vec::new();
        for (key, slot) in &self.slots {
            if !key.1
                && !keys.contains(key)
                && !self.nearby.contains(key)
                && matches!(slot, Slot::Ready(_))
            {
                displaced.push(key.clone());
                if displaced.len() == SPARES {
                    break;
                }
            }
        }
        let excess = (self.nearby.len() + displaced.len()).saturating_sub(SPARES);
        self.nearby.drain(..excess);
        self.nearby.extend(displaced);
        self.slots
            .retain(|k, _| keys.contains(k) || self.nearby.contains(k));
        self.queue.retain(|v| keys.contains(&v.key));
        if keys.is_empty() {
            self.work = None;
        }
    }
    pub fn reset_surface(&mut self, c: &Canvas) {
        // A child-height handshake replaces the Direct2D target. Rebind
        // only small thumbnails belonging to this open list. Full-size
        // buffers are deliberately never held in two representations.
        self.slots.retain(|_, slot| {
            let Slot::Ready(image) = slot else {
                return true;
            };
            let Some(Pixels(w, h, pixels)) = &image.thumbnail else {
                return false;
            };
            let Some(bitmap) = c.bitmap(*w, *h, pixels) else {
                return false;
            };
            image.bitmap = bitmap;
            true
        });
    }
    pub fn available(&mut self, id: &str) -> bool {
        let before = self.slots.len();
        self.slots
            .retain(|key, v| key.0.id != id || matches!(v, Slot::Ready(_)));
        self.slots.len() != before
    }
    pub fn needed(&self, key: &ImageKey) -> bool {
        !self.slots.contains_key(key)
    }
    pub fn loading(&mut self, key: ImageKey, ticket: u64) {
        self.slots.insert(key, Slot::Loading(ticket));
    }
    pub fn retry(&mut self, key: &ImageKey) {
        self.slots.remove(key);
    }
    fn current(&self, key: &ImageKey, ticket: u64) -> bool {
        matches!(self.slots.get(key),Some(Slot::Loading(id)) if *id==ticket)
    }
    pub fn received(&mut self, hwnd: HWND, key: ImageKey, ticket: u64, raw: &[u8]) {
        if !self.current(&key, ticket) {
            return;
        }
        let limit = if key.1 { 32 * 1024 * 1024 } else { 1_500_000 };
        let Some(bytes) = byte_list(raw).filter(|v| v.len() <= limit) else {
            self.slots.insert(key, Slot::Failed);
            return;
        };
        self.queue.push_back(Job {
            key,
            ticket,
            bytes: bytes.into(),
        });
        self.start(hwnd);
    }
    fn start(&mut self, hwnd: HWND) {
        if self.work.is_some() {
            return;
        }
        let target = hwnd as usize;
        while let Some(Job { key, ticket, bytes }) = self.queue.pop_front() {
            if !self.current(&key, ticket) {
                continue;
            }
            let full = key.1;
            let (send, receive) = mpsc::sync_channel(1);
            // One bounded decode at a time. There is no worker at rest.
            if std::thread::Builder::new()
                .name("Mori card image".into())
                .spawn(move || {
                    let decoded = decode(&bytes, full);
                    drop(bytes);
                    if send.send(decoded).is_ok() {
                        unsafe {
                            PostMessageW(target as HWND, DECODED, 0, 0);
                        }
                    }
                })
                .is_err()
            {
                self.slots.insert(key, Slot::Failed);
                continue;
            }
            self.work = Some(Work {
                key,
                ticket,
                receive,
            });
            break;
        }
    }
    pub fn collect(&mut self, hwnd: HWND, c: &Canvas) {
        let Some(work) = self.work.take() else { return };
        let data = match work.receive.try_recv() {
            Ok(pixels) => pixels,
            Err(TryRecvError::Empty) => {
                self.work = Some(work);
                return;
            }
            Err(TryRecvError::Disconnected) => None,
        };
        self.accept(c, work.key, work.ticket, data);
        self.start(hwnd)
    }
    pub fn accept(&mut self, c: &Canvas, key: ImageKey, ticket: u64, data: Option<Pixels>) -> bool {
        if !self.current(&key, ticket) {
            return false;
        }
        let (edge, limit) = if key.1 {
            (8192, 3_000_000)
        } else {
            (208, 43_264)
        };
        let slot = data
            .and_then(|Pixels(w, h, bytes)| {
                let count = w.checked_mul(h)?;
                if w.max(h) > edge
                    || count == 0
                    || count > limit
                    || bytes.len() != count as usize * 4
                {
                    return None;
                }
                Some(Slot::Ready(Image {
                    width: w as f32,
                    height: h as f32,
                    bitmap: c.bitmap(w, h, &bytes)?,
                    thumbnail: (!key.1).then_some(Pixels(w, h, bytes)),
                }))
            })
            .unwrap_or(Slot::Failed);
        self.slots.insert(key, slot);
        true
    }
    pub fn paint(&self, c: &Canvas, key: &ImageKey, area: R, viewer: Option<&mut Viewer>) -> Paint {
        // A cached thumbnail is still useful while a larger request is
        // pending or if it fails. Never fall back across revisions or rows.
        let slot = self.slots.get(key);
        let (image, quality) = match slot {
            Some(Slot::Ready(v)) => (v, Paint::Shown),
            _ if key.1 => {
                let retry = matches!(slot, Some(Slot::Failed));
                match self.slots.get(&ImageKey(key.0.clone(), false)) {
                    Some(Slot::Ready(small)) => (small, Paint::Preview { retry }),
                    _ if retry => return Paint::Failed,
                    _ => return Paint::Pending,
                }
            }
            Some(Slot::Failed) => return Paint::Failed,
            _ => return Paint::Pending,
        };
        let full = viewer.is_some();
        let tall = image.height > image.width * if full { 1.55 } else { 2.4 };
        let width_ratio = area.w / image.width;
        let ratio = if tall {
            width_ratio
        } else {
            width_ratio.min(area.h / image.height)
        };
        let (ox, oy, zoom) = if let Some(v) = viewer {
            v.fit(area, image.width * ratio, image.height * ratio, tall);
            (v.x, v.y, v.zoom)
        } else {
            (0., 0., 1.)
        };
        let scale = ratio * zoom;
        let w = scale * image.width;
        let h = scale * image.height;
        let left = area.x + (area.w - w) / 2. + ox;
        let top = if tall {
            area.y + oy
        } else {
            area.y + (area.h - h) / 2. + oy
        };
        let dst = r(left, top, w, h);
        // Round the visible bitmap, not the container around a letterboxed
        // image. A second rectangular clip on the bitmap cuts off the AA edge.
        let visible = super::draw::intersect(dst, area);
        let rad = (if full { 10.0_f32 } else { 6.0 })
            .min(visible.w.min(visible.h) * 0.5)
            .max(0.);
        unsafe {
            c.clip(area);
            if let Ok(brush) = c.target.CreateBitmapBrush(&image.bitmap, None, None) {
                brush.SetTransform(&Matrix3x2 {
                    M11: scale,
                    M22: scale,
                    M31: left,
                    M32: top,
                    ..Default::default()
                });
                c.target.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: visible.d2d(),
                        radiusX: rad,
                        radiusY: rad,
                    },
                    &brush,
                );
            } else {
                c.target.DrawBitmap(
                    &image.bitmap,
                    Some(&dst.d2d()),
                    1.,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
            c.pop();
        }
        quality
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_partial_or_inconsistent_image_replies() {
        assert_eq!(byte_list(&[8, 3, 2, 1, 0]), Some(&[2, 1, 0][..]));
        assert_eq!(byte_list(&[8, 254, 3, 0, 2, 1, 0]), Some(&[2, 1, 0][..]));
        assert!(byte_list(&[8, 255, 4, 0, 0, 0, 255]).is_none());
        assert!(byte_list(&[8, 2, 1, 2, 3]).is_none());
        assert!(decode(&[13, 0, 0, 0], true).is_none());
        let mut png = Vec::new();
        {
            let mut e = png::Encoder::new(&mut png, 256, 1);
            e.set_color(png::ColorType::Rgba);
            e.set_depth(png::BitDepth::Eight);
            e.write_header()
                .unwrap()
                .write_image_data(&[200, 120, 40, 128].repeat(256))
                .unwrap();
        }
        assert!(decode(&png, false).is_none());
        let Pixels(w, h, pixels) = decode(&png, true).unwrap();
        assert_eq!((w, h), (256, 1));
        assert_eq!(&pixels[..4], &[20, 60, 100, 128]);
    }
}
