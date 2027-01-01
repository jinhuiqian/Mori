//! Same synthetic tasks and saved entries as the daily Flutter workspace
//! fixture. Operates only on the temporary profile with a hidden host.
use super::*;
use library::{Category, FileEntry, Row, View};
use mori_workspace::history::Kind;
use records::Button as B;

pub(super) fn row(id: &str, title: &str, body: &str, kind: Kind, time: i64) -> Row {
    Row {
        id: id.into(),
        title: title.into(),
        body: body.into(),
        kind,
        pinned: false,
        time,
        last_used: 0,
        uses: 0,
        file: None,
        category: String::new(),
        tags: String::new(),
        language: String::new(),
    }
}
pub(super) fn set_records(host: &Host, view: View) {
    let mut app = host.app.borrow_mut();
    let page = app.route.page;
    let token = app.records.token;
    app.library_reply(library::Notice {
        page,
        token,
        result: Ok(Some(view)),
        saved: false,
        background: false,
    });
    app.controls = Controls::default();
}
fn show(host: &Host, name: &str) {
    for (w, h, style, theme) in [
        (1120, 750, "desktop", Theme::Light),
        (1080, 740, "dark", Theme::Dark),
        (630, 585, "narrow", Theme::Light),
    ] {
        {
            let mut app = host.app.borrow_mut();
            app.theme = theme;
            app.motion = false;
        }
        if std::env::var_os("MORI_TEXT_SAMPLES").is_some() && style != "dark" {
            let label = if style == "desktop" {
                "text130"
            } else {
                "short130"
            };
            host.app.borrow_mut().text_scale = 1.3;
            frame(host, w, h, &format!("{label}-{name}.png"));
            if style == "desktop" && name == "todo" {
                host.app.borrow_mut().text_scale = 1.6;
                frame(host, w, h, "text160-todo.png");
            }
            if style == "narrow" {
                host.app.borrow_mut().text_scale = 2.25;
                frame(host, w, h, &format!("short225-{name}.png"));
            }
            host.app.borrow_mut().text_scale = 1.;
        }
        frame(host, w, h, &format!("{style}-{name}.png"));
    }
}
fn hit(host: &Host, a: Action) -> bool {
    host.app.borrow().controls.areas.iter().any(|v| v.0 == a)
}
#[test]
fn page_motion_follows_visible_tabs_in_both_directions() {
    let order = [
        Page::Todo,
        Page::Clipboard,
        Page::Favorites,
        Page::Devices,
        Page::Disk,
        Page::Settings,
    ];
    let mut current = Location::default().select(Page::Todo, ACCESS).unwrap();
    for page in order.into_iter().skip(1) {
        let next = current.select(page, ACCESS).unwrap();
        let forward = workspace_entry(current, next, true);
        assert_eq!(
            (forward.shift, forward.milliseconds, forward.opacity_percent),
            (5, 170, 76)
        );
        assert_eq!(workspace_entry(next, current, true).shift, -5);
        assert_eq!(workspace_entry(next, current, false).milliseconds, 0);
        current = next;
    }
}

