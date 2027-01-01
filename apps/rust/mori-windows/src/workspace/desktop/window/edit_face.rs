//! Only replace the *paint* of short, unscrolled workspace fields. Windows
//! still owns IME, grapheme navigation, line breaking, undo and UIA. Glyph
//! advances from the same DirectWrite layout drive pointer and caret edges.
use super::*;
use windows_sys::Win32::UI::Controls::{
    EM_CHARFROMPOS, EM_GETFIRSTVISIBLELINE, EM_GETLINECOUNT, EM_GETRECT, EM_GETSEL, EM_LINEINDEX,
    EM_LINELENGTH, EM_POSFROMCHAR,
};

#[derive(Copy, Clone, PartialEq)]
struct Style {
    dpi: f32,
    size: f32,
    width: i32,
    height: i32,
}
struct Line {
    start: usize,
    end: usize,
    y: i32,
    stops: [i32; 65],
}
impl Line {
    fn x(&self, offset: usize) -> Option<i32> {
        if !(self.start..=self.end).contains(&offset) {
            return None;
        }
        self.stops
            .get(offset - self.start)
            .copied()
            .filter(|v| *v >= 0)
    }
}
pub(super) struct FieldInk {
    pub bg: u32,
    pub text: u32,
    pub accent: u32,
    pub mono: bool,
    pub hint: Option<(&'static str, u32)>,
}
#[derive(Default)]
pub(super) struct Face {
    style: Cell<Option<Style>>,
    canvas: RefCell<Option<Canvas>>,
    rows: RefCell<Vec<Line>>,
}

impl Face {
    pub(super) fn reset(&self) {
        self.style.set(None);
        if let Ok(mut c) = self.canvas.try_borrow_mut() {
            *c = None;
        }
        self.changed();
    }
    pub(super) fn changed(&self) {
        if let Ok(mut rows) = self.rows.try_borrow_mut() {
            rows.clear();
        }
    }
    pub(super) fn configure(&self, dpi: f32, size: f32, width: i32, height: i32) {
        let next = Style {
            dpi,
            size,
            width,
            height,
        };
        if self.style.get() != Some(next) {
            self.reset();
            if width > 0 && height > 0 && i64::from(width) * i64::from(height) <= 1_000_000 {
                self.style.set(Some(next));
            }
        }
    }
    pub(super) unsafe fn pointer(&self, w: HWND, lp: isize) -> isize {
        let Some(style) = self.style.get() else {
            return lp;
        };
        let x = lp as i16 as i32;
        let y = (lp >> 16) as i16 as i32;
        if x < 0 || x >= style.width || y < 0 || y >= style.height {
            return lp;
        }
        let Ok(rows) = self.rows.try_borrow() else {
            return lp;
        };
        if rows.is_empty() || SendMessageW(w, EM_GETFIRSTVISIBLELINE, 0, 0) != 0 {
            return lp;
        }
        let native = SendMessageW(w, EM_CHARFROMPOS, 0, lp) as u32;
        let Some(line) = rows.get((native >> 16) as usize) else {
            return lp;
        };
        let Some((index, _)) = line.stops[..=line.end - line.start]
            .iter()
            .enumerate()
            .filter(|(_, v)| **v >= 0)
            .min_by_key(|(_, v)| (**v - x).abs())
        else {
            return lp;
        };
        let at = line.start + index;
        let mapped = if at == line.end {
            style.width - 1
        } else {
            SendMessageW(w, EM_POSFROMCHAR, at, 0) as i16 as i32
        };
        if mapped < 0 || mapped >= style.width {
            return lp;
        }
        (lp & !0xffff) | mapped as isize
    }
    pub(super) unsafe fn align(&self, w: HWND) {
        if GetFocus() != w || self.style.get().is_none() {
            return;
        }
        let Ok(rows) = self.rows.try_borrow() else {
            return;
        };
        if rows.is_empty() || SendMessageW(w, EM_GETFIRSTVISIBLELINE, 0, 0) != 0 {
            return;
        }
        let sel = SendMessageW(w, EM_GETSEL, 0, 0) as u32;
        if sel >> 16 != sel & 0xffff {
            return;
        }
        let index = (sel >> 16) as usize;
        let Some(x) = rows.iter().rev().find_map(|l| l.x(index)) else {
            return;
        };
        let mut point = POINT { x: 0, y: 0 };
        if GetCaretPos(&mut point) != 0 && point.x != x {
            SetCaretPos(x, point.y);
        }
    }
    pub(super) unsafe fn forward(
        &self,
        host: &Host,
        w: HWND,
        msg: u32,
        wp: usize,
        lp: isize,
    ) -> isize {
        self.forward_input(w, msg, wp, lp, host.composing.get())
    }
    pub(super) unsafe fn forward_input(
        &self,
        w: HWND,
        msg: u32,
        wp: usize,
        lp: isize,
        composing: bool,
    ) -> isize {
        let pointer = matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK)
            || msg == WM_MOUSEMOVE && wp & 1 != 0;
        let pos = if pointer && !composing {
            self.pointer(w, lp)
        } else {
            lp
        };
        let result = DefSubclassProc(w, msg, wp, pos);
        if pointer
            || matches!(
                msg,
                WM_KEYDOWN | WM_SETFOCUS | WM_KILLFOCUS | EM_SETSEL | WM_VSCROLL | WM_MOUSEWHEEL
            )
        {
            self.align(w);
            InvalidateRect(w, null(), 0);
        }
        result
    }
    pub(super) unsafe fn paint(&self, host: &Host, w: HWND, print: Option<HDC>) -> bool {
        if host.locked.get() || host.composing.get() {
            self.changed();
            return false;
        }
        let palette = Colors::new(host.dark.get());
        let label = w == host.tag.window.get();
        let excerpt = w != host.edit && !label;
        let mono = if label {
            false
        } else if excerpt {
            host.excerpt.monospace()
        } else {
            host.mono.get()
        };
        let bg = if label {
            palette.paper
        } else if excerpt {
            host.excerpt.background(palette)
        } else {
            host.edit_tint.get().unwrap_or(palette.paper)
        };
        let hint = if label {
            Some((
                "新标签",
                crate::graphics::blend(palette.paper, palette.muted, 0.72),
            ))
        } else if excerpt {
            None
        } else {
            host.edit_hint.get().map(|text| (text, palette.muted))
        };
        self.paint_input(
            w,
            print,
            FieldInk {
                bg,
                text: palette.ink,
                accent: palette.accent,
                mono,
                hint,
            },
        )
    }
    pub(super) unsafe fn paint_input(&self, w: HWND, print: Option<HDC>, ink: FieldInk) -> bool {
        let Some(style) = self.style.get() else {
            return false;
        };
        self.changed();
        if GetWindowLongW(w, GWL_STYLE) & ES_PASSWORD != 0
            || SendMessageW(w, EM_GETFIRSTVISIBLELINE, 0, 0) != 0
        {
            return false;
        }
        let len = GetWindowTextLengthW(w);
        let lines = SendMessageW(w, EM_GETLINECOUNT, 0, 0);
        if !(0..=512).contains(&len) || !(1..=8).contains(&lines) {
            return false;
        }
        let mut bounds: RECT = zeroed();
        SendMessageW(w, EM_GETRECT, 0, &mut bounds as *mut _ as isize);
        if bounds.left < 0 || bounds.right <= bounds.left || bounds.bottom <= bounds.top {
            return false;
        }
        let mut utf = zeroize::Zeroizing::new(vec![0u16; len as usize + 1]);
        if GetWindowTextW(w, utf.as_mut_ptr(), len + 1) != len {
            return false;
        }
        let Ok(mut buffer) = self.canvas.try_borrow_mut() else {
            return false;
        };
        if buffer.is_none() {
            *buffer = Canvas::new(style.width, style.height, style.dpi, &font_root()).ok();
        }
        let Some(c) = buffer.as_mut() else {
            return false;
        };
        let mut rows = Vec::with_capacity(lines as usize);
        let mut layouts = Vec::with_capacity(lines as usize);
        let sel = SendMessageW(w, EM_GETSEL, 0, 0) as u32;
        let (a, b) = ((sel & 0xffff) as usize, (sel >> 16) as usize);
        let focus = GetFocus() == w;
        let dpi = style.dpi;
        let mono = ink.mono;
        let left = bounds.left;
        let width = (bounds.right.min(style.width) - left) as f32 / dpi;
        let mut line_h = (style.size * 1.36 * dpi).round() as i32;
        let mut y = bounds.top;
        let ok = (|| {
            for n in 0..lines as usize {
                let start = SendMessageW(w, EM_LINEINDEX, n, 0) as usize;
                if start > len as usize {
                    return None;
                }
                let count = SendMessageW(w, EM_LINELENGTH, start, 0) as usize;
                if count > 64 || start + count > len as usize {
                    return None;
                }
                let slice = utf.get(start..start + count)?;
                if slice.contains(&9) {
                    return None;
                }
                let text = zeroize::Zeroizing::new(String::from_utf16(slice).ok()?);
                let pos = SendMessageW(w, EM_POSFROMCHAR, start, 0);
                if pos != -1 {
                    if pos as i16 as i32 != left {
                        return None;
                    }
                    let actual = (pos >> 16) as i16 as i32;
                    if n == 1 {
                        line_h = actual - bounds.top;
                    }
                    y = actual;
                }
                if y < 0 || line_h <= 0 || y >= style.height {
                    return None;
                }
                let field = r(0., 0., width, line_h as f32 / dpi);
                let mut stops = c.field_stops(field, &text, style.size, mono)?;
                for x in &mut stops {
                    if *x >= 0 {
                        *x += left;
                    }
                }
                let line = Line {
                    start,
                    end: start + count,
                    y,
                    stops,
                };
                for at in [a, b] {
                    if focus && (start..=line.end).contains(&at) && line.x(at).is_none() {
                        return None;
                    }
                }
                rows.push(line);
                layouts.push(text);
                y += line_h;
            }
            Some(())
        })()
        .is_some();
        if !ok {
            c.clear_cache();
            return false;
        }
        c.start(ink.bg);
        for (line, text) in rows.iter().zip(&layouts) {
            let area = r(
                left as f32 / dpi,
                line.y as f32 / dpi,
                width,
                line_h as f32 / dpi,
            );
            if focus && a < b && a <= line.end && b > line.start {
                let x = line.x(a.max(line.start)).unwrap_or(left);
                let right = line.x(b.min(line.end)).unwrap_or(x);
                if right > x {
                    c.round_a(
                        r(x as f32 / dpi, area.y, (right - x) as f32 / dpi, area.h),
                        0.,
                        ink.accent,
                        0.22,
                    );
                }
            }
            if len == 0 {
                if let Some((hint, color)) = ink.hint {
                    c.text(area, hint, style.size, 400, color);
                }
            } else {
                c.preview_line(area, text, style.size, ink.text, mono);
            }
        }
        let complete = c.finish();
        // Do not retain edit text in the layout cache between keystrokes.
        c.clear_cache();
        if !complete {
            *buffer = None;
            return false;
        }
        let mut ps: PAINTSTRUCT = zeroed();
        let hidden = print.is_none() && focus && HideCaret(w) != 0;
        let dc = print.unwrap_or_else(|| BeginPaint(w, &mut ps));
        if !dc.is_null() {
            c.blit(dc);
        }
        if print.is_none() {
            EndPaint(w, &ps);
        }
        if let Ok(mut last) = self.rows.try_borrow_mut() {
            *last = rows;
        }
        self.align(w);
        if hidden {
            ShowCaret(w);
        }
        true
    }
}

