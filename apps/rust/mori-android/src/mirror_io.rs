//! Wire compatibility and low-latency handling for the projection session.
//! Account permissions, AudioRecord, codecs and sockets live on Android.

const MAX_PENDING: u8 = 64;
pub const IGNORE: i32 = -1;
pub const OVERLOAD: i32 = -2;

#[derive(Default)]
#[repr(C)]
pub struct PointerLane {
    pointer_id: i64,
    sequence: i64,
    generation: i32,
    tail_movable: u8,
    head: u8,
    count: u8,
    scheduled: u8,
    closed: u8,
}
impl PointerLane {
    /// Coalesce only a consecutive movement for the same finger and geometry.
    /// A real boundary (down/up/cancel or any other command) is never elided.
    pub fn offer(
        &mut self,
        movement: bool,
        pointer_id: i64,
        generation: i32,
        sequence: i64,
    ) -> i32 {
        if self.closed != 0 {
            return IGNORE;
        }
        let replace = movement
            && self.count > 0
            && self.tail_movable != 0
            && self.pointer_id == pointer_id
            && self.generation == generation;
        if replace {
            if sequence <= self.sequence {
                return IGNORE;
            }
        } else {
            if self.count >= MAX_PENDING {
                return OVERLOAD;
            }
            self.count += 1;
        }
        self.pointer_id = pointer_id;
        self.sequence = sequence;
        self.generation = generation;
        self.tail_movable = u8::from(movement);
        let notify = self.scheduled == 0;
        self.scheduled = 1;
        let tail = (self.head + self.count - 1) % MAX_PENDING;
        i32::from(tail) | (i32::from(notify) << 8) | (i32::from(replace) << 9)
    }
    pub fn pop(&mut self) -> i32 {
        if self.closed != 0 || self.count == 0 {
            self.scheduled = 0;
            return IGNORE;
        }
        let slot = self.head;
        self.count -= 1;
        self.head = (slot + 1) % MAX_PENDING;
        i32::from(slot)
    }
    pub fn close(&mut self) {
        self.closed = 1;
        self.count = 0;
        self.scheduled = 0
    }
}

/// Reverse the aspect-fit transform. A tap on a letterbox bar is invalid.
/// The generation/permission check remains at the Android dispatch boundary.
pub fn map_axis(value: f64, axis: i32, cross: i32, out_axis: i32, out_cross: i32) -> f64 {
    if axis <= 0 || cross <= 0 || out_axis <= 0 || out_cross <= 0 || !value.is_finite() {
        return f64::NAN;
    }
    let scale =
        (f64::from(out_axis) / f64::from(axis)).min(f64::from(out_cross) / f64::from(cross));
    let used = f64::from(axis) * scale;
    let normalized = (value * f64::from(out_axis) - (f64::from(out_axis) - used) / 2.) / used;
    if (0.0..=1.0).contains(&normalized) {
        normalized
    } else {
        f64::NAN
    }
}

pub fn screen_pixel(value: f64, extent: i32) -> f32 {
    if extent <= 0 || !(0.0..=1.0).contains(&value) {
        return f32::NAN;
    }
    (value * f64::from(extent)).min(f64::from(extent - 1)) as f32
}

/// 48 kHz stereo, 16-bit samples. AudioRecord returns a byte count which
/// need not equal the requested read, so account for partial packets too.
pub fn pcm_time(start: i64, position: i64, nanos: i64, length: i32, hardware: bool) -> i64 {
    let delta = if hardware {
        start.wrapping_sub(position)
    } else {
        -i64::from(length / 4)
    };
    (nanos / 1000).wrapping_add(delta.wrapping_mul(1_000_000) / 48_000)
}

pub fn packet_header(audio: bool, kind: i32, time: i64, size: i32) -> Option<[u8; 16]> {
    if audio {
        match kind {
            0 if (1..=256).contains(&size) => {}
            1 if (1..=3840).contains(&size) && size % 4 == 0 => {}
            _ => return None,
        }
    } else if !(0..=8 * 1024 * 1024).contains(&size) {
        return None;
    }
    let stamp = if audio { time.max(0) } else { time };
    let mut out = [0; 16];
    out[..4].copy_from_slice(&size.to_be_bytes());
    out[4..8].copy_from_slice(&kind.to_be_bytes());
    out[8..].copy_from_slice(&stamp.to_be_bytes());
    Some(out)
}
