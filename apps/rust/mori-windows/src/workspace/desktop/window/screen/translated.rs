//! Keep translated ink legible above the original background. Taller
//! translations insert space between rows instead of shrinking the font.
use super::*;
use crate::{capture::overlay::*, translation::ocr::Line};
/// The inserted bands are also the coordinate map for switching between
/// the translated image and the original. No second bitmap is needed.
pub(super) struct Rendered {
    pub image: Image,
    bands: Vec<(i32, i32)>,
}
impl Rendered {
    pub fn translated_y(&self, original: f32) -> f32 {
        original
            + self
                .bands
                .iter()
                .take_while(|&&(cut, _)| cut as f32 <= original)
                .map(|&(_, n)| n)
                .sum::<i32>() as f32
    }
    pub fn original_y(&self, mut translated: f32) -> f32 {
        for &(cut, n) in &self.bands {
            if translated <= cut as f32 {
                break;
            }
            translated = (translated - n as f32).max(cut as f32);
        }
        translated
    }
}
#[derive(Clone)]
pub(crate) struct Scan {
    pub x: i32,
    pub y: i32,
    pub w: usize,
    pub h: usize,
    pub bits: std::sync::Arc<Vec<u8>>,
}
impl From<Image> for Scan {
    fn from(v: Image) -> Self {
        Self {
            x: v.at.x,
            y: v.at.y,
            w: v.size.w as usize,
            h: v.size.h as usize,
            bits: std::sync::Arc::new(v.bits),
        }
    }
}
struct Block<'a> {
    source: R,
    paint: R,
    paper: u32,
    ink: u32,
    weight: i32,
    size: f32,
    count: u8,
    label: &'a str,
    center: bool,
}
fn luminance(rgb: u32) -> f32 {
    let component = |shift: u32| {
        let v = ((rgb >> shift) & 255) as f32 / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * component(16) + 0.7152 * component(8) + 0.0722 * component(0)
}
fn ink(sample: [u32; 7], line: &Line) -> (u32, i32, bool) {
    let [paper, probes, strokes, r, g, b, n] = sample;
    let bg = luminance(paper);
    let fallback = if bg < 0.18 { 0xfcfdff } else { 0x16181e };
    let mut tone = if n < 4 {
        fallback
    } else {
        (r / n) << 16 | (g / n) << 8 | b / n
    };
    let color = [(paper >> 16) & 255, (paper >> 8) & 255, paper & 255];
    let control = color.iter().max().unwrap() - color.iter().min().unwrap() > 65
        && luminance(tone) > 0.56
        && luminance(tone) > bg
        && line.w < line.h * 28.
        && line.text.chars().count() <= 56;
    if control {
        tone = 0xffffff
    } else {
        let first = tone;
        for step in 1..=5 {
            let light = luminance(tone);
            if (light.max(bg) + 0.05) / (light.min(bg) + 0.05) >= 4.5 {
                break;
            }
            tone = crate::graphics::blend(first, fallback, step as f32 / 5.);
        }
    }
    let bold = control || probes > 0 && line.h >= 13. && strokes as f32 / probes as f32 > 0.36;
    (tone, if bold { 600 } else { 400 }, control)
}
impl Scan {
    fn sample(&self, l: i32, top: i32, right: i32, bottom: i32) -> Option<[u32; 7]> {
        if right <= l || bottom <= top {
            return None;
        }
        let mut metrics = [0; 7];
        let step = ((((right - l) as f32 * (bottom - top) as f32) / 5400.)
            .sqrt()
            .ceil() as i32)
            .max(1);
        (unsafe {
            mori_capture_ink_v1(
                self.bits.as_ptr(),
                self.bits.len(),
                self.w as i32,
                l as f64,
                top as f64,
                right as f64,
                bottom as f64,
                step,
                &mut metrics,
            )
        } == 1)
            .then_some(metrics)
    }
    pub(super) fn ui_caption(&self, line: &Line) -> Option<String> {
        // Verb/object pairs are only unambiguous on real UI controls.
        if line.text.len() > 64 || !line.text.is_ascii() {
            return None;
        }
        let source = line.text.trim().to_ascii_lowercase();
        let (verb, object) = source.split_once(' ')?;
        let action = match verb {
            "view" | "review" | "show" | "see" => "查看",
            "manage" => "管理",
            "update" => "更新",
            "choose" | "select" => "选择",
            "open" => "打开",
            "change" => "更改",
            "compare" => "比较",
            "save" => "保存",
            _ => return None,
        };
        let subject = match object {
            "options" => "选项",
            "subscription options" => "订阅选项",
            "payment options" => "付款方式",
            "plans" => "套餐",
            "subscription" => "订阅",
            "subscriptions" => "订阅",
            "preferences" => "偏好设置",
            "account" => "账户",
            "account settings" => "账户设置",
            "details" => "详情",
            "settings" => "设置",
            "privacy settings" => "隐私设置",
            "profile" => "个人资料",
            "changes" => "更改",
            "files" => "文件",
            "document" => "文档",
            "permissions" => "权限",
            "notifications" => "通知",
            _ => return None,
        };
        let sample = self.sample(
            (line.x.floor() as i32).max(0),
            (line.y.floor() as i32).max(0),
            ((line.x + line.w).ceil() as i32).min(self.w as i32),
            ((line.y + line.h).ceil() as i32).min(self.h as i32),
        )?;
        ink(sample, line).2.then(|| format!("{action}{subject}"))
    }
    // Reflow a row only after looking for free pixels beside it. All
    // coordinates remain in image pixels, also for high-DPI and long pins.
    pub(super) fn page(&self, blocks: &[Line], minimum: f32, max_width: f32) -> Option<Rendered> {
        if blocks.is_empty()
            || blocks.len() > 512
            || self.w == 0
            || self.h == 0
            || self.w.checked_mul(self.h)? > 12_000_000
            || self.bits.len() != self.w * self.h * 4
        {
            return None;
        }
        let (sw, sh) = (self.w as i32, self.h as i32);
        let minimum = minimum.clamp(12., 144.);
        let mut meter = Canvas::new(8, 8, 1., &font_root()).ok()?;
        let mut plan = Vec::new();
        let mut target_width = sw;
        let limit = (minimum * 22.).min(max_width).floor() as i32;
        for block in blocks {
            if block.keep {
                continue;
            }
            let l = (block.x.floor() as i32).clamp(0, sw);
            let t = (block.y.floor() as i32).clamp(0, sh);
            let right = ((block.x + block.w).ceil() as i32).min(sw);
            let bottom = ((block.y + block.h).ceil() as i32).min(sh);
            if right <= l || bottom <= t || block.text.trim().is_empty() {
                return None;
            }
            let metrics = self.sample(l, t, right, bottom)?;
            let paper = metrics[0] & 0xffffff;
            let (color, weight, center) = ink(metrics, block);
            let room = |first, step, limit| {
                unsafe {
                    mori_capture_space_v1(
                        self.bits.as_ptr(),
                        self.bits.len(),
                        sw,
                        paper,
                        1,
                        step,
                        first,
                        t,
                        bottom,
                        limit,
                        64000,
                    )
                }
                .max(0) as i32
            };
            let before = blocks
                .iter()
                .filter(|q| q.x + q.w <= l as f32 && q.y < bottom as f32 && q.y + q.h > t as f32)
                .map(|q| (q.x + q.w).ceil() as i32)
                .max()
                .unwrap_or(0);
            let after = blocks
                .iter()
                .filter(|q| q.x >= right as f32 && q.y < bottom as f32 && q.y + q.h > t as f32)
                .map(|q| q.x as i32)
                .min()
                .unwrap_or(sw);
            let space = room(right, 1, (after - right).clamp(0, 1024));
            let left = if center {
                room(l - 1, -1, (l - before).clamp(0, 256))
            } else {
                0
            };
            let mut x = l - left;
            let mut width = right + space - x;
            let available_height = (bottom - t) as f32;
            if center {
                let radius = ((right - l) as f32 * 0.5 + left.min(space) as f32 - 2.)
                    .max((right - l) as f32 * 0.5);
                let f = (l + right) as f32 * 0.5;
                x = (f - radius).round() as i32;
                width = (radius * 2.).round() as i32;
            }
            let max_size = (available_height * 0.74)
                .round()
                .clamp(minimum, minimum * 1.95);
            let mut size = max_size;
            let text = &block.text;
            let single = meter.measure(text, minimum, weight);
            if (width as f32) < single && after == sw && right + space >= sw - 3 && limit > sw {
                let desired = (single.ceil() as i32 + x + (minimum * 0.56) as i32).min(limit);
                width = width.max(desired - x);
                target_width = target_width.max(desired);
            }
            if width < minimum as i32 * 2 && single > width as f32 {
                return None;
            }
            let fits = |c: &mut Canvas, sz: f32| {
                let n = (available_height / (sz * 1.16)).floor().clamp(1., 200.) as u8;
                available_height >= sz
                    && c.fits(
                        text,
                        r(0., 0., width as f32, available_height),
                        sz,
                        weight,
                        n,
                    )
                    && (n > 1 || c.measure(text, sz, weight) <= width as f32)
            };
            if !fits(&mut meter, size) {
                let (mut a, mut b) = (minimum, size);
                if fits(&mut meter, a) {
                    for _ in 0..5 {
                        let mid = (a + b) * 0.5;
                        if fits(&mut meter, mid) {
                            a = mid
                        } else {
                            b = mid
                        }
                    }
                }
                size = a;
            }
            let count = meter.wrapped_lines(text, width as f32, size, weight)?;
            let needed = if count == 1 {
                size.ceil()
            } else {
                (size * 1.16 * count as f32).ceil()
            };
            let mask = r(l as f32, t as f32, (right - l) as f32, available_height);
            let paint = r(
                x as f32,
                t as f32,
                width as f32,
                available_height.max(needed),
            );
            plan.push(Block {
                source: mask,
                paint,
                paper,
                ink: color,
                weight,
                size,
                count,
                label: text,
                center,
            });
        }
        plan.sort_by(|a, b| a.source.y.total_cmp(&b.source.y));
        let mut insert = vec![];
        let mut extra = 0;
        let mut first = 0;
        while first < plan.len() {
            let mut end = first + 1;
            let mut bottom = plan[first].source.y + plan[first].source.h;
            while end < plan.len() && plan[end].source.y < bottom - 2. {
                bottom = bottom.max(plan[end].source.y + plan[end].source.h);
                end += 1;
            }
            let mut delta = 0;
            let mut reserve = vec![];
            for item in &mut plan[first..end] {
                let add = (item.paint.y + item.paint.h - bottom).max(0.).ceil() as i32;
                if add > 0 {
                    delta = delta.max(add + 3);
                }
                item.source.y += extra as f32;
                item.paint.y += extra as f32;
                let end = item.paint.x + item.paint.w;
                if reserve
                    .iter()
                    .any(|&(l, r)| l < end - 1. && r > item.paint.x + 1.)
                {
                    return None;
                }
                reserve.push((item.paint.x, end));
            }
            if delta > 0 {
                let cut = (bottom.ceil() as i32).min(sh);
                insert.push((cut, delta));
                extra += delta;
            }
            first = end;
        }
        let (width, height) = (target_width, sh + extra);
        if width > 16384 || height > 32768 || i64::from(width) * i64::from(height) > 12_000_000 {
            return None;
        }
        let mut page = Vec::with_capacity((width * height * 4) as usize);
        let mut inserts = insert.iter().copied().peekable();
        for y in 0..sh {
            let start = page.len();
            let a = (y * sw * 4) as usize;
            let row = &self.bits[a..a + sw as usize * 4];
            page.extend_from_slice(row);
            for _ in sw..width {
                page.extend_from_slice(&row[row.len() - 4..])
            }
            if inserts.peek().is_some_and(|v| v.0 == y + 1) {
                let (_, n) = inserts.next()?;
                for _ in 0..n {
                    page.extend_from_within(start..start + width as usize * 4);
                }
            }
        }
        drop(meter);
        let mut canvas = Canvas::new(width, height, 1., &font_root()).ok()?;
        let bitmap = canvas.bitmap(width as u32, height as u32, &page)?;
        drop(page);
        canvas.start(0xffffff);
        canvas.fitted(&bitmap, r(0., 0., width as f32, height as f32));
        for item in &plan {
            canvas.rect(item.source, item.paper);
            if item.paint.h > item.source.h {
                canvas.rect(
                    r(
                        item.paint.x,
                        item.source.y + item.source.h,
                        item.paint.w,
                        item.paint.h - item.source.h,
                    ),
                    item.paper,
                );
            }
        }
        for item in plan {
            canvas.label(
                item.paint,
                item.label,
                item.size,
                item.weight,
                item.ink,
                item.center,
                item.count,
            );
        }
        if !canvas.finish() {
            return None;
        }
        let mut bits = canvas.snapshot()?.to_vec();
        for p in bits.chunks_exact_mut(4) {
            p[3] = 255;
        }
        Some(Rendered {
            bands: insert,
            image: Image {
                size: Size {
                    w: width,
                    h: height,
                },
                at: Point {
                    x: self.x,
                    y: self.y,
                },
                bits,
            },
        })
    }
    #[cfg(test)]
    fn compose(&self, blocks: &[Line], dpi: f32) -> Option<Image> {
        self.page(blocks, 16. * dpi, self.w as f32).map(|p| p.image)
    }
}

#[cfg(test)]
#[test]
fn readable_page_keeps_margins_for_expanded_rows() {
    let image = Scan {
        x: 0,
        y: 0,
        w: 620,
        h: 186,
        bits: std::sync::Arc::new(vec![255; 620 * 186 * 4]),
    };
    let mut line = Line {
        keep: false,
        x: 25.,
        y: 29.,
        w: 170.,
        h: 33.,
        score: 1.,
        text: "项目说明".into(),
    };
    let output = image.compose(&[line.clone()], 1.).unwrap();
    assert!(output.bits.iter().any(|b| *b < 60));
    line.text = "This translation cannot fit. ".repeat(28);
    let expanded = image.page(&[line], 16., image.w as f32).unwrap();
    assert!(expanded.image.size.h > image.h as i32);
    let (cut, n) = expanded.bands[0];
    assert_eq!(expanded.original_y((cut + n / 2) as f32), cut as f32);
    for row in [0., 29., 93., 185.] {
        assert_eq!(expanded.original_y(expanded.translated_y(row)), row);
    }
    let style = ink(
        [0xffff4500, 100, 45, 2550, 2550, 2550, 10],
        &Line {
            text: "申请".into(),
            x: 0.,
            y: 0.,
            w: 100.,
            h: 26.,
            keep: false,
            score: 1.,
        },
    );
    assert_eq!(style, (0xffffff, 600, true));
    if let Some(dir) = std::env::var_os("MORI_DESKTOP_TEST_FRAMES") {
        let dir = PathBuf::from(dir);
        if let (Ok(bytes), Ok(json)) = (
            std::fs::read(dir.join("ocr-test.bgra")),
            std::fs::read(dir.join("translation-test.json")),
        ) {
            let reply: crate::translation::worker::Update = serde_json::from_slice(&json).unwrap();
            if let crate::translation::worker::Update::Scan {
                translated: Some(lines),
                ..
            } = reply
            {
                let real = Scan {
                    bits: std::sync::Arc::new(bytes),
                    ..image
                };
                let frame = real.compose(&lines, 1.).unwrap();
                std::fs::write(dir.join("mori-translated.png"), frame.png().unwrap()).unwrap();
            }
        }
    }
}