#[test]
fn edit_pixels_and_native_hits_match_across_two_lines() {
    use std::fs;
    let dir = std::env::temp_dir().join(format!("mori-field-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(dir.clone()).unwrap();
            let host = &win.0;
            super::tests::receipt(host);
            let w = host.edit;
            for scale in [1., 1.25, 1.5, 2.] {
                let rect = r(6., 6., 400., 64.);
                let dest = Canvas::new(820, 160, scale, &font_root()).unwrap();
                SetWindowTextW(w, wide("合同 2027 📄\r\n确认 Mia 的资料").as_ptr());
                host.place(Some(rect), scale, true, false, 16., false, false);
                SendMessageW(w, WM_PRINTCLIENT, dest.dc() as usize, PRF_CLIENT as isize);
                let rows = host.edit_face.rows.borrow();
                assert_eq!(rows.len(), 2, "scale={scale}");
                assert_eq!(rows[0].stops[0], 0, "font changed the left edge at {scale}");
                for row in rows.iter() {
                    for k in row.start..=row.end {
                        let Some(x) = row.x(k) else {
                            continue;
                        };
                        let at = (x as isize) | (((row.y + 4) as isize) << 16);
                        let p = host.edit_face.pointer(w, at);
                        let index = SendMessageW(w, EM_CHARFROMPOS, 0, p) as u16 as usize;
                        assert_eq!(index, k, "{scale}x, {x}, row at {}", row.start);
                    }
                }
                drop(rows);
                host.composing.set(true);
                assert!(!host.edit_face.paint(host, w, Some(dest.dc())));
                assert!(host.edit_face.rows.borrow().is_empty());
                host.composing.set(false);
                host.place(Some(rect), scale, true, false, 16., true, false);
                assert!(host.edit_face.canvas.borrow().is_none());
            }
        }
        CoUninitialize()
    }
    fs::remove_dir_all(dir).unwrap();
}
