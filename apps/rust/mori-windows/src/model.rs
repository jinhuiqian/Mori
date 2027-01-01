//! Launcher state and ranking. No platform calls or UI dependencies.
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    time::{SystemTime, UNIX_EPOCH},
};

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub enum Source {
    #[default]
    Catalog,
    Favorite {
        updated: i64,
        file_name: String,
    },
    File {
        view: String,
    },
    Workspace {
        revision: Option<i64>,
    },
    Unavailable,
}
#[derive(Default, Clone, Deserialize, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub keywords: String,
    pub kind: String,
    pub action: String,
    pub icon: String,
    #[serde(skip)]
    pub source: Source,
    #[serde(skip)]
    pub server_id: String,
    #[serde(skip)]
    pub target: String,
    #[serde(skip)]
    pub managed: bool,
    #[serde(skip)]
    pub detail: String,
    #[serde(skip)]
    pub badge: String,
    #[serde(skip)]
    pub content: String,
    #[serde(skip)]
    pub body_match: Option<u64>,
    #[serde(skip)]
    pub category_name: String,
    pub sensitive: bool,
    pub is_directory: bool,
    pub reveal_only: bool,
    pub pinned: bool,
    pub use_count: u32,
    pub last_used_at: u64,
    #[serde(skip)]
    pub lower: String,
    #[serde(skip)]
    pub aliases: String,
}
impl Entry {
    pub fn prepare(&mut self) {
        self.lower = self.name.to_lowercase();
        self.aliases = self.keywords.to_lowercase();
        if self.kind.is_empty() {
            self.kind = "app".into()
        }
    }
    pub fn text_record(&self) -> bool {
        matches!(self.kind.as_str(), "text" | "script" | "clipboard")
    }
    pub fn file(&self) -> bool {
        self.kind == "file"
    }
    pub fn category(&self) -> &str {
        if !self.badge.is_empty() {
            return &self.badge;
        }
        if matches!(&self.source, Source::Favorite { .. }) {
            return if self.kind == "script" {
                "收藏脚本"
            } else {
                "收藏"
            };
        }
        match self.kind.as_str() {
            "setting" => "系统设置",
            "file" if self.is_directory => "文件夹",
            "file" => "文件",
            "script" => "收藏脚本",
            "text" => "收藏",
            "clipboard" => "剪贴板",
            "todo" => "待办",
            "environment" => "工作环境",
            _ if !self.action.is_empty() => "Mori",
            _ => "应用",
        }
    }
    pub fn first_line(&self) -> &str {
        self.content
            .lines()
            .map(str::trim)
            .find(|v| !v.is_empty())
            .unwrap_or(&self.name)
    }
    pub fn preview(&self) -> &str {
        if !self.detail.is_empty() {
            return &self.detail;
        }
        if self.text_record() {
            let line = self.first_line();
            if !line.is_empty() && line != self.name {
                return line;
            }
        }
        &self.category_name
    }
    pub fn usable(&self, phone: bool) -> bool {
        !matches!(self.source, Source::Unavailable)
            && self.action != "messages"
            && (phone || !matches!(self.action.as_str(), "send" | "library" | "mirror"))
    }
}

