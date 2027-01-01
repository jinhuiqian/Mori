//! Keep numbers in context unless an actual translation changes them.
//! Only opaque identifiers and high-risk literals are masked on the first pass.
use super::{needs, protected_value, tidy, Result};

pub(super) const INVALID: &str = "译文中的数字或标识未能核对，请查看原文或切换服务。";

pub(super) fn amount(s: &str) -> Option<(usize, &str, &str)> {
    const UNITS: &[&str] = &[
        "人民币",
        "美元",
        "欧元",
        "日元",
        "港元",
        "英镑",
        "韩元",
        "元",
        "USD",
        "CNY",
        "RMB",
        "JPY",
        "EUR",
        "GBP",
        "HKD",
        "KRW",
        "JP¥",
        "JP￥",
        "CN¥",
        "CN￥",
        "HK$",
        "US$",
        "$",
        "€",
        "£",
        "¥",
        "￥",
        "₩",
    ];
    let first = s.chars().next()?;
    let prefix = if first.is_ascii_digit() || matches!(first, '-' | '+') {
        None
    } else {
        Some(*UNITS.iter().find(|&&u| s.starts_with(u) && u != "元")?)
    };
    let rest = s[prefix.map_or(0, str::len)..].trim_start();
    let raw = rest.strip_prefix(['-', '+']).unwrap_or(rest);
    let n = raw
        .bytes()
        .take_while(|b| b.is_ascii_digit() || matches!(b, b',' | b'.'))
        .count();
    let number = raw[..n].trim_end_matches([',', '.']);
    let (whole, fraction) = number.split_once('.').unwrap_or((number, "0"));
    if whole.is_empty()
        || fraction.is_empty()
        || !fraction.bytes().all(|b| b.is_ascii_digit())
        || whole.contains(',')
            && !whole
                .split(',')
                .enumerate()
                .all(|(i, v)| !v.is_empty() && if i == 0 { v.len() <= 3 } else { v.len() == 3 })
    {
        return None;
    }
    let number = &rest[..rest.len() - raw.len() + number.len()];
    let offset = s.len() - rest.len() + number.len();
    if let Some(unit) = prefix {
        if s[offset..].starts_with(|c: char| c.is_ascii_alphabetic()) {
            return None;
        }
        return Some((offset, number, unit));
    }
    let tail = s[offset..].trim_start();
    if tail.starts_with("元件") || tail.starts_with("元组") || tail.starts_with("元数据") {
        return None;
    }
    let unit = *UNITS.iter().find(|&&u| {
        tail.starts_with(u) && !tail[u.len()..].starts_with(|c: char| c.is_ascii_alphabetic())
    })?;
    Some((s.len() - tail.len() + unit.len(), number, unit))
}

pub(super) fn render_amount(s: &str, zh: bool) -> Option<String> {
    let (n, value, unit) = amount(s)?;
    if n != s.len() || zh {
        return None;
    }
    let name = match unit {
        "元" => "yuan",
        "人民币" => "CNY",
        "美元" => "USD",
        "日元" => "JPY",
        "欧元" => "EUR",
        "港元" => "HKD",
        "英镑" => "GBP",
        "韩元" => "KRW",
        _ => return None,
    };
    Some(if name == "yuan" {
        format!("{value} yuan")
    } else {
        format!("{name} {value}")
    })
}

fn ordinary(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 6
        && raw.bytes().all(|b| b.is_ascii_digit())
        && !raw.starts_with('0')
}

fn valid(source: &str, value: &str, check_numbers: bool, markers: bool) -> bool {
    if value.trim().is_empty() || value.contains(['\0', '\u{fffd}']) {
        return false;
    }
    // Reject invented amounts and addresses, even if all markers survived.
    if ['@', '$', '€', '¥', '￥', '£', '₩', '%', '％']
        .iter()
        .any(|&c| value.matches(c).count() != source.matches(c).count())
    {
        return false;
    }
    // "five attempts" may legitimately become "5 次". Only compare
    // digits when the input actually supplied numeric data.
    !check_numbers
        || !source.bytes().any(|c| c.is_ascii_digit())
        || super::temporal::matching_numbers(source, value, markers)
}

