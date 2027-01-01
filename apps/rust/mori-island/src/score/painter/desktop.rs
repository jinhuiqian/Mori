//! Score preparation and display for the standalone desktop. Keep the single
//! DirectWrite compositor and the same row timing rules as the original host.
use super::super::{arrange, finish, parse, Sheet, Word, BACKING};
use super::*;
use crate::{
    layout::Rect,
    performance::mori_lyrics_phrasing,
    timeline::{mori_lyrics_cue, Row},
};
use std::collections::HashMap;
use windows::{
    core::{Interface, HSTRING},
    Data::Xml::Dom::*,
};
#[derive(Default, Clone)]
pub struct Score(Sheet);

#[derive(Default)]
struct ReadingClock {
    last: Option<u64>,
    rate: f64,
    pid: u32,
    media: f64,
}
impl ReadingClock {
    fn position(&mut self, raw: i32, now: u64, rate: f64, pid: u32) -> (i32, bool) {
        let dt = self
            .last
            .and_then(|t| now.checked_sub(t))
            .map_or(-1., |v| v as f64);
        let predicted = self.media + dt * rate;
        let jump = self.last.is_none()
            || dt < 0.
            || self.rate != rate
            || self.pid != pid
            || (raw as f64 - predicted).abs() >= 140.;
        self.pid = pid;
        self.rate = rate;
        self.last = Some(now);
        (
            crate::timeline::mori_lyrics_clock(&mut self.media, raw, dt, rate, jump),
            jump,
        )
    }
}
fn string(field: &XmlElement, name: &str) -> String {
    field
        .GetAttribute(&HSTRING::from(name))
        .map(|s| s.to_string_lossy())
        .unwrap_or_default()
}
fn times(e: &XmlElement) -> (i32, i32) {
    let read = |k| parse::milliseconds(&string(e, k).encode_utf16().collect::<Vec<_>>());
    let t = read("begin").unwrap_or(-1);
    (
        t,
        read("end")
            .or_else(|| {
                read("dur")
                    .filter(|d| t >= 0 && (1..=120_000).contains(d))
                    .and_then(|d| t.checked_add(d))
                    .filter(|v| *v <= 86_400_000)
            })
            .unwrap_or(-1),
    )
}
fn auxiliary(s: &str) -> bool {
    matches!(
        s,
        "x-translation" | "x-roman" | "x-transliteration" | "x-romanization" | "x-phonetic"
    )
}
fn spans(node: &IXmlNode, line: &mut Line, depth: u32) -> Option<()> {
    if depth > 32 {
        return None;
    }
    let children = node.ChildNodes().ok()?;
    for i in 0..children.Length().ok()? {
        let child = children.Item(i).ok()?;
        if line.text.len() > 8192 || line.words.len() > 2048 {
            return None;
        }
        let tag = child.NodeName().ok()?.to_string_lossy();
        match tag.rsplit(':').next()? {
            "#text" | "#cdata-section" => line.append(child.InnerText().ok()?.as_wide(), -1, -1),
            "br" => line.append(&[32], -1, -1),
            "span" => {
                let el = child.cast::<XmlElement>().ok()?;
                let role = string(&el, "ttm:role");
                if auxiliary(&role) {
                    continue;
                }
                let (a, b) = times(&el);
                if role == "x-bg" && line.voice != BACKING {
                    let mut other = Line {
                        voice: BACKING,
                        start: if a >= 0 { a } else { line.start },
                        end: if b > a { b } else { line.end },
                        ..Default::default()
                    };
                    spans(&child, &mut other, depth + 1)?;
                    if other.text.is_empty() {
                        continue;
                    }
                    if let (Some(first), Some(last)) = (other.words.first(), other.words.last()) {
                        other.start = first.start;
                        other.end = last.end;
                    }
                    if other.start < 0
                        || other.end <= other.start
                        || other.end - other.start > 120_000
                    {
                        continue;
                    }
                    if line.backing {
                        // Distinct answers in the same lead line each have
                        // their own timing and offsets into the joined text.
                        let shift = line.harmony.len() + 1;
                        if other.start < line.harmony_end || shift + other.text.len() > 512 {
                            continue;
                        }
                        line.harmony.push(32);
                        line.harmony.extend(other.text);
                        for mut word in other.words {
                            word.offset += shift as u32;
                            line.harmony_words.push(word);
                        }
                        line.harmony_end = other.end;
                    } else {
                        line.attach(other)
                    }
                    continue;
                }
                let (len, count) = (line.text.len(), line.words.len());
                spans(&child, line, depth + 1)?;
                if line.text.len() > len
                    && line.words.len() == count
                    && a >= 0
                    && b > a
                    && b - a <= 120000
                    && line.words.last().is_none_or(|v| v.start <= a)
                {
                    line.words.push(Word {
                        start: a,
                        end: b,
                        offset: len as u32,
                        length: (line.text.len() - len) as u32,
                    })
                }
            }
            _ => {}
        }
    }
    Some(())
}
// Lyrics can be resolved on a new apartment for every song. Do not keep
// a process-global WinRT factory past RoUninitialize on the previous worker.
fn local_xml<T: windows::core::RuntimeName + Interface>() -> Option<T> {
    let factory =
        windows::core::factory::<T, windows::Win32::System::WinRT::IActivationFactory>().ok()?;
    unsafe { factory.ActivateInstance().ok()?.cast().ok() }
}
fn ttml(xml: &str) -> Option<Sheet> {
    if xml.is_empty() || xml.len() > 1024 * 1024 {
        return None;
    }
    let settings = local_xml::<XmlLoadSettings>()?;
    settings.SetProhibitDtd(true).ok()?;
    settings.SetResolveExternals(false).ok()?;
    settings.SetElementContentWhiteSpace(true).ok()?;
    settings.SetMaxElementDepth(32).ok()?;
    let doc = local_xml::<XmlDocument>()?;
    doc.LoadXmlWithSettings(&HSTRING::from(xml), &settings)
        .ok()?;
    let nodes = doc
        .SelectNodes(&HSTRING::from(
            "//*[local-name()='body']//*[local-name()='p']",
        ))
        .ok()?;
    let n = nodes.Length().ok()?;
    if n > 2048 {
        return None;
    }
    let mut rows = vec![];
    let mut voices = HashMap::new();
    for i in 0..n {
        let node = nodes.Item(i).ok()?;
        let el = node.cast::<XmlElement>().ok()?;
        let role = string(&el, "ttm:role");
        if auxiliary(&role) {
            continue;
        }
        let name = string(&el, "ttm:agent");
        let (start, end) = times(&el);
        let mut l = Line {
            start,
            end,
            ..Default::default()
        };
        if role == "x-bg" {
            l.voice = BACKING
        } else if !name.is_empty() && name.len() <= 128 {
            let v = voices.len() as u16 + 1;
            l.voice = *voices.entry(name).or_insert(v);
            l.alternate = l.voice != 1;
        }
        spans(&node, &mut l, 0)?;
        if let Some(word) = l.words.first() {
            if l.start < 0 {
                l.start = word.start
            }
        }
        if let Some(word) = l.words.last() {
            if l.end < 0 {
                l.end = word.end;
            }
            if l.words[0].start < l.start - 1000 || word.end > l.end + 1000 {
                continue;
            }
        }
        if l.start >= 0 && l.end > l.start && l.end - l.start <= 120000 {
            rows.push(l)
        }
    }
    Some(finish(rows))
}
impl Score {
    pub fn parse(lrc: &str, yrc: &str) -> Self {
        let mut base = arrange::voices(parse::lrc(&lrc.encode_utf16().collect::<Vec<_>>()), &[]);
        if !yrc.is_empty() {
            let input = yrc.encode_utf16().collect::<Vec<_>>();
            let mut timed = parse::yrc(&input);
            if timed.is_empty() {
                timed = parse::lrc(&input)
            }
            if arrange::same(&base, &timed, false) {
                base = arrange::combine(base, timed)
            }
        }
        Self(base)
    }
    /// A metadata lookup has weaker identity than a player-supplied ID.
    /// Reject a different cut when its cues extend past the media clock or
    /// finish implausibly early. Don't treat a short intro as a full match.
    pub fn from_timed_text(xml: &str, duration: i32, live: bool) -> Option<Self> {
        let lines = ttml(xml)?;
        let end = lines.iter().filter(|l| !l.text.is_empty()).map(|l| l.end).max()?;
        let tail = if live { (duration / 7).clamp(5000, 25000) }
                   else { (duration / 4).clamp(8000, 55000) };
        if duration <= 0 || end > duration.saturating_add(if live { 1200 } else { 3500 })
            || end < duration.saturating_sub(tail)
        {
            return None;
        }
        Some(Self(arrange::voices(lines, &[])))
    }
    pub fn fits_clock(&self, duration: i32) -> bool {
        duration > 0 && !self.empty() && self.0.iter()
            .filter(|l| !l.text.is_empty()).all(|l| l.start >= 0 && l.start < duration)
    }
    pub fn empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn lacks_words(&self) -> bool {
        self.empty() || self.0.iter().any(|l| !l.text.is_empty() && !l.timed())
    }
    pub fn supplement(&mut self, xml: &str, duration: i32, live: bool) -> bool {
        let Some(extra) = ttml(xml) else { return false };
        if extra
            .iter()
            .any(|l| duration > 0 && l.end > duration + 4000)
            || !arrange::same(&self.0, &extra, live)
        {
            return false;
        }
        let before = self.0.iter().filter(|line| line.timed()).count();
        self.0 = arrange::combine(std::mem::take(&mut self.0), extra);
        self.0.iter().filter(|line| line.timed()).count() > before
    }
    fn opening_end(&self) -> i32 {
        let Some(first) = self.0.iter().find(|line| !line.text.is_empty()) else {
            return 0;
        };
        if first.start < 5100 {
            0
        } else {
            4350.min(first.start - 1000)
        }
    }
    fn row(&self, i: usize) -> Row {
        let Some(l) = self.0.get(i) else {
            return Row::default();
        };
        Row {
            words: l.words.as_ptr(),
            count: l.words.len(),
            time: l.start,
            end: l.end,
            voiced: l.words.last().map_or(l.end, |w| w.end).max(l.harmony_end),
            next: self.0.get(i + 1).map_or(0, |v| v.start),
            units: l.text.len() as i32,
            empty: l.text.is_empty(),
            title: l.title,
            ending: l.ending,
            timed: l.timed(),
            ensemble: l.ensemble,
            backing: l.backing,
            parallel: l.parallel,
            refrain: l.refrain,
        }
    }
    fn cue(&self, time: i32) -> Option<Cue> {
        let after = self.0.partition_point(|v| v.start <= time);
        let base = after.saturating_sub(2);
        let rows = std::array::from_fn(|i| self.row(base + i));
        let mut cue = Cue::default();
        mori_lyrics_cue(
            &rows,
            (self.0.len() - base).min(4),
            after - base,
            base as i32,
            time,
            &mut cue,
        );
        (cue.index >= 0).then_some(cue)
    }
}
pub struct Lyrics {
    score: Score,
    // One optional word-level sheet. If a phrase is already visible the
    // upgrade waits for its cut. No other song is kept here.
    timed: Option<Score>,
    after_intro: Option<Score>,
    clock: ReadingClock,
    started: bool,
    p: Painter,
    layer: overlay::Overlay,
    index: i32,
    last: u64,
    contrast: overlay::Contrast,
    style: Style,
    tint: Hue,
    bands: crate::bands::Player,
    arrival: u64,
    center: Option<(i32, i32)>,
    passage: Passage,
    glance: Option<u64>,
    bounds: Rect,
}
impl Lyrics {
    pub fn new(mut score: Score, art: &[u8]) -> Self {
        score.0 = arrange::mark(score.0);
        let cover = Cover {
            bgra: art.as_ptr(),
            bytes: art.len(),
            mean: hue(255, 223, 187),
        };
        Self {
            score,
            timed: None,
            after_intro: None,
            clock: ReadingClock::default(),
            started: false,
            p: Painter::default(),
            layer: Default::default(),
            index: -1,
            last: 0,
            contrast: Default::default(),
            style: Style::default(),
            tint: unsafe { cover.glow() },
            bands: Default::default(),
            arrival: 0,
            center: None,
            passage: Passage::default(),
            glance: None,
            bounds: Rect::default(),
        }
    }
    pub fn upgrade(&mut self, score: Score) {
        if !score.empty() {
            self.timed = Some(Score(arrange::mark(score.0)));
        }
    }
    /// Keep only the time axis on a temporary player handoff. Drop the
    /// overlay, painter and audio meter, and never cache an intro title.
    pub fn into_score(self) -> Score {
        self.timed.or(self.after_intro).unwrap_or(self.score)
    }
    fn invalidate_cue(&mut self) {
        self.passage = Passage::default();
        self.index = -1;
        overlay::mori_lyrics_overlay_reset(&mut self.layer);
    }
    pub fn seek(&mut self) {
        self.clock.last = None;
        self.invalidate_cue();
    }
    /// Use one timestamp for measuring, positioning, voice selection and
    /// presenting the glyphs. A seek is never delayed for a word upgrade.
    pub fn follow(&mut self, raw: i32, now: u64, track: &crate::desktop::Track) -> (i32, bool) {
        let (time, jump) = self
            .clock
            .position(raw, now, track.rate, track.mix.media_pid);
        if jump {
            self.invalidate_cue();
        }
        if self.after_intro.is_some() {
            if let Some(next) = self.timed.take() {
                self.after_intro = Some(next);
            }
            let Some(current) = self.score.0.first() else {
                return (time, true);
            };
            if jump
                || time >= current.end
                || self
                    .after_intro
                    .as_ref()
                    .is_some_and(|v| v.opening_end() < current.end)
            {
                self.score = self.after_intro.take().unwrap();
                self.invalidate_cue();
            }
        }
        if let Some(update) = self.timed.as_ref() {
            let keep = !jump
                && self.layer_visible()
                && self
                    .score
                    .cue(time)
                    .filter(|v| v.index == self.index && time >= v.enter && time < v.end)
                    .is_some_and(|old| {
                        update
                            .cue(time)
                            .is_some_and(|new| new.start <= old.start.saturating_add(1200))
                    });
            if !keep {
                self.score = self.timed.take().unwrap();
                self.invalidate_cue();
            }
        }
        if !self.started {
            self.started = true;
            let until = self.score.opening_end();
            if (0..2200).contains(&time) && until > time && !track.title.trim().is_empty() {
                let mut text = track.title.clone();
                let artist = track.artist.trim();
                if !artist.is_empty() && artist != track.title.trim() {
                    text.push_str("  ·  ");
                    text.push_str(artist);
                }
                let title = Line {
                    title: true,
                    text: text
                        .chars()
                        .take(128)
                        .collect::<String>()
                        .encode_utf16()
                        .collect(),
                    start: 0,
                    end: until,
                    ..Default::default()
                };
                self.after_intro = Some(std::mem::replace(&mut self.score, Score(vec![title])));
                self.invalidate_cue();
            }
        }
        let next = self.score.cue(time).map_or(-1, |v| v.index);
        (time, jump || next != self.index)
    }
    pub fn hide(&mut self) {
        self.suspend(true);
        self.seek();
    }
    pub fn suspend(&mut self, stop_meter: bool) {
        if stop_meter {
            self.bands.clear();
        }
        overlay::mori_lyrics_overlay_hide(&mut self.layer, false);
    }
    pub fn preview(&mut self, x: i32, y: i32) -> bool {
        self.bands.clear();
        overlay::mori_lyrics_overlay_preview(&self.layer, &self.p, Point { x, y })
    }
    /// During a break only wake early if the next lyric will enter inside
    /// the normal idle poll. Use the renderer's cue rule (including lead-in)
    /// rather than a second time offset. No parsing or shaping in this path.
    pub fn next_cue_poll(&self, time: i32, rate: f64) -> u32 {
        const IDLE: u32 = 95;
        if !rate.is_finite() || rate <= 0. {
            return IDLE;
        }
        let active = |ms: u32| {
            self.score
                .cue(time.saturating_add((rate * f64::from(ms)).round() as i32))
                .is_some()
        };
        if !active(IDLE) {
            return IDLE;
        }
        let (mut lo, mut hi) = (0, IDLE);
        while hi - lo > 1 {
            let mid = (lo + hi) / 2;
            if active(mid) {
                hi = mid
            } else {
                lo = mid
            }
        }
        hi.max(16)
    }
    /// Measure up to three consecutive lines once, rather than changing the
    /// available column on every syllable or assuming a fixed verse length.
    pub fn measure(&mut self, time: i32) -> Option<(bool, f32, [i32; 3])> {
        let Some(cue) = self.score.cue(time) else {
            self.index = -1;
            return None;
        };
        if cue.index < self.passage.first || cue.index >= self.passage.after {
            let rows = self
                .score
                .0
                .iter()
                .skip(cue.index as usize)
                .take(3)
                .map(View::from_line)
                .collect::<Vec<_>>();
            unsafe {
                mori_lyrics_measure(
                    &mut self.p,
                    rows.as_ptr(),
                    rows.len(),
                    cue.index,
                    &mut self.passage,
                );
            }
        }
        Some((
            self.index != cue.index || !self.layer_visible() || self.p.lead.at_break(time),
            self.passage.width_em,
            [self.p.output.w, self.p.output.h, self.p.offset],
        ))
    }
    pub fn glance(&self, x: i32, y: i32, now: u64) -> (i32, i32) {
        let Some(start) = self
            .glance
            .filter(|_| self.style.motion && self.layer_visible())
        else {
            return (0, 0);
        };
        let point = overlay::mori_lyrics_glance(
            Point { x, y },
            self.bounds,
            now.saturating_sub(start) as f32 / 1000.,
        );
        (point.x, point.y)
    }
    pub fn layer_visible(&self) -> bool {
        overlay::mori_lyrics_overlay_shown(&self.layer)
    }
    pub fn frame(
        &mut self,
        time: i32,
        now: u64,
        track: &crate::desktop::Track,
        motion: bool,
        space: &crate::desktop::Place,
        ambience: f32,
    ) -> bool {
        let Some(cue) = self.score.cue(time) else {
            self.index = -1;
            self.suspend(!motion || now.saturating_sub(self.last) > 600);
            return true;
        };
        let i = cue.index as usize;
        let row = self.score.row(i);
        let style = Style {
            em: space.em,
            max_width: space.width,
            side: space.side,
            above: space.y - space.area[1],
            below: space.area[3] - space.y,
            motion,
        };
        let moved = self.center != Some((space.x, space.y));
        let before = (self.p.lead.page, self.p.answer.as_ref().map(|v| v.page));
        let new_line = self.index != cue.index;
        let rebuild = new_line
            || style.max_width != self.style.max_width
            || style.side != self.style.side
            || style.em != self.style.em
            || style.above != self.style.above
            || style.below != self.style.below
            || style.motion != self.style.motion;
        if rebuild {
            let start = i.saturating_sub(2);
            let rows = std::array::from_fn(|j| self.score.row(start + j));
            let mut phrasing = Phrasing::default();
            mori_lyrics_phrasing(
                &rows,
                (self.score.0.len() - start).min(5),
                i - start,
                false,
                &mut phrasing,
            );
            let prev = i.checked_sub(1).map(|n| self.score.0[n].clone());
            let ctx = Context {
                phrasing,
                linked: prev.as_ref().is_some_and(|v| row.time - v.end < 380),
                continuous: self.index + 1 == cue.index,
            };
            if self
                .p
                .prepare(
                    self.score.0[i].clone(),
                    prev,
                    cue,
                    time,
                    style,
                    &ctx,
                    self.tint,
                )
                .is_none()
            {
                self.hide();
                return false;
            }
            self.style = style;
            self.index = cue.index
        }
        if !rebuild && !self.p.turn(time) {
            self.hide();
            return false;
        }
        // turn() reports success, even when both pages stayed put.
        let new_page = before != (self.p.lead.page, self.p.answer.as_ref().map(|v| v.page));
        if new_line || new_page || moved {
            self.arrival = now;
        }
        self.center = Some((space.x, space.y));
        overlay::mori_lyrics_overlay_verify(&mut self.layer);
        let muted = track
            .mix
            .current
            .as_ref()
            .is_some_and(|row| row.muted || row.volume <= 0.);
        let (sound, pulse) = self
            .bands
            .sample(&track.mix, now, motion && track.playing && !muted);
        let recolor = overlay::mori_lyrics_contrast(&mut self.contrast, &space.levels);
        let delta = (now.saturating_sub(self.last).min(100) as f32 * 0.001).max(0.001);
        self.last = now;
        let (w, h) = (self.p.output.w, self.p.output.h);
        let left = (space.x - w / 2).clamp(space.area[0], (space.area[2] - w).max(space.area[0]));
        let top = (space.y - h / 2 + self.p.offset)
            .clamp(space.area[1], (space.area[3] - h).max(space.area[1]));
        let bounds = Rect {
            left,
            top,
            right: left + w,
            bottom: top + h,
        };
        if self.glance.is_none() && !space.avoid && time >= cue.enter + 90 {
            self.glance = Some(now);
        }
        self.bounds = bounds;
        let req = overlay::Present {
            now_ns: (now as i64) * 1_000_000,
            rate: track.rate,
            bounds,
            sound,
            time,
            split: self.contrast.split,
            delta,
            intro: if motion {
                (now.saturating_sub(self.arrival) as f32 / 290.).min(1.)
            } else {
                1.
            },
            pulse,
            space: ambience.clamp(0., 1.),
            texture: self.contrast.texture as f32 * 0.5,
            moving: motion,
            muted,
            moved,
            avoiding: space.avoid,
            rebuild,
            new_page,
            recolor,
            dark: self.contrast.dark,
        };
        overlay::mori_lyrics_overlay_frame(&mut self.layer, &mut self.p, &row, &req)
    }
}
#[cfg(test)]
mod parity;
#[cfg(test)]
#[test]
fn reading_clock_intro_and_late_timing_respect_the_visible_phrase() {
    let mut clock = ReadingClock::default();
    assert_eq!(clock.position(1000, 0, 1., 12), (1000, true));
    assert_eq!(clock.position(1040, 100, 1., 12), (1068, false));
    assert_eq!(clock.position(7000, 150, 1., 12), (7000, true));
    assert_eq!(clock.position(7020, 160, 1.25, 12), (7020, true));
    assert_eq!(clock.position(7040, 170, 1.25, 14), (7040, true));

    let t = crate::desktop::Track {
        id: 5,
        title: "位置测试".into(),
        artist: "测试设备".into(),
        playing: true,
        rate: 1.,
        ..Default::default()
    };
    let mut intro = Lyrics::new(Score::parse("[00:06.00]测试一\n[00:08.00]测试二", ""), &[]);
    intro.follow(100, 100, &t);
    assert!(intro.score.0[0].title && intro.score.0[0].end == 4350);
    intro.follow(4380, 4380, &t);
    assert!(!intro.score.0[0].title && intro.score.cue(4380).is_none());
    intro.seek();
    intro.follow(200, 4400, &t);
    assert!(!intro.score.0[0].title);

    let mut live = Lyrics::new(Score::parse("[00:01.00]原始行\n[00:04.00]切换行", ""), &[]);
    let place = crate::desktop::Place {
        x: 520,
        y: 510,
        width: 450,
        em: 36.,
        area: [0, 0, 1440, 900],
        levels: [210; 5],
        ..Default::default()
    };
    let (now, _) = live.follow(1200, 1200, &t);
    assert!(live.frame(now, 1200, &t, true, &place, 0.));
    let old = live.arrival;
    assert!(!live.score.0[0].title);
    live.upgrade(Score::parse("[00:01.00]新时间一\n[00:04.00]新时间二", ""));
    let (now, changed) = live.follow(1250, 1250, &t);
    assert!(!changed && live.timed.is_some());
    assert!(live.frame(now, 1250, &t, true, &place, 0.) && live.arrival == old);
    assert!(live.follow(4050, 4050, &t).1);
    assert!(live.timed.is_none() && String::from_utf16_lossy(&live.score.0[1].text) == "新时间二");
}
#[cfg(test)]
#[test]
fn standalone_score_timed_and_duet() {
    use windows::Win32::System::WinRT::*;
    unsafe { RoInitialize(RO_INIT_MULTITHREADED).unwrap() }
    {
        let xml = r#"<tt xmlns:ttm="http://www.w3.org/ns/ttml#metadata"><body><div><p begin="00:01.000" end="00:03.000" ttm:agent="a"><span begin="1s" end="2s">浮</span><span begin="2s" end="3s">光</span><span ttm:role="x-bg" begin="1.2s" end="2.4s"><span begin="1.2s" end="2.4s">回声</span></span></p></div></body></tt>"#;
        assert!(Score::from_timed_text(xml, 4100, false).is_some());
        assert!(Score::from_timed_text(xml, 220_000, false).is_none());
        let extra = ttml(xml).unwrap();
        assert_eq!(extra.len(), 1);
        assert_eq!(extra[0].words.len(), 2);
        assert!(!extra[0].harmony.is_empty());
        let score = Score::parse(
            "[00:01.00]浮光\n[00:05.00]再见",
            "[1000,2000](1000,1000,0)浮(2000,1000,0)光\n[5000,1800](5000,900,0)再(5900,900,0)见",
        );
        assert_eq!(score.cue(1700).unwrap().index, 0);
        assert_eq!(score.cue(5300).unwrap().index, 1);
        assert!(score.cue(60000).is_none());
        assert!(!score.lacks_words());
        let mut song = Lyrics::new(Score(extra), &[]);
        let place = crate::desktop::Place {
            x: 240,
            y: 220,
            width: 398,
            em: 32.,
            area: [0, 0, 1280, 800],
            side: -1,
            levels: [228; 5],
            avoid: false,
        };
        let track = crate::desktop::Track {
            playing: true,
            rate: 1.,
            ..Default::default()
        };
        assert!(song.frame(1680, 2100, &track, true, &place, 0.));
        assert!(song.frame(1980, 2400, &track, true, &place, 0.));
        assert_eq!(song.arrival, 2100);
        assert!(song.p.output.pixels_mut().iter().any(|v| *v != 0));
    }
    unsafe { RoUninitialize() }
}
