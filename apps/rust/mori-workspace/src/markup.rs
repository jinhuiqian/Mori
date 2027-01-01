//! Task markup uses UTF-16 offsets in the visible text and the original
//! source. Never persist the display projection in place of the user's text.
use std::ops::Range;
pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;
pub const CODE: u8 = 4;
pub const LINK: u8 = 8;
pub const HEADING: u8 = 16;
pub const QUOTE: u8 = 32;
#[derive(Debug)]
pub struct Span {
    pub range: Range<usize>,
    pub style: u8,
    pub url: Option<Range<usize>>,
}
#[derive(Default, Debug)]
pub struct Text {
    pub units: Vec<u16>,
    pub spans: Vec<Span>,
    anchors: Vec<(usize, usize)>,
}
impl Text {
    fn append(&mut self, words: &[u16], src: usize, style: u8, url: Option<Range<usize>>) {
        if words.is_empty() {
            return;
        }
        let start = self.units.len();
        let (at, from) = self.anchors.last().copied().unwrap_or_default();
        if from + (start - at) != src {
            self.anchors.push((start, src))
        }
        self.units.extend_from_slice(words);
        if style != 0 {
            self.spans.push(Span {
                range: start..self.units.len(),
                style,
                url,
            })
        }
    }
    pub fn source_offset(&self, caret: usize) -> usize {
        let at = caret.min(self.units.len());
        let at = if self
            .units
            .get(at)
            .is_some_and(|c| (0xdc00..=0xdfff).contains(c))
        {
            at.saturating_sub(1)
        } else {
            at
        };
        let inside = self
            .spans
            .iter()
            .any(|s| s.range.end == at && s.style & (BOLD | ITALIC | CODE | LINK) != 0);
        let i = self
            .anchors
            .partition_point(|&(p, _)| p < at || !inside && p == at);
        if i == 0 {
            return at;
        }
        let (start, src) = self.anchors[i - 1];
        src + at - start
    }
    pub fn plain(&self) -> String {
        String::from_utf16_lossy(&self.units)
    }
}
fn word(c: u16) -> bool {
    c < 128 && (c as u8).is_ascii_alphanumeric()
}
fn inline(line: &[u16], p: usize, bracket: &mut usize) -> Option<(usize, usize, usize, u8)> {
    let (width, symbol, style) = match line[p] {
        42 if line.get(p + 1) == Some(&42) => (2, 42, BOLD),
        95 if p == 0 || !word(line[p - 1]) => (1, 95, ITALIC),
        96 => (1, 96, CODE),
        91 if p == 0 || line[p - 1] != 33 => {
            if *bracket <= p {
                *bracket = line[p + 1..]
                    .iter()
                    .position(|v| *v == 93)
                    .map_or(line.len(), |v| p + 1 + v)
            }
            let end = *bracket;
            if end == p + 1 || line.get(end + 1) != Some(&40) {
                return None;
            }
            let rest = &line[end + 2..];
            let proto = if rest.starts_with(&[104, 116, 116, 112, 115, 58, 47, 47]) {
                8
            } else if rest.starts_with(&[104, 116, 116, 112, 58, 47, 47]) {
                7
            } else {
                return None;
            };
            let length = rest.iter().position(|v| {
                *v == 41 || char::from_u32(*v as u32).is_some_and(char::is_whitespace)
            })?;
            if rest[length] != 41 || length <= proto {
                return None;
            }
            return Some((p + 1, end, end + 3 + length, LINK));
        }
        _ => return None,
    };
    let start = p + width;
    let end = start + line[start..].iter().position(|v| *v == symbol)?;
    if end == start
        || width == 2 && line.get(end + 1) != Some(&42)
        || style == ITALIC && line.get(end + 1).is_some_and(|v| word(*v))
    {
        return None;
    }
    Some((start, end, end + width, style))
}
fn line(output: &mut Text, source: &[u16], base: usize) {
    let skip_spaces = |pos: usize| pos + source[pos..].iter().take_while(|&&v| v == 32).count();
    let hashes = source.iter().take_while(|&&v| v == 35).count();
    let (mut p, style) = if (1..=3).contains(&hashes) && source.get(hashes) == Some(&32) {
        (skip_spaces(hashes), HEADING)
    } else if source.starts_with(&[62, 32]) {
        (skip_spaces(1), QUOTE)
    } else {
        (0, 0)
    };
    if source[p..].starts_with(&[45, 32]) {
        let end = skip_spaces(p + 1);
        output.append(&[0x2022, 32], base + end - 2, style, None);
        p = end;
    }
    let (mut start, mut closing) = (p, 0);
    while p < source.len() {
        if let Some((a, b, next, kind)) = inline(source, p, &mut closing) {
            output.append(&source[start..p], base + start, style, None);
            output.append(
                &source[a..b],
                base + a,
                style | kind,
                (kind == LINK).then(|| base + b + 2..base + next - 1),
            );
            p = next;
            start = p;
        } else {
            p += 1
        }
    }
    output.append(&source[start..], base + start, style, None);
}
pub fn parse(text: &str) -> Text {
    let source = text.encode_utf16().collect::<Vec<_>>();
    let mut out = Text {
        units: Vec::with_capacity(source.len()),
        ..Default::default()
    };
    let mut pos = 0;
    while pos < source.len() {
        let n = source[pos..]
            .iter()
            .position(|v| matches!(v, 10 | 13))
            .unwrap_or(source.len() - pos);
        line(&mut out, &source[pos..pos + n], pos);
        pos += n;
        if pos == source.len() {
            break;
        }
        out.append(&[10], pos, 0, None);
        pos += if source[pos..].starts_with(&[13, 10]) {
            2
        } else {
            1
        };
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn task_projection_preserves_source_carets_and_link_boundaries() {
        let raw = "## **进度😀**\r\n> - _明天_ \u{60}提交\u{60} [详情](https://example.org/a) 后续";
        let t = parse(raw);
        assert_eq!(t.plain(), "进度😀\n• 明天 提交 详情 后续");
        assert_eq!(t.source_offset(0), 5);
        assert_eq!(t.source_offset(3), 7);
        assert_eq!(t.source_offset(4), 9);
        assert_eq!(
            t.source_offset(5),
            raw.split('-').next().unwrap().encode_utf16().count()
        );
        assert_eq!(t.source_offset(t.units.len()), raw.encode_utf16().count());
        assert_eq!(t.spans[0].style, HEADING | BOLD);
        let url = t.spans.iter().find_map(|s| s.url.clone()).unwrap();
        assert_eq!(
            String::from_utf16(&raw.encode_utf16().collect::<Vec<_>>()[url]).unwrap(),
            "https://example.org/a"
        );
        let invalid = "foo_bar_baz **半段 ![图](https://a) [x](file:///a)";
        assert_eq!(parse(invalid).plain(), invalid);
    }
}
