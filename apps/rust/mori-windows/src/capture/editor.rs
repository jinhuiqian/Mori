//! Screenshot editing decisions. The Flutter layer owns the canvas, text
//! measurement, input and undo records. Pure leaf calls receive geometry only.
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::slice;

#[derive(Clone, Copy)]
struct Box2 {
    l: f64,
    t: f64,
    r: f64,
    b: f64,
}

impl Box2 {
    fn read(v: &[f64]) -> Self {
        Self {
            l: v[0],
            t: v[1],
            r: v[2],
            b: v[3],
        }
    }
    fn at(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self {
            l: x,
            t: y,
            r: x + w,
            b: y + h,
        }
    }
    fn values(self) -> [f64; 4] {
        [self.l, self.t, self.r, self.b]
    }
    fn width(self) -> f64 {
        self.r - self.l
    }
    fn height(self) -> f64 {
        self.b - self.t
    }
    fn contains(self, x: f64, y: f64) -> bool {
        self.l <= x && x < self.r && self.t <= y && y < self.b
    }
    fn inflate(self, p: f64) -> Self {
        Self {
            l: self.l - p,
            t: self.t - p,
            r: self.r + p,
            b: self.b + p,
        }
    }
    fn overlap(self, b: Self) -> f64 {
        (self.r.min(b.r) - self.l.max(b.l)).max(0.0) * (self.b.min(b.b) - self.t.max(b.t)).max(0.0)
    }
    fn handle(self, x: f64, y: f64, tol: f64) -> i32 {
        if !self.inflate(tol).contains(x, y) {
            return -1;
        }
        let left = (x - self.l).abs() <= tol;
        let right = (x - self.r).abs() <= tol;
        let top = (y - self.t).abs() <= tol;
        let bottom = (y - self.b).abs() <= tol;
        // Clockwise from top left. A corner wins over its adjoining edges.
        match (left, top, right, bottom) {
            (true, true, _, _) => 0,
            (_, true, true, _) => 2,
            (_, _, true, true) => 4,
            (true, _, _, true) => 6,
            (_, true, _, _) => 1,
            (_, _, true, _) => 3,
            (_, _, _, true) => 5,
            (true, _, _, _) => 7,
            _ => -1,
        }
    }
}
fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    v.max(lo).min(hi)
}

fn selection(mut r: Box2, x: f64, y: f64, handle: i32, w: f64, h: f64) -> [f64; 4] {
    if matches!(handle, 0 | 6 | 7) {
        r.l = x;
    }
    if matches!(handle, 2..=4) {
        r.r = x;
    }
    if matches!(handle, 0..=2) {
        r.t = y;
    }
    if matches!(handle, 4..=6) {
        r.b = y;
    }
    // Crop handles may cross; annotation handles must not.
    [
        clamp(r.l.min(r.r), 0.0, w).floor(),
        clamp(r.t.min(r.b), 0.0, h).floor(),
        clamp(r.l.max(r.r), 0.0, w).ceil(),
        clamp(r.t.max(r.b), 0.0, h).ceil(),
    ]
}

fn resize(mut r: Box2, crop: Box2, index: i32, dx: f64, dy: f64, minimum: f64) -> [f64; 4] {
    let w = minimum.min(crop.width());
    let h = minimum.min(crop.height());
    if matches!(index, 0 | 6 | 7) {
        r.l = clamp(r.l + dx, crop.l, crop.l.max(r.r - w));
    }
    if matches!(index, 2..=4) {
        r.r = clamp(r.r + dx, crop.r.min(r.l + w), crop.r);
    }
    if matches!(index, 0..=2) {
        r.t = clamp(r.t + dy, crop.t, crop.t.max(r.b - h));
    }
    if matches!(index, 4..=6) {
        r.b = clamp(r.b + dy, crop.b.min(r.t + h), crop.b);
    }
    r.values()
}

