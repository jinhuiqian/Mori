use super::*;
unsafe fn save(q: &mut Review, name: &str) {
    let dir = std::env::var_os("MORI_DESKTOP_TEST_FRAMES");
    let (w, h) = (q.geo.w, q.geo.h);
    let mut c = Canvas::new(w, h, 1., &font_root()).unwrap();
    q.image = None;
    assert!(q.draw(&mut c));
    for (key, b) in &q.buttons {
        assert!(
            b.x >= -0.5
                && b.y >= -0.5
                && b.x + b.w <= w as f32 + 0.5
                && b.y + b.h <= h as f32 + 0.5,
            "{key:?}: {b:?}"
        );
    }
    if q.page == Page::Text {
        let saved = SaveDC(c.dc());
        let inside = q.geo.edit_interior();
        SetViewportOrgEx(
            c.dc(),
            inside.x.round() as i32,
            inside.y.round() as i32,
            null_mut(),
        );
        IntersectClipRect(c.dc(), 0, 0, inside.w as i32, inside.h as i32);
        SendMessageW(
            q.input,
            WM_PRINTCLIENT,
            c.dc() as usize,
            (PRF_CLIENT | PRF_ERASEBKGND) as isize,
        );
        RestoreDC(c.dc(), saved);
    }
    GdiFlush();
    if let Some(dir) = dir {
        let pixels = c.snapshot().unwrap();
        if q.page == Page::Text {
            // WM_PRINTCLIENT clears alpha in native edit controls only.
            for p in pixels.chunks_exact_mut(4) {
                p[3] = 255;
            }
        }
        let bytes = Image {
            size: Size { w, h },
            at: Point::default(),
            bits: pixels.to_vec(),
        }
        .png()
        .unwrap();
        std::fs::write(PathBuf::from(dir).join(name), bytes).unwrap();
    }
    q.image = None;
}
fn source() -> Scan {
    let (w, h) = (620, 214);
    let mut c = Canvas::new(w, h, 1., &font_root()).unwrap();
    c.start(0xffffff);
    c.text(r(24., 18., 566., 47.), "Project notes", 29., 600, 0x202632);
    c.text(
        r(24., 72., 560., 38.),
        "Please open the document.",
        21.,
        400,
        0x343d4f,
    );
    c.round(r(24., 132., 253., 51.), 22., 0xf34e16);
    c.center(
        r(24., 132., 253., 51.),
        "Review options",
        20.,
        600,
        0xffffff,
    );
    assert!(c.finish());
    Scan {
        x: 223,
        y: 137,
        w: w as usize,
        h: h as usize,
        bits: Arc::new(c.snapshot().unwrap().to_vec()),
    }
}
fn work() -> RECT {
    RECT {
        left: 0,
        top: 0,
        right: 1280,
        bottom: 820,
    }
}
#[test]
#[ignore = "requires the isolated OCR and local English to Chinese packs"]
fn pinned_recognition_to_preview() {
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let input = source();
            let (update, lines) =
                worker::scan_fixture(input.bits.as_ref().clone(), input.w, input.h).unwrap();
            let w = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                wide("STATIC").as_ptr(),
                null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            assert!(!w.is_null());
            let mut q = Review::new(
                null_mut(),
                "local".into(),
                None,
                input,
                false,
                false,
                Service::default(),
                work(),
                1.,
            );
            assert!(q.attach(w));
            q.accept(w, update);
            assert_eq!(q.source.len(), lines.len());
            assert!(q.original.contains("document") && q.original.contains("Project"));
            save(&mut q, "capture-ocr.png");
            SendMessageW(q.input, EM_SETSEL, 0, 7);
            assert_eq!(q.selected(), "Project");
            q.target = Some(true);
            for (src, tr) in q.source.clone().into_iter().zip(lines) {
                q.append(src, tr.text);
            }
            assert!(q.translation().contains("查看选项"));
            let mut body = q.source[1].clone();
            body.text = "Review options".into();
            assert!(q.scan.ui_caption(&body).is_none());
            let page = q.scan.page(&q.translated, 16., 1260.);
            assert!(page.is_some());
            q.page = Page::Image;
            q.complete(w, page);
            assert!(q.ready());
            assert!(q.translation().contains("文件") || q.translation().contains("文档"));
            save(&mut q, "capture-translated.png");
            q.page = Page::Original;
            q.place(w);
            save(&mut q, "capture-original.png");
            q.page = Page::Pairs;
            q.place(w);
            save(&mut q, "capture-pairs.png");
            q.monitor.right = 384;
            q.page = Page::Image;
            q.place(w);
            save(&mut q, "capture-narrow.png");
            DestroyWindow(w);
        }
        CoUninitialize();
    }
}

