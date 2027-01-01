//! Data, commands and identities exchanged with the guarded Windows shelf.
use super::tools::Tool;
use crate::{
    data::{text, truth},
    graphics::R,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[derive(Default, Debug, Deserialize, Clone, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Item {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub ext: String,
    pub size: i64,
    pub icon_key: String,
    pub origin_label: String,
    pub content_type: String,
    pub clip_when: String,
    pub characters: usize,
    pub managed: bool,
    #[serde(default = "present")]
    pub exists: bool,
}
fn present() -> bool {
    true
}
impl Item {
    pub fn content(&self) -> Option<&'static str> {
        if !self.exists || !self.managed {
            return None;
        }
        match self.content_type.as_str() {
            "text" => Some("文字"),
            "image" => Some("图片"),
            _ => None,
        }
    }
    pub fn media(&self) -> bool {
        matches!(self.kind.as_str(), "image" | "video")
    }
    pub fn regular(&self) -> bool {
        self.exists
            && self.kind != "folder"
            && !matches!(self.ext.as_str(), ".lnk" | ".url" | ".appref-ms")
    }
    fn separate_extension(&self) -> bool {
        !self.ext.is_empty()
            && !self
                .name
                .get(self.name.len().saturating_sub(self.ext.len())..)
                .is_some_and(|suffix| suffix.eq_ignore_ascii_case(&self.ext))
    }
    pub fn needs_tip(&self, full_name: bool) -> bool {
        !full_name || self.size > 0 || !self.origin_label.is_empty() || self.separate_extension()
    }
    pub fn details(&self) -> String {
        if !self.exists {
            return "文件暂不可用".into();
        }
        let mut parts = vec![self.name.clone()];
        if self.separate_extension() {
            parts.push(self.ext.trim_start_matches('.').to_uppercase());
        }
        if self.size > 0 {
            parts.push(match self.size {
                1..=1023 => format!("{} B", self.size),
                1024..=1048575 => format!("{:.0} KB", self.size as f64 / 1024.),
                1048576..=1073741823 => format!("{:.1} MB", self.size as f64 / 1048576.),
                _ => format!("{:.2} GB", self.size as f64 / 1073741824.),
            });
        }
        if !self.origin_label.is_empty() {
            parts.push(self.origin_label.clone());
        }
        parts.join(" · ")
    }
}
// Only exact camera-receipt names may be replaced by an easier-to-read clock.
// Renamed files, conflict suffixes and invalid calendar dates remain intact.
pub(super) fn camera(name: &str) -> Option<(String, String)> {
    let id = name.strip_prefix("Mori_")?.strip_suffix(".jpg")?;
    if id.len() != 19
        || !id.is_ascii()
        || id.as_bytes()[8] != b'_'
        || id.as_bytes()[15] != b'_'
        || !id
            .bytes()
            .enumerate()
            .all(|(i, c)| i == 8 || i == 15 || c.is_ascii_digit())
    {
        return None;
    }
    let num = |a: usize, b: usize| id[a..b].parse::<i32>().ok();
    let y = num(0, 4)?;
    let m = num(4, 6)?;
    let d = num(6, 8)?;
    let limit = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) {
                29
            } else {
                28
            }
        }
        _ => return None,
    };
    if d == 0 || d > limit || num(9, 11)? > 23 || num(11, 13)? > 59 || num(13, 15)? > 59 {
        return None;
    }
    Some((
        format!(
            "{}:{}:{}.{}",
            &id[9..11],
            &id[11..13],
            &id[13..15],
            &id[16..19]
        ),
        format!("{}/{}/{}", &id[..4], &id[4..6], &id[6..8]),
    ))
}

