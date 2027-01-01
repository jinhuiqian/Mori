//! Shared Windows task card for items from clipboard, history
//! and the composited screenshot. The original window keeps its own draft.
use super::*;
use crate::todo::picture::Pixels;
mod chooser;
const TOMORROW: usize = CLOSE + 1;
const MONDAY: usize = TOMORROW + 1;
const TONIGHT: usize = MONDAY + 1;
const MORNING: usize = TONIGHT + 1;
pub(super) const LAST: usize = MORNING + 1;
pub(super) struct Quick {
    pub picker: HWND,
    pub photo: Option<photos::Paste>,
    preview: Option<Pixels>,
    pub dark: Cell<bool>,
    manual: Cell<bool>,
    parser: RefCell<Parser>,
    detected: RefCell<Option<draft::Draft>>,
    assigning: Cell<bool>,
    choice: Cell<Option<chooser::Choice>>,
    pub host: HWND,
    pub today: Day,
    dim_main: Cell<bool>,
}
impl Quick {
    fn new(host: &Host, picker: HWND, png: Option<Vec<u8>>) -> Option<Self> {
        let (photo, preview) = if let Some(png) = png {
            if png.len() > photos::MAX {
                return None;
            }
            let pixels = link::gallery::decode_fit(&png, 32768, 64_000_000, 880)?;
            let meta = photos::Photo {
                id: draft::id()?,
                sha: store::digest(&png).ok()?,
                size: png.len(),
            };
            let pixels_copy = Pixels(pixels.0, pixels.1, pixels.2.clone());
            (
                Some(photos::Paste {
                    meta,
                    png: Arc::new(png),
                    thumb: Arc::new(photos::thumbnail(pixels_copy)),
                }),
                Some(pixels),
            )
        } else {
            (None, None)
        };
        let app = host.app.borrow();
        Some(Self {
            picker,
            photo,
            preview,
            dark: Cell::new(app.dark()),
            manual: Cell::new(false),
            parser: RefCell::new(Parser::default()),
            detected: RefCell::new(None),
            assigning: Cell::new(false),
            choice: Cell::new(None),
            host: host.hwnd,
            today: app.today,
            dim_main: Cell::new(false),
        })
    }
    pub fn owner(&self) -> HWND {
        if self.picker.is_null() {
            self.host
        } else {
            self.picker
        }
    }
    pub fn layout(&self) -> Layout {
        let tonight =
            draft::clock("").is_some_and(|(day, minute)| day == self.today && minute < 1200);
        Self::form_layout(self.photo.is_some(), self.today, tonight)
    }
    fn form_layout(photo: bool, today: Day, tonight: bool) -> Layout {
        let y = if photo { 206. } else { 90. };
        let h = if photo { 494. } else { 378. };
        let mut fields = [R::default(); LAST];
        fields[BODY - 1] = r(22., y, 440., 96.);
        fields[DATE - 1] = r(22., y + 151., 131., 46.);
        fields[TIME - 1] = r(161., y + 151., 103., 46.);
        fields[SUBMIT - 1] = r(368., h - 67., 92., 48.);
        fields[CLOSE - 1] = r(298., h - 67., 64., 48.);
        let mut x = 22.;
        for (index, width) in [67., 78., 107., 107.].into_iter().enumerate() {
            if index == 1 && today.weekday() == 7 || index == 2 && !tonight {
                continue;
            }
            fields[index + TOMORROW - 1] = r(x, y + 109., width, 31.);
            x += width + 6.;
        }
        fields[LAST - 1] = r(272., y + 156., 36., 36.);
        Layout {
            width: 484.,
            height: h,
            fields,
        }
    }
    pub unsafe fn attached(&self) {
        if self.picker.is_null() {
            if IsWindowEnabled(self.host) != 0 {
                EnableWindow(self.host, 0);
                self.dim_main.set(true);
            }
        } else {
            screen::capture_dialog(self.picker, true);
        }
    }
    fn monday(&self) -> Day {
        self.today.add(8 - self.today.weekday())
    }
    pub(super) unsafe fn set_when(&self, e: &Editor, day: &str, time: &str) {
        self.assigning.set(true);
        SetWindowTextW(
            e.children[1],
            wide(if day == self.today.iso() {
                "今天"
            } else {
                day
            })
            .as_ptr(),
        );
        SetWindowTextW(
            e.children[2],
            wide(if time.is_empty() { "不提醒" } else { time }).as_ptr(),
        );
        self.assigning.set(false);
        self.refresh(e);
    }
    unsafe fn refresh(&self, e: &Editor) {
        let time = read(e.children[2]);
        ShowWindow(
            e.children[LAST - 1],
            if time == "不提醒" || time.is_empty() {
                SW_HIDE
            } else {
                SW_SHOWNA
            },
        );
        for child in &e.children[TOMORROW - 1..] {
            if !child.is_null() {
                InvalidateRect(*child, null(), 0);
            }
        }
    }
    pub unsafe fn when(&self, e: &Editor) -> (String, String) {
        let mut day = read(e.children[1]);
        let mut time = read(e.children[2]);
        if day == "今天" {
            day = self.today.iso();
        }
        if time == "不提醒" {
            time.clear();
        }
        (day, time)
    }
    pub unsafe fn changed(&self, e: &Editor, id: usize) {
        if self.assigning.get() || !e.composing.get().is_null() {
            return;
        }
        if self.choosing() {
            self.typed(e, id);
            return;
        }
        if id == BODY && !self.manual.get() {
            let raw = read(e.children[0]);
            let seed = e.source.trim().lines().next().unwrap_or("");
            // OCR and clipboard content can start with a time. Never consume
            // that prefix as an instruction while the original line remains.
            let input = if !seed.is_empty() && raw.trim_start().starts_with(seed) {
                ""
            } else {
                &raw
            };
            let detected = draft::clock("").and_then(|(day, now)| {
                self.parser
                    .borrow_mut()
                    .parse(input, day, now)
                    .filter(|d| !d.badge.is_empty() && !d.title.trim().is_empty())
            });
            let (day, time) = detected
                .as_ref()
                .map_or((self.today.iso(), String::new()), |d| {
                    (
                        d.day.clone(),
                        if d.minute < 0 {
                            String::new()
                        } else {
                            draft::minute(d.minute)
                        },
                    )
                });
            let prior = self.detected.replace(detected);
            if prior.as_ref().map(|p| &p.badge) != self.detected.borrow().as_ref().map(|p| &p.badge)
            {
                self.set_when(e, &day, &time);
                InvalidateRect(e.hwnd, null(), 0);
            }
        } else if matches!(id, DATE | TIME) {
            self.manual.set(true);
            self.refresh(e);
        }
    }
    // Once a manually chosen reminder replaces a recognized date, keep
    // the exact title we were going to save. One native undo restores
    // the typed sentence. Imported (unparsed) text is never rewritten.
    unsafe fn override_when(&self, e: &Editor) {
        if self.manual.replace(true) {
            return;
        }
        let Some(parsed) = self.detected.take() else {
            return;
        };
        let body = e.children[BODY - 1];
        if !e.composing.get().is_null()
            || parsed.title.trim().is_empty()
            || read(body) == parsed.title
        {
            return;
        }
        self.assigning.set(true);
        SendMessageW(body, EM_SETSEL, 0, -1);
        SendMessageW(
            body,
            windows_sys::Win32::UI::Controls::EM_REPLACESEL,
            1,
            wide_lines(&parsed.title).as_ptr() as isize,
        );
        self.assigning.set(false);
    }
    pub unsafe fn apply(&self, e: &Editor, id: usize) {
        let (day, time) = self.when(e);
        let today = self.today;
        let next = today.add(1);
        let (date, minute) = match id {
            TOMORROW if day == next.iso() && time == "09:00" => (next, ""),
            TOMORROW => (if day == next.iso() { today } else { next }, time.as_str()),
            MONDAY => (
                if day == self.monday().iso() {
                    today
                } else {
                    self.monday()
                },
                time.as_str(),
            ),
            TONIGHT if day == today.iso() && time == "20:00" => (today, ""),
            TONIGHT
                if draft::clock("").is_some_and(|(day, minute)| day == today && minute < 1200) =>
            {
                (today, "20:00")
            }
            TONIGHT => {
                e.note("今晚 20:00 已过，请另选时间。");
                return;
            }
            MORNING if day == next.iso() && time == "09:00" => (next, ""),
            MORNING => (next, "09:00"),
            LAST => (Day::parse(&day).unwrap_or(today), ""),
            _ => return,
        };
        self.override_when(e);
        InvalidateRect(e.hwnd, null(), 0);
        self.set_when(e, &date.iso(), minute);
        e.note("");
        SetFocus(e.children[0]);
    }
    pub unsafe fn draft(&self, e: &Editor, value: String) -> Result<draft::Draft, &'static str> {
        let (day, time) = self.when(e);
        let mut value = task(value, &day, &time)?;
        if !self.manual.get() {
            if let Some(d) = self.detected.borrow().as_ref() {
                value = d.clone();
            }
        }
        Ok(value)
    }
    pub unsafe fn paint(&self, e: &Editor, c: &mut Canvas, button: Option<&DRAWITEMSTRUCT>) {
        let p = Colors::new(self.dark.get());
        let b = e.layout.fields;
        let w = e.layout.width;
        let y = b[0].y;
        let (day, time) = self.when(e);
        c.start(p.paper);
        c.rim(r(0., 0., w, e.layout.height), 15., p.line, 0.75);
        if self.paint_picker(e, c, button, p) {
            return;
        }
        c.round(r(22., 20., 30., 30.), 8., p.selected);
        c.material("playlist_add_check_rounded", 37., 35., 18., p.action);
        c.text(r(62., 18., 230., 34.), "转为待办", 20., 600, p.ink);
        if let Some(img) = self.preview.as_ref().filter(|_| button.is_none()) {
            if let Some(bitmap) = c.bitmap(img.0, img.1, &img.2) {
                c.fitted(&bitmap, r(22., 66., 440., 104.));
            }
        }
        c.text(r(22., y - 26., 180., 20.), "待办内容", 13., 600, p.muted);
        if !self.manual.get() {
            if let Some(d) = self.detected.borrow().as_ref() {
                let w = (c.measure(&d.badge, 12., 600) + 35.).min(188.);
                let b = r(398. - w, y - 26., w, 21.);
                c.round(b, 7., p.selected);
                c.material("schedule_rounded", b.x + 12., b.mid().1, 13., p.action);
                c.text(
                    r(b.x + 23., b.y, w - 29., b.h),
                    &d.badge,
                    12.,
                    600,
                    p.action,
                );
                c.center(r(400., y - 28., 62., 25.), "忽略识别", 12., 500, p.action);
            }
        }
        let focus = GetFocus();
        for (i, rect) in b.into_iter().enumerate() {
            if rect.w == 0. {
                continue;
            }
            let child = e.children[i];
            let pressed =
                button.is_some_and(|d| d.hwndItem == child && d.itemState & ODS_SELECTED != 0);
            let hot = focus == child;
            let (x, mid) = rect.mid();
            match i + 1 {
                BODY | DATE | TIME => {
                    c.rim(
                        rect,
                        11.,
                        if hot || i == 0 && focus.is_null() {
                            p.accent
                        } else {
                            p.line
                        },
                        1.,
                    );
                    if i == 1 || i == 2 {
                        c.material(
                            if i == 1 {
                                "calendar_today_rounded"
                            } else {
                                "notifications_none_rounded"
                            },
                            rect.x + 22.,
                            mid,
                            17.,
                            p.ink,
                        );
                    }
                }
                SUBMIT => {
                    let active = IsWindowEnabled(child) != 0;
                    c.round(
                        rect,
                        12.,
                        if pressed {
                            0x2452ad
                        } else if active {
                            p.accent
                        } else {
                            p.soft
                        },
                    );
                    c.center(
                        rect,
                        if e.submitting.get() {
                            "正在保存…"
                        } else {
                            "保存待办"
                        },
                        14.,
                        600,
                        if active { 0xffffff } else { p.muted },
                    );
                }
                CLOSE => c.center(rect, "取消", 14., 500, p.action),
                TOMORROW..=MORNING => {
                    let (label, icon, selected) = match i + 1 {
                        TOMORROW => (
                            "明天",
                            "wb_sunny_outlined",
                            day == self.today.add(1).iso() && time != "09:00",
                        ),
                        MONDAY => ("下周一", "next_week_outlined", day == self.monday().iso()),
                        TONIGHT => (
                            "今晚 20:00",
                            "nights_stay_outlined",
                            day == self.today.iso() && time == "20:00",
                        ),
                        _ => (
                            "明早 09:00",
                            "alarm_rounded",
                            day == self.today.add(1).iso() && time == "09:00",
                        ),
                    };
                    c.round(
                        rect,
                        15.,
                        if selected || pressed {
                            p.selected
                        } else {
                            p.soft
                        },
                    );
                    c.rim(rect, 15., if selected { p.action } else { p.line }, 0.95);
                    c.material(
                        icon,
                        rect.x + 17.,
                        mid,
                        14.,
                        if selected { p.action } else { p.muted },
                    );
                    c.text(
                        r(rect.x + 29., rect.y, rect.w - 32., rect.h),
                        label,
                        13.,
                        500,
                        p.ink,
                    );
                }
                LAST if !time.is_empty() => c.icon("close", x, mid, 15., Some(p.muted)),
                _ => {}
            }
            if i >= 3 && hot {
                c.rim(rect, 10., p.action, 0.75);
            }
        }
        let note = e.feedback.get();
        let footer = r(22., b[SUBMIT - 1].y + 3., 267., 42.);
        if note.is_empty() {
            c.text(footer, &e.scope, 12.5, 400, p.muted);
        } else {
            c.label(footer, note, 12.5, 400, p.danger, false, 2);
        }
    }
}
impl Drop for Quick {
    fn drop(&mut self) {
        unsafe {
            if self.dim_main.get() && IsWindow(self.host) != 0 {
                EnableWindow(self.host, 1);
            }
            screen::capture_dialog(self.picker, false);
        }
    }
}
impl Host {
    pub(in super::super) unsafe fn show_quick_todo(
        &self,
        picker: HWND,
        mut text: String,
        png: Option<Vec<u8>>,
    ) {
        if self.locked.get() || self.app.borrow().switching {
            return;
        }
        if self.quick_task.open() {
            if picker.is_null() {
                self.quick_task.recall();
            } else {
                self.capture_problem(picker, "请先完成正在编辑的待办。");
            }
            return;
        }
        if text.is_empty() && png.is_some() {
            text = "截图待办".into();
        }
        self.selection.dismiss_transient(self.hwnd);
        // A new form gets a fresh command ticket even if the previous one
        // was already closed before its last posted command arrived.
        self.quick_task
            .serial
            .set(self.quick_task.serial.get().wrapping_add(1).max(1));
        let Some(quick) = Quick::new(self, picker, png) else {
            self.capture_problem(picker, "图片不可用，请重新选择。");
            return;
        };
        if let Some(editor) = Editor::new(self, text, quick) {
            self.quick_task.editor.replace(Some(editor));
        } else {
            self.capture_problem(picker, "未能打开待办编辑框。");
        }
    }
}

