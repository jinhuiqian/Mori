//! Unsent input belongs to one device and one calendar day. Do not serialize
//! it, clone attachment data, or include it in the synchronized task index.
use super::*;

#[derive(Default)]
pub(in super::super) struct Input {
    text: String,
    parser: Parser,
    labels: Vec<String>,
    person: String,
    files: Vec<photos::Staged>,
    cursor: Option<(u32, u32)>,
}

impl Input {
    pub(in super::super) fn empty(&self) -> bool {
        self.text.is_empty()
            && self.labels.is_empty()
            && self.person.is_empty()
            && self.files.is_empty()
    }
}

#[derive(Default)]
pub(in super::super) struct CalendarDrafts {
    saved: std::collections::BTreeMap<Day, Input>,
    pub(in super::super) cursor: Option<(u32, u32)>,
}

impl CalendarDrafts {
    pub(in super::super) fn empty(&self) -> bool {
        self.saved.is_empty()
    }

    pub(in super::super) fn has(&self, date: Day) -> bool {
        self.saved.contains_key(&date)
    }

    // Keep the old per-workspace memory budget even when a user leaves
    // attachment-only drafts on several dates. Count thumbnails as well.
    pub(in super::super) fn retained_bytes(&self) -> usize {
        self.saved
            .values()
            .flat_map(|draft| &draft.files)
            .map(|file| file.bytes.len() + file.thumb.as_ref().map_or(0, |thumb| thumb.2.len()))
            .sum()
    }
}

impl App {
    pub(in super::super) fn take_composer(&mut self) -> Input {
        use std::mem::take;
        self.draft_files.reset();
        Input {
            text: take(&mut self.input),
            parser: take(&mut self.parser),
            labels: take(&mut self.draft_labels),
            person: take(&mut self.draft_person),
            files: take(&mut self.staged),
            cursor: self.calendar_drafts.cursor.take(),
        }
    }

    pub(in super::super) fn restore_composer(&mut self, draft: Input) {
        self.input = draft.text;
        self.parser = draft.parser;
        self.draft_labels = draft.labels;
        self.draft_person = draft.person;
        self.staged = draft.files;
        self.calendar_drafts.cursor = draft.cursor;
    }

    pub(in super::super) fn switch_composer(&mut self, from: Day, to: Day) {
        if from == to {
            return;
        }
        let leaving = self.take_composer();
        if !leaving.empty() {
            self.calendar_drafts.saved.insert(from, leaving);
        }
        if let Some(saved) = self.calendar_drafts.saved.remove(&to) {
            self.restore_composer(saved);
        }
        // A stale remove button must never target a file on the new date.
        self.controls.down = None;
        self.controls.hot = None;
        self.controls.areas.clear();
    }

    pub(in super::super) fn task_draft_block(&self, to: Day) -> Option<&'static str> {
        if to == self.selected {
            return None;
        }
        if self.photos.preparing {
            Some("正在添加附件，请稍后切换日期。")
        } else if self.submitted.is_some() || self.editing.is_some() && self.busy {
            Some("正在保存待办，请稍后切换日期。")
        } else {
            None
        }
    }
}
