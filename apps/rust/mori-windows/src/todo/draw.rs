//! DirectWrite layouts for wrapped titles and grouped metadata, measured in
//! DIPs. Row geometry is reused across hover, background and scroll frames.
use super::model::{Act, Card, Row};
use crate::graphics::{blend, color, r, Canvas, R};
use std::time::Instant;
use windows::{
    core::w,
    Win32::Graphics::{
        Direct2D::{Common::*, *},
        DirectWrite::*,
    },
};

pub const MINT: u32 = 0x68e3b4;
pub const AMBER: u32 = 0xffbd7f;
pub const INK: u32 = 0xf4f4f5;
pub const MUTED: u32 = 0xa8aab3;
pub const SUB: u32 = 0xb6b7bf;
pub const SURFACE: u32 = 0x0f0f12;

pub fn background(c: &Canvas, rect: R) {
    if c.paint_background(rect, 1.) {
        return;
    }
    let stops = [
        D2D1_GRADIENT_STOP {
            position: 0.,
            color: color(blend(0x222329, MINT, 0.05), 1.),
        },
        D2D1_GRADIENT_STOP {
            position: 0.40,
            color: color(0x191b21, 1.),
        },
        D2D1_GRADIENT_STOP {
            position: 1.,
            color: color(0x0c0e13, 1.),
        },
    ];
    unsafe {
        let linear = c
            .target
            .CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
            .and_then(|colors| {
                c.target.CreateLinearGradientBrush(
                    &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                        startPoint: D2D_POINT_2F {
                            x: rect.w / 2.,
                            y: 0.,
                        },
                        endPoint: D2D_POINT_2F {
                            x: rect.w / 2.,
                            y: rect.h,
                        },
                    },
                    None,
                    &colors,
                )
            });
        if let Ok(brush) = linear {
            c.target.FillRectangle(&rect.d2d(), &brush)
        }
    }
}
pub fn intersect(a: R, b: R) -> R {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    r(
        x,
        y,
        (a.x + a.w).min(b.x + b.w) - x,
        (a.y + a.h).min(b.y + b.h) - y,
    )
}

#[derive(Default)]
pub struct Words {
    layout: Option<IDWriteTextLayout>,
    baseline: f32,
    pub height: f32,
}
impl Words {
    pub fn make(
        c: &Canvas,
        text: &str,
        width: f32,
        size: f32,
        line: f32,
        lines: u8,
        weight: i32,
        strike: bool,
        center: bool,
    ) -> Self {
        let result = Self::layout(
            c,
            text,
            width.max(1.),
            size,
            line,
            lines,
            weight,
            strike,
            center,
        );
        match result {
            Some((layout, height, baseline)) => Self {
                layout: Some(layout),
                baseline,
                height,
            },
            None => Self {
                layout: None,
                baseline: 0.,
                height: line,
            },
        }
    }
    fn layout(
        c: &Canvas,
        value: &str,
        width: f32,
        size: f32,
        line: f32,
        lines: u8,
        weight: i32,
        strike: bool,
        center: bool,
    ) -> Option<(IDWriteTextLayout, f32, f32)> {
        let text: Vec<u16> = value.encode_utf16().take(4096).collect();
        unsafe {
            let fmt = c
                .write
                .CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    DWRITE_FONT_WEIGHT(if weight == 500 { 400 } else { weight }),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("zh-CN"),
                )
                .ok()?;
            fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP).ok()?;
            // The two scripts have different ascent ratios. The old text
            // painter rounds ascent and descent independently before it
            // combines runs. Keep row height, paint and hit tests together.
            let chinese = |v: u16| matches!(v,0x3000..=0x9fff|0xf900..=0xfaff|0xff00..=0xffef);
            let cjk = text.iter().copied().any(chinese);
            let western = text.iter().any(|v| !chinese(*v));
            let baseline = (line * 0.5 + size * if cjk { 0.436 } else { 0.4140625 }).round();
            let descent = (line * 0.5 - size * if western { 0.4140625 } else { 0.436 }).round();
            let line = baseline + descent.max(1.);
            fmt.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line, baseline)
                .ok()?;
            if center {
                fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER).ok()?
            }
            let trim = DWRITE_TRIMMING {
                granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                ..Default::default()
            };
            if let Ok(mark) = c.write.CreateEllipsisTrimmingSign(&fmt) {
                let _ = fmt.SetTrimming(&trim, &mark);
            }
            let layout = c
                .write
                .CreateTextLayout(&text, &fmt, width, line * lines as f32 + 0.15)
                .ok()?;
            let mut i = 0usize;
            while i < text.len() {
                if !chinese(text[i]) {
                    i += 1;
                    continue;
                }
                let start = i;
                while i < text.len() && chinese(text[i]) {
                    i += 1
                }
                let range = DWRITE_TEXT_RANGE {
                    startPosition: start as u32,
                    length: (i - start) as u32,
                };
                if let Some(fonts) = &c.fonts {
                    let _ = layout.SetFontCollection(fonts.as_ref(), range);
                    let _ = layout.SetFontFamilyName(w!("Noto Sans SC"), range);
                    if weight >= 500 {
                        let _ = layout.SetFontWeight(
                            DWRITE_FONT_WEIGHT(if weight >= 600 { 600 } else { 500 }),
                            range,
                        );
                    }
                } else {
                    let _ = layout.SetFontFamilyName(w!("Microsoft YaHei UI"), range);
                }
            }
            if strike {
                let _ = layout.SetStrikethrough(
                    true,
                    DWRITE_TEXT_RANGE {
                        startPosition: 0,
                        length: text.len() as u32,
                    },
                );
            }
            let mut m = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut m).ok()?;
            let h = line * (m.lineCount as f32).clamp(1., lines as f32);
            Some((layout, h, baseline))
        }
    }
    pub fn draw(&self, c: &Canvas, x: f32, y: f32, ink: u32, alpha: f32) {
        if let Some(layout) = &self.layout {
            let dpi = c.target_scale();
            let y = ((y + self.baseline) * dpi).round() / dpi - self.baseline;
            unsafe {
                c.brush.SetColor(&color(ink, alpha.clamp(0., 1.)));
                c.target.DrawTextLayout(
                    D2D_POINT_2F { x, y },
                    layout,
                    &c.brush,
                    D2D1_DRAW_TEXT_OPTIONS_NONE,
                );
            }
        }
    }
}

