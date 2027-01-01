//! Match only the current level of an existing scan. Filters never authorize
//! a file operation and never change cleanup eligibility.
#[derive(Default)]
pub(super) struct Query<'a> {
    words: Vec<&'a str>,
    bounds: Vec<(&'a str, u64)>,
}
fn quantity(text: &str) -> Option<u64> {
    let n = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(text.len());
    let k = match &text[n..] {
        "" | "b" => 0,
        "k" | "kb" | "kib" => 1,
        "m" | "mb" | "mib" => 2,
        "g" | "gb" | "gib" => 3,
        "t" | "tb" | "tib" => 4,
        _ => return None,
    };
    let size = text[..n].parse::<f64>().ok()? * 1024f64.powi(k);
    (size.is_finite() && size < u64::MAX as f64).then_some(size.round() as u64)
}
impl<'a> Query<'a> {
    pub fn new(input: &'a str) -> Self {
        let mut result = Self::default();
        for token in input.split_whitespace() {
            if let Some(rule) = [">=", "<=", ">", "<", "="]
                .into_iter()
                .find_map(|sign| Some((sign, quantity(token.strip_prefix(sign)?)?)))
            {
                result.bounds.push(rule)
            } else {
                result.words.push(token.trim_start_matches('*'))
            }
        }
        result
    }
    pub fn matches(&self, name: &str, n: u64) -> bool {
        if !self.bounds.iter().all(|&(op, q)| match op {
            ">=" => n >= q,
            "<=" => n <= q,
            ">" => n > q,
            "<" => n < q,
            _ => n == q,
        }) {
            return false;
        }
        if self.words.is_empty() {
            return true;
        }
        let lower = name.to_lowercase();
        self.words.iter().all(|term| {
            if term.starts_with('.') {
                lower.ends_with(term)
            } else {
                lower.contains(term)
            }
        })
    }
}
#[test]
fn map_filters_use_exact_extensions_and_binary_sizes() {
    let filter = Query::new("备份 .zip >=1.5gb <2gb");
    assert!(filter.matches("项目备份.ZIP", 1536 << 20));
    assert!(!filter.matches("项目备份.zip.tmp", 1536 << 20));
    assert!(!filter.matches("项目备份.zip", 2 << 30));
    assert!(!filter.matches("项目备份.zip", (1536 << 20) - 1));
    assert!(Query::new(">=bad").matches(">=Bad", 30));
}
