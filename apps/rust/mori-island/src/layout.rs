//! Allocation of tray space, transfer progress and Explorer probing cadence.
//! The animation interpolates boundaries of the complete row, keeping every
//! pixel hit-testable throughout the transition, even at fractional DPI.

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[no_mangle]
pub extern "C" fn mori_island_task_band(
    bar: &Rect,
    band: &Rect,
    xaml: bool,
    output: &mut i32,
) -> bool {
    if band.left < bar.left
        || band.right > bar.right
        || band.left >= band.right
        || band.top >= band.bottom
        || band.top >= bar.bottom
        || band.bottom <= bar.top
    {
        return false;
    }
    // In XAML mode Explorer can report only the leading part of the centered row.
    *output = if xaml {
        band.right
            .max(bar.right.saturating_sub(band.left.saturating_sub(bar.left)))
    } else {
        band.right
    };
    true
}

#[no_mangle]
pub extern "C" fn mori_island_placement_next(
    stable: &mut u32,
    changed: bool,
    retry: bool,
    valid: bool,
    idle: u64,
) -> u32 {
    *stable = if changed || retry || !valid {
        0
    } else {
        stable.saturating_add(1).min(4)
    };
    if *stable == 4 && idle >= 5000 {
        1600
    } else {
        420
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug)]
pub struct Segments {
    pub(crate) todo: i32,
    pub(crate) shelf: i32,
    pub(crate) transfer: i32,
    pub(crate) todo_label: bool,
    pub(crate) transfer_label: bool,
    pub(crate) media: i32,
}

pub(crate) fn px(dip: i32, dpi: i32) -> i32 {
    ((i64::from(dip) * i64::from(dpi) + 48) / 96).clamp(0, i32::MAX as i64) as i32
}

#[no_mangle]
pub extern "C" fn mori_island_fit(
    out: &mut Segments,
    space: i32,
    dpi: i32,
    todo: bool,
    shelf: bool,
    transfer: bool,
    audio: bool,
) {
    *out = fit(space, dpi, todo, shelf, transfer, audio);
}

fn fit(space: i32, dpi: i32, todo: bool, shelf: bool, transfer: bool, audio: bool) -> Segments {
    let mut parts = Segments::default();
    let mut free = space.max(0);
    let mut reserve = |enabled: bool, dip: i32| {
        let width = px(dip, dpi);
        if enabled && free >= width {
            free -= width;
            width
        } else {
            0
        }
    };
    parts.transfer = reserve(transfer, 36);
    parts.todo = reserve(todo, 42);
    parts.shelf = reserve(shelf, 36);
    reserve(audio, 74);
    let full_transfer = px(102, dpi);
    if parts.transfer > 0 && free >= full_transfer - parts.transfer {
        free -= full_transfer - parts.transfer;
        parts.transfer = full_transfer;
        parts.transfer_label = true;
    }
    let full_todo = px(80, dpi);
    if parts.todo > 0 && free >= full_todo - parts.todo {
        parts.todo = full_todo;
        parts.todo_label = true;
    }
    parts
}

#[no_mangle]
pub extern "C" fn mori_island_segments(
    out: &mut Segments,
    space: i32,
    dpi: i32,
    todos: bool,
    shelf: bool,
    audio: bool,
    expanded_audio: i32,
    progress: f32,
) {
    *out = segments(space, dpi, todos, shelf, audio, expanded_audio, progress);
}

