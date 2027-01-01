//! The UI asks only for opaque keys that are actually visible. Decode on a
//! shelf-scoped worker, independent of the profile writer and taskbar clock.
use super::*;
use std::{
    collections::HashMap,
    sync::mpsc::{self, Receiver, SyncSender},
};
struct Work {
    serial: u64,
    key: String,
    path: PathBuf,
    recent: Option<store::island::recent::Catalog>,
}
struct Reply {
    serial: u64,
    key: String,
    data: Option<String>,
}
#[derive(Default)]
pub(super) struct Previews {
    pub paths: HashMap<String, PathBuf>,
    worker: Option<(SyncSender<Work>, Receiver<Reply>)>,
}
impl Previews {
    fn start(board: &Board) -> Option<(SyncSender<Work>, Receiver<Reply>)> {
        let (tx, rx) = mpsc::sync_channel::<Work>(128);
        let (out, results) = mpsc::channel();
        let w = board.w as usize;
        let alive = board.alive.clone();
        let owner = unsafe { GetWindowLongPtrW(board.w, GWLP_USERDATA) } as usize;
        std::thread::Builder::new()
            .name("mori-shelf-thumbnails".into())
            .spawn(move || {
                let _com = link::gallery::Apartment::new();
                while let Ok(work) = rx.recv() {
                    if !alive.load(Ordering::Acquire) {
                        break;
                    }
                    let data = if let Some(catalog) = &work.recent {
                        catalog
                            .get()
                            .and_then(|v| v.as_ref().ok())
                            .and_then(|list| list.preview(&work.key, &work.path))
                    } else {
                        unsafe {
                            if let Some(ext) = work.key.strip_prefix("type:") {
                                quick::icons::extension_image(ext)
                            } else {
                                quick::icons::shelf_image(&work.path)
                            }
                        }
                    };
                    if !alive.load(Ordering::Acquire)
                        || out
                            .send(Reply {
                                serial: work.serial,
                                key: work.key,
                                data,
                            })
                            .is_err()
                    {
                        break;
                    }
                    unsafe {
                        PostMessageW(owner as _, PUMP, w, 0);
                    }
                }
            })
            .ok()?;
        Some((tx, results))
    }
}
impl Board {
    fn current_recent(&self, key: &str) -> bool {
        self.dialog.is_some_and(|d| d.mode == "open")
            && self
                .catalog
                .get()
                .is_some_and(|list| list.as_ref().is_ok_and(|items| items.can_preview(key)))
    }
    pub(super) unsafe fn request_icon(&mut self, serial: u64, key: &str, base: &std::path::Path) {
        let recent = self.current_recent(key).then(|| self.catalog.clone());
        let known = if recent.is_some() {
            Some(base.to_owned())
        } else {
            self.previews.paths.get(key).cloned()
        };
        if let Some(path) = known {
            if self.previews.worker.is_none() {
                self.previews.worker = Previews::start(self);
            }
            if let Some((tx, _)) = &self.previews.worker {
                if tx
                    .try_send(Work {
                        serial,
                        key: key.into(),
                        path,
                        recent,
                    })
                    .is_ok()
                {
                    return;
                }
            }
        }
        self.reply(serial, true, &Value::Null);
    }
    pub(super) unsafe fn ready_icons(&mut self) {
        let Some((_, rx)) = &self.previews.worker else {
            return;
        };
        while let Ok(image) = rx.try_recv() {
            if self.previews.paths.contains_key(&image.key) || self.current_recent(&image.key) {
                self.reply(
                    image.serial,
                    true,
                    &image.data.map_or(Value::Null, Value::String),
                );
            } else {
                self.reply(image.serial, false, &Value::Null)
            }
        }
    }
}

