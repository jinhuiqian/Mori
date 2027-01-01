//! Desktop lyric placement. All inputs are rectangles, transient window
//! identities, and fixed-size brightness classifications. No desktop pixels,
//! image buffers or document text are retained here or sent to another thread.

use crate::layout::Rect;
mod desktop;
pub use desktop::Position;

#[derive(Clone, Copy, Default, Debug, PartialEq)]
#[repr(C)]
pub struct Point {
    pub(crate) x: i32,
    pub(crate) y: i32,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Size {
    w: i32,
    h: i32,
}

impl Rect {
    fn width(self) -> i32 {
        self.right.saturating_sub(self.left)
    }
    fn height(self) -> i32 {
        self.bottom.saturating_sub(self.top)
    }
    fn nonempty(self) -> bool {
        self.right > self.left && self.bottom > self.top
    }
    fn padded(self, p: i32) -> Self {
        if !self.nonempty() {
            return self;
        }
        Self {
            left: self.left.saturating_sub(p),
            top: self.top.saturating_sub(p),
            right: self.right.saturating_add(p),
            bottom: self.bottom.saturating_add(p),
        }
    }
    fn crop(self, r: Self) -> Self {
        Self {
            left: self.left.max(r.left),
            top: self.top.max(r.top),
            right: self.right.min(r.right),
            bottom: self.bottom.min(r.bottom),
        }
    }
    fn intersects(self, r: Self) -> bool {
        self.crop(r).nonempty()
    }
    fn contains(self, p: Point) -> bool {
        p.x >= self.left && p.x < self.right && p.y >= self.top && p.y < self.bottom
    }
    fn area(self) -> f32 {
        self.width() as f32 * self.height() as f32
    }
    fn coverage(self, other: Self) -> f32 {
        let crop = self.crop(other);
        if crop.nonempty() {
            crop.area() / self.area()
        } else {
            0.
        }
    }
    fn side(self, x: i32) -> i32 {
        if self.width() <= 0 {
            return 0;
        }
        let t = (x - self.left) as f32 / self.width() as f32;
        if t < 0.30 {
            -1
        } else if t > 0.70 {
            1
        } else {
            0
        }
    }
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub(crate) struct Hints {
    pub(crate) blank: u32,
    pub(crate) bright: u32,
    pub(crate) known: bool,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Sample {
    pub(crate) blank: u32,
    pub(crate) bright: u32,
    pub(crate) edge: bool,
    pub(crate) valid: bool,
}

#[repr(C)]
#[derive(Default)]
pub struct History {
    prior: Sample,
    pub(crate) accepted: Hints,
    have_prior: bool,
}

#[no_mangle]
pub extern "C" fn mori_lyrics_margin_update(history: &mut History, sample: &Sample) -> bool {
    if !sample.valid {
        return false;
    }
    if history.have_prior {
        let prior = &history.prior;
        let a = &mut history.accepted;
        let agree = !(sample.bright ^ prior.bright) & 3;
        let stable = sample.blank & prior.blank & agree;
        let confirmed = if sample.edge || prior.edge { stable } else { 0 };
        // Two crowded samples are needed to relinquish the current margin.
        a.blank = confirmed | (a.blank & (sample.blank | prior.blank));
        let stable = a.blank & stable;
        a.bright = (a.bright & !stable) | (stable & sample.bright);
        a.known = true;
    }
    history.prior = *sample;
    history.have_prior = true;
    history.accepted.known
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Workspace {
    pub(crate) work: Rect,
    pub(crate) foreground: Rect,
    pub(crate) caret: Rect,
    pub(crate) panel: Rect,
    pub(crate) neighbors: [Rect; 8],
    pub(crate) mouse: Point,
    pub(crate) has_mouse: bool,
    pub(crate) scale: f32,
    pub(crate) margins: Hints,
    pub(crate) passage_em: f32,
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
#[repr(C)]
pub struct Anchor {
    pub(crate) center: Point,
    pub(crate) width: i32,
    pub(crate) em: f32,
    pub(crate) edge: bool,
    pub(crate) side: i32,
    pub(crate) in_page: bool,
}

impl Anchor {
    fn frame(self, size: Size, offset: i32) -> Rect {
        let left = self.center.x - size.w / 2;
        let top = self.center.y - size.h / 2 + offset;
        Rect {
            left,
            top,
            right: left + size.w,
            bottom: top + size.h,
        }
    }
    fn reserve(self) -> Size {
        let slope = if self.side == 0 { 0. } else { 0.083 };
        Size {
            w: (self.width as f32 + self.em * 1.38 + 8.).ceil() as i32,
            h: (self.em * 3.06 + 8. + self.width as f32 * slope).ceil() as i32,
        }
    }
    fn bounds(self) -> Rect {
        self.frame(self.reserve(), 0)
    }
    fn fits(self, desk: &Workspace, spare: f32) -> bool {
        self.width > 0 && self.width as f32 >= (desk.passage_em - spare) * self.em
    }
    fn bit(self) -> u32 {
        if self.side < 0 {
            1
        } else {
            2
        }
    }
    fn usable(self, desk: &Workspace) -> bool {
        if !self.fits(desk, 0.) || (self.edge && !self.in_page) {
            return false;
        }
        let b = self.bounds();
        if desk.obstructs(b) {
            return false;
        }
        if self.in_page {
            return desk.margins.known
                && (desk.margins.blank & self.bit()) != 0
                && b.coverage(desk.foreground) > 0.985;
        }
        !b.intersects(desk.foreground) && desk.background(b) < 0.06
    }
}

#[no_mangle]
pub extern "C" fn mori_lyrics_usable(d: &Workspace, a: &Anchor) -> bool {
    a.usable(d)
}

impl Workspace {
    fn obstructs(&self, r: Rect) -> bool {
        let b = r.padded((20. * self.scale) as i32);
        self.has_mouse && b.contains(self.mouse) || self.typing(b)
    }
    fn typing(&self, b: Rect) -> bool {
        b.intersects(self.caret) || b.intersects(self.panel)
    }
    fn background(&self, r: Rect) -> f32 {
        self.neighbors
            .iter()
            .filter(|b| b.nonempty())
            .map(|b| r.coverage(*b))
            .fold(0., f32::max)
    }
    fn em(&self) -> f32 {
        let w = self.work.width() as f32;
        let h = self.work.height() as f32;
        let scale = self.scale.max(0.);
        (0.03 * w)
            .clamp(30. * scale, 37. * scale)
            .min((h * 0.16).min(w * 0.11))
    }
    fn page_margin(&self, side: i32) -> Anchor {
        let r = self.work;
        let w = r.width() as f32;
        let h = r.height() as f32;
        let em = self.em() * 0.915;
        if w < 100. || h < 80. || side == 0 || em < 12. {
            return Anchor::default();
        }
        let span = (0.176 * w).max(10.6 * em).min(15. * em).min(0.245 * w);
        if span < 10.55 * em || h < 12. * em {
            return Anchor::default();
        }
        let width = (span - 1.38 * em - 8.) as i32;
        let inset = (em * 1.19 + span * 0.5).ceil() as i32;
        let center = Point {
            x: if side < 0 {
                r.left + inset
            } else {
                r.right - inset
            },
            y: r.top + (0.44 * h) as i32,
        };
        Anchor {
            center,
            width,
            em,
            edge: true,
            side,
            in_page: true,
        }
    }
    fn preferred_margin(&self) -> Option<Anchor> {
        if !self.margins.known || self.margins.blank == 0 {
            return None;
        }
        for side in [1, -1] {
            let a = self.page_margin(side);
            if self.margins.blank & a.bit() == 0 || !a.fits(self, 0.) {
                continue;
            }
            let frame = a.bounds();
            if frame.coverage(self.foreground) >= 0.985 && !self.obstructs(frame) {
                return Some(a);
            }
        }
        None
    }
    fn pinned(&self, center: Point) -> Anchor {
        let r = self.work;
        if !r.nonempty() {
            return self.place();
        }
        let side = r.side(center.x);
        let em = self.em() * if side == 0 { 1. } else { 0.915 };
        let distance = (center.x - r.left).min(r.right - center.x) as f32;
        let width = (7. * em)
            .max(2. * distance - 2.65 * em)
            .min(758. * self.scale)
            .min(r.width() as f32 * 0.59) as i32;
        let mut a = Anchor {
            side,
            em,
            width,
            ..Anchor::default()
        };
        let b = a.reserve();
        let mx = (b.w + 1) / 2 + 4;
        let my = (b.h + 1) / 2 + 4;
        if 2 * mx > r.width() || 2 * my > r.height() {
            return self.place();
        }
        a.center = Point {
            x: center.x.clamp(r.left + mx, r.right - mx),
            y: center.y.clamp(r.top + my, r.bottom - my),
        };
        a
    }

    fn place(&self) -> Anchor {
        let r = self.work;
        let w = r.width();
        let h = r.height();
        if w < 100 || h < 80 || !self.scale.is_finite() || self.scale <= 0. {
            return Anchor::default();
        }
        if let Some(m) = self.preferred_margin() {
            return m;
        }
        let em = self.em();
        let pad = (0.63 * em).ceil() as i32;
        let ideal = Point {
            x: r.left + w / 2,
            y: r.top + (h as f32 * 0.44) as i32,
        };
        let measure = (22. * em).min(0.67 * w as f32).min(816. * self.scale);
        let mut scan = Scan {
            desk: self,
            pad,
            em,
            ideal,
            measure,
            best: Anchor::default(),
            cost: f32::MAX,
            typing: r.coverage(self.foreground) > 0.78 && r.intersects(self.caret),
        };
        let mut obstacles = [Rect::default(); 11];
        let mut n = 0;
        let mut active = 0;
        let front = [
            self.foreground,
            self.panel.padded(pad),
            self.caret.padded(pad),
        ];
        for (index, rect) in front.iter().chain(&self.neighbors).enumerate() {
            let crop = r.crop(*rect);
            if crop.nonempty() {
                obstacles[n] = crop;
                n += 1;
            }
            if index == 2 {
                active = n;
            }
        }
        scan.gaps(&obstacles[..n]);
        // A maximized background window must not eliminate viable foreground gaps.
        if active != n && (scan.best.width == 0 || scan.cost > 60.) {
            scan.gaps(&obstacles[..active])
        }
        for y in [75, 62, 27] {
            for x in [50, 36, 64] {
                scan.candidate(r, r.left + w * x / 100, r.top + h * y / 100, true);
            }
        }
        if scan.best.width == 0 {
            let em = em.min(w as f32 / 7.).min(h as f32 / 4.);
            let compact = Anchor {
                center: Point {
                    x: ideal.x,
                    y: r.top + h / 2,
                },
                width: (w as f32 - 1.4 * em - 14.) as i32,
                em,
                edge: true,
                ..Default::default()
            };
            if compact.width > 0 && compact.reserve().h <= h {
                return compact;
            }
        }
        scan.best
    }
}

struct Scan<'a> {
    desk: &'a Workspace,
    pad: i32,
    em: f32,
    ideal: Point,
    measure: f32,
    best: Anchor,
    cost: f32,
    typing: bool,
}

impl Scan<'_> {
    fn candidate(&mut self, area: Rect, x: i32, y: i32, edge: bool) {
        let (desk, em, pad, measure) = (self.desk, self.em, self.pad, self.measure);
        let work = desk.work;
        let room = area.width() - 2 * pad;
        let height = area.height() - 2 * pad;
        let width = measure.min(room as f32 - 1.38 * em - 10.) as i32;
        let min = if edge {
            2. * em
        } else {
            (10.5 * em).min(measure * 0.79)
        };
        if (height as f32) < 3.06 * em + 8. || (width as f32) < min {
            return;
        }
        let side = work.side(x);
        let mut a = Anchor {
            width,
            edge,
            side,
            em: if side == 0 { em } else { em * 0.915 },
            ..Default::default()
        };
        let b = a.reserve();
        let dx = pad + (b.w + 1) / 2;
        let dy = pad + (b.h + 1) / 2;
        if 2 * dx > area.width() || 2 * dy > area.height() {
            return;
        }
        let my = (area.height() / 2).min(dy + pad);
        a.center = Point {
            x: x.clamp(area.left + dx, area.right - dx),
            y: y.clamp(area.top + my, area.bottom - my),
        };
        if work.side(a.center.x) != side {
            a.side = work.side(a.center.x);
            a.em = if a.side == 0 { em } else { em * 0.915 };
            if a.reserve().h + 2 * pad > area.height() {
                return;
            }
        }
        let frame = a.bounds();
        let gx = a.center.x.abs_diff(self.ideal.x) as f32 / work.width() as f32;
        let target_y = if edge { 0.754 } else { 0.44 };
        let gy = ((a.center.y - work.top) as f32 / work.height() as f32 - target_y).abs();
        let safe = frame.padded((20. * desk.scale) as i32);
        let narrow = (1. - width as f32 / measure).max(0.);
        let mut cost = if edge { 55. } else { 0. };
        cost += gx * 105. + gy * 104. + narrow * narrow * 114.;
        cost += (32. * (desk.passage_em - width as f32 / a.em).max(0.)).min(145.);
        cost += (gx - 0.29).max(0.) * 245. + (gy - 0.19).max(0.) * 126.;
        if self.typing {
            let separation =
                (a.center.y as f32 - (desk.caret.top + desk.caret.bottom) as f32 * 0.5).abs();
            let band = (em * 1.85).max(desk.caret.height() as f32 * 0.5);
            cost += 63. * (1. - separation / band).max(0.);
        }
        cost += 29. * frame.coverage(desk.foreground) + 24. * desk.background(frame);
        if desk.typing(safe) {
            cost += 155.
        }
        if desk.has_mouse && safe.contains(desk.mouse) {
            cost += 33.
        }
        if cost < self.cost {
            self.best = a;
            self.cost = cost;
        }
    }

    // Find free horizontal runs in the vertical bands cut out by the work area
    // and every relevant window edge. Everything fits in fixed-size arrays.
    fn gaps(&mut self, windows: &[Rect]) {
        let work = self.desk.work;
        for i in 0..=windows.len() {
            for j in 0..=windows.len() {
                let top = if i == 0 {
                    work.top
                } else {
                    windows[i - 1].bottom
                };
                let bottom = if j == 0 {
                    work.bottom
                } else {
                    windows[j - 1].top
                };
                if ((bottom - top) as f32) < 4. * self.em {
                    continue;
                }
                let mut blocks = [Rect::default(); 11];
                let mut used = 0;
                for &b in windows {
                    if b.bottom > top && b.top < bottom {
                        blocks[used] = b;
                        used += 1;
                    }
                }
                blocks[..used].sort_unstable_by_key(|b| b.left);
                let mut left = work.left;
                for block in blocks[..used].iter().copied().chain(std::iter::once(Rect {
                    left: work.right,
                    ..Default::default()
                })) {
                    let right = block.left;
                    if (right - left) as f32 > 6. * self.em {
                        let x = left + (right - left) / 2;
                        let free = Rect {
                            left,
                            top,
                            right,
                            bottom,
                        };
                        self.candidate(free, x, self.ideal.y, false);
                        if self.desk.has_mouse && free.contains(self.desk.mouse) {
                            self.candidate(free, x, top + (bottom - top) * 7 / 10, false);
                            self.candidate(free, x, top + (bottom - top) * 3 / 10, false);
                        }
                    }
                    left = left.max(block.right);
                }
            }
        }
    }
}

#[no_mangle]
pub extern "C" fn mori_lyrics_place(d: &Workspace, out: &mut Anchor) {
    *out = d.place()
}
#[no_mangle]
pub extern "C" fn mori_lyrics_pinned(d: &Workspace, p: Point, out: &mut Anchor) {
    *out = d.pinned(p)
}
#[no_mangle]
pub extern "C" fn mori_lyrics_margin(d: &Workspace, side: i32, out: &mut Anchor) {
    *out = d.page_margin(side)
}
#[no_mangle]
pub extern "C" fn mori_lyrics_reading_size(d: &Workspace) -> f32 {
    d.em()
}
#[no_mangle]
pub extern "C" fn mori_lyrics_background(d: &Workspace, b: Rect) -> f32 {
    d.background(b)
}
#[no_mangle]
pub extern "C" fn mori_lyrics_coverage(a: Rect, b: Rect) -> f32 {
    a.coverage(b)
}
#[no_mangle]
pub extern "C" fn mori_lyrics_reserve(a: &Anchor) -> Size {
    a.reserve()
}

#[derive(Default)]
#[repr(C)]
pub struct Focus {
    current: usize,
    candidate: usize,
    since: u64,
}

#[no_mangle]
pub extern "C" fn mori_lyrics_display(
    s: &mut Focus,
    active: usize,
    pinned: bool,
    now: u64,
    boundary: bool,
) -> bool {
    if s.current == 0 && active != 0 {
        s.current = active;
        s.candidate = 0;
        return true;
    }
    if pinned || active == 0 || active == s.current {
        s.candidate = 0;
        return false;
    }
    if s.candidate != active {
        s.candidate = active;
        s.since = now;
        return false;
    }
    if !boundary || now.saturating_sub(s.since) < 1600 {
        return false;
    }
    s.current = active;
    s.candidate = 0;
    true
}

#[derive(Default)]
#[repr(C)]
pub struct Motion {
    previous: usize,
    frame: Rect,
    until: u64,
    dragging: bool,
    held: bool,
}

#[no_mangle]
pub extern "C" fn mori_lyrics_window(
    s: &mut Motion,
    foreground: usize,
    bounds: Rect,
    button: bool,
    system_move: bool,
    now: u64,
) -> bool {
    let valid = foreground != 0 && bounds.nonempty();
    let same = valid && foreground == s.previous;
    let changed = same && bounds != s.frame;
    // A held button alone can also be a selection, slider or drawing gesture.
    s.dragging = system_move || button && same && (changed || s.dragging && s.held);
    s.previous = if valid { foreground } else { 0 };
    s.frame = bounds;
    s.held = button;
    if s.dragging {
        s.until = now.saturating_add(95)
    }
    now < s.until
}

#[derive(Default)]
#[repr(C)]
pub struct Avoidance {
    last: Point,
    moved_at: u64,
    tracked: bool,
}

#[no_mangle]
pub extern "C" fn mori_lyrics_opacity(
    previous: i32,
    quiet: bool,
    visible: bool,
    animate: bool,
    seconds: f32,
) -> i32 {
    let target: i32 = if quiet { 183 } else { 255 };
    if !visible || !animate {
        return target;
    }
    let step = ((seconds * if quiet { 740. } else { 415. }) as i32).clamp(1, 255);
    previous
        .saturating_add(target.saturating_sub(previous).clamp(-step, step))
        .clamp(183, 255)
}

#[no_mangle]
pub extern "C" fn mori_lyrics_avoid(
    s: &mut Avoidance,
    frame: Rect,
    d: &Workspace,
    now: u64,
    dragging: bool,
) -> bool {
    let safe = frame.padded((20. * d.scale) as i32);
    if d.has_mouse {
        if !s.tracked || s.last != d.mouse || dragging {
            s.moved_at = now;
        }
        s.last = d.mouse;
    }
    s.tracked = d.has_mouse;
    (s.tracked && safe.contains(s.last) && now.saturating_sub(s.moved_at) < 230) || d.typing(safe)
}

#[derive(Clone, Copy, Default, PartialEq)]
#[repr(C)]
struct Key {
    window: usize,
    process: u32,
    work: Rect,
    frame: Rect,
    scale: f32,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct PlaceEntry {
    key: Key,
    choice: Anchor,
    when: u64,
}

#[derive(Default)]
#[repr(C)]
pub struct WindowPlaces {
    entries: [PlaceEntry; 6],
    current: Key,
}

#[no_mangle]
pub extern "C" fn mori_lyrics_enter(
    s: &mut WindowPlaces,
    d: &Workspace,
    window: usize,
    process: u32,
    now: u64,
    suggestion: &mut Anchor,
) -> bool {
    let key = Key {
        window,
        process,
        work: d.work,
        frame: d.foreground,
        scale: d.scale,
    };
    if key == s.current {
        return false;
    }
    s.current = key;
    *suggestion = Anchor::default();
    if window != 0 && process != 0 {
        if let Some(previous) = s
            .entries
            .iter()
            .find(|p| now.wrapping_sub(p.when) <= 180_000 && key == p.key)
        {
            *suggestion = previous.choice;
        }
    }
    true
}

#[no_mangle]
pub extern "C" fn mori_lyrics_remember(s: &mut WindowPlaces, d: &Workspace, a: &Anchor, now: u64) {
    if s.current.window == 0 || s.current.process == 0 || !a.usable(d) {
        return;
    }
    let mut slot = 0;
    for (i, p) in s.entries.iter().enumerate() {
        if p.key == s.current {
            slot = i;
            break;
        }
        if p.when < s.entries[slot].when {
            slot = i
        }
    }
    s.entries[slot] = PlaceEntry {
        key: s.current,
        choice: *a,
        when: now,
    };
}

#[repr(C)]
#[derive(Default)]
pub struct Reading {
    anchor: Anchor,
    suggestion: Anchor,
    work: Rect,
    scale: f32,
    blocked_since: u64,
    retry_after: u64,
    clear_since: u64,
    shifted: bool,
}

impl Reading {
    fn update(
        &mut self,
        d: &Workspace,
        drawn: Size,
        now: u64,
        pin: Option<Point>,
        between: bool,
        offset: i32,
    ) -> bool {
        let fixed = pin.is_some();
        let restore = !fixed && self.suggestion.usable(d);
        if !restore && (!self.suggestion.in_page || d.margins.known) {
            self.suggestion = Anchor::default();
        }
        let a = self.anchor;
        if a.width == 0 || self.work != d.work || self.scale != d.scale {
            self.work = d.work;
            self.scale = d.scale;
            self.anchor = if let Some(center) = pin {
                d.pinned(center)
            } else if restore {
                self.suggestion
            } else {
                d.place()
            };
            if restore {
                self.suggestion = Anchor::default()
            }
            self.shifted = false;
            self.blocked_since = 0;
            self.retry_after = 0;
            self.clear_since = 0;
            return true;
        }
        let reserve = a.bounds();
        let safe = if drawn.w > 0 {
            a.frame(drawn, offset)
        } else {
            reserve
        }
        .padded((20. * self.scale) as i32);
        let editing = d.typing(safe);
        if let Some(p) = pin.filter(|_| self.shifted) {
            let preferred = d.pinned(p);
            if d.obstructs(preferred.bounds()) {
                self.clear_since = 0;
            } else if self.clear_since == 0 {
                self.clear_since = now;
            } else {
                let clear = now.saturating_sub(self.clear_since);
                if clear >= 2000 && (between || clear >= 3300) {
                    self.anchor = preferred;
                    self.shifted = false;
                    self.clear_since = 0;
                    self.blocked_since = 0;
                    return true;
                }
            }
        }

        let confirmed = a.in_page
            && d.margins.known
            && d.margins.blank & a.bit() != 0
            && reserve.coverage(d.foreground) > 0.98;
        let lost = a.in_page && d.margins.known && !confirmed;
        let found = !a.in_page && d.margins.known && d.margins.blank != 0;
        let cramped = !fixed && !a.fits(d, 1.1);
        let reconsider = !fixed
            && (lost || restore || cramped && between || found && d.preferred_margin().is_some());
        let blocked = !fixed
            && !a.in_page
            && !(a.edge && self.work.coverage(d.foreground) > 0.91)
            && (reserve.coverage(d.foreground) > 0.20 || d.background(reserve) > 0.44);
        if !editing && !blocked && !reconsider {
            self.blocked_since = 0;
            return false;
        }
        if self.blocked_since == 0 {
            self.blocked_since = now;
        }
        let elapsed = now.saturating_sub(self.blocked_since);
        // Prefer a phrase boundary; only sustained interference justifies
        // relocating a lyric while it is sung.
        if now < self.retry_after || (!reconsider && elapsed < 550) {
            return false;
        }
        if !between
            && !(editing && elapsed >= 900 || lost && elapsed >= 580 || blocked && elapsed >= 3200)
        {
            return false;
        }
        let next = if restore { self.suggestion } else { d.place() };
        if restore || d.margins.known {
            self.suggestion = Anchor::default()
        }
        self.retry_after = now.saturating_add(1200);
        if next.width == 0
            || (next.center.x.abs_diff(a.center.x) as f32) < a.em
                && (next.center.y.abs_diff(a.center.y) as f32) < a.em
                && (!cramped || next.width as f32 <= a.width as f32 + a.em)
        {
            return false;
        }
        let target = next.bounds();
        if d.obstructs(target) {
            return false;
        }
        if cramped
            && !editing
            && !lost
            && !restore
            && !blocked
            && next.width as f32 / next.em <= a.width as f32 / a.em + 1.
        {
            return false;
        }
        if !editing && !reconsider {
            let current = reserve.coverage(d.foreground);
            let offered = target.coverage(d.foreground);
            let margin = next.edge
                && !a.edge
                && (self.work.coverage(d.foreground) > 0.78
                    || current > 0.35 && (a.width as f32) < next.width as f32 * 0.78);
            if !margin && offered > 0.01 && offered >= current - 0.12 {
                return false;
            }
            if !margin && current <= 0.09 && d.background(target) >= d.background(reserve) - 0.25 {
                return false;
            }
        }
        self.anchor = next;
        self.shifted = fixed;
        self.clear_since = 0;
        self.blocked_since = 0;
        true
    }
}

#[no_mangle]
pub extern "C" fn mori_lyrics_read(
    s: &mut Reading,
    d: &Workspace,
    drawn: Size,
    now: u64,
    pinned: bool,
    center: Point,
    between: bool,
    offset: i32,
) -> bool {
    s.update(d, drawn, now, pinned.then_some(center), between, offset)
}

const _: () = {
    use std::mem::{offset_of, size_of};
    assert!(size_of::<Workspace>() == 224 && offset_of!(Workspace, margins) == 208);
    assert!(size_of::<Anchor>() == 28 && offset_of!(Anchor, side) == 20);
    assert!(size_of::<Motion>() == 40 && offset_of!(Motion, until) == 24);
    assert!(size_of::<Avoidance>() == 24);
    assert!(size_of::<History>() == 28 && offset_of!(History, accepted) == 12);
    assert!(size_of::<Focus>() == 24);
    assert!(size_of::<WindowPlaces>() == 576 && offset_of!(WindowPlaces, current) == 528);
    assert!(size_of::<Reading>() == 112 && offset_of!(Reading, blocked_since) == 80);
};

/// The probe remains owned by the timed, off-UI-thread Windows sampler. It
/// supplies one luminance at a time. Ignore our own ink and retain no pixels.
#[no_mangle]
pub extern "C" fn mori_lyrics_sample(
    d: &Workspace,
    phase: u32,
    excluded: Rect,
    context: *mut std::ffi::c_void,
    read: extern "C" fn(*mut std::ffi::c_void, Point) -> i32,
    out: &mut Sample,
) {
    *out = Sample {
        valid: true,
        ..Sample::default()
    };
    for side in [1, -1] {
        let slot = d.page_margin(side);
        let area = slot.bounds();
        if slot.width == 0 || area.coverage(d.foreground) < 0.985 || d.typing(area) {
            continue;
        }
        let em = slot.em.round() as i32;
        let outer = if side < 0 { area.left } else { area.right - 1 };
        let width = area.width();
        let lo = d.work.top + 1;
        let hi = d.work.bottom - 2;
        let mut low = 255;
        let mut high = 0;
        let mut sum = 0;
        let mut count = 0;
        for y in [-4i32, -2, 0, 2, 4] {
            for i in 0..4 {
                let jitter = (phase
                    .wrapping_mul(37)
                    .wrapping_add(i * 23 + (y + 4) as u32 * 13)
                    % 61) as i32;
                let mut p = Point {
                    x: outer - side * (width * (i as i32 * 100 + 18 + jitter) / 400),
                    y: (slot.center.y + y * em + (jitter - 30) * em / 88).clamp(lo, hi),
                };
                if excluded.contains(p) {
                    if y.abs() != 2 {
                        continue;
                    }
                    p.y = slot.center.y + y * em * 3 / 2;
                    if p.y < lo || p.y > hi || excluded.contains(p) {
                        continue;
                    }
                }
                let value = read(context, p);
                if !(0..=255).contains(&value) {
                    out.valid = false;
                    return;
                }
                low = low.min(value);
                high = high.max(value);
                sum += value;
                count += 1;
            }
        }
        if count < 12 {
            out.valid = false;
            return;
        }
        let mean = sum / count;
        if high - low <= 14 {
            out.blank |= slot.bit();
            if mean >= 132 {
                out.bright |= slot.bit();
            }
        } else if high - low >= 28 {
            out.edge = true;
        }
        if !out.edge {
            // A uniform page needs no edge treatment. Confirm content inboard of
            // the proposed margin before making it a candidate.
            for i in 0..12 {
                let n = (phase.wrapping_mul(13).wrapping_add(i as u32 * 29) % 61) as i32;
                let dist = width + em * (58 + (i % 4) * 157 + n) / 100;
                if dist as f32 >= d.work.width() as f32 * 0.28 {
                    break;
                }
                let p = Point {
                    x: outer - side * dist,
                    y: slot.center.y + (i / 4 - 1) * em * 3 + (n - 30) * em / 31,
                };
                if !d.foreground.contains(p) || !d.work.contains(p) || excluded.contains(p) {
                    continue;
                }
                let value = read(context, p);
                if !(0..=255).contains(&value) {
                    out.valid = false;
                    return;
                }
                if (value - mean).abs() >= 20 {
                    out.edge = true;
                    break;
                }
            }
        }
    }
}
#[no_mangle]
pub extern "C" fn mori_lyrics_obstructs(frame: Rect, d: &Workspace) -> bool {
    d.obstructs(frame)
}
#[no_mangle]
pub extern "C" fn mori_lyrics_preferred(d: &Workspace, out: &mut Anchor) {
    *out = d.preferred_margin().unwrap_or_default()
}
#[no_mangle]
pub extern "C" fn mori_lyrics_fits(d: &Workspace, a: &Anchor, spare: f32) -> bool {
    a.fits(d, spare)
}
#[no_mangle]
pub extern "C" fn mori_lyrics_side(work: Rect, x: i32) -> i32 {
    work.side(x)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn page_edges_require_confirmation_and_protect_caret() {
        let full = Rect {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1392,
        };
        let mut d = Workspace {
            work: full,
            foreground: full,
            scale: 1.,
            ..Default::default()
        };
        let mut history = History {
            prior: Sample::default(),
            accepted: Hints::default(),
            have_prior: false,
        };
        let sample = Sample {
            blank: 3,
            bright: 3,
            edge: true,
            valid: true,
        };
        assert!(!mori_lyrics_margin_update(&mut history, &sample));
        assert_eq!(d.place().side, 0);
        assert!(mori_lyrics_margin_update(&mut history, &sample));
        d.margins = history.accepted;
        let first = d.place();
        assert!(first.in_page && first.side == 1);
        d.caret = first.bounds();
        let other = d.place();
        assert!(other.in_page && other.side == -1);
    }
    #[test]
    fn content_deadline_does_not_move_for_parked_pointer() {
        let mut d = Workspace {
            has_mouse: true,
            scale: 1.,
            mouse: Point { x: 32, y: 32 },
            ..Default::default()
        };
        let frame = Rect {
            left: 0,
            top: 0,
            right: 200,
            bottom: 60,
        };
        let mut s = Avoidance {
            last: Point::default(),
            moved_at: 0,
            tracked: false,
        };
        assert!(mori_lyrics_avoid(&mut s, frame, &d, 1, false));
        assert!(!mori_lyrics_avoid(&mut s, frame, &d, 231, false));
        d.mouse.x += 1;
        assert!(mori_lyrics_avoid(&mut s, frame, &d, 232, false));
    }
}
