//! Isolated native window. No global hooks, foreground changes, clipboard or
//! application profile. Select controls at their rendered positions.
use super::*;
use crate::workspace::desktop::store::upgrade_fixture::remove_checkpoint;

// A previous test can leave process-wide COM helpers on the default
// desktop. Start the private desktop cases with fresh Win32 state.
pub(super) fn fresh_desktop_process() -> bool {
    use std::os::windows::process::CommandExt;
    let thread = std::thread::current();
    let case = thread.name().unwrap();
    assert!(case.starts_with("workspace::desktop::window::"));
    const MARKER: &str = "MORI_PRIVATE_DESKTOP_CASE";
    if std::env::var(MARKER).as_deref() == Ok(case) {
        return false;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", case, "--test-threads=1", "--color", "never"])
        .env(MARKER, case)
        .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
        .output()
        .unwrap();
    let log = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && log.contains("test result: ok. 1 passed;"),
        "{log}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    true
}
mod acceptance;
mod attachments;
mod backlog;
mod collections;
mod details;
mod media;
mod parity;
mod storage;
mod timing;
mod transfers;
use std::{fs, time::Duration};
pub(super) unsafe fn receipt(host: &Host) {
    receipt_until(host, |_| true);
}
unsafe fn receipt_until(host: &Host, done: impl Fn(&App) -> bool) {
    let until = Instant::now() + Duration::from_secs(6);
    let mut msg = zeroed();
    loop {
        if PeekMessageW(&mut msg, host.hwnd, READY, READY, PM_REMOVE) != 0 {
            DispatchMessageW(&msg);
            let app = host.app.borrow();
            assert_eq!(app.error, None);
            if done(&app) {
                break;
            }
        }
        assert!(Instant::now() < until, "worker timeout");
        std::thread::sleep(Duration::from_millis(5));
    }
}
unsafe fn click(host: &Host, action: Action) {
    if let Action::Shots(history::Button::Copy(i) | history::Button::Delete(i)) = action {
        host.app.borrow_mut().controls.hot = Some(Action::Shots(history::Button::View(i)));
    }
    use records::Button as B;
    if let Action::Record(B::Pin(i) | B::Collect(i) | B::Delete(i) | B::Edit(i)) = action {
        host.app.borrow_mut().controls.hot = Some(Action::Record(B::Copy(i)));
    }
    assert!(host.paint());
    let at = host
        .app
        .borrow()
        .controls
        .areas
        .iter()
        // Prefer the visible button over a dialog's outside-dismiss layer.
        .rev()
        .find(|(a, b)| {
            *a == action && host.app.borrow().controls.pick(b.mid().0, b.mid().1) == Some(action)
        })
        .unwrap_or_else(|| panic!("missing {action:?}"))
        .1
        .mid();
    let dpi = GetDpiForWindow(host.hwnd) as f32 / 96.;
    let lp = (at.0 * dpi).round() as isize | (((at.1 * dpi).round() as isize) << 16);
    for msg in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
        SendMessageW(host.hwnd, msg, 0, lp);
    }
}
fn frame(host: &Host, w: i32, h: i32, name: &str) {
    scaled_frame(host, w, h, 1., name)
}
fn scaled_frame(host: &Host, w: i32, h: i32, scale: f32, name: &str) {
    let (dw, dh) = (w as f32, h as f32);
    let w = (dw * scale).round() as i32;
    let h = (dh * scale).round() as i32;
    let mut c = Canvas::new(w, h, scale, &font_root()).unwrap();
    let mut a = host.app.borrow_mut();
    let p = Colors::new(a.dark());
    c.start(p.canvas);
    // WM_ACTIVATE may have restored system motion while selecting a real
    // control. Static comparisons always capture the settled surface.
    let motion = std::mem::replace(&mut a.motion, false);
    a.edit_focused = unsafe { GetFocus() == host.edit } && a.panel.is_none() && !a.editing_fav();
    a.draw(
        &mut c,
        dw,
        dh,
        (false, 0, false),
        Instant::now() + Duration::from_secs(1),
    );
    a.motion = motion;
    assert!(c.finish());
    for (_, rect) in &a.controls.areas {
        assert!(
            rect.x >= 0.
                && rect.y >= 0.
                && rect.x + rect.w <= dw + 0.01
                && rect.y + rect.h <= dh + 0.01,
            "out of bounds {rect:?}"
        );
    }
    let Some(dir) = std::env::var_os("MORI_DESKTOP_TEST_FRAMES") else {
        return;
    };
    let dir = PathBuf::from(dir);
    if std::env::var_os("MORI_PARITY_GEOMETRY").is_some() {
        let boxes = a
            .controls
            .areas
            .iter()
            .map(|(a, b)| serde_json::json!([format!("{a:?}"), b.x, b.y, b.w, b.h]))
            .collect::<Vec<_>>();
        let edit = a.controls.edit.map(|r| [r.x, r.y, r.w, r.h]);
        let details =
            serde_json::json!({"actions":boxes,"edit":edit,"dpi":scale,"width":dw,"height":dh});
        fs::write(
            dir.join(name).with_extension("json"),
            serde_json::to_vec(&details).unwrap(),
        )
        .unwrap();
    }
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    unsafe {
        // Synthetic workspace frames normally come from Direct2D. Include
        // its real, separate Win32 editor for draft and caret layout checks.
        if let Some(b) = a.controls.edit.filter(|_| {
            (!a.editor_text().is_empty() || (a.edit_focused && a.controls.edit_hint.is_some()))
                && !a.protected_input()
        }) {
            let previous = host.edit_tint.replace(a.controls.edit_tint);
            let prior_hint = host.edit_hint.replace(a.controls.edit_hint);
            let old = host.dark.replace(a.dark());
            let shown = GetWindowLongW(host.edit, GWL_STYLE) as u32 & WS_VISIBLE != 0;
            host.place(
                Some(b),
                scale,
                true,
                a.panel.as_ref().and_then(Panel::clock_typing).is_some(),
                a.editor_size(),
                a.protected_input(),
                a.monospace_input(),
            );
            let saved = SaveDC(c.dc());
            let px = |v: f32| (v * scale).round() as i32;
            SetViewportOrgEx(c.dc(), px(b.x), px(b.y), null_mut());
            IntersectClipRect(c.dc(), 0, 0, px(b.w), px(b.h));
            SendMessageW(
                host.edit,
                WM_PRINTCLIENT,
                c.dc() as usize,
                (PRF_CLIENT | PRF_ERASEBKGND) as isize,
            );
            RestoreDC(c.dc(), saved);
            host.dark.set(old);
            host.edit_tint.set(previous);
            host.edit_hint.set(prior_hint);
            if !shown {
                ShowWindow(host.edit, SW_HIDE);
            }
        }
        // Match the presented window on every frame, including when a
        // previously visible text child has to be removed.
        host.excerpt.sync(host, &a, scale);
        host.excerpt.print(c.dc());
        GdiFlush();
        let mut info: BITMAP = zeroed();
        let size = size_of::<BITMAP>() as i32;
        assert_eq!(
            GetObjectW(
                GetCurrentObject(c.dc(), OBJ_BITMAP as u32),
                size,
                (&mut info as *mut BITMAP).cast()
            ),
            size
        );
        assert_eq!(info.bmWidthBytes, w * 4);
        assert!(!info.bmBits.is_null());
        for p in std::slice::from_raw_parts(info.bmBits.cast::<u8>(), (w * h * 4) as usize)
            .chunks_exact(4)
        {
            rgb.extend_from_slice(&[p[2], p[1], p[0]]);
        }
    }
    let file = fs::File::create(dir.join(name)).unwrap();
    let mut encoder = png::Encoder::new(file, w as u32, h as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&rgb)
        .unwrap();
}

unsafe fn collection_roundtrip(host: &Host) {
    use records::Button::*;
    let button = Action::Record;
    click(host, Action::Page(Page::Devices));
    assert_eq!(host.app.borrow().route.page, Page::Files);
    frame(host, 420, 360, "pairing.png");
    assert!(host.app.borrow().peer.is_none());
    click(host, Action::Page(Page::Clipboard));
    // The old page returns after the user has already left it.
    click(host, Action::Page(Page::Todo));
    receipt(host);
    assert_eq!(host.app.borrow().route.page, Page::Todo);
    click(host, Action::Page(Page::Clipboard));
    receipt(host);
    for text in [
        "https://example.org/project",
        "项目说明",
        "https://example.org/project",
    ] {
        host.app
            .borrow_mut()
            .request_library(library::Op::Fixture(text.into()));
        receipt(host)
    }
    assert!(host.app.borrow().copy_target(2).is_none());
    let i = if host.app.borrow().copy_target(0).unwrap().as_ref() == "项目说明" {
        0
    } else {
        1
    };
    click(host, button(Pin(i)));
    receipt(host);
    click(host, button(Copy(0)));
    clip::TEST_COPY.with(|v| assert_eq!(v.borrow().as_str(), "项目说明"));
    click(host, Action::Tools);
    option(host, "记录设置");
    click(host, button(Recording));
    receipt(host);
    host.app
        .borrow_mut()
        .request_library(library::Op::Fixture("不要保存".into()));
    receipt(host);
    assert!(host.app.borrow().copy_target(2).is_none());
    click(host, button(Recording));
    receipt(host);
    click(host, button(ClipSettings));
    SetWindowTextW(host.edit, wide("项目").as_ptr());
    host.read_input();
    assert!(host.paint());
    assert!(!host
        .app
        .borrow()
        .controls
        .areas
        .iter()
        .any(|x| x.0 == button(Copy(1))));
    click(host, button(Clear));
    frame(host, 1050, 630, "clipboard.png");
    SendMessageW(host.hwnd, WM_WTSSESSION_CHANGE, 7, 0);
    assert!(host.app.borrow().controls.areas.is_empty());
    host.select(button(Copy(1)));
    clip::TEST_COPY.with(|v| assert_eq!(v.borrow().as_str(), "项目说明"));
    SendMessageW(host.hwnd, WM_WTSSESSION_CHANGE, 8, 0);
    receipt(host);
    click(host, button(Collect(0)));
    receipt(host);
    click(host, button(Delete(1)));
    frame(host, 1120, 750, "desktop-undo.png");
    click(host, button(Undo));
    assert!(host.paint());
    assert!(host
        .app
        .borrow()
        .controls
        .areas
        .iter()
        .any(|v| v.0 == button(Copy(1))));
    click(host, button(Delete(1)));
    let privacy = host.privacy.clone();
    assert!(host
        .app
        .borrow_mut()
        .commit_removals(Instant::now(), privacy.clone())
        .is_some());
    KillTimer(host.hwnd, REMOVE_CLIPS);
    host.app
        .borrow_mut()
        .commit_removals(Instant::now() + Duration::from_secs(6), privacy);
    receipt(host);
    click(host, Action::Page(Page::Favorites));
    receipt(host);
    assert_eq!(
        host.app.borrow().copy_target(0).as_deref(),
        Some("项目说明")
    );
    click(host, button(New));
    frame(host, 1120, 750, "desktop-favorite-edit.png");
    frame(host, 420, 360, "small-favorite-edit.png");
    click(host, button(Field(records::Field::Title)));
    SetWindowTextW(host.edit, wide("脚本示例").as_ptr());
    click(host, button(Field(records::Field::Tags)));
    SetWindowTextW(host.edit, wide("工具，测试").as_ptr());
    click(host, button(Field(records::Field::Content)));
    SetWindowTextW(host.edit, wide("let foo = 1;").as_ptr());
    host.read_input();
    click(host, button(Script));
    frame(host, 1120, 750, "desktop-favorite-script.png");
    assert!(host.app.borrow().monospace_input());
    click(host, button(File));
    frame(host, 1120, 750, "desktop-favorite-file.png");
    click(host, button(Script));
    click(host, button(Field(records::Field::Content)));
    assert_eq!(host.app.borrow().editor_text(), "let foo = 1;");
    click(host, button(Language));
    option(host, "JAVASCRIPT");
    click(host, button(Save));
    receipt(host);
    click(host, button(Edit(0)));
    SetWindowTextW(host.edit, wide("let foo = 2;").as_ptr());
    host.read_input();
    click(host, button(Save));
    receipt(host);
    click(host, button(Pin(0)));
    receipt(host);
    click(host, button(Copy(0)));
    receipt(host);
    clip::TEST_COPY.with(|v| assert_eq!(v.borrow().as_str(), "let foo = 2;"));
    frame(host, 420, 360, "favorites.png");
    click(host, button(Delete(0)));
    option(host, "删除");
    receipt(host);
    assert_eq!(
        host.app.borrow().copy_target(0).as_deref(),
        Some("项目说明")
    );
}
unsafe fn option(host: &Host, label: &str) {
    let i = host.app.borrow().panel.as_ref().unwrap().entry_index(label);
    click(host, Action::Choice(i))
}
#[test]
fn replacing_a_phone_with_the_same_name_never_reuses_its_identity() {
    use devices::{Book, Edit};
    let name = "工作手机📱".repeat(5);
    let first = Book::default().change(Edit::Add(name.clone())).unwrap();
    let old = first.current.clone();
    let one = first
        .change(Edit::Archive)
        .unwrap()
        .change(Edit::Add(name.clone()))
        .unwrap();
    assert!(one
        .change(Edit::Rename(one.current.clone(), name.clone()))
        .is_ok());
    assert!(one.change(Edit::Add(name.clone())).is_err());
    assert_ne!(one.current, old);
    assert!(!one.active(&old));
    assert_eq!(one.label(), name);
    assert_eq!(one.count(), 1);
}

