//! One fixed DirectWrite compositor per enabled desktop lyric overlay.
//! A duet may add an independent voice; a solo allocates no partner surface.

pub(super) mod desktop;
mod engine;
mod overlay;
use super::{
    key, letter,
    pagination::{tracking, whitespace, Mark, Page},
    Line, View,
};
use crate::{
    motion::smooth as ramp,
    performance::{mori_lyrics_word, settle, Expression, Phrase, Phrasing, WordPose},
    pixels::{Hue, Image, InkStyle, Mask, Plane},
    timeline::Cue,
};
use engine::{Engine, Surface};
use std::ffi::c_void;
use windows::Win32::Graphics::DirectWrite::IDWriteTextLayout;

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Style {
    em: f32,
    max_width: i32,
    side: i32,
    above: i32,
    below: i32,
    motion: bool,
}

#[repr(C)]
pub struct Cover {
    bgra: *const u8,
    bytes: usize,
    mean: Hue,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Passage {
    first: i32,
    after: i32,
    width_em: f32,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Point {
    x: i32,
    y: i32,
}

const _: () = {
    assert!(std::mem::size_of::<Cover>() == 32);
    assert!(std::mem::size_of::<Style>() == 24);
    assert!(std::mem::size_of::<Passage>() == 12);
};

fn hue(red: i32, green: i32, blue: i32) -> Hue {
    Hue { red, green, blue }
}
impl Cover {
    /// Only sample the already decoded, 160px premultiplied album thumbnail.
    /// Nothing from that texture is retained except one tint.
    unsafe fn glow(&self) -> Hue {
        let fallback = hue(255, 223, 187);
        if self.bgra.is_null() || self.bytes != 160 * 160 * 4 {
            return fallback;
        }
        let pixels = unsafe { std::slice::from_raw_parts(self.bgra, self.bytes) };
        let mut buckets = [[0i32; 4]; 6];
        for y in (8..160).step_by(16) {
            for x in (8..160).step_by(16) {
                let i = 4 * (y * 160 + x);
                let (r, g, b) = (
                    i32::from(pixels[i + 2]),
                    i32::from(pixels[i + 1]),
                    i32::from(pixels[i]),
                );
                let lo = r.min(g).min(b);
                let hi = r.max(g).max(b);
                if pixels[i + 3] < 216 || hi < 48 || hi - lo < 24 || lo > 216 {
                    continue;
                }
                let sector = if hi == r {
                    if g >= b {
                        0
                    } else {
                        5
                    }
                } else if hi == g {
                    if r > b {
                        1
                    } else {
                        2
                    }
                } else if g > r {
                    3
                } else {
                    4
                };
                let bucket = &mut buckets[sector];
                let weight = 144.min(hi - lo);
                bucket[0] += r * weight;
                bucket[1] += g * weight;
                bucket[2] += b * weight;
                bucket[3] += weight;
            }
        }
        let best = buckets
            .iter()
            .skip(1)
            .fold(&buckets[0], |a, b| if b[3] > a[3] { b } else { a });
        let (r, g, b) = if best[3] >= 240 {
            (best[0] / best[3], best[1] / best[3], best[2] / best[3])
        } else {
            (self.mean.red, self.mean.green, self.mean.blue)
        };
        let lo = r.min(g).min(b);
        let hi = r.max(g).max(b);
        if hi - lo < 24 {
            return fallback;
        }
        let tint = |n: i32| 164 + (n - lo) * 91 / (hi - lo);
        hue(tint(r), tint(g), tint(b))
    }
}

fn echo_start(line: &Line) -> Option<usize> {
    if !line.backing || line.harmony.is_empty() {
        return None;
    }
    let echo = key(&line.harmony);
    if echo.is_empty() {
        return None;
    }
    let mut n = echo.len();
    for (pos, &c) in line.text.iter().enumerate().rev() {
        if let Some(ch) = letter(c) {
            n -= 1;
            if ch != echo[n] {
                return None;
            }
            if n == 0 {
                return Some(pos);
            }
        }
    }
    None
}

fn unwrap_parentheses(line: &mut Line) {
    let Some(a) = line.text.iter().position(|x| *x != 32) else {
        return;
    };
    let Some(b) = line.text.iter().rposition(|x| *x != 32) else {
        return;
    };
    if b <= a + 1 || !matches!((line.text[a], line.text[b]), (0xff08, 0xff09) | (40, 41)) {
        return;
    }
    let begin = a as u32 + 1;
    let end = b as u32;
    line.words.retain_mut(|w| {
        let lo = begin.max(w.offset);
        let hi = end.min(w.offset + w.length);
        if lo >= hi {
            return false;
        }
        w.offset = lo - begin;
        w.length = hi - lo;
        true
    });
    line.text.truncate(b);
    line.text.drain(..a + 1);
}

fn incline(side: i32) -> f32 {
    if side == 0 {
        0.
    } else {
        -0.083
    }
}
#[derive(Default)]
struct Glyph {
    mark: Mark,
    image: Image,
    ready: bool,
}

struct Voice {
    origin: Point,
    answer_opacity: f32,
    line: Line,
    style: Style,
    pages: Vec<Page>,
    images: Vec<Glyph>,
    source: Option<Surface>,
    plane: Plane,
    pending: usize,
    page: i32,
    first: i32,
    last: i32,
    timed: bool,
    glow: Hue,
    phrasing: Phrasing,
    echo: Option<usize>,
    linked: bool,
    continuous: bool,
    tracking: f32,
    pickup: i32,
}
impl Default for Voice {
    fn default() -> Self {
        Self {
            origin: Point::default(),
            answer_opacity: 0.,
            line: Line::default(),
            style: Style::default(),
            pages: vec![],
            images: vec![],
            source: None,
            plane: Plane::default(),
            pending: 0,
            page: -1,
            first: 0,
            last: 0,
            timed: false,
            glow: hue(255, 223, 187),
            phrasing: Phrasing::default(),
            echo: None,
            linked: false,
            continuous: false,
            tracking: 0.,
            pickup: 0,
        }
    }
}

impl Voice {
    fn render_page(
        &mut self,
        engine: &mut Engine,
        index: usize,
        layout: Option<IDWriteTextLayout>,
    ) -> Option<()> {
        let mut page = *self.pages.get(index)?;
        let line = &self.line;
        while page.end > page.begin && whitespace(*line.text.get(page.end as usize - 1)?) {
            page.end -= 1;
        }
        while page.begin < page.end && whitespace(*line.text.get(page.begin as usize)?) {
            page.begin += 1;
        }
        if page.begin >= page.end {
            return None;
        }
        engine.ensure()?;
        let value = line.text.get(page.begin as usize..page.end as usize)?;
        let layout = if let Some(layout) =
            layout.filter(|_| page.begin == 0 && page.end as usize == line.text.len())
        {
            layout
        } else {
            engine.layout(value, self.style.em, self.tracking)?
        };
        let metrics = engine::measure(&layout)?;
        let (width, height) = (metrics.width, metrics.height);
        if width <= 0. || height <= 0. {
            return None;
        }
        let ss = if width < 1900. { 2 } else { 1 };
        let plane = Plane {
            width,
            height,
            em: self.style.em,
            pad: (0.66 * self.style.em).ceil() as i32 + 2,
            ss,
            slope: incline(self.style.side),
        };
        let mask = engine.mask(&layout, &metrics, ss)?;
        let mut marks = engine::marks(&layout, line, page, width);
        self.timed = !marks.is_empty();
        self.first = page.at;
        self.last = self.pages.get(index + 1)?.at;
        if !self.timed && self.style.motion {
            marks = engine::groups(&layout, value, width, self.style.em, self.first, self.last);
        }
        if marks.is_empty() {
            marks.push(Mark {
                left: 0.,
                right: width,
                start: self.first,
                end: self.last,
                echo_start: -1,
                echo_end: -1,
                ..Default::default()
            });
        }
        if let Some(echo) = self.echo.filter(|_| self.timed) {
            let prefix = line
                .harmony
                .iter()
                .position(|ch| !" （(「“".encode_utf16().any(|n| n == *ch));
            for m in &mut marks {
                if (m.offset as usize) < echo {
                    continue;
                }
                m.echo_start = line.harmony_start;
                m.echo_end = line.harmony_end;
                if let Some(prefix) = prefix {
                    let pos = prefix + m.offset as usize - echo;
                    if let Some(w) = line.harmony_words.iter().find(|w| {
                        pos >= w.offset as usize && pos < ((w.offset + w.length) as usize)
                    }) {
                        m.echo_start = w.start;
                        m.echo_end = w.end;
                    }
                }
            }
        }
        self.pending = marks.len();
        self.images.resize_with(marks.len(), Glyph::default);
        for (glyph, mark) in self.images.iter_mut().zip(marks) {
            glyph.mark = mark;
            glyph.ready = false;
        }
        self.plane = plane;
        self.source = Some(mask);
        self.page = index as i32;
        Some(())
    }
    fn turn(
        &mut self,
        engine: &mut Engine,
        position: i32,
        layout: Option<IDWriteTextLayout>,
    ) -> Option<()> {
        if self.pages.len() < 2 {
            return None;
        }
        let i = self.pages[..self.pages.len() - 1]
            .partition_point(|p| p.at <= position)
            .saturating_sub(1);
        if self.page == i as i32 {
            Some(())
        } else {
            self.render_page(engine, i, layout)
        }
    }
    fn prepare(
        &mut self,
        engine: &mut Engine,
        active: Cue,
        position: i32,
        style: Style,
        glow: Hue,
    ) -> Option<()> {
        self.style = style;
        self.glow = if self.line.alternate {
            hue(
                (glow.red * 3 + glow.blue) / 4,
                glow.green,
                (glow.blue * 2 + 255) / 3,
            )
        } else {
            glow
        };
        self.pickup = if !self.linked
            && !self.line.title
            && self.answer_opacity == 0.
            && active.start >= 1500
            && active.start - active.enter >= 320
        {
            active.start - active.enter
        } else {
            0
        };
        self.page = -1;
        self.tracking = tracking(&self.line.text);
        let layout = engine.layout(&self.line.text, self.style.em, self.tracking)?;
        self.pages = engine::pages(&layout, &self.line, active, self.style.max_width)?;
        self.turn(engine, position, Some(layout))
    }
    fn animating(&self, time: i32) -> bool {
        if !self.style.motion {
            return false;
        }
        if time - self.first < 590 || self.last - time < if self.line.ending { 1100 } else { 420 } {
            return true;
        }
        if self.line.ensemble
            && self.line.backing
            && time >= self.line.harmony_start
            && time < self.line.harmony_start + 450
        {
            return true;
        }
        self.timed
            && self.images.iter().any(|g| {
                let m = g.mark;
                (m.start - 370..m.start + 195).contains(&time)
                    || (m.end - 140..m.end + 310).contains(&time)
                    || m.echo_start >= 0 && (m.echo_start - 70..m.echo_end + 140).contains(&time)
            })
    }
    fn at_break(&self, time: i32) -> bool {
        if self.page < 0 || time < self.first || time >= self.last {
            return true;
        }
        if !self.timed || self.line.backing {
            return false;
        }
        let words = &self.line.words;
        let index = words.partition_point(|w| w.start <= time);
        if index == 0 || index == words.len() {
            return false;
        }
        let left = words[index - 1].end;
        let right = words[index].start;
        right - left >= 280 && time >= left + 50 && time <= right - 140
    }

    fn draw(
        &mut self,
        output: &mut Surface,
        time: i32,
        pulse: f32,
        mut arrival: f32,
        dark: bool,
        mut e: Expression,
        opacity: f32,
    ) {
        let answer = self.answer_opacity > 0.;
        if answer {
            e.emphasis_delay = 0.;
            e.delivery.accent = 0.;
            e.space *= 0.68;
            arrival = ((time - self.first) as f32 / 265.).max(0.);
        }
        let line = &self.line;
        e.refrain = line.refrain;
        e.ending = line.ending && self.page + 2 == self.pages.len() as i32;
        e.title = line.title;
        e.phrases = line.phrases;
        e.phrasing = self.phrasing;
        if self.page != 0 {
            e.phrasing.crest = false;
        }
        e.pickup = if self.page == 0 { self.pickup } else { 0 };
        e.linked = self.linked || self.page > 0;
        e.continuous = self.continuous || self.page + 2 < self.pages.len() as i32;
        let phrase = Phrase {
            first: self.first,
            last: self.last,
            time,
            pulse,
            arrival,
            expression: e,
            timed: self.timed,
        };
        let join_at = if line.backing && !line.harmony.is_empty() {
            line.start.max(line.harmony_start)
        } else {
            line.start
        };
        let join = if line.ensemble && self.style.motion {
            ramp((time - join_at) as f32 / 430.)
                * ramp((self.pages.last().map_or(time, |p| p.at) - time) as f32 / 400.)
                * (0.58 + 0.42 * e.space)
        } else {
            0.
        };
        let cool = if answer {
            1.
        } else if line.alternate {
            0.43
        } else {
            0.
        };
        let (w, h) = (output.w, output.h);
        let pixels = output.pixels_mut();
        for g in &mut self.images {
            let m = g.mark;
            if self.timed && self.style.motion && time - m.start < -480 {
                continue;
            }
            if !g.ready {
                let Some(mask) = &self.source else { continue };
                g.image.prepare(
                    Mask {
                        pixels: mask.pixels(),
                        w: mask.w as usize,
                        h: mask.h as usize,
                    },
                    &self.plane,
                    m.left,
                    m.right,
                );
                g.ready = true;
                self.pending = self.pending.saturating_sub(1);
                if self.pending == 0 {
                    self.source = None;
                }
            }
            let mut pose = if self.style.motion {
                mori_lyrics_word(&phrase, m.start, m.end, m.order, m.interval)
            } else {
                WordPose {
                    opacity: 1.,
                    light: 0.,
                    lift: 0.,
                    softness: 0.,
                    depth: 0.,
                    halo: 0.,
                }
            };
            pose.opacity *= opacity;
            let x =
                (self.origin.x + self.plane.pad) as f32 + (m.left + m.right) * 0.5 - w as f32 * 0.5;
            let ink = if e.split != 0 && x.abs() > self.style.em * 0.28 {
                if x < 0. {
                    e.split < 0
                } else {
                    e.split > 0
                }
            } else {
                dark
            };
            let mut tint = self.glow;
            if answer {
                let entry = if self.style.motion {
                    settle(((time - line.start) as f32 + 20.) / 185.)
                } else {
                    1.
                };
                pose.opacity *= self.answer_opacity * entry;
                pose.lift *= 0.45;
                pose.halo *= 0.56;
                tint = hue(191, 215, 245);
            } else if line.ensemble && self.style.motion {
                pose.opacity = (pose.opacity * (0.94 + 0.06 * join)).clamp(0., 1.);
                pose.light = (pose.light + 0.13 * join).clamp(0., 1.);
                pose.softness *= 1. - 0.58 * join;
            } else if self.style.motion && m.echo_start >= 0 {
                let response = ramp(((time - m.echo_start) as f32 + 46.) / 120.)
                    * ramp((m.echo_end + 145 - time) as f32 / 196.)
                    * e.space;
                pose.halo = (pose.halo + 0.092 * response).clamp(0., 1.);
                pose.light = (pose.light + 0.13 * response).clamp(0., 1.);
                pose.softness *= 1. - 0.73 * response;
                pose.depth *= 1. - 0.4 * response;
                pose.opacity = (pose.opacity * (1. + 0.055 * response)).clamp(0., 1.);
                tint.blue = (tint.blue + (16. * response).round() as i32).min(255);
            } else if !self.timed && self.echo.is_some() && self.style.motion {
                let response = ramp((time - line.harmony_start) as f32 / 160.)
                    * ramp((line.harmony_end + 90 - time) as f32 / 220.);
                pose.light = (pose.light + 0.09 * response).clamp(0., 1.);
            }
            if self.style.motion && !line.title {
                let warmth = (e.sound.bass - e.sound.air) * e.space * 0.42;
                tint.blue = (tint.blue - (warmth * 22.).round() as i32).clamp(154, 255);
                tint.red = (tint.red + (warmth * 13.).round() as i32).clamp(170, 255);
            }
            let accented = if self.timed {
                m.start == e.delivery.onset
            } else {
                m.order < 0.01
            };
            let accent = if accented {
                0.26 * e.delivery.accent * e.space * (1. - e.phrasing.density)
            } else {
                0.
            };
            let ink = InkStyle {
                hue: tint,
                dark: ink,
                texture: e.texture,
                cool,
                join: join.max(accent),
            };
            g.image.draw(
                pixels,
                w,
                h,
                self.origin.x,
                self.origin.y,
                &pose,
                self.style.em,
                &ink,
            );
        }
    }
}

#[derive(Default)]
pub struct Painter {
    engine: Engine,
    output: Surface,
    lead: Voice,
    answer: Option<Box<Voice>>,
    offset: i32,
    lead_release: i32,
}
impl Painter {
    fn layout(&mut self) -> bool {
        let w = self.lead.plane.width();
        let h = self.lead.plane.height();
        self.lead.origin = Point::default();
        self.offset = 0;
        let Some(answer) = &mut self.answer else {
            return self.output.resize(w, h);
        };
        let style = &self.lead.style;
        let rw = answer.plane.width();
        let rh = answer.plane.height();
        let room = (style.max_width + 2 * self.lead.plane.pad - rw) / 2;
        let inset = ((style.em * 2.85).round() as i32).min(room.max(0));
        let dx = if style.side > 0 { -inset } else { inset };
        let slope = (incline(style.side) * dx as f32).round() as i32;
        let gap = (style.em * if self.lead.line.parallel { 1.42 } else { 1.35 }).round() as i32;
        let mut dy = gap + slope;
        if style.below != 0 && dy + rh / 2 > style.below {
            dy = -gap + slope;
        }
        let top = (-h / 2).min(dy - rh / 2);
        let bottom = (h / 2).max(dy + rh / 2);
        let width = w.max(rw + 2 * inset);
        let height = bottom - top;
        if (style.above != 0 && -top > style.above)
            || (style.below != 0 && bottom > style.below)
            || !self.output.resize(width, height)
        {
            self.answer = None;
            return self.output.resize(w, h);
        }
        self.lead.origin = Point {
            x: (width - w) / 2,
            y: -top - h / 2,
        };
        answer.origin = Point {
            x: (width - rw) / 2 + dx,
            y: -top + dy - rh / 2,
        };
        self.offset = height / 2 + top;
        true
    }

    fn prepare(
        &mut self,
        line: Line,
        previous: Option<Line>,
        cue: Cue,
        position: i32,
        style: Style,
        context: &Context,
        tint: Hue,
    ) -> Option<()> {
        if cue.index < 0
            || !(1.0..=512.).contains(&style.em)
            || style.max_width <= 0
            || style.max_width > 65536
        {
            return None;
        }
        self.engine.ensure()?;
        self.answer = None;
        self.lead_release = 0;
        self.lead.line = line;
        self.lead.linked = context.linked;
        self.lead.continuous = context.continuous;
        self.lead.phrasing = if style.motion {
            context.phrasing
        } else {
            Phrasing::default()
        };
        let line = &mut self.lead.line;
        self.lead.echo = echo_start(line);
        let mut shared = false;
        if let Some(pos) = self.lead.echo {
            let full = line.text[..pos].iter().all(|c| letter(*c).is_none());
            let together = line
                .words
                .iter()
                .any(|w| w.offset as usize == pos && w.start.abs_diff(line.harmony_start) <= 140);
            shared = together
                || full
                    && (line.parallel
                        || line.end > line.harmony_start && line.harmony_start <= line.start + 350);
            if shared {
                line.ensemble = true;
                self.lead.echo = None;
            }
        }
        self.lead
            .prepare(&mut self.engine, cue, position, style, tint)?;
        let line = &mut self.lead.line;
        let previous = previous.filter(|p| {
            !line.backing
                && !line.ensemble
                && !line.title
                && p.parallel
                && p.harmony_end > cue.start + 120
                && p.voice == line.voice
                && p.alternate == line.alternate
                && !p.harmony.is_empty()
                && echo_start(p).is_none()
                && key(&p.harmony) != key(&line.text)
        });
        let other =
            if line.backing && !line.harmony.is_empty() && !shared && self.lead.echo.is_none() {
                Some((
                    line.harmony_start,
                    line.harmony_end,
                    line.parallel,
                    std::mem::take(&mut line.harmony),
                    std::mem::take(&mut line.harmony_words),
                ))
            } else {
                previous.map(|p| {
                    (
                        p.harmony_start,
                        p.harmony_end,
                        p.parallel,
                        p.harmony,
                        p.harmony_words,
                    )
                })
            };
        if let Some((start, end, parallel, text, words)) = other.filter(|part| part.0 < cue.end) {
            let until = if end > start { end } else { cue.end };
            if until > cue.enter && until > start {
                let outlasts =
                    line.end > line.start && until > line.end + 360 && start <= line.end + 110;
                let mut layer = Box::new(Voice::default());
                layer.line = Line {
                    start,
                    end: until,
                    text,
                    words,
                    ending: outlasts && line.ending,
                    ..Line::default()
                };
                unwrap_parentheses(&mut layer.line);
                let mut answer_style = style;
                answer_style.em *= if parallel { 0.91 } else { 0.84 };
                answer_style.max_width =
                    ((style.max_width as f32 * if parallel { 0.95 } else { 0.84 }).round() as i32)
                        .max(1);
                layer.answer_opacity = if parallel { 0.89 } else { 0.82 };
                if outlasts {
                    self.lead_release = line.end + if style.motion { 200 } else { 0 };
                }
                let end = (until + if style.motion { 220 } else { 0 }).max(if outlasts {
                    cue.end
                } else {
                    0
                });
                let active = Cue {
                    index: 0,
                    start,
                    end,
                    enter: start,
                };
                if !layer.line.text.is_empty()
                    && layer
                        .prepare(&mut self.engine, active, position, answer_style, tint)
                        .is_some()
                {
                    self.answer = Some(layer);
                }
            }
        }
        self.layout().then_some(())
    }
    fn turn(&mut self, position: i32) -> bool {
        let before = self.lead.page;
        let response = self.answer.as_ref().map_or(-1, |l| l.page);
        if self.lead.turn(&mut self.engine, position, None).is_none() {
            return false;
        }
        if self
            .answer
            .as_mut()
            .is_some_and(|l| l.turn(&mut self.engine, position, None).is_none())
        {
            self.answer = None;
        }
        before == self.lead.page && response == self.answer.as_ref().map_or(-1, |l| l.page)
            || self.layout()
    }
    fn response_page(&self, time: i32) -> i32 {
        self.answer
            .as_ref()
            .filter(|l| time >= l.line.start && l.pages.last().is_some_and(|p| time < p.at))
            .map_or(-1, |l| l.page)
    }
    fn paint(
        &mut self,
        time: i32,
        pulse: f32,
        arrival: f32,
        dark: bool,
        expression: Expression,
    ) -> bool {
        if self.lead.page < 0 || self.output.bits.is_null() {
            return false;
        }
        self.output.pixels_mut().fill(0);
        if self.response_page(time) >= 0 {
            if let Some(answer) = &mut self.answer {
                answer.draw(&mut self.output, time, pulse, 1., dark, expression, 1.)
            }
        }
        let hold = if self.answer.is_some() && self.lead_release != 0 {
            if self.lead.style.motion {
                ramp((self.lead_release - time) as f32 / 255.)
            } else if time < self.lead_release {
                1.
            } else {
                0.
            }
        } else {
            1.
        };
        if hold > 0. {
            self.lead.draw(
                &mut self.output,
                time,
                pulse,
                arrival,
                dark,
                expression,
                hold,
            );
        }
        true
    }
}

#[repr(C)]
pub struct Context {
    phrasing: Phrasing,
    linked: bool,
    continuous: bool,
}
const _: () = assert!(std::mem::size_of::<Context>() == 20);

#[no_mangle]
pub extern "C" fn mori_lyrics_painter_new() -> *mut Painter {
    Box::into_raw(Box::new(Painter::default()))
}

/// # Safety
/// Drop once after all leases on the painter DC and pixel buffer are released.
#[no_mangle]
pub unsafe extern "C" fn mori_lyrics_painter_drop(p: *mut Painter) {
    if !p.is_null() {
        drop(unsafe { Box::from_raw(p) });
    }
}

/// # Safety
/// Up to three consecutive score views are borrowed until this call returns.
#[no_mangle]
pub unsafe extern "C" fn mori_lyrics_measure(
    p: &mut Painter,
    rows: *const View,
    n: usize,
    index: i32,
    out: &mut Passage,
) {
    *out = Passage {
        first: index,
        after: index.saturating_add(1),
        width_em: 0.,
    };
    let Some(lines) = (unsafe { super::read(rows, n, 3) }) else {
        return;
    };
    if lines.is_empty() || index < 0 || lines[0].flags & 8 != 0 || p.engine.ensure().is_none() {
        return;
    }
    let mut widths = [0f32; 3];
    let mut count = 0;
    for (i, line) in lines.iter().enumerate() {
        if line.flags & 8 != 0 || line.text_n == 0 || line.start - lines[0].start > 10000 {
            break;
        }
        if i > 0 {
            let before = &lines[i - 1];
            if (before.end > before.start && line.start - before.end > 1450)
                || ((line.flags ^ before.flags) & 2 != 0)
            {
                break;
            }
        }
        let Some(text) = (unsafe { super::read(line.text, line.text_n, 16384) }) else {
            break;
        };
        let Some(metrics) = p
            .engine
            .layout(text, 48., tracking(text))
            .and_then(|layout| engine::measure(&layout))
        else {
            break;
        };
        widths[count] = metrics.width / 48.;
        count += 1;
        out.after = index + count as i32;
    }
    if count > 0 {
        widths[..count].sort_by(f32::total_cmp);
        let typical = if count == 1 {
            0.78 * widths[0]
        } else {
            widths[(count - 1) / 2]
        };
        out.width_em = 20f32.min((0.53 * widths[count - 1]).max(typical));
    }
}

/// # Safety
/// The supplied views and optional 160px cover are immutable and valid
/// during this call; only the selected text and tint are kept afterward.
#[no_mangle]
pub unsafe extern "C" fn mori_lyrics_prepare(
    p: &mut Painter,
    current: &View,
    previous: *const View,
    cue: Cue,
    position: i32,
    style: &Style,
    context: &Context,
    cover: &Cover,
) -> bool {
    let Some(line) = (unsafe { current.to_line() }) else {
        return false;
    };
    let previous = unsafe { previous.as_ref() }.and_then(|v| unsafe { v.to_line() });
    let tint = unsafe { cover.glow() };
    p.prepare(line, previous, cue, position, *style, context, tint)
        .is_some()
}
#[no_mangle]
pub extern "C" fn mori_lyrics_page_turn(p: &mut Painter, time: i32) -> bool {
    p.turn(time)
}
#[no_mangle]
pub extern "C" fn mori_lyrics_paint(
    p: &mut Painter,
    time: i32,
    pulse: f32,
    arrival: f32,
    dark: bool,
    e: &Expression,
) -> bool {
    p.paint(time, pulse, arrival, dark, *e)
}
#[no_mangle]
pub extern "C" fn mori_lyrics_animate(p: &Painter, time: i32) -> bool {
    p.lead.animating(time)
        || p.response_page(time) >= 0
            && (p.answer.as_ref().is_some_and(|l| l.animating(time))
                || p.lead.style.motion
                    && p.lead_release != 0
                    && (p.lead_release - 255..p.lead_release).contains(&time))
}
#[no_mangle]
pub extern "C" fn mori_lyrics_voices(p: &Painter, time: i32) -> i32 {
    let page = p.response_page(time);
    if page < 0 {
        -1
    } else {
        2 * page + i32::from(p.lead_release != 0 && time >= p.lead_release)
    }
}
#[no_mangle]
pub extern "C" fn mori_lyrics_break(p: &Painter, time: i32) -> bool {
    p.lead.at_break(time)
}
#[no_mangle]
pub extern "C" fn mori_lyrics_page(p: &Painter) -> i32 {
    p.lead.page
}
#[no_mangle]
pub extern "C" fn mori_lyrics_offset(p: &Painter) -> i32 {
    p.offset
}
#[no_mangle]
pub extern "C" fn mori_lyrics_dc(p: &Painter) -> *mut c_void {
    p.output.dc
}
#[no_mangle]
pub extern "C" fn mori_lyrics_pixels(p: &Painter) -> *mut u8 {
    p.output.bits.cast()
}
#[no_mangle]
pub extern "C" fn mori_lyrics_size(p: &Painter) -> Point {
    Point {
        x: p.output.w,
        y: p.output.h,
    }
}
