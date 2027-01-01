//! Pure input and off-screen DIBs. No Shell child, media manager, device
//! counters or screen pixels are accessed by these fixtures.
use super::*;
mod timing;
#[test]
fn parent_loss_notifies_the_owner_but_normal_retirement_does_not() {
    unsafe {
        let window = || {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                windows_sys::core::w!("STATIC"),
                null(),
                WS_POPUP,
                0,
                0,
                360,
                36,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            )
        };
        let owner = window();
        let bar = window();
        assert!(!owner.is_null() && !bar.is_null());
        let mut message: MSG = zeroed();
        let retired = Surface::create(owner, bar).unwrap();
        drop(retired);
        assert_eq!(
            PeekMessageW(&mut message, owner, SURFACE_LOST, SURFACE_LOST, PM_REMOVE),
            0
        );
        let mut face = Surface::create(owner, bar).unwrap();
        face.clock = Some(FrameClock::new(face.w));
        face.clock
            .as_mut()
            .unwrap()
            .schedule_once(face.w, Instant::now() + Duration::from_secs(2));
        assert_ne!(DestroyWindow(bar), 0);
        assert_ne!(
            PeekMessageW(&mut message, owner, SURFACE_LOST, SURFACE_LOST, PM_REMOVE),
            0
        );
        assert_eq!(message.wParam, face.w as usize);
        drop(face);
        DestroyWindow(owner);
    }
}
pub(super) fn rendered(
    file: &str,
    l: Layout,
    dc: HDC,
    panel: Option<(HDC, [i32; 4])>,
) -> (u32, u32, Vec<u8>) {
    unsafe fn bgra(dc: HDC, w: i32, h: i32) -> Vec<u8> {
        unsafe {
            GdiFlush();
            let mut bitmap: BITMAP = zeroed();
            assert_ne!(
                GetObjectW(
                    GetCurrentObject(dc, OBJ_BITMAP as u32),
                    size_of::<BITMAP>() as i32,
                    (&mut bitmap as *mut BITMAP).cast()
                ),
                0
            );
            assert_eq!((bitmap.bmWidth, bitmap.bmHeight), (w, h));
            assert!(!bitmap.bmBits.is_null());
            std::slice::from_raw_parts(bitmap.bmBits.cast(), (w * h * 4) as usize).to_vec()
        }
    }
    let (w, h) = (
        if file == "board-shelf-three.png" {
            848
        } else if file.starts_with("board-") {
            652
        } else {
            560
        },
        if file == "board-shelf-three.png" {
            332
        } else if matches!(
            file,
            "island-queue.png"
                | "island-mix.png"
                | "island-full.png"
                | "island-strip.png"
                | "island-tools.png"
                | "island-endpoints.png"
        ) {
            458
        } else {
            300
        },
    );
    let delta = h - 300;
    let mut rgb = vec![0u8; w * h * 3];
    for (y, row) in rgb.chunks_exact_mut(w * 3).enumerate() {
        for p in row.chunks_exact_mut(3) {
            p.copy_from_slice(if y < 238 + delta {
                &[246, 248, 252]
            } else {
                &[229, 235, 245]
            })
        }
    }
    let mut paint = |dc, x: i32, y: i32, width: i32, height: i32| {
        let data = unsafe { bgra(dc, width, height) };
        if file != "motion" {
            assert!(data.chunks_exact(4).any(|p| p[3] > 208));
        }
        for (i, v) in data.chunks_exact(4).enumerate() {
            let (u, vv) = (x + i as i32 % width, y + i as i32 / width);
            if u < 0 || u >= w as i32 || vv < 0 || vv >= h as i32 {
                continue;
            }
            let pos = (vv as usize * w + u as usize) * 3;
            for k in 0..3 {
                rgb[pos + k] =
                    v[2 - k].saturating_add((rgb[pos + k] as u32 * (255 - v[3] as u32) / 255) as u8)
            }
        }
    };
    if let Some((p, [x, y, width, height])) = panel {
        paint(p, x, y + delta as i32, width, height)
    }
    paint(dc, (w as i32 - l.w) / 2, 246 + delta as i32, l.w, l.h);
    (w as u32, h as u32, rgb)
}
pub(super) fn save(file: &str, l: Layout, dc: HDC, panel: Option<(HDC, [i32; 4])>) {
    let (w, h, rgb) = rendered(file, l, dc, panel);
    if let Some(dir) = std::env::var_os("MORI_DESKTOP_TEST_FRAMES") {
        let mut png = png::Encoder::new(
            std::fs::File::create(PathBuf::from(dir).join(file)).unwrap(),
            w as u32,
            h as u32,
        );
        png.set_color(png::ColorType::Rgb);
        png.write_header().unwrap().write_image_data(&rgb).unwrap()
    }
}
#[test]
fn face_gestures_do_not_launch_after_holding_or_leaving_the_target() {
    use ui::Reaction::*;
    assert!(media_action(Hit::SelectSong(12)) && media_action(Hit::Play));
    assert!(!media_action(Hit::Eyes) && !media_action(Hit::Exit) && !media_action(Hit::Home));
    let mut eye = EyePress::default();
    for (duration, secondary, over, event) in [
        (170, false, true, Some(Tap)),
        (310, false, true, Some(Release)),
        (140, true, true, Some(Greet)),
        (60, false, false, None),
        (420, true, false, None),
    ] {
        eye.down = Some((1000, secondary));
        assert_eq!(eye.finish(1000 + duration, true, secondary, over), event);
        assert_eq!(eye.finish(1800, true, secondary, true), None);
    }
    let anchor = [220, 340, 520, 376];
    let deck = [126, 174, 614, 320];
    assert!(crossing(anchor, deck, POINT { x: 270, y: 332 }));
    assert!(!crossing(anchor, deck, POINT { x: 169, y: 332 }));
    assert!(crossing(anchor, deck, POINT { x: 169, y: 321 }));
    assert!(crossing(anchor, deck, POINT { x: 590, y: 323 }));
    assert!(crossing(
        [220, 100, 520, 136],
        [126, 156, 614, 302],
        POINT { x: 270, y: 150 }
    ));
    let mut pointer = ui::Pointer::default();
    assert!(!ui::observe(&mut pointer, 0, 32, 32));
    assert!(!ui::observe(&mut pointer, 1, 32, 32));
    assert!(ui::observe(&mut pointer, 1, 34, 32));
    let mut t = Travel::default();
    t.visit(Panel::Computer, 100, true);
    t.visit(Panel::Computer, 250, true);
    assert_eq!(t.wake_delay(250, 88), 10);
    assert_eq!(t.target, Panel::Closed);
    t.visit(Panel::Computer, 260, true);
    assert_eq!(t.target, Panel::Computer);
    t.visit(Panel::Todo, 600, true);
    t.visit(Panel::Todo, 685, true);
    assert_eq!(t.target, Panel::Todo);
    if std::env::var_os("MORI_ISLAND_DEMO").is_some() {
        playback_motion();
    }
}
fn playback_motion() {
    let Some(dir) = std::env::var_os("MORI_DESKTOP_TEST_FRAMES").map(PathBuf::from) else {
        return;
    };
    let mut view = View::new().unwrap();
    let mut track = Track {
        id: 9,
        title: "雨停以后".into(),
        artist: "Mori Studio".into(),
        cover: Some(example_cover()),
        playing: true,
        toggle: true,
        previous: true,
        next: true,
        seek: true,
        has_queue: true,
        can_cycle: true,
        mode: 1,
        elapsed: 111000,
        length: 258000,
        rate: 1.,
        view: ui::PlayerView {
            peek: true,
            ..Default::default()
        },
        ..Default::default()
    };
    track.mix.current = Some(mori_island::AudioRow {
        id: 1,
        name: "播放器".encode_utf16().collect(),
        volume: 0.62,
        audible: true,
        peak: 0.5,
        ..Default::default()
    });
    let mut travel = Travel::default();
    let mut eye = EyePress::default();
    let mut file = png::Encoder::new(
        std::fs::File::create(dir.join("island-motion.png")).unwrap(),
        560,
        300,
    );
    file.set_color(png::ColorType::Rgb);
    file.set_animated(282, 0).unwrap();
    file.set_frame_delay(1, 60).unwrap();
    file.set_compression(png::Compression::Fast);
    let mut writer = file.write_header().unwrap();
    let mut poses = std::collections::HashSet::new();
    for i in 0..282 {
        let now = 5000 + i * 1000 / 60;
        track.elapsed = 111000 + (now - 5000) as i32;
        let l = Layout::new(460, 36, 96, &track, None);
        let hot = match i {
            20..=114 => Hit::Music,
            161..=209 | 232..=239 => Hit::Eyes,
            _ => Hit::None,
        };
        if i == 161 {
            eye.down = Some((now, false));
        }
        eye.step(now, true);
        if i == 205 {
            let tap = eye.finish(now, true, false, true).unwrap();
            view.react(tap, now);
        }
        if i == 232 {
            view.react(ui::Reaction::Greet, now);
        }
        let desired = if hot == Hit::Music {
            Panel::Player
        } else if hot == Hit::Eyes && eye.down.is_none() {
            Panel::Computer
        } else {
            Panel::Closed
        };
        travel.visit_for(desired, now, true, 420);
        let model = Model {
            track: &track,
            recording: None,
            count: 5,
            done: 2,
            overdue: false,
            hot,
            pressed: if eye.down.is_some() {
                Hit::Eyes
            } else {
                Hit::None
            },
            motion: true,
            panel: travel.panel,
            lyrics: false,
            notice: "",
            devices: None,
            transfer: None,
        };
        let cursor = if hot == Hit::Eyes {
            (l.w - 18, 18)
        } else if hot == Hit::Music {
            (85, 20)
        } else {
            (0, -180)
        };
        view.attention(eye.held, travel.amount, (0, 0), false);
        let dc = view.compact(l, &model, now, 30, cursor, 500.).unwrap();
        let x = (560 - l.w) / 2;
        let panel = if travel.panel == Panel::Player && travel.amount > 0. {
            view.panel(
                &model,
                [x, 246, x + l.w, 282],
                [
                    36,
                    246 - SHOULDER - track.player_height(),
                    524,
                    246 - SHOULDER,
                ],
                96,
                travel.amount,
            )
        } else {
            None
        };
        let (_, _, pixels) = rendered("motion", l, dc, panel);
        let part = (246 + 9) * 560 + (l.w as usize + 560) / 2 - 31;
        let sum = (0..18)
            .flat_map(|n| &pixels[3 * (part + n * 560)..3 * (part + n * 560 + 26)])
            .fold(0u64, |hash, &v| hash.wrapping_mul(257) + u64::from(v));
        poses.insert(sum);
        if matches!(i, 11 | 32 | 62 | 149 | 190 | 242) {
            let mut png = png::Encoder::new(
                std::fs::File::create(dir.join(format!("island-motion-{i}.png"))).unwrap(),
                560,
                300,
            );
            png.set_color(png::ColorType::Rgb);
            png.write_header()
                .unwrap()
                .write_image_data(&pixels)
                .unwrap();
        }
        writer.write_image_data(&pixels).unwrap();
    }
    writer.finish().unwrap();
    assert!(
        poses.len() > 30,
        "the eyes must remain animated independently of audio"
    );
}

