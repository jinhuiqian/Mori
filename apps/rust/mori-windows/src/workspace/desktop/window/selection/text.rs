//! Local dictionary lookups used by the translation card.
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::PathBuf,
};
fn root() -> PathBuf {
    let dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.join("Translation/Dictionaries")))
        .unwrap_or_default();
    #[cfg(debug_assertions)]
    if !dir.is_dir() {
        return PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../assets/native/Translation/Dictionaries");
    }
    dir
}
pub struct Entry {
    pub body: String,
    pub pronunciation: String,
}
// Strip only presentation punctuation for dictionary lookup. The original
// string is still displayed and passed intact to translation if there is no hit.
fn term(mut value: &str) -> &str {
    value = value.trim();
    for _ in 0..3 {
        value = value
            .trim_end_matches([',', '，', '。', '!', '！', '?', '？', ';', '；', '：', ':'])
            .trim_end();
        let Some(head) = value.chars().next() else {
            break;
        };
        let tail = match head {
            '“' => '”',
            '‘' => '’',
            '「' => '」',
            '《' => '》',
            '(' => ')',
            '（' => '）',
            '[' => ']',
            '【' => '】',
            '"' | '\'' | '`' => head,
            _ => break,
        };
        let Some(inner) = value.strip_prefix(head).and_then(|s| s.strip_suffix(tail)) else {
            break;
        };
        value = inner.trim();
    }
    // Keep acronyms such as U.S. and filenames intact.
    if let Some(stem) = value
        .strip_suffix('.')
        .filter(|s| s.chars().all(char::is_alphabetic))
    {
        return stem;
    }
    value
}
pub fn lookup(source: &str, target: i32) -> Option<Entry> {
    // Long selections and non-dictionary targets should not read a dictionary
    // or allocate a lowercased copy on the input thread.
    if !matches!(target, 0 | 1) || source.len() > 4 * 52 {
        return None;
    }
    let source = term(source);
    if let Some(term) = crate::translation::local_term(source, target) {
        return Some(Entry {
            body: term.to_owned(),
            pronunciation: String::new(),
        });
    }
    let word = source.trim().to_lowercase().replace('’', "'");
    if word.is_empty() || word.chars().count() > 48 || word.chars().any(char::is_control) {
        return None;
    }
    let chinese = word.chars().all(|c| ('\u{3400}'..='\u{9fff}').contains(&c));
    if target != i32::from(chinese) {
        return None;
    }
    let hash = word.as_bytes().iter().fold(2166136261u32, |hash, b| {
        (hash ^ *b as u32).wrapping_mul(16777619)
    });
    let mut f = File::open(root().join(if chinese { "zh-en.dict" } else { "en-zh.dict" })).ok()?;
    let mut data = [0u8; 8];
    f.read_exact(&mut data).ok()?;
    if &data != b"MTD1\0\x10\0\0" {
        return None;
    }
    f.seek(SeekFrom::Start(8 + 4 * (hash as u64 % 4096))).ok()?;
    f.read_exact(&mut data).ok()?;
    let start = u32::from_le_bytes(data[..4].try_into().ok()?) as u64;
    let end = u32::from_le_bytes(data[4..].try_into().ok()?) as u64;
    if start < 8 + 4097 * 4 || end <= start || end - start > 66000 || end > f.metadata().ok()?.len()
    {
        return None;
    }
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut block = String::new();
    flate2::read::ZlibDecoder::new(f.take(end - start))
        .take(256 * 1024)
        .read_to_string(&mut block)
        .ok()?;
    let line = block
        .lines()
        .find(|l| l.split_once('\t').is_some_and(|(key, _)| key == word))?;
    let mut fields = line.split('\t');
    let _ = fields.next();
    let pronunciation = fields.next()?.trim().trim_matches('/');
    let answer = fields
        .filter(|s| !s.is_empty())
        .take(3)
        .collect::<Vec<_>>()
        .join("\r\n");
    (!answer.is_empty()).then(|| Entry {
        body: answer,
        pronunciation: if !chinese
            && !pronunciation.is_empty()
            && pronunciation.len() <= 96
            && !pronunciation.chars().any(char::is_control)
        {
            format!("/{pronunciation}/")
        } else {
            String::new()
        },
    })
}

