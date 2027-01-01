//! UTF-16 score processing shared by the NetEase and optional AMLL paths.
//! These functions do not perform I/O. Original media timestamps and code-unit
//! offsets survive round-trips to the text shaper, including surrogate pairs.
mod arrange;
mod pagination;
mod painter;
pub use painter::desktop::{Lyrics, Score};
mod parse;

use crate::timeline::Word;
use std::{ffi::c_void, slice};

const DAY: i32 = 86_400_000;
const MAX_LINES: usize = 2048;
const MAX_WORDS: usize = 24_000;
const BACKING: u16 = 0xfff0;
const FIRST: u16 = 0xfff1;
const SECOND: u16 = 0xfff2;
type Text = Vec<u16>;
type Sheet = Vec<Line>;

extern "C" {
    fn iswspace(c: u16) -> i32;
    fn towlower(c: u16) -> u16;
}
fn space(c: u16) -> bool {
    c == 0x3000 || unsafe { iswspace(c) != 0 }
}
fn letter(mut ch: u16) -> Option<u16> {
    if (0xff01..=0xff5e).contains(&ch) {
        ch -= 0xfee0
    }
    if ch == 0
        || ch == 0x200b
        || space(ch)
        || matches!(
            ch,
            0x3002
                | 0x3001
                | 0x2026
                | 0x300c
                | 0x300d
                | 0x201c
                | 0x201d
                | 0x2018
                | 0x2019
                | 0xb7
                | 0x2c
                | 0x2e
                | 0x21
                | 0x3f
                | 0x3b
                | 0x3a
                | 0x28
                | 0x29
                | 0x7e
        )
    {
        return None;
    }
    Some(unsafe { towlower(ch) })
}
fn key(value: &[u16]) -> Text {
    value.iter().copied().filter_map(letter).collect()
}

fn colon(text: &[u16]) -> Option<usize> {
    text.iter().position(|n| matches!(n, 0x3a | 0xff1a))
}
fn equals(raw: &[u16], value: &str) -> bool {
    raw.iter().copied().eq(value.encode_utf16())
}
fn credit(text: &[u16]) -> bool {
    const CREDITS: &[&str] = &[
        "作词",
        "作曲",
        "编曲",
        "作词人",
        "作曲人",
        "词",
        "曲",
        "词曲",
        "制作人",
        "制作",
        "录音",
        "录音师",
        "混音",
        "混音师",
        "母带",
        "吉他",
        "贝斯",
        "钢琴",
        "和声",
        "监制",
        "出品",
        "发行",
        "演唱",
        "原唱",
        "母带处理",
        "音乐总监",
        "混音工程师",
        "音响总监",
        "制作统筹",
        "和声编写",
        "弦乐编写",
        "鼓",
        "键盘",
        "乐队队长",
        "人声编辑",
        "和音",
        "打击乐",
        "特别鸣谢",
        "音乐设计",
        "合唱团",
        "OP",
        "SP",
        "PGM",
        "Lyrics",
        "Composer",
        "Lyricist",
        "Written by",
        "Produced by",
    ];
    let Some(mut split) = colon(text).filter(|i| *i <= 16) else {
        return false;
    };
    while split != 0 && text[split - 1] == 32 {
        split -= 1
    }
    CREDITS.iter().any(|label| equals(&text[..split], label))
}

fn label(text: &[u16]) -> (u16, bool, usize) {
    let Some(split) = colon(text).filter(|p| *p <= 5) else {
        return (0, false, 0);
    };
    let role = &text[..split];
    let (voice, ensemble) = match role {
        [0x7537] | [0x7537, 0x58f0] | [0x9886, 0x5531] => (FIRST, false),
        [0x5973] | [0x5973, 0x58f0] => (SECOND, false),
        [0x5408] | [0x5408, 0x5531] | [0x9f50, 0x5531] => (0, true),
        _ => return (0, false, 0),
    };
    let mut start = split + 1;
    while start < text.len() && matches!(text[start], 32 | 9 | 0x3000) {
        start += 1
    }
    if start == text.len() {
        return (0, false, 0);
    }
    (voice, ensemble, start)
}
fn transcript(text: &[u16]) -> Text {
    key(&text[label(text).2..])
}

