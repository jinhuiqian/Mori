//! Local copies of ordinary history text. No URL is fetched, and a no-op
//! never creates a second copy action. The caller owns the original row.
use std::collections::HashSet;
pub const LINKS: i32 = 1;
pub const JOIN: i32 = 2;
pub const MARKDOWN: i32 = 4;
const MAX: usize = 128 * 1024;

pub fn argb(text: &[u16]) -> Option<u32> {
    let s = super::trim(text, super::space);
    if !super::color(s) {
        return None;
    }
    let raw = String::from_utf16(s).ok()?;
    if let Some(hex) = raw.strip_prefix('#') {
        let n = u32::from_str_radix(hex, 16).ok()?;
        return Some(match hex.len() {
            3 => 0xff000000 | ((n >> 8) * 17 << 16) | (((n >> 4) & 15) * 17 << 8) | ((n & 15) * 17),
            6 => 0xff000000 | n,
            _ => n,
        });
    }
    let mut fields = raw
        .split_once('(')?
        .1
        .strip_suffix(')')?
        .split(',')
        .map(str::trim);
    let r = fields.next()?.parse::<u8>().ok()? as u32;
    let g = fields.next()?.parse::<u8>().ok()? as u32;
    let b = fields.next()?.parse::<u8>().ok()? as u32;
    let alpha = fields
        .next()
        .unwrap_or("1")
        .parse::<f64>()
        .ok()?
        .clamp(0., 1.);
    Some(((alpha * 255.).round() as u32) << 24 | r << 16 | g << 8 | b)
}

