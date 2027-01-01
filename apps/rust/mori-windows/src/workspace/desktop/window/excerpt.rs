//! Read-only native text selection for one expanded history row or local document.
//! The search control stays live. No preview is retained on hide or lock.
use super::*;
use std::sync::Arc;
use windows_sys::Win32::UI::Controls::{
    EM_GETFIRSTVISIBLELINE, EM_GETLINECOUNT, EM_LINEFROMCHAR, EM_LINESCROLL,
};

struct Field {
    window: HWND,
    font: HFONT,
    reader: crate::accessible::Field,
    text: Arc<str>,
    font_px: i32,
    code: bool,
    document: bool,
    bounds: Option<[i32; 6]>,
}
impl Drop for Field {
    fn drop(&mut self) {
        unsafe {
            self.reader.clear();
            if IsWindow(self.window) != 0 && GetDlgCtrlID(self.window) == WINDOW_ID as i32 {
                RemoveWindowSubclass(self.window, Some(input), 1);
                DestroyWindow(self.window);
            }
            if !self.font.is_null() {
                DeleteObject(self.font);
            }
        }
    }
}
const WINDOW_ID: usize = 0x44f;
#[derive(Default)]
pub(super) struct Excerpt {
    child: RefCell<Option<Field>>,
    pub window: Cell<HWND>,
    code: Cell<bool>,
    mono: Cell<bool>,
    face: edit_face::Face,
    dark: Cell<bool>,
}
unsafe extern "system" fn input(
    w: HWND,
    msg: u32,
    wp: usize,
    lp: isize,
    id: usize,
    data: usize,
) -> isize {
    let host = &*(data as *const Host);
    match msg {
        WM_COPY | WM_CONTEXTMENU | WM_PRINTCLIENT if host.locked.get() => return 0,
        WM_PAINT | WM_PRINTCLIENT
            if host
                .excerpt
                .face
                .paint(host, w, (msg == WM_PRINTCLIENT).then_some(wp as HDC)) =>
        {
            return 0
        }
        WM_KEYDOWN if wp == VK_A as usize && GetKeyState(VK_CONTROL as i32) < 0 => {
            SendMessageW(w, EM_SETSEL, 0, -1);
            return 0;
        }
        WM_KEYDOWN if matches!(wp as u16, VK_ESCAPE | VK_TAB) => {
            PostMessageW(host.hwnd, EXCERPT_KEY, wp, w as isize);
            return 0;
        }
        WM_CHAR if matches!(wp, 9 | 27) => return 0,
        WM_MOUSEWHEEL => {
            let first = SendMessageW(w, EM_GETFIRSTVISIBLELINE, 0, 0);
            let count = SendMessageW(w, EM_GETLINECOUNT, 0, 0);
            if count > 1 {
                let value = DefSubclassProc(w, msg, wp, lp);
                if first != SendMessageW(w, EM_GETFIRSTVISIBLELINE, 0, 0) {
                    host.excerpt.face.changed();
                    InvalidateRect(w, null(), 0);
                    return value;
                }
            }
            return SendMessageW(host.hwnd, msg, wp, lp);
        }
        WM_NCDESTROY => {
            RemoveWindowSubclass(w, Some(input), id);
        }
        _ => {}
    }
    host.excerpt.face.forward(host, w, msg, wp, lp)
}

