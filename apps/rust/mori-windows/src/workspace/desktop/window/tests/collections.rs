use super::*;
use mori_workspace::history::Kind;
use parity::{row, set_records};
use records::Button as B;

#[test]
fn clearing_a_search_returns_to_the_row_above_the_fold_even_with_new_arrivals() {
    let root = std::env::temp_dir().join(format!("mori-return-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let h = &*win.0;
            receipt(h);
            let now = planner::now();
            let rows = |first: i64| library::View {
                rows: (first..80)
                    .map(|n| {
                        row(
                            &format!("id{n}"),
                            &format!("工作记录 {n}"),
                            &format!("项目说明 {n}"),
                            Kind::Text,
                            now - n,
                        )
                    })
                    .collect(),
                ..Default::default()
            };
            for page in [Page::Clipboard, Page::Favorites] {
                click(h, Action::Page(page));
                receipt(h);
                set_records(h, rows(0));
                assert!(h.paint());
                h.app.borrow_mut().records.scroll = 550.;
                assert!(h.paint());
                let read = || {
                    h.app
                        .borrow()
                        .controls
                        .areas
                        .iter()
                        .find_map(|(a, r)| match a {
                            Action::Record(B::Copy(i)) if r.h >= 30. => Some((*i, r.y)),
                            _ => None,
                        })
                        .unwrap()
                };
                let (i, y) = read();
                SetWindowTextW(h.edit, wide("项目说明 77").as_ptr());
                h.read_input();
                assert!(h.paint());
                set_records(h, rows(-1));
                assert!(h.paint());
                click(h, Action::Record(B::Clear));
                assert!(h.paint());
                let (next, at) = read();
                assert_eq!(next, i + 1, "{page:?}");
                assert!((at - y).abs() < 1., "{page:?} {y} -> {at}");
            }
        }
        CoUninitialize();
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn background_clip_updates_keep_only_the_original_gesture_and_menu() {
    let root = std::env::temp_dir().join(format!("mori-clip-target-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            click(host, Action::Page(Page::Clipboard));
            receipt(host);
            let now = planner::now();
            let entries = |count: usize, stamp: i64| {
                let mut rows = (0..count)
                    .map(|n| row(&format!("new-{n}"), "", "新到的记录", Kind::Text, now + 1))
                    .collect::<Vec<_>>();
                rows.push(row("kept", "", "原来选中的正文", Kind::Text, now));
                library::View {
                    rows,
                    versions: [("kept".into(), [stamp, 3])].into(),
                    ..Default::default()
                }
            };
            set_records(host, entries(0, 1));
            let mut a = host.app.borrow_mut();
            a.controls.down = Some(Action::Record(B::Copy(0)));
            a.controls.focus = Some(Action::Record(B::Delete(0)));
            assert!(!a.apply_worker_reply(Ok(Reply::PeerHistory(entries(1, 1)))));
            assert_eq!(a.controls.down, Some(Action::Record(B::Copy(1))));
            assert_eq!(a.controls.focus, Some(Action::Record(B::Delete(1))));
            a.activate(Action::Record(B::More(1)));
            assert!(!a.apply_worker_reply(Ok(Reply::PeerHistory(entries(2, 1)))));
            let n = a.panel.as_ref().unwrap().entry_index("查看全文");
            a.activate(Action::Choice(n));
            assert_eq!(a.panel.as_ref().unwrap().text.as_deref(), Some("原来选中的正文"));
            a.panel = None;
            a.activate(Action::Record(B::More(2)));
            assert!(a.apply_worker_reply(Ok(Reply::PeerHistory(entries(2, 2)))));
            assert!(a.panel.is_none());
            a.controls.down = Some(Action::Record(B::Delete(2)));
            a.apply_worker_reply(Ok(Reply::PeerHistory(entries(2, 3))));
            assert!(a.controls.down.is_none());
            a.read_text("正文".into());
            a.activate(Action::Record(B::Expand(2)));
            drop(a);
            assert!(host.key(VK_ESCAPE, false));
            assert_eq!(host.app.borrow().editor_text(), "正文");
            {
                let mut app = host.app.borrow_mut();
                app.defer_clips(vec!["kept".into()]);
                assert_eq!(app.sync_scope(), mori_workspace::deletion::Scope::Local);
            }
            host.intent();
            frame(host, 680, 470, "clip-undo-grace.png");
            let mut app = host.app.borrow_mut();
            app.controls.down = Some(Action::Record(B::Undo));
            let late = Instant::now() + Duration::from_secs(6);
            assert!(app.commit_removals(late, host.privacy.clone()).is_some());
            app.controls.down = None;
            drop(app);
            host.select(Action::Record(B::Undo));
            assert!(host
                .app
                .borrow_mut()
                .commit_removals(late, host.privacy.clone())
                .is_none());
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn favorite_copy_keeps_input_live_and_dismissal_guards_only_edits() {
    let root = std::env::temp_dir().join(format!("mori-favorite-live-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            click(host, Action::Page(Page::Favorites));
            receipt(host);
            click(host, Action::Record(B::New));
            click(host, Action::Record(B::Cancel));
            assert!(host.app.borrow().panel.is_none());
            click(host, Action::Record(B::New));
            SetWindowTextW(host.edit, wide("工作笔记").as_ptr());
            host.read_input();
            assert!(host.key(VK_ESCAPE, true));
            assert!(host.app.borrow().panel.is_some());
            option(host, "取消");
            assert_eq!(host.app.borrow().editor_text(), "工作笔记");
            click(host, Action::Record(B::Save));
            receipt(host);
            click(host, Action::Record(B::Copy(0)));
            assert!(!host.app.borrow().records.saving);
            click(host, Action::Record(B::Edit(0)));
            SetWindowTextW(host.edit, wide("继续补充").as_ptr());
            host.read_input();
            receipt(host);
            assert_eq!(host.app.borrow().editor_text(), "继续补充");
            click(host, Action::Record(B::Cancel));
            option(host, "放弃更改");
            assert!(!host.app.borrow().editing_fav());
            click(host, Action::Record(B::Shelf(2)));
            click(host, Action::Record(B::Edit(0)));
            assert_eq!(host.app.borrow().editor_text(), "工作笔记");
            click(host, Action::Record(B::Cancel));
            assert!(host.app.borrow().panel.is_none());
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn expanded_search_jumps_to_late_hit_and_uses_only_an_actual_selection() {
    use windows_sys::Win32::UI::Controls::EM_GETFIRSTVISIBLELINE;
    let root = std::env::temp_dir().join(format!("mori-clip-window-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let h = &*win.0;
            receipt(h);
            click(h, Action::Page(Page::Clipboard));
            receipt(h);
            let needle = "周五确认交付 📋";
            let body = format!("{}\r\n{needle}\n下一个段落", "一行记录😀\n".repeat(5200));
            set_records(
                h,
                library::View {
                    rows: vec![row("target", "", &body, Kind::Text, planner::now())],
                    ..Default::default()
                },
            );
            SetWindowTextW(h.edit, wide("确认交付").as_ptr());
            h.read_input();
            click(h, Action::Record(B::Expand(0)));
            assert!(h.paint());
            let window = h.excerpt.window.get();
            assert!(!window.is_null());
            let mut value = vec![0u16; GetWindowTextLengthW(window) as usize + 1];
            let amount = GetWindowTextW(window, value.as_mut_ptr(), value.len() as i32) as usize;
            let content = String::from_utf16(&value[..amount]).unwrap();
            let start = content[..content.find(needle).unwrap()]
                .encode_utf16()
                .count();
            assert!(SendMessageW(window, EM_GETFIRSTVISIBLELINE, 0, 0) > 10);
            SendMessageW(
                window,
                EM_SETSEL,
                start,
                (start + needle.encode_utf16().count()) as isize,
            );
            assert!(h.paint());
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap()
}

#[test]
fn clipboard_search_shows_the_matching_passage_but_copies_the_original() {
    let root = std::env::temp_dir().join(format!("mori-clip-summary-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            host.app.borrow_mut().theme = Theme::Light;
            click(host, Action::Page(Page::Clipboard));
            receipt(host);
            let now = planner::now();
            let body = format!(
                "先核对抬头\r\n{}\r\n交付计划需周五前复核，项目代号 Spring。",
                "普通备注".repeat(120)
            );
            set_records(
                host,
                library::View {
                    rows: vec![
                        row(
                            "a",
                            "",
                            "项目代号 Spring 的复核结果已发送。",
                            Kind::Text,
                            now,
                        ),
                        row("b", "", &body, Kind::Text, now - 3600000),
                        row("c", "", "其他复核记录", Kind::Text, now - 7200000),
                        row(
                            "d",
                            "",
                            &format!(
                                "Spring 客户交付验收文件 {} 今天需要复核。",
                                "备份内容 ".repeat(80)
                            ),
                            Kind::Text,
                            now - 7500000,
                        ),
                    ],
                    ..Default::default()
                },
            );
            for (query, count) in [
                ("复核", 4),
                ("复核 sp", 3),
                ("复核 sy", 0),
                ("复核 s", 3),
                ("复核 spring", 3),
            ] {
                SetWindowTextW(host.edit, wide(query).as_ptr());
                host.read_input();
                assert!(host.paint());
                let a = host.app.borrow();
                let n = a
                    .controls
                    .areas
                    .iter()
                    .filter(|(action, _)| matches!(action, Action::Record(B::Copy(_))))
                    .count();
                assert_eq!(n, count, "query={query}");
            }
            frame(host, 720, 490, "clip-search-context.png");
            host.app.borrow_mut().theme = Theme::Dark;
            frame(host, 500, 460, "clip-search-dark.png");
            // The compact layout gives two more action widths to the text.
            // Move the missing actions into this item's overflow, not both.
            {
                let mut a = host.app.borrow_mut();
                let visible = |key| {
                    a.controls
                        .areas
                        .iter()
                        .any(|(act, _)| *act == Action::Record(key))
                };
                assert!(
                    visible(B::Collect(1))
                        && visible(B::More(1))
                        && !visible(B::Delete(1))
                        && !visible(B::Pin(1))
                );
                a.activate(Action::Record(B::More(1)));
                let p = a.panel.as_ref().unwrap();
                let labels = (0..9).map(|i| p.choice_name(i)).collect::<Vec<_>>();
                assert!(labels.iter().any(|s| s == "置顶") && labels.iter().any(|s| s == "删除"));
                assert!(!labels.iter().any(|s| s == "查看全文"));
                a.activate(Action::ClosePanel);
            }
            assert!(host.paint());
            assert!(!host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .any(|v| v.0 == Action::Record(B::Copy(2))));
            click(host, Action::Record(B::Copy(1)));
            clip::TEST_COPY.with(|v| assert_eq!(*v.borrow(), body));
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn collection_preferences_and_category_color_roundtrip() {
    let root = std::env::temp_dir().join(format!("mori-collections-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            host.app.borrow_mut().theme = Theme::Light;
            click(host, Action::Page(Page::Clipboard));
            receipt(host);
            let now = planner::now();
            set_records(
                host,
                library::View {
                    rows: vec![
                        row(
                            "n",
                            "",
                            "会议记录：下周三之前完成双端页面复查。",
                            Kind::Text,
                            now,
                        ),
                        row(
                            "c",
                            "",
                            "const greeting = \"你好，Mori\";\nprint(greeting);",
                            Kind::Code,
                            now - 60000,
                        ),
                        row(
                            "l",
                            "",
                            "https://example.com/review",
                            Kind::Link,
                            now - 120000,
                        ),
                    ],
                    hidden: vec![("hidden".into(), "敏感记录".into(), now - 180000)],
                    recording: true,
                    history_bytes: 12288,
                    ..Default::default()
                },
            );
            click(host, Action::Tools);
            frame(host, 1120, 750, "desktop-clip-options.png");
            option(host, "记录设置");
            frame(host, 1120, 750, "desktop-clip-setting.png");
            frame(host, 420, 360, "compact-clip-setting.png");
            click(host, Action::Record(B::Sensitive));
            option(host, "取消");
            click(host, Action::Record(B::ClipSettings));
            click(host, Action::Tools);
            option(host, "清空历史");
            frame(host, 1120, 750, "desktop-clip-clear.png");
            option(host, "取消");
            click(host, Action::Page(Page::Favorites));
            receipt(host);
            click(host, Action::Record(B::AddCategory));
            frame(host, 1120, 750, "desktop-favorite-new-category.png");
            SetWindowTextW(host.edit, wide("客户资料").as_ptr());
            host.read_input();
            option(host, "紫色");
            option(host, "保存");
            receipt(host);
            assert!(host.app.borrow().panel.is_none());
            host.app.borrow_mut().controls.hot = Some(Action::Record(B::Category(0)));
            click(host, Action::Record(B::CategoryEdit(0)));
            assert_eq!(host.app.borrow().editor_text(), "客户资料");
            SetWindowTextW(host.edit, wide("客户交付").as_ptr());
            host.read_input();
            frame(host, 1120, 750, "desktop-favorite-rename.png");
            option(host, "保存");
            receipt(host);
            host.app.borrow_mut().controls.hot = Some(Action::Record(B::Category(0)));
            frame(host, 1120, 750, "desktop-favorite-category-hover.png");
            click(host, Action::Record(B::CategoryRemove(0)));
            option(host, "取消");
        }
        CoUninitialize();
    }
    let mut data = library::Library::new(root.clone());
    let reply = data.execute(
        &root,
        library::Request {
            page: Page::Favorites,
            token: 1,
            op: library::Op::Open,
        },
    );
    let view = reply.result.unwrap().unwrap();
    assert_eq!(view.categories[0].name, "客户交付");
    assert_eq!(view.categories[0].color, 0x8b5cf6);
    fs::remove_dir_all(root).unwrap()
}