#[derive(Default, Clone, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Stat {
    #[serde(alias = "Count")]
    pub count: u32,
    #[serde(alias = "LastUsedAt")]
    pub last_used_at: u64,
}
#[derive(Default, Clone, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Prefs {
    #[serde(alias = "Pinned")]
    pub pinned: Vec<String>,
    #[serde(alias = "Recent")]
    pub recent: Vec<String>,
    #[serde(alias = "Hidden")]
    pub hidden: HashSet<String>,
    #[serde(alias = "Usage")]
    pub usage: HashMap<String, Stat>,
    #[serde(alias = "QueryUsage")]
    pub query_usage: HashMap<String, HashMap<String, Stat>>,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Scope {
    #[default]
    Global,
    Clipboard,
    Todo,
}
impl Scope {
    pub fn name(self) -> &'static str {
        match self {
            Self::Clipboard => "剪贴板",
            Self::Todo => "待办",
            _ => "",
        }
    }
}
#[derive(Default)]
pub struct Model {
    pub items: Vec<Entry>,
    pub map: HashMap<String, usize>,
    pub prefs: Prefs,
    pub hidden_order: Vec<String>,
    pub groups: [Vec<usize>; 3],
    pub pages: [usize; 3],
    pub columns: usize,
    pub rows: Vec<usize>,
    // Byte offsets into the existing public favorite preview, not another
    // copy of its text. Rebuilt together with the row identities.
    pub body_hits: HashMap<usize, (usize, usize)>,
    pub active: Option<usize>,
    pub scope: Scope,
    pub query: String,
    pub locked: bool,
    pub editing: bool,
    pub writable: bool,
    pub phone: bool,
    pub more_files: bool,
    pub generation: u64,
    pub completed: Option<usize>,
}
// Terms can match different fields. Fold a body at most once and only
// for a cased query that did not already match its short metadata.
pub(crate) fn covers(terms: &[&str], labels: &[&str], body: &str) -> bool {
    content_match(terms, labels, body).is_some()
}
pub(crate) fn content_match(terms: &[&str], labels: &[&str], body: &str) -> Option<usize> {
    match_window(terms, labels, body).map(|v| v.0)
}
/// Mixed office text is usually uncased CJK and ASCII. Find the candidate
/// byte directly instead of allocating another copy of a multi-MB note.
fn find_term<'a>(body: &'a str, term: &str, folded: &mut Option<String>) -> Option<usize> {
    if term.is_empty() {
        return Some(0);
    }
    if let Some(lower) = folded.as_ref() {
        return original_byte(body, lower, lower.find(term)?);
    }
    if !term.chars().any(char::is_lowercase) {
        return body.find(term);
    }
    if let Some((offset, byte)) = term
        .bytes()
        .enumerate()
        .find(|(_, b)| b.is_ascii_lowercase())
    {
        let bytes = body.as_bytes();
        let needle = term.as_bytes();
        if bytes.len() >= needle.len() {
            // The anchor is a single ASCII byte, and candidate equality
            // also verifies the UTF-8 boundaries of any adjoining text.
            let positions = &bytes[offset..offset + bytes.len() - needle.len() + 1];
            if let Some(found) = memchr::memchr2_iter(byte, byte.to_ascii_uppercase(), positions)
                .find(|&start| bytes[start..start + needle.len()].eq_ignore_ascii_case(needle))
            {
                return Some(found);
            }
        }
        if body.is_ascii() || !body.chars().any(|c| !c.is_ascii() && c.is_uppercase()) {
            return None;
        }
    }
    let lower = folded.get_or_insert_with(|| body.to_lowercase());
    original_byte(body, lower, lower.find(term)?)
}
fn original_byte(body: &str, lower: &str, byte: usize) -> Option<usize> {
    if lower.len() == body.len() && body.is_char_boundary(byte) {
        return Some(byte);
    }
    let mut len = 0;
    body.char_indices().find_map(|(i, c)| {
        let start = len;
        len += c.to_lowercase().map(char::len_utf8).sum::<usize>();
        (start <= byte && byte < len).then_some(i)
    })
}

pub(crate) fn match_window(terms: &[&str], labels: &[&str], body: &str) -> Option<(usize, usize)> {
    let mut folded = None;
    let mut first = usize::MAX;
    let mut last = 0;
    for &term in terms {
        if labels.iter().any(|s| s.contains(term)) {
            continue;
        }
        let position = find_term(body, term, &mut folded)?;
        first = first.min(position);
        last = last.max(position);
    }
    Some((first.min(last), last))
}
#[test]
fn mixed_search_uses_the_earliest_case_and_preserves_utf8_offsets() {
    let mut folded = None;
    let text = "资料 PDF发票\n".to_owned() + &"一般备注 ".repeat(4096) + "pdf发票";
    let first = text.find("PDF").unwrap();
    assert_eq!(find_term(&text, "pdf发票", &mut folded), Some(first));
    assert!(folded.is_none());
    assert_eq!(find_term(&text, "missing", &mut folded), None);
    assert!(folded.is_none());
    let unicode = "İstanbul 的 École 👋";
    let expected = unicode.find('É').unwrap();
    assert_eq!(
        match_window(&["école", "👋"], &[], unicode),
        Some((expected, unicode.find('👋').unwrap()))
    );
}

