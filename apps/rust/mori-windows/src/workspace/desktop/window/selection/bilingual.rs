//! Local translation reports exact UTF-8 segment boundaries. DirectWrite
//! selection indices are UTF-16 offsets in the joined bilingual text.
use super::*;
#[derive(Default)]
pub(super) struct Pairs {
    joined: String,
    parts: Vec<(i32, i32, std::ops::Range<usize>)>,
}
impl Pairs {
    pub fn build(source: &str, output: &str, stops: &[(usize, usize)]) -> Self {
        if !(2..=3000).contains(&stops.len()) || stops.last() != Some(&(source.len(), output.len()))
        {
            return Self::default();
        }
        let (mut left, mut right, mut offset) = (0, 0, 0);
        let mut result = Self::default();
        for &(a, b) in stops {
            let (Some(src), Some(dst)) = (source.get(left..a), output.get(right..b)) else {
                return Self::default();
            };
            if a <= left || b <= right {
                return Self::default();
            }
            let (original, translation) = (src.trim(), dst.trim());
            for (kind, s) in [(field::LEFT, original), (field::RIGHT, translation)] {
                if s.is_empty() || kind == field::LEFT && original == translation {
                    continue;
                }
                if !result.joined.is_empty() {
                    result.joined.push_str("\r\n");
                    offset += 2
                }
                let start = result.joined.len();
                result.joined.push_str(s);
                result
                    .parts
                    .push((kind, offset, start..result.joined.len()));
                offset += s.encode_utf16().count() as i32;
            }
            (left, right) = (a, b);
        }
        result
    }
    pub fn available(&self) -> bool {
        !self.parts.is_empty()
    }
    pub fn write(&self, put: impl Fn(i32, i32, &str) -> bool) -> bool {
        self.parts
            .iter()
            .all(|(kind, pos, range)| put(*kind, *pos, &self.joined[range.clone()]))
    }
}
pub(super) fn fragment(card: &Card, action_id: i32, from: i32, to: i32) -> Option<String> {
    if action_id != action::ORIGINAL && card.unfinished && from == 0 && to == 0 {
        return None;
    }
    let s = match action_id {
        action::ORIGINAL => &card.source,
        action::COPY_PAIR => &card.pairs.joined,
        action::COPY => &card.body,
        _ => return None,
    };
    let text = if from == 0 && to == 0 && !card.pending {
        s.clone()
    } else if from >= 0 && to > from {
        let units = s.encode_utf16().collect::<Vec<_>>();
        String::from_utf16(units.get(from as usize..to as usize)?).ok()?
    } else {
        return None;
    };
    (!text.trim().is_empty() && !text.contains('\0')).then_some(text)
}

#[test]
fn ranges_preserve_pairs_and_reject_split_surrogates() {
    let original = "hello\r\n🙂world!";
    let out = "你好\n🙂世界！";
    let ends = [(5, 6), (original.len(), out.len())];
    let mut card = Card {
        source: original.into(),
        body: out.into(),
        pairs: Pairs::build(original, out, &ends),
        ..Default::default()
    };
    assert_eq!(card.pairs.joined, "hello\r\n你好\r\n🙂world!\r\n🙂世界！");
    assert_eq!(
        fragment(&card, action::COPY_PAIR, 7, 9).as_deref(),
        Some("你好")
    );
    assert_eq!(fragment(&card, action::COPY, 3, 5).as_deref(), Some("🙂"));
    assert_eq!(
        fragment(
            &card,
            action::COPY_PAIR,
            card.pairs.parts[3].1,
            card.pairs.parts[3].1 + 4
        )
        .as_deref(),
        Some("🙂世界")
    );
    assert!(fragment(&card, action::COPY, 4, 5).is_none());
    assert!(fragment(&card, action::COPY, 3, 100).is_none());
    assert!(!Pairs::build(original, out, &[(2, 1), ends[1]]).available());
    card.pending = true;
    assert!(fragment(&card, action::COPY, 0, 0).is_none());
}
