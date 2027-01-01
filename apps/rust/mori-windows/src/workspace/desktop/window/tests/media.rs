//! Exercise the real preview surface without the live shell, user account
//! or any physical device. Both inputs are produced by the existing QA tools.
use super::*;
use inspector::{Button as B, MediaButton as M};
fn button(b: M) -> Action {
    Action::Preview(B::Visual(b))
}
#[test]
#[ignore = "requires the synthetic Flutter landscape and Mori's silent encoder fixture"]
fn local_media_preview_retains_order_and_checks_leases() {
    let root = std::env::temp_dir().join(format!("mori-view-{}", draft::id().unwrap()));
    fs::create_dir(&root).unwrap();
    let profile = root.join("profile");
    let photo = PathBuf::from(std::env::var_os("MORI_GALLERY_FIXTURE").unwrap());
    let mp4 = PathBuf::from(std::env::var_os("MORI_SILENT_FIXTURE").unwrap());
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(profile).unwrap();
            let h = &*win.0;
            receipt(h);
            h.app.borrow_mut().motion = false;
            click(h, Action::Page(Page::Devices));
            let hub = h.app.borrow().transfers.clone().unwrap();
            for (src, file) in [
                (&photo, "海岸 02.png"),
                (&mp4, "测试片段.mp4"),
                (&photo, "海岸 01.png"),
            ] {
                let path = root.join(file);
                fs::copy(src, &path).unwrap();
                hub.prepare(&path).unwrap();
            }
            click(h, Action::Files(files::Button::Scope(2)));
            assert!(h.paint());
            let pictures = h.app.borrow().transfer_sequence(false);
            let movies = h.app.borrow().transfer_sequence(true);
            assert_eq!((pictures.len(), movies.len()), (2, 1));
            click(h, Action::Files(files::Button::Row(pictures[0])));
            await_inspector(h);
            let current = || h.app.borrow().preview.as_ref().unwrap().transfer();
            assert_eq!(current(), Some(pictures[0]));
            frame(h, 1120, 750, "desktop-photo.png");
            frame(h, 630, 585, "narrow-photo.png");
            click(h, button(M::Rotate));
            click(h, button(M::Zoom(true)));
            assert!(h.app.borrow().preview.as_ref().unwrap().picture.scale > 1.);
            frame(h, 1120, 750, "desktop-photo-rotated.png");
            click(h, button(M::Fit));
            assert!(h.key(VK_RIGHT, false));
            await_inspector(h);
            assert_eq!(current(), Some(pictures[1]));
            assert_eq!(h.app.borrow().preview.as_ref().unwrap().picture.scale, 1.);
            assert!(h.key(VK_ESCAPE, false));
            assert!(h.app.borrow().preview.is_none());

            click(h, Action::Files(files::Button::Row(movies[0])));
            assert_eq!(current(), Some(movies[0]));
            let until = Instant::now() + Duration::from_secs(10);
            let mut msg = zeroed();
            loop {
                if PeekMessageW(
                    &mut msg,
                    h.hwnd,
                    inspector::MOVIE_FRAME,
                    inspector::MOVIE_FRAME,
                    PM_REMOVE,
                ) != 0
                {
                    DispatchMessageW(&msg);
                }
                let ok = h.app.borrow().preview.as_ref().unwrap().video_ready();
                if ok {
                    break;
                }
                assert!(Instant::now() < until, "no decoded video frame");
                std::thread::sleep(Duration::from_millis(5));
            }
            frame(h, 1120, 750, "desktop-video.png");
            frame(h, 630, 585, "narrow-video.png");
            assert!(h.key(VK_M, false));
            assert!(h.paint());
            let rect = h
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .find_map(|(a, b)| (*a == button(M::Timeline)).then_some(*b))
                .unwrap();
            let dpi = GetDpiForWindow(h.hwnd) as f32 / 96.;
            for (m, t) in [
                (WM_LBUTTONDOWN, 0.1),
                (WM_MOUSEMOVE, 0.8),
                (WM_LBUTTONUP, 0.5),
            ] {
                let x = ((rect.x + t * rect.w) * dpi).round() as isize;
                let y = (rect.mid().1 * dpi).round() as isize;
                SendMessageW(h.hwnd, m, 0, x | (y << 16));
            }
            assert!(h.key(VK_SPACE, false));
            assert!(h.key(VK_ESCAPE, false));
            assert!(h.app.borrow().preview.is_none());
            SendMessageW(h.hwnd, inspector::MOVIE_FRAME, 0, 0);
            assert!(h.app.borrow().preview.is_none());
        }
        CoUninitialize();
    }
    let resolved = fs::canonicalize(&root).unwrap();
    assert_eq!(
        resolved.parent(),
        Some(fs::canonicalize(std::env::temp_dir()).unwrap().as_path())
    );
    assert_eq!(resolved.file_name(), root.file_name());
    for _ in 0..50 {
        if !resolved.exists() || fs::remove_dir_all(&resolved).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("the closed viewer still owns a file");
}
#[test]
#[ignore = "requires the generated Flutter landscape"]
fn phone_gallery_keeps_a_small_visible_window() {
    use link::gallery::Pick;
    let root = std::env::temp_dir().join(format!("mori-gallery-ui-{}", draft::id().unwrap()));
    fs::create_dir(&root).unwrap();
    let photo = fs::read(std::env::var_os("MORI_GALLERY_FIXTURE").unwrap()).unwrap();
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let h = &*win.0;
            receipt(h);
            {
                let mut app = h.app.borrow_mut();
                app.motion = false;
                app.link_allowed = true;
                app.request(Command::Start(std::net::Ipv4Addr::LOCALHOST));
            }
            receipt(h);
            click(h, Action::Page(Page::Devices));
            let epoch = {
                let mut a = h.app.borrow_mut();
                a.peer.as_ref().unwrap().sample_gallery(&photo);
                a.file_view.files = false;
                a.file_view.album = true;
                let epoch = a.peer.as_ref().unwrap().gallery().unwrap().epoch();
                epoch
            };
            frame(h, 1120, 750, "desktop-library.png");
            let item = |p| Action::Files(files::Button::Album(p));
            h.app.borrow_mut().controls.hot = Some(item(Pick::Item(epoch, 0)));
            frame(h, 1120, 750, "desktop-library-hover.png");
            h.app.borrow_mut().controls.hot = None;
            click(h, item(Pick::Item(epoch, 0)));
            frame(h, 800, 555, "album-loading.png");
            {
                let mut app = h.app.borrow_mut();
                let view = app.preview.as_mut().expect("phone visual");
                assert!(view.media());
                let (x, y) = view.picture.area.mid();
                assert!(view.zoom_at(x, y, 2., true));
                let prior = view.picture.scale;
                app.peer
                    .as_ref()
                    .unwrap()
                    .gallery()
                    .unwrap()
                    .sample_preview(&photo);
                app.sync_gallery_viewer();
                assert_eq!(app.preview.as_ref().unwrap().picture.scale, prior);
            }
            frame(h, 800, 555, "album-preview.png");
            assert!(h.key(VK_ESCAPE, false));
            assert!(h.app.borrow().preview.is_none());
            frame(h, 1120, 750, "desktop-library-back.png");
            let position = |op| {
                h.app
                    .borrow()
                    .controls
                    .areas
                    .iter()
                    .find(|v| v.0 == item(op))
                    .unwrap()
                    .1
                    .mid()
            };
            let multi = position(Pick::Multi);
            click(h, item(Pick::Multi));
            // The host's live client area is wider than the fixed 1120dp
            // reference. Compare the same logical viewport in every state.
            frame(h, 1120, 750, "desktop-library-select.png");
            assert_eq!(position(Pick::Multi), multi);
            click(h, item(Pick::Item(epoch, 1)));
            click(h, item(Pick::Item(epoch, 3)));
            h.app
                .borrow_mut()
                .file_action(files::Button::Album(Pick::Show));
            frame(h, 1120, 750, "desktop-library-multi.png");
            assert_eq!(position(Pick::Multi), multi);
            assert!((position(Pick::Save).1 - position(Pick::All).1).abs() < 1.);
            assert!(h
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .any(|op| op.0 == item(Pick::Copy(epoch, None))));
            frame(h, 420, 360, "small-library-multi.png");
            {
                let a = h.app.borrow();
                for p in [Pick::All, Pick::Save, Pick::Copy(epoch, None), Pick::Multi] {
                    let rect = a.controls.areas.iter().find(|v| v.0 == item(p)).unwrap().1;
                    assert_eq!(a.controls.pick(rect.mid().0, rect.mid().1), Some(item(p)));
                }
            }
            click(h, item(Pick::All));
            assert!(h.paint());
            assert!(h
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .any(|v| v.0 == item(Pick::ClearSelection)));
            click(h, item(Pick::ClearSelection));
            click(h, item(Pick::Multi));
            frame(h, 630, 585, "narrow-library.png");
            h.app.borrow_mut().file_view.scroll = 100000.;
            assert!(h.paint());
            assert!(!h
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .any(|op| op.0 == item(Pick::Item(epoch, 0))));
            click(h, Action::Page(Page::Todo));
            assert!(!h.app.borrow().file_view.album);
        }
        CoUninitialize();
    }
    let resolved = fs::canonicalize(&root).unwrap();
    assert_eq!(
        resolved.parent(),
        Some(fs::canonicalize(std::env::temp_dir()).unwrap().as_path())
    );
    assert_eq!(resolved.file_name(), root.file_name());
    fs::remove_dir_all(resolved).unwrap();
}