#[derive(Default)]
pub struct Inline {
    cells: Vec<Part>,
    pub width: f32,
    pub height: f32,
}
struct Part {
    icon: &'static str,
    text: String,
    ink: u32,
    rect: R,
}
impl Inline {
    fn wrap(
        c: &mut Canvas,
        pieces: Vec<(&'static str, String, u32)>,
        width: f32,
        scale: f32,
        right: bool,
    ) -> Self {
        let mut out = Self::default();
        if width < 1. {
            return out;
        }
        let font = 11.5 * scale;
        let line = (font * 1.2).round();
        let gap = if right { 3. } else { 4. };
        let mut x = 0.;
        let mut y = 0.;
        for (icon, text, ink) in pieces {
            // Keep the fractional clock width when end-aligning a pill.
            let part =
                (c.measure(&text, font, 500) + if icon.is_empty() { 0. } else { 15. }).min(width);
            if x > 0. && x + part > width {
                x = 0.;
                y += line + gap;
            }
            out.cells.push(Part {
                icon,
                text,
                ink,
                rect: r(x, y, part, line),
            });
            x += part;
            out.width = out.width.max(x);
            out.height = y + line;
            x += 10.;
        }
        if right {
            let mut i = 0;
            while i < out.cells.len() {
                let start = i;
                let y = out.cells[i].rect.y;
                while i < out.cells.len() && out.cells[i].rect.y == y {
                    i += 1
                }
                let last = out.cells[i - 1].rect;
                let offset = out.width - last.x - last.w;
                for v in &mut out.cells[start..i] {
                    v.rect.x += offset;
                }
            }
        }
        out
    }
    pub fn paint(&self, c: &mut Canvas, x: f32, y: f32, scale: f32) {
        for p in &self.cells {
            let mut b = p.rect.offset(x, y);
            if !p.icon.is_empty() {
                c.material(p.icon, b.x + 6., b.y + b.h / 2., 12., p.ink);
                b.x += 15.;
                b.w -= 15.;
            }
            b.w += 0.25;
            c.text(b, &p.text, 11.5 * scale, 500, p.ink)
        }
    }
}

pub struct RowLayout {
    pub y: f32,
    pub height: f32,
    pub section: Option<(f32, String)>,
    pub title: Words,
    pub facts: Inline,
    pub notes: Inline,
    pub left: f32,
    pub picture: f32,
    pub paired: bool,
    pub image_height: f32,
    pub badge: String,
}
impl RowLayout {
    fn island(
        c: &mut Canvas,
        row: &Row,
        card: &Card,
        w: f32,
        s: f32,
        section: bool,
        mut y: f32,
    ) -> Self {
        let label = if section {
            let text = if row.overdue {
                format!("逾期 {}", card.overdue)
            } else {
                format!("今天 {}", card.today)
            };
            let start = y;
            y += 12. + (11.5 * 1.3 * s).round();
            Some((start, text))
        } else {
            None
        };
        let mut facts = Vec::new();
        // The original widget reverses the facts before wrapping.
        if row.checks > 0 {
            facts.push((
                "checklist_rounded",
                format!("{}/{}", row.completed, row.checks),
                if row.completed > 0 { 0x82e4be } else { MUTED },
            ));
        }
        let stamp = row.facts(&card.day);
        if !stamp.is_empty() {
            if row.overdue {
                facts.push(("", stamp, AMBER))
            } else {
                facts.push(("schedule_rounded", stamp, 0xa5caff))
            }
        }
        let mut pills = Vec::new();
        for tag in row.labels.iter().take(3) {
            pills.push(("", format!("#{tag}"), MUTED));
        }
        if row.labels.len() > 3 {
            pills.push(("", format!("+{}", row.labels.len() - 3), MUTED));
        }
        if !row.person.is_empty() {
            pills.push(("person_outline_rounded", row.person.clone(), MUTED));
        }
        if !row.repeat.is_empty() {
            pills.push(("repeat_rounded", row.repeat.into(), MUTED));
        }
        // Use the space taken by an automatic file label for a second
        // preview, never the space used by a title, tags or reminder time.
        let reserve = if facts.is_empty() { 0. } else { 108. * s };
        let pair_width = (w - 82. - reserve) / 2.;
        let paired =
            row.pictures.len() > 1 && row.picture_only() && pills.is_empty() && pair_width >= 112.;
        let picture = if paired {
            pair_width.floor().min(182.)
        } else if row.pictures.is_empty() {
            0.
        } else if row.picture_only() && w >= 360. {
            (w - 76. - 146. * s).clamp(86., 170.)
        } else if w < 330. {
            62.
        } else {
            86.
        };
        let image_height = if picture <= 0. {
            0.
        } else {
            (picture * 0.56).round().clamp(48., 90.)
        };
        let left = 51.7
            + if paired {
                2. * picture + 15.
            } else if picture > 0. {
                picture + 9.
            } else {
                0.
            };
        let room = (w - left - 21.7).max(1.);
        let facts = Inline::wrap(
            c,
            facts,
            if paired {
                room
            } else {
                (w * 0.4).min((room - 52. * s).max(0.))
            },
            s,
            true,
        );
        let width = (room - facts.width - if facts.width > 0. { 4. } else { 0. }).max(1.);
        let notes = Inline::wrap(c, pills, width, s, false);
        let title = if paired {
            Words::default()
        } else {
            Words::make(
                c,
                &row.title(),
                width,
                13.5 * s,
                13.5 * 1.35 * s,
                2,
                500,
                false,
                false,
            )
        };
        let height = 13.4
            + (title.height
                + if notes.height > 0. {
                    5. + notes.height
                } else {
                    0.
                })
            .max(facts.height)
            .max(image_height.max(24.));
        Self {
            y,
            height,
            section: label,
            title,
            facts,
            notes,
            left,
            picture,
            paired,
            image_height,
            badge: String::new(),
        }
    }
    fn desktop(c: &mut Canvas, row: &Row, w: f32, s: f32, y: f32) -> Self {
        let left = if row.child { 74. } else { 56. };
        let title = Words::make(
            c,
            &row.text,
            (w - left - 18.).max(1.),
            if row.child { 14. * s } else { 15. * s },
            20. * s,
            3,
            if row.child { 400 } else { 500 },
            row.done,
            false,
        );
        let badge = if row.skipped {
            "已跳过".into()
        } else if row.checks > 0 {
            format!("{}/{} 项已完成", row.completed, row.checks)
        } else {
            String::new()
        };
        let height =
            (22. + title.height + if badge.is_empty() { 0. } else { 8. + 16. * s }).max(48.);
        Self {
            y,
            height,
            section: None,
            title,
            facts: Inline::default(),
            notes: Inline::default(),
            left,
            picture: 0.,
            paired: false,
            image_height: 0.,
            badge,
        }
    }
}

#[derive(Default)]
pub struct Layout {
    pub content: f32,
    pub rows: Vec<RowLayout>,
    pub more_at: f32,
}
impl Layout {
    pub fn measure(c: &mut Canvas, card: &Card, w: f32, s: f32) -> Self {
        let mut out = Self::default();
        let mut y = if card.island { 0. } else { 6. };
        for (i, row) in card.rows.iter().enumerate() {
            let layout = if card.island {
                let label = card.overdue > 0
                    && card.today > 0
                    && (i == 0 || card.rows[i - 1].overdue != row.overdue);
                RowLayout::island(c, row, card, w, s, label, y)
            } else {
                RowLayout::desktop(c, row, w, s, y)
            };
            y = layout.y + layout.height;
            out.rows.push(layout)
        }
        out.more_at = y;
        out.content = y + if !card.island {
            10.
        } else if card.more {
            35.
        } else {
            3.
        };
        out
    }
}

pub fn spinner(c: &Canvas, x: f32, y: f32, size: f32, t: f32, col: u32) {
    let thickness = (size * 0.1).clamp(1.4, 2.2);
    let radius = (size - thickness) / 2.;
    let steps = 36;
    for i in 0..steps {
        let u = i as f32 / steps as f32;
        let angle = (u * 0.80 + t) * std::f32::consts::TAU;
        c.round_a(
            r(
                x + radius * angle.cos() - thickness / 2.,
                y + radius * angle.sin() - thickness / 2.,
                thickness,
                thickness,
            ),
            thickness / 2.,
            col,
            (0.3 + u).min(1.),
        );
    }
}

pub fn outline(c: &Canvas, box_: R, stroke: f32, radius: f32, col: u32, alpha: f32) {
    unsafe {
        c.brush.SetColor(&color(col, alpha));
        c.target.DrawRoundedRectangle(
            &D2D1_ROUNDED_RECT {
                rect: box_.inset(stroke / 2.).d2d(),
                radiusX: radius - stroke / 2.,
                radiusY: radius - stroke / 2.,
            },
            &c.brush,
            stroke,
            None,
        );
    }
}
fn ease(t: f32) -> f32 {
    if t <= 0. {
        return 0.;
    }
    if t >= 1. {
        return 1.;
    }
    let mut lo = 0.;
    let mut hi = 1.;
    for _ in 0..12 {
        let v = (lo + hi) * 0.5;
        let q = 1. - v;
        let x = 3. * q * q * v * 0.22 + 3. * q * v * v * 0.36 + v * v * v;
        if x < t {
            lo = v
        } else {
            hi = v
        }
    }
    1. - (1. - (lo + hi) / 2.).powi(3)
}
#[derive(Default)]
pub struct Tween {
    from: f32,
    to: f32,
    since: Option<Instant>,
}
impl Tween {
    pub fn value(
        &mut self,
        target: f32,
        now: Instant,
        ms: f32,
        enabled: bool,
        busy: &mut bool,
    ) -> f32 {
        let mut current = self.to;
        if let Some(start) = self.since {
            let t = now.saturating_duration_since(start).as_secs_f32() * 1000. / ms;
            current = self.from + (self.to - self.from) * ease(t);
        }
        if self.to != target {
            self.since = Some(now);
            self.to = target;
            self.from = current;
        }
        if !enabled
            || self
                .since
                .is_none_or(|v| now.saturating_duration_since(v).as_secs_f32() * 1000. >= ms)
        {
            self.since = None;
            return self.to;
        }
        *busy = true;
        current
    }
    pub fn at(v: f32) -> Self {
        Tween {
            to: v,
            from: v,
            since: None,
        }
    }
}

#[derive(Default)]
pub struct Animation {
    pub hot: Act,
    pub prior: Act,
    pub hover: Tween,
    pub thumb: Tween,
    pub focus: Tween,
    pub progress: Tween,
    pub amount: f32,
    pub start: Option<Instant>,
    pub playing: bool,
    pub phase: f32,
}
impl Animation {
    pub fn begin(&mut self, hot: Act, now: Instant, motion: bool) {
        self.playing = false;
        if self.hot != hot {
            self.prior = self.hot;
            self.hot = hot;
            self.hover = Tween::default();
        }
        self.amount = if self.hot == Act::None && self.prior == Act::None {
            1.
        } else {
            self.hover.value(1., now, 140., motion, &mut self.playing)
        };
        if self.amount >= 1. {
            self.prior = Act::None
        }
        let start = *self.start.get_or_insert(now);
        self.phase = if motion {
            (now.saturating_duration_since(start).as_secs_f32() * 1.14).fract()
        } else {
            0.65
        };
    }
    pub fn alpha(&self, a: Act) -> f32 {
        if self.hot == a {
            self.amount
        } else if self.prior == a {
            1. - self.amount
        } else {
            0.
        }
    }
}
