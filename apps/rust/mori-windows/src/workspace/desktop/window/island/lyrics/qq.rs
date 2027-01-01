//! QQ Music exposes a title, artists and a clock through Windows SMTC.
//! Its transient session number is not a catalog ID. Never send it to the
//! NetEase resolver, infer lyrics from audio, or read the player's library.
use super::{Lookup, Reply, Score, Track, NO_SCORE, OFFLINE};
use crate::translation::LyricQuery;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};

const METADATA: &str = "等待 QQ 音乐提供完整曲目信息";
const AMBIGUOUS: &str = "未找到匹配此版本的歌词";
const SHORT_CLIP: &str = "这段音频没有匹配的歌词时间轴";

fn clean(s: &str) -> bool {
    !s.trim().is_empty()
        && s.len() <= 512
        && !s.chars().any(char::is_control)
        && !s.contains('\\')
        && !s.contains("://")
        && !s.starts_with('/')
        && !s.starts_with("file:")
        && !s.contains(":/")
}
fn key(s: &str) -> String {
    // Retain version words, numbers and language. Never flatten "Live",
    // covers or remixes into the title of a studio recording.
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}
fn valid_mid(id: &str) -> bool {
    (5..=32).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_alphanumeric())
}
fn artists(s: &str) -> impl Iterator<Item = &str> {
    s.split(['、', '，', ',', ';', '；', '/', '／', '＆', '&', '|', '｜'])
        .map(str::trim)
        .filter(|v| !v.is_empty())
}
fn credits<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut keys: Vec<_> = names
        .flat_map(artists)
        .map(key)
        .filter(|s| !s.is_empty())
        .collect();
    keys.sort_unstable();
    keys.dedup();
    keys
}
struct Song<'a> {
    title: &'a str,
    artist: &'a str,
    all_artists: String,
    name: String,
    singers: Vec<String>,
    duration: i32,
    live: bool,
}
impl<'a> Song<'a> {
    fn from_track(track: &'a Track) -> Option<Self> {
        let title = track.title.trim();
        let artist = track.artist.trim();
        if !track.qq_music() || !clean(title) || !clean(artist) || track.length <= 0 {
            return None;
        }
        let singers = credits(std::iter::once(artist));
        // Some desktop releases repeat the performer in the title field.
        // Strip it only when it agrees with the independently supplied credits.
        let title = title
            .rsplit_once(" - ")
            .filter(|(_, by)| credits(std::iter::once(*by)) == singers)
            .map_or(title, |(name, _)| name.trim());
        let name = key(title);
        if name.is_empty() || singers.is_empty() || singers.len() > 16 {
            return None;
        }
        let live = title.to_lowercase().contains("live") || title.contains("现场");
        Some(Self {
            title,
            artist: artists(artist).next()?,
            name,
            singers,
            all_artists: artists(artist).collect::<Vec<_>>().join(" "),
            duration: track.length,
            live,
        })
    }
    fn same(&self, item: &Value) -> bool {
        let Some(names) = item["musicNames"].as_array() else {
            return false;
        };
        let Some(by) = item["artistNames"].as_array() else {
            return false;
        };
        names
            .iter()
            .filter_map(Value::as_str)
            .any(|s| key(s) == self.name)
            && credits(by.iter().filter_map(Value::as_str)) == self.singers
    }
    fn word_id(&self, response: &Value) -> Option<u64> {
        let data = &response["data"];
        if data["pagination"]["hasMore"] == true {
            return None;
        }
        let mut chosen = None;
        let mut ambiguous = false;
        for item in data["items"].as_array()?.iter().filter(|v| self.same(v)) {
            let Some(id) = item["id"]
                .as_u64()
                .filter(|n| (1..(1u64 << 53)).contains(n))
            else {
                continue;
            };
            let qq = item["qqMusicIds"].as_array().is_some_and(|ids| {
                ids.iter()
                    .any(|n| n.as_str().is_some_and(|s| !s.is_empty()))
            });
            match chosen {
                None => chosen = Some((qq, id)),
                Some((false, _)) if qq => {
                    chosen = Some((qq, id));
                    ambiguous = false;
                }
                Some((tag, prior)) if tag == qq && id != prior => ambiguous = true,
                _ => {}
            }
        }
        chosen.filter(|_| !ambiguous).map(|(_, id)| id)
    }
    fn word_text<'b>(&self, doc: &'b Value, id: u64) -> Option<&'b str> {
        let item = &doc["data"];
        if item["id"].as_u64() != Some(id) || item["format"] != "ttml" || !self.same(item) {
            return None;
        }
        item["lyrics"].as_str()
    }
    fn time_matches(&self, length: i32, longer: &mut bool) -> bool {
        // A preview can begin in the middle of the recording.
        *longer |= self.duration <= 90_000 && length > self.duration + 10_000;
        self.duration.abs_diff(length) <= if self.live { 1000 } else { 2000 }
    }

    // SMTC's local serial is not a QQ Music songmid. Accept only a unique
    // nearest recording with the complete credits and matching version.
    fn qq_id<'b>(&self, response: &'b Value, longer: &mut bool) -> Option<&'b str> {
        if response["code"] != 0 {
            return None;
        }
        self.recording(response["data"]["song"]["list"].as_array()?, None, longer)
    }
    // Suggestions contain no clock. A suggestion is only a candidate for
    // a separate metadata check, never an identity for a lyric request.
    fn suggested_mid<'b>(&self, response: &'b Value) -> Option<&'b str> {
        if response["code"] != 0 {
            return None;
        }
        let mut chosen = None;
        for row in response["data"]["song"]["itemlist"]
            .as_array()?
            .iter()
            .take(20)
        {
            let (Some(id), Some(title), Some(by)) = (
                row["mid"].as_str(),
                row["name"].as_str(),
                row["singer"].as_str(),
            ) else {
                continue;
            };
            if !valid_mid(id)
                || key(&unescape(title)) != self.name
                || credits(std::iter::once(unescape(by).as_ref())) != self.singers
            {
                continue;
            }
            if chosen.is_some_and(|v| v != id) {
                return None;
            }
            chosen = Some(id);
        }
        chosen
    }
    fn recording<'b>(
        &self,
        rows: &'b [Value],
        suggested: Option<&str>,
        longer: &mut bool,
    ) -> Option<&'b str> {
        let mut best = None;
        let mut tied = false;
        for row in rows.iter().take(20) {
            let (name_field, id_field) = if suggested.is_some() {
                ("title", "mid")
            } else {
                ("songname", "songmid")
            };
            let (Some(name), Some(by), Some(duration), Some(id)) = (
                row[name_field].as_str(),
                row["singer"].as_array(),
                row["interval"].as_u64(),
                row[id_field].as_str(),
            ) else {
                continue;
            };
            if !valid_mid(id)
                || suggested.is_some_and(|expected| id != expected)
                || !(1..=86_400).contains(&duration)
                || key(&unescape(name)) != self.name
                || by.is_empty()
                || by.len() > 16
                || by
                    .iter()
                    .any(|v| v["name"].as_str().is_none_or(|s| s.trim().is_empty()))
            {
                continue;
            }
            let names: Vec<_> = by
                .iter()
                .map(|v| unescape(v["name"].as_str().unwrap()))
                .collect();
            if credits(names.iter().map(|v| v.as_ref())) != self.singers {
                continue;
            }
            let length = duration as i32 * 1000;
            if !self.time_matches(length, longer) {
                continue;
            }
            let diff = self.duration.abs_diff(length);
            match best {
                Some((delta, prior)) if delta <= diff => tied |= delta == diff && prior != id,
                _ => {
                    best = Some((diff, id));
                    tied = false;
                }
            }
        }
        best.filter(|_| !tied).map(|(_, id)| id)
    }
    fn qq_lines(&self, doc: &Value, mid: &str) -> Option<Score> {
        if doc["code"] != 0
            || doc.get("retcode").is_some_and(|v| *v != 0)
            || doc.get("songmid").is_some_and(|v| v.as_str() != Some(mid))
        {
            return None;
        }
        let text = doc["lyric"].as_str()?;
        if text.len() > 256 * 1024 || !text.contains('[') {
            return None;
        }
        let score = Score::parse(&unescape(text), "");
        score.fits_clock(self.duration).then_some(score)
    }
    fn lines(&self, response: &Value, longer: &mut bool) -> Option<Score> {
        let mut best: Option<(u32, &str)> = None;
        let mut tied = false;
        for row in response.as_array()? {
            let (Some(title), Some(artist), Some(seconds), Some(text)) = (
                row["trackName"].as_str(),
                row["artistName"].as_str(),
                row["duration"].as_f64(),
                row["syncedLyrics"].as_str(),
            ) else {
                continue;
            };
            if row["instrumental"] == true
                || !(1.0..=86_400.0).contains(&seconds)
                || text.trim().is_empty()
                || text.len() > 256 * 1024
                || key(title) != self.name
                || credits(std::iter::once(artist)) != self.singers
            {
                continue;
            }
            let length = (seconds * 1000.).round() as i32;
            if !self.time_matches(length, longer) {
                continue;
            }
            let diff = self.duration.abs_diff(length);
            match best {
                Some((delta, prior)) if delta <= diff => tied |= delta == diff && prior != text,
                _ => {
                    best = Some((diff, text));
                    tied = false;
                }
            }
        }
        if tied {
            return None;
        }
        let score = Score::parse(best?.1, "");
        score.fits_clock(self.duration).then_some(score)
    }
}

