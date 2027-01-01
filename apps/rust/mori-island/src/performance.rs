//! Performance envelopes, phrase analysis and individual word rendering.
//! Onsets remain sourced from real timestamps even when the sound is loud.
use crate::{bands::Sound, motion::smooth as ramp, timeline::Row};
use std::f32::consts::PI;

fn unit(x: f32) -> f32 {
    x.clamp(0., 1.)
}
pub(crate) fn settle(x: f32) -> f32 {
    let v = 1. - unit(x);
    1. - v * v * v
}

#[repr(C)]
pub struct VocalFocus {
    offsets: [i32; 7],
    size: usize,
    slot: usize,
    quiet: i32,
    pending: i32,
    last: i32,
    line: i32,
    hit: i32,
    applied: f32,
    target: f32,
}
impl Default for VocalFocus {
    fn default() -> Self {
        Self {
            offsets: [0; 7],
            size: 0,
            slot: 0,
            quiet: -1,
            pending: -1,
            last: -1,
            line: -1,
            hit: -500,
            applied: 0.,
            target: 0.,
        }
    }
}
impl VocalFocus {
    fn record(&mut self, line: &Row, at: i32) {
        if self.line == line.time {
            return;
        }
        let mut near = line.words().iter().filter(|w| at.abs_diff(w.start) <= 160);
        let Some(word) = near.next() else { return };
        if near.next().is_some() || word.end - word.start < 125 || at.abs_diff(word.start) > 120 {
            return;
        }
        self.line = line.time;
        self.hit = at;
        self.offsets[self.slot] = at - word.start;
        self.slot = (self.slot + 1) % self.offsets.len();
        self.size = (self.size + 1).min(self.offsets.len());
        if self.size < 5 {
            return;
        }
        let mut sorted = self.offsets;
        sorted[..self.size].sort_unstable();
        let median = sorted[self.size / 2];
        let close = sorted[..self.size]
            .iter()
            .filter(|v| v.abs_diff(median) <= 24)
            .count();
        self.target = if close >= 5 && median.abs() >= 32 {
            median.clamp(-48, 48) as f32
        } else {
            0.
        };
    }
}

