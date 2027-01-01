//! The profile worker is the only writer. This index is local to Windows,
//! shared across device pages and compatible with ScreenshotStore's DPAPI data.
mod view;
use super::*;
use crate::todo::picture::{decode_bounded, Pixels};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};
pub use view::{Button, Gallery};
use windows_sys::Win32::{
    Foundation::{FILETIME, SYSTEMTIME},
    System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime},
};
const INVALID: &str = "图片历史无法读取，已保留原文件。";
const WRITE: &str = "图片历史保存失败。";
const PAGE: usize = 24;
pub const THUMB_READY: u32 = WM_APP + 0x673;
const LIMIT: usize = 100 * 1024 * 1024;
type Result<T> = std::result::Result<T, &'static str>;
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Pose {
    pub x: i32,
    pub y: i32,
    pub scale: f64,
    pub opacity: i32,
    pub rotation: i32,
    pub flip: bool,
}
impl Pose {
    pub fn at(x: i32, y: i32) -> Self {
        Self {
            x,
            y,
            scale: 1.,
            opacity: 255,
            rotation: 0,
            flip: false,
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Entry {
    id: String,
    hash: String,
    created_at: String,
    bytes: u64,
    width: u32,
    height: u32,
    keep: bool,
    pinned: bool,
    #[serde(flatten)]
    position: Pose,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    search_text: String,
}
pub(super) fn date(ms: i64, local: bool) -> String {
    let n = ((ms.max(0) as u64) + 11644473600000) * 10000;
    let time = FILETIME {
        dwLowDateTime: n as u32,
        dwHighDateTime: (n >> 32) as u32,
    };
    unsafe {
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        FileTimeToSystemTime(&time, &mut utc);
        let mut s = utc;
        if local {
            SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut s);
        }
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
            s.wYear, s.wMonth, s.wDay, s.wHour, s.wMinute, s.wSecond, s.wMilliseconds
        )
    }
}
fn label(utc: &str) -> String {
    timestamp(utc)
        .map(|ms| date(ms, true)[..16].replace('T', " "))
        .unwrap_or_default()
}
// Legacy transfer import identifies items at whole-second resolution.
pub(super) fn timestamp(utc: &str) -> Option<i64> {
    shot_time(utc).map(|n| n.div_euclid(1000) * 1000)
}
fn shot_time(utc: &str) -> Option<i64> {
    use windows_sys::Win32::System::Time::SystemTimeToFileTime;
    let mut parts = utc.split(|c: char| !c.is_ascii_digit());
    let mut next = || parts.next()?.parse::<u16>().ok();
    let (y, m, d, h, minute, sec) = (next()?, next()?, next()?, next()?, next()?, next()?);
    // Older entries may contain no fraction or a seven-digit .NET one.
    let mut millis = 0;
    if let Some(fraction) = utc.get(19..).and_then(|s| s.strip_prefix('.')) {
        for (factor, digit) in [100, 10, 1]
            .into_iter()
            .zip(fraction.bytes().take_while(u8::is_ascii_digit))
        {
            millis += factor * u16::from(digit - b'0');
        }
    }
    let s = SYSTEMTIME {
        wYear: y,
        wMonth: m,
        wDay: d,
        wHour: h,
        wMinute: minute,
        wSecond: sec,
        wMilliseconds: millis,
        ..unsafe { std::mem::zeroed() }
    };
    let mut ft: FILETIME = unsafe { std::mem::zeroed() };
    if unsafe { SystemTimeToFileTime(&s, &mut ft) } == 0 {
        return None;
    }
    let n = ((ft.dwHighDateTime as u64) << 32) | ft.dwLowDateTime as u64;
    Some((n / 10000) as i64 - 11644473600000)
}
pub(super) fn export_name(ms: i64) -> String {
    let date = date(ms, true);
    let stamp = date[..19].replace(['-', ':'], "").replace('T', "-");
    format!("截图-{stamp}-{}.png", &date[20..23])
}
fn hash(data: &[u8]) -> Result<String> {
    store::digest(data).map(|v| v.to_ascii_uppercase())
}
fn key(s: &str) -> String {
    let mut normalized = String::with_capacity(s.len());
    normalized.extend(s.chars().filter(|c| !c.is_whitespace()));
    if normalized
        .chars()
        .any(|c| !c.is_ascii() && c.is_uppercase())
    {
        normalized.to_lowercase()
    } else {
        normalized.make_ascii_lowercase();
        normalized
    }
}
// Build terms once for the page. OCR text is already normalized when indexed.
struct ShotQuery {
    joined: String,
    terms: Vec<(String, String)>,
}
impl ShotQuery {
    fn new(input: &str, today: Day) -> Self {
        let input = input.to_lowercase();
        let joined = key(&input);
        let mut chunks: Vec<String> = Vec::new();
        for word in input.split_whitespace() {
            // Treat "1920 × 1080" as a single dimension, including mixed spacing.
            let mul = ['×', 'x', '*'];
            if let Some(prev) = chunks.last_mut() {
                let digits = |s: &str| !s.is_empty() && s.bytes().all(|d| d.is_ascii_digit());
                if (digits(prev)
                    && word.starts_with(mul)
                    && (word.len() == word.chars().next().unwrap().len_utf8()
                        || digits(word.trim_start_matches(mul))))
                    || (prev.ends_with(mul) && digits(prev.trim_end_matches(mul)) && digits(word))
                {
                    prev.push_str(word);
                    continue;
                }
            }
            chunks.push(word.to_string());
        }
        let terms = chunks
            .into_iter()
            .map(|text| {
                let normalized = text.replace(['×', '*'], "x");
                let calendar = match text.as_str() {
                    "今天" => today.iso(),
                    "昨天" => today.add(-1).iso(),
                    _ => {
                        let raw = text
                            .replace(['年', '月', '/', '.'], "-")
                            .trim_end_matches(['日', '号'])
                            .trim_end_matches('-')
                            .to_owned();
                        let fields = raw.split('-').collect::<Vec<_>>();
                        match &fields[..] {
                            [y, _, _] if y.len() == 4 => {
                                Day::parse(&raw).map(|v| v.iso()).unwrap_or(raw)
                            }
                            [y, m] if y.len() == 4 => Day::parse(&format!("{y}-{m}-1"))
                                .map(|v| v.iso()[..7].to_owned())
                                .unwrap_or(raw),
                            [m, d] if m.len() <= 2 && d.len() <= 2 => {
                                Day::parse(&format!("2000-{m}-{d}"))
                                    .map(|v| v.iso()[4..].to_owned())
                                    .unwrap_or(raw)
                            }
                            [m] if text.ends_with('月') => Day::parse(&format!("2000-{m}-1"))
                                .map(|v| v.iso()[4..8].to_owned())
                                .unwrap_or(raw),
                            _ => raw,
                        }
                    }
                };
                (normalized, calendar)
            })
            .collect();
        Self { joined, terms }
    }
    fn fits(&self, when: &str, width: u32, height: u32, indexed: &str) -> bool {
        if self.joined.is_empty() || indexed.contains(&self.joined) {
            return true;
        }
        let size = format!("{width}x{height}");
        let text = if indexed
            .chars()
            .any(|c| c.is_whitespace() || c.is_uppercase())
        {
            std::borrow::Cow::Owned(key(indexed))
        } else {
            std::borrow::Cow::Borrowed(indexed)
        };
        text.contains(&self.joined)
            || self.terms.iter().all(|(part, calendar)| {
                (!calendar.is_empty() && when.contains(calendar))
                    || size.contains(part)
                    || text.contains(part)
            })
    }
}

#[test]
fn gallery_matches_dates_dimensions_and_indexed_words_together() {
    let today = Day::new(2027, 1, 1).unwrap();
    let fits = |query, stamp| {
        ShotQuery::new(query, today).fits(stamp, 1920, 1080, "Project summary 会议纪要")
    };
    for q in [
        "昨天 纪要",
        "12月31日 1920 × 1080",
        "2026/12/31 纪要 PROJECT",
        "12/31 08:32",
        "1920*1080",
        "projectsummary",
    ] {
        assert!(fits(q, "2026-12-31 08:32"), "{q}");
    }
    assert!(fits("1月2日", "2027-01-02 05:31"));
    assert!(fits("2027.1.2", "2027-01-02 05:31"));
    assert!(!fits("1月2日", "2027-11-22 08:32"));
    assert!(!fits("今天 会议", "2026-12-31 08:32"));
    assert!(!fits("1920 × 720", "2027-01-01 08:32"));
}

fn read(path: &Path, max: usize) -> Result<Vec<u8>> {
    if !documents::regular(path) {
        return Err(INVALID);
    }
    let mut data = store::bounded(path, max + 4096).map_err(|_| INVALID)?;
    store::protect(&mut data, false).map_err(|_| INVALID)
}
fn write(path: &Path, plain: &mut [u8]) -> Result<()> {
    let protected = store::protect(plain, true).map_err(|_| WRITE)?;
    store::atomic(path, &protected).map_err(|_| WRITE)
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Use {
    Pin,
    Restore,
    Reopen,
    Send(u64),
    Copy(clip::Write),
    Edit,
    Ocr,
    Translate,
    Todo,
    Preview,
}
pub struct Open {
    pub action: Use,
    pub hash: String,
    pub png: Vec<u8>,
    pub decoded: Option<Pixels>,
    pub pose: Pose,
}
pub(super) enum ExportImage {
    Capture(Pixels),
    Pin(std::sync::Arc<Vec<u8>>),
    Oriented(Pixels),
}
pub(super) struct Export {
    pub id: u64,
    pub path: documents::SaveTarget,
    pub image: ExportImage,
    pub guard: std::sync::Arc<std::sync::atomic::AtomicU64>,
    pub epoch: u64,
}
pub enum Op {
    Export(Box<Export>),
    Editor(Box<(settings::EditorStyles, settings::EditorStyles)>),
    List(String, bool, usize),
    Restore,
    Add(std::sync::Arc<Vec<u8>>, Option<Pose>),
    Pixels(u32, u32, Vec<u8>),
    Position(String, Option<Pose>),
    Keep(String, bool),
    Remove(String),
    Read(String, Use),
    Drag(String, u64),
    Index(String, String),
    Save(String, documents::SaveTarget),
}
#[derive(Clone)]
pub struct Row {
    entry: Entry,
    label: String,
    root: std::sync::Arc<PathBuf>,
    key: u128,
}
impl Row {
    fn thumbnail(&self, live: &dyn Fn() -> bool) -> Option<Pixels> {
        use std::os::windows::fs::MetadataExt;
        let meta = fs::symlink_metadata(self.root.as_path()).ok()?;
        if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 {
            return None;
        }
        if !live() {
            return None;
        }
        let pixels = image(&self.root, &self.entry).ok()?;
        if !live() {
            return None;
        }
        crate::todo::picture::history_thumbnail(&pixels, live)
    }
}
#[derive(Default)]
pub struct Overview {
    pins: bool,
    kept: bool,
}
pub enum Reply {
    Export(u64, Result<Option<std::sync::Arc<Vec<u8>>>>),
    Editor(Result<settings::EditorStyles>),
    Rows(Vec<Row>, usize, usize, Overview),
    ListFailed(&'static str),
    Pins(Vec<String>),
    MissingPin(String),
    RecallFailed(String, &'static str),
    Open(Open),
    Drag(u64, String, Result<Vec<u8>>),
    Preview(String, Result<Pixels>),
    Changed,
    Indexed,
    Done,
}
pub struct Request(pub u64, pub Op);
pub struct Response(pub u64, pub Result<Reply>);
fn image(root: &Path, e: &Entry) -> Result<Vec<u8>> {
    let data = read(&root.join(format!("{}.bin", e.id)), LIMIT)?;
    if data.len() as u64 != e.bytes || hash(&data)? != e.hash {
        return Err(INVALID);
    }
    Ok(data)
}
pub fn request(base: &Path, req: Request) -> Response {
    let Request(ticket, op) = req;
    let reopening = match &op {
        Op::Read(id, Use::Reopen) => Some(id.clone()),
        _ => None,
    };
    let list = matches!(op, Op::List(..));
    let preview = match &op {
        Op::Read(id, Use::Preview) => Some(id.clone()),
        _ => None,
    };
    let result = match run(base, op) {
        Err(error) if reopening.is_some() => Ok(Reply::RecallFailed(reopening.unwrap(), error)),
        Err(error) if list => Ok(Reply::ListFailed(error)),
        Err(error) if preview.is_some() => Ok(Reply::Preview(preview.unwrap(), Err(error))),
        other => other,
    };
    Response(ticket, result)
}
pub(super) fn import_blobs(root: &Path) -> Result<Vec<String>> {
    Ok(entries(&root.join("index.bin"))?
        .into_iter()
        .map(|e| format!("{}.bin", e.id))
        .collect())
}
pub(super) fn validate_import(root: &Path) -> Result<()> {
    for entry in entries(&root.join("index.bin"))? {
        image(root, &entry)?;
    }
    Ok(())
}
fn entries(path: &Path) -> Result<Vec<Entry>> {
    let rows: Vec<Entry> = if path.try_exists().map_err(|_| INVALID)? {
        serde_json::from_slice(&read(path, 32 << 20)?).map_err(|_| INVALID)?
    } else {
        vec![]
    };
    let mut ids = HashSet::new();
    for item in &rows {
        if item.id.len() != 32
            || !item.id.bytes().all(|v| v.is_ascii_hexdigit())
            || !ids.insert(item.id.to_ascii_lowercase())
            || item.bytes > LIMIT as u64
            || item.width == 0
            || item.height == 0
            || item.width as u64 * item.height as u64 > 64_000_000
            || item.hash.len() != 64
            || !item.hash.bytes().all(|v| v.is_ascii_hexdigit())
            || !item.position.scale.is_finite()
            || item.created_at.len() < 19
            || timestamp(&item.created_at).is_none()
        {
            return Err(INVALID);
        }
    }
    Ok(rows)
}
#[derive(Clone)]
pub(crate) struct RecentShot {
    id: String,
    hash: String,
    pub at: i64,
    pub size: String,
    pub name: String,
}
impl RecentShot {
    pub fn load(&self, base: &Path) -> Result<Vec<u8>> {
        let root = base.join("screenshots");
        let rows = entries(&root.join("index.bin"))?;
        let row = rows
            .iter()
            .find(|r| r.id == self.id && r.hash == self.hash)
            .ok_or(INVALID)?;
        image(&root, row)
    }
}
pub(super) fn recent(base: &Path) -> Result<Vec<RecentShot>> {
    let mut all = entries(&base.join("screenshots/index.bin"))?;
    all.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    let since = planner::now() - 7 * 86400000;
    Ok(all
        .into_iter()
        .take(12)
        .filter_map(|e| {
            let at = shot_time(&e.created_at)?;
            if at < since {
                return None;
            }
            Some(RecentShot {
                id: e.id,
                hash: e.hash,
                at,
                size: format!("{} × {}", e.width, e.height),
                name: export_name(at),
            })
        })
        .collect())
}
pub(super) fn encode(Pixels(w, h, mut bgra): Pixels) -> Result<Vec<u8>> {
    if w == 0
        || h == 0
        || w as u64 * h as u64 > 64_000_000
        || bgra.len() != w as usize * h as usize * 4
    {
        return Err(INVALID);
    }
    for p in bgra.chunks_exact_mut(4) {
        p.swap(0, 2)
    }
    let mut bytes = vec![];
    let mut enc = png::Encoder::new(&mut bytes, w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_compression(png::Compression::Fast);
    enc.write_header()
        .map_err(|_| WRITE)?
        .write_image_data(&bgra)
        .map_err(|_| WRITE)?;
    Ok(bytes)
}
fn export(base: &Path, job: Export) -> Result<Option<std::sync::Arc<Vec<u8>>>> {
    let current = || job.guard.load(std::sync::atomic::Ordering::Acquire) == job.epoch;
    if !current() {
        return Err("保存已中止。");
    }
    if job.path.path().starts_with(base.join("screenshots"))
        || !job
            .path
            .path()
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
    {
        return Err("请选择其他 PNG 保存位置。");
    }
    // A pin already has its own history entry. Save the original PNG
    // without recoding it, and encode transformed pixels on this worker.
    let keep = matches!(&job.image, ExportImage::Capture(_));
    let bytes = match job.image {
        ExportImage::Pin(bytes) => bytes,
        ExportImage::Capture(pixels) | ExportImage::Oriented(pixels) => {
            std::sync::Arc::new(encode(pixels).map_err(|_| "无法生成 PNG，请缩小选区。")?)
        }
    };
    if !current() {
        return Err("保存已中止。");
    }
    job.path.write(&bytes, current)?;
    Ok(keep.then_some(bytes))
}
fn run(base: &Path, op: Op) -> Result<Reply> {
    // Saving the user's file must work even if the history index needs repair.
    if let Op::Export(job) = op {
        return Ok(Reply::Export(job.id, export(base, *job)));
    }
    if let Op::Editor(change) = op {
        let (before, next) = *change;
        return Ok(Reply::Editor(
            settings::save_editor(base, before, next).map(|_| next),
        ));
    }
    let root = base.join("screenshots");
    let path = root.join("index.bin");
    if !root.try_exists().map_err(|_| INVALID)? && matches!(op, Op::Restore | Op::List(..)) {
        return Ok(if matches!(op, Op::Restore) {
            Reply::Pins(vec![])
        } else {
            Reply::Rows(vec![], 0, 0, Overview::default())
        });
    }
    documents::safe_dir(&root)?;
    let mut rows = entries(&path)?;
    let find = |rows: &[Entry], id: &str| rows.iter().position(|r| r.hash == id).ok_or(INVALID);
    let save = |rows: &[Entry]| {
        let mut raw = serde_json::to_vec(rows).map_err(|_| WRITE)?;
        if raw.len() > 32 << 20 {
            return Err(WRITE);
        }
        write(&path, &mut raw)
    };
    let op = match op {
        Op::Pixels(w, h, bgra) => Op::Add(std::sync::Arc::new(encode(Pixels(w, h, bgra))?), None),
        other => other,
    };
    let mut added = None;
    let mut retire = vec![];
    let prune = matches!(op, Op::Add(..) | Op::Restore);
    let restore = matches!(op, Op::Restore);
    let mut reply = Reply::Changed;
    match op {
        Op::List(q, kept, page) => {
            let local = date(planner::now(), true);
            let query = ShotQuery::new(&q, Day::parse(&local[..10]).ok_or(INVALID)?);
            let overview = Overview {
                pins: rows.iter().any(|v| v.pinned),
                kept: rows.iter().any(|v| v.keep),
            };
            let mut matches = Vec::new();
            for mut row in rows {
                if kept && !row.keep {
                    continue;
                }
                let when = label(&row.created_at);
                if !query.fits(&when, row.width, row.height, &row.search_text) {
                    continue;
                }
                row.search_text = String::new();
                matches.push((row, when));
            }
            matches.sort_by(|a, b| b.0.created_at.cmp(&a.0.created_at));
            let total = matches.len();
            let page = page.min(total.saturating_sub(1) / PAGE);
            let root = std::sync::Arc::new(root);
            let views = matches
                .into_iter()
                .skip(page * PAGE)
                .take(PAGE)
                .map(|(entry, label)| {
                    let key = u128::from_str_radix(&entry.id, 16).map_err(|_| INVALID)?;
                    Ok(Row {
                        entry,
                        label,
                        root: root.clone(),
                        key,
                    })
                })
                .collect::<Result<Vec<_>>>()?;
            return Ok(Reply::Rows(views, total, page, overview));
        }
        Op::Drag(id, token) => {
            let row = &rows[find(&rows, &id)?];
            return Ok(Reply::Drag(
                token,
                export_name(shot_time(&row.created_at).ok_or(INVALID)?),
                image(&root, row),
            ));
        }
        Op::Read(id, action) => {
            // A user may have deleted the history entry or pinned it again
            // while the shortcut was queued. Never recreate retired data.
            if action == Use::Reopen && !rows.iter().any(|r| r.hash == id && !r.pinned) {
                return Ok(Reply::MissingPin(id));
            }
            if action == Use::Preview {
                let pixels = find(&rows, &id).and_then(|index| {
                    let data = image(&root, &rows[index])?;
                    let _apartment = link::gallery::Apartment::new();
                    link::gallery::decode_preview(&data, 32768, 64_000_000, 8192, 12_000_000)
                        .or_else(|| decode_bounded(&data, 8192, 12_000_000))
                        .ok_or(INVALID)
                });
                return Ok(Reply::Preview(id, pixels));
            }
            let e = &rows[find(&rows, &id)?];
            let png = image(&root, e)?;
            let (png, decoded) = if matches!(action, Use::Copy(_)) {
                let decoded = clip::compatibility_pixels(&png);
                (png, decoded)
            } else if matches!(action, Use::Edit | Use::Ocr | Use::Translate) {
                (
                    vec![],
                    Some(decode_bounded(&png, 32768, 64_000_000).ok_or(INVALID)?),
                )
            } else {
                (png, None)
            };
            return Ok(Reply::Open(Open {
                action,
                hash: id,
                png,
                decoded,
                pose: e.position,
            }));
        }
        Op::Save(id, dest) => {
            if !dest
                .path()
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("png"))
                || dest.path().starts_with(&root)
            {
                return Err("请选择 PNG 文件。");
            }
            let bytes = image(&root, &rows[find(&rows, &id)?])?;
            dest.write(&bytes, || true)?;
            return Ok(Reply::Done);
        }
        Op::Add(mut data, pin) => {
            if data.len() > LIMIT || data.len() < 24 || data[..8] != *b"\x89PNG\r\n\x1a\n" {
                return Err(INVALID);
            }
            let width = u32::from_be_bytes(data[16..20].try_into().unwrap());
            let height = u32::from_be_bytes(data[20..24].try_into().unwrap());
            if width == 0 || height == 0 || width as u64 * height as u64 > 64_000_000 {
                return Err(INVALID);
            }
            let hash = hash(&data)?;
            let now = date(planner::now(), false);
            if let Ok(i) = find(&rows, &hash) {
                let e = &mut rows[i];
                e.created_at = now;
                if let Some(p) = pin {
                    e.position = p;
                    e.pinned = true
                }
            } else {
                let id = draft::id().ok_or(WRITE)?;
                let blob = root.join(format!("{id}.bin"));
                write(&blob, std::sync::Arc::make_mut(&mut data).as_mut_slice())?;
                added = Some(blob);
                rows.push(Entry {
                    id,
                    hash,
                    created_at: now,
                    bytes: data.len() as u64,
                    width,
                    height,
                    keep: false,
                    pinned: pin.is_some(),
                    position: pin.unwrap_or_else(|| Pose::at(80, 80)),
                    search_text: String::new(),
                })
            }
        }
        Op::Position(id, value) => {
            let i = find(&rows, &id)?;
            if rows[i].pinned == value.is_some() {
                if value.is_none_or(|v| v == rows[i].position) {
                    return Ok(Reply::Done);
                }
                // Only coordinates, zoom or orientation changed. No gallery tile changed.
                reply = Reply::Done;
            }
            rows[i].pinned = value.is_some();
            if let Some(v) = value {
                rows[i].position = v
            }
        }
        Op::Keep(id, keep) => {
            let i = find(&rows, &id)?;
            if rows[i].keep == keep {
                return Ok(Reply::Done);
            }
            rows[i].keep = keep
        }
        Op::Remove(id) => {
            let i = find(&rows, &id)?;
            if rows[i].pinned {
                return Err("请先关闭桌面贴图。");
            }
            retire.push(rows.remove(i).id)
        }
        Op::Index(id, value) => {
            let Ok(i) = find(&rows, &id) else {
                return Ok(Reply::Done);
            };
            let phrase = key(&value);
            if rows[i].search_text == phrase {
                return Ok(Reply::Done);
            }
            if phrase.len() > 262144
                || rows.iter().map(|v| v.search_text.len()).sum::<usize>()
                    - rows[i].search_text.len()
                    + phrase.len()
                    > 4 << 20
            {
                return Ok(Reply::Done);
            }
            rows[i].search_text = phrase;
            reply = Reply::Indexed;
        }
        Op::Restore => {}
        Op::Pixels(..) | Op::Editor(_) | Op::Export(_) => unreachable!(),
    }
    if prune {
        let cutoff = date(planner::now() - 30 * 86400000, false);
        let mut bytes = rows.iter().map(|r| r.bytes).sum::<u64>();
        rows.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        rows.retain(|v| {
            if v.pinned || v.keep || v.created_at >= cutoff && bytes <= 500 << 20 {
                return true;
            }
            bytes -= v.bytes;
            retire.push(v.id.clone());
            false
        });
    }
    if !restore || !retire.is_empty() {
        if let Err(e) = save(&rows) {
            if let Some(blob) = added {
                let _ = fs::remove_file(blob);
            }
            return Err(e);
        }
        for id in retire {
            let blob = root.join(format!("{id}.bin"));
            if documents::regular(&blob) {
                let _ = fs::remove_file(blob);
            }
        }
    }
    if restore {
        Ok(Reply::Pins(
            rows.into_iter()
                .filter(|r| r.pinned)
                .map(|r| r.hash)
                .collect(),
        ))
    } else {
        Ok(reply)
    }
}
#[test]
fn screenshot_save_preserves_bgra_and_refuses_a_stale_destination() {
    let root = std::env::temp_dir().join(format!("mori-capture-export-{}", draft::id().unwrap()));
    let index = root.join("screenshots/index.bin");
    fs::create_dir_all(index.parent().unwrap()).unwrap();
    fs::write(&index, b"unavailable index").unwrap();
    let path = root.join("selected.png");
    let guard = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(1));
    let sample = vec![11, 22, 233, 255, 155, 66, 30, 255];
    let write = |name: PathBuf| {
        run(
            &root,
            Op::Export(Box::new(Export {
                id: 98,
                epoch: 1,
                guard: guard.clone(),
                path: name.into(),
                image: ExportImage::Capture(Pixels(2, 1, sample.clone())),
            })),
        )
        .unwrap()
    };
    let Reply::Export(98, Ok(Some(saved))) = write(path.clone()) else {
        panic!("capture save was coupled to history")
    };
    assert_eq!(fs::read(&path).unwrap(), *saved);
    assert_eq!(decode_bounded(&saved, 32, 32).unwrap().2, sample);
    for image in [
        ExportImage::Pin(saved.clone()),
        ExportImage::Oriented(Pixels(2, 1, sample.clone())),
    ] {
        let destination = root.join("pin.png");
        let op = Op::Export(Box::new(Export {
            id: 99,
            epoch: 1,
            guard: guard.clone(),
            path: documents::SaveTarget::from_dialog(
                destination.clone(),
                disk::scan::FileRef::from_path(destination.clone(), false),
            ),
            image,
        }));
        assert!(matches!(run(&root, op), Ok(Reply::Export(99, Ok(None)))));
        assert_eq!(
            decode_bounded(&fs::read(&destination).unwrap(), 32, 32)
                .unwrap()
                .2,
            sample
        );
    }
    assert!(matches!(
        write(root.join("other.txt")),
        Reply::Export(98, Err(_))
    ));
    guard.store(2, std::sync::atomic::Ordering::Release);
    assert!(matches!(
        write(root.join("late.png")),
        Reply::Export(98, Err(_))
    ));
    assert!(!root.join("late.png").exists());
    assert_eq!(fs::read(&index).unwrap(), b"unavailable index");
    fs::remove_dir_all(root).unwrap();
}
#[cfg(test)]
#[test]
fn encrypted_history_respects_pin_and_index_limits() {
    let base = std::env::temp_dir().join(format!("mori-shots-{}", draft::id().unwrap()));
    let root = base.join("screenshots");
    let add = |v| Op::Pixels(96, 80, vec![v; 96 * 80 * 4]);
    run(&base, add(35)).unwrap();
    run(&base, add(35)).unwrap();
    let Reply::Rows(rows, 1, _, _) = run(&base, Op::List("96x80".into(), false, 0)).unwrap() else {
        panic!()
    };
    let id = rows[0].entry.hash.clone();
    let guard = clip::Write::begin();
    let Reply::Open(copied) = run(&base, Op::Read(id.clone(), Use::Copy(guard))).unwrap() else {
        panic!()
    };
    assert!(matches!(copied.action,Use::Copy(t) if t==guard));
    assert_eq!(copied.decoded.unwrap().2.len(), 96 * 80 * 4);
    let shots = recent(&base).unwrap();
    assert_eq!(shots.len(), 1);
    assert!(shots[0].load(&base).unwrap().starts_with(b"\x89PNG"));
    let mut pos = Pose::at(-120, 80);
    pos.scale = 0.8;
    pos.rotation = 1;
    pos.opacity = 213;
    let dest = base.join(export_name(shot_time(&rows[0].entry.created_at).unwrap()));
    assert_eq!(
        dest.file_name().unwrap(),
        std::ffi::OsStr::new(&shots[0].name)
    );
    assert!(matches!(
        run(&base, Op::Save(id.clone(), dest.clone().into())),
        Ok(Reply::Done)
    ));
    assert_eq!(fs::read(&dest).unwrap(), copied.png);
    fs::remove_file(dest).unwrap();
    assert!(matches!(
        run(&base, Op::Position(id.clone(), Some(pos))),
        Ok(Reply::Changed)
    ));
    pos.y += 57;
    assert!(matches!(
        run(&base, Op::Position(id.clone(), Some(pos))),
        Ok(Reply::Done)
    ));
    assert!(matches!(
        run(&base, Op::Index(id.clone(), "Alpha Project".into())),
        Ok(Reply::Indexed)
    ));
    assert!(run(&base, Op::Remove(id.clone())).is_err());
    let Reply::Pins(pins) = run(&base, Op::Restore).unwrap() else {
        panic!()
    };
    assert_eq!(pins, vec![id.clone()]);
    let Reply::Rows(rows, 1, _, _) =
        run(&base, Op::List("ALPHA project".into(), false, 0)).unwrap()
    else {
        panic!()
    };
    assert!(rows[0].entry.search_text.is_empty());
    for q in [rows[0].label[5..10].replace('-', "/"), "96 × 80".into()] {
        assert!(matches!(
            run(&base, Op::List(q, false, 0)),
            Ok(Reply::Rows(_, 1, _, _))
        ));
    }
    assert!(matches!(
        run(&base, Op::Index(id.clone(), "alpha project".into())),
        Ok(Reply::Done)
    ));
    assert_eq!(rows[0].entry.position, pos);
    let index = root.join("index.bin");
    let bytes = fs::read(&index).unwrap();
    assert!(!String::from_utf8_lossy(&bytes)
        .to_lowercase()
        .contains("alphaproject"));
    let mut plain: serde_json::Value =
        serde_json::from_slice(&read(&index, 1 << 20).unwrap()).unwrap();
    assert_eq!(plain[0]["X"], -120);
    assert_eq!(plain[0]["Pinned"], true);
    plain[0]["CreatedAt"] = "2001-01-01T00:00:00Z".into();
    plain[0].as_object_mut().unwrap().remove("SearchText");
    write(&index, &mut serde_json::to_vec(&plain).unwrap()).unwrap();
    run(&base, Op::Keep(id.clone(), true)).unwrap();
    run(&base, Op::Position(id.clone(), None)).unwrap();
    run(&base, Op::Restore).unwrap();
    let Reply::Rows(_, 1, _, _) = run(&base, Op::List(String::new(), true, 0)).unwrap() else {
        panic!()
    };
    run(&base, Op::Keep(id, false)).unwrap();
    run(&base, Op::Restore).unwrap();
    assert!(matches!(
        run(&base, Op::List(String::new(), false, 0)),
        Ok(Reply::Rows(_, 0, _, _))
    ));
    assert!(shots[0].load(&base).is_err());
    fs::write(&index, b"not an index").unwrap();
    assert!(run(&base, add(6)).is_err());
    assert_eq!(fs::read(&index).unwrap(), b"not an index");
    fs::remove_file(index).unwrap();
    fs::remove_dir(root).unwrap();
    fs::remove_dir(base).unwrap()
}
