use super::*;
use serde_json::{json, Value};

fn stream(controls: bool) -> session::State {
    let mut s = session::State::default();
    s.focused = true;
    s.displayed = 7;
    s.format.generation = 7;
    s.allowed = controls;
    s.format.w = 1260;
    s.format.h = 2800;
    s.format.audio = true;
    s.format.mode = 1;
    s.volume = 80;
    s
}

#[test]
fn controls_remain_hittable_and_do_not_overlap() {
    for h in [
        192., 295., 300., 387., 388., 431., 432., 472., 563., 564., 812.,
    ] {
        for flags in 0..16 {
            let s = rail::State {
                live: flags & 1 != 0,
                controls: flags & 3 == 3,
                audio: flags & 5 == 5,
                full: flags & 8 != 0,
                ..Default::default()
            };
            let rail = rail::Rail::new(h, s, 0.);
            assert!(rail.height <= h && rail.height <= 580.);
            if h >= 295. {
                assert_eq!(rail.overflow, 0., "{h} {s:?}");
            }
            assert_eq!(rail.contains(Tool::Move), !s.full);
            assert_eq!(rail.contains(Tool::Recent), s.controls && h >= 432.);
            assert_eq!(rail.contains(Tool::More), h < 564.);
            assert_eq!(
                rail.contains(Tool::Audio),
                s.audio && (!s.controls || h >= 388.)
            );
            let mut edge = 0.;
            for (tool, y, height) in rail.slots() {
                assert!(y >= edge);
                if y > edge {
                    assert_eq!(rail.hit(26., (edge + y) / 2.), None);
                }
                if y + height <= rail.height {
                    assert_eq!(rail.hit(26., y + height / 2.), Some(tool));
                    assert_eq!(rail.hit(1., y + height / 2.), None);
                }
                edge = y + height;
            }
            let end = rail::Rail::new(h, s, 1000.);
            let (tool, y, height) = end.slots().last().unwrap();
            assert_eq!(end.hit(26., y + height / 2.), Some(tool));
        }
    }
}

#[test]
fn mirror_resume_is_local_to_a_manual_pause_and_permission_has_one_entry() {
    let mut state = stream(true);
    state.pause(true);
    let paused = rail::State::read(&state, false, false, false);
    let area = r(12., 12., 356., 471.);
    let control = rail::resume_target(area, paused).unwrap();
    assert!(control.contains(control.mid().0, control.mid().1));
    assert!(!control.contains(0., 0.));
    for suspended in [1, 2] {
        assert!(rail::resume_target(
            area,
            rail::State {
                suspended,
                ..paused
            }
        )
        .is_none());
    }
    let mut c = Canvas::new(450, 495, 1., &crate::data::fonts()).unwrap();
    c.start(0xf1f5fb);
    c.round(area.inset(-6.), 28., 0x151620);
    rail::empty(&mut c, area, paused, false, false);
    let bar = rail::Rail::new(area.h + 12., paused, 0.);
    bar.draw(
        &mut c,
        r(384., 6., 52., bar.height),
        paused,
        &mut rail::Feedback::new(false),
        Instant::now(),
    );
    assert!(c.finish());
    let mut buffer = unsafe { crate::graphics::Buffer::alloc(450, 495).unwrap() };
    c.blit(buffer.dc);
    buffer.fixture_frame("mirror-resume.png");
    let mut live = stream(true);
    live.sound_status = "permission".into();
    let locked = rail::State::read(&live, true, false, false);
    assert!(rail::resume_target(area, locked).is_none());
    let large = rail::Rail::new(660., locked, 0.);
    assert!(large.contains(Tool::Audio) && !large.contains(Tool::Volume));
    let small = rail::Rail::new(300., locked, 0.);
    let more = Content::build(Tool::More, &live, locked, &small).unwrap();
    assert!(more
        .rows
        .iter()
        .any(|v| v.action == Action::Tool(Tool::Audio)));
    assert!(!more
        .rows
        .iter()
        .any(|v| v.action == Action::Tool(Tool::Volume)));
}

