//! Synthetic sessions and encrypted temporary profiles only. No personal
//! browser files, window enumeration, shortcuts or application launches.
use super::*;
fn command(b: &mut Vec<u8>, kind: u8, data: &[i32], more: &[u8]) {
    b.extend(((1 + data.len() * 4 + more.len()) as u16).to_le_bytes());
    b.push(kind);
    for i in data {
        b.extend(i.to_le_bytes())
    }
    b.extend(more);
}
fn nav(b: &mut Vec<u8>, id: i32, idx: i32, url: &str, title: &str) {
    let mut data = Vec::from((url.len() as i32).to_le_bytes());
    data.extend(url.as_bytes());
    data.resize(data.len().next_multiple_of(4), 0);
    data.extend((title.encode_utf16().count() as i32).to_le_bytes());
    for c in title.encode_utf16() {
        data.extend(c.to_le_bytes())
    }
    command(b, 6, &[0, id, idx], &data)
}
#[test]
fn ordinary_open_pages_only_and_active_tab_last() {
    let mut bytes = b"SNSS\x03\0\0\0".to_vec();
    command(&mut bytes, 9, &[1, 0], &[]);
    command(&mut bytes, 8, &[1, 1], &[]);
    for i in 1..=4 {
        command(&mut bytes, 0, &[1, i], &[]);
        command(&mut bytes, 2, &[i, i], &[]);
        command(&mut bytes, 7, &[i, 0], &[]);
    }
    nav(&mut bytes, 1, 0, "https://example.org/past", "旧页");
    nav(
        &mut bytes,
        1,
        1,
        "https://example.org/work?q=hello",
        "项目 🌲",
    );
    command(&mut bytes, 7, &[1, 1], &[]);
    command(&mut bytes, 11, &[1, 1], &[]);
    nav(&mut bytes, 2, 0, "https://example.org/b", "资料");
    nav(&mut bytes, 3, 0, "https://example.org/closed", "已关闭");
    command(&mut bytes, 16, &[3], &[]);
    nav(
        &mut bytes,
        4,
        0,
        "https://example.org/?%74oken=value",
        "跳转",
    );
    for url in [
        "file:///C:/doc",
        "https://user@example.org/",
        "https://example.org/#access_token=x",
        "https://example.org/?p=x%26password=y",
        "https://example.org/?ticket=x",
    ] {
        assert!(browser::host(url).is_none())
    }
    assert!(browser::parse(std::io::Cursor::new(&bytes), "Default", &|| false).is_none());
    let mut frames = browser::parse(std::io::Cursor::new(&bytes), "Default", &|| true).unwrap();
    assert!(browser::take(&mut frames, "项目 🌲 - Incognito").is_none());
    let f = browser::take(&mut frames, "项目 🌲 - Google Chrome").unwrap();
    assert_eq!(f.pages.len(), 2);
    assert_eq!(f.pages[f.active].title, "项目 🌲");
    let item = Window {
        exe: r"C:\Apps\chrome.exe".into(),
        pages: f.pages,
        profile: f.profile,
        active: f.active,
        ..Default::default()
    };
    let pending = restore::pending(&item, "", &[]);
    assert_eq!(
        restore::arguments(&item, &pending, true).unwrap(),
        [
            "--profile-directory=Default",
            "--new-window",
            "https://example.org/b",
            "https://example.org/work?q=hello"
        ]
    );
    assert!(restore::pending(&item, "项目 🌲 - Google Chrome", &["资料".into()]).is_empty());
    assert!(browser::take(&mut frames, "项目 🌲").is_none());
    assert!(
        restore::busy(85., 40, 8 << 30)
            && restore::busy(40., 92, 8 << 30)
            && restore::busy(20., 20, 500 << 20)
    );
    assert!(!restore::busy(15., 40, 8 << 30));
    let b = Bounds {
        left: 1500,
        top: -40,
        width: 1000,
        height: 960,
        work_width: 2000,
        work_height: 1200,
        ..Default::default()
    };
    assert_eq!(desktop::fit(&b, 1000, 600), (500, 0, 500, 480));
}
#[test]
fn launcher_roundtrip_preserves_private_parameters_and_rejects_stale_selection() {
    let root = std::env::temp_dir().join(format!("mori-env-{}", draft::id().unwrap()));
    fs::create_dir(&root).unwrap();
    let (out, _rx) = mpsc::channel();
    let mut c = Call {
        owner: 0,
        token: 11,
        serial: 9,
        device: "local".into(),
        epoch: Arc::new(AtomicU64::new(11)),
        env: Default::default(),
        recipient: None,
        request: Value::Null,
        out,
    };
    let mut index = Index::default();
    let window = Window {
        name: "浏览器".into(),
        exe: r"C:\Apps\chrome.exe".into(),
        profile: "Default".into(),
        pages: vec![Tab {
            url: "https://example.org/work?filter=private-value".into(),
            title: "项目".into(),
        }],
        ..Default::default()
    };
    let (view, _) = c
        .env
        .preview(&c, c.env.start(), None, vec![window])
        .unwrap();
    assert!(!view.to_string().contains("private-value"));
    assert!(!view.to_string().contains("chrome.exe"));
    let placement: Vec<crate::data::Placement> =
        serde_json::from_value(view["windows"].clone()).unwrap();
    assert!(placement[0].pages[0].active);
    assert_eq!(
        invalid_environment_address(" https://example.org/one\r\nhttps://example.org/two "),
        None
    );
    let prefix = "https://example.org/文🌿\r\n";
    let range = invalid_environment_address(&format!("{prefix}file:///tmp")).unwrap();
    assert_eq!(range.0, prefix.encode_utf16().count());
    c.request = json!({"method":"launcher.environmentSave","arguments":{"draft":view["draft"],"name":"办公","selection":[{"index":0,"pages":[0,0]}]}});
    assert!(index.command(&c, &root).is_err());
    c.request["arguments"]["selection"] = json!([placement[0].selection()]);
    let result = index.command(&c, &root).unwrap().0;
    let id = result["items"][0]["id"].as_str().unwrap();
    assert!(valid_id(id) && index.contains(id));
    assert!(index.command(&c, &root).is_err());
    let mut raw = fs::read(path(&root)).unwrap();
    assert!(!String::from_utf8_lossy(&raw).contains("private-value"));
    let clear = store::protect_key(&mut raw, false, b"Mori.WorkEnvironments.1").unwrap();
    let saved: Value = serde_json::from_slice(&clear).unwrap();
    assert_eq!(
        saved[0]["Items"][0]["Pages"][0]["Url"],
        "https://example.org/work?filter=private-value"
    );
    assert_eq!(saved[0]["Items"][0]["AppId"], "");
    assert_eq!(Layout::load(&root).unwrap().pinned.last().unwrap(), id);
    c.request = json!({"method":"launcher.environmentEdit","arguments":{"id":id}});
    let draft = index.command(&c, &root).unwrap().0;
    c.request = json!({"method":"launcher.environmentSave","arguments":{"draft":draft["draft"],"name":"文档","selection":[{"index":0,"extra":["https://example.org/new"]}]}});
    index.command(&c, &root).unwrap();
    assert_eq!(
        read(&root).unwrap()[0].items[0].pages[0].url,
        "https://example.org/new"
    );
    c.request = json!({"method":"launcher.environmentDelete","arguments":{"id":id}});
    c.epoch.store(12, Ordering::Release);
    assert!(index.command(&c, &root).is_err());
    assert_eq!(read(&root).unwrap().len(), 1);
    c.token = 12;
    index.command(&c, &root).unwrap();
    assert!(read(&root).unwrap().is_empty());
    assert!(!Layout::load(&root).unwrap().pinned.iter().any(|p| p == id));
    fs::write(path(&root), b"invalid").unwrap();
    assert!(index.command(&c, &root).is_err());
    assert_eq!(fs::read(path(&root)).unwrap(), b"invalid");
    for name in ["launcher.bin", "work-environments.bin"] {
        fs::remove_file(root.join(name)).unwrap()
    }
    fs::remove_dir(root).unwrap()
}
#[test]
fn restore_uses_scaled_slots_and_checks_folders_even_after_a_late_launch() {
    let b = Bounds {
        display: "main".into(),
        left: 1600,
        top: 320,
        width: 1100,
        height: 1000,
        work_width: 3200,
        work_height: 1800,
        state: 1,
    };
    let item = Window {
        exe: r"C:\Windows\explorer.exe".into(),
        folder: r"D:\Office\合同".into(),
        bounds: b,
        ..Default::default()
    };
    let window = |hwnd, left, width, folder: &str| desktop::Live {
        hwnd,
        pid: 1,
        exe: item.exe.clone(),
        app_id: String::new(),
        caption: "资料".into(),
        folder: folder.into(),
        bounds: Bounds {
            display: "main".into(),
            left,
            top: 160,
            width,
            height: 500,
            work_width: 1600,
            work_height: 900,
            state: 1,
        },
    };
    let windows = [
        window(20, 940, 500, &item.folder),
        window(21, 800, 760, &item.folder),
        window(22, 800, 550, r"d:\office\合同\"),
        window(23, 800, 550, r"D:\Other"),
    ];
    let used = HashSet::new();
    assert_eq!(
        restore::candidate(&item, &windows, &used, None)
            .unwrap()
            .hwnd,
        22
    );
    let before = [20, 21, 22].into_iter().collect();
    assert!(restore::candidate(&item, &windows, &used, Some(&before)).is_none());
    assert_eq!(
        restore::candidate(&item, &windows, &[22].into_iter().collect(), None)
            .unwrap()
            .hwnd,
        21
    );
}

#[test]
fn restore_finds_saved_background_tabs_but_leaves_ambiguous_windows_alone() {
    let b = Bounds {
        display: "main".into(),
        width: 900,
        height: 720,
        work_width: 1600,
        work_height: 1000,
        ..Default::default()
    };
    let pages = vec![
        Tab {
            url: "https://example.org/a".into(),
            title: "项目计划".into(),
        },
        Tab {
            url: "https://example.org/b".into(),
            title: "项目计划 - 周报".into(),
        },
    ];
    let item = Window {
        exe: r"C:\Apps\chrome.exe".into(),
        pages,
        bounds: b.clone(),
        active: 1,
        ..Default::default()
    };
    let w = desktop::Live {
        hwnd: 42,
        pid: 7,
        exe: item.exe.clone(),
        app_id: String::new(),
        folder: String::new(),
        caption: "临时页面 - Chrome".into(),
        bounds: b,
    };
    let rows = [w.clone()];
    let used = HashSet::new();
    let (matched, tabs) = restore::background_tabs(&item, &rows, &used, |_| {
        vec!["项目计划".into(), "项目计划 - 周报".into()]
    })
    .unwrap();
    assert!(restore::pending(&item, &matched.caption, &tabs).is_empty());
    let missing = restore::pending(&item, "项目计划 - 周报 - Chrome", &[]);
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].url, "https://example.org/a");
    assert!(restore::pending(&item, "项目计划 - 周报 - Chrome", &["项目计划".into()]).is_empty());
    assert!(restore::background_tabs(&item, &rows, &used, |_| vec![
        "项目计划".into(),
        "项目计划".into()
    ])
    .is_none());
    let mut private = w.clone();
    private.caption = "隐身窗口".into();
    assert!(
        restore::background_tabs(&item, &[private], &used, |_| panic!("private window")).is_none()
    );
    assert!(
        restore::background_tabs(&item, &[w.clone(), w], &used, |_| panic!("ambiguous slot"))
            .is_none()
    );
}