#[derive(Default, Deserialize, Clone)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Column {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub items: Vec<Item>,
}
impl Column {
    pub fn ids(&self) -> Vec<&str> {
        self.items.iter().map(|it| it.id.as_str()).collect()
    }
    pub fn all_present(&self) -> bool {
        self.items.iter().all(|it| it.exists)
    }
    pub fn can_drag_all(&self) -> bool {
        self.items.len() > 1 && self.all_present()
    }
}
#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Recipient {
    pub name: String,
    pub id: String,
    pub generation: i64,
}
impl Recipient {
    pub fn ready(&self) -> bool {
        !self.id.is_empty() && !self.name.is_empty()
    }
    pub fn add_to(&self, args: &mut Value) {
        args["phoneId"] = json!(self.id);
        args["phoneGeneration"] = json!(self.generation);
    }
}
#[derive(Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct ShelfState {
    pub revision: i64,
    pub visible: bool,
    pub pinned: bool,
    pub columns: Vec<Column>,
    pub active_column_id: String,
    pub dialog_mode: String,
    pub standalone: bool,
    pub phone_name: String,
    pub phone_id: String,
    pub phone_generation: i64,
}
/// Shared by the window host, hit testing and painting. The editor and the
/// file-dialog companion have separate fixed-height layouts.
#[derive(Clone, Copy)]
pub(super) struct ShelfLayout {
    pub header: f32,
    pub heading: f32,
    pub row: f32,
}
impl ShelfLayout {
    pub fn new(scale: f32) -> Self {
        Self {
            header: (25. * scale + 12.).ceil().clamp(44., 64.),
            heading: (19. * scale + 8.).ceil().clamp(36., 52.),
            row: (40. * scale).ceil().clamp(50., 82.),
        }
    }
}
impl ShelfState {
    pub fn count(&self) -> usize {
        self.columns.iter().map(|c| c.items.len()).sum()
    }
    pub fn recipient(&self) -> Recipient {
        Recipient {
            name: self.phone_name.clone(),
            id: self.phone_id.clone(),
            generation: self.phone_generation,
        }
    }
    pub fn dialog(&self) -> bool {
        !self.dialog_mode.is_empty()
    }
    pub fn folders(&self) -> bool {
        matches!(self.dialog_mode.as_str(), "folder" | "save")
    }
    pub fn column(&self, id: &str) -> Option<&Column> {
        self.columns.iter().find(|c| c.id == id)
    }
    pub fn item(&self, col: &str, id: &str) -> Option<&Item> {
        self.column(col)?.items.iter().find(|it| it.id == id)
    }
    pub fn preferred(&self, tools: Option<bool>, editing: bool, text_scale: f32) -> (i32, i32) {
        if self.dialog() {
            return (356, 548);
        }
        if let Some(batch) = tools {
            return (562, if batch { 424 } else { 340 });
        }
        let columns = self.columns.len().clamp(1, 4);
        let layout = ShelfLayout::new(text_scale);
        // A third column needs more usable depth. Keep the first three
        // drops at one height rather than moving the target under the mouse.
        let minimum = if editing || columns >= 3 { 3 } else { 2 };
        let rows = self
            .columns
            .iter()
            .map(|c| c.items.len())
            .max()
            .unwrap_or(0)
            .clamp(minimum, 9) as f32;
        let height = layout.header
            + layout.heading
            + layout.row * rows
            + 12.
            + if editing { 86. } else { 0. };
        (
            [338, 574, 780, 952][columns - 1],
            (height.ceil() as i32).clamp(202, 588),
        )
    }
    pub fn quick_items(&self) -> Vec<Recent> {
        self.columns
            .iter()
            .flat_map(|column| {
                column
                    .items
                    .iter()
                    .filter(|item| {
                        item.exists
                            && item.kind != "app"
                            && (!self.folders() || item.kind == "folder")
                    })
                    .map(|item| Recent {
                        icon_key: if item.media() {
                            item.icon_key.clone()
                        } else {
                            String::new()
                        },
                        column: Some(column.id.clone()),
                        id: item.id.clone(),
                        name: item.name.clone(),
                        source: column.name.clone(),
                        folder: item.kind == "folder",
                        ..Default::default()
                    })
            })
            .collect()
    }
}
#[derive(Default, Clone, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Recent {
    pub id: String,
    pub name: String,
    pub source: String,
    pub parent: String,
    pub distinguish: bool,
    pub used: String,
    pub time: i64,
    pub icon_key: String,
    pub folder: bool,
    pub missing: bool,
    pub pinned: bool,
    pub group: Option<u64>,
    #[serde(skip)]
    pub column: Option<String>,
}
#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct PlaceView {
    pub title: String,
    pub current: String,
    pub pinned: bool,
    pub depth: usize,
    pub forward: bool,
    pub positions: Vec<f32>,
    pub undo: String,
    #[serde(skip)]
    pub undo_until: Option<Instant>,
    pub more: bool,
    pub roots: Vec<u64>,
    pub rows: Vec<Recent>,
    #[serde(skip)]
    pub busy: bool,
    #[serde(skip)]
    pub failure: bool,
}

