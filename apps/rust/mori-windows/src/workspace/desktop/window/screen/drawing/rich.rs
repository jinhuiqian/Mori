//! A RichEdit exists only while a text annotation is being edited. Store
//! native UTF-16 runs on the mark, never RTF, embedded objects or handles.
use super::*;
use windows::Win32::{
    Foundation::COLORREF,
    Graphics::{Direct2D::Common::D2D_POINT_2F, DirectWrite::*},
    UI::Controls::RichEdit::*,
};
use windows_sys::Win32::System::LibraryLoader::{LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Run {
    start: u16,
    end: u16,
    ink: u32,
    font: u8,
}
#[test]
fn selected_styles_survive_editing_and_match_export_pixels() {
    unsafe {
        let parent = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            wide("STATIC").as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            640,
            360,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        );
        assert!(!parent.is_null());
        let area = Rect {
            left: 0,
            top: 0,
            right: 640,
            bottom: 360,
        };
        let point = Point { x: 200, y: 80 };
        let mut editor = Editor::default();
        editor.press(7);
        assert!(editor.begin(parent, point, area, 1.));
        assert!(editor.rich.is_some());
        assert_eq!(editor.current.as_ref().unwrap().points[0].x, point.x);
        let mut scratch = Buffer::alloc(260, 48).unwrap();
        for (n, px) in scratch.pixels().chunks_exact_mut(4).enumerate() {
            px.copy_from_slice(if n % 260 < 130 {
                &[218, 244, 248, 255]
            } else {
                &[243, 224, 197, 255]
            });
        }
        SetWindowTextW(editor.edit, wide("文字 Aa").as_ptr());
        SendMessageW(
            editor.edit,
            WM_PRINTCLIENT,
            scratch.dc as usize,
            PRF_CLIENT as isize,
        );
        scratch.fixture_frame("text-edit.png");
        let pixel = |x: usize| 4 * (260 * 12 + x);
        assert_eq!(
            &scratch.pixels()[pixel(240)..pixel(240) + 3],
            &[243, 224, 197]
        );
        assert!(scratch
            .pixels()
            .chunks_exact(4)
            .any(|p| p[2] > 220 && p[1] < 170));
        SetWindowTextW(editor.edit, wide("红色\r\nBLUE😀尾").as_ptr());
        select(editor.edit, 3, 9);
        // Use the current blue swatch, independent of palette ordering.
        let blue = (19..=24)
            .find(|&i| editor.tooltip(i).as_deref() == Some("蓝色"))
            .unwrap();
        let (x, y) = editor.element(blue).unwrap().mid();
        assert_eq!(editor.hit(x, y), Some(blue));
        editor.press(blue);
        let slider = editor.element(SLIDER).expect("text size slider");
        let x = slider.x + 12. + (slider.w - 24.) * (31. - 12.) / 84.;
        assert_eq!(editor.hit(x, slider.mid().1), Some(SLIDER));
        editor.start_slider(x);
        editor.end_slider();
        assert_eq!(editor.font(), 31);
        assert_eq!(display_font(editor.edit), Some(31));
        select(editor.edit, 0, 9);
        assert_eq!(editor.legend(false).as_deref(), Some("字号 · 混合"));
        select(editor.edit, 0, 2);
        assert_eq!(editor.legend(false).as_deref(), Some("字号 · 29 px"));
        select(editor.edit, 9, 9);
        assert_eq!(editor.legend(true).as_deref(), Some("混合"));
        let mut range = CHARRANGE::default();
        SendMessageW(editor.edit, EM_EXGETSEL, 0, &mut range as *mut _ as isize);
        assert_eq!((range.cpMin, range.cpMax), (9, 9));
        editor.fit_text(area);
        editor.finish_text(true);
        let first = editor.done[0].clone();
        assert_eq!(first.text, "红色\nBLUE😀尾");
        let at = |m: &Mark, n: u16| {
            m.runs
                .iter()
                .find(|s| s.start <= n && n < s.end)
                .map(|r| (r.ink, r.font))
        };
        assert_eq!(at(&first, 0), Some((COLORS[0], 29)), "{:?}", first.runs);
        assert_eq!(at(&first, 3), Some((0x60a5fa, 31)));
        assert_eq!(at(&first, 8), Some((0x60a5fa, 31)));
        assert_eq!(at(&first, 9), Some((COLORS[0], 29)));
        let mut raw = Buffer::alloc(640, 360).unwrap();
        raw.pixels().fill(255);
        let out = editor
            .render(area, 640, &mut raw)
            .unwrap()
            .snapshot()
            .unwrap();
        assert!(out.chunks_exact(4).any(|p| p[2] > 200 && p[0] < 110));
        assert!(out.chunks_exact(4).any(|p| p[0] > 210 && p[2] < 130));
        let anchor = Point {
            x: first.points[0].x + 6,
            y: first.points[0].y + 6,
        };
        assert!(editor.rewrite(parent, anchor, area, 1.));
        select(editor.edit, 0, 2);
        let b = editor.current.as_ref().unwrap().bounds();
        let grip = Point { x: b.right, y: b.bottom };
        let end = Point { x: grip.x + 130, y: grip.y + (b.bottom - b.top) / 2 };
        assert!(editor.start_resize(grip));
        editor.update(end, area);
        editor.finish();
        SendMessageW(editor.edit, EM_EXGETSEL, 0, &mut range as *mut _ as isize);
        assert_eq!((range.cpMin, range.cpMax), (0, 2));
        editor.finish_text(true);
        let scaled = &editor.done[0];
        assert_eq!(scaled.points[0], first.points[0]);
        assert_eq!(scaled.extent.w, first.extent.w + 130);
        assert_eq!(scaled.text, first.text);
        assert!(at(scaled, 0).unwrap().1 > 40);
        assert!(at(scaled, 3).unwrap().1 > at(scaled, 0).unwrap().1);
        assert_eq!(at(scaled, 3).unwrap().0, 0x60a5fa);
        editor.press(11);
        assert!(editor.rewrite(parent, anchor, area, 1.));
        let grip = Point { x: b.right, y: (b.bottom + b.top) / 2 };
        assert!(editor.start_resize(grip));
        editor.update(Point { x: b.left + 70, y: grip.y }, area);
        editor.finish();
        editor.finish_text(true);
        assert_eq!(editor.done[0].extent.w, 70);
        assert!(editor.done[0].extent.h > first.extent.h);
        assert_eq!(editor.done[0].runs, first.runs);
        editor.press(11);
        assert_eq!(editor.done[0].bounds(), first.bounds());
        assert!(editor.rewrite(parent, anchor, area, 1.));
        select(editor.edit, 0, 2);
        editor.press(23);
        editor.finish_text(true);
        assert_eq!(at(&editor.done[0], 0), Some((COLORS[4], 29)));
        assert_eq!(at(&editor.done[0], 9), Some((COLORS[0], 29)));
        editor.press(11);
        assert_eq!(editor.done[0].runs, first.runs);
        assert!(editor.rewrite(parent, anchor, area, 1.));
        select(editor.edit, 5, 5);
        editor.press(blue);
        editor.finish_text(true);
        assert!(editor.done[0].runs.iter().all(|r| r.ink == 0x60a5fa));
        assert_eq!(at(&editor.done[0], 3), Some((0x60a5fa, 31)));
        DestroyWindow(parent);
    }
}
impl Mark {
    pub(super) fn restyle(&mut self, ink: Option<u32>, size: Option<u8>) -> bool {
        let mut changed = false;
        if let Some(rgb) = ink {
            changed |= self.ink != rgb;
            self.ink = rgb;
        }
        if let Some(font) = size {
            changed |= self.font != font;
            self.font = font;
        }
        for span in &mut self.runs {
            let old = *span;
            if let Some(v) = ink {
                span.ink = v
            }
            if let Some(v) = size {
                span.font = v
            }
            changed |= old != *span;
        }
        if self
            .runs
            .iter()
            .all(|r| r.ink == self.ink && r.font == self.font)
        {
            self.runs.clear()
        }
        changed
    }
}
pub(in super::super) struct Library(HMODULE);
impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            FreeLibrary(self.0);
        }
    }
}
impl Library {
    pub(in super::super) unsafe fn load() -> Option<Self> {
        let h = LoadLibraryExW(
            windows_sys::core::w!("msftedit.dll"),
            null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if h.is_null() {
            None
        } else {
            Some(Self(h))
        }
    }
}

unsafe fn select(w: HWND, start: usize, end: usize) {
    let range = CHARRANGE {
        cpMin: start as i32,
        cpMax: end as i32,
    };
    SendMessageW(w, EM_EXSETSEL, 0, &range as *const _ as isize);
}
unsafe fn set(w: HWND, scope: u32, ink: Option<u32>, size: Option<u8>) {
    let mut fmt = CHARFORMATW::default();
    fmt.cbSize = size_of::<CHARFORMATW>() as u32;
    if let Some(v) = ink {
        fmt.dwMask.0 |= CFM_COLOR.0;
        fmt.crTextColor = COLORREF(bgr(v));
    }
    if let Some(v) = size {
        fmt.dwMask.0 |= CFM_SIZE.0;
        let dpi = GetDpiForWindow(w).max(1) as i32;
        fmt.yHeight = (v as i32 * 1440 + dpi / 2) / dpi;
    }
    SendMessageW(
        w,
        EM_SETCHARFORMAT,
        scope as usize,
        &fmt as *const _ as isize,
    );
}
pub(super) unsafe fn initialize(w: HWND, m: &Mark) {
    SendMessageW(w, EM_EXLIMITTEXT, 0, TEXT_LIMIT as isize);
    SendMessageW(
        w,
        EM_SETEVENTMASK,
        0,
        (ENM_CHANGE | ENM_REQUESTRESIZE) as isize,
    );

    // Keep the same text origin as the final DirectWrite annotation.
    SendMessageW(w, windows_sys::Win32::UI::Controls::EM_SETMARGINS, 3, 0);
    set(w, SCF_DEFAULT, Some(m.ink), Some(m.font));
    let raw = wide(&m.text.replace('\n', "\r"));
    if !m.text.is_empty() {
        SendMessageW(w, EM_REPLACESEL, 0, raw.as_ptr() as isize);
        for style in &m.runs {
            select(w, style.start.into(), style.end.into());
            set(w, SCF_SELECTION, Some(style.ink), Some(style.font));
        }
        // Editing restarts from the visible origin of the exported mark.
        // Selecting the end here scrolls wrapped captions before hit-testing.
        select(w, 0, 0);
        let origin = POINT { x: 0, y: 0 };
        SendMessageW(w, EM_SETSCROLLPOS, 0, &origin as *const _ as isize);
    }
    SendMessageW(
        w,
        windows_sys::Win32::UI::Controls::EM_EMPTYUNDOBUFFER,
        0,
        0,
    );
}
/// Read the displayed font size without moving the selection. A collapsed
/// caret means the toolbar applies to the entire annotation. Zero denotes
/// a mixture of sizes, None an unavailable native text interface.
pub(super) unsafe fn display_font(w: HWND) -> Option<u8> {
    use windows::core::{IUnknown, Interface};
    let mut range = CHARRANGE::default();
    SendMessageW(w, EM_EXGETSEL, 0, &mut range as *mut _ as isize);
    let dpi = GetDpiForWindow(w).max(1);
    if range.cpMax > range.cpMin {
        let mut fmt = CHARFORMATW::default();
        fmt.cbSize = size_of::<CHARFORMATW>() as u32;
        let mask = SendMessageW(
            w,
            EM_GETCHARFORMAT,
            SCF_SELECTION as usize,
            &mut fmt as *mut _ as isize,
        ) as u32;
        return Some(if mask & CFM_SIZE.0 == 0 {
            0
        } else {
            ((fmt.yHeight as i64 * dpi as i64 + 720) / 1440).clamp(12, 96) as u8
        });
    }
    let mut raw = std::ptr::null_mut::<std::ffi::c_void>();
    if SendMessageW(w, EM_GETOLEINTERFACE, 0, &mut raw as *mut _ as isize) == 0 || raw.is_null() {
        return None;
    }
    let doc = IUnknown::from_raw(raw).cast::<ITextDocument>().ok()?;
    let length = doc
        .Range(0, 0)
        .ok()?
        .GetStoryLength()
        .ok()?
        .saturating_sub(1);
    if length <= 0 {
        return None;
    }
    let points = doc.Range(0, length).ok()?.GetFont().ok()?.GetSize().ok()?;
    if points == tomUndefined.0 as f32 {
        Some(0)
    } else if points > 0. {
        Some((points * dpi as f32 / 72.).round().clamp(12., 96.) as u8)
    } else {
        None
    }
}
impl Mark {
    pub(super) fn mixed_font(&self) -> bool {
        self.runs
            .first()
            .is_some_and(|first| self.runs.iter().any(|span| span.font != first.font))
    }
}
pub(super) unsafe fn apply(w: HWND, ink: Option<u32>, font: Option<u8>) {
    let mut range = CHARRANGE::default();
    SendMessageW(w, EM_EXGETSEL, 0, &mut range as *mut _ as isize);
    if range.cpMax > range.cpMin {
        set(w, SCF_SELECTION, ink, font);
    } else {
        set(w, SCF_ALL, ink, font);
        set(w, SCF_DEFAULT, ink, font);
        set(w, SCF_SELECTION, ink, font);
    }
    PostMessageW(GetParent(w), FIT_TEXT, w as usize, 0);
}

// Query uniform ranges in one message and subdivide
// mixed ones on scalar boundaries, including when an edit was undone.
unsafe fn collect(w: HWND, dpi: u32, units: &[u16], start: usize, end: usize, runs: &mut Vec<Run>) {
    if end <= start {
        return;
    }
    select(w, start, end);
    let mut fmt = CHARFORMATW::default();
    fmt.cbSize = size_of::<CHARFORMATW>() as u32;
    let mask = SendMessageW(
        w,
        EM_GETCHARFORMAT,
        SCF_SELECTION as usize,
        &mut fmt as *mut _ as isize,
    ) as u32;
    let fields = CFM_SIZE.0 | CFM_COLOR.0;
    if mask & fields != fields && end - start > 1 {
        let mut mid = start + (end - start) / 2;
        if (0xdc00..=0xdfff).contains(&units[mid]) {
            mid += 1
        }
        if mid < end {
            collect(w, dpi, units, start, mid, runs);
            collect(w, dpi, units, mid, end, runs);
            return;
        }
    }
    let font = ((fmt.yHeight as i64 * dpi as i64 + 720) / 1440).clamp(12, 96) as u8;
    let ink = bgr(fmt.crTextColor.0) & 0xffffff;
    if let Some(prev) = runs.last_mut().filter(|r| r.font == font && r.ink == ink) {
        prev.end = end as u16;
    } else {
        runs.push(Run {
            start: start as u16,
            end: end as u16,
            font,
            ink,
        })
    }
}
pub(super) unsafe fn commit(w: HWND, m: &mut Mark) {
    let mut units = vec![0u16; TEXT_LIMIT + 1];
    let get = GETTEXTEX {
        cb: (units.len() * 2) as u32,
        codepage: 1200,
        ..Default::default()
    };
    let n = SendMessageW(
        w,
        EM_GETTEXTEX,
        &get as *const _ as usize,
        units.as_mut_ptr() as isize,
    );
    units.truncate(n.clamp(0, TEXT_LIMIT as isize) as usize);
    m.text = String::from_utf16_lossy(&units).replace('\r', "\n");
    SendMessageW(w, WM_SETREDRAW, 0, 0);
    m.runs.clear();
    collect(
        w,
        GetDpiForWindow(w).max(1),
        &units,
        0,
        units.len(),
        &mut m.runs,
    );
    if m.runs.len() == 1 {
        let style = m.runs[0];
        m.ink = style.ink;
        m.font = style.font;
        m.runs.clear();
    }
}
thread_local! {static SIZE_REQUEST:Cell<(HWND,i32)>=const{Cell::new((null_mut(),0))};}
pub(super) unsafe fn measured_height(w: HWND) -> Option<i32> {
    SIZE_REQUEST.set((w, 0));
    SendMessageW(w, EM_REQUESTRESIZE, 0, 0);
    let (_, height) = SIZE_REQUEST.replace((null_mut(), 0));
    (height > 0).then_some(height + 10)
}
pub(in super::super::super) unsafe fn resize_notice(lp: isize) -> bool {
    let w = SIZE_REQUEST.get().0;
    if w.is_null() || lp == 0 {
        return false;
    }
    let notice = &*(lp as *const REQRESIZE);
    if notice.nmhdr.hwndFrom.0 != w || notice.nmhdr.code != EN_REQUESTRESIZE {
        return false;
    }
    SIZE_REQUEST.set((
        w,
        notice
            .rc
            .bottom
            .saturating_sub(notice.rc.top)
            .clamp(0, 1 << 22),
    ));
    true
}
pub(super) unsafe fn paste(w: HWND) {
    const UNICODE_TEXT: usize = 13;
    SendMessageW(w, EM_PASTESPECIAL, UNICODE_TEXT, 0);
}
pub(super) fn scale_runs(m: &mut Mark, from: u8) {
    for span in &mut m.runs {
        span.font = (span.font as f32 * m.font as f32 / from as f32)
            .round().clamp(12., 96.) as u8;
    }
}

// Preview at native zoom. Only rewrite formatting once on release, never
// allocate a text buffer or walk the style runs on each pointer move.
pub(super) unsafe fn zoom(w: HWND, font: u8, from: u8) {
    SendMessageW(w, EM_SETZOOM, font as usize, from as isize);
}
pub(super) unsafe fn finish_zoom(w: HWND, m: &mut Mark, from: u8) {
    let target = m.font;
    if target == from {
        zoom(w, 1, 1);
        return;
    }
    let mut range = CHARRANGE::default();
    SendMessageW(w, EM_EXGETSEL, 0, &mut range as *mut _ as isize);
    SendMessageW(w, WM_SETREDRAW, 0, 0);
    zoom(w, 1, 1);
    commit(w, m);
    m.font = target;
    scale_runs(m, from);
    set(w, SCF_DEFAULT, None, Some(target));
    if m.runs.is_empty() {
        set(w, SCF_ALL, None, Some(target));
    } else {
        for span in &m.runs {
            select(w, span.start.into(), span.end.into());
            set(w, SCF_SELECTION, None, Some(span.font));
        }
    }
    SendMessageW(w, EM_EXSETSEL, 0, &range as *const _ as isize);
    SendMessageW(w, WM_SETREDRAW, 1, 0);
    InvalidateRect(w, null(), 0);
}

fn layout(c: &Canvas, mark: &Mark, width: i32) -> Option<IDWriteTextLayout> {
    unsafe {
        let fmt = c
            .write
            .CreateTextFormat(
                windows::core::w!("Microsoft YaHei UI"),
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                mark.font as f32,
                windows::core::w!("zh-CN"),
            )
            .ok()?;
        let units = mark.text.encode_utf16().collect::<Vec<_>>();
        let layout = c
            .write
            .CreateTextLayout(&units, &fmt, width.max(1) as f32, mark.extent.h.max(1) as f32)
            .ok()?;
        for run in &mark.runs {
            let range = DWRITE_TEXT_RANGE {
                startPosition: run.start as u32,
                length: (run.end - run.start) as u32,
            };
            layout.SetFontSize(run.font as f32, range).ok()?;
        }
        Some(layout)
    }
}
pub(super) fn metrics(c: &Canvas, mark: &Mark, width: i32) -> Option<(i32, i32)> {
    let mut metrics = DWRITE_TEXT_METRICS::default();
    unsafe { layout(c, mark, width)?.GetMetrics(&mut metrics).ok()?; }
    Some((
        metrics.widthIncludingTrailingWhitespace.ceil() as i32,
        metrics.height.ceil() as i32 + 2,
    ))
}
pub(super) fn draw(c: &Canvas, mark: &Mark, b: R) -> Option<()> {
    use crate::graphics::color;
    use windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_NO_SNAP;
    unsafe {
        let layout = layout(c, mark, mark.extent.w)?;
        let mut brushes = std::collections::HashMap::new();
        for run in &mark.runs {
            let range = DWRITE_TEXT_RANGE {
                startPosition: run.start as u32,
                length: (run.end - run.start) as u32,
            };
            if run.ink != mark.ink {
                let brush = brushes.entry(run.ink).or_insert_with(|| {
                    c.target
                        .CreateSolidColorBrush(&color(run.ink, 1.), None)
                        .ok()
                });
                layout.SetDrawingEffect(brush.as_ref()?, range).ok()?;
            }
        }
        c.brush.SetColor(&color(mark.ink, 1.));
        c.target.DrawTextLayout(
            D2D_POINT_2F { x: b.x, y: b.y },
            &layout,
            &c.brush,
            D2D1_DRAW_TEXT_OPTIONS_NO_SNAP,
        );
    }
    Some(())
}
