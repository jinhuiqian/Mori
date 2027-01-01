//! Timing-only lyric view. The C++ player owns the text and the score.
//! Rust receives a bounded window of neighboring lines and borrowed word
//! timing records; the time-critical cue path never copies the whole song.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Word {
    pub start: i32,
    pub end: i32,
    pub(crate) offset: u32,
    pub(crate) length: u32,
}

#[repr(C)]
#[derive(Default)]
pub struct Row {
    pub(crate) words: *const Word,
    pub(crate) count: usize,
    pub time: i32,
    pub end: i32,
    pub voiced: i32,
    pub next: i32,
    pub units: i32,
    pub empty: bool,
    pub title: bool,
    pub ending: bool,
    pub timed: bool,
    pub ensemble: bool,
    pub backing: bool,
    pub parallel: bool,
    pub refrain: bool,
}

impl Row {
    pub(crate) fn words(&self) -> &[Word] {
        if self.count == 0 || self.words.is_null() {
            return &[];
        }
        // The only producer is ViewOf() on the Win32 side. The originating
        // vector stays alive and immutable throughout the synchronous call.
        unsafe { std::slice::from_raw_parts(self.words, self.count) }
    }

    fn release(&self) -> i32 {
        if self.title {
            return self.end;
        }
        if self.voiced > self.time {
            self.voiced
                .saturating_add(if self.ending { 1050 } else { 340 })
        } else {
            self.time
                .saturating_add(if self.ending { 7400 } else { 6800 })
        }
    }
    fn enter(&self, previous: Option<&Row>) -> i32 {
        if self.empty || self.title {
            return self.time;
        }
        let Some(prev) = previous.filter(|row| !row.empty) else {
            return self.time - 400;
        };
        let timed = prev.voiced > prev.time;
        let hold = if timed { prev.voiced } else { prev.release() };
        let lead = if timed && !prev.title && self.time - hold <= 1450 {
            if self.timed && self.count > 1 {
                let words = self.words();
                ((words[1].start - words[0].start) / 3).clamp(55, 160)
            } else {
                110
            }
        } else {
            400
        };
        hold.clamp(self.time - lead, self.time)
    }
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub(crate) struct Cue {
    pub(crate) index: i32,
    pub(crate) start: i32,
    pub(crate) end: i32,
    pub(crate) enter: i32,
}

#[no_mangle]
pub extern "C" fn mori_lyrics_cue(
    rows: &[Row; 4],
    count: usize,
    after: usize,
    base: i32,
    time: i32,
    out: &mut Cue,
) {
    *out = Cue {
        index: -1,
        ..Default::default()
    };
    if count == 0 || count > rows.len() || after > count {
        return;
    }
    let rows = &rows[..count];
    let prev = |i: usize| i.checked_sub(1).and_then(|n| rows.get(n));
    let index = if after == count || time < rows[after].enter(prev(after)) {
        if after == 0 {
            return;
        }
        after - 1
    } else {
        after
    };
    let line = &rows[index];
    if line.empty {
        return;
    }
    let mut end = line.release();
    if let Some(next) = rows.get(index + 1) {
        let cut = next.enter(Some(line));
        // Bridge a short breath only. A timed blank, title or genuine rest
        // still clears the previous cue.
        end = if !line.title
            && line.voiced > line.time
            && !next.empty
            && next.time - line.voiced <= 1450
        {
            cut
        } else {
            end.min(cut)
        };
    }
    if time < end {
        *out = Cue {
            index: base + index as i32,
            start: line.time,
            end,
            enter: line.enter(prev(index)),
        };
    }
}

#[no_mangle]
pub extern "C" fn mori_lyrics_clock(
    media: &mut f64,
    raw: i32,
    dt: f64,
    rate: f64,
    reset: bool,
) -> i32 {
    let advance = dt * rate;
    let error = raw as f64 - (*media + advance);
    if reset
        || !(0.0..=300.0).contains(&dt)
        || !rate.is_finite()
        || rate <= 0.
        || error.abs() >= 140.
    {
        *media = raw as f64;
    } else {
        *media += advance + error.clamp(-advance * 0.32, advance * 0.32);
    }
    media.round() as i32
}

const _: () = {
    assert!(std::mem::size_of::<Row>() == 48 && std::mem::offset_of!(Row, empty) == 36);
    assert!(std::mem::size_of::<Word>() == 16 && std::mem::size_of::<Cue>() == 16);
};