#[test]
fn device_row_can_pause_and_resume_without_choosing_ip() {
    let root = std::env::temp_dir().join(format!("mori-device-menu-{}", draft::id().unwrap()));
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
                a.change_device(devices::Edit::Add("工作手机".into()));
            }
            receipt(h);
            {
                let mut a = h.app.borrow_mut();
                a.link_allowed = true;
                a.request(Command::Start(std::net::Ipv4Addr::LOCALHOST));
            }
            receipt(h);
            click(h, Action::Page(Page::Devices));
            h.app.borrow().peer.as_ref().unwrap().sample_device();
            click(h, Action::ManageDevices);
            frame(h, 1200, 800, "device-connected.png");
            option(h, "设备选项");
            frame(h, 1200, 800, "device-options.png");
            option(h, "移除手机");
            frame(h, 420, 350, "device-disconnect-choice.png");
            option(h, "取消");
            assert!(h.app.borrow().peer.is_some());
            click(h, Action::ManageDevices);
            option(h, "设备选项");
            option(h, "暂停同步");
            receipt(h);
            assert!(h.app.borrow().peer.is_none());
            click(h, Action::ManageDevices);
            frame(h, 1200, 800, "device-paused.png");
            option(h, "恢复同步");
            receipt(h);
            assert!(h.app.borrow().peer.is_some());
            assert!(h.app.borrow().panel.is_none());
            click(h, Action::Files(files::Button::Page(false)));
            assert!(h
                .app
                .borrow()
                .panel
                .as_ref()
                .unwrap()
                .followed_endpoint()
                .is_some());
            h.app.borrow().peer.as_ref().unwrap().sample_device();
            h.message(link::CHANGED, 0, 0);
            assert!(h.app.borrow().panel.is_none());
            click(h, Action::ManageDevices);
            option(h, "设备选项");
            option(h, "移除手机");
            option(h, "移除手机");
            receipt(h);
            assert!(!h.app.borrow().paired);
            assert_eq!(h.app.borrow().book.count(), 0);
        }
        CoUninitialize()
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn task_routine_inline_checks_and_attachments() {
    let root = std::env::temp_dir().join(format!("mori-checklist-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            routines(host, &root)
        }
        CoUninitialize()
    }
    fs::remove_dir_all(root).unwrap();
}
unsafe fn routines(host: &Host, root: &std::path::Path) {
    click(host, Action::Tools);
    option(host, "新建固定待办");
    SetWindowTextW(host.edit, wide("工作日收尾").as_ptr());
    option(host, "工作日");
    option(host, "每天");
    option(host, "定时提醒");
    frame(host, 1120, 750, "fixed-reminder-dial.png");
    click(host, Action::Clock(panel::TimeButton::Field(false)));
    SetWindowTextW(host.edit, wide("08:35").as_ptr());
    click(host, Action::Clock(panel::TimeButton::Apply));
    assert_eq!(host.app.borrow().editor_text(), "工作日收尾");
    assert!(host.app.borrow().plan.rules.is_empty());
    option(host, "定时提醒");
    click(host, Action::ClosePanel);
    assert_eq!(host.app.borrow().editor_text(), "工作日收尾");
    option(host, "检查清单");
    SetWindowTextW(host.edit, wide("回邮件\r\n核对清单").as_ptr());
    option(host, "保存");
    frame(host, 1000, 640, "routine.png");
    option(host, "保存");
    receipt(host);
    assert_eq!(host.app.borrow().visible.len(), 1);
    frame(host, 1120, 750, "desktop-todo-checklist.png");
    frame(host, 546, 548, "narrow-todo-checklist.png");
    assert!(host
        .app
        .borrow()
        .controls
        .areas
        .iter()
        .all(|(a, _)| *a != Action::Toggle(0)));
    click(host, Action::CheckItem(0, 0));
    receipt(host);
    assert!(host.app.borrow().panel.is_none());
    frame(host, 1120, 750, "desktop-todo-checked.png");
    click(host, Action::CheckItem(0, 1));
    receipt(host);
    assert_eq!(host.app.borrow().done, 1);
    frame(host, 1120, 750, "desktop-todo-collapsed.png");
    assert!(host
        .app
        .borrow()
        .controls
        .areas
        .iter()
        .all(|(a, _)| !matches!(a, Action::CheckItem(0, _))));
    click(host, Action::Checklist(0));
    assert!(host.paint());
    assert!(host
        .app
        .borrow()
        .controls
        .areas
        .iter()
        .any(|(a, _)| *a == Action::CheckItem(0, 1)));
    click(host, Action::Options(0));
    option(host, "添加当天备注");
    SetWindowTextW(host.edit, wide("完毕").as_ptr());
    option(host, "保存");
    receipt(host);
    let today = host.app.borrow().selected;
    let rule = host.app.borrow().plan.rules.values().next().unwrap()[0].clone();
    assert_eq!(rule.minute, 515);
    let mut later = rule.clone();
    later.effective = today.add(1).iso();
    later.content = "更新后的收尾".into();
    let later = host.app.borrow().plan.edit_rule(later);
    host.app
        .borrow_mut()
        .request(Command::Plan(planner::Change::Rule(later)));
    receipt(host);
    let app = host.app.borrow();
    assert_eq!(app.plan.project(today)[0].text, "工作日收尾");
    assert!(app.plan.project(today)[0].done);
    assert_eq!(app.plan.project(today.add(1))[0].text, "更新后的收尾");
    assert!(!app.plan.project(today.add(1))[0].done);
    drop(app);
    click(host, Action::Tools);
    frame(host, 1120, 750, "fixed-manager-active.png");
    option(host, "后续调整（1）");
    frame(host, 1120, 750, "fixed-manager-future.png");
    click(host, Action::Choice(2));
    assert_eq!(host.app.borrow().editor_text(), "更新后的收尾");
    click(host, Action::ClosePanel);
    click(host, Action::Tools);
    click(host, Action::Choice(1));
    assert_eq!(host.app.borrow().editor_text(), "工作日收尾");
    option(host, "查看将被覆盖的调整");
    frame(host, 1120, 750, "fixed-edit-impact.png");
    frame(host, 420, 360, "fixed-edit-short.png");
    option(host, "删除固定待办");
    option(host, "取消");
    assert_eq!(host.app.borrow().editor_text(), "工作日收尾");
    click(host, Action::ClosePanel);
    assert_eq!(
        host.app.borrow().plan.project(today.add(1))[0].text,
        "更新后的收尾"
    );
    let source = root.join("fixture.txt");
    fs::write(&source, b"original").unwrap();
    host.app
        .borrow_mut()
        .request(Command::Plan(planner::Change::DayFiles(
            rule.target(today),
            vec![source.clone()],
        )));
    receipt(host);
    let file = host.app.borrow().plan.files.values().next().unwrap()[0].clone();
    {
        let mut previews = documents::Previews::default();
        let path = previews.open(root, &file).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert!(fs::write(&path, b"incorrect").is_err());
        // Saturate both slots before switching from an abandoned preview to
        // a real attachment. A single completion must wake the latest one.
        let busy = inspector::hold_readers();
        for target in [root.join("abandoned.txt"), path.clone()] {
            host.app.borrow_mut().inspect(
                inspector::Origin::Task(file.clone()),
                target,
                file.name.clone(),
                file.size,
                Some(file.sha.clone()),
            );
        }
        drop(busy);
        await_inspector(host);
        host.app.borrow_mut().preview = None;
        drop(previews);
        assert!(!path.exists());
        fs::remove_dir(root.join("todo/preview")).unwrap();
    }
    let dest = root.join("copied.txt");
    host.app
        .borrow_mut()
        .request(Command::SaveFile(file, dest.clone().into()));
    receipt(host);
    assert_eq!(fs::read(&dest).unwrap(), b"original");
    fs::remove_file(dest).unwrap();
    let current = host.app.borrow().plan.edit_rule(rule);
    host.app
        .borrow_mut()
        .request(Command::Plan(planner::Change::Delete(current)));
    receipt(host);
    assert_eq!(fs::read(&source).unwrap(), b"original");
    fs::remove_file(source).unwrap();
    assert!(host.app.borrow().visible.is_empty());
}
unsafe fn await_inspector(host: &Host) {
    let mut message = zeroed();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !host
        .app
        .borrow()
        .preview
        .as_ref()
        .is_some_and(|s| s.loaded())
    {
        if PeekMessageW(
            &mut message,
            host.hwnd,
            inspector::READY,
            inspector::READY,
            PM_REMOVE,
        ) != 0
        {
            DispatchMessageW(&message);
        } else {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(Instant::now() < deadline, "inspector did not load");
    }
}
unsafe fn await_disk(host: &Host) {
    let until = Instant::now() + Duration::from_secs(6);
    let mut msg = zeroed();
    while host.app.borrow().disk.running() {
        if PeekMessageW(
            &mut msg,
            host.hwnd,
            disk::READY_DISK,
            disk::READY_DISK,
            PM_REMOVE,
        ) != 0
        {
            DispatchMessageW(&msg);
        } else {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(3));
        }
    }
}
#[track_caller]
unsafe fn wait_launcher(host: &Host, condition: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(4);
    while !condition() {
        assert!(Instant::now() < until, "native event timeout");
        let mut msg = zeroed();
        let w = host.launcher.current();
        if !w.is_null()
            && PeekMessageW(
                &mut msg,
                w,
                crate::window::REQUESTS,
                crate::window::REQUESTS,
                PM_REMOVE,
            ) != 0
            || PeekMessageW(&mut msg, host.hwnd, quick::DONE, launch::LOST, PM_REMOVE) != 0
        {
            DispatchMessageW(&msg);
        } else {
            std::thread::sleep(Duration::from_millis(6))
        }
    }
}

