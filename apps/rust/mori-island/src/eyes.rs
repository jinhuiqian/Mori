//! Face animation for the taskbar. One state per island, accessed only by
//! the Win32 UI thread. No per-frame allocation and no autonomous clock.

use std::f32::consts::PI;

const DROWSY_MS: u64 = 90_000;
const SLEEP_MS: u64 = 105_000;
const MAX_LOOK_X: f32 = 4.2;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(u32)]
enum Mood {
    #[default]
    Normal,
    Happy,
    Wink,
    Pet,
    HoldPet,
    Dizzy,
    Perk,
    TrackChange,
    MusicVibe,
    Drowsy,
    Sleep,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Input {
    pub(crate) now: u64,
    pub(crate) idle: u64,
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) valid: bool,
    pub(crate) over_face: bool,
    pub(crate) holding: bool,
    pub(crate) music: bool,
    pub(crate) override_face: bool,
    pub(crate) pressing: bool,
    pub(crate) lift: f32,
    pub(crate) animate: bool,
}

#[repr(C)]
#[derive(Default, Debug)]
pub(crate) struct Pose {
    mood: Mood,
    pub(crate) look_x: f32,
    pub(crate) look_y: f32,
    pub(crate) left_sx: f32,
    pub(crate) right_sx: f32,
    pub(crate) left_sy: f32,
    pub(crate) right_sy: f32,
    pub(crate) left_offset: f32,
    pub(crate) right_offset: f32,
    pub(crate) smile_l: f32,
    pub(crate) smile_r: f32,
    pub(crate) sleep: f32,
    pub(crate) droop: f32,
    pub(crate) bounce: f32,
    pub(crate) glow: f32,
    pub(crate) emerald: f32,
    pub(crate) sleep_z: f32,
    pub(crate) attention: f32,
    pub(crate) active: bool,
}

impl Pose {
    fn neutral() -> Self {
        Self {
            left_sx: 1.,
            right_sx: 1.,
            left_sy: 1.,
            right_sy: 1.,
            sleep_z: -1.,
            ..Self::default()
        }
    }
}

const _: () = {
    assert!(std::mem::size_of::<Input>() == 40);
    assert!(std::mem::offset_of!(Input, lift) == 32);
    assert!(std::mem::size_of::<Pose>() == 76);
    assert!(std::mem::offset_of!(Pose, active) == 72);
};

#[derive(Default)]
struct Channels {
    left: f32,
    right: f32,
    sleep: f32,
    droop: f32,
    emerald: f32,
    glow: f32,
    tilt: f32,
    bounce: f32,
}

#[derive(Default)]
struct Axis {
    value: f32,
    velocity: f32,
}
impl Axis {
    fn move_to(&mut self, target: f32, dt: f32) -> bool {
        if dt > 0. {
            let steps = if dt > 16. { 2 } else { 1 };
            let h = (dt * 0.001) / steps as f32;
            for _ in 0..steps {
                let acceleration = 285. * (target - self.value) - 26.3 * self.velocity;
                self.velocity += acceleration * h;
                self.value += self.velocity * h;
            }
            if (target - self.value).abs() < 0.015 && self.velocity.abs() < 0.08 {
                self.value = target;
                self.velocity = 0.;
            }
        }
        (target - self.value).abs() >= 0.015 || self.velocity.abs() >= 0.08
    }
}

#[derive(Default)]
struct Pet {
    last_x: Option<f32>,
    window: u64,
    last: u64,
    turns: u32,
    travel: f32,
    direction: i8,
}
impl Pet {
    fn reset(&mut self) {
        self.turns = 0;
        self.travel = 0.;
        self.direction = 0;
    }
    fn stroke(&mut self, i: &Input) -> bool {
        if !i.over_face || !i.valid || i.override_face || i.holding {
            self.reset();
            self.last_x = None;
            return false;
        }
        let Some(last) = self.last_x else {
            self.last_x = Some(i.x);
            self.window = i.now;
            return false;
        };
        if i.now.saturating_sub(self.window) > 1100 {
            self.reset();
            self.window = i.now
        }
        let dx = i.x - last;
        if dx.abs() < 2. {
            return false;
        }
        self.last_x = Some(i.x);
        self.travel += dx.abs();
        let dir = if dx > 0. { 1 } else { -1 };
        if self.direction != 0 && dir != self.direction {
            self.turns += 1;
        }
        self.direction = dir;
        if self.turns >= 2
            && self.travel >= 16.
            && (self.last == 0 || i.now >= self.last.saturating_add(1300))
        {
            self.last = i.now;
            self.reset();
            return true;
        }
        false
    }
}