fn segments(
    space: i32,
    dpi: i32,
    todos: bool,
    shelf: bool,
    audio: bool,
    expanded_audio: i32,
    progress: f32,
) -> Segments {
    let capacity = space.max(0);
    let layout = |transferring| {
        let mut row = fit(capacity, dpi, todos, shelf, transferring, audio);
        let free = capacity - row.todo - row.shelf - row.transfer;
        if audio && free >= px(74, dpi) {
            row.media = px(expanded_audio, dpi).min(free)
        }
        row
    };
    if progress <= 0. {
        return layout(false);
    }
    if progress >= 1. {
        return layout(true);
    }
    let before = layout(false);
    let after = layout(true);
    let mix = |a: i32, b: i32| (a as f32 + (b - a) as f32 * progress).round() as i32;
    let todo = mix(before.todo, after.todo);
    let from = before.todo + before.shelf;
    let to = after.todo + after.shelf;
    let shelf = mix(from, to) - todo;
    let edge = mix(from, to + after.transfer);
    let transfer = edge - todo - shelf;
    let media = mix(from + before.media, to + after.transfer + after.media) - edge;
    Segments {
        todo,
        shelf,
        transfer,
        media,
        todo_label: todo >= px(72, dpi),
        transfer_label: transfer >= px(92, dpi),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(u32)]
pub enum Phase {
    #[default]
    None,
    Preparing,
    Queued,
    Sending,
    Receiving,
    Saving,
    Confirm,
    Received,
    Sent,
    Attention,
    Paused,
}
impl Phase {
    pub fn readable(self) -> bool {
        matches!(
            self,
            Self::Sent | Self::Received | Self::Attention | Self::Paused
        )
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Transfer {
    pub(crate) phase: Phase,
    pub(crate) incoming: bool,
    pub(crate) percent: i32,
    pub(crate) ticket: i64,
    pub(crate) index: i32,
    pub(crate) count: i32,
}

/// # Safety
/// Name points into the caller's live string_view for this synchronous call.
#[no_mangle]
pub unsafe extern "C" fn mori_island_transfer(
    out: &mut Transfer,
    name: *const u8,
    len: usize,
    incoming: bool,
    percent: i32,
    index: i64,
    count: i64,
) {
    if len == 0 || len > 12 || name.is_null() {
        *out = Transfer::default();
        return;
    }
    let name = unsafe { std::slice::from_raw_parts(name, len) };
    *out = transfer(name, incoming, percent, index, count);
}

fn transfer(name: &[u8], incoming: bool, percent: i32, index: i64, count: i64) -> Transfer {
    let phase = match name {
        b"preparing" => Phase::Preparing,
        b"queued" => Phase::Queued,
        b"sending" => Phase::Sending,
        b"receiving" => Phase::Receiving,
        b"saving" => Phase::Saving,
        b"confirm" => Phase::Confirm,
        b"received" => Phase::Received,
        b"sent" => Phase::Sent,
        b"attention" => Phase::Attention,
        b"interrupted" => Phase::Paused,
        _ => return Transfer::default(),
    };
    let mut t = Transfer {
        phase,
        incoming,
        percent: percent.clamp(0, 100),
        ..Default::default()
    };
    if !incoming
        && (2..=50).contains(&count)
        && (1..=count).contains(&index)
        && matches!(
            phase,
            Phase::Sending | Phase::Preparing | Phase::Confirm | Phase::Queued
        )
    {
        t.index = index as i32;
        t.count = count as i32;
    }
    t
}

#[repr(C)]
#[derive(Debug, Default)]
pub struct Activity {
    state: Transfer,
    amount: f32,
    moving: bool,
    showing: bool,
    from: f32,
    started_ns: i64,
}

impl Transfer {
    pub fn display(
        phase: Phase,
        incoming: bool,
        percent: i32,
        ticket: i64,
        index: i32,
        count: i32,
    ) -> Self {
        if ticket <= 0 || phase == Phase::None {
            return Self::default();
        }
        Self {
            phase,
            incoming,
            percent: percent.clamp(0, 100),
            ticket,
            index,
            count,
        }
    }
    pub fn ticket(self) -> i64 {
        self.ticket
    }
    pub fn incoming(self) -> bool {
        self.incoming
    }
    pub fn phase(self) -> Phase {
        self.phase
    }
    pub fn percent(self) -> i32 {
        self.percent
    }
    pub fn batch(self) -> (i32, i32) {
        (self.index, self.count)
    }
}
impl Activity {
    pub fn current(&self) -> Transfer {
        self.state
    }
    pub fn amount(&self) -> f32 {
        self.amount
    }
    pub fn interactive(&self) -> bool {
        self.showing && self.amount >= 0.93
    }
    pub fn moving(&self) -> bool {
        self.moving
    }
    pub fn tick(&mut self, t: Transfer, motion: bool, ms: u64) {
        mori_island_activity_set(self, &t, motion, (ms as i64).saturating_mul(1_000_000))
    }
    fn finish(&mut self) {
        self.amount = if self.showing { 1. } else { 0. };
        if !self.showing {
            self.state = Transfer::default()
        }
        self.moving = false;
    }
    fn advance(&mut self, ns: i64) {
        if !self.moving {
            return;
        }
        let ms = ns.saturating_sub(self.started_ns) as f32 / 1_000_000.;
        let (duration, target) = if self.showing { (195., 1.) } else { (155., 0.) };
        let p = (ms / duration).clamp(0., 1.);
        self.amount = self.from + (target - self.from) * (p * p * (3. - 2. * p));
        if p >= 1. {
            self.finish()
        }
    }
}

#[no_mangle]
pub extern "C" fn mori_island_activity_set(
    s: &mut Activity,
    value: &Transfer,
    animate: bool,
    ns: i64,
) {
    s.advance(ns);
    let active = value.phase != Phase::None;
    if active {
        s.state = *value;
    }
    if animate && s.showing == active {
        return;
    }
    s.showing = active;
    s.from = s.amount;
    s.started_ns = ns;
    s.moving = animate && (s.from - if active { 1. } else { 0. }).abs() > 0.001;
    if !s.moving {
        s.finish()
    }
}
#[no_mangle]
pub extern "C" fn mori_island_activity_advance(s: &mut Activity, ns: i64) {
    s.advance(ns)
}
#[no_mangle]
pub extern "C" fn mori_island_activity_finish(s: &mut Activity) {
    s.finish()
}

const _: () = {
    assert!(std::mem::size_of::<Activity>() == 56);
    assert!(std::mem::offset_of!(Activity, started_ns) == 48);
    assert!(std::mem::offset_of!(Activity, from) == 40);
    assert!(std::mem::size_of::<Transfer>() == 32);
    assert!(std::mem::offset_of!(Transfer, ticket) == 16);
    assert!(std::mem::size_of::<Segments>() == 20);
    assert!(std::mem::offset_of!(Segments, media) == 16);
};
