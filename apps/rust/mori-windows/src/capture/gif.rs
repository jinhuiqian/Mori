//! Streaming GIF89a encoder. The reconstructed canvas and pending indexed
//! rectangle are reused; full source frames are never retained. The writer
//! is borrowed only during the call, including all finalization writes.
use super::{protect, Raw};
use std::ptr::null_mut;

const TRANSPARENT: u8 = 255;
const TABLE: usize = 32768;
const THRESHOLD: i32 = 10;
type Rgb = [u8; 3];
type Write = unsafe extern "C" fn(Raw, *const u8, usize) -> bool;
type Order = unsafe extern "C" fn(*mut Entry, usize, u32);
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Entry {
    color: Rgb,
    reserved: u8,
    weight: u32,
}

struct Sink {
    file: Raw,
    write: Write,
    bytes: Vec<u8>,
    ok: bool,
}
impl Sink {
    fn new(file: Raw, write: Write) -> Self {
        Self {
            file,
            write,
            bytes: Vec::new(),
            ok: true,
        }
    }
    fn flush(&mut self) -> bool {
        if self.ok && !self.bytes.is_empty() {
            self.ok = unsafe { (self.write)(self.file, self.bytes.as_ptr(), self.bytes.len()) };
            self.bytes.clear();
        }
        self.ok
    }
    fn append(&mut self, b: &[u8]) {
        if !self.ok {
            return;
        }
        self.bytes.extend_from_slice(b);
        if self.bytes.len() >= 16 * 1024 {
            self.flush();
        }
    }
    fn byte(&mut self, v: u8) {
        self.append(&[v]);
    }
    fn int(&mut self, value: usize) {
        self.append(&(value as u16).to_le_bytes());
    }
    fn palette(&mut self, table: &Palette) {
        for color in table.colors {
            self.append(&color);
        }
    }
}

