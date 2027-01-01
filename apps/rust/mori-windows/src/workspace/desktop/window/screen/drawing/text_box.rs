//! Drag from the initial geometry, never the preceding rounded frame.
use super::*;

pub(super) const MOVE: i32 = 8;

#[derive(Clone, Copy)]
pub(super) struct Drag {
    edge: i32,
    at: Point,
    rect: Rect,
    font: u8,
    floor: i32,
    auto_width: bool,
}

impl Drag {
    fn new(m: &Mark, at: Point, edge: i32, floor: i32) -> Self {
        Self { edge, at, rect: m.bounds(), font: m.font, floor, auto_width: m.auto_width }
    }
    fn corner(self) -> bool {
        self.edge < MOVE && self.edge % 2 == 0
    }
    fn resize(self, m: &mut Mark, p: Point, area: Rect) {
        let b = self.rect;
        let left = matches!(self.edge, 0 | 6 | 7);
        let top = self.edge <= 2;
        let w = b.right - b.left;
        let h = b.bottom - b.top;
        if self.edge == MOVE {
            let dx = (p.x - self.at.x).clamp((area.left - b.left).min(0), (area.right - b.right).max(0));
            let dy = (p.y - self.at.y).clamp((area.top - b.top).min(0), (area.bottom - b.bottom).max(0));
            m.points[0] = Point { x: b.left + dx, y: b.top + dy };
            return;
        }
        let dx = if left { self.at.x - p.x } else { p.x - self.at.x };
        let dy = if top { self.at.y - p.y } else { p.y - self.at.y };
        let max_w = if left { b.right - area.left } else { area.right - b.left };
        let max_h = if top { b.bottom - area.top } else { area.bottom - b.top };
        let (width, height) = if self.corner() {
            // Project onto the diagonal so a wide caption tracks horizontal
            // motion, even when the pointer strays above or below the grip.
            let (x, y) = (w as f64, h as f64);
            let scale = 1. + (x * dx as f64 + y * dy as f64) / (x * x + y * y);
            let min = (12. / self.font as f64).max(18. / x).max(18. / y).min(1.);
            let max = (96. / self.font as f64).min(max_w as f64 / x).min(max_h as f64 / y).max(1.);
            let scale = scale.clamp(min, max);
            m.font = (self.font as f64 * scale).round() as u8;
            ((x * scale).round() as i32, (y * scale).round() as i32)
        } else if left || self.edge == 3 {
            ((w + dx).clamp(24.min(w), max_w.max(w)), h)
        } else {
            (w, (h + dy).clamp(24.min(h), max_h.max(h)))
        };
        m.points[0].x = if left { b.right - width } else { b.left };
        m.points[0].y = if top { b.bottom - height } else { b.top };
        m.extent = Size { w: width, h: height };
        m.auto_width = self.auto_width && width == w;
    }
}

impl Editor {
    pub(super) fn resize_mark(&mut self, i: usize, edge: i32, at: Point, p: Point, area: Rect) {
        let Some((_, _, original)) = &self.moving else { return };
        let drag = Drag::new(original, at, edge, 0);
        let m = &mut self.done[i];
        let was = (m.bounds(), m.font);
        drag.resize(m, p, area);
        if drag.corner() && was.1 != m.font {
            m.runs.clone_from(&original.runs);
            rich::scale_runs(m, drag.font);
            self.font = Some(m.font);
        }
        if !drag.corner() && m.bounds() != original.bounds() {
            // Reflow against the same DirectWrite layout used for export.
            if let Some(height) = self.layer.as_ref().and_then(|l| rich::metrics(&l.canvas, m, m.extent.w).map(|v| v.1)) {
                let floor = height.min(area.bottom - area.top);
                if edge == 1 {
                    m.extent.h = m.extent.h.max(floor.min(drag.rect.bottom - area.top));
                    m.points[0].y = drag.rect.bottom - m.extent.h;
                } else {
                    m.extent.h = m.extent.h.max(floor);
                    m.points[0].y = m.points[0].y.min(area.bottom - m.extent.h);
                }
            }
        }
        self.dirty |= was != (m.bounds(), m.font);
    }