fn toolbar(v: &[f64]) -> [f64; 4] {
    let (available, scale, scroll, recording, send, todo) = (v[0], v[1], v[2], v[3], v[4], v[5]);
    let editing = 9.0 + scroll + 2.0 * recording;
    let controls = editing + 6.0 + send + todo;
    let finish = clamp(16.0 + scale * 56.0, 76.0, 124.0);
    let gap = if scroll + recording > 0.0 { 9.0 } else { 0.0 };
    let extra = 12.0 + 18.0 + gap + 6.0 + finish;
    let two = available < extra + controls * 29.0;
    let preferred = if two {
        496.0_f64.max(12.0 + gap + 36.0 * editing)
    } else {
        extra + 36.0 * controls
    };
    let width = available.min(preferred);
    let slot = if two {
        44.0_f64.min((width - 12.0 - gap) / editing)
    } else {
        (width - extra) / controls
    };
    let flags = u8::from(two)
        | (u8::from(width < 598.0 || scale > 1.15) << 1)
        | (u8::from(width < 480.0) << 2);
    [width, slot, finish, flags as f64]
}

fn picker(v: &[f64]) -> [f64; 4] {
    let (x, y, w, h, previous) = (v[0], v[1], v[2], v[3], v[4] as i32);
    let screen = Box2 {
        l: 4.0,
        t: 4.0,
        r: (w - 4.0).max(4.0),
        b: (h - 4.0).max(4.0),
    };
    let pointer = Box2 {
        l: x - 14.0,
        t: y - 14.0,
        r: x + 14.0,
        b: y + 14.0,
    };
    let mut left = x - 22.0 - 210.0;
    let mut right = x + 22.0;
    let mut top = y - 22.0 - 210.0;
    let mut bottom = y + 22.0;
    let obstacles = v[5..].chunks_exact(4).map(Box2::read);
    for r in obstacles.clone().filter(|r| r.contains(x, y)) {
        right = right.max(r.r + 8.0);
        left = left.min(r.l - 210.0 - 8.0);
        top = top.min(r.t - 210.0 - 8.0);
        bottom = bottom.max(r.b + 8.0);
    }
    let mut best = 0;
    let mut scores = [0.0; 4];
    let mut locations = [[0.0; 4]; 4];
    for side in 0..4 {
        let raw = Box2::at(
            if side % 2 == 0 { right } else { left },
            if side < 2 { bottom } else { top },
            210.0,
            210.0,
        );
        let panel = Box2::at(
            clamp(raw.l, 4.0, (w - 210.0 - 4.0).max(4.0)),
            clamp(raw.t, 4.0, (h - 210.0 - 4.0).max(4.0)),
            210.0,
            210.0,
        );
        let mut score = (210.0 * 210.0 - raw.overlap(screen)) * 4.0;
        for avoid in obstacles.clone() {
            score += panel.overlap(avoid.inflate(8.0)) * 10.0;
        }
        score += panel.overlap(pointer) * 100.0;
        locations[side] = [panel.l, panel.t, side as f64, 0.0];
        scores[side] = score;
        if score < scores[best] {
            best = side;
        }
    }
    // Keep the current usable quadrant during small pointer movements.
    if (0..4).contains(&previous) {
        let prior = scores[previous as usize];
        if prior == 0.0 || (scores[best] > 0.0 && prior <= scores[best] + 128.0) {
            best = previous as usize;
        }
    }
    locations[best]
}

