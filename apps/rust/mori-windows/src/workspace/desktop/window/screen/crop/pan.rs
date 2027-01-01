//! Scroll chrome belongs to the long-capture viewport, never to its pixels.
use super::*;

#[derive(Clone, Copy)]
pub(super) struct Drag {
    horizontal: bool,
    grip: i32,
    held: Option<(i32, i32)>,
}
#[derive(Clone, Copy)]
struct Rail {
    horizontal: bool,
    start: i32,
    length: i32,
    side: i32,
    view: i32,
    limit: i32,
    pad: i32,
    offset: i32,
}
impl Rail {
    fn point(self, p: Point) -> (i32, i32) {
        if self.horizontal {
            (p.x, p.y)
        } else {
            (p.y, p.x)
        }
    }
    fn press(self, p: Point) -> Option<Drag> {
        let (axis, side) = self.point(p);
        if !(0..self.view).contains(&axis) || (side - self.side).abs() > self.pad {
            return None;
        }
        let held = (self.start..self.start + self.length).contains(&axis);
        let grip = if held {
            axis - self.start
        } else {
            self.length / 2
        };
        Some(Drag {
            horizontal: self.horizontal,
            grip,
            held: held.then_some((axis, self.offset)),
        })
    }
    fn target(self, drag: Drag, p: Point) -> i32 {
        if let Some((axis, offset)) = drag.held {
            if self.point(p).0 == axis {
                return offset;
            }
        }
        let track = (self.view - self.length).max(1);
        let position = (self.point(p).0 - drag.grip).clamp(0, track);
        ((position as i64 * self.limit as i64 + track as i64 / 2) / track as i64) as i32
    }
    unsafe fn draw(self, dc: HDC, active: bool) {
        let d = if active {
            self.pad * 2 / 3
        } else {
            self.pad / 2
        }
        .max(2);
        let (a, b, c, e) = (
            self.start,
            self.side - d,
            self.start + self.length,
            self.side + d,
        );
        let rect = if self.horizontal {
            RECT {
                left: a,
                top: b,
                right: c,
                bottom: e,
            }
        } else {
            RECT {
                left: b,
                top: a,
                right: e,
                bottom: c,
            }
        };
        let brush = CreateSolidBrush(bgr(if active { 0x9fbaff } else { 0x688be2 }));
        FillRect(dc, &rect, brush);
        DeleteObject(brush);
    }
}
impl Picker {
    pub(super) fn view_height(&self) -> i32 {
        (self.position().y - (29. * self.scale).round() as i32).max(1)
    }
    pub(super) fn annotation_area(&self) -> Rect {
        let mut b = self.crop.rect;
        if self.page.is_some() {
            b.bottom = b.bottom.min(self.editor.view_offset.y + self.view_height());
        }
        b
    }
    pub(super) fn over_picture(&self, p: Point) -> bool {
        if let Some((page, _)) = self.page {
            p.y >= 0
                && p.y < self.view_height()
                && p.x >= 0
                && p.x < page.w
                && self.pan_at(p).is_none()
        } else {
            true
        }
    }
    pub(super) fn refresh_page_offset(&mut self, old_height: Option<i32>) {
        let Some(before) = old_height else {
            return;
        };
        let limit = (self.size.h - self.view_height()).max(0);
        let current = self.editor.view_offset.y;
        self.editor.view_offset.y = if current > 0 && current + before >= self.size.h {
            limit
        } else {
            current.clamp(0, limit)
        };
    }
    fn rail(&self, horizontal: bool) -> Option<Rail> {
        let (page, _) = self.page?;
        let height = self.view_height();
        let pad = (5. * self.scale).round().max(3.) as i32;
        let offset = self.editor.view_offset;
        let (view, total, pos, side) = if horizontal {
            (page.w, self.size.w, offset.x, height + pad)
        } else {
            (height, self.size.h, offset.y, page.w - pad - 1)
        };
        let limit = total - view;
        if limit <= 0 || view < 2 {
            return None;
        }
        let length = ((view as i64 * view as i64 / total as i64) as i32)
            .max(4 * pad)
            .min(view - 1);
        let start = ((pos.clamp(0, limit) as i64 * (view - length) as i64 + limit as i64 / 2)
            / limit as i64) as i32;
        Some(Rail {
            horizontal,
            start,
            length,
            side,
            view,
            limit,
            pad,
            offset: pos,
        })
    }
    pub(super) fn pan_at(&self, p: Point) -> Option<Drag> {
        [false, true]
            .into_iter()
            .find_map(|h| self.rail(h)?.press(p))
    }
    pub(super) fn pan_to(&mut self, drag: Drag, p: Point) -> bool {
        let Some(rail) = self.rail(drag.horizontal) else {
            return false;
        };
        let target = rail.target(drag, p);
        let offset = &mut self.editor.view_offset;
        let v = if drag.horizontal {
            &mut offset.x
        } else {
            &mut offset.y
        };
        std::mem::replace(v, target) != target
    }
    pub(super) fn scroll_page(&mut self, horizontal: bool, amount: i32) -> bool {
        if self.editor.drawing()
            || !self.editor.editing().is_null()
            || self.panning.is_some()
            || self.down.is_some()
        {
            return false;
        }
        let Some(rail) = self.rail(horizontal) else {
            return false;
        };
        let offset = &mut self.editor.view_offset;
        let v = if horizontal {
            &mut offset.x
        } else {
            &mut offset.y
        };
        let next = v.saturating_add(amount).clamp(0, rail.limit);
        std::mem::replace(v, next) != next
    }
    pub(super) unsafe fn draw_rails(&self, dc: HDC) {
        for horizontal in [false, true] {
            if let Some(rail) = self.rail(horizontal) {
                rail.draw(dc, self.panning.is_some_and(|d| d.horizontal == horizontal));
            }
        }
    }
    pub(super) unsafe fn redraw_page(&self, w: HWND) {
        let Some((page, _)) = self.page else {
            return;
        };
        let image = RECT {
            left: 0,
            top: 0,
            right: page.w,
            bottom: self.position().y,
        };
        InvalidateRect(w, &image, 0);
    }
}

