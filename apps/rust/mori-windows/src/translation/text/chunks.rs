//! Limit inference by visible language, not raw path length. Coordinates
//! remain byte offsets in the reflowed source for bilingual selection.
use std::ops::Range;
const SOFT: usize = 224;
const HARD: usize = 384;

pub(super) struct Line<'a> {
    raw: &'a str,
    protected: Vec<Range<usize>>,
}

fn period(left: &str, tail: &str) -> bool {
    if !tail.starts_with(char::is_whitespace) {
        return false;
    }
    let token = left.split_ascii_whitespace().next_back().unwrap_or("");
    if token.len() == 1 && token.as_bytes()[0].is_ascii_alphabetic() {
        return false;
    }
    ![
        "Mr", "Mrs", "Dr", "Ms", "Prof", "No", "Fig", "e.g", "i.e", "vs",
    ]
    .iter()
    .any(|v| token.eq_ignore_ascii_case(v))
}

impl<'a> Line<'a> {
    pub fn new(raw: &'a str) -> Self {
        let mut protected = Vec::new();
        if raw.len() > SOFT {
            for (part, keep) in super::literals(raw) {
                if keep {
                    let start = part.as_ptr() as usize - raw.as_ptr() as usize;
                    protected.push(start..start + part.len());
                }
            }
        }
        Self { raw, protected }
    }

    pub fn cut(&self, rest: &str) -> usize {
        if rest.len() <= SOFT {
            return rest.len();
        }
        let offset = rest.as_ptr() as usize - self.raw.as_ptr() as usize;
        let mut pi = self.protected.partition_point(|r| r.end <= offset);
        let mut units = 0;
        let (mut end, mut sentence, mut clause, mut space) = (0, 0, 0, 0);
        let mut depth = 0usize;
        let mut instruction = 0;
        while end < rest.len() {
            if let Some(span) = self.protected.get(pi).filter(|r| r.start == offset + end) {
                // A whole literal is usually one short placeholder.
                if units + 4 > HARD {
                    break;
                }
                units += 4;
                end = span.end - offset;
                pi += 1;
                continue;
            }
            let c = rest[end..].chars().next().unwrap();
            let cost = if c.is_ascii_alphanumeric() || c == ' ' {
                1
            } else if c.len_utf8() == 4 {
                5
            } else {
                2
            };
            if units + cost > HARD {
                break;
            }
            units += cost;
            let at = end;
            end += c.len_utf8();
            let tail = &rest[end..];
            if "([{（【“「".contains(c) {
                depth += 1;
            }
            if ")]}）】”」".contains(c) {
                depth = depth.saturating_sub(1);
            }
            if c.is_whitespace() {
                space = end;
            }
            if depth != 0 || tail.is_empty() {
                continue;
            }
            if "。！？；;!?".contains(c) || c == '.' && period(&rest[..at], tail) {
                sentence = end;
            } else if c == '，' || c == ',' && tail.starts_with(char::is_whitespace) {
                if units >= 96 {
                    clause = end;
                }
                // A following prohibition must remain a directive, rather
                // than a description of what the software will not do.
                let next = tail.trim_start();
                if units > 90
                    && ["and do not ", "but do not ", "and never ", "请勿", "但不要"]
                        .iter()
                        .any(|p| next.starts_with(p))
                {
                    instruction = end;
                }
            }
        }
        if units > SOFT && sentence > 0 {
            return sentence;
        }
        if units > SOFT && instruction > 0 {
            return instruction;
        }
        if end == rest.len() {
            return end;
        }
        if clause > 0 {
            return clause;
        }
        if space > 0 {
            return space;
        }
        end
    }
}

#[test]
fn prefer_a_complete_predicate_over_a_character_limit() {
    let s="Although the latest release addresses the issue that previously caused the application to crash when uploading files over a slow connection, users who installed an older version still need to restart the application before the changes will take effect.";
    assert!(s.len() > 224);
    assert_eq!(Line::new(s).cut(s), s.len());
    let mixed=format!("Please see Fig. 3 and section 2.1 (e.g. the new limits, thresholds and deadlines) before you sign the following agreement. {}",s);
    let n = Line::new(&mixed).cut(&mixed);
    assert!(mixed[..n].ends_with("agreement."));
    let instruction = format!("{}, and do not delete the backup.", s.trim_end_matches('.'));
    let n = Line::new(&instruction).cut(&instruction);
    assert_eq!(&instruction[n..], " and do not delete the backup.");
}
