use super::*;
use files::Button as B;
#[test]
fn visible_file_names_keep_versions_without_splitting_characters() {
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
    }
    {
        let mut canvas = Canvas::new(640, 300, 1., &font_root()).unwrap();
        let widths = [
            ("Mori_20261224_153415_091.jpg", "153415_091.jpg", 126.),
            (
                "十二月客户资料集和合同交接报告-v12.3.docx",
                "-v12.3.docx",
                151.,
            ),
            ("contract-archive-review-publish.tar.gz", ".tar.gz", 123.),
            ("长名称👩‍💻👩‍💻项目验收报告-v2.zip", "-v2.zip", 167.),
        ];
        for (name, tail, width) in widths {
            let display = canvas.fit_name(name, width, 14., 500, 1);
            assert!(
                display.ends_with(tail) && display.contains('…'),
                "{display}"
            );
            assert!(!display.replace("👩‍💻", "").contains(['👩', '💻', '\u{200d}']));
            assert!(canvas.measure(&display, 14., 500) <= width);
            assert_eq!(canvas.fit_name(name, 600., 14., 500, 1), name)
        }
    }
    unsafe { CoUninitialize() }
}
#[test]
fn connected_file_list_keeps_dates_targets_and_interruptible_office_clicks() {
    let root = std::env::temp_dir().join(format!("mori-file-list-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let h = &*win.0;
            receipt(h);
            {
                let mut a = h.app.borrow_mut();
                a.motion = false;
                a.theme = Theme::Light;
                a.link_allowed = true;
                a.request(Command::Start(std::net::Ipv4Addr::LOCALHOST));
            }
            receipt(h);
            click(h, Action::Page(Page::Devices));
            {
                let mut a = h.app.borrow_mut();
                a.peer.as_ref().unwrap().sample_device();
                a.book.current = super::super::super::migration::LEGACY.into();
                let id = a.book.current.clone();
                a.book.devices.push(devices::Device {
                    id,
                    name: "工作手机".into(),
                    archived: false,
                    phone_identity: None,
                });
                a.transfers.as_ref().unwrap().seed_inbox();
            }
            frame(h, 1120, 750, "desktop-files.png");
            let has = |btn| {
                h.app
                    .borrow()
                    .controls
                    .areas
                    .iter()
                    .any(|v| v.0 == Action::Files(btn))
            };
            assert!(has(B::Row(1)) && has(B::Row(6)));
            let interval = Duration::from_millis(300);
            {
                let mut a = h.app.borrow_mut();
                assert_eq!(a.transfer_enter(1), Some(B::Preview(1)));
                assert_eq!(a.transfer_click(6, 22., 11., interval), Some(B::Open(6)));
                assert_eq!(a.transfer_enter(4), Some(B::Open(4)));
                assert!(a.transfer_click(4, 22., 11., interval).is_none());
                assert_eq!(a.transfer_click(4, 22., 12., interval), Some(B::Open(4)));
                assert!(a.finish_transfer_click().is_none());
                assert!(a.transfer_click(4, 22., 11., interval).is_none());
                a.file_view.cancel_tap(); // crossed the drag threshold
                assert!(a.finish_transfer_click().is_none());
                assert!(a.transfer_click(4, 22., 11., interval).is_none());
                a.switching = true;
                assert!(a.finish_transfer_click().is_none());
                a.switching = false;
                assert!(a.transfer_click(4, 22., 11., interval).is_none());
                a.controls.hot = Some(Action::Files(B::Row(4)));
            }
            frame(h, 1120, 750, "desktop-files-hover.png");
            assert!(!has(B::Preview(4)) && has(B::Menu(4)));
            click(h, Action::Files(B::Menu(4)));
            let choices = || {
                let a = h.app.borrow();
                let panel = a.panel.as_ref().unwrap();
                (0..12)
                    .map(|i| panel.choice_name(i))
                    .take_while(|s| !s.is_empty())
                    .collect::<Vec<_>>()
            };
            assert_eq!(choices(), ["另存为", "删除"]);
            frame(h, 1120, 750, "transfer-menu.png");
            let pos = h.app.borrow().panel.as_ref().unwrap().anchor.unwrap().mid();
            h.message(WM_RBUTTONUP, 0, 0);
            if let Some(panel) = h.app.borrow().panel.as_ref() {
                assert_eq!(panel.anchor.unwrap().mid(), pos);
            }
            h.message(WM_ACTIVATE, WA_INACTIVE as usize, 0);
            assert!(h.app.borrow().panel.is_none());
            assert!(h.paint());
            h.app.borrow_mut().controls.focus = Some(Action::Files(B::Row(4)));
            assert!(h.key(VK_APPS, false));
            assert_eq!(choices(), ["另存为", "删除"]);
            option(h, "删除");
            assert!(h
                .app
                .borrow()
                .panel
                .as_ref()
                .unwrap()
                .description
                .as_deref()
                .unwrap()
                .contains("季度报表.xlsx"));
            assert!(h
                .app
                .borrow()
                .panel
                .as_ref()
                .unwrap()
                .title
                .contains("电脑"));
            frame(h, 548, 486, "inbox-recycle.png");
            option(h, "取消");
            assert!(h.paint());
            SetWindowTextW(h.edit, wide("说明").as_ptr());
            h.read_input();
            assert!(h.app.borrow_mut().finish_transfer_click().is_none());
            assert!(h.paint());
            assert!(has(B::Row(3)) && !has(B::Row(4)));
            assert!(h.app.borrow().transfer_enter(4).is_none());
            frame(h, 1120, 750, "desktop-files-filtered.png");
            click(h, Action::Files(B::Options));
            option(h, "图片");
            frame(h, 540, 472, "file-scope-empty.png");
            assert!(has(B::ClearType) && has(B::Options) && has(B::Clear));
            assert!(!has(B::Row(3)));
            click(h, Action::Files(B::ClearType));
            assert_eq!(h.app.borrow().file_view.query, "说明");
            assert!(h.paint() && has(B::Row(3)));
            assert!(h.key(VK_ESCAPE, true));
            assert!(h.app.borrow().file_view.query.is_empty());
            frame(h, 540, 472, "file-search-cleared.png");
            assert!(has(B::Search) && !has(B::Clear) && !has(B::ClearType));
            assert!(h.key(VK_ESCAPE, true));
            assert!(!h.app.borrow().file_view.search);
            SetWindowTextW(h.edit, wide("说明").as_ptr());
            h.read_input();
            h.select(Action::Files(B::Scope(2)));
            assert!(h.app.borrow().file_view.query.is_empty());
            h.select(Action::Files(B::Scope(1)));
            assert_eq!(h.app.borrow().file_view.query, "说明");
            assert!(h.paint() && has(B::Row(3)) && !has(B::Row(4)));
            click(h, Action::Files(B::Clear));
            click(h, Action::Files(B::Grid));
            frame(h, 1120, 750, "desktop-files-grid.png");
            click(h, Action::Files(B::Grid));
            click(h, Action::Files(B::Row(6)));
            assert!(h.app.borrow().panel.is_none());
            h.message(WM_TIMER, FILE_TAP, 0);
            assert!(h.app.borrow().preview.is_none());
            assert!(h.paint() && has(B::Forget(6, 6)) && !has(B::Menu(6)));
            click(h, Action::Files(B::Forget(6, 6)));
            assert!(h
                .app
                .borrow()
                .panel
                .as_ref()
                .unwrap()
                .description
                .as_ref()
                .is_some_and(|s| s.contains("接收位置找不到")));
            option(h, "取消");
            {
                let mut a = h.app.borrow_mut();
                assert!(a.transfer_click(4, 22., 11., interval).is_none());
                a.transfers.as_ref().unwrap().seed_collision();
                // A new file can be committed before WM_PAINT updates the rows.
                assert_eq!(a.finish_transfer_click(), Some(B::Preview(4)));
                assert_eq!(a.transfer_enter(77), None);
            }
            assert!(h.paint());
            assert_eq!(h.app.borrow().transfer_enter(77), Some(B::Open(77)));
            h.app
                .borrow()
                .transfers
                .as_ref()
                .unwrap()
                .incomplete_inbox();
            frame(h, 1120, 750, "inbox-incomplete.png");
            assert!(has(B::Cancel(77, 77)) && !has(B::Menu(77)));
            assert!(has(B::Forget(1, 1)) && !has(B::Menu(1)));
            assert_eq!(
                h.app.borrow_mut().transfer_click(1, 22., 11., interval),
                Some(B::Details(1))
            );
            click(h, Action::Files(B::Forget(1, 1)));
            assert!(h
                .app
                .borrow()
                .panel
                .as_ref()
                .unwrap()
                .description
                .as_ref()
                .unwrap()
                .contains("保留原文件"));
            option(h, "取消");
            h.message(WM_WTSSESSION_CHANGE, 7, 0);
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn transfer_queue_shows_status_details_and_clear_scope() {
    let root = std::env::temp_dir().join(format!("mori-file-panel-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let window = create(root.clone()).unwrap();
            let host = &*window.0;
            receipt(host);
            let version = host
                .app
                .borrow()
                .transfers
                .as_ref()
                .unwrap()
                .seed_activity();
            host.app.borrow_mut().motion = false;
            host.app.borrow_mut().theme = Theme::Light;
            click(host, Action::Page(Page::Devices));
            host.app.borrow_mut().file_action(B::Scope(2));
            frame(host, 1120, 750, "transfer-unpaired.png");
            {
                let mut app = host.app.borrow_mut();
                assert_eq!(
                    app.controls
                        .areas
                        .iter()
                        .filter(|v| v.0 == Action::Connect)
                        .count(),
                    1
                );
                assert!(!app.controls.areas.iter().any(|v| matches!(
                    v.0,
                    Action::Files(B::Pick | B::Retry(..) | B::RetryVisible(_))
                )));
                app.paired = true;
                app.link_allowed = false;
                app.queue_files(vec![root.join("ignored.txt")]);
                assert!(
                    app.intent.is_none() && !app.busy && !app.link_allowed && app.error.is_some()
                );
                app.error = None;
            }
            frame(host, 452, 496, "transfer-paused.png");
            {
                let mut app = host.app.borrow_mut();
                assert!(app.controls.areas.iter().any(|v| v.0 == Action::Connect));
                app.link_allowed = true;
                app.file_action(B::Pick);
                let Some(Intent::Pick { then, .. }) = app.intent.take() else {
                    panic!("offline queuing needs the selected phone")
                };
                app.link_allowed = false;
                then(&mut app, vec![root.join("late.txt")]);
                assert!(app.error.is_some() && !app.busy);
                app.error = None;
                app.link_allowed = true;
            }
            let f = Action::Files;
            frame(host, 1120, 750, "desktop-outbox-summary.png");
            click(host, f(B::Queue));
            frame(host, 1120, 750, "desktop-outbox-queue.png");
            {
                let app = host.app.borrow();
                let hits = &app.controls.areas;
                assert_eq!(
                    hits.iter()
                        .filter(|entry| entry.0 == f(B::Retry(3, 3)))
                        .count(),
                    1
                );
                assert!(!hits.iter().any(|entry| matches!(
                    entry.0,
                    Action::Files(B::Row(_) | B::Queue | B::Grid | B::RetryVisible(_))
                )));
            }
            frame(host, 452, 496, "narrow-outbox-queue.png");
            assert!(host.app.borrow().controls.max_scroll > 0.);
            click(host, f(B::Details(1)));
            frame(host, 1120, 750, "desktop-outbox-detail.png");
            assert!(host.app.borrow().file_view.expanded_queue());
            assert_eq!(
                host.app
                    .borrow()
                    .controls
                    .areas
                    .iter()
                    .filter(|a| a.0 == f(B::Cancel(1, 1)))
                    .count(),
                1
            );
            SetWindowTextW(host.edit, wide("没有这一项").as_ptr());
            host.read_input();
            assert!(host.paint());
            assert!(host.app.borrow().file_view.expanded_queue());
            assert!(host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .all(|(a, _)| !matches!(
                    a,
                    Action::Files(B::Row(_) | B::Retry(..) | B::Cancel(..))
                )));
            click(host, f(B::Clear));
            assert!(host.app.borrow().file_view.expanded_queue());
            click(host, f(B::CloseQueue));
            click(host, f(B::Grid));
            frame(host, 460, 624, "outbox-grid.png");
            click(host, f(B::Grid));
            click(host, f(B::ClearFinished(version)));
            frame(host, 1120, 750, "desktop-outbox-clean.png");
            assert!(host
                .app
                .borrow()
                .panel
                .as_ref()
                .unwrap()
                .title
                .contains("1 条发送记录"));
            option(host, "取消");
            SetWindowTextW(host.edit, wide("项目说明").as_ptr());
            host.read_input();
            assert!(host.paint());
            let app = host.app.borrow();
            assert!(!app
                .controls
                .areas
                .iter()
                .any(|(a, _)| matches!(a, Action::Files(B::ClearFinished(_)))));
            assert!(app
                .controls
                .areas
                .iter()
                .any(|(a, _)| *a == f(B::Retry(3, 3))));
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap()
}