#[test]
fn mirror_sheet_revokes_old_controls_and_preserves_mute() {
    let mut s = stream(true);
    let start = Lease::read(&s).unwrap();
    let look = rail::State::read(&s, true, false, false);
    let small = rail::Rail::new(300., look, 0.);
    let more = Content::build(Tool::More, &s, look, &small).unwrap();
    for t in [
        Tool::Recent,
        Tool::Audio,
        Tool::Volume,
        Tool::Pin,
        Tool::Minimize,
    ] {
        assert!(!small.contains(t));
        assert_eq!(
            more.rows
                .iter()
                .filter(|row| row.action == Action::Tool(t))
                .count(),
            1
        );
    }
    let mut b = Body::new(more, 260., 262.);
    b.focus(-1);
    let last = b.row(b.content.rows.len() - 1);
    assert_eq!(
        b.hit(last.mid().0, last.mid().1),
        Some(Action::Tool(Tool::Minimize))
    );
    assert!(b.offset > 0.);
    let vol = Content::build(Tool::Volume, &s, look, &small)
        .unwrap()
        .audio
        .unwrap();
    s.audio = true;
    assert!(!vol.apply(&mut s, 0));
    assert!(s.audio);
    s.sound_status = "capturing".into();
    s.sound_signal = false;
    assert!(volume::message(&s).contains("暂无声音"));
    s.sound_signal = true;
    assert_eq!(volume::message(&s), "正在同步应用声音");
    s.sound_status = "permission".into();
    assert_ne!(Lease::read(&s), Some(start));
    s.sound_status.clear();
    s.format.generation = 8;
    assert_ne!(Lease::read(&s), Some(start));
    s.format.generation = 7;
    s.suspended = 1;
    assert_ne!(Lease::read(&s), Some(start));
    assert!(!vol.apply(&mut s, 30));
    s.suspended = 0;
    s.focus(false);
    assert!(Lease::read(&s).is_none());
    s.focus(true);
    assert_ne!(Lease::read(&s), Some(start));
}

fn caption(t: Tool, s: rail::State) -> &'static str {
    match t {
        Tool::Stop => "结束投屏",
        Tool::Move => "移动投屏窗口",
        Tool::Status => s.status(),
        Tool::Back => "返回",
        Tool::Home => "主屏幕",
        Tool::Recent => "最近任务",
        Tool::Audio => "开启投屏声音",
        Tool::Volume => "投屏音量 · 80%",
        Tool::Quality => "投屏画质 · 清晰",
        Tool::Full => "全屏（F11）",
        Tool::Pin => "置顶窗口",
        Tool::Minimize => "最小化",
        Tool::More => "更多投屏操作",
        Tool::Pause => "暂停投屏",
    }
}