#[derive(Default)]
struct Blink {
    active: bool,
    gap: bool,
    pair: bool,
    start: u64,
    next: u64,
}

#[derive(Default)]
struct Reaction {
    mood: Mood,
    start: u64,
    end: u64,
    emerald: bool,
}

#[derive(Default)]
struct Music {
    was_playing: bool,
    active: bool,
    kind: u32,
    next: u64,
    start: u64,
    end: u64,
}

#[derive(Default)]
pub struct Life {
    initialized: bool,
    last: u64,
    rng: u32,
    x: Axis,
    y: Axis,
    channels: Channels,
    attention: f32,
    squeeze: f32,
    attention_since: u64,
    was_engaged: bool,
    cursor: Option<(f32, f32)>,
    watch_until: u64,
    blink: Blink,
    curious: Option<(f32, f32, f32)>,
    next_curious: u64,
    curious_end: u64,
    reaction: Reaction,
    poke_time: u64,
    streak: u32,
    greet: bool,
    hold_since: u64,
    pet: Pet,
    was_sleeping: bool,
    sleep_since: u64,
    music: Music,
}

fn filter(value: &mut f32, target: f32, period: f32, dt: f32, first: bool) -> bool {
    if dt > 0. {
        *value += (target - *value) * (1. - (-dt / period).exp());
    } else if first {
        *value = target;
    }
    if (target - *value).abs() < 0.008 {
        *value = target;
        false
    } else {
        true
    }
}

impl Life {
    pub(crate) fn new() -> Self {
        Self {
            rng: 0x5a17c39d,
            ..Self::default()
        }
    }
    fn roll(&mut self) -> u64 {
        self.rng = self.rng.wrapping_mul(1664525).wrapping_add(1013904223);
        self.rng as u64
    }
    fn plan_blink(&mut self, now: u64) {
        let r = self.roll();
        self.blink.next = now.saturating_add(3000 + r % 4200);
        self.blink.pair = (r >> 16) % 4 == 0;
    }
    fn plan_glance(&mut self, now: u64) {
        self.next_curious = now.saturating_add(7500 + self.roll() % 6000);
    }
    fn plan_music(&mut self, now: u64) {
        self.music.next = now.saturating_add(8500 + self.roll() % 7000);
    }
    fn react(&mut self, mood: Mood, now: u64, duration: u64, emerald: bool) {
        self.reaction = Reaction {
            mood,
            start: now,
            end: now.saturating_add(duration),
            emerald,
        };
        self.blink.active = false;
        self.blink.gap = false;
        self.curious = None;
    }
    fn wake(&mut self, now: u64, perk: bool) {
        self.sleep_since = 0;
        self.was_sleeping = false;
        if perk && self.reaction.mood == Mood::Normal {
            self.react(Mood::Perk, now, 260, false)
        }
    }
    fn initialize(&mut self, now: u64) {
        if !self.initialized {
            self.initialized = true;
            self.last = now;
            self.plan_blink(now);
            self.plan_glance(now);
        }
        self.watch_until = now.saturating_add(900);
    }
    fn moved(&mut self, now: u64) {
        self.watch_until = now.saturating_add(480);
        self.curious = None;
        self.plan_glance(now);
    }