pub(crate) fn excerpt(value: &str, at: usize) -> String {
    excerpt_limit(value, at, 8, 120)
}
fn excerpt_limit(value: &str, at: usize, before: usize, budget: usize) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    let mut start = at;
    let mut spare = before;
    for (i, g) in value[..at].grapheme_indices(true).rev() {
        let n = g.encode_utf16().count();
        if n > spare {
            break;
        }
        start = i;
        spare -= n;
        if spare == 0 {
            break;
        }
    }
    let mut units = 0;
    let end = value[start..]
        .grapheme_indices(true)
        .find_map(|(i, g)| {
            units += g.encode_utf16().count();
            (units > budget).then_some(start + i)
        })
        .unwrap_or(value.len());
    let line = value[start..end]
        .replace("\r\n", " ")
        .replace(['\n', '\r', '\t', '\u{2028}', '\u{2029}'], " ");
    format!(
        "{}{}{}",
        if start > 0 { "…" } else { "" },
        line.trim(),
        if end < value.len() { "…" } else { "" }
    )
}
pub(crate) fn excerpt_window(body: &str, first: usize, last: usize) -> String {
    if first >= last || body[first..last].chars().take(29).count() <= 28 {
        return excerpt(body, first);
    }
    // Avoid pulling unrelated adjacent paragraphs into a two-hit snippet.
    let line = |at: usize, limit| {
        let split = |c: char| matches!(c, '\r' | '\n' | '\u{2028}' | '\u{2029}');
        let left = body[..at]
            .char_indices()
            .rev()
            .take(14)
            .find(|(_, c)| split(*c))
            .map_or(0, |(i, c)| i + c.len_utf8());
        let right = body[at..]
            .char_indices()
            .take(limit)
            .find(|(_, c)| split(*c))
            .map_or(body.len(), |(i, _)| at + i);
        excerpt_limit(&body[left..right], at - left, 11, limit)
    };
    let left = line(first, 30);
    let right = line(last, 87);
    format!(
        "{} … {}",
        left.trim_end_matches('…').trim_end(),
        right.trim_start_matches('…').trim_start()
    )
}
fn tier(n: &str, q: &str) -> i32 {
    if n == q {
        5
    } else if n.starts_with(q) {
        4
    } else if n.contains(q) {
        3
    } else {
        1
    }
}
fn recency(time: u64, stamp: u64) -> i32 {
    if stamp == 0 {
        return 0;
    }
    let ms = time.saturating_sub(stamp);
    match ms {
        0..=86400000 => 40,
        86400001..=259200000 => 30,
        259200001..=604800000 => 20,
        604800001..=2592000000 => 10,
        _ => 0,
    }
}
fn count_bonus(count: u32) -> i32 {
    ((f64::from(count) + 1.).log2() * 60.).round() as i32
}
fn subsequence(needle: &str, name: &str) -> bool {
    let mut it = name.bytes();
    needle.bytes().all(|b| it.any(|c| c == b))
}

