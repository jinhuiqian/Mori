//! Inspect only unprotected, borrowed UTF-16 rows. No record is retained.
pub mod tools;
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
#[repr(i32)]
pub enum Kind {
    Text,
    Color,
    Path,
    Link,
    Code,
}

fn space(c: u16) -> bool {
    char::from_u32(c.into()).is_some_and(char::is_whitespace)
}
fn trim(mut s: &[u16], ws: impl Fn(u16) -> bool) -> &[u16] {
    while s.first().is_some_and(|&c| ws(c)) {
        s = &s[1..]
    }
    while s.last().is_some_and(|&c| ws(c)) {
        s = &s[..s.len() - 1]
    }
    s
}
fn ascii(c: u16) -> u8 {
    u8::try_from(c).unwrap_or(0)
}
fn starts(s: &[u16], pat: &[u8]) -> bool {
    s.len() >= pat.len()
        && s.iter()
            .zip(pat)
            .all(|(&c, b)| ascii(c).eq_ignore_ascii_case(b))
}
fn digits(s: &[u16]) -> bool {
    !s.is_empty() && s.iter().all(|&c| ascii(c).is_ascii_digit())
}
fn color(s: &[u16]) -> bool {
    if let Some(rest) = s.strip_prefix(&[35]) {
        return matches!(rest.len(), 3 | 6 | 8)
            && rest.iter().all(|&c| ascii(c).is_ascii_hexdigit());
    }
    if s.len() > 64 || s.last() != Some(&41) {
        return false;
    }
    let from = if starts(s, b"rgb(") {
        4
    } else if starts(s, b"rgba(") {
        5
    } else {
        return false;
    };
    let mut fields = s[from..s.len() - 1]
        .split(|&c| c == 44)
        .map(|part| trim(part, space));
    for _ in 0..3 {
        let Some(part) = fields.next() else {
            return false;
        };
        if part.len() > 3 || !digits(part) || part.iter().fold(0, |v, &c| v * 10 + c - 48) > 255 {
            return false;
        }
    }
    let Some(alpha) = fields.next() else {
        return true;
    };
    if fields.next().is_some() {
        return false;
    }
    match alpha.iter().position(|&c| c == 46) {
        Some(i) => (i == 0 || digits(&alpha[..i])) && digits(&alpha[i + 1..]),
        None => digits(alpha),
    }
}
fn path(s: &[u16]) -> bool {
    let s = s.strip_prefix(&[34]).unwrap_or(s);
    let s = s.strip_suffix(&[34]).unwrap_or(s);
    if s.len() < 4 {
        return false;
    }
    let valid = |t: &[u16]| {
        !t.is_empty()
            && !t
                .iter()
                .any(|c| matches!(c, 10 | 13 | 34 | 42 | 63 | 60 | 62 | 124))
    };
    if ascii(s[0]).is_ascii_alphabetic() && s[1..3] == [58, 92] {
        return valid(&s[3..]);
    }
    if s.starts_with(&[92, 92]) {
        let Some(i) = s[2..].iter().position(|&c| c == 92) else {
            return false;
        };
        return i > 0 && !s[2..2 + i].iter().any(|c| matches!(c, 10 | 13)) && valid(&s[3 + i..]);
    }
    const ROOTS: &[&[u8]] = &[
        b"/Users/",
        b"/home/",
        b"/var/",
        b"/etc/",
        b"/opt/",
        b"/tmp/",
        b"/usr/",
        b"/mnt/",
        b"/storage/",
        b"/sdcard/",
    ];
    s[0] == 47
        && ROOTS
            .iter()
            .any(|p| s.len() > p.len() && s.iter().zip(*p).all(|(&x, &y)| x == u16::from(y)))
        && !s.iter().any(|c| matches!(c, 10 | 13 | 34))
}
fn link(s: &[u16]) -> bool {
    let start = if starts(s, b"https://") {
        8
    } else if starts(s, b"http://") {
        7
    } else {
        return false;
    };
    s.len() > start && !matches!(s[start], 47 | 63 | 35) && !s[start..].iter().copied().any(space)
}
fn code(s: &[u16]) -> bool {
    if starts(s, b"```")
        || matches!(
            (s.first(), s.last()),
            (Some(91), Some(93)) | (Some(123), Some(125))
        ) && s.iter().any(|v| matches!(v, 34 | 58))
    {
        return true;
    }
    const COMMANDS: &[&[u8]] = &[
        b"git",
        b"npm",
        b"pnpm",
        b"yarn",
        b"npx",
        b"flutter",
        b"dart",
        b"dotnet",
        b"python",
        b"pip",
        b"cargo",
        b"go",
        b"docker",
        b"kubectl",
        b"curl",
        b"wget",
        b"ssh",
        b"scp",
        b"powershell",
        b"pwsh",
        b"cd",
        b"ls",
        b"dir",
        b"rg",
        b"grep",
        b"adb",
    ];
    const LEAD: &[&[u8]] = &[
        b"import ",
        b"using ",
        b"def ",
        b"class ",
        b"function ",
        b"const ",
        b"let ",
        b"var ",
        b"select ",
        b"#!/",
    ];
    if COMMANDS
        .iter()
        .any(|p| s.len() > p.len() && space(s[p.len()]) && starts(s, p))
    {
        return true;
    }
    s.split(|&c| c == 10).any(|line| {
        let Some(first) = line.iter().position(|&c| !space(c)) else {
            return false;
        };
        matches!(line.iter().rfind(|&&c| !space(c)), Some(123 | 125 | 59))
            || LEAD.iter().any(|p| starts(&line[first..], p))
    })
}
pub fn classify(text: &[u16], android: bool) -> Kind {
    let s = trim(text, |c| {
        if android {
            (0x1c..=0x1f).contains(&c) || c != 0x85 && space(c)
        } else {
            space(c)
        }
    });
    if color(s) {
        Kind::Color
    } else if path(s) {
        Kind::Path
    } else if link(s) {
        Kind::Link
    } else if code(s) {
        Kind::Code
    } else {
        Kind::Text
    }
}
/// Low byte: filter type. High bytes: length in the original untrimmed string.
pub fn summary(text: &[u16], android: bool) -> i32 {
    let mut length = text.len().min(240);
    if length < text.len() && (0xd800..=0xdbff).contains(&text[length - 1]) {
        length -= 1;
    }
    ((length as i32) << 8) | classify(text, android) as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn type_precedence_and_limits() {
        for (s, k) in [
            (" #fff ", Kind::Color),
            ("rgb(0,255,1,.5)", Kind::Color),
            ("RGBA(1,2,3,1.5)", Kind::Color),
            ("rgb(11, 600, 8)", Kind::Text),
            ("rgb(0,1,1,.)", Kind::Text),
            ("rgb(1,2,3,1,2)", Kind::Text),
            ("\"C:\\项目\\a.txt\"", Kind::Path),
            ("\\\\host\\share\\a", Kind::Path),
            ("/storage/emulated/0/Pictures", Kind::Path),
            ("C:\\folder\\?", Kind::Text),
            ("https://site/a?b=1;", Kind::Link),
            ("HTTP://?x", Kind::Text),
            ("foo\n  SELECT 1", Kind::Code),
            ("git status", Kind::Code),
            ("github repo", Kind::Text),
            ("a; \r\nnext", Kind::Code),
            ("not; a command", Kind::Text),
        ] {
            let units: Vec<_> = s.encode_utf16().collect();
            for phone in [false, true] {
                assert_eq!(classify(&units, phone), k, "{s}");
            }
        }
    }
    #[test]
    fn preview_never_splits_a_surrogate_pair() {
        let s: Vec<_> = format!("{}🪴", "甲".repeat(239)).encode_utf16().collect();
        assert_eq!(summary(&s, false) >> 8, 239);
        assert_eq!(summary(&[], true), 0);
        assert_eq!(
            summary(&[32, 35, 97, 98, 99, 32], false),
            6 << 8 | Kind::Color as i32
        );
    }
}
