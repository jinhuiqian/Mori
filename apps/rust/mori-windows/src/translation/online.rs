//! An explicit provider choice applies to this request only. The endpoints
//! are fixed. Only the source text is sent, never a screenshot or filename.
use super::Result;
use crate::data::wide;
use serde_json::Value;
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
};
use windows_sys::Win32::Networking::WinHttp::*;
const FAIL: &str = "在线翻译未完成，请检查网络或切换服务。";
const INVALID: &str = "翻译服务未返回有效译文。";
pub(super) struct Handle(pub(super) *mut c_void);
impl Handle {
    pub(super) fn new(ptr: *mut c_void) -> Result<Self> {
        if ptr.is_null() {
            Err(FAIL)
        } else {
            Ok(Self(ptr))
        }
    }
}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}
const INTERRUPTED: &str = "网络中断，请重试。";
#[derive(Clone)]
struct Request {
    domain: &'static str,
    path: String,
    headers: String,
    body: Vec<u8>,
}
impl Request {
    fn get(domain: &'static str, path: String) -> Self {
        Self {
            domain,
            path,
            headers: String::new(),
            body: vec![],
        }
    }
    fn execute(self) -> Result<(u32, Vec<u8>)> {
        self.execute_bounded(2 * 1024 * 1024)
    }
    fn user_agent(&self) -> &'static str {
        // LRCLIB asks for app, version and a project URL. Keep all other
        // providers on the minimal identifier, including release checks.
        match self.domain {
            "lrclib.net" => concat!(
                "Mori v", env!("MORI_VERSION_NAME"), " (https://github.com/jinhuiqian/Mori)"
            ),
            _ => "Mori",
        }
    }
    fn execute_bounded(self, limit: usize) -> Result<(u32, Vec<u8>)> {
        self.send(limit, None)
    }
    fn release_head(path: String) -> Result<(u32, String)> {
        let mut redirect = String::new();
        let (code, _) = Self::get("github.com", path).send(0, Some(&mut redirect))?;
        Ok((code, redirect))
    }
    fn send(self, limit: usize, location: Option<&mut String>) -> Result<(u32, Vec<u8>)> {
        if cfg!(test) && location.is_none() {
            return Err(FAIL);
        }
        let limiter = match self.domain {
            "lrclib.net" => Some(&LRC_BACKOFF),
            "api.amll.dev" => Some(&AMLL_BACKOFF),
            "c.y.qq.com" => Some(&QQ_BACKOFF),
            _ => None,
        };
        if limiter.is_some_and(|clock| {
            clock.lock().is_ok_and(|t| t.is_some_and(|until| until > std::time::Instant::now()))
        }) {
            return Err(FAIL);
        }
        unsafe {
            let agent = Handle::new(WinHttpOpen(
                wide(self.user_agent()).as_ptr(),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                null(),
                null(),
                0,
            ))?;
            if WinHttpSetTimeouts(agent.0, 2000, 2200, 3500, 4500) == 0 {
                return Err(FAIL);
            }
            let server = Handle::new(WinHttpConnect(agent.0, wide(self.domain).as_ptr(), 443, 0))?;
            let method = if location.is_some() { "HEAD" } else if self.body.is_empty() { "GET" } else { "POST" };
            let req = Handle::new(WinHttpOpenRequest(
                server.0,
                wide(method).as_ptr(),
                wide(&self.path).as_ptr(),
                null(),
                null(),
                null(),
                WINHTTP_FLAG_SECURE | WINHTTP_FLAG_ESCAPE_DISABLE,
            ))?;
            for (key, v) in [
                (
                    WINHTTP_OPTION_REDIRECT_POLICY,
                    WINHTTP_OPTION_REDIRECT_POLICY_NEVER,
                ),
                (WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_DISABLE_COOKIES),
            ] {
                if WinHttpSetOption(req.0, key, (&v as *const u32).cast(), 4) == 0 {
                    return Err(FAIL);
                }
            }
            let headers = wide(&self.headers);
            let n = self.body.len() as u32;
            if WinHttpSendRequest(
                req.0,
                headers.as_ptr(),
                (headers.len() - 1) as u32,
                if n == 0 {
                    null()
                } else {
                    self.body.as_ptr().cast()
                },
                n,
                n,
                0,
            ) == 0
                || WinHttpReceiveResponse(req.0, null_mut()) == 0
            {
                return Err(INTERRUPTED);
            }
            let mut status = 0u32;
            let mut size = 4;
            if WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                (&mut status as *mut u32).cast(),
                &mut size,
                null_mut(),
            ) == 0
            {
                return Err(FAIL);
            }
            if let Some(out) = location {
                if matches!(status, 301 | 302 | 303 | 307 | 308) {
                    let mut value = [0u16; 4096];
                    let mut bytes = std::mem::size_of_val(&value) as u32;
                    if WinHttpQueryHeaders(req.0, WINHTTP_QUERY_LOCATION, null(),
                        value.as_mut_ptr().cast(), &mut bytes, null_mut()) == 0 {
                        return Err(INTERRUPTED);
                    }
                    *out = String::from_utf16(&value[..bytes as usize / 2]).map_err(|_| INVALID)?;
                }
                return Ok((status, Vec::new()));
            }
            if let Some(clock) = limiter.filter(|_| matches!(status, 429 | 503)) {
                let mut seconds = 0u32;
                let mut size = 4;
                if WinHttpQueryHeaders(
                    req.0, WINHTTP_QUERY_RETRY_AFTER | WINHTTP_QUERY_FLAG_NUMBER,
                    null(), (&mut seconds as *mut u32).cast(), &mut size, null_mut(),
                ) == 0 {
                    seconds = 60;
                }
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds.max(1) as u64);
                if let Ok(mut current) = clock.lock() {
                    *current = Some(current.map_or(deadline, |prior| prior.max(deadline)));
                }
            }
            let mut data = vec![];
            let mut chunk = [0u8; 8192];
            if status == 200 {
                loop {
                    let mut read = 0;
                    if WinHttpReadData(
                        req.0,
                        chunk.as_mut_ptr().cast(),
                        chunk.len() as u32,
                        &mut read,
                    ) == 0
                    {
                        return Err(INTERRUPTED);
                    }
                    if read == 0 {
                        break;
                    }
                    if data.len() + read as usize > limit {
                        return Err(INVALID);
                    }
                    data.extend_from_slice(&chunk[..read as usize])
                }
            }
            Ok((status, data))
        }
    }
}
type Backoff = std::sync::Mutex<Option<std::time::Instant>>;

