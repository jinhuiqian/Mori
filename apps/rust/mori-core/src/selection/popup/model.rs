//! Immutable snapshots carry UI text only. An old revision cannot change
//! the current window or invoke a current permission-bearing action.
pub const FIRST: u32 = 1;
pub const ANCHORED: u32 = 2;
pub const MOTION: u32 = 4;
pub const BUSY: u32 = 8;
pub const CAN_COPY: u32 = 16;
pub const COPIED: u32 = 64;
pub const ERROR_NOTE: u32 = 128;
pub const MENU: u32 = 256;
pub const DISABLED: u32 = 512;
pub const REVEAL_RESULT: u32 = 1024;
pub const HAS_PAIRS: u32 = 2048;
pub const PINNED: u32 = 8192;
pub const GOOD_NOTE: u32 = 16384;
pub const GUIDANCE: u32 = 32768;
// Optional per-target exclusions. Older snapshot producers use zero and
// keep the four original language choices.
pub fn unavailable_target(target: i32) -> u32 {
    if (0..4).contains(&target) {
        1u32 << (16 + target)
    } else {
        0
    }
}

pub mod mode {
    pub const TRANSLATE: i32 = 0;
    pub const ISSUE: i32 = 1;
}
pub mod field {
    pub const SOURCE: i32 = 1;
    pub const RESULT: i32 = 2;
    pub const TITLE: i32 = 3;
    pub const STATUS: i32 = 4;
    pub const ERROR: i32 = 5;
    pub const NOTE: i32 = 6;
    pub const PHONETIC: i32 = 8;
    pub const POS: i32 = 9;
    pub const DEFINITION: i32 = 10;
    pub const LEFT: i32 = 11;
    pub const RIGHT: i32 = 12;
    pub const OPTION: i32 = 13;
    pub const MODEL: i32 = 14;
    pub const HINT: i32 = 15;
}
pub mod action {
    pub const HIDE: i32 = 1;
    pub const COPY: i32 = 3;
    pub const ORIGINAL: i32 = 4;
    pub const RETRY: i32 = 5;
    pub const INSTALL: i32 = 6;
    pub const LICENSE: i32 = 7;
    pub const SERVICE: i32 = 8;
    pub const PIN: i32 = 10;
    pub const SOURCE: i32 = 11;
    pub const COPY_PAIR: i32 = 12;
    pub const LANGUAGE: i32 = 20;
    pub const PROVIDER: i32 = 30;
    pub const MODEL: i32 = 34;
    pub const FALLBACK: i32 = 40;
}

#[derive(Default)]
pub struct Field {
    pub tag: i32,
    pub id: i32,
    pub text: Vec<u16>,
}

impl Drop for Field {
    fn drop(&mut self) {
        self.text.fill(0);
    }
}

#[derive(Default)]
pub struct Snapshot {
    pub ticket: u32,
    pub flags: u32,
    pub mode: i32,
    pub target: i32,
    items: Vec<Field>,
    total: usize,
}
impl Snapshot {
    pub fn new(ticket: u32, flags: u32, mode: i32, target: i32) -> Self {
        Self {
            ticket,
            flags,
            mode,
            target,
            ..Self::default()
        }
    }
    pub fn has(&self, flag: u32) -> bool {
        self.flags & flag != 0
    }
    pub fn put(&mut self, tag: i32, id: i32, text: &[u16]) -> bool {
        if self.items.len() >= 8192
            || self.total + text.len() > 2_000_000
            || !matches!(tag,field::SOURCE..=field::NOTE | field::PHONETIC..=field::HINT)
        {
            return false;
        }
        self.items.push(Field {
            tag,
            id,
            text: text.to_vec(),
        });
        self.total += text.len();
        true
    }
    pub fn value(&self, tag: i32, id: i32) -> &[u16] {
        self.items
            .iter()
            .find(|s| s.tag == tag && s.id == id)
            .map_or(&[], |v| v.text.as_slice())
    }
    pub fn get(&self, tag: i32) -> &[u16] {
        self.value(tag, 0)
    }
    pub fn rows(&self, tag: i32) -> impl Iterator<Item = &Field> {
        self.items.iter().filter(move |f| f.tag == tag)
    }
    pub fn pairs(&self) -> impl Iterator<Item = &Field> {
        self.items
            .iter()
            .filter(|f| matches!(f.tag, field::LEFT | field::RIGHT))
    }
    pub fn translation(&self) -> bool {
        self.mode == mode::TRANSLATE
    }
    pub fn issue(&self) -> bool {
        self.mode == mode::ISSUE
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn hit(&self, x: f32, y: f32) -> bool {
        self.x <= x && x < self.x + self.w && self.y <= y && y < self.y + self.h
    }
    pub fn inset(&self, d: f32) -> Self {
        Self {
            x: self.x + d,
            y: self.y + d,
            w: self.w - 2.0 * d,
            h: self.h - 2.0 * d,
        }
    }
    pub fn mid_x(&self) -> f32 {
        self.x + self.w / 2.0
    }
    pub fn mid_y(&self) -> f32 {
        self.y + self.h / 2.0
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Area {
    Source,
    Output,
}

#[derive(Default)]
pub struct View {
    pub expanded: bool,
    pub reading_source: bool,
    pub source_scroll: f32,
    pub result_scroll: f32,
    pub selection: Option<(usize, usize)>,
    pub hover: i32,
    pub keyboard: i32,
    pub pressed: i32,
}

impl View {
    pub fn selected(&self) -> Option<(usize, usize)> {
        self.selection.and_then(|(a, b)| {
            if a == b {
                None
            } else {
                Some((a.min(b), a.max(b)))
            }
        })
    }
    pub fn scroll(&self, area: Area) -> f32 {
        match area {
            Area::Source => self.source_scroll,
            Area::Output => self.result_scroll,
        }
    }
    pub fn set_scroll(&mut self, area: Area, offset: f32, limit: f32) {
        let value = offset.max(0.0).min(limit.max(0.0));
        match area {
            Area::Source => self.source_scroll = value,
            Area::Output => self.result_scroll = value,
        }
    }
}
