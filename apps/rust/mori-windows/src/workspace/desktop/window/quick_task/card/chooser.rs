//! Date and reminder selection form a nested transaction. The native edit remains
//! present for IME, typing and screen readers. Escape abandons just this choice.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Choice {
    id: usize,
    original_day: Day,
    original_time: i32,
    date: Day,
    month: Day,
    time: i32,
    minutes: bool,
    tracking: bool,
    pressed_day: Option<i32>,
    valid: bool,
}
fn change_month(d: Day, n: i32) -> Day {
    let v = (d.year * 12 + d.month - 1 + n).clamp(2000 * 12, 2100 * 12 - 1);
    let (year, month) = (v / 12, v % 12 + 1);
    Day {
        year,
        month,
        day: d.day.min(Day::days(year, month)),
    }
}
fn date_bounds(d: Day) -> bool {
    (2000..2100).contains(&d.year)
}
fn pos(lp: isize, s: f32) -> (f32, f32) {
    (lp as i16 as f32 / s, (lp >> 16) as i16 as f32 / s)
}
impl Choice {
    fn field(self, e: &Editor) -> R {
        r(e.layout.width - 157., 20., 131., 40.)
    }
    fn step(self, e: &Editor) -> f32 {
        ((e.layout.height - 177.) / 6.).clamp(31., 43.)
    }
    fn day_rect(self, e: &Editor, n: i32) -> R {
        let col = (Day {
            day: 1,
            ..self.month
        }
        .weekday()
            - 1)
            + n
            - 1;
        let step = self.step(e);
        r(
            46. + (col % 7) as f32 * 56.,
            106. + (col / 7) as f32 * step,
            56.,
            step,
        )
    }
    fn arrow(delta: i32) -> R {
        r(if delta < 0 { 185. } else { 241. }, 25., 43., 43.)
    }
    fn clock(self, e: &Editor) -> (f32, f32, f32) {
        let radius = ((e.layout.height - 149.) * 0.5).min(150.);
        (e.layout.width * 0.5, 70. + radius, radius)
    }
    fn dial(self, e: &Editor) -> crate::workspace::desktop::dial::Dial {
        let (x, y, r) = self.clock(e);
        crate::workspace::desktop::dial::Dial {
            center: (x, y),
            radius: r,
            inner: r - 56.,
            outer: r - 19.,
            outer_midnight: false,
        }
    }
    fn hand(self, e: &Editor, t: i32) -> (f32, f32) {
        self.dial(e).point(t, self.minutes)
    }
    fn point(&mut self, e: &Editor, pt: (f32, f32)) -> bool {
        let Some(value) = self.dial(e).select(pt, self.minutes, self.tracking) else {
            return false;
        };
        self.time = if self.minutes {
            self.time / 60 * 60 + value
        } else {
            value * 60 + self.time % 60
        };
        true
    }
}
impl Quick {
    pub(in super::super) fn choosing(&self) -> bool {
        self.choice.get().is_some()
    }