// Same 160px synthetic coast, timing and titles as the +200 Visual.cpp
// fixture. Nothing is read from the system media session.
fn example_cover() -> std::sync::Arc<ui::Artwork> {
    let mut bytes = Vec::with_capacity(160 * 160 * 4);
    for y in 0..160 {
        for x in 0..160 {
            let xx = x as f32;
            let yy = y as f32;
            let blend = |a: [u8; 3], b: [u8; 3], t: f32| {
                std::array::from_fn::<_, 3, _>(|i| {
                    (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8
                })
            };
            let mut rgb = if y < 89 {
                blend([56, 152, 195], [243, 227, 185], yy / 91.)
            } else {
                blend([37, 147, 160], [26, 57, 86], (yy - 90.) / 71.)
            };
            if (xx - 109.).hypot(yy - 57.) < 14. {
                rgb = [255, 246, 215]
            }
            for ((x0, y0), (x1, y1)) in [
                ((0., 58.), (24., 66.)),
                ((24., 66.), (33., 62.)),
                ((33., 62.), (58., 80.)),
                ((58., 80.), (86., 92.)),
            ] {
                if (x0..x1).contains(&xx)
                    && yy >= y0 + (y1 - y0) * (xx - x0) / (x1 - x0)
                    && yy < 99. - xx * 7. / 86.
                {
                    rgb = [31, 71, 96];
                }
            }
            if (94..124).contains(&y) && (y - 94) % 4 < 2 {
                let i = ((y - 94) / 4) as f32;
                let ray = 108. + 4. * (i * 4.).sin();
                if xx >= ray - 7. - i && xx <= ray + 10. + i {
                    rgb = blend(rgb, [255, 228, 153], 0.69);
                }
            }
            bytes.extend_from_slice(&[rgb[2], rgb[1], rgb[0], 255]);
        }
    }
    std::sync::Arc::new(ui::Artwork {
        w: 160,
        h: 160,
        bytes,
    })
}
/// Only used from acceptance::automation_client_invokes_current_control
/// on a private test desktop. Never creates a media or device worker.
pub(in super::super) unsafe fn reader_panel(host: &Host) -> HWND {
    let popup = Surface::create(host.hwnd, null_mut()).unwrap();
    let w = popup.w;
    let mut bmp = crate::graphics::Buffer::alloc(488, 145).unwrap();
    for pixel in bmp.pixels().chunks_exact_mut(4) {
        pixel.copy_from_slice(&[24, 20, 18, 255]);
    }
    assert!(popup.present(bmp.dc, null_mut(), [150, 170, 488, 145]));
    let mut island = host.island.borrow_mut();
    assert!(island.source.is_none());
    island.popup = Some(popup);
    island.area = [150, 170, 638, 315];
    island.track = Track {
        id: 18,
        playing: true,
        toggle: true,
        previous: true,
        next: true,
        length: 90000,
        ..Default::default()
    };
    island.layout = Layout::new(480, 36, 96, &island.track, None);
    island.animation = Travel {
        panel: Panel::Player,
        target: Panel::Player,
        amount: 1.,
        ..Default::default()
    };
    w
}
pub(in super::super) unsafe fn finish_reader_panel(host: &Host) -> bool {
    use windows::{core::Interface, Win32::UI::Accessibility::*};
    let mut state = host.island.borrow_mut();
    if !state.animation.folded {
        return false;
    }
    let provider = state
        .popup
        .as_ref()
        .unwrap()
        .reader
        .borrow()
        .as_ref()
        .unwrap()
        .provider()
        .cast::<IRawElementProviderFragment>()
        .unwrap();
    // Replacing a song retires the previous row provider even if the
    // next one has the exact same visible control name.
    state.animation.target = Panel::Player;
    let button = provider
        .Navigate(NavigateDirection_FirstChild)
        .unwrap()
        .cast::<IInvokeProvider>()
        .unwrap();
    state.track.id += 1;
    state.sync_access();
    assert!(button.Invoke().is_err());
    let button = provider
        .Navigate(NavigateDirection_FirstChild)
        .unwrap()
        .cast::<IInvokeProvider>()
        .unwrap();
    state.animation.target = Panel::Closed;
    state.sync_access();
    assert!(button.Invoke().is_err());
    state.popup = None;
    state.animation = Travel::default();
    state.track = Track::default();
    true
}

#[test]
fn standalone_island_frames_share_hit_zones() {
    let mut v = View::new().unwrap();
    let song = Track {
        id: 4,
        netease_id: Some(42),
        view: ui::PlayerView {
            lyrics_on: true,
            ..Default::default()
        },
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
        cover: None,
        ..Track::default()
    };
    for dpi in [96, 120, 144, 192] {
        let l = Layout::new(460 * dpi / 96, 36 * dpi / 96, dpi, &song, None);
        let buttons = l.accessible_buttons(&song, None);
        assert!(buttons.iter().any(|v| v.hit == Hit::Eyes));
        for b in buttons {
            let [x, y, w, h] = b.bounds;
            assert_eq!(
                l.hit((x + w / 2.) as i32, (y + h / 2.) as i32, &song),
                b.hit
            );
        }
    }
    let mut m = Model {
        track: &song,
        recording: None,
        count: 5,
        done: 2,
        overdue: false,
        hot: Hit::None,
        pressed: Hit::None,
        motion: true,
        panel: Panel::Player,
        lyrics: true,
        notice: "",
        devices: None,
        transfer: None,
    };
    for (panel, file) in [
        (Panel::Player, "island-player.png"),
        (Panel::Computer, "island-computer.png"),
    ] {
        m.panel = panel;
        let l = Layout::new(460, 36, 96, &song, None);
        assert_eq!(l.hit(52, 10, &song), Hit::Music);
        assert_eq!(l.hit(l.w - 18, 10, &song), Hit::Eyes);
        assert_eq!(l.hit(l.w - 36 - 80 - 17, 10, &song), Hit::Shelf);
        assert_eq!(l.hit(l.w - 36 - 80 - 36 - 17, 10, &song), Hit::Play);
        let dc = v.compact(l, &m, 5000, 30, (18, 14), 500.).unwrap();
        let x = (560 - l.w) / 2;
        let menu = v
            .panel(
                &m,
                [x, 246, x + l.w, 282],
                [60, 246 - SHOULDER - panel.height(), 500, 246 - SHOULDER],
                96,
                1.,
            )
            .unwrap();
        save(file, l, dc, Some(menu));
        let dir = std::env::temp_dir().join(format!("mori-art-{}", draft::id().unwrap()));
        let style = if panel == Panel::Player { 1 } else { 2 };
        if let Some(file) = std::env::var_os("MORI_TEST_PANEL_PICTURE").filter(|_| style == 1) {
            crate::workspace::desktop::settings::wallpaper::save(
                &dir,
                3,
                Some(std::path::Path::new(&file)),
            )
            .unwrap();
            let mut src = mori_island::panel::Background::load(&dir).unwrap();
            let mut out = Vec::new();
            for (value, name) in [
                (20, "custom-low.png"),
                (50, "custom.png"),
                (76, "custom-high.png"),
            ] {
                src.set_brightness(value);
                let pic = src.sample(440, panel.height(), 0, &mut out).unwrap();
                let (back, geometry, _) = v
                    .panel_with_board(
                        &m,
                        [x, 246, x + l.w, 282],
                        [60, 246 - SHOULDER - panel.height(), 500, 246 - SHOULDER],
                        96,
                        1.,
                        Some(&pic),
                        |_| false,
                    )
                    .unwrap();
                save(name, l, dc, Some((back, geometry)));
            }
        }
        assert!(mori_island::panel::BackgroundSetting::save(
            &dir,
            style,
            &[]
        ));
        let mut paper = wallpaper::Wallpaper::default();
        paper.configure(mori_island::panel::BackgroundSetting::read(&dir));
        let end = Instant::now() + Duration::from_secs(4);
        let mut ready = false;
        let h = panel.height();
        while Instant::now() < end {
            paper.tick(&dir, 10000, true, false);
            if paper.frame(440, h).is_some() {
                ready = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(8))
        }
        assert!(ready && !paper.playing());
        let image = paper.frame(440, h).unwrap();
        let (back, geometry, _) = v
            .panel_with_board(
                &m,
                [x, 246, x + l.w, 282],
                [60, 246 - SHOULDER - h, 500, 246 - SHOULDER],
                96,
                1.,
                Some(&image),
                |_| false,
            )
            .unwrap();
        save(
            if style == 1 { "aurora.png" } else { "dusk.png" },
            l,
            dc,
            Some((back, geometry)),
        );
        let first = image.pixels.to_vec();
        paper.tick(&dir, 10000, true, true);
        assert!(paper.playing());
        {
            assert!(paper.tick(&dir, 11000, true, true));
            assert_ne!(first, paper.frame(440, h).unwrap().pixels);
        }
        paper.tick(&dir, 12000, false, false);
        assert!(!paper.playing());
        paper.tick(&dir, 17000, false, false);
        assert!(paper.frame(440, h).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }
    assert_eq!(Panel::Player.hit(183., 78., 440., &song), Hit::Play);
    assert_eq!(Panel::Player.hit(180., 127., 440., &song), Hit::Seek);
    let mut queue = song.clone();
    queue.has_queue = true;
    queue.mode = 1;
    queue.can_cycle = true;
    queue.queue = std::sync::Arc::new(
        ["春日来信", "傍晚的车站", "橘色海岸"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| mori_island::desktop::Song {
                id: 101 + i as u64,
                index: i as i32,
                queue_count: 3,
                current: i == 1,
                title: name.encode_utf16().collect(),
                artist: "Mori 音乐".encode_utf16().collect(),
                length: 225000,
            })
            .collect(),
    );
    m.panel = Panel::Player;
    m.track = &queue;
    assert_eq!(m.panel.hit(120., 48., 440., &queue), Hit::SelectSong(101));
    assert_eq!(m.panel.hit(120., 86., 440., &queue), Hit::SelectSong(103));
    assert_eq!(
        m.panel
            .hit(380., queue.queue_height() as f32 + 84., 440., &queue),
        Hit::Mode
    );
    assert_eq!(
        mori_island::adjacent(&queue.queue, 103, 1, true, true, true),
        2
    );
    assert_eq!(
        mori_island::adjacent(&queue.queue, 103, 3, true, true, true),
        4
    );
    let l = Layout::new(460, 36, 96, &queue, None);
    let dc = v.compact(l, &m, 5100, 30, (18, 14), 500.).unwrap();
    let x = (560 - l.w) / 2;
    let panel = v
        .panel(
            &m,
            [x, 246, x + l.w, 282],
            [
                36,
                246 - SHOULDER - queue.player_height(),
                524,
                246 - SHOULDER,
            ],
            96,
            1.,
        )
        .unwrap();
    save("island-queue.png", l, dc, Some(panel));
    let mut mix = song.clone();
    let row = |id, name: &str, volume| mori_island::AudioRow {
        id,
        name: name.encode_utf16().collect(),
        volume,
        audible: true,
        ..Default::default()
    };
    mix.mix.current = Some(row(1, "音乐", 0.75));
    mix.mix.others = std::sync::Arc::new(vec![row(2, "浏览器", 0.4), row(3, "视频", 0.6)]);
    mix.mix.ticket = 4;
    m.track = &mix;
    let offset = mix.player_height() - 177;
    for (cx, cy, hit) in [
        (385, 14, Hit::Solo(4)),
        (135, 50, Hit::Focus(2)),
        (320, 50, Hit::Gain(2)),
        (413, 96, Hit::Mute(3)),
        (200, offset + 158, Hit::Gain(1)),
    ] {
        assert_eq!(m.panel.hit(cx as f32, cy as f32, 440., &mix), hit);
    }
    let dc = v.compact(l, &m, 5100, 30, (18, 14), 500.).unwrap();
    let panel = v
        .panel(
            &m,
            [x, 246, x + l.w, 282],
            [
                36,
                246 - SHOULDER - mix.player_height(),
                524,
                246 - SHOULDER,
            ],
            96,
            1.,
        )
        .unwrap();
    save("island-mix.png", l, dc, Some(panel));
    let mut full = queue.clone();
    full.mix = mix.mix.clone();
    full.view.strip_volume = true;
    assert_eq!(l.hit(20, 14, &full), Hit::Mute(1));
    assert_eq!(l.hit(48, 14, &full), Hit::Gain(1));
    assert_eq!(l.strip_gain(38), 0.);
    assert_eq!(l.strip_gain(800), 1.);
    assert_eq!(full.player_height(), 6 + 110 + 124 + 145);
    full.view.room = 268;
    assert_eq!(full.player_height(), 268);
    assert_eq!(Panel::Player.hit(485., 35., 488., &full), Hit::ScrollAudio);
    // A scrollable list consumes wheel events, including over a gain
    // slider. The taskbar strip and the pinned main row remain independent.
    assert_eq!(full.wheel_audio(Hit::Gain(2), 120, Some(50.)), None);
    assert_eq!(full.view.scroll, 42);
    assert_eq!(full.wheel_audio(Hit::Music, 120, None), Some((1, 0.8)));
    full.scroll_audio(200);
    assert_eq!(
        Panel::Player.hit(95., 48., 488., &full),
        Hit::SelectSong(101)
    );
    full.move_thumb(200.);
    assert_eq!(full.view.scroll, 0);
    full.view.room = 0;
    full.view.thumb = None;
    full.cover = Some(example_cover());
    full.title = "雨停以后".into();
    full.artist = "Mori Studio".into();
    full.length = 258000;
    full.elapsed = 111000;
    full.mix.current = Some(row(1, "播放器", 0.62));
    full.mix.others = std::sync::Arc::new(vec![row(2, "浏览器", 0.28)]);
    m.lyrics = false;
    full.view.lyrics_on = false;
    let songs = std::sync::Arc::make_mut(&mut full.queue);
    for (i, s) in songs.iter_mut().enumerate() {
        let (name, artist) = [
            ("雨停以后", "Mori Studio"),
            ("傍晚的车站", "林间"),
            ("下一次日出", "五月"),
        ][i];
        s.current = i == 0;
        s.title = name.encode_utf16().collect();
        s.artist = artist.encode_utf16().collect();
    }
    let mut with_volume = full.clone();
    with_volume.view.strip_volume = false;
    let mut peek = full.clone();
    peek.view.peek = true;
    peek.view.strip_volume = false;
    assert_eq!(peek.player_height(), 146);
    assert_eq!(Panel::Player.hit(26., 76., 488., &peek), Hit::Previous);
    assert_eq!(Panel::Player.hit(244., 76., 488., &peek), Hit::Seek);
    assert_eq!(Panel::Player.hit(448., 122., 488., &peek), Hit::Mode);
    assert_eq!(Panel::Player.hit(207., 122., 488., &peek), Hit::Gain(1));
    assert_eq!(peek.seek_position(244., 488.), 0.5);
    peek.mix.current.as_mut().unwrap().muted = true;
    let (id, next) = peek.wheel_audio(Hit::Gain(1), -120, Some(122.)).unwrap();
    peek.set_gain(id, next);
    assert!(peek.mix.current.as_ref().unwrap().muted);
    assert!((next - 0.57).abs() < 0.001);
    peek.mix.current = full.mix.current.clone();
    assert_eq!(full.seek_position(61., 488.), 0.);
    assert_eq!(full.seek_position(427., 488.), 1.);
    for (t, file) in [
        (&full, "island-strip.png"),
        (&with_volume, "island-full.png"),
        (&peek, "island-peek.png"),
    ] {
        let l = Layout::new(460, 36, 96, t, None);
        let x = (560 - l.w) / 2;
        m.track = t;
        let dc = v.compact(l, &m, 5200, 30, (18, 14), 500.).unwrap();
        let panel = v
            .panel(
                &m,
                [x, 246, x + l.w, 282],
                [36, 246 - SHOULDER - t.player_height(), 524, 246 - SHOULDER],
                96,
                1.,
            )
            .unwrap();
        save(file, l, dc, Some(panel));
    }
    let mut activity = ui::Activity::default();
    let sending = ui::TransferState::display(ui::Phase::Sending, false, 40, 88, 2, 3);
    activity.tick(sending, true, 1);
    assert!(activity.moving() && !activity.interactive());
    activity.tick(sending, true, 210);
    let empty = Track::default();
    let l = Layout::with_activity(460, 36, 96, &empty, None, &activity);
    assert_eq!(l.hit(16, 18, &empty), Hit::Transfer(88));
    let card = ui::TransferDetails {
        state: sending,
        phone: "工作手机".encode_utf16().collect(),
        filename: "项目资料.zip".encode_utf16().collect(),
        size: "32 MB".encode_utf16().collect(),
        cancel: true,
        retry: false,
        preview: false,
        status: 0,
    };
    assert_eq!(card.hit(410., 110., 456.), Hit::CancelFile(88));
    assert_eq!(card.hit(410., 65., 456.), Hit::FileRecords(88));
    assert_eq!(card.hit(270., 110., 456.), Hit::FileRecords(88));
    assert_eq!(card.hit(424., 22., 456.), Hit::Close);
    m.track = &empty;
    m.panel = Panel::Transfer;
    m.transfer = Some(&card);
    let dc = v.compact(l, &m, 5600, 0, (12, 12), 500.).unwrap();
    let x = (560 - l.w) / 2;
    let panel = v
        .panel(
            &m,
            [x, 246, x + l.w, 282],
            [52, 114 - SHOULDER, 508, 246 - SHOULDER],
            96,
            1.,
        )
        .unwrap();
    save("island-transfer.png", l, dc, Some(panel));
    let received = ui::TransferState::display(ui::Phase::Received, true, 100, 89, 0, 0);
    let receipt = ui::TransferDetails {
        state: received,
        phone: "工作手机".encode_utf16().collect(),
        filename: "Mori_20261227_141201_213.jpg".encode_utf16().collect(),
        size: "2.7 MB".encode_utf16().collect(),
        cancel: false,
        retry: false,
        preview: true,
        status: 0,
    };
    for width in [320., 456.] {
        assert_eq!(receipt.hit(width - 55., 68., width), Hit::PreviewFile(89));
        assert_eq!(receipt.hit(40., 68., width), Hit::PreviewFile(89));
        assert_eq!(receipt.hit(width - 55., 110., width), Hit::FileRecords(89));
        assert_eq!(receipt.hit(width - 150., 110., width), Hit::FileRecords(89));
        let buttons = receipt.accessible_buttons(width);
        assert!(buttons.iter().any(|b| b.hit == Hit::PreviewFile(89)));
        assert!(!buttons.iter().any(|b| matches!(b.hit, Hit::CancelFile(_))));
    }
    activity.tick(received, false, 6000);
    let l = Layout::with_activity(460, 36, 96, &empty, None, &activity);
    m.transfer = Some(&receipt);
    let dc = v.compact(l, &m, 6000, 0, (12, 12), 500.).unwrap();
    let x = (560 - l.w) / 2;
    let panel = v
        .panel(
            &m,
            [x, 246, x + l.w, 282],
            [52, 114 - SHOULDER, 508, 246 - SHOULDER],
            96,
            1.,
        )
        .unwrap();
    save("island-photo-received.png", l, dc, Some(panel));
    let pauses = [
        (
            "island-transfer-paused.png",
            ui::TransferDetails {
                state: ui::TransferState::display(ui::Phase::Paused, true, 63, 90, 0, 0),
                phone: card.phone.clone(),
                filename: "华东分部年度合同明细及变更记录汇总表_客户签字版_2026-12-27 (3).xlsx"
                    .encode_utf16()
                    .collect(),
                size: "连接恢复后自动续传".encode_utf16().collect(),
                cancel: true,
                ..Default::default()
            },
        ),
        (
            "island-transfer-error.png",
            ui::TransferDetails {
                state: ui::TransferState::display(ui::Phase::Attention, false, 0, 91, 0, 0),
                phone: card.phone.clone(),
                filename: "项目汇报_终版.pdf".encode_utf16().collect(),
                size: "手机空间不足".encode_utf16().collect(),
                retry: true,
                ..Default::default()
            },
        ),
    ];
    for (name, detail) in &pauses {
        activity.tick(detail.state, false, 6200);
        let l = Layout::with_activity(460, 36, 96, &empty, None, &activity);
        m.transfer = Some(detail);
        let dc = v.compact(l, &m, 6200, 0, (12, 12), 500.).unwrap();
        let x = (560 - l.w) / 2;
        let panel = v
            .panel(
                &m,
                [x, 246, x + l.w, 282],
                [52, 114 - SHOULDER, 508, 246 - SHOULDER],
                96,
                1.,
            )
            .unwrap();
        save(name, l, dc, Some(panel));
        assert_eq!(
            detail.hit(410., 110., 456.),
            if detail.cancel {
                Hit::CancelFile(90)
            } else {
                Hit::RetryFile(91)
            }
        );
        if detail.retry {
            assert!(detail
                .accessible_buttons(320.)
                .iter()
                .any(|b| b.hit == Hit::RetryFile(91)));
            let pending = ui::TransferDetails {
                status: 1,
                ..detail.clone()
            };
            assert_eq!(pending.hit(410., 110., 456.), Hit::None);
        }
    }
    m.transfer = None;
    m.track = &song;
    m.panel = Panel::Closed;
    for dpi in [96, 144, 192] {
        for confirm in [false, true] {
            m.recording = Some(Recording {
                id: 1,
                seconds: 19,
                paused: confirm,
                confirm,
                resume: confirm,
                ..Default::default()
            });
            let l = Layout::new(450 * dpi / 96, 36 * dpi / 96, dpi, &song, m.recording);
            let hit = |from_right| l.hit(l.w - l.h - from_right * dpi / 96, 13, &song);
            assert_eq!(hit(18), if confirm { Hit::Back } else { Hit::Cancel });
            assert_eq!(hit(74), if confirm { Hit::Discard } else { Hit::Pause });
            let dc = v.compact(l, &m, 5500, 20, (0, 0), 500.).unwrap();
            if dpi == 96 && !confirm {
                save("island-record.png", l, dc, None)
            }
        }
    }
}
#[test]
fn panel_motion_controls_handoff_and_clips_the_live_content() {
    let mut t = Travel::default();
    t.to(Panel::Todo, 40);
    assert!(t.moving() && !t.interactive(Panel::Todo));
    t.visit(Panel::Todo, 610, true);
    assert!(t.interactive(Panel::Todo));
    t.to(Panel::Closed, 620);
    assert!(t.moving() && !t.interactive(Panel::Todo));

    let track = Track::default();
    let mut view = View::new().unwrap();
    let model = Model {
        track: &track,
        recording: None,
        count: 1,
        done: 0,
        overdue: false,
        hot: Hit::None,
        pressed: Hit::None,
        motion: true,
        panel: Panel::Todo,
        lyrics: false,
        notice: "",
        devices: None,
        transfer: None,
    };
    for top in [true, false] {
        let anchor = [-220, 0, -20, 40];
        let bounds = if top {
            [-340, 40, 100, 310]
        } else {
            [-340, -270, 100, 0]
        };
        let (dc, origin, visible) = view
            .panel_with_board(&model, anchor, bounds, 96, 0.75, None, |dc| unsafe {
                PatBlt(dc, 0, 0, 440, 270, WHITENESS) != 0
            })
            .unwrap();
        let x = (visible[0] + visible[2]) / 2;
        let y = (visible[1] + visible[3]) / 2;
        assert!(inside(visible, POINT { x, y }));
        assert!(!inside(
            visible,
            POINT {
                x,
                y: if top { 305 } else { -265 }
            }
        ));
        unsafe {
            assert!(GetPixel(dc, x - origin[0], y - origin[1]) & 255 > 120);
            assert!(GetPixel(dc, 0, 0) & 255 < 80);
        }
    }
}
#[test]
fn finished_panel_stays_at_exactly_one_on_the_next_idle_tick() {
    let mut t = Travel::default();
    t.to(Panel::Player, 1);
    t.visit(Panel::Player, 245, true);
    assert!((0.0..=1.0).contains(&t.amount));
    if !t.moving() {
        let shown = t.amount;
        t.visit(Panel::Player, 295, true);
        assert_eq!(shown, t.amount);
    }
}

#[test]
fn handoff_keeps_visible_pixels_and_waits_for_the_new_content() {
    let mut t = Travel::default();
    t.to(Panel::Player, 10);
    t.fit(166, 10, true);
    t.visit(Panel::Player, 300, true);
    assert!(t.interactive(Panel::Player));
    t.to(Panel::Shelf, 310);
    assert!(!t.interactive(Panel::Shelf));
    t.fit(272, 310, true);
    assert!((t.amount * 272. - 166.).abs() < 0.01);
    t.visit(Panel::Shelf, 650, true);
    assert!(t.interactive(Panel::Shelf));
    t.to(Panel::Player, 680);
    t.fit(166, 680, true);
    assert!(t.interactive(Panel::Player));
    t.to(Panel::Todo, 681);
    t.visit(Panel::Todo, 681, false);
    t.fit(370, 681, false);
    assert!(t.interactive(Panel::Todo));
}

#[test]
fn queued_media_samples_keep_their_clock_and_do_not_advance_paused_audio() {
    let mut state = Island::default();
    let mut source = source::Source::fixture();
    let (tx, rx) = std::sync::mpsc::channel();
    source.rx = rx;
    state.source = Some(source);
    let mut sample = Track {
        id: 42,
        playing: true,
        elapsed: 1200,
        length: 5000,
        rate: 1.5,
        ..Default::default()
    };
    tx.send(source::Update::Track(sample.clone(), true, 1000, 0))
        .ok()
        .unwrap();
    state.drain(1160);
    assert_eq!(state.position(1160), 1440);
    let art = std::sync::Arc::new(ui::Artwork { w: 1, h: 1, bytes: vec![1, 2, 3, 255] });
    tx.send(source::Update::Cover(41, art.clone())).ok().unwrap();
    state.drain(1170);
    assert!(state.track.cover.is_none());
    tx.send(source::Update::Cover(42, art.clone())).ok().unwrap();
    state.drain(1180);
    assert!(std::sync::Arc::ptr_eq(state.track.cover.as_ref().unwrap(), &art));
    assert_eq!(state.position(1200), 1500);
    sample.playing = false;
    sample.elapsed = 1500;
    tx.send(source::Update::Track(sample.clone(), true, 1200, 0))
        .ok()
        .unwrap();
    state.drain(1490);
    assert_eq!(state.position(2100), 1500);
    sample.playing = true;
    sample.elapsed = 4900;
    tx.send(source::Update::Track(sample, true, 2500, 0))
        .ok()
        .unwrap();
    state.drain(5200);
    assert_eq!(state.position(5200), 5000);
    assert!(
        5200 - state.sampled > 2500,
        "a late message must not renew freshness"
    );
}

#[test]
fn seek_preview_rejects_old_answers_and_does_not_move_the_lyric_clock() {
    let mut state = Island::default();
    let mut source = source::Source::fixture();
    let (tx, rx) = std::sync::mpsc::channel();
    source.rx = rx;
    state.source = Some(source);
    let mut sample = Track {
        id: 42,
        playing: true,
        seek: true,
        elapsed: 1000,
        length: 200_000,
        rate: 1.25,
        ..Default::default()
    };
    state.track = sample.clone();
    state.pending_seek = Some(transport::Seek {
        track: 42,
        serial: 4,
        start: 2000,
        position: 120_000,
    });
    tx.send(source::Update::Denied(42, Hit::Seek, 3, "旧反馈"))
        .ok()
        .unwrap();
    tx.send(source::Update::Track(sample.clone(), false, 2100, 3))
        .ok()
        .unwrap();
    state.drain(2200);
    assert_eq!(state.timeline_position(2200), 120_250);
    assert_eq!(state.position(2200), 1125);
    assert!(state.notice.is_empty());
    tx.send(source::Update::Track(sample.clone(), false, 2220, 4))
        .ok()
        .unwrap();
    state.drain(2220);
    assert!(state.pending_seek.is_some());
    sample.elapsed = 120_375;
    tx.send(source::Update::Track(sample.clone(), false, 2300, 4))
        .ok()
        .unwrap();
    state.drain(2350);
    assert!(state.pending_seek.is_none());
    assert_eq!(state.timeline_position(2350), state.position(2350));
    state.track.playing = false;
    let seek = transport::Seek {
        track: 42,
        serial: 6,
        start: 2500,
        position: 46_000,
    };
    state.pending_seek = Some(seek);
    assert_eq!(state.timeline_position(2900), 46_000);
    state.drain(3900);
    assert_eq!(state.timeline_position(3900), 120_375);
    state.pending_seek = Some(seek);
    state.answer_transport(42, Hit::Seek, 6, Some("未能定位"), 3000);
    assert_eq!(state.timeline_position(3000), 120_375);
    assert_eq!(state.notice, "未能定位");
    state.waiting_for = Some(transport::Request {
        track: 42,
        serial: 9,
        action: Hit::Queue,
        until: 8100,
    });
    state.answer_transport(42, Hit::Queue, 8, None, 3600);
    assert!(state.waiting_for.is_some());
    state.answer_transport(42, Hit::Queue, 9, None, 3600);
    assert!(state.waiting_for.is_none());
    state.pending_seek = Some(transport::Seek {
        start: 4050,
        ..seek
    });
    sample.id = 71;
    tx.send(source::Update::Track(sample, false, 4100, 10))
        .ok()
        .unwrap();
    state.drain(4200);
    assert!(state.pending_seek.is_none());
}

#[test]
fn close_is_local_to_one_tab_and_clicks_can_reverse_motion() {
    let mut t = Travel::default();
    t.visit(Panel::Todo, 10, true);
    t.visit(Panel::Todo, 160, true);
    t.visit(Panel::Todo, 500, true);
    // A click immediately following hover confirms the user's selection. Entering the
    // open content first turns that click into a dismissal.
    t.press_panel(Panel::Todo, 510);
    assert!(t.interactive(Panel::Todo));
    t.press_panel(Panel::Todo, 600);
    t.visit(Panel::Todo, 632, true);
    assert_eq!(t.wake_delay(632, 88), 88);
    assert_eq!(t.target, Panel::Closed);
    for panel in [Panel::Todo, Panel::Shelf, Panel::Transfer] {
        let mut used = Travel::default();
        used.visit(panel, 0, true);
        used.visit(panel, 200, true);
        used.visit(panel, 550, true);
        used.reading = true;
        used.press_panel(panel, 600);
        used.visit(panel, 1000, true);
        assert_eq!(used.panel, Panel::Closed);
    }
    let before = t.amount;
    t.press_panel(Panel::Todo, 633);
    assert_eq!(t.start, before);
    t.dismiss(645);
    t.visit(Panel::Shelf, 650, true);
    t.visit(Panel::Shelf, 750, true);
    assert_eq!(t.target, Panel::Shelf);
    t.visit(Panel::Shelf, 1050, true);
    t.visit(Panel::Closed, 1060, true);
    t.visit(Panel::Closed, 1150, true);
    assert!(t.interactive(Panel::Shelf));
    t.visit(Panel::Closed, 1300, true);
    t.visit(Panel::Closed, 1600, true);
    assert_eq!(t.panel, Panel::Closed);
}

#[test]
fn pending_open_can_be_cancelled_while_waiting_for_board_content() {
    for dest in [Panel::Shelf, Panel::Todo, Panel::Transfer] {
        let mut t = Travel::default();
        t.press_panel(dest, 20);
        t.visit(dest, 40, true);
        assert!(t.amount < 1.);
        t.press_panel(dest, 50);
        t.visit(dest, 600, true);
        assert_eq!(t.panel, Panel::Closed);
        t.press_panel(dest, 620);
        t.visit(dest, 1000, true);
        assert!(t.interactive(dest));
    }
}

#[test]
fn short_screen_queue_opens_on_the_song_and_trackpad_deltas_accumulate() {
    let mut last = Track {
        id: 7,
        length: 61000,
        has_queue: true,
        ..Default::default()
    };
    last.view.room = 236;
    last.mix.others = std::sync::Arc::new(
        (1..=6)
            .map(|id| mori_island::AudioRow {
                id,
                ..Default::default()
            })
            .collect(),
    );
    let mut t = last.clone();
    t.queue = std::sync::Arc::new(
        (20..=22)
            .map(|id| ui::Song {
                id,
                ..Default::default()
            })
            .collect(),
    );
    t.present_list(&last);
    assert_eq!(Panel::Player.hit(95., 48., 488., &t), Hit::SelectSong(20));
    let start = t.view.scroll;
    for _ in 0..120 {
        assert_eq!(t.wheel_audio(Hit::None, -1, Some(45.)), None);
    }
    assert_eq!(t.view.scroll, start - 42);
    let refreshed = t.clone();
    t.present_list(&refreshed);
    assert_eq!(t.view.scroll, start - 42);
    std::sync::Arc::make_mut(&mut t.queue)[1].id = 57;
    t.present_list(&refreshed);
    assert_eq!(t.view.scroll, start - 42);
    t.queue = Default::default();
    t.present_list(&refreshed);
    assert_eq!(t.view.scroll, 0);
}

#[test]
fn panel_position_resists_media_resize_and_tracks_the_dock() {
    let mut t = Travel::default();
    t.to(Panel::Shelf, 1);
    let left = t.left([540, 850, 860, 888], 574, 22);
    for span in [280, 200, 162, 330, 414, 312] {
        assert_eq!(t.left([860 - span, 850, 860, 888], 574, 22), left);
    }
    assert_eq!(t.left([-520, 850, -200, 888], 574, 22), left - 1060);
    t.to(Panel::Computer, 4);
    let first = t.left([680, 850, 860, 888], 456, 22);
    assert_eq!(first, 542);
    let grown = t.left([452, 850, 860, 888], 456, 22);
    assert_eq!(grown, 430);
    assert_eq!(t.left([680, 850, 860, 888], 456, 22), grown);
    assert_eq!(t.left([355, 850, 860, 888], 456, 22), 380);
    t.fit(200, 4, true);
    t.visit(Panel::Computer, 236, true);
    assert!(t.interactive(Panel::Computer));
}
#[test]
fn notices_wait_for_drag_and_panel_use_but_not_a_parked_pointer() {
    let mut state = Island::default();
    assert!(!state.needs_slot(1));
    state.animation.to(Panel::Shelf, 100);
    state.animation.visit(Panel::Shelf, 115, true);
    assert!(state.needs_slot(115));
    state.animation.visit(Panel::Shelf, 500, true);
    state.moved = 480;
    assert!(state.needs_slot(700));
    assert!(!state.needs_slot(3000));
    state.animation.reading = true;
    assert!(
        state.needs_slot(60_000),
        "reading a document is not an idle preview"
    );
    state.animation.reading = false;
    state.animation.press_panel(Panel::Shelf, 3100);
    assert!(
        state.needs_slot(60_000),
        "a deliberate click retains the panel"
    );
    state.animation.opened_by_click = false;
    state.press = Some((null_mut(), Hit::Tasks, 0, None));
    assert!(state.needs_slot(4000));
    state.press = None;
    state.display.dragging = true;
    assert!(state.needs_slot(5000));
    state.display.dragging = false;
    state.animation.dismiss(5001);
    state.animation.visit(Panel::Closed, 6000, true);
    assert!(!state.needs_slot(6000));
}

#[test]
fn panel_switch_retargets_the_visible_frame_and_never_scales_the_contents() {
    let mut view = View::new().unwrap();
    let track = Track::default();
    let mut model = Model {
        track: &track,
        recording: None,
        count: 2,
        done: 0,
        overdue: false,
        hot: Hit::None,
        pressed: Hit::None,
        motion: true,
        panel: Panel::Shelf,
        lyrics: false,
        notice: "",
        devices: None,
        transfer: None,
    };
    let anchor = [-430, 790, -210, 830];
    let wide = [-710, 528, 70, 770];
    let compact = [-548, 633, -92, 770];
    let mut travel = Travel::default();
    let fill = |dc| unsafe { PatBlt(dc, 0, 0, 780, 242, WHITENESS) != 0 };
    travel.to(Panel::Shelf, 10);
    travel.fit(242, 10, true);
    travel.visit(Panel::Shelf, 400, true);
    view.panel_with_board(&model, anchor, wide, 96, 1., None, fill)
        .unwrap();
    travel.to(Panel::Computer, 410);
    travel.prepare_change(&mut view, anchor, compact, 96, 410, true);
    model.panel = Panel::Computer;
    view.panel(&model, anchor, compact, 96, 1.).unwrap();
    let mut last = wide;
    let mut surface = None;
    for elapsed in [0, 13, 32, 49, 60] {
        assert!(travel.moving() && !travel.interactive(Panel::Computer));
        let (dc, frame, reveal) = travel
            .change
            .as_mut()
            .unwrap()
            .draw(&view, 410 + elapsed, 1.)
            .unwrap();
        assert_eq!(*surface.get_or_insert((dc, frame)), (dc, frame));
        assert!(
            reveal[0] >= last[0]
                && reveal[1] >= last[1]
                && reveal[2] <= last[2]
                && reveal[3] == last[3]
        );
        if elapsed == 0 {
            assert_eq!(reveal, wide);
        }
        last = reveal;
    }
    assert!(last[1] > wide[1] && last[1] < compact[1]);
    travel.to(Panel::Shelf, 475);
    travel.prepare_change(&mut view, anchor, wide, 96, 475, true);
    model.panel = Panel::Shelf;
    view.panel_with_board(&model, anchor, wide, 96, 1., None, fill)
        .unwrap();
    let change = travel.change.as_mut().unwrap();
    assert_eq!(change.draw(&view, 475, 1.).unwrap().2, last);
    let next = change.draw(&view, 531, 1.).unwrap().2;
    assert!(next[0] < last[0] && next[1] < last[1]);
    travel.prepare_change(&mut view, anchor, wide, 96, 710, true);
    assert!(travel.interactive(Panel::Shelf) && travel.change.is_none());
    travel.to(Panel::Todo, 720);
    travel.prepare_change(&mut view, anchor, compact, 96, 720, false);
    assert!(travel.interactive(Panel::Todo) && travel.change.is_none());
}
#[test]
fn stationary_buttons_require_a_fully_visible_target_on_the_presented_panel() {
    for dpi in [96, 120, 144, 192] {
        let mut state = Island::default();
        state.track = Track {
            id: 555,
            toggle: true,
            previous: true,
            next: true,
            length: 199000,
            ..Default::default()
        };
        state.layout = Layout::new(460 * dpi / 96, 36 * dpi / 96, dpi, &state.track, None);
        let px = |v: f32| (v * dpi as f32 / 96.).round() as i32;
        let (x, y) = (-1100, -510);
        state.area = [x, y, x + px(440.), y + px(145.)];
        state.animation.to(Panel::Player, 0);
        state.animation.amount = 0.88;
        state.presented = Some((Panel::Player, state.area, state.track.id));
        state.revealed = [
            x + px(10.),
            y + px(22.),
            state.area[2] - px(10.),
            state.area[3],
        ];
        let [l, t, w, h] = state.track.opening_button(440., Hit::Play).unwrap();
        let p = POINT {
            x: x + px(l + w * 0.5),
            y: y + px(t + h * 0.5),
        };
        let q = event_point(packed_point(p));
        assert_eq!((p.x, p.y), (q.x, q.y));
        assert_eq!(state.panel_hit(p), Hit::Play);
        state.revealed[1] = p.y - 1;
        assert_eq!(state.panel_hit(p), Hit::None);
        state.revealed = state.area;
        state.track.id += 1;
        assert_eq!(state.panel_hit(p), Hit::None);
        state.track.id -= 1;
        state.animation.dismiss(230);
        assert_eq!(state.panel_hit(p), Hit::None);
        assert!(state.devices.opening_button(440., Hit::Home).is_some());
        assert!(state.devices.opening_button(440., Hit::Exit).is_none());
        assert!(state
            .devices
            .opening_button(440., Hit::Control(0, ControlHit::Remove(0)))
            .is_none());
    }
}
#[test]
fn device_hit_map_waits_for_the_presented_revision() {
    let mut state = Island::default();
    let panel = Panel::Computer;
    state.layout = Layout::new(456, 36, 96, &state.track, None);
    state.animation.press_panel(panel, 0);
    state.animation.visit(panel, 500, true);
    let w = 456;
    state.devices.fit(w, 600);
    state.area = [0, 0, w, state.devices.height()];
    let point = POINT {
        x: 42,
        y: state.area[3] - 70,
    };
    let current = state.devices.hit(point.x as f32, point.y as f32, w as f32);
    assert!(matches!(current, Hit::Control(_, ControlHit::Audio(_))));
    assert_eq!(state.panel_hit(point), Hit::None);
    state.presented = Some((panel, state.area, state.devices.control_revision()));
    assert_eq!(state.panel_hit(point), current);
    state.track.id = 5;
    assert_eq!(state.panel_hit(point), current);
    state.devices.fit(w, 580);
    assert_eq!(state.panel_hit(point), Hit::None);
    state.presented = Some((panel, state.area, state.devices.control_revision()));
    assert!(matches!(
        state.panel_hit(point),
        Hit::Control(_, ControlHit::Audio(_))
    ));
}
#[test]
fn strip_moves_cannot_create_pointer_input_or_change_an_active_press() {
    let mut state = Island::default();
    let p = POINT { x: -250, y: 782 };
    assert_eq!(state.pointer_motion(p, 40), (false, false));
    state.animation.to(Panel::Shelf, 50);
    state.hot = Hit::Tasks;
    assert!(!ui::observe(&mut state.pointer, 3, p.x, p.y));
    state.anchor = [-400, 760, -50, 800];
    assert_eq!(state.pointer_motion(p, 100), (false, false));
    assert!(!ui::observe(&mut state.pointer, 2, p.x, p.y));
    assert_eq!(state.strip_panel(false), Panel::Shelf);
    assert_eq!(state.moved, 0);
    let q = POINT { x: p.x, y: p.y + 2 };
    assert_eq!(state.pointer_motion(q, 170), (true, false));
    assert!(ui::observe(&mut state.pointer, 2, q.x, q.y));
    assert_eq!(state.strip_panel(true), Panel::Todo);
    state.press = Some((null_mut(), Hit::Shelf, 0, None));
    assert_eq!(state.strip_panel(true), Panel::Shelf);
    assert_eq!(
        state.pointer_motion(POINT { x: p.x + 1, y: q.y }, 180),
        (true, true)
    );
    state.animation.dismiss(190);
    assert_eq!(state.strip_panel(true), Panel::Closed);
    let r = Recording {
        id: 4,
        seconds: 10,
        ..Default::default()
    };
    assert!(same_recording_controls(
        Some(r),
        Some(Recording { seconds: 11, ..r })
    ));
    for stale in [
        Recording { confirm: true, ..r },
        Recording { seconds: -1, ..r },
        Recording {
            finishing: true,
            ..r
        },
        Recording { paused: true, ..r },
    ] {
        assert!(!same_recording_controls(Some(r), Some(stale)));
    }
}
#[test]
fn a_drag_from_another_app_does_not_open_an_island_preview_on_release() {
    for dpi in [96, 144, 192] {
        let mut state = Island::default();
        let at = |dx| POINT {
            x: 900 + dx,
            y: 1025,
        };
        assert!(state.blocks_preview(true, at(0), dpi, true, false));
        assert!(state.blocks_preview(true, at(1), dpi, false, false));
        assert!(!state.blocks_preview(true, at(10), dpi, false, false));
        assert!(!state.blocks_preview(true, at(0), dpi, true, true));
        state.eye.down = Some((10, false));
        assert!(!state.blocks_preview(true, at(0), dpi, true, false));
    }
}
#[test]
fn diagonal_transit_does_not_steal_the_panel_and_departure_has_two_distances() {
    let anchor = [900, 910, 1190, 950];
    let area = [755, 650, 1320, 890];
    for dpi in [96, 144, 192] {
        let mut t = Travel::default();
        t.press_panel(Panel::Shelf, 100);
        t.visit(Panel::Shelf, 500, true);
        let near = POINT { x: 1204, y: 905 };
        assert_eq!(t.exit_delay(near, anchor, area, dpi), 260);
        assert_eq!(
            t.exit_delay(POINT { x: 1200, y: 270 }, anchor, area, dpi),
            95
        );
        for (now, x, y) in [(550, 1010, 940), (603, 1027, 929), (648, 1045, 915)] {
            t.aim_at(Panel::Todo, POINT { x, y }, dpi, now);
            t.visit(Panel::Todo, now, true);
            assert_eq!(t.target, Panel::Shelf);
        }
        t.aim_at(Panel::Closed, near, dpi, 650);
        t.visit(Panel::Shelf, 652, true);
        assert_eq!(t.target, Panel::Shelf);
        assert_eq!(t.dwell_until, None);
        for now in [700, 785] {
            t.aim_at(Panel::Todo, POINT { x: 1027, y: 921 }, dpi, now);
            t.visit(Panel::Todo, now, true);
        }
        assert_eq!(t.target, Panel::Todo);
    }
}
#[test]
fn hover_reverses_without_restarting() {
    let mut t = Travel::default();
    t.visit(Panel::Player, 1, true);
    t.visit(Panel::Player, 171, true);
    t.visit(Panel::Player, 500, true);
    assert_eq!(t.amount, 1.);
    t.visit(Panel::Closed, 560, true);
    t.visit(Panel::Closed, 799, true);
    t.visit(Panel::Closed, 880, true);
    let prior = t.amount;
    assert!(prior > 0. && prior < 1.);
    t.to(Panel::Player, 880);
    t.visit(Panel::Player, 880, true);
    assert!((prior - t.amount).abs() < 0.001);
}
