//! Recover soft wraps without editing the original text used by the popup.
use super::han;
use std::borrow::Cow;

pub(super) struct Input<'a> {
    pub text: Cow<'a, str>,
    // Only breakpoints change offsets. All offsets are UTF-8 byte indices.
    shifts: Vec<(usize, usize)>,
}
impl<'a> Input<'a> {
    pub fn new(raw: &'a str) -> Self {
        if !raw.contains(['\r', '\n']) {
            return Self {
                text: Cow::Borrowed(raw),
                shifts: Vec::new(),
            };
        }
        let mut value = String::with_capacity(raw.len());
        let mut shifts = Vec::new();
        let mut prev = "";
        let mut code = false;
        for (i, line) in raw.lines().enumerate() {
            let mut s = line;
            if i != 0 {
                if !code && wraps(prev, s) {
                    while value.ends_with([' ', '\t']) {
                        value.pop();
                    }
                    s = s.trim_start();
                    if value.ends_with('\u{ad}') {
                        value.pop();
                    } else if !value.ends_with('-') && !value.chars().next_back().is_some_and(han) {
                        value.push(' ');
                    }
                } else {
                    value.push('\n');
                }
            }
            if line.trim_start().starts_with("\x60\x60\x60") || line.trim_start().starts_with("~~~")
            {
                code = !code;
            }
            let offset = s.as_ptr() as usize - raw.as_ptr() as usize;
            if offset != value.len() {
                shifts.push((value.len(), offset - value.len()));
            }
            value.push_str(s);
            prev = line;
        }
        Self {
            text: Cow::Owned(value),
            shifts,
        }
    }
    pub fn original_offset(&self, end: usize) -> usize {
        let index = self.shifts.partition_point(|&(at, _)| at <= end);
        end + index.checked_sub(1).map_or(0, |i| self.shifts[i].1)
    }
}

fn structured(s: &str) -> bool {
    let body = s.trim();
    if body.is_empty()
        || s.contains(['\t', '|', '{', '}', '\x60'])
        || s.starts_with("    ")
        || body.starts_with(['#', '>', '•', '●', '▪', '*', '-', '→'])
        || body.contains("  ")
        || body.starts_with("~~~")
    {
        return true;
    }
    let rest = body.trim_start_matches(|c: char| c.is_ascii_digit());
    rest != body && rest.starts_with(['.', ')', '、', '）'])
}
fn wraps(left: &str, right: &str) -> bool {
    if structured(left) || structured(right) {
        return false;
    }
    let a = left.trim_end();
    let b = right.trim_start();
    if a.ends_with([
        '.', '!', '?', ':', ';', '。', '？', '！', '：', '；', '/', '\\',
    ]) {
        return false;
    }
    let last = a.split_whitespace().last().unwrap_or_default();
    if last.contains(['@', '/', '\\']) || b.starts_with("http://") || b.starts_with("https://") {
        return false;
    }
    if a.ends_with(['-', '\u{ad}']) {
        return a
            .chars()
            .rev()
            .nth(1)
            .is_some_and(|c| c.is_ascii_alphabetic())
            && b.starts_with(|c: char| c.is_ascii_lowercase());
    }
    if b.starts_with(|c: char| c.is_ascii_lowercase()) {
        let continuation = matches!(
            last.to_ascii_lowercase().as_str(),
            "a" | "an"
                | "the"
                | "to"
                | "of"
                | "and"
                | "or"
                | "in"
                | "for"
                | "at"
                | "by"
                | "with"
                | "from"
                | "is"
                | "are"
                | "not"
                | "will"
                | "can"
                | "your"
                | "our"
        );
        return continuation || a.len() >= 42 && a.split_whitespace().count() >= 5;
    }
    a.chars().next_back().is_some_and(han) && b.starts_with(han) && a.chars().count() >= 20
}

#[test]
fn soft_breaks_keep_the_display_source_and_structural_boundaries() {
    let s="Your projects follow our subscription-\r\nbased policy. You have at least 30 days to\nkeep them.\n\n1. First item\n2. Second item\nName\tValue\n提交";
    let v = Input::new(s);
    assert_eq!(v.text,"Your projects follow our subscription-based policy. You have at least 30 days to keep them.\n\n1. First item\n2. Second item\nName\tValue\n提交");
    for key in ["based", "keep", "提交"] {
        let end = v.text.find(key).unwrap() + key.len();
        assert_eq!(v.original_offset(end), s.find(key).unwrap() + key.len());
    }
    let code = "Title\nnormal line\n\x60\x60\x60\nreturn a\nword\n\x60\x60\x60";
    assert_eq!(Input::new(code).text, code);
    assert_eq!(Input::new("trans\u{ad}\nlation").text, "translation");
}
