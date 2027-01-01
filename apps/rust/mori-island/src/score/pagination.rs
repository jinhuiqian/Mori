//! Phrase pagination and timing. DirectWrite supplies shaped clusters and
//! final hit positions. Every chosen boundary stays on a full glyph cluster.
use super::equals;
use crate::{motion::smooth as ramp, timeline::Word};

extern "C" {
    fn iswdigit(c: u16) -> i32;
}
pub(super) fn whitespace(c: u16) -> bool {
    unsafe { super::iswspace(c) != 0 }
}
fn digit(c: u16) -> bool {
    unsafe { iswdigit(c) != 0 }
}
fn latin(c: u16) -> bool {
    matches!(c,65..=90|97..=122|0xc0..=0x024f) || digit(c)
}

#[inline]
fn in_set(set: &str, c: u16) -> bool {
    set.encode_utf16().any(|x| x == c)
}

fn pause(text: &[u16], at: usize, space: bool) -> f32 {
    if at == 0 || at >= text.len() {
        return 0.;
    }
    let mut tail = at;
    while tail > 0 && whitespace(text[tail - 1]) {
        tail -= 1;
    }
    if tail == 0 {
        return -1.;
    }
    let (left, right) = (text[tail - 1], text[at]);
    if in_set("，。！？、；：,.!?;:…」』）)]’”》", right) || in_set("「『（([‘“《", left)
    {
        return -1.;
    }
    if in_set("。！？!?；;…", left) {
        return 1.;
    }
    if in_set("，、：,.:", left) {
        if tail == at && at > 1 && digit(text[at - 2]) && digit(right) {
            return -1.;
        }
        return 0.94;
    }
    if space || tail < at {
        let mut begin = tail;
        while begin != 0 && tail - begin < 5 && !whitespace(text[begin - 1]) {
            begin -= 1;
        }
        for part in ["a", "an", "the", "of", "to", "in", "on", "for", "with"] {
            if equals(&text[begin..tail], part) {
                return -0.2;
            }
        }
        return 0.72;
    }
    if latin(left) && (latin(right) || in_set("'’", right)) || in_set("'’", left) && latin(right)
    {
        return -1.;
    }
    if in_set("了的着过们吗么呢啊吧呀嘛", right) {
        return -0.76;
    }
    if left == right || in_set("把被在跟向从给对让很最更和与的", left) {
        return -0.62;
    }
    for word in [
        "如果", "可是", "但是", "直到", "后来", "因为", "所以", "还是", "只是", "就算", "终于",
        "于是", "然后", "却又", "是否", "每次",
    ] {
        if equals(&text[at..(at + 2).min(text.len())], word) {
            return 0.77;
        }
        if equals(&text[at - 1..at + 1], word) {
            return -0.92;
        }
    }
    if at + 1 < text.len() {
        if text[at + 1] == 0x7684 {
            return -0.72;
        }
        if in_set("进出回向给到开", text[at + 1]) && (0x4e00..=0x9fff).contains(&right) {
            return 0.55;
        }
    }
    if in_set("和与把将让", right) {
        return 0.32;
    }
    0.
}

