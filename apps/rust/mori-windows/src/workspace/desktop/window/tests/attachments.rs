//! Synthetic files and a hidden native window. The test never launches a file
//! handler or a system picker, and never reads the user's clipboard.
use super::super::super::attachments::Tool;
use super::*;

fn task_image() -> Vec<u8> {
    if let Some(path) = std::env::var_os("MORI_GALLERY_FIXTURE") {
        return fs::read(path).unwrap();
    }
    let mut dib = vec![0u8; 40 + 4 * 32 * 24];
    for (at, n) in [(0, 40u32), (4, 32), (8, 24), (12, 0x200001)] {
        dib[at..at + 4].copy_from_slice(&n.to_le_bytes())
    }
    for p in dib[40..].chunks_exact_mut(4) {
        p.copy_from_slice(&[212, 144, 57, 0])
    }
    photos::dib(&dib).unwrap()
}

pub(super) unsafe fn context(host: &Host, action: Action) {
    assert!(host.paint());
    let b = host
        .app
        .borrow()
        .controls
        .areas
        .iter()
        .find(|entry| entry.0 == action)
        .unwrap()
        .1;
    let scale = GetDpiForWindow(host.hwnd) as f32 / 96.;
    let point =
        (b.mid().0 * scale).round() as isize | (((b.mid().1 * scale).round() as isize) << 16);
    SendMessageW(host.hwnd, WM_RBUTTONUP, 0, point);
}
fn verify_hits(host: &Host, index: usize, count: usize) {
    let app = host.app.borrow();
    let inputs = &app.controls;
    for file in 0..count {
        let cmd = Action::TaskFile(index, file);
        let b = inputs
            .areas
            .iter()
            .find(|entry| entry.0 == cmd)
            .unwrap_or_else(|| panic!("missing {cmd:?}"))
            .1;
        assert_eq!(inputs.pick(b.mid().0, b.mid().1), Some(cmd));
        assert!(b.h >= 25. && b.w >= 27.);
    }
}