// The edit control counts UTF-16 and CRLF, while search returns a byte
// position. Bound the read around the requested passage, even past 32K.
fn reader_text(text: &str, anchor: usize, document: bool) -> (Vec<u16>, usize) {
    let anchor = if !document && text.is_char_boundary(anchor) {
        anchor
    } else {
        0
    };
    let limit = if document { usize::MAX } else { 32768 };
    let start = if anchor > 0 && text[..anchor].chars().take(limit - 1).count() >= limit - 1 {
        text[..anchor]
            .char_indices()
            .rev()
            .nth(2047)
            .map_or(0, |(i, _)| i)
    } else {
        0
    };
    let mut out = Vec::with_capacity(text.len().min(32768) + 1);
    let mut at = 0;
    let mut cr = false;
    for (i, ch) in text[start..].char_indices().take(limit) {
        if i + start == anchor {
            at = out.len();
        }
        if ch == '\r' || ch == '\n' {
            if ch != '\n' || !cr {
                out.extend_from_slice(&[13, 10]);
            }
        } else {
            out.extend_from_slice(ch.encode_utf16(&mut [0; 2]));
        }
        cr = ch == '\r';
    }
    out.push(0);
    (out, at)
}
#[test]
fn reader_match_offsets_follow_windows_line_endings() {
    let raw = "🍋a\r\n苹果\r北京\n正文";
    let (value, at) = reader_text(raw, raw.find("正文").unwrap(), false);
    assert_eq!(
        String::from_utf16(&value[..at]).unwrap(),
        "🍋a\r\n苹果\r\n北京\r\n"
    );
    assert_eq!(
        String::from_utf16(&value[at..value.len() - 1]).unwrap(),
        "正文"
    );
}
impl Excerpt {
    pub fn clear(&self) {
        self.face.reset();
        self.window.set(null_mut());
        if let Ok(mut guard) = self.child.try_borrow_mut() {
            drop(guard.take());
        }
    }
    pub(super) fn monospace(&self) -> bool {
        self.mono.get()
    }
    pub(super) fn background(&self, p: Colors) -> u32 {
        if self.code.get() {
            if p.dark {
                0x101116
            } else {
                p.canvas
            }
        } else {
            p.paper
        }
    }
    pub unsafe fn colors(&self, dc: HDC, dark: bool) -> isize {
        let p = Colors::new(dark);
        let bg = self.background(p);
        SetTextColor(dc, bgr(p.ink));
        SetBkColor(dc, bgr(bg));
        SetDCBrushColor(dc, bgr(bg));
        GetStockObject(DC_BRUSH) as isize
    }
    pub unsafe fn sync(&self, host: &Host, app: &App, dpi: f32) {
        let Some((i, b, clip)) = app.controls.excerpt.filter(|_| !host.locked.get()) else {
            return self.clear();
        };
        let document = i == ui::ExcerptSource::Document;
        let data = match i {
            ui::ExcerptSource::History(index) => app
                .clip_excerpt(index)
                .map(|(text, code)| (text, code, if code { 14.5 } else { 14. })),
            ui::ExcerptSource::Document => app.preview.as_ref().and_then(|p| p.excerpt(app)),
        };
        let Some((text, code, em)) = data else {
            return self.clear();
        };
        let px = |n: f32| (n * dpi).round() as i32;
        let [x, y, w, h] = [px(b.x), px(b.y), px(b.w), px(b.h)];
        let top = (px(clip.y) - y).max(0);
        let bottom = (px(clip.y + clip.h) - y).min(h);
        if w <= 0 || bottom <= top {
            return self.clear();
        }
        let mut guard = self.child.borrow_mut();
        if guard.as_ref().is_some_and(|f| f.document != document) {
            self.window.set(null_mut());
            drop(guard.take());
        }
        if guard.is_none() {
            let window = CreateWindowExW(
                0,
                wide("EDIT").as_ptr(),
                null(),
                WS_CHILD | WS_TABSTOP | (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32,
                0,
                0,
                1,
                1,
                host.hwnd,
                WINDOW_ID as HMENU,
                GetModuleHandleW(null()),
                null(),
            );
            if window.is_null() {
                return;
            }
            if SetWindowSubclass(window, Some(input), 1, host as *const Host as usize) == 0 {
                DestroyWindow(window);
                return;
            }
            let mut reader = crate::accessible::Field::default();
            reader.update(
                window,
                if document {
                    "文档预览"
                } else {
                    "剪贴板正文"
                },
                (),
                String::new,
            );
            SendMessageW(window, EM_SETMARGINS, 3, 0);
            self.window.set(window);
            *guard = Some(Field {
                window,
                font: null_mut(),
                reader,
                text: Arc::from(""),
                font_px: 0,
                code,
                document,
                bounds: None,
            });
        }
        let body = guard.as_mut().unwrap();
        let window = body.window;
        let size = px(em);
        self.code.set(code && !document);
        self.mono.set(code);
        self.face.configure(dpi, em, w, h);
        if body.font_px != size || body.code != code {
            let f = CreateFontW(
                -size,
                0,
                0,
                0,
                400,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                ANTIALIASED_QUALITY as u32,
                0,
                wide(if code {
                    "Consolas"
                } else {
                    "Microsoft YaHei UI"
                })
                .as_ptr(),
            );
            if !f.is_null() {
                SendMessageW(window, WM_SETFONT, f as usize, 0);
                SendMessageW(window, EM_SETMARGINS, 3, 0);
                let old = std::mem::replace(&mut body.font, f);
                if !old.is_null() {
                    DeleteObject(old);
                }
                body.font_px = size;
                body.code = code;
            }
        }
        let shape = [x, y, w, h, top, bottom];
        let changed = !Arc::ptr_eq(&text, &body.text);
        let mut passage = 0;
        if changed {
            self.face.changed();
            let (multi, position) = reader_text(&text, app.records.expanded_match, document);
            passage = position;
            if SetWindowTextW(window, multi.as_ptr()) == 0 {
                self.window.set(null_mut());
                drop(guard.take());
                return;
            }
            SendMessageW(window, EM_SETSEL, 0, 0);
            body.text = text;
        }
        if body.bounds != Some(shape) {
            let region = CreateRectRgn(0, top, w, bottom);
            if region.is_null() || SetWindowRgn(window, region, 0) == 0 {
                if !region.is_null() {
                    DeleteObject(region);
                }
                ShowWindow(window, SW_HIDE);
                return;
            }
            body.bounds = Some(shape);
            SetWindowPos(
                window,
                HWND_TOP,
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        if changed && passage > 0 {
            // Scroll once without focusing the control or preselecting text.
            let line = SendMessageW(window, EM_LINEFROMCHAR, passage, 0);
            let first = SendMessageW(window, EM_GETFIRSTVISIBLELINE, 0, 0);
            let preceding = ((bottom - top) / (size.max(1) * 2)).clamp(0, 2) as isize;
            if line > preceding {
                SendMessageW(window, EM_LINESCROLL, 0, line - first - preceding);
                self.face.changed();
            }
        }
        if self.dark.replace(app.dark()) != app.dark() || changed {
            InvalidateRect(window, null(), 1);
        }
    }
    #[cfg(test)]
    pub unsafe fn print(&self, dc: HDC) {
        let guard = self.child.borrow();
        let Some(field) = guard.as_ref() else { return };
        let Some([x, y, w, _, top, bottom]) = field.bounds else {
            return;
        };
        let saved = SaveDC(dc);
        SetViewportOrgEx(dc, x, y, null_mut());
        IntersectClipRect(dc, 0, top, w, bottom);
        SendMessageW(
            field.window,
            WM_PRINTCLIENT,
            dc as usize,
            (PRF_CLIENT | PRF_ERASEBKGND) as isize,
        );
        RestoreDC(dc, saved);
    }
}