// Reuse the native HTTPS transport (no cookies or redirects). A version
// check never carries a translation, the installed version or a device ID.
fn latest_release(version: &str) -> Result<Option<crate::release_feed::Offer>> {
    let (_, location) = Request::release_head("/jinhuiqian/Mori/releases/latest".into())?;
    let offer = crate::release_feed::latest(&location, version)?;
    if let Some(new) = &offer {
        // Another platform may have shipped alone. Verify our ZIP exists
        // without following the signed URL or downloading the package.
        let (code, target) = Request::release_head(format!(
            "/jinhuiqian/Mori/releases/download/v{0}/Mori-{0}-windows-x64.zip", new.version))?;
        if code != 200 && !target.starts_with("https://release-assets.githubusercontent.com/") {
            return Err(INVALID);
        }
    }
    Ok(offer)
}

#[test]
#[ignore = "manual smoke test against the public GitHub release"]
fn live_mori_release_probe() {
    assert!(latest_release(env!("MORI_VERSION_NAME")).unwrap().is_none());
    assert_eq!(latest_release("0.0.0").unwrap().unwrap().version, env!("MORI_VERSION_NAME"));
}

pub(crate) fn check_release() -> Result<Option<crate::release_feed::Offer>> {
    if let Ok(offer) = latest_release(env!("MORI_VERSION_NAME")) {
        return Ok(offer);
    }
    let request = Request::get(
        "api.github.com",
        "/repos/jinhuiqian/Mori/releases?per_page=30".into(),
    );
    let (status, bytes) = request.execute_bounded(crate::release_feed::LIMIT)
        .map_err(|_| "连接 GitHub 失败，请稍后重试")?;
    match status {
        200 => crate::release_feed::check(
            &bytes, "-windows-x64.zip",
            env!("MORI_VERSION_NAME"),
        ),
        404 => Err("暂无适用的公开版本"),
        403 | 429 => Err(crate::release_feed::LIMITED),
        _ => Err("检查失败，请稍后重试"),
    }
}
static LRC_BACKOFF: Backoff = Backoff::new(None);
static AMLL_BACKOFF: Backoff = Backoff::new(None);
static QQ_BACKOFF: Backoff = Backoff::new(None);