#[cfg(test)]
unsafe fn shelf_frames(b: &mut Board, dir: &std::path::Path, w: i32, h: i32) {
    use super::super::tests::{rendered, save};
    let mut view = View::new().unwrap();
    let track = Track {
        id: 7,
        title: "傍晚的车站".into(),
        artist: "Mori 音乐".into(),
        playing: true,
        toggle: true,
        previous: true,
        next: true,
        seek: true,
        elapsed: 76000,
        length: 225000,
        rate: 1.,
        ..Default::default()
    };
    let mut model = Model {
        track: &track,
        recording: None,
        count: 2,
        done: 0,
        overdue: false,
        hot: Hit::Shelf,
        pressed: Hit::None,
        motion: true,
        panel: Panel::Shelf,
        lyrics: false,
        notice: "",
        devices: None,
        transfer: None,
    };
    let layout = Layout::new(640, 36, 96, &track, None);
    let x = (848 - layout.w) / 2;
    let anchor = [x, 246, x + layout.w, 282];
    let top = 246 - SHOULDER;
    let shelf = [(848 - w) / 2, top - h, (848 + w) / 2, top];
    let music = [180, top - track.player_height(), 668, top];
    let file = "board-shelf-three.png";
    let mut png = png::Encoder::new(
        std::fs::File::create(dir.join("shelf-switch.png")).unwrap(),
        848,
        332,
    );
    png.set_color(png::ColorType::Rgb);
    png.set_animated(44, 0).unwrap();
    let mut out = png.write_header().unwrap();
    let mut emit = |strip, dc, frame, delay| {
        let (_, _, pixels) = rendered(file, layout, strip, Some((dc, frame)));
        out.set_frame_delay(delay, 1000).unwrap();
        out.write_image_data(&pixels).unwrap();
    };
    for n in 0..=13 {
        let ms = n * 16;
        let pos = ui::ease(ms as f32 / ui::duration(0., false), false);
        view.attention(false, pos, (0, 0), false);
        let strip = view
            .compact(layout, &model, 5000 + ms, 0, (0, 0), 500.)
            .unwrap();
        let (dc, frame, _) = view
            .panel_with_board(&model, anchor, shelf, 96, pos, None, |dc| {
                b.preview(shelf, dc)
            })
            .unwrap();
        if n == 13 {
            save(file, layout, strip, Some((dc, frame)));
        }
        emit(strip, dc, frame, if n == 13 { 1600 } else { 16 });
    }
    for (to, target, hot) in [
        (Panel::Player, music, Hit::Music),
        (Panel::Shelf, shelf, Hit::Shelf),
    ] {
        let mut change = view.begin_change(None, anchor, target, 96, 6000).unwrap();
        model.panel = to;
        model.hot = hot;
        let (end, frame, _) = view
            .panel_with_board(&model, anchor, target, 96, 1., None, |dc| {
                b.preview(shelf, dc)
            })
            .unwrap();
        for n in 1..=10 {
            let strip = view
                .compact(layout, &model, 6000 + n * 16, 0, (0, 0), 500.)
                .unwrap();
            if n == 10 {
                emit(strip, end, frame, 1100);
            } else {
                let (dc, f, _) = change.draw(&view, 6000 + n * 16, 1.).unwrap();
                emit(strip, dc, f, 16);
            }
        }
    }
    for n in 1..=10 {
        let ms = n * 16;
        let pos = 1. - ui::ease(ms as f32 / ui::duration(1., true), true);
        view.attention(false, pos, (0, 0), false);
        let strip = view
            .compact(layout, &model, 6400 + ms, 0, (0, 0), 500.)
            .unwrap();
        let (dc, frame, _) = view
            .panel_with_board(&model, anchor, shelf, 96, pos, None, |dc| {
                b.preview(shelf, dc)
            })
            .unwrap();
        emit(strip, dc, frame, if n == 10 { 700 } else { 16 });
    }
    out.finish().unwrap();
}
#[test]
fn visible_media_loads_the_file_thumbnail_in_the_native_panel() {
    use std::{fs, time::Duration};
    let path = std::env::temp_dir().join(format!("preview-{}.png", draft::id().unwrap()));
    {
        let file = fs::File::create(&path).unwrap();
        let mut png = png::Encoder::new(file, 320, 180);
        png.set_color(png::ColorType::Rgb);
        let mut img = Vec::with_capacity(320 * 180 * 3);
        for y in 0i32..180 {
            for x in 0i32..320 {
                let p = if (x - 231).pow(2) + (y - 49).pow(2) < 25 * 25 {
                    [251, 213, 136]
                } else if y > 141 {
                    [60, 121, 132]
                } else if y > 108 + (x - 59).abs() / 2 || y > 71 + (x - 208).abs() * 5 / 9 {
                    [52, 85, 106]
                } else {
                    [175, 207, 223]
                };
                img.extend_from_slice(&p);
            }
        }
        png.write_header().unwrap().write_image_data(&img).unwrap();
    }
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        assert!(quick::icons::extension_image(".txt").is_some());
        assert!(quick::icons::extension_image(".abc\\def").is_none());
        let mut b = Board::create(null_mut(), false, "test".into(), [0, 0, 574, 202]).unwrap();
        b.revision = 1;
        b.previews.paths.insert("sample".into(), path.clone());
        b.frame(json!({"visible":true,"revision":1,"activeColumnId":"a","phoneName":"工作手机","phoneId":"test","phoneGeneration":1,"columns":[
            {"id":"a","name":"常用文件","icon":"folder","items":[{"id":"a1","name":"项目合同.docx","kind":"doc","ext":".docx"},{"id":"a2","name":"评审记录.xlsx","kind":"doc","ext":".xlsx"}]},
            {"id":"b","name":"临时中转","icon":"tray","items":[{"id":"b1","name":"海岸.png","kind":"image","iconKey":"sample","ext":".png"}]}]}));
        let (width, height) = b.preferred;
        assert_eq!((width, height), (574, 202));
        assert!(shelf::preferred_size(b.child, 0).is_none());
        let mut buffer = crate::graphics::Buffer::alloc(width, height).unwrap();
        b.needs_paint = true;
        assert!(b.preview([0, 0, width, height], buffer.dc));
        let mut found = false;
        while let Some((id, m)) = b.next() {
            match text(&m, "method") {
                "icon" => {
                    b.request_icon(id, text(&m["arguments"], "key"), std::path::Path::new(""));
                    found = true;
                }
                "preferredSize" => {
                    b.measure(&m["arguments"]);
                    assert_eq!(b.preferred, (width, height));
                }
                "recentList" => panic!("the shelf must not preload recent files"),
                _ => {}
            }
        }
        assert!(found);
        let r = b
            .previews
            .worker
            .as_ref()
            .unwrap()
            .1
            .recv_timeout(Duration::from_secs(4))
            .unwrap();
        assert_eq!(r.key, "sample");
        let thumb = r.data.unwrap();
        use base64::Engine;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&thumb)
            .unwrap();
        let reader = png::Decoder::new(std::io::Cursor::new(&bytes))
            .read_info()
            .unwrap();
        assert_eq!((reader.info().width, reader.info().height), (112, 63));
        b.reply(r.serial, true, &json!(thumb));
        b.needs_paint = true;
        assert!(b.preview([0, 0, width, height], buffer.dc));
        if let Some(dir) = std::env::var_os("MORI_DESKTOP_TEST_FRAMES") {
            let bits = buffer.pixels();
            for pixel in bits.chunks_exact_mut(4) {
                pixel.swap(0, 2);
                pixel[3] = 255;
            }
            let dir = PathBuf::from(dir);
            fs::write(dir.join("fixture-shelf-icon.png"), &bytes).unwrap();
            let file = fs::File::create(dir.join("island-shelf-files.png")).unwrap();
            let mut enc = png::Encoder::new(file, width as u32, height as u32);
            enc.set_color(png::ColorType::Rgba);
            enc.write_header().unwrap().write_image_data(bits).unwrap();
        }
        b.revision = 2;
        b.frame(json!({"visible":true,"revision":2,"activeColumnId":"a","columns":[{"id":"a","name":"临时中转","items":[]}]}));
        assert_eq!(b.preferred, (338, 202), "first frame of a one-column shelf");
        b.measure(&json!({"width":574,"height":420,"revision":1}));
        assert_eq!(
            b.preferred,
            (338, 202),
            "a late size cannot stretch a newer shelf"
        );
        // Actual shelf HWND, three columns, a paired phone, and camera
        // thumbnails. Only synthetic files are used on this hidden surface.
        let mut data = json!({"visible":true,"revision":3,"activeColumnId":"a",
            "phoneName":"工作手机","phoneId":"demo","phoneGeneration":2,"columns":[
            {"id":"a","name":"临时文件","icon":"tray","items":[
                {"id":"x","name":"Mori_20261227_105209_747.jpg","kind":"image","iconKey":"first"},
                {"id":"y","name":"Mori_20261214_103312_372.jpg","kind":"image","iconKey":"second"}]},
            {"id":"b","name":"常用应用","icon":"apps","items":[
                {"id":"m","name":"Mori.exe","kind":"app","iconKey":"mori"}]},
            {"id":"c","name":"项目文档","icon":"doc","items":[]}]});
        b.revision = 3;
        b.frame(data.clone());
        let (w, h) = b.preferred;
        assert_eq!(w, 780);
        assert!((230..=256).contains(&h));
        let mut scene = crate::graphics::Buffer::alloc(w, h).unwrap();
        assert!(b.preview([0, 0, w, h], scene.dc));
        let mut vertical = Vec::new();
        let mut pixels = Vec::with_capacity(60 * 112 * 3);
        for y in 0..112 {
            for x in 0..60 {
                let color = if y < 49 {
                    [248, 180, 110]
                } else if y < 64 + (x as i32 - 24).abs() / 2 {
                    [158, 91, 89]
                } else {
                    [73, 54, 85]
                };
                pixels.extend_from_slice(&color);
            }
        }
        {
            let mut encoder = png::Encoder::new(&mut vertical, 60, 112);
            encoder.set_color(png::ColorType::Rgb);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(&pixels)
                .unwrap();
        }
        // The same requests must survive a connection-only frame arriving
        // between measurement and the first set of thumbnail replies.
        data["revision"] = json!(4);
        data["phoneGeneration"] = json!(3);
        b.revision = 4;
        b.frame(data.clone());
        let mut loaded = 0;
        while let Some((serial, req)) = b.next() {
            if req["method"] == "icon" {
                let sample: &[u8] = match text(&req["arguments"], "key") {
                    "first" => &bytes,
                    "second" => &vertical,
                    "mori" => include_bytes!(concat!(
                        env!("CARGO_MANIFEST_DIR"),
                        "/../../../assets/brand/mori-128.png"
                    )),
                    _ => continue,
                };
                b.reply(
                    serial,
                    true,
                    &json!(base64::engine::general_purpose::STANDARD.encode(sample)),
                );
                loaded += 1;
            }
        }
        assert_eq!(loaded, 3);
        b.needs_paint = true;
        assert!(b.preview([0, 0, w, h], scene.dc));
        if let Some(dir) = std::env::var_os("MORI_DESKTOP_TEST_FRAMES") {
            // Capture the composited image as well as the client rectangle.
            // The animation uses the same native curves and physical layers
            // as the live strip. No screen or application pixels are sampled.
            shelf_frames(&mut b, &PathBuf::from(&dir), w, h);
            GdiFlush();
            let pixels = scene.pixels();
            for p in pixels.chunks_exact_mut(4) {
                p.swap(0, 2);
                p[3] = 255;
            }
            let file = fs::File::create(PathBuf::from(dir).join("shelf-three.png")).unwrap();
            let mut encoder = png::Encoder::new(file, w as u32, h as u32);
            encoder.set_color(png::ColorType::Rgba);
            encoder
                .write_header()
                .unwrap()
                .write_image_data(pixels)
                .unwrap();
        }
        data["revision"] = json!(5);
        data["columns"][0]["items"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id":"z","name":"核对材料.pdf","kind":"doc"}));
        b.revision = 5;
        b.frame(data);
        assert_eq!(
            b.preferred,
            (w, h),
            "the third row must not resize the drop target"
        );
        assert_eq!(IsWindowVisible(b.w), 0);
        drop(b);
        CoUninitialize();
    }
    fs::remove_file(path).unwrap();
}