#[test]
fn restore_progress_is_noninteractive_in_tests() {
    let _com = link::gallery::Apartment::new();
    let mut c = Canvas::new(344, 72, 1., &window::font_root()).unwrap();
    progress::draw(
        &mut c,
        "日常办公",
        "正在恢复 浏览器 · 网页 4/9",
        "停止",
        Some((2, 5)),
        false,
        false,
    );
    let pixels = c.snapshot().unwrap();
    assert!(pixels.chunks_exact(4).any(|p| p[0] > 180));
    if let Some(dir) = std::env::var_os("MORI_DESKTOP_TEST_FRAMES") {
        let file = fs::File::create(PathBuf::from(dir).join("environment-progress.png")).unwrap();
        let mut enc = png::Encoder::new(file, 344, 72);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut rgba = pixels.to_vec();
        for px in rgba.chunks_exact_mut(4) {
            px.swap(0, 2);
            px[3] = 255
        }
        enc.write_header().unwrap().write_image_data(&rgba).unwrap()
    }
}
#[test]
fn environment_keeps_the_nearest_surviving_tab_and_never_adds_an_excluded_url() {
    let window = Window {
        active: 3,
        pages: (0..6)
            .map(|i| Tab {
                url: format!("https://example.org/{i}"),
                title: i.to_string(),
            })
            .collect(),
        ..Default::default()
    };
    for (chosen, expected) in [
        (vec![0, 2, 4, 5], 4),
        (vec![0, 2, 5], 2),
        (vec![1, 3, 4], 3),
        (vec![3], 3),
    ] {
        let selection = json!([{"index":0,"pages":chosen}]);
        let result = select(std::slice::from_ref(&window), &selection).unwrap();
        let row = &result[0];
        assert_eq!(row.pages[row.active].title, expected.to_string());
        assert_eq!(row.pages.len(), chosen.len());
    }
}
#[test]
fn delayed_browser_only_receives_the_unsent_pages_not_already_restored() {
    let item = Window {
        exe: r"C:\Apps\chrome.exe".into(),
        active: 2,
        profile: "Default".into(),
        pages: (0..8)
            .map(|i| Tab {
                url: format!("https://example.org/{i}"),
                title: format!("Report {i}"),
            })
            .collect(),
        ..Default::default()
    };
    let ordered = restore::pending(&item, "", &[]);
    assert_eq!(ordered[3].title, "Report 4");
    let rest = restore::unsent_pages(
        &item,
        &ordered[3..],
        "Report 5 - Chrome",
        &["Report 6".into()],
    );
    assert_eq!(
        rest.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(),
        ["Report 4", "Report 7", "Report 2"]
    );
    let args = restore::arguments(&item, &rest, false).unwrap();
    assert!(!args.iter().any(|v| v == "--new-window"));
    assert!(!args.iter().any(|v| v.ends_with("/0")));
    let row = |hwnd, caption: &str| desktop::Live {
        hwnd,
        pid: 77,
        exe: item.exe.clone(),
        app_id: String::new(),
        folder: String::new(),
        caption: caption.into(),
        bounds: Bounds::default(),
    };
    let existing = HashSet::from([10usize]);
    let mut windows = vec![
        row(10, "Report 1 - Chrome"),
        row(11, "Chrome"),
        row(12, "Chrome"),
    ];
    let used = HashSet::new();
    assert!(restore::candidate(&item, &windows, &used, Some(&existing)).is_none());
    windows[1].caption = "Report 0 - Chrome".into();
    assert_eq!(
        restore::candidate(&item, &windows, &used, Some(&existing))
            .unwrap()
            .hwnd,
        11
    );
    windows[2].caption = "Report 3 - Chrome".into();
    assert!(restore::candidate(&item, &windows, &used, Some(&existing)).is_none());
}