// Discriminants match _EditorOp in screenshot_geometry.dart. Word counts
// protect the command boundary and keep the scratch space on the Dart side.
pub(crate) fn calculate(op: i32, v: &[f64]) -> Option<[f64; 4]> {
    let r = Box2::read(v);
    Some(match (op, v.len()) {
        (0, 7) => [r.handle(v[4], v[5], v[6]) as f64, 0.0, 0.0, 0.0],
        (1, 9) => selection(r, v[4], v[5], v[6] as i32, v[7], v[8]),
        (2, 8) if v[6] >= r.width() && v[7] >= r.height() => {
            let x = clamp(r.l + v[4], 0.0, v[6] - r.width()).round();
            let y = clamp(r.t + v[5], 0.0, v[7] - r.height()).round();
            Box2::at(x, y, r.width(), r.height()).values()
        }
        (3, 12) => resize(r, Box2::read(&v[4..]), v[8] as i32, v[9], v[10], v[11]),
        (4, 11) => {
            let crop = Box2::read(&v[4..]);
            if v[10] == 1.0 {
                // Text uses a constrained delta, not an absolute position.
                if crop.l - r.l > crop.r - r.r || crop.t - r.t > crop.b - r.b {
                    return None;
                }
                [
                    clamp(v[8], crop.l - r.l, crop.r - r.r),
                    clamp(v[9], crop.t - r.t, crop.b - r.b),
                    0.0,
                    0.0,
                ]
            } else {
                [
                    clamp(r.l + v[8], crop.l, crop.l.max(crop.r - r.width())) - r.l,
                    clamp(r.t + v[9], crop.t, crop.t.max(crop.b - r.height())) - r.t,
                    0.0,
                    0.0,
                ]
            }
        }
        (5, 7) => {
            let size = v[6].min(r.width().min(r.height()));
            Box2::at(
                clamp(v[4] - size / 2.0, r.l, r.r - size),
                clamp(v[5] - size / 2.0, r.t, r.b - size),
                size,
                size,
            )
            .values()
        }
        (6, 6) => toolbar(v),
        (7, 8) => {
            let (w, h, tw, th) = (v[4], v[5], v[6], v[7]);
            let below = h - r.b;
            let y = if below >= th + 22.0 || below >= r.t {
                r.b + 10.0
            } else {
                r.t - th - 10.0
            };
            [
                clamp(r.r - tw, 12.0, (w - tw - 12.0).max(12.0)),
                clamp(y, 12.0, (h - th - 12.0).max(12.0)),
                clamp(r.l, 4.0, (w - 136.0).max(4.0)),
                (r.t - 29.0).max(4.0),
            ]
        }
        (8, n) if n >= 5 && (n - 5) % 4 == 0 => picker(v),
        _ => return None,
    })
}

/// # Safety
/// Buffer is caller-owned and writable for len aligned f64 entries.
/// Successful commands replace the first four entries with their result.
#[no_mangle]
pub unsafe extern "C" fn mori_capture_editor_v1(op: i32, buffer: *mut f64, len: usize) -> i32 {
    if buffer.is_null() || !buffer.is_aligned() || !(4..=69).contains(&len) {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let v = unsafe { slice::from_raw_parts_mut(buffer, len) };
        if !v.iter().all(|x| x.is_finite()) {
            return -1;
        }
        let Some(result) = calculate(op, v) else {
            return -1;
        };
        v[..4].copy_from_slice(&result);
        0
    }))
    .unwrap_or(-1)
}

/// # Safety
/// The caller lends two aligned writable u32s per row: first and exclusive
/// last tile of a capsule in that row. An empty interval means no coverage.
#[no_mangle]
pub unsafe extern "C" fn mori_capture_mosaic_v1(
    ax: f64,
    ay: f64,
    bx: f64,
    by: f64,
    radius: f64,
    columns: i32,
    first: i32,
    rows: i32,
    result: *mut u32,
    capacity: usize,
) -> i32 {
    if result.is_null()
        || !result.is_aligned()
        || !(1..=4096).contains(&columns)
        || !(0..4096).contains(&first)
        || !(1..=64).contains(&rows)
        || first + rows > 4096
        || capacity < (rows as usize * 2)
        || !(0.0..=128.0).contains(&radius)
        || [ax, ay, bx, by]
            .iter()
            .any(|v| !(0.0..=32768.0).contains(v))
    {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let out = unsafe { slice::from_raw_parts_mut(result, rows as usize * 2) };
        let dx = bx - ax;
        let dy = by - ay;
        let length2 = dx * dx + dy * dy;
        for (i, row) in out.chunks_exact_mut(2).enumerate() {
            let y = (first as usize + i) as f64 * 8.0 + 4.0;
            // Intersect the segment with the row band before walking columns.
            // Padding one tile each way preserves the exact distance test.
            let (x0, x1) = if dy == 0.0 {
                (ax, bx)
            } else {
                (
                    ax + dx * clamp((y - radius - ay) / dy, 0.0, 1.0),
                    ax + dx * clamp((y + radius - ay) / dy, 0.0, 1.0),
                )
            };
            let begin = (((x0.min(x1) - radius) / 8.0).floor() as i32 - 1).max(0);
            let end = (((x0.max(x1) + radius) / 8.0).floor() as i32 + 1).min(columns - 1);
            let (mut a, mut b) = (0, 0);
            for tx in begin..=end {
                let x = tx as f64 * 8.0 + 4.0;
                let t = if length2 == 0.0 {
                    0.0
                } else {
                    clamp(((x - ax) * dx + (y - ay) * dy) / length2, 0.0, 1.0)
                };
                let ox = x - (ax + dx * t);
                let oy = y - (ay + dy * t);
                if (ox * ox + oy * oy).sqrt() <= radius {
                    if b == 0 {
                        a = tx;
                    } else if tx != b {
                        return -1;
                    }
                    b = tx + 1;
                }
            }
            row[0] = a as u32;
            row[1] = b as u32;
        }
        0
    }))
    .unwrap_or(-1)
}