    pub(in super::super) unsafe fn arrange_picker(&self, e: &Editor) {
        let Some(choice) = self.choice.get() else {
            return;
        };
        let area = choice.field(e).inset(10.);
        let px = |n: f32| (n * e.scale.get()).round() as i32;
        e.faces[choice.id - 1].configure(e.scale.get(), 14., px(area.w), px(area.h));
        SetWindowPos(
            e.children[choice.id - 1],
            null_mut(),
            px(area.x),
            px(area.y),
            px(area.w),
            px(area.h),
            SWP_NOACTIVATE | SWP_NOZORDER,
        );
    }
    unsafe fn open(&self, e: &Editor, id: usize) {
        if e.submitting.get() || self.choosing() {
            return;
        }
        let (day, time) = self.when(e);
        let d = Day::parse(&day)
            .filter(|d| date_bounds(*d))
            .unwrap_or(self.today);
        let m = task("x".into(), &d.iso(), &time).map_or(-1, |d| d.minute);
        let choice = Choice {
            id,
            original_day: d,
            original_time: m,
            date: d,
            month: d,
            time: if m >= 0 {
                m
            } else {
                draft::clock("").map_or(540, |(_, t)| (t + 60) % 1440)
            },
            minutes: false,
            tracking: false,
            pressed_day: None,
            valid: true,
        };
        self.choice.set(Some(choice));
        for (i, &w) in e.children.iter().enumerate() {
            if !w.is_null() && ![id, SUBMIT, CLOSE].contains(&(i + 1)) {
                ShowWindow(w, SW_HIDE);
            }
        }
        SetWindowTextW(e.children[SUBMIT - 1], wide("确定").as_ptr());
        self.arrange_picker(e);
        self.write(e, choice);
        SetFocus(e.children[id - 1]);
        SendMessageW(e.children[id - 1], EM_SETSEL, 0, -1);
    }
    unsafe fn write(&self, e: &Editor, mut choice: Choice) {
        choice.valid = true;
        self.choice.set(Some(choice));
        let value = if choice.id == DATE {
            choice.date.iso()
        } else {
            draft::minute(choice.time)
        };
        let child = e.children[choice.id - 1];
        if read(child) != value {
            self.assigning.set(true);
            SetWindowTextW(child, wide(&value).as_ptr());
            self.assigning.set(false);
        }
        EnableWindow(e.children[SUBMIT - 1], 1);
        InvalidateRect(e.hwnd, null(), 0);
    }
    pub(super) unsafe fn typed(&self, e: &Editor, id: usize) {
        let Some(mut choice) = self.choice.get().filter(|p| p.id == id) else {
            return;
        };
        let value = read(e.children[id - 1]);
        choice.valid = if id == DATE {
            input_day(&value).is_some_and(|d| {
                choice.month = d;
                choice.date = d;
                true
            })
        } else {
            task("x".into(), &choice.date.iso(), &value).is_ok_and(|t| {
                if t.minute < 0 {
                    return false;
                }
                choice.time = t.minute;
                true
            })
        };
        self.choice.set(Some(choice));
        EnableWindow(e.children[SUBMIT - 1], choice.valid as i32);
        InvalidateRect(e.hwnd, null(), 0);
    }
    pub(in super::super) unsafe fn finish(&self, e: &Editor, save: bool) {
        let Some(choice) = self.choice.get() else {
            return;
        };
        if save && !choice.valid {
            return;
        }
        self.choice.set(None);
        if (choice.tracking || choice.pressed_day.is_some()) && GetCapture() == e.hwnd {
            ReleaseCapture();
        }
        let date = if save && choice.id == DATE {
            choice.date
        } else {
            choice.original_day
        };
        let m = if save && choice.id == TIME {
            choice.time
        } else {
            choice.original_time
        };
        if save && (date != choice.original_day || m != choice.original_time) {
            self.override_when(e);
        }
        SetWindowTextW(e.children[SUBMIT - 1], wide("保存待办").as_ptr());
        for &w in &e.children[..LAST - 1] {
            if !w.is_null() {
                ShowWindow(w, SW_SHOWNA);
            }
        }
        self.set_when(
            e,
            &date.iso(),
            &if m < 0 {
                String::new()
            } else {
                draft::minute(m)
            },
        );
        e.arrange(e.scale.get());
        e.enable(true);
        e.note("");
        SetFocus(e.children[0]);
    }
    pub(in super::super) unsafe fn input(
        &self,
        e: &Editor,
        id: usize,
        msg: u32,
        wp: usize,
    ) -> bool {
        if !self.choosing() {
            if matches!(id, DATE | TIME)
                && (msg == WM_LBUTTONDOWN
                    || (msg == WM_KEYDOWN && matches!(wp as u16, VK_F4 | VK_RETURN | VK_SPACE)))
            {
                self.open(e, id);
                return true;
            }
            return false;
        }
        if msg == WM_CHAR && (wp == 13 || wp == 27) {
            return true;
        }
        if msg != WM_KEYDOWN {
            return false;
        }
        let key = wp as u16;
        let Some(mut choice) = self.choice.get() else {
            return false;
        };
        match key {
            VK_ESCAPE => {
                self.finish(e, false);
                return true;
            }
            VK_RETURN if id != CLOSE => {
                self.finish(e, true);
                return true;
            }
            VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT if id == choice.id => {
                let up = matches!(key, VK_UP | VK_PRIOR);
                let delta = if up { -1 } else { 1 };
                let page = matches!(key, VK_PRIOR | VK_NEXT);
                if id == DATE {
                    let d = if page {
                        change_month(choice.date, delta)
                    } else {
                        choice.date.add(7 * delta)
                    };
                    if date_bounds(d) {
                        choice.date = d;
                        choice.month = d;
                    }
                } else {
                    choice.time =
                        (choice.time - delta * if page { 60 } else { 1 }).rem_euclid(1440);
                }
                self.write(e, choice);
                SendMessageW(e.children[id - 1], EM_SETSEL, 0, -1);
                return true;
            }
            _ => {}
        }
        false
    }
    pub(in super::super) unsafe fn message(
        &self,
        e: &Editor,
        msg: u32,
        wp: usize,
        lp: isize,
    ) -> bool {
        if e.submitting.get() {
            return false;
        }
        let b = e.layout.fields;
        let (x, y) = pos(lp, e.scale.get());
        let Some(mut choice) = self.choice.get() else {
            if msg == WM_LBUTTONDOWN {
                for id in [DATE, TIME] {
                    if b[id - 1].contains(x, y) {
                        self.open(e, id);
                        return true;
                    }
                }
                if !self.manual.get()
                    && self.detected.borrow().is_some()
                    && r(400., b[0].y - 28., 62., 25.).contains(x, y)
                {
                    self.parser.borrow_mut().dismiss();
                    self.changed(e, BODY);
                    SetFocus(e.children[0]);
                    return true;
                }
            }
            return false;
        };
        match msg {
            WM_CLOSE => self.finish(e, false),
            WM_COMMAND
                if (wp >> 16) == BN_CLICKED as usize
                    && matches!(wp & 0xffff, SUBMIT | CLOSE)
                    && e.children[(wp & 0xffff) - 1] == lp as HWND =>
            {
                self.finish(e, (wp & 0xffff) == SUBMIT)
            }
            WM_LBUTTONDOWN if choice.id == DATE => {
                for n in [-1, 1] {
                    if Choice::arrow(n).contains(x, y) {
                        choice.month = change_month(choice.month, n);
                        self.choice.set(Some(choice));
                        InvalidateRect(e.hwnd, null(), 0);
                        return true;
                    }
                }
                for n in 1..=Day::days(choice.month.year, choice.month.month) {
                    if choice.day_rect(e, n).contains(x, y) {
                        SetCapture(e.hwnd);
                        if GetCapture() == e.hwnd {
                            choice.pressed_day = Some(n);
                            self.choice.set(Some(choice));
                            InvalidateRect(e.hwnd, null(), 0);
                        }
                        break;
                    }
                }
            }
            WM_LBUTTONDOWN => {
                if r(22., 20., 70., 41.).contains(x, y) || r(104., 20., 70., 41.).contains(x, y) {
                    choice.minutes = x >= 104.;
                    self.choice.set(Some(choice));
                    InvalidateRect(e.hwnd, null(), 0);
                } else if choice.point(e, (x, y)) {
                    SetCapture(e.hwnd);
                    choice.tracking = GetCapture() == e.hwnd;
                    self.write(e, choice);
                }
            }
            WM_MOUSEMOVE if choice.tracking => {
                let previous = choice.time;
                if choice.point(e, (x, y)) && previous != choice.time {
                    self.write(e, choice);
                }
            }
            WM_LBUTTONUP if choice.pressed_day.is_some() => {
                let n = choice.pressed_day.take().unwrap();
                self.choice.set(Some(choice));
                if GetCapture() == e.hwnd {
                    ReleaseCapture();
                }
                if choice.day_rect(e, n).contains(x, y) {
                    choice.date = Day {
                        day: n,
                        ..choice.month
                    };
                    self.write(e, choice);
                    self.finish(e, true);
                }
            }
            WM_LBUTTONUP if choice.tracking => {
                let commit = choice.minutes && choice.dial(e).select((x, y), true, false).is_some();
                choice.point(e, (x, y));
                choice.tracking = false;
                choice.minutes = true;
                self.write(e, choice);
                if GetCapture() == e.hwnd {
                    ReleaseCapture();
                }
                if commit {
                    self.finish(e, true);
                }
            }
            WM_CAPTURECHANGED | WM_CANCELMODE
                if choice.tracking || choice.pressed_day.is_some() =>
            {
                choice.pressed_day = None;
                choice.tracking = false;
                self.choice.set(Some(choice));
                if msg == WM_CANCELMODE {
                    return false;
                }
            }
            _ => return false,
        }
        true
    }
    pub(super) unsafe fn paint_picker(
        &self,
        e: &Editor,
        c: &mut Canvas,
        button: Option<&DRAWITEMSTRUCT>,
        p: Colors,
    ) -> bool {
        let Some(choice) = self.choice.get() else {
            return false;
        };
        let focus = GetFocus();
        let b = e.layout.fields;
        let label = if choice.id == DATE {
            "选择日期"
        } else {
            "选择提醒时间"
        };
        let field = choice.field(e);
        c.rim(
            field,
            10.,
            if choice.valid { p.accent } else { p.danger },
            1.,
        );
        if choice.id == DATE {
            c.text(r(30., 15., 148., 22.), label, 12.5, 500, p.muted);
            c.text(
                r(30., 37., 150., 29.),
                &format!("{}年{}月", choice.month.year, choice.month.month),
                19.,
                600,
                p.ink,
            );
            for delta in [-1, 1] {
                let (x, y) = Choice::arrow(delta).mid();
                c.icon(
                    if delta < 0 { "left" } else { "right" },
                    x,
                    y,
                    17.,
                    Some(if change_month(choice.month, delta) == choice.month {
                        p.line
                    } else {
                        p.ink
                    }),
                );
            }
            for (i, day) in ["一", "二", "三", "四", "五", "六", "日"]
                .iter()
                .enumerate()
            {
                c.center(
                    r(46. + 56. * i as f32, 76., 56., 28.),
                    day,
                    13.,
                    500,
                    p.muted,
                );
            }
            for n in 1..=Day::days(choice.month.year, choice.month.month) {
                let d = Day {
                    day: n,
                    ..choice.month
                };
                let cell = choice.day_rect(e, n);
                let (x, y) = cell.mid();
                let radius = (cell.h / 2. - 1.).min(18.);
                let ring = r(x - radius, y - radius, radius * 2., radius * 2.);
                let selected = d == choice.date && choice.valid;
                if selected {
                    c.round(ring, radius, p.accent);
                } else if d == self.today {
                    c.rim(ring, radius, p.action, 1.);
                }
                c.center(
                    cell,
                    &n.to_string(),
                    14.,
                    500,
                    if selected {
                        0xffffff
                    } else if d == self.today {
                        p.action
                    } else {
                        p.ink
                    },
                );
            }
        } else {
            for (i, n) in [choice.time / 60, choice.time % 60].into_iter().enumerate() {
                let selected = choice.minutes == (i == 1);
                let box_ = r(22. + 82. * i as f32, 20., 70., 41.);
                c.round(box_, 8., if selected { p.accent } else { p.soft });
                c.center(
                    box_,
                    &format!("{n:02}"),
                    23.,
                    600,
                    if selected { 0xffffff } else { p.ink },
                );
            }
            c.center(r(92., 20., 12., 41.), ":", 19., 700, p.ink);
            c.center(r(180., 20., 132., 41.), label, 13., 500, p.muted);
            let (x, y, radius) = choice.clock(e);
            c.round(
                r(x - radius, y - radius, radius * 2., radius * 2.),
                radius,
                p.soft,
            );
            let selected = if choice.minutes {
                choice.time % 60
            } else {
                choice.time / 60
            };
            let (tx, ty) = choice.hand(e, selected);
            choice
                .dial(e)
                .draw_hand(c, (tx, ty), choice.minutes, p.action);
            c.round(r(x - 4., y - 4., 8., 8.), 4., p.action);
            let size = if choice.minutes && selected % 5 != 0 {
                5.
            } else {
                17.
            };
            c.round(
                r(tx - size, ty - size, 2. * size, 2. * size),
                size,
                p.action,
            );
            if choice.minutes && selected % 5 != 0 {
                c.round(r(tx - 2., ty - 2., 4., 4.), 2., 0xffffff);
            }
            for n in 0..if choice.minutes { 12 } else { 24 } {
                let value = if choice.minutes { n * 5 } else { n };
                let (tx, ty) = choice.hand(e, value);
                let text = if choice.minutes || n == 0 {
                    format!("{value:02}")
                } else {
                    value.to_string()
                };
                c.center(
                    r(tx - 14., ty - 14., 28., 28.),
                    &text,
                    13.,
                    500,
                    if selected == value { 0xffffff } else { p.ink },
                );
            }
        }
        for id in [CLOSE, SUBMIT] {
            let w = e.children[id - 1];
            let rect = b[id - 1];
            let pressed =
                button.is_some_and(|d| d.hwndItem == w && d.itemState & ODS_SELECTED != 0);
            if pressed || focus == w {
                c.round(rect, 12., p.selected);
            }
            c.center(
                rect,
                if id == CLOSE { "取消" } else { "确定" },
                14.,
                600,
                if id == SUBMIT && !choice.valid {
                    p.muted
                } else {
                    p.action
                },
            );
        }
        if !choice.valid {
            c.text(
                r(26., b[CLOSE - 1].y, 250., 48.),
                if choice.id == DATE {
                    "请按 2027-01-15 的格式填写日期。"
                } else {
                    "请按 14:00 的格式填写时间。"
                },
                13.,
                500,
                p.danger,
            );
        }
        true
    }
}