impl Model {
    pub fn new() -> Self {
        Self {
            columns: 9,
            writable: true,
            ..Self::default()
        }
    }
    pub fn add(&mut self, mut item: Entry) -> usize {
        if let Some(&i) = self.map.get(&item.id) {
            return i;
        }
        item.prepare();
        let index = self.items.len();
        self.map.insert(item.id.clone(), index);
        self.items.push(item);
        index
    }
    pub fn searching(&self) -> bool {
        self.scope != Scope::Global || !self.query.trim().is_empty()
    }
    pub fn reset(&mut self) {
        self.scope = Scope::Global;
        self.editing = false;
        self.pages = [0; 3];
        self.query.clear();
        self.refresh_groups();
        self.change(String::new());
    }
    pub fn refresh_groups(&mut self) {
        let visible = |id: &String| {
            self.map
                .get(id)
                .copied()
                .filter(|i| !self.prefs.hidden.contains(id) && self.items[*i].usable(self.phone))
        };
        self.groups[0] = self
            .prefs
            .recent
            .iter()
            .filter(|id| !self.prefs.pinned.contains(id))
            .filter_map(visible)
            .filter(|i| self.items[*i].action.is_empty())
            .take(self.columns)
            .collect();
        for g in 1..=2 {
            self.groups[g] = self
                .prefs
                .pinned
                .iter()
                .filter_map(visible)
                .filter(|i| self.items[*i].action.is_empty() == (g == 1))
                .collect();
            self.pages[g] = self.pages[g].min(self.max_page(g));
        }
    }
    pub fn max_page(&self, g: usize) -> usize {
        self.groups[g].len().saturating_sub(1) / self.columns
    }
    pub fn visible(&self, g: usize) -> &[usize] {
        let v = &self.groups[g];
        let start = (self.pages[g] * self.columns).min(v.len());
        &v[start..(start + self.columns).min(v.len())]
    }
    pub fn cell(&self, i: usize) -> Option<(usize, usize)> {
        (0..3).find_map(|g| self.visible(g).iter().position(|&p| p == i).map(|c| (g, c)))
    }
    pub fn resize(&mut self, n: usize) {
        if n == self.columns {
            return;
        }
        self.columns = n.max(1);
        self.refresh_groups();
        for g in 1..=2 {
            if let Some(c) = self.groups[g].iter().position(|&i| Some(i) == self.active) {
                self.pages[g] = c / self.columns;
            }
        }
        if !self.searching() && self.active.and_then(|i| self.cell(i)).is_none() {
            self.active = self.first()
        }
    }
    pub fn first(&self) -> Option<usize> {
        (0..3).find_map(|g| self.visible(g).first().copied())
    }
    pub fn turn(&mut self, g: usize, delta: i32) {
        let old = self.pages[g];
        self.pages[g] = (old as i32 + delta).clamp(0, self.max_page(g) as i32) as usize;
        if self.pages[g] != old {
            self.active = self.visible(g).first().copied()
        }
    }
    pub fn arrow(&mut self, d: i32, vertical: bool) {
        if self.searching() {
            return;
        }
        if vertical {
            if let Some((g, c)) = self.active.and_then(|i| self.cell(i)) {
                let mut k = g as i32 + d;
                while (0..=2).contains(&k) {
                    let r = self.visible(k as usize);
                    if !r.is_empty() {
                        self.active = Some(r[c.min(r.len() - 1)]);
                        return;
                    }
                    k += d
                }
            }
        } else {
            let all: Vec<_> = (0..3)
                .flat_map(|g| self.visible(g).iter().copied())
                .collect();
            if let Some(p) = all.iter().position(|&n| Some(n) == self.active) {
                self.active = Some(all[(p as i32 + d).clamp(0, all.len() as i32 - 1) as usize]);
            }
        }
    }
    // Preserve the logical selection and the order under the pointer across
    // independently arriving index, file, favorite and private-workspace replies.
    // Dynamic results are usually at the tail. Unchanged catalog rows keep
    // both their slot and the existing map key, even across fast typing.
    fn remove_sources(&mut self, which: impl Fn(&Source) -> bool) -> bool {
        let mut removed = false;
        let mut index = 0;
        self.items.retain(|item| {
            if which(&item.source) {
                removed = true;
                self.map.remove(&item.id);
                false
            } else {
                if removed {
                    if let Some(slot) = self.map.get_mut(&item.id) {
                        *slot = index;
                    }
                }
                index += 1;
                true
            }
        });
        removed
    }
    pub fn change_input(&mut self, text: String) {
        if self.remove_sources(|s| matches!(s, Source::Workspace { .. } | Source::File { .. })) {
            self.refresh_groups();
        }
        // change() replaces rows, match spans, lock and selection together.
        self.change(text)
    }
    pub fn replace(&mut self, which: impl Fn(&Source) -> bool, new: Vec<Entry>) {
        let old_key = |i: usize| self.items.get(i).map(|e| e.id.clone());
        let selected = self.active.and_then(old_key);
        let completion = self.completed.and_then(old_key);
        let order: Vec<_> = if self.locked {
            self.rows.iter().copied().filter_map(old_key).collect()
        } else {
            vec![]
        };
        self.remove_sources(which);
        for e in new {
            if !e.id.is_empty() && !e.sensitive {
                self.add(e);
            }
        }
        self.refresh_groups();
        self.rows = order
            .iter()
            .filter_map(|k| self.map.get(k).copied())
            .collect();
        self.active = selected.as_ref().and_then(|k| self.map.get(k).copied());
        self.completed = completion.and_then(|k| self.map.get(&k).copied());

        self.rebuild();
        if !self.searching() {
            if let Some(n) = selected
                .as_ref()
                .and_then(|k| self.map.get(k).copied())
                .filter(|&n| self.cell(n).is_some())
            {
                self.active = Some(n)
            }
        } else if self.locked && selected.is_some_and(|id| !self.map.contains_key(&id)) {
            self.active = None;
        }
        if self.groups[1].is_empty() && self.groups[2].is_empty() {
            self.editing = false;
        }
    }
    pub fn catalog(&mut self, mut result: Value) -> bool {
        self.phone = result["hasPhone"].as_bool().unwrap_or(self.phone);
        self.writable = result["writable"].as_bool().unwrap_or(true);
        let entries = result.get_mut("entries").map(Value::take);
        let changed = entries.as_ref().is_some_and(Value::is_array);
        let mut items: Vec<Entry> = Vec::new();
        if let Some(Value::Array(rows)) = entries {
            items = rows
                .into_iter()
                .filter_map(|e| serde_json::from_value::<Entry>(e).ok())
                .filter(|e| !e.id.is_empty() && !e.name.is_empty())
                .collect();
        }
        for item in result["hiddenEntries"].as_array().into_iter().flatten() {
            if let Some(id) = item["id"].as_str() {
                items.push(Entry {
                    id: id.into(),
                    name: item["name"].as_str().unwrap_or("暂不可用的项目").into(),
                    source: Source::Unavailable,
                    ..Entry::default()
                });
            }
        }
        // The saved order is user-visible. Retain a restorable row for
        // an uninstalled app without showing a path or a raw identifier.
        self.hidden_order = result
            .get("hidden")
            .or_else(|| result.get("Hidden"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|key| !key.is_empty())
            .map(str::to_owned)
            .collect();
        for id in &self.hidden_order {
            items.push(Entry {
                id: id.clone(),
                name: "暂不可用的项目".into(),
                source: Source::Unavailable,
                ..Default::default()
            });
        }
        if let Ok(prefs) = serde_json::from_value::<Prefs>(result) {
            self.prefs = prefs;
        }
        self.replace(
            |s| matches!(s, Source::Unavailable) || changed && matches!(s, Source::Catalog),
            items,
        );
        changed
    }
    pub fn change(&mut self, q: String) {
        self.query = q;
        self.generation += 1;
        self.editing = false;
        self.locked = false;
        self.completed = None;
        self.more_files = false;
        self.rebuild()
    }
    pub fn match_bodies(&mut self, generation: u64, records: &Value) {
        if self.generation != generation || self.scope != Scope::Global || !self.searching() {
            return;
        }
        for row in crate::data::rows(records, "matches") {
            let key = format!("fav:{}", crate::data::text(row, "id"));
            if let Some(&i) = self.map.get(&key) {
                if matches!(self.items[i].source,Source::Favorite{updated,..} if Some(updated)==row["updatedAt"].as_i64())
                {
                    self.items[i].body_match = Some(generation);
                }
            }
        }
        self.rebuild();
    }
    pub fn target(&mut self, n: usize) {
        self.active = Some(n);
        if self.searching() {
            self.locked = true
        }
    }
    pub fn ghost(&self) -> Option<String> {
        if self.scope != Scope::Global || self.query.is_empty() {
            return None;
        }
        let e = self.items.get(self.active?)?;
        if !matches!(e.source, Source::Favorite { .. }) || e.sensitive {
            return None;
        }
        let q = self.query.to_lowercase();
        [e.first_line(), &e.name]
            .into_iter()
            .find(|s| s.len() > self.query.len() && s.to_lowercase().starts_with(&q))
            .map(str::to_owned)
    }
    pub fn rebuild(&mut self) {
        self.body_hits.clear();
        if !self.searching() {
            self.rows.clear();
            self.active = self.first();
            return;
        }
        let q = self
            .query
            .to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let time = now();
        let terms: Vec<_> = q.split_whitespace().collect();
        let compact = q.replace(' ', "");
        let fuzzy = compact.len() >= 3 && compact.bytes().all(|x| x.is_ascii_alphanumeric());
        let mut found = Vec::new();
        let mut paths = HashSet::new();
        let single = q.chars().count() == 1;
        let exact_history = self.prefs.query_usage.get(&q);
        let mut related_history = None;
        // Normally prefer the checked favorite. Once the user has pointed
        // at an indexed file, a late alias must not remove that exact target.
        let held_path = self
            .active
            .filter(|_| self.locked)
            .and_then(|i| self.items.get(i))
            .filter(|e| {
                matches!(e.source, Source::File { .. })
                    && !e.sensitive
                    && !self.prefs.hidden.contains(&e.id)
                    && !e.target.is_empty()
            })
            .map(|e| e.target.to_lowercase());
        let candidates = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, e)| !matches!(e.source, Source::File { .. }))
            .chain(
                self.items
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| matches!(e.source, Source::File { .. })),
            );
        for (i, e) in candidates {
            if e.sensitive || self.prefs.hidden.contains(&e.id) || !e.usable(self.phone) {
                continue;
            }
            if self.scope != Scope::Global {
                let allowed = match self.scope {
                    Scope::Clipboard => e.kind == "clipboard",
                    Scope::Todo => e.kind == "todo",
                    _ => false,
                };
                if allowed {
                    found.push((0, i))
                }
                continue;
            }
            if matches!(e.kind.as_str(), "todo" | "clipboard") {
                continue;
            }
            let n = e.lower.as_str();
            let score = if let Source::Favorite { file_name, .. } = &e.source {
                let file = file_name.to_lowercase();
                let hits = match_window(
                    &terms,
                    &[n, &file, &e.aliases],
                    if e.file() { "" } else { &e.content },
                );
                if e.body_match != Some(self.generation) && hits.is_none() {
                    continue;
                }
                if !e.file() {
                    if let Some((first, last)) = hits.filter(|&(a, b)| a > 0 || b > 0) {
                        self.body_hits.insert(i, (first, last));
                    }
                }
                if !e.target.is_empty() {
                    let path = e.target.to_lowercase();
                    if held_path.as_ref() == Some(&path) || !paths.insert(path) {
                        continue;
                    }
                }
                if self.completed == Some(i) {
                    100000
                } else {
                    let line = e.first_line().to_lowercase();
                    tier(n, &q).max(tier(&line, &q)).max(tier(&file, &q)) * 10000
                        + 1100
                        + if e.pinned { 150 } else { 0 }
                        + e.use_count.min(100) as i32
                        + recency(time, e.last_used_at)
                }
            } else if e.file() {
                if !paths.insert(e.target.to_lowercase()) {
                    continue;
                }
                let exact =
                    !e.is_directory && n.rsplit_once('.').is_some_and(|(stem, _)| stem == q);
                (if exact { 5 } else { tier(n, &q) }) * 10000 + 1000 + recency(time, e.last_used_at)
            } else {
                let (mut exact, mut longer, mut embedded) = (false, false, false);
                for alias in e.aliases.split_whitespace() {
                    if alias == q {
                        exact = true
                    } else if alias.starts_with(&q) {
                        longer = true
                    } else if !longer && alias.len() > q.len() && alias.contains(&q) {
                        embedded = true
                    }
                }
                let prefix = exact || longer;
                if single && !n.contains(&q) && !prefix {
                    continue;
                }
                let matches = terms.iter().all(|t| n.contains(t) || e.aliases.contains(t));
                if !(matches || (fuzzy && subsequence(&compact, n))) {
                    continue;
                }
                let leading = exact && (longer || !embedded);
                let base = if !matches {
                    100
                } else if n == q {
                    1200
                } else if leading {
                    1100
                } else if n.starts_with(&q) {
                    1000
                } else if n.split_whitespace().any(|s| s.starts_with(&q)) {
                    900
                } else if longer {
                    800
                } else if n.contains(&q) {
                    700
                } else if exact {
                    650
                } else {
                    400
                };
                let mut usage = if self.prefs.pinned.contains(&e.id) {
                    40
                } else {
                    0
                };
                let recent = self.prefs.recent.iter().position(|v| v == &e.id);
                if let Some(stat) = self.prefs.usage.get(&e.id).filter(|v| v.count > 0) {
                    usage += count_bonus(stat.count).min(260) + recency(time, stat.last_used_at);
                    if let Some(k) = recent {
                        usage += (15 - k as i32 / 2).max(0)
                    }
                } else if let Some(k) = recent {
                    usage += 30 - (k as i32).min(29)
                }
                if let Some(stat) = exact_history
                    .and_then(|m| m.get(&e.id))
                    .filter(|v| v.count > 0)
                {
                    usage +=
                        (120 + count_bonus(stat.count)).min(360) + recency(time, stat.last_used_at);
                } else if !single {
                    let related = related_history.get_or_insert_with(|| {
                        self.prefs
                            .query_usage
                            .iter()
                            .filter(|(k, _)| k.len() > q.len() && k.starts_with(&q))
                            .map(|(_, stats)| stats)
                            .collect::<Vec<_>>()
                    });
                    usage += related
                        .iter()
                        .filter_map(|b| b.get(&e.id))
                        .filter(|v| v.count > 0)
                        .map(|v| {
                            (60 + ((f64::from(v.count) + 1.).log2() * 30.).round() as i32).min(180)
                        })
                        .max()
                        .unwrap_or(0);
                }
                (if exact {
                    5
                } else {
                    tier(n, &q).max(if prefix { 3 } else { 1 })
                }) * 10000
                    + base
                    + if matches { usage } else { usage / 4 }
            };
            found.push((score, i));
        }
        if self.scope == Scope::Global {
            found.sort_unstable_by(|a, b| {
                b.0.cmp(&a.0)
                    .then_with(|| self.items[a.1].lower.cmp(&self.items[b.1].lower))
                    .then_with(|| {
                        let modified = |i: usize| match &self.items[i].source {
                            Source::File { .. } => self.items[i].last_used_at,
                            _ => 0,
                        };
                        modified(b.1).cmp(&modified(a.1))
                    })
                    .then_with(|| self.items[a.1].name.cmp(&self.items[b.1].name))
                    .then_with(|| self.items[a.1].id.cmp(&self.items[b.1].id))
            });
        }
        let mut next: Vec<_> = found.iter().map(|x| x.1).collect();
        if self.locked {
            let mut live: HashSet<_> = next.iter().copied().collect();
            let mut order: Vec<_> = self
                .rows
                .iter()
                .copied()
                .filter(|n| live.remove(n))
                .collect();
            order.extend(next.into_iter().filter(|n| live.contains(n)));
            next = order;
            if self.active.is_none() {
                self.active = next.first().copied()
            } else if !next.iter().any(|n| Some(*n) == self.active) {
                self.active = None
            }
        } else {
            self.active = next.first().copied()
        }
        self.rows = next;
    }
}
