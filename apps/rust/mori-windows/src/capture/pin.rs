//! Desktop pin geometry, command routing, transformation cache and layered
//! frame rendering. The host alone owns menu display, capture and callbacks.
use super::{
    checked_len,
    gdi::{Object, Surface},
    limit, protect, Point, Raw, Rect, Size,
};
use std::sync::OnceLock;
const FRAME: i32 = 12;
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct View {
    pub(crate) scale: f64,
    pub(crate) opacity: i32,
    pub(crate) rotation: i32,
    pub(crate) flip: bool,
}
#[derive(Clone, Copy)]
struct WheelAnchor {
    origin: Point,
    size: Size,
    last: Point,
    cursor: Point,
}
pub struct Pin {
    original: Object,
    transformed: Option<(i32, Object)>,
    source: Size,
    view: View,
    // Fractional input belongs to this pin, never to the desktop host.
    opacity_units: i32,
    anchor: Option<WheelAnchor>,
}
impl Pin {
    pub(crate) fn restore_view(&mut self, view: View) {
        self.view = view;
        self.opacity_units = view.opacity * 120;
        self.anchor = None;
    }
    pub(crate) fn fit_first_view(&mut self, work: Size) {
        let visible = self.size();
        if work.w <= 0 || work.h <= 0 || (visible.w <= work.w && visible.h <= work.h) {
            return;
        }
        let fit = (work.w as f64 / visible.w as f64).min(work.h as f64 / visible.h as f64);
        self.view.scale = self.bounded(self.view.scale * fit * 0.88);
        self.anchor = None;
    }
    pub(crate) fn reset_label(&self) -> Option<&'static str> {
        let resized = (self.view.scale - self.bounded(1.)).abs() > 1e-6;
        match (resized, self.view.opacity < 255) {
            (true, true) => Some("重置大小和透明度\t0"),
            (true, false) => Some("恢复原始大小\t0"),
            (false, true) => Some("恢复不透明\t0"),
            (false, false) => None,
        }
    }
    fn bounded(&self, scale: f64) -> f64 {
        let Size { w, h } = self.source;
        scale
            .clamp(0.05, 8.)
            .min(12000. / f64::from(w.max(h)))
            .min((64_000_000. / (f64::from(w) * f64::from(h))).sqrt())
    }
    fn size(&self) -> Size {
        let s = self.bounded(self.view.scale);
        let (u, v) = (f64::from(self.source.w) * s, f64::from(self.source.h) * s);
        let (mut w, mut h) = (u.round() as i32, v.round() as i32);
        if i64::from(w) * i64::from(h) > 64_000_000 {
            w = u as i32;
            h = v as i32;
        }
        if self.view.rotation % 2 == 0 {
            Size {
                w: w.max(1),
                h: h.max(1),
            }
        } else {
            Size {
                w: h.max(1),
                h: w.max(1),
            }
        }
    }
    fn image(&mut self) -> Option<&Object> {
        let state = self.view.rotation + if self.view.flip { 4 } else { 0 };
        if state == 0 {
            self.transformed = None;
            return Some(&self.original);
        }
        if self.transformed.as_ref().is_none_or(|v| v.0 != state) {
            self.transformed = None;
            let image = self
                .original
                .transform(self.source.w, self.source.h, state)?;
            self.transformed = Some((state, image));
        }
        Some(&self.transformed.as_ref()?.1)
    }
    pub(crate) fn export(&mut self) -> Option<(Size, Vec<u8>)> {
        let Size { w, h } = self.source;
        let size = if self.view.rotation % 2 == 0 {
            Size { w, h }
        } else {
            Size { w: h, h: w }
        };
        Some((size, self.image()?.straight_bgra(size.w, size.h)?))
    }
    fn change(
        &mut self,
        cmd: i32,
        window: Rect,
        work: Rect,
        mouse: Point,
        delta: i32,
        control: bool,
    ) -> Point {
        let mut at = Point {
            x: window.left,
            y: window.top,
        };
        let before = self.size();
        if cmd != 14 {
            self.anchor = None;
        }
        match cmd {
            6 => {
                self.view.opacity = 255;
                self.opacity_units = 255 * 120;
                self.view.scale = self.bounded(1.);
            }
            7 => {
                let size = Size {
                    w: window.right - window.left,
                    h: window.bottom - window.top,
                };
                at = mori_pin_rotate_origin(at, size);
                self.view.rotation = mori_pin_cw(self.view.rotation, self.view.flip);
            }
            8 => self.view.flip = !self.view.flip,
            12 | 13 => {
                self.view.scale =
                    self.bounded(self.view.scale * if cmd == 12 { 1.15 } else { 1. / 1.15 })
            }
            14 => {
                if control {
                    self.opacity_units = self
                        .opacity_units
                        .saturating_add(delta.saturating_mul(16))
                        .clamp(40 * 120, 255 * 120);
                    self.view.opacity = (self.opacity_units + 60) / 120;
                } else {
                    let mut pivot = self
                        .anchor
                        .filter(|v| v.last == at && v.cursor == mouse)
                        .unwrap_or(WheelAnchor {
                            origin: Point {
                                x: at.x + FRAME,
                                y: at.y + FRAME,
                            },
                            size: before,
                            last: at,
                            cursor: mouse,
                        });
                    self.view.scale =
                        self.bounded(self.view.scale * 1.1_f64.powf(f64::from(delta) / 120.));
                    // Always project from the start of the gesture. Rounding the
                    // previous pixel origin on every touchpad delta drifts.
                    at = mori_pin_zoom_origin(pivot.origin, pivot.size, self.size(), mouse);
                    at.x -= FRAME;
                    at.y -= FRAME;
                    pivot.last = at;
                    self.anchor = Some(pivot);
                }
            }
            _ => {}
        }
        // Keyboard zoom and reset keep the image centred. The wheel keeps
        // the source point under the cursor, even on negative-origin screens.
        let after = self.size();
        if matches!(cmd, 6 | 12 | 13) && before != after {
            at.x = at.x.saturating_add((before.w - after.w) / 2);
            at.y = at.y.saturating_add((before.h - after.h) / 2);
        }
        if (cmd == 7 || matches!(cmd, 6 | 12 | 13) && before != after)
            && work.left < work.right
            && work.top < work.bottom
        {
            let edge = 32.min(after.w.min(after.h));
            at.x = limit(
                at.x,
                work.left - FRAME - after.w + edge,
                work.right - FRAME - edge,
            );
            at.y = limit(
                at.y,
                work.top - FRAME - after.h + edge,
                work.bottom - FRAME - edge,
            );
        }
        at
    }
}
#[no_mangle]
pub extern "C" fn mori_pin_drag_started(dx: i32, dy: i32, tx: i32, ty: i32) -> bool {
    dx.unsigned_abs() >= tx.max(1) as u32 || dy.unsigned_abs() >= ty.max(1) as u32
}
#[no_mangle]
pub extern "C" fn mori_pin_cw(turns: i32, flip: bool) -> i32 {
    (turns.rem_euclid(4) + if flip { 3 } else { 1 }) % 4
}
#[no_mangle]
pub extern "C" fn mori_pin_rotate_origin(point: Point, size: Size) -> Point {
    let diff = (size.w - size.h) / 2;
    Point {
        x: point.x + diff,
        y: point.y - diff,
    }
}
#[no_mangle]
pub extern "C" fn mori_pin_zoom_origin(pos: Point, old: Size, new: Size, mouse: Point) -> Point {
    fn origin(p: i32, old: i32, new: i32, cursor: i32) -> i32 {
        let anchor = cursor.clamp(p, p.saturating_add(old.max(0)));
        let q = (f64::from(anchor) - f64::from(p)) / f64::from(old.max(1));
        (f64::from(anchor) - q * f64::from(new)).round() as i32
    }
    Point {
        x: origin(pos.x, old.w, new.w, mouse.x),
        y: origin(pos.y, old.h, new.h, mouse.y),
    }
}
#[no_mangle]
pub unsafe extern "C" fn mori_pin_open(
    stream: Raw,
    scale: f64,
    opacity: i32,
    rotation: i32,
    flip: bool,
) -> *mut Pin {
    protect(|| {
        if stream.is_null() {
            return std::ptr::null_mut();
        }
        let Some((original, w, h)) = Object::from_stream(stream) else {
            return std::ptr::null_mut();
        };
        let mut pin = Box::new(Pin {
            original,
            transformed: None,
            source: Size { w, h },
            opacity_units: opacity.clamp(40, 255) * 120,
            anchor: None,
            view: View {
                scale: 1.,
                opacity: opacity.clamp(40, 255),
                rotation: rotation.rem_euclid(4),
                flip,
            },
        });
        pin.view.scale = pin.bounded(if scale.is_finite() { scale } else { 1. });
        Box::into_raw(pin)
    })
}
#[no_mangle]
pub unsafe extern "C" fn mori_pin_destroy(pin: *mut Pin) {
    if !pin.is_null() {
        drop(Box::from_raw(pin));
    }
}
#[no_mangle]
pub unsafe extern "C" fn mori_pin_size(pin: *const Pin) -> Size {
    pin.as_ref().map(Pin::size).unwrap_or_default()
}
#[no_mangle]
pub unsafe extern "C" fn mori_pin_view(pin: *const Pin) -> View {
    pin.as_ref().map(|p| p.view).unwrap_or_default()
}
#[no_mangle]
pub unsafe extern "C" fn mori_pin_change(
    pin: *mut Pin,
    command: i32,
    window: Rect,
    work: Rect,
    mouse: Point,
    delta: i32,
    control: bool,
) -> Point {
    protect(|| {
        pin.as_mut()
            .map(|p| p.change(command, window, work, mouse, delta, control))
            .unwrap_or_default()
    })
}

