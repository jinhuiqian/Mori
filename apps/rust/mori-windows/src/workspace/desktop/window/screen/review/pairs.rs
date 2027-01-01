//! The same DirectWrite geometry drives highlighting, hit testing and
//! scroll extent. Layout is retained only while the comparison is open.
use super::*;
use crate::graphics::DocumentText;
use std::ops::Range;
struct Run {
    y: f32,
    text: DocumentText,
    translated: bool,
    range: Range<usize>,
}
#[derive(Default)]
pub(super) struct Pairs {
    shape: Option<(u32, usize, usize)>,
    items: Vec<Run>,
    text: Vec<u16>,
    rules: Vec<f32>,
    height: f32,
    from: usize,
    to: usize,
    pub dragging: bool,
}
impl Pairs {
    pub fn layout(&mut self, c: &mut Canvas, width: f32, original: &[Line], translated: &[Line]) {
        let shape = (width.to_bits(), original.len(), translated.len());
        if self.shape == Some(shape) {
            return;
        }
        *self = Self::default();
        self.shape = Some(shape);
        let mut y = 10.;
        for (i, line) in original.iter().enumerate() {
            if i > 0 {
                self.rules.push(y);
                y += 1.;
            }
            y += 14.;
            let result = translated.get(i);
            let show_source = result.is_none_or(|v| v.text != line.text);
            for (value, is_translation) in [
                (show_source.then_some(&line.text), false),
                (result.map(|v| &v.text), true),
            ] {
                let Some(value) = value else {
                    continue;
                };
                let Some(doc) = c.bilingual(value, width, if is_translation { 17. } else { 14. })
                else {
                    continue;
                };
                if !self.text.is_empty() {
                    self.text.extend([13, 10]);
                }
                let begin = self.text.len();
                self.text.extend(value.encode_utf16());
                if show_source && is_translation {
                    y += 5.;
                }
                let h = doc.height;
                self.items.push(Run {
                    y,
                    text: doc,
                    translated: is_translation,
                    range: begin..self.text.len(),
                });
                y += h;
            }
            y += 14.;
        }
        self.height = y + 10.;
    }
    pub fn measured(&self, width: f32, original: usize, translated: usize) -> Option<f32> {
        (self.shape == Some((width.to_bits(), original, translated))).then_some(self.height)
    }
    pub fn max_scroll(&self, b: R) -> f32 {
        (self.height - b.h).max(0.)
    }
    fn selection(&self) -> Range<usize> {
        self.from.min(self.to)..self.from.max(self.to)
    }
    pub fn has_selection(&self) -> bool {
        self.from != self.to
    }
    pub fn selected(&self) -> String {
        String::from_utf16_lossy(self.text.get(self.selection()).unwrap_or_default())
    }
    pub fn all(&mut self) {
        self.dragging = false;
        self.from = 0;
        self.to = self.text.len();
    }
    fn offset(&self, x: f32, y: f32) -> usize {
        let i = self.items.partition_point(|r| r.y + r.text.height < y);
        let Some(row) = self.items.get(i) else {
            return self.text.len();
        };
        if y < row.y {
            return row.range.start;
        }
        let caret = row.text.offset(x, y - row.y).min(row.range.len());
        row.range.start + caret
    }
    pub fn pointer(&mut self, b: R, scroll: f32, x: f32, y: f32, first: bool) {
        self.to = self.offset(x - b.x - 23., y - b.y + scroll);
        if first {
            self.from = self.to;
            self.dragging = true;
        }
    }
    pub fn paint(&self, c: &mut Canvas, b: R, scroll: f32) {
        let x = b.x + 23.;
        let top = b.y - scroll;
        let active = self.selection();
        for rule in self
            .rules
            .iter()
            .skip_while(|v| **v < scroll)
            .take_while(|v| **v < scroll + b.h)
        {
            c.round_a(r(x, top + rule, b.w - 46., 1.), 0., 0xffffff, 34. / 255.);
        }
        let i = self
            .items
            .partition_point(|item| item.y + item.text.height < scroll);
        for run in self
            .items
            .iter()
            .skip(i)
            .take_while(|item| item.y < scroll + b.h)
        {
            let start = active
                .start
                .saturating_sub(run.range.start)
                .min(run.range.len());
            let end = active
                .end
                .saturating_sub(run.range.start)
                .min(run.range.len());
            c.draw_document_text(
                &run.text,
                x,
                top + run.y,
                if run.translated { 0xf4f6fa } else { 0xb5bbca },
                start..end,
                0x34517e,
            );
        }
    }
}