/// Only an opted-in QQ Music lookup can supply public track text. No
/// cookies, arbitrary URLs or redirects, including for a returned score ID.
pub(crate) enum LyricQuery<'a> {
    WordSearch(&'a str, &'a str),
    WordScore(u64),
    QqSearch(&'a str, &'a str),
    QqSuggest(&'a str, &'a str),
    QqDetails(&'a str),
    QqLines(&'a str),
    LineSearch(&'a str, &'a str),
}
impl LyricQuery<'_> {
    fn request(&self) -> Request {
        match self {
            Self::WordSearch(title, artist) => Request::get(
                "api.amll.dev",
                format!("/v1/lyrics/search?musicName={}&artistName={}&pageSize=20",
                    escape(title), escape(artist)),
            ),
            Self::WordScore(id) => Request::get("api.amll.dev", format!("/v1/lyrics/get?id={id}")),
            Self::QqSearch(title, artist) => Self::qq(format!(
                "/soso/fcgi-bin/client_search_cp?format=json&p=1&n=20&w={}+{}",
                escape(title).replace("%20", "+"), escape(artist).replace("%20", "+")
            )),
            Self::QqSuggest(title, artist) => Self::qq(format!(
                "/splcloud/fcgi-bin/smartbox_new.fcg?format=json&key={}%20{}&inCharset=utf8&outCharset=utf-8",
                escape(title), escape(artist)
            )),
            Self::QqDetails(mid) => Self::qq(format!(
                "/v8/fcg-bin/fcg_play_single_song.fcg?format=json&songmid={}", escape(mid)
            )),
            Self::QqLines(mid) => Self::qq(format!(
                "/lyric/fcgi-bin/fcg_query_lyric_new.fcg?format=json&nobase64=1&songmid={}",
                escape(mid)
            )),
            Self::LineSearch(title, artist) => Request::get(
                "lrclib.net",
                format!("/api/search?track_name={}&artist_name={}", escape(title), escape(artist)),
            ),
        }
    }
    fn qq(path: String) -> Request {
        let mut request = Request::get("c.y.qq.com", path);
        request.headers = "Referer: https://y.qq.com/\r\n".into();
        request
    }
    pub(crate) fn read(self) -> Option<Value> {
        let limit = match self {
            Self::WordSearch(..) => 256 * 1024,
            Self::QqSearch(..) | Self::QqSuggest(..) | Self::QqDetails(..) | Self::QqLines(..) => 512 * 1024,
            _ => 2 * 1024 * 1024,
        };
        let (code, body) = self.request().execute_bounded(limit).ok()?;
        match code {
            200 => serde_json::from_slice(&body).ok(),
            404 => Some(Value::Null),
            _ => None,
        }
    }
}
#[test]
fn qq_lyric_requests_quote_metadata_and_never_follow_a_returned_host() {
    let q = LyricQuery::WordSearch("A# & 乙", "A+B/?").request();
    assert_eq!(q.domain, "api.amll.dev");
    assert!(q.path.contains("musicName=A%23%20%26%20%E4%B9%99&artistName=A%2BB%2F%3F"));
    assert_eq!(LyricQuery::WordScore(42).request().path, "/v1/lyrics/get?id=42");
    let search = LyricQuery::QqSearch("A# & 乙", "A+B/?").request();
    assert_eq!(search.domain, "c.y.qq.com");
    assert!(search.path.ends_with("&w=A%23+%26+%E4%B9%99+A%2BB%2F%3F"));
    let lines = LyricQuery::QqLines("abc&x=2").request();
    assert_eq!(lines.domain, "c.y.qq.com");
    assert!(lines.path.ends_with("&nobase64=1&songmid=abc%26x%3D2"));
    assert_eq!(lines.headers, "Referer: https://y.qq.com/\r\n");
    let lrc = LyricQuery::LineSearch("x","y").request();
    assert_eq!(lrc.domain, "lrclib.net");
    assert_eq!(lrc.path, "/api/search?track_name=x&artist_name=y");
    assert_eq!(lrc.user_agent(), format!("Mori v{} (https://github.com/jinhuiqian/Mori)", env!("MORI_VERSION_NAME")));
    assert_eq!(q.user_agent(), "Mori");
    assert_eq!(Request::get("api.github.com", String::new()).user_agent(), "Mori");
}