#[no_mangle]
pub extern "C" fn mori_lyrics_focus(
    f: &mut VocalFocus,
    line: &Row,
    position: i32,
    s: &Sound,
) -> f32 {
    if !s.available
        || s.age_ms > 60
        || !line.timed
        || line.parallel
        || line.backing
        || line.ensemble
        || line.title
    {
        f.pending = -1;
        f.quiet = -1;
        if f.last >= 0 && (position < f.last || position - f.last > 1800) {
            *f = VocalFocus::default();
        }
        return 0.;
    }
    let at = position - s.age_ms;
    if f.last >= 0 && (at < f.last - 25 || at - f.last > 1800) {
        *f = VocalFocus::default();
    }
    if at <= f.last {
        return f.applied;
    }
    if f.hit >= 0 && at - f.hit > 12000 {
        f.target = 0.;
        f.size = 0;
        f.slot = 0;
        f.hit = -500;
    }
    let step = if f.last < 0 { 0 } else { (at - f.last).min(50) };
    f.last = at;
    if s.voice < 0.24 {
        if f.quiet < 0 {
            f.quiet = at;
        }
        f.pending = -1;
    } else if f.pending >= 0 {
        if at - f.pending > 105 || s.middle < 0.10 || s.bass > s.middle * 1.55 {
            f.pending = -1;
        } else if at - f.pending >= 35 {
            f.record(line, f.pending);
            f.pending = -1;
        }
    } else if s.voice >= 0.38 {
        if f.quiet >= 0
            && (65..=800).contains(&(at - f.quiet))
            && at - f.hit >= 420
            && s.middle > 0.13
            && s.middle > s.bass * 0.88
            && s.middle > s.air * 0.8
            && s.rhythm < 0.28
        {
            f.pending = at;
        }
        f.quiet = -1;
    }
    let limit = step as f32 * 0.05;
    f.applied += (f.target - f.applied).clamp(-limit, limit);
    f.applied
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct Phrasing {
    pub(crate) density: f32,
    pub(crate) legato: f32,
    pub(crate) air: f32,
    pub(crate) crest: bool,
}

#[no_mangle]
pub extern "C" fn mori_lyrics_phrasing(
    rows: &[Row; 5],
    count: usize,
    index: usize,
    recent_refrain: bool,
    p: &mut Phrasing,
) {
    *p = Phrasing::default();
    if count > rows.len() || index >= count || rows[index].title {
        return;
    }
    let line = &rows[index];
    let mut total = 0.;
    for (i, row) in rows[..count].iter().enumerate() {
        let distance = row.time.abs_diff(line.time);
        if row.title || row.empty || distance > 8500 {
            continue;
        }
        let weight = if i == index {
            1.
        } else {
            0.43 * (1. - distance as f32 / 9500.)
        };
        let end = if row.end > row.time {
            row.next.min(row.end)
        } else {
            row.next
        };
        let span = (end - row.time).clamp(350, 8500) as f32;
        let (dense, sustained) = if row.timed {
            let mut attacks = 0;
            let mut last = -1000;
            let mut tight = 0.;
            let mut held = 0.;
            for w in row.words() {
                if w.start >= end || w.end <= row.time {
                    continue;
                }
                if w.start - last >= 35 {
                    if attacks > 0 {
                        tight += 1. - ramp(((w.start - last) as f32 - 125.) / 170.);
                    }
                    last = w.start;
                    attacks += 1;
                }
                let length = (w.end.min(end) - w.start) as f32;
                held += length * ramp((length - 360.) / 510.);
            }
            let density = 0.48 * ramp((attacks as f32 * 1000. / span - 2.75) / 3.7)
                + 0.52 * tight / (attacks - 1).max(1) as f32;
            (density, unit(held / span))
        } else {
            // Available units only control grouping when no per-word clock exists.
            let density = 0.84 * ramp((row.units as f32 * 1000. / span - 2.5) / 4.5);
            (
                density,
                0.55 * ramp((span - 2100.) / 2800.) * (1. - density),
            )
        };
        p.density += weight * dense;
        p.legato += weight * sustained;
        p.air += weight * ramp(((row.next - end) as f32 - 160.) / 780.);
        total += weight;
    }
    if total > 0. {
        p.density = unit(p.density / total);
        p.legato = unit(p.legato / total);
        p.air = unit(p.air / total);
    }
    p.crest = line.refrain && !line.ending && p.density < 0.62 && !recent_refrain;
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct Delivery {
    pub(crate) quiet: f32,
    pub(crate) energy: f32,
    pub(crate) accent: f32,
    pub(crate) onset: i32,
}

#[repr(C)]
pub struct Performance {
    last: i32,
    line: i32,
    hit: i32,
    onset: i32,
    energy: f32,
    quiet: f32,
    weight: f32,
}

impl Default for Performance {
    fn default() -> Self {
        Self {
            last: -1,
            line: -1,
            hit: -10_000,
            onset: -1,
            energy: 0.,
            quiet: 0.,
            weight: 0.,
        }
    }
}

#[no_mangle]
pub extern "C" fn mori_lyrics_delivery(
    perf: &mut Performance,
    line: &Row,
    position: i32,
    s: &Sound,
    out: &mut Delivery,
) {
    if position < perf.last || position - perf.last > 480 {
        *perf = Performance::default();
    }
    let step = if perf.last < 0 {
        16.
    } else {
        (position - perf.last) as f32
    };
    perf.last = position;
    let audible = s.available && s.age_ms <= 120 && !line.title;
    let strength = if audible {
        ramp((s.drive - 0.34) / 0.42)
    } else {
        0.
    };
    let quiet = if audible {
        (1. - ramp((s.drive - 0.19) / 0.35)) * (1. - 0.8 * s.rise)
    } else {
        0.
    };
    perf.quiet += (quiet - perf.quiet) * step / (355. + step);
    perf.energy += (strength - perf.energy) * step
        / ((if strength > perf.energy { 190. } else { 510. }) + step);
    let at = position - s.age_ms;
    if audible
        && !line.ending
        && !line.backing
        && !line.ensemble
        && line.time != perf.line
        && at - perf.hit >= 1400
        && s.age_ms <= 65
        && s.drive > 0.47
        && s.rhythm > 0.24
        && s.accent > 0.35
        && s.middle > 0.1
    {
        let mut note = line.time;
        if line.timed {
            note = -1;
            for w in line.words() {
                if w.end - w.start < 165 || w.start - at > 45 || at - w.start > 100 {
                    continue;
                }
                if note >= 0 {
                    note = -1;
                    break;
                }
                note = w.start;
            }
        }
        if note >= 0 && note - at <= 45 && at - note <= 100 {
            perf.hit = at;
            perf.onset = note;
            perf.line = line.time;
            perf.weight = unit(0.36 * s.rhythm + 0.32 * s.accent + 0.32 * s.drive);
        }
    }
    let age = position - perf.hit;
    let accent = if audible && perf.line == line.time && age < 420 {
        perf.weight * ramp(age as f32 / 95.) * ramp((420 - age) as f32 / 325.)
    } else {
        0.
    };
    *out = Delivery {
        quiet: perf.quiet,
        energy: perf.energy,
        accent,
        onset: perf.onset,
    };
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct Expression {
    pub(crate) sound: Sound,
    pub(crate) space: f32,
    pub(crate) split: i32,
    pub(crate) refrain: bool,
    pub(crate) ending: bool,
    pub(crate) title: bool,
    pub(crate) linked: bool,
    pub(crate) continuous: bool,
    pub(crate) phrases: bool,
    pub(crate) phrasing: Phrasing,
    pub(crate) emphasis_delay: f32,
    pub(crate) texture: f32,
    pub(crate) pickup: i32,
    pub(crate) delivery: Delivery,
}
#[repr(C)]
pub(crate) struct Phrase {
    pub(crate) first: i32,
    pub(crate) last: i32,
    pub(crate) time: i32,
    pub(crate) pulse: f32,
    pub(crate) arrival: f32,
    pub(crate) expression: Expression,
    pub(crate) timed: bool,
}

#[repr(C)]
pub struct WordPose {
    pub(crate) opacity: f32,
    pub(crate) light: f32,
    pub(crate) lift: f32,
    pub(crate) softness: f32,
    pub(crate) depth: f32,
    pub(crate) halo: f32,
}

const _: () = {
    use std::mem::{offset_of, size_of};
    assert!(size_of::<VocalFocus>() == 80 && offset_of!(VocalFocus, size) == 32);
    assert!(size_of::<Performance>() == 28);
    assert!(size_of::<Phrasing>() == 16 && size_of::<Delivery>() == 16);
    assert!(size_of::<Expression>() == 100 && offset_of!(Expression, phrasing) == 56);
    assert!(size_of::<Phrase>() == 124 && offset_of!(Phrase, timed) == 120);
    assert!(size_of::<WordPose>() == 24);
};

// Focus travels between real onsets. The settled baseline remains fixed.
#[no_mangle]
pub extern "C" fn mori_lyrics_word(
    phrase: &Phrase,
    start: i32,
    end: i32,
    order: f32,
    interval: f32,
) -> WordPose {
    let e = &phrase.expression;
    let s = &e.sound;
    let p = &e.phrasing;
    let d = &e.delivery;
    let space = unit(e.space);
    let room = 0.26 + 0.74 * space;
    let span = (phrase.last - phrase.first).max(1) as f32;
    let dt = (phrase.time - start) as f32;
    let duration = (end - start).max(1) as f32;
    let elapsed = (phrase.time - phrase.first) as f32;
    let remaining = (phrase.last - phrase.time) as f32;
    let timed = phrase.timed;
    let sung = timed && !e.phrases;
    let beat = if s.available {
        unit(0.46 * s.accent + 0.54 * s.rhythm)
    } else {
        unit(phrase.pulse) * 0.45
    };
    let drive = if s.available { s.drive } else { 0.32 };
    let short = if sung {
        1. - ramp((interval - 115.) / 245.)
    } else {
        1. - ramp((span - 730.) / 1970.)
    };
    let quick = unit(0.68 * short + 0.53 * p.density);
    let held = if sung {
        ramp((duration - 400.) / 540.)
    } else {
        0.
    };
    let open = unit(0.32 * p.air + 0.68 * p.legato + 0.45 * held) * (1. - 0.78 * quick);
    let chorus = if e.refrain { 0.28 + 0.72 * drive } else { 0. };
    let quiet = d.quiet * space;
    let reading = room * (1. - 0.61 * p.density) * (1. - 0.32 * quiet);
    let strength = reading * (0.52 + 0.28 * open + 0.15 * chorus + 0.12 * s.rise);
    let lyrical = open * (1. - quick) * (1. - d.energy * 0.68) * space;
    let precise = if sung {
        ramp((p.density - 0.48) / 0.42) * short
    } else {
        0.
    };
    let accented = if sung { start == d.onset } else { order < 0.01 };
    let accent = if accented {
        d.accent * space * (1. - p.density * 0.75)
    } else {
        0.
    };

    let natural = 263. + 76. * open - 164. * quick + 22. * lyrical;
    let lead = if timed {
        natural - precise * (natural - (interval * 0.66).max(65.)).max(0.)
    } else {
        0.
    };
    let groups = if e.title {
        455.
    } else {
        295. - 164. * p.density + 34. * open
    };
    let age = if timed {
        dt + lead
    } else {
        elapsed - order * groups.min(span * 0.106)
    };
    let entrance = if timed {
        lead + 58. - 32. * quick
    } else {
        (if e.title {
            625.
        } else {
            265. - 115. * quick + 65. * open
        })
        .min(span * 0.19)
    };
    let focus = settle(age / entrance);
    let mut visible = ramp(age / (entrance * 0.77));
    if !timed && order < 0.01 && !e.title {
        let cut = if e.linked { 0.62 } else { 0.44 };
        visible = cut + (1. - cut) * visible;
    }
    if e.linked && timed && order < 0.01 && start - phrase.first <= 180 {
        visible = visible.max(0.56)
    }
    if e.pickup > 0 && phrase.time - phrase.first < e.pickup {
        let t = elapsed / e.pickup as f32;
        let hint = 0.22 * ramp(t / 0.44);
        if timed && order < 0.01 && start <= phrase.first + e.pickup + 45 {
            visible = visible.max(hint)
        }
        visible = visible.min(hint + 0.78 * ramp((t - 0.44) / 0.56));
    }
    let voiced = dt - e.emphasis_delay * (1. - quick);
    let onset = if sung {
        ramp((voiced + 94. - 52. * quick) / (134. - 72. * quick))
    } else {
        0.
    };
    let sustain = onset * ramp((duration + 170. - 89. * quick - voiced) / (235. - 118. * quick));
    let note = unit(voiced / duration);
    let breath = if held > 0. && note < 1. {
        held * sustain * (PI * note).sin()
    } else {
        0.
    };
    let tail = if timed {
        ramp((dt - duration + 15.) / (460. - 175. * quick + 140. * lyrical - 65. * precise))
    } else {
        0.
    };
    let recede = tail * space * (1. - 0.46 * quick);
    let age_in_phrase = unit(elapsed / span);
    let arc = 4. * age_in_phrase * (1. - age_in_phrase);
    let crest = if p.crest && !e.title {
        ramp(elapsed / 740.) * ramp(remaining / 850.) * space
    } else {
        0.
    };
    let voice = if s.available { s.voice } else { 0.25 };
    let body = if sung {
        sustain
    } else {
        0.28 + 0.25 * arc + 0.16 * voice
    };

    let exit_target = if e.ending {
        1070.
    } else if e.title {
        640.
    } else if e.continuous {
        156. - 74. * quick
    } else {
        306. + 89. * open - 146. * quick
    };
    let linger = if e.continuous || e.title || e.ending {
        0.
    } else {
        90. * lyrical - 50. * precise
    };
    let mut exit = (span * if e.ending { 0.44 } else { 0.32 }).min(exit_target + linger);
    if timed {
        exit = exit.min(((phrase.last - start) as f32 * 0.63).max(54.));
    }
    let release = ramp(1. - remaining / exit + (0.5 - order) * (0.15 + 0.07 * open));
    let fall = release
        * if e.continuous {
            0.59 - 0.10 * quick
        } else {
            1.
        };
    let pickup = if e.linked { 0.84 } else { 0.66 };
    let opacity = visible
        * (1. - fall)
        * (0.985 + 0.015 * body - 0.034 * tail - 0.074 * recede)
        * (pickup + (1. - pickup) * settle(phrase.arrival * 1.85));
    let light = unit(
        0.105
            + 0.31 * body
            + (0.067 + 0.115 * lyrical) * breath
            + 0.035 * arc
            + strength * (0.045 * beat * body + 0.045 * voice + 0.039 * s.rise + 0.049 * chorus)
            + 0.043 * crest
            + 0.135 * accent
            + 0.045 * d.energy * sustain * reading,
    );
    let lift = room * ((0.068 - 0.042 * quick + 0.016 * open) * (focus - 1.) + 0.024 * fall);
    let depth = -reading * (0.012 * (1. - focus) + 0.009 * fall);
    let softness = unit(
        (1. - 0.54 * precise - 0.14 * quiet)
            * (room
                * ((0.86 - 0.29 * quick) * (1. - focus)
                    + 0.034 * tail
                    + (0.73 + 0.17 * open) * fall)
                + 0.143 * recede),
    );
    let halo = unit(
        0.115
            + strength * (0.26 * light + 0.072 * breath + 0.052 * chorus + 0.042 * arc)
            + 0.064 * crest
            - 0.052 * recede
            - 0.045 * quiet
            - 0.035 * precise,
    );
    WordPose {
        opacity,
        light,
        lift,
        softness,
        depth,
        halo,
    }
}