#[derive(Default, Clone, Debug, PartialEq)]
struct Line {
    start: i32,
    end: i32,
    text: Text,
    words: Vec<Word>,
    voice: u16,
    alternate: bool,
    harmony: Text,
    harmony_start: i32,
    harmony_end: i32,
    harmony_words: Vec<Word>,
    refrain: bool,
    ending: bool,
    title: bool,
    backing: bool,
    parallel: bool,
    phrases: bool,
    ensemble: bool,
}
impl Line {
    fn timed(&self) -> bool {
        if self.phrases || self.words.is_empty() {
            return false;
        }
        self.words[0].start != self.words[self.words.len() - 1].start
            || self.text.len() < 5
            || !self.text.iter().any(|c| *c == 32 || *c >= 0x2e80)
    }
    fn append(&mut self, text: &[u16], start: i32, end: i32) {
        let before = self.text.len();
        for &c in text {
            if space(c) {
                if self.text.last().is_some_and(|v| *v != 32) {
                    self.text.push(32);
                }
            } else if c >= 32 && c != 0xfeff {
                self.text.push(c);
            }
        }
        if self.text.len() <= before || start < 0 || end <= start || end > DAY {
            return;
        }
        let first = before + usize::from(self.text[before] == 32);
        let last = self.text.len() - usize::from(self.text.last() == Some(&32));
        if first < last && !self.words.last().is_some_and(|w| w.start > start) {
            self.words.push(Word {
                start,
                end,
                offset: first as u32,
                length: (last - first) as u32,
            });
        }
    }
    fn read_label(&mut self) {
        let (voice, together, skip) = label(&self.text);
        if skip == 0 {
            return;
        }
        if self.voice == 0 && voice != 0 {
            self.voice = voice;
            self.alternate = voice == SECOND;
        }
        self.ensemble = together;
        self.text.drain(..skip);
        let skip = skip as u32;
        self.words.retain_mut(|word| {
            let end = word.offset + word.length;
            if end <= skip {
                return false;
            }
            word.offset = word.offset.max(skip);
            word.length = end - word.offset;
            word.offset -= skip;
            true
        });
    }
    fn distinct(&self, other: &Self) -> bool {
        let (a, b) = (self.voice, other.voice);
        if a == BACKING || b == BACKING {
            return a != b;
        }
        if a != 0 || b != 0 {
            return a != 0 && b != 0 && a != b && (a >= FIRST) == (b >= FIRST);
        }
        self.alternate != other.alternate
    }
    fn attach(&mut self, part: Line) {
        if self.backing || part.text.is_empty() {
            return;
        }
        self.harmony = part.text;
        self.harmony_words = part.words;
        self.backing = true;
        self.parallel = part.voice != BACKING;
        self.harmony_start = part.start;
        self.harmony_end = part.end;
    }
}
fn finish(mut lines: Sheet) -> Sheet {
    if lines.len() > MAX_LINES {
        return Vec::new();
    }
    let mut word_count = 0;
    for line in &mut lines {
        if line.text.last() == Some(&32) {
            line.text.pop();
        }
        if credit(&line.text)
            || equals(&line.text, "纯音乐，请欣赏")
            || equals(&line.text, "纯音乐，请您欣赏")
        {
            line.text.clear();
            line.words.clear();
        }
        if !line.text.is_empty() {
            line.read_label();
        }
        word_count += line.words.len() + line.harmony_words.len();
        if word_count > MAX_WORDS || line.text.len() > 512 || line.harmony.len() > 512 {
            return Vec::new();
        }
    }
    lines.sort_by_key(|l| l.start);
    let mut result = Sheet::with_capacity(lines.len());
    let mut content = false;
    for mut line in lines {
        if !(0..DAY).contains(&line.start) {
            continue;
        }
        if let Some(prev) = result.last_mut().filter(|p| p.start == line.start) {
            if !prev.text.is_empty() {
                if !line.text.is_empty() && prev.distinct(&line) {
                    if prev.voice == BACKING
                        || (prev.alternate
                            && !line.alternate
                            && line.voice != BACKING
                            && !prev.backing)
                    {
                        std::mem::swap(prev, &mut line);
                    }
                    prev.attach(line);
                }
                continue;
            }
            result.pop();
        }
        content |= !line.text.is_empty();
        result.push(line);
    }
    if !content {
        result.clear()
    }
    result
}