/// # Safety
/// Output is a writable Float32List with capacity entries, four per dash.
/// The caller submits the same segments to its existing canvas.
#[no_mangle]
pub unsafe extern "C" fn mori_capture_dashes_v1(
    ax: f64,
    ay: f64,
    bx: f64,
    by: f64,
    width: f64,
    result: *mut f32,
    capacity: usize,
) -> i32 {
    if result.is_null()
        || !result.is_aligned()
        || !(4..=8192 * 4).contains(&capacity)
        || ![ax, ay, bx, by, width].iter().all(|x| x.is_finite())
    {
        return -1;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let out = unsafe { slice::from_raw_parts_mut(result, capacity) };
        let dx = bx - ax;
        let dy = by - ay;
        let length = (dx * dx + dy * dy).sqrt();
        if length == 0.0 {
            return 0;
        }
        let dash = (width * 4.0).max(4.0);
        let gap = (width * 3.0).max(3.0);
        let (ux, uy) = (dx / length, dy / length);
        let mut pos = 0.0;
        let mut n = 0;
        while pos < length {
            if n + 4 > capacity {
                return -1;
            }
            let end = (pos + dash).min(length);
            out[n] = (ax + ux * pos) as f32;
            out[n + 1] = (ay + uy * pos) as f32;
            out[n + 2] = (ax + ux * end) as f32;
            out[n + 3] = (ay + uy * end) as f32;
            n += 4;
            pos += dash + gap;
        }
        n as i32
    }))
    .unwrap_or(-1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_can_cross_on_a_crop_but_not_on_text() {
        let frame = Box2::at(12.0, 10.0, 40.0, 36.0);
        assert_eq!(frame.handle(10.0, 12.0, 7.0), 0);
        assert_eq!(
            selection(frame, 77.2, 50.3, 0, 100.0, 100.0),
            [52.0, 46.0, 78.0, 51.0]
        );
        assert_eq!(
            resize(frame, Box2::at(0.0, 0.0, 100.0, 100.0), 0, 60.0, 60.0, 24.0),
            [28.0, 22.0, 52.0, 46.0]
        );
    }

    #[test]
    fn picker_keeps_a_clear_side_then_moves_away_from_an_obstacle() {
        let mut data = [500.0, 400.0, 1024.0, 800.0, 2.0, 267.0, 166.0, 478.0, 378.0];
        assert_eq!(picker(&data[..5])[2], 2.0);
        data[4] = 3.0;
        assert_eq!(picker(&data)[2], 0.0);
    }

    #[test]
    fn circular_mosaic_does_not_fill_the_corners() {
        let mut rows = [0; 6];
        assert_eq!(
            unsafe {
                mori_capture_mosaic_v1(12.0, 12.0, 12.0, 12.0, 8.0, 3, 0, 3, rows.as_mut_ptr(), 6)
            },
            0
        );
        assert_eq!(rows, [1, 2, 0, 3, 1, 2]);
    }

    #[test]
    fn dashed_segment_clips_the_final_dash_and_preserves_the_gap() {
        let mut points = [0.0; 8];
        assert_eq!(
            unsafe { mori_capture_dashes_v1(10.0, 9.0, 19.0, 9.0, 1.0, points.as_mut_ptr(), 8) },
            8
        );
        assert_eq!(points, [10.0, 9.0, 14.0, 9.0, 17.0, 9.0, 19.0, 9.0]);
    }
}
