//! Chromium SNSS v3. Replay the window and tab changes without decoding
//! history entries. Read text only for the current navigation of open tabs.
use super::*;
use std::io::{BufReader, Read, Seek, SeekFrom};
pub(super) struct Frame {
    pub profile: String,
    caption: String,
    pub pages: Vec<Tab>,
    pub active: usize,
}
pub(super) fn root(exe: &str) -> Option<&'static str> {
    match exe.rsplit('\\').next()?.to_ascii_lowercase().as_str() {
        "chrome.exe" => Some(r"Google\Chrome\User Data"),
        "msedge.exe" => Some(r"Microsoft\Edge\User Data"),
        "brave.exe" => Some(r"BraveSoftware\Brave-Browser\User Data"),
        "vivaldi.exe" => Some(r"Vivaldi\User Data"),
        _ => None,
    }
}
pub(super) fn profile(name: &str) -> bool {
    name == "Default"
        || name
            .strip_prefix("Profile ")
            .is_some_and(|v| (1..=5).contains(&v.len()) && v.bytes().all(|x| x.is_ascii_digit()))
}
pub(super) fn private(s: &str) -> bool {
    let lower = s.to_lowercase();
    [
        "inprivate",
        "incognito",
        "无痕",
        "隐身",
        "隐私浏览",
        "無痕",
        "隱私瀏覽",
        "无迹",
        "訪客模式",
        "访客模式",
        "private window",
        "private browsing",
        "guest mode",
    ]
    .iter()
    .any(|v| lower.contains(v))
}
fn unescape(s: &str) -> Option<String> {
    let mut bytes = vec![];
    let mut it = s.bytes();
    while let Some(b) = it.next() {
        if b == b'%' {
            let hex = |n: u8| (n as char).to_digit(16).map(|n| n as u8);
            bytes.push(hex(it.next()?)? * 16 + hex(it.next()?)?)
        } else {
            bytes.push(b)
        }
    }
    String::from_utf8(bytes).ok()
}
pub(super) fn host(url: &str) -> Option<&str> {
    if link::web(url)? != url {
        return None;
    }
    if let Some((_, q)) = url.split_once(['?', '#']) {
        let decoded = unescape(q)?.to_ascii_lowercase();
        if decoded.chars().any(char::is_control) {
            return None;
        }
        for part in decoded.split(['?', '&', '#', ';']) {
            let Some((key, _)) = part.split_once('=') else {
                continue;
            };
            if matches!(
                key.trim(),
                "access_token"
                    | "refresh_token"
                    | "auth_token"
                    | "token"
                    | "id_token"
                    | "session"
                    | "sessionid"
                    | "password"
                    | "passwd"
                    | "code"
                    | "apikey"
                    | "api_key"
                    | "sig"
                    | "signature"
                    | "x-amz-signature"
                    | "key"
                    | "ticket"
                    | "sso"
                    | "samlresponse"
            ) {
                return None;
            }
        }
    }
    url.split_once("://")?.1.split(['/', '?', '#']).next()
}
pub(super) fn matches(caption: &str, title: &str) -> bool {
    if title.is_empty() {
        return false;
    }
    let a = caption.to_lowercase();
    let b = title.to_lowercase();
    a.strip_prefix(&b).is_some_and(|tail| {
        tail.is_empty() || [" - ", " – ", " — "].iter().any(|v| tail.starts_with(v))
    })
}
pub(super) fn take(frames: &mut Vec<Frame>, caption: &str) -> Option<Frame> {
    if private(caption) {
        return None;
    }
    let candidates = || {
        frames
            .iter()
            .enumerate()
            .filter(|(_, f)| matches(caption, &f.caption))
    };
    let (i, f) = candidates().max_by_key(|(_, f)| f.caption.len())?;
    if candidates()
        .any(|(j, g)| i != j && g.caption.len() == f.caption.len() && g.profile != f.profile)
    {
        return None;
    }
    Some(frames.remove(i))
}
#[derive(Default)]
struct History {
    window: i32,
    order: i32,
    selected: Option<i32>,
    entries: BTreeMap<i32, (u64, usize)>,
}
impl History {
    fn prune(&mut self, start: i32, count: i32) {
        if start < 0 || count < 1 {
            return;
        }
        for (n, loc) in self.entries.split_off(&start) {
            if n - start >= count {
                self.entries.insert(n - count, loc);
            }
        }
        if let Some(n) = self.selected.filter(|n| *n >= start) {
            self.selected = Some(if n - start >= count {
                n - count
            } else {
                start - 1
            });
        }
    }
}
fn int(b: &[u8], i: usize) -> Option<i32> {
    Some(i32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?))
}
fn current(input: &mut (impl Read + Seek), (offset, len): (u64, usize)) -> Option<Tab> {
    input.seek(SeekFrom::Start(offset)).ok()?;
    let mut data = vec![0; len];
    input.read_exact(&mut data).ok()?;
    let n = int(&data, 0)? as usize;
    if !(1..=8192).contains(&n) {
        return None;
    }
    let url = std::str::from_utf8(data.get(4..4 + n)?).ok()?.to_string();
    let pos = 4 + n.next_multiple_of(4);
    let len = usize::try_from(int(&data, pos)?).ok()?;
    if len > (data.len() - pos - 4) / 2 {
        return None;
    }
    let units = data[pos + 4..]
        .chunks_exact(2)
        .take(len.min(220))
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .collect::<Vec<_>>();
    Some(Tab {
        url,
        title: String::from_utf16_lossy(&units).trim().to_owned(),
    })
}
pub(super) fn parse(
    mut input: impl Read + Seek,
    name: &str,
    live: &dyn Fn() -> bool,
) -> Option<Vec<Frame>> {
    let limit = input.seek(SeekFrom::End(0)).ok()?;
    if !(8..=128 << 20).contains(&limit) {
        return None;
    }
    input.rewind().ok()?;
    let mut header = [0; 8];
    input.read_exact(&mut header).ok()?;
    if &header != b"SNSS\x03\0\0\0" {
        return None;
    }
    let mut tabs = BTreeMap::<i32, History>::new();
    let mut windows = BTreeMap::<i32, (bool, i32)>::new();
    let mut pos = 8u64;
    let mut records = 0;
    let mut payload = [0u8; 65536];
    while pos + 3 <= limit {
        if records >= 250000
            || tabs.len() > 5000
            || windows.len() > 500
            || records % 256 == 0 && !live()
        {
            return None;
        }
        records += 1;
        let mut length = [0; 2];
        input.read_exact(&mut length).ok()?;
        let size = u16::from_le_bytes(length) as usize;
        pos += 2;
        if size == 0 || pos + size as u64 > limit {
            break;
        }
        let buf = &mut payload[..size];
        input.read_exact(buf).ok()?;
        if let Some(a) = int(buf, 1) {
            let b = int(buf, 5).unwrap_or(-1);
            match buf[0] {
                0 if b > 0 => tabs.entry(b).or_default().window = a,
                2 => tabs.entry(a).or_default().order = b,
                5 => tabs.entry(a).or_default().prune(b, i32::MAX),
                6 if size >= 21 => {
                    let index = int(buf, 9)?;
                    if (0..100000).contains(&index) {
                        tabs.entry(b)
                            .or_default()
                            .entries
                            .insert(index, (pos + 13, size - 13));
                    }
                }
                7 => tabs.entry(a).or_default().selected = Some(b),
                8 => windows.entry(a).or_default().1 = b,
                9 => windows.entry(a).or_default().0 = b == 0,
                11 => tabs.entry(a).or_default().prune(0, b),
                16 => {
                    tabs.remove(&a);
                }
                17 => {
                    windows.remove(&a);
                    tabs.retain(|_, t| t.window != a)
                }
                24 if size >= 13 => tabs.entry(a).or_default().prune(b, int(buf, 9)?),
                _ => {}
            }
        }
        pos += size as u64;
    }
    let mut result = vec![];
    for (id, (normal, selected)) in windows {
        if !normal {
            continue;
        }
        let mut group = tabs.values().filter(|t| t.window == id).collect::<Vec<_>>();
        group.sort_by_key(|t| t.order);
        let mut frame = Frame {
            profile: name.into(),
            caption: String::new(),
            pages: vec![],
            active: 0,
        };
        for t in group {
            if !live() {
                return None;
            }
            let Some(loc) = t.selected.and_then(|i| t.entries.get(&i)) else {
                continue;
            };
            let Some(tab) = current(&mut input, *loc) else {
                continue;
            };
            if t.order == selected {
                frame.caption = tab.title.clone()
            }
            if host(&tab.url).is_none() {
                continue;
            }
            if t.order == selected {
                frame.active = frame.pages.len()
            }
            frame.pages.push(tab);
        }
        if !frame.pages.is_empty() && !frame.caption.is_empty() {
            result.push(frame)
        }
    }
    Some(result)
}
pub(super) fn read(relative: &str, live: &dyn Fn() -> bool) -> Vec<Frame> {
    let mut result = vec![];
    let Some(app) = std::env::var_os("LOCALAPPDATA") else {
        return result;
    };
    let base = PathBuf::from(app).join(relative);
    if !disk::scan::plain_path(&base) {
        return result;
    }
    let Ok(dirs) = fs::read_dir(base) else {
        return result;
    };
    for folder in dirs
        .flatten()
        .filter(|d| profile(&d.file_name().to_string_lossy()))
        .take(24)
    {
        if !live() {
            break;
        }
        let path = folder.path().join("Sessions");
        if !disk::scan::plain_path(&path) {
            continue;
        }
        let Ok(files) = fs::read_dir(path) else {
            continue;
        };
        let latest = files
            .flatten()
            .filter(|f| {
                f.file_name()
                    .to_string_lossy()
                    .strip_prefix("Session_")
                    .is_some_and(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
            })
            .max_by_key(|f| f.metadata().ok().and_then(|m| m.modified().ok()));
        let Some(file) = latest.filter(|v| documents::regular(&v.path())) else {
            continue;
        };
        let Ok(reader) = fs::File::open(file.path()) else {
            continue;
        };
        if let Some(frames) = parse(
            BufReader::with_capacity(65536, reader),
            &folder.file_name().to_string_lossy(),
            live,
        ) {
            result.extend(frames)
        }
    }
    result
}
