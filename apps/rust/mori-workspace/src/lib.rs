//! Shared workspace decisions. The owners keep device identifiers, paths,
//! file access, and UI state. The core only borrows local metadata.
#![deny(unsafe_op_in_unsafe_fn)]

pub mod deletion;
pub mod document;
pub mod draft;
pub mod file_name;
pub mod files;
pub mod history;
pub mod markup;
pub mod motion;
pub mod routines;
pub mod task_order;
pub mod transfers;
pub mod update;
pub mod wire;

#[cfg(test)]
mod tests;

// Keep the first ten entries aligned with Android's notification destinations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Page {
    Todo,
    Clipboard,
    Library,
    Setup,
    Updates,
    Diagnostics,
    Messages,
    Settings,
    Files,
    Storage,
    Favorites,
    Disk,
    Devices,
}
use Page::*;
const PAGES: [Page; 13] = [
    Todo,
    Clipboard,
    Library,
    Setup,
    Updates,
    Diagnostics,
    Messages,
    Settings,
    Files,
    Storage,
    Favorites,
    Disk,
    Devices,
];
const NONE: u32 = 15;
const REJECTED: u32 = u32::MAX;

impl Page {
    fn from_id(id: u32) -> Option<Self> {
        PAGES.get(id as usize).copied()
    }

    fn device(self) -> bool {
        matches!(self, Files | Library)
    }
    fn maintenance(self, windows: bool) -> bool {
        matches!(self, Setup | Storage | Diagnostics | Updates) || (self == Library && !windows)
    }
    fn content(self, windows: bool) -> bool {
        matches!(self, Files | Disk | Messages | Clipboard | Favorites | Todo)
            || self == Library && windows
    }
}

const WINDOWS: u32 = 1 << 16;
const CAN_PAIR: u32 = 1 << 17;
const HAS_DEVICES: u32 = 1 << 18;
const LOCKED: u32 = 1 << 19;
const HAS_HISTORY: u32 = 1 << 20;
const OFFLINE: u32 = 1 << 21;

#[derive(Clone, Copy)]
pub struct Access(pub u32);

impl Access {
    fn windows(self) -> bool {
        self.0 & WINDOWS != 0
    }
    fn permits(self, page: Page) -> bool {
        match page {
            Settings | Files => true,
            Devices => false, // a navigation group, never a destination page
            Messages if self.windows() => false,
            Disk if !self.windows() => false,
            _ => self.0 & (1 << page as u8) != 0,
        }
    }
    fn home(self) -> Page {
        if self.permits(Todo) {
            Todo
        } else {
            Files
        }
    }
    fn invite(self) -> bool {
        self.0 & (CAN_PAIR | HAS_DEVICES | LOCKED | HAS_HISTORY | OFFLINE) == CAN_PAIR
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Location {
    pub page: Page,
    pub content: Page,
    pub before_messages: Option<Page>,
    pub device: Page,
}
impl Default for Location {
    fn default() -> Self {
        Self {
            page: Files,
            content: Files,
            before_messages: None,
            device: Files,
        }
    }
}

impl Location {
    pub fn back(self, access: Access) -> Page {
        match self.page {
            p if p.maintenance(access.windows()) => Settings,
            Settings => self.content,
            Messages => self.before_messages.unwrap_or_else(|| access.home()),
            _ => access.home(),
        }
    }

    fn enter(mut self, page: Page, access: Access, notification: bool) -> Self {
        if notification && page == Messages && self.content != Messages {
            self.before_messages = Some(self.content);
        }
        self.page = page;
        if page.content(access.windows()) || notification && page == Library {
            self.content = page;
        }
        if access.windows() && page.device() {
            self.device = page;
        }
        self
    }

    pub fn select(self, target: Page, access: Access) -> Option<Self> {
        let page = if target == Devices {
            if !access.windows() || self.page.device() {
                return None;
            }
            if self.device == Library && access.permits(Library) {
                Library
            } else {
                Files
            }
        } else {
            target
        };
        access
            .permits(page)
            .then(|| self.enter(page, access, false))
    }

    // These destinations have already passed the platform's intent and
    // device-generation checks. Never resurrect the retired Windows inbox.
    pub fn notify(self, target: Page, access: Access) -> Option<Self> {
        // Internal navigation may also target desktop modules. The external
        // wire decoder keeps its own narrower permission list.
        if target == Devices
            || (matches!(target, Messages | Disk | Favorites) && !access.permits(target))
        {
            return None;
        }
        Some(self.enter(target, access, true))
    }

    pub fn desktop(self, access: Access) -> Desktop {
        let maintenance = self.page.maintenance(true);
        let settings = self.page == Settings || maintenance;
        let selected = if settings {
            Settings
        } else if self.page.device() {
            Devices
        } else {
            self.page
        };
        let mut result = Desktop {
            order: [None; 6],
            selected,
            settings,
            maintenance,
            library: access.permits(Library),
            welcome: self.page.device() && access.invite(),
        };
        let mut slots = result.order.iter_mut();
        for page in [Todo, Clipboard, Favorites, Devices, Disk, Settings] {
            if page == Devices || access.permits(page) {
                if let Some(slot) = slots.next() {
                    *slot = Some(page);
                }
            }
        }
        result
    }

    fn unpack(bits: u32) -> Option<Self> {
        if bits >> 16 != 0 {
            return None;
        }
        let prev = bits >> 8 & 15;
        let state = Self {
            page: Page::from_id(bits & 15)?,
            content: Page::from_id(bits >> 4 & 15)?,
            before_messages: if prev == NONE {
                None
            } else {
                Some(Page::from_id(prev)?)
            },
            device: Page::from_id(bits >> 12)?,
        };
        (state.page != Devices
            && state.content.content(true)
            && state.device.device()
            && state.before_messages.map_or(true, |p| p.content(true)))
        .then_some(state)
    }
    fn pack(self) -> u32 {
        self.page as u32
            | ((self.content as u32) << 4)
            | (self.before_messages.map_or(NONE, |p| p as u32) << 8)
            | ((self.device as u32) << 12)
    }
}

pub struct Desktop {
    pub order: [Option<Page>; 6],
    pub selected: Page,
    pub settings: bool,
    pub maintenance: bool,
    pub library: bool,
    pub welcome: bool,
}

impl Desktop {
    fn pack(self) -> u32 {
        // Six 4-bit destinations, selected group, then four display flags.
        let mut bits = (self.selected as u32) << 24;
        for (index, page) in self.order.into_iter().enumerate() {
            bits |= page.map_or(NONE, |p| p as u32) << (index * 4);
        }
        bits | ((self.settings as u32) << 28)
            | ((self.maintenance as u32) << 29)
            | ((self.library as u32) << 30)
            | ((self.welcome as u32) << 31)
    }
}

/// Scalar wire format shared by the two hosts. Returning REJECTED makes
/// unsupported actions a no-op without modifying any retained navigation.
pub fn dispatch(op: u32, flags: u32, location: u32, target: u32) -> u32 {
    let access = Access(flags);
    let Some(current) = Location::unpack(location) else {
        return REJECTED;
    };
    match op {
        0 => current.select(access.home(), access),
        1 => Page::from_id(target).and_then(|p| current.select(p, access)),
        2 => Page::from_id(target).and_then(|p| current.notify(p, access)),
        3 => current.select(current.back(access), access),
        4 if access.windows() => return current.desktop(access).pack(),
        _ => None,
    }
    .map_or(REJECTED, Location::pack)
}