/// Presentation metadata for a public clipboard item saved as a script.
/// Only a short prefix is inspected. The command is never run.
pub fn script_language(raw: &str) -> &'static str {
    let text = &raw[..raw.char_indices().nth(2048).map_or(raw.len(), |s| s.0)];
    let text = text.trim_start();
    let line = text.lines().next().unwrap_or_default();
    let lower = line.to_ascii_lowercase();
    let head = lower.split_whitespace().next().unwrap_or_default();
    let rest = lower.get(head.len()..).unwrap_or_default().trim_start();
    if matches!(head, "select" | "update")
        || head == "delete" && rest.starts_with("from ")
        || head == "insert" && rest.starts_with("into ")
        || head == "create" && (rest.starts_with("view ") || rest.starts_with("table "))
        || head == "with" && rest.split_whitespace().nth(1) == Some("as")
    {
        "sql"
    } else if line.starts_with("#!") && line.contains("python")
        || line.starts_with("from ") && line.contains(" import ")
        || (line.starts_with("def ") || line.starts_with("async def ")) && line.contains('(')
        || line
            .strip_prefix("print")
            .is_some_and(|v| v.trim_start().starts_with('('))
    {
        "python"
    } else if matches!(head, "const" | "let" | "function")
        || head == "export" && (rest.starts_with("const ") || rest.starts_with("default "))
        || line.starts_with("console.log(")
    {
        "javascript"
    } else if matches!(head, "powershell" | "pwsh" | "write-host")
        || head
            .strip_prefix("get-")
            .is_some_and(|v| !v.is_empty() && v.bytes().all(|c| c.is_ascii_alphabetic()))
    {
        "powershell"
    } else if matches!(head, "echo" | "@echo") && rest == "off" {
        "cmd"
    } else if line.starts_with("#!")
        && line
            .split(|c: char| c == '/' || c.is_whitespace())
            .any(|value| matches!(value, "bash" | "sh"))
    {
        "bash"
    } else if text
        .strip_prefix('{')
        .and_then(|s| s.trim_start().strip_prefix('"'))
        .and_then(|s| s.split_once('"'))
        .is_some_and(|(name, tail)| !name.is_empty() && tail.trim_start().starts_with(':'))
    {
        "json"
    } else {
        "text"
    }
}
fn links(text: &str) -> Option<String> {
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(at) = rest
        .as_bytes()
        .windows(4)
        .position(|s| s.eq_ignore_ascii_case(b"http"))
    {
        rest = &rest[at..];
        let prefix = if rest
            .as_bytes()
            .get(..8)
            .is_some_and(|s| s.eq_ignore_ascii_case(b"https://"))
        {
            8
        } else if rest
            .as_bytes()
            .get(..7)
            .is_some_and(|s| s.eq_ignore_ascii_case(b"http://"))
        {
            7
        } else {
            rest = &rest[4..];
            continue;
        };
        let end = rest
            .find(|c: char| {
                c.is_whitespace()
                    || c.is_control()
                    || "\"'<>，。！？；、‘’“”《》【】（）".contains(c)
            })
            .unwrap_or(rest.len());
        let mut url = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
        rest = &rest[end..];
        let mut open = 0;
        let mut close = 0;
        for ch in url.bytes() {
            match ch {
                b'(' => open += 1,
                b')' => close += 1,
                _ => {}
            }
        }
        while close > open && url.ends_with(')') {
            url = &url[..url.len() - 1];
            close -= 1
        }
        let authority = url[prefix..].split(['/', '?', '#']).next()?;
        if authority.is_empty() || authority.contains(['\\', '@']) {
            continue;
        }
        if authority.starts_with('[') {
            let Some((ip, tail)) = authority[1..].split_once(']') else {
                continue;
            };
            if ip.parse::<std::net::Ipv6Addr>().is_err()
                || !tail.is_empty()
                    && !tail
                        .strip_prefix(':')
                        .is_some_and(|p| p.parse::<u16>().is_ok())
            {
                continue;
            }
        } else {
            let (host, port) = authority
                .split_once(':')
                .map_or((authority, None), |(h, p)| (h, Some(p)));
            if host.is_empty()
                || host.starts_with('.')
                || host.contains(['[', ']'])
                || port.is_some_and(|p| p.parse::<u16>().is_err())
            {
                continue;
            }
        }
        if seen.insert(url) {
            found.push(url)
        }
    }
    if found.is_empty() || found.len() == 1 && found[0] == text.trim() {
        None
    } else {
        Some(found.join("\r\n"))
    }
}
fn list(line: &str) -> bool {
    if line.starts_with(['-', '+', '*', '>', '#', '•']) {
        return true;
    }
    let n = line.bytes().take_while(u8::is_ascii_digit).count();
    if (1..=4).contains(&n) && line[n..].starts_with(['.', ')', '、']) {
        return true;
    }
    let tail = line.trim_start_matches(|c| "一二三四五六七八九十".contains(c));
    tail.len() != line.len() && tail.starts_with('、')
}
fn join_lines(text: &str) -> Option<String> {
    if text.contains('\t') || super::code(&text.encode_utf16().collect::<Vec<_>>()) {
        return None;
    }
    let mut output = String::new();
    let mut prior = "";
    let (mut paragraph, mut merged) = (false, false);
    for line in text.split('\n').map(str::trim) {
        if line.is_empty() {
            paragraph = true;
            continue;
        }
        if !prior.is_empty() {
            if paragraph {
                output.push_str("\r\n\r\n")
            } else if list(prior) || list(line) {
                output.push_str("\r\n")
            } else {
                merged = true;
                let (a, b) = (prior.chars().next_back()?, line.chars().next()?);
                if a < '\u{2e80}'
                    && b < '\u{2e80}'
                    && !"-/([ ".contains(a)
                    && !")] ,.!?:;".contains(b)
                {
                    output.push(' ')
                }
            }
        }
        output.push_str(line);
        paragraph = false;
        prior = line;
    }
    merged.then_some(output)
}
fn table(text: &str) -> Option<String> {
    let mut lines = text.trim_end_matches('\n').split('\n');
    let head = lines.next()?;
    let columns = head.split('\t').count();
    if !(2..=100).contains(&columns) {
        return None;
    }
    let mut out = String::new();
    let mut rows = 0;
    for row in std::iter::once(head).chain(lines) {
        if row.split('\t').count() != columns {
            return None;
        }
        if rows > 0 {
            out.push_str("\r\n")
        }
        out.push('|');
        for cell in row.split('\t') {
            if cell.starts_with('"') || cell.ends_with('"') {
                return None;
            }
            out.push(' ');
            for c in cell.trim().chars() {
                if matches!(c, '|' | '\\') {
                    out.push('\\')
                }
                out.push(c);
            }
            out.push_str(" |");
        }
        if rows == 0 {
            out.push_str("\r\n|");
            for _ in 0..columns {
                out.push_str(" --- |")
            }
        }
        if out.len() > 4 * MAX {
            return None;
        }
        rows += 1;
    }
    (rows >= 2).then_some(out)
}
pub fn transform(text: &str, kind: i32) -> Option<String> {
    if text.is_empty() || text.len() > MAX * 4 {
        return None;
    }
    let output = match kind {
        LINKS => links(text)?,
        JOIN | MARKDOWN => {
            if !text.contains(['\r', '\n', '\u{85}', '\u{c}', '\u{2028}', '\u{2029}']) {
                return None;
            }
            let normalized = text
                .replace("\r\n", "\n")
                .replace(['\r', '\u{85}', '\u{c}', '\u{2028}', '\u{2029}'], "\n");
            if kind == JOIN {
                join_lines(&normalized)?
            } else {
                table(&normalized)?
            }
        }
        _ => return None,
    };
    (!output.is_empty() && output != text && output.encode_utf16().count() <= MAX).then_some(output)
}
pub fn available(text: &str) -> i32 {
    let mut result = 0;
    if transform(text, LINKS).is_some() {
        result |= LINKS
    }
    let format = if text.contains('\t') { MARKDOWN } else { JOIN };
    if transform(text, format).is_some() {
        result |= format
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conversions_preserve_structure_and_skip_noops() {
        assert_eq!(available("https://example.org"), 0);
        assert_eq!(
            transform(
                "例：https://example.org/a(b))，https://example.org/a(b)。",
                LINKS
            )
            .as_deref(),
            Some("https://example.org/a(b)")
        );
        assert_eq!(
            transform("英文\n段落\r\n\r\none\ntwo\n- tail", JOIN).as_deref(),
            Some("英文段落\r\n\r\none two\r\n- tail")
        );
        assert_eq!(available("1. a\n2. b"), 0);
        assert_eq!(
            transform("a\tb\r\n1\t2|3", MARKDOWN).as_deref(),
            Some("| a | b |\r\n| --- | --- |\r\n| 1 | 2\\|3 |")
        );
        assert_eq!(available("a\tb\n\"a\"\tb"), 0);
        assert_eq!(available("a\tb\nc"), 0);
        assert_eq!(
            argb(&"rgba(9, 8, 7, .5)".encode_utf16().collect::<Vec<_>>()),
            Some(0x80090807)
        );
        assert_eq!(
            argb(&"#23f".encode_utf16().collect::<Vec<_>>()),
            Some(0xff2233ff)
        );
    }
}