#[test]
fn private_rows_expire_on_blur_and_ignore_a_late_disclosure() {
    let root = std::env::temp_dir().join(format!("mori-masked-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            click(host, Action::Page(Page::Favorites));
            receipt(host);
            let form = library::Form {
                title: "交接".into(),
                text: "isolated secret body".into(),
                tags: "归档".into(),
                private: true,
                ..Default::default()
            };
            host.app
                .borrow_mut()
                .request_library(library::Op::Commit(Box::new(form), None));
            receipt(host);
            click(host, Action::Record(B::Reveal(0)));
            receipt(host);
            assert!(host.paint());
            assert!(host.app.borrow().records.index_revealed(0));
            assert!(host.app.borrow().panel.is_none());
            assert!(GetWindowTextLengthW(host.edit) == 0);
            {
                use crate::graphics::PrivateView;
                let mut canvas = Canvas::new(160, 120, 1., &font_root()).unwrap();
                canvas.start(0xffffff);
                assert!(canvas.finish());
                canvas.set_text_scale(1.3);
                let secret = "one\ntwo\nthree\nfour\nfive";
                let clip = canvas
                    .private_text(secret, 110., PrivateView::Clipboard)
                    .unwrap();
                let note = canvas
                    .private_text(secret, 110., PrivateView::Note)
                    .unwrap();
                let script = canvas
                    .private_text(secret, 110., PrivateView::Script)
                    .unwrap();
                assert!(clip.height > note.height && note.height <= 3. * 26.);
                assert!(script.height > 2. * 20. && script.height < note.height);
                assert!(
                    canvas.neutral_frame(),
                    "private text must not enter the canvas cache"
                );
            }
            let expires = Instant::now() + Duration::from_secs(16);
            assert!(host.app.borrow_mut().records.expire_disclosure(expires));
            assert!(!host.app.borrow().records.index_revealed(0));
            click(host, Action::Record(B::Reveal(0)));
            SendMessageW(host.hwnd, WM_ACTIVATE, WA_INACTIVE as usize, 0);
            receipt(host);
            assert!(!host.app.borrow().records.index_revealed(0));
            click(host, Action::Record(B::Reveal(0)));
            receipt(host);
            assert!(host.app.borrow().records.index_revealed(0));
            SendMessageW(host.hwnd, WM_ACTIVATE, WA_INACTIVE as usize, 0);
            assert!(!host.app.borrow().records.index_revealed(0));
            // The pin still occupies a keyboard position, but the invisible
            // icon is not a mouse target until this row is active.
            let pin = Action::Record(B::PrivatePin(0));
            host.app.borrow_mut().controls.hot = None;
            host.app.borrow_mut().controls.focus = None;
            assert!(host.paint());
            let point = host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .find(|v| v.0 == pin)
                .unwrap()
                .1
                .mid();
            assert_ne!(host.app.borrow().controls.pick(point.0, point.1), Some(pin));
            host.app.borrow_mut().controls.focus = Some(pin);
            assert!(host.paint());
            assert_eq!(host.app.borrow().controls.pick(point.0, point.1), Some(pin));
            click(host, pin);
            receipt(host);
            assert!(host.app.borrow().records.private_pinned(0));
            click(host, Action::Record(B::Shelf(1)));
            assert!(host.paint() && hit(host, Action::Record(B::PrivateCopy(0))));
            SetWindowTextW(host.edit, wide("isolated secret").as_ptr());
            host.read_input();
            assert!(host.paint() && !hit(host, Action::Record(B::Reveal(0))));
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn favorite_file_more_opens_at_the_clicked_row() {
    let root = std::env::temp_dir().join(format!("mori-more-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let h = &*win.0;
            receipt(h);
            click(h, Action::Page(Page::Favorites));
            receipt(h);
            let mut rows = vec![];
            for (i, title) in ["季度预算.xlsx", "已移动.txt"].into_iter().enumerate() {
                let path = root.join(title);
                if i == 0 {
                    fs::write(&path, b"Q2").unwrap();
                }
                let mut f = row(&format!("{:032x}", i + 1), title, "", Kind::Text, 1);
                f.file = Some(FileEntry {
                    path,
                    managed: i == 0,
                    size: 2,
                });
                rows.push(f);
            }
            set_records(
                h,
                View {
                    rows,
                    ..Default::default()
                },
            );
            assert!(h.paint());
            let centers = [0, 1].map(|i| {
                let key = Action::Record(B::More(i));
                let center = h
                    .app
                    .borrow()
                    .controls
                    .areas
                    .iter()
                    .rev()
                    .find(|(a, _)| *a == key)
                    .expect("file actions")
                    .1
                    .mid();
                center
            });
            // Start at the lower file then switch to the upper file without
            // first clicking the background to dismiss the previous menu.
            for i in (0..2).rev() {
                let center = centers[i];
                let dpi = GetDpiForWindow(h.hwnd) as f32 / 96.;
                let lp =
                    (center.0 * dpi).round() as isize | (((center.1 * dpi).round() as isize) << 16);
                for msg in [WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP] {
                    SendMessageW(h.hwnd, msg, 0, lp);
                    assert!(h.paint());
                }
                {
                    let a = h.app.borrow();
                    let p = a
                        .panel
                        .as_ref()
                        .expect("file menu must open after actual mouse events");
                    // The workspace may still be easing into place. The
                    // clicked point must stay inside the right row's anchor.
                    assert!(p.anchor.unwrap().contains(center.0, center.1));
                    assert_eq!(p.title, ["季度预算.xlsx", "已移动.txt"][i]);
                    if i == 0 {
                        assert_eq!(p.entry_index("另存为"), 0);
                    }
                    assert!(p.floating_menu());
                    assert!(a
                        .controls
                        .areas
                        .iter()
                        .any(|(a, _)| *a == Action::Choice(0)));
                }
                if i == 0 {
                    frame(h, 1120, 750, "favorite-file-more.png");
                    option(h, "编辑收藏");
                    assert!(h.app.borrow().editing_fav());
                    frame(h, 1120, 750, "favorite-file-edit.png");
                    assert!(hit(h, Action::Record(B::FormCategory)));
                    assert!(hit(h, Action::Record(B::Field(records::Field::Tags))));
                    assert!(!hit(h, Action::Record(B::Script)));
                    click(h, Action::Record(B::Cancel));
                }
            }
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap()
}
#[test]
fn favorite_float_actions_preserve_text_and_anchor_during_preview_load() {
    let root = std::env::temp_dir().join(format!("mori-rows-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            click(host, Action::Page(Page::Favorites));
            receipt(host);
            let file = |id: &str, name: &str| {
                let mut f = row(id, name, "", Kind::Text, 1);
                f.file = Some(FileEntry {
                    path: root.join(name),
                    managed: true,
                    size: 48,
                });
                f
            };
            let mut reference = file("123002", "原稿.docx");
            reference.file.as_mut().unwrap().managed = false;
            let pic = root.join("图标.png");
            fs::write(
                &pic,
                include_bytes!("../../../../../assets/marks-light.png"),
            )
            .unwrap();
            set_records(
                host,
                View {
                    rows: vec![
                        row(
                            "msg",
                            "三行正文",
                            "第一行\n第二行\n第三行\n第四行",
                            Kind::Text,
                            4,
                        ),
                        row("cmd", "命令", "a\nb", Kind::Code, 3),
                        file("123000", "图标.png"),
                        file("123001", "已移走.txt"),
                        reference,
                    ],
                    ..Default::default()
                },
            );
            frame(host, 1120, 750, "favorite-loading.png");
            let bound = |action: B| {
                host.app
                    .borrow()
                    .controls
                    .areas
                    .iter()
                    .find(|v| v.0 == Action::Record(action))
                    .unwrap()
                    .1
            };
            let first = bound(B::Copy(0));
            let second = bound(B::Copy(1));
            assert!((first.h - 108.).abs() < 0.2 && second.h > 80. && second.h < 92.);
            assert!((second.y - first.y - first.h - 1.).abs() < 0.2);
            assert!(host
                .app
                .borrow()
                .controls
                .pick(first.x + first.w + 3., first.mid().1)
                .is_none());
            host.app.borrow_mut().controls.hot = Some(Action::Record(B::Copy(0)));
            let end = Instant::now() + Duration::from_secs(2);
            while (hit(host, Action::Record(B::Preview(3)))
                || hit(host, Action::Record(B::Preview(4))))
                && Instant::now() < end
            {
                std::thread::sleep(Duration::from_millis(8));
                assert!(host.paint());
            }
            frame(host, 1120, 750, "favorite-loaded.png");
            assert_eq!(bound(B::Copy(0)), first);
            assert!(
                hit(host, Action::Record(B::Edit(0))) && hit(host, Action::Record(B::Delete(0)))
            );
            assert!(hit(host, Action::Record(B::Preview(2))));
            assert!(
                !hit(host, Action::Record(B::Preview(3))) && !hit(host, Action::Record(B::Copy(3)))
            );
            assert!(hit(host, Action::Record(B::More(3))));
            assert!(!hit(host, Action::Record(B::Relink(3))));
            assert!(hit(host, Action::Record(B::Relink(4))));
            {
                let mut a = host.app.borrow_mut();
                a.record_action(B::Relink(4));
                assert!(
                    matches!(a.intent.take(),Some(Intent::Pick{multi:false,title:Some(name),..})if name.contains("原稿.docx"))
                );
            }
            click(host, Action::Record(B::Preview(2)));
            assert!(host.paint());
            assert!(hit(host, Action::Preview(inspector::Button::Save)));
            assert!(!hit(host, Action::Preview(inspector::Button::Locate)));
            click(host, Action::Preview(inspector::Button::Close));
            set_records(
                host,
                View {
                    categories: (0..20)
                        .map(|i| Category {
                            id: i.to_string(),
                            name: format!("分组 {i}"),
                            color: 0x2388c0,
                        })
                        .collect(),
                    rows: vec![row(
                        "without-category",
                        "分类测试",
                        "保留正文",
                        Kind::Text,
                        8,
                    )],
                    ..Default::default()
                },
            );
            host.app.borrow_mut().records.category_scroll = 5000.;
            frame(host, 1120, 750, "desktop-favorites-scroll.png");
            assert!(hit(host, Action::Record(B::Category(19))));
            assert!(hit(host, Action::Record(B::Shelf(3))));
            assert!(!hit(host, Action::Record(B::Category(0))));
            assert_eq!(host.app.borrow().records.scroll, 0.);
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn edited_copy_preserves_the_composer_and_never_replays_after_cancel() {
    let root = std::env::temp_dir().join(format!("mori-conflict-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let h = &win.0;
            receipt(h);
            h.app.borrow_mut().motion = false;
            SetWindowTextW(h.edit, wide("计划原稿").as_ptr());
            h.read_input();
            h.select(Action::Save);
            receipt(h);
            SetWindowTextW(h.edit, wide("另一件未提交的事").as_ptr());
            h.select(Action::Revise(0));
            SetWindowTextW(h.edit, wide("本地修订").as_ptr());
            h.read_input();
            let difference = {
                let a = h.app.borrow();
                let mut remote = a.items[0].clone();
                remote.text = "手机已修订的计划".into();
                remote.minute = 9 * 60 + 15;
                editing::Conflict::between(a.draft.as_ref().unwrap(), &remote, true, true)
            };
            h.app
                .borrow_mut()
                .apply_worker_reply(Ok(Reply::EditConflict(Some(difference))));
            frame(h, 820, 560, "task-conflict.png");
            frame(h, 420, 350, "narrow-task-conflict.png");
            option(h, "继续编辑");
            assert_eq!(h.app.borrow().input, "本地修订");
            assert_eq!(h.app.borrow().items.len(), 1);
            h.app
                .borrow_mut()
                .apply_worker_reply(Ok(Reply::EditConflict(None)));
            option(h, "另存为新待办");
            receipt(h);
            let app = h.app.borrow();
            assert_eq!(app.input, "另一件未提交的事");
            assert!(app.editing.is_none());
            assert_eq!(app.items.len(), 2);
            assert_eq!(app.items[0].text, "计划原稿");
            assert_eq!(app.items[1].text, "本地修订");
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn incoming_updates_preserve_native_form_selection_undo_and_live_photo() {
    use windows_sys::Win32::UI::Controls::{EM_CANUNDO, EM_GETSEL};
    let root = std::env::temp_dir().join(format!("mori-form-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let h = &win.0;
            receipt(h);
            h.app.borrow_mut().motion = false;
            SetWindowTextW(h.edit, wide("核对附件").as_ptr());
            h.read_input();
            h.select(Action::Insert('@'));
            assert!(h.paint());
            SendMessageW(h.edit, EM_REPLACESEL, 1, wide("测试小组").as_ptr() as isize);
            SendMessageW(h.edit, EM_SETSEL, 1, 3);
            assert!(h.app.borrow().worker.send(Command::Refresh));
            receipt(h);
            assert_eq!(h.app.borrow().editor_text(), "测试小组");
            assert_eq!(SendMessageW(h.edit, EM_GETSEL, 0, 0), 1 | (3 << 16));
            assert_ne!(SendMessageW(h.edit, EM_CANUNDO, 0, 0), 0);
            let mut app = h.app.borrow_mut();
            assert!(!app.apply_worker_reply(Ok(Reply::PeerTasks(Vec::new(), Plan::default()))));
            assert_eq!(app.editor_text(), "测试小组");
            assert_eq!(app.input, "核对附件");
            app.panel = None;
            let file = planner::Attachment {
                id: "file".into(),
                name: "test.png".into(),
                size: 123,
                created: 1,
                sha: "aa".into(),
            };
            let mut plan = Plan::default();
            plan.files.insert("host".into(), vec![file.clone()]);
            app.photos.viewer = Some(photos::Viewer::task(photos::Photo::from(&file), file));
            app.apply_worker_reply(Ok(Reply::PeerTasks(Vec::new(), plan)));
            assert!(app.photos.viewer.is_some());
            app.apply_worker_reply(Ok(Reply::PeerTasks(Vec::new(), Plan::default())));
            assert!(app.photos.viewer.is_none());
            app.route.page = Page::Clipboard;
            app.panel = Some(Panel::input("快速新建待办", "未提交".into(), |_, _| {}));
            assert!(!app.apply_worker_reply(Ok(Reply::PeerHistory(View::default()))));
            assert_eq!(app.editor_text(), "未提交");
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn mirror_prompt_waits_for_the_current_form_and_tracks_only_the_visible_session() {
    let root = std::env::temp_dir().join(format!("mori-prompt-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            let ticket = Some((71, "phone".to_owned()));
            let mut a = host.app.borrow_mut();
            a.panel = Some(Panel::input("标题", "未提交的内容".into(), |_, _| {}));
            assert!(!a.cast_prompt(ticket.clone()));
            assert!(a.deferred_prompt);
            assert_eq!(a.editor_text(), "未提交的内容");
            a.panel = None;
            drop(a);
            host.sync_editor(true);
            let mut msg = zeroed();
            assert_ne!(
                PeekMessageW(&mut msg, host.hwnd, link::CHANGED, link::CHANGED, PM_REMOVE),
                0
            );
            let mut a = host.app.borrow_mut();
            assert!(!a.deferred_prompt);
            assert!(a.cast_prompt(ticket.clone()));
            assert!(!a.cast_prompt(ticket.clone()));
            assert_eq!(a.panel.as_ref().unwrap().cast, ticket);
            assert!(a.cast_prompt(Some((72, "phone".to_owned()))));
            assert_eq!(a.panel.as_ref().unwrap().cast.as_ref().unwrap().0, 72);
            assert!(a.cast_prompt(None));
            assert!(a.panel.is_none());
            a.switching = true;
            assert!(!a.cast_prompt(ticket));
            a.switching = false;
            assert!(!a.phone_prompts());
            assert!(!a.deferred_prompt && a.panel.is_none());
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn drafts_keep_attachments_labels_and_target_device_across_calendar_visits() {
    let root = std::env::temp_dir().join(format!("mori-day-drafts-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let h = &*win.0;
            receipt(h);
            let today = h.app.borrow().today;
            let other = if today.day == 1 {
                today.add(1)
            } else {
                today.add(-1)
            };
            let bytes = std::sync::Arc::new(vec![7u8; 32]);
            {
                let mut a = h.app.borrow_mut();
                a.motion = false;
                a.staged.push(photos::Staged {
                    name: "只在今天.txt".into(),
                    meta: photos::Photo {
                        id: "today".into(),
                        sha: "ab".repeat(32),
                        size: 32,
                    },
                    bytes: bytes.clone(),
                    thumb: None,
                });
                a.plan.labels.push("报销".into());
                a.draft_labels.push("报销".into());
                a.parse();
                a.photos.preparing = true;
                a.pick_day(other);
                assert_eq!(a.selected, today);
                a.error = None;
                a.photos.preparing = false;
            }
            h.select(Action::Day(other.day));
            assert!(h.app.borrow().staged.is_empty() && h.app.borrow().draft_labels.is_empty());
            assert_eq!(h.app.borrow().calendar_drafts.retained_bytes(), 32);
            frame(h, 1010, 640, "calendar-parked-draft.png");
            {
                let mut a = h.app.borrow_mut();
                let first = a.book.clone();
                let second = first.change(devices::Edit::Add("隔离测试".into())).unwrap();
                a.adopt(second);
                assert_eq!(a.calendar_drafts.retained_bytes(), 32);
                assert!(a.staged.is_empty());
                a.adopt(first);
                assert_eq!(a.selected, other);
            }
            h.select(Action::Today);
            let a = h.app.borrow();
            assert!(std::sync::Arc::ptr_eq(&a.staged[0].bytes, &bytes));
            assert_eq!(a.draft_labels, ["报销"]);
            assert_eq!(a.draft.as_ref().unwrap().day, today.iso());
            assert!(a.calendar_drafts.empty());
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap()
}

#[test]
fn a_day_boundary_preserves_an_attachment_only_draft_and_an_explicit_date() {
    let root = std::env::temp_dir().join(format!("mori-midnight-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            let mut app = host.app.borrow_mut();
            let day = app.today;
            app.pick_day(day);
            Host::refresh_day(&mut app, day.add(1), false);
            assert_eq!(app.selected, day.add(1));
            app.staged.push(photos::Staged {
                name: "资料.txt".into(),
                meta: photos::Photo {
                    id: "fixture".into(),
                    sha: "ab".repeat(32),
                    size: 1,
                },
                bytes: std::sync::Arc::new(vec![1]),
                thumb: None,
            });
            Host::refresh_day(&mut app, day.add(2), false);
            assert_eq!(app.today, day.add(2));
            assert_eq!(app.selected, day.add(1));
            assert_eq!(app.staged.len(), 1);
            app.staged.clear();
            Host::refresh_day(&mut app, day.add(3), false);
            assert_eq!(app.selected, day.add(1));
            app.pick_day(day.add(3));
            Host::refresh_day(&mut app, day.add(4), true);
            assert_eq!(app.selected, day.add(3));
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn clipboard_and_favorites_keep_separate_places_and_direct_selection_actions() {
    let root =
        std::env::temp_dir().join(format!("mori-record-navigation-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            click(host, Action::Page(Page::Clipboard));
            receipt(host);
            set_records(
                host,
                View {
                    rows: vec![row("clip", "", "工作档案", Kind::Text, planner::now())],
                    ..Default::default()
                },
            );
            click(host, Action::Record(B::Batch));
            click(host, Action::Record(B::Select(0)));
            frame(host, 850, 580, "clipboard-one.png");
            assert!(hit(host, Action::Record(B::Merge(false))));
            assert!(!hit(host, Action::Record(B::Merge(true))));
            click(host, Action::Record(B::Cancel));
            SetWindowTextW(host.edit, wide("工作").as_ptr());
            host.read_input();
            click(host, Action::Page(Page::Favorites));
            receipt(host);
            assert!(host.app.borrow().editor_text().is_empty());
            let mut file = row("f", "合同", "", Kind::Text, 8);
            file.file = Some(FileEntry {
                path: root.join("合同.txt"),
                managed: false,
                size: 12,
            });
            let sample = || View {
                rows: vec![
                    row("a", "合同正文", "第一段", Kind::Text, 22),
                    row("b", "合同附件清单", "第二段", Kind::Text, 21),
                    file.clone(),
                ],
                ..Default::default()
            };
            set_records(host, sample());
            SetWindowTextW(host.edit, wide("合同").as_ptr());
            host.read_input();
            click(host, Action::Record(B::Batch));
            click(host, Action::Record(B::Select(1)));
            click(host, Action::Record(B::Select(2)));
            frame(host, 1000, 638, "favorites-mixed.png");
            assert!(
                !hit(host, Action::Record(B::Merge(false)))
                    && !hit(host, Action::Record(B::BatchFiles))
            );
            click(host, Action::Record(B::Select(2)));
            click(host, Action::Record(B::Select(0)));
            frame(host, 1000, 638, "favorites-selected.png");
            assert!(!hit(host, Action::Tools) && !hit(host, Action::Record(B::New)));
            assert!(hit(host, Action::Record(B::Merge(false))));
            assert!(hit(host, Action::Record(B::BatchDelete)));
            click(host, Action::Record(B::Merge(false)));
            clip::TEST_COPY.with(|v| assert_eq!(v.borrow().as_str(), "第二段\r\n第一段"));
            assert!(!host.app.borrow().records.batch());
            click(host, Action::Record(B::Batch));
            click(host, Action::Record(B::Select(2)));
            frame(host, 470, 420, "favorites-selection-anchor.png");
            assert!(hit(host, Action::Record(B::Select(2))));
            assert!(!hit(host, Action::Record(B::Merge(false))));
            let start = Instant::now();
            while !host.app.borrow().records.unavailable_selection() {
                assert!(
                    start.elapsed() < Duration::from_secs(3),
                    "missing file never reported"
                );
                std::thread::sleep(Duration::from_millis(10));
                assert!(host.paint());
            }
            assert!(!hit(host, Action::Record(B::BatchFiles)));
            frame(host, 470, 420, "favorites-file-selection.png");
            click(host, Action::Record(B::BatchDelete));
            assert!(host
                .app
                .borrow()
                .panel
                .as_ref()
                .unwrap()
                .description
                .as_deref()
                .unwrap()
                .contains("原文件保留"));
            option(host, "取消");
            click(host, Action::Page(Page::Clipboard));
            receipt(host);
            assert_eq!(host.app.borrow().editor_text(), "工作");
            click(host, Action::Page(Page::Favorites));
            receipt(host);
            set_records(host, sample());
            assert!(!host.app.borrow().records.batch());
            assert_eq!(host.app.borrow().editor_text(), "合同");
            click(host, Action::Page(Page::Todo));
            host.app.borrow_mut().records.clear_places();
            click(host, Action::Page(Page::Clipboard));
            receipt(host);
            assert_eq!(host.app.borrow().editor_text(), "");
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap()
}

#[test]
fn favorites_copy_files_in_click_order_only_while_the_selection_and_clipboard_are_current() {
    let root = std::env::temp_dir().join(format!("mori-fav-copy-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            click(host, Action::Page(Page::Favorites));
            receipt(host);
            let paths = ["采购清单.txt", "交接表.csv"].map(|name| root.join(name));
            for p in &paths {
                fs::write(p, "fixture").unwrap();
            }
            host.app
                .borrow_mut()
                .import_references(paths.to_vec(), None);
            receipt(host);
            let order = [1, 0].map(|i| host.app.borrow().file_target(i).unwrap());
            let receipt_until_error = |host: &Host| {
                let mut msg = zeroed();
                let start = Instant::now();
                loop {
                    if PeekMessageW(&mut msg, host.hwnd, READY, READY, PM_REMOVE) != 0 {
                        DispatchMessageW(&msg);
                        if !host.app.borrow().records.saving {
                            break;
                        }
                    }
                    assert!(start.elapsed() < Duration::from_secs(5));
                    std::thread::sleep(Duration::from_millis(5));
                }
                assert!(host.app.borrow().error.is_some());
            };
            let act = |b| click(host, Action::Record(b));
            act(B::Batch);
            act(B::Select(1));
            act(B::Select(0));
            frame(host, 1010, 638, "favorites-files-copy.png");
            assert!(hit(host, Action::Record(B::BatchFiles)));
            assert!(!hit(host, Action::Record(B::Merge(false))));
            assert!(clip::publish(host.hwnd, "先前的内容", false, || true));
            act(B::BatchFiles);
            assert!(clip::publish(host.hwnd, "后复制的内容", false, || true));
            let latest = clip::sequence();
            receipt_until_error(host);
            assert!(host.app.borrow().records.batch());
            assert_eq!(clip::sequence(), latest);
            act(B::BatchFiles);
            receipt(host);
            assert_eq!(clip::fixture_drop_paths(), order);
            assert!(!host.app.borrow().records.batch());
            act(B::Batch);
            act(B::All);
            let before = clip::sequence();
            fs::remove_file(&paths[0]).unwrap();
            act(B::BatchFiles);
            receipt_until_error(host);
            assert!(host.app.borrow().records.batch());
            assert_eq!(clip::sequence(), before);
            assert!(paths[1].is_file());
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn daily_reading_positions_survive_updates() {
    let root = std::env::temp_dir().join(format!("mori-reading-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            SetWindowTextW(host.edit, wide("复核合同条款").as_ptr());
            host.read_input();
            click(host, Action::Save);
            receipt(host);
            {
                let mut app = host.app.borrow_mut();
                let day = app.today;
                for i in 0..32 {
                    app.items.push(Item {
                        id: format!("item{i}"),
                        created: i as i64,
                        undated: false,
                        text: format!("工作记录 {i}"),
                        day,
                        minute: 480 + i as i32,
                        done: false,
                        details: String::new(),
                        metadata: None,
                        image: None,
                        routine: false,
                        version: String::new(),
                        timezone: String::new(),
                        repeated: false,
                        frequency: planner::Repeat::Once,
                        revision: 1,
                    });
                }
                app.reindex();
                app.scroll = 5000.;
            }
            click(host, Action::Revise(0));
            SetWindowTextW(
                host.edit,
                wide(&"复核合同条款及回款计划，整理会议记录。".repeat(7)).as_ptr(),
            );
            host.read_input();
            frame(host, 720, 565, "task-inline-wrap.png");
            assert!(host.app.borrow().controls.edit.unwrap().h > 60.);
            click(host, Action::Save);
            receipt(host);
            assert!(host.paint());
            let prior = host.app.borrow().scroll;
            assert!(prior > 50. && hit(host, Action::Revise(0)));
            click(host, Action::Pending);
            host.app.borrow_mut().text_scale = 1.5;
            frame(host, 620, 570, "task-pending-scale.png");
            let thumb = host.app.borrow().controls.scrollbar.bounds().unwrap();
            assert!(thumb.y >= host.app.borrow().controls.task_list.unwrap().y);
            host.app.borrow_mut().text_scale = 1.;
            click(host, Action::Pending);
            assert!(host.paint());
            assert!((host.app.borrow().scroll - prior).abs() < 0.5);

            {
                let mut app = host.app.borrow_mut();
                app.hide_done = false;
                let day = app.today.iso();
                let order = app.items.iter().map(|r| r.id.clone()).collect();
                app.plan.order.insert(day, order);
                app.items[3].done = true;
                app.items[8].done = true;
                app.reindex();
            }
            assert!(host.paint());
            {
                let mut app = host.app.borrow_mut();
                app.scroll = app.task_offsets[12] + 7.;
            }
            for hidden in [true, false] {
                click(host, Action::Filter);
                assert!(host.paint());
                let a = host.app.borrow();
                assert_eq!(a.hide_done, hidden);
                let n = a.visible.iter().position(|&i| i == 12).unwrap();
                assert!((a.task_offsets[n] + 7. - a.scroll).abs() < 0.5);
            }
            {
                let mut app = host.app.borrow_mut();
                app.scroll = app.task_offsets[8] + 9.;
            }
            click(host, Action::Filter);
            assert!(host.paint());
            assert_eq!(host.app.borrow().task_anchor(false).unwrap().id, "item8");
            SetWindowTextW(host.edit, wide("和财务确认到账时间").as_ptr());
            host.read_input();
            click(host, Action::Save);
            receipt(host);
            frame(host, 720, 565, "task-new-visible.png");
            {
                let a = host.app.borrow();
                assert!(hit(host, Action::Revise(a.items.len() - 1)));
                assert_eq!(a.located_task.as_ref(), Some(&a.items.last().unwrap().id));
            }
            host.app.borrow_mut().scroll = 0.;
            frame(host, 690, 570, "task-after-scroll.png");
            assert_eq!(host.app.borrow().scroll, 0.);
            host.message(WM_TIMER, TASK_HIGHLIGHT, 0);
            assert!(host.app.borrow().located_task.is_none());

            click(host, Action::Page(Page::Clipboard));
            receipt(host);
            let now = planner::now();
            let entries = |new: bool| {
                let mut rows = (0..40)
                    .map(|i| {
                        row(
                            &format!("k{i}"),
                            "",
                            &format!("资料 {i}"),
                            Kind::Text,
                            now - i * 60000,
                        )
                    })
                    .collect::<Vec<_>>();
                if new {
                    rows.insert(0, row("fresh", "", "新增记录", Kind::Text, now + 86400000))
                }
                View {
                    rows,
                    ..Default::default()
                }
            };
            set_records(host, entries(false));
            host.app.borrow_mut().records.scroll = 344.;
            let top = |index| {
                host.app
                    .borrow()
                    .controls
                    .areas
                    .iter()
                    .find(|v| v.0 == Action::Record(B::Copy(index)))
                    .unwrap()
                    .1
                    .y
            };
            assert!(host.paint());
            let before = top(9);
            let token = host.app.borrow().records.token;
            host.app.borrow_mut().library_reply(library::Notice {
                token,
                page: Page::Clipboard,
                result: Ok(Some(entries(true))),
                saved: false,
                background: true,
            });
            assert!(host.paint());
            assert!((top(10) - before).abs() < 0.5);

            click(host, Action::Page(Page::Favorites));
            receipt(host);
            let saved = |content| View {
                rows: vec![row("one", "客户付款计划", content, Kind::Text, now)],
                ..Default::default()
            };
            set_records(host, saved("原计划"));
            SetWindowTextW(host.edit, wide("客户").as_ptr());
            host.read_input();
            click(host, Action::Record(B::Edit(0)));
            click(host, Action::Record(B::Field(records::Field::Title)));
            let selection =
                SendMessageW(host.edit, windows_sys::Win32::UI::Controls::EM_GETSEL, 0, 0);
            assert!(selection as u16 > 0);
            if GetCapture() == host.edit {
                SendMessageW(host.edit, WM_LBUTTONUP, 0, 0);
            }
            let token = host.app.borrow().records.token;
            host.app.borrow_mut().library_reply(library::Notice {
                token,
                page: Page::Favorites,
                result: Ok(Some(saved("新计划"))),
                saved: true,
                background: false,
            });
            assert_eq!(host.app.borrow().editor_text(), "客户");
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap()
}

#[test]
fn capture_recording_is_cancellable_with_no_unrelated_write_and_scales_to_narrow_windows() {
    use settings::Button as S;
    let root = std::env::temp_dir().join(format!("mori-capture-keys-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            host.select(Action::Page(Page::Settings));
            host.select(Action::Setting(S::Jump(3)));
            // Finish the rail animation before sending the physical clicks.
            host.app.borrow_mut().motion = false;
            frame(host, 1120, 750, "keys-ready.png");
            assert!(
                hit(host, Action::Setting(S::SearchKey)) && !hit(host, Action::Setting(S::Sound))
            );
            frame(host, 1160, 1080, "settings-keys-large.png");
            let record = Action::Setting(S::CaptureKey(0));
            click(host, record);
            assert_eq!(host.app.borrow().preferences.recording, Some(0));
            click(host, record);
            assert!(host.app.borrow().preferences.recording.is_none());
            click(host, record);
            assert!(host.record_key(VK_F1, 0));
            assert!(!host.app.borrow().busy);
            click(host, record);
            assert!(host.record_key(VK_F3, 0));
            assert!(host
                .app
                .borrow()
                .preferences
                .record_hint
                .unwrap()
                .contains("贴图"));
            assert_eq!(host.app.borrow().preferences.recording, Some(0));
            host.message(launch::TOGGLE, 0, 0);
            assert!(host.launcher.current().is_null());
            host.message(WM_KEYDOWN, VK_F2 as usize, 1 << 30);
            assert!(!host.app.borrow().busy);
            frame(host, 980, 740, "keys-conflict.png");
            assert!(host.record_key(VK_CONTROL, 2));
            assert_eq!(host.app.borrow().preferences.record_mods, 2);
            assert!(host.record_key(VK_C, 10));
            assert!(host
                .app
                .borrow()
                .preferences
                .record_hint
                .unwrap()
                .contains("Win"));
            assert!(!host.app.borrow().busy);
            assert!(host.record_key(VK_ESCAPE, 0));
            assert!(host.app.borrow().preferences.recording.is_none());
            click(host, record);
            host.message(WM_ACTIVATE, WA_INACTIVE as usize, 0);
            assert!(host.app.borrow().preferences.recording.is_none());
            {
                let mut app = host.app.borrow_mut();
                app.preferences.run.screen.0[0] = (VK_SNAPSHOT, 7);
                app.preferences.unavailable[1] = true;
                app.text_scale = 1.5;
            }
            frame(host, 440, 630, "keys-narrow.png");
            assert!(hit(host, record));
            assert!(hit(host, Action::Setting(S::CaptureKey(1))));
            assert!(hit(host, Action::Setting(S::ResetKeys)));
        }
        CoUninitialize();
    }
    assert!(!root.join("captureKeys.json").exists());
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn codex_without_a_phone_never_requests_access_or_writes_preferences() {
    use settings::Button as S;
    let root = std::env::temp_dir().join(format!("mori-offline-notify-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            host.select(Action::Page(Page::Settings));
            host.select(Action::Setting(S::Jump(2)));
            frame(host, 1120, 750, "codex-unpaired.png");
            let toggle = Action::Setting(S::Codex);
            assert!(!hit(host, toggle));
            assert!(hit(host, Action::Setting(S::LinkSetup)));
            // Also cover an old click dispatched after the connection disappeared.
            host.select(toggle);
            {
                let mut app = host.app.borrow_mut();
                assert!(!app.busy && !app.preferences.run.codex && app.notification_change.is_none());
                app.preferences.run.codex = true;
                app.paired = true;
                app.link_allowed = true;
            }
            host.sync_notifications(true);
            frame(host, 1120, 750, "codex-offline.png");
            assert!(hit(host, toggle));
            assert!(!hit(host, Action::Setting(S::Request)));
            click(host, toggle);
            receipt(host);
            assert!(!host.app.borrow().preferences.run.codex);
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn settings_restore_and_disk_filter_geometry() {
    let root = std::env::temp_dir().join(format!("mori-pages-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            host.select(Action::Page(Page::Settings));
            host.select(Action::Setting(settings::Button::Jump(4)));
            frame(host, 1120, 750, "settings-position.png");
            assert!(hit(host, Action::Setting(settings::Button::Pick)));
            assert!(!hit(host, Action::Setting(settings::Button::SearchKey)));
            let thumb = host.app.borrow().controls.scrollbar.bounds().unwrap();
            host.select(Action::Page(Page::Todo));
            host.select(Action::Page(Page::Settings));
            frame(host, 1120, 750, "settings-return.png");
            assert_eq!(
                host.app.borrow().controls.scrollbar.bounds().unwrap().y,
                thumb.y
            );
            // The test build has no real drives. Only exercise the search edit.
            host.select(Action::Page(Page::Disk));
            await_disk(host);
            // Compare settled pages with the same clear-button state. A real
            // large-file view always has an index which owns the filter.
            host.app.borrow_mut().disk.fixture_large_files();
            host.sync_editor(true);
            frame(host, 960, 620, "large-filter.png");
            let field = host.app.borrow().controls.edit.unwrap();
            SetWindowTextW(host.edit, wide("合同").as_ptr());
            host.read_input();
            assert_eq!(host.app.borrow().disk.text(), "合同");
            frame(host, 960, 620, "large-typing.png");
            let after = host.app.borrow().controls.edit.unwrap();
            assert_eq!((field.x, field.w), (after.x, after.w));
            host.select(Action::Page(Page::Todo));
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap()
}

#[test]
fn daily_workspace_parity() {
    let root = std::env::temp_dir().join(format!("mori-ref-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            {
                let mut app = host.app.borrow_mut();
                app.motion = false;
                let day = app.today;
                for (i, text) in [
                    "整理周会要点\n把需要继续跟进的事项放到这里。",
                    "核对项目文档",
                    "记录产品灵感\n手机先记下，回到电脑继续整理。",
                ]
                .iter()
                .enumerate()
                {
                    app.items.push(Item {
                        id: format!("item{i}"),
                        created: i as i64,
                        undated: false,
                        text: text.to_string(),
                        day,
                        minute: -1,
                        done: false,
                        details: String::new(),
                        metadata: None,
                        image: None,
                        routine: false,
                        version: String::new(),
                        timezone: String::new(),
                        repeated: false,
                        frequency: planner::Repeat::Once,
                        revision: 1,
                    });
                }
                app.reindex();
            }
            {
                let mut canvas = Canvas::new(120, 100, 1., &font_root()).unwrap();
                canvas.start(0xffffff);
                canvas.cold_icons_test();
                assert!(!canvas.preview_line(r(0., 0., 112., 24.), "a = 381", 13.5, 0, true));
                assert!(canvas.preview_line(r(0., 24., 24., 24.), "a = 381", 13.5, 0, true));
                // This fits a normal row but not the row minus a 32 DIP
                // disclosure. Avoid making a fitting preview expandable.
                assert!(canvas.preview_fits("会议记录", 62., 15., false));
                assert!(!canvas.preview_fits("会议记录", 30., 15., false));
                assert!(canvas.preview_fits("a = 381", 112., 13.5, true));
                assert!(!canvas.preview_fits("a = 381", 24., 13.5, true));
                assert!(canvas.finish());
            }
            if std::env::var_os("MORI_PARITY_GEOMETRY").is_some() {
                for dpi in [125, 150, 200] {
                    scaled_frame(
                        host,
                        1120,
                        752,
                        dpi as f32 / 100.,
                        &format!("dpi{dpi}-todo.png"),
                    );
                }
            }
            show(host, "todo");
            assert!(hit(host, Action::ManageLabels));
            host.select(Action::ManageLabels);
            assert!(host
                .app
                .borrow()
                .panel
                .as_ref()
                .is_some_and(Panel::managing_labels));
            host.select(Action::ClosePanel);
            click(host, Action::Insert('#'));
            frame(host, 1120, 750, "desktop-todo-details.png");
            click(host, Action::ClosePanel);
            let position = |a: Action| {
                host.app
                    .borrow()
                    .controls
                    .areas
                    .iter()
                    .find(|v| v.0 == a)
                    .unwrap()
                    .1
                    .y
            };
            assert!(host.paint());
            let y = position(Action::Revise(0));
            {
                let mut app = host.app.borrow_mut();
                app.items[1].metadata = Some(std::sync::Arc::new(planner::Details {
                    labels: vec!["核对".into(), "项目".into()],
                    person: String::new(),
                }));
                app.reindex();
            }
            frame(host, 1120, 750, "todo-inline-labels.png");
            assert!(host.app.borrow().file_rows.label_width(1) > 0.);
            {
                let mut app = host.app.borrow_mut();
                app.items[1].metadata = None;
                app.reindex();
            }
            assert!(host.paint());
            assert!(host.key(VK_DOWN, false));
            assert_eq!(host.app.borrow().controls.focus, Some(Action::Revise(0)));
            assert!(host.key(VK_DOWN, false));
            assert_eq!(host.app.borrow().controls.focus, Some(Action::Revise(1)));
            assert!(host.key(VK_ESCAPE, false));
            SetWindowTextW(host.edit, wide("整理下周工作计划").as_ptr());
            host.read_input();
            assert!(host.paint());
            assert_eq!(position(Action::Revise(0)), y);
            assert!(hit(host, Action::Save));
            SetWindowTextW(
                host.edit,
                wide("明天下午3点 汇报工作进展 #工作 @小林").as_ptr(),
            );
            host.read_input();
            assert!(host.paint());
            assert!(hit(host, Action::Dismiss));
            assert!((position(Action::Revise(0)) - y - 35.).abs() < 0.01);
            assert!(position(Action::Attach) < position(Action::Dismiss));
            frame(host, 1120, 750, "desktop-todo-composer.png");
            SetWindowTextW(host.edit, wide("").as_ptr());
            host.read_input();
            click(host, Action::Tools);
            frame(host, 1120, 750, "desktop-todo-fixed.png");
            option(host, "新建固定待办");
            frame(host, 1120, 750, "desktop-todo-start.png");
            option(host, "生效日期");
            frame(host, 420, 360, "small-effective-date.png");
            click(host, Action::ClosePanel);
            assert!(host
                .app
                .borrow()
                .panel
                .as_ref()
                .is_some_and(|p| p.title == "新建固定待办"));
            click(host, Action::ClosePanel);
            click(host, Action::Pending);
            frame(host, 1120, 750, "desktop-todo-pending.png");
            click(host, Action::PendingGroup(2));
            assert!(host.app.borrow().visible.is_empty());
            click(host, Action::PendingGroup(1));
            assert_eq!(host.app.borrow().visible.len(), 3);
            click(host, Action::Pending);
            host.app.borrow_mut().plan.labels.push("办公".into());
            click(host, Action::UseLabel(0));
            SetWindowTextW(host.edit, wide("确认进度").as_ptr());
            host.read_input();
            assert_eq!(host.app.borrow().draft.as_ref().unwrap().labels, ["办公"]);
            click(host, Action::UseLabel(0));
            assert!(host.app.borrow().draft.as_ref().unwrap().labels.is_empty());
            assert_eq!(host.app.borrow().input, "确认进度");
            click(host, Action::Page(Page::Clipboard));
            receipt(host);
            // Same wall-clock labels as the fixed +200 fixture on the
            // local calendar day. Never change the system clock.
            let now = planner::now();
            let clock = draft::local_time(now as u64).unwrap();
            let now = now
                + ((9 * 60 + 20) - i64::from(clock.wHour) * 60 - i64::from(clock.wMinute)) * 60_000;
            set_records(
                host,
                View {
                    rows: vec![
                        row(
                            "n",
                            "",
                            "会议记录：下周三之前完成双端页面走查。",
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
                    versions: ["n", "c", "l"].map(|id| (id.into(), [1, 0])).into(),
                    recording: true,
                    ..Default::default()
                },
            );
            show(host, "clipboard");
            assert!(host.paint());
            {
                let a = host.app.borrow();
                let url = Action::Record(B::Open(2));
                let icon = a.controls.areas.iter().find(|v| v.0 == url).unwrap().1;
                let (x, y) = icon.mid();
                assert!(icon.w <= 28.);
                assert_eq!(a.controls.pick(x, y), Some(url));
                assert_eq!(
                    a.controls.pick(x + 42., y),
                    Some(Action::Record(B::Copy(2)))
                );
                assert_eq!(
                    Host::context_action(&a, url),
                    Some(Action::Record(B::Context(2)))
                );
            }
            let reveal = host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .find(|(action, _)| *action == Action::Record(B::Reveal(0)))
                .unwrap()
                .1;
            assert!((96.0..=130.0).contains(&reveal.w));
            assert!(!hit(host, Action::Record(B::SecretMenu(0))));
            host.app.borrow_mut().controls.hot = Some(Action::Record(B::Reveal(0)));
            assert!(host.paint());
            assert!(hit(host, Action::Record(B::SecretMenu(0))));
            assert!(hit(host, Action::Record(B::PrivateCopy(0))));
            host.app.borrow_mut().controls.hot = None;
            click(host, Action::Record(B::Expand(1)));
            assert!(host.paint());
            assert_eq!(
                host.app
                    .borrow()
                    .controls
                    .areas
                    .iter()
                    .filter(|v| v.0 == Action::Record(B::Expand(1)))
                    .count(),
                1
            );
            let preview = host.excerpt.window.get();
            assert!(!preview.is_null());
            assert!(GetWindowLongW(preview, GWL_STYLE) & ES_READONLY != 0);
            let n = GetWindowTextLengthW(preview);
            SendMessageW(preview, EM_SETSEL, 6, 14);
            frame(host, 1120, 750, "desktop-clipboard-open.png");
            assert_eq!(GetWindowTextLengthW(preview), n);
            let mut a = 0u32;
            let mut b = 0u32;
            SendMessageW(
                preview,
                windows_sys::Win32::UI::Controls::EM_GETSEL,
                (&mut a as *mut u32) as usize,
                (&mut b as *mut u32) as isize,
            );
            assert_eq!((a, b), (6, 14));
            SendMessageW(preview, EM_SETSEL, 0, 0);
            click(host, Action::Record(B::Batch));
            assert!(host.paint());
            assert!(host.excerpt.window.get().is_null());
            frame(host, 1120, 750, "desktop-clipboard-batch-empty.png");
            assert!(!hit(host, Action::Record(B::Merge(false))));
            click(host, Action::Record(B::Select(2)));
            click(host, Action::Record(B::All));
            // Select all appends missing rows. Removing code leaves the
            // URL first and the note second, including after a failed copy.
            click(host, Action::Record(B::Select(1)));
            host.app.borrow_mut().finish_merge(false);
            assert!(host.app.borrow().records.batch());
            host.app.borrow_mut().error = None;
            frame(host, 1120, 750, "desktop-clipboard-batch.png");
            click(host, Action::Record(B::BatchDelete));
            assert!(host
                .app
                .borrow()
                .panel
                .as_ref()
                .unwrap()
                .title
                .contains("2 条"));
            frame(host, 1120, 750, "desktop-clipboard-batch-delete.png");
            option(host, "取消");
            assert!(host.app.borrow().records.batch());
            assert!(!hit(host, Action::Record(B::Reveal(0))));
            click(host, Action::Record(B::Merge(true)));
            clip::TEST_COPY.with(|v| {
                assert_eq!(
                    v.borrow().as_str(),
                    "https://example.com/review 会议记录：下周三之前完成双端页面走查。"
                )
            });
            click(host, Action::Page(Page::Favorites));
            receipt(host);
            let mut invoice = row(
                "invoice",
                "发票抬头",
                "青遥信息技术有限公司",
                Kind::Text,
                now,
            );
            invoice.category = "1".into();
            invoice.tags = "财务".into();
            let mut cmd = row(
                "run",
                "后台启动 API",
                "nohup python3 app.py > run.log 2>&1 &",
                Kind::Code,
                now - 60000,
            );
            cmd.category = "0".into();
            cmd.language = "bash".into();
            cmd.tags = "linux prod".into();
            cmd.uses = 1;
            cmd.last_used = now;
            let mut report = row("report", "每周工作简报模板", "", Kind::Text, now - 180000);
            report.category = "2".into();
            report.tags = "团队".into();
            report.file = Some(FileEntry {
                path: root.join("工作简报模板.docx"),
                managed: true,
                size: 2048,
            });
            set_records(
                host,
                View {
                    categories: [
                        ("常用脚本", 0x10b981),
                        ("常用文字", 0x3b82f6),
                        ("常用文件", 0xd97708),
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(i, (name, color))| Category {
                        id: i.to_string(),
                        name: name.into(),
                        color,
                    })
                    .collect(),
                    rows: vec![invoice, cmd, report],
                    hidden: vec![("hidden".into(), "财务系统登录信息".into(), now - 120000)],
                    private_info: [(
                        std::sync::Arc::from("hidden"),
                        library::PrivateInfo {
                            tags: "key".into(),
                            category: "1".into(),
                            ..Default::default()
                        },
                    )]
                    .into(),
                    ..Default::default()
                },
            );
            show(host, "favorites");
            {
                let mut app = host.app.borrow_mut();
                let target = |b| {
                    app.controls
                        .areas
                        .iter()
                        .find(|(a, _)| *a == Action::Record(b))
                        .unwrap()
                        .1
                };
                let copy = target(B::PrivateCopy(0));
                let reveal = target(B::Reveal(0));
                // Same geometry as the original favorite-reveal control.
                assert!((copy.x + copy.w - reveal.x).abs() < 0.01);
                assert_eq!((reveal.w, reveal.h), (34., 34.));
                assert_eq!(
                    app.controls.pick(reveal.mid().0, reveal.mid().1),
                    Some(Action::Record(B::Reveal(0)))
                );
                let reply = |token| library::Notice {
                    page: Page::Favorites,
                    token,
                    saved: false,
                    background: false,
                    result: Ok(Some(View {
                        private_copy: Some(library::PrivateCopy {
                            id: "hidden".into(),
                            stamp: now - 120000,
                            sequence: 42,
                            text: zeroize::Zeroizing::new("仅供测试".to_owned()),
                        }),
                        ..View::default()
                    })),
                };
                let token = app.records.token;
                app.library_reply(reply(token.wrapping_add(1)));
                assert!(app.intent.is_none());
                app.library_reply(reply(token));
                assert!(matches!(app.intent.take(), Some(Intent::CopyPrivate(_))));
                assert!(app.panel.is_none());
            }
            host.select(Action::Record(B::Category(1)));
            frame(host, 630, 585, "narrow-favorites-category.png");
            for (action, editing) in [(B::CategoryEdit(1), true), (B::CategoryRemove(1), false)] {
                let target = Action::Record(action);
                let point = host
                    .app
                    .borrow()
                    .controls
                    .areas
                    .iter()
                    .find(|v| v.0 == target)
                    .unwrap()
                    .1
                    .mid();
                assert_eq!(
                    host.app.borrow().controls.pick(point.0, point.1),
                    Some(target)
                );
                host.select(target);
                {
                    let a = host.app.borrow();
                    let panel = a.panel.as_ref().unwrap();
                    if editing {
                        assert_eq!(panel.text.as_deref(), Some("常用文字"));
                    } else {
                        assert!(panel.description.as_deref().unwrap().contains("常用文字"));
                    }
                }
                host.select(Action::ClosePanel);
                if editing {
                    frame(host, 420, 540, "narrow-favorites-category-small.png");
                }
            }
            host.select(Action::Record(B::Shelf(0)));
            host.app.borrow_mut().controls.hot = Some(Action::Record(B::Copy(1)));
            frame(host, 1120, 750, "desktop-favorites-hover.png");
            host.app.borrow_mut().controls.hot = None;
            frame(host, 1120, 750, "desktop-favorites.png");
            host.app.borrow_mut().activate(Action::Record(B::More(2)));
            frame(host, 1120, 750, "desktop-file-menu.png");
            assert!(hit(host, Action::Choice(0)));
            assert!(host.app.borrow().panel.as_ref().unwrap().anchor.is_some());
            host.select(Action::ClosePanel);
            host.select(Action::Record(B::Send(2, 987654)));
            assert_eq!(
                host.app.borrow().error,
                Some("手机连接已变化，请重新选择。")
            );
            host.app.borrow_mut().error = None;
            SetWindowTextW(host.edit, wide("常用脚本 linux api").as_ptr());
            host.read_input();
            assert!(host.paint());
            assert!(hit(host, Action::Record(B::Copy(1))));
            assert!(!hit(host, Action::Record(B::Copy(0))));
            assert!(!hit(host, Action::Record(B::Reveal(0))));
            SetWindowTextW(host.edit, wide("常用文字 key").as_ptr());
            host.read_input();
            assert!(host.paint());
            assert!(hit(host, Action::Record(B::Reveal(0))));
            assert!(hit(host, Action::Record(B::PrivatePin(0))));
            assert!(!hit(host, Action::Record(B::Copy(0))));
            click(host, Action::Record(B::Clear));
            click(host, Action::Record(B::Shelf(2)));
            assert!(host.paint());
            assert!(hit(host, Action::Record(B::Copy(1))));
            assert!(!hit(host, Action::Record(B::Copy(0))));
            host.app.borrow_mut().records.locate("report".into());
            assert_eq!(host.app.borrow().editor_text(), "每周工作简报模板");
            assert!(host.paint());
            assert!(hit(host, Action::Record(B::Copy(2))));
            click(host, Action::Page(Page::Devices));
            show(host, "connect");
            // A transfer backed by a real OOXML package. No OS file picker
            // or external viewer is involved in this read-only preview.
            let workbook = root.join("季度报表.xlsx");
            fs::write(&workbook, documents::worksheet_fixture()).unwrap();
            let hub = host.app.borrow().transfers.clone().unwrap();
            hub.prepare(&workbook).unwrap();
            host.app.borrow_mut().file_action(files::Button::Scope(2));
            assert!(host.paint());
            let row = host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .map(|v| v.0)
                .find(|v| matches!(v, Action::Files(files::Button::Row(_))))
                .expect("outgoing file");
            click(host, row);
            assert!(host.app.borrow().file_view.waiting_for_tap());
            host.message(WM_TIMER, FILE_TAP, 0);
            await_inspector(host);
            frame(host, 1120, 750, "desktop-inspector.png");
            frame(host, 630, 585, "narrow-inspector.png");
            click(host, Action::Preview(inspector::Button::Expand));
            frame(host, 1120, 750, "desktop-sheet.png");
            host.app
                .borrow_mut()
                .preview
                .as_mut()
                .unwrap()
                .verify_sheet();
            assert!(host.paint());
            let text = "项目,数量,备注\n".to_owned() + &"周会,3,\"跨行\n摘要\"\n".repeat(40);
            host.app
                .borrow_mut()
                .preview
                .as_mut()
                .unwrap()
                .sample_excerpt(&text);
            assert!(host.paint());
            host.app
                .borrow_mut()
                .preview
                .as_mut()
                .unwrap()
                .scroll(false, 300.);
            assert!(host.paint());
            host.app.borrow().preview.as_ref().unwrap().check_scrolled();
            let raw = "事项,内容\n记录,\"未完成的引号";
            host.app
                .borrow_mut()
                .preview
                .as_mut()
                .unwrap()
                .sample_excerpt(raw);
            assert!(host.paint());
            let excerpt = host.excerpt.window.get();
            assert!(!excerpt.is_null());
            assert_eq!(
                GetWindowTextLengthW(excerpt) as usize,
                raw.encode_utf16().count() + 1
            );
            assert!(GetWindowLongW(excerpt, GWL_STYLE) & ES_READONLY != 0);
            assert!(host.key(VK_ESCAPE, false));
            assert!(!host.app.borrow().preview.as_ref().unwrap().full);
            assert!(fs::metadata(&workbook).unwrap().len() > 100);
            click(host, Action::Page(Page::Settings));
            // The reference fixture explicitly displays the quiet state.
            host.app.borrow_mut().preferences.run.otp_sound = false;
            show(host, "settings");
            assert!(host.excerpt.window.get().is_null());
            // The fixture above last painted an offscreen narrow image.
            // Rebind the hit map to the live HWND before sending input.
            assert!(host.paint());
            let bar = host
                .app
                .borrow()
                .controls
                .scrollbar
                .bounds()
                .expect("settings thumb");
            let dpi = GetDpiForWindow(host.hwnd).max(96) as f32 / 96.;
            let point = |x: f32, y: f32| {
                ((x * dpi).round() as i16 as u16 as isize)
                    | (((y * dpi).round() as i16 as u16 as isize) << 16)
            };
            let (x, y) = bar.mid();
            host.message(WM_LBUTTONDOWN, 1, point(x, y));
            assert!(host.app.borrow().controls.scrollbar.held());
            host.message(WM_MOUSEMOVE, 1, point(x - 120., y + 58.));
            assert!(host.paint());
            let next = host.app.borrow().controls.scrollbar.bounds().unwrap();
            assert!((next.y - bar.y - 58.).abs() < 1.1, "{bar:?} -> {next:?}");
            host.message(WM_LBUTTONUP, 0, point(x - 120., y + 58.));
            let app = host.app.borrow();
            assert!(!app.controls.scrollbar.held() && app.panel.is_none());
            assert_eq!(app.route.page, Page::Settings);
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}