fn unescape(value: &str) -> std::borrow::Cow<'_, str> {
    if !value.contains('&') {
        return value.into();
    }
    value
        .replace("&#10;", "\n")
        .replace("&#13;", "\r")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
        .into()
}

pub(super) fn load(
    track: &Track,
    live: &AtomicBool,
    tx: &std::sync::mpsc::Sender<Lookup>,
) -> Result<Option<Score>, &'static str> {
    fetch(
        track,
        live,
        |request| request.read(),
        |score| tx.send((None, Reply::Lines(score))).is_ok(),
    )
}

fn fetch(
    track: &Track,
    live: &AtomicBool,
    mut read: impl FnMut(LyricQuery<'_>) -> Option<Value>,
    mut present: impl FnMut(Score) -> bool,
) -> Result<Option<Score>, &'static str> {
    let song = Song::from_track(track).ok_or(METADATA)?;
    let current = || live.load(Ordering::Acquire);
    if !current() {
        return Ok(None);
    }
    let mut matched = false;
    let mut longer = false;
    let mut preview = None;
    // An empty result at a different provider is not evidence that the
    // primary lookup succeeded. Propagate outages to Display's retry timer.
    // Use the full catalog first. When it fails or has no rows, ask QQ's
    // suggestion service for an ID and verify the separate song record.
    // The catalog treats the search tokens as an intersection. Search
    // using one credited artist, then require every singer on the result.
    let catalog = read(LyricQuery::QqSearch(song.title, song.artist));
    if !current() {
        return Ok(None);
    }
    let rows = catalog
        .as_ref()
        .and_then(|v| v["data"]["song"]["list"].as_array());
    let mut qq_failed = catalog
        .as_ref()
        .is_none_or(|v| !v.is_null() && (v["code"] != 0 || rows.is_none()));
    let mut candidate = catalog
        .as_ref()
        .and_then(|v| song.qq_id(v, &mut longer))
        .map(str::to_owned);
    if candidate.is_none() && (qq_failed || rows.is_some_and(Vec::is_empty)) {
        if let Some(hints) = read(LyricQuery::QqSuggest(song.title, song.artist)) {
            if !current() {
                return Ok(None);
            }
            if let Some(mid) = song.suggested_mid(&hints) {
                if !current() {
                    return Ok(None);
                }
                if let Some(detail) = read(LyricQuery::QqDetails(mid)).filter(|v| v["code"] == 0) {
                    if !current() {
                        return Ok(None);
                    }
                    if let Some(list) = detail["data"].as_array() {
                        candidate = song
                            .recording(list, Some(mid), &mut longer)
                            .map(str::to_owned);
                        qq_failed = false;
                    }
                } else {
                    qq_failed = true;
                }
            }
        }
    }
    if !current() {
        return Ok(None);
    }
    if let Some(mid) = candidate {
        matched = true;
        if let Some(doc) = read(LyricQuery::QqLines(&mid)) {
            if !current() {
                return Ok(None);
            }
            if let Some(score) = song.qq_lines(&doc, &mid) {
                if !score.lacks_words() {
                    return Ok(Some(score));
                }
                if !current() || !present(score.clone()) {
                    return Ok(None);
                }
                preview = Some(score);
            } else if !doc.is_null() && doc["code"] != 0 {
                qq_failed = true;
            }
        } else {
            qq_failed = true;
        }
    }
    if !current() {
        return Ok(None);
    }
    let mut online = false;
    if let Some(results) = read(LyricQuery::WordSearch(song.title, song.artist)) {
        online = true;
        if let Some(id) = song.word_id(&results) {
            matched = true;
            if !current() {
                return Ok(None);
            }
            if let Some(doc) = read(LyricQuery::WordScore(id)) {
                if !current() {
                    return Ok(None);
                }
                if let Some(xml) = song.word_text(&doc, id) {
                    if let Some(mut score) = preview.take() {
                        return Ok(score
                            .supplement(xml, song.duration, song.live)
                            .then_some(score));
                    }
                    if let Some(score) = Score::from_timed_text(xml, song.duration, song.live) {
                        return Ok(Some(score));
                    }
                }
            }
        }
    }
    if preview.is_some() {
        return Ok(None);
    }
    // A search returns at most 20 rows. Include the complete duet first so
    // a popular solo version cannot crowd the correct recording off the page.
    let mut answered = false;
    for by in std::iter::once(song.all_artists.as_str())
        .chain((song.singers.len() > 1).then_some(song.artist))
    {
        if !current() {
            return Ok(None);
        }
        let Some(lines) = read(LyricQuery::LineSearch(song.title, by)) else {
            break;
        };
        if !current() {
            return Ok(None);
        }
        answered = true;
        let score = song.lines(&lines, &mut longer);
        if score.is_some() {
            return Ok(score);
        }
        matched |= lines.as_array().is_some_and(|v| !v.is_empty());
    }
    if !current() {
        return Ok(None);
    }
    if qq_failed {
        return Err(OFFLINE);
    }
    if answered {
        return Err(if longer {
            SHORT_CLIP
        } else if matched {
            AMBIGUOUS
        } else {
            NO_SCORE
        });
    }
    Err(if longer {
        SHORT_CLIP
    } else if online && matched {
        AMBIGUOUS
    } else {
        OFFLINE
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn lookup(
        track: &Track,
        live: &AtomicBool,
        read: impl FnMut(LyricQuery<'_>) -> Option<Value>,
    ) -> Result<Option<Score>, &'static str> {
        let mut preview = None;
        let result = fetch(track, live, read, |score| {
            preview = Some(score);
            true
        })?;
        Ok(result.or(preview))
    }

    fn sample() -> Track {
        Track {
            id: 42,
            title: "纸船 （Live）".into(),
            artist: "测试甲 / 测试乙".into(),
            length: 14_000,
            player: "Tencent.QQMusic".into(),
            playing: true,
            ..Default::default()
        }
    }

    fn item(id: u64) -> Value {
        json!({"id":id, "musicNames":["纸船 (Live)"], "artistNames":["测试乙","测试甲"],
            "qqMusicIds":["sample"], "format":"ttml"})
    }

    fn catalog_row(mid: &str, length: u64) -> Value {
        json!({"songmid":mid,"interval":length,"songname":"纸船 (LIVE)",
               "singer":[{"name":"测试乙"},{"name":"测试甲"}]})
    }

    #[test]
    fn qq_outage_is_retryable_even_if_the_other_two_sources_answer_empty() {
        let song = sample();
        let live = AtomicBool::new(true);
        for catalog in [
            None,
            Some(json!({"code":500})),
            Some(json!({"code":0,"data":{"song":{"list":[catalog_row("song123",14)]}}})),
        ] {
            let result = lookup(&song, &live, |q| match q {
                LyricQuery::QqSearch(..) => catalog.clone(),
                LyricQuery::QqSuggest(..) => None,
                LyricQuery::QqLines(..) => None,
                LyricQuery::WordSearch(..) => Some(json!({"data":{"items":[]}})),
                LyricQuery::LineSearch(..) => Some(json!([])),
                _ => panic!("unexpected request"),
            });
            assert!(matches!(result, Err(OFFLINE)));
        }
        let empty = lookup(&song, &live, |q| match q {
            LyricQuery::QqSearch(..) => Some(json!({"code":0,"data":{"song":{"list":[]}}})),
            LyricQuery::LineSearch(..) => Some(json!([])),
            _ => Some(Value::Null),
        });
        assert!(matches!(empty, Err(NO_SCORE)));
    }

    #[test]
    fn qq_outage_uses_matching_suggestion_only_after_verifying_the_recording() {
        let mut t = sample();
        t.title = "示例曲名".into();
        t.artist = "甲乙".into();
        t.length = 241176;
        let live = AtomicBool::new(true);
        for (mid, length, accept) in [
            ("song123", 241, true),
            ("other123", 241, false),
            ("song123", 61, false),
        ] {
            let mut requested = false;
            let result = lookup(&t, &live, |q| match q {
                LyricQuery::QqSearch(..) => None,
                LyricQuery::QqSuggest("示例曲名", "甲乙") => Some(json!({
                    "code":0,"data":{"song":{"itemlist":[
                        {"name":"示例曲名", "singer":"其他", "mid":"wrong01"},
                        {"name":"示例曲名", "singer":"甲乙", "mid":"song123"}
                    ]}}
                })),
                LyricQuery::QqDetails("song123") => Some(json!({"code":0,"data":[{
                    "title":"示例曲名","singer":[{"name":"甲乙"}],"interval":length,"mid":mid
                }]})),
                LyricQuery::QqLines("song123") => {
                    requested = true;
                    Some(json!({"code":0,"lyric":"[00:40]测试甲\n[01:20]测试乙"}))
                }
                LyricQuery::WordSearch(..) | LyricQuery::LineSearch(..) => Some(Value::Null),
                _ => panic!("unexpected request"),
            });
            assert_eq!(requested, accept);
            assert_eq!(matches!(result, Ok(Some(_))), accept);
        }
    }

    #[test]
    fn qq_catalog_matches_version_and_uses_plain_timed_lines_before_fallback() {
        let live = AtomicBool::new(true);
        let mut track = sample();
        track.length = 241_176;
        let mut other = catalog_row("0000other", 241);
        other["singer"] = json!([{"name":"测试丙"}]);
        let catalog = json!({"code":0,"data":{"song":{"list":[
            other,catalog_row("0000long",262),catalog_row("003GoodMID",241)
        ]}}});
        let mut requests = 0;
        let preview = std::cell::Cell::new(false);
        let result = fetch(
            &track,
            &live,
            |q| {
                requests += 1;
                match q {
                    LyricQuery::WordSearch(..) => {
                        assert!(preview.get());
                        Some(Value::Null)
                    }
                    LyricQuery::QqSearch("纸船 （Live）", "测试甲") => {
                        Some(catalog.clone())
                    }
                    LyricQuery::QqLines("003GoodMID") => Some(json!({
                        "code":0, "retcode":0,
                        "lyric":"[00:03.20]样本甲&#10;[00:51.91]测试乙&#10;[02:31.02]样本丙"
                    })),
                    _ => panic!("unexpected query"),
                }
            },
            |score| {
                assert!(score.fits_clock(track.length) && score.lacks_words());
                preview.set(true);
                true
            },
        )
        .unwrap();
        assert_eq!(requests, 3);
        assert!(preview.get() && result.is_none());
        let stopped = lookup(&track, &live, |q| match q {
            LyricQuery::WordSearch(..) => Some(Value::Null),
            LyricQuery::QqSearch(..) => {
                live.store(false, Ordering::Release);
                Some(catalog.clone())
            }
            _ => panic!("request after player change"),
        })
        .unwrap();
        assert!(stopped.is_none());
    }

    #[test]
    fn qq_catalog_rejects_ties_invalid_ids_mismatched_tracks_and_untimed_text() {
        let t = sample();
        let song = Song::from_track(&t).unwrap();
        let mut longer = false;
        let catalog = |list: Value| json!({"code":0,"data":{"song":{"list":list}}});
        assert!(song
            .qq_id(
                &catalog(json!([catalog_row("a1234", 14), catalog_row("b1234", 14)])),
                &mut longer
            )
            .is_none());
        assert!(song
            .qq_id(&catalog(json!([catalog_row("bad&x=2", 14)])), &mut longer)
            .is_none());
        assert!(song
            .qq_id(&catalog(json!([catalog_row("abc123", 180)])), &mut longer)
            .is_none());
        assert!(longer);
        for doc in [
            json!({"code":0,"songmid":"other","lyric":"[00:01]测试"}),
            json!({"code":0,"lyric":"[00:48]测试"}),
            json!({"code":0,"lyric":"无时间轴"}),
            json!({"code":1,"lyric":"[00:01]测试"}),
        ] {
            assert!(song.qq_lines(&doc, "abc123").is_none());
        }
    }

    #[test]
    fn qq_lyrics_word_timing_wins_and_ambiguous_versions_fall_back() {
        unsafe { super::super::RoInitialize(super::super::RO_INIT_MULTITHREADED).unwrap() };
        let live = AtomicBool::new(true);
        let song = sample();
        let score = lookup(&song, &live, |request| match request {
            LyricQuery::QqSearch(..) => Some(Value::Null),
            LyricQuery::WordSearch(title, artist) => {
                assert_eq!((title, artist), (song.title.as_str(), "测试甲"));
                Some(json!({"data":{"items":[item(9)]}}))
            }
            LyricQuery::WordScore(9) => {
                let mut v = item(9);
                v["lyrics"] = json!(r#"<tt><body><div><p begin="10s" end="13s"><span begin="10s" end="11s">纸船</span><span begin="11s" end="13s">靠岸</span></p></div></body></tt>"#);
                Some(json!({"data":v}))
            }
            _ => panic!("unexpected fallback"),
        }).unwrap().unwrap();
        assert!(!score.lacks_words());
        let score = lookup(&song, &live, |request| match request {
            LyricQuery::WordSearch(..) => Some(json!({"data":{"items":[item(9),item(10)]}})),
            LyricQuery::QqSearch(..) => Some(Value::Null),
            LyricQuery::LineSearch(..) => Some(json!([
                {"trackName":"纸船", "artistName":"测试甲、测试乙", "duration":14, "syncedLyrics":"[00:01]版本不符"},
                {"trackName":"纸船 (LIVE)", "artistName":"测试甲、测试乙", "duration":14,
                 "syncedLyrics":"[00:03.00]码头亮灯\n[00:10.00]纸船靠岸"}
            ])),
            _ => panic!("ambiguous version"),
        }).unwrap().unwrap();
        assert!(score.lacks_words() && !score.empty());
        unsafe { super::super::RoUninitialize() };
    }

    #[test]
    fn qq_lyrics_reject_wrong_artist_cut_and_revoked_request() {
        let t = sample();
        let song = Song::from_track(&t).unwrap();
        let mut row = item(8);
        row["artistNames"] = json!(["测试甲"]);
        assert!(!song.same(&row));
        let mut row = item(8);
        row["musicNames"] = json!(["纸船 Remix"]);
        assert!(!song.same(&row));
        assert!(song.word_text(&json!({"data":item(42)}), 8).is_none());
        let mut longer = false;
        assert!(song
            .lines(
                &json!([{"trackName":"纸船 (Live)","artistName":"测试乙 & 测试甲",
            "duration":16.8, "syncedLyrics":"[00:01.00]过长版本"}]),
                &mut longer
            )
            .is_none());
        let live = AtomicBool::new(true);
        let mut calls = 0;
        assert!(lookup(&t, &live, |_| {
            calls += 1;
            live.store(false, Ordering::Release);
            Some(json!({"data":{"items":[item(42)]}}))
        })
        .unwrap()
        .is_none());
        assert_eq!(calls, 1);
        for title in [
            r"C:\Music\test.wav",
            "file:///folder/test",
            "https://example.org/private",
        ] {
            assert!(Song::from_track(&Track {
                title: title.into(),
                ..sample()
            })
            .is_none());
        }
        assert!(Song::from_track(&Track {
            app_only: true,
            ..sample()
        })
        .is_none());
    }

    #[test]
    fn qq_duet_keeps_all_credits_and_never_guesses_a_preview_offset() {
        let live = AtomicBool::new(true);
        let t = Track {
            title: "纸船 - 测试甲 / 测试乙".into(),
            artist: "测试甲／测试乙".into(),
            length: 60_055,
            ..sample()
        };
        let rows = |duration: f64| {
            json!([{
                "trackName":"纸船","artistName":"测试乙、测试甲","duration":duration,
                "syncedLyrics":"[00:03.00]第一段测试\n[00:52.00]第二段测试"
            }])
        };
        let mut calls = 0;
        let score = lookup(&t, &live, |request| {
            calls += 1;
            match request {
                LyricQuery::WordSearch("纸船", "测试甲") => Some(Value::Null),
                LyricQuery::QqSearch("纸船", "测试甲") => Some(Value::Null),
                LyricQuery::LineSearch("纸船", "测试甲 测试乙") => Some(rows(60.1)),
                _ => panic!("unnecessary query"),
            }
        })
        .unwrap()
        .unwrap();
        assert!(!score.empty());
        assert_eq!(calls, 3);
        let result = lookup(&t, &live, |request| match request {
            LyricQuery::LineSearch(..) => Some(rows(148.0)),
            _ => Some(Value::Null),
        });
        assert!(matches!(result, Err(SHORT_CLIP)));
        let fallback = lookup(&t, &live, |request| match request {
            LyricQuery::LineSearch(_, "测试甲") => Some(rows(60.0)),
            _ => Some(Value::Null),
        });
        assert!(matches!(fallback, Ok(Some(_))));
    }
}
