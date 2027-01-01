//! The two text collections share the native search box, keyboard order
//! and row actions. Routes retain separate search text and no private rows.
mod disclosure;
mod editor;
mod list;
use crate::graphics::matches;
use editor::Edit;
pub(super) use editor::Field;
pub(super) use list::hover_row;
mod menu;
mod targets;
use super::{
    library::{Notice, Op, Request, Row, View},
    *,
};
use mori_workspace::history::Kind;
use std::sync::Arc;
pub(super) use targets::ClipTarget;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Button {
    Type(u8),
    Shelf(u8),
    AddCategory,
    CategoryEdit(usize),
    CategoryRemove(usize),
    Batch,
    All,
    Merge(bool),
    BatchFiles,
    Expand(usize),
    Detail(usize),
    Open(usize),
    PickCategory,
    Reveal(usize),
    PrivateCopy(usize),
    PrivatePin(usize),
    SecretMenu(usize),
    Undo,
    BatchDelete,
    Select(usize),
    Recording,
    ClipSettings,
    Sensitive,
    New,
    Edit(usize),
    Copy(usize),
    Preview(usize),
    Send(usize, u64),
    Context(usize),
    More(usize),
    Pin(usize),
    Collect(usize),
    Delete(usize),
    Cancel,
    Save,
    Script,
    Plain,
    File,
    Field(Field),
    Language,
    FormCategory,
    MarkPinned,
    MarkPrivate,
    PrivateEdit(usize),
    PrivateDelete(usize),
    Clear,
    Locate(usize),
    Relink(usize),
    Category(usize),
}
// Remember how to find a row, never keep rows, file bitmaps, expanded
// text, decrypted values, or a destructive selection alive across pages.
type RowPosition = (Arc<str>, i64, f32, f32);
#[derive(Default)]
struct ReadingPlace {
    query: String,
    section: u8,
    filter: u8,
    category: Option<String>,
    category_scroll: f32,
    scroll: f32,
    anchor: Option<RowPosition>,
    before_search: Option<RowPosition>,
}