#[test]
fn translation_preview_keeps_rounded_edges_and_a_clear_dock_gap() {
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let mut q = Review::new(
                null_mut(),
                "local".into(),
                None,
                source(),
                true,
                false,
                Service::default(),
                work(),
                1.,
            );
            let w = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                wide("STATIC").as_ptr(),
                null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            assert!(!w.is_null());
            for page in [Page::Original, Page::Pairs, Page::Image] {
                q.page = page;
                q.place(w);
                q.paint(w);
                assert!(q.overlay && IsWindowVisible(w) == 0);
                let bits = q.canvas.as_mut().unwrap().snapshot().unwrap();
                let alpha = |x: usize, y: usize| bits[(y * q.geo.w as usize + x) * 4 + 3];
                let a = q.geo.frame;
                let gap = (a.y + a.h).min(q.geo.dock.y + q.geo.dock.h);
                assert_eq!(alpha(q.geo.w as usize / 2, gap as usize + 4), 0);
                assert_ne!(
                    alpha((a.x + a.w / 2.) as usize, (a.y + a.h / 2.) as usize),
                    0
                );
                assert_eq!(alpha(a.x as usize, a.y as usize), 0);
                assert!(bits.chunks_exact(4).any(|p| (1..255).contains(&p[3])));
            }
            DestroyWindow(w);
        }
        CoUninitialize();
    }
}