pub(super) fn tracking(text: &[u16]) -> f32 {
    let mut units = 0.;
    for &c in text {
        if matches!(c,0xdc00..=0xdfff|0x0300..=0x036f|0xfe0f) {
            continue;
        }
        units += if whitespace(c) {
            0.28
        } else if c >= 0x2e80 {
            1.
        } else {
            0.55
        };
    }
    0.032 * (1. - ramp((units - 3.) / 4.)) - 0.024 * ramp((units - 10.) / 8.)
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct Page {
    pub(super) begin: u32,
    pub(super) end: u32,
    pub(super) at: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(super) struct Cluster {
    pub(super) width: f32,
    pub(super) len: u16,
    pub(super) wrap: bool,
    pub(super) space: bool,
}

pub(super) struct Layout<'a> {
    pub(super) text: &'a [u16],
    pub(super) clusters: &'a [Cluster],
    pub(super) words: &'a [Word],
}

#[repr(C)]
pub(super) struct Timing {
    pub(super) start: i32,
    pub(super) enter: i32,
    pub(super) end: i32,
    pub(super) sung_end: i32,
    pub(super) limit: i32,
    pub(super) timed: bool,
}
#[derive(Clone, Copy)]
struct Cut {
    offset: u32,
    from: usize,
    width: f32,
    cost: f32,
    best: f32,
    at: i32,
}

fn cut_time(cut: &mut Cut, words: &[Word], timing: &Timing, total: f32) {
    let sung_end = if timing.sung_end > timing.start {
        timing.sung_end.min(timing.end)
    } else {
        timing.end
    };
    let mut at =
        timing.start + ((sung_end - timing.start) as f32 * cut.width / total).round() as i32;
    if timing.timed {
        let index = words.partition_point(|w| w.offset.saturating_add(w.length) <= cut.offset);
        if let Some(w) = words.get(index) {
            at = w.start;
            if w.offset < cut.offset && w.length > 0 {
                cut.cost += 2.8;
                let split = i64::from(w.end - w.start) * i64::from(cut.offset - w.offset)
                    / i64::from(w.length);
                at += split as i32;
            } else if index != 0 {
                let gap = w.start - words[index - 1].end;
                cut.cost -= 0.72 * ramp((gap as f32 - 70.) / 220.);
                at -= (gap / 2).clamp(0, 120);
            }
        }
    }
    cut.at = at.clamp(timing.enter, timing.end - 1);
}

impl Layout<'_> {
    pub(super) fn split(&self, t: &Timing, out: &mut [Page]) -> usize {
        let count = self.clusters.len();
        if count == 0 || t.limit <= 0 || t.end <= t.enter {
            return 0;
        }
        let limit = t.limit as f32;
        let mut cuts = vec![
            Cut {
                offset: 0,
                from: 0,
                width: 0.,
                cost: 0.,
                best: f32::MAX,
                at: 0
            };
            count + 1
        ];
        for (i, c) in self.clusters.iter().enumerate() {
            cuts[i + 1].offset = cuts[i].offset + u32::from(c.len);
            cuts[i + 1].width = cuts[i].width + c.width;
        }
        let total = cuts[count].width;
        if total <= limit {
            out[0] = Page {
                begin: 0,
                end: cuts[count].offset,
                at: t.enter,
            };
            return 1;
        }
        let goal = total / (total / limit).ceil();
        cuts[0].at = t.enter;
        cuts[0].best = 0.;
        cuts[count].at = t.end;
        for i in 1..=count {
            if i < count && self.clusters[i].space {
                continue;
            }
            let mut cut = cuts[i];
            if i < count {
                let before = self.clusters[i - 1];
                let pause = pause(self.text, cut.offset as usize, before.space);
                cut.cost = if pause <= -0.9 { 7. } else { -0.65 * pause };
                if !before.wrap {
                    cut.cost += 1.65;
                }
                cut_time(&mut cut, self.words, t, total);
            }
            let mut ink = i;
            while ink > 0 && self.clusters[ink - 1].space {
                ink -= 1;
            }
            for j in (0..ink).rev() {
                let start = cuts[j];
                let length = cuts[ink].width - start.width;
                if length > limit && j + 1 < ink {
                    break;
                }
                if start.best == f32::MAX {
                    continue;
                }
                let balance = (length - goal) / goal;
                let short = 1. - ramp(((cut.at - start.at) as f32 - 190.) / 370.);
                let mut cost = start.best + 2.1 + cut.cost + 2.2 * balance * balance + short * 1.45;
                if length < 0.45 * goal {
                    cost += 2.;
                }
                if cost < cut.best {
                    cut.best = cost;
                    cut.from = j;
                }
            }
            cuts[i] = cut;
        }
        let mut n = 0;
        let mut current = count;
        while current > 0 {
            let end = cuts[current];
            let start = cuts[end.from];
            out[n] = Page {
                begin: start.offset,
                end: end.offset,
                at: start.at,
            };
            n += 1;
            current = end.from;
        }
        out[..n].reverse();
        let step = 160.min((t.end - t.enter) / (2 * n as i32));
        for i in 1..n {
            let last = t.end - (n - i) as i32 * step;
            out[i].at = out[i].at.clamp(out[i - 1].at + step, last);
        }
        n
    }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub(super) struct Mark {
    pub(super) left: f32,
    pub(super) right: f32,
    pub(super) start: i32,
    pub(super) end: i32,
    pub(super) order: f32,
    pub(super) interval: f32,
    pub(super) offset: u32,
    pub(super) echo_start: i32,
    pub(super) echo_end: i32,
}

impl Layout<'_> {
    pub(super) fn groups(
        &self,
        width: f32,
        em: f32,
        start: i32,
        end: i32,
        mut hit: impl FnMut(u32) -> Option<f32>,
        groups: &mut [Mark; 6],
    ) -> usize {
        let mut choices = Vec::new();
        let mut x = 0.;
        let mut cursor = 0usize;
        for (i, c) in self.clusters.iter().enumerate() {
            x += c.width;
            cursor += usize::from(c.len);
            if cursor >= self.text.len()
                || i + 1 == self.clusters.len()
                || self.clusters[i + 1].space
                || !c.wrap && !c.space
            {
                continue;
            }
            let score = pause(self.text, cursor, c.space);
            if score > -0.9 {
                choices.push((x, score, cursor as u32));
            }
        }
        let mut from = 0.;
        let mut delay = 0.;
        let mut count = 0;
        let ideal = (3.65 * em).max(width / 5.75);
        let mark = |left, right, order| Mark {
            left,
            right,
            start,
            end,
            order,
            echo_start: -1,
            echo_end: -1,
            ..Mark::default()
        };
        while width - from > 3.7 * em && count < 5 {
            let mut best = None;
            let mut cost = 1.05;
            for &(at, weight, offset) in &choices {
                let size = at - from;
                if size < 1.6 * em || width - at < 1.65 * em {
                    continue;
                }
                if size > ideal * 1.82 {
                    break;
                }
                let value = (size - ideal).abs() / ideal - 0.79 * weight;
                if value < cost {
                    cost = value;
                    best = Some((at, weight, offset));
                }
            }
            let Some((at, weight, offset)) = best else {
                break;
            };
            let Some(px) = hit(offset) else { return 0 };
            if !px.is_finite() || (px - at).abs() > em * 0.2 || px <= from || px >= width {
                return 0;
            }
            groups[count] = mark(from, px, delay);
            count += 1;
            delay += 0.55 + 0.45 * (px - from) / ideal + 0.64 * weight.max(0.);
            from = px;
        }
        if count == 0 {
            return 0;
        }
        groups[count] = mark(from, width, delay);
        count += 1;
        for group in &mut groups[..count] {
            group.order /= delay
        }
        count
    }
}