#[derive(Clone, Copy)]
struct ColorRange {
    start: usize,
    end: usize,
    ranges: Rgb,
}
impl ColorRange {
    fn new(entries: &[Entry], start: usize, end: usize) -> Self {
        let (mut min, mut max) = ([255; 3], [0; 3]);
        for item in &entries[start..end] {
            for k in 0..3 {
                min[k] = min[k].min(item.color[k]);
                max[k] = max[k].max(item.color[k]);
            }
        }
        Self {
            start,
            end,
            ranges: std::array::from_fn(|i| max[i] - min[i]),
        }
    }
    fn score(self) -> u8 {
        self.ranges[1].max(self.ranges[0]).max(self.ranges[2])
    }
    fn channel(self) -> u32 {
        let [r, g, b] = self.ranges;
        if g >= r && g >= b {
            1
        } else if r >= b {
            0
        } else {
            2
        }
    }
}
fn quantized(k: usize) -> Rgb {
    [
        (((k >> 10) & 31) * 255 / 31) as u8,
        (((k >> 5) & 31) * 255 / 31) as u8,
        ((k & 31) * 255 / 31) as u8,
    ]
}
fn key([r, g, b]: Rgb) -> usize {
    (usize::from(r >> 3) << 10) | (usize::from(g >> 3) << 5) | usize::from(b >> 3)
}
fn difference(a: Rgb, b: Rgb) -> i32 {
    i32::from(a[0].abs_diff(b[0])) + i32::from(a[1].abs_diff(b[1])) + i32::from(a[2].abs_diff(b[2]))
}
fn rgb(bgra: &[u8], i: usize) -> Rgb {
    [bgra[i * 4 + 2], bgra[i * 4 + 1], bgra[i * 4]]
}
struct Palette {
    colors: [Rgb; 256],
    lut: Vec<u8>,
}
impl Default for Palette {
    fn default() -> Self {
        Self {
            colors: [[0; 3]; 256],
            lut: Vec::new(),
        }
    }
}
impl Palette {
    fn build(&mut self, histogram: &[u32], order: Order) {
        self.lut.resize(TABLE, TRANSPARENT);
        self.lut.fill(TRANSPARENT);
        self.colors.fill([0; 3]);
        let mut entries: Vec<Entry> = histogram
            .iter()
            .copied()
            .enumerate()
            .filter_map(|(k, weight)| {
                (weight > 0).then(|| Entry {
                    color: quantized(k),
                    weight,
                    reserved: 0,
                })
            })
            .collect();
        if entries.is_empty() {
            return;
        }
        let mut boxes = Vec::with_capacity(255);
        boxes.push(ColorRange::new(&entries, 0, entries.len()));
        while boxes.len() < 255 {
            let mut score = 0;
            let mut pick = 0;
            for (i, b) in boxes.iter().enumerate() {
                if b.end - b.start > 1 && b.score() > score {
                    score = b.score();
                    pick = i;
                }
            }
            if score == 0 {
                break;
            }
            let chosen = boxes[pick];
            let slice = &mut entries[chosen.start..chosen.end];
            // Preserve the host STL's equal-key tie order. Reordering tied
            // colors changes subsequent weighted medians and the entire LUT.
            unsafe { order(slice.as_mut_ptr(), slice.len(), chosen.channel()) }
            let half = slice.iter().map(|e| u64::from(e.weight)).sum::<u64>() / 2;
            let mut cumulative = 0u64;
            let mut mid = chosen.start + 1;
            for (i, c) in slice[..slice.len() - 1].iter().enumerate() {
                cumulative += u64::from(c.weight);
                if cumulative >= half {
                    mid = chosen.start + i + 1;
                    break;
                }
            }
            boxes[pick] = ColorRange::new(&entries, chosen.start, mid);
            boxes.push(ColorRange::new(&entries, mid, chosen.end));
        }
        for (out, b) in self.colors.iter_mut().zip(boxes) {
            let mut sum = [0u64; 3];
            let mut total = 0u64;
            for entry in &entries[b.start..b.end] {
                let amount = u64::from(entry.weight);
                total += amount;
                for (i, n) in sum.iter_mut().enumerate() {
                    *n += u64::from(entry.color[i]) * amount;
                }
            }
            if total > 0 {
                *out = sum.map(|v| (v / total) as u8)
            }
        }
    }
    #[inline]
    fn lookup(&mut self, pixel: Rgb) -> u8 {
        let k = key(pixel);
        let cached = self.lut[k];
        if cached != TRANSPARENT {
            return cached;
        }
        let [r, g, b] = quantized(k).map(i32::from);
        let mut best = 0;
        let mut score = i32::MAX;
        for (i, shade) in self.colors[..255].iter().enumerate() {
            let red = r - i32::from(shade[0]);
            let green = g - i32::from(shade[1]);
            let blue = b - i32::from(shade[2]);
            let distance = red * red * 3 + green * green * 4 + blue * blue * 2;
            if distance < score {
                best = i as u8;
                score = distance;
                if score == 0 {
                    break;
                }
            }
        }
        self.lut[k] = best;
        best
    }
    fn map(&mut self, pixel: Rgb, x: usize, y: usize) -> u8 {
        let i = self.lookup(pixel);
        if difference(pixel, self.colors[usize::from(i)]) <= 14 {
            return i;
        }
        let offset = [[-5, 3], [5, -3]][y & 1][x & 1];
        self.lookup(pixel.map(|v| (i32::from(v) + offset).clamp(0, 255) as u8))
    }
}

#[derive(Default)]
struct Pending {
    left: usize,
    top: usize,
    width: usize,
    height: usize,
    delay: i32,
    delta: bool,
    local: bool,
    indices: Vec<u8>,
}
#[derive(Default)]
struct Dictionary {
    keys: Vec<i32>,
    values: Vec<u16>,
}