/// NetEase lookups remain ID-only.
pub(crate) fn song_document(id: u64, amll: bool, legacy: bool) -> Option<Value> {
    if id == 0 || cfg!(test) {
        return None;
    }
    let mut request = if amll {
        Request::get("api.amll.dev", format!("/v1/lyrics/get?ncmMusicId={id}"))
    } else {
        let url = if legacy {
            "/api/song/lyric?lv=-1&kv=-1&id="
        } else {
            "/api/song/lyric/v1?lv=-1&kv=-1&yv=-1&ytv=-1&yrv=-1&id="
        };
        Request::get("music.163.com", format!("{url}{id}"))
    };
    if !amll {
        request.headers = "Referer: https://music.163.com/\r\n".into()
    }
    let (code, body) = request.execute().ok()?;
    if code != 200 {
        return None;
    }
    serde_json::from_slice(&body).ok()
}
fn escape(s: &str) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char)
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}
type Translation = (String, Vec<(usize, usize)>);
fn parse(data: &[u8], original: &str) -> Result<Translation> {
    // Only pair verbatim spans. A normalized or redacted source may have
    // different offsets, so never match sentences by count or punctuation.
    let mut stops = Vec::new();
    // Decode only the fields we consume. A response with one missing
    // sentence is not a successful (and cacheable) translation.
    let answer = {
        #[derive(serde::Deserialize)]
        struct Segment {
            trans: String,
            #[serde(default)]
            orig: Option<String>,
        }
        #[derive(serde::Deserialize)]
        struct Reply {
            sentences: Vec<Segment>,
        }
        let reply: Reply = serde_json::from_slice(data).map_err(|_| INVALID)?;
        let mut value = String::new();
        let mut source = Some(0usize);
        for item in reply.sentences {
            if item.trans.is_empty() {
                return Err(INVALID);
            }
            value.push_str(&item.trans);
            source = source.and_then(|pos| {
                let src = item.orig.as_deref()?;
                (!src.is_empty() && original.get(pos..)?.starts_with(src))
                    .then_some(pos + src.len())
            });
            if let Some(end) = source {
                stops.push((end, value.len()));
            }
        }
        if source != Some(original.len()) {
            stops.clear();
        }
        value
    };
    if answer.trim().is_empty() || answer.contains(['\0', '\u{fffd}']) || answer.len() > 262144 {
        return Err(INVALID);
    }
    Ok((answer, stops))
}

use super::memo::{Key, Memo};
pub(super) fn translate(
    provider: u8,
    lang: i32,
    text: &str,
    memo: &mut Memo,
    partial: impl FnMut(&str) -> Result<()>,
) -> Result<Translation> {
    parts(provider, lang, text, memo, partial, |r| {
        r.execute_bounded(512 * 1024)
    })
}

