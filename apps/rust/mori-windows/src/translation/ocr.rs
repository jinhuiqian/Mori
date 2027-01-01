//! CPU path for the same PP-OCRv6 exports as the Windows host. All pixels
//! are local to one user-requested crop. No per-image disk cache.
use super::{
    executable,
    ort::{Runtime, Session},
    verify, Result,
};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
const BAD: &str = "图片识别失败，请缩小选区。";
const PACK: &str = "本地文字识别组件缺失或版本不匹配。";
const TILES: (usize, usize) = (1536, 896);
const OVERLAP: usize = 128;
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Line {
    pub text: String,
    #[serde(default)]
    pub keep: bool,
    pub score: f32,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
#[derive(Clone, Copy)]
struct Region {
    cx: f32,
    cy: f32,
    w: f32,
    h: f32,
    cos: f32,
    sin: f32,
}
impl Region {
    fn flat(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self {
            cx: x + w * 0.5,
            cy: y + h * 0.5,
            w,
            h,
            cos: 1.,
            sin: 0.,
        }
    }
    fn width(self) -> usize {
        (48. * self.w / self.h).ceil().clamp(32., 3200.) as usize
    }
    fn bounds(self) -> [f32; 4] {
        let w = self.w * self.cos.abs() + self.h * self.sin.abs();
        let h = self.h * self.cos.abs() + self.w * self.sin.abs();
        [self.cx - 0.5 * w, self.cy - 0.5 * h, w, h]
    }
}
pub fn formatted(lines: &[Line]) -> String {
    let mut out = String::new();
    let mut prior: Option<&Line> = None;
    for l in lines {
        if let Some(prev) = prior {
            if (l.y - prev.y).abs() < l.h.min(prev.h) * 0.45 {
                out.push(if l.x - prev.x - prev.w > l.h {
                    '\t'
                } else {
                    ' '
                })
            } else {
                out.push('\n')
            }
        }
        out.push_str(&l.text);
        prior = Some(l)
    }
    out
}
// Join wrapped lines only when their alignment, height and vertical gap agree.
// Never merge columns, headings, separate paragraphs or list bullets.
pub fn paragraphs(lines: Vec<Line>) -> Vec<Line> {
    fn list_item(text: &str) -> bool {
        let s = text.trim_start();
        if s.starts_with(['-', '•', '·', '‣', '▪', '●', '◦', '☐', '✓', '✔', '□'])
        {
            return true;
        }
        let s = s.strip_prefix(['(', '（']).unwrap_or(s);
        let n = s.bytes().take_while(u8::is_ascii_digit).count();
        if !(1..=3).contains(&n) {
            return false;
        }
        let rest = &s[n..];
        rest.starts_with([')', '）', '、'])
            || rest
                .strip_prefix('.')
                .is_some_and(|r| r.starts_with(char::is_whitespace))
    }
    let mut result: Vec<Line> = vec![];
    let mut previous: Option<Line> = None;
    for line in lines {
        if let (Some(last), Some(p)) = (result.last_mut(), previous.as_ref()) {
            let h = p.h.min(line.h);
            let gap = line.y - p.y - p.h;
            if (line.x - last.x).abs() <= h * 0.75
                && p.h.max(line.h) < h * 1.28
                && gap >= -h * 0.34
                && gap <= h * 0.45
                && p.w > h * 5.
                && !p
                    .text
                    .ends_with(['.', '。', '?', '？', '!', '！', ':', '：'])
                && !list_item(&line.text)
                && last.text.len() + line.text.len() < 1200
            {
                if last.text.ends_with('-')
                    && line.text.starts_with(|c: char| c.is_ascii_lowercase())
                {
                    // Printed compounds use a real hyphen, while a word
                    // divided only to fit a line needs joining.
                    let continuation = line
                        .text
                        .split(|c: char| !c.is_ascii_alphabetic())
                        .next()
                        .unwrap_or_default();
                    if !matches!(
                        continuation,
                        "based"
                            | "related"
                            | "specific"
                            | "level"
                            | "only"
                            | "enabled"
                            | "time"
                            | "term"
                            | "factor"
                            | "free"
                            | "ready"
                            | "to"
                            | "of"
                    ) {
                        last.text.pop();
                    }
                } else if !last
                    .text
                    .ends_with(|c: char| ('\u{3400}'..='\u{9fff}').contains(&c))
                {
                    last.text.push(' ')
                }
                last.text.push_str(&line.text);
                let left = last.x.min(line.x);
                last.w = (last.x + last.w).max(line.x + line.w) - left;
                last.x = left;
                last.h = line.y + line.h - last.y;
                previous = Some(line);
                continue;
            }
        }
        previous = Some(line.clone());
        result.push(line)
    }
    result
}
#[cfg(test)]
#[test]
fn wrapped_ocr_keeps_compounds_and_separates_numbered_steps() {
    let row = |text: &str, y: f32| Line {
        text: text.into(),
        x: 0.,
        y,
        w: 210.,
        h: 18.,
        score: 1.,
        keep: false,
    };
    let merged = paragraphs(vec![
        row("Choose a subscription-", 0.),
        row("based plan", 21.),
        row("1. Open the docu-", 42.),
        row("ment", 63.),
        row("2. Review", 84.),
        row("（3）确认内容", 105.),
    ]);
    assert_eq!(
        merged.iter().map(|v| v.text.as_str()).collect::<Vec<_>>(),
        [
            "Choose a subscription-based plan",
            "1. Open the document",
            "2. Review",
            "（3）确认内容"
        ]
    );
}
#[cfg(test)]
#[test]
#[ignore = "requires the pinned local PP-OCRv6 pack"]
fn pinned_ocr_fixture() {
    use crate::graphics::{r, Buffer, Canvas};
    use windows_sys::Win32::Graphics::Gdi::*;
    let (w, h) = (620, 186);
    let mut canvas = Canvas::new(w, h, 1., &crate::data::fonts()).unwrap();
    canvas.start(0xffffff);
    for (i, (name, size)) in [
        ("Project notes", 29.),
        ("Please open the document.", 22.),
        ("会议时间 10:30", 22.),
    ]
    .into_iter()
    .enumerate()
    {
        canvas.text(
            r(26., 18. + i as f32 * 50., 540., 48.),
            name,
            size,
            500,
            0x1a2030,
        );
    }
    assert!(canvas.finish());
    let mut raw = unsafe { Buffer::alloc(w, h).unwrap() };
    unsafe { assert_ne!(BitBlt(raw.dc, 0, 0, w, h, canvas.dc(), 0, 0, SRCCOPY), 0) }
    let bgra = raw.pixels();
    if let Some(dir) = std::env::var_os("MORI_DESKTOP_TEST_FRAMES") {
        std::fs::write(PathBuf::from(dir).join("ocr-test.bgra"), &*bgra).unwrap()
    }
    let reader = Reader::open().unwrap();
    let lines = reader.read(bgra, w as usize, h as usize).unwrap();
    let result = lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    println!("{result}");
    assert!(
        result.contains("Project")
            && result.contains("document")
            && result.contains("会议")
            && result.contains("10:30")
    );
}
struct Bitmap<'a> {
    pixels: &'a [u8],
    w: usize,
    h: usize,
}
impl Bitmap<'_> {
    fn sample(&self, region: Region, w: usize, h: usize) -> Vec<u8> {
        let mut result = vec![0; w * h * 3];
        let xstep = region.w / w as f32;
        let ystep = region.h / h as f32;
        for j in 0..h {
            let dy = (j as f32 + 0.5) * ystep - region.h * 0.5;
            for i in 0..w {
                let dx = (i as f32 + 0.5) * xstep - region.w * 0.5;
                let x = (region.cx - 0.5 + dx * region.cos - dy * region.sin)
                    .clamp(0., (self.w - 1) as f32);
                let y = (region.cy - 0.5 + dx * region.sin + dy * region.cos)
                    .clamp(0., (self.h - 1) as f32);
                let at = (y as usize * self.w + x as usize) * 4;
                let right = usize::from(x as usize + 1 < self.w) * 4;
                let below = usize::from(y as usize + 1 < self.h) * self.w * 4;
                let (fx, fy) = (x.fract(), y.fract());
                for k in 0..3 {
                    let row = |o: usize| {
                        self.pixels[at + o + k] as f32 * (1. - fx)
                            + self.pixels[at + o + right + k] as f32 * fx
                    };
                    result[(j * w + i) * 3 + k] =
                        (row(0) * (1. - fy) + row(below) * fy + 0.5) as u8;
                }
            }
        }
        result
    }
    fn tensor(
        &self,
        r: Region,
        w: usize,
        h: usize,
        pitch: usize,
        detect: bool,
        out: &mut [f32],
    ) -> Result<()> {
        let bgr = self.sample(r, w, h);
        let status = unsafe {
            mori_core::mori_ocr_pixels(
                bgr.as_ptr(),
                (w * 3) as i32,
                w as i32,
                h as i32,
                pitch as i32,
                detect as i32,
                out.as_mut_ptr(),
                out.len() as i32,
            )
        };
        if status == 0 {
            Ok(())
        } else {
            Err(BAD)
        }
    }
}
type Pt = (i32, i32);
fn cross(a: Pt, b: Pt, c: Pt) -> i64 {
    (b.0 - a.0) as i64 * (c.1 - a.1) as i64 - (b.1 - a.1) as i64 * (c.0 - a.0) as i64
}
// Each row contributes at most two extrema, sufficient for the convex hull.
fn rectangle(points: &mut Vec<Pt>) -> Option<Region> {
    if points.len() < 6 {
        return None;
    }
    points.sort_unstable();
    points.dedup();
    let mut hull = Vec::new();
    for pass in 0..2 {
        let start = hull.len();
        for &p in points.iter() {
            while hull.len() >= start + 2
                && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0
            {
                hull.pop();
            }
            hull.push(p);
        }
        hull.pop();
        if pass == 0 {
            points.reverse()
        }
    }
    let mut best = None;
    let mut area = f32::MAX;
    for i in 0..hull.len() {
        let (a, b) = (hull[i], hull[(i + 1) % hull.len()]);
        let (mut dx, mut dy) = ((b.0 - a.0) as f32, (b.1 - a.1) as f32);
        if dy.abs() > dx.abs() {
            (dx, dy) = (dy, -dx)
        }
        if dx < 0. {
            dx = -dx;
            dy = -dy
        }
        let len = dx.hypot(dy);
        if len < 1. {
            continue;
        }
        let (c, s) = (dx / len, dy / len);
        let (mut x0, mut x1, mut y0, mut y1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for &(x, y) in &hull {
            let (x, y) = (x as f32, y as f32);
            let (u, v) = (c * x + s * y, c * y - s * x);
            x0 = x0.min(u);
            x1 = x1.max(u);
            y0 = y0.min(v);
            y1 = y1.max(v);
        }
        let (w, h) = (x1 - x0, y1 - y0);
        if w * h >= area || w.min(h) < 3. {
            continue;
        }
        area = w * h;
        let (x, y) = ((x0 + x1) * 0.5, (y0 + y1) * 0.5);
        let margin = w * h * 1.4 / (w + h);
        let mut r = Region {
            cx: x * c - y * s + 0.5,
            cy: x * s + y * c + 0.5,
            w: w + margin,
            h: h + margin,
            cos: c,
            sin: s,
        };
        if r.h > r.w * 1.5 {
            (r.w, r.h) = (r.h, r.w);
            (r.cos, r.sin) = (s, -c)
        }
        best = Some(r)
    }
    best
}
fn components(map: &[f32], w: usize, h: usize) -> Result<Vec<Region>> {
    let mut mask = vec![0u8; map.len()];
    if unsafe { mori_core::mori_ocr_mask(map.as_ptr(), mask.as_mut_ptr(), map.len() as i32) } != 0 {
        return Err(BAD);
    }
    let mut stack = vec![];
    let mut out = vec![];
    let mut rows = vec![(w, 0); h];
    let mut hull = vec![];
    for start in 0..mask.len() {
        if mask[start] == 0 {
            continue;
        }
        stack.push(start);
        mask[start] = 0;
        let (mut sum, mut count, mut top, mut bottom) = (0., 0, h, 0);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            sum += map[i];
            count += 1;
            top = top.min(y);
            bottom = bottom.max(y);
            rows[y].0 = rows[y].0.min(x);
            rows[y].1 = rows[y].1.max(x);
            for v in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for u in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let k = v * w + u;
                    if mask[k] != 0 {
                        mask[k] = 0;
                        stack.push(k)
                    }
                }
            }
        }
        hull.clear();
        for y in top..=bottom {
            let (a, b) = std::mem::replace(&mut rows[y], (w, 0));
            hull.extend([(a as i32, y as i32), (b as i32, y as i32)])
        }
        if count >= 9 && sum >= 0.45 * count as f32 {
            if let Some(r) = rectangle(&mut hull) {
                out.push(r)
            }
        }
        if out.len() > 3000 {
            return Err(BAD);
        }
    }
    Ok(out)
}
pub struct Reader {
    detector: Session,
    recognizer: Session,
    alphabet: Vec<String>,
    rt: Runtime,
}
fn resources() -> Result<PathBuf> {
    let path = executable()?.join("Ocr");
    #[cfg(debug_assertions)]
    if !path.join("Models/ppocr6-small-medium-1").is_dir() {
        return Ok(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../artifacts/windows/Ocr"));
    }
    Ok(path)
}
impl Reader {
    pub fn open() -> Result<Self> {
        let dir = resources()?;
        let dict = dir.join("characters.json");
        let _dict = verify(
            &dict,
            Some(131082),
            "E6948B0B16C8D2C1255403B884FB9B3ECC3E5DEA0DDAFDFEBE7276EF41520A08",
        )
        .map_err(|_| PACK)?;
        let alphabet: Vec<String> =
            serde_json::from_slice(&std::fs::read(dict).map_err(|_| PACK)?).map_err(|_| PACK)?;
        let base = dir.join("Models/ppocr6-small-medium-1");
        let det = base.join("detector.onnx");
        let rec = base.join("recognizer.onnx");
        let _d = verify(
            &det,
            Some(9880512),
            "D73E0058B7A8086BBD57F3D10B8BCD4FF95363F67E06E2762B5E814FE9C9410E",
        )
        .map_err(|_| PACK)?;
        let _r = verify(
            &rec,
            Some(76554979),
            "9C09ABF0957F7968C7586464B7397B84AD2387A0497A351AF40E9ACC71B673BA",
        )
        .map_err(|_| PACK)?;
        let rt = Runtime::open(&executable()?.join("onnxruntime.dll"))?;
        let detector = rt.session(&det, 1, 1).map_err(|_| PACK)?;
        let recognizer = rt.session(&rec, 1, 1).map_err(|_| PACK)?;
        Ok(Self {
            detector,
            recognizer,
            alphabet,
            rt,
        })
    }
    fn detect(&self, bitmap: &Bitmap, tile: Region) -> Result<Vec<Region>> {
        let adjust = |v: f32| ((v * 1.5 / 32.).round().max(1.) as usize) * 32;
        let (w, h) = (adjust(tile.w), adjust(tile.h));
        let mut planes = vec![0.; 3 * w * h];
        bitmap.tensor(tile, w, h, w, true, &mut planes)?;
        let out = self
            .rt
            .run(&self.detector, &[&self.rt.image(&planes, 1, h, w)?])?;
        let [1, 1, ph, pw] = self.rt.shape::<4>(&out[0])? else {
            return Err(BAD);
        };
        let mut boxes = components(self.rt.floats(&out[0], ph * pw)?, pw, ph)?;
        let (sx, sy) = (tile.w / pw as f32, tile.h / ph as f32);
        for r in &mut boxes {
            r.cx = tile.cx - 0.5 * tile.w + r.cx * sx;
            r.cy = tile.cy - 0.5 * tile.h + r.cy * sy;
            r.w *= (r.cos * sx).hypot(r.sin * sy);
            r.h *= (r.sin * sx).hypot(r.cos * sy);
        }
        Ok(boxes)
    }
    fn recognize(&self, image: &Bitmap, boxes: &[Region], lines: &mut Vec<Line>) -> Result<()> {
        let width = boxes.iter().map(|r| r.width()).max().ok_or(BAD)?;
        let mut planes = vec![0.; boxes.len() * 3 * 48 * width];
        for (plane, &r) in planes.chunks_exact_mut(3 * 48 * width).zip(boxes) {
            image.tensor(r, r.width(), 48, width, false, plane)?
        }
        let input = self.rt.image(&planes, boxes.len(), 48, width)?;
        let outputs = self.rt.run(&self.recognizer, &[&input])?;
        let [n, steps, classes] = self.rt.shape::<3>(&outputs[0])?;
        if n != boxes.len() || classes != self.alphabet.len() {
            return Err(PACK);
        }
        let prob = self.rt.floats(&outputs[0], n * steps * classes)?;
        let mut symbols = vec![0i32; steps];
        for (&r, batch) in boxes.iter().zip(prob.chunks_exact(steps * classes)) {
            let mut score = 0.;
            let k = unsafe {
                mori_core::mori_ocr_ctc(
                    batch.as_ptr(),
                    batch.len() as i32,
                    classes as i32,
                    symbols.as_mut_ptr(),
                    steps as i32,
                    &mut score,
                )
            };
            if k < 0 {
                return Err(BAD);
            }
            if k == 0 || score < 0.35 {
                continue;
            }
            let text = symbols[..k as usize]
                .iter()
                .map(|&i| self.alphabet[i as usize].as_str())
                .collect::<String>();
            let [x, y, w, h] = r.bounds();
            if !text.trim().is_empty() {
                lines.push(Line {
                    x,
                    y,
                    w,
                    h,
                    score,
                    keep: false,
                    text: text.trim().to_string(),
                })
            }
        }
        Ok(())
    }
    pub fn read(&self, pixels: &[u8], w: usize, h: usize) -> Result<Vec<Line>> {
        if !(2..=32768).contains(&w)
            || !(2..=32768).contains(&h)
            || w * h > 64_000_000
            || w * h * 4 != pixels.len()
        {
            return Err(BAD);
        }
        let image = Bitmap { pixels, w, h };
        let mut boxes = Vec::<Region>::new();
        let (tw, th) = TILES;
        for y in (0..h).step_by(th - OVERLAP) {
            for x in (0..w).step_by(tw - OVERLAP) {
                let tile = Region::flat(
                    x as f32,
                    y as f32,
                    (w - x).min(tw) as f32,
                    (h - y).min(th) as f32,
                );
                for r in self.detect(&image, tile)? {
                    if y > 0 && r.cy < (y + 64) as f32 || y + th < h && r.cy >= (y + th - 64) as f32
                    {
                        continue;
                    }
                    let [left, top, width, height] = r.bounds();
                    if x > 0 && left < (x + OVERLAP) as f32 {
                        if let Some(prev) = boxes.iter_mut().rev().find(|prev| {
                            let [px, _, pw, ph] = prev.bounds();
                            px < x as f32 + 5.
                                && px + pw > left + width.min(12.)
                                && (prev.cy - r.cy).abs() < ph.min(height) * 0.45
                        }) {
                            let [a, b, c, d] = prev.bounds();
                            *prev = Region::flat(
                                a.min(left),
                                b.min(top),
                                (a + c).max(left + width) - a.min(left),
                                (b + d).max(top + height) - b.min(top),
                            );
                            continue;
                        }
                    }
                    boxes.push(r);
                    if boxes.len() > 4000 {
                        return Err("文字过多，请分段识别。");
                    }
                }
                if x + tw >= w {
                    break;
                }
            }
            if y + th >= h {
                break;
            }
        }
        boxes.sort_by_key(|r| r.width());
        let mut items = boxes.as_slice();
        let mut lines = vec![];
        while !items.is_empty() {
            let max = (items[0].width() * 18 / 10).max(128);
            let mut n = items
                .iter()
                .take(4)
                .take_while(|r| r.width() <= max)
                .count();
            // Bound the decoder workspace for wide lines.
            while n > 1 && n * items[n - 1].width().div_ceil(4) * self.alphabet.len() > 16_000_000 {
                n -= 1;
            }
            self.recognize(&image, &items[..n], &mut lines)?;
            items = &items[n..]
        }
        if lines.is_empty() {
            return Err("没有识别到文字，请重新框选。");
        }
        lines.sort_by(|a, b| a.y.total_cmp(&b.y));
        let mut index = 0;
        while index < lines.len() {
            let first = &lines[index];
            let len = lines[index..]
                .iter()
                .take_while(|r| (r.y - first.y).abs() < r.h.min(first.h) * 0.45)
                .count();
            lines[index..index + len].sort_by(|a, b| a.x.total_cmp(&b.x));
            index += len;
        }
        Ok(lines)
    }
}
