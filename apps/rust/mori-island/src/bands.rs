//! Streaming 48 kHz stereo envelope analysis. A frame exists only while
//! it is being processed. The state contains scalars, never a PCM buffer.
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Sound {
    pub bass: f32,
    pub middle: f32,
    pub air: f32,
    pub accent: f32,
    pub available: bool,
    pub drive: f32,
    pub rise: f32,
    pub rhythm: f32,
    pub voice: f32,
    pub age_ms: i32,
}

mod player;
pub(crate) use player::Player;
#[derive(Default)]
#[repr(C)]
pub struct Follower {
    sound: Sound,
    dc: f32,
    low: f32,
    mid: f32,
    bass_square: f32,
    mid_square: f32,
    air_square: f32,
    reference: f32,
    rolling: f32,
    baseline: f32,
    envelope: f32,
    low_floor: f32,
    period: f32,
    regularity: f32,
    hit: f32,
    count: i32,
    cooldown: i32,
    warmup: i32,
    since_hit: i32,
}

const _: () = {
    assert!(std::mem::size_of::<Sound>() == 40 && std::mem::offset_of!(Sound, drive) == 20);
    assert!(std::mem::size_of::<Follower>() == 112);
};

fn unit(x: f32) -> f32 {
    x.clamp(0., 1.)
}
fn follow(current: &mut f32, next: f32, attack: f32, release: f32) {
    *current += (next - *current) * if next > *current { attack } else { release };
}
impl Follower {
    fn frame(&mut self, mono: f32) -> bool {
        self.dc += 0.0026 * (mono - self.dc);
        let signal = mono - self.dc;
        self.low += 0.02584 * (signal - self.low);
        self.mid += 0.3422 * (signal - self.mid);
        let middle = self.mid - self.low;
        let high = signal - self.mid;
        self.bass_square += self.low * self.low;
        self.mid_square += middle * middle;
        self.air_square += high * high;
        self.count += 1;
        if self.count < 480 {
            return false;
        }
        let bass = (self.bass_square / 480.).sqrt();
        let mid = (self.mid_square / 480.).sqrt();
        let air = (self.air_square / 480.).sqrt();
        self.count = 0;
        self.bass_square = 0.;
        self.mid_square = 0.;
        self.air_square = 0.;
        self.step(bass, mid, air);
        true
    }
    fn step(&mut self, bass: f32, mid: f32, air: f32) {
        let level = bass + mid + 0.65 * air;
        follow(&mut self.reference, level, 0.038, 0.006);
        let gain = 1. / (1.55 * self.reference).max(0.065);
        let level_norm = unit((level * 2.6).sqrt());
        follow(&mut self.envelope, level_norm, 0.044, 0.024);
        self.baseline += (level_norm - self.baseline) * 0.0025;
        self.warmup = (self.warmup + 1).min(400);
        let confidence = unit(self.warmup as f32 * 0.005);
        let s = &mut self.sound;
        s.rise = confidence * unit((self.envelope - self.baseline - 0.025) * 2.8);
        s.drive = unit(self.envelope * 0.83 + s.rise * 0.27);
        let articulation =
            unit((mid - 0.003) * gain * 2.8) * unit(mid / (0.004 + bass * 0.5 + air * 0.9));
        follow(&mut s.voice, articulation, 0.32, 0.075);
        follow(&mut s.bass, unit((bass - 0.001) * gain * 1.3), 0.37, 0.074);
        follow(&mut s.middle, unit((mid - 0.001) * gain * 1.6), 0.37, 0.074);
        follow(&mut s.air, unit((air - 0.0008) * gain * 3.2), 0.37, 0.074);
        let attack = bass * 0.92 + mid * 0.55 + air * 0.8;
        let impulse = unit((attack - 1.36 * self.rolling - 0.004) * gain * 4.5);
        s.accent *= 0.925;
        if self.cooldown > 0 {
            self.cooldown -= 1
        }
        if impulse > 0.09 && self.cooldown == 0 {
            s.accent = s.accent.max(impulse);
            self.cooldown = 11;
        }
        // Keep the pulse tied to real bass attacks. The confidence decays on
        // irregular passages; a silent source never free-runs.
        self.since_hit = (self.since_hit + 1).min(200);
        let low_attack = unit((bass - 1.45 * self.low_floor - 0.0035) * gain * 5.5);
        follow(&mut self.low_floor, bass, 0.23, 0.065);
        if low_attack > 0.095 && self.since_hit >= 23 {
            let gap = self.since_hit as f32;
            if gap <= 108. {
                if (gap - self.period).abs() <= (0.14 * self.period).max(4.) {
                    self.regularity = unit(self.regularity + 0.31);
                    self.period = self.period * 0.68 + gap * 0.32;
                } else {
                    self.regularity *= 0.35;
                    self.period = gap;
                }
            } else {
                self.regularity = 0.;
                self.period = 0.;
            }
            self.since_hit = 0;
            self.hit = low_attack.sqrt();
        }
        if self.since_hit as f32 > self.period * 1.25 {
            self.regularity *= 0.94
        }
        self.hit *= 0.93;
        s.rhythm = unit(self.hit * self.regularity);
        follow(&mut self.rolling, attack, 0.18, 0.056);
        s.available = level > 0.001 || s.bass + s.middle + s.air > 0.008;
    }
}

/// # Safety
/// A non-null pointer is a locked 16-bit stereo buffer containing frames
/// interleaved sample pairs. Null denotes a silent packet.
#[no_mangle]
pub unsafe extern "C" fn mori_lyrics_bands(
    follower: &mut Follower,
    samples: *const i16,
    frames: u32,
) -> bool {
    let mut updated = false;
    if samples.is_null() {
        for _ in 0..frames {
            updated |= follower.frame(0.);
        }
    } else if samples.is_aligned() {
        let stereo =
            unsafe { std::slice::from_raw_parts(samples.cast::<[i16; 2]>(), frames as usize) };
        for [l, r] in stereo {
            updated |= follower.frame((i32::from(*l) + i32::from(*r)) as f32 / 65536.);
        }
    }
    updated
}
