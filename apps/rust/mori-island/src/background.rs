//! Shared taskbar panel wallpapers. A panorama is generated once, and
//! subsequent frames sample directly into the Win32 or texture lease.
//! Keep the MBG v1 and v2 on-disk formats interoperable with earlier builds.

use std::{
    ffi::OsString,
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
};

const MAX_BYTES: usize = 12 * 1024 * 1024;
const MAX_FRAMES: usize = 60;
const FILE_NAME: &str = "island-background.bin";
const CLASSIC: u8 = 0;
const AURORA: u8 = 1;
const DUSK: u8 = 2;
const CUSTOM: u8 = 3;
const HEADER: [u8; 4] = [b'M', b'B', b'G', 2];
const MAX_SIZE: usize = 1536;

struct Format {
    width: usize,
    height: usize,
    stride: usize,
    count: usize,
}
fn number(p: &[u8]) -> usize {
    u32::from_le_bytes([p[0], p[1], p[2], p[3]]) as usize
}
fn custom(bytes: &[u8]) -> Option<Format> {
    if !(9..=MAX_BYTES).contains(&bytes.len()) {
        return None;
    }
    let width = number(bytes);
    let height = number(&bytes[4..]);
    if !(1..=1024).contains(&width) || !(1..=1024).contains(&height) {
        return None;
    }
    let stride = 4 + 4 * width * height;
    let count = (bytes.len() - 8) / stride;
    if (bytes.len() - 8) % stride != 0 || count > MAX_FRAMES {
        return None;
    }
    if bytes[8..]
        .chunks_exact(stride)
        .any(|frame| !(20..=60000).contains(&number(frame)))
    {
        return None;
    }
    Some(Format {
        width,
        height,
        stride,
        count,
    })
}
fn valid(style: u8, data: &[u8]) -> bool {
    match style {
        CLASSIC | AURORA | DUSK => data.is_empty(),
        CUSTOM => custom(data).is_some(),
        _ => false,
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub struct BackgroundSetting {
    pub kind: u8,
    modified: Option<std::time::SystemTime>,
}
impl BackgroundSetting {
    pub fn read(dir: &Path) -> Self {
        let Ok(mut file) = OpenOptions::new()
            .read(true)
            .share_mode(5)
            .open(dir.join(FILE_NAME))
        else {
            return Self::default();
        };
        let mut header = [0; 5];
        if file.read_exact(&mut header).is_err()
            || header[..3] != HEADER[..3]
            || !matches!(header[3], 1 | 2)
            || !matches!(header[4], AURORA | DUSK | CUSTOM)
        {
            return Self::default();
        }
        Self {
            kind: header[4],
            modified: file.metadata().and_then(|m| m.modified()).ok(),
        }
    }
    /// The settings gallery can keep the original frames when a user
    /// switches away from a single-image v1 or v2 installation.
    pub fn custom_frames(dir: &Path) -> Option<Vec<u8>> {
        let (kind, frames) = read_frames(dir)?;
        (kind == CUSTOM && custom(&frames).is_some()).then_some(frames)
    }
    pub fn valid_custom(frames: &[u8]) -> bool {
        custom(frames).is_some()
    }
    pub fn save(dir: &Path, kind: u8, data: &[u8]) -> bool {
        save(dir, kind, data)
    }
}

pub struct Background {
    style: u8,
    brightness: u8,
    width: usize,
    height: usize,
    pixels: Vec<u8>,
    ends: Vec<u32>,
}

// Map premultiplied custom artwork onto the dark panel in one pass. A hard
// luma ceiling maps entire skies and faces to one grey. This curve is
// strictly increasing all the way to white, and identical across GIF frames.
// One gain for all three channels preserves hue. Do this once on the loader,
// never in the per-frame pan / resize loop.
fn panel_color(pixel: &[u8]) -> [u8; 4] {
    let channel = |n: usize| f32::from(pixel[n].min(pixel[3]));
    let (r, g, b) = (channel(0), channel(1), channel(2));
    let energy = (54. * r * r + 183. * g * g + 19. * b * b) / 256.;
    let shadow = 1. - energy.sqrt() / 255.;
    // Leave headroom for the slider. The final mix with the opaque panel
    // happens below, after interpolation, using its existing row weight.
    let gain = 0.50 + 0.60 * shadow * shadow;
    [
        (2.5 + r * gain) as u8,
        (4.5 + g * gain) as u8,
        (6.5 + b * gain) as u8,
        255,
    ]
}
impl Background {
    fn new(style: u8, frames: &[u8]) -> Option<Self> {
        match style {
            AURORA | DUSK if frames.is_empty() => {
                let width = 960;
                let height = 448;
                let mut data = Self {
                    style,
                    brightness: 50,
                    width,
                    height,
                    pixels: vec![0; 4 * width * height],
                    ends: Vec::new(),
                };
                data.generate(style == DUSK);
                Some(data)
            }
            CUSTOM => {
                let Format {
                    width,
                    height,
                    stride,
                    count,
                } = custom(frames)?;
                let mut ends = Vec::with_capacity(count);
                let mut pixels = Vec::with_capacity(count * (stride - 4));
                let mut elapsed = 0;
                for frame in frames[8..].chunks_exact(stride) {
                    elapsed += number(frame) as u32;
                    ends.push(elapsed);
                    for pixel in frame[4..].chunks_exact(4) {
                        pixels.extend_from_slice(&panel_color(pixel));
                    }
                }
                Some(Self {
                    style,
                    brightness: 50,
                    width,
                    height,
                    pixels,
                    ends,
                })
            }
            _ => None,
        }
    }

    pub fn load(dir: &Path) -> Option<Self> {
        let (kind, frames) = read_frames(dir)?;
        Self::new(kind, &frames)
    }
}

fn read_frames(dir: &Path) -> Option<(u8, Vec<u8>)> {
    // Match FILE_SHARE_READ | FILE_SHARE_DELETE and reject overlarge input
    // before allocating. The same handle supplies metadata and all bytes.
    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(5)
        .open(dir.join(FILE_NAME))
        .ok()?;
    let n = usize::try_from(file.metadata().ok()?.len()).ok()?;
    if !(5..=MAX_BYTES + 5).contains(&n) {
        return None;
    }
    let mut header = [0; 5];
    file.read_exact(&mut header).ok()?;
    if header[..3] != HEADER[..3] || !matches!(header[3], 1 | 2) || header[4] > CUSTOM {
        return None;
    }
    let mut frames = Vec::with_capacity(n + 3);
    if header[3] == 1 && header[4] == CUSTOM {
        frames.extend_from_slice(&256u32.to_le_bytes());
        frames.extend_from_slice(&64u32.to_le_bytes());
    }
    let from = frames.len();
    frames.resize(from + n - 5, 0);
    file.read_exact(&mut frames[from..]).ok()?;
    Some((header[4], frames))
}

impl Background {
    // A resumed clock starts at the previous elapsed time. Do not synthesize
    // intermediate frames after a slow desktop composition or during a pause.
    pub fn advance(&self, current: &mut u64, next: u64) -> bool {
        if next.saturating_sub(*current) < 12
            && (self.ends.len() < 2 || self.frame(*current) == self.frame(next))
        {
            return false;
        }
        let before = *current;
        *current = next;
        self.ends.len() < 2 || self.frame(before) != self.frame(next)
    }
    /// None denotes a continuously panning image. A GIF holds its current
    /// frame until this exact offset in the loop, even after a missed frame.
    pub fn frame_wait(&self, ms: u64) -> Option<u32> {
        if self.ends.len() < 2 {
            return None;
        }
        let time = (ms % u64::from(*self.ends.last()?)) as u32;
        let next = self.ends.partition_point(|end| *end <= time);
        Some(*self.ends.get(next)? - time)
    }
    fn frame(&self, ms: u64) -> usize {
        if self.ends.len() < 2 {
            return 0;
        }
        let time = (ms % u64::from(self.ends[self.ends.len() - 1])) as u32;
        self.ends.partition_point(|&end| end <= time)
    }
}

fn save(dir: &Path, style: u8, frames: &[u8]) -> bool {
    if !valid(style, frames) || (!dir.is_dir() && fs::create_dir(dir).is_err()) {
        return false;
    }
    let path = dir.join(FILE_NAME);
    let temp = dir.join(format!("{FILE_NAME}.{}.tmp", std::process::id()));
    let Ok(mut f) = OpenOptions::new()
        .create_new(true)
        .write(true)
        .share_mode(0)
        .open(&temp)
    else {
        return false;
    };
    let wrote = f
        .write_all(&HEADER)
        .and_then(|_| f.write_all(&[style]))
        .and_then(|_| f.write_all(frames))
        .is_ok();
    drop(f);
    if wrote && fs::rename(&temp, path).is_ok() {
        return true;
    }
    let _ = fs::remove_file(temp);
    false
}

type Rgb = [f32; 3];
fn mix(mut base: Rgb, other: Rgb, f: f32) -> Rgb {
    let f = f.clamp(0., 1.);
    for c in 0..3 {
        base[c] += (other[c] - base[c]) * f;
    }
    base
}
fn noise(x: u32, y: u32) -> f32 {
    let mut n = x
        .wrapping_mul(0x45d9f3b)
        .wrapping_add(y.wrapping_mul(0x27d4eb2d));
    n = (n ^ (n >> 16)).wrapping_mul(0x45d9f3b);
    n = (n ^ (n >> 16)).wrapping_mul(0x45d9f3b);
    ((n ^ (n >> 16)) & 65535) as f32 / 65535.
}
fn terrain(x: f32, layer: u32) -> f32 {
    let mut total = 0.;
    for i in 0..8 {
        let t = x * (4u32 << i) as f32;
        let cell = t as u32;
        let fraction = t - cell as f32;
        let seed = layer * 10 + i;
        let v = noise(cell, seed) * (1. - fraction) + noise(cell + 1, seed) * fraction;
        total += (v - 0.5) * (0.42 / (1u32 << i) as f32);
    }
    total
}

impl Background {
    fn generate(&mut self, dusk: bool) {
        let (zenith, horizon, foreground, rock) = if dusk {
            (
                [24., 19., 55.],
                [152., 67., 51.],
                [22., 14., 36.],
                [112., 55., 85.],
            )
        } else {
            (
                [8., 15., 43.],
                [29., 87., 109.],
                [8., 21., 37.],
                [33., 78., 109.],
            )
        };
        let w = self.width as f32;
        let h = self.height as f32;
        for x in 0..self.width {
            let u = x as f32 / w;
            let crest = 0.34 + 0.14 * (u * 13. + 0.3).sin() + 0.038 * (u * 31.).cos();
            let curtain = 0.65 + 0.18 * (u * 9.).sin() + 0.17 * noise(x as u32, 17);
            let mut ridges = [0f32; 4];
            for (i, height) in ridges.iter_mut().enumerate() {
                *height = 0.57
                    + 0.088 * i as f32
                    + terrain(u, i as u32) * 0.72
                    + 0.06 * (u * 16. + i as f32 * 1.6).sin();
            }
            for y in 0..self.height {
                let v = y as f32 / h;
                let grain = noise(x as u32, y as u32);
                let mut color = mix(zenith, horizon, v * 1.52);
                if dusk {
                    let dx = (u - 0.69) * w / h;
                    let dy = v - 0.43;
                    let distance = (dx * dx + dy * dy).sqrt();
                    color = mix(
                        color,
                        [202., 110., 60.],
                        0.59 / (1. + distance * distance * 30.),
                    );
                    let veil = 0.5 + 0.5 * (62. * v + (10. * u).sin() + u * 3.).sin();
                    color = mix(color, [83., 42., 95.], 0.34 * veil * (1. - v));
                    color = mix(color, [183., 116., 87.], (0.072 - distance) * 420.);
                } else {
                    let d = v - crest;
                    let arc = curtain / (1. + d * d * if d < 0. { 22. } else { 320. });
                    let band = 1. / (1. + (d - 0.05) * (d - 0.05) * 1100.);
                    color = mix(color, [7., 133., 113.], arc);
                    color = mix(
                        color,
                        [83., 58., 147.],
                        band * 0.47 + 0.17 * (9. * u).sin() + 0.12,
                    );
                    if grain > 0.9983 {
                        color = mix(
                            color,
                            [195., 227., 255.],
                            0.2 + 0.33 * noise(y as u32, x as u32),
                        );
                    }
                }
                for (i, height) in ridges.iter().enumerate() {
                    let d = v - *height;
                    if d < -0.003 {
                        continue;
                    }
                    let depth = 0.28 + 0.2 * i as f32 + 0.45 * d;
                    let ridge = mix(rock, foreground, depth);
                    color = mix(color, ridge, 0.5 + d * h);
                }
                let index = 4 * (y * self.width + x);
                for c in 0..3 {
                    // The built-ins have authored peaks. A fixed exposure retains
                    // the sun against the horizon without flattening both.
                    let gain = if dusk { 0.76 } else { 0.78 };
                    self.pixels[index + c] =
                        (color[c] * gain + grain * 2. - 1.).clamp(0., 255.) as u8;
                }
                self.pixels[index + 3] = 255;
            }
        }
    }
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Plan {
    frame: usize,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    crop_w: f64,
    crop_h: f64,
}
const _: () = assert!(std::mem::size_of::<Plan>() == 40);

#[derive(Clone, Copy, Default)]
struct Tap {
    a: usize,
    b: usize,
    t: u64,
}
impl Tap {
    fn at(pos: i32, extent: usize) -> Self {
        let last = extent - 1;
        let value = pos.clamp(0, (last * 256) as i32) as usize;
        let a = value / 256;
        Self {
            a,
            b: (a + 1).min(last),
            t: (value % 256) as u64,
        }
    }
    #[inline(always)]
    fn sample(self, row: &[[u8; 4]]) -> u64 {
        blend(channels(row[self.a]), channels(row[self.b]), self.t)
    }
}

const LANES: u64 = 0x00ff00ff00ff00ff;
#[inline(always)]
fn channels(pixel: [u8; 4]) -> u64 {
    let v = u64::from(u32::from_le_bytes(pixel));
    (v | (v << 24)) & LANES
}
#[inline(always)]
fn blend(a: u64, b: u64, t: u64) -> u64 {
    ((a * (256 - t) + b * t + 0x0080008000800080) >> 8) & LANES
}

impl Background {
    pub fn set_brightness(&mut self, percent: u8) {
        self.brightness = percent.min(100);
    }

    fn mix_weight(&self) -> f32 {
        if self.style == CUSTOM {
            // 0 keeps a hint of the picture, 50 is the normal exposure.
            // The highest setting still leaves contrast for white controls.
            48. + 1.94 * f32::from(self.brightness)
        } else {
            235.
        }
    }

    pub fn sample<'a>(
        &self,
        w: i32,
        h: i32,
        ms: u64,
        buffer: &'a mut Vec<u8>,
    ) -> Option<crate::panel::Image<'a>> {
        let plan = self.plan(w, h, ms);
        buffer.resize((plan.width * plan.height * 4) as usize, 0);
        self.render(&plan, false, buffer)
            .then_some(crate::panel::Image {
                width: plan.width as u32,
                height: plan.height as u32,
                pixels: buffer,
            })
    }

    fn plan(&self, w: i32, h: i32, ms: u64) -> Plan {
        if w <= 0 || h <= 0 {
            return Plan::default();
        }
        let movie = self.ends.len() > 1;
        let phase = (ms % 30000) as f64 * std::f64::consts::TAU / 30000.;
        let w = f64::from(w);
        let h = f64::from(h);
        let fit =
            (self.width as f64 / w).min(self.height as f64 / h) * if movie { 1. } else { 0.88 };
        let crop_w = w * fit;
        let crop_h = h * fit;
        let pan_x = if movie { 0.5 } else { 0.5 + 0.34 * phase.sin() };
        let pan_y = if movie { 0.5 } else { 0.5 + 0.16 * phase.cos() };
        let x = ((self.width as f64 - crop_w) * pan_x * 256.).round() as i32;
        let y = ((self.height as f64 - crop_h) * pan_y * 256.).round() as i32;
        let limit = (MAX_SIZE as f64 / w.max(h)).min(1.);
        let width = ((w * limit).round() as i32).max(1);
        let height = ((h * limit).round() as i32).max(1);
        Plan {
            frame: self.frame(ms),
            x,
            y,
            width,
            height,
            crop_w,
            crop_h,
        }
    }
    fn render(&self, p: &Plan, rgba: bool, dst: &mut [u8]) -> bool {
        let w = p.width as usize;
        let h = p.height as usize;
        if !(1..=MAX_SIZE).contains(&w) || !(1..=MAX_SIZE).contains(&h) || dst.len() != w * h * 4 {
            return false;
        }
        if p.frame >= self.ends.len().max(1)
            || p.crop_w > 1024.001
            || p.crop_h > 1024.001
            || !(0..=262144).contains(&p.x)
            || !(0..=262144).contains(&p.y)
        {
            return false;
        }
        let mut columns = [Tap::default(); MAX_SIZE];
        for (col, tap) in columns[..w].iter_mut().enumerate() {
            *tap = Tap::at(
                p.x + ((col as f64 + 0.5) * p.crop_w * 256. / w as f64).round() as i32 - 128,
                self.width,
            );
        }
        let base = channels([12, 14, 19, 255]);
        let weight = self.mix_weight();
        let start = 4 * p.frame * self.height * self.width;
        let (source, _) = self.pixels[start..].as_chunks::<4>();
        for (row, line) in dst.chunks_exact_mut(4 * w).enumerate() {
            let vertical = Tap::at(
                p.y + ((row as f64 + 0.5) * p.crop_h * 256. / h as f64).round() as i32 - 128,
                self.height,
            );
            let a = &source[vertical.a * self.width..][..self.width];
            let b = &source[vertical.b * self.width..][..self.width];
            let v = row as f32 / h as f32;
            // Ease into the same neutral base as the taskbar shoulder.
            let fade = crate::motion::smooth((v - 0.72) / 0.28);
            let gain = (weight * (1. - fade)) as u64;
            for (tap, pixel) in columns[..w].iter().zip(line.as_chunks_mut::<4>().0) {
                let color = blend(tap.sample(a), tap.sample(b), vertical.t);
                let packed = blend(base, color, gain);
                let red = packed as u8;
                let green = (packed >> 32) as u8;
                let blue = (packed >> 16) as u8;
                *pixel = if rgba {
                    [red, green, blue, 255]
                } else {
                    [blue, green, red, 255]
                };
            }
        }
        true
    }
}

fn into_ptr(bg: Option<Background>) -> *mut Background {
    bg.map_or(std::ptr::null_mut(), |v| Box::into_raw(Box::new(v)))
}
unsafe fn bytes<'a>(ptr: *const u8, len: usize) -> Option<&'a [u8]> {
    if len == 0 {
        return Some(&[]);
    }
    if ptr.is_null() || len > MAX_BYTES {
        return None;
    }
    Some(unsafe { std::slice::from_raw_parts(ptr, len) })
}
unsafe fn path(ptr: *const u16, len: usize) -> Option<PathBuf> {
    if ptr.is_null() || !ptr.is_aligned() || len == 0 || len > 32767 {
        return None;
    }
    let s = unsafe { std::slice::from_raw_parts(ptr, len) };
    if s.contains(&0) {
        return None;
    }
    Some(OsString::from_wide(s).into())
}

/// # Safety
/// Frames borrows len bytes only for this call. Null is allowed for len=0.
#[no_mangle]
pub unsafe extern "C" fn mori_island_background_valid(
    style: u8,
    frames: *const u8,
    len: usize,
) -> bool {
    unsafe { bytes(frames, len) }.is_some_and(|data| valid(style, data))
}

/// # Safety
/// As for background_valid. The returned pointer must be dropped exactly
/// once with mori_island_background_drop, unless it is null (classic).
#[no_mangle]
pub unsafe extern "C" fn mori_island_background_create(
    style: u8,
    frames: *const u8,
    len: usize,
) -> *mut Background {
    into_ptr(unsafe { bytes(frames, len) }.and_then(|d| Background::new(style, d)))
}

/// # Safety
/// dir holds n UTF-16 code units. The caller owns the result as for create.
#[no_mangle]
pub unsafe extern "C" fn mori_island_background_load(dir: *const u16, n: usize) -> *mut Background {
    into_ptr(unsafe { path(dir, n) }.and_then(|d| Background::load(&d)))
}

/// # Safety
/// dir and frames are live, borrowed buffers as in load and create.
#[no_mangle]
pub unsafe extern "C" fn mori_island_background_save(
    dir: *const u16,
    n: usize,
    style: u8,
    frames: *const u8,
    len: usize,
) -> bool {
    let Some(dir) = (unsafe { path(dir, n) }) else {
        return false;
    };
    unsafe { bytes(frames, len) }.is_some_and(|data| save(&dir, style, data))
}

/// # Safety
/// Called only on a pointer returned by create or load, after all uses end.
#[no_mangle]
pub unsafe extern "C" fn mori_island_background_drop(owner: *mut Background) {
    if !owner.is_null() {
        drop(unsafe { Box::from_raw(owner) })
    }
}
#[no_mangle]
pub extern "C" fn mori_island_background_kind(b: &Background) -> u8 {
    b.style
}
#[no_mangle]
pub extern "C" fn mori_island_background_movie(b: &Background) -> bool {
    b.ends.len() > 1
}
#[no_mangle]
pub extern "C" fn mori_island_background_frame(b: &Background, ms: u64) -> usize {
    b.frame(ms)
}
#[no_mangle]
pub extern "C" fn mori_island_background_advance(
    b: &Background,
    current: &mut u64,
    next: u64,
) -> bool {
    b.advance(current, next)
}
#[no_mangle]
pub extern "C" fn mori_island_background_plan(
    b: &Background,
    w: i32,
    h: i32,
    ms: u64,
    out: &mut Plan,
) {
    *out = b.plan(w, h, ms);
}

/// # Safety
/// dst is an exclusively held buffer of len bytes. p came from
/// mori_island_background_plan on this same immutable panorama.
#[no_mangle]
pub unsafe extern "C" fn mori_island_background_draw(
    b: &Background,
    p: &Plan,
    rgba: bool,
    dst: *mut u8,
    len: usize,
) -> bool {
    if dst.is_null() || len > 4 * MAX_SIZE * MAX_SIZE {
        return false;
    }
    b.render(p, rgba, unsafe { std::slice::from_raw_parts_mut(dst, len) })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn backgrounds_preserve_shadow_detail_and_roll_off_highlights() {
        let shades: Vec<_> = (0..=255).map(|v| panel_color(&[v, v, v, 255])[1]).collect();
        assert!(shades.windows(2).all(|w| w[0] <= w[1]));
        assert!(shades[48] >= shades[0] + 15);
        assert!(shades[255] >= shades[110] + 25);
        assert_eq!(panel_color(&[255, 255, 255, 0]), [2, 4, 6, 255]);
        for original in [
            [255, 255, 255, 255],
            [220, 168, 60, 255],
            [0, 255, 0, 255],
            [255, 0, 48, 255],
        ] {
            let mut data = vec![1, 0, 0, 0, 1, 0, 0, 0, 80, 0, 0, 0];
            data.extend(original);
            let mut bg = Background::new(CUSTOM, &data).unwrap();
            let mut sample = [0; 4];
            let plan = bg.plan(1, 1, 0);
            assert!(bg.render(&plan, true, &mut sample));
            let rms = |p: [u8; 4]| {
                (0.2126 * (p[0] as f32).powi(2)
                    + 0.7152 * (p[1] as f32).powi(2)
                    + 0.0722 * (p[2] as f32).powi(2))
                .sqrt()
            };
            assert!(rms(sample) <= 84. && rms(sample) < rms(original));
            assert_eq!(sample[3], 255);
            let normal = rms(sample);
            bg.set_brightness(0);
            assert!(bg.render(&plan, true, &mut sample) && rms(sample) < normal);
            bg.set_brightness(100);
            assert!(
                bg.render(&plan, true, &mut sample) && rms(sample) > normal && rms(sample) <= 128.
            );
        }
    }
    #[test]
    fn source_order_and_custom_time_do_not_drift() {
        let frames = [
            1, 0, 0, 0, 1, 0, 0, 0, 80, 0, 0, 0, 250, 60, 12, 255, 190, 0, 0, 0, 24, 120, 250, 255,
        ];
        let bg = Background::new(CUSTOM, &frames).unwrap();
        assert_eq!(
            [bg.frame(0), bg.frame(79), bg.frame(80), bg.frame(270)],
            [0, 0, 1, 0]
        );
        let mut rgba = [0; 4];
        let mut bgra = [0; 4];
        for ms in [0, 80, 192, 269, 270] {
            let p = bg.plan(1, 1, ms);
            assert!(bg.render(&p, true, &mut rgba));
            assert!(bg.render(&p, false, &mut bgra));
            assert_eq!(rgba, [bgra[2], bgra[1], bgra[0], 255]);
            assert_eq!(rgba[0] > rgba[2], bg.frame(ms) == 0);
        }
        let mut elapsed = 0;
        assert!(!bg.advance(&mut elapsed, 8));
        assert_eq!(elapsed, 0);
        assert!(!bg.advance(&mut elapsed, 63));
        assert_eq!(elapsed, 63);
        assert!(bg.advance(&mut elapsed, 80));
        assert!(!bg.advance(&mut elapsed, 190));
        assert!(bg.advance(&mut elapsed, 270));
        assert_eq!(elapsed, 270);
        assert_eq!(bg.frame_wait(0), Some(80));
        assert_eq!(bg.frame_wait(79), Some(1));
        assert_eq!(bg.frame_wait(80), Some(190));
        assert_eq!(bg.frame_wait(270 * 4000 + 269), Some(1));
        elapsed = 79;
        assert!(bg.advance(&mut elapsed, 80));
        assert_eq!(elapsed, 80);
        let still = Background::new(CUSTOM, &frames[..16]).unwrap();
        assert_eq!(still.frame_wait(0), None);
        assert!(!valid(CUSTOM, &frames[..23]));
        assert!(!valid(AURORA, &frames));
    }
}