#[derive(Default)]
pub(super) struct PickerItems {
    pub files: Vec<Recent>,
    pub stored: Vec<Recent>,
    pub preferred: Vec<String>,
}
impl PickerItems {
    // Only at first layout. File-type updates or another incoming file must
    // not move a target after the user has started pointing at it.
    pub fn offer_upload(&mut self, id: &str) -> bool {
        if id.is_empty() {
            return false;
        }
        let Some(index) = self.stored.iter().position(|row| {
            row.id == id
                && !row.folder
                && !row.missing
                && (self.preferred.is_empty()
                    || self.preferred.iter().any(|ext| fits_type(&row.name, ext)))
        }) else {
            return false;
        };
        self.stored[..=index].rotate_right(1);
        true
    }
    pub fn shown(&self) -> &[Recent] {
        &self.files[..self.files.len().min(super::RECENT_LIMIT)]
    }
    // Apply the common dialog's file type to both tabs. A stable
    // partition leaves the user's column order intact within each group.
    // Never remove a file or pick one on the user's behalf.
    pub fn rank_stored(&mut self) {
        let types = &self.preferred;
        if !types.is_empty() {
            self.stored.sort_by_key(|row| {
                row.folder || !types.iter().any(|ext| fits_type(&row.name, ext))
            });
        }
    }
    pub fn rank_by_type(&mut self) {
        let types = &self.preferred;
        self.files.sort_by_key(|row| {
            let name = if row.source == "截图" {
                "image.png"
            } else {
                row.name.as_str()
            };
            let fits = types.iter().any(|ext| fits_type(name, ext));
            (!fits, std::cmp::Reverse(row.time))
        })
    }
    pub fn clear_recent(&mut self) {
        self.files.clear();
    }
    pub fn insert(&mut self, entry: Recent, destinations: bool) {
        if entry.folder == destinations {
            self.files.push(entry);
        }
    }
    pub fn contains(&self, id: &str) -> bool {
        self.shown().iter().any(|r| r.id == id)
    }
}
impl Recent {
    pub fn photo(&self) -> Option<(String, String)> {
        if !self.folder && (self.source == "手机接收" || self.column.is_some()) {
            camera(&self.name)
        } else {
            None
        }
    }
}
#[derive(Default)]
pub(super) struct HoverDrop {
    pub active: bool,
    pub kind: String,
    pub copy: bool,
    pub col: String,
    pub edge: i32,
    pub ticket: i64,
    pub over_phone: bool,
    pub over_header: bool,
}
impl HoverDrop {
    pub fn read(v: &Value, can_send: bool) -> Self {
        let active = truth(v, "dragging") || truth(v, "draggingIn");
        if !active {
            return Self::default();
        }
        let kind = text(v, "dragKind").to_owned();
        let ticket = if can_send && matches!(kind.as_str(), "files" | "screenshot") {
            v["phoneTicket"].as_i64().unwrap_or(0)
        } else {
            0
        };
        let over_phone = ticket > 0 && truth(v, "overPhone");
        let over_header = over_phone || truth(v, "overHeader");
        Self {
            active,
            kind,
            col: text(v, "dragColumnId").into(),
            copy: truth(v, "copyKey"),
            edge: if over_header {
                0
            } else {
                v["edge"].as_i64().unwrap_or_default().signum() as i32
            },
            ticket,
            over_phone,
            over_header,
        }
    }
}
pub(super) const PRESETS: [(&str, &str, &str); 8] = [
    ("folder", "文件夹", "folder_rounded"),
    ("tray", "中转", "inbox_rounded"),
    ("doc", "文档", "description_rounded"),
    ("image", "素材", "image_rounded"),
    ("apps", "应用", "apps_rounded"),
    ("code", "代码", "code_rounded"),
    ("star", "重要", "star_rounded"),
    ("work", "项目", "work_outline_rounded"),
];
pub(super) const QUICK: [(&str, &str); 4] = [
    ("项目文档", "doc"),
    ("设计素材", "image"),
    ("常用工具", "apps"),
    ("待处理", "work"),
];
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(super) enum Action {
    #[default]
    None,
    Block,
    Close,
    OpenRoot,
    New,
    Phone,
    Pin,
    Back,
    Tab(usize),
    Retry,
    CancelEdit,
    Submit,
    SetIcon(usize),
    Preset(usize),
    Undo(String),
    Name(String),
    ColMenu(String),
    Paste(String),
    Add(String),
    DragAll(String),
    Open(String, String),
    Copy(String, String),
    Forget(String, String),
    ItemMenu(String, String),
    RecentItem(Option<String>, String),
    Place(&'static str, String),
    Menu(usize),
    Dismiss,
    ConfirmClear,
    Field(usize),
    Select(Tool),
    Size(i32),
    Toggle(String),
    SetAll(Tool, bool),
    Order(String),
    Process,
    CancelJob(String),
    Cancel,
}
fn fits_type(name: &str, ext: &str) -> bool {
    name.len() > ext.len()
        && name.as_bytes()[name.len() - ext.len() - 1] == b'.'
        && name.as_bytes()[name.len() - ext.len()..].eq_ignore_ascii_case(ext.as_bytes())
}
#[derive(Clone)]
pub(super) struct Hit {
    pub rect: R,
    pub action: Action,
    pub label: String,
    pub file_tip: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Cmd {
    Process,
    CopyAsFile,
    CopyAll,
    Send,
    Reveal,
    Remove,
    Paste,
    Merge,
    Clear,
}
#[derive(Clone)]
pub(super) struct Choice {
    pub icon: &'static str,
    pub caption: String,
    pub command: Cmd,
    pub danger: bool,
    pub divider: bool,
}
pub(super) struct Menu {
    // These are pointer-only retargeting zones, never a tab order or a
    // second set of actions that may execute through an overlay.
    pub behind: Vec<Hit>,
    pub origin: (f32, f32),
    pub col: Column,
    pub item: Option<Item>,
    pub receiver: Recipient,
    pub choices: Vec<Choice>,
    pub neighbor: Option<String>,
    pub confirm: bool,
    pub scroll: f32,
    pub max_scroll: f32,
    pub opened: Instant,
}
pub(super) struct Editor {
    pub original: Option<String>,
    pub name: String,
    pub icon: String,
    pub saving: bool,
}
pub(super) struct Feedback {
    pub text: String,
    pub error: bool,
    pub until: Instant,
    pub moved: Option<String>,
}
#[derive(Default)]
pub(super) struct Scrolling {
    pub rails: Vec<super::scroll::Rail>,
    pub grab: Option<(String, f32)>,
    pub repoint: bool,
    pub x: f32,
    pub max_x: f32,
    pub y: HashMap<String, f32>,
    pub picker_lines: [f32; 2],
    pub limits: Vec<(String, R, f32)>,
    pub edge_due: Option<Instant>,
    pub order_due: Option<(i8, Instant)>,
    pub order_start: Option<(&'static str, f32)>,
    pub column_start: Option<f32>,
    pub step: f32,
    pub glide: Option<(Instant, f32, f32)>,
}
impl Scrolling {
    pub fn set_edge(&mut self, old: i32, next: i32) {
        if old != next {
            self.edge_due = (next != 0).then(|| Instant::now() + Duration::from_millis(350));
            self.glide = None;
        }
    }
    pub fn tick(&mut self, now: Instant, dir: i32) -> bool {
        if dir != 0 && self.edge_due.is_some_and(|at| now >= at) {
            let next = (self.x + dir as f32 * self.step.clamp(204., 280.)).clamp(0., self.max_x);
            self.edge_due = ((next - self.x).abs() >= 1.).then(|| now + Duration::from_millis(560));
            if next != self.x {
                self.glide = Some((now, self.x, next));
            }
        }
        let Some((start, from, to)) = self.glide else {
            return false;
        };
        let t = (now.saturating_duration_since(start).as_secs_f32() / 0.165).min(1.);
        self.x = from + (to - from) * (1. - (1. - t).powi(3));
        if t >= 1. {
            self.glide = None
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_original_valid_camera_receipts_are_abbreviated() {
        assert_eq!(
            camera("Mori_20240229_101502_008.jpg"),
            Some(("10:15:02.008".into(), "2024/02/29".into()))
        );
        assert!(camera("Mori_20260229_101502_008.jpg").is_none());
        assert!(camera("Mori_20260101_100002_008 (2).jpg").is_none());
        assert!(camera("Mori_20260101_250002_008.jpg").is_none());
    }
    #[test]
    fn drag_tickets_are_limited_to_sendable_items() {
        let mut message =
            json!({"dragging":true,"dragKind":"image","phoneTicket":918,"overPhone":true});
        assert_eq!(HoverDrop::read(&message, true).ticket, 0);
        message["dragKind"] = json!("screenshot");
        assert_eq!(HoverDrop::read(&message, false).ticket, 0);
        assert!(HoverDrop::read(&message, true).over_phone);
    }
}