struct Lzw<'a> {
    sink: &'a mut Sink,
    block: [u8; 255],
    used: usize,
    bits: u32,
    count: u32,
}
impl Lzw<'_> {
    fn flush(&mut self) {
        if self.used == 0 {
            return;
        }
        self.sink.byte(self.used as u8);
        self.sink.append(&self.block[..self.used]);
        self.used = 0;
    }
    fn emit(&mut self, code: u16, width: u32) {
        self.bits |= u32::from(code) << self.count;
        self.count += width;
        while self.count >= 8 {
            self.block[self.used] = self.bits as u8;
            self.used += 1;
            self.bits >>= 8;
            self.count -= 8;
            if self.used == 255 {
                self.flush()
            }
        }
    }
}
impl Dictionary {
    fn encode(&mut self, indices: &[u8], sink: &mut Sink) {
        const CLEAR: u16 = 256;
        const END: u16 = 257;
        const MASK: usize = 8191;
        sink.byte(8);
        let mut stream = Lzw {
            sink,
            block: [0; 255],
            used: 0,
            bits: 0,
            count: 0,
        };
        self.keys.resize(MASK + 1, -1);
        self.keys.fill(-1);
        self.values.resize(MASK + 1, 0);
        let mut width = 9;
        let mut code = END + 1;
        stream.emit(CLEAR, width);
        if let Some((first, rest)) = indices.split_first() {
            let mut prefix = u16::from(*first);
            'input: for &value in rest {
                let key = (i32::from(prefix) << 8) | i32::from(value);
                let mut slot = ((usize::from(prefix) << 5) ^ usize::from(value)) & MASK;
                while self.keys[slot] != -1 {
                    if self.keys[slot] == key {
                        prefix = self.values[slot];
                        continue 'input;
                    }
                    slot = (slot + 1) & MASK;
                }
                stream.emit(prefix, width);
                if code < 4096 {
                    self.keys[slot] = key;
                    self.values[slot] = code;
                    if code == (1 << width) && width < 12 {
                        width += 1
                    }
                    code += 1;
                } else {
                    stream.emit(CLEAR, width);
                    self.keys.fill(-1);
                    width = 9;
                    code = END + 1;
                }
                prefix = u16::from(value);
            }
            stream.emit(prefix, width);
        }
        stream.emit(END, width);
        if stream.count > 0 {
            stream.block[stream.used] = stream.bits as u8;
            stream.used += 1
        }
        stream.flush();
        stream.sink.byte(0);
    }
}