#[test]
fn repeated_capture_labels_reuse_only_this_direction() {
    let mut q = Review::new(
        null_mut(),
        "local".into(),
        None,
        source(),
        true,
        false,
        Service::default(),
        work(),
        1.,
    );
    let line = |s: &str| Line {
        text: s.into(),
        score: 1.,
        keep: false,
        x: 0.,
        y: 0.,
        w: 100.,
        h: 24.,
    };
    q.source = vec![
        line("Project notes"),
        line("JP¥14,500"),
        line("Project notes"),
        line("Stop here"),
    ];
    q.target = Some(true);
    q.append(q.source[0].clone(), "项目笔记".into());
    q.reuse_lines();
    assert_eq!(q.translation(), "项目笔记\nJP¥14,500\n项目笔记");
    assert_eq!(q.translated.len(), 3);
    q.translated.clear();
    q.provider = 1;
    q.reuse_lines();
    assert!(q.translated.is_empty());
    q.append(q.source[0].clone(), "在线结果".into());
    q.translated.clear();
    q.provider = 0;
    q.reuse_lines();
    assert_eq!(q.translation(), "项目笔记\nJP¥14,500\n项目笔记");
    q.translated.clear();
    q.target = Some(false);
    q.reuse_lines();
    assert!(!q.translation().contains("项目笔记"));
}
#[test]
fn pairs_select_native_clusters_and_limit_the_toolbar_copy_to_the_selection() {
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
    }
    {
        let mut q = Review::new(
            null_mut(),
            "local".into(),
            None,
            source(),
            true,
            false,
            Service::default(),
            work(),
            1.,
        );
        q.page = Page::Text;
        q.geo.source = r(25., 30., 240., 120.);
        q.source_view.zoom = 3.;
        let before = q.image_bounds(3.);
        let anchor = (before.x + 90., before.y + 50.);
        q.zoom_at(1, anchor);
        let after = q.image_bounds(q.source_view.zoom);
        assert!((after.x + 90. * 1.25 - q.source_view.x - anchor.0).abs() < 0.01);
        assert!((after.y + 50. * 1.25 - q.source_view.y - anchor.1).abs() < 0.01);
        q.zoom_at(0, anchor);
        for _ in 0..8 {
            q.zoom_steps(0.125, anchor);
        }
        assert!((q.source_view.zoom - 1.25).abs() < 0.001);
        q.zoom_at(0, anchor);
        q.page = Page::Pairs;
        let line = |s: &str| Line {
            text: s.into(),
            score: 1.,
            keep: false,
            x: 0.,
            y: 0.,
            w: 100.,
            h: 24.,
        };
        q.source = vec![line("Work files"), line("Save changes"), line("1234")];
        q.translated = vec![line("工作文件"), line("保存更改"), line("1234")];
        q.busy = false;
        q.target = Some(true);
        q.geo = q.layout();
        unsafe {
            save(&mut q, "capture-pairs-isolated.png");
        }
        let b = q.geo.frame;
        q.pairs.pointer(b, 0., b.x + 23., b.y + 26., true);
        q.pairs.pointer(b, 0., b.x + b.w - 30., b.y + 31., false);
        assert_eq!(q.pairs.selected(), "Work files");
        unsafe {
            save(&mut q, "capture-pairs-selection.png");
            assert!(q.geo.frame.h < 285. && q.max_scroll == 0.);
            assert!(!q
                .buttons
                .iter()
                .any(|b| matches!(b.0, Button::Pin | Button::View(Page::Image))));
            assert_eq!(q.selection_only(), "Work files");
        }
        assert!(q.buttons.iter().any(|b| b.0 == Button::CopySelection));
        assert!(!q.buttons.iter().any(|b| b.0 == Button::Copy));
        q.pairs.pointer(b, 0., b.x + b.w - 30., b.y + 64., false);
        assert_eq!(q.pairs.selected(), "Work files\r\n工作文件");
        assert_eq!(unsafe { q.selected() }, "工作文件\n保存更改\n1234");
        q.pairs.all();
        assert_eq!(
            q.pairs.selected(),
            "Work files\r\n工作文件\r\nSave changes\r\n保存更改\r\n1234"
        );
        q.source = vec![line("📌 记号"); 18];
        q.translated = vec![line("Token"); 18];
        q.monitor.right = 380;
        q.monitor.bottom = 425;
        q.geo = q.layout();
        unsafe {
            save(&mut q, "capture-pairs-narrow.png");
        }
        assert!(q.max_scroll > 700. && q.pairs.selected().is_empty());
        assert!(unsafe { q.selection_only() }.is_empty());
        assert!(q.buttons.iter().any(|b| b.0 == Button::Copy));
        let frame = q.geo.frame;
        let edge = frame.y + frame.h + 12.;
        q.pairs
            .pointer(frame, 0., frame.x + 23., frame.y + 26., true);
        for _ in 0..8 {
            assert!(q.advance_selection(frame.x + 30., edge));
        }
        assert!(q.scroll > 20. && q.scroll < 100.);
        assert!(!q.advance_selection(frame.x + 30., frame.mid().1));
        q.pairs.dragging = false;
        assert!(!q.advance_selection(frame.x + 30., edge));
        q.pairs
            .pointer(frame, 0., frame.x + 23., frame.y + 26., true);
        q.pairs.dragging = false;
        q.scroll = 0.;
        let thumb = q.thumb().unwrap();
        assert!(thumb.y >= q.geo.frame.y + 9.);
        q.thumb_grab = Some(0.5);
        q.move_thumb(thumb.mid().1);
        assert!(q.scroll.abs() < 0.01);
        q.move_thumb(q.geo.frame.y + q.geo.frame.h);
        assert_eq!(q.scroll, q.max_scroll);
        let end = q.thumb().unwrap();
        assert!(end.y + end.h <= q.geo.frame.y + q.geo.frame.h - 9.);
        assert!(q.pairs.selected().is_empty());
        assert!(q.geo.dock.y >= q.geo.frame.y + q.geo.frame.h + 9.);
        q.pairs.all();
        let selected = q.pairs.selected();
        let at = q.scroll;
        assert!(q.begin_rail(end.mid().0, frame.y + 5.));
        assert_eq!(q.scroll, 0.);
        assert_eq!(q.pairs.selected(), selected);
        q.move_thumb(frame.y + frame.h);
        q.thumb_grab = None;
        let mut block = line(&"Expanded text ".repeat(30));
        block.y = 0.;
        q.scan.bits = Arc::new(vec![255; q.scan.w * q.scan.h * 4]);
        q.output = q.scan.page(&[block], 16., 620.);
        assert!(q.output.as_ref().unwrap().image.size.h > q.scan.h as i32);
        unsafe {
            q.switch_view(null_mut(), Page::Original);
            q.source_view.zoom = 4.;
            q.source_view.x = 100.;
            q.source_view.y = 75.;
            q.switch_view(null_mut(), Page::Image);
            assert!((q.source_view.x - 100.).abs() < 0.01);
            assert!(q.source_view.y > 75.);
            let previous = q.source_view.y;
            let thumb = q.thumb().unwrap();
            assert!(q.begin_rail(thumb.mid().0, thumb.mid().1));
            assert!((q.source_view.y - previous).abs() < 0.05);
            assert_eq!(q.scroll, at);
            q.switch_view(null_mut(), Page::Pairs);
            assert!(q.thumb_grab.is_none());
            assert_eq!(q.scroll, at);
            assert_eq!(q.pairs.selected(), selected);
            q.switch_view(null_mut(), Page::Original);
            assert_eq!(q.source_view.zoom, 4.);
            assert!((q.source_view.y - 75.).abs() < 0.01);
        }
        q.reset_reading();
        assert_eq!(q.source_view.zoom, 1.);
        assert_eq!(q.scroll, 0.);
        assert!(q.pairs.selected().is_empty());
    }
    unsafe {
        CoUninitialize();
    }
}
#[test]
fn direct_translation_can_return_to_the_editable_text_without_a_second_scan() {
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let w = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_LAYERED,
                wide("STATIC").as_ptr(),
                null(),
                WS_POPUP | WS_CLIPCHILDREN,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            let mut q = Review::new(
                null_mut(),
                "local".into(),
                None,
                source(),
                true,
                false,
                Service::default(),
                work(),
                1.,
            );
            assert!(!w.is_null() && q.attach(w));
            let original = "明日の会議を確認してください";
            q.accept(
                w,
                Update::Scan {
                    original: original.into(),
                    regions: vec![],
                    translated: None,
                    problem: None,
                },
            );
            assert_eq!(q.page, Page::Text);
            assert!(!q.overlay && !q.busy && !q.service.pending());
            assert_eq!(GetWindowLongW(w, GWL_EXSTYLE) as u32 & WS_EX_LAYERED, 0);
            assert_eq!(q.selected(), original);
            save(&mut q, "ocr-language-choice.png");
            assert!(q.buttons.iter().any(|v| v.0 == Button::Translate));
            let input = q.input;
            q.page = Page::Image;
            q.busy = true;
            q.accept(
                w,
                Update::Scan {
                    original: "M".repeat(5001),
                    regions: vec![],
                    translated: None,
                    problem: None,
                },
            );
            assert_eq!(q.page, Page::Text);
            assert_eq!(q.input, input);
            assert_eq!(q.selected().len(), 5001);
            assert!(!q.feedback.is_empty());
            DestroyWindow(w);
        }
        CoUninitialize();
    }
}
#[test]
fn tall_ocr_starts_legibly_and_can_still_fit_the_whole_capture() {
    let scan = Scan {
        x: 0,
        y: 0,
        w: 540,
        h: 2240,
        bits: Arc::new(vec![255; 540 * 2240 * 4]),
    };
    let mut q = Review::new(
        null_mut(),
        "local".into(),
        None,
        scan,
        false,
        false,
        Service::default(),
        work(),
        1.,
    );
    let b = q.geo.source;
    let initial = q.image_bounds(1.);
    assert!(initial.h > b.h && initial.w > b.w * 0.85);
    assert_eq!(initial.y, b.y);
    let thumb = q.thumb().unwrap();
    let x = thumb.mid().0;
    assert!(!q.begin_rail(x - 19., thumb.mid().1));
    assert!(q.begin_rail(x, thumb.mid().1));
    q.move_thumb(b.y + b.h + 50.);
    assert_eq!(q.source_view.y, initial.h - b.h);
    assert_eq!(q.scroll, 0.);
    q.thumb_grab = None;
    assert!(q.begin_rail(x, b.y + 4.));
    assert_eq!(q.source_view.y, 0.);
    q.thumb_grab = None;
    q.source_view.src = Some((Point { x: 110, y: 150 }, 0., 0.));
    q.pan_image(Point { x: 110, y: 78 });
    assert_eq!(q.source_view.y, 72.);
    q.zoom_at(0, b.mid());
    assert!(q.thumb().is_none());
    assert!((q.image_bounds(q.source_view.zoom).h - b.h).abs() < 0.1);
}
#[test]
fn selected_text_only_reaches_quick_todo_and_favorites() {
    let root = std::env::temp_dir().join(format!("mori-ocr-ui-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            super::super::super::tests::receipt(host);
            let device = host.app.borrow().book.current.clone();
            let mut q = Review::new(
                null_mut(),
                device,
                None,
                source(),
                false,
                false,
                Service::default(),
                work(),
                1.,
            );
            let w = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                wide("STATIC").as_ptr(),
                null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            assert!(!w.is_null() && q.attach(w));
            let text = "Project notes\nPlease open the document.\nReview options";
            q.accept(
                w,
                Update::Scan {
                    original: text.into(),
                    translated: None,
                    regions: vec![],
                    problem: None,
                },
            );
            assert!(q.rich.is_some());
            assert!(q.has_break);
            let line_y = |at| {
                let mut at_pt: POINT = zeroed();
                SendMessageW(q.input, WM_USER + 38, &mut at_pt as *mut POINT as usize, at);
                at_pt.y
            };
            let delta = line_y(14) - line_y(0);
            assert!((23..=25).contains(&delta), "OCR line height {delta}");
            save(&mut q, "capture-ocr-isolated.png");
            assert!(q.geo.h <= 450 && q.geo.edit.h > 150.);
            assert_eq!(q.geo.source.y, q.geo.edit.y);
            let before = q.monitor;
            q.monitor.right = 392;
            q.monitor.bottom = 360;
            q.place(w);
            save(&mut q, "capture-ocr-small.png");
            assert!(q.geo.source.h > 62. && q.geo.edit_interior().h >= 54.);
            assert!(q.buttons.iter().any(|v| v.0 == Button::Favorite));
            q.monitor = before;
            q.place(w);
            q.set_text("任务📌\n保留第2段");
            let pos = "任务📌\n".encode_utf16().count();
            SendMessageW(q.input, EM_SETSEL, pos, pos as isize + 2);
            assert_eq!(q.selected(), "保留");
            assert_eq!(q.selection_only(), "保留");
            SendMessageW(q.input, EM_SETSEL, 0, 0);
            assert!(q.selection_only().is_empty());
            q.set_text(text);
            q.merge_lines(w);
            assert_eq!(
                q.selected(),
                "Project notes Please open the document. Review options"
            );
            q.merge_lines(w);
            assert_eq!(q.selected().replace("\r\n", "\n"), text);
            SendMessageW(q.input, EM_SETSEL, 0, 7);
            let control = q.input;
            host.screen.review.set(w);
            VIEWS.with_borrow_mut(|v| v.insert(w, Surface::Read(Box::new(q))));
            host.surface_command(w, PART);
            clip::TEST_COPY.with(|copy| assert_eq!(copy.borrow().as_str(), "Project"));
            assert_eq!(host.screen.review.get(), w);
            host.surface_command(w, FAVORITE);
            super::super::super::tests::receipt(host);
            let mut library = library::Library::new(root.clone());
            let saved = library
                .execute(
                    &root,
                    library::Request {
                        page: PageTarget::Favorites,
                        token: 1,
                        op: library::Op::Open,
                    },
                )
                .result
                .unwrap()
                .unwrap();
            assert_eq!(saved.rows.len(), 1);
            assert_eq!(&*saved.rows[0].body, "Project");
            host.surface_command(w, TODO);
            assert_eq!(host.pending_quick_title().as_deref(), Some("Project"));
            host.quick_task.dismiss();
            host.screen.review.set(null_mut());
            VIEWS.with_borrow_mut(|v| {
                v.remove(&w);
            });
            assert_eq!(IsWindow(control), 0);
            DestroyWindow(w);
        }
        CoUninitialize();
    }
    std::fs::remove_dir_all(root).unwrap();
}
#[test]
fn screenshot_download_has_no_implicit_upload() {
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let mut q = Review::new(
                null_mut(),
                "local".into(),
                None,
                source(),
                true,
                false,
                Service::default(),
                work(),
                1.,
            );
            q.original = "Please open the document.".into();
            q.target = Some(true);
            q.busy = false;
            q.pack_needed = true;
            q.error = crate::translation::MISSING.into();
            q.geo = q.layout();
            save(&mut q, "capture-install.png");
            for action in [
                Button::Model,
                Button::Service,
                Button::License,
                Button::Recognized,
                Button::Back,
            ] {
                assert_eq!(q.buttons.iter().filter(|v| v.0 == action).count(), 1);
            }
            assert_eq!(q.provider, 0);
            assert!(!q.service.pending() && q.download.is_none());
            q.pack_needed = false;
            q.unsupported = true;
            q.error = "本地暂不支持此语种".into();
            q.geo = q.layout();
            save(&mut q, "capture-language.png");
            assert!(q.buttons.iter().any(|v| v.0 == Button::Service));
            assert!(q.buttons.iter().any(|v| v.0 == Button::Recognized));
            assert!(!q
                .buttons
                .iter()
                .any(|v| matches!(v.0, Button::Model | Button::Retry | Button::License)));
            assert_eq!(q.provider, 0);
            assert!(!q.service.pending() && q.download.is_none());
        }
        CoUninitialize();
    }
}