// A context can cross the object it describes ("set X in Y" → "在 Y 中设置 X").
// Recipients, amounts, source/destination paths and unrelated identifiers
// remain ordered. Each group must be strictly increasing, with no duplicates.
#[derive(Clone, Copy)]
enum Role {
    Fixed,
    Location,
    Time,
}
fn role(raw: &str, before: &str, after: &str) -> Role {
    if super::temporal::moment(raw).is_some_and(|(n, _)| n == raw.len()) {
        return Role::Time;
    }
    let path = raw.contains('\\')
        || raw.starts_with('/')
        || raw.rsplit_once('.').is_some_and(|(_, ext)| {
            ext.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                && ext.bytes().all(|c| c.is_ascii_alphanumeric())
        });
    if path && !raw.contains('@') && amount(raw).is_none() {
        let prefix = before.trim_end();
        let english = prefix
            .split_ascii_whitespace()
            .next_back()
            .is_some_and(|p| p.eq_ignore_ascii_case("in") || p.eq_ignore_ascii_case("under"));
        let chinese = prefix.contains('在') && after.trim_start().starts_with(['中', '里', '内']);
        if english || chinese {
            return Role::Location;
        }
    }
    Role::Fixed
}

struct Mask<'a> {
    input: String,
    slots: Vec<&'a str>,
    roles: Vec<Role>,
    natural: bool,
}
impl<'a> Mask<'a> {
    fn build(spans: &[(&'a str, bool)], strict: bool, local_zh: bool) -> Self {
        let mut input = String::new();
        let mut slots = Vec::new();
        let mut roles = Vec::new();
        let mut natural = false;
        for (i, &(s, keep)) in spans.iter().enumerate() {
            if !keep {
                input.push_str(s);
            } else if !strict && ordinary(s) {
                natural = true;
                input.push_str(s);
            } else {
                let after = spans.get(i + 1).map_or("", |v| v.0);
                let kind = role(s, &input, after);
                // "send to X1 by X2" otherwise tends to turn a deadline into
                // the name of a sender. Only times qualify, never people.
                if local_zh && matches!(kind, Role::Time) && input.ends_with(" by ") {
                    input.truncate(input.len() - 3);
                    input.push_str("no later than ");
                }
                roles.push(kind);
                slots.push(s);
                input.push('X');
                input.push_str(&slots.len().to_string());
            }
        }
        Self {
            input,
            slots,
            roles,
            natural,
        }
    }
    fn restore(&self, translated: &str, lang: i32, check_numbers: bool) -> Option<String> {
        let zh = lang == 0;
        if !valid(
            &self.input,
            translated,
            check_numbers,
            !self.slots.is_empty(),
        ) {
            return None;
        }
        if self.slots.is_empty() {
            return Some(translated.to_owned());
        }
        let mut output = String::with_capacity(translated.len());
        let mut tail = translated;
        let mut seen = 0;
        let mut last = [0usize; 3];
        while let Some((prefix, after)) = tail.split_once('X') {
            output.push_str(prefix);
            let len = after.bytes().take_while(u8::is_ascii_digit).count();
            if len == 0 {
                output.push('X');
                tail = after;
                continue;
            }
            let id = after[..len].parse::<usize>().ok()?;
            if after.starts_with('0') {
                return None;
            }
            let index = id.checked_sub(1)?;
            let raw = *self.slots.get(index)?;
            let previous = &mut last[self.roles[index] as usize];
            if id <= *previous {
                return None;
            }
            *previous = id;
            let value = if matches!(lang, 0 | 1) {
                protected_value(raw, zh)
            } else {
                std::borrow::Cow::Borrowed(raw)
            };
            if !zh
                && output.ends_with(|c: char| c.is_ascii_alphanumeric())
                && value.starts_with(|c: char| c.is_alphanumeric())
            {
                output.push(' ');
            }
            output.push_str(&value);
            seen += 1;
            tail = &after[len..];
            // In an explicit temporal phrase, "on" sometimes leaks through as
            // the spatial suffix 上. Never strip the start of 上午, 上线, etc.
            if zh
                && matches!(self.roles[index], Role::Time)
                && prefix.ends_with(['在', '于'])
                && tail.starts_with("上以")
            {
                tail = &tail["上".len()..];
            }
            if !zh && tail.starts_with(|c: char| c.is_ascii_alphanumeric()) {
                output.push(' ');
            }
        }
        output.push_str(tail);
        (seen == self.slots.len()).then_some(output)
    }
}

// A positive time allowance can be mistranslated as a minimum wait.
// Only disambiguate a matching quantity in an explicit single-clause
// "you have N days to ..." construction, before restoring opaque literals.
fn allowance(source: &str, answer: &mut String) {
    if !answer.contains("时间才能") {
        return;
    }
    let lower = source.trim().to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("you have ") else {
        return;
    };
    let rest = rest
        .strip_prefix("at least ")
        .or_else(|| rest.strip_prefix("up to "))
        .unwrap_or(rest);
    let Some((count, tail)) = rest.split_once(' ') else {
        return;
    };
    if !ordinary(count)
        || tail
            .trim_end_matches('.')
            .contains(['.', '?', '!', ';', ':', ','])
    {
        return;
    }
    let tail = tail.strip_prefix("full ").unwrap_or(tail);
    let Some((period, clause)) = tail.split_once(' ') else {
        return;
    };
    let unit = match period {
        "days" | "day" => "天",
        "hours" | "hour" => "小时",
        "minutes" | "minute" => "分钟",
        "weeks" | "week" => "周",
        _ => return,
    };
    if !(clause.starts_with("to ")
        || ((clause.starts_with("after ") || clause.starts_with("from "))
            && clause.contains(" to ")))
        || clause.split_ascii_whitespace().any(|word| {
            matches!(
                word,
                "wait" | "before" | "until" | "only" | "not" | "unless" | "must"
            )
        })
    {
        return;
    }
    let needle = format!("有{count}{unit}时间才能");
    if let Some(start) = answer.find(&needle) {
        let end = start + needle.len();
        answer.replace_range(end - "才能".len()..end, "可以");
    }
}

// Tiny models sometimes continue an affirmative instruction into the next
// sentence and lose a negation. Keep ordinary paragraphs intact. Split only
// at explicit changes of instruction, after opaque spans have been masked.
fn contextual(s: &str, zh: bool, infer: &mut impl FnMut(&str) -> Result<String>) -> Result<String> {
    if !zh {
        let mut value = tidy(&super::syntax::infer(s, false, infer)?, false);
        super::syntax::polish(s, false, &mut value);
        if s.contains("财务部")
            && !s.contains("财政")
            && !s.contains("国库")
            && !s.contains("资金部")
            && value.matches("Treasury Department").count() == 1
        {
            value = value.replacen("Treasury Department", "Finance Department", 1);
        }
        return Ok(value);
    }
    let mut output = String::new();
    let mut start = 0;
    let mut part = |source: &str| -> Result<()> {
        let mut value = tidy(&super::syntax::infer(source, true, infer)?, true);
        allowance(source, &mut value);
        super::super::terms::technical(source, &mut value);
        super::syntax::polish(source, true, &mut value);
        output.push_str(&value);
        Ok(())
    };
    for (i, _) in s.match_indices(['.', '!', '?']) {
        let tail = &s[i + 1..];
        if !tail.starts_with(char::is_whitespace) {
            continue;
        }
        let next = tail.trim_start();
        if [
            "Do not ",
            "Don't ",
            "Never ",
            "Please do not ",
            "You have at least ",
            "You have up to ",
        ]
        .iter()
        .any(|p| next.starts_with(p))
        {
            part(&s[start..=i])?;
            start = s.len() - next.len();
        }
    }
    part(&s[start..])?;
    Ok(output)
}

pub(super) fn translate(
    spans: &[(&str, bool)],
    zh: bool,
    infer: &mut impl FnMut(&str) -> Result<String>,
) -> Result<String> {
    let mut strict = false;
    let mut conflict = false;
    loop {
        let mask = Mask::build(spans, strict, zh);
        let answer = contextual(&mask.input, zh, infer)?;
        if let Some(value) = mask.restore(&answer, i32::from(!zh), true) {
            if !mask.natural && !strict || !super::temporal::duration_conflict(spans, &value, zh) {
                return Ok(value);
            }
            conflict = true;
        }
        if strict || !mask.natural {
            break;
        }
        strict = true;
    }
    if conflict {
        return Err("未能核对时间单位，请查看原文或切换服务。");
    }
    // A model can drop a marker. Bound the cost of salvaging a bad
    // segment and never put unverified text in the user's result.
    if spans
        .iter()
        .filter(|(s, keep)| !*keep && needs(s, zh))
        .count()
        > 6
    {
        return Err(INVALID);
    }
    let mut out = String::new();
    for &(s, keep) in spans {
        if keep || !needs(s, zh) {
            out.push_str(&protected_value(s, zh));
            continue;
        }
        let translated = tidy(&super::syntax::infer(s.trim(), zh, infer)?, zh);
        if !valid(s, &translated, true, false) {
            return Err(INVALID);
        }
        if !zh && s.starts_with(char::is_whitespace) {
            out.push(' ');
        }
        out.push_str(&translated);
        if !zh && s.ends_with(char::is_whitespace) {
            out.push(' ');
        }
    }
    if out.trim().is_empty() {
        return Err(INVALID);
    }
    Ok(out)
}

/// Split before masking so each returned chunk can be checked independently.
/// Never cut through an identifier, even if it alone exceeds the GET budget.
pub(in super::super) fn online_part(s: &str) -> &str {
    if s.len() <= 1400 {
        return s;
    }
    let mut last = 0;
    let mut space = 0;
    let mut end = 0;
    for (i, c) in s.char_indices() {
        if i + c.len_utf8() > 1400 {
            break;
        }
        end = i + c.len_utf8();
        if "。！？!?\n".contains(c) || c == '.' && s[end..].starts_with(char::is_whitespace) {
            last = end;
        }
        if c.is_whitespace() {
            space = end;
        }
    }
    if last > 700 {
        end = last;
    } else if space > 700 {
        end = space;
    }
    let mut pos = 0;
    for (part, keep) in super::literals(s) {
        let next = pos + part.len();
        if next > end {
            if keep && pos < end {
                end = if pos == 0 { next } else { pos };
            }
            break;
        }
        pos = next;
    }
    &s[..end]
}

/// One explicit request per provider. Keep the identifiers local and
/// reject a corrupt reply instead of silently resending unmasked text.
pub(in super::super) fn online(
    s: &str,
    lang: i32,
    run: impl FnOnce(&str) -> Result<String>,
) -> Result<String> {
    let input = super::reflow::Input::new(s);
    let mut spans = super::literals(&input.text);
    for (v, keep) in &mut spans {
        // Providers can localize dates and scales. Cover opaque addresses,
        // code and complete monetary amounts without hiding ordinary words.
        *keep &= v.contains(['@', '\\', '/', '\x60', '_'])
            || amount(v).is_some()
            || v.starts_with('X') && v.as_bytes().get(1).is_some_and(u8::is_ascii_digit);
    }
    let mask = Mask::build(&spans, false, false);
    let value = run(&mask.input)?;
    if value.trim().is_empty() || value.contains(['\0', '\u{fffd}']) {
        return Err(INVALID);
    }
    if mask.slots.is_empty() {
        return Ok(value);
    }
    mask.restore(&value, lang, false).ok_or(INVALID)
}

#[test]
fn separate_prohibitions_and_keep_regular_context() {
    let pieces = super::literals("Retry once. Do not retry the upload.");
    let out = translate(&pieces, true, &mut |s| {
        Ok(match s {
            "Retry once." => "重试一次。",
            "Do not retry the upload." => "请勿重试上传。",
            _ => panic!("unexpected segment {s}"),
        }
        .into())
    })
    .unwrap();
    assert_eq!(out, "重试一次。请勿重试上传。");
    let src = "Send it today. It is ready.";
    assert!(contextual(src, true, &mut |s| {
        assert_eq!(s, src);
        Ok("今天发出。已经准备好了。".into())
    })
    .is_ok());
}

#[test]
fn distinguish_time_available_from_a_mandatory_wait() {
    let mut positive = "您至少有30天时间才能保存。".to_owned();
    allowance(
        "You have at least 30 full days after this notice to keep them.",
        &mut positive,
    );
    assert_eq!(positive, "您至少有30天时间可以保存。");
    for original in [
        "You have to wait 30 days to apply.",
        "You have 30 days until you can apply.",
        "You have 30 days to wait before applying.",
        "You have 30 days to respond. Later you can apply.",
    ] {
        let mut negative = "您有30天时间才能申请。".to_owned();
        allowance(original, &mut negative);
        assert!(negative.contains("才能"));
    }
}

#[test]
fn online_preserves_destinations_without_a_second_request() {
    let answer = online("Send to accounts@example.org in 30 days.", 0, |s| {
        assert_eq!(s, "Send to X1 in 30 days.");
        Ok("请发送到X1，期限为30天。".into())
    })
    .unwrap();
    assert!(answer.contains("accounts@example.org"));
    let localized = online("Send to staff@example.org on June 18, 2027.", 0, |_| {
        Ok("请于2027年6月18日发送至X1。".into())
    })
    .unwrap();
    assert!(localized.ends_with("staff@example.org。"));
    assert_eq!(
        online("Send to a@example.org", 0, |_| Ok(
            "请发送到b@example.org".into()
        )),
        Err(INVALID)
    );
}

#[test]
fn ordinary_quantities_keep_context_and_only_retry_a_bad_number() {
    let parts = super::literals("Please renew within 30 days.");
    let mut calls = 0;
    let output = translate(&parts, true, &mut |s| {
        calls += 1;
        Ok(match calls {
            1 => {
                assert!(s.contains("30 days"));
                "请在3天内续期。"
            }
            2 => {
                assert!(s.contains("X1"));
                "请在X1天内续期。"
            }
            _ => panic!("unnecessary inference"),
        }
        .into())
    })
    .unwrap();
    assert_eq!(output, "请在30天内续期。");
    assert_eq!(calls, 2);
    let other = translate(&parts, true, &mut |s| {
        assert!(s.contains("30 days"));
        Ok("请在30天内续期。".into())
    })
    .unwrap();
    assert_eq!(output, other);
}
#[test]
fn preserve_addresses_and_currency_without_guessing_dollars() {
    let parts = super::literals("给 a@example.org 和 b@example.org 汇款 3,280 元。");
    let mask = Mask::build(&parts, false, false);
    assert_eq!(mask.slots, ["a@example.org", "b@example.org", "3,280 元"]);
    assert_eq!(
        mask.restore("Pay X1 and X2 X3.", 1, true).unwrap(),
        "Pay a@example.org and b@example.org 3,280 yuan."
    );
    for broken in [
        "Pay X1 and X1 X3.",
        "Pay X2 and X1 X3.",
        "Pay X1 and X2 $X3.",
        "Pay X1 and X2 X33.",
    ] {
        assert!(mask.restore(broken, 1, true).is_none());
    }
    assert_eq!(
        amount("3,280 元，含税"),
        Some(("3,280 元".len(), "3,280", "元"))
    );
    assert_eq!(amount("30 days"), None);
    assert!(amount("3 元件").is_none());
}
#[test]
fn accept_context_movement_without_losing_objects_or_allowing_swaps() {
    let parts = super::literals(r"Set `retries` to 5 in config.json.");
    let mut calls = 0;
    let value = translate(&parts, true, &mut |s| {
        assert_eq!(s, "Set X1 to 5 in X2.");
        calls += 1;
        Ok("在X2中将X1设置为5。".to_owned())
    })
    .unwrap();
    assert_eq!(calls, 1);
    assert_eq!(value, "在config.json中将`retries`设置为5。");
    let m = Mask::build(&parts, false, false);
    for bad in [
        "X2 X1 6",
        "X1 X1 5",
        "X2 X1 X2 5",
        "X2 5",
        "X02 X1 5",
        "X2 X3 5",
    ] {
        assert!(m.restore(bad, 0, true).is_none(), "{bad}");
    }
    for s in [
        r"Copy from C:\Source to C:\Destination.",
        "Change USD 20 to USD 35.",
        "Email a@example.com and copy b@example.com.",
        "Reschedule from June 10, 2027 to June 15, 2027.",
    ] {
        let spans = super::literals(s);
        let m = Mask::build(&spans, false, false);
        assert_eq!(m.slots.len(), 2, "{s}");
        assert!(m.restore("X2 X1", 0, true).is_none(), "{s}");
    }
    let result = online(r"Set `timeout` in C:\Config\prod.json.", 0, |input| {
        assert_eq!(input, "Set X1 in X2.");
        Ok("在X2中设置X1。".to_owned())
    });
    assert_eq!(
        result.as_deref(),
        Ok(r"在C:\Config\prod.json中设置`timeout`。")
    );
}
#[test]
fn duration_mismatch_does_not_pass_merely_because_digits_match() {
    let parts = super::literals("Please renew within 30 days.");
    let mut count = 0;
    let value = translate(&parts, true, &mut |s| {
        count += 1;
        if s.contains("30") {
            Ok("请在30小时内续期。".into())
        } else {
            Ok("请在X1天内续期。".into())
        }
    })
    .unwrap();
    assert_eq!(value, "请在30天内续期。");
    assert_eq!(count, 2);
    assert!(translate(&parts, true, &mut |s| Ok(if s.contains("30") {
        "请在30分钟内续期。"
    } else {
        "请在X1分钟内续期。"
    }
    .into()))
    .is_err());
    assert!(super::temporal::duration_conflict(
        &super::literals("请在 48 小时内回复。"),
        "Please reply within 48 days.",
        false
    ));
    assert!(!super::temporal::duration_conflict(
        &super::literals("请在 2027 年 3 月 1 日前回复。"),
        "Reply by March 1, 2027.",
        false
    ));
}