pub struct Encoder {
    width: usize,
    height: usize,
    frames: i32,
    order: Order,
    global: Palette,
    local: Palette,
    histogram: Vec<u32>,
    previous: Vec<Rgb>,
    pending: Pending,
    dictionary: Dictionary,
    complete: bool,
}
impl Encoder {
    pub(crate) fn native(w: usize, h: usize) -> Self {
        unsafe extern "C" fn order(p: *mut Entry, n: usize, channel: u32) {
            std::slice::from_raw_parts_mut(p, n).sort_by_key(|e| e.color[channel as usize])
        }
        Self::new(w, h, order)
    }
    pub(crate) fn write_frame(
        &mut self,
        file: &mut std::io::BufWriter<std::fs::File>,
        frame: Option<(&[u8], i32)>,
    ) -> bool {
        unsafe extern "C" fn append(ctx: Raw, p: *const u8, n: usize) -> bool {
            use std::io::Write;
            (*(ctx as *mut std::io::BufWriter<std::fs::File>))
                .write_all(std::slice::from_raw_parts(p, n))
                .is_ok()
        }
        let mut sink = Sink::new(file as *mut _ as Raw, append);
        match frame {
            Some((bytes, delay)) => {
                bytes.len() == self.width * self.height * 4 && self.add(bytes, delay, &mut sink)
            }
            None => self.finish(&mut sink),
        }
    }
    fn new(w: usize, h: usize, order: Order) -> Self {
        Self {
            width: w,
            height: h,
            frames: 0,
            order,
            global: Palette::default(),
            local: Palette::default(),
            histogram: vec![0; TABLE],
            previous: vec![],
            pending: Pending::default(),
            dictionary: Dictionary::default(),
            complete: false,
        }
    }
    fn first(&mut self, data: &[u8], delay: i32, sink: &mut Sink) {
        let count = self.width * self.height;
        let stride = if count > 120000 { 2 } else { 1 };
        self.histogram.fill(0);
        for i in (0..count).step_by(stride) {
            self.histogram[key(rgb(data, i))] += 1
        }
        self.global.build(&self.histogram, self.order);
        sink.append(b"GIF89a");
        sink.int(self.width);
        sink.int(self.height);
        sink.append(&[0xf7, 255, 0]);
        sink.palette(&self.global);
        sink.append(b"\x21\xff\x0bNETSCAPE2.0\x03\x01\x00\x00\x00");
        self.previous.resize(count, [0; 3]);
        self.pending = Pending {
            width: self.width,
            height: self.height,
            delay,
            indices: vec![0; count],
            ..Default::default()
        };
        for y in 0..self.height {
            for x in 0..self.width {
                let i = y * self.width + x;
                let shade = self.global.map(rgb(data, i), x, y);
                self.pending.indices[i] = shade;
                self.previous[i] = self.global.colors[usize::from(shade)];
            }
        }
        self.frames += 1;
    }
    fn flush(&mut self, sink: &mut Sink) {
        let p = &self.pending;
        if p.indices.is_empty() {
            return;
        }
        sink.append(&[0x21, 0xf9, 4, if p.delta { 5 } else { 4 }]);
        sink.int(p.delay.clamp(2, 6000) as usize);
        sink.append(&[if p.delta { 255 } else { 0 }, 0, 0x2c]);
        for n in [p.left, p.top, p.width, p.height] {
            sink.int(n)
        }
        sink.byte(if p.local { 0x87 } else { 0 });
        if p.local {
            sink.palette(&self.local)
        }
        self.dictionary.encode(&p.indices, sink);
        self.pending.indices.clear();
    }
    fn add(&mut self, data: &[u8], delay: i32, sink: &mut Sink) -> bool {
        if self.complete || data.len() != self.width * self.height * 4 {
            return false;
        }
        let delay = delay.clamp(2, 500);
        if self.frames == 0 {
            self.first(data, delay, sink);
            return sink.flush();
        }
        let (mut x0, mut y0, mut x1, mut y1) = (self.width, self.height, 0, 0);
        let mut sum = 0u64;
        let mut count = 0usize;
        for y in 0..self.height {
            for x in 0..self.width {
                let i = y * self.width + x;
                let pixel = rgb(data, i);
                if difference(pixel, self.previous[i]) <= THRESHOLD {
                    continue;
                }
                x0 = x0.min(x);
                x1 = x1.max(x);
                y0 = y0.min(y);
                y1 = y1.max(y);
                count += 1;
                if count & 7 == 0 {
                    let global = self.global.lookup(pixel);
                    sum += difference(pixel, self.global.colors[usize::from(global)]) as u64;
                }
            }
        }
        if count == 0 {
            if self.pending.delay + delay <= 600 {
                self.pending.delay += delay
            }
            return true;
        }
        self.flush(sink);
        if !sink.ok {
            return false;
        }
        let local = count >= 256 && sum / ((count >> 3).max(1) as u64) > 26;
        if local {
            self.histogram.fill(0);
            let step = if count > 60_000 { 2 } else { 1 };
            let mut seen = 0;
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let i = y * self.width + x;
                    let pixel = rgb(data, i);
                    if difference(pixel, self.previous[i]) > THRESHOLD {
                        if seen % step == 0 {
                            self.histogram[key(pixel)] += 1
                        }
                        seen += 1;
                    }
                }
            }
            self.local.build(&self.histogram, self.order);
        }
        let table = if local {
            &mut self.local
        } else {
            &mut self.global
        };
        let p = &mut self.pending;
        p.left = x0;
        p.top = y0;
        p.width = x1 - x0 + 1;
        p.height = y1 - y0 + 1;
        p.delay = delay;
        p.delta = true;
        p.local = local;
        p.indices.resize(p.width * p.height, TRANSPARENT);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let i = y * self.width + x;
                let pixel = rgb(data, i);
                if difference(pixel, self.previous[i]) > THRESHOLD {
                    let shade = table.map(pixel, x, y);
                    p.indices[(y - y0) * p.width + x - x0] = shade;
                    self.previous[i] = table.colors[usize::from(shade)];
                }
            }
        }
        self.frames += 1;
        sink.flush()
    }
    fn finish(&mut self, sink: &mut Sink) -> bool {
        if self.frames == 0 || self.complete {
            return false;
        }
        self.complete = true;
        self.flush(sink);
        sink.byte(0x3b);
        sink.flush()
    }
}
#[no_mangle]
pub extern "C" fn mori_gif_create(width: i32, height: i32, order: Option<Order>) -> *mut Encoder {
    protect(|| {
        let Some(order) = order else {
            return null_mut();
        };
        if !(1..=4096).contains(&width) || !(1..=4096).contains(&height) {
            return null_mut();
        }
        Box::into_raw(Box::new(Encoder::new(
            width as usize,
            height as usize,
            order,
        )))
    })
}
#[no_mangle]
pub unsafe extern "C" fn mori_gif_destroy(encoder: *mut Encoder) {
    if !encoder.is_null() {
        drop(Box::from_raw(encoder))
    }
}
#[no_mangle]
pub unsafe extern "C" fn mori_gif_count(encoder: *const Encoder) -> i32 {
    encoder.as_ref().map_or(0, |e| e.frames)
}
#[no_mangle]
pub unsafe extern "C" fn mori_gif_frame(
    encoder: *mut Encoder,
    src: *const u8,
    len: usize,
    delay: i32,
    file: Raw,
    write: Option<Write>,
) -> bool {
    protect(|| {
        let (Some(e), Some(emit)) = (encoder.as_mut(), write) else {
            return false;
        };
        if src.is_null() || len != e.width * e.height * 4 || file.is_null() {
            return false;
        }
        e.add(
            std::slice::from_raw_parts(src, len),
            delay,
            &mut Sink::new(file, emit),
        )
    })
}
#[no_mangle]
pub unsafe extern "C" fn mori_gif_finish(
    encoder: *mut Encoder,
    file: Raw,
    write: Option<Write>,
) -> bool {
    protect(|| {
        let (Some(e), Some(emit)) = (encoder.as_mut(), write) else {
            return false;
        };
        if file.is_null() {
            return false;
        }
        e.finish(&mut Sink::new(file, emit))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    unsafe extern "C" fn sort(p: *mut Entry, n: usize, channel: u32) {
        std::slice::from_raw_parts_mut(p, n).sort_by_key(|e| e.color[channel as usize]);
    }
    unsafe extern "C" fn append(ctx: Raw, p: *const u8, n: usize) -> bool {
        (*(ctx as *mut Vec<u8>)).extend_from_slice(std::slice::from_raw_parts(p, n));
        true
    }
    #[test]
    fn streaming_merges_still_frames_and_finishes_once() {
        let mut bytes = Vec::<u8>::new();
        let out = &mut bytes as *mut Vec<u8> as Raw;
        let mut e = Encoder::new(20, 20, sort);
        let mut src = vec![255; 1600];
        for _ in 0..3 {
            assert!(e.add(&src, 8, &mut Sink::new(out, append)));
        }
        assert_eq!(e.frames, 1);
        assert_eq!(e.pending.delay, 24);
        src[132..135].fill(0);
        assert!(e.add(&src, 9, &mut Sink::new(out, append)));
        assert_eq!(e.pending.width, 1);
        assert_eq!(e.pending.height, 1);
        assert_eq!(e.frames, 2);
        assert!(e.finish(&mut Sink::new(out, append)));
        assert!(!e.finish(&mut Sink::new(out, append)));
        assert!(bytes.starts_with(b"GIF89a"));
        assert_eq!(bytes.last(), Some(&0x3b));
    }
}