// The halo is a 12 pixel strip, offset three pixels downward. Cache only
// its 13x16 possible distances instead of evaluating exp for every pixel.
fn shadow(pixels: &mut [u8], w: i32, h: i32) {
    static ALPHA: OnceLock<[[u8; 13]; 16]> = OnceLock::new();
    let values = ALPHA.get_or_init(|| {
        std::array::from_fn(|y| {
            std::array::from_fn(|x| (92. * (-((x * x + y * y) as f64) / 38.).exp()) as u8)
        })
    });
    let outer = w + 2 * FRAME;
    pixels.fill(0);
    for (y, row) in pixels.chunks_exact_mut(outer as usize * 4).enumerate() {
        let y = y as i32;
        let dy = (FRAME + 3 - y).max(0).max(y - (FRAME + h + 2)) as usize;
        let a = &values[dy];
        for distance in 1..=FRAME {
            let alpha = a[distance as usize];
            row[(FRAME - distance) as usize * 4 + 3] = alpha;
            row[(FRAME + w + distance - 1) as usize * 4 + 3] = alpha;
        }
        if y < FRAME || y >= FRAME + h {
            for px in row[FRAME as usize * 4..(FRAME + w) as usize * 4].chunks_exact_mut(4) {
                px[3] = a[0];
            }
        }
    }
}
#[no_mangle]
pub unsafe extern "C" fn mori_pin_draw(
    pin: *mut Pin,
    bits: *mut u8,
    len: usize,
    w: i32,
    h: i32,
    focused: bool,
) -> bool {
    protect(|| {
        let Some(pin) = pin.as_mut() else {
            return false;
        };
        if pin.size() != (Size { w, h })
            || bits.is_null()
            || checked_len(w, h, 64_000_000).is_none()
        {
            return false;
        }
        let (outer_w, outer_h) = (w + 2 * FRAME, h + 2 * FRAME);
        if checked_len(outer_w, outer_h, 65_000_000) != Some(len) {
            return false;
        }
        let Some(image) = pin.image() else {
            return false;
        };
        let pixels = std::slice::from_raw_parts_mut(bits, len);
        shadow(pixels, w, h);
        let Some(surface) = Surface::new(pixels, outer_w, outer_h) else {
            return false;
        };
        surface.picture(image, FRAME, w, h, focused).is_some()
    })
}
#[no_mangle]
pub unsafe extern "C" fn mori_pin_feedback(
    bits: *mut u8,
    len: usize,
    w: i32,
    h: i32,
    dpi: f64,
) -> bool {
    protect(|| {
        if bits.is_null() || !dpi.is_finite() || checked_len(w, h, 16_000_000) != Some(len) {
            return false;
        }
        let pixels = std::slice::from_raw_parts_mut(bits, len);
        pixels.fill(0);
        let Some(surface) = Surface::new(pixels, w, h) else {
            return false;
        };
        surface.feedback(w as f32, h as f32, dpi as f32).is_some()
    })
}
#[no_mangle]
pub extern "C" fn mori_pin_feedback_origin(pin: Rect, area: Rect, size: Size) -> Point {
    let x = limit(pin.right - size.w, area.left + 4, area.right - size.w - 4);
    let mut y = pin.bottom + 4;
    if y + size.h > area.bottom {
        y = pin.top - size.h - 4;
    }
    Point {
        x,
        y: limit(y, area.top + 4, area.bottom - size.h - 4),
    }
}

