use super::super::{native::Text, surface::mori_translation_view_v1};
use super::model::*;
use std::collections::HashMap;
use windows::{core::w, Win32::Graphics::DirectWrite::*};

pub const MUTED: u32 = 0x888fa1;
pub const SUBTLE: u32 = 0xa0a7b8;
pub const INK: u32 = 0xf4f6fa;
pub const DIM: u32 = 0xc6ccda;
pub const ERROR: u32 = 0xf28b82;
pub const ACCENT: u32 = 0x52e0a8;
pub const ACTIVE: u32 = 0x252835;

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().collect()
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Font {
    Ui,
    Strong,
    Phonetic,
}

pub struct Fonts {
    factory: IDWriteFactory,
    formats: HashMap<(Font, u32), IDWriteTextFormat>,
}
impl Fonts {
    pub fn new() -> Option<Self> {
        Some(Self {
            factory: unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()? },
            formats: HashMap::new(),
        })
    }
    fn layout(
        &mut self,
        text: &[u16],
        font: Font,
        size: f32,
        width: f32,
        line: f32,
        limit: f32,
    ) -> Option<Text> {
        let key = (font, size.to_bits());
        unsafe {
            if let std::collections::hash_map::Entry::Vacant(slot) = self.formats.entry(key) {
                let family = match font {
                    Font::Phonetic => w!("Segoe UI"),
                    _ => w!("Microsoft YaHei UI"),
                };
                let weight = if font == Font::Strong {
                    DWRITE_FONT_WEIGHT_SEMI_BOLD
                } else {
                    DWRITE_FONT_WEIGHT_NORMAL
                };
                let format = self
                    .factory
                    .CreateTextFormat(
                        family,
                        None,
                        weight,
                        DWRITE_FONT_STYLE_NORMAL,
                        DWRITE_FONT_STRETCH_NORMAL,
                        size,
                        w!("zh-CN"),
                    )
                    .ok()?;
                slot.insert(format);
            }
            let format = self.formats.get(&key)?;
            let shape = self
                .factory
                .CreateTextLayout(
                    text,
                    format,
                    width.max(1.0),
                    if limit > 0.0 { limit } else { 4_000_000.0 },
                )
                .ok()?;
            if line > 0.0 {
                let base = line * 0.5 + size * 0.405;
                shape
                    .SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line, base)
                    .ok()?;
            }
            if limit > 0.0 {
                let sign = self.factory.CreateEllipsisTrimmingSign(format).ok()?;
                let truncation = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                };
                shape.SetTrimming(&truncation, &sign).ok()?;
            }
            let mut info = DWRITE_TEXT_METRICS::default();
            shape.GetMetrics(&mut info).ok()?;
            Some(Text {
                shape,
                width: info.widthIncludingTrailingWhitespace,
                height: info.height,
            })
        }
    }
    fn line(&mut self, value: &[u16], size: f32) -> Option<Text> {
        self.layout(value, Font::Ui, size, 8192.0, 0.0, 0.0)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Icon {
    Pin,
    Copy,
    Check,
    Close,
    Chevron(bool),
}

pub enum Primitive {
    Fill(Rect, f32, u32, f32),
    Stroke(Rect, f32, u32, f32),
    Button(Rect, f32, i32, u32, f32),
    Icon(Icon, Rect, u32, f32),
    Skeleton(Rect),
    Label(Text, f32, f32, u32, f32),
    Lines(Section),
    Eyes,
}

pub struct Run {
    pub text: Text,
    pub x: f32,
    pub y: f32,
    pub color: u32,
    pub start: usize,
    pub length: usize,
}
pub struct Section {
    pub at: Area,
    pub runs: Vec<Run>,
    pub rect: Rect,
    pub height: f32,
}
impl Section {
    pub fn limit(&self) -> f32 {
        (self.height - self.rect.h).max(0.0)
    }
    pub fn track(&self) -> Rect {
        Rect::new(
            self.rect.x + self.rect.w + 4.0,
            self.rect.y,
            5.0,
            self.rect.h,
        )
    }
    pub fn thumb(&self, view: &View) -> Option<Rect> {
        let limit = self.limit();
        if limit <= 0.01 {
            return None;
        }
        let track = self.track();
        let h = (track.h * track.h / self.height).max(8.0).min(track.h);
        Some(Rect::new(
            track.x,
            track.y + (track.h - h) * view.scroll(self.at) / limit,
            track.w,
            h,
        ))
    }
    pub fn hit_position(&self, x: f32, y: f32, scroll: f32) -> usize {
        if self.runs.is_empty() {
            return 0;
        }
        let x = x - self.rect.x;
        let y = y - self.rect.y + scroll;
        let index = self.runs.partition_point(|r| r.y + r.text.height <= y);
        let run = &self.runs[index.min(self.runs.len() - 1)];
        unsafe {
            let (mut trailing, mut inside) = (false.into(), false.into());
            let mut hit = DWRITE_HIT_TEST_METRICS::default();
            if run
                .text
                .shape
                .HitTestPoint(x - run.x, y - run.y, &mut trailing, &mut inside, &mut hit)
                .is_err()
            {
                return run.start;
            }
            let end = hit.textPosition + (if trailing.as_bool() { hit.length } else { 0 });
            run.start + (end as usize).min(run.length)
        }
    }
}

pub struct Layout {
    pub width: f32,
    pub height: f32,
    pub items: Vec<Primitive>,
    pub buttons: Vec<(i32, Rect)>,
    pub pairs: bool,
    pub expandable: bool,
    pub text_len: usize,
}
impl Layout {
    pub fn build(data: &Snapshot, view: &View, f: &mut Fonts) -> Option<Self> {
        Self::build_with_space(data, view, f, None)
    }
    pub(super) fn build_with_space(
        data: &Snapshot,
        view: &View,
        f: &mut Fonts,
        previous_output: Option<f32>,
    ) -> Option<Self> {
        let source = data.get(field::SOURCE);
        let rules = mori_translation_view_v1(
            source.len() as i32,
            i32::from(view.expanded),
            i32::from(data.has(HAS_PAIRS) && !view.reading_source),
        );
        let width = rules.width as f32;
        let mut p = Self {
            width,
            height: 0.0,
            items: Vec::new(),
            buttons: Vec::new(),
            pairs: false,
            expandable: false,
            text_len: 0,
        };
        p.header(data, f)?;
        if data.issue() && data.has(BUSY) {
            p.height = 85.;
            return Some(p);
        }
        let mut y = 65.0;
        if !data.issue() && !source.is_empty() {
            y = p.source(data, view, f, y, rules.source_height as f32)?;
        }
        if data.has(BUSY) && data.get(field::RESULT).is_empty() {
            // A short selection usually produces one line. During a language
            // switch keep the previous output's footprint, never its text.
            let estimate = match source.len() {
                0..=22 => 24.,
                23..=50 => 48.,
                _ => 72.,
            };
            let space = previous_output.unwrap_or(estimate).clamp(24., 250.);
            let lines = (space / 24.).round().clamp(1., 3.) as usize;
            for (n, ratio) in [0.88, 0.64, 0.4].into_iter().take(lines).enumerate() {
                p.items.push(Primitive::Skeleton(Rect::new(
                    36.,
                    y + 17. + 24. * n as f32,
                    (p.width - 72.) * if lines == 1 { 0.48 } else { ratio },
                    10.,
                )));
            }
            y += 20. + space;
        } else if !data.get(field::RESULT).is_empty() {
            y = p.output(data, f, y)?;
        }
        if !data.get(field::ERROR).is_empty() {
            y = p.error(data, f, y)?;
        }
        if data.translation() && data.rows(field::DEFINITION).next().is_some() {
            y = p.dictionary(data, f, y)?;
        }
        if data.translation()
            && data.value(field::OPTION, action::INSTALL).is_empty()
            && Self::alternate(data).is_none()
        {
            y = p.footer(data, f, y)?;
        }
        if data.has(MENU) {
            y = p.menu(data, f, y)?;
        }
        p.height = (y + 20.0).ceil();
        if p.height > 4096.0 {
            return None;
        }
        Some(p)
    }

    pub fn section(&self, area: Area) -> Option<&Section> {
        self.items.iter().find_map(|item| match item {
            Primitive::Lines(s) if s.at == area => Some(s),
            _ => None,
        })
    }
    pub fn hit(&self, x: f32, y: f32) -> i32 {
        self.buttons
            .iter()
            .rev()
            .find_map(|(id, r)| r.hit(x, y).then_some(*id))
            .unwrap_or(0)
    }

    fn label(&mut self, text: Text, x: f32, y: f32, color: u32) {
        self.items.push(Primitive::Label(text, x, y, color, 1.0));
    }
    fn center(&mut self, text: Text, r: Rect, color: u32) {
        let x = r.mid_x() - text.width * 0.5;
        let y = r.mid_y() - text.height * 0.5;
        self.label(text, x, y, color);
    }
    fn fill(&mut self, rect: Rect, r: f32, color: u32, alpha: f32) {
        self.items.push(Primitive::Fill(rect, r, color, alpha));
    }
    fn panel(&mut self, rect: Rect, r: f32, color: u32, stroke_alpha: f32) {
        self.fill(rect, r, color, 1.0);
        self.items.push(Primitive::Stroke(
            rect.inset(0.5),
            r,
            0xffffff,
            stroke_alpha,
        ));
    }
    fn divider(&mut self, y: f32) {
        self.fill(
            Rect::new(34.0, y, self.width - 68.0, 1.0),
            0.0,
            0xffffff,
            20.0 / 255.0,
        );
    }
    fn button(&mut self, r: Rect, radius: f32, id: i32, bg: u32, opacity: f32) {
        self.items
            .push(Primitive::Button(r, radius, id, bg, opacity));
        if id > 0 {
            self.buttons.push((id, r));
        }
    }
    fn pill(&mut self, r: Rect, id: i32, label: Text, accent: bool, warning: bool) {
        self.button(
            r,
            7.0,
            id,
            if accent { ACCENT } else { ACTIVE },
            if accent { 32.0 / 255.0 } else { 1.0 },
        );
        self.center(
            label,
            r,
            if warning {
                ERROR
            } else if accent {
                ACCENT
            } else {
                INK
            },
        );
    }

    fn header(&mut self, data: &Snapshot, f: &mut Fonts) -> Option<()> {
        self.panel(
            Rect::new(34.0, 34.0, 26.0, 18.0),
            6.0,
            0x0b0c11,
            22.0 / 255.0,
        );
        self.items.push(Primitive::Eyes);
        let title = f.line(data.get(field::TITLE), 12.5)?;
        let arrow_left = 69.0 + title.width + 5.0;
        let y = 43.0 - title.height / 2.0;
        self.label(title, 69.0, y, MUTED);
        if data.translation() {
            let arrow = f.line(&wide("→"), 11.0)?;
            let track = arrow_left + arrow.width + 6.0;
            let y = 43.0 - arrow.height / 2.0;
            self.label(arrow, arrow_left, y, SUBTLE);
            self.panel(
                Rect::new(track, 28.0, 122.0, 30.0),
                7.5,
                0x0b0c11,
                22.0 / 255.0,
            );
            let languages = ["中", "英", "日", "韩"]
                .into_iter()
                .enumerate()
                .filter(|(i, _)| {
                    *i as i32 == data.target || !data.has(unavailable_target(*i as i32))
                });
            let pitch = 116. / languages.clone().count().max(1) as f32;
            for (slot, (i, label)) in languages.enumerate() {
                let selected = data.target == i as i32;
                let r = Rect::new(track + 3.5 + slot as f32 * pitch, 31., pitch - 1., 24.);
                self.button(
                    r,
                    6.0,
                    if selected {
                        0
                    } else {
                        action::LANGUAGE + i as i32
                    },
                    ACTIVE,
                    if selected { 1.0 } else { 0.0 },
                );
                let text = f.layout(
                    &wide(label),
                    if selected { Font::Strong } else { Font::Ui },
                    11.5,
                    pitch - 1.,
                    0.0,
                    0.0,
                )?;
                self.center(text, r, if selected { INK } else { SUBTLE });
            }
        }
        let mut x = self.width - 60.0;
        let close = Rect::new(x, 28.0, 30.0, 30.0);
        self.button(close, 7.0, action::HIDE, 0, 0.0);
        self.items
            .push(Primitive::Icon(Icon::Close, close, MUTED, 1.0));
        if data.translation() {
            x -= 32.0;
            let r = Rect::new(x, 28.0, 30.0, 30.0);
            self.button(
                r,
                7.0,
                if data.has(CAN_COPY) { action::COPY } else { 0 },
                0,
                0.0,
            );
            self.items.push(Primitive::Icon(
                if data.has(COPIED) {
                    Icon::Check
                } else {
                    Icon::Copy
                },
                r,
                if data.has(COPIED) { ACCENT } else { MUTED },
                if data.has(CAN_COPY) { 1.0 } else { 0.36 },
            ));
            let r = Rect::new(x - 32.0, 28.0, 30.0, 30.0);
            self.button(
                r,
                7.0,
                action::PIN,
                ACCENT,
                if data.has(PINNED) { 32.0 / 255.0 } else { 0.0 },
            );
            self.items.push(Primitive::Icon(
                Icon::Pin,
                r,
                if data.has(PINNED) { ACCENT } else { MUTED },
                1.0,
            ));
        }
        if !data.issue() || !data.has(BUSY) {
            self.divider(64.0);
        }
        Some(())
    }

    fn source(
        &mut self,
        data: &Snapshot,
        view: &View,
        f: &mut Fonts,
        y: f32,
        max_height: f32,
    ) -> Option<f32> {
        let raw = data.get(field::SOURCE);
        let line: Vec<u16> = raw
            .iter()
            .map(|&c| if matches!(c, 10 | 13) { 32 } else { c })
            .collect();
        let long = raw.contains(&10)
            || raw.contains(&13)
            || f.layout(&line, Font::Ui, 13., self.width - 80.0, 19.0, 0.0)?
                .height
                > 38.5;
        self.expandable = long;
        self.pairs = long && view.expanded && data.has(HAS_PAIRS) && !view.reading_source;
        let plain = long && view.expanded && !self.pairs;
        let mut width = self.width - 79.0;
        if long {
            width -= 19.0;
            self.items.push(Primitive::Icon(
                Icon::Chevron(view.expanded),
                Rect::new(self.width - 46.0, y + 10.0, 12.0, 12.0),
                MUTED,
                1.0,
            ));
            if data.has(HAS_PAIRS) && !view.expanded {
                let hint = f.line(&wide("对照"), 11.5)?;
                width -= hint.width + 6.0;
                self.label(hint, 45.0 + width + 6.0, y + 20.0, ACCENT);
            }
        }
        let words = wide("双语对照");
        let source = if plain {
            raw
        } else if self.pairs {
            &words
        } else {
            &line
        };
        let cap = if plain { max_height } else { 38.0 };
        let mut label = f.layout(
            source,
            Font::Ui,
            13.0,
            width,
            19.0,
            if plain { 0.0 } else { 38.0 },
        )?;
        if plain && label.height > cap {
            width -= 5.0;
            label = f.layout(source, Font::Ui, 13., width, 19., 0.)?;
        }
        // Keep an English word and its pronunciation together. Do not
        // insert another card or let the phonetic run enter copied text.
        let phonetic = data.get(field::PHONETIC);
        if !long
            && label.height <= 20.0
            && !phonetic.is_empty()
            && data.rows(field::DEFINITION).next().is_none()
        {
            let room = width - label.width - 12.;
            if room > 18. {
                let sound = f.layout(phonetic, Font::Phonetic, 12., room, 19., 0.)?;
                if sound.height <= 20. && sound.width <= room {
                    self.label(sound, 45. + label.width + 12., y + 10., SUBTLE);
                }
            }
        }
        let visible = label.height.min(cap);
        let height = if plain { label.height } else { visible };
        let quote = Rect::new(34.0, y + 9.0, self.width - 68.0, visible + 2.0);
        if long {
            self.buttons.push((action::SOURCE, quote));
        }
        self.fill(
            Rect::new(quote.x, quote.y, 2.0, quote.h),
            0.0,
            0x303546,
            1.0,
        );
        self.items.push(Primitive::Lines(Section {
            at: Area::Source,
            rect: Rect::new(45.0, y + 10.0, width, visible),
            height,
            runs: vec![Run {
                text: label,
                x: 0.0,
                y: 0.0,
                color: MUTED,
                start: 0,
                length: source.len(),
            }],
        }));
        let bottom = y + visible + 20.0;
        self.divider(bottom);
        Some(bottom + 1.)
    }

    fn output(&mut self, data: &Snapshot, f: &mut Fonts, y: f32) -> Option<f32> {
        if self.pairs {
            let mut runs = Vec::new();
            let mut top = 0.0;
            for field in data.pairs() {
                let original = field.tag == field::LEFT;
                let size = if original { 13. } else { 15.5 };
                let line = if original { 19. } else { 24. };
                let text = f.layout(&field.text, Font::Ui, size, self.width - 78.0, line, 0.0)?;
                let height = text.height;
                let start = field.id as usize;
                self.text_len = self.text_len.max(start + field.text.len());
                runs.push(Run {
                    text,
                    x: 0.0,
                    y: top,
                    color: if original { SUBTLE } else { INK },
                    start,
                    length: field.text.len(),
                });
                top += height + if original { 3.0 } else { 12.0 };
            }
            let height = (top - 12.0).max(0.0);
            let visible = height.min(320.0);
            self.items.push(Primitive::Lines(Section {
                at: Area::Output,
                rect: Rect::new(39.0, y + 10.0, self.width - 78.0, visible),
                height,
                runs,
            }));
            return Some(y + 15.0 + visible);
        }
        let (font, size, line) = (Font::Ui, 15.5, 24.);
        let mut width = self.width - 72.0;
        let result = data.get(field::RESULT);
        self.text_len = result.len();
        let mut text = f.layout(result, font, size, width, line, 0.0)?;
        if text.height > 250.0 {
            width -= 5.0;
            text = f.layout(result, font, size, width, line, 0.0)?;
        }
        let height = text.height;
        let visible = height.min(250.);
        self.items.push(Primitive::Lines(Section {
            at: Area::Output,
            rect: Rect::new(36.0, y + 11.0, width, visible),
            height,
            runs: vec![Run {
                text,
                x: 0.0,
                y: 0.0,
                color: INK,
                start: 0,
                length: result.len(),
            }],
        }));
        Some(y + 20.0 + visible)
    }

    fn alternate(data: &Snapshot) -> Option<i32> {
        if data.has(MENU)
            || data.get(field::ERROR).is_empty()
            || !data.value(field::OPTION, action::INSTALL).is_empty()
        {
            return None;
        }
        (action::PROVIDER..=action::PROVIDER + 1)
            .find(|id| !data.value(field::OPTION, *id).is_empty())
    }

    fn error(&mut self, data: &Snapshot, f: &mut Fonts, y: f32) -> Option<f32> {
        let mut top = y + 11.0;
        let mut text = f.layout(
            data.get(field::ERROR),
            Font::Ui,
            12.5,
            self.width - 68.0,
            0.0,
            0.0,
        )?;
        let height = text.height;
        if height > 320.0 {
            text = f.layout(
                data.get(field::ERROR),
                Font::Ui,
                12.5,
                self.width - 68.0,
                0.0,
                320.0,
            )?;
        }
        let install = !data.value(field::OPTION, action::INSTALL).is_empty();
        self.label(
            text,
            34.,
            top,
            if data.has(GUIDANCE) || install {
                DIM
            } else {
                ERROR
            },
        );
        top += height.min(320.0) + 10.0;
        if data.translation() {
            let mut x = 34.0;
            let mut h = 0.0_f32;
            let alternate = Self::alternate(data);
            let recovery = [
                (action::RETRY, "重试"),
                (alternate.unwrap_or(action::ORIGINAL), "复制原文"),
            ];
            let buttons: &[(i32, &str)] = if install {
                &[
                    (action::INSTALL, "下载并翻译"),
                    (action::PROVIDER + 1, "Google 在线"),
                    (action::LICENSE, "模型许可"),
                ]
            } else {
                &recovery
            };
            for &(id, label) in buttons {
                if id == action::RETRY && data.has(GUIDANCE) {
                    continue;
                }
                let override_label = data.value(field::OPTION, id);
                let text = if override_label.is_empty() {
                    f.line(&wide(label), 12.0)?
                } else {
                    f.line(override_label, 12.0)?
                };
                let mut w = text.width + 22.;
                // The neighboring Google and license targets stay put on pause.
                if id == action::INSTALL {
                    w = w.max(f.line(&wide("下载并翻译"), 12.)?.width + 22.);
                }
                if x + w > self.width - 28. && x > 34. {
                    x = 34.;
                    top += h + 5.;
                    h = 0.;
                }
                let r = Rect::new(x, top, w, text.height + 9.);
                self.pill(
                    r,
                    id,
                    text,
                    id == action::INSTALL || (data.has(GUIDANCE) && Some(id) == alternate),
                    false,
                );
                x += r.w + 8.0;
                h = h.max(r.h);
            }
            top += h;
        }
        Some(top + 10.0)
    }

    fn dictionary(&mut self, data: &Snapshot, f: &mut Fonts, y: f32) -> Option<f32> {
        let mut top = y + 9.0;
        let start = self.items.len();
        let phonetic = data.get(field::PHONETIC);
        if !phonetic.is_empty() {
            let text = f.layout(phonetic, Font::Phonetic, 11.5, self.width - 108.0, 0.0, 0.0)?;
            let r = Rect::new(46.0, top, text.width + 14.0, text.height + 5.0);
            self.panel(r, 5.0, 0x0b0c11, 22.0 / 255.0);
            self.center(text, r, MUTED);
            top += r.h;
            if data.rows(field::DEFINITION).next().is_some() {
                top += 7.0;
            }
        }
        for entry in data.rows(field::DEFINITION) {
            let part = data.value(field::POS, entry.id);
            top += 2.0;
            let mut x = 46.0;
            if !part.is_empty() {
                let label = f.line(part, 11.5)?;
                self.label(label, x, top, ACCENT);
                x += 36.0;
            }
            let text = f.layout(&entry.text, Font::Ui, 12.0, self.width - x - 46.0, 0.0, 0.0)?;
            let height = text.height;
            self.label(text, x, top, DIM);
            top += height + 2.0;
        }
        let card = Rect::new(34.0, y, self.width - 68.0, top - y + 9.0);
        self.items
            .insert(start, Primitive::Fill(card, 9.0, 0x0d0f15, 1.0));
        self.items.insert(
            start + 1,
            Primitive::Stroke(card.inset(0.5), 9.0, 0xffffff, 20.0 / 255.0),
        );
        Some(top + 19.0)
    }

    fn footer(&mut self, data: &Snapshot, f: &mut Fonts, y: f32) -> Option<f32> {
        let provider = f.line(data.get(field::STATUS), 12.)?;
        let note = if !data.get(field::NOTE).is_empty() {
            Some(f.line(data.get(field::NOTE), 11.5)?)
        } else {
            None
        };
        let h = (provider.height + 8.)
            .max(26.)
            .max(note.as_ref().map_or(0., |t| t.height));
        let center = y + 1. + h * 0.5;
        let left = 30.;
        let r = Rect::new(
            left,
            y + 1.,
            provider.width + if data.has(DISABLED) { 22. } else { 39. },
            h,
        );
        self.button(
            r,
            6.0,
            if data.has(DISABLED) {
                0
            } else {
                action::SERVICE
            },
            0,
            0.0,
        );
        let dot = if data.has(GUIDANCE) {
            SUBTLE
        } else if !data.get(field::ERROR).is_empty() {
            ERROR
        } else if data.has(CAN_COPY) {
            ACCENT
        } else {
            SUBTLE
        };
        self.fill(Rect::new(35.0, center - 2.5, 5.0, 5.0), 2.5, dot, 1.0);
        let y = center - provider.height * 0.5;
        self.label(provider, 46., y, SUBTLE);
        if !data.has(DISABLED) {
            self.items.push(Primitive::Icon(
                Icon::Chevron(data.has(MENU)),
                Rect::new(r.x + r.w - 19., center - 6., 12., 12.),
                SUBTLE,
                1.,
            ));
        }
        let left = r.x + r.w + 4.;
        let right = self.width - 34.;
        let mut footer_h = h;
        if let Some(note) = note {
            let stacked = note.width > right - left;
            let x = if stacked { 34. } else { right - note.width };
            let y = if stacked {
                footer_h += note.height + 3.;
                y + h + 3.
            } else {
                center - note.height * 0.5
            };
            self.label(
                note,
                x,
                y,
                if data.has(ERROR_NOTE) {
                    ERROR
                } else if data.has(COPIED | GOOD_NOTE) {
                    ACCENT
                } else {
                    SUBTLE
                },
            );
        }
        Some(y + 1. + footer_h + 9.)
    }

    fn menu(&mut self, data: &Snapshot, f: &mut Fonts, y: f32) -> Option<f32> {
        let mut x = 34.0;
        let mut top = y;
        let mut row_height = 0.0;
        for item in data.rows(field::OPTION) {
            if item.id < action::PROVIDER || item.id > action::MODEL + 1 {
                continue;
            }
            let text = f.line(&item.text, 12.0)?;
            let width = text.width + 22.0;
            let height = text.height + 9.0;
            let model = data.value(field::MODEL, item.id);
            if !model.is_empty() {
                top += 2.0;
                let name = f.line(model, 12.0)?;
                let ty = top + (height - name.height) / 2.0;
                self.label(name, 34.0, ty, DIM);
                x = self.width - 36.0 - width;
                let alt = data.value(field::OPTION, action::LICENSE);
                if !alt.is_empty() {
                    let link = f.line(alt, 12.)?;
                    let w = link.width + 18.;
                    self.pill(
                        Rect::new(x - w - 6., top, w, height),
                        if data.has(DISABLED) {
                            0
                        } else {
                            action::LICENSE
                        },
                        link,
                        false,
                        false,
                    );
                }
            } else if x + width > self.width - 28.0 {
                x = 34.0;
                top += row_height;
            }
            let rect = Rect::new(x, top, width, height);
            self.pill(
                rect,
                if data.has(DISABLED) { 0 } else { item.id },
                text,
                false,
                item.text == wide("确认移除"),
            );
            if !model.is_empty() {
                top += height + 2.0;
                x = 34.0;
                row_height = 0.0;
            } else {
                row_height = height;
                x += width + 8.0;
            }
        }
        Some(top + row_height + 12.0)
    }
}