#[cfg(test)]
#[test]
fn long_preview_rails_keep_the_visible_edge_and_never_edit_the_picture() {
    unsafe {
        let size = Size { w: 900, h: 2200 };
        let mut raw = Buffer::alloc(size.w, size.h).unwrap();
        for (i, pixel) in raw.pixels().chunks_exact_mut(4).enumerate() {
            pixel.copy_from_slice(&[(i / 900 % 251) as u8, 220, 202, 255]);
        }
        let mut picker = Picker::new(raw, Point::default(), size, 1.).unwrap();
        let page = Size { w: 760, h: 470 };
        picker.page = Some((page, None));
        picker.crop.rect = Rect {
            left: 0,
            top: 0,
            right: size.w,
            bottom: size.h,
        };
        picker.editor.still = true;
        picker.editor.options_above = true;
        picker.editor.available_width = 748.;
        let old = picker.view_height();
        assert!(picker.scroll_page(false, 127));
        let v = picker.rail(false).unwrap();
        let mark = Point {
            x: v.side,
            y: v.start + 2,
        };
        assert!(!picker.over_picture(mark));
        assert!(!picker.over_picture(Point {
            x: 340,
            y: old + 18
        }));
        let grip = picker.pan_at(mark).unwrap();
        assert!(!picker.pan_to(grip, mark));
        assert!(picker.pan_to(
            grip,
            Point {
                x: mark.x,
                y: page.h
            }
        ));
        assert_eq!(picker.editor.view_offset.y + old, size.h);
        picker.editor.press(9);
        picker.refresh_page_offset(Some(old));
        assert_eq!(picker.editor.view_offset.y + picker.view_height(), size.h);
        let hor = picker.rail(true).unwrap();
        let dest = Point {
            x: page.w - 1,
            y: hor.side,
        };
        assert!(picker.pan_to(picker.pan_at(dest).unwrap(), dest));
        assert_eq!(picker.editor.view_offset.x, size.w - page.w);
        assert!(!picker.editor.has_marks());
        let mut shown = Buffer::alloc(page.w, page.h).unwrap();
        picker.present(
            shown.dc,
            RECT {
                left: 0,
                top: 0,
                right: page.w,
                bottom: page.h,
            },
        );
        assert_eq!(
            shown.pixels()[((picker.view_height() - 1) * page.w + 100) as usize * 4],
            ((size.h - 1) % 251) as u8
        );
        let prev = picker.view_height();
        picker.editor.press(9);
        picker.refresh_page_offset(Some(prev));
        assert_eq!(picker.editor.view_offset.y, size.h - old);
        assert!(picker.scroll_page(false, i32::MIN));
        assert_eq!(picker.editor.view_offset.y, 0);
        assert!(!picker.scroll_page(false, -120));
        assert!(picker.scroll_page(false, 270));
        picker.editor.press(7);
        picker.refresh_page_offset(Some(old));
        assert_eq!(picker.editor.view_offset.y, 270);
        assert_eq!(picker.annotation_area().bottom, 270 + picker.view_height());
        assert!(!picker.editor.has_marks());
    }
}