#[test]
fn against_flutter_mirror_controls_and_panels() {
    let mut differences = vec![];
    for (mode, w, h, dpi, sw, sh) in [
        ("portrait", 434., 812., 1., 1260, 2800),
        ("compact-portrait", 281., 472., 1.25, 1260, 2800),
        ("compact-landscape", 714., 300., 1.25, 2800, 1260),
    ] {
        let dpi: f32 = dpi;
        let (pw, ph) = ((w * dpi).ceil() as i32, (h * dpi).ceil() as i32);
        for scene in [
            "control", "sleep", "consent", "view", "audio", "quality", "more", "volume", "status",
        ] {
            if mode == "portrait" && scene == "more"
                || mode != "portrait" && matches!(scene, "volume" | "status")
            {
                continue;
            }
            let mut s = stream(scene == "control");
            s.format.w = sw;
            s.format.h = sh;
            s.suspended = match scene {
                "sleep" => 1,
                "consent" => 2,
                _ => 0,
            };
            if scene == "audio" {
                s.sound_status = "permission".into();
            }
            let look = rail::State::read(&s, true, false, false);
            let chrome =
                geometry::mori_phone_chrome(pw, ph, dpi as f64, sw as f64 / sh as f64, 580);
            let dip = |p: RECT| {
                r(
                    p.left as f32 / dpi,
                    p.top as f32 / dpi,
                    (p.right - p.left) as f32 / dpi,
                    (p.bottom - p.top) as f32 / dpi,
                )
            };
            let frame = dip(chrome.body);
            let screen = frame.inset(6.);
            let bar = rail::Rail::new(frame.h, look, 0.);
            let mut b = dip(chrome.tools);
            b.h = (bar.height * dpi).round() / dpi;
            let mut c = Canvas::new(pw, ph, dpi, &crate::data::fonts()).unwrap();
            c.start(0x0d0e12);
            c.gradient_round(frame, 28., 0x1c1e26, 0x16171e, 0x101116, 0.5);
            c.rim(frame, 28., 0xffffff, 0.14);
            if !look.live {
                rail::empty(&mut c, screen, look, false, false)
            } else {
                c.round(screen, 22., 0x000000);
            }
            let mut regions: Vec<Value> = Vec::new();
            for (t, y, height) in bar.slots() {
                regions.push(json!([
                    caption(t, look),
                    b.x + (b.w - 44.) / 2.,
                    b.y + y,
                    44,
                    height
                ]));
            }
            let mut buttons = rail::Feedback::new(false);
            assert!(!bar.draw(&mut c, b, look, &mut buttons, Instant::now()));
            let tool = match scene {
                "quality" => Some(Tool::Quality),
                "volume" => Some(Tool::Volume),
                "more" => Some(Tool::More),
                "audio" => Some(Tool::Audio),
                "status" => Some(Tool::Status),
                _ => None,
            };
            if let Some(tool) = tool {
                let content = Content::build(tool, &s, look, &bar).unwrap();
                let body = Body::new(content, screen.w, screen.h);
                let x = screen.x + screen.w - body.width - EDGE;
                let y = screen.y + (screen.h - body.height) / 2.;
                regions.push(json!(["panel", x, y, body.width, body.height]));
                let close = body.close();
                regions.push(json!([
                    "关闭面板",
                    close.x + x - EDGE,
                    close.y + y - EDGE,
                    close.w,
                    close.h
                ]));
                for (i, row) in body.content.rows.iter().enumerate() {
                    let cell = body.row(i);
                    regions.push(json!([
                        row.caption,
                        cell.x + x - EDGE,
                        cell.y + y - EDGE,
                        cell.w,
                        cell.h
                    ]));
                    let (u, v) = cell.mid();
                    assert_eq!(body.hit(u, v), Some(row.action));
                }
                let mut sheet = Canvas::new(
                    ((body.width + EDGE * 2.) * dpi).round() as i32,
                    ((body.height + EDGE * 2.) * dpi).round() as i32,
                    dpi,
                    &crate::data::fonts(),
                )
                .unwrap();
                unsafe {
                    sheet.target.BeginDraw();
                    sheet.target.Clear(None);
                }
                body.paint(&mut sheet, 1.);
                assert!(sheet.finish());
                let (a, z) = sheet.size();
                let bitmap = c
                    .bitmap(a as u32, z as u32, sheet.snapshot().unwrap())
                    .unwrap();
                c.fitted(
                    &bitmap,
                    r(
                        ((x - EDGE) * dpi).round() / dpi,
                        ((y - EDGE) * dpi).round() / dpi,
                        a as f32 / dpi,
                        z as f32 / dpi,
                    ),
                );
            }
            assert!(c.finish());
            let Some(out) = std::env::var_os("MORI_MIRROR_COMPARISON") else {
                continue;
            };
            let folder = std::path::PathBuf::from(out);
            let name = format!("{mode}-{scene}");
            let base = folder.join("mirror-ref").join(format!("{name}.json"));
            let oracle: Vec<Value> = serde_json::from_slice(&std::fs::read(base).unwrap()).unwrap();
            std::fs::create_dir_all(folder.join("mirror-native")).unwrap();
            std::fs::write(
                folder.join("mirror-native").join(format!("{name}.json")),
                serde_json::to_vec(&regions).unwrap(),
            )
            .unwrap();
            let mut buffer = unsafe { crate::graphics::Buffer::alloc(pw, ph).unwrap() };
            c.blit(buffer.dc);
            buffer.fixture_frame(&format!("mirror-native/{name}.png"));
            assert_eq!(regions.len(), oracle.len(), "unexpected controls in {name}");
            for item in &oracle {
                let native = regions
                    .iter()
                    .find(|v| v[0] == item[0])
                    .unwrap_or_else(|| panic!("{name}: {item}"));
                for i in 1..=4 {
                    let delta = (item[i].as_f64().unwrap() - native[i].as_f64().unwrap()).abs()
                        * dpi as f64;
                    if delta > 1.01 {
                        differences.push(format!("{name}: {item} vs {native}, delta={delta}"));
                    }
                }
            }
        }
    }
    assert!(differences.is_empty(), "{differences:?}");
}
