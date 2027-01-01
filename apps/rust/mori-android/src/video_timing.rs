//! Rolling frame statistics, encode recovery and adaptive rate control.
//! Samples fit in 16 bits. No boxed values, per-frame allocation or sorting
//! on the producer path. The snapshot query uses a bounded stack copy.

const SAMPLES: usize = 120;
#[repr(C)]
pub struct Timings {
    samples: [u16; SAMPLES],
    write: u16,
    len: u16,
    limit: u16,
}

impl Timings {
    pub fn new(limit: i32) -> Self {
        Self {
            samples: [0; SAMPLES],
            write: 0,
            len: 0,
            limit: limit.clamp(0, SAMPLES as i32) as u16,
        }
    }
    pub fn add(&mut self, ms: i64) {
        if !(0..=10000).contains(&ms) || self.limit == 0 {
            return;
        }
        self.samples[self.write as usize] = ms as u16;
        self.write = (self.write + 1) % self.limit;
        self.len = (self.len + 1).min(self.limit);
    }
    pub fn clear(&mut self) {
        self.write = 0;
        self.len = 0
    }
    pub fn read(&self, percentile: bool) -> i64 {
        let n = self.len as usize;
        if n == 0 {
            return 0;
        }
        if !percentile {
            return self.samples[..n].iter().copied().max().unwrap_or(0) as i64;
        }
        let mut scratch = self.samples;
        let index = ((n - 1) as f64 * 0.95) as usize;
        let (_, value, _) = scratch[..n].select_nth_unstable(index);
        i64::from(*value)
    }
}

#[repr(C)]
pub struct Cadence {
    previous_pts: i64,
    previous_arrival: i64,
    source: Timings,
    output: Timings,
    idle_gaps: i32,
}

impl Cadence {
    pub fn new() -> Self {
        Self {
            previous_pts: 0,
            previous_arrival: 0,
            source: Timings::new(SAMPLES as i32),
            output: Timings::new(SAMPLES as i32),
            idle_gaps: 0,
        }
    }
    pub fn frame(&mut self, pts: i64, arrival: i64) {
        if self.previous_pts > 0 && pts > self.previous_pts {
            let gap = (pts - self.previous_pts) / 1000;
            if gap <= 250 {
                self.source.add(gap);
                self.output
                    .add(arrival.wrapping_sub(self.previous_arrival) / 1000);
            } else {
                self.idle_gaps = self.idle_gaps.wrapping_add(1)
            }
        }
        self.previous_pts = pts;
        self.previous_arrival = arrival;
    }
    pub fn reset(&mut self) {
        self.previous_pts = 0;
        self.previous_arrival = 0;
        self.source.clear();
        self.output.clear();
        // idle_gaps is a session counter, not an encoder-generation counter.
    }
    pub fn read(&self, metric: i32) -> i64 {
        match metric {
            0 => self.source.read(true),
            1 => self.output.read(true),
            _ => i64::from(self.idle_gaps),
        }
    }
}

#[repr(C)]
pub struct Recovery {
    since: i64,
    last: i64,
}
impl Recovery {
    pub fn new() -> Self {
        Self {
            since: -1,
            last: -15000,
        }
    }
    pub fn reset(&mut self) {
        self.since = -1
    }
    pub fn observe(&mut self, age: i64, now: i64, suspended: bool) -> bool {
        if suspended || age < 250 {
            self.reset();
            return false;
        }
        if self.since < 0 {
            self.since = now
        }
        if now.wrapping_sub(self.since) < 1500 || now.wrapping_sub(self.last) < 15000 {
            return false;
        }
        self.reset();
        self.last = now;
        true
    }
}

pub fn clock_offset(sent: i64, received: i64, server_received: i64, server_sent: i64) -> i64 {
    if server_received > 0 && server_sent >= server_received && received >= sent {
        server_received
            .wrapping_sub(sent)
            .wrapping_add(server_sent.wrapping_sub(received))
            / 2
    } else {
        server_sent.wrapping_sub(sent.wrapping_add(received) / 2)
    }
}

#[derive(Default)]
#[repr(C)]
pub struct RateControl {
    pressure: i32,
    quiet: i32,
    slow: i32,
    last_dropped: i32,
}
impl RateControl {
    pub fn feedback(&mut self, latency: i32, fps: f64) -> i32 {
        self.slow = if latency > 180 && fps >= 5.0 {
            self.slow + 1
        } else {
            0
        };
        if self.slow < 4 {
            return 0;
        }
        self.slow = 0;
        12_000_000
    }
    pub fn evaluate(
        &mut self,
        auto: bool,
        write_ms: i64,
        dropped: i32,
        active: i32,
        nominal: i32,
    ) -> i32 {
        let congested = dropped > self.last_dropped || write_ms > 30;
        self.last_dropped = dropped;
        self.pressure = if congested {
            self.pressure.saturating_add(1)
        } else {
            0
        };
        self.quiet = if !congested && write_ms < 8 {
            self.quiet.saturating_add(1)
        } else {
            0
        };
        if auto && self.pressure >= 2 {
            self.pressure = 0;
            self.quiet = 0;
            nominal.min(8_000_000.max((active as f64 * 0.75) as i32))
        } else if auto && self.quiet >= 15 && active < nominal {
            self.quiet = 0;
            nominal.min(active.saturating_add(2_000_000))
        } else {
            0
        }
    }
}

const DETAIL: i32 = 1;
const SMOOTH: i32 = 2;
const COMPAT: i32 = 3;

fn pair(a: i32, b: i32) -> i64 {
    (i64::from(a) << 32) | i64::from(b as u32)
}

pub fn candidate(
    profile: i32,
    index: i32,
    width: i32,
    height: i32,
    xalign: i32,
    yalign: i32,
) -> i64 {
    if width <= 0 || height <= 0 || xalign <= 0 || yalign <= 0 {
        return 0;
    }
    let limits: &[i32] = match profile {
        SMOOTH => &[1920, 1280],
        COMPAT => &[2304, 1920, 1280],
        _ => &[3840, 2304, 1920, 1280],
    };
    let Some(&limit) = limits.get(index as usize) else {
        return 0;
    };
    let scale = 1.0_f64.min(f64::from(limit) / f64::from(width.max(height)));
    let aligned = |n: i32, align: i32| ((f64::from(n) * scale) as i32 / align * align).max(align);
    pair(aligned(width, xalign), aligned(height, yalign))
}

pub fn rate(
    profile: i32,
    width: i32,
    height: i32,
    capture_rate: i32,
    encoder_fps: f64,
    low: i32,
    high: i32,
) -> i64 {
    if width <= 0 || height <= 0 || low > high || encoder_fps.is_nan() {
        return 0;
    }
    let desired = capture_rate.min(if profile == SMOOTH { 120 } else { 60 });
    let limit = f64::from(desired)
        .min(encoder_fps)
        .min(240_000_000.0 / (f64::from(width) * f64::from(height)));
    let Some(fps) = [120, 90, 60, 45, 30, 24, 15, 10, 5, 1]
        .into_iter()
        .find(|fps| f64::from(*fps) <= limit + 0.5)
    else {
        return 0;
    };
    let bitrate: i32 = if profile == DETAIL {
        40_000_000
    } else {
        24_000_000
    };
    pair(fps, bitrate.clamp(low, high))
}