// Preserve prices exactly and translate only the currency name. No
// arithmetic, exchange rates, additional service or separate card.
pub fn currency_name(source: &str, target: i32) -> Option<String> {
    if !matches!(target, 0 | 1) || source.len() > 216 {
        return None;
    }
    let text: String = source
        .trim()
        .chars()
        .map(|c| match c {
            '！'..='～' => char::from_u32(c as u32 - 0xfee0).unwrap(),
            '￥' => '¥',
            '−' => '-',
            _ => c,
        })
        .collect();
    let first = text.find(|c: char| c.is_ascii_digit() || matches!(c, '+' | '-'))?;
    let prefix = text[..first].trim();
    let unsplit = &text[first..];
    let end = unsplit
        .find(|c: char| !c.is_ascii_digit() && !matches!(c, '+' | '-' | ',' | '.'))
        .unwrap_or(unsplit.len());
    let (amount, suffix) = unsplit.split_at(end);
    let raw = amount.strip_prefix(['+', '-']).unwrap_or(amount);
    let digits = |x: &str| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit());
    let whole = if let Some((whole, frac)) = raw.split_once('.') {
        if !digits(frac) {
            return None;
        }
        whole
    } else {
        raw
    };
    if !whole.split(',').enumerate().all(|(i, group)| {
        digits(group)
            && (!whole.contains(',')
                || if i == 0 {
                    group.len() <= 3
                } else {
                    group.len() == 3
                })
    }) {
        return None;
    }
    let suffix = suffix.trim();
    let id = if prefix.is_empty() || prefix == "¥" && matches!(code(suffix), Some("JPY" | "CNY")) {
        code(suffix)?
    } else {
        code(prefix)?
    };
    if !suffix.is_empty() && code(suffix) != Some(id) {
        return None;
    }
    Some(format!(
        "{amount} {}",
        if target == 0 { name(id) } else { id }
    ))
}
const CODES: [(&str, &str); 19] = [
    ("JPY", "日元"),
    ("CNY", "人民币"),
    ("USD", "美元"),
    ("HKD", "港元"),
    ("EUR", "欧元"),
    ("GBP", "英镑"),
    ("KRW", "韩元"),
    ("AUD", "澳元"),
    ("SGD", "新加坡元"),
    ("CAD", "加元"),
    ("CHF", "瑞士法郎"),
    ("TWD", "新台币"),
    ("NZD", "新西兰元"),
    ("THB", "泰铢"),
    ("INR", "印度卢比"),
    ("MYR", "马来西亚林吉特"),
    ("IDR", "印尼盾"),
    ("VND", "越南盾"),
    ("RUB", "卢布"),
];
fn code(name: &str) -> Option<&'static str> {
    let token = name
        .split_whitespace()
        .collect::<String>()
        .to_ascii_uppercase();
    Some(match token.as_str() {
        "美金" | "$" | "US$" | "USD$" => "USD",
        "€" => "EUR",
        "港币" | "HK$" | "HKD$" => "HKD",
        "JP¥" | "JPY¥" | "日圆" | "日圓" | "円" => "JPY",
        "元" | "¥" | "CN¥" | "CNY¥" | "RMB¥" | "RMB" => "CNY",
        "£" => "GBP",
        "₩" => "KRW",
        "NT$" => "TWD",
        "AU$" => "AUD",
        "CA$" => "CAD",
        "SG$" => "SGD",
        "NZ$" => "NZD",
        v => CODES.iter().find(|(id, local)| v == *id || v == *local)?.0,
    })
}
fn name(code: &str) -> &str {
    CODES.iter().find(|v| v.0 == code).map_or(code, |v| v.1)
}

#[test]
fn currency_words_translate_without_changing_values() {
    assert_eq!(
        currency_name("JP￥１４，５００", 0).as_deref(),
        Some("14,500 日元")
    );
    assert_eq!(
        currency_name("14,500.00 日元", 1).as_deref(),
        Some("14,500.00 JPY")
    );
    assert_eq!(
        currency_name("CN¥12.01", 0).as_deref(),
        Some("12.01 人民币")
    );
    for invalid in [
        "100 USD → JPY",
        "JP¥145 CNY",
        "10+7 USD",
        "￥12,34",
        "100",
        "JP¥",
    ] {
        assert!(currency_name(invalid, 0).is_none());
    }
}
#[test]
fn native_translation_dictionaries() {
    assert!(lookup("hello", 0).is_some() && lookup("文件", 1).is_some());
    assert!(lookup("hello", 2).is_none());
    let word = lookup("“contract”", 0).unwrap();
    assert!(!word.pronunciation.is_empty() && !word.body.contains(&word.pronunciation));
    assert_eq!(word.body, lookup("contract", 0).unwrap().body);
    for item in [
        "“contract”,",
        "( contract )",
        "contract.",
        "【‘contract’】。",
    ] {
        assert_eq!(lookup(item, 0).unwrap().body, word.body);
    }
    assert_eq!(term("U.S."), "U.S.");
    assert_eq!(term("client.v2."), "client.v2.");
    assert_eq!(term("can't"), "can't");
}
