use super::*;
#[test]
fn pending_rows_open_edit_and_move_in_place() {
    let root = std::env::temp_dir().join(format!("mori-pending-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let window = create(root.clone()).unwrap();
            let host = &*window.0;
            receipt(host);
            let day = host.app.borrow().today;
            for (days, title) in [
                (0, "整理周会纪要并发给同事"),
                (-1, "核对合同中的付款时间"),
                (-2, "确认下周出差的高铁票"),
                (1, "检查本周报销单"),
            ] {
                host.app.borrow_mut().request(Command::Add(
                    Draft {
                        title: title.into(),
                        day: day.add(days).iso(),
                        minute: if days == 1 { 9 * 60 + 30 } else { -1 },
                        ..Default::default()
                    },
                    None,
                ));
                receipt(host);
            }
            host.app.borrow_mut().motion = false;
            click(host, Action::Pending);
            frame(host, 1120, 750, "desktop-pending-all.png");
            frame(host, 630, 585, "narrow-pending-all.png");
            assert!(host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .any(|(action, _)| *action == Action::TaskTime(3)));
            click(host, Action::TaskTime(3));
            assert!(host.app.borrow().panel.is_some());
            click(host, Action::ClosePanel);
            click(host, Action::PendingGroup(2));
            frame(host, 1120, 750, "desktop-pending-overdue.png");
            assert_eq!(host.app.borrow().visible.len(), 2);
            click(host, Action::PendingDay(1));
            click(host, Action::PendingDay(1));
            assert!(host.app.borrow().editing.is_some());
            frame(host, 1120, 750, "desktop-pending-edit.png");
            assert!(!host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .any(|(a, _)| *a == Action::Postpone(None)));
            // The inline editor must survive cancelling an accidental Escape
            // without losing selection, text or native undo.
            use windows_sys::Win32::UI::Controls::{EM_CANUNDO, EM_GETSEL};
            SendMessageW(host.edit, EM_SETSEL, 0, 0);
            SendMessageW(
                host.edit,
                EM_REPLACESEL,
                1,
                wide("待核实 ").as_ptr() as isize,
            );
            SendMessageW(host.edit, EM_SETSEL, 1, 3);
            click(host, Action::Cancel);
            frame(host, 630, 585, "pending-discard.png");
            SendMessageW(host.hwnd, WM_KEYDOWN, VK_ESCAPE as usize, 1 << 30);
            assert!(host.app.borrow().panel.is_some());
            option(host, "继续编辑");
            assert!(host.app.borrow().editor_text().starts_with("待核实 "));
            assert_eq!(SendMessageW(host.edit, EM_GETSEL, 0, 0), 1 | (3 << 16));
            assert_ne!(SendMessageW(host.edit, EM_CANUNDO, 0, 0), 0);
            click(host, Action::Cancel);
            option(host, "放弃修改");
            assert!(host.app.borrow().editing.is_none());
            click(host, Action::PendingDay(1));
            SendMessageW(host.hwnd, WM_TIMER, PENDING_TAP, 0);
            let id = host.app.borrow().items[1].id.clone();
            assert_eq!(host.app.borrow().located_task.as_ref(), Some(&id));
            assert_eq!(host.app.borrow().selected, day.add(-1));
            click(host, Action::Pending);
            assert_eq!(host.app.borrow().backlog.group, 2);
            assert_eq!(host.app.borrow().visible.len(), 2);
            click(host, Action::Postpone(None));
            receipt(host);
            let app = host.app.borrow();
            assert_eq!(app.backlog.overdue, 0);
            assert_eq!(app.backlog.today, 3);
            assert_eq!(app.items[3].day, day.add(1));
        }
        CoUninitialize()
    }
    fs::remove_dir_all(root).unwrap()
}