fn parts(
    provider: u8,
    lang: i32,
    text: &str,
    memo: &mut Memo,
    mut partial: impl FnMut(&str) -> Result<()>,
    mut send: impl FnMut(Request) -> Result<(u32, Vec<u8>)>,
) -> Result<Translation> {
    use super::text::guard;
    let mut stops = Vec::new();
    if text.trim().is_empty() || text.encode_utf16().count() > 5000 {
        return Err("请选中 1 到 5000 个字符。");
    }
    if provider != 1 {
        return Err(INVALID);
    }
    let target = *["zh-CN", "en", "ja", "ko"]
        .get(lang as usize)
        .ok_or(INVALID)?;
    let mut remaining = text;
    let mut output = String::new();
    // At most one transient retry for the whole operation. No retry for
    // quota, bad content, redirects or permission errors. Never change host.
    let mut retry = true;
    let mut request = |r: Request| -> Result<(u32, Vec<u8>)> {
        let result = send(r.clone());
        let result = if retry && matches!(result, Ok((408 | 502 | 503 | 504, _)) | Err(INTERRUPTED))
        {
            retry = false;
            std::thread::sleep(std::time::Duration::from_millis(120));
            send(r)
        } else {
            result
        };
        match result {
            Ok((429, _)) => Err("请求过于频繁，请稍后重试。"),
            other => other,
        }
    };
    while !remaining.is_empty() {
        let part = guard::online_part(remaining);
        remaining = &remaining[part.len()..];
        if part.trim().is_empty() {
            output.push_str(part);
            continue;
        }
        let key = Key::new(provider, lang, part);
        let (value, aligned) = if let Some(cached) = memo.get(&key) {
            cached
        } else {
            let mut aligned = Vec::new();
            let translated = guard::online(part, lang, |masked| {
                if masked.len() > 1400 {
                    return Err("该段文字过长，请缩短选区。");
                }
                let path = format!(
                    "/translate_a/single?client=gtx&sl=auto&tl={target}&dt=t&dj=1&q={}",
                    escape(masked)
                );
                let (status, body) = request(Request::get("translate.googleapis.com", path))?;
                if status != 200 {
                    return Err(FAIL);
                }
                let (value, ranges) = parse(&body, masked)?;
                if masked == part {
                    aligned = ranges;
                }
                Ok(value)
            })?;
            if aligned.last() != Some(&(part.len(), translated.len())) {
                aligned.clear();
            }
            memo.put(key, &translated, &aligned);
            (translated, aligned)
        };
        if !output.is_empty()
            && !output.ends_with(char::is_whitespace)
            && !value.starts_with(char::is_whitespace)
        {
            if part.starts_with('\n') {
                output.push('\n');
            } else if lang == 1 {
                output.push(' ');
            }
        }
        let end = text.len() - remaining.len();
        let left = end - part.len();
        let right = output.len();
        output.push_str(&value);
        if aligned.is_empty() {
            stops.push((end, output.len()));
        } else {
            stops.extend(aligned.into_iter().map(|(a, b)| (left + a, right + b)));
        }
        if output.len() > 262144 {
            return Err(INVALID);
        }
        if !remaining.is_empty() {
            if part.ends_with('\n') && !output.ends_with('\n') {
                output.push('\n');
            }
            partial(&output)?;
        }
    }
    if let Some(last) = stops.last_mut() {
        *last = (text.len(), output.len());
    }
    Ok((output, stops))
}

