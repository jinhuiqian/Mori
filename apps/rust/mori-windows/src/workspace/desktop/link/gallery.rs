//! Media grants originate on Android. Append metadata within the granted
//! revision. Only visible cells and their immediate neighbours retain pixels.
use super::super::clip::Write as CopyTicket;
use super::*;
use crate::todo::picture::Pixels;
use std::collections::{HashMap, VecDeque};
const PAGE: usize = 40;
const LIMIT: usize = 100_000;
mod browse;
mod stream;
pub(in super::super) use browse::Artwork;
pub(in super::super) use stream::Stream;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Show,
    RetryBatch,
    Original,
    OpenOriginal,
    Albums,
    Album(u64, usize),
    Multi,
    All,
    ClearSelection,
    Step(i8),
    Section(u8),
    Item(u64, usize),
    More,
    Copy(u64, Option<usize>),
    SaveOne(u64, usize),
    Mark(u64, usize, bool),
    Back,
    Save,
    Setup,
    Refresh,
}
#[derive(Clone, Copy, PartialEq)]
enum Job {
    Batch,
    RetryBatch,
    Albums,
    List(usize),
    Thumb(usize),
    Preview(usize),
    Save,
}
struct Entry {
    token: Arc<str>,
    name: String,
    dir: bool,
    media: bool,
    size: Option<u64>,
    photo: Option<Arc<Pixels>>,
    failed: bool,
}
// The parent view keeps just the folder's session token and position,
// never a retained copy of the phone's listing or thumbnails.
#[derive(Default)]
struct FolderStep {
    token: Arc<str>,
    name: String,
    scroll: f32,
    through: usize,
}
#[derive(Default)]
pub struct Gallery {
    active: bool,
    original: Option<Original>,
    stream: Option<stream::Lease>,
    export: Option<Export>,
    batch: Option<Batch>,
    enabled: bool,
    epoch: u64,
    section: u8,
    folders: Vec<FolderStep>,
    folder_return: Option<FolderStep>,
    grid_scroll: f32,
    album: Option<String>,
    album_name: String,
    albums: Option<Vec<(String, String, usize)>>,
    album_return: Option<f32>,
    resume_scroll: Option<f32>,
    multi: bool,
    marked: std::collections::BTreeSet<usize>,
    selectable: usize,
    grid_layout: Option<(usize, f32)>,
    needs_grant: bool,
    grant_requested: Option<Instant>,
    media_hint: Option<i64>,
    rechecked_hint: Option<i64>,
    resume_marks: Vec<Arc<str>>,
    anchor: Option<usize>,
    ids: std::collections::HashSet<Arc<str>>,
    order: [Vec<usize>; 2],
    visible: std::ops::Range<usize>,
    page_error: bool,
    pending_focus: Option<usize>,
    offset: usize,
    more: bool,
    rows: Vec<Entry>,
    selected: Option<usize>,
    resume_visual: Option<(i8, bool)>,
    preview: Option<Pixels>,
    status: Option<&'static str>,
    queue: VecDeque<Value>,
    jobs: HashMap<String, (Instant, Job)>,
    revision: Option<i64>,
}
fn decode(data: &str, small: bool) -> Option<Pixels> {
    if data.len() > 108000 {
        return None;
    }
    let bytes = STANDARD.decode(data).ok()?;
    if !bytes.starts_with(&[255, 216, 255]) {
        return None;
    }
    if small {
        decode_fit(&bytes, 640, 640 * 640, 400)
    } else {
        decode_file(&bytes, 1280)
    }
}
pub(crate) fn decode_file(bytes: &[u8], edge: u32) -> Option<Pixels> {
    decode_fit(bytes, edge, 12_000_000, edge)
}
pub(crate) fn decode_fit(bytes: &[u8], edge: u32, area: u32, thumb: u32) -> Option<Pixels> {
    decode_preview(bytes, edge, area, thumb, area)
}
/// Camera JPEGs often store landscape pixels with a display orientation.
/// Query only the direction tag; ordinary screenshots need no metadata pass.
pub(crate) fn orientation(
    frame: &windows::Win32::Graphics::Imaging::IWICBitmapFrameDecode,
    bytes: &[u8],
) -> u16 {
    use windows::core::{w, PROPVARIANT};
    let field = if bytes.starts_with(&[0xff, 0xd8]) {
        w!("/app1/ifd/{ushort=274}")
    } else if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        w!("/ifd/{ushort=274}")
    } else {
        return 1;
    };
    let result = || unsafe {
        let reader = frame.GetMetadataQueryReader().ok()?;
        let mut raw = PROPVARIANT::default();
        reader.GetMetadataByName(field, &mut raw).ok()?;
        u16::try_from(&raw).ok()
    };
    result().filter(|v| (1..=8).contains(v)).unwrap_or(1)
}
pub(crate) fn decode_preview(
    bytes: &[u8],
    edge: u32,
    area: u32,
    thumb: u32,
    pixel_budget: u32,
) -> Option<Pixels> {
    use windows::Win32::{
        Graphics::Imaging::*,
        System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
    };
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = factory.CreateStream().ok()?;
        stream.InitializeFromMemory(bytes).ok()?;
        let decoder = factory
            .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .ok()?;
        let frame = decoder.GetFrame(0).ok()?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 || w.max(h) > edge || w.checked_mul(h)? > area {
            return None;
        }
        use windows::core::Interface;
        // Select the output size before WIC allocates the BGRA surface. Keep
        // as much document detail as the panel's pixel budget allows.
        let thumb = if w * h > pixel_budget {
            thumb.min(
                ((w.max(h) as f64) * (pixel_budget as f64 / (w * h) as f64).sqrt())
                    .floor()
                    .max(1.) as u32,
            )
        } else {
            thumb
        };
        let transform = match orientation(&frame, bytes) {
            2 => Some(WICBitmapTransformFlipHorizontal),
            3 => Some(WICBitmapTransformRotate180),
            4 => Some(WICBitmapTransformFlipVertical),
            // WIC mirrors on the source axis before rotating. EXIF 5 is
            // a main-diagonal transpose, 7 the opposite diagonal.
            5 => Some(WICBitmapTransformOptions(
                WICBitmapTransformRotate90.0 | WICBitmapTransformFlipVertical.0,
            )),
            6 => Some(WICBitmapTransformRotate90),
            7 => Some(WICBitmapTransformOptions(
                WICBitmapTransformRotate90.0 | WICBitmapTransformFlipHorizontal.0,
            )),
            8 => Some(WICBitmapTransformRotate270),
            _ => None,
        };
        if thumb == 0 || pixel_budget == 0 {
            return None;
        }
        let mut input: IWICBitmapSource = if w.max(h) > thumb {
            let long = w.max(h);
            w = (w * thumb / long).max(1);
            h = (h * thumb / long).max(1);
            let scale = factory.CreateBitmapScaler().ok()?;
            scale
                .Initialize(&frame, w, h, WICBitmapInterpolationModeFant)
                .ok()?;
            scale.cast().ok()?
        } else {
            frame.cast().ok()?
        };
        // Scale before rotating so a thumbnail never materializes the
        // full-resolution rotated page. Views and exports use the same axes.
        if let Some(flag) = transform {
            let rotator = factory.CreateBitmapFlipRotator().ok()?;
            rotator.Initialize(&input, flag).ok()?;
            rotator.GetSize(&mut w, &mut h).ok()?;
            input = rotator.cast().ok()?;
        }
        if w == 0 || h == 0 || w.max(h) > thumb || w.checked_mul(h)? > pixel_budget {
            return None;
        }
        let convert = factory.CreateFormatConverter().ok()?;
        convert
            .Initialize(
                &input,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.,
                WICBitmapPaletteTypeCustom,
            )
            .ok()?;
        let mut pixels = vec![0; (w * h * 4) as usize];
        convert
            .CopyPixels(std::ptr::null(), 4 * w, &mut pixels)
            .ok()?;
        Some(Pixels(w, h, pixels))
    }
}
#[cfg(test)]
pub(crate) const SAMPLE:&str="/9j/4AAQSkZJRgABAQEAYABgAAD/2wBDAAMCAgMCAgMDAwMEAwMEBQgFBQQEBQoHBwYIDAoMDAsKCwsNDhIQDQ4RDgsLEBYQERMUFRUVDA8XGBYUGBIUFRT/2wBDAQMEBAUEBQkFBQkUDQsNFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBT/wAARCAACAAIDASIAAhEBAxEB/8QAHwAAAQUBAQEBAQEAAAAAAAAAAAECAwQFBgcICQoL/8QAtRAAAgEDAwIEAwUFBAQAAAF9AQIDAAQRBRIhMUEGE1FhByJxFDKBkaEII0KxwRVS0fAkM2JyggkKFhcYGRolJicoKSo0NTY3ODk6Q0RFRkdISUpTVFVWV1hZWmNkZWZnaGlqc3R1dnd4eXqDhIWGh4iJipKTlJWWl5iZmqKjpKWmp6ipqrKztLW2t7i5usLDxMXGx8jJytLT1NXW19jZ2uHi4+Tl5ufo6erx8vP09fb3+Pn6/8QAHwEAAwEBAQEBAQEBAQAAAAAAAAECAwQFBgcICQoL/8QAtREAAgECBAQDBAcFBAQAAQJ3AAECAxEEBSExBhJBUQdhcRMiMoEIFEKRobHBCSMzUvAVYnLRChYkNOEl8RcYGRomJygpKjU2Nzg5OkNERUZHSElKU1RVVldYWVpjZGVmZ2hpanN0dXZ3eHl6goOEhYaHiImKkpOUlZaXmJmaoqOkpaanqKmqsrO0tba3uLm6wsPExcbHyMnK0tPU1dbX2Nna4uPk5ebn6Onq8vP09fb3+Pn6/9oADAMBAAIRAxEAPwD8qqKKKAP/2Q==";
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn album_batch_uses_only_current_grants() {
        let mut g = Gallery::default();
        g.connect(true);
        g.select(Pick::Show);
        let list = g.outgoing().0.pop_back().unwrap();
        g.reply(&json!({"kind":"library_result","id":list["id"],"ok":true,"entries":[{"id":"A","name":"a","mime":"image/jpeg"},{"id":"B","name":"b","mime":"image/jpeg"}]}));
        g.select(Pick::Multi);
        g.select(Pick::All);
        g.select(Pick::Save);
        let send = g.outgoing().0.pop_back().unwrap();
        assert_eq!(send["items"], json!(["A", "B"]));
        g.reply(&json!({"kind":"library_result","id":send["id"],"ok":true}));
        let batch = g.outgoing().0.pop_back().unwrap();
        assert_eq!(batch["op"], "batch");
        g.reply(&json!({"kind":"library_result","ok":true,"id":batch["id"],"batch":{"total":2,"completed":1,"failed":1,"missing":0,"cancelled":0,"done":true,"preparing":false,"paused":false}}));
        assert!(g.batch.as_ref().unwrap().retry);
        g.select(Pick::RetryBatch);
        assert_eq!(g.outgoing().0.pop_back().unwrap()["op"], "batch_retry");
        let old = g.epoch;
        g.select(Pick::Section(1));
        g.select(Pick::Item(old, 0));
        assert!(g.selected.is_none() && g.marked.is_empty());
    }
    #[test]
    fn navigating_an_album_cancels_only_obsolete_readers_and_keeps_the_save() {
        let mut g = Gallery::default();
        g.connect(true);
        g.select(Pick::Show);
        let list = g.outgoing().0.pop_back().unwrap();
        assert!(g.reply(&json!({"id":list["id"],"ok":true,"entries":[
            {"id":"one","name":"one.jpg","mime":"image/jpeg"},
            {"id":"two","name":"two.jpg","mime":"image/jpeg"}]})));
        let epoch = g.epoch;
        g.select(Pick::Mark(epoch, 1, false));
        g.select(Pick::Show);
        g.select(Pick::Section(0));
        assert_eq!(g.marked.len(), 1);
        assert_eq!(g.epoch, epoch);
        g.select(Pick::Save);
        let save = g.outgoing().0.pop_back().unwrap();
        assert!(g.saving());
        g.request(Job::Thumb(0), json!({"op":"thumbnail"}));
        let sent = g.outgoing().0.pop_back().unwrap();
        g.jobs.get_mut(sent["id"].as_str().unwrap()).unwrap().0 -=
            std::time::Duration::from_secs(16);
        let cancel = g.outgoing().0.pop_back().unwrap();
        assert_eq!(cancel["kind"], "library_cancel");
        assert!(g.saving() && g.rows[0].failed);
        g.select(Pick::Mark(epoch, 0, false));
        g.reply(&json!({"id":save["id"],"ok":true}));
        assert_eq!(g.marked.iter().copied().collect::<Vec<_>>(), vec![0]);
        assert!(g.multi);
        g.select(Pick::Multi);
        g.outgoing();
        g.select(Pick::Item(epoch, 0));
        let first = g.outgoing().0.pop_back().unwrap();
        g.select(Pick::Step(1));
        let q = g.outgoing().0;
        assert_eq!(q[0]["kind"], "library_cancel");
        assert_eq!(q[0]["id"], first["id"]);
        assert_eq!(q[1]["op"], "preview");
        assert!(!g.reply(&json!({"id":first["id"],"ok":false,"reason":"unavailable"})));
        assert_eq!(g.selected, Some(1));
        g.select(Pick::Back);
        g.outgoing();
        g.select(Pick::Albums);
        assert_eq!(g.back_action(), Some(Pick::Albums));
        g.select(Pick::Albums);
        assert!(g.outgoing().0.is_empty());
        g.albums = Some(vec![]);
        g.album_return = Some(245.);
        g.select(Pick::Albums);
        assert_eq!(g.resume_scroll, Some(245.));
        g.select(Pick::Section(2));
        assert!(g.saving());
        assert!(g.back_action().is_none());
        g.folders.push(FolderStep {
            token: "subfolder".into(),
            ..Default::default()
        });
        assert_eq!(g.back_action(), Some(Pick::Back));
    }
    #[test]
    fn gallery_navigation_keeps_only_the_active_save_and_rechecks_permission() {
        let mut g = Gallery::default();
        g.connect(true);
        g.select(Pick::Show);
        let list = g.outgoing().0.pop_back().unwrap();
        let entry = json!({"name":"one.jpg","id":"p","size":100,"mime":"image/jpeg"});
        assert!(g.reply(&json!({"id":list["id"],"ok":true,"entries":[entry,{"name":"dir","id":"folder","directory":true}]})));
        g.select(Pick::All);
        assert_eq!(g.marked.len(), 1);
        g.select(Pick::Save);
        g.select(Pick::Section(1));
        let q = g.outgoing().0;
        let send = q.iter().find(|v| v["op"] == "save").unwrap();
        let videos = q.iter().find(|v| v["op"] == "list").unwrap();
        assert!(g.saving());
        assert!(g.reply(&json!({"id":videos["id"],"ok":true,"entries":[{"name":"two.mp4","id":"v","mime":"video/mp4"}]})));
        g.select(Pick::All);
        assert!(g.reply(&json!({"id":send["id"],"ok":true})));
        assert!(g.multi() && g.marked.contains(&0));
        let poll = g.outgoing().0.pop_back().unwrap();
        assert_eq!(poll["op"], "batch");
        g.select(Pick::ClearSelection);
        assert!(g.marked.is_empty() && g.multi());
        g.select(Pick::Refresh);
        let q = g.outgoing().0;
        assert!(!q
            .iter()
            .any(|v| v["kind"] == "library_cancel" && v["id"] == poll["id"]));
        let list = q.iter().find(|v| v["op"] == "list").unwrap();
        assert!(g.reply(&json!({"id":list["id"],"ok":false,"reason":"permission"})));
        assert!(g.needs_grant);
        g.select(Pick::Setup);
        g.select(Pick::Setup);
        assert_eq!(
            g.outgoing()
                .0
                .iter()
                .filter(|v| v["kind"] == "library_setup")
                .count(),
            1
        );
        assert!(!g.needs_grant);
    }

    #[test]
    fn gallery_watch_baseline_does_not_cancel_the_first_page() {
        let mut g = Gallery::default();
        g.connect(true);
        g.select(Pick::Show);
        let list = g.outgoing().0.pop_back().unwrap();
        let notice = |n| json!({"kind":"library_changed","revision":n});
        let photo = json!({"name":"target.jpg","id":"id-a","mime":"image/jpeg"});
        let other = json!({"name":"target.jpg","id":"id-b","mime":"image/jpeg"});
        assert!(!g.reply(&notice(4)));
        assert!(g.reply(&json!({"id":list["id"],"ok":true,"revision":4,"entries":[photo]})));
        let epoch = g.epoch;
        g.select(Pick::Mark(epoch, 0, false));
        assert!(!g.reply(&notice(4)));
        assert!(!g.reply(&notice(3)));
        assert!(g.outgoing().0.is_empty() && g.marked.contains(&0));
        assert!(g.reply(&notice(5)));
        let next = g.outgoing().0.pop_back().unwrap();
        assert!(g.rows.is_empty());
        assert_ne!(g.epoch, epoch);
        assert!(g.reply(&json!({"id":next["id"],"ok":true,"revision":5,"entries":[other,photo]})));
        assert_eq!(g.marked.iter().copied().collect::<Vec<_>>(), vec![1]);
        assert!(g.reply(&json!({"kind":"library_invalidated"})));
        assert!(g.marked.is_empty() && g.rows.is_empty() && g.resume_marks.is_empty());
        assert!(g.outgoing().0.is_empty());
    }

    #[test]
    fn gallery_permission_request_reloads_once_and_an_old_reply_is_not_displayed() {
        let mut g = Gallery::default();
        g.connect(true);
        g.select(Pick::Show);
        let first = g.outgoing().0.pop_back().unwrap();
        g.reply(&json!({"id":first["id"],"ok":false,"reason":"disabled"}));
        g.select(Pick::Setup);
        g.outgoing();
        assert!(g.reply(&json!({"kind":"library_invalidated"})));
        let next = g.outgoing().0.pop_back().unwrap();
        assert_eq!(next["op"], "list");
        assert!(!g.reply(&json!({"kind":"library_changed","revision":15})));
        assert!(g.reply(
            &json!({"id":next["id"],"ok":true,"revision":14,"entries":[{"id":"old","name":"one"}]})
        ));
        assert!(g.rows.is_empty());
        let retry = g.outgoing().0.pop_back().unwrap();
        assert_eq!(retry["op"], "list");
        assert!(g.reply(
            &json!({"id":retry["id"],"ok":true,"revision":15,"entries":[{"id":"new","name":"two"}]})
        ));
        assert_eq!(g.rows[0].token.as_ref(), "new");
        assert!(g.grant_requested.is_none() && !g.needs_grant);
        g.select(Pick::Section(2));
        let folder = g.outgoing().0.pop_back().unwrap();
        g.reply(&json!({"id":folder["id"],"ok":true,"revision":15,"entries":[{"id":"d","directory":true,"name":"资料"}]}));
        assert!(!g.reply(&json!({"kind":"library_changed","revision":16})));
        assert_eq!(g.rows.len(), 1);
    }

    #[test]
    fn continuous_pages_preserve_selection_and_expire_on_change() {
        let mut g = Gallery::default();
        g.connect(true);
        g.select(Pick::Show);
        let page = |n: usize| {
            (n..n+40).map(|i|json!({"name":format!("手机照片 {i}.jpg"),"id":format!("item-{i}"),"mime":"image/jpeg","size":123})).collect::<Vec<_>>()
        };
        let first = g.outgoing().0.pop_back().unwrap();
        assert!(g.reply(&json!({"ok":true,"id":first["id"],"revision":7,"entries":page(0),"more":true,"next":40})));
        let epoch = g.epoch;
        g.select(Pick::Mark(epoch, 39, false));
        g.select(Pick::More);
        g.select(Pick::More);
        let queue = g.outgoing().0;
        assert_eq!(queue.len(), 1);
        let more = queue.back().unwrap();
        assert_eq!(more["offset"], 40);
        assert!(g.reply(&json!({"ok":true,"id":more["id"],"revision":7,"entries":page(39),"more":true,"next":80})));
        assert_eq!((g.rows.len(), g.offset, g.epoch), (79, 80, epoch));
        g.select(Pick::Mark(epoch, 47, true));
        assert_eq!(g.marked.len(), 9);
        g.select(Pick::Mark(epoch, 70, false));
        g.select(Pick::All);
        assert!(g.marked.contains(&70));
        assert_eq!(g.marked.len(), 50);
        g.select(Pick::All);
        assert_eq!(g.marked.len(), 50);
        g.select(Pick::Mark(epoch, 65, false));
        assert_eq!(g.marked.len(), 50);
        assert!(g.begin_export(epoch, None, Some(1)));
        let stream = g.outgoing().0.pop_back().unwrap();
        assert_eq!(stream["item"], "item-0");
        g.select(Pick::Item(epoch, 0));
        assert!(
            g.export.is_some(),
            "adjusting a new selection must not cancel an explicit copy"
        );
        g.cancel_export(false);
        g.select(Pick::ClearSelection);
        g.select(Pick::Mark(epoch, 70, false));
        g.select(Pick::Mark(epoch, 2, true));
        assert_eq!(
            g.marked.iter().copied().collect::<Vec<_>>(),
            (21..=70).collect::<Vec<_>>()
        );
        g.select(Pick::Multi);
        g.select(Pick::Item(epoch, 78));
        g.outgoing();
        g.select(Pick::Step(1));
        let m = g.outgoing().0.pop_back().unwrap();
        assert_eq!(m["offset"], 80);
        assert!(g.reply(
            &json!({"ok":true,"id":m["id"],"revision":7,"entries":page(80),"more":true,"next":120})
        ));
        assert_eq!(g.selected, Some(79));
        assert_eq!(g.rows[79].token.as_ref(), "item-80");
        g.select(Pick::Step(-1));
        assert_eq!(g.selected, Some(78));
        g.select(Pick::Back);
        g.select(Pick::More);
        let m = g.outgoing().0.pop_back().unwrap();
        assert!(g.reply(&json!({"ok":true,"id":m["id"],"revision":8,"entries":page(120),"more":false,"next":160})));
        assert!(g.rows.is_empty() && g.marked.is_empty() && g.order[0].is_empty());
        assert!(!g.begin_export(epoch, Some(0), Some(1)));
    }
    #[test]
    fn returning_to_a_folder_restores_the_right_page_without_reusing_old_rows() {
        let mut g = Gallery::default();
        g.connect(true);
        g.select(Pick::Show);
        g.select(Pick::Section(2));
        let page = |n: usize| {
            (n..n+40).map(|i|json!({"id":format!("d-{i}"),"name":format!("文件夹 {i}"),"directory":true})).collect::<Vec<_>>()
        };
        let respond = |g: &mut Gallery, offset, items: Vec<Value>, more| {
            let action = g.outgoing().0.pop_back().unwrap();
            assert_eq!(action["offset"], json!(offset));
            assert!(g.reply(
                &json!({"ok":true,"id":action["id"],"entries":items,"revision":17,"more":more})
            ));
        };
        respond(&mut g, 0, page(0), true);
        g.select(Pick::More);
        respond(&mut g, 40, page(40), false);
        g.grid_scroll = 1700.;
        g.select(Pick::Item(g.epoch, 48));
        assert_eq!(g.folders.last().unwrap().name, "文件夹 48");
        respond(&mut g, 0, vec![], false);
        g.select(Pick::Back);
        assert!(g.rows.is_empty());
        respond(&mut g, 0, page(0), true);
        respond(&mut g, 40, page(40), false);
        assert_eq!(g.pending_focus, Some(48));
        assert_eq!(g.resume_scroll, Some(1700.));
        assert_eq!(browse::thumbnail_edge(162., 1.), 320);
        assert_eq!(browse::thumbnail_edge(162., 1.5), 400);
        assert_eq!(browse::thumbnail_edge(190., 2.), 640);
    }

    #[test]
    fn copying_a_preview_waits_for_its_original_and_reports_an_actual_timeout() {
        let mut g = Gallery::default();
        g.connect(true);
        g.select(Pick::Show);
        let list = g.outgoing().0.pop_back().unwrap();
        g.reply(&json!({"id":list["id"],"ok":true,"entries":[{"id":"one","name":"photo.jpg","size":73,"mime":"image/jpeg"}]}));
        g.select(Pick::Item(g.epoch, 0));
        g.outgoing();
        g.jobs.clear();
        g.preview = Some(Pixels(1, 1, vec![255; 4]));
        assert!(g.visual().unwrap().pixels.is_some());
        g.select(Pick::Original);
        assert_eq!(
            g.outgoing().0.pop_back().unwrap()["kind"],
            "library_media_open"
        );
        assert!(g.visual().unwrap().failure.is_none());
        g.original.as_mut().unwrap().since -= std::time::Duration::from_secs(20);
        g.outgoing();
        assert!(g.visual().unwrap().failure.is_some());
    }
    #[test]
    fn preview_is_session_scoped_and_requires_an_active_grant() {
        let _com = Apartment::new();
        let jpeg = SAMPLE;
        let pixels = decode(jpeg, true).unwrap();
        assert_eq!((pixels.0, pixels.1, pixels.2.len()), (2, 2, 16));
        assert!(decode("invalid", false).is_none());
        let mut gallery = Gallery::default();
        gallery.connect(true);
        assert!(gallery.outgoing().0.is_empty());
        gallery.select(Pick::Show);
        let queue = gallery.outgoing().0;
        let query = queue.back().unwrap();
        assert_eq!(query["op"], "list");
        assert!(gallery.reply(&json!({"kind":"library_result","id":query["id"],"ok":true,"revision":1,"entries":[{"name":"photo.jpg","id":"sample","mime":"image/jpeg","directory":false}]})));
        let epoch = gallery.epoch;
        gallery.select(Pick::Item(epoch, 0));
        let preview = gallery.outgoing().0.pop_back().unwrap();
        assert_eq!(preview["op"], "preview");
        gallery.reply(&json!({"kind":"library_invalidated"}));
        assert!(gallery.rows.is_empty());
        assert!(gallery.preview.is_none());
        assert!(!gallery
            .reply(&json!({"kind":"library_result","ok":true,"image":jpeg,"id":preview["id"]})));
        gallery.select(Pick::Item(epoch, 0));
        gallery.close();
        assert!(gallery.jobs.is_empty());
        assert!(gallery.folders.is_empty())
    }
}
pub(crate) struct Apartment(bool);
impl Apartment {
    pub fn new() -> Self {
        use windows_sys::Win32::System::Com::*;
        Self(unsafe { CoInitializeEx(std::ptr::null(), COINIT_MULTITHREADED as u32) } >= 0)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            unsafe { windows_sys::Win32::System::Com::CoUninitialize() }
        }
    }
}
struct Batch {
    id: String,
    next: Option<Instant>,
    progress: String,
    retry: bool,
    submitted: bool,
    selection: Vec<usize>,
}
pub(in super::super) use super::super::files::handoff::TempFile;
pub(in super::super) struct Visual {
    pub epoch: u64,
    pub i: usize,
    pub name: String,
    pub size: u64,
    pub position: usize,
    pub count: usize,
    pub more: bool,
    pub available_previous: bool,
    pub pixels: Option<Pixels>,
    pub thumbnail: Option<Arc<Pixels>>,
    pub saving: bool,
    pub file: Option<Arc<TempFile>>,
    pub stream: Option<Arc<Stream>>,
    pub failure: Option<&'static str>,
    pub progress: Option<String>,
}
struct Export {
    indices: Vec<usize>,
    files: Vec<Arc<TempFile>>,
    copy: Option<CopyTicket>,
}
pub(in super::super) struct Prepared {
    pub files: Vec<Arc<TempFile>>,
    pub copy: Option<CopyTicket>,
    pub epoch: u64,
}
struct Original {
    id: String,
    index: usize,
    size: u64,
    since: Instant,
    file: Option<Arc<TempFile>>,
    busy: bool,
}
pub(super) fn receive(gate: &Arc<Gate>, channel: &mut Channel, request: &Value) -> io::Result<()> {
    let id = request["id"]
        .as_str()
        .filter(|s| s.len() == 32 && s.bytes().all(|c| c.is_ascii_hexdigit()))
        .ok_or_else(bad)?;
    let ranged = {
        let g = gate.gallery.lock().map_err(|_| bad())?;
        g.stream
            .as_ref()
            .and_then(|lease| lease.0.claim(id).map(|(pos, n)| (lease.0.clone(), pos, n)))
    };
    if let Some((source, offset, count)) = ranged {
        return source.receive(gate, channel, id, offset, count);
    }
    let (epoch, size, name, drag) = {
        let mut g = gate.gallery.lock().map_err(|_| bad())?;
        let o = g
            .original
            .as_ref()
            .filter(|o| {
                g.active
                    && o.id == id
                    && !o.busy
                    && o.file.is_none()
                    && (Some(o.index) == g.selected
                        || g.export
                            .as_ref()
                            .is_some_and(|e| e.indices.get(e.files.len()) == Some(&o.index)))
                    && o.since.elapsed().as_secs() < 16
            })
            .ok_or_else(bad)?;
        let item = &g.rows[o.index];
        if !documents::leaf(&item.name) || g.export.is_none() && !documents::viewable(&item.name) {
            return Err(bad());
        }
        let info = (
            g.epoch,
            o.size,
            item.name.clone(),
            g.export.as_ref().is_some_and(|e| e.copy.is_none()),
        );
        g.original.as_mut().unwrap().busy = true;
        info
    };
    let result = (|| {
        let (mut local, mut output) = gate.files.temporary(&name)?;
        send(
            channel,
            &json!({"ok":true,"offset":0,"size":size,"count":size}),
        )?;
        let info = read(channel, 4096)?;
        if info["ok"] != true || info["count"] != size {
            return Err(bad());
        }
        let mut left = size;
        let mut block = vec![0; 65536];
        while left > 0 {
            if !gate.live()
                || !gate.gallery.lock().is_ok_and(|g| {
                    g.epoch == epoch && g.original.as_ref().is_some_and(|o| o.id == id)
                })
            {
                return Err(closed());
            }
            let n = left.min(block.len() as u64) as usize;
            channel.read_exact(&mut block[..n])?;
            output.write_all(&block[..n])?;
            left -= n as u64;
        }
        output.flush()?;
        local.finish(output, size, drag)?;
        Ok(local)
    })();
    let mut g = gate.gallery.lock().map_err(|_| bad())?;
    if !gate.live() || g.epoch != epoch || !g.original.as_ref().is_some_and(|o| o.id == id) {
        return Err(closed());
    }
    let status = match result {
        Ok(file) => {
            if let Some(e) = &mut g.export {
                e.files.push(Arc::new(file));
                g.original = None;
                g.request_export();
            } else {
                g.original.as_mut().unwrap().file = Some(Arc::new(file));
                g.status = Some("可拖出原件");
            }
            Ok(())
        }
        Err(e) => {
            g.original = None;
            g.export = None;
            g.status = Some("读取原件失败，请重试");
            Err(e)
        }
    };
    drop(g);
    gate.changed();
    if status.is_ok() {
        gate.files.prune_expired(planner::now(), || gate.live());
    }
    status
}
impl Gallery {
    #[cfg(test)]
    pub(in super::super) fn sample_gallery(&mut self, bytes: &[u8]) {
        self.connect(true);
        self.select(Pick::Show);
        let first = self.outgoing().0.pop_back().unwrap();
        let entries=(1..=30).map(|i|json!({"id":format!("sample-{i}"),"name":if i==1{"测试照片.jpg".to_owned()}else{format!("照片 {i:02}.jpg")},"mime":"image/jpeg","size":55910})).collect::<Vec<_>>();
        assert!(self.reply(&json!({"id":first["id"],"ok":true,"entries":entries,"more":false,"next":30,"revision":1})));
        let Pixels(w, h, pic) = decode_fit(bytes, 2048, 3_000_000, 320).unwrap();
        for row in self.rows.iter_mut().take(12) {
            row.photo = Some(Arc::new(Pixels(w, h, pic.clone())));
        }
    }
    #[cfg(test)]
    pub(in super::super) fn sample_preview(&mut self, bytes: &[u8]) {
        assert!(self.selected.is_some());
        self.jobs
            .retain(|_, (_, job)| !matches!(job, Job::Preview(_)));
        self.preview = Some(decode_fit(bytes, 2048, 3_000_000, 1280).unwrap());
    }
    #[cfg(test)]
    pub(super) fn test_epoch(&self) -> u64 {
        self.epoch
    }
    pub fn epoch(&self) -> u64 {
        self.epoch
    }
    pub fn multi(&self) -> bool {
        self.multi
    }
    pub fn note(&mut self, info: &'static str) {
        self.status = Some(info);
    }
    pub fn back_action(&self) -> Option<Pick> {
        if self.albums.is_some() || self.jobs.values().any(|v| v.1 == Job::Albums) {
            Some(Pick::Albums)
        } else if self.multi {
            Some(Pick::Multi)
        } else if self.selected.is_some() || !self.folders.is_empty() {
            Some(Pick::Back)
        } else {
            None
        }
    }
    fn saving(&self) -> bool {
        self.batch
            .as_ref()
            .is_some_and(|b| !b.submitted || b.next.is_some())
            || self
                .jobs
                .values()
                .any(|v| matches!(v.1, Job::Save | Job::RetryBatch))
    }
    pub fn cancel_export(&mut self, only_drag: bool) {
        if self
            .export
            .as_ref()
            .is_some_and(|e| !only_drag || e.copy.is_none())
        {
            self.export = None;
            self.original = None;
            self.status = None;
        }
    }
    pub fn begin_export(
        &mut self,
        epoch: u64,
        single: Option<usize>,
        sequence: Option<u32>,
    ) -> bool {
        if !self.active
            || !self.enabled
            || self.epoch != epoch
            || self.original.is_some()
            || self.export.is_some()
            || self.selected.is_some()
        {
            return false;
        }
        let indices: Vec<_> = if let Some(i) = single.filter(|n| !self.marked.contains(n)) {
            vec![i]
        } else {
            self.marked.iter().copied().collect()
        };
        if indices.is_empty() || indices.len() > 50 || sequence == Some(0) {
            return false;
        }
        if indices.iter().any(|&i| {
            self.rows.get(i).is_none_or(|row| {
                row.dir
                    || !documents::leaf(&row.name)
                    || row.size.is_none_or(|n| n == 0 || n > 1 << 30)
            })
        }) {
            self.status = Some("无法直接读取所选原件，请保存到电脑。");
            return false;
        }
        self.export = Some(Export {
            indices,
            copy: sequence.map(CopyTicket::at),
            files: vec![],
        });
        self.request_export();
        self.export.is_some()
    }
    fn request_export(&mut self) {
        let Some(e) = &self.export else {
            return;
        };
        let Some(&index) = e.indices.get(e.files.len()) else {
            return;
        };
        let Some(id) = draft::id() else {
            self.export = None;
            self.status = Some("读取原件失败，请重试。");
            return;
        };
        let entry = &self.rows[index];
        self.queue
            .push_back(json!({"kind":"library_media_open","id":id,"item":entry.token}));
        self.original = Some(Original {
            id,
            index,
            size: entry.size.unwrap(),
            since: Instant::now(),
            file: None,
            busy: false,
        });
    }
    pub(in super::super) fn take_export(&mut self) -> Option<Prepared> {
        if !self.active
            || !self.enabled
            || self
                .export
                .as_ref()
                .is_none_or(|v| v.files.len() != v.indices.len())
        {
            return None;
        }
        let export = self.export.take()?;
        Some(Prepared {
            epoch: self.epoch,
            copy: export.copy,
            files: export.files,
        })
    }
    pub fn can_get_original(&self) -> bool {
        self.viewer_key()
            .and_then(|(_, i)| self.rows.get(i))
            .is_some_and(|v| {
                v.size.is_some_and(|n| n > 0 && n <= 1 << 30) && documents::viewable(&v.name)
            })
    }
    pub fn viewer_key(&self) -> Option<(u64, usize)> {
        let i = self.selected?;
        let row = self.rows.get(i)?;
        (self.active
            && self.enabled
            && row.media
            && !row.dir
            && (documents::photo(&row.name) || documents::video(&row.name)))
        .then_some((self.epoch, i))
    }
    pub(in super::super) fn visual(&mut self) -> Option<Visual> {
        let (epoch, i) = self.viewer_key()?;
        let item = &self.rows[i];
        let video = documents::video(&item.name);
        let indices = &self.order[usize::from(video)];
        let position = indices.binary_search(&i).ok()?;
        let ready = self
            .original
            .as_ref()
            .filter(|v| v.index == i)
            .and_then(|o| o.file.clone());
        // A photo can be displayed while its original is still arriving.
        // "Reading original" is progress, never the failure of a copy.
        let pending = self
            .original
            .as_ref()
            .is_some_and(|o| o.index == i && o.file.is_none())
            || self.jobs.values().any(|v| v.1 == Job::Preview(i));
        let failure = if pending || ready.is_some() || self.preview.is_some() {
            None
        } else {
            self.status
        };
        Some(Visual {
            epoch,
            i,
            name: item.name.clone(),
            size: item.size.unwrap_or_default(),
            position,
            count: indices.len(),
            more: self.more,
            available_previous: false,
            thumbnail: if video || self.preview.is_some() {
                None
            } else {
                item.photo.clone()
            },
            saving: self.saving(),
            pixels: self.preview.take(),
            file: ready,
            stream: self.stream.as_ref().map(|v| v.0.clone()),
            failure,
            progress: if self.resume_visual.is_some() {
                Some("正在读取下一页…".into())
            } else {
                self.batch.as_ref().map(|v| v.progress.clone())
            },
        })
    }
    pub fn original_path(&self) -> Option<PathBuf> {
        if !self.active {
            return None;
        }
        self.original
            .as_ref()
            .filter(|v| Some(v.index) == self.selected)?
            .file
            .as_ref()
            .map(|f| f.path.clone())
    }
    // Remove queued requests locally. Signal Android only for jobs already
    // written to the connection, so fast scrolling cannot fill either queue.
    fn cancel_readers(&mut self, obsolete: impl Fn(Job) -> bool) {
        let queue = &mut self.queue;
        self.jobs.retain(|id, (_, job)| {
            if !obsolete(*job) {
                return true;
            }
            if let Some(index) = queue
                .iter()
                .position(|v| v["kind"] == "library_request" && v["id"] == id.as_str())
            {
                queue.remove(index);
            } else {
                queue.push_back(json!({"kind":"library_cancel","id":id}));
            }
            false
        });
    }
    fn clear(&mut self) {
        self.reset_view(false)
    }
    fn reset_view(&mut self, browsing: bool) {
        self.stream = None;
        self.selectable = 0;
        self.needs_grant = false;
        self.grid_layout = None;
        self.grid_scroll = 0.;
        self.folder_return = None;
        self.resume_marks.clear();
        self.epoch = self.epoch.wrapping_add(1);
        self.original = None;
        self.export = None;
        self.rows.clear();
        self.ids.clear();
        self.order.iter_mut().for_each(Vec::clear);
        self.visible = 0..0;
        self.page_error = false;
        self.pending_focus = None;
        self.anchor = None;
        self.marked.clear();
        self.multi = false;
        self.albums = None;
        self.album_return = None;
        self.resume_scroll = None;
        self.selected = None;
        self.resume_visual = None;
        self.preview = None;
        self.status = None;
        self.more = false;
        // Changing folders must not cancel a save the user already requested.
        // Its row indices, unlike the transfer id, belong to the old view.
        if let Some(batch) = &mut self.batch {
            batch.selection.clear();
            if !browsing && !batch.submitted {
                self.batch = None;
            }
        }
        self.cancel_readers(|job| {
            !browsing || !matches!(job, Job::Save | Job::Batch | Job::RetryBatch)
        });
        self.queue.retain(|v| {
            v["kind"] == "library_cancel"
                || browsing
                    && v["kind"] == "library_request"
                    && v["id"]
                        .as_str()
                        .is_some_and(|id| self.jobs.contains_key(id))
        });
    }
    pub fn close(&mut self) {
        if self.active {
            self.clear();
            self.active = false;
            self.grant_requested = None;
            self.media_hint = None;
            self.rechecked_hint = None;
            self.album = None;
            self.album_name.clear();
            self.folders.clear();
            self.revision = None;
            self.queue
                .push_back(json!({"kind":"library_watch","active":false}));
        }
    }
    pub(super) fn connect(&mut self, enabled: bool) {
        let epoch = self.epoch.wrapping_add(1);
        *self = Self {
            enabled,
            epoch,
            ..Default::default()
        };
    }
    fn request(&mut self, task: Job, mut value: Value) {
        if !self.active || !self.enabled || self.jobs.values().any(|v| v.1 == task) {
            return;
        }
        let Some(id) = draft::id() else { return };
        value["kind"] = json!("library_request");
        value["id"] = json!(id);
        self.jobs.insert(id, (Instant::now(), task));
        self.queue.push_back(value)
    }
    fn list(&mut self) {
        self.reset_view(true);
        if !self.enabled {
            self.status = Some("请先连接已授权的手机");
            return;
        }
        self.queue
            .push_back(json!({"kind":"library_watch","active":true}));
        self.offset = 0;
        self.read_page();
    }
    fn loading_page(&self) -> bool {
        self.jobs.values().any(|v| matches!(v.1, Job::List(..)))
    }
    fn read_page(&mut self) {
        if self.loading_page() || self.offset >= LIMIT {
            return;
        }
        self.page_error = false;
        let mut data = json!({"op":"list","section":(["images","videos","folders"][self.section as usize]),"offset":self.offset,"folder":self.folders.last().map(|s|s.token.as_ref()).unwrap_or("")});
        if self.section != 2 {
            if let Some(album) = &self.album {
                data["album"] = json!(album);
            }
        }
        if let Some(rev) = self.revision {
            data["revision"] = json!(rev)
        }
        self.request(Job::List(self.offset), data)
    }
    pub fn select(&mut self, pick: Pick) {
        if self.albums.is_some()
            && !matches!(pick, Pick::Albums | Pick::Album(..) | Pick::RetryBatch)
        {
            return;
        }
        if !self.active && pick != Pick::Show {
            return;
        }
        match pick {
            Pick::Show if self.active => {}
            Pick::Show => {
                self.active = true;
                self.section = 0;
                self.album = None;
                self.album_name.clear();
                self.folders.clear();
                self.offset = 0;
                self.revision = None;
                self.list()
            }
            Pick::Section(s) if s == self.section => {}
            Pick::Section(s) if s < 3 => {
                self.grant_requested = None;
                self.folders.clear();
                self.section = s;
                self.album = None;
                self.album_name.clear();
                self.offset = 0;
                self.revision = None;
                self.list()
            }
            Pick::Albums if self.section < 2 => {
                if self.albums.take().is_some() {
                    self.resume_scroll = self.album_return.take();
                } else if self.jobs.values().any(|v| v.1 == Job::Albums) {
                    self.cancel_readers(|job| job == Job::Albums);
                } else {
                    self.request(
                        Job::Albums,
                        json!({"op":"albums","section":if self.section==0{"images"}else{"videos"}}),
                    )
                }
            }
            Pick::Album(epoch, i) if self.epoch == epoch && self.albums.is_some() => {
                let selection = if i == usize::MAX {
                    None
                } else {
                    let Some(item) = self.albums.as_ref().and_then(|v| v.get(i)) else {
                        return;
                    };
                    Some((item.0.clone(), item.1.clone()))
                };
                if selection.as_ref().map(|v| &v.0) == self.album.as_ref() {
                    self.albums = None;
                    self.resume_scroll = self.album_return.take();
                    return;
                }
                self.album_name = selection.as_ref().map(|v| v.1.clone()).unwrap_or_default();
                self.album = selection.map(|v| v.0);
                self.offset = 0;
                self.list()
            }
            Pick::Multi if self.selectable > 0 && self.selected.is_none() => {
                self.marked.clear();
                self.anchor = None;
                self.multi = !self.multi;
                self.status = None;
            }
            Pick::ClearSelection if self.multi => {
                self.marked.clear();
                self.anchor = None;
                self.status = None;
            }
            Pick::All if self.selectable > 0 && self.selected.is_none() => {
                self.multi = true;
                // Fill unused slots without losing files already picked on later pages.
                for (i, entry) in self.rows.iter().enumerate() {
                    if self.marked.len() == self.selectable.min(50) {
                        break;
                    }
                    if !entry.dir {
                        self.marked.insert(i);
                    }
                }
                self.anchor = self.anchor.or_else(|| self.marked.first().copied());
                self.status = (self.selectable > 50).then_some("每次最多选择 50 项。");
            }
            Pick::Mark(epoch, i, range) if epoch == self.epoch => self.mark(i, range),
            Pick::Step(dir) if matches!(dir, -1 | 1) => {
                let Some(i) = self.selected else {
                    return;
                };
                let Some(entry) = self.rows.get(i) else {
                    return;
                };
                let video = documents::video(&entry.name);
                if let Some(n) = self.neighbour(i, dir, video) {
                    self.resume_visual = None;
                    self.select(Pick::Item(self.epoch, n));
                } else if dir > 0 && self.more {
                    self.resume_visual = Some((dir, video));
                    self.read_page();
                }
            }
            Pick::Copy(epoch, item) => {
                let seq = unsafe {
                    windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber()
                };
                self.begin_export(epoch, item, Some(seq));
            }
            Pick::SaveOne(epoch, i)
                if epoch == self.epoch
                    && !self.multi
                    && self.selected.is_none()
                    && self.rows.get(i).is_some_and(|v| !v.dir) =>
            {
                self.selected = Some(i);
                self.select(Pick::Save);
                self.selected = None;
            }
            Pick::Item(epoch, i) if epoch == self.epoch => {
                let Some(item) = self.rows.get(i) else { return };
                if self.multi && (!item.dir || !self.marked.is_empty()) {
                    self.mark(i, false);
                    return;
                }
                let token = item.token.clone();
                let directory = item.dir;
                let title = directory.then(|| item.name.clone());
                let media = item.media;
                let video = documents::video(&item.name);
                let size = item.size;
                self.cancel_export(false);
                self.folder_return = None;
                self.cancel_readers(|job| {
                    matches!(job,Job::Preview(old) if old!=i)
                        || matches!(job,Job::Thumb(old) if old!=i)
                });
                if directory {
                    if self.folders.len() < 64 {
                        self.folders.push(FolderStep {
                            token,
                            name: title.unwrap_or_default(),
                            scroll: self.grid_scroll,
                            through: self.offset,
                        });
                        self.offset = 0;
                        self.list()
                    }
                } else {
                    self.status = None;
                    self.original = None;
                    self.stream = None;
                    self.selected = Some(i);
                    self.pending_focus = Some(i);
                    self.preview = None;
                    if media && video {
                        self.stream = size.and_then(|n| stream::Lease::new(token, n));
                        if self.stream.is_none() {
                            self.status = Some("暂时无法读取此视频，可保存原件查看。");
                        }
                    } else if media {
                        self.request(Job::Preview(i), json!({"op":"preview","item":token}))
                    }
                }
            }
            Pick::Original => {
                let Some(i) = self.selected else { return };
                let Some(entry) = self.rows.get(i) else {
                    return;
                };
                if self.original.is_some() {
                    return;
                }
                if let Some(size) = entry.size.filter(|n| *n > 0 && *n <= 1 << 30) {
                    if let Some(id) = draft::id() {
                        self.queue.push_back(
                            json!({"kind":"library_media_open","id":id,"item":entry.token}),
                        );
                        self.original = Some(Original {
                            id,
                            index: i,
                            size,
                            since: Instant::now(),
                            file: None,
                            busy: false,
                        });
                        self.status = Some("正在读取原件…");
                    }
                }
            }
            Pick::Save if self.saving() => {
                self.status = Some("正在保存上一批文件");
            }
            Pick::Save => {
                let ids: Vec<_> = self
                    .selected
                    .into_iter()
                    .chain(self.marked.iter().copied())
                    .filter_map(|i| self.rows.get(i).filter(|v| !v.dir).map(|v| v.token.clone()))
                    .collect();
                if !ids.is_empty() && ids.len() <= 50 {
                    if let Some(batch) = draft::id() {
                        self.request(Job::Save, json!({"op":"save","batch":batch,"items":ids}));
                        self.batch = Some(Batch {
                            id: batch,
                            next: None,
                            progress: "正在请求手机…".into(),
                            retry: false,
                            submitted: false,
                            selection: self.marked.iter().copied().collect(),
                        });
                    }
                }
            }
            Pick::RetryBatch => {
                if let Some(b) = self.batch.as_mut().filter(|b| b.retry) {
                    b.retry = false;
                    b.progress = "正在重试…".into();
                    let id = b.id.clone();
                    self.request(Job::RetryBatch, json!({"op":"batch_retry","batch":id}));
                }
            }
            Pick::More if self.more => {
                self.status = None;
                self.read_page();
            }
            Pick::Refresh => {
                self.media_hint = None;
                self.rechecked_hint = None;
                self.offset = 0;
                self.revision = None;
                self.list()
            }
            Pick::Back if self.selected.take().is_some() => {
                self.cancel_readers(|job| matches!(job, Job::Preview(_)));
                self.stream = None;
                self.resume_visual = None;
                self.original = None;
                self.preview = None;
                self.status = None;
            }
            Pick::Back => {
                let Some(parent) = self.folders.pop() else {
                    return;
                };
                self.offset = 0;
                self.list();
                self.folder_return = Some(parent)
            }
            Pick::Setup if self.enabled && self.needs_grant && self.queue.len() < 8 => {
                self.needs_grant = false;
                self.grant_requested = Some(Instant::now());
                self.queue.push_back(json!({"kind":"library_setup"}));
                self.status = Some("请在手机上确认访问权限")
            }
            _ => {}
        }
    }
    pub(super) fn outgoing(&mut self) -> (VecDeque<Value>, bool, bool) {
        let mut expired = false;
        if self.active {
            if let Some(stream) = &self.stream {
                stream.0.requests(&mut self.queue);
            }
            if let Some(id) = self
                .batch
                .as_ref()
                .filter(|b| b.next.is_some_and(|t| Instant::now() >= t))
                .map(|v| v.id.clone())
            {
                self.request(Job::Batch, json!({"op":"batch","batch":id}));
            }
        }
        if self
            .original
            .as_ref()
            .is_some_and(|o| o.file.is_none() && !o.busy && o.since.elapsed().as_secs() > 16)
        {
            self.original = None;
            self.export = None;
            self.status = Some("手机没有响应，请重试");
            expired = true
        }
        self.jobs.retain(|id, (start, kind)| {
            if start.elapsed().as_secs() < 15 {
                return true;
            }
            expired = true;
            self.queue
                .push_back(json!({"kind":"library_cancel","id":id}));
            match *kind {
                Job::List(..) => {
                    self.page_error = true;
                    self.resume_visual = None;
                    self.status = Some("请求超时，请刷新");
                }
                Job::Thumb(i) => {
                    if let Some(row) = self.rows.get_mut(i) {
                        row.failed = true;
                    }
                }
                Job::Preview(i) if self.selected != Some(i) => {}
                Job::Batch | Job::RetryBatch | Job::Save => {
                    self.batch = None;
                    self.status = Some("手机未确认，请查看接收记录");
                }
                _ => self.status = Some("请求超时，请重试"),
            }
            false
        });
        (std::mem::take(&mut self.queue), self.active, expired)
    }
    fn content_changed(&mut self, revision: i64) -> bool {
        // Android reports its *current* revision when observation first starts.
        // It can arrive on either side of the list response.
        if self.section == 2
            || self.revision.is_some_and(|r| r >= revision)
            || self.media_hint.is_some_and(|r| r >= revision)
        {
            return false;
        }
        self.media_hint = Some(revision);
        if self.revision.is_none() && self.rows.is_empty() {
            return false;
        }
        // Tokens, never stale list offsets or pixels, may survive an ordinary
        // media change. A permission change always takes the hard reset below.
        let marked = self
            .marked
            .iter()
            .filter_map(|&i| self.rows.get(i).map(|e| e.token.clone()))
            .collect();
        self.revision = None;
        self.list();
        self.resume_marks = marked;
        true
    }
    fn reply(&mut self, v: &Value) -> bool {
        if !self.active {
            return false;
        }
        if v["kind"] == "library_changed" {
            if let Some(revision) = v["revision"].as_i64().filter(|r| *r > 0) {
                return self.content_changed(revision);
            }
        }
        if matches!(
            v["kind"].as_str(),
            Some("library_invalidated" | "library_changed")
        ) {
            self.clear();
            self.album = None;
            self.album_name.clear();
            self.folders.clear();
            self.offset = 0;
            self.revision = None;
            self.media_hint = None;
            self.rechecked_hint = None;
            if self
                .grant_requested
                .is_some_and(|t| t.elapsed().as_secs() < 90)
            {
                // The user explicitly requested this view. Re-check the grant
                // on the phone; never reuse a previous page or authorization.
                self.list()
            } else {
                self.status = Some("手机共享范围已变化");
            }
            return true;
        }
        let Some((_, job)) = self.jobs.remove(v["id"].as_str().unwrap_or("")) else {
            return false;
        };
        if v["ok"] != true {
            if matches!(job, Job::List(..)) {
                self.page_error = true;
                self.resume_visual = None;
            }
            if matches!(job, Job::Batch | Job::Save | Job::RetryBatch) {
                self.batch = None;
            }
            if matches!(
                v["reason"].as_str(),
                Some("disabled" | "permission" | "changed" | "expired")
            ) {
                self.clear();
                self.album = None;
                self.album_name.clear();
                self.folders.clear();
                self.needs_grant = matches!(v["reason"].as_str(), Some("disabled" | "permission"));
                self.status = Some(if self.needs_grant {
                    "需要手机授权才能查看"
                } else {
                    "手机内容已变化"
                });
                self.revision = None;
            } else if let Job::Thumb(i) = job {
                if let Some(item) = self.rows.get_mut(i) {
                    item.failed = true
                }
            } else {
                self.status = Some(match v["reason"].as_str() {
                    Some("busy") => "手机正在传输，请稍后重试",
                    Some("preview_large") => "图片较大，请保存原件查看",
                    _ => "手机暂时无法完成请求",
                })
            }
            return true;
        }
        match job {
            Job::Albums => {
                self.albums = Some(
                    v["albums"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .take(256)
                        .filter_map(|row| {
                            Some((
                                row["id"].as_str()?.into(),
                                row["name"].as_str()?.chars().take(64).collect(),
                                row["count"].as_u64()? as usize,
                            ))
                        })
                        .collect(),
                );
            }
            Job::List(offset) => self.append(offset, v),
            Job::Save | Job::RetryBatch => {
                self.status = None;
                if let Some(batch) = self.batch.as_mut() {
                    if job == Job::Save && !batch.selection.is_empty() {
                        for index in batch.selection.drain(..) {
                            self.marked.remove(&index);
                        }
                        self.multi = !self.marked.is_empty();
                        if self.anchor.is_some_and(|a| !self.marked.contains(&a)) {
                            self.anchor = self.marked.last().copied();
                        }
                    }
                    batch.submitted = true;
                    batch.next = Some(Instant::now());
                    batch.progress = "手机正在准备文件".into();
                }
            }
            Job::Batch => {
                let b = &v["batch"];
                if let Some(batch) = self.batch.as_mut() {
                    let n = |k: &str| b[k].as_u64().filter(|v| *v <= 50);
                    let (Some(total), Some(saved), Some(failed), Some(cancelled), Some(missing)) = (
                        n("total"),
                        n("completed"),
                        n("failed"),
                        n("cancelled"),
                        n("missing"),
                    ) else {
                        self.batch = None;
                        return true;
                    };
                    if total == 0 || saved + failed + cancelled > total || missing > failed {
                        self.batch = None;
                        return true;
                    }
                    let done = b["done"] == true
                        && b["preparing"] == false
                        && saved + failed + cancelled == total;
                    batch.retry = done && failed > missing && b["paused"] == false;
                    batch.next =
                        (!done).then(|| Instant::now() + std::time::Duration::from_millis(950));
                    batch.progress = if done && failed > 0 {
                        format!("{failed} 项失败")
                    } else if b["paused"] == true {
                        "传输暂停".into()
                    } else if done && cancelled > 0 {
                        format!("{cancelled} 项取消")
                    } else {
                        format!("已保存 {saved}/{total}")
                    };
                }
            }
            _ => {}
        }
        true
    }
    pub(super) fn deliver(gate: &Gate, v: &Value) {
        let key = v["id"].as_str().unwrap_or("");
        let (epoch, job) = {
            let Ok(mut g) = gate.gallery.lock() else {
                return;
            };
            if !g.active {
                return;
            }
            match g.jobs.get(key).map(|v| v.1) {
                Some(j @ (Job::Thumb(_) | Job::Preview(_))) if v["ok"] == true => (g.epoch, j),
                _ => {
                    if g.reply(v) {
                        gate.changed()
                    }
                    return;
                }
            }
        };
        let img = v["image"]
            .as_str()
            .and_then(|s| decode(s, matches!(job, Job::Thumb(_))));
        let Ok(mut g) = gate.gallery.lock() else {
            return;
        };
        if !gate.live() || g.epoch != epoch || g.jobs.remove(key).is_none() {
            return;
        }
        match job {
            Job::Thumb(i) => {
                if g.visible.contains(&i) {
                    if let Some(item) = g.rows.get_mut(i) {
                        item.failed = img.is_none();
                        item.photo = img.map(Arc::new);
                    }
                }
            }
            Job::Preview(i) if g.selected == Some(i) => {
                if img.is_none() {
                    g.status = Some("暂无预览，可保存原件")
                }
                g.preview = img
            }
            _ => {}
        }
        gate.changed()
    }
    pub(in super::super) fn draw(
        &mut self,
        ui: &mut Ui,
        b: R,
        scroll: &mut f32,
        art: &mut Artwork,
        wide: bool,
    ) {
        let p = ui.p;
        let action = |x| Action::Files(files::Button::Album(x));
        let mut b = b;
        if self.albums.is_some() || self.selected.is_some() {
            art.retain(ui.c, self.epoch, 0..0);
        }
        if let Some(batch) = &self.batch {
            let at = b.y + b.h - 28.;
            ui.c.text(
                r(b.x + 3., at, b.w - 112., 26.),
                &batch.progress,
                13.,
                500,
                p.muted,
            );
            if batch.retry {
                ui.button(
                    r(b.x + b.w - 110., at, 110., 26.),
                    action(Pick::RetryBatch),
                    "重试失败项",
                    true,
                )
            }
            b.h -= 31.;
        }
        if let Some(y) = self.resume_scroll.take() {
            *scroll = y;
        }
        if let Some(albums) = self.albums.as_ref() {
            if self.album_return.is_none() {
                self.album_return = Some(*scroll);
                *scroll = 0.;
            }
            ui.button(r(b.x, b.y, 75., 30.), action(Pick::Albums), "返回", false);
            ui.button(
                r(b.x + b.w - 105., b.y, 105., 30.),
                action(Pick::Album(self.epoch, usize::MAX)),
                "全部相册",
                true,
            );
            let list = r(b.x, b.y + 38., b.w, (b.h - 38.).max(1.));
            ui.inputs.max_scroll = (albums.len() as f32 * 40. - list.h).max(0.);
            *scroll = scroll.clamp(0., ui.inputs.max_scroll);
            ui.c.clip(list);
            for (i, (_, name, count)) in albums.iter().enumerate() {
                let y = list.y + i as f32 * 40. - *scroll;
                let top = y.max(list.y);
                let end = (y + 39.).min(list.y + list.h);
                if end <= top {
                    continue;
                }
                ui.hit(
                    action(Pick::Album(self.epoch, i)),
                    r(list.x, top, list.w, end - top),
                    8.,
                );
                ui.c.text(r(list.x + 10., y, list.w - 96., 39.), name, 14., 500, p.ink);
                ui.c.center(
                    r(list.x + list.w - 75., y, 75., 39.),
                    &count.to_string(),
                    13.,
                    400,
                    p.muted,
                );
            }
            ui.c.pop();
            ui.scrollbar(
                crate::workspace::desktop::ui::ScrollPane::Album,
                list,
                *scroll,
                ui.inputs.max_scroll,
                14.,
                0.48,
            );
            return;
        }
        if let Some(i) = self.selected {
            let saving = self.saving();
            let Some(item) = self.rows.get(i) else { return };
            ui.button(r(b.x, b.y, 60., 32.), action(Pick::Back), "返回", false);
            ui.button(
                r(b.x + b.w - 111., b.y, 111., 32.),
                action(Pick::Save),
                if saving {
                    "保存中"
                } else {
                    "保存到电脑"
                },
                !saving,
            );
            let ready = self.original.as_ref().is_some_and(|p| p.file.is_some());
            let original =
                item.size.is_some_and(|s| s > 0 && s <= 1 << 30) && documents::viewable(&item.name);
            if original {
                let rect = r(b.x + b.w - 206., b.y, 90., 32.);
                if ready || self.original.is_none() {
                    ui.button(
                        rect,
                        action(if ready {
                            Pick::OpenOriginal
                        } else {
                            Pick::Original
                        }),
                        if ready {
                            "打开原件"
                        } else {
                            "读取原件"
                        },
                        false,
                    )
                } else {
                    ui.c.center(rect, "读取中", 13., 400, p.muted)
                }
            }
            let title = r(
                b.x + 67.,
                b.y,
                b.w - if original { 276. } else { 185. },
                32.,
            );
            ui.c.text(title, &item.name, 14., 500, p.ink);
            let rect = r(b.x, b.y + 39., b.w, b.h - 70.);
            if let Some(img) = self.preview.as_ref().or(item.photo.as_deref()) {
                if let Some(tex) = ui.c.bitmap(img.0, img.1, &img.2) {
                    ui.c.fitted(&tex, rect);
                }
            } else {
                ui.c.icon("file", rect.mid().0, rect.mid().1, 36., Some(p.muted))
            }
            for (dir, x, icon) in [(-1, b.x, "left"), (1, b.x + b.w - 34., "right")] {
                if self
                    .neighbour(i, dir, documents::video(&item.name))
                    .is_some()
                    || (dir > 0 && self.more)
                {
                    let box_ = r(x, b.y + b.h - 28., 34., 28.);
                    ui.hit(action(Pick::Step(dir)), box_, 8.);
                    ui.c.icon(icon, box_.mid().0, box_.mid().1, 17., Some(p.action));
                }
            }
            if let Some(s) = self.status {
                ui.c.center(r(b.x, b.y + b.h - 26., b.w, 26.), s, 13., 500, p.action)
            }
            return;
        }
        self.grid(ui, b, scroll, art, wide)
    }
}