#[no_mangle]
pub extern "C" fn mori_pin_key(key: u32, ctrl: bool, alt: bool) -> i32 {
    if key == 0x1b {
        return 10;
    }
    if alt {
        return 0;
    }
    match key {
        0x43 if ctrl => 1,
        0x53 if ctrl => 3,
        0x30 | 0x60 => 6,
        0x52 if !ctrl => 7,
        0x46 if !ctrl => 8,
        0xbb | 0x6b => 12,
        0xbd | 0x6d => 13,
        _ => 0,
    }
}

#[link(name = "user32")]
extern "system" {
    fn CreatePopupMenu() -> Raw;
    fn AppendMenuW(menu: Raw, flags: u32, id: usize, name: *const u16) -> i32;
    fn DestroyMenu(menu: Raw) -> i32;
}
#[no_mangle]
pub unsafe extern "C" fn mori_pin_menu(title: *const u16, len: usize) -> Raw {
    pin_actions(title, len, Some("重置大小和透明度\t0"))
}
pub(crate) unsafe fn pin_actions(
    title: *const u16,
    len: usize,
    reset: Option<&'static str>,
) -> Raw {
    protect(|| {
        let phone = if title.is_null() || len == 0 || len > 32767 {
            String::new()
        } else {
            String::from_utf16_lossy(std::slice::from_raw_parts(title, len))
        };
        let cleaned = phone
            .chars()
            .filter(|&c| c >= ' ' && c != '\x7f')
            .collect::<String>()
            .replace('&', "&&");
        let send = format!("发送到「{cleaned}」");
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return menu;
        }
        for (id, item) in [
            (1, "复制图片\tCtrl+C"),
            (3, "另存为…\tCtrl+S"),
            (4, send.as_str()),
            (5, "追加标注"),
            (0, ""),
            (6, reset.unwrap_or_default()),
            (7, "顺时针旋转\tR"),
            (8, "水平翻转\tF"),
            (0, ""),
            (10, "关闭贴图\tEsc"),
        ] {
            if (id == 4 && cleaned.trim().is_empty()) || (id == 6 && reset.is_none()) {
                continue;
            }
            let label: Vec<u16> = item.encode_utf16().chain([0]).collect();
            if AppendMenuW(menu, if id == 0 { 0x800 } else { 0 }, id, label.as_ptr()) == 0 {
                DestroyMenu(menu);
                return std::ptr::null_mut();
            }
        }
        menu
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn anchored_and_mirrored_edits() {
        let p = mori_pin_zoom_origin(
            Point { x: -340, y: 160 },
            Size { w: 400, h: 200 },
            Size { w: 440, h: 220 },
            Point { x: -140, y: 210 },
        );
        assert_eq!(p, Point { x: -360, y: 155 });
        assert_eq!(mori_pin_cw(0, true), 3);
        assert_eq!(mori_pin_cw(3, false), 0);
        assert_eq!(mori_pin_key(0x43, true, false), 1);
        assert_eq!(mori_pin_key(0x43, true, true), 0);
        assert_eq!(mori_pin_key(0x4f, false, false), 0);
    }
    #[test]
    fn halo_matches_each_pixel() {
        for (w, h) in [(1, 1), (2, 17), (233, 85), (12000, 1)] {
            let mut pixels = vec![255; ((w + 24) * (h + 24) * 4) as usize];
            shadow(&mut pixels, w, h);
            for (i, p) in pixels.chunks_exact(4).enumerate() {
                let x = i as i32 % (w + 24);
                let y = i as i32 / (w + 24);
                let expected = if (12..12 + w).contains(&x) && (12..12 + h).contains(&y) {
                    0
                } else {
                    let dx = (12 - x).max(0).max(x - (w + 11));
                    let dy = (15 - y).max(0).max(y - (h + 14));
                    (92. * (-f64::from(dx * dx + dy * dy) / 38.).exp()) as u8
                };
                assert_eq!(p, [0, 0, 0, expected]);
            }
        }
    }
}
