//! Only whole verified placeholders may replace protected literals. A changed
//! marker forces independent translation of the surrounding text.
use super::Result;
mod chunks;
mod conditions;
pub(super) mod guard;
mod reflow;
mod syntax;
mod temporal;
mod threshold;
use temporal::moment;
#[cfg(test)]
use temporal::{clock, date};
fn han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{9fff}')
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Language {
    Chinese,
    English,
    Japanese,
    Korean,
    Other,
}
impl Language {
    pub fn detect(s: &str) -> Self {
        Self::evidence(s).unwrap_or(Self::English)
    }
    pub(crate) fn can_translate_to(self, source: &str, to: Self) -> bool {
        self.local()
            && (self != to
                || source.contains('\n')
                    && source.lines().any(|line| {
                        Self::evidence(line).is_some_and(|lang| lang.local() && lang != to)
                    }))
    }
    fn evidence(s: &str) -> Option<Self> {
        let mut non_latin = 0;
        let (mut count, mut words, mut kana, mut korean, mut other) = (0, 0, 0, 0, 0);
        // File names, dates and web addresses are carried through verbatim.
        // Their Latin components are not evidence about the sentence.
        for line in s.lines() {
            for (part, protected) in literals(line) {
                if protected {
                    continue;
                }
                let mut latin = false;
                for c in part.chars() {
                    let ascii = c.is_ascii_alphabetic();
                    if ascii && !latin {
                        words += 1;
                    }
                    latin = ascii;
                    if han(c) {
                        count += 1;
                    } else if matches!(c,'\u{3041}'..='\u{3096}'|'\u{30a1}'..='\u{30fa}'|'\u{ff66}'..='\u{ff9d}')
                    {
                        kana += 1;
                    } else if matches!(c,'\u{ac00}'..='\u{d7a3}'|'\u{1100}'..='\u{11ff}'|'\u{3131}'..='\u{318e}')
                    {
                        korean += 1;
                    } else if !ascii && c.is_alphabetic() {
                        other += 1;
                        if c >= '\u{0370}' {
                            non_latin += 1;
                        }
                    }
                }
            }
        }
        if count + words + kana + korean + other == 0 {
            return None;
        }
        Some(if kana > korean && (kana >= 2 || words == 0 && count < 8) {
            Self::Japanese
        } else if korean > 0 && (korean >= 2 || words == 0 && count == 0) {
            Self::Korean
        } else if count > 0 && (words == 0 || count >= words * 2) {
            Self::Chinese
        } else if words == 0 && other > 0 || count == 0 && non_latin >= 4 && non_latin >= words * 3
        {
            Self::Other
        } else {
            Self::English
        })
    }
    pub fn local(self) -> bool {
        self != Self::Other
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::English => "英文",
            Self::Chinese => "中文",
            Self::Japanese => "日文",
            Self::Korean => "韩文",
            Self::Other => "原文",
        }
    }
}
pub fn chinese(s: &str) -> bool {
    Language::detect(s) == Language::Chinese
}
fn needs(s: &str, zh: bool) -> bool {
    s.chars()
        .any(|c| if zh { c.is_ascii_alphabetic() } else { han(c) })
}
fn token(s: &str) -> usize {
    if let Some((n, _, _)) = guard::amount(s) {
        return n;
    }
    if let Some((n, _)) = moment(s) {
        return n;
    }
    if let Some(code) = s.strip_prefix('\x60') {
        if let Some(n) = code.find('\x60') {
            return n + 2;
        }
    }
    let windows_path = s.starts_with(r"\\")
        || s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            && s.as_bytes().get(1) == Some(&b':')
            && matches!(s.as_bytes().get(2), Some(b'/' | b'\\'));
    let location = windows_path
        || ["http://", "https://", "www."].iter().any(|prefix| {
            s.get(..prefix.len())
                .is_some_and(|t| t.eq_ignore_ascii_case(prefix))
        });
    let end = s
        .find(|c: char| {
            c.is_whitespace() || (!location && han(c)) || "\"<>，。！？；、（）“”‘’".contains(c)
        })
        .unwrap_or(s.len());
    // A space may occur inside an unquoted Windows directory. Only
    // consume a following component if another separator proves it is
    // still a path. Never absorb a new drive or adjacent prose.
    let mut end = end;
    if windows_path {
        while let Some(tail) = s[end..].strip_prefix(' ') {
            if s[..end].ends_with([',', ';', ':', '.', '!', '?']) {
                break;
            }
            let tail = if s[..end].ends_with(r"\Program") && tail.starts_with(r"Files (x86)\") {
                end += " Files".len();
                &s[end + 1..]
            } else {
                tail
            };
            let part = tail
                .split(|c: char| c.is_whitespace() || "\"<>，。！？；、（）“”‘’".contains(c))
                .next()
                .unwrap_or_default();
            if part.contains(':') || part.starts_with('\\') || !part.contains('\\') {
                break;
            }
            end += 1 + part.len();
        }
    }
    let mut raw = s[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
    if location {
        // A balanced ')' or ']' may be part of the actual URL/file name.
        // Strip only punctuation supplied by the surrounding prose.
        for (open, close) in [('(', ')'), ('[', ']'), ('{', '}')] {
            if raw.ends_with(close) {
                let excess = raw
                    .matches(close)
                    .count()
                    .saturating_sub(raw.matches(open).count());
                let trim = raw.len() - raw.trim_end_matches(close).len();
                raw = &raw[..raw.len() - trim.min(excess)];
            }
        }
        return raw.len();
    }
    let raw = raw.trim_end_matches([')', ']', '}']);
    if raw
        .split_once('@')
        .is_some_and(|(a, b)| !a.is_empty() && b.contains('.'))
    {
        return raw.len();
    }
    let amount = [
        "JP¥", "JP￥", "JPY", "CN¥", "CN￥", "US$", "HK$", "NT$", "CA$", "AU$",
    ]
    .into_iter()
    .find_map(|v| raw.strip_prefix(v))
    .unwrap_or(raw)
    .trim_start_matches(['$', '¥', '￥', '€', '£']);
    if amount.starts_with(|c: char| c.is_ascii_digit()) {
        let n = amount
            .find(|c: char| !c.is_ascii_digit() && !":./-%,％".contains(c))
            .unwrap_or(amount.len());
        let number = amount[..n].trim_end_matches(['.', ',', ':', '-', '/']);
        let unit = ["GB", "MB", "KB", "TB", "ms", "MHz", "GHz"]
            .into_iter()
            .find(|v| amount[number.len()..].starts_with(v))
            .unwrap_or("");
        return raw.len() - amount.len() + number.len() + unit.len();
    }
    let word = raw
        .split(['(', ')', '[', ']', '{', '}', ',', ';', '!', '?'])
        .next()
        .unwrap_or("");
    if word.contains('_')
        || word.contains('+')
        || word.chars().any(|c| c.is_ascii_digit())
        || matches!(
            word,
            "Mori"
                | "Windows"
                | "Android"
                | "macOS"
                | "Linux"
                | "GitHub"
                | "OpenAI"
                | "ChatGPT"
                | "Wi-Fi"
                | "Bluetooth"
                | "Chrome"
                | "Excel"
        )
        || matches!(
            word,
            "HTTP"
                | "HTTPS"
                | "UTC"
                | "GMT"
                | "API"
                | "SDK"
                | "CPU"
                | "GPU"
                | "PDF"
                | "USB"
                | "SQL"
                | "HTML"
                | "URL"
                | "JSON"
                | "TCP"
                | "IP"
                | "SSH"
                | "VPN"
                | "DNS"
        )
        || word.rsplit_once('.').is_some_and(|(_, ext)| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "doc"
                    | "docx"
                    | "xlsx"
                    | "pdf"
                    | "png"
                    | "html"
                    | "txt"
                    | "jpg"
                    | "csv"
                    | "zip"
                    | "json"
                    | "pptx"
                    | "exe"
                    | "md"
            )
        })
    {
        return word.len();
    }
    0
}
fn literals(line: &str) -> Vec<(&str, bool)> {
    let mut pieces = vec![];
    let mut from = 0;
    let mut i = 0;
    while i < line.len() {
        let start = &line[i..];
        let c = start.chars().next().unwrap();
        let n = if matches!(c, '"' | '\'' | '“' | '‘') {
            let quote = match c {
                '“' => '”',
                '‘' => '’',
                _ => c,
            };
            let tail = &start[c.len_utf8()..];
            tail.split_once(quote)
                .filter(|(p, _)| {
                    p.starts_with(r"\\")
                        || p.as_bytes().get(1) == Some(&b':')
                            && matches!(p.as_bytes().get(2), Some(b'/' | b'\\'))
                })
                .map_or(0, |(p, _)| p.len() + c.len_utf8() + quote.len_utf8())
        } else if c.is_ascii_alphanumeric() || "\\_\x60¥$￥€£₩+-".contains(c) {
            token(start)
        } else if "人美日欧港英韩".contains(c) {
            guard::amount(start).map_or(0, |v| v.0)
        } else {
            0
        };
        if n > 0 {
            if i > from {
                pieces.push((&line[from..i], false))
            }
            i += n;
            pieces.push((&line[i - n..i], true));
            from = i;
        } else if c.is_ascii_alphabetic() {
            i += start.bytes().take_while(u8::is_ascii_alphabetic).count()
        } else {
            i += c.len_utf8()
        }
    }
    if from < line.len() {
        pieces.push((&line[from..], false))
    }
    pieces
}
fn tidy(raw: &str, zh: bool) -> String {
    if !zh {
        return raw.trim().into();
    }
    let mut s = String::new();
    let mut gap = false;
    let mut previous = ' ';
    let mut chars = raw.trim().chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            gap = true;
            continue;
        }
        if gap
            && !han(c)
            && !han(previous)
            && !"，。；：！？、）,.!?".contains(c)
            && previous != '（'
        {
            s.push(' ')
        }
        let c = if han(previous) || c == ',' && chars.peek().is_some_and(|&c| han(c)) {
            match c {
                ',' => '，',
                ';' => '；',
                '?' => '？',
                '!' => '！',
                '.' => '。',
                ':' => '：',
                _ => c,
            }
        } else {
            c
        };
        s.push(c);
        previous = c;
        gap = false
    }
    s
}
fn protected_value(s: &str, zh: bool) -> std::borrow::Cow<'_, str> {
    if let Some(v) = guard::render_amount(s, zh) {
        return std::borrow::Cow::Owned(v);
    }
    if zh {
        if let Some((_, d)) = moment(s).filter(|(n, _)| *n == s.len()) {
            return std::borrow::Cow::Owned(d);
        }
    }
    std::borrow::Cow::Borrowed(s)
}
fn literal_spans(parts: &[(&str, bool)], zh: bool) -> Option<String> {
    if parts.iter().any(|(v, literal)| !*literal && needs(v, zh)) {
        return None;
    }
    let mut out = String::new();
    for &(s, literal) in parts {
        if literal {
            out.push_str(&protected_value(s, zh))
        } else {
            out.push_str(s)
        }
    }
    Some(out)
}
pub(crate) fn local_literal(line: &str, zh: bool) -> Option<String> {
    if line.len() > 4096 || line.contains(['\n', '\r']) {
        return None;
    }
    literal_spans(&literals(line), zh)
}
fn segment(line: &str, zh: bool, infer: &mut impl FnMut(&str) -> Result<String>) -> Result<String> {
    if let Some(label) = super::terms::lookup(line, i32::from(!zh)) {
        return Ok(label.to_owned());
    }
    if zh {
        if let Some((body, end)) = line
            .rsplit_once(" by ")
            .filter(|(body, _)| !body.contains(". ") && !body.contains(['!', '?']))
        {
            let deadline = moment(end).or_else(|| temporal::iso(end));
            if let Some((len, day)) = deadline {
                if matches!(&end[len..], "" | ".") {
                    // "is due by" states a deadline, not the agent of a passive verb.
                    if let Some(subject) = body
                        .strip_suffix(" is due")
                        .or_else(|| body.strip_suffix(" are due"))
                        .filter(|s| !s.is_empty() && !s.contains([',', ';', ':']))
                    {
                        let noun = segment(subject, true, infer)?;
                        return Ok(format!(
                            "{}的截止日期是{day}。",
                            noun.trim_end_matches(['。', '.', ' '])
                        ));
                    }
                    let action = segment(body, true, infer)?;
                    let verb = action.trim_end_matches(['。', '.', ' ']);
                    return Ok(if let Some(rest) = verb.strip_prefix("请") {
                        format!("请在{day}前{rest}。")
                    } else {
                        format!("在{day}前，{verb}。")
                    });
                }
            }
        }
    }
    let spans = literals(line);
    if let Some(out) = literal_spans(&spans, zh) {
        return Ok(out);
    }
    guard::translate(&spans, zh, infer)
}
#[cfg(test)]
fn translate(
    text: &str,
    zh: bool,
    mut infer: impl FnMut(&str) -> Result<String>,
    progress: impl FnMut(usize, &str, bool) -> Result<()>,
) -> Result<String> {
    let from = if zh {
        Language::English
    } else {
        Language::Chinese
    };
    translate_pair(text, from, i32::from(!zh), |_, part| infer(part), progress)
}