#[derive(Default)]
pub(super) struct Records {
    places: [Option<Box<ReadingPlace>>; 2],
    restore: Option<RowPosition>,
    before_search: Option<RowPosition>,
    pub saving: bool,
    batch: bool,
    show_settings: bool,
    switches: [settings::SwitchMotion; 2],
    pub settings_moving: bool,
    selected: Vec<Arc<str>>,
    selection_order: std::collections::HashMap<Arc<str>, usize>,
    batch_viewport: Option<(f32, f32, f32)>,
    selected_files: usize,
    unavailable_files: std::collections::HashSet<u128>,
    selected_references: usize,
    batch_removing: bool,
    section: u8,
    slots: Vec<list::Slot>,
    layout_width: Option<(u32, bool, bool, u32)>,
    align_previews: bool,
    previews: Option<Box<files::ThumbnailCache<library::FileEntry>>>,
    pending_location: Option<Arc<str>>,
    expanded: Option<Arc<str>>,
    expanded_stats: (usize, usize),
    pub expanded_match: usize,
    expanding: bool,
    overview: list::Overview,
    favorite: bool,
    category: Option<String>,
    pub writing: bool,
    pub token: u64,
    view: View,
    visible: Vec<usize>,
    filter: u8,
    query: String,
    edit: Option<Edit>,
    snippets: std::collections::HashMap<Arc<str>, String>,
    marks: matches::Marks,
    pub scroll: f32,
    pub category_scroll: f32,
    pub feedback: Option<&'static str>,
    pub(super) copied_id: Option<Arc<str>>,
    reveal_pending: Option<(Arc<str>, i64)>,
    revealed: Option<disclosure::Revealed>,
    pending_delete: std::collections::HashMap<Arc<str>, [i64; 2]>,
    delete_owner: String,
    delete_at: Option<Instant>,
    loaded: bool,
}
impl Records {
    pub fn release_images(&mut self) {
        self.previews = None;
        self.unavailable_files.clear();
    }
    fn file_missing(&self, index: usize) -> bool {
        let Some(v) = self.view.rows.get(index).filter(|v| v.file.is_some()) else {
            return false;
        };
        u128::from_str_radix(&v.id, 16)
            .ok()
            .is_some_and(|id| self.previews.as_ref().is_some_and(|c| c.missing(id)))
    }
    pub fn current_file(&self, id: &Arc<str>, timestamp: i64, path: &std::path::Path) -> bool {
        self.view.rows.iter().any(|r| {
            &r.id == id && r.time == timestamp && r.file.as_ref().is_some_and(|f| f.path == path)
        })
    }
    pub fn change_page(&mut self, from: Page, to: Page) {
        use std::mem::take;
        let slot = |page| match page {
            Page::Clipboard => Some(0usize),
            Page::Favorites => Some(1),
            _ => None,
        };
        let mut places = take(&mut self.places);
        if let Some(i) = slot(from) {
            // A temporary launcher reveal does not become a persistent filter.
            if self.pending_location.is_none() {
                places[i] = Some(Box::new(ReadingPlace {
                    anchor: self.restore.take().or_else(|| self.history_position()),
                    before_search: self.before_search.take(),
                    query: take(&mut self.query),
                    section: self.section,
                    filter: self.filter,
                    category: self.category.take(),
                    category_scroll: self.category_scroll,
                    scroll: self.scroll,
                }));
            }
        }
        self.switch();
        self.favorite = to == Page::Favorites;
        if let Some(saved) = slot(to).and_then(|i| places[i].take()) {
            self.query = saved.query;
            self.section = saved.section;
            self.filter = saved.filter;
            self.category = saved.category;
            self.category_scroll = saved.category_scroll;
            self.scroll = saved.scroll;
            self.restore = saved.anchor;
            self.before_search = saved.before_search;
        }
        self.places = places;
    }
    pub fn pause_text(&mut self) {
        self.close_private();
        self.feedback = None;
        if self.batch {
            self.end_batch();
        }
    }
    pub fn clear_places(&mut self) {
        self.places = Default::default();
        self.restore = None;
        self.before_search = None;
    }
    pub fn switch(&mut self) {
        let token = self.token.wrapping_add(1).max(1);
        self.close_private();
        let edit = self.edit.take();
        let pending_delete = std::mem::take(&mut self.pending_delete);
        let delete_owner = std::mem::take(&mut self.delete_owner);
        *self = Self {
            edit,
            pending_delete,
            delete_owner,
            delete_at: self.delete_at,
            token,
            ..Default::default()
        };
    }
    pub fn editing(&self, favorites: bool) -> bool {
        favorites && self.edit.is_some()
    }
    pub(super) fn has_uncategorized(&self) -> bool {
        self.overview.has_uncategorized()
    }
    pub fn escape(&mut self, favorites: bool) -> Option<Button> {
        if self.editing(favorites) || self.batch {
            return Some(Button::Cancel);
        }
        if self.revealed.is_some() || self.reveal_pending.is_some() {
            self.conceal();
            return None;
        }
        if !favorites && self.expanded.take().is_some() {
            self.expanding = false;
            return None;
        }
        if self.show_settings {
            self.show_settings = false;
            return None;
        }
        (!self.query.is_empty() || self.pending_location.is_some()).then_some(Button::Clear)
    }
    pub fn batch(&self) -> bool {
        self.batch
    }
    pub(super) fn batch_size(&self) -> usize {
        self.selected.len()
    }
    pub(super) fn references_only(&self) -> bool {
        self.selected_references > 0 && self.selected_references == self.selected.len()
    }
    fn index_selection(&mut self) {
        self.selection_order.clear();
        self.selection_order.extend(
            self.selected
                .iter()
                .cloned()
                .enumerate()
                .map(|(i, id)| (id, i)),
        );
        self.selected_files = 0;
        self.selected_references = 0;
        if self.favorite && !self.selected.is_empty() {
            for &i in &self.visible {
                let row = &self.view.rows[i];
                if let Some(file) = row
                    .file
                    .as_ref()
                    .filter(|_| self.selection_order.contains_key(&row.id))
                {
                    self.selected_files += 1;
                    self.selected_references += usize::from(!file.managed);
                }
            }
        }
    }
    pub(super) fn unavailable_selection(&self) -> bool {
        !self.unavailable_files.is_empty()
            && self.selected.iter().any(|id| {
                u128::from_str_radix(id, 16)
                    .ok()
                    .is_some_and(|v| self.unavailable_files.contains(&v))
            })
    }
    fn selection_files(&self) -> Option<Vec<(Arc<str>, i64)>> {
        if !self.batch
            || !self.favorite
            || self.selected.is_empty()
            || self.selected.len() != self.selected_files
            || self.unavailable_selection()
        {
            return None;
        }
        let mut ordered = vec![None; self.selected.len()];
        for &i in &self.visible {
            let row = &self.view.rows[i];
            if let Some(&slot) = self.selection_order.get(&row.id) {
                row.file.as_ref()?;
                ordered[slot] = Some((row.id.clone(), row.time));
            }
        }
        ordered.into_iter().collect()
    }
    pub(super) fn current_files(&self, copy: &library::FileCopy) -> bool {
        self.batch
            && self.favorite
            && self.selected.len() == copy.files.len()
            && self
                .selected
                .iter()
                .zip(&copy.files)
                .all(|(id, (key, stamp, file))| {
                    id == key && self.current_file(key, *stamp, &file.path)
                })
    }
    fn update_query(&mut self, raw: String) {
        let query = raw.trim().to_lowercase();
        let old = self.query.trim();
        let narrow = self.loaded
            && self.pending_location.is_none()
            && !old.is_empty()
            && query.starts_with(&old.to_lowercase());
        if old.is_empty() && !query.is_empty() && self.pending_location.is_none() {
            self.before_search = self.restore.take().or_else(|| self.history_position());
        }
        self.pending_location = None;
        self.restore = if query.is_empty() {
            self.before_search.take()
        } else {
            None
        };
        self.expanded = None;
        self.query = raw;
        self.scroll = 0.;
        self.filter_rows(&query, narrow);
    }
    fn refresh(&mut self) {
        let query = self.query.trim().to_lowercase();
        self.filter_rows(&query, false);
    }
    fn filter_rows(&mut self, query: &str, narrow: bool) {
        if self.section == 3 && !self.has_uncategorized() {
            self.section = 0;
        }
        let terms: Vec<_> = query.split_whitespace().collect();
        self.marks.reset(&terms);
        self.snippets.clear();
        // Only appending to an unchanged query can narrow the old projection.
        // All category switches, edits, un-deletes and new data use refresh().
        // Compact in place so a large clipboard needs no second index vector.
        if !narrow {
            self.align_previews = false;
        }
        let length = if narrow {
            self.visible.len()
        } else {
            self.view.rows.len()
        };
        let mut matched = 0;
        let mut labels = String::new();
        for slot in 0..length {
            let i = if narrow { self.visible[slot] } else { slot };
            let row = &self.view.rows[i];
            if !self.favorite && self.pending_delete.contains_key(&row.id) {
                continue;
            }
            if (self.section == 1 && !row.pinned)
                || (self.section == 2 && row.last_used <= 0 && row.uses == 0)
                || self.section == 3 && self.view.categories.iter().any(|c| c.id == row.category)
                || self.category.as_ref().is_some_and(|v| v != &row.category)
            {
                continue;
            }
            if !(match self.filter {
                0 => true,
                1 => row.pinned,
                7 => row.file.is_some(),
                n => row.file.is_none() && row.kind as u8 + 2 == n,
            }) {
                continue;
            }
            // Searching within a shelf must not move the text column as
            // the last photo is filtered out and back in.
            if self.favorite && !self.align_previews {
                self.align_previews = row.file.as_ref().is_some_and(list::visual);
            }
            if !terms.is_empty() {
                if self.favorite {
                    labels.clear();
                    let cat = self
                        .view
                        .categories
                        .iter()
                        .find(|c| c.id == row.category)
                        .map(|c| c.name.as_str())
                        .unwrap_or("");
                    let filename = row
                        .file
                        .as_ref()
                        .and_then(|f| f.path.file_name())
                        .and_then(|n| n.to_str())
                        .unwrap_or("");
                    for value in [
                        row.title.as_ref(),
                        row.tags.as_str(),
                        row.language.as_str(),
                        cat,
                        filename,
                    ] {
                        if value.is_empty() {
                            continue;
                        }
                        if !labels.is_empty() {
                            labels.push(' ');
                        }
                        if value.is_ascii() {
                            let at = labels.len();
                            labels.push_str(value);
                            labels[at..].make_ascii_lowercase();
                        } else if value.chars().any(char::is_uppercase) {
                            labels.push_str(&value.to_lowercase());
                        } else {
                            labels.push_str(value);
                        }
                    }
                }
                let Some((first, last)) = crate::model::match_window(&terms, &[&labels], &row.body)
                else {
                    continue;
                };
                if row.file.is_none() && (last > 0 || first > 0) {
                    let body = &row.body;
                    if (first > 0
                        && (body[..first].chars().take(11).count() > 10
                            || body[..last].contains(['\r', '\n'])))
                        || first != last
                            && (body[first..last].contains(['\r', '\n'])
                                || body[first..last].chars().take(29).count() > 28)
                    {
                        self.snippets.insert(
                            row.id.clone(),
                            crate::model::excerpt_window(body, first, last),
                        );
                    }
                }
            }
            if matched < self.visible.len() {
                self.visible[matched] = i;
            } else {
                self.visible.push(i);
            }
            matched += 1;
        }
        self.visible.truncate(matched);
        if self.section == 2 && !narrow {
            self.visible.sort_by_key(|&i| {
                let row = &self.view.rows[i];
                std::cmp::Reverse((row.last_used, row.uses))
            });
        }
        if let Some(id) = self.pending_location.as_ref() {
            if let Some(pos) = self
                .visible
                .iter()
                .position(|&i| self.view.rows[i].id == *id)
            {
                self.visible[..=pos].rotate_right(1)
            }
        }
        if self.batch {
            let ids = self
                .visible
                .iter()
                .map(|i| self.view.rows[*i].id.clone())
                .collect::<std::collections::HashSet<_>>();
            self.selected.retain(|v| ids.contains(v));
            self.index_selection();
        }
        self.build_slots();
    }
}
impl App {
    pub fn is_records(&self) -> bool {
        matches!(self.route.page, Page::Clipboard | Page::Favorites)
    }
    pub fn protected_input(&self) -> bool {
        self.panel.as_ref().is_some_and(|p| p.sensitive)
            || (self.editing_fav()
                && self
                    .records
                    .edit
                    .as_ref()
                    .is_some_and(|e| e.form.private || e.form.was_private))
    }
    pub fn editing_fav(&self) -> bool {
        self.records.editing(self.route.page == Page::Favorites)
    }
    pub fn editor_text(&self) -> &str {
        if let Some(p) = &self.panel {
            return p.text.as_deref().unwrap_or("");
        }
        if self.route.page == Page::Disk {
            return self.disk.text();
        }
        if self.images() {
            return &self.shots.query;
        }
        if self.file_mode() {
            return &self.file_view.query;
        }
        if self.editing_fav() {
            self.records.edit.as_ref().unwrap().value()
        } else if self.is_records() {
            &self.records.query
        } else if self.route.page == Page::Todo {
            &self.input
        } else {
            ""
        }
    }
    pub fn edit_limit(&self) -> usize {
        if self.panel.as_ref().is_some_and(Panel::person_input) {
            return 80;
        }
        if self.panel.as_ref().and_then(Panel::clock_typing).is_some() {
            return 16;
        }
        if self.panel.as_ref().is_some_and(Panel::editing_rule) {
            return 8448;
        }
        if self.route.page == Page::Disk {
            return 512;
        }
        if self.file_mode() && self.panel.is_none() {
            return 240;
        }
        if self.panel.is_some() {
            return 524288;
        }
        if self.editing_fav() {
            self.records.edit.as_ref().unwrap().limit()
        } else if self.is_records() {
            240
        } else {
            8448
        }
    }
    pub fn read_text(&mut self, value: String) {
        if let Some(p) = &mut self.panel {
            if p.text.is_some() {
                p.text = Some(value)
            }
            return;
        }
        if self.route.page == Page::Disk {
            self.disk.typing(value);
            return;
        }
        if self.editor_text() == value {
            return;
        }
        if self.images() {
            self.search_shots(value.replace(['\r', '\n'], " "));
            return;
        }
        if self.file_mode() {
            self.file_view.search_for(value.replace(['\r', '\n'], " "));
            self.preview = None;
            self.controls.down = None;
            return;
        }
        if self.editing_fav() {
            self.records.edit.as_mut().unwrap().set(value);
        } else if self.is_records() {
            self.records.conceal();
            let r = &mut self.records;
            let raw = if value.contains(['\r', '\n']) {
                value.replace(['\r', '\n'], " ")
            } else {
                value
            };
            r.update_query(raw);
            self.controls.focus = None;
            self.controls.down = None;
            self.controls.hot = None;
            self.controls.areas.clear();
        } else if self.route.page == Page::Todo {
            self.input = value;
            self.parse();
        }
    }
    pub fn request_library(&mut self, op: Op) {
        if !self.is_records() || self.records.saving || !self.loaded {
            return;
        }
        if matches!(op, Op::Used(..)) {
            // Copy and send have already succeeded. Their usage counters do
            // not own the editor, action buttons or a pending form receipt.
            self.worker.send(Command::Library(Request {
                page: self.route.page,
                op,
                token: self.records.token,
            }));
            return;
        }
        let r = &mut self.records;
        if let Op::Reveal(id, stamp) = &op {
            let toggle = r.is_revealed(id, *stamp);
            r.conceal();
            if toggle {
                return;
            }
            if !r.has_private(id, *stamp) {
                return;
            }
            r.expanded = None;
            r.reveal_pending = Some((id.clone(), *stamp));
        }
        self.error = None;
        r.feedback = None;
        let writing = !matches!(
            op,
            Op::Open | Op::CopyPrivate(..) | Op::CopyFiles(..) | Op::Reveal(..)
        );
        r.saving = self.worker.send(Command::Library(Request {
            page: self.route.page,
            op,
            token: r.token,
        }));
        r.writing = r.saving && writing;
        if !r.saving {
            r.reveal_pending = None;
            self.error = Some("操作繁忙，请重试。")
        }
    }
    pub fn library_reply(&mut self, notice: Notice) -> bool {
        let text_page = self.is_records() && !self.images();
        let records = &mut self.records;
        if notice.token != records.token || notice.page != self.route.page {
            return false;
        }
        if notice.background && notice.page == Page::Favorites {
            if let Ok(Some(view)) = notice.result {
                if let Some(usage) = view.usage {
                    records.apply_usage(usage);
                }
            }
            return false;
        }
        let show = if notice.background {
            None
        } else {
            records.reveal_pending.take()
        };
        if !notice.background {
            records.saving = false;
            records.writing = false;
        }
        let removed_batch = !notice.background && std::mem::take(&mut records.batch_removing);
        let mut reset = false;
        if !notice.background && self.panel.as_ref().is_some_and(Panel::saving_category) {
            if notice.result.is_ok() {
                self.panel = None;
                reset = true;
            } else if let Some(panel) = self.panel.as_mut() {
                panel.saving_details = false;
            }
        }
        match notice.result {
            Err(e) => {
                self.error = Some(e);
                records.feedback = None;
                records.refresh();
            }
            Ok(Some(mut view)) => {
                if let Some(copy) = view.file_copy.take() {
                    if text_page
                        && self.panel.is_none()
                        && !self.switching
                        && records.current_files(&copy)
                    {
                        self.intent = Some(Intent::CopyFavoriteFiles(copy));
                    }
                    return false;
                }
                if let Some(copy) = view.private_copy.take() {
                    if text_page
                        && self.panel.is_none()
                        && !self.switching
                        && records.has_private(&copy.id, copy.stamp)
                    {
                        self.intent = Some(Intent::CopyPrivate(copy));
                    }
                    return false;
                }
                if let Some(form) = view.edit.take() {
                    records.edit = Some(Edit::new(form));
                    reset = true
                }
                if let Some(secret) = view.reveal.take() {
                    if let Some((id, stamp)) = show.filter(|(id, stamp)| {
                        text_page
                            && self.panel.is_none()
                            && !self.switching
                            && records.has_private(id, *stamp)
                    }) {
                        records.revealed = Some(disclosure::Revealed::new(id, stamp, secret));
                        records.expanding = true;
                        self.controls.areas.clear();
                        self.controls.down = None;
                        self.controls.hot = None;
                    }
                    return false;
                }
                if records
                    .category
                    .as_ref()
                    .is_some_and(|v| !view.categories.iter().any(|c| c.id == *v))
                {
                    records.category = None
                }
                let reading = if text_page && notice.background && !self.controls.scrollbar.held() {
                    records.history_position()
                } else {
                    None
                };
                if notice.saved {
                    let edit = records.edit.take();
                    // An edit can change whether a result still matches. Do not
                    // silently widen an existing category or search on save.
                    if edit.as_ref().is_none_or(|v| v.form.id.is_none()) {
                        if let Some(edit) = edit {
                            if records.category.as_ref() != Some(&edit.form.category) {
                                records.category = None
                            }
                        }
                        records.section = 0;
                        records.scroll = 0.;
                        records.filter = 0;
                        records.query.clear();
                    }
                    records.pending_location = None;
                    records.feedback = Some("已保存");
                    reset = true;
                }
                if removed_batch {
                    records.batch = false;
                    records.selected.clear();
                    records.index_selection();
                    records.feedback = Some("已移除所选收藏");
                }
                records.favorite = notice.page == Page::Favorites;
                if !records.favorite {
                    records
                        .pending_delete
                        .retain(|id, stamp| view.versions.get(id) == Some(stamp));
                    if records.pending_delete.is_empty() {
                        records.delete_at = None
                    }
                }
                if records.favorite
                    && records.previews.is_some()
                    && !records
                        .view
                        .rows
                        .iter()
                        .filter(|v| v.file.is_some())
                        .map(|v| (&v.id, v.time))
                        .eq(view
                            .rows
                            .iter()
                            .filter(|v| v.file.is_some())
                            .map(|v| (&v.id, v.time)))
                {
                    records.release_images();
                }
                let background = notice.background && notice.page == Page::Clipboard;
                if background && text_page {
                    let affected = self.panel.as_ref().is_some_and(|p| {
                        p.clip_target.as_ref().map_or_else(
                            || !p.independent_of_rows(),
                            |key| key.locate(&view).is_none(),
                        )
                    });
                    if affected {
                        self.panel = None;
                        self.controls = Controls::default();
                        reset = true;
                    } else if self.panel.is_none() {
                        let c = &mut self.controls;
                        c.hot = records.retain_action(&view, c.hot);
                        c.down = records.retain_action(&view, c.down);
                        c.focus = records.retain_action(&view, c.focus);
                        c.areas.clear();
                        c.record_rows.clear();
                        c.excerpt = None;
                    }
                }
                records.view = view;
                records.overview = list::Overview::new(&records.view);
                if let Some(id) = records
                    .pending_location
                    .as_ref()
                    .filter(|_| !records.loaded)
                {
                    if let Some(row) = records.view.rows.iter().find(|row| row.id == *id) {
                        records.query = row.title.chars().take(240).collect();
                        reset = true
                    } else {
                        records.pending_location = None;
                        self.error = Some("收藏已变更。")
                    }
                }
                records.loaded = true;
                records.refresh();
                if let Some(position) = reading {
                    records.resume_history(position);
                }
                if !background {
                    self.controls.areas.clear();
                    self.controls.hot = None;
                    self.controls.down = None;
                    if matches!(self.controls.focus, Some(Action::Record(_))) {
                        self.controls.focus = None;
                    }
                }
            }
            Ok(None) => {}
        }
        reset
    }
    pub(super) fn finish_merge(&mut self, copied: bool) {
        if !copied {
            self.error = Some("剪贴板正被其他应用占用，请重试。");
            return;
        }
        let feedback = if self.records.selected_files > 0 {
            "已复制文件"
        } else if self.records.selected.len() == 1 {
            "已复制"
        } else {
            "已合并复制"
        };
        self.records.end_batch();
        self.records.feedback = Some(feedback);
        self.error = None;
    }
    pub fn copied(&mut self, index: usize, ok: bool) {
        if !ok {
            self.error = Some("剪贴板正被其他应用占用，请重试。");
            return;
        }
        self.error = None;
        if self.route.page == Page::Favorites {
            if let Some(row) = self.records.view.rows.get(index) {
                self.request_library(Op::Used(row.id.clone(), row.time));
            }
        }
        self.records.copied_id = self.records.view.rows.get(index).map(|v| v.id.clone());
        self.records.feedback = Some("已复制");
    }
    pub fn import_references(&mut self, paths: Vec<std::path::PathBuf>, over: Option<Action>) {
        if self.route.page != Page::Favorites
            || self.editing_fav()
            || self.records.writing
            || self.records.batch
            || self.records.saving
        {
            return;
        }
        let category = match over {
            Some(Action::Record(Button::Category(i))) => {
                self.records.view.categories.get(i).map(|v| v.id.clone())
            }
            _ => self.records.category.clone(),
        };
        self.request_library(Op::Manage(library::Manage::Add(
            paths,
            false,
            category.unwrap_or_default(),
        )));
    }
    pub(super) fn favorite_sequence(&self, video: bool) -> Vec<(usize, Arc<str>, i64)> {
        self.records
            .visible
            .iter()
            .filter_map(|&i| {
                let row = self.records.view.rows.get(i)?;
                if self.records.file_missing(i) {
                    return None;
                }
                let name = row.file.as_ref()?.path.file_name()?.to_str()?;
                let media = if video {
                    documents::video(name)
                } else {
                    documents::photo(name)
                };
                media.then(|| (i, row.id.clone(), row.time))
            })
            .collect()
    }
    fn save_favorite_copy(&mut self, id: Arc<str>, stamp: i64, path: std::path::PathBuf) {
        if self.route.page != Page::Favorites || !self.records.current_file(&id, stamp, &path) {
            self.error = Some("文件已变化，请重新选择。");
            return;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            return;
        };
        self.save_copy(name.into(), move |app, dest| {
            if app.route.page == Page::Favorites && app.records.current_file(&id, stamp, &path) {
                app.request_library(Op::SaveFile(id, stamp, dest))
            } else {
                app.error = Some("文件已变化，请重新选择。");
            }
        })
    }
    pub fn file_target(&self, i: usize) -> Option<std::path::PathBuf> {
        if self.route.page != Page::Favorites || self.records.file_missing(i) {
            return None;
        }
        self.records
            .view
            .rows
            .get(i)?
            .file
            .as_ref()
            .map(|f| f.path.clone())
    }
    pub fn clip_excerpt(&self, i: usize) -> Option<(Arc<str>, bool)> {
        if self.route.page != Page::Clipboard
            || self.images()
            || self.switching
            || self.panel.is_some()
            || self.records.batch
        {
            return None;
        }
        let row = self.records.view.rows.get(i)?;
        if self.records.expanded.as_ref() != Some(&row.id) {
            return None;
        }
        Some((row.body.clone(), row.kind == Kind::Code))
    }
    pub fn copy_target(&self, i: usize) -> Option<Arc<str>> {
        if !self.is_records() || self.editing_fav() || self.records.file_missing(i) {
            return None;
        }
        self.records.view.rows.get(i).map(|v| v.body.clone())
    }
    pub fn cancel_removals(&mut self) {
        let r = &mut self.records;
        r.pending_delete.clear();
        r.delete_at = None;
        r.delete_owner.clear();
        if self.route.page == Page::Clipboard {
            r.refresh();
        }
    }
    pub(super) fn defer_clips(&mut self, ids: Vec<Arc<str>>) {
        if self.route.page != Page::Clipboard || self.switching || ids.is_empty() {
            return;
        }
        let state = &mut self.records;
        if ids.iter().any(|id| !state.view.versions.contains_key(id)) {
            self.error = Some("记录已变化或已固定，请重新选择。");
            return;
        }
        for id in ids {
            state
                .pending_delete
                .insert(id.clone(), state.view.versions[&id]);
        }
        state.delete_owner = self.book.current.clone();
        state.delete_at = Some(Instant::now() + std::time::Duration::from_secs(5));
        state.batch = false;
        state.selected.clear();
        state.index_selection();
        state.refresh();
        self.intent = Some(Intent::RemovalTimer)
    }
    pub fn commit_removals(
        &mut self,
        now: Instant,
        privacy: Arc<std::sync::atomic::AtomicU64>,
    ) -> Option<u32> {
        let at = self.records.delete_at?;
        if self.switching || self.book.current != self.records.delete_owner || !self.loaded {
            self.cancel_removals();
            return None;
        }
        if now < at {
            return Some((at - now).as_millis().max(1) as u32);
        }
        if self.route.page == Page::Clipboard
            && (self.records.saving || self.controls.down == Some(Action::Record(Button::Undo)))
        {
            return Some(150);
        }
        let ids = std::mem::take(&mut self.records.pending_delete);
        self.records.delete_at = None;
        if ids.is_empty() {
            return None;
        }
        let epoch = privacy.load(std::sync::atomic::Ordering::Acquire);
        let op = Op::RemoveExact(ids, privacy, epoch);
        if self.route.page == Page::Clipboard {
            self.request_library(op);
            if !self.records.saving {
                self.records.refresh()
            }
        } else if !self.worker.send(Command::Library(Request {
            page: Page::Clipboard,
            op,
            token: 0,
        })) {
            self.error = Some("删除未完成，记录已保留。")
        }
        None
    }
    pub fn record_action(&mut self, a: Button) {
        let fav = self.route.page == Page::Favorites;
        if !self.is_records() || (self.records.saving && a != Button::Undo) {
            return;
        }
        self.records.feedback = None;
        if self.loaded {
            self.error = None
        }
        let state = &mut self.records;
        if !matches!(a, Button::Reveal(_) | Button::PrivateCopy(_)) {
            state.conceal();
        }
        match a {
            Button::Shelf(section) => {
                state.before_search = None;
                state.section = section;
                state.category = None;
                state.scroll = 0.;
                state.end_batch();
                state.refresh()
            }
            Button::PickCategory if fav => self.category_picker(),
            Button::All if state.batch => {
                if state.selected.len() == state.visible.len() {
                    state.selected.clear()
                } else {
                    // The already selected prefix is the user's merge order.
                    let chosen = state
                        .selected
                        .iter()
                        .cloned()
                        .collect::<std::collections::HashSet<_>>();
                    state.selected.extend(
                        state
                            .visible
                            .iter()
                            .map(|&i| state.view.rows[i].id.clone())
                            .filter(|id| !chosen.contains(id)),
                    )
                }
                state.index_selection();
            }
            Button::BatchFiles if fav && !self.switching => {
                if let Some(chosen) = state.selection_files() {
                    self.request_library(Op::CopyFiles(chosen, clip::Write::begin()));
                }
            }
            Button::Merge(space) if state.batch => {
                if let Some(value) = state.merge_text(space) {
                    self.intent = Some(Intent::CopyBatch(value));
                } else {
                    self.error = Some("请选择文字，合并内容须小于 4 MB。")
                }
            }
            Button::Detail(i) => {
                if let Some(row) = state.view.rows.get(i) {
                    let body = row.body.to_string();
                    let key = ClipTarget::read(&state.view, i, false);
                    self.full_record(body, key)
                }
            }
            Button::Open(i) => {
                if let Some(row) = state.view.rows.get(i) {
                    match row.kind {
                        Kind::Link | Kind::Path => {
                            self.intent =
                                Some(Intent::Open(row.body.to_string(), row.kind == Kind::Path))
                        }
                        _ => {}
                    }
                }
            }
            Button::Expand(i) if !fav && !state.batch => {
                if let Some(row) = state.view.rows.get(i) {
                    state.expanded =
                        (state.expanded.as_ref() != Some(&row.id)).then(|| row.id.clone());
                    state.expanding = state.expanded.is_some();
                    if state.expanding {
                        let folded = state.query.trim().to_lowercase();
                        state.expanded_match = if folded.is_empty() {
                            0
                        } else {
                            let terms = folded.split_whitespace().collect::<Vec<_>>();
                            crate::model::content_match(&terms, &[], &row.body).unwrap_or(0)
                        };
                        let body = row.body.as_bytes();
                        let lines = 1 + body
                            .iter()
                            .enumerate()
                            .filter(|(n, b)| {
                                **b == b'\n' || **b == b'\r' && body.get(*n + 1) != Some(&b'\n')
                            })
                            .count();
                        state.expanded_stats = (lines, row.body.encode_utf16().count());
                    }
                }
            }
            Button::Batch => {
                state.expanded = None;
                if state.batch {
                    state.end_batch()
                } else if !state.visible.is_empty() {
                    state.batch = true;
                }
                state.refresh()
            }
            Button::AddCategory if fav => self.new_category(),
            Button::CategoryEdit(i) if fav => {
                if let Some(cat) = state.view.categories.get(i).cloned() {
                    self.category_editor(Some(cat))
                }
            }
            Button::CategoryRemove(i) if fav => {
                if let Some(cat) = state.view.categories.get(i).cloned() {
                    self.remove_category(cat)
                }
            }
            Button::PrivatePin(i) if fav && !state.batch => {
                if let Some((id, _, stamp)) = state.view.hidden.get(i) {
                    let pin = !state.view.private_info.get(id).is_some_and(|v| v.pinned);
                    let op = Op::PinPrivate(id.clone(), *stamp, pin);
                    self.request_library(op);
                }
            }
            Button::PrivateCopy(i) if !state.batch => {
                if let Some((id, _, stamp)) = state.view.hidden.get(i) {
                    let op = Op::CopyPrivate(id.clone(), *stamp, clip::sequence());
                    self.request_library(op);
                }
            }
            Button::SecretMenu(i) => self.hidden_options(i),
            Button::Reveal(i) if !state.batch => {
                if let Some((id, _, time)) = state.view.hidden.get(i) {
                    let op = Op::Reveal(id.clone(), *time);
                    self.request_library(op)
                }
            }
            Button::Type(n) => {
                state.before_search = None;
                state.filter = n;
                if !fav {
                    state.category = None;
                }
                state.end_batch();
                state.scroll = 0.;
                state.refresh();
            }
            Button::Select(i) if state.batch && state.visible.contains(&i) => {
                if let Some(row) = state.view.rows.get(i) {
                    if let Some(n) = state.selected.iter().position(|v| v == &row.id) {
                        state.selected.remove(n);
                    } else {
                        state.selected.push(row.id.clone())
                    }
                    state.index_selection();
                }
            }
            Button::ClipSettings if !fav => {
                state.show_settings = !state.show_settings;
            }
            Button::Sensitive if !fav => {
                if state.view.sensitive {
                    self.request_library(Op::Sensitive(false))
                } else {
                    let peer = self.book.current.clone();
                    let mut panel =
                        Panel::confirm("记录敏感内容？", "开启记录", move |a| {
                            if a.route.page == Page::Clipboard && peer == a.book.current {
                                a.request_library(Op::Sensitive(true))
                            }
                        });
                    panel.description =
                        Some("只加密保存在这台电脑上，不会同步到手机。查看时需要主动显示。".into());
                    self.panel = Some(panel);
                }
            }
            Button::Recording if !fav => {
                let on = !state.view.recording;
                self.request_library(Op::Record(on))
            }
            Button::New
            | Button::Script
            | Button::Plain
            | Button::File
            | Button::Field(_)
            | Button::Language
            | Button::FormCategory
            | Button::MarkPinned
            | Button::MarkPrivate
            | Button::PrivateEdit(_)
            | Button::PrivateDelete(_)
            | Button::Edit(_)
            | Button::Save
                if fav =>
            {
                self.favorite_action(a)
            }
            Button::Clear => {
                state.update_query(String::new());
            }
            Button::Pin(i) => {
                if let Some(row) = state.view.rows.get(i) {
                    let op = Op::Pin(row.id.clone(), !row.pinned);
                    self.request_library(op);
                }
            }
            Button::Collect(i) if !fav => {
                if let Some(row) = state.view.rows.get(i) {
                    let id = row.id.clone();
                    self.request_library(Op::Collect(id));
                    if self.records.saving {
                        self.records.feedback = Some("已收入收藏夹");
                    }
                }
            }
            Button::Category(i) => {
                state.before_search = None;
                state.category = state.view.categories.get(i).map(|v| v.id.clone());
                state.section = 0;
                state.end_batch();
                state.scroll = 0.;
                state.refresh()
            }
            Button::Send(i, connection) if fav => {
                if self.switching
                    || self.peer.as_ref().and_then(|v| v.connection()) != Some(connection)
                {
                    self.error = Some("手机连接已变化，请重新选择。")
                } else if let Some(row) = state.view.rows.get(i) {
                    if let Some(file) = &row.file {
                        let result = self
                            .transfers
                            .as_ref()
                            .ok_or("手机暂不可用。")
                            .and_then(|hub| hub.enqueue(vec![file.path.clone()]));
                        match result {
                            Ok(()) => {
                                let op = Op::Used(row.id.clone(), row.time);
                                self.request_library(op);
                                self.records.feedback = Some("已加入发送队列")
                            }
                            Err(e) => self.error = Some(e),
                        }
                    }
                }
            }
            Button::Context(i) => self.record_context(i),
            Button::More(i) => {
                self.record_menu(Some(i));
                self.controls.focus = None;
            }
            Button::Relink(i)
                if fav && !self.switching && !state.batch && state.file_missing(i) =>
            {
                let Some(row) = state.view.rows.get(i) else {
                    return;
                };
                let Some(file) = row.file.as_ref().filter(|f| !f.managed) else {
                    return;
                };
                let (id, expected, original) = (row.id.clone(), row.time, file.path.clone());
                let title = format!(
                    "重新定位「{}」",
                    original.file_name().unwrap_or_default().to_string_lossy()
                );
                let scope = self.book.current.clone();
                self.intent = Some(Intent::Pick {
                    multi: false,
                    title: Some(title),
                    then: Box::new(move |a, mut files| {
                        if files.len() != 1
                            || a.switching
                            || a.book.current != scope
                            || a.route.page != Page::Favorites
                        {
                            return;
                        }
                        if !a.records.current_file(&id, expected, &original) {
                            a.error = Some("收藏已变化，请重新选择。");
                            return;
                        }
                        a.request_library(Op::Manage(library::Manage::Relink {
                            id,
                            expected,
                            original,
                            replacement: files.remove(0),
                        }));
                    }),
                })
            }
            Button::Preview(i) if fav => {
                if let Some(row) = state.view.rows.get(i) {
                    let Some(file) = row.file.as_ref() else {
                        return;
                    };
                    let path = file.path.clone();
                    let name = path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    if documents::previewable(&name) || documents::video(&name) {
                        let target =
                            inspector::Origin::Favorite(row.id.clone(), row.time, file.managed);
                        let size = if file.managed { file.size } else { 0 };
                        self.inspect(target, path, name, size, None)
                    } else if file.managed && !documents::viewable(&name) {
                        let key = row.id.clone();
                        let stamp = row.time;
                        self.save_favorite_copy(key, stamp, path);
                    } else {
                        self.intent = Some(Intent::File(path, !documents::viewable(&name)));
                    }
                }
            }
            Button::Locate(i) => {
                if let Some(file) = state
                    .view
                    .rows
                    .get(i)
                    .and_then(|v| v.file.as_ref())
                    .filter(|f| !f.managed)
                {
                    self.intent = Some(Intent::File(file.path.clone(), true));
                }
            }
            Button::Undo if !fav => self.cancel_removals(),
            Button::BatchDelete if !fav && state.batch => self.confirm_clip_batch(),
            Button::BatchDelete if fav && state.batch => self.confirm_favorite_batch(),
            Button::Delete(i) => {
                if let Some(row) = state.view.rows.get(i) {
                    let id = row.id.clone();
                    if fav {
                        let caption = match row.file.as_ref() {
                            Some(file) if file.managed => {
                                format!("删除「{}」和收藏夹中的文件副本？原文件保留。", row.title)
                            }
                            Some(_) => format!("仅移除「{}」的收藏记录，原文件保留。", row.title),
                            None => format!("删除「{}」？", row.title),
                        };
                        let stamp = row.time;
                        let reference = row.file.as_ref().is_some_and(|file| !file.managed);
                        let mut panel = Panel::confirm(
                            if reference {
                                "移除文件收藏？"
                            } else {
                                "删除收藏"
                            },
                            if reference {
                                "仅移除记录"
                            } else {
                                "删除"
                            },
                            move |app| {
                                if app.route.page == Page::Favorites {
                                    app.request_library(Op::Manage(library::Manage::Remove(vec![
                                        (id, stamp),
                                    ])))
                                }
                            },
                        );
                        panel.description = Some(caption);
                        self.panel = Some(panel);
                    } else {
                        self.defer_clips(vec![id]);
                    }
                }
            }
            Button::Cancel => {
                if state.batch {
                    state.end_batch();
                    state.refresh();
                }
                if fav && state.edit.as_ref().is_some_and(Edit::changed) {
                    self.panel = Some(Panel::confirm(
                        "放弃未保存的收藏更改？",
                        "放弃更改",
                        |app| {
                            app.records.edit = None;
                        },
                    ));
                } else {
                    state.edit = None;
                }
            }
            _ => {}
        }
        self.controls.areas.clear();
        self.controls.hot = None;
        self.controls.down = None;
    }
}