#[repr(C)]
pub struct View {
    text: *const u16,
    text_n: usize,
    words: *const Word,
    words_n: usize,
    harmony: *const u16,
    harmony_n: usize,
    harmony_words: *const Word,
    harmony_words_n: usize,
    start: i32,
    end: i32,
    harmony_start: i32,
    harmony_end: i32,
    voice: u16,
    flags: u16,
}
const _: () = assert!(std::mem::size_of::<View>() == 88 && std::mem::offset_of!(View, start) == 64);
impl View {
    fn from_line(line: &Line) -> Self {
        Self {
            text: line.text.as_ptr(),
            text_n: line.text.len(),
            words: line.words.as_ptr(),
            words_n: line.words.len(),
            harmony: line.harmony.as_ptr(),
            harmony_n: line.harmony.len(),
            harmony_words: line.harmony_words.as_ptr(),
            harmony_words_n: line.harmony_words.len(),
            start: line.start,
            end: line.end,
            harmony_start: line.harmony_start,
            harmony_end: line.harmony_end,
            voice: line.voice,
            flags: u16::from(line.alternate)
                | u16::from(line.refrain) << 1
                | u16::from(line.ending) << 2
                | u16::from(line.title) << 3
                | u16::from(line.backing) << 4
                | u16::from(line.parallel) << 5
                | u16::from(line.phrases) << 6
                | u16::from(line.ensemble) << 7,
        }
    }
    unsafe fn to_line(&self) -> Option<Line> {
        let has = |bit: u16| self.flags & bit != 0;
        if ![self.start, self.end, self.harmony_start, self.harmony_end]
            .iter()
            .all(|v| (-DAY..=2 * DAY).contains(v))
        {
            return None;
        }
        let text = unsafe { read(self.text, self.text_n, 16384)? };
        let harmony = unsafe { read(self.harmony, self.harmony_n, 16384)? };
        let words = unsafe { read(self.words, self.words_n, MAX_WORDS)? };
        let harmony_words = unsafe { read(self.harmony_words, self.harmony_words_n, MAX_WORDS)? };
        let valid = |w: &Word| {
            w.offset <= 16384
                && w.length <= 16384
                && (-DAY..=2 * DAY).contains(&w.start)
                && (-DAY..=2 * DAY).contains(&w.end)
        };
        if !words.iter().chain(harmony_words).all(valid) {
            return None;
        }
        Some(Line {
            text: text.to_vec(),
            harmony: harmony.to_vec(),
            words: words.to_vec(),
            harmony_words: harmony_words.to_vec(),
            start: self.start,
            end: self.end,
            harmony_start: self.harmony_start,
            harmony_end: self.harmony_end,
            voice: self.voice,
            alternate: has(1),
            refrain: has(2),
            ending: has(4),
            title: has(8),
            backing: has(16),
            parallel: has(32),
            phrases: has(64),
            ensemble: has(128),
        })
    }
}

unsafe fn read<'a, T>(p: *const T, n: usize, limit: usize) -> Option<&'a [T]> {
    if n == 0 {
        return Some(&[]);
    }
    if n > limit || p.is_null() || !p.is_aligned() {
        return None;
    }
    Some(unsafe { slice::from_raw_parts(p, n) })
}
unsafe fn rows(data: *const View, n: usize) -> Option<Sheet> {
    let raw = unsafe { read(data, n, MAX_LINES * 2)? };
    let mut total = 0;
    let mut out = Sheet::with_capacity(raw.len());
    for row in raw {
        let line = unsafe { row.to_line()? };
        total += line.words.len() + line.harmony_words.len();
        if total > MAX_WORDS * 4 {
            return None;
        }
        out.push(line);
    }
    Some(out)
}
type Emit = extern "C" fn(*mut c_void, *const View) -> bool;
fn emit(sheet: Sheet, user: *mut c_void, push: Emit) -> bool {
    for line in sheet {
        if !push(user, &View::from_line(&line)) {
            return false;
        }
    }
    true
}