    fn event(&mut self, event: u32, now: u64) {
        match event {
            0 | 1 => {
                self.initialize(now);
                self.wake(now, false);
                if event == 1 {
                    self.react(Mood::Perk, now, 300, false)
                }
            }
            2 => self.moved(now),
            3 => {
                self.wake(now, false);
                if self.poke_time != 0 && now >= self.poke_time && now - self.poke_time <= 1500 {
                    self.streak += 1;
                } else {
                    self.streak = 1;
                }
                self.poke_time = now;
                match self.streak {
                    1 => self.react(Mood::Happy, now, 780, false),
                    2 => self.react(Mood::Wink, now, 840, false),
                    _ => {
                        self.react(Mood::Dizzy, now, 960, false);
                        self.streak = 0;
                    }
                }
            }
            4 => {
                self.wake(now, false);
                self.greet = !self.greet;
                if self.greet {
                    self.react(Mood::Wink, now, 860, false)
                } else {
                    self.react(Mood::Dizzy, now, 820, false)
                }
            }
            5 => {
                self.wake(now, false);
                self.react(Mood::Perk, now, 240, false)
            }
            6 => {
                self.wake(now, false);
                self.music.active = false;
                self.plan_music(now);
                self.react(Mood::TrackChange, now, 560, false)
            }
            7 => {
                self.music.active = false;
                if self.reaction.mood == Mood::Normal && !self.blink.active {
                    self.blink.active = true;
                    self.blink.start = now;
                    self.blink.pair = false;
                }
            }
            8 => {
                self.wake(now, false);
                self.react(Mood::Perk, now, 280, false)
            }
            9 | 10 => {
                self.wake(now, false);
                self.react(Mood::Happy, now, if event == 9 { 1200 } else { 620 }, true)
            }
            11 => self.wake(now, false),
            _ => {}
        }
    }

    fn reset_transient(&mut self) {
        // Preserve the PRNG, next deadlines, cooldowns and last sample time.
        self.x = Axis::default();
        self.y = Axis::default();
        self.channels = Channels::default();
        self.reaction = Reaction::default();
        self.blink.active = false;
        self.blink.gap = false;
        self.attention = 0.;
        self.squeeze = 0.;
        self.attention_since = 0;
        self.was_engaged = false;
        self.pet.last_x = None;
        self.pet.reset();
        self.poke_time = 0;
        self.streak = 0;
        self.curious = None;
        self.sleep_since = 0;
        self.hold_since = 0;
        self.was_sleeping = false;
        self.music.active = false;
        self.music.was_playing = false;
        self.cursor = None;
        self.watch_until = 0;
    }

    fn blink(&mut self, now: u64, allowed: bool) -> f32 {
        if !allowed {
            self.blink.active = false;
            self.blink.gap = false;
            return 1.;
        }
        if !self.blink.active && now >= self.blink.next {
            self.blink.active = true;
            self.blink.gap = false;
            self.blink.start = now;
        }
        if !self.blink.active {
            return 1.;
        }
        let elapsed = now.saturating_sub(self.blink.start) as f32;
        if elapsed >= 160. {
            self.blink.active = false;
            if self.blink.pair {
                self.blink.pair = false;
                self.blink.gap = true;
                self.blink.next = now.saturating_add(82);
            } else {
                self.plan_blink(now)
            }
            return 1.;
        }
        if elapsed < 48. {
            let p = elapsed / 48.;
            return 1. - 0.90 * (p * p);
        }
        if elapsed < 66. {
            return 0.1;
        }
        let p = (elapsed - 66.) / 94.;
        let v = 1. - p;
        0.1 + 0.9 * (1. - v * v * v) + (p * PI).sin() * 0.055
    }

