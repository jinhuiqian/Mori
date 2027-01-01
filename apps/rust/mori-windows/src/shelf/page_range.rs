//! One grammar for the shelf preview and the final PDF export. Check the
//! actual document length only on the worker, never while typing.
use std::collections::HashSet;
const RANGE: &str = "请检查页码范围和顺序，例如 1,3-5。";
pub(crate) const LIMIT: &str = "一次最多处理 1000 页。";
pub(crate) fn pages(ranges: &str, count: usize) -> Result<Vec<usize>, &'static str> {
    let mut result = vec![];
    let mut seen = HashSet::new();
    let number = |s: &str| {
        let number = s
            .trim()
            .parse::<usize>()
            .ok()
            .filter(|n| *n > 0 && s.trim().bytes().all(|c| c.is_ascii_digit()))
            .ok_or(RANGE)?;
        if number > count {
            Err("页码超出了这份 PDF 的总页数。")
        } else {
            Ok(number)
        }
    };
    let normalized = ranges
        .chars()
        .map(|ch| match ch {
            '０'..='９' => char::from(b'0' + (ch as u32 - '０' as u32) as u8),
            '，' | '、' | ';' | '；' => ',',
            '–' | '—' | '－' | '~' | '～' | '至' => '-',
            other => other,
        })
        .collect::<String>();
    for item in normalized.split(',') {
        let mut parts = item.split('-');
        let start = number(parts.next().ok_or(RANGE)?)?;
        let end = parts.next().map(number).transpose()?.unwrap_or(start);
        if end < start || parts.next().is_some() {
            return Err(RANGE);
        }
        for n in start..=end {
            if !seen.insert(n) {
                return Err("页码重复，请检查后重试。");
            }
            if result.len() >= 1000 {
                return Err(LIMIT);
            }
            result.push(n - 1);
        }
    }
    Ok(result)
}
