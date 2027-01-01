use super::*;
use crate::todo::picture::Pixels;

#[test]
fn island_chinese_entry_keeps_one_font_and_returns_caret_after_save() {
    if super::super::super::tests::fresh_desktop_process() {
        return;
    }
    use windows_sys::Win32::{
        System::{StationsAndDesktops::*, Threading::GetCurrentThreadId},
        UI::{
            Controls::{EM_GETFIRSTVISIBLELINE, EM_GETSEL, EM_POSFROMCHAR},
            Input::KeyboardAndMouse::{GetFocus, SetActiveWindow, SetFocus},
        },
    };
    unsafe {
        let old = GetThreadDesktop(GetCurrentThreadId());
        let name = wide(&format!("Mori-Todo-Input-{}", std::process::id()));
        let desktop = CreateDesktopW(name.as_ptr(), null(), null(), 0, GENERIC_ALL, null());
        assert!(!desktop.is_null() && SetThreadDesktop(desktop) != 0);
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let area = [0, 0, 456, 244];
            let mut b = Board::create(null_mut(), true, "test".into(), area).unwrap();
            let (bootstrap, _) = b.next().unwrap();
            let page = |revision| {
                json!({"visible":true,"island":true,"revision":revision,
                "context":{"deviceId":"test","generation":b.session},
                "data":{"paired":true,"day":"2026-12-22","entries":[]}})
            };
            let (initial, updated) = (page(1), page(2));
            b.reply(bootstrap, true, &initial);
            b.revision = 1;
            b.place(area);
            SetActiveWindow(b.w);
            let edit = GetDlgItem(b.child, 1);
            assert!(!edit.is_null());
            SetFocus(edit);
            let caret = || {
                assert_eq!(GetFocus(), edit);
                let mut pt = POINT { x: 0, y: 0 };
                assert_ne!(GetCaretPos(&mut pt), 0);
                (pt.x, pt.y)
            };
            let start = caret();
            let font = SendMessageW(edit, WM_GETFONT, 0, 0);
            assert_ne!(font, 0);
            let action =
                |b: &Board| std::iter::from_fn(|| b.next()).find(|(_, m)| m["method"] == "action");
            SendMessageW(edit, WM_IME_STARTCOMPOSITION, 0, 0);
            SetWindowTextW(edit, wide("hedui").as_ptr());
            UpdateWindow(b.child);
            SendMessageW(edit, WM_CHAR, 13, 0);
            assert!(action(&b).is_none());
            assert_eq!(SendMessageW(edit, WM_GETFONT, 0, 0), font);
            SetWindowTextW(edit, wide("核对报告").as_ptr());
            SendMessageW(edit, WM_IME_ENDCOMPOSITION, 0, 0);
            UpdateWindow(b.child);
            assert_eq!(SendMessageW(edit, WM_GETFONT, 0, 0), font);
            let mut frame = crate::graphics::Buffer::alloc(456, 244).unwrap();
            assert!(b.preview(area, frame.dc));
            frame.fixture_frame("island-todo-entry.png");
            let mut origin = POINT { x: 0, y: 0 };
            MapWindowPoints(edit, b.child, &mut origin, 1);
            let mut rc: RECT = zeroed();
            GetClientRect(edit, &mut rc);
            assert!(
                frame.pixels().chunks_exact(4).enumerate().any(|(i, p)| {
                    (origin.y..origin.y + rc.bottom).contains(&(i as i32 / 456))
                        && (origin.x..origin.x + 60).contains(&(i as i32 % 456))
                        && p[1] > 150
                }),
                "animated preview lost the committed line"
            );
            for ch in "工作清单".repeat(20).encode_utf16() {
                SendMessageW(edit, WM_CHAR, ch as usize, 1);
            }
            UpdateWindow(b.child);
            assert_eq!(GetWindowTextLengthW(edit), 84);
            let scrolled = caret().0;
            let first_x = SendMessageW(edit, EM_POSFROMCHAR, 0, 0) as i16;
            assert!(
                first_x < 0 && scrolled > start.0 && scrolled < rc.right,
                "first={first_x}, caret={scrolled}, width={}",
                rc.right
            );
            std::thread::sleep(Duration::from_millis(52));
            SendMessageW(edit, WM_CHAR, 13, 0);
            let (id, request) = action(&b).unwrap();
            assert_eq!(request["arguments"]["action"], "create");
            b.reply(id, true, &json!(true));
            b.frame(updated);
            UpdateWindow(b.child);
            assert_eq!(GetWindowTextLengthW(edit), 0);
            assert_eq!(SendMessageW(edit, EM_GETSEL, 0, 0), 0);
            assert_eq!(SendMessageW(edit, EM_GETFIRSTVISIBLELINE, 0, 0), 0);
            assert_eq!(caret(), start);
            SendMessageW(edit, WM_CHAR, '测' as usize, 1);
            let next = caret();
            assert!(next.0 > start.0);
            SendMessageW(edit, WM_CHAR, 13, 0);
            let (id, request) = action(&b).unwrap();
            assert_eq!(request["arguments"]["content"], "测");
            b.reply(id, false, &json!(false));
            assert_eq!(GetWindowTextLengthW(edit), 1);
            assert_eq!(caret(), next);
        }
        CoUninitialize();
        SetThreadDesktop(old);
        CloseDesktop(desktop);
    }
}

