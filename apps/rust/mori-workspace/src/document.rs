//! Bounded table projection for native file and task attachment previews.
//! The original text remains the source of truth for copy and malformed input.

// Parsing is all or nothing. A truncated, malformed or oversized table is
// still readable and copyable as its source. Never evaluate field contents.
pub fn records(mut text: &str, extension: &str) -> Option<Vec<Vec<String>>> {
    let excel = extension == "xlsx";
    let mut separator = match extension {
        "csv" => ',',
        "tsv" | "xlsx" => '\t',
        _ => return None,
    };
    if text.is_empty() || text.encode_utf16().take(16385).count() > 16384 {
        return None;
    }
    if !excel && text.starts_with("sep=") {
        if let Some((hint, rest)) = text.split_once('\n') {
            match hint.trim_end_matches('\r') {
                "sep=," | "sep=;" | "sep=\t" => {
                    separator = hint.as_bytes()[4] as char;
                    text = rest;
                }
                _ => {}
            }
        }
    }
    let mut chars = text.chars().peekable();
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut value = String::new();
    let (mut quoted, mut closed) = (false, false);
    while let Some(c) = chars.next() {
        if quoted {
            if c != '"' {
                value.push(c);
            } else if chars.peek() == Some(&'"') {
                chars.next();
                value.push('"');
            } else {
                quoted = false;
                closed = true;
            }
        } else if c == separator {
            if row.len() >= 19 {
                return None;
            }
            row.push(std::mem::take(&mut value));
            closed = false;
        } else if matches!(c, '\r' | '\n') {
            if rows.len() >= 200 {
                return None;
            }
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            row.push(std::mem::take(&mut value));
            rows.push(std::mem::take(&mut row));
            closed = false;
        } else if closed {
            return None;
        } else if !excel && c == '"' && value.is_empty() {
            quoted = true;
        } else {
            value.push(c);
        }
    }
    if quoted {
        return None;
    }
    if !row.is_empty() || !value.is_empty() || closed {
        row.push(value);
        rows.push(row);
    }
    let cols = rows.iter().map(Vec::len).max()?;
    (cols >= 2 && rows.len() <= 200 && cols * rows.len() <= 2400).then_some(rows)
}