#[test]
fn task_pdf_coalesces_wheel_requests_and_keeps_zoomed_pages_in_place() {
    use lopdf::{dictionary, Document, Object};
    let mut d = Document::with_version("1.5");
    let pages = d.new_object_id();
    let font =
        d.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica"});
    let mut children: Vec<Object> = vec![];
    for i in 1..=4 {
        let code=format!("q 0.13 0.35 0.81 rg 20 350 48 4 re f BT /F1 11 Tf 20 320 Td (MORI  /  0{i}) Tj ET 0.08 0.14 0.24 rg BT /F1 19 Tf 20 276 Td (Project review) Tj ET 0.27 0.33 0.45 rg BT /F1 11 Tf 20 236 Td (01    Schedule) Tj 0 -35 Td (02    Scope) Tj 0 -35 Td (03    Budget) Tj ET Q");
        let stream = d.add_object(lopdf::Stream::new(dictionary! {}, code.into_bytes()));
        let pg=d.add_object(dictionary!{"Type"=>"Page","Parent"=>pages,"Contents"=>stream,"Resources"=>dictionary!{"Font"=>dictionary!{"F1"=>font}}});
        children.push(pg.into());
    }
    d.set_object(pages,dictionary!{"Type"=>"Pages","Kids"=>children,"Count"=>4,"MediaBox"=>vec![0.into(),0.into(),275.into(),390.into()]});
    let root_id = d.add_object(dictionary! {"Type"=>"Catalog","Pages"=>pages});
    d.trailer.set("Root", root_id);
    let mut bytes = vec![];
    d.save_to(&mut bytes).unwrap();
    let root = std::env::temp_dir().join(format!("mori-doc-pages-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            assert_eq!(IsWindowVisible(host.hwnd), 0);
            let path = root.join("季度项目复核与交付计划.pdf");
            fs::write(&path, &bytes).unwrap();
            assert!(matches!(
                documents::inspect("季度项目复核与交付计划.pdf", &bytes, 1),
                Ok(documents::Content::Pdf {
                    page: 1,
                    pages: 4,
                    ..
                })
            ));
            host.app.borrow_mut().stage_files(vec![path]);
            receipt(host);
            click(host, Action::Save);
            receipt(host);
            frame(host, 884, 648, "pdf-task-list.png");
            click(host, Action::TaskFile(0, 0));
            await_inspector(host);
            let check = |n| {
                assert_eq!(
                    host.app.borrow().preview.as_ref().unwrap().visible_page(),
                    Some(n)
                )
            };
            let wheel = |delta: i16| {
                SendMessageW(host.hwnd, WM_MOUSEWHEEL, (delta as u16 as usize) << 16, 0);
            };
            check(0);
            wheel(-60);
            check(0);
            wheel(-60);
            wheel(-120);
            wheel(-120);
            await_inspector(host);
            check(3);
            frame(host, 884, 648, "pdf-task-end.png");
            click(host, Action::Preview(inspector::Button::Page(false)));
            await_inspector(host);
            check(2);
            frame(host, 510, 518, "pdf-task-page.png");
            {
                let mut app = host.app.borrow_mut();
                let state = app.preview.as_mut().unwrap();
                let (x, y) = state.picture.area.mid();
                assert!(state.zoom_at(x, y, 3., true));
                assert!(!state.page_wheel(host.hwnd as usize, -120));
                assert!(!state.page_key(host.hwnd as usize, false));
                state.picture.reset(false);
                assert!(state.page_key(host.hwnd as usize, false));
            }
            await_inspector(host);
            check(1);
            wheel(120);
            wheel(-120);
            await_inspector(host);
            check(1);
            click(host, Action::Preview(inspector::Button::Close));
            assert!(host.app.borrow().preview.is_none());
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn task_attachments_are_independent_in_the_list_and_reader() {
    let root = std::env::temp_dir().join(format!("mori-attachments-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            assert_eq!(IsWindowVisible(host.hwnd), 0);
            let fields=[
                ("会议现场.png",task_image()),
                ("交接清单.csv","条目,份数,负责人,备注\r\n设计提案,12,周林,\"核对, 标题\"\r\n记录,4,陈瑜,\"第一行\n第二行\"\r\n".as_bytes().to_vec()),
                ("周会纪要和下周待办安排.txt","确认下周出差时间\n整理周会记录".as_bytes().to_vec()),
                ("十二月付款进度与客户反馈汇总表.xlsx",documents::worksheet_fixture()),
                ("现场踏勘归档记录与交付说明.md",b"# Hand-off\n".to_vec()),
            ];
            {
                let mut app = host.app.borrow_mut();
                app.motion = false;
                app.theme = Theme::Light;
                for (name, bytes) in &fields {
                    let path = root.join(name);
                    fs::write(&path, bytes).unwrap();
                }
                app.stage_files(fields.iter().map(|(name, _)| root.join(name)).collect());
            }
            receipt(host);
            SetWindowTextW(
                host.edit,
                wide("整理周会纪要并发给同事\r\n核对材料和负责人").as_ptr(),
            );
            host.read_input();
            frame(host, 1120, 750, "desktop-draft-attachments.png");
            let rev = host.app.borrow().draft_files.version;
            let remove = Action::RemoveStaged(rev, 4);
            {
                let a = host.app.borrow();
                assert_eq!(
                    a.controls
                        .areas
                        .iter()
                        .filter(|(action, _)| matches!(action, Action::RemoveStaged(..)))
                        .count(),
                    5
                );
                assert!(a.spoken(remove).contains(fields[4].0));
            }
            frame(host, 420, 360, "short-draft-attachments.png");
            assert!(host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .any(|(a, _)| *a == Action::StagedFiles));
            click(host, remove);
            assert_eq!(host.app.borrow().staged.len(), 4);
            assert!(root.join(fields[4].0).exists());
            host.app
                .borrow_mut()
                .stage_files(vec![root.join(fields[4].0)]);
            receipt(host);
            host.select(remove);
            assert_eq!(host.app.borrow().staged.len(), 5);
            assert!(host.app.borrow().input.ends_with("负责人"));
            // Editing the source after selection must not substitute
            // different bytes into the saved attachment.
            fs::write(root.join(fields[4].0), b"newer local content").unwrap();
            click(host, Action::Save);
            // The receipt has not been dispatched yet. Clearing the old text
            // must not turn the submitted attachments into another draft.
            SetWindowTextW(host.edit, wide("").as_ptr());
            host.read_input();
            assert!(host.app.borrow().draft.is_some());
            receipt(host);
            assert!(host.app.borrow().draft.is_none());
            assert!(host.app.borrow().staged.is_empty());
            host.app.borrow_mut().activate(Action::Save);
            assert!(!host.app.borrow().busy);
            let stored = host.app.borrow().task_files(0)[4].clone();
            assert_eq!(
                fs::read(documents::attachment_paths(&root, &stored.id)[0].clone()).unwrap(),
                fields[4].1
            );
            assert_eq!(
                fs::read(root.join(fields[4].0)).unwrap(),
                b"newer local content"
            );
            fs::write(root.join(fields[4].0), &fields[4].1).unwrap();
            frame(host, 1120, 750, "desktop-task-files.png");
            verify_hits(host, 0, fields.len());
            frame(host, 546, 548, "narrow-task-files.png");
            verify_hits(host, 0, fields.len());
            context(host, Action::TaskFile(0, 2));
            assert_eq!(host.app.borrow().panel.as_ref().unwrap().title, fields[2].0);
            frame(host, 1120, 750, "desktop-task-file-menu.png");
            {
                let a = host.app.borrow();
                let menu = a.panel.as_ref().unwrap();
                assert_eq!(menu.choice_name(0), "另存为");
                assert_eq!(menu.choice_name(1), "删除附件");
                assert!(menu.choice_name(2).is_empty());
            }
            host.select(Action::ClosePanel);
            click(host, Action::TaskFile(0, 2));
            await_inspector(host);
            assert_eq!(
                host.app
                    .borrow()
                    .preview
                    .as_ref()
                    .unwrap()
                    .task_file()
                    .unwrap()
                    .name,
                fields[2].0
            );
            click(host, Action::Preview(inspector::Button::Close));
            click(host, Action::TaskFile(0, 0));
            receipt(host);
            assert!(host
                .app
                .borrow()
                .photos
                .viewer
                .as_ref()
                .unwrap()
                .image
                .is_some());
            frame(host, 1120, 750, "desktop-task-photo.png");
            frame(host, 515, 480, "narrow-task-photo.png");
            click(host, Action::ClosePhoto);
            click(host, Action::TaskFile(0, 1));
            await_inspector(host);
            frame(host, 1120, 750, "desktop-task-csv.png");
            frame(host, 515, 480, "narrow-task-csv.png");
            let current = host
                .app
                .borrow()
                .preview
                .as_ref()
                .unwrap()
                .task_file()
                .unwrap()
                .clone();
            assert_eq!(current.name, fields[1].0);
            click(host, Action::TaskReader(Tool::Delete));
            frame(host, 1120, 750, "desktop-task-file-delete.png");
            option(host, "取消");
            assert!(host.app.borrow().preview.is_some());
            click(host, Action::TaskReader(Tool::Delete));
            option(host, "删除附件");
            receipt(host);
            let app = host.app.borrow();
            assert!(app.preview.is_none() && app.photos.viewer.is_none());
            assert_eq!(app.items.len(), 1);
            assert_eq!(app.task_files(0).len(), fields.len() - 1);
            assert!(!app.plan.current_file(&current));
            assert!(!documents::attachment_paths(&root, &current.id)[0].exists());
            for (name, bytes) in &fields {
                assert_eq!(fs::read(root.join(name)).unwrap(), *bytes)
            }
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn screenshot_task_is_readable_immediately_and_copies_the_picture_not_the_placeholder() {
    let root = std::env::temp_dir().join(format!("mori-screen-todo-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            let bytes = task_image();
            let file = root.join("截图.png");
            fs::write(&file, &bytes).unwrap();
            {
                let mut a = host.app.borrow_mut();
                a.motion = false;
                a.stage_files(vec![file]);
            }
            receipt(host);
            click(host, Action::Save);
            receipt(host);
            frame(host, 960, 620, "task-image-only.png");
            frame(host, 450, 474, "task-image-compact.png");
            {
                let mut app = host.app.borrow_mut();
                let hit = app
                    .controls
                    .areas
                    .iter()
                    .find(|v| v.0 == Action::TaskFile(0, 0))
                    .unwrap()
                    .1;
                assert!(hit.w >= 120. && hit.h >= 60., "unreadable image {hit:?}");
                assert_eq!(
                    app.controls.pick(hit.mid().0, hit.mid().1),
                    Some(Action::TaskFile(0, 0))
                );
                assert_eq!(app.spoken(Action::TaskCopy(0)), "复制图片");
                app.copy_task(0);
                assert!(app.intent.is_none());
            }
            // Inspect the payload before the OS clipboard ever sees it.
            let deadline = Instant::now() + Duration::from_secs(4);
            let mut msg = zeroed();
            while PeekMessageW(&mut msg, host.hwnd, READY, READY, PM_REMOVE) == 0 {
                assert!(Instant::now() < deadline);
                std::thread::yield_now();
            }
            {
                let mut a = host.app.borrow_mut();
                a.receive();
                let Some(Intent::CopyTaskImage(request, image)) = a.intent.take() else {
                    panic!("missing image payload")
                };
                assert!(request.current(&a));
                assert_eq!(image.png.as_ref(), Some(&bytes));
                assert!(image.bitmap.is_some());
                let _newer = clip::Write::begin();
                assert!(!request.current(&a));
            }
            assert!(host.paint());
            let point = host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .find(|v| v.0 == Action::TaskFile(0, 0))
                .unwrap()
                .1
                .mid();
            click(host, Action::TaskFile(0, 0));
            frame(host, 660, 498, "task-image-loading.png");
            {
                let mut a = host.app.borrow_mut();
                let viewer = a.photos.viewer.as_mut().unwrap();
                assert!(viewer.image.is_none() && viewer.view.area.w > 10.);
                let (x, y) = viewer.view.area.mid();
                viewer.wheel(x, y, 2., true);
            }
            receipt(host);
            assert!(host.app.borrow().photos.viewer.as_ref().unwrap().view.scale > 1.);
            click(host, Action::ClosePhoto);
            assert!(host.app.borrow().photos.viewer.is_none());
            // No intervening WM_PAINT. Route a new gesture to the list.
            let scale = GetDpiForWindow(host.hwnd) as f32 / 96.;
            let bits =
                (point.0 * scale).round() as isize | (((point.1 * scale).round() as isize) << 16);
            SendMessageW(host.hwnd, WM_LBUTTONDOWN, 1, bits);
            verify_hits(host, 0, 1);
            assert_eq!(
                host.app.borrow().controls.down,
                Some(Action::TaskFile(0, 0))
            );
            SendMessageW(host.hwnd, WM_CANCELMODE, 0, 0);
            assert_ne!(GetCapture(), host.hwnd);
            click(host, Action::Pending);
            assert!(host.app.borrow().pending);
            frame(host, 630, 505, "pending-photo.png");
            {
                let a = host.app.borrow();
                let image = a
                    .controls
                    .areas
                    .iter()
                    .find(|(key, _)| *key == Action::TaskFile(0, 0))
                    .unwrap()
                    .1;
                assert!(image.w >= 120. && image.h >= 60.);
                assert_eq!(
                    a.controls.pick(image.mid().0, image.mid().1),
                    Some(Action::TaskFile(0, 0))
                );
            }
            click(host, Action::TaskFile(0, 0));
            assert!(host.app.borrow().photos.viewer.is_some());
            click(host, Action::ClosePhoto);
            assert!(host.app.borrow().pending);
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn task_attachments_changed_while_confirming_are_preserved() {
    let mut state = serde_json::json!({"rows":[],"clock":1,"labelCatalog":[]});
    planner::register(
        &mut state,
        "task",
        "item",
        serde_json::json!({"content":"合同"}),
        1,
    )
    .unwrap();
    planner::register(
        &mut state,
        "a",
        "attachment",
        serde_json::json!({
            "parent":"task","name":"合同.pdf","size":8,"sha":"aa".repeat(32),"created":1
        }),
        1,
    )
    .unwrap();
    let stale = planner::Plan::read(&state).unwrap().files["task"][0].clone();
    planner::register(
        &mut state,
        "a",
        "attachment",
        serde_json::json!({"sha":"bb".repeat(32)}),
        2,
    )
    .unwrap();
    let before = state.clone();
    assert!(planner::apply(&mut state, planner::Change::RemoveFile(stale), 3).is_err());
    assert_eq!(state, before);
}