    pub(in super::super) fn start_resize(&mut self, p: Point) -> bool {
        let Some(edge) = self.text_handle(p) else { return false };
        if self.edit.is_null() {
            return self.grab(p);
        }
        let Some(m) = &self.current else { return false };
        self.edit_drag = Some(Drag::new(m, p, edge, self.text_floor));
        true
    }

    pub(super) unsafe fn resize_input(&mut self, p: Point, area: Rect) {
        let Some(drag) = self.edit_drag else { return };
        let Some(m) = self.current.as_mut() else { return };
        let before = (m.bounds(), m.font);
        let horizontal = matches!(drag.edge, 3 | 7);
        let dpi = m.dpi;
        drag.resize(m, p, area);
        if horizontal {
            // Reflow from the live height, avoiding two native resizes on
            // every move once the text has wrapped onto another line.
            m.extent.h = before.0.bottom - before.0.top;
            m.points[0].y = before.0.top;
        }
        if before == (m.bounds(), m.font) {
            return;
        }
        if !horizontal && drag.edge != MOVE {
            self.text_floor = m.extent.h;
        }
        let pos = m.points[0];
        let size = m.extent;
        let font = m.font;
        if font != before.1 {
            self.font = Some(font);
            if self.rich.is_some() {
                rich::zoom(self.edit, font, drag.font);
            } else {
                self.set_edit_font();
            }
        }
        SetWindowPos(
            self.edit, null_mut(), pos.x - self.view_offset.x, pos.y - self.view_offset.y,
            size.w, size.h, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOCOPYBITS,
        );
        if horizontal {
            self.fit_text(area);
        }
        // Reuse the captured background. Only the old and new editor
        // footprints and grips need refreshing during an input drag.
        let pad = (6. * dpi).ceil() as i32 + 2;
        let old = before.0;
        let dirty = RECT {
            left: old.left.min(pos.x) - self.view_offset.x - pad,
            top: old.top.min(pos.y) - self.view_offset.y - pad,
            right: old.right.max(pos.x + size.w) - self.view_offset.x + pad,
            bottom: old.bottom.max(pos.y + size.h) - self.view_offset.y + pad,
        };
        InvalidateRect(GetParent(self.edit), &dirty, 0);
    }

    pub(super) unsafe fn end_resize(&mut self, cancel: bool) -> bool {
        let Some(drag) = self.edit_drag.take() else { return false };
        let Some(m) = &mut self.current else { return false };
        if cancel {
            let b = drag.rect;
            m.points[0] = Point { x: b.left, y: b.top };
            m.extent = Size { w: b.right - b.left, h: b.bottom - b.top };
            m.font = drag.font;
            self.font = Some(m.font);
            self.text_floor = drag.floor;
            m.auto_width = drag.auto_width;
            SetWindowPos(
                self.edit, null_mut(), b.left - self.view_offset.x, b.top - self.view_offset.y,
                m.extent.w, m.extent.h, SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOCOPYBITS,
            );
        }
        if drag.corner() && self.rich.is_some() {
            rich::finish_zoom(self.edit, m, drag.font);
        } else if cancel && self.rich.is_none() {
            self.set_edit_font();
        }
        PostMessageW(GetParent(self.edit), FIT_TEXT, self.edit as usize, 0);
        true
    }
}

impl Editor {
    // Defer creating the HWND until release, so a drawn frame never flashes
    // the automatic width or grabs the pointer away from the picker.
    pub(in super::super) fn start_placement(&mut self, p: Point) -> bool {
        if self.tool != Some(7) || !self.edit.is_null() {
            return false;
        }
        self.chosen = None;
        self.placing = Some((p, None));
        true
    }

