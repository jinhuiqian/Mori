//! Exercise Win32 editor ownership with labels, a second field, and literal
//! inline edits. The clipboard is the thread-local test sink in clip.rs.
use super::*;
use panel::LabelAction;
use planner::{Change, Details, DetailsChange};

unsafe fn type_in(host: &Host, text: &str) {
    SetWindowTextW(host.edit, wide(text).as_ptr());
    host.read_input();
}
#[test]
#[ignore = "private Win32 desktop with a temporary task draft"]
fn blank_person_field_keeps_real_edit_focus_across_repaints() {
    use windows_sys::Win32::System::{StationsAndDesktops::*, Threading::GetCurrentThreadId};
    let name = format!("Mori-Person-{}", draft::id().unwrap());
    let base = std::env::temp_dir().join(&name);
    unsafe {
        let old = GetThreadDesktop(GetCurrentThreadId());
        let desk = CreateDesktopW(wide(&name).as_ptr(), null(), null(), 0, GENERIC_ALL, null());
        assert!(!desk.is_null() && SetThreadDesktop(desk) != 0);
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(base.clone()).unwrap();
            let h = &*win.0;
            receipt(h);
            ShowWindow(h.hwnd, SW_SHOWNOACTIVATE);
            SetActiveWindow(h.hwnd);
            type_in(h, "周会");
            click(h, Action::Insert('@'));
            for _ in 0..3 {
                assert!(h.paint());
            }
            assert_eq!(GetFocus(), h.edit);
            assert_ne!(IsWindowVisible(h.edit), 0);
            let prior = SetCursor(LoadCursorW(null_mut(), IDC_HAND));
            assert_eq!(
                SendMessageW(h.edit, WM_SETCURSOR, h.edit as usize, HTCLIENT as isize),
                1
            );
            assert_eq!(GetCursor(), LoadCursorW(null_mut(), IDC_IBEAM));
            SetCursor(prior);
            for ch in "同事".encode_utf16() {
                SendMessageW(h.edit, WM_CHAR, ch as usize, 1);
            }
            SendMessageW(h.edit, EM_SETSEL, 0, -1);
            SendMessageW(h.edit, WM_CHAR, 8, 1);
            assert!(h.paint());
            assert_eq!(GetWindowTextLengthW(h.edit), 0);
            assert_eq!(GetFocus(), h.edit);
            for ch in "小林".encode_utf16() {
                SendMessageW(h.edit, WM_CHAR, ch as usize, 1);
            }
            SendMessageW(h.edit, WM_KEYDOWN, VK_RETURN as usize, 1);
            let mut msg: MSG = zeroed();
            assert_ne!(
                PeekMessageW(&mut msg, h.hwnd, MOVE_FOCUS, MOVE_FOCUS, PM_REMOVE),
                0
            );
            DispatchMessageW(&msg);
            assert!(h.app.borrow().panel.is_none());
            assert_eq!(h.app.borrow().draft.as_ref().unwrap().person, "小林");
            assert_eq!(h.app.borrow().input, "周会");
            assert_eq!(GetFocus(), h.edit);
            assert!(h.app.borrow().edit_focused);
            assert_eq!(GetWindowTextLengthW(h.edit), 2);
            // Clicking the close button with an empty draft must not
            // briefly switch back to the inactive placeholder layout.
            type_in(h, "");
            click(h, Action::Insert('@'));
            type_in(h, "未保存");
            click(h, Action::ClosePanel);
            assert!(h.app.borrow().panel.is_none());
            assert!(h.app.borrow().input.is_empty());
            assert!(h.app.borrow().edit_focused);
            assert_eq!(GetWindowTextLengthW(h.edit), 0);
            assert_ne!(IsWindowVisible(h.edit), 0);
            assert_eq!(GetFocus(), h.edit);
            assert_eq!(h.app.borrow().draft_person, "小林");
            type_in(h, "准备会议");
            SendMessageW(h.edit, EM_SETSEL, 2, 2);
            click(h, Action::Insert('@'));
            type_in(h, "小李");
            click(h, Action::Choice(0));
            assert!(h.app.borrow().edit_focused);
            assert_eq!(h.app.borrow().draft_person, "小李");
            assert_eq!(h.app.borrow().input, "准备会议");
            assert_eq!(SendMessageW(h.edit, windows_sys::Win32::UI::Controls::EM_GETSEL, 0, 0), 0x20002);
            click(h, Action::Insert('@'));
            type_in(h, "未保存");
            SendMessageW(h.edit, WM_KEYDOWN, VK_ESCAPE as usize, 1);
            assert_ne!(PeekMessageW(&mut msg, h.hwnd, MOVE_FOCUS, MOVE_FOCUS, PM_REMOVE), 0);
            DispatchMessageW(&msg);
            assert!(h.app.borrow().panel.is_none());
            assert_eq!(h.app.borrow().draft_person, "小李");
            assert_eq!(GetFocus(), h.edit);
        }
        CoUninitialize();
        SetThreadDesktop(old);
        CloseDesktop(desk);
    }
    fs::remove_dir_all(base).unwrap()
}
unsafe fn hover(host: &Host) {
    host.app.borrow_mut().controls.hot = Some(Action::Revise(0));
    assert!(host.paint());
}
#[test]
fn sidebar_label_entry_preserves_composer_and_scrolled_controls() {
    let root = std::env::temp_dir().join(format!("mori-sidebar-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            type_in(host, "保留草稿和附件");
            click(host, Action::NewLabel);
            let field = host.tag.window.get();
            assert!(!field.is_null() && field != host.edit && host.app.borrow().panel.is_none());
            SetWindowTextW(field, wide(" Office ").as_ptr());
            assert!(host.paint());
            assert_eq!(host.app.borrow().task_rail.text, " Office ");
            SendMessageW(field, WM_KEYDOWN, VK_RETURN as usize, 0);
            let mut message = zeroed();
            assert_ne!(
                PeekMessageW(
                    &mut message,
                    host.hwnd,
                    tag_field::KEY,
                    tag_field::KEY,
                    PM_REMOVE
                ),
                0
            );
            DispatchMessageW(&message);
            assert!(host.app.borrow().busy);
            receipt(host);
            assert!(host.paint());
            assert!(host.app.borrow().plan.labels.iter().any(|s| s == "Office"));
            assert_eq!(host.app.borrow().input, "保留草稿和附件");
            assert!(host.app.borrow().task_rail.text.is_empty());
            click(host, Action::NewLabel);
            SetWindowTextW(host.tag.window.get(), wide("office").as_ptr());
            click(host, Action::CreateLabel);
            assert_eq!(host.app.borrow().task_rail.warning, Some("已有同名标签"));
            assert!(!host.app.borrow().busy);
            SetWindowTextW(host.tag.window.get(), wide("提交的标签").as_ptr());
            click(host, Action::CreateLabel);
            SetWindowTextW(host.tag.window.get(), wide("下一个标签").as_ptr());
            receipt(host);
            assert_eq!(host.app.borrow().task_rail.text, "下一个标签");
            SetFocus(host.hwnd);
            {
                let mut a = host.app.borrow_mut();
                a.plan.labels = (0..24).map(|i| format!("分类 {i}")).collect();
                a.task_rail.follow_input = true;
            }
            assert!(host.paint());
            let view = host.app.borrow().controls.rail_view.unwrap();
            assert!(view.1 > 0.);
            assert!(host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .any(|(a, _)| *a == Action::UseLabel(23)));
            frame(host, 1120, 750, "desktop-todo-labels-scroll.png");
            assert!(host.app.borrow().controls.label_edit.is_some());
            click(host, Action::UseLabel(23));
            assert_eq!(host.app.borrow().draft_labels, ["分类 23"]);
            assert_eq!(host.app.borrow().input, "保留草稿和附件");
            assert!(host.tag.window.get().is_null());
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn task_details_follow_selected_tags_and_preserve_the_draft() {
    let root = std::env::temp_dir().join(format!("mori-details-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            {
                let mut a = host.app.borrow_mut();
                a.motion = false;
                a.theme = Theme::Light;
            }
            for name in ["会议跟进", "客户资料", "本周", "设计评审"] {
                host.app
                    .borrow_mut()
                    .request(Command::Plan(Change::Label(name.into(), true)));
                receipt(host);
            }
            type_in(host, "整理周会纪要并发给同事");
            click(host, Action::Insert('@'));
            assert!(host.paint());
            assert_ne!(GetWindowLongW(host.edit, GWL_STYLE) as u32 & WS_VISIBLE, 0);
            type_in(host, "测试用户");
            type_in(host, "");
            assert!(host.paint());
            assert_ne!(GetWindowLongW(host.edit, GWL_STYLE) as u32 & WS_VISIBLE, 0);
            type_in(host, "@同事甲");
            assert!(host.key(VK_RETURN, true));
            assert!(host.app.borrow().panel.is_none());
            assert_eq!(host.app.borrow().draft.as_ref().unwrap().person, "同事甲");
            assert_eq!(host.app.borrow().input, "整理周会纪要并发给同事");
            click(host, Action::Insert('@'));
            type_in(host, "");
            click(host, Action::Choice(0));
            assert!(host.app.borrow().draft.as_ref().unwrap().person.is_empty());
            click(host, Action::Insert('#'));
            option(host, "设计评审");
            option(host, "应用");
            assert_eq!(
                host.app.borrow().draft.as_ref().unwrap().labels,
                ["设计评审"]
            );
            click(host, Action::Save);
            receipt(host);
            type_in(host, "另外一条未保存的草稿");
            hover(host);
            click(host, Action::TaskDetails(0));
            click(host, Action::Labels(LabelAction::Field(true)));
            type_in(host, "林 清");
            option(host, "保存");
            receipt(host);
            assert_eq!(
                host.app.borrow().items[0].metadata.as_ref().unwrap().person,
                "林 清"
            );
            assert_eq!(host.app.borrow().input, "另外一条未保存的草稿");
            type_in(host, "");
            hover(host);
            frame(host, 1120, 750, "desktop-todo-hover.png");
            click(host, Action::TaskDetails(0));
            frame(host, 1120, 750, "desktop-todo-meta.png");
            frame(host, 451, 366, "narrow-todo-meta.png");
            option(host, "客户资料");
            click(host, Action::ClosePanel);
            assert_eq!(
                host.app.borrow().items[0].metadata.as_ref().unwrap().labels,
                ["设计评审"]
            );
            hover(host);
            click(host, Action::TaskDetails(0));
            type_in(host, "客户 #华东");
            click(host, Action::Labels(LabelAction::Add));
            receipt(host);
            click(host, Action::Labels(LabelAction::Field(true)));
            assert_eq!(host.app.borrow().editor_text(), "林 清");
            type_in(host, "林 清 @办公室");
            click(host, Action::Labels(LabelAction::Field(false)));
            assert_eq!(host.app.borrow().editor_text(), "");
            type_in(host, "资");
            option(host, "保存");
            receipt(host);
            click(host, Action::Revise(0));
            assert_eq!(host.app.borrow().input, "整理周会纪要并发给同事");
            let day = host.app.borrow().items[0].day;
            type_in(host, "明天 9:30 **确认** #原文 @收件人");
            click(host, Action::Composer);
            receipt(host);
            {
                let app = host.app.borrow();
                let item = &app.items[0];
                assert_eq!(item.day, day);
                assert_eq!(item.minute, -1);
                assert_eq!(item.text, "明天 9:30 **确认** #原文 @收件人");
                let details = item.metadata.as_ref().unwrap();
                assert_eq!(details.person, "林 清 @办公室");
                assert_eq!(details.labels, ["设计评审", "客户 #华东"]);
                assert!(!app.plan.labels.iter().any(|label| label == "资"));
                assert_eq!(app.label_counts["客户 #华东"], 1);
            }
            hover(host);
            click(host, Action::TaskCopy(0));
            clip::TEST_COPY
                .with(|value| assert_eq!(&*value.borrow(), "明天 9:30 确认 #原文 @收件人"));
            assert!(host.app.borrow().copied_task.is_some());
            frame(host, 1120, 750, "desktop-todo-copied.png");
            host.app.borrow_mut().pick_day(day.add(1));
            assert!(host.app.borrow().label_counts.is_empty());
            assert!(host
                .app
                .borrow()
                .plan
                .labels
                .iter()
                .any(|label| label == "客户 #华东"));
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn task_details_change_only_the_touched_register() {
    let mut state = serde_json::json!({"rows":[],"labelCatalog":[],"clock":1});
    planner::register(
        &mut state,
        "task",
        "item",
        serde_json::json!({"content":"暂存","done":false}),
        1,
    )
    .unwrap();
    let before = state["rows"][0]["fields"].clone();
    let change = |labels: Vec<String>, person: &str| {
        Change::Details(Box::new(DetailsChange {
            id: "task".into(),
            routine: false,
            prior: Details::default(),
            value: Details {
                labels,
                person: person.into(),
            },
        }))
    };
    planner::apply(&mut state, change(vec!["QA #1".into()], ""), 2).unwrap();
    planner::apply(&mut state, change(vec![], "林 清"), 3).unwrap();
    assert_eq!(state["rows"][0]["fields"], before);
    assert_eq!(state["rows"][0]["details"]["labels"]["clock"], 2);
    let saved = state.clone();
    assert!(planner::apply(&mut state, change(vec![], "朱"), 4).is_err());
    assert!(planner::apply(&mut state, change(vec!["过期待办".into()], ""), 5).is_err());
    assert_eq!(saved, state);
}