/// # Safety
/// text points to n UTF-16 units for the duration of this call.
#[no_mangle]
pub unsafe extern "C" fn mori_score_ms(text: *const u16, n: usize) -> i32 {
    unsafe { read(text, n, 24) }
        .and_then(parse::milliseconds)
        .unwrap_or(-1)
}
/// # Safety
/// text points to n UTF-16 units for this synchronous operation.
#[no_mangle]
pub unsafe extern "C" fn mori_score_label_skip(text: *const u16, n: usize) -> usize {
    unsafe { read(text, n, 16384) }.map_or(0, |s| label(s).2)
}

/// # Safety
/// Input text is borrowed. The receiver must copy each borrowed View
/// before returning. No pointer into the view survives the callback.
#[no_mangle]
pub unsafe extern "C" fn mori_score_decode(
    karaoke: bool,
    text: *const u16,
    n: usize,
    user: *mut c_void,
    push: Emit,
) -> bool {
    let Some(input) = (unsafe { read(text, n, 32 * 1024 * 1024) }) else {
        return false;
    };
    emit(
        if karaoke {
            parse::yrc(input)
        } else {
            parse::lrc(input)
        },
        user,
        push,
    )
}

/// # Safety
/// The host owns both input arrays, including nested string/word storage.
/// Views passed to push are valid for the duration of that one callback.
#[no_mangle]
pub unsafe extern "C" fn mori_score_transform(
    mode: u32,
    a: *const View,
    an: usize,
    b: *const View,
    bn: usize,
    user: *mut c_void,
    push: Emit,
) -> bool {
    let Some(primary) = (unsafe { rows(a, an) }) else {
        return false;
    };
    let Some(other) = (unsafe { rows(b, bn) }) else {
        return false;
    };
    let out = match mode {
        0 => finish(primary),
        1 => arrange::mark(primary),
        2 => arrange::voices(primary, &other),
        3 => arrange::combine(primary, other),
        _ => return false,
    };
    emit(out, user, push)
}

/// # Safety
/// Source rows and nested buffers remain valid until this function returns.
#[no_mangle]
pub unsafe extern "C" fn mori_score_match(
    a: *const View,
    an: usize,
    b: *const View,
    bn: usize,
    mode: u32,
) -> i32 {
    let Some(primary) = (unsafe { rows(a, an) }) else {
        return 0;
    };
    let Some(other) = (unsafe { rows(b, bn) }) else {
        return 0;
    };
    if mode == 0 {
        arrange::offset(&primary, &other)
    } else {
        i32::from(arrange::same(&primary, &other, mode == 2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn text(value: &str) -> Text {
        value.encode_utf16().collect()
    }
    #[test]
    fn repeated_inline_timestamps_preserve_surrogate_offsets() {
        let lines = parse::lrc(&text(
            "[offset:120]\n[00:02.12][00:12.12]<00:02.12>🌅<00:02.52>风<00:03.42>",
        ));
        assert_eq!(lines.len(), 2);
        assert_eq!((lines[0].start, lines[1].start), (2000, 12000));
        assert_eq!(lines[1].words[0].length, 2);
        assert_eq!(
            (lines[1].words[1].offset, lines[1].words[1].start),
            (2, 12400)
        );
    }
    #[test]
    fn labelled_singers_stay_identifiable_but_translations_do_not_become_backing() {
        let lines = parse::lrc(&text(
            "[00:01]女：星空\n[00:01]男：夜晚\n[00:02]合唱：一起\n[00:05]云\n[00:05]Cloud",
        ));
        assert_eq!(lines.len(), 3);
        assert!(lines[0].parallel);
        assert!(!lines[0].alternate);
        assert_eq!(lines[0].harmony, text("星空"));
        assert!(lines[1].ensemble);
        assert!(!lines[2].backing);
    }
    #[test]
    fn invalid_karaoke_rows_are_discarded_with_no_guessed_timing() {
        let lines = parse::yrc(&text(
            "[888,490](0,250,0)晚(250,240,0)风\n[987,1300](8888888888,200,0)bad",
        ));
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].words[1].start, 1138);
        assert_eq!(parse::milliseconds(&text("1:02:03.45")), Some(3_723_450));
        assert_eq!(parse::milliseconds(&text("1:65.95")), None);
    }
}