    pub(in super::super) fn place_to(&mut self, p: Point, area: Rect, dpi: f32) -> bool {
        let Some((at, bounds)) = &mut self.placing else { return false };
        let x = p.x.clamp(area.left, area.right);
        let y = p.y.clamp(area.top, area.bottom);
        let width = (at.x - x).abs();
        let height = (self.font.unwrap_or(DEFAULT_SIZE) as f32 * 1.45) as i32 + 8;
        *bounds = (width >= (18. * dpi).max(18.) as i32).then(|| {
            let h = (at.y - y).abs().max(height).min(area.bottom - area.top);
            let top = if y >= at.y { at.y } else { at.y - h };
            let top = top.clamp(area.top, area.bottom - h);
            Rect { left: x.min(at.x), right: x.max(at.x), top, bottom: top + h }
        });
        true
    }

    pub(in super::super) unsafe fn finish_placement(
        &mut self, w: HWND, p: Point, area: Rect, dpi: f32,
    ) -> bool {
        let Some((start, _)) = self.placing else { return false };
        self.place_to(p, area, dpi);
        self.begin(w, start, area, dpi);
        self.placing = None;
        true
    }

    pub(super) unsafe fn caret_at(&self, p: Point) {
        let Some(m) = self.current.as_ref() else { return };
        let local = POINT {
            x: (p.x - m.points[0].x).clamp(0, m.extent.w - 1),
            y: (p.y - m.points[0].y).clamp(0, m.extent.h - 1),
        };
        // RichEdit.h exposes the pointer-based message under WM_USER.
        // WinUser.h's standard EDIT variant takes packed coordinates.
        let hit = if self.rich.is_some() {
            const RICH_CHAR_FROM_POS: u32 = WM_USER + 39;
            SendMessageW(self.edit, RICH_CHAR_FROM_POS, 0, &local as *const POINT as isize)
        } else {
            let pos = local.x as isize | ((local.y as isize) << 16);
            SendMessageW(self.edit, windows_sys::Win32::UI::Controls::EM_CHARFROMPOS, 0, pos)
        };
        let index = (hit & 0xffff).min(GetWindowTextLengthW(self.edit) as isize);
        SendMessageW(self.edit, EM_SETSEL, index as usize, index);
    }
}

// A single click starts an elastic caption. Grow only on soft wraps and
// never override an explicitly drawn/resized width or a manual line break.
pub(super) unsafe fn wrap_lines(edit: HWND, m: &mut Mark, room: i32) -> i32 {
    let count = || SendMessageW(
        edit, windows_sys::Win32::UI::Controls::EM_GETLINECOUNT, 0, 0,
    ).clamp(1, TEXT_LIMIT as isize) as i32;
    let mut rows = count();
    if !m.auto_width || rows <= 1 || m.extent.w >= room {
        return rows;
    }
    let len = GetWindowTextLengthW(edit).clamp(0, TEXT_LIMIT as i32);
    let mut text = vec![0u16; len as usize + 1];
    let n = GetWindowTextW(edit, text.as_mut_ptr(), len + 1).max(0) as usize;
    let hard = 1 + text[..n].iter().filter(|&&c| c == 13).count() as i32;
    if rows > hard {
        // Reserve enough room for the entire soft-wrapped run, including
        // a multi-line paste. The native child only has to reflow once.
        let target = m.extent.w.saturating_mul(rows - hard + 1)
            .max(m.extent.w + m.font as i32 * 3)
            .min(room);
        SetWindowPos(
            edit, null_mut(), 0, 0, target, m.extent.h,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOMOVE | SWP_NOCOPYBITS,
        );
        m.extent.w = target;
        rows = count();
    }
    rows
}

impl Mark {
    pub(super) fn fit_export(&mut self, layer: Option<&Layer>) {
        let Some(layer) = layer else { return };
        let area = layer.area;
        if self.text.is_empty() || self.tool != 7 {
            return;
        }
        // Measure with the export renderer, allowing elastic captions all
        // available horizontal space, but keep a hand-drawn column intact.
        let room = (area.right - self.points[0].x).max(1);
        let width = if self.auto_width { room } else { self.extent.w };
        let Some((used, height)) = rich::metrics(&layer.canvas, self, width) else { return };
        if self.auto_width {
            self.extent.w = (used + 8).max(2 * self.font as i32).min(room);
        }
        self.extent.h = self.extent.h.max(height).min(area.bottom - area.top);
        self.points[0].y = self.points[0].y.min(area.bottom - self.extent.h);
    }
}