pub(super) fn translate_pair(
    text: &str,
    from: Language,
    target: i32,
    mut infer: impl FnMut(Language, &str) -> Result<String>,
    mut progress: impl FnMut(usize, &str, bool) -> Result<()>,
) -> Result<String> {
    let to = Language::target(target).ok_or("无效的翻译语言。")?;
    let separator = matches!(target, 1 | 3);
    let mut run = |source: Language, part: &str| {
        if !source.local() {
            return Err("有段落超出本地语种范围，可选择 Google 在线。");
        }
        if matches!(
            (source, to),
            (Language::Chinese, Language::English) | (Language::English, Language::Chinese)
        ) {
            segment(part, target == 0, &mut |v| infer(source, v))
        } else {
            // Preserve opaque spans without applying English grammar to other languages.
            guard::online(part, target, |v| infer(source, v))
        }
    };
    if text.encode_utf16().count() > 5000 {
        return Err("每次最多翻译 5000 个字符。");
    }
    let mut output = String::new();
    let flow = reflow::Input::new(text);
    let text = flow.text.as_ref();
    let lines = text.lines().collect::<Vec<_>>();
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            output.push('\n')
        }
        let mut s = line.trim();
        // Decide once per logical paragraph, after joining soft wraps.
        // Splitting first can send a short final clause to the wrong model.
        let source = if lines.len() > 1 {
            Language::evidence(s).unwrap_or(from)
        } else {
            from
        };
        if source == to && !s.is_empty() {
            output.push_str(s);
            let end = s.as_ptr() as usize - text.as_ptr() as usize + s.len();
            progress(flow.original_offset(end), &output, i + 1 < lines.len())?;
            continue;
        }
        let boundaries = chunks::Line::new(s);
        while !s.is_empty() {
            let end = boundaries.cut(s);
            if separator && !output.is_empty() && !output.ends_with('\n') {
                output.push(' ')
            }
            let source_end = s.as_ptr() as usize - text.as_ptr() as usize + end;
            output.push_str(&run(source, s[..end].trim())?);
            s = s[end..].trim_start();
            if output.len() > 256 * 1024 {
                return Err("译文过长，请缩短选区。");
            }
            progress(
                flow.original_offset(source_end),
                &output,
                !s.is_empty() || i + 1 < lines.len(),
            )?;
        }
    }
    Ok(output)
}
#[test]
fn mixed_paragraphs_keep_the_target_language_and_original_offsets() {
    use Language::*;
    let s="Please verify the latest report.\r\n\r\n中文备注与 API 编号保留原样。\r\n明日までに確認してください。\n일정을 확인하세요.";
    let mut calls = Vec::new();
    let mut stops = Vec::new();
    let answer = translate_pair(
        s,
        Language::detect(s),
        0,
        |lang, _| {
            calls.push(lang);
            Ok(match lang {
                English => "请核对最新报告。",
                Japanese => "请在明天之前确认。",
                Korean => "请确认日程。",
                _ => panic!(),
            }
            .into())
        },
        |end, out, _| {
            stops.push((end, out.len()));
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(calls, [English, Japanese, Korean]);
    assert_eq!(
        answer,
        "请核对最新报告。\n\n中文备注与 API 编号保留原样。\n请在明天之前确认。\n请确认日程。"
    );
    assert_eq!(stops.len(), 4);
    assert_eq!(stops.last(), Some(&(s.len(), answer.len())));
    assert!(stops
        .iter()
        .all(|&(end, n)| s.is_char_boundary(end) && answer.is_char_boundary(n)));
    assert!(Chinese.can_translate_to("中文备注\nPlease confirm.", Chinese));
    assert!(!Chinese.can_translate_to("中文备注\nhttps://example.net/docs", Chinese));
    assert_eq!(Language::detect("Откройте приложение Windows"), Other);
    assert_eq!(Language::detect("Update the résumé in Windows"), English);
}
#[test]
fn intact_paragraph_does_not_drop_deadlines_or_pair_offsets() {
    let mut calls = 0;
    let s="The policy requires reviewing all retained projects before this deadline. You have 30 full days to\nkeep them.";
    let out = translate(
        s,
        true,
        |q| {
            calls += 1;
            assert!(q.contains("30 full days to keep"));
            Ok("请在30天内保留项目。".into())
        },
        |end, _, _| {
            assert_eq!(end, s.len());
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(calls, 1);
    assert!(out.contains("30天"));
    let by = segment(
        "Please send the report to accounts@example.org by 5:30 PM on June 18, 2027.",
        true,
        &mut |s| {
            assert!(!s.contains("accounts@"));
            Ok("请将报告发送给X1。".into())
        },
    )
    .unwrap();
    assert_eq!(
        by,
        "请在2027年6月18日 17:30前将报告发送给accounts@example.org。"
    );
    assert_eq!(local_literal("2:00 PM", true).as_deref(), Some("14:00"));
    assert_eq!(local_literal("May 1", true).as_deref(), Some("5月1日"));
}
#[test]
fn direction_and_literals_ignore_paths_but_keep_international_names() {
    let file = r"C:\工作文件\架构\预算表.xlsx";
    let link = "https://example.org/用户/报告_(2027)";
    assert!(chinese(r"请打开 C:\user\reports\annual-report-v3.xlsx"));
    assert!(!chinese(&format!("Review {file}")));
    assert_eq!(
        Language::detect("明日の会議を確認してください"),
        Language::Japanese
    );
    assert_eq!(
        Language::detect("내일 회의를 확인해주세요"),
        Language::Korean
    );
    assert_eq!(local_literal(file, false).as_deref(), Some(file));
    assert_eq!(local_literal(link, true).as_deref(), Some(link));
    let line = format!("Open {file} and see ({link}).");
    let out = segment(&line, true, &mut |s| {
        assert!(!s.contains("工作文件") && !s.contains("用户"));
        Ok(s.to_string())
    })
    .unwrap();
    assert!(out.contains(file) && out.contains(&format!("({link})")));
}
#[cfg(test)]
#[test]
fn local_dates_and_long_literals_survive_chunk_boundaries() {
    let early = "January 14, 2027 at 12:00:00 AM UTC";
    assert_eq!(
        local_literal(early, true).unwrap(),
        "2027年1月14日 00:00:00 UTC"
    );
    assert_eq!(
        local_literal("January 14, 2027 at 12:30 PM GMT", true).unwrap(),
        "2027年1月14日 12:30 GMT"
    );
    assert_eq!(
        date("January 14, 2027 at 9:45 pm").unwrap().1,
        "2027年1月14日 21:45"
    );
    assert!(clock("12:99 PM").is_none());
    assert_eq!(local_literal("JP¥14,500", true).unwrap(), "JP¥14,500");
    assert!(local_literal("Review your subscription", true).is_none());
    let href = format!(
        "https://example.org/reports/{}?year=2027",
        "section".repeat(90)
    );
    let file = format!(
        r#""C:\Program Files\团队项目\{}\summary.xlsx""#,
        "quarter ".repeat(30)
    );
    let data = format!("{href}\n{file}");
    let translated =
        translate(&data, true, |_| panic!("no model needed"), |_, _, _| Ok(())).unwrap();
    assert_eq!(translated, data);
    let sentence = format!("Open {href} then review {file}.");
    let answer = translate(&sentence, true, |v| Ok(v.to_owned()), |_, _, _| Ok(())).unwrap();
    assert_eq!(answer.matches(&href).count(), 1);
    assert_eq!(answer.matches(&file).count(), 1);
}
#[cfg(test)]
#[test]
fn lost_markers_never_lose_literals() {
    let source = "See https://mori.example/a?q=4 and JP¥14,500 by 2027-01-14.";
    let out = segment(source, true, &mut |v| {
        Ok(if v.contains("X1") {
            "X2 X2".into()
        } else {
            v.into()
        })
    })
    .unwrap();
    for needle in ["https://mori.example/a?q=4", "JP¥14,500", "2027-01-14"] {
        assert_eq!(out.matches(needle).count(), 1)
    }
    assert_eq!(date("January 14, 2027.").unwrap().1, "2027年1月14日");
    assert_eq!(tidy("请 打开 文档 。", true), "请打开文档。");
}
#[test]
fn chunk_at_a_clause_and_keep_source_offsets() {
    let first = format!("{}，", "计划".repeat(80));
    let input = format!("{first}{}。", "确认".repeat(40));
    let mut ends = vec![];
    translate(
        &input,
        false,
        |part| Ok(part.into()),
        |offset, _, _| {
            ends.push(offset);
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(ends, [first.len(), input.len()]);
    let result = segment(
        "Please send budget.xlsx to finance@example.org by 5 PM on Jun 18, 2027.",
        true,
        &mut |s| {
            assert_eq!(s, "Please send X1 to X2");
            Ok("请将X1发给X2。".into())
        },
    );
    assert_eq!(
        result.as_deref(),
        Ok("请在2027年6月18日 17:00前将budget.xlsx发给finance@example.org。")
    );
}
#[test]
fn embedded_deadline_and_unquoted_path_keep_their_context() {
    let s = r"After reviewing C:\Program Files (x86)\Docs\draft.pdf, send it to ops@example.org by 5 PM on June 18, 2027, so that we can review it.";
    let mut calls = 0;
    let out = segment(s, true, &mut |input| {
        calls += 1;
        assert_eq!(
            input,
            "After reviewing X1, send it to X2 no later than X3, so that we can review it."
        );
        Ok("查看X1后，请在X3前将其发给X2，以便我们审核。".into())
    })
    .unwrap();
    assert_eq!(calls, 1);
    assert_eq!(
        out,
        r"查看C:\Program Files (x86)\Docs\draft.pdf后，请在2027年6月18日 17:00前将其发给ops@example.org，以便我们审核。"
    );
    let items = literals(r"Copy C:\My Documents\a.docx to D:\Out.");
    assert_eq!(
        items
            .iter()
            .filter(|(_, keep)| *keep)
            .map(|(s, _)| *s)
            .collect::<Vec<_>>(),
        [r"C:\My Documents\a.docx", r"D:\Out"]
    );
    assert_eq!(
        local_literal("5 PM on June 18, 2027", true).as_deref(),
        Some("2027年6月18日 17:00")
    );
}