    fn gaze(
        &mut self,
        i: &Input,
        first: bool,
        dt: f32,
        holding: bool,
        sleeping: bool,
        drowsy: bool,
        lift: f32,
    ) -> bool {
        let mut x = 0.;
        let mut y = 0.;
        if i.valid && !i.override_face && !sleeping && self.reaction.mood != Mood::Dizzy {
            let dist = i.x.hypot(i.y);
            if dist > 0.4 {
                let projection = 1. / (169. + dist * dist).sqrt();
                x = i.x * MAX_LOOK_X * projection;
                y = i.y * 3.2 * projection;
                if y < 0. {
                    y *= 1. - lift * 0.65;
                }
                if drowsy {
                    x *= 0.35;
                    y *= 0.35
                } else if holding {
                    x *= 0.35;
                    y = 0.35
                } else if i.music {
                    let p = ((170. - dist) / 135.).clamp(0., 1.);
                    let focus = 0.45 + 0.55 * p * p * (3. - 2. * p);
                    x *= focus;
                    y *= focus;
                }
            }
        }
        if first && i.valid && !i.override_face {
            self.x.value = x * 0.35;
            self.y.value = y * 0.35;
        }
        if lift == 0.
            && !i.music
            && !i.override_face
            && !drowsy
            && !sleeping
            && !holding
            && !i.over_face
            && self.reaction.mood == Mood::Normal
            && i.idle >= 10000
        {
            if self.curious.is_none() && i.now >= self.next_curious {
                const ANGLES: [(f32, f32, f32); 5] = [
                    (-3.4, -2.1, -0.55),
                    (3.2, -2., 0.55),
                    (-3.7, -0.4, -0.45),
                    (3.5, -0.5, 0.45),
                    (0., -2.6, 0.35),
                ];
                self.curious_end = i.now.saturating_add(1350);
                self.curious = Some(ANGLES[(self.roll() % 5) as usize]);
            } else if self.curious.is_some() && i.now >= self.curious_end {
                self.curious = None;
                self.plan_glance(i.now);
            }
        } else {
            self.curious = None;
        }
        if let Some(look) = self.curious {
            x = look.0;
            y = look.1;
        }
        let x_moving = self.x.move_to(x, dt);
        let y_moving = self.y.move_to(y, dt);
        x_moving || y_moving
    }

    fn play_music(&mut self, now: u64, pose: &mut Pose, t: &mut Channels) {
        if !self.music.was_playing {
            self.music.was_playing = true;
            self.music.active = false;
            self.music.next = now.saturating_add(1600);
        }
        if !self.music.active && now >= self.music.next {
            self.music.active = true;
            self.music.start = now;
            self.music.kind = (self.roll() % 3) as u32;
            self.music.end = now.saturating_add(match self.music.kind {
                1 => 1450,
                2 => 1850,
                _ => 2150,
            });
        }
        if !self.music.active {
            return;
        }
        if now >= self.music.end {
            self.music.active = false;
            self.plan_music(now);
            return;
        }
        pose.active = true;
        let phase = progress(now, self.music.start, self.music.end);
        let envelope = (phase * PI).sin();
        let wave = (phase * PI * 2.).sin();
        let sway = wave * envelope;
        match self.music.kind {
            0 => {
                pose.look_x = sway * 1.85;
                t.bounce = -sway.abs() * 0.85;
                t.tilt = sway * 0.55;
                t.glow = 0.42 * envelope;
            }
            1 => {
                let nod = wave.abs();
                t.bounce = -1.55 * nod * envelope;
                pose.left_sy *= 0.96 + 0.08 * nod;
                pose.right_sy *= 0.96 + 0.08 * nod;
                t.glow = 0.45 * envelope;
            }
            _ => {
                pose.mood = Mood::MusicVibe;
                if phase < 0.84 {
                    t.left = 1.;
                    t.right = 1.;
                }
                pose.look_x = sway * 1.2;
                t.bounce = -0.65 * envelope;
                t.tilt = sway * 0.45;
                t.glow = 0.55 * envelope;
            }
        }
    }
    fn sample_reaction(&self, now: u64, pose: &mut Pose, t: &mut Channels) {
        let reaction = &self.reaction;
        pose.mood = reaction.mood;
        pose.active = true;
        let p = progress(now, reaction.start, reaction.end);
        let envelope = if p < 0.14 {
            p / 0.14
        } else if p > 0.78 {
            (1. - p) / 0.22
        } else {
            1.
        };
        if reaction.emerald {
            t.emerald = envelope;
        }
        match pose.mood {
            Mood::Happy => {
                let hop = if p < 0.30 { (p / 0.30 * PI).sin() } else { 0. };
                if p < 0.82 {
                    t.left = 1.;
                    t.right = 1.
                }
                t.bounce = -1.9 * hop;
                t.glow = 0.74 * envelope;
                t.tilt = 0.;
            }
            Mood::Wink => {
                let hop = if p < 0.26 { (p / 0.26 * PI).sin() } else { 0. };
                if p < 0.82 {
                    t.right = 1.
                }
                pose.left_sy = 1.06;
                t.bounce = -1.1 * hop;
                pose.look_x = 0.85 * envelope;
                t.tilt = 0.45 * envelope;
                t.glow = 0.65 * envelope;
            }
            Mood::Pet => {
                let sway = (p * PI * 2.5).sin();
                if p < 0.84 {
                    t.left = 1.;
                    t.right = 1.;
                }
                pose.look_x = sway * 1.05 * envelope;
                pose.look_y = 0.25;
                t.bounce = -sway.abs() * 0.55 * envelope;
                t.tilt = sway * 0.45 * envelope;
                t.glow = 0.65 * envelope;
            }
            Mood::Dizzy => {
                let wobble = (p * PI * 3.5).sin() * (1. - p * 0.65);
                pose.look_x = wobble * 1.3;
                pose.look_y = -0.35 * envelope;
                pose.left_sx = 1.15;
                pose.left_sy = 1.12;
                pose.right_sx = 1.05;
                pose.right_sy = 1.02;
                t.tilt = 1.05 * envelope - wobble * 0.35;
                t.glow = 0.60 * envelope;
            }
            Mood::TrackChange => {
                let wave = (p * PI).sin();
                t.tilt = 0.72 * wave;
                t.bounce = -1.15 * wave;
                pose.left_sy = 1. + 0.08 * wave;
                pose.right_sy = 1. + 0.08 * wave;
                t.glow = 0.52 * wave;
            }
            Mood::Perk => {
                let pop = (p * PI).sin();
                pose.left_sx *= 1. + 0.15 * pop;
                pose.right_sx *= 1. + 0.15 * pop;
                pose.left_sy *= 1. + 0.18 * pop;
                pose.right_sy *= 1. + 0.18 * pop;
                t.bounce = -1.5 * pop;
                t.glow = 0.78 * pop;
            }
            _ => {}
        }
    }