#[test]
fn disk_visit_preserves_the_todo_edit_and_composer() {
    let root = std::env::temp_dir().join(format!("mori-continue-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let h = &win.0;
            receipt(h);
            h.app.borrow_mut().motion = false;
            SetWindowTextW(h.edit, wide("准备核对").as_ptr());
            h.read_input();
            click(h, Action::Save);
            receipt(h);
            SetWindowTextW(h.edit, wide("未提交的草稿").as_ptr());
            h.read_input();
            click(h, Action::Revise(0));
            SetWindowTextW(h.edit, wide("已核对").as_ptr());
            h.select(Action::Page(Page::Disk));
            if h.app.borrow().after_save.is_some() {
                receipt(h);
            }
            await_disk(h);
            assert_eq!(h.app.borrow().route.page, Page::Disk);
            assert_eq!(h.app.borrow().items[0].text, "已核对");
            h.select(Action::Page(Page::Todo));
            assert_eq!(h.app.borrow().input, "未提交的草稿");
        }
        CoUninitialize();
    }
    fs::remove_file(root.join("todo/state.bin")).unwrap();
    fs::remove_file(root.join("workspace.lock")).unwrap();
    fs::remove_dir(root.join("todo")).unwrap();
    remove_checkpoint(&root, None);
    fs::remove_dir(root).unwrap();
}
#[test]
fn launcher_copy_never_replaces_a_later_clipboard_and_allows_immediate_retry() {
    let root = std::env::temp_dir().join(format!("mori-query-copy-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let h = &win.0;
            receipt(h);
            h.app.borrow_mut().motion = false;
            click(h, Action::Page(Page::Favorites));
            receipt(h);
            let body = "年终核对明细";
            h.app
                .borrow_mut()
                .request_library(library::Op::Save(None, body.into(), false));
            receipt(h);
            // In-process station only. The UI and native catalog worker still
            // perform the normal query, launch and completion round trip.
            assert!(clip::publish(h.hwnd, "旧内容", false, || true));
            h.toggle_launcher();
            let w = h.launcher.current();
            wait_launcher(h, || crate::window::native_test_state(w).2 > 0);
            let edit = crate::window::native_test_state(w).0;
            SetWindowTextW(edit, wide("年终核对").as_ptr());
            wait_launcher(h, || {
                crate::window::native_test_state(w).1.starts_with("fav:")
            });
            SendMessageW(edit, WM_KEYDOWN, VK_RETURN as usize, 0);
            assert_eq!(crate::window::mori_launcher_input(w) & 1, 0);
            h.pump_launcher(w);
            assert!(clip::publish(h.hwnd, "更晚的操作", false, || true));
            wait_launcher(h, || {
                h.launcher.current().is_null() || crate::window::mori_launcher_input(w) & 1 != 0
            });
            assert_eq!(
                clip::capture(clip::sequence(), false).unwrap().0,
                "更晚的操作"
            );
            assert_eq!(h.launcher.current(), w);
            SendMessageW(edit, WM_KEYDOWN, VK_RETURN as usize, 0);
            wait_launcher(h, || h.launcher.current().is_null());
            assert_eq!(clip::capture(clip::sequence(), false).unwrap().0, body);
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn launcher_brand_reveals_current_draft_and_outside_press_dismisses() {
    let root = std::env::temp_dir().join(format!("mori-launch-draft-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let h = &win.0;
            receipt(h);
            h.app.borrow_mut().motion = false;
            SetWindowTextW(h.edit, wide("未提交的草稿").as_ptr());
            h.read_input();
            h.tray.hidden.set(true);
            h.toggle_launcher();
            let w = h.launcher.current();
            wait_launcher(h, || crate::window::native_test_state(w).2 > 0);
            let mut bounds = zeroed();
            GetWindowRect(w, &mut bounds);
            bindings::outside_press(POINT {
                x: bounds.left + 20,
                y: bounds.top + 20,
            });
            let s = GetDpiForWindow(w) as i32;
            let p = (bounds.right - bounds.left - 44 * s / 96) as isize
                | (((28 * s / 96) as isize) << 16);
            SendMessageW(w, WM_LBUTTONDOWN, 1, p);
            SendMessageW(w, WM_LBUTTONUP, 0, p);
            wait_launcher(h, || h.launcher.current().is_null());
            assert!(!h.tray.hidden.get());
            assert_eq!(h.app.borrow().input, "未提交的草稿");
            h.toggle_launcher();
            let w = h.launcher.current();
            GetWindowRect(w, &mut bounds);
            bindings::outside_press(POINT {
                x: bounds.left - 1,
                y: bounds.top + 20,
            });
            wait_launcher(h, || h.launcher.current().is_null());
            assert_eq!(h.app.borrow().input, "未提交的草稿");
        }
        CoUninitialize()
    }
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn launcher_can_be_used_immediately_after_a_blocked_visit() {
    let root = std::env::temp_dir().join(format!("mori-launch-recover-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &win.0;
            receipt(host);
            host.app.borrow_mut().panel = Some(Panel::input("备注", "一半".into(), |_, _| {}));
            host.toggle_launcher();
            let w = host.launcher.current();
            wait_launcher(host, || crate::window::native_test_state(w).2 > 0);
            let edit = crate::window::native_test_state(w).0;
            SetWindowTextW(edit, wide("设置").as_ptr());
            assert_eq!(crate::window::native_test_state(w).1, "command:settings");
            SendMessageW(edit, WM_KEYDOWN, VK_RETURN as usize, 0);
            assert_eq!(crate::window::mori_launcher_input(w) & 1, 0);
            wait_launcher(host, || crate::window::mori_launcher_input(w) & 1 != 0);
            assert_eq!(host.launcher.current(), w);
            assert_eq!(host.app.borrow().editor_text(), "一半");
            host.app.borrow_mut().panel = None;
            SendMessageW(edit, WM_KEYDOWN, VK_RETURN as usize, 0);
            wait_launcher(host, || host.launcher.current().is_null());
            assert_eq!(host.app.borrow().route.page, Page::Settings);
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn fresh_profile_starts_local_and_shows_the_actual_connection_choice() {
    let root = std::env::temp_dir().join(format!("mori-first-use-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let window = create(root.clone()).unwrap();
            let host = &*window.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            assert_eq!(host.app.borrow().route.page, Page::Todo);
            frame(host, 1120, 750, "first-todo.png");
            frame(host, 460, 396, "first-small.png");
            assert!(host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .any(|entry| entry.0 == Action::TryLauncher));
            assert!(host.app.borrow().input.is_empty());
            click(host, Action::TryLauncher);
            assert!(!host.launcher.current().is_null());
            host.launcher.close(false);
            assert!(!host.app.borrow().first_open);
            click(host, Action::Page(Page::Devices));
            frame(host, 1120, 750, "first-connect.png");
            click(host, Action::Connect);
            frame(host, 880, 640, "first-pair.png");
            frame(host, 420, 355, "first-pair-small.png");
            assert!(host.app.borrow().peer.is_none());
            option(host, "配对并同步");
            receipt_until(host, |a| a.peer.is_some() && !a.busy);
            click(host, Action::ClosePanel);
            receipt_until(host, |a| !a.busy);
            assert!(host.app.borrow().peer.is_none());
            assert!(!host.app.borrow().paired);
            click(host, Action::Page(Page::Settings));
            host.app.borrow_mut().preferences.unavailable = [true, false, true];
            frame(host, 1120, 750, "first-keys.png");
        }
        {
            let next = create(root.clone()).unwrap();
            let h = &*next.0;
            receipt(h);
            assert!(!h.app.borrow().first_open);
            assert!(h.app.borrow().items.is_empty());
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn occupied_search_shortcut_survives_an_unrelated_toggle_and_retries_without_writing() {
    use settings::{Bindings, Button as B, Shortcut};
    let root = std::env::temp_dir().join(format!("mori-blocked-keys-{}", draft::id().unwrap()));
    let file = root.join("input.json");
    fs::create_dir_all(&root).unwrap();
    let saved = Bindings {
        shortcut: Shortcut::AltSpace,
        selection: true,
    };
    fs::write(&file, serde_json::to_vec(&saved).unwrap()).unwrap();
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            host.bindings.occupied.set(Some(saved.shortcut));
            receipt(host);
            assert_eq!(host.app.borrow().preferences.run.input, saved);
            assert_eq!(
                host.app.borrow().preferences.effective_input().shortcut,
                Shortcut::None
            );
            host.app.borrow_mut().motion = false;
            host.select(Action::Page(Page::Settings));
            frame(host, 1100, 860, "settings-key-blocked.png");
            let before = fs::read(&file).unwrap();
            let interrupted = Bindings {
                shortcut: Shortcut::None,
                selection: false,
            };
            host.bindings.active.set(Some(interrupted));
            host.app.borrow_mut().preferences.active_input = Some(interrupted);
            frame(host, 1000, 800, "settings-translate-retry.png");
            click(host, Action::Setting(B::RetrySelection));
            assert_eq!(
                host.app.borrow().preferences.effective_input(),
                Bindings {
                    shortcut: Shortcut::None,
                    selection: true
                }
            );
            assert_eq!(fs::read(&file).unwrap(), before);
            click(host, Action::Setting(B::Selection));
            receipt(host);
            let bytes = fs::read(&file).unwrap();
            let after: Bindings = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(
                after,
                Bindings {
                    selection: false,
                    ..saved
                }
            );
            assert_eq!(host.bindings.active.get().unwrap().shortcut, Shortcut::None);
            host.bindings.occupied.set(None);
            host.select(Action::Setting(B::Jump(3)));
            frame(host, 510, 650, "keys-occupied.png");
            click(host, Action::Setting(B::SearchKey));
            option(host, "Alt + Space · 重试");
            assert!(!host.app.borrow().busy);
            assert_eq!(host.app.borrow().preferences.effective_input(), after);
            assert_eq!(fs::read(&file).unwrap(), bytes);
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn shortcut_dispatches_to_native_launcher_and_retires_old_views() {
    let root = std::env::temp_dir().join(format!("mori-key-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            host.message(launch::TOGGLE, 0, 0);
            let w = host.launcher.current();
            assert!(!w.is_null());
            wait_launcher(host, || crate::window::native_test_state(w).2 > 0);
            let edit = crate::window::native_test_state(w).0;
            SetWindowTextW(edit, wide("手机投屏").as_ptr());
            assert!(crate::window::native_test_state(w).1.is_empty());
            let mut size: RECT = zeroed();
            GetClientRect(w, &mut size);
            let reusable = i64::from(size.right) * i64::from(size.bottom) <= 1_600_000;
            host.launcher.close(false);
            assert_eq!(IsWindow(w), 0);
            assert_eq!(IsWindow(edit), 0);
            assert_eq!(host.launcher.blank_frame(), reusable.then_some(true));
            host.app.borrow_mut().book.devices.push(devices::Device {
                id: super::super::migration::LEGACY.into(),
                name: "已配对".into(),
                archived: false,
                phone_identity: None,
            });
            host.message(launch::TOGGLE, 0, 0);
            let w = host.launcher.current();
            wait_launcher(host, || crate::window::native_test_state(w).2 > 0);
            let edit = crate::window::native_test_state(w).0;
            assert_eq!(GetWindowTextLengthW(edit), 0);
            assert_eq!(host.launcher.blank_frame(), None);
            for (query, id) in [
                ("手机投屏", "command:mirror"),
                ("发送文件", "command:send"),
                ("手机相册", "command:library"),
            ] {
                SetWindowTextW(edit, wide(query).as_ptr());
                assert_eq!(crate::window::native_test_state(w).1, id)
            }
            host.app.borrow_mut().book.devices.clear();
            SetWindowTextW(edit, wide("设置").as_ptr());
            assert_eq!(crate::window::native_test_state(w).1, "command:settings");
            let (name, description) = crate::accessible::read(edit);
            assert!(name.contains("快速启动"), "{name}");
            assert!(
                description.contains("设置") && description.contains("回车执行"),
                "{description}"
            );
            SendMessageW(edit, WM_KEYDOWN, VK_RETURN as usize, 0);
            wait_launcher(host, || host.launcher.current().is_null());
            assert_eq!(host.app.borrow().route.page, Page::Settings);
            assert_eq!(host.launcher.blank_frame(), reusable.then_some(true));
            host.message(WM_TIMER, selection::COPY_TIMER, 0);
            assert_eq!(host.launcher.blank_frame(), reusable.then_some(true));
            host.message(WM_TIMER, launch::RETIRE_FRAME, 0);
            assert_eq!(host.launcher.blank_frame(), None);
            use settings::Button as B;
            click(host, Action::Setting(B::Selection));
            receipt(host);
            assert!(!host.bindings.active.get().unwrap().selection);
            click(host, Action::Setting(B::Jump(3)));
            host.app.borrow_mut().motion = false;
            click(host, Action::Setting(B::SearchKey));
            option(host, "关闭");
            receipt(host);
            host.message(launch::TOGGLE, 0, 0);
            assert!(host.launcher.current().is_null());
            click(host, Action::Setting(B::SearchKey));
            option(host, "双击 Ctrl");
            receipt(host);
            host.app.borrow_mut().controls.hot = None;
            frame(host, 1160, 1080, "settings-shortcuts.png");
            click(host, Action::Setting(B::CaptureKey(0)));
            assert!(host.record_key(VK_F3, 0));
            assert_eq!(
                host.app.borrow().preferences.run.screen,
                settings::ScreenKeys::default()
            );
            assert_eq!(host.app.borrow().preferences.recording, Some(0));
            assert!(host.record_key(VK_F2, 0));
            receipt(host);
            assert_eq!(host.app.borrow().preferences.run.screen.0[0], (VK_F2, 0));
            frame(host, 1160, 1080, "settings-reset.png");
            click(host, Action::Setting(B::ResetKeys));
            receipt(host);
            assert_eq!(
                host.app.borrow().preferences.run.screen,
                settings::ScreenKeys::default()
            );
            host.message(launch::TOGGLE, 0, 0);
            assert!(!host.launcher.current().is_null());
            host.message(WM_WTSSESSION_CHANGE, 7, 0);
            assert!(host.launcher.current().is_null() && host.bindings.active.get().is_none());
            host.message(quick::DONE, 0, 0);
        }
        CoUninitialize()
    }
    fs::remove_file(root.join("input.json")).unwrap();
    fs::remove_file(root.join("captureKeys.json")).unwrap();
    fs::remove_file(root.join("workspace.lock")).unwrap();
    fs::remove_dir(root.join("todo")).unwrap();
    remove_checkpoint(&root, None);
    fs::remove_dir(root).unwrap();
}
#[test]
fn sync_settings_and_main_shortcuts_keep_the_draft() {
    use settings::Button as B;
    let root = std::env::temp_dir().join(format!("mori-preferences-{}", draft::id().unwrap()));
    fs::create_dir(&root).unwrap();
    let prefs = root.join("preferences.json");
    let original = br#"{"WindowsCodexEnabled":null,"Other":{"data":4}}"#;
    fs::write(&prefs, original).unwrap();
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let h = &*win.0;
            receipt(h);
            h.app.borrow_mut().motion = false;
            assert!(!h.app.borrow().preferences.run.codex);
            click(h, Action::Page(Page::Settings));
            click(h, Action::Setting(B::Jump(2)));
            click(h, Action::Setting(B::Codex));
            receipt(h);
            assert!(h.app.borrow().preferences.run.codex);
            assert_eq!(
                h.app.borrow().notifications.view().access,
                notifications::Access::Error
            );
            frame(h, 1160, 766, "settings-sync.png");
            click(h, Action::Setting(B::LinkSetup));
            {
                let app = h.app.borrow();
                assert!(app.panel.is_some() && !app.link_allowed && app.peer.is_none());
            }
            h.key(VK_ESCAPE, false);
            click(h, Action::Setting(B::Sound));
            receipt(h);
            assert!(!h.app.borrow().preferences.run.otp_sound);
            let raw: serde_json::Value =
                serde_json::from_slice(&fs::read(&prefs).unwrap()).unwrap();
            assert_eq!(raw["Other"]["data"], 4);
            assert_eq!(raw["WindowsCodexEnabled"], true);
            click(h, Action::Setting(B::Jump(3)));
            frame(h, 980, 680, "settings-keys.png");
            click(h, Action::Page(Page::Todo));
            assert_eq!(h.app.borrow().route.page, Page::Todo);
            h.paint();
            SetWindowTextW(h.edit, wide("保留原来的草稿").as_ptr());
            assert_eq!(h.app.borrow().input, "");
            h.read_input();
            assert_eq!(h.app.borrow().input, "保留原来的草稿");
        }
        CoUninitialize();
    }
    remove_checkpoint(&root, Some(original));
    for path in ["workspace.lock", "preferences.json"] {
        fs::remove_file(root.join(path)).unwrap()
    }
    fs::remove_dir(root.join("todo")).unwrap();
    fs::remove_dir(root).unwrap();
}
#[test]
fn panel_background_gallery_restores_selection_and_removes_only_saved_copies() {
    use mori_island::panel::BackgroundSetting;
    use settings::Button as B;
    let root = std::env::temp_dir().join(format!("mori-panels-{}", draft::id().unwrap()));
    let original = root.join("original.png");
    let original_bytes = if let Some(path) = std::env::var_os("MORI_TEST_PANEL_PICTURE") {
        crate::workspace::desktop::store::bounded(std::path::Path::new(&path), 16 << 20).unwrap()
    } else {
        let mut bytes = Vec::new();
        let mut enc = png::Encoder::new(&mut bytes, 2, 1);
        enc.set_color(png::ColorType::Rgb);
        enc.write_header()
            .unwrap()
            .write_image_data(&[90, 200, 225, 12, 144, 70])
            .unwrap();
        bytes
    };
    let mut legacy = vec![0; 9];
    legacy[..5].copy_from_slice(b"MBG\x01\x03");
    legacy[5] = 80;
    legacy.extend([164, 45, 62, 255].repeat(256 * 64));
    fs::create_dir(&root).unwrap();
    fs::write(root.join("island-background.bin"), legacy).unwrap();
    fs::write(&original, &original_bytes).unwrap();
    let pictures = |host: &Host| {
        host.app
            .borrow()
            .controls
            .areas
            .iter()
            .filter_map(|(a, _)| match *a {
                Action::Setting(B::Picture(id)) => Some(id),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let wait = |host: &Host, count| {
        let end = Instant::now() + Duration::from_secs(4);
        loop {
            assert!(unsafe { host.paint() });
            if pictures(host).len() == count {
                break;
            }
            assert!(Instant::now() < end);
            std::thread::sleep(Duration::from_millis(8));
        }
    };
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        let (first, second);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            click(host, Action::Page(Page::Settings));
            wait(host, 1);
            first = pictures(host)[0];
            click(host, Action::Setting(B::Wallpaper(2)));
            receipt(host);
            assert!(host.app.borrow().preferences.run.panel_light.is_none());
            for _ in 0..2 {
                host.app
                    .borrow_mut()
                    .request(Command::Preference(settings::Change::Wallpaper(
                        3,
                        Some(original.clone()),
                    )));
                receipt(host);
            }
            wait(host, 2);
            second = pictures(host)[1];
            assert_ne!(first, second);
            assert!(host.app.borrow().preferences.pictures.selected(second, 3));
            let slider = Action::Setting(B::Brightness);
            let hit = host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .find(|p| p.0 == slider)
                .unwrap()
                .1;
            let drag = |msg, part: f32| {
                let scale = GetDpiForWindow(host.hwnd) as f32 / 96.;
                let x = (hit.x + 12. + part * (hit.w - 24.)) * scale;
                let lp = x.round() as isize | (((hit.mid().1 * scale).round() as isize) << 16);
                SendMessageW(host.hwnd, msg, 0, lp);
            };
            let original_style = BackgroundSetting::read(&root);
            drag(WM_LBUTTONDOWN, 0.5);
            drag(WM_MOUSEMOVE, 0.76);
            {
                let app = host.app.borrow();
                let prefs = &app.preferences;
                assert!(prefs.light.showing(second) && !app.busy);
                assert_eq!(prefs.light.value(prefs.run.panel_light), Some((second, 76)));
                assert_eq!(prefs.run.panel_light, Some((second, 50)));
            }
            drag(WM_LBUTTONUP, 0.76);
            receipt(host);
            assert_eq!(
                host.app.borrow().preferences.run.panel_light,
                Some((second, 76))
            );
            assert_eq!(BackgroundSetting::read(&root), original_style);
            drag(WM_LBUTTONDOWN, 0.2);
            SendMessageW(host.hwnd, WM_KEYDOWN, VK_ESCAPE as usize, 0);
            assert!(!host.app.borrow().preferences.light.dragging());
            assert_eq!(settings::Run::load(&root).panel_light, Some((second, 76)));
            host.app.borrow_mut().controls.hot = None;
            frame(host, 1160, 766, "backgrounds.png");
            host.app.borrow_mut().controls.hot = Some(Action::Setting(B::Picture(first)));
            frame(host, 420, 430, "backgrounds-compact.png");
            click(host, Action::Setting(B::Picture(first)));
            receipt(host);
            assert_eq!(
                host.app.borrow().preferences.run.panel_light,
                Some((first, 50))
            );
            drag(WM_LBUTTONDOWN, 0.2);
            drag(WM_LBUTTONUP, 0.2);
            receipt(host);
            assert_eq!(BackgroundSetting::custom_frames(&root).unwrap()[12], 164);
        }
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            click(host, Action::Page(Page::Settings));
            wait(host, 2);
            assert_eq!(pictures(host), vec![first, second]);
            assert!(host.app.borrow().preferences.pictures.selected(first, 3));
            assert_eq!(
                host.app.borrow().preferences.run.panel_light,
                Some((first, 20))
            );
            click(host, Action::Setting(B::Picture(second)));
            receipt(host);
            assert_eq!(
                host.app.borrow().preferences.run.panel_light,
                Some((second, 76))
            );
            for id in [first, second] {
                host.app.borrow_mut().controls.hot = Some(Action::Setting(B::Picture(id)));
                click(host, Action::Setting(B::RemovePicture(id)));
                receipt(host);
                assert_eq!(
                    BackgroundSetting::read(&root).kind,
                    if id == first { 3 } else { 0 }
                );
            }
            wait(host, 0);
            assert_eq!(fs::read(&original).unwrap(), original_bytes);
            assert_eq!(
                fs::read_dir(root.join("island-backgrounds"))
                    .unwrap()
                    .count(),
                0
            );
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}
#[test]
fn preferences_have_effect_and_tray_failure_keeps_workspace_reachable() {
    use settings::Button as B;
    let root = std::env::temp_dir().join(format!("mori-run-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            click(host, Action::Page(Page::Settings));
            click(host, Action::Setting(B::Wallpaper(1)));
            receipt(host);
            assert_eq!(host.app.borrow().preferences.run.wallpaper.kind, 1);
            host.app.borrow_mut().controls.hot = None;
            frame(host, 1160, 766, "prefs-appearance.png");
            frame(host, 420, 360, "prefs-compact.png");
            click(host, Action::Setting(B::Wallpaper(0)));
            receipt(host);
            assert_eq!(settings::Run::load(&root).wallpaper.kind, 0);
            click(host, Action::Setting(B::Login));
            receipt(host);
            assert_eq!(host.app.borrow().preferences.run.launch, Some(true));
            click(host, Action::Setting(B::Background));
            receipt(host);
            assert!(!host.app.borrow().preferences.run.tray);
            assert_eq!(host.message(WM_CLOSE, 0, 0), None);
            assert_eq!(fs::read(root.join("closeToTray")).unwrap(), b"false");
            click(host, Action::Setting(B::Background));
            receipt(host);
            click(host, Action::Setting(B::Jump(4)));
            host.app.borrow_mut().motion = false;
            receipt(host);
            assert_eq!(host.app.borrow().preferences.storage_totals(), Some([0; 3]));
            frame(host, 1160, 766, "prefs-light.png");
            assert!(!host.app.borrow().preferences.showing_storage());
            frame(host, 420, 360, "prefs-storage-small.png");
            assert!(host.app.borrow().preferences.showing_storage());
            assert!(host.key(VK_ESCAPE, false));
            assert!(!host.app.borrow().preferences.showing_storage());
            assert!(!host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .any(|(a, _)| *a == Action::Live));
            host.app.borrow_mut().controls.hot = None;
            host.app.borrow_mut().system_dark = true;
            frame(host, 420, 360, "prefs-files.png");
            assert!(host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .any(|(a, _)| *a == Action::Setting(B::Pick)));
            host.tray.accept.set(false);
            assert_eq!(host.message(WM_CLOSE, 0, 0), Some(0));
            assert!(!host.tray.hidden.get());
            host.app.borrow_mut().error = None;
            host.tray.accept.set(true);
            assert_eq!(host.message(WM_CLOSE, 0, 0), Some(0));
            assert!(host.tray.hidden.get());
            assert!(host.canvas.borrow().is_none());
            host.message(tray::ACTIVATE, 0, 0);
            assert!(!host.tray.hidden.get());
            host.tray.quiet.set(true);
            host.finish_startup();
            assert!(host.tray.hidden.get());
            host.tray.accept.set(false);
            host.message(host.tray.restart, 0, 0);
            assert!(host.tray.hidden.get());
            host.tray.accept.set(true);
            host.message(WM_TIMER, tray::RETRY_ICON, 0);
            host.tray.accept.set(false);
            // A stale timer cannot open the main window after recovery.
            host.message(WM_TIMER, tray::RETRY_ICON, 0);
            assert!(host.tray.hidden.get());
            host.message(host.tray.restart, 0, 0);
            for _ in 0..4 {
                host.message(WM_TIMER, tray::RETRY_ICON, 0);
            }
            assert!(!host.tray.hidden.get());
        }
        CoUninitialize();
    }
    fs::remove_file(root.join("workspace.lock")).unwrap();
    fs::remove_file(root.join("closeToTray")).unwrap();
    fs::remove_file(root.join("island-background.bin")).unwrap();
    fs::remove_dir(root.join("todo")).unwrap();
    remove_checkpoint(&root, None);
    fs::remove_dir(root).unwrap();
}

#[test]
fn disk_workspace_uses_real_scan_and_window_without_touching_personal_files() {
    let root = std::env::temp_dir().join(format!("mori-disk-ui-{}", draft::id().unwrap()));
    let scan = root.join("我的项目");
    let project = scan.join("设计资料");
    fs::create_dir_all(&project).unwrap();
    let mut files = vec![];
    for (name, units) in [
        ("设计资料/图标源文件.psd", 84),
        ("设计资料/项目说明.docx", 24),
        ("设计资料/交付清单.xlsx", 4),
        ("演示视频.mp4", 67),
        ("项目归档.zip", 41),
        ("年度报告.pdf", 16),
        ("原型.fig", 12),
        ("会议记录.txt", 6),
        ("旧版本.msi", 39),
    ] {
        let path = scan.join(name);
        fs::write(&path, vec![units as u8; units * 32768]).unwrap();
        files.push(path)
    }
    fs::OpenOptions::new()
        .write(true)
        .open(files.last().unwrap())
        .unwrap()
        .set_modified(std::time::SystemTime::now() - Duration::from_secs(10 * 86400))
        .unwrap();
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.join("profile")).unwrap();
            let report = project.join("合同交付明细.xlsx");
            fs::write(&report, documents::worksheet_fixture()).unwrap();
            files.push(report.clone());
            for (name, body) in [
                ("客户服务合同.txt", "交付说明"),
                ("合同修订记录.md", "会议记录"),
            ] {
                let path = project.join(name);
                fs::write(&path, body).unwrap();
                files.push(path);
            }
            let host = &*win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            click(host, Action::Page(Page::Disk));
            await_disk(host);
            assert_eq!(host.app.borrow().route.page, Page::Disk);
            host.app.borrow_mut().disk.fixture_drive();
            frame(host, 1120, 750, "disk-overview.png");
            for button in [disk::Button::Drive(0), disk::Button::PickFolder] {
                let app = host.app.borrow();
                let slots: Vec<_> = app.controls.areas.iter().filter(|(a, _)| *a == Action::Disk(button)).collect();
                assert_eq!(slots.len(), 1);
                assert!(slots[0].1.mid().0 < 315.);
            }
            {
                let app = host.app.borrow();
                let scans: Vec<_> = app.controls.areas.iter().filter(|(a, _)| *a == Action::Disk(disk::Button::Scan)).collect();
                assert_eq!(scans.len(), 1);
                assert!(scans[0].1.mid().0 > 315.);
            }
            host.app.borrow_mut().disk.fixture_map_in_progress();
            frame(host, 1120, 750, "desktop-diskSpace.png");
            assert!(host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .all(|(a, _)| !matches!(
                    a,
                    Action::Disk(
                        disk::Button::Tile(..)
                            | disk::Button::TileOptions(..)
                            | disk::Button::Node(..)
                    )
                )));
            click(host, Action::Disk(disk::Button::Pause));
            click(host, Action::Disk(disk::Button::Pause));
            host.app.borrow_mut().select_folder(scan.clone());
            await_disk(host);
            let action = Action::Disk;
            use disk::{Button as D, View as V};
            frame(host, 1210, 722, "disk-map.png");
            SetWindowTextW(host.edit, wide("*.pdf").as_ptr());
            host.read_input();
            host.app.borrow_mut().disk.submit();
            assert!(host.paint());
            let filtered = host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .filter_map(|(a, _)| {
                    if let Action::Disk(D::Tile(_, id)) = a {
                        Some(*id)
                    } else {
                        None
                    }
                })
                .collect::<std::collections::HashSet<_>>();
            assert_eq!(filtered.len(), 1);
            click(host, action(D::Clear));
            frame(host, 652, 540, "disk-compact.png");
            frame(host, 1120, 750, "desktop-diskSpace-complete.png");
            {
                let app = host.app.borrow();
                let hits = &app.controls.areas;
                assert!(hits.iter().any(|(a, b)| matches!(a, Action::Disk(D::Rank(..))) && b.mid().0 < 315.));
                assert!(hits.iter().any(|(a, b)| matches!(a, Action::Disk(D::Tile(..))) && b.x > 290.));
            }
            // Restore the actual window's hit regions after the offscreen frame.
            assert!(host.paint());
            let tile = host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .find_map(|v| {
                    if let Action::Disk(D::Tile(..)) = v.0 {
                        Some(v.0)
                    } else {
                        None
                    }
                })
                .unwrap();
            let Action::Disk(D::Tile(_, folder)) = tile else {
                unreachable!()
            };
            click(host, tile);
            assert!(host.app.borrow().disk.map_selection());
            frame(host, 1120, 750, "disk-desktop-expanded.png");
            {
                let mut a = host.app.borrow_mut();
                a.select_folder(scan.clone());
                assert!(!a.disk.running() && a.disk.map_selection());
            }
            assert!(host.paint());
            assert!(host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .any(|(op, _)| matches!(op, Action::Disk(D::Node(_, n, disk::NodeOp::Reveal)) if *n == folder)));
            click(host, action(D::Tab(V::Large)));
            await_disk(host);
            frame(host, 1120, 750, "disk-desktop-large.png");
            let ranked = host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .find_map(|(op, _)| matches!(op, Action::Disk(D::Row(..))).then_some(*op))
                .unwrap();
            click(host, ranked);
            option(host, "移入回收站");
            frame(host, 1120, 750, "disk-confirm.png");
            option(host, "取消");
            assert!(files.iter().all(|p| p.is_file()));
            click(host, action(D::Tab(V::Map)));
            assert!(host.app.borrow().disk.at_map());
        }
        CoUninitialize()
    }
    for file in files {
        fs::remove_file(file).unwrap();
    }
    fs::remove_file(root.join("profile/workspace.lock")).unwrap();
    remove_checkpoint(&root.join("profile"), None);
    for dir in [
        project,
        scan,
        root.join("profile/todo"),
        root.join("profile"),
        root,
    ] {
        fs::remove_dir(dir).unwrap()
    }
}

#[test]
fn phone_switch_preserves_desktop_tasks_attachments_drafts_and_history() {
    let root = std::env::temp_dir().join(format!("mori-switch-{}", draft::id().unwrap()));
    let source = root.join("design.txt");
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            fs::write(&source, b"design").unwrap();
            SetWindowTextW(host.edit, wide("本机草稿").as_ptr());
            host.read_input();
            click(host, Action::Page(Page::Devices));
            {
                let until = Instant::now() + Duration::from_secs(42);
                host.app.borrow_mut().panel = Some(Panel::discovering(
                    "工作电脑".into(),
                    None,
                    until,
                ));
                frame(host, 1120, 750, "desktop-discovery.png");
                host.app.borrow_mut().panel = Some(Panel::comparing(
                    "fixture".into(),
                    "工作手机".into(),
                    "48 31 75".into(),
                    until,
                    false,
                ));
                frame(host, 1120, 750, "desktop-verify.png");
                host.app.borrow_mut().panel = Some(Panel::comparing(
                    "fixture".into(),
                    "工作手机".into(),
                    "0123 4567 89AB CDEF".into(),
                    until,
                    true,
                ));
                frame(host, 420, 360, "narrow-verify.png");
                click(host, Action::ClosePanel);
            }
            for name in ["工作手机", "个人手机"] {
                if name == "工作手机" {
                    host.app.borrow_mut().add_phone_dialog();
                    assert!(host.paint());
                } else {
                    click(host, Action::ManageDevices);
                    option(host, "添加手机");
                }
                SetWindowTextW(host.edit, wide(name).as_ptr());
                option(host, "配对并同步");
                receipt_until(host, |a| a.peer.is_some() && !a.busy);
                if name == "工作手机" {
                    frame(host, 880, 640, "fresh-by-name.png");
                    option(host, "查看连接地址");
                    frame(host, 880, 640, "fresh-fallback.png");
                }
                host.app.borrow().peer.as_ref().unwrap().sample_device();
                click(host, Action::ClosePanel);
                assert!(
                    !host.app.borrow().busy,
                    "closing a confirmed pairing should not revoke it"
                );
                assert!(host.app.borrow().paired);
                assert!(host.app.borrow().peer.is_some());
                assert_eq!(host.app.borrow().book.root(&root).unwrap(), root);
                assert_eq!(host.app.borrow().book.label(), name);
                assert_eq!(host.app.borrow().items.len(), usize::from(name == "个人手机"));
                assert_eq!(host.app.borrow().input, if name == "工作手机" {"本机草稿"} else {"工作草稿"});
                if name == "工作手机" {
                    click(host, Action::Page(Page::Todo));
                    SetWindowTextW(host.edit, wide("核对设计稿").as_ptr());
                    host.read_input();
                    host.app.borrow_mut().stage_files(vec![source.clone()]);
                    {
                        let mut app = host.app.borrow_mut();
                        assert!(app.photos.preparing);
                        app.change_device(devices::Edit::Switch(String::new()));
                        assert!(!app.switching);
                        assert_eq!(app.book.label(), "工作手机");
                        app.activate(Action::Save);
                        assert!(!app.busy);
                    }
                    receipt(host);
                    assert!(!host.app.borrow().photos.preparing);
                    click(host, Action::Save);
                    receipt(host);
                    assert_eq!(host.app.borrow().plan.files.len(), 1);
                    SetWindowTextW(host.edit, wide("工作草稿").as_ptr());
                    host.read_input();
                    click(host, Action::Page(Page::Clipboard));
                    receipt(host);
                    host.app
                        .borrow_mut()
                        .request_library(library::Op::Fixture("工作剪贴板".into()));
                    receipt(host);
                    click(host, Action::Page(Page::Devices));
                }
            }
            click(host, Action::Page(Page::Clipboard));
            receipt(host);
            assert!(host.app.borrow().copy_target(0).is_some());
            click(host, Action::Page(Page::Devices));
            click(host, Action::ManageDevices);
            frame(host, 1120, 750, "desktop-computers.png");
            option(host, "管理工作手机");
            assert_eq!(host.app.borrow().book.label(), "个人手机");
            frame(host, 1120, 750, "inactive-options.png");
            click(host, Action::ClosePanel);
            option(host, "工作手机");
            receipt(host);
            assert_eq!(host.app.borrow().input, "工作草稿");
            assert_eq!(host.app.borrow().items[0].text, "核对设计稿");
            frame(host, 1010, 620, "work-phones.png");
            let hub = host.app.borrow().transfers.clone().unwrap();
            hub.prepare(&source).unwrap();
            click(host, Action::Files(files::Button::Scope(2)));
            frame(host, 1010, 620, "files.png");
            click(host, Action::Files(files::Button::Grid));
            frame(host, 1120, 750, "files-grid.png");
            click(host, Action::Files(files::Button::Grid));
            frame(host, 420, 360, "files-compact.png");
            assert!(host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .any(|v| matches!(v.0, Action::Files(files::Button::Row(_)))));
            SetWindowTextW(host.edit, wide("no-result").as_ptr());
            host.read_input();
            assert!(host.paint());
            assert!(!host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .any(|v| matches!(v.0, Action::Files(files::Button::Row(_)))));
            click(host, Action::Files(files::Button::Scope(1)));
            click(host, Action::ManageDevices);
            option(host, "设备选项");
            frame(host, 1010, 620, "phone-options.png");
            option(host, "移除手机");
            option(host, "移除手机");
            receipt(host);
            assert_eq!(host.app.borrow().input, "工作草稿");
            assert_eq!(host.app.borrow().items[0].text, "核对设计稿");
            assert_eq!(host.app.borrow().plan.files.len(), 1);
            click(host, Action::Page(Page::Clipboard));
            receipt(host);
            assert!(host.app.borrow().copy_target(0).is_some());
        }
        CoUninitialize();
    }
    let (profile, v) = store::Profile::open(root.clone()).unwrap();
    assert!(v.book.current.is_empty());
    assert_eq!(v.book.count(), 1);
    assert_eq!(v.items[0].text, "核对设计稿");
    assert!(root.join("todo/state.bin").is_file());
    assert!(root.join("clipboard-history.bin").is_file());
    assert_eq!(fs::read_dir(root.join("todo/files")).unwrap().count(), 1);
    drop(profile);
    fs::remove_dir_all(root).unwrap()
}
#[test]
fn history_gallery_switch_preview_lock() {
    let root = std::env::temp_dir().join(format!("mori-gallery-{}", draft::id().unwrap()));
    use history::{Button as B, Op};
    let action = Action::Shots;
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            for (i, (title, bg, ink)) in [
                ("会议纪要", 0xf6f9ff, 0x2259cb),
                ("Project notes", 0x162139, 0x93c5fd),
                ("验收清单", 0xf1fcf5, 0x0b865b),
            ]
            .into_iter()
            .enumerate()
            {
                if let Some(p) = std::env::var_os("MORI_GALLERY_FIXTURE") {
                    let crate::todo::picture::Pixels(w, h, mut px) =
                        crate::todo::picture::decode_bounded(
                            &fs::read(p).unwrap(),
                            4096,
                            4_000_000,
                        )
                        .unwrap();
                    // Keep the three synthetic entries distinct during deduplication.
                    px[0] = px[0].wrapping_add(i as u8);
                    host.app
                        .borrow_mut()
                        .shot(Op::Pixels(w as u32, h as u32, px));
                    receipt(host);
                    continue;
                }
                let mut c = Canvas::new(432, 260, 1., &font_root()).unwrap();
                c.start(bg);
                c.text(r(28., 22., 380., 52.), title, 27., 700, ink);
                for j in 0..4 {
                    let y = 92. + j as f32 * 36.;
                    c.round(r(30., y, 18., 18.), 6., ink);
                    c.round_a(
                        r(64., y + 3., (300 - i * 18 - j * 24) as f32, 12.),
                        5.,
                        ink,
                        0.3,
                    )
                }
                assert!(c.finish());
                host.app
                    .borrow_mut()
                    .shot(Op::Pixels(432, 260, c.snapshot().unwrap().to_vec()));
                receipt(host);
            }
            click(host, Action::Page(Page::Clipboard));
            receipt(host);
            click(host, action(B::Switch));
            receipt(host);
            assert!(host.app.borrow().images());
            assert!(host.paint());
            let until = Instant::now() + Duration::from_secs(3);
            while !host.app.borrow().shots.thumbnails_ready() {
                assert!(Instant::now() < until, "visible thumbnail not ready");
                std::thread::sleep(Duration::from_millis(4));
            }
            frame(host, 1120, 750, "mori-pictures.png");
            frame(host, 630, 585, "narrow-images.png");
            assert!(host.app.borrow().controls.edit.is_some());
            frame(host, 420, 360, "small-images.png");
            assert!(host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .any(|v| v.0 == action(B::Search)));
            assert!(host.app.borrow().controls.edit.is_none());
            host.app.borrow_mut().shot_action(B::Search);
            host.app.borrow_mut().controls.hot = Some(action(B::View(0)));
            frame(host, 420, 360, "small-images-search.png");
            {
                let a = host.app.borrow();
                for btn in [B::More(0), B::Copy(0), B::Delete(0)] {
                    let rect = a
                        .controls
                        .areas
                        .iter()
                        .find(|v| v.0 == action(btn))
                        .unwrap()
                        .1;
                    assert_eq!(
                        a.controls.pick(rect.mid().0, rect.mid().1),
                        Some(action(btn))
                    );
                    assert!(rect.y + rect.h <= a.shots.viewport.y + a.shots.viewport.h);
                }
            }
            assert!(host.app.borrow().controls.edit.is_some());
            host.app.borrow_mut().shot_action(B::Search);
            {
                let mut a = host.app.borrow_mut();
                a.drag_shot(1);
                a.shots.cancel_drag();
            }
            receipt(host);
            assert!(host.app.borrow().intent.is_none());
            host.app.borrow_mut().drag_shot(0);
            let until = Instant::now() + Duration::from_secs(4);
            let mut msg = zeroed();
            while PeekMessageW(&mut msg, host.hwnd, READY, READY, PM_REMOVE) == 0 {
                assert!(Instant::now() < until);
                std::thread::sleep(Duration::from_millis(5));
            }
            {
                let mut a = host.app.borrow_mut();
                a.receive();
                let Some(Intent::DragPicture(name, bytes)) = a.intent.take() else {
                    panic!("expected virtual PNG")
                };
                assert!(name.starts_with("截图-") && bytes.starts_with(b"\x89PNG"));
            }
            click(host, action(B::View(0)));
            click(host, Action::ClosePhoto);
            receipt(host);
            assert!(
                host.app.borrow().photos.viewer.is_none(),
                "late image reopened its preview"
            );
            click(host, action(B::View(0)));
            receipt(host);
            assert!(host.paint());
            let until = Instant::now() + Duration::from_secs(3);
            while !host.app.borrow().shots.thumbnails_ready() {
                assert!(Instant::now() < until, "visible thumbnails after resizing");
                std::thread::sleep(Duration::from_millis(4));
            }
            frame(host, 1120, 750, "desktop-image-preview.png");
            frame(host, 630, 585, "narrow-image-preview.png");
            assert!(host.paint());
            {
                let mut app = host.app.borrow_mut();
                let photo = app.photos.viewer.as_mut().unwrap();
                assert!(photo.image.is_some());
                let (cx, cy) = photo.view.area.mid();
                photo.wheel(cx, cy, 4., false);
                assert!(photo.view.scale > 2.);
                assert!(photo.view.begin(cx, cy));
                photo.view.drag(cx + 32., cy + 12.);
                photo.view.cancel();
                assert!(app
                    .controls
                    .areas
                    .iter()
                    .any(|(a, _)| *a == action(B::ReadPreview)));
            }
            click(host, action(B::FitPreview));
            assert_eq!(
                host.app.borrow().photos.viewer.as_ref().unwrap().view.scale,
                1.
            );
            click(host, Action::ClosePhoto);
            {
                use crate::todo::picture::Pixels;
                let preview = photos::Viewer::history(
                    "poster".into(),
                    360,
                    1580,
                    Some(std::sync::Arc::new(Pixels(
                        36,
                        158,
                        vec![141; 36 * 158 * 4],
                    ))),
                );
                assert!(preview.tall());
                host.app.borrow_mut().photos.viewer = Some(preview);
                frame(host, 630, 585, "history-loading.png");
                let mut a = host.app.borrow_mut();
                assert_eq!(a.controls.pick(120., 63.), Some(Action::ClosePhoto));
                let p = a.photos.viewer.as_mut().unwrap();
                assert!(p.view.area.w >= 350. && p.view.can_pan());
                let (x, y) = p.view.area.mid();
                p.wheel(x, y, -1., false);
                assert_eq!(p.view.scale, 1.);
                p.wheel(x, y, 2., true);
                let zoom = p.view.scale;
                assert!(zoom > 1.);
                let mut c = Canvas::new(360, 1580, 1., &font_root()).unwrap();
                c.start(0xf8fafc);
                c.text(r(18., 22., 310., 44.), "交接记录", 24., 600, 0x162139);
                for j in 0..24 {
                    let y = 80. + j as f32 * 61.;
                    c.round(r(20., y, 23., 23.), 6., 0x1667d9);
                    c.text(
                        r(56., y - 6., 282., 35.),
                        &format!("项目 {} · 准备工作", j + 1),
                        16.,
                        500,
                        0x203453,
                    );
                    c.round(r(57., y + 26., 226., 7.), 3.5, 0xe1e7ef);
                }
                assert!(c.finish());
                p.loaded(Ok(Pixels(360, 1580, c.snapshot().unwrap().to_vec())));
                assert_eq!(p.view.scale, zoom);
                drop(a);
                assert!(host.key(VK_HOME, false));
                frame(host, 630, 585, "history-reading.png");
                assert!(host.key(VK_END, false));
                let mut a = host.app.borrow_mut();
                a.shot_action(B::ReadPreview);
                let Some(Intent::Picture(history::Open {
                    decoded: Some(Pixels(360, 1580, _)),
                    action: history::Use::Ocr,
                    ..
                })) = a.intent.take()
                else {
                    panic!("original pixels should move to OCR")
                };
                assert!(a.photos.viewer.is_none());
                a.read_text("none".into());
                a.shot_action(B::View(0));
                a.shot_action(B::Menu(0));
                assert!(a.photos.viewer.is_none() && a.panel.is_none() && a.intent.is_none());
                a.read_text(String::new());
            }
            receipt(host);
            receipt(host);
            host.app.borrow_mut().controls.hot = Some(action(B::View(0)));
            frame(host, 1120, 750, "desktop-images-hover.png");
            {
                let app = host.app.borrow();
                let rect = |i| {
                    app.controls
                        .areas
                        .iter()
                        .find(|v| v.0 == action(B::View(i)))
                        .unwrap()
                        .1
                };
                assert!((rect(0).y - rect(2).y).abs() < 0.5);
                assert!(rect(0).x < 80. && rect(2).x > 600.);
            }
            {
                let app = host.app.borrow();
                assert!(app
                    .controls
                    .areas
                    .iter()
                    .any(|(a, _)| *a == action(B::Copy(0))));
                assert!(!app
                    .controls
                    .areas
                    .iter()
                    .any(|(a, _)| matches!(a, Action::Shots(B::Keep(_)))));
            }
            click(host, action(B::Delete(0)));
            option(host, "取消");
            attachments::context(host, action(B::View(0)));
            host.app
                .borrow()
                .panel
                .as_ref()
                .unwrap()
                .entry_index("复制图片");
            {
                let mut a = host.app.borrow_mut();
                let i = a.panel.as_ref().unwrap().entry_index("另存为…");
                a.activate(Action::Choice(i));
                let Some(Intent::SaveCopy(name, _)) = a.intent.take() else {
                    panic!("picker must appear before reading the PNG")
                };
                assert!(name.starts_with("截图-") && name.ends_with(".png"));
            }
            assert!(host.paint());
            click(host, action(B::More(0)));
            option(host, "保留图片");
            receipt(host);
            receipt(host);
            frame(host, 1120, 750, "desktop-images-kept.png");
            click(host, action(B::Keep(true)));
            receipt(host);
            assert!(host.paint());
            assert!(!host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .any(|(a, _)| *a == action(B::View(1))));
            SetWindowTextW(host.edit, wide("今天").as_ptr());
            host.read_input();
            receipt(host);
            host.app.borrow_mut().shot_action(B::Keep(false));
            receipt(host);
            frame(host, 420, 360, "small-images-filter.png");
            host.app.borrow_mut().shots.scroll = 72.;
            host.app.borrow_mut().shot_action(B::Keep(true));
            receipt(host);
            click(host, action(B::Switch));
            assert!(!host.app.borrow().images());
            click(host, action(B::Switch));
            receipt(host);
            assert!(host.paint());
            {
                let a = host.app.borrow();
                assert_eq!(a.shots.query, "今天");
                assert!(!a.controls.areas.iter().any(|v| v.0 == action(B::View(1))));
            }
            host.app.borrow_mut().shot_action(B::Keep(false));
            receipt(host);
            frame(host, 420, 360, "small-images-restored.png");
            assert!((host.app.borrow().shots.scroll - 72.).abs() < 0.1);
            SendMessageW(host.hwnd, WM_WTSSESSION_CHANGE, 7, 0);
            assert!(host.app.borrow().shots.query.is_empty());
            assert!(!host.app.borrow().images());
        }
        CoUninitialize();
    }
    let shots = root.join("screenshots");
    for file in fs::read_dir(&shots).unwrap() {
        let path = file.unwrap().path();
        assert_eq!(path.extension().unwrap(), "bin");
        fs::remove_file(path).unwrap();
    }
    fs::remove_dir(shots).unwrap();
    fs::remove_file(root.join("workspace.lock")).unwrap();
    fs::remove_dir(root.join("todo")).unwrap();
    remove_checkpoint(&root, None);
    fs::remove_dir(root).unwrap()
}
#[test]
fn styled_task_clicks_map_to_the_original_text_without_opening_urls() {
    let root = std::env::temp_dir().join(format!("mori-todo-caret-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            SetWindowTextW(host.edit, wide("正文").as_ptr());
            host.read_input();
            click(host, Action::Save);
            receipt(host);
            {
                let mut a = host.app.borrow_mut();
                a.items[0].text = "**😀准备** [文档](https://example.org/doc)\n- _讨论_\r\n第三行 [核对](https://example.org/third)\n最后一段".into();
                a.items[0].details = "#会议".into();
                a.reindex();
            }
            assert!(host.paint());
            assert_eq!(crate::accessible::read(host.edit).0, "添加待办");
            let (x, y) = {
                let a = host.app.borrow();
                let row = a
                    .controls
                    .areas
                    .iter()
                    .find(|v| v.0 == Action::Revise(0))
                    .unwrap()
                    .1;
                let find = |x, y| a.task_hit(0, x, y);
                let mut first = false;
                let mut url = false;
                let mut detail = None;
                let mut third = false;
                let mut last = false;
                let expected_end = a.items[0]
                    .text
                    .replace("\r\n", "\n")
                    .replace('\n', "\r\n")
                    .encode_utf16()
                    .count();
                for j in 0..row.w as i32 {
                    let x = row.x + j as f32;
                    if let Some((i, link)) = find(x, row.y + 20.) {
                        assert_ne!(i, 3);
                        if i == 2 {
                            first = true
                        }
                        if link.as_deref() == Some("https://example.org/doc") {
                            url = true
                        }
                    }
                    third |= find(x, row.y + 65.)
                        .is_some_and(|v| v.1.as_deref() == Some("https://example.org/third"));
                    last |= find(x, row.y + 87.).is_some_and(|v| v.0 == expected_end);
                    if let Some((i, None)) = find(x, row.y + 40.) {
                        let expected = "**😀准备** [文档](https://example.org/doc)\r\n- _讨"
                            .encode_utf16()
                            .count();
                        if i == expected {
                            detail = Some((x, row.y + 40., i))
                        }
                    }
                }
                assert!(
                    first && url && third && last,
                    "first={first}, link={url}, third={third}, last={last}"
                );
                let (x, y, _) = detail.expect("second-line caret");
                (x, y)
            };
            let dpi = GetDpiForWindow(host.hwnd) as f32 / 96.;
            let point = (x * dpi).round() as isize | (((y * dpi).round() as isize) << 16);
            for msg in [WM_LBUTTONDOWN, WM_LBUTTONUP] {
                SendMessageW(host.hwnd, msg, 0, point);
            }
            assert!(host.paint());
            assert_eq!(crate::accessible::read(host.edit).0, "编辑待办");
            let mut pos = 0u32;
            SendMessageW(
                host.edit,
                windows_sys::Win32::UI::Controls::EM_GETSEL,
                &mut pos as *mut _ as usize,
                0,
            );
            let a = host.app.borrow();
            assert!(a.editing.is_some());
            assert_eq!(
                pos as usize,
                a.input.split('论').next().unwrap().encode_utf16().count()
            );
            assert!(a.input.contains("**😀准备**"));
            drop(a);
            SendMessageW(host.hwnd, WM_WTSSESSION_CHANGE, 7, 0);
            assert_ne!(crate::accessible::read(host.edit).0, "编辑待办");
        }
        CoUninitialize();
    }
    fs::remove_file(root.join("todo/state.bin")).unwrap();
    fs::remove_file(root.join("workspace.lock")).unwrap();
    fs::remove_dir(root.join("todo")).unwrap();
    remove_checkpoint(&root, None);
    fs::remove_dir(root).unwrap();
}
#[test]
fn todo_drag_reorders_visible_slots_and_reschedules_in_the_preview_month() {
    let root = std::env::temp_dir().join(format!("mori-todo-drag-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            for title in ["提交申请", "发送附件", "核对日期"] {
                SetWindowTextW(host.edit, wide(title).as_ptr());
                host.read_input();
                click(host, Action::Save);
                receipt(host);
            }
            let day = host.app.borrow().selected;
            let ids = host
                .app
                .borrow()
                .items
                .iter()
                .map(|t| t.id.clone())
                .collect::<Vec<_>>();
            host.app
                .borrow_mut()
                .request(Command::Plan(planner::Change::Order(day, ids.clone())));
            receipt(host);
            click(host, Action::Toggle(1));
            receipt(host);
            if !host.app.borrow().hide_done {
                click(host, Action::Filter);
            }
            assert!(host.paint());
            let point = |action| {
                host.app
                    .borrow()
                    .controls
                    .areas
                    .iter()
                    .find(|v| v.0 == action)
                    .unwrap()
                    .1
                    .mid()
            };
            let mouse = |msg, x: f32, y: f32| {
                let scale = GetDpiForWindow(host.hwnd) as f32 / 96.;
                SendMessageW(
                    host.hwnd,
                    msg,
                    0,
                    (x * scale).round() as isize | (((y * scale).round() as isize) << 16),
                );
            };
            let (x, y) = point(Action::Revise(0));
            let (_, bottom) = point(Action::Revise(2));
            mouse(WM_LBUTTONDOWN, x, y);
            mouse(WM_MOUSEMOVE, x, bottom);
            assert!(host.app.borrow().controls.drag.is_some());
            assert!(host.paint());
            mouse(WM_LBUTTONUP, x, bottom);
            receipt(host);
            assert_eq!(
                host.app.borrow().plan.order[&day.iso()],
                [ids[2].clone(), ids[1].clone(), ids[0].clone()]
            );
            assert_eq!(host.app.borrow().visible, vec![2, 0]);
            assert!(host.paint());
            mouse(WM_LBUTTONDOWN, x, y);
            mouse(WM_MOUSEMOVE, x, bottom);
            mouse(WM_LBUTTONUP, x, y);
            assert!(host.app.borrow().editing.is_none());
            assert!(!host.app.borrow().busy);
            mouse(WM_LBUTTONDOWN, x, y);
            mouse(WM_MOUSEMOVE, x, bottom);
            assert!(host.key(VK_ESCAPE, false));
            assert!(host.app.borrow().controls.drag.is_none());
            {
                let mut a = host.app.borrow_mut();
                let list = a.controls.task_list.unwrap();
                let offsets = a.task_offsets.clone();
                a.task_offsets = vec![0., 130., 180.]; // A parent with an expanded checklist.
                assert_eq!(
                    a.task_drop_position(list, (x, list.y + 112.), false),
                    Some(0)
                );
                assert_eq!(
                    a.task_drop_position(list, (x, list.y + 130.), false),
                    Some(1)
                );
                assert_eq!(a.task_drop_position(list, (x, list.y + 130.), true), None);
                a.task_offsets = offsets;
                // Releasing to the side of an open calendar never reorders hidden rows.
                a.controls.down = Some(Action::Revise(2));
                assert!(a.begin_task_drag(Instant::now()));
                a.controls.drag.as_mut().unwrap().popup = true;
                a.finish_task_drag(x, bottom);
                assert!(!a.busy);
                a.controls.down = None;
            }
            let tail = host.app.borrow().controls.task_list.unwrap();
            let below = tail.y + tail.h - 8.;
            assert!(below > bottom + 18.);
            mouse(WM_LBUTTONDOWN, x, y);
            mouse(WM_MOUSEMOVE, x, below);
            mouse(WM_LBUTTONUP, x, below);
            receipt(host);
            assert_eq!(host.app.borrow().plan.order[&day.iso()], ids);
            click(host, Action::Pending);
            let now = Instant::now();
            {
                let mut a = host.app.borrow_mut();
                a.controls.down = Some(Action::PendingDay(0));
                assert!(a.begin_task_drag(now));
                a.reindex();
                assert!(a.controls.drag.is_none() && a.controls.down.is_none());
                a.controls.down = Some(Action::PendingDay(0));
                assert!(a.begin_task_drag(now));
            }
            frame(host, 420, 360, "todo-drag-compact.png");
            let title = host.app.borrow().controls.calendar_trigger.unwrap().mid();
            assert_eq!(host.app.borrow_mut().move_task_drag(title, now), Some(540));
            host.app
                .borrow_mut()
                .move_task_drag(title, now + Duration::from_millis(550));
            frame(host, 420, 360, "todo-drag-preview.png");
            assert!(host.app.borrow().controls.calendar_overlay.is_some());
            let next = point(Action::Month(1));
            host.app
                .borrow_mut()
                .move_task_drag(next, now + Duration::from_millis(570));
            host.app
                .borrow_mut()
                .move_task_drag(next, now + Duration::from_millis(1120));
            frame(host, 420, 360, "todo-drag-next.png");
            let dest = point(Action::Day(12));
            host.app
                .borrow_mut()
                .move_task_drag(dest, now + Duration::from_millis(1190));
            frame(host, 420, 360, "todo-drag-destination.png");
            {
                let mut a = host.app.borrow_mut();
                assert_eq!(a.selected, day);
                a.finish_task_drag(dest.0, dest.1);
                assert!(a.busy);
            }
            receipt(host);
            let month = move_month(day, 1);
            assert_eq!(
                host.app.borrow().items[0].day,
                Day::new(month.year, month.month, 12).unwrap()
            );
            assert_eq!(host.app.borrow().selected, day);
        }
        CoUninitialize();
    }
    fs::remove_file(root.join("todo/state.bin")).unwrap();
    fs::remove_file(root.join("workspace.lock")).unwrap();
    fs::remove_dir(root.join("todo")).unwrap();
    remove_checkpoint(&root, None);
    fs::remove_dir(root).unwrap();
}

#[test]
fn isolated_native_window_and_profile() {
    const EDITED_BODY: &str = "整理会议纪要和后续事项 #会议 @小明";
    let root = std::env::temp_dir().join(format!("mori-workspace-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        assert!(!app_icon(32).is_null());
        assert!(!app_icon(16).is_null());
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            host.app.borrow_mut().motion = false;
            let w = host.hwnd;
            assert_eq!(IsWindowVisible(w), 0);
            assert_eq!(
                alarms::zone_name("China Standard Time", false).as_deref(),
                Some("Asia/Shanghai")
            );
            assert_eq!(
                alarms::zone_name("Asia/Shanghai", true).as_deref(),
                Some("China Standard Time")
            );
            let initial = host.app.borrow().selected;
            click(host, Action::Month(1));
            assert_eq!(host.app.borrow().selected, move_month(initial, 1));
            click(host, Action::Today);
            // Simulate paste through the worker without touching the system clipboard.
            let mut dib = vec![0u8; 40 + 4 * 32 * 24];
            for (at, value) in [(0, 40u32), (4, 32), (8, 24), (12, 0x200001)] {
                dib[at..at + 4].copy_from_slice(&value.to_le_bytes())
            }
            for (i, p) in dib[40..].chunks_exact_mut(4).enumerate() {
                p.copy_from_slice(if (i / 32) % 5 < 2 {
                    &[180, 100, 60, 0]
                } else {
                    &[210, 178, 108, 0]
                })
            }
            assert!(host
                .app
                .borrow()
                .worker
                .send(Command::Photo(photos::Job::Prepare(photos::Raw::Dib(dib)))));
            receipt(host);
            SetWindowTextW(host.edit, wide("核对项目清单 #工作 @小林").as_ptr());
            host.read_input();
            click(host, Action::Save);
            // A receipt for a previous edit may arrive after the next change.
            SetWindowTextW(host.edit, wide("整理会议纪要").as_ptr());
            receipt(host);
            assert_eq!(host.app.borrow().input, "整理会议纪要");
            click(host, Action::Save);
            receipt(host);
            assert_eq!(GetWindowTextLengthW(host.edit), 0);
            assert_eq!(host.app.borrow().items[0].details, "#工作  @小林");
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
            click(host, Action::ClosePhoto);
            click(host, Action::Toggle(0));
            receipt(host);
            assert_eq!(host.app.borrow().done, 1);
            click(host, Action::Filter);
            assert_eq!(host.app.borrow().visible, vec![1]);
            click(host, Action::Pending);
            assert!(host.app.borrow().pending);
            click(host, Action::Pending);
            click(host, Action::Filter);
            host.app.borrow_mut().system_dark = false;
            frame(host, 1050, 650, "tasks.png");
            collection_roundtrip(host);
            click(host, Action::Page(Page::Settings));
            click(host, Action::Theme(Theme::Dark));
            receipt(host);
            assert!(host.app.borrow().dark());
            frame(host, 420, 360, "settings.png");
            assert!(host.app.borrow().controls.edit.is_none());
            click(host, Action::Page(Page::Todo));
            frame(host, 420, 360, "compact.png");
            SetWindowTextW(host.edit, wide("未提交的新草稿").as_ptr());
            click(host, Action::Revise(1));
            SetWindowTextW(host.edit, wide(EDITED_BODY).as_ptr());
            host.read_input();
            click(host, Action::Composer);
            // A thumbnail reload after switching pages can finish before
            // this save. Wait for the write and still require the edit to end.
            assert!(host.app.borrow().busy);
            receipt_until(host, |app| !app.busy);
            assert!(host.app.borrow().editing.is_none());
            assert_eq!(host.app.borrow().input, "未提交的新草稿");
            // Inline editing must not turn literal body tokens into labels.
            assert_eq!(host.app.borrow().items[1].text, EDITED_BODY);
            assert!(host.app.borrow().items[1].metadata.is_none());
            click(host, Action::Revise(1));
            let target = if initial.day == 1 { 2 } else { 1 };
            click(host, Action::Day(target));
            click(host, Action::Save);
            receipt(host);
            assert_eq!(host.app.borrow().items[1].day.day, target);
            click(host, Action::Today);
            click(host, Action::Revise(0));
            click(host, Action::Remove);
            frame(host, 420, 360, "confirm.png");
            option(host, "取消");
            click(host, Action::Cancel);
            assert_eq!(host.app.borrow().items.len(), 2);
            SendMessageW(w, WM_KEYDOWN, VK_TAB as usize, 0);
            assert_eq!(
                host.app.borrow().controls.focus,
                Some(Action::Page(Page::Todo))
            );
            assert_eq!(IsWindowVisible(w), 0);
        }
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            let app = host.app.borrow();
            assert_eq!(app.items.len(), 2);
            assert!(app.items[0].done);
            assert!(!app.items[1].done);
            assert_eq!(app.theme, Theme::Dark);
            assert_eq!(app.items[1].text, EDITED_BODY);
            assert!(app.items[1].metadata.is_none());
            let image = app.items[0].image.clone().unwrap();
            assert!(image.load(&root, true).is_ok());
            drop(app);
            assert!(host.paint());
            receipt(host); // lazy thumbnail
            click(host, Action::Revise(0));
            click(host, Action::Remove);
            option(host, "删除");
            receipt(host);
            assert_eq!(host.app.borrow().items.len(), 1);
            assert!(!image.path(&root).exists());
            click(host, Action::Page(Page::Clipboard));
            receipt(host);
            assert_eq!(
                host.app.borrow().copy_target(0).as_deref(),
                Some("项目说明")
            );
            click(host, Action::Page(Page::Favorites));
            receipt(host);
            assert_eq!(
                host.app.borrow().copy_target(0).as_deref(),
                Some("项目说明")
            );
        }
        CoUninitialize();
    }
    let file = root.join("todo/state.bin");
    {
        let (_, v) = super::super::store::Profile::open(root.clone()).unwrap();
        assert_eq!(v.items.len(), 1);
        assert_eq!(v.items[0].text, EDITED_BODY);
        assert!(v.items[0].metadata.is_none());
    }
    let mut sealed = fs::read(&file).unwrap();
    assert!(!String::from_utf8_lossy(&sealed).contains("整理会议纪要"));
    sealed.truncate(20);
    fs::write(&file, &sealed).unwrap();
    assert!(super::super::store::Profile::open(root.clone()).is_err());
    assert_eq!(fs::read(&file).unwrap(), sealed);
    fs::remove_file(file).unwrap();
    fs::remove_file(root.join("themeMode")).unwrap();
    fs::remove_file(root.join("workspace.lock")).unwrap();
    fs::remove_file(root.join("clipboard-history.bin")).unwrap();
    fs::remove_file(root.join("clipboard-pins.bin")).unwrap();
    fs::remove_file(root.join("Favorites/favorites.json")).unwrap();
    fs::remove_dir(root.join("Favorites")).unwrap();
    fs::remove_dir(root.join("todo/files")).unwrap();
    fs::remove_dir(root.join("todo")).unwrap();
    remove_checkpoint(&root, None);
    fs::remove_dir(root).unwrap();
}