// Playback order is assigned before sorting by visual position.
pub(super) fn finish_marks(marks: &mut [Mark], width: f32) {
    let n = marks.len();
    if n == 0 {
        return;
    }
    for i in 0..n {
        let end = marks.get(i + 1).map_or(marks[i].end, |next| next.start);
        marks[i].order = if n > 1 { i as f32 / (n - 1) as f32 } else { 0. };
        marks[i].interval = (end - marks[i].start).clamp(80, 1200) as f32;
    }
    marks.sort_by(|a, b| a.left.total_cmp(&b.left));
    for i in 1..n {
        let point = (marks[i - 1].right + marks[i].left) * 0.5;
        marks[i - 1].right = point;
        marks[i].left = point;
    }
    marks[0].left = 0.;
    marks[n - 1].right = width;
}

#[cfg(test)]
mod tests {
    use super::*;
    fn encode(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }
    #[test]
    fn phrase_breaks_respect_words_decimal_points_and_modifiers() {
        assert_eq!(pause(&encode("15.23"), 3, false), -1.);
        assert_eq!(pause(&encode("the river"), 4, true), -0.2);
        assert_eq!(pause(&encode("等到，后来"), 3, false), 0.94);
        assert_eq!(pause(&encode("等直到"), 2, false), -0.92);
        assert_eq!(pause(&encode("他的书"), 1, false), -0.76);
    }
    #[test]
    fn supplementary_clusters_remain_whole() {
        let text = encode("海🌅风景");
        let c = |len| Cluster {
            width: 22.,
            len,
            wrap: true,
            space: false,
        };
        let clusters = [c(1), c(2), c(1), c(1)];
        let mut pages = [Page::default(); 4];
        let t = Timing {
            start: 1000,
            enter: 900,
            end: 5000,
            sung_end: 4100,
            limit: 45,
            timed: false,
        };
        let n = Layout {
            text: &text,
            clusters: &clusters,
            words: &[],
        }
        .split(&t, &mut pages);
        assert!(n >= 2);
        assert!(pages[..n].iter().all(|p| p.begin != 2 && p.end != 2));
        assert_eq!(pages[n - 1].end, 5);
        assert!(pages[..n].windows(2).all(|p| p[0].at < p[1].at));
    }
}