    pub(crate) fn notice(
        &mut self,
        now: u64,
        x: f32,
        y: f32,
        animate: bool,
        over_face: bool,
    ) -> Pose {
        self.step(&Input {
            now,
            x,
            y,
            valid: true,
            animate,
            over_face,
            ..Input::default()
        })
    }
    fn step(&mut self, i: &Input) -> Pose {
        let mut pose = Pose::neutral();
        if !i.animate {
            self.reset_transient();
            return pose;
        }
        let first = !self.initialized;
        if first {
            self.initialize(i.now)
        }
        let dt = i.now.saturating_sub(self.last).min(50) as f32;
        self.last = i.now;
        if self.reaction.mood != Mood::Normal && i.now >= self.reaction.end {
            self.reaction = Reaction::default();
        }
        if i.valid {
            match self.cursor {
                None => self.cursor = Some((i.x, i.y)),
                Some((x, y)) if (i.x - x).abs() > 0.65 || (i.y - y).abs() > 0.65 => {
                    self.cursor = Some((i.x, i.y));
                    self.moved(i.now)
                }
                _ => {}
            }
        }
        if self.pet.stroke(i) {
            self.react(Mood::Pet, i.now, 1100, false)
        }
        let holding = i.holding && !i.override_face;
        let engaged = i.over_face && i.valid && !i.override_face;
        let lift = i.lift.clamp(0., 1.);
        if engaged
            && !self.was_engaged
            && (self.attention_since == 0 || i.now.wrapping_sub(self.attention_since) > 1600)
        {
            self.attention_since = i.now;
        }
        self.was_engaged = engaged;
        let doze = !i.music
            && !i.override_face
            && !holding
            && self.reaction.mood == Mood::Normal
            && !i.over_face
            && lift < 0.01;
        let drowsy = doze && (DROWSY_MS..SLEEP_MS).contains(&i.idle);
        let sleeping = doze && i.idle >= SLEEP_MS;
        if self.was_sleeping && !sleeping && !drowsy && i.idle < 2000 {
            self.wake(i.now, true)
        }
        self.was_sleeping = sleeping || drowsy;
        let moving = self.gaze(i, first, dt, holding, sleeping, drowsy, lift);
        let turn = (self.x.value / MAX_LOOK_X).clamp(-1., 1.);
        let stretch = (self.x.velocity.abs() / 58.).clamp(0., 0.075);
        pose.left_sx = (1. - turn * 0.075) * (1. + stretch);
        pose.right_sx = (1. + turn * 0.075) * (1. + stretch);
        pose.left_sy = 1. - stretch * 0.45;
        pose.right_sy = pose.left_sy;
        let mut t = Channels {
            tilt: self.curious.map_or(turn * 0.28, |c| c.2),
            ..Channels::default()
        };
        if !holding {
            self.hold_since = 0;
        }
        if holding {
            pose.mood = Mood::HoldPet;
            if self.hold_since == 0 {
                self.hold_since = i.now
            }
            let sec = i.now.wrapping_sub(self.hold_since) as f32 / 1000.;
            t.left = 1.;
            t.right = 1.;
            t.glow = 0.68;
            t.bounce = 0.45 + (sec * 2.8).sin() * 0.35;
            t.tilt = (sec * 1.9).sin() * 0.38;
            pose.active = true;
        } else if self.reaction.mood != Mood::Normal {
            self.sample_reaction(i.now, &mut pose, &mut t);
        } else if sleeping {
            pose.mood = Mood::Sleep;
            pose.active = true;
            if self.sleep_since == 0 {
                self.sleep_since = i.now;
            }
            let sec = i.now.wrapping_sub(self.sleep_since) as f32 / 1000.;
            t.sleep = 1.;
            t.tilt = 0.;
            pose.look_y = 1.15;
            let breathe = (sec * 1.75).sin();
            t.bounce = breathe * 0.85;
            t.glow = 0.14 + 0.16 * (0.5 + 0.5 * breathe);
            pose.sleep_z = (sec / 3.2) % 1.;
        } else if drowsy {
            pose.mood = Mood::Drowsy;
            self.sleep_since = 0;
            let p = ((i.idle - DROWSY_MS) as f32 / (SLEEP_MS - DROWSY_MS) as f32).clamp(0., 1.);
            t.droop = 0.34 + 0.38 * p;
            pose.look_y = 0.85 * p;
        } else {
            self.sleep_since = 0;
            if i.music && !i.override_face && !engaged && lift < 0.01 {
                self.play_music(i.now, &mut pose, &mut t)
            } else {
                self.music.was_playing = false;
                self.music.active = false;
            }
            if t.left < 0.5 && t.right < 0.5 {
                let blink = self.blink(i.now, !i.override_face);
                pose.active |= self.blink.active || self.blink.gap;
                if (blink - 1.).abs() > 0.001 {
                    let squash = if blink < 1. {
                        1. + (1. - blink) * 0.15
                    } else {
                        1. - (blink - 1.) * 0.5
                    };
                    pose.left_sy *= blink;
                    pose.right_sy *= blink;
                    pose.left_sx *= squash;
                    pose.right_sx *= squash;
                    pose.active = true;
                }
            }
        }

        let contact = engaged && !holding && self.reaction.mood == Mood::Normal;
        let since = i.now.wrapping_sub(self.attention_since) as f32;
        let greeting = contact && self.attention_since != 0 && since < 540.;
        let perk = if greeting {
            (since * PI / 540.).sin()
        } else {
            0.
        };
        let press = i.pressing && !i.override_face && !holding;
        let tracking = filter(
            &mut self.attention,
            if contact { 1. } else { 0. },
            52.,
            dt,
            first,
        );
        let squeezing = filter(
            &mut self.squeeze,
            if press { 1. } else { 0. },
            32.,
            dt,
            first,
        );
        let interest = self.attention * (1. - self.squeeze);
        t.tilt += interest * (0.46 + 0.35 * turn + 0.42 * perk);
        t.bounce -= interest * (0.45 + 0.6 * perk);
        t.glow = t.glow.max(interest * (0.40 + 0.28 * perk));
        pose.left_sy *= (1. + interest * (0.05 + 0.17 * perk)) * (1. - 0.45 * self.squeeze);
        pose.right_sy *= (1. + interest * (0.13 + 0.14 * perk)) * (1. - 0.38 * self.squeeze);
        pose.left_sx *= 1. + 0.10 * self.squeeze;
        pose.right_sx *= 1. + 0.10 * self.squeeze;
        pose.attention = interest;
        pose.active |= greeting || tracking || squeezing;

        // A short-circuiting OR would skip channels after the first moving one.
        let c = &mut self.channels;
        pose.active |= filter(&mut c.left, t.left, 44., dt, first);
        pose.active |= filter(&mut c.right, t.right, 44., dt, first);
        pose.active |= filter(&mut c.sleep, t.sleep, 95., dt, first);
        pose.active |= filter(&mut c.droop, t.droop, 95., dt, first);
        pose.active |= filter(&mut c.emerald, t.emerald, 68., dt, first);
        pose.active |= filter(&mut c.glow, t.glow, 65., dt, first);
        pose.active |= filter(&mut c.tilt, t.tilt, 72., dt, first);
        pose.active |= filter(&mut c.bounce, t.bounce, 42., dt, first);
        pose.look_x += if pose.mood == Mood::Happy {
            self.x.value * 0.22
        } else {
            self.x.value
        };
        pose.look_y += if pose.mood == Mood::Happy {
            -0.2
        } else {
            self.y.value
        };
        pose.left_offset = -c.tilt;
        pose.right_offset = c.tilt;
        pose.smile_l = c.left;
        pose.smile_r = c.right;
        pose.sleep = c.sleep;
        pose.droop = c.droop;
        pose.bounce = c.bounce;
        pose.glow = c.glow;
        pose.emerald = c.emerald;
        if c.sleep < 0.72 {
            pose.sleep_z = -1.;
        }
        pose.active |= moving || i.now < self.watch_until || self.curious.is_some();
        pose
    }
    fn wake_due(
        &self,
        now: u64,
        idle: u64,
        music: bool,
        override_face: bool,
        animate: bool,
    ) -> bool {
        if !animate {
            return false;
        }
        if self.reaction.mood != Mood::Normal && now < self.reaction.end
            || now < self.watch_until
            || self.blink.active
            || self.blink.gap
        {
            return true;
        }
        if override_face {
            return false;
        }
        if self.initialized && now >= self.blink.next {
            return true;
        }
        if music {
            return !self.was_engaged
                && (!self.music.was_playing || self.music.active || now >= self.music.next);
        }
        idle >= DROWSY_MS || idle >= 10000 && (self.curious.is_some() || now >= self.next_curious)
    }
}

