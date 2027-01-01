use super::*;
use panel::TimeButton as T;
use planner::{Change, Repeat, Target};

fn native_point(host: &Host, tick: i32, minutes: bool) -> isize {
    let a = host.app.borrow();
    let area = a
        .controls
        .areas
        .iter()
        .find(|entry| entry.0 == Action::Clock(T::Value(tick, minutes)))
        .unwrap()
        .1;
    let scale = unsafe { GetDpiForWindow(host.hwnd) } as f32 / 96.;
    (area.mid().0 * scale).round() as isize | (((area.mid().1 * scale).round() as isize) << 16)
}

#[test]
fn task_reminder_hidden_native_clock_repeat_and_cancel() {
    let root = std::env::temp_dir().join(format!("mori-clock-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            let day = host.app.borrow().today;
            {
                let mut app = host.app.borrow_mut();
                app.motion = false;
                app.theme = Theme::Light;
                app.request(Command::Add(
                    Draft {
                        title: "整理周会纪要并发给同事".into(),
                        day: day.iso(),
                        minute: 570,
                        ..Default::default()
                    },
                    None,
                ));
            }
            receipt(host);
            // Match the Flutter fixture, which has no already-triggered notification.
            host.app.borrow_mut().alarm = None;
            frame(host, 1120, 750, "desktop-todo-schedule.png");
            click(host, Action::Options(0));
            frame(host, 1120, 750, "desktop-todo-rowmenu.png");
            assert!(!(0..8)
                .any(|i| host.app.borrow().panel.as_ref().unwrap().choice_name(i) == "安排时间"));
            host.select(Action::ClosePanel);
            click(host, Action::TaskTime(0));
            frame(host, 1120, 750, "desktop-todo-dial.png");
            frame(host, 420, 360, "narrow-todo-dial.png");
            click(host, Action::Clock(T::Field(false)));
            frame(host, 1120, 750, "desktop-todo-clockinput.png");
            let dpi = GetDpiForWindow(host.hwnd) as f32 / 96.;
            assert_eq!(host.font_size.get(), (32. * dpi).round() as i32);
            assert_ne!(GetWindowLongW(host.edit, GWL_STYLE) & ES_CENTER as i32, 0);
            SetWindowTextW(host.edit, wide("25").as_ptr());
            host.read_input();
            assert!(host.paint());
            assert!(!host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .any(|(a, _)| *a == Action::Clock(T::Apply)));
            host.select(Action::Clock(T::Apply));
            assert!(host.app.borrow().panel.is_some());
            assert_eq!(host.app.borrow().items[0].minute, 570);
            SetWindowTextW(host.edit, wide("22").as_ptr());
            host.read_input();
            click(host, Action::Clock(T::Field(true)));
            SetWindowTextW(host.edit, wide("03").as_ptr());
            host.read_input();
            click(host, Action::Clock(T::Apply));
            receipt(host);
            assert_eq!(host.app.borrow().items[0].minute, 22 * 60 + 3);
            assert!(host.paint());
            assert_eq!(GetWindowLongW(host.edit, GWL_STYLE) & ES_CENTER as i32, 0);
            // +200 TodoComposer uses LumaType.body (16 DIP), independent
            // of the time dialog's 32 DIP, centered numeric input.
            assert_eq!(host.app.borrow().route.page, Page::Todo);
            assert_eq!(host.font_size.get(), (16. * dpi).round() as i32);

            click(host, Action::TaskTime(0));
            assert!(host.paint());
            let a = native_point(host, 1, false);
            let b = native_point(host, 13, false);
            SendMessageW(host.hwnd, WM_LBUTTONDOWN, 0, a);
            SendMessageW(host.hwnd, WM_MOUSEMOVE, 1, b);
            SendMessageW(host.hwnd, WM_LBUTTONUP, 0, b);
            click(host, Action::Clock(T::Value(45, true)));
            frame(host, 1120, 750, "desktop-todo-clockminutes.png");
            click(host, Action::Clock(T::Apply));
            receipt(host);
            assert_eq!(host.app.borrow().items[0].minute, 13 * 60 + 45);
            click(host, Action::TaskTime(0));
            click(host, Action::Clock(T::Repeat(Repeat::Weekly)));
            assert!(!host.app.borrow().busy);
            frame(host, 1120, 750, "desktop-todo-repeat.png");
            click(host, Action::Clock(T::Apply));
            receipt(host);
            assert_eq!(host.app.borrow().plan.project(day.add(1)).len(), 0);
            assert_eq!(host.app.borrow().plan.project(day.add(7))[0].minute, 825);
            if host.app.borrow().hide_done {
                click(host, Action::Filter);
            }
            click(host, Action::Toggle(0));
            receipt(host);
            {
                let app = host.app.borrow();
                assert!(app.items[0].done && app.plan.project(day)[0].done);
                assert!(!app.plan.project(day.add(7))[0].done);
                let mark = app.days[day.day as usize];
                assert_eq!((mark.count, mark.incomplete), (1, false));
            }
            click(host, Action::Toggle(0));
            receipt(host);
            assert!(!host.app.borrow().items[0].done);
            assert!(host.app.borrow().days[day.day as usize].incomplete);
            click(host, Action::TaskTime(0));
            click(host, Action::Clock(T::Clear));
            receipt(host);
            assert!(host.app.borrow().plan.legacy.is_empty());
            assert_eq!(host.app.borrow().items[0].minute, -1);
            click(host, Action::Options(0));
            option(host, "安排时间");
            click(host, Action::Clock(T::Value(0, false)));
            click(host, Action::Clock(T::Repeat(Repeat::Weekdays)));
            click(host, Action::ClosePanel);
            assert_eq!(host.app.borrow().items[0].minute, -1);
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn task_reminder_opens_occurrence_and_protects_edits_and_late_clicks() {
    let root = std::env::temp_dir().join(format!("mori-reminder-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            let today = host.app.borrow().today;
            let day = today.add(-1);
            {
                let mut a = host.app.borrow_mut();
                a.motion = false;
                a.hide_done = true;
                a.request(Command::Add(
                    Draft {
                        title: "核对昨天的合同".into(),
                        day: day.iso(),
                        minute: 12,
                        ..Default::default()
                    },
                    None,
                ));
            }
            receipt(host);
            let alarm = host.app.borrow().alarm.clone().unwrap();
            assert_eq!(alarm.target.day, day);
            click(host, Action::Alarm);
            option(host, "查看待办");
            {
                let mut a = host.app.borrow_mut();
                assert_eq!(a.route.page, Page::Todo);
                assert_eq!(a.selected, day);
                assert!(a.panel.is_none() && a.hide_done);
                assert_eq!(a.visible.len(), 1);
                a.activate(Action::Revise(0));
                a.input = "合同有修改，待复核".into();
                a.editing.as_mut().unwrap().day = today;
                assert!(!a.open_alarm(&alarm));
                assert_eq!(a.input, "合同有修改，待复核");
                assert_eq!(a.editing.as_ref().unwrap().day, today);
                a.finish_edit();
                a.error = None;
                a.pick_day(today);
                a.input = "今天的草稿".into();
                a.draft_person = "林工".into();
                assert!(a.open_alarm(&alarm));
                assert_eq!(a.selected, day);
                assert!(a.input.is_empty() && a.draft_person.is_empty());
                a.pick_day(today);
                assert_eq!(a.input, "今天的草稿");
                assert_eq!(a.draft_person, "林工");
                a.input.clear();
                a.draft_person.clear();
                a.error = None;
                a.alarm_menu();
                a.alarm.as_mut().unwrap().at += 1;
            }
            option(host, "10 分钟后提醒");
            {
                let mut a = host.app.borrow_mut();
                assert!(!a.busy && a.error.is_some());
                a.error = None;
                // A daily legacy item snoozed late yesterday is not in today's projection.
                let mut base = a.items.remove(0);
                base.repeated = true;
                base.minute = 1439;
                let due = alarms::timestamp(&base).unwrap();
                let id = format!("{}_{}_{due}", base.id, base.version);
                a.plan.dates.insert(
                    id,
                    planner::DayRecord {
                        action: "snooze".into(),
                        due,
                        at: due + 600_000,
                        ..Default::default()
                    },
                );
                a.plan.legacy.push((base, 1 << (day.weekday() - 1)));
                a.refresh_alarm();
                let snooze = a.alarm.as_ref().unwrap();
                assert_eq!(snooze.target.day, day);
                assert_eq!(snooze.at, due + 600_000);
            }
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn due_reminders_keep_other_occurrences_available_after_one_answer() {
    let root = std::env::temp_dir().join(format!("mori-alerts-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let h = &*win.0;
            receipt(h);
            let day = h.app.borrow().today.add(-1);
            for (minute, title) in [
                (600, "核对合同附件"),
                (745, "向客户确认交付时间"),
                (870, "核对合同附件"),
            ] {
                h.app.borrow_mut().request(Command::Add(
                    Draft {
                        title: title.into(),
                        minute,
                        day: day.iso(),
                        ..Default::default()
                    },
                    None,
                ));
                receipt(h);
            }
            let first = h.app.borrow().alarm.clone().unwrap();
            assert_eq!(h.app.borrow().alarm_count, 3);
            click(h, Action::Alarm);
            frame(h, 1120, 750, "reminders-due.png");
            frame(h, 420, 395, "reminders-small.png");
            {
                let a = h.app.borrow();
                assert_eq!(
                    a.controls
                        .areas
                        .iter()
                        .filter(|(op, _)| matches!(op, Action::Choice(_)))
                        .count(),
                    12
                );
            }
            let snooze = h
                .app
                .borrow()
                .panel
                .as_ref()
                .unwrap()
                .entry_index("10 分钟后提醒，昨天 12:25");
            click(h, Action::Choice(snooze));
            receipt(h);
            {
                let a = h.app.borrow();
                assert_eq!(a.alarm_count, 2);
                assert_eq!(a.alarm.as_ref(), Some(&first));
                assert!(a.panel.as_ref().is_some_and(panel::Panel::is_reminder_list));
                assert!(a.next_alarm > planner::now());
            }
            option(h, "完成，昨天 10:00");
            receipt(h);
            assert_eq!(h.app.borrow().alarm_count, 1);
            option(h, "查看待办");
            assert_eq!(h.app.borrow().selected, day);
            assert!(h.app.borrow().panel.is_none());
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn workspace_task_arrivals_resume_after_saving_and_respect_composer_day() {
    let root = std::env::temp_dir().join(format!("mori-arrival-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            let today = host.app.borrow().today;
            {
                let mut a = host.app.borrow_mut();
                a.motion = false;
                a.request(Command::Add(
                    Draft {
                        title: "出差清单".into(),
                        day: today.iso(),
                        minute: -1,
                        ..Default::default()
                    },
                    None,
                ));
            }
            receipt(host);
            let id = host.app.borrow().items[0].id.clone();
            click(host, Action::Revise(0));
            SetWindowTextW(host.edit, wide("出差清单更新").as_ptr());
            host.visit_workspace(Page::Todo, Some(quick::Arrival::Pending));
            assert!(host.app.borrow().after_save.is_some());
            receipt(host);
            assert!(host.app.borrow().pending);
            assert_eq!(host.app.borrow().items[0].text, "出差清单更新");
            host.visit_workspace(Page::Todo, Some(quick::Arrival::Pending));
            assert!(host.app.borrow().pending);
            host.visit_workspace(Page::Todo, Some(quick::Arrival::Todo(id, today)));
            assert!(!host.app.borrow().pending);
            SetWindowTextW(host.edit, wide("只处理今天的草稿").as_ptr());
            SendMessageW(host.edit, EM_SETSEL, 3, 5);
            host.visit_workspace(
                Page::Todo,
                Some(quick::Arrival::Todo(String::new(), today.add(-1))),
            );
            assert_eq!(host.app.borrow().selected, today.add(-1));
            assert!(host.app.borrow().input.is_empty());
            SetWindowTextW(host.edit, wide("昨天的草稿").as_ptr());
            host.select(Action::Today);
            assert_eq!(host.app.borrow().input, "只处理今天的草稿");
            assert_eq!(
                SendMessageW(host.edit, windows_sys::Win32::UI::Controls::EM_GETSEL, 0, 0),
                3 | (5 << 16)
            );
            assert!(host.app.borrow().error.is_none());
            host.visit_workspace(
                Page::Todo,
                Some(quick::Arrival::Todo(String::new(), today.add(-1))),
            );
            assert_eq!(host.app.borrow().input, "昨天的草稿");
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn task_reminder_receipt_cannot_overwrite_remote_snooze_or_completion() {
    use serde_json::json;
    let mut state = json!({"clock":2,"rows":[],"labelCatalog":[]});
    let day = Day::new(2026, 12, 24).unwrap();
    planner::register(
        &mut state,
        "task",
        "item",
        json!({"done":false,
        "schedule":{"day":day.iso(),"minute":10,"repeat":"once","zone":"UTC"}}),
        2,
    )
    .unwrap();
    let target = Target {
        id: "task".into(),
        day,
        version: "2-1".into(),
    };
    let due = 1798071000000;
    let snoozed = due + 600000;
    let cmd = |op, time, shown| Change::Resolve(target.clone(), op, due, time, Some(shown));
    planner::apply(&mut state, cmd("snooze", snoozed, due), 3).unwrap();
    let saved = state.clone();
    assert!(planner::apply(&mut state, cmd("complete", snoozed, due), 4).is_err());
    assert_eq!(state, saved);
    planner::apply(&mut state, cmd("dismiss", snoozed + 1, snoozed), 4).unwrap();
    assert!(planner::apply(&mut state, cmd("snooze", snoozed + 600000, snoozed), 5).is_err());
}

#[test]
fn task_reminder_does_not_overwrite_newer_timings_or_reset_done() {
    use serde_json::json;
    let mut state = json!({"clock":2,"rows":[],"labelCatalog":[]});
    planner::register(
        &mut state,
        "task",
        "item",
        json!({"done":true,
        "schedule":{"day":"2026-12-17","minute":500,"repeat":"weekly","zone":"UTC"}}),
        2,
    )
    .unwrap();
    let target = Target {
        id: "task".into(),
        day: Day::new(2026, 12, 24).unwrap(),
        version: "2-1".into(),
    };
    planner::apply(
        &mut state,
        Change::Time(target.clone(), 555, Repeat::Weekdays),
        3,
    )
    .unwrap();
    let row = &state["rows"][0];
    assert_eq!(row["fields"]["done"]["value"], true);
    assert_eq!(
        row["fields"]["schedule"]["value"],
        json!({"day":"2026-12-17","minute":555,"repeat":"weekdays","zone":"UTC"})
    );
    assert!(planner::apply(&mut state, Change::Time(target, -1, Repeat::Once), 4).is_err());
}