#[cfg(test)]
fn translate_with(
    provider: u8,
    lang: i32,
    text: &str,
    send: impl FnMut(Request) -> Result<(u32, Vec<u8>)>,
) -> Result<String> {
    parts(provider, lang, text, &mut Memo::default(), |_| Ok(()), send).map(|v| v.0)
}
#[test]
fn pair_exact_google_sentences_without_guessing_or_sending_twice() {
    let s = "Check first. 🙂 Then reply.";
    let reply = r#"{"sentences":[{"orig":"Check first. ","trans":"先核对。"},{"orig":"🙂 Then reply.","trans":"🙂 再回复。"}]}"#;
    let mut memo = Memo::default();
    let result = parts(
        1,
        0,
        s,
        &mut memo,
        |_| Ok(()),
        |_| Ok((200, reply.as_bytes().to_vec())),
    )
    .unwrap();
    assert_eq!(
        result.1,
        [
            ("Check first. ".len(), "先核对。".len()),
            (s.len(), result.0.len())
        ]
    );
    assert_eq!(
        result,
        parts(1, 0, s, &mut memo, |_| Ok(()), |_| panic!()).unwrap()
    );
    assert!(parse(reply.as_bytes(), "changed").unwrap().1.is_empty());
}
#[test]
fn interrupted_online_job_only_resumes_unfinished_chunks() {
    let input = format!(
        "{}Send to accounts@example.org before tomorrow.",
        "Here is the invoice. ".repeat(66)
    );
    let mut memo = Memo::default();
    let mut progress = Vec::new();
    let mut calls = 0;
    let first = parts(
        1,
        0,
        &input,
        &mut memo,
        |s| {
            progress.push(s.to_owned());
            Ok(())
        },
        |r| {
            calls += 1;
            assert_eq!(r.domain, "translate.googleapis.com");
            assert!(!r.path.contains("example"));
            if calls == 1 {
                return Ok((200, br#"{"sentences":[{"trans":"first"}]}"#.to_vec()));
            }
            assert!(r.path.contains("X1"));
            Ok((429, vec![]))
        },
    );
    assert!(first.is_err());
    assert_eq!(progress, ["first"]);
    assert_eq!(calls, 2);
    let result = parts(
        1,
        0,
        &input,
        &mut memo,
        |_| Ok(()),
        |r| {
            calls += 1;
            assert!(r.path.contains("X1") && !r.path.contains("example"));
            Ok((200, br#"{"sentences":[{"trans":"second X1"}]}"#.to_vec()))
        },
    )
    .unwrap();
    assert_eq!(calls, 3);
    assert_eq!(result.0, "firstsecond accounts@example.org");
    assert_eq!(result.1.len(), 2);
    assert_eq!(
        parts(1, 0, &input, &mut memo, |_| Ok(()), |_| panic!()).unwrap(),
        result
    );
}

#[test]
fn retry_only_transient_failures_and_reject_truncated_or_invalid_results() {
    let mut calls = 0;
    let result = translate_with(1, 0, "hello", |r| {
        calls += 1;
        assert_eq!(r.domain, "translate.googleapis.com");
        if calls == 1 {
            return Ok((503, vec![]));
        }
        Ok((200, br#"{"sentences":[{"trans":"OK"}]}"#.to_vec()))
    });
    assert_eq!(result.as_deref(), Ok("OK"));
    assert_eq!(calls, 2);
    assert!(parse(
        br#"{"sentences":[{"trans":"partial"},{"orig":"missing"}]}"#,
        ""
    )
    .is_err());
    assert!(parse(br#"{"sentences":[{"trans":"\ufffd"}]}"#, "").is_err());
}

#[cfg(test)]
#[test]
fn provider_is_explicit_and_requests_are_bounded() {
    let sample = "A? + 中&";
    assert_eq!(
        translate_with(1, 0, sample, |r| {
            assert_eq!(r.domain, "translate.googleapis.com");
            assert!(r.path.ends_with("q=A%3F%20%2B%20%E4%B8%AD%26"));
            Ok((
                200,
                br#"{"sentences":[{"trans":"one"},{"trans":" two"}]}"#.to_vec(),
            ))
        })
        .unwrap(),
        "one two"
    );
    assert!(translate_with(2, 0, sample, |_| panic!("retired provider")).is_err());
    assert!(translate_with(0, 0, sample, |_| panic!()).is_err());
    assert!(translate_with(1, 0, sample, |_| Ok((302, vec![]))).is_err())
}