#[test]
fn quick_presets_fit_small_monitors_and_never_repeat_sunday() {
    let sunday = Day::parse("2026-12-27").unwrap();
    let compact = Quick::form_layout(true, sunday, false);
    assert_eq!(compact.fields[MONDAY - 1].w, 0.);
    assert_eq!(compact.fields[TONIGHT - 1].w, 0.);
    assert_eq!(
        compact.fields[MORNING - 1].x,
        compact.fields[TOMORROW - 1].x + compact.fields[TOMORROW - 1].w + 6.
    );
    let work = RECT {
        left: -1280,
        top: -670,
        right: 0,
        bottom: 0,
    };
    let s = compact.fit(2., work);
    assert!(compact.height * s < 670. && compact.width * s < 1280.);
    let full = Quick::form_layout(false, sunday.add(1), true);
    assert!(full.fields[TOMORROW - 1..MORNING].iter().all(|b| b.w > 0.));
    assert_eq!(full.fit(1.5, work), 1.5);
}
#[test]
fn quick_attachment_is_independent_of_the_main_pending_image() {
    let dir = std::env::temp_dir().join(format!("mori-quick-png-{}", draft::id().unwrap()));
    let fixture = |r: u8| {
        let mut data = vec![];
        let mut png = png::Encoder::new(&mut data, 400, 200);
        png.set_color(png::ColorType::Rgb);
        let mut pixels = vec![245u8; 400 * 200 * 3];
        for y in 0..200 {
            for x in 0..400 {
                let i = (y * 400 + x) * 3;
                let edge = match (x, y) {
                    (254..=360, 112..=114 | 150..=152) | (254..=256 | 358..=360, 112..=152) => true,
                    _ => false,
                };
                let line = x > 28 && x < 350 && (y < 45 && x < 160 || y > 70) && (y + 10) % 28 < 6;
                if edge {
                    pixels[i..i + 3].copy_from_slice(&[r, 58, 78]);
                } else if line {
                    pixels[i..i + 3].copy_from_slice(&[57, 79, 108]);
                }
            }
        }
        png.write_header()
            .unwrap()
            .write_image_data(&pixels)
            .unwrap();
        data
    };
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let window = create(dir.clone()).unwrap();
            let h = &*window.0;
            super::super::tests::receipt(h);
            h.app.borrow_mut().theme = Theme::Light;
            let imported = "明天下午 3 点 整理周报";
            h.show_quick_todo(null_mut(), imported.into(), None);
            // Disabling selection translation cannot discard a task draft.
            h.selection.dismiss();
            assert!(h.quick_task.open());
            {
                let live = h.quick_task.editor.borrow();
                let form = live.as_ref().unwrap();
                let q = &form.quick;
                let d = q.draft(form, read(form.children[0])).unwrap();
                assert_eq!((d.title.as_str(), d.minute), (imported, -1));
                SetWindowTextW(form.children[0], wide("明天下午 3 点 发送周报").as_ptr());
                let body = form.children[0];
                SendMessageW(body, EM_SETSEL, 1, 3);
                h.quick_task.apply_theme(true);
                h.quick_task.fit_display();
                assert!(form.quick.dark.get());
                assert_eq!(
                    SendMessageW(body, windows_sys::Win32::UI::Controls::EM_GETSEL, 0, 0),
                    1 | (3 << 16)
                );
                capture_form(form, "quick-task-dark.png");
                h.quick_task.apply_theme(false);
                let d = q.draft(form, read(form.children[0])).unwrap();
                assert_eq!((d.title.as_str(), d.minute), ("发送周报", 900));
                capture_form(form, "quick-task-reminder.png");
                SendMessageW(form.children[TIME - 1], WM_LBUTTONDOWN, 0, 0);
                assert!(q.choosing());
                capture_form(form, "quick-task-time.png");
                let click = |x: f32, y: f32| {
                    let scale = form.scale.get();
                    let lp = (((y * scale).round() as isize) << 16) | (x * scale).round() as isize;
                    SendMessageW(form.hwnd, WM_LBUTTONDOWN, 0, lp);
                    SendMessageW(form.hwnd, WM_LBUTTONUP, 0, lp);
                };
                click(242., 89.);
                click(338., 184.);
                assert!(!q.choosing());
                assert_eq!(read(form.children[0]), "发送周报");
                assert_eq!(q.when(form).1, "12:15");
                SendMessageW(form.children[DATE - 1], WM_LBUTTONDOWN, 0, 0);
                capture_form(form, "quick-task-date.png");
                click(260., 46.);
                SetWindowTextW(form.children[DATE - 1], wide("2027-02-29").as_ptr());
                assert_eq!(IsWindowEnabled(form.children[SUBMIT - 1]), 0);
                SendMessageW(form.children[DATE - 1], WM_KEYDOWN, VK_ESCAPE as usize, 0);
                assert_eq!(q.when(form).0, h.app.borrow().today.add(1).iso());
                let day_choice = if q.monday() == q.today.add(1) {
                    TOMORROW - 1
                } else {
                    MONDAY - 1
                };
                assert!(!form.children[day_choice].is_null());
                SendMessageW(form.children[day_choice], BM_CLICK, 0, 0);
                let expected = if q.monday() == q.today.add(1) {
                    q.today
                } else {
                    q.monday()
                };
                assert_eq!(q.when(form), (expected.iso(), "12:15".into()));
                SendMessageW(form.children[DATE - 1], WM_LBUTTONDOWN, 0, 0);
                let first = Day { day: 1, ..expected };
                let x = 74. + (first.weekday() - 1) as f32 * 56.;
                click(x, 122.);
                assert!(!q.choosing());
                assert_eq!(q.when(form), (first.iso(), "12:15".into()));
            }
            let ticket = h.quick_task.serial.get();
            h.toggle_launcher();
            assert!(!h.launcher.current().is_null());
            h.toggle_launcher();
            h.show_quick_todo(null_mut(), "另一条待办".into(), None);
            assert!(h.quick_task.accepts(ticket as usize));
            {
                let live = h.quick_task.editor.borrow();
                let form = live.as_ref().unwrap();
                assert_eq!(read(form.children[0]), "发送周报");
                assert_eq!(form.quick.when(form).1, "12:15");
            }
            h.form_command(CLOSE);
            let prior = Quick::new(h, null_mut(), Some(fixture(128)))
                .unwrap()
                .photo
                .clone()
                .unwrap();
            let key = prior.meta.id.clone();
            h.app.borrow_mut().staged.push(prior.into());
            let bytes = fixture(245);
            h.show_quick_todo(null_mut(), String::new(), Some(bytes.clone()));
            let when;
            {
                let live = h.quick_task.editor.borrow();
                let form = live.as_ref().unwrap();
                assert_eq!(read(form.children[0]), "截图待办");
                capture_form(form, "capture-quick-todo.png");
                SendMessageW(form.children[MORNING - 1], BM_CLICK, 0, 0);
                SetWindowTextW(form.children[0], wide("明晚确认交付范围").as_ptr());
                when = form.quick.when(form);
                assert_eq!(when.1, "09:00");
                assert_eq!(when.0, h.app.borrow().today.add(1).iso());
            }
            let button = h.quick_task.editor.borrow().as_ref().unwrap().children[SUBMIT - 1];
            SendMessageW(button, BM_CLICK, 0, 0);
            let mut message = zeroed();
            assert_ne!(PeekMessageW(&mut message, h.hwnd, FORM, FORM, PM_REMOVE), 0);
            DispatchMessageW(&message);
            assert!(h.app.borrow().busy);
            super::super::tests::receipt(h);
            let a = h.app.borrow();
            assert!(!h.quick_task.open());
            assert_eq!(a.staged.first().unwrap().meta.id, key);
            let row = a
                .items
                .iter()
                .find(|t| t.text == "明晚确认交付范围")
                .unwrap();
            assert_eq!((row.day.iso(), row.minute), (when.0, 540));
            assert_eq!(
                row.image.as_ref().unwrap().sha,
                store::digest(&bytes).unwrap()
            );
        }
        CoUninitialize();
    }
    std::fs::remove_dir_all(dir).unwrap();
}