// An optional, public test table is used when generating the local comparison
// report. Normal runs remain self contained and never read the user's files.
fn pixels(full: bool) -> Pixels {
    if let Some(path) = std::env::var_os("MORI_TODO_TABLE") {
        let data = std::fs::read(path).unwrap();
        return link::gallery::decode_preview(
            &data,
            8192,
            12_000_000,
            if full { 8192 } else { 192 },
            3_000_000,
        )
        .unwrap();
    }
    // Distinct rows distinguish a decoded thumbnail from a blank tile.
    let mut raw = vec![255; 128 * 68 * 4];
    for y in [8, 24, 40, 56] {
        for line in y..y + 3 {
            for x in 6..98 {
                let at = (line * 128 + x) * 4;
                raw[at..at + 4].copy_from_slice(&[158, 97, 22, 255])
            }
        }
    }
    Pixels(128, 68, raw)
}

unsafe fn take(b: &Board, id: &str, full: bool) -> u64 {
    while let Some((serial, p)) = b.next() {
        if p["method"] == "picture" {
            assert_eq!(text(&p["arguments"], "image"), id);
            assert_eq!(p["arguments"]["full"], full);
            return serial;
        }
    }
    panic!("missing image request");
}

unsafe fn render(b: &mut Board, width: i32, height: i32, path: &str) {
    let mut surface = crate::graphics::Buffer::alloc(width, height).unwrap();
    b.needs_paint = true;
    assert!(b.preview([0, 0, width, height], surface.dc));
    GdiFlush();
    let pixels = surface.pixels();
    let light = pixels
        .chunks_exact(4)
        .filter(|p| p[2] > 200 && p[1] > 200 && p[0] > 200)
        .count();
    assert!(light > if path.contains("image") { 12000 } else { 950 });
    if std::env::var_os("MORI_TODO_TABLE").is_none() {
        assert!(
            pixels
                .chunks_exact(4)
                .filter(|p| p[0] > 125 && p[0] > p[2].saturating_add(80))
                .count()
                > 75,
            "missing thumbnail details"
        );
    }
    if let Some(dir) = std::env::var_os("MORI_DESKTOP_TEST_FRAMES") {
        for p in pixels.chunks_exact_mut(4) {
            p.swap(0, 2);
            p[3] = 255;
        }
        let f = std::fs::File::create(PathBuf::from(dir).join(path)).unwrap();
        let mut encoder = png::Encoder::new(f, width as u32, height as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(pixels)
            .unwrap();
    }
}
#[test]
fn picture_today_overdue_and_swapping_pages_use_the_current_request() {
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let mut b =
                Board::create(null_mut(), true, "fixture".into(), [0, 0, 456, 434]).unwrap();
            let sample = std::env::var_os("MORI_TODO_REFERENCE_SCALE").is_some();
            let dpi = if sample {
                144
            } else {
                GetDpiForWindow(b.child).max(96) as i32
            };
            let (w, h) = (456 * dpi / 96, 434 * dpi / 96);
            b.resize(w, h);
            if sample {
                todo::fixture_screen(b.child, dpi);
            }
            let click = |child: HWND, x: i32, y: i32| {
                let pt = ((x * dpi / 96) | ((y * dpi / 96) << 16)) as isize;
                SendMessageW(child, WM_LBUTTONDOWN, 1, pt);
                SendMessageW(child, WM_LBUTTONUP, 0, pt);
            };
            let mut entries = vec![
                json!({"id":"a","key":"a","text":"截图待办","canToggle":true,"images":[
                    {"id":"new","sha":"a","addedAt":1797920468000i64},{"id":"old","sha":"b","addedAt":1797920168000i64}]}),
                json!({"id":"b","key":"b","text":"核对交付日期","canToggle":true,"relatedPerson":"林工","minute":870}),
            ];
            for (i, label) in [
                "核对合同附件",
                "整理测试反馈",
                "同步报价单",
                "检查验收材料",
                "提交周报",
                "记录项目进展",
                "确认交付",
                "回复邮件",
                "整理会议资料",
                "核对日程",
            ]
            .into_iter()
            .enumerate()
            {
                entries.push(json!({"id":i.to_string(),"key":i.to_string(),"day":"2026-12-21","group":"overdue","text":label,"canToggle":true}));
            }
            let initial = json!({"revision":1,"visible":true,"island":true,"context":{"deviceId":"local","generation":1},
                "data":{"day":"2026-12-22","paired":true,"total":12,"dueToday":2,"overdue":10,"entries":entries}});
            let (serial, _) = b.next().unwrap();
            b.revision = 1;
            b.reply(serial, true, &initial);
            let first = take(&b, "new", false);
            assert!(todo::accept_picture(b.child, first, pixels(false)));
            let second = take(&b, "old", false);
            let mut other = pixels(false);
            for p in other.2.chunks_exact_mut(4) {
                p.swap(0, 1);
            }
            assert!(todo::accept_picture(b.child, second, other));
            render(&mut b, w, h, "island-todo-list.png");
            if !sample {
                click(b.child, 451, 343);
                assert!(todo::fixture_scroll(b.child).0 > 0.);
                click(b.child, 451, 52);
                assert_eq!(todo::fixture_scroll(b.child), (0., None));
            }
            click(b.child, 76, 104);
            let full = take(&b, "new", true);
            render(&mut b, w, h, "island-todo-loading.png");
            assert!(todo::accept_picture(b.child, full, pixels(true)));
            render(&mut b, w, h, "island-todo-image.png");
            click(b.child, 400, 20);
            let old = take(&b, "old", true);
            click(b.child, 24, 20);
            assert!(!todo::accept_picture(b.child, old, pixels(true)));
            render(&mut b, w, h, "island-todo-return.png");
            while let Some((_, msg)) = b.next() {
                assert_ne!(
                    msg["method"], "picture",
                    "Back must reuse the visible thumbnail"
                );
            }
            // The second image opens in a single click, and returning
            // restores both cached previews without reloading the first.
            click(b.child, 305, 104);
            let direct = take(&b, "old", true);
            assert!(todo::accept_picture(b.child, direct, pixels(true)));
            click(b.child, 24, 20);
            click(b.child, 76, 104);
            let retry = take(&b, "new", true);
            b.reply(retry, false, &Value::Null);
            render(&mut b, w, h, "island-todo-retry.png");
            if !sample {
                // Keep the thumbnail visible on failure and retry from the
                // header rather than covering the image with an error panel.
                click(b.child, 300, 20);
                let manual = take(&b, "new", true);
                assert_ne!(manual, retry);
                b.reply(manual, false, &Value::Null);
            }
            assert!(!todo::picture_available(b.child, "someone-else"));
            assert!(todo::picture_available(b.child, "new"));
            SendMessageW(b.child, WM_PAINT, 0, 0);
            let refreshed = take(&b, "new", true);
            assert_ne!(retry, refreshed);
            if !sample && std::env::var_os("MORI_TODO_TABLE").is_none() {
                let Pixels(width, height, bytes) = pixels(true);
                let long = Pixels(width, height * 6, bytes.repeat(6));
                assert!(todo::accept_picture(b.child, refreshed, long));
                render(&mut b, w, h, "island-todo-long-image.png");
                let pt = |x: i32, y: i32| ((x * dpi / 96) | ((y * dpi / 96) << 16)) as isize;
                SendMessageW(b.child, WM_LBUTTONDOWN, 1, pt(451, 56));
                SendMessageW(b.child, WM_MOUSEMOVE, 1, pt(451, 208));
                let middle = todo::fixture_scroll(b.child).1.unwrap();
                assert!(middle < 0.);
                // A quick release can arrive without a final mouse-move sample.
                SendMessageW(b.child, WM_LBUTTONUP, 0, pt(438, 414));
                let bottom = todo::fixture_scroll(b.child).1.unwrap();
                assert!(bottom < middle);
                click(b.child, 24, 20);
                assert_eq!(todo::fixture_scroll(b.child), (0., None));
            } else {
                assert!(todo::accept_picture(b.child, refreshed, pixels(true)));
            }
            assert!(!todo::picture_available(b.child, "new"));
            assert_eq!(IsWindowVisible(b.w), 0);
        }
        CoUninitialize();
    }
}
