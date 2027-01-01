//! View data at the existing service boundary. All paths are display-only.
//! Commands pass opaque identifiers, revisions and the current workspace.
//! This crate has no catalog writer, clipboard reader or shell launch path.
use crate::model::{Entry, Scope, Source};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
pub fn wide(t: &str) -> Vec<u16> {
    t.encode_utf16().chain([0]).collect()
}
pub fn fonts() -> PathBuf {
    let native = std::env::current_exe()
        .unwrap_or_default()
        .with_file_name("assets")
        .join("fonts");
    #[cfg(debug_assertions)]
    if !native.join("NotoSansSC-400.ttf").is_file() {
        return PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../assets/native/fonts");
    }
    native
}
pub fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
pub fn truth(v: &Value, k: &str) -> bool {
    v[k].as_bool().unwrap_or(false)
}
pub fn number(v: &Value, k: &str) -> u64 {
    v[k].as_u64().unwrap_or(0)
}
pub fn rows<'a>(v: &'a Value, k: &str) -> impl Iterator<Item = &'a Value> {
    v[k].as_array().into_iter().flatten().filter(|e| {
        e.is_object() && !truth(e, "sensitive") && !truth(e, "secret") && !text(e, "id").is_empty()
    })
}
pub fn favorites(result: &Value) -> Vec<Entry> {
    rows(result, "items")
        .filter_map(|v| {
            let id = text(v, "id");
            let kind = text(v, "kind");
            if !matches!(kind, "text" | "script" | "file" | "") {
                return None;
            }
            let file_path = text(v, "filePath");
            let title = text(v, "title");
            let managed = kind == "file" && truth(v, "managed");
            let detail = if managed {
                // Show the document the user saved, not the internal ID directory.
                let name = text(v, "fileName");
                if name == title {
                    String::new()
                } else {
                    name.to_string()
                }
            } else if kind == "file" {
                if let Some((parent, name)) = file_path.rsplit_once(['\\', '/']) {
                    if name != title {
                        file_path.to_owned()
                    } else if parent.ends_with(':') {
                        format!("{parent}\\")
                    } else {
                        parent.to_owned()
                    }
                } else {
                    file_path.into()
                }
            } else {
                String::new()
            };
            let mut item = Entry {
                id: format!("fav:{id}"),
                server_id: id.into(),
                name: title.into(),
                kind: if kind.is_empty() {
                    "text".into()
                } else {
                    kind.into()
                },
                source: Source::Favorite {
                    updated: v["updatedAt"].as_i64().unwrap_or(0),
                    file_name: text(v, "fileName").into(),
                },
                target: file_path.into(),
                managed,
                reveal_only: truth(v, "revealOnly"),
                detail,
                content: text(v, "content").into(),
                keywords: text(v, "keywords").into(),
                category_name: text(v, "categoryName").into(),
                pinned: truth(v, "pinned"),
                use_count: number(v, "useCount").min(u32::MAX as u64) as u32,
                last_used_at: number(v, "lastUsedAt"),
                ..Default::default()
            };
            if item.name.is_empty() {
                item.name = item.first_line().to_owned();
            }
            Some(item)
        })
        .collect()
}
pub fn files(result: &Value, view: &str) -> Vec<Entry> {
    rows(result, "rows")
        .filter_map(|v| {
            let path = text(v, "path");
            if path.is_empty() {
                return None;
            }
            Some(Entry {
                id: format!("file:{}", path.to_lowercase()),
                server_id: text(v, "id").into(),
                source: Source::File { view: view.into() },
                kind: "file".into(),
                name: text(v, "name").into(),
                target: path.into(),
                detail: text(v, "directory").into(),
                is_directory: truth(v, "isDirectory"),
                reveal_only: truth(v, "revealOnly"),
                last_used_at: number(v, "modifiedAt"),
                ..Default::default()
            })
        })
        .collect()
}
impl Scope {
    pub fn key(self) -> &'static str {
        match self {
            Self::Clipboard => "clipboard",
            Self::Todo => "todo",
            Self::Global => "",
        }
    }
}
pub fn records(result: &Value, scope: Scope) -> Vec<Entry> {
    if scope == Scope::Global {
        return vec![];
    }
    rows(result, "rows")
        .take(60)
        .map(|v| {
            let id = text(v, "id");
            let badge = if scope == Scope::Todo {
                text(v, "day").to_string()
            } else {
                crate::ui::clipboard_date(number(v, "at"))
            };
            Entry {
                id: format!("{}:{id}", scope.key()),
                server_id: id.into(),
                kind: scope.key().into(),
                name: text(v, "title").into(),
                detail: text(v, "detail").into(),
                badge,
                source: Source::Workspace {
                    revision: v["revision"].as_i64(),
                },
                ..Default::default()
            }
        })
        .collect()
}
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Environment {
    pub id: String,
    pub name: String,
    pub count: usize,
    pub pages: usize,
}
pub fn environment_entry(id: usize, name: &str) -> Entry {
    Entry {
        id: format!("environment:{id}"),
        kind: "environment".into(),
        name: name.to_owned(),
        ..Default::default()
    }
}
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct BrowserPage {
    pub index: usize,
    pub address: String,
    pub title: String,
    pub active: bool,
    #[serde(skip)]
    pub omitted: bool,
}
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Placement {
    pub index: usize,
    pub name: String,
    pub folder: String,
    pub display: String,
    pub state: i32,
    pub browser: bool,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub work_width: i32,
    pub work_height: i32,
    pub pages: Vec<BrowserPage>,
    #[serde(skip)]
    pub expanded: bool,
    #[serde(skip)]
    pub extra: Option<String>,
}
// Browser tabs are persisted by original index, while the saved active
// index addresses the reduced list. Prefer the next tab on an equal tie.
pub(crate) fn tab_distance(active: usize, index: usize) -> (usize, bool) {
    (active.abs_diff(index), index < active)
}
impl Placement {
    pub(crate) fn start_tab(&self) -> Option<usize> {
        let original = self.pages.iter().find(|v| v.active).map_or(0, |v| v.index);
        self.pages
            .iter()
            .filter(|v| !v.omitted)
            .map(|v| v.index)
            .min_by_key(|i| tab_distance(original, *i))
    }
    // true selects all captured tabs. No quick selection can remove or
    // silently include a manually supplied address.
    pub(crate) fn tab_choice(&self) -> Option<bool> {
        if !self.browser || !self.expanded || self.pages.len() < 3 {
            return None;
        }
        if self.pages.iter().any(|v| v.omitted) {
            return Some(true);
        }
        (self.pages.iter().any(|p| p.active)
            && self.extra.as_deref().is_none_or(|s| s.trim().is_empty()))
        .then_some(false)
    }
    pub(crate) fn choose_tabs(&mut self, all: bool) {
        if self.tab_choice() == Some(all) {
            for page in &mut self.pages {
                page.omitted = !all && !page.active
            }
        }
    }
    pub fn fractions(&self) -> (f32, f32, f32, f32) {
        if self.state == 3 {
            return (0., 0., 1., 1.);
        }
        let u = self.work_width.max(1) as f32;
        let v = self.work_height.max(1) as f32;
        let w = (self.width as f32 / u).clamp(6. / 44., 1.);
        let h = (self.height as f32 / v).clamp(4. / 27., 1.);
        (
            (self.x as f32 / u).clamp(0., 1. - w),
            (self.y as f32 / v).clamp(0., 1. - h),
            w,
            h,
        )
    }
    pub fn display_label(&self) -> String {
        let raw = self.display.trim().trim_start_matches(r"\\.\");
        let mut name = match raw.strip_prefix("DISPLAY") {
            Some(index) if !index.is_empty() => format!("显示器 {index}"),
            _ => raw.to_string(),
        };
        if let Some(label) = match self.state {
            3 => Some("最大化"),
            2 => Some("最小化"),
            _ => None,
        } {
            if !name.is_empty() {
                name.push_str(" · ");
            }
            name.push_str(label);
        }
        name
    }
    pub fn content_label(&self) -> String {
        if !self.browser {
            return self.folder.clone();
        }
        let count = self.pages.iter().filter(|p| !p.omitted).count();
        let n = self
            .extra
            .as_deref()
            .filter(|v| !v.is_empty())
            .map_or(0, |urls| {
                urls.split_whitespace()
                    .collect::<std::collections::HashSet<_>>()
                    .len()
            });
        let mut terms = vec![];
        if count > 0 {
            terms.push(if count == self.pages.len() {
                format!("{count} 个网页")
            } else {
                format!("已选 {count} / {} 个网页", self.pages.len())
            });
        }
        if n > 0 {
            terms.push(format!("补充 {n} 个网址"));
        }
        if terms.is_empty() {
            if self.pages.is_empty() {
                if self.expanded {
                    "未读取网页".into()
                } else {
                    "未读取网页 · 可补充网址".into()
                }
            } else {
                "仅恢复浏览器窗口".into()
            }
        } else {
            terms.join("  ·  ")
        }
    }
    pub fn selection(&self) -> Value {
        let mut selection = json!({"index":self.index,"pages":self.pages.iter().filter(|p|!p.omitted).map(|p|p.index).collect::<Vec<_>>()});
        if let Some(urls) = &self.extra {
            selection["extra"] = json!(urls.split_whitespace().collect::<Vec<_>>());
        }
        selection
    }
}
#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct Workspace {
    pub device_id: Option<String>,
    pub generation: Option<i64>,
    pub online: bool,
    pub name: String,
}
impl Workspace {
    pub fn valid(&self) -> bool {
        self.device_id.is_some() && self.generation.is_some()
    }
    pub fn matches(&self, b: &Self) -> bool {
        self.device_id == b.device_id && self.generation == b.generation
    }
}
