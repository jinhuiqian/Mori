//! Shared visible-text highlighting. Keep only offsets, never a
//! second copy of a note. DirectWrite consumes UTF-16 positions.
use crate::graphics::Canvas;
use std::{
    cell::RefCell,
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
    sync::Arc,
};
use unicode_segmentation::UnicodeSegmentation;
type Ranges = Arc<[Range<u32>]>;

#[derive(Default)]
pub(crate) struct Marks {
    terms: Vec<String>,
    cache: RefCell<HashMap<u64, Ranges>>,
    // Visible excerpt only, no full text or protected rows.
    lines: RefCell<HashMap<Arc<str>, (u32, u32, Option<Arc<str>>)>>,
}
impl Marks {
    pub fn reset(&mut self, terms: &[&str]) {
        self.cache.get_mut().clear();
        self.lines.get_mut().clear();
        self.terms = terms
            .iter()
            .filter(|t| !t.is_empty())
            .take(8)
            .map(|s| (*s).into())
            .collect();
    }
    pub fn active(&self) -> bool {
        !self.terms.is_empty()
    }
    pub fn for_label(&self, text: &str) -> Ranges {
        let label = &text[..text.floor_char_boundary(4096)];
        let mut hash = DefaultHasher::new();
        label.hash(&mut hash);
        let key = hash.finish();
        let mut saved = self.cache.borrow_mut();
        if let Some(found) = saved.get(&key) {
            return found.clone();
        }
        let hits = self.find(label);
        if saved.len() >= 128 {
            saved.clear();
        }
        saved.insert(key, hits.clone());
        hits
    }
    pub fn fit_preview(
        &self,
        id: &Arc<str>,
        c: &mut Canvas,
        text: &str,
        width: f32,
        em: f32,
        mono: bool,
    ) -> Option<Arc<str>> {
        let w = width.to_bits();
        let scale = c.text_scale().to_bits();
        let mut lines = self.lines.borrow_mut();
        if let Some((last, prior, preview)) = lines.get(id) {
            if *last == w && *prior == scale {
                return preview.clone();
            }
        }
        let preview = if c.preview_fits(text, width, em, mono) {
            None
        } else {
            self.compact(text, |s| c.preview_fits(s, width, em, mono))
        };
        if lines.len() >= 96 {
            lines.clear();
        }
        lines.insert(id.clone(), (w, scale, preview.clone()));
        preview
    }
    pub(crate) fn compact(
        &self,
        text: &str,
        mut fits: impl FnMut(&str) -> bool,
    ) -> Option<Arc<str>> {
        let hits = self.for_label(text);
        if hits.is_empty() {
            return None;
        }
        let mut edges = vec![(0usize, 0u32)];
        for (at, g) in text.grapheme_indices(true) {
            edges.push((
                at + g.len(),
                edges.last()?.1 + g.encode_utf16().count() as u32,
            ));
        }
        let mut anchors = Vec::new();
        for span in hits.iter() {
            let left = edges.partition_point(|p| p.1 < span.start);
            let right = edges.partition_point(|p| p.1 < span.end);
            let (from, to) = (edges.get(left)?.0, edges.get(right)?.0);
            let word = &text[from..to];
            if anchors
                .iter()
                .any(|&(_, _, seen): &(usize, usize, &str)| word.eq_ignore_ascii_case(seen))
            {
                continue;
            }
            anchors.push((left, right, word));
            if anchors.len() == 4 {
                break;
            }
        }
        for pad in [6, 3, 1, 0] {
            let mut piece = String::new();
            let mut end = 0;
            for &(left, right, _) in &anchors {
                let a = edges[left.saturating_sub(pad)].0;
                let b = edges[(right + pad).min(edges.len() - 1)].0;
                if a > end {
                    if !piece.is_empty() {
                        piece.push_str(" … ")
                    } else {
                        piece.push('…');
                    }
                }
                let start = end.max(a);
                if b > start {
                    let part = &text[start..b];
                    piece.push_str(if a > end {
                        part.trim_start_matches([' ', '…'])
                    } else {
                        part
                    });
                }
                end = b;
            }
            if end < text.len() && !piece.ends_with('…') {
                piece.push('…');
            }
            if fits(&piece) {
                return Some(piece.into());
            }
        }
        // If even the terms alone exceed the slot, begin at the first hit.
        let start = edges.get(anchors.first()?.0)?.0;
        (start > 0).then(|| format!("…{}", &text[start..]).into())
    }
    fn find(&self, text: &str) -> Ranges {
        let mut mapped = Vec::new();
        let mut folded = String::with_capacity(text.len());
        let mut units = 0u32;
        for group in text.graphemes(true) {
            folded.extend(group.chars().flat_map(char::to_lowercase));
            units += group.encode_utf16().count() as u32;
            mapped.push((folded.len(), units));
        }
        let mut found = vec![];
        for term in &self.terms {
            for (byte, part) in folded.match_indices(term.as_str()).take(4) {
                let start = mapped.partition_point(|&(end, _)| end <= byte);
                let last = mapped.partition_point(|&(end, _)| end < byte + part.len());
                let from = if start == 0 { 0 } else { mapped[start - 1].1 };
                if let Some(&(_, to)) = mapped.get(last) {
                    found.push(from..to);
                }
            }
        }
        found.sort_unstable_by_key(|span| span.start);
        let mut result: Vec<Range<u32>> = vec![];
        for span in found {
            if let Some(previous) = result.last_mut().filter(|v| v.end >= span.start) {
                previous.end = previous.end.max(span.end)
            } else {
                result.push(span);
            }
        }
        result.into()
    }
}
#[test]
fn hit_runs_follow_actual_utf16_and_merge_overlapping_terms() {
    let mut marks = Marks::default();
    marks.reset(&["i", "报告", "报", "😀", "k"]);
    assert_eq!(&*marks.for_label("İ x 😀报告 K"), &[0..1, 4..8, 9..10]);
    marks.reset(&["👩"]);
    assert_eq!(&*marks.for_label("👩‍💻"), &[0..5]);
    marks.reset(&["spring", "复核"]);
    let compact = marks
        .compact(
            "Spring 客户交付验收文件 … 其他内容今天需要复核。",
            |v| v.chars().count() <= 16,
        )
        .unwrap();
    assert!(compact.contains("Spring") && compact.contains("复核"));
    marks.reset(&[]);
    assert!(marks.for_label("👩‍💻").is_empty());
}