fn progress(now: u64, start: u64, end: u64) -> f32 {
    (now.wrapping_sub(start) as f32 / end.saturating_sub(start).max(1) as f32).clamp(0., 1.)
}

#[no_mangle]
pub extern "C" fn mori_island_life_new() -> *mut Life {
    Box::into_raw(Box::new(Life::new()))
}

/// # Safety
/// Called exactly once on the pointer returned by mori_island_life_new.
#[no_mangle]
pub unsafe extern "C" fn mori_island_life_drop(life: *mut Life) {
    if !life.is_null() {
        drop(unsafe { Box::from_raw(life) })
    }
}

#[no_mangle]
pub extern "C" fn mori_island_life_event(life: &mut Life, event: u32, now: u64) {
    life.event(event, now)
}

#[no_mangle]
pub extern "C" fn mori_island_life_step(life: &mut Life, input: &Input) -> Pose {
    life.step(input)
}

#[no_mangle]
pub extern "C" fn mori_island_life_wake(
    life: &Life,
    now: u64,
    idle: u64,
    music: bool,
    override_face: bool,
    animate: bool,
) -> bool {
    life.wake_due(now, idle, music, override_face, animate)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reduced_motion_clears_morph_and_disarms_timer() {
        let mut l = Life::new();
        l.event(0, 1000);
        l.event(9, 1100);
        let mut i = Input {
            now: 1400,
            animate: true,
            ..Default::default()
        };
        let smile = l.step(&i);
        assert_eq!(smile.mood, Mood::Happy);
        assert!(smile.active && smile.emerald > 0.);
        i.animate = false;
        let still = l.step(&i);
        assert_eq!(still.mood, Mood::Normal);
        assert!(!still.active && !l.wake_due(i.now, 0, true, false, false));
        assert_eq!((still.left_sy, still.right_sy, still.emerald), (1., 1., 0.));
    }
}
