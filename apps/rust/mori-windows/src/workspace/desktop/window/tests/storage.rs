//! No OS clipboard or personal directories. Exercise the real profile
//! worker and UI while file-drop references come from the test-only sink.
use super::*;
use files::storage::test_clipboard;
use settings::Button as B;
use std::{io::Write, path::PathBuf};

fn stage(hub: &files::Hub, name: &str, len: usize) -> files::handoff::TempFile {
    let (mut lease, mut out) = hub.temporary(name).unwrap();
    out.write_all(&vec![7; len]).unwrap();
    lease.finish(out, len as u64, false).unwrap();
    lease
}
fn publish(hub: &files::Hub, name: &str, len: usize) -> PathBuf {
    let lease = stage(hub, name, len);
    lease.publish();
    lease.path.clone()
}
#[test]
fn storage_expiry_preserves_recent_and_active_exports() {
    let root = std::env::temp_dir().join(format!("mori-storage-age-{}", draft::id().unwrap()));
    fs::create_dir_all(&root).unwrap();
    let hub = files::Hub::load(&root).unwrap();
    let (mut drag, mut file) = hub.temporary("拖出.jpg").unwrap();
    file.write_all(b"drag").unwrap();
    drag.finish(file, 4, true).unwrap();
    drag.publish();
    let path = drag.path.clone();
    let clip = publish(&hub, "复制.jpg", 8);
    let now = planner::now();
    hub.prune_expired(now + 601_000, || true);
    assert!(path.exists() && clip.exists());
    drop(drag);
    hub.prune_expired(now + 1_202_000, || true);
    assert!(!path.exists() && clip.exists());
    test_clipboard::FILES.with(|value| *value.borrow_mut() = Some(vec![clip.clone()]));
    hub.prune_expired(now + 86_500_000, || true);
    assert!(clip.exists());
    test_clipboard::FILES.with(|value| *value.borrow_mut() = Some(vec![]));
    hub.prune_expired(now + 87_200_000, || true);
    assert!(!clip.exists());
    drop(hub);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn storage_detail_confirms_a_snapshot_and_keeps_originals() {
    let root = std::env::temp_dir().join(format!("mori-space-{}", draft::id().unwrap()));
    unsafe {
        assert!(CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0);
        {
            let win = create(root.clone()).unwrap();
            let host = &*win.0;
            receipt(host);
            let hub = host.app.borrow().transfers.clone().unwrap();
            let source = root.join("原件.txt");
            fs::write(&source, vec![1; 524288]).unwrap();
            hub.prepare(&source).unwrap();
            let inbox = hub.inbox_path().unwrap();
            fs::create_dir_all(&inbox).unwrap();
            let received = inbox.join("收件.txt");
            fs::write(&received, vec![2; 1572864]).unwrap();
            fs::write(inbox.join(".mori-incomplete"), b"partial").unwrap();
            let copy = publish(&hub, "导出.txt", 262144);
            host.app.borrow_mut().theme = Theme::Light;
            host.app.borrow_mut().motion = false;
            click(host, Action::Page(Page::Settings));
            click(host, Action::Setting(B::Jump(4)));
            host.app.borrow_mut().motion = false;
            receipt(host);
            frame(host, 1120, 750, "desktop-storage-link.png");
            {
                let app = host.app.borrow();
                let hits = &app.controls.areas;
                for command in [B::Pick, B::RefreshStorage, B::ClearCopies] {
                    assert!(hits.iter().any(|(a, _)| *a == Action::Setting(command)));
                }
                assert!(!hits
                    .iter()
                    .any(|(a, _)| matches!(a, Action::Setting(B::Measure | B::StorageBack))));
            }
            assert_eq!(
                host.app.borrow().preferences.storage_totals(),
                Some([1572864, 524288, 262144])
            );
            frame(host, 1120, 750, "desktop-storage.png");
            assert!(!host.app.borrow().preferences.showing_storage());
            frame(host, 546, 548, "narrow-storage.png");
            frame(host, 420, 360, "compact-storage.png");
            assert!(host
                .app
                .borrow()
                .controls
                .areas
                .iter()
                .any(|(a, _)| *a == Action::Setting(B::StorageBack)));
            click(host, Action::Setting(B::ClearCopies));
            frame(host, 1120, 750, "desktop-storage-confirm.png");
            frame(host, 420, 360, "compact-storage-confirm.png");
            option(host, "取消");
            assert!(copy.exists());
            click(host, Action::Setting(B::ClearCopies));
            let newer = publish(&hub, "新副本.txt", 101);
            option(host, "确认清理");
            receipt(host);
            assert!(!copy.exists() && newer.exists() && received.exists() && source.exists());
            assert_eq!(
                host.app.borrow().preferences.storage_totals(),
                Some([1572864, 524288, 101])
            );
            assert_eq!(fs::read(&received).unwrap(), vec![2; 1572864]);
            assert_eq!(fs::read(&source).unwrap(), vec![1; 524288]);
            frame(host, 1120, 750, "desktop-storage-done.png");
            click(host, Action::Setting(B::RefreshStorage));
            frame(host, 420, 360, "compact-storage-loading.png");
            assert!(host.key(VK_ESCAPE, false));
            receipt(host);
            assert!(host.app.borrow().preferences.storage_totals().is_none());
            assert!(!host.app.borrow().preferences.showing_storage());
        }
        CoUninitialize();
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn storage_cleanup_rechecks_in_use_unknown_replaced_and_clipboard_copies() {
    use files::storage::{Request, Snapshot};
    use std::sync::{atomic::AtomicBool, Arc};
    let root = std::env::temp_dir().join(format!("mori-space-guard-{}", draft::id().unwrap()));
    fs::create_dir_all(&root).unwrap();
    let hub = files::Hub::load(&root).unwrap();
    let scan = |clear: Option<Arc<Snapshot>>, active: bool| {
        let Some(files::Display::Storage(report)) = hub
            .operate(files::Operation::Storage(Request {
                active: Arc::new(AtomicBool::new(active)),
                clear,
            }))
            .unwrap()
        else {
            panic!("no storage response")
        };
        report.result
    };
    let open = stage(&hub, "查看中.jpg", 4);
    let clip = publish(&hub, "剪贴板.png", 11);
    let protected = publish(&hub, "含有其他文件.txt", 12);
    let unknown = protected.with_extension("other");
    let clean = publish(&hub, "清理目标.txt", 14);
    let changed = publish(&hub, "同名替换.txt", 23);
    let linked = publish(&hub, "额外链接.txt", 17);
    let snapshot = Arc::new(scan(None, true).unwrap());
    assert_eq!(snapshot.totals, [0, 0, 81]);
    fs::write(&unknown, b"keep").unwrap();
    let replacement = root.join("new.txt");
    fs::write(&replacement, vec![6; 23]).unwrap();
    fs::rename(replacement, &changed).unwrap();
    fs::hard_link(&linked, root.join("other.txt")).unwrap();
    assert!(scan(Some(snapshot.clone()), false).is_err());
    test_clipboard::FILES.with(|c| *c.borrow_mut() = None);
    let blocked = scan(Some(snapshot.clone()), true).unwrap();
    assert!(blocked.message.contains("剪贴板") && clean.exists());
    test_clipboard::FILES.with(|c| *c.borrow_mut() = Some(vec![clip.clone()]));
    let after = scan(Some(snapshot), true).unwrap();
    assert!(after.message.contains("保留"));
    assert!(!clean.exists());
    assert!(open.path.exists() && clip.exists() && protected.exists() && linked.exists());
    assert_eq!(fs::read(&unknown).unwrap(), b"keep");
    assert_eq!(fs::read(&changed).unwrap(), vec![6; 23]);
    test_clipboard::FILES.with(|c| *c.borrow_mut() = Some(vec![]));
    let preview = open.path.clone();
    drop(open);
    assert!(!preview.exists());
    drop(hub);
    fs::remove_dir_all(root).unwrap();
}
